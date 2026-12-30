use super::*;
use serde_json::json;

const NOW: &str = "2026-12-09T00:00:00Z";

fn mem() -> SqliteStore {
    SqliteStore::open(":memory:", OpenMode::ReadWrite, NOW).expect("open")
}

#[test]
fn fresh_database_has_the_poc_tables_and_schema_version() {
    let s = mem();
    for t in [
        "entities",
        "entity_aliases",
        "facts",
        "events",
        "soft_links",
        "clarifications",
        "staged_facts",
        "ignore_surfaces",
        "entity_audit",
        "unresolved_mentions",
        "review_audit",
        "review_skips",
        "auto_decisions",
        "scan_evidence",
        "auto_ledger",
        "work_items",
        "leases",
        "work_item_responses",
        "idempotency_keys",
        "schema_migrations",
        "commitments",
        "staged_entities",
        "term_evidence",
        "entity_external_refs",
    ] {
        assert!(s.has_table(t).unwrap(), "{t}");
    }
    assert_eq!(s.schema_version().unwrap(), SCHEMA_VERSION);
    assert!(s.has_column("entities", "definition").unwrap());
    assert!(s.has_column("staged_facts", "flags").unwrap());
    // the eager schema (D57): the lazily created columns are there from the start
    for c in [
        "due_basis",
        "due_confidence",
        "due_end",
        "flags",
        "stated_by",
        "stated_at",
    ] {
        assert!(s.has_column("commitments", c).unwrap(), "{c}");
    }
    for c in ["definition_form", "expansion"] {
        assert!(s.has_column("term_evidence", c).unwrap(), "{c}");
    }
    let uv = s.query("PRAGMA user_version", &[]).unwrap();
    assert_eq!(uv[0]["user_version"], json!(SCHEMA_VERSION));
}

#[test]
fn migration_rows_carry_the_reference_checksums() {
    let s = mem();
    let rows = s
        .query(
            "SELECT version, description, checksum, applied_at FROM schema_migrations ORDER BY version",
            &[],
        )
        .unwrap();
    assert_eq!(rows.len(), usize::try_from(SCHEMA_VERSION).unwrap());
    for (i, r) in rows.iter().enumerate() {
        let v = i64::try_from(i + 1).unwrap();
        assert_eq!(r["version"], json!(v));
        let d = r["description"].as_str().unwrap();
        assert_eq!(
            r["checksum"].as_str().unwrap(),
            &sha256_hex(format!("{v}|{d}").as_bytes())[..16]
        );
        assert_eq!(r["applied_at"], json!(NOW));
    }
    assert!(
        rows[1]["description"]
            .as_str()
            .unwrap()
            .starts_with("eager schema")
    );
}

#[test]
fn ensure_eager_schema_repairs_a_raw_database_and_is_a_no_op_after() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("raw.db");
    let raw = SqliteStore::open_raw(&p).unwrap();
    raw.execute_batch("CREATE TABLE commitments (rec_id TEXT PRIMARY KEY, kind TEXT NOT NULL, text TEXT NOT NULL, owner_surface TEXT, owner_entity_id TEXT, subject_surface TEXT, subject_entity_id TEXT, due TEXT, due_raw TEXT, status TEXT NOT NULL, source_doc TEXT NOT NULL, observed_at TEXT NOT NULL, quote TEXT NOT NULL, extractor_ver TEXT NOT NULL)").unwrap();
    raw.execute_batch("INSERT INTO commitments VALUES ('r','action','t',NULL,NULL,NULL,NULL,NULL,NULL,'open','d','o','q','v')").unwrap();
    assert!(!raw.has_column("commitments", "flags").unwrap());
    raw.ensure_commitments().unwrap();
    for c in ["due_basis", "due_confidence", "due_end", "flags"] {
        assert!(raw.has_column("commitments", c).unwrap(), "{c}");
    }
    assert_eq!(
        raw.query("SELECT COUNT(*) n FROM commitments", &[]).unwrap()[0]["n"],
        json!(1)
    );
    assert!(raw.has_table("entity_external_refs").unwrap());
    let cols = raw.columns("commitments").unwrap();
    raw.ensure_commitments().unwrap();
    raw.ensure_external_refs().unwrap();
    assert_eq!(raw.columns("commitments").unwrap(), cols);
}

#[test]
fn a_database_of_the_earlier_rust_binary_keeps_its_schema_version_table_and_gains_the_rest() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("old.db");
    drop(SqliteStore::open(&p, OpenMode::ReadWrite, NOW).unwrap());
    let st = SqliteStore::open_raw(&p).unwrap();
    st.execute_batch(
        "CREATE TABLE schema_version (version INTEGER PRIMARY KEY, description TEXT NOT NULL, applied_at TEXT NOT NULL); \
         INSERT INTO schema_version VALUES (1, 'poc-baseline', 'x'); DELETE FROM schema_migrations; DROP TABLE commitments",
    )
    .unwrap();
    drop(st);
    let s = SqliteStore::open(&p, OpenMode::ReadWrite, NOW).unwrap();
    assert_eq!(s.schema_version().unwrap(), SCHEMA_VERSION);
    assert!(s.has_column("commitments", "flags").unwrap());
    assert!(s.has_table("schema_version").unwrap());
}

#[test]
fn migration_is_idempotent_and_forward_only() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("t.db");
    drop(SqliteStore::open(&p, OpenMode::ReadWrite, NOW).unwrap());
    let s = SqliteStore::open(&p, OpenMode::ReadWrite, "2027-01-01T00:00:00Z").unwrap();
    let rows = s
        .query(
            "SELECT version, applied_at FROM schema_migrations ORDER BY version",
            &[],
        )
        .unwrap();
    assert_eq!(rows.len(), usize::try_from(SCHEMA_VERSION).unwrap());
    assert!(rows.iter().all(|r| r["applied_at"] == json!(NOW)));
    s.execute(
        "INSERT INTO schema_migrations (version, description, checksum, applied_at) VALUES (99, 'future', 'x', ?)",
        &[json!(NOW)],
    )
    .unwrap();
    drop(s);
    let e = SqliteStore::open(&p, OpenMode::ReadWrite, NOW).unwrap_err();
    assert_eq!(e.code, tks_core::ErrorCode::SchemaTooNew);
    let e = SqliteStore::open(&p, OpenMode::ReadOnly, NOW).unwrap_err();
    assert_eq!(e.code, tks_core::ErrorCode::SchemaTooNew);
}

#[test]
fn read_only_refuses_writes_and_missing_file() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("t.db");
    drop(SqliteStore::open(&p, OpenMode::ReadWrite, NOW).unwrap());
    let ro = SqliteStore::open(&p, OpenMode::ReadOnly, NOW).unwrap();
    assert!(ro.is_read_only());
    let e = ro.add_entity("x", "Person", "X", &[]).unwrap_err();
    assert_eq!(e.code, tks_core::ErrorCode::ReadOnly);
    let e = SqliteStore::open(dir.path().join("nope.db"), OpenMode::ReadOnly, NOW).unwrap_err();
    assert_eq!(e.code, tks_core::ErrorCode::NotFound);
}

#[test]
fn resolve_entity_follows_the_reference() {
    let s = mem();
    s.add_entity(
        "priya",
        "Person",
        "Priya Sharma",
        &["Priya Sharma".into(), "Priya".into(), "Zoë".into()],
    )
    .unwrap();
    assert_eq!(s.resolve_entity(" PRIYA ").unwrap().as_deref(), Some("priya"));
    assert_eq!(s.resolve_entity("priya").unwrap().as_deref(), Some("priya"));
    assert_eq!(
        s.resolve_entity("Priya Sharma").unwrap().as_deref(),
        Some("priya")
    );
    // non-ASCII: lower() does not fold it in SQLite, match_key does
    assert_eq!(s.resolve_entity("ZOË").unwrap().as_deref(), Some("priya"));
    assert_eq!(s.resolve_entity("nobody").unwrap(), None);
    // the name alone is not a form of its own
    s.add_entity("x1", "Person", "Only Name", &[]).unwrap();
    assert_eq!(s.resolve_entity("Only Name").unwrap(), None);
}

#[test]
fn ensure_columns_adds_only_missing_columns() {
    let s = mem();
    s.execute_batch("CREATE TABLE t_x (a TEXT); INSERT INTO t_x (a) VALUES ('keep')")
        .unwrap();
    s.ensure_columns("t_x", &[("b", "TEXT"), ("c", "INTEGER")])
        .unwrap();
    s.ensure_columns("t_x", &[("b", "TEXT"), ("c", "INTEGER")])
        .unwrap();
    assert_eq!(s.columns("t_x").unwrap(), vec!["a", "b", "c"]);
    assert_eq!(s.query("SELECT a FROM t_x", &[]).unwrap()[0]["a"], json!("keep"));
}

#[test]
fn transactions_nest_and_roll_back() {
    let s = mem();
    let r: Result<()> = in_transaction(&s, || {
        s.add_entity("a", "Person", "A", &[])?;
        in_transaction(&s, || s.add_entity("b", "Person", "B", &[]))?;
        Err(crate::internal("boom"))
    });
    assert!(r.is_err());
    assert_eq!(s.entities_all().unwrap().len(), 0);
    in_transaction(&s, || s.add_entity("a", "Person", "A", &[])).unwrap();
    assert_eq!(s.entities_all().unwrap().len(), 1);
}

#[test]
fn facts_ingest_is_idempotent_and_slots_order_nulls_first() {
    let s = mem();
    let f = |vf: Option<&str>, obj: &str| {
        json!({
        "subject": "priya", "predicate": "owns", "qualifiers": {}, "object": obj, "object_entity_id": obj,
        "valid_from": vf, "valid_to": null, "observed_at": "2026-12-01", "ingested_at": "2026-12-01T00:00:00Z",
        "assertion_mode": "OBSERVATION", "time_resolution": "UNKNOWN", "source_fidelity": "NOTES", "source_doc": "d1",
        "source_spans": ["q"], "extractor_ver": "poc-2", "supersedes": null, "date_basis": null, "date_confidence": null})
    };
    assert!(s.ingest_fact(&f(Some("2026-12-01"), "a")).unwrap());
    assert!(!s.ingest_fact(&f(Some("2026-12-01"), "a")).unwrap());
    assert!(s.ingest_fact(&f(None, "b")).unwrap());
    let rows = s.load_slot_facts("priya", "owns", &[]).unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0]["valid_from"], Value::Null, "NULL valid_from sorts first");
    assert_eq!(rows[1]["qualifiers_json"], json!("[]"));
    assert_eq!(rows[0]["dismissed"], json!(false));
}

#[test]
fn clarification_lifecycle() {
    let s = mem();
    s.open_clarification("Hydra", "d1", "open", None, None, Some("Project"))
        .unwrap();
    s.open_clarification("Hydra", "d2", "open", None, None, Some("unknown"))
        .unwrap();
    assert_eq!(s.pending_clarifications().unwrap().len(), 1);
    s.resolve_clarification("Hydra", "new_entity", Some("hydra"), Some("Project"), NOW)
        .unwrap();
    assert_eq!(s.resolve_entity("hydra").unwrap().as_deref(), Some("hydra"));
    assert_eq!(s.resolve_entity("Hydra").unwrap().as_deref(), Some("hydra"));
    assert_eq!(s.pending_clarifications().unwrap().len(), 0);
    // an answer without a prior row creates the resolved row
    s.resolve_clarification("Noise word", "noise", None, None, NOW)
        .unwrap();
    assert_eq!(s.ignore_surfaces_list().unwrap(), vec!["Noise word"]);
}

#[test]
fn dialect_statements() {
    let d = Dialect::Postgres;
    assert_eq!(
        d.insert_ignore("t", &["a", "b"]),
        "INSERT INTO t (a, b) VALUES (%s, %s) ON CONFLICT DO NOTHING"
    );
    assert_eq!(d.order_by(&["a", "b"]), "a COLLATE \"C\", b COLLATE \"C\"");
    assert_eq!(
        Dialect::Sqlite.upsert("t", &["k", "v"], &["k"]),
        "INSERT INTO t (k, v) VALUES (?, ?) ON CONFLICT (k) DO UPDATE SET v = excluded.v"
    );
    assert_eq!(
        Dialect::Sqlite.nulls_first("valid_from"),
        "CASE WHEN valid_from IS NULL THEN 0 ELSE 1 END, valid_from"
    );
    assert_eq!(
        Dialect::Sqlite.starts_with("s", "SLOT:"),
        "substr(s, 1, 5) = 'SLOT:'"
    );
}

#[cfg(feature = "postgres")]
#[test]
fn pg_stub_refuses() {
    assert_eq!(
        postgres::PgStore::open("env:PG").unwrap_err().code,
        tks_core::ErrorCode::UnsupportedBackend
    );
}

#[test]
fn pyjson_matches_python_dumps() {
    let v = json!({"b": [1, 2.5, 1e22, "é\u{1}\u{7f}\"\\"], "a": {}, "c": [], "d": {"y": null, "x": true}});
    assert_eq!(
        pyjson::dumps_compact(&v),
        "{\"a\":{},\"b\":[1,2.5,1e+22,\"é\\u0001\u{7f}\\\"\\\\\"],\"c\":[],\"d\":{\"x\":true,\"y\":null}}"
    );
    assert_eq!(
        pyjson::dumps_indent(&json!({"k": [1, {"z": 1}], "e": []}), 1),
        "{\n \"e\": [],\n \"k\": [\n  1,\n  {\n   \"z\": 1\n  }\n ]\n}"
    );
}

#[test]
fn postgres_gets_collate_c_on_text_sort_keys_only() {
    let d = Dialect::Postgres;
    assert_eq!(
        d.text_ordered("SELECT * FROM facts WHERE slot_key=? ORDER BY CASE WHEN valid_from IS NULL THEN 0 ELSE 1 END, valid_from, fact_id"),
        "SELECT * FROM facts WHERE slot_key=? ORDER BY CASE WHEN valid_from IS NULL THEN 0 ELSE 1 END, valid_from COLLATE \"C\", fact_id COLLATE \"C\""
    );
    assert_eq!(
        d.text_ordered("SELECT 1 FROM t ORDER BY a DESC, b LIMIT 3"),
        "SELECT 1 FROM t ORDER BY a COLLATE \"C\" DESC, b COLLATE \"C\" LIMIT 3"
    );
    assert_eq!(
        Dialect::Sqlite.text_ordered("SELECT 1 FROM t ORDER BY a, b"),
        "SELECT 1 FROM t ORDER BY a, b"
    );
    assert_eq!(d.text_ordered("SELECT 1"), "SELECT 1");
}

#[test]
fn migrations_5_and_6_add_the_doc_id_and_project_columns_and_every_open_adds_the_history_indexes() {
    let s = mem();
    for (t, c) in [
        ("facts", "doc_id"),
        ("staged_facts", "doc_id"),
        ("commitments", "project_entity_id"),
        ("commitments", "project_basis"),
    ] {
        assert!(s.has_column(t, c).unwrap(), "{t}.{c}");
    }
    let idx: Vec<String> = s
        .query(
            "SELECT name FROM sqlite_master WHERE type='index' ORDER BY name",
            &[],
        )
        .unwrap()
        .iter()
        .filter_map(|r| r["name"].as_str().map(str::to_string))
        .collect();
    for want in [
        "ix_facts_doc",
        "ix_staged_doc",
        "ix_c_project",
        "ix_facts_subj_pred",
        "ix_facts_pred_obj",
        "ix_staged_pred",
        "ix_c_kind",
        "ix_c_source",
        "ix_alias_lower",
    ] {
        assert!(idx.iter().any(|n| n == want), "{want}");
    }
}

#[test]
fn a_schema_4_database_stays_readable_read_only() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("t.db");
    let s = SqliteStore::open(&p, OpenMode::ReadWrite, NOW).unwrap();
    s.execute_batch("DELETE FROM schema_migrations WHERE version IN (5, 6); PRAGMA user_version=4")
        .unwrap();
    drop(s);
    assert!(SqliteStore::open_read_only(&p).is_ok());
    let s = SqliteStore::open_raw(&p).unwrap();
    s.execute_batch("DELETE FROM schema_migrations WHERE version=2")
        .unwrap();
    drop(s);
    let e = SqliteStore::open_read_only(&p).unwrap_err();
    assert_eq!(e.code, tks_core::ErrorCode::MigrationRequired);
}

#[test]
fn backfill_doc_ids_uses_the_manifest_then_documents_then_the_file_name() {
    let s = mem();
    s.execute_batch(
        "INSERT INTO facts (fact_id, claim_key, subject, predicate, qualifiers_json, slot_key, object, observed_at, ingested_at, \
         assertion_mode, time_resolution, source_fidelity, source_doc, source_spans_json, extractor_ver) VALUES \
         ('f1','c','s','owns','[]','k','o','2026-01-01','x','asserted','day','EXACT','a.md','[]','v'), \
         ('f2','c','s','owns','[]','k','o2','2026-01-01','x','asserted','day','EXACT','b.md','[]','v')",
    )
    .unwrap();
    let mut m = std::collections::BTreeMap::new();
    m.insert("a.md".to_string(), "doc-a".to_string());
    assert_eq!(s.backfill_doc_ids(&m).unwrap(), 2);
    let rows = s
        .query("SELECT fact_id, doc_id FROM facts ORDER BY fact_id", &[])
        .unwrap();
    assert_eq!(rows[0]["doc_id"], json!("doc-a"));
    assert_eq!(rows[1]["doc_id"], json!("b"));
    assert_eq!(s.backfill_doc_ids(&m).unwrap(), 0);
}

/// The child of [`concurrent_read_write_opens_wait_for_the_migration_lock`]: open the database of `TKS_STORE_CHILD_DB` read-write
/// 15 times, writing one row each time; a failed open or write exits non-zero.
#[test]
fn concurrent_open_child() {
    let Ok(db) = std::env::var("TKS_STORE_CHILD_DB") else {
        return;
    };
    let me = std::process::id();
    for i in 0..15 {
        let s = SqliteStore::open(&db, OpenMode::ReadWrite, NOW)
            .unwrap_or_else(|e| panic!("open {i}: {}", e.message));
        s.execute(
            "INSERT INTO ignore_surfaces(surface, created_at) VALUES (?, ?)",
            &[json!(format!("p{me}-{i}")), json!(NOW)],
        )
        .unwrap_or_else(|e| panic!("write {i}: {}", e.message));
    }
}

/// Several processes opening one database read-write at once (the agent's parallel `next` / `answer`): no open fails with
/// `MIGRATION_FAILED: database is locked`, on a fresh file (each races to migrate) and on a current one (no open writes DDL).
#[test]
fn concurrent_read_write_opens_wait_for_the_migration_lock() {
    let dir = tempfile::tempdir().expect("tmp");
    let exe = std::env::current_exe().expect("exe");
    for round in ["fresh", "current"] {
        let db = dir.path().join("race.db");
        if round == "fresh" {
            assert!(!db.exists());
        }
        let kids: Vec<_> = (0..6)
            .map(|_| {
                std::process::Command::new(&exe)
                    .args([
                        "--exact",
                        "tests::concurrent_open_child",
                        "--nocapture",
                        "--test-threads=1",
                    ])
                    .env("TKS_STORE_CHILD_DB", &db)
                    .stdout(std::process::Stdio::null())
                    .stderr(std::process::Stdio::piped())
                    .spawn()
                    .expect("spawn")
            })
            .collect();
        for k in kids {
            let o = k.wait_with_output().expect("wait");
            assert!(
                o.status.success(),
                "{round}: {}",
                String::from_utf8_lossy(&o.stderr)
            );
        }
        let s = SqliteStore::open(&db, OpenMode::ReadWrite, NOW).expect("open");
        let n = s
            .query("SELECT COUNT(*) n FROM ignore_surfaces", &[])
            .expect("count")[0]["n"]
            .as_i64();
        assert_eq!(n, Some(if round == "fresh" { 90 } else { 180 }), "{round}");
    }
}

/// A long-lived reader across a writer's run: the reader opens a cleanly closed database (no `-wal`, no `-shm`: the open that would
/// otherwise use `immutable=1`), then a writer adds rows, builds an index, checkpoints and closes, as a reconcile + apply does. Every
/// read of the reader must stay valid (never `database disk image is malformed`) and see the committed state.
#[test]
fn long_lived_reader_survives_a_writer_run() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("live.db");
    let w = SqliteStore::open(&p, OpenMode::ReadWrite, NOW).unwrap();
    for i in 0..200 {
        w.execute(
            "INSERT INTO ignore_surfaces(surface, created_at) VALUES (?, ?)",
            &[json!(format!("seed-{i:05}-{}", "x".repeat(200))), json!(NOW)],
        )
        .unwrap();
    }
    drop(w);
    assert!(
        !dir.path().join("live.db-wal").exists() && !dir.path().join("live.db-shm").exists(),
        "closed cleanly"
    );
    let r = SqliteStore::open_read_only(&p).unwrap();
    let count = |s: &SqliteStore| {
        s.query("SELECT COUNT(*) n FROM ignore_surfaces", &[])
            .map(|v| v[0]["n"].as_i64())
    };
    assert_eq!(count(&r).unwrap(), Some(200));
    let t0 = r.change_token();
    for round in 0..3 {
        let w = SqliteStore::open(&p, OpenMode::ReadWrite, NOW).unwrap();
        w.begin().unwrap();
        for i in 0..3000 {
            w.execute(
                "INSERT INTO ignore_surfaces(surface, created_at) VALUES (?, ?)",
                &[json!(format!("r{round}-{i:05}-{}", "y".repeat(300))), json!(NOW)],
            )
            .unwrap();
        }
        w.commit().unwrap();
        w.execute_batch(&format!(
            "CREATE INDEX IF NOT EXISTS t_ix{round} ON ignore_surfaces(created_at, surface)"
        ))
        .unwrap();
        // readers in the middle of the run, between commits
        assert_eq!(
            count(&r).unwrap(),
            Some(200 + 3000 * (round + 1)),
            "round {round}, writer open"
        );
        w.execute_batch("PRAGMA wal_checkpoint(TRUNCATE)").unwrap();
        drop(w);
        assert_eq!(
            count(&r).unwrap(),
            Some(200 + 3000 * (round + 1)),
            "round {round}, writer closed"
        );
        let ok = r.query("PRAGMA quick_check", &[]).unwrap();
        assert_eq!(ok[0]["quick_check"], json!("ok"), "round {round}");
    }
    assert_ne!(
        r.change_token(),
        t0,
        "a reader's change token moves when another connection commits"
    );
}

/// D44, class `class_iso_times_out_of_range_are_refused_never_panic` (the store's `TKS_FIXED_NOW` reader): a clock value with a
/// month 00/13, a day 00/32, a common year's 02-29, 02-30, 04-31, hour 24, minute or second 60 is no timestamp (`None`, never a
/// panic, never a day rolled into the next month); the last second of 2030 and a leap day read as the calendar says.
#[test]
fn class_iso_times_out_of_range_are_refused_never_panic() {
    for bad in [
        "2030-00-10T12:00:00Z",
        "2030-13-10T12:00:00Z",
        "2030-05-00T12:00:00Z",
        "2030-05-32T12:00:00Z",
        "2029-02-29T12:00:00Z",
        "2031-02-29T12:00:00Z",
        "2030-02-30T12:00:00Z",
        "2030-04-31T12:00:00Z",
        "2030-06-15T24:00:00Z",
        "2030-06-15T23:60:00Z",
        "2030-06-15T23:59:60Z",
    ] {
        assert_eq!(
            std::panic::catch_unwind(|| chrono_free_parse(bad)).ok(),
            Some(None),
            "{bad}"
        );
    }
    assert_eq!(chrono_free_parse("2030-12-31T23:59:59Z"), Some(1_924_991_999));
    assert_eq!(chrono_free_parse("2028-02-29T00:00:00Z"), Some(1_835_395_200));
    assert_eq!(chrono_free_parse("2031-04-30T08:30:15Z"), Some(1_935_304_215));
}
