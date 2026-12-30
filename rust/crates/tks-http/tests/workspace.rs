#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::too_many_lines,
    dead_code
)]
//! The server over a real workspace: concurrent clients leave the same knowledge base as the serial run; read-only and restart behaviour.

mod support;

use serde_json::{Value, json};
use std::io::Write;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;
use support::{connect, loopback_config, read_response, start};
use tks_http::Owner;
use tks_sdk::{CreateOptions, OpenOptions, Tks};
use tks_store::{OpenMode, SqliteStore};
use tks_workspace::SettableClock;

const THREADS: usize = 8;
/// 200 requests per client; a debug build (about 25 ms per read call) runs 50 so that `cargo test` stays quick. `cargo test --release` and
/// `conformance/runner/rust/http_robust_m.py` run the full 8 x 200.
const PER_THREAD: usize = if cfg!(debug_assertions) { 50 } else { 200 };

fn seed() -> Value {
    let mut persons = serde_json::Map::new();
    let mut projects = serde_json::Map::new();
    for t in 0..THREADS {
        persons.insert(
            format!("pat{t}"),
            json!({"type": "Person", "name": format!("Pat{t}"), "aliases": [format!("Pat{t}")]}),
        );
        projects.insert(
            format!("proj{t}"),
            json!({"type": "Project", "name": format!("Proj{t}"), "aliases": [format!("Proj{t}")]}),
        );
    }
    json!({"persons": persons, "projects": projects})
}

fn options() -> OpenOptions {
    OpenOptions {
        clock: Some(Arc::new(SettableClock::at(1_796_000_000))),
        ..OpenOptions::default()
    }
}

/// Request `i` of thread `t`: (operation, body).
fn request(t: usize, i: usize) -> (&'static str, Value) {
    let doc = |i: usize| format!("d-{t}-{i}");
    match i % 10 {
        0 => (
            "poc.ingest_doc",
            json!({"text": format!("Standup {t}-{i}. Pat{t} owns Proj{t}. Item {i} is noted."), "source": format!("s-{t}-{i}"), "date": "2026-12-01",
                   "doc_id": doc(i), "idempotency_key": format!("ingest-key-{t}-{i}")}),
        ),
        1 => (
            "poc.apply_response",
            json!({"doc_id": doc(i - 1), "idempotency_key": format!("apply-key-{t}-{i}"), "response": {"facts": [{
                "subject": format!("pat{t}"), "predicate": "owns", "qualifiers": {}, "object": format!("proj{t}"), "object_kind": "entity",
                "valid_from": "2026-12-01", "time_resolution": "DEFAULTED_TO_OBSERVED", "assertion_mode": "OBSERVATION", "supersedes": null,
                "quote": format!("Pat{t} owns Proj{t}.")}], "unresolved_mentions": []}}),
        ),
        2 | 5 | 8 => (
            "facts.ask",
            json!({"subject": format!("pat{t}"), "predicate": "owns"}),
        ),
        3 | 6 | 9 => ("facts.query", json!({"text": format!("pat{t}")})),
        4 => ("documents.list", json!({"limit": 5})),
        _ => ("workspace.stats", json!({})),
    }
}

fn post(c: &mut support::Conn, op: &str, body: &Value) -> support::Resp {
    let body = body.to_string();
    let req = format!(
        "POST /v1/{op} HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    );
    c.write_all(req.as_bytes()).unwrap();
    read_response(c).expect("a response")
}

fn run(root: &Path, clients: usize) {
    Tks::create(
        root,
        &CreateOptions {
            seed: Some(seed()),
            ..CreateOptions::default()
        },
        &options(),
    )
    .unwrap();
    let opts = options();
    let r = root.to_path_buf();
    let owner = Arc::new(Owner::spawn(move || Tks::open(&r, &opts), Some(Duration::from_secs(60))).unwrap());
    let server = start(loopback_config(), owner.clone());
    let addr = server.addr;
    let per_client = THREADS / clients;
    let handles: Vec<_> = (0..clients)
        .map(|c| {
            std::thread::spawn(move || {
                let mut conn = connect(addr);
                let mut statuses = Vec::new();
                for t in (c * per_client)..((c + 1) * per_client) {
                    for i in 0..PER_THREAD {
                        let (op, body) = request(t, i);
                        let r = post(&mut conn, op, &body);
                        assert_eq!(
                            r.status,
                            200,
                            "{op} {t}-{i}: {}",
                            String::from_utf8_lossy(&r.body)
                        );
                        statuses.push((op, t, i));
                    }
                }
                statuses.len()
            })
        })
        .collect();
    let total: usize = handles.into_iter().map(|h| h.join().unwrap()).sum();
    assert_eq!(total, THREADS * PER_THREAD);
    assert_eq!(server.stop(), 0);
    owner.close();
}

fn dump(root: &Path) -> String {
    let s = SqliteStore::open(root.join("out").join("tks.db"), OpenMode::ReadOnly, "").unwrap();
    tks_store::statedump::dump_text(&s).unwrap()
}

#[test]
fn eight_clients_leave_the_state_of_the_serial_run() {
    let tmp = tempfile::tempdir().unwrap();
    let (serial, parallel) = (tmp.path().join("serial"), tmp.path().join("parallel"));
    run(&serial, 1);
    run(&parallel, THREADS);
    let (a, b) = (dump(&serial), dump(&parallel));
    assert!(a.len() > 1000, "the dump has content: {} bytes", a.len());
    assert_eq!(a, b, "state dump of 8 concurrent clients == the serial run");
    // and it holds what was asked: every document, one fact per project
    let kb = SqliteStore::open(parallel.join("out").join("tks.db"), OpenMode::ReadOnly, "").unwrap();
    let docs = tks_store::Store::query(&kb, "SELECT COUNT(*) AS n FROM facts", &[]).unwrap();
    assert_eq!(
        tks_store::row_i64(&docs[0], "n"),
        Some(i64::try_from(THREADS * PER_THREAD / 10).unwrap()),
        "one fact per applied document"
    );
    let manifest: Value = serde_json::from_str(
        &std::fs::read_to_string(parallel.join("corpus").join("manifest.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(
        manifest.as_object().unwrap().len(),
        THREADS * PER_THREAD / 10,
        "every ingested document"
    );
}

#[test]
fn a_read_only_server_refuses_writes_and_reads_what_was_written() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("ws");
    run_small(&root);
    let opts = OpenOptions {
        read_only: true,
        ..options()
    };
    let r = root.clone();
    let owner = Arc::new(Owner::spawn(move || Tks::open(&r, &opts), None).unwrap());
    let s = start(loopback_config(), owner);
    let mut c = connect(s.addr);
    let (op, body) = request(0, 0);
    let w = post(&mut c, op, &body);
    assert_eq!((w.status, w.json()["code"].clone()), (403, json!("READ_ONLY")));
    let r = post(
        &mut c,
        "facts.ask",
        &json!({"subject": "pat0", "predicate": "owns"}),
    );
    assert_eq!(r.status, 200);
    assert_eq!(
        r.json()["status"],
        json!("SET"),
        "the fact written before is served"
    );
}

fn run_small(root: &Path) {
    Tks::create(
        root,
        &CreateOptions {
            seed: Some(seed()),
            ..CreateOptions::default()
        },
        &options(),
    )
    .unwrap();
    let tks = Tks::open(root, &options()).unwrap();
    for i in 0..2 {
        let (op, body) = request(0, i);
        tks_sdk::Api::call(&tks, op, &body).unwrap();
    }
}

#[test]
fn a_restart_keeps_the_state_and_replays_keys() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("ws");
    run_small(&root);
    let open = |root: &Path| {
        let (r, o) = (root.to_path_buf(), options());
        Arc::new(Owner::spawn(move || Tks::open(&r, &o), None).unwrap())
    };
    let s = start(loopback_config(), open(&root));
    let mut c = connect(s.addr);
    let (op, body) = request(0, 0);
    let again = post(&mut c, op, &body);
    assert_eq!(again.status, 200);
    assert_eq!(
        again.json()["receipt"]["replayed"],
        json!(true),
        "the key survives the restart of the process state"
    );
    let other = post(
        &mut c,
        op,
        &json!({"text": "different", "source": "x", "date": "2026-12-01", "doc_id": "d-0-0", "idempotency_key": "ingest-key-0-0"}),
    );
    assert_eq!(
        (other.status, other.json()["code"].clone()),
        (409, json!("IDEMPOTENCY_MISMATCH"))
    );
    assert_eq!(
        other.json()["details"]["idempotency_key"],
        json!("ingest-key-0-0")
    );
}
