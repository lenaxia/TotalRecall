//! `tks-autopromote`: flagged, reversible auto-promotion of surfaces from definitions in documents
//! (port of `tks/autopromote.py`).
//!
//! * `pure`: the store-free helpers (`nkey`, `initials_ok`, `expansions_equivalent`, the `scan_text` scanner, the fidelity and
//!   confidence model, the constants);
//! * `model`: typed evidence rows, results, report and options (the reference passes dicts);
//! * `evidence`: `term_evidence` rows and the persisted scan;
//! * `evaluate`: `evaluate_group` and the decision rules (thresholds, the 2-document rule, held, contradicted, blocked);
//! * `run`: `run`, `after_ingest`, the decision rows, the ledger, the printed report;
//! * `replay`: `replay_event`, the registry-log replay of the `auto_*` events;
//! * `review`: provenance, `auto_log`, `confirm_decision`, `auto_review`;
//! * `deps`: the one place that names the helpers of `pure` and `tks_triage` that the stateful part uses.

pub mod deps;
pub mod evaluate;
pub mod evidence;
pub mod model;
pub mod pure;
pub mod replay;
pub mod review;
pub mod run;

#[cfg(test)]
mod tests;
