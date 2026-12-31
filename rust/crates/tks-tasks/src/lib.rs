//! `tks-tasks`: the work-item protocol (`tks/tasks.py`) and the part of the multi-pass state machine (`tks/passes.py`,
//! `passes_independent.py`, `passes_terms.py`, `passes_config.py`) that it drives.
//!
//! * [`tasks::Tasks`]: `plan`, `next`, `heartbeat`, `release`, `requeue`, `submit`, `get`, `status` over a [`tks_store::Store`], a
//!   [`tks_workspace::Workspace`] and its clock;
//! * [`facade`]: the keyed (idempotent) forms with the spec `receipt`, as `tks.api.TKS.tasks_*`;
//! * [`session`]: one document's passes state (`chunks.json`, `pass1.json`, `pass2/<chunk>.json`, ...), its next step and step token;
//! * [`validate`], [`submit`], [`terms`]: the validators of the answers and the submit procedure;
//! * [`guide`]: `guide_version`; [`prompt`]: the step prompts (byte for byte the reference's); [`json`]: the state files' atomic JSON.
//! * [`prune`]: retention of `work_item_responses` (`retention.keep_responses_days`, sources-prune RS-1).
//!
//! Time is an input (the workspace clock). Nothing here reads the environment.

#![allow(clippy::many_single_char_names)] // short-lived accessors over JSON rows, as in the reference

pub mod adapt;
pub mod config;
pub mod definitions;
pub mod docstate;
pub mod facade;
pub mod guide;
pub mod identity;
pub mod json;
pub mod links;
pub mod plan;
pub mod prompt;
mod prompt_compact;
mod prompt_text;
pub mod prune;
pub mod redo;
pub mod relations;
pub mod review;
pub mod session;
pub mod status;
pub mod submit;
pub mod tasks;
pub mod terms;
pub mod util;
pub mod validate;

pub use config::PassConfig;
pub use facade::{TasksFacade, task_op};
pub use session::{Env, Session, Step};
pub use tasks::Tasks;

#[cfg(test)]
mod class_data_rule;
#[cfg(test)]
mod class_links_hr;
#[cfg(test)]
mod class_wp07;
#[cfg(test)]
mod prompt_tests;
#[cfg(test)]
mod tests;
