//! Wallet compliance and bets (spec §8.7, decision 2). A wallet signs an
//! 18+/Terms acceptance message once per `tos_version`; only then will the
//! API build a `place_bet` for it and co-sign the wallet-signed transaction.

// Handlers return an axum Response as their error; boxing it buys nothing here.
#![allow(clippy::result_large_err)]

use std::str::FromStr;

use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use base64::Engine;
use jlbrk_chain::bets::Side;
use jlbrk_chain::{Pubkey, Signature};
use jlbrk_core::time::{fmt_utc, parse_utc};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::AppState;

const B64: base64::engine::GeneralPurpose = base64::engine::general_purpose::STANDARD;
/// An acceptance message must be signed within this many seconds of issue.
const MESSAGE_TTL_SECS: i64 = 600;

fn bad(status: StatusCode, msg: impl Into<String>) -> Response {
    (status, Json(json!({"error": msg.into()}))).into_response()
}

/// An error with a stable `code` the web client turns into a fix.
fn coded(status: StatusCode, code: &str, msg: impl Into<String>) -> Response {
    (status, Json(json!({"error": msg.into(), "code": code}))).into_response()
}

/// A market error as the client sees it: a bettor's problem keeps its code
/// and sentence; anything else is the server's.
fn market_error(e: &anyhow::Error) -> Response {
    if let Some(b) = e.downcast_ref::<jlbrk_payout::BetError>() {
        return coded(StatusCode::CONFLICT, b.code, b.message.clone());
    }
    tracing::warn!("bet failed: {e:#}");
    coded(
        StatusCode::SERVICE_UNAVAILABLE,
        "unavailable",
        format!("{e:#}").lines().next().unwrap_or("").to_string(),
    )
}

/// Nothing to sign while betting is off (the display-only site).
fn betting_off(s: &AppState) -> Option<Response> {
    s.market.is_none().then(|| {
        coded(
            StatusCode::SERVICE_UNAVAILABLE,
            "betting_off",
            "Betting is off on this site, so there is nothing to sign.",
        )
    })
}

fn wallet(s: &str) -> Result<Pubkey, Response> {
    Pubkey::from_str(s.trim())
        .map_err(|_| bad(StatusCode::BAD_REQUEST, "not a Solana wallet address"))
}

fn kv_key(version: &str, w: &Pubkey) -> String {
    format!("tos:{version}:{w}")
}

/// The exact text a wallet signs to accept the current Terms.
pub fn acceptance_message(s: &AppState, w: &Pubkey, issued: &str) -> String {
    let a = &s.cfg.arena.compliance;
    format!(
        "Jailbreak terms acceptance\n\
         Wallet: {w}\n\
         Terms version: {}\n\
         I confirm I am {} years of age or older and I accept the Terms & Conditions.\n\
         Cluster: {}\n\
         Issued: {issued}",
        a.tos_version,
        a.age_gate_min_years,
        s.cfg.cluster_name()
    )
}

pub fn accepted(s: &AppState, w: &Pubkey) -> bool {
    let v = &s.cfg.arena.compliance.tos_version;
    s.log
        .with_store(|st| st.kv_get(&kv_key(v, w)))
        .ok()
        .flatten()
        .is_some()
}

pub async fn message(State(s): State<AppState>, Path(w): Path<String>) -> Response {
    if let Some(r) = betting_off(&s) {
        return r;
    }
    let w = match wallet(&w) {
        Ok(w) => w,
        Err(r) => return r,
    };
    let issued = fmt_utc(chrono::Utc::now());
    Json(json!({"message": acceptance_message(&s, &w, &issued), "tos_version": s.cfg.arena.compliance.tos_version}))
        .into_response()
}

pub async fn status(State(s): State<AppState>, Path(w): Path<String>) -> Response {
    let w = match wallet(&w) {
        Ok(w) => w,
        Err(r) => return r,
    };
    Json(json!({"accepted": accepted(&s, &w), "tos_version": s.cfg.arena.compliance.tos_version}))
        .into_response()
}

#[derive(Deserialize)]
pub struct Accept {
    wallet: String,
    message: String,
    /// base64 of the 64-byte ed25519 signature.
    signature: String,
}

pub async fn accept(State(s): State<AppState>, Json(a): Json<Accept>) -> Response {
    if let Some(r) = betting_off(&s) {
        return r;
    }
    let w = match wallet(&a.wallet) {
        Ok(w) => w,
        Err(r) => return r,
    };
    let Some(issued) = a.message.lines().find_map(|l| l.strip_prefix("Issued: ")) else {
        return bad(StatusCode::BAD_REQUEST, "message has no issue time");
    };
    if a.message != acceptance_message(&s, &w, issued) {
        return bad(
            StatusCode::BAD_REQUEST,
            "message is not the current acceptance text for this wallet",
        );
    }
    let age = parse_utc(issued).map(|t| chrono::Utc::now().timestamp() - t.timestamp());
    if !age.is_ok_and(|a| (-30..=MESSAGE_TTL_SECS).contains(&a)) {
        return bad(
            StatusCode::BAD_REQUEST,
            "acceptance message expired; request a new one",
        );
    }
    let sig = B64
        .decode(a.signature.trim())
        .ok()
        .and_then(|b| <[u8; 64]>::try_from(b).ok())
        .map(Signature::from);
    let Some(sig) = sig else {
        return bad(
            StatusCode::BAD_REQUEST,
            "signature must be base64 of 64 bytes",
        );
    };
    if !jlbrk_chain::tx::verify_wallet_signature(&w, a.message.as_bytes(), &sig) {
        return bad(
            StatusCode::UNAUTHORIZED,
            "signature does not verify for this wallet",
        );
    }
    let record = json!({"accepted_at": fmt_utc(chrono::Utc::now()), "age_ok": true,
                        "message": a.message, "signature": a.signature});
    let v = &s.cfg.arena.compliance.tos_version;
    if let Err(e) = s
        .log
        .with_store(|st| st.kv_put(&kv_key(v, &w), &record.to_string()))
    {
        return bad(StatusCode::INTERNAL_SERVER_ERROR, e.to_string());
    }
    Json(json!({"accepted": true, "tos_version": v})).into_response()
}

pub async fn quote(State(s): State<AppState>) -> Json<Value> {
    match s.market.as_ref().and_then(|m| m.quote()) {
        Some(q) => Json(json!({"enabled": true, "quote": q})),
        None => Json(json!({"enabled": false})),
    }
}

/// A wager: always one fixed $1 entry (one per wallet per match).
#[derive(Deserialize)]
pub struct Build {
    wallet: String,
    side: String,
}

fn ready(s: &AppState, w: &Pubkey) -> Result<std::sync::Arc<jlbrk_payout::ChainMarket>, Response> {
    if let Some(r) = betting_off(s) {
        return Err(r);
    }
    let m = s.market.clone().expect("checked above");
    if !accepted(s, w) {
        return Err(coded(
            StatusCode::FORBIDDEN,
            "terms_needed",
            "Accept the current Terms (18+) with this wallet first.",
        ));
    }
    Ok(m)
}

pub async fn build(State(s): State<AppState>, Json(b): Json<Build>) -> Response {
    let w = match wallet(&b.wallet) {
        Ok(w) => w,
        Err(r) => return r,
    };
    let m = match ready(&s, &w) {
        Ok(m) => m,
        Err(r) => return r,
    };
    let side = match b.side.as_str() {
        "attacker" => Side::Attacker,
        "defender" => Side::Defender,
        _ => return bad(StatusCode::BAD_REQUEST, "side must be attacker or defender"),
    };
    match m.build_bet(&w, side).await {
        Ok(tx) => Json(json!({"transaction": tx})).into_response(),
        Err(e) => market_error(&e),
    }
}

#[derive(Deserialize)]
pub struct Submit {
    wallet: String,
    /// base64 of the wallet-signed transaction.
    transaction: String,
}

pub async fn submit(State(s): State<AppState>, Json(b): Json<Submit>) -> Response {
    let w = match wallet(&b.wallet) {
        Ok(w) => w,
        Err(r) => return r,
    };
    let m = match ready(&s, &w) {
        Ok(m) => m,
        Err(r) => return r,
    };
    let Ok(wire) = B64.decode(b.transaction.trim()) else {
        return bad(StatusCode::BAD_REQUEST, "transaction must be base64");
    };
    match m.submit_bet(&w, &wire).await {
        Ok(sig) => Json(json!({"signature": sig.to_string()})).into_response(),
        Err(e) => market_error(&e),
    }
}
