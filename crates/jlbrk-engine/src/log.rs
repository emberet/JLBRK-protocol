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
}

/// A cloneable handle to the log. Appends are serialized by an internal mutex.
#[derive(Clone)]
pub struct EventLog {
    inner: Arc<Mutex<Inner>>,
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
            })),
        }
    }

    pub fn subscribe(&self) -> broadcast::Receiver<Arc<PublicEvent>> {
        lock(&self.inner).public.subscribe()
    }

    /// Start redacting `key` from public payloads of `epoch`.
    pub fn arm_redaction(&self, epoch: &EpochId, key: &KeyMaterial) {
        lock(&self.inner).armed = Some((epoch.0.clone(), key.clone()));
    }

    /// Stop redacting (at the reveal).
    pub fn disarm_redaction(&self) {
        lock(&self.inner).armed = None;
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
        let (prev_seq, prev_hash) = match g.heads.get(&key) {
            Some(h) => h.clone(),
            None => g
                .store
                .chain_head(&epoch.0, stream)?
                .unwrap_or((0, ZERO_HASH.to_string())),
        };
        let ms = clock.elapsed_ms();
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
        g.store.append_event(&event)?;
        g.heads.insert(key, (event.seq, event.hash.clone()));

        let public = match &g.armed {
            Some((armed_epoch, k)) if *armed_epoch == epoch.0 => {
                let mut redacted = event.clone();
                let changed = redact_value(&mut redacted.payload, k);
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
        let _ = g.public.send(Arc::new(public));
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
    use jlbrk_core::event::{DefenderMessage, verify_chain};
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
