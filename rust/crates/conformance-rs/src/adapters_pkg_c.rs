//! R-1 port package (c) adapters: the conformance functions package c ports.
//! Registered FIRST in `adapters::lookup`, so an entry here replaces an M7 adapter of the same function id. Same fixed signature as the
//! other adapter files; only package c edits this file.

use serde_json::{Map, Value, json};
use std::collections::BTreeMap;
use tks_core::{ErrorCode, Fault, FaultKind};
use tks_engine::facade::{FacadeError, Tks};
use tks_registry::events::Known;
use tks_registry::log::{parse, read, reverted_ids};
use tks_workspace::Workspace;

pub type Adapter = fn(&Value) -> Result<Value, Fault>;

/// `(function id, adapter)` of every function of this file.
pub const ADAPTERS: &[(&str, Adapter)] = &[
    ("promote_gate.reasons", promote_gate_reasons),
    ("review_bound.texts", review_bound_texts),
    ("review_pack.answer_of", review_pack_answer_of),
    ("registry_log.parse", registry_log_parse),
    ("registry.live", registry_live),
    ("registry.dependents", registry_dependents),
    ("registry.migrate", registry_migrate),
    ("registry.scenario", registry_scenario),
    ("backlog.shape", backlog_shape),
    ("backlog.classify", backlog_classify),
    ("backlog.run_undo", backlog_run_undo),
];

#[must_use]
pub fn lookup(function: &str) -> Option<Adapter> {
    ADAPTERS.iter().find(|(f, _)| *f == function).map(|(_, a)| *a)
}

fn other(e: impl std::fmt::Display) -> Fault {
    Fault::new(FaultKind::Other, e.to_string())
}

/// A `TksError` of the reference: the conformance kind is its code, the message `CODE: text`.
fn tks_err(e: &tks_core::Error) -> Fault {
    Fault::code(e.code, format!("{}: {}", e.code.as_str(), e.message))
}

fn opt_str(v: &Value) -> Option<&str> {
    v.as_str()
}

fn promote_gate_reasons(i: &Value) -> Result<Value, Fault> {
    let rs: Vec<Option<&str>> = i["reasons"]
        .as_array()
        .ok_or_else(|| Fault::invalid_type("reasons must be a list"))?
        .iter()
        .map(opt_str)
        .collect();
    let held: Vec<bool> = rs.iter().map(|r| tks_triage::promote_gate::is_held(*r)).collect();
    let check: Vec<Option<String>> = rs
        .iter()
        .map(|r| tks_triage::promote_gate::check_name(*r))
        .collect();
    Ok(
        json!({"held": held, "check": check, "summary": tks_triage::promote_gate::summary(rs.iter().copied())}),
    )
}

#[allow(clippy::unnecessary_wraps)] // the fixed adapter signature
fn review_bound_texts(i: &Value) -> Result<Value, Fault> {
    let effect = i.get("effect").map(tks_review::bound::effect_text);
    let confirm = i.get("confirm").map(tks_review::bound::confirm_text);
    Ok(json!({"effect": effect, "confirm": confirm}))
}

fn review_pack_answer_of(i: &Value) -> Result<Value, Fault> {
    let key = i["key"]
        .as_str()
        .ok_or_else(|| Fault::invalid_type("key must be a string"))?;
    tks_review::pack::answer_of(&i["question"], key, i.get("text").and_then(Value::as_str))
        .map_err(Fault::invalid_value)
}

/// `_reg_lines`: a line given as an object is `json.dumps` of it.
fn reg_lines(i: &Value) -> Vec<String> {
    i["lines"]
        .as_array()
        .map_or(&[][..], Vec::as_slice)
        .iter()
        .map(|x| {
            x.as_str()
                .map_or_else(|| tks_core::pyval::py_json_dumps(x), str::to_string)
        })
        .collect()
}

fn registry_log_parse(i: &Value) -> Result<Value, Fault> {
    let lines = reg_lines(i);
    let strict = i.get("strict").and_then(Value::as_bool).unwrap_or(true);
    let evs = parse(lines.iter().map(String::as_str), strict).map_err(|e| tks_err(&e))?;
    Ok(Value::Array(
        evs.iter()
            .map(|e| json!({"event_id": e.event_id, "status": e.ev.get("status"), "line": e.lineno}))
            .collect(),
    ))
}

fn parsed(i: &Value) -> Result<Vec<tks_registry::Event>, Fault> {
    let lines = reg_lines(i);
    parse(lines.iter().map(String::as_str), true).map_err(|e| tks_err(&e))
}

fn registry_live(i: &Value) -> Result<Value, Fault> {
    let evs = parsed(i)?;
    let live: Vec<&str> = tks_registry::live(&evs)
        .iter()
        .map(|e| e.event_id.as_str())
        .collect();
    Ok(json!({"live": live, "reverted": reverted_ids(&evs)}))
}

fn registry_dependents(i: &Value) -> Result<Value, Fault> {
    let evs = parsed(i)?;
    let ids: Vec<String> = i["ids"]
        .as_array()
        .map_or(&[][..], Vec::as_slice)
        .iter()
        .filter_map(|x| x.as_str().map(str::to_string))
        .collect();
    let blocked: Vec<Value> = tks_registry::dependents(&evs, &ids)
        .iter()
        .map(|d| json!([d.later.event_id, d.target, d.key]))
        .collect();
    Ok(json!({"blocked": blocked}))
}

fn registry_migrate(i: &Value) -> Result<Value, Fault> {
    let lines = reg_lines(i);
    let before: Vec<String> = parse(lines.iter().map(String::as_str), true)
        .map_err(|e| tks_err(&e))?
        .into_iter()
        .map(|e| e.event_id)
        .collect();
    let mut known = BTreeMap::new();
    if let Some(m) = i.get("known").and_then(Value::as_object) {
        for (raw, k) in m {
            known.insert(
                raw.clone(),
                Known {
                    actor: k.get("actor").and_then(Value::as_str).map(str::to_string),
                    decided_at: k.get("decided_at").cloned(),
                },
            );
        }
    }
    let m = tks_registry::events::migrate(&lines, &known).map_err(|e| tks_err(&e))?;
    let again = tks_registry::events::migrate(&m.lines, &BTreeMap::new()).map_err(|e| tks_err(&e))?;
    let objs: Vec<Value> = m
        .lines
        .iter()
        .map(|x| tks_core::json::parse_str(x).map_err(other))
        .collect::<Result<_, _>>()?;
    let ids: Vec<&Value> = objs.iter().map(|o| &o["event_id"]).collect();
    Ok(json!({
        "ids_kept": ids.iter().map(|v| v.as_str().unwrap_or("")).eq(before.iter().map(String::as_str)) && ids.len() == before.len(),
        "report": m.report.to_value(),
        "idempotent": again.lines == m.lines && again.report.migrated == 0,
        "actors": objs.iter().map(|o| o["actor"].clone()).collect::<Vec<_>>(),
        "times": objs.iter().map(|o| o["decided_at"].clone()).collect::<Vec<_>>(),
    }))
}

fn io(e: &std::io::Error) -> Fault {
    other(e)
}

fn new_ws(dir: &std::path::Path, seed: &Value) -> Result<Workspace, Fault> {
    let ws =
        Workspace::create(dir, Some("registry"), None, None, false, Some(seed)).map_err(|e| other(&e))?;
    std::fs::write(ws.manifest_path(), "{}").map_err(|e| io(&e))?;
    Ok(ws)
}

fn state_text(store: &dyn tks_store::Store) -> Result<String, Fault> {
    let st = tks_store::statedump::logical_state(store).map_err(|e| other(&e))?;
    Ok(tks_store::statedump::canonical_json(&st))
}

/// A facade failure the reference raises as `TksError` (a spec code) -> its code; anything else stops the case.
fn facade_code(e: &FacadeError) -> Result<String, Fault> {
    match ErrorCode::parse(&e.kind) {
        Some(c) => Ok(c.as_str().to_string()),
        None => Err(Fault::new(FaultKind::Other, format!("{}: {}", e.kind, e.message))),
    }
}

fn s<'a>(st: &'a Value, k: &str) -> &'a str {
    st.get(k).and_then(Value::as_str).unwrap_or("")
}

fn args(pairs: &[(&str, Value)]) -> Map<String, Value> {
    pairs.iter().map(|(k, v)| ((*k).to_string(), v.clone())).collect()
}

/// `registry.scenario`: registry operations on a fresh workspace (`seed`) in order. Per step: ok, the error code, and whether the
/// live state equals a fresh replay of seed + log.
fn registry_scenario(i: &Value) -> Result<Value, Fault> {
    let seed = &i["seed"];
    let dir = tempfile::tempdir().map_err(|e| io(&e))?;
    let ws = new_ws(dir.path(), seed)?;
    let mut kb = Tks::open(ws.clone(), false).map_err(|e| other(&e.message))?;
    let log = ws.registry_log();
    let count = || read(&log, true).map(|v| v.len()).map_err(|e| tks_err(&e));
    let replay_equal = |kb: &Tks| -> Result<bool, Fault> {
        let d2 = tempfile::tempdir().map_err(|e| io(&e))?;
        let ws2 = new_ws(d2.path(), seed)?;
        if log.exists() {
            std::fs::copy(&log, ws2.registry_log()).map_err(|e| io(&e))?;
        }
        let k2 = Tks::open(ws2, false).map_err(|e| other(&e.message))?;
        Ok(state_text(&k2.store)? == state_text(&kb.store)?)
    };
    let mut out = Vec::new();
    let mut made: Vec<Option<String>> = Vec::new();
    for st in i["steps"].as_array().map_or(&[][..], Vec::as_slice) {
        let n0 = count()?;
        let core = |r: Result<Value, tks_core::Error>| r.map(|_| ()).map_err(|e| e.code.as_str().to_string());
        let fac = |r: Result<Value, FacadeError>| -> Result<Result<(), String>, Fault> {
            match r {
                Ok(_) => Ok(Ok(())),
                Err(e) => facade_code(&e).map(Err),
            }
        };
        let reason = |d: &str| json!(st.get("reason").and_then(Value::as_str).unwrap_or(d));
        let res: Result<(), String> = match s(st, "op") {
            "resolve" => fac(kb.resolve_clarification(s(st, "surface"), s(st, "answer"), None))?,
            "retype" => fac(kb.retype_entity(s(st, "entity_id"), s(st, "type"), None))?,
            "dismiss" => fac(kb.correct(
                s(st, "claim_key"),
                st.get("reason").and_then(Value::as_str).unwrap_or("wrong"),
                None,
            ))?,
            "split" => core(tks_review::ops::entities_split(
                &kb.store,
                &kb.ws,
                &args(&[
                    ("entity_id", st["from"].clone()),
                    ("new_entity_id", st["new_id"].clone()),
                    ("name", st["name"].clone()),
                    ("type", st["type"].clone()),
                    ("aliases", st["aliases"].clone()),
                    ("reason", reason("two things")),
                ]),
            )),
            "alias_remove" => core(tks_review::ops::entities_alias_remove(
                &kb.store,
                &kb.ws,
                &args(&[
                    ("entity_id", st["entity_id"].clone()),
                    ("aliases", st["aliases"].clone()),
                    ("reason", reason("unspecific")),
                ]),
            )),
            "restore" => core(tks_review::ops::facts_restore(
                &kb.store,
                &kb.ws,
                &args(&[("claim_key", st["claim_key"].clone())]),
            )),
            "undo" => {
                let k = st["step"]
                    .as_u64()
                    .and_then(|k| usize::try_from(k).ok())
                    .unwrap_or(usize::MAX);
                let id = made
                    .get(k)
                    .ok_or_else(|| Fault::new(FaultKind::Other, "IndexError: list index out of range"))?
                    .clone();
                // registry_undo(None): NOT_FOUND for the event id None
                core(tks_review::ops::undo_event(
                    &kb.store,
                    &kb.ws,
                    id.as_deref().unwrap_or("None"),
                    false,
                ))
            }
            op => return Err(Fault::new(FaultKind::Other, format!("KeyError: {op:?}"))),
        };
        let evs = read(&log, true).map_err(|e| tks_err(&e))?;
        made.push((evs.len() > n0).then(|| evs[evs.len() - 1].event_id.clone()));
        let err = res.err();
        out.push(json!({"ok": err.is_none(), "error": err, "replay_equal": replay_equal(&kb)?}));
    }
    let evs = read(&log, true).map_err(|e| tks_err(&e))?;
    let status = |e: &tks_registry::Event| e.ev.get("status").cloned().unwrap_or(Value::Null);
    let live: Vec<Value> = tks_registry::live(&evs).into_iter().map(status).collect();
    let _ = &mut kb;
    Ok(json!({"steps": out, "log": evs.iter().map(status).collect::<Vec<_>>(), "live": live}))
}

#[allow(clippy::unnecessary_wraps)] // the fixed adapter signature
fn backlog_shape(i: &Value) -> Result<Value, Fault> {
    use tks_review::backlog as b;
    let s = i["surface"].as_str().unwrap_or("");
    let pol = tks_workspace::BacklogPolicy::default();
    Ok(
        json!({"descriptive": b::descriptive(s, &pol), "named_phrase": b::named_phrase(s), "identifier": b::identifier(s, &pol),
              "short_acronym": b::short_acronym(s, &pol), "name_list": b::name_list(s), "common_word": b::common_word(s),
              "variant_key": b::variant_key(s)}),
    )
}

/// `_bl_rules_on(_kb_build(i))`: the knowledge base of the case, with the entity-creating backlog rules on (they are off by
/// default, GQ-13). The workspace carries the policies; its corpus is the one `kb_build` wrote.
fn bl_kb(i: &Value) -> Result<(tempfile::TempDir, tks_store::SqliteStore, Workspace), Fault> {
    let (tmp, store, _) = crate::adapters_kr::kb_build(i)?;
    let mut pol = tks_workspace::WorkspacePolicies::default();
    pol.backlog.descriptive_concept = true;
    pol.backlog.work_item_concept = true;
    pol.backlog.typed_name = true;
    pol.backlog.identifier_concept = true;
    let ws =
        Workspace::create(tmp.path(), Some("backlog"), Some(pol), None, true, None).map_err(|e| other(&e))?;
    Ok((tmp, store, ws))
}

fn backlog_classify(i: &Value) -> Result<Value, Fault> {
    let (_tmp, store, ws) = bl_kb(i)?;
    let st = tks_review::bound::analyze(&store, &ws).map_err(|e| other(&e))?;
    let c = tks_review::backlog::context(&store, &ws).map_err(|e| other(&e))?;
    let mut out: Vec<Value> = Vec::new();
    for g in &st.groups {
        out.push(
            match tks_review::backlog::classify(&store, &ws, &st, g, &c).map_err(|e| other(&e))? {
                tks_review::backlog::Verdict::Decide { rule, ty, .. } => json!([g.head, "decide", rule, ty]),
                tks_review::backlog::Verdict::Skip(why) => json!([g.head, "skip", why]),
            },
        );
    }
    out.sort_by_key(|v| {
        v.as_array().map(|a| {
            a.iter()
                .map(|x| x.as_str().unwrap_or("").to_string())
                .collect::<Vec<_>>()
        })
    });
    Ok(json!({"groups": out}))
}

fn backlog_run_undo(i: &Value) -> Result<Value, Fault> {
    use tks_store::Store as _;
    let (_tmp, store, ws) = bl_kb(i)?;
    let q = |sql: &str| store.query(sql, &[]).map_err(|e| other(&e));
    let snap = || -> Result<String, Fault> {
        Ok(tks_core::ids::canonical_json(&json!({
            "facts": q("SELECT fact_id FROM facts ORDER BY fact_id")?,
            "staged": q("SELECT fact_id, status, reject_reason FROM staged_facts ORDER BY fact_id")?,
            "commitments": q("SELECT rec_id, owner_entity_id, subject_entity_id FROM commitments ORDER BY rec_id")?,
            "entities": q("SELECT entity_id, type_id FROM entities ORDER BY entity_id")?,
            "aliases": q("SELECT entity_id, alias FROM entity_aliases ORDER BY entity_id, alias")?,
            "clarifications": q("SELECT surface, status FROM clarifications ORDER BY surface")?,
        })))
    };
    let before = snap()?;
    let rep = tks_review::backlog::run(&store, &ws, None, None).map_err(|e| other(&e))?;
    let mut states: BTreeMap<String, i64> = BTreeMap::new();
    for r in q("SELECT state FROM auto_decisions ORDER BY decision_id")? {
        *states
            .entry(r["state"].as_str().unwrap_or("").to_string())
            .or_insert(0) += 1;
    }
    let had: std::collections::BTreeSet<String> = i["commitments"]
        .as_array()
        .map_or(&[][..], Vec::as_slice)
        .iter()
        .filter(|r| {
            r.get("owner_entity_id").is_some_and(tks_core::pyval::truthy)
                || r.get("subject_entity_id").is_some_and(tks_core::pyval::truthy)
        })
        .filter_map(|r| r["rec_id"].as_str().map(str::to_string))
        .collect();
    let bound: std::collections::BTreeSet<String> = q("SELECT rec_id FROM commitments WHERE (subject_entity_id IS NOT NULL AND subject_surface IS NOT NULL) \
         OR (owner_entity_id IS NOT NULL AND owner_surface IS NOT NULL) ORDER BY rec_id")?
    .iter()
    .filter_map(|r| r["rec_id"].as_str().map(str::to_string))
    .filter(|x| !had.contains(x))
    .collect();
    let n1 =
        |sql: &str| -> Result<i64, Fault> { Ok(q(sql)?.first().and_then(|r| r["n"].as_i64()).unwrap_or(0)) };
    let promoted = n1("SELECT COUNT(*) n FROM staged_facts WHERE status='promoted'")?;
    let n = rep.applied.len();
    tks_triage::undo_last(&store, n, Some(&ws.corpus_dir)).map_err(|e| other(&e))?;
    let after = snap()?;
    let reverted = n1("SELECT COUNT(*) n FROM auto_decisions WHERE state='reverted'")?;
    let again = tks_review::backlog::run(&store, &ws, None, None)
        .map_err(|e| other(&e))?
        .applied
        .len();
    Ok(
        json!({"decided": n, "states": states, "bound_records": bound, "promoted": promoted, "after_undo_equal": before == after,
              "reverted": reverted, "second_run": again}),
    )
}
