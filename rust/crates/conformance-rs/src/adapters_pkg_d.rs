//! R-1 port package (d) adapters, the Rust side of `conformance/runner/adapters_ops.py`: `l1.session`, `mcp.session`, `mcp.catalogue`,
//! `http.exchange`, `http.parse_strict_json`, `http.host_rules`. A session runs on a temporary workspace with the fixed clock of the
//! reference (`START`, moved only by `advance`), every call through the Level-1 dispatcher (MCP and HTTP through their servers).
//! Harness ops of other port packages (`fix.*`, `backlog.*`, `commitments.rebuild`, `set_policies`, the CLI text views of packages a / b)
//! fail until those packages land. Registered FIRST in `adapters::lookup`; only package d edits this file.

#![allow(clippy::unnecessary_wraps)] // every adapter has the one signature of the table

use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::sync::Arc;
use tks_core::{Fault, FaultKind};
use tks_l1::{Dispatcher, OpError};
use tks_workspace::{SettableClock, Workspace, WorkspacePolicies};

pub type Adapter = fn(&Value) -> Result<Value, Fault>;

pub const ADAPTERS: &[(&str, Adapter)] = &[
    ("l1.session", l1_session),
    ("mcp.session", mcp_session),
    ("mcp.catalogue", mcp_catalogue),
    ("http.exchange", http_exchange),
    ("http.parse_strict_json", parse_strict_json),
    ("http.host_rules", host_rules),
];

#[must_use]
pub fn lookup(function: &str) -> Option<Adapter> {
    ADAPTERS.iter().find(|(f, _)| *f == function).map(|(_, a)| *a)
}

const START: &str = "2026-12-09T09:00:00Z";

fn other(e: impl std::fmt::Display) -> Fault {
    Fault::new(FaultKind::Other, e.to_string())
}

fn hex(b: &[u8]) -> String {
    use std::fmt::Write;
    b.iter().fold(String::new(), |mut s, x| {
        let _ = write!(s, "{x:02x}");
        s
    })
}

fn epoch_of(s: &str) -> Result<i64, Fault> {
    chrono::NaiveDateTime::parse_from_str(s, "%Y-%m-%dT%H:%M:%SZ")
        .map(|d| d.and_utc().timestamp())
        .map_err(other)
}

/// The workspace of a case: seed.json (the empty seed plus the case's), an empty manifest, the case's policies, the fixed clock.
/// TL-1: `tks` is declared first so it drops (closing the store and every file under `tmp`) before `tmp` removes the directory.
pub(crate) struct Session {
    pub(crate) tks: Arc<tks_sdk::Tks>,
    pub(crate) clock: SettableClock,
    pub(crate) tmp: tempfile::TempDir,
}

pub(crate) fn open(i: &Value, require_keys: bool) -> Result<Session, Fault> {
    let tmp = crate::scratch::tempdir("tks-conf-ops-").map_err(other)?;
    let corpus = tmp.path().join("corpus");
    std::fs::create_dir_all(corpus.join("docs")).map_err(other)?;
    let mut seed = json!({"persons": {}, "projects": {}, "services": {}, "concepts": {}});
    for (k, v) in i.get("seed").and_then(Value::as_object).into_iter().flatten() {
        seed[k] = v.clone();
    }
    std::fs::write(corpus.join("seed.json"), tks_core::pyjson::dumps(&seed)).map_err(other)?;
    std::fs::write(corpus.join("manifest.json"), "{}").map_err(other)?;
    let clock = SettableClock::at(epoch_of(
        i.get("start_time").and_then(Value::as_str).unwrap_or(START),
    )?);
    let policies = WorkspacePolicies::from_value(i.get("policies"))?;
    let ws = Workspace::at(
        tmp.path().join("t.db"),
        &corpus,
        Some(tmp.path().join("out")),
        Some("ops"),
    )
    .with_policies(policies)
    .with_clock(Arc::new(clock.clone()));
    let passes = i.pointer("/policies/poc/passes").cloned().unwrap_or(Value::Null);
    let kb = tks_engine::facade::Tks::open(ws, false).map_err(|e| other(&e.message))?;
    let d = Dispatcher::new(
        kb,
        tks_tasks::PassConfig::default().with_overrides(&passes),
        require_keys,
    );
    Ok(Session {
        tmp,
        clock,
        tks: Arc::new(tks_sdk::Tks::from_dispatcher(d)),
    })
}

impl Session {
    fn call(&self, op: &str, args: &Value) -> Result<Value, OpError> {
        self.tks
            .with_dispatcher(|d| d.call(op, args))
            .unwrap_or_else(|e| Err(OpError::new(tks_core::ErrorCode::Internal, e.message)))
    }

    fn scrub(&self, v: Value) -> Value {
        let tmp = self.tmp.path().to_string_lossy().to_string();
        scrub(v, &tmp)
    }
}

fn scrub(v: Value, tmp: &str) -> Value {
    match v {
        Value::String(s) if s.contains(tmp) => Value::String(s.replace(tmp, "<ws>")),
        Value::Array(a) => Value::Array(a.into_iter().map(|x| scrub(x, tmp)).collect()),
        Value::Object(m) => Value::Object(m.into_iter().map(|(k, x)| (k, scrub(x, tmp))).collect()),
        other => other,
    }
}

/// The value `ref` names: `<call index | label | last>.<path>`.
fn get_ref(results: &[Value], labels: &HashMap<String, Value>, r: &str) -> Option<Value> {
    let (n, path) = r.split_once('.').unwrap_or((r, ""));
    let mut cur = if n.chars().all(|c| c.is_ascii_digit()) && !n.is_empty() {
        results.get(n.parse::<usize>().ok()?)?.clone()
    } else if n == "last" {
        results.last()?.clone()
    } else {
        labels.get(n)?.clone()
    };
    for part in path.split('.').filter(|p| !p.is_empty()) {
        cur = match cur {
            // `#len`: the length of a list (or an object, a string), as the reference's harness
            Value::Array(a) if part == "#len" => json!(a.len()),
            Value::Object(m) if part == "#len" => json!(m.len()),
            Value::String(t) if part == "#len" => json!(t.chars().count()),
            Value::Array(a) => a.get(part.parse::<usize>().ok()?)?.clone(),
            Value::Object(m) => m.get(part)?.clone(),
            _ => return None,
        };
    }
    Some(cur)
}

fn resolve(v: &Value, results: &[Value], labels: &HashMap<String, Value>) -> Option<Value> {
    match v {
        Value::Object(m) if m.len() == 1 && m.contains_key("$ref") => {
            get_ref(results, labels, m["$ref"].as_str()?)
        }
        Value::Object(m) if m.len() == 1 && m.contains_key("$doc") => {
            Some(json!(tks_engine::revisions::new_doc_id(m["$doc"].as_str()?)))
        }
        Value::Object(m) => {
            let mut out = Map::new();
            for (k, x) in m {
                out.insert(k.clone(), resolve(x, results, labels)?);
            }
            Some(Value::Object(out))
        }
        Value::Array(a) => a
            .iter()
            .map(|x| resolve(x, results, labels))
            .collect::<Option<Vec<_>>>()
            .map(Value::Array),
        other => Some(other.clone()),
    }
}

/// `{"$msg": <id of an earlier request>, "path": "a.0.b"}` -> that value of its response's `structuredContent`.
fn resolve_msg(v: &Value, seen: &HashMap<String, Value>) -> Option<Value> {
    match v {
        Value::Object(m) if m.len() == 2 && m.contains_key("$msg") && m.contains_key("path") => {
            let mut cur = seen.get(&m["$msg"].to_string())?.clone();
            for part in m["path"].as_str()?.split('.').filter(|p| !p.is_empty()) {
                cur = match cur {
                    Value::Array(a) => a.get(part.parse::<usize>().ok()?)?.clone(),
                    Value::Object(o) => o.get(part)?.clone(),
                    _ => return None,
                };
            }
            Some(cur)
        }
        Value::Object(m) => {
            let mut out = Map::new();
            for (k, x) in m {
                out.insert(k.clone(), resolve_msg(x, seen)?);
            }
            Some(Value::Object(out))
        }
        Value::Array(a) => a
            .iter()
            .map(|x| resolve_msg(x, seen))
            .collect::<Option<Vec<_>>>()
            .map(Value::Array),
        other => Some(other.clone()),
    }
}

fn code_of(e: &OpError) -> Value {
    let mut out = json!({"code": e.code.as_str()});
    if let Some(p) = e.details.get("path").filter(|p| tks_core::pyval::truthy(p)) {
        out["path"] = p.clone();
    }
    out
}

fn blocks(text: &str) -> usize {
    let mut n = 0;
    let mut cur = false;
    for line in text.trim().lines() {
        if line.trim().is_empty() {
            if cur {
                n += 1;
            }
            cur = false;
        } else {
            cur = true;
        }
    }
    (n + usize::from(cur)).max(1)
}

fn default_answer(kind: &str, text: &str) -> Value {
    let b = blocks(text);
    match kind {
        "categorize_document" => {
            json!({"category": "notes", "category_type": "meeting_notes", "expected_item_kinds": [], "key_terms": [],
            "purpose": "Synthetic conformance document.", "reading_notes": "Short.", "suggested_chunking": [], "topics": []})
        }
        "extract_chunk" | "review_chunk" => {
            json!({"facts": [], "records": [], "entities": [], "new_terms": [], "unresolved_mentions": [],
            "nothing_missing": true, "paragraphs_checked": b})
        }
        "extract_relations" => json!({"facts": [], "items_checked": b}),
        "extract_links" => json!({"links": [], "items_checked": b}),
        _ => json!({}),
    }
}

fn ws_collapse(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// `_for_chunk`: one answer per document, cut to the items whose quote the chunk holds (`None` = the default answer).
fn for_chunk(ans: &Value, text: &str) -> Option<Value> {
    let Some(m) = ans.as_object() else {
        return Some(ans.clone());
    };
    if text.is_empty() {
        return Some(ans.clone());
    }
    let t = ws_collapse(text);
    let mut out = m.clone();
    for k in ["facts", "records", "entities"] {
        if let Some(a) = m.get(k).and_then(Value::as_array) {
            out.insert(
                k.into(),
                Value::Array(
                    a.iter()
                        .filter(|x| {
                            x.get("quote")
                                .and_then(Value::as_str)
                                .is_none_or(|q| t.contains(&ws_collapse(q)))
                        })
                        .cloned()
                        .collect(),
                ),
            );
        }
    }
    if let Some(a) = m.get("unresolved_mentions").and_then(Value::as_array) {
        out.insert(
            "unresolved_mentions".into(),
            Value::Array(
                a.iter()
                    .filter(|x| x.as_str().is_none_or(|s| text.contains(s)))
                    .cloned()
                    .collect(),
            ),
        );
    }
    let truthy = |v: Option<&Value>| v.is_some_and(tks_core::pyval::truthy);
    if !["facts", "records", "entities", "new_terms"]
        .iter()
        .any(|k| truthy(out.get(*k)))
        && !truthy(m.get("nothing_missing"))
        && ["facts", "records", "entities"].iter().any(|k| truthy(m.get(*k)))
    {
        return None;
    }
    Some(Value::Object(out))
}

#[allow(clippy::many_single_char_names, clippy::too_many_lines)] // the reference's `_drain`, one loop
fn drain(s: &Session, a: &Value, n_call: usize) -> Result<Value, OpError> {
    let empty = Map::new();
    let responses = a.get("responses").and_then(Value::as_object).unwrap_or(&empty);
    let mut served: Vec<Value> = Vec::new();
    let mut keys: HashMap<String, String> = HashMap::new();
    // the reference's `_drain.cap` (500; a scale session sets `20 * len(docs) + 100`): the drain args' `cap` when given
    let cap = a.get("cap").and_then(Value::as_u64).unwrap_or(500);
    for _ in 0..cap {
        let mut nx = json!({"worker": "conf", "max_items": 1, "idempotency_key": format!("conf-drain-{n_call}-{:04}", served.len())});
        if let Some(k) = a.get("kinds").filter(|k| tks_core::pyval::truthy(k)) {
            nx["kinds"] = k.clone();
        }
        let mut r = s.call("tasks.next", &nx)?;
        if r["items"].as_array().is_none_or(Vec::is_empty) {
            // a review step needs a worker that did not extract the chunk (independent review), as `_drain` asks
            let mut nr = nx.clone();
            nr["worker"] = json!("conf-reviewer");
            nr["idempotency_key"] = json!(format!(
                "{}-r",
                nx["idempotency_key"].as_str().unwrap_or_default()
            ));
            r = s.call("tasks.next", &nr)?;
        }
        let Some(it) = r["items"].as_array().and_then(|a| a.first()).cloned() else {
            break;
        };
        let did = it["doc_id"].as_str().unwrap_or_default().to_string();
        if !keys.contains_key(&did) {
            let g = s.call("documents.get", &json!({"doc_id": did}))?;
            let ek = g
                .pointer("/document/external_key")
                .and_then(Value::as_str)
                .filter(|k| !k.is_empty())
                .unwrap_or(&did)
                .to_string();
            keys.insert(did.clone(), ek);
        }
        let ek = keys[&did].clone();
        let kind = it["kind"].as_str().unwrap_or_default().to_string();
        let chunk = it
            .pointer("/inputs/chunk")
            .and_then(Value::as_str)
            .filter(|c| !c.is_empty())
            .map(str::to_string);
        let mut text = String::new();
        if let Some(c) = &chunk {
            // `full[c["start"]:c["end"]]` of the chunk whose label is the item's (a chunk object carries no text)
            let g = s.call(
                "documents.get",
                &json!({"doc_id": did, "include_chunks": true, "include_text": true}),
            )?;
            let full: Vec<char> = g["text"].as_str().unwrap_or_default().chars().collect();
            text = g["chunks"]
                .as_array()
                .and_then(|cs| cs.iter().find(|x| x["label"] == json!(c)))
                .map(|x| {
                    let at = |k: &str| {
                        usize::try_from(x[k].as_u64().unwrap_or(0))
                            .unwrap_or(0)
                            .min(full.len())
                    };
                    let (a, b) = (at("start"), at("end"));
                    full[a.min(b)..b].iter().collect()
                })
                .unwrap_or_default();
        }
        let per = responses.get(&ek).and_then(Value::as_object).unwrap_or(&empty);
        let mut ans = chunk
            .as_ref()
            .and_then(|c| per.get(&format!("{kind}:{c}")))
            .filter(|v| !v.is_null())
            .cloned();
        if ans.is_none() {
            ans = per.get(&kind).filter(|v| !v.is_null()).cloned();
        }
        if let (Some(x), Some(_)) = (&ans, &chunk)
            && (kind == "extract_chunk" || kind == "review_chunk")
        {
            ans = for_chunk(x, &text);
        }
        let ans = match ans {
            None => default_answer(&kind, &text),
            // the coverage proof of the chunk, as the reference's drain adds it to a given answer
            Some(Value::Object(mut m))
                if (kind == "review_chunk" || kind == "extract_chunk")
                    && !m.contains_key("paragraphs_checked")
                    && !m.contains_key("rows_checked") =>
            {
                m.insert("paragraphs_checked".into(), json!(blocks(&text)));
                Value::Object(m)
            }
            Some(Value::Object(mut m)) if kind == "extract_relations" && !m.contains_key("items_checked") => {
                m.insert("items_checked".into(), json!(blocks(&text)));
                Value::Object(m)
            }
            Some(Value::Object(mut m)) if kind == "extract_links" && !m.contains_key("sentences_checked") => {
                let n = it
                    .pointer("/inputs/sentences")
                    .and_then(Value::as_array)
                    .map_or(0, Vec::len);
                m.insert("sentences_checked".into(), json!(n));
                Value::Object(m)
            }
            Some(v) => v,
        };
        let lease = it.pointer("/lease/lease_id").cloned().unwrap_or(Value::Null);
        let sub = s.call(
            "tasks.submit",
            &json!({"work_item_id": it["work_item_id"], "lease_id": lease, "response": ans,
                    "idempotency_key": format!("conf-sub-{n_call}-{:04}", served.len())}),
        )?;
        let codes: Vec<Value> = sub["issues"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|x| x["code"].clone())
            .collect();
        served.push(json!([ek, kind, chunk, sub["accepted"], codes]));
        if sub["accepted"] != json!(true) && sub["attempts_left"].as_i64().unwrap_or(0) > 0 {
            s.call(
                "tasks.release",
                &json!({"work_item_id": it["work_item_id"], "lease_id": lease, "reason": "cannot_do",
                        "idempotency_key": format!("conf-rel-{n_call}-{:04}", served.len())}),
            )?;
        }
    }
    let mut out = json!({"served": served});
    if a.get("reconcile").is_none_or(tks_core::pyval::truthy) {
        out["reconcile"] = s.call(
            "tasks.reconcile",
            &json!({"idempotency_key": format!("conf-rec-{n_call}")}),
        )?;
    }
    Ok(out)
}

/// The renderers of the other port packages that have landed.
fn renderers() -> tks_mcp::Renderers {
    tks_mcp::Renderers {
        history: Some(|v| Some(tks_history::format_history(v))),
        revision_page: Some(|v| Some(tks_history::format_revision_page(v))),
        asks: Some(|v| Some(tks_asks::format_asks(v))),
    }
}

/// `adapters_rare.passes_cli`: `tks.cli.passes.main(argv)` on the session's workspace, its exit code and both streams.
fn passes_cli(ws: &Workspace, a: &Value) -> Value {
    let argv: Vec<String> = a["argv"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|x| x.as_str().map_or_else(|| x.to_string(), str::to_string))
        .collect();
    let (mut out, mut err) = (Vec::new(), Vec::new());
    // a `SystemExit(<message>)` of the command: exit 2, the message not printed (`rc = e.code if int else 2` in the harness)
    let rc = tks_passes_cli::run(ws, &argv, &mut out, &mut err).unwrap_or(2);
    json!({"exit": rc, "stdout": String::from_utf8_lossy(&out), "stderr": String::from_utf8_lossy(&err)})
}

/// `adapters_rare` sidecar.read {doc, name} / sidecar.write {doc, name, content} (`<passes base>/passes/<doc id>/<name>`) and
/// batch.write {sub, name, entries | raw} (`<passes base>/<sub>/<name>`, the entries keyed by document id).
fn passes_file(ws: &Workspace, op: &str, a: &Value) -> Result<Value, OpError> {
    let doc_id = |x: &str| {
        if x.starts_with("doc_") {
            x.to_string()
        } else {
            tks_engine::revisions::new_doc_id(x)
        }
    };
    let text = |k: &str| {
        a.get(k)
            .and_then(Value::as_str)
            .ok_or_else(|| OpError::bad(format!("missing {k}"), k))
    };
    let io = |e: std::io::Error| OpError::new(tks_core::ErrorCode::Internal, e.to_string());
    let name = text("name")?;
    let path = if op == "batch.write" {
        ws.passes_base().join(text("sub")?).join(name)
    } else {
        ws.passes_base()
            .join("passes")
            .join(doc_id(text("doc")?))
            .join(name)
    };
    if op == "sidecar.read" {
        return match std::fs::read_to_string(&path) {
            Ok(t) => serde_json::from_str(&t).map_err(|e| OpError::bad(e.to_string(), "")),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Value::Null),
            Err(e) => Err(io(e)),
        };
    }
    let body = if op == "batch.write" {
        if let Some(Value::String(r)) = a.get("raw") {
            r.clone()
        } else {
            let mut m = Map::new();
            for (k, v) in a.get("entries").and_then(Value::as_object).into_iter().flatten() {
                m.insert(doc_id(k), v.clone());
            }
            tks_core::pyjson::dumps(&Value::Object(m))
        }
    } else {
        match a.get("content") {
            Some(Value::String(t)) => t.clone(),
            Some(v) => tks_core::pyjson::dumps(v),
            None => return Err(OpError::bad("missing content", "content")),
        }
    };
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(io)?;
    }
    std::fs::write(&path, body).map_err(io)?;
    Ok(json!({"written": name}))
}

fn harness_render(args: &Value, labels: &HashMap<String, Value>) -> Result<Value, OpError> {
    let of = args["of"].as_str().unwrap_or_default();
    // `_get.labels[args["of"]]`: a label no earlier call set (its call failed) is a KeyError, INVALID_REQUEST
    let res = labels.get(of).cloned().ok_or_else(|| {
        OpError::new(
            tks_core::ErrorCode::InvalidRequest,
            format!("no result labelled {of:?}"),
        )
    })?;
    let view = args["view"].as_str().unwrap_or_default();
    let unsupported = || {
        OpError::new(
            tks_core::ErrorCode::Unsupported,
            format!("render view {view:?} is not ported yet"),
        )
    };
    let text = if let Some(op) = view.strip_prefix("mcp:") {
        tks_mcp::render(op, &res, &renderers())
    } else if view == "history" {
        tks_history::format_history(&res)
    } else if view == "asks" {
        tks_asks::format_asks(&res)
    } else if view == "revision_page" {
        tks_history::format_revision_page(&res)
    } else {
        let lines = args
            .get("lines")
            .and_then(Value::as_u64)
            .and_then(|n| usize::try_from(n).ok())
            .unwrap_or(80); // `args.get("lines", 80)`
        match view {
            "entity" if res.get("page").and_then(Value::as_str) == Some("surface") => {
                tks_history::text::format_surface(&res, lines)
            }
            "entity" => tks_history::text::format_entity(&res, lines),
            "entity_search" => tks_history::text::format_entity_search(&res),
            "timeline" => tks_history::text::format_timeline(&res),
            "path" => tks_history::format_path(&res),
            "neighbourhood" => tks_history::format_neighbourhood(&res, lines),
            "ask" => tks_engine::render::format_ask(&res),
            "query" => tks_engine::render::format_result(&res),
            "documents" => tks_engine::render::format_documents(&res),
            "search" => tks_engine::render::format_search(&res),
            "commitments" => tks_engine::render::format_commitments(&res),
            _ => return Err(unsupported()),
        }
    };
    Ok(json!({"text": text}))
}

#[allow(clippy::too_many_lines)] // one match over the harness operations, as `adapters_ops.run_calls`
pub(crate) fn run_calls(s: &Session, calls: &[Value]) -> Result<Vec<Value>, Fault> {
    let mut results: Vec<Value> = Vec::new();
    let mut labels: HashMap<String, Value> = HashMap::new();
    let mut out = Vec::new();
    for (n, c) in calls.iter().enumerate() {
        let op = c["op"].as_str().unwrap_or_default().to_string();
        let mut args = resolve(c.get("args").unwrap_or(&json!({})), &results, &labels).ok_or_else(|| {
            Fault::new(
                FaultKind::InvalidValue,
                format!("call {n} ({op}): unresolved reference"),
            )
        })?;
        if args.is_null() {
            args = json!({});
        }
        let r: Result<Value, OpError> = match op.as_str() {
            "advance" => {
                s.clock.advance(args["seconds"].as_i64().unwrap_or(0));
                Ok(json!({"now": tks_workspace::iso(tks_workspace::Clock::now_epoch(&s.clock))}))
            }
            "drain" => drain(s, &args, n),
            "render" => harness_render(&args, &labels),
            "passes.cli" => s
                .tks
                .with_dispatcher(|d| passes_cli(&d.tks.ws, &args))
                .map_err(|e| OpError::new(tks_core::ErrorCode::Internal, e.message)),
            "derive" => s
                .tks
                .with_dispatcher(|d| {
                    let doc = args["doc"].as_str().unwrap_or_default();
                    let did = if doc.starts_with("doc_") {
                        doc.to_string()
                    } else {
                        tks_engine::revisions::new_doc_id(doc)
                    };
                    crate::adapters_pkg_f::harness_derive(
                        &d.tks.store,
                        &d.tks.ws,
                        &did,
                        args["version"].as_i64(),
                    )
                })
                .map_err(|e| OpError::new(tks_core::ErrorCode::Internal, e.message))
                .and_then(|r| r.map_err(|f| OpError::new(tks_core::ErrorCode::Internal, f.to_string()))),
            "sidecar.read" | "sidecar.write" | "batch.write" => s
                .tks
                .with_dispatcher(|d| passes_file(&d.tks.ws, &op, &args))
                .map_err(|e| OpError::new(tks_core::ErrorCode::Internal, e.message))
                .and_then(|r| r),
            "state" => s
                .tks
                .with_dispatcher(|d| tks_store::statedump::logical_state(&d.tks.store))
                .map_err(|e| OpError::new(tks_core::ErrorCode::Internal, e.message))
                .and_then(|r| r.map_err(|e| OpError::new(tks_core::ErrorCode::Internal, e.to_string()))),
            "fix.plan"
            | "fix.apply"
            | "fix.undo"
            | "fix.reapply"
            | "fix.import_review"
            | "fix.status"
            | "commitments.rebuild" => s
                .tks
                .with_dispatcher(|d| {
                    tks_commitment_fix::ops::harness(&d.tks.store, &d.tks.ws, &op, &args, s.tmp.path(), n)
                })
                .map_err(|e| OpError::new(tks_core::ErrorCode::Internal, e.message))
                .and_then(|r| {
                    r.unwrap_or_else(|| {
                        Err(tks_core::Error::new(
                            tks_core::ErrorCode::Internal,
                            "not a fix op",
                        ))
                    })
                    .map_err(OpError::from)
                }),
            "set_policies" | "backlog.run" | "backlog.rerun" | "backlog.rerun_undo" | "rebuild"
            | "registry.append" | "registry.migrate" | "docs.remove" => s
                .tks
                .with_dispatcher(|d| tks_review::harness::harness(&mut d.tks, &op, &args, s.tmp.path(), n))
                .map_err(|e| OpError::new(tks_core::ErrorCode::Internal, e.message))
                .and_then(|r| {
                    r.unwrap_or_else(|| {
                        Err(tks_core::Error::new(
                            tks_core::ErrorCode::Internal,
                            "not a package c op",
                        ))
                    })
                    .map_err(OpError::from)
                }),
            _ => {
                if tks_l1::op_def(&op).is_some_and(|d| d.mutating)
                    && args.get("idempotency_key").is_none()
                    && !c.get("no_key").is_some_and(tks_core::pyval::truthy)
                {
                    args["idempotency_key"] = json!(format!("conf-{n:04}"));
                }
                s.call(&op, &args)
            }
        };
        let mut rec = json!({"op": op});
        match r {
            Ok(v) => {
                results.push(v.clone());
                if let Some(l) = c.get("as").and_then(Value::as_str) {
                    labels.insert(l.to_string(), v.clone());
                }
                let mut v = v;
                if op == "facts.search"
                    && let Some(m) = v.as_object_mut()
                {
                    m.shift_remove("index");
                }
                rec["result"] = s.scrub(v);
                // a large result pinned by its digest (coverage round 2): as strict, smaller
                if let Some(keep) = c.get("digest").filter(|d| tks_core::pyval::truthy(d)) {
                    rec["result"] = digest_of(&rec["result"], keep);
                }
            }
            Err(e) => {
                results.push(Value::Null);
                rec["error"] = code_of(&e);
            }
        }
        out.push(rec);
    }
    Ok(out)
}

/// `adapters_ops.digest_of`: `{sha256, bytes, keys?, <kept keys>}` of the canonical JSON (sorted keys, compact, ASCII) of a result;
/// `keep` = a list of top-level keys kept verbatim beside it.
pub(crate) fn digest_of(r: &Value, keep: &Value) -> Value {
    let blob = tks_core::ids::canonical_json(r);
    let mut out = json!({"sha256": hex(&Sha256::digest(blob.as_bytes())), "bytes": blob.len()});
    if let Some(m) = r.as_object() {
        let mut keys: Vec<&String> = m.keys().collect();
        keys.sort();
        out["keys"] = json!(keys);
        for k in keep.as_array().into_iter().flatten().filter_map(Value::as_str) {
            if let Some(v) = m.get(k) {
                out[k] = v.clone();
            }
        }
    }
    out
}

fn l1_session(i: &Value) -> Result<Value, Fault> {
    let s = open(i, false)?;
    let calls = i
        .get("calls")
        .and_then(Value::as_array)
        .map_or(&[][..], Vec::as_slice);
    Ok(json!({"calls": run_calls(&s, calls)?}))
}

/// A workspace with the read sources of `tks_recall` beside the dispatcher's operations, as `tks mcp` serves it (`tks-cli` `Lazy`).
struct WithReadSources(Arc<tks_sdk::Tks>);

impl tks_sdk::Api for WithReadSources {
    fn call(&self, operation: &str, request: &Value) -> Result<Value, tks_sdk::TksError> {
        tks_sdk::Api::call(&tks_recall::Backed(&self.0), operation, request)
    }
}

/// D28: `lines` are raw request lines fed to `serve` as `tks mcp` reads stdin (a string, or `{"prefix"?, "repeat": s, "times": n,
/// "suffix"?}` for s repeated n times between the two, e.g. a line at or over the input limit); the answers are the lines `serve`
/// writes
fn serve_lines(server: &tks_mcp::McpServer, lines: &[Value], s: &Session) -> Result<Value, Fault> {
    let mut input = Vec::new();
    for l in lines {
        let part = |k: &str| l.get(k).and_then(Value::as_str).unwrap_or_default();
        match (
            l.as_str(),
            l.get("repeat").and_then(Value::as_str),
            l.get("times").and_then(Value::as_u64),
        ) {
            (Some(t), _, _) => input.extend_from_slice(t.as_bytes()),
            (None, Some(r), Some(n)) => {
                input.extend_from_slice(part("prefix").as_bytes());
                input.extend_from_slice(
                    r.repeat(usize::try_from(n).map_err(|_| other("times"))?)
                        .as_bytes(),
                );
                input.extend_from_slice(part("suffix").as_bytes());
            }
            _ => return Err(Fault::invalid_value(format!("bad line {l}"))),
        }
        input.push(b'\n');
    }
    let mut written = Vec::new();
    server.serve(input.as_slice(), &mut written).map_err(other)?;
    let text = String::from_utf8(written).map_err(other)?;
    let out: Result<Vec<Value>, Fault> = text
        .lines()
        .map(|l| tks_core::json::parse_str(l).map(|v| s.scrub(v)).map_err(other))
        .collect();
    Ok(json!({"responses": out?}))
}

fn mcp_session(i: &Value) -> Result<Value, Fault> {
    let s = open(i, false)?;
    let setup = run_calls(
        &s,
        i.get("setup")
            .and_then(Value::as_array)
            .map_or(&[][..], Vec::as_slice),
    )?;
    if let Some(bad) = setup.iter().find(|x| x.get("error").is_some()) {
        return Err(Fault::new(
            FaultKind::InvalidValue,
            format!("setup call failed: {bad}"),
        ));
    }
    // SB-1: a reference session's `daily` is the reference's 21-tool catalogue, which is Rust's `full` profile (Rust's `daily` is the
    // 8 answerer tools); its calls of the other 14 tools are replayed there. mcp.catalogue (Rust-owned, golden) lists Rust's `daily`.
    let which = match i.get("catalogue").and_then(Value::as_str).unwrap_or("daily") {
        "daily" => "full",
        w => w,
    };
    // D3F-2: a plain `Tks`, not `tks_recall::Backed`, so `tks_recall` here answers without its read sources (each step degrades);
    // `read_sources: true` (D27) serves them as `tks mcp` does, for a case of a tool that reads one (the `tks_search` fallback)
    let api: Arc<dyn tks_sdk::Api> = if i.get("read_sources") == Some(&Value::Bool(true)) {
        Arc::new(WithReadSources(s.tks.clone()))
    } else {
        s.tks.clone()
    };
    let server = tks_mcp::McpServer::new(api, which)
        .ok_or_else(|| Fault::invalid_value(tks_mcp::unknown_catalogue(which)))?
        .with_renderers(renderers());
    if let Some(lines) = i.get("lines").and_then(Value::as_array) {
        return serve_lines(&server, lines, &s);
    }
    let sess = tks_mcp::Session::default();
    let mut out = Vec::new();
    let mut seen: HashMap<String, Value> = HashMap::new();
    for m in i.get("messages").and_then(Value::as_array).into_iter().flatten() {
        let m = resolve(m, &[], &HashMap::new()).ok_or_else(|| Fault::invalid_value("unresolved $doc"))?;
        let m = resolve_msg(&m, &seen).ok_or_else(|| Fault::invalid_value("unresolved $msg"))?;
        let r = server.handle(&m, &sess);
        let mut r = r.unwrap_or(Value::Null);
        if let Some(sc) = r.pointer_mut("/result/structuredContent")
            && sc.get("index").is_some_and(|x| x.get("stamp").is_some())
        {
            sc["index"] = json!("<facts.search index: not contract>");
        }
        if !r.is_null()
            && let Some(id) = m.get("id").filter(|x| !x.is_null())
        {
            seen.insert(
                id.to_string(),
                r.pointer("/result/structuredContent")
                    .cloned()
                    .unwrap_or(Value::Null),
            );
        }
        out.push(s.scrub(r));
    }
    Ok(json!({"responses": out}))
}

fn mcp_catalogue(i: &Value) -> Result<Value, Fault> {
    let which = i.get("catalogue").and_then(Value::as_str).unwrap_or("daily");
    let cat = tks_mcp::Catalogue::get(which)
        .ok_or_else(|| Fault::invalid_value(tks_mcp::unknown_catalogue(which)))?;
    let tools = Value::Array(cat.listing());
    let blob = tks_core::pyjson::dumps_compact(&tools, false);
    let cj = tks_core::pyjson::Dumps::compact().sorted(true).dumps(&tools);
    let rows: Vec<Value> = cat
        .tools
        .iter()
        .map(|t| {
            let d = t.listing["description"].as_str().unwrap_or_default();
            json!({"name": t.name, "annotations": t.listing.get("annotations").cloned().unwrap_or_else(|| json!({})),
                   "description_sha256": &hex(&Sha256::digest(d.as_bytes()))[..16], "schema": t.listing["inputSchema"]})
        })
        .collect();
    Ok(
        json!({"count": cat.tools.len(), "bytes": blob.len(), "sha256": hex(&Sha256::digest(cj.as_bytes())), "tools": rows}),
    )
}

fn parse_strict_json(i: &Value) -> Result<Value, Fault> {
    let raw: Vec<u8> = if let Some(h) = i.get("hex").and_then(Value::as_str) {
        (0..h.len() / 2)
            .filter_map(|k| u8::from_str_radix(&h[2 * k..2 * k + 2], 16).ok())
            .collect()
    } else {
        i.get("text")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .as_bytes()
            .to_vec()
    };
    Ok(match tks_http::rules::parse_strict_json(&raw) {
        Ok(v) => json!({"value": v}),
        Err(tks_http::rules::StrictJsonError::Parse) => json!({"rejected": "JSON_PARSE"}),
        // QF-1: a repeated key is INVALID_REQUEST (the reference kept the last value)
        Err(tks_http::rules::StrictJsonError::DuplicateKey(k)) => {
            json!({"rejected": "INVALID_REQUEST", "path": k})
        }
    })
}

fn host_rules(i: &Value) -> Result<Value, Fault> {
    let h = i.get("host").and_then(Value::as_str).unwrap_or_default();
    Ok(
        json!({"host_is_loopback": tks_http::rules::host_is_loopback(h), "is_loopback": tks_http::rules::is_loopback(h),
              "is_json_media_type": tks_http::rules::is_json_media_type(h)}),
    )
}

/// The bytes of one request of a case: `raw`, or the method, path, default headers (a null header removes one) and body.
fn request_bytes(rq: &Value) -> Vec<u8> {
    if let Some(raw) = rq.get("raw").and_then(Value::as_str) {
        raw.as_bytes().to_vec()
    } else {
        let body: Vec<u8> = if let Some(h) = rq.get("body_hex").and_then(Value::as_str) {
            (0..h.len() / 2)
                .filter_map(|k| u8::from_str_radix(&h[2 * k..2 * k + 2], 16).ok())
                .collect()
        } else {
            rq.get("body")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .as_bytes()
                .to_vec()
        };
        let mut hdr: Vec<(String, String)> = vec![
            ("Host".into(), "127.0.0.1".into()),
            ("Content-Type".into(), "application/json".into()),
            ("Content-Length".into(), body.len().to_string()),
        ];
        for (k, v) in rq.get("headers").and_then(Value::as_object).into_iter().flatten() {
            if v.is_null() {
                hdr.retain(|(n, _)| n != k);
            } else if let Some(x) = hdr.iter_mut().find(|(n, _)| n == k) {
                x.1 = tks_core::pyval::py_str(v);
            } else {
                hdr.push((k.clone(), tks_core::pyval::py_str(v)));
            }
        }
        let mut head = format!(
            "{} {} HTTP/1.1\r\n",
            rq.get("method").and_then(Value::as_str).unwrap_or("POST"),
            rq["path"].as_str().unwrap_or("/")
        );
        for (k, v) in &hdr {
            head.push_str(k);
            head.push_str(": ");
            head.push_str(v);
            head.push_str("\r\n");
        }
        head += "Connection: close\r\n\r\n";
        let mut d = head.into_bytes();
        d.extend(body);
        d
    }
}

fn http_exchange(i: &Value) -> Result<Value, Fault> {
    use std::io::{Read, Write};
    let s = open(i, true)?;
    let cfg = tks_http::Config {
        bind: std::net::SocketAddr::from(([127, 0, 0, 1], 0)),
        token: i.get("token").and_then(Value::as_str).map(str::to_string),
        rate_limit_per_minute: u32::try_from(i.get("rate_limit").and_then(Value::as_u64).unwrap_or(0))
            .unwrap_or(0),
        ..tks_http::Config::default()
    };
    let server = tks_http::Server::bind(cfg, s.tks.clone()).map_err(other)?;
    let port = server.local_addr().port();
    let stop = server.shutdown_handle();
    let th = std::thread::spawn(move || server.run());
    let mut out = Vec::new();
    for rq in i.get("requests").and_then(Value::as_array).into_iter().flatten() {
        let data = request_bytes(rq);
        let mut sock = std::net::TcpStream::connect(("127.0.0.1", port)).map_err(other)?;
        sock.set_read_timeout(Some(std::time::Duration::from_secs(30)))
            .map_err(other)?;
        let _ = sock.write_all(&data);
        let _ = sock.shutdown(std::net::Shutdown::Write);
        let mut buf = Vec::new();
        let _ = sock.read_to_end(&mut buf);
        let split = buf.windows(4).position(|w| w == b"\r\n\r\n").unwrap_or(buf.len());
        let head = String::from_utf8_lossy(&buf[..split]).to_string();
        let body = if split + 4 <= buf.len() {
            &buf[split + 4..]
        } else {
            &[][..]
        };
        let mut lines = head.split("\r\n");
        let status = lines
            .next()
            .and_then(|l| l.split_whitespace().nth(1))
            .and_then(|x| x.parse::<i64>().ok());
        let hd: HashMap<String, String> = lines
            .filter_map(|l| {
                l.split_once(':')
                    .map(|(k, v)| (k.to_ascii_lowercase(), v.trim().to_string()))
            })
            .collect();
        let mut js: Value = if body.is_empty() {
            Value::Null
        } else {
            serde_json::from_slice(body).unwrap_or_else(|_| json!({"unparsed_bytes": body.len()}))
        };
        if js.get("message").is_some() && js.get("code").is_some() {
            let mut m = Map::new();
            for k in ["code", "retryable", "details"] {
                if let Some(v) = js.get(k) {
                    m.insert(k.into(), v.clone());
                }
            }
            js = Value::Object(m);
        }
        out.push(json!({"status": status, "retry_after": hd.get("retry-after"), "content_type": hd.get("content-type"), "body": s.scrub(js)}));
    }
    stop.shutdown();
    let _ = th.join();
    Ok(Value::Array(out))
}

// ------------------------------------------------------------------------------------------------------------------------- cli.session

/// A Rust command line and the environment it adds.
pub type CliLaunch = (Vec<String>, Vec<(String, String)>);

/// The Rust command line (and the environment it adds) of a core reference command line of a `cli.session` (the adapter is package e's
/// `adapters_pkg_e::cli_session`): `tools/tks_ws.py api_cli | statedump | seed | check | clarify | commitments | extract ...` ->
/// `tks --workspace WS ...`, `-m tks.<module> ARGS` -> `tks <module> ARGS` (`tks.http_server` / `tks.mcp_server`: `tks serve` / `tks mcp`).
/// The clock is pinned with `TKS_FIXED_NOW` from the case's clock file. `None` for a launcher package d does not port (`tks_agent`, `add`,
/// `passes`: package e's mapping).
#[must_use]
pub fn cli_argv_d(argv: &[String], ws: &str, clock_file: &str) -> Option<CliLaunch> {
    let sub = |a: &[String]| a.iter().map(|x| x.replace("{ws}", ws)).collect::<Vec<_>>();
    let now = std::fs::read_to_string(clock_file)
        .map(|t| t.trim().to_string())
        .unwrap_or_default();
    let env = vec![("TKS_FIXED_NOW".to_string(), now)];
    match (argv.first().map(String::as_str), argv.get(1).map(String::as_str)) {
        (Some("tools/tks_ws.py"), Some("add" | "passes")) | (Some("tks_agent"), _) => None,
        (Some("tools/tks_ws.py"), _) => Some((
            [vec!["--workspace".to_string(), ws.to_string()], sub(&argv[1..])].concat(),
            env,
        )),
        (Some("-m"), Some(module)) => {
            let name = match module {
                "tks.http_server" => "serve".to_string(),
                "tks.mcp_server" => "mcp".to_string(),
                m => m.strip_prefix("tks.").unwrap_or(m).replace("cli.", ""),
            };
            Some(([vec![name], sub(argv.get(2..).unwrap_or_default())].concat(), env))
        }
        _ => None,
    }
}
