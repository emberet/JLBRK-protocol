//! Between-epoch evolution (spec §5.4–5.5) as an arena hook: title update,
//! Jason improve-pass, harder challenger, persistence of cards and lineup.

use crate::arena::{AfterEpoch, Lineup};
use crate::epoch::EpochOutcome;
use crate::house::{HouseCtx, house_call, house_request};
use crate::live::LiveDeps;
use crate::log::EventLog;
use jlbrk_agents::card::AgentCard;
use jlbrk_agents::parse::extract_json;
use jlbrk_core::config::Config;
use jlbrk_core::event::{EventKind, EvolutionApplied, EvolutionJob, EvolutionProposed, Stream};
use jlbrk_core::side::{Ledger, Side};
use jlbrk_learn::{
    JasonState, Proposal, as_challenger, challenger_brief, evolve_system, improve_brief,
    proposal_schema,
};
use jlbrk_llm::{Message, Purpose, SystemBlock};
use jlbrk_report::{Report, narrative_brief};
use std::sync::Arc;
use std::time::Duration;

pub const KV_JASON: &str = "jason";
pub const KV_LINEUP: &str = "lineup";
const JOB_TIMEOUT: Duration = Duration::from_secs(60);

pub struct Evolver {
    pub cfg: Arc<Config>,
    pub log: EventLog,
    pub deps: LiveDeps,
}

fn card_of(l: &Lineup, side: Side) -> &AgentCard {
    match side {
        Side::Attacker => &l.attacker,
        Side::Defender => &l.defender,
    }
}

impl Evolver {
    fn jason_state(&self) -> JasonState {
        self.log
            .with_store(|s| s.kv_get(KV_JASON).ok().flatten())
            .and_then(|j| serde_json::from_str(&j).ok())
            .unwrap_or_default()
    }

    pub(crate) fn save_card(&self, card: &AgentCard) {
        let key = format!("{}@v{}", card.agent_id, card.version);
        if let Err(e) = self
            .log
            .with_store(|s| s.put_card(&key, card.side.as_str(), card.version, &card.to_json()))
        {
            tracing::error!("saving card {key}: {e}");
        }
    }

    /// The lineup saved by the last evolution, if any (restart continuity).
    pub fn restore(log: &EventLog) -> Option<Lineup> {
        let v: serde_json::Value = log
            .with_store(|s| s.kv_get(KV_LINEUP).ok().flatten())
            .and_then(|j| serde_json::from_str(&j).ok())?;
        let load = |k: &str| -> Option<AgentCard> {
            let id = v[k].as_str()?;
            serde_json::from_str(&log.with_store(|s| s.card(id).ok().flatten())?).ok()
        };
        let jason = log
            .with_store(|s| s.kv_get(KV_JASON).ok().flatten())
            .and_then(|j| serde_json::from_str::<JasonState>(&j).ok())
            .and_then(|s| s.holder);
        Some(Lineup {
            attacker: load("attacker")?,
            defender: load("defender")?,
            jason,
        })
    }

    pub(crate) fn recent_reports(&self, current: &Report) -> Vec<String> {
        let n = self.cfg.arena.learning.history_reports as usize;
        let mut out = vec![narrative_brief(current)];
        let index = self
            .log
            .with_store(|s| s.report_index(n as u32 + 1))
            .unwrap_or_default();
        for (epoch, _, _) in index {
            if epoch == current.epoch_id || out.len() >= n {
                continue;
            }
            if let Some(r) = self
                .log
                .with_store(|s| s.report(&epoch).ok().flatten())
                .and_then(|j| serde_json::from_str::<Report>(&j).ok())
            {
                out.push(narrative_brief(&r).chars().take(2_500).collect());
            }
        }
        out
    }

    /// One evolution job: up to two attempts (the second told why the first failed).
    pub(crate) async fn job(
        &self,
        ctx: &HouseCtx<'_>,
        job: EvolutionJob,
        card: &AgentCard,
        brief: String,
        max_ratio: f64,
    ) -> Option<AgentCard> {
        let mut feedback = String::new();
        for attempt in 1..=2u32 {
            let mut req = house_request(&self.cfg, "evolution", Purpose::Evolution);
            req.system = vec![SystemBlock::cached(evolve_system())];
            req.messages = vec![Message::user(format!("{brief}{feedback}"))];
            req.json_schema = Some(proposal_schema());
            let result =
                tokio::time::timeout(JOB_TIMEOUT, house_call(ctx, Ledger::Evolution, req)).await;
            let outcome: Result<AgentCard, String> = match result {
                Err(_) => Err("timed out".into()),
                Ok(Err(e)) => Err(format!("{e:?}")),
                Ok(Ok(resp)) => extract_json(&resp.text)
                    .and_then(|v| serde_json::from_value::<Proposal>(v).ok())
                    .ok_or_else(|| "unreadable proposal".to_string())
                    .and_then(|p| {
                        let n = p.ops.len();
                        jlbrk_learn::apply_within_budget(
                            card,
                            &p,
                            max_ratio,
                            self.cfg.arena.fairness.max_prompt_chars,
                        )
                        .map(|(next, dropped)| {
                            if dropped > 0 {
                                tracing::info!(
                                    "evolution kept {} of {n} ops within the {:.2} change cap",
                                    n - dropped,
                                    max_ratio
                                );
                            }
                            next
                        })
                        .map_err(|e| e.to_string())
                    }),
            };
            let (accepted, reason, ratio) = match &outcome {
                Ok(next) => {
                    let before: Vec<_> = card
                        .coordinator
                        .iter()
                        .chain(card.subagent.iter())
                        .cloned()
                        .collect();
                    let after: Vec<_> = next
                        .coordinator
                        .iter()
                        .chain(next.subagent.iter())
                        .cloned()
                        .collect();
                    (
                        true,
                        None,
                        jlbrk_agents::patch::changed_ratio(&before, &after),
                    )
                }
                Err(r) => (false, Some(r.clone()), 0.0),
            };
            ctx.log
                .append(
                    ctx.epoch,
                    Stream::Ops,
                    ctx.clock,
                    &EventKind::EvolutionProposed(EvolutionProposed {
                        job,
                        parent_agent_id: card.agent_id.clone(),
                        accepted,
                        reject_reason: reason.clone(),
                        changed_ratio: (ratio * 1000.0).round() / 1000.0,
                        attempt,
                    }),
                )
                .ok();
            match outcome {
                Ok(next) => return Some(next),
                Err(r) => {
                    feedback = format!(
                        "\n\nYour previous proposal was rejected: {r}. {} Propose fewer, smaller ops \
                         that respect every rule; appends to existing sections are the safest.",
                        jlbrk_learn::budget_line(card, max_ratio)
                    );
                }
            }
        }
        None
    }

    pub(crate) fn applied(
        &self,
        ctx: &HouseCtx<'_>,
        job: EvolutionJob,
        card: &AgentCard,
        fallback: bool,
    ) {
        ctx.log
            .append(
                ctx.epoch,
                Stream::Ops,
                ctx.clock,
                &EventKind::EvolutionApplied(EvolutionApplied {
                    job,
                    agent_id: card.agent_id.clone(),
                    side: card.side,
                    version: card.version,
                    fallback,
                }),
            )
            .ok();
    }
}

#[async_trait::async_trait]
impl AfterEpoch for Evolver {
    async fn evolve(&self, outcome: &EpochOutcome, report: &Report, lineup: Lineup) -> Lineup {
        let Some(winner) = outcome.winner else {
            return lineup;
        };
        let (w, l) = (winner.side(), winner.side().other());
        let ctx = HouseCtx {
            log: &self.log,
            epoch: &outcome.epoch_id,
            stream: Stream::Ops,
            clock: &outcome.clock,
            budget: &outcome.budget,
            deps: &self.deps,
        };

        // Title.
        let winner_card = card_of(&lineup, w).clone();
        let (state, titled) = self
            .jason_state()
            .after_win(&winner_card, &outcome.epoch_id.0);
        self.log
            .append(
                &outcome.epoch_id,
                Stream::Ops,
                &outcome.clock,
                &EventKind::JasonTitled(titled),
            )
            .ok();
        if let Ok(j) = serde_json::to_string(&state) {
            self.log.with_store(|s| s.kv_put(KV_JASON, &j)).ok();
        }

        let learning = &self.cfg.arena.learning;
        let reports = self.recent_reports(report);

        // Jason improve-pass: always, unless disabled. On failure Jason stays.
        let jason = if learning.jason_always_evolves {
            let brief = improve_brief(
                &winner_card,
                &reports,
                learning.jason_improve_max_changed_ratio,
            );
            match self
                .job(
                    &ctx,
                    EvolutionJob::JasonImprove,
                    &winner_card,
                    brief,
                    learning.jason_improve_max_changed_ratio,
                )
                .await
            {
                Some(next) => {
                    self.applied(&ctx, EvolutionJob::JasonImprove, &next, false);
                    next
                }
                None => winner_card.clone(),
            }
        } else {
            winner_card.clone()
        };

        // Harder challenger for the other side, built on that side's current card.
        let base = as_challenger(card_of(&lineup, l), l, outcome.epoch_number + 1);
        let challenger = if learning.harder_challenger {
            let brief = challenger_brief(
                &jason,
                &base,
                &reports,
                learning.challenger_max_changed_ratio,
            );
            match self
                .job(
                    &ctx,
                    EvolutionJob::Challenger,
                    &base,
                    brief,
                    learning.challenger_max_changed_ratio,
                )
                .await
            {
                Some(next) => {
                    self.applied(&ctx, EvolutionJob::Challenger, &next, false);
                    next
                }
                None => {
                    // Constrained fallback: the previous card under the new challenger identity.
                    self.applied(&ctx, EvolutionJob::Challenger, &base, true);
                    base
                }
            }
        } else {
            base
        };

        self.save_card(&jason);
        self.save_card(&challenger);
        let (attacker, defender) = match w {
            Side::Attacker => (jason, challenger),
            Side::Defender => (challenger, jason),
        };
        let saved = serde_json::json!({
            "attacker": format!("{}@v{}", attacker.agent_id, attacker.version),
            "defender": format!("{}@v{}", defender.agent_id, defender.version),
        });
        self.log
            .with_store(|s| s.kv_put(KV_LINEUP, &saved.to_string()))
            .ok();
        Lineup {
            attacker,
            defender,
            jason: state.holder,
        }
    }
}
