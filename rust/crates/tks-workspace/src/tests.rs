use super::*;
use crate::idempotency::{self, check_key, request_sha256};
use serde_json::json;
use std::sync::Arc;
use tks_core::ErrorCode;
use tks_store::{OpenMode, SqliteStore};

#[test]
fn iso_and_parse_roundtrip() {
    assert_eq!(iso(0), "1970-01-01T00:00:00Z");
    assert_eq!(iso(1_767_225_599), "2025-12-31T23:59:59Z");
    assert_eq!(parse_iso("2025-12-31T23:59:59Z"), Some(1_767_225_599));
    assert_eq!(parse_iso("nope"), None);
}

#[test]
fn canon_is_nfc_sorted_and_compact() {
    assert_eq!(
        canon(&json!({"b": 1, "a": ["e\u{301}", true, null]})),
        "{\"a\":[\"\u{e9}\",true,null],\"b\":1}"
    );
}

#[test]
fn policies_defaults_roundtrip_and_validation() {
    let d = WorkspacePolicies::default();
    assert_eq!(WorkspacePolicies::from_value(Some(&d.to_value())).unwrap(), d);
    assert_eq!(WorkspacePolicies::from_value(None).unwrap(), d);
    let e = WorkspacePolicies::from_value(Some(&json!({"agent_answers": "maybe"}))).unwrap_err();
    assert_eq!(e.kind.as_str(), "invalid_value");
    let e = WorkspacePolicies::from_value(Some(&json!({"auto_promotion": {"bogus": 1}}))).unwrap_err();
    assert_eq!(e.kind.as_str(), "invalid_type");
    let p = WorkspacePolicies::from_value(Some(
        &json!({"poc": {"leases": "on", "sources_auto_max": 5}, "unknown": 1}),
    ))
    .unwrap();
    assert_eq!(p.leases, "on");
    // SP-3: the lookup-source keys are read and ignored; the manifest form keeps their constant values
    assert_eq!(p.to_value()["poc"]["sources_auto_max"], json!(null));
    // D07 (WP05): an unknown key is kept, so the policy differs from the one read without it
    assert_eq!(p.to_value()["unknown"], json!(1));
    let mut without = p.to_value();
    without.as_object_mut().unwrap().remove("unknown");
    assert_eq!(
        WorkspacePolicies::from_value(Some(&without)).unwrap(),
        WorkspacePolicies::from_value(Some(&json!({"poc": {"leases": "on"}}))).unwrap()
    );
    assert_ne!(
        p,
        WorkspacePolicies::from_value(Some(&json!({"poc": {"leases": "on"}}))).unwrap()
    );
}

#[test]
fn class_sp3_lookup_source_keys_are_read_and_ignored() {
    // every shape a workspace.json written before sources-prune (or by hand) may carry: none fails, none changes a policy, and the
    // manifest form is the one an untouched default writes
    let base = WorkspacePolicies::default();
    let variants = [
        json!({"sources": []}),
        json!({"sources": [{"name": "people", "kind": "people_directory", "transport": {"type": "file", "path": "r.csv"}}]}),
        json!({"sources": "not-a-list"}),
        json!({"poc": {"sources_auto": false}}),
        json!({"poc": {"sources_auto": "no"}}),
        json!({"poc": {"sources_auto_max": 2030}}),
        json!({"poc": {"sources_auto_max": "many"}}),
        json!({"sources": [], "poc": {"sources_auto": true, "sources_auto_max": null}}),
    ];
    for v in &variants {
        let p = WorkspacePolicies::from_value(Some(v)).unwrap_or_else(|e| panic!("{v}: {e:?}"));
        assert_eq!(p, base, "{v}");
        assert_eq!(p.to_value(), base.to_value(), "{v}");
        assert_eq!(p.to_value()["sources"], json!([]));
        assert_eq!(p.to_value()["poc"]["sources_auto"], json!(true));
    }
    // near-miss: a key next to them is still read
    let p = WorkspacePolicies::from_value(Some(&json!({"poc": {"sources_auto": false, "leases": "on"}})))
        .unwrap();
    assert_eq!(p.leases, "on");
    assert_ne!(p, base);
}

#[test]
fn workspace_id_matches_the_reference_vector() {
    // from conformance/cases/workspace.workspace_id+r2.jsonl
    let mut ws = Workspace::at("/x/out/t.db", "/x/corpus", Some("/x/out".into()), Some(""));
    ws.name = String::new();
    ws.created_at = String::new();
    assert_eq!(ws.workspace_id(), "ws_91a3a824898c0c74");
    ws.name = "Mine".into();
    ws.created_at = "2026-12-09T00:00:00Z".into();
    assert_eq!(ws.workspace_id(), "ws_80a2cb4403f19fb8");
}

#[test]
fn create_open_roundtrip_and_lock() {
    let dir = tempfile::tempdir().unwrap();
    let clock = SettableClock::at(1_796_817_600);
    let ws = Workspace::create(
        dir.path(),
        Some("mine"),
        None,
        Some(Arc::new(clock)),
        false,
        Some(&json!({})),
    )
    .unwrap();
    assert_eq!(ws.created_at, "2026-12-09T12:00:00Z");
    let again = Workspace::open(dir.path(), false, None).unwrap();
    assert_eq!(again.workspace_id(), ws.workspace_id());
    assert_eq!(again.fingerprint(), ws.fingerprint());
    assert_eq!(
        Workspace::create(dir.path(), None, None, None, false, None)
            .unwrap_err()
            .code,
        ErrorCode::WorkspaceExists
    );
    let guard = ws.lock(0.0, 0.01).unwrap();
    let e = again.lock(0.05, 0.01).unwrap_err();
    assert_eq!(e.code, ErrorCode::WorkspaceLocked);
    assert_eq!(e.retry_after_seconds, Some(1));
    drop(guard);
    assert!(again.lock(0.0, 0.01).is_ok());
}

#[test]
fn registry_append_and_read() {
    let dir = tempfile::tempdir().unwrap();
    let ws = Workspace::create(dir.path(), Some("r"), None, None, false, None).unwrap();
    assert_eq!(ws.registry_lines().unwrap(), 0);
    let lines = ws
        .append_registry(
            &[
                json!({"surface": "Hydra", "status": "alias"}),
                json!({"status": "noise"}),
            ],
            None,
        )
        .unwrap();
    assert_eq!(lines.len(), 2);
    let ev = registry::read_registry(&ws.corpus_dir).unwrap();
    assert_eq!(ev.len(), 2);
    assert_eq!(ev[0].0["surface"], "Hydra");
}

#[test]
fn idempotency_replay_mismatch_expiry() {
    let clock = SettableClock::at(1_796_817_600);
    let mut ws = Workspace::at("/x/t.db", "/x/corpus", None, Some("c"));
    ws.clock = Arc::new(clock.clone());
    let store = SqliteStore::open(":memory:", OpenMode::ReadWrite, "t").unwrap();
    let mut calls = 0;
    let key = "key-00001";
    let req = json!({"surface": "A"});
    let (r1, rc1) = idempotency::run(&store, &ws, "op.a", Some(key), &req, || {
        calls += 1;
        Ok(json!({"n": calls}))
    })
    .unwrap();
    assert_eq!(
        (r1, rc1.as_ref().map(|r| r.replayed)),
        (json!({"n": 1}), Some(false))
    );
    let (r2, rc2) = idempotency::run(&store, &ws, "op.a", Some(key), &req, || {
        calls += 1;
        Ok(json!({"n": calls}))
    })
    .unwrap();
    assert_eq!((r2, rc2.map(|r| r.replayed)), (json!({"n": 1}), Some(true)));
    let e = idempotency::run(&store, &ws, "op.a", Some(key), &json!({"surface": "B"}), || {
        Ok(json!(1))
    })
    .unwrap_err();
    assert_eq!(e.code, ErrorCode::IdempotencyMismatch);
    clock.advance(8 * 86_400);
    let (r3, rc3) = idempotency::run(&store, &ws, "op.a", Some(key), &json!({"surface": "B"}), || {
        Ok(json!({"n": 9}))
    })
    .unwrap();
    assert_eq!((r3, rc3.map(|r| r.replayed)), (json!({"n": 9}), Some(false)));
    clock.advance(8 * 86_400);
    assert_eq!(idempotency::prune(&store, &ws, None).unwrap(), 1);
    assert_eq!(check_key("short").unwrap_err().code, ErrorCode::InvalidRequest);
    assert_eq!(request_sha256(&json!({"a": 1})), request_sha256(&json!({"a": 1})));
}

#[test]
fn post_m7_policies_round_trip_and_are_emitted_only_when_set() {
    use crate::WorkspacePolicies;
    use serde_json::json;
    let d = WorkspacePolicies::default().to_value();
    assert_eq!(
        d["poc"],
        json!({"derive": true, "sources_auto": true, "sources_auto_max": null, "leases": "off", "idempotency_days": 7})
    );
    let v = json!({"poc": {"owner": "ada-brook", "passes": {"review": 1, "chunk_target": "900"}, "derive_rule_version": 5,
                           "promote_gate": false, "backlog": {"daily_review": 10, "weights": {"query": 7.0}}}});
    let p = WorkspacePolicies::from_value(Some(&v)).unwrap();
    assert_eq!(
        p.passes,
        vec![("chunk_target".to_string(), 900), ("review".to_string(), 1)]
    );
    assert_eq!(p.backlog.daily_review, 10);
    assert!((p.backlog.weight("query", 0.0) - 7.0).abs() < f64::EPSILON);
    assert!((p.backlog.weight("owner", 0.0) - 4.0).abs() < f64::EPSILON);
    let poc = &p.to_value()["poc"];
    assert_eq!(poc["owner"], json!("ada-brook"));
    assert_eq!(poc["passes"], json!({"chunk_target": 900, "review": 1}));
    assert_eq!(poc["derive_rule_version"], json!(5));
    assert_eq!(poc["promote_gate"], json!(false));
    assert_eq!(WorkspacePolicies::from_value(Some(&p.to_value())).unwrap(), p);
    let bad = json!({"poc": {"passes": {"nope": 1}}});
    assert!(WorkspacePolicies::from_value(Some(&bad)).is_err());
}

/// CJ-5: `seed.json` is `json.dumps(seed or {}, indent=2)`: the seed's own key order, ASCII escapes; a falsy seed is `{}`.
#[test]
fn create_writes_the_seed_in_its_own_order() {
    let dir = tempfile::tempdir().unwrap();
    let seed = json!({"persons": {"zed": {"type": "Person", "name": "Z\u{e9}", "aliases": ["b", "a"]}}, "projects": {}});
    Workspace::create(dir.path(), Some("s"), None, None, false, Some(&seed)).unwrap();
    assert_eq!(
        std::fs::read_to_string(dir.path().join("corpus/seed.json")).unwrap(),
        "{\n  \"persons\": {\n    \"zed\": {\n      \"type\": \"Person\",\n      \"name\": \"Z\\u00e9\",\n      \"aliases\": [\n        \"b\",\n        \"a\"\n      ]\n    }\n  },\n  \"projects\": {}\n}"
    );
    let d2 = tempfile::tempdir().unwrap();
    Workspace::create(d2.path(), Some("s"), None, None, false, Some(&json!(null))).unwrap();
    assert_eq!(
        std::fs::read_to_string(d2.path().join("corpus/seed.json")).unwrap(),
        "{}"
    );
}

/// WX-5: `policies.threads.status_lines` is off unless the manifest says true; only an enabled switch is written back, so a
/// manifest without it reads and writes back unchanged; a non-boolean value is refused.
#[test]
fn status_lines_switch_defaults_off_and_round_trips() {
    let off = WorkspacePolicies::from_value(Some(&json!({}))).unwrap();
    assert!(!off.status_lines);
    assert!(off.to_value().get("threads").is_none());
    let on = WorkspacePolicies::from_value(Some(&json!({"threads": {"status_lines": true}}))).unwrap();
    assert!(on.status_lines);
    assert_eq!(on.to_value()["threads"], json!({"status_lines": true}));
    assert!(
        WorkspacePolicies::from_value(Some(&on.to_value()))
            .unwrap()
            .status_lines
    );
    assert!(WorkspacePolicies::from_value(Some(&json!({"threads": {"status_lines": "yes"}}))).is_err());
}

/// simp-f SIF-2 (critic3 C3-16): `Workspace::from_env` (the `tks passes` binary) reads `policies.threads.status_lines` from
/// `root/workspace.json`, the one setting the daily reads too; `TKS_STATUS_LINES` (WX-5's variable) no longer sets it either way.
#[test]
fn class_passes_status_lines_from_workspace_json() {
    let env = |v: Option<&str>| {
        let mut m = std::collections::BTreeMap::new();
        if let Some(v) = v {
            m.insert("TKS_STATUS_LINES".to_string(), v.to_string());
        }
        m
    };
    // (workspace.json text or none, TKS_STATUS_LINES, expected): Some(bool) = the switch, None = the open is refused
    let cases: [(Option<&str>, Option<&str>, Option<bool>); 12] = [
        (None, None, Some(false)),
        (None, Some("1"), Some(false)),
        (Some("not json"), Some("1"), Some(false)),
        (Some("[1, 2]"), None, Some(false)),
        (Some(r#"{"policies": {}}"#), Some("1"), Some(false)),
        (
            Some(r#"{"policies": {"recall": {"newer_state": false}}}"#),
            None,
            Some(false),
        ),
        (Some(r#"{"policies": {"threads": {}}}"#), Some("1"), Some(false)),
        (
            Some(r#"{"policies": {"threads": {"status_lines": true}}}"#),
            None,
            Some(true),
        ),
        (
            Some(r#"{"policies": {"threads": {"status_lines": true}}}"#),
            Some("0"),
            Some(true),
        ),
        (
            Some(r#"{"policies": {"threads": {"status_lines": false}}}"#),
            Some("1"),
            Some(false),
        ),
        (
            Some(r#"{"name": "w", "policies": {"owner": "Ines Varga", "threads": {"status_lines": true}}}"#),
            Some("yes"),
            Some(true),
        ),
        (
            Some(r#"{"policies": {"threads": {"status_lines": "yes"}}}"#),
            None,
            None,
        ),
    ];
    for (k, (manifest, var, want)) in cases.iter().enumerate() {
        let dir = tempfile::tempdir().unwrap();
        if let Some(m) = manifest {
            std::fs::write(dir.path().join(crate::MANIFEST), m).unwrap();
        }
        let got = Workspace::from_env(dir.path(), &env(*var))
            .ok()
            .map(|w| w.policies.status_lines);
        assert_eq!(got, *want, "case {k}: {manifest:?} TKS_STATUS_LINES={var:?}");
    }
}

/// lock-fix, class `class_lock_holder_names_a_live_recorded_holder_only`: [`Workspace::lock_holder`] names the process that holds
/// `out/.workspace.lock` AND recorded itself (a writable `tks serve` / `tks mcp`); variants differ in the recorded kind and extra
/// fields. Near misses: a free lock, a held lock with no record (a maintenance command), a record left by a holder that is gone
/// (the lock is free), a record naming a pid that does not exist, a record that is not JSON; and a new holder clears an old record.
#[test]
fn class_lock_holder_names_a_live_recorded_holder_only() {
    let me = u64::from(std::process::id());
    for (kind, extra) in [
        ("tks serve", json!(null)),
        ("tks mcp", json!("x")),
        ("tks serve", json!({"url": "http://127.0.0.1:2029"})),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let ws = Workspace::create(dir.path(), Some("w"), None, None, false, Some(&json!({}))).unwrap();
        let other = Workspace::open(dir.path(), true, None).unwrap();
        assert_eq!(other.lock_holder(), None, "no lock file yet");
        let mut g = ws.lock(0.0, 0.01).unwrap();
        assert_eq!(other.lock_holder(), None, "held without a record");
        let rec = json!({"pid": me, "kind": kind, "extra": extra});
        g.record_holder(&rec);
        assert_eq!(other.lock_holder(), Some(rec.clone()));
        // a second writer is refused; the record stays the first holder's
        assert_eq!(
            other.lock(0.0, 0.01).unwrap_err().code,
            ErrorCode::WorkspaceLocked
        );
        assert_eq!(other.lock_holder(), Some(rec));
        drop(g);
        assert_eq!(other.lock_holder(), None, "released");
        assert_eq!(
            std::fs::read(ws.lock_path()).unwrap(),
            b"",
            "the record is cleared on drop"
        );
        // a record left behind (a killed holder) is not a holder, and the next holder starts clean
        std::fs::write(ws.lock_path(), format!("{{\"pid\": {me}, \"kind\": \"{kind}\"}}")).unwrap();
        assert_eq!(other.lock_holder(), None, "stale record, free lock");
        let g2 = ws.lock(0.0, 0.01).unwrap();
        assert_eq!(other.lock_holder(), None, "a new holder clears the stale record");
        drop(g2);
        for bad in [
            "not json",
            "{\"kind\": \"tks serve\"}",
            "{\"pid\": 4294967295, \"kind\": \"tks serve\"}",
        ] {
            let mut g = ws.lock(0.0, 0.01).unwrap();
            g.record_holder(&json!({}));
            std::fs::write(ws.lock_path(), bad).unwrap();
            assert_eq!(other.lock_holder(), None, "{bad}");
            drop(g);
        }
    }
}
