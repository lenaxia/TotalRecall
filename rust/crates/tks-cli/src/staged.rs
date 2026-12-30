//! `tks --workspace DIR staged recheck (--id FACT_ID ... | --all) (--dry-run | --undo-file FILE)` and `staged recheck undo FILE`
//! (DECISIONS PF-4): re-run the promotion step of open staged rows, one or more by id, so a row whose reason was computed before a
//! split, an alias removal or a retype moved an endpoint's type is gated again with the types the registry has now. It runs
//! exactly the step `extract promote` runs store-wide ([`tks_triage::promote::promote_only`]: the same type check, promotion gate
//! and reasons), only on the named rows. It lists every row whose status, reason or promoted fact changes; `--dry-run` writes
//! nothing; otherwise the undo file is written first, then the rows in one transaction. `undo FILE` puts each staged row's
//! status / promoted fact / reason back and removes a fact the recheck inserted (a fact that existed before keeps its row), for
//! the rows that still hold what the recheck wrote (D3F-9). The undo file, the mode flags, the lock and the exit codes follow
//! [`crate::undo_file`] (D3F-7..D3F-9).

use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::process::ExitCode;
use tks_core::CollectBTree;
use tks_store::{Row, Store, row_str};
use tks_workspace::Workspace;

use crate::undo_file::{self, Fail};

const USAGE: &str = "usage: tks --workspace DIR staged recheck (--id FACT_ID ... | --all) (--dry-run | --undo-file FILE)\n       \
tks --workspace DIR staged recheck undo FILE\n";

/// The columns a recheck can change.
const COLS: [&str; 3] = ["status", "promoted_fact_id", "reject_reason"];

fn opt<'a>(args: &'a [String], name: &str) -> Option<&'a str> {
    args.iter()
        .position(|a| a == name)
        .and_then(|i| args.get(i + 1))
        .map(String::as_str)
}

fn ids_of(args: &[String]) -> Vec<String> {
    args.windows(2)
        .filter(|w| w[0] == "--id")
        .map(|w| w[1].clone())
        .collect()
}

fn state_of(r: &Row) -> Value {
    COLS.iter()
        .map(|c| ((*c).to_string(), r.get(*c).cloned().unwrap_or(Value::Null)))
        .collect()
}

fn staged_rows(store: &dyn Store) -> Result<BTreeMap<String, Row>, String> {
    Ok(store
        .query("SELECT * FROM staged_facts ORDER BY fact_id", &[])
        .map_err(|e| e.message)?
        .into_iter()
        .map(|r| (row_str(&r, "fact_id").unwrap_or_default().to_string(), r))
        .collect_btree())
}

/// Every staged row the recheck changed, with what it was and what it is now.
fn recheck(ws: &Workspace, store: &dyn Store, only: Option<&BTreeSet<String>>) -> Result<Vec<Value>, String> {
    let before = staged_rows(store)?;
    // a promotion inserts its fact, or (a fact already there) only fills a missing doc_id: keep each fact's doc_id for the undo
    let facts_before: BTreeMap<String, Value> = store
        .query("SELECT fact_id, doc_id FROM facts", &[])
        .map_err(|e| e.message)?
        .into_iter()
        .filter_map(|r| {
            let id = row_str(&r, "fact_id")?.to_string();
            Some((id, r.get("doc_id").cloned().unwrap_or(Value::Null)))
        })
        .collect_btree();
    tks_triage::promote::promote_only(store, Some(&ws.corpus_dir), only).map_err(|e| e.to_string())?;
    let after = staged_rows(store)?;
    let mut out = Vec::new();
    for (id, b) in &before {
        let Some(a) = after.get(id) else { continue };
        let (sb, sa) = (state_of(b), state_of(a));
        if sb == sa {
            continue;
        }
        let mut rec = json!({"fact_id": id, "subject_surface": b.get("subject_surface"), "predicate": b.get("predicate"),
                             "object_surface": b.get("object_surface"), "object_entity_id": b.get("object_entity_id"),
                             "source_doc": b.get("source_doc"), "before": sb, "after": sa});
        if let Some(pf) =
            row_str(a, "promoted_fact_id").filter(|p| Some(*p) != row_str(b, "promoted_fact_id"))
        {
            rec["fact"] = match facts_before.get(pf) {
                None => json!({"fact_id": pf, "inserted": true}),
                Some(d) => json!({"fact_id": pf, "inserted": false, "doc_id_before": d}),
            };
        }
        out.push(rec);
    }
    Ok(out)
}

/// D3F-9 (Q3-5): a guarded undo. A row is put back only while it still holds what the recheck wrote (its `after`), and the fact a
/// recheck inserted is removed only with it; a row changed since (a later recheck, a promotion, a split's rebind) is skipped and
/// named. `(restored, skipped ids)`.
fn undo(store: &dyn Store, doc: &Value) -> Result<(usize, Vec<String>), String> {
    let recs = doc["rows"].as_array().cloned().unwrap_or_default();
    tks_store::in_transaction(store, || {
        let mut n = 0;
        let mut skipped = Vec::new();
        for r in &recs {
            let id = r["fact_id"].as_str().unwrap_or("");
            let now = store.query("SELECT * FROM staged_facts WHERE fact_id=?", &[json!(id)])?;
            if now.first().map(state_of).as_ref() != Some(&r["after"]) {
                skipped.push(id.to_string());
                continue;
            }
            let b = &r["before"];
            n += store.execute(
                "UPDATE staged_facts SET status=?, promoted_fact_id=?, reject_reason=? WHERE fact_id=?",
                &[
                    b["status"].clone(),
                    b["promoted_fact_id"].clone(),
                    b["reject_reason"].clone(),
                    json!(id),
                ],
            )?;
            if r["fact"]["inserted"] == json!(true) {
                store.execute(
                    "DELETE FROM facts WHERE fact_id=?",
                    &[r["fact"]["fact_id"].clone()],
                )?;
            } else if r["fact"].get("doc_id_before").is_some() && store.has_column("facts", "doc_id")? {
                store.execute(
                    "UPDATE facts SET doc_id=? WHERE fact_id=?",
                    &[r["fact"]["doc_id_before"].clone(), r["fact"]["fact_id"].clone()],
                )?;
            }
        }
        Ok((n, skipped))
    })
    .map_err(|e| e.message)
}

/// The `kind` of a staged recheck undo file (D3F-9).
pub const KIND: &str = "tks-staged-recheck-undo";

fn go(root: &Path, args: &[String]) -> Result<(), Fail> {
    let e = |x: tks_core::Error| Fail::Refused(x.message);
    if args.first().map(String::as_str) != Some("recheck") {
        return Err(Fail::Usage(USAGE.trim_end().to_string()));
    }
    let args = &args[1..];
    let ws = Workspace::open(root, false, None).map_err(e)?;
    if args.first().map(String::as_str) == Some("undo") {
        let [_, f] = args else {
            return Err(Fail::Usage(USAGE.trim_end().to_string()));
        };
        let doc = undo_file::read_undo(f, KIND, root)?;
        let _lock = ws.lock(60.0, 0.5).map_err(e)?;
        let store = ws.open_store_raw(false).map_err(e)?;
        let (n, skipped) = undo(&store, &doc)?;
        print!(
            "staged recheck undo: {n} of {} row(s) restored",
            doc["rows"].as_array().map_or(0, Vec::len)
        );
        if skipped.is_empty() {
            println!();
        } else {
            println!(
                "; {} skipped (changed since the recheck): {}",
                skipped.len(),
                skipped.join(", ")
            );
        }
        return Ok(());
    }
    undo_file::check_flags(args, &["--all", "--dry-run"], &["--id", "--undo-file"], USAGE)?;
    let dry = args.iter().any(|a| a == "--dry-run");
    let undo_path = undo_file::mode(dry, opt(args, "--undo-file"), USAGE)?;
    let all = args.iter().any(|a| a == "--all");
    let ids = ids_of(args);
    if all != ids.is_empty() {
        return Err(Fail::Usage(USAGE.trim_end().to_string()));
    }
    if let Some(u) = undo_path {
        undo_file::refuse_existing(u)?;
    }
    let _lock = if dry {
        None
    } else {
        Some(ws.lock(60.0, 0.5).map_err(e)?)
    };
    let store = ws.open_store_raw(false).map_err(e)?;
    let known = staged_rows(&store)?;
    let mut skipped = Vec::new();
    for id in &ids {
        match known.get(id) {
            None => return Err(Fail::Refused(format!("no staged row {id}"))),
            Some(r) if row_str(r, "status") != Some("open") => {
                skipped.push(json!({"fact_id": id, "status": r.get("status")}));
            }
            Some(_) => {}
        }
    }
    let only: Option<BTreeSet<String>> = (!all).then(|| ids.iter().cloned().collect());
    store.begin().map_err(e)?;
    let rows = match recheck(&ws, &store, only.as_ref()) {
        Ok(r) => r,
        Err(x) => {
            let _ = store.rollback();
            return Err(Fail::Refused(x));
        }
    };
    let out = json!({"dry_run": dry, "scope": if all { json!("all") } else { json!(ids) }, "changed": rows.len(),
                     "not_open": skipped, "rows": rows});
    if let Some(u) = undo_path {
        if let Err(x) = undo_file::write_new(u, &undo_file::with_header(KIND, root, &out)) {
            let _ = store.rollback();
            return Err(Fail::Refused(x));
        }
        store.commit().map_err(e)?;
    } else {
        store.rollback().map_err(e)?;
    }
    println!("{}", tks_core::pyjson::dumps_indent(&out, 1));
    if let Some(u) = undo_path {
        eprintln!(
            "undo: tks --workspace {} staged recheck undo {u}   (before a later split, alias removal or recheck of these rows)",
            root.display()
        );
    }
    Ok(())
}

pub fn run(root: &Path, args: &[String]) -> ExitCode {
    if args.iter().any(|a| a == "-h" || a == "--help") {
        print!("{USAGE}");
        return ExitCode::SUCCESS;
    }
    if args.is_empty() {
        return undo_file::exit("staged", Err(Fail::Usage(USAGE.trim_end().to_string())));
    }
    undo_file::exit("staged", go(root, args))
}
