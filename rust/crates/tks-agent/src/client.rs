//! The Level-1 contract as Level 2 sees it: [`L1::call`]`(operation, args) -> result | TksError`, over `tks-sdk` (the in-process
//! `Tks` facade or the HTTP `Client`; both implement `tks_sdk::Api`, so every typed `tks_sdk::Ops` method works on them too). Level 2
//! sends the untyped JSON request so the request bytes, and the idempotency keys derived from them, are the reference's.

use serde_json::Value;
use tks_sdk::{Api, TksError};

/// A Level-1 handle: the API and its kind (`inprocess` | `http`, reported in a run's report).
pub struct L1 {
    api: Box<dyn Api>,
    pub kind: &'static str,
}

impl std::fmt::Debug for L1 {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("L1")
            .field("kind", &self.kind)
            .finish_non_exhaustive()
    }
}

impl L1 {
    #[must_use]
    pub fn new(api: Box<dyn Api>, kind: &'static str) -> Self {
        Self { api, kind }
    }

    /// One operation; `args` is the request object.
    pub fn call(&self, operation: &str, args: &Value) -> Result<Value, TksError> {
        self.api.call(operation, args)
    }

    /// The API itself (for typed `tks_sdk::Ops` calls).
    #[must_use]
    pub fn api(&self) -> &dyn Api {
        self.api.as_ref()
    }
}

/// `e.details.get(k)` of an error.
#[must_use]
pub fn detail<'a>(e: &'a TksError, k: &str) -> Option<&'a Value> {
    e.details.as_ref().and_then(|d| d.get(k))
}
