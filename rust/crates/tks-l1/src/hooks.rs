//! The process-wide registrations the engine cannot make itself (it sits below the packages that implement them), made once by every
//! process that serves the dispatcher (`register`, from `call_on`): the ingest hook (flagged, reversible auto-promotion after the last write
//! of an ingest), the provenance function (which rows an automatic decision touched; without it a database that holds automatic decisions
//! is refused), and the commitment hooks of package b (addressees, the correction sidecar), and package a's read-cache refreshers.

use tks_core::Error;
use tks_engine::IngestHook;
use tks_store::Store;
use tks_workspace::Workspace;

struct AutoHook;

impl IngestHook for AutoHook {
    fn after_ingest(
        &self,
        store: &dyn Store,
        ws: &Workspace,
        doc_ids: Option<&[String]>,
    ) -> Result<(), Error> {
        tks_autopromote::run::after_ingest(store, ws, doc_ids, None).map(|_| ())
    }
}

fn provenance(store: &dyn Store) -> tks_store::Result<tks_engine::read::Provenance> {
    let m = tks_autopromote::review::provenance_maps(store)?;
    Ok(tks_engine::read::Provenance {
        facts: m.facts,
        records: m.records,
        entities: m.entities,
    })
}

/// Register every hook once per process (the first registration stays; calling again is harmless).
pub fn install() {
    static DONE: std::sync::Once = std::sync::Once::new();
    DONE.call_once(|| {
        let _ = tks_engine::set_ingest_hook(Box::new(AutoHook));
        let _ = tks_engine::read::set_provenance_fn(provenance);
        let _ = tks_commitment_fix::register_hooks();
        // the read-cache refreshers (search index, mentions) the dispatcher runs after a write (`refresh_read_caches`, RD-10)
        tks_history::register_refreshers();
    });
}
