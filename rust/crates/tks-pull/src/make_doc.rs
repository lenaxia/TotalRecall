//! `tools/pull/make_doc.py`: one pulled item (mail thread, ticket, meeting summary, design document) -> one document file for
//! `tks agent ingest` / `add`, with the exclusion screen (`excludes.toml`). The `possible_hr` keyword screen is gone (DECISIONS HR-0, WP2-3): no document is
//! flagged for HR terms, and an old `hr_keywords.txt` in the config directory is never read.
//! No network code. The pure functions are the conformance functions of area `livews` (`pull.*`).

use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use tks_core::SortDyn;

use crate::html_to_text;
use crate::pyjson::{py_str, str_or_empty, truthy};
use crate::pyrx::{I, Regex};
use crate::pystr::{self, clean_text, one_line};
use crate::tz;

/// What a pull tool refuses (`MakeDocError` / `StateError` of the reference), or a `ValueError` of a date (`invalid_value`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PullError {
    /// bad input or configuration: the reference's `MakeDocError` / `StateError` (`{"refused": true}` in the conformance cases)
    Refused(String),
    /// a `ValueError` outside those (an unreadable date-time)
    Value(String),
}

impl std::fmt::Display for PullError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Refused(m) | Self::Value(m) => f.write_str(m),
        }
    }
}

impl std::error::Error for PullError {}

pub type PResult<T> = Result<T, PullError>;

fn refused<T>(m: impl Into<String>) -> PResult<T> {
    Err(PullError::Refused(m.into()))
}

/// `(source, fidelity, prefix, from)` per kind. A metadata file may override the `Source:` header (`header_source`), the file
/// name prefix (`name_prefix`) and the sender a summary without one gets (`default_from`): an adapter names its own tool.
pub const KINDS: [(&str, &str, &str, &str, &str); 5] = [
    ("design_doc", "design", "DESIGN_DOC", "dd", "unknown"),
    ("email", "email", "RAW_TRANSCRIPT", "em", "unknown"),
    (
        "meeting_summary",
        "meeting-summary",
        "STT_SUMMARY",
        "ms",
        "Meeting Summary",
    ),
    ("ticket", "ticket", "RAW_TRANSCRIPT", "tk", "unknown"),
    ("slack", "slack", "RAW_TRANSCRIPT", "sl", "unknown"),
];
/// The `tks add --kind` values (tks-agent `add::KINDS`; `spec/schemas/adapter/common.schema.json` `$defs/add_kind`).
pub const ADD_KINDS: [&str; 7] = [
    "meeting",
    "transcript",
    "mail",
    "ticket",
    "design",
    "note",
    "slack",
];
/// D18: the add kind of each source kind ([`KINDS`]): what `tks add` files a document of that kind as (tks-agent
/// `add::KIND_ALIASES`; `ticket` and `slack` are add kinds themselves).
pub const ADD_KIND_OF: [(&str, &str); 5] = [
    ("design_doc", "design"),
    ("email", "mail"),
    ("meeting_summary", "meeting"),
    ("ticket", "ticket"),
    ("slack", "slack"),
];

/// D18: the add kind of a source kind.
#[must_use]
pub fn add_kind_of(source_kind: &str) -> Option<&'static str> {
    ADD_KIND_OF.iter().find(|k| k.0 == source_kind).map(|k| k.1)
}

/// The `Source:` word rule of `header_source` and `meta.source` (D18, D19): 1-40 of `a-z 0-9 - _`.
#[must_use]
pub fn short_word(v: &str) -> bool {
    !v.is_empty()
        && v.len() <= 40
        && v.chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_')
}

/// The `name_prefix` rule (D19): 1-4 of `a-z 0-9`.
#[must_use]
pub fn prefix_word(v: &str) -> bool {
    short_word(v) && v.len() <= 4 && !v.contains(['-', '_'])
}

pub const DOC_FLAGS: [&str; 4] = ["possible_hr", "sensitive", "draft", "generated"];
pub const FIDELITIES: [&str; 4] = ["DESIGN_DOC", "RAW_TRANSCRIPT", "STT_SUMMARY", "DERIVED"];
pub const EXIT_OK: u8 = 0;
pub const EXIT_REFUSED: u8 = 2;
pub const EXIT_EXCLUDED: u8 = 4;
pub const EXIT_KNOWN: u8 = 5;

static ISO_DAY: LazyLock<Regex> = LazyLock::new(|| Regex::constant(r"\d{4}-\d{2}-\d{2}", 0));
static RECEIVED: LazyLock<Regex> = LazyLock::new(|| {
    Regex::constant(
        r"(\d{4})-(\d{2})-(\d{2})[T ](\d{2}):(\d{2})(?::(\d{2}))?(?:\.\d+)?\s*(Z|[+-]\d{2}:?\d{2})?",
        0,
    )
});
static QUOTE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::constant(
        r"(?m)^(From|Von|De):[ \t]*.+\n(?:(?:Sent|Date|To|Cc|Subject|Gesendet)\b.*\n?){1,2}",
        0,
    )
});

fn chars(s: &str) -> Vec<char> {
    s.chars().collect()
}

/// `int(s)` of a run of decimal digits (`\d` also matches non-ASCII digits; their value is the digit's).
fn py_int(s: &str) -> i64 {
    s.chars().fold(0i64, |acc, c| {
        let d = c.to_digit(10).map_or_else(|| decimal_value(c), i64::from);
        acc.saturating_mul(10).saturating_add(d)
    })
}

/// The value of a non-ASCII decimal digit (Unicode Nd digits come in runs of ten from ZERO).
fn decimal_value(c: char) -> i64 {
    let mut zero = u32::from(c);
    let mut v = 0;
    while v < 9 && zero > 0 && char::from_u32(zero - 1).is_some_and(crate::pyrx::is_decimal) {
        zero -= 1;
        v += 1;
    }
    v
}

fn calendar_ok(y: i64, m: i64, d: i64) -> bool {
    (1..=9999).contains(&y) && (1..=12).contains(&m) && d >= 1 && d <= tz::month_days(y, m)
}

/// `make_doc.header_lines`: the five header lines of every corpus document, the `extra` lines that have a value, one blank line.
pub fn header_lines(
    source: &str,
    doc_id: &str,
    subject: &str,
    sender: &str,
    date: &str,
    extra: &[(&str, String)],
) -> PResult<String> {
    if !ISO_DAY.full(date) {
        return refused(format!("date must be YYYY-MM-DD, not {date:?}"));
    }
    let c = chars(date);
    let (y, m, d) = (
        py_int(&c[0..4].iter().collect::<String>()),
        py_int(&c[5..7].iter().collect::<String>()),
        py_int(&c[8..10].iter().collect::<String>()),
    );
    if !calendar_ok(y, m, d) {
        return refused(format!("{date:?} is not a calendar day"));
    }
    let sender = one_line(sender);
    let mut out = format!(
        "Source: {}\nId: {}\nSubject: {}\nFrom: {}\nDate: {date}\n",
        one_line(source),
        one_line(doc_id),
        one_line(subject),
        if sender.is_empty() { "unknown" } else { &sender }
    );
    for (n, v) in extra {
        let v = one_line(v);
        if !v.is_empty() {
            let _ = writeln!(out, "{n}: {v}");
        }
    }
    out.push('\n');
    Ok(out)
}

/// `make_doc.local_date`: `2026-03-28T01:30:00Z` -> `2026-03-27` in the zone `tz` (default `America/Los_Angeles`).
pub fn local_date(received_at: &str, tzname: &str) -> PResult<String> {
    let t = chars(pystr::strip(received_at));
    let Some(m) = RECEIVED.fullmatch(&t) else {
        return Err(PullError::Value(format!("not an ISO date-time: {received_at:?}")));
    };
    let g = |i: usize| m.text(&t, i);
    let num = |i: usize| g(i).map_or(0, |s| py_int(&s));
    let (y, mo, d, h, mi, se) = (num(1), num(2), num(3), num(4), num(5), num(6));
    if !(1..=9999).contains(&y) {
        return Err(PullError::Value(format!("year {y} is out of range")));
    }
    if !(1..=12).contains(&mo) {
        return Err(PullError::Value("month must be in 1..12".into()));
    }
    if d < 1 || d > tz::month_days(y, mo) {
        return Err(PullError::Value("day is out of range for month".into()));
    }
    if h > 23 || mi > 59 || se > 59 {
        return Err(PullError::Value("time out of range".into()));
    }
    let Some(mut ts) = tz::civil_secs(y, mo, d, h, mi, se) else {
        return Err(PullError::Value("time out of range".into()));
    };
    if let Some(zone) = g(7)
        && zone != "Z"
    {
        let zc = chars(&zone);
        let sign = if zc[0] == '+' { -1 } else { 1 };
        let hh = py_int(&zc[1..3].iter().collect::<String>());
        let mm = py_int(&zc[zc.len() - 2..].iter().collect::<String>());
        ts += sign * (hh * 3600 + mm * 60);
    }
    let (uy, _, _) = tz::civil_from_days(ts.div_euclid(86_400));
    if !(1..=9999).contains(&uy) {
        return Err(PullError::Value("date value out of range".into()));
    }
    let zone = tz::Zone::load(tzname)
        .ok_or_else(|| PullError::Value(format!("No time zone found with key {tzname}")))?;
    let local = ts + zone.offset_at(ts, uy);
    let (ly, lm, ld) = tz::civil_from_days(local.div_euclid(86_400));
    Ok(format!("{ly:04}-{lm:02}-{ld:02}"))
}

/// `make_doc.cut_quote`: the text above the first quoted `From:` / `Sent:` header block.
#[must_use]
pub fn cut_quote(text: &str) -> String {
    let t = chars(text);
    match QUOTE.search(&t) {
        Some(m) => t[..m.start()].iter().collect(),
        None => text.to_string(),
    }
}

/// `clean_text(x)` of a JSON value (`None` / missing -> "").
fn clean_v(v: Option<&Value>) -> String {
    clean_text(&str_or_empty(v))
}

fn one_v(v: Option<&Value>) -> String {
    one_line(&str_or_empty(v))
}

/// `make_doc.compose_email_thread`: one block per message, newest first.
#[must_use]
pub fn compose_email_thread(messages: &[Value]) -> String {
    let mut ms: Vec<&Value> = messages.iter().collect();
    ms.sort_by_key_dyn(|a| std::cmp::Reverse(str_or_empty(a.get("at"))));
    let blocks: Vec<String> = ms
        .into_iter()
        .map(|m| {
            let keep = cut_quote(&clean_v(m.get("text")));
            let keep = pystr::strip_chars(&keep, "\n ");
            let sender = one_v(m.get("sender"));
            format!(
                "--- {} @ {}\n{}",
                if sender.is_empty() { "unknown" } else { &sender },
                one_v(m.get("at")),
                if keep.is_empty() { "(no body text)" } else { keep }
            )
        })
        .collect();
    blocks.join("\n\n")
}

/// SL-4: a Slack conversation, one block per message OLDEST first (chat is read in order), in the mail tool's separator form
/// `--- Last, First <address> @ <Pacific ISO time>`; a bot's message ends its separator with `(bot)` (the separator's label slot,
/// as a ticket's `(correspondence)`), so the correspondence rules read the author and the message date.
#[must_use]
pub fn compose_slack(messages: &[Value]) -> String {
    let mut ms: Vec<&Value> = messages.iter().collect();
    ms.sort_by_key_dyn(|a| str_or_empty(a.get("at")));
    ms.into_iter()
        .map(|m| {
            let text = clean_v(m.get("text"));
            let sender = one_v(m.get("sender"));
            let label = match m.get("label").and_then(Value::as_str) {
                Some(l) if !l.is_empty() => format!(" ({})", one_line(l)),
                _ => String::new(),
            };
            format!(
                "--- {} @ {}{label}\n{}",
                if sender.is_empty() { "unknown" } else { &sender },
                one_v(m.get("at")),
                if text.is_empty() { "(no text)" } else { &text }
            )
        })
        .collect::<Vec<_>>()
        .join("\n\n")
}

/// `make_doc.compose_ticket`: the description, then `--- author @ at (type)` blocks in time order.
#[must_use]
pub fn compose_ticket(description: &str, entries: &[Value]) -> String {
    let mut parts = Vec::new();
    let d = clean_text(description);
    if !d.is_empty() {
        parts.push(d);
    }
    let mut es: Vec<&Value> = entries.iter().collect();
    es.sort_by_key_dyn(|a| str_or_empty(a.get("at")));
    for e in es {
        let typ = e
            .get("type")
            .and_then(Value::as_str)
            .filter(|t| matches!(*t, "correspondence" | "worklog"))
            .unwrap_or("correspondence");
        let author = one_v(e.get("author"));
        let text = clean_v(e.get("text"));
        parts.push(format!(
            "--- {} @ {} ({typ})\n{}",
            if author.is_empty() { "unknown" } else { &author },
            one_v(e.get("at")),
            if text.is_empty() { "(no text)" } else { &text }
        ));
    }
    parts.join("\n\n")
}

/// The parsed `excludes.toml`.
#[derive(Debug, Clone, Default)]
pub struct Excludes {
    ids: Vec<String>,
    phrases: Vec<String>,
    subjects: Vec<(usize, Regex)>,
    topics: Vec<(String, Regex)>,
    pub(crate) secrets: Vec<(String, Regex)>,
}

/// D19: a `name = regular expression` table; every value is a string that compiles, else the refusal names `<key>.<name>`.
fn table_sorted(key: &str, v: Option<&Value>, flags: u8) -> PResult<Vec<(String, Regex)>> {
    let Some(Value::Object(m)) = v else {
        return Ok(Vec::new());
    };
    let mut items: Vec<(&String, &Value)> = m.iter().collect();
    items.sort_by_dyn(|a, b| a.0.cmp(b.0));
    items
        .into_iter()
        .map(|(n, p)| {
            let Some(p) = p.as_str() else {
                return refused(format!("excludes: {key}.{n} must be a string"));
            };
            Regex::new(p, flags)
                .map(|r| (n.clone(), r))
                .or_else(|_| refused(format!("excludes: {key}.{n} is not a valid regular expression")))
        })
        .collect()
}

/// `make_doc.parse_excludes`. D19: every entry is a string (a number or `true` is refused, not read as its text) and every pattern
/// (`subjects`, `[topics]`, `[secrets]`) compiles; a refusal names the key and the entry (`subjects[2]`, `secrets.api_key`), never
/// the pattern.
pub fn parse_excludes(d: &Value) -> PResult<Excludes> {
    let Value::Object(m) = d else {
        return refused("excludes: not a table");
    };
    let allowed = ["ids", "phrases", "subjects", "topics", "secrets"];
    let mut bad: Vec<&String> = m.keys().filter(|k| !allowed.contains(&k.as_str())).collect();
    bad.sort_dyn();
    if !bad.is_empty() {
        let b: Vec<&str> = bad.iter().map(|s| s.as_str()).collect();
        return refused(format!(
            "excludes: unknown key(s) {} (allowed: ids, phrases, secrets, subjects, topics)",
            b.join(", ")
        ));
    }
    for k in ["ids", "phrases", "subjects"] {
        if m.get(k).is_some_and(|v| !v.is_array()) {
            return refused(format!("excludes: `{k}` must be a list of strings"));
        }
    }
    for k in ["topics", "secrets"] {
        if m.get(k).is_some_and(|v| !v.is_object()) {
            return refused(format!(
                "excludes: `{k}` must be a table of name = regular expression"
            ));
        }
    }
    let list = |k: &str| -> PResult<Vec<String>> {
        m.get(k)
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .enumerate()
            .map(|(i, x)| match x {
                Value::String(s) => Ok(s.clone()),
                _ => refused(format!("excludes: {k}[{i}] must be a string")),
            })
            .collect()
    };
    let mut subjects = Vec::new();
    for (i, p) in list("subjects")?.into_iter().enumerate() {
        match Regex::new(&p, I) {
            Ok(r) => subjects.push((i, r)),
            Err(_) => {
                return refused(format!(
                    "excludes: subjects[{i}] is not a valid regular expression"
                ));
            }
        }
    }
    let topics = table_sorted("topics", m.get("topics"), I)?;
    let secrets = table_sorted("secrets", m.get("secrets"), 0)?;
    Ok(Excludes {
        ids: list("ids")?,
        phrases: list("phrases")?,
        subjects,
        topics,
        secrets,
    })
}

fn ascii_alnum_at(t: &[char], i: Option<usize>) -> bool {
    i.and_then(|i| t.get(i)).is_some_and(char::is_ascii_alphanumeric)
}

/// `re.search(r"(?<![A-Za-z0-9])" + re.escape(needle) + r"(?![A-Za-z0-9])", hay)`.
fn bounded_find(hay: &[char], needle: &[char]) -> bool {
    if needle.len() > hay.len() {
        return false;
    }
    (0..=hay.len() - needle.len()).any(|s| {
        hay[s..s + needle.len()] == needle[..]
            && !ascii_alnum_at(hay, s.checked_sub(1))
            && !ascii_alnum_at(hay, Some(s + needle.len()))
    })
}

/// `make_doc.match_excludes`: the reason a document is excluded (`id:`, `subject:`, `phrase:`, `topic:`, `secret:`), or `None`.
#[must_use]
pub fn match_excludes(rules: &Excludes, keys: &[String], subject: &str, text: &str) -> Option<String> {
    let low_keys: Vec<String> = keys
        .iter()
        .filter(|k| !k.is_empty())
        .map(|k| k.to_lowercase())
        .collect();
    let hay = format!("{subject}\n{text}");
    let low = hay.to_lowercase();
    let lowc = chars(&low);
    for i in &rules.ids {
        let il = i.to_lowercase();
        if low_keys.contains(&il) || bounded_find(&lowc, &chars(&il)) {
            return Some(format!("id:{i}"));
        }
    }
    let sc = chars(subject);
    for (i, rx) in &rules.subjects {
        if rx.search(&sc).is_some() {
            return Some(format!("subject:{i}"));
        }
    }
    for p in &rules.phrases {
        if low.contains(&p.to_lowercase()) {
            return Some(format!("phrase:{p}"));
        }
    }
    let hc = chars(&hay);
    for (n, rx) in &rules.topics {
        if rx.search(&hc).is_some() {
            return Some(format!("topic:{n}"));
        }
    }
    for (n, rx) in &rules.secrets {
        if rx.search(&hc).is_some() {
            return Some(format!("secret:{n}"));
        }
    }
    None
}

/// `make_doc.known_decision`: `None` = write it; else `known_immutable` or `unchanged_since`.
#[must_use]
pub fn known_decision(kind: &str, meta: &Value, entry: Option<&Value>) -> Option<&'static str> {
    let entry = entry.filter(|e| truthy(e))?;
    if kind == "meeting_summary" {
        return Some("known_immutable");
    }
    let upd = pystr::head(&str_or_empty(meta.get("updated")), 10);
    let modified = entry.get("modified").filter(|v| truthy(v));
    if ISO_DAY.full(&upd)
        && let Some(md) = modified
        && upd < pystr::head(&py_str(md), 10)
    {
        return Some("unchanged_since");
    }
    None
}

fn msg_text(m: &Value) -> String {
    match m.get("html").filter(|v| truthy(v)) {
        Some(h) => html_to_text::convert(&py_str(h)),
        None => str_or_empty(m.get("text")),
    }
}

#[allow(clippy::too_many_lines)] // one function, as in the reference, so the order of the checks is the reference's
/// `make_doc.build_document`: -> `{excluded, text, front, flags, hr_hits, name, skip, source_key}` (and `raw` is not kept).
pub fn build_document(meta: &Value, rules: Option<&Excludes>, known: Option<&Value>) -> PResult<Value> {
    let kind = meta.get("kind").and_then(Value::as_str).unwrap_or("");
    let Some(&(_, ksource, kfid, kprefix, kfrom)) = KINDS.iter().find(|k| k.0 == kind) else {
        return refused("kind must be one of design_doc, email, meeting_summary, ticket, slack");
    };
    let word = |k: &str, re: &dyn Fn(&str) -> bool| -> PResult<Option<String>> {
        match meta.get(k) {
            None | Some(Value::Null) => Ok(None),
            Some(Value::String(v)) if re(v) => Ok(Some(v.clone())),
            Some(_) => refused(format!("{k} must be a short word (a-z, 0-9, -, _)")),
        }
    };
    let ksource = word("header_source", &short_word)?.unwrap_or_else(|| ksource.to_string());
    let kprefix = word("name_prefix", &prefix_word)?.unwrap_or_else(|| kprefix.to_string());
    // D18: `meta.source` (the `Source:` line, before `header_source`) follows the same word rule, and the document's kind is the
    // front-matter `kind` (the source's `add_kind`, else the add kind of `meta.kind`), never a guess from that word
    let msource = word("source", &short_word)?;
    let add_kind = match meta.get("add_kind") {
        None | Some(Value::Null) => add_kind_of(kind).unwrap_or("design").to_string(),
        Some(Value::String(k)) if ADD_KINDS.contains(&k.as_str()) => k.clone(),
        Some(_) => return refused(format!("add_kind must be one of {}", ADD_KINDS.join(", "))),
    };
    let kfrom = match meta.get("default_from") {
        None | Some(Value::Null) => kfrom.to_string(),
        Some(Value::String(v)) if !v.contains('\n') && !pystr::strip(v).is_empty() => {
            pystr::strip(v).to_string()
        }
        Some(_) => return refused("default_from must be one non-empty line"),
    };
    // D47: the automation facts have their types (spec/schemas/adapter/document_meta.schema.json)
    for k in ["automated", "addressed_to_owner"] {
        if meta.get(k).is_some_and(|v| !v.is_boolean()) {
            return refused(format!("{k} must be true or false"));
        }
    }
    if meta
        .get("to")
        .is_some_and(|v| !v.as_array().is_some_and(|a| a.iter().all(Value::is_string)))
    {
        return refused("to must be a list of text");
    }
    if meta.get("created_at").is_some_and(|v| !v.is_string()) {
        return refused("created_at must be an ISO time");
    }

    let key = match meta.get("external_key") {
        Some(Value::String(k)) if !pystr::strip(k).is_empty() && !k.contains('\n') => {
            pystr::strip(k).to_string()
        }
        _ => return refused("external_key is required (one line)"),
    };
    let date = match meta.get("date").filter(|v| truthy(v)) {
        Some(d) => py_str(d),
        None => match meta.get("received_at").filter(|v| truthy(v)) {
            Some(r) => {
                let tzn = meta
                    .get("tz")
                    .filter(|v| truthy(v))
                    .map_or_else(|| "America/Los_Angeles".to_string(), py_str);
                local_date(&py_str(r), &tzn)?
            }
            None => return refused("date (YYYY-MM-DD) or received_at (ISO UTC) is required"),
        },
    };
    let subject = meta
        .get("subject")
        .filter(|v| truthy(v))
        .or_else(|| meta.get("title").filter(|v| truthy(v)))
        .map_or_else(String::new, py_str);
    let mut sender = meta
        .get("from")
        .filter(|v| truthy(v))
        .map_or_else(|| kfrom.clone(), py_str);
    if kind == "ticket"
        && let Some(r) = meta.get("requester").filter(|v| truthy(v))
    {
        sender = format!("{sender} (requester: {})", one_line(&py_str(r)));
    }
    let empty = Vec::new();
    let (body, raw_parts): (String, Vec<String>) = match kind {
        "email" => {
            let msgs_in = meta.get("messages").and_then(Value::as_array).unwrap_or(&empty);
            let msgs: Vec<Value> = msgs_in
                .iter()
                .map(|m| json!({"sender": m.get("sender").cloned().unwrap_or(Value::Null), "at": m.get("at").cloned().unwrap_or(Value::Null), "text": msg_text(m)}))
                .collect();
            if msgs.is_empty() {
                return refused("email: `messages` is required");
            }
            let raw = msgs_in
                .iter()
                .map(|m| {
                    m.get("text")
                        .filter(|v| truthy(v))
                        .or_else(|| m.get("html").filter(|v| truthy(v)))
                        .map_or_else(String::new, py_str)
                })
                .collect();
            (compose_email_thread(&msgs), raw)
        }
        "ticket" => {
            let desc = match meta.get("description_html").filter(|v| truthy(v)) {
                Some(h) => html_to_text::convert(&py_str(h)),
                None => str_or_empty(meta.get("description")),
            };
            let ents_in = meta.get("entries").and_then(Value::as_array).unwrap_or(&empty);
            let ents: Vec<Value> = ents_in
                .iter()
                .map(|e| {
                    json!({"author": e.get("author").cloned().unwrap_or(Value::Null), "at": e.get("at").cloned().unwrap_or(Value::Null),
                           "type": e.get("type").cloned().unwrap_or(Value::Null), "text": msg_text(e)})
                })
                .collect();
            let mut raw = vec![desc.clone()];
            raw.extend(ents_in.iter().map(|e| {
                e.get("text")
                    .filter(|v| truthy(v))
                    .or_else(|| e.get("html").filter(|v| truthy(v)))
                    .map_or_else(String::new, py_str)
            }));
            (compose_ticket(&desc, &ents), raw)
        }
        "slack" => {
            let msgs = meta.get("messages").and_then(Value::as_array).unwrap_or(&empty);
            if msgs.is_empty() {
                return refused("slack: `messages` is required");
            }
            let raw = msgs.iter().map(|m| str_or_empty(m.get("text"))).collect();
            (compose_slack(msgs), raw)
        }
        _ => {
            let body = match meta.get("body_html").filter(|v| truthy(v)) {
                Some(h) => clean_text(&html_to_text::convert(&py_str(h))),
                None => clean_v(meta.get("body_text")),
            };
            (
                body,
                vec![
                    str_or_empty(meta.get("body_text")),
                    str_or_empty(meta.get("body_html")),
                ],
            )
        }
    };
    if pystr::strip(&body).is_empty() {
        return refused("the document has no text");
    }
    let extra: Vec<(&str, String)> = if kind == "ticket" {
        vec![
            ("Assignee", str_or_empty(meta.get("assignee"))),
            ("Requester", str_or_empty(meta.get("requester"))),
        ]
    } else if kind == "slack" {
        vec![
            ("Channel", str_or_empty(meta.get("channel"))),
            ("Url", str_or_empty(meta.get("url"))),
        ]
    } else {
        Vec::new()
    };
    // D47: the item's creation time, the anchor of a relative deadline (`within 7 days`) the asks view reads
    let mut extra = extra;
    if let Some(c) = meta.get("created_at").filter(|v| v.is_string() && truthy(v)) {
        extra.push(("Created", py_str(c)));
    }
    // D51: the item's current status and who resolved it when; D49: a ticket's group or queue (a readable requester)
    for (k, line) in [
        ("group", "Group"),
        ("status", "Status"),
        ("resolved_by", "Resolved by"),
        ("resolved_at", "Resolved at"),
    ] {
        if (k != "group" || kind == "ticket")
            && let Some(v) = meta.get(k).filter(|v| v.is_string() && truthy(v))
        {
            extra.push((line, py_str(v)));
        }
    }
    let source = msource.unwrap_or_else(|| ksource.clone());
    let id = meta
        .get("id")
        .filter(|v| truthy(v))
        .map_or_else(|| key.clone(), py_str);
    let header = header_lines(&source, &id, &subject, &sender, &date, &extra)?;
    // SEC-1: meeting-bridge credentials never reach the document, the exclusion check or the HR screen
    let (text, redacted) = crate::redact::redact_secrets(&format!("{header}{body}\n"));
    let raw_parts: Vec<String> = raw_parts
        .into_iter()
        .map(|p| crate::redact::redact_secrets(&p).0)
        .collect();
    let mut keys = vec![key.clone(), str_or_empty(meta.get("id"))];
    if let Some(a) = meta.get("aliases").and_then(Value::as_array) {
        keys.extend(a.iter().filter(|x| truthy(x)).map(py_str));
    }
    let mut hay_parts = vec![text.clone()];
    hay_parts.extend(raw_parts.into_iter().filter(|p| !p.is_empty()));
    let hay = hay_parts.join("\n");
    let reason = rules.and_then(|r| match_excludes(r, &keys, &subject, &hay));
    let fid = meta
        .get("fidelity")
        .filter(|v| truthy(v))
        .map_or_else(|| kfid.to_string(), py_str);
    if !FIDELITIES.contains(&fid.as_str()) {
        return refused("fidelity must be one of DESIGN_DOC, RAW_TRANSCRIPT, STT_SUMMARY, DERIVED");
    }
    let mut flags: Vec<String> = meta
        .get("flags")
        .filter(|v| truthy(v))
        .and_then(Value::as_array)
        .map(|a| a.iter().map(py_str).collect())
        .unwrap_or_default();
    flags.sort_dyn();
    flags.dedup();
    let bad: Vec<&String> = flags
        .iter()
        .filter(|f| !DOC_FLAGS.contains(&f.as_str()))
        .collect();
    if !bad.is_empty() {
        let b: Vec<&str> = bad.iter().map(|s| s.as_str()).collect();
        return refused(format!(
            "unknown document flag(s) {} (allowed: {})",
            b.join(", "),
            DOC_FLAGS.join(", ")
        ));
    }
    // HR-0 (2026-12-20): the possible_hr keyword screen is removed. No document is flagged for HR terms, a `possible_hr` flag a
    // caller still passes is dropped, and `hr_hits` stays in the answer as an empty list for the callers that read it.
    let hits: Vec<String> = Vec::new();
    flags.retain(|f| f != "possible_hr");
    let known_get = |k: &str| known.and_then(|m| m.get(k)).filter(|v| truthy(v));
    let entry = known_get(&key).or_else(|| known_get(&str_or_empty(meta.get("id"))));
    let skip = known_decision(kind, meta, entry);
    let ek = entry
        .and_then(|e| e.get("external_key"))
        .filter(|v| truthy(v))
        .map_or_else(|| key.clone(), py_str);
    let mut front = Map::new();
    front.insert("external_key".into(), json!(ek));
    front.insert("date".into(), json!(date));
    front.insert("fidelity".into(), json!(fid));
    front.insert("kind".into(), json!(add_kind));
    front.insert("flags".into(), json!(flags));
    front.insert("title".into(), json!(one_line(&subject)));
    let digest = hex::encode(&Sha256::digest(key.as_bytes())[..4]);
    let name = format!("{kprefix}-{}-{digest}.md", date.replace('-', ""));
    let mut out = json!({"excluded": reason, "text": if reason.is_some() { String::new() } else { text }, "front": front, "flags": flags,
              "hr_hits": hits, "name": name, "skip": skip, "source_key": key});
    if redacted > 0 {
        out["redacted"] = json!(redacted);
    }
    Ok(out)
}

mod hex {
    use std::fmt::Write as _;

    pub fn encode(b: &[u8]) -> String {
        b.iter().fold(String::new(), |mut s, x| {
            let _ = write!(s, "{x:02x}");
            s
        })
    }
}

pub use hex::encode as hex_encode;

/// The front matter `tks agent ingest` reads and strips.
#[must_use]
pub fn front_matter(front: &Value) -> String {
    let g = |k: &str| str_or_empty(front.get(k));
    let mut lines = vec![
        "---".to_string(),
        format!("external_key: {}", fm_value(&g("external_key"))),
        format!("date: {}", g("date")),
        format!("fidelity: {}", g("fidelity")),
    ];
    // D18: the add kind, read by `tks add` before any header word
    let k = g("kind");
    if !k.is_empty() {
        lines.push(format!("kind: {k}"));
    }
    if let Some(f) = front
        .get("flags")
        .and_then(Value::as_array)
        .filter(|a| !a.is_empty())
    {
        lines.push(format!(
            "flags: {}",
            f.iter().map(py_str).collect::<Vec<_>>().join(", ")
        ));
    }
    let t = g("title");
    if !t.is_empty() {
        lines.push(format!("title: {}", fm_value(&t)));
    }
    lines.push("---".into());
    lines.join("\n") + "\n"
}

/// WSC-9: a front-matter value that starts or ends with a quote character is written in single quotes (a `'` inside doubled),
/// so the reader, which removes one matching pair of quotes, gives back exactly the value; any other value is written as is.
#[must_use]
pub fn fm_value(v: &str) -> String {
    if v.starts_with(['\'', '"']) || v.ends_with(['\'', '"']) {
        format!("'{}'", v.replace('\'', "''"))
    } else {
        v.to_string()
    }
}

// ------------------------------------------------------------------------------------------------ files

/// `make_doc.load_config`: the exclusions of a config directory (HR-0: the keyword screen is gone).
pub fn load_config(config_dir: &Path) -> PResult<Excludes> {
    let ex_path = config_dir.join("excludes.toml");
    if !ex_path.is_file() {
        return refused(format!(
            "{} does not exist (the policy files live in the live workspace's config directory)",
            ex_path.display()
        ));
    }
    let ex_text = std::fs::read_to_string(&ex_path)
        .map_err(|e| PullError::Refused(format!("{}: {e}", ex_path.display())))?;
    let ex = crate::toml::loads(&ex_text)
        .map_err(|e| PullError::Refused(format!("{}: not valid TOML ({e})", ex_path.display())))?;
    // HR-0: `hr_keywords.txt` is no longer read (an old file may stay in the config directory)
    parse_excludes(&ex)
}

/// Write `path` atomically, mode 0600; a directory this call creates gets mode 0700 ([`tks_core::fsio::write_atomic`]).
pub fn write_private(path: &Path, data: &str) -> std::io::Result<()> {
    tks_core::fsio::write_atomic(
        path,
        data.as_bytes(),
        tks_core::fsio::Atomic {
            private: true,
            sync: false,
        },
    )
    .map_err(|e| e.error)
}

/// Append one line to a private (0600) file: the exclusion log and the run logs, through the shared JSON-lines append (D04: a torn
/// last line is moved aside first).
pub fn append_private(path: &Path, line: &str) -> std::io::Result<()> {
    tks_core::jsonl::append(
        path,
        line.as_bytes(),
        tks_core::jsonl::Opts {
            private: true,
            sync: false,
        },
    )
    .map(|_| ())
}

/// GE-1 (gate-eyes): the instant `TKS_FIXED_NOW=YYYY-MM-DDTHH:MM:SSZ` pins (the clock of the gate's `tks daily` replay); `None`
/// when it is unset or not of that form. GEC-1: `tks_store::fixed_now` itself, the one parser (trimmed, strict form and ranges), so
/// a value the store refuses pins nothing here either.
#[must_use]
pub fn fixed_now() -> Option<i64> {
    tks_store::fixed_now()
}

/// Now in UTC as `YYYY-MM-DDTHH:MM:SSZ` ([`fixed_now`] when it is set).
#[must_use]
pub fn utc_now_iso() -> String {
    if let Some(t) = fixed_now() {
        return iso_of(t);
    }
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    iso_of(i64::try_from(secs).unwrap_or(0))
}

/// `YYYY-MM-DDTHH:MM:SSZ` of a Unix time.
#[must_use]
pub fn iso_of(secs: i64) -> String {
    let (y, m, d) = tz::civil_from_days(secs.div_euclid(86_400));
    let r = secs.rem_euclid(86_400);
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z",
        r / 3600,
        r % 3600 / 60,
        r % 60
    )
}

/// `make_doc.make`: build, screen and write one document. -> `{"status": "written"|"excluded"|"skipped", ...}` (no text).
pub fn make(
    meta: &Value,
    out_dir: &Path,
    config_dir: &Path,
    log: Option<&Path>,
    now: Option<&str>,
    known: Option<&Value>,
) -> PResult<Value> {
    let ex = load_config(config_dir)?;
    let doc = build_document(meta, Some(&ex), known)?;
    if let Some(reason) = doc["excluded"].as_str() {
        let log_path = log.map_or_else(|| config_dir.join("excluded.log.jsonl"), Path::to_path_buf);
        let line = crate::pyjson::sorted().dumps(&json!({"at": now.map_or_else(utc_now_iso, str::to_string), "kind": meta["kind"], "key": doc["source_key"], "reason": reason}));
        append_private(&log_path, &format!("{line}\n"))
            .map_err(|e| PullError::Refused(format!("{}: {e}", log_path.display())))?;
        return Ok(json!({"status": "excluded", "key": doc["source_key"], "reason": reason}));
    }
    if let Some(skip) = doc["skip"].as_str() {
        return Ok(
            json!({"status": "skipped", "key": doc["source_key"], "reason": skip, "document": doc["front"]["external_key"]}),
        );
    }
    let path: PathBuf = out_dir.join(doc["name"].as_str().unwrap_or("doc.md"));
    let text = doc["text"].as_str().unwrap_or("");
    write_private(&path, &(front_matter(&doc["front"]) + text))
        .map_err(|e| PullError::Refused(format!("{}: {e}", path.display())))?;
    Ok(
        json!({"status": "written", "path": path.to_string_lossy(), "key": doc["front"]["external_key"], "date": doc["front"]["date"],
              "flags": doc["flags"], "hr_hits": doc["hr_hits"], "chars": pystr::clen(text)}),
    )
}

#[cfg(test)]
mod d51_tests {
    use serde_json::json;

    /// D51 / D49: an item's status, who resolved it and when, and a ticket's group are header lines of the document; absent or
    /// not text, no line.
    #[test]
    fn status_and_group_lines() {
        let meta = json!({"kind": "ticket", "external_key": "QT-5", "date": "2030-04-09", "from": "Intake System",
                          "description": "Please confirm.", "entries": [], "group": "review-queue", "status": "Resolved",
                          "resolved_by": "Ashby, Nell", "resolved_at": "2030-04-09T17:00:00Z"});
        let d = super::build_document(&meta, None, None).unwrap();
        let t = d["text"].as_str().unwrap();
        let head = t.split("\n\n").next().unwrap();
        for l in [
            "Group: review-queue",
            "Status: Resolved",
            "Resolved by: Ashby, Nell",
            "Resolved at: 2030-04-09T17:00:00Z",
        ] {
            assert!(head.lines().any(|x| x == l), "{l} in {head}");
        }
        let mail = json!({"kind": "email", "external_key": "m-9", "date": "2030-04-09", "group": "ignored", "status": {"x": 1},
                          "messages": [{"sender": "a", "at": "2030-04-09T10:00:00Z", "text": "hello"}]});
        let t = super::build_document(&mail, None, None).unwrap()["text"]
            .as_str()
            .unwrap()
            .to_string();
        assert!(!t.contains("Group:") && !t.contains("Status:"), "{t}");
    }
}
