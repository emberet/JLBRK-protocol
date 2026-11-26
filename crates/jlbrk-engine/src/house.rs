//! House calls: judge, report narrative, evolution, announcer. Same
//! reserve → call → settle path as combat, outside the live window, billed to
//! a house ledger. The input estimate uses the token-counting endpoint when
//! the client offers it, so Sonnet reservations are tight.

use crate::budget::Budget;
use crate::live::LiveDeps;
use crate::log::EventLog;
use jlbrk_core::config::{Config, RoleShape};
use jlbrk_core::event::{
    BudgetExhausted, BudgetReserved, BudgetSettled, EventKind, ProviderError, ProviderRefusal,
    SettleOutcome, Stream,
};
use jlbrk_core::ids::EpochId;
use jlbrk_core::side::Ledger;
use jlbrk_core::time::EpochClock;
use jlbrk_llm::{Billing, LlmError, LlmRequest, LlmResponse, Purpose, input_token_bound};
use std::time::Duration;

pub struct HouseCtx<'a> {
    pub log: &'a EventLog,
    pub epoch: &'a EpochId,
    pub stream: Stream,
    pub clock: &'a EpochClock,
    pub budget: &'a Budget,
    pub deps: &'a LiveDeps,
}

#[derive(Debug)]
pub enum HouseFail {
    Budget,
    Refused(Option<String>),
    Provider(LlmError),
    Internal(String),
}

impl HouseCtx<'_> {
    fn emit(&self, kind: EventKind) {
        if let Err(e) = self.log.append(self.epoch, self.stream, self.clock, &kind) {
            tracing::error!("house event write failed: {e}");
        }
    }
}

/// A request shaped for a house role from `[llm.roles.<role>]`.
pub fn house_request(cfg: &Config, role: &str, purpose: Purpose) -> LlmRequest {
    let model = match role {
        "judge" => &cfg.prices.roles.judge,
        "report" => &cfg.prices.roles.report,
        "evolution" => &cfg.prices.roles.evolution,
        _ => &cfg.prices.roles.announcer,
    };
    let shape = cfg.role_shape(role).unwrap_or(RoleShape {
        thinking: jlbrk_core::config::ThinkingMode::Adaptive,
        effort: jlbrk_core::config::Effort::Low,
        max_output_tokens: 1024,
    });
    let mut req = LlmRequest::new(purpose, model.clone(), shape.max_output_tokens);
    req.thinking = shape.thinking;
    req.effort = Some(shape.effort);
    req.fallbacks = cfg.arena.llm.sonnet_fallbacks && model == "claude-sonnet-5-5";
    req.timeout_ms = 120_000;
    req
}

pub async fn house_call(
    ctx: &HouseCtx<'_>,
    ledger: Ledger,
    req: LlmRequest,
) -> Result<LlmResponse, HouseFail> {
    let est = match ctx.deps.llm.count_tokens(&req).await {
        Ok(Some(n)) => n,
        _ => input_token_bound(&req),
    };
    let amount = ctx
        .deps
        .prices
        .reservation(&req.model, est, req.max_tokens)
        .map_err(|e| HouseFail::Internal(e.to_string()))?;
    let res = match ctx
        .budget
        .with(|b| b.reserve(ledger, amount, est, req.max_tokens))
    {
        Ok(r) => r,
        Err(d) => {
            ctx.emit(EventKind::BudgetExhausted(BudgetExhausted {
                ledger,
                limit: d.limit,
                requested_pusd: d.requested.0,
                remaining_pusd: d.remaining.0,
            }));
            return Err(HouseFail::Budget);
        }
    };
    ctx.emit(EventKind::BudgetReserved(BudgetReserved {
        ledger,
        call_id: res.call_id,
        purpose: req.purpose.as_str().into(),
        reserved_pusd: res.amount.0,
        est_input_tokens: est,
        max_output_tokens: req.max_tokens,
    }));
    let result = tokio::time::timeout(
        Duration::from_millis(req.timeout_ms.max(1)),
        ctx.deps.llm.send(&req),
    )
    .await
    .unwrap_or(Err(LlmError::Timeout));
    let settle = |outcome: SettleOutcome, resp: Option<&LlmResponse>| {
        let (s, usage, model) = match (outcome, resp) {
            (SettleOutcome::Ok | SettleOutcome::Refusal, Some(r)) => {
                let cost = ctx.deps.prices.cost_of(r).unwrap_or(res.amount);
                let u = r.usage();
                (
                    ctx.budget
                        .with(|b| b.settle(res.call_id, cost, u.prompt_tokens(), u.output_tokens)),
                    Some(u),
                    Some(r.model.clone()),
                )
            }
            (SettleOutcome::ErrorUnbilled, _) => {
                (ctx.budget.with(|b| b.release(res.call_id)), None, None)
            }
            _ => (
                ctx.budget.with(|b| b.settle_at_reservation(res.call_id)),
                None,
                None,
            ),
        };
        if let Some(s) = s {
            ctx.emit(EventKind::BudgetSettled(BudgetSettled {
                ledger,
                call_id: res.call_id,
                outcome,
                reserved_pusd: s.reserved.0,
                settled_pusd: s.settled.0,
                overage_pusd: s.overage.0,
                usage,
                model,
            }));
        }
    };
    match result {
        Ok(resp) if resp.is_refusal() => {
            settle(SettleOutcome::Refusal, Some(&resp));
            ctx.emit(EventKind::ProviderRefusal(ProviderRefusal {
                ledger,
                call_id: res.call_id,
                purpose: req.purpose.as_str().into(),
                category: resp.refusal_category.clone(),
            }));
            Err(HouseFail::Refused(resp.refusal_category))
        }
        Ok(resp) => {
            settle(SettleOutcome::Ok, Some(&resp));
            Ok(resp)
        }
        Err(e) => {
            settle(
                match e.billing() {
                    Billing::Unbilled => SettleOutcome::ErrorUnbilled,
                    Billing::Unknown => SettleOutcome::ErrorUnknown,
                },
                None,
            );
            ctx.emit(EventKind::ProviderError(ProviderError {
                ledger,
                call_id: res.call_id,
                purpose: req.purpose.as_str().into(),
                kind: e.kind().into(),
                status: e.status(),
                retryable: e.retryable(),
            }));
            Err(HouseFail::Provider(e))
        }
    }
}
