//! Python's `json.dumps` in the shapes the reference writes where bytes matter, through the one writer `tks_core::pyjson::Dumps`
//! (simp-e SE-1; this module kept its own copy until then):
//!
//! * [`dumps_compact`]: `separators=(",", ":")`, `sort_keys=True` (the canonical form of `tks/workspace.py::_canon`);
//! * [`dumps_indent`]: `indent=1, sort_keys=True` (the form of `tks/statedump.py::canonical_json`).
//!
//! Every shape sorts keys and leaves the lone-surrogate marker an ordinary code point (`Dumps::lone(false)`), as this copy did.

use serde_json::Value;
use tks_core::pyjson::Dumps;

fn sorted(ascii: bool) -> Dumps {
    Dumps::default().sorted(true).ascii(ascii).lone(false)
}

/// `json.dumps(v, sort_keys=True, separators=(",", ":"), ensure_ascii=False)`.
#[must_use]
pub fn dumps_compact(v: &Value) -> String {
    Dumps::compact().sorted(true).ascii(false).lone(false).dumps(v)
}

/// `json.dumps(v, sort_keys=True, ensure_ascii=False)` (the default `", "` / `": "` separators; `tks.incremental._canon`).
#[must_use]
pub fn dumps_sorted(v: &Value) -> String {
    sorted(false).dumps(v)
}

/// `json.dumps(v, sort_keys=True, separators=(",", ":"), ensure_ascii=True)` (the body of a registry event id, `registry_log.new_id`).
#[must_use]
pub fn dumps_compact_ascii(v: &Value) -> String {
    Dumps::compact().sorted(true).lone(false).dumps(v)
}

/// `json.dumps(v, sort_keys=True, ensure_ascii=False, indent=indent)`.
#[must_use]
pub fn dumps_indent(v: &Value, indent: usize) -> String {
    sorted(false).indent(indent).dumps(v)
}

/// `json.dumps(v, sort_keys=True, indent=indent)` (the default `ensure_ascii=True`: everything above U+007E is `\uXXXX`).
#[must_use]
pub fn dumps_indent_ascii(v: &Value, indent: usize) -> String {
    sorted(true).indent(indent).dumps(v)
}
