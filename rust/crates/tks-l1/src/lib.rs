//! `tks-l1`: Level 1 as a library (`docs/api.md`; the reference is `tks/l1_ops.py`).
//!
//! A [`Dispatcher`] maps the wire operation names `<group>.<verb>` onto the Rust engine: a JSON object in, a JSON object out, failures as
//! [`OpError`] whose [`OpError::envelope`] is the spec `Error` object. There is no transport here: the HTTP server, the MCP tools and
//! the SDK are built on `Dispatcher::call`.
//!
//! Operations marked `spec` take the request keys of the spec schema (closed objects: an unknown key is `INVALID_REQUEST`); those marked
//! `poc` keep the facade's own shapes (the ones the executable scenarios exercise). `workspace.capabilities` lists both.
//!
//! Document revisions (`docs/DOCUMENT_REVISIONS.md`) are here too: `documents.put` / `get` / `revisions` / `flag`, `tasks.reconcile`
//! and the `include_history` flag of `facts.ask` / `facts.query` (`docs/archive/RUST_HISTORY.md (rustL)`). `tks l1 serve` (crate `tks-cli`) speaks this
//! dispatcher over JSON lines, which is how the differential against the Python dispatcher drives both.
//!
//! Rules held here, as in the reference: every mutating operation needs an `idempotency_key` (unless `require_keys` is off, the legacy
//! scenarios), the dispatcher never prints, never touches the database except through the facades, never returns document text, and
//! an unexpected failure becomes `INTERNAL` with the kind only.

mod error;
mod hooks;
mod ops;
mod refresh;
pub mod rules;
mod settled;
pub mod wire;

#[cfg(test)]
mod class_tests;
#[cfg(test)]
mod class_tests_tf;
#[cfg(test)]
mod class_tests_wp03;
#[cfg(test)]
mod class_tests_wp15;
#[cfg(test)]
mod tests;

pub use error::OpError;
pub use hooks::install as install_hooks;
pub use ops::{Dispatcher, OPS, OpDef, SPEC_VERSION, Shape, call_on, op_def, register};
