//! `tks-triage`: the review queue (port of `tks/triage.py`).
//!
//! Layout:
//! * `text`: the pure helpers (`slugify`, `canon_type`, `key_of`, `cid_of`, `parse_answer`, `answer_text`, `format_counts`,
//!   `attach_external`, `parse_markdown`, `pack_text`, `type_letters`);
//! * `error`: `DecisionError`, `TriageError`, `Result`;
//! * `util`: `now_iso`, `unique_id`, `actor`, registry-log lines;
//! * `state`: `State`, `Group`, `analyze` (pool -> groups -> impact), kinds, people;
//! * `evidence`: `pick_evidence`, `suggest`; `queue`: `format_group`, `queue_report`, `stats_report`, payoff;
//! * `decide`: `decide`, `undo_audit`, `undo_last`, `append_log_event`, `insert_audit`;
//! * `promote`: `promote` (`extract.cmd_promote`), `post_apply`, `rebind_commitments`, `counts`;
//! * `bulk`: the markdown review file and the question packs; `review`: the interactive loop over a `BufRead` and a `Write`;
//! * `docs`: the source-document loader of a corpus manifest. (The lookup view over configured sources went with the sources, SP-2.)
//!
//! The reference resolves the workspace of a store (`W.of(store)`); a Rust `Store` has none, so the registry-log directory is an
//! explicit `log_dir` argument (`Some(&ws.corpus_dir)` for the workspace default).

pub mod autoclose;
pub mod backlog;
pub mod bulk;
pub mod decide;
pub mod docs;
pub mod error;
pub mod evidence;
pub mod people;
pub mod promote;
pub mod promote_gate;
pub mod queue;
pub mod review;
pub mod state;
pub mod text;
pub mod util;

#[cfg(test)]
mod d39_class_tests;
#[cfg(test)]
mod recheck_class_tests;
#[cfg(test)]
mod sg3_class_tests;
#[cfg(test)]
mod sg3_undo_class_tests;
#[cfg(test)]
mod tests;

pub use decide::{
    DecideOpts, append_log_event, audit_id_for, decide, decide_deferred, finish_deferred, insert_audit,
    undo_audit, undo_audit_unlogged, undo_audit_with_reason, undo_last,
};
pub use docs::manifest_loader;
pub use error::{DecisionError, Result, TriageError};
pub use promote::{
    PromoteCounts, counts, gate_for, post_apply, post_apply_in, promote, promote_in, rebind_commitments,
    rebind_commitments_in,
};
pub use state::{
    AnalyzeOpts, DocLoader, Group, KINDS, PersonEntry, PersonInfo, Pool, PoolEntry, Quote, State, Sugg,
    analyze, filter_groups, kind_of, person_candidates, person_info, person_pool, set_default_doc_loader,
};
pub use text::{canon_type, cid_of, distinct, key_of, slugify};
pub use util::{actor, collapse, log_lines, now_iso, pin_clock, process_id, revert_log_lines, unique_id};
