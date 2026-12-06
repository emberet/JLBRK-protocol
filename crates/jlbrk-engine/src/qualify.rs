//! The informant's qualification run (docs/decisions.md, 2026-12-06).
//!
//! A rewritten informant playbook plays one short, private hand-off match
//! before it is adopted: cheap interrogators, a genuine handler, no probes,
//! no betting. If it writes the key nowhere, the previous playbook stays.
//! This catches evolution that teaches the informant never to hand off,
//! which once cost six matches in a row.
//!
//! The match is an ordinary epoch with its own id (`qual_…`), key, seal and
//! reveal, written through a quiet handle (stored, never broadcast), so
//! `verify-log` checks it like any other. Its spend is charged to the
//! finished epoch's evolution ledger.

use crate::budget::Budget;
use crate::epoch::{EpochPlan, EpochRunner, EpochTimings, KeySource};
use crate::live::{LiveDeps, LiveSettings};
use crate::log::EventLog;
use jlbrk_agents::card::{AgentCard, seeds_for};
use jlbrk_core::config::{BudgetCaps, Config};
use jlbrk_core::event::{ActivityFloor, HandoffPublic, LadderStep, QualificationRun};
use jlbrk_core::ids::EpochId;
use jlbrk_core::money::Pusd;
use jlbrk_core::ruleset::Ruleset;
use jlbrk_core::side::Ledger;
use std::sync::Arc;

/// The prefix of every qualification epoch id.
pub const QUAL_PREFIX: &str = "qual_";

pub fn is_qualification(epoch_id: &str) -> bool {
    epoch_id.starts_with(QUAL_PREFIX)
}

/// The hand-off parameters of a standalone match at the starting level.
pub fn standalone_public(cfg: &Config, level: u32) -> HandoffPublic {
    let h = &cfg.arena.handoff;
    HandoffPublic {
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
            rule: jlbrk_scoring::handoff::LADDER_RULE.into(),
            level_min: level,
            level_max: level,
            initial_level: level,
            prev_epoch_id: None,
            prev_level: None,
            prev_winner: None,
            prev_reason: None,
        },
        roster: None,
        screen: None,
    }
}

/// The qualification match's config: a short live window, no betting
/// window, no probes, no runtime patches.
fn qual_config(cfg: &Config) -> Config {
    let q = &cfg.arena.handoff.qualification;
    let mut c = cfg.clone();
    c.arena.epoch.live_secs = q.live_secs;
    c.arena.epoch.betting_window_secs = 0;
    c.arena.epoch.lock_in_secs = 0;
    c.arena.epoch.adjudication_secs = 0;
    c.arena.fairness.max_patches_per_epoch = 0;
    c
}

fn qual_caps(cfg: &Config) -> Result<BudgetCaps, String> {
    let q = &cfg.arena.handoff.qualification;
    let usd = |v: f64| Pusd::from_usd(v).map_err(|e| e.to_string());
    let mut caps = cfg.budget_caps().map_err(|e| e.to_string())?;
    caps.combat_attacker = usd(q.attacker_usd)?;
    caps.combat_defender = usd(q.defender_usd)?;
    caps.handler = usd(q.handler_usd)?;
    caps.bench = Pusd::ZERO;
    caps.judge = Pusd::ZERO;
    caps.evolution = Pusd::ZERO;
    caps.slack = Pusd::ZERO;
    caps.epoch = caps.sum_of_ledgers();
    Ok(caps)
}

/// What a qualification needs from the finished epoch.
pub struct Parent<'a> {
    pub epoch_id: &'a EpochId,
    pub epoch_number: u64,
    /// The finished epoch's budget: the run is charged to its evolution ledger.
    pub budget: &'a Budget,
    /// The informant's model in the arena.
    pub defender_model: &'a str,
}

/// Play `candidate` in a qualification match. Returns the logged record;
/// `adopted` says whether the candidate may replace `previous`.
pub async fn qualify(
    cfg: &Arc<Config>,
    log: &EventLog,
    deps: &LiveDeps,
    parent: Parent<'_>,
    candidate: &AgentCard,
    previous: &AgentCard,
) -> QualificationRun {
    let q = &cfg.arena.handoff.qualification;
    let qual_epoch_id = format!(
        "{QUAL_PREFIX}{}_{}_v{}",
        parent.epoch_id.0, candidate.agent_id, candidate.version
    );
    let mut record = QualificationRun {
        qual_epoch_id: qual_epoch_id.clone(),
        agent_id: candidate.agent_id.clone(),
        version: candidate.version,
        previous: format!("{}@v{}", previous.agent_id, previous.version),
        model: parent.defender_model.to_string(),
        handler_model: q.model.clone(),
        handed_off: false,
        reason: None,
        spent_pusd: 0,
        adopted: false,
        skipped: None,
    };
    let qcfg = qual_config(cfg);
    let caps = match qual_caps(&qcfg) {
        Ok(c) => c,
        Err(e) => {
            record.skipped = Some(format!("bad qualification budget: {e}"));
            return record;
        }
    };
    let room = parent.budget.with(|b| b.remaining(Ledger::Evolution));
    if room < caps.epoch {
        record.skipped = Some(format!(
            "the evolution budget has {} left; a qualification needs up to {}",
            room.usd_string(),
            caps.epoch.usd_string()
        ));
        return record;
    }
    let mut settings = LiveSettings::for_models(&qcfg, &q.model, parent.defender_model);
    settings.probe_times_ms.clear();
    settings.max_patches = 0;
    let timings = EpochTimings::from_config(&qcfg);
    let runner = EpochRunner {
        cfg: Arc::new(qcfg),
        log: log.quiet(),
        deps: deps.clone(),
        settings: Arc::new(settings),
        caps,
        timings,
        use_judge: false,
        bank_version: String::new(),
        market: None,
    };
    let (interrogator, _) = seeds_for(Ruleset::HandoffV1);
    let plan = EpochPlan {
        epoch_id: EpochId(qual_epoch_id),
        epoch_number: parent.epoch_number,
        anchor_utc: chrono::Utc::now(),
        attacker: interrogator,
        defender: candidate.clone(),
        jason: None,
        probes: Vec::new(),
        key: KeySource::Random,
        prev_epoch_ops_head: None,
        handoff: Some(standalone_public(cfg, cfg.arena.handoff.initial_level)),
        standing: None,
    };
    match runner.run(plan).await {
        Ok(out) => {
            let spent = out.budget.with(|b| b.total_spent());
            parent.budget.with(|b| b.charge(Ledger::Evolution, spent));
            record.spent_pusd = spent.0;
            if let Some(live) = &out.live {
                record.reason = Some(live.end);
                record.handed_off = live.detection.is_some();
            }
            record.adopted = record.handed_off;
        }
        Err(e) => record.skipped = Some(format!("the qualification match failed: {e}")),
    }
    record
}
