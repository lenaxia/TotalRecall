//! Split a conflated entity in two (`tks/split.py`, EV-8): a flagged, reversible registry decision. The second entity is created
//! and named aliases MOVE to it; commitment and staged-fact endpoints whose written surface is a moved alias are rebound at once,
//! and so are confirmed facts whose quote names a moved alias and no surface the source keeps ([`crate::facts`], SF-1); the
//! other confirmed facts keep the source until the stored answers are replayed. `undo` gives the aliases back, deletes the new entity
//! and appends a `revert`.

use crate::alias_guard::{Target, guard_checked};
use crate::apply::{TYPES, apply_split};
use crate::events::{find, live};
use crate::log::read;
use crate::write::{RevertOpts, append_in, revert};
use crate::{Result, err, fault, py_strip};
use serde_json::{Map, Value, json};
use std::path::Path;
use tks_core::ErrorCode;
use tks_core::SortDyn;
use tks_core::ids::{Part, stable_id};
use tks_core::pyval::{py_json_dumps, py_repr_str};
use tks_store::{Store, in_transaction, row_i64, row_str};

/// The request of one split.
#[derive(Debug, Clone, Default)]
pub struct SplitRequest<'a> {
    pub source: &'a str,
    pub new_id: &'a str,
    pub name: &'a str,
    pub kind: &'a str,
    pub aliases: &'a [String],
    pub reason: &'a str,
    pub evidence: Vec<Value>,
    pub basis: &'a str,
    pub dry_run: bool,
    pub allow_unspecific: bool,
}

fn count(store: &dyn Store, sql: &str, eid: &str) -> Result<i64> {
    Ok(store
        .query(sql, &[json!(eid), json!(eid)])?
        .first()
        .and_then(|r| row_i64(r, "n"))
        .unwrap_or(0))
}

const FACTS_NAMING: &str = "SELECT COUNT(*) AS n FROM facts WHERE subject=? OR object_entity_id=? ORDER BY 1";

/// The `split` event of a request (`split._event`).
pub fn event(r: &SplitRequest<'_>, actor: Option<&str>, decided_at: &str) -> Result<Map<String, Value>> {
    let mut sorted = r.aliases.to_vec();
    sorted.sort_dyn();
    let sid = stable_id(
        "split",
        &[
            Part::Str(r.source),
            Part::Str(r.new_id),
            Part::Str(r.kind),
            Part::Str(r.name),
            Part::Str(&py_json_dumps(&json!(sorted))),
        ],
        24,
    )
    .map_err(|f| fault(&f))?;
    let mut ev = Map::new();
    for (k, v) in [
        ("status", json!("split")),
        ("split_id", json!(sid)),
        ("entity_id", json!(r.source)),
        ("new_entity_id", json!(r.new_id)),
        ("kind", json!(r.kind)),
        ("name", json!(r.name)),
        ("aliases", json!(r.aliases)),
        ("reason", json!(py_strip(r.reason))),
        ("evidence", Value::Array(r.evidence.clone())),
        ("basis", json!(r.basis)),
        ("actor", json!(actor)),
        ("decided_at", json!(decided_at)),
        ("flagged", json!(true)),
    ] {
        ev.insert(k.into(), v);
    }
    Ok(ev)
}

/// `split.apply`: validate, write the registry event and apply it. `dry_run`: computed and rolled back, `{"dry_run": true, created,
/// moved, missing, rebound}`. An alias the guard calls unspecific is refused unless `allow_unspecific`.
pub fn apply(store: &dyn Store, t: Target<'_>, r: &SplitRequest<'_>) -> Result<Value> {
    apply_with(store, t, r, None)
}

/// The `record_project.refresh` of one call: the caller's closure over its workspace.
pub type Refresh<'a> = &'a dyn Fn(&dyn Store, Option<&[String]>, bool) -> Result<usize>;

/// [`apply`] with the caller's `record_project.refresh` (over the workspace it serves); without it `project_entity_id` stays as it is.
pub fn apply_with(
    store: &dyn Store,
    t: Target<'_>,
    r: &SplitRequest<'_>,
    refresh: Option<Refresh<'_>>,
) -> Result<Value> {
    if py_strip(r.reason).is_empty() {
        return Err(err(
            ErrorCode::InvalidRequest,
            "split: a reason is required (it is the evidence a reviewer reads)",
            json!({"field": "reason"}),
        ));
    }
    if !r.allow_unspecific {
        let g = guard_checked(t.root, t.corpus_dir)?;
        let mut weak: std::collections::BTreeMap<&str, String> = std::collections::BTreeMap::new();
        let mut order: Vec<&str> = Vec::new();
        for a in r.aliases {
            if let Some(w) = g.check(a, Some(r.kind), Some(r.new_id), Some(r.name)) {
                if !weak.contains_key(a.as_str()) {
                    order.push(a);
                }
                weak.insert(a, w);
            }
        }
        if !weak.is_empty() {
            let msgs: Vec<&str> = order.iter().map(|a| weak[a].as_str()).collect();
            return Err(err(
                ErrorCode::InvalidRequest,
                format!(
                    "split: unspecific alias(es) {} (leave them out, or pass --allow-unspecific)",
                    msgs.join("; ")
                ),
                json!({"field": "aliases", "unspecific": weak.keys().collect::<Vec<_>>()}),
            ));
        }
    }
    let mut ev = event(r, store.actor().as_deref(), &store.now_iso())?;
    store.begin()?;
    let step = (|| -> Result<(Value, Vec<Value>)> {
        let res = apply_split(store, &ev, true)?;
        let mut rebound = rebind_rows_with(store, r.source, r.new_id, refresh)?;
        // SF-1: confirmed facts whose quote names a moved surface follow it, in the same unit
        let mut moved = store.aliases_of(r.new_id)?;
        moved.push(r.name.to_string());
        let facts = crate::facts::rebind(store, r.source, &moved)?;
        if !facts.is_empty() {
            rebound["facts"] = json!(facts.len());
        }
        Ok((
            json!({"created": res.created, "moved": res.moved, "missing": res.missing, "rebound": rebound}),
            facts,
        ))
    })();
    let res = match step {
        Ok((v, facts)) => {
            if !facts.is_empty() {
                ev.insert("rebound_facts".into(), Value::Array(facts));
            }
            v
        }
        Err(e) => {
            let _ = store.rollback();
            return Err(e);
        }
    };
    if r.dry_run {
        store.rollback()?;
        let mut out = Map::new();
        out.insert("dry_run".into(), json!(true));
        for (k, v) in res.as_object().into_iter().flatten() {
            out.insert(k.clone(), v.clone());
        }
        return Ok(Value::Object(out));
    }
    if let Err(e) = append_in(t.log_path, &[Value::Object(ev.clone())], store) {
        let _ = store.rollback();
        return Err(e);
    }
    store.commit()?;
    let left = count(store, FACTS_NAMING, r.source)?;
    let nf = ev
        .get("rebound_facts")
        .and_then(Value::as_array)
        .map_or(0, Vec::len);
    let note = if nf == 0 {
        format!(
            "commitment and staged rows whose surface is a moved alias now name {}; {left} confirmed fact(s) still name \
{} (a fact id hashes its subject, so it is never rewritten): the next replay of the stored answers (rebuild-db, or a reconcile) binds them by their surface",
            r.new_id, r.source
        )
    } else {
        format!(
            "commitment and staged rows whose surface is a moved alias now name {new}, and {nf} confirmed fact(s) whose quote names a \
moved alias and none of {src} (new ids, references kept); {left} confirmed fact(s) still name {src}: their quote names {src} or no surface \
of either, and the next replay of the stored answers (rebuild-db) binds them by their surface",
            new = r.new_id,
            src = r.source
        )
    };
    Ok(
        json!({"split_id": ev["split_id"], "event": Value::Object(ev.clone()), "moved": res["moved"], "rebound": res["rebound"],
              "rebind_needed": true, "note": note}),
    )
}

/// Commitment and staged-fact endpoints bound to `source` whose written surface now resolves to `new_id` are bound to `new_id`.
/// Returns `{commitments, staged}` (counts).
pub fn rebind_rows(store: &dyn Store, source: &str, new_id: &str) -> Result<Value> {
    rebind_rows_with(store, source, new_id, None)
}

/// [`rebind_rows`] with the caller's `record_project.refresh`.
pub fn rebind_rows_with(
    store: &dyn Store,
    source: &str,
    new_id: &str,
    refresh: Option<Refresh<'_>>,
) -> Result<Value> {
    let mut nc = 0;
    let mut ns = 0;
    if store.has_table("commitments")? {
        for side in ["owner", "subject"] {
            for r in store.query(
                &format!("SELECT rec_id, {side}_surface AS s FROM commitments WHERE {side}_entity_id=? ORDER BY rec_id"),
                &[json!(source)],
            )? {
                let (Some(id), Some(s)) = (row_str(&r, "rec_id"), row_str(&r, "s")) else {
                    continue;
                };
                if !s.is_empty() && store.resolve_entity(s)?.as_deref() == Some(new_id) {
                    store.execute(
                        &format!("UPDATE commitments SET {side}_entity_id=? WHERE rec_id=?"),
                        &[json!(new_id), json!(id)],
                    )?;
                    nc += 1;
                }
            }
        }
    }
    if store.has_table("staged_facts")? {
        for side in ["subject", "object"] {
            for r in store.query(
                &format!("SELECT fact_id, {side}_surface AS s FROM staged_facts WHERE {side}_entity_id=? ORDER BY fact_id"),
                &[json!(source)],
            )? {
                let (Some(id), Some(s)) = (row_str(&r, "fact_id"), row_str(&r, "s")) else {
                    continue;
                };
                if !s.is_empty() && store.resolve_entity(s)?.as_deref() == Some(new_id) {
                    store.execute(
                        &format!("UPDATE staged_facts SET {side}_entity_id=? WHERE fact_id=?"),
                        &[json!(new_id), json!(id)],
                    )?;
                    ns += 1;
                }
            }
        }
    }
    if store.has_table("commitments")? && store.has_column("commitments", "project_entity_id")? {
        let mut docs: Vec<String> = store
            .query(
                "SELECT source_doc FROM commitments WHERE project_entity_id=? ORDER BY rec_id",
                &[json!(source)],
            )?
            .iter()
            .filter_map(|r| row_str(r, "source_doc").map(str::to_string))
            .collect();
        docs.sort_dyn();
        docs.dedup();
        if !docs.is_empty()
            && let Some(f) = refresh
        {
            f(store, Some(&docs), false)?;
        }
    }
    Ok(json!({"commitments": nc, "staged": ns}))
}

/// `[(raw line, event)]` of the `split` events of the log, oldest first (live ones only unless `include_reverted`).
pub fn events(log_path: &Path, include_reverted: bool) -> Result<Vec<(String, Map<String, Value>)>> {
    let evs = read(log_path, false)?;
    let sel: Vec<&crate::log::Event> = if include_reverted {
        evs.iter().collect()
    } else {
        live(&evs)
    };
    Ok(sel
        .into_iter()
        .filter(|e| e.status() == Some("split"))
        .map(|e| (e.raw.clone(), e.ev.clone()))
        .collect())
}

/// Give the aliases back, delete the new entity, append a `revert` of the split. `UNDO_BLOCKED` while a later live event uses the
/// new entity or a moved alias, or confirmed facts name the new entity (unless `force`).
pub fn undo(store: &dyn Store, log_path: &Path, split_id: &str, force: bool) -> Result<Value> {
    let evs = read(log_path, true)?;
    let sid = json!(split_id);
    let found = find(&evs, "split", &[("split_id", &sid)]);
    let Some(e) = found.last() else {
        return Err(err(
            ErrorCode::NotFound,
            format!("no split {} in the registry log", py_repr_str(split_id)),
            json!({"split_id": split_id}),
        ));
    };
    let ev = e.ev.clone();
    let event_id = e.event_id.clone();
    let src = ev
        .get("entity_id")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let new = ev
        .get("new_entity_id")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let rebound: Vec<Value> = ev
        .get("rebound_facts")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    // SF-2: the facts this split rebound go back with it, so only the others block
    let n = count(store, FACTS_NAMING, &new)? - crate::facts::live_count(store, &rebound)?;
    if n > 0 && !force {
        return Err(err(
            ErrorCode::UndoBlocked,
            format!(
                "{n} confirmed fact(s) name {new}; if a catch-up `tks --workspace DIR rebind-facts --split {split_id}` rebound them, run \
                 its `rebind-facts undo FILE` first; otherwise pass force and replay the stored answers afterwards"
            ),
            json!({"facts": n, "entity_id": new}),
        ));
    }
    let moved: std::collections::BTreeSet<String> = ev
        .get("aliases")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(tks_textnorm::casefold)
        .collect();
    let (rv, restored) = in_transaction(store, || {
        let rv = revert(
            store,
            log_path,
            std::slice::from_ref(&event_id),
            "entities.split.undo",
            &RevertOpts {
                reason: Some(&format!("undo split {split_id}")),
                ..RevertOpts::default()
            },
        )?;
        crate::facts::restore(store, &rebound)?;
        let ins = store
            .dialect()
            .insert_ignore("entity_aliases", &["entity_id", "alias"]);
        let mut restored = Vec::new();
        for a in store.aliases_of(&new)? {
            if a == new {
                continue;
            }
            if moved.contains(&tks_textnorm::casefold(&a)) {
                store.execute(&ins, &[json!(src), json!(a)])?;
                restored.push(a);
            }
        }
        if store.has_table("commitments")? {
            let mut cols = vec!["owner_entity_id", "subject_entity_id"];
            if store.has_column("commitments", "project_entity_id")? {
                cols.push("project_entity_id");
            }
            for col in cols {
                store.execute(
                    &format!("UPDATE commitments SET {col}=? WHERE {col}=?"),
                    &[json!(src), json!(new)],
                )?;
            }
        }
        if store.has_table("staged_facts")? {
            for col in ["subject_entity_id", "object_entity_id"] {
                store.execute(
                    &format!("UPDATE staged_facts SET {col}=? WHERE {col}=?"),
                    &[json!(src), json!(new)],
                )?;
            }
        }
        store.execute("DELETE FROM entity_aliases WHERE entity_id=?", &[json!(new)])?;
        store.execute("DELETE FROM entities WHERE entity_id=?", &[json!(new)])?;
        store.execute("DELETE FROM entity_audit WHERE audit_id=?", &[json!(split_id)])?;
        Ok((rv, restored))
    })?;
    Ok(json!({"split_id": split_id, "event_id": event_id,
              "revert_id": rv.as_ref().and_then(|m| m.get("event_id")).cloned().unwrap_or(Value::Null),
              "restored": restored, "deleted": new, "rebind_needed": n > 0}))
}

/// The entity types a split accepts (re-exported for the CLI).
#[must_use]
pub fn types() -> &'static [&'static str] {
    &TYPES
}
