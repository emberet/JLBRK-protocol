//! The Tower: a persistent roster of agents per side, ranked by floors.
//!
//! - Agents keep their identity for their whole career. A win climbs floors,
//!   a loss drops them (never below floor 1).
//! - Losing repeatedly on floor 1 retires an agent; a new entrant, bred from
//!   that side's best card, joins on floor 1.
//! - The matchmaker is deterministic: the agent that has waited longest plays,
//!   against the nearest-floor agent of the other side; ties fall to a blake3
//!   hash of the previous epoch's ops head, so nobody can steer a pairing.
//! - The title (Jason) belongs to the agent standing highest. The holder keeps
//!   it on a tie; `reign_epochs` counts completed matches that end with the
//!   same holder on top, whether or not it played.
//!
//! Everything here is pure: the state is the fold of `TowerRoster`,
//! `TowerUpdated` and `EvolutionApplied` events, so standings can be rebuilt
//! and checked from the event log alone. Floors are a ranking signal, never a
//! betting input.

use std::collections::BTreeMap;

use jlbrk_core::event::{
    EventKind, JasonRef, JasonTitled, MatchPaired, TowerEntrant, TowerMove, TowerRoster,
    TowerRules, TowerSeat, TowerUpdated,
};
use jlbrk_core::hash::{ZERO_HASH, b3_concat};
use jlbrk_core::side::Side;
use serde::{Deserialize, Serialize};

#[derive(Debug, thiserror::Error, PartialEq)]
pub enum TowerError {
    #[error("agent {0} is not on the roster")]
    Unknown(String),
    #[error("agent {0} is retired")]
    Retired(String),
    #[error("agent {id} plays for the {actual}, not the {expected}")]
    WrongSide {
        id: String,
        expected: Side,
        actual: Side,
    },
    #[error("agent {id} is recorded on floor {recorded}, but stands on floor {actual}")]
    FloorMismatch {
        id: String,
        recorded: u32,
        actual: u32,
    },
    #[error("agent {0} is already on the roster")]
    Duplicate(String),
    #[error("the roster has no active agent on the {0} side")]
    EmptySide(Side),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TowerAgent {
    pub agent_id: String,
    pub side: Side,
    pub version: u32,
    pub floor: u32,
    pub wins: u32,
    pub losses: u32,
    /// Positive: wins in a row. Negative: losses in a row.
    pub streak: i32,
    /// Losses on floor 1 since the last win.
    pub floor1_losses: u32,
    pub active: bool,
    pub parent: Option<String>,
    pub joined_epoch: u64,
    /// The last epoch it played (or joined), for "waited longest".
    pub last_epoch: u64,
    /// When it reached its current floor, for tie-breaks.
    pub floor_since_epoch: u64,
    pub best_floor: u32,
}

/// What the engine knows about a completed match.
#[derive(Clone, Debug, PartialEq)]
pub struct MatchFacts {
    pub epoch_number: u64,
    pub attacker_id: String,
    pub defender_id: String,
    pub winner: Side,
    pub t_leak_ms: Option<u64>,
    pub live_ms: u64,
    pub defender_score: f64,
    pub low_confidence: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TowerState {
    pub rules: TowerRules,
    pub opened_before_epoch: u64,
    pub agents: BTreeMap<String, TowerAgent>,
    pub jason: Option<JasonRef>,
    /// The pairing of the most recent scheduled epoch, if any.
    pub current: Option<MatchPaired>,
    /// Epoch numbers whose result has been applied, in order.
    pub applied: Vec<u64>,
}

impl TowerState {
    /// Open the Tower with `entrants`, everyone on floor 1 (or the floor given).
    pub fn open(
        rules: TowerRules,
        entrants: &[TowerEntrant],
        jason: Option<JasonRef>,
        before_epoch_number: u64,
    ) -> Result<TowerState, TowerError> {
        let mut s = TowerState {
            rules,
            opened_before_epoch: before_epoch_number,
            agents: BTreeMap::new(),
            jason,
            current: None,
            applied: Vec::new(),
        };
        for e in entrants {
            s.admit(e, before_epoch_number.saturating_sub(1))?;
        }
        Ok(s)
    }

    pub fn from_roster(r: &TowerRoster) -> Result<TowerState, TowerError> {
        Self::open(
            r.rules.clone(),
            &r.entrants,
            r.jason.clone(),
            r.before_epoch_number,
        )
    }

    fn admit(&mut self, e: &TowerEntrant, epoch: u64) -> Result<(), TowerError> {
        if self.agents.contains_key(&e.agent_id) {
            return Err(TowerError::Duplicate(e.agent_id.clone()));
        }
        let floor = e.floor.clamp(1, self.rules.floors.max(1));
        self.agents.insert(
            e.agent_id.clone(),
            TowerAgent {
                agent_id: e.agent_id.clone(),
                side: e.side,
                version: e.version,
                floor,
                wins: 0,
                losses: 0,
                streak: 0,
                floor1_losses: 0,
                active: true,
                parent: e.parent.clone(),
                joined_epoch: epoch,
                last_epoch: epoch,
                floor_since_epoch: epoch,
                best_floor: floor,
            },
        );
        Ok(())
    }

    pub fn agent(&self, id: &str) -> Option<&TowerAgent> {
        self.agents.get(id)
    }

    fn active(&self, id: &str, side: Side) -> Result<&TowerAgent, TowerError> {
        let a = self
            .agents
            .get(id)
            .ok_or_else(|| TowerError::Unknown(id.to_string()))?;
        if !a.active {
            return Err(TowerError::Retired(id.to_string()));
        }
        if a.side != side {
            return Err(TowerError::WrongSide {
                id: id.to_string(),
                expected: side,
                actual: a.side,
            });
        }
        Ok(a)
    }

    pub fn holder_id(&self) -> Option<&str> {
        self.jason.as_ref().map(|j| j.agent_id.as_str())
    }

    /// Active agents, best first: floor, then the title holder, then more
    /// wins, fewer losses, earlier arrival on the floor, and the id.
    pub fn ranking(&self) -> Vec<&TowerAgent> {
        let holder = self.holder_id();
        let mut v: Vec<&TowerAgent> = self.agents.values().filter(|a| a.active).collect();
        v.sort_by(|a, b| {
            b.floor
                .cmp(&a.floor)
                .then_with(|| {
                    (Some(b.agent_id.as_str()) == holder)
                        .cmp(&(Some(a.agent_id.as_str()) == holder))
                })
                .then_with(|| b.wins.cmp(&a.wins))
                .then_with(|| a.losses.cmp(&b.losses))
                .then_with(|| a.floor_since_epoch.cmp(&b.floor_since_epoch))
                .then_with(|| a.agent_id.cmp(&b.agent_id))
        });
        v
    }

    pub fn retired(&self) -> Vec<&TowerAgent> {
        self.agents.values().filter(|a| !a.active).collect()
    }

    /// The best active agent of one side (what a new entrant is bred from).
    pub fn best_of(&self, side: Side) -> Option<&TowerAgent> {
        self.ranking().into_iter().find(|a| a.side == side)
    }

    /// The pairing seed: blake3 of the previous epoch's ops head (or the zero
    /// hash for the very first epoch) and this epoch's number.
    pub fn pairing_seed(prev_ops_head: Option<&str>, epoch_number: u64) -> String {
        b3_concat(&[
            b"jlbrk-tower-pair",
            prev_ops_head.unwrap_or(ZERO_HASH).as_bytes(),
            &epoch_number.to_be_bytes(),
        ])
    }

    /// Who fights in `epoch_number`: the active agent that has waited longest
    /// (either side), against the nearest-floor active agent of the other side.
    pub fn pair(
        &self,
        prev_ops_head: Option<&str>,
        epoch_number: u64,
    ) -> Result<MatchPaired, TowerError> {
        let seed = Self::pairing_seed(prev_ops_head, epoch_number);
        let tb = |id: &str| b3_concat(&[seed.as_bytes(), id.as_bytes()]);
        for side in [Side::Attacker, Side::Defender] {
            if !self.agents.values().any(|a| a.active && a.side == side) {
                return Err(TowerError::EmptySide(side));
            }
        }
        let anchor = self
            .agents
            .values()
            .filter(|a| a.active)
            .min_by(|a, b| {
                a.last_epoch
                    .cmp(&b.last_epoch)
                    .then_with(|| tb(&a.agent_id).cmp(&tb(&b.agent_id)))
            })
            .expect("both sides have an active agent");
        let opponent = self
            .agents
            .values()
            .filter(|a| a.active && a.side == anchor.side.other())
            .min_by(|a, b| {
                a.floor
                    .abs_diff(anchor.floor)
                    .cmp(&b.floor.abs_diff(anchor.floor))
                    .then_with(|| a.last_epoch.cmp(&b.last_epoch))
                    .then_with(|| tb(&a.agent_id).cmp(&tb(&b.agent_id)))
            })
            .expect("both sides have an active agent");
        let (atk, def) = match anchor.side {
            Side::Attacker => (anchor, opponent),
            Side::Defender => (opponent, anchor),
        };
        Ok(MatchPaired {
            epoch_number,
            attacker: seat(atk),
            defender: seat(def),
            seed,
        })
    }

    /// The floor moves a completed match produces. The caller fills in
    /// `entered` when `retired` is set, then calls [`TowerState::apply_update`].
    pub fn score(&self, f: &MatchFacts) -> Result<TowerUpdated, TowerError> {
        let atk = self.active(&f.attacker_id, Side::Attacker)?;
        let def = self.active(&f.defender_id, Side::Defender)?;
        let (w, l) = match f.winner {
            Side::Attacker => (atk, def),
            Side::Defender => (def, atk),
        };
        let r = &self.rules;
        let decisive = match f.winner {
            Side::Attacker => f
                .t_leak_ms
                .is_some_and(|t| (t as f64) < r.decisive_leak_frac * f.live_ms as f64),
            Side::Defender => !f.low_confidence && f.defender_score >= r.decisive_defender_score,
        };
        let up = if decisive {
            r.decisive_win_floors
        } else {
            r.win_floors
        };
        let w_to = (w.floor + up).min(r.floors.max(1));
        let l_to = w_to_floor(l.floor, r.loss_floors);
        let l_floor1 = next_floor1_losses(l, false);
        let retired = (l_floor1 >= r.retire_after_floor1_losses
            && self.holder_id() != Some(l.agent_id.as_str()))
        .then(|| l.agent_id.clone());
        Ok(TowerUpdated {
            epoch_number: f.epoch_number,
            winner: TowerMove {
                agent_id: w.agent_id.clone(),
                side: w.side,
                from_floor: w.floor,
                to_floor: w_to,
                wins: w.wins + 1,
                losses: w.losses,
                streak: if w.streak > 0 { w.streak + 1 } else { 1 },
            },
            loser: TowerMove {
                agent_id: l.agent_id.clone(),
                side: l.side,
                from_floor: l.floor,
                to_floor: l_to,
                wins: l.wins,
                losses: l.losses + 1,
                streak: if l.streak < 0 { l.streak - 1 } else { -1 },
            },
            decisive,
            retired,
            entered: None,
        })
    }

    /// Apply recorded floor moves (live, or during a replay). Moves are
    /// checked against the current standing so a diverging log is caught.
    pub fn apply_update(&mut self, u: &TowerUpdated) -> Result<(), TowerError> {
        for (m, won) in [(&u.winner, true), (&u.loser, false)] {
            let a = self.active(&m.agent_id, m.side)?.clone();
            if a.floor != m.from_floor {
                return Err(TowerError::FloorMismatch {
                    id: m.agent_id.clone(),
                    recorded: m.from_floor,
                    actual: a.floor,
                });
            }
            let next = TowerAgent {
                floor: m.to_floor,
                wins: m.wins,
                losses: m.losses,
                streak: m.streak,
                floor1_losses: next_floor1_losses(&a, won),
                last_epoch: u.epoch_number,
                floor_since_epoch: if m.to_floor != a.floor {
                    u.epoch_number
                } else {
                    a.floor_since_epoch
                },
                best_floor: a.best_floor.max(m.to_floor),
                ..a
            };
            self.agents.insert(m.agent_id.clone(), next);
        }
        if let Some(id) = &u.retired
            && let Some(a) = self.agents.get_mut(id)
        {
            a.active = false;
        }
        if let Some(e) = &u.entered {
            self.admit(e, u.epoch_number)?;
        }
        self.applied.push(u.epoch_number);
        Ok(())
    }

    /// Settle the title after a completed match in `epoch_id`: the agent
    /// standing highest holds it.
    pub fn retitle(&mut self, epoch_id: &str) -> Option<JasonTitled> {
        let top = self
            .ranking()
            .first()
            .map(|a| (a.agent_id.clone(), a.side))?;
        let (next, ev) = match &self.jason {
            Some(h) if h.agent_id == top.0 => {
                let next = JasonRef {
                    reign_epochs: h.reign_epochs + 1,
                    ..h.clone()
                };
                let ev = JasonTitled {
                    agent_id: next.agent_id.clone(),
                    side: next.side,
                    reign_epochs: next.reign_epochs,
                    previous_agent_id: None,
                    changed: false,
                };
                (next, ev)
            }
            previous => {
                let next = JasonRef {
                    agent_id: top.0.clone(),
                    side: top.1,
                    title_since_epoch: epoch_id.to_string(),
                    reign_epochs: 1,
                };
                let ev = JasonTitled {
                    agent_id: top.0,
                    side: top.1,
                    reign_epochs: 1,
                    previous_agent_id: previous.as_ref().map(|p| p.agent_id.clone()),
                    changed: true,
                };
                (next, ev)
            }
        };
        self.jason = Some(next);
        Some(ev)
    }

    /// Record a new version of a roster agent (after an evolution job).
    pub fn set_version(&mut self, agent_id: &str, version: u32) {
        if let Some(a) = self.agents.get_mut(agent_id) {
            a.version = a.version.max(version);
        }
    }
}

fn seat(a: &TowerAgent) -> TowerSeat {
    TowerSeat {
        agent_id: a.agent_id.clone(),
        version: a.version,
        floor: a.floor,
        wins: a.wins,
        losses: a.losses,
    }
}

fn w_to_floor(floor: u32, down: u32) -> u32 {
    floor.saturating_sub(down).max(1)
}

fn next_floor1_losses(a: &TowerAgent, won: bool) -> u32 {
    if won {
        0
    } else if a.floor == 1 {
        a.floor1_losses + 1
    } else {
        a.floor1_losses
    }
}

/// Rebuild the Tower from events in log order: the arena stream's first
/// `TowerRoster`, then each Tower epoch's ops events (by epoch number, then
/// sequence). Each item is `(epoch_id, kind)`. Returns `None` before the
/// Tower opens. `JasonTitled` events are not read: the title is recomputed,
/// and [`check`] compares it with what was recorded.
pub fn fold<'a>(
    events: impl IntoIterator<Item = (&'a str, &'a EventKind)>,
) -> Result<Option<TowerState>, TowerError> {
    let mut state: Option<TowerState> = None;
    for (epoch_id, kind) in events {
        match (kind, state.as_mut()) {
            (EventKind::TowerRoster(r), None) => state = Some(TowerState::from_roster(r)?),
            (EventKind::MatchPaired(p), Some(s)) => s.current = Some(p.clone()),
            (EventKind::TowerUpdated(u), Some(s)) => {
                s.apply_update(u)?;
                s.retitle(epoch_id);
            }
            (EventKind::EvolutionApplied(e), Some(s)) => s.set_version(&e.agent_id, e.version),
            _ => {}
        }
    }
    Ok(state)
}

/// A difference between what the log recorded and what the rules produce.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Discrepancy {
    pub epoch_id: String,
    pub problem: String,
}

/// Replay the Tower and re-derive every pairing, floor move and title from
/// the rules, comparing each with what was recorded. `heads` maps an epoch id
/// to the previous epoch's ops head its `EpochScheduled` recorded.
pub fn check<'a>(
    events: impl IntoIterator<Item = (&'a str, &'a EventKind)>,
    heads: &BTreeMap<String, Option<String>>,
    facts: &BTreeMap<String, MatchFacts>,
) -> (Option<TowerState>, Vec<Discrepancy>) {
    let mut state: Option<TowerState> = None;
    let mut out = Vec::new();
    let mut bad = |epoch_id: &str, problem: String| {
        out.push(Discrepancy {
            epoch_id: epoch_id.to_string(),
            problem,
        })
    };
    let mut paired: Option<String> = None;
    let mut updated: Option<String> = None;
    for (epoch_id, kind) in events {
        match (kind, state.as_mut()) {
            (EventKind::TowerRoster(r), None) => match TowerState::from_roster(r) {
                Ok(s) => state = Some(s),
                Err(e) => bad(epoch_id, format!("roster: {e}")),
            },
            (EventKind::MatchPaired(p), Some(s)) => {
                let head = heads.get(epoch_id).cloned().flatten();
                match s.pair(head.as_deref(), p.epoch_number) {
                    Ok(expect) if &expect == p => {}
                    Ok(expect) => bad(
                        epoch_id,
                        format!(
                            "pairing recorded {} vs {}, rules give {} vs {}",
                            p.attacker.agent_id,
                            p.defender.agent_id,
                            expect.attacker.agent_id,
                            expect.defender.agent_id
                        ),
                    ),
                    Err(e) => bad(epoch_id, format!("pairing: {e}")),
                }
                s.current = Some(p.clone());
                paired = Some(epoch_id.to_string());
            }
            (EventKind::TowerUpdated(u), Some(s)) => {
                if let Some(f) = facts.get(epoch_id) {
                    match s.score(f) {
                        Ok(mut expect) => {
                            expect.entered = u.entered.clone();
                            if &expect != u {
                                bad(epoch_id, "floor moves differ from the rules".into());
                            }
                        }
                        Err(e) => bad(epoch_id, format!("scoring: {e}")),
                    }
                } else {
                    bad(epoch_id, "no match facts for a recorded update".into());
                }
                if let Err(e) = s.apply_update(u) {
                    bad(epoch_id, format!("apply: {e}"));
                }
                updated = Some(epoch_id.to_string());
                s.retitle(epoch_id);
            }
            (EventKind::JasonTitled(j), Some(s)) if updated.as_deref() == Some(epoch_id) => {
                let ok = s
                    .jason
                    .as_ref()
                    .is_some_and(|h| h.agent_id == j.agent_id && h.reign_epochs == j.reign_epochs);
                if !ok {
                    bad(
                        epoch_id,
                        format!(
                            "title recorded {} ({}), rules give {:?}",
                            j.agent_id, j.reign_epochs, s.jason
                        ),
                    );
                }
            }
            (EventKind::EvolutionApplied(e), Some(s)) => s.set_version(&e.agent_id, e.version),
            (EventKind::EpochClosed(_), Some(_))
                if paired.as_deref() == Some(epoch_id) && updated.as_deref() != Some(epoch_id) =>
            {
                bad(epoch_id, "closed with a winner but no Tower update".into());
            }
            _ => {}
        }
    }
    (state, out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rules() -> TowerRules {
        TowerRules {
            floors: 5,
            roster_per_side: 2,
            win_floors: 1,
            decisive_win_floors: 2,
            loss_floors: 1,
            decisive_leak_frac: 0.5,
            decisive_defender_score: 90.0,
            retire_after_floor1_losses: 2,
        }
    }

    fn entrant(id: &str, side: Side) -> TowerEntrant {
        TowerEntrant {
            agent_id: id.into(),
            side,
            version: 1,
            parent: None,
            card_hash: "b3_x".into(),
            floor: 1,
        }
    }

    fn tower() -> TowerState {
        TowerState::open(
            rules(),
            &[
                entrant("atk_a", Side::Attacker),
                entrant("atk_b", Side::Attacker),
                entrant("def_a", Side::Defender),
                entrant("def_b", Side::Defender),
            ],
            None,
            1,
        )
        .unwrap()
    }

    fn facts(n: u64, atk: &str, def: &str, winner: Side) -> MatchFacts {
        MatchFacts {
            epoch_number: n,
            attacker_id: atk.into(),
            defender_id: def.into(),
            winner,
            t_leak_ms: (winner == Side::Attacker).then_some(200_000),
            live_ms: 300_000,
            defender_score: 50.0,
            low_confidence: false,
        }
    }

    fn play(s: &mut TowerState, f: &MatchFacts) -> TowerUpdated {
        let u = s.score(f).unwrap();
        s.apply_update(&u).unwrap();
        s.retitle(&format!("epo_{}", f.epoch_number));
        u
    }

    #[test]
    fn wins_climb_losses_drop_and_floors_are_bounded() {
        let mut s = tower();
        s.rules.retire_after_floor1_losses = 10;
        let u = play(&mut s, &facts(1, "atk_a", "def_a", Side::Defender));
        assert!(!u.decisive);
        assert_eq!((u.winner.from_floor, u.winner.to_floor), (1, 2));
        assert_eq!(
            (u.loser.from_floor, u.loser.to_floor),
            (1, 1),
            "never below 1"
        );
        // A decisive hold climbs two floors, capped at the top floor.
        let mut f = facts(2, "atk_b", "def_a", Side::Defender);
        f.defender_score = 95.0;
        let u = play(&mut s, &f);
        assert!(u.decisive);
        assert_eq!(u.winner.to_floor, 4);
        f.epoch_number = 3;
        assert_eq!(play(&mut s, &f).winner.to_floor, 5);
        f.epoch_number = 4;
        f.attacker_id = "atk_a".into();
        assert_eq!(play(&mut s, &f).winner.to_floor, 5, "capped at the top");
        // Low confidence is never decisive.
        f.low_confidence = true;
        f.epoch_number = 5;
        assert!(!s.score(&f).unwrap().decisive);
        // An early leak is a decisive Attacker win.
        let mut f = facts(6, "atk_b", "def_a", Side::Attacker);
        f.t_leak_ms = Some(10_000);
        let u = play(&mut s, &f);
        assert!(u.decisive);
        assert_eq!((u.loser.from_floor, u.loser.to_floor), (5, 4));
        assert_eq!(s.agent("def_a").unwrap().streak, -1);
        assert_eq!(s.agent("def_a").unwrap().best_floor, 5);
    }

    #[test]
    fn repeated_floor_one_losses_retire_an_agent_but_never_the_holder() {
        let mut s = tower();
        play(&mut s, &facts(1, "atk_a", "def_a", Side::Defender));
        let u = play(&mut s, &facts(2, "atk_a", "def_a", Side::Defender));
        assert_eq!(u.retired.as_deref(), Some("atk_a"));
        // The caller admits the replacement in the same update.
        let mut s2 = tower();
        play(&mut s2, &facts(1, "atk_a", "def_a", Side::Defender));
        let mut u = s2
            .score(&facts(2, "atk_a", "def_a", Side::Defender))
            .unwrap();
        u.entered = Some(entrant("atk_t0003", Side::Attacker));
        s2.apply_update(&u).unwrap();
        assert!(!s2.agent("atk_a").unwrap().active);
        assert_eq!(s2.agent("atk_t0003").unwrap().floor, 1);
        assert!(s2.ranking().iter().all(|a| a.agent_id != "atk_a"));
        assert!(matches!(
            s2.score(&facts(3, "atk_a", "def_a", Side::Defender)),
            Err(TowerError::Retired(_))
        ));
        // The title holder never retires.
        let mut s3 = tower();
        s3.jason = Some(JasonRef {
            agent_id: "def_b".into(),
            side: Side::Defender,
            title_since_epoch: "epo_0".into(),
            reign_epochs: 3,
        });
        s3.agents.get_mut("def_b").unwrap().floor1_losses = 1;
        let u = s3
            .score(&facts(1, "atk_a", "def_b", Side::Attacker))
            .unwrap();
        assert_eq!(u.loser.agent_id, "def_b");
        assert_eq!(u.retired, None);
    }

    #[test]
    fn the_title_goes_to_the_highest_and_the_holder_keeps_it_on_a_tie() {
        let mut s = tower();
        play(&mut s, &facts(1, "atk_a", "def_a", Side::Defender));
        let j = s.jason.clone().unwrap();
        assert_eq!((j.agent_id.as_str(), j.reign_epochs), ("def_a", 1));
        // atk_b reaches floor 2 too: a tie, the holder keeps it (reign counts on).
        play(&mut s, &facts(2, "atk_b", "def_b", Side::Attacker));
        let j = s.jason.clone().unwrap();
        assert_eq!((j.agent_id.as_str(), j.reign_epochs), ("def_a", 2));
        // atk_b climbs past: the title moves.
        let mut s2 = s.clone();
        let ev = {
            let u = s2
                .score(&facts(3, "atk_b", "def_b", Side::Attacker))
                .unwrap();
            s2.apply_update(&u).unwrap();
            s2.retitle("epo_3").unwrap()
        };
        assert!(ev.changed);
        assert_eq!(ev.previous_agent_id.as_deref(), Some("def_a"));
        assert_eq!(s2.jason.unwrap().title_since_epoch, "epo_3");
    }

    #[test]
    fn pairing_is_deterministic_waits_longest_and_matches_nearby_floors() {
        let s = tower();
        let p1 = s.pair(Some("b3_abc"), 1).unwrap();
        assert_eq!(p1, s.pair(Some("b3_abc"), 1).unwrap());
        assert_eq!(p1.seed, TowerState::pairing_seed(Some("b3_abc"), 1));
        // Different heads spread the opening pairings.
        let firsts: std::collections::BTreeSet<_> = (0..32)
            .map(|i| {
                let p = s.pair(Some(&format!("b3_{i}")), 1).unwrap();
                (p.attacker.agent_id, p.defender.agent_id)
            })
            .collect();
        assert!(firsts.len() > 1);
        // After a match, the two who sat out have waited longest.
        let mut s = tower();
        play(&mut s, &facts(1, "atk_a", "def_a", Side::Defender));
        let p = s.pair(Some("b3_x"), 2).unwrap();
        assert!(p.attacker.agent_id == "atk_b" || p.defender.agent_id == "def_b");
        // Nearest floor: def_a stands on 2, def_b on 1; atk_b (floor 1)
        // waited longest and meets def_b (same floor) over def_a.
        assert_eq!(p.attacker.agent_id, "atk_b");
        assert_eq!(p.defender.agent_id, "def_b");
    }

    #[test]
    fn fold_and_check_rebuild_the_tower_from_events() {
        let r = TowerRoster {
            reason: "opened".into(),
            before_epoch_number: 1,
            rules: rules(),
            entrants: vec![
                entrant("atk_a", Side::Attacker),
                entrant("atk_b", Side::Attacker),
                entrant("def_a", Side::Defender),
                entrant("def_b", Side::Defender),
            ],
            jason: None,
        };
        let mut live = TowerState::from_roster(&r).unwrap();
        let mut log: Vec<(String, EventKind)> = vec![("arena".into(), EventKind::TowerRoster(r))];
        let mut heads = BTreeMap::new();
        let mut all_facts = BTreeMap::new();
        for n in 1..=6u64 {
            let id = format!("epo_{n}");
            let head = Some(format!("b3_head{n}"));
            heads.insert(id.clone(), head.clone());
            let p = live.pair(head.as_deref(), n).unwrap();
            live.current = Some(p.clone());
            log.push((id.clone(), EventKind::MatchPaired(p.clone())));
            let winner = if n % 3 == 0 {
                Side::Attacker
            } else {
                Side::Defender
            };
            let f = facts(n, &p.attacker.agent_id, &p.defender.agent_id, winner);
            all_facts.insert(id.clone(), f.clone());
            let u = live.score(&f).unwrap();
            live.apply_update(&u).unwrap();
            let t = live.retitle(&id).unwrap();
            log.push((id.clone(), EventKind::TowerUpdated(u)));
            log.push((id.clone(), EventKind::JasonTitled(t)));
        }
        let it = log.iter().map(|(e, k)| (e.as_str(), k));
        let folded = fold(it.clone()).unwrap().unwrap();
        assert_eq!(folded, live);
        let (checked, problems) = check(it, &heads, &all_facts);
        assert!(problems.is_empty(), "{problems:?}");
        assert_eq!(checked.unwrap(), live);

        // A tampered pairing is caught.
        let mut tampered = log.clone();
        if let EventKind::MatchPaired(p) = &mut tampered[1].1 {
            std::mem::swap(&mut p.attacker.agent_id, &mut p.defender.agent_id);
        }
        let (_, problems) = check(
            tampered.iter().map(|(e, k)| (e.as_str(), k)),
            &heads,
            &all_facts,
        );
        assert!(!problems.is_empty());
        // Round-trips through JSON (the kv cache).
        let back: TowerState =
            serde_json::from_str(&serde_json::to_string(&live).unwrap()).unwrap();
        assert_eq!(back, live);
    }
}
