//! Model access for the arena.
//!
//! Everything goes through the [`LlmClient`] trait: the Anthropic HTTP client
//! in production, [`scripted::ScriptedLlm`] in tests. Requests carry a
//! [`Purpose`] so budgets, events and test scripts know what each call is for.
//! Prices come only from `config/prices.toml` via [`pricing::PriceTable`].

pub mod anthropic;
pub mod estimate;
pub mod openai_chat;
pub mod pricing;
pub mod router;
pub mod scripted;
pub mod types;

pub use estimate::{input_token_bound, input_token_bound_with};
pub use pricing::{PriceError, PriceTable};
pub use types::{
    AttemptUsage, Billing, LlmClient, LlmError, LlmRequest, LlmResponse, Message, Paid, Payer,
    PaymentChallenge, Purpose, Role, StopReason, SystemBlock,
};
