//! `scenarios-rs`: run the executable scenarios (`conformance/scenarios/poc-*.json`) against the Rust facade
//! (`tks_engine::facade::Tks`) and check every step the way `conformance/README.md` section 2 says an implementation must:
//! the hand-written `semantic` pairs on `{result | error, state_after}` and the canonical logical state after the step
//! (`state_after`, `tks-statedump`), for EVERY workspace of a multi-workspace scenario.
//!
//! ```text
//! scenarios-rs [--repo DIR] [--only NAME] [-v] [--diff]      # --diff: the first differing path of a state_after
//! ```
//!
//! The review queue operations (`queue`, `answer_group`, `undo`) run on the facade's store through `tks-triage` (rustH).
//! Steps whose operation the facade does not have (the work-item protocol:
//! `plan`, `next`, `heartbeat`, `release`, `requeue`, `tasks_status`, `submit_task`) are reported as `unsupported`; a later step of
//! the same scenario that fails is reported as `blocked` (it follows an operation that did not run), never as a pass.

#![allow(clippy::many_single_char_names)] // a step interpreter over short-lived JSON accessors

#[allow(dead_code)] // the bin uses `first_diff` only; the rest of the module serves conformance-rs
#[path = "compare.rs"]
mod compare;

/// `--diff` on the command line: report where a `state_after` differs, not only that it does.
fn show_diff() -> bool {
    std::env::args().any(|a| a == "--diff")
}

/// A value shortened for a one-line report.
fn clip(v: &Value) -> String {
    let s = v.to_string();
    if s.chars().count() > 240 {
        format!("{}...", s.chars().take(240).collect::<String>())
    } else {
        s
    }
}

use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use tks_core::ids::{FactKey, fact_ids};
use tks_engine::facade::{FacadeError, Tks};
use tks_workspace::{Clock, SettableClock, Workspace, WorkspacePolicies, iso, parse_iso};

/// Operations the Rust executor cannot run (none: the work-item protocol runs through `tks-tasks`).
/// `--l1`: every step with a wire operation goes through the `tks-l1` dispatcher (as `tests/tks_agent_scenarios.py` does over HTTP).
static L1_MODE: AtomicBool = AtomicBool::new(false);

const UNSUPPORTED: [&str; 0] = [];

/// The work-item operations (`tks-tasks`); their results carry their own `receipt` and are compared with `expected`.
const TASK_OPS: [&str; 7] = [
    "plan",
    "next",
    "heartbeat",
    "release",
    "requeue",
    "tasks_status",
    "submit_task",
];

struct Handle {
    tks: Option<Tks>,
    db: PathBuf,
    corpus: PathBuf,
    ws: Workspace,
}

fn path_get<'a>(v: &'a Value, path: &str) -> Option<&'a Value> {
    let mut cur = v;
    for part in path.split('.') {
        cur = match cur {
            Value::Object(m) => m.get(part)?,
            Value::Array(a) => a.get(part.parse::<usize>().ok()?)?,
            _ => return None,
        };
    }
    Some(cur)
}

fn error_json(e: &FacadeError) -> Value {
    json!({"kind": e.kind, "message": e.message})
}

fn plain_state(h: &Handle) -> Result<Value, String> {
    let t = h.tks.as_ref().ok_or("handle closed")?;
    tks_store::statedump::logical_state(&t.store).map_err(|e| e.to_string())
}

#[allow(clippy::too_many_lines)] // one step interpreter
fn run_step(
    handles: &mut BTreeMap<String, Handle>,
    clock: Option<&SettableClock>,
    multi: bool,
    st: &Value,
    results: &BTreeMap<i64, Value>,
) -> (Result<Value, FacadeError>, bool) {
    let op = st["op"].as_str().unwrap_or_default();
    let a = st.get("args").cloned().unwrap_or_else(|| json!({}));
    let name = if multi {
        st["ws"].as_str().unwrap_or_default().to_string()
    } else {
        String::new()
    };
    let key = a
        .get("idempotency_key")
        .and_then(Value::as_str)
        .map(str::to_string);
    let keyed = key.is_some();
    let Some(h) = handles.get_mut(&name) else {
        return (
            Err(FacadeError {
                kind: "missing_key".into(),
                message: format!("no workspace {name}"),
            }),
            false,
        );
    };
    if L1_MODE.load(Ordering::Relaxed)
        && !(op == "correct" && a.get("readonly").is_some_and(|v| v.as_bool() == Some(true)))
        && let Some(r) = run_l1(h, op, &a, results, st)
    {
        return (r, keyed);
    }
    let s = |k: &str| a.get(k).and_then(Value::as_str).unwrap_or_default().to_string();
    let opt = |k: &str| a.get(k).and_then(Value::as_str).map(str::to_string);
    if op == "rebuild_db" {
        let Some(t) = h.tks.take() else {
            return (
                Err(FacadeError {
                    kind: "other".into(),
                    message: "closed".into(),
                }),
                false,
            );
        };
        return match t.rebuild_db() {
            Ok(n) => {
                h.tks = Some(n);
                (Ok(json!({"rebuilt": true})), false)
            }
            Err(e) => (Err(e), false),
        };
    }
    if op == "correct" && a.get("readonly").is_some_and(|v| v.as_bool() == Some(true)) {
        let r = Tks::open(h.ws.clone(), true).and_then(|mut ro| {
            let c = a["claim_of"].as_array().cloned().unwrap_or_default();
            ro.correct(
                &claim_key(&c),
                &opt("reason").unwrap_or_else(|| "conformance".into()),
                None,
            )
        });
        return (r, false);
    }
    if op == "advance_clock" {
        return match clock {
            Some(c) => {
                c.advance(a["seconds"].as_i64().unwrap_or(0));
                (Ok(json!({"now": iso(Clock::now_epoch(c))})), false)
            }
            None => (
                Err(FacadeError {
                    kind: "other".into(),
                    message: "no settable clock in this scenario".into(),
                }),
                false,
            ),
        };
    }
    if op == "registry_lines" {
        return (
            h.ws.registry_lines()
                .map(|n| json!({"lines": n}))
                .map_err(Into::into),
            false,
        );
    }
    if TASK_OPS.contains(&op) {
        let Some(t) = h.tks.as_ref() else {
            return (
                Err(FacadeError {
                    kind: "other".into(),
                    message: "closed".into(),
                }),
                false,
            );
        };
        return (task_op(&t.store, &h.ws, op, &a, results), false);
    }
    let Some(t) = h.tks.as_mut() else {
        return (
            Err(FacadeError {
                kind: "other".into(),
                message: "closed".into(),
            }),
            false,
        );
    };
    if op == "l1" {
        return (l1_step(t, &a, results, st), false);
    }
    let k = key.as_deref();
    let r: Result<Value, FacadeError> = match op {
        "ingest_doc" => t
            .ingest_doc(
                &s("text"),
                &s("source"),
                &s("date"),
                opt("doc_id").as_deref(),
                &opt("doc_type").unwrap_or_else(|| "STT_SUMMARY".into()),
                k,
            )
            .map(|mut v| {
                let nonempty = v["prompt"].as_str().is_some_and(|p| !p.is_empty());
                v["prompt"] = json!(if nonempty { "nonempty" } else { "empty" });
                v
            }),
        "apply_response" => t.apply_response(&s("doc_id"), a.get("response").unwrap_or(&Value::Null), k),
        "ask" => {
            let mut args = tks_engine::ask::AskArgs::new(&s("subject"), &s("predicate"));
            args.as_of = opt("as_of");
            args.via_object = a.get("via_object").and_then(Value::as_bool).unwrap_or(false);
            args.include_unconfirmed = a
                .get("include_unconfirmed")
                .and_then(Value::as_bool)
                .unwrap_or(true);
            args.include_weak = a.get("include_weak").and_then(Value::as_bool).unwrap_or(false);
            args.doc = a.get("doc").cloned().unwrap_or(Value::Null);
            args.compact = a.get("compact").and_then(Value::as_bool).unwrap_or(false);
            args.include_history = a.get("include_history").and_then(Value::as_bool).unwrap_or(false);
            t.ask_with(&args)
        }
        "query" => {
            let qa = tks_engine::retrieve::QueryArgs {
                predicate: opt("predicate"),
                include_unconfirmed: a
                    .get("include_unconfirmed")
                    .and_then(Value::as_bool)
                    .unwrap_or(true),
                include_weak: a.get("include_weak").and_then(Value::as_bool).unwrap_or(false),
                include: json!("doc"),
                include_history: a.get("include_history").and_then(Value::as_bool).unwrap_or(false),
                ..tks_engine::retrieve::QueryArgs::default()
            };
            t.query_with(&s("text"), &qa)
        }
        "pending" => t.pending().map(|items| json!({"items": items})),
        "resolve_clarification" => t.resolve_clarification(&s("surface"), &s("action"), k),
        "correct" => {
            let c = a["claim_of"].as_array().cloned().unwrap_or_default();
            t.correct(
                &claim_key(&c),
                &opt("reason").unwrap_or_else(|| "conformance".into()),
                k,
            )
        }
        "retype_entity" => t.retype_entity(&s("entity_id"), &s("new_type"), k),
        "promote" => {
            tks_review::ops::poc_promote(&t.store, &t.ws, &serde_json::Map::new()).map_err(FacadeError::from)
        }
        "stats" => t.stats(),
        "harvest" => t.harvest().map(|v| json!({"surfaces": v})),
        "queue" | "answer_group" | "undo" if keyed => Err(FacadeError {
            kind: "unsupported".into(),
            message: format!("operation {op} under an idempotency key is not in the Rust executor"),
        }),
        "queue" => review_queue(t, &a),
        "answer_group" => answer_group(t, &a),
        "undo" => undo(t, &a),
        "prune_idempotency" => t
            .prune_idempotency(a.get("days").and_then(Value::as_i64))
            .map(|n| json!({"pruned": n})),
        other => Err(FacadeError {
            kind: "unsupported".into(),
            message: format!("operation {other} is not in the Rust facade"),
        }),
    };
    let r = r.map(|mut v| {
        if keyed && op != "ingest_doc_x"
            && let (Some(rc), Some(m)) = (&t.last_receipt, v.as_object_mut()) {
                m.insert("receipt".into(), json!({"idempotency_key": rc.idempotency_key, "replayed": rc.replayed, "audit_id": rc.audit_id, "at": rc.at}));
            }
        v
    });
    (r, keyed)
}

/// The wire kind of a dispatcher failure: the scenario's own kind when it maps to the same code (`KIND_OF_CODE`), else the code.
fn l1_err(e: &tks_l1::OpError, st: &Value) -> FacadeError {
    let expected = st["expected"]["error"]["kind"].as_str().unwrap_or_default();
    let code = e.code.as_str();
    let mapped = match expected {
        "validation_error" | "invalid_value" | "missing_key" | "invalid_type" | "contract_error"
        | "decision_error" => "INVALID_REQUEST",
        "read_only" => "READ_ONLY",
        other => other,
    };
    FacadeError {
        kind: if mapped == code {
            expected.to_string()
        } else {
            code.to_string()
        },
        message: e.message.clone(),
    }
}

/// One step through the dispatcher; `None` = the step has no wire operation (clock, registry lines, rebuild) or the handle is closed.
fn run_l1(
    h: &mut Handle,
    op: &str,
    a: &Value,
    results: &BTreeMap<i64, Value>,
    st: &Value,
) -> Option<Result<Value, FacadeError>> {
    let w = match tks_l1::wire::wire(op, a, results) {
        Ok(Some(w)) => w,
        Ok(None) => return None,
        Err(e) => return Some(Err(l1_err(&e, st))),
    };
    let t = h.tks.as_mut()?;
    Some(
        tks_l1::call_on(
            t,
            &tks_tasks::PassConfig::default(),
            false,
            w.operation,
            &w.request,
        )
        .map(|v| w.shape(v))
        .map_err(|e| l1_err(&e, st)),
    )
}

/// `{"$step": n, "path": "a.b.0"}` in the args of an `l1` step: that value of step n's result (`#len` = a list's length), as
/// `scenario_exec._refs` resolves it.
fn step_refs(v: &Value, results: &BTreeMap<i64, Value>) -> Value {
    match v {
        Value::Object(m) if m.len() == 2 && m.contains_key("$step") && m.contains_key("path") => {
            let mut cur = m["$step"]
                .as_i64()
                .and_then(|n| results.get(&n))
                .cloned()
                .unwrap_or(Value::Null);
            for part in m["path"]
                .as_str()
                .unwrap_or_default()
                .split('.')
                .filter(|p| !p.is_empty())
            {
                cur = if part == "#len" {
                    json!(cur.as_array().map_or(0, Vec::len))
                } else if let Some(arr) = cur.as_array() {
                    part.parse::<usize>()
                        .ok()
                        .and_then(|i| arr.get(i))
                        .cloned()
                        .unwrap_or(Value::Null)
                } else {
                    cur.get(part).cloned().unwrap_or(Value::Null)
                };
            }
            cur
        }
        Value::Object(m) => Value::Object(
            m.iter()
                .map(|(k, w)| (k.clone(), step_refs(w, results)))
                .collect(),
        ),
        Value::Array(a) => Value::Array(a.iter().map(|w| step_refs(w, results)).collect()),
        other => other.clone(),
    }
}

/// The `l1` step (`scenario_exec._op_l1`): one operation by its wire name through the dispatcher, no idempotency key required;
/// `facts.search` drops `index` (it describes the in-memory index, not the contract).
fn l1_step(t: &mut Tks, a: &Value, results: &BTreeMap<i64, Value>, st: &Value) -> Result<Value, FacadeError> {
    let operation = a["operation"].as_str().unwrap_or_default();
    let args = step_refs(a.get("args").unwrap_or(&Value::Null), results);
    let args = if args.is_null() { json!({}) } else { args };
    let mut r = tks_l1::call_on(t, &tks_tasks::PassConfig::default(), false, operation, &args)
        .map_err(|e| l1_err(&e, st))?;
    if operation == "facts.search"
        && let Some(m) = r.as_object_mut()
    {
        m.remove("index");
    }
    Ok(r)
}

/// The work-item protocol of the executor: `tks-tasks` over the handle's store and workspace.
fn task_op(
    store: &tks_store::SqliteStore,
    ws: &Workspace,
    op: &str,
    a: &Value,
    results: &BTreeMap<i64, Value>,
) -> Result<Value, FacadeError> {
    tks_tasks::adapt::run_op(store, ws, &tks_tasks::PassConfig::default(), op, a, results).map_err(Into::into)
}

/// First path at which two JSON values differ (`expected` against `got`), `None` when equal.
fn first_diff(path: &str, want: &Value, got: &Value) -> Option<String> {
    match (want, got) {
        (Value::Object(w), Value::Object(g)) => {
            for (k, wv) in w {
                match g.get(k) {
                    None => return Some(format!("{path}.{k}: missing")),
                    Some(gv) => {
                        if let Some(d) = first_diff(&format!("{path}.{k}"), wv, gv) {
                            return Some(d);
                        }
                    }
                }
            }
            g.keys()
                .find(|k| !w.contains_key(*k))
                .map(|k| format!("{path}.{k}: unexpected"))
        }
        (Value::Array(w), Value::Array(g)) if w.len() == g.len() => w
            .iter()
            .zip(g)
            .enumerate()
            .find_map(|(i, (a, b))| first_diff(&format!("{path}[{i}]"), a, b)),
        _ => (want != got).then(|| format!("{path}: expected {want}, got {got}")),
    }
}

/// `expected` of a work-item step against what ran (`audit_id` ignored as the scenario says; an error by kind).
fn expected_failure(st: &Value, rec: &Value) -> Option<String> {
    let want = st.get("expected")?;
    let strip = |v: &Value| {
        let mut v = v.clone();
        if let Some(rc) = v
            .get_mut("result")
            .and_then(|r| r.get_mut("receipt"))
            .and_then(Value::as_object_mut)
        {
            rc.remove("audit_id");
        }
        v
    };
    if let Some(we) = want.get("error") {
        let ge = rec.get("error")?;
        return (we["kind"] != ge["kind"])
            .then(|| format!("error kind: expected {}, got {}", we["kind"], ge["kind"]));
    }
    if rec.get("error").is_some() {
        return Some(format!("expected a result, got {}", rec["error"]));
    }
    first_diff("expected", &strip(want), &strip(rec))
}

fn tri_err(e: impl std::fmt::Display) -> FacadeError {
    FacadeError {
        kind: "other".into(),
        message: e.to_string(),
    }
}

/// `TKS.queue`: ranked concept groups of unresolved surfaces (reads only).
fn review_queue(t: &Tks, a: &Value) -> Result<Value, FacadeError> {
    let n = usize::try_from(a.get("n").and_then(Value::as_u64).unwrap_or(20)).unwrap_or(20);
    let offset = usize::try_from(a.get("offset").and_then(Value::as_u64).unwrap_or(0)).unwrap_or(0);
    let min_docs = usize::try_from(a.get("min_docs").and_then(Value::as_u64).unwrap_or(1)).unwrap_or(1);
    let kind = a.get("kind").and_then(Value::as_str).unwrap_or("any");
    let st = tks_triage::analyze(&t.store, &tks_triage::AnalyzeOpts::default()).map_err(tri_err)?;
    let mut groups = Vec::new();
    for g in tks_triage::state::filter_groups(&st, min_docs, kind)
        .into_iter()
        .skip(offset)
        .take(n)
    {
        let suggestions: Vec<Value> = tks_triage::evidence::suggest(&t.store, &st, g, 3)
            .map_err(tri_err)?
            .iter()
            .map(
                |x| json!({"entity_id": x.entity_id, "score": x.score, "band": x.band, "reasons": x.reasons}),
            )
            .collect();
        let evidence: Vec<Value> = tks_triage::evidence::pick_evidence(g, 2)
            .iter()
            .map(|e| json!({"quote": e.quote, "doc": e.doc, "source": e.source}))
            .collect();
        groups.push(json!({
            "members": g.members, "type_guess": g.type_guess, "impact": g.impact, "docs": g.docs.len(),
            "facts": g.facts.len(), "facts_alone": g.facts_alone, "owners": g.owners.len(), "subjects": g.subjects.len(),
            "suggestions": suggestions, "evidence": evidence,
        }));
    }
    Ok(json!({"groups": groups}))
}

/// `TKS.answer_group`: one human answer applied to a group (audited, undoable).
fn answer_group(t: &Tks, a: &Value) -> Result<Value, FacadeError> {
    let members: Vec<String> = a
        .get("members")
        .and_then(Value::as_array)
        .map(|m| m.iter().filter_map(|x| x.as_str().map(str::to_string)).collect())
        .unwrap_or_default();
    let answer = a.get("answer").and_then(Value::as_str).unwrap_or_default();
    let Some(d) = tks_triage::text::parse_answer(answer).map_err(|f| FacadeError {
        kind: f.kind.as_str().into(),
        message: f.message,
    })?
    else {
        return Err(FacadeError {
            kind: "invalid_value".into(),
            message: "empty answer".into(),
        });
    };
    let actor = a.get("actor").and_then(Value::as_str);
    let res = tks_triage::decide(
        &t.store,
        &members,
        &d,
        &tks_triage::DecideOpts {
            source: "api",
            actor,
            log_dir: Some(&t.ws.corpus_dir),
            ..tks_triage::DecideOpts::default()
        },
    )
    .map_err(|e| match e {
        tks_triage::TriageError::Decision(d) => FacadeError {
            kind: "decision_error".into(),
            message: d.message,
        },
        tks_triage::TriageError::Store(s) => tri_err(s),
    })?;
    let mut out = serde_json::Map::new();
    for k in [
        "action",
        "entity_id",
        "audit_id",
        "promoted",
        "owners",
        "subjects",
        "message",
    ] {
        out.insert(k.into(), res.get(k).cloned().unwrap_or(Value::Null));
    }
    Ok(Value::Object(out))
}

/// `TKS.undo`: revert the last `n` decisions.
fn undo(t: &Tks, a: &Value) -> Result<Value, FacadeError> {
    let n = usize::try_from(a.get("n").and_then(Value::as_u64).unwrap_or(1)).unwrap_or(1);
    let msgs = tks_triage::undo_last(&t.store, n, Some(&t.ws.corpus_dir)).map_err(tri_err)?;
    Ok(json!({"undone": msgs}))
}

fn claim_key(c: &[Value]) -> String {
    let text = |i: usize| c.get(i).and_then(Value::as_str).unwrap_or_default().to_string();
    let quals: Vec<(String, String)> = c
        .get(2)
        .and_then(Value::as_object)
        .map(|m| {
            m.iter()
                .map(|(k, v)| (k.clone(), v.as_str().unwrap_or_default().to_string()))
                .collect()
        })
        .unwrap_or_default();
    let refs: Vec<(&str, &str)> = quals.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
    let (subject, predicate, object) = (text(0), text(1), text(3));
    fact_ids(&FactKey {
        subject: &subject,
        predicate: &predicate,
        qualifiers: &refs,
        object: &object,
        observed_at: "",
        source_doc: "",
        assertion_mode: "OBSERVATION",
        valid_from: None,
    })
    .1
}

fn semantic_failures(sem: &[Value], rec: &Value) -> Vec<String> {
    let mut out = Vec::new();
    for pair in sem {
        let (Some(path), Some(want)) = (pair.get(0).and_then(Value::as_str), pair.get(1)) else {
            continue;
        };
        let got = path_get(rec, path);
        let ok = if want.as_str() == Some("<missing>") {
            got.is_none()
        } else {
            got == Some(want)
        };
        if !ok {
            out.push(format!(
                "{path}: expected {want}, got {}",
                got.map_or_else(|| "<missing>".to_string(), ToString::to_string)
            ));
        }
    }
    out
}

#[allow(clippy::too_many_lines)] // setup, the step loop and the verdict of one scenario
fn run_scenario(path: &Path, verbose: bool) -> (String, usize, usize, usize, usize, Vec<String>) {
    let sc: Value =
        serde_json::from_str(&std::fs::read_to_string(path).unwrap_or_default()).unwrap_or(Value::Null);
    let name = sc["name"].as_str().unwrap_or("?").to_string();
    let setup = &sc["setup"];
    let multi = setup
        .get("workspaces")
        .is_some_and(|w| w.as_object().is_some_and(|o| !o.is_empty()));
    let Ok(tmp) = tempfile::tempdir() else {
        return (
            name,
            0,
            1,
            0,
            0,
            vec!["cannot create a temporary directory".into()],
        );
    };
    let clock = setup
        .get("start_time")
        .and_then(Value::as_str)
        .and_then(parse_iso)
        .map(SettableClock::at);
    let policies = WorkspacePolicies::from_value(setup.get("policies")).unwrap_or_default();
    let mut handles: BTreeMap<String, Handle> = BTreeMap::new();
    let specs: Vec<(String, Value)> = if multi {
        setup["workspaces"]
            .as_object()
            .map(|m| m.iter().map(|(k, v)| (k.clone(), v["seed"].clone())).collect())
            .unwrap_or_default()
    } else {
        vec![(String::new(), setup["seed"].clone())]
    };
    for (n, seed) in specs {
        let root = if multi {
            tmp.path().join(&n)
        } else {
            tmp.path().to_path_buf()
        };
        let corpus = root.join("corpus");
        let made = std::fs::create_dir_all(corpus.join("docs"))
            .and_then(|()| std::fs::write(corpus.join("seed.json"), seed.to_string()))
            .and_then(|()| std::fs::write(corpus.join("manifest.json"), "{}"));
        if let Err(e) = made {
            return (
                name,
                0,
                1,
                0,
                0,
                vec![format!("cannot write the workspace files: {}", e.kind())],
            );
        }
        let db = root.join("t.db");
        let mut ws = Workspace::at(
            &db,
            &corpus,
            Some(root.clone()),
            Some(if multi { &n } else { "corpus" }),
        );
        ws.policies = policies.clone();
        if let Some(c) = &clock {
            ws = ws.with_clock(Arc::new(c.clone()));
        }
        let tks = Tks::open(ws.clone(), false).ok();
        handles.insert(n, Handle { tks, db, corpus, ws });
    }
    let (mut pass, mut fail, mut unsupported, mut blocked) = (0, 0, 0, 0);
    let mut notes = Vec::new();
    let mut after_unsupported = false;
    let mut results: BTreeMap<i64, Value> = BTreeMap::new();
    for st in sc["steps"].as_array().cloned().unwrap_or_default() {
        let n = st["n"].as_i64().unwrap_or(0);
        let op = st["op"].as_str().unwrap_or_default().to_string();
        if UNSUPPORTED.contains(&op.as_str()) {
            unsupported += 1;
            after_unsupported = true;
            notes.push(format!("step {n} {op}: unsupported (not in the Rust facade)"));
            continue;
        }
        let (res, _) = run_step(&mut handles, clock.as_ref(), multi, &st, &results);
        if let Ok(v) = &res {
            results.insert(n, v.clone());
        }
        let rec = match &res {
            Ok(v) => json!({"result": v}),
            Err(e) => json!({"error": error_json(e)}),
        };
        let mut problems = semantic_failures(st["semantic"].as_array().map_or(&[][..], Vec::as_slice), &rec);
        if TASK_OPS.contains(&op.as_str()) {
            problems.extend(expected_failure(&st, &rec));
        }
        let state: Result<Value, String> = if multi {
            handles
                .iter()
                .map(|(k, h)| plain_state(h).map(|s| (k.clone(), s)))
                .collect::<Result<serde_json::Map<_, _>, _>>()
                .map(Value::Object)
        } else {
            handles.get("").map_or(Err("no handle".into()), plain_state)
        };
        match state {
            Ok(s) => {
                if st.get("state_after").is_some_and(|w| !w.is_null()) && st["state_after"] != s {
                    match compare::first_diff(&st["state_after"], &s, "$").filter(|_| show_diff()) {
                        Some((path, want, got)) => problems.push(format!(
                            "state_after differs at {path}: expected {}, got {}",
                            clip(&want),
                            clip(&got)
                        )),
                        None => problems.push("state_after differs".to_string()),
                    }
                }
            }
            Err(e) => problems.push(format!("state: {e}")),
        }
        if problems.is_empty() {
            pass += 1;
        } else if after_unsupported {
            blocked += 1;
            notes.push(format!(
                "step {n} {op}: blocked after an unsupported step: {}",
                problems.join("; ")
            ));
        } else {
            fail += 1;
            notes.push(format!("step {n} {op}: FAIL {}", problems.join("; ")));
        }
        if verbose {
            eprintln!(
                "  {name} step {n} {op}: {}",
                if problems.is_empty() { "ok" } else { "problem" }
            );
        }
    }
    for h in handles.values() {
        let _ = (&h.db, &h.corpus);
    }
    (name, pass, fail, unsupported, blocked, notes)
}

/// The provenance of rows touched by an automatic decision (`tks-autopromote` sits above the engine, so the process registers it).
fn provenance(store: &dyn tks_store::Store) -> tks_store::Result<tks_engine::read::Provenance> {
    let m = tks_autopromote::review::provenance_maps(store)?;
    Ok(tks_engine::read::Provenance {
        facts: m.facts,
        records: m.records,
        entities: m.entities,
    })
}

fn main() -> ExitCode {
    let _ = tks_engine::read::set_provenance_fn(provenance);
    let args: Vec<String> = std::env::args().skip(1).collect();
    let flag = |f: &str| {
        args.iter()
            .position(|a| a == f)
            .and_then(|i| args.get(i + 1))
            .cloned()
    };
    let repo = PathBuf::from(flag("--repo").unwrap_or_else(|| ".".into()));
    let only = flag("--only");
    let verbose = args.iter().any(|a| a == "-v");
    L1_MODE.store(args.iter().any(|a| a == "--l1"), Ordering::Relaxed);
    let dir = repo.join("conformance").join("scenarios");
    let mut files: Vec<PathBuf> = std::fs::read_dir(&dir)
        .map(|rd| {
            rd.filter_map(Result::ok)
                .map(|e| e.path())
                .filter(|p| {
                    p.file_name()
                        .and_then(|n| n.to_str())
                        .is_some_and(|n| n.starts_with("poc-"))
                })
                .collect()
        })
        .unwrap_or_default();
    files.sort();
    let (mut tp, mut tf, mut tu, mut tb, mut total) = (0, 0, 0, 0, 0);
    for f in files {
        if only
            .as_ref()
            .is_some_and(|o| !f.to_string_lossy().contains(o.as_str()))
        {
            continue;
        }
        let (name, pass, fail, unsupported, blocked, notes) = run_scenario(&f, verbose);
        println!(
            "{name}: {} steps, pass {pass}, fail {fail}, unsupported {unsupported}, blocked {blocked}",
            pass + fail + unsupported + blocked
        );
        for n in notes {
            println!("    {n}");
        }
        tp += pass;
        tf += fail;
        tu += unsupported;
        tb += blocked;
        total += pass + fail + unsupported + blocked;
    }
    println!("TOTAL: {total} steps, pass {tp}, fail {tf}, unsupported {tu}, blocked {tb}");
    if tf == 0 {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
