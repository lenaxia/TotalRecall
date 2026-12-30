//! The Level-1 registry corrections and decision undos of `tks/l1_ops.py` (facade `tks/api.py`), for the dispatcher of package d:
//! `registry.events`, `registry.undo`, `entities.split`, `entities.alias_remove`, `facts.restore`, `auto.run`, `auto.revert` and
//! `clarifications.undo` by `decision_id`.
//!
//! Every operation is `fn(store, ws, args) -> Result<Value>` over the request as the dispatcher checked it (required keys present,
//! no unknown key). [`keyed`] says how the facade keys a call: under which operation name, with which request and whether
//! atomically; `None` means the facade runs it without a key (a dry run). [`undo_event`] is `tks/registry_undo.py`.

use serde_json::{Map, Value, json};
use tks_autopromote::model::{Applied, Report, Res, RunOpts};
use tks_core::pyval::{py_repr_str, truthy};
use tks_core::{Error, ErrorCode};
use tks_registry::alias_guard::{self, Target};
use tks_registry::log::{Event, read, reverted_ids};
use tks_registry::split::{self, SplitRequest};
use tks_registry::undo::{ANSWERS, Paths, restore_claim, undo_answer, undo_retype};
use tks_store::Store;
use tks_triage::TriageError;
use tks_workspace::Workspace;

/// The result of an operation.
pub type Result<T> = std::result::Result<T, Error>;

/// The shape of every operation of this module.
pub type Op = fn(&dyn Store, &Workspace, &Map<String, Value>) -> Result<Value>;

/// The basis every facade call of a registry correction records (`tks/api.py` default).
const BASIS: &str = "agent_suggestion";

use tks_core::error::with_details as err;

fn bad(msg: &str, path: &str) -> Error {
    err(ErrorCode::InvalidRequest, msg, json!({"path": path}))
}

fn flag(a: &Map<String, Value>, k: &str) -> bool {
    a.get(k).is_some_and(truthy)
}

fn s<'a>(a: &'a Map<String, Value>, k: &str) -> Result<&'a str> {
    a.get(k)
        .and_then(Value::as_str)
        .ok_or_else(|| bad(&format!("{k} must be a string"), k))
}

/// `isinstance(x, list) and all(isinstance(y, str) for y in x)`, else `INVALID_REQUEST` at `k`.
fn strings(a: &Map<String, Value>, k: &str) -> Result<Vec<String>> {
    let fail = || bad(&format!("{k} must be a list of strings"), k);
    let Some(Value::Array(xs)) = a.get(k) else {
        return Err(fail());
    };
    xs.iter()
        .map(|x| x.as_str().map(str::to_string).ok_or_else(fail))
        .collect()
}

/// A Python `int` (a `bool` is one too) as `i64`.
fn py_int(v: Option<&Value>) -> Option<i64> {
    match v {
        Some(Value::Bool(b)) => Some(i64::from(*b)),
        Some(Value::Number(n)) => n.as_i64(),
        _ => None,
    }
}

/// How the facade keys one call: `(operation the key is recorded under, request, atomic)`; `None`: the call is not keyed (the
/// facade's dry runs).
#[must_use]
pub fn keyed(op: &str, a: &Map<String, Value>) -> Option<(&'static str, Value, bool)> {
    let g = |k: &str| a.get(k).cloned().unwrap_or(Value::Null);
    match op {
        "facts.restore" => Some(("facts.restore", json!({"claim_key": g("claim_key")}), true)),
        "registry.undo" => Some((
            "registry.undo",
            json!({"event_id": g("event_id"), "force": flag(a, "force")}),
            true,
        )),
        "entities.split" if !flag(a, "dry_run") => {
            let evidence = match a.get("evidence") {
                Some(v) if truthy(v) => v.clone(),
                _ => json!([]),
            };
            Some((
                "entities.split",
                json!({"source": g("entity_id"), "new_id": g("new_entity_id"), "name": g("name"), "kind": g("type"),
                       "aliases": g("aliases"), "reason": g("reason"), "evidence": evidence,
                       "allow_unspecific": flag(a, "allow_unspecific"), "basis": BASIS}),
                true,
            ))
        }
        "entities.alias_remove" if !flag(a, "dry_run") => Some((
            "entities.alias_remove",
            json!({"entity_id": g("entity_id"), "aliases": g("aliases"), "reason": g("reason"), "basis": BASIS}),
            true,
        )),
        "auto.run" => {
            let mut req = Map::new();
            req.insert("dry_run".into(), json!(flag(a, "dry_run")));
            req.insert("docs".into(), g("doc_ids"));
            for k in ["min_confidence", "full"] {
                if let Some(v) = a.get(k).filter(|v| !v.is_null()) {
                    req.insert(k.into(), v.clone());
                }
            }
            req.insert("quiet".into(), json!(true));
            Some(("auto.run", Value::Object(req), false))
        }
        "auto.revert" | "clarifications.undo" => Some((
            "clarifications.undo",
            json!({"decision_id": g("decision_id")}),
            false,
        )),
        _ => None,
    }
}

// ------------------------------------------------------------------------------------------------ registry.events / undo

/// `registry.events {status?, entity_id?, include_reverted?, limit = 50, offset = 0}`: the events, newest first.
pub fn registry_events(_store: &dyn Store, ws: &Workspace, a: &Map<String, Value>) -> Result<Value> {
    let lim = match a.get("limit") {
        None => Some(50),
        v => py_int(v),
    };
    let off = match a.get("offset") {
        None => Some(0),
        v => py_int(v),
    };
    let (Some(lim), Some(off)) = (lim, off) else {
        return Err(bad("limit must be 1..200 and offset >= 0", "limit"));
    };
    if !(1..=200).contains(&lim) || off < 0 {
        return Err(bad("limit must be 1..200 and offset >= 0", "limit"));
    }
    let text = |k: &str| a.get(k).filter(|v| truthy(v)).and_then(Value::as_str);
    let events = read(&ws.registry_log(), false)?;
    #[allow(clippy::cast_sign_loss, clippy::cast_possible_truncation)]
    Ok(tks_registry::events::listing(
        &events,
        text("status"),
        text("entity_id"),
        flag(a, "include_reverted"),
        lim as usize,
        off as usize,
    ))
}

/// `registry.undo {event_id, force?}`.
pub fn registry_undo(store: &dyn Store, ws: &Workspace, a: &Map<String, Value>) -> Result<Value> {
    undo_event(store, ws, s(a, "event_id")?, flag(a, "force"))
}

fn merged(head: &Value, rest: Value) -> Value {
    let mut m = head.as_object().cloned().unwrap_or_default();
    if let Value::Object(r) = rest {
        for (k, v) in r {
            m.insert(k, v);
        }
    }
    Value::Object(m)
}

/// The open review decision (`review_audit`) whose log lines include this event, if any (`registry_undo._audit_for`).
fn audit_for(store: &dyn Store, e: &Event) -> Result<Option<String>> {
    if e.status() == Some("auto_decision")
        && let Some(aid) = e.ev.get("audit_id").filter(|v| truthy(v))
    {
        let r = store.query(
            "SELECT audit_id FROM review_audit WHERE audit_id=? AND undone_at IS NULL ORDER BY audit_id",
            std::slice::from_ref(aid),
        )?;
        if let Some(x) = r.first().and_then(|r| r.get("audit_id")).and_then(Value::as_str) {
            return Ok(Some(x.to_string()));
        }
    }
    if !store.has_table("review_audit")? {
        return Ok(None);
    }
    for r in store.query(
        "SELECT audit_id, before_json FROM review_audit WHERE undone_at IS NULL ORDER BY seq DESC",
        &[],
    )? {
        let raw = r
            .get("before_json")
            .and_then(Value::as_str)
            .filter(|t| !t.is_empty())
            .unwrap_or("{}");
        let Ok(before) = tks_core::json::parse_str(raw) else {
            continue;
        };
        let has = before
            .get("log_lines")
            .and_then(Value::as_array)
            .is_some_and(|ls| ls.iter().any(|l| l.as_str() == Some(e.raw.as_str())));
        if has {
            return Ok(r.get("audit_id").and_then(Value::as_str).map(str::to_string));
        }
    }
    Ok(None)
}

/// `registry_undo.undo_event`: undo ONE registry event by its id (the live effect is reversed and a `revert` appended).
pub fn undo_event(store: &dyn Store, ws: &Workspace, event_id: &str, force: bool) -> Result<Value> {
    let log = ws.registry_log();
    let events = read(&log, true)?;
    let Some(idx) = events.iter().rposition(|e| e.event_id == event_id) else {
        return Err(err(
            ErrorCode::NotFound,
            format!("no registry event {}", py_repr_str(event_id)),
            json!({"event_id": event_id}),
        ));
    };
    let e = &events[idx];
    if reverted_ids(&events).contains(&e.event_id) {
        return Err(err(
            ErrorCode::InvalidRequest,
            format!("event {event_id} is already reverted"),
            json!({"event_id": event_id}),
        ));
    }
    let st = e.status().unwrap_or("").to_string();
    let field = |k: &str| e.ev.get(k).and_then(Value::as_str).unwrap_or("").to_string();
    let paths = Paths {
        log_path: &log,
        corpus_dir: &ws.corpus_dir,
    };
    match st.as_str() {
        "revert" if e.ev.get("op").and_then(Value::as_str) == Some(crate::backlog_rerun::OP) => {
            let r = crate::backlog_rerun::rerun_undo(store, ws, event_id)?;
            return Ok(merged(&json!({"undone": "backlog.rerun"}), r));
        }
        "split" => {
            let r = split::undo(store, &log, &field("split_id"), force)?;
            return Ok(merged(&json!({"undone": st}), r));
        }
        "alias_remove" => {
            let r = alias_guard::undo(store, &log, &field("removal_id"))?;
            return Ok(merged(&json!({"undone": st}), r));
        }
        "merge" => {
            let r = tks_registry::merge::undo(store, &log, &field("merge_id"), force)?;
            return Ok(merged(&json!({"undone": st}), r));
        }
        "junk" => {
            let only = [e.event_id.clone()];
            let r = restore_claim(store, &log, &field("claim_key"), Some(&only))?;
            return Ok(merged(&json!({"undone": st}), r));
        }
        "retype" => {
            let r = undo_retype(store, paths, &events, idx, force)?;
            return Ok(merged(&json!({"undone": st}), r));
        }
        _ => {}
    }
    let answer = ANSWERS.contains(&st.as_str());
    if answer || st == "auto_decision" || st == "auto_confirmed" {
        if let Some(aid) = audit_for(store, e)? {
            let msg = tks_triage::undo_audit(store, &aid, Some(&ws.corpus_dir)).map_err(|x| match x {
                TriageError::Decision(d) => err(ErrorCode::UndoBlocked, d.message, json!({"audit_id": aid})),
                TriageError::Store(s) => s,
            })?;
            return Ok(json!({"undone": st, "event_id": event_id, "audit_id": aid, "message": msg}));
        }
        if answer {
            let r = undo_answer(store, paths, &events, idx, force)?;
            return Ok(merged(&json!({"undone": st}), r));
        }
    }
    Err(err(
        ErrorCode::Unsupported,
        format!(
            "a {} event is not undone by itself (undo the decision it belongs to)",
            py_repr_str(&st)
        ),
        json!({"event_id": event_id}),
    ))
}

// ------------------------------------------------------------------------------------------------ split / alias removal / restore

/// `entities.split {entity_id, new_entity_id, name, type, aliases, reason, evidence?, dry_run?, allow_unspecific?}`.
pub fn entities_split(store: &dyn Store, ws: &Workspace, a: &Map<String, Value>) -> Result<Value> {
    let aliases = strings(a, "aliases")?;
    let evidence = match a.get("evidence") {
        Some(Value::Array(xs)) => xs.clone(),
        _ => Vec::new(),
    };
    let log = ws.registry_log();
    let r = SplitRequest {
        source: s(a, "entity_id")?,
        new_id: s(a, "new_entity_id")?,
        name: s(a, "name")?,
        kind: s(a, "type")?,
        aliases: &aliases,
        reason: s(a, "reason")?,
        evidence,
        basis: BASIS,
        dry_run: flag(a, "dry_run"),
        allow_unspecific: flag(a, "allow_unspecific"),
    };
    let t = Target {
        log_path: &log,
        corpus_dir: Some(&ws.corpus_dir),
    };
    let refresh = |st: &dyn Store, docs: Option<&[String]>, only_null: bool| -> Result<usize> {
        let v = tks_engine::record_project::refresh(st, ws, docs, only_null)?;
        Ok(v.get("changed")
            .and_then(Value::as_u64)
            .and_then(|n| usize::try_from(n).ok())
            .unwrap_or(0))
    };
    split::apply_with(store, t, &r, Some(&refresh))
}

/// `entities.alias_remove {entity_id, aliases, reason, dry_run?}`.
pub fn entities_alias_remove(store: &dyn Store, ws: &Workspace, a: &Map<String, Value>) -> Result<Value> {
    let aliases = strings(a, "aliases")?;
    let log = ws.registry_log();
    let t = Target {
        log_path: &log,
        corpus_dir: Some(&ws.corpus_dir),
    };
    alias_guard::remove(
        store,
        t,
        s(a, "entity_id")?,
        &aliases,
        s(a, "reason")?,
        BASIS,
        flag(a, "dry_run"),
    )
}

/// `facts.restore {claim_key, reason?}`: withdraw the dismissal of a claim.
pub fn facts_restore(store: &dyn Store, ws: &Workspace, a: &Map<String, Value>) -> Result<Value> {
    restore_claim(store, &ws.registry_log(), s(a, "claim_key")?, None)
}

// ------------------------------------------------------------------------------------------------ decisions

/// `clarifications.undo {decision_id}` and `auto.revert {decision_id, reason}`: revert ONE review decision by its `review_audit`
/// id or its automatic `decision_id` (`api._undo_decision`).
pub fn undo_decision(store: &dyn Store, ws: &Workspace, a: &Map<String, Value>) -> Result<Value> {
    let decision_id = s(a, "decision_id")?;
    let mut aid = decision_id.to_string();
    let found = store
        .query(
            "SELECT 1 FROM review_audit WHERE audit_id=? ORDER BY 1",
            &[json!(aid)],
        )?
        .is_empty();
    if found {
        let r = if store.has_table("auto_decisions")? {
            store.query(
                "SELECT audit_id FROM auto_decisions WHERE decision_id=? ORDER BY audit_id",
                &[json!(decision_id)],
            )?
        } else {
            Vec::new()
        };
        let Some(x) = r
            .first()
            .and_then(|r| r.get("audit_id"))
            .filter(|v| truthy(v))
            .and_then(Value::as_str)
        else {
            return Err(err(
                ErrorCode::NotFound,
                format!("no decision {}", py_repr_str(decision_id)),
                json!({"decision_id": decision_id}),
            ));
        };
        aid = x.to_string();
    }
    let msg = tks_triage::undo_audit(store, &aid, Some(&ws.corpus_dir)).map_err(|x| match x {
        TriageError::Decision(d) => err(
            ErrorCode::UndoBlocked,
            d.message,
            json!({"decision_id": decision_id}),
        ),
        TriageError::Store(s) => s,
    })?;
    Ok(json!({"undone": [msg], "audit_id": aid}))
}

/// `auto.run {dry_run?, doc_ids?, min_confidence?, full?}`: evaluate the definitions in the manifest's documents and auto-promote
/// what is over threshold (flagged, reversible); the report of `autopromote.run`.
pub fn auto_run(store: &dyn Store, ws: &Workspace, a: &Map<String, Value>) -> Result<Value> {
    let only = match a.get("doc_ids") {
        Some(Value::Array(xs)) => Some(xs.iter().filter_map(|x| x.as_str().map(str::to_string)).collect()),
        _ => None,
    };
    let min_confidence = match a.get("min_confidence") {
        None | Some(Value::Null) => None,
        Some(v) => Some(
            v.as_f64()
                .ok_or_else(|| bad("min_confidence must be a number", "min_confidence"))?,
        ),
    };
    let opts = RunOpts {
        docs: tks_autopromote::run::docs_from_manifest(ws, None),
        only_docs: only,
        dry_run: flag(a, "dry_run"),
        min_confidence,
        full: flag(a, "full"),
        quiet: true,
        ..RunOpts::default()
    };
    let rep = tks_autopromote::run::run(store, ws, &opts, &mut std::io::sink())?;
    Ok(report_json(&rep))
}

/// The reference's dict of one `evaluate_group` result: its keys in the reference's insertion order (the keys `evaluate_group` sets
/// only on some paths are present only there).
#[must_use]
pub fn res_json(r: &Res) -> Map<String, Value> {
    let mut m = Map::new();
    m.insert("status".into(), json!(r.status));
    m.insert("reason".into(), json!(r.reason));
    m.insert("confidence".into(), json!(r.confidence));
    m.insert("evidence".into(), json!(r.evidence));
    m.insert("action".into(), json!(r.action));
    m.insert("entity_id".into(), json!(r.entity_id));
    m.insert("rule".into(), Value::Object(r.rule.clone()));
    if let Some(u) = &r.unverified {
        m.insert("unverified".into(), json!(u));
    }
    if r.etype.is_some() {
        m.insert("etype".into(), json!(r.etype));
        m.insert("name".into(), json!(r.name));
        m.insert("expansion".into(), json!(r.expansion));
    }
    if let Some(src) = &r.sources {
        m.insert("sources".into(), json!(src));
        m.insert("external".into(), json!(r.external));
        m.insert("slug".into(), json!(r.slug));
    }
    if let Some(h) = &r.held {
        m.insert("held".into(), json!(h));
        m.insert("held_sources".into(), json!(r.held_sources));
        m.insert("held_trust".into(), json!(r.held_trust));
    }
    if r.status == "promote" {
        m.insert("definition".into(), json!(r.definition));
    }
    m.insert("surface".into(), json!(r.surface));
    m.insert("group".into(), json!(r.group));
    if let Some(ap) = r.applied {
        m.insert("applied".into(), json!(ap));
    }
    m
}

fn applied_json(a: &Applied) -> Value {
    let mut m = res_json(&a.res);
    m.insert("decision_id".into(), json!(a.decision_id));
    m.insert("audit_id".into(), json!(a.audit_id));
    m.insert("promoted".into(), json!(a.promoted));
    m.insert("owners".into(), json!(a.owners));
    m.insert("entity_id".into(), json!(a.entity_id));
    Value::Object(m)
}

/// The reference's report dict of `autopromote.run`.
#[must_use]
pub fn report_json(r: &Report) -> Value {
    let list = |xs: &[Res]| Value::Array(xs.iter().map(|x| Value::Object(res_json(x))).collect());
    let pairs = |xs: &[(String, String)]| json!(xs.iter().map(|(a, b)| json!([a, b])).collect::<Vec<_>>());
    json!({"candidates": list(&r.candidates), "applied": r.applied.iter().map(applied_json).collect::<Vec<_>>(),
           "flagged": list(&r.flagged), "skipped": pairs(&r.skipped), "evaluated": r.evaluated, "dry_run": r.dry_run,
           "reevaluated": pairs(&r.reevaluated), "held": list(&r.held), "scanned_docs": r.scanned_docs,
           "changed_docs": r.changed_docs})
}

/// `registry_events.migrate_workspace`: the envelope-v2 migration of the registry log and of the lines `review_audit` keeps. Time and
/// actor of a line come from the review decision that wrote it. The report gets `statedump_equal`: the database replayed from the
/// migrated log has the statedump it had before.
pub fn migrate_workspace(store: &dyn Store, ws: &Workspace, dry_run: bool) -> Result<Value> {
    use std::collections::BTreeMap;
    let path = ws.registry_log();
    let before = tks_store::statedump::canonical_json(&tks_store::statedump::logical_state(store)?);
    let text = if path.exists() {
        std::fs::read_to_string(&path)
            .map_err(|e| Error::new(ErrorCode::Internal, format!("read registry log: {e}")))?
    } else {
        String::new()
    };
    let lines: Vec<String> = text.lines().map(str::to_string).collect();
    let rows = if store.has_table("review_audit")? {
        store.query(
            "SELECT audit_id, seq, created_at, actor, before_json FROM review_audit ORDER BY seq",
            &[],
        )?
    } else {
        Vec::new()
    };
    let lines_of = |r: &tks_store::Row| -> (Map<String, Value>, Vec<String>) {
        let b = r
            .get("before_json")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .and_then(|s| tks_core::json::parse_str(s).ok())
            .and_then(|v| v.as_object().cloned())
            .unwrap_or_default();
        let ll = b
            .get("log_lines")
            .and_then(Value::as_array)
            .map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect())
            .unwrap_or_default();
        (b, ll)
    };
    let mut known: BTreeMap<String, tks_registry::events::Known> = BTreeMap::new();
    for r in &rows {
        for ln in lines_of(r).1 {
            known.entry(ln).or_insert_with(|| tks_registry::events::Known {
                actor: r.get("actor").and_then(Value::as_str).map(str::to_string),
                decided_at: r.get("created_at").cloned(),
            });
        }
    }
    let m = tks_registry::events::migrate(&lines, &known)?;
    let mut rep = m.report.to_value();
    rep["review_audit_rows_rewritten"] = json!(0);
    if dry_run || m.report.migrated == 0 {
        rep["dry_run"] = json!(dry_run);
        return Ok(rep);
    }
    let mut rewritten = 0;
    tks_store::in_transaction(store, || {
        for r in &rows {
            let (mut b, ll) = lines_of(r);
            let nl: Vec<String> = ll
                .iter()
                .map(|x| {
                    m.mapping
                        .get(x)
                        .and_then(|v| v.last())
                        .cloned()
                        .unwrap_or_else(|| x.clone())
                })
                .collect();
            if nl != ll {
                b.insert("log_lines".into(), json!(nl));
                store.execute(
                    "UPDATE review_audit SET before_json=? WHERE audit_id=?",
                    &[
                        json!(tks_core::pyval::py_json_dumps(&Value::Object(b))),
                        r.get("audit_id").cloned().unwrap_or(Value::Null),
                    ],
                )?;
                rewritten += 1;
            }
        }
        store.note_log_change(&path);
        let tmp = path.with_extension("jsonl.migrating");
        let body: String = m.lines.iter().flat_map(|x| [x.as_str(), "\n"]).collect();
        std::fs::write(&tmp, body)
            .map_err(|e| Error::new(ErrorCode::Internal, format!("write registry log: {e}")))?;
        std::fs::rename(&tmp, &path)
            .map_err(|e| Error::new(ErrorCode::Internal, format!("replace registry log: {e}")))?;
        Ok(())
    })?;
    rep["review_audit_rows_rewritten"] = json!(rewritten);
    tks_engine::seed::seed(store, &ws.corpus_dir)?;
    rep["statedump_equal"] =
        json!(tks_store::statedump::canonical_json(&tks_store::statedump::logical_state(store)?) == before);
    Ok(rep)
}

/// `poc.promote` (`extract.cmd_promote`): the open staged facts whose endpoints now resolve and validate move to `facts`, through
/// the promotion gate (PG-1); one transaction. `{promoted, rejected, still_open}` plus `held` when the gate held rows.
pub fn poc_promote(store: &dyn Store, ws: &Workspace, _a: &Map<String, Value>) -> Result<Value> {
    let c = tks_store::in_transaction(store, || tks_triage::promote_in(store, Some(&ws.corpus_dir)))?;
    let mut v = json!({"promoted": c.promoted, "rejected": c.rejected, "still_open": c.still_open});
    if c.held > 0 {
        v["held"] = json!(c.held);
    }
    Ok(v)
}
