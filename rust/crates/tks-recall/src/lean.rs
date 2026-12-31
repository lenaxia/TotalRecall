//! The lean form of a `facts.search` result (DECISIONS RC-1): what an answering agent reads per row, without the parse tree, the scores,
//! the matched units, the duplicated `summary`, the repeated document title and the null fields. `full: true` on the MCP tool keeps the
//! operation's own result.

use serde_json::{Map, Value, json};
use std::fmt::Write as _;
use tks_textnorm::clip_ellipsis as clip;

const TEXT_MAX: usize = 400;
/// The cap of a lean search's text block (MCP `tool_result`, characters): HD-2 adds a document's date and summary to its `docs:`
/// line only while the whole block stays within this many bytes.
pub const SEARCH_TEXT_CAP: usize = 8000;
const QUOTE_MAX: usize = 200;

fn s<'a>(r: &'a Value, k: &str) -> &'a str {
    r.get(k).and_then(Value::as_str).unwrap_or("")
}

/// The lean result: `query`, `total`, `offset`, `truncated`, `relaxed` (when set), `text_fallback` (when set), `next_offset` (when
/// truncated: `offset` + the page's rows - `text_fallback`, the offset of the next search row), the rows, and `docs` (doc id -> title,
/// once each).
#[must_use]
pub fn lean_search(r: &Value) -> Value {
    let mut out = Map::new();
    for k in ["query", "total", "offset", "truncated"] {
        if let Some(v) = r.get(k) {
            out.insert(k.into(), v.clone());
        }
    }
    if r.get("relaxed").and_then(Value::as_bool) == Some(true) {
        out.insert("relaxed".into(), json!(true));
    }
    // ST-4: the rows are lines of document text (no row matched)
    if let Some(n) = r
        .get("text_fallback")
        .filter(|v| v.as_u64().is_some_and(|n| n > 0))
    {
        out.insert("text_fallback".into(), n.clone());
    }
    let rows = r
        .get("rows")
        .and_then(Value::as_array)
        .map_or(&[][..], Vec::as_slice);
    // D27: the next page starts after this page's SEARCH rows; the text-fallback rows ahead of them (first page only) are not in the
    // search's offset space, so they do not count
    if r.get("truncated").and_then(Value::as_bool) == Some(true) {
        let off = r.get("offset").and_then(Value::as_u64).unwrap_or(0);
        let fallback = r.get("text_fallback").and_then(Value::as_u64).unwrap_or(0);
        out.insert(
            "next_offset".into(),
            json!(off + (rows.len() as u64).saturating_sub(fallback)),
        );
    }
    let mut docs = Map::new();
    let mut lean = Vec::with_capacity(rows.len());
    for x in rows {
        let mut m = Map::new();
        let doc = s(x, "doc_id").to_string();
        for k in ["kind", "id"] {
            m.insert(k.into(), x.get(k).cloned().unwrap_or(Value::Null));
        }
        m.insert("doc_id".into(), json!(doc));
        m.insert("date".into(), json!(s(x, "doc_date")));
        if !s(x, "date").is_empty() && s(x, "date") != s(x, "doc_date") {
            m.insert("event_date".into(), json!(s(x, "date")));
        }
        let text = if s(x, "text").is_empty() {
            s(x, "summary")
        } else {
            s(x, "text")
        };
        m.insert("text".into(), json!(clip(text, TEXT_MAX)));
        for k in [
            "record_kind",
            "status",
            "due",
            "subject",
            "predicate",
            "object",
            "stated_by",
        ] {
            if let Some(v) = x.get(k).filter(|v| !v.is_null() && v.as_str() != Some("")) {
                m.insert(k.into(), v.clone());
            }
        }
        if let Some(o) = x.get("owner_surface").filter(|v| !v.is_null()) {
            m.insert("owner".into(), o.clone());
        }
        let quote = s(x, "quote");
        if !quote.is_empty() && quote != text {
            m.insert("quote".into(), json!(clip(quote, QUOTE_MAX)));
        }
        if let Some(n) = x.get("also_count").filter(|v| v.as_u64().is_some_and(|n| n > 0)) {
            m.insert("also_count".into(), n.clone());
        }
        if let Some(a) = x.get("also").and_then(Value::as_array) {
            let also: Vec<Value> = a
                .iter()
                .map(|o| {
                    let mut e = json!({"kind": o.get("kind"), "id": o.get("id"), "doc_id": o.get("doc_id"), "date": o.get("date")});
                    if let Some(f) = o.get("flags") {
                        e["flags"] = f.clone();
                    }
                    e
                })
                .collect();
            m.insert("also".into(), Value::Array(also));
        }
        let flags = x.get("flags").cloned().unwrap_or_else(|| json!([]));
        m.insert("flags".into(), flags);
        if !doc.is_empty() && !docs.contains_key(&doc) {
            docs.insert(doc, json!(s(x, "doc_title")));
        }
        lean.push(Value::Object(m));
    }
    out.insert("rows".into(), Value::Array(lean));
    out.insert("docs".into(), Value::Object(docs));
    Value::Object(out)
}

/// The text block of a lean search: one line per row with its document, date, status, owner and due date, then the titles.
#[must_use]
pub fn render_search(r: &Value) -> String {
    let rows = r
        .get("rows")
        .and_then(Value::as_array)
        .map_or(&[][..], Vec::as_slice);
    let mut head = format!(
        "{} hit(s) for {:?}",
        r.get("total")
            .map_or_else(|| rows.len().to_string(), Value::to_string),
        s(r, "query")
    );
    if r.get("relaxed").and_then(Value::as_bool) == Some(true) {
        head.push_str(" (relaxed: not every word)");
    }
    if let Some(n) = r.get("next_offset") {
        let _ = write!(head, "; more with offset {n}");
    }
    let mut lines = vec![head];
    for x in rows {
        let mut tag = s(x, "kind").to_string();
        if !s(x, "record_kind").is_empty() {
            tag = format!("{tag}:{}", s(x, "record_kind"));
        }
        if !s(x, "status").is_empty() {
            tag = format!("{tag}/{}", s(x, "status"));
        }
        let mut meta = Vec::new();
        if let Some(o) = x.get("owner").and_then(Value::as_str) {
            meta.push(format!("owner {o}"));
        }
        if let Some(d) = x.get("due").and_then(Value::as_str) {
            meta.push(format!("due {d}"));
        }
        let mut line = format!("- [{tag}] {} {}", s(x, "date"), s(x, "doc_id"));
        if !meta.is_empty() {
            let _ = write!(line, " ({})", meta.join("; "));
        }
        line.push_str(": ");
        if !s(x, "predicate").is_empty() && s(x, "kind") != "commitment" {
            let _ = write!(
                line,
                "{} {} {} | ",
                s(x, "subject"),
                s(x, "predicate"),
                s(x, "object")
            );
        }
        line.push_str(s(x, "text"));
        let flags: Vec<&str> = x
            .get("flags")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .filter(|f| *f != "unconfirmed")
            .collect();
        if !flags.is_empty() {
            let _ = write!(line, " {{{}}}", flags.join(","));
        }
        lines.push(line);
    }
    if let Some(d) = r.get("docs").and_then(Value::as_object).filter(|d| !d.is_empty()) {
        lines.push("docs:".into());
        let plain: Vec<String> = d
            .iter()
            .map(|(k, v)| format!("  {k}: {}", v.as_str().unwrap_or("")))
            .collect();
        let rich: Vec<String> = d
            .iter()
            .map(|(k, v)| doc_line(k, v.as_str().unwrap_or(""), rows))
            .collect();
        let head = lines.join("\n").len() + 1;
        let fits = head + rich.iter().map(|l| l.len() + 1).sum::<usize>() <= SEARCH_TEXT_CAP + 1;
        lines.extend(if fits { rich } else { plain });
    }
    lines.join("\n")
}

/// HD-2: a document's `docs:` line as a recall heading gives it: `  <id> <date> "<title>": <summary>`. The date is the first date
/// a row of the document carries; the summary is the kinds and statuses of its rows on the page (`2 actions (1 open, 1 done), 1
/// fact; dated a..b`).
fn doc_line(doc: &str, title: &str, rows: &[Value]) -> String {
    let mine: Vec<Value> = rows
        .iter()
        .filter(|x| s(x, "doc_id") == doc)
        .map(|x| {
            // the summary counts a row by its kind and status and dates it by its own day
            let mut m = Map::new();
            for k in ["kind", "record_kind", "status", "event_date"] {
                if let Some(v) = x.get(k) {
                    m.insert(k.into(), v.clone());
                }
            }
            Value::Object(m)
        })
        .collect();
    let date = rows
        .iter()
        .filter(|x| s(x, "doc_id") == doc)
        .map(|x| s(x, "date"))
        .find(|d| !d.is_empty())
        .unwrap_or("");
    let mut line = format!("  {doc} {date} {title:?}");
    if !mine.is_empty() {
        let _ = write!(line, ": {}", crate::page::summary(&mine, date));
    }
    line
}
