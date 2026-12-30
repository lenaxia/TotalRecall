//! Small helpers shared by the stateful modules: the clock, unique entity ids, the actor, the registry-log lines.
//!
//! The reference resolves "the workspace of this store" (`W.of(store)`) for the registry log and the actor. A Rust [`Store`]
//! does not carry its workspace, so the log directory is an explicit argument everywhere: callers that have a
//! [`tks_workspace::Workspace`] pass `Some(&ws.corpus_dir)` (what `Workspace.log_dir(None)` is) and `ws.actor` as the actor.

use crate::error::Result;
use crate::text::{norm_ws, slugify};
use serde_json::Value;
use std::path::{Path, PathBuf};
use tks_core::{Error, ErrorCode};
use tks_store::Store;
use tks_workspace::{Clock, SystemClock, iso};

static PIN: std::sync::Mutex<Option<(String, u32)>> = std::sync::Mutex::new(None);

/// Pin the two wall-clock sources of the decision and audit ids (`now_iso()` and the process id) so that two runs of the same
/// input write byte-identical ids: what `conformance/runner/rust/rebuild_h.py --now ISO` does on the Python side (it pins
/// `triage.now_iso` and `os.getpid` to 4242). Process-wide; `None` restores the system clock. Used by the CLI (`TKS_NOW`) and tests only.
pub fn pin_clock(pin: Option<(&str, u32)>) {
    if let Ok(mut g) = PIN.lock() {
        *g = pin.map(|(n, p)| (n.to_string(), p));
    }
}

/// UTC `%Y-%m-%dT%H:%M:%SZ` from the system clock (or the pinned clock).
#[must_use]
pub fn now_iso() -> String {
    if let Ok(g) = PIN.lock()
        && let Some((n, _)) = g.as_ref()
    {
        return n.clone();
    }
    iso(SystemClock.now_epoch())
}

/// The process id that goes into audit ids (`os.getpid()` of the reference), or the pinned one.
#[must_use]
pub fn process_id() -> u32 {
    if let Ok(g) = PIN.lock()
        && let Some((_, p)) = g.as_ref()
    {
        return *p;
    }
    std::process::id()
}

/// `slugify(base)` made unique against entity ids and aliases of the glossary (`-2`, `-3`, ...).
pub fn unique_id(store: &dyn Store, base: &str) -> Result<String> {
    let base = slugify(base);
    let mut cand = base.clone();
    let mut n = 2;
    while store.entity_type(&cand)?.is_some() || store.resolve_entity(&cand)?.is_some() {
        cand = format!("{base}-{n}");
        n += 1;
    }
    Ok(cand)
}

/// The acting user: the login of the process (`USER`, `LOGNAME`, `USERNAME`) or `unknown` (the reference's `getpass.getuser()`
/// fallback). Pass the workspace's configured actor yourself when there is one.
#[must_use]
pub fn actor(_store: Option<&dyn Store>) -> String {
    ["USER", "LOGNAME", "USERNAME"]
        .iter()
        .find_map(|k| std::env::var(k).ok().filter(|v| !v.is_empty()))
        .unwrap_or_else(|| "unknown".to_string())
}

fn need_dir(log_dir: Option<&Path>) -> Result<PathBuf> {
    log_dir.map(Path::to_path_buf).ok_or_else(|| {
        Error::new(
            ErrorCode::InvalidRequest,
            "no registry log directory: pass log_dir (the workspace's corpus_dir)",
        )
    })
}

/// The pinned clock, if [`pin_clock`] set one.
fn pinned_now() -> Option<String> {
    PIN.lock().ok().and_then(|g| g.as_ref().map(|(n, _)| n.clone()))
}

/// Append registry events to `<log_dir>/registry_log.jsonl` (`json.dumps` lines with the envelope of `tks.registry_log.stamp`:
/// `event_id`, `actor` (the store's workspace actor), `decided_at` (the workspace clock)); returns the lines written. The log is
/// append-only: an undo appends a `revert` ([`revert_log_lines`]).
pub fn log_lines(log_dir: Option<&Path>, events: &[Value], store: Option<&dyn Store>) -> Result<Vec<String>> {
    if events.is_empty() {
        return Ok(Vec::new());
    }
    let path = need_dir(log_dir)?.join("registry_log.jsonl");
    let now = pinned_now().unwrap_or_else(|| store.map_or_else(now_iso, Store::now_iso));
    let actor = store.and_then(Store::actor);
    tks_registry::append(&path, events, store, actor.as_deref(), &now)
}

/// The undo of a decision in the registry log: ONE `revert` event (op `clarifications.undo`) naming the events behind its stored
/// `lines` (`triage._revert_log_lines`). A later live event that depends on one of them blocks the undo: `UNDO_BLOCKED`.
pub fn revert_log_lines(log_dir: Option<&Path>, lines: &[Value], store: &dyn Store) -> Result<()> {
    let path = need_dir(log_dir)?.join("registry_log.jsonl");
    tks_registry::revert_lines(
        store,
        &path,
        lines,
        "clarifications.undo",
        &tks_registry::write::RevertOpts::default(),
    )?;
    Ok(())
}

/// `" ".join(s.split())` with Python's whitespace.
#[must_use]
pub fn collapse(s: &str) -> String {
    norm_ws(s)
}
