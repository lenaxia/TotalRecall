//! `tks/backlog_rerun.py`: re-run the backlog rules over their own past decisions (GQ-7, GQ-13, HY-1, HY-2), a flagged, undoable batch.
//!
//! [`candidates`]: the live entity-creating backlog decisions the CURRENT rules would decide otherwise (`task_phrase`, `owns_one_doc`,
//! `near_duplicate`, `retype`, `creation_off`); [`rerun`] retracts the ones no later live event depends on, as ONE `revert` event (op
//! `backlog.rerun`), runs the backlog again (its decisions carry `rule.rerun`) and settles; [`rerun_undo`] undoes it (op
//! `backlog.rerun.undo`): the new decisions leave no row, the retracted ones apply again through the replay's writers.

use crate::Result;
use crate::backlog::{self, NearIndex, Uses};
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::Path;
use tks_core::SortDyn;
use tks_core::pyval::{py_repr_str, truthy};
use tks_core::{Error, ErrorCode};
use tks_registry::log::{Event, read, reverted_ids};
use tks_registry::write::{RevertOpts, revert};
use tks_store::{Row, Store, row_str};
use tks_triage::TriageError;
use tks_workspace::Workspace;

pub const OP: &str = "backlog.rerun";
pub const UNDO_OP: &str = "backlog.rerun.undo";

use tks_core::error::with_details as err;

fn json_obj(r: &Row, k: &str) -> Map<String, Value> {
    row_str(r, k)
        .filter(|s| !s.is_empty())
        .and_then(|s| tks_core::json::parse_str(s).ok())
        .and_then(|v| v.as_object().cloned())
        .unwrap_or_default()
}

fn s(r: &Row, k: &str) -> String {
    row_str(r, k).unwrap_or("").to_string()
}

fn uses(store: &dyn Store, eid: &str) -> Result<Uses> {
    let mut out = Uses::new();
    for r in store.query(
        "SELECT subject, predicate, object_entity_id FROM facts WHERE subject=? OR object_entity_id=? ORDER BY fact_id",
        &[json!(eid), json!(eid)],
    )? {
        let side = if row_str(&r, "subject") == Some(eid) { "subject" } else { "object" };
        *out.entry((side.into(), s(&r, "predicate"))).or_insert(0) += 1;
    }
    for r in store.query(
        "SELECT subject_entity_id s, predicate, object_entity_id o FROM staged_facts WHERE status='open' AND \
         (subject_entity_id=? OR object_entity_id=?) ORDER BY fact_id",
        &[json!(eid), json!(eid)],
    )? {
        let side = if row_str(&r, "s") == Some(eid) {
            "subject"
        } else {
            "object"
        };
        *out.entry((side.into(), s(&r, "predicate"))).or_insert(0) += 1;
    }
    Ok(out)
}

fn rule_docs(rule: &Map<String, Value>) -> i64 {
    match rule.get("docs") {
        Some(Value::Number(n)) => n.as_i64().unwrap_or(0),
        Some(Value::String(t)) => t.trim().parse().unwrap_or(0),
        _ => 0,
    }
}

fn backlog_rule(rule: &Map<String, Value>) -> &str {
    rule.get("backlog").and_then(Value::as_str).unwrap_or("")
}

fn decisions(store: &dyn Store, filter: &str, desc: bool) -> Result<Vec<Row>> {
    store.query(
        &format!(
            "SELECT * FROM auto_decisions{filter} ORDER BY {}",
            store.dialect().decision_order(desc)
        ),
        &[],
    )
}

/// `candidates(store)`: `[(decision row, reason)]`.
#[allow(clippy::too_many_lines)] // one function in the reference
pub fn candidates(store: &dyn Store, ws: &Workspace) -> Result<Vec<(Row, String)>> {
    let pol = &ws.policies.backlog;
    let rows = decisions(store, " WHERE state='auto' AND action='new_entity'", false)?;
    let texts = if pol.task_phrase_guard {
        tks_triage::backlog::commitment_texts(store)?
    } else {
        BTreeSet::new()
    };
    let lex = tks_triage::backlog::lexicon(pol);
    let near = if pol.near_duplicate_alias {
        Some(NearIndex::new(
            &backlog::tok_forms(store)?,
            Some(&backlog::types(store)?),
        ))
    } else {
        None
    };
    let mut out: Vec<(Row, String)> = Vec::new();
    for d in &rows {
        let rule = json_obj(d, "rule_json");
        let eid = s(d, "entity_id");
        if !backlog::CREATING_RULES.contains(&backlog_rule(&rule)) || eid.is_empty() {
            continue;
        }
        let Some(et) = store.entity_type(&eid)? else {
            continue;
        };
        let members: Vec<String> = json_obj(d, "detail")
            .get("members")
            .and_then(Value::as_array)
            .filter(|m| !m.is_empty())
            .map_or_else(
                || vec![s(d, "surface")],
                |m| {
                    m.iter()
                        .map(|x| {
                            x.as_str()
                                .map_or_else(|| tks_core::pyval::py_str(x), str::to_string)
                        })
                        .collect()
                },
            );
        let u = uses(store, &eid)?;
        let ndocs = usize::try_from(rule_docs(&rule).max(0)).unwrap_or(0);
        let tg = rule
            .get("type_guess")
            .filter(|v| truthy(v))
            .and_then(Value::as_str)
            .unwrap_or("unknown")
            .to_lowercase();
        let mut why: Option<String> = None;
        if let Some(tr) = tks_triage::backlog::task_reason(&members, pol, &texts, &lex) {
            why = Some(format!("task_phrase:{tr}"));
        } else if backlog::owns_guard(&u, Some(&et), ndocs, pol).is_some() {
            why = Some("owns_one_doc".into());
        } else if let Some(n) = &near {
            let ex: BTreeSet<String> = [eid.clone()].into_iter().collect();
            let per: Vec<BTreeSet<String>> = members
                .iter()
                .filter(|m| !m.is_empty())
                .map(|m| n.matches(m, &ex))
                .collect();
            let hit: BTreeSet<String> = if !per.is_empty() && per.iter().all(|p| !p.is_empty()) {
                per.into_iter().flatten().collect()
            } else {
                BTreeSet::new()
            };
            if hit.len() == 1 {
                let other = hit.into_iter().next().unwrap_or_default();
                let ot = store.entity_type(&other)?;
                let ot_s = ot.as_deref();
                if !matches!(ot_s, Some("Person" | "Team"))
                    && (Some(et.as_str()) == ot_s || et == "Concept" || ot_s == Some("Concept"))
                {
                    why = Some(format!("near_duplicate:{other}"));
                }
            }
        }
        let creating = backlog::rule_on(pol, backlog_rule(&rule));
        if why.is_none()
            && et == "Concept"
            && pol.head_noun_type
            && creating
            && let Some(ht) = backlog::head_type(&members, &u, &tg, pol)
        {
            why = Some(if backlog::owns_guard(&u, Some(&ht), ndocs, pol).is_some() {
                "owns_one_doc".into()
            } else {
                format!("retype:{ht}")
            });
        }
        if why.is_none() && !creating {
            why = Some("creation_off".into());
        }
        if let Some(w) = why {
            out.push((d.clone(), w));
        }
    }
    let gone: BTreeSet<String> = out
        .iter()
        .filter(|(_, w)| !w.starts_with("near_duplicate:"))
        .map(|(d, _)| s(d, "entity_id"))
        .collect();
    let mut rank: HashMap<String, (i64, usize)> = HashMap::new();
    for (i, d) in rows.iter().enumerate() {
        rank.insert(s(d, "entity_id"), (-rule_docs(&json_obj(d, "rule_json")), i));
    }
    let pairs: HashMap<String, String> = out
        .iter()
        .filter_map(|(d, w)| {
            w.strip_prefix("near_duplicate:")
                .map(|o| (s(d, "entity_id"), o.to_string()))
        })
        .collect();
    let mut keep = Vec::new();
    for (d, w) in out {
        if w.starts_with("near_duplicate:") {
            let me = s(&d, "entity_id");
            let other = pairs.get(&me).cloned().unwrap_or_default();
            if gone.contains(&other) || (pairs.get(&other) == Some(&me) && rank.get(&me) < rank.get(&other)) {
                if !backlog::rule_on(pol, backlog_rule(&json_obj(&d, "rule_json"))) {
                    keep.push((d, "creation_off".to_string()));
                }
                continue;
            }
        }
        keep.push((d, w));
    }
    Ok(keep)
}

/// `dependents(store, cands)`: the live AUTOMATIC alias decisions onto an entity `cands` retracts.
pub fn dependents(store: &dyn Store, cands: &[(Row, String)]) -> Result<Vec<(Row, String)>> {
    let gone: BTreeSet<String> = cands
        .iter()
        .filter(|(d, _)| {
            row_str(d, "action") == Some("new_entity")
                && row_str(d, "entity_id").is_some_and(|x| !x.is_empty())
        })
        .map(|(d, _)| s(d, "entity_id"))
        .collect();
    let have: BTreeSet<String> = cands.iter().map(|(d, _)| s(d, "decision_id")).collect();
    if gone.is_empty() {
        return Ok(Vec::new());
    }
    let mut out = Vec::new();
    for d in decisions(
        store,
        " WHERE action='alias' AND state IN ('auto', 'auto_contradicted')",
        false,
    )? {
        let eid = s(&d, "entity_id");
        if gone.contains(&eid) && !have.contains(&s(&d, "decision_id")) {
            out.push((d, format!("target_retracted:{eid}")));
        }
    }
    Ok(out)
}

/// The live `auto_decision` events by their `decision_id`.
fn by_decision(events: &[Event]) -> HashMap<String, &Event> {
    let mut m = HashMap::new();
    for e in tks_registry::live(events) {
        if e.status() == Some("auto_decision")
            && let Some(did) = e.ev.get("decision_id").and_then(Value::as_str)
        {
            m.insert(did.to_string(), e);
        }
    }
    m
}

/// Registry event ids of one automatic decision: its `alias` / `new_entity` lines and the `auto_decision` event itself.
fn decision_lines(events: &[Event], by_did: &HashMap<String, &Event>, did: &str) -> Vec<String> {
    let Some(e) = by_did.get(did) else {
        return Vec::new();
    };
    let lines: Vec<Value> =
        e.ev.get("log_lines")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
    let mut out = tks_registry::resolve_lines(events, &lines);
    out.push(e.event_id.clone());
    out
}

/// Decision ids of `batch` a later live event outside the batch depends on.
fn blocked(events: &[Event], batch: &BTreeMap<String, Vec<String>>) -> BTreeSet<String> {
    let rv = reverted_ids(events);
    let pos: HashMap<&str, usize> = events
        .iter()
        .enumerate()
        .map(|(i, e)| (e.event_id.as_str(), i))
        .collect();
    let mut touch: HashMap<String, Vec<usize>> = HashMap::new();
    for (i, e) in events.iter().enumerate() {
        if e.is_revert() || rv.contains(&e.event_id) {
            continue;
        }
        let (r, w) = tks_registry::keys(&e.ev);
        for k in r.into_iter().chain(w) {
            touch.entry(k).or_default().push(i);
        }
    }
    let inside: BTreeSet<&str> = batch.values().flatten().map(String::as_str).collect();
    let mut out = BTreeSet::new();
    for (did, ids) in batch {
        for t in ids {
            let Some(&pt) = pos.get(t.as_str()) else {
                continue;
            };
            let (_r, wt) = tks_registry::keys(&events[pt].ev);
            let hit = wt.iter().any(|k| {
                touch.get(k).is_some_and(|is| {
                    is.iter()
                        .any(|&i| i > pt && !inside.contains(events[i].event_id.as_str()))
                })
            });
            if hit {
                out.insert(did.clone());
                break;
            }
        }
    }
    out
}

fn decision_error(e: TriageError) -> std::result::Result<String, Error> {
    match e {
        TriageError::Decision(d) => Ok(d.message),
        TriageError::Store(s) => Err(s),
    }
}

fn counter<'a>(xs: impl IntoIterator<Item = &'a str>) -> Map<String, Value> {
    let mut m: Map<String, Value> = Map::new();
    for x in xs {
        let n = m.get(x).and_then(Value::as_u64).unwrap_or(0);
        m.insert(x.to_string(), json!(n + 1));
    }
    m
}

/// `rerun(store, dry_run, limit, settle)`.
#[allow(clippy::too_many_lines)] // one function in the reference
pub fn rerun(
    store: &dyn Store,
    ws: &Workspace,
    dry_run: bool,
    limit: Option<usize>,
    settle: bool,
) -> Result<Value> {
    let log_dir: &Path = &ws.corpus_dir;
    let log = ws.registry_log();
    let mut cands = candidates(store, ws)?;
    if let Some(l) = limit.filter(|l| *l > 0) {
        cands.truncate(l);
    }
    let events = read(&log, true)?;
    let by_did = by_decision(&events);
    let deps = dependents(store, &cands)?;
    cands.extend(deps);
    let mut batch: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (d, _) in &cands {
        let did = s(d, "decision_id");
        let ls = decision_lines(&events, &by_did, &did);
        if !ls.is_empty() {
            batch.insert(did, ls);
        }
    }
    loop {
        let bad = blocked(&events, &batch);
        if bad.is_empty() {
            break;
        }
        for k in bad {
            batch.remove(&k);
        }
    }
    let mut why: BTreeMap<String, String> = BTreeMap::new();
    for (d, w) in &cands {
        let did = s(d, "decision_id");
        if batch.contains_key(&did) {
            why.insert(did, w.clone());
        }
    }
    // the reference's Counter keeps first-seen order of `why` (dict in cands order)
    let mut seen_order: Vec<&str> = Vec::new();
    for (d, w) in &cands {
        if batch.contains_key(&s(d, "decision_id")) {
            seen_order.push(w.split(':').next().unwrap_or(""));
        }
    }
    let mut rep = Map::new();
    rep.insert("candidates".into(), json!(cands.len()));
    rep.insert("retract".into(), json!(batch.len()));
    rep.insert("blocked_by_later_events".into(), json!(cands.len() - batch.len()));
    rep.insert("by_reason".into(), Value::Object(counter(seen_order)));
    rep.insert("dry_run".into(), json!(dry_run));
    if dry_run {
        let items: Vec<Value> = cands
            .iter()
            .filter(|(d, _)| batch.contains_key(&s(d, "decision_id")))
            .map(|(d, w)| json!({"decision_id": d.get("decision_id"), "surface": d.get("surface"), "entity_id": d.get("entity_id"), "reason": w}))
            .collect();
        rep.insert("items".into(), json!(items));
        return Ok(Value::Object(rep));
    }
    let rows: HashMap<String, &Row> = cands.iter().map(|(d, _)| (s(d, "decision_id"), d)).collect();
    let rank: HashMap<String, usize> = decisions(store, "", false)?
        .iter()
        .enumerate()
        .map(|(i, r)| (s(r, "decision_id"), i))
        .collect();
    let mut order: Vec<&String> = rows.keys().collect();
    order.sort_by_key_dyn(|k| rank.get(*k).copied());
    let idx = |k: &String| order.iter().position(|x| *x == k);
    let mut targets: Vec<&String> = batch.keys().collect();
    targets.sort_by_key_dyn(|k| std::cmp::Reverse(idx(k)));
    let (rid, done, refused, bl) = tks_store::in_transaction(store, || {
        let mut done: Vec<String> = Vec::new();
        let mut refused: BTreeMap<String, String> = BTreeMap::new();
        for did in targets {
            let aid = rows.get(did).map(|r| s(r, "audit_id")).unwrap_or_default();
            match tks_triage::undo_audit_unlogged(store, &aid, Some(log_dir)) {
                Ok(_) => done.push(did.clone()),
                Err(e) => {
                    let m = decision_error(e)?;
                    refused.insert(did.clone(), m.chars().take(200).collect());
                }
            }
        }
        if done.is_empty() {
            return Ok((None, done, refused, None));
        }
        let ids: Vec<String> = done.iter().flat_map(|d| batch[d].clone()).collect();
        let mut sorted_done = done.clone();
        sorted_done.sort_dyn();
        let mut named_why = Map::new();
        for d in &sorted_done {
            named_why.insert(d.clone(), json!(why.get(d)));
        }
        let mut extra = Map::new();
        extra.insert("decisions".into(), Value::Object(named_why));
        extra.insert("flagged".into(), json!(true));
        let ev = revert(
            store,
            &log,
            &ids,
            OP,
            &RevertOpts {
                reason: Some(
                    "the backlog rules changed (GQ-1..GQ-4, GQ-13); these automatic decisions are decided again under the current rules",
                ),
                force: true,
                extra: Some(extra),
                allow_revert: false,
            },
        )?;
        let marks = vec!["?"; done.len()].join(",");
        let args: Vec<Value> = done.iter().map(|d| json!(d)).collect();
        store.execute(
            &format!("UPDATE auto_decisions SET state='retracted' WHERE decision_id IN ({marks})"),
            &args,
        )?;
        let rid = ev
            .as_ref()
            .and_then(|m| m.get("event_id"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let mut tag = Map::new();
        tag.insert("rerun".into(), json!(rid));
        let bl = backlog::run(store, ws, None, Some(&tag))?;
        Ok((Some(rid), done, refused, Some(bl)))
    })?;
    let Some(rid) = rid else {
        rep.insert("retracted".into(), json!(0));
        rep.insert("refused".into(), json!(refused.len()));
        return Ok(Value::Object(rep));
    };
    let rounds = if settle {
        crate::settle::settle(store, ws, 10)?
    } else {
        Vec::new()
    };
    let bl = bl.unwrap_or_default();
    rep.insert("event_id".into(), json!(rid));
    rep.insert("retracted".into(), json!(done.len()));
    rep.insert("refused".into(), json!(refused.len()));
    rep.insert("refused_items".into(), json!(refused));
    rep.insert("redecided".into(), json!(bl.applied.len()));
    rep.insert(
        "redecided_by_rule".into(),
        Value::Object(counter(bl.applied.iter().map(|a| a.rule))),
    );
    rep.insert(
        "settle_rounds".into(),
        json!(
            rounds
                .iter()
                .map(crate::settle::Round::to_value)
                .collect::<Vec<_>>()
        ),
    );
    Ok(Value::Object(rep))
}

/// `rerun_undo(store, event_id)`.
#[allow(clippy::too_many_lines)] // one function in the reference
pub fn rerun_undo(store: &dyn Store, ws: &Workspace, event_id: &str) -> Result<Value> {
    let log_dir: &Path = &ws.corpus_dir;
    let log = ws.registry_log();
    let events = read(&log, true)?;
    let e = tks_registry::by_id(&events).get(event_id).copied();
    let Some(e) = e.filter(|e| e.is_revert() && e.ev.get("op").and_then(Value::as_str) == Some(OP)) else {
        return Err(err(
            ErrorCode::NotFound,
            format!("no backlog rerun event {}", py_repr_str(event_id)),
            json!({"event_id": event_id}),
        ));
    };
    if reverted_ids(&events).contains(event_id) {
        return Err(err(
            ErrorCode::InvalidRequest,
            format!("rerun {event_id} is already undone"),
            json!({"event_id": event_id}),
        ));
    }
    let mut olds: Vec<String> =
        e.ev.get("decisions")
            .and_then(Value::as_object)
            .map(|m| m.keys().cloned().collect())
            .unwrap_or_default();
    olds.sort_dyn();
    let (n_new, eff) = tks_store::in_transaction(store, || {
        let new: Vec<Row> = decisions(store, "", true)?
            .into_iter()
            .filter(|r| json_obj(r, "rule_json").get("rerun").and_then(Value::as_str) == Some(event_id))
            .collect();
        if new
            .iter()
            .any(|r| !matches!(row_str(r, "state"), Some("auto" | "auto_contradicted")))
        {
            return Err(err(
                ErrorCode::UndoBlocked,
                "a decision of this rerun was confirmed or reverted since; handle it first",
                json!({"event_id": event_id}),
            ));
        }
        let by_did = by_decision(&events);
        let mut new_ids: Vec<String> = Vec::new();
        for r in &new {
            new_ids.extend(decision_lines(&events, &by_did, &s(r, "decision_id")));
            if let Err(x) = tks_triage::undo_audit_unlogged(store, &s(r, "audit_id"), Some(log_dir)) {
                let m = decision_error(x)?;
                return Err(err(
                    ErrorCode::UndoBlocked,
                    format!("{}: {m}", py_repr_str(&s(r, "surface"))),
                    json!({"decision_id": r.get("decision_id")}),
                ));
            }
        }
        if !new.is_empty() {
            let marks = vec!["?"; new.len()].join(",");
            let args: Vec<Value> = new.iter().map(|r| json!(s(r, "decision_id"))).collect();
            store.execute(
                &format!("DELETE FROM auto_decisions WHERE decision_id IN ({marks})"),
                &args,
            )?;
        }
        let named: BTreeSet<&str> =
            e.ev.get("reverts")
                .and_then(Value::as_array)
                .map(|a| a.iter().filter_map(Value::as_str).collect())
                .unwrap_or_default();
        let lines: Vec<&Event> = events
            .iter()
            .filter(|x| named.contains(x.event_id.as_str()))
            .collect();
        for x in &lines {
            let st = x.status().unwrap_or("");
            let eid = x.ev.get("entity_id").and_then(Value::as_str).unwrap_or("");
            if st == "new_entity" && store.entity_type(eid)?.is_some() {
                return Err(err(
                    ErrorCode::UndoBlocked,
                    format!(
                        "entity {} exists again; undo what made it first",
                        py_repr_str(eid)
                    ),
                    json!({"event_id": x.event_id}),
                ));
            }
            let surf = x.ev.get("surface").and_then(Value::as_str).unwrap_or("");
            if (st == "alias" || st == "new_entity") && store.resolve_entity(surf)?.is_some() {
                return Err(err(
                    ErrorCode::UndoBlocked,
                    format!("{} is bound again; undo what bound it first", py_repr_str(surf)),
                    json!({"event_id": x.event_id}),
                ));
            }
        }
        let mut ids = new_ids;
        ids.push(event_id.to_string());
        let mut extra = Map::new();
        extra.insert("flagged".into(), json!(true));
        revert(
            store,
            &log,
            &ids,
            UNDO_OP,
            &RevertOpts {
                reason: Some(&format!("undo of backlog rerun {event_id}")),
                force: true,
                extra: Some(extra),
                allow_revert: true,
            },
        )?;
        for x in &lines {
            let line = i64::try_from(x.lineno).unwrap_or(0);
            tks_engine::seed::replay_at(store, &Value::Object(x.ev.clone()), &x.raw, line)?;
        }
        if !olds.is_empty() {
            let marks = vec!["?"; olds.len()].join(",");
            let args: Vec<Value> = olds.iter().map(|d| json!(d)).collect();
            store.execute(
                &format!("UPDATE auto_decisions SET state='auto' WHERE decision_id IN ({marks})"),
                &args,
            )?;
            let aids = store.query(
                &format!(
                    "SELECT audit_id FROM auto_decisions WHERE decision_id IN ({marks}) ORDER BY decision_id"
                ),
                &args,
            )?;
            for r in aids {
                if let Some(a) = row_str(&r, "audit_id").filter(|a| !a.is_empty()) {
                    store.execute(
                        "UPDATE review_audit SET undone_at=NULL WHERE audit_id=?",
                        &[json!(a)],
                    )?;
                }
            }
        }
        let eff = tks_triage::post_apply_in(store, Some(log_dir))?;
        Ok((new.len(), eff))
    })?;
    let n = |k: &str| eff.get(k).and_then(Value::as_array).map_or(0, Vec::len);
    Ok(
        json!({"event_id": event_id, "undone_new": n_new, "restored": olds.len(), "promoted": n("promoted"), "bound": n("bound")}),
    )
}
