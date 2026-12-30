//! Direction cues, the leading metadata block, local and quoted anchors, weekday hints (`tks/dates.py`).

use crate::parse::{WEEKDAYS, full_dates_chars, pats};
use crate::pyre::{flex_search, is_word, word_chars};
use chrono::NaiveDate;
use tks_core::Fault;
use tks_textnorm::is_py_space;

/// `DIRECTION_CUES["future"]` (generic English cue words, matched on word boundaries).
pub const FUTURE_CUES: [&str; 30] = [
    "due",
    "by",
    "deadline",
    "target",
    "targeted",
    "until",
    "till",
    "before",
    "will",
    "planned",
    "plan to",
    "scheduled",
    "expected",
    "upcoming",
    "next",
    "eta",
    "tentative",
    "to be",
    "going to",
    "should",
    "must",
    "starting",
    "starts",
    "begins",
    "launch on",
    "ships",
    "on track for",
    "slated for",
    "aiming for",
    "aims for",
];
/// `DIRECTION_CUES["past"]`.
pub const PAST_CUES: [&str; 22] = [
    "was",
    "were",
    "completed",
    "done",
    "finished",
    "shipped",
    "deployed",
    "closed",
    "resolved",
    "last",
    "ago",
    "since",
    "previously",
    "earlier",
    "had",
    "happened",
    "occurred",
    "released",
    "merged",
    "fixed",
    "started on",
    "ended",
];
/// Characters before the date that count as context for the cue search.
pub const CUE_WINDOW_CHARS: usize = 120;
/// Characters before the date searched for a weekday name.
pub const WEEKDAY_WINDOW_CHARS: usize = 12;

fn chars(s: &str) -> Vec<char> {
    s.chars().collect()
}

/// `t[a:b]` with Python's clamping: out-of-range bounds never fail, `a >= b` is empty.
fn py_slice(t: &[char], a: usize, b: usize) -> &[char] {
    let b = b.min(t.len());
    if a >= b { &[] } else { &t[a..b] }
}

fn py_blank(s: &str) -> bool {
    s.trim_matches(is_py_space).is_empty()
}

/// `_locate(text, quote)`: code point offset of the whitespace-flexible quote in the text.
#[must_use]
pub fn locate(text: &[char], quote: &str) -> Option<usize> {
    if text.is_empty() || quote.is_empty() || py_blank(quote) {
        return None;
    }
    flex_search(text, &word_chars(quote), 0, false).map(|m| m.0)
}

/// `re.search(_flex(raw), within, re.I)`.
fn raw_span(raw: &str, within: &[char]) -> Option<(usize, usize)> {
    flex_search(within, &word_chars(raw), 0, true)
}

/// Is a cue present in the lowercased window: `(?<![\w])<flex(cue)>(?![\w])`.
fn cue_present(w: &[char], cue: &str) -> bool {
    let words = word_chars(&cue.to_lowercase());
    let mut from = 0;
    while let Some((s, e)) = flex_search(w, &words, from, false) {
        let before_ok = s == 0 || !is_word(w[s - 1]);
        let after_ok = e >= w.len() || !is_word(w[e]);
        if before_ok && after_ok {
            return true;
        }
        from = s + 1;
    }
    false
}

/// Cue-based fallback: `"past"`, `"future"` or `"unknown"`. The window is the quote plus 120 characters before the date.
#[must_use]
pub fn infer_direction(quote: &str, text: &str, raw: &str) -> &'static str {
    let mut window: Vec<char> = chars(quote);
    let t = chars(text);
    if !text.is_empty() && !quote.is_empty() {
        if let Some(qpos) = locate(&t, quote) {
            let mut dpos = qpos;
            if !raw.is_empty()
                && let Some((s, _)) = raw_span(raw, &chars(quote))
            {
                dpos = qpos + s;
            }
            window = py_slice(&t, dpos.saturating_sub(CUE_WINDOW_CHARS), dpos).to_vec();
            window.push(' ');
            window.extend(chars(quote));
        }
    } else if !text.is_empty()
        && !raw.is_empty()
        && let Some((s, e)) = raw_span(raw, &t)
    {
        window = py_slice(&t, s.saturating_sub(CUE_WINDOW_CHARS), e).to_vec();
    }
    let w = chars(&window.iter().collect::<String>().to_lowercase());
    let future = FUTURE_CUES.iter().any(|c| cue_present(&w, c));
    let past = PAST_CUES.iter().any(|c| cue_present(&w, c));
    match (future, past) {
        (true, false) => "future",
        (false, true) => "past",
        _ => "unknown",
    }
}

/// Character offset where the document body starts: after a leading block of at least two `Key: value` lines.
/// `metadata_end` (a non-negative integer, not a bool) overrides it.
#[must_use]
pub fn leading_header_end(text: &str, metadata_end: Option<u64>) -> usize {
    let t = chars(text);
    if let Some(mo) = metadata_end {
        return usize::try_from(mo).unwrap_or(usize::MAX).min(t.len());
    }
    let mut pos = t.iter().take_while(|c| **c == '\r' || **c == '\n').count();
    let mut n_lines = 0;
    for ln in t[pos..].split(|c| *c == '\n') {
        if ln.iter().all(|c| is_py_space(*c)) {
            break;
        }
        if pats().meta_line.match_start(ln).is_none() {
            return 0;
        }
        n_lines += 1;
        pos += ln.len() + 1;
    }
    if n_lines >= 2 { pos.min(t.len()) } else { 0 }
}

/// `_date_pos`: where the date reference starts: the quote's start, or the raw text's start inside the quote. The quote is looked up
/// from `start` first, then anywhere.
#[must_use]
pub fn date_pos(text: &[char], quote: &str, raw: &str, start: usize) -> Option<usize> {
    let mut qpos = None;
    if start > 0 {
        qpos = locate(text.get(start..).unwrap_or(&[]), quote).map(|p| p + start);
    }
    let qpos = match qpos {
        Some(p) => p,
        None => locate(text, quote)?,
    };
    if !raw.is_empty()
        && let Some((s, _)) = raw_span(raw, &chars(quote))
    {
        return Some(qpos + s);
    }
    Some(qpos)
}

/// A date anchor with its basis string.
pub type Anchored = (NaiveDate, String);

/// Nearest full date preceding the date in the body of the text.
pub fn local_anchor(
    text: &str,
    quote: &str,
    raw: &str,
    order: Option<&str>,
    body_start: usize,
) -> Result<Option<Anchored>, Fault> {
    let t = chars(text);
    let Some(dpos) = date_pos(&t, quote, raw, body_start) else {
        return Ok(None);
    };
    if dpos < body_start {
        return Ok(None);
    }
    let mut best = None;
    for fd in full_dates_chars(py_slice(&t, body_start, dpos), order)? {
        if fd.end + body_start <= dpos {
            best = Some((fd.date, format!("local-anchor:{}", fd.date.format("%Y-%m-%d"))));
        }
    }
    Ok(best)
}

fn first_full_date(chunk: &[char], order: Option<&str>) -> Result<Option<NaiveDate>, Fault> {
    Ok(full_dates_chars(chunk, order)?.first().map(|f| f.date))
}

fn join_lines(lines: &[Vec<char>]) -> Vec<char> {
    let mut out = Vec::new();
    for (i, l) in lines.iter().enumerate() {
        if i > 0 {
            out.push(' ');
        }
        out.extend(l);
    }
    out
}

fn intro_date(lines: &[Vec<char>], k: usize, order: Option<&str>) -> Result<Option<NaiveDate>, Fault> {
    let p = pats();
    for (lo, hi) in [(Some(k), k), (k.checked_sub(1), k)] {
        let Some(lo) = lo else { continue };
        if hi >= lines.len() {
            continue;
        }
        let chunk = join_lines(&lines[lo..=hi]);
        if p.wrote.search(&chunk).is_some()
            && (lo == hi || p.on_line.match_start(&lines[lo]).is_some())
            && let Some(d) = first_full_date(&chunk, order)?
        {
            return Ok(Some(d));
        }
    }
    Ok(None)
}

fn done(d: Option<NaiveDate>) -> Option<Anchored> {
    d.map(|d| (d, format!("quoted-header-anchor:{}", d.format("%Y-%m-%d"))))
}

fn blank(l: &[char]) -> bool {
    l.iter().all(|c| is_py_space(*c))
}

/// When the date sits inside quoted or forwarded text, the header date of that block.
pub fn quoted_anchor(
    text: &str,
    quote: &str,
    raw: &str,
    order: Option<&str>,
    body_start: usize,
) -> Result<Option<Anchored>, Fault> {
    let p = pats();
    let t = chars(text);
    let Some(dpos) = date_pos(&t, quote, raw, body_start) else {
        return Ok(None);
    };
    if dpos < body_start {
        return Ok(None);
    }
    let lines: Vec<Vec<char>> = t.split(|c| *c == '\n').map(<[char]>::to_vec).collect();
    let mut starts = Vec::with_capacity(lines.len());
    let mut pos = 0;
    for ln in &lines {
        starts.push(pos);
        pos += ln.len() + 1;
    }
    let li = (0..lines.len()).filter(|i| starts[*i] <= dpos).max().unwrap_or(0);
    let lo = (0..lines.len())
        .find(|i| starts[*i] + lines[*i].len() + 1 > body_start)
        .unwrap_or(0);

    if p.qprefix.match_start(&lines[li]).is_some() {
        // walk up through the contiguous '>' lines; `j` is the line above them (or lo - 1)
        let mut j = li;
        let mut above = true;
        loop {
            if j < lo || p.qprefix.match_start(&lines[j]).is_none() {
                break;
            }
            if j < li || p.hdr_field.match_start(&lines[j]).is_some() {
                if p.hdr_date.match_start(&lines[j]).is_some() {
                    if let Some(d) = first_full_date(&lines[j], order)? {
                        return Ok(done(Some(d)));
                    }
                } else if (p.on_line.match_start(&lines[j]).is_some() || p.wrote.search(&lines[j]).is_some())
                    && let Some(d) = intro_date(&lines, j, order)?
                {
                    return Ok(done(Some(d)));
                }
            }
            if j == 0 {
                above = false;
                break;
            }
            j -= 1;
        }
        if !above {
            return Ok(None); // walked off the top of the text
        }
        // skip blank lines above the quoted run
        let mut k = j;
        loop {
            if k < lo {
                return Ok(None);
            }
            if !blank(&lines[k]) {
                break;
            }
            if k == 0 {
                return Ok(None);
            }
            k -= 1;
        }
        return Ok(done(intro_date(&lines, k, order)?));
    }

    // (2) a header block above the date (Outlook-style forward or reply history)
    for i in (lo..=li).rev() {
        if p.hdr_date.match_start(&lines[i]).is_none() {
            continue;
        }
        let near_lo = lo.max(i.saturating_sub(6));
        let near_hi = (i + 7).min(lines.len());
        if !lines[near_lo..near_hi]
            .iter()
            .any(|x| p.hdr_from.match_start(x).is_some())
        {
            continue;
        }
        let mut top = i;
        while top > lo && p.hdr_field.match_start(&lines[top - 1]).is_some() {
            top -= 1;
        }
        let body_above = lines[lo..top]
            .iter()
            .any(|l| !blank(l) && p.hdr_field.match_start(l).is_none());
        if !body_above {
            continue; // the first block of the body: not quoted history
        }
        return Ok(done(first_full_date(&lines[i], order)?));
    }
    Ok(None)
}

/// `(weekday 0 = Monday, lowercase name)` written in the raw date text, else in the 12 characters before it.
pub fn weekday_hint(raw: &str, text: &str, quote: &str) -> Result<Option<(i64, String)>, Fault> {
    let p = pats();
    let name_of = |t: &[char], m: &crate::pyre::Caps| -> Option<(i64, String)> {
        let name = m.text(t, 1).unwrap_or_default().to_lowercase();
        WEEKDAYS
            .iter()
            .find(|(k, _)| *k == name)
            .map(|(k, v)| (*v, (*k).to_string()))
    };
    let rt = chars(raw);
    if let Some(hit) = p.weekday.search(&rt).and_then(|m| name_of(&rt, &m)) {
        return Ok(Some(hit));
    }
    if !text.is_empty() && !quote.is_empty() {
        let t = chars(text);
        if let Some(dpos) = date_pos(&t, quote, raw, 0) {
            let window = py_slice(&t, dpos.saturating_sub(WEEKDAY_WINDOW_CHARS), dpos);
            if let Some(hit) = p.weekday.find_all(window).last().and_then(|m| name_of(window, m)) {
                return Ok(Some(hit));
            }
        }
    }
    Ok(None)
}
