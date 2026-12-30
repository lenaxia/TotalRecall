//! `tks-core`: types shared by every TKS crate (M0).
//!
//! * [`error`]: the stable error registry of `spec/errors.json` and the `Error` envelope.
//! * [`fault`]: the neutral fault kinds of pure functions (what the conformance suite compares).
//!
//! * [`fsio`]: the atomic file replace and the file signatures every writer of derived files shares (its only I/O).
//!
//! * [`json`]: JSON text to a `Value` through one shared parser.
//! * [`sort`]: stable sorts compiled once ([`SortDyn`]).
//!
//! No clock, no environment; no I/O outside [`fsio`].

pub mod cli;
pub mod error;
pub mod failpoint;
pub mod fault;
pub mod fsio;
pub mod ids;
pub mod json;
pub mod numeric;
pub mod pyjson;
pub mod pyval;
pub mod sort;

pub use error::{Category, Error, ErrorCode, FixAction, FixHint, Severity, ValidationIssue};
pub use fault::{Fault, FaultKind};
pub use sort::{CollectBTree, SortDyn};
