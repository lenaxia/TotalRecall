//! The one trait: a call is an operation name (`documents.put`) and a JSON request, the answer a JSON result or a [`TksError`].
//! The in-process [`crate::Tks`], the HTTP [`crate::Client`] and any test double implement it; the HTTP server and the MCP server
//! serve any `Api`.

use crate::error::TksError;
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;

/// Level 1 as a client sees it. Implementations are `Send + Sync`: calls from several threads are serialised by the
/// implementation (the in-process facade holds one mutex-guarded store, the client one connection per thread).
pub trait Api: Send + Sync {
    /// One operation. `request` is the JSON request object (`null` means `{}`).
    fn call(&self, operation: &str, request: &Value) -> Result<Value, TksError>;
}

impl<T: Api + ?Sized> Api for Box<T> {
    fn call(&self, operation: &str, request: &Value) -> Result<Value, TksError> {
        (**self).call(operation, request)
    }
}

impl<T: Api + ?Sized> Api for std::sync::Arc<T> {
    fn call(&self, operation: &str, request: &Value) -> Result<Value, TksError> {
        (**self).call(operation, request)
    }
}

impl<T: Api + ?Sized> Api for &T {
    fn call(&self, operation: &str, request: &Value) -> Result<Value, TksError> {
        (**self).call(operation, request)
    }
}

/// A typed request: its wire operation, the keys the dispatcher accepts, and the type of its result (see [`crate::ops`]).
pub trait Request: Serialize {
    /// `<group>.<verb>`
    const OPERATION: &'static str;
    /// the request keys without which the call is `INVALID_REQUEST`
    const REQUIRED: &'static [&'static str];
    /// the other request keys (an operation that writes also takes `idempotency_key` and `actor`)
    const OPTIONAL: &'static [&'static str];
    /// does the operation write (it then needs an `idempotency_key`)
    const WRITES: bool;
    /// the result object (properties the SDK does not model are kept in its `extra`)
    type Result: DeserializeOwned;
}

/// Typed calls on any [`Api`].
pub trait ApiExt: Api {
    /// Run a typed request: serialise it, call, deserialise the result.
    fn run<R: Request>(&self, request: &R) -> Result<R::Result, TksError> {
        let body = serde_json::to_value(request).map_err(|e| {
            TksError::new(
                tks_core::ErrorCode::InvalidRequest,
                format!("the request does not serialise: {e}"),
            )
        })?;
        let result = self.call(R::OPERATION, &body)?;
        serde_json::from_value(result).map_err(|e| {
            TksError::new(
                tks_core::ErrorCode::Internal,
                format!("the result of {} does not match the SDK type: {e}", R::OPERATION),
            )
        })
    }
}

impl<T: Api + ?Sized> ApiExt for T {}
