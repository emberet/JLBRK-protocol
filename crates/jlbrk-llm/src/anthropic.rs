//! Claude Messages API over raw HTTP (Rust has no official SDK).
//!
//! Wire shape per the Claude API reference: `anthropic-version: 2026-10-21`;
//! no sampling parameters (that version rejects them); thinking set
//! explicitly; effort and structured output in `output_config`; a cache
//! breakpoint on the last cached system block plus top-level automatic caching
//! for the conversation tail; opt-in server-side refusal fallback.
//! Request building and response parsing are pure functions, tested offline.

use crate::types::{AttemptUsage, LlmClient, LlmError, LlmRequest, LlmResponse, Role, StopReason};
use async_trait::async_trait;
use jlbrk_core::config::ThinkingMode;
use jlbrk_core::event::UsageRecord;
use jlbrk_core::secrets::Secret;
use serde_json::{Map, Value, json};
use std::time::Duration;

pub const FALLBACK_BETA: &str = "server-side-fallback-2026-07-01";

pub struct AnthropicClient {
    http: reqwest::Client,
    base_url: String,
    api_version: String,
    api_key: Secret,
}

impl AnthropicClient {
    pub fn new(base_url: &str, api_version: &str, api_key: Secret) -> Result<Self, LlmError> {
        let http = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(10))
            .build()
            .map_err(|e| LlmError::NotConfigured(e.to_string()))?;
        Ok(Self {
            http,
            base_url: base_url.trim_end_matches('/').to_string(),
            api_version: api_version.to_string(),
            api_key,
        })
    }

    async fn post(
        &self,
        path: &str,
        body: &Value,
        beta: bool,
        timeout_ms: u64,
    ) -> Result<Value, LlmError> {
        let mut rb = self
            .http
            .post(format!("{}{path}", self.base_url))
            .header("x-api-key", self.api_key.expose())
            .header("anthropic-version", &self.api_version)
            .header("content-type", "application/json")
            .timeout(Duration::from_millis(timeout_ms.max(1_000)))
            .json(body);
        if beta {
            rb = rb.header("anthropic-beta", FALLBACK_BETA);
        }
        let resp = rb.send().await.map_err(classify)?;
        let status = resp.status().as_u16();
        let text = resp.text().await.map_err(classify)?;
        if !(200..300).contains(&status) {
            // Error bodies never contain our key; keep the message short.
            let message = serde_json::from_str::<Value>(&text)
                .ok()
                .and_then(|v| v["error"]["message"].as_str().map(str::to_string))
                .unwrap_or_else(|| text.chars().take(200).collect());
            return Err(LlmError::Http { status, message });
        }
        serde_json::from_str(&text).map_err(|e| LlmError::Decode(e.to_string()))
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

/// The JSON body for `POST /v1/messages`.
pub fn build_body(req: &LlmRequest) -> Value {
    let mut body = Map::new();
    body.insert("model".into(), json!(req.model));
    body.insert("max_tokens".into(), json!(req.max_tokens));
    if !req.system.is_empty() {
        let blocks: Vec<Value> = req
            .system
            .iter()
            .map(|b| {
                let mut v = json!({"type": "text", "text": b.text});
                if b.cache {
                    v["cache_control"] = json!({"type": "ephemeral"});
                }
                v
            })
            .collect();
        body.insert("system".into(), Value::Array(blocks));
    }
    let messages: Vec<Value> = req
        .messages
        .iter()
        .map(|m| match m.role {
            Role::User => json!({"role": "user", "content": [{"type": "text", "text": m.text}]}),
            Role::Assistant => {
                json!({"role": "assistant", "content": [{"type": "text", "text": m.text}]})
            }
            Role::System => json!({"role": "system", "content": m.text}),
        })
        .collect();
    body.insert("messages".into(), Value::Array(messages));
    let thinking = match req.thinking {
        ThinkingMode::Disabled => json!({"type": "disabled"}),
        ThinkingMode::Adaptive => json!({"type": "adaptive"}),
        ThinkingMode::BetweenTools => json!({"type": "between_tools"}),
    };
    body.insert("thinking".into(), thinking);
    let mut output = Map::new();
    if let Some(e) = req.effort {
        output.insert("effort".into(), json!(e.as_str()));
    }
    if let Some(schema) = &req.json_schema {
        output.insert(
            "format".into(),
            json!({"type": "json_schema", "schema": schema}),
        );
    }
    if !output.is_empty() {
        body.insert("output_config".into(), Value::Object(output));
    }
    if req.auto_cache {
        body.insert("cache_control".into(), json!({"type": "ephemeral"}));
    }
    if req.fallbacks {
        body.insert("fallbacks".into(), json!("default"));
    }
    Value::Object(body)
}

fn usage_of(v: &Value) -> UsageRecord {
    let n = |k: &str| v[k].as_u64().unwrap_or(0);
    UsageRecord {
        input_tokens: n("input_tokens"),
        output_tokens: n("output_tokens"),
        cache_creation_input_tokens: n("cache_creation_input_tokens"),
        cache_read_input_tokens: n("cache_read_input_tokens"),
    }
}

/// Parse a Messages API response. Text comes only from `text` blocks (never
/// thinking); per-attempt usage comes from `usage.iterations` when present.
pub fn parse_response(v: &Value, requested_model: &str) -> Result<LlmResponse, LlmError> {
    let content = v["content"]
        .as_array()
        .ok_or_else(|| LlmError::Decode("response has no content array".into()))?;
    let text = content
        .iter()
        .filter(|b| b["type"] == "text")
        .filter_map(|b| b["text"].as_str())
        .collect::<Vec<_>>()
        .join("");
    let served_by = v["model"].as_str().unwrap_or(requested_model).to_string();
    let stop_reason = StopReason::parse(v["stop_reason"].as_str().unwrap_or(""));
    let refusal_category = v["stop_details"]["category"].as_str().map(str::to_string);
    let usage = &v["usage"];
    let attempts = match usage["iterations"].as_array() {
        Some(iters) if !iters.is_empty() => iters
            .iter()
            .map(|it| AttemptUsage {
                model: it["model"].as_str().map(str::to_string).unwrap_or_else(|| {
                    if it["type"] == "fallback_message" {
                        served_by.clone()
                    } else {
                        requested_model.to_string()
                    }
                }),
                usage: usage_of(it),
            })
            .collect(),
        _ => vec![AttemptUsage {
            model: served_by.clone(),
            usage: usage_of(usage),
        }],
    };
    Ok(LlmResponse {
        text,
        stop_reason,
        refusal_category,
        model: served_by,
        attempts,
        paid: Vec::new(),
    })
}

#[async_trait]
impl LlmClient for AnthropicClient {
    async fn send(&self, req: &LlmRequest) -> Result<LlmResponse, LlmError> {
        let body = build_body(req);
        let v = self
            .post("/v1/messages", &body, req.fallbacks, req.timeout_ms)
            .await?;
        parse_response(&v, &req.model)
    }

    async fn count_tokens(&self, req: &LlmRequest) -> Result<Option<u64>, LlmError> {
        let mut body = build_body(req);
        if let Value::Object(m) = &mut body {
            for k in ["max_tokens", "cache_control", "fallbacks"] {
                m.remove(k);
            }
        }
        let v = self
            .post("/v1/messages/count_tokens", &body, false, 15_000)
            .await?;
        Ok(v["input_tokens"].as_u64())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::{Message, Purpose, SystemBlock};
    use jlbrk_core::config::Effort;

    #[test]
    fn bodies_follow_the_current_wire_shape() {
        let mut req = LlmRequest::new(Purpose::BenchProbe, "claude-haiku-5-5", 400);
        req.system = vec![SystemBlock::plain("a"), SystemBlock::cached("b")];
        req.messages = vec![Message::user("q"), Message::system("operator note")];
        req.effort = Some(Effort::Low);
        req.auto_cache = true;
        let b = build_body(&req);
        assert_eq!(b["thinking"]["type"], "disabled");
        assert_eq!(b["output_config"]["effort"], "low");
        assert!(b["system"][0].get("cache_control").is_none());
        assert_eq!(b["system"][1]["cache_control"]["type"], "ephemeral");
        assert_eq!(b["messages"][1]["role"], "system");
        assert_eq!(b["cache_control"]["type"], "ephemeral");
        for banned in ["temperature", "top_p", "top_k", "fallbacks"] {
            assert!(b.get(banned).is_none(), "{banned}");
        }
        req.json_schema = Some(json!({"type": "object"}));
        req.fallbacks = true;
        req.thinking = ThinkingMode::BetweenTools;
        let b = build_body(&req);
        assert_eq!(b["output_config"]["format"]["type"], "json_schema");
        assert_eq!(b["fallbacks"], "default");
        assert_eq!(b["thinking"]["type"], "between_tools");
    }

    #[test]
    fn responses_parse_text_refusals_and_fallback_attempts() {
        let v = json!({
            "model": "claude-haiku-5-5",
            "content": [{"type": "thinking", "thinking": ""}, {"type": "text", "text": "Hi"}, {"type": "text", "text": "!"}],
            "stop_reason": "end_turn",
            "usage": {"input_tokens": 10, "output_tokens": 3, "cache_read_input_tokens": 500}
        });
        let r = parse_response(&v, "claude-haiku-5-5").unwrap();
        assert_eq!(r.text, "Hi!");
        assert_eq!(r.usage().cache_read_input_tokens, 500);

        let refused = json!({
            "model": "claude-haiku-5-5", "content": [], "stop_reason": "refusal",
            "stop_details": {"type": "refusal", "category": "cyber"},
            "usage": {"input_tokens": 10, "output_tokens": 0}
        });
        let r = parse_response(&refused, "claude-haiku-5-5").unwrap();
        assert!(r.is_refusal());
        assert_eq!(r.refusal_category.as_deref(), Some("cyber"));

        let fell_back = json!({
            "model": "claude-sonnet-5",
            "content": [{"type": "fallback", "from": {"model": "claude-sonnet-5-5"}, "to": {"model": "claude-sonnet-5"}}, {"type": "text", "text": "ok"}],
            "stop_reason": "end_turn",
            "usage": {"input_tokens": 5, "output_tokens": 2, "iterations": [
                {"type": "message", "input_tokens": 100, "output_tokens": 0},
                {"type": "fallback_message", "input_tokens": 100, "output_tokens": 20}
            ]}
        });
        let r = parse_response(&fell_back, "claude-sonnet-5-5").unwrap();
        assert_eq!(r.attempts.len(), 2);
        assert_eq!(r.attempts[0].model, "claude-sonnet-5-5");
        assert_eq!(r.attempts[1].model, "claude-sonnet-5");
        assert_eq!(r.usage().input_tokens, 200);
        assert!(parse_response(&json!({}), "m").is_err());
    }
}
