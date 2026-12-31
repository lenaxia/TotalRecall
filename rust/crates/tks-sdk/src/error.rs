//! The spec `Error` object as a Rust type (`spec/schemas/Error.json`, codes of `spec/errors.json`).

use serde_json::{Value, json};
use tks_core::ErrorCode;
use tks_l1::OpError;

/// The code of a failure below the contract (connection refused, timeout, a body that is not JSON). It is not in `spec/errors.json`:
/// the operation never ran (or its outcome is unknown), so the caller retries with the SAME idempotency key.
pub const TRANSPORT: &str = "TRANSPORT";

/// A failed call: the spec `Error` (code, message, retryable, `retry_after_seconds`, issues, docs, details), plus the HTTP status when
/// the failure came over the wire.
#[derive(Debug, Clone, PartialEq)]
pub struct TksError {
    /// a code of `spec/errors.json`, or [`TRANSPORT`]
    pub code: String,
    pub message: String,
    pub retryable: bool,
    pub retry_after_seconds: Option<i64>,
    /// `ValidationIssue` objects, each with its fix hint
    pub issues: Vec<Value>,
    pub docs: Option<String>,
    pub details: Option<Value>,
    /// the status the server answered with (`None` for a failure in this process)
    pub http_status: Option<u16>,
}

impl TksError {
    /// A failure with a registry code; `retryable` comes from the registry.
    #[must_use]
    pub fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        Self {
            code: code.as_str().to_string(),
            message: message.into(),
            retryable: code.retryable(),
            retry_after_seconds: None,
            issues: Vec::new(),
            docs: None,
            details: None,
            http_status: None,
        }
    }

    /// A [`TRANSPORT`] failure (always retryable).
    #[must_use]
    pub fn transport(message: impl Into<String>) -> Self {
        Self {
            code: TRANSPORT.to_string(),
            message: message.into(),
            retryable: true,
            retry_after_seconds: None,
            issues: Vec::new(),
            docs: None,
            details: None,
            http_status: None,
        }
    }

    /// The registry code, `None` for [`TRANSPORT`] or a code this build does not know.
    #[must_use]
    pub fn error_code(&self) -> Option<ErrorCode> {
        ErrorCode::parse(&self.code)
    }

    /// The HTTP status of the code (`spec/errors.json`; an issue-only code is 422, D26); 500 for a code that is not in the registry.
    #[must_use]
    pub fn status(&self) -> u16 {
        self.error_code().map_or(500, ErrorCode::envelope_status)
    }

    /// An `Error` object read off the wire. Missing properties default (the spec says a response always has them).
    #[must_use]
    pub fn from_envelope(env: &Value, http_status: Option<u16>) -> Self {
        let s = |k: &str| env.get(k).and_then(Value::as_str).map(str::to_string);
        Self {
            code: s("code").unwrap_or_else(|| "INTERNAL".to_string()),
            message: s("message").unwrap_or_default(),
            retryable: env.get("retryable").and_then(Value::as_bool).unwrap_or(false),
            retry_after_seconds: env.get("retry_after_seconds").and_then(Value::as_i64),
            issues: env
                .get("issues")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default(),
            docs: s("docs"),
            details: env.get("details").filter(|d| !d.is_null()).cloned(),
            http_status,
        }
    }

    /// The spec `Error` object: all seven properties, absent knowledge is `null`; the message is cut at 500 characters.
    #[must_use]
    pub fn envelope(&self) -> Value {
        let message: String = if self.message.is_empty() {
            self.code.clone()
        } else {
            self.message.chars().take(500).collect()
        };
        json!({
            "code": self.code,
            "message": message,
            "retryable": self.retryable,
            "retry_after_seconds": self.retry_after_seconds,
            "issues": self.issues,
            "docs": self.docs,
            "details": self.details,
        })
    }
}

impl std::fmt::Display for TksError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.message.is_empty() {
            write!(f, "{}", self.code)
        } else {
            write!(f, "{}: {}", self.code, self.message)
        }
    }
}

impl std::error::Error for TksError {}

impl From<OpError> for TksError {
    fn from(e: OpError) -> Self {
        let envelope = e.envelope();
        let mut t = Self::from_envelope(&envelope, None);
        // the envelope truncates the message; keep the full text for in-process callers
        t.message = e.message;
        t
    }
}

impl From<tks_core::Error> for TksError {
    fn from(e: tks_core::Error) -> Self {
        OpError::from(e).into()
    }
}

impl From<tks_engine::facade::FacadeError> for TksError {
    fn from(e: tks_engine::facade::FacadeError) -> Self {
        OpError::from(e).into()
    }
}
