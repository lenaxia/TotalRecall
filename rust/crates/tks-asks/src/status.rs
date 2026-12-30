//! status-asks SR-1: the reader's own status report is no open ask. A row the reader wrote about their own work whose source
//! sentence reports state or progress and promises nothing (`Catching up on the thread now`, `FYI the rollout finished in two
//! regions`, `<thing> is acting up again`, `highlighted the areas that changed`) is listed with the asks that only involve the reader,
//! unless it also names a future act or time or carries a due.
//!
//! Every test is a sentence form, none a word, person or document of a data set:
//! - a table or field row (a `|` cell, two `Key: value` fields) is no sentence: never a status report;
//! - a future act, a time ahead or an obligation (`will`, `'ll`, `going to`, `let me`, `plan to`, `need to`, `can`, `happy to`, `owe`,
//!   `by <time>`, `tomorrow`, a weekday, a date) makes it a promise;
//! - a status label opening it (`FYI`, `Status:`, `Update:`, `Heads up`);
//! - a progressive report of an act in progress (`I'm / we're ... Xing`, a subjectless `Xing up / on / now ...` opening it) that makes
//!   nothing for anyone: no creating verb (`putting together`, `preparing`, `drafting`), no purpose (`to <verb>`), no beneficiary
//!   (`for <x>`), no person object (`Xing you`); a gerund subject (`Xing the UI is ...`) is no report;
//! - a thing's state (`<thing> is / was Xing | done | blocked | back ...`), not `I`, `we` or a named person's act;
//! - a past report of the reader's act (`I've Xed`, `highlighted ...`, `Done:`);
//! - a bare verb opening the sentence (an imperative, a note-to-self action line) is never a status report.

use crate::py::{Rx, chars};

/// Adverbs a progressive or a state may carry before its verb (`I'm still Xing`, `<thing> is now Xing`).
macro_rules! adverbs {
    () => {
        r"(?:(?:currently|still|now|just|already|actively|also|actually|literally|slowly|finally)\s+)*"
    };
}
/// Discourse words a sentence may open with before its subject (`So`, `ok,`, `yeah`).
macro_rules! discourse {
    () => {
        r"(?:(?:so|ok|okay|and|but|also|yeah|yes|sure|fyi)\b[\s,]*)*"
    };
}

/// A table cell or two `Key: value` fields: a field row, not a sentence.
static FIELD_ROW: Rx = Rx::new(
    r"\||\b[a-z][a-z ]{1,20}:\s*[^\s:]+[^:]*\b[a-z][a-z ]{1,20}:",
    true,
);
/// A future act, a time ahead or an obligation anywhere in the sentence.
static PROMISE: Rx = Rx::new(
    concat!(
        r"\b(?:will|wil|shall|won[’']?t|gonna|going\s+to|[a-z]+[’']ll|ill|i\s+ll|let\s+me|lemme|let[’']?s|lets|plan(?:ning)?\s+to|intend\s+to|about\s+to|need\s+to|needs\s+to|have\s+to|has\s+to|must|should|want\s+to|would\s+like\s+to|owe|owes|owed|on\s+my\s+plate|on\s+me|i\s+can|we\s+can|i\s+could|happy\s+to|glad\s+to|tomorrow|tmrw|tonight|shortly|soon|asap|later|next\s+(?:week|month|quarter|sprint|time)|by\s+(?:eod|eow|cob|end\s+of|the\s+end|mon|tue|wed|thu|fri|sat|sun|\d)|",
        weekday!(),
        r"\b|\d{1,2}/\d{1,2}|\d{4}-\d{2}-\d{2}|",
        month_day!(),
        r")\b"
    ),
    true,
);
/// A status label opening the sentence: `FYI`, `Heads up`, or a status word followed by a separator.
static LABEL: Rx = Rx::new(
    r"\W*(?:fyi|f\.y\.i\.|heads[\s-]up|(?:status|update|quick\s+update|progress|current\s+state|note)\s*[:\-–—,])",
    true,
);
/// A bare verb opening the sentence: an imperative or a note-to-self action line.
static IMPERATIVE: Rx = Rx::new(
    r"\W*(?:\*\*?action:?\*\*?:?\s*)?(?:please\s+)?(?:add|ask|book|brief|bump|call|chase|check|compile|confirm|connect|create|cut|decide|determine|discuss|document|draft|email|enter|file|find|fix|follow|get|give|go|help|investigate|join|list|locate|look|make|meet|merge|message|move|open|ping|plan|post|prepare|provide|pull|push|put|reach|read|redrive|remind|request|resolve|retry|review|revise|run|schedule|send|set|share|sign|start|submit|sync|take|talk|tell|test|track|triage|try|update|use|verify|write)\b",
    true,
);
/// `I'm / I am / we're / we are (currently, still, now, ...) Xing`, not a plan or a state (`going`, `hoping`, `happy`, `out`).
static PROG_FIRST: Rx = Rx::new(
    concat!(
        r"(?:^|[\s(“'])(?:i|we)\s*(?:[’']m|[’']re|\s+am|\s+are)\s+",
        adverbs!(),
        r"(?!(?:going|gonna|planning|hoping|trying|thinking|wondering|considering|willing|looking\s+forward|happy|glad|sorry|out|off|back|free|available|around)\b)[a-z]{2,}ing\b"
    ),
    true,
);
/// A subjectless progressive opening the sentence, after a discourse word: `So cleaning up now`, `Catching up on the thread`.
static PROG_BARE: Rx = Rx::new(
    concat!(
        r"\W*",
        discourse!(),
        adverbs!(),
        r"(?!(?:during|bring|nothing|something|anything|everything|morning|evening|meeting|building|following|pending|according|regarding|including|thing|king|ring|string|spring|sing|wing|ping)\b)[a-z]{3,}ing\s+(?:now\b|on|up|at|into|through|over|in|with|to|out|back|around|together|for|a|an|the|my|our|this|that|these|those|it|them|him|her|you)\b"
    ),
    true,
);
/// A gerund subject (`Customizing the UI is a coming feature`): a statement about an activity, not a report of one.
static GERUND_SUBJECT: Rx = Rx::new(
    r"\W*[a-z]{3,}ing\b(?:\s+\S+){0,5}?\s+(?:is|are|was|were|has|have|seems|looks|would|could|can|might)\b",
    true,
);
/// The act in progress makes something for someone: a creating verb, a purpose, a beneficiary, a person object.
static DELIVERS: Rx = Rx::new(
    r"\b(?:putting\s+together|pulling\s+together|preparing|prepare|writing|drafting|building|making|creating|compiling|setting\s+up|assembling|collecting|gathering|organizing|scheduling)\b|\bto\s+(?!(?:the|a|an|my|our|your|his|her|their|this|that|it|me|you|him|them|us|everyone|everybody)\b)[a-z]{2,}\b|\bfor\s+(?!now\b|a\s+(?:bit|while|sec|second|minute|moment)\b)\S|\b[a-z]{3,}ing\s+(?:you|him|her|them|everyone|everybody|all|the\s+team)\b",
    true,
);
/// A thing's state: a short noun phrase, then `is / are / was / has been` and a progressive or a state word.
static THING_STATE: Rx = Rx::new(
    concat!(
        r"\W*(?:the\s+|this\s+|that\s+|it\s+|its?\s+|our\s+|my\s+)?[A-Za-z0-9_.\-/`]+(?:\s+[A-Za-z0-9_.\-/`]+){0,3}\s+(?:is|are|was|were|has\s+been|have\s+been)\s+",
        adverbs!(),
        r"(?:[a-z]{3,}ing|done|complete|completed|fixed|resolved|blocked|stuck|green|red|deployed|merged|live|up|down|back|underway|in\s+progress|on\s+track)\b"
    ),
    true,
);
/// The subject is the reader or their team: not a thing's state.
static READER_SUBJECT: Rx = Rx::new(concat!(r"\W*", discourse!(), r"(?:i|we)\b"), true);
/// A named person's reported act (`<Name> noting ...`, a meeting summary's narrative): not a thing's state.
static NAMED_SUBJECT: Rx = Rx::new(
    r"\W*(?:[A-Z][a-z]+\s+){1,2}(?:noting|indicated|said|mentioned|asked|noted|wanted|agreed|offered|proposed)\b",
    false,
);
/// A past report of the reader's act: `I've Xed`, `we Xed`, `Done:`, a subjectless past verb of a reported act.
static PAST: Rx = Rx::new(
    r"\W*(?:(?:i|we)\s*(?:[’']ve|\s+have|\s+had)\s+(?:already\s+|just\s+)?[a-z]{3,}(?:ed|en|t)\b|(?:i|we)\s+(?:already\s+|just\s+)?[a-z]{3,}ed\b|done\s*[:\-]|(?:highlighted|sent|pinged|shared|posted|added|updated|fixed|merged|filed|opened|closed|started|finished|completed|reviewed|approved|created|wrote|submitted|asked|told|replied|responded|followed\s+up)\s)",
    true,
);
/// The first sentence of a text.
static SENTENCE_END: Rx = Rx::new(r"(?<=[.!?])\s+", false);

/// The status form of the reader's sentence when it reports state or progress and promises nothing (`label`, `progress`, `state`,
/// `past`), else `None`. See the module text.
#[must_use]
pub fn status_report(quote: &str) -> Option<&'static str> {
    let q = quote.trim();
    if q.is_empty() || FIELD_ROW.found(q) || PROMISE.found(q) {
        return None;
    }
    let t = chars(q);
    let starts = |rx: &Rx| rx.get().match_start(&t).is_some();
    if starts(&LABEL) {
        return Some("label");
    }
    let first = SENTENCE_END.get().search(&t).map_or(&t[..], |m| &t[..m.start()]);
    if IMPERATIVE.get().match_start(first).is_some() {
        return None;
    }
    if PROG_FIRST.found(q) || (starts(&PROG_BARE) && !starts(&GERUND_SUBJECT)) {
        return (!DELIVERS.found(q)).then_some("progress");
    }
    if starts(&THING_STATE) {
        return (!starts(&READER_SUBJECT) && !starts(&NAMED_SUBJECT)).then_some("state");
    }
    starts(&PAST).then_some("past")
}

#[cfg(test)]
pub(crate) fn constants() -> Vec<&'static Rx> {
    vec![
        &FIELD_ROW,
        &PROMISE,
        &LABEL,
        &IMPERATIVE,
        &PROG_FIRST,
        &PROG_BARE,
        &GERUND_SUBJECT,
        &DELIVERS,
        &THING_STATE,
        &READER_SUBJECT,
        &NAMED_SUBJECT,
        &PAST,
        &SENTENCE_END,
    ]
}
