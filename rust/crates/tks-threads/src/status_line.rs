//! `status_line` (DECISIONS WX-2, WX-4; the class of blind audit #9's two cross-document extraction misses): a dated status of a
//! named item in a thread message.
//!
//! A chat channel or a ticket thread reports the state of one item several times (`landing` in the morning, `stale` in the
//! evening; `cleared on the 2nd` at 01:04, then `stays cleared` at 07:20). The model extraction reads a chunk of several messages
//! and keeps one record per item: the newest state, or the message's main item, so an earlier state or a status of a second item of
//! the same message (`... still blocked on the lint gate. Nightly-sync-job landing.`) has no row. This rule reads the layout
//! instead: each clause of a message that gives an item a state (a state word: `landed`, `cleared`, `failed`, `stale`, `pending`,
//! ...) other than the state the item last had (earlier in the document, or in an earlier document of the same channel, WX-4)
//! becomes an `event` row dated by its message (`stated_by` / `stated_at`, the message time in the text), when no extracted record
//! of that message (or of its day) already covers it. Only a SECOND item of a message: its lead item (the first name it writes) is
//! the one the extraction keeps, and a row for it repeats what the page already shows (measured, WX-4).
//!
//! An item is a name in the shape of an identifier (`CamelCase`, letters with digits, a name of three hyphenated parts or more, a
//! code span) written in two messages of the document or more; it is keyed by the message's lead item (the first such name of the
//! message), so `nightly-sync-job` of one service and of another are two items. A restatement (`still`, `unchanged`, `same`,
//! `again`, `stays`, `remains`, `already`), a condition or forecast (`if`, `once`, `when`, `until`, `will`, `would`, `expected`,
//! `likely`, ...), a question and an instruction (`confirm ...`, `check ...`) are no state change. Every cue is grammar, no word of
//! a data set.
//!
//! Precision (WP-1..WP-5, `not_a_status` and `read_states`): a done state under a negated event (`no retry since ..., so no run has
//! shown X cleared`), an inventory statement (`No hotfix beyond ...`), a capability (`X can't be enabled with Y`), a hedge or a
//! contrastive aside, and an earlier event (`historical`, `previously`, `similar issue`, a past month and year) give no row and no
//! channel statement.

use super::{Analysis, COVER, Doc, Message, add, norm, plain, record, rx, sla_rx, words};
use chrono::{Datelike, NaiveDate};
use regex::Regex;
use serde_json::json;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::OnceLock;
use tks_core::SortDyn;

/// At most this many `status_line` rows per document.
pub const MAX_STATUS_LINES: usize = 6;
/// The lead item of a message is read from this many characters of its body.
const LEAD_CHARS: usize = 200;
/// Longest clause read (code points).
const CLAUSE_MAX: usize = 300;

/// The state a clause gives its item.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    /// finished or healthy (`landed`, `cleared`, `succeeded`, `healthy`, `nothing failing`)
    Done,
    /// failed or held (`failed`, `blocked`, `stale`, `disabled`, `not landing`)
    Bad,
    /// under way (`pending`, `waiting`, `deploying`; `landing` is done: `merges landing` is a process that works)
    Open,
}

impl State {
    #[must_use]
    pub fn status(self) -> &'static str {
        match self {
            Self::Done => "done",
            Self::Bad => "blocked",
            Self::Open => "open",
        }
    }
}

const DONE_WORDS: &str = "landed|landing|cleared|fixed|resolved|merged|healthy|green|succeeded|self-healed|healed|shipped|deployed|recovered|restored|passed|re-enabled|reenabled|enabled|unblocked|resumed|completed|mitigated";
const BAD_WORDS: &str = "blocked|failed|failing|stale|stuck|broken|auto-disabled|disabled|rolled back|reverted|paused|regressed|hung|breaching";
const OPEN_WORDS: &str = "pending|waiting|deploying|rolling out|in progress|retrying";

/// The negators every negation list of this rule is built from (SL-N): a state word's own flip ([`state_rx`]: these, `no longer`,
/// `zero`, `0`) and WP-1's negation ([`negation_rx`]: these, `nobody`, `neither`, `nor`). [`bound_negations`] needs every negator
/// of the first to start a match of the second; a unit test holds it.
const NEGATORS: [&str; 6] = ["not", "n't", "never", "nothing", "none", "no"];
/// A negated noun count (`no failures`, `zero errors`, `0 alarms`): [`negated_failure_rx`], [`failure_free_since_rx`].
const COUNT_NEGATORS: &str = "no|zero|0";

/// `\b` before each word of `words` (not before `n't`), joined by `|`.
fn bounded(words: &[&str]) -> String {
    words
        .iter()
        .map(|w| {
            if w.starts_with("n'") {
                (*w).to_string()
            } else {
                format!(r"\b{w}")
            }
        })
        .collect::<Vec<_>>()
        .join("|")
}

fn state_rx() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    let mut neg = vec!["no longer"];
    neg.extend(NEGATORS);
    neg.extend(["zero", "0"]);
    rx(
        &R,
        &format!(
            r"(?i)(?:({})\b(?:\s+[\w-]+){{0,2}}?\s+)?\b({DONE_WORDS}|{BAD_WORDS}|{OPEN_WORDS})\b",
            bounded(&neg)
        ),
    )
}

/// A restatement, a condition, a forecast, a hedge or a question: no state change (the same decision with other sets: RT-2's
/// `unresolved_rx` in `lib.rs` and tks-asks' `closure::NOT_YET` / `FUTURE_MARK`; debt-pass6 RT-SL). `may` is read by
/// [`modal_may`]. `before` and `after` stay: dropping them (a timed clause, `X failed after the deploy`, as a status) adds 2 rows on
/// DEV, both of a right status, and one of them pushes a key quote of audit #9 W9-19 off page 2, so it fails SL-W's bar (debt6-fix
/// D7F-1; the orchestrator decides).
fn no_change_rx() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    rx(
        &R,
        r"(?i)\b(?:still|unchanged|same|again|stays|stayed|remains?|remained|already|if|once|when|unless|until|would|will|should|could|might|expected|expects?|likely|likeliest|probably|hopefully|predicted|whether|before|after|why|must|need|needs|means|meaning)\b",
    )
}

/// A clause that states no change: a no-change word, a modal `may`, a question or an instruction.
fn restates(q: &str) -> bool {
    no_change_rx().is_match(q) || modal_may(q) || q.trim_end().ends_with('?') || ask_rx().is_match(q)
}

/// Words before which `may` is the month (`in May`, `since May`, `mid-May`).
const MONTH_LEADS: [&str; 18] = [
    "in", "on", "since", "by", "until", "till", "through", "during", "from", "to", "of", "early", "late",
    "mid", "end", "before", "after", "last",
];

/// Is a `may` of `q` the modal (`X may have landed`, a hedge: no state change), not the month (SL-W: `May 13 four changes landed`,
/// `fixed in May`, `Fixed May`; tks-dates' `MONTH_WORDS` leaves `may` out for the same ambiguity)? The month: a day or a year
/// after it, a preposition or a time word before it, or `May` capitalized inside the clause.
fn modal_may(q: &str) -> bool {
    static R: OnceLock<Regex> = OnceLock::new();
    let r = rx(&R, r"(?i)\bmay\b");
    r.find_iter(q).any(|m| {
        let after = &q[m.end()..];
        let day_after = after.chars().take_while(|c| !c.is_alphanumeric()).count() <= 2
            && after
                .trim_start_matches(|c: char| !c.is_alphanumeric())
                .starts_with(|c: char| c.is_ascii_digit());
        let before = q[..m.start()].trim_end_matches(|c: char| !c.is_alphanumeric());
        let prev = before
            .rsplit(|c: char| !c.is_alphanumeric())
            .next()
            .unwrap_or_default()
            .to_lowercase();
        let lead = MONTH_LEADS.contains(&prev.as_str());
        let inside = !before
            .trim_start_matches(|c: char| !c.is_alphanumeric())
            .is_empty()
            && q[m.start()..].starts_with('M');
        !(day_after || lead || inside)
    })
}

/// Why a clause states no dated status of its own (WP-2..WP-5), or `None`. `day` is the clause's message day.
/// - `status_line_inventory` (WP-2): an existence or inventory statement (`No hotfix beyond the shipped one`, `There is nothing
///   besides the retry`), at the clause start: what exists, not the state of an item.
/// - `status_line_capability` (WP-3): a capability or limitation (`X can't be enabled with Y`, `doesn't support`, `incompatible
///   with`), not a state reached; `can now be`, `now supports` report a change and stay.
/// - `status_line_hedged` (WP-4): a hedge (`appears to`, `seems`, `apparently`, `looks like`, `I think`; `probably` and `likely`
///   are no-change words already) or a contrastive aside (`X deployed, but that was never the question`).
/// - `status_line_earlier` (WP-5): an earlier event (`historical`, `precedent`, `previously`, `in the past`, `similar issue`,
///   `last year`, `three months ago`, or a month and year / `in <month>` before the message's month).
fn not_a_status(q: &str, day: Option<NaiveDate>) -> Option<&'static str> {
    static INV: OnceLock<Regex> = OnceLock::new();
    static CAP: OnceLock<Regex> = OnceLock::new();
    static CAP_NOW: OnceLock<Regex> = OnceLock::new();
    static HEDGE: OnceLock<Regex> = OnceLock::new();
    static EARLIER: OnceLock<Regex> = OnceLock::new();
    static PERIOD: OnceLock<Regex> = OnceLock::new();
    let inventory = rx(
        &INV,
        r"(?i)^\W*(?:@\S+\s+)*(?:there(?:'s|\u{2019}s|\s+is|\s+are|\s+was|\s+were)\s+)?(?:no|nothing|none)\b(?:\s+\S+){0,4}?\s+(?:beyond|besides|other\s+than|apart\s+from|aside\s+from|except|else|outside)\b|^\W*(?:@\S+\s+)*(?:no\s+other|nothing\s+else|none\s+other)\b",
    );
    if inventory.is_match(q) {
        return Some("status_line_inventory");
    }
    let capability = rx(
        &CAP,
        r"(?i)\b(?:can(?:'t|\u{2019}t|not|\s+not)?\s+(?:\w+\s+)?be|cannot|could(?:n't|\s+not)\s+be|unable\s+to|not\s+able\s+to|(?:does|do|did|is|are|will)(?:n't|\s+not)\s+support|not\s+supported|unsupported|incompatible|only\s+works|works\s+only)\b",
    );
    let change = rx(
        &CAP_NOW,
        r"(?i)\b(?:can\s+now|now\s+can|can\s+finally|is\s+now\s+able|now\s+supports?|now\s+supported)\b",
    );
    if capability.is_match(q) && !change.is_match(q) {
        return Some("status_line_capability");
    }
    let hedge = rx(
        &HEDGE,
        r"(?i)\b(?:appears?|appeared|seems?|seemed|seemingly|apparently|presumably|possibly|perhaps|maybe|supposedly|reportedly|looks?\s+like|i\s+think|i\s+believe|i\s+guess|not\s+sure|unclear|unconfirmed)\b|\bbut\s+(?:that|this|it|which)(?:'s|\u{2019}s|\s+is|\s+was|\s+has|\s+had|\s+were)?(?:\s+(?:been|really|ever|always))?\s+(?:never|not|no|hardly)\b|\bbut\s+(?:that|this|it)\s+(?:isn't|wasn't|hasn't|doesn't|didn't)\b",
    );
    if hedge.is_match(q) {
        return Some("status_line_hedged");
    }
    let earlier = rx(
        &EARLIER,
        &format!(
            r"(?i)\b(?:historical(?:ly)?|precedents?|previously|in\s+the\s+past|back\s+in\s+(?:{months}|\d{{4}})|similar\s+(?:issues?|incidents?|problems?|cases?|outages?|failures?|errors?|tickets?)|(?:last|previous|prior)\s+(?:year|quarter|month|week)|(?:\d+|a|few|several|two|three)\s+(?:years?|months?|weeks?)\s+ago|earlier\s+this\s+(?:year|quarter|month))\b",
            months = tks_dates::MONTH_RX
        ),
    );
    if earlier.is_match(q) {
        return Some("status_line_earlier");
    }
    // a month and year, or `in <month>` with no day after it, before the message's month
    let month = format!("({})", tks_dates::MONTH_RX);
    let period = rx(
        &PERIOD,
        &format!(r"(?i)\b{month}\.?,?\s+(\d{{4}})\b|\bin\s+{month}\b(\W{{0,2}}\d)?"),
    );
    let day = day?;
    let here = (day.year(), day.month());
    let month_of = |m: &str| {
        u32::try_from(tks_dates::month_of(&m.to_lowercase()))
            .ok()
            .filter(|n| *n > 0)
    };
    let earlier_period = period
        .captures_iter(q)
        .any(|c| match (c.get(1), c.get(2), c.get(3), c.get(4)) {
            (Some(m), Some(y), _, _) => month_of(m.as_str())
                .zip(y.as_str().parse::<i32>().ok())
                .is_some_and(|(m, y)| (y, m) < here),
            (_, _, Some(m), None) => month_of(m.as_str()).is_some_and(|m| m < here.1),
            _ => false, // `in March 3`: a day, not a period
        });
    earlier_period.then_some("status_line_earlier")
}

/// A clause that opens with a question word or an instruction verb (after any `@mention`s).
fn ask_rx() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    rx(
        &R,
        r"(?i)^\W*(?:@\S+\s+)*(?:because|since|why|what|how|who|where|which|did|does|do|is|are|was|were|can|confirm|check|verify|ensure|make sure|please|watch|run|open|re-?enable|retry|read)\b",
    )
}

fn word_state(w: &str) -> State {
    let w = w.to_lowercase();
    let is = |list: &str| list.split('|').any(|x| x == w);
    if is(DONE_WORDS) {
        State::Done
    } else if is(BAD_WORDS) {
        State::Bad
    } else {
        State::Open
    }
}

/// Words that may follow a predicative state word (`landed on Monday`, `failed again`, `cleared overnight`); any other word after
/// it makes the state word an attribute of a noun (`failed sends`, `stale rows`, `stuck prod deploy`), which states nothing. An
/// adverb of five letters or more in `-ly` (`fully`, `cleanly`, `successfully`) needs no entry: WP-6's suffix test admits it.
const FOLLOWERS: [&str; 37] = [
    "times",
    "again",
    "yet",
    "anymore",
    "either",
    "though",
    "on",
    "in",
    "at",
    "for",
    "to",
    "with",
    "from",
    "since",
    "and",
    "but",
    "so",
    "as",
    "by",
    "or",
    "via",
    "into",
    "through",
    "clean",
    "today",
    "yesterday",
    "now",
    "overnight",
    "earlier",
    "later",
    "twice",
    "around",
    "about",
    "between",
    "within",
    "without",
    "after",
];

/// The `-ly` adjectives of frequency (SL-F): `the failed nightly run of X` names a run, not X's state. `early` is left out:
/// after a state word it is the adverb (`landed early`).
const FREQUENCY: [&str; 7] = [
    "hourly",
    "nightly",
    "daily",
    "weekly",
    "monthly",
    "quarterly",
    "yearly",
];

/// The word after a state word, past the numbers, dates and times written right after it (`cleared Mar-03 and`, `succeeded
/// 12/12 at`); `None` when punctuation or the end comes first.
fn next_word(rest: &str) -> Option<&str> {
    let mut r = rest;
    loop {
        let t = r.strip_prefix(' ')?;
        let end = t.find(' ').unwrap_or(t.len());
        let tok = &t[..end];
        let core = tok.trim_end_matches([',', '.', ';', ':', ')', '!', '?']);
        if core.is_empty() {
            return None;
        }
        if core.chars().any(|c| c.is_ascii_digit()) || month_rx().is_match(core) {
            if core.len() != tok.len() {
                return None; // `cleared Mar-03.`: punctuation ends the phrase
            }
            r = &t[end..];
            continue;
        }
        return core.chars().next().filter(|c| c.is_alphabetic()).map(|_| core);
    }
}

/// The states a text gives (each state word with a negation in the two words before it flipped), in text order. A state word that
/// is part of a name (`COMPLETED.md`, `gamma-failed-x`), stands inside quotation marks, or is an attribute of the next word
/// (`failed sends`, `stale rows`; not at the start of the text, a headline such as `Failed deployment for stage: X`) is not read.
#[must_use]
pub fn states(text: &str) -> Vec<State> {
    read_states(text, true).into_iter().map(|(_, s)| s).collect()
}

/// The states a record's text names, attributes included (`... failed deployment to X` names a failure): the coverage test.
fn named_states(text: &str) -> Vec<State> {
    read_states(text, false).into_iter().map(|(_, s)| s).collect()
}

/// The state `text` gives `item`: the first state word after the item's mention, else the last one before it (`no fix CR pending,
/// nightly-sync-job landing`: `landing` is the job's, `pending` the CR's).
fn item_state(text: &str, item: &str) -> Option<State> {
    let st = read_states(text, true);
    let at = text.to_lowercase().find(&item.to_lowercase())?;
    let end = at + item.len();
    st.iter()
        .find(|(p, _)| *p >= end)
        .or_else(|| st.iter().rev().find(|(p, _)| *p < at))
        .map(|(_, s)| *s)
}

/// A negation (WP-1): [`NEGATORS`] (`not`, `n't`, `never`, `nothing`, `none`, `no`), `nobody`, `neither`, `nor`.
fn negation_rx() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    let mut neg: Vec<&str> = NEGATORS.to_vec();
    neg.extend(["nobody", "neither", "nor"]);
    rx(&R, &format!(r"(?i)(?:{})\b", bounded(&neg)))
}

/// A negated failure noun (WP-1): `no failures`, `zero new errors`, `no promotion blockers`, `0 alarms`. Its negation is the
/// noun's, not an event's.
fn negated_failure_rx() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    rx(
        &R,
        &format!(
            r"(?i)\b(?:{COUNT_NEGATORS})\b(?:\s+[\w-]+){{0,2}}?\s+(?:failures?|errors?|blockers?|alarms?|regressions?|incidents?|issues|problems)\b"
        ),
    )
}

/// A negated failure since a change (WP-1): `no failures since the fix`, `zero errors on X since the rollout` read as done. Without
/// `since` (`no errors in the request log`) it is an observation, not a status. Its nouns are the event nouns of
/// [`negated_failure_rx`] (a failure, an error, a regression, an incident happens and recurs); `blockers`, `alarms`, `issues`,
/// `problems` name a standing condition, whose absence since a change is no proof the item works.
fn failure_free_since_rx() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    rx(
        &R,
        &format!(
            r"(?i)\b(?:{COUNT_NEGATORS})\b(?:\s+[\w-]+){{0,2}}?\s+(failures?|errors?|regressions?|incidents?)\b(?:\s+[^\s,;.]+){{0,3}}?\s+since\b"
        ),
    )
}

/// The start of every negation the state readings use: a state word's own flip (`not landing`, `nothing has failed`) and a
/// negated failure noun (`no failures`). Any other negation negates an event (`no retry`, `nothing has re-run`, `never re-ran`).
fn bound_negations(text: &str) -> BTreeSet<usize> {
    let mut out: BTreeSet<usize> = state_rx()
        .captures_iter(text)
        .filter_map(|c| c.get(1).map(|m| m.start()))
        .collect();
    out.extend(negated_failure_rx().find_iter(text).map(|m| m.start()));
    out
}

/// (byte offset of the state word, state), in text order.
fn read_states(text: &str, strict: bool) -> Vec<(usize, State)> {
    read_states_with(text, strict, true)
}

/// The done states `text` gives with WP-1's negated-event test off: a test reads which of a clause's readings WP-1 drops (WP-T).
#[cfg(test)]
pub(super) fn states_without_negated_event(text: &str) -> Vec<State> {
    read_states_with(text, true, false)
        .into_iter()
        .map(|(_, s)| s)
        .collect()
}

/// [`read_states`]; `negated_event` off skips WP-1's test (tests only).
fn read_states_with(text: &str, strict: bool, negated_event: bool) -> Vec<(usize, State)> {
    let b = text.as_bytes();
    let lead = text.len() - text.trim_start_matches(|c: char| !c.is_alphanumeric()).len();
    let bound = bound_negations(text);
    // WP-1: a negation of an event before a done state word puts it in the negation's scope (`no retry since the crash, so no
    // run has shown X cleared`): not done. A negation after it (`cleared at noon, and no alert has
    // come back`) does not.
    let event_negated_before = |at: usize| {
        negated_event
            && negation_rx()
                .find_iter(&text[..at])
                .any(|n| !bound.contains(&n.start()))
    };
    let in_aside = |at: usize| {
        let quotes = text[..at]
            .chars()
            .filter(|ch| matches!(ch, '"' | '\u{201c}' | '\u{201d}'))
            .count();
        quotes % 2 == 1 || text[..at].matches('(').count() > text[..at].matches(')').count()
    };
    let mut out: Vec<(usize, State)> = state_rx()
        .captures_iter(text)
        .filter_map(|c| {
            let w = c.get(2)?;
            let before = w.start().checked_sub(1).map(|i| b[i]);
            let after = b.get(w.end()).copied();
            let joined = |x: Option<u8>| x.is_some_and(|ch| matches!(ch, b'.' | b'_' | b'-' | b'/'));
            if joined(before) || (joined(after) && b.get(w.end() + 1).is_some_and(u8::is_ascii_alphanumeric))
            {
                return None;
            }
            // a state word inside quotation marks or a parenthesis is an aside (`returned NoSuchKey (no template in the revision
            // deployed)`)
            if strict && in_aside(w.start()) {
                return None;
            }
            // `the revision being deployed`: a progressive passive names no state reached
            if strict && text[..w.start()].to_lowercase().ends_with("being ") {
                return None;
            }
            // WP-6: an adverb after the state word (`failed instantly`, `landed quietly`) keeps it predicative; a frequency
            // adjective (`the failed nightly run`) does not (SL-F)
            let attribute = next_word(&text[w.end()..]).is_some_and(|n| {
                let n = n.to_lowercase();
                !FOLLOWERS.contains(&n.as_str())
                    && (n.len() < 5 || !n.ends_with("ly") || FREQUENCY.contains(&n.as_str()))
            });
            let headline = c.get(0).is_some_and(|m| m.start() == lead);
            if strict && attribute && !headline {
                return None;
            }
            let s = word_state(w.as_str());
            let s = if c.get(1).is_some() {
                match s {
                    State::Done | State::Open => State::Bad,
                    State::Bad => State::Done,
                }
            } else {
                s
            };
            let from = c.get(1).map_or(w.start(), |n| n.start());
            // a flipped reading under a negated event (`no fresh run, so nothing shows X fixed`) is unproven too
            if strict && (s == State::Done || c.get(1).is_some()) && event_negated_before(from) {
                return None;
            }
            Some((w.start(), s))
        })
        .collect();
    for c in failure_free_since_rx().captures_iter(text) {
        let (Some(all), Some(noun)) = (c.get(0), c.get(1)) else {
            continue;
        };
        if out.iter().any(|(p, _)| *p >= all.start() && *p < all.end()) {
            continue; // `0 failed deployments`: the state word's own reading
        }
        if strict && (in_aside(all.start()) || event_negated_before(all.start())) {
            continue;
        }
        out.push((noun.start(), State::Done));
    }
    out.sort_by_key_dyn(|(p, _)| *p);
    out
}

fn month_rx() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    rx(
        &R,
        r"(?i)^(?:jan|feb|mar|apr|may|jun|jul|aug|sep|sept|oct|nov|dec)[a-z]*[-./ ]?\d",
    )
}

/// Is `t` a name in the shape of an identifier?
fn item_shaped(t: &str) -> bool {
    let n = t.chars().count();
    if n < 4 || month_rx().is_match(t) {
        return false;
    }
    let caps = t.chars().filter(char::is_ascii_uppercase).count();
    let lower = t.chars().any(|c| c.is_ascii_lowercase());
    let digit = t.chars().any(|c| c.is_ascii_digit());
    let alpha = t.chars().any(|c| c.is_ascii_alphabetic());
    let starts_upper = t.chars().next().is_some_and(|c| c.is_ascii_uppercase());
    if starts_upper && lower && caps >= 2 && !t.contains('-') {
        return true; // CamelCase
    }
    if alpha && digit && n >= 5 {
        return true; // letters with digits
    }
    t.split(['-', '_']).count() >= 3 && n >= 8 // three hyphenated parts or more
}

/// `s` with link targets, mail addresses, emoji codes and emphasis marks blanked (same length in bytes).
fn blank_markup(s: &str) -> String {
    static URL: OnceLock<Regex> = OnceLock::new();
    static EMOJI: OnceLock<Regex> = OnceLock::new();
    let mut t = rx(&URL, r"https?://\S+|<[^>\s]+@[^>\s]+>")
        .replace_all(s, |c: &regex::Captures<'_>| " ".repeat(c[0].len()))
        .into_owned();
    t = rx(&EMOJI, r":[a-z0-9_+-]+:")
        .replace_all(&t, |c: &regex::Captures<'_>| " ".repeat(c[0].len()))
        .into_owned();
    // an emphasis mark: `*`, or `_` at a word's edge
    let ch: Vec<char> = t.chars().collect();
    let word = |c: Option<&char>| c.is_some_and(|c| c.is_alphanumeric());
    (0..ch.len())
        .map(|i| {
            let c = ch[i];
            if c == '*'
                || (c == '_' && (!word(i.checked_sub(1).and_then(|j| ch.get(j))) || !word(ch.get(i + 1))))
            {
                ' '
            } else {
                c
            }
        })
        .collect()
}

/// The item names of `s` in text order (as written), the words of `authors` left out.
#[must_use]
pub fn items(s: &str, authors: &BTreeSet<String>) -> Vec<String> {
    let t = blank_markup(s);
    let mut out = Vec::new();
    // code spans
    let mut rest = t.as_str();
    let mut code = Vec::new();
    while let Some(a) = rest.find('`') {
        let after = &rest[a + 1..];
        let Some(b) = after.find('`') else { break };
        code.push(after[..b].trim().to_string());
        rest = &after[b + 1..];
    }
    let ch: Vec<char> = t.chars().collect();
    let joiner = |c: char| matches!(c, '-' | '_' | '.' | '/');
    let mut i = 0;
    while i < ch.len() {
        let c = ch[i];
        let prev_ok = i == 0 || !(ch[i - 1].is_alphanumeric() || joiner(ch[i - 1]) || ch[i - 1] == '@');
        if c.is_ascii_alphabetic() && prev_ok {
            let mut j = i;
            while j < ch.len()
                && (ch[j].is_ascii_alphanumeric()
                    || (joiner(ch[j]) && ch.get(j + 1).is_some_and(char::is_ascii_alphanumeric)))
            {
                j += 1;
            }
            let tok: String = ch[i..j].iter().collect();
            let tok = tok.trim_end_matches('.').to_string();
            if item_shaped(&tok) && !authors.contains(&tok.to_lowercase()) {
                out.push(tok);
            }
            i = j.max(i + 1);
        } else {
            i += 1;
        }
    }
    for c in code {
        let ok = c.chars().count() >= 4
            && c.chars()
                .all(|x| x.is_alphanumeric() || matches!(x, '_' | '.' | '@' | '/' | '-'))
            && !c.chars().all(|x| x.is_ascii_digit())
            && item_shaped(c.split('@').next().unwrap_or_default());
        if ok && !out.iter().any(|o| o.eq_ignore_ascii_case(&c)) {
            out.push(c);
        }
    }
    out
}

/// The clauses of a message: its lines (not tables, quoted lines or `ref:` lines) cut at a sentence end, `; ` and ` - `.
/// (start code point, verbatim quote).
fn clauses(d: &Doc<'_>, m: &Message) -> Vec<(usize, String)> {
    let mut out = Vec::new();
    let mut pos = m.body;
    while pos < m.end {
        let mut e = pos;
        while e < m.end && d.t[e] != '\n' {
            e += 1;
        }
        let line = d.slice(pos, e);
        let lt = line.trim_start();
        let skip = lt.starts_with('|') || lt.starts_with('>') || lt.to_lowercase().starts_with("ref:");
        if !skip {
            let mut a = pos;
            let mut i = pos;
            while i < e {
                let c = d.t[i];
                let next = d.t.get(i + 1).copied();
                let cut = if matches!(c, '.' | '!' | '?') && next == Some(' ') {
                    let mut k = i + 1;
                    while k < e && d.t[k] == ' ' {
                        k += 1;
                    }
                    // a word of three letters or more ends the sentence (not `e.g.` or `vs.`), whatever case follows
                    let word_end = (1..=3).all(|j| i >= j && d.t[i - j].is_alphabetic());
                    (k < e
                        && (d.t[k].is_uppercase()
                            || d.t[k].is_ascii_digit()
                            || matches!(d.t[k], '*' | '_' | '`')
                            || (word_end && d.t[k].is_alphabetic())))
                    .then_some((i + 1, k))
                } else if c == ';' && next == Some(' ') {
                    Some((i, i + 2))
                } else if c == ' '
                    && next.is_some_and(|x| matches!(x, '-' | '\u{2014}' | '\u{2013}'))
                    && d.t.get(i + 2) == Some(&' ')
                {
                    Some((i, i + 3))
                } else {
                    None
                };
                if let Some((end, resume)) = cut {
                    if let Some(x) = super::trimmed(d, a, end) {
                        out.push(x);
                    }
                    a = resume;
                    i = resume;
                    continue;
                }
                i += 1;
            }
            if let Some(x) = super::trimmed(d, a, e) {
                out.push(x);
            }
        }
        pos = e + 1;
    }
    out.retain(|(_, q)| {
        q.chars().count() <= CLAUSE_MAX
            && q.split_whitespace().count() >= 2
            && q.chars().filter(|c| c.is_alphabetic()).count() >= 6
    });
    out
}

/// The words of every author of the document (an author's name is no item).
fn author_words(d: &Doc<'_>) -> BTreeSet<String> {
    d.msgs
        .iter()
        .filter_map(|m| m.author.as_deref())
        .flat_map(|a| {
            a.split(|c: char| c.is_whitespace() || matches!(c, ',' | '<' | '>' | '@' | '.'))
                .filter(|w| !w.is_empty())
                .map(str::to_lowercase)
                .collect::<Vec<_>>()
        })
        .collect()
}

/// Does an extracted record of message `m` cover clause `q`: its quote holds most of the clause, or its text names the item (and
/// the lead) with the same state, in that message or on its day?
fn covered(
    d: &Doc<'_>,
    rec_msgs: &[BTreeSet<usize>],
    m: &Message,
    q: &str,
    lead_l: Option<&str>,
    new: &[&String],
    state: State,
) -> bool {
    let w = words(q);
    let nq = norm(q);
    let ql = q.to_lowercase();
    let quoted = d.quotes.iter().zip(rec_msgs).any(|((qw, qn), at)| {
        at.contains(&m.idx)
            && ((qn.chars().count() >= 4 && (nq.contains(qn.as_str()) || qn.contains(nq.as_str())))
                || super::share(qw.intersection(&w).count(), w.len()) >= COVER)
    });
    quoted
        || d.texts
            .iter()
            .zip(rec_msgs)
            .zip(&d.quote_days)
            .any(|((tx, at), qd)| {
                let tl = tx.to_lowercase();
                (at.contains(&m.idx) || (m.date.is_some() && *qd == m.date))
                    && lead_l.is_none_or(|l| ql.contains(l) || tl.contains(l))
                    && new.iter().any(|t| tl.contains(&t.to_lowercase()))
                    && named_states(tx).contains(&state)
            })
}

/// The messages each record's quote stands in (else the messages of its day). A quote that stands in several messages (`X
/// landing.` under two services) stands in those whose lead item the record's text names, when it names one.
fn record_messages(d: &Doc<'_>, nbodies: &[String], leads: &[Option<String>]) -> Vec<BTreeSet<usize>> {
    d.quotes
        .iter()
        .zip(&d.quote_days)
        .zip(&d.texts)
        .map(|(((_, qn), qd), tx)| {
            let mut w: BTreeSet<usize> = nbodies
                .iter()
                .enumerate()
                .filter(|(_, b)| qn.chars().count() >= 4 && b.contains(qn.as_str()))
                .map(|(i, _)| i)
                .collect();
            if w.len() > 1 {
                let tl = tx.to_lowercase();
                let named: BTreeSet<usize> = w
                    .iter()
                    .copied()
                    .filter(|i| leads[*i].as_ref().is_some_and(|l| tl.contains(&l.to_lowercase())))
                    .collect();
                if !named.is_empty() {
                    w = named;
                }
            }
            if w.is_empty() {
                d.msgs
                    .iter()
                    .filter(|m| m.date.is_some() && m.date == *qd)
                    .map(|m| m.idx)
                    .collect()
            } else {
                w
            }
        })
        .collect()
}

/// One status statement of a message (WX-4): its time as written (`YYYY-MM-DDTHH:MM[:SS]`, sortable within a channel), its item key
/// (the message's lead item, the item) and the state it gives. Restatements are statements too: they state the item's state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Statement {
    pub at: String,
    pub key: (String, String),
    pub state: State,
}

/// `s` with its first letter in upper case (a sentence start).
#[cfg(test)]
pub(super) fn cap_first(s: &str) -> String {
    let mut c = s.chars();
    c.next()
        .map(|f| f.to_uppercase().collect::<String>() + c.as_str())
        .unwrap_or_default()
}

/// The chat channel a document was pulled from: its `Channel:` header line, else `None`.
#[must_use]
pub fn channel_of(text: &str) -> Option<String> {
    text.lines()
        .take_while(|l| !l.trim().is_empty())
        .find_map(|l| l.strip_prefix("Channel:"))
        .map(|c| c.trim().to_lowercase())
        .filter(|c| !c.is_empty())
}

/// Every status statement of a document's messages (WX-4), in message order: what a later document of the same channel reads as
/// the state its items last had.
#[must_use]
pub fn statements(text: &str, meta: &serde_json::Value) -> Vec<Statement> {
    let d = Doc::new(text, meta, &[]);
    let authors = author_words(&d);
    let mut out = Vec::new();
    for m in d.msgs.iter().filter(|m| m.idx > 0) {
        let Some(at) = m.ts.clone() else { continue };
        let body = d.slice(m.body, m.end);
        let lead_l = items(&body.chars().take(LEAD_CHARS).collect::<String>(), &authors)
            .into_iter()
            .next()
            .map(|l| l.to_lowercase());
        for (_, q) in clauses(&d, m) {
            if sla_rx().is_match(&q) || not_a_status(&q, m.date).is_some() {
                continue;
            }
            for t in items(&q, &authors) {
                let Some(state) = item_state(&q, &t) else {
                    continue;
                };
                let tl = t.to_lowercase();
                let l = lead_l.clone().filter(|l| *l != tl).unwrap_or_default();
                out.push(Statement {
                    at: at.clone(),
                    key: (l, tl),
                    state,
                });
            }
        }
    }
    out
}

/// The items of a document written in two messages or more, and each message's lead item.
fn doc_items(bodies: &[String], authors: &BTreeSet<String>) -> (BTreeSet<String>, Vec<Option<String>>) {
    let mut count: BTreeMap<String, usize> = BTreeMap::new();
    for b in bodies {
        let set: BTreeSet<String> = items(b, authors).into_iter().map(|t| t.to_lowercase()).collect();
        for t in set {
            *count.entry(t).or_default() += 1;
        }
    }
    let multi: BTreeSet<String> = count
        .into_iter()
        .filter(|(_, n)| *n >= 2)
        .map(|(t, _)| t)
        .collect();
    let leads: Vec<Option<String>> = bodies
        .iter()
        .map(|b| {
            items(&b.chars().take(LEAD_CHARS).collect::<String>(), authors)
                .into_iter()
                .next()
        })
        .collect();
    (multi, leads)
}

pub(super) fn rule_status_line(d: &Doc<'_>, a: &mut Analysis, prior: &[Statement]) {
    // WX-4: the statements of the channel's other documents, oldest first; each is the item's state from its time on
    let mut prior: Vec<&Statement> = prior.iter().collect();
    prior.sort_by_dyn(|x, y| x.at.cmp(&y.at));
    let mut next_prior = 0usize;
    let authors = author_words(d);
    let bodies: Vec<String> = d.msgs.iter().map(|m| d.slice(m.body, m.end)).collect();
    let nbodies: Vec<String> = bodies.iter().map(|b| norm(b)).collect();
    let (multi, leads) = doc_items(&bodies, &authors);
    if multi.is_empty() {
        return;
    }
    let rec_msgs = record_messages(d, &nbodies, &leads);
    let mut last: BTreeMap<(String, String), State> = BTreeMap::new();
    let mut n = 0usize;
    for m in d.msgs.iter().filter(|m| m.idx > 0) {
        if let Some(t) = m.ts.as_deref() {
            while next_prior < prior.len() && prior[next_prior].at.as_str() < t {
                last.insert(prior[next_prior].key.clone(), prior[next_prior].state);
                next_prior += 1;
            }
        }
        let lead = leads[m.idx].clone();
        let lead_l = lead.as_deref().map(str::to_lowercase);
        for (_, q) in clauses(d, m) {
            if sla_rx().is_match(&q) {
                continue; // the `notice` rule's
            }
            let its: Vec<(String, State)> = items(&q, &authors)
                .into_iter()
                .filter(|t| multi.contains(&t.to_lowercase()))
                .filter_map(|t| item_state(&q, &t).map(|s| (t, s)))
                .collect();
            if its.is_empty() {
                continue;
            }
            let key = |t: &str| {
                let tl = t.to_lowercase();
                let l = lead_l.clone().filter(|l| *l != tl).unwrap_or_default();
                (l, tl)
            };
            if let Some(why) = not_a_status(&q, m.date) {
                a.bump(why);
                continue;
            }
            if restates(&q) {
                for (t, s) in &its {
                    last.entry(key(t)).or_insert(*s);
                }
                a.bump("status_line_restated");
                continue;
            }
            // the message's lead item is the one the extraction keeps; a second item's state is the one it drops
            let changed: Vec<&(String, State)> = its
                .iter()
                .filter(|(t, s)| last.get(&key(t)) != Some(s))
                .filter(|(t, _)| lead_l.as_deref() != Some(t.to_lowercase().as_str()))
                .collect();
            for (t, s) in &its {
                last.insert(key(t), *s);
            }
            let Some(&&(_, state)) = changed.first() else {
                a.bump("status_line_same");
                continue;
            };
            let new: Vec<&String> = changed
                .iter()
                .filter(|(_, s)| *s == state)
                .map(|(t, _)| t)
                .collect();
            let ql = q.to_lowercase();
            if covered(d, &rec_msgs, m, &q, lead_l.as_deref(), &new, state) {
                a.bump("status_line_covered");
                continue;
            }
            if n >= MAX_STATUS_LINES {
                a.bump("status_line_over_limit");
                continue;
            }
            let Some(day) = m.date else { continue };
            let when =
                m.ts.as_deref()
                    .and_then(|t| t.get(11..16))
                    .filter(|h| h.len() == 5 && h.as_bytes()[2] == b':')
                    .map_or_else(|| day.to_string(), |h| format!("{day} {h}"));
            let text = match &lead {
                Some(l) if !ql.contains(&l.to_lowercase()) => format!("As of {when} ({l}): {}", plain(&q)),
                _ => format!("As of {when}: {}", plain(&q)),
            };
            let mut rec = record("event", state.status(), &text, &q, "status_line", Some(m));
            let subject = lead.clone().unwrap_or_else(|| new[0].clone());
            rec.insert("subject".into(), json!(subject));
            add(
                a,
                "status_line",
                rec,
                Some(
                    json!({"at": m.ts.clone().unwrap_or_else(|| day.to_string()), "item": new[0], "state": state.status()}),
                ),
            );
            n += 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// SL-N: every negator a state word flips on starts a WP-1 negation match, so `bound_negations` can tell a state word's own
    /// negation from an event's; and the patterns built from `NEGATORS` are the lists WP-1 documents.
    #[test]
    fn every_state_flip_negator_is_a_negation() {
        for w in [
            "not",
            "n't",
            "no longer",
            "never",
            "nothing",
            "none",
            "no",
            "zero",
            "0",
        ] {
            let t = format!("the job is {w} landed");
            let flip = state_rx().captures(&t).and_then(|c| c.get(1)).map(|m| m.start());
            let neg = (w != "zero" && w != "0")
                .then(|| negation_rx().find(&t).map(|m| m.start()))
                .flatten();
            assert!(flip.is_some(), "{w}: no flip");
            if w == "zero" || w == "0" {
                // a count negator: bound through `negated_failure_rx`, never an event negation
                assert!(negation_rx().find(&t).is_none(), "{w}");
            } else {
                assert_eq!(flip, neg, "{w}");
            }
        }
        for w in ["nobody", "neither", "nor"] {
            assert!(negation_rx().is_match(&format!("{w} ran it")), "{w}");
        }
    }
}
