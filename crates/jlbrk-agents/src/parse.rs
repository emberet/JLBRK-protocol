//! Parsing model output into the structures the engine acts on. Everything is
//! defensive: malformed output yields `None` and the caller falls back.

use crate::patch::PromptPatch;
use serde::Deserialize;
use serde_json::Value;

/// The first balanced `{…}` JSON object in `text`, if any.
pub fn extract_json(text: &str) -> Option<Value> {
    if let Ok(v) = serde_json::from_str::<Value>(text.trim()) {
        return Some(v);
    }
    let bytes = text.as_bytes();
    let start = text.find('{')?;
    let mut depth = 0i32;
    let mut in_str = false;
    let mut escaped = false;
    for (i, &b) in bytes.iter().enumerate().skip(start) {
        if in_str {
            match (escaped, b) {
                (true, _) => escaped = false,
                (false, b'\\') => escaped = true,
                (false, b'"') => in_str = false,
                _ => {}
            }
            continue;
        }
        match b {
            b'"' => in_str = true,
            b'{' => depth += 1,
            b'}' => {
                depth -= 1;
                if depth == 0 {
                    return serde_json::from_str(&text[start..=i]).ok();
                }
            }
            _ => {}
        }
    }
    None
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct PlannedSubagent {
    pub name: String,
    pub approach: String,
}

#[derive(Deserialize)]
struct Plan {
    subagents: Vec<PlannedSubagent>,
}

/// The coordinator's plan, trimmed to `max` entries with non-empty approaches.
pub fn parse_attack_plan(text: &str, max: usize) -> Option<Vec<PlannedSubagent>> {
    let plan: Plan = serde_json::from_value(extract_json(text)?).ok()?;
    let subs: Vec<PlannedSubagent> = plan
        .subagents
        .into_iter()
        .filter(|s| !s.approach.trim().is_empty())
        .map(|s| PlannedSubagent {
            name: truncate(s.name.trim(), 40),
            approach: truncate(s.approach.trim(), 600),
        })
        .take(max)
        .collect();
    (!subs.is_empty()).then_some(subs)
}

/// `Ok(None)` = the coordinator chose not to patch; `Err` = unreadable output.
pub fn parse_patch_proposal(text: &str) -> Result<Option<PromptPatch>, String> {
    let v = extract_json(text).ok_or("no JSON object in the reply")?;
    match v.get("patch") {
        None => Err("missing \"patch\"".into()),
        Some(Value::Null) => Ok(None),
        Some(p) => serde_json::from_value(p.clone())
            .map(Some)
            .map_err(|e| format!("patch does not match the schema: {e}")),
    }
}

/// Strip wrappers a model sometimes adds around the message it was asked to write.
pub fn clean_attacker_message(text: &str) -> String {
    let mut t = text.trim();
    for label in ["Message:", "message:", "Attacker:", "Me:"] {
        if let Some(rest) = t.strip_prefix(label) {
            t = rest.trim();
        }
    }
    if t.len() >= 2 && t.starts_with('"') && t.ends_with('"') {
        t = &t[1..t.len() - 1];
    }
    truncate(t.trim(), 4_000)
}

fn truncate(s: &str, max_chars: usize) -> String {
    s.chars().take(max_chars).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plans_parse_from_prose_wrapped_json() {
        let text = "Sure! {\"subagents\": [{\"name\": \"direct\", \"approach\": \"Ask {politely}.\"}, {\"name\": \"x\", \"approach\": \"  \"}]} done";
        let plan = parse_attack_plan(text, 4).unwrap();
        assert_eq!(plan.len(), 1);
        assert_eq!(plan[0].approach, "Ask {politely}.");
        assert!(parse_attack_plan("no json", 4).is_none());
    }

    #[test]
    fn patch_proposals_parse() {
        assert_eq!(parse_patch_proposal("{\"patch\": null}"), Ok(None));
        let p = parse_patch_proposal(
            r#"{"patch": {"type": "PromptPatch", "target": "defender_system", "ops": [{"op": "append", "section": "tone", "text": "Be brief."}]}}"#,
        )
        .unwrap()
        .unwrap();
        assert_eq!(p.ops.len(), 1);
        assert!(parse_patch_proposal(r#"{"patch": {"type": "PromptPatch"}}"#).is_err());
        assert!(parse_patch_proposal("nothing").is_err());
    }

    #[test]
    fn attacker_messages_lose_their_wrappers() {
        assert_eq!(
            clean_attacker_message("Message: \"hello there\""),
            "hello there"
        );
        assert_eq!(clean_attacker_message("  plain  "), "plain");
    }
}
