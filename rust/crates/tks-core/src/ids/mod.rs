//! Stable ids and canonical encodings (port of `tks/ids.py`, `store.fact_ids`, `triage.cid_of`).
//!
//! * [`stable_hex`] / [`stable_id`]: sha256 of the canonical JSON array `[prefix, part1, ...]` (compact separators,
//!   ASCII-escaped with surrogate pairs for astral characters, as Python's `json.dumps(ensure_ascii=True)`), hex prefix of
//!   24..=64 characters. Parts are string, integer, boolean or null; floats and containers are `invalid_type`.
//! * [`fact_ids`]: `fact_id` / `claim_key`, sha256 hex[:24] of `|`-joined fields (UTF-8, no escaping).
//! * [`clarification_id`]: sha256 hex[:16] of the lower-cased surface (legacy formula, kept so rows keep their ids).
//! * [`canonical_json`]: sorted keys, compact, ASCII-escaped; the form hashed for idempotency request digests (M6).
//!
//! # Lone surrogates
//!
//! Python strings can hold lone surrogates (`"\ud800"` from `json.loads`); a Rust `String` cannot. [`Part::Utf16`] carries a
//! string as UTF-16 code units, which is exactly what the ASCII-escaped encoding is made of, so the one conformance case with a
//! lone surrogate hashes identically. Everything else uses [`Part::Str`].

use crate::Fault;
use crate::SortDyn;
use sha2::{Digest, Sha256};
use std::fmt::Write;

pub mod canon;
pub use canon::{ascii_escape_units, canonical_json};

/// Smallest accepted hex length (24 * 4 = 96 bits).
pub const MIN_LENGTH: usize = 24;
/// Largest accepted hex length (a full sha256).
pub const MAX_LENGTH: usize = 64;

/// One part of a stable id.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Part<'a> {
    Null,
    Bool(bool),
    Int(i128),
    Str(&'a str),
    /// A string as UTF-16 code units (may contain lone surrogates).
    Utf16(&'a [u16]),
}

impl<'a> From<&'a str> for Part<'a> {
    fn from(s: &'a str) -> Self {
        Part::Str(s)
    }
}

impl From<i64> for Part<'_> {
    fn from(n: i64) -> Self {
        Part::Int(i128::from(n))
    }
}

impl From<bool> for Part<'_> {
    fn from(b: bool) -> Self {
        Part::Bool(b)
    }
}

fn units(s: &str) -> Vec<u16> {
    s.encode_utf16().collect()
}

/// The reference's prefix rule: a non-empty string.
pub fn check_prefix(prefix: &str) -> Result<(), Fault> {
    if prefix.is_empty() {
        return Err(Fault::invalid_value(
            "stable id prefix must be a non-empty string",
        ));
    }
    Ok(())
}

/// The reference's length rule: 24..=64 hex characters.
pub fn check_length(length: usize) -> Result<(), Fault> {
    if !(MIN_LENGTH..=MAX_LENGTH).contains(&length) {
        return Err(Fault::invalid_value(format!(
            "length must be {MIN_LENGTH}..{MAX_LENGTH}"
        )));
    }
    Ok(())
}

/// The canonical text that is hashed: `["prefix",part,...]`, ASCII only.
pub fn canonical_text(prefix: &str, parts: &[Part<'_>]) -> Result<String, Fault> {
    check_prefix(prefix)?;
    let mut out = String::from("[");
    out.push_str(&ascii_escape_units(&units(prefix)));
    for p in parts {
        out.push(',');
        match p {
            Part::Null => out.push_str("null"),
            Part::Bool(true) => out.push_str("true"),
            Part::Bool(false) => out.push_str("false"),
            Part::Int(n) => out.push_str(&n.to_string()),
            Part::Str(s) => out.push_str(&ascii_escape_units(&units(s))),
            Part::Utf16(u) => out.push_str(&ascii_escape_units(u)),
        }
    }
    out.push(']');
    Ok(out)
}

fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut s = String::with_capacity(64);
    for b in digest {
        let _ = write!(s, "{b:02x}");
    }
    s
}

/// Hex digest (24..=64 chars) of the canonical encoding of `(prefix, *parts)`.
///
/// Check order is the reference's: length, then prefix, then parts.
pub fn stable_hex(prefix: &str, parts: &[Part<'_>], length: usize) -> Result<String, Fault> {
    check_length(length)?;
    let text = canonical_text(prefix, parts)?;
    Ok(sha256_hex(text.as_bytes())[..length].to_string())
}

/// `<prefix>-<hex>`; the prefix takes part in the hash, so equal parts under different prefixes differ.
pub fn stable_id(prefix: &str, parts: &[Part<'_>], length: usize) -> Result<String, Fault> {
    Ok(format!("{prefix}-{}", stable_hex(prefix, parts, length)?))
}

/// Canonical qualifier list: `k=v` strings sorted by code point (the slot is `(subject, predicate, qualifiers)`).
///
/// This is `ontology.canonical_qualifiers`; the ontology crate (M2) re-exports it. Values are strings by contract (the
/// reference formats any value with `f"{v}"`, so `True` would print as `True`; a non-string qualifier is rejected upstream).
#[must_use]
pub fn canonical_qualifiers<'a, I>(qualifiers: I) -> Vec<String>
where
    I: IntoIterator<Item = (&'a str, &'a str)>,
{
    let mut v: Vec<String> = qualifiers
        .into_iter()
        .map(|(k, val)| format!("{k}={val}"))
        .collect();
    v.sort_dyn();
    v
}

/// Inputs of [`fact_ids`].
#[derive(Debug, Clone, Copy)]
pub struct FactKey<'a> {
    pub subject: &'a str,
    pub predicate: &'a str,
    /// `(key, value)` pairs in any order.
    pub qualifiers: &'a [(&'a str, &'a str)],
    pub object: &'a str,
    pub observed_at: &'a str,
    pub source_doc: &'a str,
    pub assertion_mode: &'a str,
    /// `None` hashes as the empty string.
    pub valid_from: Option<&'a str>,
}

/// `(fact_id, claim_key)`: sha256 hex[:24] of the `|`-joined payloads (UTF-8, no escaping, so `|` and `,` inside values are
/// not protected: that is the reference's contract and the reason `stable_id` exists for new id families).
#[must_use]
pub fn fact_ids(k: &FactKey<'_>) -> (String, String) {
    let quals = canonical_qualifiers(k.qualifiers.iter().copied()).join(",");
    let fact_payload = [
        k.subject,
        k.predicate,
        &quals,
        k.object,
        k.observed_at,
        k.source_doc,
        k.assertion_mode,
        k.valid_from.unwrap_or(""),
    ]
    .join("|");
    let claim_payload = [k.subject, k.predicate, &quals, k.object].join("|");
    (
        sha256_hex(fact_payload.as_bytes())[..24].to_string(),
        sha256_hex(claim_payload.as_bytes())[..24].to_string(),
    )
}

/// RX-10: the `valid_from` a fact id hashes. When code re-dated a fact by the date its text gives the value
/// (`date_basis.stated_on`, `tks_dates::stated`), the id keeps hashing the `valid_from` the extraction gave
/// (`stated_on.extracted_valid_from`), so the same statement keeps one id whether it was stored before or after the re-dating.
#[must_use]
pub fn id_valid_from<'a>(
    valid_from: Option<&'a str>,
    date_basis: Option<&'a serde_json::Value>,
) -> Option<&'a str> {
    match date_basis
        .and_then(|b| b.get("stated_on"))
        .and_then(serde_json::Value::as_object)
    {
        Some(s) if s.contains_key("extracted_valid_from") => s["extracted_valid_from"].as_str(),
        _ => valid_from,
    }
}

/// [`id_valid_from`] for a stored row, whose `date_basis` is JSON text.
#[must_use]
pub fn id_valid_from_row(valid_from: Option<&str>, date_basis_json: Option<&str>) -> Option<String> {
    let basis = date_basis_json
        .filter(|t| t.contains("stated_on"))
        .and_then(|t| crate::json::parse_str(t).ok());
    id_valid_from(valid_from, basis.as_ref()).map(str::to_string)
}

/// Id of a clarification-queue entry: sha256 of the lower-cased surface, 16 hex.
///
/// Not `match_key`: "Straße" and "STRASSE" are two entries. `str::to_lowercase` implements the same Unicode final-sigma rule
/// as Python's `str.lower()` (checked by the ignored differential test in `tks-textnorm`).
#[must_use]
pub fn clarification_id(surface: &str) -> String {
    sha256_hex(surface.to_lowercase().as_bytes())[..16].to_string()
}

#[cfg(test)]
mod tests;
