//! A small backtracking regex engine with the semantics of Python's `re` for the 25 patterns of `tks/dates.py`.
//!
//! Why not the `regex` crate: the reference patterns use lookbehind and lookahead (`docs/archive/RUST_PLAN.md` section 2.2) and rely on
//! Python's alternation priority, greedy backtracking, `\w` / `\s` / `\b` for `str` (Unicode alphanumerics and
//! `str.isspace`), `$` matching before a final newline and `re.I` folding (`lower()` plus the equivalence classes of
//! `sre_compile._equivalences`: `i`/`ı`, `s`/`ſ`, `µ`/`μ`, ...). The engine is a classic backtracking VM: the pattern text is
//! Python syntax and is copied from the reference, so a transcription error is a diff of two strings.
//!
//! Supported syntax (everything the reference uses): literals, `.`, `[...]` with ranges and `\s \S \w \W \d \D`, `\b \B`, `^`, `$`,
//! `( )`, `(?: )`, `(?! )`, `(?= )`, `(?<! )`, `(?<= )` (lookbehind of a fixed width), `|`, `* + ? {m} {m,n} {m,}` with an optional
//! lazy `?`. Matching works on `&[char]` and every offset is a code point index.

use tks_textnorm::{is_alnum, is_py_space};

/// Python's `\w` for `str`: alphanumeric or underscore.
#[must_use]
pub fn is_word(c: char) -> bool {
    c == '_' || is_alnum(c)
}

/// The four code points that Python's `re.I` folds onto ASCII letters (`i` with U+0130 / U+0131, `s` with U+017F, `k` with U+212A).
/// The reference (`tks/dates.py`, `_Rx`, D40) swaps them for letters that fold with nothing before it matches, so in every `re.I`
/// pattern of the date module they are ordinary non-ASCII letters: ASCII-only case folding. The engine does the same by giving
/// them no case mapping and no equivalence class.
#[must_use]
pub fn is_fold_guarded(c: char) -> bool {
    matches!(c, '\u{130}' | '\u{131}' | '\u{17f}' | '\u{212a}')
}

/// `sre_lower_unicode`: the first code point of the lowercase mapping (the four guarded code points keep themselves).
#[must_use]
pub fn lower1(c: char) -> char {
    lower_m(c, false)
}

/// [`lower1`] under the folding of plain Python `re.I` (`py`: the four guarded code points fold like every other letter).
fn lower_m(c: char, py: bool) -> char {
    if c.is_ascii() {
        return c.to_ascii_lowercase(); // `char::to_lowercase` of an ASCII letter, without the iterator (no guarded code point is ASCII)
    }
    if !py && is_fold_guarded(c) {
        return c;
    }
    c.to_lowercase().next().unwrap_or(c)
}

fn upper_m(c: char, py: bool) -> char {
    if !py && is_fold_guarded(c) {
        return c;
    }
    c.to_uppercase().next().unwrap_or(c)
}

/// `_sre.unicode_iscased`.
fn is_cased(c: char, py: bool) -> bool {
    lower_m(c, py) != c || upper_m(c, py) != c
}

/// `sre_compile._equivalences`: code points that `re.I` treats as one letter although `lower()` does not unify them.
const EQUIV: &[&[char]] = &[
    &['\u{b5}', '\u{3bc}'],
    &['\u{345}', '\u{3b9}', '\u{1fbe}'],
    &['\u{390}', '\u{1fd3}'],
    &['\u{3b0}', '\u{1fe3}'],
    &['\u{3b2}', '\u{3d0}'],
    &['\u{3b5}', '\u{3f5}'],
    &['\u{3b8}', '\u{3d1}'],
    &['\u{3ba}', '\u{3f0}'],
    &['\u{3c0}', '\u{3d6}'],
    &['\u{3c1}', '\u{3f1}'],
    &['\u{3c2}', '\u{3c3}'],
    &['\u{3c6}', '\u{3d5}'],
    &['\u{1e61}', '\u{1e9b}'],
    &['\u{fb05}', '\u{fb06}'],
];

/// The two groups of `sre_compile._equivalences` that the dates module's `_Rx` guard removes (D40): `i` / `\u{131}` and `s` / `\u{17f}`.
const EQUIV_PY: &[&[char]] = &[&['i', '\u{131}'], &['s', '\u{17f}']];

fn equiv_group(c: char, py: bool) -> &'static [char] {
    if py && let Some(g) = EQUIV_PY.iter().find(|g| g.contains(&c)) {
        return g;
    }
    EQUIV.iter().find(|g| g.contains(&c)).map_or(&[], |g| *g)
}

/// A literal compiled under `re.I`: the pattern character lowered; an input matches when its lowercase equals it or sits in its
/// equivalence class.
#[must_use]
pub fn lit_icase(lo: char, ch: char) -> bool {
    lit_icase_m(lo, ch, false)
}

/// [`lit_icase`] under the folding of plain Python `re.I` (the guarded code points fold too): what a data-built `re.I` pattern does.
#[must_use]
pub fn lit_icase_py(lo: char, ch: char) -> bool {
    lit_icase_m(lo, ch, true)
}

/// The class of a character under plain Python `re.I`: two characters match each other as literals exactly when their keys are equal
/// (the lowercase, mapped to the first member of its `sre_compile._equivalences` group). For matchers that compare many characters.
#[must_use]
pub fn fold_key_py(c: char) -> char {
    if c.is_ascii() {
        return c.to_ascii_lowercase();
    }
    let l = lower_m(c, true);
    equiv_group(l, true).first().copied().unwrap_or(l)
}

/// [`lower1`] under the folding of plain Python `re.I`.
#[must_use]
pub fn lower1_py(c: char) -> char {
    lower_m(c, true)
}

fn lit_icase_m(lo: char, ch: char, py: bool) -> bool {
    let l = lower_m(ch, py);
    l == lo || equiv_group(lo, py).contains(&l)
}

#[derive(Debug, Clone)]
enum Item {
    Range(char, char),
    Space,
    NotSpace,
    Word,
    NotWord,
    Digit,
    NotDigit,
}

/// Python's `\d` for `str`: Unicode category Nd.
fn is_digit(c: char) -> bool {
    unicode_general_category::get_general_category(c)
        == unicode_general_category::GeneralCategory::DecimalNumber
}

#[derive(Debug, Clone)]
pub struct Class {
    neg: bool,
    items: Vec<Item>,
}

impl Class {
    fn matches(&self, c: char, icase: bool, py: bool) -> bool {
        let probe = if icase { lower_m(c, py) } else { c };
        let hit = self.items.iter().any(|it| match it {
            Item::Range(a, b) => {
                if !icase {
                    *a <= c && c <= *b
                } else if (*b as u32).saturating_sub(*a as u32) <= 512 {
                    (*a..=*b).any(|m| {
                        let lm = lower_m(m, py);
                        lm == probe || equiv_group(lm, py).contains(&probe)
                    })
                } else {
                    *a <= probe && probe <= *b
                }
            }
            Item::Space => is_py_space(probe),
            Item::NotSpace => !is_py_space(probe),
            Item::Word => is_word(probe),
            Item::NotWord => !is_word(probe),
            Item::Digit => is_digit(probe),
            Item::NotDigit => !is_digit(probe),
        });
        hit != self.neg
    }

    /// [`Class::matches`] for the 128 ASCII code points as a bitmap. A small case-folded range is walked once for the set of
    /// lowercase probes it accepts (the walk `matches` does for every character), so a long pattern compiles in little time.
    fn ascii_bitmap(&self, icase: bool, py: bool) -> u128 {
        let probes: Vec<char> = (0u8..128)
            .map(|b| {
                let c = char::from(b);
                if icase { lower_m(c, py) } else { c }
            })
            .collect();
        let mut hit = 0u128;
        for it in &self.items {
            let folded: Option<Vec<char>> = match it {
                Item::Range(a, b) if icase && (*b as u32).saturating_sub(*a as u32) <= 512 => {
                    let mut v: Vec<char> = Vec::new();
                    for m in *a..=*b {
                        let lm = lower_m(m, py);
                        v.push(lm);
                        v.extend_from_slice(equiv_group(lm, py));
                    }
                    v.sort_unstable();
                    v.dedup();
                    Some(v)
                }
                _ => None,
            };
            for (i, probe) in probes.iter().enumerate() {
                let ok = match (it, &folded) {
                    (_, Some(v)) => v.binary_search(probe).is_ok(),
                    // without folding the probe is the character itself; a wide folded range compares the probe (as `matches`)
                    (Item::Range(lo, hi), None) => *lo <= *probe && *probe <= *hi,
                    (Item::Space, None) => is_py_space(*probe),
                    (Item::NotSpace, None) => !is_py_space(*probe),
                    (Item::Word, None) => is_word(*probe),
                    (Item::NotWord, None) => !is_word(*probe),
                    (Item::Digit, None) => is_digit(*probe),
                    (Item::NotDigit, None) => !is_digit(*probe),
                };
                if ok {
                    hit |= 1u128 << i;
                }
            }
        }
        if self.neg { !hit } else { hit }
    }
}

#[derive(Debug, Clone)]
enum Node {
    Empty,
    Lit(char),
    Any,
    Class(Class),
    Seq(Vec<Node>),
    Alt(Vec<Node>),
    Group(Box<Node>, usize),
    Repeat {
        node: Box<Node>,
        min: usize,
        max: Option<usize>,
        greedy: bool,
    },
    Bol,
    Eol,
    WordB,
    NotWordB,
    Look {
        ahead: bool,
        neg: bool,
        node: Box<Node>,
    },
    /// `(?i:...)` / `(?-i:...)`: the group matches with the case flag set (`true`) or cleared.
    Flag(bool, Box<Node>),
}

// ------------------------------------------------------------------------------------------------ parser

struct Parser {
    s: Vec<char>,
    i: usize,
    groups: usize,
    names: Vec<(String, usize)>,
}

type PResult<T> = Result<T, String>;

impl Parser {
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

    fn eat_str(&mut self, lit: &str) -> bool {
        let cs: Vec<char> = lit.chars().collect();
        if self.s.get(self.i..self.i + cs.len()) == Some(cs.as_slice()) {
            self.i += cs.len();
            true
        } else {
            false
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
        let mut items = Vec::new();
        while let Some(c) = self.peek() {
            if c == '|' || c == ')' {
                break;
            }
            let atom = self.atom()?;
            items.push(self.quantified(atom)?);
        }
        Ok(match items.len() {
            0 => Node::Empty,
            1 => items.remove(0),
            _ => Node::Seq(items),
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
        let (min, max) = match self.peek() {
            Some('*') => {
                self.i += 1;
                (0, None)
            }
            Some('+') => {
                self.i += 1;
                (1, None)
            }
            Some('?') => {
                self.i += 1;
                (0, Some(1))
            }
            Some('{') => {
                self.i += 1;
                let lo = self.number().ok_or("bad repeat")?;
                let hi = if self.eat(',') { self.number() } else { Some(lo) };
                if !self.eat('}') {
                    return Err("bad repeat".into());
                }
                (lo, hi)
            }
            _ => return Ok(atom),
        };
        let greedy = !self.eat('?');
        Ok(Node::Repeat {
            node: Box::new(atom),
            min,
            max,
            greedy,
        })
    }

    fn atom(&mut self) -> PResult<Node> {
        let c = self.peek().ok_or("unexpected end")?;
        self.i += 1;
        match c {
            '(' => {
                if self.eat('?') {
                    let (ahead, neg) = if self.eat(':') {
                        let n = self.alt()?;
                        return self.close(n);
                    } else if self.eat('!') {
                        (true, true)
                    } else if self.eat('=') {
                        (true, false)
                    } else if self.eat_str("<!") {
                        (false, true)
                    } else if self.eat_str("<=") {
                        (false, false)
                    } else if self.eat_str("P<") {
                        return self.named_group();
                    } else if self.eat_str("i:") {
                        let n = self.alt()?;
                        return self.close(Node::Flag(true, Box::new(n)));
                    } else if self.eat_str("-i:") {
                        let n = self.alt()?;
                        return self.close(Node::Flag(false, Box::new(n)));
                    } else {
                        return Err("unsupported group".into());
                    };
                    let inner = self.alt()?;
                    let n = Node::Look {
                        ahead,
                        neg,
                        node: Box::new(inner),
                    };
                    self.close(n)
                } else {
                    self.groups += 1;
                    let idx = self.groups;
                    let inner = self.alt()?;
                    let n = Node::Group(Box::new(inner), idx);
                    self.close(n)
                }
            }
            '[' => self.class(),
            '\\' => {
                let e = self.peek().ok_or("dangling backslash")?;
                self.i += 1;
                Ok(match e {
                    'b' => Node::WordB,
                    'B' => Node::NotWordB,
                    's' => class_of(Item::Space),
                    'S' => class_of(Item::NotSpace),
                    'w' => class_of(Item::Word),
                    'W' => class_of(Item::NotWord),
                    'd' => class_of(Item::Digit),
                    'D' => class_of(Item::NotDigit),
                    e => Node::Lit(self.escape_char(e)?),
                })
            }
            '.' => Ok(Node::Any),
            '^' => Ok(Node::Bol),
            '$' => Ok(Node::Eol),
            '*' | '+' | '?' => Err("nothing to repeat".into()),
            c => Ok(Node::Lit(c)),
        }
    }

    /// `(?P<name>...)` after the `P<`.
    fn named_group(&mut self) -> PResult<Node> {
        let mut name = String::new();
        loop {
            let c = self.peek().ok_or("unterminated group name")?;
            self.i += 1;
            if c == '>' {
                break;
            }
            if !(c.is_ascii_alphanumeric() || c == '_') {
                return Err("bad group name".into());
            }
            name.push(c);
        }
        if name.is_empty() || self.names.iter().any(|(n, _)| *n == name) {
            return Err("bad group name".into());
        }
        self.groups += 1;
        let idx = self.groups;
        self.names.push((name, idx));
        let inner = self.alt()?;
        self.close(Node::Group(Box::new(inner), idx))
    }

    /// The character of an escape (`e` is the character after the backslash, already consumed) that stands for one literal
    /// character: `\n \t \r \f \v \a \0`, `\xHH`, `\uHHHH`, or any escaped non-alphanumeric. `None` for the class shorthands and
    /// anchors, which the callers handle first; an unsupported letter is an error.
    fn escape_char(&mut self, e: char) -> PResult<char> {
        let hex = |p: &mut Self, n: usize| -> PResult<char> {
            let digits: String = p.s.get(p.i..p.i + n).ok_or("bad escape")?.iter().collect();
            if digits.chars().count() != n || !digits.chars().all(|c| c.is_ascii_hexdigit()) {
                return Err("bad escape".into());
            }
            p.i += n;
            u32::from_str_radix(&digits, 16)
                .ok()
                .and_then(char::from_u32)
                .ok_or_else(|| "bad escape".to_string())
        };
        match e {
            'n' => Ok('\n'),
            't' => Ok('\t'),
            'r' => Ok('\r'),
            'f' => Ok('\u{c}'),
            'v' => Ok('\u{b}'),
            'a' => Ok('\u{7}'),
            'x' => hex(self, 2),
            'u' => hex(self, 4),
            e if e.is_ascii_alphanumeric() => Err(format!("unsupported escape \\{e}")),
            e => Ok(e),
        }
    }

    fn close(&mut self, n: Node) -> PResult<Node> {
        if self.eat(')') {
            Ok(n)
        } else {
            Err("missing )".into())
        }
    }

    fn class(&mut self) -> PResult<Node> {
        let neg = self.eat('^');
        let mut items = Vec::new();
        loop {
            let c = self.peek().ok_or("unterminated class")?;
            self.i += 1;
            if c == ']' && !items.is_empty() {
                break;
            }
            let lo = if c == '\\' {
                let e = self.peek().ok_or("dangling backslash")?;
                self.i += 1;
                match e {
                    's' => {
                        items.push(Item::Space);
                        continue;
                    }
                    'S' => {
                        items.push(Item::NotSpace);
                        continue;
                    }
                    'w' => {
                        items.push(Item::Word);
                        continue;
                    }
                    'W' => {
                        items.push(Item::NotWord);
                        continue;
                    }
                    'd' => {
                        items.push(Item::Digit);
                        continue;
                    }
                    'D' => {
                        items.push(Item::NotDigit);
                        continue;
                    }
                    e => self.escape_char(e)?,
                }
            } else {
                c
            };
            if self.peek() == Some('-') && self.s.get(self.i + 1).is_some_and(|n| *n != ']') {
                self.i += 1;
                let mut hi = self.peek().ok_or("bad range")?;
                self.i += 1;
                if hi == '\\' {
                    let e = self.peek().ok_or("bad range")?;
                    self.i += 1;
                    hi = self.escape_char(e)?;
                }
                if hi < lo {
                    return Err("bad range".into());
                }
                items.push(Item::Range(lo, hi));
            } else {
                items.push(Item::Range(lo, lo));
            }
        }
        Ok(Node::Class(Class { neg, items }))
    }
}

fn class_of(item: Item) -> Node {
    Node::Class(Class {
        neg: false,
        items: vec![item],
    })
}

// ------------------------------------------------------------------------------------------------ compiler

/// A class as one instruction matches it: the class, its case flag and, for the 128 ASCII code points, the answer of
/// [`Class::matches`] worked out once at compile time (CO-2: the cold `commitments.asks` spent most of its time folding ranges).
#[derive(Debug, Clone)]
struct CClass {
    cl: Class,
    icase: bool,
    py: bool,
    ascii: u128,
}

impl CClass {
    fn new(cl: Class, icase: bool, py: bool) -> Self {
        let ascii = cl.ascii_bitmap(icase, py);
        Self { cl, icase, py, ascii }
    }

    fn matches(&self, c: char) -> bool {
        if c.is_ascii() {
            return self.ascii >> (c as u32) & 1 == 1;
        }
        self.cl.matches(c, self.icase, self.py)
    }
}

#[derive(Debug, Clone)]
enum Inst {
    Lit(char),
    /// a literal under `re.I`: the lowered pattern character and its equivalence group (looked up once, at compile time)
    LitI(char, &'static [char]),
    Any,
    Class(Box<CClass>),
    Split(usize, usize),
    Jmp(usize),
    Save(usize),
    Bol,
    Eol,
    WordB,
    NotWordB,
    Look {
        ahead: bool,
        neg: bool,
        sub: usize,
        width: usize,
    },
    Match,
}

struct Compiler {
    icase: bool,
    /// plain Python `re.I` folding (see [`Regex::new_py`])
    py: bool,
    subs: Vec<Vec<Inst>>,
}

fn fixed_width(n: &Node) -> Option<usize> {
    match n {
        Node::Empty | Node::Bol | Node::Eol | Node::WordB | Node::NotWordB | Node::Look { .. } => Some(0),
        Node::Lit(_) | Node::Any | Node::Class(_) => Some(1),
        Node::Seq(v) => v.iter().map(fixed_width).sum(),
        Node::Alt(v) => {
            let first = fixed_width(v.first()?)?;
            v.iter().all(|x| fixed_width(x) == Some(first)).then_some(first)
        }
        Node::Group(n, _) | Node::Flag(_, n) => fixed_width(n),
        Node::Repeat { node, min, max, .. } => {
            (Some(*min) == *max).then(|| fixed_width(node).map(|w| w * min))?
        }
    }
}

impl Compiler {
    #[allow(clippy::too_many_lines)]
    fn emit(&mut self, n: &Node, out: &mut Vec<Inst>) -> PResult<()> {
        match n {
            Node::Empty => {}
            Node::Lit(c) => {
                if self.icase && is_cased(*c, self.py) {
                    let lo = lower_m(*c, self.py);
                    out.push(Inst::LitI(lo, equiv_group(lo, self.py)));
                } else {
                    out.push(Inst::Lit(*c));
                }
            }
            Node::Any => out.push(Inst::Any),
            Node::Class(c) => out.push(Inst::Class(Box::new(CClass::new(c.clone(), self.icase, self.py)))),
            Node::Seq(v) => {
                for x in v {
                    self.emit(x, out)?;
                }
            }
            Node::Alt(v) => {
                let mut jumps = Vec::new();
                for (k, x) in v.iter().enumerate() {
                    if k + 1 < v.len() {
                        let split = out.len();
                        out.push(Inst::Split(0, 0));
                        self.emit(x, out)?;
                        jumps.push(out.len());
                        out.push(Inst::Jmp(0));
                        let next = out.len();
                        out[split] = Inst::Split(split + 1, next);
                    } else {
                        self.emit(x, out)?;
                    }
                }
                let end = out.len();
                for j in jumps {
                    out[j] = Inst::Jmp(end);
                }
            }
            Node::Group(inner, idx) => {
                out.push(Inst::Save(2 * idx));
                self.emit(inner, out)?;
                out.push(Inst::Save(2 * idx + 1));
            }
            Node::Repeat {
                node,
                min,
                max,
                greedy,
            } => {
                for _ in 0..*min {
                    self.emit(node, out)?;
                }
                match max {
                    None => {
                        let l1 = out.len();
                        out.push(Inst::Split(0, 0));
                        self.emit(node, out)?;
                        out.push(Inst::Jmp(l1));
                        let end = out.len();
                        out[l1] = if *greedy {
                            Inst::Split(l1 + 1, end)
                        } else {
                            Inst::Split(end, l1 + 1)
                        };
                    }
                    Some(mx) => {
                        let mut splits = Vec::new();
                        for _ in *min..*mx {
                            splits.push(out.len());
                            out.push(Inst::Split(0, 0));
                            self.emit(node, out)?;
                        }
                        let end = out.len();
                        for s in splits {
                            out[s] = if *greedy {
                                Inst::Split(s + 1, end)
                            } else {
                                Inst::Split(end, s + 1)
                            };
                        }
                    }
                }
            }
            Node::Flag(icase, inner) => {
                let saved = std::mem::replace(&mut self.icase, *icase);
                let r = self.emit(inner, out);
                self.icase = saved;
                r?;
            }
            Node::Bol => out.push(Inst::Bol),
            Node::Eol => out.push(Inst::Eol),
            Node::WordB => out.push(Inst::WordB),
            Node::NotWordB => out.push(Inst::NotWordB),
            Node::Look { ahead, neg, node } => {
                let width = if *ahead {
                    0
                } else {
                    fixed_width(node).ok_or("lookbehind needs a fixed width")?
                };
                let mut sub = Vec::new();
                self.emit(node, &mut sub)?;
                sub.push(Inst::Match);
                self.subs.push(sub);
                out.push(Inst::Look {
                    ahead: *ahead,
                    neg: *neg,
                    sub: self.subs.len() - 1,
                    width,
                });
            }
        }
        Ok(())
    }
}

// ------------------------------------------------------------------------------------------------ matcher

/// Capture offsets of one match: group 0 is the whole match.
#[derive(Debug, Clone)]
pub struct Caps(Vec<Option<(usize, usize)>>);

impl Caps {
    /// `(start, end)` of group `i`.
    #[must_use]
    pub fn span(&self, i: usize) -> Option<(usize, usize)> {
        self.0.get(i).copied().flatten()
    }

    /// Text of group `i`.
    #[must_use]
    pub fn text(&self, t: &[char], i: usize) -> Option<String> {
        self.span(i).map(|(a, b)| t[a..b].iter().collect())
    }

    #[must_use]
    pub fn start(&self) -> usize {
        self.span(0).map_or(0, |s| s.0)
    }

    #[must_use]
    pub fn end(&self) -> usize {
        self.span(0).map_or(0, |s| s.1)
    }
}

enum Bt {
    Alt(usize, usize),
    Cap(usize, Option<usize>),
}

/// A compiled pattern.
#[derive(Debug)]
pub struct Regex {
    prog: Vec<Inst>,
    subs: Vec<Vec<Inst>>,
    ngroups: usize,
    names: Vec<(String, usize)>,
    py: bool,
    /// the instructions that can consume the first character of a match (`None`: a match can be empty)
    first: Option<First>,
    /// a literal instruction on every path to `Match` (CO-2): a text with no character it takes after the start has no match there
    required: Option<usize>,
}

/// The program counter of a literal that every path from the start to `Match` consumes (a case-sensitive literal preferred to a
/// folded one), or `None`. The paths are those of the program with every test taken as passing, a superset of the real ones, so a
/// match always consumed that literal at or after its start.
fn required_literal(prog: &[Inst]) -> Option<usize> {
    let succ = |pc: usize| -> Vec<usize> {
        match &prog[pc] {
            Inst::Split(a, b) => vec![*a, *b],
            Inst::Jmp(a) => vec![*a],
            Inst::Match => vec![],
            _ => vec![pc + 1],
        }
    };
    // `Match` reachable from the start without passing `avoid`
    let reaches_match_avoiding = |avoid: usize| -> bool {
        let mut seen = vec![false; prog.len()];
        let mut todo = vec![0usize];
        while let Some(pc) = todo.pop() {
            if pc == avoid || std::mem::replace(&mut seen[pc], true) {
                continue;
            }
            if matches!(prog[pc], Inst::Match) {
                return true;
            }
            todo.extend(succ(pc));
        }
        false
    };
    let pick = |want_exact: bool| {
        prog.iter().enumerate().find_map(|(pc, inst)| {
            let lit = match inst {
                Inst::Lit(_) => want_exact,
                Inst::LitI(..) => !want_exact,
                _ => false,
            };
            (lit && !reaches_match_avoiding(pc)).then_some(pc)
        })
    };
    pick(true).or_else(|| pick(false))
}

/// CO-2: the characters a match can start with, read off the program. Every path from the start reaches a consuming instruction
/// before `Match` (zero-width instructions only narrow it further), so a start position whose character no such instruction accepts
/// cannot match, and [`Regex::search_from`] skips it without running the program. A filter, never a decision: a position it admits
/// runs as before.
#[derive(Debug)]
struct First {
    /// the answer for the 128 ASCII code points
    ascii: u128,
    /// the program counters of the consuming instructions, asked for any other character
    pcs: Vec<usize>,
}

impl First {
    fn of(prog: &[Inst], py: bool) -> Option<Self> {
        let mut seen = vec![false; prog.len()];
        let mut todo = vec![0usize];
        let mut pcs = Vec::new();
        while let Some(pc) = todo.pop() {
            if std::mem::replace(&mut seen[pc], true) {
                continue;
            }
            match &prog[pc] {
                Inst::Lit(_) | Inst::LitI(..) | Inst::Any | Inst::Class(_) => pcs.push(pc),
                Inst::Split(a, b) => {
                    todo.push(*a);
                    todo.push(*b);
                }
                Inst::Jmp(a) => todo.push(*a),
                Inst::Save(_) | Inst::Bol | Inst::Eol | Inst::WordB | Inst::NotWordB | Inst::Look { .. } => {
                    todo.push(pc + 1);
                }
                Inst::Match => return None,
            }
        }
        pcs.sort_unstable();
        let mut ascii = 0u128;
        for b in 0u8..128 {
            if pcs.iter().any(|pc| accepts(&prog[*pc], char::from(b), py)) {
                ascii |= 1u128 << b;
            }
        }
        Some(Self { ascii, pcs })
    }

    fn admits(&self, prog: &[Inst], c: Option<&char>, py: bool) -> bool {
        match c {
            None => false,
            Some(c) if c.is_ascii() => self.ascii >> (*c as u32) & 1 == 1,
            Some(c) => self.pcs.iter().any(|pc| accepts(&prog[*pc], *c, py)),
        }
    }
}

/// Whether a consuming instruction takes `ch` (exactly the test of [`Regex::run`]).
fn accepts(inst: &Inst, ch: char, py: bool) -> bool {
    match inst {
        Inst::Lit(c) => ch == *c,
        Inst::LitI(lo, grp) => {
            let l = lower_m(ch, py);
            l == *lo || grp.contains(&l)
        }
        Inst::Any => ch != '\n',
        Inst::Class(cl) => cl.matches(ch),
        _ => false,
    }
}

impl Regex {
    /// Compile a pattern in Python syntax. `icase` is `re.I`, with the ASCII-only folding of the date module's `_Rx` (D40): the
    /// four code points U+0130 / U+0131 / U+017F / U+212A are ordinary letters.
    pub fn new(pattern: &str, icase: bool) -> Result<Self, String> {
        Self::compile(pattern, icase, false)
    }

    /// Compile a pattern that the reference compiles with a plain `re.compile(pattern, re.I)`: the folding of Python's own `re`
    /// (`s` matches U+017F, `k` the Kelvin sign U+212A, `i` U+0131 and U+0130).
    pub fn new_py(pattern: &str, icase: bool) -> Result<Self, String> {
        Self::compile(pattern, icase, true)
    }

    fn compile(pattern: &str, icase: bool, py: bool) -> Result<Self, String> {
        let mut p = Parser {
            s: pattern.chars().collect(),
            i: 0,
            groups: 0,
            names: Vec::new(),
        };
        let node = p.alt()?;
        if p.i != p.s.len() {
            return Err(format!("unbalanced ) at {}", p.i));
        }
        let mut c = Compiler {
            icase,
            py,
            subs: Vec::new(),
        };
        let mut prog = Vec::new();
        c.emit(&node, &mut prog)?;
        prog.push(Inst::Match);
        let first = First::of(&prog, py);
        let required = required_literal(&prog);
        Ok(Self {
            prog,
            subs: c.subs,
            ngroups: p.groups,
            names: p.names,
            py,
            first,
            required,
        })
    }

    /// A pattern that never matches (used only if a constant pattern failed to compile; a unit test proves none does).
    #[must_use]
    pub fn never() -> Self {
        Self {
            prog: vec![
                Inst::Class(Box::new(CClass::new(
                    Class {
                        neg: false,
                        items: vec![],
                    },
                    false,
                    false,
                ))),
                Inst::Match,
            ],
            subs: Vec::new(),
            ngroups: 0,
            names: Vec::new(),
            py: false,
            first: None,
            required: None,
        }
    }

    /// The index of the named group `(?P<name>...)`.
    #[must_use]
    pub fn group_index(&self, name: &str) -> Option<usize> {
        self.names.iter().find(|(n, _)| n == name).map(|(_, i)| *i)
    }

    /// Text of the named group of a match (`m.group(name)`), `None` when the group did not take part.
    #[must_use]
    pub fn named(&self, t: &[char], m: &Caps, name: &str) -> Option<String> {
        m.text(t, self.group_index(name)?)
    }

    #[allow(clippy::too_many_lines)]
    fn run(
        &self,
        prog: &[Inst],
        t: &[char],
        start: usize,
        end_at: Option<usize>,
        slots: &mut [Option<usize>],
        stack: &mut Vec<Bt>,
    ) -> Option<usize> {
        stack.clear();
        let (mut pc, mut pos) = (0usize, start);
        loop {
            let ok = match &prog[pc] {
                Inst::Lit(c) => {
                    if t.get(pos) == Some(c) {
                        pos += 1;
                        pc += 1;
                        true
                    } else {
                        false
                    }
                }
                Inst::LitI(lo, grp) => {
                    if t.get(pos).is_some_and(|ch| {
                        let l = lower_m(*ch, self.py);
                        l == *lo || grp.contains(&l)
                    }) {
                        pos += 1;
                        pc += 1;
                        true
                    } else {
                        false
                    }
                }
                Inst::Any => {
                    if t.get(pos).is_some_and(|c| *c != '\n') {
                        pos += 1;
                        pc += 1;
                        true
                    } else {
                        false
                    }
                }
                Inst::Class(cl) => {
                    if t.get(pos).is_some_and(|c| cl.matches(*c)) {
                        pos += 1;
                        pc += 1;
                        true
                    } else {
                        false
                    }
                }
                Inst::Split(a, b) => {
                    stack.push(Bt::Alt(*b, pos));
                    pc = *a;
                    true
                }
                Inst::Jmp(a) => {
                    pc = *a;
                    true
                }
                Inst::Save(slot) => {
                    stack.push(Bt::Cap(*slot, slots[*slot]));
                    slots[*slot] = Some(pos);
                    pc += 1;
                    true
                }
                Inst::Bol => {
                    pc += 1;
                    pos == 0
                }
                Inst::Eol => {
                    pc += 1;
                    pos == t.len() || (pos + 1 == t.len() && t[pos] == '\n')
                }
                Inst::WordB | Inst::NotWordB => {
                    let before = pos > 0 && is_word(t[pos - 1]);
                    let after = pos < t.len() && is_word(t[pos]);
                    let at_boundary = before != after;
                    let want = matches!(prog[pc], Inst::WordB);
                    pc += 1;
                    at_boundary == want
                }
                Inst::Look {
                    ahead,
                    neg,
                    sub,
                    width,
                } => {
                    let found = if *ahead {
                        self.run(&self.subs[*sub], t, pos, None, &mut [], &mut Vec::new())
                    } else if pos >= *width {
                        self.run(
                            &self.subs[*sub],
                            t,
                            pos - *width,
                            Some(pos),
                            &mut [],
                            &mut Vec::new(),
                        )
                    } else {
                        None
                    }
                    .is_some();
                    pc += 1;
                    found != *neg
                }
                Inst::Match => {
                    if end_at.is_none_or(|e| e == pos) {
                        return Some(pos);
                    }
                    false
                }
            };
            if ok {
                continue;
            }
            loop {
                match stack.pop() {
                    None => return None,
                    Some(Bt::Cap(slot, old)) => slots[slot] = old,
                    Some(Bt::Alt(npc, npos)) => {
                        pc = npc;
                        pos = npos;
                        break;
                    }
                }
            }
        }
    }

    /// Whether the text from `start` holds a character the required literal takes (always, without one).
    fn has_required(&self, t: &[char], start: usize) -> bool {
        self.required.is_none_or(|pc| {
            let inst = &self.prog[pc];
            t.get(start..)
                .is_some_and(|rest| rest.iter().any(|c| accepts(inst, *c, self.py)))
        })
    }

    fn try_at(&self, t: &[char], start: usize, end_at: Option<usize>) -> Option<Caps> {
        if self
            .first
            .as_ref()
            .is_some_and(|f| !f.admits(&self.prog, t.get(start), self.py))
            || !self.has_required(t, start)
        {
            return None;
        }
        let mut slots = vec![None; 2 * (self.ngroups + 1)];
        self.try_with(t, start, end_at, &mut slots, &mut Vec::new())
    }

    /// [`Regex::try_at`] with the capture slots (all `None`) and the backtrack stack of the caller, reused across start positions.
    fn try_with(
        &self,
        t: &[char],
        start: usize,
        end_at: Option<usize>,
        slots: &mut [Option<usize>],
        stack: &mut Vec<Bt>,
    ) -> Option<Caps> {
        let end = self.run(&self.prog, t, start, end_at, slots, stack)?;
        let mut caps = Vec::with_capacity(self.ngroups + 1);
        caps.push(Some((start, end)));
        for g in 1..=self.ngroups {
            caps.push(match (slots[2 * g], slots[2 * g + 1]) {
                (Some(a), Some(b)) => Some((a, b)),
                _ => None,
            });
        }
        Some(Caps(caps))
    }

    /// `pattern.search(text, from)`: the leftmost match starting at or after `from`.
    #[must_use]
    pub fn search_from(&self, t: &[char], from: usize) -> Option<Caps> {
        if !self.has_required(t, from) {
            return None;
        }
        let mut slots = vec![None; 2 * (self.ngroups + 1)];
        let mut stack = Vec::new();
        for s in from..=t.len() {
            if self
                .first
                .as_ref()
                .is_some_and(|f| !f.admits(&self.prog, t.get(s), self.py))
            {
                continue;
            }
            slots.fill(None);
            if let Some(m) = self.try_with(t, s, None, &mut slots, &mut stack) {
                return Some(m);
            }
        }
        None
    }

    /// `pattern.search(text)`.
    #[must_use]
    pub fn search(&self, t: &[char]) -> Option<Caps> {
        self.search_from(t, 0)
    }

    /// `pattern.match(text)`: anchored at 0.
    #[must_use]
    pub fn match_start(&self, t: &[char]) -> Option<Caps> {
        self.try_at(t, 0, None)
    }

    /// `pattern.fullmatch(text)`.
    #[must_use]
    pub fn fullmatch(&self, t: &[char]) -> Option<Caps> {
        self.try_at(t, 0, Some(t.len()))
    }

    /// `pattern.match(text, pos)`: a match starting exactly at `pos` (lookbehind sees the text before it).
    #[must_use]
    pub fn match_at(&self, t: &[char], pos: usize) -> Option<Caps> {
        if pos > t.len() {
            return None;
        }
        self.try_at(t, pos, None)
    }

    /// `pattern.finditer(text)` collected.
    #[must_use]
    pub fn find_all(&self, t: &[char]) -> Vec<Caps> {
        let mut out = Vec::new();
        let mut pos = 0;
        while pos <= t.len() {
            let Some(m) = self.search_from(t, pos) else { break };
            pos = if m.end() == m.start() {
                m.end() + 1
            } else {
                m.end()
            };
            out.push(m);
        }
        out
    }
}

// ------------------------------------------------------------------------------------------------ whitespace-flexible quote search

/// The words of `s` as `tks_textnorm::words` splits them (whitespace and the three zero-width code points separate words).
#[must_use]
pub fn word_chars(s: &str) -> Vec<Vec<char>> {
    tks_textnorm::words(s)
        .iter()
        .map(|w| w.chars().collect())
        .collect()
}

/// `re.search(flex_pattern(s), text, flags)`: the first position where the words of `s` follow each other with a run of
/// whitespace between them, starting at or after `from`. An empty word list is the empty pattern: a match at `from`.
#[must_use]
pub fn flex_search(t: &[char], words: &[Vec<char>], from: usize, icase: bool) -> Option<(usize, usize)> {
    if words.is_empty() {
        return (from <= t.len()).then_some((from, from));
    }
    'starts: for s in from..t.len() {
        let mut pos = s;
        for (k, w) in words.iter().enumerate() {
            if k > 0 {
                let before = pos;
                while t.get(pos).is_some_and(|c| tks_textnorm::is_ws(*c)) {
                    pos += 1;
                }
                if pos == before {
                    continue 'starts;
                }
            }
            for wc in w {
                let ok = t.get(pos).is_some_and(|c| {
                    if icase && is_cased(*wc, false) {
                        lit_icase(lower1(*wc), *c)
                    } else {
                        c == wc
                    }
                });
                if !ok {
                    continue 'starts;
                }
                pos += 1;
            }
        }
        return Some((s, pos));
    }
    None
}

#[cfg(test)]
mod fold_tests {
    use super::*;

    #[test]
    fn fold_key_is_the_literal_match_of_re_i() {
        // `re.compile(x, re.I).fullmatch(y)` for single characters, as Python 3.9 answers
        for (a, b, same) in [
            ('a', 'A', true),
            ('s', '\u{17f}', true),
            ('k', '\u{212a}', true),
            ('i', '\u{131}', true),
            ('a', 'b', false),
            ('1', '1', true),
        ] {
            assert_eq!(fold_key_py(a) == fold_key_py(b), same, "{a} {b}");
            assert_eq!(lit_icase_py(lower1_py(a), b), same, "{a} {b}");
        }
    }
}

/// CO-2: the compile-time shortcuts (class bitmaps, folded literals, the first-character filter, reused buffers) give exactly the
/// answers of the plain engine. Class `class_regex_shortcuts_keep_every_match` (`docs/CLASS_TESTS.md`).
#[cfg(test)]
mod co2_tests {
    use super::*;

    /// The plain engine at one start: the program run with fresh buffers, no filter.
    fn plain_at(
        re: &Regex,
        t: &[char],
        s: usize,
        end_at: Option<usize>,
    ) -> Option<Vec<Option<(usize, usize)>>> {
        let mut slots = vec![None; 2 * (re.ngroups + 1)];
        let end = re.run(&re.prog, t, s, end_at, &mut slots, &mut Vec::new())?;
        let mut caps = vec![Some((s, end))];
        for g in 1..=re.ngroups {
            caps.push(match (slots[2 * g], slots[2 * g + 1]) {
                (Some(a), Some(b)) => Some((a, b)),
                _ => None,
            });
        }
        Some(caps)
    }

    /// The plain engine's search: every start position tried, no filter.
    fn search_plain(re: &Regex, t: &[char], from: usize) -> Option<Vec<Option<(usize, usize)>>> {
        (from..=t.len()).find_map(|s| plain_at(re, t, s, None))
    }

    fn patterns() -> Vec<(String, bool)> {
        let mut v: Vec<(String, bool)> = crate::parse::pattern_table()
            .into_iter()
            .map(|(_, p, i)| (p, i))
            .collect();
        for (p, i) in [
            (
                r"\b(?:withdraw(?:s|ing|n)?|retract(?:s|ing|ed)?)\b|\b(?:please\s+)?disregard\b|(?<!\bthat\s)\b(?:is|are)\s+not\s+(?:a\s+problem|needed)\b",
                true,
            ),
            (
                r"^\s*(?P<ts>[0-9]{4}-[0-9]{2}-[0-9]{2}[T ][0-9]{2}:[0-9]{2})\b[^\n]{0,60}?[ \t](?P<author>[A-Za-z0-9_.@-]{2,64})[ \t]+(?:commented|wrote)[ \t]*:?[ \t]*$",
                false,
            ),
            (r"[a-z]+\s*[K-S]{2}", true),
            (r"(?i:ſtatus)\s*[:=]\s*(?:done|closed)", false),
            (r"[^a-z0-9]\d+", true),
            (r"x*", false),
            (r"(?=\w)\b[Mm]eeting\b|^$", true),
            (r"[\u00b5\u03bc]\w+|[i-k]{2}", true),
            (
                r"^\s*(?P<a>[^\s@]{1,20}?)\s+@\s+(?P<ts>[0-9]{4}-[0-9]{2}-[0-9]{2})\s*$",
                false,
            ),
            (r"(?:due|by)\s+(?:Mar|mar)ch?\s+[0-9]", true),
            (r"@[a-z]+", false),
            (r"Re:\s+\w", true),
        ] {
            v.push((p.to_string(), i));
        }
        v
    }

    fn texts() -> Vec<String> {
        let mut v = Vec::new();
        for (who, day, kind) in [
            ("Orvelle Pantry", "2029-03-04", "mail"),
            ("dmitra.kless", "2030-11-30", "ticket"),
            ("Quill Haverty", "2031-01-07", "meeting"),
            ("SORIN OKONJO", "2029-12-31", "design"),
            ("ılker ſoto", "2030-06-15", "mail"),
            ("İnga Kelvin", "2031-07-04", "ticket"),
        ] {
            v.push(format!("From: {who}\nDate: {day}\n\nPlease disregard my earlier ask about the {kind} notes. It is not needed."));
            v.push(format!(
                "{day} 08:15:00 PST {who} commented:\nStatus: done — withdrawing it, see 3/4 and Mar 5th."
            ));
            v.push(format!(
                "| {kind} | {who} | due {day} |\n| next | retracted | Q3 2030 |"
            ));
            // near misses: no word that takes an ask back, no time-first comment line
            v.push(format!(
                "{who} withdrew? No: that is not a problem, which is not needed; µ-test ΜΙΚΡΟ {day}"
            ));
            v.push(format!("{kind} by {who}: KK ss ſſ İİ ıı {day}T09:30 replied"));
            v.push(format!("--- {who} @ {day} 10:15 (re: {kind}) ---\n{who} @ {day}\n{who}@{day}\nnoreply @ due by March 4"));
            v.push(format!("Re: cc @{kind} and @{who}\nre:  {day}"));
        }
        v.push(String::new());
        v
    }

    #[test]
    #[allow(clippy::too_many_lines)] // one table of patterns, texts and entry points
    fn class_regex_shortcuts_keep_every_match() {
        let probes: Vec<char> = (0u8..128)
            .map(char::from)
            .chain([
                '\u{130}', '\u{131}', '\u{17f}', '\u{212a}', '\u{b5}', '\u{3bc}', '\u{39c}', 'é', 'É',
                '\u{2014}',
            ])
            .collect();
        let mut classes = 0;
        let mut searched = 0;
        let mut found = 0;
        for (p, icase) in patterns() {
            for py in [false, true] {
                let re = Regex::compile(&p, icase, py).unwrap();
                for prog in std::iter::once(&re.prog).chain(re.subs.iter()) {
                    for inst in prog {
                        if let Inst::Class(cc) = inst {
                            classes += 1;
                            for c in &probes {
                                assert_eq!(cc.matches(*c), cc.cl.matches(*c, cc.icase, py), "{p} {c:?}");
                            }
                        }
                        if let Inst::LitI(lo, _) = inst {
                            for c in &probes {
                                assert_eq!(accepts(inst, *c, py), lit_icase_m(*lo, *c, py), "{p} {c:?}");
                            }
                        }
                    }
                }
                for t in texts() {
                    let t: Vec<char> = t.chars().collect();
                    for at in 0..=t.len() {
                        assert_eq!(
                            re.match_at(&t, at).map(|c| c.0),
                            plain_at(&re, &t, at, None),
                            "{p} at {at}"
                        );
                    }
                    assert_eq!(
                        re.fullmatch(&t).map(|c| c.0),
                        plain_at(&re, &t, 0, Some(t.len())),
                        "{p}"
                    );
                    for line in t.split(|c| *c == '\n') {
                        assert_eq!(
                            re.match_start(line).map(|c| c.0),
                            plain_at(&re, line, 0, None),
                            "{p}"
                        );
                        assert_eq!(re.search(line).map(|c| c.0), search_plain(&re, line, 0), "{p}");
                    }
                    for from in [0, 1, t.len() / 2, t.len()] {
                        let got = re.search_from(&t, from).map(|c| c.0);
                        assert_eq!(
                            got,
                            search_plain(&re, &t, from),
                            "{p} from {from}: {}",
                            t.iter().collect::<String>()
                        );
                        searched += 1;
                        found += usize::from(got.is_some());
                    }
                    let all: Vec<_> = re.find_all(&t).into_iter().map(|c| c.0).collect();
                    let mut plain = Vec::new();
                    let mut pos = 0;
                    while pos <= t.len() {
                        let Some(m) = search_plain(&re, &t, pos) else {
                            break;
                        };
                        let (a, b) = m[0].unwrap();
                        pos = if a == b { b + 1 } else { b };
                        plain.push(m);
                    }
                    assert_eq!(all, plain, "{p}");
                }
            }
        }
        // the variants exercise both outcomes, and the filter is in force on most patterns
        assert!(
            classes > 50 && found > 100 && searched - found > 100,
            "{classes} {searched} {found}"
        );
        let filtered = patterns()
            .iter()
            .filter(|(p, i)| Regex::compile(p, *i, true).unwrap().first.is_some())
            .count();
        assert!(filtered >= 20, "{filtered}");
        // a required literal: `@` of a separator line, `-` of an ISO date; none when an alternative avoids every literal
        assert!(
            Regex::new(r"^\s*(?P<a>\w+)\s+@\s+(?P<ts>[0-9]{4}-[0-9]{2})", false)
                .unwrap()
                .required
                .is_some()
        );
        assert!(
            Regex::new(r"\bdone\b|\bclosed\b", true)
                .unwrap()
                .required
                .is_none()
        );
        assert!(Regex::new(r"[0-9]+", false).unwrap().required.is_none());
        // a pattern that can match empty text runs at every position
        assert!(Regex::new(r"x*", false).unwrap().first.is_none());
        assert!(
            Regex::new(r"(?=\w)\b[Mm]eeting\b|^$", true)
                .unwrap()
                .first
                .is_none()
        );
    }
}
