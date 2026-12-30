//! Undo of single registry events that have no review decision behind them (`registry_events._undo_answer`, `_undo_retype`,
//! `restore_claim`), and the id of a claim dismissal (`junk_event_id`).

use crate::events::find;
use crate::log::{Event, REVERT, read, reverted_ids};
use crate::write::{RevertOpts, revert};
use crate::{Result, err, fault, k, text, truthy};
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::path::Path;
use tks_core::ErrorCode;
use tks_core::ids::{Part, clarification_id, stable_id};
use tks_core::pyval::py_repr_str;
use tks_store::{Store, in_transaction, row_i64, row_str};

/// The statuses of a human answer.
pub const ANSWERS: [&str; 3] = ["alias", "new_entity", "noise"];

/// Where the log and the seed live.
#[derive(Debug, Clone, Copy)]
pub struct Paths<'a> {
    pub log_path: &'a Path,
    pub corpus_dir: &'a Path,
}

fn revert_id(rv: Option<&serde_json::Map<String, Value>>) -> Value {
    rv.and_then(|m| m.get("event_id")).cloned().unwrap_or(Value::Null)
}

/// The newest live human answer for the same surface BEFORE event index `idx` (what the replay leaves in the clarification row).
fn surface_answer_before<'a>(events: &'a [Event], idx: usize, rv: &BTreeSet<String>) -> Option<&'a Event> {
    let key = k(events[idx].ev.get("surface"));
    events[..idx].iter().rev().find(|x| {
        !rv.contains(&x.event_id)
            && x.status().is_some_and(|s| ANSWERS.contains(&s))
            && !truthy(x.ev.get("auto"))
            && !truthy(x.ev.get("extra"))
            && k(x.ev.get("surface")) == key
    })
}

/// The aliases (casefold) seed.json gives `eid`, plus its own id; empty when it is not a seed entity.
pub fn seed_aliases(corpus_dir: &Path, eid: &str) -> BTreeSet<String> {
    let Ok(text) = std::fs::read_to_string(corpus_dir.join("seed.json")) else {
        return BTreeSet::new();
    };
    let Ok(Value::Object(data)) = tks_core::json::parse_str(&text) else {
        return BTreeSet::new();
    };
    for group in data.values() {
        if let Some(e) = group.get(eid) {
            let mut out: BTreeSet<String> = e
                .get("aliases")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .map(|a| k(Some(a)))
                .collect();
            out.insert(k(Some(&json!(eid))));
            return out;
        }
    }
    BTreeSet::new()
}

fn alias_given_elsewhere(
    p: Paths<'_>,
    events: &[Event],
    idx: usize,
    rv: &BTreeSet<String>,
    eid: &str,
    surface: &str,
) -> bool {
    let sk = k(Some(&json!(surface)));
    if seed_aliases(p.corpus_dir, eid).contains(&sk) {
        return true;
    }
    events.iter().enumerate().any(|(i, x)| {
        i != idx
            && !rv.contains(&x.event_id)
            && matches!(x.status(), Some("alias" | "new_entity"))
            && x.get_str("entity_id") == Some(eid)
            && k(x.ev.get("surface")) == sk
    })
}

fn count(store: &dyn Store, sql: &str, eid: &str) -> Result<i64> {
    Ok(store
        .query(sql, &[json!(eid), json!(eid)])?
        .first()
        .and_then(|r| row_i64(r, "n"))
        .unwrap_or(0))
}

/// An `alias` / `new_entity` / `noise` answer with no review decision behind it: the registry rows it made are removed and the
/// clarification row goes back to the answer before it (or open). Facts it let through stay promoted until the stored answers
/// are replayed (`rebind_needed`).
#[allow(clippy::too_many_lines)] // one function in the reference
pub fn undo_answer(
    store: &dyn Store,
    p: Paths<'_>,
    events: &[Event],
    idx: usize,
    force: bool,
) -> Result<Value> {
    let e = &events[idx];
    let rv = reverted_ids(events);
    let st = e.status().unwrap_or("");
    let eid = text(&e.ev, "entity_id").filter(|s| !s.is_empty());
    let surface = text(&e.ev, "surface").filter(|s| !s.is_empty());
    if st == "new_entity"
        && !force
        && let Some(eid) = eid
        && !seed_aliases(p.corpus_dir, eid).contains(&k(Some(&json!(eid))))
    {
        let n = count(
            store,
            "SELECT COUNT(*) AS n FROM facts WHERE subject=? OR object_entity_id=? ORDER BY 1",
            eid,
        )?;
        let c = if store.has_table("commitments")? {
            count(
                store,
                "SELECT COUNT(*) AS n FROM commitments WHERE owner_entity_id=? OR subject_entity_id=? ORDER BY 1",
                eid,
            )?
        } else {
            0
        };
        if n > 0 || c > 0 {
            return Err(err(
                ErrorCode::UndoBlocked,
                format!(
                    "entity {} is named by {n} fact(s) and {c} commitment(s); undo those decisions first, or pass force and replay the stored answers",
                    py_repr_str(eid)
                ),
                json!({"entity_id": eid, "facts": n, "commitments": c}),
            ));
        }
    }
    let shown = surface.map_or_else(|| "None".to_string(), py_repr_str);
    in_transaction(store, || {
        let rvev = revert(
            store,
            p.log_path,
            std::slice::from_ref(&e.event_id),
            "registry.undo",
            &RevertOpts {
                reason: Some(&format!("undo {st} {shown}")),
                force,
                ..RevertOpts::default()
            },
        )?;
        let mut removed: Vec<String> = Vec::new();
        if let (true, Some(eid), Some(surface)) = (matches!(st, "alias" | "new_entity"), eid, surface)
            && !alias_given_elsewhere(p, events, idx, &rv, eid, surface)
        {
            let sk = k(Some(&json!(surface)));
            for a in store.aliases_of(eid)? {
                if k(Some(&json!(a))) == sk && a != eid {
                    store.execute(
                        "DELETE FROM entity_aliases WHERE entity_id=? AND alias=?",
                        &[json!(eid), json!(a)],
                    )?;
                    removed.push(a);
                }
            }
        }
        let mut deleted = Value::Null;
        if let (true, Some(eid)) = (st == "new_entity", eid) {
            let other = events.iter().enumerate().any(|(i, x)| {
                i != idx
                    && !rv.contains(&x.event_id)
                    && x.status() == Some("new_entity")
                    && x.get_str("entity_id") == Some(eid)
            });
            if seed_aliases(p.corpus_dir, eid).is_empty() && !other {
                store.execute("DELETE FROM entity_aliases WHERE entity_id=?", &[json!(eid)])?;
                store.execute("DELETE FROM entities WHERE entity_id=?", &[json!(eid)])?;
                deleted = json!(eid);
            }
        }
        if let (true, Some(surface)) = (st == "noise", surface) {
            let sk = k(Some(&json!(surface)));
            let other = events.iter().enumerate().any(|(i, x)| {
                i != idx
                    && !rv.contains(&x.event_id)
                    && x.status() == Some("noise")
                    && k(x.ev.get("surface")) == sk
            });
            if !other {
                store.execute("DELETE FROM ignore_surfaces WHERE surface=?", &[json!(surface)])?;
            }
        }
        if let Some(surface) = surface
            && !truthy(e.ev.get("auto"))
            && !truthy(e.ev.get("extra"))
        {
            let cid = clarification_id(surface);
            match surface_answer_before(events, idx, &rv) {
                None => {
                    store.execute(
                            "UPDATE clarifications SET status='open', entity_id=NULL, kind=NULL, resolved_at=NULL WHERE id=? AND status<>'auto'",
                            &[json!(cid)],
                        )?;
                }
                Some(prev) => {
                    let pst = prev.ev.get("status").cloned().unwrap_or(Value::Null);
                    let kind = if prev.status() == Some("new_entity") {
                        prev.ev.get("kind").cloned().unwrap_or(Value::Null)
                    } else {
                        Value::Null
                    };
                    store.execute(
                            "UPDATE clarifications SET status=?, entity_id=?, kind=? WHERE id=? AND status<>'auto'",
                            &[pst, prev.ev.get("entity_id").cloned().unwrap_or(Value::Null), kind, json!(cid)],
                        )?;
                }
            }
        }
        Ok(
            json!({"event_id": e.event_id, "revert_id": revert_id(rvev.as_ref()), "aliases_removed": removed,
                  "entity_deleted": deleted, "rebind_needed": true}),
        )
    })
}

/// Give the entity its type before this retype. Facts promoted under the new type stay until the stored answers are replayed.
pub fn undo_retype(
    store: &dyn Store,
    p: Paths<'_>,
    events: &[Event],
    idx: usize,
    force: bool,
) -> Result<Value> {
    let e = &events[idx];
    let eid = text(&e.ev, "entity_id").unwrap_or("");
    let kind = text(&e.ev, "kind");
    let Some(cur) = store.entity_type(eid)? else {
        return Err(err(
            ErrorCode::NotFound,
            format!("no entity {}", py_repr_str(eid)),
            json!({"entity_id": eid}),
        ));
    };
    if Some(cur.as_str()) != kind {
        return Err(err(
            ErrorCode::UndoBlocked,
            format!(
                "{eid} is a {cur} now, not the {} this retype made",
                kind.unwrap_or("None")
            ),
            json!({"entity_id": eid, "type": cur}),
        ));
    }
    let kind = kind.unwrap_or("");
    let rows = store.query(
        "SELECT old_value FROM entity_audit WHERE entity_id=? AND action='retype' AND new_value=? ORDER BY created_at DESC, audit_id DESC",
        &[json!(eid), json!(kind)],
    )?;
    let Some(old) = rows
        .first()
        .and_then(|r| row_str(r, "old_value"))
        .filter(|s| !s.is_empty())
        .map(str::to_string)
    else {
        return Err(err(
            ErrorCode::NotFound,
            format!("no audit row records the type of {eid} before this retype"),
            json!({"entity_id": eid}),
        ));
    };
    let rv = reverted_ids(events);
    let keep_rows = events[..idx].iter().any(|x| {
        !rv.contains(&x.event_id)
            && x.status() == Some("retype")
            && x.get_str("entity_id") == Some(eid)
            && x.get_str("kind") == Some(kind)
    });
    in_transaction(store, || {
        let rvev = revert(
            store,
            p.log_path,
            std::slice::from_ref(&e.event_id),
            "entities.retype.undo",
            &RevertOpts {
                reason: Some(&format!("undo retype {eid} -> {kind}")),
                force,
                ..RevertOpts::default()
            },
        )?;
        store.execute(
            "UPDATE entities SET type_id=? WHERE entity_id=?",
            &[json!(old), json!(eid)],
        )?;
        if !keep_rows {
            store.execute(
                "DELETE FROM entity_audit WHERE entity_id=? AND action='retype' AND old_value=? AND new_value=?",
                &[json!(eid), json!(old), json!(kind)],
            )?;
        }
        Ok(
            json!({"event_id": e.event_id, "revert_id": revert_id(rvev.as_ref()), "entity_id": eid, "old": kind, "new": old,
                  "rebind_needed": true}),
        )
    })
}

/// `facts.restore`: the dismissal (`junk`) of a claim is withdrawn; its rows fold again. `only`: restrict to these event ids.
pub fn restore_claim(
    store: &dyn Store,
    log_path: &Path,
    claim_key: &str,
    only: Option<&[String]>,
) -> Result<Value> {
    let events = read(log_path, true)?;
    let ck = json!(claim_key);
    let mut ids: Vec<String> = find(&events, "junk", &[("claim_key", &ck)])
        .into_iter()
        .map(|e| e.event_id.clone())
        .collect();
    if let Some(only) = only {
        ids.retain(|i| only.contains(i));
    }
    let have = store.query(
        "SELECT event_id FROM events WHERE kind='JUNK' AND claim_key=? ORDER BY event_id",
        &[json!(claim_key)],
    )?;
    if ids.is_empty() && have.is_empty() {
        return Err(err(
            ErrorCode::NotFound,
            format!("claim {} is not dismissed", py_repr_str(claim_key)),
            json!({"claim_key": claim_key}),
        ));
    }
    in_transaction(store, || {
        let rvev = if ids.is_empty() {
            None
        } else {
            revert(
                store,
                log_path,
                &ids,
                "facts.restore",
                &RevertOpts {
                    reason: Some(&format!("restore {claim_key}")),
                    ..RevertOpts::default()
                },
            )?
        };
        store.execute(
            "DELETE FROM events WHERE kind='JUNK' AND claim_key=?",
            &[json!(claim_key)],
        )?;
        Ok(json!({"restored": claim_key, "event_ids": ids, "revert_id": revert_id(rvev.as_ref())}))
    })
}

/// The id of a dismissal of `claim_key`: the live dismissal's own when there is one, else `stable_id("junk", claim)` the first
/// time and a counted id after a restore.
pub fn junk_event_id(log_path: &Path, claim_key: &str) -> Result<String> {
    let all = read(log_path, false)?;
    let evs: Vec<&Event> = all
        .iter()
        .filter(|e| e.status() == Some("junk") && e.get_str("claim_key") == Some(claim_key))
        .collect();
    let rv = if evs.is_empty() {
        BTreeSet::new()
    } else {
        reverted_ids(&all)
    };
    if let Some(e) = evs.iter().find(|e| !rv.contains(&e.event_id)) {
        return Ok(e.event_id.clone());
    }
    let id = if evs.is_empty() {
        stable_id("junk", &[Part::Str(claim_key)], 24)
    } else {
        stable_id(
            "junk",
            &[
                Part::Str(claim_key),
                Part::Int(i128::try_from(evs.len()).unwrap_or(0)),
            ],
            24,
        )
    };
    id.map_err(|f| fault(&f))
}

/// Is the event a compensating one?
#[must_use]
pub fn is_revert(e: &Event) -> bool {
    e.status() == Some(REVERT)
}
