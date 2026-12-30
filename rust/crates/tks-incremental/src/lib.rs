//! `tks-incremental`: incremental, drift-free reconcile + apply (port of `tks/incremental.py`, docs/DECISIONS.md IC-1..IC-4, SJ-4).
//!
//! The database is a projection of files. A document is reconciled again only when its INPUTS changed ([`input_digest`]: the text,
//! the manifest fields the reconcile reads, every accepted step and sidecar of every revision, the reconcile options, the document's
//! entries in the other batch files); the digest is stamped into `reconciled.json` only after the rows were applied ([`stamp`]). The
//! entry a reconcile writes is the UNION of what the other batch files say about the document and its own items ([`union_entry`]).
//! The orchestration (`reconcile_and_apply`, `project_all`) lives in tks-review, above the passes engine.

use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use tks_core::SortDyn;
use tks_store::pyjson::dumps_sorted;
use tks_store::{Store, row_i64, row_str};

/// The version of the digest recipe.
pub const DIGEST_VERSION: &str = "ic1";
/// Files written BY reconcile / step bookkeeping, not read by it.
pub const OUTPUT_FILES: [&str; 4] = ["reconciled.json", "current.json", "errors.json", "stale.json"];
/// Directories written by reconcile.
pub const OUTPUT_DIRS: [&str; 1] = ["prompts"];
/// The batch sub-directories and the list keys of their entries (`LIST_KEYS`, in this order).
pub const LIST_KEYS: [(&str, [&str; 2]); 2] = [
    ("responses", ["facts", "unresolved_mentions"]),
    ("c_responses", ["records", "entities"]),
];
/// `reject_reason` of a staged fact a re-reconcile no longer states (SJ-4).
pub const REPLACED_REASON: &str = "replaced_by_reextraction";

/// The `batch-*.json` files of `<out_dir>/<sub>/` except `batch-passes.json`, in file-name order.
#[must_use]
pub fn foreign_files(out_dir: &Path, sub: &str) -> Vec<PathBuf> {
    let d = out_dir.join(sub);
    let mut v: Vec<PathBuf> = std::fs::read_dir(&d)
        .map(|rd| {
            rd.filter_map(Result::ok)
                .map(|e| e.path())
                .filter(|p| {
                    p.file_name().and_then(|n| n.to_str()).is_some_and(|n| {
                        n.starts_with("batch-")
                            && Path::new(n).extension().is_some_and(|e| e == "json") // case-sensitive, as `glob("batch-*.json")`
                            && n != "batch-passes.json"
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    v.sort_dyn();
    v
}

/// The entries of `doc_id` in every batch file of `<out_dir>/<sub>/` except `batch-passes.json`, in file-name order.
#[must_use]
pub fn foreign_entries(out_dir: &Path, sub: &str, doc_id: &str) -> Vec<Value> {
    foreign_files(out_dir, sub)
        .iter()
        .filter_map(|f| {
            tks_tasks::json::shared_object(f)?
                .get(doc_id)
                .filter(|e| e.is_object())
                .cloned()
        })
        .collect()
}

fn list_keys(sub: &str) -> &'static [&'static str] {
    LIST_KEYS
        .iter()
        .find(|(s, _)| *s == sub)
        .map_or(&[], |(_, k)| k.as_slice())
}

/// The batch entry of a document: every list item of the foreign entries (in order), then the reconcile's own items that are not
/// already there (exact equality). Keys other than the lists come from the reconcile.
#[must_use]
pub fn union_entry(foreign: &[Value], own: &Value, sub: &str) -> Value {
    if foreign.is_empty() {
        return own.clone();
    }
    let mut out = own.as_object().cloned().unwrap_or_default();
    for k in list_keys(sub) {
        let mut seen: BTreeSet<String> = BTreeSet::new();
        let mut items = Vec::new();
        for src in foreign.iter().chain(std::iter::once(own)) {
            if let Some(Value::Array(a)) = src.get(*k) {
                for it in a {
                    if seen.insert(dumps_sorted(it)) {
                        items.push(it.clone());
                    }
                }
            }
        }
        if !items.is_empty() || own.get(*k).is_some() {
            out.insert((*k).to_string(), Value::Array(items));
        }
    }
    Value::Object(out)
}

/// What [`input_digest`] reads of one document (a `passes.Session` and the workspace policy).
#[derive(Debug, Clone)]
pub struct DigestInput<'a> {
    pub doc_id: &'a str,
    pub sha: &'a str,
    pub revision: i64,
    pub meta: &'a Value,
    /// `PassConfig.asdict()`
    pub cfg: &'a Value,
    pub derive: bool,
    pub derive_rule_version: Option<i64>,
    /// `<passes base>/passes/<doc>`
    pub doc_dir: &'a Path,
}

/// Every file under `root`, as (relative parts, path), sorted the way `sorted(Path.rglob("*"))` sorts them (by parts).
fn files_under(root: &Path) -> Vec<(Vec<String>, PathBuf)> {
    let mut out = Vec::new();
    let mut stack = vec![(Vec::<String>::new(), root.to_path_buf())];
    while let Some((parts, dir)) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&dir) else {
            continue;
        };
        for e in rd.filter_map(Result::ok) {
            let name = e.file_name().to_string_lossy().into_owned();
            let p = e.path();
            let mut ps = parts.clone();
            ps.push(name);
            match std::fs::metadata(&p) {
                Ok(m) if m.is_dir() => stack.push((ps, p)),
                Ok(m) if m.is_file() => out.push((ps, p)),
                _ => {}
            }
        }
    }
    out.sort_by_dyn(|a, b| a.0.cmp(&b.0));
    out
}

/// Digest of everything pass 4 reads for this document, except the registry (`input_digest`): 32 hex characters.
#[must_use]
pub fn input_digest(d: &DigestInput<'_>) -> String {
    let mut h = Sha256::new();
    h.update(DIGEST_VERSION.as_bytes());
    let mut flags: Vec<Value> = d
        .meta
        .get("flags")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    flags.sort_by_key_dyn(tks_sources_str);
    h.update(
        dumps_sorted(&json!({"sha": d.sha, "revision": d.revision, "date": d.meta.get("date"), "type": d.meta.get("type"),
                              "flags": flags, "cfg": d.cfg}))
        .as_bytes(),
    );
    h.update(dumps_sorted(&json!({"derive": d.derive})).as_bytes());
    if let Some(v) = d.derive_rule_version {
        h.update(dumps_sorted(&json!({"derive_rule_version": v})).as_bytes());
    }
    if d.doc_dir.is_dir() {
        for (parts, p) in files_under(d.doc_dir) {
            let name = parts.last().map_or("", String::as_str);
            if OUTPUT_FILES.contains(&name)
                || parts.iter().any(|x| OUTPUT_DIRS.contains(&x.as_str()))
                || name.contains(".tmp")
            {
                continue;
            }
            h.update(parts.join("/").as_bytes());
            h.update(b"\0");
            match std::fs::read(&p) {
                Ok(b) => h.update(Sha256::digest(&b)),
                Err(_) => h.update(b"?"),
            }
        }
    }
    let out_dir = out_dir_of(d.doc_dir);
    for (sub, _) in LIST_KEYS {
        h.update(dumps_sorted(&Value::Array(foreign_entries(&out_dir, sub, d.doc_id))).as_bytes());
    }
    let hex = h.finalize().iter().fold(String::new(), |mut acc, b| {
        use std::fmt::Write as _;
        let _ = write!(acc, "{b:02x}");
        acc
    });
    hex[..32].to_string()
}

fn tks_sources_str(v: &Value) -> String {
    v.as_str().map_or_else(|| v.to_string(), str::to_string)
}

/// `<passes base>` of a document directory `<passes base>/passes/<doc>`.
#[must_use]
pub fn out_dir_of(doc_dir: &Path) -> PathBuf {
    doc_dir
        .parent()
        .and_then(Path::parent)
        .map_or_else(|| PathBuf::from("."), Path::to_path_buf)
}

/// The digest stamped into `<state dir>/reconciled.json`, if any.
#[must_use]
pub fn stored_digest(state_dir: &Path) -> Option<String> {
    let v: Value =
        tks_core::json::parse_slice(&std::fs::read(state_dir.join("reconciled.json")).ok()?).ok()?;
    v.get("input_digest").and_then(Value::as_str).map(str::to_string)
}

/// The document was reconciled AND applied from exactly its present inputs, and its batch entries are still there.
#[must_use]
pub fn is_current(d: &DigestInput<'_>, state_dir: &Path) -> bool {
    let Some(dg) = stored_digest(state_dir) else {
        return false;
    };
    if dg != input_digest(d) {
        return false;
    }
    let out_dir = out_dir_of(d.doc_dir);
    LIST_KEYS.iter().all(|(sub, _)| {
        tks_tasks::json::shared_object(&out_dir.join(sub).join("batch-passes.json"))
            .is_some_and(|m| m.contains_key(d.doc_id))
    })
}

/// Stamp `digest` into `<state dir>/reconciled.json` (only when it is an object with another digest).
pub fn stamp(state_dir: &Path, digest: &str) -> Result<(), tks_core::Error> {
    let p = state_dir.join("reconciled.json");
    let Some(Value::Object(mut rec)) = tks_tasks::json::read_json(&p) else {
        return Ok(());
    };
    if rec.get("input_digest").and_then(Value::as_str) == Some(digest) {
        return Ok(());
    }
    rec.insert("input_digest".into(), json!(digest));
    tks_tasks::json::write_json(&p, &Value::Object(rec), &[])
}

/// A document reconciled AGAIN at the same revision (SJ-4): its open staged facts the new batch entry no longer states are closed
/// (`rejected`, [`REPLACED_REASON`]). Only revision-1 documents; confirmed facts are never touched. Returns the fact ids closed.
pub fn close_replaced(
    store: &dyn Store,
    doc_ids: &[String],
    made: &BTreeSet<String>,
) -> tks_store::Result<Vec<String>> {
    if doc_ids.is_empty() || !store.has_table("staged_facts")? {
        return Ok(Vec::new());
    }
    let has_revs = store.has_table("document_revisions")?;
    let mut ids = doc_ids.to_vec();
    ids.sort_dyn();
    let mut closed = Vec::new();
    for d in &ids {
        if has_revs {
            let revs = store.query(
                "SELECT revision AS r FROM document_revisions WHERE doc_id=? ORDER BY revision DESC LIMIT 1",
                &[json!(d)],
            )?;
            if revs
                .first()
                .is_some_and(|r| row_i64(r, "r").filter(|n| *n != 0).unwrap_or(1) > 1)
            {
                continue;
            }
        }
        for r in store.query(
            "SELECT fact_id FROM staged_facts WHERE doc_id=? AND status='open' ORDER BY fact_id",
            &[json!(d)],
        )? {
            let Some(fid) = row_str(&r, "fact_id") else {
                continue;
            };
            if !made.contains(fid) {
                store.execute(
                    "UPDATE staged_facts SET status='rejected', reject_reason=? WHERE fact_id=?",
                    &[json!(REPLACED_REASON), json!(fid)],
                )?;
                closed.push(fid.to_string());
            }
        }
    }
    Ok(closed)
}

/// The hook that brings the read caches (search index, mentions) up to date after a write (`refresh_read_caches`); registered by
/// the crate that owns them. A failure costs only the rebuild at the first query.
pub type RefreshFn = fn(&dyn Store);

static REFRESH: OnceLock<Mutex<Vec<RefreshFn>>> = OnceLock::new();

/// Register a read-cache refresher (the search index, the mentions cache, ...).
pub fn register_refresh(f: RefreshFn) {
    if let Ok(mut v) = REFRESH.get_or_init(|| Mutex::new(Vec::new())).lock()
        && !v.iter().any(|g| std::ptr::fn_addr_eq(*g, f))
    {
        v.push(f);
    }
}

/// `refresh_read_caches(store)`: run every registered refresher (never fails).
pub fn refresh_read_caches(store: &dyn Store) {
    let fs: Vec<RefreshFn> = REFRESH
        .get()
        .and_then(|m| m.lock().ok().map(|v| v.clone()))
        .unwrap_or_default();
    for f in fs {
        f(store);
    }
}

#[cfg(test)]
mod tests;
