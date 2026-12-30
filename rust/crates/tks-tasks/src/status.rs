//! `passes status`: per-document progress and which session label did what (`passes.doc_status`, `passes_independent.status_info`).

use crate::json::read_json;
use crate::redo::reconcile_is_stale;
use crate::session::{Result, Session};
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, BTreeSet};

/// `stage_state(done, total)`.
#[must_use]
pub fn stage_state(done: usize, total: usize) -> &'static str {
    if done == 0 {
        "not started"
    } else if done >= total {
        "done"
    } else {
        "in progress"
    }
}

/// `{chunk id: label | None}` of the stored steps of one stage.
pub fn labels(sess: &Session<'_>, stage: &str) -> Result<BTreeMap<String, Option<String>>> {
    let mut out = BTreeMap::new();
    for cid in sess.done(stage)? {
        let by = sess
            .load_resp(stage, &cid)
            .and_then(|e| e.get("by").and_then(Value::as_str).map(str::to_string));
        out.insert(cid, by);
    }
    Ok(out)
}

/// `status_info(sess)`: which labels did pass 1 / 2 / 3 and whether pass 3 came from a session other than pass 2.
pub fn status_info(sess: &Session<'_>) -> Result<Value> {
    let n = sess.chunks()?.len();
    let (l2, l3) = (labels(sess, "pass2")?, labels(sess, "pass3")?);
    let set = |l: &BTreeMap<String, Option<String>>| -> BTreeSet<String> {
        l.values().flatten().filter(|v| !v.is_empty()).cloned().collect()
    };
    let (s2, s3) = (set(&l2), set(&l3));
    let indep: Vec<bool> = l3
        .keys()
        .map(|c| {
            sess.load_resp("pass3", c)
                .is_some_and(|e| e.get("independent").is_some_and(tks_core::pyval::truthy))
        })
        .collect();
    let different = !s2.is_empty() && !s3.is_empty() && s2.is_disjoint(&s3);
    let p1_by = read_json(&sess.p(&["labels.json"]))
        .and_then(|l| l.get("pass1").cloned())
        .unwrap_or(Value::Null);
    Ok(json!({
        "p1_by": p1_by, "p2_state": stage_state(l2.len(), n), "p3_state": stage_state(l3.len(), n),
        "p2_by": s2, "p3_by": s3, "p3_independent": !l3.is_empty() && indep.iter().all(|b| *b), "p3_different_label": different,
    }))
}

/// `doc_status(sess)`.
pub fn doc_status(sess: &Session<'_>) -> Result<Value> {
    if !sess.p(&["chunks.json"]).exists() {
        return Ok(
            json!({"doc": sess.doc_id, "stage": "pass0 (not started)", "chunks": 0, "p2": 0, "p3": 0, "errors": 0}),
        );
    }
    let step = sess.step(false, "all")?;
    let errs = read_json(&sess.p(&["errors.json"])).unwrap_or_else(|| json!({}));
    let last = errs
        .get("log")
        .and_then(Value::as_array)
        .filter(|l| !l.is_empty())
        .map(|l| {
            l.last()
                .and_then(|e| e.get("errors"))
                .and_then(Value::as_array)
                .and_then(|a| a.first())
                .cloned()
                .unwrap_or(Value::Null)
        });
    // key order of the reference: doc, stage, chunks, p1, p2, p3, errors, [rel, rel_total], [relations_missing_reused], sessions, guides,
    // reconcile_stale, dropped, [revision, reuse], last_error
    let mut out = Map::new();
    let mut put = |k: &str, v: Value| {
        out.insert(k.into(), v);
    };
    put("doc", json!(sess.doc_id));
    put("stage", json!(step.stage));
    put("chunks", json!(sess.chunks()?.len()));
    put("p1", json!(sess.pass1().is_some()));
    put("p2", json!(sess.done("pass2")?.len()));
    put("p3", json!(sess.done("pass3")?.len()));
    put("errors", errs.get("failed_submits").cloned().unwrap_or(json!(0)));
    let rel_on = sess.relations_enabled();
    if rel_on {
        put("rel", json!(sess.done(crate::relations::STAGE)?.len()));
        put("rel_total", json!(sess.relations_ids()?.len()));
        let missing = sess.relations_missing_reused()?;
        if sess.revision >= 2 && !missing.is_empty() {
            put("relations_missing_reused", json!(missing));
        }
    }
    put("sessions", status_info(sess)?);
    put("guides", json!(sess.guide_versions()?));
    put("reconcile_stale", json!(reconcile_is_stale(sess)));
    put("dropped", errs.get("dropped_items").cloned().unwrap_or(json!(0)));
    if sess.revision >= 2 {
        put("revision", json!(sess.revision));
        put("reuse", sess.reuse_summary().unwrap_or(Value::Null));
    }
    put("last_error", last.unwrap_or(Value::Null));
    let out = Value::Object(out);
    Ok(out)
}
