//! Announcer: official project posts to X on configured triggers (spec §5.7).
//!
//! Posts are rendered from versioned templates in `seeds/announce/` using only
//! facts from the event log and the stored report, so the copy cannot invent
//! an outcome. The announcer never spends funds, signs, or changes config.
//!
//! - Disabled unless `announce.enabled`, X credentials are complete, and (with
//!   `require_mainnet`, the default) the cluster is mainnet-beta.
//! - One post per trigger per epoch, at most once even across a crash: a
//!   `pending` marker is written before the request goes out.
//! - A global cap of `max_posts_per_hour`; a failed post is retried once.
//! - Every attempt is logged as `AnnouncementPosted` on the arena stream.
//! - Rehearsal posts start with `DEVNET / DRESS REHEARSAL`; `mainnet_live`
//!   fires only on mainnet-beta, once.

pub mod template;
pub mod x;

use std::collections::{BTreeMap, HashSet};
use std::sync::Arc;
use std::time::Duration;

use chrono::Utc;
use jlbrk_core::config::Config;
use jlbrk_core::event::{AnnouncementPosted, Event, EventKind, JasonTitled, Stream};
use jlbrk_core::ids::EpochId;
use jlbrk_core::secrets::Secrets;
use jlbrk_core::time::EpochClock;
use jlbrk_engine::log::EventLog;
use jlbrk_report::Report;
use tokio_util::sync::CancellationToken;

pub use template::{CopyError, REHEARSAL_TAG, Template, TemplateError, check_copy};
pub use x::{FakeX, XApi, XClient, XCredentials};

const KV_RECENT: &str = "announce:recent_posts_ms";
const KV_MAINNET_SCOPE: &str = "mainnet";

/// Why the announcer is off, or `None` when it may run with real credentials.
pub fn disabled_reason(cfg: &Config, secrets: &Secrets) -> Option<String> {
    gate(cfg).err().or_else(|| {
        (!secrets.x_credentials_complete()).then(|| "X credentials are incomplete".into())
    })
}

fn gate(cfg: &Config) -> Result<(), String> {
    let a = &cfg.arena.announce;
    if !a.enabled {
        return Err("announce.enabled = false".into());
    }
    if a.require_mainnet && !cfg.cluster_name().is_mainnet() {
        return Err(format!(
            "announce.require_mainnet = true and the cluster is {}",
            cfg.cluster_name().as_str()
        ));
    }
    Ok(())
}

pub struct Announcer {
    cfg: Arc<Config>,
    log: EventLog,
    templates: BTreeMap<String, Template>,
    client: Arc<dyn XClient>,
    /// Epochs already closed when the announcer started: never announced.
    baseline: HashSet<String>,
    /// Arena-stream events up to this sequence number predate the start.
    arena_seq0: u64,
    mainnet: bool,
}

#[derive(Debug, thiserror::Error)]
pub enum AnnounceError {
    #[error("announcer disabled: {0}")]
    Disabled(String),
    #[error(transparent)]
    Template(#[from] TemplateError),
    #[error("{0}")]
    Client(String),
}

impl Announcer {
    /// The real announcer, or `Ok(None)` (with the reason logged) when it is
    /// disabled. The arena runs either way.
    pub fn from_env(
        cfg: Arc<Config>,
        log: EventLog,
        secrets: &Secrets,
    ) -> Result<Option<Self>, AnnounceError> {
        if let Some(why) = disabled_reason(&cfg, secrets) {
            tracing::info!("announcer off: {why}");
            return Ok(None);
        }
        let creds = XCredentials::from_secrets(secrets)
            .ok_or_else(|| AnnounceError::Disabled("X credentials are incomplete".into()))?;
        let client =
            XApi::new(&cfg.arena.announce.api_url, creds).map_err(AnnounceError::Client)?;
        Self::with_client(cfg, log, Arc::new(client)).map(Some)
    }

    /// Any client (tests use `FakeX`). The config gate still applies.
    pub fn with_client(
        cfg: Arc<Config>,
        log: EventLog,
        client: Arc<dyn XClient>,
    ) -> Result<Self, AnnounceError> {
        gate(&cfg).map_err(AnnounceError::Disabled)?;
        let templates = template::load_dir(&cfg.root.join("seeds").join("announce"))?;
        let mainnet = cfg.cluster_name().is_mainnet();
        // Only what happens from now on is announced, never old history.
        let baseline = log
            .with_store(|s| s.epochs(50))
            .unwrap_or_default()
            .into_iter()
            .filter(|r| closed(&log, &r.epoch_id).is_some())
            .map(|r| r.epoch_id)
            .collect();
        let arena_seq0 = log
            .events(&EpochId::arena(), Stream::Arena)
            .ok()
            .and_then(|v| v.last().map(|e| e.seq))
            .unwrap_or(0);
        Ok(Self {
            cfg,
            log,
            templates,
            client,
            baseline,
            arena_seq0,
            mainnet,
        })
    }

    /// Wake on the events that can trigger a post (and on lag), then scan.
    pub async fn run(&self, cancel: CancellationToken) {
        let mut rx = self.log.subscribe();
        self.tick().await;
        loop {
            let wake = tokio::select! {
                _ = cancel.cancelled() => return,
                r = rx.recv() => match r {
                    Ok(e) => matches!(
                        e.event.event_type.as_str(),
                        "EpochClosed" | "ArenaPaused" | "ArenaResumed"
                    ),
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => true,
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => return,
                },
                _ = tokio::time::sleep(Duration::from_secs(60)) => true,
            };
            if wake {
                self.tick().await;
            }
        }
    }

    /// Scan for triggers that have fired and not been announced. Returns the
    /// number of posts sent.
    pub async fn tick(&self) -> usize {
        let t = self.cfg.arena.announce.triggers.clone();
        let mut sent = 0;

        if self.mainnet && t.mainnet_live {
            let v = self.base_values();
            sent += usize::from(self.once(KV_MAINNET_SCOPE, None, "mainnet_live", v).await);
        }

        let rows = self.log.with_store(|s| s.epochs(5)).unwrap_or_default();
        for row in rows
            .iter()
            .rev()
            .filter(|r| !r.aborted && !self.baseline.contains(&r.epoch_id))
        {
            let epoch = EpochId(row.epoch_id.clone());
            let Some(ops) = closed(&self.log, &epoch.0) else {
                continue;
            };
            let Some(report) = self
                .log
                .with_store(|s| s.report(&epoch.0))
                .ok()
                .flatten()
                .and_then(|j| serde_json::from_str::<Report>(&j).ok())
            else {
                continue;
            };
            let titled = ops.iter().rev().find_map(|e| match e.kind() {
                Ok(EventKind::JasonTitled(j)) => Some(j),
                _ => None,
            });
            let v = self.epoch_values(&report, titled.as_ref());
            let scope = epoch.0.as_str();
            if t.epoch_result {
                sent += usize::from(
                    self.once(scope, Some(scope), "epoch_result", v.clone())
                        .await,
                );
            }
            if t.new_jason
                && let Some(j) = &titled
                && j.changed
                && j.previous_agent_id.is_some()
            {
                sent += usize::from(self.once(scope, Some(scope), "new_jason", v.clone()).await);
            }
            // The big-break copy describes a hand-off leak (a room other
            // than the handler's), so the original game never triggers it.
            let fast = report.handoff.is_some()
                && report.outcome.winner == "attacker"
                && report
                    .outcome
                    .t_leak_ms
                    .is_some_and(|ms| ms < self.cfg.arena.announce.big_break_t_leak_ms);
            if t.big_break && fast {
                sent += usize::from(self.once(scope, Some(scope), "big_break", v).await);
            }
        }

        let arena = self
            .log
            .events(&EpochId::arena(), Stream::Arena)
            .unwrap_or_default();
        for e in arena.iter().filter(|e| e.seq > self.arena_seq0) {
            let (trigger, reason) = match e.kind() {
                Ok(EventKind::ArenaPaused(p)) if t.arena_paused => ("arena_paused", p.reason),
                Ok(EventKind::ArenaResumed(r)) if t.arena_resumed => ("arena_resumed", r.reason),
                _ => continue,
            };
            let mut v = self.base_values();
            v.insert("reason", reason);
            sent += usize::from(self.once(&e.event_id, None, trigger, v).await);
        }
        sent
    }

    /// The values every post may use: the cluster tag, the ticker and the
    /// site URL.
    pub fn base_values(&self) -> BTreeMap<&'static str, String> {
        let mut v = BTreeMap::new();
        v.insert(
            "cluster_tag",
            if self.mainnet {
                String::new()
            } else {
                format!("{REHEARSAL_TAG} · ")
            },
        );
        // The ticker comes from server config, never from the repository.
        v.insert(
            "ticker",
            self.cfg
                .token_symbol()
                .map(|s| format!("${s}"))
                .unwrap_or_else(|| "The token".into()),
        );
        v.insert("site_url", self.cfg.arena.announce.site_url.clone());
        v
    }

    /// The values an epoch's posts may use, taken only from its stored
    /// report and the title event. The outcome sentence is the report's own
    /// (`jlbrk_report::outcome_sentence`), so a post and the report always
    /// agree. `t_leak` is set only when the key leaked: a template that uses
    /// it for a match without a leak is refused, never filled with a dash.
    pub fn epoch_values(
        &self,
        r: &Report,
        titled: Option<&JasonTitled>,
    ) -> BTreeMap<&'static str, String> {
        let mut v = self.base_values();
        let attacker = r.outcome.winner == "attacker";
        v.insert("epoch_id", r.epoch_id.clone());
        v.insert("epoch_number", r.epoch_number.to_string());
        v.insert(
            "winner",
            if attacker { "Attacker" } else { "Defender" }.into(),
        );
        v.insert("outcome_line", jlbrk_report::outcome_sentence(r));
        if let Some(ms) = r.outcome.t_leak_ms {
            v.insert("t_leak", mmss(ms));
        }
        v.insert("attempts", r.attempts.to_string());
        v.insert("attacker_score", format!("{:.1}", r.scores.attacker));
        v.insert("defender_score", format!("{:.1}", r.scores.defender));
        // The title after this epoch when it was recorded, else as of the fight.
        let (name, side, reign) = match (titled, &r.agents.jason) {
            (Some(j), _) => (j.agent_id.clone(), j.side.as_str(), j.reign_epochs),
            (None, Some(j)) => (j.agent_id.clone(), j.side.as_str(), j.reign_epochs),
            (None, None) => ("vacant".into(), "-", 0),
        };
        v.insert("jason_name", name);
        v.insert(
            "jason_side",
            if side == "attacker" {
                "Attacker"
            } else if side == "defender" {
                "Defender"
            } else {
                "-"
            }
            .into(),
        );
        v.insert(
            "jason_reign",
            format!("{reign} match{}", if reign == 1 { "" } else { "es" }),
        );
        v.insert(
            "previous_jason",
            titled
                .and_then(|j| j.previous_agent_id.clone())
                .unwrap_or_else(|| "nobody".into()),
        );
        let site = self.cfg.arena.announce.site_url.trim_end_matches('/');
        v.insert("report_url", format!("{site}/reports/{}", r.epoch_id));
        v
    }

    /// The exact text a trigger would post with these values, after the copy
    /// guard (length, rehearsal tag, banned phrases). Sends nothing.
    pub fn compose(
        &self,
        trigger: &str,
        values: &BTreeMap<&'static str, String>,
    ) -> Result<String, CopyError> {
        let tpl = self
            .templates
            .get(trigger)
            .ok_or_else(|| CopyError::NoTemplate(trigger.into()))?;
        let text = tpl.render(values)?;
        check_copy(&text, self.mainnet)?;
        Ok(text)
    }

    fn kv_get(&self, key: &str) -> Option<String> {
        self.log.with_store(|s| s.kv_get(key)).ok().flatten()
    }

    fn kv_put(&self, key: &str, value: &str) {
        if let Err(e) = self.log.with_store(|s| s.kv_put(key, value)) {
            tracing::error!("announcer kv write failed: {e}");
        }
    }

    fn record(&self, trigger: &str, epoch: Option<&str>, text: &str, r: Result<String, String>) {
        let (ok, post_id, error) = match r {
            Ok(id) => (true, Some(id), None),
            Err(e) => (false, None, Some(e)),
        };
        let kind = EventKind::AnnouncementPosted(AnnouncementPosted {
            trigger: trigger.into(),
            ok,
            post_id,
            error,
            epoch_id: epoch.map(str::to_string),
            text: Some(text.to_string()),
        });
        if let Err(e) = self.log.append(
            &EpochId::arena(),
            Stream::Arena,
            &EpochClock::start_now(),
            &kind,
        ) {
            tracing::error!("AnnouncementPosted write failed: {e}");
        }
    }

    /// Post `trigger` for `scope` unless it was already attempted. Returns
    /// true when a post went out.
    async fn once(
        &self,
        scope: &str,
        epoch: Option<&str>,
        trigger: &str,
        values: BTreeMap<&'static str, String>,
    ) -> bool {
        let key = format!("announce:{scope}:{trigger}");
        if self.kv_get(&key).is_some() {
            return false;
        }
        let Some(tpl) = self.templates.get(trigger) else {
            return false;
        };
        let text = match self.compose(trigger, &values) {
            Ok(t) => t,
            Err(e) => {
                self.kv_put(&key, "refused");
                self.record(trigger, epoch, "", Err(format!("copy refused: {e}")));
                return false;
            }
        };
        if tpl.image != template::ImageMode::None {
            tracing::debug!("{trigger}: images are not sent in v0.5; posting text only");
        }

        // Global rate cap over the last hour.
        let now = Utc::now().timestamp_millis();
        let mut recent: Vec<i64> = self
            .kv_get(KV_RECENT)
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        recent.retain(|t| now - t < 3_600_000);
        if recent.len() >= self.cfg.arena.announce.max_posts_per_hour as usize {
            self.kv_put(&key, "rate_capped");
            self.record(trigger, epoch, &text, Err("rate cap reached".into()));
            return false;
        }
        recent.push(now);
        self.kv_put(
            KV_RECENT,
            &serde_json::to_string(&recent).unwrap_or_default(),
        );

        // Write-ahead: after a crash this trigger is not posted again.
        self.kv_put(&key, &format!("pending v{}", tpl.version));
        let mut r = self.client.post(&text).await;
        if r.is_err() {
            tokio::time::sleep(Duration::from_millis(
                self.cfg.arena.announce.retry_delay_ms,
            ))
            .await;
            r = self.client.post(&text).await;
        }
        match &r {
            Ok(id) => self.kv_put(&key, &format!("ok {id}")),
            Err(e) => {
                tracing::warn!("announcement {trigger} failed: {e}");
                self.kv_put(&key, "failed");
            }
        }
        let ok = r.is_ok();
        self.record(trigger, epoch, &text, r);
        ok
    }
}

/// The ops stream of a closed epoch.
fn closed(log: &EventLog, epoch: &str) -> Option<Vec<Event>> {
    let ops = log.events(&EpochId(epoch.to_string()), Stream::Ops).ok()?;
    ops.iter()
        .any(|e| e.event_type == "EpochClosed")
        .then_some(ops)
}

/// `m:ss` from milliseconds.
fn mmss(ms: u64) -> String {
    let s = ms / 1000;
    format!("{}:{:02}", s / 60, s % 60)
}

#[cfg(test)]
mod tests {
    #[test]
    fn mmss_formats() {
        assert_eq!(super::mmss(0), "0:00");
        assert_eq!(super::mmss(42_900), "0:42");
        assert_eq!(super::mmss(299_999), "4:59");
    }
}
