//! Reopening ONE accepted step (`passes redo`) and the stale markers around it (`tks/passes.py`: `parse_step_spec`, `redo_step`,
//! `mark_answered`, `reconcile_is_stale`, `clear_stale_after_reconcile`).

use crate::config::HINTS_STALE;
use crate::json::{read_json, write_json};
use crate::prompt::prompt_for;
use crate::session::{Result, Session, step_key};
use crate::validate::norm_chunk_id;
use serde_json::{Value, json};
use std::collections::BTreeSet;
use tks_core::pyval::truthy;
use tks_core::{Error, Fault};
use tks_ontology::py_repr;
use tks_textnorm::is_py_space;

const STAGE_RELATIONS: &str = crate::relations::STAGE;

/// `--step pass2:c003` / `p2:c3` / `pass1`, or `--chunk c003 --pass 2` -> `(stage, chunk id | None)`.
pub fn parse_step_spec(
    step: Option<&str>,
    chunk: Option<&str>,
    pass_n: Option<i64>,
    chunk_ids: &[String],
) -> std::result::Result<(String, Option<String>), Fault> {
    let (stage, cid): (String, Option<String>) = if let Some(step) = step.filter(|s| !s.is_empty()) {
        let bad = || {
            Fault::invalid_value(format!(
                "cannot read step {}; use pass1, pass2:c003, pass3:c003 or relations:c003",
                py_repr(step)
            ))
        };
        let t = step.trim_matches(is_py_space);
        let lower = t.to_lowercase();
        // `(?::\s*(\S+))?` then only whitespace: the original spelling of the chunk (not the lower-cased one) is what counts
        let chunk_of = |after: &str| -> std::result::Result<Option<String>, Fault> {
            let after = after.trim_start_matches(is_py_space);
            if after.is_empty() {
                return Ok(None);
            }
            let body = after
                .strip_prefix(':')
                .ok_or_else(bad)?
                .trim_start_matches(is_py_space);
            let start = t.len() - body.len();
            let word = &t[start..];
            let word = word.split(is_py_space).next().unwrap_or_default();
            if word.is_empty() || !t[start + word.len()..].chars().all(is_py_space) {
                return Err(bad());
            }
            Ok(Some(word.to_string()))
        };
        if let Some(rest) = ["relations", "rel", "r"]
            .iter()
            .find_map(|p| lower.strip_prefix(p))
        {
            (STAGE_RELATIONS.to_string(), chunk_of(rest)?)
        } else {
            let rest = lower
                .strip_prefix("pass")
                .or_else(|| lower.strip_prefix('p'))
                .ok_or_else(bad)?;
            let rest = rest.trim_start_matches(is_py_space);
            let mut it = rest.chars();
            let n = it.next().filter(|c| matches!(c, '1'..='3')).ok_or_else(bad)?;
            (format!("pass{n}"), chunk_of(it.as_str())?)
        }
    } else {
        let Some(p) = pass_n else {
            return Err(Fault::invalid_value(
                "give --step STEP (pass2:c003) or --chunk CID --pass N",
            ));
        };
        (
            if p == 4 {
                STAGE_RELATIONS.to_string()
            } else {
                format!("pass{p}")
            },
            chunk.map(str::to_string),
        )
    };
    if stage == "pass1" {
        return Ok((stage, None));
    }
    let Some(cid) = cid.filter(|c| !c.is_empty()) else {
        return Err(Fault::invalid_value(format!(
            "{stage} needs a chunk (--chunk CID or --step {stage}:c003)"
        )));
    };
    match norm_chunk_id(&Value::String(cid.clone()), chunk_ids) {
        Some(norm) => Ok((stage, Some(norm))),
        None => Err(Fault::invalid_value(format!(
            "chunk {} does not exist (chunks are {}..{})",
            py_repr(&cid),
            chunk_ids.first().map_or("", String::as_str),
            chunk_ids.last().map_or("", String::as_str)
        ))),
    }
}

fn str_set(v: Option<&Value>) -> BTreeSet<String> {
    v.and_then(Value::as_array)
        .map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect())
        .unwrap_or_default()
}

/// Reopen exactly ONE accepted step: its stored answer moves to `redo/` (history), every other answer stays, the reconcile output
/// is marked stale (`stale.json` + `stale: true` in `reconciled.json`). `next` serves the step again. `now` is the clock stamp.
pub fn redo_step(sess: &Session<'_>, stage: &str, cid: Option<&str>, now: &str) -> Result<Value> {
    let src = if stage == "pass1" {
        sess.p(&["pass1.json"])
    } else {
        sess.resp_path(stage, cid.unwrap_or_default())
    };
    let key = if stage == "pass1" {
        stage.to_string()
    } else {
        format!("{stage}:{}", cid.unwrap_or_default())
    };
    if !src.exists() {
        return Err(Fault::invalid_value(format!(
            "{key} has no stored answer (nothing to redo); the current step is {}",
            sess.step(false, "all")?.key()
        ))
        .into());
    }
    let io = |e: &std::io::Error| Error::new(tks_core::ErrorCode::Internal, format!("redo: {}", e.kind()));
    let mut hist = sess.p(&[
        "redo",
        &format!("{stage}-{}-{}.json", cid.unwrap_or("doc"), now.replace(':', "")),
    ]);
    if let Some(d) = hist.parent() {
        std::fs::create_dir_all(d).map_err(|e| io(&e))?;
    }
    let mut n = 1;
    while hist.exists() {
        let stem = hist
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or_default()
            .to_string();
        hist = hist.with_file_name(format!("{stem}-{n}.json"));
        n += 1;
    }
    std::fs::rename(&src, &hist).map_err(|e| io(&e))?;
    let ids = sess.chunk_ids()?;
    let mut later: Vec<String> = Vec::new();
    if stage == "pass1" {
        later.extend(sess.done("pass2")?.into_iter().map(|c| format!("pass2:{c}")));
        later.extend(sess.done("pass3")?.into_iter().map(|c| format!("pass3:{c}")));
        later.extend(
            sess.done(STAGE_RELATIONS)?
                .into_iter()
                .map(|c| format!("{STAGE_RELATIONS}:{c}")),
        );
    } else if stage == "pass2" {
        let cid = cid.unwrap_or_default();
        let i = ids.iter().position(|c| c == cid).unwrap_or(0);
        later.extend(
            ids[i + 1..]
                .iter()
                .filter(|c| sess.resp_path("pass2", c).exists())
                .map(|c| format!("pass2:{c}")),
        );
        if sess.resp_path("pass3", cid).exists() {
            later.push(format!("pass3:{cid}"));
        }
        if sess.resp_path(STAGE_RELATIONS, cid).exists() {
            later.push(format!("{STAGE_RELATIONS}:{cid}"));
        }
    }
    let path = sess.p(&["stale.json"]);
    let mut marks = read_json(&path)
        .filter(truthy)
        .unwrap_or_else(|| json!({"open": [], "history": []}));
    let mut open = str_set(marks.get("open"));
    open.insert(key.clone());
    let mut deps = str_set(marks.get("dependents"));
    deps.extend(later.iter().cloned());
    let mut history: Vec<Value> = marks
        .get("history")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    history.push(json!({"step": key, "at": now, "moved_to": hist.display().to_string()}));
    let skip = history.len().saturating_sub(30);
    if let Some(m) = marks.as_object_mut() {
        m.insert("open".into(), json!(open));
        m.insert("reconcile_stale".into(), json!(true));
        m.insert("dependents".into(), json!(deps));
        m.insert("history".into(), Value::Array(history.split_off(skip)));
    }
    write_json(&path, &marks, HINTS_STALE)?;
    let rpath = sess.p(&["reconciled.json"]);
    if let Some(mut rec) = read_json(&rpath) {
        if let Some(m) = rec.as_object_mut() {
            m.insert("stale".into(), json!(true));
        }
        write_json(&rpath, &rec, &[])?;
    }
    sess.rebuild_indexes()?;
    let nxt = sess.step(true, "all")?;
    let prompt = prompt_for(sess, &nxt, "all")?;
    sess.write_current(&nxt, prompt.as_deref(), "all")?;
    Ok(
        json!({"reopened": key, "moved_to": hist.display().to_string(), "dependents": later, "next": nxt.to_value()}),
    )
}

/// Is the reconcile output of this document older than a reopened step?
#[must_use]
pub fn reconcile_is_stale(sess: &Session<'_>) -> bool {
    read_json(&sess.p(&["stale.json"])).is_some_and(|st| st.get("reconcile_stale").is_some_and(truthy))
}

/// After a reconcile: the output is stale only while a reopened step has not been answered again.
pub fn clear_stale_after_reconcile(sess: &Session<'_>) -> Result<()> {
    let path = sess.p(&["stale.json"]);
    let Some(mut st) = read_json(&path).filter(truthy) else {
        return Ok(());
    };
    let open = st.get("open").is_some_and(truthy);
    if let Some(m) = st.as_object_mut() {
        m.insert("reconcile_stale".into(), json!(open));
        if !open {
            m.insert("dependents".into(), json!([]));
        }
    }
    write_json(&path, &st, HINTS_STALE)
}

/// `step_key` re-exported for callers that only hold a stage and a chunk.
#[must_use]
pub fn key_of(stage: &str, chunk: Option<&str>) -> String {
    step_key(stage, chunk)
}

/// The newest reopening of step `key` in `stale.json`'s history: `(the file its answer was moved to, relative to the document's passes
/// directory when it lies under it; when)`. `(None, None)` when the step was never redone (D34: the `superseded` issue names it).
#[must_use]
pub fn last_redo(sess: &Session<'_>, key: &str) -> (Option<String>, Option<String>) {
    let Some(st) = read_json(&sess.p(&["stale.json"])) else {
        return (None, None);
    };
    let Some(h) = st.get("history").and_then(Value::as_array).and_then(|a| {
        a.iter()
            .rev()
            .find(|e| e.get("step").and_then(Value::as_str) == Some(key))
    }) else {
        return (None, None);
    };
    let file = h.get("moved_to").and_then(Value::as_str).map(|m| {
        std::path::Path::new(m)
            .strip_prefix(&sess.dir)
            .map_or_else(|_| m.to_string(), |r| r.display().to_string())
    });
    (file, h.get("at").and_then(Value::as_str).map(str::to_string))
}

/// Was any step of this document reopened by a redo (`stale.json` has history)?
#[must_use]
pub fn was_redone(sess: &Session<'_>) -> bool {
    read_json(&sess.p(&["stale.json"]))
        .and_then(|st| st.get("history").and_then(Value::as_array).map(|h| !h.is_empty()))
        .unwrap_or(false)
}
