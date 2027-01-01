//! Short-horizon time adverbials (DECISIONS AC-6): is a due phrase one whose window closes within about a day of when it was said
//! (`in a few min`, `shortly`, `later today`, `tomorrow morning`, `after standup`, `when I get home`)? The word classes are data
//! (`data/horizons.json`): units, quantifiers, approximators, day parts, event nouns, the speaker's return clauses. The forms are
//! grammar, built here from those classes, and a phrase matches only when its WHOLE time expression is one of them: a weekday, a week,
//! a month, a date or an open future (`soon`, `next week`, `by Friday`) is never short-horizon. Pure; no clock.

use std::sync::OnceLock;

use regex::Regex;
use serde_json::Value;
use tks_core::SortDyn;

/// The word classes (`data/horizons.json`).
pub const HORIZONS_JSON: &str = include_str!(concat!(env!("OUT_DIR"), "/horizons.json"));

/// The grammatical form a short-horizon phrase has.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HorizonClass {
    /// `in N minutes`, `in a few min`, `in about 30`, `within an hour`
    Duration,
    /// `now`, `right away`, `shortly`, `in a bit`
    Immediate,
    /// `today`, `later today`, `tonight`, `tomorrow morning`, `EOD tomorrow`
    DayPart,
    /// `after standup`, `before the call`, `after today's ops meeting`
    Event,
    /// `when I get home`, `once I'm back in the office tomorrow`
    Return,
}

impl HorizonClass {
    /// The name of the class on the wire.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Duration => "duration",
            Self::Immediate => "immediate",
            Self::DayPart => "day_part",
            Self::Event => "event",
            Self::Return => "return",
        }
    }
}

/// A short-horizon phrase: its form and the days after the statement its window ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Horizon {
    pub class: HorizonClass,
    pub days: i64,
}

struct Grammar {
    leading: Regex,
    immediate: Vec<String>,
    day_parts: Vec<(String, i64)>,
    tail: Regex,
    duration: Regex,
    bare: Regex,
    event: Regex,
    event_np: Regex,
    clock: Regex,
    clock_bare: Regex,
    ret: Regex,
    coord: Regex,
    far: Regex,
    numerals: Vec<(String, f64)>,
    max_minutes: f64,
    bare_max: f64,
    days: [i64; 4],
}

fn strings(v: &Value, k: &str) -> Vec<String> {
    v.get(k)
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|x| x.as_str().map(str::to_lowercase))
                .collect()
        })
        .unwrap_or_default()
}

/// An alternation of literal phrases, longest first, each space a run of whitespace.
fn alt(words: &[String]) -> String {
    let mut w: Vec<&String> = words.iter().collect();
    w.sort_by_dyn(|a, b| b.len().cmp(&a.len()).then(a.cmp(b)));
    w.dedup();
    let parts: Vec<String> = w.iter().map(|x| regex::escape(x).replace(' ', r"\s+")).collect();
    format!("(?:{})", parts.join("|"))
}

fn int(v: &Value, k: &str, d: i64) -> i64 {
    v.get(k).and_then(Value::as_i64).unwrap_or(d)
}

fn grammar() -> Option<&'static Grammar> {
    static G: OnceLock<Option<Grammar>> = OnceLock::new();
    G.get_or_init(build).as_ref()
}

#[allow(clippy::cast_precision_loss)] // small configured integers
fn build() -> Option<Grammar> {
    {
        let v: Value = tks_core::json::parse_str(HORIZONS_JSON).unwrap_or(Value::Null);
        let units = v.get("units").cloned().unwrap_or(Value::Null);
        let unit = |k: &str| alt(&strings(&units, k));
        let approx = alt(&strings(&v, "approximators"));
        let quant = alt(&strings(&v, "quantifiers"));
        let mut day_parts = Vec::new();
        if let Some(m) = v.get("day_parts").and_then(Value::as_object) {
            for (d, words) in m {
                let d: i64 = d.parse().unwrap_or(0);
                for w in words.as_array().into_iter().flatten().filter_map(Value::as_str) {
                    day_parts.push((w.to_lowercase(), d));
                }
            }
        }
        let numerals = v
            .get("numerals")
            .and_then(Value::as_object)
            .map(|m| {
                m.iter()
                    .filter_map(|(k, n)| n.as_f64().map(|n| (k.to_lowercase(), n)))
                    .collect()
            })
            .unwrap_or_default();
        let tail_preps = alt(&strings(&v, "day_part_tail_preps"));
        let mods = int(&v, "event_modifiers_max", 2);
        let day_tail = alt(&strings(&v, "clock_day_parts"));
        let events = alt(&strings(&v, "events"));
        let coord: Vec<String> = strings(&v, "coordinators")
            .iter()
            .map(|c| {
                if c.chars().all(char::is_alphabetic) {
                    format!(r"\s+{}\s+", regex::escape(c))
                } else {
                    format!(r"\s*{}\s*", regex::escape(c))
                }
            })
            .collect();
        Some(Grammar {
            leading: Regex::new(&format!(r"^(?:{}\s+)", alt(&strings(&v, "leading_preps")))).ok()?,
            immediate: strings(&v, "immediate"),
            day_parts,
            // what may follow a day part: a time-qualifying prepositional phrase or a clock time
            tail: Regex::new(&format!(
                r"^(?:{tail_preps}\b.*|\d{{1,2}}(?::\d{{2}})?\s*(?:am|pm|a\.m\.|p\.m\.)?(?:\s+\w+)?)$"
            )).ok()?,
            duration: Regex::new(&format!(
                r"^(?:with)?in\s+(?:(?:the\s+)?next\s+)?(?:{approx}\s+)*(?:(?P<n>\d+(?:\.\d+)?)\s*-?\s*|(?P<q>{quant})\s+)?(?:(?P<s>{})|(?P<m>{})|(?P<h>{}))\b(?:\s+or\s+(?:so|two|three|\d+))?(?:\s+from\s+now)?$",
                unit("second"),
                unit("minute"),
                unit("hour")
            )).ok()?,
            bare: Regex::new(&format!(r"^in\s+(?:{approx}\s+)*(?P<n>\d{{1,3}})(?:\s+or\s+so)?$")).ok()?,
            event: Regex::new(&format!(
                r"^{}\s+(?:{}\s+)?(?:[\w:'-]+\s+){{0,{mods}}}?{events}(?:\s+{day_tail})?$",
                alt(&strings(&v, "event_preps")),
                alt(&strings(&v, "event_determiners")),
            )).ok()?,
            // a same-day event named by its day (`tomorrow's meeting`, `today's sync`)
            event_np: Regex::new(&format!(
                r"^(?:today'?s|tonight'?s|tomorrow'?s|this)\s+(?:[\w:'-]+\s+){{0,{mods}}}?{events}$"
            )).ok()?,
            // a clock time of today or tomorrow (`1pm today`, `9am tomorrow`)
            clock: Regex::new(&format!(
                r"^(?:\d{{1,2}}(?::\d{{2}})?\s*(?:am|pm|a\.m\.|p\.m\.)?|noon|midday)\s+{day_tail}$"
            )).ok()?,
            // C5 (asks-fix-a3): a bare clock time of the day it was said (`430`, `4:30`, `3pm`, `330pm today`, `3:15 pt`); without a colon
            // the hour is 1-12, so a year (`2030`) or a count is no time, and a bare `4` (no am/pm) is none
            clock_bare: Regex::new(&format!(
                r"^(?:(?:[01]?\d|2[0-3]):[0-5]\d\s*(?:{ampm})?|(?:1[0-2]|[1-9])[0-5]\d\s*(?:{ampm})?|(?:1[0-2]|[1-9])\s*(?:{ampm}))(?:\s+{zones})?(?:\s+(?:today|tonight))?$",
                ampm = r"am|pm|a\.m\.|p\.m\.",
                zones = alt(&strings(&v, "clock_zones")),
            )).ok()?,
            coord: Regex::new(&format!("(?:{})", coord.join("|"))).ok()?,
            far: Regex::new(&format!(r"\b{}(?:'?s)?\b", alt(&strings(&v, "far_words")))).ok()?,
            ret: Regex::new(&format!(
                r"^{}\s+(?:{}\s+)?(?:{}\s+)?{}(?:\s+{})?$",
                alt(&strings(&v, "return_conjunctions")),
                alt(&strings(&v, "return_subjects")),
                alt(&strings(&v, "return_verbs")),
                alt(&strings(&v, "return_places")),
                alt(&strings(&v, "return_tail"))
            )).ok()?,
            numerals,
            max_minutes: int(&v, "max_hours", 12) as f64 * 60.0,
            bare_max: int(&v, "bare_minutes_max", 90) as f64,
            days: [
                int(&v, "duration_days", 0),
                int(&v, "immediate_days", 0),
                int(&v, "event_days", 1),
                int(&v, "return_days", 1),
            ],
        })
    }
}

/// The phrase as the grammar reads it: lower case, typographic quotes folded, one space between words, no edge punctuation.
fn normal(phrase: &str) -> String {
    let p: String = phrase
        .chars()
        .map(|c| match c {
            '\u{2018}' | '\u{2019}' => '\'',
            '\u{201c}' | '\u{201d}' => '"',
            c => c,
        })
        .collect::<String>()
        .to_lowercase()
        .replace('~', " about ");
    let p = p.split_whitespace().collect::<Vec<_>>().join(" ");
    p.trim_matches(|c: char| !(c.is_alphanumeric() || c == '~' || c == '\''))
        .to_string()
}

/// Is `phrase` (a due phrase as it was written) a short-horizon time adverbial? `None` for any other phrase.
#[must_use]
pub fn short_horizon(phrase: &str) -> Option<Horizon> {
    let g = grammar()?;
    let full = normal(phrase);
    if full.is_empty() || full.chars().count() > 80 {
        return None;
    }
    if let Some(h) = one(g, &full) {
        return Some(h);
    }
    // a coordination of short-horizon parts is short-horizon; its window is its latest part's
    let parts: Vec<&str> = g
        .coord
        .split(&full)
        .map(str::trim)
        .filter(|x| !x.is_empty())
        .collect();
    if parts.len() < 2 {
        return None;
    }
    let mut out: Option<Horizon> = None;
    for p in parts {
        let h = one(g, p)?;
        if out.is_none_or(|o| h.days > o.days) {
            out = Some(h);
        }
    }
    out
}

fn one(g: &Grammar, p: &str) -> Option<Horizon> {
    match_one(g, p).or_else(|| {
        let s = g.leading.replace(p, "");
        if s != p && month_day_deadline(p, &s) {
            return None;
        }
        (s != p).then(|| match_one(g, &s)).flatten()
    })
}

/// debt7-fix CW-AF3: after a deadline preposition (`by`, `before`, `until`, `till`, `no later than`) four colon-less digits that read
/// as a month and a day (`by 1215`, `before 1130`: 10-12 then 01-31) are a date written without its slash (12/15), not a same-day
/// clock time; `at 1230`, `by 12:15`, `by 1215pm`, `by 1215 pt` and three digits (`by 430`) stay clock times.
fn month_day_deadline(phrase: &str, rest: &str) -> bool {
    let head = phrase[..phrase.len() - rest.len()].trim();
    let deadline = ["by", "before", "until", "till", "til", "no later than"].contains(&head);
    let b = rest.as_bytes();
    deadline
        && b.len() == 4
        && b.iter().all(u8::is_ascii_digit)
        && matches!(&rest[..2], "10" | "11" | "12")
        && matches!(rest[2..].parse::<u8>(), Ok(1..=31))
}

fn match_one(g: &Grammar, p: &str) -> Option<Horizon> {
    let h = |class, days| Some(Horizon { class, days });
    if g.immediate.iter().any(|w| w == p) {
        return h(HorizonClass::Immediate, g.days[1]);
    }
    // the longest day part the phrase begins with, then nothing or a time qualifier
    let mut best: Option<(usize, i64)> = None;
    for (w, d) in &g.day_parts {
        let rest = p.strip_prefix(w.as_str());
        let ok = match rest {
            Some("") => true,
            Some(r) if r.starts_with(' ') => g.tail.is_match(r.trim_start()),
            _ => false,
        };
        if ok && best.is_none_or(|b| w.len() > b.0) {
            best = Some((w.len(), *d));
        }
    }
    if let Some((_, d)) = best {
        return h(HorizonClass::DayPart, d);
    }
    if let Some(c) = g.duration.captures(p) {
        let n = if let Some(n) = c.name("n") {
            n.as_str().parse::<f64>().ok()?
        } else if let Some(q) = c.name("q") {
            let q = q.as_str().split_whitespace().collect::<Vec<_>>().join(" ");
            g.numerals.iter().find(|(k, _)| *k == q).map_or(
                if q.starts_with("half") || q == "a half" {
                    0.5
                } else {
                    3.0
                },
                |x| x.1,
            )
        } else {
            1.0
        };
        let minutes = if c.name("s").is_some() {
            n / 60.0
        } else if c.name("h").is_some() {
            n * 60.0
        } else {
            n
        };
        return (minutes <= g.max_minutes).then_some(Horizon {
            class: HorizonClass::Duration,
            days: g.days[0],
        });
    }
    if let Some(c) = g.bare.captures(p) {
        let n: f64 = c.name("n")?.as_str().parse().ok()?;
        return (n > 0.0 && n <= g.bare_max).then_some(Horizon {
            class: HorizonClass::Duration,
            days: g.days[0],
        });
    }
    if g.clock.is_match(p) {
        return h(HorizonClass::DayPart, i64::from(p.contains("tomorrow")));
    }
    if g.clock_bare.is_match(p) {
        return h(HorizonClass::DayPart, 0);
    }
    if (g.event.is_match(p) || g.event_np.is_match(p)) && !g.far.is_match(p) {
        return h(HorizonClass::Event, g.days[2]);
    }
    if g.ret.is_match(p) {
        return h(HorizonClass::Return, g.days[3]);
    }
    None
}

#[cfg(test)]
#[path = "tests_horizon.rs"]
mod tests;
