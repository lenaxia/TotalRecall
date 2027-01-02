//! `tks-agent`: Level 2 of TKS in Rust (port of `tks_agent/` and `tools/daily_pipeline.py`). It does the model work and the
//! orchestration around Level 1 and reaches Level 1 only through `tks-sdk` (in process or over HTTP), never the engine crates.
//!
//! * [`config`], [`transports`], [`answers`], [`runlog`], [`client`]: configuration, model access, JSON extraction, the run log
//! * [`drain`]: lease / ask / validate / submit / repair / release with N workers, budgets, the drain lock and crash resume
//! * [`pipeline`]: ingest -> plan -> drain -> reconcile -> apply -> report; the dry run; the review pack and its terminal loop
//! * [`pull`]: `next` / `answer` for an answerer that is not a long-lived session; [`add`]: one document, everything inferred
//! * [`daily`]: the unattended daily run (lock with stale takeover, run state and log, marks, digest, recall check)
//! * [`cli`]: `tks agent ...`, `tks daily ...`, `tks pull ...`

// Short names (`a`, `d`, `g`, `i`) mirror the reference's Python.
// Report lines are built like the reference's f-strings (`format_push_string`); the CLI's report and dispatch functions are one
// function each, as in the reference (`too_many_lines`).
#![allow(
    clippy::many_single_char_names,
    clippy::similar_names,
    clippy::format_push_string,
    clippy::too_many_lines
)]

pub mod add;
pub mod answers;
pub mod cli;
pub mod client;
pub mod config;
pub mod daily;
pub mod digest;
pub mod doc_args;
pub mod drain;
pub mod pipeline;
pub mod postpass;
pub mod pull;
pub mod pullcli;
pub mod redo;
pub mod runlog;
pub mod statefile;
pub mod transports;

#[cfg(test)]
mod class_add_id_race;
#[cfg(test)]
mod class_add_ingest;
#[cfg(test)]
mod class_answer_after_write;
#[cfg(test)]
mod class_ask_extract;
#[cfg(test)]
mod class_dg_c;
#[cfg(test)]
mod class_dp5;
#[cfg(test)]
mod class_drain_hint;
#[cfg(test)]
mod class_front_matter;
#[cfg(test)]
mod class_front_matter_forms;
#[cfg(test)]
mod class_ingest_walk;
#[cfg(test)]
mod class_kind_alias;
#[cfg(test)]
mod class_lease_docs;
#[cfg(test)]
mod class_pulled_kind;
#[cfg(test)]
mod class_redo;
#[cfg(test)]
mod class_review_replay;
#[cfg(test)]
mod class_rows_a4;
#[cfg(test)]
mod class_run_lock;
#[cfg(test)]
mod class_secrets_store;
#[cfg(test)]
mod class_sg3_finish;
#[cfg(test)]
mod class_undone_fix;
