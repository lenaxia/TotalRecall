//! Generic layout detectors (port of `tks/layouts.py`): advisory hints about how a document's items and their owners are laid out
//! (`trailing_metadata`, `owner_column_table`, `owner_first_list`, `heading_owner_sections`). The word lists and regex sources
//! are generated from the reference (`layout_data.rs`, `rust/tools/gen_layout_data.py`) and translated by [`crate::pyre`].

use crate::layout_data as data;
use crate::pyre::{CharMap, clen, html_blocks, is_blank, py_regex, round2, rstrip_cr, strip, word_count};
use serde::Serialize;
use std::collections::BTreeSet;
use std::fmt::Write as _;

pub const MIN_CONFIDENCE: f64 = 0.5;
pub const FIX_CONFIDENCE: f64 = 0.8;

/// Advisory text for a model about one layout of a chunk.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct LayoutHint {
    pub kind: String,
    pub confidence: f64,
    pub evidence: Vec<String>,
    pub instruction: String,
    pub span: Option<(usize, usize)>,
}

py_regex!(GLUED, data::GLUED);
py_regex!(GLUED_TBD, data::GLUED_TBD);
py_regex!(GLUED_CAPS, data::GLUED_CAPS);
py_regex!(TAIL_ONLY, data::TAIL_ONLY);
py_regex!(DUE_FULL, data::DUE_FULL);
py_regex!(HEADER, data::HEADER);
py_regex!(OWNER_HEADER_WORD, data::OWNER_HEADER_WORD);
py_regex!(DUE_HEADER_WORD, data::DUE_HEADER_WORD);
py_regex!(OWNER_FIRST, data::OWNER_FIRST);
py_regex!(LIST_ITEM, data::LIST_ITEM);
py_regex!(HEAD_NAME, data::HEAD_NAME);
py_regex!(TAGS, data::TAGS);
py_regex!(PIPE_SEP, data::PIPE_SEP);
py_regex!(ROW_OPEN, "(?i)", "<tr");
py_regex!(ROW_CLOSE, "(?i)", r"</tr\s*>");
py_regex!(CELL_OPEN, "(?i)", "<t[dh]");
py_regex!(CELL_CLOSE, "(?i)", r"</t[dh]\s*>");

/// `[(start, end, line_text)]`, `end` exclusive of the newline, text without a trailing `\r`.
struct Line {
    start: usize,
    end: usize,
    text: String,
}

fn lines(text: &str) -> Vec<Line> {
    let mut out = Vec::new();
    let mut pos = 0;
    for ln in text.split('\n') {
        let n = clen(ln);
        out.push(Line {
            start: pos,
            end: pos + n,
            text: rstrip_cr(ln).to_string(),
        });
        pos += n + 1;
    }
    out
}

/// Collapse runs of the characters outside `keep` into one space, then collapse and strip spaces.
fn squash(s: &str, keep: impl Fn(char) -> bool) -> String {
    let mut out = String::new();
    let mut in_sep = false;
    for c in s.chars() {
        if keep(c) {
            out.push(c);
            in_sep = false;
        } else if !in_sep {
            out.push(' ');
            in_sep = true;
        }
    }
    out.split(' ')
        .filter(|w| !w.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

fn norm_header(line: &str) -> String {
    squash(
        &line.to_lowercase(),
        |c| matches!(c, 'a'..='z' | '0'..='9' | '|' | '/' | '&' | ','),
    )
}

/// Is `line` a header such as `Action Items` or `Owner | Due Date`?
#[must_use]
pub fn is_header_line(line: &str) -> bool {
    let n = norm_header(line);
    !n.is_empty() && clen(&n) <= 60 && HEADER.is_match(&n)
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[allow(clippy::struct_field_names)] // `tail` is the reference's key
struct Tail {
    owner: Option<String>,
    due: Option<String>,
    tail: String,
}

struct Glued {
    body: String,
    tail: Tail,
}

fn fix_due_owner(owner: Option<String>, due: Option<String>) -> (Option<String>, Option<String>) {
    match owner {
        Some(o) if due.is_none() && DUE_FULL.is_match(&o) && o.to_uppercase() != "TBD" => (None, Some(o)),
        other => (other, due),
    }
}

fn split_tail(line: &str) -> Option<Glued> {
    let m = GLUED
        .captures(line)
        .or_else(|| GLUED_TBD.captures(line))
        .or_else(|| GLUED_CAPS.captures(line))?;
    let g = |name: &str| m.name(name).map(|x| x.as_str().to_string());
    let (owner, due) = fix_due_owner(
        g("owner").filter(|s| !s.is_empty()),
        g("due").filter(|s| !s.is_empty()),
    );
    Some(Glued {
        body: strip_end(m.name("body").map_or("", |x| x.as_str())).to_string(),
        tail: Tail {
            owner,
            due,
            tail: g("tail").unwrap_or_default(),
        },
    })
}

/// `owner_fix._strip_tail`: the line without the metadata tail glued to its end (the line itself when there is none).
#[must_use]
pub fn strip_tail(line: &str) -> String {
    split_tail(line).map_or_else(|| line.to_string(), |g| g.body)
}

fn strip_end(s: &str) -> &str {
    s.trim_end_matches(crate::pyre::is_space)
}

fn tail_only(line: &str) -> Option<Tail> {
    let m = TAIL_ONLY.captures(line)?;
    if word_count(line) > 6 {
        return None;
    }
    let g = |name: &str| {
        m.name(name)
            .map(|x| x.as_str().to_string())
            .filter(|s| !s.is_empty())
    };
    if g("owner").is_some_and(|o| data::GENERIC_TITLES.contains(&o.to_lowercase().as_str())) {
        return None;
    }
    let (owner, due) = fix_due_owner(g("owner"), g("due"));
    Some(Tail {
        owner,
        due,
        tail: g("tail").unwrap_or_default(),
    })
}

fn is_stop_line(line: &str) -> bool {
    let s = strip(line);
    if s.is_empty() || s.starts_with('#') {
        return true;
    }
    let n = squash(&s.to_lowercase(), |c| c.is_ascii_lowercase());
    data::GENERIC_TITLES.contains(&n.as_str()) || is_header_line(s)
}

// ---------------------------------------------------------------------------------------------
// trailing_metadata
// ---------------------------------------------------------------------------------------------

/// One item line of a `trailing_metadata` list (`layouts.TItem`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TItem {
    pub start: usize,
    pub end: usize,
    /// The item line without its glued tail.
    pub text: String,
    /// The line as written.
    pub raw: String,
    own_tail: Option<Tail>,
    /// Attached by the rule (`None` when no tail reached this item).
    pub owner: Option<String>,
    pub due: Option<String>,
    /// A tail was attached to this item by the rule.
    pub has_tail: bool,
    pub tail_raw: Option<String>,
}

/// A parsed `trailing_metadata` list (`layouts.TSection`).
#[derive(Debug, Clone, PartialEq)]
pub struct TSection {
    pub header: Option<String>,
    pub start: usize,
    pub end: usize,
    pub items: Vec<TItem>,
    first_tail: Option<Tail>,
    orphan_tail: Option<Tail>,
    pub trailing_meta_line: bool,
    pub n_tails: usize,
    pub confidence: f64,
    pub ratio: f64,
}

fn attach(sec: &mut TSection) {
    let mut tails: Vec<Option<Tail>> = vec![sec.first_tail.clone()];
    tails.extend(
        sec.items
            .iter()
            .take(sec.items.len().saturating_sub(1))
            .map(|i| i.own_tail.clone()),
    );
    for (it, tl) in sec.items.iter_mut().zip(tails) {
        if let Some(tl) = tl {
            it.owner = tl.owner;
            it.due = tl.due;
            it.tail_raw = Some(tl.tail);
            it.has_tail = true;
        }
    }
    sec.orphan_tail = sec.items.last().and_then(|i| i.own_tail.clone());
    sec.n_tails = sec.items.iter().filter(|i| i.has_tail).count();
}

fn count(n: usize) -> f64 {
    f64::from(u32::try_from(n).unwrap_or(u32::MAX))
}

/// Every list that looks like `trailing_metadata`, parsed with the attachment rule (needs >= 3 items and >= 3 tails).
#[must_use]
pub fn parse_trailing_sections(text: &str) -> Vec<TSection> {
    let (work, ins) = unglue(text);
    let mut secs = parse_trailing_sections_lines(&work);
    if !ins.is_empty() {
        // an offset of `work` -> the offset of `text` (each insertion added one character)
        let back = |off: usize| -> usize {
            let mut k = 0;
            while k < ins.len() && ins[k] + k < off {
                k += 1;
            }
            off - k
        };
        for sec in &mut secs {
            sec.start = back(sec.start);
            sec.end = back(sec.end);
            for it in &mut sec.items {
                it.start = back(it.start);
                it.end = back(it.end);
            }
        }
    }
    secs
}

// ------------------------------------------------------------------------------------------------ CF-1: a list glued onto one line

/// A pattern with lookaround (`tks_dates::pyre`, Python semantics).
fn bt(pat: &str) -> tks_dates::pyre::Regex {
    tks_dates::pyre::Regex::new_py(pat, false).unwrap_or_else(|_| tks_dates::pyre::Regex::never())
}

struct Inline {
    header: tks_dates::pyre::Regex,
    label: tks_dates::pyre::Regex,
    boundary: tks_dates::pyre::Regex,
    stop: tks_dates::pyre::Regex,
}

fn inline() -> &'static Inline {
    static CELL: std::sync::OnceLock<Inline> = std::sync::OnceLock::new();
    CELL.get_or_init(|| Inline {
        header: bt(data::INLINE_HEADER),
        label: bt(data::INLINE_LABEL),
        boundary: bt(data::INLINE_BOUNDARY),
        stop: bt(data::INLINE_STOP),
    })
}

/// `_unglue_line`: cut points (offsets in `line`) that turn ONE glued list into the line layout `parse_trailing_sections` reads, or
/// `None` when the line holds no such list (fewer than `INLINE_MIN_LABELS` labels).
fn unglue_line(line: &[char]) -> Option<Vec<usize>> {
    let rx = inline();
    let h = rx.header.search(line)?;
    let stop = rx.stop.search_from(line, h.end());
    let end = stop.as_ref().map_or(line.len(), tks_dates::pyre::Caps::start);
    let mut cuts = vec![h.start(), h.end()];
    let mut labels = 0usize;
    let mut pos = h.end();
    let owner = |m: &tks_dates::pyre::Caps| rx.label.named(line, m, "owner");
    if let Some(m) = rx.label.match_at(line, pos)
        && let Some(o) = owner(&m)
        && m.end() < end
        && !data::GENERIC_TITLES.contains(&o.to_lowercase().as_str())
    {
        cuts.push(m.end()); // the first label stands on its own line
        labels += 1;
        pos = m.end();
    }
    while pos < end {
        let head = &line[..end]; // `finditer(line, pos + 1, end)`: nothing after `end` is seen
        let mut nxt = None;
        let mut from = pos + 1;
        while from <= head.len() {
            let Some(b) = rx.boundary.search_from(head, from) else {
                break;
            };
            from = if b.end() == b.start() {
                b.end() + 1
            } else {
                b.end()
            };
            let Some(lm) = rx.label.match_at(line, b.start()) else {
                continue;
            };
            let le = lm.end();
            let ok = le <= end
                && (le == end
                    || rx.label.named(line, &lm, "due").is_some()
                    || owner(&lm).as_deref() == Some("TBD")
                    || rx.boundary.match_at(line, le).is_some()
                    || line.get(le).is_some_and(|c| c.is_uppercase()));
            if ok {
                nxt = Some(lm);
                break;
            }
        }
        let Some(n) = nxt else { break };
        labels += 1;
        if n.end() < end {
            cuts.push(n.end()); // the label stays glued to the end of the item before it (the line layout)
        }
        pos = n.end();
    }
    if labels < data::INLINE_MIN_LABELS {
        return None;
    }
    let mut out: Vec<usize> = cuts
        .into_iter()
        .filter(|c| *c > 0 && *c < line.len())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    if let Some(s) = stop {
        out.push(s.start()); // twice: a blank line ends the list before the glued section title
        out.push(s.start());
    }
    Some(out)
}

/// `_unglue`: (text with newlines inserted at the cut points of every glued list, sorted insertion offsets in the ORIGINAL text).
fn unglue(text: &str) -> (String, Vec<usize>) {
    let t: Vec<char> = text.chars().collect();
    let mut out = String::new();
    let mut ins = Vec::new();
    let mut pos = 0usize;
    for ln in lines(text) {
        let line: Vec<char> = ln.text.chars().collect();
        if line.len() <= 80 {
            continue;
        }
        let Some(cuts) = unglue_line(&line) else { continue };
        for c in cuts {
            // a cut listed twice inserts a blank line
            out.extend(&t[pos..ln.start + c]);
            out.push('\n');
            ins.push(ln.start + c);
            pos = ln.start + c;
        }
    }
    if ins.is_empty() {
        return (text.to_string(), ins);
    }
    out.extend(&t[pos..]);
    (out, ins)
}

fn parse_trailing_sections_lines(text: &str) -> Vec<TSection> {
    let ls = lines(text);
    let n = ls.len();
    let mut out = Vec::new();
    let mut i = 0;
    while i < n {
        let line = &ls[i].text;
        let mut header: Option<String> = None;
        let mut first_tail: Option<Tail> = None;
        let mut start_i = i + 1;
        let sp = split_tail(line);
        if is_header_line(line) {
            header = Some(strip(line).to_string());
        } else if let Some(sp) = sp.as_ref().filter(|s| is_header_line(&s.body)) {
            header = Some(strip(&sp.body).to_string());
            first_tail = Some(sp.tail.clone());
        } else if sp.is_some() && !is_blank(line) && !is_stop_line(line) {
            start_i = i;
        } else {
            i += 1;
            continue;
        }
        let mut j = start_i;
        if header.is_some() {
            while j < n && is_blank(&ls[j].text) && j < start_i + 3 {
                j += 1;
            }
        }
        let mut items: Vec<TItem> = Vec::new();
        let mut trailing_meta: Option<Tail> = None;
        let mut irregular = 0usize;
        let mut k = j;
        while k < n {
            let t = &ls[k].text;
            if is_blank(t) {
                break;
            }
            let to = tail_only(t);
            if items.is_empty() && header.is_some() && first_tail.is_none() && to.is_some() {
                first_tail = to;
                k += 1;
                continue;
            }
            if is_stop_line(t) {
                break;
            }
            if let Some(to) = to {
                if k + 1 >= n || is_blank(&ls[k + 1].text) || is_stop_line(&ls[k + 1].text) {
                    trailing_meta = Some(to);
                } else {
                    irregular += 1;
                }
                k += 1;
                continue;
            }
            let st = split_tail(t);
            if word_count(t) < 3 && st.is_none() {
                irregular += 1;
                k += 1;
                continue;
            }
            let body = st
                .as_ref()
                .map_or_else(|| strip(t).to_string(), |s| s.body.clone());
            items.push(TItem {
                start: ls[k].start,
                end: ls[k].end,
                text: body,
                raw: t.clone(),
                own_tail: st.map(|s| s.tail),
                owner: None,
                due: None,
                has_tail: false,
                tail_raw: None,
            });
            k += 1;
        }
        if items.len() >= 3 {
            let mut sec = TSection {
                header: header.clone(),
                start: items[0].start,
                end: items[items.len() - 1].end,
                items,
                first_tail: first_tail.clone(),
                orphan_tail: None,
                trailing_meta_line: false,
                n_tails: 0,
                confidence: 0.0,
                ratio: 0.0,
            };
            attach(&mut sec);
            let len = sec.items.len();
            if let Some(tm) = trailing_meta.as_ref() {
                let last_has_tail = sec.items[len - 1].has_tail;
                if sec.orphan_tail.is_none() && !last_has_tail && sec.n_tails == len - 1 {
                    let it = &mut sec.items[len - 1];
                    it.owner.clone_from(&tm.owner);
                    it.due.clone_from(&tm.due);
                    it.tail_raw = Some(tm.tail.clone());
                    it.has_tail = true;
                    sec.trailing_meta_line = true;
                    sec.n_tails += 1;
                }
            }
            let glued = sec.items[..len - 1]
                .iter()
                .filter(|it| it.own_tail.is_some())
                .count();
            let ratio = count(glued + usize::from(first_tail.is_some())) / count(len);
            sec.ratio = ratio;
            if sec.n_tails >= 3 && ratio >= 0.6 {
                let header_bonus = if header.is_some() { 0.2 } else { 0.0 };
                let ratio_bonus = if ratio >= 0.9 { 0.15 } else { 0.05 };
                let mut conf = 0.5 + header_bonus + ratio_bonus;
                conf += if first_tail.is_some() { 0.1 } else { 0.0 };
                let owners: BTreeSet<String> = sec
                    .items
                    .iter()
                    .filter(|it| it.has_tail)
                    .map(|it| it.owner.clone().unwrap_or_default().to_lowercase())
                    .collect();
                conf += if owners.len() < sec.n_tails { 0.05 } else { 0.0 };
                conf -= 0.05 * count(irregular.min(4));
                sec.confidence = round2(0.99_f64.min(if header.is_some() { conf } else { conf.min(0.75) }));
                out.push(sec);
            }
        }
        i = (i + 1).max(k);
    }
    out
}

fn detect_trailing_metadata(text: &str) -> Vec<LayoutHint> {
    let mut hints = Vec::new();
    for sec in parse_trailing_sections(text) {
        if sec.confidence < MIN_CONFIDENCE {
            continue;
        }
        let ev: Vec<String> = sec
            .items
            .iter()
            .take(4)
            .filter(|it| it.own_tail.is_some())
            .map(|it| {
                let raw = strip(&it.raw);
                let n = clen(raw);
                let tail: String = raw.chars().skip(n.saturating_sub(80)).collect();
                format!("{}{tail}", if n > 80 { "\u{2026}" } else { "" })
            })
            .take(3)
            .collect();
        let hdr = sec.header.clone().unwrap_or_else(|| "(no header)".to_string());
        let mut evidence = Vec::new();
        if sec.header.is_some() {
            evidence.push(format!("header: {hdr}"));
        }
        evidence.extend(ev);
        hints.push(LayoutHint {
            kind: "trailing_metadata".into(),
            confidence: sec.confidence,
            evidence,
            instruction: data::TRAILING_INSTRUCTION.replace("{header}", &hdr),
            span: Some((sec.start, sec.end)),
        });
    }
    hints
}

// ---------------------------------------------------------------------------------------------
// owner_column_table
// ---------------------------------------------------------------------------------------------

fn cells_pipe(line: &str) -> Vec<String> {
    strip(line)
        .trim_matches('|')
        .split('|')
        .map(|c| strip(c).to_string())
        .collect()
}

fn squash_ws(s: &str) -> String {
    s.split(crate::pyre::is_space)
        .filter(|w| !w.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

struct Table {
    header: Vec<String>,
    rows: Vec<Vec<String>>,
    span: (usize, usize),
}

fn tables(text: &str) -> Vec<Table> {
    let mut out = Vec::new();
    let cm = CharMap::new(text);
    let mut rows_html: Vec<(usize, usize, Vec<String>)> = Vec::new();
    for b in html_blocks(text, &ROW_OPEN, &ROW_CLOSE, true) {
        let inner = &text[b.inner_start..b.inner_end];
        let cells: Vec<String> = html_blocks(inner, &CELL_OPEN, &CELL_CLOSE, true)
            .iter()
            .map(|c| squash_ws(&TAGS.replace_all(&inner[c.inner_start..c.inner_end], " ")))
            .collect();
        if !cells.is_empty() {
            rows_html.push((cm.char_at(b.start), cm.char_at(b.end), cells));
        }
    }
    if rows_html.len() >= 2 {
        let span = (rows_html[0].0, rows_html[rows_html.len() - 1].1);
        out.push(Table {
            header: rows_html[0].2.clone(),
            rows: rows_html[1..].iter().map(|r| r.2.clone()).collect(),
            span,
        });
    }
    let ls = lines(text);
    let mut k = 0;
    while k < ls.len() {
        if ls[k].text.matches('|').count() >= 2 {
            let mut j = k;
            let mut block = Vec::new();
            while j < ls.len() && ls[j].text.matches('|').count() >= 2 {
                block.push(&ls[j]);
                j += 1;
            }
            let data_rows: Vec<&Line> = block
                .into_iter()
                .filter(|b| !PIPE_SEP.is_match(&b.text))
                .collect();
            if data_rows.len() >= 2 {
                out.push(Table {
                    header: cells_pipe(&data_rows[0].text),
                    rows: data_rows[1..].iter().map(|b| cells_pipe(&b.text)).collect(),
                    span: (data_rows[0].start, data_rows[data_rows.len() - 1].end),
                });
            }
            k = j;
        } else {
            k += 1;
        }
    }
    out
}

fn detect_owner_column_table(text: &str) -> Vec<LayoutHint> {
    let mut hints = Vec::new();
    for t in tables(text) {
        let hn: Vec<String> = t.header.iter().map(|c| norm_header(c)).collect();
        let Some(oi) = hn
            .iter()
            .position(|h| OWNER_HEADER_WORD.is_match(h) && word_count(h) <= 4)
        else {
            continue;
        };
        let di = hn
            .iter()
            .enumerate()
            .position(|(i, h)| i != oi && DUE_HEADER_WORD.is_match(h) && word_count(h) <= 4);
        let filled = t
            .rows
            .iter()
            .filter(|r| {
                r.get(oi)
                    .is_some_and(|c| !strip(c).is_empty() && strip(c).to_uppercase() != "TBD")
            })
            .count();
        let mut conf: f64 = 0.9 + if t.rows.len() >= 3 { 0.05 } else { 0.0 };
        if filled == 0 {
            conf = 0.6;
        } else if count(filled) < count(t.rows.len()) / 2.0 {
            conf = 0.75;
        }
        let mut ev = vec![format!("header: {}", t.header.join(" | "))];
        if let Some(r) = t.rows.first() {
            ev.push(format!("row: {}", r.join(" | ")));
        }
        let mut ins = format!(
            "This table has an owner column ('{}', column {}). The person in that cell is the owner of the item in the SAME row; an empty cell or TBD means no owner. Do not take an owner from another row or from names mentioned inside the item text.",
            t.header[oi],
            oi + 1
        );
        if let Some(di) = di {
            let _ = write!(
                ins,
                " Column {} ('{}') holds the due date of the same row.",
                di + 1,
                t.header[di]
            );
        }
        hints.push(LayoutHint {
            kind: "owner_column_table".into(),
            confidence: round2(conf.min(0.99)),
            evidence: ev,
            instruction: ins,
            span: Some(t.span),
        });
    }
    hints
}

// ---------------------------------------------------------------------------------------------
// owner_first_list, heading_owner_sections
// ---------------------------------------------------------------------------------------------

fn person_like(name: &str) -> bool {
    let toks: Vec<&str> = name
        .trim_start_matches('@')
        .split(crate::pyre::is_space)
        .filter(|t| !t.is_empty())
        .collect();
    if toks.is_empty() || toks.len() > 3 {
        return false;
    }
    !toks.iter().map(|t| t.to_lowercase()).any(|t| {
        data::NOT_PEOPLE.contains(&t.as_str())
            || data::STOP.contains(&t.as_str())
            || data::TOPIC_WORDS.contains(&t.as_str())
    })
}

fn find_header(ls: &[Line], k: usize) -> Option<String> {
    let lo = k.saturating_sub(3);
    (lo..k)
        .rev()
        .find(|&b| is_header_line(&ls[b].text))
        .map(|b| strip(&ls[b].text).to_string())
}

fn detect_owner_first_list(text: &str) -> Vec<LayoutHint> {
    let ls = lines(text);
    let mut hints = Vec::new();
    let mut k = 0;
    while k < ls.len() {
        let mut run: Vec<(usize, usize, String, String)> = Vec::new();
        let mut j = k;
        while j < ls.len() {
            let ln = &ls[j].text;
            let ok = OWNER_FIRST.captures(ln).and_then(|m| {
                let name = m.name("name")?.as_str();
                let task = m.name("task")?;
                (person_like(name) && word_count(task.as_str()) >= 3 && !ln[..task.start()].contains("://"))
                    .then(|| name.to_string())
            });
            match ok {
                Some(name) => {
                    run.push((ls[j].start, ls[j].end, name, ln.clone()));
                    j += 1;
                }
                None => break,
            }
        }
        if run.len() >= 3 {
            let names: BTreeSet<String> = run
                .iter()
                .map(|r| r.2.trim_start_matches('@').to_lowercase())
                .collect();
            let distinct = names.len();
            let header = find_header(&ls, k);
            let spread = if distinct >= 2 { 0.1 } else { -0.15 };
            let header_bonus = if header.is_some() { 0.1 } else { 0.0 };
            let mut conf = 0.5 + 0.08 * count((run.len() - 3).min(4)) + spread + header_bonus;
            conf += if distinct < run.len() { 0.1 } else { 0.0 };
            if conf >= MIN_CONFIDENCE {
                let ev: Vec<String> = run
                    .iter()
                    .take(3)
                    .map(|r| strip(&r.3).chars().take(100).collect())
                    .collect();
                hints.push(LayoutHint {
                    kind: "owner_first_list".into(),
                    confidence: round2(conf.min(0.97)),
                    evidence: ev,
                    instruction: "Each of these lines starts with the owner's name followed by ':' or ' - ' and then the task. The name in front of the separator is the owner of the task that follows it on the same line. A line without such a prefix continues the previous item.".into(),
                    span: Some((run[0].0, run[run.len() - 1].1)),
                });
            }
        }
        k = (k + 1).max(j);
    }
    hints
}

fn detect_heading_owner_sections(text: &str) -> Vec<LayoutHint> {
    let ls = lines(text);
    // (start, end, name, n_items, line index)
    let mut secs: Vec<(usize, usize, String, usize, usize)> = Vec::new();
    let mut k = 0;
    while k < ls.len() {
        let ln = &ls[k].text;
        let name = HEAD_NAME
            .captures(ln)
            .and_then(|m| m.name("name").map(|x| x.as_str().to_string()))
            .filter(|n| !strip(ln).is_empty() && person_like(n));
        if let Some(name) = name {
            let mut j = k + 1;
            while j < ls.len() && is_blank(&ls[j].text) && j < k + 3 {
                j += 1;
            }
            let mut cnt = 0;
            while j < ls.len() && LIST_ITEM.is_match(&ls[j].text) {
                cnt += 1;
                j += 1;
            }
            if cnt >= 2 {
                secs.push((
                    ls[k].start,
                    ls[j - 1].end,
                    name.trim_start_matches('@').to_string(),
                    cnt,
                    k,
                ));
                k = j;
                continue;
            }
        }
        k += 1;
    }
    let distinct: BTreeSet<String> = secs.iter().map(|s| s.2.to_lowercase()).collect();
    if secs.len() < 2 || distinct.len() < 2 {
        return Vec::new();
    }
    let header = find_header(&ls, secs[0].4);
    let header_bonus = if header.is_some() { 0.15 } else { 0.0 };
    let conf = 0.5 + 0.08 * count((secs.len() - 2).min(4)) + header_bonus;
    let ev: Vec<String> = secs
        .iter()
        .take(3)
        .map(|s| format!("{}: {} item(s)", s.2, s.3))
        .collect();
    let names: Vec<&str> = secs.iter().take(4).map(|s| s.2.as_str()).collect();
    let ins = format!(
        "Each person-like heading ({}) owns the bullet items listed under it, up to the next heading. The heading is the owner of every item under it unless an item names a different owner itself. Items before the first heading have no owner from this layout.",
        names.join(", ")
    );
    vec![LayoutHint {
        kind: "heading_owner_sections".into(),
        confidence: round2(conf.min(0.95)),
        evidence: ev,
        instruction: ins,
        span: Some((secs[0].0, secs[secs.len() - 1].1)),
    }]
}

// ---------------------------------------------------------------------------------------------
// API
// ---------------------------------------------------------------------------------------------

/// All hints for `text` (registry order), those with a confidence of at least `min_confidence`. Deterministic.
#[must_use]
pub fn detect_with(text: &str, min_confidence: f64) -> Vec<LayoutHint> {
    if is_blank(text) {
        return Vec::new();
    }
    let mut out = Vec::new();
    for hints in [
        detect_trailing_metadata(text),
        detect_owner_column_table(text),
        detect_owner_first_list(text),
        detect_heading_owner_sections(text),
    ] {
        out.extend(hints.into_iter().filter(|h| h.confidence >= min_confidence));
    }
    out
}

/// [`detect_with`] at the default minimum confidence.
#[must_use]
pub fn detect(text: &str) -> Vec<LayoutHint> {
    detect_with(text, MIN_CONFIDENCE)
}

/// Forces every pattern of this module (test support).
#[cfg(test)]
pub(crate) fn force_patterns() -> usize {
    let all: [&regex::Regex; 15] = [
        &GLUED,
        &TAIL_ONLY,
        &DUE_FULL,
        &HEADER,
        &OWNER_HEADER_WORD,
        &DUE_HEADER_WORD,
        &OWNER_FIRST,
        &LIST_ITEM,
        &HEAD_NAME,
        &TAGS,
        &PIPE_SEP,
        &ROW_OPEN,
        &ROW_CLOSE,
        &CELL_OPEN,
        &CELL_CLOSE,
    ];
    all.len()
}

#[cfg(test)]
pub(crate) fn force_patterns_deref() -> bool {
    let all: [&regex::Regex; 15] = [
        &GLUED,
        &TAIL_ONLY,
        &DUE_FULL,
        &HEADER,
        &OWNER_HEADER_WORD,
        &DUE_HEADER_WORD,
        &OWNER_FIRST,
        &LIST_ITEM,
        &HEAD_NAME,
        &TAGS,
        &PIPE_SEP,
        &ROW_OPEN,
        &ROW_CLOSE,
        &CELL_OPEN,
        &CELL_CLOSE,
    ];
    all.iter().all(|r| !r.as_str().is_empty())
}
