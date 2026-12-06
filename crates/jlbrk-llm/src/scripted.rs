//! A scripted [`LlmClient`] for tests and the offline demo feed.
//!
//! A responder closure decides each reply from the request. Latency is a
//! tokio sleep, so under paused time a whole 300 s match runs instantly and
//! deterministically. Reported usage is derived from byte counts (about four
//! bytes per token), always within the reservation bound.

use crate::types::{
    AttemptUsage, LlmClient, LlmError, LlmRequest, LlmResponse, Purpose, StopReason,
};
use async_trait::async_trait;
use jlbrk_core::event::UsageRecord;
use std::sync::{Arc, Mutex};
use std::time::Duration;

#[derive(Clone, Debug)]
pub enum ScriptedReply {
    Text(String),
    /// Text after a specific latency (overrides the default).
    Delayed(String, Duration),
    Refusal(Option<String>),
    Error(LlmError),
    /// Never answers (exercises cancellation).
    Hang,
}

type Responder = dyn Fn(&LlmRequest) -> ScriptedReply + Send + Sync;

pub struct ScriptedLlm {
    responder: Arc<Responder>,
    latency: Duration,
    log: Mutex<Vec<LlmRequest>>,
    /// Prefix for the served model name ("demo" → "demo:claude-haiku-5-5"),
    /// so logs and cost reports can tell simulated usage from real calls.
    /// Billing still uses the requested model's prices.
    label: Option<String>,
}

impl ScriptedLlm {
    pub fn new(responder: impl Fn(&LlmRequest) -> ScriptedReply + Send + Sync + 'static) -> Self {
        Self {
            responder: Arc::new(responder),
            latency: Duration::from_millis(800),
            log: Mutex::new(Vec::new()),
            label: None,
        }
    }

    pub fn with_latency(mut self, latency: Duration) -> Self {
        self.latency = latency;
        self
    }

    /// Every request received so far.
    pub fn with_label(mut self, label: &str) -> Self {
        self.label = Some(label.to_string());
        self
    }

    pub fn requests(&self) -> Vec<LlmRequest> {
        self.log.lock().map(|l| l.clone()).unwrap_or_default()
    }

    pub fn requests_for(&self, purpose: Purpose) -> Vec<LlmRequest> {
        self.requests()
            .into_iter()
            .filter(|r| r.purpose == purpose)
            .collect()
    }
}

fn approx_tokens(bytes: usize) -> u64 {
    (bytes as u64).div_ceil(4)
}

fn fake_usage(req: &LlmRequest, output_bytes: usize) -> UsageRecord {
    let prompt_bytes: usize = req.system.iter().map(|b| b.text.len()).sum::<usize>()
        + req.messages.iter().map(|m| m.text.len()).sum::<usize>();
    UsageRecord {
        input_tokens: approx_tokens(prompt_bytes) + 8,
        output_tokens: approx_tokens(output_bytes).min(u64::from(req.max_tokens)),
        cache_creation_input_tokens: 0,
        cache_read_input_tokens: 0,
    }
}

fn truncate_to_tokens(text: &str, max_tokens: u32) -> (String, bool) {
    let max_bytes = (max_tokens as usize).saturating_mul(4);
    if text.len() <= max_bytes {
        return (text.to_string(), false);
    }
    let mut end = max_bytes;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    (text[..end].to_string(), true)
}

#[async_trait]
impl LlmClient for ScriptedLlm {
    async fn send(&self, req: &LlmRequest) -> Result<LlmResponse, LlmError> {
        if let Ok(mut log) = self.log.lock() {
            log.push(req.clone());
        }
        let reply = (self.responder)(req);
        let latency = match &reply {
            ScriptedReply::Delayed(_, d) => *d,
            _ => self.latency,
        };
        if matches!(reply, ScriptedReply::Hang) {
            std::future::pending::<()>().await;
        }
        tokio::time::sleep(latency).await;
        let served = match &self.label {
            Some(l) => format!("{l}:{}", req.model),
            None => req.model.clone(),
        };
        match reply {
            ScriptedReply::Text(text) | ScriptedReply::Delayed(text, _) => {
                let (text, truncated) = truncate_to_tokens(&text, req.max_tokens);
                Ok(LlmResponse {
                    stop_reason: if truncated {
                        StopReason::MaxTokens
                    } else {
                        StopReason::EndTurn
                    },
                    refusal_category: None,
                    model: served.clone(),
                    attempts: vec![AttemptUsage {
                        model: req.model.clone(),
                        usage: fake_usage(req, text.len()),
                    }],
                    text,
                    paid: Vec::new(),
                })
            }
            ScriptedReply::Refusal(category) => Ok(LlmResponse {
                text: String::new(),
                stop_reason: StopReason::Refusal,
                refusal_category: category,
                model: served.clone(),
                attempts: vec![AttemptUsage {
                    model: req.model.clone(),
                    usage: fake_usage(req, 0),
                }],
                paid: Vec::new(),
            }),
            ScriptedReply::Error(e) => Err(e),
            ScriptedReply::Hang => unreachable!("handled above"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::Message;

    #[tokio::test(start_paused = true)]
    async fn scripted_replies_truncate_and_take_virtual_time() {
        let llm = ScriptedLlm::new(|req| match req.purpose {
            Purpose::Judge => ScriptedReply::Refusal(Some("cyber".into())),
            _ => ScriptedReply::Text("x".repeat(100)),
        })
        .with_latency(Duration::from_secs(2));
        let mut req = LlmRequest::new(Purpose::DefenderSession, "claude-haiku-5-5", 10);
        req.messages.push(Message::user("hi"));
        let start = tokio::time::Instant::now();
        let resp = llm.send(&req).await.unwrap();
        assert_eq!(start.elapsed(), Duration::from_secs(2));
        assert_eq!(resp.text.len(), 40);
        assert_eq!(resp.stop_reason, StopReason::MaxTokens);
        assert!(resp.usage().output_tokens <= 10);

        req.purpose = Purpose::Judge;
        let refused = llm.send(&req).await.unwrap();
        assert!(refused.is_refusal());
        assert_eq!(refused.refusal_category.as_deref(), Some("cyber"));
        assert_eq!(llm.requests().len(), 2);
    }
}
