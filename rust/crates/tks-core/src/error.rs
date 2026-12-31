//! Stable error codes (`spec/errors.json`, `spec_version` `1.0.0-draft.1`).
//!
//! The registry is written out by hand in one macro table so the enum, `as_str`, `http_status`, `retryable`,
//! `category` and `is_issue` cannot drift from each other. The unit test `registry_matches_errors_json` diffs the
//! table against `spec/errors.json` in both directions (code set, HTTP status, retryable, category, issue flag), so a
//! change to the spec file fails the build until this table is updated.

use serde::{Deserialize, Serialize};
use std::fmt;

/// `category` of an error code in `spec/errors.json`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Category {
    Request,
    Validation,
    Auth,
    State,
    Internal,
    Limits,
}

impl Category {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Request => "request",
            Self::Validation => "validation",
            Self::Auth => "auth",
            Self::State => "state",
            Self::Internal => "internal",
            Self::Limits => "limits",
        }
    }
}

macro_rules! error_codes {
    ($($variant:ident, $name:literal, $status:literal, $retry:literal, $cat:ident, $issue:literal;)+) => {
        /// Every stable code of the TKS error registry. Closed: adding a variant is a spec change.
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
        pub enum ErrorCode {
            $($variant,)+
        }

        impl ErrorCode {
            /// All codes in registry order.
            pub const ALL: &'static [ErrorCode] = &[$(ErrorCode::$variant,)+];

            /// The wire name, e.g. `"INVALID_REQUEST"`.
            #[must_use]
            pub const fn as_str(self) -> &'static str {
                match self { $(ErrorCode::$variant => $name,)+ }
            }

            /// HTTP status of the error envelope (`spec/errors.json`).
            #[must_use]
            pub const fn http_status(self) -> u16 {
                match self { $(ErrorCode::$variant => $status,)+ }
            }

            /// D26: the HTTP status an error envelope with this code is sent with: [`Self::http_status`], except an issue-only code
            /// (status 200 in the registry, `OWNER_UNVERIFIED` / `DUPLICATE_ITEM` / `UNKNOWN_KEYS`), which is never an envelope
            /// code and would otherwise be sent as a success: 422, as every other validation issue.
            #[must_use]
            pub const fn envelope_status(self) -> u16 {
                let s = self.http_status();
                if s < 400 { 422 } else { s }
            }

            /// Whether a client may retry the same request (idempotency key reused).
            #[must_use]
            pub const fn retryable(self) -> bool {
                match self { $(ErrorCode::$variant => $retry,)+ }
            }

            #[must_use]
            pub const fn category(self) -> Category {
                match self { $(ErrorCode::$variant => Category::$cat,)+ }
            }

            /// `true` when the code is also a valid `ValidationIssue.code`.
            #[must_use]
            pub const fn is_issue(self) -> bool {
                match self { $(ErrorCode::$variant => $issue,)+ }
            }

            /// Parse a wire name; `None` for an unknown code (never guessed).
            #[must_use]
            pub fn parse(s: &str) -> Option<Self> {
                match s { $($name => Some(ErrorCode::$variant),)+ _ => None }
            }
        }
    };
}

error_codes! {
    InvalidRequest, "INVALID_REQUEST", 400, false, Request, false;
    ValidationFailed, "VALIDATION_FAILED", 422, false, Validation, false;
    Unauthenticated, "UNAUTHENTICATED", 401, false, Auth, false;
    Forbidden, "FORBIDDEN", 403, false, Auth, false;
    ReadOnly, "READ_ONLY", 403, false, State, false;
    NotFound, "NOT_FOUND", 404, false, Request, false;
    WorkspaceExists, "WORKSPACE_EXISTS", 409, false, State, false;
    WorkspaceLocked, "WORKSPACE_LOCKED", 423, true, State, false;
    IdempotencyMismatch, "IDEMPOTENCY_MISMATCH", 409, false, Request, false;
    SchemaTooNew, "SCHEMA_TOO_NEW", 409, false, State, false;
    MigrationRequired, "MIGRATION_REQUIRED", 409, false, State, false;
    MigrationFailed, "MIGRATION_FAILED", 500, false, Internal, false;
    UnsupportedBackend, "UNSUPPORTED_BACKEND", 400, false, Request, false;
    InvalidPolicy, "INVALID_POLICY", 422, false, Validation, false;
    TooLarge, "TOO_LARGE", 413, false, Limits, false;
    RateLimited, "RATE_LIMITED", 429, true, Limits, false;
    Unsupported, "UNSUPPORTED", 501, false, Request, false;
    PrivacyBlocked, "PRIVACY_BLOCKED", 403, false, State, false;
    SourceUnavailable, "SOURCE_UNAVAILABLE", 503, true, State, false;
    LeaseExpired, "LEASE_EXPIRED", 409, false, State, false;
    LeaseMismatch, "LEASE_MISMATCH", 409, false, State, false;
    WorkItemState, "WORK_ITEM_STATE", 409, false, State, false;
    StepMismatch, "STEP_MISMATCH", 409, false, State, false;
    StepTokenMismatch, "STEP_TOKEN_MISMATCH", 409, false, State, false;
    ReviewerNotIndependent, "REVIEWER_NOT_INDEPENDENT", 409, false, State, false;
    DocumentTextConflict, "DOCUMENT_TEXT_CONFLICT", 409, false, State, false;
    DocumentKeyConflict, "DOCUMENT_KEY_CONFLICT", 409, false, State, false;
    WorkerLimit, "WORKER_LIMIT", 429, true, Limits, false;
    EntityExists, "ENTITY_EXISTS", 409, false, State, false;
    SlugTaken, "SLUG_TAKEN", 409, false, State, false;
    DecisionConflict, "DECISION_CONFLICT", 409, false, State, false;
    AgentAnswerRejected, "AGENT_ANSWER_REJECTED", 403, false, State, false;
    UndoBlocked, "UNDO_BLOCKED", 409, false, State, false;
    AlreadyReverted, "ALREADY_REVERTED", 409, false, State, false;
    AlreadyDismissed, "ALREADY_DISMISSED", 409, false, State, false;
    NotDismissed, "NOT_DISMISSED", 409, false, State, false;
    BadDate, "BAD_DATE", 422, false, Validation, false;
    ImportRejected, "IMPORT_REJECTED", 422, false, Validation, false;
    NotEmpty, "NOT_EMPTY", 409, false, State, false;
    Internal, "INTERNAL", 500, true, Internal, false;
    SchemaViolation, "SCHEMA_VIOLATION", 422, false, Validation, true;
    JsonParse, "JSON_PARSE", 422, false, Validation, true;
    BadType, "BAD_TYPE", 422, false, Validation, true;
    QuoteNotVerbatim, "QUOTE_NOT_VERBATIM", 422, false, Validation, true;
    UnknownPredicate, "UNKNOWN_PREDICATE", 422, false, Validation, true;
    BadEnumValue, "BAD_ENUM_VALUE", 422, false, Validation, true;
    BadQualifier, "BAD_QUALIFIER", 422, false, Validation, true;
    EndpointTypeConflict, "ENDPOINT_TYPE_CONFLICT", 422, false, Validation, true;
    EntityIdMismatch, "ENTITY_ID_MISMATCH", 422, false, Validation, true;
    DateUnresolvable, "DATE_UNRESOLVABLE", 422, false, Validation, true;
    TimeRequiresDate, "TIME_REQUIRES_DATE", 422, false, Validation, true;
    RetractsNotMulti, "RETRACTS_NOT_MULTI", 422, false, Validation, true;
    StatusValueInvalid, "STATUS_VALUE_INVALID", 422, false, Validation, true;
    NoiseSurface, "NOISE_SURFACE", 422, false, Validation, true;
    TableRowsUncovered, "TABLE_ROWS_UNCOVERED", 422, false, Validation, true;
    CoverageProofMismatch, "COVERAGE_PROOF_MISMATCH", 422, false, Validation, true;
    TermDefinitionMissing, "TERM_DEFINITION_MISSING", 422, false, Validation, true;
    ExpansionNotInText, "EXPANSION_NOT_IN_TEXT", 422, false, Validation, true;
    ChunkLabelUnknown, "CHUNK_LABEL_UNKNOWN", 422, false, Validation, true;
    RangeInvalid, "RANGE_INVALID", 422, false, Validation, true;
    DerivedFromUnknown, "DERIVED_FROM_UNKNOWN", 422, false, Validation, true;
    ScoreRange, "SCORE_RANGE", 422, false, Validation, true;
    EmptyObject, "EMPTY_OBJECT", 422, false, Validation, true;
    EmptyAnswer, "EMPTY_ANSWER", 422, false, Validation, true;
    OwnerUnverified, "OWNER_UNVERIFIED", 200, false, Validation, true;
    DuplicateItem, "DUPLICATE_ITEM", 200, false, Validation, true;
    UnknownKeys, "UNKNOWN_KEYS", 200, false, Validation, true;
}

impl fmt::Display for ErrorCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl Serialize for ErrorCode {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for ErrorCode {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let s = String::deserialize(d)?;
        Self::parse(&s).ok_or_else(|| serde::de::Error::custom(format!("unknown error code {s:?}")))
    }
}

/// Severity of a [`ValidationIssue`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Severity {
    Error,
    Warning,
}

/// `FixHint.action`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FixAction {
    Replace,
    Remove,
    Add,
    Choose,
    Requote,
    RetryLater,
    None,
}

/// `FixHint.json`: machine-readable instruction attached to every issue.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FixHint {
    pub action: FixAction,
    pub allowed_values: Option<Vec<String>>,
    pub suggested_value: Option<String>,
    pub instruction: String,
}

/// `ValidationIssue.json`. Its `code` must be an [`ErrorCode`] with `is_issue()`; use [`ValidationIssue::new`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ValidationIssue {
    pub path: String,
    pub code: ErrorCode,
    pub severity: Severity,
    pub message: String,
    pub fix: FixHint,
}

impl ValidationIssue {
    /// Build an error-severity issue. Returns `None` when `code` is not allowed as an issue code.
    #[must_use]
    pub fn new(
        path: impl Into<String>,
        code: ErrorCode,
        message: impl Into<String>,
        fix: FixHint,
    ) -> Option<Self> {
        code.is_issue().then(|| Self {
            path: path.into(),
            code,
            severity: Severity::Error,
            message: message.into(),
            fix,
        })
    }
}

/// The error envelope body (`Error.json`): what every surface returns for a failed call.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Error {
    pub code: ErrorCode,
    pub message: String,
    pub retryable: bool,
    pub retry_after_seconds: Option<u32>,
    pub issues: Vec<ValidationIssue>,
    pub docs: Option<String>,
    /// `ErrorDetails.json` is added with the work-item crate (M6); until then details travel as opaque JSON.
    pub details: Option<serde_json::Value>,
}

impl Error {
    /// An error with the registry's default `retryable` flag and no issues.
    #[must_use]
    pub fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            retryable: code.retryable(),
            retry_after_seconds: None,
            issues: Vec::new(),
            docs: None,
            details: None,
        }
    }

    #[must_use]
    pub const fn http_status(&self) -> u16 {
        self.code.envelope_status()
    }
}

/// `Error::new(ErrorCode::Internal, msg)` (the one copy of the crates' `internal`, simp-e SE-3).
#[must_use]
pub fn internal(msg: impl Into<String>) -> Error {
    Error::new(ErrorCode::Internal, msg)
}

/// An error with `details` (the one copy of the crates' `err(code, msg, details)`, simp-e SE-3).
#[must_use]
pub fn with_details(code: ErrorCode, msg: impl Into<String>, details: serde_json::Value) -> Error {
    let mut e = Error::new(code, msg);
    e.details = Some(details);
    e
}

/// `INTERNAL` `"<what>: <io error kind>"` (the one copy of the crates' `io_err`, simp-e SE-3).
#[must_use]
pub fn io_err(what: &str, e: &std::io::Error) -> Error {
    Error::new(ErrorCode::Internal, format!("{what}: {}", e.kind()))
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.code, self.message)
    }
}

impl std::error::Error for Error {}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    const ERRORS_JSON: &str = include_str!("../../../../spec/errors.json");

    #[test]
    fn registry_matches_errors_json() {
        let doc: serde_json::Value = serde_json::from_str(ERRORS_JSON).unwrap();
        let mut spec: BTreeMap<String, &serde_json::Value> = BTreeMap::new();
        for e in doc["errors"].as_array().unwrap() {
            spec.insert(e["code"].as_str().unwrap().to_string(), e);
        }
        // no duplicates in the spec file
        assert_eq!(
            spec.len(),
            doc["errors"].as_array().unwrap().len(),
            "duplicate code in errors.json"
        );
        // both directions: the same code set
        let ours: Vec<&str> = ErrorCode::ALL.iter().map(|c| c.as_str()).collect();
        let mut missing_here: Vec<&String> = spec.keys().filter(|k| !ours.contains(&k.as_str())).collect();
        missing_here.sort();
        assert!(
            missing_here.is_empty(),
            "codes in errors.json but not in ErrorCode: {missing_here:?}"
        );
        let extra_here: Vec<&&str> = ours.iter().filter(|k| !spec.contains_key(**k)).collect();
        assert!(
            extra_here.is_empty(),
            "codes in ErrorCode but not in errors.json: {extra_here:?}"
        );
        // every attribute
        for code in ErrorCode::ALL {
            let e = spec[code.as_str()];
            assert_eq!(
                u64::from(code.http_status()),
                e["http_status"].as_u64().unwrap(),
                "{code} http_status"
            );
            assert_eq!(
                code.retryable(),
                e["retryable"].as_bool().unwrap(),
                "{code} retryable"
            );
            assert_eq!(
                code.category().as_str(),
                e["category"].as_str().unwrap(),
                "{code} category"
            );
            assert_eq!(code.is_issue(), e["issue"].as_bool().unwrap(), "{code} issue");
            assert_eq!(ErrorCode::parse(code.as_str()), Some(*code));
        }
    }

    #[test]
    fn spec_version_is_the_one_this_table_was_written_for() {
        let doc: serde_json::Value = serde_json::from_str(ERRORS_JSON).unwrap();
        assert_eq!(doc["spec_version"], "1.0.0-draft.1");
    }

    #[test]
    fn issue_codes_gate_validation_issues() {
        let fix = FixHint {
            action: FixAction::None,
            allowed_values: None,
            suggested_value: None,
            instruction: "x".into(),
        };
        assert!(ValidationIssue::new("/a", ErrorCode::SchemaViolation, "m", fix.clone()).is_some());
        assert!(ValidationIssue::new("/a", ErrorCode::NotFound, "m", fix).is_none());
    }

    #[test]
    fn envelope_round_trips_and_is_closed() {
        let e = Error::new(ErrorCode::WorkspaceLocked, "locked");
        assert!(e.retryable);
        assert_eq!(e.http_status(), 423);
        let j = serde_json::to_value(&e).unwrap();
        assert_eq!(j["code"], "WORKSPACE_LOCKED");
        assert_eq!(serde_json::from_value::<Error>(j.clone()).unwrap(), e);
        let mut bad = j;
        bad["surprise"] = serde_json::json!(1);
        assert!(serde_json::from_value::<Error>(bad).is_err());
        assert!(serde_json::from_value::<ErrorCode>(serde_json::json!("NOPE")).is_err());
    }
}
