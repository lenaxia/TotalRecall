//! Errors of the review queue: a refused decision (`DecisionError`, the reference's exception) versus a store failure.

use serde_json::Value;
use std::fmt;

/// `Result` of the crate: store and engine failures are [`tks_core::Error`].
pub type Result<T> = std::result::Result<T, tks_core::Error>;

/// A decision that cannot be applied (the reference's `DecisionError`). Nothing was applied when one is returned.
#[derive(Debug, Clone, PartialEq)]
pub struct DecisionError {
    pub message: String,
    /// The conflict texts (JSON strings), empty for errors that are not conflicts.
    pub conflicts: Vec<Value>,
}

impl DecisionError {
    #[must_use]
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            conflicts: Vec::new(),
        }
    }

    #[must_use]
    pub fn with_conflicts(message: impl Into<String>, conflicts: Vec<String>) -> Self {
        Self {
            message: message.into(),
            conflicts: conflicts.into_iter().map(Value::String).collect(),
        }
    }
}

impl fmt::Display for DecisionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for DecisionError {}

/// What `decide` / `undo_*` return on failure.
#[derive(Debug, Clone, PartialEq)]
pub enum TriageError {
    /// The reference raised `DecisionError`: nothing was applied.
    Decision(DecisionError),
    /// The store (or the registry log) failed.
    Store(tks_core::Error),
}

impl fmt::Display for TriageError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Decision(d) => d.fmt(f),
            Self::Store(e) => write!(f, "{}: {}", e.code, e.message),
        }
    }
}

impl std::error::Error for TriageError {}

impl From<tks_core::Error> for TriageError {
    fn from(e: tks_core::Error) -> Self {
        Self::Store(e)
    }
}

impl From<DecisionError> for TriageError {
    fn from(e: DecisionError) -> Self {
        Self::Decision(e)
    }
}
