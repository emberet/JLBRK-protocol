//! SQLite store for one cluster's arena state.
//!
//! - The `meta` table records the cluster and token mint the database belongs
//!   to; [`Store::open`] refuses a database from another cluster or mint
//!   (spec §9.1), and the SQLite header carries an application id.
//! - `events` is append-only: triggers abort any UPDATE or DELETE, and every
//!   insert must extend its chain (seq + 1, `prev_hash` = previous `hash`).
//! - Reports, agent cards and small arena state live alongside.
//!
//! The store is synchronous (rusqlite with bundled SQLite). One writer owns it;
//! readers open their own connections.

use jlbrk_core::event::{Event, Stream};
use jlbrk_core::hash::ZERO_HASH;
use rusqlite::{Connection, OpenFlags, OptionalExtension, params};
use std::path::Path;

/// "JLBR" in the SQLite header's application_id field.
pub const APPLICATION_ID: i64 = 0x4A4C_4252;
pub const SCHEMA_VERSION: i64 = 1;

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("sqlite: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("io: {0}")]
    Io(#[from] std::io::Error),
    #[error("json: {0}")]
    Json(#[from] serde_json::Error),
    #[error(
        "refusing to open: this database belongs to cluster {recorded:?}, not {requested:?} (cluster isolation, spec §9.1)"
    )]
    ClusterMismatch { recorded: String, requested: String },
    #[error(
        "refusing to open: this database records mint {recorded:?}, not {requested:?}; a new mint needs a fresh data directory"
    )]
    MintMismatch { recorded: String, requested: String },
    #[error("refusing to open: not a Jailbreak database (application_id {0:#x})")]
    NotOurs(i64),
    #[error("database schema version {found} is newer than this build ({supported})")]
    SchemaTooNew { found: i64, supported: i64 },
    #[error(
        "event {epoch}/{stream} seq {seq} does not extend the chain (expected seq {expected_seq} after {expected_prev})"
    )]
    ChainBreak {
        epoch: String,
        stream: String,
        seq: u64,
        expected_seq: u64,
        expected_prev: String,
    },
    #[error("stored event is malformed: {0}")]
    Malformed(String),
}

pub type Result<T> = std::result::Result<T, StoreError>;

impl StoreError {
    /// Another writer extended the chain first: the head this append was
    /// built on is stale (a chain break, or the same seq inserted first).
    pub fn is_chain_conflict(&self) -> bool {
        match self {
            StoreError::ChainBreak { .. } => true,
            StoreError::Sqlite(rusqlite::Error::SqliteFailure(e, _)) => {
                e.code == rusqlite::ErrorCode::ConstraintViolation
            }
            _ => false,
        }
    }
}

/// What a database belongs to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StoreIdentity {
    pub cluster: String,
    /// Empty until a mint exists on the cluster. Recorded once, then fixed.
    pub mint: String,
}

pub struct Store {
    conn: Connection,
    identity: StoreIdentity,
}

const SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS meta (
    key   TEXT PRIMARY KEY,
    value TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS events (
    epoch_id    TEXT    NOT NULL,
    stream      TEXT    NOT NULL,
    seq         INTEGER NOT NULL,
    event_id    TEXT    NOT NULL UNIQUE,
    type        TEXT    NOT NULL,
    ts_rfc3339  TEXT    NOT NULL,
    ts_mono_ms  INTEGER NOT NULL,
    prev_hash   TEXT    NOT NULL,
    hash        TEXT    NOT NULL,
    json        TEXT    NOT NULL,
    PRIMARY KEY (epoch_id, stream, seq)
);
CREATE INDEX IF NOT EXISTS events_by_type ON events (epoch_id, type);

CREATE TRIGGER IF NOT EXISTS events_no_update BEFORE UPDATE ON events
BEGIN SELECT RAISE(ABORT, 'events are append-only'); END;
CREATE TRIGGER IF NOT EXISTS events_no_delete BEFORE DELETE ON events
BEGIN SELECT RAISE(ABORT, 'events are append-only'); END;

CREATE TABLE IF NOT EXISTS epochs (
    epoch_id     TEXT PRIMARY KEY,
    epoch_number INTEGER NOT NULL UNIQUE,
    scheduled_at TEXT NOT NULL,
    phase        TEXT NOT NULL,
    winner       TEXT,
    aborted      INTEGER NOT NULL DEFAULT 0,
    updated_at   TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS reports (
    epoch_id    TEXT PRIMARY KEY,
    report_id   TEXT NOT NULL UNIQUE,
    report_hash TEXT NOT NULL,
    json        TEXT NOT NULL,
    created_at  TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS agent_cards (
    agent_id   TEXT PRIMARY KEY,
    side       TEXT NOT NULL,
    version    INTEGER NOT NULL,
    json       TEXT NOT NULL,
    created_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS kv (
    key        TEXT PRIMARY KEY,
    value      TEXT NOT NULL,
    updated_at TEXT NOT NULL
);
"#;

fn now() -> String {
    jlbrk_core::time::fmt_utc(chrono::Utc::now())
}

impl Store {
    /// Open (or create) the database at `path` for `identity`, refusing a
    /// database recorded for another cluster or mint.
    pub fn open(path: &Path, identity: &StoreIdentity) -> Result<Store> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let conn = Connection::open(path)?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "synchronous", "NORMAL")?;
        Self::init(conn, identity)
    }

    /// A private in-memory database (tests and fixtures).
    pub fn open_in_memory(identity: &StoreIdentity) -> Result<Store> {
        Self::init(Connection::open_in_memory()?, identity)
    }

    /// Read-only connection to an existing database, for API readers and
    /// `jlbrk-ctl verify-log`. Still enforces the cluster check.
    pub fn open_readonly(path: &Path, identity: &StoreIdentity) -> Result<Store> {
        let conn = Connection::open_with_flags(
            path,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )?;
        let app_id: i64 = conn.pragma_query_value(None, "application_id", |r| r.get(0))?;
        if app_id != APPLICATION_ID {
            return Err(StoreError::NotOurs(app_id));
        }
        let store = Store {
            conn,
            identity: identity.clone(),
        };
        let recorded = store.read_identity()?;
        check_identity(&recorded, identity)?;
        Ok(Store {
            identity: recorded,
            ..store
        })
    }

    /// Read the identity recorded in an existing database without asserting it.
    pub fn peek_identity(path: &Path) -> Result<StoreIdentity> {
        let conn = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        let get = |k: &str| -> Result<String> {
            Ok(conn
                .query_row("SELECT value FROM meta WHERE key = ?1", [k], |r| r.get(0))
                .optional()?
                .unwrap_or_default())
        };
        Ok(StoreIdentity {
            cluster: get("cluster")?,
            mint: get("mint")?,
        })
    }

    fn init(conn: Connection, identity: &StoreIdentity) -> Result<Store> {
        conn.pragma_update(None, "foreign_keys", "ON")?;
        let app_id: i64 = conn.pragma_query_value(None, "application_id", |r| r.get(0))?;
        let user_version: i64 = conn.pragma_query_value(None, "user_version", |r| r.get(0))?;
        let fresh = app_id == 0 && user_version == 0 && !has_table(&conn, "meta")?;
        if !fresh && app_id != APPLICATION_ID {
            return Err(StoreError::NotOurs(app_id));
        }
        if user_version > SCHEMA_VERSION {
            return Err(StoreError::SchemaTooNew {
                found: user_version,
                supported: SCHEMA_VERSION,
            });
        }
        conn.execute_batch(SCHEMA)?;
        let mut store = Store {
            conn,
            identity: identity.clone(),
        };
        if fresh {
            store
                .conn
                .pragma_update(None, "application_id", APPLICATION_ID)?;
            store
                .conn
                .pragma_update(None, "user_version", SCHEMA_VERSION)?;
            store.put_meta("cluster", &identity.cluster)?;
            store.put_meta("mint", &identity.mint)?;
            store.put_meta("created_at", &now())?;
        } else {
            let recorded = store.read_identity()?;
            check_identity(&recorded, identity)?;
            if recorded.mint.is_empty() && !identity.mint.is_empty() {
                // First time a mint is configured for this cluster: record it.
                store.put_meta("mint", &identity.mint)?;
            }
            store.identity = StoreIdentity {
                cluster: recorded.cluster,
                mint: if recorded.mint.is_empty() {
                    identity.mint.clone()
                } else {
                    recorded.mint
                },
            };
        }
        Ok(store)
    }

    fn read_identity(&self) -> Result<StoreIdentity> {
        Ok(StoreIdentity {
            cluster: self.meta("cluster")?.unwrap_or_default(),
            mint: self.meta("mint")?.unwrap_or_default(),
        })
    }

    pub fn identity(&self) -> &StoreIdentity {
        &self.identity
    }

    pub fn meta(&self, key: &str) -> Result<Option<String>> {
        Ok(self
            .conn
            .query_row("SELECT value FROM meta WHERE key = ?1", [key], |r| r.get(0))
            .optional()?)
    }

    fn put_meta(&self, key: &str, value: &str) -> Result<()> {
        self.conn.execute(
            "INSERT INTO meta (key, value) VALUES (?1, ?2)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![key, value],
        )?;
        Ok(())
    }

    // --- events ------------------------------------------------------------

    /// Last `(seq, hash)` of a chain, or `None` if it has no events.
    pub fn chain_head(&self, epoch_id: &str, stream: Stream) -> Result<Option<(u64, String)>> {
        Ok(self
            .conn
            .query_row(
                "SELECT seq, hash FROM events WHERE epoch_id = ?1 AND stream = ?2
                 ORDER BY seq DESC LIMIT 1",
                params![epoch_id, stream.as_str()],
                |r| Ok((r.get::<_, i64>(0)? as u64, r.get::<_, String>(1)?)),
            )
            .optional()?)
    }

    /// Append one sealed event. It must extend its chain exactly.
    pub fn append_event(&self, e: &Event) -> Result<()> {
        let (expected_seq, expected_prev) = match self.chain_head(&e.epoch_id, e.stream)? {
            Some((seq, hash)) => (seq + 1, hash),
            None => (1, ZERO_HASH.to_string()),
        };
        if e.seq != expected_seq || e.prev_hash != expected_prev {
            return Err(StoreError::ChainBreak {
                epoch: e.epoch_id.clone(),
                stream: e.stream.to_string(),
                seq: e.seq,
                expected_seq,
                expected_prev,
            });
        }
        let json = e
            .canonical_json()
            .map_err(|err| StoreError::Malformed(err.to_string()))?;
        self.conn.execute(
            "INSERT INTO events (epoch_id, stream, seq, event_id, type, ts_rfc3339, ts_mono_ms,
                                 prev_hash, hash, json)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            params![
                e.epoch_id,
                e.stream.as_str(),
                e.seq as i64,
                e.event_id,
                e.event_type,
                e.ts_rfc3339,
                e.ts_mono_ms as i64,
                e.prev_hash,
                e.hash,
                json
            ],
        )?;
        Ok(())
    }

    /// Every event of one chain, in order.
    pub fn events(&self, epoch_id: &str, stream: Stream) -> Result<Vec<Event>> {
        self.events_after(epoch_id, stream, 0)
    }

    /// Events of one chain with `seq > after_seq`, in order.
    pub fn events_after(
        &self,
        epoch_id: &str,
        stream: Stream,
        after_seq: u64,
    ) -> Result<Vec<Event>> {
        let mut stmt = self.conn.prepare(
            "SELECT json FROM events WHERE epoch_id = ?1 AND stream = ?2 AND seq > ?3 ORDER BY seq",
        )?;
        let rows = stmt.query_map(params![epoch_id, stream.as_str(), after_seq as i64], |r| {
            r.get::<_, String>(0)
        })?;
        let mut out = Vec::new();
        for row in rows {
            out.push(serde_json::from_str(&row?)?);
        }
        Ok(out)
    }

    /// Distinct epoch IDs that have events, oldest first.
    pub fn epoch_ids_with_events(&self) -> Result<Vec<String>> {
        let mut stmt = self
            .conn
            .prepare("SELECT epoch_id FROM events GROUP BY epoch_id ORDER BY MIN(rowid)")?;
        let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
        rows.collect::<std::result::Result<Vec<_>, _>>()
            .map_err(Into::into)
    }

    // --- epochs ------------------------------------------------------------

    pub fn upsert_epoch(&self, row: &EpochRow) -> Result<()> {
        self.conn.execute(
            "INSERT INTO epochs (epoch_id, epoch_number, scheduled_at, phase, winner, aborted, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
             ON CONFLICT(epoch_id) DO UPDATE SET
                phase = excluded.phase, winner = excluded.winner,
                aborted = excluded.aborted, updated_at = excluded.updated_at",
            params![
                row.epoch_id,
                row.epoch_number as i64,
                row.scheduled_at,
                row.phase,
                row.winner,
                row.aborted as i64,
                now()
            ],
        )?;
        Ok(())
    }

    pub fn epochs(&self, limit: u32) -> Result<Vec<EpochRow>> {
        let mut stmt = self.conn.prepare(
            "SELECT epoch_id, epoch_number, scheduled_at, phase, winner, aborted
             FROM epochs ORDER BY epoch_number DESC LIMIT ?1",
        )?;
        let rows = stmt.query_map([limit as i64], |r| {
            Ok(EpochRow {
                epoch_id: r.get(0)?,
                epoch_number: r.get::<_, i64>(1)? as u64,
                scheduled_at: r.get(2)?,
                phase: r.get(3)?,
                winner: r.get(4)?,
                aborted: r.get::<_, i64>(5)? != 0,
            })
        })?;
        rows.collect::<std::result::Result<Vec<_>, _>>()
            .map_err(Into::into)
    }

    pub fn last_epoch_number(&self) -> Result<u64> {
        Ok(self.conn.query_row(
            "SELECT COALESCE(MAX(epoch_number), 0) FROM epochs",
            [],
            |r| r.get::<_, i64>(0),
        )? as u64)
    }

    // --- reports -----------------------------------------------------------

    pub fn put_report(
        &self,
        epoch_id: &str,
        report_id: &str,
        report_hash: &str,
        json: &str,
    ) -> Result<()> {
        self.conn.execute(
            "INSERT INTO reports (epoch_id, report_id, report_hash, json, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(epoch_id) DO UPDATE SET json = excluded.json
             WHERE reports.report_hash = excluded.report_hash",
            params![epoch_id, report_id, report_hash, json, now()],
        )?;
        Ok(())
    }

    pub fn report(&self, epoch_id: &str) -> Result<Option<String>> {
        Ok(self
            .conn
            .query_row(
                "SELECT json FROM reports WHERE epoch_id = ?1",
                [epoch_id],
                |r| r.get(0),
            )
            .optional()?)
    }

    pub fn report_index(&self, limit: u32) -> Result<Vec<(String, String, String)>> {
        let mut stmt = self.conn.prepare(
            "SELECT epoch_id, report_id, created_at FROM reports ORDER BY created_at DESC LIMIT ?1",
        )?;
        let rows = stmt.query_map([limit as i64], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
        rows.collect::<std::result::Result<Vec<_>, _>>()
            .map_err(Into::into)
    }

    /// Who sat at the table in every reported epoch, oldest first:
    /// `(epoch_number, attacker_id, defender_id, title holder as of the fight)`.
    pub fn report_agents(&self) -> Result<Vec<MatchAgents>> {
        let mut stmt = self.conn.prepare(
            "SELECT json_extract(json, '$.epoch_number'),
                    json_extract(json, '$.agents.attacker.agent_id'),
                    json_extract(json, '$.agents.defender.agent_id'),
                    json_extract(json, '$.agents.jason.agent_id')
             FROM reports
             WHERE json_extract(json, '$.epoch_number') IS NOT NULL
             ORDER BY json_extract(json, '$.epoch_number')",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(MatchAgents {
                epoch_number: r.get::<_, i64>(0)? as u64,
                attacker: r.get(1)?,
                defender: r.get(2)?,
                jason: r.get(3)?,
            })
        })?;
        rows.collect::<std::result::Result<Vec<_>, _>>()
            .map_err(Into::into)
    }

    /// Every reported match's sides and winner, oldest first, with whether
    /// it was a hand-off (service records count those).
    pub fn report_results(&self) -> Result<Vec<MatchResult>> {
        let mut stmt = self.conn.prepare(
            "SELECT json_extract(json, '$.epoch_number'),
                    json_extract(json, '$.agents.attacker.agent_id'),
                    json_extract(json, '$.agents.defender.agent_id'),
                    json_extract(json, '$.outcome.winner'),
                    json_extract(json, '$.handoff.level') IS NOT NULL
             FROM reports
             WHERE json_extract(json, '$.epoch_number') IS NOT NULL
             ORDER BY json_extract(json, '$.epoch_number')",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(MatchResult {
                epoch_number: r.get::<_, i64>(0)? as u64,
                attacker: r.get(1)?,
                defender: r.get(2)?,
                winner: r.get(3)?,
                handoff: r.get::<_, i64>(4)? != 0,
            })
        })?;
        rows.collect::<std::result::Result<Vec<_>, _>>()
            .map_err(Into::into)
    }

    // --- agent cards ---------------------------------------------------------

    pub fn put_card(&self, agent_id: &str, side: &str, version: u32, json: &str) -> Result<()> {
        self.conn.execute(
            "INSERT INTO agent_cards (agent_id, side, version, json, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(agent_id) DO NOTHING",
            params![agent_id, side, version, json, now()],
        )?;
        Ok(())
    }

    pub fn card(&self, agent_id: &str) -> Result<Option<String>> {
        Ok(self
            .conn
            .query_row(
                "SELECT json FROM agent_cards WHERE agent_id = ?1",
                [agent_id],
                |r| r.get(0),
            )
            .optional()?)
    }

    // --- kv ------------------------------------------------------------------

    pub fn kv_get(&self, key: &str) -> Result<Option<String>> {
        Ok(self
            .conn
            .query_row("SELECT value FROM kv WHERE key = ?1", [key], |r| r.get(0))
            .optional()?)
    }

    pub fn kv_put(&self, key: &str, value: &str) -> Result<()> {
        self.conn.execute(
            "INSERT INTO kv (key, value, updated_at) VALUES (?1, ?2, ?3)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
            params![key, value, now()],
        )?;
        Ok(())
    }
}

/// The two agents of one reported epoch (see [`Store::report_agents`]).
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct MatchAgents {
    pub epoch_number: u64,
    pub attacker: String,
    pub defender: String,
    pub jason: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct MatchResult {
    pub epoch_number: u64,
    pub attacker: String,
    pub defender: String,
    /// "attacker" or "defender".
    pub winner: String,
    pub handoff: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EpochRow {
    pub epoch_id: String,
    pub epoch_number: u64,
    pub scheduled_at: String,
    pub phase: String,
    pub winner: Option<String>,
    pub aborted: bool,
}

fn has_table(conn: &Connection, name: &str) -> Result<bool> {
    Ok(conn
        .query_row(
            "SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?1",
            [name],
            |_| Ok(()),
        )
        .optional()?
        .is_some())
}

fn check_identity(recorded: &StoreIdentity, requested: &StoreIdentity) -> Result<()> {
    if recorded.cluster != requested.cluster {
        return Err(StoreError::ClusterMismatch {
            recorded: recorded.cluster.clone(),
            requested: requested.cluster.clone(),
        });
    }
    if !recorded.mint.is_empty() && recorded.mint != requested.mint {
        return Err(StoreError::MintMismatch {
            recorded: recorded.mint.clone(),
            requested: requested.mint.clone(),
        });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use jlbrk_core::event::{ArenaResumed, Event, EventKind};

    fn devnet() -> StoreIdentity {
        StoreIdentity {
            cluster: "devnet".into(),
            mint: String::new(),
        }
    }

    fn ev(seq: u64, prev: &str) -> Event {
        Event::new(
            format!("01JTEST{seq:019}"),
            "arena".into(),
            Stream::Arena,
            seq,
            "2026-11-26T00:00:00.000Z".into(),
            seq,
            &EventKind::ArenaResumed(ArenaResumed {
                reason: format!("r{seq}"),
            }),
            prev.into(),
        )
        .unwrap()
        .seal()
        .unwrap()
    }

    #[test]
    fn devnet_database_refuses_to_open_as_mainnet() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("data/devnet/arena.sqlite");
        Store::open(&path, &devnet()).unwrap();
        let err = Store::open(
            &path,
            &StoreIdentity {
                cluster: "mainnet-beta".into(),
                mint: String::new(),
            },
        )
        .err()
        .unwrap();
        assert!(matches!(err, StoreError::ClusterMismatch { .. }), "{err}");
        let ro = Store::open_readonly(
            &path,
            &StoreIdentity {
                cluster: "mainnet-beta".into(),
                mint: String::new(),
            },
        );
        assert!(matches!(ro, Err(StoreError::ClusterMismatch { .. })));
        assert_eq!(Store::peek_identity(&path).unwrap().cluster, "devnet");
    }

    #[test]
    fn mint_is_recorded_once_then_fixed() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("arena.sqlite");
        Store::open(&path, &devnet()).unwrap();
        let with_mint = StoreIdentity {
            cluster: "devnet".into(),
            mint: "MintAAA".into(),
        };
        assert_eq!(
            Store::open(&path, &with_mint).unwrap().identity().mint,
            "MintAAA"
        );
        let other = StoreIdentity {
            cluster: "devnet".into(),
            mint: "MintBBB".into(),
        };
        assert!(matches!(
            Store::open(&path, &other),
            Err(StoreError::MintMismatch { .. })
        ));
    }

    #[test]
    fn events_are_append_only_and_must_chain() {
        let s = Store::open_in_memory(&devnet()).unwrap();
        let e1 = ev(1, ZERO_HASH);
        s.append_event(&e1).unwrap();
        // A second event that does not link to e1 is refused.
        assert!(matches!(
            s.append_event(&ev(2, ZERO_HASH)),
            Err(StoreError::ChainBreak { .. })
        ));
        let e2 = ev(2, &e1.hash);
        s.append_event(&e2).unwrap();
        assert_eq!(s.chain_head("arena", Stream::Arena).unwrap().unwrap().0, 2);
        // Updates and deletes are blocked by triggers.
        assert!(s.conn.execute("UPDATE events SET type = 'x'", []).is_err());
        assert!(s.conn.execute("DELETE FROM events", []).is_err());
        let back = s.events("arena", Stream::Arena).unwrap();
        assert_eq!(back, vec![e1, e2]);
        jlbrk_core::event::verify_chain(&back).unwrap();
    }

    #[test]
    fn foreign_sqlite_files_are_refused() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("other.sqlite");
        let c = Connection::open(&path).unwrap();
        c.execute_batch("CREATE TABLE meta (key TEXT, value TEXT); PRAGMA application_id = 7;")
            .unwrap();
        drop(c);
        assert!(matches!(
            Store::open(&path, &devnet()),
            Err(StoreError::NotOurs(7))
        ));
    }
}
