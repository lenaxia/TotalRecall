//! a9-fix A9F-1..A9F-3 (blind audit #9 `my_asks` S001-S003, DEV): an ask whose follow-through is shown by a later item that no
//! earlier rule reads. Pure rules over the words of the ask and of the candidate; [`crate::evidence`] finds the candidates and
//! applies them when the view is built; nothing here changes a stored row.
//!
//! - A9F-1 [`arrival_ask`]: a sub-ask that only serves an appointment (`let me know when you are here`, `ping me when you come
//!   down`, `text me on arrival`) is settled once the appointment of its conversation is stored done or its day is past.
//! - A9F-2 [`informs_time`] / [`states_time`]: the reader's promise to tell the counterpart WHEN (`will let you know when I'll be
//!   by`, `I'll tell you what time works`) is kept by the reader's later message in the same conversation that names a time or a day
//!   (`Can you be in the office by 3:15?`, `I meant 1:30.`).
//! - A9F-3 [`delivery`] / [`title_kinds`]: the reader's promise to send or get a document of a kind (`have the doc to you`, `send you
//!   the budget deck`) is kept by a later mail or message of the reader to that person whose title (or first line) carries a
//!   document of the same kind ([`DocKind`]), with the promise's own qualifier words when it has any.
//!
//! Every rule is a grammatical or layout cue; none names a word, person or document of a data set.

use std::collections::BTreeSet;

use crate::py::{Rx, chars};

/// The text of the first match of `rx` in `text`.
fn first_match(rx: &Rx, text: &str) -> Option<String> {
    let t = chars(text);
    let m = rx.get().search(&t)?;
    Some(t[m.start()..m.end()].iter().collect())
}

/// The text of a named group of the first match.
fn first_group(rx: &Rx, text: &str, name: &str) -> Option<String> {
    let t = chars(text);
    let m = rx.get().search(&t)?;
    rx.get().named(&t, &m, name)
}

/// The texts of every match.
fn all_matches(rx: &Rx, text: &str) -> Vec<String> {
    let t = chars(text);
    rx.get()
        .find_all(&t)
        .into_iter()
        .map(|m| t[m.start()..m.end()].iter().collect())
        .collect()
}

/// A9F-1: a request to be told of an arrival, or a promise to tell of one: an informing verb, then `when / once / as soon as`
/// and an arrival (`you are here`, `you get in`, `you come down`, `I'm downstairs`), or `on / upon arrival`.
static ARRIVAL: Rx = Rx::new(
    r"\b(?:let\s+(?:me|us|you|him|her|them)\s+know|ping|text|message|msg|call|buzz|tell|dm|slack|page|holler\s+at)\s+(?:me|us|you|him|her|them)?\s*(?:know\s+)?(?:when|once|as\s+soon\s+as|the\s+moment)\s+(?:you|u|i|we|he|she|they)(?:[’']re|[’']m|\s+are|\s+am|\s+is|\s+get|\s+arrive|\s+come|\s+reach|\s+land|\s+pull|\s+walk|\s+make\s+it|\s+show\s+up|\s+got|\s+have\s+arrived|[’']ve\s+arrived)\b(?:\s+(?:here|there|downstairs|upstairs|in|down|up|over|by|around|outside|nearby|close|at|to|on\s+site|onsite|in\s+the\s+(?:office|lobby|building)))?|\b(?:on|upon)\s+(?:your|my|his|her|their)?\s*arrival\b",
    true,
);
/// A9F-1: the arrival named after `when you ...` must be a place or a coming (not `when you are done`, `when you get a chance`).
static ARRIVAL_PLACE: Rx = Rx::new(
    r"\b(?:arrive[sd]?|arriving|arrival|here|there|downstairs|upstairs|outside|nearby|on\s*site|in\s+the\s+(?:office|lobby|building)|get\s+(?:in|here|there|to\s+the)|come\s+(?:down|up|over|by|around)|reach(?:ed)?\s+the|land(?:ed)?|pull\s+up|walk\s+in|make\s+it\s+(?:in|here|there)|show\s+up|(?:i|you|we|he|she|they)[’']?(?:re|m|\s+are|\s+am|\s+is)\s+(?:in|by|close|around)\b)",
    true,
);
/// A9F-1: the arrival is no physical coming (`when you are back from leave`, `when you're done`, `get a chance`, `free`).
static NOT_ARRIVAL: Rx = Rx::new(
    r"\b(?:done|finished|ready|free|available|back\s+(?:from|online)|a\s+chance|time|around\s+to|to\s+it|on\s+(?:the\s+)?(?:call|line|vpn))\b",
    true,
);

/// A9F-2: a promise to tell the counterpart a time: an informing verb, then `what time / which day / what day`, or `when` with a
/// future or a modal in its clause (`when I'll be by`, `when I can come`, `when we should meet`). `let you know when it's merged`
/// promises the news of an event, not a time, and is not one.
static INFORM_TIME: Rx = Rx::new(
    r"\b(?:let\s+(?:you|u|him|her|them|y[’']?all)\s+know|tell\s+(?:you|him|her|them)|update\s+(?:you|him|her|them)|ping\s+(?:you|him|her|them)|text\s+(?:you|him|her|them)|confirm)\s+(?:on\s+|about\s+)?(?:(?:what|which)\s+(?:time|day|date|slot)|when\s+(?:i|we|you|he|she|they)(?:[’']ll|[’']d|\s+(?:will|would|can|could|should|might|may|am\s+going\s+to|are\s+going\s+to|plan\s+to)))\b",
    true,
);
/// A9F-2: a clock time or a time from now (`1:30`, `3pm`, `10 a.m.`, `noon`, `in 30 minutes`, `in an hour`).
static CLOCK: Rx = Rx::new(
    r"\b\d{1,2}:\d{2}\b|\b\d{1,2}\s*(?:am|pm|a\.m\.|p\.m\.)(?![a-z])|\b(?:noon|midday|midnight)\b|\bin\s+(?:\d+|a|an|half\s+an|a\s+few|a\s+couple(?:\s+of)?)\s*(?:min(?:ute)?s?|hours?|hrs?)\b",
    true,
);
/// A9F-2: a sentence that only promises again or defers (`will know more tomorrow`, `I'll update you later`, `not sure yet`): it
/// tells no time.
static RE_PROMISE: Rx = Rx::new(
    r"\b(?:let\s+(?:you|u|him|her|them)\s+know|know\s+more|update\s+(?:you|him|her|them)|get\s+back\s+to|not\s+sure|no\s+idea|tbd|don[’']?t\s+know|let\s+me\s+(?:check|see|look|confirm))\b",
    true,
);

/// A9F-3: a promise to send, give or get a document to someone: the act, then (after at most 4 words) an optional determiner,
/// up to 3 qualifier words and a document noun ([`DOC_NOUN`]).
static DELIVER: Rx = Rx::new(
    r"\b(?:send|sending|sent|get|getting|have|give|giving|share|sharing|forward|forwarding|email|emailing|mail|deliver|delivering|hand|pass|drop|circulate|circulating|bring|post|attach|upload|shoot)\b(?:\s+(?:you|u|him|her|them|it|over|along|back|out|across|the|a|an|my|our|this|that|your|final|updated|revised|signed|completed|filled))*\s+(?P<np>(?:[\w-]+\s+){0,3}?(?:docs?|documents?|write-?ups?|memos?|one-?pagers?|narratives?|pdfs?|decks?|slides?|slide\s+deck|presentations?|spreadsheets?|sheets?|workbooks?|reports?|forms?|letters?|contracts?|agreements?|proposals?|files?|attachments?))\b",
    true,
);
/// A9F-3: the document nouns a title or a first line is read for.
static DOC_NOUN: Rx = Rx::new(
    r"\b(?:docs?|documents?|write-?ups?|memos?|one-?pagers?|narratives?|pdfs?|decks?|slides?|presentations?|spreadsheets?|sheets?|workbooks?|reports?|forms?|letters?|contracts?|agreements?|proposals?|files?|attachments?)\b",
    true,
);
/// A9F-3: a title that asks for something or chases it (`Need the deck`, `Reminder: ...`, `Request for the budget doc`, a
/// question): no delivery.
static TITLE_ASKS: Rx = Rx::new(
    r"\?|\b(?:need(?:ed|s)?|request(?:ed|ing|s)?|reminder|remind|chas(?:e|ing)|follow(?:ing)?[\s-]?up|waiting|pending|missing|please|pls|action\s+(?:needed|required)|asking|where\s+is|any\s+update|draft\s+review\s+request)\b",
    true,
);
/// A9F-3: a first line that hands a document over (`here's the doc`, `attached the deck`, `sharing the report`, a link).
static HANDS_OVER: Rx = Rx::new(
    r"https?://|\b(?:here[’']?s|here\s+is|here\s+are|attached|attaching|sharing|shared|sent|sending|uploaded|posted|linked)\b",
    true,
);
/// Words a qualifier never is (determiners, pronouns, the act's own words).
const NOT_QUALIFIER: &str = "on of for to with about from in by and or some any all more the a an my our this that your his her their its you u him them it over along back out across final updated revised signed completed filled new latest current";

/// A9F-3: the kinds of document a promise or a title can name; a title keeps a promise only with a noun of the same kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum DocKind {
    /// a written document: doc, document, write-up, memo, one-pager, narrative, PDF
    Doc,
    /// slides: deck, slides, presentation
    Deck,
    /// a table: spreadsheet, sheet, workbook
    Sheet,
    /// a report
    Report,
    /// a form
    Form,
    /// a letter
    Letter,
    /// a contract or agreement
    Contract,
    /// a proposal
    Proposal,
    /// a file or an attachment of no named kind
    File,
}

/// The kind of a document noun, `None` for any other word.
#[must_use]
pub fn kind_of(noun: &str) -> Option<DocKind> {
    let w = noun.to_lowercase();
    let w = w.trim_end_matches('s');
    Some(match w {
        "doc" | "document" | "write-up" | "writeup" | "memo" | "one-pager" | "onepager" | "narrative"
        | "pdf" => DocKind::Doc,
        "deck" | "slide" | "presentation" => DocKind::Deck,
        "spreadsheet" | "sheet" | "workbook" => DocKind::Sheet,
        "report" => DocKind::Report,
        "form" => DocKind::Form,
        "letter" => DocKind::Letter,
        "contract" | "agreement" => DocKind::Contract,
        "proposal" => DocKind::Proposal,
        "file" | "attachment" => DocKind::File,
        _ => return None,
    })
}

/// A9F-1: the quote asks to be told of an arrival (or promises to tell of one): a sub-ask that only serves an appointment.
#[must_use]
pub fn arrival_ask(quote: &str) -> bool {
    crate::chat::sentences(quote)
        .iter()
        .any(|s| first_match(&ARRIVAL, s).is_some_and(|m| ARRIVAL_PLACE.found(&m) && !NOT_ARRIVAL.found(&m)))
}

/// A9F-2: the quote promises to tell the counterpart a time (see [`INFORM_TIME`]).
#[must_use]
pub fn informs_time(quote: &str) -> bool {
    INFORM_TIME.found(quote)
}

/// A9F-2: the sentence tells a time or a day (a clock time, a time from now, or a written date or day:
/// [`crate::closure::names_time`]), and neither promises again, defers, reports a wait nor reports something finished.
#[must_use]
pub fn states_time(sentence: &str) -> bool {
    let s = sentence.trim();
    (CLOCK.found(s) || crate::closure::names_time(s))
        && !RE_PROMISE.found(s)
        && !crate::crossdoc::reports_progress(s)
        && !crate::crossdoc::completes(s)
}

/// A9F-3: the document a promise delivers: its kind and its qualifier words (`the budget deck` -> `Deck`, {`budget`}); `None`
/// when the quote names no delivery of a document.
#[must_use]
pub fn delivery(quote: &str) -> Option<(DocKind, BTreeSet<String>)> {
    let m = first_group(&DELIVER, quote, "np")?;
    let words: Vec<&str> = m.split_whitespace().collect();
    let (noun, quals) = words.split_last()?;
    let kind = kind_of(noun.trim_end_matches(|c: char| !c.is_alphanumeric()))
        .or_else(|| (words.len() >= 2 && noun.eq_ignore_ascii_case("deck")).then_some(DocKind::Deck))?;
    let quals = quals
        .iter()
        .map(|w| w.to_lowercase())
        .filter(|w| !NOT_QUALIFIER.split(' ').any(|n| n == w) && w.chars().any(char::is_alphabetic))
        .map(|w| tks_search::tokens::stem(&w))
        .collect();
    Some((kind, quals))
}

/// A9F-3: the document kinds a title names.
#[must_use]
pub fn title_kinds(title: &str) -> BTreeSet<DocKind> {
    all_matches(&DOC_NOUN, title)
        .into_iter()
        .filter_map(|w| kind_of(&w))
        .collect()
}

/// A9F-3: the title asks for or chases a document rather than delivering it.
#[must_use]
pub fn title_asks(title: &str) -> bool {
    TITLE_ASKS.found(title)
}

/// A9F-3: a message's first line hands a document over.
#[must_use]
pub fn hands_over(line: &str) -> bool {
    HANDS_OVER.found(line) && !crate::crossdoc::reports_progress(line)
}

/// A9F-3: does a title (or first line) carry the promised document? A noun of the same kind, at least one of the
/// promise's qualifier words when it has any, and no request.
#[must_use]
pub fn carries(title: &str, kind: DocKind, quals: &BTreeSet<String>) -> bool {
    if title_asks(title) || !title_kinds(title).contains(&kind) {
        return false;
    }
    if quals.is_empty() {
        return true;
    }
    let toks: BTreeSet<String> = tks_search::tokens::stems(title).into_iter().collect();
    !quals.is_disjoint(&toks)
}

/// XC-2 (asks-fix-a3): a promise to inform someone: `let X know (about|that) T`, `tell / update / inform / notify / ping / message /
/// email X (about|on|that) T`, `send (out) (a|an) email|note|message|update|mail to X (about T)`, `send X a note (about T)`. X is a
/// name of up to 3 capitalised words or a group (`everyone`, `everybody`, `all`, `the team`); T is the rest of the clause.
static INFORM: Rx = Rx::new(
    r"\b(?:let\s+(?P<x1>everyone|everybody|all|the\s+(?:team|group)|[A-Z][\w'’-]+(?:\s+[A-Z][\w'’-]+){0,2})\s+know|(?:tell|tells|telling|update|updates|updating|inform|informs|notify|notifies|ping|message|email|e-mail)\s+(?P<x2>everyone|everybody|all|the\s+(?:team|group)|[A-Z][\w'’-]+(?:\s+[A-Z][\w'’-]+){0,2})|send(?:s|ing)?\s+(?:out\s+)?(?:an?\s+)?(?:e-?mail|note|message|update|mail|msg)\s+(?:out\s+)?to\s+(?P<x3>everyone|everybody|all|the\s+(?:team|group)|[A-Z][\w'’-]+(?:\s+[A-Z][\w'’-]+){0,2})|send(?:s|ing)?\s+(?P<x4>[A-Z][\w'’-]+(?:\s+[A-Z][\w'’-]+){0,2})\s+(?:an?\s+)?(?:e-?mail|note|message|update|msg))(?P<t>.*)",
    false,
);
/// XC-2: the words that introduce T, and words of T that name the act or nothing.
const NOT_TOPIC: &str = "about on that regarding re of the a an is are was were be been will would to by for and or it this that these those them him her his their our we you they i me my email e-mail mail note message update know out send sent quick soon later today tomorrow asap everyone everybody all team group";

/// XC-2: who an informing promise names, as the rule reads it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Recipient {
    /// a person's name as written (`Sebastian Cruz`)
    Person(String),
    /// everyone, the team, all
    Group,
}

/// XC-2: an informing promise (`tell X about T`) in `text` (the record text names the person; the quote may only say `him`): its
/// recipient and its topic words (T's stems, without the act's words and the recipient's name). `None` when the text names no
/// informing act of a named person or a group.
#[must_use]
pub fn informing(text: &str) -> Option<(Recipient, BTreeSet<String>)> {
    let t = chars(text);
    let m = INFORM.get().search(&t)?;
    let x = ["x1", "x2", "x3", "x4"]
        .iter()
        .find_map(|n| INFORM.get().named(&t, &m, n))?;
    let topic = INFORM.get().named(&t, &m, "t").unwrap_or_default();
    let lx = x.to_lowercase();
    let rec = if matches!(
        lx.as_str(),
        "everyone" | "everybody" | "all" | "the team" | "the group"
    ) {
        Recipient::Group
    } else {
        Recipient::Person(x.clone())
    };
    let name: BTreeSet<String> = lx.split_whitespace().map(str::to_string).collect();
    Some((rec, topic_words(&topic, &name)))
}

/// XC-2: the content words of a topic (stems), without the informing words, the recipient's name words and words under 3 letters.
/// debt7-fix TOPIC-1: KEPT apart from [`crate::closure::item_words`] (AC-1, AC-8, XC-3, SID-2): XC-2's topics are short (a three-letter
/// acronym, a three-letter noun) and `item_words` drops words under 4 letters; with it, 3 right informed items of every DEV copy and live went back to
/// open (measured).
#[must_use]
pub fn topic_words(text: &str, skip: &BTreeSet<String>) -> BTreeSet<String> {
    text.split(|c: char| !c.is_alphanumeric())
        .map(str::to_lowercase)
        .filter(|w| w.chars().count() >= 3 && !skip.contains(w) && !NOT_TOPIC.split(' ').any(|n| n == w))
        .map(|w| tks_search::tokens::stem(&w))
        .collect()
}

/// Every regex of this module, for the compile test.
#[cfg(test)]
pub(crate) fn ft_constants() -> Vec<&'static Rx> {
    vec![
        &ARRIVAL,
        &ARRIVAL_PLACE,
        &NOT_ARRIVAL,
        &INFORM_TIME,
        &CLOCK,
        &RE_PROMISE,
        &DELIVER,
        &DOC_NOUN,
        &TITLE_ASKS,
        &HANDS_OVER,
        &INFORM,
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ft_constants_compile() {
        for rx in ft_constants() {
            rx.check().unwrap();
        }
    }
}
