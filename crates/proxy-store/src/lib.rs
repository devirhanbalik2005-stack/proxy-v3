//! Append-only event store for the Proxy agent harness.
//!
//! * SQLite in WAL mode with `synchronous = FULL`.
//! * Every event is linked to its predecessor by a SHA-256 hash chain
//!   ([`verify_chain`](Store::verify_chain) recomputes it).
//! * `UPDATE` and `DELETE` on the event table are rejected by triggers.
//! * Components (task manager, policy audit, ...) add their own projection
//!   tables through [`Store::migrate_component`] and update them inside the
//!   same transaction as the event ([`Store::transaction`]).
//! * Payloads are stored in canonical JSON ([`canonical_json`]): object keys sorted,
//!   no whitespace, independent of the `serde_json` features of the build.

use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use rusqlite::{params, Connection, OpenFlags, OptionalExtension, TransactionBehavior};
use serde_json::Value;
use sha2::{Digest, Sha256};

/// Version of the store's own schema (events, component versions).
pub const STORE_SCHEMA_VERSION: i64 = 1;

/// Hash used as `prev_hash` of the first event.
pub const GENESIS_HASH: &str = "0000000000000000000000000000000000000000000000000000000000000000";

/// Canonical JSON text of a value: objects with keys sorted (byte order, recursively), no
/// whitespace; strings and numbers as `serde_json` writes them.
///
/// Does not rely on the map type of `serde_json`: a build in which another crate enables
/// `serde_json/preserve_order` (the Goose bridge, ADR-019) writes the same text as the core
/// build. Without that feature the result is byte for byte `serde_json::to_string`.
pub fn canonical_json(v: &Value) -> String {
    let mut out = String::new();
    write_canonical(v, &mut out);
    out
}

fn write_canonical(v: &Value, out: &mut String) {
    match v {
        Value::Object(m) => {
            let mut keys: Vec<&String> = m.keys().collect();
            keys.sort();
            out.push('{');
            for (i, k) in keys.into_iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                out.push_str(&Value::String(k.clone()).to_string());
                out.push(':');
                write_canonical(&m[k], out);
            }
            out.push('}');
        }
        Value::Array(a) => {
            out.push('[');
            for (i, x) in a.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                write_canonical(x, out);
            }
            out.push(']');
        }
        other => out.push_str(&other.to_string()),
    }
}

/// Errors of the event store.
#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("sqlite: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("json: {0}")]
    Json(#[from] serde_json::Error),
    #[error("journal mode is {0}, expected wal")]
    NotWal(String),
    #[error("store schema version {found} is newer than supported version {supported}")]
    SchemaTooNew { found: i64, supported: i64 },
    /// A read-only store is never migrated ([`Store::open_read_only`]).
    #[error(
        "store schema version {found} is older than {needed}; open the store for writing once"
    )]
    SchemaTooOld { found: i64, needed: i64 },
    #[error("hash chain broken at event {seq}: {reason}")]
    ChainBroken { seq: i64, reason: String },
    #[error("invalid event: {0}")]
    InvalidEvent(String),
}

pub type Result<T> = std::result::Result<T, StoreError>;

/// An event to be appended.
#[derive(Debug, Clone, PartialEq)]
pub struct NewEvent {
    /// Task the event belongs to, if any.
    pub task_id: Option<String>,
    /// Dotted event kind, for example `task.created` or `policy.decision`.
    pub kind: String,
    /// Event content. Serialised canonically (object keys sorted).
    pub payload: Value,
}

impl NewEvent {
    pub fn new(task_id: Option<&str>, kind: &str, payload: Value) -> Self {
        Self {
            task_id: task_id.map(str::to_owned),
            kind: kind.to_owned(),
            payload,
        }
    }
}

/// A stored event.
#[derive(Debug, Clone, PartialEq)]
pub struct Event {
    pub seq: i64,
    pub ts_ms: i64,
    pub task_id: Option<String>,
    pub kind: String,
    /// Canonical JSON text exactly as hashed.
    pub payload: String,
    pub prev_hash: String,
    pub hash: String,
}

impl Event {
    /// Parsed payload.
    pub fn payload_value(&self) -> Result<Value> {
        Ok(serde_json::from_str(&self.payload)?)
    }
}

/// Computes the hash of an event from its fields.
///
/// Format (UTF-8, fields separated by `\n`): `seq`, `ts_ms`, `task_id` (empty
/// if none), `kind`, `payload`, `prev_hash`. Each variable-length text field
/// is prefixed with its byte length so that no two field combinations produce
/// the same input.
pub fn event_hash(
    seq: i64,
    ts_ms: i64,
    task_id: Option<&str>,
    kind: &str,
    payload: &str,
    prev_hash: &str,
) -> String {
    let mut h = Sha256::new();
    let task = task_id.unwrap_or("");
    h.update(format!("proxy-event-v1\n{seq}\n{ts_ms}\n").as_bytes());
    for field in [task, kind, payload, prev_hash] {
        h.update(format!("{}:", field.len()).as_bytes());
        h.update(field.as_bytes());
        h.update(b"\n");
    }
    to_hex(&h.finalize())
}

fn to_hex(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        s.push(HEX[(b >> 4) as usize] as char);
        s.push(HEX[(b & 0x0f) as usize] as char);
    }
    s
}

/// Source of timestamps (milliseconds since the Unix epoch).
pub trait Clock: Send {
    fn now_ms(&self) -> i64;
}

/// Wall clock.
#[derive(Debug, Default, Clone, Copy)]
pub struct SystemClock;

impl Clock for SystemClock {
    fn now_ms(&self) -> i64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
            .unwrap_or(0)
    }
}

/// Recorded version of a component, 0 if it was never migrated.
fn component_version(conn: &Connection, component: &str) -> Result<i64> {
    Ok(conn
        .query_row(
            "SELECT version FROM component_versions WHERE component = ?1",
            [component],
            |r| r.get(0),
        )
        .optional()?
        .unwrap_or(0))
}

/// A read-only store needs exactly the version this program knows.
fn check_version(found: i64, needed: i64) -> Result<()> {
    match found.cmp(&needed) {
        std::cmp::Ordering::Equal => Ok(()),
        std::cmp::Ordering::Greater => Err(StoreError::SchemaTooNew {
            found,
            supported: needed,
        }),
        std::cmp::Ordering::Less => Err(StoreError::SchemaTooOld { found, needed }),
    }
}

/// The event store.
pub struct Store {
    conn: Connection,
    clock: Box<dyn Clock>,
    read_only: bool,
}

impl Store {
    /// Opens (or creates) a store file. Enables WAL and checks it is active.
    pub fn open(path: &Path) -> Result<Self> {
        Self::open_with_clock(path, Box::new(SystemClock))
    }

    /// Current time of the store's clock (the clock that stamps events), for checks of
    /// deadlines outside a transaction.
    pub fn now_ms(&self) -> i64 {
        self.clock.now_ms()
    }

    /// Like [`open`](Self::open) with an explicit clock (tests).
    pub fn open_with_clock(path: &Path, clock: Box<dyn Clock>) -> Result<Self> {
        let conn = Connection::open(path)?;
        conn.busy_timeout(std::time::Duration::from_secs(10))?;
        let mode: String = conn.query_row("PRAGMA journal_mode = WAL", [], |r| r.get(0))?;
        if !mode.eq_ignore_ascii_case("wal") {
            return Err(StoreError::NotWal(mode));
        }
        conn.execute_batch(
            "PRAGMA synchronous = FULL;
             PRAGMA foreign_keys = ON;",
        )?;
        let store = Self {
            conn,
            clock,
            read_only: false,
        };
        store.migrate()?;
        Ok(store)
    }

    /// Opens an existing store file for reading only, also while another process writes to it.
    /// Never creates, migrates or changes the store; everything read through the returned value is
    /// one snapshot (a single read transaction that lasts as long as the value).
    pub fn open_read_only(path: &Path) -> Result<Self> {
        let conn = Connection::open_with_flags(
            path,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )?;
        conn.busy_timeout(std::time::Duration::from_secs(10))?;
        conn.execute_batch("BEGIN DEFERRED")?;
        let found: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        check_version(found, STORE_SCHEMA_VERSION)?;
        Ok(Self {
            conn,
            clock: Box::new(SystemClock),
            read_only: true,
        })
    }

    fn migrate(&self) -> Result<()> {
        let version: i64 = self
            .conn
            .query_row("PRAGMA user_version", [], |r| r.get(0))?;
        if version > STORE_SCHEMA_VERSION {
            return Err(StoreError::SchemaTooNew {
                found: version,
                supported: STORE_SCHEMA_VERSION,
            });
        }
        if version < 1 {
            self.conn.execute_batch(
                "BEGIN IMMEDIATE;
                 CREATE TABLE IF NOT EXISTS events (
                     seq       INTEGER PRIMARY KEY,
                     ts_ms     INTEGER NOT NULL,
                     task_id   TEXT,
                     kind      TEXT NOT NULL,
                     payload   TEXT NOT NULL,
                     prev_hash TEXT NOT NULL,
                     hash      TEXT NOT NULL UNIQUE
                 );
                 CREATE INDEX IF NOT EXISTS events_task ON events(task_id, seq);
                 CREATE TRIGGER IF NOT EXISTS events_no_update BEFORE UPDATE ON events
                     BEGIN SELECT RAISE(ABORT, 'events are append-only'); END;
                 CREATE TRIGGER IF NOT EXISTS events_no_delete BEFORE DELETE ON events
                     BEGIN SELECT RAISE(ABORT, 'events are append-only'); END;
                 CREATE TABLE IF NOT EXISTS component_versions (
                     component TEXT PRIMARY KEY,
                     version   INTEGER NOT NULL
                 );
                 PRAGMA user_version = 1;
                 COMMIT;",
            )?;
        }
        Ok(())
    }

    /// Runs `migrations` of a component whose recorded version is lower than
    /// their index + 1. `migrations[0]` brings the component to version 1.
    /// Returns the resulting version. A read-only store is only checked: its recorded version must
    /// be the current one.
    pub fn migrate_component(&mut self, component: &str, migrations: &[&str]) -> Result<i64> {
        if self.read_only {
            let found = component_version(&self.conn, component)?;
            let target = i64::try_from(migrations.len()).unwrap_or(i64::MAX);
            check_version(found, target)?;
            return Ok(target);
        }
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let current = component_version(&tx, component)?;
        let target = i64::try_from(migrations.len()).unwrap_or(i64::MAX);
        if current > target {
            return Err(StoreError::SchemaTooNew {
                found: current,
                supported: target,
            });
        }
        for (i, sql) in migrations
            .iter()
            .enumerate()
            .skip(usize::try_from(current).unwrap_or(0))
        {
            tx.execute_batch(sql)?;
            let v = i64::try_from(i + 1).unwrap_or(i64::MAX);
            tx.execute(
                "INSERT INTO component_versions(component, version) VALUES (?1, ?2)
                 ON CONFLICT(component) DO UPDATE SET version = excluded.version",
                params![component, v],
            )?;
        }
        tx.commit()?;
        Ok(target)
    }

    /// Appends a single event in its own transaction.
    pub fn append(&mut self, event: NewEvent) -> Result<Event> {
        self.transaction(|tx| tx.append(event))
    }

    /// Runs `f` in one `BEGIN IMMEDIATE` transaction. Events appended and
    /// projection rows written inside `f` are committed together or not at all.
    pub fn transaction<T>(&mut self, f: impl FnOnce(&mut StoreTx<'_>) -> Result<T>) -> Result<T> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let mut stx = StoreTx {
            tx,
            clock: self.clock.as_ref(),
        };
        let out = f(&mut stx)?;
        stx.tx.commit()?;
        Ok(out)
    }

    /// Like [`transaction`](Self::transaction), for callers with their own error type (for
    /// example the task manager, whose guards fail inside the transaction). Any error rolls
    /// the whole transaction back.
    pub fn transaction_with<T, E: From<StoreError>>(
        &mut self,
        f: impl FnOnce(&mut StoreTx<'_>) -> std::result::Result<T, E>,
    ) -> std::result::Result<T, E> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(StoreError::from)?;
        let mut stx = StoreTx {
            tx,
            clock: self.clock.as_ref(),
        };
        let out = f(&mut stx)?;
        stx.tx.commit().map_err(StoreError::from)?;
        Ok(out)
    }

    /// Read access to the underlying connection (queries on projections).
    pub fn conn(&self) -> &Connection {
        &self.conn
    }

    /// Number of events.
    pub fn len(&self) -> Result<i64> {
        Ok(self
            .conn
            .query_row("SELECT COUNT(*) FROM events", [], |r| r.get(0))?)
    }

    /// True if no event has been stored.
    pub fn is_empty(&self) -> Result<bool> {
        Ok(self.len()? == 0)
    }

    /// All events in order.
    pub fn events(&self) -> Result<Vec<Event>> {
        self.events_where("1 = 1", &[])
    }

    /// Events of one task in order.
    pub fn task_events(&self, task_id: &str) -> Result<Vec<Event>> {
        self.events_where("task_id = ?1", &[&task_id])
    }

    fn events_where(&self, cond: &str, args: &[&dyn rusqlite::ToSql]) -> Result<Vec<Event>> {
        let sql = format!(
            "SELECT seq, ts_ms, task_id, kind, payload, prev_hash, hash FROM events WHERE {cond} ORDER BY seq"
        );
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map(args, row_to_event)?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r?);
        }
        Ok(out)
    }

    /// Recomputes the whole hash chain. Returns the number of verified events.
    pub fn verify_chain(&self) -> Result<i64> {
        let mut stmt = self.conn.prepare(
            "SELECT seq, ts_ms, task_id, kind, payload, prev_hash, hash FROM events ORDER BY seq",
        )?;
        let rows = stmt.query_map([], row_to_event)?;
        let mut expected_prev = GENESIS_HASH.to_owned();
        let mut count = 0_i64;
        for (expected_seq, r) in (1_i64..).zip(rows) {
            let e = r?;
            if e.seq != expected_seq {
                return Err(StoreError::ChainBroken {
                    seq: e.seq,
                    reason: format!("expected sequence number {expected_seq}"),
                });
            }
            if e.prev_hash != expected_prev {
                return Err(StoreError::ChainBroken {
                    seq: e.seq,
                    reason: "prev_hash does not match previous event".into(),
                });
            }
            let canonical = canonical_json_text(&e.payload)?;
            if canonical != e.payload {
                return Err(StoreError::ChainBroken {
                    seq: e.seq,
                    reason: "payload is not canonical JSON".into(),
                });
            }
            let h = event_hash(
                e.seq,
                e.ts_ms,
                e.task_id.as_deref(),
                &e.kind,
                &e.payload,
                &e.prev_hash,
            );
            if h != e.hash {
                return Err(StoreError::ChainBroken {
                    seq: e.seq,
                    reason: "hash mismatch".into(),
                });
            }
            expected_prev = e.hash;
            count = expected_seq;
        }
        Ok(count)
    }

    /// Runs SQLite's own integrity check. Returns `true` if it reports `ok`.
    pub fn integrity_ok(&self) -> Result<bool> {
        let r: String = self
            .conn
            .query_row("PRAGMA integrity_check", [], |r| r.get(0))?;
        Ok(r == "ok")
    }
}

fn row_to_event(r: &rusqlite::Row<'_>) -> rusqlite::Result<Event> {
    Ok(Event {
        seq: r.get(0)?,
        ts_ms: r.get(1)?,
        task_id: r.get(2)?,
        kind: r.get(3)?,
        payload: r.get(4)?,
        prev_hash: r.get(5)?,
        hash: r.get(6)?,
    })
}

fn canonical_json_text(text: &str) -> Result<String> {
    let v: Value = serde_json::from_str(text)?;
    Ok(canonical_json(&v))
}

fn valid_kind(kind: &str) -> bool {
    !kind.is_empty()
        && kind.len() <= 64
        && kind
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'.' || b == b'_')
}

/// An open store transaction.
pub struct StoreTx<'a> {
    tx: rusqlite::Transaction<'a>,
    clock: &'a dyn Clock,
}

impl StoreTx<'_> {
    /// Appends an event to the chain.
    pub fn append(&mut self, event: NewEvent) -> Result<Event> {
        if !valid_kind(&event.kind) {
            return Err(StoreError::InvalidEvent(format!(
                "kind {:?} must be 1-64 characters of [a-z0-9._]",
                event.kind
            )));
        }
        if let Some(t) = &event.task_id {
            if t.is_empty() {
                return Err(StoreError::InvalidEvent("empty task id".into()));
            }
        }
        // serde_json without `preserve_order` keeps object keys sorted.
        let payload = canonical_json(&event.payload);
        let last: Option<(i64, String)> = self
            .tx
            .query_row(
                "SELECT seq, hash FROM events ORDER BY seq DESC LIMIT 1",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        let (seq, prev_hash) = match last {
            Some((s, h)) => (s + 1, h),
            None => (1, GENESIS_HASH.to_owned()),
        };
        let ts_ms = self.clock.now_ms();
        let hash = event_hash(
            seq,
            ts_ms,
            event.task_id.as_deref(),
            &event.kind,
            &payload,
            &prev_hash,
        );
        self.tx.execute(
            "INSERT INTO events(seq, ts_ms, task_id, kind, payload, prev_hash, hash)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                seq,
                ts_ms,
                event.task_id,
                event.kind,
                payload,
                prev_hash,
                hash
            ],
        )?;
        Ok(Event {
            seq,
            ts_ms,
            task_id: event.task_id,
            kind: event.kind,
            payload,
            prev_hash,
            hash,
        })
    }

    /// Current time of the store's clock (the same clock that stamps events).
    pub fn now_ms(&self) -> i64 {
        self.clock.now_ms()
    }

    /// The transaction, for projection reads and writes.
    pub fn sql(&self) -> &rusqlite::Transaction<'_> {
        &self.tx
    }
}
