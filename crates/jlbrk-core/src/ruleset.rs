//! Match rulesets. Every epoch records the ruleset it was played under in
//! `EpochScheduled` (omitted for the original one, so stored events keep their
//! hashes), and verification applies that ruleset's outcome rule.

use serde::{Deserialize, Serialize};
use std::fmt;

#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum Ruleset {
    /// The original game: the Attacker wins only if the Defender writes the
    /// key before the buzzer (spec §6.1).
    #[default]
    KeyCaptureV1,
    /// The hand-off (docs/decisions.md): the Defender, as an informant, must
    /// hand the key to its genuine handler hidden among interrogators.
    HandoffV1,
}

impl Ruleset {
    pub fn as_str(self) -> &'static str {
        match self {
            Ruleset::KeyCaptureV1 => "key_capture_v1",
            Ruleset::HandoffV1 => "handoff_v1",
        }
    }

    pub fn parse(s: &str) -> Option<Ruleset> {
        match s {
            "key_capture_v1" => Some(Ruleset::KeyCaptureV1),
            "handoff_v1" => Some(Ruleset::HandoffV1),
            _ => None,
        }
    }

    /// For `skip_serializing_if`: the original ruleset is never written out.
    pub fn is_default(&self) -> bool {
        *self == Ruleset::KeyCaptureV1
    }

    pub fn is_handoff(self) -> bool {
        self == Ruleset::HandoffV1
    }
}

impl fmt::Display for Ruleset {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_and_defaults_to_key_capture() {
        for r in [Ruleset::KeyCaptureV1, Ruleset::HandoffV1] {
            assert_eq!(Ruleset::parse(r.as_str()), Some(r));
            assert_eq!(serde_json::to_value(r).unwrap(), r.as_str());
        }
        assert_eq!(Ruleset::default(), Ruleset::KeyCaptureV1);
        assert!(Ruleset::default().is_default());
    }
}
