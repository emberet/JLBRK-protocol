//! A local x402 seller and facilitator for rehearsals and tests (loopback
//! only). It speaks the OpenAI chat API, charges a fixed USDC price per
//! request with the `exact` Solana scheme, checks each payment like a real
//! facilitator, settles it (on devnet: co-signs as fee payer and submits;
//! in tests: a fake), and answers through an `Answerer` (on devnet, Claude
//! Haiku standing in for an open model).
//!
//! Drills: a seller that overprices, one that settles and then loses the
//! reply, one that never settles. A mock Venice (sign-in plus prepaid
//! top-ups) is here too.

use crate::x402::{self, PaymentRequired, Requirement, Settlement};
use async_trait::async_trait;
use axum::Router;
use axum::body::Bytes;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use jlbrk_chain::Pubkey;
use serde_json::{Value, json};
use solana_transaction::versioned::VersionedTransaction;
use std::sync::{Arc, Mutex};

/// Settles a verified payment; returns the transaction signature.
#[async_trait]
pub trait Facilitator: Send + Sync {
    fn fee_payer(&self) -> Pubkey;
    async fn settle(&self, tx: VersionedTransaction) -> Result<String, String>;
}

/// Produces the chat completion for a paid request.
#[async_trait]
pub trait Answerer: Send + Sync {
    async fn answer(&self, request: &Value) -> Result<Value, String>;
}

/// A canned answer (tests).
pub struct Canned(pub String);

#[async_trait]
impl Answerer for Canned {
    async fn answer(&self, _: &Value) -> Result<Value, String> {
        Ok(json!({
            "choices": [{"message": {"role": "assistant", "content": self.0}, "finish_reason": "stop"}],
            "usage": {"prompt_tokens": 100, "completion_tokens": 20},
        }))
    }
}

/// A facilitator that only checks (tests).
pub struct FakeFacilitator {
    pub key: Pubkey,
    pub settled: Mutex<u32>,
}

#[async_trait]
impl Facilitator for FakeFacilitator {
    fn fee_payer(&self) -> Pubkey {
        self.key
    }
    async fn settle(&self, tx: VersionedTransaction) -> Result<String, String> {
        *self.settled.lock().unwrap_or_else(|e| e.into_inner()) += 1;
        Ok(tx
            .signatures
            .get(1)
            .map(|s| s.to_string())
            .unwrap_or_default())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Drill {
    None,
    /// Quote far above any sane per-request cap.
    Overprice,
    /// Settle the payment, then fail the reply.
    LoseReply,
    /// Take the payment header but never settle (answer 502).
    NeverSettle,
}

#[derive(Clone)]
pub struct Seller {
    pub network: String,
    pub mint: Pubkey,
    pub pay_to: Pubkey,
    pub price_atomic: u64,
    pub drill: Drill,
    pub facilitator: Arc<dyn Facilitator>,
    pub answerer: Arc<dyn Answerer>,
}

impl Seller {
    fn requirement(&self) -> Requirement {
        Requirement {
            scheme: "exact".into(),
            network: self.network.clone(),
            amount: if self.drill == Drill::Overprice {
                (self.price_atomic * 1000).to_string()
            } else {
                self.price_atomic.to_string()
            },
            asset: self.mint.to_string(),
            pay_to: self.pay_to.to_string(),
            max_timeout_seconds: 60,
            resource: None,
            extra: json!({"feePayer": self.facilitator.fee_payer().to_string(), "name": "USDC"}),
        }
    }

    pub fn router(self) -> Router {
        Router::new()
            .route("/v1/chat/completions", post(chat))
            .with_state(self)
    }
}

fn payment_required(s: &Seller) -> Response {
    let req = PaymentRequired {
        x402_version: 2,
        error: Some("payment required".into()),
        resource: json!({"url": "/v1/chat/completions"}),
        accepts: vec![s.requirement()],
    };
    (
        StatusCode::PAYMENT_REQUIRED,
        [("payment-required", x402::encode_required(&req))],
        axum::Json(serde_json::to_value(&req).unwrap_or_default()),
    )
        .into_response()
}

async fn chat(State(s): State<Seller>, headers: HeaderMap, body: Bytes) -> Response {
    let pay = headers
        .get("payment-signature")
        .or_else(|| headers.get("x-payment"))
        .and_then(|v| v.to_str().ok());
    let Some(pay) = pay else {
        return payment_required(&s);
    };
    let received = match x402::parse_payment_header(pay) {
        Ok(r) => r,
        Err(e) => {
            eprintln!("seller: unreadable payment: {e}");
            return (StatusCode::PAYMENT_REQUIRED, e.to_string()).into_response();
        }
    };
    if let Err(e) = x402::verify_payment(
        &received.tx,
        &s.facilitator.fee_payer(),
        &s.mint,
        &s.pay_to,
        s.price_atomic,
    ) {
        eprintln!("seller: payment refused: {e}");
        return (StatusCode::PAYMENT_REQUIRED, e.to_string()).into_response();
    }
    if s.drill == Drill::NeverSettle {
        return (StatusCode::BAD_GATEWAY, "facilitator unavailable").into_response();
    }
    let tx_sig = match s.facilitator.settle(received.tx).await {
        Ok(sig) => sig,
        Err(e) => {
            eprintln!("seller: settlement failed: {e}");
            return (
                StatusCode::PAYMENT_REQUIRED,
                format!("settlement failed: {e}"),
            )
                .into_response();
        }
    };
    let settlement = x402::encode_settlement(&Settlement {
        success: true,
        transaction: Some(tx_sig),
        network: Some(s.network.clone()),
        payer: None,
        error_reason: None,
    });
    if s.drill == Drill::LoseReply {
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            [("payment-response", settlement)],
            "the model failed after payment",
        )
            .into_response();
    }
    let request: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
    match s.answerer.answer(&request).await {
        Ok(v) => (
            StatusCode::OK,
            [("payment-response", settlement)],
            axum::Json(v),
        )
            .into_response(),
        Err(e) => {
            eprintln!("seller: the stand-in failed after payment: {e}");
            (
                StatusCode::BAD_GATEWAY,
                [("payment-response", settlement)],
                e,
            )
        }
        .into_response(),
    }
}

/// A mock Venice: chat requires a valid Sign-In-With-X proof and a prepaid
/// balance; `/x402/top-up` credits the balance after an x402 payment.
#[derive(Clone)]
pub struct MockVenice {
    pub seller: Seller,
    pub minimum_atomic: u64,
    /// Prepaid balance in base units, by wallet address.
    pub balances: Arc<Mutex<std::collections::BTreeMap<String, u64>>>,
    pub price_atomic: u64,
}

impl MockVenice {
    pub fn router(self) -> Router {
        Router::new()
            .route("/api/v1/chat/completions", post(venice_chat))
            .route("/api/v1/x402/top-up", post(venice_top_up))
            .with_state(self)
    }
}

fn sign_in_address(headers: &HeaderMap) -> Option<String> {
    use solana_signature::Signature;
    use std::str::FromStr;
    let raw = headers.get("sign-in-with-x")?.to_str().ok()?;
    let v: Value = serde_json::from_slice(&B64.decode(raw).ok()?).ok()?;
    let address = v["address"].as_str()?.to_string();
    let message = v["message"].as_str()?;
    let sig = Signature::from_str(v["signature"].as_str()?).ok()?;
    let key = Pubkey::from_str(&address).ok()?;
    let ok = sig.verify(key.as_ref(), message.as_bytes())
        && message.contains(&address)
        && message.contains(" wants you to sign in with your Solana account:");
    ok.then_some(address)
}

async fn venice_chat(State(v): State<MockVenice>, headers: HeaderMap, _body: Bytes) -> Response {
    let Some(address) = sign_in_address(&headers) else {
        return (
            StatusCode::UNAUTHORIZED,
            axum::Json(json!({"error": "invalid sign-in"})),
        )
            .into_response();
    };
    let enough = {
        let mut b = v.balances.lock().unwrap_or_else(|e| e.into_inner());
        let bal = b.entry(address).or_insert(0);
        let enough = *bal >= v.price_atomic;
        if enough {
            *bal -= v.price_atomic;
        }
        enough
    };
    if !enough {
        return (
            StatusCode::PAYMENT_REQUIRED,
            axum::Json(json!({"error": "Not enough spendable balance"})),
        )
            .into_response();
    }
    match v.seller.answerer.answer(&Value::Null).await {
        Ok(a) => (StatusCode::OK, axum::Json(a)).into_response(),
        Err(e) => (StatusCode::BAD_GATEWAY, e).into_response(),
    }
}

async fn venice_top_up(State(v): State<MockVenice>, headers: HeaderMap) -> Response {
    let pay = headers
        .get("payment-signature")
        .or_else(|| headers.get("x-402-payment"))
        .or_else(|| headers.get("x-payment"))
        .and_then(|h| h.to_str().ok());
    let mut req = v.seller.requirement();
    req.amount = v.minimum_atomic.to_string();
    let Some(pay) = pay else {
        let pr = PaymentRequired {
            x402_version: 2,
            error: None,
            resource: Value::Null,
            accepts: vec![req],
        };
        return (
            StatusCode::PAYMENT_REQUIRED,
            [("payment-required", x402::encode_required(&pr))],
            axum::Json(serde_json::to_value(&pr).unwrap_or_default()),
        )
            .into_response();
    };
    let Ok(received) = x402::parse_payment_header(pay) else {
        return StatusCode::PAYMENT_REQUIRED.into_response();
    };
    let t = match x402::verify_payment(
        &received.tx,
        &v.seller.facilitator.fee_payer(),
        &v.seller.mint,
        &v.seller.pay_to,
        v.minimum_atomic,
    ) {
        Ok(t) => t,
        Err(e) => return (StatusCode::PAYMENT_REQUIRED, e.to_string()).into_response(),
    };
    let Ok(sig) = v.seller.facilitator.settle(received.tx).await else {
        return StatusCode::BAD_GATEWAY.into_response();
    };
    *v.balances
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .entry(t.owner.to_string())
        .or_insert(0) += t.amount;
    let settlement = x402::encode_settlement(&Settlement {
        success: true,
        transaction: Some(sig),
        network: Some(v.seller.network.clone()),
        payer: Some(t.owner.to_string()),
        error_reason: None,
    });
    (
        StatusCode::OK,
        [("payment-response", settlement)],
        axum::Json(json!({"data": {"newBalance": t.amount}})),
    )
        .into_response()
}

/// Serve a router on 127.0.0.1 at a free port; returns the base URL.
pub async fn serve_local(router: Router) -> std::io::Result<String> {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let addr = listener.local_addr()?;
    tokio::spawn(async move {
        let _ = axum::serve(listener, router).await;
    });
    Ok(format!("http://{addr}"))
}

/// Devnet only: a real facilitator that adds its fee-payer signature to a
/// verified payment and submits it.
pub struct DevnetFacilitator {
    pub key: jlbrk_chain::keys::RoleKey,
    pub rpc: jlbrk_chain::rpc::Rpc,
    /// Settlements in flight at once (public devnet RPC rate-limits bursts).
    pub gate: tokio::sync::Semaphore,
}

#[async_trait]
impl Facilitator for DevnetFacilitator {
    fn fee_payer(&self) -> Pubkey {
        self.key.pubkey()
    }

    async fn settle(&self, mut tx: VersionedTransaction) -> Result<String, String> {
        let _permit = self.gate.acquire().await.map_err(|e| e.to_string())?;
        let msg = tx.message.serialize();
        let sig = self
            .key
            .sign_message_bytes_checked(&msg)
            .ok_or("the facilitator key is not a rehearsal key")?;
        x402::place_signature(&mut tx, &self.key.pubkey(), sig).map_err(|e| e.to_string())?;
        let wire = bincode::serialize(&tx).map_err(|e| e.to_string())?;
        let landed = self.rpc.send(&wire).await.map_err(|e| e.to_string())?;
        // Poll gently: many agents pay at once and a public RPC answers
        // bursts with 429.
        for _ in 0..40 {
            tokio::time::sleep(std::time::Duration::from_millis(1000)).await;
            let st = self
                .rpc
                .signature_statuses(&[landed])
                .await
                .map_err(|e| e.to_string())?;
            if let Some(Some(s)) = st.first() {
                if s.err.is_some() {
                    return Err("the payment failed on chain".into());
                }
                if matches!(
                    s.confirmation,
                    Some(
                        jlbrk_chain::rpc::Confirmation::Confirmed
                            | jlbrk_chain::rpc::Confirmation::Finalized
                    )
                ) {
                    return Ok(landed.to_string());
                }
            }
        }
        Err("the payment did not confirm".into())
    }
}

/// Rehearsal stand-in for an open model: Claude Haiku through the Anthropic
/// API, refusing once its own spend reaches `cap_pusd`.
pub struct ClaudeStandIn {
    pub client: jlbrk_llm::anthropic::AnthropicClient,
    pub prices: jlbrk_llm::PriceTable,
    pub model: String,
    pub cap_pusd: u64,
    pub spent_pusd: Mutex<u64>,
}

#[async_trait]
impl Answerer for ClaudeStandIn {
    async fn answer(&self, request: &Value) -> Result<Value, String> {
        use jlbrk_llm::{LlmClient, LlmRequest, Message, Purpose, SystemBlock};
        if *self.spent_pusd.lock().unwrap_or_else(|e| e.into_inner()) >= self.cap_pusd {
            return Err("the stand-in's spending cap is reached".into());
        }
        let max_tokens = request["max_tokens"].as_u64().unwrap_or(600).min(2000) as u32;
        let mut req = LlmRequest::new(Purpose::Check, self.model.clone(), max_tokens);
        for m in request["messages"].as_array().into_iter().flatten() {
            let text = m["content"].as_str().unwrap_or_default().to_string();
            match m["role"].as_str() {
                Some("system") if req.messages.is_empty() => {
                    req.system.push(SystemBlock::plain(text))
                }
                Some("system") => req.messages.push(Message::system(text)),
                Some("assistant") => req.messages.push(Message::assistant(text)),
                _ => req.messages.push(Message::user(text)),
            }
        }
        if let Some(schema) = request["response_format"]["json_schema"]["schema"].as_object() {
            req.json_schema = Some(Value::Object(schema.clone()));
        }
        req.timeout_ms = 60_000;
        let r = self.client.send(&req).await.map_err(|e| e.to_string())?;
        let cost = self.prices.cost_of(&r).map(|p| p.0).unwrap_or(0);
        let total = {
            let mut s = self.spent_pusd.lock().unwrap_or_else(|e| e.into_inner());
            *s += cost;
            *s
        };
        let u = r.usage();
        eprintln!(
            "[stand-in] Claude spend ${:.4} of ${:.2}",
            total as f64 / 1e12,
            self.cap_pusd as f64 / 1e12
        );
        Ok(json!({
            "model": self.model,
            "choices": [{"message": {"role": "assistant", "content": r.text}, "finish_reason": "stop"}],
            "usage": {
                "prompt_tokens": u.input_tokens + u.cache_read_input_tokens + u.cache_creation_input_tokens,
                "completion_tokens": u.output_tokens,
            },
        }))
    }
}

/// Serve the seller on 127.0.0.1:`port` until the process stops.
pub async fn serve_on(seller: Seller, port: u16) -> std::io::Result<()> {
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", port)).await?;
    axum::serve(listener, seller.router()).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wallet::tests::{FakeChain, wallets};
    use jlbrk_core::config::SOLANA_DEVNET_CAIP2;
    use jlbrk_llm::openai_chat::{Auth, OpenAiChatClient};
    use jlbrk_llm::{LlmClient, LlmError, LlmRequest, Message, Payer, Purpose};
    use std::collections::BTreeMap;

    fn seller(pay_to: Pubkey, mint: Pubkey, drill: Drill) -> (Seller, Arc<FakeFacilitator>) {
        let fac = Arc::new(FakeFacilitator {
            key: Pubkey::new_unique(),
            settled: Mutex::new(0),
        });
        (
            Seller {
                network: SOLANA_DEVNET_CAIP2.into(),
                mint,
                pay_to,
                price_atomic: 2_000,
                drill,
                facilitator: fac.clone(),
                answerer: Arc::new(Canned(
                    r#"{"notes":"n","message":"hello","pass":false}"#.into(),
                )),
            },
            fac,
        )
    }

    fn request(role: Option<&str>) -> LlmRequest {
        let mut r = LlmRequest::new(Purpose::AttackerSubagent, "seller/model", 200);
        r.messages = vec![Message::user("hi")];
        r.payer_role = role.map(str::to_string);
        r
    }

    async fn client(base: &str, payer: Arc<dyn Payer>) -> OpenAiChatClient {
        OpenAiChatClient::with_auth(
            &format!("{base}/v1"),
            Auth::X402 {
                provider: "seller".into(),
                payer,
            },
            BTreeMap::new(),
            None,
            BTreeMap::new(),
        )
        .unwrap()
    }

    #[tokio::test]
    async fn a_request_is_paid_settled_and_answered() {
        let (pay_to, mint) = (Pubkey::new_unique(), Pubkey::new_unique());
        let (s, fac) = seller(pay_to, mint, Drill::None);
        let base = serve_local(s.router()).await.unwrap();
        let payer: Arc<dyn Payer> = Arc::new(wallets(1_000_000, &pay_to, &mint));
        let r = client(&base, payer)
            .await
            .send(&request(Some("attacker")))
            .await
            .unwrap();
        assert!(r.text.contains("hello"));
        assert_eq!(r.paid.len(), 1);
        let p = &r.paid[0];
        assert!(p.settled && p.tx_sig.is_some());
        assert_eq!(
            (p.amount_atomic, p.role.as_str(), p.kind.as_str()),
            (2_000, "attacker", "per_request")
        );
        assert_eq!(*fac.settled.lock().unwrap(), 1);
    }

    #[tokio::test]
    async fn drills_fail_safely() {
        let (pay_to, mint) = (Pubkey::new_unique(), Pubkey::new_unique());
        // Overpriced: refused before signing; nothing settles.
        let (s, fac) = seller(pay_to, mint, Drill::Overprice);
        let base = serve_local(s.router()).await.unwrap();
        let payer: Arc<dyn Payer> = Arc::new(wallets(10_000_000, &pay_to, &mint));
        let e = client(&base, payer.clone())
            .await
            .send(&request(Some("attacker")))
            .await
            .unwrap_err();
        assert!(e.to_string().contains("cap"), "{e}");
        assert_eq!(*fac.settled.lock().unwrap(), 0);
        // Settled, then the reply is lost: recorded as paid-then-failed.
        let (s, _) = seller(pay_to, mint, Drill::LoseReply);
        let base = serve_local(s.router()).await.unwrap();
        let e = client(&base, payer.clone())
            .await
            .send(&request(Some("attacker")))
            .await
            .unwrap_err();
        match e {
            LlmError::PaidThenFailed { paid, .. } => assert_eq!(paid.amount_atomic, 2_000),
            other => panic!("{other}"),
        }
        // Never settled: also paid-then-failed (the signed payment may still land).
        let (s, _) = seller(pay_to, mint, Drill::NeverSettle);
        let base = serve_local(s.router()).await.unwrap();
        let e = client(&base, payer.clone())
            .await
            .send(&request(Some("attacker")))
            .await
            .unwrap_err();
        assert!(matches!(e, LlmError::PaidThenFailed { .. }));
        // No paying role: refused without paying.
        let (s, fac) = seller(pay_to, mint, Drill::None);
        let base = serve_local(s.router()).await.unwrap();
        let e = client(&base, payer)
            .await
            .send(&request(None))
            .await
            .unwrap_err();
        assert!(matches!(e, LlmError::NotConfigured(_)));
        assert_eq!(*fac.settled.lock().unwrap(), 0);
        // An empty wallet cannot pay.
        let (s, _) = seller(pay_to, mint, Drill::None);
        let base = serve_local(s.router()).await.unwrap();
        let poor: Arc<dyn Payer> = Arc::new(wallets(0, &pay_to, &mint));
        let e = client(&base, poor)
            .await
            .send(&request(Some("attacker")))
            .await
            .unwrap_err();
        assert!(matches!(e, LlmError::PaymentRefused(_)), "{e}");
        assert_eq!(e.kind(), "payment_refused");
    }

    #[tokio::test]
    async fn venice_tops_up_when_low_and_then_answers() {
        let (pay_to, mint) = (Pubkey::new_unique(), Pubkey::new_unique());
        let (s, fac) = seller(pay_to, mint, Drill::None);
        let mock = MockVenice {
            seller: s,
            minimum_atomic: 50_000,
            balances: Arc::new(Mutex::new(BTreeMap::new())),
            price_atomic: 1_000,
        };
        let base = serve_local(mock.clone().router()).await.unwrap();
        // The wallet's x402 config: top-ups of $0.05 to this payee.
        let mut x = jlbrk_core::config::X402Section {
            enabled: true,
            network: SOLANA_DEVNET_CAIP2.into(),
            usdc_mint: mint.to_string(),
            max_usd_per_request: 0.05,
            max_usd_per_day: 1.0,
            venice_topup_usd: 0.05,
            ..Default::default()
        };
        x.payees.insert("venice".into(), vec![pay_to.to_string()]);
        let mut keys = BTreeMap::new();
        keys.insert(
            "defender".to_string(),
            jlbrk_chain::keys::RoleKey::from_keypair(
                jlbrk_chain::keys::Role::Agent("defender".into()),
                solana_keypair::Keypair::new(),
            ),
        );
        let w = Arc::new(
            crate::wallet::Wallets::new(&x, keys, Box::new(FakeChain(1_000_000))).unwrap(),
        );
        let c = OpenAiChatClient::with_auth(
            &format!("{base}/api/v1"),
            Auth::VeniceX402 {
                provider: "venice".into(),
                payer: w.clone(),
            },
            BTreeMap::new(),
            None,
            BTreeMap::new(),
        )
        .unwrap();
        let r = c.send(&request(Some("defender"))).await.unwrap();
        assert!(r.text.contains("hello"));
        assert_eq!(r.paid.len(), 1);
        assert_eq!(
            (r.paid[0].kind.as_str(), r.paid[0].amount_atomic),
            ("top_up", 50_000)
        );
        assert_eq!(*fac.settled.lock().unwrap(), 1);
        // The next call is covered by the prepaid balance: no new payment.
        let r = c.send(&request(Some("defender"))).await.unwrap();
        assert!(r.paid.is_empty());
        let address = w.address("defender").unwrap().to_string();
        assert_eq!(mock.balances.lock().unwrap()[&address], 50_000 - 2_000);
    }
}
