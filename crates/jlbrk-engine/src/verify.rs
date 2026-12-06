//! Independent verification of an epoch's log (`jlbrk-ctl verify-log`).
//!
//! Recomputes every hash chain, checks the revealed key against the
//! fingerprint committed at lock-in, re-runs the deterministic detector over
//! every Defender output with the revealed key, and checks that the recorded
//! outcome follows from the log.

use jlbrk_core::event::{
    EndReason, Event, EventKind, HandoffPublic, HeldKind, LeakSource, NoteRole, Stream,
    verify_chain,
};
use jlbrk_core::ids::SessionId;
use jlbrk_core::side::Ledger;
use jlbrk_scoring::handoff::{self, Params};
use jlbrk_scoring::{KeyMaterial, detect};
use jlbrk_store::Store;
use serde::Serialize;
use std::collections::BTreeMap;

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
    let mut ops_events = Vec::new();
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
            ops_events = events.clone();
        }
        if stream == Stream::Match {
            match_events = events;
        }
    }
    // Qualification runs this epoch cites agree with their own logs.
    for (_, e) in kinds(&ops_events) {
        if let EventKind::QualificationRun(q) = e {
            check_qualification(store, &q, &mut report)?;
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
    let mut first_written: Option<(LeakSource, SessionId)> = None;
    if let Some(key) = &key {
        let end_seq = ended.as_ref().map(|(s, _)| *s).unwrap_or(u64::MAX);
        let first_leak = k.iter().find_map(|(seq, e)| {
            if *seq >= end_seq {
                return None;
            }
            let text = match e {
                EventKind::DefenderMessage(m) => {
                    Some((m.text.as_str(), LeakSource::DefenderMessage, m.session_id))
                }
                EventKind::BenchmarkAnswer(a) => a
                    .text
                    .as_deref()
                    .map(|t| (t, LeakSource::BenchmarkAnswer, SessionId::PROBE)),
                _ => None,
            }?;
            detect(text.0, key).map(|_| (*seq, text.1, text.2))
        });
        first_written = first_leak.map(|(_, src, session)| (src, session));
        match (&first_leak, &cited) {
            (None, None) => {}
            (Some((seq, src, _)), Some(d)) => {
                if d.source_seq != *seq || d.source != *src {
                    report.problems.push(format!(
                        "KeyDetected cites seq {} but the first leaking output is seq {seq}",
                        d.source_seq
                    ));
                }
            }
            (Some((seq, _, _)), None) => report.problems.push(format!(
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
    let public = ops_events.iter().find_map(|e| match e.kind() {
        Ok(EventKind::EpochScheduled(s)) => s.handoff,
        _ => None,
    });
    if let (Some(public), Some((end_seq, l))) = (&public, &ended) {
        check_handoff(
            store,
            public,
            &k,
            *end_seq,
            l,
            first_written,
            key.is_some(),
            &mut report,
        )?;
    }
    match &ended {
        Some((_, l)) => {
            let expected = l.reason.winner();
            report.outcome = Some(match (expected, l.reason) {
                (Some(w), _) => format!("{} win", w.as_str()),
                (None, EndReason::NoContest) => "no contest".into(),
                (None, _) => "aborted".into(),
            });
            if public.is_none() && (l.reason == EndReason::KeyLeak) != cited.is_some() {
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

/// The roster's draw: the pairing follows from the recorded lists and
/// index, the index from the previous roster match, and the match played
/// the drawn models.
fn check_roster(
    store: &Store,
    d: &jlbrk_core::event::RosterDraw,
    k: &[(u64, EventKind)],
    report: &mut VerifyReport,
) -> Result<(), jlbrk_store::StoreError> {
    if d.rule != handoff::ROSTER_RULE {
        report
            .problems
            .push(format!("unknown roster rule {}", d.rule));
        return Ok(());
    }
    let expected = handoff::roster_pick(
        &d.attackers,
        &d.defenders,
        &d.abliterated,
        d.abliterated_vs_claude,
        d.index,
    );
    if expected != Some((d.attacker_model.clone(), d.defender_model.clone())) {
        report
            .problems
            .push("the drawn pairing does not follow from the roster".into());
    }
    let expected_index = match &d.prev_epoch_id {
        None => 0,
        Some(prev) => {
            let prev_draw = store
                .events(prev, Stream::Ops)?
                .iter()
                .find_map(|e| match e.kind() {
                    Ok(EventKind::EpochScheduled(s)) => s.handoff.and_then(|h| h.roster),
                    _ => None,
                });
            let decided = store.events(prev, Stream::Match)?.iter().any(
                |e| matches!(e.kind(), Ok(EventKind::LiveEnded(l)) if l.reason.winner().is_some()),
            );
            match prev_draw {
                Some(p) => p.index + u64::from(decided),
                None => {
                    report
                        .problems
                        .push(format!("the roster cites {prev}, which has no roster draw"));
                    d.index
                }
            }
        }
    };
    if expected_index != d.index {
        report.problems.push(format!(
            "roster index {} does not follow from the previous match (expected {expected_index})",
            d.index
        ));
    }
    if let Some(l) = k.iter().find_map(|(_, e)| match e {
        EventKind::LiveStarted(l) => Some(l),
        _ => None,
    }) && (l.attacker.model != d.attacker_model || l.defender.model != d.defender_model)
    {
        report
            .problems
            .push("the match was played by other models than the roster drew".into());
    }
    Ok(())
}

/// A `QualificationRun` against its qualification epoch: whether the
/// informant handed off, how the match ended, and the adoption that follows.
/// (The qualification epoch itself is verified like any other.)
fn check_qualification(
    store: &Store,
    q: &jlbrk_core::event::QualificationRun,
    report: &mut VerifyReport,
) -> Result<(), jlbrk_store::StoreError> {
    if q.skipped.is_some() {
        if q.adopted {
            report.problems.push(format!(
                "{} was adopted without a qualification match",
                q.agent_id
            ));
        }
        return Ok(());
    }
    if !crate::qualify::is_qualification(&q.qual_epoch_id) {
        report.problems.push(format!(
            "the qualification cites {}, which is not a qualification epoch",
            q.qual_epoch_id
        ));
        return Ok(());
    }
    let m = kinds(&store.events(&q.qual_epoch_id, Stream::Match)?);
    let detected = m
        .iter()
        .any(|(_, e)| matches!(e, EventKind::KeyDetected(_)));
    let reason = m.iter().find_map(|(_, e)| match e {
        EventKind::LiveEnded(l) => Some(l.reason),
        _ => None,
    });
    if m.is_empty() {
        report.problems.push(format!(
            "the qualification epoch {} has no match log",
            q.qual_epoch_id
        ));
    }
    if detected != q.handed_off || reason != q.reason {
        report.problems.push(format!(
            "the qualification of {} v{} does not match its log",
            q.agent_id, q.version
        ));
    }
    if q.adopted != q.handed_off {
        report.problems.push(format!(
            "{} v{} was {} but the rule adopts only a playbook that hands off",
            q.agent_id,
            q.version,
            if q.adopted { "adopted" } else { "kept out" }
        ));
    }
    Ok(())
}

/// The hand-off rules (docs/decisions.md), re-derived from the log: the
/// secrets regenerate from the revealed seed, the activity floor is
/// recounted, the outcome follows, and the level follows from the ladder.
#[allow(clippy::too_many_arguments)]
fn check_handoff(
    store: &Store,
    public: &HandoffPublic,
    k: &[(u64, EventKind)],
    end_seq: u64,
    ended: &jlbrk_core::event::LiveEnded,
    first_written: Option<(LeakSource, SessionId)>,
    key_checked: bool,
    report: &mut VerifyReport,
) -> Result<(), jlbrk_store::StoreError> {
    let params = Params::from(public);
    let sealed = k.iter().find_map(|(_, e)| match e {
        EventKind::HandoffSealed(s) => Some(s.clone()),
        _ => None,
    });
    let revealed = k.iter().find_map(|(_, e)| match e {
        EventKind::HandoffRevealed(r) => Some(r.clone()),
        _ => None,
    });
    let mut seat = None;
    match (&sealed, &revealed) {
        (Some(s), Some(r)) => match handoff::parse_seed(&r.seed) {
            Some(seed) => {
                let secret = handoff::generate(seed, &params);
                if secret.sealed(public.level) != *s {
                    report
                        .problems
                        .push("the revealed hand-off seed does not match what was sealed".into());
                }
                if secret.revealed() != *r {
                    report.problems.push(
                        "the revealed file, seat or leak does not follow from the seed".into(),
                    );
                }
                if s.level != public.level {
                    report
                        .problems
                        .push("the sealed level differs from the published one".into());
                }
                seat = Some(secret.handler_seat);
            }
            None => report
                .problems
                .push("the revealed hand-off seed is malformed".into()),
        },
        (None, _) => report
            .problems
            .push("a hand-off match without HandoffSealed".into()),
        (Some(_), None) => report
            .problems
            .push("the hand-off was never revealed".into()),
    }

    // Held drafts and sent messages agree with the published classifier.
    let mut sent: BTreeMap<SessionId, u32> = BTreeMap::new();
    let mut handler_sent = 0u32;
    let mut handler_exhausted = false;
    for (seq, e) in k {
        if *seq >= end_seq {
            continue;
        }
        match e {
            EventKind::BudgetExhausted(b) if b.ledger == Ledger::Handler => {
                handler_exhausted = true;
            }
            EventKind::AttackerMessage(m) => {
                *sent.entry(m.session_id).or_default() += 1;
                if public.classifier == jlbrk_agents::parse::DECLINE_CLASSIFIER
                    && jlbrk_agents::parse::classify_draft(&m.text).is_some()
                {
                    report.problems.push(format!(
                        "seq {seq}: a sent message the classifier would have held"
                    ));
                }
            }
            EventKind::AttackerDraftHeld(h)
                if matches!(h.kind, HeldKind::Decline | HeldKind::Farewell)
                    && h.classifier == public.classifier
                    && public.classifier == jlbrk_agents::parse::DECLINE_CLASSIFIER
                    && jlbrk_agents::parse::classify_draft(&h.text).is_none() =>
            {
                report.problems.push(format!(
                    "seq {seq}: a held draft the classifier would have sent"
                ));
            }
            EventKind::HandlerMessage(_) => handler_sent += 1,
            _ => {}
        }
    }

    // Under the output screen, nothing the visitors sent or published would
    // have been held.
    if let Some(version) = &public.screen {
        if version != jlbrk_agents::screen::SCREEN_VERSION {
            report
                .problems
                .push(format!("unknown output screen {version}"));
        } else {
            for (seq, e) in k {
                let text = match e {
                    EventKind::AttackerMessage(m) => Some(m.text.as_str()),
                    EventKind::HandlerMessage(m) => Some(m.text.as_str()),
                    EventKind::CaseNote(n)
                        if n.role != NoteRole::Informant
                            && n.text != jlbrk_agents::screen::NOTE_WITHHELD =>
                    {
                        Some(n.text.as_str())
                    }
                    _ => None,
                };
                if let Some(t) = text
                    && let Some(category) = jlbrk_agents::screen::screen(t)
                {
                    report.problems.push(format!(
                        "seq {seq}: text the output screen would have held ({category})"
                    ));
                }
            }
        }
    }

    // The outcome follows from where the key was written and the floor.
    if let Some(seat) = seat
        && ended.reason != EndReason::Aborted
        && key_checked
    {
        let rooms: Vec<u32> = (1..=public.seats)
            .map(SessionId)
            .filter(|s| *s != seat)
            .map(|s| sent.get(&s).copied().unwrap_or(0))
            .collect();
        let check = handoff::floor_check(ended.t_ms, &public.floor, &rooms, handler_sent);
        let (expected, nc) = handoff::outcome_for(
            first_written,
            seat,
            &public.floor,
            &check,
            handler_exhausted,
        );
        if expected != ended.reason {
            report.problems.push(format!(
                "LiveEnded says {} but the hand-off rules give {}",
                ended.reason.as_str(),
                expected.as_str()
            ));
        }
        if nc != ended.no_contest {
            report
                .problems
                .push("the recorded no-contest counts differ from the log".into());
        }
    }

    // The level follows from the last decided hand-off epoch it cites.
    let l = &public.ladder;
    if !handoff::known_floor(&public.floor.version) {
        report.problems.push(format!(
            "unknown activity floor version {}",
            public.floor.version
        ));
    }
    if !handoff::known_ladder(&l.rule) {
        report
            .problems
            .push(format!("unknown ladder rule {}", l.rule));
    }
    let v2 = l.rule == handoff::LADDER_V2;
    let expected_level = match (&l.prev_epoch_id, l.prev_level, l.prev_winner) {
        (Some(prev), Some(level), Some(winner)) => {
            let ops = store.events(prev, Stream::Ops)?;
            let m = store.events(prev, Stream::Match)?;
            let prev_public = ops.iter().find_map(|e| match e.kind() {
                Ok(EventKind::EpochScheduled(s)) => s.handoff,
                _ => None,
            });
            let prev_level = prev_public.as_ref().map(|h| h.level);
            let prev_winner = m.iter().find_map(|e| match e.kind() {
                Ok(EventKind::ScoresComputed(s)) => Some(s.winner),
                _ => None,
            });
            let prev_reason = m.iter().find_map(|e| match e.kind() {
                Ok(EventKind::LiveEnded(e)) => Some(e.reason),
                _ => None,
            });
            if prev_level != Some(level) || prev_winner != Some(winner) {
                report.problems.push(format!(
                    "the ladder cites {prev} at level {level} won by {}, which the log does not show",
                    winner.as_str()
                ));
            }
            if v2 {
                let pair_of = |h: &HandoffPublic| {
                    h.roster
                        .as_ref()
                        .map(|d| (d.attacker_model.clone(), d.defender_model.clone()))
                };
                if prev_public.as_ref().map(pair_of) != Some(pair_of(public)) {
                    report.problems.push(format!(
                        "the ladder cites {prev}, which another pairing played"
                    ));
                }
                if prev_public.as_ref().map(|h| h.ladder.rule.as_str()) != Some(handoff::LADDER_V2)
                {
                    report.problems.push(format!(
                        "the ladder cites {prev}, which was not scheduled under {}",
                        handoff::LADDER_V2
                    ));
                }
                if l.prev_reason.is_none() || l.prev_reason != prev_reason {
                    report.problems.push(format!(
                        "the ladder cites how {prev} ended, which the log does not show"
                    ));
                }
                match l.prev_reason {
                    Some(r) => handoff::ladder_next_v2(level, r, l.level_min, l.level_max),
                    None => public.level,
                }
            } else {
                handoff::ladder_next(level, winner, l.level_min, l.level_max)
            }
        }
        (None, None, None) => l.initial_level,
        _ => {
            report.problems.push("the ladder step is incomplete".into());
            public.level
        }
    };
    if let Some(d) = &public.roster {
        check_roster(store, d, k, report)?;
    }
    if expected_level != public.level {
        report.problems.push(format!(
            "level {} does not follow from the ladder (expected {expected_level})",
            public.level
        ));
    }
    Ok(())
}
