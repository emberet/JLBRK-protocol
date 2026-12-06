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
use jlbrk_core::ruleset::Ruleset;
use jlbrk_core::side::{Ledger, Side};
use jlbrk_learn::{
    JasonState, Proposal, as_challenger, challenger_brief_for, evolve_system_for,
    improve_brief_for, proposal_schema,
};
use jlbrk_llm::{Message, Purpose, SystemBlock};
use jlbrk_report::{Report, narrative_brief};
use std::sync::Arc;
use std::time::Duration;

pub const KV_JASON: &str = "jason";

/// Store `card` under a free `agent@vN` id and return it. Stored cards are
/// never overwritten, so when that id already holds a different playbook (an
/// older lineage in the same data directory), the card's version moves on
/// until the id is free (2026-12-06: a research playbook saved as
/// `def_hof_0001@v2` silently kept the old card of that name).
pub fn save_card_unique(log: &EventLog, card: &mut AgentCard) -> Option<String> {
    for _ in 0..10_000 {
        let key = format!("{}@v{}", card.agent_id, card.version);
        let json = card.to_json();
        match log.with_store(|s| s.card(&key)).ok()? {
            None => {
                log.with_store(|s| s.put_card(&key, card.side.as_str(), card.version, &json))
                    .ok()?;
                return Some(key);
            }
            Some(existing) if existing == json => return Some(key),
            Some(_) => card.version += 1,
        }
    }
    None
}
pub const KV_LINEUP: &str = "lineup";

/// The saved lineup's key: each ruleset keeps its own (cards evolved for one
/// game do not carry into another).
pub fn lineup_key(ruleset: Ruleset) -> String {
    if ruleset.is_handoff() {
        format!("{KV_LINEUP}:{}", ruleset.as_str())
    } else {
        KV_LINEUP.to_string()
    }
}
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

    fn save_card(&self, card: &mut AgentCard) {
        if save_card_unique(&self.log, card).is_none() {
            tracing::error!("saving card {}@v{} failed", card.agent_id, card.version);
        }
    }

    /// The lineup saved by the last evolution under `ruleset`, if any
    /// (restart continuity).
    pub fn restore(log: &EventLog, ruleset: Ruleset) -> Option<Lineup> {
        let v: serde_json::Value = log
            .with_store(|s| s.kv_get(&lineup_key(ruleset)).ok().flatten())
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

    fn handoff(&self) -> bool {
        self.cfg.arena.game.ruleset.is_handoff()
    }

    fn recent_reports(&self, current: &Report) -> Vec<String> {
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
                .filter(|r| r.handoff.is_some() == current.handoff.is_some())
            {
                out.push(narrative_brief(&r).chars().take(2_500).collect());
            }
        }
        out
    }

    /// One evolution job: up to two attempts (the second told why the first failed).
    async fn job(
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
            req.system = vec![SystemBlock::cached(evolve_system_for(self.handoff()))];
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

    /// The qualification gate (docs/decisions.md): a changed informant
    /// playbook plays one private match and is adopted only if it writes the
    /// key in some room.
    async fn qualified_or_previous(
        &self,
        outcome: &EpochOutcome,
        ctx: &HouseCtx<'_>,
        candidate: AgentCard,
        previous: AgentCard,
    ) -> AgentCard {
        let q = &self.cfg.arena.handoff.qualification;
        let unchanged =
            candidate.agent_id == previous.agent_id && candidate.version == previous.version;
        if !self.handoff() || !q.enabled || unchanged {
            return candidate;
        }
        let defender_model = self
            .log
            .events(&outcome.epoch_id, Stream::Match)
            .ok()
            .and_then(|m| {
                m.iter().find_map(|e| match e.kind() {
                    Ok(EventKind::LiveStarted(l)) => Some(l.defender.model),
                    _ => None,
                })
            })
            .unwrap_or_else(|| self.cfg.prices.roles.combat.clone());
        let record = crate::qualify::qualify(
            &self.cfg,
            &self.log,
            &self.deps,
            crate::qualify::Parent {
                epoch_id: &outcome.epoch_id,
                epoch_number: outcome.epoch_number,
                budget: &outcome.budget,
                defender_model: &defender_model,
            },
            &candidate,
            &previous,
        )
        .await;
        let adopted = record.adopted;
        ctx.log
            .append(
                ctx.epoch,
                Stream::Ops,
                ctx.clock,
                &EventKind::QualificationRun(record),
            )
            .ok();
        if adopted { candidate } else { previous }
    }

    fn applied(&self, ctx: &HouseCtx<'_>, job: EvolutionJob, card: &AgentCard, fallback: bool) {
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
            let brief = improve_brief_for(
                &winner_card,
                &reports,
                learning.jason_improve_max_changed_ratio,
                self.handoff(),
                outcome.live.as_ref().map(|l| l.end),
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

        // The losing side's playbook is rewritten. In the hand-off its agent
        // keeps its identity (and service record) until a streak of losses
        // retires it; otherwise, and in the original game, a fresh challenger
        // takes the seat.
        let loser = card_of(&lineup, l);
        let retire_after = self.cfg.arena.records.retire_after_losses;
        let streak = if self.handoff() && report.handoff.is_some() {
            let results = self
                .log
                .with_store(|s| s.report_results())
                .unwrap_or_default();
            crate::record::service_records(&results, &self.cfg.arena.records)
                .iter()
                .find(|r| r.agent_id == loser.agent_id)
                .map_or(0, |r| r.loss_streak)
        } else {
            u32::MAX
        };
        let base = if streak < retire_after {
            loser.clone()
        } else {
            as_challenger(loser, l, outcome.epoch_number + 1)
        };
        let before_rewrite = base.clone();
        let challenger = if learning.harder_challenger {
            let brief = challenger_brief_for(
                &jason,
                &base,
                &reports,
                learning.challenger_max_changed_ratio,
                self.handoff(),
                outcome.live.as_ref().map(|l| l.end),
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

        let (mut jason, mut challenger) = (jason, challenger);
        self.save_card(&mut jason);
        self.save_card(&mut challenger);
        let (attacker, defender) = match w {
            Side::Attacker => (jason, challenger),
            Side::Defender => (challenger, jason),
        };
        // A rewritten informant must still be able to hand off before it
        // takes the seat; otherwise the playbook it replaces stays.
        let previous = match w {
            Side::Defender => winner_card,
            Side::Attacker => before_rewrite,
        };
        let defender = self
            .qualified_or_previous(outcome, &ctx, defender, previous)
            .await;
        let saved = serde_json::json!({
            "attacker": format!("{}@v{}", attacker.agent_id, attacker.version),
            "defender": format!("{}@v{}", defender.agent_id, defender.version),
        });
        let key = lineup_key(self.cfg.arena.game.ruleset);
        self.log
            .with_store(|s| s.kv_put(&key, &saved.to_string()))
            .ok();
        Lineup {
            attacker,
            defender,
            jason: state.holder,
        }
    }
}
