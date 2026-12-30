//! `tks.passes.identity_problems`: is a file the answer to the CURRENT step?
//!
//! Returns `(code, message)` pairs: [`ErrorCode::StepMismatch`] (the answer names another step, stage or chunk) or
//! [`ErrorCode::StepTokenMismatch`] (a stale or foreign token). The messages are the ones `submit` always returned; the work-item
//! API ([`crate::tasks::Tasks::submit`]) maps the codes to the spec errors of the same name. An answer may carry `stage` / `chunk`
//! (or `step`: `pass2:c003`, and `step_token`); `token` (CLI `--step TOKEN`, API `step_token`) is the token printed by `next`: it is
//! the token checked; without it the `step_token` inside the answer is; both given and different is `STEP_TOKEN_MISMATCH` (P7-49).

use crate::session::{Result, Session, Step, step_key};
use serde_json::Value;
use tks_core::ErrorCode;
use tks_ontology::{py_repr, show};

/// One problem: the error code and the CLI message.
pub type Problem = (ErrorCode, String);

/// The check with the token of the current step supplied lazily (only computed when a token was given), so that a pure
/// conformance case can supply `(doc id, digest, accepted steps)` without a session.
pub fn identity_problems_with(
    doc_id: &str,
    step: &Step,
    obj: &Value,
    token: Option<&str>,
    token_of: &dyn Fn(&Step) -> Result<String>,
) -> Result<Vec<Problem>> {
    let mut out: Vec<Problem> = Vec::new();
    let cur = step_key(&step.stage, step.chunk.as_deref());
    let mut cands = vec![obj];
    if let Some(m) = obj.as_object()
        && m.len() == 1
        && let Some(inner) = m.get(doc_id).filter(|v| v.is_object())
    {
        cands.push(inner);
    }
    let mut token: Option<String> = token.filter(|t| !t.is_empty()).map(str::to_string);
    // the `step_token` inside the answer: the first one found, the wrapper before the inner object
    let mut inner: Option<String> = None;
    for o in cands {
        if !o.is_object() {
            continue;
        }
        if let Some(s) = o.get("step").and_then(Value::as_str).filter(|s| *s != cur) {
            out.push((
                ErrorCode::StepMismatch,
                format!(
                    "this file is for step {} but the current step is {}; nothing was stored",
                    py_repr(s),
                    py_repr(&cur)
                ),
            ));
        }
        if let Some(s) = o
            .get("stage")
            .and_then(Value::as_str)
            .filter(|s| *s != step.stage)
        {
            out.push((
                ErrorCode::StepMismatch,
                format!(
                    "this file is for {} but the current step is {}; nothing was stored",
                    py_repr(s),
                    py_repr(&cur)
                ),
            ));
        }
        if let (Some(c), Some(want)) = (
            o.get("chunk").and_then(Value::as_str),
            step.chunk.as_deref().filter(|c| !c.is_empty()),
        ) && c != want
        {
            out.push((
                ErrorCode::StepMismatch,
                format!(
                    "this file is for chunk {} but the current step is {}; nothing was stored",
                    py_repr(c),
                    py_repr(&cur)
                ),
            ));
        }
        if let Some(t) = o.get("step_token").and_then(Value::as_str)
            && inner.as_deref().is_none_or(str::is_empty)
        {
            inner = Some(t.to_string());
        }
    }
    // P7-49: the ARGUMENT is the token to check, else the one inside the answer; both given and different is ONE problem
    match (&token, inner.as_deref().filter(|i| !i.is_empty())) {
        (Some(arg), Some(inn)) if arg != inn => {
            out.push((
                ErrorCode::StepTokenMismatch,
                format!(
                    "the step token argument {} differs from the step_token {} inside the answer: send one token, or the same token twice; nothing was stored",
                    show(&Value::String(arg.clone())),
                    show(&Value::String(inn.to_string()))
                ),
            ));
            token = None; // one problem, not two: whichever of them is stale is reported by this message
        }
        (None, _) => token = inner.filter(|i| !i.is_empty()),
        _ => {}
    }
    if let Some(t) = token.filter(|t| !t.is_empty()) {
        let want = token_of(step)?;
        if t != want {
            out.push((
                ErrorCode::StepTokenMismatch,
                format!(
                    "step token {} does not match the current step {} (token {want}): the file was written for another step, or the step has changed since `next`; nothing was stored",
                    show(&Value::String(t)),
                    py_repr(&cur)
                ),
            ));
        }
    }
    let mut seen: Vec<&str> = Vec::new();
    let mut uniq: Vec<Problem> = Vec::new();
    for (c, m) in &out {
        if !seen.contains(&m.as_str()) {
            seen.push(m);
            uniq.push((*c, m.clone()));
        }
    }
    Ok(uniq)
}

/// `identity_problems(sess, step, obj, token)`.
pub fn identity_problems(
    sess: &Session<'_>,
    step: &Step,
    obj: &Value,
    token: Option<&str>,
) -> Result<Vec<Problem>> {
    identity_problems_with(&sess.doc_id, step, obj, token, &|s| sess.step_token(Some(s)))
}

/// `_identity_errors`: the messages only (same order).
pub fn identity_errors(
    sess: &Session<'_>,
    step: &Step,
    obj: &Value,
    token: Option<&str>,
) -> Result<Vec<String>> {
    Ok(identity_problems(sess, step, obj, token)?
        .into_iter()
        .map(|(_, m)| m)
        .collect())
}
