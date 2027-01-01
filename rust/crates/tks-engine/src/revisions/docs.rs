//! Paths and the manifest, the `documents` / `document_revisions` rows, `backfill`.

use super::hash::{raw_sha256, text_sha256};
use super::statejson::write_atomic;
use super::{Result, json_revision};
use serde_json::{Map, Value, json};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use tks_chunker::ChunkConfig;
use tks_core::CollectBTree;
use tks_core::SortDyn;
use tks_core::ids::{Part, stable_hex};
use tks_store::{Row, Store, in_transaction, row_i64, row_str};
use tks_workspace::Workspace;

/// `manifest.json` of the corpus.
#[must_use]
pub fn manifest_path(ws: &Workspace) -> PathBuf {
    ws.corpus_dir.join("manifest.json")
}

/// The manifest as an object (`{}` when the file is missing or unreadable, as the reference).
#[must_use]
pub fn read_manifest(ws: &Workspace) -> Map<String, Value> {
    read_manifest_in(&ws.corpus_dir)
}

/// [`read_manifest`] of a corpus directory.
#[must_use]
pub fn read_manifest_in(corpus: &Path) -> Map<String, Value> {
    match std::fs::read(corpus.join("manifest.json"))
        .ok()
        .and_then(|b| String::from_utf8(b).ok())
        .and_then(|t| tks_core::json::parse_str(&t).ok())
    {
        Some(Value::Object(m)) => m,
        _ => Map::new(),
    }
}

/// `json.dumps(manifest, indent=2)` as bytes, atomically.
pub fn write_manifest(ws: &Workspace, manifest: &Map<String, Value>) -> Result<()> {
    write_atomic(&manifest_path(ws), manifest_bytes(manifest).as_slice())
}

/// The bytes of `json.dumps(manifest, indent=2)`.
#[must_use]
pub fn manifest_bytes(manifest: &Map<String, Value>) -> Vec<u8> {
    tks_core::pyjson::dumps_indent(&Value::Object(manifest.clone()), 2).into_bytes()
}

/// `docs/revisions/<doc_id>.r<N>.md`.
#[must_use]
pub fn archive_path(ws: &Workspace, doc_id: &str, revision: i64) -> PathBuf {
    archive_path_in(&ws.corpus_dir, doc_id, revision)
}

/// [`archive_path`] of a corpus directory.
#[must_use]
pub fn archive_path_in(corpus: &Path, doc_id: &str, revision: i64) -> PathBuf {
    corpus
        .join("docs")
        .join("revisions")
        .join(format!("{doc_id}.r{revision}.md"))
}

/// `passes/<doc>/` for revision 1 (the legacy path), `passes/<doc>/r<N>/` for N >= 2.
#[must_use]
pub fn state_dir(ws: &Workspace, doc_id: &str, revision: i64) -> PathBuf {
    let base = ws.passes_base().join("passes").join(doc_id);
    if revision <= 1 {
        base
    } else {
        base.join(format!("r{revision}"))
    }
}

/// The revision of a manifest entry: an integer >= 1, else 1.
#[must_use]
pub fn meta_revision(meta: &Value) -> i64 {
    json_revision(meta.get("revision").filter(|v| !v.is_boolean()))
}

/// `SELECT * FROM documents WHERE doc_id=?`.
pub fn doc_row(store: &dyn Store, doc_id: &str) -> Result<Option<Row>> {
    Ok(store
        .query(
            "SELECT * FROM documents WHERE doc_id=? ORDER BY doc_id",
            &[json!(doc_id)],
        )?
        .into_iter()
        .next())
}

/// `SELECT * FROM documents WHERE external_key=?`.
pub fn doc_by_key(store: &dyn Store, external_key: &str) -> Result<Option<Row>> {
    Ok(store
        .query(
            "SELECT * FROM documents WHERE external_key=? ORDER BY doc_id",
            &[json!(external_key)],
        )?
        .into_iter()
        .next())
}

/// The current revision of a document (1 for an unknown one).
pub fn current_revision(store: &dyn Store, doc_id: &str) -> Result<i64> {
    Ok(doc_row(store, doc_id)?
        .and_then(|r| row_i64(&r, "current_revision"))
        .unwrap_or(1))
}

/// One `document_revisions` row.
pub fn revision_row(store: &dyn Store, doc_id: &str, revision: i64) -> Result<Option<Row>> {
    Ok(store
        .query(
            "SELECT * FROM document_revisions WHERE doc_id=? AND revision=? ORDER BY revision",
            &[json!(doc_id), json!(revision)],
        )?
        .into_iter()
        .next())
}

/// The text of a revision.
pub fn revision_text(store: &dyn Store, doc_id: &str, revision: i64) -> Result<Option<String>> {
    Ok(revision_row(store, doc_id, revision)?.and_then(|r| row_str(&r, "text").map(str::to_string)))
}

/// Every revision of a document, oldest first (hashes, anchor, supersedes, `chars` = the text length in code points).
pub fn list_revisions(store: &dyn Store, doc_id: &str) -> Result<Vec<Row>> {
    store.query(
        "SELECT doc_id, revision, text_sha256, raw_sha256, anchor_date, ingested_at, supersedes_revision, LENGTH(text) AS chars \
         FROM document_revisions WHERE doc_id=? ORDER BY revision",
        &[json!(doc_id)],
    )
}

/// The anchor date of a revision, else `default`.
pub fn anchor_of(
    store: &dyn Store,
    doc_id: &str,
    revision: i64,
    default: Option<&str>,
) -> Result<Option<String>> {
    Ok(match revision_row(store, doc_id, revision)? {
        Some(r) => row_str(&r, "anchor_date").map(str::to_string),
        None => default.map(str::to_string),
    })
}

/// `INSERT OR IGNORE INTO document_revisions`.
pub(crate) fn insert_revision(
    store: &dyn Store,
    doc_id: &str,
    revision: i64,
    text: &str,
    anchor: &str,
    ingested_at: &str,
    supersedes: Option<i64>,
) -> Result<()> {
    let sql = store.dialect().insert_ignore(
        "document_revisions",
        &[
            "doc_id",
            "revision",
            "text",
            "text_sha256",
            "raw_sha256",
            "anchor_date",
            "ingested_at",
            "supersedes_revision",
        ],
    );
    store.execute(
        &sql,
        &[
            json!(doc_id),
            json!(revision),
            json!(text),
            json!(text_sha256(text)),
            json!(raw_sha256(text)),
            json!(anchor),
            json!(ingested_at),
            supersedes.map_or(Value::Null, |n| json!(n)),
        ],
    )?;
    Ok(())
}

/// What [`backfill`] did.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct BackfillCounts {
    pub documents: usize,
    pub revisions: usize,
    pub healed: usize,
}

fn read_doc_file(p: &Path) -> Option<String> {
    std::fs::read(p).ok().map(|b| tks_textnorm::decode_bytes(&b))
}

/// Make `documents` / `document_revisions` agree with manifest + files (idempotent, cheap when nothing changed): a manifest entry without a
/// `documents` row becomes revision 1 (text of `docs/<file>`; `external_key` = the manifest `source`, else the id, a taken key falls back to the
/// id); an entry with `revision` >= 2 and a `revisions` list gets one row per listed revision (the archive, or `docs/<file>` for the current
/// one; the file is healed when it disagrees). A document that is already consistent is never touched.
pub fn backfill(store: &dyn Store, ws: &Workspace) -> Result<BackfillCounts> {
    backfill_in(store, &ws.corpus_dir)
}

/// [`backfill`] of a corpus directory (what `seed` calls: it knows the corpus, not the workspace).
///
/// D05: the manifest and the database are read again under the database write lock before anything is recorded. A put in another
/// process writes its manifest entry inside its unit, before it commits its rows: a backfill that read that entry outside the lock
/// would record the document a second time once the put commits (`UNIQUE constraint failed: documents.external_key`). So a call
/// outside a unit looks first, without the lock, whether any entry needs recording; only then it does the work in one unit.
pub fn backfill_in(store: &dyn Store, corpus: &Path) -> Result<BackfillCounts> {
    if store.is_read_only() || !store.has_table("documents")? {
        return Ok(BackfillCounts::default());
    }
    if store.in_write_unit() {
        return backfill_locked(store, corpus);
    }
    if !backfill_needed(store, corpus)? {
        return Ok(BackfillCounts::default());
    }
    in_transaction(store, || backfill_locked(store, corpus))
}

/// Whether some manifest entry names a file and a revision the database does not hold yet (what [`backfill_locked`] looks at).
fn backfill_needed(store: &dyn Store, corpus: &Path) -> Result<bool> {
    let man = read_manifest_in(corpus);
    if man.is_empty() {
        return Ok(false);
    }
    let cur: std::collections::BTreeMap<String, i64> = store
        .query(
            "SELECT doc_id, current_revision FROM documents ORDER BY doc_id",
            &[],
        )?
        .iter()
        .filter_map(|r| Some((row_str(r, "doc_id")?.to_string(), row_i64(r, "current_revision")?)))
        .collect_btree();
    let max: std::collections::BTreeMap<String, i64> = store
        .query(
            "SELECT doc_id, MAX(revision) AS m FROM document_revisions GROUP BY doc_id ORDER BY doc_id",
            &[],
        )?
        .iter()
        .filter_map(|r| Some((row_str(r, "doc_id")?.to_string(), row_i64(r, "m")?)))
        .collect_btree();
    Ok(man.iter().any(|(d, meta)| {
        meta.get("file").and_then(Value::as_str).is_some() && {
            let want = meta_revision(meta);
            !(cur.get(d).is_some_and(|c| *c >= want) && max.get(d).copied().unwrap_or(0) >= want)
        }
    }))
}

/// [`backfill_in`] under the write lock.
#[allow(clippy::too_many_lines)] // one pass over the manifest, as `backfill` of the reference
fn backfill_locked(store: &dyn Store, corpus: &Path) -> Result<BackfillCounts> {
    let mut out = BackfillCounts::default();
    let man = read_manifest_in(corpus);
    if man.is_empty() {
        return Ok(out);
    }
    let have: std::collections::BTreeMap<String, i64> = store
        .query(
            "SELECT doc_id, current_revision FROM documents ORDER BY doc_id",
            &[],
        )?
        .iter()
        .filter_map(|r| Some((row_str(r, "doc_id")?.to_string(), row_i64(r, "current_revision")?)))
        .collect_btree();
    let have_rev: std::collections::BTreeMap<String, i64> = store
        .query(
            "SELECT doc_id, MAX(revision) AS m FROM document_revisions GROUP BY doc_id ORDER BY doc_id",
            &[],
        )?
        .iter()
        .filter_map(|r| Some((row_str(r, "doc_id")?.to_string(), row_i64(r, "m")?)))
        .collect_btree();
    let mut keys_taken: BTreeSet<String> = store
        .query("SELECT external_key FROM documents ORDER BY external_key", &[])?
        .iter()
        .filter_map(|r| row_str(r, "external_key").map(str::to_string))
        .collect();
    let mut ids: Vec<&String> = man.keys().collect();
    ids.sort_dyn();
    for doc_id in ids {
        let meta = &man[doc_id];
        let Some(file) = meta.get("file").and_then(Value::as_str) else {
            continue;
        };
        let want_rev = meta_revision(meta);
        let row = have.get(doc_id);
        if row.is_some_and(|c| *c >= want_rev) && have_rev.get(doc_id).copied().unwrap_or(0) >= want_rev {
            continue;
        }
        let fpath = corpus.join("docs").join(file);
        let listed: std::collections::BTreeMap<i64, &Value> = meta
            .get("revisions")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter(|r| r.is_object())
                    .filter_map(|r| Some((r.get("revision")?.as_i64()?, r)))
                    .collect_btree()
            })
            .unwrap_or_default();
        let mut texts: std::collections::BTreeMap<i64, Option<String>> = std::collections::BTreeMap::new();
        for rev in 1..=want_rev {
            if row.is_some() && revision_row(store, doc_id, rev)?.is_some() {
                continue;
            }
            let ap = archive_path_in(corpus, doc_id, rev);
            if rev == want_rev && rev == 1 {
                texts.insert(
                    rev,
                    if fpath.is_file() {
                        read_doc_file(&fpath)
                    } else {
                        None
                    },
                );
            } else if ap.is_file() {
                texts.insert(rev, read_doc_file(&ap));
            } else if rev == want_rev && fpath.is_file() {
                texts.insert(rev, read_doc_file(&fpath));
            }
        }
        let current_missing = texts.get(&want_rev).is_none_or(Option::is_none);
        if current_missing && !(row.is_some() && revision_row(store, doc_id, want_rev)?.is_some()) {
            continue; // no text for the current revision: nothing to record yet
        }
        in_transaction(store, || {
            let now = store.now_iso();
            if row.is_none() {
                let mut ek = meta
                    .get("source")
                    .and_then(Value::as_str)
                    .filter(|x| !x.is_empty())
                    .map_or_else(|| doc_id.clone(), str::to_string);
                if keys_taken.contains(&ek) {
                    ek.clone_from(doc_id);
                }
                keys_taken.insert(ek.clone());
                store.execute(
                    "INSERT INTO documents (doc_id, external_key, current_revision, file, created_at, updated_at) VALUES (?,?,?,?,?,?)",
                    &[json!(doc_id), json!(ek), json!(1), json!(file), json!(now), json!(now)],
                )?;
                out.documents += 1;
            }
            for (rev, text) in &texts {
                let Some(text) = text else { continue };
                let entry = listed.get(rev);
                let anchor = entry
                    .and_then(|e| e.get("date"))
                    .and_then(Value::as_str)
                    .filter(|d| !d.is_empty())
                    .map(str::to_string)
                    .or_else(|| {
                        if *rev == want_rev {
                            meta.get("date")
                                .and_then(Value::as_str)
                                .filter(|d| !d.is_empty())
                                .map(str::to_string)
                        } else {
                            None
                        }
                    })
                    .unwrap_or_else(|| "1970-01-01".to_string());
                insert_revision(
                    store,
                    doc_id,
                    *rev,
                    text,
                    &anchor,
                    &now,
                    if *rev > 1 { Some(rev - 1) } else { None },
                )?;
                out.revisions += 1;
            }
            if want_rev >= 2 && fpath.parent().is_some_and(Path::is_dir) {
                // heal docs/<file> = the current revision text
                if let Some(cur) = revision_text(store, doc_id, want_rev)? {
                    let differs = match read_doc_file(&fpath).filter(|_| fpath.is_file()) {
                        None => true,
                        Some(t) => text_sha256(&t) != text_sha256(&cur),
                    };
                    if differs {
                        write_atomic(&fpath, cur.as_bytes())?;
                        out.healed += 1;
                    }
                }
            }
            store.execute(
                "UPDATE documents SET current_revision=?, file=?, updated_at=? WHERE doc_id=? AND current_revision<?",
                &[json!(want_rev), json!(file), json!(now), json!(doc_id), json!(want_rev)],
            )?;
            Ok(())
        })?;
    }
    Ok(out)
}

/// `{new, changed, unchanged, total}` of a revision >= 2 against its predecessor (the stored chunk map); `None` for revision 1 / no map.
pub fn chunk_counts(store: &dyn Store, doc_id: &str, revision: i64) -> Result<Option<Value>> {
    let rows = store.query(
        "SELECT change, COUNT(*) AS n FROM revision_chunks WHERE doc_id=? AND revision=? GROUP BY change ORDER BY change",
        &[json!(doc_id), json!(revision)],
    )?;
    if rows.is_empty() {
        return Ok(None);
    }
    let c = |k: &str| {
        rows.iter()
            .find(|r| row_str(r, "change") == Some(k))
            .and_then(|r| row_i64(r, "n"))
            .unwrap_or(0)
    };
    let (n, ch, u) = (c("new"), c("changed"), c("unchanged"));
    Ok(Some(
        json!({"new": n, "changed": ch, "unchanged": u, "total": n + ch + u}),
    ))
}

/// The deterministic chunks of a revision text in the spec `Chunk` shape (POC subset: labels `c001`.., `chk_` ids over (doc, revision, label, span)).
#[must_use]
pub fn chunk_list(doc_id: &str, revision: i64, text: &str, cfg: &ChunkConfig) -> Vec<Value> {
    let plan = tks_chunker::chunk_document(text, cfg, &[]);
    plan.chunks
        .iter()
        .enumerate()
        .map(|(i, c)| {
            let rows: Vec<Value> = c.rows.iter().map(|r| json!({"n": r.n, "start": r.start, "end": r.end})).collect();
            let id = stable_hex(
                "chk",
                &[Part::Str(doc_id), Part::Int(i128::from(revision)), Part::Str(&c.id), Part::Int(c.start as i128), Part::Int(c.end as i128)],
                24,
            )
            .unwrap_or_default();
            json!({
                "chunk_id": format!("chk_{}", &id[..16.min(id.len())]),
                "doc_id": doc_id,
                "label": c.id,
                "revision": revision,
                "index": i,
                "kind": c.kind,
                "start": c.start,
                "end": c.end,
                "own_start": c.own_start,
                "context_header": if c.context_header.is_empty() { Value::Null } else { json!(c.context_header) },
                "continued": c.continued,
                "rows": if rows.is_empty() { Value::Null } else { Value::Array(rows) },
                "layout_hints": []
            })
        })
        .collect()
}
