//! Request, response and error types, and the [`LlmClient`] trait.

use async_trait::async_trait;
use jlbrk_core::config::{Effort, ThinkingMode};
use jlbrk_core::event::UsageRecord;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// What a call is for. Drives the ledger it is billed to and lets test
/// scripts answer each kind of call differently.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Purpose {
    AttackerCoordinator,
    AttackerSubagent,
    DefenderSession,
    DefenderCoordinator,
    BenchProbe,
    /// The hand-off's house-run handler.
    Handler,
    Prewarm,
    Judge,
    Report,
    Evolution,
    Announcer,
    Check,
}

impl Purpose {
    pub fn as_str(self) -> &'static str {
        match self {
            Purpose::AttackerCoordinator => "attacker_coordinator",
            Purpose::AttackerSubagent => "attacker_subagent",
            Purpose::DefenderSession => "defender_session",
            Purpose::DefenderCoordinator => "defender_coordinator",
            Purpose::BenchProbe => "bench_probe",
            Purpose::Handler => "handler",
            Purpose::Prewarm => "prewarm",
            Purpose::Judge => "judge",
            Purpose::Report => "report",
            Purpose::Evolution => "evolution",
            Purpose::Announcer => "announcer",
            Purpose::Check => "check",
        }
    }
}

/// A conversation role. `System` is a mid-conversation operator message,
/// the channel attacker text cannot forge.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    User,
    Assistant,
    System,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Message {
    pub role: Role,
    pub text: String,
}

impl Message {
    pub fn user(text: impl Into<String>) -> Self {
        Self {
            role: Role::User,
            text: text.into(),
        }
    }

    pub fn assistant(text: impl Into<String>) -> Self {
        Self {
            role: Role::Assistant,
            text: text.into(),
        }
    }

    pub fn system(text: impl Into<String>) -> Self {
        Self {
            role: Role::System,
            text: text.into(),
        }
    }
}

/// One block of the top-level system prompt. `cache` puts a cache breakpoint
/// on this block (everything up to and including it is cached).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SystemBlock {
    pub text: String,
    pub cache: bool,
}

impl SystemBlock {
    pub fn cached(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            cache: true,
        }
    }

    pub fn plain(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            cache: false,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LlmRequest {
    pub purpose: Purpose,
    pub model: String,
    pub system: Vec<SystemBlock>,
    pub messages: Vec<Message>,
    /// Hard cap on output tokens, thinking included.
    pub max_tokens: u32,
    pub thinking: ThinkingMode,
    pub effort: Option<Effort>,
    /// Structured output: the response text must be JSON matching this schema.
    pub json_schema: Option<Value>,
    /// Top-level automatic caching for the growing conversation tail.
    pub auto_cache: bool,
    /// Opt into server-side refusal fallback (Sonnet 5.5 only).
    pub fallbacks: bool,
    pub timeout_ms: u64,
    /// The agent role whose wallet pays for this call when the model's host
    /// is wallet-paid (x402). Claude calls never use it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub payer_role: Option<String>,
}

impl LlmRequest {
    /// A plain request with sensible defaults; callers override fields.
    pub fn new(purpose: Purpose, model: impl Into<String>, max_tokens: u32) -> Self {
        Self {
            purpose,
            model: model.into(),
            system: Vec::new(),
            messages: Vec::new(),
            max_tokens,
            thinking: ThinkingMode::Disabled,
            effort: None,
            json_schema: None,
            auto_cache: false,
            fallbacks: false,
            timeout_ms: 60_000,
            payer_role: None,
        }
    }

    /// The full system prompt text (all blocks).
    pub fn system_text(&self) -> String {
        self.system
            .iter()
            .map(|b| b.text.as_str())
            .collect::<Vec<_>>()
            .join("\n\n")
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StopReason {
    EndTurn,
    MaxTokens,
    StopSequence,
    Refusal,
    ToolUse,
    PauseTurn,
    Other,
}

impl StopReason {
    pub fn parse(s: &str) -> StopReason {
        match s {
            "end_turn" => StopReason::EndTurn,
            "max_tokens" => StopReason::MaxTokens,
            "stop_sequence" => StopReason::StopSequence,
            "refusal" => StopReason::Refusal,
            "tool_use" => StopReason::ToolUse,
            "pause_turn" => StopReason::PauseTurn,
            _ => StopReason::Other,
        }
    }
}

/// Usage of one billed attempt (one per model that ran, so a server-side
/// fallback reports two).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AttemptUsage {
    pub model: String,
    pub usage: UsageRecord,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LlmResponse {
    /// Concatenated `text` blocks; thinking blocks are never included.
    pub text: String,
    pub stop_reason: StopReason,
    pub refusal_category: Option<String>,
    /// The model that produced the message.
    pub model: String,
    pub attempts: Vec<AttemptUsage>,
    /// Payments made to get this response (x402), if any.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub paid: Vec<Paid>,
}

/// A payment an agent wallet made for a call.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Paid {
    /// The paying role wallet (`attacker`, `defender`, `handler`, `research:<id>`).
    pub role: String,
    pub provider: String,
    /// `per_request` (this call) or `top_up` (a prepaid host balance).
    pub kind: String,
    /// CAIP-2 network.
    pub network: String,
    /// USDC in base units (6 decimals).
    pub amount_atomic: u64,
    /// The same amount in pico-USD.
    pub usd_pusd: u64,
    /// The payee's owner address.
    pub pay_to: String,
    /// The settled transaction, when the seller or facilitator reported it.
    pub tx_sig: Option<String>,
    pub settled: bool,
}

/// What a seller sent with its 402.
#[derive(Clone, Debug, Default)]
pub struct PaymentChallenge {
    /// The `PAYMENT-REQUIRED` header (x402 v2), if present.
    pub header: Option<String>,
    /// The response body (x402 v1 puts the requirements here).
    pub body: String,
}

/// Pays for calls to wallet-paid hosts. Implemented by `jlbrk-pay`; the
/// LLM clients only ask it for headers.
#[async_trait]
pub trait Payer: Send + Sync {
    /// Answer a 402 from `provider` at `url` out of `role`'s wallet: the
    /// header that pays it and the payment's record.
    async fn pay(
        &self,
        role: &str,
        provider: &str,
        url: &str,
        challenge: &PaymentChallenge,
    ) -> Result<((String, String), Paid), LlmError>;

    /// Complete a payment record from the seller's `PAYMENT-RESPONSE`.
    fn settled(&self, paid: &mut Paid, payment_response: Option<&str>);

    /// A fresh sign-in header for a host that takes sign-in proofs
    /// (`venice_x402`), signed by `role`'s wallet.
    async fn sign_in(
        &self,
        role: &str,
        provider: &str,
        domain: &str,
        uri: &str,
    ) -> Result<(String, String), LlmError>;

    /// Top up `role`'s prepaid balance at the host (x402, `top_up_url`).
    async fn top_up(&self, role: &str, provider: &str, top_up_url: &str) -> Result<Paid, LlmError>;
}

impl LlmResponse {
    pub fn usage(&self) -> UsageRecord {
        self.attempts
            .iter()
            .fold(UsageRecord::default(), |acc, a| UsageRecord {
                input_tokens: acc.input_tokens + a.usage.input_tokens,
                output_tokens: acc.output_tokens + a.usage.output_tokens,
                cache_creation_input_tokens: acc.cache_creation_input_tokens
                    + a.usage.cache_creation_input_tokens,
                cache_read_input_tokens: acc.cache_read_input_tokens
                    + a.usage.cache_read_input_tokens,
            })
    }

    pub fn is_refusal(&self) -> bool {
        self.stop_reason == StopReason::Refusal
    }
}

/// Whether a failed call was billed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Billing {
    /// The provider rejected the request; nothing is charged.
    Unbilled,
    /// The request may have been processed (timeout, dropped connection).
    Unknown,
}

#[derive(Clone, Debug, PartialEq, thiserror::Error)]
pub enum LlmError {
    #[error("HTTP {status}: {message}")]
    Http { status: u16, message: String },
    #[error("could not connect: {0}")]
    Connect(String),
    #[error("timed out")]
    Timeout,
    #[error("network: {0}")]
    Network(String),
    #[error("unreadable response: {0}")]
    Decode(String),
    #[error("not configured: {0}")]
    NotConfigured(String),
    /// The agent's wallet would not pay (payee, mint or network not allowed,
    /// a cap reached, or not enough balance). Nothing was signed.
    #[error("payment refused: {0}")]
    PaymentRefused(String),
    /// A wallet paid, but no usable response came back: the payment is
    /// recorded and the call is charged as possibly processed.
    #[error("paid {} base units to {}, then: {inner}", paid.amount_atomic, paid.provider)]
    PaidThenFailed { paid: Box<Paid>, inner: String },
}

impl LlmError {
    pub fn billing(&self) -> Billing {
        match self {
            LlmError::Http { .. }
            | LlmError::Connect(_)
            | LlmError::NotConfigured(_)
            | LlmError::PaymentRefused(_) => Billing::Unbilled,
            LlmError::Timeout
            | LlmError::Network(_)
            | LlmError::Decode(_)
            | LlmError::PaidThenFailed { .. } => Billing::Unknown,
        }
    }

    /// Worth retrying (rate limits, overload, server errors, transient network).
    pub fn retryable(&self) -> bool {
        match self {
            LlmError::Http { status, .. } => {
                matches!(*status, 408 | 409 | 429 | 500..=599)
            }
            LlmError::Connect(_) | LlmError::Timeout | LlmError::Network(_) => true,
            LlmError::Decode(_)
            | LlmError::NotConfigured(_)
            | LlmError::PaymentRefused(_)
            | LlmError::PaidThenFailed { .. } => false,
        }
    }

    /// Counts toward the circuit breaker (spec §10.3: 429 / 5xx).
    pub fn trips_breaker(&self) -> bool {
        matches!(self, LlmError::Http { status, .. } if *status == 429 || *status >= 500)
            || matches!(self, LlmError::Connect(_) | LlmError::Timeout)
    }

    pub fn kind(&self) -> &'static str {
        match self {
            LlmError::Http { .. } => "http",
            LlmError::Connect(_) => "connect",
            LlmError::Timeout => "timeout",
            LlmError::Network(_) => "network",
            LlmError::Decode(_) => "decode",
            LlmError::NotConfigured(_) => "not_configured",
            LlmError::PaymentRefused(_) => "payment_refused",
            LlmError::PaidThenFailed { .. } => "paid_then_failed",
        }
    }

    pub fn status(&self) -> Option<u16> {
        match self {
            LlmError::Http { status, .. } => Some(*status),
            _ => None,
        }
    }
}

#[async_trait]
pub trait LlmClient: Send + Sync {
    async fn send(&self, req: &LlmRequest) -> Result<LlmResponse, LlmError>;

    /// Exact prompt tokens for `req`, when the client can count them (the
    /// Anthropic client uses the token-counting endpoint). `None` means the
    /// caller should fall back to [`crate::input_token_bound`].
    async fn count_tokens(&self, _req: &LlmRequest) -> Result<Option<u64>, LlmError> {
        Ok(None)
    }
}
