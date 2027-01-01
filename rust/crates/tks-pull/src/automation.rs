//! D47: the one rule that decides whether an item that holds only automated activity (a ticket a system opened and only systems
//! commented on, a mail from a notification address, a chat message from a bot) is taken, and the deadline-with-a-consequence
//! clause such items carry ("confirm by 2030-04-08; unanswered reviews are passed to the skip-level manager").
//!
//! Sources only report facts (`meta.automated`, `meta.to`, `meta.assignee`, `meta.addressed_to_owner`, the text); every source of the
//! daily run (adapters, the drop folder, the agent's own `drop` of an automated item) is judged by [`judge`]. An automated item is
//! taken when it is addressed to the owner (it names the owner by display name, login, address or user id, is assigned to the
//! owner, or the owner is its only direct recipient) AND it carries an instruction to act (acknowledge, respond, approve, a
//! deadline with a consequence) or says the owner's item has been escalated. Anything else automated is a notification and is
//! dropped, with a reason that starts `automated` and the rule version [`RULE`], so a later rule version offers it again.
//!
//! The clause reader ([`escalation_clause`], [`escalated_notice`]) is shared with the asks view (tks-asks), which turns the clause
//! into the ask's due date and its `escalates` field at read time.

use regex::Regex;
use serde_json::Value;
use std::sync::LazyLock;

use crate::pyjson::{py_str, truthy};
use tks_core::SortDyn;

/// The version of the automation rule a drop was decided under (`rule` of a run-state item). A `dropped` decision with an
/// automation reason and another (or no) rule version is not \"decided before\": the next listing offers the item again.
pub const RULE: &str = "automation-2";

/// The protocol flag (and its one value) the run adds to `list` and `fetch` of an adapter whose hello declared
/// `\"automation\": \"judge\"` for the source: send automated items as documents with `meta.automated: true`, never drop them.
pub const JUDGE_FLAG: &str = "--automation";
pub const JUDGE_VALUE: &str = "judge";

/// A pattern of this module; `None` only if it does not compile, which `every_pattern_compiles` rules out.
fn rx(p: &str) -> Option<Regex> {
    Regex::new(p).ok()
}

/// Who the owner is, as the pull configuration names them: `owner_names` (display names; `owner_name` also read), `owner_login`
/// (and `owner_logins`), `owner_addresses`, `owner_user_id` (and `owner_user_ids`) of `pull_sources.json`.
#[derive(Debug, Clone, Default)]
pub struct Owner {
    names: Vec<Regex>,
    logins: Vec<Regex>,
    addresses: Vec<String>,
    user_ids: Vec<String>,
}

fn texts(v: Option<&Value>) -> Vec<String> {
    match v {
        Some(Value::String(s)) => vec![s.trim().to_string()],
        Some(Value::Array(a)) => a
            .iter()
            .filter(|x| x.is_string())
            .map(|x| py_str(x).trim().to_string())
            .collect(),
        _ => Vec::new(),
    }
    .into_iter()
    .filter(|s| !s.is_empty())
    .collect()
}

impl Owner {
    #[must_use]
    pub fn from_config(cfg: &Value) -> Self {
        let mut names = texts(cfg.get("owner_names"));
        names.extend(texts(cfg.get("owner_name")));
        let mut logins = texts(cfg.get("owner_login"));
        logins.extend(texts(cfg.get("owner_logins")));
        logins.retain(|l| l != "unknown" && l.chars().count() >= 3);
        let mut user_ids = texts(cfg.get("owner_user_id"));
        user_ids.extend(texts(cfg.get("owner_user_ids")));
        Self {
            names: names
                .iter()
                .filter_map(|n| {
                    let parts: Vec<String> = n.split_whitespace().map(regex::escape).collect();
                    if parts.is_empty() {
                        return None;
                    }
                    let fwd = parts.join(r"\s+");
                    // `First Last` and `Last, First` (the form a pull writes message authors in)
                    let alt = if parts.len() >= 2 {
                        format!(
                            r"|{},\s*{}",
                            parts[parts.len() - 1],
                            parts[..parts.len() - 1].join(r"\s+")
                        )
                    } else {
                        String::new()
                    };
                    Regex::new(&format!(r"(?i)\b(?:{fwd}{alt})\b")).ok()
                })
                .collect(),
            logins: logins
                .iter()
                .filter_map(|l| {
                    Regex::new(&format!(
                        r"(?i)(?:^|[^\w.@-]){}(?:$|[^\w-])|(?i)\b{}@",
                        regex::escape(l),
                        regex::escape(l)
                    ))
                    .ok()
                })
                .collect(),
            addresses: texts(cfg.get("owner_addresses"))
                .into_iter()
                .map(|a| a.to_lowercase())
                .collect(),
            user_ids,
        }
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.names.is_empty()
            && self.logins.is_empty()
            && self.addresses.is_empty()
            && self.user_ids.is_empty()
    }

    /// Does `text` name the owner (display name, login, address or user id)?
    #[must_use]
    pub fn named_in(&self, text: &str) -> bool {
        if text.trim().is_empty() {
            return false;
        }
        let low = text.to_lowercase();
        self.names.iter().any(|r| r.is_match(text))
            || self.logins.iter().any(|r| r.is_match(text))
            || self.addresses.iter().any(|a| low.contains(a.as_str()))
            || self.user_ids.iter().any(|u| text.contains(u.as_str()))
    }
}

/// What a source reports about an item (the metadata of `spec/schemas/adapter/document_meta.schema.json`).
#[derive(Debug, Clone, Default)]
pub struct Facts {
    /// `meta.automated`: every message, comment or entry of the item was written by an automated system
    pub automated: bool,
    /// `meta.addressed_to_owner`, when the source knows
    pub addressed: Option<bool>,
    pub assignee: String,
    /// `meta.to`: the direct recipients
    pub to: Vec<String>,
    /// subject, description, entries, messages and body
    pub text: String,
}

/// The facts of a fetched item's metadata.
#[must_use]
pub fn facts_of(meta: &Value) -> Facts {
    let mut parts: Vec<String> = Vec::new();
    for k in ["subject", "title", "description", "body_text"] {
        if let Some(v) = meta.get(k).filter(|v| v.is_string()) {
            parts.push(py_str(v));
        }
    }
    for k in ["messages", "entries"] {
        for m in meta.get(k).and_then(Value::as_array).into_iter().flatten() {
            if let Some(t) = m.get("text").filter(|v| v.is_string()) {
                parts.push(py_str(t));
            }
        }
    }
    Facts {
        automated: meta.get("automated").is_some_and(|v| v.as_bool() == Some(true)),
        addressed: meta.get("addressed_to_owner").and_then(Value::as_bool),
        assignee: meta
            .get("assignee")
            .filter(|v| truthy(v))
            .map_or_else(String::new, py_str),
        to: texts(meta.get("to")),
        text: parts.join("\n"),
    }
}

/// An instruction to the reader: acknowledge, respond, approve, act before a deadline, a consequence if they do not.
static INSTRUCTION: LazyLock<Vec<Option<Regex>>> = LazyLock::new(|| {
    [
        r"(?i)\b(?:please\s+)?acknowledge\b",
        r"(?i)\baction\s+(?:is\s+)?required\b",
        r"(?i)\brequires?\s+your\s+(?:action|attention|response|reply|approval|acknowledg\w*|sign-?off|review)\b",
        r"(?i)\byour\s+(?:action|approval|response|reply|acknowledg\w*|sign-?off)\s+(?:is\s+)?(?:required|needed|requested)\b",
        r"(?i)\byou\s+(?:have\s+been|are|were)\s+(?:identified|named|listed|designated|selected)\s+as\b",
        r"(?i)\bplease\s+(?:respond|reply|approve|complete|confirm|resolve|change|sign|update)\b",
        r"(?i)\b(?:must|needs?\s+to)\s+(?:be\s+)?(?:acknowledg|respond|approv|complet|resolv|sign)\w*",
    ]
    .iter()
    .map(|p| rx(p))
    .collect()
});

/// The consequence of a deadline: `... will be (auto-)escalated / referred / reassigned / passed / handed over to <whom>`; group 1 is
/// the whom, as written (`the skip-level manager`, `Dana Pike`).
static CONSEQUENCE: LazyLock<Option<Regex>> = LazyLock::new(|| {
    rx(concat!(
        r"(?i)\b(?:will|shall)\s+(?:then\s+|automatically\s+)?be\s+(?:auto(?:matically)?[- ]?)?",
        r"(?:escalated|referred|reassigned|forwarded|passed|handed|routed)(?:\s+(?:on|over|up))?\s+to\s+",
        r"((?:the\s+|your\s+)?[^.;:,\n()]{2,60}?)(?:\s+(?:on|by|after|if|unless|for|within)\b|\s*[.;:,\n()]|\s*$)",
    ))
});

/// The same consequence in the present tense or as a move (`... is reassigned to`, `are passed to`, `goes to`, `will move up to`),
/// which reads as a consequence only after a condition in the same clause: `or`, `otherwise`, `failing that`, `after which`,
/// `after that`, `if not`, or an `un-...ed` state of the item (`unanswered`, `unconfirmed`). Group 1 is the whom.
static CONSEQUENCE_IF: LazyLock<Option<Regex>> = LazyLock::new(|| {
    rx(concat!(
        r"(?i)\b(?:or|otherwise|else|failing\s+that|after\s+(?:which|that)|thereafter|if\s+not|",
        r"un(?:answered|acknowledged|confirmed|resolved|reviewed|signed|approved|actioned|attended))\b[^.;:\n]{0,80}?\b",
        r"(?:(?:is|are|gets?)\s+(?:then\s+|automatically\s+)?(?:auto(?:matically)?[- ]?)?",
        r"(?:escalated|referred|reassigned|forwarded|passed|handed|routed)|(?:goes|passes|moves)|",
        r"(?:will|shall)\s+(?:then\s+|automatically\s+)?(?:go|pass|move))(?:\s+(?:on|over|up))?\s+to\s+",
        r"((?:the\s+|your\s+)?[^.;:,\n()]{2,60}?)(?:\s+(?:on|by|after|if|unless|for|within)\b|\s*[.;:,\n()]|\s*$)",
    ))
});

/// A report that the escalation happened: `has been escalated`, `was referred to`, `is now reassigned`, `was handed over to`.
static NOTICE: LazyLock<Option<Regex>> = LazyLock::new(|| {
    rx(
        r"(?i)\b(?:(?:has|have|had)\s+(?:now\s+|just\s+)?been|is\s+now|(?:was|were)(?:\s+automatically)?)\s+(?:auto(?:matically)?[- ]?)?(?:escalated|referred|reassigned)\b|\b(?:(?:has|have|had)\s+(?:now\s+|just\s+)?been|is\s+now|(?:was|were)(?:\s+automatically)?)\s+(?:passed|handed|routed)(?:\s+(?:on|over|up))?\s+to\b",
    )
});

const NUM_WORDS: [&str; 15] = [
    "zero", "one", "two", "three", "four", "five", "six", "seven", "eight", "nine", "ten", "eleven",
    "twelve", "thirteen", "fourteen",
];

static RELATIVE: LazyLock<Option<Regex>> = LazyLock::new(|| {
    rx(
        r"(?i)\bwithin\s+(\d{1,3}|one|two|three|four|five|six|seven|eight|nine|ten|eleven|twelve|thirteen|fourteen)\s+(business\s+|working\s+|calendar\s+)?(day|week)s?\b",
    )
});

macro_rules! month_rx {
    () => {
        r"(jan(?:uary)?|feb(?:ruary)?|mar(?:ch)?|apr(?:il)?|may|june?|july?|aug(?:ust)?|sep(?:t(?:ember)?)?|oct(?:ober)?|nov(?:ember)?|dec(?:ember)?)\.?"
    };
}

static ABSOLUTE: LazyLock<Option<Regex>> = LazyLock::new(|| {
    rx(concat!(
        r"(?i)\b(?:by|before|no\s+later\s+than|on\s+or\s+before|until)\s+(?:\w+day,?\s+)?(?:(\d{4})-(\d{2})-(\d{2})|",
        month_rx!(),
        r"\s+(\d{1,2})(?:st|nd|rd|th)?,?\s+(\d{4})|(\d{1,2})\s+",
        month_rx!(),
        r",?\s+(\d{4}))\b"
    ))
});

fn month_no(m: &str) -> i64 {
    let m = m.to_lowercase();
    [
        "jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec",
    ]
    .iter()
    .position(|p| m.starts_with(p))
    .map_or(0, |i| i64::try_from(i).unwrap_or(0) + 1)
}

/// `YYYY-MM-DD` -> epoch day.
#[must_use]
pub fn epoch_day(d: &str) -> Option<i64> {
    let y = d.get(0..4)?.parse().ok()?;
    let m = d.get(5..7)?.parse().ok()?;
    let dd = d.get(8..10)?.parse().ok()?;
    if d.len() != 10 || !(1..=12).contains(&m) || dd < 1 || dd > crate::tz::month_days(y, m) {
        return None;
    }
    crate::tz::days_from_civil(y, m, dd)
}

#[must_use]
pub fn day_of(z: i64) -> String {
    let (y, m, d) = crate::tz::civil_from_days(z);
    format!("{y:04}-{m:02}-{d:02}")
}

/// A deadline with a consequence: the ask's due day and its escalation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Clause {
    /// the stated deadline (`YYYY-MM-DD`)
    pub due: String,
    /// who it escalates to, as written
    pub to: String,
    /// the day it escalates (the deadline)
    pub at: String,
    /// the deadline was relative (`within 7 days`), counted from the anchor day
    pub relative: bool,
}

/// The clause of `text`: a consequence (`... or it will be referred to the skip-level manager`, `after which it is reassigned to
/// Dana Pike`) with a deadline in the same
/// passage (`within 7 days` counted from `anchor` — the item's creation day, never the day it was read — or `by 2030-03-11`).
/// A consequence without a deadline (`escalate if you need help`, `will be escalated to the lead`) is no clause.
#[must_use]
pub fn escalation_clause(text: &str, anchor: &str) -> Option<Clause> {
    let (rel_rx, abs_rx) = (RELATIVE.as_ref()?, ABSOLUTE.as_ref()?);
    let mut hits: Vec<regex::Captures<'_>> = [&CONSEQUENCE, &CONSEQUENCE_IF]
        .iter()
        .filter_map(|r| r.as_ref())
        .flat_map(|r| r.captures_iter(text))
        .collect();
    hits.sort_by_key_dyn(|c| c.get(0).map_or(usize::MAX, |m| m.start()));
    hits.iter()
        .find_map(|c| clause_at(text, anchor, c, rel_rx, abs_rx))
}

fn clause_at(
    text: &str,
    anchor: &str,
    c: &regex::Captures<'_>,
    rel_rx: &Regex,
    abs_rx: &Regex,
) -> Option<Clause> {
    {
        let whole = c.get(0)?;
        let to = c.get(1)?.as_str().trim().to_string();
        let lo = floor_char(text, whole.start().saturating_sub(400));
        let hi = ceil_char(text, (whole.end() + 200).min(text.len()));
        let passage = &text[lo..hi];
        let at_rel = whole.start() - lo;
        let near = |s: usize| s.abs_diff(at_rel);
        let rel = rel_rx
            .captures_iter(passage)
            .min_by_key(|r| r.get(0).map_or(usize::MAX, |m| near(m.start())));
        let abs = abs_rx
            .captures_iter(passage)
            .min_by_key(|r| r.get(0).map_or(usize::MAX, |m| near(m.start())));
        let pick_abs = match (&rel, &abs) {
            (Some(r), Some(a)) => near(a.get(0)?.start()) < near(r.get(0)?.start()),
            (None, Some(_)) => true,
            _ => false,
        };
        let due = if pick_abs {
            let a = abs?;
            let g = |i: usize| a.get(i).map(|m| m.as_str());
            let (y, m, d): (i64, i64, i64) = if let Some(y) = g(1) {
                (y.parse().ok()?, g(2)?.parse().ok()?, g(3)?.parse().ok()?)
            } else if let Some(mo) = g(4) {
                (g(6)?.parse().ok()?, month_no(mo), g(5)?.parse().ok()?)
            } else {
                (g(9)?.parse().ok()?, month_no(g(8)?), g(7)?.parse().ok()?)
            };
            let day = format!("{y:04}-{m:02}-{d:02}");
            epoch_day(&day)?;
            (day, false)
        } else {
            let r = rel?;
            let a = epoch_day(anchor)?;
            let n_s = r.get(1)?.as_str().to_lowercase();
            let n: i64 = n_s.parse().ok().or_else(|| {
                NUM_WORDS
                    .iter()
                    .position(|w| *w == n_s)
                    .and_then(|i| i64::try_from(i).ok())
            })?;
            let business = r.get(2).is_some_and(|m| {
                let w = m.as_str().to_lowercase();
                w.starts_with("business") || w.starts_with("working")
            });
            let weeks = r.get(3).is_some_and(|m| m.as_str().eq_ignore_ascii_case("week"));
            let z = if weeks {
                a + 7 * n
            } else if business {
                let mut z = a;
                let mut left = n;
                while left > 0 {
                    z += 1;
                    // 1970-01-01 was a Thursday: (z + 4) mod 7 is 0 on a Sunday, 6 on a Saturday
                    if !matches!((z + 4).rem_euclid(7), 0 | 6) {
                        left -= 1;
                    }
                }
                z
            } else {
                a + n
            };
            (day_of(z), true)
        };
        Some(Clause {
            at: due.0.clone(),
            due: due.0,
            to,
            relative: due.1,
        })
    }
}

fn floor_char(s: &str, mut i: usize) -> usize {
    while i > 0 && !s.is_char_boundary(i) {
        i -= 1;
    }
    i
}

fn ceil_char(s: &str, mut i: usize) -> usize {
    while i < s.len() && !s.is_char_boundary(i) {
        i += 1;
    }
    i
}

/// Does `text` report that an escalation happened (`has been referred to`, `was escalated`)?
#[must_use]
pub fn escalated_notice(text: &str) -> bool {
    NOTICE.as_ref().is_some_and(|r| r.is_match(text))
}

/// Does `text` carry an instruction to its reader (or a deadline with a consequence, or a report that it was escalated)?
#[must_use]
pub fn instruction(text: &str) -> bool {
    INSTRUCTION.iter().flatten().any(|r| r.is_match(text))
        || [&CONSEQUENCE, &CONSEQUENCE_IF]
            .iter()
            .any(|r| r.as_ref().is_some_and(|r| r.is_match(text)))
        || escalated_notice(text)
}

/// The decision on one automated item.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    /// taken: why
    Keep(&'static str),
    /// dropped: the reason recorded (starts `automated`)
    Drop(&'static str),
}

/// Is the item addressed to the owner?
#[must_use]
pub fn addressed(f: &Facts, owner: &Owner) -> bool {
    f.addressed == Some(true)
        || owner.named_in(&f.assignee)
        || (f.to.len() == 1 && owner.named_in(&f.to[0]))
        || owner.named_in(&f.text)
}

/// The rule (see the module doc). An item that is not automated is always taken.
#[must_use]
pub fn judge(f: &Facts, owner: &Owner) -> Verdict {
    if !f.automated {
        return Verdict::Keep("not automated");
    }
    match (addressed(f, owner), instruction(&f.text)) {
        (true, true) => Verdict::Keep("automated, addressed to the owner with an instruction"),
        (true, false) => Verdict::Drop("automated notice without an instruction to the owner"),
        (false, _) => Verdict::Drop("automated, not addressed to the owner"),
    }
}

/// A drop reason that says the item was automation (`automation only (fetch)`, an agent's `automated notice`, `bot message`): a
/// decision the automation rule makes, re-made when the rule version changes.
#[must_use]
pub fn is_automation_reason(reason: &str) -> bool {
    static R: LazyLock<Option<Regex>> = LazyLock::new(|| rx(r"(?i)automat|notif|\bbots?\b|no-?reply"));
    R.as_ref().is_some_and(|r| r.is_match(reason))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_pattern_compiles() {
        assert!(INSTRUCTION.iter().all(Option::is_some));
        for r in [&CONSEQUENCE, &CONSEQUENCE_IF, &NOTICE, &RELATIVE, &ABSOLUTE] {
            assert!(r.is_some());
        }
        assert!(is_automation_reason("automation only (fetch)") && !is_automation_reason("duplicate"));
    }
}
