//! DQ-1 (blind audit #6 W7-08, a DEV set): the rows a date-anchored question needs that no word search ranks, brought by their date
//! the way DR-2 brings a person's availability.
//!
//! * A question that asks WHEN a period is (`When are the block days ...?`, `When is the change freeze?`): the period rows of the
//!   documents the question matched, a row that states a period with its dates (`Quiet window from 4/06 to 4/17`,
//!   `Lab days run May 11 through May 22`), whether or not it shares a word with the question. The page otherwise shows
//!   the sibling that names the period without its dates (`... limited by the holiday window`).
//! * A question that asks what happens ON a day (`What is due on 12/21?`, `What happened on March 4?`): the rows whose own date (due
//!   day, or a span that holds it) is that day or the next or previous one, not only the rows of a document dated that day (RC-10).
//!
//! Both are candidate lists like every other search of the recall: they join the pool with [`W_DATED`], and coverage and rank fusion
//! place them; at most [`KEEP`] rows each, in a fixed order (sharing a question word first, then the document's rank or the nearest
//! date, then the row id), so a page is the same on every run.

use super::{Run, commitment_rows, s, stem, terms_of, toks};
use chrono::NaiveDate;
use regex::Regex;
use serde_json::{Value, json};
use std::collections::HashSet;
use std::sync::OnceLock;
use tks_core::SortDyn;

/// The score a row of a dated list adds.
pub(crate) const W_DATED: f64 = 1.0;
/// At most this many rows per list.
const KEEP: usize = 4;
/// The matched documents whose period rows are looked up, best first.
const PERIOD_DOCS: usize = 8;
/// Rows read per lookup.
const READ: usize = 200;

fn when_period() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| {
        Regex::new(
            r"(?i)^\W*when\s+(?:is|are|was|were|will|do|does)\s+(?:the\s+|our\s+|a\s+|this\s+|that\s+|their\s+)?(?:[\w'’-]+\s+){0,3}?(?:days|window|windows|freeze|freezes|blackout|blackouts|holidays?|break|shutdown|shutdowns|moratorium|lockdown)\b",
        )
        .unwrap_or_else(|_| unreachable!())
    })
}

fn on_day() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| {
        Regex::new(
            r"(?i)\b(?:what|anything|something|who)\b[^?]{0,40}?\b(?:happen\w*|due|planned|scheduled|going\s+on|coming\s+up|on\s+the\s+calendar)\b[^?]{0,20}?\b(?:on|for|around|by)\b",
        )
        .unwrap_or_else(|_| unreachable!())
    })
}

/// A text that states a period with its dates: two dates (`12/21`, `Dec 21`, `December 21st`, `2030-12-21`) joined by `-`, an en or
/// em dash, `to`, `till`, `until`, `through` or `thru`.
fn period_in(text: &str) -> bool {
    static R: OnceLock<Regex> = OnceLock::new();
    let rx = R.get_or_init(|| {
        let d = r"(?:\d{4}-\d{2}-\d{2}|\d{1,2}/\d{1,2}(?:/\d{2,4})?|(?:jan|feb|mar|apr|may|jun|jul|aug|sep|sept|oct|nov|dec)[a-z]*\.?\s+\d{1,2}(?:st|nd|rd|th)?)";
        Regex::new(&format!(
            r"(?i)\b{d}\s*(?:-|\x{{2013}}|\x{{2014}}|\bto\b|\btill\b|\btil\b|\buntil\b|\bthrough\b|\bthru\b)\s*{d}"
        ))
        .unwrap_or_else(|_| unreachable!())
    });
    rx.is_match(text)
}

/// Whether a row states a period: its stored span (`due_end` after `due`), or a range in its due phrase or its text.
pub(crate) fn is_period(r: &Value) -> bool {
    let end = s(r, "due_end");
    (!end.is_empty() && end != s(r, "due")) || period_in(s(r, "due_raw")) || period_in(s(r, "text"))
}

/// Whether the question asks when a period is (see the module): `when` + a form of `be` / `do` + at most three words + a period noun.
pub(crate) fn asks_when_period(question: &str) -> bool {
    // the period noun names the thing asked about, not a capitalised name it starts (`the Holiday Project endpoints`)
    when_period().find(question).is_some_and(|m| {
        !question[m.end()..]
            .trim_start()
            .chars()
            .next()
            .is_some_and(char::is_uppercase)
            && !question[m.start()..m.end()]
                .split_whitespace()
                .last()
                .is_some_and(|w| w.chars().next().is_some_and(char::is_uppercase))
    })
}

/// Whether the question asks what happens on a day it names (see the module).
pub(crate) fn asks_on_day(question: &str) -> bool {
    on_day().is_match(question)
}

/// The question's topic stems (no date words): what a dated row may share with it.
fn topic(question: &str) -> HashSet<String> {
    terms_of(question)
        .into_iter()
        .map(|(_, st)| st)
        .filter(|w| !w.chars().all(|c| c.is_ascii_digit() || c == '/') && !tks_dates::is_month_prefix(w))
        .collect()
}

fn shares(r: &Value, t: &HashSet<String>) -> usize {
    let w: HashSet<String> = toks(s(r, "text")).iter().map(|x| stem(x)).collect();
    t.iter().filter(|x| w.contains(*x)).count()
}

/// The period rows of the best matched documents (`docs`, best first; their dated rows, `commitments.query has_due`), [`KEEP`] at
/// most: sharing more question words first, then the document's rank, then the row id.
pub(crate) fn period_rows(run: &mut Run<'_>, question: &str, docs: &[String]) -> Vec<Value> {
    let docs: Vec<&String> = docs.iter().take(PERIOD_DOCS).collect();
    if docs.is_empty() {
        return Vec::new();
    }
    let mut q = json!({"doc": docs, "has_due": true, "limit": READ});
    if let Some(u) = run.base.get("until") {
        q["as_of"] = u.clone();
    }
    let rows = commitment_rows(&run.call("commitments.query", q));
    let t = topic(question);
    // the words of the period the question names (`block days`) count before the other question words
    let named: HashSet<String> = when_period()
        .find(question)
        .map(|m| {
            terms_of(&question[m.start()..m.end()])
                .into_iter()
                .map(|(_, st)| st)
                .filter(|w| t.contains(w))
                .collect()
        })
        .unwrap_or_default();
    // `days` alone says little (`about 2 engineer days`) when the period has a name of its own (`block days`)
    let named: HashSet<String> = if named.iter().any(|w| w != "day" && w != "days") {
        named.into_iter().filter(|w| w != "day" && w != "days").collect()
    } else {
        named
    };
    let rank = |r: &Value| {
        docs.iter()
            .position(|d| d.trim_end_matches(".md") == s(r, "doc_id").trim_end_matches(".md"))
            .unwrap_or(usize::MAX)
    };
    let mut keep: Vec<Value> = rows.into_iter().filter(is_period).collect();
    let mut seen = HashSet::new();
    keep.retain(|r| seen.insert(s(r, "id").to_string()));
    keep.sort_by_dyn(|a, b| {
        shares(b, &named)
            .cmp(&shares(a, &named))
            .then_with(|| shares(b, &t).cmp(&shares(a, &t)))
            .then_with(|| rank(a).cmp(&rank(b)))
            .then_with(|| s(a, "id").cmp(s(b, "id")))
    });
    keep.truncate(KEEP);
    keep
}

/// The rows whose own date is `day` or a day either side (a span holding it counts), [`KEEP`] at most: sharing more question words
/// first, then the nearest due day, then the row id.
pub(crate) fn day_rows(run: &mut Run<'_>, question: &str, day: NaiveDate) -> Vec<Value> {
    let shift = |n: i64| {
        day.checked_add_signed(chrono::Duration::days(n))
            .map(|d| d.to_string())
    };
    let (Some(from), Some(to)) = (shift(-1), shift(1)) else {
        return Vec::new();
    };
    let mut q = json!({"due_after": from, "due_before": to, "limit": READ});
    if let Some(u) = run.base.get("until") {
        q["as_of"] = u.clone();
    }
    let rows = commitment_rows(&run.call("commitments.query", q));
    let t = topic(question);
    let away = |r: &Value| {
        tks_dates::parse_date_value(&json!(s(r, "due"))).map_or(i64::MAX, |d| (d - day).num_days().abs())
    };
    let mut keep = rows;
    keep.sort_by_dyn(|a, b| {
        shares(b, &t)
            .cmp(&shares(a, &t))
            .then_with(|| away(a).cmp(&away(b)))
            .then_with(|| s(a, "id").cmp(s(b, "id")))
    });
    keep.truncate(KEEP);
    keep
}

#[cfg(test)]
mod class_tests;
