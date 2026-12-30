//! Neutral fault kinds of the pure functions.
//!
//! The Python reference raises `ValueError`, `TypeError`, `IndexError` and `KeyError`; the conformance suite compares only the
//! neutral `kind` (`conformance/README.md`, "Errors"). Pure functions of the Rust port return [`Fault`] with the same kinds,
//! so a case that expects `out_of_range` can be checked without knowing a language's exception names.
//!
//! At an API boundary a fault is a defect in the caller's request: [`From<Fault> for Error`] maps the four request kinds to
//! `INVALID_REQUEST` and `Other` to `INTERNAL`.

use crate::error::{Error, ErrorCode};
use std::fmt;

/// Neutral kind of a failed pure function (the `kind` of a conformance `expected.error`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FaultKind {
    /// Right type, unacceptable value (Python `ValueError`).
    InvalidValue,
    /// Wrong type (Python `TypeError`).
    InvalidType,
    /// Index or offset outside the text (Python `IndexError`).
    OutOfRange,
    /// Required key absent (Python `KeyError`).
    MissingKey,
    /// A model answer the validators reject (Python `ValidationError`, which is a `ValueError` but is its own conformance kind).
    ValidationError,
    /// A refusal that carries a spec error code (the reference's `TksError`); the conformance `kind` is the code's wire name,
    /// e.g. `NOT_FOUND`.
    Code(ErrorCode),
    /// Anything else.
    Other,
}

impl FaultKind {
    /// The conformance wire name.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::InvalidValue => "invalid_value",
            Self::InvalidType => "invalid_type",
            Self::OutOfRange => "out_of_range",
            Self::MissingKey => "missing_key",
            Self::ValidationError => "validation_error",
            Self::Code(c) => c.as_str(),
            Self::Other => "other",
        }
    }
}

/// A failed pure function: a neutral kind plus a human message (the message is informational, never compared).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fault {
    pub kind: FaultKind,
    pub message: String,
}

impl Fault {
    #[must_use]
    pub fn new(kind: FaultKind, message: impl Into<String>) -> Self {
        Self {
            kind,
            message: message.into(),
        }
    }
    #[must_use]
    pub fn invalid_value(message: impl Into<String>) -> Self {
        Self::new(FaultKind::InvalidValue, message)
    }
    #[must_use]
    pub fn invalid_type(message: impl Into<String>) -> Self {
        Self::new(FaultKind::InvalidType, message)
    }
    #[must_use]
    pub fn out_of_range(message: impl Into<String>) -> Self {
        Self::new(FaultKind::OutOfRange, message)
    }
    #[must_use]
    pub fn missing_key(message: impl Into<String>) -> Self {
        Self::new(FaultKind::MissingKey, message)
    }
    #[must_use]
    pub fn validation_error(message: impl Into<String>) -> Self {
        Self::new(FaultKind::ValidationError, message)
    }
    /// A refusal with a spec error code (`TksError`).
    #[must_use]
    pub fn code(code: ErrorCode, message: impl Into<String>) -> Self {
        Self::new(FaultKind::Code(code), message)
    }
}

impl fmt::Display for Fault {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.kind.as_str(), self.message)
    }
}

impl std::error::Error for Fault {}

impl From<Fault> for Error {
    fn from(f: Fault) -> Self {
        let code = match f.kind {
            FaultKind::Code(c) => c,
            FaultKind::InvalidValue
            | FaultKind::InvalidType
            | FaultKind::OutOfRange
            | FaultKind::MissingKey
            | FaultKind::ValidationError => ErrorCode::InvalidRequest,
            FaultKind::Other => ErrorCode::Internal,
        };
        Error::new(code, f.message)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kinds_map_to_registry_codes() {
        let e: Error = Fault::out_of_range("offset 4 outside 0..3").into();
        assert_eq!(e.code, ErrorCode::InvalidRequest);
        let e: Error = Fault::new(FaultKind::Other, "boom").into();
        assert_eq!(e.code, ErrorCode::Internal);
        assert!(e.retryable);
    }

    #[test]
    fn wire_names_are_the_conformance_names() {
        let all = [
            (FaultKind::InvalidValue, "invalid_value"),
            (FaultKind::InvalidType, "invalid_type"),
            (FaultKind::OutOfRange, "out_of_range"),
            (FaultKind::MissingKey, "missing_key"),
            (FaultKind::Code(ErrorCode::NotFound), "NOT_FOUND"),
            (FaultKind::Other, "other"),
        ];
        for (k, s) in all {
            assert_eq!(k.as_str(), s);
        }
    }
}
