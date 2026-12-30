use crate::{Dispatcher, OpError};
use serde_json::{Value, json};
use tks_core::ErrorCode;
use tks_engine::facade::Tks;
use tks_tasks::PassConfig;
use tks_workspace::Workspace;

fn open(require_keys: bool, readonly: bool) -> (tempfile::TempDir, Dispatcher) {
    let dir = tempfile::tempdir().unwrap();
    let corpus = dir.path().join("corpus");
    std::fs::create_dir_all(corpus.join("docs")).unwrap();
    std::fs::write(
        corpus.join("seed.json"),
        json!({"persons": {"ana": {"type": "Person", "name": "Ana", "aliases": ["Ana"]}},
               "projects": {"orchard": {"type": "Project", "name": "Orchard", "aliases": ["Orchard"]}}})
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
    (dir, Dispatcher::new(tks, PassConfig::default(), require_keys))
}

fn code(r: Result<Value, OpError>) -> ErrorCode {
    r.unwrap_err().code
}

#[test]
fn unknown_operation_and_bad_requests_are_spec_errors() {
    let (_d, mut d) = open(true, false);
    assert_eq!(code(d.call("nope.nope", &json!({}))), ErrorCode::Unsupported);
    assert_eq!(
        code(d.call("workspace.stats", &json!([1]))),
        ErrorCode::InvalidRequest
    );
    let e = d.call("workspace.stats", &json!({"x": 1, "a": 2})).unwrap_err();
    assert_eq!(e.code, ErrorCode::InvalidRequest);
    assert_eq!(e.details["unknown"], json!(["a", "x"]));
    assert_eq!(e.details["path"], json!("a"));
    let e = d.call("facts.ask", &json!({"subject": "orchard"})).unwrap_err();
    assert_eq!(e.details["path"], json!("predicate"));
    // a mutating operation needs a well-formed key
    assert_eq!(code(d.call("poc.promote", &json!({}))), ErrorCode::InvalidRequest);
    assert_eq!(
        code(d.call("poc.promote", &json!({"idempotency_key": "short"}))),
        ErrorCode::InvalidRequest
    );
    assert!(
        d.call(
            "clarifications.undo",
            &json!({"last": 1, "idempotency_key": "undo-0001-ok"})
        )
        .is_ok()
    );
}

#[test]
fn the_envelope_has_every_property() {
    let (_d, mut d) = open(true, false);
    let env = d
        .call("workspace.stats", &json!({"bogus": true}))
        .unwrap_err()
        .envelope();
    let keys: Vec<&str> = env.as_object().unwrap().keys().map(String::as_str).collect();
    assert_eq!(
        keys,
        [
            "code",
            "message",
            "retryable",
            "retry_after_seconds",
            "issues",
            "docs",
            "details"
        ]
    );
    assert_eq!(env["code"], json!("INVALID_REQUEST"));
    assert_eq!(env["retryable"], json!(false));
    assert_eq!(env["details"]["path"], json!("bogus"));
    let e = OpError::new(ErrorCode::LeaseExpired, "x".repeat(900));
    assert_eq!(e.envelope()["message"].as_str().unwrap().chars().count(), 500);
    assert_eq!(e.http_status(), 409);
    assert_eq!(
        OpError::new(ErrorCode::Internal, "").envelope()["message"],
        json!("INTERNAL")
    );
}

#[test]
fn capabilities_list_what_is_served() {
    let (_d, mut d) = open(true, false);
    let c = d.call("workspace.capabilities", &json!({})).unwrap();
    assert_eq!(c["ontology_version"], json!(tks_ontology::ONTOLOGY_VERSION));
    let ops: Vec<&str> = c["operations"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(Value::as_str)
        .collect();
    assert!(
        ops.contains(&"tasks.next")
            && ops.contains(&"clarifications.apply_pack")
            && ops.contains(&"documents.put")
            && ops.contains(&"documents.revisions")
            && ops.contains(&"tasks.reconcile")
    );
    assert!(
        c["extensions"]
            .as_array()
            .unwrap()
            .contains(&json!("poc.ingest_doc"))
    );
}

#[test]
fn a_read_only_workspace_refuses_writes() {
    let (_d, mut d) = open(false, true);
    assert_eq!(
        code(d.call("clarifications.undo", &json!({"last": 1}))),
        ErrorCode::ReadOnly
    );
    assert!(d.call("workspace.stats", &json!({})).is_ok());
}

#[test]
fn ingest_apply_ask_round_trip_with_receipts() {
    let (_d, mut d) = open(true, false);
    let r = d
        .call(
            "poc.ingest_doc",
            &json!({"text": "Ana owns Orchard.", "source": "n1.md", "date": "2026-11-02", "doc_id": "n1", "idempotency_key": "ingest-0001"}),
        )
        .unwrap();
    assert_eq!(r["receipt"]["idempotency_key"], json!("ingest-0001"));
    assert_eq!(r["receipt"]["replayed"], json!(false));
    let resp = json!({"facts": [{"subject": "ana", "predicate": "owns", "object": "orchard", "object_kind": "entity", "assertion_mode": "FORWARD_DECISION",
        "time_resolution": "EXPLICIT_DATE", "valid_from": "2026-11-02", "quote": "Ana owns Orchard.", "qualifiers": {}, "supersedes": null}]});
    let applied = d
        .call(
            "poc.apply_response",
            &json!({"doc_id": "n1", "response": resp, "idempotency_key": "apply-0001"}),
        )
        .unwrap();
    assert_eq!(applied["ingested"], json!(1), "{applied}");
    let again = d
        .call(
            "poc.apply_response",
            &json!({"doc_id": "n1", "response": resp, "idempotency_key": "apply-0001"}),
        )
        .unwrap();
    assert_eq!(again["receipt"]["replayed"], json!(true));
    let a = d
        .call(
            "facts.ask",
            &json!({"subject": "orchard", "predicate": "owns", "via_object": true}),
        )
        .unwrap();
    assert_eq!(a["status"], json!("SET"), "{a}");
    assert_eq!(a["members"][0]["who"], json!("ana"));
    // the history flag is served (a document with one revision has nothing withdrawn: the same answer)
    let h = d
        .call(
            "facts.ask",
            &json!({"subject": "orchard", "predicate": "owns", "via_object": true, "include_history": true}),
        )
        .unwrap();
    assert_eq!(h["status"], json!("SET"));
    // a different request under a used key
    assert_eq!(
        code(d.call(
            "poc.apply_response",
            &json!({"doc_id": "n1", "response": {"facts": []}, "idempotency_key": "apply-0001"})
        )),
        ErrorCode::IdempotencyMismatch
    );
}

#[test]
fn work_items_flow_through_the_wire_names() {
    let (_d, mut d) = open(true, false);
    d.call("poc.ingest_doc", &json!({"text": "Ana owns Orchard.\n", "source": "n1.md", "date": "2026-11-02", "doc_id": "n1", "idempotency_key": "ingest-0002"})).unwrap();
    let plan = d
        .call("tasks.plan", &json!({"idempotency_key": "plan-0001"}))
        .unwrap();
    assert!(plan["by_kind"].is_object(), "{plan}");
    let next = d
        .call(
            "tasks.next",
            &json!({"worker": {"id": "w1"}, "idempotency_key": "next-0001"}),
        )
        .unwrap();
    let item = &next["items"][0];
    assert_eq!(item["kind"], json!("categorize_document"));
    assert_eq!(item["step_token"].as_str().unwrap().len(), 8);
    // a token that is not 8 hex digits is INVALID_REQUEST at the wire, never STEP_TOKEN_MISMATCH
    let bad = d.call(
        "tasks.submit",
        &json!({"work_item_id": item["work_item_id"], "lease_id": item["lease"]["lease_id"], "response": {}, "step_token": "XYZ", "idempotency_key": "sub-0001"}),
    );
    let e = bad.unwrap_err();
    assert_eq!(
        (e.code, e.details["path"].clone()),
        (ErrorCode::InvalidRequest, json!("step_token"))
    );
    let wrong = d.call(
        "tasks.submit",
        &json!({"work_item_id": item["work_item_id"], "lease_id": item["lease"]["lease_id"], "response": {}, "step_token": "00000000", "idempotency_key": "sub-0002"}),
    );
    assert_eq!(code(wrong), ErrorCode::StepTokenMismatch);
    let rel = d.call("tasks.release", &json!({"work_item_id": item["work_item_id"], "lease_id": item["lease"]["lease_id"], "reason": "bogus", "idempotency_key": "rel-0001"}));
    assert_eq!(code(rel), ErrorCode::InvalidRequest);
    let st = d.call("tasks.status", &json!({})).unwrap();
    assert_eq!(st["documents"][0]["doc_id"], json!("n1"));
}

#[test]
fn the_review_queue_pack_round_trip_runs() {
    let (_d, mut d) = open(true, false);
    let q = d.call("clarifications.queue", &json!({"limit": 5})).unwrap();
    assert_eq!(q["totals"]["clarification_groups"], json!(0));
    assert_eq!(
        code(d.call("clarifications.queue", &json!({"limit": 500}))),
        ErrorCode::InvalidRequest
    );
    let p = d.call("clarifications.pack", &json!({})).unwrap();
    assert_eq!(p["questions"], json!([]));
    let r = d
        .call(
            "clarifications.apply_pack",
            &json!({"index": [], "answers": [], "dry_run": true, "idempotency_key": "pack-0001-x"}),
        )
        .unwrap();
    assert_eq!(r["applied"], json!(0));
}

#[test]
fn documents_have_revisions_and_the_wire_shapes_of_the_reference() {
    let (_d, mut d) = open(true, false);
    let put = |d: &mut Dispatcher, text: &str, key: &str, rev: Option<i64>| {
        let mut a = json!({"external_key": "plans/orchard.md", "text": text, "date": "2026-03-01", "fidelity": "DESIGN_DOC", "idempotency_key": key});
        if let Some(r) = rev {
            a["revision"] = json!(r);
        }
        d.call("documents.put", &a)
    };
    let t1 = "# Orchard\n\nAna owns Orchard.\n\nTarget is Q4.\n";
    let r1 = put(&mut d, t1, "put-0000-0001", None).unwrap();
    assert_eq!(r1["document"]["revision"], json!(1));
    let id = r1["document"]["doc_id"].as_str().unwrap().to_string();
    assert!(id.starts_with("doc_"));
    assert!(r1.get("revision_diff").is_none());
    // the same key is a replay; another key with the same text a no-op that names no diff
    let replay = put(&mut d, t1, "put-0000-0001", None).unwrap();
    assert_eq!(replay["receipt"]["replayed"], json!(true));
    assert_eq!(replay["document"], r1["document"]);
    let same = put(&mut d, &format!("{t1}\n\n"), "put-0000-0002", None).unwrap();
    assert_eq!(same["document"]["revision"], json!(1));
    // a changed text is revision 2 with its diff; the old text is still readable
    let t2 = t1.replace("Q4", "Q1");
    let r2 = put(&mut d, &t2, "put-0000-0003", None).unwrap();
    assert_eq!(r2["document"]["revision"], json!(2));
    assert_eq!(r2["revision_diff"]["previous_revision"], json!(1));
    let g = d
        .call(
            "documents.get",
            &json!({"doc_id": id, "revision": 1, "include_text": true}),
        )
        .unwrap();
    assert_eq!(g["revision"], json!(1));
    assert_eq!(g["text"], json!(t1));
    let revs = d.call("documents.revisions", &json!({"doc_id": id})).unwrap();
    assert_eq!(revs["current_revision"], json!(2));
    assert_eq!(revs["revisions"].as_array().unwrap().len(), 2);
    assert_eq!(revs["revisions"][0]["current"], json!(false));
    // conflicts and bad requests are spec errors
    assert_eq!(
        code(put(&mut d, "Other text.\n", "put-0000-0004", Some(1))),
        ErrorCode::DocumentTextConflict
    );
    assert_eq!(
        code(put(&mut d, "x", "put-0000-0005", Some(0))),
        ErrorCode::InvalidRequest
    );
    assert_eq!(
        code(d.call("documents.get", &json!({"doc_id": id, "revision": 3}))),
        ErrorCode::InvalidRequest
    );
    assert_eq!(
        code(d.call("documents.revisions", &json!({"doc_id": "nope"}))),
        ErrorCode::NotFound
    );
    // flags, and the history flag of the read operations
    let f = d
        .call(
            "documents.flag",
            &json!({"doc_id": id, "add": ["possible_hr", "sensitive"], "idempotency_key": "flag-0000-0001"}),
        )
        .unwrap();
    // HR-0: possible_hr is accepted and dropped
    assert_eq!(f["document"]["flags"], json!(["sensitive"]));
    assert_eq!(f["document"]["possible_hr"], json!(false));
    assert!(
        d.call(
            "facts.query",
            &json!({"text": "Orchard", "include_history": true})
        )
        .is_ok()
    );
}

/// `idempotency.prune_settled`: a `tasks.plan` receipt that created nothing and a `tasks.next` receipt whose lease is released are
/// deleted; a `tasks.next` receipt holding a live lease stays.
#[test]
fn settled_task_receipts_are_pruned() {
    use tks_store::Store as _;
    let (_dir, d) = open(false, false);
    let st = &d.tks.store;
    st.execute_batch("PRAGMA foreign_keys=OFF").unwrap();
    let has = |op: &str, k: &str| {
        st.query(
            "SELECT 1 FROM idempotency_keys WHERE operation=? AND idempotency_key=?",
            &[json!(op), json!(k)],
        )
        .unwrap()
        .len()
    };
    let now = d.tks.ws.now_iso();
    for (op, k, res) in [
        ("tasks.plan", "plan-none", json!({"created": 0})),
        ("tasks.plan", "plan-some", json!({"created": 2})),
        (
            "tasks.next",
            "next-gone",
            json!({"items": [{"lease": {"lease_id": "l-gone"}}]}),
        ),
        (
            "tasks.next",
            "next-live",
            json!({"items": [{"lease": {"lease_id": "l-live"}}]}),
        ),
    ] {
        st.execute(
            "INSERT INTO idempotency_keys (operation, idempotency_key, request_sha256, result, created_at) VALUES (?, ?, 'h', ?, ?)",
            &[json!(op), json!(k), json!(res.to_string()), json!(now)],
        )
        .unwrap();
    }
    for (l, released) in [("l-gone", json!(now)), ("l-live", Value::Null)] {
        st.execute(
            "INSERT INTO leases (lease_id, work_item_id, worker_id, worker_kind, acquired_at, expires_at, released_at) VALUES (?, 'w', 'a', 'agent', ?, ?, ?)",
            &[json!(l), json!(now), json!(now), released],
        )
        .unwrap();
    }
    let r = crate::settled::prune_settled(st, &d.tks.ws).unwrap();
    assert_eq!(r, json!({"expired": 0, "settled": 2}));
    assert_eq!(
        (
            has("tasks.plan", "plan-none"),
            has("tasks.plan", "plan-some"),
            has("tasks.next", "next-gone"),
            has("tasks.next", "next-live")
        ),
        (0, 1, 0, 1)
    );
}
