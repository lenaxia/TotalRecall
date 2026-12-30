#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::too_many_lines
)]
//! The SDK against the dispatcher table and the spec, and typed calls against a real workspace.

use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::path::Path;
use std::sync::Arc;
use tks_sdk::ops::{self, *};
use tks_sdk::{Api, ApiExt, CreateOptions, OpenOptions, Tks};
use tks_workspace::SettableClock;

fn spec(path: &str) -> Value {
    let p = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../spec")
        .join(path);
    serde_json::from_str(&std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("{}: {e}", p.display())))
        .unwrap()
}

/// The key names of a request (a Rust keyword field keeps its `r#` prefix in the constants: `r#match` is the key `match`).
fn set(v: &[&str]) -> BTreeSet<String> {
    v.iter().map(|s| s.trim_start_matches("r#").to_string()).collect()
}

#[test]
fn every_operation_of_the_dispatcher_has_a_typed_request_with_the_same_keys() {
    let cat = ops::catalogue();
    for o in tks_l1::OPS {
        let Some(e) = cat.iter().find(|e| e.operation == o.name) else {
            panic!(
                "the dispatcher serves {} but the SDK has no typed request for it: add it to tks-sdk/src/ops.rs",
                o.name
            )
        };
        assert_eq!(set(e.required), set(o.required), "{}: required keys", o.name);
        assert_eq!(set(e.optional), set(o.optional), "{}: optional keys", o.name);
        assert_eq!(e.writes, o.mutating, "{}: writes", o.name);
    }
    for e in &cat {
        assert!(
            tks_l1::OPS.iter().any(|o| o.name == e.operation),
            "{} is typed but not served",
            e.operation
        );
    }
    assert_eq!(cat.len(), tks_l1::OPS.len());
}

#[test]
fn typed_requests_are_inside_the_spec_request_schemas() {
    let tools = spec("mcp-tools.json");
    let tools = tools["tools"].as_array().unwrap();
    let mut compared = Vec::new();
    let mut poc_shaped = Vec::new();
    for e in ops::catalogue() {
        let Some(t) = tools.iter().find(|t| t["operation"] == json!(e.operation)) else {
            continue; // an extension operation (`poc.*`): no spec tool
        };
        let def = tks_l1::OPS.iter().find(|o| o.name == e.operation).unwrap();
        if def.shape == tks_l1::Shape::Poc {
            poc_shaped.push(e.operation);
            continue;
        }
        let schema = &t["inputSchema"];
        let props: BTreeSet<String> = schema["properties"]
            .as_object()
            .unwrap()
            .keys()
            .cloned()
            .collect();
        let required: BTreeSet<String> = schema["required"]
            .as_array()
            .map(|a| a.iter().map(|v| v.as_str().unwrap().to_string()).collect())
            .unwrap_or_default();
        // the dispatcher also takes a few proof-of-concept keys that are not in the spec request (docs/SPEC_GAPS.md)
        let poc_keys: &[&str] = match e.operation {
            "documents.put" => &["doc_id", "revision"],
            "documents.list" => &["offset"],
            "commitments.asks" => &[
                "include_own",
                "cursor",
                "max_bytes",
                "include_involved",
                "include_lapsed",
                "include_waiting",
            ],
            _ => &[],
        };
        for k in set(e.required).iter().chain(set(e.optional).iter()) {
            assert!(
                props.contains(k) || poc_keys.contains(&k.as_str()),
                "{}: `{k}` is not a property of the spec request",
                e.operation
            );
        }
        for k in set(e.required) {
            assert!(
                required.contains(&k),
                "{}: the SDK requires `{k}` but the spec does not",
                e.operation
            );
        }
        if e.writes {
            assert!(
                props.contains("idempotency_key"),
                "{} writes: the spec request must carry an idempotency key",
                e.operation
            );
        }
        compared.push(e.operation);
    }
    assert!(compared.len() >= 12, "compared: {compared:?}");
    assert!(
        poc_shaped.contains(&"facts.ask"),
        "facts.ask is facade shaped: {poc_shaped:?}"
    );
}

#[test]
fn typed_results_name_properties_of_the_spec_results_where_the_shapes_agree() {
    // (type fields, spec result schema, properties the server returns that the spec schema lacks (documented deviations))
    let cases: [(&[&str], &str, &[&str]); 5] = [
        (Receipt::FIELDS, "Receipt", &[]),
        (Lease::FIELDS, "Lease", &[]),
        (TasksPlanResult::FIELDS, "TasksPlanResult", &[]),
        (TasksHeartbeatResult::FIELDS, "TasksHeartbeatResult", &[]),
        (TasksReleaseResult::FIELDS, "TasksReleaseResult", &[]),
    ];
    for (fields, name, deviations) in cases {
        let schema = spec(&format!("schemas/{name}.json"));
        let props: BTreeSet<&str> = schema["properties"]
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        for f in fields {
            assert!(
                props.contains(f) || deviations.contains(f),
                "{name}: `{f}` is not in the spec schema"
            );
        }
    }
    // the submit verdict and the work item are checked against their spec schemas too (the served items carry a few more keys, listed)
    let schema = spec("schemas/SubmitResult.json");
    let props: BTreeSet<&str> = schema["properties"]
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    for f in TasksSubmitResult::FIELDS {
        assert!(props.contains(f), "SubmitResult: `{f}`");
    }
    let schema = spec("schemas/WorkItem.json");
    let props: BTreeSet<&str> = schema["properties"]
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    for f in WorkItem::FIELDS {
        assert!(props.contains(f), "WorkItem: `{f}`");
    }
    // every spec example of these shapes parses into the typed result without losing a property
    for (name, parse) in [
        (
            "Receipt",
            (|v: Value| serde_json::to_value(serde_json::from_value::<Receipt>(v).unwrap()).unwrap())
                as fn(Value) -> Value,
        ),
        ("Lease", |v| {
            serde_json::to_value(serde_json::from_value::<Lease>(v).unwrap()).unwrap()
        }),
        ("TasksPlanResult", |v| {
            serde_json::to_value(serde_json::from_value::<TasksPlanResult>(v).unwrap()).unwrap()
        }),
        ("TasksHeartbeatResult", |v| {
            serde_json::to_value(serde_json::from_value::<TasksHeartbeatResult>(v).unwrap()).unwrap()
        }),
        ("TasksReleaseResult", |v| {
            serde_json::to_value(serde_json::from_value::<TasksReleaseResult>(v).unwrap()).unwrap()
        }),
        ("SubmitResult", |v| {
            serde_json::to_value(serde_json::from_value::<TasksSubmitResult>(v).unwrap()).unwrap()
        }),
        ("WorkItem", |v| {
            serde_json::to_value(serde_json::from_value::<WorkItem>(v).unwrap()).unwrap()
        }),
    ] {
        let ex = spec(&format!("examples/valid/{name}.json"));
        let back = parse(ex.clone());
        assert_eq!(back, ex, "{name}: the example survives the typed round trip");
    }
}

fn workspace(dir: &Path) -> Tks {
    let seed = json!({"persons": {"pat": {"type": "Person", "name": "Pat Moreno", "aliases": ["Pat Moreno", "Pat"]}},
                       "projects": {"orchard": {"type": "Project", "name": "Orchard Renewal", "aliases": ["Orchard Renewal"]}}});
    let opts = OpenOptions {
        clock: Some(Arc::new(SettableClock::at(1_796_000_000))),
        ..OpenOptions::default()
    };
    Tks::create(
        dir.join("ws"),
        &CreateOptions {
            seed: Some(seed),
            ..CreateOptions::default()
        },
        &opts,
    )
    .unwrap()
}

#[test]
fn typed_calls_against_a_real_workspace() {
    let tmp = tempfile::tempdir().unwrap();
    let tks = workspace(tmp.path());
    let cap = tks.run(&WorkspaceCapabilitiesRequest::default()).unwrap();
    assert_eq!(cap.spec_version, "1.0.0-draft.1");
    assert!(
        cap.operations.iter().any(|o| o == "tasks.next") && cap.poc_shaped.iter().any(|o| o == "facts.ask")
    );
    assert!(cap.extra.is_empty() || cap.extra.keys().all(|k| !k.is_empty()));
    let put = tks
        .run(&DocumentsPutRequest {
            external_key: "notes/a.md".into(),
            text: "Orchard crew sync.\n\nPat Moreno owns Orchard Renewal.\n".into(),
            date: "2026-02-01".into(),
            idempotency_key: Some("typed-put-0001".into()),
            ..Default::default()
        })
        .unwrap();
    assert!(
        put.created && put.document.revision == 1 && put.document.state == "active",
        "{put:?}"
    );
    assert_eq!(put.receipt.as_ref().map(|r| r.replayed), Some(false));
    let again = tks
        .run(&DocumentsPutRequest {
            external_key: "notes/a.md".into(),
            text: "Orchard crew sync.\n\nPat Moreno owns Orchard Renewal.\n".into(),
            date: "2026-02-01".into(),
            idempotency_key: Some("typed-put-0001".into()),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(again.receipt.map(|r| r.replayed), Some(true));
    let listed = tks
        .run(&DocumentsListRequest {
            limit: Some(5),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(
        (listed.total, listed.items.len(), listed.truncated),
        (1, 1, false)
    );
    let plan = tks
        .run(&TasksPlanRequest {
            idempotency_key: Some("typed-plan-0001".into()),
            ..Default::default()
        })
        .unwrap();
    assert!(plan.created >= 1 && !plan.work_item_ids.is_empty());
    let next = tks
        .run(&TasksNextRequest {
            worker: json!({"id": "w1", "kind": "agent"}),
            idempotency_key: Some("typed-next-0001".into()),
            ..Default::default()
        })
        .unwrap();
    let item = &next.items[0];
    assert_eq!(item.kind, "categorize_document");
    let lease = item.lease.as_ref().unwrap();
    assert_eq!(lease.worker_id, "w1");
    assert!(item.prompt.as_ref().unwrap().chars > 0);
    let hb = tks
        .run(&TasksHeartbeatRequest {
            work_item_id: item.work_item_id.clone(),
            lease_id: lease.lease_id.clone(),
            idempotency_key: Some("typed-hb-00001".into()),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(hb.lease.lease_id, lease.lease_id);
    let verdict = tks
        .run(&TasksSubmitRequest {
            work_item_id: item.work_item_id.clone(),
            lease_id: lease.lease_id.clone(),
            response: json!({}),
            idempotency_key: Some("typed-submit-001".into()),
            ..Default::default()
        })
        .unwrap();
    assert!(
        !verdict.accepted && verdict.attempts_used == 1 && !verdict.issues.is_empty(),
        "{verdict:?}"
    );
    let ask = tks
        .run(&FactsAskRequest {
            subject: "pat".into(),
            predicate: "owns".into(),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(ask.status, "NO_EVIDENCE");
    let stats = tks.run(&WorkspaceStatsRequest::default()).unwrap();
    assert_eq!(stats.entities, 2);
    let search = tks
        .run(&FactsSearchRequest {
            text: "orchard".into(),
            r#match: Some("auto".into()),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(search.r#match, "auto");
    let cq = tks
        .run(&CommitmentsQueryRequest {
            limit: Some(5),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(cq.total, 0);
    // errors come back typed
    let e = tks
        .run(&DocumentsPutRequest {
            external_key: "k".into(),
            text: "t".into(),
            date: "2026-02-01".into(),
            ..Default::default()
        })
        .unwrap_err();
    assert_eq!(e.code, "INVALID_REQUEST");
    assert_eq!(e.status(), 400);
    assert!(!e.retryable);
    let e = tks.call("no.such_op", &json!({})).unwrap_err();
    assert_eq!((e.code.as_str(), e.status()), ("UNSUPPORTED", 501));
    // an optional property left None is not sent
    let body = serde_json::to_value(DocumentsListRequest::default()).unwrap();
    assert_eq!(body, json!({}));
    let body = serde_json::to_value(TasksPlanRequest {
        idempotency_key: Some("k-0000001".into()),
        ..Default::default()
    })
    .unwrap();
    assert_eq!(body, json!({"idempotency_key": "k-0000001"}));
}

#[test]
fn the_error_type_is_the_spec_error() {
    let e = tks_sdk::TksError::new(tks_core::ErrorCode::LeaseExpired, "gone");
    let env = e.envelope();
    assert_eq!(env["code"], json!("LEASE_EXPIRED"));
    assert_eq!(env.as_object().unwrap().len(), 7);
    assert_eq!(tks_sdk::TksError::from_envelope(&env, Some(409)).status(), 409);
    let t = tks_sdk::TksError::transport("down");
    assert!(t.retryable && t.error_code().is_none() && t.status() == 500);
    assert_eq!(t.to_string(), "TRANSPORT: down");
}

#[test]
fn two_handles_on_one_workspace_serialise_through_the_file() {
    let tmp = tempfile::tempdir().unwrap();
    let a = workspace(tmp.path());
    let b = Tks::open(tmp.path().join("ws"), &OpenOptions::default()).unwrap();
    let put = |t: &Tks, k: &str| {
        t.run(&DocumentsPutRequest {
            external_key: k.into(),
            text: format!("Doc {k}.\n\nBody.\n"),
            date: "2026-02-01".into(),
            idempotency_key: Some(format!("two-handles-{k}")),
            ..Default::default()
        })
    };
    put(&a, "one").unwrap();
    put(&b, "two").unwrap();
    assert_eq!(b.run(&DocumentsListRequest::default()).unwrap().total, 2);
    assert_eq!(a.run(&DocumentsListRequest::default()).unwrap().total, 2);
}

#[test]
fn a_read_only_handle_refuses_writes() {
    let tmp = tempfile::tempdir().unwrap();
    drop(workspace(tmp.path()));
    let ro = Tks::open(
        tmp.path().join("ws"),
        &OpenOptions {
            read_only: true,
            ..OpenOptions::default()
        },
    )
    .unwrap();
    let e = ro
        .run(&TasksPlanRequest {
            idempotency_key: Some("ro-plan-00001".into()),
            ..Default::default()
        })
        .unwrap_err();
    assert_eq!(e.code, "READ_ONLY");
    assert_eq!(ro.run(&WorkspaceStatsRequest::default()).unwrap().entities, 2);
}
