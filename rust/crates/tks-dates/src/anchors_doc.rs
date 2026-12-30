//! The anchors added by the asks and extraction-fixes work (`tks/dates.py`, decisions AS-1, AS-3, XF-2): the message anchor (the
//! timestamp of the correspondence block a date is written in), modified-date-only documents and their body anchor, and the "after
//! the document" test of a local anchor.

use crate::anchors::{Anchored, date_pos, leading_header_end};
use crate::correspondence::{Block, block_at, correspondence_blocks};
use crate::parse::{full_dates, pats};
use crate::parse_date_value;
use chrono::NaiveDate;
use serde_json::{Map, Value};
use std::cell::RefCell;
use std::rc::Rc;
use tks_core::Fault;
use tks_textnorm::{collapse_ws, is_py_space};

/// XF-2: a local / message / quoted-header anchor this many days after the document date is no writing time.
pub const LOCAL_AFTER_DOCUMENT_DAYS: i64 = 1;

/// AS-3: document stores whose `Date:` is the last modification of a page (`MODIFIED_DATE_SOURCES`, sorted). The site profile
/// (`tks_site`, `doc_tool_sources`) adds the organisation's own document tools.
pub const MODIFIED_DATE_SOURCES: [&str; 7] = [
    "confluence",
    "design",
    "gdoc",
    "google-docs",
    "notion",
    "sharepoint",
    "wiki",
];

/// Is `source` (lower case) a page store: [`MODIFIED_DATE_SOURCES`] or a document tool of the site profile?
#[must_use]
pub fn is_modified_date_source(source: &str) -> bool {
    MODIFIED_DATE_SOURCES.contains(&source) || tks_site::site().doc_tool_sources.iter().any(|s| s == source)
}

fn iso(d: NaiveDate) -> String {
    d.format("%Y-%m-%d").to_string()
}

/// `meta["date"]` when `meta` is an object.
fn doc_date(meta: &Value) -> Option<NaiveDate> {
    meta.as_object()
        .and_then(|m| m.get("date"))
        .and_then(parse_date_value)
}

/// `_after_document`: is `d` later than the document's own date by more than [`LOCAL_AFTER_DOCUMENT_DAYS`]? False without one.
#[must_use]
pub fn after_document(d: NaiveDate, meta: &Value) -> bool {
    doc_date(meta).is_some_and(|dd| (d - dd).num_days() > LOCAL_AFTER_DOCUMENT_DAYS)
}

type CacheKey = (String, Option<i64>, Option<String>);

thread_local! {
    /// `@lru_cache(maxsize=16)` of the reference's `_blocks(text, metadata_end, date_order)`: most recent last.
    static BLOCKS: RefCell<Vec<(CacheKey, Rc<Vec<Block>>)>> = const { RefCell::new(Vec::new()) };
}

const BLOCKS_CACHE: usize = 16;

fn blocks(text: &str, metadata_end: Option<i64>, date_order: Option<&str>) -> Rc<Vec<Block>> {
    let key: CacheKey = (text.to_string(), metadata_end, date_order.map(str::to_string));
    if let Some(hit) = BLOCKS.with(|c| {
        let mut c = c.borrow_mut();
        let i = c.iter().position(|(k, _)| *k == key)?;
        let e = c.remove(i);
        let v = Rc::clone(&e.1);
        c.push(e);
        Some(v)
    }) {
        return hit;
    }
    let mut meta = Map::new();
    if let Some(mo) = metadata_end {
        meta.insert("metadata_end".into(), Value::from(mo));
    }
    if let Some(o) = date_order {
        meta.insert("date_order".into(), Value::from(o));
    }
    let v = Rc::new(correspondence_blocks(text, &Value::Object(meta)));
    BLOCKS.with(|c| {
        let mut c = c.borrow_mut();
        if c.len() >= BLOCKS_CACHE {
            c.remove(0);
        }
        c.push((key, Rc::clone(&v)));
    });
    v
}

/// `message_anchor`: when the date is in the OWN text of a dated correspondence block (an e-mail of a thread, a ticket comment, a chat
/// line), that block's timestamp with basis `message-anchor:<iso>` (AS-1). Quoted text and header lines have none.
pub fn message_anchor(
    text: &str,
    quote: &str,
    raw: &str,
    meta: &Value,
    body_start: usize,
) -> Result<Option<Anchored>, Fault> {
    let t: Vec<char> = text.chars().collect();
    let Some(dpos) = date_pos(&t, quote, raw, body_start) else {
        return Ok(None);
    };
    if dpos < body_start {
        return Ok(None);
    }
    let m = meta.as_object();
    // `isinstance(mo, int) and not isinstance(mo, bool)`: an integer JSON number; `isinstance(do, str)`
    let mo = m.and_then(|m| m.get("metadata_end")).and_then(|v| {
        if v.is_i64() || v.is_u64() {
            v.as_i64()
        } else {
            None
        }
    });
    let order = m.and_then(|m| m.get("date_order")).and_then(Value::as_str);
    let bl = blocks(text, mo, order);
    let Some(b) = block_at(&bl, dpos, None) else {
        return Ok(None);
    };
    if b.quoted || !b.own.iter().any(|(s, e)| *s <= dpos && dpos < *e) {
        return Ok(None);
    }
    let Some(bd) = b.block_date.as_deref().filter(|s| !s.is_empty()) else {
        return Ok(None);
    };
    Ok(parse_date_value(&Value::from(bd)).map(|d| (d, format!("message-anchor:{}", iso(d)))))
}

/// `modified_date_only`: is the document-level date only a modification date (AS-3)? Manifest `date_kind` decides when it is a string;
/// three or more parseable `edit_dates`, or a `created` before `modified`, say more than that; otherwise the `Source:` line of the
/// leading metadata block names a page store of [`MODIFIED_DATE_SOURCES`].
#[must_use]
pub fn modified_date_only(meta: &Value, text: &str) -> bool {
    let m = meta.as_object();
    let get = |k: &str| m.and_then(|m| m.get(k));
    if let Some(Value::String(kind)) = get("date_kind") {
        return kind.trim_matches(is_py_space).to_lowercase() == "modified";
    }
    if let Some(Value::Array(eds)) = get("edit_dates")
        && eds.iter().filter(|d| parse_date_value(d).is_some()).count() >= 3
    {
        return false;
    }
    let c = get("created").and_then(parse_date_value);
    let mo = get("modified").and_then(parse_date_value);
    if let (Some(c), Some(mo)) = (c, mo)
        && c < mo
    {
        return false;
    }
    if text.is_empty() {
        return false;
    }
    let me = get("metadata_end").filter(|v| v.is_u64()).and_then(Value::as_u64);
    let end = leading_header_end(text, me);
    let head: String = text.chars().take(end).collect();
    for ln in head.split('\n') {
        let line: Vec<char> = ln.trim_matches(is_py_space).chars().collect();
        if let Some(mm) = pats().source_line.match_start(&line) {
            let src = mm.text(&line, 1).unwrap_or_default();
            return is_modified_date_source(&collapse_ws(&src).to_lowercase());
        }
    }
    false
}

/// `body_anchor`: the first full date written in the body, basis `body-anchor:<iso>` (a modified-date document's fallback).
pub fn body_anchor(text: &str, order: Option<&str>, body_start: usize) -> Result<Option<Anchored>, Fault> {
    let body: String = text.chars().skip(body_start).collect();
    Ok(full_dates(&body, order)?
        .first()
        .map(|f| (f.date, format!("body-anchor:{}", iso(f.date)))))
}
