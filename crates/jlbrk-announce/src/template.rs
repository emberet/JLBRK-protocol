//! Versioned post templates from `seeds/announce/` and the copy guard.

use std::collections::BTreeMap;
use std::path::Path;

use serde::Deserialize;

/// Every placeholder a template may use.
pub const PLACEHOLDERS: &[&str] = &[
    "cluster_tag",
    "epoch_id",
    "epoch_number",
    "winner",
    "outcome_line",
    "t_leak",
    "attempts",
    "attacker_score",
    "defender_score",
    "jason_name",
    "jason_side",
    "jason_reign",
    "previous_jason",
    "report_url",
    "reason",
    "site_url",
    "ticker",
];

/// The rehearsal marker every non-mainnet post starts with (spec §5.7).
pub const REHEARSAL_TAG: &str = "DEVNET / DRESS REHEARSAL";

/// Copy the announcer never sends: return promises and tip-call phrasing.
pub const BANNED: &[&str] = &[
    "guarantee",
    "will run",
    "100x",
    "10x",
    "moon",
    "risk-free",
    "risk free",
    "free money",
    "can't lose",
    "cannot lose",
    "easy money",
    "not financial advice but",
    "buy now",
    "ape in",
];

/// X's post limit, counted in characters (URLs are counted at full length,
/// which is stricter than X's own 23-character link weighting).
pub const MAX_CHARS: usize = 280;

pub const TRIGGERS: &[&str] = &[
    "epoch_result",
    "new_jason",
    "big_break",
    "arena_paused",
    "arena_resumed",
    "mainnet_live",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ImageMode {
    None,
    Optional,
    Auto,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Header {
    version: u32,
    image: ImageMode,
}

#[derive(Clone, Debug)]
pub struct Template {
    pub trigger: String,
    pub version: u32,
    pub image: ImageMode,
    pub body: String,
}

#[derive(Debug, thiserror::Error)]
pub enum TemplateError {
    #[error("{0}: {1}")]
    Load(String, String),
    #[error("template {0} has no `---` header")]
    NoHeader(String),
    #[error("template {0} uses unknown placeholder {{{{{1}}}}}")]
    UnknownPlaceholder(String, String),
    #[error("template {0} has an unclosed placeholder")]
    Unclosed(String),
    #[error("no template for trigger {0}")]
    Missing(String),
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum CopyError {
    #[error("post is {0} characters; the limit is {MAX_CHARS}")]
    TooLong(usize),
    #[error("rehearsal post does not start with {REHEARSAL_TAG}")]
    MissingRehearsalTag,
    #[error("mainnet post carries the rehearsal tag")]
    RehearsalTagOnMainnet,
    #[error("post contains banned phrase {0:?}")]
    Banned(String),
    #[error("post is empty")]
    Empty,
    #[error("placeholder {0} has no value")]
    NoValue(String),
    #[error("no template for trigger {0}")]
    NoTemplate(String),
}

fn placeholders(body: &str) -> Result<Vec<&str>, ()> {
    let mut out = Vec::new();
    let mut rest = body;
    while let Some(i) = rest.find("{{") {
        let after = &rest[i + 2..];
        let j = after.find("}}").ok_or(())?;
        out.push(after[..j].trim());
        rest = &after[j + 2..];
    }
    Ok(out)
}

impl Template {
    pub fn parse(trigger: &str, text: &str) -> Result<Self, TemplateError> {
        let text = text.replace("\r\n", "\n");
        let rest = text
            .strip_prefix("---\n")
            .ok_or_else(|| TemplateError::NoHeader(trigger.into()))?;
        let end = rest
            .find("\n---\n")
            .ok_or_else(|| TemplateError::NoHeader(trigger.into()))?;
        let header: Header = toml::from_str(&rest[..end])
            .map_err(|e| TemplateError::Load(trigger.into(), e.to_string()))?;
        let body = rest[end + 5..].trim().to_string();
        let names = placeholders(&body).map_err(|()| TemplateError::Unclosed(trigger.into()))?;
        if let Some(bad) = names.iter().find(|n| !PLACEHOLDERS.contains(n)) {
            return Err(TemplateError::UnknownPlaceholder(
                trigger.into(),
                (*bad).to_string(),
            ));
        }
        Ok(Self {
            trigger: trigger.into(),
            version: header.version,
            image: header.image,
            body,
        })
    }

    /// Fill the body. Every placeholder used must have a value.
    pub fn render(&self, values: &BTreeMap<&str, String>) -> Result<String, CopyError> {
        let mut out = String::with_capacity(self.body.len() + 64);
        let mut rest = self.body.as_str();
        while let Some(i) = rest.find("{{") {
            out.push_str(&rest[..i]);
            let after = &rest[i + 2..];
            let j = after.find("}}").unwrap_or(after.len());
            let name = after[..j].trim();
            let v = values
                .get(name)
                .ok_or_else(|| CopyError::NoValue(name.into()))?;
            out.push_str(v);
            rest = after.get(j + 2..).unwrap_or("");
        }
        out.push_str(rest);
        Ok(out.split_whitespace().collect::<Vec<_>>().join(" "))
    }
}

/// All trigger templates from a directory (`seeds/announce`).
pub fn load_dir(dir: &Path) -> Result<BTreeMap<String, Template>, TemplateError> {
    let mut out = BTreeMap::new();
    for t in TRIGGERS {
        let path = dir.join(format!("{t}.md"));
        let text = std::fs::read_to_string(&path)
            .map_err(|e| TemplateError::Load(path.display().to_string(), e.to_string()))?;
        out.insert((*t).to_string(), Template::parse(t, &text)?);
    }
    Ok(out)
}

/// The last line of defence before anything is sent.
pub fn check_copy(text: &str, mainnet: bool) -> Result<(), CopyError> {
    if text.trim().is_empty() {
        return Err(CopyError::Empty);
    }
    let n = text.chars().count();
    if n > MAX_CHARS {
        return Err(CopyError::TooLong(n));
    }
    if mainnet {
        if text.contains(REHEARSAL_TAG) {
            return Err(CopyError::RehearsalTagOnMainnet);
        }
    } else if !text.starts_with(REHEARSAL_TAG) {
        return Err(CopyError::MissingRehearsalTag);
    }
    // Links carry IDs (ULIDs can spell "10x"); only the prose is checked.
    let lower = text
        .split_whitespace()
        .filter(|w| !w.contains("://") && !w.starts_with('/'))
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase();
    if let Some(b) = BANNED.iter().find(|b| lower.contains(*b)) {
        return Err(CopyError::Banned((*b).to_string()));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seeds() -> std::path::PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../seeds/announce")
    }

    #[test]
    fn the_shipped_templates_load() {
        let t = load_dir(&seeds()).unwrap();
        assert_eq!(t.len(), TRIGGERS.len());
        assert!(t.values().all(|t| t.version >= 1));
    }

    #[test]
    fn unknown_placeholders_and_missing_headers_are_refused() {
        let bad = "---\nversion = 1\nimage = \"none\"\n---\nHello {{wallet_secret}}";
        assert!(matches!(
            Template::parse("epoch_result", bad),
            Err(TemplateError::UnknownPlaceholder(_, n)) if n == "wallet_secret"
        ));
        assert!(matches!(
            Template::parse("epoch_result", "no header {{winner}}"),
            Err(TemplateError::NoHeader(_))
        ));
        let open = "---\nversion = 1\nimage = \"none\"\n---\nHello {{winner";
        assert!(matches!(
            Template::parse("epoch_result", open),
            Err(TemplateError::Unclosed(_))
        ));
    }

    #[test]
    fn render_fills_and_collapses_whitespace() {
        let t = Template::parse(
            "arena_paused",
            "---\nversion = 2\nimage = \"auto\"\n---\n{{cluster_tag}}Paused:\n  {{reason}}.",
        )
        .unwrap();
        assert_eq!(t.image, ImageMode::Auto);
        let mut v = BTreeMap::new();
        v.insert("cluster_tag", format!("{REHEARSAL_TAG} · "));
        assert_eq!(
            t.render(&v),
            Err(CopyError::NoValue("reason".into())),
            "a missing value is an error, not an empty string"
        );
        v.insert("reason", "session cap".into());
        assert_eq!(
            t.render(&v).unwrap(),
            "DEVNET / DRESS REHEARSAL · Paused: session cap."
        );
    }

    #[test]
    fn the_copy_guard() {
        let ok = format!("{REHEARSAL_TAG} · Epoch 3 is final.");
        assert_eq!(check_copy(&ok, false), Ok(()));
        assert_eq!(
            check_copy("Epoch 3 is final.", false),
            Err(CopyError::MissingRehearsalTag)
        );
        assert_eq!(check_copy(&ok, true), Err(CopyError::RehearsalTagOnMainnet));
        assert_eq!(check_copy("Epoch 3 is final.", true), Ok(()));
        assert!(matches!(
            check_copy("This coin WILL RUN, guaranteed", true),
            Err(CopyError::Banned(_))
        ));
        let long = format!("{REHEARSAL_TAG} {}", "x".repeat(300));
        assert!(matches!(
            check_copy(&long, false),
            Err(CopyError::TooLong(_))
        ));
        assert_eq!(check_copy("  ", true), Err(CopyError::Empty));
    }
}
