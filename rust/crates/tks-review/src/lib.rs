//! `tks-review`: the decision side above the passes engine.
//!
//! * [`reconcile`]: `tks.incremental.reconcile_and_apply`, `sync_term_evidence`, `stale_documents` (IC-1..IC-4);
//! * [`settle`]: the definition rules and the backlog rules to a fixpoint (`tks.backlog.settle`);
//! * [`bound`]: what each open review item blocks (`tks.review_bound`, RB-1..RB-6);
//! * [`pack`]: the daily review across kinds (`tks.review_pack`, HY-4, PG-3);
//! * [`ops`]: the Level-1 registry corrections and decision undos (`registry.*`, `entities.split` / `alias_remove`, `facts.restore`,
//!   `auto.run` / `auto.revert`, `clarifications.undo` by id) and `registry_undo.undo_event`;
//! * [`backlog_rerun`]: the backlog rules over their own past decisions (`tks.backlog_rerun`, GQ-7, GQ-13) and its undo;
//! * [`harness`]: the conformance harness ops of package c (`rebuild`, `set_policies`, `backlog.*`, `registry.append` / `migrate`,
//!   `docs.remove`);
//! * [`rebuild`]: the workspace rebuild of `tools/build_live_workspace.build_db` (`tks rebuild --workspace DIR --built-at T`).

pub mod backlog;
pub mod backlog_rerun;
pub mod bound;
pub mod harness;
pub mod ops;
pub mod pack;
pub mod precheck;
pub mod precheck_guard;
pub mod proposal;
pub mod rebuild;
pub mod reconcile;
pub mod settle;

/// The error type of this crate.
pub type Result<T> = std::result::Result<T, tks_core::Error>;

#[cfg(test)]
mod class_wp07;
#[cfg(test)]
mod dn_class_tests;
#[cfg(test)]
mod people_class_tests;
#[cfg(test)]
mod precheck_class_tests;
#[cfg(test)]
mod precheck_guard_class_tests;
#[cfg(test)]
mod sg5_class_tests;
#[cfg(test)]
mod tests;
