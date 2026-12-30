//! rustH adapters (role o): the owner2 functions (`dates.resolve_relative`, `layouts.correspondence_blocks` / `layouts.author_at`,
//! `owner_infer.*`). The decoding follows `conformance/runner/adapters2.py` (section owner2).

use crate::adapters::Adapter;
use serde_json::Value;
use tks_chunker::correspondence::{author_at, correspondence_blocks};
use tks_core::Fault;

macro_rules! dates_adapters {
    ($($id:literal),* $(,)?) => {
        const DATES: &[(&str, Adapter)] = &[
            $(($id, |i| tks_dates::adapt::call($id, i).unwrap_or_else(|| Err(Fault::missing_key($id))))),*
        ];
    };
}

dates_adapters!("dates.resolve_relative");

const ADAPTERS: &[(&str, Adapter)] = &[
    ("layouts.correspondence_blocks", ly_correspondence_blocks),
    ("layouts.author_at", ly_author_at),
    ("owner_infer.first_person", oi_first_person),
    ("owner_infer.other_owner", oi_other_owner),
    ("owner_infer.is_placeholder", oi_is_placeholder),
    ("owner_infer.decide", oi_decide),
    ("owner_infer.coverage", oi_coverage),
];

#[must_use]
pub fn lookup(function: &str) -> Option<Adapter> {
    DATES
        .iter()
        .chain(ADAPTERS)
        .find(|(f, _)| *f == function)
        .map(|(_, a)| *a)
}

use tks_core::pyval::py_type_name as type_name;

/// `i["key"]`: absent is a `KeyError`.
fn required<'a>(i: &'a Value, key: &str) -> Result<&'a Value, Fault> {
    i.get(key).ok_or_else(|| Fault::missing_key(key.to_string()))
}

fn required_str<'a>(i: &'a Value, key: &str) -> Result<&'a str, Fault> {
    match required(i, key)? {
        Value::String(s) => Ok(s),
        other => Err(Fault::invalid_type(format!(
            "{key}: expected str, got {}",
            type_name(other)
        ))),
    }
}

fn ly_correspondence_blocks(i: &Value) -> Result<Value, Fault> {
    let null = Value::Null;
    let meta = i.get("meta").unwrap_or(&null);
    // `correspondence_blocks` of anything that is not text is the empty list
    let blocks = match required(i, "text")? {
        Value::String(t) => correspondence_blocks(t, meta),
        _ => Vec::new(),
    };
    Ok(Value::Array(
        blocks
            .iter()
            .map(tks_chunker::correspondence::Block::to_value)
            .collect(),
    ))
}

/// The span of the first occurrence of `needle` in `text` (code points), else a span past the end of the text.
pub(crate) fn span_of_needle(text: &str, needle: &str) -> (usize, usize, bool) {
    text.find(needle).map_or_else(
        || {
            let n = text.chars().count();
            (n + 5, n + 6, false)
        },
        |b| {
            let k = text[..b].chars().count();
            (k, k + needle.chars().count(), true)
        },
    )
}

fn ly_author_at(i: &Value) -> Result<Value, Fault> {
    let null = Value::Null;
    let meta = i.get("meta").unwrap_or(&null);
    let text = required_str(i, "text")?;
    let needle = required_str(i, "needle")?;
    let (s, e, _) = span_of_needle(text, needle);
    let blocks = correspondence_blocks(text, meta);
    Ok(author_at(&blocks, s, Some(e)).map_or(Value::Null, |a| a.to_value()))
}

#[allow(clippy::unnecessary_wraps)] // the adapter signature
fn oi_first_person(i: &Value) -> Result<Value, Fault> {
    Ok(i.get("quote")
        .and_then(Value::as_str)
        .and_then(tks_owner_rule::infer::first_person)
        .map_or(Value::Null, Value::String))
}

#[allow(clippy::unnecessary_wraps)] // the adapter signature
fn oi_other_owner(i: &Value) -> Result<Value, Fault> {
    let author = i.get("author").and_then(Value::as_str);
    Ok(i.get("quote")
        .and_then(Value::as_str)
        .and_then(|q| tks_owner_rule::infer::other_owner(q, author, None))
        .map_or(Value::Null, Value::String))
}

#[allow(clippy::unnecessary_wraps)] // the adapter signature
fn oi_is_placeholder(i: &Value) -> Result<Value, Fault> {
    Ok(Value::Bool(
        i.get("s")
            .and_then(Value::as_str)
            .is_some_and(tks_owner_rule::is_placeholder),
    ))
}

fn oi_decide(i: &Value) -> Result<Value, Fault> {
    let null = Value::Null;
    let meta = i.get("meta").unwrap_or(&null);
    let text = required_str(i, "text")?;
    let needle = required_str(i, "needle")?;
    let (s, e, found) = span_of_needle(text, needle);
    let blocks = correspondence_blocks(text, meta);
    let default_kind = Value::String("action".into());
    let kind = i.get("kind").unwrap_or(&default_kind);
    let owner = i.get("owner").unwrap_or(&null);
    Ok(tks_owner_rule::infer::decide(
        found.then_some((s, e)),
        needle,
        kind,
        owner,
        &blocks,
        None,
    ))
}

fn oi_coverage(i: &Value) -> Result<Value, Fault> {
    match required(i, "records")? {
        Value::Array(a) => Ok(tks_owner_rule::infer::coverage(a)),
        other => Err(Fault::invalid_type(format!(
            "records: expected list, got {}",
            type_name(other)
        ))),
    }
}
