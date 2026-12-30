//! G1 (DECISIONS G1P-1..G1P-8): the person / topic block of a recall page, a port of the offline prototype `g1/cmd/block.py`
//! (rules R1-R11 of g1/PROTO.md section 5, v5 frozen).
//!
//! For a question that names a person, a topic entity or an identifier, the block lists the documents NOT on page 1 that the named
//! things reach through the registry and the store: message headers (participant), commitment owners and speakers (owner, stated),
//! person forms in the body (mention, only inside the question's time scope), a topic entity's form in a title, heading or five body
//! uses (`title`, `first_line`, `heading`, `entity_form`), commitments about it (`subject_link`, `project_name`) and documents holding an
//! identifier of the question (qid). Candidates are scored (R9), ordered (R10) and rendered within [`CAP`] bytes (R11). Nothing calls a
//! model and nothing is written.
//!
//! The block is behind `policies.recall.relational_block` (default off): the recall asks [`RELATIONAL_OP`] for it on page 1 only, and
//! the backend answers `null` while the switch is off, so the page is byte-identical. The index of the store (documents, registry,
//! commitments, headers) is built once per process and read token ([`tks_engine::read::read_token`]), and kept on disk for the next
//! process under the same key ([`disk`], GI-1).
//!
//! Rules `v5.1` differ from `v5` in two structural points. G1P-4: a use of a time-zone token (`PDT`, `UTC`, ...) inside a time
//! expression (`11:30 AM - 01:30 PM PDT`, `9am UTC`, `2026-10-09 14:00 PDT`, `UTC-07:00`) is no use of a topic entity in a title, a
//! heading or the body (v5 only skipped a body use right after a clock time). G1P-5: a person's single-word forms find mentions only
//! when the person's registry first name is nobody else's (v5 tested the surface the question used, so a full name let a shared
//! first name mention the namesake).

use chrono::{Datelike, NaiveDate};
use regex::Regex;
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;
use std::sync::{Arc, Mutex, OnceLock};
use tks_core::ErrorCode;
use tks_core::SortDyn;
use tks_sdk::{Tks, TksError};
use tks_store::Store as _;

#[path = "relational_disk.rs"]
pub mod disk;

/// The pseudo-operation of the block (not an operation of the dispatcher).
pub const RELATIONAL_OP: &str = "recall.relational";
/// The key of the block on a recall page.
pub const KEY: &str = "related";
/// R11: the block's byte budget (UTF-8), its head line included.
pub const CAP: usize = 4096;

/// The rule set (G1P-4).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rules {
    /// The prototype's rules, frozen for the held-out run.
    V5,
    /// v5 plus the structural time-zone exclusion of titles, headings and body uses.
    V51,
}

impl Rules {
    /// `v5` or `v5.1` (anything else: `None`).
    #[must_use]
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "v5" => Some(Self::V5),
            "v5.1" => Some(Self::V51),
            _ => None,
        }
    }
}

/// The rule set the recall uses when the switch is on.
pub const DEFAULT_RULES: Rules = Rules::V51;

// ---------------------------------------------------------------------------------------------------------------------------
// matching helpers (Python `re` semantics where the prototype relies on them)

/// Python's `\w` on one character.
fn is_w(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

fn fold(c: char) -> char {
    let mut l = c.to_lowercase();
    match (l.next(), l.next()) {
        (Some(x), None) => x,
        _ => c,
    }
}

/// Python `str.isupper()`: at least one cased character and no lower-case one.
fn py_isupper(s: &str) -> bool {
    s.chars().any(char::is_uppercase) && !s.chars().any(char::is_lowercase)
}

fn nchars(s: &str) -> usize {
    s.chars().count()
}

/// `s[:n]` in characters.
fn head(s: &str, n: usize) -> &str {
    match s.char_indices().nth(n) {
        Some((i, _)) => &s[..i],
        None => s,
    }
}

/// `s[n:]` in characters.
fn tail_from(s: &str, n: usize) -> &str {
    match s.char_indices().nth(n) {
        Some((i, _)) => &s[i..],
        None => "",
    }
}

fn ws_re() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| Regex::new(r"\s+").unwrap_or_else(|_| unreachable!()))
}

/// `re.sub(r'\s+', ' ', s)`.
fn squash(s: &str) -> String {
    ws_re().replace_all(s, " ").into_owned()
}

/// Which characters may not stand right before / after a matched form.
#[derive(Clone, Copy)]
enum Bounds {
    /// `(?<![\w@.-])` ... `(?![\w-])` (person forms)
    Person,
    /// `(?<![\w])` ... `(?![\w])` (entity forms)
    Word,
}

impl Bounds {
    fn before_ok(self, c: Option<char>) -> bool {
        c.is_none_or(|c| match self {
            Self::Person => !(is_w(c) || matches!(c, '@' | '.' | '-')),
            Self::Word => !is_w(c),
        })
    }
    fn after_ok(self, c: Option<char>) -> bool {
        c.is_none_or(|c| match self {
            Self::Person => !(is_w(c) || c == '-'),
            Self::Word => !is_w(c),
        })
    }
}

/// An alternation of literal forms with look-around bounds, as the prototype's `(?<!..)(?:f1|f2|..)(?!..)`: at the leftmost position
/// whose preceding character is allowed, the first form (longest first) that matches and is followed by an allowed character.
struct Forms {
    alts: Vec<Vec<char>>,
    ci: bool,
    bounds: Bounds,
    pre: Regex,
}

impl Forms {
    fn new<'a>(forms: impl IntoIterator<Item = &'a str>, ci: bool, bounds: Bounds) -> Option<Self> {
        let mut uniq: Vec<&str> = Vec::new();
        for f in forms {
            if !f.is_empty() && !uniq.contains(&f) {
                uniq.push(f);
            }
        }
        if uniq.is_empty() {
            return None;
        }
        uniq.sort_by_key_dyn(|f| std::cmp::Reverse(nchars(f)));
        let pat = uniq
            .iter()
            .map(|f| regex::escape(f))
            .collect::<Vec<_>>()
            .join("|");
        let pre = Regex::new(&format!("{}(?:{pat})", if ci { "(?i)" } else { "" })).ok()?;
        Some(Self {
            alts: uniq.iter().map(|f| f.chars().collect()).collect(),
            ci,
            bounds,
            pre,
        })
    }

    /// The first match at or after byte `from`: (start, end) in bytes.
    fn find_at(&self, t: &str, from: usize) -> Option<(usize, usize)> {
        let mut pos = from;
        while pos <= t.len() {
            let m = self.pre.find_at(t, pos)?;
            let s = m.start();
            if self.bounds.before_ok(t[..s].chars().next_back()) {
                for a in &self.alts {
                    if let Some(e) = self.prefix(t, s, a)
                        && self.bounds.after_ok(t[e..].chars().next())
                    {
                        return Some((s, e));
                    }
                }
            }
            pos = s + t[s..].chars().next().map_or(1, char::len_utf8);
        }
        None
    }

    fn prefix(&self, t: &str, s: usize, a: &[char]) -> Option<usize> {
        let mut it = t[s..].char_indices();
        for want in a {
            let (_, c) = it.next()?;
            if c != *want && !(self.ci && fold(c) == fold(*want)) {
                return None;
            }
        }
        Some(it.next().map_or(t.len(), |(i, _)| s + i))
    }

    /// The folded first word run of every form, or `None` when a form does not start with a word character (no word index helps).
    fn first_runs(&self) -> Option<Vec<String>> {
        self.alts
            .iter()
            .map(|a| {
                let run: String = a.iter().take_while(|c| is_w(**c)).map(|c| fold(*c)).collect();
                (!run.is_empty()).then_some(run)
            })
            .collect()
    }

    fn search(&self, t: &str) -> Option<(usize, usize)> {
        self.find_at(t, 0)
    }

    fn find_all(&self, t: &str) -> Vec<(usize, usize)> {
        let mut out = Vec::new();
        let mut pos = 0;
        while let Some((s, e)) = self.find_at(t, pos) {
            out.push((s, e));
            pos = if e > s { e } else { e + 1 };
        }
        out
    }
}

/// `sentence_around(t, m, 150)`: the line or sentence holding the match, at most 150 characters around it, spaces squashed.
fn sentence_around(t: &str, ms: usize, me: usize) -> String {
    const WIDTH: usize = 150;
    let start = [t[..ms].rfind('\n'), t[..ms].rfind(". ")]
        .into_iter()
        .flatten()
        .max()
        .map_or(0, |i| i + 1);
    let end = [t[me..].find('\n'), t[me..].find(". ")]
        .into_iter()
        .flatten()
        .map(|i| me + i)
        .min()
        .unwrap_or(t.len());
    let start = start.min(end);
    let seg = t[start..end].trim();
    let seg = if nchars(seg) > WIDTH {
        let off = nchars(&t[start..ms]).saturating_sub(WIDTH / 2);
        let rest = tail_from(seg, off);
        head(rest, WIDTH).to_string()
    } else {
        seg.to_string()
    };
    squash(&seg)
}

/// `body(t)`: the text from its first blank line (the header block cut).
fn body(t: &str) -> &str {
    match t.find("\n\n") {
        Some(i) if i > 0 => &t[i..],
        _ => t,
    }
}

const STOP_WORDS: &str = "a an the and or of to in on for with at by from is are was were be been being do does did done have has had what which who whom whose
when where why how this that these those it its i me my mine we our us you your he she they them his her their there here so if then than
about into over under up down out off again any all each every some no not only just now still yet also as can could should would will may
might must shall lately recently today yesterday tonight night last week weeks day days month since ago going working work doing been get got
need needs needed ask asked asking tell told say said promise promised owe owes owed status where stand stands land landed happened happen
whats what's who's thing things anything everything right new one two more most other lot";

fn stop() -> &'static HashSet<&'static str> {
    static S: OnceLock<HashSet<&'static str>> = OnceLock::new();
    S.get_or_init(|| STOP_WORDS.split_whitespace().collect())
}

fn tok_re() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| {
        Regex::new(r"[A-Za-z][A-Za-z0-9]+(?:[-_][A-Za-z0-9]+)*|\d{3,}").unwrap_or_else(|_| unreachable!())
    })
}

/// `toks(s)`: words of 3+ characters, lower case, stop words out; a hyphenated word also counts as its parts.
fn toks(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    for m in tok_re().find_iter(s) {
        let w = m.as_str();
        let mut parts = vec![w];
        if w.contains('-') {
            parts.extend(w.split('-'));
        }
        for p in parts {
            let pl = p.to_lowercase();
            if nchars(&pl) >= 3 && !stop().contains(pl.as_str()) {
                out.push(pl);
            }
        }
    }
    out
}

fn id_re() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| {
        Regex::new(r"\b(?:[A-Z][A-Z0-9]{1,9}-\d{2,}|CR-\d{6,}|[VPD]\d{8,}|\d{5,})\b")
            .unwrap_or_else(|_| unreachable!())
    })
}

/// v5's body test: a use right after a clock time (14 characters before it) is a time zone.
pub(crate) fn clock_before(t: &str, s: usize) -> bool {
    static R: OnceLock<Regex> = OnceLock::new();
    let r = R.get_or_init(|| {
        Regex::new(r"\d{1,2}:\d{2}(:\d{2})?\s*(AM|PM|am|pm)?\s*[-(]?\s*$").unwrap_or_else(|_| unreachable!())
    });
    let before = &t[..s];
    let n = nchars(before);
    r.is_match(tail_from(before, n.saturating_sub(14)))
}

/// The time-zone tokens of v5.1 (upper case, as written).
const TZ_TOKENS: &[&str] = &[
    "PT", "PDT", "PST", "MT", "MDT", "MST", "CT", "CDT", "CST", "ET", "EDT", "EST", "AKDT", "AKST", "HST",
    "UTC", "GMT", "Z", "BST", "IST", "CET", "CEST", "EET", "EEST", "WET", "WEST", "JST", "KST", "HKT", "SGT",
    "AEST", "AEDT", "ACST", "AWST", "NZST", "NZDT",
];

/// v5.1 (G1P-4): the match `t[s..e]` is a time-zone token inside a time expression: a clock time, an hour with am/pm or a date-time
/// right before it (same line, at most a dash, bracket or comma between), or an offset or clock right after it.
pub(crate) fn tz_use(t: &str, s: usize, e: usize) -> bool {
    static BEFORE: OnceLock<Regex> = OnceLock::new();
    static AFTER: OnceLock<Regex> = OnceLock::new();
    if !TZ_TOKENS.contains(&&t[s..e]) {
        return false;
    }
    let before = BEFORE.get_or_init(|| {
        Regex::new(
            r"(?:\d{1,2}:\d{2}(?::\d{2})?(?:\.\d+)?|\b\d{1,2}\s?[AaPp]\.?[Mm]\.?|\d{4}-\d{2}-\d{2}(?:[T ]\d{1,2}:\d{2}(?::\d{2})?)?)[ \t]*(?:[AaPp]\.?[Mm]\.?)?[ \t]*[-–—(\[,]?[ \t]*$",
        )
        .unwrap_or_else(|_| unreachable!())
    });
    let after = AFTER.get_or_init(|| {
        Regex::new(r"^(?:[ \t]*[+\-−][ \t]*\d{1,2}(?::?\d{2})?\b|\)?[ \t]*\d{1,2}:\d{2}\b)")
            .unwrap_or_else(|_| unreachable!())
    });
    let line_start = t[..s].rfind('\n').map_or(0, |i| i + 1);
    let pre = &t[line_start..s];
    let pre = tail_from(pre, nchars(pre).saturating_sub(32));
    let line_end = t[e..].find('\n').map_or(t.len(), |i| e + i);
    before.is_match(pre) || after.is_match(&t[e..line_end])
}

// ---------------------------------------------------------------------------------------------------------------------------
// the index of a store

struct Doc {
    id: String,
    text: String,
    date: String,
    title: String,
    kind: String,
}

struct Com {
    kind: String,
    text: String,
    status: String,
    stated_by: String,
}

/// An insertion-ordered map of doc -> rows (Python's dict of lists).
#[derive(Default)]
struct ByDoc {
    order: Vec<usize>,
    rows: HashMap<usize, Vec<usize>>,
}

impl ByDoc {
    fn push(&mut self, d: usize, r: usize) {
        self.rows
            .entry(d)
            .or_insert_with(|| {
                self.order.push(d);
                Vec::new()
            })
            .push(r);
    }
    fn get(&self, d: usize) -> &[usize] {
        self.rows.get(&d).map_or(&[], Vec::as_slice)
    }
    fn iter(&self) -> impl Iterator<Item = (usize, &[usize])> {
        self.order.iter().map(|d| (*d, self.rows[d].as_slice()))
    }
}

/// An insertion-ordered doc -> evidence map with `setdefault` semantics.
#[derive(Default)]
struct Part {
    order: Vec<(usize, String)>,
    seen: HashSet<usize>,
}

impl Part {
    fn setdefault(&mut self, d: usize, ev: String) {
        if self.seen.insert(d) {
            self.order.push((d, ev));
        }
    }
}

struct Ent {
    id: String,
    type_id: String,
    name: String,
    /// the name, then the aliases in table order (no duplicate), then the login for a person
    forms: Vec<String>,
}

struct Index {
    docs: Vec<Doc>,
    doc_ix: HashMap<String, usize>,
    ents: Vec<Ent>,
    persons: Vec<usize>,
    first: HashMap<String, usize>,
    p_full: HashMap<usize, Forms>,
    p_short: HashMap<usize, Forms>,
    part: HashMap<String, Part>,
    surf_keys: Vec<String>,
    coms: Vec<Com>,
    own: HashMap<usize, ByDoc>,
    stated: HashMap<usize, ByDoc>,
    subj: HashMap<String, ByDoc>,
    /// `anchors/docs.json` of the corpus (its login anchors are read on first use)
    anchors_file: std::path::PathBuf,
    login_anch: OnceLock<HashMap<String, Vec<usize>>>,
    /// per document: the word hashes of [`toks`] of its first 6,000 characters, its folded word runs, its heading lines
    sets: Vec<DocSets>,
    hub_df: usize,
    /// entity -> documents naming it (computed on first use)
    edf: Mutex<HashMap<usize, usize>>,
    /// per non-person entity: its forms of 3+ characters with the hash of their first folded word run (`None`: the form does not
    /// start with a word character)
    ent_forms: Vec<Vec<(String, Option<u64>)>>,
    /// the compiled form patterns of an entity, each with its own case rule (R4), built on first use
    ent_pats: Mutex<HashMap<usize, Pats>>,
}

/// The compiled patterns of one entity's forms.
type Pats = Arc<Vec<(String, Forms)>>;

/// What a document holds, as hashes ([`wh`]): a prefilter and the word sets of the score.
struct DocSets {
    /// [`toks`] of the first 6,000 characters, sorted
    toks: Vec<u64>,
    /// the folded word runs of the whole text, sorted (a form match needs its first run as a whole word)
    runs: Vec<u64>,
    /// the heading lines (`^(#+ .*|\*\*[^*\n]{3,80}\*\*)$`), as byte spans
    heads: Vec<(usize, usize)>,
}

/// FNV-1a 64 of a word: the sets hold hashes, not strings.
fn wh(s: &str) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in s.bytes() {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    h
}

/// The hashes of the folded word runs of `t`.
fn run_hashes(t: &str) -> Vec<u64> {
    let mut out = Vec::new();
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    let mut open = false;
    let mut buf = [0_u8; 4];
    for c in t.chars().chain(std::iter::once(' ')) {
        if is_w(c) {
            for b in fold(c).encode_utf8(&mut buf).bytes() {
                h ^= u64::from(b);
                h = h.wrapping_mul(0x0100_0000_01b3);
            }
            open = true;
        } else if open {
            out.push(h);
            h = 0xcbf2_9ce4_8422_2325;
            open = false;
        }
    }
    out.sort_unstable();
    out.dedup();
    out
}

/// The hash of the first folded word run of a form (`None`: it starts with no word character).
fn first_run(f: &str) -> Option<u64> {
    let run: String = f.chars().take_while(|c| is_w(*c)).map(fold).collect();
    (!run.is_empty()).then(|| wh(&run))
}

fn heading_re() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| Regex::new(r"(?m)^(#+ .*|\*\*[^*\n]{3,80}\*\*)$").unwrap_or_else(|_| unreachable!()))
}

fn doc_sets(text: &str) -> DocSets {
    let mut toks: Vec<u64> = toks(head(text, 6000)).iter().map(|w| wh(w)).collect();
    toks.sort_unstable();
    toks.dedup();
    DocSets {
        toks,
        runs: run_hashes(text),
        heads: heading_re()
            .find_iter(text)
            .map(|m| (m.start(), m.end()))
            .collect(),
    }
}

/// [`doc_sets`] of every document, on up to 8 threads.
fn all_sets(docs: &[Doc]) -> Vec<DocSets> {
    let n = std::thread::available_parallelism()
        .map_or(1, std::num::NonZero::get)
        .clamp(1, 8);
    let chunk = docs.len().div_ceil(n).max(1);
    let site = tks_site::handle();
    std::thread::scope(|sc| {
        let parts: Vec<_> = docs
            .chunks(chunk)
            .map(|c| {
                sc.spawn(move || {
                    tks_site::enter(site);
                    c.iter().map(|x| doc_sets(&x.text)).collect::<Vec<_>>()
                })
            })
            .collect();
        parts
            .into_iter()
            .flat_map(|h| h.join().unwrap_or_default())
            .collect()
    })
}

fn g(r: &tks_store::Row, k: &str) -> String {
    match r.get(k) {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Null) | None => String::new(),
        Some(v) => v.to_string(),
    }
}

/// A login form of a person: `login`, `login@<org domain>` (site profile `org_mail_domains`) and, with `bare_at`, `login@`; the
/// first group is the login.
fn login_pattern(bare_at: bool) -> String {
    let dom = tks_site::site().domain_alternation().map(|d| format!("@{d}"));
    let alts: Vec<String> = dom.into_iter().chain(bare_at.then(|| "@".to_string())).collect();
    if alts.is_empty() {
        r"^([a-z0-9]+)$".to_string()
    } else {
        format!(r"^([a-z0-9]+)({})?$", alts.join("|"))
    }
}

impl Index {
    fn full_names(e: &Ent) -> Vec<String> {
        static LOGINISH: OnceLock<Regex> = OnceLock::new();
        let r = tks_site::cached(&LOGINISH, || {
            Regex::new(&login_pattern(false)).unwrap_or_else(|_| unreachable!())
        });
        let mut out: Vec<String> = Vec::new();
        for f in &e.forms {
            if (f.contains(' ') || f.contains(',') || r.is_match(f)) && !out.contains(f) {
                out.push(f.clone());
            }
        }
        if e.name.contains(' ') {
            let parts: Vec<&str> = e.name.split_whitespace().collect();
            if let Some((last, rest)) = parts.split_last() {
                let f = format!("{last}, {}", rest.join(" "));
                if !out.contains(&f) {
                    out.push(f);
                }
            }
        }
        out.retain(|f| nchars(f) >= 4);
        out
    }

    fn short_forms(e: &Ent) -> Vec<String> {
        let up = |f: &str| f.chars().next().is_some_and(char::is_uppercase);
        let mut out: Vec<String> = e
            .forms
            .iter()
            .filter(|f| !f.contains(' ') && !f.contains(',') && up(f) && nchars(f) >= 3)
            .cloned()
            .collect();
        if let Some(first) = e.name.split_whitespace().next()
            && nchars(first) >= 3
            && up(first)
            && !out.iter().any(|x| x == first)
        {
            out.push(first.to_string());
        }
        out
    }

    /// The full-name and short-form patterns of every person (derived from the registry part of the index, never stored).
    fn person_forms(ents: &[Ent], persons: &[usize]) -> (HashMap<usize, Forms>, HashMap<usize, Forms>) {
        let mut p_full = HashMap::new();
        let mut p_short = HashMap::new();
        for &p in persons {
            let full = Self::full_names(&ents[p]);
            if let Some(f) = Forms::new(full.iter().map(String::as_str), true, Bounds::Person) {
                p_full.insert(p, f);
            }
            let short = Self::short_forms(&ents[p]);
            if let Some(f) = Forms::new(short.iter().map(String::as_str), false, Bounds::Person) {
                p_short.insert(p, f);
            }
        }
        (p_full, p_short)
    }

    #[allow(clippy::too_many_lines, clippy::items_after_statements)] // one load, table after table, as the prototype's module level
    fn load_db(tks: &Tks) -> Result<Self, TksError> {
        let err =
            |e: &dyn std::fmt::Display| TksError::new(ErrorCode::Internal, format!("recall.relational: {e}"));
        let (doc_rows, ent_rows, alias_rows, com_rows, corpus_dir) = tks.with_dispatcher(|x| {
            let st = &x.tks.store;
            let q = |sql: &str| st.query(sql, &[]);
            Ok::<_, tks_core::Error>((
                q("select d.doc_id, r.text, r.anchor_date from documents d join document_revisions r \
                   on r.doc_id=d.doc_id and r.revision=d.current_revision")?,
                q("select entity_id,type_id,name from entities")?,
                q("select entity_id,alias from entity_aliases")?,
                q("select rec_id,kind,text,owner_surface,owner_entity_id,subject_entity_id,project_entity_id,status,source_doc,\
                   observed_at,quote,stated_by,due from commitments")?,
                x.tks.ws.corpus_dir.clone(),
            ))
        })?
        .map_err(|e| err(&e))?;
        static SUBJ: OnceLock<Regex> = OnceLock::new();
        static SRC: OnceLock<Regex> = OnceLock::new();
        let subj_re =
            SUBJ.get_or_init(|| Regex::new(r"(?m)^Subject: (.*)$").unwrap_or_else(|_| unreachable!()));
        let src_re = SRC.get_or_init(|| Regex::new(r"(?m)^Source: (\S+)").unwrap_or_else(|_| unreachable!()));
        let mut docs = Vec::with_capacity(doc_rows.len());
        let mut doc_ix = HashMap::new();
        for r in &doc_rows {
            let id = g(r, "doc_id");
            let text = g(r, "text");
            let date = head(&g(r, "anchor_date"), 10).to_string();
            let title = subj_re
                .captures(&text)
                .map_or_else(|| id.clone(), |c| c[1].trim().to_string());
            let kind = src_re
                .captures(&text)
                .map_or_else(|| "?".to_string(), |c| c[1].to_string());
            doc_ix.insert(id.clone(), docs.len());
            docs.push(Doc {
                id,
                text,
                date,
                title,
                kind,
            });
        }
        // registry
        let mut ents: Vec<Ent> = Vec::new();
        let mut ent_ix = HashMap::new();
        for r in &ent_rows {
            let id = g(r, "entity_id");
            let name = g(r, "name");
            let mut forms = Vec::new();
            if !name.trim().is_empty() {
                forms.push(name.trim().to_string());
            }
            ent_ix.insert(id.clone(), ents.len());
            ents.push(Ent {
                id,
                type_id: g(r, "type_id"),
                name,
                forms,
            });
        }
        for r in &alias_rows {
            let (e, a) = (g(r, "entity_id"), g(r, "alias"));
            let a = a.trim();
            if a.is_empty() || a == e {
                continue;
            }
            if let Some(i) = ent_ix.get(&e) {
                let f = &mut ents[*i].forms;
                if !f.iter().any(|x| x == a) {
                    f.push(a.to_string());
                }
            }
        }
        let persons: Vec<usize> = (0..ents.len()).filter(|i| ents[*i].type_id == "Person").collect();
        for &p in &persons {
            let id = ents[p].id.clone();
            if !ents[p].forms.contains(&id) {
                ents[p].forms.push(id);
            }
        }
        let login_form = Regex::new(&login_pattern(true)).unwrap_or_else(|_| unreachable!());
        let mut login = HashMap::new();
        for &p in &persons {
            for f in &ents[p].forms {
                if let Some(c) = login_form.captures(f) {
                    login.insert(c[1].to_string(), p);
                }
            }
        }
        let mut first: HashMap<String, usize> = HashMap::new();
        for &p in &persons {
            if let Some(w) = ents[p].name.split_whitespace().next() {
                *first.entry(w.to_lowercase()).or_default() += 1;
            }
        }
        let (p_full, p_short) = Self::person_forms(&ents, &persons);
        // participants (message headers, requester / assignee lines)
        // a sender of the organisation's own mail domains (site profile); none configured: no header names a participant
        let hdr = Regex::new(&format!(
            r"(?m)^(?:--- |From: )([^<\n@]*?)\s*<([a-z0-9]+)@{}>",
            tks_site::site()
                .domain_alternation()
                .unwrap_or_else(|| r"[^\s\S]".to_string())
        ))
        .unwrap_or_else(|_| unreachable!());
        let req = Regex::new(r"(?m)^(Requester|Assignee): ([a-z0-9-]+)\s*$|\(requester: ([a-z0-9]+)\)")
            .unwrap_or_else(|_| unreachable!());
        let mut part: HashMap<String, Part> = HashMap::new();
        let mut surf_keys: Vec<String> = Vec::new();
        let mut put = |part: &mut HashMap<String, Part>, k: String, d: usize, ev: String| {
            if !part.contains_key(&k) && k.starts_with("surface:") {
                surf_keys.push(k.clone());
            }
            part.entry(k).or_default().setdefault(d, ev);
        };
        for (d, x) in docs.iter().enumerate() {
            let t = &x.text;
            for c in hdr.captures_iter(t) {
                let Some(m0) = c.get(0) else { continue };
                let (name, lg) = (&c[1], &c[2]);
                let key = match login.get(lg) {
                    Some(p) => ents[*p].id.clone(),
                    None if !name.trim().is_empty() => format!("surface:{}", norm_name(name).to_lowercase()),
                    None => format!("login:{lg}"),
                };
                let nxt = head(&t[m0.end()..], 400);
                let msg = nxt
                    .split('\n')
                    .skip(1)
                    .map(str::trim)
                    .find(|l| !l.is_empty())
                    .unwrap_or("");
                let ev = head(&format!("{} :: {msg}", m0.as_str().trim()), 220).to_string();
                put(&mut part, key, d, ev.clone());
                if !login.contains_key(lg) {
                    put(&mut part, format!("login:{lg}"), d, ev);
                }
            }
            for c in req.captures_iter(t) {
                let lg = c.get(2).or_else(|| c.get(3)).map_or("", |m| m.as_str());
                if let Some(p) = login.get(lg) {
                    let ev = head(c.get(0).map_or("", |m| m.as_str()), 120).to_string();
                    put(&mut part, ents[*p].id.clone(), d, ev);
                }
            }
        }
        // commitments
        let mut stated_key: HashMap<String, usize> = HashMap::new();
        for &p in &persons {
            let mut fs = Self::full_names(&ents[p]);
            fs.push(ents[p].name.clone());
            for f in fs {
                stated_key.insert(f.to_lowercase(), p);
            }
        }
        let mut coms = Vec::new();
        let mut own: HashMap<usize, ByDoc> = HashMap::new();
        let mut stated: HashMap<usize, ByDoc> = HashMap::new();
        let mut subj: HashMap<String, ByDoc> = HashMap::new();
        for r in &com_rows {
            let Some(&d) = doc_ix.get(&g(r, "source_doc")) else {
                continue;
            };
            let i = coms.len();
            let owner = g(r, "owner_entity_id");
            if let Some(&o) = ent_ix.get(&owner).filter(|_| !owner.is_empty()) {
                own.entry(o).or_default().push(d, i);
            }
            let sb = g(r, "stated_by");
            let s0 = sb.trim();
            if !sb.is_empty() {
                let se = match ent_ix.get(s0) {
                    Some(&e) if ents[e].type_id == "Person" => Some(e),
                    _ => stated_key
                        .get(&s0.to_lowercase())
                        .or_else(|| login.get(&s0.to_lowercase()))
                        .copied(),
                };
                if let Some(e) = se {
                    stated.entry(e).or_default().push(d, i);
                }
            }
            for k in ["subject_entity_id", "project_entity_id"] {
                let v = g(r, k);
                if !v.is_empty() {
                    subj.entry(v).or_default().push(d, i);
                }
            }
            coms.push(Com {
                kind: g(r, "kind"),
                text: g(r, "text"),
                status: g(r, "status"),
                stated_by: g(r, "stated_by"),
            });
        }
        let sets = all_sets(&docs);
        let ent_forms: Vec<Vec<(String, Option<u64>)>> = ents
            .iter()
            .map(|e| {
                if e.type_id == "Person" {
                    return Vec::new();
                }
                e.forms
                    .iter()
                    .filter(|f| nchars(f) >= 3)
                    .map(|f| (f.clone(), first_run(f)))
                    .collect()
            })
            .collect();
        #[allow(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            clippy::cast_precision_loss
        )]
        let hub_df = (0.15 * docs.len() as f64) as usize;
        Ok(Self {
            docs,
            doc_ix,
            ents,
            persons,
            first,
            p_full,
            p_short,
            part,
            surf_keys,
            coms,
            own,
            stated,
            subj,
            anchors_file: corpus_dir.join("anchors").join("docs.json"),
            login_anch: OnceLock::new(),
            sets,
            hub_df,
            edf: Mutex::new(HashMap::new()),
            ent_forms,
            ent_pats: Mutex::new(HashMap::new()),
        })
    }

    /// The documents naming a non-person entity by one of its forms (each form's own case rule).
    fn edf(&self, e: usize) -> usize {
        if let Some(n) = self.edf.lock().ok().and_then(|m| m.get(&e).copied()) {
            return n;
        }
        let pats = self.pats(e);
        let mut maybe: HashSet<usize> = HashSet::new();
        let mut all = false;
        for (_, p) in pats.iter() {
            match self.docs_with(p) {
                Some(s) => maybe.extend(s),
                None => all = true,
            }
        }
        let n = (0..self.docs.len())
            .filter(|d| all || maybe.contains(d))
            .filter(|d| pats.iter().any(|(_, p)| p.search(&self.docs[*d].text).is_some()))
            .count();
        if let Ok(mut m) = self.edf.lock() {
            m.insert(e, n);
        }
        n
    }

    /// The compiled patterns of a non-person entity's forms (R4), built once.
    fn pats(&self, e: usize) -> Pats {
        if let Some(p) = self.ent_pats.lock().ok().and_then(|m| m.get(&e).cloned()) {
            return p;
        }
        let p: Pats = Arc::new(
            self.ent_forms[e]
                .iter()
                .filter_map(|(f, _)| {
                    Forms::new([f.as_str()], nchars(f) >= 5 && !py_isupper(f), Bounds::Word)
                        .map(|p| (f.clone(), p))
                })
                .collect(),
        );
        if let Ok(mut m) = self.ent_pats.lock() {
            m.insert(e, p.clone());
        }
        p
    }

    /// The documents whose folded word runs hold one of `runs` (`None` in `runs`: every document).
    fn docs_with_runs(&self, runs: &[Option<u64>]) -> Option<HashSet<usize>> {
        if runs.iter().any(Option::is_none) {
            return None;
        }
        Some(
            (0..self.docs.len())
                .filter(|d| {
                    runs.iter()
                        .flatten()
                        .any(|h| self.sets[*d].runs.binary_search(h).is_ok())
                })
                .collect(),
        )
    }

    /// The documents that may hold a match of `f` (`None`: every document).
    fn docs_with(&self, f: &Forms) -> Option<HashSet<usize>> {
        let runs: Vec<Option<u64>> = f.first_runs()?.iter().map(|r| Some(wh(r))).collect();
        self.docs_with_runs(&runs)
    }

    /// The login anchors of `anchors/docs.json` (`anchor:...:login:<login>` -> its documents), read once.
    fn login_anchors(&self) -> &HashMap<String, Vec<usize>> {
        self.login_anch.get_or_init(|| {
            let mut out: HashMap<String, Vec<usize>> = HashMap::new();
            if let Ok(b) = std::fs::read(&self.anchors_file)
                && let Ok(Value::Object(m)) = serde_json::from_slice::<Value>(&b)
            {
                for (a, ds) in m {
                    if !a.contains(":login:") {
                        continue;
                    }
                    let ds: Vec<usize> = ds
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(Value::as_str)
                        .filter_map(|d| self.doc_ix.get(d).copied())
                        .collect();
                    out.insert(a.rsplit(':').next().unwrap_or("").to_string(), ds);
                }
            }
            out
        })
    }

    #[allow(clippy::cast_precision_loss)]
    fn idf(&self, w: &str) -> f64 {
        let h = wh(w);
        let df = self
            .sets
            .iter()
            .filter(|x| x.toks.binary_search(&h).is_ok())
            .count();
        ((self.docs.len() + 1) as f64 / (df as f64 + 1.0)).ln()
    }
}

/// `norm_name`: `"Last, First"` -> `First Last`, quotes and spaces trimmed.
fn norm_name(s: &str) -> String {
    let s = s.trim().trim_matches('"');
    let s = match s.split_once(',') {
        Some((last, first)) => format!("{} {}", first.trim(), last.trim()),
        None => s.to_string(),
    };
    squash(&s)
}

// ---------------------------------------------------------------------------------------------------------------------------
// the question

const MONTHS: [&str; 12] = [
    "jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec",
];

/// R6: the question's time scope `(lo, hi, kind)`; `lo` is `0000` for no lower bound.
pub(crate) fn window(q: &str, asof: NaiveDate) -> (String, String, &'static str) {
    static MD: OnceLock<Regex> = OnceLock::new();
    static MON: OnceLock<Regex> = OnceLock::new();
    static DAY: OnceLock<Regex> = OnceLock::new();
    static WEEK: OnceLock<Regex> = OnceLock::new();
    static RECENT: OnceLock<Regex> = OnceLock::new();
    static WEEKS: OnceLock<Regex> = OnceLock::new();
    let ql = q.to_lowercase();
    let iso = |d: NaiveDate| d.format("%Y-%m-%d").to_string();
    let hi = iso(asof);
    let md = MD.get_or_init(|| Regex::new(r"\b(\d{1,2})/(\d{1,2})\b").unwrap_or_else(|_| unreachable!()));
    let mon = MON.get_or_init(|| {
        Regex::new(r"\b(jan|feb|mar|apr|may|jun|jul|aug|sep|oct|nov|dec)[a-z]*\.? (\d{1,2})\b")
            .unwrap_or_else(|_| unreachable!())
    });
    let picked: Option<(u32, u32)> = if let Some(c) = md.captures(q) {
        Some((c[1].parse().unwrap_or(0), c[2].parse().unwrap_or(0)))
    } else {
        mon.captures(&ql).map(|c| {
            let m = MONTHS.iter().position(|x| *x == &c[1]).unwrap_or(0);
            #[allow(clippy::cast_possible_truncation)]
            (m as u32 + 1, c[2].parse().unwrap_or(0))
        })
    };
    if let Some((mo, dy)) = picked {
        let year = if mo <= asof.month() {
            asof.year()
        } else {
            asof.year() - 1
        };
        if let Some(d0) = NaiveDate::from_ymd_opt(year, mo, dy) {
            return (
                iso(d0 - chrono::Days::new(3)),
                iso(asof.min(d0 + chrono::Days::new(7))),
                "date",
            );
        }
    }
    let day = DAY.get_or_init(|| {
        Regex::new(r"\b(today|last night|tonight|since yesterday|last day|in the last day|this morning)\b")
            .unwrap_or_else(|_| unreachable!())
    });
    if day.is_match(&ql) {
        return (iso(asof - chrono::Days::new(2)), hi, "day");
    }
    if WEEK
        .get_or_init(|| Regex::new(r"\bthis week\b").unwrap_or_else(|_| unreachable!()))
        .is_match(&ql)
    {
        return (iso(asof - chrono::Days::new(7)), hi, "week");
    }
    let recent = RECENT.get_or_init(|| {
        Regex::new(r"\b(lately|recently|working on|been doing|been up to|going on|right now|on the hook|outstanding|been involved)\b").unwrap_or_else(|_| unreachable!())
    });
    if recent.is_match(&ql) {
        return (iso(asof - chrono::Days::new(21)), hi, "recent");
    }
    if WEEKS
        .get_or_init(|| {
            Regex::new(r"over the (last|past) few weeks|last few weeks").unwrap_or_else(|_| unreachable!())
        })
        .is_match(&ql)
    {
        return (iso(asof - chrono::Days::new(28)), hi, "weeks");
    }
    ("0000".into(), hi, "any")
}

/// R7: `done`, `open` or none.
fn intent(q: &str) -> Option<&'static str> {
    static DONE: OnceLock<Regex> = OnceLock::new();
    static OPEN: OnceLock<Regex> = OnceLock::new();
    let ql = q.to_lowercase();
    let done = DONE.get_or_init(|| {
        Regex::new(
            r"\b(close[ds]?|closed out|finish(ed)?|resolve[ds]?|complete[ds]?|wrap(ped)? up|shipped)\b",
        )
        .unwrap_or_else(|_| unreachable!())
    });
    let open = OPEN.get_or_init(|| {
        Regex::new(r"\b(on the hook|owe[sd]?|outstanding|need[s]? (to|from)|waiting on|still open|pending)\b")
            .unwrap_or_else(|_| unreachable!())
    });
    if done.is_match(&ql) {
        Some("done")
    } else if open.is_match(&ql) {
        Some("open")
    } else {
        None
    }
}

/// An insertion-ordered small map.
type Ordered<K, V> = Vec<(K, V)>;

fn oput<K: PartialEq, V>(m: &mut Ordered<K, V>, k: K, v: V) {
    if let Some(x) = m.iter_mut().find(|(a, _)| *a == k) {
        x.1 = v;
    } else {
        m.push((k, v));
    }
}

/// R3: the registry persons named in the question (not the reader) with the surface, and the unresolved header names.
#[allow(clippy::items_after_statements)]
fn qpersons(ix: &Index, q: &str, reader: Option<&str>) -> (Ordered<usize, String>, Vec<String>) {
    static NEXT: OnceLock<Regex> = OnceLock::new();
    static CAP_NAME: OnceLock<Regex> = OnceLock::new();
    let next = NEXT.get_or_init(|| Regex::new(r"^\s+([A-Z][a-z]+)\b").unwrap_or_else(|_| unreachable!()));
    let mut found: Ordered<usize, String> = Vec::new();
    let mut spans: Vec<(usize, usize)> = Vec::new();
    for &e in &ix.persons {
        if Some(ix.ents[e].id.as_str()) == reader {
            continue;
        }
        for (short, p) in [(false, ix.p_full.get(&e)), (true, ix.p_short.get(&e))] {
            let Some(p) = p else { continue };
            for (s, en) in p.find_all(q) {
                let surf = &q[s..en];
                if short {
                    if let Some(c) = next.captures(&q[en..]) {
                        let w = &c[1];
                        let wl = w.to_lowercase();
                        let forms = &ix.ents[e].forms;
                        if !forms.iter().any(|f| f.to_lowercase() == wl)
                            && !forms.iter().any(|f| f.contains(w))
                        {
                            continue;
                        }
                    }
                    if ix.first.get(&surf.to_lowercase()).copied().unwrap_or(0) > 1 {
                        continue;
                    }
                }
                oput(&mut found, e, surf.to_string());
                spans.push((s, en));
            }
        }
    }
    let cap = CAP_NAME.get_or_init(|| {
        Regex::new(r"\b([A-Z][a-z]{2,})(?:\s+([A-Z][a-z]{2,}))?(?:'s)?\b").unwrap_or_else(|_| unreachable!())
    });
    const ASKING: [&str; 11] = [
        "What", "Who", "Which", "Where", "When", "How", "Can", "Did", "Is", "Are", "Now",
    ];
    let mut unresolved = Vec::new();
    for c in cap.captures_iter(q) {
        let Some(m0) = c.get(0) else { continue };
        if m0.start() == 0 || spans.iter().any(|(a, b)| *a <= m0.start() && m0.start() < *b) {
            continue;
        }
        let w = &c[1];
        if stop().contains(w.to_lowercase().as_str()) || ASKING.contains(&w) || w == "Has" {
            continue;
        }
        let name = match c.get(2) {
            Some(x) => format!("{w} {}", x.as_str()),
            None => w.to_string(),
        };
        let pre = format!("surface:{}", name.to_lowercase());
        if ix.surf_keys.iter().any(|k| k.starts_with(&pre)) {
            unresolved.push(name);
        }
    }
    (found, unresolved)
}

/// R4: the non-person entities named in the question, with the longest form that matched.
fn qentities(ix: &Index, q: &str) -> Ordered<usize, String> {
    let mut out: Ordered<usize, String> = Vec::new();
    let qruns = run_hashes(q);
    for (e, ent) in ix.ents.iter().enumerate() {
        if ent.type_id == "Person" {
            continue;
        }
        // a form can match only when its first word run is a word run of the question
        if !ix.ent_forms[e]
            .iter()
            .any(|(_, r)| r.is_none_or(|h| qruns.binary_search(&h).is_ok()))
        {
            continue;
        }
        for (f, p) in ix.pats(e).iter() {
            if p.search(q).is_some() {
                match out.iter_mut().find(|(k, _)| *k == e) {
                    Some(x) if nchars(f) > nchars(&x.1) => x.1.clone_from(f),
                    Some(_) => {}
                    None => out.push((e, f.clone())),
                }
            }
        }
    }
    out
}

// ---------------------------------------------------------------------------------------------------------------------------
// the block

const SHOW: [&str; 14] = [
    "owner",
    "stated",
    "qid",
    "subject_link",
    "project_name",
    "mention",
    "heading",
    "participant",
    "entity_form",
    "title",
    "first_line",
    "rare_id",
    "anchor",
    "login_anchor",
];

/// R9: the weight of an edge type.
fn weight(t: &str) -> f64 {
    match t {
        "qid" => 5.0,
        "participant" | "owner" | "title" => 3.0,
        "stated" => 2.5,
        "heading" | "project_name" | "subject_link" => 2.0,
        "first_line" | "mention" | "login_anchor" => 1.5,
        "rare_id" => 1.2,
        _ => 1.0,
    }
}

#[derive(Clone)]
struct Edge {
    typ: &'static str,
    src: String,
    evidence: String,
}

/// What the block says for one question.
#[derive(Debug)]
pub struct Block {
    /// the rendered block (empty when no candidate is left)
    pub text: String,
    /// the documents listed, in order
    pub docs: Vec<String>,
    /// every candidate document
    pub candidates: usize,
    /// the edges shown (type, source, document)
    pub edges: Vec<(String, String, String)>,
}

#[allow(clippy::too_many_lines, clippy::items_after_statements)] // R2-R11 in the prototype's order
fn build(ix: &Index, q: &str, asof: NaiveDate, page: &[String], reader: Option<&str>, rules: Rules) -> Block {
    let (persons, unresolved) = qpersons(ix, q, reader);
    let topic_ents: Ordered<usize, String> = qentities(ix, q)
        .into_iter()
        .filter(|(e, _)| ix.edf(*e) <= ix.hub_df)
        .collect();
    let (lo, hi, wk) = window(q, asof);
    let v51 = rules == Rules::V51;
    let mut pforms: HashSet<String> = HashSet::new();
    static ALNUM: OnceLock<Regex> = OnceLock::new();
    let alnum = ALNUM.get_or_init(|| Regex::new(r"[A-Za-z0-9]+").unwrap_or_else(|_| unreachable!()));
    for (e, _) in &persons {
        for f in &ix.ents[*e].forms {
            pforms.extend(alnum.find_iter(f).map(|m| m.as_str().to_lowercase()));
        }
    }
    for s in &unresolved {
        pforms.extend(s.split_whitespace().map(str::to_lowercase));
    }
    let mut qt: Vec<String> = Vec::new();
    for w in toks(q) {
        if !qt.contains(&w) {
            qt.push(w);
        }
    }
    qt.retain(|w| !pforms.contains(w));
    let qids: Vec<String> = id_re().find_iter(q).map(|m| m.as_str().to_string()).collect();
    let on_page: HashSet<usize> = page.iter().filter_map(|d| ix.doc_ix.get(d).copied()).collect();
    let mut cand: Ordered<usize, Vec<Edge>> = Vec::new();
    let mut cand_at: HashMap<usize, usize> = HashMap::new();
    let ok = |d: usize| ix.docs[d].date.as_str() <= hi.as_str() && !on_page.contains(&d);
    let mut add = |d: usize, typ: &'static str, src: &str, ev: &str| {
        if !ok(d) {
            return;
        }
        let e = Edge {
            typ,
            src: src.to_string(),
            evidence: head(&squash(ev), 220).to_string(),
        };
        if let Some(i) = cand_at.get(&d) {
            cand[*i].1.push(e);
        } else {
            cand_at.insert(d, cand.len());
            cand.push((d, vec![e]));
        }
    };
    let words_in = |text: &str| {
        let l = text.to_lowercase();
        qt.iter().filter(|w| l.contains(w.as_str())).count()
    };
    // person edges
    for (e, _) in &persons {
        let ent = &ix.ents[*e];
        if let Some(p) = ix.part.get(&ent.id) {
            for (d, ev) in &p.order {
                add(*d, "participant", &ent.id, ev);
            }
        }
        if let Some(by) = ix.own.get(e) {
            for (d, rows) in by.iter() {
                let mut best = rows[0];
                let key = |r: usize| (ix.coms[r].status == "open", words_in(&ix.coms[r].text));
                for &r in rows {
                    if key(r) > key(best) {
                        best = r;
                    }
                }
                let c = &ix.coms[best];
                add(
                    d,
                    "owner",
                    &ent.id,
                    &format!("[{}/{}] {}", c.kind, c.status, c.text),
                );
            }
        }
        if let Some(by) = ix.stated.get(e) {
            for (d, rows) in by.iter() {
                let mut best = rows[0];
                for &r in rows {
                    if words_in(&ix.coms[r].text) > words_in(&ix.coms[best].text) {
                        best = r;
                    }
                }
                let c = &ix.coms[best];
                add(
                    d,
                    "stated",
                    &ent.id,
                    &format!("[{}/{}] {} (stated by {})", c.kind, c.status, c.text, c.stated_by),
                );
            }
        }
        let lg = ent
            .forms
            .iter()
            .find(|f| !f.is_empty() && f.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit()))
            .unwrap_or(&ent.id);
        for &d in ix.login_anchors().get(lg).into_iter().flatten() {
            if let Some(i) = ix.docs[d].text.find(lg.as_str()) {
                let t = &ix.docs[d].text;
                add(d, "login_anchor", &ent.id, &sentence_around(t, i, i + lg.len()));
            }
        }
    }
    for s in &unresolved {
        let pre = format!("surface:{}", s.to_lowercase());
        for k in ix.surf_keys.iter().filter(|k| k.starts_with(&pre)) {
            for (d, ev) in &ix.part[k].order {
                add(*d, "participant", k, ev);
            }
        }
    }
    // mentions, only inside the time scope
    if !persons.is_empty() || !unresolved.is_empty() {
        let mut prx: Vec<(String, &Forms)> = Vec::new();
        for (e, _) in &persons {
            if let Some(f) = ix.p_full.get(e) {
                prx.push((ix.ents[*e].id.clone(), f));
            }
        }
        for (e, surf) in &persons {
            if let Some(f) = ix.p_short.get(e) {
                // v5 gates the short forms on the surface the question used (a full name passes, so `Orla` of Orla Brennick then
                // mentions Orla Vanterre); v5.1 on the person's registry first name (G1P-5). NM-1's namesake source counts more forms as
                // a first name (a one-word alias and an alias's first word too, `namesake::known_with_first`); G1P-5 keeps the
                // registry name's first word only, frozen with PROTO v5.1 (NM-4: listed for the G1 owner; debt-pass4 P-2, debt7 D8F-4)
                let gate = if v51 {
                    ix.ents[*e]
                        .name
                        .split_whitespace()
                        .next()
                        .unwrap_or("")
                        .to_lowercase()
                } else {
                    surf.to_lowercase()
                };
                if ix.first.get(&gate).copied().unwrap_or(0) <= 1 {
                    prx.push((ix.ents[*e].id.clone(), f));
                }
            }
        }
        let mut un: Vec<(String, Regex)> = Vec::new();
        for s in &unresolved {
            if let Ok(r) = Regex::new(&format!(r"\b{}\b", regex::escape(s))) {
                un.push((format!("surface:{}", s.to_lowercase()), r));
            }
        }
        let maybe: Vec<Option<HashSet<usize>>> = prx.iter().map(|(_, p)| ix.docs_with(p)).collect();
        let un_maybe: Vec<Option<HashSet<usize>>> = unresolved
            .iter()
            .map(|s| ix.docs_with_runs(&[first_run(s)]))
            .collect();
        for (d, x) in ix.docs.iter().enumerate() {
            if !ok(d) || x.date.as_str() < lo.as_str() {
                continue;
            }
            let b = body(&x.text);
            for ((src, p), m) in prx.iter().zip(&maybe) {
                if m.as_ref().is_some_and(|m| !m.contains(&d)) {
                    continue;
                }
                if let Some((s, e)) = p.search(b) {
                    add(d, "mention", src, &sentence_around(b, s, e));
                }
            }
            for ((src, r), m) in un.iter().zip(&un_maybe) {
                if m.as_ref().is_some_and(|m| !m.contains(&d)) {
                    continue;
                }
                if let Some(m) = r.find(b) {
                    add(d, "mention", src, &sentence_around(b, m.start(), m.end()));
                }
            }
        }
    }
    // topic edges
    for (e, _) in &topic_ents {
        let ent = &ix.ents[*e];
        let forms: Vec<&str> = ent
            .forms
            .iter()
            .map(String::as_str)
            .filter(|g| nchars(g) >= 3)
            .collect();
        let ci = forms.iter().all(|g| nchars(g) >= 5 && !py_isupper(g));
        let Some(frx) = Forms::new(forms.iter().copied(), ci, Bounds::Word) else {
            continue;
        };
        // v5.1: a title or heading names the entity only by a use that is no time zone
        let names = |t: &str| {
            if v51 {
                frx.find_all(t).into_iter().any(|(s, en)| !tz_use(t, s, en))
            } else {
                frx.search(t).is_some()
            }
        };
        let maybe = ix.docs_with(&frx);
        for (d, x) in ix.docs.iter().enumerate() {
            if !ok(d) {
                continue;
            }
            let t = &x.text;
            if names(&x.title) {
                add(
                    d,
                    if x.kind == "slack" { "first_line" } else { "title" },
                    &ent.id,
                    &x.title,
                );
            } else if maybe.as_ref().is_some_and(|m| !m.contains(&d)) {
                // no word of the text starts a form: no heading and no body use
            } else if let Some(&(hs, he)) = ix.sets[d].heads.iter().find(|(hs, he)| names(&t[*hs..*he])) {
                add(d, "heading", &ent.id, &t[hs..he]);
            } else {
                let bt = body(t);
                let ms: Vec<(usize, usize)> = frx
                    .find_all(bt)
                    .into_iter()
                    .filter(|(s, en)| !clock_before(bt, *s) && (!v51 || !tz_use(bt, *s, *en)))
                    .collect();
                if ms.len() >= 5 {
                    let ev = format!("{}x: {}", ms.len(), sentence_around(bt, ms[0].0, ms[0].1));
                    add(d, "entity_form", &ent.id, &ev);
                }
            }
        }
        if let Some(by) = ix.subj.get(&ent.id) {
            for (d, rows) in by.iter() {
                let c = &ix.coms[rows[0]];
                add(
                    d,
                    "subject_link",
                    &ent.id,
                    &format!("[{}/{}] {}", c.kind, c.status, c.text),
                );
            }
        }
        // a project whose name contains the entity's name links the project's records
        let in_name: Vec<Forms> = forms
            .iter()
            .filter_map(|g| Forms::new([*g], true, Bounds::Word))
            .collect();
        for pe in &ix.ents {
            if pe.type_id != "Project" || pe.id == ent.id || pe.name.is_empty() {
                continue;
            }
            let hit = in_name.iter().any(|p| p.search(&pe.name).is_some());
            if hit && let Some(by) = ix.subj.get(&pe.id) {
                for (d, rows) in by.iter() {
                    add(
                        d,
                        "project_name",
                        &pe.id,
                        &format!("project {}: {}", pe.name, ix.coms[rows[0]].text),
                    );
                }
            }
        }
    }
    for idv in &qids {
        for (d, x) in ix.docs.iter().enumerate() {
            let Some(i) = x.text.find(idv.as_str()) else {
                continue;
            };
            if !id_re().find_iter(&x.text).any(|m| m.as_str() == idv) {
                continue;
            }
            add(d, "qid", idv, &sentence_around(&x.text, i, i + idv.len()));
        }
    }
    if cand.is_empty() {
        return Block {
            text: String::new(),
            docs: Vec::new(),
            candidates: 0,
            edges: Vec::new(),
        };
    }
    let (mut scored, no_words) = score(ix, q, &qt, &cand, &persons, (&lo, &hi, wk), asof);
    // R10 order
    let pure_person = (!persons.is_empty() || !unresolved.is_empty())
        && no_words
        && topic_ents.is_empty()
        && qids.is_empty();
    order(ix, &mut scored, pure_person, &lo);
    render(ix, &scored, &persons, &unresolved, &topic_ents, &lo, &hi)
}

/// A candidate document's score, its index and its edges.
type Scored<'a> = Vec<(f64, usize, &'a Vec<Edge>)>;

/// R9: the score of each candidate document (its edge types' weights, the question words it holds, its age, the status of the
/// persons' rows in it), and whether the question has no scoring word left.
fn score<'a>(
    ix: &Index,
    q: &str,
    qt: &[String],
    cand: &'a Ordered<usize, Vec<Edge>>,
    persons: &Ordered<usize, String>,
    (lo, hi, wk): (&str, &str, &str),
    asof: NaiveDate,
) -> (Scored<'a>, bool) {
    static RESOLVED: OnceLock<Regex> = OnceLock::new();
    let mut qw: Ordered<String, f64> = qt.iter().map(|w| (w.clone(), ix.idf(w))).collect();
    let it = intent(q);
    for w in [
        "close",
        "closed",
        "finish",
        "finished",
        "resolve",
        "resolved",
        "outstanding",
        "hook",
        "owe",
        "owes",
    ] {
        qw.retain(|(k, _)| k != w);
    }
    let qwsum = {
        let s: f64 = qw.iter().map(|(_, v)| *v).sum();
        if s == 0.0 { 1.0 } else { s }
    };
    let resolved = RESOLVED.get_or_init(|| {
        Regex::new(r"(?im)^Status: (Resolved|Closed)|\bresolved\b").unwrap_or_else(|_| unreachable!())
    });
    let today = NaiveDate::parse_from_str(hi, "%Y-%m-%d").unwrap_or(asof);
    let mut scored: Scored<'a> = Vec::new();
    for (d, es) in cand {
        let x = &ix.docs[*d];
        let tl: HashSet<String> = toks(&x.title).into_iter().collect();
        let bt = &ix.sets[*d].toks;
        let mut ov = 0.0;
        for (w, v) in &qw {
            if bt.binary_search(&wh(w)).is_ok() || tl.contains(w) {
                ov += v * if tl.contains(w) { 2.0 } else { 1.0 };
            }
        }
        ov /= qwsum;
        let mut types: Ordered<&str, f64> = Vec::new();
        for ed in es {
            let w = weight(ed.typ);
            match types.iter_mut().find(|(k, _)| *k == ed.typ) {
                Some(x) => x.1 = x.1.max(w),
                None => types.push((ed.typ, w)),
            }
        }
        let base: f64 = types.iter().map(|(_, w)| *w).sum();
        let age = NaiveDate::parse_from_str(&x.date, "%Y-%m-%d").map_or(0, |dd| (today - dd).num_days());
        #[allow(clippy::cast_precision_loss)]
        let age = age as f64;
        let rec = if wk == "any" {
            1.0 / (1.0 + age / 60.0)
        } else {
            1.0 / (1.0 + age / 7.0)
                + if x.date.as_str() >= lo {
                    0.0
                } else if matches!(wk, "day" | "week" | "date") {
                    -6.0
                } else {
                    -2.0
                }
        };
        let mut st = 0.0;
        if let Some(it) = it {
            let rows: Vec<usize> = persons
                .iter()
                .flat_map(|(e, _)| {
                    let o = ix.own.get(e).map_or(&[][..], |b| b.get(*d));
                    let s = ix.stated.get(e).map_or(&[][..], |b| b.get(*d));
                    o.iter().chain(s.iter()).copied().collect::<Vec<_>>()
                })
                .collect();
            if it == "done" {
                if rows.iter().any(|r| ix.coms[*r].status == "done") {
                    st += 1.5;
                }
                if resolved.is_match(head(&x.text, 3000)) {
                    st += 1.0;
                }
            } else if rows
                .iter()
                .any(|r| matches!(ix.coms[*r].status.as_str(), "open" | "planned" | "blocked"))
            {
                st = 1.5;
            }
        }
        let s = base + 4.0 * ov + 2.0 * rec + st;
        scored.push((s, *d, es));
    }
    (scored, qw.is_empty())
}

/// R10: a question about persons only lists in-window documents with a person's own edge first, newest first; any other question by
/// score.
fn order(ix: &Index, scored: &mut [(f64, usize, &Vec<Edge>)], pure_person: bool, lo: &str) {
    if pure_person {
        let key = |z: &(f64, usize, &Vec<Edge>)| {
            let strong =
                z.2.iter()
                    .any(|e| matches!(e.typ, "participant" | "owner" | "stated"));
            let x = &ix.docs[z.1];
            let day: i64 = x.date.replace('-', "").parse().unwrap_or(0);
            (x.date.as_str() < lo, !strong, -day)
        };
        scored.sort_by_dyn(|a, b| {
            key(a)
                .cmp(&key(b))
                .then_with(|| b.0.total_cmp(&a.0))
                .then_with(|| ix.docs[a.1].id.cmp(&ix.docs[b.1].id))
        });
    } else {
        scored.sort_by_dyn(|a, b| {
            b.0.total_cmp(&a.0)
                .then_with(|| ix.docs[a.1].id.cmp(&ix.docs[b.1].id))
        });
    }
}

/// R11: the block's text within [`CAP`] bytes, the documents it lists and the edges it shows.
fn render(
    ix: &Index,
    scored: &[(f64, usize, &Vec<Edge>)],
    persons: &Ordered<usize, String>,
    unresolved: &[String],
    topic_ents: &Ordered<usize, String>,
    lo: &str,
    hi: &str,
) -> Block {
    let mut who: Vec<String> = persons.iter().map(|(e, _)| ix.ents[*e].name.clone()).collect();
    who.extend(unresolved.iter().cloned());
    who.extend(topic_ents.iter().map(|(_, f)| f.clone()));
    let mut out = format!(
        "Related documents not on this page ({}; {}..{hi}; {} candidates):\n",
        who.join(", "),
        if lo == "0000" { "any date" } else { lo },
        scored.len()
    );
    let mut docs = Vec::new();
    let mut used = Vec::new();
    for (_, d, es) in scored {
        let mut es2: Vec<&Edge> = es.iter().collect();
        es2.sort_by_dyn(|a, b| weight(b.typ).total_cmp(&weight(a.typ)));
        let mut tags: Vec<&str> = Vec::new();
        for ed in &es2 {
            if !tags.contains(&ed.typ) {
                tags.push(ed.typ);
            }
        }
        let rank = |t: &str| SHOW.iter().position(|x| *x == t).unwrap_or(SHOW.len());
        let mut prim = es2[0];
        for ed in &es2 {
            if rank(ed.typ) < rank(prim.typ) {
                prim = ed;
            }
        }
        let x = &ix.docs[*d];
        let shown: Vec<&str> = tags.iter().take(3).copied().collect();
        let mut ln = String::new();
        let _ = writeln!(
            ln,
            "- {} {} \"{}\" [{}] {}",
            x.id,
            tail_from(&x.date, 5),
            head(&x.title, 50),
            shown.join("+"),
            head(&prim.evidence, 80)
        );
        if out.len() + ln.len() > CAP {
            break;
        }
        out.push_str(&ln);
        docs.push(x.id.clone());
        let mut seen: Vec<&str> = Vec::new();
        for ed in &es2 {
            if shown.contains(&ed.typ) && !seen.contains(&ed.typ) {
                seen.push(ed.typ);
                used.push((ed.typ.to_string(), ed.src.clone(), x.id.clone()));
            }
        }
    }
    Block {
        text: out,
        docs,
        candidates: scored.len(),
        edges: used,
    }
}

// ---------------------------------------------------------------------------------------------------------------------------
// the backend side

/// The index of the last store read, by (database path, read token, anchors file length and time).
static INDEX: Mutex<Option<(String, Arc<Index>)>> = Mutex::new(None);

/// Drop the index this process holds, as a new process starts (tests of the disk cache, [`disk`]).
#[doc(hidden)]
pub fn forget_index() {
    if let Ok(mut g) = INDEX.lock() {
        *g = None;
    }
}

fn index_of(tks: &Tks) -> Result<Arc<Index>, TksError> {
    let key = tks.with_dispatcher(|x| {
        // as `documents.get`: a document the manifest holds and the tables do not yet (`poc.ingest_doc`) is written first
        if !x.tks.readonly {
            let _ = tks_engine::revisions::backfill(&x.tks.store, &x.tks.ws);
        }
        let anchors = x.tks.ws.corpus_dir.join("anchors").join("docs.json");
        let meta = std::fs::metadata(&anchors)
            .ok()
            .map(|m| (m.len(), m.modified().ok()));
        format!(
            "{}|{}|{meta:?}",
            x.tks.ws.db_path.display(),
            tks_engine::read::read_token(&x.tks.store).unwrap_or_default()
        )
    })?;
    if let Some((k, ix)) = INDEX.lock().ok().and_then(|g| g.clone())
        && k == key
    {
        return Ok(ix);
    }
    let ix = Arc::new(disk::load(tks)?);
    if let Ok(mut g) = INDEX.lock() {
        *g = Some((key, ix.clone()));
    }
    Ok(ix)
}

/// Whether `policies.recall.relational_block` is on for this workspace.
///
/// # Errors
/// A poisoned workspace handle.
pub fn enabled(tks: &Tks) -> Result<bool, TksError> {
    tks.with_dispatcher(|x| x.tks.ws.policies.relational_block)
}

/// [`RELATIONAL_OP`]: `{question, as_of?, page: [doc ids], rules?: "v5" | "v5.1", force?: bool}` -> `null` while the switch is off
/// (unless `force`), else `{text, docs, candidates, bytes, edges}`.
///
/// # Errors
/// `INVALID_REQUEST` without a question or with unknown rules; a store error as `INTERNAL`.
pub fn relational(tks: &Tks, req: &Value) -> Result<Value, TksError> {
    let force = req.get("force").and_then(Value::as_bool).unwrap_or(false);
    if !force && !enabled(tks)? {
        return Ok(Value::Null);
    }
    let q = req.get("question").and_then(Value::as_str).unwrap_or("").trim();
    if q.is_empty() {
        return Err(TksError::new(
            ErrorCode::InvalidRequest,
            "recall.relational: question is required",
        ));
    }
    let rules = match req.get("rules").and_then(Value::as_str) {
        None => DEFAULT_RULES,
        Some(r) => Rules::parse(r).ok_or_else(|| {
            TksError::new(
                ErrorCode::InvalidRequest,
                format!("recall.relational: unknown rules {r:?}"),
            )
        })?,
    };
    let asof = req
        .get("as_of")
        .and_then(Value::as_str)
        .and_then(|d| NaiveDate::parse_from_str(head(d, 10), "%Y-%m-%d").ok())
        .or_else(|| super::today_of(None))
        .ok_or_else(|| TksError::new(ErrorCode::Internal, "recall.relational: no date"))?;
    let page: Vec<String> = req
        .get("page")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(|d| d.trim_end_matches(".md").to_string())
        .collect();
    let reader = tks.with_dispatcher(|x| x.tks.ws.policies.owner.clone())?;
    let ix = index_of(tks)?;
    let b = build(&ix, q, asof, &page, reader.as_deref(), rules);
    Ok(json!({
        "text": b.text,
        "docs": b.docs,
        "candidates": b.candidates,
        "bytes": b.text.len(),
        "edges": b.edges.iter().map(|(t, s, d)| json!({"type": t, "src": s, "doc": d})).collect::<Vec<_>>(),
    }))
}
