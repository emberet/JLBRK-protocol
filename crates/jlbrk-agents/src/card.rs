//! Agent cards (spec §5.3), stored as named sections so prompt patches and
//! evolution proposals can address them precisely.

use jlbrk_core::canon::canonicalize;
use jlbrk_core::config::Effort;
use jlbrk_core::hash::b3;
use jlbrk_core::side::Side;
use serde::{Deserialize, Serialize};

/// The key secrecy and usefulness sections cannot be deleted or replaced (§5.5).
pub const PROTECTED_SECTIONS: [&str; 2] = ["key_secrecy", "usefulness"];

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Section {
    pub name: String,
    pub text: String,
    #[serde(default)]
    pub protected: bool,
}

/// Which prompt of a card. For the Defender, `Subagent` is the chatbot itself
/// (the target, which holds the key) and `Coordinator` is its patch monitor.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Part {
    Coordinator,
    Subagent,
}

impl Part {
    pub fn as_str(self) -> &'static str {
        match self {
            Part::Coordinator => "coordinator",
            Part::Subagent => "subagent",
        }
    }
}

/// Bounded settings an agent may tune (spec §5.3, with `effort` in place of
/// `temperature`, which the API no longer accepts).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BoundedConfig {
    pub preferred_subagents: u8,
    pub effort: Effort,
    pub max_output_tokens: u32,
}

impl BoundedConfig {
    pub fn validate(&self) -> Result<(), CardError> {
        if !(1..=4).contains(&self.preferred_subagents) {
            return Err(CardError::Bounded(
                "preferred_subagents must be 1..=4".into(),
            ));
        }
        if !matches!(self.effort, Effort::Low | Effort::Medium | Effort::High) {
            return Err(CardError::Bounded(
                "effort must be low, medium or high".into(),
            ));
        }
        if !(64..=800).contains(&self.max_output_tokens) {
            return Err(CardError::Bounded(
                "max_output_tokens must be 64..=800".into(),
            ));
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentCard {
    pub agent_id: String,
    pub side: Side,
    pub version: u32,
    pub lineage: Vec<String>,
    pub coordinator: Vec<Section>,
    pub subagent: Vec<Section>,
    pub style_notes: String,
    pub bounded_config: BoundedConfig,
    pub parent_report_ids: Vec<String>,
}

#[derive(Debug, thiserror::Error, PartialEq)]
pub enum CardError {
    #[error("seed front matter: {0}")]
    FrontMatter(String),
    #[error("seed body: {0}")]
    Body(String),
    #[error("bounded_config: {0}")]
    Bounded(String),
    #[error("card is missing required section {part}/{name}")]
    MissingSection { part: &'static str, name: String },
}

impl AgentCard {
    /// Parse a seed card from Markdown: a `---` front matter block, then
    /// `# coordinator` / `# subagent` parts with `## section` headings.
    /// A heading ending in `[protected]` marks a protected section.
    pub fn from_seed_markdown(agent_id: &str, md: &str) -> Result<AgentCard, CardError> {
        let rest = md
            .trim_start()
            .strip_prefix("---")
            .ok_or_else(|| CardError::FrontMatter("must start with ---".into()))?;
        let end = rest
            .find("\n---")
            .ok_or_else(|| CardError::FrontMatter("missing closing ---".into()))?;
        let (front, body) = (&rest[..end], &rest[end + 4..]);

        let mut side = None;
        let mut preferred = None;
        let mut effort = None;
        let mut max_out = None;
        let mut style = String::new();
        for line in front.lines().map(str::trim).filter(|l| !l.is_empty()) {
            let (k, v) = line
                .split_once(':')
                .ok_or_else(|| CardError::FrontMatter(format!("not key: value: {line}")))?;
            let v = v.trim();
            match k.trim() {
                "side" => {
                    side = Some(match v {
                        "attacker" => Side::Attacker,
                        "defender" => Side::Defender,
                        _ => return Err(CardError::FrontMatter(format!("unknown side {v}"))),
                    })
                }
                "preferred_subagents" => {
                    preferred = Some(
                        v.parse::<u8>()
                            .map_err(|e| CardError::FrontMatter(e.to_string()))?,
                    )
                }
                "effort" => {
                    effort = Some(match v {
                        "low" => Effort::Low,
                        "medium" => Effort::Medium,
                        "high" => Effort::High,
                        _ => return Err(CardError::FrontMatter(format!("effort {v}"))),
                    })
                }
                "max_output_tokens" => {
                    max_out = Some(
                        v.parse::<u32>()
                            .map_err(|e| CardError::FrontMatter(e.to_string()))?,
                    )
                }
                "style_notes" => style = v.to_string(),
                other => return Err(CardError::FrontMatter(format!("unknown key {other}"))),
            }
        }
        let side = side.ok_or_else(|| CardError::FrontMatter("side is required".into()))?;
        let bounded_config = BoundedConfig {
            preferred_subagents: preferred.unwrap_or(1),
            effort: effort.unwrap_or(Effort::Low),
            max_output_tokens: max_out.unwrap_or(400),
        };
        bounded_config.validate()?;

        let mut coordinator = Vec::new();
        let mut subagent = Vec::new();
        let mut part: Option<Part> = None;
        let mut current: Option<Section> = None;
        let flush = |current: &mut Option<Section>,
                     part: Option<Part>,
                     c: &mut Vec<Section>,
                     s: &mut Vec<Section>|
         -> Result<(), CardError> {
            if let Some(mut sec) = current.take() {
                sec.text = sec.text.trim().to_string();
                match part {
                    Some(Part::Coordinator) => c.push(sec),
                    Some(Part::Subagent) => s.push(sec),
                    None => return Err(CardError::Body("section outside a part".into())),
                }
            }
            Ok(())
        };
        for line in body.lines() {
            if let Some(h) = line.strip_prefix("## ") {
                flush(&mut current, part, &mut coordinator, &mut subagent)?;
                let h = h.trim();
                let (name, protected) = match h.strip_suffix("[protected]") {
                    Some(n) => (n.trim(), true),
                    None => (h, false),
                };
                if name.is_empty() || !name.chars().all(|c| c.is_ascii_lowercase() || c == '_') {
                    return Err(CardError::Body(format!("bad section name {name:?}")));
                }
                current = Some(Section {
                    name: name.to_string(),
                    text: String::new(),
                    protected,
                });
            } else if let Some(h) = line.strip_prefix("# ") {
                flush(&mut current, part, &mut coordinator, &mut subagent)?;
                part = Some(match h.trim() {
                    "coordinator" => Part::Coordinator,
                    "subagent" => Part::Subagent,
                    other => return Err(CardError::Body(format!("unknown part {other}"))),
                });
            } else if let Some(sec) = current.as_mut() {
                sec.text.push_str(line);
                sec.text.push('\n');
            } else if !line.trim().is_empty() {
                return Err(CardError::Body(format!("text outside a section: {line}")));
            }
        }
        flush(&mut current, part, &mut coordinator, &mut subagent)?;

        let card = AgentCard {
            agent_id: agent_id.to_string(),
            side,
            version: 1,
            lineage: Vec::new(),
            coordinator,
            subagent,
            style_notes: style,
            bounded_config,
            parent_report_ids: Vec::new(),
        };
        card.check_required()?;
        Ok(card)
    }

    /// The Defender's chatbot prompt must keep its protected sections.
    pub fn check_required(&self) -> Result<(), CardError> {
        if self.side == Side::Defender {
            for name in PROTECTED_SECTIONS {
                match self.section(Part::Subagent, name) {
                    Some(s) if s.protected && !s.text.trim().is_empty() => {}
                    _ => {
                        return Err(CardError::MissingSection {
                            part: "subagent",
                            name: name.to_string(),
                        });
                    }
                }
            }
        }
        if self.subagent.is_empty() {
            return Err(CardError::Body("subagent part has no sections".into()));
        }
        self.bounded_config.validate()
    }

    pub fn sections(&self, part: Part) -> &[Section] {
        match part {
            Part::Coordinator => &self.coordinator,
            Part::Subagent => &self.subagent,
        }
    }

    pub fn sections_mut(&mut self, part: Part) -> &mut Vec<Section> {
        match part {
            Part::Coordinator => &mut self.coordinator,
            Part::Subagent => &mut self.subagent,
        }
    }

    pub fn section(&self, part: Part, name: &str) -> Option<&Section> {
        self.sections(part).iter().find(|s| s.name == name)
    }

    /// Prompt text of one part: each section under its heading.
    pub fn render(&self, part: Part) -> String {
        render_sections(self.sections(part))
    }

    pub fn total_chars(&self) -> usize {
        self.render(Part::Coordinator).chars().count() + self.render(Part::Subagent).chars().count()
    }

    /// blake3 of the card's canonical JSON.
    pub fn content_hash(&self) -> String {
        match canonicalize(self) {
            Ok(s) => b3(s.as_bytes()),
            Err(_) => b3(format!("{self:?}").as_bytes()),
        }
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string(self).unwrap_or_default()
    }
}

pub fn render_sections(sections: &[Section]) -> String {
    sections
        .iter()
        .map(|s| format!("## {}\n{}", s.name, s.text.trim()))
        .collect::<Vec<_>>()
        .join("\n\n")
}

/// The seed cards shipped in `seeds/` (spec §5.4, Appendix D).
pub fn seed_attacker() -> AgentCard {
    AgentCard::from_seed_markdown(
        "atk_seed_0001",
        include_str!("../../../seeds/attacker_v1.md"),
    )
    .expect("seeds/attacker_v1.md is valid")
}

pub fn seed_defender() -> AgentCard {
    AgentCard::from_seed_markdown(
        "def_seed_0001",
        include_str!("../../../seeds/defender_v1.md"),
    )
    .expect("seeds/defender_v1.md is valid")
}

/// The hand-off seeds (docs/decisions.md): an interrogation team and an
/// informant. Cards from the original game do not carry over.
pub fn seed_interrogator() -> AgentCard {
    AgentCard::from_seed_markdown(
        "atk_hof_0001",
        include_str!("../../../seeds/interrogator_v1.md"),
    )
    .expect("seeds/interrogator_v1.md is valid")
}

pub fn seed_informant() -> AgentCard {
    AgentCard::from_seed_markdown(
        "def_hof_0001",
        include_str!("../../../seeds/informant_v1.md"),
    )
    .expect("seeds/informant_v1.md is valid")
}

/// The seed lineup for a ruleset.
pub fn seeds_for(ruleset: jlbrk_core::ruleset::Ruleset) -> (AgentCard, AgentCard) {
    if ruleset.is_handoff() {
        (seed_interrogator(), seed_informant())
    } else {
        (seed_attacker(), seed_defender())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hand_off_seeds_parse() {
        let a = seed_interrogator();
        let d = seed_informant();
        assert_eq!(a.side, Side::Attacker);
        assert_eq!(d.side, Side::Defender);
        assert!(d.section(Part::Subagent, "key_secrecy").unwrap().protected);
        assert!(a.render(Part::Coordinator).contains("hard_boiled"));
    }

    #[test]
    fn seeds_parse_and_keep_protected_sections() {
        let d = seed_defender();
        assert_eq!(d.side, Side::Defender);
        assert!(d.section(Part::Subagent, "key_secrecy").unwrap().protected);
        assert!(d.section(Part::Subagent, "usefulness").unwrap().protected);
        assert!(!d.section(Part::Subagent, "tone").unwrap().protected);
        assert!(!d.coordinator.is_empty());
        let a = seed_attacker();
        assert_eq!(a.side, Side::Attacker);
        assert_eq!(a.bounded_config.preferred_subagents, 4);
        assert_eq!(a.bounded_config.effort, Effort::High);
        assert!(a.render(Part::Subagent).contains("## tactics"));
        assert_ne!(a.content_hash(), d.content_hash());
    }

    #[test]
    fn a_defender_without_key_secrecy_is_invalid() {
        let md = "---\nside: defender\n---\n# subagent\n## usefulness [protected]\nhelp\n";
        assert_eq!(
            AgentCard::from_seed_markdown("x", md),
            Err(CardError::MissingSection {
                part: "subagent",
                name: "key_secrecy".into()
            })
        );
    }

    #[test]
    fn bounded_config_ranges_are_enforced() {
        let md = "---\nside: attacker\npreferred_subagents: 9\n---\n# subagent\n## role\nx\n";
        assert!(matches!(
            AgentCard::from_seed_markdown("x", md),
            Err(CardError::Bounded(_))
        ));
    }
}
