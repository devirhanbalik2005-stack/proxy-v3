use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use proxy_store::{canonical_json, event_hash, NewEvent, Store, StoreError, GENESIS_HASH};
use serde_json::json;

fn tmp_db() -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().expect("tempdir");
    let p = dir.path().join("events.db");
    (dir, p)
}

#[test]
fn opens_in_wal_mode() {
    let (_d, p) = tmp_db();
    let s = Store::open(&p).expect("open");
    let mode: String = s
        .conn()
        .query_row("PRAGMA journal_mode", [], |r| r.get(0))
        .expect("pragma");
    assert_eq!(mode, "wal");
    let sync: i64 = s
        .conn()
        .query_row("PRAGMA synchronous", [], |r| r.get(0))
        .expect("pragma");
    assert_eq!(sync, 2, "synchronous must be FULL");
}

#[test]
fn chain_links_events() {
    let (_d, p) = tmp_db();
    let mut s = Store::open(&p).expect("open");
    let a = s
        .append(NewEvent::new(
            Some("t1"),
            "task.created",
            json!({"b": 1, "a": 2}),
        ))
        .expect("a");
    let b = s
        .append(NewEvent::new(None, "system.note", json!("x")))
        .expect("b");
    assert_eq!(a.seq, 1);
    assert_eq!(a.prev_hash, GENESIS_HASH);
    assert_eq!(a.payload, r#"{"a":2,"b":1}"#, "keys are sorted");
    assert_eq!(b.prev_hash, a.hash);
    assert_eq!(
        a.hash,
        event_hash(
            1,
            a.ts_ms,
            Some("t1"),
            "task.created",
            &a.payload,
            GENESIS_HASH
        )
    );
    assert_eq!(s.verify_chain().expect("verify"), 2);
    assert_eq!(s.task_events("t1").expect("q").len(), 1);
}

#[test]
fn update_and_delete_are_rejected() {
    let (_d, p) = tmp_db();
    let mut s = Store::open(&p).expect("open");
    s.append(NewEvent::new(None, "x", json!(1)))
        .expect("append");
    assert!(s
        .conn()
        .execute("UPDATE events SET kind = 'y'", [])
        .is_err());
    assert!(s.conn().execute("DELETE FROM events", []).is_err());
    assert_eq!(s.len().expect("len"), 1);
}

#[test]
fn tampering_is_detected() {
    let (_d, p) = tmp_db();
    let mut s = Store::open(&p).expect("open");
    for i in 0..5 {
        s.append(NewEvent::new(None, "x", json!({ "i": i })))
            .expect("append");
    }
    // An attacker with direct file access removes the trigger and edits a row.
    s.conn()
        .execute_batch(
            "DROP TRIGGER events_no_update;
             UPDATE events SET payload = '{\"i\":99}' WHERE seq = 3;",
        )
        .expect("tamper");
    match s.verify_chain() {
        Err(StoreError::ChainBroken { seq, .. }) => assert_eq!(seq, 3),
        other => panic!("expected broken chain, got {other:?}"),
    }
}

#[test]
fn deleted_event_is_detected() {
    let (_d, p) = tmp_db();
    let mut s = Store::open(&p).expect("open");
    for i in 0..4 {
        s.append(NewEvent::new(None, "x", json!(i)))
            .expect("append");
    }
    s.conn()
        .execute_batch("DROP TRIGGER events_no_delete; DELETE FROM events WHERE seq = 2;")
        .expect("tamper");
    assert!(matches!(
        s.verify_chain(),
        Err(StoreError::ChainBroken { seq: 3, .. })
    ));
}

#[test]
fn invalid_kind_is_rejected() {
    let (_d, p) = tmp_db();
    let mut s = Store::open(&p).expect("open");
    for bad in ["", "Task.Created", "a b", "x;drop"] {
        assert!(matches!(
            s.append(NewEvent::new(None, bad, json!(null))),
            Err(StoreError::InvalidEvent(_))
        ));
    }
    assert!(s.is_empty().expect("empty"));
}

#[test]
fn failed_transaction_leaves_nothing() {
    let (_d, p) = tmp_db();
    let mut s = Store::open(&p).expect("open");
    let r: Result<(), StoreError> = s.transaction(|tx| {
        tx.append(NewEvent::new(None, "a", json!(1)))?;
        Err(StoreError::InvalidEvent("abort".into()))
    });
    assert!(r.is_err());
    assert_eq!(s.len().expect("len"), 0);
}

#[test]
fn component_migrations_run_once() {
    let (_d, p) = tmp_db();
    let mut s = Store::open(&p).expect("open");
    let m = [
        "CREATE TABLE c1(x INTEGER);",
        "ALTER TABLE c1 ADD COLUMN y TEXT;",
    ];
    assert_eq!(s.migrate_component("comp", &m[..1]).expect("m1"), 1);
    assert_eq!(s.migrate_component("comp", &m).expect("m2"), 2);
    assert_eq!(s.migrate_component("comp", &m).expect("m3"), 2);
    assert!(matches!(
        s.migrate_component("comp", &m[..1]),
        Err(StoreError::SchemaTooNew { .. })
    ));
}

#[test]
fn reopen_keeps_chain() {
    let (_d, p) = tmp_db();
    {
        let mut s = Store::open(&p).expect("open");
        s.append(NewEvent::new(None, "a", json!(1))).expect("a");
    }
    let mut s = Store::open(&p).expect("reopen");
    s.append(NewEvent::new(None, "b", json!(2))).expect("b");
    assert_eq!(s.verify_chain().expect("verify"), 2);
}

const CHILD_ENV: &str = "PROXY_STORE_KILL_TEST_DB";

/// Child half of the kill test: appends events until it is killed.
#[test]
#[ignore = "started by kill_during_writes_keeps_store_consistent"]
fn kill_test_child_writer() {
    let Ok(path) = std::env::var(CHILD_ENV) else {
        return;
    };
    let mut s = Store::open(Path::new(&path)).expect("open");
    for i in 0..1_000_000 {
        s.transaction(|tx| {
            tx.append(NewEvent::new(Some("t"), "kill.test", json!({ "i": i })))?;
            tx.sql()
                .execute("INSERT INTO kill_projection(i) VALUES (?1)", [i])?;
            Ok(())
        })
        .expect("append");
    }
}

#[test]
fn kill_during_writes_keeps_store_consistent() {
    let (_d, p) = tmp_db();
    {
        let mut s = Store::open(&p).expect("open");
        s.migrate_component(
            "kill",
            &["CREATE TABLE kill_projection(i INTEGER NOT NULL);"],
        )
        .expect("migrate");
    }
    let exe = std::env::current_exe().expect("exe");
    let mut child = Command::new(exe)
        .args([
            "--exact",
            "kill_test_child_writer",
            "--ignored",
            "--nocapture",
        ])
        .env(CHILD_ENV, &p)
        .spawn()
        .expect("spawn child");

    // Wait until at least 1,000 events are written, then kill hard.
    let start = Instant::now();
    loop {
        std::thread::sleep(Duration::from_millis(20));
        if let Ok(s) = Store::open(&p) {
            if s.len().unwrap_or(0) >= 1_000 {
                break;
            }
        }
        assert!(start.elapsed() < Duration::from_secs(120), "child too slow");
        if let Ok(Some(st)) = child.try_wait() {
            panic!("child exited early: {st}");
        }
    }
    child.kill().expect("kill");
    let _ = child.wait();

    let s = Store::open(&p).expect("reopen after kill");
    assert!(s.integrity_ok().expect("integrity"));
    let n = s.verify_chain().expect("chain intact");
    assert!(n >= 1_000, "only {n} events");
    let projected: i64 = s
        .conn()
        .query_row("SELECT COUNT(*) FROM kill_projection", [], |r| r.get(0))
        .expect("count");
    assert_eq!(projected, n, "projection and events committed together");
    // Projection equals a rebuild from the events.
    let mut from_events: Vec<i64> = s
        .events()
        .expect("events")
        .iter()
        .map(|e| e.payload_value().expect("json")["i"].as_i64().expect("i"))
        .collect();
    let mut stmt = s
        .conn()
        .prepare("SELECT i FROM kill_projection ORDER BY rowid")
        .expect("prep");
    let mut from_proj: Vec<i64> = stmt
        .query_map([], |r| r.get(0))
        .expect("q")
        .map(|r| r.expect("row"))
        .collect();
    from_events.sort_unstable();
    from_proj.sort_unstable();
    assert_eq!(from_events, from_proj);
}

/// R-2 c: Two connections (as two processes would have) append concurrently. `BEGIN IMMEDIATE`
/// serialises the writers and each reads the previous hash inside its transaction, so the chain
/// stays one gap-free line.
#[test]
fn two_connections_append_concurrently_and_keep_one_chain() {
    let (_d, p) = tmp_db();
    Store::open(&p).expect("create");
    let schreiber: Vec<_> = (0..2)
        .map(|w| {
            let p = p.clone();
            std::thread::spawn(move || {
                let mut s = Store::open(&p).expect("open");
                for i in 0..250 {
                    s.append(NewEvent::new(None, "r2.test", json!({ "w": w, "i": i })))
                        .expect("append");
                }
            })
        })
        .collect();
    for t in schreiber {
        t.join().expect("thread");
    }
    let s = Store::open(&p).expect("open");
    assert_eq!(s.verify_chain().expect("chain"), 500);
    let ev = s.events().expect("events");
    assert_eq!(ev.len(), 500);
    for (i, e) in ev.iter().enumerate() {
        assert_eq!(e.seq, i as i64 + 1);
    }
    for w in 0..2 {
        let n = ev
            .iter()
            .filter(|e| e.payload_value().expect("json")["w"] == w)
            .count();
        assert_eq!(n, 250);
    }
}

/// ADR-035: a connection that writes without a pause does not starve another one. The writer holds
/// the lock for 40 ms per transaction, like a commit on a slow disk, and frees it only between two
/// transactions. The other connection used to miss these gaps and gave up after 10 s with
/// "database is locked".
#[test]
fn a_busy_writer_does_not_starve_another_connection() {
    let (_d, p) = tmp_db();
    let mut s = Store::open(&p).expect("create");
    let stop = Arc::new(AtomicBool::new(false));
    let (started, ready) = std::sync::mpsc::channel();
    let writer = {
        let (p, stop) = (p.clone(), Arc::clone(&stop));
        std::thread::spawn(move || {
            let mut w = Store::open(&p).expect("open");
            let mut n = 0u32;
            while !stop.load(Ordering::Relaxed) {
                w.transaction(|tx| {
                    tx.append(NewEvent::new(None, "busy.writer", json!(n)))?;
                    std::thread::sleep(Duration::from_millis(40));
                    Ok(())
                })
                .expect("writer");
                n += 1;
                let _ = started.send(());
            }
            n
        })
    };
    ready.recv().expect("writer runs");
    let begin = Instant::now();
    let result: Result<Vec<_>, _> = (0..20)
        .map(|i| s.append(NewEvent::new(None, "busy.other", json!(i))))
        .collect();
    let waited = begin.elapsed();
    stop.store(true, Ordering::Relaxed);
    let n = writer.join().expect("writer thread");
    result.expect("append beside a busy writer");
    println!("20 events beside {n} transactions in {waited:?}");
    assert!(waited < Duration::from_secs(10), "waited {waited:?}");
    assert_eq!(s.verify_chain().expect("chain"), i64::from(n) + 20);
}

/// ADR-035: the wait still ends. A lock that is not freed gives an error after 10 seconds, and the
/// next access waits anew.
#[test]
fn waiting_for_a_lock_ends_after_ten_seconds() {
    let (_d, p) = tmp_db();
    let mut s = Store::open(&p).expect("create");
    let (locked, ready) = std::sync::mpsc::channel();
    let holder = {
        let p = p.clone();
        std::thread::spawn(move || {
            let mut h = Store::open(&p).expect("open");
            h.transaction(|tx| {
                tx.append(NewEvent::new(None, "held", json!(1)))?;
                locked.send(()).expect("send");
                std::thread::sleep(Duration::from_secs(12));
                Ok(())
            })
            .expect("holder");
        })
    };
    ready.recv().expect("locked");
    let begin = Instant::now();
    let e = s.append(NewEvent::new(None, "late", json!(2)));
    let waited = begin.elapsed();
    assert!(
        matches!(&e, Err(StoreError::Sqlite(x)) if x.to_string().contains("locked")),
        "{e:?}"
    );
    assert!(
        waited >= Duration::from_secs(10),
        "gave up after {waited:?}"
    );
    s.append(NewEvent::new(None, "after", json!(3)))
        .expect("a new wait has its own 10 seconds");
    holder.join().expect("holder thread");
    assert_eq!(s.verify_chain().expect("chain"), 2);
}

/// AP 4.K-a (ADR-028): a read-only store reads while another connection writes, sees one snapshot,
/// and never creates, migrates or changes anything.
#[test]
fn read_only_store_reads_one_snapshot_and_changes_nothing() {
    let (_d, p) = tmp_db();
    assert!(Store::open_read_only(&p).is_err(), "no store yet");
    assert!(!p.exists(), "nothing created");

    let mut w = Store::open(&p).expect("create");
    w.migrate_component("demo", &["CREATE TABLE demo(x INTEGER);"])
        .expect("migrate");
    let add = |w: &mut Store| {
        w.append(NewEvent::new(Some("t"), "demo.x", json!({ "a": 1 })))
            .expect("append")
    };
    add(&mut w);

    let mut r = Store::open_read_only(&p).expect("beside the writer");
    assert_eq!(r.task_events("t").expect("events").len(), 1);
    add(&mut w);
    assert_eq!(r.events().expect("events").len(), 1, "one snapshot");
    assert!(r.append(NewEvent::new(None, "demo.x", json!({}))).is_err());
    assert_eq!(
        r.migrate_component("demo", &["CREATE TABLE demo(x INTEGER);"])
            .expect("current version"),
        1
    );
    assert!(matches!(
        r.migrate_component("demo", &["", "CREATE TABLE two(x INTEGER);"]),
        Err(StoreError::SchemaTooOld {
            found: 1,
            needed: 2
        })
    ));
    assert!(matches!(
        r.migrate_component("demo", &[]),
        Err(StoreError::SchemaTooNew {
            found: 1,
            supported: 0
        })
    ));
    assert!(matches!(
        r.migrate_component("other", &["CREATE TABLE other(x INTEGER);"]),
        Err(StoreError::SchemaTooOld {
            found: 0,
            needed: 1
        })
    ));
    drop(r);

    // Also without a writer, when the last connection has removed the WAL files.
    drop(w);
    let r = Store::open_read_only(&p).expect("closed store");
    assert_eq!(r.verify_chain().expect("chain"), 2);
    drop(r);

    // Only the schema this program knows is read; an older one is not migrated here.
    let c = rusqlite::Connection::open(&p).expect("raw");
    let version: i64 = c
        .query_row("PRAGMA user_version", [], |r| r.get(0))
        .expect("version");
    for found in [version - 1, version + 1] {
        c.pragma_update(None, "user_version", found).expect("set");
        let e = Store::open_read_only(&p).err().expect("other schema");
        assert_eq!(
            matches!(e, StoreError::SchemaTooOld { .. }),
            found < version,
            "{e}"
        );
        assert_eq!(
            matches!(e, StoreError::SchemaTooNew { .. }),
            found > version,
            "{e}"
        );
        let after: i64 = c
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .expect("version");
        assert_eq!(after, found, "not migrated");
    }
}

/// Befund kanonisches JSON (ADR-019): ohne `preserve_order` (Kern-Build) schreibt
/// `canonical_json` Byte für Byte dasselbe wie `serde_json::to_string`, also bleiben bestehende
/// Event Stores, Hashes und Freigaben gültig.
#[test]
fn canonical_json_is_byte_identical_to_serde_json_in_the_core_build() {
    let werte = [
        json!(null),
        json!(true),
        json!(-17),
        json!(18_446_744_073_709_551_615_u64),
        json!(1.5),
        json!("a\"b\\c\n\t\u{1}é€😀"),
        json!([]),
        json!({}),
        json!({ "b": 1, "a": [3, { "z": null, "y": "x" }], "ä": { "c": [], "B": {} } }),
        json!({ "title": "Befund", "parent_id": null, "depends_on": [], "by": { "type": "system" } }),
    ];
    for v in &werte {
        assert_eq!(
            canonical_json(v),
            serde_json::to_string(v).expect("json"),
            "{v}"
        );
    }
}

#[test]
fn canonical_json_sorts_keys_recursively() {
    let mut innen = serde_json::Map::new();
    innen.insert("d".into(), json!(1));
    innen.insert("c".into(), json!([{ "z": 1, "y": 2 }]));
    let mut aussen = serde_json::Map::new();
    aussen.insert("b".into(), serde_json::Value::Object(innen));
    aussen.insert("a".into(), json!("x"));
    aussen.insert("B".into(), json!(0));
    assert_eq!(
        canonical_json(&serde_json::Value::Object(aussen)),
        r#"{"B":0,"a":"x","b":{"c":[{"y":2,"z":1}],"d":1}}"#
    );
}

/// Eine Zeile mit unsortierten Schlüsseln (wie sie `proxy-goose` vor der Behebung schrieb) gilt
/// als nicht kanonisch, auch wenn ihr Hash stimmt.
#[test]
fn unsorted_payload_is_not_canonical_even_with_a_valid_hash() {
    let (_d, p) = tmp_db();
    let mut s = Store::open(&p).expect("open");
    s.append(NewEvent::new(None, "x", json!({ "a": 1, "b": 2 })))
        .expect("append");
    let stored: String = s
        .conn()
        .query_row("SELECT payload FROM events WHERE seq = 1", [], |r| r.get(0))
        .expect("payload");
    assert_eq!(stored, r#"{"a":1,"b":2}"#);
    let payload = r#"{"b":2,"a":1}"#;
    let prev: String = s
        .conn()
        .query_row("SELECT hash FROM events WHERE seq = 1", [], |r| r.get(0))
        .expect("hash");
    let h = event_hash(2, 5, None, "x", payload, &prev);
    s.conn()
        .execute(
            "INSERT INTO events(seq, ts_ms, task_id, kind, payload, prev_hash, hash)
             VALUES (2, 5, NULL, 'x', ?1, ?2, ?3)",
            rusqlite::params![payload, prev, h],
        )
        .expect("insert");
    match s.verify_chain() {
        Err(StoreError::ChainBroken { seq, reason }) => {
            assert_eq!(seq, 2);
            assert!(reason.contains("not canonical"), "{reason}");
        }
        other => panic!("expected non-canonical payload, got {other:?}"),
    }
}
