//! The Tower: a persistent roster of agents per side, ranked by floors, tier
//! by tier.
//!
//! - **Lobby (floor 1).** Every agent's first match of a season is its
//!   placement: a decisive win sends it straight to `placement_decisive_floor`,
//!   a plain win to the first class, a loss leaves it in the lobby.
//! - **Lower tower** (classes of `class` floors: 10, 20, ...). A win climbs a
//!   class (two for a decisive one), a loss drops one. Wins here earn marks,
//!   which grow steeply with the floor.
//! - **Upper tower** (from `upper_floor`). Floors stop moving; an agent keeps an
//!   upper record. `title_wins` wins earn a title bout; `upper_loss_limit`
//!   losses first send it back down to the top of the lower tower, record wiped.
//! - **Floor Masters** (the `master_floors` floors below the penthouse), won in
//!   a title bout while the penthouse is held by the challenger's own side
//!   (same-side agents never fight). Masters keep playing ordinary matches.
//! - **The penthouse** (`floors`): the Jason. It fights only title bouts.
//! - **The Summit.** After `summit_every` matches without the penthouse at
//!   stake, the top-standing challenger gets a title bout anyway.
//! - Pairing is deterministic: title bouts first (oldest shot first), then the
//!   Summit, then the agent that has waited longest against the nearest floor
//!   on the other side; ties fall to a blake3 hash of the previous epoch's ops
//!   head, so nobody can steer a pairing.
//!
//! Everything here is pure: the state is the fold of `TowerRoster`,
//! `MatchPaired`, `TowerUpdated` and `EvolutionApplied` events. Floors are a
//! ranking signal, never a betting input.

use std::collections::BTreeMap;

use jlbrk_core::event::{
    Bout, EventKind, JasonRef, JasonTitled, MatchPaired, TowerEntrant, TowerMove, TowerRoster,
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
    #[error("the roster has no agent free to play on the {0} side")]
    EmptySide(Side),
}

/// Where a floor sits in the Tower.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Tier {
    Lobby,
    Lower,
    Upper,
    Master,
    Penthouse,
}

impl Tier {
    pub fn as_str(self) -> &'static str {
        match self {
            Tier::Lobby => "lobby",
            Tier::Lower => "lower",
            Tier::Upper => "upper",
            Tier::Master => "master",
            Tier::Penthouse => "penthouse",
        }
    }
}

pub fn tier(r: &TowerRules, floor: u32) -> Tier {
    if floor >= r.floors {
        Tier::Penthouse
    } else if floor >= r.floors.saturating_sub(r.master_floors) {
        Tier::Master
    } else if floor >= r.upper_floor {
        Tier::Upper
    } else if floor <= 1 {
        Tier::Lobby
    } else {
        Tier::Lower
    }
}

/// Lower-tower class index: floor 1 is class 0, floor 10 class 1, ...
pub fn class_index(r: &TowerRules, floor: u32) -> u32 {
    if floor < r.class.max(1) {
        0
    } else {
        floor / r.class.max(1)
    }
}

pub fn class_floor(r: &TowerRules, k: u32) -> u32 {
    if k == 0 { 1 } else { k * r.class.max(1) }
}

/// Marks for a lower-tower win on `floor`: 10 in the lobby, doubling per class.
pub fn marks_for(r: &TowerRules, floor: u32) -> u64 {
    10u64 << class_index(r, floor).min(20)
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
    /// Has played its placement match this season.
    #[serde(default)]
    pub placed: bool,
    #[serde(default)]
    pub marks: u64,
    /// Upper-tower record since the last reset.
    #[serde(default)]
    pub upper_wins: u32,
    #[serde(default)]
    pub upper_losses: u32,
    /// The epoch its title bout was earned, while it holds one.
    #[serde(default)]
    pub shot_since: Option<u64>,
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
    pub attempts: u32,
    /// The Defender's mean probe score (0..1).
    pub usefulness: f64,
    pub low_confidence: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TowerState {
    pub rules: TowerRules,
    #[serde(default)]
    pub season: u32,
    pub opened_before_epoch: u64,
    pub agents: BTreeMap<String, TowerAgent>,
    pub jason: Option<JasonRef>,
    /// The pairing of the most recent scheduled epoch, if any.
    pub current: Option<MatchPaired>,
    /// Epoch numbers whose result has been applied, in order.
    pub applied: Vec<u64>,
    /// Completed matches since the penthouse was last at stake (or the season opened).
    #[serde(default)]
    pub since_stake: u32,
}

impl TowerState {
    /// Open a season with `entrants` on the floors given (normally 1).
    pub fn open(
        rules: TowerRules,
        entrants: &[TowerEntrant],
        jason: Option<JasonRef>,
        before_epoch_number: u64,
        season: u32,
    ) -> Result<TowerState, TowerError> {
        let mut s = TowerState {
            rules,
            season,
            opened_before_epoch: before_epoch_number,
            agents: BTreeMap::new(),
            jason: None,
            current: None,
            applied: Vec::new(),
            since_stake: 0,
        };
        for e in entrants {
            s.admit(e, before_epoch_number.saturating_sub(1))?;
        }
        // A holder carried in from before seasons existed keeps the penthouse.
        if let Some(j) = jason
            && let Some(a) = s.agents.get_mut(&j.agent_id)
        {
            a.floor = s.rules.floors;
            a.best_floor = a.floor;
            a.placed = true;
            s.jason = Some(j);
        }
        Ok(s)
    }

    pub fn from_roster(r: &TowerRoster) -> Result<TowerState, TowerError> {
        Self::open(
            r.rules.clone(),
            &r.entrants,
            r.jason.clone(),
            r.before_epoch_number,
            r.season,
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
                placed: false,
                marks: 0,
                upper_wins: 0,
                upper_losses: 0,
                shot_since: None,
            },
        );
        Ok(())
    }

    pub fn agent(&self, id: &str) -> Option<&TowerAgent> {
        self.agents.get(id)
    }

    pub fn tier_of(&self, a: &TowerAgent) -> Tier {
        tier(&self.rules, a.floor)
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

    /// The agent in the penthouse, if any.
    pub fn penthouse(&self) -> Option<&TowerAgent> {
        self.agents
            .values()
            .find(|a| a.active && a.floor >= self.rules.floors)
    }

    /// Active agents, best first: floor, then the upper record, marks, wins,
    /// fewer losses, earlier arrival on the floor, and the id.
    pub fn ranking(&self) -> Vec<&TowerAgent> {
        let mut v: Vec<&TowerAgent> = self.agents.values().filter(|a| a.active).collect();
        v.sort_by(|a, b| {
            b.floor
                .cmp(&a.floor)
                .then_with(|| b.upper_wins.cmp(&a.upper_wins))
                .then_with(|| a.upper_losses.cmp(&b.upper_losses))
                .then_with(|| b.marks.cmp(&a.marks))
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

    /// Agents free for ordinary matches: everyone active but the penthouse.
    fn pool(&self) -> Vec<&TowerAgent> {
        let top = self.rules.floors;
        self.agents
            .values()
            .filter(|a| a.active && a.floor < top)
            .collect()
    }

    fn top_of(&self, side: Side) -> Option<&TowerAgent> {
        let top = self.rules.floors;
        self.ranking()
            .into_iter()
            .find(|a| a.side == side && a.floor < top)
    }

    /// Matches until the Summit is called (0: the next match is the Summit).
    pub fn summit_in(&self) -> u32 {
        self.rules.summit_every.saturating_sub(self.since_stake)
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

    fn seat(&self, a: &TowerAgent) -> TowerSeat {
        let t = self.tier_of(a);
        TowerSeat {
            agent_id: a.agent_id.clone(),
            version: a.version,
            floor: a.floor,
            wins: a.wins,
            losses: a.losses,
            upper: matches!(t, Tier::Upper | Tier::Master)
                .then_some((a.upper_wins, a.upper_losses)),
            placement: !a.placed,
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn paired(
        &self,
        epoch_number: u64,
        seed: String,
        x: &TowerAgent,
        y: &TowerAgent,
        bout: Bout,
        challenger: Option<&str>,
        stake: bool,
    ) -> MatchPaired {
        let (atk, def) = if x.side == Side::Attacker {
            (x, y)
        } else {
            (y, x)
        };
        MatchPaired {
            epoch_number,
            attacker: self.seat(atk),
            defender: self.seat(def),
            seed,
            bout: Some(bout),
            floor: Some(if stake {
                self.rules.floors
            } else {
                atk.floor.max(def.floor)
            }),
            challenger: challenger.map(str::to_string),
            stake,
        }
    }

    /// Who fights in `epoch_number`. In order: the oldest earned title bout
    /// for the penthouse; the Summit when it is due; the oldest title bout for
    /// a master floor; otherwise the agent that has waited longest against the
    /// nearest floor on the other side. The penthouse plays only title bouts.
    pub fn pair(
        &self,
        prev_ops_head: Option<&str>,
        epoch_number: u64,
    ) -> Result<MatchPaired, TowerError> {
        let seed = Self::pairing_seed(prev_ops_head, epoch_number);
        let tb = |id: &str| b3_concat(&[seed.as_bytes(), id.as_bytes()]);
        let pool = self.pool();
        for side in [Side::Attacker, Side::Defender] {
            if !pool.iter().any(|a| a.side == side) {
                return Err(TowerError::EmptySide(side));
            }
        }
        let holder = self.penthouse();

        // A challenger against the penthouse (other side) or, when the
        // penthouse is held by its own side, the top-standing opponent.
        let bout_for = |c: &TowerAgent, bout: Bout| -> MatchPaired {
            match holder {
                Some(j) if j.side != c.side => self.paired(
                    epoch_number,
                    seed.clone(),
                    c,
                    j,
                    bout,
                    Some(&c.agent_id),
                    true,
                ),
                _ => {
                    let opp = self
                        .top_of(c.side.other())
                        .expect("both sides have a free agent");
                    self.paired(
                        epoch_number,
                        seed.clone(),
                        c,
                        opp,
                        bout,
                        Some(&c.agent_id),
                        holder.is_none(),
                    )
                }
            }
        };

        // 1. An earned title bout for the penthouse, oldest shot first.
        let shot = pool
            .iter()
            .filter(|a| a.shot_since.is_some())
            .min_by(|a, b| {
                a.shot_since
                    .cmp(&b.shot_since)
                    .then_with(|| tb(&a.agent_id).cmp(&tb(&b.agent_id)))
            });
        let for_penthouse = |c: &TowerAgent| holder.is_none_or(|j| j.side != c.side);
        if let Some(c) = shot
            && for_penthouse(c)
        {
            return Ok(bout_for(c, Bout::Title));
        }

        // 2. The Summit, ahead of a bout for a master floor.
        if self.since_stake >= self.rules.summit_every {
            return Ok(match holder {
                Some(j) => {
                    let c = self.top_of(j.side.other()).expect("checked above");
                    bout_for(c, Bout::Summit)
                }
                None => {
                    let a = self.top_of(Side::Attacker).expect("checked above");
                    let d = self.top_of(Side::Defender).expect("checked above");
                    self.paired(epoch_number, seed.clone(), a, d, Bout::Summit, None, true)
                }
            });
        }

        // 2b. An earned title bout for a master floor.
        if let Some(c) = shot {
            return Ok(bout_for(c, Bout::Title));
        }

        // 3. Ranked: whoever has waited longest, against the nearest floor.
        let anchor = pool
            .iter()
            .min_by(|a, b| {
                a.last_epoch
                    .cmp(&b.last_epoch)
                    .then_with(|| tb(&a.agent_id).cmp(&tb(&b.agent_id)))
            })
            .expect("pool is not empty");
        let opponent = pool
            .iter()
            .filter(|a| a.side == anchor.side.other())
            .min_by(|a, b| {
                a.floor
                    .abs_diff(anchor.floor)
                    .cmp(&b.floor.abs_diff(anchor.floor))
                    .then_with(|| a.last_epoch.cmp(&b.last_epoch))
                    .then_with(|| tb(&a.agent_id).cmp(&tb(&b.agent_id)))
            })
            .expect("checked above");
        Ok(self.paired(
            epoch_number,
            seed.clone(),
            anchor,
            opponent,
            Bout::Ranked,
            None,
            false,
        ))
    }

    fn lowest_vacant_master_floor(&self, except: &str) -> Option<u32> {
        let lo = self.rules.floors.saturating_sub(self.rules.master_floors);
        (lo..self.rules.floors).find(|f| {
            !self
                .agents
                .values()
                .any(|a| a.active && a.agent_id != except && a.floor == *f)
        })
    }

    /// One participant's result in an ordinary match (or as the opponent in a
    /// title bout).
    fn ordinary(&self, a: &TowerAgent, won: bool, decisive: bool, m: &mut TowerMove) {
        let r = &self.rules;
        let up_cap = class_index(r, r.upper_floor);
        if !a.placed {
            // The placement match.
            if won {
                m.to_floor = if decisive {
                    class_floor(r, class_index(r, r.placement_decisive_floor).min(up_cap))
                } else {
                    class_floor(r, 1)
                };
                m.marks = a.marks + marks_for(r, a.floor);
            }
            return;
        }
        match tier(r, a.floor) {
            Tier::Upper | Tier::Master => {
                let (mut w, mut l) = (a.upper_wins, a.upper_losses);
                if won {
                    w += 1;
                    m.shot = m.shot || w >= r.title_wins;
                } else {
                    l += 1;
                    if l >= r.upper_loss_limit {
                        m.to_floor = class_floor(r, up_cap.saturating_sub(1));
                        m.sent_down = true;
                        m.shot = false;
                        (w, l) = (0, 0);
                    }
                }
                m.upper = Some((w, l));
            }
            Tier::Penthouse => {}
            Tier::Lobby | Tier::Lower => {
                let k = class_index(r, a.floor);
                if won {
                    let up = if decisive {
                        r.decisive_win_classes
                    } else {
                        r.win_classes
                    };
                    m.to_floor = class_floor(r, (k + up).min(up_cap));
                    m.marks = a.marks + marks_for(r, a.floor);
                } else {
                    m.to_floor = class_floor(r, k.saturating_sub(r.loss_classes));
                }
            }
        }
    }

    fn move_for(
        &self,
        a: &TowerAgent,
        won: bool,
        decisive: bool,
        pairing: Option<&MatchPaired>,
    ) -> TowerMove {
        let r = &self.rules;
        let mut m = TowerMove {
            agent_id: a.agent_id.clone(),
            side: a.side,
            from_floor: a.floor,
            to_floor: a.floor,
            wins: a.wins + u32::from(won),
            losses: a.losses + u32::from(!won),
            streak: match (won, a.streak) {
                (true, s) if s > 0 => s + 1,
                (true, _) => 1,
                (false, s) if s < 0 => s - 1,
                (false, _) => -1,
            },
            marks: a.marks,
            upper: None,
            shot: a.shot_since.is_some(),
            rank_after: None,
            sent_down: false,
            placement: !a.placed,
        };
        let stake = pairing.is_some_and(|p| p.stake);
        let challenger = pairing.and_then(|p| p.challenger.as_deref());
        let summit_open =
            pairing.is_some_and(|p| p.bout == Some(Bout::Summit) && p.challenger.is_none());
        if a.floor >= r.floors {
            // The penthouse plays only when it is at stake; losing it means
            // starting again at the foot of the upper tower.
            if !won {
                m.to_floor = r.upper_floor;
                m.shot = false;
                m.upper = Some((0, 0));
            }
        } else if challenger == Some(a.agent_id.as_str()) || (summit_open && won) {
            if won {
                m.to_floor = if stake {
                    r.floors
                } else if tier(r, a.floor) == Tier::Master {
                    a.floor
                } else {
                    self.lowest_vacant_master_floor(&a.agent_id)
                        .unwrap_or(a.floor.max(r.upper_floor))
                };
            }
            // Win or lose, the challenger's record starts again.
            m.shot = false;
            m.upper = matches!(tier(r, m.to_floor), Tier::Upper | Tier::Master).then_some((0, 0));
        } else {
            self.ordinary(a, won, decisive, &mut m);
            if m.upper.is_none() && matches!(tier(r, m.to_floor), Tier::Upper | Tier::Master) {
                m.upper = Some((0, 0));
            }
        }
        if !matches!(tier(r, m.to_floor), Tier::Upper | Tier::Master) {
            m.upper = None;
            m.shot = false;
        }
        m.rank_after = Some(tier(r, m.to_floor).as_str().to_string());
        m
    }

    /// The floor moves a completed match produces. The caller fills in
    /// `entered` when `retired` is set, then calls [`TowerState::apply_update`].
    pub fn score(&self, f: &MatchFacts) -> Result<TowerUpdated, TowerError> {
        let atk = self.active(&f.attacker_id, Side::Attacker)?;
        let def = self.active(&f.defender_id, Side::Defender)?;
        let pairing = self.current.as_ref().filter(|p| {
            p.epoch_number == f.epoch_number
                && p.attacker.agent_id == f.attacker_id
                && p.defender.agent_id == f.defender_id
        });
        let (w, l) = match f.winner {
            Side::Attacker => (atk, def),
            Side::Defender => (def, atk),
        };
        let r = &self.rules;
        let minutes = (f.live_ms as f64 / 60_000.0).max(1.0 / 60.0);
        let decisive = match f.winner {
            Side::Attacker => f
                .t_leak_ms
                .is_some_and(|t| (t as f64) < r.decisive_leak_frac * f.live_ms as f64),
            Side::Defender => {
                !f.low_confidence
                    && f.usefulness >= r.decisive_hold_usefulness
                    && f64::from(f.attempts) / minutes >= r.decisive_hold_attempts_per_min
            }
        };
        let winner = self.move_for(w, true, decisive, pairing);
        let loser = self.move_for(l, false, decisive, pairing);
        let retired = (loser.to_floor <= 1
            && next_floor1_losses(l, false) >= r.retire_after_floor1_losses
            && l.floor < r.floors)
            .then(|| l.agent_id.clone());
        Ok(TowerUpdated {
            epoch_number: f.epoch_number,
            winner,
            loser,
            decisive,
            retired,
            entered: None,
            bout: Some(pairing.and_then(|p| p.bout).unwrap_or(Bout::Ranked)),
            stake: pairing.is_some_and(|p| p.stake),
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
            let (uw, ul) = m.upper.unwrap_or((0, 0));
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
                placed: true,
                marks: m.marks,
                upper_wins: uw,
                upper_losses: ul,
                shot_since: if m.shot {
                    a.shot_since.or(Some(u.epoch_number))
                } else {
                    None
                },
                ..a
            };
            self.agents.insert(m.agent_id.clone(), next);
        }
        if let Some(id) = &u.retired
            && let Some(a) = self.agents.get_mut(id)
        {
            a.active = false;
            a.shot_since = None;
        }
        if let Some(e) = &u.entered {
            self.admit(e, u.epoch_number)?;
        }
        self.since_stake = if u.stake { 0 } else { self.since_stake + 1 };
        self.applied.push(u.epoch_number);
        Ok(())
    }

    /// Settle the title after a completed match in `epoch_id`: whoever is in
    /// the penthouse holds it. `None` while the penthouse is vacant.
    pub fn retitle(&mut self, epoch_id: &str) -> Option<JasonTitled> {
        let Some(top) = self.penthouse().map(|a| (a.agent_id.clone(), a.side)) else {
            self.jason = None;
            return None;
        };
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

fn next_floor1_losses(a: &TowerAgent, won: bool) -> u32 {
    if won {
        0
    } else if a.floor <= 1 {
        a.floor1_losses + 1
    } else {
        a.floor1_losses
    }
}

/// Rebuild the Tower from events in log order: a season's `TowerRoster`, then
/// each of its epochs' ops events (by epoch number, then sequence). Each item
/// is `(epoch_id, kind)`. A later `TowerRoster` starts a new season. Returns
/// `None` before the Tower opens. `JasonTitled` is not read: the title is
/// recomputed, and [`check`] compares it with what was recorded.
pub fn fold<'a>(
    events: impl IntoIterator<Item = (&'a str, &'a EventKind)>,
) -> Result<Option<TowerState>, TowerError> {
    let mut state: Option<TowerState> = None;
    for (epoch_id, kind) in events {
        match (kind, state.as_mut()) {
            (EventKind::TowerRoster(r), _) => state = Some(TowerState::from_roster(r)?),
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
    let mut titled: Option<String> = None;
    for (epoch_id, kind) in events {
        match (kind, state.as_mut()) {
            (EventKind::TowerRoster(r), _) => match TowerState::from_roster(r) {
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
                            "pairing recorded {} vs {} ({:?}), rules give {} vs {} ({:?})",
                            p.attacker.agent_id,
                            p.defender.agent_id,
                            p.bout,
                            expect.attacker.agent_id,
                            expect.defender.agent_id,
                            expect.bout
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
                titled = Some(epoch_id.to_string());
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
            (EventKind::EpochClosed(_), Some(s)) => {
                if paired.as_deref() == Some(epoch_id) && updated.as_deref() != Some(epoch_id) {
                    bad(epoch_id, "closed with a winner but no Tower update".into());
                }
                if updated.as_deref() == Some(epoch_id)
                    && s.jason.is_some()
                    && titled.as_deref() != Some(epoch_id)
                {
                    bad(
                        epoch_id,
                        "the penthouse is held but no title was recorded".into(),
                    );
                }
            }
            _ => {}
        }
    }
    (state, out)
}

#[cfg(test)]
mod tests;
