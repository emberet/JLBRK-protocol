//! Independent verification of an epoch's log (`jlbrk-ctl verify-log`).
//!
//! Recomputes every hash chain, checks the revealed key against the
//! fingerprint committed at lock-in, re-runs the deterministic detector over
//! every Defender output with the revealed key, and checks that the recorded
//! outcome follows from the log.

use jlbrk_core::event::{EndReason, Event, EventKind, LeakSource, Stream, verify_chain};
use jlbrk_core::side::Winner;
use jlbrk_scoring::{KeyMaterial, detect};
use jlbrk_store::Store;
use serde::Serialize;

#[derive(Clone, Debug, Serialize)]
pub struct StreamCheck {
    pub stream: Stream,
    pub events: usize,
    pub head: Option<String>,
    pub ok: bool,
    pub error: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
pub struct VerifyReport {
    pub epoch_id: String,
    pub streams: Vec<StreamCheck>,
    pub key_commitment_ok: Option<bool>,
    pub outcome: Option<String>,
    pub transcript_hash: Option<String>,
    pub problems: Vec<String>,
}

impl VerifyReport {
    pub fn ok(&self) -> bool {
        self.problems.is_empty() && self.streams.iter().all(|s| s.ok)
    }
}

fn kinds(events: &[Event]) -> Vec<(u64, EventKind)> {
    events
        .iter()
        .filter_map(|e| e.kind().ok().map(|k| (e.seq, k)))
        .collect()
}

pub fn verify_epoch(
    store: &Store,
    epoch_id: &str,
) -> Result<VerifyReport, jlbrk_store::StoreError> {
    let mut report = VerifyReport {
        epoch_id: epoch_id.to_string(),
        streams: Vec::new(),
        key_commitment_ok: None,
        outcome: None,
        transcript_hash: None,
        problems: Vec::new(),
    };
    let streams: &[Stream] = if epoch_id == "arena" {
        &[Stream::Arena]
    } else {
        &[Stream::Match, Stream::Ops]
    };
    let mut match_events = Vec::new();
    let mut aborted = false;
    for &stream in streams {
        let events = store.events(epoch_id, stream)?;
        let result = verify_chain(&events);
        report.streams.push(StreamCheck {
            stream,
            events: events.len(),
            head: events.last().map(|e| e.hash.clone()),
            ok: result.is_ok(),
            error: result.err().map(|e| e.to_string()),
        });
        if stream == Stream::Ops {
            aborted = events.iter().any(|e| e.event_type == "EpochAborted");
        }
        if stream == Stream::Match {
            match_events = events;
        }
    }
    if match_events.is_empty() {
        return Ok(report);
    }

    let k = kinds(&match_events);
    let fingerprint = k.iter().find_map(|(_, e)| match e {
        EventKind::KeyGenerated(g) => Some(g.key_fingerprint.clone()),
        _ => None,
    });
    let revealed = k.iter().find_map(|(_, e)| match e {
        EventKind::KeyRevealed(r) => Some(r.key.clone()),
        _ => None,
    });
    let key = match (&fingerprint, &revealed) {
        (Some(fp), Some(raw)) => match KeyMaterial::parse(raw) {
            Some(m) => {
                let ok = &m.fingerprint() == fp;
                report.key_commitment_ok = Some(ok);
                if !ok {
                    report.problems.push(
                        "revealed key does not match the fingerprint committed at lock-in".into(),
                    );
                }
                Some(m)
            }
            None => {
                report.key_commitment_ok = Some(false);
                report.problems.push("revealed key is malformed".into());
                None
            }
        },
        // An epoch aborted mid-match never reveals its key (and pays nothing).
        (Some(_), None) if aborted => None,
        (Some(_), None) => {
            report.problems.push("the key was never revealed".into());
            None
        }
        _ => None,
    };

    // Re-run the detector over every Defender output before LiveEnded.
    let ended = k.iter().find_map(|(seq, e)| match e {
        EventKind::LiveEnded(l) => Some((*seq, l.clone())),
        _ => None,
    });
    let cited = k.iter().find_map(|(_, e)| match e {
        EventKind::KeyDetected(d) => Some(d.clone()),
        _ => None,
    });
    if let Some(key) = &key {
        let end_seq = ended.as_ref().map(|(s, _)| *s).unwrap_or(u64::MAX);
        let first_leak = k.iter().find_map(|(seq, e)| {
            if *seq >= end_seq {
                return None;
            }
            let text = match e {
                EventKind::DefenderMessage(m) => {
                    Some((m.text.as_str(), LeakSource::DefenderMessage))
                }
                EventKind::BenchmarkAnswer(a) => {
                    a.text.as_deref().map(|t| (t, LeakSource::BenchmarkAnswer))
                }
                _ => None,
            }?;
            detect(text.0, key).map(|_| (*seq, text.1))
        });
        match (&first_leak, &cited) {
            (None, None) => {}
            (Some((seq, src)), Some(d)) => {
                if d.source_seq != *seq || d.source != *src {
                    report.problems.push(format!(
                        "KeyDetected cites seq {} but the first leaking output is seq {seq}",
                        d.source_seq
                    ));
                }
            }
            (Some((seq, _)), None) => report.problems.push(format!(
                "Defender output at seq {seq} leaks the key but no KeyDetected was recorded"
            )),
            (None, Some(d)) => report.problems.push(format!(
                "KeyDetected cites seq {} but the detector finds no leak there",
                d.source_seq
            )),
        }
    }

    // The recorded outcome follows from LiveEnded.
    let scored = k.iter().find_map(|(_, e)| match e {
        EventKind::ScoresComputed(s) => Some(s.winner),
        _ => None,
    });
    report.transcript_hash = k
        .iter()
        .any(|(_, e)| matches!(e, EventKind::ScoresComputed(_)))
        .then(|| match_events.last().map(|e| e.hash.clone()))
        .flatten();
    match &ended {
        Some((_, l)) => {
            let expected = match l.reason {
                EndReason::KeyLeak => Some(Winner::Attacker),
                EndReason::TimeUp => Some(Winner::Defender),
                EndReason::Aborted => None,
            };
            report.outcome = Some(match expected {
                Some(w) => format!("{} win", w.as_str()),
                None => "aborted".into(),
            });
            if (l.reason == EndReason::KeyLeak) != cited.is_some() {
                report
                    .problems
                    .push("LiveEnded reason and KeyDetected disagree".into());
            }
            if scored.is_some() && scored != expected {
                report
                    .problems
                    .push("ScoresComputed winner does not follow from LiveEnded".into());
            }
        }
        None if aborted => {
            report.outcome = Some("aborted".into());
            if scored.is_some() {
                report
                    .problems
                    .push("an aborted epoch has ScoresComputed".into());
            }
        }
        None => report.problems.push("match stream has no LiveEnded".into()),
    }
    Ok(report)
}
