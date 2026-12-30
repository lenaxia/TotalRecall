//! Deciding: `decide` (one answer applied to a whole group), the audit row, the registry log, `undo_*`.

use crate::error::{DecisionError, Result, TriageError};
use crate::promote::post_apply_in;
use crate::text::distinct;
use crate::text::{answer_text, canon_type, cid_of, key_of, slug_ok};
use crate::util::{actor as default_actor, log_lines, revert_log_lines, unique_id};
use serde_json::{Map, Value, json};
use std::collections::BTreeSet;
use std::path::Path;
use tks_core::CollectBTree;
use tks_core::pyval::{py_json_dumps, py_repr, py_repr_str, py_str, truthy};
use tks_store::{Row, Store, row_str};

/// The keyword arguments of the reference's `decide`.
#[derive(Debug, Clone)]
pub struct DecideOpts<'a> {
    pub source: &'a str,
    pub actor: Option<&'a str>,
    /// Registry log directory (the workspace's `corpus_dir` when the caller has a workspace).
    pub log_dir: Option<&'a Path>,
    pub type_guess: Option<&'a str>,
    pub dry_run: bool,
    /// `auto` (autopromote only): the clarification status becomes `auto` instead of alias / `new_entity`.
    pub auto: bool,
}

impl Default for DecideOpts<'_> {
    fn default() -> Self {
        Self {
            source: "apply",
            actor: None,
            log_dir: None,
            type_guess: None,
            dry_run: false,
            auto: false,
        }
    }
}

type Dres<T> = std::result::Result<T, TriageError>;

fn derr<T>(msg: impl Into<String>) -> Dres<T> {
    Err(DecisionError::new(msg).into())
}

fn repr(s: &str) -> String {
    py_repr_str(s)
}

fn text(r: &Row, k: &str) -> String {
    row_str(r, k).unwrap_or_default().to_string()
}

fn str_of<'a>(d: &'a Value, k: &str) -> Option<&'a str> {
    d.get(k).and_then(Value::as_str)
}

/// The plan of one decision (`_plan`).
struct Plan {
    action: String,
    entity_id: Option<String>,
    /// PC-1 `people`: the existing people the surface names, each of them
    people: Vec<String>,
    ty: Option<String>,
    definition: Option<Value>,
    name: Option<String>,
    extra_aliases: Vec<String>,
    external_ref: Option<Value>,
}

/// PC-1: the people of a `people` decision (two or more different existing Persons) and the conflicts of the forms bound to anyone else.
fn plan_people(
    store: &dyn Store,
    d: &Value,
    bound: &[(&String, String)],
) -> Dres<(Vec<String>, Vec<String>)> {
    let ids: Vec<String> = d
        .get("entity_ids")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(py_str)
        .collect();
    let joined = crate::people::answer_of(&ids);
    let Some(ids) = joined
        .strip_prefix(crate::people::PREFIX)
        .and_then(crate::people::parse_ids)
    else {
        return derr("people: name two or more different people (people:<id>+<id>)");
    };
    for e in &ids {
        match store.entity_type(e)?.as_deref() {
            None => return derr(format!("unknown entity {}", repr(e))),
            Some("Person") => {}
            Some(t) => return derr(format!("people: {} is a {t}, not a Person", repr(e))),
        }
    }
    let conflicts = bound
        .iter()
        .filter(|(_, e)| !ids.contains(e))
        .map(|(f, e)| {
            format!(
                "{} is already bound to {}, not one of {}",
                repr(f),
                repr(e),
                repr(&ids.join("+"))
            )
        })
        .collect();
    Ok((ids, conflicts))
}

#[allow(clippy::too_many_lines)] // one arm per action
fn plan(store: &dyn Store, forms: &[String], d: &Value, type_guess: Option<&str>) -> Dres<Plan> {
    let act = d.get("action").map_or_else(|| "None".to_string(), py_str);
    let mut p = Plan {
        action: act.clone(),
        entity_id: None,
        people: Vec::new(),
        ty: None,
        definition: None,
        name: None,
        extra_aliases: Vec::new(),
        external_ref: None,
    };
    if act == "skip" {
        return Ok(p);
    }
    let mut conflicts: Vec<String> = Vec::new();
    let mut bound: Vec<(&String, String)> = Vec::new();
    for f in forms {
        if let Some(e) = store.resolve_entity(f)? {
            bound.push((f, e));
        }
    }
    match act.as_str() {
        "noise" => {
            for (f, e) in &bound {
                conflicts.push(format!(
                    "{} is already bound to {}; noise would hide it",
                    repr(f),
                    repr(e)
                ));
            }
        }
        "alias" => {
            let eid = str_of(d, "entity_id").unwrap_or_default().to_string();
            if store.entity_type(&eid)?.is_none() {
                return derr(format!("unknown entity {}", repr(&eid)));
            }
            for (f, e) in &bound {
                if *e != eid {
                    conflicts.push(format!(
                        "{} is already bound to {}, not {}",
                        repr(f),
                        repr(e),
                        repr(&eid)
                    ));
                }
            }
            p.entity_id = Some(eid);
            p.external_ref = d.get("external_ref").filter(|v| !v.is_null()).cloned();
        }
        "new" | "merge" => {
            let mut d = d.clone();
            if act == "merge" {
                if forms.len() < 2 {
                    return derr("merge needs a group with at least 2 variants");
                }
                d["type"] = json!(canon_type(type_guess).unwrap_or_else(|| "Concept".to_string()));
                d["entity_id"] = json!(unique_id(store, &forms[0])?);
            }
            let typ = canon_type(str_of(&d, "type"));
            let eid = str_of(&d, "entity_id").unwrap_or_default().to_string();
            let Some(typ) = typ else {
                return derr(format!(
                    "unknown type {}",
                    d.get("type").map_or_else(|| "None".to_string(), py_repr)
                ));
            };
            if !slug_ok(&eid) {
                return derr(format!("bad entity id {}", repr(&eid)));
            }
            if store.entity_type(&eid)?.is_some() || store.resolve_entity(&eid)?.is_some() {
                conflicts.push(format!(
                    "entity id {} already exists (use alias:{eid} to bind to it)",
                    repr(&eid)
                ));
            }
            for (f, e) in &bound {
                conflicts.push(format!("{} is already bound to {}", repr(f), repr(e)));
            }
            p.entity_id = Some(eid);
            p.ty = Some(typ);
            p.definition = d.get("definition").filter(|v| truthy(v)).cloned();
            p.name = Some(
                str_of(&d, "name")
                    .filter(|n| !n.is_empty())
                    .map_or_else(|| forms[0].clone(), str::to_string),
            );
            p.extra_aliases = d
                .get("extra_aliases")
                .and_then(Value::as_array)
                .map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect())
                .unwrap_or_default();
            p.external_ref = d.get("external_ref").filter(|v| !v.is_null()).cloned();
        }
        "people" => {
            let (ids, c) = plan_people(store, d, &bound)?;
            conflicts.extend(c);
            p.people = ids;
        }
        other => return derr(format!("unknown action {}", repr(other))),
    }
    if conflicts.is_empty() {
        Ok(p)
    } else {
        Err(DecisionError::with_conflicts(conflicts.join("; "), conflicts).into())
    }
}

/// Insert a `review_audit` row; returns its audit id.
#[allow(clippy::too_many_arguments)]
pub fn insert_audit(
    store: &dyn Store,
    source: &str,
    action: &str,
    forms: &[String],
    answer: &str,
    before: &Value,
    actor: &str,
) -> Result<String> {
    let seq = store
        .query("SELECT COALESCE(MAX(seq),0) m FROM review_audit", &[])?
        .first()
        .and_then(|r| r.get("m"))
        .and_then(Value::as_i64)
        .unwrap_or(0)
        + 1;
    let now = store.now_iso();
    let forms_v = json!(forms);
    tks_core::failpoint::hit("triage.insert_audit")?;
    let aid = audit_id_for(seq, source, action, answer, forms)?;
    store.execute(
        "INSERT INTO review_audit (audit_id, seq, created_at, actor, source, action, surfaces_json, answer, before_json, \
         effects_json, undone_at) VALUES (?,?,?,?,?,?,?,?,?,NULL,NULL)",
        &[
            json!(aid),
            json!(seq),
            json!(now),
            json!(actor),
            json!(source),
            json!(action),
            json!(py_json_dumps(&forms_v)),
            json!(answer),
            json!(py_json_dumps(before)),
        ],
    )?;
    Ok(aid)
}

/// `a2-<24 hex>`: the hash of the canonical content of a review decision and its sequence number in `review_audit` (D90). No
/// clock, no pid: the same history gives the same ids on every run. Ids made before D90 (16 hex characters) stay as they are.
pub fn audit_id_for(seq: i64, source: &str, action: &str, answer: &str, forms: &[String]) -> Result<String> {
    use tks_core::ids::{Part, stable_id};
    let forms_v = json!(forms);
    let forms_json = py_json_dumps(&forms_v);
    stable_id(
        "a2",
        &[
            Part::Int(i128::from(seq)),
            Part::Str(source),
            Part::Str(action),
            Part::Str(answer),
            Part::Str(&forms_json),
        ],
        24,
    )
    .map_err(|f| tks_core::Error::new(tks_core::ErrorCode::Internal, f.message))
}

/// Append one registry event and remember its line in the audit row, so undoing that decision removes it.
pub fn append_log_event(
    store: &dyn Store,
    audit_id: &str,
    event: &Value,
    log_dir: Option<&Path>,
) -> Result<String> {
    let line = log_lines(log_dir, std::slice::from_ref(event), Some(store))?
        .into_iter()
        .next()
        .unwrap_or_default();
    let rows = store.query(
        "SELECT before_json FROM review_audit WHERE audit_id=?",
        &[json!(audit_id)],
    )?;
    if let Some(r) = rows.first() {
        let mut before: Value = tks_core::json::parse_str(row_str(r, "before_json").unwrap_or("{}"))
            .unwrap_or_else(|_| json!({}));
        if let Some(m) = before.as_object_mut() {
            let ll = m.entry("log_lines").or_insert_with(|| json!([]));
            if let Some(a) = ll.as_array_mut() {
                a.push(json!(line));
            }
        }
        store.execute(
            "UPDATE review_audit SET before_json=? WHERE audit_id=?",
            &[json!(py_json_dumps(&before)), json!(audit_id)],
        )?;
    }
    Ok(line)
}

fn ref_events(r: &Value) -> Value {
    ref_event(r)
}

/// `lookups.ref_event`: the fields of an external ref that a registry-log event keeps (`source`, `id`, `url`, `as_of`, `name`,
/// `attrs`; none that is null). Moved here from tks-lookups (sources-prune SP-2): decisions still record the external refs an
/// answer names.
#[must_use]
pub fn ref_event(r: &Value) -> Value {
    let mut out = Map::new();
    for k in ["source", "id", "url", "as_of", "name", "attrs"] {
        if let Some(v) = r.get(k).filter(|v| !v.is_null()) {
            out.insert(k.into(), v.clone());
        }
    }
    Value::Object(out)
}

/// SG-3: the `review_audit` action of an automatic close (`tks-review` `autoclose`): only clarification rows change, and its undo
/// restores only them.
pub const CLOSE_ACTION: &str = "close";

/// `provenance.WATCHED`: the attributes of an external record whose change is drift.
const WATCHED: [&str; 4] = ["manager_id", "team", "org_head", "level"];

/// `provenance.snapshot`: the snapshot text of a record (`None` for an empty record): the watched attributes it carries, sorted.
/// Moved here from tks-sources (sources-prune SP-2).
fn snapshot(record: Option<&Value>) -> Option<String> {
    let rec = record.filter(|r| r.as_object().is_some_and(|o| !o.is_empty()))?;
    let attrs = rec.get("attributes").and_then(Value::as_object);
    let picked: Map<String, Value> = WATCHED
        .iter()
        .filter_map(|k| {
            attrs
                .and_then(|a| a.get(*k))
                .map(|v| ((*k).to_string(), v.clone()))
        })
        .collect();
    Some(tks_core::pyval::py_json_dumps_sorted(&Value::Object(picked)))
}

/// `lookups.record_refs`: write `entity_external_refs` rows; returns `[[entity, source, ext_id]]`.
fn record_refs(store: &dyn Store, entity_id: &str, refs: &[Value]) -> Result<Vec<Value>> {
    let mut added = Vec::new();
    for r in refs {
        let source = r.get("source").filter(|v| truthy(v));
        let id = r.get("id").filter(|v| truthy(v));
        let (Some(source), Some(id)) = (source, id) else {
            continue;
        };
        let (source, id) = (py_str(source), py_str(id));
        let opt = |k: &str| r.get(k).and_then(Value::as_str);
        let name = opt("name");
        let record = json!({"name": r.get("name").cloned().unwrap_or(Value::Null),
                            "attributes": r.get("attrs").filter(|v| truthy(v)).cloned().unwrap_or_else(|| json!({}))});
        let snap = snapshot(Some(&record));
        store.upsert_external_ref(
            entity_id,
            &source,
            &id,
            opt("url"),
            opt("as_of"),
            &store.now_iso(),
            name,
            snap.as_deref(),
        )?;
        added.push(json!([entity_id, source, id]));
    }
    Ok(added)
}

fn drop_refs(store: &dyn Store, rows: &[Value]) -> Result<()> {
    if rows.is_empty() || !store.has_table("entity_external_refs")? {
        return Ok(());
    }
    for r in rows {
        if let Some([e, s, i]) = r.as_array().map(Vec::as_slice) {
            store.execute(
                "DELETE FROM entity_external_refs WHERE entity_id=? AND source=? AND ext_id=?",
                &[e.clone(), s.clone(), i.clone()],
            )?;
        }
    }
    Ok(())
}

fn push_str_pair(v: &mut Vec<Value>, a: &str, b: &str) {
    v.push(json!([a, b]));
}

/// Apply ONE decision `d` (`{action, entity_id?, type?, definition?, ...}`) to a whole group of variant surfaces.
/// Returns `{action, forms, audit_id, entity_id, promoted, owners, subjects, dry_run, message, effects?, log_lines?}`.
/// An error is a [`DecisionError`] (nothing applied) or a store failure.
pub fn decide(store: &dyn Store, members: &[String], d: &Value, opts: &DecideOpts<'_>) -> Dres<Value> {
    // ONE unit: store writes, registry-log lines, audit row, promotion; any error undoes all of it (D90)
    in_unit(store, || decide_unit(store, members, d, opts, false))
}

/// [`decide`] with `defer=True` (batches of automatic decisions, `tks.backlog`): no promotion / re-binding here; the caller runs
/// [`finish_deferred`] once for the whole batch, which records each decision's own effects in its audit row.
pub fn decide_deferred(
    store: &dyn Store,
    members: &[String],
    d: &Value,
    opts: &DecideOpts<'_>,
) -> Dres<Value> {
    in_unit(store, || decide_unit(store, members, d, opts, true))
}

/// Run `f` as one unit of work of the store (a savepoint inside another one): an error rolls back the writes and restores the
/// registry log files noted by [`Store::note_log_change`].
pub fn in_unit<T>(store: &dyn Store, f: impl FnOnce() -> Dres<T>) -> Dres<T> {
    store.begin().map_err(TriageError::Store)?;
    match f() {
        Ok(v) => {
            store.commit().map_err(TriageError::Store)?;
            Ok(v)
        }
        Err(e) => {
            let _ = store.rollback();
            Err(e)
        }
    }
}

#[allow(clippy::too_many_lines)]
fn decide_unit(
    store: &dyn Store,
    members: &[String],
    d: &Value,
    opts: &DecideOpts<'_>,
    defer: bool,
) -> Dres<Value> {
    let forms = distinct(members);
    if forms.is_empty() {
        return derr("empty group");
    }
    let pl = plan(store, &forms, d, opts.type_guess)?;
    let act = pl.action.clone();
    let eid = pl.entity_id.clone();
    let joined = forms.join(" / ");
    let mut res = json!({"action": act, "forms": forms, "entity_id": eid, "audit_id": null, "promoted": 0, "owners": 0,
                         "subjects": 0, "dry_run": opts.dry_run});
    if act == "skip" || opts.dry_run {
        res["message"] = json!(format!(
            "{}{act} {joined}",
            if opts.dry_run && act != "skip" {
                "would "
            } else {
                ""
            }
        ));
        return Ok(res);
    }
    let now = store.now_iso();
    let mut clar = Map::new();
    for f in &forms {
        let row = store.query("SELECT * FROM clarifications WHERE id=?", &[json!(cid_of(f))])?;
        clar.insert(
            key_of(f),
            row.into_iter().next().map_or(Value::Null, Value::Object),
        );
    }
    let mut before = json!({"clarifications": clar, "aliases_added": [], "entity_created": null, "ignore_added": [],
                            "log_lines": [], "auto_states": {}});
    let ignore_before: BTreeSet<String> = store.ignore_surfaces_list()?.into_iter().collect();
    if act == "alias" {
        let e = eid.clone().unwrap_or_default();
        let mut added = Vec::new();
        for f in &forms {
            let have = store.query(
                "SELECT 1 FROM entity_aliases WHERE entity_id=? AND alias=?",
                &[json!(e), json!(f)],
            )?;
            if have.is_empty() {
                push_str_pair(&mut added, &e, f);
            }
        }
        before["aliases_added"] = Value::Array(added);
    }
    if act == "people" {
        let mut added = Vec::new();
        for e in &pl.people {
            for f in &forms {
                let have = store.query(
                    "SELECT 1 FROM entity_aliases WHERE entity_id=? AND alias=?",
                    &[json!(e), json!(f)],
                )?;
                if have.is_empty() {
                    push_str_pair(&mut added, e, f);
                }
            }
        }
        before["aliases_added"] = Value::Array(added);
    }
    let mut events: Vec<Map<String, Value>> = Vec::new();
    let ev = |pairs: Vec<(&str, Value)>| -> Map<String, Value> {
        let mut m: Map<String, Value> = pairs.into_iter().map(|(k, v)| (k.to_string(), v)).collect();
        if opts.auto {
            m.insert("auto".into(), json!(true));
        }
        m
    };
    match act.as_str() {
        "alias" => {
            let e = eid.clone().unwrap_or_default();
            for f in &forms {
                store.resolve_clarification(f, "alias", Some(&e), None, &now)?;
                events.push(ev(vec![
                    ("surface", json!(f)),
                    ("status", json!("alias")),
                    ("entity_id", json!(e)),
                    ("kind", Value::Null),
                ]));
            }
        }
        "new" | "merge" => {
            let e = eid.clone().unwrap_or_default();
            let ty = pl.ty.clone().unwrap_or_default();
            let name = pl.name.clone().unwrap_or_default();
            before["entity_created"] = json!({"entity_id": e});
            store.add_entity(&e, &ty, &name, &[])?;
            for (i, f) in forms.iter().enumerate() {
                store.resolve_clarification(
                    f,
                    if i == 0 { "new_entity" } else { "alias" },
                    Some(&e),
                    Some(&ty),
                    &now,
                )?;
            }
            let formkeys: BTreeSet<String> = forms.iter().map(|y| key_of(y)).collect();
            let extras: Vec<String> = pl
                .extra_aliases
                .iter()
                .filter(|x| !formkeys.contains(&key_of(x)))
                .cloned()
                .collect();
            for extra in &extras {
                if store.resolve_entity(extra)?.is_none() {
                    store.add_alias(&e, extra)?;
                }
            }
            if let Some(def) = pl.definition.as_ref().and_then(Value::as_str) {
                store.set_definition(&e, Some(def))?;
            }
            let mut head = ev(vec![
                ("surface", json!(forms[0])),
                ("status", json!("new_entity")),
                ("entity_id", json!(e)),
                ("kind", json!(ty)),
                ("name", json!(name)),
            ]);
            if let Some(def) = pl.definition.as_ref() {
                head.insert("definition".into(), def.clone());
            }
            events.push(head);
            for f in forms.iter().skip(1).chain(extras.iter()) {
                let mut m = ev(vec![
                    ("surface", json!(f)),
                    ("status", json!("alias")),
                    ("entity_id", json!(e)),
                    ("kind", Value::Null),
                ]);
                if extras.contains(f) {
                    m.insert("extra".into(), json!(true));
                }
                events.push(m);
            }
        }
        "people" => {
            // every form becomes an alias of each person; the clarification records the answer (status `people`, kind the ids)
            let kind = pl.people.join("+");
            for f in &forms {
                for e in &pl.people {
                    store.add_alias(e, f)?;
                    events.push(ev(vec![
                        ("surface", json!(f)),
                        ("status", json!("alias")),
                        ("entity_id", json!(e)),
                        ("kind", Value::Null),
                        ("people", json!(pl.people)),
                    ]));
                }
                store.resolve_clarification(f, "people", None, Some(&kind), &now)?;
            }
        }
        "noise" => {
            for f in &forms {
                store.resolve_clarification(f, "noise", None, None, &now)?;
                events.push(ev(vec![
                    ("surface", json!(f)),
                    ("status", json!("noise")),
                    ("entity_id", Value::Null),
                    ("kind", Value::Null),
                ]));
            }
            before["ignore_added"] = json!(
                forms
                    .iter()
                    .filter(|f| !ignore_before.contains(*f))
                    .collect::<Vec<_>>()
            );
        }
        _ => {}
    }
    if let (Some(ext), Some(e)) = (pl.external_ref.as_ref().filter(|v| truthy(v)), eid.as_deref())
        && !events.is_empty()
        && matches!(act.as_str(), "alias" | "new" | "merge")
    {
        events[0].insert("external_refs".into(), json!([ref_events(ext)]));
        before["external_refs_added"] = Value::Array(record_refs(store, e, std::slice::from_ref(ext))?);
    }
    if opts.auto {
        for f in &forms {
            store.execute(
                "UPDATE clarifications SET status='auto' WHERE id=?",
                &[json!(cid_of(f))],
            )?;
        }
    }
    let ev_values: Vec<Value> = events.into_iter().map(Value::Object).collect();
    let lines = log_lines(opts.log_dir, &ev_values, Some(store))?;
    before["log_lines"] = json!(lines);
    let mut ans_d = d.clone();
    if let Some(o) = ans_d.as_object_mut() {
        if let Some(e) = &pl.entity_id {
            o.insert("entity_id".into(), json!(e));
        }
        if let Some(t) = &pl.ty {
            o.insert("type".into(), json!(t));
        }
        o.insert("action".into(), json!(act));
    }
    let who = opts
        .actor
        .map_or_else(|| default_actor(Some(store)), str::to_string);
    let aid = insert_audit(
        store,
        opts.source,
        &act,
        &forms,
        &answer_text(&ans_d).map_err(|f| tks_core::Error::new(tks_core::ErrorCode::Internal, f.message))?,
        &before,
        &who,
    )?;
    if defer {
        res["audit_id"] = json!(aid);
        res["log_lines"] = json!(lines);
        res["deferred"] = json!(true);
        res["effects"] = json!({"promoted": [], "bound": []});
        res["message"] = json!(format!(
            "{joined}: {act} {} (effects deferred)",
            eid.clone().unwrap_or_default()
        ));
        return Ok(res);
    }
    let eff = post_apply_in(store, opts.log_dir)?;
    store.execute(
        "UPDATE review_audit SET effects_json=? WHERE audit_id=?",
        &[json!(py_json_dumps(&eff)), json!(aid)],
    )?;
    let bound = eff["bound"].as_array().cloned().unwrap_or_default();
    let n_side = |s: &str| bound.iter().filter(|b| b["side"] == s).count();
    let promoted = eff["promoted"].as_array().map_or(0, Vec::len);
    let (owners, subjects) = (n_side("owner"), n_side("subject"));
    res["audit_id"] = json!(aid);
    res["promoted"] = json!(promoted);
    res["effects"] = eff;
    res["log_lines"] = json!(lines);
    res["owners"] = json!(owners);
    res["subjects"] = json!(subjects);
    let e = eid.unwrap_or_default();
    let ty = pl.ty.unwrap_or_default();
    let verb = match act.as_str() {
        "alias" => format!("aliased -> {e}"),
        "new" => format!("new {ty} {e}"),
        "merge" => format!("merged into new {ty} {e}"),
        "people" => format!("names each of {}", pl.people.join(" + ")),
        _ => "noise".to_string(),
    };
    res["message"] = json!(format!(
        "{joined}: {verb} (promoted {promoted} fact(s), bound {owners} owner(s))"
    ));
    Ok(res)
}

fn json_of(r: &Row, k: &str, default: &str) -> Value {
    let t = row_str(r, k).filter(|t| !t.is_empty()).unwrap_or(default);
    tks_core::json::parse_str(t).unwrap_or_else(|_| tks_core::json::parse_str(default).unwrap_or(Value::Null))
}

fn vec_of(v: &Value, k: &str) -> Vec<Value> {
    v.get(k).and_then(Value::as_array).cloned().unwrap_or_default()
}

fn s_of(v: &Value, k: &str) -> String {
    v.get(k).and_then(Value::as_str).unwrap_or_default().to_string()
}

fn undo_touched(store: &dyn Store, audit_id: &str) -> Result<Vec<Value>> {
    store
        .query(
            "SELECT touched_json FROM auto_decisions WHERE audit_id=? ORDER BY decision_id",
            &[json!(audit_id)],
        )
        .map(|rows| rows.iter().map(|r| json_of(r, "touched_json", "{}")).collect())
}

/// Revert ONE decision: promoted facts, re-bound commitments, aliases, created entity, ignore-list entries, clarification rows,
/// registry-log lines. Refuses when something else depends on a created entity. Returns the `undid ...` message.
pub fn undo_audit(store: &dyn Store, audit_id: &str, log_dir: Option<&Path>) -> Dres<String> {
    in_unit(store, || undo_unit(store, audit_id, log_dir, true, None))
}

/// [`undo_audit`] whose `auto_reverted` events carry `reason` (`auto.revert {decision_id, reason}`, fix-plan D24 / API-20).
pub fn undo_audit_with_reason(
    store: &dyn Store,
    audit_id: &str,
    log_dir: Option<&Path>,
    reason: Option<&str>,
) -> Dres<String> {
    in_unit(store, || undo_unit(store, audit_id, log_dir, true, reason))
}

/// [`undo_audit`] with the reference's `log=False` (`tks.backlog_rerun`): the store effects only; the caller writes ONE registry
/// event for a whole batch.
pub fn undo_audit_unlogged(store: &dyn Store, audit_id: &str, log_dir: Option<&Path>) -> Dres<String> {
    in_unit(store, || undo_unit(store, audit_id, log_dir, false, None))
}

#[allow(clippy::too_many_lines)]
fn undo_unit(
    store: &dyn Store,
    audit_id: &str,
    log_dir: Option<&Path>,
    log: bool,
    reason: Option<&str>,
) -> Dres<String> {
    let rows = store.query("SELECT * FROM review_audit WHERE audit_id=?", &[json!(audit_id)])?;
    let Some(row) = rows.first() else {
        return derr(format!("no such decision {}", repr(audit_id)));
    };
    if row.get("undone_at").is_some_and(truthy) {
        return derr(format!("decision {audit_id} is already undone"));
    }
    let before = json_of(row, "before_json", "{}");
    let mut eff = json_of(row, "effects_json", "{}");
    let created = before
        .get("entity_created")
        .filter(|v| truthy(v))
        .and_then(|v| v.get("entity_id"))
        .and_then(Value::as_str)
        .map(str::to_string);
    let has_auto = store.has_table("auto_decisions")?;
    let mut touched_facts: Vec<Value> = Vec::new();
    let mut touched_records: Vec<Value> = Vec::new();
    if has_auto {
        for t in undo_touched(store, audit_id)? {
            touched_facts.extend(vec_of(&t, "facts"));
            touched_records.extend(vec_of(&t, "records"));
        }
    }
    let has_commit = store.has_table("commitments")?;
    if let Some(created) = &created {
        let mut mine_f: BTreeSet<String> = vec_of(&eff, "promoted")
            .iter()
            .filter(|p| p.get("was_new").is_some_and(truthy))
            .map(|p| s_of(p, "fact"))
            .collect();
        mine_f.extend(touched_facts.iter().map(py_str));
        let n_f: Vec<String> = store
            .query(
                "SELECT fact_id FROM facts WHERE subject=? OR object_entity_id=? ORDER BY fact_id",
                &[json!(created), json!(created)],
            )?
            .iter()
            .map(|r| text(r, "fact_id"))
            .filter(|f| !mine_f.contains(f))
            .collect();
        let mut mine_c: BTreeSet<String> = vec_of(&eff, "bound").iter().map(|b| s_of(b, "rec")).collect();
        mine_c.extend(touched_records.iter().map(py_str));
        let n_c: Vec<String> = if has_commit {
            store
                .query(
                    "SELECT rec_id FROM commitments WHERE owner_entity_id=? OR subject_entity_id=? ORDER BY rec_id",
                    &[json!(created), json!(created)],
                )?
                .iter()
                .map(|r| text(r, "rec_id"))
                .filter(|c| !mine_c.contains(c))
                .collect()
        } else {
            Vec::new()
        };
        if !n_f.is_empty() || !n_c.is_empty() {
            return derr(format!(
                "entity {} is referenced by {} fact(s) and {} commitment(s) outside this decision; undo the later decisions first",
                repr(created),
                n_f.len(),
                n_c.len()
            ));
        }
    }
    let surfaces: Vec<String> = json_of(row, "surfaces_json", "[]")
        .as_array()
        .map(|a| a.iter().map(py_str).collect())
        .unwrap_or_default();
    let skeys: BTreeSet<String> = surfaces.iter().map(|f| key_of(f)).collect();
    let known: BTreeSet<String> = vec_of(&eff, "promoted")
        .iter()
        .filter_map(|p| p.get("staged").and_then(Value::as_str).map(str::to_string))
        .collect();
    let answer = text(row, "answer");
    let action = text(row, "action");
    // SG-3: an automatic close changed only clarification rows; its undo touches nothing else
    let close = action == CLOSE_ACTION;
    let target = created.clone().or_else(|| {
        if action == "alias" {
            answer.split_once(':').map(|(_, b)| b.to_string())
        } else {
            None
        }
    });
    let mut promoted = vec_of(&eff, "promoted");
    let promoted_rows = if close {
        Vec::new()
    } else {
        store.query(
            "SELECT fact_id, promoted_fact_id, subject_surface, subject_entity_id, object_surface, object_entity_id FROM staged_facts \
             WHERE status='promoted' ORDER BY fact_id",
            &[],
        )?
    };
    for r in promoted_rows {
        if known.contains(&text(&r, "fact_id")) {
            continue;
        }
        let unresolved = |s: &str, e: &str| {
            row_str(&r, s).is_some_and(|x| !x.is_empty()) && row_str(&r, e).is_none_or(str::is_empty)
        };
        let hit = |s: &str| skeys.contains(&key_of(row_str(&r, s).unwrap_or_default()));
        if (unresolved("subject_surface", "subject_entity_id") && hit("subject_surface"))
            || (unresolved("object_surface", "object_entity_id") && hit("object_surface"))
        {
            promoted.push(json!({"staged": r["fact_id"], "fact": r.get("promoted_fact_id"), "was_new": true, "reject_reason": null}));
        }
    }
    if has_auto {
        for t in undo_touched(store, audit_id)? {
            for f in vec_of(&t, "facts") {
                let have: BTreeSet<String> = promoted
                    .iter()
                    .map(|p| py_str(p.get("fact").unwrap_or(&Value::Null)))
                    .collect();
                if !have.contains(&py_str(&f)) {
                    promoted.push(json!({"staged": null, "fact": f, "was_new": true, "reject_reason": null}));
                }
            }
        }
    }
    let mut bound = vec_of(&eff, "bound");
    if let (Some(target), true) = (&target, has_commit) {
        let have: BTreeSet<(String, String)> =
            bound.iter().map(|b| (s_of(b, "rec"), s_of(b, "side"))).collect();
        for side in ["owner", "subject"] {
            for r in store.query(
                &format!("SELECT rec_id, {side}_surface AS s FROM commitments WHERE {side}_entity_id=? ORDER BY rec_id"),
                &[json!(target)],
            )? {
                let s = row_str(&r, "s").filter(|s| !s.is_empty());
                if s.is_some_and(|s| skeys.contains(&key_of(s))) && !have.contains(&(text(&r, "rec_id"), side.to_string())) {
                    bound.push(json!({"rec": r["rec_id"], "side": side, "entity": target}));
                }
            }
        }
    }
    eff["promoted"] = Value::Array(promoted.clone());
    eff["bound"] = Value::Array(bound.clone());
    for p in &promoted {
        if p.get("was_new").is_some_and(truthy) {
            store.execute(
                "DELETE FROM facts WHERE fact_id=?",
                &[p.get("fact").cloned().unwrap_or(Value::Null)],
            )?;
        }
        if p.get("staged").is_some_and(truthy) {
            store.execute(
                "UPDATE staged_facts SET status='open', promoted_fact_id=NULL, reject_reason=? WHERE fact_id=?",
                &[p.get("reject_reason").cloned().unwrap_or(Value::Null), p["staged"].clone()],
            )?;
        }
    }
    for b in &bound {
        let side = match s_of(b, "side").as_str() {
            "subject" => "subject",
            "project" => "project",
            _ => "owner",
        };
        let extra = if side == "project" {
            ", project_basis=NULL"
        } else {
            ""
        };
        store.execute(
            &format!(
                "UPDATE commitments SET {side}_entity_id=NULL{extra} WHERE rec_id=? AND {side}_entity_id=?"
            ),
            &[b["rec"].clone(), b["entity"].clone()],
        )?;
    }
    // PG-1: a row the gate held when this decision bound it waits on the entity again
    let held = vec_of(&eff, "held");
    let held_known: BTreeSet<String> = held.iter().map(|h| s_of(h, "staged")).collect();
    for h in &held {
        store.execute(
            "UPDATE staged_facts SET reject_reason=? WHERE fact_id=? AND status='open' AND reject_reason LIKE ?",
            &[h.get("reject_reason").cloned().unwrap_or(Value::Null), h["staged"].clone(), json!(format!("{}%", crate::promote_gate::HELD))],
        )?;
    }
    let held_rows = if close {
        Vec::new()
    } else {
        store.query(
            "SELECT fact_id, subject_surface, subject_entity_id, object_surface, object_entity_id FROM staged_facts \
             WHERE status='open' AND reject_reason LIKE ? ORDER BY fact_id",
            &[json!(format!("{}%", crate::promote_gate::HELD))],
        )?
    };
    for r in held_rows {
        let unbound = |side: &str| {
            row_str(&r, &format!("{side}_surface"))
                .is_some_and(|s| !s.is_empty() && skeys.contains(&key_of(s)))
                && row_str(&r, &format!("{side}_entity_id")).is_none_or(str::is_empty)
        };
        if !held_known.contains(&text(&r, "fact_id")) && (unbound("subject") || unbound("object")) {
            store.execute(
                "UPDATE staged_facts SET reject_reason=NULL WHERE fact_id=?",
                &[r["fact_id"].clone()],
            )?;
        }
    }
    for pair in vec_of(&before, "aliases_added") {
        if let Some([e, a]) = pair.as_array().map(Vec::as_slice) {
            store.execute(
                "DELETE FROM entity_aliases WHERE entity_id=? AND alias=?",
                &[e.clone(), a.clone()],
            )?;
        }
    }
    let refs_added = vec_of(&before, "external_refs_added");
    if !refs_added.is_empty() {
        drop_refs(store, &refs_added)?;
    }
    if let Some(created) = &created {
        store.execute("DELETE FROM entity_aliases WHERE entity_id=?", &[json!(created)])?;
        store.execute("DELETE FROM entities WHERE entity_id=?", &[json!(created)])?;
    }
    for s in vec_of(&before, "ignore_added") {
        store.execute("DELETE FROM ignore_surfaces WHERE surface=?", &[s])?;
    }
    if let Some(clars) = before.get("clarifications").and_then(Value::as_object) {
        for (k, old) in clars {
            let name = surfaces
                .iter()
                .find(|f| key_of(f) == *k)
                .cloned()
                .unwrap_or_else(|| k.clone());
            let cid = cid_of(&name);
            match old.as_object() {
                None => {
                    store.execute("DELETE FROM clarifications WHERE id=?", &[json!(cid)])?;
                }
                Some(o) => {
                    let cols: Vec<&String> = o.keys().filter(|c| *c != "id").collect();
                    if !cols.is_empty() {
                        let set = cols
                            .iter()
                            .map(|c| format!("{c}=?"))
                            .collect::<Vec<_>>()
                            .join(", ");
                        let mut params: Vec<Value> = cols.iter().map(|c| o[*c].clone()).collect();
                        params.push(json!(cid));
                        store.execute(&format!("UPDATE clarifications SET {set} WHERE id=?"), &params)?;
                    }
                }
            }
        }
    }
    let reverted: Vec<Row> = if has_auto {
        store.query(
            "SELECT decision_id, surface_key, surface FROM auto_decisions WHERE audit_id=? AND state='auto' ORDER BY decision_id",
            &[json!(audit_id)],
        )?
    } else {
        Vec::new()
    };
    store.execute(
        "UPDATE auto_decisions SET state='reverted' WHERE audit_id=?",
        &[json!(audit_id)],
    )?;
    if let Some(states) = before.get("auto_states").and_then(Value::as_object) {
        for (did, state) in states {
            store.execute(
                "UPDATE auto_decisions SET state=? WHERE decision_id=?",
                &[state.clone(), json!(did)],
            )?;
        }
    }
    store.execute(
        "UPDATE review_audit SET undone_at=? WHERE audit_id=?",
        &[json!(store.now_iso()), json!(audit_id)],
    )?;
    if !log {
        return Ok(format!("undid {action} {answer} ({})", surfaces.join(", ")));
    }
    match revert_log_lines(log_dir, &vec_of(&before, "log_lines"), store) {
        Ok(()) => {}
        Err(e) if e.code == tks_core::ErrorCode::UndoBlocked => {
            return Err(TriageError::Decision(DecisionError::new(e.message)));
        }
        Err(e) => return Err(TriageError::Store(e)),
    }
    tks_core::failpoint::hit("triage.remove_log_lines_after")?;
    for d in &reverted {
        let mut ev = json!({"status": "auto_reverted", "surface": d["surface"], "surface_key": d["surface_key"],
                        "decision_id": d["decision_id"], "decided_at": store.now_iso()});
        if let Some(r) = reason {
            ev["reason"] = json!(r);
        }
        log_lines(log_dir, &[ev], Some(store))?;
    }
    Ok(format!("undid {action} {answer} ({})", surfaces.join(", ")))
}

/// Undo the last `n` decisions; stops at the first that cannot be undone (later decisions may depend on it). Returns the
/// messages (`undid ...`, or `NOT undone <id>: <why>` for the one that stopped the run).
pub fn undo_last(store: &dyn Store, n: usize, log_dir: Option<&Path>) -> Result<Vec<String>> {
    let rows = store.query(
        "SELECT audit_id FROM review_audit WHERE undone_at IS NULL ORDER BY seq DESC, audit_id DESC LIMIT ?",
        &[json!(n)],
    )?;
    let mut msgs = Vec::new();
    for r in &rows {
        let aid = text(r, "audit_id");
        match undo_audit(store, &aid, log_dir) {
            Ok(m) => msgs.push(m),
            Err(TriageError::Decision(e)) => {
                msgs.push(format!("NOT undone {aid}: {e}"));
                break;
            }
            Err(TriageError::Store(e)) => return Err(e),
        }
    }
    Ok(msgs)
}

/// `finish_deferred`: promote + re-bind ONCE after a batch of [`decide_deferred`] calls, and give each decision the effects that are
/// its own: a promoted (or held) staged fact belongs to every decision whose surfaces are one of its unresolved endpoints, a
/// re-bound commitment side to the decision of its surface. `decided`: `[(audit_id, forms)]`. Returns `{audit_id: effects}`.
pub fn finish_deferred(
    store: &dyn Store,
    decided: &[(String, Vec<String>)],
    log_dir: Option<&Path>,
) -> Result<std::collections::BTreeMap<String, Value>> {
    use std::collections::BTreeMap;
    let mut owner_of: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (aid, forms) in decided {
        for f in forms {
            owner_of.entry(key_of(f)).or_default().push(aid.clone());
        }
    }
    let open_rows: BTreeMap<String, Row> = store
        .staged_facts(Some("open"))?
        .into_iter()
        .map(|r| (row_str(&r, "fact_id").unwrap_or("").to_string(), r))
        .collect_btree();
    let eff = post_apply_in(store, log_dir)?;
    let mut out: BTreeMap<String, Value> = decided
        .iter()
        .map(|(a, _)| (a.clone(), json!({"promoted": [], "bound": []})))
        .collect_btree();
    for kind in ["promoted", "held"] {
        for p in vec_of(&eff, kind) {
            let empty = Row::new();
            let r = open_rows.get(&s_of(&p, "staged")).unwrap_or(&empty);
            let mut aids: BTreeSet<String> = BTreeSet::new();
            for side in ["subject", "object"] {
                let bound = row_str(r, &format!("{side}_entity_id")).is_some_and(|x| !x.is_empty());
                let mut surf = if bound {
                    None
                } else {
                    row_str(r, &format!("{side}_surface")).filter(|x| !x.is_empty())
                };
                if side == "subject" && surf.is_none() && !bound {
                    surf = row_str(r, "subject").filter(|x| !x.is_empty());
                }
                if let Some(sf) = surf {
                    aids.extend(owner_of.get(&key_of(sf)).cloned().unwrap_or_default());
                }
            }
            for aid in aids {
                if let Some(o) = out.get_mut(&aid).and_then(Value::as_object_mut)
                    && let Some(a) = o.entry(kind).or_insert_with(|| json!([])).as_array_mut()
                {
                    a.push(p.clone());
                }
            }
        }
    }
    let bound = vec_of(&eff, "bound");
    if !bound.is_empty() {
        let mut surf_of: BTreeMap<(String, String), String> = BTreeMap::new();
        for side in ["owner", "subject"] {
            for r in store.query(
                &format!("SELECT rec_id, {side}_surface FROM commitments WHERE {side}_surface IS NOT NULL ORDER BY rec_id"),
                &[],
            )? {
                surf_of.insert(
                    (row_str(&r, "rec_id").unwrap_or("").to_string(), side.to_string()),
                    row_str(&r, &format!("{side}_surface")).unwrap_or("").to_string(),
                );
            }
        }
        for b in bound {
            let sf = surf_of
                .get(&(s_of(&b, "rec"), s_of(&b, "side")))
                .cloned()
                .unwrap_or_default();
            for aid in owner_of.get(&key_of(&sf)).cloned().unwrap_or_default() {
                if let Some(a) = out
                    .get_mut(&aid)
                    .and_then(|o| o.get_mut("bound"))
                    .and_then(Value::as_array_mut)
                {
                    a.push(b.clone());
                }
            }
        }
    }
    for (aid, e) in &out {
        store.execute(
            "UPDATE review_audit SET effects_json=? WHERE audit_id=?",
            &[json!(py_json_dumps(e)), json!(aid)],
        )?;
    }
    Ok(out)
}
