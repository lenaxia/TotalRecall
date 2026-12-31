//! The one writer of `registry_log.jsonl` ([`append`]: the envelope of [`crate::log::stamp`]) and the compensating event
//! ([`revert`]): the log is append-only, an undo appends `{"status": "revert", "reverts": [...], "op", "reason"}`.

use crate::events::{blocked_error, by_id, dependents, resolve_lines};
use crate::log::{next_seq, read, reverted_ids, stamp};
use crate::{Result, err, io_err};
use serde_json::{Map, Value, json};
use std::path::Path;
use tks_core::jsonl;
use tks_core::pyval::{py_json_dumps, py_repr_str};
use tks_core::{Error, ErrorCode};
use tks_store::Store;

/// `registry_events.DryRun`: a writer's unit of work is rolled back and its would-be result handed to the caller.
#[derive(Debug, Clone)]
pub struct DryRun(pub Value);

/// Append `events` to the log at `path`, one `json.dumps` line each, with the envelope added (`event_id`, `actor`, `decided_at`).
/// `ws_actor`: the workspace actor; `now`: the workspace clock. Given the `store` of a unit of work in progress, the file is
/// remembered first so a rollback restores it. Returns the lines written.
///
/// D04: through the shared [`tks_core::jsonl`] append, so a torn last line (a crash in the middle of an earlier append) is moved
/// to `<log>.torn-<UTC>` before the first new line is written, and the write is synced. The torn tail is moved before the store
/// remembers the file, so a rollback restores the log without it. Writers call this inside a unit of work (the database write
/// lock); the file lock of the shared append also serializes the repair and the write.
pub fn append(
    path: &Path,
    events: &[Value],
    store: Option<&dyn Store>,
    ws_actor: Option<&str>,
    now: &str,
) -> Result<Vec<String>> {
    if events.is_empty() {
        return Ok(Vec::new());
    }
    // next_seq does not count a torn last line: the same number before and after the repair
    let stamped = stamp(events, next_seq(path)?, ws_actor, now)?;
    let lines: Vec<String> = stamped
        .into_iter()
        .map(|m| py_json_dumps(&Value::Object(m)))
        .collect();
    let mut log = jsonl::Appender::open(
        path,
        jsonl::Opts {
            private: false,
            sync: true,
        },
    )
    .map_err(|e| io_err("open registry log", &e))?;
    if let Some(st) = store {
        st.note_log_change(path);
    }
    let mut buf = String::new();
    for ln in &lines {
        buf.push_str(ln);
        buf.push('\n');
    }
    log.append(buf.as_bytes())
        .map_err(|e| io_err("write registry log", &e))?;
    Ok(lines)
}

/// [`append`] with the store's actor and clock.
pub fn append_in(path: &Path, events: &[Value], store: &dyn Store) -> Result<Vec<String>> {
    append(
        path,
        events,
        Some(store),
        store.actor().as_deref(),
        &store.now_iso(),
    )
}

/// The options of one [`revert`].
#[derive(Debug, Clone, Default)]
pub struct RevertOpts<'a> {
    pub reason: Option<&'a str>,
    /// skip the order-hazard check (the caller owns the consequence)
    pub force: bool,
    /// more keys of the revert event (after `op` / `reason`)
    pub extra: Option<Map<String, Value>>,
    /// a revert may name a revert (`backlog.rerun` undo re-applies the lines itself)
    pub allow_revert: bool,
}

/// Append ONE revert event naming `ids` to the log at `path` (inside the caller's unit of work). `UNDO_BLOCKED` when a later live
/// event depends on one of them (unless `force`); `NOT_FOUND` for an unknown id; `UNSUPPORTED` for a revert (unless
/// `allow_revert`). Returns the event written, or `None` when every id is already reverted.
pub fn revert(
    store: &dyn Store,
    path: &Path,
    ids: &[String],
    op: &str,
    o: &RevertOpts<'_>,
) -> Result<Option<Map<String, Value>>> {
    let events = read(path, true)?;
    let known = by_id(&events);
    let rv = reverted_ids(&events);
    if let Some(m) = ids.iter().find(|i| !known.contains_key(i.as_str())) {
        return Err(err(
            ErrorCode::NotFound,
            format!("no registry event {}", py_repr_str(m)),
            json!({"event_id": m}),
        ));
    }
    if !o.allow_revert && ids.iter().any(|i| known[i.as_str()].is_revert()) {
        return Err(Error::new(
            ErrorCode::Unsupported,
            "a revert is not undone live (that would redo decisions); make the decision again instead",
        ));
    }
    let mut todo: Vec<String> = Vec::new();
    for i in ids {
        if !rv.contains(i) && !todo.contains(i) {
            todo.push(i.clone());
        }
    }
    if todo.is_empty() {
        return Ok(None);
    }
    if !o.force {
        let deps = dependents(&events, &todo);
        if !deps.is_empty() {
            return Err(blocked_error(&deps));
        }
    }
    let mut ev = Map::new();
    ev.insert("status".into(), json!("revert"));
    ev.insert("reverts".into(), json!(todo));
    ev.insert("op".into(), json!(op));
    if let Some(r) = o.reason.filter(|r| !r.is_empty()) {
        ev.insert("reason".into(), json!(r));
    }
    for (k, v) in o.extra.iter().flatten() {
        ev.insert(k.clone(), v.clone());
    }
    let line = append_in(path, &[Value::Object(ev)], store)?;
    let first = line.first().map_or("{}", String::as_str);
    match tks_core::json::parse_str(first) {
        Ok(Value::Object(m)) => Ok(Some(m)),
        _ => Ok(None),
    }
}

/// [`revert`] of the events behind stored log lines (the undo of a review decision): the one replacement of the old line removal.
pub fn revert_lines(
    store: &dyn Store,
    path: &Path,
    lines: &[Value],
    op: &str,
    o: &RevertOpts<'_>,
) -> Result<Option<Map<String, Value>>> {
    let ids = resolve_lines(&read(path, true)?, lines);
    if ids.is_empty() {
        return Ok(None);
    }
    revert(store, path, &ids, op, o)
}
