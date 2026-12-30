//! `pyrx`: a backtracking regular expression engine with the semantics of Python's `re` module for `str` patterns.
//!
//! Why not the `regex` crate: the pull tooling matches patterns the OWNER writes (`excludes.toml`, the `skip_*_rules` of `pull_sources.json`) in Python syntax
//! (lookahead, lookbehind, backreferences, inline flags), and the reference tools use Python's alternation priority and greedy
//! backtracking. `tks-dates::pyre` covers only the 25 patterns of the date module (no `\d`, no flags beyond `i`), so this is the general
//! engine.
//!
//! Supported: literals, `.`, `[...]` (ranges, negation, `\d \D \s \S \w \W` inside), `^ $ \A \Z \b \B`, groups `( )`, `(?: )`,
//! `(?P<name> )`, `(?P=name)`, backreferences `\1`..`\99`, `(?= ) (?! ) (?<= ) (?<! )` (lookbehind of a fixed width), `(?# )`,
//! inline flags `(?aimsx)` (global) and `(?aimsx-imsx: )` (scoped), the flags `IGNORECASE MULTILINE DOTALL ASCII VERBOSE`,
//! `* + ? {m} {m,} {,n} {m,n}` with a lazy `?`; a `{` that does not open a valid repeat is a literal, as in `sre_parse`.
//! Escapes: `\a \f \n \r \t \v \\ \xHH \uHHHH \UHHHHHHHH`, octal `\0..`, `\ooo`; an unknown ASCII letter escape is an error.
//! Matching runs on `&[char]`: every offset is a code point index. Empty matches in [`Regex::sub`] / [`Regex::find_iter`] follow
//! Python 3.7+ (an empty match right after a match is allowed, but never two matches at the same position).

use tks_textnorm::{is_alnum, is_py_space};
use unicode_general_category::{GeneralCategory, get_general_category};

/// `re.IGNORECASE`.
pub const I: u8 = 1;
/// `re.MULTILINE`.
pub const M: u8 = 2;
/// `re.DOTALL`.
pub const S: u8 = 4;
/// `re.ASCII`.
pub const A: u8 = 8;
/// `re.VERBOSE`.
pub const X: u8 = 16;

#[derive(Debug, Clone)]
enum Item {
    Range(char, char),
    Digit(bool),
    Word(bool),
    Space(bool),
}

#[derive(Debug, Clone)]
struct Set {
    neg: bool,
    items: Vec<Item>,
    ascii: bool,
    icase: bool,
}

#[derive(Debug, Clone)]
enum Node {
    Empty,
    Char(char, bool),
    Any(bool),
    Set(Set),
    Bol(bool),
    Eol(bool),
    StartText,
    EndText,
    WordB(bool, bool),
    Group(Box<Node>, usize),
    Cat(Vec<Node>),
    Alt(Vec<Node>),
    Rep {
        node: Box<Node>,
        min: usize,
        max: usize,
        greedy: bool,
    },
    Look {
        behind: bool,
        neg: bool,
        node: Box<Node>,
        width: usize,
    },
    Backref(usize, bool),
}

/// Capture spans of one match (index 0 = the whole match), in code points.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Caps(Vec<Option<(usize, usize)>>);

impl Caps {
    /// The span of group `i`, `None` when it did not take part in the match.
    #[must_use]
    pub fn span(&self, i: usize) -> Option<(usize, usize)> {
        self.0.get(i).copied().flatten()
    }

    #[must_use]
    pub fn start(&self) -> usize {
        self.span(0).map_or(0, |s| s.0)
    }

    #[must_use]
    pub fn end(&self) -> usize {
        self.span(0).map_or(0, |s| s.1)
    }

    /// The text of group `i` in `t`.
    #[must_use]
    pub fn text(&self, t: &[char], i: usize) -> Option<String> {
        self.span(i).map(|(a, b)| t[a..b].iter().collect())
    }
}

/// A compiled pattern.
#[derive(Debug, Clone)]
pub struct Regex {
    root: Node,
    ngroups: usize,
    names: Vec<(String, usize)>,
    first: Option<char>,
}

type PResult<T> = Result<T, String>;

struct Parser<'a> {
    s: &'a [char],
    i: usize,
    flags: u8,
    groups: usize,
    names: Vec<(String, usize)>,
    open: Vec<usize>,
    global_seen: u8,
}

fn flag_of(c: char) -> Option<u8> {
    match c {
        'i' => Some(I),
        'm' => Some(M),
        's' => Some(S),
        'a' => Some(A),
        'x' => Some(X),
        'u' | 'L' => Some(0),
        _ => None,
    }
}

impl Parser<'_> {
    fn peek(&self) -> Option<char> {
        self.s.get(self.i).copied()
    }

    fn eat(&mut self, c: char) -> bool {
        if self.peek() == Some(c) {
            self.i += 1;
            true
        } else {
            false
        }
    }

    fn skip_verbose(&mut self) {
        if self.flags & X == 0 {
            return;
        }
        loop {
            match self.peek() {
                Some(' ' | '\t' | '\n' | '\r' | '\u{b}' | '\u{c}') => self.i += 1,
                Some('#') => {
                    while let Some(c) = self.peek() {
                        self.i += 1;
                        if c == '\n' {
                            break;
                        }
                    }
                }
                _ => return,
            }
        }
    }

    fn alt(&mut self) -> PResult<Node> {
        let mut branches = vec![self.seq()?];
        while self.eat('|') {
            branches.push(self.seq()?);
        }
        Ok(if branches.len() == 1 {
            branches.remove(0)
        } else {
            Node::Alt(branches)
        })
    }

    fn seq(&mut self) -> PResult<Node> {
        let mut items: Vec<Node> = Vec::new();
        loop {
            self.skip_verbose();
            match self.peek() {
                None | Some('|' | ')') => break,
                _ => {}
            }
            let Some(atom) = self.atom()? else { continue };
            let q = self.quantified(atom)?;
            items.push(q);
        }
        Ok(match items.len() {
            0 => Node::Empty,
            1 => items.remove(0),
            _ => Node::Cat(items),
        })
    }

    fn number(&mut self) -> Option<usize> {
        let start = self.i;
        while self.peek().is_some_and(|c| c.is_ascii_digit()) {
            self.i += 1;
        }
        if start == self.i {
            None
        } else {
            self.s[start..self.i].iter().collect::<String>().parse().ok()
        }
    }

    fn quantified(&mut self, atom: Node) -> PResult<Node> {
        self.skip_verbose();
        let save = self.i;
        let (min, max) = match self.peek() {
            Some('*') => {
                self.i += 1;
                (0, usize::MAX)
            }
            Some('+') => {
                self.i += 1;
                (1, usize::MAX)
            }
            Some('?') => {
                self.i += 1;
                (0, 1)
            }
            Some('{') => {
                self.i += 1;
                if self.peek() == Some('}') {
                    self.i = save;
                    return Ok(atom);
                }
                let lo = self.number();
                let hi = if self.eat(',') { self.number() } else { lo };
                if !self.eat('}') {
                    self.i = save;
                    return Ok(atom);
                }
                let (lo, hi) = (lo.unwrap_or(0), hi.unwrap_or(usize::MAX));
                if hi < lo {
                    return Err("min repeat greater than max repeat".into());
                }
                (lo, hi)
            }
            _ => return Ok(atom),
        };
        if matches!(
            atom,
            Node::Empty | Node::Bol(_) | Node::Eol(_) | Node::StartText | Node::EndText | Node::WordB(..)
        ) {
            return Err("nothing to repeat".into());
        }
        if matches!(atom, Node::Rep { .. }) {
            return Err("multiple repeat".into());
        }
        let greedy = !self.eat('?');
        self.skip_verbose();
        if matches!(self.peek(), Some('*' | '+' | '?')) {
            return Err("multiple repeat".into());
        }
        Ok(Node::Rep {
            node: Box::new(atom),
            min,
            max,
            greedy,
        })
    }

    fn icase(&self) -> bool {
        self.flags & I != 0
    }

    /// One atom; `None` for something that matches nothing and is not an item (a comment, a global flag group).
    fn atom(&mut self) -> PResult<Option<Node>> {
        let c = self.peek().ok_or("unexpected end of pattern")?;
        self.i += 1;
        Ok(Some(match c {
            '(' => return self.group(),
            '[' => self.class()?,
            '\\' => self.escape()?,
            '.' => Node::Any(self.flags & S != 0),
            '^' => Node::Bol(self.flags & M != 0),
            '$' => Node::Eol(self.flags & M != 0),
            '*' | '+' | '?' => return Err("nothing to repeat".into()),
            c => Node::Char(c, self.icase()),
        }))
    }

    fn group(&mut self) -> PResult<Option<Node>> {
        if !self.eat('?') {
            self.groups += 1;
            let idx = self.groups;
            self.open.push(idx);
            let inner = self.alt()?;
            self.open.pop();
            return self.close(Node::Group(Box::new(inner), idx)).map(Some);
        }
        match self.peek() {
            Some(':') => {
                self.i += 1;
                let n = self.alt()?;
                self.close(n).map(Some)
            }
            Some('#') => {
                while let Some(c) = self.peek() {
                    self.i += 1;
                    if c == ')' {
                        return Ok(None);
                    }
                }
                Err("missing ), unterminated comment".into())
            }
            Some('P') => {
                self.i += 1;
                if self.eat('<') {
                    let name = self.name('>')?;
                    if self.names.iter().any(|(n, _)| *n == name) {
                        return Err(format!("redefinition of group name {name:?}"));
                    }
                    self.groups += 1;
                    let idx = self.groups;
                    self.names.push((name, idx));
                    self.open.push(idx);
                    let inner = self.alt()?;
                    self.open.pop();
                    self.close(Node::Group(Box::new(inner), idx)).map(Some)
                } else if self.eat('=') {
                    let name = self.name(')')?;
                    let idx = self
                        .names
                        .iter()
                        .find(|(n, _)| *n == name)
                        .map(|(_, i)| *i)
                        .ok_or_else(|| format!("unknown group name {name:?}"))?;
                    if self.open.contains(&idx) {
                        return Err("cannot refer to an open group".into());
                    }
                    Ok(Some(Node::Backref(idx, self.icase())))
                } else {
                    Err("unknown extension ?P".into())
                }
            }
            Some('=' | '!') => {
                let neg = self.peek() == Some('!');
                self.i += 1;
                let inner = self.alt()?;
                self.close(Node::Look {
                    behind: false,
                    neg,
                    node: Box::new(inner),
                    width: 0,
                })
                .map(Some)
            }
            Some('<') => {
                self.i += 1;
                let neg = match self.peek() {
                    Some('=') => false,
                    Some('!') => true,
                    _ => return Err("unknown extension ?<".into()),
                };
                self.i += 1;
                let inner = self.alt()?;
                let width = fixed_width(&inner).ok_or("look-behind requires fixed-width pattern")?;
                self.close(Node::Look {
                    behind: true,
                    neg,
                    node: Box::new(inner),
                    width,
                })
                .map(Some)
            }
            Some(c) if flag_of(c).is_some() || c == '-' => self.flag_group(),
            _ => Err("unknown extension".into()),
        }
    }

    fn flag_group(&mut self) -> PResult<Option<Node>> {
        let mut on = 0u8;
        while let Some(f) = self.peek().and_then(flag_of) {
            on |= f;
            self.i += 1;
        }
        let mut off = 0u8;
        if self.eat('-') {
            while let Some(f) = self.peek().and_then(flag_of) {
                off |= f;
                self.i += 1;
            }
            if off == 0 {
                return Err("missing flag".into());
            }
        }
        if self.eat(')') {
            if off != 0 {
                return Err("missing :".into());
            }
            self.global_seen |= on;
            return Ok(None);
        }
        if !self.eat(':') {
            return Err("missing -, : or )".into());
        }
        let saved = self.flags;
        self.flags = (self.flags | on) & !off;
        let inner = self.alt();
        self.flags = saved;
        let inner = inner?;
        self.close(inner).map(Some)
    }

    fn name(&mut self, term: char) -> PResult<String> {
        let mut name = String::new();
        loop {
            let c = self.peek().ok_or("missing group name terminator")?;
            self.i += 1;
            if c == term {
                break;
            }
            name.push(c);
        }
        let mut chars = name.chars();
        let ok = chars.next().is_some_and(|c| c == '_' || c.is_alphabetic())
            && chars.all(|c| c == '_' || is_alnum(c));
        if !ok {
            return Err(format!("bad character in group name {name:?}"));
        }
        Ok(name)
    }

    fn close(&mut self, n: Node) -> PResult<Node> {
        if self.eat(')') {
            Ok(n)
        } else {
            Err("missing ), unterminated subpattern".into())
        }
    }

    fn hex(&mut self, n: usize) -> PResult<char> {
        let digits: String = self
            .s
            .get(self.i..self.i + n)
            .ok_or("incomplete escape")?
            .iter()
            .collect();
        if !digits.chars().all(|c| c.is_ascii_hexdigit()) {
            return Err("incomplete escape".into());
        }
        self.i += n;
        u32::from_str_radix(&digits, 16)
            .ok()
            .and_then(char::from_u32)
            .ok_or_else(|| "bad escape".to_string())
    }

    fn octal(&mut self, first: u32) -> PResult<char> {
        let mut v = first;
        for _ in 0..2 {
            match self.peek().and_then(|c| c.to_digit(8)) {
                Some(d) => {
                    v = v * 8 + d;
                    self.i += 1;
                }
                None => break,
            }
        }
        if v > 0o377 {
            return Err("octal escape value outside of range 0-0o377".into());
        }
        char::from_u32(v).ok_or_else(|| "bad escape".to_string())
    }

    /// A one-character escape (after the backslash): shared by sets and atoms.
    fn char_escape(&mut self, e: char) -> PResult<char> {
        match e {
            'a' => Ok('\u{7}'),
            'f' => Ok('\u{c}'),
            'n' => Ok('\n'),
            'r' => Ok('\r'),
            't' => Ok('\t'),
            'v' => Ok('\u{b}'),
            'x' => self.hex(2),
            'u' => self.hex(4),
            'U' => self.hex(8),
            '0' => self.octal(0),
            e if e.is_ascii_alphanumeric() => Err(format!("bad escape \\{e}")),
            e => Ok(e),
        }
    }

    fn escape(&mut self) -> PResult<Node> {
        let e = self.peek().ok_or("bad escape (end of pattern)")?;
        self.i += 1;
        let ascii = self.flags & A != 0;
        let set = |item: Item| {
            Node::Set(Set {
                neg: false,
                items: vec![item],
                ascii,
                icase: false,
            })
        };
        Ok(match e {
            'A' => Node::StartText,
            'Z' => Node::EndText,
            'b' => Node::WordB(false, ascii),
            'B' => Node::WordB(true, ascii),
            'd' => set(Item::Digit(false)),
            'D' => set(Item::Digit(true)),
            's' => set(Item::Space(false)),
            'S' => set(Item::Space(true)),
            'w' => set(Item::Word(false)),
            'W' => set(Item::Word(true)),
            '1'..='9' => {
                // three octal digits are an octal escape, else a group number (one or two digits)
                let d2 = self.peek();
                let d3 = self.s.get(self.i + 1).copied();
                if e <= '7'
                    && d2.is_some_and(|c| ('0'..='7').contains(&c))
                    && d3.is_some_and(|c| ('0'..='7').contains(&c))
                {
                    return Ok(Node::Char(self.octal(e.to_digit(8).unwrap_or(0))?, self.icase()));
                }
                let mut n = e.to_digit(10).unwrap_or(0) as usize;
                if let Some(d) = d2.and_then(|c| c.to_digit(10)) {
                    n = n * 10 + d as usize;
                    self.i += 1;
                }
                if n > self.groups {
                    return Err(format!("invalid group reference {n}"));
                }
                if self.open.contains(&n) {
                    return Err("cannot refer to an open group".into());
                }
                Node::Backref(n, self.icase())
            }
            e => Node::Char(self.char_escape(e)?, self.icase()),
        })
    }

    fn class(&mut self) -> PResult<Node> {
        let neg = self.eat('^');
        let mut items = Vec::new();
        let start = self.i;
        loop {
            let c = self.peek().ok_or("unterminated character set")?;
            self.i += 1;
            if c == ']' && self.i - 1 > start {
                break;
            }
            let lo = if c == '\\' {
                let e = self.peek().ok_or("unterminated character set")?;
                self.i += 1;
                match e {
                    'd' | 'D' | 's' | 'S' | 'w' | 'W' => {
                        let n = e.is_ascii_uppercase();
                        items.push(match e.to_ascii_lowercase() {
                            'd' => Item::Digit(n),
                            's' => Item::Space(n),
                            _ => Item::Word(n),
                        });
                        if self.peek() == Some('-') && self.s.get(self.i + 1).is_some_and(|n| *n != ']') {
                            return Err("bad character range".into());
                        }
                        continue;
                    }
                    'b' => '\u{8}',
                    '1'..='7' => self.octal(e.to_digit(8).unwrap_or(0))?,
                    e => self.char_escape(e)?,
                }
            } else {
                c
            };
            if self.peek() == Some('-') && self.s.get(self.i + 1).is_some_and(|n| *n != ']') {
                self.i += 1;
                let h = self.peek().ok_or("unterminated character set")?;
                self.i += 1;
                let hi = if h == '\\' {
                    let e = self.peek().ok_or("unterminated character set")?;
                    self.i += 1;
                    match e {
                        'd' | 'D' | 's' | 'S' | 'w' | 'W' => return Err("bad character range".into()),
                        'b' => '\u{8}',
                        '1'..='7' => self.octal(e.to_digit(8).unwrap_or(0))?,
                        e => self.char_escape(e)?,
                    }
                } else {
                    h
                };
                if hi < lo {
                    return Err("bad character range".into());
                }
                items.push(Item::Range(lo, hi));
            } else {
                items.push(Item::Range(lo, lo));
            }
        }
        Ok(Node::Set(Set {
            neg,
            items,
            ascii: self.flags & A != 0,
            icase: self.icase(),
        }))
    }
}

fn fixed_width(n: &Node) -> Option<usize> {
    match n {
        Node::Empty
        | Node::Bol(_)
        | Node::Eol(_)
        | Node::StartText
        | Node::EndText
        | Node::WordB(..)
        | Node::Look { .. } => Some(0),
        Node::Char(..) | Node::Any(_) | Node::Set(_) => Some(1),
        Node::Group(n, _) => fixed_width(n),
        Node::Cat(v) => v.iter().map(fixed_width).sum(),
        Node::Alt(v) => {
            let w = fixed_width(&v[0])?;
            v.iter().all(|b| fixed_width(b) == Some(w)).then_some(w)
        }
        Node::Rep { node, min, max, .. } => {
            (min == max).then(|| fixed_width(node).map(|w| w * min)).flatten()
        }
        Node::Backref(..) => None,
    }
}

// ------------------------------------------------------------------------------------------------ character predicates

/// Python's `str.isdecimal` (category Nd).
#[must_use]
pub fn is_decimal(c: char) -> bool {
    get_general_category(c) == GeneralCategory::DecimalNumber
}

/// Python's `\w` for `str`.
#[must_use]
pub fn is_word(c: char, ascii: bool) -> bool {
    if ascii {
        c.is_ascii_alphanumeric() || c == '_'
    } else {
        c == '_' || is_alnum(c)
    }
}

fn lower1(c: char) -> char {
    let mut l = c.to_lowercase();
    match (l.next(), l.next()) {
        (Some(x), None) => x,
        _ => c,
    }
}

fn upper1(c: char) -> char {
    let mut u = c.to_uppercase();
    match (u.next(), u.next()) {
        (Some(x), None) => x,
        _ => c,
    }
}

fn eq_icase(a: char, b: char) -> bool {
    a == b || lower1(a) == lower1(b) || upper1(a) == upper1(b)
}

impl Set {
    fn raw(&self, c: char) -> bool {
        self.items.iter().any(|it| match *it {
            Item::Range(lo, hi) => lo <= c && c <= hi,
            Item::Digit(n) => {
                n != if self.ascii {
                    c.is_ascii_digit()
                } else {
                    is_decimal(c)
                }
            }
            Item::Word(n) => n != is_word(c, self.ascii),
            Item::Space(n) => {
                n != if self.ascii {
                    matches!(c, ' ' | '\t' | '\n' | '\r' | '\u{b}' | '\u{c}')
                } else {
                    is_py_space(c)
                }
            }
        })
    }

    fn matches(&self, c: char) -> bool {
        let hit = self.raw(c) || (self.icase && (self.raw(lower1(c)) || self.raw(upper1(c))));
        hit != self.neg
    }
}

// ------------------------------------------------------------------------------------------------ matcher

type K<'k> = &'k mut dyn FnMut(usize, &mut Caps) -> bool;

struct Ctx<'t> {
    t: &'t [char],
}

impl Ctx<'_> {
    fn one(&self, n: &Node, i: usize) -> bool {
        let Some(&c) = self.t.get(i) else { return false };
        match n {
            Node::Char(x, ic) => {
                if *ic {
                    eq_icase(*x, c)
                } else {
                    *x == c
                }
            }
            Node::Any(dotall) => *dotall || c != '\n',
            Node::Set(s) => s.matches(c),
            _ => false,
        }
    }

    fn is_word_at(&self, i: usize, ascii: bool) -> bool {
        self.t.get(i).is_some_and(|c| is_word(*c, ascii))
    }

    #[allow(clippy::too_many_lines)]
    fn m(&self, n: &Node, i: usize, caps: &mut Caps, k: K<'_>) -> bool {
        let len = self.t.len();
        match n {
            Node::Empty => k(i, caps),
            Node::Char(..) | Node::Any(_) | Node::Set(_) => self.one(n, i) && k(i + 1, caps),
            Node::Bol(multi) => (i == 0 || (*multi && self.t[i - 1] == '\n')) && k(i, caps),
            Node::Eol(multi) => {
                let ok = i == len || (self.t[i] == '\n' && (*multi || i + 1 == len));
                ok && k(i, caps)
            }
            Node::StartText => i == 0 && k(i, caps),
            Node::EndText => i == len && k(i, caps),
            Node::WordB(neg, ascii) => {
                let before = i > 0 && self.is_word_at(i - 1, *ascii);
                let after = self.is_word_at(i, *ascii);
                ((before != after) != *neg) && k(i, caps)
            }
            Node::Group(inner, idx) => {
                let idx = *idx;
                self.m(inner, i, caps, &mut |j, c: &mut Caps| {
                    let prev = c.0[idx];
                    c.0[idx] = Some((i, j));
                    if k(j, c) {
                        true
                    } else {
                        c.0[idx] = prev;
                        false
                    }
                })
            }
            Node::Cat(v) => self.cat(v, 0, i, caps, k),
            Node::Alt(v) => {
                for b in v {
                    let saved = caps.clone();
                    if self.m(b, i, caps, k) {
                        return true;
                    }
                    *caps = saved;
                }
                false
            }
            Node::Rep {
                node,
                min,
                max,
                greedy,
            } => {
                if matches!(**node, Node::Char(..) | Node::Any(_) | Node::Set(_)) {
                    let mut n = 0;
                    while n < *max && self.one(node, i + n) {
                        n += 1;
                    }
                    if n < *min {
                        return false;
                    }
                    if *greedy {
                        let mut c = n;
                        loop {
                            if k(i + c, caps) {
                                return true;
                            }
                            if c == *min {
                                return false;
                            }
                            c -= 1;
                        }
                    }
                    for c in *min..=n {
                        if k(i + c, caps) {
                            return true;
                        }
                    }
                    return false;
                }
                self.rep(node, *min, *max, *greedy, 0, i, caps, k)
            }
            Node::Look {
                behind,
                neg,
                node,
                width,
            } => {
                let mut c2 = caps.clone();
                let hit = if *behind {
                    i >= *width && {
                        let start = i - width;
                        self.m(node, start, &mut c2, &mut |j, _| j == i)
                    }
                } else {
                    self.m(node, i, &mut c2, &mut |_, _| true)
                };
                if *neg {
                    !hit && k(i, caps)
                } else if hit {
                    let saved = std::mem::replace(caps, c2);
                    if k(i, caps) {
                        true
                    } else {
                        *caps = saved;
                        false
                    }
                } else {
                    false
                }
            }
            Node::Backref(g, ic) => {
                let Some((a, b)) = caps.span(*g) else { return false };
                let w = b - a;
                if i + w > len {
                    return false;
                }
                let ok = (0..w).all(|d| {
                    let (x, y) = (self.t[a + d], self.t[i + d]);
                    if *ic { eq_icase(x, y) } else { x == y }
                });
                ok && k(i + w, caps)
            }
        }
    }

    fn cat(&self, v: &[Node], idx: usize, i: usize, caps: &mut Caps, k: K<'_>) -> bool {
        if idx == v.len() {
            return k(i, caps);
        }
        self.m(&v[idx], i, caps, &mut |j, c: &mut Caps| {
            self.cat(v, idx + 1, j, c, k)
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn rep(
        &self,
        node: &Node,
        min: usize,
        max: usize,
        greedy: bool,
        count: usize,
        i: usize,
        caps: &mut Caps,
        k: K<'_>,
    ) -> bool {
        if greedy {
            if count < max {
                let saved = caps.clone();
                let hit = self.m(node, i, caps, &mut |j, c: &mut Caps| {
                    if j == i && count >= min {
                        return false;
                    }
                    self.rep(node, min, max, greedy, count + 1, j, c, k)
                });
                if hit {
                    return true;
                }
                *caps = saved;
            }
            return count >= min && k(i, caps);
        }
        if count >= min && k(i, caps) {
            return true;
        }
        if count < max {
            return self.m(node, i, caps, &mut |j, c: &mut Caps| {
                if j == i && count >= min {
                    return false;
                }
                self.rep(node, min, max, greedy, count + 1, j, c, k)
            });
        }
        false
    }
}

impl Regex {
    /// Compile `pattern` (Python syntax) with the flags `flags` (a mask of [`I`], [`M`], [`S`], [`A`], [`X`]).
    pub fn new(pattern: &str, flags: u8) -> Result<Self, String> {
        let chars: Vec<char> = pattern.chars().collect();
        let mut flags = flags;
        // a global flag group anywhere applies to the whole pattern (Python 3.9: a DeprecationWarning, not an error)
        for _ in 0..3 {
            let mut p = Parser {
                s: &chars,
                i: 0,
                flags,
                groups: 0,
                names: Vec::new(),
                open: Vec::new(),
                global_seen: 0,
            };
            let root = p.alt()?;
            if p.i != chars.len() {
                return Err("unbalanced parenthesis".into());
            }
            if p.global_seen & !flags != 0 {
                flags |= p.global_seen;
                continue;
            }
            let first = first_char(&root);
            return Ok(Self {
                root,
                ngroups: p.groups,
                names: p.names,
                first,
            });
        }
        Err("flags did not settle".into())
    }

    /// Compile a pattern the tool itself owns (a constant); `None` cannot happen for the constants of this crate (unit tested).
    #[must_use]
    pub fn constant(pattern: &str, flags: u8) -> Self {
        Self::new(pattern, flags).unwrap_or_else(|_| Self {
            root: Node::Set(Set {
                neg: false,
                items: vec![],
                ascii: false,
                icase: false,
            }),
            ngroups: 0,
            names: Vec::new(),
            first: None,
        })
    }

    #[must_use]
    pub fn groups(&self) -> usize {
        self.ngroups
    }

    /// The index of `(?P<name>...)`.
    #[must_use]
    pub fn group_index(&self, name: &str) -> Option<usize> {
        self.names.iter().find(|(n, _)| n == name).map(|(_, i)| *i)
    }

    fn at(&self, t: &[char], start: usize, reject_empty_at: Option<usize>, full: bool) -> Option<Caps> {
        let mut caps = Caps(vec![None; self.ngroups + 1]);
        let mut found: Option<Caps> = None;
        let ctx = Ctx { t };
        let len = t.len();
        let hit = ctx.m(&self.root, start, &mut caps, &mut |j, c: &mut Caps| {
            if reject_empty_at == Some(start) && j == start {
                return false;
            }
            if full && j != len {
                return false;
            }
            let mut c2 = c.clone();
            c2.0[0] = Some((start, j));
            found = Some(c2);
            true
        });
        if hit { found } else { None }
    }

    /// `pattern.search(t, from)`.
    #[must_use]
    pub fn search_from(&self, t: &[char], from: usize) -> Option<Caps> {
        self.search_inner(t, from, None)
    }

    fn search_inner(&self, t: &[char], from: usize, reject_empty_at: Option<usize>) -> Option<Caps> {
        let mut s = from;
        while s <= t.len() {
            if let Some(f) = self.first {
                s += t[s..].iter().position(|c| *c == f)?;
            }
            if let Some(c) = self.at(t, s, reject_empty_at, false) {
                return Some(c);
            }
            s += 1;
        }
        None
    }

    /// `pattern.search(t)`.
    #[must_use]
    pub fn search(&self, t: &[char]) -> Option<Caps> {
        self.search_from(t, 0)
    }

    /// `pattern.search(s)` on a `&str`.
    #[must_use]
    pub fn is_match(&self, s: &str) -> bool {
        let t: Vec<char> = s.chars().collect();
        self.search(&t).is_some()
    }

    /// `pattern.match(t, pos)`: anchored at `pos`.
    #[must_use]
    pub fn match_at(&self, t: &[char], pos: usize) -> Option<Caps> {
        if pos > t.len() {
            return None;
        }
        self.at(t, pos, None, false)
    }

    /// `pattern.fullmatch(t)`.
    #[must_use]
    pub fn fullmatch(&self, t: &[char]) -> Option<Caps> {
        self.at(t, 0, None, true)
    }

    /// `pattern.fullmatch(s)` on a `&str`.
    #[must_use]
    pub fn full(&self, s: &str) -> bool {
        let t: Vec<char> = s.chars().collect();
        self.fullmatch(&t).is_some()
    }

    /// `pattern.finditer(t)`.
    #[must_use]
    pub fn find_iter(&self, t: &[char]) -> Vec<Caps> {
        let mut out = Vec::new();
        let mut pos = 0;
        let mut must_advance = false;
        while pos <= t.len() {
            let Some(c) = self.search_inner(t, pos, must_advance.then_some(pos)) else {
                break;
            };
            let (s, e) = (c.start(), c.end());
            must_advance = s == e;
            pos = e;
            out.push(c);
        }
        out
    }

    /// `pattern.sub(repl, s)` with a function of the match.
    pub fn sub_with(&self, s: &str, mut repl: impl FnMut(&[char], &Caps) -> String) -> String {
        let t: Vec<char> = s.chars().collect();
        let mut out = String::with_capacity(s.len());
        let mut last = 0;
        for c in self.find_iter(&t) {
            out.extend(&t[last..c.start()]);
            out.push_str(&repl(&t, &c));
            last = c.end();
        }
        out.extend(&t[last..]);
        out
    }

    /// `pattern.sub(literal, s)` (the replacement has no group references).
    #[must_use]
    pub fn sub(&self, s: &str, literal: &str) -> String {
        self.sub_with(s, |_, _| literal.to_string())
    }
}

/// The first character every match must start with, when the pattern begins with a case-sensitive literal (a search shortcut).
fn first_char(n: &Node) -> Option<char> {
    match n {
        Node::Char(c, false) => Some(*c),
        Node::Cat(v) => v.first().and_then(first_char),
        Node::Group(inner, _) => first_char(inner),
        Node::Rep { node, min, .. } if *min >= 1 => first_char(node),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn find(p: &str, f: u8, s: &str) -> Option<(usize, usize)> {
        let t: Vec<char> = s.chars().collect();
        Regex::new(p, f).ok()?.search(&t).map(|c| (c.start(), c.end()))
    }

    #[test]
    fn basics() {
        assert_eq!(find(r"\bPIP\b", 0, "a PIP b"), Some((2, 5)));
        assert_eq!(find(r"\bPIP\b", 0, "a pip b"), None);
        assert_eq!(find(r"\bPIP\b", I, "a pip b"), Some((2, 5)));
        assert_eq!(
            find(r"(?i)\bpassword\s*[:=]\s*\S{4,}", 0, "PASSWORD: hunter2"),
            Some((0, 17))
        );
        assert_eq!(
            find(r"\b(AKIA|ASIA)[0-9A-Z]{16}\b", 0, "x AKIAABCDEFGHIJKLMNOP y"),
            Some((2, 22))
        );
        assert_eq!(
            find(r"(?<![A-Za-z0-9])t-1(?![A-Za-z0-9])", 0, "see t-1."),
            Some((4, 7))
        );
        assert_eq!(find(r"(?<![A-Za-z0-9])t-1(?![A-Za-z0-9])", 0, "see xt-1."), None);
        assert_eq!(find(r"a{", 0, "a{"), Some((0, 2)));
        assert_eq!(find(r"x{,2}y", 0, "xxy"), Some((0, 3)));
        assert_eq!(find(r"(a)\1", 0, "xaa"), Some((1, 3)));
        assert_eq!(find(r"^b", M, "a\nb"), Some((2, 3)));
        assert_eq!(find(r"a$", 0, "a\n"), Some((0, 1)));
        assert!(Regex::new("(unclosed", 0).is_err());
        assert!(Regex::new("(", 0).is_err());
        assert!(Regex::new(r"\q", 0).is_err());
        assert!(Regex::new("*a", 0).is_err());
    }

    #[test]
    fn sub_empty_matches_like_python() {
        let r = Regex::new("x*", 0).unwrap_or_else(|_| Regex::constant("", 0));
        assert_eq!(r.sub("abxd", "-"), "-a-b--d-");
    }

    #[test]
    fn verbose_and_lookbehind() {
        let r = Regex::new("a  # comment\n b", X).unwrap_or_else(|_| Regex::constant("", 0));
        assert!(r.is_match("ab"));
        assert!(Regex::new("(?<=a+)b", 0).is_err());
    }
}
