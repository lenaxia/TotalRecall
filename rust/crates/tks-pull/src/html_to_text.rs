//! `tools/pull/html_to_text.py`: an HTML e-mail / ticket body -> plain text that keeps row, item and cell boundaries.
//!
//! The tokenizer is a port of Python 3.9.25's `html.parser.HTMLParser` (`convert_charrefs=True`), fed once and closed, with the
//! tag regexes of the reference copied verbatim into [`crate::pyrx`]; `unescape` is `html.unescape` with the HTML5 entity table
//! (`entities.rs`, generated from the reference interpreter). The tree builder and the renderer are the reference's `Builder` and
//! `Renderer` (v1 rules plus the v2 additions: `</li>` soft breaks, `<ol>` like `<ul>`, data tables as `a | b` rows, `</pre>`,
//! `</blockquote>`, `<hr>` soft breaks, `<script>` / `<style>` / `<head>` / `<title>` dropped).
//! Handlers the builder does not override (comments, declarations, processing instructions) are no-ops, so the parser skips them.

use std::sync::LazyLock;

use crate::entities::{HTML5, INVALID_CHARREFS, INVALID_CODEPOINTS};
use crate::pyrx::{A, I, Regex, X};
use crate::pystr;

static ENTITYREF_CHARREF: LazyLock<Regex> =
    LazyLock::new(|| Regex::constant(r"&(#[0-9]+;?|#[xX][0-9a-fA-F]+;?|[^\t\n\f <&#;]{1,32};?)", 0));
static TAGFIND_TOLERANT: LazyLock<Regex> =
    LazyLock::new(|| Regex::constant(r"([a-zA-Z][^\t\n\r\f />]*)(?:[\t\n\r\f ]|/(?!>))*", 0));
static ATTRFIND_TOLERANT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::constant(
        r#"
  (
    (?<=['"\t\n\r\f /])[^\t\n\r\f />][^\t\n\r\f /=>]*  # attribute name
   )
  ([\t\n\r\f ]*=[\t\n\r\f ]*        # value indicator
    ('[^']*'                        # LITA-enclosed value
    |"[^"]*"                        # LIT-enclosed value
    |(?!['"])[^>\t\n\r\f ]*         # bare value
    )
   )?
  (?:[\t\n\r\f ]|/(?!>))*           # possibly followed by a space
"#,
        X,
    )
});
static LOCATETAGEND: LazyLock<Regex> = LazyLock::new(|| {
    Regex::constant(
        r#"
  [a-zA-Z][^\t\n\r\f />]*           # tag name
  [\t\n\r\f /]*                     # optional whitespace before attribute name
  (?:(?<=['"\t\n\r\f /])[^\t\n\r\f />][^\t\n\r\f /=>]*  # attribute name
    (?:[\t\n\r\f ]*=[\t\n\r\f ]*    # value indicator
      (?:'[^']*'                    # LITA-enclosed value
        |"[^"]*"                    # LIT-enclosed value
        |(?!['"])[^>\t\n\r\f ]*     # bare value
       )
     )?
    [\t\n\r\f /]*                   # possibly followed by a space
   )*
   >?
"#,
        X,
    )
});
static COMMENTCLOSE: LazyLock<Regex> = LazyLock::new(|| Regex::constant(r"--!?>", 0));
static COMMENTABRUPTCLOSE: LazyLock<Regex> = LazyLock::new(|| Regex::constant(r"-?>", 0));

const CDATA_CONTENT: [&str; 6] = ["script", "style", "xmp", "iframe", "noembed", "noframes"];
const RCDATA_CONTENT: [&str; 2] = ["textarea", "title"];
const VOID: [&str; 14] = [
    "br", "img", "hr", "meta", "link", "input", "wbr", "col", "area", "base", "source", "embed", "param",
    "track",
];
const SKIP: [&str; 4] = ["script", "style", "head", "title"];

// ------------------------------------------------------------------------------------------------ html.unescape

fn charref(s: &str) -> String {
    let chars: Vec<char> = s.chars().collect();
    if chars[0] == '#' {
        let hexa = matches!(chars.get(1), Some('x' | 'X'));
        let digits: String = chars[if hexa { 2 } else { 1 }..]
            .iter()
            .filter(|c| **c != ';')
            .collect();
        let radix = if hexa { 16 } else { 10 };
        let num = u64::from_str_radix(digits.trim_start_matches('0'), radix).unwrap_or(
            if digits.trim_start_matches('0').is_empty() {
                0
            } else {
                u64::MAX
            },
        );
        if let Some((_, c)) = INVALID_CHARREFS.iter().find(|(n, _)| u64::from(*n) == num) {
            return c.to_string();
        }
        if (0xD800..=0xDFFF).contains(&num) || num > 0x10_FFFF {
            return "\u{fffd}".into();
        }
        let num32 = u32::try_from(num).unwrap_or(0xFFFD);
        if INVALID_CODEPOINTS.binary_search(&num32).is_ok() {
            return String::new();
        }
        return char::from_u32(num32).map_or_else(|| "\u{fffd}".into(), |c| c.to_string());
    }
    let lookup = |name: &str| {
        HTML5
            .binary_search_by(|(k, _)| (*k).cmp(name))
            .ok()
            .map(|i| HTML5[i].1)
    };
    if let Some(v) = lookup(s) {
        return v.to_string();
    }
    for x in (2..chars.len()).rev() {
        let head: String = chars[..x].iter().collect();
        if let Some(v) = lookup(&head) {
            return format!("{v}{}", chars[x..].iter().collect::<String>());
        }
    }
    format!("&{s}")
}

/// `html.unescape`.
#[must_use]
pub fn unescape(s: &str) -> String {
    if !s.contains('&') {
        return s.to_string();
    }
    ENTITYREF_CHARREF.sub_with(s, |t, c| charref(&c.text(t, 1).unwrap_or_default()))
}

// ------------------------------------------------------------------------------------------------ the tree

#[derive(Debug)]
enum Child {
    Text(String),
    El(usize),
}

#[derive(Debug)]
struct El {
    tag: String,
    children: Vec<Child>,
    parent: Option<usize>,
}

#[derive(Debug)]
struct Builder {
    nodes: Vec<El>,
    cur: usize,
    skip: usize,
}

impl Builder {
    fn new() -> Self {
        Self {
            nodes: vec![El {
                tag: "#root".into(),
                children: Vec::new(),
                parent: None,
            }],
            cur: 0,
            skip: 0,
        }
    }

    fn close_implicit(&mut self, names: &[&str], stop: &[&str]) {
        let mut n = Some(self.cur);
        while let Some(i) = n {
            if self.nodes[i].tag == "#root" {
                return;
            }
            if names.contains(&self.nodes[i].tag.as_str()) {
                self.cur = self.nodes[i].parent.unwrap_or(0);
                return;
            }
            if stop.contains(&self.nodes[i].tag.as_str()) {
                return;
            }
            n = self.nodes[i].parent;
        }
    }

    fn push(&mut self, tag: &str) -> usize {
        let idx = self.nodes.len();
        self.nodes.push(El {
            tag: tag.to_string(),
            children: Vec::new(),
            parent: Some(self.cur),
        });
        self.nodes[self.cur].children.push(Child::El(idx));
        idx
    }

    fn starttag(&mut self, tag: &str) {
        if SKIP.contains(&tag) {
            self.skip += 1;
            return;
        }
        if self.skip > 0 {
            return;
        }
        match tag {
            "li" => self.close_implicit(&["li"], &["ul", "ol"]),
            "td" | "th" => self.close_implicit(&["td", "th"], &["tr", "table"]),
            "tr" => {
                self.close_implicit(&["td", "th"], &["table"]);
                self.close_implicit(&["tr"], &["table"]);
            }
            "p" => self.close_implicit(&["p"], &["td", "th", "li", "div", "table", "body"]),
            _ => {}
        }
        let idx = self.push(tag);
        if !VOID.contains(&tag) {
            self.cur = idx;
        }
    }

    fn startendtag(&mut self, tag: &str) {
        if SKIP.contains(&tag) || self.skip > 0 {
            return;
        }
        self.push(tag);
    }

    fn endtag(&mut self, tag: &str) {
        if SKIP.contains(&tag) {
            if self.skip > 0 {
                self.skip -= 1;
            }
            return;
        }
        if self.skip > 0 || VOID.contains(&tag) {
            return;
        }
        let mut n = Some(self.cur);
        while let Some(i) = n {
            if self.nodes[i].tag == "#root" {
                return;
            }
            if self.nodes[i].tag == tag {
                self.cur = self.nodes[i].parent.unwrap_or(0);
                return;
            }
            n = self.nodes[i].parent;
        }
    }

    fn data(&mut self, d: String) {
        if self.skip == 0 {
            self.nodes[self.cur].children.push(Child::Text(d));
        }
    }
}

// ------------------------------------------------------------------------------------------------ the tokenizer

struct Parser {
    raw: Vec<char>,
    cdata_elem: Option<String>,
    escapable: bool,
    b: Builder,
}

fn find(t: &[char], c: char, from: usize) -> Option<usize> {
    t.get(from..)?.iter().position(|x| *x == c).map(|p| p + from)
}

fn find_str(t: &[char], pat: &str, from: usize) -> Option<usize> {
    let p: Vec<char> = pat.chars().collect();
    if from > t.len() {
        return None;
    }
    (from..=t.len().saturating_sub(p.len())).find(|&i| t.len() >= i + p.len() && t[i..i + p.len()] == p[..])
}

fn starts(t: &[char], i: usize, pat: &str) -> bool {
    (i..).zip(pat.chars()).all(|(k, c)| t.get(k) == Some(&c))
}

fn s(t: &[char]) -> String {
    t.iter().collect()
}

impl Parser {
    fn interesting_cdata(&self, from: usize) -> Option<usize> {
        let elem = self.cdata_elem.as_deref()?;
        if elem == "plaintext" {
            return Some(self.raw.len());
        }
        // `</elem(?=[\t\n\r\f />])`, IGNORECASE | ASCII
        let rx = Regex::constant(&format!("</{elem}(?=[\\t\\n\\r\\f />])"), I | A);
        rx.search_from(&self.raw, from).map(|c| c.start())
    }

    fn handle_text(&mut self, from: usize, to: usize) {
        let d = s(&self.raw[from..to]);
        let d = if self.escapable { unescape(&d) } else { d };
        self.b.data(d);
    }

    #[allow(clippy::cast_possible_wrap, clippy::cast_sign_loss)]
    fn goahead(&mut self, end: bool) {
        let n = self.raw.len();
        let mut i = 0usize;
        while i < n {
            let j = if self.cdata_elem.is_none() {
                if let Some(j) = find(&self.raw, '<', i) {
                    j
                } else {
                    let lo = i.max(n.saturating_sub(34));
                    let amp = self.raw[lo..n].iter().rposition(|c| *c == '&').map(|p| p + lo);
                    if let Some(a) = amp
                        && !self.raw[a..]
                            .iter()
                            .any(|c| matches!(c, '\t' | '\n' | '\r' | '\u{c}' | ' ' | ';'))
                    {
                        break;
                    }
                    n
                }
            } else {
                match self.interesting_cdata(i) {
                    Some(j) => j,
                    None => break,
                }
            };
            if i < j {
                self.handle_text(i, j);
            }
            i = j;
            if i == n {
                break;
            }
            // interesting only ever stops at '<' (convert_charrefs=True; the '&' branches of the reference are unreachable)
            let k: isize = if self.raw.get(i + 1).is_some_and(char::is_ascii_alphabetic) {
                self.parse_starttag(i)
            } else if starts(&self.raw, i, "</") {
                self.parse_endtag(i)
            } else if starts(&self.raw, i, "<!--") {
                self.parse_comment(i)
            } else if starts(&self.raw, i, "<?") {
                find(&self.raw, '>', i + 2).map_or(-1, |p| (p + 1) as isize)
            } else if starts(&self.raw, i, "<!") {
                self.parse_html_declaration(i)
            } else if i + 1 < n || end {
                self.b.data("<".into());
                (i + 1) as isize
            } else {
                break;
            };
            let k = if k < 0 {
                if !end {
                    break;
                }
                if !self.raw.get(i + 1).is_some_and(char::is_ascii_alphabetic)
                    && starts(&self.raw, i, "</")
                    && i + 2 == n
                {
                    self.b.data("</".into());
                }
                n
            } else {
                k as usize
            };
            i = k;
        }
        if end && i < n {
            self.handle_text(i, n);
            i = n;
        }
        self.raw.drain(..i);
    }

    #[allow(clippy::cast_possible_wrap)]
    fn parse_html_declaration(&mut self, i: usize) -> isize {
        let r = &self.raw;
        if starts(r, i, "<!--") {
            return self.parse_comment(i);
        }
        if starts(r, i, "<![CDATA[") {
            return find_str(r, "]]>", i + 9).map_or(-1, |j| (j + 3) as isize);
        }
        let head: String = r[i..(i + 9).min(r.len())]
            .iter()
            .collect::<String>()
            .to_lowercase();
        if head == "<!doctype" {
            return find(r, '>', i + 9).map_or(-1, |g| (g + 1) as isize);
        }
        if starts(r, i, "<![") {
            return find(r, '>', i + 3).map_or(-1, |j| (j + 1) as isize);
        }
        find(r, '>', i + 2).map_or(-1, |p| (p + 1) as isize)
    }

    #[allow(clippy::cast_possible_wrap)]
    fn parse_comment(&self, i: usize) -> isize {
        if let Some(m) = COMMENTCLOSE.search_from(&self.raw, i + 4) {
            return m.end() as isize;
        }
        COMMENTABRUPTCLOSE
            .match_at(&self.raw, i + 4)
            .map_or(-1, |m| m.end() as isize)
    }

    #[allow(clippy::cast_possible_wrap)]
    fn parse_starttag(&mut self, i: usize) -> isize {
        let Some(m) = LOCATETAGEND.match_at(&self.raw, i + 1) else {
            return -1;
        };
        let endpos = m.end();
        if self.raw.get(endpos.wrapping_sub(1)) != Some(&'>') {
            return -1;
        }
        let Some(tm) = TAGFIND_TOLERANT.match_at(&self.raw, i + 1) else {
            return -1;
        };
        let tag = s(&self.raw[tm.span(1).map_or(0, |x| x.0)..tm.span(1).map_or(0, |x| x.1)]).to_lowercase();
        let mut k = tm.end();
        while k < endpos {
            let Some(am) = ATTRFIND_TOLERANT.match_at(&self.raw, k) else {
                break;
            };
            k = am.end();
        }
        let tail = s(&self.raw[k.min(endpos)..endpos]);
        let end = pystr::strip(&tail);
        if end != ">" && end != "/>" {
            self.handle_text_raw(i, endpos);
            return endpos as isize;
        }
        if end.ends_with("/>") {
            self.b.startendtag(&tag);
        } else {
            self.b.starttag(&tag);
            if CDATA_CONTENT.contains(&tag.as_str()) || tag == "plaintext" {
                self.cdata_elem = Some(tag);
                self.escapable = false;
            } else if RCDATA_CONTENT.contains(&tag.as_str()) {
                self.cdata_elem = Some(tag);
                self.escapable = true;
            }
        }
        endpos as isize
    }

    fn handle_text_raw(&mut self, from: usize, to: usize) {
        let d = s(&self.raw[from..to]);
        self.b.data(d);
    }

    #[allow(clippy::cast_possible_wrap)]
    fn parse_endtag(&mut self, i: usize) -> isize {
        if find(&self.raw, '>', i + 2).is_none() {
            return -1;
        }
        if !self.raw.get(i + 2).is_some_and(char::is_ascii_alphabetic) {
            if self.raw.get(i + 2) == Some(&'>') {
                return (i + 3) as isize;
            }
            return find(&self.raw, '>', i + 2).map_or(-1, |p| (p + 1) as isize);
        }
        let Some(m) = LOCATETAGEND.match_at(&self.raw, i + 2) else {
            return -1;
        };
        let j = m.end();
        if self.raw.get(j.wrapping_sub(1)) != Some(&'>') {
            return -1;
        }
        let Some(tm) = TAGFIND_TOLERANT.match_at(&self.raw, i + 2) else {
            return -1;
        };
        let tag = tm.text(&self.raw, 1).unwrap_or_default().to_lowercase();
        self.b.endtag(&tag);
        self.cdata_elem = None;
        self.escapable = true;
        j as isize
    }
}

// ------------------------------------------------------------------------------------------------ the renderer

fn is_data_table(nodes: &[El], tbl: usize) -> bool {
    fn walk(nodes: &[El], n: usize, rows: &mut Vec<usize>, nested: &mut bool) {
        for c in &nodes[n].children {
            let Child::El(ci) = c else { continue };
            if nodes[*ci].tag == "table" {
                *nested = true;
                continue;
            }
            if nodes[*ci].tag == "tr" {
                let cells = nodes[*ci]
                    .children
                    .iter()
                    .filter(|x| matches!(x, Child::El(e) if matches!(nodes[*e].tag.as_str(), "td" | "th")))
                    .count();
                rows.push(cells);
            }
            walk(nodes, *ci, rows, nested);
        }
    }
    let (mut rows, mut nested) = (Vec::new(), false);
    walk(nodes, tbl, &mut rows, &mut nested);
    !nested && rows.iter().any(|r| *r >= 2)
}

struct Renderer<'a> {
    nodes: &'a [El],
    out: Vec<String>,
}

fn v_open(tag: &str) -> usize {
    usize::from(matches!(tag, "br" | "ul" | "div" | "tr" | "ol"))
}

fn v_close(tag: &str) -> usize {
    usize::from(matches!(
        tag,
        "p" | "td" | "h3" | "h4" | "h1" | "h2" | "ul" | "ol"
    ))
}

impl Renderer<'_> {
    /// The last character of `"".join(out[-3:])` (every piece is non-empty), `None` when nothing was written.
    fn tail_last(&self) -> Option<char> {
        self.out.iter().rev().take(3).find_map(|p| p.chars().last())
    }

    fn nl(&mut self, n: usize) {
        if n > 0 {
            self.out.push("\n".repeat(n));
        }
    }

    fn soft_nl(&mut self) {
        if self.tail_last().is_some_and(|c| c != '\n') {
            self.out.push("\n".into());
        }
    }

    fn text(&mut self, s: &str) {
        let t = s.replace('\u{a0}', " ").replace("\\n", "");
        let mut t = pystr::collapse(&t, " ");
        if t.starts_with(' ') && self.tail_last().is_none_or(|c| c == ' ' || c == '\n') {
            t.remove(0);
        }
        if !t.is_empty() {
            self.out.push(t);
        }
    }

    fn render(&mut self, n: usize) {
        let kids = &self.nodes[n].children;
        for (i, c) in kids.iter().enumerate() {
            match c {
                Child::Text(t) => self.text(t),
                Child::El(e) => self.element(*e, n, i),
            }
        }
    }

    fn element(&mut self, n: usize, parent: usize, idx: usize) {
        let tag = self.nodes[n].tag.as_str();
        if tag == "img" {
            self.out.push(" ".into());
            return;
        }
        if tag == "table" && is_data_table(self.nodes, n) && self.data_table(n) {
            return;
        }
        self.nl(v_open(tag));
        self.render(n);
        if tag == "li" {
            let nodes = self.nodes;
            let last = !nodes[parent].children[idx + 1..]
                .iter()
                .any(|x| matches!(x, Child::El(e) if nodes[*e].tag == "li"));
            if !(last && matches!(nodes[parent].tag.as_str(), "ul" | "ol")) {
                self.soft_nl();
            }
        } else if tag == "pre" || tag == "blockquote" {
            self.soft_nl();
        } else {
            self.nl(v_close(tag));
        }
        if tag == "hr" {
            self.soft_nl();
        }
    }

    fn data_table(&mut self, tbl: usize) -> bool {
        fn collect(nodes: &[El], n: usize, rows: &mut Vec<usize>) {
            for c in &nodes[n].children {
                let Child::El(ci) = c else { continue };
                if nodes[*ci].tag == "tr" {
                    rows.push(*ci);
                } else {
                    collect(nodes, *ci, rows);
                }
            }
        }
        let mut rows = Vec::new();
        collect(self.nodes, tbl, &mut rows);
        let mut grid: Vec<Vec<String>> = Vec::new();
        for tr in rows {
            let mut cells = Vec::new();
            for td in &self.nodes[tr].children {
                let Child::El(ti) = td else { continue };
                if !matches!(self.nodes[*ti].tag.as_str(), "td" | "th") {
                    continue;
                }
                let mut sub = Renderer {
                    nodes: self.nodes,
                    out: Vec::new(),
                };
                sub.render(*ti);
                let joined = sub.out.concat();
                cells.push(pystr::strip(&nl_runs_to_space(&joined)).to_string());
            }
            grid.push(cells);
        }
        let width = grid.iter().map(Vec::len).max().unwrap_or(0);
        let keep: Vec<usize> = (0..width)
            .filter(|c| grid.iter().any(|r| r.get(*c).is_some_and(|x| !x.is_empty())))
            .collect();
        let mut lines = Vec::new();
        for r in &grid {
            let cells: Vec<&str> = keep
                .iter()
                .map(|c| r.get(*c).map_or("", String::as_str))
                .collect();
            if cells.iter().any(|c| !c.is_empty()) {
                lines.push(pystr::rstrip(&cells.join(" | ")).to_string());
            }
        }
        if keep.len() < 2 {
            return false;
        }
        self.soft_nl();
        self.out.push(lines.join("\n") + "\n");
        true
    }
}

/// `re.sub(r"\s*\n\s*", " ", s)`: every whitespace run that holds a newline becomes one space.
fn nl_runs_to_space(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut run = String::new();
    let flush = |run: &mut String, out: &mut String| {
        if run.contains('\n') {
            out.push(' ');
        } else {
            out.push_str(run);
        }
        run.clear();
    };
    for c in s.chars() {
        if tks_textnorm::is_py_space(c) {
            run.push(c);
        } else {
            flush(&mut run, &mut out);
            out.push(c);
        }
    }
    flush(&mut run, &mut out);
    out
}

// ------------------------------------------------------------------------------------------------ entry point

fn cp1252_byte(c: char) -> Option<u8> {
    const HIGH: [(char, u8); 27] = [
        ('\u{20ac}', 0x80),
        ('\u{201a}', 0x82),
        ('\u{192}', 0x83),
        ('\u{201e}', 0x84),
        ('\u{2026}', 0x85),
        ('\u{2020}', 0x86),
        ('\u{2021}', 0x87),
        ('\u{2c6}', 0x88),
        ('\u{2030}', 0x89),
        ('\u{160}', 0x8a),
        ('\u{2039}', 0x8b),
        ('\u{152}', 0x8c),
        ('\u{17d}', 0x8e),
        ('\u{2018}', 0x91),
        ('\u{2019}', 0x92),
        ('\u{201c}', 0x93),
        ('\u{201d}', 0x94),
        ('\u{2022}', 0x95),
        ('\u{2013}', 0x96),
        ('\u{2014}', 0x97),
        ('\u{2dc}', 0x98),
        ('\u{2122}', 0x99),
        ('\u{161}', 0x9a),
        ('\u{203a}', 0x9b),
        ('\u{153}', 0x9c),
        ('\u{17e}', 0x9e),
        ('\u{178}', 0x9f),
    ];
    let u = u32::from(c);
    if u < 0x80 || (0xa0..=0xff).contains(&u) {
        return u8::try_from(u).ok();
    }
    HIGH.iter().find(|(k, _)| *k == c).map(|(_, b)| *b)
}

/// `fix_mojibake`: `s.encode("cp1252").decode("utf-8")`, else the same through latin-1, else `s`.
#[must_use]
pub fn fix_mojibake(s: &str) -> String {
    let via = |enc: &dyn Fn(char) -> Option<u8>| -> Option<String> {
        let bytes: Vec<u8> = s.chars().map(enc).collect::<Option<_>>()?;
        String::from_utf8(bytes).ok()
    };
    via(&cp1252_byte)
        .or_else(|| via(&|c: char| u8::try_from(u32::from(c)).ok()))
        .unwrap_or_else(|| s.to_string())
}

fn drop_comments(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(a) = rest.find("<!--") {
        let Some(b) = rest[a + 4..].find("-->") else { break };
        out.push_str(&rest[..a]);
        rest = &rest[a + 4 + b + 3..];
    }
    out.push_str(rest);
    out
}

/// `html_to_text.convert(html)`.
#[must_use]
pub fn convert(html: &str) -> String {
    let s = drop_comments(&fix_mojibake(html));
    let mut p = Parser {
        raw: s.chars().collect(),
        cdata_elem: None,
        escapable: true,
        b: Builder::new(),
    };
    p.goahead(false);
    p.goahead(true);
    let mut r = Renderer {
        nodes: &p.b.nodes,
        out: Vec::new(),
    };
    r.render(0);
    let s = r.out.concat();
    let s = collapse_nl_spaces(&s);
    let s = limit_newlines(&s);
    pystr::strip_chars(&s, "\n ").to_string()
}

/// `re.sub(r"\n +", "\n", s)`.
fn collapse_nl_spaces(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut after_nl = false;
    for c in s.chars() {
        if after_nl && c == ' ' {
            continue;
        }
        after_nl = c == '\n';
        out.push(c);
    }
    out
}

/// `re.sub(r"\n{3,}", "\n\n", s)`.
fn limit_newlines(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut run = 0;
    for c in s.chars() {
        if c == '\n' {
            run += 1;
            if run <= 2 {
                out.push(c);
            }
        } else {
            run = 0;
            out.push(c);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_and_tables() {
        assert_eq!(convert("<ul><li>a</li><li>b</li></ul>"), "a\nb");
        assert_eq!(
            convert("<table><tr><th>Name</th><th>Role</th></tr><tr><td>Ann</td><td>Lead</td></tr></table>"),
            "Name | Role\nAnn | Lead"
        );
        assert_eq!(convert("<hr>a<hr>b"), "a\nb");
        assert_eq!(convert("</div></p>text"), "text");
        assert_eq!(unescape("a &amp; b &notit; &#x41;"), "a & b \u{ac}it; A");
    }
}
