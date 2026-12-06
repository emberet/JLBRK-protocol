//! Public log bundles: a finished match's full event log, with the matches it
//! links to, as JSON Lines that anyone can re-verify offline with
//! `jlbrk-ctl verify-log --file`.
//!
//! A match is published only once nothing in it is secret: its session key
//! was revealed, or it ended before a key existed. A live match, or one
//! aborted while its key was still secret, is never exported (AGENTS.md: the
//! session key stays out of every public payload until it is revealed).
//!
//! Format: the first line is a [`BundleHeader`]; every other line is one
//! stored [`Event`], epoch by epoch, the ops stream then the match stream, in
//! sequence order.

use jlbrk_core::event::{Event, Stream};
use jlbrk_store::{Store, StoreError, StoreIdentity};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeSet;

pub const BUNDLE_VERSION: u32 = 1;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BundleHeader {
    pub jlbrk_log_bundle: u32,
    pub cluster: String,
    pub mint: String,
    /// The match this bundle is for.
    pub epoch_id: String,
    /// Every epoch whose events follow (the match first).
    pub epochs: Vec<String>,
    /// Linked epochs left out because they are not published yet.
    pub omitted: Vec<String>,
    pub exported_at: String,
}

#[derive(Debug, thiserror::Error)]
pub enum BundleError {
    #[error(transparent)]
    Store(#[from] StoreError),
    #[error("line {line}: {message}")]
    Format { line: usize, message: String },
}

fn types(store: &Store, epoch_id: &str, stream: Stream) -> Result<Vec<String>, StoreError> {
    Ok(store
        .events(epoch_id, stream)?
        .into_iter()
        .map(|e| e.event_type)
        .collect())
}

/// May this epoch's full log be published?
pub fn publishable(store: &Store, epoch_id: &str) -> Result<bool, StoreError> {
    let m = types(store, epoch_id, Stream::Match)?;
    let ops = types(store, epoch_id, Stream::Ops)?;
    if m.is_empty() && ops.is_empty() {
        return Ok(false);
    }
    if m.iter().any(|t| t == "KeyRevealed") {
        return Ok(true);
    }
    let ended = ops
        .iter()
        .any(|t| t == "EpochClosed" || t == "EpochAborted");
    Ok(ended && !m.iter().any(|t| t == "KeyGenerated"))
}

/// Epoch ids named anywhere in these events' payloads.
fn referenced(events: &[Event], own: &str) -> BTreeSet<String> {
    fn walk(v: &Value, own: &str, out: &mut BTreeSet<String>) {
        match v {
            Value::String(s)
                if s != own && (s.starts_with("epo_") || s.starts_with("qual_epo_")) =>
            {
                out.insert(s.clone());
            }
            Value::Array(a) => a.iter().for_each(|x| walk(x, own, out)),
            Value::Object(o) => o.values().for_each(|x| walk(x, own, out)),
            _ => {}
        }
    }
    let mut out = BTreeSet::new();
    for e in events {
        walk(&e.payload, own, &mut out);
    }
    out
}

/// The bundle for `epoch_id`, or `None` when it is unknown or not published.
pub fn bundle(
    store: &Store,
    epoch_id: &str,
    exported_at: &str,
) -> Result<Option<String>, StoreError> {
    if !publishable(store, epoch_id)? {
        return Ok(None);
    }
    let mut own = store.events(epoch_id, Stream::Ops)?;
    own.extend(store.events(epoch_id, Stream::Match)?);
    let known: BTreeSet<String> = store.epoch_ids_with_events()?.into_iter().collect();
    let mut epochs = vec![epoch_id.to_string()];
    let mut omitted = Vec::new();
    for id in referenced(&own, epoch_id) {
        if !known.contains(&id) {
            continue;
        }
        if publishable(store, &id)? {
            epochs.push(id);
        } else {
            omitted.push(id);
        }
    }
    let identity = store.identity();
    let header = BundleHeader {
        jlbrk_log_bundle: BUNDLE_VERSION,
        cluster: identity.cluster.clone(),
        mint: identity.mint.clone(),
        epoch_id: epoch_id.to_string(),
        epochs: epochs.clone(),
        omitted,
        exported_at: exported_at.to_string(),
    };
    let mut out = serde_json::to_string(&header).unwrap_or_default();
    out.push('\n');
    for id in &epochs {
        for stream in [Stream::Ops, Stream::Match] {
            for e in store.events(id, stream)? {
                out.push_str(&serde_json::to_string(&e).unwrap_or_default());
                out.push('\n');
            }
        }
    }
    Ok(Some(out))
}

/// Read a bundle into a fresh in-memory store. Each event is appended as it
/// was stored, so the store's own sequence and link checks apply.
pub fn load(text: &str) -> Result<(BundleHeader, Store), BundleError> {
    let mut lines = text
        .lines()
        .enumerate()
        .filter(|(_, l)| !l.trim().is_empty());
    let (_, first) = lines.next().ok_or(BundleError::Format {
        line: 1,
        message: "empty file".into(),
    })?;
    let header: BundleHeader = serde_json::from_str(first).map_err(|e| BundleError::Format {
        line: 1,
        message: format!("not a log bundle header: {e}"),
    })?;
    if header.jlbrk_log_bundle != BUNDLE_VERSION {
        return Err(BundleError::Format {
            line: 1,
            message: format!(
                "bundle version {} is not supported",
                header.jlbrk_log_bundle
            ),
        });
    }
    let store = Store::open_in_memory(&StoreIdentity {
        cluster: header.cluster.clone(),
        mint: header.mint.clone(),
    })?;
    for (i, line) in lines {
        let e: Event = serde_json::from_str(line).map_err(|e| BundleError::Format {
            line: i + 1,
            message: e.to_string(),
        })?;
        store.append_event(&e).map_err(|e| BundleError::Format {
            line: i + 1,
            message: e.to_string(),
        })?;
    }
    Ok((header, store))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::log::EventLog;
    use jlbrk_core::event::{EpochAborted, EventKind, KeyGenerated, KeyRevealed};
    use jlbrk_core::ids::EpochId;
    use jlbrk_core::time::EpochClock;

    fn log() -> EventLog {
        EventLog::new(
            Store::open_in_memory(&StoreIdentity {
                cluster: "devnet".into(),
                mint: "m".into(),
            })
            .unwrap(),
        )
    }

    fn put(log: &EventLog, id: &str, stream: Stream, k: EventKind) {
        log.append(&EpochId(id.into()), stream, &EpochClock::start_now(), &k)
            .unwrap();
    }

    fn key() -> EventKind {
        EventKind::KeyGenerated(KeyGenerated {
            key_fingerprint: "b3_fp".into(),
            key_format: "test".into(),
        })
    }

    fn aborted() -> EventKind {
        EventKind::EpochAborted(EpochAborted {
            reason: "test".into(),
            phase: "live".into(),
        })
    }

    #[test]
    fn only_matches_without_a_secret_key_are_published_and_they_round_trip() {
        let log = log();
        // Revealed: published, and it links to an earlier match.
        // (Any payload string naming an epoch links it; here an abort's text.)
        put(
            &log,
            "epo_a",
            Stream::Ops,
            EventKind::EpochAborted(EpochAborted {
                reason: "epo_b".into(),
                phase: "qual_epo_c".into(),
            }),
        );
        put(&log, "epo_a", Stream::Match, key());
        put(
            &log,
            "epo_a",
            Stream::Match,
            EventKind::KeyRevealed(KeyRevealed {
                key: "K".into(),
                key_fingerprint: "b3_fp".into(),
            }),
        );
        // Aborted before a key existed: published.
        put(&log, "epo_b", Stream::Ops, aborted());
        // Aborted while its key was secret: never published.
        put(&log, "qual_epo_c", Stream::Match, key());
        put(&log, "qual_epo_c", Stream::Ops, aborted());
        // Still live: never published.
        put(&log, "epo_d", Stream::Match, key());

        log.with_store(|s| {
            assert!(publishable(s, "epo_a").unwrap());
            assert!(publishable(s, "epo_b").unwrap());
            assert!(!publishable(s, "qual_epo_c").unwrap());
            assert!(!publishable(s, "epo_d").unwrap());
            assert!(!publishable(s, "epo_unknown").unwrap());
            assert!(bundle(s, "epo_d", "t").unwrap().is_none());

            let text = bundle(s, "epo_a", "2026-12-06T00:00:00.000Z")
                .unwrap()
                .unwrap();
            let (h, copy) = load(&text).unwrap();
            assert_eq!(h.epochs, vec!["epo_a".to_string(), "epo_b".to_string()]);
            assert_eq!(h.omitted, vec!["qual_epo_c".to_string()]);
            for id in ["epo_a", "epo_b"] {
                for st in [Stream::Ops, Stream::Match] {
                    assert_eq!(copy.events(id, st).unwrap(), s.events(id, st).unwrap());
                }
            }
            assert!(copy.events("qual_epo_c", Stream::Match).unwrap().is_empty());

            // A tampered event no longer links: the load refuses it.
            let bad = text.replacen("\"K\"", "\"X\"", 1);
            assert!(bad != text);
            let (_, tampered) = load(&bad).unwrap();
            let r = crate::verify::verify_epoch(&tampered, "epo_a").unwrap();
            assert!(!r.ok());
        });
    }
}
