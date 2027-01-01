//! Per-author blocks of tickets, e-mail threads and chats (port of the `correspondence_blocks` section of `tks/layouts.py`, D58).
//!
//! [`correspondence_blocks`] finds the blocks; [`author_at`] says who wrote a character span and when, so that code (never a model) can
//! use the author of a first-person sentence (`tks_owner_rule::infer`) and the date of the block as the anchor of relative dates.
//! Quoted text (`wrote`, `mail_header`, `quote`) is a child block with `quoted = true`: it is never attributed to the enclosing
//! block's author. Not a prompt hint: it is not one of the layout detectors.
//!
//! The patterns are the reference's own (generated into `correspondence_data.rs`) and run on `crate::pyre`, the Python-`re`
//! compatible engine (lookaround, scoped `(?i:...)` flags, lazy repeats). Offsets are code points of the newline-normalised text.

#![allow(clippy::too_many_lines, clippy::many_single_char_names)] // as in `tks-chunker`, where this module was written

use crate::correspondence_data as data;
use crate::correspondence_data::{NOT_PEOPLE, TOPIC_WORDS};
use crate::is_iso_date_str;
use crate::pyre::{Caps, Regex};
use serde_json::{Value, json};
use std::sync::OnceLock;
use tks_core::Fault;
use tks_core::SortDyn;
use tks_textnorm::{is_alnum, is_py_space, normalize_newlines};

/// `SYSTEM_AUTHOR_CONFIDENCE`.
pub const SYSTEM_AUTHOR_CONFIDENCE: f64 = 0.4;

/// `STYLE_CONFIDENCE`.
fn style_confidence(style: &str) -> f64 {
    match style {
        "separator" | "quote" => 0.9,
        "comment" | "chat" => 0.75,
        _ => 0.8, // wrote, mail_header
    }
}

/// One per-author block (or one quoted region). Offsets are code points of the analysed (newline-normalised) text.
#[derive(Debug, Clone, PartialEq)]
pub struct Block {
    /// first character of the header line
    pub start: usize,
    /// end of the header text (the chat prefix, or the whole header line)
    pub header_end: usize,
    /// first character of the body
    pub body_start: usize,
    /// exclusive end (next top-level header, or the end of the parent / text)
    pub end: usize,
    /// as the header writes it (`None`: a quoted region without a named author)
    pub author: Option<String>,
    /// ISO day of the header timestamp, as written (no time-zone conversion)
    pub block_date: Option<String>,
    /// the timestamp text as written
    pub timestamp: Option<String>,
    /// `separator` | `comment` | `chat` | `wrote` | `mail_header` | `quote`
    pub style: &'static str,
    /// the `(label)` after the time, when present
    pub label: Option<String>,
    pub confidence: f64,
    pub quoted: bool,
    /// `person` | `system`
    pub author_kind: &'static str,
    /// index of the enclosing block in the returned list
    pub parent: Option<usize>,
    /// the header line as written (stripped)
    pub header: String,
    /// body spans written by this author: the body minus its quoted children
    pub own: Vec<(usize, usize)>,
}

impl Block {
    /// `Block.asdict()` of the reference.
    #[must_use]
    pub fn to_value(&self) -> Value {
        json!({"start": self.start, "end": self.end, "header_end": self.header_end, "body_start": self.body_start,
               "author": self.author, "block_date": self.block_date, "timestamp": self.timestamp, "style": self.style,
               "label": self.label, "confidence": self.confidence, "quoted": self.quoted, "author_kind": self.author_kind,
               "parent": self.parent, "header": self.header,
               "own": self.own.iter().map(|(s, e)| json!([s, e])).collect::<Vec<_>>()})
    }
}

/// The answer of [`author_at`].
#[derive(Debug, Clone, PartialEq)]
pub struct AuthorAt {
    pub author: Option<String>,
    pub block_date: Option<String>,
    pub confidence: f64,
    pub quoted: bool,
    pub style: &'static str,
    pub author_kind: &'static str,
    pub header: String,
    pub in_header: bool,
}

impl AuthorAt {
    #[must_use]
    pub fn to_value(&self) -> Value {
        json!({"author": self.author, "block_date": self.block_date, "confidence": self.confidence, "quoted": self.quoted,
               "style": self.style, "author_kind": self.author_kind, "header": self.header, "in_header": self.in_header})
    }
}

// ------------------------------------------------------------------------------------------------ patterns

struct Rx {
    sep_line: Regex,
    comment_verb: Regex,
    comment_by: Regex,
    author_date_only: Regex,
    chat_a: Regex,
    chat_b: Regex,
    ts_full: Regex,
    rest_lead: Regex,
    qline: Regex,
    mail_field: Regex,
    wrote_end: Regex,
    on_start: Regex,
    email_angle: Regex,
    time_tail: Regex,
    quoted_author: Regex,
    signature_lead: Regex,
    ts_iso: Regex,
    comment_ts_first: Regex,
}

/// WP3-3: a comment line that starts with its time (`2026-03-05 08:00:00 PST (GMT-0800) lund commented:`, the "Recent comments" list a
/// ticket notification mail quotes). The reference has no such form; RAS-1's own splitter in tks-asks read it, and this is where it
/// moved when that splitter was removed. A Rust-side pattern, not generated from `tks.layouts`.
pub const COMMENT_TS_FIRST: &str = r"^\s*(?P<ts>[0-9]{4}-[0-9]{2}-[0-9]{2}[T ][0-9]{2}:[0-9]{2}(?::[0-9]{2})?)\b[^\n]{0,60}?[ \t](?P<author>[A-Za-z0-9_.@-]{2,64})[ \t]+(?:commented|wrote|replied)[ \t]*:?[ \t]*$";

fn rx() -> &'static Rx {
    static CELL: OnceLock<Rx> = OnceLock::new();
    CELL.get_or_init(|| {
        let c = |p: &str, i: bool| Regex::new_py(p, i).unwrap_or_else(|_| Regex::never());
        Rx {
            sep_line: c(data::SEP_LINE, data::SEP_LINE_ICASE),
            comment_verb: c(data::COMMENT_VERB, data::COMMENT_VERB_ICASE),
            comment_by: c(data::COMMENT_BY, data::COMMENT_BY_ICASE),
            author_date_only: c(data::AUTHOR_DATE_ONLY, data::AUTHOR_DATE_ONLY_ICASE),
            chat_a: c(data::CHAT_A, data::CHAT_A_ICASE),
            chat_b: c(data::CHAT_B, data::CHAT_B_ICASE),
            ts_full: c(data::TS_FULL, data::TS_FULL_ICASE),
            rest_lead: c(data::REST_LEAD, data::REST_LEAD_ICASE),
            qline: c(data::QLINE, data::QLINE_ICASE),
            mail_field: c(data::MAIL_FIELD, data::MAIL_FIELD_ICASE),
            wrote_end: c(data::WROTE_END, data::WROTE_END_ICASE),
            on_start: c(data::ON_START, data::ON_START_ICASE),
            email_angle: c(data::EMAIL_ANGLE, data::EMAIL_ANGLE_ICASE),
            time_tail: c(data::TIME_TAIL, data::TIME_TAIL_ICASE),
            quoted_author: c(data::QUOTED_AUTHOR, data::QUOTED_AUTHOR_ICASE),
            signature_lead: c(data::SIGNATURE_LEAD, data::SIGNATURE_LEAD_ICASE),
            ts_iso: c(data::TS_ISO, false),
            comment_ts_first: c(COMMENT_TS_FIRST, false),
        }
    })
}

/// A unit test compiles every pattern: `Regex::never()` would make a broken pattern silent.
#[must_use]
pub fn patterns_compile() -> bool {
    let all = [
        (data::SEP_LINE, data::SEP_LINE_ICASE),
        (data::COMMENT_VERB, data::COMMENT_VERB_ICASE),
        (data::COMMENT_BY, data::COMMENT_BY_ICASE),
        (data::AUTHOR_DATE_ONLY, data::AUTHOR_DATE_ONLY_ICASE),
        (data::CHAT_A, data::CHAT_A_ICASE),
        (data::CHAT_B, data::CHAT_B_ICASE),
        (data::TS_FULL, data::TS_FULL_ICASE),
        (data::REST_LEAD, data::REST_LEAD_ICASE),
        (data::QLINE, data::QLINE_ICASE),
        (data::MAIL_FIELD, data::MAIL_FIELD_ICASE),
        (data::WROTE_END, data::WROTE_END_ICASE),
        (data::ON_START, data::ON_START_ICASE),
        (data::EMAIL_ANGLE, data::EMAIL_ANGLE_ICASE),
        (data::TIME_TAIL, data::TIME_TAIL_ICASE),
        (data::QUOTED_AUTHOR, data::QUOTED_AUTHOR_ICASE),
        (data::SIGNATURE_LEAD, data::SIGNATURE_LEAD_ICASE),
        (data::TS_ISO, false),
        (COMMENT_TS_FIRST, false),
    ];
    all.iter().all(|(p, i)| Regex::new_py(p, *i).is_ok())
}

// ------------------------------------------------------------------------------------------------ text helpers

fn chars(s: &str) -> Vec<char> {
    s.chars().collect()
}

fn string(t: &[char]) -> String {
    t.iter().collect()
}

/// `s.strip()` on a character slice.
fn trim(t: &[char]) -> &[char] {
    let a = t.iter().position(|c| !is_py_space(*c)).unwrap_or(t.len());
    let b = t.iter().rposition(|c| !is_py_space(*c)).map_or(a, |p| p + 1);
    &t[a..b]
}

fn blank(t: &[char]) -> bool {
    t.iter().all(|c| is_py_space(*c))
}

/// `str.strip()` of a string.
fn strip(s: &str) -> String {
    s.trim_matches(is_py_space).to_string()
}

/// The text of the named group of a match.
fn grp(rx: &Regex, t: &[char], m: &Caps, name: &str) -> Option<String> {
    rx.named(t, m, name)
}

/// `re.sub(rx, "", t)`: every match removed.
fn sub_all(rx: &Regex, t: &[char]) -> Vec<char> {
    let mut out = Vec::with_capacity(t.len());
    let mut pos = 0;
    for m in rx.find_all(t) {
        if m.start() >= pos {
            out.extend_from_slice(&t[pos..m.start()]);
            pos = m.end();
        }
    }
    out.extend_from_slice(&t[pos..]);
    out
}

/// `[(start, end)]` of the lines of `text` (split on `\n`; `end` excludes the newline).
struct Lines {
    spans: Vec<(usize, usize)>,
}

impl Lines {
    fn new(text: &[char]) -> Self {
        let mut spans = Vec::new();
        let mut pos = 0;
        for ln in text.split(|c| *c == '\n') {
            spans.push((pos, pos + ln.len()));
            pos += ln.len() + 1;
        }
        Self { spans }
    }

    fn len(&self) -> usize {
        self.spans.len()
    }

    fn start(&self, i: usize) -> usize {
        self.spans[i].0
    }

    fn end(&self, i: usize) -> usize {
        self.spans[i].1
    }

    fn text<'a>(&self, t: &'a [char], i: usize) -> &'a [char] {
        &t[self.spans[i].0..self.spans[i].1]
    }
}

/// `_ts_date`: ISO day of the first full (year-bearing) date written in `ts`, or `None`.
fn ts_date(ts: &str, order: Option<&str>) -> Result<Option<String>, Fault> {
    Ok(crate::full_dates(ts, order)?.first().map(|f| f.date.to_string()))
}

/// `_author_ok`: a plausible author identifier: a login, `Last, First`, `First Last`, a service identity; not a sentence. `strict`
/// (the forms without a rule or label) additionally refuses section-like words (`Note`, `Status`, ...).
fn author_ok(a: &str, strict: bool) -> bool {
    let a = strip(a);
    let n = a.chars().count();
    if n == 0 || n > 200 || !a.chars().any(is_alnum) {
        return false;
    }
    let cs = chars(&a);
    let sentence_end = cs
        .iter()
        .enumerate()
        .any(|(i, c)| ".!?;".contains(*c) && cs.get(i + 1).is_none_or(|n| is_py_space(*n)));
    if sentence_end || a.ends_with(',') {
        return false;
    }
    let toks: Vec<&str> = a.split(is_py_space).filter(|t| !t.is_empty()).collect();
    if toks.len() > 5
        || (toks.len() >= 2
            && !a.contains(',')
            && toks
                .iter()
                .any(|t| data::PROSE_WORDS.contains(&t.to_lowercase().as_str())))
    {
        return false;
    }
    if strict {
        let any = toks.iter().any(|t| {
            let l = t.trim_matches(',').to_lowercase();
            NOT_PEOPLE.contains(&l.as_str()) || TOPIC_WORDS.contains(&l.as_str())
        });
        if any {
            return false;
        }
    }
    true
}

/// `_author_kind`: a machine identity (contains `:` or `/`) is `system`.
fn author_kind(a: Option<&str>) -> &'static str {
    if a.is_some_and(|a| a.contains([':', '/'])) {
        "system"
    } else {
        "person"
    }
}

/// `_clean_author`: angle-bracket addresses, surrounding quotes / emphasis / colons and runs of white space removed.
fn clean_author(a: &str) -> String {
    let t = sub_all(&rx().email_angle, &chars(a));
    let lead = |c: char| is_py_space(c) || matches!(c, '"' | '\'' | '*' | '_');
    let trail = |c: char| lead(c) || matches!(c, ':' | ',');
    let from = t.iter().position(|c| !lead(*c)).unwrap_or(t.len());
    let t = &t[from..];
    let to = t.iter().rposition(|c| !trail(*c)).map_or(0, |p| p + 1);
    let mut out = String::new();
    let mut in_ws = false;
    for c in &t[..to] {
        if is_py_space(*c) {
            if !in_ws {
                out.push(' ');
            }
            in_ws = true;
        } else {
            out.push(*c);
            in_ws = false;
        }
    }
    out
}

/// `_wrote_header`: `On <date>, <name> wrote:` at line k (possibly wrapped over two lines) ->
/// `(last line index, author, ISO day, header text)`.
type Wrote = (usize, Option<String>, Option<String>, String);

fn wrote_header(t: &[char], lines: &Lines, k: usize) -> Result<Option<Wrote>, Fault> {
    let r = rx();
    let ln = lines.text(t, k);
    if r.qline.match_start(ln).is_some() {
        return Ok(None);
    }
    let mut cands: Vec<(usize, Vec<char>)> = vec![(k, ln.to_vec())];
    if k + 1 < lines.len()
        && r.on_start.match_start(ln).is_some()
        && r.wrote_end.search(ln).is_none()
        && ln.len() < 160
    {
        let mut joined: Vec<char> = ln.to_vec();
        while joined.last().is_some_and(|c| is_py_space(*c)) {
            joined.pop();
        }
        joined.push(' ');
        joined.extend_from_slice(trim(lines.text(t, k + 1)));
        cands.push((k + 1, joined));
    }
    for (last, s) in cands {
        let s = trim(&s).to_vec();
        if s.len() > 240 || r.on_start.match_start(&s).is_none() || r.wrote_end.search(&s).is_none() {
            continue;
        }
        let stripped = sub_all(&r.wrote_end, &s);
        let body = trim(stripped.get(2..).unwrap_or(&[])).to_vec();
        let body_s = string(&body);
        let ds = crate::full_dates(&body_s, None)?;
        let day = ds.last().map(|f| f.date.to_string());
        let rest: Vec<char> = if let Some(f) = ds.last() {
            let tail = &body[f.end.min(body.len())..];
            match r.time_tail.search(tail) {
                Some(m) if m.start() == 0 => tail[m.end()..].to_vec(),
                _ => tail.to_vec(),
            }
        } else if let Some(p) = body.iter().rposition(|c| *c == ',') {
            body[p + 1..].to_vec()
        } else {
            body.clone()
        };
        let rest_s = string(&rest);
        let author = clean_author(rest_s.trim_matches([' ', ',']));
        return Ok(Some((
            last,
            (!author.is_empty()).then_some(author),
            day,
            string(&s),
        )));
    }
    Ok(None)
}

/// `_mail_chain`: a header chain (`From:` + `Sent:`/`Date:` + ...) starting at line k.
fn mail_chain(t: &[char], lines: &Lines, k: usize) -> Result<Option<Wrote>, Fault> {
    let r = rx();
    let first = lines.text(t, k);
    let Some(m) = r.mail_field.match_start(first) else {
        return Ok(None);
    };
    let key = |m: &Caps, ln: &[char]| grp(&r.mail_field, ln, m, "k").unwrap_or_default().to_lowercase();
    if key(&m, first) != "from" || r.qline.match_start(first).is_some() {
        return Ok(None);
    }
    let mut j = k;
    let mut fields: Vec<(String, String)> = Vec::new();
    while j < lines.len() {
        let ln = lines.text(t, j);
        let Some(mm) = r.mail_field.match_start(ln) else {
            break;
        };
        if r.qline.match_start(ln).is_some() {
            break;
        }
        let k_ = key(&mm, ln);
        if !fields.iter().any(|(n, _)| *n == k_) {
            fields.push((k_, strip(&grp(&r.mail_field, ln, &mm, "v").unwrap_or_default())));
        }
        j += 1;
    }
    let get = |n: &str| fields.iter().find(|(k, _)| k == n).map(|(_, v)| v.clone());
    if j - k < 2 || (get("sent").is_none() && get("date").is_none()) {
        return Ok(None);
    }
    let author = clean_author(&get("from").unwrap_or_default());
    let when = get("sent")
        .filter(|s| !s.is_empty())
        .or_else(|| get("date"))
        .unwrap_or_default();
    let header = (k..j)
        .map(|i| strip(&string(lines.text(t, i))))
        .collect::<Vec<_>>()
        .join(" | ");
    Ok(Some((
        j - 1,
        (!author.is_empty()).then_some(author),
        ts_date(&when, None)?,
        header,
    )))
}

/// `_ts_rest`: the timestamp that is ALL of what follows `commented on` (nothing else on the line), else `None`.
fn ts_rest(rest: &str) -> Result<Option<String>, Fault> {
    let r = rx();
    let t = chars(rest);
    let after: Vec<char> = match r.rest_lead.match_start(&t) {
        Some(m) => t[m.end()..].to_vec(),
        None => t,
    };
    let s = strip(&string(&after));
    let s = s.trim_end_matches(['.', ':', ',']).to_string();
    if s.is_empty() || r.ts_full.match_start(&chars(&s)).is_none() || ts_date(&s, None)?.is_none() {
        return Ok(None);
    }
    Ok(Some(s))
}

/// What follows the style in a header entry (`extra` of the reference).
#[derive(Clone, Copy, PartialEq, Eq)]
enum Extra {
    None,
    Quoted,
    Colon,
    Verb,
    /// chat: where the message starts, relative to the line
    Msg(usize),
}

struct Head {
    line: usize,
    style: &'static str,
    author: String,
    ts: String,
    label: Option<String>,
    extra: Extra,
}

/// `_top_headers`: headers at the top level (not inside `>` quotes), in line order.
fn top_headers(t: &[char], lines: &Lines, body_from: usize) -> Result<Vec<Head>, Fault> {
    let r = rx();
    let (mut found, mut bare, mut author_date, mut chat): (Vec<Head>, Vec<Head>, Vec<Head>, Vec<Head>) =
        (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    for i in 0..lines.len() {
        let ln = lines.text(t, i);
        if lines.start(i) < body_from || blank(ln) || r.qline.match_start(ln).is_some() || ln.len() > 400 {
            continue;
        }
        let m = if ln.len() <= 300 {
            r.sep_line.match_start(ln)
        } else {
            None
        };
        if let Some(m) = m {
            let ts = grp(&r.sep_line, ln, &m, "ts").unwrap_or_default();
            if ts_date(&ts, None)?.is_some() || r.ts_iso.match_start(&chars(&ts)).is_some() {
                let mut a = strip(&grp(&r.sep_line, ln, &m, "author").unwrap_or_default());
                let ac = chars(&a);
                let qm = r.quoted_author.match_start(&ac);
                if let Some(q) = &qm {
                    a = strip(&grp(&r.quoted_author, &ac, q, "a").unwrap_or_default());
                }
                if author_ok(&a, false) && r.signature_lead.match_start(&chars(&a)).is_none() {
                    let label = grp(&r.sep_line, ln, &m, "label");
                    let decorated = grp(&r.sep_line, ln, &m, "lead").is_some_and(|s| !s.is_empty())
                        || grp(&r.sep_line, ln, &m, "trail").is_some_and(|s| !s.is_empty())
                        || label.as_ref().is_some_and(|s| !s.is_empty());
                    if decorated || author_ok(&a, true) {
                        let head = Head {
                            line: i,
                            style: "separator",
                            author: a,
                            ts,
                            label,
                            extra: if qm.is_some() { Extra::Quoted } else { Extra::None },
                        };
                        let sink = if decorated { &mut found } else { &mut bare };
                        sink.push(head);
                        continue;
                    }
                }
            }
        }
        if ln.len() <= 140
            && let Some(m) = r.comment_ts_first.match_start(ln)
        {
            let a = grp(&r.comment_ts_first, ln, &m, "author").unwrap_or_default();
            let ts = grp(&r.comment_ts_first, ln, &m, "ts").unwrap_or_default();
            if author_ok(&a, false) && ts_date(&ts, None)?.is_some() {
                found.push(Head {
                    line: i,
                    style: "comment",
                    author: strip(&a),
                    ts,
                    label: None,
                    extra: Extra::Verb,
                });
                continue;
            }
        }
        if ln.len() <= 140 {
            if let Some(m) = r.author_date_only.match_start(ln) {
                let a = grp(&r.author_date_only, ln, &m, "author").unwrap_or_default();
                let ts = grp(&r.author_date_only, ln, &m, "ts").unwrap_or_default();
                if author_ok(&a, true) && ts_date(&ts, None)?.is_some() {
                    author_date.push(Head {
                        line: i,
                        style: "comment",
                        author: strip(&a),
                        ts,
                        label: None,
                        extra: Extra::Colon,
                    });
                    continue;
                }
            }
            let mut hit = false;
            for rg in [&r.comment_verb, &r.comment_by] {
                if let Some(m) = rg.match_start(ln) {
                    let a = grp(rg, ln, &m, "author").unwrap_or_default();
                    if author_ok(&a, true)
                        && let Some(ts) = ts_rest(&grp(rg, ln, &m, "rest").unwrap_or_default())?
                    {
                        found.push(Head {
                            line: i,
                            style: "comment",
                            author: strip(&a),
                            ts,
                            label: None,
                            extra: Extra::Verb,
                        });
                        hit = true;
                        break;
                    }
                }
            }
            if hit {
                continue;
            }
        }
        for rg in [&r.chat_a, &r.chat_b] {
            if let Some(m) = rg.match_start(ln) {
                let a = grp(rg, ln, &m, "author").unwrap_or_default();
                if author_ok(&a, true) {
                    let msg = rg.group_index("msg").and_then(|g| m.span(g)).map_or(0, |s| s.0);
                    chat.push(Head {
                        line: i,
                        style: "chat",
                        author: strip(&a),
                        ts: grp(rg, ln, &m, "ts").unwrap_or_default(),
                        label: None,
                        extra: Extra::Msg(msg),
                    });
                    break;
                }
            }
        }
    }
    if bare.len() >= 2 {
        found.append(&mut bare);
    }
    if author_date.len() >= 2 {
        found.append(&mut author_date);
    }
    if chat.len() >= 3 {
        found.append(&mut chat);
    }
    found.sort_by_key_dyn(|h| h.line); // stable, like the reference
    let mut out: Vec<Head> = Vec::new();
    for h in found {
        if !out.iter().any(|o| o.line == h.line) {
            out.push(h);
        }
    }
    Ok(out)
}

/// `_qrun_end`: index of the last line of the run of `>` lines that starts at line i (one blank line between two `>` lines belongs to
/// the run).
fn qrun_end(t: &[char], lines: &Lines, i: usize, hi: usize) -> usize {
    let r = rx();
    let mut j = i;
    while j + 1 < lines.len() && lines.start(j + 1) < hi {
        let nxt = lines.text(t, j + 1);
        if r.qline.match_start(nxt).is_some() {
            j += 1;
        } else if blank(nxt)
            && j + 2 < lines.len()
            && lines.start(j + 2) < hi
            && r.qline.match_start(lines.text(t, j + 2)).is_some()
        {
            j += 2;
        } else {
            break;
        }
    }
    j
}

/// One quoted region: `(start, header_end, body_start, end, style, author, ISO day, header text)`.
struct Quoted {
    start: usize,
    header_end: usize,
    body_start: usize,
    end: usize,
    style: &'static str,
    author: Option<String>,
    day: Option<String>,
    header: String,
}

/// `_quoted_regions`: quoted regions inside `[lo, hi)`.
fn quoted_regions(
    t: &[char],
    lines: &Lines,
    lo: usize,
    hi: usize,
    body_from: usize,
    in_block: bool,
) -> Result<Vec<Quoted>, Fault> {
    let r = rx();
    let mut out = Vec::new();
    let n = lines.len();
    let mut i = (0..n).find(|j| lines.start(*j) >= lo).unwrap_or(n);
    while i < n && lines.start(i) < hi {
        let ln = lines.text(t, i);
        if let Some((last, author, day, htxt)) = wrote_header(t, lines, i)? {
            let mut k = last + 1;
            while k < n && lines.start(k) < hi && blank(lines.text(t, k)) && k <= last + 2 {
                k += 1;
            }
            let (end, nxt) =
                if k < n && lines.start(k) < hi && r.qline.match_start(lines.text(t, k)).is_some() {
                    let qe = qrun_end(t, lines, k, hi);
                    (hi.min(lines.end(qe) + 1), qe + 1)
                } else {
                    (hi, n)
                };
            let body = (lines.end(last) + 1).min(end);
            out.push(Quoted {
                start: lines.start(i),
                header_end: lines.end(last),
                body_start: body,
                end,
                style: "wrote",
                author,
                day,
                header: htxt,
            });
            i = nxt.max(i + 1);
            continue;
        }
        if lines.start(i) >= body_from
            && let Some((last, author, day, htxt)) = mail_chain(t, lines, i)?
            && (in_block || !blank(&t[lo..lines.start(i)]))
        {
            out.push(Quoted {
                start: lines.start(i),
                header_end: lines.end(last),
                body_start: (lines.end(last) + 1).min(hi),
                end: hi,
                style: "mail_header",
                author,
                day,
                header: htxt,
            });
            break; // the rest of the enclosing block is the forwarded message
        }
        if r.qline.match_start(ln).is_some() {
            let qe = qrun_end(t, lines, i, hi);
            let end = hi.min(lines.end(qe) + 1);
            out.push(Quoted {
                start: lines.start(i),
                header_end: lines.start(i),
                body_start: lines.start(i),
                end,
                style: "quote",
                author: None,
                day: None,
                header: strip(&string(ln)),
            });
            i = qe + 1;
            continue;
        }
        i += 1;
    }
    Ok(out)
}

fn child(parent: Option<usize>, q: Quoted) -> Block {
    let kind = author_kind(q.author.as_deref());
    let mut c = style_confidence(q.style);
    if q.author.is_none() && q.style != "quote" {
        c = c.min(0.6);
    }
    if kind == "system" {
        c = c.min(SYSTEM_AUTHOR_CONFIDENCE);
    }
    Block {
        start: q.start,
        header_end: q.header_end,
        body_start: q.body_start,
        end: q.end,
        author: q.author,
        block_date: q.day,
        timestamp: None,
        style: q.style,
        label: None,
        confidence: c,
        quoted: true,
        author_kind: kind,
        parent,
        header: q.header,
        own: Vec::new(),
    }
}

fn blocks_of(text: &str, meta: &Value) -> Result<Vec<Block>, Fault> {
    let r = rx();
    let t = chars(&normalize_newlines(text));
    let lines = Lines::new(&t);
    let normalized = string(&t);
    let metadata_end = meta.get("metadata_end").and_then(Value::as_u64);
    let body_from = crate::leading_header_end(&normalized, metadata_end);
    let heads = top_headers(&t, &lines, body_from)?;
    let order = crate::order_hint(meta, &[normalized.as_str()])?;
    let order = order.filter(|o| matches!(*o, "MDY" | "DMY"));
    let mut out: Vec<Block> = Vec::new();
    let first = heads.first().map_or(t.len(), |h| lines.start(h.line));
    for q in quoted_regions(&t, &lines, body_from, first, body_from, false)? {
        out.push(child(None, q));
    }
    for (h, head) in heads.iter().enumerate() {
        let (s_line, e_line) = (lines.start(head.line), lines.end(head.line));
        let end = heads.get(h + 1).map_or(t.len(), |n| lines.start(n.line));
        let (hdr_end, mut body_start) = match head.extra {
            Extra::Msg(m) if head.style == "chat" => (s_line + m, s_line + m),
            _ => (e_line, t.len().min(e_line + 1)),
        };
        body_start = body_start.min(end);
        let kind = author_kind(Some(&head.author));
        let day = ts_date(&head.ts, order)?;
        let mut c = style_confidence(head.style);
        if head.style == "separator"
            && (head.label.as_ref().is_some_and(|l| !l.is_empty())
                || r.ts_full.match_start(&chars(&head.ts)).is_none())
        {
            c = 0.95;
        }
        if head.style == "comment" && head.extra == Extra::Colon {
            c = 0.7;
        }
        if head.style == "separator" && day.is_none() {
            c = c.min(0.6);
        }
        if kind == "system" {
            c = c.min(SYSTEM_AUTHOR_CONFIDENCE);
        }
        let idx = out.len();
        let timestamp = (!head.ts.is_empty()).then(|| strip(&head.ts));
        let header = strip(&string(lines.text(&t, head.line)));
        if head.extra == Extra::Quoted {
            // a top-level block that is itself marked as quoted / forwarded text
            out.push(Block {
                start: s_line,
                header_end: hdr_end,
                body_start,
                end,
                author: Some(head.author.clone()),
                block_date: day,
                timestamp,
                style: "separator",
                label: head.label.clone(),
                confidence: c,
                quoted: true,
                author_kind: kind,
                parent: None,
                header,
                own: Vec::new(),
            });
            continue;
        }
        let kids: Vec<Block> = quoted_regions(&t, &lines, body_start, end, body_start, true)?
            .into_iter()
            .map(|q| child(Some(idx), q))
            .collect();
        let (mut own, mut pos) = (Vec::new(), body_start);
        for kb in &kids {
            if kb.start > pos {
                own.push((pos, kb.start));
            }
            pos = pos.max(kb.end);
        }
        if pos < end {
            own.push((pos, end));
        }
        out.push(Block {
            start: s_line,
            header_end: hdr_end,
            body_start,
            end,
            author: Some(head.author.clone()),
            block_date: day,
            timestamp,
            style: head.style,
            label: head.label.clone(),
            confidence: c,
            quoted: false,
            author_kind: kind,
            parent: None,
            header,
            own,
        });
        out.extend(kids);
    }
    Ok(out)
}

/// All per-author blocks of `text`: a flat list ordered by start; quoted regions are children (`parent` = index of the enclosing block,
/// `quoted = true`). Deterministic; never fails: non-text, blank text and anything the date parsers refuse give an empty list.
#[must_use]
pub fn correspondence_blocks(text: &str, meta: &Value) -> Vec<Block> {
    if text.trim_matches(is_py_space).is_empty() {
        return Vec::new();
    }
    blocks_of(text, meta).unwrap_or_default()
}

/// One message of a thread document (WP3-3, the one splitter of tks-threads and tks-asks): the description before the first block, then
/// every top-level block that is not a quoted region, in text order. Offsets in characters (as [`Block`]) and in bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TopMessage {
    /// the text before the first block, after the leading `Key: value` header lines (no author, no time)
    pub description: bool,
    /// first character of the header line (of the description: its body)
    pub start: usize,
    /// first character of the body
    pub body: usize,
    /// exclusive end
    pub end: usize,
    pub byte_start: usize,
    pub byte_body: usize,
    pub byte_end: usize,
    /// the author as the header writes it, address removed (`None` for the description or a header without one)
    pub author: Option<String>,
    /// a system author (a bot, a role)
    pub system: bool,
    /// ISO day of the header time
    pub day: Option<String>,
    /// a sortable time: `YYYY-MM-DDTHH:MM[:SS]` when the header writes an ISO time, else the day
    pub ts: Option<String>,
    /// the `(label)` after the time
    pub label: Option<String>,
}

/// [`TopMessage`]s of `text` from its [`correspondence_blocks`] (`blocks`); a text with no block is one description message.
#[must_use]
pub fn top_messages(text: &str, blocks: &[Block]) -> Vec<TopMessage> {
    let bytes: Vec<usize> = text.char_indices().map(|(b, _)| b).chain([text.len()]).collect();
    let at = |c: usize| bytes.get(c).copied().unwrap_or(text.len());
    let n = bytes.len() - 1;
    let top: Vec<&Block> = blocks
        .iter()
        .filter(|b| !b.quoted && b.parent.is_none())
        .collect();
    let first = top.first().map_or(n, |b| b.start);
    // skip the leading header lines (`Key: value` until the first blank line)
    let mut body = 0usize;
    let mut pos = 0usize;
    for line in text[..at(first)].split('\n') {
        let k = line.chars().count() + 1;
        if line.trim().is_empty() {
            body = pos + k;
            break;
        }
        pos += k;
    }
    let body = body.min(first);
    let mut out = vec![TopMessage {
        description: true,
        start: body,
        body,
        end: first,
        byte_start: at(body),
        byte_body: at(body),
        byte_end: at(first),
        author: None,
        system: false,
        day: None,
        ts: None,
        label: None,
    }];
    for b in top {
        let iso = b.timestamp.as_deref().map(str::trim).filter(|t| {
            let c = t.as_bytes();
            c.len() >= 16
                && t.is_char_boundary(10)
                && is_iso_date_str(&t[..10])
                && matches!(c[10], b'T' | b' ')
                && c[13] == b':'
        });
        let ts = iso.map_or_else(
            || b.block_date.clone(),
            |t| {
                let core: String = t
                    .chars()
                    .take(19)
                    .take_while(|c| c.is_ascii_digit() || matches!(c, '-' | ':' | 'T' | ' '))
                    .collect();
                Some(format!("{}T{}", &core[..10], core[11..].trim_end()))
            },
        );
        out.push(TopMessage {
            description: false,
            start: b.start,
            body: b.body_start,
            end: b.end,
            byte_start: at(b.start),
            byte_body: at(b.body_start),
            byte_end: at(b.end),
            author: b.author.clone().filter(|a| !a.trim().is_empty()),
            system: b.author_kind != "person",
            day: b.block_date.clone(),
            ts,
            label: b.label.clone(),
        });
    }
    out
}

/// The INNERMOST block that contains the span `[start, end)` (the single character `start` when `end` is `None`).
#[must_use]
pub fn block_at(blocks: &[Block], start: usize, end: Option<usize>) -> Option<&Block> {
    let end = end.map_or(start + 1, |e| e.max(start + 1));
    let mut best: Option<&Block> = None;
    for b in blocks {
        if b.start <= start && end <= b.end && best.is_none_or(|x| b.end - b.start <= x.end - x.start) {
            best = Some(b);
        }
    }
    best
}

/// Who wrote the span `[start, end)` and when; `None` when the span lies in no block or straddles blocks. A span inside a quoted child
/// is `quoted` with the quoted message's own author and date (when the header names them); a span that is only partly written by the
/// block's author (it overlaps a quoted child or the header) is `quoted` as well, so a caller never attributes it.
#[must_use]
pub fn author_at(blocks: &[Block], start: usize, end: Option<usize>) -> Option<AuthorAt> {
    let e = end.unwrap_or(start + 1).max(start + 1);
    let b = block_at(blocks, start, Some(e))?;
    let quoted = b.quoted || !b.own.iter().any(|(s, t)| *s <= start && e <= *t);
    Some(AuthorAt {
        author: b.author.clone(),
        block_date: b.block_date.clone(),
        confidence: b.confidence,
        quoted,
        style: b.style,
        author_kind: b.author_kind,
        header: b.header.clone(),
        in_header: !b.quoted && b.start <= start && start < b.body_start,
    })
}

/// The blocks that overlap the span `[start, end)` (a chunk): `(block index, clipped start, clipped end)` in document order; quoted
/// children are listed too.
#[must_use]
pub fn authors_in(blocks: &[Block], start: usize, end: usize) -> Vec<(usize, usize, usize)> {
    blocks
        .iter()
        .enumerate()
        .filter(|(_, b)| b.start < end && start < b.end)
        .map(|(i, b)| (i, start.max(b.start), end.min(b.end)))
        .collect()
}
