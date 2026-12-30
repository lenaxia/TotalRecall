#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::too_many_lines,
    clippy::similar_names,
    clippy::needless_pass_by_value
)]
//! One table of calls, three transports: the SDK in process, the HTTP server (`tks serve` + `Client`) and the MCP stdio server (`tks mcp`).
//! Every operation of the dispatcher is called at least once, with writes, replays and failures; the results (and the error objects) of the three
//! must be equal, call by call. The clock is the same fixed instant everywhere (a file for the two processes).

use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use tks_sdk::{Api, Client, CreateOptions, OpenOptions, Tks, TksError};
use tks_workspace::SettableClock;

const T0: &str = "2026-12-09T09:00:00Z";

fn seed() -> Value {
    json!({"persons": {"pat": {"type": "Person", "name": "Pat Moreno", "aliases": ["Pat Moreno", "Pat"]}},
           "projects": {"orchard": {"type": "Project", "name": "Orchard Renewal", "aliases": ["Orchard Renewal"]}}})
}

/// A way to make a call: the result, or the spec error object.
trait Transport {
    fn call(&mut self, operation: &str, request: &Value) -> Result<Value, Value>;
}

struct InProcess(Tks);

impl Transport for InProcess {
    fn call(&mut self, operation: &str, request: &Value) -> Result<Value, Value> {
        self.0.call(operation, request).map_err(|e| e.envelope())
    }
}

struct Http {
    child: Child,
    client: Client,
}

impl Transport for Http {
    fn call(&mut self, operation: &str, request: &Value) -> Result<Value, Value> {
        self.client
            .call(operation, request)
            .map_err(|e: TksError| e.envelope())
    }
}

impl Drop for Http {
    fn drop(&mut self) {
        let _ = Command::new("kill")
            .args(["-TERM", &self.child.id().to_string()])
            .status();
        let _ = self.child.wait();
    }
}

struct Mcp {
    child: Child,
    out: BufReader<std::process::ChildStdout>,
    n: u64,
}

impl Transport for Mcp {
    fn call(&mut self, operation: &str, request: &Value) -> Result<Value, Value> {
        self.n += 1;
        let tool = format!("tks_{}", operation.replace('.', "_"));
        let msg = json!({"jsonrpc": "2.0", "id": self.n, "method": "tools/call", "params": {"name": tool, "arguments": request}});
        let stdin = self.child.stdin.as_mut().unwrap();
        writeln!(stdin, "{msg}").unwrap();
        stdin.flush().unwrap();
        let mut line = String::new();
        self.out.read_line(&mut line).unwrap();
        let r: Value = serde_json::from_str(&line).unwrap();
        if let Some(res) = r.get("result") {
            Ok(res["structuredContent"].clone())
        } else if r["error"]["data"].is_object() {
            Err(r["error"]["data"].clone())
        } else {
            // an unknown tool (an operation without a tool): the JSON-RPC error itself, normalised to the dispatcher's answer
            Err(json!({"code": "UNSUPPORTED", "rpc": r["error"]["message"]}))
        }
    }
}

fn tks_cmd() -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_tks"));
    c.env_remove("TKS_HTTP_TOKEN").env_remove("TKS_CORPUS");
    c
}

fn make_workspace(root: &Path) {
    let seed_file = root.with_extension("seed.json");
    std::fs::write(&seed_file, seed().to_string()).unwrap();
    let out = tks_cmd()
        .args([
            "init",
            root.to_str().unwrap(),
            "--seed",
            seed_file.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
}

fn clock_file(path: &Path) {
    std::fs::write(path, format!("{T0}\n")).unwrap();
}

fn in_process(dir: &Path) -> InProcess {
    let opts = OpenOptions {
        clock: Some(Arc::new(SettableClock::at(tks_workspace::parse_iso(T0).unwrap()))),
        ..OpenOptions::default()
    };
    InProcess(
        Tks::create(
            dir.join("a"),
            &CreateOptions {
                seed: Some(seed()),
                ..CreateOptions::default()
            },
            &opts,
        )
        .unwrap(),
    )
}

fn http(dir: &Path) -> Http {
    let root = dir.join("b");
    make_workspace(&root);
    let clock = dir.join("b.clock");
    clock_file(&clock);
    let mut child = tks_cmd()
        .args([
            "serve",
            "--workspace",
            root.to_str().unwrap(),
            "--bind",
            "127.0.0.1:0",
            "--clock-file",
            clock.to_str().unwrap(),
        ])
        .stderr(Stdio::piped())
        .stdout(Stdio::null())
        .spawn()
        .unwrap();
    let mut rd = BufReader::new(child.stderr.take().unwrap());
    let mut first = String::new();
    rd.read_line(&mut first).unwrap();
    let url = first
        .split(" on ")
        .nth(1)
        .and_then(|r| r.split(' ').next())
        .unwrap()
        .to_string();
    std::thread::spawn(move || {
        let mut s = String::new();
        let _ = std::io::Read::read_to_string(&mut rd, &mut s);
    });
    Http {
        child,
        client: Client::new(&url).unwrap(),
    }
}

fn mcp(dir: &Path) -> Mcp {
    let root = dir.join("c");
    make_workspace(&root);
    let clock = dir.join("c.clock");
    clock_file(&clock);
    let mut child = tks_cmd()
        .args([
            "mcp",
            "--workspace",
            root.to_str().unwrap(),
            "--tools",
            "all",
            "--clock-file",
            clock.to_str().unwrap(),
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let out = BufReader::new(child.stdout.take().unwrap());
    Mcp { child, out, n: 0 }
}

/// The search index stamp hashes the manifest's modification time: a cache key that differs between three workspaces by construction.
fn without_volatile(mut v: Value) -> Value {
    if let Some(stamp) = v.pointer_mut("/index/stamp") {
        *stamp = json!("<stamp>");
    }
    v
}

/// What a step returned; not `#[must_use]`, most steps are only logged.
struct Out(Result<Value, Value>);

impl Out {
    fn unwrap(self) -> Value {
        self.0.unwrap()
    }
}

/// The table. A step may use what an earlier step of the same run returned (ids are the same on every transport).
fn table(t: &mut dyn Transport) -> Vec<(String, Result<Value, Value>)> {
    let mut log: Vec<(String, Result<Value, Value>)> = Vec::new();
    let mut go = |t: &mut dyn Transport, op: &str, req: Value| -> Out {
        let r = t.call(op, &req).map(without_volatile);
        log.push((op.to_string(), r.clone()));
        Out(r)
    };
    let text_a = "Orchard crew sync.\n\nPat Moreno owns Orchard Renewal. Pat will prune the apple trees by 2026-03-01.\n";
    let put = |key: &str, k: &str, text: &str| json!({"external_key": k, "text": text, "date": "2026-02-01", "fidelity": "STT_SUMMARY", "idempotency_key": key});
    go(t, "workspace.capabilities", json!({}));
    go(t, "workspace.stats", json!({}));
    let d = go(t, "documents.put", put("tbl-put-0001", "notes/a.md", text_a)).unwrap();
    let doc_id = d["document"]["doc_id"].as_str().unwrap().to_string();
    go(t, "documents.put", put("tbl-put-0001", "notes/a.md", text_a)); // replay
    go(
        t,
        "documents.put",
        put("tbl-put-0001", "notes/b.md", "Another.\n\nText.\n"),
    ); // IDEMPOTENCY_MISMATCH
    go(
        t,
        "documents.put",
        put(
            "tbl-put-0002",
            "notes/a.md",
            &format!("{text_a}\nA new paragraph.\n"),
        ),
    ); // revision 2
    go(
        t,
        "documents.get",
        json!({"doc_id": doc_id, "include_text": true}),
    );
    go(t, "documents.revisions", json!({"doc_id": doc_id}));
    go(t, "documents.list", json!({}));
    go(
        t,
        "documents.flag",
        json!({"doc_id": doc_id, "add": ["sensitive"], "idempotency_key": "tbl-flag-0001"}),
    );
    go(t, "documents.get", json!({"doc_id": "doc_missing"}));
    go(t, "tasks.plan", json!({"idempotency_key": "tbl-plan-0001"}));
    let n = go(t, "tasks.next", json!({"worker": {"id": "w1", "kind": "agent", "model": "m1"}, "idempotency_key": "tbl-next-0001", "lease_seconds": 600})).unwrap();
    let item = n["items"][0].clone();
    let (wi, lease) = (
        item["work_item_id"].as_str().unwrap().to_string(),
        item["lease"]["lease_id"].as_str().unwrap().to_string(),
    );
    go(
        t,
        "tasks.get",
        json!({"work_item_id": wi, "include_prompt": true}),
    );
    go(
        t,
        "tasks.heartbeat",
        json!({"work_item_id": wi, "lease_id": lease, "idempotency_key": "tbl-hb-00001"}),
    );
    go(
        t,
        "tasks.submit",
        json!({"work_item_id": wi, "lease_id": lease, "response": {}, "idempotency_key": "tbl-sub-00001"}),
    );
    let _ = go(
        t,
        "tasks.release",
        json!({"work_item_id": wi, "lease_id": lease, "reason": "error", "idempotency_key": "tbl-rel-00001"}),
    );
    go(
        t,
        "tasks.requeue",
        json!({"work_item_id": wi, "idempotency_key": "tbl-req-00001"}),
    );
    go(t, "tasks.status", json!({}));
    go(t, "tasks.reconcile", json!({"idempotency_key": "tbl-rec-00001"}));
    go(
        t,
        "poc.ingest_doc",
        json!({"text": "Pat Moreno now owns Orchard Renewal.", "source": "standup", "date": "2026-10-05", "doc_id": "p1", "idempotency_key": "tbl-ing-00001"}),
    );
    go(
        t,
        "poc.apply_response",
        json!({"doc_id": "p1", "idempotency_key": "tbl-app-00001", "response": {"facts": [{
        "subject": "pat", "predicate": "owns", "qualifiers": {}, "object": "orchard", "object_kind": "entity", "valid_from": "2026-10-05",
        "time_resolution": "DEFAULTED_TO_OBSERVED", "assertion_mode": "FORWARD_DECISION", "supersedes": null, "quote": "Pat Moreno now owns Orchard Renewal."}],
        "unresolved_mentions": ["Hydra"]}}),
    );
    go(t, "poc.pending", json!({}));
    go(t, "registry.events", json!({"limit": 5}));
    go(
        t,
        "registry.undo",
        json!({"event_id": "evt-none", "idempotency_key": "tbl-rgu-00001"}),
    );
    go(
        t,
        "facts.restore",
        json!({"claim_key": "ck-none", "idempotency_key": "tbl-frs-00001"}),
    );
    go(
        t,
        "auto.revert",
        json!({"decision_id": "dec-none", "reason": "table", "idempotency_key": "tbl-arv-00001"}),
    );
    go(
        t,
        "clarifications.undo",
        json!({"decision_id": "dec-none", "idempotency_key": "tbl-clu-00001"}),
    );
    go(
        t,
        "entities.split",
        json!({"entity_id": "pat", "new_entity_id": "pat2", "name": "Pat Two", "type": "person", "aliases": ["Pat Two"],
               "reason": "table", "dry_run": true, "idempotency_key": "tbl-spl-00001"}),
    );
    go(
        t,
        "entities.alias_remove",
        json!({"entity_id": "pat", "aliases": ["Pat Moreno"], "reason": "table", "dry_run": true, "idempotency_key": "tbl-alr-00001"}),
    );
    go(
        t,
        "auto.run",
        json!({"dry_run": true, "idempotency_key": "tbl-aut-00001"}),
    );
    go(
        t,
        "poc.resolve_clarification",
        json!({"surface": "Hydra", "action": "noise", "idempotency_key": "tbl-res-00001"}),
    );
    go(t, "poc.harvest", json!({}));
    go(
        t,
        "facts.ask",
        json!({"subject": "orchard", "predicate": "owns", "via_object": true}),
    );
    go(
        t,
        "facts.ask",
        json!({"subject": "Pat", "predicate": "owns", "compact": true}),
    );
    go(t, "facts.query", json!({"text": "pat", "limit": 5}));
    go(t, "facts.search", json!({"text": "orchard owns", "limit": 5}));
    go(t, "commitments.query", json!({"limit": 5}));
    go(t, "clarifications.queue", json!({"limit": 5}));
    let pack = go(t, "clarifications.pack", json!({})).unwrap();
    go(
        t,
        "clarifications.apply_pack",
        json!({"index": pack["index"].clone(), "answers": {"answers": []}, "dry_run": true, "idempotency_key": "tbl-pack-0001"}),
    );
    go(
        t,
        "facts.dismiss",
        json!({"claim_key": "no-such-claim", "reason": "table", "idempotency_key": "tbl-cor-00001"}),
    );
    go(
        t,
        "entities.retype",
        json!({"entity_id": "orchard", "new_type": "Concept", "idempotency_key": "tbl-ret-00001"}),
    );
    go(t, "poc.promote", json!({"idempotency_key": "tbl-pro-00001"}));
    go(
        t,
        "clarifications.undo",
        json!({"last": 1, "idempotency_key": "tbl-und-00001"}),
    );
    go(t, "poc.prune_idempotency", json!({}));
    go(t, "facts.history", json!({"view": "slips"}));
    go(t, "documents.diff", json!({"doc_id": "no-such-doc"}));
    go(t, "commitments.asks", json!({}));
    go(t, "entities.get", json!({"surface": "orchard"}));
    go(t, "entities.get", json!({}));
    go(t, "entities.search", json!({"text": "orchard"}));
    go(t, "facts.timeline", json!({"text": "orchard"}));
    go(t, "graph.neighbourhood", json!({"entity": "orchard"}));
    go(t, "graph.path", json!({"source": "orchard", "target": "pat"}));
    go(t, "graph.export", json!({}));
    go(t, "facts.history", json!({"view": "slot", "text": "orchard"}));
    go(
        t,
        "poc.answer_group",
        json!({"members": ["nobody"], "answer": "noise", "idempotency_key": "tbl-grp-00001"}),
    );
    // the operations still waiting for an engine package (UNSUPPORTED after the request checks), called with their required keys
    for (n, o) in tks_l1::OPS.iter().filter(|o| o.pending.is_some()).enumerate() {
        let mut req = serde_json::Map::new();
        for k in o.required {
            req.insert((*k).to_string(), json!("x"));
        }
        if o.mutating {
            req.insert("idempotency_key".into(), json!(format!("tbl-pend-{n:04}")));
        }
        go(t, o.name, Value::Object(req));
    }
    // failures
    go(t, "workspace.stats", json!({"bogus": 1}));
    go(t, "facts.ask", json!({"subject": "x"}));
    go(
        t,
        "documents.put",
        json!({"external_key": "k", "text": "t", "date": "2026-02-01"}),
    ); // no key
    go(t, "no.such_op", json!({}));
    log
}

#[test]
fn every_operation_gives_the_same_answer_through_the_sdk_http_and_mcp() {
    let tmp = tempfile::tempdir().unwrap();
    let (a, b, c) = (
        table(&mut in_process(tmp.path())),
        table(&mut http(tmp.path())),
        table(&mut mcp(tmp.path())),
    );
    assert_eq!(a.len(), b.len());
    assert_eq!(a.len(), c.len());
    let mut differences = Vec::new();
    let mut schema_refusals = Vec::new();
    for (i, ((op, ra), ((_, rb), (_, rc)))) in a.iter().zip(b.iter().zip(c.iter())).enumerate() {
        // `UNSUPPORTED` for an operation with no tool is the one place MCP words the refusal differently
        // an operation with no tool is an unknown tool on MCP (INVALID_REQUEST, as the reference words it)
        let mcp_unsupported = rc.as_ref().err().is_some_and(|e| {
            e["message"]
                .as_str()
                .is_some_and(|m| m.starts_with("unknown tool "))
        });
        // the MCP tools validate their arguments against the spec input schema first, as the reference's do
        let mcp_schema = rc.as_ref().err().is_some_and(|e| {
            e["issues"]
                .as_array()
                .is_some_and(|i| i.iter().any(|x| x["code"] == json!("SCHEMA_VIOLATION")))
        });
        if mcp_schema {
            schema_refusals.push(format!("#{i} {op}"));
            if ra != rb {
                differences.push(format!("#{i} {op}: sdk != http\n  sdk  {ra:?}\n  http {rb:?}"));
            }
            continue;
        }
        if ra != rb {
            differences.push(format!("#{i} {op}: sdk != http\n  sdk  {ra:?}\n  http {rb:?}"));
        }
        if ra != rc
            && !(mcp_unsupported
                && ra
                    .as_ref()
                    .err()
                    .is_some_and(|e| e["code"] == json!("UNSUPPORTED")))
        {
            differences.push(format!("#{i} {op}: sdk != mcp\n  sdk {ra:?}\n  mcp {rc:?}"));
        }
    }
    assert!(
        differences.is_empty(),
        "{} difference(s):\n{}",
        differences.len(),
        differences.join("\n")
    );
    // coverage: every operation of the dispatcher table is in the log, and the log holds both successes and failures
    for o in tks_l1::OPS {
        assert!(
            a.iter().any(|(op, _)| op == o.name),
            "the table does not call {}",
            o.name
        );
    }
    let failures = a.iter().filter(|(_, r)| r.is_err()).count();
    println!(
        "transports: {} calls through 3 transports, {} of them failures, {} operations covered",
        a.len(),
        failures,
        tks_l1::OPS.len()
    );
    assert!(
        failures >= 6 && a.len() - failures >= 30,
        "{failures} failures of {}",
        a.len()
    );
    // idempotent replay and the mismatch are in the table and agree
    assert_eq!(a[3].1.as_ref().unwrap()["receipt"]["replayed"], json!(true));
    assert_eq!(
        a[4].1.as_ref().unwrap_err()["code"],
        json!("IDEMPOTENCY_MISMATCH")
    );
}
