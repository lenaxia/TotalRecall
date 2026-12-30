//! XL-1 (blind audit #9, cross-document class W9-28): the documents a page's document is linked to by an identifier.
//!
//! A ticket, a review or a PIR is often continued in ANOTHER document: a follow-up ticket that names the first one's id, a ticket
//! that both cite (`found while investigating V…`), the tracking ticket a resolving comment points at. The later state of the item
//! (`filed the RCA ticket …`, `tracking ticket for the long-term fix …`) then sits in the other document and repeats no word of the
//! question, so no search ranks it. XC-1 links chat documents of other channels by a shared identifier; this links any two documents
//! that are not both chat (chat to chat is XC-1's) by one:
//!
//! - the identifiers a document's first-page rows write ([`ids_in`]: an id with a prefix such as `RV-4419021`, a short
//!   letter-and-digits id such as `T30409177`, a PIR number written after `PIR`, a UUID; inside a link only its last path segment,
//!   so an id deep in an unrelated site's URL or in a query string is no link), and the document's own key (a ticket's UUID), which a
//!   follow-up writes when it names it;
//! - another document dated within [`LINK_DAYS`] days of it (either side, not after `as_of`) that holds one as written, when at most
//!   [`LINK_DOCS_MAX`] documents of that window hold it (a dashboard, an account or a pipeline recurs in many);
//! - each linked document gives its BEST rows that are not on the first page (at most [`ROWS_PER_DOC`]; XP-1): none that an
//!   automation wrote ([`automation_lines`]: a bot's or a role's message, a broadcast status or notice line), then the rows that hold
//!   a word of the question before the others, then the newest; a linked document with no such row links nothing. They come after
//!   the first page's direct rows, marked with the document they link from (`linked`, shown as `[linked from <doc> by <id>]`).
//!
//! Only the store's structure is read (dates, keys, the identifiers as written): no word list of any question or corpus.

use super::{Run, closed_forms, doc_backed, holds, row_key, s, text_stems};
use regex::Regex;
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, OnceLock};
use tks_core::ErrorCode;
use tks_core::SortDyn;
use tks_dates::quote_locate::{Form, holds_needle, needle};
use tks_sdk::{Tks, TksError};
use tks_store::Store as _;

/// The read source of the links (not an operation of the dispatcher).
pub const LINKS_OP: &str = "recall.links";
/// The row field that marks a linked document's row: the document it links from.
pub(crate) const LINK_KEY: &str = "linked";
/// The row field that names the identifier of the link.
pub(crate) const LINK_ID_KEY: &str = "linked_by";

/// At most this many documents of the first page are linking documents (the first ones, in page order).
const ANCHORS_MAX: usize = 3;
/// At most this many linked documents per linking document ...
const DOCS_PER_ANCHOR: usize = 1;
/// ... and in all.
const DOCS_MAX: usize = 2;
/// At most this many rows per linked document.
const ROWS_PER_DOC: usize = 2;
/// Linked documents are dated within this many days of the linking document.
const LINK_DAYS: i64 = 14;
/// An identifier held by more than this many documents of the window (the linking document included) is no link.
const LINK_DOCS_MAX: usize = 4;
/// At most this many identifiers per linking document, most specific first.
const IDS_MAX: usize = 6;
/// XP-1 (A9F-4's broadcast test, RX-2's thresholds): a line repeated, its numbers and ids folded, in at least this many documents of
/// the window ...
pub(crate) const BROADCAST_DOCS: usize = 5;
/// ... of at least this many threads (titles), and of at least [`BROADCAST_WORDS`] words, is a broadcast line.
pub(crate) const BROADCAST_THREADS: usize = 4;
pub(crate) const BROADCAST_WORDS: usize = 6;
/// A quote of fewer words (in [`line_form`]) is not tested against the automation lines (too short to place in one line) ...
const QUOTE_WORDS_MIN: usize = 3;
/// A broadcast line has a piece of this many characters without a digit or a link ([`fixed_piece`]).
const PIECE_CHARS_MIN: usize = 16;
/// ... and a quote found as written in a line needs this many characters.
const QUOTE_CHARS_MIN: usize = 12;
/// The first page's byte limit grows by this much per linked row, and its row limit by one: a linked row is added after the page's
/// direct rows and displaces none of them (XL-3).
pub(crate) const BYTES_PER_LINKED_ROW: usize = 500;

pub(crate) fn rx(cell: &'static OnceLock<Regex>, pat: &str) -> &'static Regex {
    cell.get_or_init(|| Regex::new(pat).unwrap_or_else(|_| unreachable!()))
}

/// An identifier as an item is named: an id with a prefix (`RV-4419021`), a short letter-and-digits id (`T30409177`), a UUID.
fn id_rx() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    rx(
        &R,
        r"\b(?:[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}|[A-Za-z]{1,8}-\d{4,}|[A-Za-z]{1,3}\d{5,})\b",
    )
}

/// The identifiers a row's text writes ([`ids_in`]), as written, most specific first (a UUID, then longer first, then text order),
/// at most `max`.
#[must_use]
pub fn ids_in(text: &str, max: usize) -> Vec<String> {
    static URL: OnceLock<Regex> = OnceLock::new();
    static RECORD: OnceLock<Option<Regex>> = OnceLock::new();
    let url = rx(&URL, r"https?://[^\s<>|)\]`]+");
    // a tracked record written with its number (`<word> 414514`), for the record words of the site profile
    let record = tks_site::cached(&RECORD, || {
        let w = &tks_site::site().record_words;
        (!w.is_empty()).then(|| {
            let alt = w.iter().map(|x| regex::escape(x)).collect::<Vec<_>>().join("|");
            Regex::new(&format!(r"\b(?i:{alt})[ #:-]{{0,2}}(\d{{4,}})\b")).unwrap_or_else(|_| unreachable!())
        })
    })
    .as_ref();
    let mut out: Vec<String> = Vec::new();
    let mut push = |s: &str| {
        if !out.iter().any(|x| x == s) {
            out.push(s.to_string());
        }
    };
    // outside links: every id as written
    let plain = url.replace_all(text, " ");
    for m in id_rx().find_iter(&plain) {
        push(m.as_str());
    }
    for c in record.into_iter().flat_map(|r| r.captures_iter(&plain)) {
        if let Some(n) = c.get(1) {
            push(n.as_str());
        }
    }
    // inside a link: only its last path segment, when it is an id (a link to that item); a record link's number
    for u in url.find_iter(text) {
        let path = u
            .as_str()
            .split(['?', '#'])
            .next()
            .unwrap_or("")
            .split_once("://")
            .map_or("", |(_, p)| p)
            .trim_end_matches('/');
        let mut segs: Vec<&str> = path.split('/').collect();
        if segs.len() < 2 {
            continue;
        }
        let last = segs.pop().unwrap_or("");
        let an_id = id_rx().find(last).is_some_and(|m| m.as_str() == last);
        let a_record = last.len() >= 4
            && last.chars().all(|c| c.is_ascii_digit())
            && segs.last().is_some_and(|p| {
                tks_site::site()
                    .record_words
                    .iter()
                    .any(|w| p.eq_ignore_ascii_case(w))
            });
        if an_id || a_record {
            push(last);
        }
    }
    let uuid = |s: &str| s.len() == 36 && s.matches('-').count() == 4;
    out.sort_by_dyn(|a, b| uuid(b).cmp(&uuid(a)).then(b.len().cmp(&a.len())));
    out.truncate(max);
    out
}

fn is_chat(doc: &str, key: &str) -> bool {
    doc.starts_with("sl-") || key.starts_with("sl-")
}

/// XP-1: the comparison form of a line or a quote: lower case, links removed (also inside a markdown link), every run of non-word characters one space, and every
/// word that holds a digit (a date, a time, a count, an id) one `#`, so the same notice on two tickets has one form (RX-2's line key,
/// numbers folded).
#[must_use]
pub fn line_form(text: &str) -> String {
    let mut out = String::new();
    let mut word = String::new();
    let mut digit = false;
    let mut flush = |word: &mut String, digit: &mut bool| {
        if !word.is_empty() {
            if !out.is_empty() {
                out.push(' ');
            }
            if *digit {
                out.push('#');
            } else {
                out.push_str(word);
            }
            word.clear();
        }
        *digit = false;
    };
    let mut rest = text;
    while let Some(c) = rest.chars().next() {
        // a link (`http://` / `https://`, any case) up to a space or one of `<>()[]` is left out, as a separator
        let scheme = ["http://", "https://"]
            .into_iter()
            .find(|p| rest.get(..p.len()).is_some_and(|h| h.eq_ignore_ascii_case(p)))
            .map(str::len);
        let linked = scheme.is_some_and(|n| {
            rest[n..]
                .chars()
                .next()
                .is_some_and(|x| !(x.is_whitespace() || "<>()[]".contains(x)))
        });
        if linked {
            flush(&mut word, &mut digit);
            let end = rest
                .find(|x: char| x.is_whitespace() || "<>()[]".contains(x))
                .unwrap_or(rest.len());
            rest = &rest[end..];
            continue;
        }
        if c.is_alphanumeric() || c == '_' {
            for l in c.to_lowercase() {
                digit |= l.is_ascii_digit();
                word.push(l);
            }
        } else {
            flush(&mut word, &mut digit);
        }
        rest = &rest[c.len_utf8()..];
    }
    flush(&mut word, &mut digit);
    out
}

/// XL-C (debt5-fix D6F-5): the last [`registry_people`] answer, keyed by the database path and its read token (the registry changes
/// only on a write), as `about`'s titles are.
static PEOPLE: crate::token_cache::Slot<HashSet<String>> = Mutex::new(None);

/// [`registry_people`] once per process and read token.
pub(crate) fn registry_people_cached(tks: &Tks) -> Result<Arc<HashSet<String>>, TksError> {
    crate::token_cache::per_token(&PEOPLE, tks, || registry_people(tks))
}

/// The people of the registry (ids, names, aliases), lower case: a message a person wrote is that person's, not an automation's
/// (`tks_threads::authors`, shared with A9F-4, XP-M).
fn registry_people(tks: &Tks) -> Result<HashSet<String>, TksError> {
    let rows = tks
        .with_dispatcher(|x| x.tks.store.query(tks_threads::authors::PEOPLE_SQL, &[]))?
        .map_err(|e| TksError::new(ErrorCode::Internal, format!("recall.links: {e}")))?;
    Ok(tks_threads::authors::people_of(&rows))
}

/// The quotes of the rows of `docs` (trimmed), by document.
fn quotes_of(tks: &Tks, docs: &[&str]) -> Result<HashMap<String, Vec<String>>, TksError> {
    let marks: Vec<String> = (1..=2 * docs.len()).map(|i| format!("?{i}")).collect();
    let mut params: Vec<Value> = Vec::new();
    for d in docs {
        params.extend([json!(d), json!(format!("{d}.md"))]);
    }
    let rows = tks
        .with_dispatcher(|x| {
            x.tks.store.query(
                &format!(
                    "SELECT source_doc AS d, quote AS q FROM commitments WHERE source_doc IN ({})",
                    marks.join(", ")
                ),
                &params,
            )
        })?
        .map_err(|e| TksError::new(ErrorCode::Internal, format!("recall.links: {e}")))?;
    let mut out: HashMap<String, Vec<String>> = HashMap::new();
    for r in rows {
        let d = r
            .get("d")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim_end_matches(".md");
        let q = r.get("q").and_then(Value::as_str).unwrap_or("").trim();
        if !q.is_empty() {
            out.entry(d.to_string()).or_default().push(q.to_string());
        }
    }
    Ok(out)
}

/// A9F-4's author test: is `author` (`Name <login@host>`, `login`, `Last, First`) a person of the registry?
pub(crate) fn is_person(people: &HashSet<String>, author: &str) -> bool {
    tks_threads::authors::is_person(people, author)
}

/// A service or role account as a message block names its author: one word with a separator no person's login or name holds (an
/// ARN, `team-ops-agent`, `rules_engine`). Not [`crate::names::is_machine`] on purpose (XP-M, debt5-fix D6F-8): that one screens a
/// SENDER surface out of name matching and calls any surface with a digit, `-` or `_` before `<` a machine (`Jane Doe-Smith`, a
/// display name with a number), which costs a name match at most; this one decides that every line of a block author is an
/// automation's and drops its rows from a linked page, so it needs one word (a hyphenated two-word name is a person's) and also
/// takes `:` and `/` (an ARN, `svc:pager`), which `is_machine` does not.
fn machine_account(author: &str) -> bool {
    let a = author.trim();
    !a.is_empty() && !a.contains(char::is_whitespace) && a.contains(['-', '_', ':', '/'])
}

/// Who wrote each line of a document: the author of the message block it is in (`--- <author> @ <time>`, the header line included),
/// and before the first block the document's `From:` header (`None` for a block author, `Some` for the header).
pub(crate) fn line_authors(text: &str) -> Vec<(&str, Option<&str>, bool)> {
    let from = text
        .lines()
        .take(12)
        .take_while(|l| !l.trim().is_empty())
        .find_map(|l| l.strip_prefix("From:"))
        .map(|v| v.split(" (").next().unwrap_or(v).trim())
        .filter(|v| !v.is_empty());
    let mut who: Option<&str> = None;
    let mut out = Vec::new();
    for l in text.lines() {
        if let Some(a) = tks_threads::authors::block_author(l) {
            who = Some(a);
        }
        match who {
            Some(w) => out.push((l, Some(w), true)),
            None => out.push((l, from, false)),
        }
    }
    out
}

/// A line's longest piece without a digit or a link, as written and trimmed, when it has [`PIECE_CHARS_MIN`] characters: the part
/// of a notice every copy repeats as it is (the dates, counts and ids around it differ).
pub(crate) fn fixed_piece(line: &str) -> Option<&str> {
    // the spans no copy need repeat: a link, a word (letters, digits, `_`) that holds a digit
    let mut cuts: Vec<(usize, usize)> = Vec::new();
    let mut word: Option<(usize, bool)> = None;
    let mut skip_to = 0;
    for (i, c) in line.char_indices() {
        if i < skip_to {
            continue;
        }
        let url = ["http://", "https://"].iter().any(|p| {
            line.get(i..i + p.len())
                .is_some_and(|h| h.eq_ignore_ascii_case(p))
        });
        if url {
            let start = word.take().map_or(i, |(w, _)| w);
            skip_to = line[i..]
                .find(|x: char| x.is_whitespace() || "<>()[]".contains(x))
                .map_or(line.len(), |e| i + e);
            cuts.push((start, skip_to));
        } else if c.is_alphanumeric() || c == '_' {
            let (w, d) = word.unwrap_or((i, false));
            word = Some((w, d || c.is_ascii_digit()));
        } else if let Some((w, d)) = word.take()
            && d
        {
            cuts.push((w, i));
        }
    }
    if let Some((w, true)) = word {
        cuts.push((w, line.len()));
    }
    let mut start = 0;
    let mut pieces: Vec<&str> = Vec::new();
    for (a, b) in cuts {
        pieces.push(line.get(start..a).unwrap_or(""));
        start = b;
    }
    pieces.push(line.get(start..).unwrap_or(""));
    pieces
        .into_iter()
        .map(str::trim)
        .max_by_key(|p| p.len())
        .filter(|p| p.chars().count() >= PIECE_CHARS_MIN)
}

/// The thread a document belongs to for the broadcast test: a ticket (`Source: ticket` with an `Id:` header line) is its own thread,
/// `ticket:<Id>`, as A9F-4 keys it ("`AppSec` tickets share one title"; XP-T, debt5-fix D6F-7); any other document the title its text
/// gives (its first `Subject:` / `Title:` line), lower case, `Re:` / `Fw:` removed; else its id.
pub(crate) fn thread_of(doc: &str, text: &str) -> String {
    if let Some(t) = tks_threads::authors::ticket_thread(text) {
        return t;
    }
    for l in text.lines().take(40) {
        for k in ["Subject:", "Title:"] {
            if let Some(v) = l.strip_prefix(k)
                && !v.trim().is_empty()
            {
                let mut t = v.trim().to_lowercase();
                while let Some(r) = ["re:", "fw:", "fwd:", "aw:", "wg:"]
                    .iter()
                    .find_map(|p| t.strip_prefix(p))
                {
                    t = r.trim_start().to_string();
                }
                return t;
            }
        }
    }
    doc.to_string()
}

/// XP-1: which of the `open` lines (form -> its [`fixed_piece`]) are broadcast lines: their form is a line of no person in
/// [`BROADCAST_DOCS`] documents of [`BROADCAST_THREADS`] threads of `window`. `form` is the comparison form ([`line_form`] for XP-1;
/// SM-2's `siblings::template_form` also folds a date's month); `authorless` counts a line with no author (a ticket's body) as no
/// person's (SM-2, as DP-2 does; XP-1 does not count it).
pub(crate) fn broadcast_of(
    people: &HashSet<String>,
    open: &HashMap<String, String>,
    window: &[(&str, &str)],
    form: fn(&str) -> String,
    authorless: bool,
) -> HashSet<String> {
    if open.is_empty() {
        return HashSet::new();
    }
    let mut person: HashMap<String, bool> = HashMap::new();
    let mut is_p = |a: &str| {
        if let Some(v) = person.get(a) {
            return *v;
        }
        let v = is_person(people, a);
        person.insert(a.to_string(), v);
        v
    };
    let mut seen: HashMap<&str, (HashSet<&str>, HashSet<String>)> = HashMap::new();
    // a broadcast line holds its fixed piece as written (a copy repeats it verbatim): one literal search per window document finds the lines to fold
    let mut pieces: Vec<&str> = open.values().map(String::as_str).collect();
    pieces.sort_unstable();
    pieces.dedup();
    let alt = pieces
        .iter()
        .map(|p| regex::escape(p))
        .collect::<Vec<_>>()
        .join("|");
    if let Ok(re) = Regex::new(&alt) {
        for (d, text) in window {
            let starts: HashSet<usize> = re
                .find_iter(text)
                .map(|m| text[..m.start()].rfind('\n').map_or(0, |i| i + 1))
                .collect();
            if starts.is_empty() {
                continue;
            }
            let thread = thread_of(d, text);
            for (l, who, _) in line_authors(text) {
                let at = l.as_ptr() as usize - text.as_ptr() as usize;
                if !starts.contains(&at) || who.map_or(!authorless, &mut is_p) {
                    continue;
                }
                if let Some((o, _)) = open.get_key_value(&form(l)) {
                    let e = seen.entry(o.as_str()).or_default();
                    e.0.insert(d);
                    e.1.insert(thread.clone());
                }
            }
        }
    }
    seen.into_iter()
        .filter(|(_, (ds, ts))| ds.len() >= BROADCAST_DOCS && ts.len() >= BROADCAST_THREADS)
        .map(|(k, _)| k.to_string())
        .collect()
}

/// A line as written, its [`line_form`], and whether an automation wrote it (`None`: the broadcast test decides).
type FormedLine = (String, String, Option<bool>);
/// A line as written and its [`line_form`].
type Formed = (String, String);

/// The lines of one document [`automation_lines`] returns: those an automation wrote and the others, each with its [`line_form`]
/// (XL-C: [`by_automation`] reads the forms instead of folding every line again for every row).
#[derive(Debug, Clone, Default)]
pub(crate) struct DocLines {
    pub auto: Vec<String>,
    pub auto_forms: Vec<String>,
    pub other: Vec<String>,
    pub other_forms: Vec<String>,
}

/// How [`automation_lines`] decides (XP-1's rules; SM-2, `siblings`, reads DP-2's template test through the same code): the comparison
/// form of a line, whether a service or role account's block is an automation's without the broadcast test, and whether a line
/// with no author (a ticket's body without a `From:` header) is asked the broadcast test.
#[derive(Clone, Copy)]
pub(crate) struct Rules {
    pub form: fn(&str) -> String,
    pub machine: bool,
    pub authorless: bool,
}

/// XP-1's [`Rules`].
pub(crate) const XP1: Rules = Rules {
    form: line_form,
    machine: true,
    authorless: false,
};

/// XP-1: the lines of each of `docs` an automation wrote, and its other lines, as written (trimmed; lines of at least
/// [`QUOTE_WORDS_MIN`] words). An automation's line: its author is no person of the registry (A9F-4) and is a service or role
/// account ([`machine_account`]), or the line is a broadcast line (repeated in [`BROADCAST_DOCS`] documents of [`BROADCAST_THREADS`]
/// threads of `window`, A9F-4 / RX-2). A line before any message block (a ticket's or a mail's body) is an automation's only by the
/// broadcast test.
pub(crate) fn automation_lines<'a>(
    people: &HashSet<String>,
    docs: &[(&'a str, &'a str, Vec<String>)],
    window: &[(&str, &str)],
    rules: Rules,
) -> HashMap<&'a str, DocLines> {
    let mut person: HashMap<String, bool> = HashMap::new();
    let mut is_p = |a: &str| {
        *person
            .entry(a.to_string())
            .or_insert_with(|| is_person(people, a))
    };
    // the lines whose broadcast test decides: by no person, not by a service account
    // (document, its lines: form, an automation's (None: by the broadcast test))
    let mut lines: Vec<(&str, Vec<FormedLine>)> = Vec::new();
    // the lines the broadcast test decides (form -> its longest piece without a digit or a link, as written)
    let mut open: HashMap<String, String> = HashMap::new();
    for (d, text, quotes) in docs {
        // the broadcast test runs only for a line that holds the quote of one of the document's rows (no other line is asked about)
        let forms: Vec<String> = quotes
            .iter()
            .map(|q| (rules.form)(q))
            .filter(|q| q.split(' ').count() >= QUOTE_WORDS_MIN)
            .collect();
        let quoted = |l: &str, k: &str| {
            quotes
                .iter()
                .any(|q| q.chars().count() >= QUOTE_CHARS_MIN && l.contains(q.as_str()))
                || forms.iter().any(|q| k.contains(q.as_str()))
        };
        let mut v = Vec::new();
        for (l, who, block) in line_authors(text) {
            let k = (rules.form)(l);
            let n = k.split(' ').count();
            if k.is_empty() || n < QUOTE_WORDS_MIN {
                continue;
            }
            let auto = match who {
                w if w.map_or(rules.authorless, |w| !is_p(w)) => {
                    if block && rules.machine && w.is_some_and(machine_account) {
                        Some(true)
                    } else if n >= BROADCAST_WORDS
                        && quoted(l, &k)
                        && let Some(f) = fixed_piece(l)
                    {
                        open.insert(k.clone(), f.to_string());
                        None
                    } else {
                        Some(false)
                    }
                }
                _ => Some(false),
            };
            v.push((l.trim().to_string(), k, auto));
        }
        lines.push((d, v));
    }
    let broadcast = broadcast_of(people, &open, window, rules.form, rules.authorless);
    lines
        .into_iter()
        .map(|(d, v)| {
            let (mut auto, mut other): (Vec<Formed>, Vec<Formed>) = (Vec::new(), Vec::new());
            for (l, k, a) in v {
                if a.unwrap_or_else(|| broadcast.contains(&k)) {
                    auto.push((l, k));
                } else {
                    other.push((l, k));
                }
            }
            // a line's form follows from the line: equal neighbours have equal forms, so the lines dedup as before
            auto.dedup_by(|x, y| x.0 == y.0);
            other.dedup_by(|x, y| x.0 == y.0);
            let (auto, auto_forms) = auto.into_iter().unzip();
            let (other, other_forms) = other.into_iter().unzip();
            (
                d,
                DocLines {
                    auto,
                    auto_forms,
                    other,
                    other_forms,
                },
            )
        })
        .collect()
}

/// XP-1: did an automation write the row? The lines of its document that hold its quote as written (at least
/// [`QUOTE_CHARS_MIN`] characters), else those that hold it in [`line_form`] (at least [`QUOTE_WORDS_MIN`] words), are all lines
/// an automation wrote (`auto`), and there is one. The forms are the lines' [`line_form`]s, as [`automation_lines`] built them. The
/// quote is placed by the shared locator (`tks_dates::quote_locate`, its table's XP-1 row; LC-1, debt7 D8F-9): the
/// [`Form::Trimmed`] needle, then the `line_form` needle, each in a line, first occurrence anywhere ([`holds_needle`]).
pub(crate) fn by_automation(row: &Value, l: &DocLines, form: fn(&str) -> String) -> bool {
    let raw = needle(s(row, "quote"), Form::Trimmed);
    let held = |x: &String| holds_needle(x, &raw);
    if raw.chars().count() >= QUOTE_CHARS_MIN && l.auto.iter().chain(&l.other).any(held) {
        return l.auto.iter().any(held) && !l.other.iter().any(held);
    }
    let q = form(&raw);
    let held = |f: &String| holds_needle(f, &q);
    !q.is_empty()
        && q.split(' ').count() >= QUOTE_WORDS_MIN
        && l.auto_forms.iter().any(held)
        && !l.other_forms.iter().any(held)
}

/// [`LINKS_OP`]: `{anchors: [{doc_id, ids}], until?, days?}` -> `{links: [{doc_id, linked: [{doc_id, date, by}]}]}`. For each
/// anchor, the documents dated within `days` of it (either side, not after `until`) that hold one of its distinctive identifiers (its
/// `ids` and its own key when that is a UUID; distinctive: held by at most [`LINK_DOCS_MAX`] documents of its window), not both chat,
/// most identifiers first, then nearest, then by id. One query over the documents of the windows.
///
/// # Errors
/// `INVALID_REQUEST` without anchors; a store error as `INTERNAL`.
#[allow(clippy::too_many_lines)] // one pass: the anchors, the query, each anchor's links
pub fn links(tks: &Tks, req: &Value) -> Result<Value, TksError> {
    // an anchor: key, date, window, identifiers (its own UUID key first)
    struct A {
        doc: String,
        key: String,
        lo: String,
        hi: String,
        day: chrono::NaiveDate,
        ids: Vec<String>,
    }
    let err = |e: &dyn std::fmt::Display| TksError::new(ErrorCode::Internal, format!("recall.links: {e}"));
    let asked: Vec<(String, Vec<String>)> = req
        .get("anchors")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|a| {
            let d = a.get("doc_id")?.as_str()?.trim_end_matches(".md").to_string();
            let ids = a
                .get("ids")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .filter(|i| i.len() >= 5)
                .map(str::to_string)
                .take(IDS_MAX)
                .collect();
            Some((d, ids))
        })
        .take(8)
        .collect();
    // SM-2 (`siblings::prune`): pairs of rows whose documents are read as window anchors too, without identifiers of their own
    let pairs: &[Value] = req
        .get("pairs")
        .and_then(Value::as_array)
        .map_or(&[], Vec::as_slice);
    let mut asked = asked;
    for p in pairs {
        for i in 0..2 {
            let d = crate::siblings::side(p, i).0.to_string();
            if !asked.iter().any(|a| a.0 == d) {
                asked.push((d, Vec::new()));
            }
        }
    }
    if asked.is_empty() {
        return Err(TksError::new(
            ErrorCode::InvalidRequest,
            "recall.links: anchors are required",
        ));
    }
    let days = req.get("days").and_then(Value::as_i64).unwrap_or(14).clamp(1, 60);
    let until = req.get("until").and_then(Value::as_str).unwrap_or("9999-12-31");
    let until = until.get(..10).unwrap_or(until).to_string();
    let g = |r: &tks_store::Row, k: &str| r.get(k).and_then(Value::as_str).unwrap_or("").to_string();
    // the anchors: key, date, window, identifiers (their own UUID key first)
    let mut anchors: Vec<A> = Vec::new();
    for (d, ids) in asked {
        let rows = tks
            .with_dispatcher(|x| {
                x.tks.store.query(
                    "SELECT d.doc_id, d.external_key, r.anchor_date FROM documents d JOIN document_revisions r \
                     ON r.doc_id = d.doc_id AND r.revision = d.current_revision WHERE d.doc_id = ?1 OR d.doc_id = ?1 || '.md'",
                    &[json!(d)],
                )
            })?
            .map_err(|e| err(&e))?;
        let Some(r) = rows.first() else {
            continue;
        };
        let Ok(day) = chrono::NaiveDate::parse_from_str(&g(r, "anchor_date"), "%Y-%m-%d") else {
            continue;
        };
        let key = g(r, "external_key");
        let mut ids = ids;
        let uuid = key.len() == 36 && key.matches('-').count() == 4;
        if uuid && !ids.contains(&key) {
            ids.insert(0, key.clone());
        }
        ids.truncate(IDS_MAX);
        if ids.is_empty() && pairs.is_empty() {
            continue;
        }
        anchors.push(A {
            doc: g(r, "doc_id").trim_end_matches(".md").to_string(),
            key,
            lo: (day - chrono::Duration::days(days)).to_string(),
            hi: (day + chrono::Duration::days(days))
                .to_string()
                .min(until.clone()),
            day,
            ids,
        });
    }
    if anchors.is_empty() {
        return Ok(json!({"links": []}));
    }
    let mut ids: Vec<&str> = Vec::new();
    for a in &anchors {
        for i in &a.ids {
            if !ids.contains(&i.as_str()) {
                ids.push(i);
            }
        }
    }
    // the documents of the windows, each read once; the identifiers are looked up in the text here (a substring test per
    // identifier, as written), not in SQL, where each one would scan every window document's text again
    let dated: Vec<String> = (0..anchors.len())
        .map(|k| {
            format!(
                "(r.anchor_date >= ?{} AND r.anchor_date <= ?{})",
                2 * k + 1,
                2 * k + 2
            )
        })
        .collect();
    let sql = format!(
        "SELECT d.doc_id, d.external_key, r.anchor_date, r.text FROM documents d JOIN document_revisions r ON r.doc_id = d.doc_id \
         AND r.revision = d.current_revision WHERE {} ORDER BY r.anchor_date, d.doc_id",
        dated.join(" OR ")
    );
    let mut params: Vec<Value> = Vec::new();
    for a in &anchors {
        params.extend([json!(a.lo), json!(a.hi)]);
    }
    let rows = tks
        .with_dispatcher(|x| x.tks.store.query(&sql, &params))?
        .map_err(|e| err(&e))?;
    // (doc, key, date, which identifiers it holds), the documents that hold at least one
    let held: Vec<(String, String, String, Vec<bool>)> = rows
        .iter()
        .filter_map(|r| {
            let text = r.get("text").and_then(Value::as_str).unwrap_or("");
            let on: Vec<bool> = ids.iter().map(|i| text.contains(i)).collect();
            on.iter().any(|b| *b).then(|| {
                (
                    g(r, "doc_id").trim_end_matches(".md").to_string(),
                    g(r, "external_key"),
                    g(r, "anchor_date"),
                    on,
                )
            })
        })
        .collect();
    let mut out: Vec<(String, Vec<Value>)> = Vec::new();
    for a in anchors.iter().filter(|a| !a.ids.is_empty()) {
        let pos: Vec<usize> = a
            .ids
            .iter()
            .filter_map(|i| ids.iter().position(|y| y == i))
            .collect();
        let inwin = |h: &(String, String, String, Vec<bool>)| h.2 >= a.lo && h.2 <= a.hi;
        // how many documents of the window hold each identifier (the anchor itself counted once)
        let n: Vec<usize> = pos
            .iter()
            .map(|&p| 1 + held.iter().filter(|h| inwin(h) && h.0 != a.doc && h.3[p]).count())
            .collect();
        let mut found: Vec<(usize, i64, String, Value)> = Vec::new();
        for h in held.iter().filter(|h| inwin(h) && h.0 != a.doc) {
            if is_chat(&a.doc, &a.key) && is_chat(&h.0, &h.1) {
                continue; // XC-1's
            }
            let by: Vec<&str> = pos
                .iter()
                .zip(&n)
                .filter(|(p, c)| h.3[**p] && **c <= LINK_DOCS_MAX)
                .map(|(p, _)| ids[*p])
                .collect();
            if by.is_empty() {
                continue;
            }
            let Ok(day) = chrono::NaiveDate::parse_from_str(&h.2, "%Y-%m-%d") else {
                continue;
            };
            found.push((
                by.len(),
                (day - a.day).num_days().abs(),
                h.0.clone(),
                json!({"doc_id": h.0, "date": h.2, "by": by}),
            ));
        }
        found.sort_by_dyn(|x, y| y.0.cmp(&x.0).then(x.1.cmp(&y.1)).then(x.2.cmp(&y.2)));
        out.push((
            a.doc.clone(),
            found.into_iter().take(4).map(|f| f.3).collect::<Vec<_>>(),
        ));
    }
    // XP-1: each linked document's lines, those an automation wrote apart (the page leaves its rows out)
    let text_of = |d: &str| {
        rows.iter()
            .find(|r| g(r, "doc_id").trim_end_matches(".md") == d)
            .and_then(|r| r.get("text").and_then(Value::as_str))
            .unwrap_or("")
    };
    let mut wanted: Vec<&str> = Vec::new();
    for (_, l) in &out {
        for b in l {
            let d = s(b, "doc_id");
            if !wanted.contains(&d) {
                wanted.push(d);
            }
        }
    }
    let window: Vec<(&str, &str)> = rows
        .iter()
        .map(|r| {
            (
                r.get("doc_id")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .trim_end_matches(".md"),
                r.get("text").and_then(Value::as_str).unwrap_or(""),
            )
        })
        .collect();
    let lines = if wanted.is_empty() {
        HashMap::new()
    } else {
        let people = registry_people_cached(tks)?;
        let quotes = quotes_of(tks, &wanted)?;
        let docs: Vec<(&str, &str, Vec<String>)> = wanted
            .iter()
            .map(|d| (*d, text_of(d), quotes.get(*d).cloned().unwrap_or_default()))
            .collect();
        automation_lines(&people, &docs, &window, XP1)
    };
    let out: Vec<Value> = out
        .iter()
        .map(|(d, l)| {
            let linked: Vec<Value> = l
                .iter()
                .map(|b| {
                    let mut b = b.clone();
                    if let Some(x) = lines.get(s(&b, "doc_id")) {
                        b["auto"] = json!(x.auto);
                        b["other"] = json!(x.other);
                        // XL-C: the forms `best` tests the folded quote against, built once here
                        b["auto_forms"] = json!(x.auto_forms);
                        b["other_forms"] = json!(x.other_forms);
                    }
                    b
                })
                .collect();
            json!({"doc_id": d, "linked": linked})
        })
        .collect();
    if pairs.is_empty() {
        return Ok(json!({"links": out}));
    }
    let people = registry_people_cached(tks)?;
    Ok(json!({"links": out, "apart": crate::siblings::apart(&people, pairs, &window)}))
}

/// The rows the linked documents of the first page's documents give, in the linking documents' page order, each with its
/// [`LINK_KEY`] mark. `region` is how many rows the first page holds at most; `terms` are the question's (XP-1).
pub(crate) fn rows(
    run: &mut Run<'_>,
    picked: &[&Value],
    region: usize,
    as_of: Option<&str>,
    terms: &[(String, String)],
) -> Vec<Value> {
    let region = region.min(picked.len());
    let mut order: Vec<String> = Vec::new();
    let mut ids: HashMap<String, Vec<String>> = HashMap::new();
    for r in picked.iter().take(region) {
        if !doc_backed(r) {
            continue;
        }
        let d = s(r, "doc_id").trim_end_matches(".md").to_string();
        if d.is_empty() {
            continue;
        }
        if !order.contains(&d) {
            if order.len() >= ANCHORS_MAX {
                continue;
            }
            order.push(d.clone());
        }
        let e = ids.entry(d).or_default();
        for x in ids_in(&format!("{} {}", s(r, "text"), s(r, "quote")), IDS_MAX) {
            if !e.contains(&x) {
                e.push(x);
            }
        }
    }
    if order.is_empty() {
        return Vec::new();
    }
    let mut req = json!({
        "anchors": order.iter().map(|d| json!({"doc_id": d, "ids": ids.get(d).cloned().unwrap_or_default()})).collect::<Vec<_>>(),
        "days": LINK_DAYS,
    });
    if let Some(d) = as_of {
        req["until"] = json!(d);
    }
    let r = run.call(LINKS_OP, req);
    let on_page: HashSet<String> = picked.iter().take(region).map(|r| row_key(r)).collect();
    let want = closed_forms(terms);
    let mut taken_docs: Vec<String> = Vec::new();
    let mut out = Vec::new();
    for l in r.get("links").and_then(Value::as_array).into_iter().flatten() {
        let a = s(l, "doc_id").to_string();
        if !order.contains(&a) {
            continue;
        }
        let mut per = 0;
        for b in l.get("linked").and_then(Value::as_array).into_iter().flatten() {
            if per >= DOCS_PER_ANCHOR || taken_docs.len() >= DOCS_MAX {
                break;
            }
            let bd = s(b, "doc_id").to_string();
            if taken_docs.contains(&bd) {
                continue;
            }
            let by = b
                .get("by")
                .and_then(Value::as_array)
                .and_then(|v| v.first())
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let rs: Vec<Value> = dated_rows(run, &bd)
                .into_iter()
                .filter(|x| doc_backed(x) && !on_page.contains(&row_key(x)))
                .filter(|x| as_of.is_none_or(|d| super::row_day(x) <= d.get(..10).unwrap_or(d)))
                .collect();
            let rs = best(rs, b, terms, &want);
            let mut n = 0;
            for mut x in rs {
                if n >= ROWS_PER_DOC {
                    break;
                }
                if out.iter().any(|y: &Value| row_key(y) == row_key(&x)) {
                    continue;
                }
                x[LINK_KEY] = json!(a);
                x[LINK_ID_KEY] = json!(by);
                out.push(x);
                n += 1;
            }
            if n > 0 {
                taken_docs.push(bd);
                per += 1;
            }
        }
    }
    out
}

/// XP-1: a linked document's rows in the order the page takes them: none an automation wrote (a bot's or a role's message, a
/// broadcast notice: `link`'s `auto` lines, [`by_automation`]); its newest row (a row dated by its own message before a row dated
/// only by its document's revision; stable: the store's order breaks ties), the item's latest state; then the rows that hold a word
/// of the question, newest first; then the others, newest first (XP-2).
fn best(rs: Vec<Value>, link: &Value, terms: &[(String, String)], want: &[String]) -> Vec<Value> {
    let lines = |k: &str| -> Vec<String> {
        link.get(k)
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(str::to_string)
            .collect()
    };
    // the forms `link` carries (XL-C); a link without them (or not one per line) gets them folded here, once per document
    let forms = |k: &str, of: &[String]| -> Vec<String> {
        Some(lines(k))
            .filter(|f| f.len() == of.len())
            .unwrap_or_else(|| of.iter().map(|l| line_form(l)).collect())
    };
    let (auto, other) = (lines("auto"), lines("other"));
    let dl = DocLines {
        auto_forms: forms("auto_forms", &auto),
        other_forms: forms("other_forms", &other),
        auto,
        other,
    };
    let mut rs: Vec<Value> = rs
        .into_iter()
        .filter(|x| !by_automation(x, &dl, line_form))
        .collect();
    let asked = |r: &Value| {
        let st = text_stems(&format!("{} {}", s(r, "text"), s(r, "quote")), want);
        terms.iter().any(|(_, t)| holds(&st, t))
    };
    let newest = |r: &Value| (r.get("stated").is_some(), super::row_day(r).to_string());
    rs.sort_by_cached_key_dyn(|r| std::cmp::Reverse(newest(r)));
    // the newest row (the item's latest state) first, then the rows that hold a word of the question, then the others, newest first
    if rs.len() > 2 {
        rs[1..].sort_by_cached_key_dyn(|r| std::cmp::Reverse((asked(r), newest(r))));
    }
    rs
}

/// The rows of one document (`commitments.query`), each with its own day (`date`: the message's, else the record's observed day).
fn dated_rows(run: &mut Run<'_>, doc: &str) -> Vec<Value> {
    let raw = run.call("commitments.query", json!({"doc": doc, "limit": 40}));
    let days: Vec<Option<(String, bool)>> = raw
        .get("commitments")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|c| {
            let st = c.get("stated_at").and_then(Value::as_str);
            tks_dates::record_day(st, c.get("observed_at").and_then(Value::as_str))
                .map(|d| (d, st.is_some_and(|x| x.len() >= 10)))
        })
        .collect();
    super::commitment_rows(&raw)
        .into_iter()
        .zip(days)
        .map(|(mut r, d)| {
            if let Some((d, stated)) = d {
                r["date"] = json!(d);
                if stated {
                    r["stated"] = json!(true);
                }
            }
            r
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// LC-1 (debt7 D8F-9): `by_automation` through the shared locator answers as XP-1's own `contains` tests did, over quotes as
    /// written (inner spacing, case, a quote across two lines, short, empty, padded) and documents whose lines are an automation's,
    /// a person's, both or neither.
    #[test]
    fn by_automation_is_xp1s_definition() {
        fn before(row: &Value, l: &DocLines) -> bool {
            let raw = s(row, "quote").trim();
            if raw.chars().count() >= QUOTE_CHARS_MIN
                && (l.auto.iter().chain(&l.other).any(|x| x.contains(raw)))
            {
                return l.auto.iter().any(|x| x.contains(raw)) && !l.other.iter().any(|x| x.contains(raw));
            }
            let q = line_form(raw);
            let held = |f: &String| f.contains(q.as_str());
            !q.is_empty()
                && q.split(' ').count() >= QUOTE_WORDS_MIN
                && l.auto_forms.iter().any(held)
                && !l.other_forms.iter().any(held)
        }
        let lines = |auto: &[&str], other: &[&str]| DocLines {
            auto: auto.iter().map(|x| (*x).to_string()).collect(),
            auto_forms: auto.iter().map(|x| line_form(x)).collect(),
            other: other.iter().map(|x| (*x).to_string()).collect(),
            other_forms: other.iter().map(|x| line_form(x)).collect(),
        };
        let a1 = "Halden export bot: the nightly export to Quarn finished, 4120 rows written.";
        let a2 = "Deploy 7f3c2a1 to prod completed in 42 minutes (2030-03-04).";
        let p1 = "Ilka: the nightly export to Quarn finished, I checked the rows.";
        let p2 = "Pascoe: please rerun Deploy 7f3c2a1 tomorrow.";
        let docs = [
            lines(&[a1, a2], &[]),
            lines(&[a1], &[p1]),
            lines(&[], &[p1, p2]),
            lines(&[a2], &[p2]),
            lines(&[], &[]),
        ];
        let quotes = [
            "the nightly export to Quarn finished, 4120 rows written.",
            "  the nightly export to Quarn finished  ",
            "The Nightly Export to quarn finished",
            "the nightly export to Quarn finished, I checked",
            "Deploy 7f3c2a1 to prod completed",
            "deploy 9e1b to prod completed in 40 minutes",
            "4120 rows written.\nIlka: the nightly",
            "rows written",
            "Deploy 7f3c2a1",
            "",
            "   ",
            "please rerun Deploy 7f3c2a1 tomorrow",
        ];
        for (d, l) in docs.iter().enumerate() {
            for q in quotes {
                let row = json!({"quote": q});
                assert_eq!(
                    by_automation(&row, l, line_form),
                    before(&row, l),
                    "doc {d} quote {q:?}"
                );
            }
        }
    }

    /// The one-pass `line_form` equals its definition: links (any case) replaced by a space, lower case, split on non-word
    /// characters, a word holding a digit one `#`.
    #[test]
    fn line_form_is_its_definition() {
        let def = |t: &str| -> String {
            let plain = Regex::new(r"(?i)https?://[^\s<>()\[\]]+")
                .unwrap()
                .replace_all(t, " ");
            plain
                .to_lowercase()
                .split(|c: char| !(c.is_alphanumeric() || c == '_'))
                .filter(|w| !w.is_empty())
                .map(|w| {
                    if w.chars().any(|c| c.is_ascii_digit()) {
                        "#".to_string()
                    } else {
                        w.to_string()
                    }
                })
                .collect::<Vec<_>>()
                .join(" ")
        };
        for t in [
            "Team Queue [orrin-appsec](https://t.example.invalid/rg/orrin?tab=x) failed the First Reply SLA.",
            "--- svc:queue-bot/session-4318 @ 2030-03-14T18:00:46Z (correspondence)",
            "See HTTPS://X.example/a(b) and http://y/z]tail; Ünïcode Straße 12ab_cd snake_case",
            "[auto-tidy] Stopping after 4 failed runs in a row; next try tomorrow.",
            "",
            "  ",
            "ä€ http:/ not a link https:// x",
        ] {
            assert_eq!(line_form(t), def(t), "{t}");
        }
    }

    #[test]
    fn reads_ids_outside_and_at_the_end_of_links() {
        tks_site::with_site(
            tks_site::Site::example(),
            reads_ids_outside_and_at_the_end_of_links_body,
        );
    }

    fn reads_ids_outside_and_at_the_end_of_links_body() {
        let t = "see RV-4419021 and T30409177; tracking https://tix.example.com/P5953073 \
                 dashboard https://metrics.example.com/d/Q12345678/view?x=R98765432 PIR 871203 \
                 follow-up 0a1b2c3d-1111-2222-3333-444455556666";
        let i = ids_in(t, 10);
        for x in [
            "RV-4419021",
            "T30409177",
            "P5953073",
            "871203",
            "0a1b2c3d-1111-2222-3333-444455556666",
        ] {
            assert!(i.iter().any(|y| y == x), "{x} in {i:?}");
        }
        assert!(!i.iter().any(|y| y == "Q12345678" || y == "R98765432"), "{i:?}");
        assert_eq!(i[0], "0a1b2c3d-1111-2222-3333-444455556666");
    }
}
