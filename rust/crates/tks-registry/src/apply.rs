//! Registry-table writers of `split` and `alias_remove` events (`tks/registry_apply.py` `apply_split`, `apply_alias_remove`),
//! shared by the live operations ([`crate::split`], [`crate::alias_guard`]) and the registry replay (`tks-engine` seed).

use crate::{Result, err, py_strip, text};
use serde_json::{Map, Value, json};
use std::collections::BTreeSet;
use tks_core::ErrorCode;
use tks_core::SortDyn;
use tks_core::pyval::{py_json_dumps, py_repr, py_repr_str};
use tks_store::{Store, row_str};
use tks_textnorm::casefold;

/// The entity types a split may give the new entity (`registry_apply.TYPES`).
pub const TYPES: [&str; 5] = ["Person", "Team", "Service", "Project", "Concept"];

fn aliases_ordered(store: &dyn Store, eid: &str) -> Result<Vec<String>> {
    Ok(store
        .query(
            "SELECT alias FROM entity_aliases WHERE entity_id=? ORDER BY alias",
            &[json!(eid)],
        )?
        .iter()
        .filter_map(|r| row_str(r, "alias").map(str::to_string))
        .collect())
}

fn need<'a>(ev: &'a Map<String, Value>, key: &str) -> Result<&'a str> {
    text(ev, key).ok_or_else(|| {
        err(
            ErrorCode::InvalidRequest,
            format!("registry event without {key}"),
            json!({"field": key}),
        )
    })
}

fn audit(
    store: &dyn Store,
    id: &str,
    eid: &str,
    action: &str,
    old: Option<&str>,
    new: Option<&str>,
    at: &Value,
) -> Result<()> {
    let sql = store.dialect().insert_ignore(
        "entity_audit",
        &[
            "audit_id",
            "entity_id",
            "action",
            "old_value",
            "new_value",
            "created_at",
        ],
    );
    let at = if tks_core::pyval::truthy(at) {
        at.clone()
    } else {
        json!("replayed")
    };
    store.execute(
        &sql,
        &[json!(id), json!(eid), json!(action), json!(old), json!(new), at],
    )?;
    Ok(())
}

/// What [`apply_split`] did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SplitApplied {
    pub created: bool,
    pub moved: Vec<String>,
    pub missing: Vec<Value>,
}

/// Apply one `split` event to the registry tables (idempotent; the replay calls it). `check` (the live operation): refuse an
/// unknown source, an existing new entity, an alias the source does not have, moving the source id.
#[allow(clippy::too_many_lines)] // one function in the reference; the checks and the writes read best together
pub fn apply_split(store: &dyn Store, ev: &Map<String, Value>, check: bool) -> Result<SplitApplied> {
    let src = need(ev, "entity_id")?;
    let new = need(ev, "new_entity_id")?;
    let kind = ev.get("kind").cloned().unwrap_or(Value::Null);
    let all_aliases: Vec<Value> = ev
        .get("aliases")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    if store.entity_type(src)?.is_none() {
        if check {
            return Err(err(
                ErrorCode::NotFound,
                format!("split: no entity {}", py_repr_str(src)),
                json!({"entity_id": src}),
            ));
        }
        return Ok(SplitApplied {
            created: false,
            moved: Vec::new(),
            missing: all_aliases,
        });
    }
    let kind = kind.as_str().filter(|k| TYPES.contains(k)).ok_or_else(|| {
        err(
            ErrorCode::InvalidRequest,
            "split: type must be one of ['Person', 'Team', 'Service', 'Project', 'Concept']",
            json!({"field": "kind"}),
        )
    })?;
    let mut have: std::collections::HashMap<String, String> = std::collections::HashMap::new();
    for a in aliases_ordered(store, src)? {
        have.insert(casefold(&a), a);
    }
    let want: Vec<&str> = all_aliases
        .iter()
        .filter_map(Value::as_str)
        .filter(|a| !py_strip(a).is_empty())
        .collect();
    let missing: Vec<Value> = want
        .iter()
        .filter(|a| !have.contains_key(&casefold(a)))
        .map(|a| json!(a))
        .collect();
    if check {
        if store.entity_type(new)?.is_some() {
            return Err(err(
                ErrorCode::EntityExists,
                format!("split: entity {} already exists", py_repr_str(new)),
                json!({"entity_id": new}),
            ));
        }
        if !missing.is_empty() {
            return Err(err(
                ErrorCode::InvalidRequest,
                format!(
                    "split: {} are not aliases of {}",
                    py_repr(&Value::Array(missing.clone())),
                    py_repr_str(src)
                ),
                json!({"field": "aliases", "missing": missing}),
            ));
        }
        let src_key = casefold(src);
        if want.iter().any(|a| casefold(a) == src_key) {
            return Err(err(
                ErrorCode::InvalidRequest,
                "split: the source entity id cannot move",
                json!({"field": "aliases"}),
            ));
        }
    }
    let created = store.entity_type(new)?.is_none();
    let d = store.dialect();
    let name = ev
        .get("name")
        .filter(|v| tks_core::pyval::truthy(v))
        .cloned()
        .unwrap_or_else(|| json!(new));
    store.execute(
        &d.insert_ignore("entities", &["entity_id", "type_id", "name"]),
        &[json!(new), json!(kind), name],
    )?;
    let ins_alias = d.insert_ignore("entity_aliases", &["entity_id", "alias"]);
    store.execute(&ins_alias, &[json!(new), json!(new)])?;
    let mut moved = Vec::new();
    for a in &want {
        let key = casefold(a);
        if !have.contains_key(&key) {
            continue;
        }
        for cur in aliases_ordered(store, src)? {
            if casefold(&cur) == key {
                store.execute(
                    "DELETE FROM entity_aliases WHERE entity_id=? AND alias=?",
                    &[json!(src), json!(cur)],
                )?;
                store.execute(&ins_alias, &[json!(new), json!(cur)])?;
                moved.push(cur);
            }
        }
    }
    let mut sorted = moved.clone();
    sorted.sort_dyn();
    audit(
        store,
        need(ev, "split_id")?,
        new,
        "split",
        Some(src),
        Some(&py_json_dumps(&json!(sorted))),
        ev.get("decided_at").unwrap_or(&Value::Null),
    )?;
    Ok(SplitApplied {
        created,
        moved,
        missing,
    })
}

/// What [`apply_alias_remove`] did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AliasRemoved {
    pub removed: Vec<String>,
    pub missing: Vec<String>,
}

/// Apply one `alias_remove` event to the registry tables (idempotent; the replay calls it).
pub fn apply_alias_remove(store: &dyn Store, ev: &Map<String, Value>) -> Result<AliasRemoved> {
    let eid = need(ev, "entity_id")?;
    let want: BTreeSet<&str> = ev
        .get("aliases")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    let have = aliases_ordered(store, eid)?;
    let removed: Vec<String> = have
        .iter()
        .filter(|a| want.contains(a.as_str()) && a.as_str() != eid)
        .cloned()
        .collect();
    for a in &removed {
        store.execute(
            "DELETE FROM entity_aliases WHERE entity_id=? AND alias=?",
            &[json!(eid), json!(a)],
        )?;
    }
    let mut sorted = removed.clone();
    sorted.sort_dyn();
    audit(
        store,
        need(ev, "removal_id")?,
        eid,
        "alias_remove",
        Some(&py_json_dumps(&json!(sorted))),
        None,
        ev.get("decided_at").unwrap_or(&Value::Null),
    )?;
    let have_set: BTreeSet<&str> = have.iter().map(String::as_str).collect();
    let missing = want
        .iter()
        .filter(|a| !have_set.contains(*a))
        .map(|a| (*a).to_string())
        .collect();
    Ok(AliasRemoved { removed, missing })
}
