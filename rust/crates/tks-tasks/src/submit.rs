//! `tks.passes.submit`: validate the answer to the CURRENT step of a document and, unless it is a dry run, store it and advance.

use crate::config::{HINTS_ENTRY, HINTS_PASS1};
use crate::guide::current_guide_version;
use crate::identity::identity_errors;
use crate::json::{read_json, write_json};
use crate::prompt::prompt_for;
use crate::session::{Result, Session, Step};
use crate::util::{find_bad_text, py_strip};
use crate::validate::{Checked, bad_text, validate_chunk_response, validate_pass1};
use serde_json::{Value, json};
use tks_chunker::locate;
use tks_ontology::{ASSERTION_MODES, PREDICATES, TIME_RESOLUTIONS};
use tks_store::in_transaction;
use tks_validate::commitments::{KINDS, STATUSES};

/// What `submit` reports.
#[derive(Debug, Clone)]
pub struct SubmitResult {
    pub ok: bool,
    pub step: Step,
    pub errors: Vec<String>,
    pub warnings: Vec<String>,
    pub dropped: Vec<Value>,
    /// the step after the one just stored (only when `ok` and not a dry run)
    pub next: Option<Step>,
}

/// `clean_label`: whitespace runs collapsed, stripped, cut to 60 characters; `None` when nothing is left.
#[must_use]
pub fn clean_label(label: Option<&str>) -> Option<String> {
    let s: Vec<&str> = label
        .unwrap_or("")
        .split(tks_textnorm::is_py_space)
        .filter(|x| !x.is_empty())
        .collect();
    let joined = s.join(" ");
    let cut: String = py_strip(&joined).chars().take(60).collect();
    if cut.is_empty() { None } else { Some(cut) }
}

fn sorted_join(items: &[&str]) -> String {
    let mut v = items.to_vec();
    v.sort_unstable();
    v.join(", ")
}

/// `hint(err)`: name the allowed values / the fix next to the complaint.
#[must_use]
pub fn hint(err: &str) -> String {
    let modes: Vec<&str> = ASSERTION_MODES
        .iter()
        .copied()
        .filter(|m| *m != "RETRACTION")
        .collect();
    let table: Vec<(&str, String)> = vec![
        ("unknown predicate", format!("allowed predicates: {}", PREDICATES.iter().map(|p| p.id).collect::<Vec<_>>().join(", "))),
        ("bad assertion_mode", format!("allowed: {}; removals from a set use retracts:true", sorted_join(&modes))),
        ("bad time_resolution", format!("allowed: {}", sorted_join(TIME_RESOLUTIONS))),
        ("bad kind", format!("allowed record kinds: {}", sorted_join(&KINDS))),
        ("bad status", format!("allowed record statuses: {}", sorted_join(&STATUSES))),
        ("bad due date", "use YYYY-MM-DD, or leave due null and give due_raw + date_direction when no year is written".into()),
        ("requires valid_from", "give valid_from YYYY-MM-DD, or valid_from_raw + date_direction, or time_resolution UNKNOWN with valid_from null".into()),
        ("empty subject", "subject is the entity id or the surface exactly as written".into()),
        ("is not an object", "every list item must be a JSON object".into()),
        (
            "bad type",
            "a field holds the wrong kind of JSON value: text fields are strings (or null), lists are lists, numbers and booleans are not text".into(),
        ),
    ];
    for (needle, fix) in table {
        if let Some((_, after)) = err.split_once(needle) {
            let probe: String = after.chars().take(200).collect();
            if !probe.contains("allowed") {
                return format!("{err} ({fix})");
            }
        }
    }
    err.to_string()
}

/// `sync_term_evidence`: persist term entries into the `term_evidence` table (idempotent).
pub fn sync_term_evidence(sess: &Session<'_>, cid: Option<&str>, terms: &[Value]) -> Result<usize> {
    if terms.is_empty() || sess.store.is_read_only() {
        return Ok(0);
    }
    sess.store.ensure_eager_schema()?;
    let chunks = sess.chunks()?;
    let mut n = 0;
    in_transaction(sess.store, || {
        for t in terms {
            let mut chunk = cid.unwrap_or("doc").to_string();
            if cid.is_none()
                && let Some(q) = t.get("quote").and_then(Value::as_str).filter(|q| !q.is_empty())
                && let Some((s0, _)) = locate(&sess.text, q, 0)
            {
                chunk = chunks
                    .iter()
                    .find(|c| c.own_start <= s0 && s0 < c.end + 1)
                    .map_or_else(|| "doc".to_string(), |c| c.id.clone());
            }
            if crate::terms::add_term_evidence(sess.store, &sess.doc_id, &chunk, t)? {
                n += 1;
            }
        }
        Ok(())
    })?;
    Ok(n)
}

/// `mark_answered`: a reopened step has been answered again: drop it from `stale.json`'s open list.
pub fn mark_answered(sess: &Session<'_>, step: &Step) -> Result<()> {
    if !sess.persist {
        return Ok(());
    }
    let path = sess.p(&["stale.json"]);
    let Some(mut st) = read_json(&path).filter(tks_core::pyval::truthy) else {
        return Ok(());
    };
    let key = step.key();
    let open: Vec<Value> = st
        .get("open")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    if open.iter().any(|v| v.as_str() == Some(key.as_str())) {
        if let Some(m) = st.as_object_mut() {
            m.insert(
                "open".into(),
                Value::Array(
                    open.into_iter()
                        .filter(|v| v.as_str() != Some(key.as_str()))
                        .collect(),
                ),
            );
        }
        write_json(&path, &st, &["open", "history", "reconcile_stale", "dependents"])?;
    }
    Ok(())
}

/// `now_utc()` of the state files: the workspace clock, in the reference's `%Y-%m-%dT%H:%M:%S.%fZ` layout.
#[must_use]
pub fn stamp(iso_seconds: &str) -> String {
    let t = iso_seconds.trim_end_matches('Z');
    match t.split_once('.') {
        // a clock with a fraction (tests): microseconds, six digits
        Some((head, frac)) => format!("{head}.{:0<6}Z", &frac[..frac.len().min(6)]),
        None => format!("{t}.000000Z"),
    }
}

/// `submit(sess, obj, drop_invalid, check_only, scope, by, step_token)`. `now` is the workspace clock (ISO seconds).
#[allow(clippy::too_many_arguments, clippy::too_many_lines)] // the reference's signature
pub fn submit(
    sess: &Session<'_>,
    obj: &Value,
    drop_invalid: bool,
    check_only: bool,
    scope: &str,
    by: Option<&str>,
    step_token: Option<&str>,
    now: &str,
    corpus_dir: &std::path::Path,
) -> Result<SubmitResult> {
    let step = sess.step(true, scope)?;
    let by = clean_label(by);
    let mut res = SubmitResult {
        ok: false,
        step: step.clone(),
        errors: Vec::new(),
        warnings: Vec::new(),
        dropped: Vec::new(),
        next: None,
    };
    if step.stage == "blocked" {
        res.errors = vec![format!(
            "not accepted: {}",
            step.reason.clone().unwrap_or_default()
        )];
        return Ok(res);
    }
    if step.stage == "done-1" || step.stage == "done-12" {
        res.errors = vec![format!(
            "nothing more is expected in this session ({}); the next pass belongs to another step or session: `next {} --pass {}`",
            step.stage,
            sess.doc_id,
            if step.stage == "done-1" { "12" } else { "3" }
        )];
        return Ok(res);
    }
    if step.stage == "done" {
        res.errors = vec!["nothing is expected: all passes are done for this document".into()];
        return Ok(res);
    }
    let ident = identity_errors(sess, &step, obj, step_token)?;
    if !ident.is_empty() {
        res.errors = ident;
        return Ok(res); // never advances, never counted as a failed answer
    }
    let mut coverage: Option<Value> = None;
    let checked: Checked = if let Some(bad) = bad_text(obj) {
        // text that is not Unicode (a lone surrogate) is stored and hashed nowhere
        Checked {
            errors: vec![format!("bad type: {bad}; nothing was stored")],
            ..Checked::default()
        }
    } else if step.stage == "pass1" {
        validate_pass1(sess, obj)?
    } else {
        let chunk = sess.chunk(step.chunk.as_deref().unwrap_or_default())?;
        let mut c = if step.stage == crate::relations::STAGE {
            crate::relations::validate(sess, &chunk, obj, drop_invalid)?
        } else {
            validate_chunk_response(sess, &step.stage, &chunk, obj, drop_invalid, scope == "3")?
        };
        if let Some(m) = c.clean.as_mut().and_then(Value::as_object_mut) {
            coverage = m.shift_remove("coverage");
        }
        c
    };
    let errs: Vec<String> = checked.errors.iter().map(|e| hint(e)).collect();
    res.errors.clone_from(&errs);
    res.warnings.clone_from(&checked.warnings);
    res.dropped.clone_from(&checked.dropped);
    if !errs.is_empty() {
        if !check_only {
            sess.log_errors(&json!({
                "kind": "failed", "stage": step.stage, "chunk": step.chunk,
                "errors": errs.iter().take(20).collect::<Vec<_>>(),
            }))?;
        }
        return Ok(res);
    }
    res.ok = true;
    if check_only {
        return Ok(res);
    }
    let Some(clean) = checked.clean else {
        res.ok = false;
        res.errors.push("internal: a clean answer is missing".into());
        return Ok(res);
    };
    if !checked.dropped.is_empty() {
        sess.log_errors(&json!({
            "kind": "dropped", "stage": step.stage, "chunk": step.chunk,
            "dropped": checked.dropped.iter().take(20).collect::<Vec<_>>(),
        }))?;
    }
    let held = sess.agent_guide_version.clone().filter(|h| !h.is_empty());
    let (gv, guide_held) = match &held {
        Some(h) => (h.clone(), true),
        None => (current_guide_version(corpus_dir), false),
    };
    let answered = stamp(now);
    crate::util::step_hook("passes:before_write");
    if step.stage == "pass1" {
        let mut p1 = clean.clone();
        if let Some(m) = p1.as_object_mut() {
            m.insert("guide_version".into(), json!(gv));
            m.insert("guide_held".into(), json!(guide_held));
            m.insert("answered_at".into(), json!(answered));
            if sess.cfg.relations != 0 {
                m.insert("relations".into(), json!(true));
            }
        }
        write_json(&sess.p(&["pass1.json"]), &p1, HINTS_PASS1)?;
        sess.reset_chunking_cache();
    } else {
        let mut entry = json!({
            "stage": step.stage, "chunk": step.chunk, "response": clean, "by": by,
            "guide_version": gv, "guide_held": guide_held, "answered_at": answered,
        });
        if let Some(m) = entry.as_object_mut() {
            if step.stage == "pass3" {
                m.insert("independent".into(), json!(scope == "3"));
            }
            if let Some(c) = coverage.filter(tks_core::pyval::truthy) {
                m.insert("coverage".into(), c);
            }
        }
        let cid = step.chunk.clone().unwrap_or_default();
        write_json(&sess.resp_path(&step.stage, &cid), &entry, HINTS_ENTRY)?;
        let terms: Vec<Value> = clean
            .get("new_terms")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        if step.stage != crate::relations::STAGE {
            sync_term_evidence(sess, Some(&cid), &terms)?;
        }
    }
    if step.stage == "pass1"
        && let Some(b) = by.as_deref()
        && sess.persist
    {
        let path = sess.p(&["labels.json"]);
        let mut lab = read_json(&path)
            .filter(tks_core::pyval::truthy)
            .unwrap_or_else(|| json!({}));
        if let Some(m) = lab.as_object_mut() {
            m.insert("pass1".into(), json!(b));
        }
        write_json(&path, &lab, &["pass1"])?;
    }
    mark_answered(sess, &step)?;
    if sess.persist {
        // the answered step's prompt file is derived and no longer the current step's (ingest-scale)
        let _ = std::fs::remove_file(sess.p(&["prompts", &crate::session::prompt_name(&step)]));
    }
    // an interrupted run is repaired by `indexes()`; the write below is the fast path
    sess.rebuild_indexes()?;
    sess.maybe_adopt()?;
    let nstep = sess.step(true, scope)?;
    let prompt = prompt_for(sess, &nstep, scope)?;
    sess.write_current(&nstep, prompt.as_deref(), scope)?;
    res.next = Some(nstep);
    if step.stage == "pass1" {
        let terms: Vec<Value> = clean
            .get("key_terms")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        sync_term_evidence(sess, None, &terms)?;
    }
    let _ = find_bad_text; // (kept in the validators' public surface)
    Ok(res)
}
