//! closure-x ST-1..ST-4: rows read from a document's own text where the extraction left none (never stored; derived on every read).
//!
//! - ST-1 a status table (a markdown table with a status cell: a report bot's `| :white_check_mark: | <pipeline URL> | ... |`): one row
//!   per table line, its cells named by the header, the status shortcode named in words, dated by the message that holds the table.
//! - ST-2 the newest document that states a named thing's status: a status question that names a code-like name (`ServiceFooCanary`,
//!   `lumen-api`) reads the newest documents that hold it ([`crate::source::HOLDERS_OP`]) and brings the newest one's table line or
//!   sentence naming it, so an older quoted status does not look current.
//! - ST-3 a ticket's own state changes: a person's or a bot's message that resolves, closes or pauses the ticket (`Resolving`,
//!   `Updating Status to Resolved`, `[auto-tidy] Pausing after 3 consecutive failed attempts`) is a `done` event row of its author.
//! - ST-4 a text fallback for an identifier that only document text holds: `tks_search` on an identifier that no row matches reads
//!   the lines of the newest documents that hold it.
//!
//! Every rule is a layout cue (a table, a message header, a ticket's state words, an identifier's shape); none names a word, person or
//! document of a data set.

use serde_json::{Value, json};
use std::sync::OnceLock;
use tks_core::SortDyn;

use regex::Regex;

/// ST-2 / ST-3: what a newest-status row or a ticket's state change adds to its score (a dated list's weight).
pub const W_STATUS: f64 = 1.0;
/// ST-2 / ST-3: derived rows that join the pool whatever the searches found (the newest first).
pub const STATUS_REACH: usize = 2;
/// ST-2: the newest documents read for a named thing.
pub const STATUS_DOCS: usize = 3;
/// ST-2: names read from a question.
pub const STATUS_NAMES: usize = 3;
/// ST-3: ticket documents of the page read for their state changes.
pub const TICKET_DOCS: usize = 8;
/// ST-4: documents read for an identifier, and lines kept per document.
pub const FALLBACK_DOCS: usize = 5;
pub const FALLBACK_LINES: usize = 2;
/// The longest text of a derived row.
const TEXT_MAX: usize = 400;

fn rx(cell: &'static OnceLock<Regex>, pat: &str) -> &'static Regex {
    cell.get_or_init(|| {
        Regex::new(pat).unwrap_or_else(|_| Regex::new("$^").unwrap_or_else(|_| unreachable!()))
    })
}

/// A code-like name: an inner capital after a lower-case letter (`ServiceFooCanary`), letters with a digit (`ops4`, not `5pm`), or an
/// inner underscore or dot between letters (`pir_pipeline`); a ticket key (`AB-12345`) is one too.
#[must_use]
pub fn code_like(word: &str) -> bool {
    static UNIT: OnceLock<Regex> = OnceLock::new();
    let cs: Vec<char> = word.chars().collect();
    if cs.len() < 4 || cs.iter().filter(|c| c.is_alphabetic()).count() < 2 {
        return false;
    }
    let camel = cs.windows(2).any(|w| w[0].is_lowercase() && w[1].is_uppercase());
    let digit =
        cs.iter().any(char::is_ascii_digit) && !rx(&UNIT, r"^(?i)\d+(?:[.,]\d+)?[a-z]{1,3}$").is_match(word);
    // an inner `_` or `.` (`pir_pipeline`); a hyphenated word (`iterator-age`, `Non-Human`) is English
    let inner = cs
        .windows(3)
        .any(|w| w[0].is_alphanumeric() && matches!(w[1], '_' | '.') && w[2].is_alphanumeric());
    camel || digit || inner
}

/// The code-like names of a text, in order, without repeats (a URL, an address or a date is none).
#[must_use]
pub fn names_in(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for w in text.split(|c: char| c.is_whitespace() || ",;:()[]{}\"'!?/`*<>|".contains(c)) {
        let w = w.trim_matches(|c: char| !c.is_alphanumeric());
        if w.contains('@') || w.chars().filter(char::is_ascii_digit).count() * 2 > w.chars().count() {
            continue;
        }
        if code_like(w) && !out.iter().any(|o| o == w) {
            out.push(w.to_string());
        }
    }
    out
}

/// A status shortcode or word of a report cell, named in words.
fn status_word(cell: &str) -> Option<&'static str> {
    let c = cell.trim().to_lowercase();
    let table: [(&str, &str); 14] = [
        (":white_check_mark:", "green (ok)"),
        (":heavy_check_mark:", "green (ok)"),
        (":large_green_circle:", "green (ok)"),
        (":green_circle:", "green (ok)"),
        (":octagonal_sign:", "red (blocked)"),
        (":no_entry_sign:", "red (blocked)"),
        (":no_entry:", "red (blocked)"),
        (":red_circle:", "red (blocked)"),
        (":x:", "red (failed)"),
        (":warning:", "amber (warning)"),
        (":large_yellow_circle:", "amber (warning)"),
        (":yellow_circle:", "amber (warning)"),
        ("✅", "green (ok)"),
        ("❌", "red (failed)"),
    ];
    table
        .iter()
        .find(|(k, _)| c.contains(k))
        .map(|(_, v)| *v)
        .or_else(|| {
            let words = [
                ("blocked", "red (blocked)"),
                ("failed", "red (failed)"),
                ("green", "green (ok)"),
                ("passing", "green (ok)"),
                ("healthy", "green (ok)"),
            ];
            words.iter().find(|(k, _)| c == *k).map(|(_, v)| *v)
        })
}

fn cells(line: &str) -> Option<Vec<String>> {
    let t = line.trim();
    if !(t.starts_with('|') && t.ends_with('|') && t.len() > 2) {
        return None;
    }
    Some(
        t[1..t.len() - 1]
            .split('|')
            .map(|c| c.trim().to_string())
            .collect(),
    )
}

/// A cell that is a link to a thing: the thing's name (its last path part) with the link.
fn cell_text(cell: &str) -> String {
    if cell.starts_with("http") {
        let last = cell.trim_end_matches('/').rsplit('/').next().unwrap_or(cell);
        format!("{last} ({cell})")
    } else {
        cell.to_string()
    }
}

/// The message header of a thread line (`--- <author> @ <timestamp>`): `(author, timestamp)`.
fn header(line: &str) -> Option<(String, String)> {
    let rest = line.strip_prefix("--- ")?;
    let (a, ts) = rest.rsplit_once(" @ ")?;
    let ts = ts.split_whitespace().next().unwrap_or("").to_string();
    (ts.len() >= 10 && ts.as_bytes()[4] == b'-').then(|| (a.trim().to_string(), ts))
}

/// ST-1: the lines of a document's status tables, one row each: `(byte offset, the message time, rendered text)`. A table counts when
/// a header line, a `| --- |` separator and a data line with a status cell follow each other.
#[must_use]
pub fn table_rows(text: &str) -> Vec<(usize, String, String)> {
    let lines: Vec<(usize, &str)> = {
        let mut pos = 0;
        text.split_inclusive('\n')
            .map(|l| {
                let p = pos;
                pos += l.len();
                (p, l.trim_end_matches('\n'))
            })
            .collect()
    };
    let mut out = Vec::new();
    let mut at = String::new();
    let mut title = String::new();
    let mut at_line = 0;
    while at_line < lines.len() {
        let l = lines[at_line].1;
        if let Some((_, ts)) = header(l) {
            at = ts;
            title.clear();
        } else if cells(l).is_none() && !l.trim().is_empty() {
            title = l.trim().to_string();
        }
        if let (Some(head), Some(sep)) = (cells(l), lines.get(at_line + 1).and_then(|n| cells(n.1)))
            && sep
                .iter()
                .all(|c| !c.is_empty() && c.chars().all(|x| matches!(x, '-' | ':' | ' ')))
        {
            let mut next = at_line + 2;
            while let Some(row) = lines.get(next).and_then(|n| cells(n.1)) {
                if let Some(si) = row.iter().position(|c| status_word(c).is_some()) {
                    let mut parts = Vec::new();
                    for (col, cell) in row.iter().enumerate() {
                        let h = head.get(col).map_or("", String::as_str);
                        let v = if col == si {
                            format!("{} ({cell})", status_word(cell).unwrap_or(""))
                        } else {
                            cell_text(cell)
                        };
                        parts.push(if h.is_empty() { v } else { format!("{h}: {v}") });
                    }
                    let lead = if title.is_empty() {
                        "Status table".to_string()
                    } else {
                        title.clone()
                    };
                    let when = if at.is_empty() {
                        String::new()
                    } else {
                        format!(" {at}")
                    };
                    out.push((
                        lines[next].0,
                        at.clone(),
                        format!("{lead}{when}: {}", parts.join("; ")),
                    ));
                }
                next += 1;
            }
            at_line = next;
            continue;
        }
        at_line += 1;
    }
    out
}

/// The text of a `documents.get` result and its document fields.
fn doc_of(g: &Value) -> (&str, &str, &str, &str) {
    let p = |k: &str| g.pointer(k).and_then(Value::as_str).unwrap_or("");
    (
        g.get("text").and_then(Value::as_str).unwrap_or(""),
        p("/document/doc_id"),
        p("/document/date"),
        p("/document/title"),
    )
}

fn clip(t: &str) -> String {
    tks_textnorm::clip_ellipsis(t, TEXT_MAX)
}

/// ST-2: the rows of a document that state `name`'s status: its table lines naming it, else its sentences naming it (at most 2), as
/// `passage` rows marked `status_of`.
#[must_use]
pub fn status_rows(g: &Value, name: &str) -> Vec<Value> {
    let (text, doc, date, title) = doc_of(g);
    let mut out: Vec<Value> = table_rows(text)
        .into_iter()
        .filter(|(_, _, t)| t.contains(name))
        .map(|(o, at, t)| {
            json!({"kind": "passage", "id": format!("{doc}@{o}"), "doc_id": doc, "doc_date": date, "doc_title": title,
                   "date": at.get(..10).unwrap_or(date), "at": at, "text": clip(&t), "status_of": name, "derived": "status_table"})
        })
        .collect();
    if out.is_empty() {
        let mut pos = 0;
        for line in text.split_inclusive('\n') {
            let l = line.trim();
            if l.contains(name) && l.split_whitespace().count() >= 4 && !l.starts_with("Subject:") {
                out.push(json!({"kind": "passage", "id": format!("{doc}@{pos}"), "doc_id": doc, "doc_date": date, "doc_title": title,
                                "text": clip(l), "status_of": name, "derived": "status_line"}));
                if out.len() >= 2 {
                    break;
                }
            }
            pos += line.len();
        }
    }
    out
}

/// ST-3: a message that changes the ticket's own state: resolves or closes it (`Resolving`, `Updating Status to Resolved`, `Resolved
/// as ...`, `closing this ticket`) or pauses its automation (`Pausing after 3 consecutive failed attempts`).
pub fn transition(message: &str) -> Option<&'static str> {
    static CLOSE: OnceLock<Regex> = OnceLock::new();
    static PAUSE: OnceLock<Regex> = OnceLock::new();
    static NOT: OnceLock<Regex> = OnceLock::new();
    let pause = rx(
        &PAUSE,
        r"(?i)\bpaus(?:ed|ing)\b[^.\n]{0,60}\b(?:consecutive|failed|attempts?|retries)\b",
    );
    // a sentence that is the state change itself (`Resolving.`, `**Resolving as transient.**`, `Closing this ticket.`), or a status
    // update to resolved or closed
    let close = rx(
        &CLOSE,
        r"(?i)^\W*(?:resolving|resolved|closing|closed)(?:\s+(?:as\b[^.!\n]{0,40}|(?:this|the)\s+(?:ticket|issue|case|alarm)|it|now|out))?\W*$|\b(?:updating|updated|changed|changing|set(?:ting)?)\s+(?:the\s+)?status\s+(?:to|as)\s+(?:resolved|closed)\b|\bstatus\s*:\s*(?:resolved|closed)\b",
    );
    let not = rx(&NOT, r"(?i)\b(?:not|won't|will|once|until|if|when|re-?open\w*)\b");
    let mut st = None;
    for sent in message.split(['.', '!', '\n']) {
        let t = sent.trim();
        if t.is_empty() {
            continue;
        }
        if pause.is_match(t) {
            return Some("paused");
        }
        if close.is_match(t) && !not.is_match(t) {
            st = Some("resolved");
        }
    }
    st
}

/// ST-3: the question asks about state changes (`close out`, `resolved`, `gave up on`, `paused`).
#[must_use]
pub fn asks_transitions(question: &str) -> bool {
    static CUE: OnceLock<Regex> = OnceLock::new();
    rx(&CUE, r"(?i)\b(?:clos(?:e|ed|es|ing)|resolv\w*|g[ia]ve?\s+up|giving\s+up|paus\w*|stopp?(?:ed|ing)?|finish\w*|wrap\w*\s+up)\b").is_match(question)
}

/// ST-3: the state changes of a ticket document, newest first, as `event` rows (`status` `done`) of their author, dated by the
/// message: `<author> resolved the ticket "<subject>" on <day>: <the message's first line>`.
#[must_use]
pub fn ticket_rows(g: &Value) -> Vec<Value> {
    let (text, doc, date, title) = doc_of(g);
    if !text
        .lines()
        .take(3)
        .any(|l| l.trim().eq_ignore_ascii_case("Source: ticket"))
    {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut cur: Option<(usize, String, String, String)> = None;
    let mut pos = 0;
    let flush = |c: &mut Option<(usize, String, String, String)>, out: &mut Vec<Value>| {
        if let Some((o, author, ts, body)) = c.take()
            && let Some(kind) = transition(&body)
        {
            // the line that says it (a long message states the change at its end)
            let say = body
                .lines()
                .map(str::trim)
                .filter(|l| !l.is_empty())
                .find(|l| transition(l).is_some())
                .unwrap_or("")
                .to_string();
            let author = author.split(" (").next().unwrap_or(&author).to_string();
            let day = ts.get(..10).unwrap_or(date).to_string();
            let first = say.as_str();
            let verb = if kind == "paused" {
                "paused the automation of"
            } else {
                "resolved (closed)"
            };
            out.push(json!({"kind": "commitment", "record_kind": "event", "status": "done", "id": format!("{doc}@{o}"), "doc_id": doc,
                            "doc_date": date, "doc_title": title, "date": day, "owner_surface": author,
                            "text": clip(&format!("{author} {verb} the ticket \"{title}\" on {day}: {first}")), "quote": clip(first),
                            "derived": "ticket_state"}));
        }
    };
    for line in text.split_inclusive('\n') {
        let l = line.trim_end_matches('\n');
        if let Some((a, ts)) = header(l) {
            flush(&mut cur, &mut out);
            cur = Some((pos, a, ts, String::new()));
        } else if let Some(c) = cur.as_mut() {
            c.3.push_str(l);
            c.3.push('\n');
        }
        pos += line.len();
    }
    flush(&mut cur, &mut out);
    out.sort_by_dyn(|a, b| b["date"].as_str().cmp(&a["date"].as_str()));
    out
}

/// ST-4: the lines of a document that hold `id` (at most [`FALLBACK_LINES`]), as `passage` rows.
#[must_use]
pub fn id_lines(g: &Value, id: &str) -> Vec<Value> {
    let (text, doc, date, title) = doc_of(g);
    let mut out = Vec::new();
    let mut pos = 0;
    for line in text.split_inclusive('\n') {
        let l = line.trim();
        if l.contains(id) && !l.starts_with("Subject:") && !l.starts_with("Id:") {
            out.push(json!({"kind": "passage", "id": format!("{doc}@{pos}"), "doc_id": doc, "doc_date": date, "doc_title": title,
                            "text": clip(l), "derived": "text_fallback"}));
            if out.len() >= FALLBACK_LINES {
                break;
            }
        }
        pos += line.len();
    }
    out
}

/// ST-4: the identifiers of a search text that a fallback reads for: code-like names, ticket keys and numbers of 5 digits or more.
#[must_use]
pub fn ids_of_query(text: &str) -> Vec<String> {
    let mut out = names_in(text);
    for w in text.split(|c: char| !c.is_ascii_digit()) {
        if w.len() >= 5 && !out.iter().any(|o| o.contains(w)) {
            out.push(w.to_string());
        }
    }
    out.truncate(STATUS_NAMES);
    out
}

/// ST-4: a `facts.search` result where no row holds the identifier as written, for a text that names an identifier: the lines of the newest documents whose text holds
/// it (at most [`FALLBACK_DOCS`], [`FALLBACK_LINES`] each), as `passage` rows; the result says how many in `text_fallback`, ahead of the search's own rows. Any other result
/// is returned as it came. Bounded: one holders read and at most [`FALLBACK_DOCS`] document reads.
pub fn search_fallback(api: &dyn tks_sdk::Api, req: &Value, result: Value) -> Value {
    let text = req.get("text").and_then(Value::as_str).unwrap_or("");
    let ids = ids_of_query(text);
    if ids.is_empty() || req.get("offset").and_then(Value::as_u64).unwrap_or(0) > 0 {
        return result;
    }
    // a row that holds an identifier as written answers it; a relaxed match on a part of it (`Ticket-61290` for `Ticket-61277`) does not
    let held = result
        .get("rows")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .any(|r| {
            let t = format!(
                "{} {}",
                r.get("text").and_then(Value::as_str).unwrap_or(""),
                r.get("quote").and_then(Value::as_str).unwrap_or("")
            );
            ids.iter().any(|i| t.contains(i.as_str()))
        });
    if held {
        return result;
    }
    let mut hreq = json!({"ids": ids, "limit": FALLBACK_DOCS});
    if let Some(u) = req.get("until").and_then(Value::as_str) {
        hreq["until"] = json!(u);
    }
    let Ok(hs) = api.call(crate::source::HOLDERS_OP, &hreq) else {
        return result;
    };
    let mut rows = Vec::new();
    for h in hs.get("rows").and_then(Value::as_array).into_iter().flatten() {
        let Some(d) = h.get("doc_id").and_then(Value::as_str) else {
            continue;
        };
        let Ok(g) = api.call("documents.get", &json!({"doc_id": d, "include_text": true})) else {
            continue;
        };
        for id in &ids {
            let got = id_lines(&g, id);
            if !got.is_empty() {
                rows.extend(got);
                break;
            }
        }
    }
    if rows.is_empty() {
        return result;
    }
    let mut out = result;
    if let Some(m) = out.as_object_mut() {
        let n = rows.len();
        let rest: Vec<Value> = m
            .get("rows")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let total = m.get("total").and_then(Value::as_u64).unwrap_or(0);
        rows.extend(rest);
        m.insert("total".into(), json!(total + n as u64));
        m.insert("rows".into(), Value::Array(rows));
        m.insert("text_fallback".into(), json!(n));
    }
    out
}
