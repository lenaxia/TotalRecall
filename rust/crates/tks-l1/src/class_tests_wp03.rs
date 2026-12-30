//! Class-level regression tests of WP03 (fix-plan D23, D24): document dates are real calendar days, and every keyed operation has its
//! own idempotency name, one hash rule and its own receipt. Invented names, 2029-2031.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::too_many_lines
)] // class tests: a test fails by panicking

use crate::{Dispatcher, OpError};
use serde_json::{Value, json};
use tks_core::ErrorCode;
use tks_engine::facade::Tks;
use tks_store::Store;
use tks_tasks::PassConfig;
use tks_workspace::Workspace;

fn open(readonly: bool) -> (tempfile::TempDir, Dispatcher) {
    let dir = tempfile::tempdir().unwrap();
    let corpus = dir.path().join("corpus");
    std::fs::create_dir_all(corpus.join("docs")).unwrap();
    std::fs::write(
        corpus.join("seed.json"),
        json!({"persons": {"bram": {"type": "Person", "name": "Bram Oyelaran", "aliases": ["Bram Oyelaran"]}},
               "services": {"compost-tracker": {"type": "Service", "name": "Compost Tracker", "aliases": ["Compost Tracker"]}}})
        .to_string(),
    )
    .unwrap();
    std::fs::write(corpus.join("manifest.json"), "{}").unwrap();
    let ws = Workspace::at(
        dir.path().join("t.db"),
        &corpus,
        Some(dir.path().to_path_buf()),
        Some("t"),
    );
    if readonly {
        drop(Tks::open(ws.clone(), false).unwrap());
    }
    let tks = Tks::open(ws, readonly).unwrap();
    (dir, Dispatcher::new(tks, PassConfig::default(), true))
}

fn code(r: Result<Value, OpError>) -> ErrorCode {
    r.unwrap_err().code
}

fn put(date: &str, n: usize) -> Value {
    json!({"external_key": format!("notes/d{n}.md"), "text": format!("Bram Oyelaran owns the importer ({n})."), "date": date,
           "idempotency_key": format!("wp03-date-{n:04}")})
}

/// D23 (WSC-25, API-I8): `documents.put` stores only a date every read side accepts as `as_of` / `since`: an ASCII `YYYY-MM-DD`
/// that is a real day. A day that does not exist, or one written with other decimal digits, is `BAD_DATE` at `date`; a string of
/// another shape stays `INVALID_REQUEST`; real days of every kind of month are stored and usable as `as_of`.
#[test]
fn class_document_dates_are_real_calendar_days() {
    let (_dir, mut d) = open(false);
    let not_days = [
        "2030-02-30",
        "2031-02-29",
        "2029-04-31",
        "2030-13-01",
        "2030-00-12",
        "2031-06-00",
        "0000-01-01",
        "\u{0662}\u{0660}\u{0663}\u{0660}-\u{0660}\u{0663}-\u{0660}\u{0664}", // Arabic-Indic 2030-03-04
        "\u{FF12}\u{FF10}\u{FF13}\u{FF11}-\u{FF10}\u{FF11}-\u{FF11}\u{FF15}", // fullwidth 2031-01-15
        "2030-0\u{0663}-04",                                                  // one other digit
    ];
    for (n, s) in not_days.iter().enumerate() {
        let e = d.call("documents.put", &put(s, n)).unwrap_err();
        assert_eq!(e.code, ErrorCode::BadDate, "{s:?}: {e:?}");
        assert_eq!(e.details["path"], json!("date"), "{s:?}");
    }
    for (n, s) in [
        "2030-3-04",
        "30-03-04",
        "2030/03/04",
        "yesterday",
        "2030-03-04T00:00",
    ]
    .iter()
    .enumerate()
    {
        assert_eq!(
            code(d.call("documents.put", &put(s, 100 + n))),
            ErrorCode::InvalidRequest,
            "{s:?}"
        );
    }
    // near-misses: real days, including the last day of short months and a leap day outside 2029-2031
    let days = [
        "2029-12-31",
        "2030-02-28",
        "2030-04-30",
        "2031-06-30",
        "2032-02-29",
        "2031-01-01",
    ];
    for (n, s) in days.iter().enumerate() {
        let r = d
            .call("documents.put", &put(s, 200 + n))
            .unwrap_or_else(|e| panic!("{s}: {e:?}"));
        let doc = r["document"]["doc_id"].as_str().unwrap().to_string();
        let got = d.call("documents.get", &json!({"doc_id": doc})).unwrap();
        assert_eq!(
            got.pointer("/document/date").or_else(|| got.get("date")),
            Some(&json!(s)),
            "{got}"
        );
        d.call("facts.query", &json!({"text": "Bram Oyelaran"})).unwrap();
    }
    // nothing of a refused call reached the manifest
    let man = std::fs::read_to_string(d.tks.ws.manifest_path()).unwrap();
    for s in not_days {
        assert!(!man.contains(s), "{s} in the manifest");
    }
}

fn stored_ops(d: &Dispatcher, key: &str) -> Vec<String> {
    let mut v: Vec<String> = d
        .tks
        .store
        .query(
            "SELECT operation FROM idempotency_keys WHERE idempotency_key=? ORDER BY operation",
            &[json!(key)],
        )
        .unwrap()
        .iter()
        .filter_map(|r| tks_store::row_str(r, "operation").map(str::to_string))
        .collect();
    v.sort();
    v
}

fn with_key(mut req: Value, key: &str) -> Value {
    req["idempotency_key"] = json!(key);
    req
}

fn receipt_key(v: &Value) -> Option<String> {
    v.pointer("/receipt/idempotency_key")
        .and_then(Value::as_str)
        .map(str::to_string)
}

/// D24 (API-I1..I7, API-20): every keyed operation records its key under ITS OWN name, so one key used on two operations never
/// replays the other's answer nor fails as a mismatch; the request is hashed by one rule (the request without `idempotency_key` and
/// `actor`): a retry that differs only in `actor` replays, one that differs in anything else is `IDEMPOTENCY_MISMATCH`; a result
/// carries a receipt only when this call was keyed, and then its own key; `poc.promote` is keyed; `poc.prune_idempotency` is a write
/// (needs a key, refused on a read-only workspace); `auto.revert` records its reason.
#[test]
fn class_idempotency_keys_are_per_operation_and_receipts_are_own() {
    let (dir, mut d) = open(false);
    // a document of each kind, by the two writers, with ONE key shared by both operations in each pair
    let docs = [
        (
            "m1",
            "2030-03-04",
            "Halvard sync\nCompost Tracker (CT) is a service that tracks piles.\nBram Oyelaran owns CT.\n",
        ),
        (
            "t1",
            "2030-05-12",
            "Source: ticket\nSubject: Lantern lag\n\nBram Oyelaran will rotate the keys.\n",
        ),
        (
            "e1",
            "2031-01-20",
            "Subject: RE: Tamsin cutover\n\nBram Oyelaran owns the Tamsin cutover.\n",
        ),
        (
            "g1",
            "2029-09-09",
            "Pellworth design\n\nThe importer keeps one queue per tenant.\n",
        ),
    ];
    for (n, (id, date, text)) in docs.iter().enumerate() {
        let key = format!("wp03-shared-{n:04}");
        let a = d
            .call(
                "poc.ingest_doc",
                &json!({"text": text, "source": format!("{id}.md"), "date": date, "doc_id": id, "idempotency_key": key}),
            )
            .unwrap();
        assert_eq!(receipt_key(&a).as_deref(), Some(key.as_str()));
        assert_eq!(a["receipt"]["replayed"], json!(false));
        let b = d
            .call(
                "documents.put",
                &json!({"external_key": format!("ext/{id}"), "text": format!("{text}\nrev"), "date": date, "idempotency_key": key}),
            )
            .unwrap_or_else(|e| panic!("documents.put after poc.ingest_doc with key {key}: {e:?}"));
        assert_eq!(b["receipt"]["replayed"], json!(false), "{b}");
        assert!(b.pointer("/document/doc_id").is_some(), "{b}");
        assert_eq!(
            stored_ops(&d, &key),
            vec!["documents.put".to_string(), "poc.ingest_doc".to_string()]
        );
    }
    // the poc writes are recorded under their own wire names
    let resp = json!({"facts": [{"subject": "bram", "predicate": "owns", "object": "compost-tracker", "object_kind": "entity",
        "assertion_mode": "FORWARD_DECISION", "time_resolution": "EXPLICIT_DATE", "valid_from": "2030-03-04",
        "quote": "Bram Oyelaran owns CT.", "qualifiers": {}, "supersedes": null},
        {"subject": "CT", "predicate": "uses", "object": "compost-tracker", "object_kind": "entity",
        "assertion_mode": "FORWARD_DECISION", "time_resolution": "EXPLICIT_DATE", "valid_from": "2030-03-04",
        "quote": "Compost Tracker (CT) is a service that tracks piles.", "qualifiers": {}, "supersedes": null}]});
    let r = d
        .call(
            "poc.apply_response",
            &with_key(json!({"doc_id": "m1", "response": resp}), "wp03-apply-0001"),
        )
        .unwrap();
    assert_eq!(receipt_key(&r).as_deref(), Some("wp03-apply-0001"));
    assert_eq!(
        stored_ops(&d, "wp03-apply-0001"),
        vec!["poc.apply_response".to_string()]
    );
    let r = d.call(
        "poc.answer_group",
        &with_key(
            json!({"members": ["Pellworth"], "answer": "new:Team"}),
            "wp03-group-0001",
        ),
    );
    if r.is_ok() {
        assert_eq!(
            stored_ops(&d, "wp03-group-0001"),
            vec!["poc.answer_group".to_string()]
        );
    }

    // one hash rule: `actor` is not part of the request; any other field is
    let flag = json!({"doc_id": "t1", "add": ["possible_hr"]});
    let f1 = d
        .call("documents.flag", &with_key(flag.clone(), "wp03-flag-0001"))
        .unwrap();
    assert_eq!(f1["receipt"]["replayed"], json!(false));
    let mut with_actor = with_key(flag.clone(), "wp03-flag-0001");
    with_actor["actor"] = json!({"kind": "agent", "id": "worker-7"});
    let f2 = d.call("documents.flag", &with_actor).unwrap();
    assert_eq!(
        f2["receipt"]["replayed"],
        json!(true),
        "a retry that adds an actor replays: {f2}"
    );
    assert_eq!(
        code(d.call(
            "documents.flag",
            &with_key(json!({"doc_id": "t1", "add": ["draft"]}), "wp03-flag-0001")
        )),
        ErrorCode::IdempotencyMismatch
    );
    let ck: String = d
        .tks
        .store
        .query("SELECT claim_key FROM facts ORDER BY claim_key", &[])
        .unwrap()
        .first()
        .and_then(|r| tks_store::row_str(r, "claim_key").map(str::to_string))
        .expect("a fact of m1");
    let dm = json!({"claim_key": ck, "reason": "wrong reading"});
    d.call("facts.dismiss", &with_key(dm, "wp03-dismiss-001"))
        .unwrap();
    let rs = json!({"claim_key": ck, "reason": "it was right"});
    let r1 = d
        .call("facts.restore", &with_key(rs.clone(), "wp03-restore-01"))
        .unwrap();
    assert_eq!(receipt_key(&r1).as_deref(), Some("wp03-restore-01"));
    let mut restore_with_actor = with_key(rs, "wp03-restore-01");
    restore_with_actor["actor"] = json!({"id": "ana"});
    assert_eq!(
        d.call("facts.restore", &restore_with_actor).unwrap()["receipt"]["replayed"],
        json!(true)
    );
    assert_eq!(
        code(d.call(
            "facts.restore",
            &with_key(
                json!({"claim_key": ck, "reason": "another reason"}),
                "wp03-restore-01"
            )
        )),
        ErrorCode::IdempotencyMismatch,
        "the reason is part of the request"
    );
    let rq = json!({"external_key": "ext/x9", "text": "Bram Oyelaran owns the queue.", "date": "2030-07-01"});
    d.call("documents.put", &with_key(rq.clone(), "wp03-put-actor1"))
        .unwrap();
    let mut put_with_actor = with_key(rq, "wp03-put-actor1");
    put_with_actor["actor"] = json!({"id": "importer-bot"});
    assert_eq!(
        d.call("documents.put", &put_with_actor).unwrap()["receipt"]["replayed"],
        json!(true)
    );

    // own receipts: an unkeyed mutating call right after a keyed one carries no receipt (a dry run is not keyed)
    for (op, req) in [
        (
            "entities.split",
            json!({"entity_id": "bram", "new_entity_id": "bram-2", "name": "Bram O.", "type": "Person", "aliases": ["Bram O."],
                   "reason": "two people", "dry_run": true, "idempotency_key": "wp03-dry-00001"}),
        ),
        (
            "entities.alias_remove",
            json!({"entity_id": "bram", "aliases": ["Bram Oyelaran"], "reason": "x", "dry_run": true, "idempotency_key": "wp03-dry-00002"}),
        ),
    ] {
        d.call(
            "documents.flag",
            &with_key(
                json!({"doc_id": "e1", "add": ["draft"]}),
                &format!("wp03-before-{op}"),
            ),
        )
        .unwrap();
        if let Ok(v) = d.call(op, &req) {
            assert!(
                receipt_key(&v).is_none() || receipt_key(&v).as_deref() == req["idempotency_key"].as_str(),
                "{op}: a receipt that is not this call's: {v}"
            );
        }
    }
    // a failing keyed call does not leave its receipt for the next one
    let _ = d.call(
        "documents.flag",
        &with_key(json!({"doc_id": "nope"}), "wp03-fail-00001"),
    );
    let s = d.call("workspace.stats", &json!({})).unwrap();
    assert!(s.get("receipt").is_none(), "a read carries a receipt: {s}");

    // poc.promote is keyed and replays
    let p1 = d
        .call("poc.promote", &json!({"idempotency_key": "wp03-promote-01"}))
        .unwrap();
    assert_eq!(receipt_key(&p1).as_deref(), Some("wp03-promote-01"), "{p1}");
    let p2 = d
        .call("poc.promote", &json!({"idempotency_key": "wp03-promote-01"}))
        .unwrap();
    assert_eq!(p2["receipt"]["replayed"], json!(true));
    assert_eq!(stored_ops(&d, "wp03-promote-01"), vec!["poc.promote".to_string()]);

    // auto.revert and clarifications.undo: their own names; the revert records its reason
    let run = d
        .call(
            "auto.run",
            &json!({"full": true, "idempotency_key": "wp03-autorun-01"}),
        )
        .unwrap();
    let dec: Option<String> = d
        .tks
        .store
        .query(
            "SELECT decision_id FROM auto_decisions WHERE state='auto' ORDER BY decision_id",
            &[],
        )
        .ok()
        .and_then(|r| {
            r.first()
                .and_then(|r| tks_store::row_str(r, "decision_id").map(str::to_string))
        });
    let dec = dec.unwrap_or_else(|| panic!("auto.run made no decision: {run}"));
    let rv = d
        .call(
            "auto.revert",
            &json!({"decision_id": dec, "reason": "CT is the Corvid Tracker here", "idempotency_key": "wp03-revert-001"}),
        )
        .unwrap();
    assert_eq!(receipt_key(&rv).as_deref(), Some("wp03-revert-001"));
    assert_eq!(stored_ops(&d, "wp03-revert-001"), vec!["auto.revert".to_string()]);
    // the same key on clarifications.undo of the same decision is its own call (already undone, not a replay of the revert)
    let u = d.call(
        "clarifications.undo",
        &json!({"decision_id": dec, "idempotency_key": "wp03-revert-001"}),
    );
    assert!(
        u.as_ref()
            .map_or(true, |v| v["receipt"]["replayed"] != json!(true)),
        "clarifications.undo replayed auto.revert's answer: {u:?}"
    );
    let log = std::fs::read_to_string(dir.path().join("corpus").join("registry_log.jsonl")).unwrap();
    let rev: Vec<Value> = log
        .lines()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .filter(|e| e["status"] == json!("auto_reverted"))
        .collect();
    assert!(!rev.is_empty(), "no auto_reverted event");
    assert!(
        rev.iter()
            .all(|e| e["reason"] == json!("CT is the Corvid Tracker here")),
        "{rev:?}"
    );

    // poc.prune_idempotency is a write
    assert_eq!(
        code(d.call("poc.prune_idempotency", &json!({"days": 0}))),
        ErrorCode::InvalidRequest,
        "a write without a key"
    );
    d.call(
        "poc.prune_idempotency",
        &json!({"days": 30, "idempotency_key": "wp03-prune-0001"}),
    )
    .unwrap();
    drop(d);
    let (_d2, mut ro) = open(true);
    assert_eq!(
        code(ro.call(
            "poc.prune_idempotency",
            &json!({"days": 0, "idempotency_key": "wp03-prune-0002"})
        )),
        ErrorCode::ReadOnly
    );
}
