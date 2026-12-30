//! Derived facts: a deterministic projection of reconciled commitment records onto fact candidates (no LLM).
//! Port of `tks/derive.py`; the module docstring of the reference explains every rule. Thresholds and word lists are the
//! `DERIVE_*` constants of `tks/passes_config.py` (generated into [`crate::config_data`]).

use crate::config_data as C;
use crate::util::{clen, nws, str_at, truthy};
use chrono::NaiveDate;
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::OnceLock;
use tks_candidates::{is_generic, normalize};
use tks_chunker::{locate, norm_ws};
use tks_core::CollectBTree;
use tks_core::SortDyn;
use tks_dates::pyre::Regex;
use tks_dates::{doc_anchor, parse_date_value, resolve, resolve_field};
use tks_engine::registry::StoreRegistry;
use tks_ontology::{PREDICATES, normalize_type_guess};
use tks_owner_rule::shapes::problem;
use tks_store::Store;
use tks_textnorm::{match_key, tail};

fn rx_new(p: &str, icase: bool) -> Regex {
    Regex::new_py(p, icase).unwrap_or_else(|_| Regex::never())
}

fn chars(s: &str) -> Vec<char> {
    s.chars().collect()
}

fn sub(c: &[char], a: usize, b: usize) -> String {
    let b = b.min(c.len());
    let a = a.min(b);
    c[a..b].iter().collect()
}

/// `re.sub(pattern, repl, s)` for a pattern compiled by [`Regex`]: every match replaced (zero-width matches are not produced by the
/// patterns used here).
fn re_sub(rx: &Regex, repl: &str, s: &str) -> String {
    let c = chars(s);
    let mut out = String::new();
    let mut last = 0;
    for m in rx.find_all(&c) {
        let (a, b) = (m.start(), m.end());
        out.push_str(&sub(&c, last, a));
        out.push_str(repl);
        last = b;
    }
    out.push_str(&sub(&c, last, c.len()));
    out
}

struct Rxs {
    tag_cells: Regex,
    tags: Regex,
    multi_owner: Regex,
    table_open: Regex,
    neg_progress: Regex,
    progress: Regex,
    marker: Regex,
    sent_split: Regex,
}

fn alt(words: &[&str]) -> String {
    words.join("|")
}

fn rxs() -> &'static Rxs {
    static CELL: OnceLock<Rxs> = OnceLock::new();
    CELL.get_or_init(|| Rxs {
        tag_cells: rx_new(r"<t[dh][^>]*>([\s\S]*?)</t[dh]>", true),
        tags: rx_new(r"<[^>]+>", false),
        multi_owner: rx_new(r"[,;/&+]|\band\b", true),
        table_open: rx_new(r"<t[dh][\s>]", true),
        neg_progress: rx_new(r"(?:\bnot|n't|\bnever|\byet to|\bno)\s+(?:\w+\s+){0,2}$", true),
        progress: rx_new(&format!(r"\b(?:{})\b", alt(C::DERIVE_PROGRESS_MARKERS)), true),
        marker: rx_new(&format!(r"\b(?:{})\b", alt(C::DERIVE_OWNERSHIP_MARKERS)), true),
        sent_split: rx_new(r"(?<=[.!?])\s+|\n+", false),
    })
}

/// `_rx(words)`: `(?<![A-Za-z0-9])(?:w1|w2...)(?![A-Za-z0-9])`, case-insensitive.
fn word_rx(words: &[&str]) -> Regex {
    rx_new(
        &format!(r"(?<![A-Za-z0-9])(?:{})(?![A-Za-z0-9])", alt(words)),
        true,
    )
}

macro_rules! cached_rx {
    ($name:ident, $words:expr) => {
        fn $name() -> &'static Regex {
            static CELL: OnceLock<Regex> = OnceLock::new();
            CELL.get_or_init(|| word_rx($words))
        }
    };
}

cached_rx!(rx_stale_markers, C::DERIVE_STALE_MARKERS);
cached_rx!(rx_stale_self, C::DERIVE_STALE_SELF_REF);
cached_rx!(rx_forward, C::DERIVE_FORWARD_MARKERS);
cached_rx!(rx_forward_date, C::DERIVE_FORWARD_DATE_MARKERS);
cached_rx!(rx_date_token, C::DERIVE_DATE_TOKEN);
cached_rx!(rx_closure_markers, C::DERIVE_CLOSURE_MARKERS);
cached_rx!(rx_not_completed, C::DERIVE_NOT_COMPLETED_CUES);
cached_rx!(rx_deprecation, C::DERIVE_DEPRECATION_WORDS);
cached_rx!(rx_hypothetical, C::DERIVE_HYPOTHETICAL_CUES);
cached_rx!(rx_certain_end, C::DERIVE_CERTAIN_END_PHRASES);
cached_rx!(rx_dated_end, C::DERIVE_DATED_END_PHRASES);
cached_rx!(rx_wait, C::DERIVE_WAIT_PHRASES);
cached_rx!(rx_blocker_stated, C::DERIVE_BLOCKER_STATED);

fn rx_closure_cues() -> &'static Regex {
    static CELL: OnceLock<Regex> = OnceLock::new();
    CELL.get_or_init(|| {
        let mut w: Vec<&str> = C::DERIVE_CLOSURE_CONDITIONALS.to_vec();
        w.extend([
            "not", "never", "n't", "no", "yet to", "isn't", "hasn't", "need", "needs", "until",
        ]);
        word_rx(&w)
    })
}

thread_local! {
    /// A rule version forced for the current thread (tests and the conformance adapter; the reference sets the environment variable).
    static FORCED_RULE_VERSION: std::cell::Cell<Option<i64>> = const { std::cell::Cell::new(None) };
}

/// Run `f` with the rule version forced to `version` on this thread (`None`: the environment / the code default).
pub fn with_rule_version<T>(version: Option<i64>, f: impl FnOnce() -> T) -> T {
    let before = FORCED_RULE_VERSION.with(|c| c.replace(version));
    let out = f();
    FORCED_RULE_VERSION.with(|c| c.set(before));
    out
}

/// The rule version forced on this thread by [`with_rule_version`], if any.
#[must_use]
pub fn forced_rule_version() -> Option<i64> {
    FORCED_RULE_VERSION.with(std::cell::Cell::get)
}

/// `TKS_DERIVE_RULE_VERSION` (default `DERIVE_RULE_VERSION`).
#[must_use]
pub fn rule_version() -> i64 {
    if let Some(v) = FORCED_RULE_VERSION.with(std::cell::Cell::get) {
        return v;
    }
    std::env::var("TKS_DERIVE_RULE_VERSION")
        .ok()
        .and_then(|v| v.trim().parse::<i64>().ok())
        .unwrap_or(C::DERIVE_RULE_VERSION)
}

/// `derive.enabled()`: `TKS_DERIVE=0` switches the projection off in `reconcile`.
#[must_use]
pub fn enabled() -> bool {
    std::env::var("TKS_DERIVE").map_or(true, |v| v.trim() != "0")
}

/// The `commitments.rec_id` this record gets on ingest (the formula of `commitments.validate_record`).
#[must_use]
pub fn record_id(meta: &Value, rec: &Value) -> String {
    use sha2::{Digest, Sha256};
    let body = nws(rec, "text");
    let raw = [
        str_at(meta, "file").unwrap_or("None").to_string(),
        str_at(rec, "kind").unwrap_or("").to_string(),
        body.to_lowercase(),
    ]
    .join("|");
    let h = Sha256::digest(raw.as_bytes());
    tks_store::hex(&h)[..16].to_string()
}

// ---------------------------------------------------------------------------------------------------------------------
// evidence around a record's quote
// ---------------------------------------------------------------------------------------------------------------------

fn cells(s: &str) -> Vec<String> {
    let r = rxs();
    let c = chars(s);
    if r.table_open.search(&c).is_some() {
        return r
            .tag_cells
            .find_all(&c)
            .iter()
            .map(|m| norm_ws(&re_sub(&r.tags, " ", &m.text(&c, 1).unwrap_or_default())))
            .collect();
    }
    // re.split(r"\||\t| {2,}", s)
    let mut parts: Vec<String> = Vec::new();
    let mut cur = String::new();
    let mut i = 0;
    while i < c.len() {
        match c[i] {
            '|' | '\t' => {
                parts.push(std::mem::take(&mut cur));
                i += 1;
            }
            ' ' if c.get(i + 1) == Some(&' ') => {
                parts.push(std::mem::take(&mut cur));
                while c.get(i) == Some(&' ') {
                    i += 1;
                }
            }
            ch => {
                cur.push(ch);
                i += 1;
            }
        }
    }
    parts.push(cur);
    let mut parts: Vec<String> = parts.iter().map(|p| norm_ws(p)).collect();
    if parts.first().is_some_and(String::is_empty) {
        parts.remove(0);
    }
    if parts.last().is_some_and(String::is_empty) {
        parts.pop();
    }
    parts
}

fn has(hay: &str, needle: &str) -> bool {
    let n = normalize(needle);
    !n.is_empty() && format!(" {} ", normalize(hay)).contains(&format!(" {n} "))
}

fn chunk_of<'a>(rec: &Value, by_id: &BTreeMap<&str, &'a Value>) -> Option<&'a Value> {
    for s in rec
        .get("sources")
        .and_then(Value::as_array)
        .map_or(&[][..], Vec::as_slice)
    {
        let st = tks_core::pyval::py_str(s);
        let cid = st.split_once(':').map_or(st.as_str(), |(_, r)| r);
        if let Some(c) = by_id.get(cid) {
            return Some(c);
        }
    }
    None
}

#[derive(Default)]
struct Evidence {
    kind: Option<String>,
    row_text: String,
    cells: Vec<String>,
    header_cells: Vec<String>,
    item_text: String,
}

fn evidence(text: &[char], chunk: Option<&Value>, quote: &str) -> Evidence {
    let mut ev = Evidence {
        kind: chunk.and_then(|c| str_at(c, "kind")).map(str::to_string),
        ..Evidence::default()
    };
    let Some(chunk) = chunk else {
        return ev;
    };
    if quote.is_empty() {
        return ev;
    }
    let tstr: String = text.iter().collect();
    let start = chunk.get("start").and_then(Value::as_i64).unwrap_or(0);
    let Some((s0, s1)) = locate(&tstr, quote, start).or_else(|| locate(&tstr, quote, 0)) else {
        return ev;
    };
    match str_at(chunk, "kind") {
        Some("table") => {
            for r in chunk
                .get("rows")
                .and_then(Value::as_array)
                .map_or(&[][..], Vec::as_slice)
            {
                let rs = usize::try_from(r.get("start").and_then(Value::as_u64).unwrap_or(0)).unwrap_or(0);
                let re = usize::try_from(r.get("end").and_then(Value::as_u64).unwrap_or(0)).unwrap_or(0);
                if rs < s1 && s0 < re + 1 {
                    ev.row_text = sub(text, rs, re);
                    ev.cells = cells(&ev.row_text);
                    ev.header_cells = cells(str_at(chunk, "header_text").unwrap_or(""));
                    break;
                }
            }
        }
        Some("list") => {
            let ls = text[..s0.min(text.len())]
                .iter()
                .rposition(|c| *c == '\n')
                .map_or(0, |p| p + 1);
            let le = text[s1.min(text.len())..]
                .iter()
                .position(|c| *c == '\n')
                .map(|p| p + s1);
            ev.item_text = sub(text, ls, le.unwrap_or(text.len()));
        }
        _ => {}
    }
    ev
}

fn owner_header_index(header_cells: &[String]) -> Option<usize> {
    let words: Vec<String> = C::DERIVE_OWNER_HEADER_WORDS
        .iter()
        .map(|w| normalize(w))
        .collect();
    for (i, h) in header_cells.iter().enumerate() {
        let nh = format!(" {} ", normalize(h));
        if words
            .iter()
            .any(|w| !w.is_empty() && nh.contains(&format!(" {w} ")))
        {
            return Some(i);
        }
    }
    None
}

fn owner_in_owner_column(ev: &Evidence, owner: &str) -> bool {
    let Some(idx) = owner_header_index(&ev.header_cells) else {
        return false;
    };
    if ev.cells.len() == ev.header_cells.len() {
        return has(&ev.cells[idx], owner);
    }
    has(&ev.row_text, owner)
}

/// Python 3.9 `re.escape`.
fn re_escape(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        if "()[]{}?*+-|^$\\.&~# \t\n\r\u{b}\u{c}".contains(c) {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

fn list_owner_field(item: &str, owner: &str) -> bool {
    let o = re_escape(&norm_ws(owner));
    let pats = [
        format!(r"[(\[]\s*{o}\s*[)\]]"),
        format!(r"@{o}\b"),
        format!(r"^\W*(?:[-*\u{{2022}}]\s*)?{o}\s*[:\u{{2013}}\u{{2014}}-]\s"),
    ];
    let c = chars(item);
    pats.iter().any(|p| rx_new(p, true).search(&c).is_some())
}

fn progress_marker(quote: &str) -> bool {
    let r = rxs();
    let c = chars(quote);
    for m in r.progress.find_all(&c) {
        let s = m.start();
        let pre = sub(&c, s.saturating_sub(24), s);
        if r.neg_progress.search(&chars(&pre)).is_none() {
            return true;
        }
    }
    false
}

// ---------------------------------------------------------------------------------------------------------------------
// phrases and keys
// ---------------------------------------------------------------------------------------------------------------------

fn clean(s: &str) -> String {
    let s = norm_ws(s);
    let lead = |c: char| matches!(c, '"' | '\'' | '\u{201c}' | '\u{2018}' | '(' | '[');
    let trail = |c: char| {
        matches!(
            c,
            '"' | '\'' | '\u{201d}' | '\u{2019}' | ')' | ']' | '.' | ',' | ';' | ':'
        )
    };
    let t = s.trim_start_matches(lead);
    let t = t.trim_end_matches(trail);
    t.trim_matches(tks_textnorm::is_py_space).to_string()
}

#[allow(clippy::struct_field_names)] // `phrase` is the reference's name
struct Phrase {
    phrase: Option<String>,
    why: Option<&'static str>,
    /// the phrase is the record's own text (a table / list row without a subject)
    from_text: bool,
}

fn phrase(rec: &Value, ev: &Evidence, owner: Option<&str>) -> Phrase {
    let mut s = clean(str_at(rec, "subject").unwrap_or(""));
    let mut from_text = false;
    if s.is_empty() && matches!(ev.kind.as_deref(), Some("table" | "list")) {
        let t = clean(str_at(rec, "text").unwrap_or(""));
        let owner_in = owner.is_some_and(|o| !o.is_empty() && has(&t, o));
        if !t.is_empty()
            && i64::try_from(t.split_whitespace().count()).unwrap_or(i64::MAX)
                <= C::DERIVE_ROW_PHRASE_MAX_TOKENS
            && !owner_in
        {
            s = t;
            from_text = true;
        }
    }
    if s.is_empty() {
        return Phrase {
            phrase: None,
            why: Some("no_subject"),
            from_text: false,
        };
    }
    if i64::try_from(clen(&s)).unwrap_or(i64::MAX) > C::DERIVE_MAX_PHRASE_CHARS
        || i64::try_from(s.split_whitespace().count()).unwrap_or(i64::MAX) > C::DERIVE_MAX_PHRASE_TOKENS
    {
        return Phrase {
            phrase: None,
            why: Some("subject_too_long"),
            from_text: false,
        };
    }
    if is_generic(&s) {
        return Phrase {
            phrase: None,
            why: Some("generic_subject"),
            from_text: false,
        };
    }
    if let Some(o) = owner.filter(|o| !o.is_empty())
        && normalize(o) == normalize(&s)
    {
        return Phrase {
            phrase: None,
            why: Some("subject_is_owner"),
            from_text: false,
        };
    }
    Phrase {
        phrase: Some(s),
        why: None,
        from_text,
    }
}

fn key(store: Option<&dyn Store>, surface: Option<&str>) -> String {
    let s = norm_ws(surface.unwrap_or(""));
    if let Some(st) = store
        && !s.is_empty()
        && let Ok(Some(eid)) = st.resolve_entity(&s)
    {
        return format!("e:{eid}");
    }
    format!("s:{}", normalize(&s))
}

fn guesses(entities: Option<&Value>) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    for e in entities.and_then(Value::as_array).map_or(&[][..], Vec::as_slice) {
        let Some(surface) = e
            .as_object()
            .and_then(|m| m.get("surface"))
            .and_then(Value::as_str)
        else {
            continue; // an entity entry that cannot be read names nothing
        };
        let k = normalize(surface);
        let g = normalize_type_guess(str_at(e, "type_guess").unwrap_or(""));
        if !k.is_empty() && g != "unknown" {
            out.entry(k).or_insert_with(|| g.to_string());
        }
    }
    out
}

// ---------------------------------------------------------------------------------------------------------------------
// guards (rule version 2)
// ---------------------------------------------------------------------------------------------------------------------

const STOP: &[&str] = &[
    "a", "an", "the", "of", "to", "for", "in", "on", "at", "by", "with", "from", "and", "or", "is", "are",
    "was", "were", "be", "been", "being", "it", "its", "this", "that", "these", "those", "as", "but", "not",
    "no", "so", "if", "then", "than", "into", "about", "over", "under", "per", "via", "will", "would",
    "should", "could", "can", "may", "might", "must", "has", "have", "had", "do", "does", "did", "we", "you",
    "they", "he", "she", "i", "our", "their", "his", "her", "them", "us", "my", "your",
];
const FILLERS: &[&str] = &[
    "input",
    "decision",
    "decisions",
    "response",
    "answer",
    "info",
    "information",
    "update",
    "updates",
    "feedback",
    "approval",
    "review",
    "it",
    "this",
    "that",
    "them",
    "one",
    "thing",
    "things",
    "something",
];

/// `_tokens(s)`: `[a-z0-9]+` runs of the lower-cased text, no stop words, a trailing plural `s` dropped.
fn tokens(s: &str) -> Vec<String> {
    let low = s.to_lowercase();
    let mut out = Vec::new();
    let mut cur = String::new();
    let flush = |cur: &mut String, out: &mut Vec<String>| {
        if cur.is_empty() {
            return;
        }
        let t = std::mem::take(cur);
        if t.len() < 2 || STOP.contains(&t.as_str()) {
            return;
        }
        if t.len() > 3 && t.ends_with('s') && !t.ends_with("ss") {
            out.push(t[..t.len() - 1].to_string());
        } else {
            out.push(t);
        }
    };
    for c in low.chars() {
        if c.is_ascii_lowercase() || c.is_ascii_digit() {
            cur.push(c);
        } else {
            flush(&mut cur, &mut out);
        }
    }
    flush(&mut cur, &mut out);
    out
}

fn plain(s: &str) -> String {
    norm_ws(&re_sub(&rxs().tags, " ", s))
}

/// Why the document is stale (old age tag, or a stale marker in its title / head / banner blocks); `None` when it is not.
#[must_use]
pub fn stale_reason(text: &str, meta: &Value) -> Option<String> {
    let age = str_at(meta, "age")
        .unwrap_or("")
        .trim_matches(tks_textnorm::is_py_space)
        .to_lowercase();
    if C::DERIVE_STALE_AGE_TAGS.contains(&age.as_str()) {
        return Some(format!("age_tag:{age}"));
    }
    let rx = rx_stale_markers();
    let self_ref = rx_stale_self();
    let norm = text.replace("\r\n", "\n");
    let lines: Vec<&str> = norm.split('\n').collect();
    let key_line = rx_new(r"^[A-Za-z][A-Za-z0-9 _-]{0,40}:\s", false);
    let first_text = lines.iter().position(|ln| {
        !ln.trim_matches(tks_textnorm::is_py_space).is_empty() && key_line.match_start(&chars(ln)).is_none()
    });
    let title_kw = rx_new(r"^(?:subject:|title:)", true);
    let head_n = usize::try_from(C::DERIVE_STALE_HEAD_LINES).unwrap_or(0);
    for (i, ln) in lines.iter().take(head_n).enumerate() {
        let t = ln.trim_matches(tks_textnorm::is_py_space);
        if t.is_empty() {
            continue;
        }
        let tc = chars(t);
        let Some(m) = rx.search(&tc) else {
            continue;
        };
        let title = t.starts_with('#')
            || title_kw.match_start(&tc).is_some()
            || (Some(i) == first_text && clen(t) <= 80);
        if title
            || (i64::try_from(clen(t)).unwrap_or(i64::MAX) <= C::DERIVE_STALE_LINE_MAX
                && self_ref.search(&tc).is_some())
        {
            return Some(format!(
                "marker:{}",
                norm_ws(&sub(&tc, m.start(), m.end())).to_lowercase()
            ));
        }
    }
    let mut in_block = false;
    let admon = rx_new(r"\[!(?:warning|caution|important|note)\]", true);
    let banner_n = usize::try_from(C::DERIVE_STALE_BANNER_LINES).unwrap_or(0);
    for ln in lines.iter().take(banner_n) {
        let t = ln.trim_matches(tks_textnorm::is_py_space);
        if t.starts_with(":::") || t.starts_with("!!!") {
            in_block = if t == ":::" || t == "!!!" { !in_block } else { true };
        }
        let tc = chars(t);
        let banner = t.starts_with('>') || in_block || admon.match_start(&tc).is_some();
        if banner && let Some(m) = rx.search(&tc) {
            return Some(format!(
                "banner:{}",
                norm_ws(&sub(&tc, m.start(), m.end())).to_lowercase()
            ));
        }
    }
    None
}

/// The first forward-looking marker in the quote / row / list item, or `None`.
#[must_use]
pub fn forward_looking(parts: &[&str]) -> Option<String> {
    for p in parts {
        let t = chars(&plain(p));
        if let Some(m) = rx_forward().search(&t) {
            return Some(norm_ws(&sub(&t, m.start(), m.end())).to_lowercase());
        }
        if let Some(m) = rx_forward_date().search(&t)
            && rx_date_token().search(&t).is_some()
        {
            return Some(norm_ws(&sub(&t, m.start(), m.end())).to_lowercase());
        }
    }
    None
}

fn before_anchor(iso: Option<&str>, info: &Value, meta: &Value) -> bool {
    let Some(iso) = iso.filter(|s| !s.is_empty()) else {
        return false;
    };
    if str_at(info, "direction") == Some("past")
        && matches!(str_at(info, "direction_source"), Some("extractor" | "cue"))
    {
        return true;
    }
    let anchor = doc_anchor(meta);
    let d = parse_date_value(&json!(iso));
    match (anchor, d) {
        (Some((a, _)), Some(d)) => (a - d).num_days() > C::DERIVE_PAST_TOLERANCE_DAYS,
        _ => false,
    }
}

/// True when a cue word sits in the `n` words before `pos`, inside the same clause.
fn cue_before(text: &[char], pos: usize, cues: &Regex, n: i64) -> bool {
    let window = sub(text, pos.saturating_sub(80), pos);
    let clause = window.rsplit([',', ';', ':', '.']).next().unwrap_or("");
    let words = apos_words(clause);
    let last = tail(&words, n);
    cues.search(&chars(&last.join(" "))).is_some()
}

/// `re.findall(r"[A-Za-z']+", s)`
fn apos_words(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    for c in s.chars() {
        if c.is_ascii_alphabetic() || c == '\'' {
            cur.push(c);
        } else if !cur.is_empty() {
            out.push(std::mem::take(&mut cur));
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

/// The `n` most frequent content tokens of the document (default `DERIVE_CLOSURE_COMMON_TOP`).
#[must_use]
pub fn common_tokens(text: &str, n: usize) -> BTreeSet<String> {
    let n = if n == 0 {
        usize::try_from(C::DERIVE_CLOSURE_COMMON_TOP).unwrap_or(0)
    } else {
        n
    };
    let mut cnt: BTreeMap<String, i64> = BTreeMap::new();
    for t in tokens(text) {
        *cnt.entry(t).or_insert(0) += 1;
    }
    let mut v: Vec<(String, i64)> = cnt.into_iter().collect();
    v.sort_by_dyn(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    v.into_iter().take(n).map(|(t, _)| t).collect()
}

fn closure_region_end(
    rec: &Value,
    by_id: &BTreeMap<&str, &Value>,
    chunks: &[Value],
    text_len: usize,
) -> usize {
    if chunks.iter().any(|c| truthy(c.get("messages"))) {
        return text_len;
    }
    let mut ends: Vec<usize> = Vec::new();
    for s in rec
        .get("sources")
        .and_then(Value::as_array)
        .map_or(&[][..], Vec::as_slice)
    {
        let st = tks_core::pyval::py_str(s);
        let cid = st.split_once(':').map_or(st.as_str(), |(_, r)| r);
        if let Some(c) = by_id.get(cid) {
            ends.push(usize::try_from(c.get("end").and_then(Value::as_u64).unwrap_or(0)).unwrap_or(0));
        }
    }
    ends.into_iter().max().unwrap_or(text_len)
}

/// First later sentence (after the quote, before `region_end`) with a completion marker that closes the item.
pub fn closure_after(
    text: &str,
    quote: &str,
    subject: &str,
    item_text: &str,
    region_end: Option<usize>,
    common: &BTreeSet<String>,
) -> Option<String> {
    let span = locate(text, quote, 0);
    let subj: BTreeSet<String> = tokens(subject).into_iter().collect();
    let (span0, span1) = span?;
    let _ = span0;
    if i64::try_from(subj.len()).unwrap_or(0) < C::DERIVE_CLOSURE_MIN_SUBJECT_TOKENS {
        return None;
    }
    let mut items: Vec<BTreeSet<String>> = vec![subj];
    let it: BTreeSet<String> = tokens(item_text).into_iter().collect();
    if !tokens(item_text).is_empty() {
        items.push(it);
    }
    let rx = rx_closure_markers();
    let cues = rx_closure_cues();
    let tc = chars(text);
    let end = region_end.unwrap_or(tc.len());
    let seg = sub(&tc, span1, end.max(span1));
    let sc = chars(&seg);
    // re.split(r"(?<=[.!?])\s+|\n+", seg): pieces between the matches
    let mut last = 0;
    let mut pieces: Vec<String> = Vec::new();
    for m in rxs().sent_split.find_all(&sc) {
        pieces.push(sub(&sc, last, m.start()));
        last = m.end();
    }
    pieces.push(sub(&sc, last, sc.len()));
    for sent in pieces {
        let sent = plain(&sent);
        if sent.is_empty() {
            continue;
        }
        let sch = chars(&sent);
        if !rx
            .find_all(&sch)
            .iter()
            .any(|m| !cue_before(&sch, m.start(), cues, 8))
        {
            continue;
        }
        let closer: BTreeSet<String> = tokens(&re_sub(rx, " ", &sent)).into_iter().collect();
        for toks in &items {
            let shared: BTreeSet<&String> = toks.intersection(&closer).collect();
            let frac = if toks.is_empty() {
                0.0
            } else {
                #[allow(clippy::cast_precision_loss)] // token counts
                {
                    shared.len() as f64 / toks.len() as f64
                }
            };
            let shared_uncommon = shared.iter().filter(|t| !common.contains(**t)).count();
            if frac >= C::DERIVE_CLOSURE_MIN_OVERLAP
                && i64::try_from(shared_uncommon).unwrap_or(0) >= C::DERIVE_CLOSURE_MIN_SHARED
            {
                return Some(sent.chars().take(160).collect());
            }
        }
    }
    None
}

/// Label of the completed-state wording in `quote`, or `None`.
#[must_use]
pub fn completed_state(quote: &str, anchor: Option<NaiveDate>) -> Option<String> {
    let q = plain(quote);
    let qc = chars(&q);
    let cues = rx_not_completed();
    for m in rx_deprecation().find_all(&qc) {
        if !cue_before(&qc, m.start(), cues, 3) {
            return Some(format!("word:{}", sub(&qc, m.start(), m.end()).to_lowercase()));
        }
    }
    let hyp = rx_hypothetical();
    for m in rx_certain_end().find_all(&qc) {
        if !cue_before(&qc, m.start(), hyp, 6) {
            return Some(format!(
                "phrase:{}",
                norm_ws(&sub(&qc, m.start(), m.end())).to_lowercase()
            ));
        }
    }
    if let Some(anchor) = anchor {
        let lead = rx_new(r"^\s*(?:on|by|at|as of)\s+", false);
        for m in rx_dated_end().find_all(&qc) {
            if cue_before(&qc, m.start(), hyp, 6) {
                continue;
            }
            let rest = sub(&qc, m.end(), qc.len());
            let rc = chars(&rest);
            let rest = match lead.search(&rc) {
                Some(l) if l.start() == 0 => sub(&rc, l.end(), rc.len()),
                _ => rest,
            };
            let tail40: String = rest.chars().take(40).collect();
            let meta = json!({"date": anchor.to_string()});
            if let Ok(Some(r)) = resolve(&tail40, &meta, "", &q, None)
                && let Some(d) = parse_date_value(&json!(r.iso))
                && (d - anchor).num_days() <= C::DERIVE_PAST_TOLERANCE_DAYS
            {
                return Some(format!(
                    "dated:{}",
                    norm_ws(&sub(&qc, m.start(), m.end())).to_lowercase()
                ));
            }
        }
    }
    None
}

#[must_use]
pub fn deprecation_supported(quote: &str, anchor: Option<NaiveDate>) -> bool {
    completed_state(quote, anchor).is_some()
}

/// Rule C for an EXTRACTED status fact: `None` when supported, else the skip reason. Only `deprecated` is checked.
#[must_use]
pub fn fact_status_supported(fact: &Value, meta: Option<&Value>) -> Option<&'static str> {
    let is_dep = fact.is_object()
        && str_at(fact, "predicate") == Some("status")
        && fact
            .get("object")
            .map_or_else(String::new, |o| {
                if o.is_null() {
                    "None".to_string()
                } else {
                    tks_core::pyval::py_str(o)
                }
            })
            .trim_matches(tks_textnorm::is_py_space)
            .to_lowercase()
            == "deprecated";
    if !is_dep {
        return None;
    }
    let null = Value::Null;
    let a = doc_anchor(meta.unwrap_or(&null)).map(|(d, _)| d);
    let quote = fact.get("quote").map_or_else(String::new, |q| {
        if q.is_null() {
            String::new()
        } else {
            tks_core::pyval::py_str(q)
        }
    });
    if deprecation_supported(&quote, a) {
        None
    } else {
        Some("deprecated_not_completed")
    }
}

fn content_after(s: &[char], end: usize, subject_tokens: &BTreeSet<String>) -> Vec<String> {
    tokens(&sub(s, end, s.len()))
        .into_iter()
        .take(8)
        .filter(|t| !FILLERS.contains(&t.as_str()) && !subject_tokens.contains(t))
        .collect()
}

/// A wait / blocked wording that names WHAT it waits for.
pub fn blocker_stated(quote: &str, subject: &str) -> bool {
    let q = plain(quote);
    let qc = chars(&q);
    let st: BTreeSet<String> = tokens(subject).into_iter().collect();
    for m in rx_blocker_stated().find_all(&qc) {
        if i64::try_from(content_after(&qc, m.end(), &st).len()).unwrap_or(0) >= C::DERIVE_BLOCKER_TOKEN_MIN {
            return true;
        }
        if sub(&qc, m.start(), m.end()).to_lowercase() == "pending" {
            let toks = tokens(&sub(&qc, 0, m.start()));
            let before = tail(&toks, 4)
                .iter()
                .any(|t| !FILLERS.contains(&t.as_str()) && !st.contains(t));
            if before {
                return true;
            }
        }
    }
    false
}

/// Reason a derived status value is not supported by its wording, or `None` (rules C and D).
pub fn status_guard(
    value: &str,
    quote: &str,
    subject: &str,
    evidence_text: &str,
    meta: &Value,
) -> Option<&'static str> {
    let q = plain(quote);
    let anchor = doc_anchor(meta).map(|(d, _)| d);
    if value == "deprecated" && !deprecation_supported(&q, anchor) {
        return Some("deprecated_not_completed");
    }
    if rx_wait().search(&chars(&q)).is_some() {
        if value != "blocked" {
            return Some("wait_wording_not_blocked");
        }
        if !blocker_stated(&q, subject) {
            return Some("blocker_not_stated");
        }
    }
    if value == "blocked" {
        let st: BTreeSet<String> = tokens(subject).into_iter().collect();
        let hay: BTreeSet<String> = tokens(&format!("{q} {}", plain(evidence_text)))
            .into_iter()
            .collect();
        #[allow(clippy::cast_precision_loss)] // token counts
        if !st.is_empty()
            && (st.intersection(&hay).count() as f64 / st.len() as f64) < C::DERIVE_SUBJECT_IN_QUOTE_MIN
        {
            return Some("blocked_subject_not_in_quote");
        }
    }
    None
}

// ---------------------------------------------------------------------------------------------------------------------
// the rules
// ---------------------------------------------------------------------------------------------------------------------

struct OwnsRule {
    rule: Option<&'static str>,
    explicit: bool,
    why: Option<&'static str>,
}

fn owns_rule(ev: &Evidence, owner: &str, quote: &str) -> OwnsRule {
    let marker = rxs().marker.search(&chars(quote)).is_some();
    let in_quote = has(quote, owner);
    let ok = |rule, explicit| OwnsRule {
        rule: Some(rule),
        explicit,
        why: None,
    };
    if ev.kind.as_deref() == Some("table") && !ev.row_text.is_empty() && has(&ev.row_text, owner) {
        if owner_in_owner_column(ev, owner) {
            return ok("owns:table_owner_column", true);
        }
        if marker {
            return ok("owns:marker", in_quote);
        }
        return ok("owns:table_row_owner", false);
    }
    if ev.kind.as_deref() == Some("list")
        && !ev.item_text.is_empty()
        && list_owner_field(&ev.item_text, owner)
    {
        return ok("owns:list_owner_field", true);
    }
    if marker {
        return ok("owns:marker", in_quote);
    }
    if C::DERIVE_UNMARKED_PROSE == "hedged" {
        return ok("owns:unmarked_prose", false);
    }
    OwnsRule {
        rule: None,
        explicit: false,
        why: Some("no_ownership_evidence"),
    }
}

fn base(meta: &Value, rid: &str, quote: &str, rule: &str, mode: &str) -> Map<String, Value> {
    let mut f = Map::new();
    f.insert(
        "valid_from".into(),
        meta.get("date").cloned().unwrap_or(Value::Null),
    );
    f.insert("valid_from_raw".into(), Value::Null);
    f.insert("object_raw".into(), Value::Null);
    f.insert("date_direction".into(), Value::Null);
    f.insert("time_resolution".into(), json!("DEFAULTED_TO_OBSERVED"));
    f.insert("assertion_mode".into(), json!(mode));
    f.insert("supersedes".into(), Value::Null);
    f.insert("qualifiers".into(), json!({}));
    f.insert("quote".into(), json!(quote));
    f.insert("derived".into(), json!(true));
    f.insert("derived_from".into(), json!(rid));
    f.insert("rule".into(), json!(rule));
    f.insert("derive_rule".into(), json!(rule));
    f.insert("derive_rule_version".into(), json!(rule_version()));
    f.insert("sources".into(), json!([format!("derive:{rid}")]));
    f
}

fn owns_object_guess(g: Option<&str>) -> &'static str {
    let p = PREDICATES.iter().find(|p| p.id == "owns");
    match (g, p) {
        (Some(g), Some(p)) if p.object_types.contains(&g) => p
            .object_types
            .iter()
            .find(|t| **t == g)
            .copied()
            .unwrap_or("Project"),
        _ => "Project",
    }
}

/// The result of [`derive`].
#[derive(Debug, Clone)]
pub struct Derived {
    pub facts: Vec<Value>,
    pub fired: Map<String, Value>,
    pub queued: Map<String, Value>,
    pub skipped: Map<String, Value>,
    pub items: Vec<(String, Value, Value)>,
    pub rule_version: i64,
    pub stale: Option<String>,
}

impl Derived {
    /// The dict of the reference (`facts`, `fired`, `queued`, `skipped`, `items`, `rule_version`, `stale`).
    #[must_use]
    pub fn to_value(&self) -> Value {
        json!({"facts": self.facts, "fired": self.fired, "queued": self.queued, "skipped": self.skipped,
               "items": self.items.iter().map(|(r, rec, f)| json!({"rule": r, "record": rec, "fact": f})).collect::<Vec<_>>(),
               "rule_version": self.rule_version, "stale": self.stale})
    }
}

struct Cand {
    rec: Value,
    fact: Map<String, Value>,
}

/// `d[k] = d.get(k, 0) + 1` on a dict that keeps the order of the first occurrence.
fn bump(m: &mut Map<String, Value>, k: &str) {
    let n = m.get(k).and_then(Value::as_u64).unwrap_or(0) + 1;
    m.insert(k.to_string(), json!(n));
}

fn okey(store: Option<&dyn Store>, pred: &str, object: Option<&Value>) -> String {
    let o = object.filter(|v| !v.is_null());
    if pred == "owns" {
        key(store, o.and_then(Value::as_str))
    } else {
        match o {
            None => match_key("None"),
            Some(v) => match_key(&tks_core::pyval::py_str(v)),
        }
    }
}

/// `derive(text, meta, chunks, records, facts, entities, store)`. `facts` are the already reconciled (extracted) facts of the
/// document: used only to drop duplicates and to keep derived `status` / `target_date` facts away from slots an extracted fact holds.
#[must_use]
#[allow(clippy::too_many_lines)] // one function in the reference; kept whole
pub fn derive(
    text: &str,
    meta: &Value,
    chunks: &[Value],
    records: &Value,
    facts: &Value,
    entities: Option<&Value>,
    store: Option<&dyn Store>,
) -> Derived {
    let by_id: BTreeMap<&str, &Value> = chunks
        .iter()
        .filter_map(|c| str_at(c, "id").map(|i| (i, c)))
        .collect_btree();
    let g = guesses(entities);
    let mut skipped: Map<String, Value> = Map::new();
    let mut fired: Map<String, Value> = Map::new();
    let mut queued: Map<String, Value> = Map::new();
    let ver = rule_version();
    let stale = if ver >= 2 { stale_reason(text, meta) } else { None };
    let common = if ver >= 2 {
        common_tokens(text, 0)
    } else {
        BTreeSet::new()
    };
    let tchars = chars(text);

    let recs: Vec<Value> = match records {
        Value::Array(a) => a.clone(),
        Value::Null => Vec::new(),
        _ => {
            bump(&mut skipped, "malformed_records");
            Vec::new()
        }
    };
    let facts_in: Vec<Value> = match facts {
        Value::Array(a) => a.clone(),
        Value::Null => Vec::new(),
        _ => {
            bump(&mut skipped, "malformed_facts");
            Vec::new()
        }
    };

    let mut extracted: BTreeMap<(String, String), BTreeSet<String>> = BTreeMap::new();
    for f in &facts_in {
        if !f.is_object() || truthy(f.get("derived")) {
            continue;
        }
        if problem(f, "fact").is_some() {
            bump(&mut skipped, "malformed_fact");
            continue;
        }
        let pred = str_at(f, "predicate").unwrap_or("").to_string();
        extracted
            .entry((key(store, str_at(f, "subject")), pred.clone()))
            .or_default()
            .insert(okey(store, &pred, f.get("object")));
    }

    let reg = store.map(StoreRegistry::new);
    let mut cands: Vec<Cand> = Vec::new();
    for rec in &recs {
        if problem(rec, "record").is_some() {
            bump(&mut skipped, "malformed_record");
            continue;
        }
        let kind = str_at(rec, "kind");
        let quote = nws(rec, "quote");
        if truthy(rec.get("conflict")) {
            bump(&mut skipped, "record_conflict");
            continue;
        }
        if quote.is_empty() {
            bump(&mut skipped, "no_quote");
            continue;
        }
        let rid = record_id(meta, rec);
        let chunk = chunk_of(rec, &by_id);
        let ev = evidence(&tchars, chunk, &quote);
        let owner = clean(str_at(rec, "owner").unwrap_or(""));
        let mut owner_bad = !owner.is_empty() && truthy(rec.get("owner_unverified"));
        let owner_inferred = !owner.is_empty() && truthy(rec.get("owner_inferred_author"));
        if !owner.is_empty()
            && !owner_bad
            && let Some(c) = chunk
        {
            // owner validity rule (tks.owner_rule): no derived fact from an owner the chunk text does not support
            let mut body = sub(&tchars, usize_of(c.get("start")), usize_of(c.get("end")));
            if truthy(c.get("header_repeat")) && truthy(c.get("header_text")) {
                body = format!("{}\n{body}", str_at(c, "header_text").unwrap_or(""));
            }
            owner_bad = !tks_owner_rule::owner_supported(
                &owner,
                &body,
                &tks_owner_rule::metadata_header_text(text, "", 40),
                reg.as_ref().map(|r| r as &dyn tks_ontology::EntityRegistry),
            );
        }
        // ---- owns ---------------------------------------------------------------------------------
        if kind == Some("event") {
            bump(&mut skipped, "event_kind");
        } else if kind.is_some_and(|k| C::DERIVE_OWNS_KINDS.contains(&k)) {
            if owner.is_empty() {
                bump(&mut skipped, "no_owner");
            } else if ver >= 5 && kind.is_some_and(|k| C::DERIVE_V5_ITEM_OWNER_KINDS.contains(&k)) {
                bump(&mut skipped, "item_owner"); // XF-4: the owner of a milestone / decision row owns that item, not its project
            } else if ver >= 5 && str_at(rec, "status") == Some("hedged") {
                bump(&mut skipped, "hedged_owner"); // XF-4: a hedged mention is no owner
            } else if owner_bad {
                bump(&mut skipped, "owner_unverified");
            } else if owner_inferred {
                bump(&mut skipped, "owner_inferred");
            } else if C::DERIVE_GENERIC_OWNERS
                .iter()
                .any(|g| normalize(g) == normalize(&owner))
                || is_generic(&owner)
            {
                bump(&mut skipped, "generic_owner");
            } else if rxs().multi_owner.search(&chars(&owner)).is_some() {
                bump(&mut skipped, "multi_owner");
            } else {
                let mut ph = phrase(rec, &ev, Some(&owner));
                if ver >= 4
                    && ph.phrase.as_deref().is_some_and(|p| {
                        ph.from_text
                            || tks_ontology::rules::phrases::task_phrase(
                                p,
                                None,
                                tks_ontology::rules::phrases::default_lexicon(),
                            )
                            .is_some()
                    })
                {
                    // rule version 4 (GQ-1): an action is the commitment itself, not a thing owned
                    ph.phrase = None;
                    ph.why = Some("task_phrase");
                }
                let rule = if ph.phrase.is_some() {
                    owns_rule(&ev, &owner, &quote)
                } else {
                    OwnsRule {
                        rule: None,
                        explicit: false,
                        why: ph.why,
                    }
                };
                match rule.rule {
                    None => bump(
                        &mut skipped,
                        rule.why.or(ph.why).unwrap_or("no_ownership_evidence"),
                    ),
                    Some(r) => {
                        let mode = if rule.explicit && str_at(rec, "status") != Some("hedged") {
                            C::DERIVE_MODE_OWNS_EXPLICIT
                        } else {
                            C::DERIVE_MODE_OWNS_WEAK
                        };
                        let phrase_s = ph.phrase.unwrap_or_default();
                        let mut f = base(meta, &rid, &quote, r, mode);
                        f.insert("subject".into(), json!(owner));
                        f.insert(
                            "subject_type_guess".into(),
                            json!(g.get(&normalize(&owner)).map_or("unknown", String::as_str)),
                        );
                        f.insert("predicate".into(), json!("owns"));
                        f.insert("object".into(), json!(phrase_s));
                        f.insert(
                            "object_type_guess".into(),
                            json!(owns_object_guess(
                                g.get(&normalize(&phrase_s)).map(String::as_str)
                            )),
                        );
                        f.insert("object_kind".into(), json!("entity"));
                        if ver >= 4 && C::DERIVE_PROPOSE_ONLY {
                            // GQ-13: a derived `owns` is a proposal for review, never confirmed by itself
                            f.insert("stage_only".into(), json!(true));
                            let mut flags: std::collections::BTreeSet<String> = f
                                .get("derive_flags")
                                .and_then(Value::as_array)
                                .map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect())
                                .unwrap_or_default();
                            flags.insert(C::DERIVE_PROPOSED_FLAG.to_string());
                            f.insert("derive_flags".into(), json!(flags));
                            f.insert(
                                "stage_reason".into(),
                                json!("proposed: a derived owns fact waits for a person (policy: derived facts are proposals)"),
                            );
                        }
                        cands.push(Cand {
                            rec: rec.clone(),
                            fact: f,
                        });
                    }
                }
            }
        }
        // ---- status / target_date: need a subject phrase -----------------------------------------
        for (pred, v2_kinds, v3_kinds) in [
            ("status", C::DERIVE_STATUS_KINDS, C::DERIVE_V3_STATUS_KINDS),
            ("target_date", C::DERIVE_DATE_KINDS, C::DERIVE_V3_DATE_KINDS),
        ] {
            let kinds = if ver < 3 { v2_kinds } else { v3_kinds };
            if !kind.is_some_and(|k| kinds.contains(&k)) {
                if ver >= 3 && kind.is_some_and(|k| v2_kinds.contains(&k)) {
                    // counted, so a run shows what rule version 3 no longer derives
                    bump(&mut skipped, &format!("{pred}:v3_not_projected"));
                }
                continue;
            }
            let ph = phrase(rec, &ev, if owner.is_empty() { None } else { Some(&owner) });
            let Some(phrase_s) = ph.phrase else {
                bump(&mut skipped, &format!("{pred}:{}", ph.why.unwrap_or("")));
                continue;
            };
            let sg0 = g.get(&normalize(&phrase_s)).map(String::as_str);
            let subj_types = PREDICATES
                .iter()
                .find(|p| p.id == pred)
                .map_or(&[][..], |p| p.subject_types);
            let sg = match sg0 {
                Some(s) if subj_types.contains(&s) => s,
                _ => "Project",
            };
            if pred == "status" {
                let st = str_at(rec, "status").filter(|s| !s.is_empty()).unwrap_or("open");
                if st == "hedged" {
                    bump(&mut skipped, "status:hedged_status");
                    continue;
                }
                let (value, rule): (&str, String) =
                    if let Some((_, v)) = C::DERIVE_STATUS_MAP.iter().find(|(k, _)| *k == st) {
                        (v, format!("status:{st}"))
                    } else if st == "open" && progress_marker(&quote) {
                        (C::DERIVE_PROGRESS_STATUS, "status:in_progress".to_string())
                    } else {
                        bump(
                            &mut skipped,
                            if st == "open" {
                                "status:no_progress_marker"
                            } else {
                                "status:unmapped"
                            },
                        );
                        continue;
                    };
                let evtext = [ev.row_text.as_str(), ev.item_text.as_str()]
                    .iter()
                    .filter(|x| !x.is_empty())
                    .copied()
                    .collect::<Vec<_>>()
                    .join(" ");
                let mut why = if ver >= 2 {
                    status_guard(value, &quote, &phrase_s, &evtext, meta).map(str::to_string)
                } else {
                    None
                };
                if ver >= 2 && why.is_none() && (value == "planned" || value == C::DERIVE_PROGRESS_STATUS) {
                    if stale.is_some() {
                        why = Some("stale_context".to_string()); // rule A: no non-terminal status from a stale page
                    } else if value == "planned" {
                        let (iso, dinfo) = if truthy(rec.get("due")) || truthy(rec.get("due_raw")) {
                            resolve_field(
                                rec.get("due").unwrap_or(&Value::Null),
                                rec.get("due_raw").unwrap_or(&Value::Null),
                                meta,
                                text,
                                &quote,
                                str_at(rec, "date_direction"),
                                &Value::Null,
                            )
                            .unwrap_or((None, Value::Null))
                        } else {
                            (None, Value::Null)
                        };
                        if before_anchor(iso.as_deref(), &dinfo, meta) {
                            why = Some("date_before_anchor".to_string());
                        } else if forward_looking(&[&quote, &evtext]).is_none() {
                            why = Some("no_forward_wording".to_string());
                        }
                    }
                }
                if let Some(w) = why {
                    bump(&mut skipped, &format!("status:{w}"));
                    continue;
                }
                let mut f = base(meta, &rid, &quote, &rule, C::DERIVE_MODE_STATUS);
                f.insert("subject".into(), json!(phrase_s));
                f.insert("subject_type_guess".into(), json!(sg));
                f.insert("predicate".into(), json!("status"));
                f.insert("object".into(), json!(value));
                f.insert("object_type_guess".into(), Value::Null);
                f.insert("object_kind".into(), json!("value"));
                if ver >= 2 && rule == "status:in_progress" {
                    // rule B: a later sentence may close the item
                    let rend = closure_region_end(rec, &by_id, chunks, tchars.len());
                    if let Some(closer) = closure_after(
                        text,
                        &quote,
                        &phrase_s,
                        str_at(rec, "text").unwrap_or(""),
                        Some(rend),
                        &common,
                    ) {
                        f.insert("stage_only".into(), json!(true));
                        f.insert("derive_flags".into(), json!(["later_closure_possible"]));
                        f.insert(
                            "stage_reason".into(),
                            json!(format!("later_closure_possible: {closer}")),
                        );
                    }
                }
                cands.push(Cand {
                    rec: rec.clone(),
                    fact: f,
                });
            } else {
                if !(truthy(rec.get("due")) || truthy(rec.get("due_raw"))) {
                    bump(&mut skipped, "target_date:no_due");
                    continue;
                }
                let (iso, info) = resolve_field(
                    rec.get("due").unwrap_or(&Value::Null),
                    rec.get("due_raw").unwrap_or(&Value::Null),
                    meta,
                    text,
                    &quote,
                    str_at(rec, "date_direction"),
                    &Value::Null,
                )
                .unwrap_or((None, Value::Null));
                let Some(iso) = iso.filter(|s| !s.is_empty()) else {
                    bump(&mut skipped, "target_date:due_unresolved");
                    continue;
                };
                if truthy(info.get("period")) && C::DERIVE_SKIP_PERIOD_DUE {
                    bump(&mut skipped, "target_date:period_due");
                    continue;
                }
                let mut f = base(meta, &rid, &quote, "target_date:due", C::DERIVE_MODE_TARGET_DATE);
                f.insert("subject".into(), json!(phrase_s));
                f.insert("subject_type_guess".into(), json!(sg));
                f.insert("predicate".into(), json!("target_date"));
                let obj = if truthy(rec.get("due")) {
                    rec["due"].clone()
                } else {
                    json!(iso)
                };
                f.insert("object".into(), obj);
                f.insert(
                    "object_raw".into(),
                    rec.get("due_raw").cloned().unwrap_or(Value::Null),
                );
                f.insert(
                    "date_direction".into(),
                    rec.get("date_direction").cloned().unwrap_or(Value::Null),
                );
                f.insert("object_type_guess".into(), Value::Null);
                f.insert("object_kind".into(), json!("value"));
                cands.push(Cand {
                    rec: rec.clone(),
                    fact: f,
                });
            }
        }
    }
    if let Some(r) = &reg {
        let _ = r.check();
    }

    // ---- dedupe: against extracted facts, then among derived facts ----------------------------------
    let mut kept: Vec<Cand> = Vec::new();
    let mut seen: BTreeMap<(String, String, String), usize> = BTreeMap::new();
    let mut slot_objs: BTreeMap<(String, String), BTreeMap<String, Vec<usize>>> = BTreeMap::new();
    for c in cands {
        let pred = str_at(&Value::Object(c.fact.clone()), "predicate")
            .unwrap_or("")
            .to_string();
        let sk = key(store, c.fact.get("subject").and_then(Value::as_str));
        let ok = okey(store, &pred, c.fact.get("object"));
        if let Some(theirs) = extracted.get(&(sk.clone(), pred.clone())) {
            if theirs.contains(&ok) {
                bump(&mut skipped, "dup_extracted");
                continue;
            }
            if pred != "owns" {
                bump(&mut skipped, "shadowed_by_extracted");
                continue;
            }
        }
        if seen.contains_key(&(sk.clone(), pred.clone(), ok.clone())) {
            bump(&mut skipped, "dup_derived");
            continue;
        }
        seen.insert((sk.clone(), pred.clone(), ok.clone()), kept.len());
        if pred != "owns" && !truthy(c.fact.get("stage_only")) {
            slot_objs
                .entry((sk, pred))
                .or_default()
                .entry(ok)
                .or_default()
                .push(kept.len());
        }
        kept.push(c);
    }
    let mut drop: BTreeSet<usize> = BTreeSet::new();
    for objs in slot_objs.values() {
        if objs.len() > 1 {
            // derived facts disagree about one subject: assert none of them
            for idxs in objs.values() {
                drop.extend(idxs.iter().copied());
            }
        }
    }
    let mut out_f: Vec<Value> = Vec::new();
    let mut items: Vec<(String, Value, Value)> = Vec::new();
    for (i, c) in kept.into_iter().enumerate() {
        if drop.contains(&i) {
            bump(&mut skipped, "derived_conflict");
            continue;
        }
        let rule = c
            .fact
            .get("rule")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        bump(&mut fired, &rule);
        if truthy(c.fact.get("stage_only")) {
            bump(&mut queued, &rule);
        }
        let f = Value::Object(c.fact);
        out_f.push(f.clone());
        items.push((rule, c.rec, f));
    }
    Derived {
        facts: out_f,
        fired,
        queued,
        skipped,
        items,
        rule_version: ver,
        stale,
    }
}

fn usize_of(v: Option<&Value>) -> usize {
    usize::try_from(v.and_then(Value::as_u64).unwrap_or(0)).unwrap_or(0)
}

/// `strip_derived(facts)`: the facts that were not derived.
#[must_use]
pub fn strip_derived(facts: &[Value]) -> Vec<Value> {
    facts
        .iter()
        .filter(|f| !(f.is_object() && truthy(f.get("derived"))))
        .cloned()
        .collect()
}
