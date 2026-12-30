//! Structure-based rows of thread documents (DECISIONS RX-12, RX-13).
//!
//! A ticket or mail thread is a sequence of messages (`--- <author> @ <timestamp>` and the other correspondence block headers of
//! `tks_dates::correspondence`), each with its own author and date; a meeting summary has an `Action items` list of owner lines and
//! action lines. The model extraction reads a document chunk by chunk and misses things that are visible from that LAYOUT alone. This
//! crate reads the layout and proposes, for one document:
//!
//! * new records ([`analyse`], fix kind `add`), each quoting one sentence, table row or list line verbatim and dated by the message it
//!   sits in (`stated_by` / `stated_at`), only when no extracted record already covers that text:
//!   * `status_count`: a count of items in a state with a date (`1 open findings as of <date>`, `no unresolved issues`): the newest of
//!     each distinct count per state and noun;
//!   * `notice`: the newest SLA notice of the ticket system (`failed the <name> SLA`) and the newest field-change notices
//!     (`severity has changed to ...`, at most three);
//!   * `target`: a target-date statement (`ECD 12/14`, `ETA: <date>`, `new target date <date>`): one milestone per distinct day, due
//!     resolved forward from the message date;
//!   * `table_row`: each row of a small markdown table (at most six rows) written by a person (or in the description), as
//!     `header: cell; ...`, when the row has three cells or more and one of them is words (a longer table, or a row of ids and
//!     numbers, is a data listing, not a statement per row);
//!   * `correction`: a later message that restates a value of an earlier message (an amount, a count with a unit) with a correcting
//!     word (`only`, `actually`, `pre-fill`, `no override`, ...);
//!   * `action_item`: a line of an `Action items` / `Next steps` list, with the owner line above it or its `Owner: ...` prefix;
//!   * `status_line` (WX-2, `status_line.rs`): a clause of a message that gives a named item a state other than the one it last had
//!     in the document or its channel (`Nightly-sync-job landing` at 09:00, `... looks stale` at 19:00), dated by its message;
//! * repairs of stored records ([`repair`], the commitment fix rule `thread`):
//!   * `status` (`conditional`): a `done` record whose quote only states a condition for later (`all set for when traffic is increased
//!     again`, `closed once the fix ships`) and no completed verb becomes `hedged`;
//!   * `owner` (`reader_role`): an owner written as a role the workspace configures for its reader (`poc.owner_roles`, with an
//!     `interim` / `acting` / `temporary` qualifier allowed) becomes the reader, in a document that names the reader and does not name
//!     another person in that role.
//!
//! Nothing here reads a word list of a data set: every rule is a layout (separator, banner sentence with a count and a date, table,
//! list) or a grammatical cue. [`apply_fixes`] applies the `add` sidecar to reconciled records (deleting the sidecar undoes it); the
//! repairs change stored rows through the reversible commitment fix sidecar.

#![allow(clippy::many_single_char_names)] // text scanners: `d` the document, `m` a message, `a` the analysis, `i`/`j` line indexes

use chrono::{Duration, NaiveDate};
use regex::Regex;
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::OnceLock;
use tks_chunker::correspondence::{Block, correspondence_blocks};
use tks_core::SortDyn;

pub mod authors;

/// The sidecar file of the passes state directory.
pub const FILE: &str = "thread_rows.json";
pub const RULE: &str = "thread_structure";
pub const VERSION: i64 = 1;
/// The `sources` entry of an added record: `thread:<rule>`.
pub const SOURCE_PREFIX: &str = "thread:";
/// Limits per document.
const MAX_TABLE_ROWS: usize = 40;
const MAX_TABLE_DATA_ROWS: usize = 6;
const MAX_TABLE_COLS: usize = 8;
const MAX_ACTION_ITEMS: usize = 15;
const MAX_TARGETS: usize = 6;
const MAX_NOTICES: usize = 3;
const MAX_SENTENCE: usize = 400;
const TEXT_MAX: usize = 300;
/// A sentence is covered by an extracted record when that record's quote holds this share of its content words.
pub const COVER: f64 = 0.6;

/// The reader of the workspace, for the owner-role repair.
pub struct Reader<'a> {
    /// does a surface name the reader (id, name, alias)?
    pub names: &'a dyn Fn(&str) -> bool,
    /// does a text name the reader (full name, login, alias)?
    pub mentioned_in: &'a dyn Fn(&str) -> bool,
    /// the roles the workspace says the reader holds (`poc.owner_roles`)
    pub roles: Vec<String>,
    /// the owner text an owner-role repair writes (the reader's registry name)
    pub display: String,
}

impl std::fmt::Debug for Reader<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Reader")
            .field("roles", &self.roles)
            .field("display", &self.display)
            .finish_non_exhaustive()
    }
}

/// What [`analyse`] found: the sidecar entries and the counts per rule.
#[derive(Debug, Default)]
pub struct Analysis {
    pub fixes: Vec<Value>,
    pub counts: BTreeMap<&'static str, usize>,
    pub messages: usize,
}

impl Analysis {
    fn bump(&mut self, k: &'static str) {
        *self.counts.entry(k).or_default() += 1;
    }
}

// ------------------------------------------------------------------------------------------------ text model

/// One message of a thread (a top-level correspondence block), or the description before the first one (`idx` 0, no author).
#[derive(Debug, Clone)]
struct Message {
    idx: usize,
    body: usize,
    end: usize,
    author: Option<String>,
    system: bool,
    date: Option<NaiveDate>,
    /// the header time as written, `YYYY-MM-DDTHH:MM[:SS]` (or the day)
    ts: Option<String>,
}

struct Doc<'a> {
    t: Vec<char>,
    meta: &'a Value,
    anchor: Option<NaiveDate>,
    order: Option<&'static str>,
    msgs: Vec<Message>,
    /// content-word sets and normalised forms of the extracted records' quotes
    quotes: Vec<(BTreeSet<String>, String)>,
    /// the day each record was stated on (`stated_at`, else the document's date), in the order of `quotes`
    quote_days: Vec<Option<NaiveDate>>,
    /// whether each record's quote is itself a correction (RT-1), in the order of `quotes`
    quote_corrects: Vec<bool>,
    /// each record's text, in the order of `quotes` (WX-2 `status_line`)
    texts: Vec<String>,
}

fn s(v: &Value, k: &str) -> String {
    v.get(k).and_then(Value::as_str).unwrap_or("").to_string()
}

#[allow(clippy::expect_used)] // constant patterns, compiled by every test
fn rx(cell: &'static OnceLock<Regex>, p: &str) -> &'static Regex {
    cell.get_or_init(|| Regex::new(p).expect("tks-threads pattern"))
}

const STOP: [&str; 24] = [
    "the", "and", "for", "that", "this", "with", "are", "was", "were", "has", "have", "had", "will", "from",
    "but", "not", "you", "our", "its", "they", "their", "been", "can", "all",
];

/// Content words: lower-case words of three letters or more (not a stop word) and numbers.
fn words(text: &str) -> BTreeSet<String> {
    text.split(|c: char| !c.is_alphanumeric() && c != '$')
        .map(str::to_lowercase)
        .filter(|w| {
            (w.chars().count() >= 3 || w.chars().any(|c| c.is_ascii_digit())) && !STOP.contains(&w.as_str())
        })
        .collect()
}

#[allow(clippy::cast_precision_loss)] // word counts of one sentence
fn share(n: usize, of: usize) -> f64 {
    n as f64 / of.max(1) as f64
}

fn norm(text: &str) -> String {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_lowercase)
        .collect::<Vec<_>>()
        .join(" ")
}

fn clip(text: &str, n: usize) -> String {
    if text.chars().count() <= n {
        text.to_string()
    } else {
        format!(
            "{}\u{2026}",
            text.chars().take(n - 1).collect::<String>().trim_end()
        )
    }
}

/// Markdown emphasis, code ticks and links removed, spaces collapsed.
fn plain(text: &str) -> String {
    static LINK: OnceLock<Regex> = OnceLock::new();
    let t = rx(&LINK, r"\[([^\]]*)\]\([^)]*\)").replace_all(text, "$1");
    let t: String = t.chars().filter(|c| !matches!(c, '*' | '`')).collect();
    t.split_whitespace().collect::<Vec<_>>().join(" ")
}

impl<'a> Doc<'a> {
    fn new(text: &str, meta: &'a Value, records: &[Value]) -> Self {
        let t: Vec<char> = text.chars().collect();
        let doc_date = meta.get("date").and_then(tks_dates::parse_date_value);
        let order = tks_dates::order_hint(meta, &[text])
            .ok()
            .flatten()
            .filter(|o| *o != "CONFLICT");
        let blocks = correspondence_blocks(text, meta);
        let msgs = messages(text, &blocks);
        let quotes = records
            .iter()
            .map(|r| {
                let q = s(r, "quote");
                (words(&q), norm(&q))
            })
            .collect();
        let quote_days = records
            .iter()
            .map(|r| {
                // WP3-1: the record's day, as every read gives it; the document's date when it has no message day
                tks_dates::record_day(r.get("stated_at").and_then(Value::as_str), None)
                    .and_then(|d| tks_dates::parse_date_value(&Value::String(d)))
                    .or(doc_date)
            })
            .collect();
        let quote_corrects = records.iter().map(|r| corrects(&s(r, "quote"))).collect();
        let texts = records.iter().map(|r| s(r, "text")).collect();
        Self {
            t,
            meta,
            anchor: doc_date,
            order,
            msgs,
            quotes,
            quote_days,
            quote_corrects,
            texts,
        }
    }

    /// RT-1: does an extracted record that is itself a correction already quote (most of) `text`? A record that quotes only the
    /// facts around a correction does not cover the correction.
    fn covered_as_correction(&self, text: &str) -> bool {
        let w = words(text);
        let n = norm(text);
        self.quotes.iter().zip(&self.quote_corrects).any(|((qw, qn), c)| {
            *c && ((qn.len() >= 20 && (n.contains(qn.as_str()) || qn.contains(n.as_str())))
                || share(qw.intersection(&w).count(), w.len()) >= COVER)
        })
    }

    /// Does an extracted record stated on `day` already quote (most of) `text`? (RT-3: a merged record dated by another
    /// message's day does not cover it.)
    fn covered_on(&self, text: &str, day: Option<NaiveDate>) -> bool {
        let w = words(text);
        let n = norm(text);
        if w.is_empty() {
            return true;
        }
        self.quotes.iter().zip(&self.quote_days).any(|((qw, qn), qd)| {
            *qd == day
                && ((qn.len() >= 4 && (n.contains(qn.as_str()) || qn.contains(n.as_str())))
                    || share(qw.intersection(&w).count(), w.len()) >= COVER)
        })
    }

    /// Is the line that holds code point `at` a quoted line (`> ...`)?
    fn quoted_at(&self, at: usize) -> bool {
        let mut a = at.min(self.t.len());
        while a > 0 && self.t[a - 1] != '\n' {
            a -= 1;
        }
        self.t[a..at.min(self.t.len())]
            .iter()
            .find(|c| !c.is_whitespace())
            .is_some_and(|c| *c == '>')
            || self.t.get(at) == Some(&'>')
    }

    fn slice(&self, a: usize, b: usize) -> String {
        self.t[a.min(self.t.len())..b.min(self.t.len())].iter().collect()
    }

    fn is_thread(&self) -> bool {
        self.msgs.iter().any(|m| m.idx > 0)
    }

    /// Does an extracted record already quote (most of) `text`?
    fn covered(&self, text: &str) -> bool {
        let w = words(text);
        let n = norm(text);
        if w.is_empty() {
            return true;
        }
        self.quotes.iter().any(|(qw, qn)| {
            (qn.len() >= 20 && (n.contains(qn.as_str()) || qn.contains(n.as_str())))
                || share(qw.intersection(&w).count(), w.len()) >= COVER
        })
    }
}

/// The messages of a document: the description, then every top-level block that is not a quoted region
/// ([`tks_dates::correspondence::top_messages`], the splitter tks-asks reads too).
fn messages(text: &str, blocks: &[Block]) -> Vec<Message> {
    tks_dates::correspondence::top_messages(text, blocks)
        .into_iter()
        .enumerate()
        .map(|(idx, m)| Message {
            idx,
            body: m.body,
            end: m.end,
            author: m.author,
            system: m.system,
            date: m
                .day
                .as_deref()
                .and_then(|d| tks_dates::parse_date_value(&json!(d))),
            ts: m.ts,
        })
        .collect()
}

/// The label a system author is shown by: the first capture of the site profile's `author_label_pattern` when it matches (a role
/// name inside a machine identity), else the author as written.
fn author_label(m: &Message) -> Option<String> {
    let a = m.author.as_deref()?;
    if let Some(rx) = &tks_site::site().author_label_pattern
        && let Some(c) = rx.captures(a)
        && let Some(g) = c.get(1)
    {
        return Some(g.as_str().to_string());
    }
    Some(a.to_string())
}

/// A sentence (or line) of a message: code point span of its quote and the quote.
#[derive(Debug, Clone)]
struct Sentence {
    msg: usize,
    start: usize,
    quote: String,
}

const LEAD_TRIM: &[char] = &['-', '*', '#', '>', '\u{2022}', ' ', '\t', '_'];
const TAIL_TRIM: &[char] = &['*', '_', ' ', '\t'];

/// The trimmed quote of `[a, b)`: leading bullets, heading marks and emphasis, trailing emphasis; `None` when nothing is left.
fn trimmed(d: &Doc<'_>, a: usize, b: usize) -> Option<(usize, String)> {
    let (mut a, mut b) = (a, b);
    while a < b && LEAD_TRIM.contains(&d.t[a]) {
        a += 1;
    }
    // a numbered list mark `1)` / `2.`
    let mut k = a;
    while k < b && d.t[k].is_ascii_digit() {
        k += 1;
    }
    if k > a && k < b && k - a <= 2 && (d.t[k] == ')' || d.t[k] == '.') && k + 1 < b && d.t[k + 1] == ' ' {
        a = k + 2;
    }
    while b > a && TAIL_TRIM.contains(&d.t[b - 1]) {
        b -= 1;
    }
    (b > a).then(|| (a, d.slice(a, b)))
}

/// The sentences of the lines of `[a, b)`, table lines and separator lines left out.
fn sentences(d: &Doc<'_>, m: &Message) -> Vec<Sentence> {
    let mut out = Vec::new();
    let mut pos = m.body;
    while pos < m.end {
        let mut e = pos;
        while e < m.end && d.t[e] != '\n' {
            e += 1;
        }
        let line = d.slice(pos, e);
        let lt = line.trim();
        if !lt.is_empty()
            && !lt.starts_with('|')
            && !lt.chars().all(|c| matches!(c, '-' | '=' | '_' | '*' | ' '))
        {
            // split at `. ` / `? ` / `! ` before an upper-case letter or a digit
            let mut a = pos;
            let mut i = pos;
            while i < e {
                let c = d.t[i];
                if matches!(c, '.' | '?' | '!')
                    && i + 2 < e
                    && d.t[i + 1] == ' '
                    && (d.t[i + 2].is_uppercase() || d.t[i + 2].is_ascii_digit())
                    && i > a + 3
                {
                    if let Some((st, q)) = trimmed(d, a, i + 1) {
                        out.push(Sentence {
                            msg: m.idx,
                            start: st,
                            quote: q,
                        });
                    }
                    a = i + 2;
                }
                i += 1;
            }
            if let Some((st, q)) = trimmed(d, a, e) {
                out.push(Sentence {
                    msg: m.idx,
                    start: st,
                    quote: q,
                });
            }
            // a piece of fewer than four words (`ECD 3/14`) belongs to the sentence before it on the same line
            let mut k = out.len();
            while k >= 2 && out[k - 1].start > pos && out[k - 2].start >= pos {
                if out[k - 1].quote.split_whitespace().count() < 4 {
                    let last = out.pop().unwrap_or_else(|| unreachable!());
                    let prev = out.pop().unwrap_or_else(|| unreachable!());
                    let end = last.start + last.quote.chars().count();
                    out.push(Sentence {
                        msg: m.idx,
                        start: prev.start,
                        quote: d.slice(prev.start, end),
                    });
                }
                k -= 1;
            }
        }
        pos = e + 1;
    }
    out.retain(|x| {
        x.quote.chars().count() <= MAX_SENTENCE && x.quote.chars().filter(|c| c.is_alphabetic()).count() >= 6
    });
    out
}

// ------------------------------------------------------------------------------------------------ dates

#[allow(clippy::expect_used)] // a constant pattern, compiled by every test
fn date_rx() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| {
        let months = tks_dates::MONTH_RX;
        Regex::new(&format!(
            r"(?i)\b(?:\d{{4}}-\d{{2}}-\d{{2}}|\d{{1,2}}/\d{{1,2}}(?:/\d{{2,4}})?|\d{{1,2}}(?:st|nd|rd|th)?\s+{months}\.?(?:,?\s+\d{{4}})?|{months}\.?\s+\d{{1,2}}(?:st|nd|rd|th)?(?:,?\s+\d{{4}})?)\b"
        ))
        .expect("tks-threads date pattern")
    })
}

/// The days written in `text` (day precision only), each with its byte span; a year-less date is the latest such day not after
/// `anchor`.
fn days_in(text: &str, anchor: NaiveDate, order: Option<&str>) -> Vec<(usize, usize, NaiveDate, String)> {
    date_rx()
        .find_iter(text)
        .filter_map(|m| {
            let raw = m.as_str();
            let span = tks_dates::stated::parse_span(raw, anchor, order)?;
            (span.precision == "day").then(|| (m.start(), m.end(), span.start, raw.to_string()))
        })
        .collect()
}

/// The days written in `text`, a year-less one read FORWARD: its first reading on or after `from` (a target is written ahead of
/// its day). Through `days_in` (the latest reading not after `from + 200`, a stated date's year rule) a day written less than about
/// 18 days ahead in the second half of a year had no reading and was dropped (`ECD 12/22` written on 12/18; class test
/// `class_ticket_thread_target_comments_are_dated_milestones`, DECISIONS CT-2).
fn forward_days(text: &str, from: NaiveDate, order: Option<&str>) -> Vec<(usize, usize, NaiveDate, String)> {
    use chrono::Datelike;
    let dec31 = |y: i32| NaiveDate::from_ymd_opt(y, 12, 31);
    date_rx()
        .find_iter(text)
        .filter_map(|m| {
            let raw = m.as_str();
            let a = tks_dates::stated::parse_span(raw, dec31(from.year() + 1)?, order)?;
            if a.precision != "day" {
                return None;
            }
            let b = tks_dates::stated::parse_span(raw, dec31(from.year() + 2)?, order)?;
            let day = if a.start == b.start {
                a.start // the year is written
            } else {
                [from.year(), from.year() + 1]
                    .into_iter()
                    .filter_map(|y| NaiveDate::from_ymd_opt(y, a.start.month(), a.start.day()))
                    .find(|x| *x >= from)?
            };
            Some((m.start(), m.end(), day, raw.to_string()))
        })
        .collect()
}

// ------------------------------------------------------------------------------------------------ records

fn record(
    kind: &str,
    status: &str,
    text: &str,
    quote: &str,
    rule: &str,
    m: Option<&Message>,
) -> Map<String, Value> {
    let mut r = Map::new();
    r.insert("kind".into(), json!(kind));
    r.insert("text".into(), json!(clip(text, TEXT_MAX)));
    r.insert("owner".into(), Value::Null);
    r.insert("subject".into(), Value::Null);
    r.insert("due".into(), Value::Null);
    r.insert("due_raw".into(), Value::Null);
    r.insert("date_direction".into(), Value::Null);
    r.insert("status".into(), json!(status));
    r.insert("quote".into(), json!(quote));
    r.insert("sources".into(), json!([format!("{SOURCE_PREFIX}{rule}")]));
    if let Some(m) = m
        && let (Some(by), Some(at)) = (author_label(m), m.date)
    {
        r.insert("stated_by".into(), json!(by));
        r.insert("stated_at".into(), json!(at.to_string()));
    }
    r
}

#[allow(clippy::needless_pass_by_value)] // the record is moved into the fix
fn add(a: &mut Analysis, rule: &'static str, rec: Map<String, Value>, extra: Option<Value>) {
    let mut f = json!({"kind": "add", "rule": rule, "record": rec});
    if let Some(x) = extra {
        f["basis"] = x;
    }
    a.fixes.push(f);
    a.bump(rule);
}

/// Nouns of a duration (`3 open days`) or a repetition: never a count of items.
const DURATION: [&str; 9] = [
    "day", "hour", "week", "minute", "month", "year", "time", "second", "sec",
];

/// The newest dated mentions of one (state, noun) count: (day, count, sentence).
type Mentions<'a> = Vec<(NaiveDate, String, &'a Sentence)>;
/// A target day: (stated on, sentence, date text, label).
type TargetAt<'a> = (NaiveDate, &'a Sentence, String, String);

/// `status_count`: `<N> <state> <noun>` with a date in the sentence (or the message's date).
fn rule_status_count(d: &Doc<'_>, sents: &[Sentence], a: &mut Analysis) {
    static R: OnceLock<Regex> = OnceLock::new();
    let r = rx(
        &R,
        r"(?i)\b(\d{1,6}|no|zero)\s+(?:(?:more|new|other|remaining)\s+)?(open|unresolved|outstanding|remaining|pending|active|closed|resolved|fixed|failing|failed)\s+([a-z][a-z-]{2,})\b",
    );
    // key (state, noun) -> [(date, count, sentence)]
    let mut seen: BTreeMap<(String, String), Mentions<'_>> = BTreeMap::new();
    for x in sents {
        let Some(c) = r.captures(&x.quote) else { continue };
        let noun = c[3].to_lowercase();
        let single = noun.trim_end_matches('s').to_string();
        if DURATION.contains(&single.as_str()) {
            continue;
        }
        // a count of items agrees with its noun: `2 open beta` (a version, a name) is no count (DECISIONS CT-3)
        if c[1].parse::<u32>().is_ok_and(|k| k > 1) && !noun.ends_with('s') {
            continue;
        }
        let m = &d.msgs[x.msg];
        let anchor = m.date.or(d.anchor);
        let own = anchor.and_then(|an| days_in(&x.quote, an, d.order).last().map(|t| t.2));
        let Some(day) = own.or(m.date) else { continue };
        let count = c[1].to_lowercase();
        seen.entry((c[2].to_lowercase(), single))
            .or_default()
            .push((day, count, x));
    }
    for ((state, _noun), mut list) in seen {
        list.sort_by_key_dyn(|p| std::cmp::Reverse(p.0)); // newest first
        let mut counts: BTreeSet<String> = BTreeSet::new();
        for (day, count, x) in list {
            if !counts.insert(count.clone()) || counts.len() > 3 {
                continue; // the newest of each distinct count
            }
            if d.covered(&x.quote) {
                a.bump("status_count_covered");
                continue;
            }
            let zero = count == "no" || count == "zero" || count == "0";
            let closed = matches!(state.as_str(), "closed" | "resolved" | "fixed");
            let status = if zero || closed { "done" } else { "open" };
            let mut rec = record(
                "event",
                status,
                &format!("As of {day}: {}", plain(&x.quote)),
                &x.quote,
                "status_count",
                Some(&d.msgs[x.msg]),
            );
            if !rec.contains_key("stated_at") {
                rec.insert("stated_by".into(), json!("system")); // a banner of the description: the ticket system wrote it
            }
            rec.insert("stated_at".into(), json!(day.to_string()));
            add(
                a,
                "status_count",
                rec,
                Some(json!({"as_of": day.to_string(), "count": count, "state": state})),
            );
        }
    }
}

/// An SLA notice of the ticket system (`failed the First Reply SLA`): the `notice` rule's, never a `status_line` row.
fn sla_rx() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    rx(
        &R,
        r"(?i)\b(?:failed|breached|missed|violated|met|exceeded)\b.{0,80}?\bSLAs?\b|\bSLAs?\b.{0,40}?\b(?:breach(?:ed)?|failed|missed|violated|at risk)\b",
    )
}

/// `notice`: a field-change or SLA notice in a message, the newest per notice text.
fn rule_notice(d: &Doc<'_>, sents: &[Sentence], a: &mut Analysis) {
    static FIELD: OnceLock<Regex> = OnceLock::new();
    static FIELD2: OnceLock<Regex> = OnceLock::new();
    static KEY: OnceLock<Regex> = OnceLock::new();
    let sla = sla_rx();
    // the ticket field names of the site profile (`ticket_field_words`) are fields too
    let extra = || {
        tks_site::site()
            .ticket_field_words
            .iter()
            .fold(String::new(), |mut a, w| {
                a.push('|');
                a.push_str(&regex::escape(w));
                a
            })
    };
    let field = tks_site::cached(&FIELD, || {
        Regex::new(&format!(
            r"(?i)\b(?:sev(?:erity)?[\s-]?\d(?:\.\d)?|severity|priority|status|assignee|queue|due date|escalation|impact{})\b.{{0,80}}?\b(?:has (?:been )?changed|was changed|changed (?:to|from)|is now|set to|updated to|moved to|escalated|downgraded|upgraded|lowered|raised|reassigned)\b",
            extra()
        ))
        .unwrap_or_else(|_| unreachable!("constant pattern"))
    });
    let field2 = tks_site::cached(&FIELD2, || {
        Regex::new(&format!(
            r"(?i)\b(?:changed|escalated|downgraded|upgraded|lowered|raised|reassigned)\b.{{0,40}}?\b(?:sev\S*|severity|priority|status|assignee|queue{})\b",
            extra()
        ))
        .unwrap_or_else(|_| unreachable!("constant pattern"))
    });
    let key = rx(
        &KEY,
        r"(?i)https?://\S+|\d+|\b(?:jan|feb|mar|apr|may|jun|jul|aug|sep|oct|nov|dec)[a-z]*\b",
    );
    let mut newest: BTreeMap<String, (NaiveDate, &Sentence)> = BTreeMap::new();
    for x in sents {
        let m = &d.msgs[x.msg];
        let Some(day) = m.date else { continue };
        if !(sla.is_match(&x.quote) || field.is_match(&x.quote) || field2.is_match(&x.quote)) {
            continue;
        }
        // every SLA notice is one key (the newest is the ticket's SLA state); a field change is keyed by its text
        let k: String = if sla.is_match(&x.quote) {
            "sla".into()
        } else {
            norm(&key.replace_all(&x.quote, " ")).chars().take(80).collect()
        };
        if newest.get(&k).is_none_or(|(d0, _)| day >= *d0) {
            newest.insert(k, (day, x));
        }
    }
    let mut list: Vec<(NaiveDate, &Sentence)> = newest.into_values().collect();
    list.sort_by_dyn(|p, q| q.0.cmp(&p.0).then(q.1.start.cmp(&p.1.start)));
    for (day, x) in list.into_iter().take(MAX_NOTICES) {
        if d.covered(&x.quote) {
            a.bump("notice_covered");
            continue;
        }
        let m = &d.msgs[x.msg];
        let rec = record(
            "event",
            "done",
            &format!("{day}: {}", plain(&x.quote)),
            &x.quote,
            "notice",
            Some(m),
        );
        add(a, "notice", rec, None);
    }
}

/// `target`: a target-date statement; one milestone per distinct day, the year resolved forward from the message date.
fn rule_target(d: &Doc<'_>, sents: &[Sentence], a: &mut Analysis) {
    static R: OnceLock<Regex> = OnceLock::new();
    static PASSED: OnceLock<Regex> = OnceLock::new();
    // the label list is shared with the due post-pass (`tks_dates::labels`, DECISIONS CT-1)
    #[allow(clippy::expect_used)] // a constant pattern, compiled by every test
    let r = R.get_or_init(|| {
        Regex::new(&format!(
            r"(?i)\b({})\b[\s:*_`-]*(?:(?:{})\s+)*$",
            tks_dates::labels::TARGET_LABEL,
            tks_dates::labels::TARGET_JOINER
        ))
        .expect("tks-threads pattern")
    });
    let passed = rx(
        &PASSED,
        r"(?i)\b(?:has|have|had)\s+(?:already\s+)?passed\b|\bpassed\b|\bmissed\b|\boverdue\b|\bwas\s+due\b",
    );
    let mut by_day: BTreeMap<NaiveDate, TargetAt<'_>> = BTreeMap::new();
    for x in sents {
        let m = &d.msgs[x.msg];
        let Some(stated) = m.date.or(d.anchor) else {
            continue;
        };
        if passed.is_match(&x.quote) {
            continue;
        }
        // the date must follow the target word directly (`ECD 12/14`, `ETA: Dec 3`, `target date is 2027-01-05`)
        for (s0, _e0, day, raw) in forward_days(&x.quote, stated - Duration::days(1), d.order) {
            let before = &x.quote[..s0];
            let Some(c) = r.captures(before) else { continue };
            if day < stated - Duration::days(1) {
                continue; // a target stated after it passed is a remark, not a target
            }
            let label = c[1].split_whitespace().collect::<Vec<_>>().join(" ");
            by_day.entry(day).or_insert((stated, x, raw, label));
        }
    }
    let mut list: Vec<(NaiveDate, TargetAt<'_>)> = by_day.into_iter().collect();
    list.sort_by_key_dyn(|p| std::cmp::Reverse((p.1).0));
    for (day, (stated, x, raw, label)) in list.into_iter().take(MAX_TARGETS) {
        let iso = day.to_string();
        let covered = d.covered(&x.quote);
        if covered {
            a.bump("target_covered");
            continue;
        }
        let m = &d.msgs[x.msg];
        let mut rec = record(
            "milestone",
            "planned",
            &format!("{label} {iso} (stated {stated}): {}", plain(&x.quote)),
            &x.quote,
            "target",
            Some(m),
        );
        rec.insert("due".into(), json!(iso));
        rec.insert("due_raw".into(), json!(raw));
        if !m.system
            && let Some(au) = &m.author
        {
            rec.insert("owner".into(), json!(au));
        }
        add(
            a,
            "target",
            rec,
            Some(json!({"label": label, "stated": stated.to_string()})),
        );
    }
}

/// `table_row`: the rows of markdown tables in a person's message or the description.
fn rule_tables(d: &Doc<'_>, a: &mut Analysis) {
    let mut emitted = 0usize;
    for m in &d.msgs {
        if m.system {
            continue;
        }
        let mut lines: Vec<(usize, usize)> = Vec::new(); // (start, end) of each line
        let mut pos = m.body;
        while pos < m.end {
            let mut e = pos;
            while e < m.end && d.t[e] != '\n' {
                e += 1;
            }
            lines.push((pos, e));
            pos = e + 1;
        }
        let is_row = |l: &(usize, usize)| d.slice(l.0, l.1).trim_start().starts_with('|');
        let is_sep = |l: &(usize, usize)| {
            let t = d.slice(l.0, l.1);
            let t = t.trim();
            t.starts_with('|') && t.contains("--") && t.chars().all(|c| matches!(c, '|' | '-' | ':' | ' '))
        };
        let mut i = 0usize;
        while i < lines.len() {
            if !(is_row(&lines[i]) && i + 1 < lines.len() && is_sep(&lines[i + 1])) {
                i += 1;
                continue;
            }
            let header = cells(&d.slice(lines[i].0, lines[i].1));
            let mut j = i + 2;
            let mut rows = Vec::new();
            while j < lines.len() && is_row(&lines[j]) {
                rows.push(lines[j]);
                j += 1;
            }
            if header.len() <= MAX_TABLE_COLS && rows.len() <= MAX_TABLE_DATA_ROWS {
                for (s0, e0) in rows {
                    if emitted >= MAX_TABLE_ROWS {
                        break;
                    }
                    let Some((qs, quote)) = trimmed(d, s0, e0) else {
                        continue;
                    };
                    let _ = qs;
                    let cs = cells(&quote);
                    // a statement row: three cells or more, one of them words (`Pipeline -> Can approve pipelines`); a row of ids
                    // and numbers only is a data listing
                    let filled = cs.iter().filter(|c| !c.is_empty()).count();
                    let wordy = cs.iter().any(|c| {
                        c.split_whitespace()
                            .filter(|w| w.chars().filter(|x| x.is_alphabetic()).count() >= 3)
                            .count()
                            >= 3
                    });
                    if filled < 3 || !wordy {
                        a.bump("table_row_data");
                        continue;
                    }
                    let parts: Vec<String> = cs
                        .iter()
                        .enumerate()
                        .filter(|(_, c)| !c.is_empty())
                        .map(|(k, c)| match header.get(k).filter(|h| !h.is_empty()) {
                            Some(h) => format!("{h}: {c}"),
                            None => c.clone(),
                        })
                        .collect();
                    let text = parts.join("; ");
                    if d.covered(&text) || cells_quoted(d, &cs) {
                        a.bump("table_row_covered");
                        continue;
                    }
                    let rec = record(
                        "event",
                        "done",
                        &text,
                        &quote,
                        "table_row",
                        (m.idx > 0).then_some(m),
                    );
                    add(a, "table_row", rec, None);
                    emitted += 1;
                }
            }
            i = j;
        }
    }
}

fn cells(line: &str) -> Vec<String> {
    let t = line.trim().trim_start_matches('|').trim_end_matches('|');
    t.split('|').map(|c| plain(c.trim())).collect()
}

/// The row's first distinctive cell (four characters or more with a digit, an upper-case letter or a joiner) is in some record's
/// quote: the row's subject was extracted.
fn cells_quoted(d: &Doc<'_>, cs: &[String]) -> bool {
    cs.iter()
        .find(|c| {
            c.chars().count() >= 4
                && c.chars()
                    .any(|x| x.is_ascii_digit() || x.is_uppercase() || x == '-' || x == '_')
        })
        .map(|c| norm(c))
        .is_some_and(|k| !k.is_empty() && d.quotes.iter().any(|(_, q)| q.contains(k.as_str())))
}

/// `correction`: a later message restates a value of an earlier one with a correcting word.
fn rule_correction(d: &Doc<'_>, sents: &[Sentence], a: &mut Analysis) {
    static CUE: OnceLock<Regex> = OnceLock::new();
    static VAL: OnceLock<Regex> = OnceLock::new();
    let cue = rx(
        &CUE,
        r"(?i)\b(?:only|actually|in fact|rather than|instead of|correction|corrected|incorrect|not correct|wrong|mistaken|typo|misread|pre-?fill(?:ed)?|placeholder|no override|never)\b",
    );
    let val = rx(
        &VAL,
        r"(?i)\$\s?\d[\d,]*(?:\.\d+)?[km]?\b|\b\d[\d,]*(?:\.\d+)?\s?(?:%|(?:ms|gb|mb|tb|users|hosts|rows|credits|requests|instances|accounts)\b)",
    );
    let mut n = 0usize;
    for x in sents {
        if x.msg == 0 || n >= 5 {
            continue;
        }
        if !cue.is_match(&x.quote) {
            continue;
        }
        let m = &d.msgs[x.msg];
        let vals: Vec<String> = val.find_iter(&x.quote).map(|v| norm(v.as_str())).collect();
        if vals.is_empty() {
            continue;
        }
        // the value was written earlier, by someone else or in the description
        let earlier = sents.iter().find(|y| {
            y.msg < x.msg
                && (y.msg == 0 || d.msgs[y.msg].author != m.author)
                && val.find_iter(&y.quote).any(|v| vals.contains(&norm(v.as_str())))
        });
        let Some(e) = earlier else { continue };
        if d.covered(&x.quote) {
            a.bump("correction_covered");
            continue;
        }
        let who = author_label(m).unwrap_or_default();
        let day = m.date.map(|t| t.to_string()).unwrap_or_default();
        let rec = record(
            "event",
            "done",
            &format!("Correction ({who}, {day}): {}", plain(&x.quote)),
            &x.quote,
            "correction",
            Some(m),
        );
        add(
            a,
            "correction",
            rec,
            Some(json!({"corrects": clip(&e.quote, 200)})),
        );
        n += 1;
    }
}

// ------------------------------------------------------------------------------------------------ RT-1..RT-3: later messages

/// RT-1: a sentence that corrects or disputes an earlier statement (grammatical correction markers, no topic words).
fn correct_rx() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    rx(
        &R,
        r"(?i)^\W*(?:(?:actually|correction|to clarify|not quite)\b|no,)|\b(?:correction:|(?:is|are|was|were|[’']s|seems?|looks?) (?:incorrect|inaccurate|wrong|not (?:true|correct|right|accurate|the case))|(?:isn[’']?t|aren[’']?t|wasn[’']?t) (?:true|correct|right|accurate|the case)|(?:has|have) nothing to do with|is unrelated to|on the contrary|contrary to (?:what|the)|that[’']?s not (?:what|how|right|true|correct))\b",
    )
}

/// RT-2: a sentence that reports a blocker or a problem lifted.
fn resolve_rx() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    rx(
        &R,
        r"(?i)\b(?:unblocked|no longer (?:blocked|blocking|an issue|a problem)|(?:is|are|was|were|has been|have been|got|now) (?:fixed|resolved|unblocked)|(?:fixed|resolved|unblocked) now|(?:it|this|that)[’']?s (?:fixed|resolved|unblocked)|(?:works|working) (?:now|again))\b",
    )
}

/// RT-2: what keeps a resolution sentence from saying it happened: a negation, `still`, a condition, a wait, a future, a request.
/// The same decision with other sets (debt-pass6 RT-SL, kept apart on purpose): `status_line`'s `no_change_rx` / `ask_rx` (a
/// reported status: restatement words, `means`, no `partly` / `going to`) and tks-asks' `closure::NOT_YET` / `FUTURE_MARK` (an
/// ask's completion verb); each reads its own sentences, and a merge moves rows.
fn unresolved_rx() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    rx(
        &R,
        r"(?i)\b(?:not|never|still|isn[’']?t|aren[’']?t|wasn[’']?t|hasn[’']?t|haven[’']?t|won[’']?t|yet to|until|once|when|if|unless|whether|hopefully|should|will|would|going to|gonna|need to|needs to|might|may|confirm|verify|check|please|partly|partially|half)\b|\?",
    )
}

/// RT-3: a short reply that approves (`lgtm`, `works for me`, `approved`, `+1`, `ship it`, `no objections`).
fn approve_rx() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    rx(
        &R,
        r"(?i)^\W*(?:lgtm|sgtm|looks good(?: to me)?|works for me|approved?|\+1|ship it|signed? off|fine (?:by|with) me|no (?:objections?|concerns|issues)(?: from me)?|ok(?:ay)? (?:by|with|for) me)\b",
    )
}

/// RT-3: a message that asks for review or approval (`please`, `let me know`, `review`, `approve`, `take a look`, `any issues`, a question).
fn request_rx() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    rx(
        &R,
        r"(?i)\b(?:please|let me know|review|approve|approval|take a look|sign[- ]?off|any (?:issues|concerns|objections)|thoughts|feedback)\b|\?",
    )
}

/// A correcting sentence and the claim it corrects share this many content words (RT-1).
/// RT-1: the content words a correction shares with the claim it disputes.
pub const DISPUTE_SHARED: usize = 3;

/// Content words two sentences share (the thread rules' `words`, numbers kept).
fn shared(a: &str, b: &str) -> usize {
    words(a).intersection(&words(b)).count()
}

/// RT-1 (WP3-4), the one test of both sides: `correction` disputes `claim` when it carries a correction marker ([`corrects`]) and shares
/// at least [`DISPUTE_SHARED`] content words with it (this crate's `words`). The write side (the `dispute` rule) and recall's read side
/// (`relation: disputes`) both call it, so a stored correction is shown as one.
#[must_use]
pub fn disputes_claim(claim: &str, correction: &str) -> bool {
    corrects(correction) && shared(claim, correction) >= DISPUTE_SHARED
}

/// RT-1: (claim, correcting sentence) pairs of a thread: a sentence with a correction marker in a later message of another author
/// than the claim's (or, in the same message, after the claim it quotes with `>`) that shares three content words with it
/// ([`disputes_claim`]). The claim is the earlier sentence sharing the most words.
fn disputes<'s>(d: &Doc<'_>, sents: &'s [Sentence]) -> Vec<(&'s Sentence, &'s Sentence)> {
    let mut out = Vec::new();
    for y in sents.iter().filter(|y| y.msg > 0 && !d.quoted_at(y.start)) {
        if !corrects(&y.quote) {
            continue;
        }
        let ya = &d.msgs[y.msg].author;
        let claim = sents
            .iter()
            .filter(|x| {
                (x.msg < y.msg && (x.msg == 0 || d.msgs[x.msg].author != *ya))
                    || (x.msg == y.msg && x.start < y.start && d.quoted_at(x.start))
            })
            .filter(|x| !correct_rx().is_match(&x.quote) && disputes_claim(&x.quote, &y.quote))
            .map(|x| (shared(&x.quote, &y.quote), x))
            .max_by(|a, b| a.0.cmp(&b.0).then(b.1.start.cmp(&a.1.start)));
        if let Some((_, x)) = claim {
            out.push((x, y));
        }
    }
    out
}

/// `dispute` (RT-1): an event for each correcting sentence of [`disputes`], dated by its message (`Correction (<author>, <day>): ...`),
/// with the claim it corrects in its provenance; not when an extracted record quotes it (the RX-12 `correction` rule's amounts and
/// counts are left to that rule). At most five.
fn rule_dispute(d: &Doc<'_>, sents: &[Sentence], a: &mut Analysis) {
    let mut seen: BTreeSet<usize> = BTreeSet::new();
    for (x, y) in disputes(d, sents) {
        if seen.len() >= 5 || !seen.insert(y.start) {
            continue;
        }
        if d.covered_as_correction(&y.quote) {
            a.bump("dispute_covered");
            continue;
        }
        let m = &d.msgs[y.msg];
        let who = author_label(m).unwrap_or_default();
        let day = m.date.map(|t| t.to_string()).unwrap_or_default();
        let rec = record(
            "event",
            "done",
            &format!("Correction ({who}, {day}): {}", plain(&y.quote)),
            &y.quote,
            "dispute",
            Some(m),
        );
        add(a, "dispute", rec, Some(json!({"corrects": clip(&x.quote, 200)})));
    }
}

/// `approval` (RT-3): when two people or more approve in separate replies to a request for review or approval, one event per
/// approving reply, dated by its own message (`Approval (<author>, <day>): ...`), unless a record stated on that day already quotes it
/// (one record that merges approvals of different days covers only its own day). At most four.
fn rule_approval(d: &Doc<'_>, a: &mut Analysis) {
    let mut found: Vec<(&Message, String)> = Vec::new();
    for m in d.msgs.iter().filter(|m| m.idx > 0 && !m.system) {
        let body = d.slice(m.body, m.end);
        let first = body.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("");
        if first.split_whitespace().count() > 20 || !approve_rx().is_match(first) {
            continue;
        }
        // a request for it, earlier and by someone else
        let asked = d
            .msgs
            .iter()
            .any(|r| r.idx < m.idx && r.author != m.author && request_rx().is_match(&d.slice(r.body, r.end)));
        if asked && !found.iter().any(|(o, _)| o.author == m.author) {
            found.push((m, first.to_string()));
        }
    }
    if found.len() < 2 {
        return;
    }
    for (m, q) in found.into_iter().take(4) {
        if d.covered_on(&q, m.date) {
            a.bump("approval_covered");
            continue;
        }
        let who = author_label(m).unwrap_or_default();
        let day = m.date.map(|t| t.to_string()).unwrap_or_default();
        let rec = record(
            "event",
            "done",
            &format!("Approval ({who}, {day}): {}", plain(&q)),
            &q,
            "approval",
            Some(m),
        );
        add(a, "approval", rec, None);
    }
}

/// RT-1: does a sentence correct or dispute an earlier statement (a correction marker, not inside a condition or a question)?
#[must_use]
pub fn corrects(sentence: &str) -> bool {
    static C: OnceLock<Regex> = OnceLock::new();
    correct_rx().is_match(sentence) && !rx(&C, r"(?i)\b(?:if|whether|unless)\b|\?").is_match(sentence)
}

/// RT-2: a stored `blocked` record (or an open `blocker`) whose blocker a later message of its thread reports lifted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Lifted {
    pub by: String,
    pub day: String,
    pub reply: String,
    /// the status the record moves to: a `blocker` `done`, any other kind `open`
    pub status: &'static str,
}

/// RT-2 for the records of one thread document (`recs`: `kind`, `status`, `quote`, `text`), one entry per record. A record is placed
/// at the sentence its quote holds (60% of the quote's content words, or the quote inside it); the lifting sentence is in a later
/// message (a later day, or the same day further down), not quoted, says the blocker is lifted (`unblocked`, `is fixed`, `no longer
/// blocked`, `works now`) with no negation, condition, wait or future, and shares [`LIFT_SHARED`] content words with the record. A
/// record of no sentence, or of a document that is no thread, gets none.
#[must_use]
pub fn lifted(doc_text: &str, meta: &Value, recs: &[Value]) -> Vec<Option<Lifted>> {
    let d = Doc::new(doc_text, meta, &[]);
    if !d.is_thread() {
        return vec![None; recs.len()];
    }
    let mut sents = Vec::new();
    for m in &d.msgs {
        sents.extend(sentences(&d, m));
    }
    let when = |x: &Sentence| (d.msgs[x.msg].date, x.msg);
    recs.iter()
        .map(|r| {
            let (kind, status) = (s(r, "kind"), s(r, "status"));
            if !(status == "blocked" || (kind == "blocker" && status == "open")) {
                return None;
            }
            let q = s(r, "quote");
            let qw = words(&q);
            let qn = norm(&q);
            if qw.len() < 2 {
                return None;
            }
            let home = sents.iter().find(|x| {
                let n = norm(&x.quote);
                (qn.len() >= 20 && n.contains(qn.as_str()))
                    || share(qw.intersection(&words(&x.quote)).count(), qw.len()) >= COVER
            })?;
            let about = format!("{q} {}", s(r, "text"));
            let y = sents.iter().find(|y| {
                y.msg != home.msg
                    && when(y) > when(home)
                    && !d.quoted_at(y.start)
                    && resolve_rx().is_match(&y.quote)
                    && !unresolved_rx().is_match(&y.quote)
                    && shared(&about, &y.quote) >= LIFT_SHARED
            })?;
            let m = &d.msgs[y.msg];
            Some(Lifted {
                by: author_label(m).unwrap_or_default(),
                day: m.date.map(|t| t.to_string()).unwrap_or_default(),
                reply: clip(&y.quote, 200),
                status: if kind == "blocker" { "done" } else { "open" },
            })
        })
        .collect()
}

/// A lifting sentence and its blocked record share this many content words (RT-2).
const LIFT_SHARED: usize = 3;

/// Words that open a labelled line (`Open: ...`, `Note: ...`) rather than name an owner.
const LABELS: [&str; 22] = [
    "open", "done", "closed", "pending", "blocked", "note", "notes", "status", "update", "owner", "action",
    "next", "todo", "fyi", "question", "answer", "re", "summary", "result", "issue", "ask", "decision",
];

/// One line of an action-item list.
enum ItemLine {
    /// an owner line (`Name`, `Name | when`); `None` for a placeholder (`TBD`)
    Owner(Option<String>, Option<String>),
    /// `Name: action`
    Prefixed(String, String),
    /// an action line
    Action(String),
}

/// `action_item`: the lines of an `Action items` / `Next steps` list, inside one message. A list counts when it has the layout of an
/// owner list: at least two owner lines (`Name`, `Name | when`) and at most two action lines per owner line, or at least two
/// `Name: action` lines.
#[allow(clippy::too_many_lines)]
fn rule_action_items(d: &Doc<'_>, a: &mut Analysis) {
    static HEAD: OnceLock<Regex> = OnceLock::new();
    static END: OnceLock<Regex> = OnceLock::new();
    static PREFIX: OnceLock<Regex> = OnceLock::new();
    static NAME: OnceLock<Regex> = OnceLock::new();
    static SEP: OnceLock<Regex> = OnceLock::new();
    let head = rx(
        &HEAD,
        r"(?i)^\W*(?:action items?|next steps|follow[- ]?ups?|to-?dos?)\W*$",
    );
    let end = rx(
        &END,
        r"(?i)^\W*(?:decisions?|announcements?|notes|summary|meeting (?:context|notes|summary)|key (?:takeaways|points|decisions)|open questions|attendees|agenda|discussion|background|risks?)\b.{0,40}$",
    );
    let prefix = rx(
        &PREFIX,
        r"^([A-Z][\w.'-]+(?:\s+[A-Z][\w.'-]+){0,2})\s*[:\u{2013}\u{2014}]\s+(\S.{7,})$",
    );
    let name = rx(
        &NAME,
        r"^((?:[A-Z][\w.'-]*(?:(?:\s+|\s*,\s*|\s+and\s+|\s*&\s*|\s*/\s*)[A-Z][\w.'-]*){0,3}))(?:\s*\|\s*([^|]{1,40}))?$",
    );
    let sep = rx(&SEP, r"^-{3}\s.*\s@\s");
    let mut n = 0usize;
    for m in &d.msgs {
        let mut offs: Vec<(usize, usize)> = Vec::new();
        let mut pos = m.body;
        while pos < m.end {
            let mut e = pos;
            while e < m.end && d.t[e] != '\n' {
                e += 1;
            }
            offs.push((pos, e));
            pos = e + 1;
        }
        let mut i = 0usize;
        while i < offs.len() {
            if !head.is_match(d.slice(offs[i].0, offs[i].1).trim()) {
                i += 1;
                continue;
            }
            let mut lines: Vec<ItemLine> = Vec::new();
            let mut j = i + 1;
            while j < offs.len() {
                let raw = d.slice(offs[j].0, offs[j].1);
                let raw = raw.trim();
                if raw.starts_with('#')
                    || raw.starts_with('|')
                    || end.is_match(raw)
                    || head.is_match(raw)
                    || sep.is_match(raw)
                {
                    break;
                }
                j += 1;
                let Some((_, line)) = trimmed(d, offs[j - 1].0, offs[j - 1].1) else {
                    continue;
                };
                if line.split_whitespace().count() <= 10
                    && line.chars().count() <= 60
                    && let Some(c) = name.captures(&line)
                {
                    let who = c[1].trim().to_string();
                    let when = c.get(2).map(|x| x.as_str().trim().to_string());
                    let placeholder = matches!(
                        who.to_lowercase().as_str(),
                        "tbd" | "tba" | "unassigned" | "n/a" | "none"
                    );
                    if who.split_whitespace().count() <= 4 {
                        lines.push(ItemLine::Owner((!placeholder).then_some(who), when));
                        continue;
                    }
                }
                match prefix.captures(&line) {
                    Some(c) if !LABELS.contains(&c[1].to_lowercase().as_str()) => {
                        let act = c.get(2).map_or("", |x| x.as_str()).to_string();
                        lines.push(ItemLine::Prefixed(c[1].to_string(), act));
                    }
                    _ => lines.push(ItemLine::Action(line)),
                }
            }
            i = j;
            let owners = lines.iter().filter(|l| matches!(l, ItemLine::Owner(..))).count();
            let actions = lines.iter().filter(|l| matches!(l, ItemLine::Action(..))).count();
            let prefixed = lines
                .iter()
                .filter(|l| matches!(l, ItemLine::Prefixed(..)))
                .count();
            let pair_layout = owners >= 2 && actions <= 2 * owners;
            if !pair_layout && prefixed < 2 {
                a.bump("action_list_skipped");
                continue;
            }
            let (mut owner, mut when): (Option<String>, Option<String>) = (None, None);
            for l in lines {
                let (who, action, w) = match l {
                    ItemLine::Owner(o, w) => {
                        owner = o;
                        when = w;
                        continue;
                    }
                    ItemLine::Prefixed(who, act) => (Some(who), act, None),
                    ItemLine::Action(act) if pair_layout => (owner.clone(), act, when.take()),
                    ItemLine::Action(..) => continue,
                };
                if action.split_whitespace().count() < 3 || n >= MAX_ACTION_ITEMS {
                    continue;
                }
                if d.covered(&action) {
                    a.bump("action_item_covered");
                    continue;
                }
                let mut c = action.chars();
                let first: String = c.next().map(|x| x.to_lowercase().collect()).unwrap_or_default();
                let mut txt = match &who {
                    Some(w) => format!("{w} will {first}{}", c.as_str()),
                    None => action.clone(),
                };
                if let Some(w) = &w {
                    txt = format!("{txt} ({w})");
                }
                let mut rec = record(
                    "action",
                    "open",
                    &txt,
                    &action,
                    "action_item",
                    (m.idx > 0).then_some(m),
                );
                rec.insert("owner".into(), who.map_or(Value::Null, Value::String));
                add(a, "action_item", rec, w.map(|x| json!({"when": x})));
                n += 1;
            }
        }
    }
}

// ------------------------------------------------------------------------------------------------ repairs of extracted records

fn is_swap(w: &str, cue: &str) -> bool {
    let (a, b): (Vec<char>, Vec<char>) = (w.chars().collect(), cue.chars().collect());
    if a.len() != b.len() || a == b || a.len() < 4 {
        return false;
    }
    let diff: Vec<usize> = (0..a.len()).filter(|&i| a[i] != b[i]).collect();
    diff.len() == 2 && diff[1] == diff[0] + 1 && a[diff[0]] == b[diff[1]] && a[diff[1]] == b[diff[0]]
}

const COND_CUES: [&str; 8] = [
    "for when",
    "as soon as",
    "once",
    "whenever",
    "when",
    "if",
    "in case",
    "until",
];

/// Does a `done` record state only a condition for later? Its quote has a subordinate `once` / `when` / `if` / `until` clause in
/// the present or future and no completed verb, and either the quote's main clause is in the future (`will be closed once ...`) or
/// the record's text claims a completion the quote does not state (`found it resolved` for `all set for when traffic is increased`).
/// Returns the cue.
#[must_use]
pub fn conditional_cue(quote: &str, text: &str) -> Option<String> {
    static PAST: OnceLock<Regex> = OnceLock::new();
    static ED: OnceLock<Regex> = OnceLock::new();
    static PRES: OnceLock<Regex> = OnceLock::new();
    static FUT: OnceLock<Regex> = OnceLock::new();
    static DONE: OnceLock<Regex> = OnceLock::new();
    let past = rx(
        &PAST,
        r"(?i)(\b\w+\s+)?\b(?:was|were|had|did|got|became|came|went|has been|have been|(finished|completed|done))\b",
    );
    let ed = rx(&ED, r"(?i)(\b\w+\s+)?\b(\w{3,}ed)\b");
    let pres = rx(
        &PRES,
        r"(?i)\b(?:is|are|gets?|will|becomes?|comes?|happens?|starts?|resumes?|returns?|ships?|lands?)\b",
    );
    let fut = rx(&FUT, r"(?i)\b(?:will|would|shall|going to)\b|\w'll\b");
    let done = rx(
        &DONE,
        r"(?i)\b(?:resolved|completed?|done|fixed|closed|finished|shipped|deployed|succeeded|recovered)\b",
    );
    let low = quote.to_lowercase();
    let toks: Vec<&str> = low
        .split(|c: char| !c.is_alphanumeric() && c != '\'')
        .filter(|w| !w.is_empty())
        .collect();
    // the cue: a phrase of COND_CUES, or a word that is one adjacent swap away from a cue word of four letters or more
    let mut cue_at: Option<(usize, String)> = None;
    for c in COND_CUES {
        let cw: Vec<&str> = c.split(' ').collect();
        if let Some(i) = toks.windows(cw.len()).position(|w| w == cw.as_slice()) {
            cue_at = Some((i, c.to_string()));
            break;
        }
    }
    if cue_at.is_none() {
        for (i, w) in toks.iter().enumerate() {
            if let Some(c) = COND_CUES.iter().find(|c| !c.contains(' ') && is_swap(w, c)) {
                cue_at = Some((i, (*c).to_string()));
                break;
            }
        }
    }
    let (i, cue) = cue_at?;
    // a completed verb, but not a participle after `be` (`will be done once ...` is still to come; DECISIONS CT-5)
    if past
        .captures_iter(&low)
        .any(|c| c.get(2).is_none() || c.get(1).is_none_or(|m| m.as_str().trim() != "be"))
    {
        return None;
    }
    // a past participle that is not passive present (`is increased`) is a completed verb
    for c in ed.captures_iter(&low) {
        let before = c.get(1).map_or("", |m| m.as_str()).trim();
        if !matches!(
            before,
            "is" | "are" | "be" | "been" | "being" | "get" | "gets" | "getting"
        ) {
            return None;
        }
    }
    let clause = toks[i..].join(" ");
    if !pres.is_match(&clause) {
        return None;
    }
    let main = toks[..i].join(" ");
    (fut.is_match(&main) || (done.is_match(text) && !done.is_match(&low) && !main.is_empty())).then_some(cue)
}

fn singular(w: &str) -> String {
    let w = w.trim().to_lowercase();
    w.strip_suffix('s')
        .filter(|x| x.len() >= 2)
        .map_or(w.clone(), str::to_string)
}

const ROLE_QUALIFIERS: [&str; 6] = ["interim", "acting", "temporary", "temp", "new", "current"];

/// The (qualifier, role) an owner text names when it is a role the reader holds, else `None`.
fn reader_role(owner: &str, roles: &[String]) -> Option<(Option<String>, String)> {
    let mut toks: Vec<String> = owner
        .split_whitespace()
        .map(|w| w.trim_matches(|c: char| !c.is_alphanumeric()).to_lowercase())
        .filter(|w| !w.is_empty())
        .collect();
    if toks
        .first()
        .is_some_and(|w| matches!(w.as_str(), "the" | "our" | "their" | "a" | "an" | "my"))
    {
        toks.remove(0);
    }
    let mut qual = None;
    if toks
        .first()
        .is_some_and(|w| ROLE_QUALIFIERS.contains(&w.as_str()))
    {
        qual = Some(toks.remove(0));
    }
    let joined = toks.join(" ");
    let rest = singular(&joined);
    if rest != joined {
        return None; // a plural (`team leads`) is a group the reader is one of, not the reader
    }
    roles
        .iter()
        .find(|r| singular(r) == rest && !rest.is_empty())
        .map(|r| (qual, r.to_lowercase()))
}

/// Does the document give the role to a named person who is not the reader (`Talin (the team's regular manager)`, `<Name>, our
/// manager`, `<Name> is the interim manager`)? `qual` = the owner text's qualifier: with one, only the same qualifier blocks.
fn role_held_by_other(text: &str, role: &str, qual: Option<&str>, reader: &Reader<'_>) -> bool {
    let p = format!(
        r"\b([A-Z][a-z]+(?:\s+[A-Z][a-z]+)?)\s*(?:\(|,|\bis\b|\bas\b)\s*(?i:(?:the|their|our|his|her|its|a|an)\s+)?(?:[\w-]+['\u{{2019}}]s\s+)?(?:(\w+)\s+)?(?i:{})s?\b",
        regex::escape(role)
    );
    let Ok(r) = Regex::new(&p) else { return false };
    r.captures_iter(text).any(|c| {
        let who = c.get(1).map_or("", |m| m.as_str());
        let q = c.get(2).map(|m| m.as_str().to_lowercase());
        let first_upper = who.chars().next().is_some_and(char::is_uppercase);
        let same_qual = match qual {
            Some(qq) => q.as_deref() == Some(qq),
            None => true,
        };
        first_upper
            && same_qual
            && !(reader.names)(who)
            && !matches!(who.to_lowercase().as_str(), "the" | "our" | "their")
    })
}

/// A repair of one stored or reconciled record ([`repair`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Repair {
    /// `done` -> `hedged`: the quote states a condition for later (the cue)
    Conditional(String),
    /// the owner text is a role the reader holds: (role, qualifier)
    ReaderRole(String, Option<String>),
}

/// The repair of one record of a document, or `None`. `rec` has `kind`, `text`, `quote`, `status` and `owner` (the owner text);
/// `doc_text` is the document's text, `mentions_reader` whether it names the reader.
#[must_use]
pub fn repair(
    doc_text: &str,
    rec: &Value,
    reader: Option<&Reader<'_>>,
    mentions_reader: bool,
) -> Option<Repair> {
    let q = s(rec, "quote");
    if s(rec, "status") == "done"
        && !matches!(s(rec, "kind").as_str(), "decision" | "risk")
        && let Some(cue) = conditional_cue(&q, &s(rec, "text"))
    {
        return Some(Repair::Conditional(cue));
    }
    let r = reader.filter(|_| mentions_reader)?;
    let owner = s(rec, "owner");
    if owner.is_empty() || (r.names)(&owner) {
        return None;
    }
    let (qual, role) = reader_role(&owner, &r.roles)?;
    if role_held_by_other(doc_text, &role, qual.as_deref(), r) {
        return None;
    }
    Some(Repair::ReaderRole(role, qual))
}

// ------------------------------------------------------------------------------------------------ entry points

/// Analyse one document: `text` as the analysed text, `meta` its manifest entry, `records` its reconciled records (after the owner
/// fixes). The rules that read messages run only on a thread (a document with at least one correspondence block). The default
/// policy: the `status_line` rule does not run (its switch ships off, WX-5; SL-A); [`analyse_with`] runs it with a channel prior.
#[must_use]
pub fn analyse(text: &str, meta: &Value, records: &[Value]) -> Analysis {
    analyse_with(text, meta, records, None)
}

/// Tests: [`analyse`] with the `status_line` rule on and no channel prior (SL-A).
#[cfg(test)]
pub(crate) fn analyse_sl(text: &str, meta: &Value, records: &[Value]) -> Analysis {
    analyse_with(text, meta, records, Some(&[]))
}

/// [`analyse`] with the status statements of the other documents of the document's channel (WX-4, [`status_statements_of`]): a
/// `status_line` row is added only for a state the item did not already have in the channel at that message's time. `None`: the
/// `status_line` rule does not run (the workspace switch `policies.threads.status_lines` is off, WX-5).
#[must_use]
pub fn analyse_with(text: &str, meta: &Value, records: &[Value], prior: Option<&[Statement]>) -> Analysis {
    let d = Doc::new(text, meta, records);
    let mut a = Analysis {
        messages: d.msgs.len().saturating_sub(1),
        ..Analysis::default()
    };
    if d.is_thread() {
        let mut sents = Vec::new();
        for m in &d.msgs {
            sents.extend(sentences(&d, m));
        }
        rule_status_count(&d, &sents, &mut a);
        rule_notice(&d, &sents, &mut a);
        rule_target(&d, &sents, &mut a);
        rule_tables(&d, &mut a);
        rule_correction(&d, &sents, &mut a);
        rule_dispute(&d, &sents, &mut a);
        rule_approval(&d, &mut a);
        if let Some(prior) = prior {
            status_line::rule_status_line(&d, &mut a, prior);
        }
    }
    rule_action_items(&d, &mut a);
    let _ = d.meta;
    a
}

/// What [`apply_fixes`] did.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Counts {
    pub added: usize,
    pub unmatched: usize,
}

impl Counts {
    #[must_use]
    pub fn to_value(self) -> Value {
        json!({"added": self.added, "unmatched": self.unmatched})
    }
}

/// Apply the entries of a `thread_rows.json` sidecar to `records`: an `add` appends its record unless a record of the same kind quotes
/// the same text.
pub fn apply_fixes(records: &mut Vec<Value>, fixes: &[Value]) -> Counts {
    let mut c = Counts::default();
    let mut have: BTreeSet<(String, String)> = records
        .iter()
        .map(|r| (s(r, "kind"), norm(&s(r, "quote"))))
        .collect();
    let mut have_line: BTreeSet<(String, String, String)> = BTreeSet::new();
    for f in fixes {
        match f.get("kind").and_then(Value::as_str) {
            Some("add") => {
                let Some(r) = f.get("record").filter(|r| r.is_object()) else {
                    c.unmatched += 1;
                    continue;
                };
                let k = (s(r, "kind"), norm(&s(r, "quote")));
                // WX-2: two `status_line` rows may quote the same words for two items (`Nightly-sync-job landing.` under two
                // services); they are told apart by their text, and neither repeats a record or another rule's row of that quote
                let fresh = if f.get("rule").and_then(Value::as_str) == Some("status_line") {
                    !have.contains(&k) && have_line.insert((k.0.clone(), k.1.clone(), norm(&s(r, "text"))))
                } else {
                    have.insert(k.clone())
                };
                if k.1.is_empty() || tks_owner_rule::shapes::problem(r, "record").is_some() || !fresh {
                    c.unmatched += 1;
                    continue;
                }
                let mut r = r.clone();
                let mut prov = Map::new();
                prov.insert(
                    "thread_rule".into(),
                    f.get("rule").cloned().unwrap_or(Value::Null),
                );
                prov.insert("thread_rule_version".into(), json!(VERSION));
                if let Some(b) = f.get("basis") {
                    prov.insert("thread_basis".into(), b.clone());
                }
                r["provenance"] = Value::Object(prov);
                records.push(r);
                c.added += 1;
            }
            _ => c.unmatched += 1,
        }
    }
    c
}

mod status_line;
pub use status_line::{
    MAX_STATUS_LINES, State, Statement, channel_of, items as status_items,
    statements as status_statements_of, states as status_states,
};

#[cfg(test)]
mod class_tests;
#[cfg(test)]
mod class_tests_sl;
#[cfg(test)]
mod class_tests_wp;
#[cfg(test)]
mod tests;
