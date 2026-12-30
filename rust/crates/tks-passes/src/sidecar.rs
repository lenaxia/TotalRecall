//! The post-passes of the reconciled records of one document: the sidecar files of the passes state directory, applied after
//! `reconcile` in a fixed order (`owner_fixes.json`, `owner_infer.json`, `stated_by.json`, `due_resolve.json`). No file: no change.
//! The due guard refuses a `due_resolve.json` that would change a due a record already has (`DueGuardError`).

use serde_json::{Value, json};
use tks_core::{Error, ErrorCode};
use tks_tasks::Session;
use tks_tasks::json::read_json;

type Result<T> = std::result::Result<T, Error>;

fn fault(f: &tks_core::Fault) -> Error {
    Error::new(ErrorCode::Internal, format!("{}: {}", f.kind.as_str(), f.message))
}

/// The `fixes` list of a sidecar (empty when the file is missing, not an object or `fixes` is not a list).
fn fixes_of(sess: &Session<'_>, file: &str) -> Vec<Value> {
    if !sess.persist {
        return Vec::new();
    }
    read_json(&sess.p(&[file]))
        .and_then(|d| d.get("fixes").and_then(Value::as_array).cloned())
        .unwrap_or_default()
}

/// `owner_fix.apply_sidecar(sess, records)`.
pub fn owner_fixes(sess: &Session<'_>, records: &mut [Value]) -> Result<Value> {
    let data = if sess.persist {
        read_json(&sess.p(&["owner_fixes.json"]))
    } else {
        None
    };
    let fixes: Vec<Value> = data
        .as_ref()
        .and_then(|d| d.get("fixes"))
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let c = tks_owner_rule::apply_sidecar(records, &fixes).map_err(|f| fault(&f))?;
    Ok(
        json!({"layout": c.layout, "unverified": c.unverified, "owner_not_in_chunk": c.owner_not_in_chunk, "unmatched": c.unmatched}),
    )
}

/// `owner_infer.apply_sidecar(sess, records)`.
pub fn owner_infer(sess: &Session<'_>, records: &mut [Value]) -> Result<Value> {
    let fixes = fixes_of(sess, "owner_infer.json");
    let c =
        tks_owner_rule::infer::apply_fixes(records, &fixes, &sess.meta, &sess.text).map_err(|f| fault(&f))?;
    Ok(c.to_value())
}

/// `stated_by.apply_sidecar(sess, records)`.
pub fn stated_by(sess: &Session<'_>, records: &mut [Value]) -> Result<Value> {
    let fixes = fixes_of(sess, "stated_by.json");
    let c = tks_owner_rule::stated::apply_fixes(records, &fixes).map_err(|f| fault(&f))?;
    Ok(c.to_value())
}

/// `thread_rows.json` (DECISIONS RX-12, RX-13): the structure-based rows and repairs of `tks_threads`, applied after every other
/// sidecar. `None` when the document has no such file (the reconciled answer then has no `thread_rows` key).
pub fn thread_rows(sess: &Session<'_>, records: &mut Vec<Value>) -> Option<Value> {
    if !sess.persist || !sess.p(&[tks_threads::FILE]).exists() {
        return None;
    }
    let fixes = fixes_of(sess, tks_threads::FILE);
    Some(tks_threads::apply_fixes(records, &fixes).to_value())
}

/// A `due_resolve` sidecar would change the due a record already has.
#[derive(Debug, Clone)]
pub struct DueGuardError {
    pub doc: String,
    pub violations: Vec<(String, String, Option<String>)>,
}

impl std::fmt::Display for DueGuardError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let list: Vec<String> = self
            .violations
            .iter()
            .take(5)
            .map(|(k, b, a)| format!("{k} {b}->{}", a.as_deref().unwrap_or("None")))
            .collect();
        write!(
            f,
            "due_resolve guard: {} existing due(s) would change in {}: {}{}",
            self.violations.len(),
            self.doc,
            list.join(", "),
            if self.violations.len() > 5 { " ..." } else { "" }
        )
    }
}

/// What can go wrong while applying the sidecars.
#[derive(Debug)]
pub enum SidecarError {
    DueGuard(DueGuardError),
    Other(Error),
}

impl From<Error> for SidecarError {
    fn from(e: Error) -> Self {
        Self::Other(e)
    }
}

impl std::fmt::Display for SidecarError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::DueGuard(g) => g.fmt(f),
            Self::Other(e) => write!(f, "{}: {}", e.code, e.message),
        }
    }
}

/// `due_resolve.apply_sidecar(sess, records)`; the guard runs first and refuses (`DueGuardError`) before anything is changed.
pub fn due_resolve(sess: &Session<'_>, records: &mut [Value]) -> std::result::Result<Value, SidecarError> {
    use tks_owner_rule::due_resolve as dr;
    let fixes = fixes_of(sess, "due_resolve.json");
    if !fixes.is_empty() {
        let bad = dr::guard_violations(records, &fixes, &sess.meta, &sess.text)
            .map_err(|f| SidecarError::Other(fault(&f)))?;
        if !bad.is_empty() {
            return Err(SidecarError::DueGuard(DueGuardError {
                doc: sess.doc_id.clone(),
                violations: bad.into_iter().map(|v| (v.key, v.before, v.after)).collect(),
            }));
        }
    }
    let c = dr::apply_fixes(records, &fixes, Some(&sess.meta), &sess.text, true)
        .map_err(|f| SidecarError::Other(fault(&f)))?;
    Ok(c.to_value())
}
