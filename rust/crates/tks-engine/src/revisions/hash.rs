//! The two hashes of a revision text and the id of a new document.

use tks_core::ids::{Part, stable_hex};
use tks_store::sha256_hex;
use tks_textnorm::{nfc, normalize_newlines, quote_key};

/// sha256 (hex) of `quote_key` (NFC, whitespace runs collapsed, stripped) of the newline-normalised text: whitespace-only edits keep it.
#[must_use]
pub fn text_sha256(text: &str) -> String {
    sha256_hex(quote_key(&normalize_newlines(text)).as_bytes())
}

/// sha256 (hex) of the UTF-8 bytes of the newline-normalised text.
#[must_use]
pub fn raw_sha256(text: &str) -> String {
    sha256_hex(normalize_newlines(text).as_bytes())
}

/// The spec id of a NEW document: `doc_` + 24 hex of sha256 over the canonical JSON `["doc", NFC(external_key)]`.
#[must_use]
pub fn new_doc_id(external_key: &str) -> String {
    let key = nfc(external_key);
    let hex = stable_hex("doc", &[Part::Str(&key)], 24).unwrap_or_default();
    format!("doc_{hex}")
}

/// sha256 (hex) of a string's UTF-8 bytes (`revisions._h`).
#[must_use]
pub fn h(s: &str) -> String {
    sha256_hex(s.as_bytes())
}
