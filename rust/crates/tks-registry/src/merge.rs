//! Merge two entities that name the same thing (ent-dupes, DECISIONS ED-2): a flagged, reversible registry decision, the
//! inverse of [`crate::split`]. The source entity goes away: its name, its id and every alias become aliases of the target (so
//! an old id still resolves, hop by hop, as `seed.canonical_entity` does for an alias target), and every row bound to the
//! source is bound to the target in the same unit of work: commitment owner / subject / project, staged-fact subject / object,
//! the clarification suggestions, and every confirmed fact (a fact id hashes its subject, so the fact gets the id the stored
//! answers give it with the target, references kept: [`crate::facts`], SF-1). The event records every row it moved, so
//! `undo` gives back exactly the rows, the aliases and the entity, and appends a `revert`.
//!
//! The replay (`tks-engine` seed, on every writable open) applies the registry part only ([`apply_merge`]): the seed and the
//! earlier events re-create the source, the merge moves its aliases again and deletes it. Rows are never rebound by the replay;
//! they were rebound once, live.

use crate::events::find;
use crate::log::read;
use crate::write::{RevertOpts, append_in, revert};
use crate::{Result, err, fault, py_strip, text};
use serde_json::{Map, Value, json};
use std::collections::BTreeSet;
use std::path::Path;
use tks_core::ErrorCode;
use tks_core::SortDyn;
use tks_core::ids::{Part, stable_id};
use tks_core::pyval::{py_json_dumps, py_repr_str};
use tks_store::{Store, in_transaction, row_str};
use tks_textnorm::casefold;

/// The request of one merge.
#[derive(Debug, Clone, Default)]
pub struct MergeRequest<'a> {
    /// the entity that goes away
    pub from: &'a str,
    /// the entity that stays
    pub into: &'a str,
    pub reason: &'a str,
    pub evidence: Vec<Value>,
    pub dry_run: bool,
}

/// The row columns a merge rebinds: `(table, key column, entity column)`.
const ROW_COLS: [(&str, &str, &str); 6] = [
    ("commitments", "rec_id", "owner_entity_id"),
    ("commitments", "rec_id", "subject_entity_id"),
    ("commitments", "rec_id", "project_entity_id"),
    ("staged_facts", "fact_id", "subject_entity_id"),
    ("staged_facts", "fact_id", "object_entity_id"),
    ("clarifications", "id", "suggested_entity_id"),
];

fn aliases_sorted(store: &dyn Store, eid: &str) -> Result<Vec<String>> {
    let mut a = store.aliases_of(eid)?;
    a.sort_dyn();
    a.dedup();
    Ok(a)
}

fn entity_row(store: &dyn Store, eid: &str) -> Result<Option<(String, String, Option<String>)>> {
    Ok(store
        .query(
            "SELECT type_id, name, definition FROM entities WHERE entity_id=?",
            &[json!(eid)],
        )?
        .first()
        .map(|r| {
            (
                row_str(r, "type_id").unwrap_or("").to_string(),
                row_str(r, "name").unwrap_or("").to_string(),
                row_str(r, "definition").map(str::to_string),
            )
        }))
}

/// The forms of the source the target takes: its aliases, its name and its id (casefold-distinct, sorted).
fn source_forms(store: &dyn Store, from: &str, name: &str) -> Result<Vec<String>> {
    let mut out = aliases_sorted(store, from)?;
    out.push(name.to_string());
    out.push(from.to_string());
    let mut seen = BTreeSet::new();
    out.retain(|a| !py_strip(a).is_empty() && seen.insert(casefold(a)));
    out.sort_dyn();
    Ok(out)
}

/// The `merge` event of a request.
fn event(
    r: &MergeRequest<'_>,
    kind: &str,
    name: &str,
    aliases: &[String],
    actor: Option<&str>,
    decided_at: &str,
) -> Result<Map<String, Value>> {
    let mid = stable_id(
        "merge",
        &[
            Part::Str(r.from),
            Part::Str(r.into),
            Part::Str(&py_json_dumps(&json!(aliases))),
        ],
        24,
    )
    .map_err(|f| fault(&f))?;
    let mut ev = Map::new();
    for (k, v) in [
        ("status", json!("merge")),
        ("merge_id", json!(mid)),
        ("entity_id", json!(r.from)),
        ("into_entity_id", json!(r.into)),
        ("kind", json!(kind)),
        ("name", json!(name)),
        ("aliases", json!(aliases)),
        ("reason", json!(py_strip(r.reason))),
        ("evidence", Value::Array(r.evidence.clone())),
        ("actor", json!(actor)),
        ("decided_at", json!(decided_at)),
        ("flagged", json!(true)),
    ] {
        ev.insert(k.into(), v);
    }
    Ok(ev)
}

/// What [`apply_merge`] did to the registry tables.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MergeApplied {
    /// the forms the target did not have before (the ones `undo` takes away from it)
    pub added: Vec<String>,
    /// whether the source entity existed (and was deleted)
    pub deleted: bool,
}

/// Apply one `merge` event to the registry tables (idempotent; the replay calls it): every form of the source (its aliases, name
/// and id, and the forms the event lists) becomes an alias of the target, and the source entity and its aliases are deleted. A
/// merge whose target is gone does nothing.
pub fn apply_merge(store: &dyn Store, ev: &Map<String, Value>) -> Result<MergeApplied> {
    let (Some(from), Some(into)) = (text(ev, "entity_id"), text(ev, "into_entity_id")) else {
        return Err(err(
            ErrorCode::InvalidRequest,
            "merge event without entity_id / into_entity_id",
            json!({}),
        ));
    };
    if from == into || store.entity_type(into)?.is_none() {
        return Ok(MergeApplied::default());
    }
    let have: BTreeSet<String> = store.aliases_of(into)?.iter().map(|a| casefold(a)).collect();
    let mut forms: Vec<String> = ev
        .get("aliases")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_string)
        .collect();
    let deleted = if let Some((_, name, _)) = entity_row(store, from)? {
        forms.extend(source_forms(store, from, &name)?);
        true
    } else {
        false
    };
    let ins = store
        .dialect()
        .insert_ignore("entity_aliases", &["entity_id", "alias"]);
    let mut added = Vec::new();
    let mut seen = BTreeSet::new();
    forms.sort_dyn();
    for a in forms {
        let key = casefold(&a);
        if py_strip(&a).is_empty() || !seen.insert(key.clone()) {
            continue;
        }
        if !have.contains(&key) {
            added.push(a.clone());
        }
        store.execute(&ins, &[json!(into), json!(a)])?;
    }
    if deleted {
        store.execute("DELETE FROM entity_aliases WHERE entity_id=?", &[json!(from)])?;
        store.execute("DELETE FROM entities WHERE entity_id=?", &[json!(from)])?;
    }
    if let Some(mid) = text(ev, "merge_id") {
        let at = ev
            .get("decided_at")
            .filter(|v| tks_core::pyval::truthy(v))
            .cloned()
            .unwrap_or_else(|| json!("replayed"));
        store.execute(
            &store.dialect().insert_ignore(
                "entity_audit",
                &[
                    "audit_id",
                    "entity_id",
                    "action",
                    "old_value",
                    "new_value",
                    "created_at",
                ],
            ),
            &[
                json!(mid),
                json!(into),
                json!("merge"),
                json!(from),
                json!(py_json_dumps(&json!(added))),
                at,
            ],
        )?;
    }
    Ok(MergeApplied { added, deleted })
}

/// Bind every row of [`ROW_COLS`] that names `from` to `into`; returns `[[table, key, column], ...]` in order.
fn rebind_rows(store: &dyn Store, from: &str, into: &str) -> Result<Vec<Value>> {
    let mut out = Vec::new();
    for (table, key, col) in ROW_COLS {
        if !store.has_table(table)? || !store.has_column(table, col)? {
            continue;
        }
        for r in store.query(
            &format!("SELECT {key} AS k FROM {table} WHERE {col}=? ORDER BY {key}"),
            &[json!(from)],
        )? {
            let Some(k) = row_str(&r, "k") else { continue };
            store.execute(
                &format!("UPDATE {table} SET {col}=? WHERE {key}=?"),
                &[json!(into), json!(k)],
            )?;
            out.push(json!([table, k, col]));
        }
    }
    Ok(out)
}

/// Count of the rebound rows by `table.column`.
fn tally(rows: &[Value]) -> Map<String, Value> {
    let mut m: std::collections::BTreeMap<String, i64> = std::collections::BTreeMap::new();
    for r in rows {
        let t = r.get(0).and_then(Value::as_str).unwrap_or("");
        let c = r.get(2).and_then(Value::as_str).unwrap_or("");
        *m.entry(format!("{t}.{c}")).or_default() += 1;
    }
    m.into_iter().map(|(k, v)| (k, json!(v))).collect()
}

/// `merge.apply`: validate, write the registry event and apply it with the row rebinds. `dry_run`: computed and rolled back.
///
/// # Errors
/// `INVALID_REQUEST` without a reason, for the same entity twice, or for two entity types; `NOT_FOUND` for an unknown entity;
/// the store's errors.
pub fn apply(store: &dyn Store, log_path: &Path, r: &MergeRequest<'_>) -> Result<Value> {
    apply_with(store, log_path, r, &mut |_| Ok(()))
}

/// [`apply`], with `before_commit` called on the output of a real (not dry-run) merge after the log line is written and before the
/// commit: an error from it rolls the store and the log back (the CLI writes its undo file there, D3F-7 / ED-6).
///
/// # Errors
/// As [`apply`], and `before_commit`'s error.
#[allow(clippy::too_many_lines)] // one unit of work: validate, rebind, log, sink, commit
pub fn apply_with(
    store: &dyn Store,
    log_path: &Path,
    r: &MergeRequest<'_>,
    before_commit: &mut dyn FnMut(&Value) -> Result<()>,
) -> Result<Value> {
    if py_strip(r.reason).is_empty() {
        return Err(err(
            ErrorCode::InvalidRequest,
            "merge: a reason is required (it is the evidence a reviewer reads)",
            json!({"field": "reason"}),
        ));
    }
    if r.from == r.into {
        return Err(err(
            ErrorCode::InvalidRequest,
            "merge: --from and --into name the same entity",
            json!({"field": "into"}),
        ));
    }
    let Some((kind, name, definition)) = entity_row(store, r.from)? else {
        return Err(err(
            ErrorCode::NotFound,
            format!("merge: no entity {}", py_repr_str(r.from)),
            json!({"entity_id": r.from}),
        ));
    };
    let Some((into_kind, _, _)) = entity_row(store, r.into)? else {
        return Err(err(
            ErrorCode::NotFound,
            format!("merge: no entity {}", py_repr_str(r.into)),
            json!({"entity_id": r.into}),
        ));
    };
    if kind != into_kind {
        return Err(err(
            ErrorCode::InvalidRequest,
            format!(
                "merge: {} is a {kind} and {} a {into_kind}; retype one first",
                py_repr_str(r.from),
                py_repr_str(r.into)
            ),
            json!({"field": "into", "types": [kind, into_kind]}),
        ));
    }
    // the source's alias rows as they are (the undo gives back exactly these); the target takes them, the name and the id
    let aliases = aliases_sorted(store, r.from)?;
    let mut ev = event(
        r,
        &kind,
        &name,
        &aliases,
        store.actor().as_deref(),
        &store.now_iso(),
    )?;
    store.begin()?;
    #[allow(clippy::type_complexity)]
    let step = (|| -> Result<(MergeApplied, Vec<Value>, Vec<Value>, Vec<Value>, Vec<Value>, Vec<String>)> {
        // facts first, while the source still exists (a fact side keeps its row when the target already has that fact)
        let (facts, kept, folded) = rebind_facts(store, r.from, r.into)?;
        let rows = rebind_rows(store, r.from, r.into)?;
        let res = apply_merge(store, &ev)?;
        // M-2: the target's facts that already named a form it takes (none of them was written after the merge)
        let before = crate::facts::naming_on(store, r.into, &res.added, &facts)?;
        Ok((res, rows, facts, kept, folded, before))
    })();
    let (res, rows, facts, kept, folded, named_before) = match step {
        Ok(v) => v,
        Err(e) => {
            let _ = store.rollback();
            return Err(e);
        }
    };
    ev.insert("added".into(), json!(res.added));
    if definition.is_some() {
        ev.insert("definition".into(), json!(definition));
    }
    ev.insert("rebound_rows".into(), Value::Array(rows.clone()));
    if !facts.is_empty() {
        ev.insert("rebound_facts".into(), Value::Array(facts.clone()));
    }
    if !folded.is_empty() {
        ev.insert("folded_facts".into(), Value::Array(folded.clone()));
    }
    if !named_before.is_empty() {
        ev.insert("facts_named_before".into(), json!(named_before));
    }
    let summary = json!({"from": r.from, "into": r.into, "added": res.added, "rows": tally(&rows), "facts": facts.len(),
                         "facts_folded": folded.iter().map(|f| json!({"fact_id": f["row"]["fact_id"], "into": f["into"]})).collect::<Vec<_>>(),
                         "facts_kept": kept});
    if r.dry_run {
        store.rollback()?;
        let mut out = Map::new();
        out.insert("dry_run".into(), json!(true));
        out.insert("merge_id".into(), ev["merge_id"].clone());
        for (k, v) in summary.as_object().into_iter().flatten() {
            out.insert(k.clone(), v.clone());
        }
        out.insert("rebound_facts".into(), Value::Array(facts));
        // E-1: the forms the target would take that already fold onto a third entity's name (reported, never refused)
        let hits = crate::collisions::folded_collisions(store, &res.added, &[r.from, r.into])?;
        out.insert(
            "collisions".into(),
            Value::Array(hits.iter().map(crate::collisions::Collision::to_json).collect()),
        );
        return Ok(Value::Object(out));
    }
    if let Err(e) = append_in(log_path, &[Value::Object(ev.clone())], store) {
        let _ = store.rollback();
        return Err(e);
    }
    let mut out = summary.as_object().cloned().unwrap_or_default();
    out.insert("merge_id".into(), ev["merge_id"].clone());
    out.insert(
        "rebound_facts".into(),
        ev.get("rebound_facts").cloned().unwrap_or(json!([])),
    );
    let out = Value::Object(out);
    if let Err(e) = before_commit(&out) {
        let _ = store.rollback();
        return Err(e);
    }
    store.commit()?;
    Ok(out)
}

/// Every confirmed fact side bound to `from` goes to `into` (SF-1's rekey). A row naming `from` on both sides moves both. A row
/// whose new id already exists (the target holds the same fact) stays and is listed in the second value.
#[allow(clippy::type_complexity)]
fn rebind_facts(store: &dyn Store, from: &str, into: &str) -> Result<(Vec<Value>, Vec<Value>, Vec<Value>)> {
    let mut out = Vec::new();
    let mut kept = Vec::new();
    let mut folded = Vec::new();
    if !store.has_table("facts")? {
        return Ok((out, kept, folded));
    }
    for side in ["subject", "object"] {
        let col = if side == "subject" {
            "subject"
        } else {
            "object_entity_id"
        };
        let rows = store.query(
            &format!("SELECT * FROM facts WHERE {col}=? ORDER BY fact_id"),
            &[json!(from)],
        )?;
        for r in rows {
            let old = row_str(&r, "fact_id").unwrap_or("").to_string();
            match crate::facts::rekey_row(store, &r, side, into)? {
                Some((nid, refs)) => {
                    out.push(
                        json!({"old": old, "new": nid, "side": side, "from": from, "to": into, "refs": refs}),
                    );
                }
                // the target already holds this fact (the same claim of the same document, extracted under both names): the
                // row folds into it when nothing references it (the undo re-inserts it), else it stays and is reported
                None if !crate::facts::referenced(store, &old)? => {
                    let nid = crate::facts::id_with(&r, side, into);
                    store.execute("DELETE FROM facts WHERE fact_id=?", &[json!(old)])?;
                    folded.push(json!({"row": Value::Object(r.clone()), "into": nid, "side": side}));
                }
                None => kept.push(json!({"fact_id": old, "side": side})),
            }
        }
    }
    Ok((out, kept, folded))
}

/// `[(raw line, event)]` of the live `merge` events of the log, oldest first.
pub fn events(log_path: &Path) -> Result<Vec<(String, Map<String, Value>)>> {
    let evs = read(log_path, false)?;
    Ok(crate::events::live(&evs)
        .into_iter()
        .filter(|e| e.status() == Some("merge"))
        .map(|e| (e.raw.clone(), e.ev.clone()))
        .collect())
}

/// Give the source back: re-create the entity with its aliases, take from the target the forms the merge added, bind back exactly
/// the rows and facts the merge rebound (those still on the target), re-insert the folded duplicates, and append a `revert` of the
/// merge. The answer names, for rows, facts and folded facts, how many were restored of how many recorded and which were skipped
/// (changed since the merge). `UNDO_BLOCKED` (unless `force`) while a later live event uses the source or one of its forms (M-1),
/// or while confirmed facts the merge did not record name a form it gave the target (M-2: written after the merge, they would
/// stay on the target).
///
/// # Errors
/// `NOT_FOUND` for an unknown merge id; `UNDO_BLOCKED`; the store's errors.
#[allow(clippy::many_single_char_names, clippy::too_many_lines)] // one unit of work: check, revert, restore, report
pub fn undo(store: &dyn Store, log_path: &Path, merge_id: &str, force: bool) -> Result<Value> {
    let evs = read(log_path, true)?;
    let mid = json!(merge_id);
    let found = find(&evs, "merge", &[("merge_id", &mid)]);
    let Some(e) = found.last() else {
        return Err(err(
            ErrorCode::NotFound,
            format!("no merge {} in the registry log", py_repr_str(merge_id)),
            json!({"merge_id": merge_id}),
        ));
    };
    let ev = e.ev.clone();
    let event_id = e.event_id.clone();
    let s = |k: &str| text(&ev, k).unwrap_or("").to_string();
    let (from, into, kind, name) = (s("entity_id"), s("into_entity_id"), s("kind"), s("name"));
    let arr = |k: &str| -> Vec<Value> { ev.get(k).and_then(Value::as_array).cloned().unwrap_or_default() };
    let (aliases, added, rows, facts, folded) = (
        arr("aliases"),
        arr("added"),
        arr("rebound_rows"),
        arr("rebound_facts"),
        arr("folded_facts"),
    );
    // M-2 (D3F-8 / SF-2's rule): facts on the target naming a form the undo takes back, recorded neither as rebound nor as there
    // before the merge
    let forms: Vec<String> = added
        .iter()
        .filter_map(Value::as_str)
        .map(str::to_string)
        .collect();
    let before: BTreeSet<&str> = ev
        .get("facts_named_before")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    let stray: Vec<String> = crate::facts::naming_on(store, &into, &forms, &facts)?
        .into_iter()
        .filter(|f| !before.contains(f.as_str()))
        .collect();
    if !stray.is_empty() && !force {
        return Err(err(
            ErrorCode::UndoBlocked,
            format!(
                "{} confirmed fact(s) on {into} name a form this merge gave it and were written after it; the undo would leave them \
                 on {into} while the name goes back to {from}: pass force and re-extract or rebind them afterwards",
                stray.len()
            ),
            json!({"facts": stray, "merge_id": merge_id, "entity_id": into}),
        ));
    }
    let res = in_transaction(store, || {
        let rv = revert(
            store,
            log_path,
            std::slice::from_ref(&event_id),
            "entities.merge.undo",
            &RevertOpts {
                reason: Some(&format!("undo merge {merge_id}")),
                force,
                ..RevertOpts::default()
            },
        )?;
        let d = store.dialect();
        store.execute(
            &d.insert_ignore("entities", &["entity_id", "type_id", "name"]),
            &[json!(from), json!(kind), json!(name)],
        )?;
        if let Some(def) = text(&ev, "definition") {
            store.set_definition(&from, Some(def))?;
        }
        let ins = d.insert_ignore("entity_aliases", &["entity_id", "alias"]);
        for a in aliases.iter().filter_map(Value::as_str) {
            store.execute(&ins, &[json!(from), json!(a)])?;
        }
        for a in &forms {
            store.execute(
                "DELETE FROM entity_aliases WHERE entity_id=? AND alias=?",
                &[json!(into), json!(a)],
            )?;
        }
        // M-4: each recorded row goes back only while it is still on the target; the others are named
        let mut rows_back = 0;
        let mut rows_skipped = Vec::new();
        for r in rows.iter().rev() {
            let g = |i: usize| r.get(i).and_then(Value::as_str).unwrap_or("");
            let (table, key, col) = (g(0), g(1), g(2));
            let n = match ROW_COLS.iter().find(|(t, _, c)| *t == table && *c == col) {
                Some(&(t, kc, c)) => store.execute(
                    &format!("UPDATE {t} SET {c}=? WHERE {kc}=? AND {c}=?"),
                    &[json!(from), json!(key), json!(into)],
                )?,
                None => 0,
            };
            if n > 0 {
                rows_back += n;
            } else {
                rows_skipped.push(r.clone());
            }
        }
        rows_skipped.reverse();
        let mut facts_back = 0;
        let mut facts_skipped = Vec::new();
        for rec in facts.iter().rev() {
            if crate::facts::restore(store, std::slice::from_ref(rec))? > 0 {
                facts_back += 1;
            } else {
                facts_skipped.push(rec.get("new").cloned().unwrap_or(Value::Null));
            }
        }
        facts_skipped.reverse();
        let mut folded_back = 0;
        let mut folded_skipped = Vec::new();
        for f in &folded {
            let Some(row) = f.get("row").and_then(Value::as_object) else {
                continue;
            };
            let cols: Vec<&str> = row.keys().map(String::as_str).collect();
            // M-3: the dialect's insert-ignore (a constraint failure is an error, not a dropped row)
            let n = store.execute(
                &d.insert_ignore("facts", &cols),
                &row.values().cloned().collect::<Vec<_>>(),
            )?;
            if n > 0 {
                folded_back += n;
            } else {
                folded_skipped.push(row.get("fact_id").cloned().unwrap_or(Value::Null));
            }
        }
        store.execute("DELETE FROM entity_audit WHERE audit_id=?", &[json!(merge_id)])?;
        let part = |back: usize, recorded: usize, skipped: Vec<Value>| json!({"restored": back, "recorded": recorded, "skipped": skipped});
        Ok(json!({"merge_id": merge_id, "event_id": event_id,
                  "revert_id": rv.as_ref().and_then(|m| m.get("event_id")).cloned().unwrap_or(Value::Null),
                  "restored": from,
                  "rows": part(rows_back, rows.len(), rows_skipped),
                  "facts": part(facts_back, facts.len(), facts_skipped),
                  "facts_folded": part(folded_back, folded.len(), folded_skipped)}))
    })?;
    Ok(res)
}
