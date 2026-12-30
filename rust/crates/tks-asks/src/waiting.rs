//! The asks the reader is waiting on (decision AW-1, band `waiting`): open actions of another person that the reader requested, pure
//! rules over the record's text and quote. [`crate::my_asks`] lists them only when the caller asks (`include_waiting`); nothing here
//! changes a stored row.
//!
//! A record is a request of the reader to its owner when the reader stated it (`stated_by`) and
//! - its text reports the asking: a passive (`<Owner> is asked to`, `... are asked whether`) or the reader as the subject of an asking
//!   verb (`<Reader> asked <Owner> to`, `<Reader> requests approval`), see [`text_asks`], or
//! - its quote, the reader's own words, puts a request to the person spoken to (`can you`, `please`, `are you able to`, `let me know`,
//!   `have you had a chance`), see [`QUOTE_ASKS`];
//!
//! and it is no offer or standing instruction (`please coordinate with us if you need support`, `if you do not see it, let me know`), no
//! advice (`I encourage you to`, `<Owner> is advised to`) and no report of the owner's own plan relayed by the reader (`Dana is
//! looking at this with me`, `the platform team will rename it`, `Dana followed up with Lee and will report back`: AR-1,
//! [`relays_own_plan`]): [`is_request`]. Every rule is a grammatical form; none names a word, person or
//! document of a data set.

use crate::py::Rx;

/// The record's text reports an asking in the passive (`<Owner> is asked to`, `are asked whether`, `was requested to`).
static PASSIVE_ASK: Rx = Rx::new(
    r"\b(?:is|are|was|were|has\s+been|have\s+been)\s+(?:being\s+)?(?:asked|requested|reminded|pinged|nudged)\s+(?:to|whether|if|for|about|by)\b",
    true,
);
/// The record's text reports an asking by a named subject (`<Subject> asked <Owner> to`, `<Subject> requests approval of`,
/// `<Subject> followed up asking <Owner> whether`); the subject is the words before the verb.
static ACTIVE_ASK: Rx = Rx::new(
    r"\b(?:asks|asked|requests|requested|reminds|reminded|pinged|nudged|followed\s+up\s+(?:asking|with)|checked\s+(?:back\s+)?in\s+with)\b",
    true,
);
/// A request to the person spoken to, in the speaker's own words.
static QUOTE_ASKS: Rx = Rx::new(
    r"\b(?:can|could|would|will)\s+(?:you|u)\b|\b(?:please|pls|plz|kindly)\b|\bare\s+you\s+able\s+to\b|\b(?:can|could|may)\s+I\s+(?:get|have)\b|\blet\s+me\s+know\b|\bmake\s+sure\b|\bhave\s+you\s+(?:had\s+a\s+chance|been\s+able|tried|looked)\b|\bany\s+(?:interest|concerns?|update|updates|progress|news)\b|\b(?:just\s+)?(?:checking|following)\s+(?:back\s+)?(?:in|up)\b|\bwhen\s+you\s+get\s+a\s+chance\b",
    true,
);
/// An offer or a standing instruction: the act is owed only if a condition holds (`if you need support`, `if there are any`, `in
/// case you`, `should you`), so nothing is awaited.
static CONDITION: Rx = Rx::new(
    r"\b(?:if|in\s+case|whenever)\s+(?:you|u|there\s+(?:is|are|'s)|anything|any|anyone)\b|^\W*should\s+you\b",
    true,
);
/// An embedded question (`to see if you were able to`, `check if it works`): no condition.
static EMBEDDED_IF: Rx = Rx::new(
    r"\b(?:see|check|know|wondering|wonder|curious|ask(?:ing)?)\s+if\b",
    true,
);
/// A standing instruction (`make sure you account for ...`, `please ensure that ... are not past their deadline`): how to work, no one
/// act to wait for. A question that asks for one act (`can you make sure you've clicked the link?`) is a request.
static STANDING: Rx = Rx::new(
    r"\b(?:make\s+sure|ensure|be\s+sure|remember\s+to|don[’']?t\s+forget)\b",
    true,
);
static ASK_QUESTION: Rx = Rx::new(r"\b(?:can|could|would|will)\s+(?:you|u)\b", true);
/// Advice or encouragement, not a request (`I encourage you to`, `<Owner> is advised to`, `<Reader> suggests`).
static ADVICE: Rx = Rx::new(
    r"\b(?:encourag(?:e|es|ed|ing)|advis(?:e|es|ed|ing)|suggest(?:s|ed|ing)?|recommend(?:s|ed|ing)?)\b|\bI['’]?d\s+(?!like\b|love\b|appreciate\b)[a-z]",
    true,
);

/// AR-1: a future or a commitment of the record's subject (`Dana will report back`, `Lee'll fix it`, `Dana is going to`, `Lee
/// agreed to`, `Dana offered to`).
static OWN_FUTURE: Rx = Rx::new(
    r"\b(?:will|shall|is\s+going\s+to|are\s+going\s+to|is\s+gonna|plans?\s+to|is\s+planning\s+to|intends?\s+to|has\s+agreed\s+to|agreed\s+to|offered\s+to|committed\s+to|promised\s+to|volunteered\s+to)\b|\w[’']ll\b",
    true,
);

/// AR-1: does the record's text report the owner's own plan or commitment, relayed by the reader, rather than the reader's asking: its
/// main clause is a future or a commitment ([`OWN_FUTURE`]) of a subject that is not the reader (`Dana will address the build`,
/// `Dana followed up with Lee and will report back to <Reader>`), and nothing before it reports an asking by the reader or a passive
/// one ([`text_asks`]: `<Reader> asked Dana whether she will`, `Dana is asked to ... and will`). The record is the owner's promise; the
/// reader's words in the quote (`can you also address it?`, `let me know what he says`) put no separate request on it.
#[must_use]
pub fn relays_own_plan(text: &str, is_me: &dyn Fn(&str) -> bool) -> bool {
    let t = crate::py::chars(text);
    let Some(m) = OWN_FUTURE.get().search(&t) else {
        return false;
    };
    let before: String = t[..m.start()].iter().collect();
    if before.trim().is_empty() || text_asks(&before, is_me) {
        return false;
    }
    // the subject: the leading name words (`Dana Ivo`, `Lee`); a subject that is the reader is the reader's own plan
    let lead: Vec<&str> = before
        .split_whitespace()
        .take_while(|w| w.chars().next().is_some_and(char::is_uppercase))
        .collect();
    let lead = lead.join(" ");
    let lead = lead.trim_end_matches(|c: char| !c.is_alphanumeric());
    lead.is_empty() || !(is_me(lead) || lead.split_whitespace().any(is_me))
}

/// Does the record's text report an asking whose asker is the reader (a passive, or `is_me` names the subject of the asking verb)?
#[must_use]
pub fn text_asks(text: &str, is_me: &dyn Fn(&str) -> bool) -> bool {
    if PASSIVE_ASK.found(text) {
        return true;
    }
    let t = crate::py::chars(text);
    let re = ACTIVE_ASK.get();
    let Some(m) = re.search(&t) else {
        return false;
    };
    let before: String = t[..m.start()].iter().collect();
    // the subject: the words right before the verb (`On 2030-12-01 Dana Ivo followed up ...`: the last clause before it)
    let subject = before
        .rsplit([',', ';', ':', '.'])
        .next()
        .unwrap_or("")
        .trim()
        .trim_start_matches(|c: char| !c.is_alphanumeric())
        .to_string();
    let words: Vec<&str> = subject.split_whitespace().collect();
    // a date or an adverb before the subject (`On 2026-12-01`, `Today`): the subject is its last one or two words
    let tail2 = words[words.len().saturating_sub(2)..].join(" ");
    let tail1 = words.last().copied().unwrap_or("");
    !subject.is_empty() && (is_me(&subject) || is_me(&tail2) || is_me(tail1))
}

/// AW-1: is the record (stated by the reader) a request of the reader to its owner (see the module)?
#[must_use]
pub fn is_request(text: &str, quote: &str, is_me: &dyn Fn(&str) -> bool) -> bool {
    let unembedded = EMBEDDED_IF.sub(" ", quote);
    if CONDITION.found(&unembedded)
        || ADVICE.found(quote)
        || (ADVICE.found(text) && !PASSIVE_ASK.found(text))
        || (STANDING.found(quote) && !ASK_QUESTION.found(quote))
        || relays_own_plan(text, is_me)
    {
        return false;
    }
    text_asks(text, is_me) || QUOTE_ASKS.found(quote)
}

/// A request for an answer rather than an act: to confirm, to tell, to explain, to say whether (`can you confirm X`, `<Owner> is asked
/// whether`, `asks <Owner> to explain why`).
static ANSWER_ASK: Rx = Rx::new(
    r"\b(?:confirm|explain|tell\s+me|let\s+me\s+know|clarify|whether|any\s+concerns?|any\s+interest|have\s+you\s+(?:had\s+a\s+chance|tried|been\s+able)|(?:give|send|share|paste|forward)\s+me)\b",
    true,
);

/// The record's text reports a question put to its owner (`<Owner> is asked whether`, `asked <Owner> what`).
static ASKED_WHETHER: Rx = Rx::new(
    r"\b(?:asked|asks|asking)\s+(?:[\w.'-]+\s+){0,3}?(?:whether|if|what|why|how|which|when|where)\b",
    true,
);
/// A question about the owner's progress (`have you had a chance to`, `were you able to`, `any update`): any reply of the owner answers
/// it, `not yet` included.
static STATUS_QUESTION: Rx = Rx::new(
    r"\bhave\s+you\s+(?:had\s+a\s+chance|been\s+able|tried|looked)\b|\bwere\s+you\s+able\s+to\b|\bany\s+(?:update|updates|progress|news)\b|\bhad\s+a\s+chance\b",
    true,
);
/// A reply that only acknowledges, defers or reports the work underway (`Yes, taking a look now`, `I can make the changes later`, `I
/// haven't looked yet, I would think ...`): it answers nothing.
static DEFER_REPLY: Rx = Rx::new(
    r"\b(?:taking\s+a\s+look|take\s+a\s+look|looking|will|later|haven[’']?t\s+(?:looked|checked)|I\s+(?:would\s+)?think|I\s+can|I[’']ll|sure|ok(?:ay)?|thanks?|thank\s+you|gimme|give\s+me\s+a|one\s+(?:sec|second|moment|min|minute)|in\s+a\s+(?:bit|sec|second|moment|min|minute))\b",
    true,
);

/// AW-1: the request asks for an answer (see [`ANSWER_ASK`]: in the reader's words, or a reported question); an answer from its owner
/// settles it.
#[must_use]
pub fn asks_answer(text: &str, quote: &str) -> bool {
    ANSWER_ASK.found(quote) || ASKED_WHETHER.found(text)
}

/// A request to act put as a question (`Are you able to add me as an owner?`, `Can you ...?`): no information is asked.
static ACT_QUESTION: Rx = Rx::new(
    r"\b(?:are|r)\s+(?:you|u)\s+able\s+to\b|\b(?:can|could|would|will)\s+(?:you|u)\b",
    true,
);

/// AW-1: is the request an information question (an answer settles it): a question that asks for information
/// ([`crate::settle::info_question`]) and is no request to act put as one ([`ACT_QUESTION`]), or a request for an answer
/// ([`asks_answer`])?
#[must_use]
pub fn wants_answer(text: &str, quote: &str) -> bool {
    (crate::settle::info_question(text, quote) && !ACT_QUESTION.found(quote)) || asks_answer(text, quote)
}

/// AW-1: the request asks about the owner's progress (see [`STATUS_QUESTION`]).
#[must_use]
pub fn status_question(text: &str, quote: &str) -> bool {
    STATUS_QUESTION.found(quote) || STATUS_QUESTION.found(text)
}

/// AW-1: does the owner's reply answer a request for an answer: something that is no deferral and no acknowledgement (see
/// [`DEFER_REPLY`], [`crate::closure::gives_answer`])?
#[must_use]
pub fn answers(reply: &str) -> bool {
    // the reply's first sentence says whether it answers (`yeah, gimme a minute` defers; a long answer may say `will` later on)
    let first = reply
        .trim()
        .split_inclusive(['.', '!', '?', '\n'])
        .next()
        .unwrap_or("");
    crate::closure::gives_answer(reply) && !DEFER_REPLY.found(first) && !crate::chase::chases(reply)
}

/// AR-2: a bare yes of the owner (`Yes`, `yep!`, `will do`, `on it`, `sure thing`): the whole reply agrees to the request.
static AGREE: Rx = Rx::new(
    r"^\W*(?:yes|yep|yup|yeah|yea|ya|sure(?:\s+thing)?|will\s+do|on\s+it|absolutely|of\s+course|definitely|no\s+problem|np)(?:\s*(?:[,!.]+|:[\w+-]+:))*\s*$",
    true,
);

/// AR-2: is the owner's reply a bare yes to a request to act (see [`AGREE`]; a question back, `yes?`, is none)?
#[must_use]
pub fn agrees(reply: &str) -> bool {
    AGREE.found(crate::py::strip(reply))
}

/// AR-2: the owner cannot act: no access or permission (`dont have access`, `I'm not able to see it`, `no permissions on that
/// account`, `access denied`, `blocked on <X>`). Not a question back (`do you have access?`) and not an inability to understand (`can't
/// see why it failed`).
static BLOCKED_REPLY: Rx = Rx::new(
    r"\b(?:don[’']?t|do\s+not|doesn[’']?t|does\s+not|dont|doesnt)\s+have\s+(?:the\s+)?(?:access|permissions?|perms|rights)\b|\b(?:no|without)\s+(?:access|permissions?|perms)\b|\b(?:can[’']?t|cannot|cant|unable\s+to|not\s+able\s+to)\s+(?:see|access|open|view|get\s+(?:to|into))\b(?!\s+(?:why|how|what|where|which|the\s+point)\b)|\baccess\s+denied\b|\bblocked\s+(?:on|by)\b",
    true,
);

/// AR-2: a subject before the blocked words that is not the speaker (`if you dont have access`, `they can't see it`).
static OTHER_SUBJECT: Rx = Rx::new(r"\b(?:you|u|if|they|he|she|we)\b", true);

/// AR-2: does the owner's reply say they cannot act (see [`BLOCKED_REPLY`]), the speaker being the one blocked (not `if you dont have
/// access`, not a question back)? The request now waits on whoever must unblock it.
#[must_use]
pub fn blocked_reply(reply: &str) -> bool {
    let r = crate::py::strip(reply);
    if r.trim_end().ends_with('?') {
        return false;
    }
    let t = crate::py::chars(r);
    let Some(m) = BLOCKED_REPLY.get().search(&t) else {
        return false;
    };
    let before: String = t[..m.start()].iter().collect();
    let words: Vec<&str> = before.split_whitespace().collect();
    !OTHER_SUBJECT.found(&words[words.len().saturating_sub(3)..].join(" "))
}

/// AR-2: a request whose act is put off to a later moment (`when you get into the office`, `tomorrow`, `next week`, `by Friday`,
/// `once the build is green`): a yes accepts it and the act is still owed.
static DEFERRED_ACT: Rx = Rx::new(
    r"\b(?:when|once|after|before|until)\s+(?:you|u|the|it|we|this|that)\b|\b(?:tomorrow|tmrw|tonight|later|next\s+(?:week|month|sprint|time)|this\s+(?:week|afternoon|evening)|eod|eow|monday|tuesday|wednesday|thursday|friday|saturday|sunday)\b|\bby\s+(?:the\s+)?(?:end|next|\d)",
    true,
);

/// AR-2: is the request's act one to do now (no [`DEFERRED_ACT`] in the reader's words), so that a bare yes reports it taken care of?
#[must_use]
pub fn immediate_act(quote: &str) -> bool {
    !DEFERRED_ACT.found(quote)
}

/// AW-1: how many days after a request its owner's reply is looked for in the later documents of its conversation.
/// (D3F-4: named `ANSWER_DAYS` before, like `crossdoc::XD_ANSWER_DAYS`, which is 1.)
pub const WAIT_ANSWER_DAYS: i64 = 2;

/// AW-1: how many days past its due day a request is still awaited (a deliverable a few days late is still owed); after that it is
/// moot or settled outside the store (`lapsed`, basis `waiting_past`).
pub const WAIT_GRACE_DAYS: i64 = 14;

/// AW-1: does a message author (`Park, Lee <lpark@example.com>`) name the person a record's owner surface names (`Lee`, `Lee Park`,
/// `Park, Lee`)? Every name word of the surface (two letters or more) is a name word of the author.
#[must_use]
pub fn same_person(surface: &str, author: &str) -> bool {
    let words = |s: &str| -> Vec<String> {
        s.split(|c: char| !c.is_alphanumeric() && c != '\'' && c != '-')
            .filter(|w| w.chars().count() >= 2)
            .map(str::to_lowercase)
            .collect()
    };
    let name = author.split('<').next().unwrap_or(author);
    let (sw, aw) = (words(surface), words(name));
    !sw.is_empty() && sw.iter().all(|w| aw.contains(w))
}

/// AW-1: is the message author one of the people the request @-mentions (`@Dana Ivo is it blocked on @Lee Park?`): a reply of
/// theirs is a reply to the request.
#[must_use]
pub fn mentioned_in(quote: &str, author: &str) -> bool {
    quote.split('@').skip(1).any(|m| {
        let words: Vec<&str> = m
            .split(|c: char| !c.is_alphanumeric() && c != '\'' && c != '-')
            .filter(|w| !w.is_empty())
            .take(2)
            .collect();
        !words.is_empty() && same_person(&words.join(" "), author)
    })
}

/// AW-2: the speaker asks the person spoken to to act, also as an obstacle they can remove (`you might have to give permissions`, `you
/// will need to approve it`, `you'd have to add me`): a modal of need on `you`, or a request ([`crate::direct::request_to_you`]).
static YOU_NEED: Rx = Rx::new(
    r"\byou\s*(?:might|may|will|would|[’']ll|[’']d|probably|prob|still|also)?\s*(?:might\s+)?(?:need|have|got)\s+to\s+(?!be\b)[a-z]{2,}",
    true,
);

/// AW-2: does the quote ask the person it is spoken to to act (see [`YOU_NEED`])?
#[must_use]
pub fn asks_reader(quote: &str) -> bool {
    YOU_NEED.found(quote) || crate::direct::request_to_you(quote)
}

#[cfg(test)]
pub(crate) fn constants() -> Vec<&'static Rx> {
    vec![
        &PASSIVE_ASK,
        &ACTIVE_ASK,
        &QUOTE_ASKS,
        &CONDITION,
        &EMBEDDED_IF,
        &STANDING,
        &ASK_QUESTION,
        &ADVICE,
        &ANSWER_ASK,
        &ASKED_WHETHER,
        &STATUS_QUESTION,
        &DEFER_REPLY,
        &ACT_QUESTION,
        &YOU_NEED,
        &OWN_FUTURE,
        &AGREE,
        &BLOCKED_REPLY,
        &OTHER_SUBJECT,
        &DEFERRED_ACT,
    ]
}
