//! Class-level regression tests for D25 and D26 (WP11), through every transport of Level 1: the dispatcher's own line server
//! (`tks l1 serve`), the MCP stdio server (`tks mcp --tools all`), the HTTP server (`tks serve`) through the SDK's HTTP `Client`, and
//! the SDK in process (`tks_sdk::Tks`).
//!
//! * `class_every_refusal_names_its_key_the_same_way` (D26): `limit` 0, negative, above the operation's maximum, a fraction, a
//!   boolean and a string on every operation that takes `limit`; null for a required key; an unknown key in every operation family;
//!   a bad `offset`, date and `actor`; each must be refused by all four with the same code and the same `details.path`. Near misses
//!   that must be accepted everywhere: `limit` 1 and the maximum, null for an optional key (`revision`, `limit`, `offset`, `cursor`,
//!   `actor.on_behalf_of`), `actor` as a plain id.
//! * `class_sdk_actor_reaches_the_submission` (D25): every write operation called through the SDK (in process and over HTTP) with an
//!   `actor` (as a string, `{id}`, `{id, kind}`, `{id, kind, on_behalf_of}`): the receipt names it, a retry with another actor
//!   replays and still names the first one (the actor is recorded, not hashed), the registry events the call wrote name its id, and a
//!   typed SDK request carries an `ActorRef` object that `tasks.submit` accepts. Near miss: a write without an actor has no receipt
//!   actor and the registry events keep the workspace default.
//!
//! Invented names and dates (2029-2031).
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::too_many_lines,
    clippy::needless_pass_by_value,
    clippy::many_single_char_names
)]

use serde_json::{Map, Value, json};
use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Child, ChildStdout, Command, Stdio};
use std::sync::Arc;
use tks_sdk::{Api, ApiExt, Client, CreateOptions, OpenOptions, Tks, TksError};
use tks_workspace::SettableClock;

const T0: &str = "2030-04-08T09:00:00Z";

fn seed() -> Value {
    json!({"persons": {"ines": {"type": "Person", "name": "Ines Varga", "aliases": ["Ines Varga", "Ines", "I. Varga"]},
                       "tobin": {"type": "Person", "name": "Tobin Arkwright", "aliases": ["Tobin Arkwright", "Tobin A"]}},
           "projects": {"quarry": {"type": "Project", "name": "Quarry Lights", "aliases": ["Quarry Lights"]}}})
}

const DOC: &str = "Quarry Lights weekly.\n\nInes Varga owns Quarry Lights. Ines will order the lamp housings by 2030-05-02.\n\
                   Tobin Arkwright asked Ines to send the vendor list by 2030-04-20.\n";

/// One way to make a call: the result, or the spec error object.
trait Transport {
    fn name(&self) -> &'static str;
    fn call(&mut self, operation: &str, request: &Value) -> Result<Value, Value>;
}

struct Sdk(Tks);

impl Transport for Sdk {
    fn name(&self) -> &'static str {
        "sdk"
    }
    fn call(&mut self, operation: &str, request: &Value) -> Result<Value, Value> {
        self.0.call(operation, request).map_err(|e| e.envelope())
    }
}

struct Http {
    child: Child,
    client: Client,
}

impl Transport for Http {
    fn name(&self) -> &'static str {
        "http"
    }
    fn call(&mut self, operation: &str, request: &Value) -> Result<Value, Value> {
        self.client.call(operation, request).map_err(|e: TksError| {
            let mut env = e.envelope();
            // the status HTTP sent is the code's envelope status (an issue-only code is never a 200)
            env["http_status_ok"] = json!(e.http_status == Some(e.status()));
            env
        })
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

/// A line server: `tks mcp` (JSON-RPC `tools/call`) or `tks l1 serve` (`{op, args}`).
struct Lines {
    which: &'static str,
    child: Child,
    out: BufReader<ChildStdout>,
    n: u64,
}

impl Transport for Lines {
    fn name(&self) -> &'static str {
        self.which
    }
    fn call(&mut self, operation: &str, request: &Value) -> Result<Value, Value> {
        self.n += 1;
        let msg = if self.which == "mcp" {
            let tool = format!("tks_{}", operation.replace('.', "_"));
            json!({"jsonrpc": "2.0", "id": self.n, "method": "tools/call", "params": {"name": tool, "arguments": request}})
        } else {
            json!({"op": operation, "args": request})
        };
        let stdin = self.child.stdin.as_mut().unwrap();
        writeln!(stdin, "{msg}").unwrap();
        stdin.flush().unwrap();
        let mut line = String::new();
        self.out.read_line(&mut line).unwrap();
        let r: Value = serde_json::from_str(&line).unwrap_or_else(|e| panic!("{}: {e}: {line}", self.which));
        if self.which == "l1" {
            return match r.get("ok") {
                Some(v) => Ok(v.clone()),
                None => Err(r["error"].clone()),
            };
        }
        if let Some(res) = r.get("result") {
            Ok(res["structuredContent"].clone())
        } else if r["error"]["data"].is_object() {
            Err(r["error"]["data"].clone())
        } else {
            Err(json!({"code": "UNSUPPORTED", "rpc": r["error"]["message"]}))
        }
    }
}

impl Drop for Lines {
    fn drop(&mut self) {
        drop(self.child.stdin.take());
        let _ = self.child.wait();
    }
}

fn tks_cmd() -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_tks"));
    c.env_remove("TKS_HTTP_TOKEN")
        .env_remove("TKS_CORPUS")
        .env_remove("TKS_WORKSPACE")
        .env_remove("TKS_ACTOR")
        .env_remove("TKS_FIXED_NOW");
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
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
}

fn clock_file(path: &Path) -> String {
    std::fs::write(path, format!("{T0}\n")).unwrap();
    path.to_str().unwrap().to_string()
}

fn sdk(dir: &Path, name: &str) -> Sdk {
    let opts = OpenOptions {
        clock: Some(Arc::new(SettableClock::at(tks_workspace::parse_iso(T0).unwrap()))),
        ..OpenOptions::default()
    };
    let create = CreateOptions {
        seed: Some(seed()),
        ..CreateOptions::default()
    };
    Sdk(Tks::create(dir.join(name), &create, &opts).unwrap())
}

fn http(dir: &Path, name: &str) -> Http {
    let root = dir.join(name);
    make_workspace(&root);
    let clock = clock_file(&dir.join(format!("{name}.clock")));
    let mut child = tks_cmd()
        .args([
            "serve",
            "--workspace",
            root.to_str().unwrap(),
            "--bind",
            "127.0.0.1:0",
            "--clock-file",
            &clock,
        ])
        .stdin(Stdio::null())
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
        .unwrap_or_else(|| panic!("serve said {first:?}"))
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

fn mcp(dir: &Path, name: &str) -> Lines {
    let root = dir.join(name);
    make_workspace(&root);
    let clock = clock_file(&dir.join(format!("{name}.clock")));
    let mut child = tks_cmd()
        .args([
            "mcp",
            "--workspace",
            root.to_str().unwrap(),
            "--tools",
            "all",
            "--clock-file",
            &clock,
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let out = BufReader::new(child.stdout.take().unwrap());
    Lines {
        which: "mcp",
        child,
        out,
        n: 0,
    }
}

fn l1(dir: &Path, name: &str) -> Lines {
    let root = dir.join(name);
    let seed_file = dir.join(format!("{name}.seed.json"));
    std::fs::write(&seed_file, seed().to_string()).unwrap();
    let mut child = tks_cmd()
        .args([
            "l1",
            "serve",
            "--root",
            root.to_str().unwrap(),
            "--create",
            "--seed",
            seed_file.to_str().unwrap(),
            "--now",
            T0,
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let out = BufReader::new(child.stdout.take().unwrap());
    Lines {
        which: "l1",
        child,
        out,
        n: 0,
    }
}

/// The same small workspace content everywhere: one document, put and planned.
fn fill(t: &mut dyn Transport) -> String {
    let put = t
        .call(
            "documents.put",
            &json!({"external_key": "notes/quarry-2030-04-07.md", "text": DOC, "date": "2030-04-07", "fidelity": "STT_SUMMARY",
                   "idempotency_key": "rr-fill-put-01"}),
        )
        .unwrap_or_else(|e| panic!("{}: {e}", t.name()));
    put["document"]["doc_id"].as_str().unwrap().to_string()
}

/// (operation, its smallest accepted request, the largest `limit` it takes)
fn limit_ops() -> Vec<(&'static str, Value, i64)> {
    vec![
        ("documents.list", json!({}), 200),
        ("facts.query", json!({"text": "Quarry Lights"}), 200),
        ("facts.search", json!({"text": "lamp housings"}), 200),
        ("commitments.query", json!({}), 200),
        ("commitments.asks", json!({"person": "ines"}), 200),
        ("entities.search", json!({"text": "Ines"}), 50),
        ("facts.history", json!({"view": "slips"}), 500),
        ("clarifications.queue", json!({}), 200),
        ("clarifications.pack", json!({}), 200),
        ("registry.events", json!({}), 200),
    ]
}

fn with(base: &Value, k: &str, v: Value) -> Value {
    let mut m = base.as_object().cloned().unwrap_or_default();
    m.insert(k.into(), v);
    Value::Object(m)
}

/// `(label, operation, request, Some(path) = refused INVALID_REQUEST naming that key, None = accepted)`
fn cases(doc: &str) -> Vec<(String, &'static str, Value, Option<&'static str>)> {
    let mut out: Vec<(String, &'static str, Value, Option<&'static str>)> = Vec::new();
    let mut n = 0;
    let mut key = || {
        n += 1;
        json!(format!("rr-case-{n:04}"))
    };
    for (op, base, max) in limit_ops() {
        for (what, v) in [
            ("zero", json!(0)),
            ("negative", json!(-3)),
            ("above the maximum", json!(max + 1)),
            ("far above", json!(100_000)),
            ("fraction", json!(2.5)),
            ("boolean", json!(true)),
            ("string", json!("10")),
        ] {
            out.push((
                format!("{op} limit {what}"),
                op,
                with(&base, "limit", v),
                Some("limit"),
            ));
        }
        for (what, v) in [
            ("one", json!(1)),
            ("the maximum", json!(max)),
            ("null", Value::Null),
        ] {
            out.push((
                format!("{op} limit {what} (near miss)"),
                op,
                with(&base, "limit", v),
                None,
            ));
        }
        out.push((
            format!("{op} unknown key"),
            op,
            with(&base, "colour", json!("teal")),
            Some("colour"),
        ));
    }
    // null where a key is required
    out.push((
        "documents.get doc_id null".into(),
        "documents.get",
        json!({"doc_id": null}),
        Some("doc_id"),
    ));
    out.push((
        "facts.search text null".into(),
        "facts.search",
        json!({"text": null}),
        Some("text"),
    ));
    out.push((
        "documents.put date null".into(),
        "documents.put",
        json!({"external_key": "notes/x.md", "text": "Ines.", "date": null, "fidelity": "STT_SUMMARY", "idempotency_key": key()}),
        Some("date"),
    ));
    out.push((
        "tasks.requeue work_item_id null".into(),
        "tasks.requeue",
        json!({"work_item_id": null, "idempotency_key": key()}),
        Some("work_item_id"),
    ));
    out.push((
        "entities.retype entity_id null".into(),
        "entities.retype",
        json!({"entity_id": null, "new_type": "Project", "idempotency_key": key()}),
        Some("entity_id"),
    ));
    // null where a key is optional: absent (near misses)
    out.push((
        "documents.get revision null".into(),
        "documents.get",
        json!({"doc_id": doc, "revision": null}),
        None,
    ));
    out.push((
        "registry.events offset null".into(),
        "registry.events",
        json!({"limit": null, "offset": null}),
        None,
    ));
    out.push((
        "documents.list cursor null".into(),
        "documents.list",
        json!({"cursor": null, "offset": null}),
        None,
    ));
    // unknown keys in the other families
    out.push((
        "documents.get unknown".into(),
        "documents.get",
        json!({"doc_id": doc, "shade": 1}),
        Some("shade"),
    ));
    out.push((
        "tasks.plan unknown".into(),
        "tasks.plan",
        json!({"idempotency_key": key(), "shade": 1}),
        Some("shade"),
    ));
    out.push((
        "tasks.status unknown".into(),
        "tasks.status",
        json!({"shade": 1}),
        Some("shade"),
    ));
    out.push((
        "poc.harvest unknown".into(),
        "poc.harvest",
        json!({"shade": 1}),
        Some("shade"),
    ));
    out.push((
        "facts.timeline unknown".into(),
        "facts.timeline",
        json!({"text": "Ines", "shade": 1}),
        Some("shade"),
    ));
    out.push((
        "facts.dismiss unknown".into(),
        "facts.dismiss",
        json!({"claim_key": "ck", "reason": "r", "shade": 1, "idempotency_key": key()}),
        Some("shade"),
    ));
    // other keys the handlers check
    out.push((
        "registry.events offset negative".into(),
        "registry.events",
        json!({"offset": -1}),
        Some("offset"),
    ));
    out.push((
        "registry.events offset boolean".into(),
        "registry.events",
        json!({"offset": true}),
        Some("offset"),
    ));
    out.push((
        "facts.history offset negative".into(),
        "facts.history",
        json!({"view": "slips", "offset": -4}),
        Some("offset"),
    ));
    out.push((
        "documents.list date_from".into(),
        "documents.list",
        json!({"date_from": "next spring"}),
        Some("date_from"),
    ));
    out.push((
        "commitments.query due_after".into(),
        "commitments.query",
        json!({"due_after": "2030-13-40"}),
        Some("due_after"),
    ));
    // actor on a write
    for (label, actor, path) in [
        ("number", json!(7), Some("actor")),
        ("empty string", json!(""), Some("actor")),
        ("empty id", json!({"id": ""}), Some("actor.id")),
        ("no id", json!({"kind": "agent"}), Some("actor.id")),
        (
            "unknown kind",
            json!({"id": "rr-bot", "kind": "robot"}),
            Some("actor.kind"),
        ),
        (
            "unknown key",
            json!({"id": "rr-bot", "role": "lead"}),
            Some("actor.role"),
        ),
        ("plain id (near miss)", json!("rr-bot"), None),
        (
            "on_behalf_of null (near miss)",
            json!({"id": "rr-bot", "kind": "script", "on_behalf_of": null}),
            None,
        ),
    ] {
        out.push((
            format!("tasks.plan actor {label}"),
            "tasks.plan",
            json!({"idempotency_key": key(), "actor": actor}),
            path,
        ));
    }
    out
}

#[test]
fn class_every_refusal_names_its_key_the_same_way() {
    let tmp = tempfile::tempdir().unwrap();
    let mut ts: Vec<Box<dyn Transport>> = vec![
        Box::new(l1(tmp.path(), "l1")),
        Box::new(mcp(tmp.path(), "mcp")),
        Box::new(http(tmp.path(), "http")),
        Box::new(sdk(tmp.path(), "sdk")),
    ];
    let docs: Vec<String> = ts.iter_mut().map(|t| fill(t.as_mut())).collect();
    assert!(docs.iter().all(|d| d == &docs[0]), "{docs:?}");
    let mut bad = Vec::new();
    let all = cases(&docs[0]);
    for (label, op, req, want) in &all {
        for t in &mut ts {
            let got = t.call(op, req);
            match (want, &got) {
                (Some(path), Err(e)) => {
                    if e["code"] != json!("INVALID_REQUEST") || e["details"]["path"] != json!(path) {
                        bad.push(format!(
                            "{label} via {}: want INVALID_REQUEST at {path}, got {} at {} ({})",
                            t.name(),
                            e["code"],
                            e["details"]["path"],
                            e["message"]
                        ));
                    }
                    if e.get("http_status_ok") == Some(&json!(false)) {
                        bad.push(format!("{label} via http: status is not the code's"));
                    }
                }
                (Some(path), Ok(_)) => bad.push(format!(
                    "{label} via {}: accepted, want a refusal at {path}",
                    t.name()
                )),
                (None, Err(e)) => bad.push(format!(
                    "{label} via {}: refused {} at {}: {}",
                    t.name(),
                    e["code"],
                    e["details"]["path"],
                    e["message"]
                )),
                (None, Ok(_)) => {}
            }
        }
    }
    assert!(
        bad.is_empty(),
        "{} of {} checks failed:\n{}",
        bad.len(),
        all.len() * 4,
        bad.join("\n")
    );
}

// ------------------------------------------------------------------------------------------------ D25

/// The actor shapes the variants rotate through, and the id each records.
fn actors() -> Vec<(Value, &'static str)> {
    vec![
        (json!("wren-ops-7"), "wren-ops-7"),
        (json!({"id": "halden-review"}), "halden-review"),
        (json!({"id": "mira-agent-2", "kind": "agent"}), "mira-agent-2"),
        (
            json!({"id": "night-batch", "kind": "script", "on_behalf_of": "Ines Varga"}),
            "night-batch",
        ),
        (json!({"id": "kestrel.sync", "kind": "system"}), "kestrel.sync"),
        (json!({"id": "pell-desk", "kind": "human"}), "pell-desk"),
    ]
}

/// The `ActorRef` the receipt must carry for an actor as sent.
fn as_ref(a: &Value) -> Value {
    match a {
        Value::String(s) => json!({"id": s}),
        Value::Object(m) => Value::Object(
            m.iter()
                .filter(|(_, v)| !v.is_null())
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect(),
        ),
        _ => Value::Null,
    }
}

/// The first string value of key `k` anywhere in `v` (depth first).
fn first_text(v: &Value, k: &str) -> Option<String> {
    match v {
        Value::Object(m) => m
            .get(k)
            .and_then(Value::as_str)
            .map(str::to_string)
            .or_else(|| m.values().find_map(|x| first_text(x, k))),
        Value::Array(a) => a.iter().find_map(|x| first_text(x, k)),
        _ => None,
    }
}

/// The registry events the workspace holds now: `(event_id, actor)`.
fn events(t: &dyn Api) -> Vec<(String, String)> {
    let v = t
        .call(
            "registry.events",
            &json!({"limit": 200, "include_reverted": true}),
        )
        .unwrap();
    v["events"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| {
            (
                e["event_id"].as_str().unwrap_or_default().to_string(),
                e["actor"].as_str().unwrap_or_default().to_string(),
            )
        })
        .collect()
}

/// Every write operation through one SDK [`Api`]: each call with an actor, then a retry with another actor; `writes` lists
/// `(operation, receipt seen)` and the findings go to `bad`.
fn actor_run(name: &str, t: &dyn Api, bad: &mut Vec<String>) -> Vec<String> {
    let rot = actors();
    let mut seen: Vec<String> = Vec::new();
    let mut n = 0usize;
    // `go(op, request)`: the call with the next actor, its receipt and registry events checked, then a replay with another actor
    let mut go = |op: &str, req: Value, bad: &mut Vec<String>| -> Option<Value> {
        n += 1;
        let (actor, id) = rot[n % rot.len()].clone();
        let key = format!("rr-act-{name}-{n:03}");
        let mut m: Map<String, Value> = req.as_object().cloned().unwrap_or_default();
        m.insert("idempotency_key".into(), json!(key));
        m.insert("actor".into(), actor.clone());
        let before = events(t);
        let r = match t.call(op, &Value::Object(m.clone())) {
            Ok(r) => r,
            Err(e) => {
                bad.push(format!("{name} {op}: refused {}: {}", e.code, e.message));
                return None;
            }
        };
        seen.push(op.to_string());
        match r.get("receipt") {
            Some(rc) if rc["actor"] == as_ref(&actor) => {}
            Some(rc) => bad.push(format!(
                "{name} {op}: receipt actor {} for {}",
                rc["actor"], actor
            )),
            None if op == "poc.prune_idempotency" => {}
            None => bad.push(format!("{name} {op}: no receipt")),
        }
        for (ev, who) in events(t).iter().filter(|e| !before.contains(e)) {
            if who != id {
                bad.push(format!("{name} {op}: registry event {ev} names {who}, not {id}"));
            }
        }
        // a retry with another actor replays (the actor is not hashed) and names the first one
        let (other, _) = rot[(n + 3) % rot.len()].clone();
        m.insert("actor".into(), other);
        match t.call(op, &Value::Object(m)) {
            Ok(again) if op == "poc.prune_idempotency" => drop(again),
            Ok(again) => {
                if again.pointer("/receipt/replayed") != Some(&json!(true)) {
                    bad.push(format!(
                        "{name} {op}: a retry with another actor did not replay: {}",
                        again["receipt"]
                    ));
                }
                if again.pointer("/receipt/actor") != Some(&as_ref(&actor)) {
                    bad.push(format!(
                        "{name} {op}: the replay names {}, the first call {}",
                        again["receipt"]["actor"], actor
                    ));
                }
            }
            Err(e) => bad.push(format!(
                "{name} {op}: the retry with another actor failed {}: {}",
                e.code, e.message
            )),
        }
        Some(r)
    };
    let put = go(
        "documents.put",
        json!({"external_key": "notes/quarry-2030-04-07.md", "text": DOC, "date": "2030-04-07", "fidelity": "STT_SUMMARY"}),
        bad,
    );
    let doc = put
        .as_ref()
        .and_then(|p| p["document"]["doc_id"].as_str())
        .unwrap_or("none")
        .to_string();
    go("documents.flag", json!({"doc_id": doc, "add": ["draft"]}), bad);
    go("tasks.plan", json!({}), bad);
    let next = go(
        "tasks.next",
        json!({"worker": {"id": "wk-ash", "kind": "agent"}, "lease_seconds": 600}),
        bad,
    );
    let item = next.as_ref().map_or(Value::Null, |v| v["items"][0].clone());
    let (wi, lease) = (
        item["work_item_id"].as_str().unwrap_or("none").to_string(),
        item["lease"]["lease_id"].as_str().unwrap_or("none").to_string(),
    );
    go(
        "tasks.heartbeat",
        json!({"work_item_id": wi, "lease_id": lease}),
        bad,
    );
    go(
        "tasks.submit",
        json!({"work_item_id": wi, "lease_id": lease, "response": {}}),
        bad,
    );
    go(
        "tasks.release",
        json!({"work_item_id": wi, "lease_id": lease, "reason": "cancelled_by_user"}),
        bad,
    );
    go("tasks.requeue", json!({"work_item_id": wi}), bad);
    go("tasks.reconcile", json!({}), bad);
    go(
        "poc.ingest_doc",
        json!({"text": "Tobin Arkwright now owns Quarry Lights.", "source": "standup", "date": "2030-04-08", "doc_id": "rr-p1"}),
        bad,
    );
    go(
        "poc.apply_response",
        json!({"doc_id": "rr-p1", "response": {"facts": [{
        "subject": "tobin", "predicate": "owns", "qualifiers": {}, "object": "quarry", "object_kind": "entity", "valid_from": "2030-04-08",
        "time_resolution": "DEFAULTED_TO_OBSERVED", "assertion_mode": "FORWARD_DECISION", "supersedes": null,
        "quote": "Tobin Arkwright now owns Quarry Lights."}], "unresolved_mentions": ["Lumenhall"]}}),
        bad,
    );
    go(
        "poc.resolve_clarification",
        json!({"surface": "Lumenhall", "action": "noise"}),
        bad,
    );
    go(
        "poc.answer_group",
        json!({"members": ["Lumenhall"], "answer": "noise"}),
        bad,
    );
    let q = t
        .call("facts.query", &json!({"text": "Tobin Arkwright"}))
        .unwrap();
    let claim = first_text(&q, "claim_key").unwrap_or_else(|| panic!("{name}: no claim key in {q}"));
    go(
        "facts.dismiss",
        json!({"claim_key": claim, "reason": "wrong reading"}),
        bad,
    );
    go("facts.restore", json!({"claim_key": claim}), bad);
    go(
        "entities.retype",
        json!({"entity_id": "quarry", "new_type": "Concept"}),
        bad,
    );
    go(
        "entities.alias_remove",
        json!({"entity_id": "tobin", "aliases": ["Tobin A"], "reason": "another person"}),
        bad,
    );
    // the newest registry event is the removal's
    let ev = events(t).first().map(|(e, _)| e.clone()).unwrap_or_default();
    go("registry.undo", json!({"event_id": ev}), bad);
    go(
        "entities.split",
        json!({"entity_id": "ines", "new_entity_id": "ines-b", "name": "Ines Brandt", "type": "Person", "aliases": ["I. Varga"],
               "reason": "two people", "allow_unspecific": true}),
        bad,
    );
    go("auto.run", json!({"dry_run": true}), bad);
    go(
        "clarifications.apply_pack",
        json!({"index": [], "answers": []}),
        bad,
    );
    go("poc.promote", json!({}), bad);
    go("poc.prune_idempotency", json!({}), bad);
    seen
}

#[test]
fn class_sdk_actor_reaches_the_submission() {
    let tmp = tempfile::tempdir().unwrap();
    let mut bad = Vec::new();
    let local = sdk(tmp.path(), "a");
    let remote = http(tmp.path(), "b");
    let a = actor_run("sdk", &local.0, &mut bad);
    let b = actor_run("http", &remote.client, &mut bad);
    assert_eq!(a, b, "the same writes succeed in process and over HTTP");
    // every write operation of the dispatcher table was exercised (the two that need data this fixture lacks are named)
    let skipped = ["clarifications.undo", "auto.revert"];
    for o in tks_l1::OPS
        .iter()
        .filter(|o| o.mutating && !skipped.contains(&o.name))
    {
        if !a.iter().any(|s| s == o.name) {
            bad.push(format!("write operation {} not exercised", o.name));
        }
    }
    // near miss: a write without an actor has no receipt actor, and its registry events keep the workspace default
    let before = events(&local.0);
    let r = local
        .0
        .call(
            "entities.retype",
            &json!({"entity_id": "quarry", "new_type": "Project", "idempotency_key": "rr-noactor-01"}),
        )
        .unwrap();
    if r.pointer("/receipt/actor").is_some() {
        bad.push(format!(
            "a write without an actor has a receipt actor: {}",
            r["receipt"]
        ));
    }
    for (ev, who) in events(&local.0).iter().filter(|e| !before.contains(e)) {
        if who != "local" {
            bad.push(format!(
                "registry event {ev} of a call without an actor names {who}"
            ));
        }
    }
    // typed: the SDK request carries an ActorRef object, and tasks.submit takes it as who wrote the answer
    match serde_json::from_value::<tks_sdk::ops::DocumentsPutRequest>(json!({
        "external_key": "notes/typed.md", "text": "Typed note.\n\nInes Varga reviews the housings.\n", "date": "2030-04-09",
        "idempotency_key": "rr-typed-put-1", "actor": {"id": "typed-bot", "kind": "script"}}))
    {
        Ok(typed) => {
            let put = local.0.run(&typed).unwrap();
            let rc = serde_json::to_value(&put.receipt).unwrap();
            if rc["actor"] != json!({"id": "typed-bot", "kind": "script"}) {
                bad.push(format!("typed documents.put receipt: {rc}"));
            }
        }
        Err(e) => bad.push(format!("a typed request does not take an ActorRef object: {e}")),
    }
    let next = local
        .0
        .call("tasks.next", &json!({"worker": {"id": "wk-elm", "kind": "agent"}, "idempotency_key": "rr-typed-next1", "lease_seconds": 600}))
        .unwrap();
    let item = &next["items"][0];
    let submit = serde_json::from_value::<tks_sdk::ops::TasksSubmitRequest>(json!({
        "work_item_id": item["work_item_id"], "lease_id": item["lease"]["lease_id"], "response": {},
        "idempotency_key": "rr-typed-sub-1", "actor": {"id": "wk-elm-reviewer", "kind": "agent", "on_behalf_of": "Ines Varga"}}))
    .map_err(|e| TksError::new(tks_core::ErrorCode::InvalidRequest, format!("not a typed request: {e}")));
    match submit.and_then(|r| local.0.run(&r)) {
        Ok(s) => {
            let rc = serde_json::to_value(&s.receipt).unwrap();
            if rc["actor"]["id"] != json!("wk-elm-reviewer") {
                bad.push(format!("typed tasks.submit receipt: {rc}"));
            }
        }
        Err(e) => bad.push(format!(
            "typed tasks.submit with an ActorRef refused: {} {} {:?}",
            e.code, e.message, e.details
        )),
    }
    assert!(bad.is_empty(), "{} findings:\n{}", bad.len(), bad.join("\n"));
}
