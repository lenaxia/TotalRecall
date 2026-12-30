//! `tks-workspace`: where one user's data lives and which policies apply (`tks/workspace.py`, `tks/idempotency.py`).
//!
//! Library code never reads the environment. It receives a [`Workspace`] and asks it for paths, policies and the clock; two
//! workspaces in one process do not interfere. [`Workspace::from_env`] is the single reader of environment-style settings and is
//! meant for the thin CLI mains only (it takes the variables as a map, so nothing here touches `std::env`).
//! Four overrides are read where they apply instead, because they also act on a `--workspace` run, where `from_env` is not used
//! (DECISIONS WP1-3): `TKS_DERIVE` and `TKS_DERIVE_RULE_VERSION` (tks-passes `derive`), `TKS_PASSES_<FIELD>` (tks-tasks
//! `PassConfig::from_env`, the server) and `TKS_OWNER` (tks-asks, a store with no `workspace.json`).
//!
//! Layout (the same as the proof of concept's `corpus/` + `out/` pair):
//!
//! ```text
//! corpus_dir   docs/, manifest.json, seed.json, registry_log.jsonl (the replayable registry events)
//! out_dir      the database (db_path), the advisory lock, and per-corpus working files out_dir/<corpus name>/...
//! corpus_out   out_dir / corpus_dir.name   (responses/, c_responses/, passes/, ...)
//! ```
//!
//! * [`policies`]: `WorkspacePolicies` and its manifest form (`from_value` / `to_value`).
//! * [`workspace`]: the handle, manifest, `workspace_id`, fingerprints, the single-writer lock.
//! * [`registry`]: append to and read the registry log (the one writer of `registry_log.jsonl`).
//! * [`idempotency`]: keyed replay of mutating operations (`IDEMPOTENCY_MISMATCH`, the replay window, `prune`).
//! * [`clock`]: time as an input (system, fixed, settable).

pub mod backlog_policy;
pub mod clock;
pub mod idempotency;
pub mod policies;
pub mod registry;
pub mod workspace;

pub use backlog_policy::BacklogPolicy;
pub use clock::{Clock, SettableClock, SystemClock, iso, parse_iso};
pub use policies::{AutoPromotionPolicy, LeasePolicy, PrivacyPolicy, RetentionPolicy, WorkspacePolicies};
pub use workspace::{
    LockGuard, MANIFEST, ONTOLOGY_VERSION, SPEC_VERSION, STORAGE_SCHEMA_VERSION, Workspace, canon,
};

#[cfg(test)]
mod tests;
