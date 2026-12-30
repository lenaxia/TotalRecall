//! CH-1 (swap24): a message that only chases the other person (`just checking back in to see if the draft moved`,
//! `any update on this?`, `following up here`, `bumping this`) asks for news; it answers nothing and finishes nothing. Pure rules over
//! the words of one message. [`crate::view`] (RAS-1, the reader's reply in the ask's thread), [`crate::chat`] (AC-8, the reader's
//! later sentence) and [`crate::waiting`] (AW-1, the owner's reply) read them; nothing here changes a stored row.
//!
//! The rule is general: it reads the message, whoever wrote it. Every form is grammatical; none names a word, person or document of a
//! data set.

use crate::py::Rx;

/// CH-1: the forms that chase: a check-in, a follow-up, a request for news or progress, a bump or reminder.
static CHASE: Rx = Rx::new(
    r"\b(?:check(?:ing|ed)?\s+(?:back\s+)?in\b|check(?:ing)?\s+back\b|follow(?:ing)?[\s-]+up\s+(?:on\s+(?:this|that|it|here|the)|here|again|about\s+(?:this|that|it))\b|^\W*(?:just\s+)?following[\s-]+up\b|circl(?:e|ing)\s+back\b|touch(?:ing)?\s+base\b|any\s+(?:update|updates|progress|news|luck|movement)\b|(?:have|had|did)\s+(?:you\s+)?(?:had|get|got|have)\s+(?:a\s+)?(?:chance|time)\s+to\b|had\s+a\s+chance\s+to\b|were\s+you\s+able\s+to\b|wanted\s+to\s+(?:check|see|follow|ping|circle|nudge)\b|where\s+(?:are|r)\s+(?:we|things|you)\s+(?:on|with|at)\b|how\s+(?:is|are|['’]s)\s+(?:\w+\s+){0,3}(?:going|coming\s+along)\b|^\W*(?:just\s+)?(?:a\s+)?(?:friendly\s+|quick\s+|gentle\s+)?reminder\b|\bjust\s+reminding\b|bump(?:ing)?\s+(?:this|that|it|here|again)\b|^\W*bump\W*$|re-?ping(?:ing)?\b|(?:friendly|quick|gentle|just\s+a)\s+(?:ping|nudge)\b|(?:just\s+)?(?:pinging|nudging)\s+(?:on\s+|about\s+)?(?:this|here|again|you)\b)",
    true,
);

/// CH-1: a pleasantry or a sign-off that says nothing of the item (`thanks!`, `no rush`, `lmk`, `appreciate it`, an emoji).
static PLEASANTRY: Rx = Rx::new(
    r"^\W*(?:(?:thanks?|thank\s+you|thx|ty|cheers|appreciate\s+it|no\s+rush|no\s+worries|no\s+pressure|lmk|let\s+me\s+know|please\s+let\s+me\s+know|hope\s+you(?:[’']re|\s+are)\s+well|hope\s+all\s+is\s+well|have\s+a\s+(?:good|great|nice)\s+\w+)\b[\w\s,!.]*|:[\w+-]+:\s*)?\W*$",
    true,
);

/// CH-1: a greeting at the start of a sentence (`Hey Nick,`, `Hi @Lee Park -`, `hello all!`), with up to three name words.
static GREETING: Rx = Rx::new(
    r"^\W*(?:hi|hey|hello|yo|morning|good\s+(?:morning|afternoon|evening))\b(?:\s+@?[\w'.-]+){0,3}?\s*[,!:.\-–—]+\s*",
    true,
);

/// CH-1: an answer or a report put in the same sentence (`checking back in: yes, go ahead`, `following up, I merged it`): the
/// sentence holds more than the chase.
static ANSWER_IN: Rx = Rx::new(
    r"[:;](?![\w+-]+:)\s*\S|^\W*(?:yes|yeah|yep|yup|no|nope|sure|ok|okay|absolutely|definitely)\b|\b(?:go\s+ahead|sounds\s+good|approved|lgtm|let[’']?s\s+do|i\s+(?:want|prefer|think|agree|decided|merged|sent|filed|fixed|did)|we\s+(?:want|decided|merged|sent|filed|fixed|did))\b",
    true,
);

/// CH-1: does the message only chase (see [`CHASE`]): every sentence, its greeting removed, is a chase with nothing else in it, or a
/// pleasantry, and at least one sentence chases?
#[must_use]
pub fn chases(message: &str) -> bool {
    let mut chased = false;
    for s in crate::chat::sentences(message) {
        let t = crate::py::chars(&s);
        let rest: String = GREETING
            .get()
            .match_start(&t)
            .map_or_else(|| s.clone(), |m| t[m.end()..].iter().collect());
        let rest = rest.trim();
        if rest.is_empty() || PLEASANTRY.found(rest) {
            continue;
        }
        if CHASE.found(rest) && !ANSWER_IN.found(rest) {
            chased = true;
            continue;
        }
        return false;
    }
    chased
}

#[cfg(test)]
pub(crate) fn constants() -> Vec<&'static Rx> {
    vec![
        &CHASE,
        &PLEASANTRY,
        &GREETING,
        &ANSWER_IN,
        &ANSWER_FORM,
        &AGREE,
        &DEFER,
        &WEAK_FORM,
        &STRONG_FORM,
        &AWAY,
    ]
}

/// ax2 RAS-2: an explicit answer form at the start of a reply (`yes`, `no`, `sure`, `not yet`, `I think ...`, `I can't`, `it's ...`,
/// `will do`, `done`), after an optional greeting or @-mention. RAS-1 takes such a reply as the answer only when it is the next message
/// after the ask; a reply further on must share an item word with the ask ([`crate::view`]).
static ANSWER_FORM: Rx = Rx::new(
    r"^\W*(?:(?:so|well|ah|oh|hmm+|um+|and|but|honestly|actually|ok|okay|hi|hey|hello)\W+)*(?:yes|yeah|yea|yep|yup|ya|yah|no|nope|nah|sure|correct|right|exactly|absolutely|definitely|indeed|of\s+course|not\s+yet|agreed|ok|okay|kk|will\s+do|done|sounds\s+good|that\s+works|works\s+for\s+me|i\s+(?:think|believe|guess|don[’']?t\s+think)|probably|maybe|perhaps|likely|unfortunately|i\s+(?:can|can[’']?t|cannot|will|won[’']?t|did|didn[’']?t|have|haven[’']?t|am)|i[’']?(?:ll|ve|m)|we\s+(?:can|will|are|did|have)|we[’'](?:ll|re|ve)|(?:still\s+)?(?:checking|looking\s+into\s+it)|let\s+me\s+check|on\s+it|(?:he|she|they|it|that)\s+(?:is|isn[’']?t|are|aren[’']?t|was|will|can)|(?:he|she|it|that)[’']s)\b",
    true,
);

/// debt8-fix ANS-FORM: the weak answer forms of [`ANSWER_FORM`]: a first-person opening (`I'm`, `I have`, `we're`, `I can`), a
/// pronoun's (`it's`, `that is`) and `ok` / `sure` / `no`. They open an answer, and as often an away or wait message (`I'm out today`,
/// `ok one sec`), so they count only in the first sentence and only when the sentence is not away or waiting ([`AWAY`]).
static WEAK_FORM: Rx = Rx::new(
    r"^\W*(?:(?:so|well|ah|oh|hmm+|um+|and|but|honestly|actually|hi|hey|hello)\W+)*(?:no|nope|nah|sure|ok|okay|kk|i\s+(?:can|can[’']?t|cannot|will|won[’']?t|did|didn[’']?t|have|haven[’']?t|am)|i[’']?(?:ll|ve|m)|we\s+(?:can|will|are|did|have)|we[’'](?:ll|re|ve)|(?:he|she|they|it|that)\s+(?:is|isn[’']?t|are|aren[’']?t|was|will|can)|(?:he|she|it|that)[’']s)\b",
    true,
);

/// debt8-fix ANS-FORM: an away or wait message (`out today`, `OOO`, `in a call`, `one sec`, `brb`, `back Monday`, `on PTO`): the
/// counterpart of CH-1's chase forms ([`CHASE`]), a reply that defers itself.
static AWAY: Rx = Rx::new(
    r"\b(?:out\s+(?:of\s+(?:the\s+)?office\s*)?(?:today|tomorrow|this\s+(?:week|afternoon|morning)|until|till|til|on\s+\w+day|sick)|ooo|afk|brb|in\s+a\s+(?:call|meeting|mtg)|(?:one|1|a)\s+(?:sec|second|min|minute)|on\s+(?:pto|vacation|leave|holiday)|back\s+(?:on\s+)?(?:monday|tuesday|wednesday|thursday|friday|tomorrow|next\s+week|in\s+(?:a|an|\d+)\s+\w+)|day\s+off)\b",
    true,
);

/// ax2 RAS-2: does the reply give an explicit answer form ([`ANSWER_FORM`]) at the start of one of its first two sentences, or of a
/// clause after a colon, semicolon or dash in them (`Checking back in: yes, go ahead`)? A greeting and a leading @-mention are removed.
/// debt8-fix ANS-FORM: a weak form ([`WEAK_FORM`]) counts only in the first sentence, and not when that sentence is away or waiting
/// ([`AWAY`]): `I'm out today, back Monday` and `ok one sec, in a call` answer nothing.
#[must_use]
pub fn answer_form(reply: &str) -> bool {
    crate::chat::sentences(reply)
        .into_iter()
        .filter(|s| !s.trim().is_empty())
        .take(2)
        .enumerate()
        .any(|(k, sent)| {
            sent.split([':', ';', '—', '–']).any(|piece| {
                let t = crate::py::chars(piece);
                let rest: String = GREETING
                    .get()
                    .match_start(&t)
                    .map_or_else(|| piece.to_string(), |m| t[m.end()..].iter().collect());
                let rest = rest.trim_start();
                let rest = rest
                    .strip_prefix('@')
                    .map_or(rest, |r| r.split_once(char::is_whitespace).map_or("", |(_, b)| b));
                ANSWER_FORM.found(rest)
                    && (!WEAK_FORM.found(rest) || STRONG_FORM.found(rest) || (k == 0 && !AWAY.found(&sent)))
            })
        })
}

/// ax3 RAS-7: an agreement that says only that the ask is taken (`sure`, `ok`, `will do`, `sounds good`, `got it`, `noted`, `np`).
static AGREE: Rx = Rx::new(
    r"^\W*(?:(?:hi|hey|hello|thanks|thank\s+you|thx|ty)(?:\s+@?[\w'.-]+){0,2}?\s*[,!:.\-–—]+\s*|(?:hi|hey|hello)\b\W*)?(?:(?:sure(?:\s+thing)?|ok|okay|kk|k|yes|yeah|yea|yep|yup|ya|will\s+do|sounds\s+good|got\s+it|noted|ack|np|no\s+problem|of\s+course|absolutely|definitely|for\s+sure|can\s+do|on\s+it|thanks?|thank\s+you|thx|ty)\b\W*)+$",
    true,
);

/// ax3 RAS-7: a sentence that only puts the ask off: a promise to look, check, get back or take care of it, with an optional agreement
/// or a clause of the writer's availability before it and a time after it (`I will look at it today`, `let me check and get back to
/// you`, `will take a look after lunch`, `looking into it`, `I'll be back in the office tomorrow and will take care of it`).
static DEFER: Rx = Rx::new(
    r"^\W*(?:(?:hi|hey|hello|thanks|thank\s+you|thx|ty)(?:\s+@?[\w'.-]+){0,2}?\s*[,!:.\-–—]+\s*|(?:hi|hey|hello)\b\W*)?(?:(?:sure|ok|okay|kk|yes|yeah|yep|yup|will\s+do|sounds\s+good|got\s+it|noted|np|thanks?|thank\s+you|thx|ty)\b\W*)*(?:(?:i|we)\s*(?:will\s+be|['’]ll\s+be|am|are|['’]m|['’]re)\s+(?:back|out|off|in|online|around|free)\b(?:\s+[\w'’-]+){0,5}?\s*,?\s*(?:and|so|then)\s+)?(?:(?:i|we)\s*(?:will|['’]ll|can|shall|am\s+going\s+to|are\s+going\s+to|(?:am|are|'m|['’]re)?\s*gonna)\s+|ill\s+|will\s+|let\s+me\s+|gonna\s+|(?:i|we)\s*(?:am|are|['’]m|['’]re)\s+|still\s+)?(?:(?:take|taking)\s+care\s+of|handle|tackle|sort\s+out|work\s+on|get\s+to|follow\s+up\s+on|(?:take|taking|have|having)\s+a\s+(?:quick\s+|closer\s+)?look|look(?:ing)?(?:\s+(?:at|into|over))?|check(?:ing)?(?:\s+(?:on|in\s+on|into|out))?|review(?:ing)?|get(?:ting)?\s+back(?:\s+to\s+(?:you|u))?|get\s+to|circle\s+back|follow\s+up|dig(?:ging)?\s+in(?:to)?|see\s+what\s+i\s+can\s+do|think\s+about|on\s+it)\b(?:\s+(?:it|this|that|them|these|those|the\s+\w+|your\s+\w+))?(?:\s+(?:and|then)\s+(?:get\s+back(?:\s+to\s+(?:you|u))?|let\s+(?:you|u)\s+know|report\s+back|circle\s+back))?(?:\s*,?\s*(?:today|tonight|tomorrow|later|soon|shortly|asap|now|first\s+thing(?:\s+tomorrow)?|this\s+(?:morning|afternoon|evening|week)|next\s+week|on\s+\w+day|(?:in|within)\s+(?:a\s+(?:bit|few|sec|second|min|minute|moment)|(?:a\s+)?(?:few|couple(?:\s+of)?|\d+)\s+(?:secs?|mins?|minutes|hours?|hrs?))|(?:after|once|when)\s+[\w’'-]+(?:\s+[\w’'-]+){0,5}|asap|in\s+the\s+(?:morning|afternoon|evening)))*\W*$",
    true,
);

/// ax3 RAS-7: does the reply only agree to the ask or put it off ([`AGREE`], [`DEFER`]): every sentence, its greeting and a leading
/// @-mention removed, is a deferral, a pleasantry, or (when `agreement` holds: the ask is a request, whose answer is doing it) an
/// agreement, and one sentence is a deferral or that agreement? RAS-1 then takes the reply as no answer: agreeing to do a request or
/// promising to look keeps it open (the pass-2 prompt's own rule for a direct ask). The counterpart of [`chases`].
#[must_use]
pub fn only_defers(reply: &str, agreement: bool) -> bool {
    let mut put_off = false;
    for s in crate::chat::sentences(reply) {
        let t = crate::py::chars(&s);
        let rest: String = GREETING
            .get()
            .match_start(&t)
            .map_or_else(|| s.clone(), |m| t[m.end()..].iter().collect());
        let rest = rest.trim_start();
        let rest = rest
            .strip_prefix('@')
            .map_or(rest, |r| r.split_once(char::is_whitespace).map_or("", |(_, b)| b))
            .trim();
        if rest.is_empty() {
            continue;
        }
        if DEFER.full(rest) || (agreement && AGREE.full(rest)) {
            put_off = true;
            continue;
        }
        if PLEASANTRY.found(rest) {
            continue;
        }
        return false;
    }
    put_off
}

/// debt8-fix ANS-FORM: an answer form that is not weak ([`WEAK_FORM`]): `yes`, `not yet`, `I think`, `done`, ... after the same
/// optional openings (`ok yes` is strong).
static STRONG_FORM: Rx = Rx::new(
    r"^\W*(?:(?:so|well|ah|oh|hmm+|um+|and|but|honestly|actually|ok|okay|hi|hey|hello)\W+)*(?:yes|yeah|yea|yep|yup|ya|yah|correct|right|exactly|absolutely|definitely|indeed|of\s+course|not\s+yet|agreed|will\s+do|done|sounds\s+good|that\s+works|works\s+for\s+me|i\s+(?:think|believe|guess|don[’']?t\s+think)|probably|maybe|perhaps|likely|unfortunately|(?:still\s+)?(?:checking|looking\s+into\s+it)|let\s+me\s+check|on\s+it)\b",
    true,
);

/// RX-4: a reaction that says nothing (`Lol`, `haha`, `hehe`, an emoji code or a message of no letters or digits).
static REACTION: Rx = Rx::new(
    r"^\W*(?:(?:lol|lmao|lmfao|rofl|ha(?:ha)+h?|hah|he(?:he)+|heh|xd)\b\W*|:[\w+-]+:\W*)*$",
    true,
);

/// RX-4: is the message only a reaction ([`REACTION`])? RAS-1 takes the reader's reply as the answer; a reaction answers nothing.
#[must_use]
pub fn reaction_only(message: &str) -> bool {
    REACTION.full(message.trim())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chase_forms() {
        for s in [
            "Hey Ysolde, just checking back in to see if the draft moved this week.",
            "Any update on the Pennant rollout?",
            "Hi @Caspian Rook - following up here. Thanks!",
            "Bumping this :pray:",
            "Circling back on the Saltreed doc, no rush.",
            "Were you able to look at the Quillon numbers?",
            "Just wanted to check where we are with the Kestrel review. Let me know!",
            "How is the Ferro migration going?",
        ] {
            assert!(chases(s), "{s}");
        }
        for s in [
            "Checking back in: yes, go ahead and publish the CRs.",
            "Yes, this is a direction we want. Use phase 2.",
            "Following up: I merged the Quillon fix this morning.",
            "Thanks! Let's do it, publish them.",
            "the invite for Thursday is gone from the calendar",
            "Hey Ysolde, I reviewed the Saltreed doc and left comments.",
            "Thanks!",
            "Sure, its not the most complex review, but it is a good reminder for folks on the importance of load testing",
            "Sure, can you remind me which Ferro dashboard?",
            "I'll ping Caspian once the Quillon CR is merged.",
            "Following the Kestrel runbook, the failover took 4 minutes.",
            "",
        ] {
            assert!(!chases(s), "{s}");
        }
    }

    #[test]
    fn constants_compile() {
        for rx in constants() {
            let _ = rx.found("x");
        }
    }
}
