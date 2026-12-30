//! XD-1 / XD-2: an ask closed by a later message in ANOTHER document (a reply on the ticket that follows a mail ask, the next day's DM,
//! another channel, a mail), pure rules over the words of the ask and of the candidate message. [`crate::evidence`] finds the
//! candidates and applies them when the view is built; nothing here changes a stored row.
//!
//! A later document is LINKED to the ask by what a person copies or repeats when a conversation moves: a shared identifier or link
//! ([`crate::closure::ids_in`], [`urls`], a long number), a shared code-like name ([`strong_words`]: `KestrelNorthOps`, `pir_pipeline`, `ops4`),
//! two shared proper nouns with two shared item words, or the same pair of people (the ask's conversation, or a direct conversation
//! with its counterpart) within [`PAIR_DAYS`]. What the linked message must say depends on the ask's act ([`Act`]):
//! - `Do` (any act): the reader reports it finished ([`completes`]) in a message that names the item; a link by people alone needs
//!   the item's own words in the finished sentence (the same person asked about many things).
//! - `Inform` (`I'll let you know`, `will update you`): the reader's next message to the counterpart that states something about the
//!   ask's topic ([`statement`]).
//! - `Answer` (another person's question to the reader): the reader's next message to the asker in the same conversation that
//!   answers ([`statement`]) before the asker asks anything else.
//!
//! A progress note (`started`, `working on it`, `waiting for approvals`) closes nothing ([`reports_progress`]).
//!
//! Every rule is a grammatical or layout cue; none names a word, person or document of a data set.

use std::collections::BTreeSet;

use crate::closure::{bare_completion, distinctive, says_completed};
use crate::py::Rx;

/// XD-1: how far after the ask a linked document is read (days).
pub const XD_DAYS: i64 = 14;
/// XD-1: how far after the ask a document linked only by the pair of people is read (days): a conversation picked up again the next
/// day or two, not weeks later.
pub const PAIR_DAYS: i64 = 3;
/// XD-1: a question is answered in the conversation's next day at the latest.
/// (D3F-4: named `ANSWER_DAYS` before, like `waiting::WAIT_ANSWER_DAYS`, which is 2.)
pub const XD_ANSWER_DAYS: i64 = 1;
/// XD-1: an identifier or code-like name held by more than this many documents of the window is no link (a dashboard, a pipeline, a
/// team name that recurs in many conversations).
pub const LINK_DOCS_MAX: usize = 4;
/// XD-1: a statement informs or answers only with at least this many words (`ok`, `thanks!` say nothing).
pub const STATEMENT_WORDS: usize = 4;

/// What the ask asks to be done, which decides what closes it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Act {
    /// tell the counterpart something later (`I'll let you know`, `will update you`, `will get back to you`)
    Inform,
    /// answer another person's question
    Answer,
    /// any other act (send, review, migrate, fix)
    Do,
    /// SX-1: another person's question about where the work stands (`are you tracking this as green?`, `is it still on track?`, `any
    /// update on the rollout?`): an answer settles it, and so does the work finished, by the reader or by another person the question
    /// was put to together with the reader
    Status,
}

/// SX-1: a question about where the work stands: its health or schedule (`tracking it as green`, `on track`, `on schedule`), its
/// status or progress (`any update`, `status of`, `how is it going`, `had a chance to`).
static STATUS_ASK: Rx = Rx::new(
    r"\btrack(?:ing|ed)?\s+(?:\w+\s+){0,3}?as\s+(?:green|yellow|amber|red|on\s+track|at\s+risk)\b|\b(?:still\s+)?(?:on\s+track|on\s+schedule|on\s+target|at\s+risk|still\s+green)\b|\bany\s+(?:update|updates|progress|news)\b|\bstatus\s+(?:of|on)\b|\bhow\s+(?:is|are|['’]s)\s+(?:\w+\s+){0,4}?(?:going|coming\s+along|looking)\b|\b(?:have|had)\s+(?:you\s+)?(?:had\s+)?a\s+chance\s+to\b|\bwere\s+you\s+able\s+to\b",
    true,
);

/// SX-1: does the quote ask where the work stands (see [`STATUS_ASK`])?
#[must_use]
pub fn status_ask(quote: &str) -> bool {
    STATUS_ASK.found(quote)
}

/// XD-1: a promise to tell the counterpart later.
static INFORM: Rx = Rx::new(
    r"\b(?:let\s+(?:you|u|him|her|them|y[’']?all|[A-Z][\w.'-]*)\s+know|keep\s+(?:you|him|her|them)\s+(?:posted|updated|in\s+the\s+loop)|update\s+(?:you|him|her|them)|get\s+back\s+to\s+(?:you|him|her|them)|report\s+back|circle\s+back|(?:tell|ping|text|message)\s+(?:you|him|her|them))\b",
    true,
);
/// XD-1: a request or a suggestion put as a question (it asks for an act, not an answer).
static ACT_QUESTION: Rx = Rx::new(
    r"\b(?:can|could|would|will)\s+(?:you|u)\b|\bplease\b|\bpls\b|\bhow\s+about\b|\bwhat\s+about\b|\bdo\s+you\s+(?:mind|want|wanna)\b|\bwanna\b|\blet[’']?s\b",
    true,
);
/// XD-1: a progress note, a wait or a partial state: no completion (`started on it`, `waiting for 2 approvals`, `half done`).
static PROGRESS: Rx = Rx::new(
    r"^\W*(?:looking|investigating|checking|digging)\b|\b(?:looking\s+into|investigating|start(?:ed|ing)|working\s+on|in\s+progress|wip|partial(?:ly)?|half(?:way)?|almost|nearly|mostly|wait(?:ing)?\s+(?:for|on)|awaiting|pending|not\s+yet|still\s+(?:need|have|to|working|waiting)|blocked|stuck)\b",
    true,
);
/// XD-1: a reply that answers nothing yet: it defers (`let me talk to my eng`, `will check`), or it only acknowledges (`no worries`,
/// `thanks`).
static DEFERS: Rx = Rx::new(
    r"\b(?:let\s+me\s+(?:\w+\s+){0,2}(?:check|see|look|ask|talk|think|confirm|find|get\s+back|dig)|will\s+(?:\w+\s+)?(?:check|see|look|ask|talk|think|confirm|find\s+out|get\s+back|follow\s+up|dig)|not\s+sure|no\s+idea|don[’']?t\s+know)\b|^\W*(?:no\s+(?:worries|problem|prob)|np|thanks?|thank\s+you|ty|sorry|ok(?:ay)?|cool|nice|sounds\s+good|got\s+it)\b",
    true,
);
/// XD-1: a reply that opens with an answer to a yes / no question (`Yes`, `No,`, `I did not`, `it was`, `they are`).
static ANSWER_OPEN: Rx = Rx::new(
    r"^\W*(?:yes|yeah|yep|yup|no|nope|nah|correct|right|exactly|definitely|absolutely|(?:i|we|it|they|he|she|that)\s+(?:did|do|does|am|is|are|was|were|have|has|had)(?:n[’']?t|\s+not)?)\b(?!\s+(?:worries|problem))",
    true,
);
/// XD-1: a word of digits and a short unit (`5pm`, `8gb`, `30m`, `2nd`): a time or an amount, no name.
static UNIT: Rx = Rx::new(r"^\d+(?:[.,]\d+)?[a-z]{1,3}$", true);
/// XD-1: a sentence that opens with the speaker's own finished act (`filed the follow-up`, `I reviewed the doc`, `just migrated it`).
static OWN_DONE: Rx = Rx::new(
    r"^\W*(?:(?:ok(?:ay)?|so|alright|update|hi|hey)\s*[,:!.-]?\s+)?(?:@?\w+\s*,\s+)?(?:i\s+|i[’']ve\s+|i\s+have\s+|we\s+|we[’']ve\s+)?(?:(?:just|already|finally|now|also)\s+)?(?:filed|sent|submitted|posted|shared|merged|reviewed|deployed|fixed|updated|created|opened|raised|booked|scheduled|moved|migrated|published|uploaded|approved|completed|finished|closed|resolved|delivered|signed\s+off|replied|answered|cut|rolled\s+out|landed|shipped)\b",
    true,
);
/// XD-1: a link written in a message.
static URL: Rx = Rx::new(r"https?://[^\s<>()\[\]|`]+", true);

/// The act of an ask: `asked_by_other` when another person put it to the reader.
#[must_use]
pub fn act_of(quote: &str, asked_by_other: bool) -> Act {
    if asked_by_other && asks_reader_question(quote) && status_ask(quote) {
        Act::Status
    } else if asked_by_other && asks_reader_question(quote) {
        Act::Answer
    } else if !asked_by_other && INFORM.found(quote) {
        Act::Inform
    } else {
        Act::Do
    }
}

/// XD-1: the quote puts a question to the person it is said to (a sentence that ends with `?`), not a request to act (`can you`,
/// `please`) nor a suggestion.
#[must_use]
pub fn asks_reader_question(quote: &str) -> bool {
    crate::chat::sentences(quote)
        .iter()
        .any(|s| s.trim_end().ends_with('?') && !ACT_QUESTION.found(s))
}

/// XD-1: the sentence reports a wait, a start or a partial state.
#[must_use]
pub fn reports_progress(sentence: &str) -> bool {
    PROGRESS.found(sentence)
}

/// XD-1: the sentence reports the act finished: a bare completion (`Done, and deployed`, `sent!`) or a finished clause
/// ([`says_completed`]), and no progress note, no question.
#[must_use]
pub fn completes(sentence: &str) -> bool {
    let s = sentence.trim();
    !s.ends_with('?')
        && !reports_progress(s)
        && (bare_completion(s) || OWN_DONE.found(s) || says_completed(s))
}

/// XD-1: a message that tells the counterpart something: at least [`STATEMENT_WORDS`] words, not only questions, and no deferral
/// ([`crate::closure::gives_answer`]).
#[must_use]
pub fn statement(message: &str) -> bool {
    let sents = crate::chat::sentences(message);
    let told = sents.iter().any(|s| !s.trim_end().ends_with('?'));
    told && message.split_whitespace().count() >= STATEMENT_WORDS && crate::closure::gives_answer(message)
}

/// XD-1: the reply answers a question put to the reader: it opens with an answer word, or it shares an item word with the question
/// (`question_words` / `reply_words`), and it defers nothing.
#[must_use]
pub fn answers(reply: &str, shares_item: bool) -> bool {
    let first = crate::chat::sentences(reply)
        .into_iter()
        .next()
        .unwrap_or_default();
    statement(reply) && !DEFERS.found(&first) && (ANSWER_OPEN.found(&first) || shares_item)
}

/// XD-1: the sentence's subject is another person (a capitalised name `is_other` says is someone else, or `he` / `she` / `they`):
/// what it reports finished is that person's act.
#[must_use]
pub fn others_act(sentence: &str, is_other: &dyn Fn(&str) -> bool) -> bool {
    // a greeting or a name spoken to (`Ysolde, I reviewed it`) is no subject
    let mut toks: Vec<&str> = sentence.split_whitespace().collect();
    while toks.first().is_some_and(|t| t.ends_with(',')) {
        toks.remove(0);
    }
    let w: Vec<&str> = toks
        .into_iter()
        .map(|w| w.trim_matches(|c: char| !c.is_alphanumeric()))
        .filter(|w| !w.is_empty())
        .take(2)
        .collect();
    let Some(first) = w.first() else { return false };
    matches!(first.to_lowercase().as_str(), "he" | "she" | "they")
        || (first.chars().next().is_some_and(char::is_uppercase)
            && (is_other(first) || w.get(1).is_some_and(|s| is_other(&format!("{first} {s}")))))
}

/// XD-1: a code-like name: an inner capital after a lower-case letter (`KestrelNorthOps`), a digit together with letters (`v2`,
/// `ops4`), or an inner underscore or dot between letters (`pir_pipeline`).
#[must_use]
pub fn code_like(word: &str) -> bool {
    let cs: Vec<char> = word.chars().collect();
    if cs.len() < 3 || !cs.iter().any(|c| c.is_alphabetic()) {
        return false;
    }
    let camel = cs.windows(2).any(|w| w[0].is_lowercase() && w[1].is_uppercase());
    let digit = cs.iter().any(char::is_ascii_digit)
        && cs.iter().filter(|c| c.is_alphabetic()).count() >= 2
        && !UNIT.full(word);
    // an inner `_` or `.`; a hyphenated word is English as often as a name (`sign-off`, `follow-up`)
    let inner = cs
        .windows(3)
        .any(|w| w[0].is_alphanumeric() && matches!(w[1], '_' | '.') && w[2].is_alphanumeric());
    camel || digit || inner
}

/// XD-1: the code-like names of a text (lower-cased whole words, punctuation at the ends trimmed); a date, a version-less number or
/// a time is none.
#[must_use]
pub fn strong_words(text: &str) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    for w in text.split(|c: char| c.is_whitespace() || ",;:()[]{}\"'!?/`*<>|".contains(c)) {
        let w = w.trim_matches(|c: char| !c.is_alphanumeric());
        if w.chars().filter(char::is_ascii_digit).count() * 2 > w.chars().count() || w.contains('@') {
            continue; // mostly digits: a date, a number, a time
        }
        if code_like(w) {
            out.insert(w.to_lowercase());
        }
    }
    out
}

/// XD-1: the links of a text, without a trailing `.` or `,`.
#[must_use]
pub fn urls(text: &str) -> BTreeSet<String> {
    let t = crate::py::chars(text);
    URL.get()
        .find_all(&t)
        .into_iter()
        .map(|m| {
            t[m.start()..m.end()]
                .iter()
                .collect::<String>()
                .trim_end_matches(['.', ',', ';', ':', '>', '*'])
                .to_string()
        })
        .filter(|u| u.len() > 12)
        .collect()
}

/// XD-1: the proper nouns of a text that can tell one item from another ([`distinctive`]), without the people `skip` names.
#[must_use]
pub fn nouns(text: &str, skip: &dyn Fn(&str) -> bool) -> BTreeSet<String> {
    distinctive(text, skip)
}

/// XD-1: an author line as one key per person: the login of an address (`Tull, Brannoc <btull@x>` -> `btull`), else the lower-cased
/// name or login.
#[must_use]
pub fn author_key(author: &str) -> String {
    if let (Some(a), Some(b)) = (author.find('<'), author.find('@'))
        && a < b
    {
        return author[a + 1..b].trim().to_lowercase();
    }
    let a = author.trim();
    a.split('@').next().unwrap_or(a).trim().to_lowercase()
}

/// XD-1: a `Subject:` line of a document's leading header.
#[must_use]
pub fn subject_of(body: &str) -> String {
    body.lines()
        .take(15)
        .take_while(|l| !l.trim().is_empty())
        .find_map(|l| l.strip_prefix("Subject:"))
        .map(|s| s.trim().to_string())
        .unwrap_or_default()
}

/// XD-2: a firm promise of the reader's own (`I will have the doc to you today`), not a report of the act done (`sent it, will
/// follow up`).
static FIRM: Rx = Rx::new(
    r"\b(?:i\s+will|i[’']ll|ill|will|i\s+am\s+going\s+to|i[’']m\s+going\s+to|gonna|i\s+can)\b",
    true,
);

/// XD-2: the quote only promises the act (a firm future, no finished clause).
#[must_use]
pub fn only_promises(quote: &str) -> bool {
    FIRM.found(quote)
        && !says_completed(quote)
        && !crate::chat::sentences(quote).iter().any(|s| bare_completion(s))
}

/// FD-1 (ask-status): an ask to find something out: investigate, look into, dig into, debug or troubleshoot it, find or figure out
/// why / what / how, root-cause it.
static INVESTIGATE: Rx = Rx::new(
    r"\b(?:investigat\w*|look(?:s|ing)?\s+into|dig(?:s|ging)?\s+(?:in)?to|debug\w*|troubleshoot\w*|root[\s-]?caus(?:es?|ed|ing)\s+(?:it|th(?:is|at|e)|why)|(?:finds?|finding|figur(?:es?|ing))\s+out\s+(?:wh(?:y|at|ere|ether)|how))\b",
    true,
);
/// FD-1: a sentence that reports what the investigation found: the root cause, the cause, what caused it, what it turned out to be,
/// a red herring, the issue or problem found, in a sentence that nowhere says the finding is not reached (the lookahead: still
/// unknown, not found yet, still being looked for: `root cause unknown`, `no root cause yet`, `haven't found the cause`).
static FINDING: Rx = Rx::new(
    r"^(?![\s\S]*\b(?:un(?:known|clear)|not\s+(?:yet\s+)?(?:known|found|clear|sure|determined|identified)|no\s+(?:(?:root[\s-]?)?cause|idea)|haven[’']?t\s+(?:yet\s+)?(?:found|identified)|(?:still|now)\s+(?:look|investigat|digg|try|search)ing|looking\s+for\s+the|trying\s+to\s+(?:find|figure)|tbd|yet\s+to\s+be)\b)[\s\S]*?\b(?:root[\s-]?cause|the\s+cause\s+(?:is|was|of)|(?:is|was|were|are)\s+caused\s+by|turn(?:ed|s)\s+out|red\s+herring|the\s+(?:issue|problem|bug|culprit)\s+(?:is|was)|found\s+(?:the|a)\s+(?:issue|problem|bug|cause|culprit))\b",
    true,
);

/// FD-1: does the ask's text or quote ask to find something out (see [`INVESTIGATE`])? (the class test's view of [`finds`])
#[cfg(test)]
#[must_use]
pub fn investigates(text: &str) -> bool {
    INVESTIGATE.found(text)
}

/// FD-1: the ask (its text or its quote) asks to find something out and one of `sentences` reports the finding.
#[must_use]
pub fn finds(ask: &crate::closure::Ev, sentences: &[String]) -> bool {
    (INVESTIGATE.found(&ask.text) || INVESTIGATE.found(&ask.quote))
        && sentences.iter().any(|s| reports_finding(s))
}

/// FD-1: does the sentence report a finding (see [`FINDING`]), not a question and not a finding still missing?
#[must_use]
pub fn reports_finding(sentence: &str) -> bool {
    let s = sentence.trim();
    !s.ends_with('?') && FINDING.found(s)
}

#[cfg(test)]
pub(crate) fn xd_constants() -> Vec<&'static Rx> {
    vec![
        &INFORM,
        &ACT_QUESTION,
        &PROGRESS,
        &DEFERS,
        &ANSWER_OPEN,
        &OWN_DONE,
        &UNIT,
        &URL,
        &FIRM,
        &STATUS_ASK,
        &INVESTIGATE,
        &FINDING,
    ]
}
