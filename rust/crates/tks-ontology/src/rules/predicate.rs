//! Predicate precision rules of the fact validator (port of `tks/predicate_rules.py`, decisions GQ-5, GQ-6, GQ-10). Pure functions
//! on the quote. See the reference module docstring for the rules.

use crate::rules::pystr::int_digits;
use chrono::NaiveDate;
use std::sync::OnceLock;
use tks_dates::pyre::{Caps, Regex};
use tks_textnorm::loose_key;

/// GQ-5 forward cues: the left end waits for the right end.
pub const FORWARD_CUES: &[&str] = &[
    r"after",
    r"following(?: the)?(?: completion of)?",
    r"blocked (?:by|on)",
    r"waiting (?:on|for)",
    r"gated (?:on|by)",
    r"can ?not (?:\w+ ){0,3}(?:without|until|before)",
    r"cant (?:\w+ ){0,3}(?:without|until|before)",
    r"only (?:proceed |start |launch |begin )?after",
    r"pending",
];
/// GQ-5 reverse cues: the right end waits for the left end.
pub const REVERSE_CUES: &[&str] = &[
    r"blocks",
    r"blocking",
    r"contribut(?:es|ing|ed)? to",
    r"unblock(?:s|ing)?",
    r"(?:a )?prerequisite (?:for|of|to)",
    r"required (?:for|before)",
    r"needed (?:for|before)",
];
/// GQ-6 ownership words.
pub const OWN_MARKERS: &[&str] = &[
    r"owners?",
    r"owns?",
    r"owning",
    r"owned by",
    r"responsible for",
    r"assigned(?: to)?",
    r"takes? over",
    r"dri",
    r"lead(?:s|ing)? on",
];
/// GQ-6 relational connectives between the ownership word and the object.
pub const CONNECTIVES: &[&str] = &[
    r"related to",
    r"regarding",
    r"about",
    r"concerning",
    r"due to",
    r"caused by",
    r"in connection with",
    r"associated with",
    r"around",
    r"following",
    r"after",
];

/// GQ-10: a plan whose dates all lie more than a year before the document is history, not a current plan.
pub const STALE_PLAN_DAYS: i64 = 365;
pub const FLAG_STALE_PLAN: &str = "stale_plan";
pub const FLAG_FROM_USES: &str = "predicate_from:uses";
pub const FLAG_OWNS_MISMATCH: &str = "owns_object_mismatch";

struct Rx {
    fwd: Regex,
    rev: Regex,
    own: Regex,
    conn: Regex,
    year: Regex,
    mdy: Regex,
}

fn words_rx(words: &[&str]) -> Regex {
    let p = format!("(?<![a-z0-9])(?:{})(?![a-z0-9])", words.join("|"));
    Regex::new_py(&p, false).unwrap_or_else(|_| Regex::never())
}

fn rx() -> &'static Rx {
    static CELL: OnceLock<Rx> = OnceLock::new();
    CELL.get_or_init(|| Rx {
        fwd: words_rx(FORWARD_CUES),
        rev: words_rx(REVERSE_CUES),
        own: words_rx(OWN_MARKERS),
        conn: words_rx(CONNECTIVES),
        year: Regex::new_py(r"(?<!\d)(?:19|20)\d\d(?!\d)", false).unwrap_or_else(|_| Regex::never()),
        mdy: Regex::new_py(r"(?<![\d/])\d{1,2}/\d{1,2}/(\d{2}|\d{4})(?![\d/])", false)
            .unwrap_or_else(|_| Regex::never()),
    })
}

fn chars(s: &str) -> Vec<char> {
    s.chars().collect()
}

fn word_edge(c: Option<&char>) -> bool {
    !c.is_some_and(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
}

/// `_find`: `(start, end)` of the first form found in the loose-keyed text (whole words), or `None`.
fn find_form<'a, I>(hay: &[char], forms: I) -> Option<(usize, usize)>
where
    I: IntoIterator<Item = &'a str>,
{
    let mut best: Option<(usize, usize)> = None;
    for f in forms {
        let k = chars(&loose_key(f, false));
        if k.is_empty() || k.len() > hay.len() {
            continue;
        }
        for s in 0..=hay.len() - k.len() {
            if hay[s..s + k.len()] == k[..]
                && (s == 0 || word_edge(hay.get(s - 1)))
                && word_edge(hay.get(s + k.len()))
            {
                if best.is_none_or(|b| s < b.0) {
                    best = Some((s, s + k.len()));
                }
                break;
            }
        }
    }
    best
}

/// The answer of [`depends_rewrite`]: `swap` = the OBJECT depends on the subject (rewritten `object depends_on subject`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rewrite {
    pub swap: bool,
    pub cue: String,
}

fn text_of(t: &[char], m: &Caps) -> String {
    t[m.start()..m.end()].iter().collect()
}

/// `depends_rewrite(quote, subject_forms, object_forms)` (GQ-5): the quote states `subject uses object` as an order / prerequisite.
#[must_use]
pub fn depends_rewrite<'a, S, O>(quote: &str, subject_forms: S, object_forms: O) -> Option<Rewrite>
where
    S: IntoIterator<Item = &'a str>,
    O: IntoIterator<Item = &'a str>,
{
    let q = chars(&loose_key(quote, false));
    let s = find_form(&q, subject_forms)?;
    let o = find_form(&q, object_forms)?;
    if s.0 < o.1 && o.0 < s.1 {
        return None;
    }
    let (left, right) = if s.0 < o.0 { (s, o) } else { (o, s) };
    let between = &q[left.1..right.0];
    let r = rx();
    let (fwd, rev) = (r.fwd.search(between), r.rev.search(between));
    let (m, is_fwd) = match (fwd, rev) {
        (None, None) => return None,
        (Some(f), None) => (f, true),
        (None, Some(v)) => (v, false),
        (Some(f), Some(v)) => {
            if v.start() < f.start() {
                (v, false)
            } else {
                (f, true)
            }
        }
    };
    let left_depends = is_fwd;
    let subject_left = left == s;
    Some(Rewrite {
        swap: left_depends != subject_left,
        cue: text_of(between, &m),
    })
}

/// `owns_mismatch(quote, object_forms)` (GQ-6): why an `owns` quote does not name its object as the thing owned, else `None`.
#[must_use]
pub fn owns_mismatch<'a, O>(quote: &str, object_forms: O) -> Option<String>
where
    O: IntoIterator<Item = &'a str>,
{
    let q = chars(&loose_key(quote, false));
    let o = find_form(&q, object_forms)?;
    let r = rx();
    let own = r.own.search(&q)?;
    if own.end() <= o.0
        && let Some(c) = r.conn.search_from(&q[..o.0], own.end())
    {
        let cue = text_of(&q, &c);
        return Some(format!(
            "the quote owns something {} the object, not the object",
            crate::py_repr(&cue)
        ));
    }
    None
}

/// `datetime.date.fromisoformat(s[:10])` of Python 3.9: exactly `YYYY-MM-DD` with ASCII digits.
fn from_iso(s: &str) -> Option<NaiveDate> {
    let c: Vec<char> = s.chars().take(10).collect();
    if c.len() != 10 || c[4] != '-' || c[7] != '-' {
        return None;
    }
    let num = |a: usize, b: usize| -> Option<u32> {
        let t: String = c[a..b].iter().collect();
        if t.chars().all(|x| x.is_ascii_digit()) {
            t.parse().ok()
        } else {
            None
        }
    };
    let y = i32::try_from(num(0, 4)?).ok()?;
    if y < 1 {
        return None;
    }
    NaiveDate::from_ymd_opt(y, num(5, 7)?, num(8, 10)?)
}

/// `stale_plan(quote, object_iso, anchor)` (GQ-10): why a `status` / `target_date` fact is a row of an old plan, or `None`. `anchor` is
/// the document date.
#[must_use]
pub fn stale_plan(quote: &str, object_iso: Option<&str>, anchor: Option<NaiveDate>) -> Option<String> {
    let anchor = anchor?;
    let q = chars(quote);
    let r = rx();
    let mut years: Vec<i64> = r
        .year
        .find_all(&q)
        .iter()
        .filter_map(|m| int_digits(&text_of(&q, m)))
        .collect();
    for m in r.mdy.find_all(&q) {
        if let Some(g) = m.span(1).map(|(a, b)| q[a..b].iter().collect::<String>())
            && let Some(y) = int_digits(&g)
        {
            years.push(y + if g.chars().count() == 2 { 2000 } else { 0 });
        }
    }
    let mut latest = object_iso.and_then(from_iso);
    if let Some(y) = years.iter().max() {
        // `datetime.date(max(years), 12, 31)`: a year outside 1..9999 is the reference's ValueError, which never happens for 19xx / 20xx
        let yd = NaiveDate::from_ymd_opt(i32::try_from(*y).ok()?, 12, 31)?;
        latest = Some(latest.map_or(yd, |l| l.max(yd)));
    }
    let latest = latest?;
    if (anchor - latest).num_days() <= STALE_PLAN_DAYS {
        return None;
    }
    Some(format!(
        "every date of the fact is more than {STALE_PLAN_DAYS} days before the document ({} < {})",
        latest.format("%Y-%m-%d"),
        anchor.format("%Y-%m-%d")
    ))
}
