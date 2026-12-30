//! JSON text to [`serde_json::Value`] through one shared entry point (size-window, DECISIONS SW-4): `serde_json::from_str::<Value>`
//! is generic over its reader, so each crate calling it compiled its own copy of the value parser (14 copies, about 55 KB).

use serde_json::Value;

/// `serde_json::from_str::<Value>`.
///
/// # Errors
/// The parser's error for text that is not one JSON value.
#[inline(never)]
pub fn parse_str(s: &str) -> serde_json::Result<Value> {
    serde_json::from_str(s)
}

/// `serde_json::from_slice::<Value>`.
///
/// # Errors
/// The parser's error for bytes that are not one JSON value.
#[inline(never)]
pub fn parse_slice(b: &[u8]) -> serde_json::Result<Value> {
    serde_json::from_slice(b)
}
