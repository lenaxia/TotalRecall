//! A message spoken to the reader in a chat (decisions OA-1, OA-4): the pure rules.
//!
//! In a chat, `you` is whoever the message is spoken to. A message is spoken to the reader when it is the author's own short
//! message (not a paste, not a quoted region) and either nobody but the reader and the author speaks in the conversation (a direct
//! message, a two-person channel) or the message answers a message of the reader. [`direct_to_reader`] tests that;
//! [`request_to_you`] and [`consent_question`] read the request in the source's words.

use tks_chunker::correspondence::Block;

use crate::addressee::{CONDITIONAL, OTHER_AT as AT_OTHER, Owner, replying_to};
use crate::locate::{Form, NEEDLE_CHARS, Policy, locate, needle};
use crate::py::{Rx, chars, strip};

/// A message longer than this (non-empty lines the author wrote) is a paste or a report, not a request spoken to someone.
pub const MAX_LINES: usize = 6;

/// OA-1: a request to the person spoken to, in the source's words: `can | could | would | will you <verb>`, `please <verb>`, `you need
/// to | have to | should | must`, or a request for access to something the person shared (`need access`, `can't open it`).
static REQUEST: Rx = Rx::new(
    r"\b(?:can|could|would|will)\s+you\s+(?:please\s+|pls\s+|kindly\s+)?(?!be\b|imagine\b|believe\b)[a-z]{2,}|\b(?:please|pls|kindly)\s+(?!find\b|note\b|see\b|ignore\b|disregard\b)[a-z]{2,}|\byou\s+(?:need|have)\s+to\b|\byou\s+(?:should|must)\b|\b(?:need|needs|requesting|request|want)\s+(?:the\s+|an?\s+)?(?:access|permissions?)\b|\b(?:can'?t|cannot|unable\s+to)\s+(?:open|access|view)\b|\bdon'?t\s+have\s+(?:access|permissions?)\s+to\s+(?:the|this|your|that|it)\b",
    true,
);
/// A request worded for a group (`can you all`, `please encourage your teams`, `Team, please ...`, `someone`): not one person's to do.
static GROUP: Rx = Rx::new(
    r"\b(?:everyone|everybody|folks|guys|y'?all|anyone|anybody|someone|somebody)\b|\b(?:you|your|we|us)\s+(?:all|both|guys|folks)\b|\byour\s+teams\b|\ball\s+of\s+you\b|^\W*(?:(?:hi|hey|hello)\s+)?(?:team|all|folks)\b",
    true,
);
/// OA-4: a question that asks the person spoken to for consent to something the author would do with them (`Can I set up some time
/// with you next week?`, `Could we meet on Friday to go over it?`, `Shall I send you the draft?`): the reader's part is to answer it.
static CONSENT: Rx = Rx::new(
    r"\b(?:can|could|may|shall)\s+(?:I|we)\s+(?:please\s+)?(?!not\b)[a-z]{2,}\b[^?.!]{0,80}\?",
    true,
);
/// The consent question involves the person spoken to: `you` / `your`, or a meeting verb (`meet`, `sync`, `chat`, `set up time`).
static WITH_YOU: Rx = Rx::new(
    r"\b(?:you|your)\b|\b(?:meet|sync|chat|talk|catch\s+up|set\s+up\s+(?:some\s+)?time|grab\s+(?:some\s+)?time|walk\s+(?:you\s+)?through)\b",
    true,
);

/// A6-9: in a direct message every question is put to the one person it is sent to (`Which days are usually less meeting heavy?`), and
/// a link sent `for a first review` / `for your feedback` asks them to review it. Only in a one-to-one conversation ([`one_to_one`]):
/// in a group or a channel a question may be put to anyone.
static DM_QUESTION: Rx = Rx::new(r"[a-z0-9)\]'\x22]\s*\?(?:\s|$)", true);
static FOR_REVIEW: Rx = Rx::new(
    r"\bfor\s+(?:a\s+|your\s+|the\s+)?(?:first\s+|quick\s+|final\s+|second\s+|initial\s+)?(?:review|look|feedback|approval|sign[- ]?off|comments?|input|thoughts)\b",
    true,
);
/// A6-9: a question that only asks how the person is or greets them (`how are you?`, `how was your weekend?`): no request.
static SMALL_TALK: Rx = Rx::new(
    r"\bhow\s+(?:are|r)\s+(?:you|u)\b|\bhow\s+was\s+(?:your|the)\s+(?:weekend|trip|vacation|holiday|day|break)\b|\bhow(?:'s|\s+is)\s+it\s+going\b|\bwhat'?s\s+up\b",
    true,
);

/// A6-9: the quote asks the one person a direct message is sent to: a question, or a link sent for their review (see [`DM_QUESTION`]),
/// not small talk, not a group, nobody else @-mentioned.
#[must_use]
pub fn dm_request(quote: &str) -> bool {
    (DM_QUESTION.found(quote) || FOR_REVIEW.found(quote))
        && !SMALL_TALK.found(quote)
        && !GROUP.found(quote)
        && !AT_OTHER.found(quote)
}

/// A6-9: the words send something for the person's review (`for a first review`, `for your feedback`).
#[must_use]
pub fn for_review(text: &str) -> bool {
    FOR_REVIEW.found(text)
}

/// The `Source:` type a document's head writes (`slack`, `email`, ...).
#[must_use]
pub fn source_type(text: &str) -> Option<String> {
    let head: String = text.chars().take(4096).collect();
    tks_search::doccat::head_of(&head).1
}

/// A direct message between two people: the conversation header the chat source writes (`Channel: DM with <Name>`; a group
/// conversation is `Group DM with <A>, <B>`, a channel `#name`).
static ONE_TO_ONE: Rx = Rx::new(r"^Channel:[ \t]*DM with [^,\n]+$", false);

/// debt8-fix RX3-AC8: a group direct message (`Channel: Group DM with <A>, <B>`, or a bare `Group DM`).
static GROUP_DM: Rx = Rx::new(r"^Channel:[ \t]*Group DM\b", false);

/// debt8-fix RX3-AC8: is the document a group direct message (its `Channel:` header)?
#[must_use]
pub fn group_dm(body: &str) -> bool {
    head(body).any(|l| GROUP_DM.found(l))
}

/// The head lines of a document (before its first message).
fn head(body: &str) -> impl Iterator<Item = &str> {
    body.lines().take(12).take_while(|l| !l.starts_with("--- "))
}

/// The chat conversation a document belongs to: the channel id of its source key (`Id: sl-<channel>-<day or thread ts>`,
/// `tks_pull::chatkey::parse_key`), else `None`. The `Channel:` header is no id: it names a DM only as `DM` when the person's name is
/// unknown, so DMs with different people would share it.
#[must_use]
pub fn conversation_id(body: &str) -> Option<String> {
    head(body)
        .find_map(|l| l.strip_prefix("Id:"))
        .and_then(|k| tks_pull::chatkey::parse_key(k.trim()))
        .map(|u| u.channel().to_string())
}

/// Is the document a direct message between the reader and one other person: its source key names a direct-message channel (`D...`),
/// or its header says `Channel: DM with <Name>`?
#[must_use]
pub fn one_to_one(body: &str) -> bool {
    conversation_id(body).is_some_and(|c| c.starts_with('D'))
        || head(body).any(|l| ONE_TO_ONE.full(l.trim_end()))
}

/// D45: a group direct message whose header names one other person (`Channel: Group DM with <Name>`): the reader and that person
/// are the only people the conversation names.
static GROUP_DM_ONE: Rx = Rx::new(r"^Channel:[ \t]*Group DM with [^,\n]+$", false);

/// D45: is the document a conversation of the reader and one other named person: a direct message ([`one_to_one`]), or a group
/// direct message whose header names one other person?
#[must_use]
pub fn two_named(body: &str) -> bool {
    one_to_one(body) || head(body).any(|l| GROUP_DM_ONE.full(l.trim_end()))
}

/// D45: the people a group direct message's header names (`Channel: Group DM with <A>, <B>`), as written.
fn header_people(body: &str) -> Vec<String> {
    head(body)
        .find_map(|l| l.strip_prefix("Channel:"))
        .and_then(|h| h.trim().strip_prefix("Group DM with "))
        .map(|h| {
            h.split(',')
                .map(|x| strip(x).to_string())
                .filter(|x| !x.is_empty())
                .collect()
        })
        .unwrap_or_default()
}

/// D45: the name a message opens with, said to someone (`Caspian, could you ...`, `Hi Caspian Rook: ...`).
static OPENS_WITH_NAME: Rx = Rx::new(
    r"^\W*(?:(?:hi|hey|hello|thanks|thank\s+you|ok|okay)\s+)?(?P<who>[A-Z][\w'’-]+(?:\s+[A-Z][\w'’-]+)?)\s*[,:]",
    false,
);

/// D45: a participant's names: `Last, First <login@host>` and `First Last` both give `first last` and `first`.
fn forms_of(name: &str) -> Vec<String> {
    let bare = name.split('<').next().unwrap_or("").trim();
    let full = bare
        .split_once(',')
        .map_or_else(|| bare.to_string(), |(l, f)| format!("{} {}", f.trim(), l.trim()));
    let full = full.to_lowercase();
    let first = full.split_whitespace().next().unwrap_or("").to_string();
    [full, first].into_iter().filter(|x| !x.is_empty()).collect()
}

/// D45: does `quote` (written by `author`) open by naming a participant of the conversation other than the reader and the author (a
/// speaker of `blocks` or a person its header names)? Such a message is spoken to that person, whoever wrote before it.
#[must_use]
pub fn names_other_participant(
    body: &str,
    blocks: &[Block],
    quote: &str,
    author: &str,
    owner: &Owner,
) -> bool {
    let t = chars(quote);
    let re = OPENS_WITH_NAME.get();
    let Some(m) = re.match_start(&t) else {
        return false;
    };
    let Some(who) = re.named(&t, &m, "who") else {
        return false;
    };
    if owner.names(Some(&who)) || owner.names_in(&who) {
        return false;
    }
    let who = who.to_lowercase();
    if forms_of(author).contains(&who) {
        return false;
    }
    let mut people: Vec<String> = header_people(body);
    people.extend(
        blocks
            .iter()
            .filter(|b| !b.quoted && b.parent.is_none() && b.author_kind == "person")
            .filter_map(|b| b.author.clone()),
    );
    people
        .iter()
        .filter(|p| !owner.names(Some(strip(p))))
        .any(|p| forms_of(p).contains(&who))
}

/// OA-1: the quote asks the person spoken to to do something (and not a group, and nobody it @-mentions).
#[must_use]
pub fn request_to_you(quote: &str) -> bool {
    REQUEST.found(quote) && !GROUP.found(quote) && !AT_OTHER.found(quote)
}

/// OA-4: the quote asks the person spoken to for consent to something the author would do with or for them.
#[must_use]
pub fn consent_question(quote: &str) -> bool {
    CONSENT.found(quote) && WITH_YOU.found(quote) && !GROUP.found(quote) && !AT_OTHER.found(quote)
}

/// The author of the message holding `quote` when that message is spoken to the reader (see the module), else `None`. `text` is the
/// document's code points, `body` the same text, `blocks` its correspondence blocks.
#[must_use]
pub fn direct_to_reader(
    text: &[char],
    body: &str,
    blocks: &[Block],
    quote: &str,
    owner: &Owner,
) -> Option<String> {
    // the first place the quote sits inside a message (a chat document's `Subject:` repeats its first message)
    let place = locate(body, quote, Policy::InBlock(blocks))?;
    let (at, b) = (place.at(body), place.block?);
    let bi = blocks.iter().position(|x| std::ptr::eq(x, b))?;
    let author = b.author.as_deref().map(strip).filter(|a| !a.is_empty())?;
    if b.quoted || b.parent.is_some() || b.author_kind != "person" || owner.names(Some(author)) {
        return None;
    }
    let qlen = strip(quote).chars().count().min(NEEDLE_CHARS);
    if !b.own.iter().any(|(s, e)| *s <= at && at + qlen <= *e) {
        return None; // the quote is not in the author's own words (a quoted region)
    }
    let own_text: Vec<String> = b
        .own
        .iter()
        .map(|(s, e)| text[(*s).min(text.len())..(*e).min(text.len())].iter().collect())
        .collect();
    let own_lines: usize = own_text
        .iter()
        .map(|seg| seg.split('\n').filter(|l| !strip(l).is_empty()).count())
        .sum();
    if own_lines > MAX_LINES {
        return None;
    }
    if CONDITIONAL.found(quote) {
        return None; // `If you find ..., please let us know`: an offer to whoever it applies to
    }
    let speakers: Vec<&str> = blocks
        .iter()
        .filter(|x| !x.quoted && x.parent.is_none() && x.author_kind == "person")
        .filter_map(|x| x.author.as_deref().map(strip).filter(|a| !a.is_empty()))
        .collect();
    let reader_speaks = speakers.iter().any(|a| owner.names(Some(a)));
    let two_party = reader_speaks && speakers.iter().all(|a| *a == author || owner.names(Some(a)));
    let answers_reader = replying_to(blocks, bi).is_some_and(|p| owner.names(Some(&p)));
    if names_other_participant(body, blocks, quote, author, owner) {
        return None; // D45: `Caspian, could you ...` is spoken to Caspian, even after the reader's message
    }
    // D45: a group direct message whose header names one other person is a conversation of two, as a direct message is, unless
    // the message itself speaks to more people (`Hey team`, `cc @Name`: the header does not list every member)
    let two_named_here = one_to_one(body)
        || (two_named(body) && !own_text.iter().any(|t| GROUP.found(t) || AT_OTHER.found(t)));
    (two_named_here || two_party || answers_reader).then(|| author.to_string())
}

/// A6b-3: a promise of the speaker to have another person do something (`I will have Dana prioritize X`, `I'll get Ivo to look at
/// it`, `I'm going to ask Lee to`): the speaker's commitment, the person named does the work. `who` is the person (a capitalised
/// name, not `you`, `someone`, `them`).
static CAUSATIVE: Rx = Rx::new(
    r"\bI\s*(?:will|[’']ll|am\s+going\s+to|[’']m\s+going\s+to|shall)\s+(?:also\s+)?(?:have|get|ask)\s+@?(?P<who>[A-Z][\w'’-]+(?:\s+[A-Z][\w'’-]+)?)\s+(?:to\s+)?(?:also\s+)?[a-z]{2,}",
    false,
);

/// A6b-3: the person a speaker's causative promise names (see [`CAUSATIVE`]), when there is one.
#[must_use]
pub fn causative_doer(quote: &str) -> Option<String> {
    let t = chars(quote);
    let re = CAUSATIVE.get();
    let m = re.search(&t)?;
    let who = re.named(&t, &m, "who")?;
    let first = who.split_whitespace().next().unwrap_or("");
    (!matches!(
        first,
        "You" | "Someone" | "Somebody" | "Them" | "Him" | "Her" | "Everyone" | "The" | "This" | "That" | "It"
    ))
    .then_some(who)
}

/// A6b-3: is `quote` in the reader's own words (the author of the message that holds it, outside a quoted region)? The message is the
/// first correspondence BLOCK that holds the quote ([`crate::locate::Policy::InBlock`]). Not to be confused with
/// [`crate::view::Addressees::said_by_reader`], which places the quote after the header lines and reads the thread's messages
/// (AK-5), and tests the author with `Owner::in_recipients` too.
#[must_use]
pub fn said_by_reader_in_block(body: &str, blocks: &[Block], quote: &str, owner: &Owner) -> bool {
    let qlen = needle(quote, Form::Stripped).chars().count();
    locate(body, quote, Policy::InBlock(blocks))
        .and_then(|p| Some((p.at(body), p.block?)))
        .is_some_and(|(at, b)| {
            !b.quoted
                && b.author_kind == "person"
                && b.author.as_deref().is_some_and(|a| owner.names(Some(strip(a))))
                && b.own.iter().any(|(s, e)| *s <= at && at + qlen <= *e)
        })
}

/// Is `quote` (from a document with code points `text`) spoken to the reader? Convenience over [`direct_to_reader`].
#[must_use]
pub fn spoken_to_reader(body: &str, blocks: &[Block], quote: &str, owner: &Owner) -> bool {
    direct_to_reader(&chars(body), body, blocks, quote, owner).is_some()
}

/// LH-1: a `let's` proposal (`let's`, `lets`, `let us`, after it `just` / `quickly` / `simply` / `maybe` / `then` / `first`) and its
/// verb.
static LETS: Rx = Rx::new(
    r"\b(?:let[’']?s|let\s+us)\s+(?:(?:just|quickly|simply|maybe|probably|then|first|now)\s+)*(?P<verb>[a-z]{2,})\b",
    true,
);
/// LH-1: verbs of a course both take or a state kept (`let's meet`, `let's keep it`, `let's go with B`, `let's say`, `let's do 5pm`): a
/// decision, not an act handed to one person.
const JOINT: [&str; 52] = [
    "meet",
    "sync",
    "chat",
    "talk",
    "discuss",
    "catch",
    "connect",
    "hop",
    "jump",
    "reconvene",
    "regroup",
    "revisit",
    "wait",
    "hold",
    "keep",
    "leave",
    "stick",
    "avoid",
    "not",
    "go",
    "say",
    "call",
    "plan",
    "decide",
    "agree",
    "see",
    "think",
    "table",
    "punt",
    "defer",
    "align",
    "circle",
    "touch",
    "review",
    "do",
    "try",
    "use",
    "start",
    "continue",
    "stay",
    "consider",
    "take",
    "assume",
    "aim",
    "target",
    "focus",
    "pause",
    "skip",
    "drop",
    "reschedule",
    "push",
    "postpone",
];
/// LH-1: the proposal is conditioned on the person spoken to (`if you don't have access let's ...`, `since you can't edit it, let's
/// ...`): their state or ability, not their opinion (`if you agree, let's ...` is a decision put to them).
static YOU_COND: Rx = Rx::new(
    r"\b(?:if|since|as|because|when|once|unless)\s+(?:you|u)\s+(?:(?:still|really|already)\s+)?(?:don[’']?t|do\s+not|dont|can[’']?t|cannot|cant|can|could|have|haven[’']?t|havent|has|are|aren[’']?t|arent|r|lack|need|got|get|won[’']?t)\b[^.!?\n]{0,80}?\blet(?:[’']?s|\s+us)\b",
    true,
);
/// LH-1: the speaker takes a later step of their own (`... and I can go make the changes later`): the proposed act before it is the
/// other person's.
static SPEAKER_LATER: Rx = Rx::new(
    r"\b(?:and|then|after\s+that|afterwards)\s*,?\s*(?:then\s+)?I\s*(?:can|will|[’']ll|could|shall)\s+(?!not\b)[a-z]{2,}",
    true,
);
/// LH-1: the reader's answer takes the act on (`will do`, `ok I'll put it together`, `on it`, `doing it now`); not a promise to think
/// or to let them know.
static READER_TAKES: Rx = Rx::new(
    r"^\W*(?:(?:ok(?:ay)?|k|sure|sounds\s+good|yes|yep|yeah|cool|got\s+it|thanks|ty|np|no\s+problem)\W+)*(?:will\s+do|on\s+it|doing\s+(?:it|that|so)|working\s+on\s+it|i\s*(?:[’']ll|will|can)\s+(?!not\b|think\b|let\b|see\b|check\s+if\b|ask\b|try\s+to\s+see\b)[a-z]{2,})\b",
    true,
);

/// Why a `let's` proposal spoken to the reader is the reader's act ([`handoff_to_reader`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Handoff {
    /// the proposal is conditioned on the reader (`if you don't have access let's ...`)
    YouCondition,
    /// the speaker keeps a later step for themselves (`... and I can make the changes later`)
    SpeakerLater,
    /// the reader's next message takes it on (`will do`)
    ReaderTakes,
}

impl Handoff {
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::YouCondition => "the proposal is conditioned on the reader",
            Self::SpeakerLater => "the speaker keeps the later step for themselves",
            Self::ReaderTakes => "the reader's next message takes it on",
        }
    }
}

/// LH-1: the `let's` proposal of `quote` when it opens the quote (no sentence before it) and its verb is no joint or keeping verb
/// ([`JOINT`]): the code-point offset of `let's` in the quote and the verb.
#[must_use]
pub fn lets_proposal(quote: &str) -> Option<(usize, String)> {
    let t = chars(quote);
    let re = LETS.get();
    let m = re.search(&t)?;
    let verb = re.named(&t, &m, "verb")?.to_lowercase();
    let before: String = t[..m.start()].iter().collect();
    if before.contains('\n') || before.contains(". ") || before.contains("! ") || before.contains("? ") {
        return None;
    }
    (!JOINT.contains(&verb.as_str())).then_some((m.start(), verb))
}

/// LH-1: a `let's` proposal by another person, in a message spoken to the reader ([`direct_to_reader`], read from the proposal on:
/// its condition may open the quote), whose act falls to the reader: the proposal is conditioned on the reader's state or ability
/// ([`YOU_COND`]), the speaker keeps a later step for themselves in the same message ([`SPEAKER_LATER`]), or the reader's very next
/// message in the conversation takes it on ([`READER_TAKES`], a short message). The speaker and why, else `None`.
#[must_use]
pub fn handoff_to_reader(
    text: &[char],
    body: &str,
    blocks: &[Block],
    quote: &str,
    owner: &Owner,
) -> Option<(String, Handoff)> {
    let (at, _) = lets_proposal(quote)?;
    let qc = chars(quote);
    let from: String = qc[at..].iter().collect();
    let author = direct_to_reader(text, body, blocks, &from, owner)?;
    if GROUP.found(quote) || AT_OTHER.found(quote) {
        return None;
    }
    if YOU_COND.found(quote) {
        return Some((author, Handoff::YouCondition));
    }
    if SPEAKER_LATER.found(&from) {
        return Some((author, Handoff::SpeakerLater));
    }
    // the message that holds the proposal, then the next message of the conversation (a top-level message of a person)
    let b = locate(body, &from, Policy::InBlock(blocks))?.block?;
    let bi = blocks.iter().position(|x| std::ptr::eq(x, b))?;
    let next = blocks[bi + 1..]
        .iter()
        .find(|x| !x.quoted && x.parent.is_none() && x.author_kind == "person")?;
    if !next
        .author
        .as_deref()
        .is_some_and(|a| owner.names(Some(strip(a))))
    {
        return None;
    }
    let own: Vec<String> = next
        .own
        .iter()
        .map(|(s, e)| text[(*s).min(text.len())..(*e).min(text.len())].iter().collect())
        .collect();
    let lines: Vec<&str> = own
        .iter()
        .flat_map(|s| s.split('\n'))
        .filter(|l| !strip(l).is_empty())
        .collect();
    if lines.is_empty() || lines.len() > MAX_LINES {
        return None;
    }
    READER_TAKES
        .found(strip(lines[0]))
        .then_some((author, Handoff::ReaderTakes))
}

#[cfg(test)]
pub(crate) fn constants() -> Vec<&'static Rx> {
    vec![
        &REQUEST,
        &GROUP,
        &AT_OTHER,
        &CONSENT,
        &WITH_YOU,
        &ONE_TO_ONE,
        &GROUP_DM_ONE,
        &OPENS_WITH_NAME,
        &CONDITIONAL,
        &DM_QUESTION,
        &FOR_REVIEW,
        &SMALL_TALK,
        &CAUSATIVE,
        &LETS,
        &YOU_COND,
        &SPEAKER_LATER,
        &READER_TAKES,
    ]
}
