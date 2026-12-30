//! Class-level regression tests (rust-port-common "CLASS-LEVEL REGRESSION TESTS") for opening one database from many processes at
//! once (TS-1: an exclusive-lock step that bypassed the busy handler failed at once with `database is locked`).
#![allow(
    clippy::format_push_string,
    clippy::too_many_lines,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss,
    clippy::needless_pass_by_value,
    clippy::similar_names,
    clippy::items_after_statements,
    clippy::many_single_char_names,
    clippy::type_complexity,
    clippy::needless_range_loop,
    clippy::assert_is_empty,
    clippy::format_collect,
    clippy::single_match_else
)] // class tests: a test fails by panicking; tables and generated text

use crate::{OpenMode, SqliteStore, Store};
use serde_json::json;

const NOW: &str = "2030-03-02T10:00:00Z";

/// A child process of [`class_concurrent_opens_never_fail_with_database_locked`]: opens the database `TKS_CLASS_DB` in the mode
/// `TKS_CLASS_MODE` (`rw`, `ro`, `hold`) several times; a writer inserts a row each time, a holder keeps a write transaction open.
#[test]
fn class_open_child() {
    let Ok(db) = std::env::var("TKS_CLASS_DB") else {
        return;
    };
    let mode = std::env::var("TKS_CLASS_MODE").unwrap_or_default();
    let me = std::process::id();
    match mode.as_str() {
        "hold" => {
            let s = SqliteStore::open(&db, OpenMode::ReadWrite, NOW)
                .unwrap_or_else(|e| panic!("hold open: {}", e.message));
            s.execute("BEGIN IMMEDIATE", &[])
                .unwrap_or_else(|e| panic!("begin: {}", e.message));
            std::thread::sleep(std::time::Duration::from_millis(400));
            s.execute("COMMIT", &[])
                .unwrap_or_else(|e| panic!("commit: {}", e.message));
        }
        "ro" => {
            for i in 0..8 {
                match SqliteStore::open(&db, OpenMode::ReadOnly, NOW) {
                    Ok(s) => {
                        s.query("SELECT COUNT(*) n FROM ignore_surfaces", &[])
                            .unwrap_or_else(|e| panic!("read {i}: {}", e.message));
                    }
                    // a read-only open before any writer created the schema is refused as such, never `database is locked`
                    Err(e) => assert!(!e.message.contains("locked"), "ro open {i}: {}", e.message),
                }
            }
        }
        _ => {
            for i in 0..10 {
                let s = SqliteStore::open(&db, OpenMode::ReadWrite, NOW)
                    .unwrap_or_else(|e| panic!("open {i}: {}", e.message));
                s.execute(
                    "INSERT INTO ignore_surfaces(surface, created_at) VALUES (?, ?)",
                    &[json!(format!("c{me}-{i}")), json!(NOW)],
                )
                .unwrap_or_else(|e| panic!("write {i}: {}", e.message));
            }
        }
    }
}

fn spawn(db: &std::path::Path, mode: &str) -> std::process::Child {
    std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "class_tests::class_open_child",
            "--nocapture",
            "--test-threads=1",
        ])
        .env("TKS_CLASS_DB", db)
        .env("TKS_CLASS_MODE", mode)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap()
}

/// TS-1: 2 / 4 / 8 processes opening one database at once, writers only or writers with readers, on a fresh file, on a current
/// one, on one left in rollback-journal mode, and while another process holds a write transaction: no open or write fails, and
/// every writer's rows are there.
#[test]
fn class_concurrent_opens_never_fail_with_database_locked() {
    for state in ["fresh", "current", "rollback-journal", "held"] {
        for n in [2usize, 4, 8] {
            let dir = tempfile::tempdir().unwrap();
            let db = dir.path().join("race.db");
            if state != "fresh" {
                drop(SqliteStore::open(&db, OpenMode::ReadWrite, NOW).unwrap());
            }
            if state == "rollback-journal" {
                let c = rusqlite::Connection::open(&db).unwrap();
                c.query_row("PRAGMA journal_mode=DELETE", [], |r| r.get::<_, String>(0))
                    .unwrap();
            }
            let mut kids = Vec::new();
            if state == "held" {
                kids.push(spawn(&db, "hold"));
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
            let writers = n.div_ceil(2).max(1);
            for i in 0..n {
                kids.push(spawn(
                    &db,
                    if i < writers || state == "fresh" {
                        "rw"
                    } else {
                        "ro"
                    },
                ));
            }
            let mut want = 0;
            for (i, k) in kids.into_iter().enumerate() {
                let o = k.wait_with_output().unwrap();
                assert!(
                    o.status.success(),
                    "{state} x{n} child {i}: {}",
                    String::from_utf8_lossy(&o.stderr)
                );
                let _ = i;
            }
            for i in 0..n {
                if i < writers || state == "fresh" {
                    want += 10;
                }
            }
            let s = SqliteStore::open(&db, OpenMode::ReadWrite, NOW).unwrap();
            let got = s
                .query(
                    "SELECT COUNT(*) n FROM ignore_surfaces WHERE surface LIKE 'c%'",
                    &[],
                )
                .unwrap()[0]["n"]
                .as_i64();
            assert_eq!(got, Some(want), "{state} x{n}");
        }
    }
}

/// CO-1: SQLite keeps its temporary files (the sorter of a large `ORDER BY`, `GROUP BY`, `DISTINCT`, `UNION`, index builds) in
/// memory. A spill to /var/tmp waited in the kernel's writeback throttle on a host whose page cache was full of other users' dirty
/// pages (the cold `commitments.asks`: 1.3 s of CPU in 12-28 s). Every way of opening a database has the in-memory default, the
/// spilling query shapes still answer in order with a tiny page cache, and a connection may still choose files (the default is a
/// default, not a lock).
#[test]
fn class_sqlite_temporary_files_stay_in_memory() {
    let dir = std::env::temp_dir().join(format!("tks-co1-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let db = dir.join("t.db");
    {
        let w = SqliteStore::open(&db, OpenMode::ReadWrite, NOW).unwrap();
        w.execute_batch("CREATE TABLE notes (id TEXT PRIMARY KEY, kind TEXT, body TEXT)")
            .unwrap();
        let kinds = ["action", "milestone", "event", "decision"];
        let mut sql = String::from("BEGIN;");
        for i in 0..3000 {
            // invented rows, long bodies, ids in no order
            let id = format!("r{:05}", (i * 7919) % 3000);
            let body = format!(
                "Orla Venn asks Tamsin Oduya for the 2030-0{}-1{} plan {}",
                1 + i % 9,
                i % 10,
                "x".repeat(400)
            );
            sql.push_str(&format!(
                "INSERT INTO notes VALUES ('{id}', '{}', '{body}');",
                kinds[i % 4]
            ));
        }
        sql.push_str("COMMIT;");
        w.execute_batch(&sql).unwrap();
    }
    let opened: Vec<(&str, Box<dyn Store>)> = vec![
        (
            "read-write",
            Box::new(SqliteStore::open(&db, OpenMode::ReadWrite, NOW).unwrap()),
        ),
        ("read-only", Box::new(SqliteStore::open_read_only(&db).unwrap())),
        ("raw", Box::new(SqliteStore::open_raw(&db).unwrap())),
    ];
    let shapes = [
        "SELECT id FROM notes WHERE kind IN ('action', 'milestone') ORDER BY body, id",
        "SELECT id FROM notes ORDER BY kind DESC, body, id",
        "SELECT kind, max(body) AS b FROM notes GROUP BY kind, substr(body, 1, 60) ORDER BY kind, b",
        "SELECT DISTINCT body FROM notes ORDER BY body",
        "SELECT body FROM notes WHERE kind = 'event' UNION SELECT body FROM notes WHERE kind = 'decision' ORDER BY 1",
        "SELECT id FROM notes WHERE kind <> 'event' ORDER BY substr(body, 40), id DESC",
    ];
    for (how, s) in &opened {
        let opts = s.query("PRAGMA compile_options", &[]).unwrap();
        assert!(
            opts.iter()
                .any(|r| r.values().any(|v| v == &json!("TEMP_STORE=2"))),
            "{how}: {opts:?}"
        );
        let ts = s.query("PRAGMA temp_store", &[]).unwrap();
        assert_eq!(
            ts[0].values().next(),
            Some(&json!(0)),
            "{how}: no connection overrides the default"
        );
        s.query("PRAGMA cache_size = -64", &[]).unwrap(); // 64 KB: every shape below must sort outside the page cache
        for q in shapes {
            let rows = s.query(q, &[]).unwrap();
            assert!(rows.len() > 10, "{how} {q}");
        }
        let ids: Vec<String> = s
            .query("SELECT id FROM notes ORDER BY id", &[])
            .unwrap()
            .iter()
            .map(|r| r["id"].as_str().unwrap().to_string())
            .collect();
        let mut sorted = ids.clone();
        sorted.sort();
        assert_eq!(ids, sorted, "{how}");
    }
    // near miss: a connection that asks for files gets them (the compile default does not pin the setting)
    let raw = SqliteStore::open_raw(&db).unwrap();
    raw.execute_batch("PRAGMA temp_store = FILE").unwrap();
    assert_eq!(
        raw.query("PRAGMA temp_store", &[]).unwrap()[0].values().next(),
        Some(&json!(1))
    );
    drop(opened);
    drop(raw);
    let _ = std::fs::remove_dir_all(&dir);
}
