//! Batch payloads (reconcile -> apply): `tag_items`, `union_payload`, `split_for_apply`, `origin_chain`.

use super::Result;
use super::docs::{anchor_of, doc_row, meta_revision, revision_text};
use super::state::{dir_of, reused_chunks};
use super::statejson::read_json;
use serde_json::{Map, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use tks_store::{Store, row_i64};
use tks_workspace::Workspace;

/// Per revision: chunk id to `(from_revision, from_chunk)` of its `reuse.json`.
pub type OriginCache = BTreeMap<i64, BTreeMap<String, (Option<i64>, Option<String>)>>;

/// The revisions a chunk's answers were inherited through, nearest first: `[(r-1), (r-2), ...]` (empty for a chunk answered in `revision` itself).
pub fn origin_chain(doc_dir: &Path, revision: i64, chunk: &str, cache: &mut OriginCache) -> Vec<i64> {
    let mut out = Vec::new();
    let (mut rev, mut cid) = (revision, chunk.to_string());
    while rev > 1 {
        let hit = cache
            .entry(rev)
            .or_insert_with(|| reused_chunks(doc_dir, rev))
            .get(&cid)
            .cloned();
        let Some((Some(from_rev), from_chunk)) = hit.filter(|(r, _)| r.is_some_and(|r| r != 0)) else {
            break;
        };
        let Some(from_chunk) = from_chunk else { break };
        rev = from_rev;
        cid = from_chunk;
        out.push(rev);
    }
    out
}

/// Own items of a revision, tagged `revision` (>= 2). An item is inherited (dropped here) when a source chunk of it was answered in an EARLIER
/// revision that was reconciled itself; items without `sources` and items of new or changed chunks are own.
pub fn tag_items(
    items: &[Value],
    revision: i64,
    mut chain: impl FnMut(&str) -> Vec<i64>,
    reconciled_revs: &BTreeSet<i64>,
) -> Vec<Value> {
    let mut out = Vec::new();
    for it in items {
        let Some(m) = it.as_object() else {
            out.push(it.clone());
            continue;
        };
        let chunks: BTreeSet<&str> = m
            .get("sources")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(Value::as_str)
                    .filter_map(|s| s.split_once(':').map(|(_, c)| c))
                    .collect()
            })
            .unwrap_or_default();
        if chunks
            .iter()
            .any(|c| chain(c).iter().any(|r| reconciled_revs.contains(r)))
        {
            continue;
        }
        let mut t = m.clone();
        t.insert("revision".into(), Value::from(revision));
        out.push(Value::Object(t));
    }
    out
}

/// The batch payload of a multi-revision document: items of revision 1..N, each tagged (revision >= 2) and NOT re-emitted when inherited.
/// `key` = `responses` (facts + unresolved mentions) or `c_responses` (records + entities). The current revision's result is passed in memory;
/// the earlier ones are read from their `reconciled.json`.
#[must_use]
pub fn union_payload(doc_dir: &Path, current_rev: i64, current_result: &Value, key: &str) -> Value {
    let lists: &[&str] = if key == "responses" {
        &["facts"]
    } else {
        &["records", "entities"]
    };
    let mut per_rev: BTreeMap<i64, Value> = BTreeMap::new();
    per_rev.insert(current_rev, current_result.clone());
    for r in 1..current_rev {
        if let Some(rec) =
            read_json(&dir_of(doc_dir, r).join("reconciled.json")).filter(tks_core::pyval::truthy)
        {
            per_rev.insert(r, rec);
        }
    }
    let done: BTreeSet<i64> = per_rev.keys().copied().collect();
    let mut out: Map<String, Value> = lists
        .iter()
        .map(|k| ((*k).to_string(), Value::Array(Vec::new())))
        .collect();
    let mut mentions: Vec<Value> = Vec::new();
    for (r, res) in &per_rev {
        let mut cache = BTreeMap::new();
        for k in lists {
            let items: Vec<Value> = res.get(*k).and_then(Value::as_array).cloned().unwrap_or_default();
            let add = if *r == 1 {
                items
            } else {
                let mut others = done.clone();
                others.remove(r);
                tag_items(&items, *r, |c| origin_chain(doc_dir, *r, c, &mut cache), &others)
            };
            if let Some(Value::Array(a)) = out.get_mut(*k) {
                a.extend(add);
            }
        }
        for m in res
            .get("unresolved_mentions")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default()
        {
            if !mentions.contains(&m) {
                mentions.push(m);
            }
        }
    }
    if key == "responses" {
        out.insert("unresolved_mentions".into(), Value::Array(mentions));
    }
    Value::Object(out)
}

/// One group of [`split_for_apply`]: (manifest entry, text, answer object).
pub type Group = (Value, String, Value);

/// `[(meta_R, text_R, obj_R)]` for `extract apply` / `commitments apply`. A document with one revision (or an answer without tags) gives exactly
/// `[(meta, text, obj)]`: the old path. Otherwise one group per revision tag with that revision's text and anchor date as `meta.date`; `revision`
/// is set on meta for R >= 2 only. Untagged items are revision 1.
pub fn split_for_apply(
    store: &dyn Store,
    _ws: &Workspace,
    doc_id: &str,
    meta: &Value,
    text: &str,
    obj: &Value,
    lists: &[&str],
) -> Result<Vec<Group>> {
    let single = || vec![(meta.clone(), text.to_string(), obj.clone())];
    let Some(om) = obj.as_object() else {
        return Ok(single());
    };
    if meta_revision(meta) < 2 || !store.has_table("documents")? {
        return Ok(single());
    }
    let Some(row) = doc_row(store, doc_id)? else {
        return Ok(single());
    };
    let cur = row_i64(&row, "current_revision").unwrap_or(1);
    if cur < 2 {
        return Ok(single());
    }
    let mut revs: BTreeMap<i64, Map<String, Value>> = BTreeMap::new();
    for k in lists {
        if let Some(items) = om.get(*k).and_then(Value::as_array) {
            for it in items {
                let r = it
                    .as_object()
                    .and_then(|m| m.get("revision"))
                    .filter(|v| !v.is_boolean())
                    .and_then(Value::as_i64)
                    .filter(|r| (1..=cur).contains(r))
                    .unwrap_or(1);
                let slot = revs.entry(r).or_insert_with(|| {
                    lists
                        .iter()
                        .map(|k2| ((*k2).to_string(), Value::Array(Vec::new())))
                        .collect()
                });
                if let Some(Value::Array(a)) = slot.get_mut(*k) {
                    a.push(it.clone());
                }
            }
        }
    }
    if revs.is_empty() {
        return Ok(single());
    }
    let max_rev = revs.keys().copied().max().unwrap_or(1);
    let mut out = Vec::new();
    for (r, items) in &revs {
        let t = if *r == cur {
            text.to_string()
        } else {
            revision_text(store, doc_id, *r)?.unwrap_or_else(|| text.to_string())
        };
        let mut m = meta.as_object().cloned().unwrap_or_default();
        let date = anchor_of(store, doc_id, *r, meta.get("date").and_then(Value::as_str))?;
        m.insert("date".into(), date.map_or(Value::Null, Value::String));
        if *r >= 2 {
            m.insert("revision".into(), Value::from(*r));
        } else {
            m.shift_remove("revision");
        }
        let mut o: Map<String, Value> = om
            .iter()
            .filter(|(k, _)| !lists.contains(&k.as_str()))
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        for (k, v) in items {
            o.insert(k.clone(), v.clone());
        }
        if *r != max_rev {
            o.shift_remove("unresolved_mentions");
        }
        out.push((Value::Object(m), t, Value::Object(o)));
    }
    Ok(out)
}
