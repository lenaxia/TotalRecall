//! rustK adapters (stream `kt`): see NOTES-K. Same fixed signature as the other adapter files.
#![allow(clippy::unnecessary_wraps)]

use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tks_core::{ErrorCode, Fault, FaultKind};
use tks_tasks::identity::identity_problems_with;
use tks_tasks::session::{Step, step_token_of};
use tks_tasks::tasks::{PLAN_KINDS, STAGES, doc_stage, issue_code, kind_of_stage, priority, template};

pub type Adapter = fn(&Value) -> Result<Value, Fault>;

/// `(function id, adapter)` of every function of this file.
pub const ADAPTERS: &[(&str, Adapter)] = &[
    ("passes.step_token", ps_step_token),
    ("passes.identity_problems", ps_identity_problems),
    ("tasks.item_kinds", tk_item_kinds),
    ("tasks.issue_code", tk_issue_code),
    ("tasks.doc_stage", tk_doc_stage),
];

#[must_use]
pub fn lookup(function: &str) -> Option<Adapter> {
    ADAPTERS.iter().find(|(f, _)| *f == function).map(|(_, a)| *a)
}

fn req_str<'a>(i: &'a Value, key: &str) -> Result<&'a str, Fault> {
    match i.get(key) {
        None => Err(Fault::new(FaultKind::MissingKey, key.to_string())),
        Some(Value::String(s)) => Ok(s),
        Some(_) => Err(Fault::invalid_type(format!("{key}: expected str"))),
    }
}

fn req_usize(i: &Value, key: &str) -> Result<usize, Fault> {
    match i.get(key) {
        None => Err(Fault::new(FaultKind::MissingKey, key.to_string())),
        Some(v) => v
            .as_u64()
            .and_then(|n| usize::try_from(n).ok())
            .ok_or_else(|| Fault::invalid_type(format!("{key}: expected a count"))),
    }
}

/// The 16-hex text digest the session of the reference holds (`sha256(text)[:16]`).
fn digest(text: &str) -> String {
    use std::fmt::Write as _;
    let h = Sha256::digest(text.as_bytes());
    let mut out = String::with_capacity(16);
    for b in &h[..8] {
        let _ = write!(out, "{b:02x}");
    }
    out
}

fn opt_chunk(v: &Value) -> Option<&str> {
    v.get("chunk").and_then(Value::as_str)
}

fn ps_step_token(i: &Value) -> Result<Value, Fault> {
    let doc = req_str(i, "doc_id")?;
    let stage = req_str(i, "stage")?;
    let text = req_str(i, "text")?;
    let applied = req_usize(i, "applied")?;
    Ok(json!(step_token_of(
        doc,
        stage,
        opt_chunk(i),
        &digest(text),
        applied
    )))
}

fn ps_identity_problems(i: &Value) -> Result<Value, Fault> {
    let doc = req_str(i, "doc_id")?;
    let text = req_str(i, "text")?;
    let applied = req_usize(i, "applied")?;
    let st = i
        .get("step")
        .ok_or_else(|| Fault::new(FaultKind::MissingKey, "step"))?;
    let step = Step::probe(req_str(st, "stage")?, opt_chunk(st));
    let answer = i.get("answer").unwrap_or(&Value::Null);
    let token = i.get("token").and_then(Value::as_str);
    let dg = digest(text);
    let out = identity_problems_with(doc, &step, answer, token, &|s| {
        Ok(step_token_of(doc, &s.stage, s.chunk.as_deref(), &dg, applied))
    })
    .map_err(|e| Fault::new(FaultKind::Other, e.message))?;
    Ok(Value::Array(
        out.into_iter()
            .map(|(c, _): (ErrorCode, String)| json!(c.as_str()))
            .collect(),
    ))
}

fn tk_item_kinds(_i: &Value) -> Result<Value, Fault> {
    let kinds: Vec<&str> = STAGES.iter().filter_map(|s| kind_of_stage(s)).collect();
    let mut kos = serde_json::Map::new();
    for (s, k) in STAGES.iter().zip(&kinds) {
        kos.insert((*s).to_string(), json!(k));
    }
    let mut tmpl = serde_json::Map::new();
    let mut prio = serde_json::Map::new();
    for k in &kinds {
        let (a, b, c, d) = template(k);
        tmpl.insert((*k).to_string(), json!([a, b, c, d]));
        prio.insert((*k).to_string(), json!(priority(k)));
    }
    Ok(json!({"kind_of_stage": kos, "templates": tmpl, "priority": prio, "plan_kinds": PLAN_KINDS}))
}

fn tk_issue_code(i: &Value) -> Result<Value, Fault> {
    Ok(json!(issue_code(req_str(i, "message")?)))
}

fn tk_doc_stage(i: &Value) -> Result<Value, Fault> {
    let flag = |k: &str| {
        i.get(k)
            .is_some_and(|v| v.as_bool().unwrap_or_else(|| tks_core::pyval::truthy(v)))
    };
    let count = |k: &str, dflt: usize| -> Result<usize, Fault> {
        match i.get(k) {
            None => Ok(dflt),
            Some(_) => req_usize(i, k),
        }
    };
    Ok(json!(doc_stage(
        flag("have_chunks"),
        flag("has_pass1"),
        req_usize(i, "chunks")?,
        req_usize(i, "extract_done")?,
        req_usize(i, "review_done")?,
        flag("relations_on"),
        count("relations_done", 0)?,
        match i.get("relations_needed") {
            None | Some(Value::Null) => None,
            Some(_) => Some(req_usize(i, "relations_needed")?),
        },
    )))
}
