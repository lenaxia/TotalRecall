//! `tks-registry`: the registry log as events (port of `tks/registry_log.py`, `tks/registry_events.py`, the split / alias-removal
//! writers of `tks/registry_apply.py`, `tks/split.py`, `tks/alias_guard.py`; docs/STATE.md "Registry log", DECISIONS RE-1..RE-6,
//! EV-8, G-5).
//!
//! `registry_log.jsonl` is APPEND-ONLY. Every line is one event (a JSON object with `status`):
//! * [`log`]: the line format: the envelope (`event_id`, `actor`, `decided_at`), [`log::new_id`] / [`log::legacy_id`], parsing,
//!   reverted ids;
//! * [`events`]: what the replay applies ([`events::live`]), the keys an event reads and writes and the order hazard
//!   ([`events::dependents`], `UNDO_BLOCKED`), stored lines -> event ids, the v1 line migration ([`events::migrate`]), listing;
//! * [`write`]: the one writer ([`write::append`]: stamps the envelope) and [`write::revert`] (a compensating event, never a
//!   removal);
//! * [`apply`]: the registry-table writers of `split` and `alias_remove` events, shared by the live operations and the replay;
//! * [`collisions`] (ED-3, E-1): a form that folds onto another entity's name (one rule for autopromote, merge and the guard);
//! * [`merge`] (ent-dupes ED-2): two entities that name one thing become one, reversibly;
//! * [`split`], [`alias_guard`]: the two flagged, reversible registry decisions and their undo;
//! * [`undo`]: undo of an answer without a review row, of a retype, of a claim dismissal (`facts.restore`), and the dismissal id.
//!
//! The undo of a review decision (`tks.triage.undo_audit`) and the dispatch by event id (`tks.registry_undo`) live in tks-triage,
//! above this crate.

pub mod alias_guard;
pub mod apply;
pub mod collisions;
pub mod events;
pub mod facts;
pub mod log;
pub mod merge;
pub mod split;
pub mod undo;
pub mod write;

#[cfg(test)]
mod class_collisions;
#[cfg(test)]
mod class_dict_root;
#[cfg(test)]
mod class_facts;
#[cfg(test)]
mod class_merge;
#[cfg(test)]
mod class_torn_tail;
#[cfg(test)]
mod tests;

pub use events::{by_id, dependents, find, keys, live, resolve_lines};
pub use log::{Event, REVERT, legacy_id, new_id, parse, read, reverted_by, reverted_ids, stamp};
pub use write::{DryRun, append, revert, revert_lines};

use serde_json::Value;
use tks_core::{Error, ErrorCode};

/// The error type of this crate.
pub type Result<T> = std::result::Result<T, Error>;

pub(crate) use tks_core::error::with_details as err;

/// `str.strip()` with Python's whitespace.
pub(crate) fn py_strip(s: &str) -> &str {
    s.trim_matches(tks_textnorm::is_py_space)
}

/// `str(s or "").strip().casefold()`: the key the order hazard compares surfaces by.
pub(crate) fn k(v: Option<&Value>) -> String {
    let s = match v {
        Some(Value::String(s)) => s.clone(),
        Some(x) if tks_core::pyval::truthy(x) => tks_core::pyval::py_str(x),
        _ => String::new(),
    };
    tks_textnorm::casefold(py_strip(&s))
}

pub(crate) fn text<'a>(ev: &'a serde_json::Map<String, Value>, key: &str) -> Option<&'a str> {
    ev.get(key).and_then(Value::as_str)
}

/// `bool(x)` of an optional JSON value.
pub(crate) fn truthy(v: Option<&Value>) -> bool {
    v.is_some_and(tks_core::pyval::truthy)
}

pub(crate) use tks_core::error::io_err;

pub(crate) fn fault(f: &tks_core::Fault) -> Error {
    Error::new(ErrorCode::Internal, f.message.clone())
}
