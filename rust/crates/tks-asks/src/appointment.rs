//! stale-asks APP-1 (C3-3 (a)): a past appointment or attendance is not owed work. An open ask whose text is to take part in a
//! meeting, a talk, a 1:1 or a follow-up (an attendance verb, or a meeting phrase) on a day that has passed lapses, basis
//! `appointment_past`, like A9F-1's arrival sub-ask. Kept open: a task around a meeting (its head verb schedules, sets up, shares,
//! sends, confirms, reaches out, discusses, reviews, ...), a `meet the goal / deadline / metric`, and an appointment someone PROPOSED to
//! the reader and still waits on (a `?` in the quote, `pending ... confirmation`): its answer is still owed.

use crate::py::{Rx, chars};

/// A meeting phrase: `meet` (not `meet the goal / deadline / metrics ...`), `1:1`, `one-on-one`, a `follow-up call / meeting / on
/// <weekday>`.
static MEETING: Rx = Rx::new(
    r"\b(?:meet(?:s|ing)?\b(?!\s+(?:the|a|an|its|our|this|that|their|all|every|each)?\s*(?:\w+\s+)?(?:goals?|deadlines?|bar|targets?|requirements?|metrics?|criteria|slas?|expectations?|standards?|needs?|thresholds?)\b)|1:1|one[\s-]on[\s-]one|follow[\s-]?up\s+(?:call|meeting|on\s+(?:mon|tues|wednes|thurs|fri|satur|sun)day))",
    true,
);

/// A leading `By <day>,` / `On <day>,` before an imperative.
static LEAD: Rx = Rx::new(r"^\s*(?:by|on|before|after|at)\s+[^,]{1,40},\s*", true);

/// The head verb: the word after a modal or `to` (`will have`, `agreed to continue`, `asked Ana to get`).
static FIRST_VERB: Rx = Rx::new(
    r"\b(?:will|to|shall|must|should|would|needs?\s+to|agreed\s+to|asked\s+\S+(?:\s+\S+)?\s+to)\s+(?:also\s+|then\s+|please\s+)?([a-z]+)",
    true,
);

/// An imperative's first word.
static FIRST_WORD: Rx = Rx::new(r"\s*(?:please\s+)?([a-z]+)", true);

/// The proposer still waits: `pending ... confirmation`.
static PENDING: Rx = Rx::new(r"\bpending\b[^.]{0,40}\bconfirm", true);

/// Head verbs of a task around a meeting: the ask is the task, not the attendance.
pub const TASK_VERBS: [&str; 30] = [
    "confirm",
    "share",
    "send",
    "schedule",
    "set",
    "setup",
    "arrange",
    "book",
    "organize",
    "organise",
    "reach",
    "discuss",
    "evaluate",
    "review",
    "prepare",
    "write",
    "update",
    "create",
    "draft",
    "ask",
    "check",
    "look",
    "find",
    "get",
    "provide",
    "submit",
    "file",
    "fix",
    "investigate",
    "plan",
];

/// The head verb of an ask's text, lower-cased ("" when it has none).
#[must_use]
pub fn head_verb(text: &str) -> String {
    let t = LEAD.sub("", text);
    let c = chars(&t);
    if let Some(m) = FIRST_VERB.get().search(&c) {
        return m.text(&c, 1).unwrap_or_default().to_lowercase();
    }
    FIRST_WORD
        .match_at0(&t)
        .and_then(|(c, m)| m.text(&c, 1))
        .unwrap_or_default()
        .to_lowercase()
}

/// APP-1: the ask is to attend an appointment (its day is the caller's test), not a task around one, and nobody waits on its answer.
#[must_use]
pub fn is_appointment(text: &str, quote: &str) -> bool {
    !TASK_VERBS.contains(&head_verb(text).as_str())
        && (crate::chat::attend_words(text) || MEETING.found(text))
        && !quote.contains('?')
        && !PENDING.found(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn patterns_compile() {
        for r in [&MEETING, &LEAD, &FIRST_VERB, &FIRST_WORD, &PENDING] {
            r.check().unwrap();
        }
    }

    #[test]
    fn head_verb_reads_modal_imperative_and_lead() {
        for (t, want) in [
            ("Oriel Vance will have a follow-up on Monday.", "have"),
            ("By 3/14, confirm with leadership the plan.", "confirm"),
            ("Attend the town hall on 2030-03-04.", "attend"),
            (
                "Ysolde Marr asked Brannoc Tull to get someone to join the call.",
                "get",
            ),
            ("Brannoc agreed to continue the 1:1 today.", "continue"),
            ("Please share the deck.", "share"),
        ] {
            assert_eq!(head_verb(t), want, "{t}");
        }
    }
}
