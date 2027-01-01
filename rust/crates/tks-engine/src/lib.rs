//! `tks-engine`: the engine functions that need the store (the part of M6 that `tks-store` makes possible).
//!
//! * [`registry`]: the store seen as an [`tks_ontology::EntityRegistry`] (what the validators resolve against) and as the matcher's
//!   in-memory registry (what suggestions are scored against);
//! * [`seed`]: `seed.json` plus the replay of `registry_log.jsonl` (`tks/seed.py`, `autopromote.replay_event`);
//! * [`extract`]: `apply_doc`, `store_fact`, `rewrite_cross_slot`, `refresh_suggestions`, `apply` (`tks/extract.py`);
//! * [`commitments`]: `apply_doc`, `eval`, `staged_with_suggestions`, `rebind`, `apply` (`tks/commitments.py`, `tks/triage.py`);
//! * [`rebuild`]: seed + extract apply + commitments apply from the saved responses, into a fresh database.
//!
//! Time is an input: every write that needs a timestamp takes the workspace clock or a value derived from the document date.
//! Nothing here reads the environment. Auto-promotion (`tks-autopromote`) runs through the [`IngestHook`] the linking process
//! registers; a workspace with `auto_promotion.enabled` and no hook is refused by [`after_ingest`] instead of silently skipping it.

pub mod ask;
pub mod commitments;
pub mod ctable;
pub mod describe;
pub mod extract;
pub mod facade;
pub mod prompt;
pub mod quotes;
pub mod read;
pub mod readproj;
pub mod rebuild;
pub mod record_project;
pub mod registry;
pub mod render;
pub mod restate;
pub mod retrieve;
pub mod revisions;
pub mod revscope;
pub mod sections;
pub mod seed;

use std::sync::OnceLock;
use tks_core::{Error, ErrorCode};
use tks_store::Store;
use tks_workspace::Workspace;

/// What runs after the last write of an ingest (`extract apply`, `commitments apply`, the passes reconcile): the reference's
/// `autopromote.after_ingest(store, doc_ids, log_dir)`. The engine cannot depend on `tks-autopromote` (it sits above the engine),
/// so the process that links both registers the hook once ([`set_ingest_hook`]; `tks-cli` does).
pub trait IngestHook: Send + Sync {
    /// Called with the store the ingest wrote to, the workspace, and the documents just applied (`None` = every document that
    /// changed since the last run). Must not fail the ingest: an implementation reports its own trouble and returns `Ok`.
    fn after_ingest(
        &self,
        store: &dyn Store,
        ws: &Workspace,
        doc_ids: Option<&[String]>,
    ) -> Result<(), Error>;
}

static HOOK: OnceLock<Box<dyn IngestHook>> = OnceLock::new();

/// Register the ingest hook of this process. Returns `false` when one is already registered (the first one stays).
pub fn set_ingest_hook(hook: Box<dyn IngestHook>) -> bool {
    HOOK.set(hook).is_ok()
}

/// The `after_ingest` hook of the reference (flagged, reversible auto-promotion from definitions in documents). With
/// `TKS_AUTO=0` (`auto_promotion.enabled = false`) it does nothing. With auto-promotion enabled it runs the registered
/// [`IngestHook`]; a process that enabled it without registering one is refused (`UNSUPPORTED`) instead of silently skipping
/// the promotion.
pub fn after_ingest(store: &dyn Store, ws: &Workspace, doc_ids: Option<&[String]>) -> Result<(), Error> {
    if !ws.policies.auto_promotion.enabled {
        return Ok(());
    }
    match HOOK.get() {
        Some(h) => h.after_ingest(store, ws, doc_ids),
        None => Err(Error::new(
            ErrorCode::Unsupported,
            "auto-promotion is enabled but no ingest hook is registered (link tks-autopromote and call tks_engine::set_ingest_hook), \
             or set auto_promotion.enabled = false (TKS_AUTO=0)",
        )),
    }
}

#[cfg(test)]
mod class_as_of_props;
#[cfg(test)]
mod class_wp15;
#[cfg(test)]
mod class_wp18;
#[cfg(test)]
mod tests;
