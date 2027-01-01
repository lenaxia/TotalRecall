//! redo-prune RP-2: a supported same-revision redo, `tks agent [--config C | --workspace W] redo --docs DOC ... [--stage pass2]`.
//!
//! It replaces the hand-made scripts of ask-extract (`redo.sh`, the state clearing of `finish.sh`, the stamp removal of `setrun.sh`):
//! 1. every answered step of `--stage` (default `pass2`; `pass3` likewise per chunk, `pass1` once) of the document's CURRENT revision is
//!    reopened, last chunk first, exactly as `tks passes redo DOC --step STAGE:CHUNK` (the old answer is kept under `redo/`);
//! 2. the `input_digest` stamp of every `reconciled.json` of the document is removed, so its next reconcile runs whatever the pass
//!    files hold (a transplanted or byte-identical pass file included), and the work items of the steps it left open go back to
//!    `pending` (D56, `Tasks::requeue_reopened`: they stayed `submitted`, so the daily's `pending` showed the document `left 0`
//!    and never offered it to its extractors; an item a drain without a transport had released to `needs_attention` too, so a second
//!    `redo` of the same documents puts such items back);
//! 3. the document's entry in the drain state (`<state dir>/state.json`) is replaced by a redo mark, so `tks agent run` reconciles it
//!    again once its steps are answered (it skipped a document it had marked reconciled), under a new idempotency key (the same
//!    documents' key would replay the last reconcile's answer and reconcile nothing);
//! 4. the document is listed in `out/<ws>/redo_pending.json`: the next reconcile of it in a run that runs the post-passes (the daily, or
//!    `tks agent run`) prunes its superseded rows ([`crate::postpass::prune_pending`], RP-1) before the commitment fix rules, with an
//!    undo file in the run directory, and takes it off the list. `--vanished` prunes its vanished rows too (the rows whose sentence the
//!    new answers no longer quote); without it they stay and the run reports them.
//!
//!
//! debt7-fix RP-2a: a document with a step that fails to reopen gets none of 2-4 (`not_pending` in the answer; the command exits
//! non-zero); its steps that did reopen stay reopened.
//!
//! The extraction itself is the daily's model step: a daily run starts with the pending documents among its documents
//! ([`pending_docs`]), so its extractors answer the reopened steps and its finish reconciles and prunes them; or `tks agent next` /
//! `answer` and `tks agent run --docs ...` by hand.

use std::path::{Path, PathBuf};
use tks_core::SortDyn;

use serde_json::{Map, Value, json};
use tks_workspace::Workspace;

use crate::pipeline::{read_json, write_json_atomic};

/// The file of the documents a redo reopened and a reconcile has not pruned yet (in the corpus output directory).
pub const PENDING: &str = "redo_pending.json";

/// `out/<ws>/redo_pending.json`.
#[must_use]
pub fn pending_path(ws: &Workspace) -> PathBuf {
    ws.corpus_out().join(PENDING)
}

/// The pending documents (`{"version": 1, "docs": {doc: {...}}}`).
#[must_use]
pub fn load_pending(ws: &Workspace) -> Value {
    let v = read_json(&pending_path(ws), json!({"version": 1, "docs": {}}));
    if v.get("docs").is_some_and(Value::is_object) {
        v
    } else {
        json!({"version": 1, "docs": {}})
    }
}

/// The documents a redo listed and no reconcile has pruned yet: a daily run starts with them among its documents, so its model step
/// answers their reopened steps and its finish reconciles and prunes them. Empty when the workspace cannot be opened or nothing is
/// pending.
#[must_use]
pub fn pending_docs(ws_root: &Path) -> Vec<String> {
    Workspace::open(ws_root, true, None)
        .map(|ws| {
            load_pending(&ws)["docs"]
                .as_object()
                .map(|m| m.keys().cloned().collect())
                .unwrap_or_default()
        })
        .unwrap_or_default()
}

/// `passes/<doc>` and its `r<N>` directories; the current revision's is the last.
fn doc_dirs(ws: &Workspace, doc: &str) -> Vec<PathBuf> {
    let base = ws.passes_base().join("passes").join(doc);
    let mut revs: Vec<(u64, PathBuf)> = std::fs::read_dir(&base)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let n = e.file_name().to_string_lossy().to_string();
            let r = n.strip_prefix('r')?.parse::<u64>().ok()?;
            e.path().is_dir().then(|| (r, e.path()))
        })
        .collect();
    revs.sort_dyn();
    let mut out = vec![base];
    out.extend(revs.into_iter().map(|(_, p)| p));
    out
}

/// The chunk ids of the current revision (from its `chunks.json`), in document order.
fn chunk_ids(dir: &Path) -> Vec<String> {
    let v = read_json(&dir.join("chunks.json"), json!({}));
    v["chunks"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|c| {
            c.get("id")
                .and_then(Value::as_str)
                .or_else(|| c.as_str())
                .map(str::to_string)
        })
        .collect()
}

/// Remove the `input_digest` stamp of every `reconciled.json` in `dirs`; returns how many it removed.
fn drop_stamps(dirs: &[PathBuf]) -> Result<usize, String> {
    let mut n = 0;
    for d in dirs {
        let p = d.join("reconciled.json");
        let Value::Object(mut m) = read_json(&p, Value::Null) else {
            continue;
        };
        if m.shift_remove("input_digest").is_some() {
            tks_tasks::json::write_json(&p, &Value::Object(m), &[])
                .map_err(|e| format!("{}: {e}", p.display()))?;
            n += 1;
        }
    }
    Ok(n)
}

/// Redo `docs` (see the module text). Returns `{docs: {doc: {reopened, skipped, failed, stamps, requeued}}, reopened, skipped, failed,
/// stamps, requeued, state_cleared, pending, not_pending}` (`not_pending`: the documents a failed step left as they were, RP-2a;
/// `requeued`: the work item ids put back per document, their count in total, D56). Schema: `spec/schemas/cli/agent_redo.schema.json`.
///
/// # Errors
/// The workspace cannot be opened or locked, a document is unknown or has no multi-pass state, or a file cannot be written.
pub fn redo(
    ws_root: &Path,
    state_dir: &Path,
    docs: &[String],
    stage: &str,
    vanished: bool,
) -> Result<Value, String> {
    if !matches!(stage, "pass1" | "pass2" | "pass3") {
        return Err(format!("--stage must be pass1, pass2 or pass3, not {stage:?}"));
    }
    let ws = Workspace::open(ws_root, false, None).map_err(|e| format!("{}: {}", e.code, e.message))?;
    let manifest = read_json(&ws.manifest_path(), json!({}));
    for d in docs {
        if manifest.get(d).is_none() {
            return Err(format!("unknown document {d}"));
        }
        if !ws
            .passes_base()
            .join("passes")
            .join(d)
            .join("chunks.json")
            .exists()
        {
            return Err(format!("{d} has no multi-pass state (passes/{d}/chunks.json)"));
        }
    }
    let _guard = ws
        .lock(60.0, 0.05)
        .map_err(|e| format!("{}: {}", e.code, e.message))?;
    let mut per = Map::new();
    let (mut reopened, mut skipped, mut failed, mut stamps, mut requeued) =
        (0usize, 0usize, 0usize, 0usize, 0usize);
    let mut not_pending: Vec<String> = Vec::new();
    for d in docs {
        let dirs = doc_dirs(&ws, d);
        let cur = dirs.last().cloned().unwrap_or_default();
        let steps: Vec<String> = if stage == "pass1" {
            vec!["pass1".into()]
        } else {
            chunk_ids(&cur)
                .into_iter()
                .rev()
                .map(|c| format!("{stage}:{c}"))
                .collect()
        };
        let (mut r, mut s, mut f) = (0usize, 0usize, Vec::new());
        for st in &steps {
            let args: Vec<String> = ["redo", d.as_str(), "--step", st.as_str()]
                .iter()
                .map(|x| (*x).to_string())
                .collect();
            let (mut so, mut se) = (Vec::new(), Vec::new());
            let code = tks_passes_cli::run_on(&ws, &args, &mut so, &mut se);
            let text = String::from_utf8_lossy(&so).to_string();
            if code == 0 && text.starts_with("reopened") {
                r += 1;
            } else if text.contains("has no stored answer") {
                s += 1;
            } else {
                let why = String::from_utf8_lossy(&se)
                    .lines()
                    .chain(text.lines())
                    .last()
                    .unwrap_or("")
                    .chars()
                    .take(160)
                    .collect::<String>();
                f.push(json!({"step": st, "exit": code, "why": why}));
            }
        }
        // debt7-fix RP-2a: a document with a step that failed to reopen is not redone: its stamps, drain entry and pending mark
        // stay as they were, so the next reconcile does not mix the old answers of its failed steps with the new ones and the prune
        // does not compare its rows with that mix
        let n = if f.is_empty() { drop_stamps(&dirs)? } else { 0 };
        // D56: the work items of the reopened steps go back into the pool, so `tasks.status` counts them pending and the daily's
        // `pending` offers the document to its extractors (their items stayed `submitted`, or `needs_attention` after a drain without a
        // transport released them, and the document showed `left 0`)
        let back = if f.is_empty() {
            let st = ws
                .open_store_raw(false)
                .map_err(|e| format!("{}: {}", e.code, e.message))?;
            tks_tasks::tasks::Tasks::new(&st, &ws, tks_tasks::PassConfig::default())
                .and_then(|t| t.requeue_reopened(d))
                .map_err(|e| format!("{d}: {}: {}", e.code, e.message))?
        } else {
            Vec::new()
        };
        if !f.is_empty() {
            not_pending.push(d.clone());
        }
        requeued += back.len();
        reopened += r;
        skipped += s;
        failed += f.len();
        stamps += n;
        per.insert(
            d.clone(),
            json!({"reopened": r, "skipped": s, "failed": f, "stamps": n, "requeued": back}),
        );
    }
    // the drain state: the documents are reconciled again once their steps are answered
    let sp = state_dir.join("state.json");
    let base = read_json(&sp, json!({"documents": {}}));
    let mut mine = base.clone();
    let mut cleared = 0usize;
    let at = crate::pipeline::iso_now();
    let redone: Vec<&String> = docs.iter().filter(|d| !not_pending.contains(d)).collect();
    if let Some(m) = mine.get_mut("documents").and_then(Value::as_object_mut) {
        for d in &redone {
            // the entry is replaced by a redo mark: no `reconciled_review_done`, so the next run reconciles the document, and the
            // mark goes into that reconcile's idempotency key, so it is not answered as a replay of the last reconcile
            cleared += usize::from(
                m.get(d.as_str())
                    .and_then(|e| e.get("reconciled_review_done"))
                    .is_some(),
            );
            m.insert((*d).clone(), json!({"redo": at}));
        }
    }
    if !redone.is_empty() {
        crate::statefile::save_merged(
            &sp,
            &base,
            &mine,
            |p| read_json(p, json!({"documents": {}})),
            write_json_atomic,
        )
        .map_err(|e| format!("{}: {e}", sp.display()))?;
    }
    let mut pend = load_pending(&ws);
    if let Some(m) = pend["docs"].as_object_mut() {
        for d in &redone {
            m.insert(
                (*d).clone(),
                json!({"at": at, "stage": stage, "vanished": vanished}),
            );
        }
    }
    if !redone.is_empty() || docs.is_empty() {
        write_json_atomic(&pending_path(&ws), &pend)
            .map_err(|e| format!("{}: {e}", pending_path(&ws).display()))?;
    }
    Ok(
        json!({"docs": per, "reopened": reopened, "skipped": skipped, "failed": failed, "stamps": stamps, "requeued": requeued,
              "state_cleared": cleared, "pending": pend["docs"].as_object().map_or(0, Map::len),
              "not_pending": not_pending}),
    )
}

/// The text line of [`redo`].
#[must_use]
pub fn line(v: &Value) -> String {
    format!(
        "redo: {} document(s): {} step(s) reopened, {} without a stored answer, {} failed; {} work item(s) back in the queue; {} \
         digest stamp(s) removed; {} drain mark(s) cleared; {} document(s) pending a prune{}\nnext: answer the reopened steps (the daily's model step: tks agent next / \
         answer), then the daily or `tks agent run --docs ...` reconciles them and prunes their superseded rows before the fix rules",
        v["docs"].as_object().map_or(0, Map::len),
        v["reopened"],
        v["skipped"],
        v["failed"],
        v["requeued"],
        v["stamps"],
        v["state_cleared"],
        v["pending"],
        v["not_pending"]
            .as_array()
            .filter(|a| !a.is_empty())
            .map_or_else(String::new, |a| format!(
                "; not redone (a step failed to reopen; stamps, drain entry and pending list unchanged): {}",
                a.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(" ")
            ))
    )
}
