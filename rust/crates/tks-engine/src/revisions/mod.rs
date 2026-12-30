//! Document revisions (`tks/revisions.py`, `docs/DOCUMENT_REVISIONS.md`): identity, ingest of a changed text, the chunk diff and the reuse of
//! answers, row provenance and the batch payloads of a revised document.
//!
//! Everything here is additive: a document with ONE revision is never touched (no key in its manifest entry, rows or state directory), and no
//! function below changes a result for it.
//!
//! This is a module of `tks-engine` and not a crate of its own: every consumer (the apply commands, the retrieval, the seed, the facade, the
//! work-item layer, the passes driver, `tks-l1`) already depends on the engine, and the module needs the engine's own pieces (the manifest and
//! document readers, the retrieval rows). A crate below the engine would have to copy them, a crate above it
//! could not be used by the apply commands and the retrieval.
//!
//! * [`hash`]: `text_sha256`, `raw_sha256`, `new_doc_id`;
//! * [`diff`]: `chunk_keys`, `diff_chunks` (with the `difflib` ratio of `tks-candidates`), `map_offset`;
//! * [`docs`]: manifest and archive paths, the `documents` / `document_revisions` rows, `backfill`;
//! * [`state`]: the per-revision pass state (`r<N>/`), `seed_state`, the reuse files, the relations helpers;
//! * [`put`]: `put_document` (one transaction, files undone on failure);
//! * [`rows`]: `tag_row`, `refresh_withdrawn`, [`rows::RevisionView`];
//! * [`payload`]: `tag_items`, `union_payload`, `split_for_apply`.

pub mod diff;
pub mod docs;
pub mod hash;
pub mod payload;
pub mod put;
pub mod rows;
pub mod state;
pub mod statejson;

pub use diff::{ChunkKey, ChunkSpan, Diff, MapEntry, chunk_keys, diff_chunks, map_offset};
pub use docs::{
    anchor_of, archive_path, backfill, backfill_in, chunk_counts, chunk_list, current_revision, doc_by_key,
    doc_row, list_revisions, manifest_path, meta_revision, read_manifest, revision_row, revision_text,
    state_dir, write_manifest,
};
pub use hash::{new_doc_id, raw_sha256, text_sha256};
pub use payload::{origin_chain, split_for_apply, tag_items, union_payload};
pub use put::{PutArgs, PutResult, put_document};
pub use rows::{RevisionView, refresh_withdrawn, tag_row};
pub use state::{Seeded, dir_of, relations_chunk_ids, relations_missing_reused, reused_chunks};

use tks_core::Error;

pub(crate) type Result<T> = std::result::Result<T, Error>;

pub(crate) use tks_core::error::internal;

/// The revision of a manifest entry (`revision` key: an integer >= 1; anything else is 1).
pub(crate) fn json_revision(v: Option<&serde_json::Value>) -> i64 {
    v.and_then(serde_json::Value::as_i64)
        .filter(|r| *r >= 1)
        .unwrap_or(1)
}

/// Stages whose answers an unchanged chunk carries over.
/// links: `tks.passes_links` (graph); an unchanged chunk keeps its answer.
pub const STAGES: [&str; 4] = ["pass2", "pass3", "relations", "links"];
/// XF-6: the previous revision's pass 1, kept beside a revision whose first reader is asked again.
pub const REUSED_PASS1: &str = "pass1.reused.json";
/// Own-text ratio at which a leftover chunk pair is `changed` rather than `new` + `removed`.
pub const SIMILAR: f64 = 0.5;
/// File name of the revision pointer next to the revision directories.
pub const POINTER: &str = "revision.json";
/// The kinds of row a revision can own.
pub const ROW_KINDS: [&str; 3] = ["fact", "staged", "commitment"];

#[cfg(test)]
mod class_wp06;
#[cfg(test)]
mod tests;
