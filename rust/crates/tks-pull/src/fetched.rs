//! D17: what the run checks around a command adapter's `fetch` (ADP-5, ADP-4) and the `--since` it sends (ADP-13).

use serde_json::Value;

/// D17 (ADP-13): an owner's `--since` is a date or an ISO time, checked before it reaches any adapter (as `--until` is).
///
/// # Errors
/// The refusal message, naming the value.
pub fn check_since(since: &str) -> Result<(), String> {
    let b = since.as_bytes();
    let digits = |r: std::ops::Range<usize>| b.get(r).is_some_and(|x| x.iter().all(u8::is_ascii_digit));
    let shape = b.len() >= 10
        && digits(0..4)
        && b[4] == b'-'
        && digits(5..7)
        && b[7] == b'-'
        && digits(8..10)
        && (b.len() == 10
            || (b.len() >= 19 && matches!(b[10], b'T' | b' ') && digits(11..13) && b[13] == b':'));
    if shape && crate::chatkey::secs_of_iso(since).is_some() {
        Ok(())
    } else {
        Err(format!("--since {since:?} is not a date or an ISO time"))
    }
}

/// D17: check a fetched document's metadata against its source and complete it, before it is written.
///
/// - ADP-5: `meta.kind` must be the source's `kind` (a missing kind is not the source's kind); else a protocol error, so the item is
///   recorded as an error and the source's mark is held. A different `external_key` is allowed: the item is recorded under the
///   requested key.
/// - ADP-4: the source's `header_source` and `name_prefix` (`pull_sources.json`) go into the metadata when it has none, as the drop
///   folder's metadata gets them; D18: so does its `add_kind` (the document's front-matter `kind`).
///
/// # Errors
/// The protocol error message.
pub fn check_fetched(meta: &mut Value, kind: &str, spec: &Value) -> Result<(), String> {
    let got = meta.get("kind");
    if got.and_then(Value::as_str) != Some(kind) {
        return Err(format!(
            "adapter protocol: the document's meta.kind {} is not the source's kind {kind:?}",
            got.map_or_else(|| "(missing)".to_string(), Value::to_string)
        ));
    }
    if let Some(m) = meta.as_object_mut() {
        for k in ["header_source", "name_prefix", "add_kind"] {
            let has = m
                .get(k)
                .is_some_and(|v| v.as_str().is_some_and(|s| !s.is_empty()));
            if !has && let Some(v) = spec.get(k).filter(|v| v.as_str().is_some_and(|s| !s.is_empty())) {
                m.insert(k.into(), v.clone());
            }
        }
    }
    Ok(())
}
