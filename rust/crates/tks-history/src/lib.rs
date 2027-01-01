//! Change over time and the views a manager opens, over the read side of `tks-engine` (port of `tks/history.py`, `tks/docdiff.py`,
//! `tks/entity_view.py`, `tks/mentions.py`, `tks/graph.py`). Read-only: every answer is computed from stored rows when it is asked.
//!
//! Operation entry points take the retriever of the request and the operation's arguments: [`facts_history`].

// the text views are transcriptions of the reference's f-strings, appended piece by piece as it does
#![allow(clippy::format_push_string)]
// binding names follow the reference's (`res`, `refs`, `rows`, `rws`, `p`, `q`, `s`, `t`): a transcription is diffed against it
#![allow(clippy::similar_names, clippy::many_single_char_names)]

pub mod ask;
#[cfg(test)]
mod class_tests;
#[cfg(test)]
mod class_wp18;
pub mod docdiff;
pub mod entity;
pub mod graph;
pub mod mention;
pub mod rows;
pub mod slot;
pub mod surface;
pub mod text;
pub mod timeline;
pub mod util;
pub mod views;

pub use ask::facts_ask;
pub use docdiff::{documents_diff, format_revision_page, revision_page};
pub use entity::{entities_get, entities_search};
pub use graph::{format_neighbourhood, format_path, graph_export, graph_neighbourhood, graph_path};
pub use text::{format_entity, format_entity_search, format_surface, format_timeline};
pub use timeline::facts_timeline;
/// The pure rules this crate reads (`tks/items.py`, `tks/date_clause.py`), for callers that link only this crate.
pub use tks_dates::items;
pub use views::{facts_history, format_history};

/// Register package a's read-cache refreshers with `tks_incremental` (the reference's `refresh_read_caches` after a write, RD-10):
/// the search index and the mention layer of the written store are built and written to `<corpus_out>/cache`, so the first read of
/// any process after the write loads them instead of building them. Idempotent; call once per process that writes.
pub fn register_refreshers() {
    tks_incremental::register_refresh(refresh);
}

/// The refreshers [`register_refreshers`] registers, run once on `store`: the search index and the mention layer written to its
/// cache directory (also what `tks restore` rebuilds, CA-2).
pub fn refresh(store: &dyn tks_store::Store) {
    tks_engine::read::refresh_index(store);
    mention::refresh(store);
}
