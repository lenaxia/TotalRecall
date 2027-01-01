//! Anchored relative dates (DECISIONS RX-1): due phrases whose day depends on another day, `the Friday after the holiday week`,
//! `the Monday following Labor Day`, `the week after next`, `end of the following week`, `after the holidays`.
//!
//! The day is computed from the anchor (the day the phrase was written) and a holiday [`Calendar`] of RULES, never of years:
//! `MM-DD`, `<1st..5th|last> <weekday> of <month>`, either shifted by `+N` / `-N` days. The default calendar is
//! `data/holidays.json`; a workspace replaces it with `config/holidays.json` ([`install_for`]). Pure apart from that one
//! process-wide calendar ([`calendar`] / [`set_calendar`]).
//!
//! Shapes ([`Calendar::find`] gives their spans, [`Calendar::resolve`] the day):
//! * `[the] <weekday> after|following|before|of <ref>`: the first such weekday after the end of `<ref>`, the last one before its
//!   start, or the one inside its week;
//! * `[the] [end of the] week after|following|before|of <ref>`: that week as a span (the end of it: its Friday);
//! * `after|before <ref>`: the first working day after the reference period (the last one before it), a lower bound: low confidence;
//! * `the <weekday> after next`, `the week after next`, `end of the following week`, `a week from <weekday>`.
//!
//! `<ref>` is a named holiday (its day; `<name> week` / `break` / `weekend`: its week), the generic `the holidays` / `the holiday
//! week` / `holiday season` / `holiday break` (the nearest major holiday that is not over at the anchor), or `next week` /
//! `this week` / `the following week`. A named or week reference resolves with confidence `high`; a generic holiday reference
//! `medium` when the next major holiday is at least two weeks later than the chosen one and it starts within 60 days, `low`
//! otherwise. A result before the anchor is `None`.

use crate::pyre::Regex;
use chrono::{Datelike, Duration, NaiveDate};
use serde_json::Value;
use std::path::Path;
use std::sync::{Arc, OnceLock, RwLock};
use tks_core::SortDyn;

/// The default calendar (`data/holidays.json`).
pub const DEFAULT_CALENDAR_JSON: &str = include_str!(concat!(env!("OUT_DIR"), "/holidays.json"));
/// The workspace file that replaces the default calendar, under the workspace root.
pub const WORKSPACE_FILE: &str = "config/holidays.json";
/// Its name in the configuration directory ([`tks_core::config_dir`]).
pub const CONFIG_FILE: &str = "holidays.json";

/// A day rule of a holiday.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DayRule {
    /// month, day
    Fixed(u32, u32),
    /// month, weekday (0 = Monday), n (1..=5; -1 = last)
    Nth(u32, u32, i32),
}

/// One holiday: a rule plus a day offset (`4th thu of nov +1`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DayOf {
    pub rule: DayRule,
    pub offset: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Holiday {
    pub name: String,
    /// lower-case names it is written as (the name itself first)
    pub names: Vec<String>,
    pub date: DayOf,
    /// the last day of a multi-day period (the first such day on or after `date`)
    pub through: Option<DayOf>,
    pub major: bool,
}

/// A period `[start, end]` that a reference names, and how sure the choice is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Span {
    start: NaiveDate,
    end: NaiveDate,
    confidence: &'static str,
}

/// A resolved anchored phrase.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AnchoredDay {
    /// the day (a span: its first day)
    pub iso: String,
    /// the last day of a span (`the week after Thanksgiving`)
    pub end: Option<String>,
    /// `high` | `medium` | `low`
    pub confidence: &'static str,
    /// `weekday_after`, `weekday_before`, `weekday_of`, `week_after`, `week_before`, `week_of_ref`, `end_of_week_after`, ...
    pub rule: String,
    /// the holiday the phrase refers to
    pub holiday: Option<String>,
}

/// The shape of a phrase that names a day (`the Friday after X`, `the week after next`).
pub const SHAPE_DAY: &str = "anchored";
/// The shape of a bound (`after X`, `before X`): a lower or upper limit, not a deadline day.
pub const SHAPE_BOUND: &str = "anchored_bound";

const WD: &str = "monday|tuesday|wednesday|thursday|friday|saturday|sunday|mon|tues|tue|weds|wed|thurs|thur|thu|fri|sat|sun";
const GEN: &str = r"holiday\s+(?:week|season|break|period|weekend)|holidays";

struct Rx {
    weekday_rel: Regex,
    week_rel: Regex,
    bare: Regex,
    after_next_wd: Regex,
    after_next_week: Regex,
    following_eow: Regex,
    week_from: Regex,
}

/// A holiday calendar with its compiled phrase patterns.
pub struct Calendar {
    pub holidays: Vec<Holiday>,
    rx: Rx,
}

impl std::fmt::Debug for Calendar {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Calendar")
            .field("holidays", &self.holidays.len())
            .finish_non_exhaustive()
    }
}

fn escape(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        if c == '\'' || c == '\u{2019}' {
            out.push_str("['\u{2019}]");
        } else if c == ' ' || c == '-' {
            out.push_str(r"[\s-]+");
        } else if c.is_alphanumeric() {
            out.push(c);
        } else {
            out.push('\\');
            out.push(c);
        }
    }
    out
}

fn weekday_index(w: &str) -> Option<u32> {
    let w = w.to_lowercase();
    let w = w.trim_end_matches('.');
    Some(match w {
        "mon" | "monday" => 0,
        "tue" | "tues" | "tuesday" => 1,
        "wed" | "weds" | "wednesday" => 2,
        "thu" | "thur" | "thurs" | "thursday" => 3,
        "fri" | "friday" => 4,
        "sat" | "saturday" => 5,
        "sun" | "sunday" => 6,
        _ => return None,
    })
}

fn month_index(m: &str) -> Option<u32> {
    let m = m.to_lowercase();
    let k: String = m.chars().take(3).collect();
    Some(match k.as_str() {
        "jan" => 1,
        "feb" => 2,
        "mar" => 3,
        "apr" => 4,
        "may" => 5,
        "jun" => 6,
        "jul" => 7,
        "aug" => 8,
        "sep" => 9,
        "oct" => 10,
        "nov" => 11,
        "dec" => 12,
        _ => return None,
    })
}

/// Parse a day rule: `MM-DD` or `<ord> <weekday> of <month>`, then an optional `+N` / `-N`.
pub fn parse_day_of(s: &str) -> Result<DayOf, String> {
    let words: Vec<&str> = s.split_whitespace().collect();
    let (body, offset) = match words.last() {
        Some(w)
            if (w.starts_with('+') || w.starts_with('-'))
                && w.len() > 1
                && w[1..].chars().all(|c| c.is_ascii_digit()) =>
        {
            (
                &words[..words.len() - 1],
                w.parse::<i64>().map_err(|e| e.to_string())?,
            )
        }
        _ => (&words[..], 0),
    };
    let bad = || format!("unreadable holiday rule {s:?}");
    let rule = match body {
        [md] => {
            let (m, d) = md.split_once('-').ok_or_else(bad)?;
            let (m, d) = (
                m.parse::<u32>().map_err(|_| bad())?,
                d.parse::<u32>().map_err(|_| bad())?,
            );
            if NaiveDate::from_ymd_opt(2024, m, d).is_none() {
                return Err(bad());
            }
            DayRule::Fixed(m, d)
        }
        [ord, wd, of, mon] if of.eq_ignore_ascii_case("of") => {
            let n = match ord.to_lowercase().as_str() {
                "1st" | "first" => 1,
                "2nd" | "second" => 2,
                "3rd" | "third" => 3,
                "4th" | "fourth" => 4,
                "5th" | "fifth" => 5,
                "last" => -1,
                _ => return Err(bad()),
            };
            DayRule::Nth(
                month_index(mon).ok_or_else(bad)?,
                weekday_index(wd).ok_or_else(bad)?,
                n,
            )
        }
        _ => return Err(bad()),
    };
    Ok(DayOf { rule, offset })
}

impl DayOf {
    /// The day in year `y` (`None`: a 5th weekday the month does not have, or a year outside the calendar).
    #[must_use]
    pub fn in_year(&self, y: i32) -> Option<NaiveDate> {
        let base = match self.rule {
            DayRule::Fixed(m, d) => NaiveDate::from_ymd_opt(y, m, d)?,
            DayRule::Nth(m, wd, n) if n > 0 => {
                let first = NaiveDate::from_ymd_opt(y, m, 1)?;
                let lead = (i64::from(wd) - i64::from(first.weekday().num_days_from_monday())).rem_euclid(7);
                let d = first + Duration::days(lead + 7 * i64::from(n - 1));
                if d.month() != m {
                    return None;
                }
                d
            }
            DayRule::Nth(m, wd, _) => {
                let (ny, nm) = if m == 12 { (y + 1, 1) } else { (y, m + 1) };
                let last = NaiveDate::from_ymd_opt(ny, nm, 1)? - Duration::days(1);
                let back = (i64::from(last.weekday().num_days_from_monday()) - i64::from(wd)).rem_euclid(7);
                last - Duration::days(back)
            }
        };
        base.checked_add_signed(Duration::days(self.offset))
    }
}

fn monday_of(d: NaiveDate) -> NaiveDate {
    d - Duration::days(i64::from(d.weekday().num_days_from_monday()))
}

fn weekday_on_or_after(d: NaiveDate, wd: u32) -> NaiveDate {
    d + Duration::days((i64::from(wd) - i64::from(d.weekday().num_days_from_monday())).rem_euclid(7))
}

fn weekday_on_or_before(d: NaiveDate, wd: u32) -> NaiveDate {
    d - Duration::days((i64::from(d.weekday().num_days_from_monday()) - i64::from(wd)).rem_euclid(7))
}

/// The first working day (Monday to Friday) after `d`.
fn working_day_after(d: NaiveDate) -> NaiveDate {
    let mut x = d + Duration::days(1);
    while x.weekday().num_days_from_monday() >= 5 {
        x += Duration::days(1);
    }
    x
}

fn working_day_before(d: NaiveDate) -> NaiveDate {
    let mut x = d - Duration::days(1);
    while x.weekday().num_days_from_monday() >= 5 {
        x -= Duration::days(1);
    }
    x
}

impl Holiday {
    /// The holiday's period in year `y`: its day (or its days through `through`); `week`: Monday of its first week to Sunday of its
    /// last week.
    fn period(&self, y: i32, week: bool) -> Option<(NaiveDate, NaiveDate)> {
        let s = self.date.in_year(y)?;
        let e = match &self.through {
            Some(t) => {
                let same = t.in_year(y)?;
                if same >= s { same } else { t.in_year(y + 1)? }
            }
            None => s,
        };
        Some(if week {
            (monday_of(s), monday_of(e) + Duration::days(6))
        } else {
            (s, e)
        })
    }
}

impl Calendar {
    /// The default calendar (`data/holidays.json`).
    ///
    /// # Panics
    /// Never: a unit test proves the shipped file parses.
    #[must_use]
    pub fn default_calendar() -> Self {
        Self::from_json(DEFAULT_CALENDAR_JSON).unwrap_or_else(|_| Self::new(Vec::new()))
    }

    /// Parse a calendar file: `{"holidays": [{"name", "aliases"?, "date", "through"?, "major"?}]}`. D32: every value of the wrong
    /// type is refused the same way (`aliases` a list of strings, `through` a rule, `major` a boolean), naming the file and the key,
    /// never the value (`holidays.json holidays[2].through is not a holiday rule`).
    pub fn from_json(text: &str) -> Result<Self, String> {
        const F: &str = "holidays.json";
        let v: Value = tks_core::json::parse_str(text).map_err(|_| format!("{F} is not valid JSON"))?;
        let Some(top) = v.as_object() else {
            return Err(format!("{F} must hold an object"));
        };
        let list = match top.get("holidays") {
            Some(Value::Array(a)) => a,
            Some(_) => return Err(format!("{F} holidays must be a list")),
            None => return Err(format!("{F} needs a holidays list")),
        };
        let mut out = Vec::new();
        for (i, h) in list.iter().enumerate() {
            let key = format!("holidays[{i}]");
            let Some(h) = h.as_object() else {
                return Err(format!("{F} {key} must be an object"));
            };
            let name = match h.get("name") {
                Some(Value::String(n)) if !n.trim().is_empty() => n,
                Some(Value::String(_)) => return Err(format!("{F} {key}.name must not be blank")),
                Some(_) => return Err(format!("{F} {key}.name must be a string")),
                None => return Err(format!("{F} {key} needs a name")),
            };
            let mut names = vec![name.to_lowercase()];
            let aliases = tks_core::config_dir::strings(h, F, "aliases")
                .map_err(|e| e.replacen(&format!("{F} "), &format!("{F} {key}."), 1))?;
            for a in aliases.unwrap_or_default() {
                let a = a.trim().to_lowercase();
                if !a.is_empty() && !names.contains(&a) {
                    names.push(a);
                }
            }
            let rule = |k: &str| -> Result<Option<DayOf>, String> {
                match h.get(k) {
                    None => Ok(None),
                    Some(Value::String(r)) => parse_day_of(r)
                        .map(Some)
                        .map_err(|_| format!("{F} {key}.{k} is not a holiday rule")),
                    Some(_) => Err(format!("{F} {key}.{k} must be a string")),
                }
            };
            let date = rule("date")?.ok_or_else(|| format!("{F} {key} needs a date"))?;
            let through = rule("through")?;
            let major = match h.get("major") {
                None => false,
                Some(Value::Bool(b)) => *b,
                Some(_) => return Err(format!("{F} {key}.major must be true or false")),
            };
            out.push(Holiday {
                name: name.clone(),
                names,
                date,
                through,
                major,
            });
        }
        Ok(Self::new(out))
    }

    /// A calendar of these holidays.
    #[must_use]
    pub fn new(holidays: Vec<Holiday>) -> Self {
        let mut names: Vec<String> = holidays.iter().flat_map(|h| h.names.iter().cloned()).collect();
        names.sort_by_key_dyn(|n| std::cmp::Reverse(n.chars().count()));
        let alternatives = if names.is_empty() {
            r"(?!x)x".to_string()
        } else {
            names.iter().map(|n| escape(n)).collect::<Vec<_>>().join("|")
        };
        // the reference: a generic holiday phrase, a named holiday (`week` / `break` / `weekend`: its week), or a relative week
        let reff = format!(
            r"(?P<ref>(?:the\s+)?(?:(?P<gen>{GEN})|(?P<name>{alternatives})(?:\s+(?P<nsuf>week|break|weekend|holidays|holiday))?|(?P<rw>next|this|the\s+following|following|the\s+coming|coming)\s+week)(?![A-Za-z]))"
        );
        let c = |p: &str| Regex::new(p, true).unwrap_or_else(|_| Regex::never());
        let rx = Rx {
            weekday_rel: c(&format!(
                r"\b(?:the\s+)?(?P<wd>{WD}|day)\.?\s+(?P<rel>after|following|before|of)\s+{reff}"
            )),
            week_rel: c(&format!(
                r"\b(?:the\s+)?(?:(?P<eow>end\s+of\s+(?:the\s+)?)week|week)\s+(?P<rel>after|following|before|of)\s+{reff}"
            )),
            bare: c(&format!(r"\b(?P<rel>after|before)\s+{reff}")),
            after_next_wd: c(&format!(r"\b(?:the\s+)?(?P<wd>{WD})\.?\s+after\s+next\b")),
            after_next_week: c(r"\b(?:the\s+)?(?:(?P<eow>end\s+of\s+(?:the\s+)?)week|week)\s+after\s+next\b"),
            following_eow: c(r"\b(?:the\s+)?end\s+of\s+(?:the\s+)?following\s+week\b"),
            week_from: c(&format!(r"\ba\s+week\s+from\s+(?P<wd>{WD}|today|tomorrow)\b")),
        };
        Self { holidays, rx }
    }

    fn patterns(&self) -> [(&'static str, &Regex); 7] {
        let r = &self.rx;
        [
            (SHAPE_DAY, &r.weekday_rel),
            (SHAPE_DAY, &r.week_rel),
            (SHAPE_DAY, &r.after_next_wd),
            (SHAPE_DAY, &r.after_next_week),
            (SHAPE_DAY, &r.following_eow),
            (SHAPE_DAY, &r.week_from),
            (SHAPE_BOUND, &r.bare),
        ]
    }

    /// Every anchored phrase in `t` (code point offsets and shape: [`SHAPE_DAY`] or [`SHAPE_BOUND`]), longest first at one position,
    /// no overlaps.
    #[must_use]
    pub fn find(&self, t: &[char]) -> Vec<(usize, usize, &'static str)> {
        let mut found: Vec<(usize, usize, &'static str)> = Vec::new();
        for (shape, rg) in self.patterns() {
            for m in rg.find_all(t) {
                found.push((m.start(), m.end(), shape));
            }
        }
        found.sort_by_key_dyn(|&(s, e, _)| (s, std::cmp::Reverse(e - s)));
        let mut out: Vec<(usize, usize, &'static str)> = Vec::new();
        for f in found {
            if out.last().is_none_or(|&(_, le, _)| f.0 >= le) {
                out.push(f);
            }
        }
        out
    }

    /// The period a reference names, seen from `anchor`.
    #[allow(clippy::many_single_char_names)] // the text and the match, as everywhere in this crate
    fn reference(
        &self,
        rg: &Regex,
        t: &[char],
        m: &crate::pyre::Caps,
        anchor: NaiveDate,
        week: bool,
    ) -> Option<(Span, Option<String>)> {
        if let Some(rw) = rg.named(t, m, "rw") {
            let this = rw.eq_ignore_ascii_case("this");
            let mon = monday_of(anchor) + Duration::days(if this { 0 } else { 7 });
            return Some((
                Span {
                    start: mon,
                    end: mon + Duration::days(6),
                    confidence: "high",
                },
                None,
            ));
        }
        if let Some(n) = rg.named(t, m, "name") {
            let key = n
                .to_lowercase()
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
                .replace('\u{2019}', "'");
            let norm = |x: &str| {
                x.split(|c: char| c.is_whitespace() || c == '-')
                    .filter(|w| !w.is_empty())
                    .collect::<Vec<_>>()
                    .join(" ")
            };
            let h = self
                .holidays
                .iter()
                .find(|h| h.names.iter().any(|x| norm(x) == norm(&key)))?;
            let as_week = week
                || rg
                    .named(t, m, "nsuf")
                    .is_some_and(|s| !s.to_lowercase().starts_with("holiday"));
            // the occurrence that is not over at the anchor
            for y in [anchor.year() - 1, anchor.year(), anchor.year() + 1] {
                if let Some((s, e)) = h.period(y, as_week)
                    && e >= anchor
                {
                    return Some((
                        Span {
                            start: s,
                            end: e,
                            confidence: "high",
                        },
                        Some(h.name.clone()),
                    ));
                }
            }
            return None;
        }
        let g = rg.named(t, m, "gen")?.to_lowercase();
        // `the holiday week` (singular) is the week of the holiday day; `the holidays` / `holiday season` / `break` its whole period
        let only_week = g.starts_with("holiday") && g.contains("week");
        // `the holidays` / `holiday season` / `holiday break`: a season (a major holiday with a `through` day) when the calendar has one
        let seasons = !only_week && self.holidays.iter().any(|h| h.major && h.through.is_some());
        let mut cands: Vec<(NaiveDate, NaiveDate, &Holiday)> = Vec::new();
        for h in self
            .holidays
            .iter()
            .filter(|h| h.major && (!seasons || h.through.is_some()))
        {
            for y in [anchor.year() - 1, anchor.year(), anchor.year() + 1] {
                let p = if only_week {
                    h.date
                        .in_year(y)
                        .map(|d| (monday_of(d), monday_of(d) + Duration::days(6)))
                } else {
                    h.period(y, true)
                };
                if let Some((s, e)) = p.filter(|(_, e)| *e >= anchor) {
                    cands.push((s, e, h));
                }
            }
        }
        cands.sort_by_key_dyn(|c| c.0);
        let (s, e, h) = *cands.first()?;
        let next_far = cands.get(1).is_none_or(|n| (n.0 - s).num_days() >= 14);
        let near = (s - anchor).num_days() <= 60;
        let confidence = if next_far && near { "medium" } else { "low" };
        Some((
            Span {
                start: s,
                end: e,
                confidence,
            },
            Some(h.name.clone()),
        ))
    }

    /// Resolve an anchored phrase written on `anchor` (`None`: not this shape, no such reference, or a day before the anchor).
    #[must_use]
    #[allow(clippy::too_many_lines)] // one branch per shape
    pub fn resolve(&self, phrase: &str, anchor: NaiveDate) -> Option<AnchoredDay> {
        let t: Vec<char> = phrase.chars().collect();
        let r = &self.rx;
        let day = |d: NaiveDate, conf: &'static str, rule: &str, hol: Option<String>| AnchoredDay {
            iso: d.to_string(),
            end: None,
            confidence: conf,
            rule: rule.to_string(),
            holiday: hol,
        };
        let out = if let Some(m) = r.weekday_rel.search(&t) {
            let w = r.weekday_rel.named(&t, &m, "wd")?;
            let rel = r.weekday_rel.named(&t, &m, "rel")?.to_lowercase();
            let (sp, hol) = self.reference(&r.weekday_rel, &t, &m, anchor, rel == "of")?;
            if w.eq_ignore_ascii_case("day") {
                // `the day before X` / `the day after X`: the neighbouring day itself
                match rel.as_str() {
                    "before" => day(sp.start - Duration::days(1), sp.confidence, "day_before", hol),
                    "of" => return None,
                    _ => day(sp.end + Duration::days(1), sp.confidence, "day_after", hol),
                }
            } else {
                let wd = weekday_index(&w)?;
                match rel.as_str() {
                    "before" => day(
                        weekday_on_or_before(sp.start - Duration::days(1), wd),
                        sp.confidence,
                        "weekday_before",
                        hol,
                    ),
                    "of" => day(
                        monday_of(sp.start) + Duration::days(i64::from(wd)),
                        sp.confidence,
                        "weekday_of",
                        hol,
                    ),
                    _ => day(
                        weekday_on_or_after(sp.end + Duration::days(1), wd),
                        sp.confidence,
                        "weekday_after",
                        hol,
                    ),
                }
            }
        } else if let Some(m) = r.week_rel.search(&t) {
            let rel = r.week_rel.named(&t, &m, "rel")?.to_lowercase();
            let (sp, hol) = self.reference(&r.week_rel, &t, &m, anchor, false)?;
            let mon = match rel.as_str() {
                "before" => monday_of(sp.start) - Duration::days(7),
                "of" => monday_of(sp.start),
                _ => monday_of(sp.end) + Duration::days(7),
            };
            if r.week_rel.named(&t, &m, "eow").is_some() {
                day(
                    mon + Duration::days(4),
                    sp.confidence,
                    &format!("end_of_week_{rel}"),
                    hol,
                )
            } else {
                let mut d = day(mon, sp.confidence, &format!("week_{rel}"), hol);
                d.end = Some((mon + Duration::days(6)).to_string());
                d
            }
        } else if let Some(m) = r.after_next_wd.search(&t) {
            let wd = weekday_index(&r.after_next_wd.named(&t, &m, "wd")?)?;
            day(
                monday_of(anchor) + Duration::days(14 + i64::from(wd)),
                "high",
                "weekday_after_next",
                None,
            )
        } else if let Some(m) = r.after_next_week.search(&t) {
            let mon = monday_of(anchor) + Duration::days(14);
            if r.after_next_week.named(&t, &m, "eow").is_some() {
                day(mon + Duration::days(4), "high", "end_of_week_after_next", None)
            } else {
                let mut d = day(mon, "high", "week_after_next", None);
                d.end = Some((mon + Duration::days(6)).to_string());
                d
            }
        } else if r.following_eow.search(&t).is_some() {
            day(
                monday_of(anchor) + Duration::days(11),
                "medium",
                "end_of_following_week",
                None,
            )
        } else if let Some(m) = r.week_from.search(&t) {
            let w = r.week_from.named(&t, &m, "wd")?.to_lowercase();
            let base = match w.as_str() {
                "today" => anchor,
                "tomorrow" => anchor + Duration::days(1),
                _ => weekday_on_or_after(anchor + Duration::days(1), weekday_index(&w)?),
            };
            day(base + Duration::days(7), "high", "week_from", None)
        } else {
            let m = r.bare.search(&t)?;
            let rel = r.bare.named(&t, &m, "rel")?.to_lowercase();
            let (sp, hol) = self.reference(&r.bare, &t, &m, anchor, false)?;
            // a bound, not a deadline day: always low
            if rel == "before" {
                day(working_day_before(sp.start), "low", "before_ref", hol)
            } else {
                day(working_day_after(sp.end), "low", "after_ref", hol)
            }
        };
        (out.iso.as_str() >= anchor.to_string().as_str()).then_some(out)
    }
}

static CALENDAR: OnceLock<RwLock<Arc<Calendar>>> = OnceLock::new();

fn cell() -> &'static RwLock<Arc<Calendar>> {
    CALENDAR.get_or_init(|| RwLock::new(Arc::new(Calendar::default_calendar())))
}

/// The calendar in force (the default one until [`set_calendar`] / [`install_from_dir`]).
#[must_use]
pub fn calendar() -> Arc<Calendar> {
    cell()
        .read()
        .map_or_else(|p| Arc::clone(&p.into_inner()), |g| Arc::clone(&g))
}

/// Replace the calendar of this process.
pub fn set_calendar(c: Calendar) {
    let mut g = cell().write().unwrap_or_else(std::sync::PoisonError::into_inner);
    *g = Arc::new(c);
}

/// Install `<dir>/config/holidays.json` when it exists (`Ok(true)`); the default calendar stays otherwise ([`install_for`] with the
/// root only).
///
/// # Errors
/// A present file that does not parse or holds a wrong type.
pub fn install_from_dir(dir: &Path) -> Result<bool, String> {
    install_for(Some(dir), None)
}

/// Install the workspace's `holidays.json` when it exists (`Ok(true)`); the default calendar stays otherwise. D33: it is read from
/// `<root>/config`, else `<corpus>/config`; both holding it is a warning on stderr. D32: a present file that does not parse or holds
/// a wrong type is an error (`config/holidays.json <key> ...`) and changes nothing.
///
/// # Errors
/// A present file that does not parse or holds a wrong type.
pub fn install_for(root: Option<&Path>, corpus: Option<&Path>) -> Result<bool, String> {
    let Some(at) = tks_core::config_dir::locate(root, corpus, CONFIG_FILE) else {
        return Ok(false);
    };
    if let Some(w) = &at.warning {
        tks_core::config_dir::warn_once(w);
    }
    let text = tks_core::config_dir::read_text(&at.path, CONFIG_FILE).map_err(|e| format!("config/{e}"))?;
    set_calendar(Calendar::from_json(&text).map_err(|e| format!("config/{e}"))?);
    Ok(true)
}
