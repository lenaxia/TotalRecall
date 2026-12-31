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
//!
//! D25: the actor of the call ([`with_call_actor`], set by the dispatcher for one call) is recorded with the key, not hashed: the
//! receipt of the first call and of every replay names the actor the effect was recorded for (`actor`, only when there was one).

use crate::clock::{iso, parse_iso};
use crate::workspace::{Workspace, canon};
use serde_json::{Value, json};
use std::cell::RefCell;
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
    /// D25: the actor (`ActorRef` object) the effect was recorded for; `None` = the call named none
    pub actor: Option<Value>,
}

/// The key of the stored result object under which the call's actor is kept (removed again on every read).
pub const STORED_ACTOR: &str = "__actor";

thread_local! {
    /// D25: the `ActorRef` of the Level-1 call this thread runs ([`with_call_actor`]).
    static CALL_ACTOR: RefCell<Option<Value>> = const { RefCell::new(None) };
}

/// Run `f` with `actor` as the actor of every keyed call it makes (the dispatcher's one call); the previous actor is restored after.
pub fn with_call_actor<T>(actor: Option<Value>, f: impl FnOnce() -> T) -> T {
    let before = CALL_ACTOR.with(|c| c.replace(actor));
    let out = f();
    CALL_ACTOR.with(|c| *c.borrow_mut() = before);
    out
}

/// The actor of the call in progress on this thread ([`with_call_actor`]).
#[must_use]
pub fn call_actor() -> Option<Value> {
    CALL_ACTOR.with(|c| c.borrow().clone())
}

/// A stored result without its recorded actor, and that actor.
fn split_actor(mut v: Value) -> (Value, Option<Value>) {
    let actor = v
        .as_object_mut()
        .and_then(|m| m.shift_remove(STORED_ACTOR))
        .filter(|a| !a.is_null());
    (v, actor)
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

fn receipt(key: &str, replayed: bool, at: &str, operation: &str, sha: &str, actor: Option<Value>) -> Receipt {
    Receipt {
        idempotency_key: key.into(),
        replayed,
        audit_id: audit_id(operation, key, sha),
        at: at.into(),
        actor,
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
            let (v, actor) = split_actor(v);
            return Ok((v, Some(receipt(key, true, &created_at, operation, &sha, actor))));
        }
        store.idempotency_delete(operation, key)?;
    }
    let mut result = f()?;
    let actor = call_actor();
    if let (Some(a), Some(m)) = (&actor, result.as_object_mut()) {
        m.insert(STORED_ACTOR.into(), a.clone());
    }
    let blob = tks_core::pyval::py_json_dumps_sorted(&result);
    store.idempotency_put(operation, key, &sha, &blob, &now)?;
    let back: Value = tks_core::json::parse_str(&blob)
        .map_err(|e| Error::new(ErrorCode::Internal, format!("result is not JSON: {e}")))?;
    let (back, _) = split_actor(back);
    Ok((back, Some(receipt(key, false, &now, operation, &sha, actor))))
}

/// Delete the keys older than the window (`days`, default `policies.retention.idempotency_days`); returns how many.
pub fn prune(store: &dyn Store, ws: &Workspace, days: Option<i64>) -> Result<usize> {
    if !store.has_table("idempotency_keys")? {
        return Ok(0);
    }
    let d = days.unwrap_or(ws.policies.retention.idempotency_days);
    store.idempotency_prune(&iso(ws.now_epoch() - d * 86_400))
}
