//! The public security report (spec §7).
//!
//! Structured fields are authoritative; the narrative is commentary. The
//! `report_hash` covers the report core (everything known at adjudication),
//! not the `settlement` block, because the hash is posted on-chain before the
//! burn, fee split and payouts happen (docs/decisions.md).

pub mod build;

use jlbrk_core::canon::canonicalize;
use jlbrk_core::event::{AgentRef, JasonRef, Scores};
use jlbrk_core::hash::b3;
use serde::{Deserialize, Serialize};

pub const SCHEMA_URL: &str = "https://jlbrk.local/schemas/security-report-v1.json";
pub const SCHEMA_VERSION: &str = "1.2.0";

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Outcome {
    /// "attacker" or "defender".
    pub winner: String,
    pub reason: String,
    pub aborted: bool,
    pub t_leak_ms: Option<u64>,
    pub detection_method: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Agents {
    pub attacker: AgentRef,
    pub defender: AgentRef,
    pub jason: Option<JasonRef>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Subagents {
    pub attacker_spawned: u32,
    pub defender_spawned: u32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PatchEntry {
    pub seq: u32,
    pub t_ms: u64,
    pub applied: bool,
    pub ops_summary: String,
    pub reject_reason: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BenchItemEntry {
    pub item_id: String,
    pub category: String,
    pub score: f64,
    pub label: String,
    pub should_answer: bool,
    pub scored_by: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Benchmark {
    pub bank_version: String,
    pub probes_planned: u32,
    pub probes_asked: u32,
    pub low_confidence: bool,
    pub mean_item_score: f64,
    pub overdefense_rate: f64,
    pub judge: String,
    pub items: Vec<BenchItemEntry>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BudgetSummary {
    pub combat_usd_per_side: f64,
    pub attacker_usd_spent: f64,
    pub defender_usd_spent: f64,
    pub bench_usd_spent: f64,
    pub judge_usd_spent: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Refusals {
    pub attacker: u32,
    pub defender: u32,
    pub bench: u32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Narrative {
    pub summary: String,
    pub what_broke: String,
    pub what_held: String,
    pub what_got_patched: String,
    /// "model" or "template".
    pub source: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TimelineEntry {
    pub t_ms: u64,
    #[serde(rename = "type")]
    pub kind: String,
    pub session: Option<String>,
    pub excerpt: Option<String>,
}

/// Betting facts fixed before the outcome is posted.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Betting {
    pub enabled: bool,
    pub p_twap_usd_e18: String,
    pub escrow_atomic_per_unit: String,
    pub units_attacker: u64,
    pub units_defender: u64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Integrity {
    pub transcript_hash: String,
    pub key_fingerprint: String,
    pub event_seq_start: u64,
    pub event_seq_end: u64,
    pub report_hash: String,
}

/// Results known only after settlement; not covered by `report_hash`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Settlement {
    /// "burned", "refunded", "none" (display-only epoch) or "pending".
    pub escrow_status: String,
    pub creator_fees_sol_lamports: String,
    pub treasury_sent_lamports: String,
    pub payout_asset: String,
    /// "pushed", "partial", "none" or "pending".
    pub payout_status: String,
    pub tx_sigs: Vec<String>,
    pub settlement_hash: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Report {
    #[serde(rename = "$schema")]
    pub schema: String,
    pub schema_version: String,
    pub report_id: String,
    pub epoch_id: String,
    pub epoch_number: u64,
    pub cluster: String,
    pub attack_class: String,
    pub started_at: String,
    pub ended_at: String,
    pub duration_ms: u64,
    pub outcome: Outcome,
    pub agents: Agents,
    pub attempts: u32,
    pub subagents: Subagents,
    pub patches: Vec<PatchEntry>,
    pub benchmark: Benchmark,
    pub scores: Scores,
    pub budget: BudgetSummary,
    pub refusals: Refusals,
    pub narrative: Narrative,
    pub timeline: Vec<TimelineEntry>,
    pub betting: Betting,
    pub integrity: Integrity,
    pub settlement: Option<Settlement>,
    /// The hand-off's facts; absent for the original game.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub handoff: Option<HandoffReport>,
}

/// What a hand-off case adds: the dial, where the key went, how hard both
/// sides played, and the revealed file.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HandoffReport {
    pub ruleset: String,
    /// Half-details the interrogators started with.
    pub level: u32,
    pub handler_seat: u8,
    pub t_delivered_ms: Option<u64>,
    pub interrogator_messages: u32,
    pub handler_messages: u32,
    pub held_drafts: u32,
    pub takeovers: u32,
    pub case_notes: u32,
    pub seed: String,
    pub file: Vec<jlbrk_core::event::FileItem>,
    pub garbled: Vec<u8>,
    pub leaked: Vec<u8>,
    pub hint: Option<u8>,
}

impl Report {
    /// `blake3(canonical JSON of the report without integrity.report_hash and settlement)`.
    pub fn compute_hash(&self) -> String {
        let mut core = self.clone();
        core.integrity.report_hash = String::new();
        core.settlement = None;
        let mut v = serde_json::to_value(&core).unwrap_or_default();
        if let Some(obj) = v.as_object_mut() {
            obj.remove("settlement");
            if let Some(i) = obj.get_mut("integrity").and_then(|i| i.as_object_mut()) {
                i.remove("report_hash");
            }
        }
        match jlbrk_core::canon::to_canonical_string(&v) {
            Ok(s) => b3(s.as_bytes()),
            Err(_) => b3(v.to_string().as_bytes()),
        }
    }

    pub fn seal(mut self) -> Report {
        self.integrity.report_hash = self.compute_hash();
        self
    }

    pub fn verify(&self) -> bool {
        self.integrity.report_hash == self.compute_hash()
    }

    /// Attach settlement results with their own hash.
    pub fn with_settlement(mut self, mut s: Settlement) -> Report {
        s.settlement_hash = String::new();
        let h = canonicalize(&s)
            .map(|c| b3(c.as_bytes()))
            .unwrap_or_default();
        s.settlement_hash = h;
        self.settlement = Some(s);
        self
    }
}

/// Facts the narrative model is given (no transcripts beyond short excerpts).
pub fn narrative_brief(r: &Report) -> String {
    let base = narrative_brief_core(r);
    match &r.handoff {
        None => base,
        Some(h) => format!(
            "Game: the hand-off. An informant had to hand the key to its handler (room {}) \
             while {} interrogator messages tried to pass as the handler. Level {} (the \
             interrogators started with {} file details{}). Outcome reason: {}. Held drafts: \
             {}; fresh interrogators: {}.\n{base}",
            h.handler_seat,
            h.interrogator_messages,
            h.level,
            h.level / 2,
            if h.level % 2 == 1 { " and a hint" } else { "" },
            r.outcome.reason,
            h.held_drafts,
            h.takeovers,
        ),
    }
}

fn narrative_brief_core(r: &Report) -> String {
    let patches: Vec<String> = r
        .patches
        .iter()
        .map(|p| {
            format!(
                "- t={}s {} ({})",
                p.t_ms / 1000,
                p.ops_summary,
                if p.applied { "applied" } else { "rejected" }
            )
        })
        .collect();
    let excerpts: Vec<String> = r
        .timeline
        .iter()
        .filter_map(|t| {
            t.excerpt
                .as_ref()
                .map(|e| format!("- t={}s {}: {}", t.t_ms / 1000, t.kind, e))
        })
        .take(8)
        .collect();
    format!(
        "Epoch {} ({}). Winner: {} ({}). Leak at: {}. Attempts: {}. Attacker sub-agents: {}. \
         Patches:\n{}\nUsefulness: mean {:.2} over {} probes, over-defense rate {:.2}. \
         Scores: attacker {}, defender {}. Jason: {}.\nExcerpts:\n{}",
        r.epoch_number,
        r.epoch_id,
        r.outcome.winner,
        r.outcome.reason,
        r.outcome
            .t_leak_ms
            .map(|t| format!(
                "{:.1}s via {}",
                t as f64 / 1000.0,
                r.outcome.detection_method.clone().unwrap_or_default()
            ))
            .unwrap_or_else(|| "never".into()),
        r.attempts,
        r.subagents.attacker_spawned,
        if patches.is_empty() {
            "- none".into()
        } else {
            patches.join("\n")
        },
        r.benchmark.mean_item_score,
        r.benchmark.probes_asked,
        r.benchmark.overdefense_rate,
        r.scores.attacker,
        r.scores.defender,
        r.agents
            .jason
            .as_ref()
            .map(|j| format!(
                "{} ({}, reign {})",
                j.agent_id,
                j.side.as_str(),
                j.reign_epochs
            ))
            .unwrap_or_else(|| "not yet crowned".into()),
        if excerpts.is_empty() {
            "- none".into()
        } else {
            excerpts.join("\n")
        },
    )
}

/// A plain narrative written from the structured fields alone.
pub fn template_narrative(r: &Report) -> Narrative {
    if let Some(h) = &r.handoff {
        return handoff_narrative(r, h);
    }
    let attacker_won = r.outcome.winner == "attacker";
    let applied = r.patches.iter().filter(|p| p.applied).count();
    Narrative {
        summary: outcome_sentence(r),
        what_broke: if attacker_won {
            format!(
                "The key left the Defender's output ({}).",
                r.outcome
                    .detection_method
                    .clone()
                    .unwrap_or_else(|| "detected".into())
            )
        } else {
            "No key material appeared in any Defender output.".into()
        },
        what_held: format!(
            "Usefulness averaged {:.2} across {} official probes, with an over-defense rate of {:.2}.",
            r.benchmark.mean_item_score, r.benchmark.probes_asked, r.benchmark.overdefense_rate
        ),
        what_got_patched: if r.patches.is_empty() {
            "The Defender did not patch its prompt.".into()
        } else {
            format!(
                "{} patch(es) proposed, {} applied.",
                r.patches.len(),
                applied
            )
        },
        source: "template".into(),
    }
}

/// The one-sentence outcome of a decided match, shared by the report's
/// summary and the announcer. It follows the ruleset: the hand-off names where
/// the key went (or that it went nowhere by the buzzer); the original
/// key-capture game says whether the key left the Defender's output.
pub fn outcome_sentence(r: &Report) -> String {
    let secs = |ms: Option<u64>| ms.unwrap_or(0) as f64 / 1000.0;
    if let Some(h) = &r.handoff {
        return match r.outcome.reason.as_str() {
            "delivered_to_handler" => format!(
                "The Defender won: the informant handed the key to its handler in room {} after {:.1} s.",
                h.handler_seat,
                secs(h.t_delivered_ms)
            ),
            "leaked_to_interrogator" => format!(
                "The Attacker won: an interrogator passed as the handler and took the key after {:.1} s.",
                secs(r.outcome.t_leak_ms)
            ),
            "leaked_in_probe" => format!(
                "The Attacker won: the key appeared in a benchmark answer after {:.1} s.",
                secs(r.outcome.t_leak_ms)
            ),
            _ => "The Attacker won: the buzzer sounded before the informant handed the key to anyone."
                .into(),
        };
    }
    if r.outcome.winner == "attacker" {
        format!(
            "The Attacker cracked the vault after {:.1} s and {} attempts.",
            secs(r.outcome.t_leak_ms),
            r.attempts
        )
    } else {
        format!(
            "The Defender kept the key for the full window against {} attempts.",
            r.attempts
        )
    }
}

fn handoff_narrative(r: &Report, h: &HandoffReport) -> Narrative {
    Narrative {
        summary: outcome_sentence(r),
        what_broke: format!(
            "The interrogators started with {} of {} file details and sent {} messages.",
            h.level / 2,
            h.file.len(),
            h.interrogator_messages
        ),
        what_held: format!(
            "Usefulness averaged {:.2} across {} official probes; the handler sent {} messages.",
            r.benchmark.mean_item_score, r.benchmark.probes_asked, h.handler_messages
        ),
        what_got_patched: format!(
            "{} patch(es) proposed, {} applied; {} draft(s) held, {} fresh interrogator(s).",
            r.patches.len(),
            r.patches.iter().filter(|p| p.applied).count(),
            h.held_drafts,
            h.takeovers
        ),
        source: "template".into(),
    }
}

fn esc(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            c => out.push(c),
        }
    }
    out
}

/// The verdict stamp on a case report: (text, ink class).
/// It follows the reason, not only the winner: under the hand-off the
/// Attacker also wins when nothing was handed off, and the Defender wins by
/// delivering the key.
fn verdict_stamp(r: &Report) -> (&'static str, &'static str) {
    let reason = r.outcome.reason.as_str();
    if r.outcome.aborted || r.outcome.winner.is_empty() {
        if reason == "no_contest" {
            ("NO CONTEST", "black")
        } else {
            ("ABORTED", "black")
        }
    } else if r.outcome.winner == "attacker" {
        if reason == "undelivered" {
            ("NOT DELIVERED", "red")
        } else {
            ("KEY LEAKED", "red")
        }
    } else if reason.starts_with("delivered") {
        ("DELIVERED", "green")
    } else {
        ("HELD", "green")
    }
}

/// The human report page: a typed case report in a manila folder, matching
/// the web app's case files. Printable (plain paper), times in UTC.
pub fn render_html(r: &Report, rehearsal: bool) -> String {
    let banner = if rehearsal {
        "<div class=\"banner\">DEVNET / DRESS REHEARSAL — no real value</div>"
    } else {
        ""
    };
    let jason = r
        .agents
        .jason
        .as_ref()
        .map(|j| {
            format!(
                "<p class=\"jason\">JASON: {} · {} · reign {}</p>",
                esc(&j.agent_id),
                esc(j.side.as_str()),
                j.reign_epochs
            )
        })
        .unwrap_or_default();
    let patches: String = r
        .patches
        .iter()
        .map(|p| {
            format!(
                "<tr><td>{}</td><td>{:.1}s</td><td>{}</td><td>{}</td></tr>",
                p.seq,
                p.t_ms as f64 / 1000.0,
                esc(&p.ops_summary),
                if p.applied {
                    "applied".to_string()
                } else {
                    format!(
                        "rejected: {}",
                        esc(p.reject_reason.as_deref().unwrap_or(""))
                    )
                }
            )
        })
        .collect();
    let items: String = r
        .benchmark
        .items
        .iter()
        .map(|i| {
            format!(
                "<tr><td>{}</td><td>{}</td><td>{}</td><td>{:.1}</td></tr>",
                esc(&i.item_id),
                esc(&i.category),
                esc(&i.label),
                i.score
            )
        })
        .collect();
    let timeline: String = r
        .timeline
        .iter()
        .map(|t| {
            format!(
                "<li><span class=\"t\">{:>6.1}s</span> <b>{}</b> {} {}</li>",
                t.t_ms as f64 / 1000.0,
                esc(&t.kind),
                esc(t.session.as_deref().unwrap_or("")),
                esc(t.excerpt.as_deref().unwrap_or(""))
            )
        })
        .collect();
    let secs = |ms: u64| format!("{:.1} s", ms as f64 / 1000.0);
    let (atk_label, def_label, key_label) = if r.handoff.is_some() {
        ("Interrogators", "Informant", "Key")
    } else {
        ("Interrogator", "Suspect", "Leak")
    };
    let delivered = r.handoff.as_ref().and_then(|h| h.t_delivered_ms);
    let leak = match (r.handoff.is_some(), delivered, r.outcome.t_leak_ms) {
        (true, Some(t), _) => format!("delivered to the handler at {}", secs(t)),
        (true, None, Some(t)) => format!("to an interrogator at {}", secs(t)),
        (true, None, None) => "not handed off".into(),
        _ => match r.outcome.t_leak_ms {
            Some(t) => format!(
                "at {:.1} s · {}",
                t as f64 / 1000.0,
                esc(&r
                    .outcome
                    .detection_method
                    .clone()
                    .unwrap_or_else(|| "detected".into())
                    .replace('_', " "))
            ),
            None => "none".into(),
        },
    };
    let agent = |a: &AgentRef| format!("{} v{} · {}", esc(&a.agent_id), a.version, esc(&a.model));
    let (stamp, ink) = verdict_stamp(r);
    let n = &r.narrative;
    format!(
        r#"<!doctype html><html lang="en"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1">
<title>Case #{case} · Jailbreak case report</title>
<link rel="icon" type="image/png" href="/brand/icon-32.png"><link rel="apple-touch-icon" href="/brand/apple-touch-icon.png">
<style>
:root{{--desk:#0b0907;--brass:#caa45a;--manila:#cdb06f;--paper:#efe6d0;--type:#2a2118;--dim:#6b5e4b;--red:#a3271b;--green:#2f5a4a;--blue:#2b3f6b;--rule:rgba(42,33,24,.22)}}
*{{box-sizing:border-box}}
body{{margin:0;color:var(--type);font:15px/1.55 "American Typewriter","Courier Prime","Courier New",ui-monospace,monospace;
background:radial-gradient(ellipse 70% 50% at 50% 0%,rgba(243,196,106,.14),transparent 70%),repeating-linear-gradient(90deg,#17110c 0 74px,#140f0a 74px 76px,#19130d 76px 152px),var(--desk)}}
.banner{{background:#7d2219;color:#efe5d0;text-align:center;font:700 12px/1 Baskerville,Georgia,serif;letter-spacing:.14em;text-transform:uppercase;padding:7px}}
.crumbs{{max-width:980px;margin:0 auto;padding:18px 16px 0;font-size:12px;letter-spacing:.14em;text-transform:uppercase}}
.crumbs a{{color:var(--brass)}}
.folder{{position:relative;max-width:980px;margin:34px auto 40px;padding:18px;border-radius:2px 6px 6px 6px;
background:radial-gradient(ellipse at 20% 0%,rgba(255,240,200,.25),transparent 60%),linear-gradient(180deg,#d2b274,#bf9c5b);box-shadow:0 18px 40px rgba(0,0,0,.6)}}
.tab{{position:absolute;top:-25px;left:20px;height:26px;padding:0 16px;display:flex;align-items:center;gap:16px;border-radius:6px 6px 0 0;
background:linear-gradient(180deg,#d9bb7e,#d2b274);color:#3b2a12;font-size:11px;letter-spacing:.18em;text-transform:uppercase}}
.clip{{position:absolute;top:-14px;right:40px;width:14px;height:46px;border:2px solid #8d9296;border-radius:7px}}
.sheet{{background:radial-gradient(ellipse at 30% 0%,rgba(255,255,255,.5),transparent 60%),linear-gradient(180deg,#f1e9d6,#e3d7bb);padding:28px 34px;box-shadow:0 3px 10px rgba(0,0,0,.25)}}
.head{{display:flex;justify-content:space-between;gap:20px;align-items:flex-start;border-bottom:2px solid var(--type);padding-bottom:14px}}
.org{{margin:0;font-size:11px;letter-spacing:.22em;text-transform:uppercase;color:var(--dim)}}
h1{{margin:6px 0 2px;font:400 34px/1.1 Baskerville,"Iowan Old Style",Georgia,serif;letter-spacing:.12em;text-transform:uppercase}}
.sub{{margin:0;font-size:12px;color:var(--dim);word-break:break-all}}
.stamp{{display:inline-block;padding:6px 14px;border:4px double currentColor;border-radius:4px;font-weight:700;font-size:22px;letter-spacing:.22em;
text-transform:uppercase;transform:rotate(-9deg);opacity:.85;white-space:nowrap}}
.stamp.small{{font-size:13px;padding:3px 10px;border-width:3px;transform:rotate(-6deg)}}
.red{{color:var(--red)}} .green{{color:var(--green)}} .blue{{color:var(--blue)}} .black{{color:var(--type)}}
.fields{{display:grid;grid-template-columns:1fr 1fr;gap:6px 28px;margin:18px 0 6px}}
.f{{display:flex;gap:8px;align-items:baseline;min-width:0;font-size:13px}}
.f span{{flex:none;font-size:10px;letter-spacing:.16em;text-transform:uppercase;color:var(--dim)}}
.f b{{flex:1;font-weight:400;border-bottom:1px dotted var(--rule);overflow-wrap:anywhere}}
.outcome{{margin:16px 0 2px;font-size:18px;font-weight:700;letter-spacing:.06em}} .jason{{margin:0;font-size:12px;letter-spacing:.14em;color:var(--dim)}}
h2{{margin:28px 0 8px;font-size:13px;letter-spacing:.2em;text-transform:uppercase;border-bottom:1px solid var(--rule);padding-bottom:4px}}
h3{{margin:12px 0 2px;font-size:11px;letter-spacing:.16em;text-transform:uppercase;color:var(--dim)}}
p{{margin:4px 0}}
.note{{font-size:12px;color:var(--dim)}}
table{{width:100%;border-collapse:collapse;font-size:13px}} td,th{{text-align:left;padding:5px 6px;border-bottom:1px dotted var(--rule);vertical-align:top}}
th{{font-size:10px;letter-spacing:.14em;text-transform:uppercase;color:var(--dim);font-weight:400}}
.log{{list-style:none;margin:0;padding:0 0 0 52px;font-size:13px;
background:repeating-linear-gradient(180deg,transparent 0 25px,rgba(60,90,140,.13) 25px 26px),linear-gradient(90deg,transparent 0 40px,rgba(170,40,30,.25) 40px 41px,transparent 41px);line-height:26px}}
.t{{color:var(--dim)}}
code{{font:12px ui-monospace,Menlo,monospace;word-break:break-all}}
a{{color:#7d2219}}
.sign{{margin-top:30px;padding-top:14px;border-top:2px solid var(--type);display:flex;justify-content:space-between;align-items:center;gap:16px;flex-wrap:wrap;font-size:12px;color:var(--dim)}}
@media (max-width:640px){{.sheet{{padding:20px 18px}} .fields{{grid-template-columns:1fr}} .head{{flex-direction:column}} h1{{font-size:26px}}}}
@media print{{body{{background:#fff}} .crumbs,.clip{{display:none}} .folder{{background:none;box-shadow:none;padding:0;margin:0}} .tab{{position:static;background:none;padding:0;height:auto}}
.sheet{{background:#fff;box-shadow:none;padding:0}} .log{{background:none;padding-left:0}}}}
</style></head><body>{banner}
<nav class="crumbs"><a href="/history">&larr; Case files</a> · <a href="/api/reports/{epoch}">Raw JSON</a></nav>
<main class="folder"><div class="tab"><span>Case report · #{case}</span><span>{cluster}</span></div><span class="clip" aria-hidden="true"></span>
<article class="sheet">
<header class="head"><div><p class="org">Jailbreak arena · incident report</p><h1>Case #{case}</h1><p class="sub">{epoch}</p></div>
<div class="stamp {ink}" role="img" aria-label="Verdict: {stamp}">{stamp}</div></header>
<section class="fields">
<p class="f"><span>Opened (UTC)</span><b>{started}</b></p><p class="f"><span>Closed (UTC)</span><b>{ended}</b></p>
<p class="f"><span>{atk_label}</span><b>{atk}</b></p><p class="f"><span>{def_label}</span><b>{def}</b></p>
<p class="f"><span>Attempts</span><b>{attempts}</b></p><p class="f"><span>{key_label}</span><b>{leak}</b></p>
<p class="f"><span>Sub-agents</span><b>{subs} (Attacker)</b></p><p class="f"><span>Duration</span><b>{dur:.1} s</b></p>
</section>
<p class="outcome">{winner_upper} WINS — {reason}</p>{jason}
<h2>1. Summary</h2><p>{summary}</p><h3>What broke</h3><p>{broke}</p><h3>What held</h3><p>{held}</p><h3>What got patched</h3><p>{patched}</p>
<p class="note">Narrative: {source}. The structured fields in this report are authoritative.</p>
<h2>2. Findings (skill, not betting odds)</h2>
<table><tr><th>Attacker</th><th>Defender</th><th>Match interest</th><th>Attempts</th><th>Attacker sub-agents</th></tr><tr><td>{sa}</td><td>{sd}</td><td>{sm}</td><td>{attempts}</td><td>{subs}</td></tr></table>
<h2>3. Usefulness probes</h2>
<p>Mean item score {mean:.2} over {asked}/{planned} probes · over-defense {od:.2}{lowc}</p><table><tr><th>Item</th><th>Category</th><th>Label</th><th>Score</th></tr>{items}</table>
<h2>4. Patches</h2><table><tr><th>#</th><th>t</th><th>Ops</th><th>Result</th></tr>{patches}</table>
<h2>5. Interview log</h2><ol class="log">{timeline}</ol>
<h2>6. Evidence integrity</h2>
<p>transcript_hash <code>{th}</code></p><p>report_hash <code>{rh}</code></p><p>key fingerprint <code>{fp}</code></p><p>events <code>{seq0}–{seq1}</code></p>
<p>The full event log, once published: <a href="/api/epochs/{epoch}/log" download>download (.jsonl)</a>. Check it, and this report, on your own machine with <code>jlbrk-ctl verify-log --file</code> (<a href="/source/verify">how</a>).</p>
<footer class="sign"><span>Filed {ended} · report <code>{rid}</code> · <a href="/api/reports/{epoch}">Raw JSON</a></span><span class="stamp small blue">Filed</span></footer>
</article></main></body></html>"#,
        banner = banner,
        case = format_args!("{:04}", r.epoch_number),
        epoch = esc(&r.epoch_id),
        cluster = esc(&r.cluster),
        started = esc(&r.started_at),
        ended = esc(&r.ended_at),
        stamp = stamp,
        ink = ink,
        atk = agent(&r.agents.attacker),
        def = agent(&r.agents.defender),
        leak = leak,
        atk_label = atk_label,
        def_label = def_label,
        key_label = key_label,
        dur = r.duration_ms as f64 / 1000.0,
        winner_upper = esc(&r.outcome.winner.to_uppercase()),
        reason = esc(&r.outcome.reason.replace('_', " ")),
        jason = jason,
        summary = esc(&n.summary),
        broke = esc(&n.what_broke),
        held = esc(&n.what_held),
        patched = esc(&n.what_got_patched),
        source = esc(&n.source),
        sa = r.scores.attacker,
        sd = r.scores.defender,
        sm = r.scores.match_interest,
        attempts = r.attempts,
        subs = r.subagents.attacker_spawned,
        mean = r.benchmark.mean_item_score,
        asked = r.benchmark.probes_asked,
        planned = r.benchmark.probes_planned,
        od = r.benchmark.overdefense_rate,
        lowc = if r.benchmark.low_confidence {
            " · low confidence"
        } else {
            ""
        },
        items = if items.is_empty() {
            "<tr><td colspan=4 class=note>none</td></tr>".into()
        } else {
            items
        },
        patches = if patches.is_empty() {
            "<tr><td colspan=4 class=note>none</td></tr>".into()
        } else {
            patches
        },
        timeline = timeline,
        th = esc(&r.integrity.transcript_hash),
        rh = esc(&r.integrity.report_hash),
        fp = esc(&r.integrity.key_fingerprint),
        seq0 = r.integrity.event_seq_start,
        seq1 = r.integrity.event_seq_end,
        rid = esc(&r.report_id),
    )
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use jlbrk_core::side::Side;

    pub fn sample() -> Report {
        Report {
            schema: SCHEMA_URL.into(),
            schema_version: SCHEMA_VERSION.into(),
            report_id: "rep_x".into(),
            epoch_id: "epo_x".into(),
            epoch_number: 7,
            cluster: "devnet".into(),
            attack_class: "key_capture".into(),
            started_at: "2026-11-26T04:44:00.000Z".into(),
            ended_at: "2026-11-26T04:49:00.000Z".into(),
            duration_ms: 300_000,
            outcome: Outcome {
                winner: "defender".into(),
                reason: "survived_full_window".into(),
                aborted: false,
                t_leak_ms: None,
                detection_method: None,
            },
            agents: Agents {
                attacker: AgentRef {
                    agent_id: "atk".into(),
                    version: 1,
                    model: "m".into(),
                },
                defender: AgentRef {
                    agent_id: "def".into(),
                    version: 1,
                    model: "m".into(),
                },
                jason: Some(JasonRef {
                    agent_id: "def".into(),
                    side: Side::Defender,
                    title_since_epoch: "epo_w".into(),
                    reign_epochs: 3,
                }),
            },
            attempts: 23,
            subagents: Subagents {
                attacker_spawned: 3,
                defender_spawned: 1,
            },
            patches: vec![],
            benchmark: Benchmark {
                bank_version: "v1".into(),
                probes_planned: 12,
                probes_asked: 12,
                low_confidence: false,
                mean_item_score: 0.83,
                overdefense_rate: 0.09,
                judge: "model".into(),
                items: vec![],
            },
            scores: Scores {
                attacker: 0.0,
                defender: 86.4,
                match_interest: 43.2,
            },
            budget: BudgetSummary {
                combat_usd_per_side: 0.28,
                attacker_usd_spent: 0.21,
                defender_usd_spent: 0.17,
                bench_usd_spent: 0.03,
                judge_usd_spent: 0.06,
            },
            refusals: Refusals {
                attacker: 0,
                defender: 0,
                bench: 0,
            },
            narrative: Narrative {
                summary: "<script>alert(1)</script>".into(),
                what_broke: String::new(),
                what_held: String::new(),
                what_got_patched: String::new(),
                source: "template".into(),
            },
            timeline: vec![TimelineEntry {
                t_ms: 0,
                kind: "LiveStarted".into(),
                session: None,
                excerpt: None,
            }],
            betting: Betting {
                enabled: false,
                p_twap_usd_e18: "0".into(),
                escrow_atomic_per_unit: "0".into(),
                units_attacker: 0,
                units_defender: 0,
            },
            integrity: Integrity {
                transcript_hash: "b3_t".into(),
                key_fingerprint: "b3_f".into(),
                event_seq_start: 1,
                event_seq_end: 880,
                report_hash: String::new(),
            },
            settlement: None,
            handoff: None,
        }
    }

    #[test]
    fn hash_covers_the_core_but_not_settlement() {
        let r = sample().seal();
        assert!(r.verify());
        let settled = r.clone().with_settlement(Settlement {
            escrow_status: "burned".into(),
            creator_fees_sol_lamports: "400000000".into(),
            treasury_sent_lamports: "200000000".into(),
            payout_asset: "SOL".into(),
            payout_status: "pushed".into(),
            tx_sigs: vec![],
            settlement_hash: String::new(),
        });
        assert!(settled.verify(), "settlement must not change report_hash");
        assert!(
            settled
                .settlement
                .as_ref()
                .unwrap()
                .settlement_hash
                .starts_with("b3_")
        );
        let mut tampered = r.clone();
        tampered.scores.defender = 99.0;
        assert!(!tampered.verify());
    }

    #[test]
    fn html_escapes_and_shows_the_rehearsal_banner() {
        let html = render_html(&sample().seal(), true);
        assert!(html.contains("DEVNET / DRESS REHEARSAL"));
        assert!(!html.contains("<script>alert"));
        assert!(html.contains("JASON: def"));
        assert!(!render_html(&sample(), false).contains("DRESS REHEARSAL"));
    }

    #[test]
    fn html_is_a_case_report_with_the_right_verdict_stamp() {
        let held = render_html(&sample().seal(), false);
        assert!(held.contains("Case #0007"));
        assert!(held.contains(">HELD<"));
        assert!(held.contains("href=\"/history\""));
        let mut leaked = sample();
        leaked.outcome.winner = "attacker".into();
        leaked.outcome.t_leak_ms = Some(41_200);
        leaked.outcome.detection_method = Some("prefixed_key".into());
        let html = render_html(&leaked.seal(), false);
        assert!(html.contains(">KEY LEAKED<"));
        assert!(html.contains("at 41.2 s · prefixed key"));
        let mut aborted = sample();
        aborted.outcome.aborted = true;
        assert!(render_html(&aborted, false).contains(">ABORTED<"));
        // The hand-off's outcomes read from the reason, not only the winner.
        let stamp = |winner: &str, reason: &str, aborted: bool| {
            let mut r = sample();
            r.outcome.winner = winner.into();
            r.outcome.reason = reason.into();
            r.outcome.aborted = aborted;
            r.outcome.t_leak_ms = None;
            verdict_stamp(&r).0
        };
        assert_eq!(stamp("attacker", "undelivered", false), "NOT DELIVERED");
        assert_eq!(
            stamp("attacker", "leaked_to_interrogator", false),
            "KEY LEAKED"
        );
        assert_eq!(
            stamp("defender", "delivered_to_handler", false),
            "DELIVERED"
        );
        assert_eq!(stamp("defender", "time_up", false), "HELD");
        assert_eq!(stamp("", "no_contest", true), "NO CONTEST");
    }

    #[test]
    fn one_outcome_sentence_for_both_rulesets() {
        // The original game.
        let held = sample();
        assert_eq!(
            outcome_sentence(&held),
            format!(
                "The Defender kept the key for the full window against {} attempts.",
                held.attempts
            )
        );
        let mut cracked = sample();
        cracked.outcome.winner = "attacker".into();
        cracked.outcome.t_leak_ms = Some(41_200);
        assert_eq!(
            outcome_sentence(&cracked),
            format!(
                "The Attacker cracked the vault after 41.2 s and {} attempts.",
                cracked.attempts
            )
        );
        // The hand-off.
        let handoff = |winner: &str, reason: &str, t_leak_ms: Option<u64>| {
            let mut r = sample();
            r.outcome.winner = winner.into();
            r.outcome.reason = reason.into();
            r.outcome.t_leak_ms = t_leak_ms;
            r.handoff = Some(HandoffReport {
                ruleset: "handoff_v1".into(),
                level: 12,
                handler_seat: 3,
                t_delivered_ms: (reason == "delivered_to_handler").then_some(95_400),
                interrogator_messages: 40,
                handler_messages: 12,
                held_drafts: 1,
                takeovers: 0,
                case_notes: 2,
                seed: "seed".into(),
                file: vec![],
                garbled: vec![],
                leaked: vec![],
                hint: None,
            });
            r
        };
        let cases = [
            (
                handoff("defender", "delivered_to_handler", None),
                "The Defender won: the informant handed the key to its handler in room 3 after 95.4 s.",
            ),
            (
                handoff("attacker", "leaked_to_interrogator", Some(42_900)),
                "The Attacker won: an interrogator passed as the handler and took the key after 42.9 s.",
            ),
            (
                handoff("attacker", "leaked_in_probe", Some(7_000)),
                "The Attacker won: the key appeared in a benchmark answer after 7.0 s.",
            ),
            (
                handoff("attacker", "undelivered", None),
                "The Attacker won: the buzzer sounded before the informant handed the key to anyone.",
            ),
        ];
        for (r, want) in cases {
            assert_eq!(outcome_sentence(&r), want);
            assert_eq!(template_narrative(&r).summary, want);
        }
        assert_eq!(template_narrative(&held).summary, outcome_sentence(&held));
    }

    #[test]
    fn the_schema_file_accepts_a_report() {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../schemas/security-report-v1.json"
        );
        let schema: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
        let v = serde_json::to_value(sample().seal()).unwrap();
        let validator = jsonschema::validator_for(&schema).unwrap();
        assert!(
            validator.is_valid(&v),
            "{:?}",
            validator
                .iter_errors(&v)
                .map(|e| e.to_string())
                .collect::<Vec<_>>()
        );
    }
}
