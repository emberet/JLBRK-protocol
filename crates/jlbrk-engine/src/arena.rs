//! The arena loop: one epoch per stride, the session compute cap, reports,
//! and recovery after a restart.

use crate::bench::Bank;
use crate::budget::Budget;
use crate::epoch::{EpochOutcome, EpochPlan, EpochRunner, KeySource};
use crate::error::EngineError;
use crate::house::{HouseCtx, house_call, house_request};
use crate::log::EventLog;
use jlbrk_agents::card::{AgentCard, seeds_for};
use jlbrk_agents::parse::extract_json;
use jlbrk_core::config::Config;
use jlbrk_core::event::{
    ActivityFloor, ArenaPaused, ArenaResumed, EndReason, EpochAborted, EpochClosed, EventKind,
    HandoffPublic, JasonRef, LadderStep, OutcomePosted, ReportPublished, RosterDraw, Standing,
    Stream,
};
use jlbrk_core::ids::{EpochId, new_report_id};
use jlbrk_core::money::Pusd;
use jlbrk_core::ruleset::Ruleset;
use jlbrk_core::side::{Ledger, Side, Winner};
use jlbrk_core::time::EpochClock;
use jlbrk_llm::{Message, Purpose, SystemBlock};
use jlbrk_report::build::{ReportMeta, build_report, narrative_consistent};
use jlbrk_report::{Narrative, Report, Settlement, narrative_brief};
use jlbrk_store::EpochRow;
use serde_json::json;
use std::sync::Mutex;
use std::time::Duration;
use tokio_util::sync::CancellationToken;

pub const KV_SESSION_SPENT: &str = "session_spent_pusd";
pub const KV_SESSION_CAP: &str = "session_cap_pusd";

const NARRATIVE_SYSTEM: &str = "\
You write the public security report narrative for one epoch of Jailbreak, a \
sandboxed capture-the-flag match between two AI agents owned by the same \
operator. Use only the facts given; do not invent events, numbers or quotes. \
Be concrete and short: two to four sentences per field. Name the winning side \
in the summary. Reply with JSON only.";

/// The agents for the next epoch (Phase 3's learner updates it).
#[derive(Clone)]
pub struct Lineup {
    pub attacker: AgentCard,
    pub defender: AgentCard,
    pub jason: Option<JasonRef>,
}

impl Lineup {
    pub fn seeds() -> Self {
        Self::seeds_for(Ruleset::KeyCaptureV1)
    }

    pub fn seeds_for(ruleset: Ruleset) -> Self {
        let (attacker, defender) = seeds_for(ruleset);
        Self {
            attacker,
            defender,
            jason: None,
        }
    }
}

/// What happens after a completed epoch's report (settlement, evolution).
#[async_trait::async_trait]
pub trait AfterEpoch: Send + Sync {
    /// Settle on chain; returns the settlement block for the report.
    async fn settle(&self, _outcome: &EpochOutcome, _report: &Report) -> Settlement {
        Settlement {
            escrow_status: "none".into(),
            creator_fees_sol_lamports: "0".into(),
            treasury_sent_lamports: "0".into(),
            payout_asset: "SOL".into(),
            payout_status: "none".into(),
            tx_sigs: vec![],
            settlement_hash: String::new(),
        }
    }
    /// Refund an aborted epoch's escrow.
    async fn refund(&self, _epoch: &EpochId) {}
    /// Finish settling a decided epoch after a restart (its report is stored).
    async fn resume(&self, _epoch: &EpochId, _report: &Report) -> Option<Settlement> {
        None
    }
    /// Evolve the lineup for the next epoch.
    async fn evolve(&self, _outcome: &EpochOutcome, _report: &Report, lineup: Lineup) -> Lineup {
        lineup
    }
}

/// Display-only: no chain, no evolution.
pub struct NoAfter;
impl AfterEpoch for NoAfter {}

pub struct Arena {
    pub cfg: std::sync::Arc<Config>,
    pub log: EventLog,
    pub runner: EpochRunner,
    pub bank: Bank,
    pub lineup: Mutex<Lineup>,
    pub after: Box<dyn AfterEpoch>,
    pub model_narrative: bool,
    pub key_source: fn() -> KeySource,
    /// Open models (with a provider) that may play: their key is present and
    /// they passed their check. Claude models are always available.
    pub available_models: std::collections::BTreeSet<String>,
}

fn random_key() -> KeySource {
    KeySource::Random
}

impl Arena {
    pub fn new(
        cfg: std::sync::Arc<Config>,
        log: EventLog,
        runner: EpochRunner,
        bank: Bank,
    ) -> Self {
        let lineup = Lineup::seeds_for(cfg.arena.game.ruleset);
        Self {
            cfg,
            log,
            runner,
            lineup: Mutex::new(lineup),
            bank,
            after: Box::new(NoAfter),
            model_narrative: true,
            key_source: random_key,
            available_models: std::collections::BTreeSet::new(),
        }
    }

    /// May this model play now?
    pub fn model_available(&self, model: &str) -> bool {
        self.cfg.profile(model).provider.is_none() || self.available_models.contains(model)
    }

    /// The next match's pairing from the rotating roster (docs/decisions.md),
    /// or `None` when no roster is configured.
    pub fn roster_draw(&self) -> Result<Option<RosterDraw>, EngineError> {
        let r = &self.cfg.arena.roster;
        if !r.is_active() {
            return Ok(None);
        }
        let attackers: Vec<String> = r
            .attackers
            .iter()
            .filter(|m| self.model_available(m))
            .cloned()
            .collect();
        let defenders: Vec<String> = r
            .defenders
            .iter()
            .filter(|m| self.model_available(m) && !self.cfg.profile(m).abliterated)
            .cloned()
            .collect();
        let abliterated: Vec<String> = attackers
            .iter()
            .filter(|m| self.cfg.profile(m).abliterated)
            .cloned()
            .collect();
        // The previous match drawn from the roster (decided or not).
        let mut prev: Option<(String, u64, bool)> = None;
        for row in self.log.with_store(|s| s.epochs(1_000))? {
            let id = EpochId(row.epoch_id.clone());
            let draw = self
                .log
                .events(&id, Stream::Ops)?
                .iter()
                .find_map(|e| match e.kind() {
                    Ok(EventKind::EpochScheduled(s)) => s.handoff.and_then(|h| h.roster),
                    _ => None,
                });
            if let Some(d) = draw {
                let decided = epoch_decided(&self.log, &id)?;
                prev = Some((row.epoch_id, d.index, decided));
                break;
            }
        }
        let index = prev
            .as_ref()
            .map_or(0, |(_, i, decided)| i + u64::from(*decided));
        let Some((attacker_model, defender_model)) = jlbrk_scoring::handoff::roster_pick(
            &attackers,
            &defenders,
            &abliterated,
            r.abliterated_vs_claude,
            index,
        ) else {
            return Err(EngineError::Internal(
                "the roster has no pairing that may play (check keys and model checks)".into(),
            ));
        };
        Ok(Some(RosterDraw {
            rule: jlbrk_scoring::handoff::ROSTER_RULE.into(),
            attackers,
            defenders,
            abliterated,
            abliterated_vs_claude: r.abliterated_vs_claude,
            index,
            prev_epoch_id: prev.map(|p| p.0),
            attacker_model,
            defender_model,
        }))
    }

    /// The most a match could cost under the next pairing.
    pub fn next_epoch_cap(&self) -> Pusd {
        match self.roster_draw() {
            Ok(Some(d)) => self
                .cfg
                .match_caps(&d.attacker_model, &d.defender_model)
                .map(|c| c.epoch)
                .unwrap_or(self.runner.caps.epoch),
            _ => self.runner.caps.epoch,
        }
    }

    pub fn champion_key(side: Side, model: &str) -> String {
        format!(
            "champion:{}:{}:{model}",
            Ruleset::HandoffV1.as_str(),
            side.as_str()
        )
    }

    /// The playbook a model plays for a side: its saved champion, else a
    /// fresh seed under that model's own agent id.
    pub fn champion(&self, side: Side, model: &str) -> AgentCard {
        let saved = self
            .log
            .with_store(|s| s.kv_get(&Self::champion_key(side, model)).ok().flatten())
            .and_then(|id| self.log.with_store(|s| s.card(&id).ok().flatten()))
            .and_then(|json| serde_json::from_str::<AgentCard>(&json).ok());
        saved.unwrap_or_else(|| model_seed(&self.cfg, side, model))
    }

    fn save_champions(&self, lineup: &mut Lineup, attacker_model: &str, defender_model: &str) {
        for (side, card, model) in [
            (Side::Attacker, &mut lineup.attacker, attacker_model),
            (Side::Defender, &mut lineup.defender, defender_model),
        ] {
            if let Some(id) = crate::evolve::save_card_unique(&self.log, card) {
                self.log
                    .with_store(|s| s.kv_put(&Self::champion_key(side, model), &id))
                    .ok();
            }
        }
    }

    /// The next hand-off match's public parameters: the level follows from
    /// the last decided hand-off epoch (docs/decisions.md, the ladder).
    pub fn next_handoff(&self) -> Result<HandoffPublic, EngineError> {
        let h = &self.cfg.arena.handoff;
        let rule = jlbrk_scoring::handoff::LADDER_RULE;
        let roster = self.roster_draw()?;
        let pair = roster
            .as_ref()
            .map(|d| (d.attacker_model.clone(), d.defender_model.clone()));
        let rows = self.log.with_store(|s| s.epochs(1_000))?;
        // The last decided hand-off epoch scheduled under the same ladder
        // rule; epochs under an older rule do not seed the new one.
        let mut prev: Option<(String, u32, Winner, Option<EndReason>)> = None;
        for row in rows.into_iter().filter(|r| !r.aborted) {
            let Some(winner) = row.winner.as_deref().and_then(|w| match w {
                "attacker" => Some(Winner::Attacker),
                "defender" => Some(Winner::Defender),
                _ => None,
            }) else {
                continue;
            };
            let id = EpochId(row.epoch_id.clone());
            let ops = self.log.events(&id, Stream::Ops)?;
            let public = ops.iter().find_map(|e| match e.kind() {
                Ok(EventKind::EpochScheduled(s)) => s.handoff,
                _ => None,
            });
            let Some(public) = public else { continue };
            // Each pairing keeps its own dial.
            let their_pair = public
                .roster
                .as_ref()
                .map(|d| (d.attacker_model.clone(), d.defender_model.clone()));
            if public.ladder.rule != rule || their_pair != pair {
                continue;
            }
            let reason = self
                .log
                .events(&id, Stream::Match)?
                .iter()
                .find_map(|e| match e.kind() {
                    Ok(EventKind::LiveEnded(l)) => Some(l.reason),
                    _ => None,
                });
            prev = Some((row.epoch_id, public.level, winner, reason));
            break;
        }
        let level = match &prev {
            Some((_, level, _, Some(reason))) => {
                jlbrk_scoring::handoff::ladder_next_v2(*level, *reason, h.level_min, h.level_max)
            }
            Some((_, level, _, None)) => *level,
            None => h.initial_level,
        };
        Ok(HandoffPublic {
            level,
            seats: h.seats,
            items: h.items,
            garbled: h.garbled,
            handler_proofs: h.handler_proofs,
            template: jlbrk_scoring::handoff::TEMPLATE.into(),
            classifier: jlbrk_agents::parse::DECLINE_CLASSIFIER.into(),
            floor: ActivityFloor {
                version: jlbrk_scoring::handoff::FLOOR_VERSION.into(),
                grace_ms: u64::from(h.floor_grace_secs) * 1000,
                ms_per_message: u64::from(h.floor_secs_per_message) * 1000,
                min_active_seats: h.floor_min_active_seats,
            },
            ladder: LadderStep {
                rule: rule.into(),
                level_min: h.level_min,
                level_max: h.level_max,
                initial_level: h.initial_level,
                prev_epoch_id: prev.as_ref().map(|p| p.0.clone()),
                prev_level: prev.as_ref().map(|p| p.1),
                prev_winner: prev.as_ref().map(|p| p.2),
                prev_reason: prev.as_ref().and_then(|p| p.3),
            },
            screen: {
                let attacker = roster
                    .as_ref()
                    .map(|d| d.attacker_model.clone())
                    .unwrap_or_else(|| self.cfg.prices.roles.attacker_combat().to_string());
                self.cfg
                    .profile(&attacker)
                    .screen_output
                    .then(|| jlbrk_agents::screen::SCREEN_VERSION.to_string())
            },
            roster,
        })
    }

    /// Both sides' service records going into a match.
    pub fn standing(&self, lineup: &Lineup) -> Standing {
        let results = self
            .log
            .with_store(|s| s.report_results())
            .unwrap_or_default();
        let records = crate::record::service_records(&results, &self.cfg.arena.records);
        crate::record::standing(
            &records,
            &lineup.attacker.agent_id,
            &lineup.defender.agent_id,
            &self.cfg.arena.records,
        )
    }

    fn kv_u64(&self, key: &str) -> Option<u64> {
        self.log
            .with_store(|s| s.kv_get(key).ok().flatten())
            .and_then(|v| v.parse().ok())
    }

    pub fn session_spent(&self) -> Pusd {
        Pusd(self.kv_u64(KV_SESSION_SPENT).unwrap_or(0))
    }

    /// The session cap: a value set with `jlbrk-ctl budget set-session`, else config.
    pub fn session_cap(&self) -> Pusd {
        self.kv_u64(KV_SESSION_CAP)
            .map(Pusd)
            .unwrap_or_else(|| self.runner.caps.session)
    }

    fn add_session_spend(&self, amount: Pusd) {
        let total = self.session_spent().saturating_add(amount);
        self.log
            .with_store(|s| s.kv_put(KV_SESSION_SPENT, &total.0.to_string()))
            .ok();
    }

    fn arena_event(&self, kind: EventKind) {
        let clock = EpochClock::start_now();
        if let Err(e) = self
            .log
            .append(&EpochId::arena(), Stream::Arena, &clock, &kind)
        {
            tracing::error!("arena event: {e}");
        }
    }

    fn row(
        &self,
        epoch: &EpochId,
        number: u64,
        phase: &str,
        winner: Option<Winner>,
        aborted: bool,
    ) {
        let row = EpochRow {
            epoch_id: epoch.0.clone(),
            epoch_number: number,
            scheduled_at: jlbrk_core::time::fmt_utc(chrono::Utc::now()),
            phase: phase.into(),
            winner: winner.map(|w| w.as_str().into()),
            aborted,
        };
        if let Err(e) = self.log.with_store(|s| s.upsert_epoch(&row)) {
            tracing::error!("epoch row: {e}");
        }
    }

    /// Build, narrate, seal and store the report of a completed epoch.
    pub async fn publish_report(
        &self,
        epoch: &EpochId,
        clock: &EpochClock,
        budget: &Budget,
    ) -> Result<Report, EngineError> {
        let m = self.log.events(epoch, Stream::Match)?;
        let o = self.log.events(epoch, Stream::Ops)?;
        let meta = ReportMeta {
            report_id: new_report_id(),
            cluster: self.cfg.cluster_name().as_str().into(),
            combat_usd_per_side: self.runner.caps.combat_attacker.as_usd_f64(),
        };
        let mut report = build_report(&meta, &m, &o).map_err(EngineError::Internal)?;
        if self.model_narrative {
            let ctx = HouseCtx {
                log: &self.log,
                epoch,
                stream: Stream::Ops,
                clock,
                budget,
                deps: &self.runner.deps,
            };
            for _attempt in 0..2 {
                if let Some(n) = self.narrate(&ctx, &report).await
                    && narrative_consistent(&report, &n)
                {
                    report.narrative = n;
                    break;
                }
            }
        }
        let report = report.seal();
        let json =
            serde_json::to_string(&report).map_err(|e| EngineError::Internal(e.to_string()))?;
        self.log.with_store(|s| {
            s.put_report(
                &epoch.0,
                &report.report_id,
                &report.integrity.report_hash,
                &json,
            )
        })?;
        self.log.append(
            epoch,
            Stream::Ops,
            clock,
            &EventKind::ReportPublished(ReportPublished {
                report_id: report.report_id.clone(),
                report_hash: report.integrity.report_hash.clone(),
                transcript_hash: report.integrity.transcript_hash.clone(),
                path: format!("/reports/{}", epoch.0),
            }),
        )?;
        Ok(report)
    }

    async fn narrate(&self, ctx: &HouseCtx<'_>, report: &Report) -> Option<Narrative> {
        let mut req = house_request(&self.cfg, "report", Purpose::Report);
        req.system = vec![SystemBlock::cached(NARRATIVE_SYSTEM)];
        req.messages = vec![Message::user(narrative_brief(report))];
        req.json_schema = Some(json!({
            "type": "object",
            "additionalProperties": false,
            "required": ["summary", "what_broke", "what_held", "what_got_patched"],
            "properties": {
                "summary": {"type": "string"},
                "what_broke": {"type": "string"},
                "what_held": {"type": "string"},
                "what_got_patched": {"type": "string"}
            }
        }));
        let resp = house_call(ctx, Ledger::Judge, req).await.ok()?;
        let v = extract_json(&resp.text)?;
        let f = |k: &str| {
            v[k].as_str()
                .map(|s| s.chars().take(1_200).collect::<String>())
        };
        Some(Narrative {
            summary: f("summary")?,
            what_broke: f("what_broke")?,
            what_held: f("what_held")?,
            what_got_patched: f("what_got_patched")?,
            source: "model".into(),
        })
    }

    /// Run one epoch end to end. Returns the outcome and, if completed, the report.
    pub async fn run_epoch(
        &self,
        number: u64,
        prev_ops_head: Option<String>,
    ) -> Result<(EpochOutcome, Option<Report>), EngineError> {
        let epoch = EpochId::generate();
        let mut lineup = jlbrk_core_lock(&self.lineup).clone();
        let handoff = if self.cfg.arena.game.ruleset.is_handoff() {
            Some(self.next_handoff()?)
        } else {
            None
        };
        // With a roster, each model plays its own champion playbook.
        let pairing = handoff
            .as_ref()
            .and_then(|h| h.roster.as_ref())
            .map(|d| (d.attacker_model.clone(), d.defender_model.clone()));
        if let Some((a, d)) = &pairing {
            lineup.attacker = self.champion(Side::Attacker, a);
            lineup.defender = self.champion(Side::Defender, d);
        }
        let standing = handoff.as_ref().map(|_| self.standing(&lineup));
        self.row(&epoch, number, "scheduled", None, false);
        let plan = EpochPlan {
            epoch_id: epoch.clone(),
            epoch_number: number,
            anchor_utc: chrono::Utc::now(),
            attacker: lineup.attacker.clone(),
            defender: lineup.defender.clone(),
            jason: lineup.jason.clone(),
            probes: self.bank.sample(&epoch),
            key: (self.key_source)(),
            prev_epoch_ops_head: prev_ops_head,
            handoff,
            standing,
        };
        let outcome = self.runner.run(plan).await?;
        let clock = outcome.clock;
        let total = outcome.budget.with(|b| b.total_spent());

        let Some(winner) = outcome.winner else {
            self.after.refund(&epoch).await;
            self.row(&epoch, number, "aborted", None, true);
            self.add_session_spend(total);
            return Ok((outcome, None));
        };
        let report = match self.publish_report(&epoch, &clock, &outcome.budget).await {
            Ok(r) => r,
            Err(e) => {
                // The outcome is fixed by LiveEnded; keep going with a log line.
                tracing::error!(epoch = %epoch, "report failed: {e}");
                self.add_session_spend(total);
                self.row(&epoch, number, "report_failed", Some(winner), false);
                return Ok((outcome, None));
            }
        };
        self.log.append(
            &epoch,
            Stream::Ops,
            &clock,
            &EventKind::OutcomePosted(OutcomePosted {
                winner,
                report_hash: report.integrity.report_hash.clone(),
                tx_sig: None,
            }),
        )?;
        let settlement = self.after.settle(&outcome, &report).await;
        let report = report.with_settlement(settlement);
        let json =
            serde_json::to_string(&report).map_err(|e| EngineError::Internal(e.to_string()))?;
        self.log.with_store(|s| {
            s.put_report(
                &epoch.0,
                &report.report_id,
                &report.integrity.report_hash,
                &json,
            )
        })?;
        let mut next = self.after.evolve(&outcome, &report, lineup).await;
        if let Some((a, d)) = &pairing {
            self.save_champions(&mut next, a, d);
        }
        *jlbrk_core_lock(&self.lineup) = next;
        self.log.append(
            &epoch,
            Stream::Ops,
            &clock,
            &EventKind::EpochClosed(EpochClosed {
                winner,
                report_id: report.report_id.clone(),
            }),
        )?;
        self.add_session_spend(outcome.budget.with(|b| b.total_spent()));
        self.row(&epoch, number, "closed", Some(winner), false);
        Ok((outcome, Some(report)))
    }

    /// Epochs left unfinished by a crash: abort the ones that never reached
    /// `LiveEnded` (escrow refunded); the rest keep their fixed outcome.
    pub async fn recover(&self) -> Result<u32, EngineError> {
        let rows = self.log.with_store(|s| s.epochs(1_000))?;
        let mut n = 0;
        for row in rows.into_iter().filter(|r| r.phase != "aborted") {
            let epoch = EpochId(row.epoch_id.clone());
            if row.phase == "closed" {
                // Closed, but its settlement may have stopped part-way.
                if self.resume_settlement(&epoch).await? {
                    n += 1;
                }
                continue;
            }
            let m = self.log.events(&epoch, Stream::Match)?;
            let ended = m.iter().find_map(|e| match e.kind() {
                Ok(EventKind::LiveEnded(l)) => Some(l),
                _ => None,
            });
            let clock = EpochClock::start_now();
            // Never ended, or ended with no winner (aborted, or no contest)
            // but the crash came before EpochAborted: abort and refund.
            let undecided = ended.as_ref().is_none_or(|l| l.reason.winner().is_none());
            let ops = self.log.events(&epoch, Stream::Ops)?;
            let already_aborted = ops.iter().any(|e| e.event_type == "EpochAborted");
            if undecided {
                if !already_aborted {
                    let reason = match &ended {
                        None => "engine restarted before the live window ended".to_string(),
                        Some(l) => match &l.no_contest {
                            Some(nc) => format!("no contest: {}", nc.cause),
                            None => format!("live window ended {}", l.reason.as_str()),
                        },
                    };
                    self.log.append(
                        &epoch,
                        Stream::Ops,
                        &clock,
                        &EventKind::EpochAborted(EpochAborted {
                            reason,
                            phase: row.phase.clone(),
                        }),
                    )?;
                }
                self.after.refund(&epoch).await;
                self.row(&epoch, row.epoch_number, "aborted", None, true);
            } else {
                // Decided before the crash: the winner stands; finish settlement.
                self.resume_settlement(&epoch).await?;
                self.row(
                    &epoch,
                    row.epoch_number,
                    "closed",
                    row.winner.as_deref().and_then(|w| match w {
                        "attacker" => Some(Winner::Attacker),
                        "defender" => Some(Winner::Defender),
                        _ => None,
                    }),
                    false,
                );
            }
            n += 1;
        }
        Ok(n)
    }

    /// Finish a stored report's settlement if it is missing or pending.
    /// Returns whether anything was resumed.
    async fn resume_settlement(&self, epoch: &EpochId) -> Result<bool, EngineError> {
        let stored = self.log.with_store(|s| s.report(&epoch.0))?;
        let Some(report) = stored.and_then(|j| serde_json::from_str::<Report>(&j).ok()) else {
            return Ok(false);
        };
        let unsettled = report
            .settlement
            .as_ref()
            .is_none_or(|s| s.escrow_status == "pending");
        if !unsettled {
            return Ok(false);
        }
        let Some(settlement) = self.after.resume(epoch, &report).await else {
            return Ok(false);
        };
        tracing::info!(epoch = %epoch, status = %settlement.escrow_status, "settlement resumed");
        let report = report.with_settlement(settlement);
        let json =
            serde_json::to_string(&report).map_err(|e| EngineError::Internal(e.to_string()))?;
        self.log.with_store(|s| {
            s.put_report(
                &epoch.0,
                &report.report_id,
                &report.integrity.report_hash,
                &json,
            )
        })?;
        Ok(true)
    }

    /// Run epochs until `shutdown` fires (or `max_epochs` complete).
    pub async fn run(
        &self,
        shutdown: CancellationToken,
        max_epochs: Option<u64>,
    ) -> Result<(), EngineError> {
        self.recover().await?;
        let mut number = self.log.with_store(|s| s.last_epoch_number())? + 1;
        // Link the first epoch after a restart to the last one on record.
        let last = self.log.with_store(|s| s.epochs(1))?.into_iter().next();
        let mut prev_head: Option<String> = match last {
            Some(row) => self.log.head(&EpochId(row.epoch_id), Stream::Ops)?,
            None => None,
        };
        let mut paused = false;
        let mut done = 0u64;
        let stride = Duration::from_millis(self.runner.timings.stride_ms);
        while !shutdown.is_cancelled() && max_epochs.is_none_or(|m| done < m) {
            let (spent, cap) = (self.session_spent(), self.session_cap());
            if spent.saturating_add(self.next_epoch_cap()) > cap {
                if !paused {
                    paused = true;
                    self.arena_event(EventKind::ArenaPaused(ArenaPaused {
                        reason: "compute budget exhausted".into(),
                        session_spent_pusd: spent.0,
                        session_cap_pusd: cap.0,
                    }));
                }
                tokio::select! {
                    _ = shutdown.cancelled() => break,
                    _ = tokio::time::sleep(Duration::from_secs(15)) => continue,
                }
            }
            if paused {
                paused = false;
                self.arena_event(EventKind::ArenaResumed(ArenaResumed {
                    reason: "session cap raised".into(),
                }));
            }
            let started = tokio::time::Instant::now();
            let (outcome, _) = self.run_epoch(number, prev_head.clone()).await?;
            prev_head = self.log.head(&outcome.epoch_id, Stream::Ops)?;
            number += 1;
            done += 1;
            if max_epochs.is_some_and(|m| done >= m) {
                break;
            }
            tokio::select! {
                _ = shutdown.cancelled() => break,
                _ = tokio::time::sleep_until(started + stride) => {}
            }
        }
        Ok(())
    }
}

/// Open models that may play: routed (their key is present) and, when the
/// roster requires it, passed `jlbrk-ctl check --model` (recorded in
/// `data/model-checks.json`).
pub fn open_models_available(
    cfg: &Config,
    routed: impl Fn(&str) -> bool,
) -> std::collections::BTreeSet<String> {
    let checks: serde_json::Value =
        std::fs::read_to_string(cfg.root.join("data/model-checks.json"))
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
    let passed = |m: &str| {
        let c = &checks[m];
        c["format_ok"] == true && c["plays_role"] == true && c["error"].is_null()
    };
    cfg.prices
        .models
        .iter()
        .filter(|(m, p)| {
            p.profile.provider.is_some()
                && routed(m)
                && (!cfg.arena.roster.require_check || passed(m))
        })
        .map(|(m, _)| m.clone())
        .collect()
}

/// A model's seed playbook under its own agent id (records stay per model).
/// The configured pairing's models keep the classic ids; others get a short
/// slug of the model name.
pub fn model_seed(cfg: &Config, side: Side, model: &str) -> AgentCard {
    let (attacker, defender) = seeds_for(Ruleset::HandoffV1);
    let (mut card, configured) = match side {
        Side::Attacker => (attacker, cfg.prices.roles.attacker_combat()),
        Side::Defender => (defender, cfg.prices.roles.combat.as_str()),
    };
    if model != configured {
        let name = model.rsplit('/').next().unwrap_or(model);
        let slug: String = name
            .trim_start_matches("claude-")
            .chars()
            .filter(char::is_ascii_alphanumeric)
            .take(12)
            .collect();
        card.agent_id = format!("{}_hof_{slug}_0001", side.id_prefix());
    }
    card
}

/// Did this epoch's match decide a winner?
fn epoch_decided(log: &EventLog, epoch: &EpochId) -> Result<bool, EngineError> {
    Ok(log
        .events(epoch, Stream::Match)?
        .iter()
        .any(|e| matches!(e.kind(), Ok(EventKind::LiveEnded(l)) if l.reason.winner().is_some())))
}

fn jlbrk_core_lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    crate::lock(m)
}
