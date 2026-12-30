//! `put_document`: create a document (revision 1) or add revision N+1 (`revisions.put_document`).

use super::diff::ChunkKey;
use super::docs::{
    archive_path, backfill, doc_by_key, doc_row, insert_revision, manifest_bytes, manifest_path,
    read_manifest, revision_row, state_dir,
};
use super::hash::{h, new_doc_id, raw_sha256, text_sha256};
use super::rows::refresh_withdrawn;
use super::state::{plan_diff, seed_state};
use super::statejson::write_atomic;
use super::{POINTER, Result};
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use tks_chunker::ChunkConfig;
use tks_core::{Error, ErrorCode};
use tks_store::{Store, in_transaction, row_i64, row_str};
use tks_textnorm::normalize_newlines;
use tks_workspace::Workspace;

/// The arguments of [`put_document`].
#[derive(Debug, Clone)]
pub struct PutArgs<'a> {
    pub external_key: &'a str,
    pub text: &'a str,
    /// the date of the put: the anchor date of the revision it creates
    pub date: &'a str,
    pub fidelity: &'a str,
    pub doc_id: Option<&'a str>,
    /// the revision the caller thinks it creates (an optimistic check)
    pub revision: Option<i64>,
    pub file_name: Option<&'a str>,
    pub cfg: &'a ChunkConfig,
    /// manifest keys merged into the entry (`title`, `flags`)
    pub extra_meta: Option<&'a Map<String, Value>>,
}

/// The outcome of [`put_document`] (`{doc_id, created, revision, previous_revision, revision_changed, unchanged, diff, meta, warnings}`).
#[derive(Debug, Clone)]
pub struct PutResult {
    pub doc_id: String,
    pub created: bool,
    pub revision: i64,
    pub previous_revision: Option<i64>,
    pub revision_changed: bool,
    pub unchanged: bool,
    /// the `revision_diff` of the result: present when a revision >= 2 is created or the document has >= 2 revisions
    pub diff: Option<Value>,
    pub meta: Value,
    pub warnings: Vec<String>,
}

/// Remembers the bytes of every file touched, so a failure inside the unit restores them (created files are removed).
#[derive(Default)]
struct FileUndo {
    saved: Vec<(PathBuf, Option<Vec<u8>>)>,
    dirs: Vec<PathBuf>,
}

impl FileUndo {
    fn note(&mut self, path: &Path) {
        if !self.saved.iter().any(|(p, _)| p == path) {
            self.saved.push((
                path.to_path_buf(),
                if path.is_file() {
                    std::fs::read(path).ok()
                } else {
                    None
                },
            ));
        }
    }

    fn write(&mut self, path: &Path, data: &[u8]) -> Result<()> {
        self.note(path);
        write_atomic(path, data)
    }

    fn note_dir(&mut self, path: &Path) {
        if !path.exists() {
            self.dirs.push(path.to_path_buf());
        }
    }

    fn undo(&self) {
        for (p, b) in self.saved.iter().rev() {
            let _ = match b {
                None => std::fs::remove_file(p),
                Some(bytes) => write_atomic(p, bytes).map_err(|_| std::io::Error::other("undo")),
            };
        }
        for d in self.dirs.iter().rev() {
            let _ = std::fs::remove_dir_all(d);
        }
    }
}

/// D05 test hook: a function called with the name of a step of a put (`put:manifest_read` once the manifest was read,
/// `put:before_commit` before the unit commits). The class test of two processes uses it as a barrier; nothing sets it in
/// production, so a step is one atomic load.
static STEP_HOOK: std::sync::OnceLock<fn(&str)> = std::sync::OnceLock::new();

/// Install the step hook of [`put_document`] (tests only; the first call wins).
#[doc(hidden)]
pub fn set_step_hook(f: fn(&str)) {
    let _ = STEP_HOOK.set(f);
}

fn step(point: &str) {
    if let Some(f) = STEP_HOOK.get() {
        f(point);
    }
}

/// A fault-injection hook for the crash tests (`tks_core::failpoint` style): called at the named points of a put.
fn fault(point: &str) -> Result<()> {
    tks_core::failpoint::hit(point)
}

fn err(code: ErrorCode, msg: String, details: Value) -> Error {
    let mut e = Error::new(code, msg);
    e.details = Some(details);
    e
}

fn rev_meta(rev: i64, date: &str, sha: &str, rsha: &str) -> Value {
    json!({"revision": rev, "date": date, "text_sha256": sha, "raw_sha256": rsha})
}

/// Create a document (revision 1) or add revision N+1. One transaction; every file written is restored when anything fails.
///
/// D05: the whole put is one unit of work, begun BEFORE anything is read (on a read-write store the outermost unit is
/// `BEGIN IMMEDIATE`, [`tks_store::Store::begin`]): the database rows, the manifest and the passes files are read, changed and
/// written under the database write lock, so a put in another process waits at its `begin` instead of writing back a manifest it
/// read before this one changed it, and a failing put's undo (its [`FileUndo`] snapshot, taken under the lock) restores only its
/// own change. What the backfill of the start recorded is kept when the put itself is refused (it was its own unit before).
pub fn put_document(store: &dyn Store, ws: &Workspace, a: &PutArgs<'_>) -> Result<PutResult> {
    store.begin()?;
    let r = put_locked(store, ws, a);
    match r {
        Ok(v) => {
            store.commit()?;
            Ok(v)
        }
        Err(e) => {
            // the put's own writes were undone by its inner unit; what remains is the backfill's
            if store.commit().is_err() {
                let _ = store.rollback();
            }
            Err(e)
        }
    }
}

/// [`put_document`] under the write lock.
#[allow(clippy::too_many_lines)] // the put of the reference: checks, files, rows, undo, in its order
fn put_locked(store: &dyn Store, ws: &Workspace, a: &PutArgs<'_>) -> Result<PutResult> {
    let text = normalize_newlines(a.text);
    backfill(store, ws)?;
    let want_id = a.doc_id.filter(|d| !d.is_empty());
    let mut row = doc_by_key(store, a.external_key)?;
    if row.is_none()
        && let Some(did) = want_id
        && let Some(byid) = doc_row(store, did)?
    {
        let existing = row_str(&byid, "external_key").unwrap_or_default();
        if existing != a.external_key {
            return Err(err(
                ErrorCode::DocumentKeyConflict,
                format!("document {did} exists with another external_key"),
                json!({"doc_id": did, "path": "doc_id", "existing_external_key_sha256": h(existing)}),
            ));
        }
        row = Some(byid);
    }
    if let (Some(r), Some(did)) = (&row, want_id) {
        let rid = row_str(r, "doc_id").unwrap_or_default();
        if rid != did {
            return Err(err(
                ErrorCode::DocumentKeyConflict,
                format!("external_key belongs to document {rid}, not {did}"),
                json!({"doc_id": rid, "path": "doc_id"}),
            ));
        }
    }
    let mut man = read_manifest(ws);
    step("put:manifest_read");
    let now = store.now_iso();
    let mut undo = FileUndo::default();
    let (sha, rsha) = (text_sha256(&text), raw_sha256(&text));
    let Some(row) = row else {
        return create(store, ws, a, &text, &mut man, &now, &mut undo);
    };
    let did = row_str(&row, "doc_id").unwrap_or_default().to_string();
    let cur = row_i64(&row, "current_revision").unwrap_or(1);
    let Some(cur_row) = revision_row(store, &did, cur)? else {
        let mut e = Error::new(
            ErrorCode::NotFound,
            format!("document {did} has no stored text for revision {cur}"),
        );
        e.details = Some(json!({"doc_id": did}));
        return Err(e);
    };
    if let Some(revision) = a.revision {
        let hit = revision_row(store, &did, revision)?;
        if let Some(hit) = &hit {
            if row_str(hit, "text_sha256") != Some(sha.as_str()) {
                return Err(err(
                    ErrorCode::DocumentTextConflict,
                    format!("revision {revision} of {did} exists with different text"),
                    json!({"doc_id": did, "revision": revision, "path": "text", "current_revision": cur}),
                ));
            }
        } else if revision != cur + 1 {
            return Err(err(
                ErrorCode::DocumentTextConflict,
                format!("revision {revision} is not the next revision of {did} (current {cur})"),
                json!({"doc_id": did, "revision": revision, "path": "revision", "current_revision": cur}),
            ));
        }
    }
    let mut meta: Map<String, Value> = man
        .get(&did)
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    if row_str(&cur_row, "text_sha256") == Some(sha.as_str()) {
        // same normalised text: no-op
        return Ok(PutResult {
            doc_id: did,
            created: false,
            revision: cur,
            previous_revision: if cur > 1 { Some(cur - 1) } else { None },
            revision_changed: false,
            unchanged: true,
            diff: (cur >= 2).then(|| json!({"revision": cur, "previous_revision": cur - 1, "unchanged": true, "text_sha256": sha, "warnings": []})),
            meta: Value::Object(meta),
            warnings: Vec::new(),
        });
    }
    let new_rev = cur + 1;
    let mut warnings: Vec<String> = Vec::new();
    if a.date < row_str(&cur_row, "anchor_date").unwrap_or_default() {
        warnings.push("anchor_date_before_previous_revision".into());
    }
    let old_text = row_str(&cur_row, "text").unwrap_or_default().to_string();
    let plan = plan_diff(ws, &did, cur, &old_text, &text, a.cfg);
    let fname = meta
        .get("file")
        .and_then(Value::as_str)
        .filter(|f| !f.is_empty())
        .map(str::to_string)
        .or_else(|| {
            row_str(&row, "file")
                .filter(|f| !f.is_empty())
                .map(str::to_string)
        })
        .unwrap_or_else(|| format!("{}-{did}.md", a.date));
    let mut revs: Vec<Value> = meta
        .get("revisions")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    if revs.is_empty() {
        revs = vec![rev_meta(
            1,
            row_str(&cur_row, "anchor_date").unwrap_or_default(),
            row_str(&cur_row, "text_sha256").unwrap_or_default(),
            row_str(&cur_row, "raw_sha256").unwrap_or_default(),
        )];
    }
    revs.retain(|r| r.get("revision").and_then(Value::as_i64) != Some(new_rev));
    revs.push(rev_meta(new_rev, a.date, &sha, &rsha));
    let fidelity_kept = meta
        .get("type")
        .filter(|v| tks_core::pyval::truthy(v))
        .cloned()
        .unwrap_or_else(|| json!(a.fidelity));
    for (k, v) in [
        ("file", json!(fname)),
        ("type", fidelity_kept),
        ("date", json!(a.date)),
        ("revision", json!(new_rev)),
        ("revisions", Value::Array(revs)),
        ("source", json!(a.external_key)),
    ] {
        meta.insert(k.into(), v);
    }
    if meta.get("modified").is_some_and(|v| !v.is_null()) {
        meta.insert("modified".into(), json!(a.date));
    }
    if let Some(extra) = a.extra_meta {
        for (k, v) in extra {
            meta.insert(k.clone(), v.clone());
        }
    }
    man.insert(did.clone(), Value::Object(meta.clone()));
    let docs = ws.corpus_dir.join("docs");
    let mut seeded = super::state::Seeded::default();
    // `cfg.recategorize_revisions` of `PassConfig.of(policies.passes)` (XF-6; default on)
    let recategorize = ws
        .policies
        .passes
        .iter()
        .find(|(k, _)| k == "recategorize_revisions")
        .is_none_or(|(_, v)| *v != 0);
    in_transaction(store, || {
        let mut body = || -> Result<()> {
            undo.note_dir(&state_dir(ws, &did, new_rev));
            undo.write(&archive_path(ws, &did, cur), old_text.as_bytes())?;
            undo.write(&archive_path(ws, &did, new_rev), text.as_bytes())?;
            seeded = seed_state(ws, &did, cur, new_rev, &old_text, &text, &plan, recategorize)?;
            fault("revision:after_seed")?;
            let ptr = ws.passes_base().join("passes").join(&did).join(POINTER);
            if ptr.parent().is_some_and(Path::is_dir) {
                undo.write(
                    &ptr,
                    super::statejson::dumps(&json!({"current": new_rev})).as_bytes(),
                )?;
            }
            undo.write(&manifest_path(ws), &manifest_bytes(&man))?; // the commit point of the file side
            fault("revision:after_manifest")?;
            undo.write(&docs.join(&fname), text.as_bytes())?;
            store.execute(
                "UPDATE documents SET current_revision=?, file=?, updated_at=? WHERE doc_id=?",
                &[json!(new_rev), json!(fname), json!(now), json!(did)],
            )?;
            insert_revision(store, &did, new_rev, &text, a.date, &now, Some(cur))?;
            let cols = [
                "doc_id",
                "revision",
                "chunk_id",
                "idx",
                "own_sha256",
                "context_sha256",
                "change",
                "reused_from_revision",
                "reused_from_chunk",
            ];
            let sql = store
                .dialect()
                .upsert("revision_chunks", &cols, &["doc_id", "revision", "chunk_id"]);
            let cm = &plan.diff.map;
            for k in &plan.new_keys {
                insert_chunk_row(store, &sql, &did, new_rev, cur, k, cm)?;
            }
            fault("revision:before_withdraw")?;
            refresh_withdrawn(store, &did, ws)?;
            step("put:before_commit");
            fault("revision:before_commit")
        };
        match body() {
            Ok(()) => Ok(()),
            Err(e) => {
                undo.undo();
                Err(e)
            }
        }
    })?;
    let diff = json!({
        "revision": new_rev,
        "previous_revision": cur,
        "unchanged": false,
        "text_sha256": sha,
        "chunks": plan.diff.counts(),
        "state_seeded": seeded.seeded,
        "answers_reused": seeded.answers_copied,
        "warnings": warnings,
    });
    Ok(PutResult {
        doc_id: did,
        created: false,
        revision: new_rev,
        previous_revision: Some(cur),
        revision_changed: true,
        unchanged: false,
        diff: Some(diff),
        meta: Value::Object(meta),
        warnings,
    })
}

fn insert_chunk_row(
    store: &dyn Store,
    sql: &str,
    did: &str,
    new_rev: i64,
    cur: i64,
    k: &ChunkKey,
    cm: &BTreeMap<String, super::MapEntry>,
) -> Result<()> {
    let Some(m) = cm.get(&k.id) else { return Ok(()) };
    store.execute(
        sql,
        &[
            json!(did),
            json!(new_rev),
            json!(k.id),
            json!(k.idx),
            json!(k.own_sha256),
            json!(k.context_sha256),
            json!(m.change),
            if m.from_chunk.is_some() {
                json!(cur)
            } else {
                Value::Null
            },
            m.from_chunk.as_ref().map_or(Value::Null, |c| json!(c)),
        ],
    )?;
    Ok(())
}

/// DI-1: a plain name of one file: 1..=160 characters of letters, digits, `.`, `_`, `-`, not starting with a dot, no `..`.
#[must_use]
pub fn safe_file_part(v: &str) -> bool {
    !v.is_empty()
        && v.len() <= 160
        && !v.starts_with('.')
        && !v.contains("..")
        && v.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
}

fn create(
    store: &dyn Store,
    ws: &Workspace,
    a: &PutArgs<'_>,
    text: &str,
    man: &mut Map<String, Value>,
    now: &str,
    undo: &mut FileUndo,
) -> Result<PutResult> {
    let explicit = a.doc_id.filter(|d| !d.is_empty());
    let did = explicit.map_or_else(|| new_doc_id(a.external_key), str::to_string);
    // DI-1: a document id and a file name name one file of the documents directory: never a path (`/`, `\\`, `..`, a leading dot)
    for (what, v) in [
        ("doc_id", Some(did.as_str())),
        ("file_name", a.file_name.filter(|f| !f.is_empty())),
    ] {
        if let Some(v) = v
            && !safe_file_part(v)
        {
            return Err(err(
                ErrorCode::InvalidRequest,
                format!(
                    "{what} {v:?} is not a plain name (letters, digits, `.`, `_`, `-`; no path, no leading dot)"
                ),
                json!({"path": what}),
            ));
        }
    }
    // a new document names its file after itself (IN-5), so `doc_key(source_doc)` (facts) is the document id (commitments): one id
    // per document, whether the caller gave the id or not
    let fname = a
        .file_name
        .filter(|f| !f.is_empty())
        .map_or_else(|| format!("{did}.md"), str::to_string);
    let mut meta = Map::new();
    meta.insert("file".into(), json!(fname));
    meta.insert("type".into(), json!(a.fidelity));
    meta.insert("date".into(), json!(a.date));
    meta.insert("source".into(), json!(a.external_key));
    if let Some(extra) = a.extra_meta {
        for (k, v) in extra {
            meta.insert(k.clone(), v.clone());
        }
    }
    in_transaction(store, || {
        let mut body = || -> Result<()> {
            undo.write(&ws.corpus_dir.join("docs").join(&fname), text.as_bytes())?;
            man.insert(did.clone(), Value::Object(meta.clone()));
            fault("created:before_manifest")?;
            undo.write(&manifest_path(ws), &manifest_bytes(man))?;
            store.execute(
                "INSERT INTO documents (doc_id, external_key, current_revision, file, created_at, updated_at) VALUES (?,?,?,?,?,?)",
                &[json!(did), json!(a.external_key), json!(1), json!(fname), json!(now), json!(now)],
            )?;
            insert_revision(store, &did, 1, text, a.date, now, None)?;
            step("put:before_commit");
            fault("created:before_commit")
        };
        match body() {
            Ok(()) => Ok(()),
            Err(e) => {
                undo.undo();
                Err(e)
            }
        }
    })?;
    Ok(PutResult {
        doc_id: did,
        created: true,
        revision: 1,
        previous_revision: None,
        revision_changed: true,
        unchanged: false,
        diff: None,
        meta: Value::Object(meta),
        warnings: Vec::new(),
    })
}

#[cfg(test)]
mod di_tests {
    use super::safe_file_part;

    /// DI-1, class `class_document_id_is_never_a_path`: a caller's `doc_id` or file name becomes a file of the documents directory
    /// only when it is a plain name; a path, a parent step, a hidden name, an empty or an over-long one is refused.
    #[test]
    fn class_document_id_is_never_a_path() {
        for ok in [
            "doc_0123456789abcdef01234567",
            "em-20300304-01",
            "notes.v2_final-3",
            "dd-20310101-ff",
        ] {
            assert!(safe_file_part(ok), "{ok}");
        }
        let long = "a".repeat(161);
        for bad in [
            "",
            "../x",
            "a/../b",
            "a/b",
            "/abs",
            "a\\b",
            ".hidden",
            "x..y",
            "a b",
            "ümlaut",
            "tab\tname",
            long.as_str(),
        ] {
            assert!(!safe_file_part(bad), "{bad:?}");
        }
    }
}
