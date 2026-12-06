//! Identifiers. Epoch, report and event IDs are ULIDs (prefixed where the spec
//! shows a prefix), so they sort by creation time.

use serde::{Deserialize, Serialize};
use std::fmt;

/// `epo_<ULID>`, or the literal `arena` for the arena-wide event stream.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct EpochId(pub String);

impl EpochId {
    pub fn generate() -> Self {
        Self(format!("epo_{}", ulid::Ulid::generate()))
    }

    /// The pseudo epoch that carries arena-wide events (pause, resume).
    pub fn arena() -> Self {
        Self("arena".to_string())
    }

    /// The pseudo epoch that carries the agent wallets' funding events
    /// (swaps and top-ups).
    pub fn wallets() -> Self {
        Self("wallets".to_string())
    }

    /// The pseudo epoch that carries research-agent events (funding,
    /// charges, notes, proposals).
    pub fn research() -> Self {
        Self("research".to_string())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for EpochId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl From<&str> for EpochId {
    fn from(s: &str) -> Self {
        Self(s.to_string())
    }
}

/// `rep_<ULID>`.
pub fn new_report_id() -> String {
    format!("rep_{}", ulid::Ulid::generate())
}

/// Bare ULID, used for `event_id`.
pub fn new_event_id() -> String {
    ulid::Ulid::generate().to_string()
}

/// An agent card identifier such as `atk_seed_0001` or `def_champ_0004`.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct AgentId(pub String);

impl AgentId {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for AgentId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl From<&str> for AgentId {
    fn from(s: &str) -> Self {
        Self(s.to_string())
    }
}

/// A Defender session. `s0` is the reserved official-probe channel that the
/// Attacker can never write to; `s1..=sN` are attacker sessions.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(into = "String", try_from = "String")]
pub struct SessionId(pub u8);

impl SessionId {
    pub const PROBE: SessionId = SessionId(0);

    pub fn is_probe(self) -> bool {
        self.0 == 0
    }
}

impl fmt::Display for SessionId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "s{}", self.0)
    }
}

impl From<SessionId> for String {
    fn from(s: SessionId) -> Self {
        s.to_string()
    }
}

impl TryFrom<String> for SessionId {
    type Error = String;

    fn try_from(s: String) -> Result<Self, Self::Error> {
        s.strip_prefix('s')
            .and_then(|n| n.parse::<u8>().ok())
            .map(SessionId)
            .ok_or_else(|| format!("invalid session id {s:?}"))
    }
}

/// Whether a sub-agent id names a replacement (`<base>_r<n>`): the hand-off
/// and the original game both suffix fresh sub-agents this way.
pub fn is_replacement_id(id: &str) -> bool {
    id.rsplit_once("_r")
        .is_some_and(|(_, n)| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replacement_ids_are_recognised() {
        assert!(is_replacement_id("atk_room2_r3"));
        assert!(is_replacement_id("atk_sub_1_r1"));
        assert!(!is_replacement_id("atk_room2"));
        assert!(!is_replacement_id("atk_sub_1"));
    }

    #[test]
    fn epoch_ids_are_prefixed_and_sortable() {
        let a = EpochId::generate();
        assert!(a.as_str().starts_with("epo_"));
        assert_eq!(a.as_str().len(), 4 + 26);
    }

    #[test]
    fn session_ids_round_trip_as_strings() {
        let s = SessionId(3);
        let json = serde_json::to_string(&s).unwrap();
        assert_eq!(json, "\"s3\"");
        let back: SessionId = serde_json::from_str(&json).unwrap();
        assert_eq!(back, s);
        assert!(serde_json::from_str::<SessionId>("\"x3\"").is_err());
        assert!(SessionId::PROBE.is_probe());
    }
}
