//! How an open ask was settled without a record of its own (decisions A6b-1..A6b-6), pure rules over the words of the ask and of the
//! records after it. [`crate::my_asks`] and [`crate::evidence`] apply them when the view is built; nothing here changes a stored row.
//!
//! - A6b-1 an information question to the reader that another participant answered in its thread (`Are they all X?` -> `all 30 are
//!   X`): [`info_question`], [`answers_question`].
//! - A6b-2 the reader's offer to stand in when other people are absent (`if both A and B are out I can moderate`) for a dated event:
//!   [`fallback_offer`]; once the day has passed it is moot.
//! - A6b-4 a routing or delegation ask (`help me with a POC`, `will have my on-call look at it`): [`routes_work`]; the reader's later
//!   request to another person that names the same identifier hands it off.
//! - A6b-6 an act the reader reports in progress, or one within the conversation it was said in (`I'm pushing back on them`, `I'm on
//!   the call and will be responding`, `before the discussion starts`): [`in_progress`]; its window is the day it was said.
//!
//! Every rule is a grammatical form; none names a word, person or document of a data set.

use std::collections::BTreeSet;

use crate::closure::{ids_in, item_words, reports_asking};
use crate::py::Rx;

/// A6b-1: the first words of a question that asks for information (`Are they ...?`, `Is it ...?`, `Which ...?`, `How many ...?`), not
/// a request to act (`Can you ...?`, `Could you ...?`) and not a suggestion (`How about ...?`).
static QUESTION_HEAD: Rx = Rx::new(
    r"^(?:(?:ok|okay|so|and|but|also|hi|hey|thanks)[,!]?\s+)*(?:are|is|was|were|do|does|did|has|have|had|which|what|whose|who|where|whether|how\s+(?:many|much|long|often))\b",
    true,
);
/// A request or a suggestion put as a question: no information is asked.
static ACT_QUESTION: Rx = Rx::new(
    r"\b(?:can|could|would|will)\s+(?:you|u)\b|\bplease\b|\bhow\s+about\b|\bwhat\s+about\b|\bdo\s+you\s+(?:mind|want|wanna)\b|\bhow\s+(?:are|r)\s+(?:you|u)\b",
    true,
);

/// A6b-1: does the quote put an information question (its sentences read one by one: a mention or a statement may come before it,
/// `@Dana Ivo has 12. Are they all X?`) (see [`QUESTION_HEAD`]), or does the record report someone asking whether / if /
/// which (`<A> asked <B> whether ...`)?
#[must_use]
pub fn info_question(text: &str, quote: &str) -> bool {
    let mut asks = false;
    let mut cur = String::new();
    for c in quote.chars() {
        cur.push(c);
        if matches!(c, '.' | '!' | '?' | '\n') {
            let s = cur.trim();
            asks |= c == '?' && QUESTION_HEAD.found(s) && !ACT_QUESTION.found(s);
            cur.clear();
        }
    }
    asks || (reports_asking(text) && !ACT_QUESTION.found(quote) && !crate::closure::conversational(text))
}

/// A record that defers or asks back answers nothing (`will check`, `not sure`, a question).
static NO_ANSWER: Rx = Rx::new(
    r"\?|\b(?:not\s+sure|don[’']?t\s+know|no\s+idea|tbd|will\s+(?:check|confirm|look|find\s+out|get\s+back)|looking\s+into|checking)\b",
    true,
);
/// How many item words a later statement shares with the question to answer it.
pub const ANSWER_WORDS: usize = 2;

/// A6b-1: does a later record (`kind`, `status`, `text` of a record of another participant's message in the ask's thread) answer the
/// question? A finished statement (an event or a decision, or a record stated done) that reports no asking, defers nothing, and shares
/// [`ANSWER_WORDS`] item words with the question (`skip`: the reader's name forms).
#[must_use]
pub fn answers_question(
    question: &str,
    kind: &str,
    status: &str,
    text: &str,
    skip: &dyn Fn(&str) -> bool,
) -> bool {
    if !(matches!(kind, "event" | "decision") || status == "done")
        || reports_asking(text)
        || NO_ANSWER.found(text)
    {
        return false;
    }
    item_words(question, skip)
        .intersection(&item_words(text, skip))
        .count()
        >= ANSWER_WORDS
}

/// A6b-2: a condition on other people's absence (named people, `he`, `she`, `they`; not a thing: `if the numbers are out`) (`if both A and B are out`, `if Pat is OOO`, `in case Lee can't make it`, `if nobody
/// else can`): the speaker stands in only then.
fn absent_if() -> &'static Rx {
    static CELL: std::sync::OnceLock<Rx> = std::sync::OnceLock::new();
    tks_site::cached(&CELL, make_absent_if)
}

fn make_absent_if() -> Rx {
    // the site profile's away words (`tks_site` `away_words`) count as `out` too
    let mut away = String::new();
    for w in &tks_site::site().away_words {
        let e = tks_site::escape(w);
        away.push('|');
        away.push_str(&e);
        away.push('|');
        away.push_str(&e.to_uppercase());
    }
    Rx::new(
        Box::leak(
            format!(
                r"\b(?:[Ii]f|[Ii]n\s+case)\s+(?:both\s+|either\s+|neither\s+)?(?:@?[A-Z][\w.'’-]*(?:\s+[A-Z][\w.'’-]*)?(?:\s*(?:,|and|&|or)\s*@?[A-Z][\w.'’-]*(?:\s+[A-Z][\w.'’-]*)?)*|he|she|they)\s+(?:(?:is|are)(?:\s+still|\s+both|\s+all)?|ends?\s+up|happens?\s+to\s+be)\s+(?:both\s+|all\s+)?(?:out|away|ooo|OOO{away}|off|unavailable|not\s+(?:available|around|there|in)|sick|busy|on\s+(?:leave|vacation|PTO|pto|LoA|loa))\b|\b(?:[Ii]f|[Ii]n\s+case)\s+(?:@?[A-Z][\w.'’-]*(?:\s+[A-Z][\w.'’-]*)?(?:\s*(?:,|and|&|or)\s*@?[A-Z][\w.'’-]*)*|he|she|they)\s+(?:can[’']?t|cannot|can\s+not|won[’']?t\s+be\s+able\s+to|isn[’']?t\s+able\s+to|aren[’']?t\s+able\s+to|(?:is|are)\s+unable\s+to)\s+(?:make\s+it|attend|join|cover|come|be\s+there|do\s+it|run\s+it)\b"
            )
            .into_boxed_str(),
        ),
        false,
    )
}

/// A6b-2: the speaker's offer to stand in when other people are absent or nobody else takes it (see [`absent_if`] and
/// [`crate::closure::conditional_owner`]).
#[must_use]
pub fn fallback_offer(quote: &str) -> bool {
    absent_if().found(quote) || crate::closure::conditional_owner(quote)
}

/// A6b-4: an ask whose act is to route the work to someone (`help me with a POC`, `point me to who should own it`, `find the right
/// person`) or a promise to have someone else do it (`will have my on-call look at it`, `I'll get someone on my team to`).
static ROUTES: Rx = Rx::new(
    r"\bPOCs?\b|\bpoint\s+of\s+contact\b|\bright\s+(?:person|people|owner|team|contact)\b|\bwho\s+(?:should|can|could|would|will)\s+(?:own|drive|handle|take|look)\b|\b(?:forward|route|redirect|assign|delegate)\s+(?:this|it|that|them)\b|\b(?:have|get)\s+(?:my|our|the|an?|some(?:one|body)?|one\s+of\s+(?:my|our))\s*(?:[\w-]+\s+){0,2}?(?:on[- ]?call|engineers?|team|folks|people|devs?|someone|somebody|one)\b(?:\s+to)?\s+(?:look|check|take|work|fix|handle|investigate|review|help|reach|dig)\b",
    true,
);

/// A6b-4: the ask routes the work to someone (see [`ROUTES`]).
#[must_use]
pub fn routes_work(text: &str) -> bool {
    ROUTES.found(text)
}

/// A6b-4: a long number (five digits or more) that names one thing (an account, a PIR, a case), also at the end of a sentence; not an
/// amount or a decimal.
static LONG_NUMBER: Rx = Rx::new(r"(?<![\d.,$€£-])\d{5,}(?![\d%]|[.,]\d)", false);

/// A6b-4: the identifiers a text names: ticket and change keys ([`ids_in`]) and long numbers ([`LONG_NUMBER`]: an account, a PIR).
#[must_use]
pub fn identifiers(text: &str) -> BTreeSet<String> {
    let mut out = ids_in(text);
    let t = crate::py::chars(text);
    out.extend(
        LONG_NUMBER
            .get()
            .find_all(&t)
            .into_iter()
            .map(|m| t[m.start()..m.end()].iter().collect::<String>()),
    );
    out
}

/// A6b-6: the speaker reports an act in progress (`I'm pushing back on them`, `I'm pinging the owners`), is in the meeting it is about
/// (`I'm on the call`), or sets the act inside the conversation (`before the discussion starts`). Not a plan (`I'm going to`,
/// `I'm planning to`), not a state (`I'm out`, `I'm happy to`), and not one with a time of its own after the day (`tomorrow`, `next
/// week`, a weekday, a date): those keep their time.
static IN_PROGRESS: Rx = Rx::new(
    r"\bI\s*(?:[’']m|am)\s+(?:currently\s+|now\s+|already\s+|just\s+|actively\s+)?(?!going\b|gonna\b|planning\b|hoping\b|trying\b|thinking\b|wondering\b|considering\b|willing\b|looking\s+forward\b|bring\b|during\b|nothing\b|something\b|anything\b|everything\b)[a-z]{3,}ing\b|\bI\s*(?:[’']m|am)\s+(?:on|in)\s+the\s+(?:call|line|bridge|meeting|room)\b|\bbefore\s+(?:the\s+)?(?:discussion|meeting|call|review|session|readout)\s+(?:starts|begins|ends|is\s+over)\b",
    true,
);
static LATER_TIME: Rx = Rx::new(
    concat!(
        r"\b(?:tomorrow|tmrw|tonight|later\s+(?:today|this\s+week)|next\s+(?:week|month|quarter|sprint)|this\s+(?:week|weekend|afternoon|evening)|by\s+(?:eod|eow|cob)|eod|eow|",
        weekday!(),
        r"|\d{1,2}/\d{1,2}|\d{4}-\d{2}-\d{2}|",
        month_day!(),
        r")\b"
    ),
    true,
);

/// A6b-6: see [`IN_PROGRESS`].
#[must_use]
pub fn in_progress(quote: &str) -> bool {
    IN_PROGRESS.found(quote) && !LATER_TIME.found(quote)
}

#[cfg(test)]
pub(crate) fn constants() -> Vec<&'static Rx> {
    vec![
        &QUESTION_HEAD,
        &ACT_QUESTION,
        &NO_ANSWER,
        absent_if(),
        &ROUTES,
        &LONG_NUMBER,
        &IN_PROGRESS,
        &LATER_TIME,
    ]
}
