//! One document through pass 4: `compute_reconciled`, `write_reconciled`, `reconcile_doc` and the batch files
//! (`responses/batch-passes.json`, `c_responses/batch-passes.json`) that `extract apply` / `commitments apply` read unchanged.
//! Port of the reconcile part of `tks/passes.py` and `passes_independent.attribution`.

use crate::derive::{derive, enabled as derive_enabled, strip_derived};
use crate::reconcile::reconcile;
use crate::sidecar::{self, SidecarError};
use crate::util::{str_at, truthy};
use serde_json::{Map, Value, json};
use std::path::Path;
use tks_core::Error;
use tks_core::SortDyn;
use tks_tasks::Session;
use tks_tasks::json::{read_json, write_json};
use tks_tasks::session::Result as SResult;

/// `passes_independent.attribution(stored, items)`: how many pass-3 ADDITIONS came from a session label that differs from the
/// label of the pass-2 session of the same chunk.
#[must_use]
pub fn attribution(stored: &[Value], items: &[Value]) -> Value {
    let mut by: std::collections::BTreeMap<(String, String), Option<String>> =
        std::collections::BTreeMap::new();
    for s in stored {
        by.insert(
            (
                str_at(s, "stage").unwrap_or("").to_string(),
                str_at(s, "chunk").unwrap_or("").to_string(),
            ),
            s.get("by")
                .filter(|v| truthy(Some(v)))
                .and_then(Value::as_str)
                .map(str::to_string),
        );
    }
    let (mut n, mut other, mut same, mut unl) = (0_u64, 0_u64, 0_u64, 0_u64);
    for it in items {
        let src: Vec<&str> = it
            .get("sources")
            .and_then(Value::as_array)
            .map(|a| a.iter().filter_map(Value::as_str).collect())
            .unwrap_or_default();
        if src.is_empty()
            || src.iter().any(|s| s.starts_with("pass2:"))
            || !src.iter().any(|s| s.starts_with("pass3:"))
        {
            continue;
        }
        n += 1;
        let cid = src
            .iter()
            .find(|s| s.starts_with("pass3:"))
            .and_then(|s| s.split_once(':'))
            .map_or("", |(_, c)| c)
            .to_string();
        let a = by.get(&("pass2".to_string(), cid.clone())).cloned().flatten();
        let b = by.get(&("pass3".to_string(), cid)).cloned().flatten();
        match (a, b) {
            (Some(a), Some(b)) if a == b => same += 1,
            (Some(_), Some(_)) => other += 1,
            _ => unl += 1,
        }
    }
    json!({"pass3_additions": n, "from_other_label": other, "same_label": same, "unlabelled": unl})
}

use tks_core::error::internal;

/// `compute_reconciled(sess, derive, apply_fixes)`: pass 4 in memory. `derive_policy` is `ws.policies.derive`; `derive_override`
/// is the reference's `derive=` argument.
pub fn compute_reconciled(
    sess: &Session<'_>,
    derive_policy: bool,
    derive_override: Option<bool>,
    apply_fixes: bool,
) -> Result<Value, SidecarError> {
    // the independent reviewer's corrections and rejects (XF-7)
    let (stored, review_log) = tks_tasks::review::apply_edits(&sess.stored()?);
    let chunking = sess.chunking()?;
    let chunks: Vec<Value> = chunking
        .value
        .get("chunks")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    // `resolve=store.resolve_entity`: two surfaces of one entity are one subject (a registry that cannot answer names nothing)
    let resolve = |surface: &str| sess.store.resolve_entity(surface).ok().flatten();
    let rec = reconcile(&sess.text, &chunks, &stored, Some(&sess.meta), Some(&resolve));
    let mut result = match rec.value {
        Value::Object(m) => m,
        _ => Map::new(),
    };
    if !review_log.is_empty() {
        let n = |a: &str| review_log.iter().filter(|x| x["action"] == a).count();
        let (nc, nr) = (n("correct"), n("reject"));
        result.insert("review_edits".into(), Value::Array(review_log));
        if let Some(st) = result.get_mut("stats").and_then(Value::as_object_mut) {
            st.insert("review_corrections".into(), json!(nc));
            st.insert("review_rejects".into(), json!(nr));
        }
    }
    let mut records: Vec<Value> = result
        .get("records")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let (mut of, mut oi, mut sb, mut dr) = (Value::Null, Value::Null, Value::Null, Value::Null);
    let mut tr: Option<Value> = None;
    if apply_fixes {
        of = sidecar::owner_fixes(sess, &mut records)?;
        oi = sidecar::owner_infer(sess, &mut records)?; // owner_infer.json (no file: no change)
        sb = sidecar::stated_by(sess, &mut records)?; // stated_by.json (no file: no change)
        dr = sidecar::due_resolve(sess, &mut records)?; // due_resolve.json: after every other source of a due
        tr = sidecar::thread_rows(sess, &mut records); // thread_rows.json: last (RX-12, RX-13)
    }
    result.insert("records".into(), Value::Array(records.clone()));
    result.insert("owner_fixes".into(), of);
    result.insert("owner_infer".into(), oi);
    result.insert("stated_by".into(), sb);
    result.insert("due_resolve".into(), dr);
    if let Some(t) = tr {
        result.insert("thread_rows".into(), t);
    }
    let facts: Vec<Value> = result
        .get("facts")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let mut both = facts.clone();
    both.extend(records.iter().cloned());
    result.insert("attribution".into(), attribution(&stored, &both));
    let filtered = sess.relations_filtered.get();
    if filtered > 0
        && let Some(st) = result.get_mut("stats").and_then(Value::as_object_mut)
    {
        st.insert("relations_filtered".into(), json!(filtered));
    }
    result.insert("derived".into(), Value::Null);
    if derive_override.unwrap_or(derive_policy) {
        let entities = result.get("entities").cloned().unwrap_or(Value::Null);
        let d = crate::derive::with_rule_version(
            sess.derive_rule_version.or(crate::derive::forced_rule_version()),
            || {
                derive(
                    &sess.text,
                    &sess.meta,
                    &chunks,
                    &Value::Array(records),
                    &Value::Array(facts.clone()),
                    Some(&entities),
                    Some(sess.store),
                )
            },
        );
        let mut new_facts = strip_derived(&facts);
        new_facts.extend(d.facts.iter().cloned());
        let n = d.facts.len();
        result.insert("derived".into(), d.to_value());
        result.insert("facts".into(), Value::Array(new_facts));
        if let Some(st) = result.get_mut("stats").and_then(Value::as_object_mut) {
            st.insert("derived_facts".into(), json!(n));
        }
    }
    Ok(Value::Object(result))
}

/// The batch entries collected by [`write_reconciled_into`]: `{file path: {doc id: entry}}`, written once each by [`flush_batch`].
pub type Batch = std::collections::BTreeMap<std::path::PathBuf, Map<String, Value>>;

/// `incremental.LIST_KEYS[sub]`.
fn list_keys(sub: &str) -> [&'static str; 2] {
    if sub == "responses" {
        ["facts", "unresolved_mentions"]
    } else {
        ["records", "entities"]
    }
}

/// `incremental.foreign_entries(out_dir, sub, doc_id)`: the entries of `doc_id` in every batch file of `<out_dir>/<sub>/` except
/// `batch-passes.json`, in file-name order.
#[must_use]
pub fn foreign_entries(out_dir: &Path, sub: &str, doc_id: &str) -> Vec<Value> {
    let d = out_dir.join(sub);
    let Ok(rd) = std::fs::read_dir(&d) else {
        return Vec::new();
    };
    let mut names: Vec<String> = rd
        .filter_map(|e| e.ok().and_then(|e| e.file_name().into_string().ok()))
        .filter(|n| {
            n.starts_with("batch-")
                && std::path::Path::new(n).extension().is_some_and(|e| e == "json")
                && n != "batch-passes.json"
        })
        .collect();
    names.sort_dyn();
    names
        .into_iter()
        .filter_map(|n| {
            tks_tasks::json::shared_object(&d.join(n))?
                .get(doc_id)
                .filter(|e| e.is_object())
                .cloned()
        })
        .collect()
}

/// `json.dumps(x, sort_keys=True)`-style canonical text (equality of batch items).
fn canon(v: &Value) -> String {
    fn sorted(v: &Value) -> Value {
        match v {
            Value::Object(m) => {
                let mut kv: Vec<(&String, &Value)> = m.iter().collect();
                kv.sort_by_dyn(|a, b| a.0.cmp(b.0));
                Value::Object(kv.into_iter().map(|(k, x)| (k.clone(), sorted(x))).collect())
            }
            Value::Array(a) => Value::Array(a.iter().map(sorted).collect()),
            x => x.clone(),
        }
    }
    tks_tasks::json::dumps_compact(&sorted(v))
}

/// `incremental.union_entry(foreign, own, sub)`: every list item of the foreign entries (in order), then the reconcile's own items
/// that are not already there (exact equality). Keys other than the lists come from the reconcile.
#[must_use]
pub fn union_entry(foreign: &[Value], own: &Value, sub: &str) -> Value {
    if foreign.is_empty() {
        return own.clone();
    }
    let mut out = own.as_object().cloned().unwrap_or_default();
    for k in list_keys(sub) {
        let mut seen = std::collections::HashSet::new();
        let mut items = Vec::new();
        for src in foreign.iter().chain(std::iter::once(own)) {
            for it in src.get(k).and_then(Value::as_array).into_iter().flatten() {
                if seen.insert(canon(it)) {
                    items.push(it.clone());
                }
            }
        }
        if !items.is_empty() || own.get(k).is_some() {
            out.insert(k.into(), Value::Array(items));
        }
    }
    Value::Object(out)
}

/// `write_reconciled(sess, out_dir, result)`: the two batch files and `reconciled.json`, written now.
pub fn write_reconciled(sess: &Session<'_>, out_dir: &Path, result: &Value) -> SResult<()> {
    write_reconciled_into(sess, out_dir, result, None)
}

/// `flush_batch(batch)`: write what [`write_reconciled_into`] collected: each batch file read once, its entries replaced, written once.
pub fn flush_batch(batch: &mut Batch) -> SResult<()> {
    for (f, entries) in std::mem::take(batch) {
        let mut data = match read_json(&f) {
            Some(Value::Object(m)) => m,
            _ => Map::new(),
        };
        for (k, v) in entries {
            data.insert(k, v);
        }
        tks_tasks::json::write_json_compact(&f, &Value::Object(data))?;
    }
    Ok(())
}

/// `write_reconciled(sess, out_dir, result, batch)`: the document's entries of `<out_dir>/{responses,c_responses}/batch-passes.json`
/// (the union with the document's entries of the other batch files) and its `reconciled.json`. With `batch` the batch entries are
/// collected there for [`flush_batch`].
pub fn write_reconciled_into(
    sess: &Session<'_>,
    out_dir: &Path,
    result: &Value,
    mut batch: Option<&mut Batch>,
) -> SResult<()> {
    let facts = json!({"facts": result["facts"], "unresolved_mentions": result["unresolved_mentions"]});
    let recs = json!({"records": result["records"], "entities": result["entities"]});
    for (sub, payload) in [("responses", &facts), ("c_responses", &recs)] {
        // the batch payload of a revised document: the own items of every revision, tagged (DOCUMENT_REVISIONS section 4)
        let payload = &if sess.revision >= 2 {
            tks_engine::revisions::union_payload(&sess.doc_dir, sess.revision, result, sub)
        } else {
            payload.clone()
        };
        let f = out_dir.join(sub).join("batch-passes.json");
        // the union with what the other batch files say about the document (tks.incremental): batch-passes overrides them in apply
        let entry = union_entry(&foreign_entries(out_dir, sub, &sess.doc_id), payload, sub);
        if let Some(b) = batch.as_deref_mut() {
            b.entry(f).or_default().insert(sess.doc_id.clone(), entry);
            continue;
        }
        let mut data = match read_json(&f) {
            Some(Value::Object(m)) => m,
            _ => Map::new(),
        };
        data.insert(sess.doc_id.clone(), entry);
        tks_tasks::json::write_json_compact(&f, &Value::Object(data))?;
    }
    let d = result.get("derived").filter(|d| !d.is_null());
    let mut rc = Map::new();
    rc.insert("doc".into(), json!(sess.doc_id));
    rc.insert("stats".into(), result["stats"].clone());
    for (k, v) in [
        ("facts", &facts),
        ("unresolved_mentions", &facts),
        ("records", &recs),
        ("entities", &recs),
    ] {
        rc.insert(k.into(), v[k].clone());
    }
    if let Some(r) = result.get("rejected").filter(|r| truthy(Some(r))) {
        rc.insert("rejected".into(), r.clone());
    }
    if let Some(r) = result.get("review_edits").filter(|r| truthy(Some(r))) {
        rc.insert("review_edits".into(), r.clone());
    }
    rc.insert(
        "derived".into(),
        d.map_or(
            Value::Null,
            |d| json!({"fired": d["fired"], "skipped": d["skipped"]}),
        ),
    );
    rc.insert(
        "attribution".into(),
        result.get("attribution").cloned().unwrap_or(Value::Null),
    );
    write_json(&sess.p(&["reconciled.json"]), &Value::Object(rc), &[])
}

/// `sync_all_term_evidence(sess)`: the term entries of every accepted step into the `term_evidence` table (idempotent).
pub fn sync_all_term_evidence(sess: &Session<'_>) -> SResult<usize> {
    use tks_tasks::submit::sync_term_evidence;
    use tks_tasks::validate::term_items;
    let mut n = 0;
    if let Some(p1) = sess.pass1() {
        let terms: Vec<Value> = term_items(&p1, "key_terms")
            .into_iter()
            .map(|(_, t)| t.clone())
            .collect();
        n += sync_term_evidence(sess, None, &terms)?;
    }
    for stage in ["pass2", "pass3"] {
        for cid in sess.done(stage)? {
            let resp = sess
                .load_resp(stage, &cid)
                .and_then(|e| e.get("response").cloned())
                .unwrap_or(Value::Null);
            let terms: Vec<Value> = term_items(&resp, "new_terms")
                .into_iter()
                .map(|(_, t)| t.clone())
                .collect();
            n += sync_term_evidence(sess, Some(&cid), &terms)?;
        }
    }
    Ok(n)
}

/// `reconcile_doc(sess, out_dir)`: pass 4 for one document: reconcile, sync the terms, write, clear the stale mark. Returns the
/// result with `guide_versions`, `complete` and `progress`.
pub fn reconcile_doc(sess: &Session<'_>, out_dir: &Path, derive_policy: bool) -> Result<Value, SidecarError> {
    reconcile_doc_into(sess, out_dir, derive_policy, None)
}

/// `reconcile_doc(sess, out_dir, batch)`: with `batch` the entries of the batch files are collected there and written once for
/// every document by [`flush_batch`] (a reconcile of many documents rewrote the whole batch file once per document).
pub fn reconcile_doc_into(
    sess: &Session<'_>,
    out_dir: &Path,
    derive_policy: bool,
    batch: Option<&mut Batch>,
) -> Result<Value, SidecarError> {
    let derive_policy = derive_policy && derive_enabled_or_true();
    let mut result = compute_reconciled(sess, derive_policy, None, true)?;
    sync_all_term_evidence(sess)?;
    write_reconciled_into(sess, out_dir, &result, batch)?;
    tks_tasks::redo::clear_stale_after_reconcile(sess)?;
    let gv = sess.guide_versions()?;
    let (done2, done3) = (sess.done("pass2")?.len(), sess.done("pass3")?.len());
    let n = sess.chunk_ids()?.len();
    let mut complete = sess.pass1().is_some() && done2 == n && (done3 == n || !sess.review_on());
    let mut progress = Map::new();
    progress.insert("pass2".into(), json!(format!("{done2}/{n}")));
    progress.insert("pass3".into(), json!(format!("{done3}/{n}")));
    if sess.relations_enabled() {
        // counted only where the document has the step
        let rel_done = sess.done("relations")?.len();
        let nrel = sess.relations_ids()?.len(); // = n unless a revision reuses chunks of a revision without the step
        progress.insert("relations".into(), json!(format!("{rel_done}/{nrel}")));
        complete = complete && rel_done == nrel;
    }
    if let Some(m) = result.as_object_mut() {
        m.insert(
            "guide_versions".into(),
            Value::Object(gv.into_iter().map(|(k, v)| (k, json!(v))).collect()),
        );
        m.insert("complete".into(), json!(complete));
        m.insert("progress".into(), Value::Object(progress));
    }
    Ok(result)
}

fn derive_enabled_or_true() -> bool {
    derive_enabled()
}

/// `_doc_ids(env)`: the documents that have a `passes/<id>/` directory, sorted.
pub fn doc_ids(passes_base: &Path, only: Option<&str>) -> Result<Vec<String>, Error> {
    if let Some(o) = only {
        return Ok(vec![o.to_string()]);
    }
    let root = passes_base.join("passes");
    if !root.exists() {
        return Ok(Vec::new());
    }
    let mut v: Vec<String> = std::fs::read_dir(&root)
        .map_err(|e| internal(format!("read {}: {}", root.display(), e.kind())))?
        .filter_map(Result::ok)
        .filter(|e| e.path().is_dir())
        .filter_map(|e| e.file_name().to_str().map(str::to_string))
        .collect();
    v.sort_dyn();
    Ok(v)
}
