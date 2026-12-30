//! Idempotency keys for mutating operations (`tks/idempotency.py`; spec `idempotency_keys`, `Receipt`, `IDEMPOTENCY_MISMATCH`).
//!
//! `run(store, ws, operation, key, request, f)`:
//!
//! * `key` `None`: `f()` runs, nothing is recorded, no receipt (callers that never pass a key see no change at all);
//! * first use of `(operation, key)`: `f()` runs; its result (JSON round trip) and the request hash are stored, `replayed` false;
//! * same key, same request: the stored result is returned and `f` is NOT called (`replayed` true);
//! * same key, different request: `IDEMPOTENCY_MISMATCH`, nothing runs;
//! * a key older than the window (`policies.retention.idempotency_days`) is treated as unused and overwritten;
//! * a failed `f` records nothing, so the caller can retry with the same key.
//!
//! The request is hashed as canonical JSON (`workspace::canon`) WITHOUT the key. Single writer assumed (the workspace lock).

use crate::clock::{iso, parse_iso};
use crate::workspace::{Workspace, canon};
use serde_json::{Value, json};
use tks_core::{Error, ErrorCode};
use tks_store::{Store, sha256_hex};

type Result<T> = std::result::Result<T, Error>;

pub const KEY_MIN: usize = 8;
pub const KEY_MAX: usize = 128;

/// The proof of one keyed call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Receipt {
    pub idempotency_key: String,
    pub replayed: bool,
    pub audit_id: String,
    pub at: String,
}

/// Spec `IdempotencyKey`: 8..128 characters of `[A-Za-z0-9._:-]`.
pub fn check_key(key: &str) -> Result<&str> {
    let n = key.chars().count();
    let ok = (KEY_MIN..=KEY_MAX).contains(&n)
        && key
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | ':' | '-'));
    if ok {
        Ok(key)
    } else {
        let mut e = Error::new(
            ErrorCode::InvalidRequest,
            "idempotency_key must be 8..128 characters of [A-Za-z0-9._:-]",
        );
        e.details = Some(json!({"path": "idempotency_key"}));
        Err(e)
    }
}

#[must_use]
pub fn request_sha256(request: &Value) -> String {
    sha256_hex(canon(request).as_bytes())
}

/// `aud_` + 16 hex of sha256(canonical JSON `["audit", operation, key, request_sha256]`).
#[must_use]
pub fn audit_id(operation: &str, key: &str, sha: &str) -> String {
    format!(
        "aud_{}",
        &sha256_hex(canon(&json!(["audit", operation, key, sha])).as_bytes())[..16]
    )
}

fn receipt(key: &str, replayed: bool, at: &str, operation: &str, sha: &str) -> Receipt {
    Receipt {
        idempotency_key: key.into(),
        replayed,
        audit_id: audit_id(operation, key, sha),
        at: at.into(),
    }
}

/// See the module documentation.
pub fn run(
    store: &dyn Store,
    ws: &Workspace,
    operation: &str,
    key: Option<&str>,
    request: &Value,
    f: impl FnOnce() -> Result<Value>,
) -> Result<(Value, Option<Receipt>)> {
    let Some(key) = key else {
        return Ok((f()?, None));
    };
    check_key(key)?;
    let sha = request_sha256(request);
    let now = ws.now_iso();
    if !store.has_table("idempotency_keys")? {
        return Err(Error::new(
            ErrorCode::InvalidRequest,
            "this database has no idempotency table (opened read-only, or not migrated)",
        ));
    }
    if let Some((stored_sha, result, created_at)) = store.idempotency_get(operation, key)? {
        let keep = ws.policies.retention.idempotency_days * 86_400;
        let age = parse_iso(&now).unwrap_or(0) - parse_iso(&created_at).unwrap_or(0);
        if age <= keep {
            if stored_sha != sha {
                let mut e = Error::new(
                    ErrorCode::IdempotencyMismatch,
                    format!(
                        "idempotency_key {} was used with a different {operation} request",
                        tks_core::pyval::py_repr_str(key)
                    ),
                );
                e.details = Some(json!({"operation": operation, "idempotency_key": key}));
                return Err(e);
            }
            let v: Value = tks_core::json::parse_str(&result).map_err(|e| {
                Error::new(
                    ErrorCode::Internal,
                    format!("stored idempotency result is not JSON: {e}"),
                )
            })?;
            return Ok((v, Some(receipt(key, true, &created_at, operation, &sha))));
        }
        store.idempotency_delete(operation, key)?;
    }
    let result = f()?;
    let blob = tks_core::pyval::py_json_dumps_sorted(&result);
    store.idempotency_put(operation, key, &sha, &blob, &now)?;
    let back: Value = tks_core::json::parse_str(&blob)
        .map_err(|e| Error::new(ErrorCode::Internal, format!("result is not JSON: {e}")))?;
    Ok((back, Some(receipt(key, false, &now, operation, &sha))))
}

/// Delete the keys older than the window (`days`, default `policies.retention.idempotency_days`); returns how many.
pub fn prune(store: &dyn Store, ws: &Workspace, days: Option<i64>) -> Result<usize> {
    if !store.has_table("idempotency_keys")? {
        return Ok(0);
    }
    let d = days.unwrap_or(ws.policies.retention.idempotency_days);
    store.idempotency_prune(&iso(ws.now_epoch() - d * 86_400))
}
