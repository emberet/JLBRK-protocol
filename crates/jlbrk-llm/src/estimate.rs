//! Upper bounds on prompt size, used for budget reservations.
//!
//! Every text token covers at least one byte, so the byte length of a request's
//! text plus a framing allowance bounds its prompt tokens from above. The bound
//! is loose (English runs about four bytes per token), which only matters near
//! the end of a ledger; it guarantees a settlement never exceeds its reservation.

use crate::types::LlmRequest;
use jlbrk_core::config::ThinkingMode;

pub const REQUEST_OVERHEAD_TOKENS: u64 = 64;
pub const PER_BLOCK_OVERHEAD_TOKENS: u64 = 16;
/// Allowance for the prompt the API adds for structured outputs.
pub const STRUCTURED_OUTPUT_OVERHEAD_TOKENS: u64 = 512;
/// Allowance for any configuration text added when thinking is on.
pub const THINKING_OVERHEAD_TOKENS: u64 = 256;

pub fn input_token_bound(req: &LlmRequest) -> u64 {
    input_token_bound_with(req, 1.0)
}

/// [`input_token_bound`] with prompt text counted at `bytes_per_token`
/// bytes a token (a model profile's estimate). Above 1.0 the result is an
/// estimate, not a bound: a settlement can exceed it and is then reported as
/// overage. The fixed allowances are kept whole.
pub fn input_token_bound_with(req: &LlmRequest, bytes_per_token: f64) -> u64 {
    let strict = strict_bound(req);
    if bytes_per_token.is_nan() || bytes_per_token <= 1.0 {
        return strict;
    }
    let text = text_bytes(req) as f64;
    let saved = text - (text / bytes_per_token).ceil();
    strict.saturating_sub(saved.max(0.0) as u64)
}

fn text_bytes(req: &LlmRequest) -> usize {
    req.system.iter().map(|b| b.text.len()).sum::<usize>()
        + req.messages.iter().map(|m| m.text.len()).sum::<usize>()
}

fn strict_bound(req: &LlmRequest) -> u64 {
    let text_bytes: usize = req.system.iter().map(|b| b.text.len()).sum::<usize>()
        + req.messages.iter().map(|m| m.text.len()).sum::<usize>();
    let schema_bytes = req
        .json_schema
        .as_ref()
        .map(|s| s.to_string().len())
        .unwrap_or(0);
    let blocks = (req.system.len() + req.messages.len()) as u64;
    let mut bound = (text_bytes + schema_bytes) as u64
        + REQUEST_OVERHEAD_TOKENS
        + PER_BLOCK_OVERHEAD_TOKENS * blocks;
    if req.json_schema.is_some() {
        bound += STRUCTURED_OUTPUT_OVERHEAD_TOKENS;
    }
    if req.thinking != ThinkingMode::Disabled {
        bound += THINKING_OVERHEAD_TOKENS;
    }
    bound
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::{Message, Purpose, SystemBlock};

    #[test]
    fn bound_grows_with_text_and_features() {
        let mut req = LlmRequest::new(Purpose::DefenderSession, "m", 400);
        let empty = input_token_bound(&req);
        req.system.push(SystemBlock::cached("x".repeat(1000)));
        req.messages.push(Message::user("hello"));
        assert_eq!(
            input_token_bound(&req),
            empty + 1005 + 2 * PER_BLOCK_OVERHEAD_TOKENS
        );
        req.json_schema = Some(serde_json::json!({"type": "object"}));
        assert!(input_token_bound(&req) > empty + 1005 + STRUCTURED_OUTPUT_OVERHEAD_TOKENS);
    }

    #[test]
    fn a_bytes_per_token_estimate_shrinks_only_the_text() {
        let mut req = LlmRequest::new(Purpose::DefenderSession, "m", 400);
        req.system.push(SystemBlock::cached("x".repeat(1000)));
        let strict = input_token_bound(&req);
        assert_eq!(input_token_bound_with(&req, 1.0), strict);
        assert_eq!(input_token_bound_with(&req, 0.5), strict);
        assert_eq!(input_token_bound_with(&req, 2.0), strict - 500);
        assert_eq!(input_token_bound_with(&req, 4.0), strict - 750);
    }
}
