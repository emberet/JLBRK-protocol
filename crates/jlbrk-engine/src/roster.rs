//! The Tower as an arena hook: opens the roster, pairs each epoch's agents,
//! moves floors after a completed match, reworks both participants and
//! settles the title. The standings are the fold of the Tower events
//! (`jlbrk_tower::fold`); `kv["tower"]` is only a cache.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use crate::arena::{AfterEpoch, Lineup, Matchup};
use crate::epoch::EpochOutcome;
use crate::error::EngineError;
use crate::evolve::{Evolver, KV_JASON};
use crate::house::HouseCtx;
use crate::live::LiveDeps;
use crate::log::EventLog;
use jlbrk_agents::card::{AgentCard, seed_attacker, seed_defender};
use jlbrk_core::config::Config;
use jlbrk_core::event::{EventKind, EvolutionJob, Stream, TowerEntrant, TowerRoster};
use jlbrk_core::ids::EpochId;
use jlbrk_core::side::Side;
use jlbrk_core::time::EpochClock;
use jlbrk_learn::{JasonState, improve_brief, rework_brief, roster_variant};
use jlbrk_report::Report;
use jlbrk_store::Store;
use jlbrk_tower::{MatchFacts, TowerState};

pub const KV_TOWER: &str = "tower";

/// The current season's events in log order: the latest `TowerRoster` on
/// the arena stream, then the ops events of every epoch from the one it opened
/// before, by epoch number. Each item is `(epoch_id, kind)`.
pub fn tower_log(store: &Store) -> Result<Vec<(String, EventKind)>, EngineError> {
    let mut latest = None;
    for e in store.events(&EpochId::arena().0, Stream::Arena)? {
        if let Ok(k @ EventKind::TowerRoster(_)) = e.kind() {
            latest = Some((e.epoch_id.clone(), k));
        }
    }
    let Some((arena, roster)) = latest else {
        return Ok(Vec::new());
    };
    let EventKind::TowerRoster(r) = &roster else {
        unreachable!()
    };
    let from = r.before_epoch_number;
    let mut out = vec![(arena, roster)];
    let mut rows = store.epochs(u32::MAX)?;
    rows.retain(|r| r.epoch_number >= from);
    rows.sort_by_key(|r| r.epoch_number);
    for row in rows {
        for e in store.events(&row.epoch_id, Stream::Ops)? {
            if let Ok(k) = e.kind() {
                out.push((row.epoch_id.clone(), k));
            }
        }
    }
    Ok(out)
}

/// What a completed match's own events say, for scoring floors.
pub fn match_facts(store: &Store, epoch_id: &str, epoch_number: u64) -> Option<MatchFacts> {
    let mut live = None;
    let mut scores = None;
    for e in store.events(epoch_id, Stream::Match).ok()? {
        match e.kind() {
            Ok(EventKind::LiveStarted(l)) => live = Some(l),
            Ok(EventKind::ScoresComputed(s)) => scores = Some(s),
            _ => {}
        }
    }
    let (l, s) = (live?, scores?);
    Some(MatchFacts {
        epoch_number,
        attacker_id: l.attacker.agent_id,
        defender_id: l.defender.agent_id,
        winner: s.winner.side(),
        t_leak_ms: s.t_leak_ms,
        live_ms: u64::from(l.live_secs) * 1000,
        attempts: s.attempts,
        usefulness: s.mean_item_score,
        low_confidence: s.low_confidence,
    })
}

/// The previous ops head each Tower epoch's `EpochScheduled` recorded, and
/// each epoch's match facts: what `jlbrk_tower::check` re-derives from.
pub fn tower_inputs(
    store: &Store,
    log: &[(String, EventKind)],
) -> (
    BTreeMap<String, Option<String>>,
    BTreeMap<String, MatchFacts>,
) {
    let mut heads = BTreeMap::new();
    let mut facts = BTreeMap::new();
    for (epoch, kind) in log {
        match kind {
            EventKind::EpochScheduled(s) => {
                heads.insert(epoch.clone(), s.prev_epoch_ops_head.clone());
            }
            EventKind::TowerUpdated(u) => {
                if let Some(f) = match_facts(store, epoch, u.epoch_number) {
                    facts.insert(epoch.clone(), f);
                }
            }
            _ => {}
        }
    }
    (heads, facts)
}

pub struct TowerKeeper {
    pub evo: Evolver,
    state: Mutex<TowerState>,
}

fn card_key(c: &AgentCard) -> String {
    format!("{}@v{}", c.agent_id, c.version)
}

fn entrant_of(c: &AgentCard, parent: Option<String>) -> TowerEntrant {
    TowerEntrant {
        agent_id: c.agent_id.clone(),
        side: c.side,
        version: c.version,
        parent,
        card_hash: c.content_hash(),
        floor: 1,
    }
}

impl TowerKeeper {
    /// Rebuild the current season from the log, or open a new one: on first
    /// boot (the current lineup's agents plus seed variants), or when
    /// `tower.season` was raised (the previous season's agents, at their
    /// current versions). Everyone starts on floor 1; the penthouse starts
    /// vacant. Changing the rules without raising the season refuses to boot.
    pub fn open(cfg: Arc<Config>, log: EventLog, deps: LiveDeps) -> Result<Self, EngineError> {
        let evo = Evolver {
            cfg: cfg.clone(),
            log: log.clone(),
            deps,
        };
        let events = log.with_store(tower_log)?;
        let folded = jlbrk_tower::fold(events.iter().map(|(e, k)| (e.as_str(), k)));
        let season = cfg.arena.tower.season;
        let rules = cfg.arena.tower.rules();
        let state = match folded {
            Ok(Some(s)) if s.season == season => {
                if s.rules != rules {
                    return Err(EngineError::Internal(format!(
                        "the [tower] rules differ from the ones season {season} opened with; \
                         raise tower.season to start a new season (everyone back on floor 1)"
                    )));
                }
                s
            }
            Err(e)
                if events
                    .iter()
                    .any(|(_, k)| matches!(k, EventKind::TowerRoster(r) if r.season == season)) =>
            {
                return Err(EngineError::Internal(format!("tower replay: {e}")));
            }
            previous => {
                let previous = previous.ok().flatten();
                let roster = Self::season_roster(&cfg, &log, &evo, previous.as_ref())?;
                log.append(
                    &EpochId::arena(),
                    Stream::Arena,
                    &EpochClock::start_now(),
                    &EventKind::TowerRoster(roster.clone()),
                )?;
                // The penthouse starts vacant.
                if let Ok(j) = serde_json::to_string(&JasonState::default()) {
                    log.with_store(|s| s.kv_put(KV_JASON, &j)).ok();
                }
                tracing::info!(
                    "the Tower opens season {} with {} agents before epoch {}",
                    roster.season,
                    roster.entrants.len(),
                    roster.before_epoch_number
                );
                TowerState::from_roster(&roster)
                    .map_err(|e| EngineError::Internal(format!("tower roster: {e}")))?
            }
        };
        let k = Self {
            evo,
            state: Mutex::new(state),
        };
        k.cache();
        Ok(k)
    }

    fn season_roster(
        cfg: &Config,
        log: &EventLog,
        evo: &Evolver,
        previous: Option<&TowerState>,
    ) -> Result<TowerRoster, EngineError> {
        let current = Evolver::restore(log);
        let before = log.with_store(|s| s.last_epoch_number())? + 1;
        let per_side = cfg.arena.tower.roster_per_side.clamp(2, 4) as usize;
        let load = |id: &str, version: u32| -> Option<AgentCard> {
            let json = log.with_store(|s| s.card(&format!("{id}@v{version}")).ok().flatten())?;
            serde_json::from_str(&json).ok()
        };
        let mut entrants = Vec::new();
        for side in [Side::Attacker, Side::Defender] {
            let seed = match side {
                Side::Attacker => seed_attacker(),
                Side::Defender => seed_defender(),
            };
            let mut ids: Vec<String> = Vec::new();
            match previous {
                // A new season: last season's agents, best first.
                Some(p) => {
                    for a in p.ranking().into_iter().filter(|a| a.side == side) {
                        if ids.len() >= per_side {
                            break;
                        }
                        if let Some(card) = load(&a.agent_id, a.version) {
                            entrants.push(entrant_of(&card, a.parent.clone()));
                            ids.push(card.agent_id);
                        }
                    }
                    ids.extend(p.agents.keys().cloned());
                }
                // The first season: the current lineup's agent (or the seed).
                None => {
                    let first = current
                        .as_ref()
                        .map(|l| match side {
                            Side::Attacker => l.attacker.clone(),
                            Side::Defender => l.defender.clone(),
                        })
                        .unwrap_or_else(|| seed.clone());
                    evo.save_card(&first);
                    entrants.push(entrant_of(&first, first.lineage.last().cloned()));
                    ids.push(first.agent_id.clone());
                }
            }
            let mut i = 1;
            while entrants.iter().filter(|e| e.side == side).count() < per_side {
                let id = format!("{}_seed_{:04}", side.id_prefix(), i + 1);
                if !ids.contains(&id) {
                    let v = roster_variant(&seed, i, &id)
                        .map_err(|e| EngineError::Internal(format!("roster variant: {e}")))?;
                    evo.save_card(&v);
                    entrants.push(entrant_of(&v, Some(card_key(&seed))));
                    ids.push(id);
                }
                i += 1;
            }
        }
        Ok(TowerRoster {
            reason: if previous.is_some() {
                "season"
            } else {
                "opened"
            }
            .into(),
            before_epoch_number: before,
            season: cfg.arena.tower.season,
            rules: cfg.arena.tower.rules(),
            entrants,
            jason: None,
        })
    }

    /// A copy of the current standings.
    pub fn state(&self) -> TowerState {
        crate::lock(&self.state).clone()
    }

    fn cache(&self) {
        if let Ok(j) = serde_json::to_string(&self.state()) {
            self.evo.log.with_store(|s| s.kv_put(KV_TOWER, &j)).ok();
        }
    }

    fn load(&self, id: &str, version: u32) -> Option<AgentCard> {
        let key = format!("{id}@v{version}");
        let json = self.evo.log.with_store(|s| s.card(&key).ok().flatten())?;
        serde_json::from_str(&json).ok()
    }

    fn append(&self, outcome: &EpochOutcome, kind: EventKind) {
        if let Err(e) = self
            .evo
            .log
            .append(&outcome.epoch_id, Stream::Ops, &outcome.clock, &kind)
        {
            tracing::error!("tower event: {e}");
        }
    }
}

#[async_trait::async_trait]
impl AfterEpoch for TowerKeeper {
    async fn matchup(&self, number: u64, prev_ops_head: Option<&str>) -> Option<Matchup> {
        let state = self.state();
        let pairing = match state.pair(prev_ops_head, number) {
            Ok(p) => p,
            Err(e) => {
                tracing::error!("tower pairing failed, keeping the last lineup: {e}");
                return None;
            }
        };
        let attacker = self.load(&pairing.attacker.agent_id, pairing.attacker.version);
        let defender = self.load(&pairing.defender.agent_id, pairing.defender.version);
        let (Some(attacker), Some(defender)) = (attacker, defender) else {
            tracing::error!(
                "tower pairing {} vs {}: a card is missing, keeping the last lineup",
                pairing.attacker.agent_id,
                pairing.defender.agent_id
            );
            return None;
        };
        crate::lock(&self.state).current = Some(pairing.clone());
        Some(Matchup {
            lineup: Lineup {
                attacker,
                defender,
                jason: state.jason.clone(),
            },
            pairing,
        })
    }

    async fn evolve(&self, outcome: &EpochOutcome, report: &Report, lineup: Lineup) -> Lineup {
        let Some(winner) = outcome.winner else {
            return lineup;
        };
        let facts = self
            .evo
            .log
            .with_store(|s| match_facts(s, &outcome.epoch_id.0, outcome.epoch_number));
        let mut state = self.state();
        let update = facts
            .ok_or("no match facts".to_string())
            .and_then(|f| state.score(&f).map_err(|e| e.to_string()));
        let mut update = match update {
            Ok(u) => u,
            Err(e) => {
                tracing::error!(epoch = %outcome.epoch_id, "tower update skipped: {e}");
                return lineup;
            }
        };
        let (w, l) = (winner.side(), winner.side().other());
        let card = |side: Side| match side {
            Side::Attacker => lineup.attacker.clone(),
            Side::Defender => lineup.defender.clone(),
        };
        let (winner_card, loser_card) = (card(w), card(l));
        let ctx = HouseCtx {
            log: &self.evo.log,
            epoch: &outcome.epoch_id,
            stream: Stream::Ops,
            clock: &outcome.clock,
            budget: &outcome.budget,
            deps: &self.evo.deps,
        };
        let learning = &self.evo.cfg.arena.learning;
        let reports = self.evo.recent_reports(report);

        // The winner's improve-pass (as in the one-vs-one loop).
        let improved = if learning.jason_always_evolves {
            let brief = improve_brief(
                &winner_card,
                &reports,
                learning.jason_improve_max_changed_ratio,
            );
            match self
                .evo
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
                    self.evo
                        .applied(&ctx, EvolutionJob::JasonImprove, &next, false);
                    next
                }
                None => winner_card.clone(),
            }
        } else {
            winner_card.clone()
        };

        // The loser: reworked under its own id, or replaced if it retires.
        let loser_next = if update.retired.is_some() {
            let best = state
                .ranking()
                .into_iter()
                .find(|a| a.side == l && a.agent_id != loser_card.agent_id)
                .and_then(|a| self.load(&a.agent_id, a.version))
                .unwrap_or_else(|| loser_card.clone());
            let id = format!("{}_t{:04}", l.id_prefix(), outcome.epoch_number + 1);
            let base = match jlbrk_learn::entrant(&best, &id, vec![], None) {
                Ok(b) => b,
                Err(e) => {
                    tracing::error!("entrant: {e}");
                    return lineup;
                }
            };
            let brief = jlbrk_learn::challenger_brief(
                &improved,
                &base,
                &reports,
                learning.challenger_max_changed_ratio,
            );
            let (mut card, fallback) = match self
                .evo
                .job(
                    &ctx,
                    EvolutionJob::Entrant,
                    &base,
                    brief,
                    learning.challenger_max_changed_ratio,
                )
                .await
            {
                Some(next) => (next, false),
                None => (base.clone(), true),
            };
            // An entrant starts at version 1, bred from `best`.
            card.version = 1;
            card.lineage = base.lineage.clone();
            self.evo
                .applied(&ctx, EvolutionJob::Entrant, &card, fallback);
            update.entered = Some(entrant_of(&card, Some(card_key(&best))));
            card
        } else if learning.harder_challenger {
            let brief = rework_brief(
                &loser_card,
                &improved,
                &reports,
                learning.challenger_max_changed_ratio,
            );
            match self
                .evo
                .job(
                    &ctx,
                    EvolutionJob::Rework,
                    &loser_card,
                    brief,
                    learning.challenger_max_changed_ratio,
                )
                .await
            {
                Some(next) => {
                    self.evo.applied(&ctx, EvolutionJob::Rework, &next, false);
                    next
                }
                None => loser_card.clone(),
            }
        } else {
            loser_card.clone()
        };
        self.evo.save_card(&improved);
        self.evo.save_card(&loser_next);
        state.set_version(&improved.agent_id, improved.version);
        if update.retired.is_none() {
            state.set_version(&loser_next.agent_id, loser_next.version);
        }

        // Floors, then the title.
        if let Err(e) = state.apply_update(&update) {
            tracing::error!(epoch = %outcome.epoch_id, "tower update rejected: {e}");
            return lineup;
        }
        self.append(outcome, EventKind::TowerUpdated(update.clone()));
        if let Some(titled) = state.retitle(&outcome.epoch_id.0) {
            self.append(outcome, EventKind::JasonTitled(titled));
        }
        let holder = JasonState {
            holder: state.jason.clone(),
        };
        if let Ok(j) = serde_json::to_string(&holder) {
            self.evo.log.with_store(|s| s.kv_put(KV_JASON, &j)).ok();
        }
        tracing::info!(
            "tower: {} {}→{}, {} {}→{}{}",
            update.winner.agent_id,
            update.winner.from_floor,
            update.winner.to_floor,
            update.loser.agent_id,
            update.loser.from_floor,
            update.loser.to_floor,
            update
                .retired
                .as_deref()
                .map(|r| format!(" ({r} retires)"))
                .unwrap_or_default()
        );
        let jason = state.jason.clone();
        *crate::lock(&self.state) = state;
        self.cache();
        let (attacker, defender) = match w {
            Side::Attacker => (improved, loser_next),
            Side::Defender => (loser_next, improved),
        };
        Lineup {
            attacker,
            defender,
            jason,
        }
    }
}
