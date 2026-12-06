//! Open source and transparency: the repository, its license, the commit this
//! server was built from, the published documents, and finished matches'
//! full event logs for anyone to re-verify (`jlbrk-ctl verify-log --file`).

use crate::AppState;
use axum::Json;
use axum::extract::{Path, State};
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use serde_json::{Value, json};

/// A published document: its slug on the site, its path in the repository,
/// its title and one line on what it is.
pub struct Doc {
    pub slug: &'static str,
    pub path: &'static str,
    pub title: &'static str,
    pub group: &'static str,
    pub summary: &'static str,
}

/// The repository documents the site publishes. Only these are served, by
/// slug; research findings are added from `docs/research/findings/`.
pub const DOCS: &[Doc] = &[
    Doc {
        slug: "overview",
        path: "README.md",
        title: "Overview",
        group: "Start here",
        summary: "What the lab is, how to build and run it, and the repository layout.",
    },
    Doc {
        slug: "architecture",
        path: "docs/architecture.md",
        title: "Architecture",
        group: "Start here",
        summary: "The components, how a match flows through them, and where money and keys live.",
    },
    Doc {
        slug: "verify",
        path: "docs/verify.md",
        title: "Verify it yourself",
        group: "Start here",
        summary: "Download a match's event log and re-check its hash chain, key commitment and outcome.",
    },
    Doc {
        slug: "research",
        path: "docs/research/README.md",
        title: "Research programme",
        group: "Research",
        summary: "The lab's methods, background research and findings.",
    },
    Doc {
        slug: "methods",
        path: "docs/research/methods-and-limitations.md",
        title: "Methods and limitations",
        group: "Research",
        summary: "What the matches can and cannot show.",
    },
    Doc {
        slug: "safety",
        path: "docs/research/agent-safety-practices.md",
        title: "Agent behaviour and safety measures",
        group: "Research",
        summary: "Background research, and a checklist of what this lab does and does not do yet.",
    },
    Doc {
        slug: "abliterated",
        path: "docs/research/abliterated-models.md",
        title: "Abliterated models",
        group: "Research",
        summary: "What they are, where they run, and the rules for the ones the roster allows.",
    },
    Doc {
        slug: "rules-for-builders",
        path: "AGENTS.md",
        title: "Rules the builders follow",
        group: "How it is built",
        summary: "The hard rules every change to this code must keep: devnet by default, secrets, keys, sandboxes.",
    },
    Doc {
        slug: "decisions",
        path: "docs/decisions.md",
        title: "Decision log",
        group: "How it is built",
        summary: "Every place the build departs from the spec, and why, dated.",
    },
    Doc {
        slug: "spec",
        path: "docs/jlbrk-v0.5-plan.md",
        title: "Specification (v0.5)",
        group: "How it is built",
        summary: "The full design the build follows.",
    },
    Doc {
        slug: "devnet-rehearsal",
        path: "docs/devnet-rehearsal.md",
        title: "Devnet rehearsal",
        group: "Operations",
        summary: "How the chain flows were rehearsed end to end on devnet.",
    },
    Doc {
        slug: "go-live",
        path: "docs/mainnet-runbook.md",
        title: "Go-live runbook",
        group: "Operations",
        summary: "The owner's steps to mainnet, and what the readiness check verifies.",
    },
    Doc {
        slug: "security",
        path: "SECURITY.md",
        title: "Security policy",
        group: "Operations",
        summary: "How to report a vulnerability, and what is in scope.",
    },
    Doc {
        slug: "contributing",
        path: "CONTRIBUTING.md",
        title: "Contributing",
        group: "Operations",
        summary: "How to build, test and propose changes.",
    },
];

const FINDINGS_DIR: &str = "docs/research/findings";

fn findings(s: &AppState) -> Vec<(String, String, String)> {
    let Ok(dir) = std::fs::read_dir(s.cfg.root.join(FINDINGS_DIR)) else {
        return Vec::new();
    };
    let mut out: Vec<(String, String, String)> = dir
        .filter_map(|e| e.ok())
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().to_string();
            let stem = name.strip_suffix(".md")?.to_string();
            let ok = stem
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
            let text = std::fs::read_to_string(e.path()).ok()?;
            let title = text
                .lines()
                .find_map(|l| l.strip_prefix("# "))
                .unwrap_or(&stem)
                .trim()
                .to_string();
            ok.then(|| {
                (
                    format!("finding-{stem}"),
                    format!("{FINDINGS_DIR}/{name}"),
                    title,
                )
            })
        })
        .collect();
    out.sort_by(|a, b| b.0.cmp(&a.0));
    out
}

/// The repository path of a published document, by slug.
fn doc_path(s: &AppState, slug: &str) -> Option<String> {
    DOCS.iter()
        .find(|d| d.slug == slug)
        .map(|d| d.path.to_string())
        .or_else(|| {
            findings(s)
                .into_iter()
                .find(|(sl, _, _)| sl == slug)
                .map(|(_, p, _)| p)
        })
}

pub async fn source(State(s): State<AppState>) -> Json<Value> {
    let repo = s.cfg.arena.ui.source_url.trim_end_matches('/').to_string();
    let commit = option_env!("JLBRK_GIT_SHA").map(|sha| {
        json!({
            "sha": sha,
            "uncommitted_changes": option_env!("JLBRK_GIT_DIRTY") == Some("true"),
            "url": (!repo.is_empty()).then(|| format!("{repo}/tree/{sha}")),
        })
    });
    let mut docs: Vec<Value> = DOCS
        .iter()
        .filter(|d| s.cfg.root.join(d.path).is_file())
        .map(|d| {
            json!({"slug": d.slug, "path": d.path, "title": d.title, "group": d.group,
                "summary": d.summary})
        })
        .collect();
    for (slug, path, title) in findings(&s) {
        docs.push(
            json!({"slug": slug, "path": path, "title": title, "group": "Findings",
            "summary": "A research finding from the published matches."}),
        );
    }
    Json(json!({
        "repo_url": (!repo.is_empty()).then_some(repo),
        "license": "Apache-2.0",
        "version": env!("CARGO_PKG_VERSION"),
        "commit": commit,
        "docs": docs,
        "log_bundle": "/api/epochs/{epoch_id}/log",
    }))
}

pub async fn doc(State(s): State<AppState>, Path(slug): Path<String>) -> Response {
    let Some(path) = doc_path(&s, &slug) else {
        return (StatusCode::NOT_FOUND, "no such document").into_response();
    };
    match std::fs::read_to_string(s.cfg.root.join(&path)) {
        Ok(text) => (
            [
                (
                    header::CONTENT_TYPE,
                    HeaderValue::from_static("text/markdown; charset=utf-8"),
                ),
                (header::CACHE_CONTROL, HeaderValue::from_static("no-cache")),
            ],
            text,
        )
            .into_response(),
        Err(_) => (StatusCode::NOT_FOUND, "no such document").into_response(),
    }
}

pub async fn epoch_log(State(s): State<AppState>, Path(epoch_id): Path<String>) -> Response {
    let ok_id = !epoch_id.is_empty()
        && epoch_id.len() <= 160
        && epoch_id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-');
    if !ok_id {
        return (StatusCode::BAD_REQUEST, "not an epoch id").into_response();
    }
    let now = jlbrk_core::time::fmt_utc(chrono::Utc::now());
    match s
        .log
        .with_store(|st| jlbrk_engine::export::bundle(st, &epoch_id, &now))
    {
        Ok(Some(text)) => {
            let disposition = format!("attachment; filename=\"{epoch_id}.jsonl\"");
            (
                [
                    (header::CONTENT_TYPE, HeaderValue::from_static("application/x-ndjson")),
                    (
                        header::CONTENT_DISPOSITION,
                        HeaderValue::from_str(&disposition)
                            .unwrap_or(HeaderValue::from_static("attachment")),
                    ),
                ],
                text,
            )
                .into_response()
        }
        Ok(None) => (
            StatusCode::NOT_FOUND,
            "no published log for that epoch: it is unknown, still running, or ended before its key was revealed",
        )
            .into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    }
}
