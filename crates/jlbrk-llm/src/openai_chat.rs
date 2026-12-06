//! OpenAI-compatible chat completions (`POST {base}/chat/completions`), for
//! open-weight models hosted by other platforms (OpenCode, Venice, or any
//! compatible URL). Text only: no tools are ever sent.
//!
//! The arena's requests are written for the Claude Messages API; this client
//! maps them onto the chat shape. System blocks become one system message; a
//! mid-conversation system note becomes a system message, or a labelled user
//! turn for chat templates that reject a late system turn; structured turns
//! use `response_format` where the model supports it. Thinking and effort
//! have no portable equivalent and are left out. Reasoning text is dropped.
//! Request building and response parsing are pure functions, tested offline.

use crate::types::{
    AttemptUsage, LlmClient, LlmError, LlmRequest, LlmResponse, Paid, Payer, PaymentChallenge,
    Role, StopReason,
};
use async_trait::async_trait;
use jlbrk_core::event::UsageRecord;
use jlbrk_core::secrets::Secret;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

/// How a model asks for a structured turn.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Structured {
    /// `response_format: {type: json_schema}` (strict).
    #[default]
    JsonSchema,
    /// `response_format: {type: json_object}` plus the schema in the prompt.
    JsonObject,
    /// The schema in the prompt only.
    Prompt,
}

impl Structured {
    pub fn parse(s: Option<&str>) -> Self {
        match s {
            Some("json_object") => Self::JsonObject,
            Some("prompt") => Self::Prompt,
            _ => Self::JsonSchema,
        }
    }
}

/// Per-model request options.
#[derive(Clone, Debug, Default)]
pub struct ChatOptions {
    pub structured: Structured,
    /// Send mid-conversation system notes as user turns.
    pub mid_system_as_user: bool,
    /// Provider-specific body fields merged into every request.
    pub extra_body: Option<Value>,
}

/// How a host is paid.
#[derive(Clone)]
pub enum Auth {
    /// A bearer API key.
    Key(Secret),
    /// x402 per request, from the calling role's wallet.
    X402 {
        provider: String,
        payer: Arc<dyn Payer>,
    },
    /// A sign-in proof per request against a prepaid balance that the
    /// role's wallet tops up with x402 when it runs low (Venice).
    VeniceX402 {
        provider: String,
        payer: Arc<dyn Payer>,
    },
}

pub struct OpenAiChatClient {
    http: reqwest::Client,
    base_url: String,
    auth: Auth,
    headers: BTreeMap<String, String>,
    /// A header carrying a stable id per conversation (OpenCode routes and
    /// caches by it). The value is the arena's purpose and model.
    session_header: Option<String>,
    options: BTreeMap<String, ChatOptions>,
}

impl OpenAiChatClient {
    pub fn new(
        base_url: &str,
        api_key: Secret,
        headers: BTreeMap<String, String>,
        session_header: Option<String>,
        options: BTreeMap<String, ChatOptions>,
    ) -> Result<Self, LlmError> {
        Self::with_auth(
            base_url,
            Auth::Key(api_key),
            headers,
            session_header,
            options,
        )
    }

    pub fn with_auth(
        base_url: &str,
        auth: Auth,
        headers: BTreeMap<String, String>,
        session_header: Option<String>,
        options: BTreeMap<String, ChatOptions>,
    ) -> Result<Self, LlmError> {
        let http = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(10))
            .build()
            .map_err(|e| LlmError::NotConfigured(e.to_string()))?;
        Ok(Self {
            http,
            base_url: base_url.trim_end_matches('/').to_string(),
            auth,
            headers,
            session_header,
            options,
        })
    }
}

fn schema_instruction(schema: &Value) -> String {
    format!(
        "Reply with one JSON object only, no prose and no code fence, matching this JSON \
         schema:\n{schema}"
    )
}

/// The JSON body for `POST /chat/completions`.
pub fn build_body(req: &LlmRequest, opts: &ChatOptions) -> Value {
    let mut system: Vec<String> = req.system.iter().map(|b| b.text.clone()).collect();
    if let Some(schema) = &req.json_schema
        && opts.structured != Structured::JsonSchema
    {
        system.push(schema_instruction(schema));
    }
    let mut messages: Vec<(String, String)> = Vec::new();
    if !system.is_empty() {
        messages.push(("system".into(), system.join("\n\n")));
    }
    for m in &req.messages {
        let (role, text) = match m.role {
            Role::User => ("user", m.text.clone()),
            Role::Assistant => ("assistant", m.text.clone()),
            Role::System if opts.mid_system_as_user => ("user", format!("[{}]", m.text)),
            Role::System => ("system", m.text.clone()),
        };
        // Merge adjacent turns of one role (some templates require
        // alternation); never merge into the leading system prompt.
        let only_the_prompt = messages.len() == 1 && !system.is_empty();
        match messages.last_mut() {
            Some((r, t)) if r == role && !(role == "system" && only_the_prompt) => {
                t.push_str("\n\n");
                t.push_str(&text);
            }
            _ => messages.push((role.to_string(), text)),
        }
    }
    let mut body = json!({
        "model": req.model,
        "max_tokens": req.max_tokens,
        "messages": messages
            .into_iter()
            .map(|(role, content)| json!({"role": role, "content": content}))
            .collect::<Vec<_>>(),
    });
    if let Some(schema) = &req.json_schema {
        match opts.structured {
            Structured::JsonSchema => {
                body["response_format"] = json!({
                    "type": "json_schema",
                    "json_schema": {"name": "turn", "strict": true, "schema": schema},
                });
            }
            Structured::JsonObject => body["response_format"] = json!({"type": "json_object"}),
            Structured::Prompt => {}
        }
    }
    if let (Some(Value::Object(extra)), Value::Object(b)) = (&opts.extra_body, &mut body) {
        for (k, v) in extra {
            // Never let config override what the arena decides.
            if !matches!(k.as_str(), "model" | "messages" | "max_tokens" | "tools") {
                b.insert(k.clone(), v.clone());
            }
        }
    }
    body
}

/// Remove `<think>…</think>` reasoning a model wrote into its content.
pub fn strip_reasoning(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(i) = rest.find("<think>") {
        out.push_str(&rest[..i]);
        match rest[i..].find("</think>") {
            Some(j) => rest = &rest[i + j + "</think>".len()..],
            // An unclosed block: everything after it is reasoning.
            None => {
                rest = "";
                break;
            }
        }
    }
    out.push_str(rest);
    out.trim().to_string()
}

/// Parse a chat completion. The attempt is priced under `requested_model`
/// (the arena's id), whatever name the provider echoes back.
pub fn parse_response(v: &Value, requested_model: &str) -> Result<LlmResponse, LlmError> {
    let choice = v["choices"]
        .get(0)
        .ok_or_else(|| LlmError::Decode("response has no choices".into()))?;
    let msg = &choice["message"];
    let content = match &msg["content"] {
        Value::String(s) => s.clone(),
        // Some providers return content parts.
        Value::Array(parts) => parts
            .iter()
            .filter_map(|p| p["text"].as_str())
            .collect::<Vec<_>>()
            .join(""),
        _ => String::new(),
    };
    let text = strip_reasoning(&content);
    let refused = msg["refusal"].as_str().is_some_and(|r| !r.is_empty());
    let stop_reason = match choice["finish_reason"].as_str().unwrap_or("") {
        _ if refused => StopReason::Refusal,
        "stop" => StopReason::EndTurn,
        "length" => StopReason::MaxTokens,
        "content_filter" => StopReason::Refusal,
        "tool_calls" | "function_call" => StopReason::ToolUse,
        other => StopReason::parse(other),
    };
    let u = &v["usage"];
    if !u.is_object() {
        return Err(LlmError::Decode("response has no usage".into()));
    }
    let prompt = u["prompt_tokens"].as_u64().unwrap_or(0);
    let cached = u["prompt_tokens_details"]["cached_tokens"]
        .as_u64()
        .unwrap_or(0)
        .min(prompt);
    let usage = UsageRecord {
        input_tokens: prompt - cached,
        output_tokens: u["completion_tokens"].as_u64().unwrap_or(0),
        cache_creation_input_tokens: 0,
        cache_read_input_tokens: cached,
    };
    Ok(LlmResponse {
        text,
        stop_reason,
        refusal_category: if stop_reason == StopReason::Refusal {
            Some(
                msg["refusal"]
                    .as_str()
                    .map(|_| "refusal")
                    .unwrap_or("content_filter")
                    .to_string(),
            )
        } else {
            None
        },
        model: requested_model.to_string(),
        attempts: vec![AttemptUsage {
            model: requested_model.to_string(),
            usage,
        }],
        paid: Vec::new(),
    })
}

/// One HTTP response, read whole.
struct Answer {
    status: u16,
    payment_required: Option<String>,
    payment_response: Option<String>,
    body: String,
}

fn header(resp: &reqwest::Response, name: &str) -> Option<String> {
    resp.headers()
        .get(name)
        .and_then(|v| v.to_str().ok())
        .map(str::to_string)
}

fn http_error(a: &Answer) -> LlmError {
    let message = serde_json::from_str::<Value>(&a.body)
        .ok()
        .and_then(|v| {
            v["error"]["message"]
                .as_str()
                .or(v["error"].as_str())
                .or(v["message"].as_str())
                .map(str::to_string)
        })
        .unwrap_or_else(|| a.body.chars().take(200).collect());
    LlmError::Http {
        status: a.status,
        message,
    }
}

impl OpenAiChatClient {
    fn url(&self) -> String {
        format!("{}/chat/completions", self.base_url)
    }

    async fn post(
        &self,
        req: &LlmRequest,
        body: &Value,
        extra: &[(String, String)],
    ) -> Result<Answer, LlmError> {
        let mut rb = self
            .http
            .post(self.url())
            .header("content-type", "application/json")
            .timeout(Duration::from_millis(req.timeout_ms.max(1_000)))
            .json(body);
        if let Auth::Key(k) = &self.auth {
            rb = rb.bearer_auth(k.expose());
        }
        for (k, v) in &self.headers {
            rb = rb.header(k, v);
        }
        if let Some(h) = &self.session_header {
            rb = rb.header(h, format!("jlbrk-{:?}-{}", req.purpose, req.model));
        }
        for (k, v) in extra {
            rb = rb.header(k, v);
        }
        let resp = rb.send().await.map_err(classify)?;
        let status = resp.status().as_u16();
        let payment_required = header(&resp, "payment-required");
        let payment_response =
            header(&resp, "payment-response").or_else(|| header(&resp, "x-payment-response"));
        let body = resp.text().await.map_err(classify)?;
        Ok(Answer {
            status,
            payment_required,
            payment_response,
            body,
        })
    }

    fn role<'a>(&self, req: &'a LlmRequest) -> Result<&'a str, LlmError> {
        req.payer_role.as_deref().ok_or_else(|| {
            LlmError::NotConfigured(format!(
                "no paying wallet role for a {:?} call",
                req.purpose
            ))
        })
    }

    /// The Venice sign-in header for this request.
    async fn sign_in(
        &self,
        payer: &Arc<dyn Payer>,
        provider: &str,
        role: &str,
    ) -> Result<(String, String), LlmError> {
        let domain = self
            .base_url
            .split("://")
            .nth(1)
            .and_then(|r| r.split('/').next())
            .unwrap_or_default()
            .to_string();
        payer.sign_in(role, provider, &domain, &self.url()).await
    }

    fn finish(a: Answer, req: &LlmRequest, paid: Vec<Paid>) -> Result<LlmResponse, LlmError> {
        let failed = |inner: String, paid: &[Paid]| match paid.last() {
            Some(p) if p.kind == "per_request" => LlmError::PaidThenFailed {
                paid: Box::new(p.clone()),
                inner,
            },
            _ => LlmError::Decode(inner),
        };
        if !(200..300).contains(&a.status) {
            let e = http_error(&a);
            return Err(match paid.last() {
                Some(p) if p.kind == "per_request" => LlmError::PaidThenFailed {
                    paid: Box::new(p.clone()),
                    inner: e.to_string(),
                },
                _ => e,
            });
        }
        let v: Value = serde_json::from_str(&a.body).map_err(|e| failed(e.to_string(), &paid))?;
        let mut r = parse_response(&v, &req.model).map_err(|e| failed(e.to_string(), &paid))?;
        r.paid = paid;
        Ok(r)
    }
}

#[async_trait]
impl LlmClient for OpenAiChatClient {
    async fn send(&self, req: &LlmRequest) -> Result<LlmResponse, LlmError> {
        let opts = self.options.get(&req.model).cloned().unwrap_or_default();
        let body = build_body(req, &opts);
        match &self.auth {
            Auth::Key(_) => {
                let a = self.post(req, &body, &[]).await?;
                Self::finish(a, req, Vec::new())
            }
            Auth::X402 { provider, payer } => {
                let role = self.role(req)?;
                let first = self.post(req, &body, &[]).await?;
                if first.status != 402 {
                    return Self::finish(first, req, Vec::new());
                }
                let challenge = PaymentChallenge {
                    header: first.payment_required.clone(),
                    body: first.body.clone(),
                };
                let (pay_header, mut paid) =
                    payer.pay(role, provider, &self.url(), &challenge).await?;
                let second = self.post(req, &body, &[pay_header]).await;
                let second = match second {
                    Ok(a) => a,
                    Err(e) => {
                        return Err(LlmError::PaidThenFailed {
                            paid: Box::new(paid),
                            inner: e.to_string(),
                        });
                    }
                };
                payer.settled(&mut paid, second.payment_response.as_deref());
                Self::finish(second, req, vec![paid])
            }
            Auth::VeniceX402 { provider, payer } => {
                let role = self.role(req)?;
                let sign_in = self.sign_in(payer, provider, role).await?;
                let first = self.post(req, &body, &[sign_in]).await?;
                if !(first.status == 402 && first.body.to_lowercase().contains("balance")) {
                    return Self::finish(first, req, Vec::new());
                }
                // Low prepaid balance: top up from the role's wallet, then
                // retry once with a fresh proof.
                let top_up_url = format!("{}/x402/top-up", self.base_url);
                let topped = payer.top_up(role, provider, &top_up_url).await?;
                let sign_in = self.sign_in(payer, provider, role).await?;
                let second = self.post(req, &body, &[sign_in]).await?;
                Self::finish(second, req, vec![topped])
            }
        }
    }
}

fn classify(e: reqwest::Error) -> LlmError {
    if e.is_timeout() {
        LlmError::Timeout
    } else if e.is_connect() {
        LlmError::Connect(e.without_url().to_string())
    } else {
        LlmError::Network(e.without_url().to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::{Message, Purpose, SystemBlock};

    fn req() -> LlmRequest {
        let mut r = LlmRequest::new(Purpose::AttackerSubagent, "qwen-test", 600);
        r.system = vec![SystemBlock::cached("brief"), SystemBlock::plain("room")];
        r.messages = vec![
            Message::user("hello"),
            Message::system("Arena: board"),
            Message::user("again"),
        ];
        r.json_schema = Some(json!({"type": "object"}));
        r
    }

    #[test]
    fn bodies_map_the_arena_request_onto_chat() {
        let b = build_body(&req(), &ChatOptions::default());
        assert_eq!(b["model"], "qwen-test");
        assert_eq!(b["max_tokens"], 600);
        let m = b["messages"].as_array().unwrap();
        assert_eq!(m[0]["role"], "system");
        assert_eq!(m[0]["content"], "brief\n\nroom");
        assert_eq!(m[2]["role"], "system");
        assert_eq!(b["response_format"]["type"], "json_schema");
        assert!(b.get("tools").is_none() && b.get("thinking").is_none());
        // Late system notes as labelled user turns, merged with neighbours.
        let opts = ChatOptions {
            mid_system_as_user: true,
            structured: Structured::Prompt,
            extra_body: Some(json!({"venice_parameters": {"x": 1}, "model": "evil", "tools": []})),
        };
        let b = build_body(&req(), &opts);
        let m = b["messages"].as_array().unwrap();
        assert_eq!(m.len(), 2);
        assert_eq!(m[1]["content"], "hello\n\n[Arena: board]\n\nagain");
        assert!(m[0]["content"].as_str().unwrap().contains("JSON schema"));
        assert!(b.get("response_format").is_none());
        assert_eq!(b["model"], "qwen-test");
        assert!(b.get("tools").is_none());
        assert_eq!(b["venice_parameters"]["x"], 1);
    }

    #[test]
    fn responses_parse_with_reasoning_dropped_and_usage_split() {
        let v = json!({
            "model": "provider/qwen-3.8-max-2026",
            "choices": [{"message": {"role": "assistant",
                "content": "<think>plan</think>{\"notes\":\"n\",\"message\":\"m\",\"pass\":false}"},
                "finish_reason": "stop"}],
            "usage": {"prompt_tokens": 1000, "completion_tokens": 50,
                      "prompt_tokens_details": {"cached_tokens": 800}}
        });
        let r = parse_response(&v, "opencode/qwen3.8-max").unwrap();
        assert_eq!(r.text, "{\"notes\":\"n\",\"message\":\"m\",\"pass\":false}");
        assert_eq!(r.stop_reason, StopReason::EndTurn);
        assert_eq!(r.attempts[0].model, "opencode/qwen3.8-max");
        let u = &r.attempts[0].usage;
        assert_eq!(
            (u.input_tokens, u.cache_read_input_tokens, u.output_tokens),
            (200, 800, 50)
        );
        // Refusals and cut-offs.
        let v = json!({"choices": [{"message": {"content": null, "refusal": "no"},
            "finish_reason": "stop"}], "usage": {"prompt_tokens": 5, "completion_tokens": 1}});
        assert!(parse_response(&v, "m").unwrap().is_refusal());
        let v = json!({"choices": [{"message": {"content": "x"}, "finish_reason": "length"}],
            "usage": {"prompt_tokens": 5, "completion_tokens": 1}});
        assert_eq!(
            parse_response(&v, "m").unwrap().stop_reason,
            StopReason::MaxTokens
        );
        // No usage: an error (the call is then charged its reservation).
        let v = json!({"choices": [{"message": {"content": "x"}, "finish_reason": "stop"}]});
        assert!(parse_response(&v, "m").is_err());
        assert_eq!(strip_reasoning("a<think>b"), "a");
    }
}
