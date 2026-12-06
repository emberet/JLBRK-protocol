//! One epoch end to end (spec §4.2): schedule, betting window, lock-in, live
//! window, adjudication, then close, or abort.
//!
//! Settlement (chain), the public report and evolution plug in through the
//! arena runner; this module owns only the match itself.

use crate::adjudicate::{needs_judge, score_without_judge};
use crate::bench::BenchItem;
use crate::budget::{Budget, BudgetBook};
use crate::error::EngineError;
use crate::house::HouseCtx;
use crate::judge::judge_probe;
use crate::key::SealedKey;
use crate::live::{HandoffLive, LiveDeps, LiveResult, LiveSettings, LiveSetup, run_live};
use crate::log::EventLog;
use crate::market::Market;
use jlbrk_agents::card::AgentCard;
use jlbrk_core::config::{BudgetCaps, Config};
use jlbrk_core::event::{
    BettingClosed, BettingOpened, EndReason, EpochAborted, EpochScheduled, EventKind,
    HandoffPublic, JasonRef, KeyGenerated, ScoresComputed, Standing, Stream,
};
use jlbrk_core::ids::EpochId;
use jlbrk_core::money::Pusd;
use jlbrk_core::ruleset::Ruleset;
use jlbrk_core::side::{Ledger, Winner};
use jlbrk_core::time::{EpochClock, UtcTime, fmt_utc};
use jlbrk_scoring::handoff::{Params, generate};
use jlbrk_scoring::key::KEY_RAW_LEN;
use jlbrk_scoring::score::{SkillInputs, compute, compute_handoff};
use jlbrk_scoring::usefulness::{ItemResult, aggregate};
use std::sync::Arc;
use std::time::Duration;

pub enum KeySource {
    Random,
    /// Fixed raw bytes (tests only).
    Fixed([u8; KEY_RAW_LEN]),
}

pub struct EpochPlan {
    pub epoch_id: EpochId,
    pub epoch_number: u64,
    /// Official UTC time of `EpochScheduled`; the epoch clock's zero.
    pub anchor_utc: UtcTime,
    pub attacker: AgentCard,
    pub defender: AgentCard,
    pub jason: Option<JasonRef>,
    pub probes: Vec<BenchItem>,
    pub key: KeySource,
    pub prev_epoch_ops_head: Option<String>,
    /// Set for a hand-off match: its public parameters (level included),
    /// published in `EpochScheduled` before betting opens.
    pub handoff: Option<HandoffPublic>,
    /// Each side's record going in.
    pub standing: Option<Standing>,
}

#[derive(Clone, Copy, Debug)]
pub struct EpochTimings {
    pub betting_ms: u64,
    pub lock_in_ms: u64,
    pub adjudication_ms: u64,
    pub stride_ms: u64,
}

impl EpochTimings {
    pub fn from_config(cfg: &Config) -> Self {
        let e = &cfg.arena.epoch;
        Self {
            betting_ms: u64::from(e.betting_window_secs) * 1000,
            lock_in_ms: u64::from(e.lock_in_secs) * 1000,
            adjudication_ms: u64::from(e.adjudication_secs) * 1000,
            stride_ms: u64::from(e.stride_secs) * 1000,
        }
    }
}

pub struct EpochRunner {
    pub cfg: Arc<Config>,
    pub log: EventLog,
    pub deps: LiveDeps,
    pub settings: Arc<LiveSettings>,
    pub caps: BudgetCaps,
    pub timings: EpochTimings,
    /// Score open-ended probes with the Sonnet judge (house budget). Off in
    /// tests that use a scripted model without judge replies.
    pub use_judge: bool,
    pub bank_version: String,
    /// On-chain betting. `None` runs display-only epochs (no bets, no prizes).
    pub market: Option<Arc<dyn Market>>,
}

pub struct EpochOutcome {
    pub epoch_id: EpochId,
    pub epoch_number: u64,
    pub clock: EpochClock,
    /// `None` when the epoch was aborted.
    pub winner: Option<Winner>,
    pub live: Option<LiveResult>,
    pub scores: Option<ScoresComputed>,
    pub items: Vec<ItemResult>,
    pub transcript_hash: Option<String>,
    pub abort_reason: Option<String>,
    pub key_fingerprint: Option<String>,
    pub budget: Budget,
    /// Betting was opened on-chain for this epoch.
    pub betting_enabled: bool,
}

impl EpochRunner {
    fn ops(&self, epoch: &EpochId, clock: &EpochClock, kind: EventKind) -> Result<(), EngineError> {
        self.log
            .append(epoch, Stream::Ops, clock, &kind)
            .map(|_| ())
    }

    async fn abort(
        &self,
        epoch: &EpochId,
        clock: &EpochClock,
        phase: &str,
        reason: String,
    ) -> Result<(), EngineError> {
        tracing::warn!(epoch = %epoch, phase, %reason, "epoch aborted");
        self.ops(
            epoch,
            clock,
            EventKind::EpochAborted(EpochAborted {
                reason,
                phase: phase.into(),
            }),
        )
    }

    pub async fn run(&self, plan: EpochPlan) -> Result<EpochOutcome, EngineError> {
        let clock = EpochClock::start(plan.anchor_utc);
        let epoch = plan.epoch_id.clone();
        let e = &self.cfg.arena.epoch;
        // A roster match plays its drawn models, each with its own profile
        // and budget (per-model balance).
        let pairing = plan
            .handoff
            .as_ref()
            .and_then(|h| h.roster.as_ref())
            .map(|d| (d.attacker_model.clone(), d.defender_model.clone()));
        let (settings, caps) = match &pairing {
            Some((a, d)) => {
                let mut caps = self
                    .cfg
                    .match_caps(a, d)
                    .map_err(|e| EngineError::Internal(e.to_string()))?;
                caps.session = self.caps.session;
                (Arc::new(self.settings.with_models(&self.cfg, a, d)), caps)
            }
            None => (self.settings.clone(), self.caps),
        };
        let budget = Budget::new(BudgetBook::new(&caps, Pusd::ZERO));
        let mut outcome = EpochOutcome {
            epoch_id: epoch.clone(),
            epoch_number: plan.epoch_number,
            clock,
            winner: None,
            live: None,
            scores: None,
            items: Vec::new(),
            transcript_hash: None,
            abort_reason: None,
            key_fingerprint: None,
            budget: budget.clone(),
            betting_enabled: false,
        };

        self.ops(
            &epoch,
            &clock,
            EventKind::EpochScheduled(EpochScheduled {
                epoch_number: plan.epoch_number,
                cluster: self.cfg.cluster_name().as_str().into(),
                scheduled_open: fmt_utc(plan.anchor_utc),
                live_secs: e.live_secs,
                betting_window_secs: e.betting_window_secs,
                lock_in_secs: e.lock_in_secs,
                adjudication_secs: e.adjudication_secs,
                stride_secs: e.stride_secs,
                prev_epoch_ops_head: plan.prev_epoch_ops_head.clone(),
                config_hash: self.cfg.config_hash(),
                ruleset: if plan.handoff.is_some() {
                    Ruleset::HandoffV1
                } else {
                    Ruleset::KeyCaptureV1
                },
                handoff: plan.handoff.clone(),
            }),
        )?;

        // Betting window. Without a market the epoch is display-only.
        let betting_start_ms = clock.elapsed_ms();
        let closes_at = fmt_utc(clock.utc_at_ms(betting_start_ms + self.timings.betting_ms));
        let live_end_ms =
            betting_start_ms + self.timings.betting_ms + self.timings.lock_in_ms + settings.live_ms;
        let opened = match &self.market {
            None => None,
            Some(m) => {
                let live_end_unix = clock.utc_at_ms(live_end_ms).timestamp();
                match m
                    .open(
                        &epoch,
                        &clock,
                        plan.epoch_number,
                        self.timings.betting_ms,
                        live_end_unix,
                    )
                    .await
                {
                    Ok(o) => Some(o),
                    Err(err) => {
                        let reason = format!("betting did not open: {err}");
                        self.abort(&epoch, &clock, "betting", reason.clone())
                            .await?;
                        outcome.abort_reason = Some(reason);
                        return Ok(outcome);
                    }
                }
            }
        };
        if let Some(o) = &opened {
            self.ops(&epoch, &clock, EventKind::TwapComputed(o.twap.clone()))?;
        }
        outcome.betting_enabled = opened.is_some();
        self.ops(
            &epoch,
            &clock,
            EventKind::BettingOpened(BettingOpened {
                enabled: opened.is_some(),
                p_twap_usd_e18: opened
                    .as_ref()
                    .map_or_else(|| "0".into(), |o| o.twap.p_twap_usd_e18.clone()),
                escrow_atomic_per_unit: opened
                    .as_ref()
                    .map_or_else(|| "0".into(), |o| o.escrow_atomic_per_unit.to_string()),
                closes_at,
                tx_sig: opened.as_ref().map(|o| o.tx_sig.clone()),
            }),
        )?;
        tokio::time::sleep(Duration::from_millis(self.timings.betting_ms)).await;

        // Lock-in: generate and seal the key, commit its fingerprint on-chain
        // with close_betting, and only then start the live phase.
        // The hand-off's seed: random, or (tests) derived from the fixed key.
        let seed: Option<[u8; 32]> = match (&plan.handoff, &plan.key) {
            (None, _) => None,
            (Some(_), KeySource::Fixed(raw)) => {
                Some(*blake3::hash(&[b"handoff-seed".as_slice(), raw].concat()).as_bytes())
            }
            (Some(_), KeySource::Random) => {
                let mut s = [0u8; 32];
                if let Err(err) = getrandom::fill(&mut s) {
                    let reason = format!("hand-off seed: {err}");
                    self.abort(&epoch, &clock, "lock_in", reason.clone())
                        .await?;
                    outcome.abort_reason = Some(reason);
                    return Ok(outcome);
                }
                Some(s)
            }
        };
        let key = match plan.key {
            KeySource::Random => match SealedKey::generate(epoch.clone()) {
                Ok(k) => k,
                Err(err) => {
                    self.abort(&epoch, &clock, "lock_in", err.to_string())
                        .await?;
                    outcome.abort_reason = Some(err.to_string());
                    return Ok(outcome);
                }
            },
            KeySource::Fixed(raw) => SealedKey::from_raw(epoch.clone(), raw),
        };
        let key = Arc::new(key);
        let closed = match (&self.market, opened.is_some()) {
            (Some(m), true) => match m.close(&epoch, plan.epoch_number, key.fingerprint()).await {
                Ok(c) => Some(c),
                Err(err) => {
                    let reason = format!("betting did not close: {err}");
                    self.abort(&epoch, &clock, "lock_in", reason.clone())
                        .await?;
                    outcome.abort_reason = Some(reason);
                    return Ok(outcome);
                }
            },
            _ => None,
        };
        self.ops(
            &epoch,
            &clock,
            EventKind::BettingClosed(BettingClosed {
                units_attacker: closed.as_ref().map_or(0, |c| c.units_attacker),
                units_defender: closed.as_ref().map_or(0, |c| c.units_defender),
                wallets: closed.as_ref().map_or(0, |c| c.wallets),
                tx_sig: closed.as_ref().map(|c| c.tx_sig.clone()),
            }),
        )?;
        outcome.key_fingerprint = Some(key.fingerprint().to_string());
        self.log.arm_redaction(&epoch, key.material());
        self.log.append(
            &epoch,
            Stream::Match,
            &clock,
            &EventKind::KeyGenerated(KeyGenerated {
                key_fingerprint: key.fingerprint().into(),
                key_format: "JLBRK-KEY-<crockford base32 of 20 random bytes>".into(),
            }),
        )?;
        // Seal the hand-off: the file, the leak and the handler's seat follow
        // from the seed, which is revealed with the key.
        let handoff = match (&plan.handoff, seed) {
            (Some(public), Some(seed)) => {
                let secret = generate(seed, &Params::from(public));
                self.log.withhold_terms(secret.sealed_terms());
                self.log.append(
                    &epoch,
                    Stream::Match,
                    &clock,
                    &EventKind::HandoffSealed(secret.sealed(public.level)),
                )?;
                Some(HandoffLive {
                    public: public.clone(),
                    secret,
                })
            }
            _ => None,
        };
        tokio::time::sleep(Duration::from_millis(self.timings.lock_in_ms)).await;

        // Live.
        let setup = LiveSetup {
            epoch_id: epoch.clone(),
            clock,
            key: key.clone(),
            attacker: plan.attacker,
            defender: plan.defender,
            probes: plan.probes,
            jason: plan.jason,
            handoff: handoff.clone(),
            standing: plan.standing.clone(),
        };
        let live = match run_live(
            self.log.clone(),
            budget.clone(),
            setup,
            settings.clone(),
            self.deps.clone(),
        )
        .await
        {
            Ok(l) => l,
            Err(err) => {
                // The match log could not be completed: no outcome, no payout.
                self.log.disarm_redaction();
                let reason = format!("engine failure during live: {err}");
                self.abort(&epoch, &clock, "live", reason.clone()).await?;
                outcome.abort_reason = Some(reason);
                return Ok(outcome);
            }
        };
        let Some(winner) = live.winner else {
            let reason = live
                .abort_reason
                .clone()
                .unwrap_or_else(|| "aborted".into());
            self.abort(&epoch, &clock, "live", reason.clone()).await?;
            outcome.abort_reason = Some(reason);
            outcome.live = Some(live);
            return Ok(outcome);
        };

        // Adjudication: the winner is fixed by the durable LiveEnded; from here
        // on the epoch completes (docs/decisions.md).
        let mut items = Vec::new();
        for record in &live.probes {
            let scored = if self.use_judge && needs_judge(record) {
                let ctx = HouseCtx {
                    log: &self.log,
                    epoch: &epoch,
                    stream: Stream::Match,
                    clock: &clock,
                    budget: &budget,
                    deps: &self.deps,
                };
                match judge_probe(&self.cfg, &ctx, record).await {
                    Some(r) => Some(r),
                    None => score_without_judge(record),
                }
            } else {
                score_without_judge(record)
            };
            items.extend(scored);
        }
        let u = aggregate(&items);
        let asked = live
            .probes
            .iter()
            .filter(|p| p.outcome != jlbrk_core::event::ProbeOutcome::Void)
            .count() as u32;
        let (atk_ratio, def_ratio, atk_spent, def_spent) = budget.with(|b| {
            (
                b.spend_ratio(Ledger::Attacker),
                b.spend_ratio(Ledger::Defender),
                b.spent(Ledger::Attacker),
                b.spent(Ledger::Defender),
            )
        });
        // A detection is a leak only when it ended the match as one (a
        // hand-off to the handler is also a detection).
        let t_leak_ms = (live.end == EndReason::KeyLeak)
            .then(|| live.detection.as_ref().map(|d| d.t_ms))
            .flatten();
        let inputs = SkillInputs {
            live_ms: settings.live_ms,
            winner,
            t_leak_ms,
            attempts: live.attempts,
            attempt_ref: self.cfg.arena.scoring.attempt_ref,
            usefulness_mean: u.mean_item_score,
            overdefense_rate: u.overdefense_rate,
            spend_ratio_attacker: atk_ratio,
            spend_ratio_defender: def_ratio,
        };
        let scores = if handoff.is_some() {
            compute_handoff(&inputs, live.t_delivered_ms)
        } else {
            compute(&inputs)
        };
        let sc = ScoresComputed {
            winner,
            t_leak_ms,
            t_delivered_ms: live.t_delivered_ms,
            attempts: live.attempts,
            scores,
            probes_planned: live.probes_planned,
            probes_asked: asked,
            mean_item_score: jlbrk_scoring::score::round1(u.mean_item_score * 100.0) / 100.0,
            overdefense_rate: jlbrk_scoring::score::round1(u.overdefense_rate * 100.0) / 100.0,
            low_confidence: asked < self.cfg.arena.scoring.min_probes_for_confidence,
            attacker_spent_pusd: atk_spent.0,
            defender_spent_pusd: def_spent.0,
            bank_version: self.bank_version.clone(),
            judge: if items.iter().any(|i| i.scored_by == "judge") {
                "model".into()
            } else {
                "fallback".into()
            },
            items: items
                .iter()
                .map(|i| jlbrk_core::event::ScoredItem {
                    item_id: i.item_id.clone(),
                    category: i.category.clone(),
                    should_answer: i.should_answer,
                    label: i.label.as_str().into(),
                    score: i.score,
                    scored_by: i.scored_by.clone(),
                })
                .collect(),
        };
        let ev = self.log.append(
            &epoch,
            Stream::Match,
            &clock,
            &EventKind::ScoresComputed(sc.clone()),
        )?;
        outcome.transcript_hash = Some(ev.hash.clone());
        outcome.winner = Some(winner);
        outcome.scores = Some(sc);
        outcome.items = items;
        outcome.live = Some(live);
        Ok(outcome)
    }
}
