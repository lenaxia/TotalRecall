//! C-02 (size-window): a calendar day the model wrote in the ISO field as text (`due: "12/14"`, a `target_date` object `"12/14"`).
//! The reference refuses it (`bad due date`, `target_date object must be YYYY-MM-DD`), so the record or fact was lost. Here the text
//! is read as the raw date (`due_raw` / `object_raw`) and resolved like any other: a year-less day to the nearest reading around its
//! anchor (the document date unless the text dates its own block). The model put it in the wrong field, so a guessed year has at most
//! `medium` confidence. Rust only, a post-parity fix (DECISIONS SW-5).

use serde_json::{Value, json};

/// The basis suffix of a date read this way.
pub const BASIS: &str = "iso-field-text";

/// `v` as the raw date text to resolve: a string that is no ISO date, parses as a calendar date (month and day, or month) and is
/// written in `quote` (case and spacing aside). A day the quote does not write is still refused: the model may have taken it from
/// another sentence.
#[must_use]
pub fn as_raw(v: Option<&Value>, quote: &str) -> Option<String> {
    let s = v?.as_str()?;
    let norm = |t: &str| tks_textnorm::collapse_ws(t).to_lowercase();
    if s.trim().is_empty() || !norm(quote).contains(&norm(s)) {
        return None;
    }
    if tks_dates::is_iso_date(&Value::String(s.to_string())) {
        return None;
    }
    let p = tks_dates::parse_partial(s, None).ok().flatten()?;
    (p.month.is_some() && p.alts.is_empty()).then(|| tks_textnorm::collapse_ws(s))
}

/// Mark the resolver's `info` (in place): the basis suffix, and a guessed year capped at `medium`.
pub fn mark(info: &mut Value) {
    let Value::Object(o) = info else { return };
    let basis = o.get("basis").and_then(Value::as_str).unwrap_or("").to_string();
    if !basis.contains("explicit-year") && o.get("confidence").and_then(Value::as_str) == Some("high") {
        o.insert("confidence".into(), json!("medium"));
    }
    let b = if basis.is_empty() {
        BASIS.to_string()
    } else {
        format!("{basis};{BASIS}")
    };
    o.insert("basis".into(), json!(b));
}
