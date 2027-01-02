//! RX-6: the post-passes of a daily run, on the documents the run extracted (added or revised).
//!
//! Before the run's reconcile ([`sidecars`]): `passes fixowners`, `inferowners`, `statedby`, `dueresolve`, `threadrows` on each document,
//! the order `reconcile` applies their sidecars in (`owner_fixes.json`, `owner_infer.json`, `stated_by.json`, `due_resolve.json`,
//! `thread_rows.json`); every
//! sidecar a command replaces is backed up under the run directory (`postpass/backup/<step>/`), and deleting a sidecar undoes its
//! step. A document the due guard refuses keeps its old sidecar and is reported. After the reconcile and `commitments apply`
//! ([`fixes`]): the commitment fix rules that are safe without a person ([`auto_rules`]: every rule but `stale`, which hides rows by
//! the calendar and belongs to the review) on the same documents, applied with an undo file in the run directory
//! (`commitments fix undo <file>` restores every touched row).
//!
//! Both run in process on the workspace opened from its `workspace.json`, under the pull lock the caller holds.

use std::path::Path;

use serde_json::{Value, json};
use tks_workspace::Workspace;

/// The post-pass sidecar steps, in the order `reconcile` applies them, and whether the command backs up the sidecar it replaces
/// itself (`--backup-dir`); `fixowners` does not, so the run copies its old file first.
pub const SIDECAR_STEPS: [(&str, &str, bool); 5] = [
    ("fixowners", "owner_fixes", false),
    ("inferowners", "owner_infer", true),
    ("statedby", "stated_by", true),
    ("dueresolve", "due_resolve", true),
    ("threadrows", "thread_rows", true), // RX-12, RX-13: structure-based rows and repairs, applied last
];

/// `passes/<doc>/` (revision 1) or `passes/<doc>/r<N>/`: where the current revision's sidecars live.
fn sidecar_dirs(ws: &Workspace, doc: &str) -> Vec<std::path::PathBuf> {
    let base = ws.passes_base().join("passes").join(doc);
    let mut out = vec![base.clone()];
    if let Ok(rd) = std::fs::read_dir(&base) {
        for e in rd.flatten() {
            let n = e.file_name().to_string_lossy().to_string();
            if n.starts_with('r') && n[1..].chars().all(|c| c.is_ascii_digit()) && n.len() > 1 {
                out.push(e.path());
            }
        }
    }
    out
}

/// The commitment fix rules a daily run applies to its documents: [`tks_commitment_fix::ALL_RULES`] but `stale`, in their order.
#[must_use]
pub fn auto_rules() -> Vec<&'static str> {
    tks_commitment_fix::ALL_RULES
        .into_iter()
        .filter(|r| *r != "stale")
        .collect()
}

fn open(ws_root: &Path) -> Result<Workspace, String> {
    Workspace::open(ws_root, false, None).map_err(|e| format!("{}: {}", e.code, e.message))
}

/// Run the sidecar steps on `docs`; backups under `run_dir/postpass/backup/<step>/`. Returns `{step: {"ok": n, "failed": [doc, ...]}}`.
#[must_use]
pub fn sidecars(ws_root: &Path, docs: &[String], run_dir: &Path) -> Value {
    let ws = match open(ws_root) {
        Ok(w) => w,
        Err(e) => return json!({"error": e}),
    };
    let mut out = serde_json::Map::new();
    for (cmd, file, own_backup) in SIDECAR_STEPS {
        let bk = run_dir.join("postpass").join("backup").join(file);
        let (mut ok, mut failed) = (0usize, Vec::new());
        for d in docs {
            let mut args: Vec<String> = [cmd, "--doc", d.as_str()]
                .iter()
                .map(|s| (*s).to_string())
                .collect();
            if own_backup {
                args.extend(["--backup-dir".to_string(), bk.to_string_lossy().to_string()]);
            } else {
                for dir in sidecar_dirs(&ws, d) {
                    let f = dir.join(format!("{file}.json"));
                    if f.is_file() {
                        let rel = dir.strip_prefix(ws.passes_base().join("passes")).unwrap_or(&dir);
                        let to = bk.join(rel);
                        let _ = std::fs::create_dir_all(&to);
                        let _ = std::fs::copy(&f, to.join(format!("{file}.json")));
                    }
                }
            }
            let (mut so, mut se) = (Vec::new(), Vec::new());
            let code = tks_passes_cli::run_on(&ws, &args, &mut so, &mut se);
            if code == 0 {
                ok += 1;
            } else {
                let why = String::from_utf8_lossy(&se)
                    .lines()
                    .chain(String::from_utf8_lossy(&so).lines())
                    .last()
                    .unwrap_or("")
                    .to_string();
                failed
                    .push(json!({"doc": d, "exit": code, "why": why.chars().take(160).collect::<String>()}));
            }
        }
        out.insert(cmd.into(), json!({"ok": ok, "failed": failed}));
    }
    Value::Object(out)
}

/// RP-2: prune the superseded rows of the documents of `docs` that a `tks agent redo` listed (`out/<ws>/redo_pending.json`), right
/// after their reconcile and apply and before the fix rules ([`fixes`]): `commitments prune` (RP-1) scoped to them (with `--vanished`
/// for the documents redone with it), its undo file `run_dir/postpass/prune-undo[-N].json` written first (`tks --workspace W
/// commitments prune --restore FILE`), then they leave the list. `null` when none of `docs` is pending (the daily is unchanged without
/// a redo). `undo_files`: one per group (without and with `--vanished`), in order; `undo_file` is the first only. debt7-fix UNDO-1:
/// after the fix passes ran, undo the run's files together, newest first (`tks commitments fix undo --run <run dir>`).
#[must_use]
pub fn prune_pending(ws_root: &Path, docs: &[String], run_dir: &Path) -> Value {
    let go = || -> Result<Value, String> {
        let ws = open(ws_root)?;
        let pend = crate::redo::load_pending(&ws);
        let mine: Vec<String> = docs
            .iter()
            .filter(|d| pend["docs"].get(d.as_str()).is_some())
            .cloned()
            .collect();
        if mine.is_empty() {
            return Ok(Value::Null);
        }
        let store = ws
            .open_store_raw(false)
            .map_err(|e| format!("{}: {}", e.code, e.message))?;
        let e = |x: tks_core::Error| format!("{}: {}", x.code, x.message);
        let dir = run_dir.join("postpass");
        std::fs::create_dir_all(&dir).map_err(|x| format!("{}: {x}", dir.display()))?;
        let (mut removed, mut kept, mut vanished_kept, mut released) = (0u64, 0usize, 0usize, 0u64);
        let mut undo_files: Vec<String> = Vec::new();
        for with_vanished in [false, true] {
            let group: Vec<String> = mine
                .iter()
                .filter(|d| pend["docs"][d.as_str()]["vanished"].as_bool().unwrap_or(false) == with_vanished)
                .cloned()
                .collect();
            if group.is_empty() {
                continue;
            }
            let plan =
                tks_commitment_fix::prune::plan(&store, &ws, Some(&group), with_vanished).map_err(e)?;
            let undo = tks_commitment_fix::prune::undo_doc(&store, &ws, &plan).map_err(e)?;
            let mut path = dir.join("prune-undo.json");
            let mut i = 1;
            while path.exists() {
                i += 1;
                path = dir.join(format!("prune-undo-{i}.json"));
            }
            let mut doc = serde_json::Map::new();
            doc.insert("kind".into(), json!(tks_commitment_fix::prune::KIND));
            doc.insert("version".into(), json!(1));
            doc.insert("workspace".into(), json!(ws_root.display().to_string()));
            doc.insert("at".into(), json!(crate::pipeline::iso_now()));
            doc.insert("docs".into(), json!(group));
            doc.insert(
                "plan".into(),
                json!({"remove": plan["remove"].as_array().map_or(0, Vec::len), "kept": plan["kept"], "by_doc": plan["by_doc"]}),
            );
            for (k, v) in undo.as_object().into_iter().flatten() {
                doc.insert(k.clone(), v.clone());
            }
            let doc = Value::Object(doc);
            crate::pipeline::write_json_atomic(&path, &doc)
                .map_err(|x| format!("{}: {x}", path.display()))?;
            let r = tks_commitment_fix::prune::apply(&store, &ws, &doc).map_err(e)?;
            removed += r["removed"].as_u64().unwrap_or(0);
            released += r["released"].as_u64().unwrap_or(0);
            for k in plan["kept"].as_array().into_iter().flatten() {
                kept += 1;
                vanished_kept += usize::from(
                    k["keep"]
                        .as_array()
                        .is_some_and(|w| w.iter().any(|x| x == tks_commitment_fix::prune::KEEP_VANISHED)),
                );
            }
            undo_files.push(path.to_string_lossy().into_owned());
        }
        // the documents leave the list (a concurrent redo of another document is kept: re-read it now)
        let mut now = crate::redo::load_pending(&ws);
        if let Some(m) = now["docs"].as_object_mut() {
            for d in &mine {
                m.shift_remove(d);
            }
        }
        crate::pipeline::write_json_atomic(&crate::redo::pending_path(&ws), &now)
            .map_err(|x| format!("{}: {x}", crate::redo::pending_path(&ws).display()))?;
        Ok(
            json!({"docs": mine.len(), "removed": removed, "kept": kept, "vanished_kept": vanished_kept,
                  "released": released, "undo_file": undo_files[0], "undo_files": undo_files}),
        )
    };
    go().unwrap_or_else(|e| json!({"error": e}))
}

/// Plan and apply passes the daily runs at most (DP-5); the plan is a fixed point (DP-3), so the second normally plans nothing.
pub const FIX_PASSES: usize = 3;

/// Plan and apply [`auto_rules`] on `docs`; the undo files are `run_dir/postpass/cfix-undo[-N].json`. Returns the counts, `undo_files`
/// (one per pass, in order) and `undo_file` (the first only). debt7-fix UNDO-1: undo a run with every file, newest first
/// (`tks commitments fix undo --run <run dir>`, `tks_commitment_fix::ops::undo_run`): one file alone of a multi-pass run drops the
/// later passes' corrections from the sidecar and leaves their rows changed.
///
/// DP-5 (rederive-drift D2 / D1, recommendation): rule `duplicate` across documents compares the run's rows with every visible row
/// of the workspace and keeps the pairs that touch a run document (`plan_scoped` with `cross_all`), so an earlier document restated
/// by a run document is found though it was never in a run with it; plan and apply repeat until a plan plans nothing
/// ([`FIX_PASSES`] at most).
///
/// D58: a correction a person undid (`tks commitments fix undo`) is not planned again while its row's evidence is unchanged
/// (`ops::plan_scoped`); `undone_kept` (only when not 0) counts the ones the first plan left out.
#[must_use]
pub fn fixes(ws_root: &Path, docs: &[String], run_dir: &Path) -> Value {
    let go = || -> Result<Value, String> {
        let ws = open(ws_root)?;
        let store = ws
            .open_store_raw(false)
            .map_err(|e| format!("{}: {}", e.code, e.message))?;
        let e = |x: tks_core::Error| format!("{}: {}", x.code, x.message);
        let (mut total, mut applied) = (0usize, 0i64);
        let mut counts: serde_json::Map<String, Value> = serde_json::Map::new();
        let mut undos: Vec<String> = Vec::new();
        let mut passes = 0usize;
        // D58: the corrections a person undid that the first plan left out (their evidence is unchanged)
        let mut undone_kept = 0usize;
        for _ in 0..FIX_PASSES {
            passes += 1;
            let plan =
                tks_commitment_fix::ops::plan_scoped(&store, &ws, &auto_rules(), Some(docs), None, true)
                    .map_err(e)?;
            if passes == 1 {
                let rows: std::collections::BTreeSet<&str> = plan["undone_kept"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|k| k["rec_id"].as_str())
                    .collect();
                undone_kept = rows.len();
            }
            let n = plan["corrections"].as_object().map_or(0, serde_json::Map::len);
            if n == 0 {
                break;
            }
            for (k, v) in plan["counts"].as_object().into_iter().flatten() {
                let was = counts.get(k).and_then(Value::as_i64).unwrap_or(0);
                counts.insert(k.clone(), json!(was + v.as_i64().unwrap_or(0)));
            }
            let dir = run_dir.join("postpass");
            std::fs::create_dir_all(&dir).map_err(|x| format!("{}: {x}", dir.display()))?;
            let mut undo = dir.join("cfix-undo.json");
            let mut i = 1;
            while undo.exists() {
                i += 1;
                undo = dir.join(format!("cfix-undo-{i}.json"));
            }
            let a = tks_commitment_fix::ops::apply(&store, &ws, &plan, &undo, true).map_err(e)?;
            total += n;
            applied += a.get("applied").and_then(Value::as_i64).unwrap_or(0);
            undos.push(undo.to_string_lossy().into_owned());
        }
        let mut out = if total == 0 {
            json!({"corrections": 0, "counts": counts, "passes": passes})
        } else {
            json!({"corrections": total, "counts": counts, "applied": applied, "undo_file": undos[0],
                  "undo_files": undos, "passes": passes})
        };
        if undone_kept > 0 {
            out["undone_kept"] = json!(undone_kept);
        }
        Ok(out)
    };
    go().unwrap_or_else(|e| json!({"error": e}))
}

/// EA-5: `anchors apply` on the workspace when its policy is on (`policies.poc.entities.anchors`, default `provisional`): ONE event with
/// the provisional entities and aliases the corpus now has and the sidecar does not; `null` when the policy is off or nothing is new.
#[must_use]
pub fn anchors(ws_root: &Path) -> Value {
    let ws = match open(ws_root) {
        Ok(w) => w,
        Err(e) => return json!({"error": e}),
    };
    if !tks_anchors::policy(ws.root.as_deref(), &ws.corpus_dir).on {
        return Value::Null;
    }
    let store = match ws.open_store_raw(true) {
        Ok(s) => s,
        Err(e) => return json!({"error": e.message}),
    };
    match tks_anchors::apply(&ws, &store, None) {
        Ok(r) if r["event_id"].is_null() => Value::Null,
        Ok(r) => r,
        Err(e) => json!({"error": e.message}),
    }
}

/// SG-3: close the review rows the registry or a revision already answered, and reopen the superseded ones a document names again
/// (`tks_triage::autoclose`, one undoable decision per row) -> its report, or `{"error"}`.
#[must_use]
pub fn autoclose(ws_root: &Path) -> Value {
    let ws = match open(ws_root) {
        Ok(w) => w,
        Err(e) => return json!({"error": e}),
    };
    // sg3-fix: it writes, so the store opens read-write, as in `fixes` and `prune_responses` (read-only, every `finish` reported
    // `autoclose: database is read-only` and closed nothing)
    match ws.open_store_raw(false) {
        Ok(store) => {
            tks_triage::autoclose::run(&store, false).unwrap_or_else(|e| json!({"error": e.message}))
        }
        Err(e) => json!({"error": e.message}),
    }
}

/// RS-4: the retention of `work_item_responses` (`tks_tasks::prune`, policy `retention.keep_responses_days`) on the workspace ->
/// its report, or `{"error"}`. `tks daily finish` runs it after the closing backup, so the backup still holds the rows it deletes.
#[must_use]
pub fn prune_responses(ws_root: &Path) -> Value {
    let ws = match open(ws_root) {
        Ok(w) => w,
        Err(e) => return json!({"error": e}),
    };
    let store = match ws.open_store_raw(false) {
        Ok(s) => s,
        Err(e) => return json!({"error": e.message}),
    };
    tks_tasks::prune::prune_responses(&store, &ws, false).unwrap_or_else(|e| json!({"error": e.message}))
}
