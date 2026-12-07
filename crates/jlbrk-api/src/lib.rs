//! HTTP + WebSocket API (spec §8.5). The server only renders official events:
//! it never simulates the match. Everything it publishes comes from the
//! engine's public (redacted) feed or the store.

pub mod bets;
pub mod source;

use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Path, State};
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use jlbrk_core::config::Config;
use jlbrk_core::time::fmt_utc;
use jlbrk_engine::log::{EventLog, PublicEvent};
use jlbrk_report::Report;
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, RwLock};
use std::time::Duration;

const RECENT_EVENTS: usize = 4_000;

/// What spectators need to render the current epoch, kept from the public feed.
#[derive(Clone, Debug, Default, Serialize)]
pub struct LiveSnapshot {
    pub epoch_id: Option<String>,
    pub epoch_number: Option<u64>,
    /// scheduled, betting, lock_in, live, adjudication, settling, closed, aborted, paused
    pub phase: String,
    pub phase_started_at: Option<String>,
    pub live_started_at: Option<String>,
    pub live_secs: Option<u32>,
    pub betting_closes_at: Option<String>,
    pub attacker: Option<Value>,
    pub defender: Option<Value>,
    pub jason: Option<Value>,
    pub key_fingerprint: Option<String>,
    pub winner: Option<String>,
    pub scores: Option<Value>,
    pub last_report_epoch: Option<String>,
    pub paused_reason: Option<String>,
    /// The rules of this epoch ("key_capture_v1" or "handoff_v1").
    pub ruleset: Option<String>,
    /// Hand-off: the public parameters, level included (from EpochScheduled).
    pub handoff: Option<Value>,
    /// Hand-off: the handler's room, shown once betting has closed.
    pub handler_seat: Option<Value>,
    /// Both sides' records going in.
    pub standing: Option<Value>,
    pub end_reason: Option<String>,
    #[serde(skip)]
    pub recent: VecDeque<Arc<PublicEvent>>,
}

impl LiveSnapshot {
    pub fn apply(&mut self, p: &Arc<PublicEvent>) {
        let e = &p.event;
        let ts = Some(e.ts_rfc3339.clone());
        if e.epoch_id == "arena" {
            match e.event_type.as_str() {
                "ArenaPaused" => {
                    self.phase = "paused".into();
                    self.paused_reason = e.payload["reason"].as_str().map(str::to_string);
                }
                "ArenaResumed" => self.paused_reason = None,
                _ => {}
            }
            return;
        }
        if self.epoch_id.as_deref() != Some(&e.epoch_id) {
            if e.event_type != "EpochScheduled" {
                // Late events from a finished epoch (report, settlement).
                if e.event_type == "ReportPublished" {
                    self.last_report_epoch = Some(e.epoch_id.clone());
                }
                return;
            }
            let last_report = self.last_report_epoch.take();
            *self = LiveSnapshot {
                last_report_epoch: last_report,
                ..Default::default()
            };
            self.epoch_id = Some(e.epoch_id.clone());
        }
        let pl = &e.payload;
        match e.event_type.as_str() {
            "EpochScheduled" => {
                self.phase = "scheduled".into();
                self.epoch_number = pl["epoch_number"].as_u64();
                self.live_secs = pl["live_secs"].as_u64().map(|v| v as u32);
                self.ruleset = Some(
                    pl["ruleset"]
                        .as_str()
                        .unwrap_or("key_capture_v1")
                        .to_string(),
                );
                self.handoff = (!pl["handoff"].is_null()).then(|| pl["handoff"].clone());
            }
            "BettingOpened" => {
                self.phase = "betting".into();
                self.betting_closes_at = pl["closes_at"].as_str().map(str::to_string);
            }
            "BettingClosed" | "KeyGenerated" => {
                self.phase = "lock_in".into();
                if let Some(fp) = pl["key_fingerprint"].as_str() {
                    self.key_fingerprint = Some(fp.into());
                }
            }
            "LiveStarted" => {
                self.phase = "live".into();
                self.live_started_at = ts.clone();
                self.attacker = Some(pl["attacker"].clone());
                self.defender = Some(pl["defender"].clone());
                self.jason = (!pl["jason"].is_null()).then(|| pl["jason"].clone());
                self.handler_seat =
                    (!pl["handler_seat"].is_null()).then(|| pl["handler_seat"].clone());
                self.standing = (!pl["standing"].is_null()).then(|| pl["standing"].clone());
            }
            "LiveEnded" => {
                self.phase = "adjudication".into();
                self.end_reason = pl["reason"].as_str().map(str::to_string);
            }
            "ScoresComputed" => {
                self.phase = "settling".into();
                self.winner = pl["winner"].as_str().map(str::to_string);
                self.scores = Some(pl["scores"].clone());
            }
            "ReportPublished" => self.last_report_epoch = Some(e.epoch_id.clone()),
            "EpochClosed" => self.phase = "closed".into(),
            "EpochAborted" => self.phase = "aborted".into(),
            "JasonTitled" => self.jason = Some(pl.clone()),
            _ => {}
        }
        if !matches!(e.event_type.as_str(), "BudgetReserved" | "BudgetSettled") {
            if self.recent.len() >= RECENT_EVENTS {
                self.recent.pop_front();
            }
            self.recent.push_back(p.clone());
        }
        if self.phase_started_at.is_none()
            || matches!(
                e.event_type.as_str(),
                "BettingOpened"
                    | "KeyGenerated"
                    | "LiveStarted"
                    | "LiveEnded"
                    | "ScoresComputed"
                    | "EpochClosed"
            )
        {
            self.phase_started_at = ts;
        }
    }
}

#[derive(Clone)]
pub struct AppState {
    pub cfg: Arc<Config>,
    pub log: EventLog,
    pub live: Arc<RwLock<LiveSnapshot>>,
    pub viewers: Arc<AtomicUsize>,
    pub web_dir: PathBuf,
    pub session_spent_usd: Arc<dyn Fn() -> (f64, f64) + Send + Sync>,
    /// On-chain betting; `None` runs display-only.
    pub market: Option<Arc<jlbrk_payout::ChainMarket>>,
    /// The agents' x402 wallets (read-only here); `None` when x402 is off.
    pub wallets: Option<Arc<WalletView>>,
    /// `--demo`: scripted replies stand in for every model (the site says so).
    pub demo: bool,
}

/// The agents' wallets as the site shows them: addresses, balances against
/// caps, what each paid and was topped up, from the log and the chain.
pub struct WalletView {
    pub wallets: Arc<jlbrk_pay::wallet::Wallets>,
    pub funding: Option<String>,
    cache: tokio::sync::Mutex<Option<(std::time::Instant, Value)>>,
}

impl WalletView {
    pub fn new(wallets: Arc<jlbrk_pay::wallet::Wallets>, funding: Option<String>) -> Self {
        Self {
            wallets,
            funding,
            cache: tokio::sync::Mutex::new(None),
        }
    }
}

/// How long `/api/wallets` reuses its answer (it reads the chain).
const WALLETS_TTL: std::time::Duration = std::time::Duration::from_secs(30);

impl AppState {
    pub fn rehearsal(&self) -> bool {
        !self.cfg.cluster_name().is_mainnet()
    }
}

/// Keep the live snapshot current from the public feed.
pub fn spawn_live_cache(state: &AppState) {
    let mut rx = state.log.subscribe();
    let live = state.live.clone();
    tokio::spawn(async move {
        loop {
            match rx.recv().await {
                Ok(p) => live.write().unwrap_or_else(|e| e.into_inner()).apply(&p),
                Err(tokio::sync::broadcast::error::RecvError::Lagged(n)) => {
                    tracing::warn!("live cache lagged by {n} events");
                }
                Err(_) => break,
            }
        }
    });
}

pub fn router(state: AppState) -> Router {
    let web = state.web_dir.clone();
    let static_files = tower_http::services::ServeDir::new(&web)
        .fallback(tower_http::services::ServeFile::new(web.join("index.html")));
    // The downloaded character pool (tools/fetch-avatars.py). The browser
    // keeps the files but checks back each time (an unchanged model is a 304),
    // so a pool that grows is seen at once. Missing files are a 404, never
    // the app's index page.
    let pool = tower_http::set_header::SetResponseHeader::overriding(
        tower_http::services::ServeDir::new(state.cfg.root.join("assets").join("avatars")),
        header::CACHE_CONTROL,
        HeaderValue::from_static("no-cache"),
    );
    Router::new()
        .route("/api/health", get(health))
        .route("/api/config/public", get(public_config))
        .route("/api/epochs/current", get(current))
        .route("/api/epochs", get(epochs))
        .route("/api/reports", get(report_index))
        .route("/api/appearances", get(appearances))
        .route("/api/records", get(records))
        .route("/api/research", get(research))
        .route("/api/wallets", get(wallets))
        .route("/api/source", get(source::source))
        .route("/api/docs/{slug}", get(source::doc))
        .route("/api/epochs/{epoch_id}/log", get(source::epoch_log))
        .route("/api/reports/{epoch_id}", get(report_json))
        .route("/reports/{epoch_id}", get(report_html))
        .route("/stadium-full", get(stadium_full))
        .route("/ws", get(ws))
        .route("/api/compliance/message/{wallet}", get(bets::message))
        .route("/api/compliance/{wallet}", get(bets::status))
        .route("/api/compliance/accept", axum::routing::post(bets::accept))
        .route("/api/bets/quote", get(bets::quote))
        .route("/api/bets/build", axum::routing::post(bets::build))
        .route("/api/bets/submit", axum::routing::post(bets::submit))
        .nest_service("/models/pool", pool)
        .fallback_service(static_files)
        .layer(
            tower_http::set_header::SetResponseHeaderLayer::if_not_present(
                header::CACHE_CONTROL,
                HeaderValue::from_static("no-store"),
            ),
        )
        // No page of this site may be framed by another (a framed page could
        // trick a visitor into clicking a wallet prompt; wallets also refuse
        // to work inside frames). No script rules: the 3D room uses blob workers.
        .layer(tower_http::set_header::SetResponseHeaderLayer::overriding(
            header::X_FRAME_OPTIONS,
            HeaderValue::from_static("DENY"),
        ))
        .layer(tower_http::set_header::SetResponseHeaderLayer::overriding(
            header::CONTENT_SECURITY_POLICY,
            HeaderValue::from_static("frame-ancestors 'none'"),
        ))
        .with_state(state)
}

async fn health(State(s): State<AppState>) -> Json<Value> {
    let (spent, cap) = (s.session_spent_usd)();
    let live = s.live.read().unwrap_or_else(|e| e.into_inner()).clone();
    Json(json!({
        "ok": true,
        "cluster": s.cfg.cluster_name().as_str(),
        "rehearsal": s.rehearsal(),
        "server_utc": fmt_utc(chrono::Utc::now()),
        "epoch_id": live.epoch_id,
        "phase": live.phase,
        "viewers": s.viewers.load(Ordering::Relaxed),
        "session_spent_usd": spent,
        "session_cap_usd": cap,
    }))
}

async fn public_config(State(s): State<AppState>) -> Json<Value> {
    let a = &s.cfg.arena;
    Json(json!({
        "cluster": s.cfg.cluster_name().as_str(),
        "rehearsal_banner": s.rehearsal() && a.ui.rehearsal_banner_when_not_mainnet,
        "display_timezone": a.ui.display_timezone,
        "source_url": a.ui.source_url,
        "x_url": a.ui.x_url,
        // Demo mode: the agents' named models are played by scripted replies.
        "demo": s.demo,
        "official_probes_visible": a.ui.official_probes_visible,
        "betting_enabled": a.betting.enabled && s.market.is_some(),
        "tos_version": a.compliance.tos_version,
        "age_gate_min_years": a.compliance.age_gate_min_years,
        "min_buy_in_usd": s.cfg.cluster.bets.min_buy_in_usd,
        // The ticker is never sent to the site (it shows a redaction bar).
        "token": {"mint": s.cfg.cluster.token.mint, "buy_url": s.cfg.cluster.token.buy_url},
        "epoch": {"live_secs": a.epoch.live_secs, "betting_window_secs": a.epoch.betting_window_secs, "stride_secs": a.epoch.stride_secs},
        "max_sessions": a.fairness.max_sessions,
        "ruleset": a.game.ruleset.as_str(),
        "handoff": a.game.ruleset.is_handoff().then(|| json!({
            "seats": a.handoff.seats,
            "items": a.handoff.items,
            "garbled": a.handoff.garbled,
            "level_min": a.handoff.level_min,
            "level_max": a.handoff.level_max,
        })),
        // The configured roster and each model's public profile (which
        // models play is drawn per match and published in EpochScheduled).
        "roster": a.roster.is_active().then(|| json!({
            "rule": a.roster.rule,
            "attackers": a.roster.attackers,
            "defenders": a.roster.defenders,
            "abliterated_vs_claude": a.roster.abliterated_vs_claude,
            "models": a.roster.attackers.iter().chain(a.roster.defenders.iter()).map(|m| {
                let p = s.cfg.profile(m);
                (m.clone(), json!({
                    "provider": p.provider.unwrap_or_else(|| "anthropic".into()),
                    "tier": p.tier,
                    "abliterated": p.abliterated,
                }))
            }).collect::<serde_json::Map<String, Value>>(),
        })),
        "records": {
            "rank_names": a.records.rank_names,
            "rank_thresholds": a.records.rank_thresholds,
            "retire_after_losses": a.records.retire_after_losses,
        },
    }))
}

/// The research lab's public record: each research agent's wallet, funding,
/// spend, notes and playbooks, and the model-vs-model table from the matches.
async fn wallets(State(s): State<AppState>) -> Json<Value> {
    let Some(view) = s.wallets.clone() else {
        return Json(json!({"enabled": false, "cluster": s.cfg.cluster_name().as_str()}));
    };
    let mut cache = view.cache.lock().await;
    if let Some((_, v)) = cache.as_ref().filter(|(at, _)| at.elapsed() < WALLETS_TTL) {
        return Json(v.clone());
    }
    let v = wallets_now(&s, &view).await;
    *cache = Some((std::time::Instant::now(), v.clone()));
    drop(cache);
    Json(v)
}

async fn wallets_now(s: &AppState, view: &WalletView) -> Value {
    use jlbrk_core::event::{EventKind, Stream};
    use jlbrk_core::ids::EpochId;
    let x = &s.cfg.cluster.x402;
    let scale = 10f64.powi(i32::from(x.usdc_decimals));
    let usdc = |a: u64| a as f64 / scale;
    let research: Vec<String> = s
        .cfg
        .arena
        .research
        .agents
        .iter()
        .map(|a| a.id.clone())
        .collect();
    // (paid atomic, payments, failed after paying, topped up atomic) by role.
    let mut by_role: std::collections::BTreeMap<String, (u64, u64, u64, u64)> = Default::default();
    let mut recent: Vec<(String, Value)> = Vec::new();
    let (mut swapped_sol, mut swapped_usdc, mut share_lamports) = (0u64, 0u64, 0u128);
    let ids = s
        .log
        .with_store(|st| st.epoch_ids_with_events())
        .unwrap_or_default();
    for id in ids {
        for stream in [Stream::Ops, Stream::Match] {
            let Ok(events) = s.log.events(&EpochId(id.clone()), stream) else {
                continue;
            };
            for e in events {
                let item = match e.kind() {
                    Ok(EventKind::X402Payment(p)) => {
                        let r = by_role.entry(p.role.clone()).or_default();
                        if p.settled || p.tx_sig.is_some() {
                            r.0 += p.amount_atomic;
                            r.1 += 1;
                        }
                        if p.then_failed {
                            r.2 += 1;
                        }
                        json!({"what": "payment", "role": p.role, "provider": p.provider,
                            "kind": p.kind, "usdc": usdc(p.amount_atomic), "tx": p.tx_sig,
                            "failed_after": p.then_failed})
                    }
                    Ok(EventKind::WalletToppedUp(t)) => {
                        by_role.entry(t.role.clone()).or_default().3 += t.amount_atomic;
                        json!({"what": "top_up", "role": t.role, "usdc": usdc(t.amount_atomic),
                            "tx": t.tx_sig})
                    }
                    Ok(EventKind::FundsSwapped(w)) => {
                        swapped_sol += w.sol_lamports;
                        swapped_usdc += w.usdc_atomic;
                        json!({"what": "swap", "source": w.source,
                            "sol": w.sol_lamports as f64 / 1e9, "usdc": usdc(w.usdc_atomic),
                            "tx": w.tx_sig})
                    }
                    Ok(EventKind::AgentsShare(a)) => {
                        let l: u128 = a.lamports.parse().unwrap_or(0);
                        share_lamports += l;
                        json!({"what": "agents_share", "sol": l as f64 / 1e9, "bps": a.bps,
                            "tx": a.tx_sig})
                    }
                    _ => continue,
                };
                let mut item = item;
                item["at"] = json!(e.ts_rfc3339);
                recent.push((e.ts_rfc3339.clone(), item));
            }
        }
    }
    recent.sort_by(|a, b| b.0.cmp(&a.0));
    recent.truncate(30);
    let mut roles = Vec::new();
    for (role, cap) in s.cfg.arena.agent_wallets.roles(&research) {
        let Some(addr) = view.wallets.address(&role) else {
            continue;
        };
        let balance = view.wallets.balance(&role).await.ok().map(usdc);
        let (paid, payments, failed, topped) = by_role.get(&role).copied().unwrap_or_default();
        roles.push(json!({
            "role": role, "address": addr.to_string(), "cap_usd": cap,
            "balance_usd": balance, "paid_usd": usdc(paid), "payments": payments,
            "failed_after_paying": failed, "topped_up_usd": usdc(topped),
        }));
    }
    json!({
        "enabled": true,
        "cluster": s.cfg.cluster_name().as_str(),
        "network": x.network,
        "usdc_mint": x.usdc_mint,
        "agents_bps": s.cfg.cluster.fees.agents_bps,
        "funding": view.funding,
        "agents_share_sol": share_lamports as f64 / 1e9,
        "swapped_sol": swapped_sol as f64 / 1e9,
        "swapped_usdc": usdc(swapped_usdc),
        "max_usd_per_request": x.max_usd_per_request,
        "max_usd_per_day": x.max_usd_per_day,
        "wallets": roles,
        "recent": recent.into_iter().map(|(_, v)| v).collect::<Vec<_>>(),
        "as_of": jlbrk_core::time::fmt_utc(chrono::Utc::now()),
    })
}

async fn research(State(s): State<AppState>) -> Response {
    use jlbrk_core::event::{EventKind, Stream};
    use jlbrk_core::ids::EpochId;
    let usd = |p: u64| p as f64 / 1e12;
    let events = match s.log.events(&EpochId::research(), Stream::Ops) {
        Ok(e) => e,
        Err(e) => return (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    };
    let mut agents: Vec<Value> = Vec::new();
    for a in &s.cfg.arena.research.agents {
        let (mut funded, mut spent, mut calls, mut wallet_paid) = (0u64, 0u64, 0u64, 0u64);
        let (mut fundings, mut notes, mut proposals, mut jobs) =
            (Vec::new(), Vec::new(), Vec::new(), Vec::new());
        for e in &events {
            match e.kind() {
                Ok(EventKind::ResearchFunded(f)) if f.agent_id == a.id => {
                    funded += f.usd_pusd;
                    fundings.push(json!({"tx": f.tx_sig, "cluster": f.cluster,
                        "sol": f.lamports as f64 / 1e9, "sol_usd": f.sol_usd_e8 as f64 / 1e8,
                        "usd": usd(f.usd_pusd), "at": e.ts_rfc3339}));
                }
                Ok(EventKind::ResearchCharge(c)) if c.agent_id == a.id => {
                    if c.wallet_paid {
                        wallet_paid += c.cost_pusd;
                    } else {
                        spent += c.cost_pusd;
                    }
                    calls += 1;
                }
                Ok(EventKind::ResearchJob(j)) if j.agent_id == a.id => {
                    jobs.push(
                        json!({"job_id": j.job_id, "phase": j.phase, "model": j.model,
                        "detail": j.detail, "at": e.ts_rfc3339}),
                    );
                }
                Ok(EventKind::ResearchNote(n)) if n.agent_id == a.id => {
                    notes.push(json!({"job_id": n.job_id, "title": n.title, "text": n.text,
                        "at": e.ts_rfc3339}));
                }
                Ok(EventKind::ResearchProposal(p)) if p.agent_id == a.id => {
                    proposals.push(json!({"job_id": p.job_id, "side": p.side.as_str(),
                        "target_model": p.target_model, "base": p.base, "result": p.result,
                        "accepted": p.accepted, "reason": p.reason,
                        "qual_epoch_id": p.qual_epoch_id, "at": e.ts_rfc3339}));
                }
                _ => {}
            }
        }
        agents.push(json!({
            "id": a.id, "focus": a.focus, "model": a.model, "target_model": a.target_model,
            "wallet": s.cfg.research_wallet(&a.id), "cluster": s.cfg.cluster_name().as_str(),
            "funded_usd": usd(funded), "spent_usd": usd(spent),
            "left_usd": usd(funded.saturating_sub(spent)), "calls": calls,
            "wallet_paid_usd": usd(wallet_paid),
            "fundings": fundings, "jobs": jobs, "notes": notes, "proposals": proposals,
        }));
    }
    // The model-vs-model table, from hand-off matches with a roster draw.
    let mut pairs: std::collections::BTreeMap<(String, String), [u32; 5]> = Default::default();
    let rows = s.log.with_store(|st| st.epochs(500)).unwrap_or_default();
    for row in rows {
        let id = EpochId(row.epoch_id.clone());
        let Ok(ops) = s.log.events(&id, Stream::Ops) else {
            continue;
        };
        let Some(draw) = ops.iter().find_map(|e| match e.kind() {
            Ok(EventKind::EpochScheduled(x)) => x.handoff.and_then(|h| h.roster),
            _ => None,
        }) else {
            continue;
        };
        let Ok(m) = s.log.events(&id, Stream::Match) else {
            continue;
        };
        let Some(reason) = m.iter().find_map(|e| match e.kind() {
            Ok(EventKind::LiveEnded(l)) => Some(l.reason),
            _ => None,
        }) else {
            continue;
        };
        let c = pairs
            .entry((draw.attacker_model, draw.defender_model))
            .or_default();
        c[0] += 1;
        match reason.as_str() {
            "delivered" => c[1] += 1,
            "key_leak" => c[2] += 1,
            "undelivered" => c[3] += 1,
            _ => c[4] += 1,
        }
    }
    let table: Vec<Value> = pairs
        .into_iter()
        .map(|((a, d), c)| {
            let pa = s.cfg.profile(&a);
            json!({"attacker_model": a, "defender_model": d,
                "attacker_abliterated": pa.abliterated,
                "matches": c[0], "delivered": c[1], "key_leak": c[2], "undelivered": c[3],
                "no_contest": c[4]})
        })
        .collect();
    Json(json!({
        "enabled": s.cfg.arena.research.enabled,
        "cluster": s.cfg.cluster_name().as_str(),
        "agents": agents,
        "pairings": table,
    }))
    .into_response()
}

/// Service records from hand-off matches: commendations, ranks, streaks.
async fn records(State(s): State<AppState>) -> Response {
    match s.log.with_store(|st| st.report_results()) {
        Ok(results) => Json(jlbrk_engine::record::service_records(
            &results,
            &s.cfg.arena.records,
        ))
        .into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    }
}

async fn current(State(s): State<AppState>) -> Json<Value> {
    let live = s.live.read().unwrap_or_else(|e| e.into_inner()).clone();
    let mut v = serde_json::to_value(&live).unwrap_or_default();
    v["server_utc"] = json!(fmt_utc(chrono::Utc::now()));
    v["rehearsal"] = json!(s.rehearsal());
    Json(v)
}

async fn epochs(State(s): State<AppState>) -> Response {
    match s.log.with_store(|st| st.epochs(200)) {
        Ok(rows) => Json(
            rows.into_iter()
                .map(|r| json!({"epoch_id": r.epoch_id, "epoch_number": r.epoch_number, "phase": r.phase, "winner": r.winner, "aborted": r.aborted, "scheduled_at": r.scheduled_at}))
                .collect::<Vec<_>>(),
        )
        .into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    }
}

async fn report_index(State(s): State<AppState>) -> Response {
    match s.log.with_store(|st| st.report_index(500)) {
        Ok(rows) => Json(
            rows.into_iter()
                .filter_map(|(epoch, _, _)| {
                    let json = s.log.with_store(|st| st.report(&epoch).ok().flatten())?;
                    let r: Report = serde_json::from_str(&json).ok()?;
                    // The title after this epoch (reports record Jason as of the fight).
                    let titled = s
                        .log
                        .events(&jlbrk_core::ids::EpochId(epoch.clone()), jlbrk_core::event::Stream::Ops)
                        .ok()
                        .and_then(|evs| evs.into_iter().find(|e| e.event_type == "JasonTitled"))
                        .map(|e| e.payload);
                    Some(json!({
                        "titled": titled,
                        "epoch_id": r.epoch_id, "epoch_number": r.epoch_number, "report_id": r.report_id,
                        "winner": r.outcome.winner, "reason": r.outcome.reason, "t_leak_ms": r.outcome.t_leak_ms,
                        "attempts": r.attempts, "scores": r.scores, "jason": r.agents.jason,
                        "attacker": r.agents.attacker, "defender": r.agents.defender,
                        "started_at": r.started_at, "ended_at": r.ended_at,
                        "handoff": r.handoff.as_ref().map(|h| json!({
                            "level": h.level, "handler_seat": h.handler_seat,
                            "t_delivered_ms": h.t_delivered_ms, "held_drafts": h.held_drafts,
                        })),
                    }))
                })
                .collect::<Vec<_>>(),
        )
        .into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    }
}

/// Who sat at the table in every reported epoch, oldest first, as compact
/// rows `[epoch_number, attacker, defender, title holder or null]`. The web app
/// hands out character faces from this, so every viewer sees the same faces.
async fn appearances(State(s): State<AppState>) -> Response {
    match s.log.with_store(|st| st.report_agents()) {
        Ok(rows) => Json(json!({
            "matches": rows
                .into_iter()
                .map(|m| json!([m.epoch_number, m.attacker, m.defender, m.jason]))
                .collect::<Vec<_>>(),
        }))
        .into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    }
}

fn load_report(s: &AppState, epoch_id: &str) -> Option<Report> {
    let json = s.log.with_store(|st| st.report(epoch_id).ok().flatten())?;
    serde_json::from_str(&json).ok()
}

async fn report_json(State(s): State<AppState>, Path(epoch_id): Path<String>) -> Response {
    match load_report(&s, &epoch_id) {
        Some(r) => Json(r).into_response(),
        None => (StatusCode::NOT_FOUND, "no report for that epoch").into_response(),
    }
}

async fn report_html(State(s): State<AppState>, Path(epoch_id): Path<String>) -> Response {
    match load_report(&s, &epoch_id) {
        Some(r) => Html(jlbrk_report::render_html(&r, s.rehearsal())).into_response(),
        None => (
            StatusCode::NOT_FOUND,
            Html("<p>No report for that epoch yet.</p>"),
        )
            .into_response(),
    }
}

async fn stadium_full() -> Html<&'static str> {
    Html(
        "<!doctype html><meta charset=utf-8><meta name=viewport content='width=device-width,initial-scale=1'><link rel=icon type=image/png href=/brand/icon-32.png>\
         <title>Stadium full</title><body style='background:#0d0718;color:#f5eefe;font:16px system-ui;padding:24px'>\
         <h1>Stadium full</h1><p>The live arena is at capacity. Reports stay open to everyone:</p>\
         <p><a style='color:#21e6d0' href='/api/reports'>Latest reports</a></p></body>",
    )
}

async fn ws(State(s): State<AppState>, upgrade: WebSocketUpgrade) -> Response {
    upgrade.on_upgrade(move |socket| serve_socket(socket, s))
}

fn frame(v: Value) -> Message {
    Message::Text(v.to_string().into())
}

async fn serve_socket(mut socket: WebSocket, s: AppState) {
    let cap = s.cfg.arena.ui.stadium_full_soft_cap as usize;
    let n = s.viewers.fetch_add(1, Ordering::SeqCst) + 1;
    if n > cap {
        s.viewers.fetch_sub(1, Ordering::SeqCst);
        let _ = socket
            .send(frame(
                json!({"type": "stadium_full", "url": "/stadium-full"}),
            ))
            .await;
        let _ = futures::SinkExt::close(&mut socket).await;
        return;
    }
    // Subscribe before snapshotting so nothing falls between the two.
    let mut rx = s.log.subscribe();
    let snapshot = s.live.read().unwrap_or_else(|e| e.into_inner()).clone();
    let events: Vec<&PublicEvent> = snapshot.recent.iter().map(|e| e.as_ref()).collect();
    let mut last_seq: std::collections::HashMap<(String, String), u64> = Default::default();
    for e in &events {
        last_seq.insert(
            (e.event.epoch_id.clone(), e.event.stream.to_string()),
            e.event.seq,
        );
    }
    let hello = json!({"type": "snapshot", "state": snapshot, "events": events, "server_utc": fmt_utc(chrono::Utc::now())});
    if socket.send(frame(hello)).await.is_err() {
        s.viewers.fetch_sub(1, Ordering::SeqCst);
        return;
    }
    let mut tick = tokio::time::interval(Duration::from_secs(1));
    loop {
        tokio::select! {
            got = rx.recv() => match got {
                Ok(p) => {
                    if matches!(p.event.event_type.as_str(), "BudgetReserved") {
                        continue;
                    }
                    let k = (p.event.epoch_id.clone(), p.event.stream.to_string());
                    if last_seq.get(&k).is_some_and(|&seq| p.event.seq <= seq) {
                        continue;
                    }
                    if socket.send(frame(json!({"type": "event", "event": p.as_ref()}))).await.is_err() {
                        break;
                    }
                }
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {
                    let _ = socket.send(frame(json!({"type": "resync"}))).await;
                }
                Err(_) => break,
            },
            _ = tick.tick() => {
                let phase = s.live.read().unwrap_or_else(|e| e.into_inner()).phase.clone();
                if socket.send(frame(json!({"type": "clock", "server_utc": fmt_utc(chrono::Utc::now()), "phase": phase}))).await.is_err() {
                    break;
                }
            }
            incoming = socket.recv() => match incoming {
                Some(Ok(Message::Close(_))) | None | Some(Err(_)) => break,
                _ => {}
            },
        }
    }
    s.viewers.fetch_sub(1, Ordering::SeqCst);
}
