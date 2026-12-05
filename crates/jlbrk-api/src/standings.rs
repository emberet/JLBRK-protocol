//! The Tower over HTTP: standings and agent files, rebuilt from the event
//! log on each request (the replay is authoritative; it is small). Floors are
//! a ranking signal, never betting odds. No prompt text is published.

use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use jlbrk_agents::card::AgentCard;
use jlbrk_core::event::EventKind;
use jlbrk_engine::roster::tower_log;
use jlbrk_report::Report;
use jlbrk_tower::{Tier, TowerAgent, TowerState};
use serde_json::{Value, json};

use crate::AppState;

type TowerLog = Vec<(String, EventKind)>;

fn replay(s: &AppState) -> Result<(Option<TowerState>, TowerLog), String> {
    let events = s.log.with_store(tower_log).map_err(|e| e.to_string())?;
    let state = jlbrk_tower::fold(events.iter().map(|(e, k)| (e.as_str(), k)))
        .map_err(|e| e.to_string())?;
    Ok((state, events))
}

fn agent_json(t: &TowerState, a: &TowerAgent, rank: Option<usize>, holder: Option<&str>) -> Value {
    let tier = t.tier_of(a);
    let upper = matches!(tier, Tier::Upper | Tier::Master);
    json!({
        "tier": tier.as_str(),
        "placed": a.placed,
        "marks": a.marks,
        "upper": upper.then_some(json!({"wins": a.upper_wins, "losses": a.upper_losses})),
        "shot": a.shot_since.is_some(),
        "rank": rank,
        "agent_id": a.agent_id,
        "side": a.side,
        "version": a.version,
        "floor": a.floor,
        "best_floor": a.best_floor,
        "wins": a.wins,
        "losses": a.losses,
        "streak": a.streak,
        "active": a.active,
        "joined_epoch": a.joined_epoch,
        "last_epoch": a.last_epoch,
        "parent": a.parent,
        "jason": holder == Some(a.agent_id.as_str()),
    })
}

/// `GET /api/tower`
pub async fn tower(State(s): State<AppState>) -> Response {
    let (state, events) = match replay(&s) {
        Ok(v) => v,
        Err(e) => return (StatusCode::INTERNAL_SERVER_ERROR, e).into_response(),
    };
    let Some(t) = state else {
        return Json(json!({
            "enabled": s.cfg.arena.tower.enabled,
            "open": false,
            "floors": s.cfg.arena.tower.floors,
            "standings": [],
            "retired": [],
        }))
        .into_response();
    };
    let holder = t.holder_id();
    let standings: Vec<Value> = t
        .ranking()
        .iter()
        .enumerate()
        .map(|(i, a)| agent_json(&t, a, Some(i + 1), holder))
        .collect();
    let retired: Vec<Value> = t
        .retired()
        .iter()
        .map(|a| agent_json(&t, a, None, holder))
        .collect();
    let recent: Vec<Value> = events
        .iter()
        .rev()
        .filter_map(|(epoch, k)| match k {
            EventKind::TowerUpdated(u) => Some(json!({"epoch_id": epoch, "update": u})),
            _ => None,
        })
        .take(12)
        .collect();
    Json(json!({
        "enabled": s.cfg.arena.tower.enabled,
        "open": true,
        "floors": t.rules.floors,
        "rules": t.rules,
        "opened_before_epoch": t.opened_before_epoch,
        "season": t.season,
        "summit_in": t.summit_in(),
        "jason": t.jason,
        "standings": standings,
        "retired": retired,
        "current": t.current,
        "recent": recent,
    }))
    .into_response()
}

/// `GET /api/agents/{id}`: record, match history, versions and lineage.
pub async fn agent(State(s): State<AppState>, Path(id): Path<String>) -> Response {
    let (state, events) = match replay(&s) {
        Ok(v) => v,
        Err(e) => return (StatusCode::INTERNAL_SERVER_ERROR, e).into_response(),
    };
    let standing = state.as_ref().and_then(|t| {
        let rank = t.ranking().iter().position(|a| a.agent_id == id);
        t.agent(&id)
            .map(|a| agent_json(t, a, rank.map(|r| r + 1), t.holder_id()))
    });
    let mut matches = Vec::new();
    let mut versions = Vec::new();
    let mut tower_epochs = std::collections::BTreeSet::new();
    for (epoch, k) in &events {
        match k {
            EventKind::TowerUpdated(u) => {
                let (me, other, won) = if u.winner.agent_id == id {
                    (&u.winner, &u.loser, true)
                } else if u.loser.agent_id == id {
                    (&u.loser, &u.winner, false)
                } else {
                    continue;
                };
                tower_epochs.insert(epoch.clone());
                matches.push(json!({
                    "epoch_id": epoch,
                    "epoch_number": u.epoch_number,
                    "won": won,
                    "side": me.side,
                    "opponent": other.agent_id,
                    "from_floor": me.from_floor,
                    "to_floor": me.to_floor,
                    "decisive": u.decisive,
                    "retired": u.retired.as_deref() == Some(id.as_str()),
                    "bout": u.bout,
                    "stake": u.stake,
                    "rank_after": me.rank_after,
                    "sent_down": me.sent_down,
                    "placement": me.placement,
                    "report": format!("/reports/{epoch}"),
                }));
            }
            EventKind::EvolutionApplied(e) if e.agent_id == id => versions.push(json!({
                "epoch_id": epoch,
                "job": e.job,
                "version": e.version,
                "fallback": e.fallback,
            })),
            _ => {}
        }
    }
    // Matches from before the Tower opened (or not recorded by it), from reports.
    let index = s
        .log
        .with_store(|st| st.report_index(500))
        .unwrap_or_default();
    for (epoch, _, _) in index {
        if tower_epochs.contains(&epoch) {
            continue;
        }
        let Some(r) = s
            .log
            .with_store(|st| st.report(&epoch).ok().flatten())
            .and_then(|j| serde_json::from_str::<Report>(&j).ok())
        else {
            continue;
        };
        let (side, other) = if r.agents.attacker.agent_id == id {
            ("attacker", &r.agents.defender)
        } else if r.agents.defender.agent_id == id {
            ("defender", &r.agents.attacker)
        } else {
            continue;
        };
        matches.push(json!({
            "epoch_id": r.epoch_id,
            "epoch_number": r.epoch_number,
            "won": r.outcome.winner == side,
            "side": side,
            "opponent": other.agent_id,
            "from_floor": null,
            "to_floor": null,
            "decisive": null,
            "retired": false,
            "report": format!("/reports/{}", r.epoch_id),
        }));
    }
    matches.sort_by_key(|m| std::cmp::Reverse(m["epoch_number"].as_u64().unwrap_or(0)));

    // The latest card on record: public facts only, never the prompt text.
    let version = standing
        .as_ref()
        .and_then(|v| v["version"].as_u64())
        .map(|v| v as u32);
    let card: Option<AgentCard> = version.and_then(|v| {
        s.log
            .with_store(|st| st.card(&format!("{id}@v{v}")).ok().flatten())
            .and_then(|j| serde_json::from_str(&j).ok())
    });
    if standing.is_none() && matches.is_empty() {
        return (StatusCode::NOT_FOUND, "no such agent").into_response();
    }
    Json(json!({
        "agent_id": id,
        "standing": standing,
        "card": card.map(|c| json!({
            "side": c.side,
            "version": c.version,
            "lineage": c.lineage,
            "style_notes": c.style_notes,
            "preferred_subagents": c.bounded_config.preferred_subagents,
            "effort": c.bounded_config.effort.as_str(),
            "card_hash": c.content_hash(),
        })),
        "matches": matches,
        "versions": versions,
    }))
    .into_response()
}
