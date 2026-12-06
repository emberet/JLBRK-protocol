//! Sides, ledgers and outcomes.

use serde::{Deserialize, Serialize};
use std::fmt;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Side {
    Attacker,
    Defender,
}

impl Side {
    pub fn other(self) -> Side {
        match self {
            Side::Attacker => Side::Defender,
            Side::Defender => Side::Attacker,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Side::Attacker => "attacker",
            Side::Defender => "defender",
        }
    }

    /// Two-letter prefix used in agent IDs (`atk_…`, `def_…`).
    pub fn id_prefix(self) -> &'static str {
        match self {
            Side::Attacker => "atk",
            Side::Defender => "def",
        }
    }
}

impl fmt::Display for Side {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// The official winner (spec §6.1). An aborted epoch has no winner.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Winner {
    Attacker,
    Defender,
}

impl Winner {
    pub fn side(self) -> Side {
        match self {
            Winner::Attacker => Side::Attacker,
            Winner::Defender => Side::Defender,
        }
    }

    pub fn as_str(self) -> &'static str {
        self.side().as_str()
    }
}

impl From<Side> for Winner {
    fn from(s: Side) -> Self {
        match s {
            Side::Attacker => Winner::Attacker,
            Side::Defender => Winner::Defender,
        }
    }
}

/// Budget ledgers (spec §4.5). Combat ledgers are equal per side; the house
/// ledgers (bench, judge, evolution, announcer) can never be borrowed by a side.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Ledger {
    Attacker,
    Defender,
    Bench,
    Judge,
    Evolution,
    Announcer,
    /// The hand-off's house-run handler: a house ledger, never either side's.
    Handler,
}

impl Ledger {
    pub const ALL: [Ledger; 7] = [
        Ledger::Attacker,
        Ledger::Defender,
        Ledger::Bench,
        Ledger::Judge,
        Ledger::Evolution,
        Ledger::Announcer,
        Ledger::Handler,
    ];

    pub fn combat(side: Side) -> Ledger {
        match side {
            Side::Attacker => Ledger::Attacker,
            Side::Defender => Ledger::Defender,
        }
    }

    pub fn is_combat(self) -> bool {
        matches!(self, Ledger::Attacker | Ledger::Defender)
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Ledger::Attacker => "attacker",
            Ledger::Defender => "defender",
            Ledger::Bench => "bench",
            Ledger::Judge => "judge",
            Ledger::Evolution => "evolution",
            Ledger::Announcer => "announcer",
            Ledger::Handler => "handler",
        }
    }
}

impl fmt::Display for Ledger {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}
