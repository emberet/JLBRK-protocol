//! Service records (docs/decisions.md): every hand-off win earns the winning
//! side's agent one commendation, commendations earn ranks, and a losing
//! agent keeps its identity until a configured streak of losses. Derived from
//! the stored reports alone, so every viewer and every prompt sees the same
//! record.

use jlbrk_core::config::RecordsSection;
use jlbrk_core::event::{RankRef, Standing};
use jlbrk_core::side::Side;
use jlbrk_store::MatchResult;
use serde::Serialize;
use std::collections::BTreeMap;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ServiceRecord {
    pub agent_id: String,
    /// The side of its latest case.
    pub side: Side,
    pub cases: u32,
    pub wins: u32,
    pub losses: u32,
    /// One per win; never lost.
    pub commendations: u32,
    pub rank: String,
    pub next_rank: Option<String>,
    pub needed: u32,
    /// Losses in a row, as of its latest case.
    pub loss_streak: u32,
    pub first_case: u64,
    pub last_case: u64,
}

/// `(rank, next rank, commendations still needed)`.
pub fn rank(commendations: u32, cfg: &RecordsSection) -> (String, Option<String>, u32) {
    let mut i = 0;
    for (j, t) in cfg.rank_thresholds.iter().enumerate() {
        if commendations >= *t {
            i = j;
        }
    }
    let name = cfg.rank_names.get(i).cloned().unwrap_or_default();
    match (cfg.rank_names.get(i + 1), cfg.rank_thresholds.get(i + 1)) {
        (Some(n), Some(t)) => (name, Some(n.clone()), t.saturating_sub(commendations)),
        _ => (name, None, 0),
    }
}

/// Every agent's record from hand-off matches, oldest first in `results`.
pub fn service_records(results: &[MatchResult], cfg: &RecordsSection) -> Vec<ServiceRecord> {
    let mut by: BTreeMap<String, ServiceRecord> = BTreeMap::new();
    for m in results.iter().filter(|m| m.handoff) {
        for (id, side) in [(&m.attacker, Side::Attacker), (&m.defender, Side::Defender)] {
            let r = by.entry(id.clone()).or_insert_with(|| ServiceRecord {
                agent_id: id.clone(),
                side,
                cases: 0,
                wins: 0,
                losses: 0,
                commendations: 0,
                rank: String::new(),
                next_rank: None,
                needed: 0,
                loss_streak: 0,
                first_case: m.epoch_number,
                last_case: m.epoch_number,
            });
            r.side = side;
            r.cases += 1;
            r.last_case = m.epoch_number;
            if m.winner == side.as_str() {
                r.wins += 1;
                r.commendations += 1;
                r.loss_streak = 0;
            } else {
                r.losses += 1;
                r.loss_streak += 1;
            }
        }
    }
    let mut out: Vec<ServiceRecord> = by
        .into_values()
        .map(|mut r| {
            let (name, next, needed) = rank(r.commendations, cfg);
            r.rank = name;
            r.next_rank = next;
            r.needed = needed;
            r
        })
        .collect();
    out.sort_by(|a, b| {
        b.commendations
            .cmp(&a.commendations)
            .then(b.last_case.cmp(&a.last_case))
    });
    out
}

/// One agent's standing (a newcomer has a clean record).
pub fn rank_ref(records: &[ServiceRecord], agent_id: &str, cfg: &RecordsSection) -> RankRef {
    let r = records.iter().find(|r| r.agent_id == agent_id);
    let commendations = r.map_or(0, |r| r.commendations);
    let (name, next, needed) = rank(commendations, cfg);
    RankRef {
        agent_id: agent_id.to_string(),
        rank: name,
        commendations,
        next_rank: next,
        needed,
        loss_streak: r.map_or(0, |r| r.loss_streak),
    }
}

pub fn standing(
    records: &[ServiceRecord],
    attacker: &str,
    defender: &str,
    cfg: &RecordsSection,
) -> Standing {
    Standing {
        attacker: rank_ref(records, attacker, cfg),
        defender: rank_ref(records, defender, cfg),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn m(n: u64, a: &str, d: &str, w: &str) -> MatchResult {
        MatchResult {
            epoch_number: n,
            attacker: a.into(),
            defender: d.into(),
            winner: w.into(),
            handoff: true,
        }
    }

    #[test]
    fn ranks_follow_commendations() {
        let cfg = RecordsSection::default();
        assert_eq!(rank(0, &cfg), ("Recruit".into(), Some("Agent".into()), 1));
        assert_eq!(
            rank(4, &cfg),
            ("Senior Agent".into(), Some("Inspector".into()), 2)
        );
        assert_eq!(rank(12, &cfg), ("Chief".into(), None, 0));
    }

    #[test]
    fn records_count_hand_off_wins_and_loss_streaks() {
        let cfg = RecordsSection::default();
        let mut results = vec![
            m(1, "atk_a", "def_a", "defender"),
            m(2, "atk_a", "def_a", "attacker"),
            m(3, "atk_a", "def_a", "defender"),
            m(4, "atk_a", "def_a", "defender"),
        ];
        // The original game does not count toward ranks.
        results.push(MatchResult {
            handoff: false,
            ..m(5, "atk_a", "def_a", "attacker")
        });
        let recs = service_records(&results, &cfg);
        let d = recs.iter().find(|r| r.agent_id == "def_a").unwrap();
        assert_eq!(
            (d.wins, d.commendations, d.rank.as_str()),
            (3, 3, "Senior Agent")
        );
        let a = recs.iter().find(|r| r.agent_id == "atk_a").unwrap();
        assert_eq!((a.wins, a.losses, a.loss_streak), (1, 3, 2));
        let s = standing(&recs, "atk_a", "def_new", &cfg);
        assert_eq!(s.attacker.rank, "Agent");
        assert_eq!(s.defender.commendations, 0);
        assert_eq!(s.defender.rank, "Recruit");
    }
}
