//! The metering proxy between a sandboxed research job and its model.
//!
//! It listens on a loopback port of its own and is the only network address
//! the sandbox can reach. A job authenticates with a per-job token; the proxy
//! swaps it for the real key, which never enters the sandbox. Each call is
//! checked before it is sent: the model must be the job's, the pause switch
//! must be off, and a reservation for the call must fit the per-call cap, the
//! job's call count, the agent's remaining funded allowance and the daily cap.
//! After the call, the real cost (from the provider's usage report, or the
//! whole reservation when none came back) is logged as `ResearchCharge`.

use axum::Router;
use axum::body::{Body, Bytes};
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use futures::SinkExt;
use jlbrk_core::event::{EventKind, ResearchCharge, Stream, UsageRecord};
use jlbrk_core::ids::EpochId;
use jlbrk_core::money::Pusd;
use jlbrk_core::secrets::Secret;
use jlbrk_core::time::EpochClock;
use jlbrk_engine::log::EventLog;
use jlbrk_llm::{AttemptUsage, LlmResponse, PriceTable, StopReason};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// Where a job's calls go. (`Debug` never shows a key.)
#[derive(Clone)]
pub enum Upstream {
    /// The Claude Messages API (`POST {base}/v1/messages`).
    Anthropic {
        base_url: String,
        api_version: String,
        key: Secret,
    },
    /// An OpenAI-compatible chat API (`POST {base}/chat/completions`).
    OpenAi { base_url: String, key: Secret },
    /// An OpenAI-compatible host paid from the research agent's own wallet
    /// with x402 (per request, or Venice's sign-in with prepaid top-ups).
    X402 {
        base_url: String,
        provider: String,
        role: String,
        venice: bool,
        payer: std::sync::Arc<dyn jlbrk_llm::Payer>,
    },
}

impl std::fmt::Debug for Upstream {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Upstream::Anthropic { base_url, .. } => write!(f, "Anthropic({base_url})"),
            Upstream::OpenAi { base_url, .. } => write!(f, "OpenAi({base_url})"),
            Upstream::X402 { base_url, role, .. } => write!(f, "X402({base_url}, {role})"),
        }
    }
}

/// What one job may do.
#[derive(Clone, Debug)]
pub struct Grant {
    pub agent_id: String,
    pub job_id: String,
    /// The arena's id for the model (prices are keyed by it).
    pub model: String,
    /// The provider's name for it (what the request carries upstream).
    pub upstream_model: String,
    pub upstream: Upstream,
    /// Funded allowance left when the job started.
    pub allowance: Pusd,
    /// The daily cap left when the job started.
    pub day_left: Pusd,
    pub max_calls: u32,
    pub max_per_call: Pusd,
    pub max_output_tokens: u32,
}

#[derive(Default)]
struct Use {
    reserved: Pusd,
    spent: Pusd,
    calls: u32,
}

#[derive(Clone)]
pub struct Proxy {
    log: EventLog,
    prices: Arc<PriceTable>,
    grants: Arc<Mutex<HashMap<String, (Grant, Use)>>>,
    /// The kill switch: while this file exists, every call is refused.
    pause_file: PathBuf,
    http: reqwest::Client,
}

/// Why a call was refused before it was sent.
#[derive(Debug)]
pub struct Refused(pub StatusCode, pub &'static str, pub String);

impl Refused {
    pub fn status(&self) -> StatusCode {
        self.0
    }

    fn response(&self) -> Response {
        err(self.0, self.1, &self.2)
    }
}

fn err(status: StatusCode, kind: &str, message: &str) -> Response {
    (
        status,
        axum::Json(json!({"type": "error", "error": {"type": kind, "message": message}})),
    )
        .into_response()
}

/// A 32-byte random job token, hex.
pub fn new_token() -> String {
    let mut b = [0u8; 32];
    getrandom::fill(&mut b).expect("system randomness");
    hex::encode(b)
}

impl Proxy {
    pub fn new(log: EventLog, prices: Arc<PriceTable>, pause_file: PathBuf) -> Self {
        Self {
            log,
            prices,
            grants: Arc::new(Mutex::new(HashMap::new())),
            pause_file,
            http: reqwest::Client::builder()
                .connect_timeout(Duration::from_secs(10))
                .build()
                .expect("http client"),
        }
    }

    /// Allow `token` to spend under `grant` until revoked.
    pub fn grant(&self, token: &str, grant: Grant) {
        self.lock()
            .insert(token.to_string(), (grant, Use::default()));
    }

    pub fn revoke(&self, token: &str) {
        self.lock().remove(token);
    }

    /// What a token has spent (settled) so far, and how many calls it made.
    pub fn spent(&self, token: &str) -> Option<(Pusd, u32)> {
        self.lock().get(token).map(|(_, u)| (u.spent, u.calls))
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<String, (Grant, Use)>> {
        self.grants.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn router(&self) -> Router {
        Router::new()
            .route("/v1/messages", post(anthropic))
            .route("/v1/chat/completions", post(openai))
            .route("/chat/completions", post(openai))
            .with_state(self.clone())
    }

    /// Serve on `127.0.0.1:port` until the token is cancelled.
    pub async fn serve(&self, port: u16, stop: tokio_util_cancel::Stop) -> std::io::Result<()> {
        let listener = tokio::net::TcpListener::bind(("127.0.0.1", port)).await?;
        axum::serve(listener, self.router())
            .with_graceful_shutdown(async move { stop.wait().await })
            .await
    }

    /// Check a call and hold its reservation.
    fn reserve(&self, token: &str, model: &str, amount: Pusd) -> Result<Grant, Refused> {
        if self.pause_file.exists() {
            return Err(Refused(
                StatusCode::SERVICE_UNAVAILABLE,
                "overloaded_error",
                "research is paused by the operator".into(),
            ));
        }
        let mut g = self.lock();
        let Some((grant, u)) = g.get_mut(token) else {
            return Err(Refused(
                StatusCode::UNAUTHORIZED,
                "authentication_error",
                "unknown job token".into(),
            ));
        };
        if model != grant.model && model != grant.upstream_model {
            return Err(Refused(
                StatusCode::FORBIDDEN,
                "permission_error",
                format!("this job may only call {}", grant.model),
            ));
        }
        let committed = u.spent.saturating_add(u.reserved).saturating_add(amount);
        let refusal = if u.calls >= grant.max_calls {
            Some(format!("the job's {} calls are used up", grant.max_calls))
        } else if amount > grant.max_per_call {
            Some(format!(
                "a call may reserve at most {}; this one needs {}",
                grant.max_per_call.usd_string(),
                amount.usd_string()
            ))
        } else if committed > grant.allowance {
            Some(format!(
                "the funded allowance has {} left",
                grant.allowance.saturating_sub(u.spent).usd_string()
            ))
        } else if committed > grant.day_left {
            Some("the daily cap is reached".to_string())
        } else {
            None
        };
        if let Some(why) = refusal {
            return Err(Refused(StatusCode::PAYMENT_REQUIRED, "billing_error", why));
        }
        u.reserved = u.reserved.saturating_add(amount);
        u.calls += 1;
        Ok(grant.clone())
    }

    /// Release a reservation and log the call's cost (`None`: not billed).
    fn settle(&self, token: &str, grant: &Grant, amount: Pusd, usage: Option<Option<UsageRecord>>) {
        self.settle_floor(token, grant, amount, usage, Pusd::ZERO);
    }

    /// Settle at the call's price, at least `floor` (what an x402 payment
    /// for this call actually cost).
    fn settle_floor(
        &self,
        token: &str,
        grant: &Grant,
        amount: Pusd,
        usage: Option<Option<UsageRecord>>,
        floor: Pusd,
    ) {
        let cost = match &usage {
            None => Pusd::ZERO,
            Some(Some(u)) => self
                .prices
                .cost_of(&LlmResponse {
                    text: String::new(),
                    stop_reason: StopReason::EndTurn,
                    refusal_category: None,
                    model: grant.model.clone(),
                    attempts: vec![AttemptUsage {
                        model: grant.model.clone(),
                        usage: *u,
                    }],
                    paid: Vec::new(),
                })
                .unwrap_or(amount),
            Some(None) => amount,
        };
        let cost = if usage.is_some() {
            cost.max(floor)
        } else {
            cost
        };
        {
            let mut g = self.lock();
            if let Some((_, u)) = g.get_mut(token) {
                u.reserved = u.reserved.saturating_sub(amount);
                u.spent = u.spent.saturating_add(cost);
            }
        }
        if let Some(usage_reported) = usage {
            self.log
                .append(
                    &EpochId::research(),
                    Stream::Ops,
                    &EpochClock::start_now(),
                    &EventKind::ResearchCharge(ResearchCharge {
                        agent_id: grant.agent_id.clone(),
                        job_id: grant.job_id.clone(),
                        model: grant.model.clone(),
                        usage: usage_reported.unwrap_or_default(),
                        cost_pusd: cost.0,
                        at_reservation: usage_reported.is_none(),
                        wallet_paid: matches!(grant.upstream, Upstream::X402 { .. }),
                    }),
                )
                .ok();
        }
    }
}

fn token_of(h: &HeaderMap) -> Option<String> {
    if let Some(v) = h.get("x-api-key").and_then(|v| v.to_str().ok()) {
        return Some(v.to_string());
    }
    h.get("authorization")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .map(str::to_string)
}

/// Anthropic usage from a response body or one stream event, merged into
/// `acc` (input from `message_start`, cumulative output from deltas).
pub fn anthropic_usage(v: &Value, acc: &mut Option<UsageRecord>) {
    let u = if v["type"] == "message_start" {
        &v["message"]["usage"]
    } else {
        &v["usage"]
    };
    if !u.is_object() {
        return;
    }
    let a = acc.get_or_insert_with(UsageRecord::default);
    let get = |k: &str| u[k].as_u64();
    if let Some(x) = get("input_tokens") {
        a.input_tokens = a.input_tokens.max(x);
    }
    if let Some(x) = get("cache_creation_input_tokens") {
        a.cache_creation_input_tokens = a.cache_creation_input_tokens.max(x);
    }
    if let Some(x) = get("cache_read_input_tokens") {
        a.cache_read_input_tokens = a.cache_read_input_tokens.max(x);
    }
    if let Some(x) = get("output_tokens") {
        a.output_tokens = a.output_tokens.max(x);
    }
}

/// OpenAI-shape usage from a response body or the final stream chunk.
pub fn openai_usage(v: &Value, acc: &mut Option<UsageRecord>) {
    let u = &v["usage"];
    if !u.is_object() {
        return;
    }
    let prompt = u["prompt_tokens"].as_u64().unwrap_or(0);
    let cached = u["prompt_tokens_details"]["cached_tokens"]
        .as_u64()
        .unwrap_or(0)
        .min(prompt);
    *acc = Some(UsageRecord {
        input_tokens: prompt - cached,
        output_tokens: u["completion_tokens"].as_u64().unwrap_or(0),
        cache_creation_input_tokens: 0,
        cache_read_input_tokens: cached,
    });
}

type UsageTap = fn(&Value, &mut Option<UsageRecord>);

async fn forward(
    proxy: Proxy,
    token: String,
    grant: Grant,
    amount: Pusd,
    req: reqwest::RequestBuilder,
    stream: bool,
    tap: UsageTap,
) -> Response {
    let resp = match req.send().await {
        Ok(r) => r,
        Err(e) => {
            proxy.settle(&token, &grant, amount, None);
            return err(
                StatusCode::BAD_GATEWAY,
                "api_error",
                &format!("upstream unreachable: {}", e.without_url()),
            );
        }
    };
    forward_response(proxy, token, grant, amount, resp, stream, tap, Pusd::ZERO).await
}

/// Pass an upstream response back to the job, settling the call from its
/// usage (at least `floor`).
#[allow(clippy::too_many_arguments)]
async fn forward_response(
    proxy: Proxy,
    token: String,
    grant: Grant,
    amount: Pusd,
    resp: reqwest::Response,
    stream: bool,
    tap: UsageTap,
    floor: Pusd,
) -> Response {
    let status = StatusCode::from_u16(resp.status().as_u16()).unwrap_or(StatusCode::BAD_GATEWAY);
    let content_type = resp
        .headers()
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("application/json")
        .to_string();
    if !status.is_success() {
        // Provider errors are not billed.
        let body = resp.bytes().await.unwrap_or_default();
        proxy.settle(&token, &grant, amount, None);
        return Response::builder()
            .status(status)
            .header("content-type", content_type)
            .body(Body::from(body))
            .unwrap_or_else(|_| StatusCode::BAD_GATEWAY.into_response());
    }
    if !stream {
        let body = resp.bytes().await.unwrap_or_default();
        let mut usage = None;
        if let Ok(v) = serde_json::from_slice::<Value>(&body) {
            tap(&v, &mut usage);
        }
        proxy.settle_floor(&token, &grant, amount, Some(usage), floor);
        return Response::builder()
            .status(status)
            .header("content-type", content_type)
            .body(Body::from(body))
            .unwrap_or_else(|_| StatusCode::BAD_GATEWAY.into_response());
    }
    // Stream: pass every chunk through, reading usage from the SSE events,
    // and settle when the stream ends (or the client goes away).
    let (mut tx, rx) = futures::channel::mpsc::channel::<Result<Bytes, std::io::Error>>(32);
    tokio::spawn(async move {
        let mut resp = resp;
        let mut usage = None;
        let mut line = String::new();
        loop {
            match resp.chunk().await {
                Ok(Some(chunk)) => {
                    line.push_str(&String::from_utf8_lossy(&chunk));
                    while let Some(i) = line.find('\n') {
                        let l: String = line.drain(..=i).collect();
                        if let Some(data) = l.trim().strip_prefix("data:")
                            && let Ok(v) = serde_json::from_str::<Value>(data.trim())
                        {
                            tap(&v, &mut usage);
                        }
                    }
                    if tx.send(Ok(chunk)).await.is_err() {
                        break;
                    }
                }
                Ok(None) => break,
                Err(e) => {
                    let _ = tx
                        .send(Err(std::io::Error::other(e.without_url().to_string())))
                        .await;
                    break;
                }
            }
        }
        proxy.settle_floor(&token, &grant, amount, Some(usage), floor);
    });
    Response::builder()
        .status(status)
        .header("content-type", content_type)
        .body(Body::from_stream(rx))
        .unwrap_or_else(|_| StatusCode::BAD_GATEWAY.into_response())
}

fn reservation(proxy: &Proxy, model: &str, body_len: usize, max_tokens: u32) -> Pusd {
    // Request bytes (JSON and tool schemas included) at three bytes a token:
    // the first research jobs' calls settled at a tenth of a two-byte bound.
    let bound = (body_len as u64).div_ceil(3) + 64;
    proxy
        .prices
        .reservation(model, bound, max_tokens)
        .unwrap_or(Pusd(u64::MAX))
}

async fn anthropic(State(p): State<Proxy>, headers: HeaderMap, body: Bytes) -> Response {
    let Some(token) = token_of(&headers) else {
        return err(
            StatusCode::UNAUTHORIZED,
            "authentication_error",
            "missing job token",
        );
    };
    let Ok(mut v) = serde_json::from_slice::<Value>(&body) else {
        return err(
            StatusCode::BAD_REQUEST,
            "invalid_request_error",
            "body is not JSON",
        );
    };
    let model = v["model"].as_str().unwrap_or("").to_string();
    let cap = p
        .lock()
        .get(&token)
        .map(|(g, _)| g.max_output_tokens)
        .unwrap_or(1);
    let max_tokens = v["max_tokens"].as_u64().unwrap_or(1024).min(u64::from(cap)) as u32;
    v["max_tokens"] = json!(max_tokens);
    let amount = reservation(&p, &model, body.len(), max_tokens);
    let grant = match p.reserve(&token, &model, amount) {
        Ok(g) => g,
        Err(r) => return r.response(),
    };
    let Upstream::Anthropic {
        base_url,
        api_version,
        key,
    } = &grant.upstream
    else {
        p.settle(&token, &grant, amount, None);
        return err(
            StatusCode::BAD_REQUEST,
            "invalid_request_error",
            "wrong API for this job",
        );
    };
    v["model"] = json!(grant.upstream_model);
    let stream = v["stream"].as_bool().unwrap_or(false);
    let mut req = p
        .http
        .post(format!("{}/v1/messages", base_url.trim_end_matches('/')))
        .header("x-api-key", key.expose())
        .header(
            "anthropic-version",
            headers
                .get("anthropic-version")
                .and_then(|h| h.to_str().ok())
                .unwrap_or(api_version),
        )
        .header("content-type", "application/json")
        .timeout(Duration::from_secs(300))
        .json(&v);
    if let Some(b) = headers.get("anthropic-beta").and_then(|h| h.to_str().ok()) {
        req = req.header("anthropic-beta", b);
    }
    forward(
        p.clone(),
        token,
        grant,
        amount,
        req,
        stream,
        anthropic_usage,
    )
    .await
}

async fn openai(State(p): State<Proxy>, headers: HeaderMap, body: Bytes) -> Response {
    let Some(token) = token_of(&headers) else {
        return err(
            StatusCode::UNAUTHORIZED,
            "authentication_error",
            "missing job token",
        );
    };
    let Ok(mut v) = serde_json::from_slice::<Value>(&body) else {
        return err(
            StatusCode::BAD_REQUEST,
            "invalid_request_error",
            "body is not JSON",
        );
    };
    let model = v["model"].as_str().unwrap_or("").to_string();
    let cap = p
        .lock()
        .get(&token)
        .map(|(g, _)| g.max_output_tokens)
        .unwrap_or(1);
    let asked = v["max_completion_tokens"]
        .as_u64()
        .or(v["max_tokens"].as_u64())
        .unwrap_or(1024);
    let max_tokens = asked.min(u64::from(cap)) as u32;
    if let Value::Object(m) = &mut v {
        m.remove("max_completion_tokens");
        m.insert("max_tokens".into(), json!(max_tokens));
    }
    // Price by the job's model id (open models are priced under their arena
    // id, e.g. `opencode/qwen3`, while the job names the upstream model).
    let priced = p
        .lock()
        .get(&token)
        .map(|(g, _)| g.model.clone())
        .unwrap_or_else(|| model.clone());
    let amount = reservation(&p, &priced, body.len(), max_tokens);
    let grant = match p.reserve(&token, &model, amount) {
        Ok(g) => g,
        Err(r) => return r.response(),
    };
    if let Upstream::X402 {
        base_url,
        provider,
        role,
        venice,
        payer,
    } = &grant.upstream
    {
        let (base_url, provider, role, venice, payer) = (
            base_url.clone(),
            provider.clone(),
            role.clone(),
            *venice,
            payer.clone(),
        );
        v["model"] = json!(grant.upstream_model);
        let stream = v["stream"].as_bool().unwrap_or(false);
        if stream {
            v["stream_options"] = json!({"include_usage": true});
        }
        return x402_call(
            p.clone(),
            token,
            grant,
            amount,
            v,
            stream,
            X402Call {
                base_url,
                provider,
                role,
                venice,
                payer,
            },
        )
        .await;
    }
    let Upstream::OpenAi { base_url, key } = &grant.upstream else {
        p.settle(&token, &grant, amount, None);
        return err(
            StatusCode::BAD_REQUEST,
            "invalid_request_error",
            "wrong API for this job",
        );
    };
    v["model"] = json!(grant.upstream_model);
    let stream = v["stream"].as_bool().unwrap_or(false);
    if stream {
        // Ask for the usage chunk at the end of the stream.
        v["stream_options"] = json!({"include_usage": true});
    }
    let req = p
        .http
        .post(format!(
            "{}/chat/completions",
            base_url.trim_end_matches('/')
        ))
        .bearer_auth(key.expose())
        .header("content-type", "application/json")
        .timeout(Duration::from_secs(300))
        .json(&v);
    forward(p.clone(), token, grant, amount, req, stream, openai_usage).await
}

struct X402Call {
    base_url: String,
    provider: String,
    role: String,
    venice: bool,
    payer: std::sync::Arc<dyn jlbrk_llm::Payer>,
}

/// A call to a wallet-paid host: pay the 402 (or sign in and top up the
/// prepaid balance) from the research agent's wallet, log the payment, and
/// settle the call at no less than what it paid.
async fn x402_call(
    p: Proxy,
    token: String,
    grant: Grant,
    amount: Pusd,
    v: Value,
    stream: bool,
    c: X402Call,
) -> Response {
    let url = format!("{}/chat/completions", c.base_url.trim_end_matches('/'));
    let domain = c
        .base_url
        .split("://")
        .nth(1)
        .and_then(|r| r.split('/').next())
        .unwrap_or_default()
        .to_string();
    let build = |extra: &[(String, String)]| {
        let mut rb = p
            .http
            .post(&url)
            .header("content-type", "application/json")
            .timeout(Duration::from_secs(300))
            .json(&v);
        for (k, val) in extra {
            rb = rb.header(k, val);
        }
        rb
    };
    let fail = |m: String| {
        p.settle(&token, &grant, amount, None);
        err(StatusCode::BAD_GATEWAY, "api_error", &m)
    };
    let mut paid: Vec<jlbrk_llm::Paid> = Vec::new();
    let resp = if c.venice {
        let si = match c.payer.sign_in(&c.role, &c.provider, &domain, &url).await {
            Ok(h) => h,
            Err(e) => return fail(e.to_string()),
        };
        let first = match build(&[si]).send().await {
            Ok(r) => r,
            Err(e) => return fail(e.without_url().to_string()),
        };
        if first.status().as_u16() != 402 {
            first
        } else {
            let body = first.text().await.unwrap_or_default();
            if !body.to_lowercase().contains("balance") {
                p.settle(&token, &grant, amount, None);
                return err(StatusCode::PAYMENT_REQUIRED, "billing_error", &body);
            }
            let top_up = format!("{}/x402/top-up", c.base_url.trim_end_matches('/'));
            match c.payer.top_up(&c.role, &c.provider, &top_up).await {
                Ok(t) => paid.push(t),
                Err(e) => return fail(e.to_string()),
            }
            let si = match c.payer.sign_in(&c.role, &c.provider, &domain, &url).await {
                Ok(h) => h,
                Err(e) => return fail(e.to_string()),
            };
            match build(&[si]).send().await {
                Ok(r) => r,
                Err(e) => return fail(e.without_url().to_string()),
            }
        }
    } else {
        let first = match build(&[]).send().await {
            Ok(r) => r,
            Err(e) => return fail(e.without_url().to_string()),
        };
        if first.status().as_u16() != 402 {
            first
        } else {
            let header = first
                .headers()
                .get("payment-required")
                .and_then(|h| h.to_str().ok())
                .map(str::to_string);
            let body = first.text().await.unwrap_or_default();
            let challenge = jlbrk_llm::PaymentChallenge { header, body };
            let (pay_header, mut record) =
                match c.payer.pay(&c.role, &c.provider, &url, &challenge).await {
                    Ok(x) => x,
                    Err(e) => {
                        p.settle(&token, &grant, amount, None);
                        return err(
                            StatusCode::PAYMENT_REQUIRED,
                            "billing_error",
                            &e.to_string(),
                        );
                    }
                };
            let second = build(&[pay_header]).send().await;
            let second = match second {
                Ok(r) => r,
                Err(e) => {
                    p.log_payment(&grant, &record, true);
                    p.settle_floor(&token, &grant, amount, Some(None), Pusd(record.usd_pusd));
                    return err(
                        StatusCode::BAD_GATEWAY,
                        "api_error",
                        &e.without_url().to_string(),
                    );
                }
            };
            let settlement = second
                .headers()
                .get("payment-response")
                .and_then(|h| h.to_str().ok())
                .map(str::to_string);
            c.payer.settled(&mut record, settlement.as_deref());
            paid.push(record);
            second
        }
    };
    let floor: u64 = paid
        .iter()
        .filter(|x| x.kind == "per_request")
        .map(|x| x.usd_pusd)
        .sum();
    for x in &paid {
        p.log_payment(&grant, x, false);
    }
    forward_response(
        p.clone(),
        token,
        grant,
        amount,
        resp,
        stream,
        openai_usage,
        Pusd(floor),
    )
    .await
}

impl Proxy {
    fn log_payment(&self, grant: &Grant, x: &jlbrk_llm::Paid, then_failed: bool) {
        self.log
            .append(
                &EpochId::research(),
                Stream::Ops,
                &EpochClock::start_now(),
                &EventKind::X402Payment(jlbrk_core::event::X402Payment {
                    ledger: None,
                    call_id: None,
                    role: x.role.clone(),
                    provider: x.provider.clone(),
                    kind: x.kind.clone(),
                    network: x.network.clone(),
                    amount_atomic: x.amount_atomic,
                    usd_pusd: x.usd_pusd,
                    pay_to: x.pay_to.clone(),
                    tx_sig: x.tx_sig.clone(),
                    settled: x.settled,
                    then_failed,
                }),
            )
            .ok();
        let _ = grant;
    }
}

/// A tiny cancellation handle (the crate does not depend on tokio-util).
pub mod tokio_util_cancel {
    use std::sync::Arc;
    use tokio::sync::watch;

    #[derive(Clone)]
    pub struct Stop(Arc<watch::Sender<bool>>, watch::Receiver<bool>);

    impl Default for Stop {
        fn default() -> Self {
            let (tx, rx) = watch::channel(false);
            Self(Arc::new(tx), rx)
        }
    }

    impl Stop {
        pub fn stop(&self) {
            let _ = self.0.send(true);
        }

        pub async fn wait(mut self) {
            while !*self.1.borrow() {
                if self.1.changed().await.is_err() {
                    return;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use jlbrk_core::config::Config;
    use jlbrk_store::{Store, StoreIdentity};
    use std::path::Path;

    fn proxy(dir: &Path) -> Proxy {
        let root = Config::find_root(Path::new(env!("CARGO_MANIFEST_DIR"))).unwrap();
        let cfg = Config::load_with_cluster_override(&root, None).unwrap();
        let log = EventLog::new(
            Store::open_in_memory(&StoreIdentity {
                cluster: "devnet".into(),
                mint: String::new(),
            })
            .unwrap(),
        );
        Proxy::new(
            log,
            Arc::new(PriceTable::from_config(&cfg.prices).unwrap()),
            dir.join("PAUSED"),
        )
    }

    fn grant(allowance: f64) -> Grant {
        Grant {
            agent_id: "res_a".into(),
            job_id: "job1".into(),
            model: "claude-sonnet-5-5".into(),
            upstream_model: "claude-sonnet-5-5".into(),
            upstream: Upstream::Anthropic {
                // Nothing listens here: tests never reach a network.
                base_url: "http://127.0.0.1:9".into(),
                api_version: "2026-10-21".into(),
                key: Secret::new("test".into()),
            },
            allowance: Pusd::from_usd(allowance).unwrap(),
            day_left: Pusd::from_usd(1.0).unwrap(),
            max_calls: 3,
            max_per_call: Pusd::from_usd(0.10).unwrap(),
            max_output_tokens: 2000,
        }
    }

    #[test]
    fn calls_are_refused_off_the_allowlist_over_the_caps_and_when_paused() {
        let dir = tempfile::tempdir().unwrap();
        let p = proxy(dir.path());
        p.grant("tok", grant(0.05));
        let small = Pusd::from_usd(0.01).unwrap();
        // Unknown token, other model.
        assert!(p.reserve("nope", "claude-sonnet-5-5", small).is_err());
        let r = p.reserve("tok", "claude-opus-5-5", small).unwrap_err();
        assert_eq!(r.status(), StatusCode::FORBIDDEN);
        // Per-call cap.
        let r = p
            .reserve("tok", "claude-sonnet-5-5", Pusd::from_usd(0.2).unwrap())
            .unwrap_err();
        assert_eq!(r.status(), StatusCode::PAYMENT_REQUIRED);
        // The allowance counts what is reserved but not yet settled.
        let g = p
            .reserve("tok", "claude-sonnet-5-5", Pusd::from_usd(0.03).unwrap())
            .unwrap();
        assert!(
            p.reserve("tok", "claude-sonnet-5-5", Pusd::from_usd(0.03).unwrap())
                .is_err()
        );
        // Settled below the reservation: room again, and the charge is logged.
        p.settle(
            "tok",
            &g,
            Pusd::from_usd(0.03).unwrap(),
            Some(Some(UsageRecord {
                input_tokens: 1000,
                output_tokens: 100,
                cache_creation_input_tokens: 0,
                cache_read_input_tokens: 0,
            })),
        );
        let (spent, calls) = p.spent("tok").unwrap();
        assert_eq!(calls, 1);
        assert!(spent > Pusd::ZERO && spent < Pusd::from_usd(0.01).unwrap());
        let charges = p.log.events(&EpochId::research(), Stream::Ops).unwrap();
        assert_eq!(charges.len(), 1);
        p.reserve("tok", "claude-sonnet-5-5", small).unwrap();
        // The kill switch refuses everything.
        std::fs::write(dir.path().join("PAUSED"), "").unwrap();
        let r = p.reserve("tok", "claude-sonnet-5-5", small).unwrap_err();
        assert_eq!(r.status(), StatusCode::SERVICE_UNAVAILABLE);
        std::fs::remove_file(dir.path().join("PAUSED")).unwrap();
        // The job's call count (refused calls do not use it up).
        p.reserve("tok", "claude-sonnet-5-5", small).unwrap();
        assert!(p.reserve("tok", "claude-sonnet-5-5", small).is_err());
    }

    #[tokio::test]
    async fn an_open_model_is_priced_by_its_arena_id() {
        // The job names the upstream model ("haiku-standin"); the price table
        // knows it as "x402test/haiku-standin". The call must be priced (and
        // reach the upstream, unreachable here), not refused as unpriced.
        let dir = tempfile::tempdir().unwrap();
        let p = proxy(dir.path());
        let mut g = grant(0.05);
        g.model = "x402test/haiku-standin".into();
        g.upstream_model = "haiku-standin".into();
        g.upstream = Upstream::OpenAi {
            base_url: "http://127.0.0.1:9/v1".into(),
            key: Secret::new("test".into()),
        };
        p.grant("tok", g);
        let mut h = HeaderMap::new();
        h.insert("authorization", "Bearer tok".parse().unwrap());
        let body = json!({"model": "haiku-standin", "max_tokens": 200,
            "messages": [{"role": "user", "content": "hi"}]});
        let r = openai(State(p.clone()), h, Bytes::from(body.to_string())).await;
        assert_eq!(r.status(), StatusCode::BAD_GATEWAY);
        // The reservation was released: nothing spent, one call used.
        let (spent, calls) = p.spent("tok").unwrap();
        assert_eq!((spent, calls), (Pusd::ZERO, 1));
    }

    #[test]
    fn usage_is_read_from_bodies_and_stream_events() {
        let mut u = None;
        anthropic_usage(
            &json!({"type": "message_start", "message": {"usage": {"input_tokens": 10,
                "cache_read_input_tokens": 90, "output_tokens": 1}}}),
            &mut u,
        );
        anthropic_usage(
            &json!({"type": "message_delta", "usage": {"output_tokens": 40}}),
            &mut u,
        );
        let u = u.unwrap();
        assert_eq!(
            (u.input_tokens, u.cache_read_input_tokens, u.output_tokens),
            (10, 90, 40)
        );
        let mut o = None;
        openai_usage(
            &json!({"choices": [], "usage": {"prompt_tokens": 100,
            "completion_tokens": 7, "prompt_tokens_details": {"cached_tokens": 60}}}),
            &mut o,
        );
        let o = o.unwrap();
        assert_eq!(
            (o.input_tokens, o.cache_read_input_tokens, o.output_tokens),
            (40, 60, 7)
        );
        let mut none = None;
        openai_usage(&json!({"choices": [{"delta": {}}]}), &mut none);
        assert!(none.is_none());
    }
}
