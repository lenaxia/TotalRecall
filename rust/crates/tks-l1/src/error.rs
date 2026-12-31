//! The spec error envelope (`tks/l1_ops.py` `OpError`, `envelope`, `error_of`).

use serde_json::{Map, Value, json};
use tks_core::{Error, ErrorCode};
use tks_engine::facade::FacadeError;

/// A failed operation: a code of the registry, a message, the optional `details` object and `issues`.
#[derive(Debug, Clone, PartialEq)]
pub struct OpError {
    pub code: ErrorCode,
    pub message: String,
    pub details: Map<String, Value>,
    pub issues: Vec<Value>,
    pub retry_after_seconds: Option<i64>,
}

impl OpError {
    /// D26: an envelope code is a 4xx/5xx code; an issue-only code (`OWNER_UNVERIFIED`, `DUPLICATE_ITEM`, `UNKNOWN_KEYS`: HTTP 200 in
    /// the registry) never travels as an envelope ([`ErrorCode::envelope_status`] gives it 422 if one ever does).
    #[must_use]
    pub fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        debug_assert!(
            code.http_status() >= 400,
            "{code} is an issue code, not an envelope code"
        );
        Self {
            code,
            message: message.into(),
            details: Map::new(),
            issues: Vec::new(),
            retry_after_seconds: None,
        }
    }

    /// `_bad`: `INVALID_REQUEST` with the offending `path` in the details.
    #[must_use]
    pub fn bad(message: impl Into<String>, path: &str) -> Self {
        let mut e = Self::new(ErrorCode::InvalidRequest, message);
        if !path.is_empty() {
            e.details.insert("path".into(), json!(path));
        }
        e
    }

    #[must_use]
    pub fn with_detail(mut self, key: &str, value: Value) -> Self {
        self.details.insert(key.into(), value);
        self
    }

    #[must_use]
    pub fn http_status(&self) -> u16 {
        self.code.envelope_status()
    }

    #[must_use]
    pub fn retryable(&self) -> bool {
        self.code.retryable()
    }

    /// The spec `Error` object: every property present, absent knowledge is null.
    #[must_use]
    pub fn envelope(&self) -> Value {
        let message: String = if self.message.is_empty() {
            self.code.as_str().to_string()
        } else {
            self.message.chars().take(500).collect()
        };
        json!({
            "code": self.code.as_str(),
            "message": message,
            "retryable": self.retryable(),
            "retry_after_seconds": self.retry_after_seconds,
            "issues": self.issues,
            "docs": Value::Null,
            "details": if self.details.is_empty() { Value::Null } else { Value::Object(self.details.clone()) },
        })
    }
}

impl std::fmt::Display for OpError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.code, self.message)
    }
}

impl std::error::Error for OpError {}

impl From<Error> for OpError {
    fn from(e: Error) -> Self {
        debug_assert!(
            e.code.http_status() >= 400,
            "{} is an issue code, not an envelope code",
            e.code
        );
        let details = match e.details {
            Some(Value::Object(m)) => m,
            _ => Map::new(),
        };
        Self {
            code: e.code,
            message: e.message,
            details,
            issues: e
                .issues
                .iter()
                .filter_map(|i| serde_json::to_value(i).ok())
                .collect(),
            retry_after_seconds: e.retry_after_seconds.map(i64::from),
        }
    }
}

/// The scenario `kind` of a facade failure -> the wire code (`tests/tks_agent_scenarios.py` `KIND_OF_CODE`, plus the stable codes the
/// facade already uses as its kind).
impl From<FacadeError> for OpError {
    fn from(e: FacadeError) -> Self {
        let code = match e.kind.as_str() {
            "validation_error" | "invalid_value" | "missing_key" | "invalid_type" | "contract_error"
            | "decision_error" => ErrorCode::InvalidRequest,
            "read_only" => ErrorCode::ReadOnly,
            "unsupported" => ErrorCode::Unsupported,
            other => ErrorCode::parse(other).unwrap_or(ErrorCode::Internal),
        };
        // D26: the message is the facade's own text (the reference's Python exception class prefixes are gone)
        let message = if code == ErrorCode::Internal {
            format!("unexpected {}", e.kind)
        } else {
            e.message
        };
        let mut err = Self::new(code, message);
        if code == ErrorCode::IdempotencyMismatch {
            // the store raises it with `{operation, idempotency_key}`; the facade error keeps only the text
            // `idempotency_key 'K' was used with a different OP request`
            let parts = mismatch_parts(&err.message).map(|(k, o)| (k.to_string(), o.to_string()));
            if let Some((key, op)) = parts {
                err = err
                    .with_detail("operation", json!(op))
                    .with_detail("idempotency_key", json!(key));
            }
        }
        err
    }
}

/// `idempotency_key 'K' was used with a different OP request` -> (K, OP). Keys are `[A-Za-z0-9._:-]`, so the repr is the plain text.
fn mismatch_parts(message: &str) -> Option<(&str, &str)> {
    let rest = message.strip_prefix("idempotency_key '")?;
    let (key, rest) = rest.split_once("' was used with a different ")?;
    let op = rest.strip_suffix(" request")?;
    Some((key, op))
}
