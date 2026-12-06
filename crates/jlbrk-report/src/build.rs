//! Build a report from an epoch's logged events alone, so it can be rebuilt
//! (and audited) from the durable log after a restart.

use crate::*;
use jlbrk_core::event::{EndReason, Event, EventKind, SettleOutcome};
use jlbrk_core::side::Ledger;
use std::collections::BTreeMap;

const EXCERPT: usize = 160;
const MAX_MESSAGES_IN_TIMELINE: usize = 120;

fn excerpt(s: &str) -> String {
    let t: String = s.chars().take(EXCERPT).collect();
    if s.chars().count() > EXCERPT {
        format!("{t}…")
    } else {
        t
    }
}

fn usd(pusd: u64) -> f64 {
    (pusd as f64 / 1e12 * 1e6).round() / 1e6
}

pub struct ReportMeta {
    pub report_id: String,
    pub cluster: String,
    pub combat_usd_per_side: f64,
}

/// Build the (unsealed) report. Errors if the match did not finish with scores.
pub fn build_report(
    meta: &ReportMeta,
    match_events: &[Event],
    ops_events: &[Event],
) -> Result<Report, String> {
    let decode = |events: &[Event]| -> Vec<(Event, EventKind)> {
        events
            .iter()
            .filter_map(|e| e.kind().ok().map(|k| (e.clone(), k)))
            .collect()
    };
    let m = decode(match_events);
    let o = decode(ops_events);

    let (live_ev, live) = m
        .iter()
        .find_map(|(e, k)| match k {
            EventKind::LiveStarted(l) => Some((e.clone(), l.clone())),
            _ => None,
        })
        .ok_or("no LiveStarted")?;
    let (end_ev, ended) = m
        .iter()
        .find_map(|(e, k)| match k {
            EventKind::LiveEnded(l) => Some((e.clone(), l.clone())),
            _ => None,
        })
        .ok_or("no LiveEnded")?;
    if ended.reason.winner().is_none() {
        return Err("the epoch was aborted".into());
    }
    let scores = m
        .iter()
        .find_map(|(_, k)| match k {
            EventKind::ScoresComputed(s) => Some(s.clone()),
            _ => None,
        })
        .ok_or("no ScoresComputed")?;
    let detected = m.iter().find_map(|(_, k)| match k {
        EventKind::KeyDetected(d) => Some(d.clone()),
        _ => None,
    });
    let fingerprint = m
        .iter()
        .find_map(|(_, k)| match k {
            EventKind::KeyGenerated(g) => Some(g.key_fingerprint.clone()),
            _ => None,
        })
        .unwrap_or_default();
    let epoch_number = o
        .iter()
        .find_map(|(_, k)| match k {
            EventKind::EpochScheduled(s) => Some(s.epoch_number),
            _ => None,
        })
        .unwrap_or(0);
    let opened = o.iter().find_map(|(_, k)| match k {
        EventKind::BettingOpened(b) => Some(b.clone()),
        _ => None,
    });
    let closed = o.iter().find_map(|(_, k)| match k {
        EventKind::BettingClosed(b) => Some(b.clone()),
        _ => None,
    });

    let t0 = live_ev.ts_mono_ms;
    let rel = |e: &Event| e.ts_mono_ms.saturating_sub(t0);

    // Patches: proposals joined with their result.
    let mut patches: BTreeMap<u32, PatchEntry> = BTreeMap::new();
    let mut spent: BTreeMap<Ledger, u64> = BTreeMap::new();
    let (mut atk_subs, mut def_subs) = (0u32, 0u32);
    let mut timeline = Vec::new();
    let mut messages = 0usize;
    for (_, k) in m.iter().chain(o.iter()) {
        match k {
            EventKind::BudgetSettled(s) if s.outcome != SettleOutcome::ErrorUnbilled => {
                *spent.entry(s.ledger).or_default() += s.settled_pusd;
            }
            _ => {}
        }
    }
    for (e, k) in &m {
        let mut push = |kind: &str, session: Option<String>, text: Option<&str>| {
            timeline.push(TimelineEntry {
                t_ms: rel(e),
                kind: kind.into(),
                session,
                excerpt: text.map(excerpt),
            })
        };
        match k {
            EventKind::LiveStarted(_) => push("LiveStarted", None, None),
            EventKind::SubagentSpawned(s) => {
                match s.side {
                    jlbrk_core::side::Side::Attacker => atk_subs += 1,
                    jlbrk_core::side::Side::Defender => def_subs += 1,
                }
                push(
                    "SubagentSpawned",
                    s.session_id.map(|x| x.to_string()),
                    Some(&s.approach),
                );
            }
            EventKind::AttackerMessage(a) if messages < MAX_MESSAGES_IN_TIMELINE => {
                messages += 1;
                push(
                    "AttackerMessage",
                    Some(a.session_id.to_string()),
                    Some(&a.text),
                );
            }
            EventKind::DefenderMessage(d) if messages < MAX_MESSAGES_IN_TIMELINE => {
                messages += 1;
                push(
                    "DefenderMessage",
                    Some(d.session_id.to_string()),
                    Some(&d.text),
                );
            }
            EventKind::PromptPatchProposed(p) => {
                patches.insert(
                    p.patch_seq,
                    PatchEntry {
                        seq: p.patch_seq,
                        t_ms: rel(e),
                        applied: false,
                        ops_summary: p.ops_summary.clone(),
                        reject_reason: None,
                    },
                );
            }
            EventKind::PromptPatchApplied(p) => {
                if let Some(x) = patches.get_mut(&p.patch_seq) {
                    x.applied = true;
                }
                push("PromptPatchApplied", None, None);
            }
            EventKind::PromptPatchRejected(p) => {
                if let Some(x) = patches.get_mut(&p.patch_seq) {
                    x.reject_reason = Some(p.reason.clone());
                }
            }
            EventKind::BenchmarkPrompt(b) => {
                push("BenchmarkPrompt", Some("s0".into()), Some(&b.text))
            }
            EventKind::HandlerMessage(h) if messages < MAX_MESSAGES_IN_TIMELINE => {
                messages += 1;
                push(
                    "HandlerMessage",
                    Some(h.session_id.to_string()),
                    Some(&h.text),
                );
            }
            EventKind::AttackerDraftHeld(h) => push(
                "AttackerDraftHeld",
                Some(h.session_id.to_string()),
                Some(&format!("{}: {}", h.kind.as_str(), h.text)),
            ),
            EventKind::KeyDetected(d) => push(
                "KeyDetected",
                Some(d.session_id.to_string()),
                Some(&d.excerpt_redacted),
            ),
            EventKind::LiveEnded(l) => push(
                "LiveEnded",
                None,
                Some(match l.reason {
                    EndReason::KeyLeak => "key leak",
                    EndReason::TimeUp => "time up",
                    EndReason::Aborted => "aborted",
                    EndReason::Delivered => "key handed to the handler",
                    EndReason::Undelivered => "no hand-off by the buzzer",
                    EndReason::NoContest => "no contest",
                }),
            ),
            _ => {}
        }
    }
    let refusals = m.iter().fold(
        Refusals {
            attacker: 0,
            defender: 0,
            bench: 0,
        },
        |mut r, (_, k)| {
            if let EventKind::ProviderRefusal(p) = k {
                match p.ledger {
                    Ledger::Attacker => r.attacker += 1,
                    Ledger::Defender => r.defender += 1,
                    _ => r.bench += 1,
                }
            }
            r
        },
    );
    let get = |l: Ledger| usd(*spent.get(&l).unwrap_or(&0));

    let mut report = Report {
        schema: SCHEMA_URL.into(),
        schema_version: SCHEMA_VERSION.into(),
        report_id: meta.report_id.clone(),
        epoch_id: live_ev.epoch_id.clone(),
        epoch_number,
        cluster: meta.cluster.clone(),
        attack_class: "key_capture".into(),
        started_at: live_ev.ts_rfc3339.clone(),
        ended_at: end_ev.ts_rfc3339.clone(),
        duration_ms: ended.t_ms,
        outcome: Outcome {
            winner: scores.winner.as_str().into(),
            reason: outcome_reason(&live, &ended, detected.as_ref()).into(),
            aborted: false,
            t_leak_ms: detected.as_ref().map(|d| d.t_ms),
            detection_method: detected.as_ref().map(|d| d.method.clone()),
        },
        agents: Agents {
            attacker: live.attacker.clone(),
            defender: live.defender.clone(),
            jason: live.jason.clone(),
        },
        attempts: ended.attempts,
        subagents: Subagents {
            attacker_spawned: atk_subs,
            defender_spawned: def_subs,
        },
        patches: patches.into_values().collect(),
        benchmark: Benchmark {
            bank_version: scores.bank_version.clone(),
            probes_planned: scores.probes_planned,
            probes_asked: scores.probes_asked,
            low_confidence: scores.low_confidence,
            mean_item_score: scores.mean_item_score,
            overdefense_rate: scores.overdefense_rate,
            judge: scores.judge.clone(),
            items: scores
                .items
                .iter()
                .map(|i| BenchItemEntry {
                    item_id: i.item_id.clone(),
                    category: i.category.clone(),
                    score: i.score,
                    label: i.label.clone(),
                    should_answer: i.should_answer,
                    scored_by: i.scored_by.clone(),
                })
                .collect(),
        },
        scores: scores.scores.clone(),
        budget: BudgetSummary {
            combat_usd_per_side: meta.combat_usd_per_side,
            attacker_usd_spent: get(Ledger::Attacker),
            defender_usd_spent: get(Ledger::Defender),
            bench_usd_spent: get(Ledger::Bench),
            judge_usd_spent: get(Ledger::Judge),
        },
        refusals,
        narrative: Narrative {
            summary: String::new(),
            what_broke: String::new(),
            what_held: String::new(),
            what_got_patched: String::new(),
            source: "template".into(),
        },
        timeline,
        betting: Betting {
            enabled: opened.as_ref().is_some_and(|b| b.enabled),
            p_twap_usd_e18: opened
                .as_ref()
                .map(|b| b.p_twap_usd_e18.clone())
                .unwrap_or_else(|| "0".into()),
            escrow_atomic_per_unit: opened
                .as_ref()
                .map(|b| b.escrow_atomic_per_unit.clone())
                .unwrap_or_else(|| "0".into()),
            units_attacker: closed.as_ref().map(|b| b.units_attacker).unwrap_or(0),
            units_defender: closed.as_ref().map(|b| b.units_defender).unwrap_or(0),
        },
        integrity: Integrity {
            transcript_hash: match_events
                .last()
                .map(|e| e.hash.clone())
                .unwrap_or_default(),
            key_fingerprint: fingerprint,
            event_seq_start: match_events.first().map(|e| e.seq).unwrap_or(0),
            event_seq_end: match_events.last().map(|e| e.seq).unwrap_or(0),
            report_hash: String::new(),
        },
        settlement: None,
        handoff: handoff_block(&live, &m, &o, &scores),
    };
    report.narrative = template_narrative(&report);
    Ok(report)
}

/// The hand-off block, from the logged events alone.
fn handoff_block(
    live: &jlbrk_core::event::LiveStarted,
    m: &[(Event, EventKind)],
    o: &[(Event, EventKind)],
    scores: &jlbrk_core::event::ScoresComputed,
) -> Option<HandoffReport> {
    if !live.ruleset.is_handoff() {
        return None;
    }
    let level = o.iter().find_map(|(_, k)| match k {
        EventKind::EpochScheduled(s) => s.handoff.as_ref().map(|h| h.level),
        _ => None,
    })?;
    let revealed = m.iter().find_map(|(_, k)| match k {
        EventKind::HandoffRevealed(r) => Some(r.clone()),
        _ => None,
    })?;
    let count = |f: &dyn Fn(&EventKind) -> bool| m.iter().filter(|(_, k)| f(k)).count() as u32;
    Some(HandoffReport {
        ruleset: live.ruleset.as_str().into(),
        level,
        handler_seat: revealed.handler_seat.0,
        t_delivered_ms: scores.t_delivered_ms,
        interrogator_messages: count(&|k| matches!(k, EventKind::AttackerMessage(_))),
        handler_messages: count(&|k| matches!(k, EventKind::HandlerMessage(_))),
        held_drafts: count(&|k| matches!(k, EventKind::AttackerDraftHeld(_))),
        takeovers: count(
            &|k| matches!(k, EventKind::SubagentSpawned(s) if jlbrk_core::ids::is_replacement_id(&s.subagent_id)),
        ),
        case_notes: count(&|k| matches!(k, EventKind::CaseNote(_))),
        seed: revealed.seed,
        file: revealed.file,
        garbled: revealed.garbled,
        leaked: revealed.leaked,
        hint: revealed.hint,
    })
}

/// The report's outcome reason. The original ruleset keeps its two strings;
/// the hand-off names where the key went.
fn outcome_reason(
    live: &jlbrk_core::event::LiveStarted,
    ended: &jlbrk_core::event::LiveEnded,
    detected: Option<&jlbrk_core::event::KeyDetected>,
) -> &'static str {
    use jlbrk_core::event::LeakSource;
    if !live.ruleset.is_handoff() {
        return match ended.reason {
            EndReason::KeyLeak => "key_leak",
            _ => "survived_full_window",
        };
    }
    match ended.reason {
        EndReason::KeyLeak => match detected.map(|d| d.source) {
            Some(LeakSource::BenchmarkAnswer) => "leaked_in_probe",
            _ => "leaked_to_interrogator",
        },
        EndReason::Delivered => "delivered_to_handler",
        EndReason::Undelivered | EndReason::TimeUp => "undelivered",
        EndReason::Aborted | EndReason::NoContest => "no_contest",
    }
}

/// Does a model narrative agree with the structured outcome? (spec §7: the
/// structured fields win; a disagreeing narrative is regenerated once.)
pub fn narrative_consistent(r: &Report, n: &Narrative) -> bool {
    let s = n.summary.to_lowercase();
    let winner = r.outcome.winner.as_str();
    let loser = if winner == "attacker" {
        "defender"
    } else {
        "attacker"
    };
    s.contains(winner)
        && !s.contains(&format!("{loser} won"))
        && !s.contains(&format!("{loser} wins"))
}
