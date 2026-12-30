//! `tks --workspace DIR redact-secrets [--dry-run]` (SEC-1): remove the meeting-bridge credentials `tks_pull::redact` knows from
//! everything a workspace already holds. Every text cell of every table of the database (and of the other SQLite files beside it,
//! the `*.db*` snapshots), every UTF-8 file under the workspace (documents, revision files, manifest, registry log, the `out/` passes,
//! answer and prompt files, the agent's queue) is rewritten with the credentials replaced by `[REDACTED]`; a revision's
//! `text_sha256` / `raw_sha256` follow its new text. Every file under a `cache/` directory (read caches, the search index, whose
//! tokens hold the values, the document state) is deleted: the next read builds it again. A binary file elsewhere that holds one is
//! reported, not changed. Then the database is checkpointed and vacuumed, so no freed page or `-wal` frame
//! keeps the old text. Prints counts only, never a matched value. Run it with no writer working (`tks daily` lock released).

use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use tks_core::SortDyn;
use tks_engine::revisions::hash::{raw_sha256, text_sha256};
use tks_pull::redact::{has_secrets, redact_secrets};
use tks_store::{OpenMode, SqliteStore, Store, row_str};

#[derive(Default)]
struct Tally {
    rows: usize,
    cells: usize,
    values: usize,
    files: usize,
    file_values: usize,
    deleted: Vec<String>,
    left: Vec<String>,
    tables: std::collections::BTreeMap<String, usize>,
    /// `{document file name: (text before, text after)}` of the documents whose text changed
    docs: std::collections::BTreeMap<String, (String, String)>,
    plans: usize,
    ledger: usize,
}

fn db_files(root: &Path) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = std::fs::read_dir(root)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            let n = p
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_default();
            p.is_file() && n.contains(".db") && !n.ends_with("-wal") && !n.ends_with("-shm") && n != "tks.db"
        })
        .collect();
    v.sort_dyn();
    v
}

fn redact_store(store: &dyn Store, dry: bool, t: &mut Tally) -> Result<(), tks_core::Error> {
    let tables: Vec<String> = store
        .query(
            "SELECT name FROM sqlite_master WHERE type='table' AND name NOT LIKE 'sqlite_%' ORDER BY name",
            &[],
        )?
        .iter()
        .filter_map(|r| row_str(r, "name").map(str::to_string))
        .collect();
    if !dry {
        store.begin()?;
    }
    for tb in tables {
        let Ok(rows) = store.query(&format!("SELECT rowid AS tks_rid_, * FROM \"{tb}\""), &[]) else {
            t.left.push(format!("table {tb} (no rowid)"));
            continue;
        };
        for r in rows {
            let mut set: Vec<(String, Value)> = Vec::new();
            for (col, v) in &r {
                if col == "tks_rid_" {
                    continue;
                }
                if let Value::String(s) = v {
                    let (new, n) = redact_secrets(s);
                    if n > 0 {
                        t.values += n;
                        t.cells += 1;
                        if tb == "document_revisions" && col == "text" {
                            set.push(("text_sha256".into(), json!(text_sha256(&new))));
                            set.push(("raw_sha256".into(), json!(raw_sha256(&new))));
                        }
                        set.push((col.clone(), json!(new)));
                    }
                }
            }
            if set.is_empty() {
                continue;
            }
            t.rows += 1;
            *t.tables.entry(tb.clone()).or_default() += 1;
            if dry {
                continue;
            }
            let cols: Vec<String> = set.iter().map(|(c, _)| format!("\"{c}\"=?")).collect();
            let mut params: Vec<Value> = set.into_iter().map(|(_, v)| v).collect();
            params.push(r.get("tks_rid_").cloned().unwrap_or(Value::Null));
            store.execute(
                &format!("UPDATE \"{tb}\" SET {} WHERE rowid=?", cols.join(", ")),
                &params,
            )?;
        }
    }
    if !dry {
        store.commit()?;
        store.execute_batch("PRAGMA wal_checkpoint(TRUNCATE); VACUUM; PRAGMA wal_checkpoint(TRUNCATE);")?;
    }
    Ok(())
}

fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let p = e.path();
        let Ok(ft) = e.file_type() else { continue };
        if ft.is_symlink() {
            continue;
        }
        if ft.is_dir() {
            walk(&p, out);
        } else if ft.is_file() {
            out.push(p);
        }
    }
}

fn redact_files(root: &Path, dry: bool, t: &mut Tally) {
    let mut files = Vec::new();
    walk(root, &mut files);
    files.sort_dyn();
    for p in files {
        let name = p
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default();
        if p.parent() == Some(root) && name.contains(".db") {
            continue; // the databases: redact_store
        }
        let rel = p.strip_prefix(root).unwrap_or(&p).display().to_string();
        if p.components().any(|c| c.as_os_str() == "cache") {
            // derived read data (search index tokens, read caches, document state): all of it goes, the next read builds it again
            if !dry {
                let _ = std::fs::remove_file(&p);
            }
            t.deleted.push(rel);
            continue;
        }
        let Ok(bytes) = std::fs::read(&p) else { continue };
        match String::from_utf8(bytes) {
            Ok(text) if !text.contains('\0') => {
                let (new, n) = redact_secrets(&text);
                if n == 0 {
                    continue;
                }
                if p.parent() == Some(&root.join("docs")) {
                    t.docs.insert(name.clone(), (text.clone(), new.clone()));
                }
                t.files += 1;
                t.file_values += n;
                if !dry {
                    let mode = std::fs::metadata(&p).map(|m| {
                        use std::os::unix::fs::PermissionsExt;
                        m.permissions().mode() & 0o777
                    });
                    let private = mode.is_ok_and(|m| m.trailing_zeros() >= 6); // no group or other bit
                    if tks_core::fsio::write_atomic(
                        &p,
                        new.as_bytes(),
                        tks_core::fsio::Atomic { private, sync: true },
                    )
                    .is_err()
                    {
                        t.left.push(rel);
                    }
                }
            }
            other => {
                let lossy = match other {
                    Ok(s) => s,
                    Err(e) => String::from_utf8_lossy(e.as_bytes()).to_string(),
                };
                if !has_secrets(&lossy) {
                    continue;
                }
                t.left.push(rel);
            }
        }
    }
}

fn sha_prefix(text: &str, n: usize) -> String {
    tks_store::sha256_hex(text.as_bytes())[..n].to_string()
}

fn remap_offsets(v: &mut Value, map: &[usize]) -> Option<()> {
    match v {
        Value::Object(m) => {
            for (k, x) in m.iter_mut() {
                if matches!(k.as_str(), "start" | "own_start" | "end")
                    && let Some(i) = x.as_u64()
                {
                    *x = json!(*map.get(usize::try_from(i).ok()?)?);
                    continue;
                }
                remap_offsets(x, map)?;
            }
        }
        Value::Array(a) => {
            for x in a {
                remap_offsets(x, map)?;
            }
        }
        _ => {}
    }
    Some(())
}

/// The chunk plan of a document whose text changed (`<corpus_out>/passes/<doc>/chunks.json`): its offsets, chunk sizes, length and
/// `text_sha` follow the redacted text ([`tks_pull::redact::offset_map`]); without it the passes session refuses the document ("the
/// document changed since it was chunked"). Returns `{doc id: (old digest, new digest)}` for the `auto_ledger` digests.
fn remap_plans(
    root: &Path,
    dry: bool,
    t: &mut Tally,
) -> std::collections::BTreeMap<String, (String, String)> {
    let mut digests = std::collections::BTreeMap::new();
    let manifest: Value = std::fs::read_to_string(root.join("manifest.json"))
        .ok()
        .and_then(|x| tks_core::json::parse_str(&x).ok())
        .unwrap_or(Value::Null);
    let Some(m) = manifest.as_object() else {
        return digests;
    };
    let mut plans = Vec::new();
    walk(&root.join("out"), &mut plans);
    for (doc, e) in m {
        let Some(file) = e.get("file").and_then(Value::as_str) else {
            continue;
        };
        let Some((old, new)) = t.docs.get(file) else {
            continue;
        };
        digests.insert(doc.clone(), (sha_prefix(old, 20), sha_prefix(new, 20)));
        for p in plans
            .iter()
            .filter(|p| p.ends_with(format!("passes/{doc}/chunks.json")))
        {
            let Some(mut plan) = std::fs::read_to_string(p)
                .ok()
                .and_then(|x| tks_core::json::parse_str(&x).ok())
            else {
                continue;
            };
            if plan.get("text_sha").and_then(Value::as_str) != Some(sha_prefix(old, 16).as_str()) {
                continue; // a plan of another text version: the session already refuses it
            }
            let rel = p.strip_prefix(root).unwrap_or(p).display().to_string();
            let Some(map) = tks_pull::redact::offset_map(old, new) else {
                t.left.push(format!("{rel} (offsets)"));
                continue;
            };
            if remap_offsets(&mut plan, &map).is_none() {
                t.left.push(format!("{rel} (offsets)"));
                continue;
            }
            if let Some(cs) = plan.get_mut("chunks").and_then(Value::as_array_mut) {
                for c in cs {
                    let (a, b) = (c["start"].as_u64().unwrap_or(0), c["end"].as_u64().unwrap_or(0));
                    c["chars"] = json!(b.saturating_sub(a));
                }
            }
            plan["stats"]["chars"] = json!(new.chars().count());
            plan["text_sha"] = json!(sha_prefix(new, 16));
            t.plans += 1;
            if !dry {
                let body = serde_json::to_string_pretty(&plan).unwrap_or_default();
                let _ = tks_core::fsio::write_atomic(
                    p,
                    body.as_bytes(),
                    tks_core::fsio::Atomic {
                        private: true,
                        sync: true,
                    },
                );
            }
        }
    }
    digests
}

pub fn run(root: &Path, args: &[String]) -> ExitCode {
    let dry = args.iter().any(|a| a == "--dry-run");
    if let Some(a) = args.iter().find(|a| *a != "--dry-run") {
        eprintln!("usage: tks --workspace DIR redact-secrets [--dry-run] (unknown argument {a})");
        return ExitCode::from(2);
    }
    let mut t = Tally::default();
    // the files first: the documents' texts before and after decide the chunk plans and the ledger digests
    redact_files(root, dry, &mut t);
    let digests = remap_plans(root, dry, &mut t);
    let db = root.join("tks.db");
    let res = (|| -> Result<(), tks_core::Error> {
        if db.is_file() {
            let s = SqliteStore::open(&db, OpenMode::ReadWrite, "redact-secrets")?;
            redact_store(&s, dry, &mut t)?;
            if s.has_table("auto_ledger")? {
                for (doc, (old, new)) in &digests {
                    let rows = s.query(
                        "SELECT COUNT(*) AS n FROM auto_ledger WHERE doc=? AND digest=?",
                        &[json!(doc), json!(old)],
                    )?;
                    t.ledger += rows
                        .first()
                        .and_then(|r| r.get("n"))
                        .and_then(Value::as_u64)
                        .map_or(0, |n| usize::try_from(n).unwrap_or(0));
                    if !dry {
                        s.execute(
                            "UPDATE auto_ledger SET digest=? WHERE doc=? AND digest=?",
                            &[json!(new), json!(doc), json!(old)],
                        )?;
                    }
                }
                if !dry {
                    s.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);")?;
                }
            }
        }
        for other in db_files(root) {
            if std::fs::metadata(&other).is_ok_and(|m| m.len() == 0) {
                continue;
            }
            let s = SqliteStore::open_raw(&other)?;
            redact_store(&s, dry, &mut t)?;
        }
        Ok(())
    })();
    if let Err(e) = res {
        eprintln!("error: {e}");
        return ExitCode::from(2);
    }
    let out = json!({
        "dry_run": dry,
        "database": {"rows": t.rows, "cells": t.cells, "values": t.values, "tables": t.tables},
        "files": {"rewritten": t.files, "values": t.file_values, "documents": t.docs.len()},
        "chunk_plans_moved": t.plans,
        "auto_ledger_digests": t.ledger,
        "cache_files_deleted": t.deleted.len(),
        "left_unredacted": t.left,
    });
    println!("{}", serde_json::to_string_pretty(&out).unwrap_or_default());
    if t.left.is_empty() {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_purge_moves_the_chunk_plan_to_the_redacted_text() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let text = "Subject: x\n\nJoin by Telephone\nPasscode: 66634180\n\nThe review is on Friday.\n";
        std::fs::create_dir_all(root.join("docs")).unwrap();
        std::fs::write(root.join("docs/em-1.md"), text).unwrap();
        std::fs::write(root.join("manifest.json"), r#"{"em-1": {"file": "em-1.md"}}"#).unwrap();
        let second = text.find("The review").unwrap();
        let plan = json!({"doc_id": "em-1", "text_sha": sha_prefix(text, 16), "stats": {"chars": text.len()},
            "chunks": [{"id": "c001", "start": 0, "own_start": 0, "end": second - 1, "chars": second - 1},
                       {"id": "c002", "start": second, "own_start": second, "end": text.len(), "chars": text.len() - second}]});
        let pdir = root.join("out/corpus/passes/em-1");
        std::fs::create_dir_all(&pdir).unwrap();
        std::fs::write(pdir.join("chunks.json"), plan.to_string()).unwrap();
        let mut t = Tally::default();
        redact_files(root, false, &mut t);
        let digests = remap_plans(root, false, &mut t);
        assert_eq!(t.plans, 1);
        assert!(digests.contains_key("em-1"));
        let new = std::fs::read_to_string(root.join("docs/em-1.md")).unwrap();
        assert!(!new.contains("66634180"));
        let got: Value =
            tks_core::json::parse_str(&std::fs::read_to_string(pdir.join("chunks.json")).unwrap()).unwrap();
        assert_eq!(got["text_sha"], json!(sha_prefix(&new, 16)));
        let s2 = usize::try_from(got["chunks"][1]["start"].as_u64().unwrap()).unwrap();
        assert!(new[s2..].starts_with("The review"));
        assert_eq!(got["chunks"][1]["end"], json!(new.len()));
        assert_eq!(got["stats"]["chars"], json!(new.chars().count()));
    }
}
