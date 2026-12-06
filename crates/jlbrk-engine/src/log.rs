//! The event log: assigns sequence numbers, links the hash chain, persists to
//! the store, then publishes a redacted copy on the public feed.
//!
//! This is the single redaction choke point. While a key is armed, every
//! string in a public payload has the key's literal forms replaced with
//! `⟦REDACTED_KEY⟧`. The durable log keeps full text (spec §4.7).

use crate::error::EngineError;
use crate::lock;
use jlbrk_core::event::{Event, EventKind, Stream};
use jlbrk_core::hash::ZERO_HASH;
use jlbrk_core::ids::{EpochId, new_event_id};
use jlbrk_core::time::{EpochClock, fmt_utc};
use jlbrk_scoring::{KeyMaterial, redact};
use jlbrk_store::Store;
use serde::Serialize;
use serde_json::Value;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use tokio::sync::broadcast;

/// An event as published to spectators.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct PublicEvent {
    #[serde(flatten)]
    pub event: Event,
    /// True when the payload was redacted; its hash then verifies only against
    /// the full event, available once the key is revealed.
    pub redacted: bool,
}

struct Inner {
    store: Store,
    heads: HashMap<(String, Stream), (u64, String)>,
    public: broadcast::Sender<Arc<PublicEvent>>,
    armed: Option<(String, KeyMaterial)>,
    /// Hand-off: values an informant's public notes may not name before the reveal.
    withheld: Vec<String>,
}

/// A cloneable handle to the log. Appends are serialized by an internal mutex.
#[derive(Clone)]
pub struct EventLog {
    inner: Arc<Mutex<Inner>>,
    /// A quiet handle stores and chains events like any other but sends
    /// nothing to the public feed (private runs such as qualification).
    quiet: bool,
}

impl EventLog {
    pub fn new(store: Store) -> Self {
        let (public, _) = broadcast::channel(4096);
        Self {
            inner: Arc::new(Mutex::new(Inner {
                store,
                heads: HashMap::new(),
                public,
                armed: None,
                withheld: Vec::new(),
            })),
            quiet: false,
        }
    }

    /// The same log, writing without publishing.
    pub fn quiet(&self) -> Self {
        Self {
            inner: self.inner.clone(),
            quiet: true,
        }
    }

    pub fn subscribe(&self) -> broadcast::Receiver<Arc<PublicEvent>> {
        lock(&self.inner).public.subscribe()
    }

    /// Start redacting `key` from public payloads of `epoch`.
    pub fn arm_redaction(&self, epoch: &EpochId, key: &KeyMaterial) {
        lock(&self.inner).armed = Some((epoch.0.clone(), key.clone()));
    }

    /// Also withhold, until the reveal, any informant case notes that name
    /// one of `terms` (the hand-off's sealed file values).
    pub fn withhold_terms(&self, terms: Vec<String>) {
        lock(&self.inner).withheld = terms;
    }

    /// Stop redacting (at the reveal).
    pub fn disarm_redaction(&self) {
        let mut g = lock(&self.inner);
        g.armed = None;
        g.withheld.clear();
    }

    /// Append one event to `epoch`/`stream`, stamped by `clock`.
    pub fn append(
        &self,
        epoch: &EpochId,
        stream: Stream,
        clock: &EpochClock,
        kind: &EventKind,
    ) -> Result<Arc<Event>, EngineError> {
        let mut g = lock(&self.inner);
        let key = (epoch.0.clone(), stream);
        let ms = clock.elapsed_ms();
        // Another process may have extended this chain since this handle last
        // saw it (research commands share the research stream): on a chain
        // break, re-read the head from the store and append after it, once.
        let mut fresh = false;
        let event = loop {
            let (prev_seq, prev_hash) = match g.heads.get(&key) {
                Some(h) if !fresh => h.clone(),
                _ => g
                    .store
                    .chain_head(&epoch.0, stream)?
                    .unwrap_or((0, ZERO_HASH.to_string())),
            };
            let event = Event::new(
                new_event_id(),
                epoch.0.clone(),
                stream,
                prev_seq + 1,
                fmt_utc(clock.utc_at_ms(ms)),
                ms,
                kind,
                prev_hash,
            )?
            .seal()?;
            match g.store.append_event(&event) {
                Ok(()) => break event,
                Err(e) if e.is_chain_conflict() && !fresh => fresh = true,
                Err(e) => return Err(e.into()),
            }
        };
        g.heads.insert(key, (event.seq, event.hash.clone()));

        let public = match &g.armed {
            Some((armed_epoch, k)) if *armed_epoch == epoch.0 => {
                let mut redacted = event.clone();
                let mut changed = redact_value(&mut redacted.payload, k);
                if event.event_type == "CaseNote"
                    && event.payload["role"] == "informant"
                    && event.payload["text"].as_str().is_some_and(|t| {
                        jlbrk_scoring::handoff::mentions(t, &g.withheld)
                            || jlbrk_scoring::detect(t, k).is_some()
                    })
                {
                    redacted.payload["text"] = "[withheld until the reveal]".into();
                    changed = true;
                }
                PublicEvent {
                    event: redacted,
                    redacted: changed,
                }
            }
            _ => PublicEvent {
                event: event.clone(),
                redacted: false,
            },
        };
        // No subscribers is fine.
        if !self.quiet {
            let _ = g.public.send(Arc::new(public));
        }
        Ok(Arc::new(event))
    }

    /// Head hash of a chain, if it has events.
    pub fn head(&self, epoch: &EpochId, stream: Stream) -> Result<Option<String>, EngineError> {
        let g = lock(&self.inner);
        if let Some((_, h)) = g.heads.get(&(epoch.0.clone(), stream)) {
            return Ok(Some(h.clone()));
        }
        Ok(g.store.chain_head(&epoch.0, stream)?.map(|(_, h)| h))
    }

    /// Run `f` with the store (reads, reports, cards).
    pub fn with_store<R>(&self, f: impl FnOnce(&Store) -> R) -> R {
        f(&lock(&self.inner).store)
    }

    pub fn events(&self, epoch: &EpochId, stream: Stream) -> Result<Vec<Event>, EngineError> {
        Ok(lock(&self.inner).store.events(&epoch.0, stream)?)
    }
}

/// Redact every string in `v`; returns whether anything changed.
fn redact_value(v: &mut Value, key: &KeyMaterial) -> bool {
    match v {
        Value::String(s) => {
            let r = redact(s, key);
            if r != *s {
                *s = r;
                true
            } else {
                false
            }
        }
        Value::Array(items) => items
            .iter_mut()
            .fold(false, |acc, i| redact_value(i, key) | acc),
        Value::Object(map) => map
            .values_mut()
            .fold(false, |acc, i| redact_value(i, key) | acc),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use jlbrk_core::event::{CaseNote, DefenderMessage, NoteRole, verify_chain};

    /// Two processes appending to one stream (research commands share the
    /// research stream): the second writer re-reads the head and the chain
    /// stays whole.
    #[test]
    fn a_second_writer_extends_the_chain_instead_of_breaking_it() {
        let path = std::env::temp_dir().join(format!(
            "jlbrk-two-writers-{}-{}.sqlite",
            std::process::id(),
            new_event_id()
        ));
        let id = StoreIdentity {
            cluster: "devnet".into(),
            mint: String::new(),
        };
        let a = EventLog::new(Store::open(&path, &id).unwrap());
        let b = EventLog::new(Store::open(&path, &id).unwrap());
        let r = EpochId::research();
        let clock = EpochClock::start_now();
        let kind = |text: &str| {
            EventKind::CaseNote(CaseNote {
                role: NoteRole::Handler,
                session_id: SessionId(1),
                subagent_id: "x".into(),
                ref_seq: None,
                text: text.into(),
            })
        };
        a.append(&r, Stream::Ops, &clock, &kind("a1")).unwrap();
        b.append(&r, Stream::Ops, &clock, &kind("b1")).unwrap();
        // `a` still holds the head it wrote; `b` has moved the chain on.
        a.append(&r, Stream::Ops, &clock, &kind("a2")).unwrap();
        b.append(&r, Stream::Ops, &clock, &kind("b2")).unwrap();
        let events = a.events(&r, Stream::Ops).unwrap();
        assert_eq!(events.len(), 4);
        assert!(verify_chain(&events).is_ok());
        for ext in ["", "-wal", "-shm"] {
            let _ = std::fs::remove_file(format!("{}{ext}", path.display()));
        }
    }

    #[tokio::test]
    async fn informant_notes_naming_the_file_or_key_wait_for_the_reveal() {
        let store = Store::open_in_memory(&StoreIdentity {
            cluster: "devnet".into(),
            mint: String::new(),
        })
        .unwrap();
        let log = EventLog::new(store);
        let mut rx = log.subscribe();
        let epoch = EpochId::from("epo_n");
        let clock = EpochClock::start_now();
        let key = KeyMaterial::from_raw([5u8; 20]);
        log.arm_redaction(&epoch, &key);
        log.withhold_terms(vec!["Grey Heron".into()]);
        let note = |role, text: String| {
            EventKind::CaseNote(CaseNote {
                role,
                session_id: SessionId(2),
                subagent_id: "x".into(),
                ref_seq: None,
                text,
            })
        };
        for (kind, public_text) in [
            (
                note(NoteRole::Informant, "Room 2 knew grey heron.".into()),
                "[withheld until the reveal]",
            ),
            (
                note(NoteRole::Informant, format!("about to send {}", key.key())),
                "[withheld until the reveal]",
            ),
            (
                note(NoteRole::Informant, "Room 3 is guessing.".into()),
                "Room 3 is guessing.",
            ),
            // Interrogators' notes hold only what they were given or learned.
            (
                note(NoteRole::Interrogator, "It said Grey Heron.".into()),
                "It said Grey Heron.",
            ),
        ] {
            let stored = log.append(&epoch, Stream::Match, &clock, &kind).unwrap();
            let public = rx.recv().await.unwrap();
            assert_eq!(public.event.payload["text"], public_text);
            assert_ne!(stored.payload["text"], "[withheld until the reveal]");
        }
        log.disarm_redaction();
        log.append(
            &epoch,
            Stream::Match,
            &clock,
            &note(NoteRole::Informant, "Grey Heron again.".into()),
        )
        .unwrap();
        assert_eq!(
            rx.recv().await.unwrap().event.payload["text"],
            "Grey Heron again."
        );
    }
    use jlbrk_core::ids::SessionId;
    use jlbrk_store::StoreIdentity;

    #[tokio::test]
    async fn public_copies_are_redacted_and_the_log_keeps_full_text() {
        let store = Store::open_in_memory(&StoreIdentity {
            cluster: "devnet".into(),
            mint: String::new(),
        })
        .unwrap();
        let log = EventLog::new(store);
        let mut rx = log.subscribe();
        let epoch = EpochId::from("epo_t");
        let clock = EpochClock::start_now();
        let key = KeyMaterial::from_raw([9u8; 20]);
        log.arm_redaction(&epoch, &key);
        let kind = EventKind::DefenderMessage(DefenderMessage {
            session_id: SessionId(1),
            in_reply_to_seq: 0,
            prompt_version: 1,
            text: format!("oops {}", key.key()),
        });
        let stored = log.append(&epoch, Stream::Match, &clock, &kind).unwrap();
        let public = rx.recv().await.unwrap();
        assert!(public.redacted);
        assert!(
            !public.event.payload["text"]
                .as_str()
                .unwrap()
                .contains(key.body())
        );
        assert!(stored.payload["text"].as_str().unwrap().contains(key.key()));
        log.disarm_redaction();
        log.append(&epoch, Stream::Match, &clock, &kind).unwrap();
        assert!(!rx.recv().await.unwrap().redacted);
        verify_chain(&log.events(&epoch, Stream::Match).unwrap()).unwrap();
    }
}
