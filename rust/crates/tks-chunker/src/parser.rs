//! Structure detection (units): headings, tables, lists, quotes, prose, metadata and message threads. Port of `_Parser` and the
//! line classifiers of `tks/chunker.py`; the patterns are the reference's, in Python syntax (see [`crate::pyre`]).

use crate::model::{ChunkConfig, Kind, Msg, Row, Unit};
use crate::pyre::{
    CharMap, clen, compile, is_alpha, is_blank, is_space, py_regex, rstrip_cr, strip, word_count,
};
use regex::Regex;
use std::sync::LazyLock;

py_regex!(MD_HEAD, r"^\s{0,3}(#{1,6})\s+(\S.*?)\s*#*\s*$");
py_regex!(UNDERLINE, r"^\s{0,3}(={3,}|-{3,})\s*$");
py_regex!(
    SECTION_WORD,
    r"^\s*(?:Section|Article|Chapter|Part|Appendix|Schedule|Exhibit)\s+[\dIVXA-Z]+[.:)]?(?:\s+\S.{0,70})?\s*$"
);
py_regex!(NUM_HEAD_DOT, r"^\s*(\d+(?:\.\d+)+)[.)]?\s+(\S.{0,70})\s*$");
py_regex!(NUM_HEAD, r"^\s*(\d{1,2})[.)]\s+([A-Z]\S.{0,60})\s*$");
py_regex!(NEXT_NUM, r"^\s*\d{1,2}[.)]\s");
py_regex!(
    LIST,
    r"^(\s*)(?:[-*+\u2022\u2013]\s+|\d{1,3}[.)]\s+|\[[ xX]\]\s+|\([a-z0-9]\)\s+)\S"
);
py_regex!(PIPE_SEP, r"^\s*\|?\s*:?-{2,}:?\s*(?:\|\s*:?-{2,}:?\s*)*\|?\s*$");
py_regex!(ALIGN_SEP, r"^[\s=\-_]{4,}$");
py_regex!(
    KV,
    r"^\s*(?:\*\*)?[A-Za-z][A-Za-z0-9 _/\-]{0,30}?(?:\*\*)?\s*:\s*(?:\*\*)?\s*\S"
);
py_regex!(
    SEP_DASH,
    r"^\s*-{2,}\s*(?P<who>[^@\n]{1,80}?)\s*@\s*(?P<ts>\S.*?)\s*-*\s*$"
);
py_regex!(
    SEP_CHAT_BR,
    r"^\s*[\[(](?P<ts>[^\]\)\n]{3,40})[\])]\s*(?P<who>[^:\n]{1,40}?):\s"
);
py_regex!(
    SEP_CHAT_T,
    r"^\s*(?P<ts>\d{1,2}:\d{2}(?::\d{2})?(?:\s?[AaPp][Mm])?)\s+(?:-\s+)?(?P<who>[^:\n]{1,40}?):\s"
);
py_regex!(
    SEP_COMMENT,
    "(?i)",
    r"^\s*(?:Comment|Reply|Update|Note)\s+(?:by|from)\s+(?P<who>.+?)(?:\s+(?:on|at|@)\s+(?P<ts>.+?))?\s*:?\s*$"
);
py_regex!(SEP_FROM, "(?i)", r"^\s*From:\s*(?P<who>\S.*?)\s*$");
py_regex!(
    HDR_FOLLOW,
    "(?i)",
    r"^\s*(Sent|Date|To|Subject|Cc)\s*:\s*(?P<v>.*)$"
);
py_regex!(
    ORIG,
    "(?i)",
    r"^\s*[-_=]{2,}\s*(?:Original Message|Forwarded message)[\s\-_=]*$|^\s*Begin forwarded message:\s*$"
);
py_regex!(TABLE_OPEN, "(?i)", "<table");
py_regex!(TABLE_END, "(?i)", r"</table\s*>");
py_regex!(ROW_OPEN, "(?i)", "<tr");
py_regex!(ROW_CLOSE, "(?i)", r"</tr\s*>");
static COLS: LazyLock<Regex> = LazyLock::new(|| compile(r"\t+| {2,}", ""));

/// `[(start, end)]` of the lines of `text[lo:hi]` (end excludes the newline).
type Lines = Vec<(usize, usize)>;

/// `re.search(r"<table\b", s, re.I)`: byte offset of the first `<table` whose next character is not a word character.
fn find_table_open(s: &str) -> Option<usize> {
    let mut pos = 0;
    while let Some(m) = TABLE_OPEN.find_at(s, pos) {
        if s[m.end()..]
            .chars()
            .next()
            .is_none_or(|c| !crate::pyre::is_word(c))
        {
            return Some(m.start());
        }
        pos = m.start() + 1;
        while !s.is_char_boundary(pos) {
            pos += 1;
        }
    }
    None
}

fn is_pipe_row(line: &str) -> bool {
    let s = strip(line);
    !s.is_empty()
        && s.contains('|')
        && (s.starts_with('|') || s.ends_with('|') || s.matches('|').count() >= 2)
}

fn is_list_item(line: &str) -> bool {
    LIST.is_match(line) && !SEP_DASH.is_match(line)
}

fn split_cols(line: &str) -> Vec<&str> {
    COLS.split(strip(line)).filter(|c| !is_blank(c)).collect()
}

fn lstrip(s: &str) -> &str {
    s.trim_start_matches(is_space)
}

fn ends_with_any(s: &str, set: &[char]) -> bool {
    s.chars().next_back().is_some_and(|c| set.contains(&c))
}

/// Separator families of a message thread: `(line index, author, timestamp)`.
type Sep = (usize, String, Option<String>);

#[derive(Default)]
struct Families {
    email: Vec<Sep>,
    dash: Vec<Sep>,
    comment: Vec<Sep>,
    chat: Vec<Sep>,
}

#[derive(Debug)]
pub struct Parser<'a> {
    text: &'a str,
    cm: CharMap,
    /// character offsets of every `\n`
    nls: Vec<usize>,
    cfg: ChunkConfig,
}

impl<'a> Parser<'a> {
    #[must_use]
    pub fn new(text: &'a str, cfg: ChunkConfig) -> Self {
        let nls = text
            .chars()
            .enumerate()
            .filter(|(_, c)| *c == '\n')
            .map(|(i, _)| i)
            .collect();
        Self {
            text,
            cm: CharMap::new(text),
            nls,
            cfg,
        }
    }

    #[must_use]
    pub fn sl(&self, a: usize, b: usize) -> &'a str {
        self.cm.slice(self.text, a, b)
    }

    #[must_use]
    pub fn char_len(&self) -> usize {
        self.cm.len()
    }

    fn lines(&self, lo: usize, hi: usize) -> Lines {
        let mut out = Vec::new();
        let mut pos = lo;
        while pos < hi {
            let k = self.nls.partition_point(|&x| x < pos);
            match self.nls.get(k).filter(|&&x| x < hi) {
                None => {
                    out.push((pos, hi));
                    break;
                }
                Some(&nl) => {
                    out.push((pos, nl));
                    pos = nl + 1;
                }
            }
        }
        out
    }

    fn ln(&self, lines: &Lines, k: usize) -> &'a str {
        rstrip_cr(self.sl(lines[k].0, lines[k].1))
    }

    fn raw_ln(&self, lines: &Lines, k: usize) -> &'a str {
        self.sl(lines[k].0, lines[k].1)
    }

    // -- message separators ---------------------------------------------------------------------

    fn find_separators(&self, lines: &Lines) -> Families {
        let mut fams = Families::default();
        let n = lines.len();
        for i in 0..n {
            let line = self.ln(lines, i);
            if let Some(m) = SEP_DASH.captures(line).filter(|_| !is_pipe_row(line)) {
                fams.dash
                    .push((i, strip(&m["who"]).to_string(), Some(strip(&m["ts"]).to_string())));
                continue;
            }
            if let Some(m) = SEP_FROM.captures(line) {
                let mut ts: Option<String> = None;
                let mut seen = false;
                for j in (i + 1)..n.min(i + 7) {
                    let l2 = self.ln(lines, j);
                    if let Some(h) = HDR_FOLLOW.captures(l2) {
                        seen = true;
                        let key = h[1].to_lowercase();
                        if (key == "sent" || key == "date") && ts.as_deref().is_none_or(str::is_empty) {
                            ts = Some(strip(&h["v"]).to_string());
                        }
                    } else if is_blank(l2) {
                        break;
                    }
                }
                if seen {
                    fams.email.push((i, strip(&m["who"]).to_string(), ts));
                    continue;
                }
            }
            if let Some(m) = SEP_COMMENT.captures(line) {
                let ts = m
                    .name("ts")
                    .map(|t| strip(t.as_str()).to_string())
                    .filter(|t| !t.is_empty());
                fams.comment.push((i, strip(&m["who"]).to_string(), ts));
                continue;
            }
            if let Some(m) = SEP_CHAT_BR.captures(line).or_else(|| SEP_CHAT_T.captures(line)) {
                fams.chat
                    .push((i, strip(&m["who"]).to_string(), Some(strip(&m["ts"]).to_string())));
            }
        }
        fams
    }

    // -- headings -------------------------------------------------------------------------------

    fn next_nonblank(&self, lines: &Lines, i: usize) -> Option<&'a str> {
        (i..lines.len()).map(|j| self.ln(lines, j)).find(|l| !is_blank(l))
    }

    fn heading_at(&self, lines: &Lines, i: usize) -> Option<(usize, String, usize)> {
        let line = self.ln(lines, i);
        if is_blank(line) {
            return None;
        }
        if let Some(m) = MD_HEAD.captures(line) {
            return Some((clen(&m[1]), strip(&m[2]).to_string(), 1));
        }
        let prev_blank = i == 0 || is_blank(self.raw_ln(lines, i - 1));
        let next_line = (i + 1 < lines.len()).then(|| self.ln(lines, i + 1));
        let next_blank = next_line.is_none_or(is_blank);
        if let Some(nl) = next_line
            && UNDERLINE.is_match(nl)
            && clen(strip(line)) <= 100
            && prev_blank
            && !is_list_item(line)
            && !is_pipe_row(line)
        {
            return Some((if nl.contains('=') { 1 } else { 2 }, strip(line).to_string(), 2));
        }
        let stripped = strip(line);
        if prev_blank && next_blank && clen(stripped) <= 100 {
            if SECTION_WORD.is_match(line) {
                return Some((1, stripped.to_string(), 1));
            }
            if let Some(m) = NUM_HEAD_DOT.captures(line)
                && !ends_with_any(stripped, &['.', ';', ','])
            {
                return Some((1 + m[1].matches('.').count(), stripped.to_string(), 1));
            }
            if NUM_HEAD.is_match(line)
                && clen(stripped) <= 60
                && !ends_with_any(stripped, &['.', ';', ',', ':'])
            {
                let nxt = self.next_nonblank(lines, i + 1);
                if !nxt.is_some_and(|n| NEXT_NUM.is_match(n)) {
                    return Some((1, stripped.to_string(), 1));
                }
            }
            let letters = stripped.chars().filter(|c| is_alpha(*c)).count();
            if letters >= 3
                && stripped.to_uppercase() == stripped
                && (3..=80).contains(&clen(stripped))
                && word_count(stripped) <= 10
                && !ends_with_any(stripped, &['.', ','])
                && !is_list_item(line)
                && !is_pipe_row(line)
                && !SEP_DASH.is_match(line)
            {
                return Some((1, stripped.trim_end_matches(':').to_string(), 1));
            }
        }
        None
    }

    // -- tables ---------------------------------------------------------------------------------

    fn html_table(&self, lines: &Lines, i: usize, hi: usize) -> Option<(Unit, usize)> {
        let (s, e) = lines[i];
        let first = find_table_open(self.sl(s, e))?;
        let m_start = s + clen(&self.sl(s, e)[..first]);
        let region = self.sl(m_start, hi);
        let end_m = TABLE_END.find(region)?;
        let end = m_start + clen(&region[..end_m.end()]);
        let inner = self.sl(m_start, end);
        let blocks = crate::pyre::html_blocks(inner, &ROW_OPEN, &ROW_CLOSE, false);
        if blocks.len() < 2 {
            return None;
        }
        let span =
            |b: &crate::pyre::Block| (m_start + clen(&inner[..b.start]), m_start + clen(&inner[..b.end]));
        let mut k = i;
        while k < lines.len() && lines[k].1 < end {
            k += 1;
        }
        let (hs, he) = span(&blocks[0]);
        let data: Vec<Row> = blocks[1..]
            .iter()
            .enumerate()
            .map(|(n, b)| {
                let (a, z) = span(b);
                Row {
                    n: n + 1,
                    start: a,
                    end: z,
                }
            })
            .collect();
        let mut u = Unit::new(Kind::Table, m_start, end, Vec::new());
        u.rows = Some(data);
        u.header_text = self.sl(hs, he).to_string();
        u.table_start = m_start;
        Some((u, k + 1))
    }

    fn pipe_table(&self, lines: &Lines, i: usize) -> Option<(Unit, usize)> {
        let l = |k: usize| self.ln(lines, k);
        if !(is_pipe_row(l(i))
            && i + 1 < lines.len()
            && (is_pipe_row(l(i + 1)) || PIPE_SEP.is_match(l(i + 1))))
        {
            return None;
        }
        let mut k = i;
        while k < lines.len() && (is_pipe_row(l(k)) || PIPE_SEP.is_match(l(k))) && !is_blank(l(k)) {
            k += 1;
        }
        let head_end = if PIPE_SEP.is_match(l(i + 1)) { i + 2 } else { i + 1 };
        let mut data = Vec::new();
        for (j, &(start, end)) in lines.iter().enumerate().take(k).skip(head_end) {
            if PIPE_SEP.is_match(l(j)) {
                continue;
            }
            data.push(Row {
                n: data.len() + 1,
                start,
                end,
            });
        }
        if data.is_empty() {
            return None;
        }
        let mut u = Unit::new(Kind::Table, lines[i].0, lines[k - 1].1, Vec::new());
        u.header_text = self.sl(lines[i].0, lines[head_end - 1].1).to_string();
        u.rows = Some(data);
        u.table_start = lines[i].0;
        Some((u, k))
    }

    fn aligned_table(&self, lines: &Lines, i: usize) -> Option<(Unit, usize)> {
        let l = |k: usize| self.ln(lines, k);
        if is_list_item(l(i)) || is_pipe_row(l(i)) || split_cols(l(i)).len() < 2 {
            return None;
        }
        let (mut k, mut rowlines) = (i, Vec::new());
        while k < lines.len() {
            let ln = l(k);
            if is_blank(ln) {
                break;
            }
            if ALIGN_SEP.is_match(ln) && !rowlines.is_empty() {
                k += 1;
                continue;
            }
            if split_cols(ln).len() >= 2 && !is_list_item(ln) {
                rowlines.push(k);
                k += 1;
                continue;
            }
            break;
        }
        if rowlines.len() < 3 {
            return None;
        }
        let counts: Vec<usize> = rowlines.iter().map(|&j| split_cols(l(j)).len()).collect();
        // `max(set(counts), key=counts.count)`: a tie is rejected below whichever value wins (its count is at most half)
        let mode = counts
            .iter()
            .copied()
            .max_by_key(|c| counts.iter().filter(|x| *x == c).count())
            .unwrap_or(0);
        let mode_n = counts.iter().filter(|c| **c == mode).count();
        if mode < 2 || counts.iter().any(|c| c.abs_diff(mode) > 1) || num(mode_n) < 0.7 * num(counts.len()) {
            return None;
        }
        let sentence_like = rowlines
            .iter()
            .filter(|&&j| {
                let r = l(j);
                r.trim_end_matches(is_space).ends_with(['.', '!', '?']) && clen(r) > 70
            })
            .count();
        if num(sentence_like) >= num(rowlines.len()) / 2.0 {
            return None;
        }
        let mut head_end = rowlines[0] + 1;
        while head_end < k && ALIGN_SEP.is_match(l(head_end)) {
            head_end += 1;
        }
        let data: Vec<Row> = rowlines[1..]
            .iter()
            .enumerate()
            .map(|(n, &j)| Row {
                n: n + 1,
                start: lines[j].0,
                end: lines[j].1,
            })
            .collect();
        let last = rowlines[rowlines.len() - 1];
        let mut u = Unit::new(Kind::Table, lines[rowlines[0]].0, lines[last].1, Vec::new());
        u.header_text = self.sl(lines[rowlines[0]].0, lines[head_end - 1].1).to_string();
        u.rows = Some(data);
        u.table_start = lines[rowlines[0]].0;
        Some((u, last + 1))
    }

    fn starts_block(&self, lines: &Lines, i: usize) -> bool {
        let line = self.ln(lines, i);
        MD_HEAD.is_match(line)
            || is_list_item(line)
            || lstrip(line).starts_with('>')
            || find_table_open(line).is_some()
            || self.pipe_table(lines, i).is_some()
    }

    // -- flow -----------------------------------------------------------------------------------

    pub fn flow(
        &self,
        lo: usize,
        hi: usize,
        stack: &mut Vec<(usize, String)>,
        first_block: bool,
        msg: Option<&Msg>,
    ) -> Vec<Unit> {
        let lines = self.lines(lo, hi);
        let l = |k: usize| self.ln(&lines, k);
        let mut units: Vec<Unit> = Vec::new();
        let (mut i, n) = (0, lines.len());
        let path_of =
            |stack: &Vec<(usize, String)>| -> Vec<String> { stack.iter().map(|(_, x)| x.clone()).collect() };
        while i < n {
            let line = l(i);
            if is_blank(line) {
                i += 1;
                continue;
            }
            let s = lines[i].0;
            if first_block && units.is_empty() {
                if strip(line) == "---" {
                    for (j, &(_, jend)) in lines.iter().enumerate().take(n.min(i + 40)).skip(i + 1) {
                        if strip(l(j)) == "---" {
                            let mut u = Unit::new(Kind::Meta, s, jend, path_of(stack));
                            u.title = "metadata".into();
                            units.push(u);
                            i = j + 1;
                            break;
                        }
                    }
                    if !units.is_empty() {
                        continue;
                    }
                }
                if KV.is_match(line) {
                    let mut j = i;
                    while j < n && KV.is_match(l(j)) && !is_pipe_row(l(j)) {
                        j += 1;
                    }
                    if j - i >= 2 {
                        let mut u = Unit::new(Kind::Meta, s, lines[j - 1].1, path_of(stack));
                        u.title = "metadata".into();
                        units.push(u);
                        i = j;
                        continue;
                    }
                }
            }
            if find_table_open(line).is_some()
                && let Some((mut u, next)) = self.html_table(&lines, i, hi)
            {
                u.path = path_of(stack);
                u.msg = msg.cloned();
                units.push(u);
                i = next;
                continue;
            }
            if let Some((mut u, next)) = self
                .pipe_table(&lines, i)
                .or_else(|| self.aligned_table(&lines, i))
            {
                u.path = path_of(stack);
                u.msg = msg.cloned();
                units.push(u);
                i = next;
                continue;
            }
            if let Some((level, title, nl)) = self.heading_at(&lines, i) {
                while stack.last().is_some_and(|(lv, _)| *lv >= level) {
                    stack.pop();
                }
                stack.push((level, title.clone()));
                let mut u = Unit::new(Kind::Heading, s, lines[i + nl - 1].1, path_of(stack));
                u.level = level;
                u.title = title;
                u.msg = msg.cloned();
                units.push(u);
                i += nl;
                continue;
            }
            if lstrip(line).starts_with('>') {
                let mut j = i;
                while j < n
                    && (lstrip(l(j)).starts_with('>')
                        || (is_blank(l(j)) && j + 1 < n && lstrip(l(j + 1)).starts_with('>')))
                {
                    j += 1;
                }
                let mut u = Unit::new(Kind::Quote, s, lines[j - 1].1, path_of(stack));
                u.msg = msg.cloned();
                units.push(u);
                i = j;
                continue;
            }
            if is_list_item(line) {
                let mut items = vec![s];
                let mut j = i;
                let base = LIST.captures(line).map_or(0, |m| clen(&m[1]));
                let item_indent = |t: &str| LIST.captures(t).map_or(0, |m| clen(&m[1]));
                let mut last = i;
                while j < n {
                    let t = l(j);
                    if is_blank(t) {
                        let mut nxt = j + 1;
                        while nxt < n && is_blank(l(nxt)) {
                            nxt += 1;
                        }
                        if nxt < n && is_list_item(l(nxt)) && item_indent(l(nxt)) >= base {
                            j = nxt;
                            continue;
                        }
                        break;
                    }
                    if is_list_item(t) {
                        if item_indent(t) >= base {
                            items.push(lines[j].0);
                            last = j;
                            j += 1;
                            continue;
                        }
                        break;
                    }
                    if t.starts_with([' ', '\t']) && !is_pipe_row(t) {
                        last = j;
                        j += 1;
                        continue;
                    }
                    break;
                }
                let mut u = Unit::new(Kind::List, s, lines[last].1, path_of(stack));
                u.msg = msg.cloned();
                u.items = Some(items);
                units.push(u);
                i = last + 1;
                continue;
            }
            let mut j = i + 1;
            while j < n && !is_blank(l(j)) && !self.starts_block(&lines, j) {
                j += 1;
            }
            let mut u = Unit::new(Kind::Prose, s, lines[j - 1].1, path_of(stack));
            u.msg = msg.cloned();
            units.push(u);
            i = j;
        }
        units
    }

    // -- threads --------------------------------------------------------------------------------

    pub fn parse(&self, lo: usize, hi: usize) -> Vec<Unit> {
        let lines = self.lines(lo, hi);
        let fams = self.find_separators(&lines);
        // `_pick_family`: the family with the most separators (needs more than one), ties go to the earlier one
        let mut best: Option<&Vec<Sep>> = None;
        let mut best_is_email = false;
        let mut best_n = 1;
        for (name, fam) in [
            ("email", &fams.email),
            ("dash", &fams.dash),
            ("comment", &fams.comment),
            ("chat", &fams.chat),
        ] {
            if fam.len() > best_n {
                best = Some(fam);
                best_n = fam.len();
                best_is_email = name == "email";
            }
        }
        let mut stack: Vec<(usize, String)> = Vec::new();
        let Some(seps) = best else {
            return self.flow(lo, hi, &mut stack, true, None);
        };
        let mut starts: Vec<(usize, String, Option<String>)> = Vec::new();
        for (idx, who, ts) in seps {
            let mut ls = lines[*idx].0;
            if best_is_email {
                // pull a preceding "Original Message" divider into the message
                let mut k = idx.checked_sub(1);
                while let Some(kk) = k {
                    if is_blank(self.raw_ln(&lines, kk)) {
                        k = kk.checked_sub(1);
                    } else {
                        break;
                    }
                }
                if let Some(kk) = k
                    && ORIG.is_match(self.ln(&lines, kk))
                {
                    ls = lines[kk].0;
                }
            }
            starts.push((ls, who.clone(), ts.clone()));
        }
        let mut units = if starts[0].0 > lo && !is_blank(self.sl(lo, starts[0].0)) {
            self.flow(lo, starts[0].0, &mut stack, true, None)
        } else {
            Vec::new()
        };
        let path: Vec<String> = stack.iter().map(|(_, x)| x.clone()).collect();
        for (n, (s, who, ts)) in starts.iter().enumerate() {
            let e = starts.get(n + 1).map_or(hi, |x| x.0);
            let e = s + clen(self.sl(*s, e).trim_end_matches(is_space));
            let mut u = Unit::new(Kind::Message, *s, e, path.clone());
            u.msg = Some(Msg {
                n: n + 1,
                author: who.clone(),
                ts: ts.clone(),
            });
            units.push(u);
        }
        units
    }

    pub fn explode_message(&self, u: &Unit) -> Vec<Unit> {
        let mut stack: Vec<(usize, String)> = u
            .path
            .iter()
            .enumerate()
            .map(|(i, p)| (i + 1, p.clone()))
            .collect();
        let mut inner = self.flow(u.start, u.end, &mut stack, false, u.msg.as_ref());
        for (k, x) in inner.iter_mut().enumerate() {
            x.continued = k > 0;
            x.msg.clone_from(&u.msg);
        }
        if inner.is_empty() { vec![u.clone()] } else { inner }
    }

    #[must_use]
    pub fn cfg(&self) -> &ChunkConfig {
        &self.cfg
    }
}

fn num(n: usize) -> f64 {
    f64::from(u32::try_from(n).unwrap_or(u32::MAX))
}

/// Forces every pattern of this module (test support).
#[cfg(test)]
pub(crate) fn force_patterns() -> usize {
    let all: [&Regex; 22] = [
        &MD_HEAD,
        &UNDERLINE,
        &SECTION_WORD,
        &NUM_HEAD_DOT,
        &NUM_HEAD,
        &NEXT_NUM,
        &LIST,
        &PIPE_SEP,
        &ALIGN_SEP,
        &KV,
        &SEP_DASH,
        &SEP_CHAT_BR,
        &SEP_CHAT_T,
        &SEP_COMMENT,
        &SEP_FROM,
        &HDR_FOLLOW,
        &ORIG,
        &TABLE_OPEN,
        &TABLE_END,
        &ROW_OPEN,
        &ROW_CLOSE,
        &COLS,
    ];
    all.len()
}

#[cfg(test)]
pub(crate) fn force_patterns_deref() -> bool {
    let all: [&regex::Regex; 22] = [
        &MD_HEAD,
        &UNDERLINE,
        &SECTION_WORD,
        &NUM_HEAD_DOT,
        &NUM_HEAD,
        &NEXT_NUM,
        &LIST,
        &PIPE_SEP,
        &ALIGN_SEP,
        &KV,
        &SEP_DASH,
        &SEP_CHAT_BR,
        &SEP_CHAT_T,
        &SEP_COMMENT,
        &SEP_FROM,
        &HDR_FOLLOW,
        &ORIG,
        &TABLE_OPEN,
        &TABLE_END,
        &ROW_OPEN,
        &ROW_CLOSE,
        &COLS,
    ];
    all.iter().all(|r| !r.as_str().is_empty())
}
