//! Pure rules of the `my_asks` precision pass (decisions AP-1..AP-4, blind audit #4 backlog items 2, 3 and 7): which listed rows are one
//! ask (the steps of one assignment, the branches of one either/or request, a meeting's narrative restating its own action list), which
//! rows are no ask (a contingency, a description of how someone works, an opinion, the reader's own question to someone else, an
//! acknowledgement whose object is only a pronoun, another person's report of what the reader will do), and which later words close
//! an ask (the asker withdraws it, the reader writes to the person they were to contact, the ticket says it is resolved, the reader
//! reports the counterpart's answer).
//!
//! Every rule is a layout (a numbered or bulleted list inside one message, an `Owner:` line, a meeting summary's action-item section,
//! a greeting line, a ticket's correspondence) or a grammatical cue (a modal with a condition, a possessive `approach is to`, `worth
//! <verb>ing`, reported speech, a withdrawal verb); none names a word, person, team or document of a data set.

use std::collections::BTreeSet;

use tks_textnorm::loose_key;

use crate::py::{Rx, chars};

#[cfg(test)]
pub(crate) fn constants() -> Vec<&'static Rx> {
    vec![
        &BRANCH,
        &LIST_MARK,
        &OWNER_LINE,
        &CONDITION_LEAD,
        &ACTION_HEAD,
        &CONTINGENT,
        &FIRM_ANY,
        &DESCRIPTION,
        &OPINION,
        &ASKED_OTHER,
        &ACK_ANAPHOR,
        &TEXT_ANAPHOR,
        &REPORT_FUTURE,
        &ADDRESSES_SOMEONE,
        &WITHDRAWS,
        &CONTACT,
        &GREETING,
        &REOPENED,
    ]
}

/// One list of a message: its items (the text after the marker), in order.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ListBlock {
    pub items: Vec<String>,
    /// the message holds exactly one `Owner:` line: the list is the steps of one assignment
    pub one_owner: bool,
}

impl ListBlock {
    /// Every item opens with a condition (`If ...`, `When ...`, `In case ...`): the branches of one either/or request.
    #[must_use]
    pub fn alternatives(&self) -> bool {
        self.items.len() >= 2
            && self
                .items
                .iter()
                .all(|i| CONDITION_LEAD.get().match_start(&chars(i)).is_some())
    }

    /// The list is one ask: the steps under one owner line, or the branches of one request.
    #[must_use]
    pub fn one_ask(&self) -> bool {
        self.items.len() >= 2 && (self.one_owner || self.alternatives())
    }

    /// The index of the item a record quotes (the quote with or without its list marker), if any.
    #[must_use]
    pub fn item_of(&self, quote: &str) -> Option<usize> {
        let q = loose_key(&strip_marker(quote), false);
        if q.chars().count() < 12 {
            return None;
        }
        self.items.iter().position(|i| {
            let k = loose_key(i, false);
            !k.is_empty()
                && (k == q || k.contains(q.as_str()) || (k.chars().count() >= 24 && q.contains(k.as_str())))
        })
    }
}

static BRANCH: Rx = Rx::new(r"^\W*(?:if|in\s+case|should|unless)\b", true);

/// A list item that branches on another step's outcome (`If it re-fails, ...`): moot once the step it depends on is done.
#[must_use]
pub fn is_branch(item: &str) -> bool {
    BRANCH.get().match_start(&chars(item)).is_some()
}

static LIST_MARK: Rx = Rx::new(r"^\s*(?:\d{1,2}[.)]|[-*\u2022])\s+(\S.*)$", false);
static OWNER_LINE: Rx = Rx::new(r"^\W*owners?\W*\s*:", true);
static CONDITION_LEAD: Rx = Rx::new(r"^\W*(?:if|when|in\s+case|should|unless)\b", true);

/// The quote without a leading list marker (`3. Check ...` -> `Check ...`).
#[must_use]
pub fn strip_marker(quote: &str) -> String {
    let t = chars(quote);
    LIST_MARK
        .get()
        .match_start(&t)
        .and_then(|m| m.text(&t, 1))
        .unwrap_or_else(|| quote.to_string())
}

/// The lists of one message's text: runs of consecutive marker lines (`1.`, `2)`, `-`, `*`, `•`).
#[must_use]
pub fn lists(message: &str) -> Vec<ListBlock> {
    let owners = message.lines().filter(|l| OWNER_LINE.found(l)).count();
    let mut out: Vec<ListBlock> = Vec::new();
    let mut cur: Vec<String> = Vec::new();
    for line in message.lines() {
        let t = chars(line);
        if let Some(item) = LIST_MARK.get().match_start(&t).and_then(|m| m.text(&t, 1)) {
            cur.push(item);
        } else if !cur.is_empty() {
            out.push(ListBlock {
                items: std::mem::take(&mut cur),
                one_owner: owners == 1,
            });
        }
    }
    if !cur.is_empty() {
        out.push(ListBlock {
            items: cur,
            one_owner: owners == 1,
        });
    }
    out
}

static ACTION_HEAD: Rx = Rx::new(
    r"^\W*(?:action\s+items?|next\s+steps|follow[- ]?ups?|to-?dos?|actions)\W*$",
    true,
);

/// A meeting summary's action-item section: the lines after an `Action items` / `Next steps` heading up to the first blank line that
/// follows them (`None` when the document has no such heading).
#[must_use]
pub fn action_section(body: &str) -> Option<Vec<String>> {
    let mut lines = body.lines().skip_while(|l| !ACTION_HEAD.found(l));
    lines.next()?;
    let out: Vec<String> = lines
        .skip_while(|l| l.trim().is_empty())
        .take_while(|l| !l.trim().is_empty())
        .map(|l| l.trim().to_string())
        .collect();
    (!out.is_empty()).then_some(out)
}

/// The stemmed verb an action line opens with (`Send the report` -> `send`; `Name: draft the plan` -> `draft`), if its first word is
/// a lower-case or capitalised word of letters.
#[must_use]
pub fn lead_verb(line: &str) -> Option<String> {
    let body = strip_marker(line);
    let body = match body.split_once(':') {
        Some((head, rest)) if head.split_whitespace().count() <= 3 => rest.to_string(),
        _ => body,
    };
    let w = body.split_whitespace().next()?;
    let w: String = w.chars().filter(|c| c.is_alphabetic()).collect();
    (w.chars().count() >= 3).then(|| tks_search::tokens::stem(&w.to_lowercase()))
}

/// Does a record quote a line of the action-item section?
#[must_use]
pub fn quotes_section(section: &[String], quote: &str) -> bool {
    let q = loose_key(&strip_marker(quote), false);
    if q.chars().count() < 12 {
        return false;
    }
    section.iter().any(|l| {
        let k = loose_key(&strip_marker(l), false);
        let (kn, qn) = (k.chars().count(), q.chars().count());
        // a quote that holds the whole line and little more (an extraction adds a due cell or the owner's name)
        kn >= 12 && (k == q || k.contains(q.as_str()) || (q.contains(k.as_str()) && 3 * qn <= 4 * kn))
    })
}

/// AP-2: a contingency: `may` / `might` with a condition and no firm future (`<Name> may represent the team if <Other> is not back`).
static CONTINGENT: Rx = Rx::new(
    r"\b(?:may|might)\s+(?!not\b|need\b|have\s+to\b|be\s+(?:asked|required|needed)\b)\w+[^.;?!]{0,160}?\b(?:if|unless|in\s+case)\b",
    true,
);
static FIRM_ANY: Rx = Rx::new(
    r"\b(?:will|shall|must)\b|[’']ll\b|\b(?:is|am|are)\s+going\s+to\b|\b(?:agreed|committed|promised|plans?)\s+to\b",
    true,
);
/// AP-2: a description of how someone works (`<Name>'s approach is to meet each person first`): a habit, no deliverable.
static DESCRIPTION: Rx = Rx::new(
    r"\b[\w.-]+(?:'s|’s)\s+(?:general\s+|usual\s+|overall\s+)?(?:approach|philosophy|style|practice|habit|preference|tendency|way\s+of\s+working)\s+(?:is|was|has\s+been)\s+to\b",
    true,
);
/// AP-2: an evaluation (`this is a topic worth discussing further`, `worth exploring`): an opinion, no action.
static OPINION: Rx = Rx::new(
    r"\bworth\s+(?:\w+ing)\b|\b(?:is|was|would\s+be)\s+(?:a\s+)?(?:good|nice|useful|interesting)\s+(?:topic|idea|thing)\s+to\s+(?:discuss|explore|consider|revisit)\b",
    true,
);
/// AP-2: the reader asked someone else (`<Reader> drafted X and asked <Other> to review it`): the action is the other person's.
static ASKED_OTHER: Rx = Rx::new(
    r"^\W*(?P<subj>(?:[A-Z][\w'.-]*\s+){0,2}[A-Z][\w'.-]*)\s+(?:[^.;]{0,120}?\band\s+)?(?:asked|asks|requested|requests|pinged|is\s+asking)\s+(?!me\b|us\b)(?P<obj>[A-Z][\w'.-]*(?:\s+[A-Z][\w'.-]*)?|the\s+team|the\s+group|everyone)\s+(?:to|for|whether|if)\b",
    false,
);
/// AP-2: an acknowledgement whose only object is a pronoun (`OK will look at it later`): no item anyone can act on.
static ACK_ANAPHOR: Rx = Rx::new(
    r"^\W*(?:(?:ok|okay|sure|yes|yep|yeah|k|kk|np|thanks|thank\s+you|sounds\s+good|got\s+it|cool)\W+)*(?:I\s*(?:will|[’']ll|can)\s+|will\s+|can\s+)?(?:take\s+a\s+)?(?:look|check|get\s+to|circle\s+back\s+to|follow\s+up\s+on|review|read)\s+(?:at\s+|into\s+|on\s+)?(?:it|that|this|them|those)\b\W*(?:(?:later|soon|tomorrow|today|tonight|in\s+a\s+bit|asap|when\s+I\s+can)\W*)?$",
    true,
);
static TEXT_ANAPHOR: Rx = Rx::new(
    r"\b(?:look|check|get\s+to|review|read|follow\s+up)\s+(?:at\s+|into\s+|on\s+)?(?:it|that|this|them|those)\b",
    true,
);

/// AP-2: the record's text says the reader asked another person (`<Reader> ... and asked <Other> to ...`).
fn reader_asked_other(text: &str, is_reader: &dyn Fn(&str) -> bool) -> bool {
    let t = chars(text);
    let re = ASKED_OTHER.get();
    let Some(m) = re.match_start(&t) else {
        return false;
    };
    let subj = re.named(&t, &m, "subj").unwrap_or_default();
    let obj = re.named(&t, &m, "obj").unwrap_or_default();
    is_reader(&subj) && !is_reader(&obj)
}

/// AP-2: a reader's own record that is no action item, on the source's words and the record's text: `contingent`, `description`,
/// `opinion`, `asked_other` or `anaphoric`; `None` when it is a commitment. `is_reader(surface)` names the reader.
#[must_use]
pub fn not_an_ask(text: &str, quote: &str, is_reader: &dyn Fn(&str) -> bool) -> Option<&'static str> {
    if (CONTINGENT.found(quote) && !FIRM_ANY.found(quote))
        || (CONTINGENT.found(text) && !FIRM_ANY.found(text) && !FIRM_ANY.found(quote))
    {
        return Some("contingent");
    }
    if DESCRIPTION.found(quote) || DESCRIPTION.found(text) {
        return Some("description");
    }
    if OPINION.found(quote) && !FIRM_ANY.found(quote) {
        return Some("opinion");
    }
    if reader_asked_other(text, is_reader) && !FIRM_ANY.found(text) {
        return Some("asked_other");
    }
    if ACK_ANAPHOR.found(quote) && TEXT_ANAPHOR.found(text) {
        return Some("anaphoric");
    }
    None
}

/// AP-2: another person's statement that the reader will do something, told to someone else (`@<Reader> is going to help with the
/// edits so it should be ready shortly`): a report, no ask of the reader. `subject(prefix)` says whether a prefix names the reader.
static REPORT_FUTURE: Rx = Rx::new(
    r"\b(?:is|are)\s+(?:going\s+to|gonna)\s+\w+|\bwill\s+(?!you\b)\w+|[’']ll\s+\w+",
    true,
);
static ADDRESSES_SOMEONE: Rx = Rx::new(
    r"\?|\b(?:you|your|please|pls|kindly|can\s+you|could\s+you)\b",
    true,
);

#[must_use]
pub fn reports_reader(quote: &str, names_reader: &dyn Fn(&str) -> bool) -> bool {
    if ADDRESSES_SOMEONE.found(quote) {
        return false;
    }
    let t = chars(quote);
    let Some(m) = REPORT_FUTURE.get().search(&t) else {
        return false;
    };
    let before: String = t[..m.start()].iter().collect();
    // the subject: the words right before the future, inside the same clause
    let clause = before
        .rsplit(['.', ';', '!', '\n', '-', '\u{2014}'])
        .next()
        .unwrap_or("");
    let words: Vec<&str> = clause.split_whitespace().collect();
    let subj = words[words.len().saturating_sub(4)..].join(" ");
    !subj.is_empty() && names_reader(&subj)
}

/// AP-3: the asker takes the ask back (`withdrawing my earlier ask`, `please disregard`, `no action needed`, `X is not a problem`).
static WITHDRAWS: Rx = Rx::new(
    r"\b(?:withdraw(?:s|ing|n)?|retract(?:s|ing|ed)?|rescind(?:s|ing|ed)?)\b|\b(?:please\s+)?disregard\b|\bnever\s*mind\b|\bno\s+(?:longer\s+)?(?:action\s+(?:is\s+)?)?(?:needed|necessary|required)\b|(?<!\bthat\s)(?<!\bwhich\s)(?<!\bones\s)\b(?:is|are)\s+not\s+(?:a\s+problem|an\s+issue|needed|necessary|required)\b|\bdropping\s+(?:it|this|that|them)\s+as\s+an?\s+(?:issue|ask)\b|\bcan\s+(?:be\s+)?ignored?\b|\bignore\s+(?:my|the|that|this)\s+(?:earlier|previous|last)\b|\bscratch\s+that\b|\bcancel(?:l?ing|l?ed)?\s+(?:my|the|this|that)\s+(?:ask|request)\b",
    true,
);

#[must_use]
pub fn withdraws(paragraph: &str) -> bool {
    WITHDRAWS.found(paragraph)
}

/// The paragraphs of a message (blank-line separated; a long paragraph is also split at its line breaks after 600 characters).
#[must_use]
pub fn paragraphs(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    for p in text.split("\n\n") {
        let p = p.trim();
        if p.is_empty() {
            continue;
        }
        if p.chars().count() > 600 {
            out.extend(
                p.lines()
                    .map(str::trim)
                    .filter(|l| !l.is_empty())
                    .map(str::to_string),
            );
        } else {
            out.push(p.to_string());
        }
    }
    out
}

/// AP-3: a person the ask is to contact (`reach out to <Name>`, `email <Name>`, `follow up with <Name>`): their first name, as written.
static CONTACT: Rx = Rx::new(
    r"\b(?:(?i:reach(?:es|ing)?\s+out\s+to|contact(?:s|ing)?|e-?mail(?:s|ing)?|ping(?:s|ing)?|messag(?:e|es|ing)|write\s+to|get(?:s|ting)?\s+in\s+touch\s+with|follow(?:s|ing)?\s+up\s+with))\s+@?(?P<who>[A-Z][\w'-]+)",
    false,
);

#[must_use]
pub fn contact_targets(text: &str) -> BTreeSet<String> {
    let t = chars(text);
    CONTACT
        .get()
        .find_all(&t)
        .iter()
        .filter_map(|m| CONTACT.get().named(&t, m, "who"))
        .map(|w| w.to_lowercase())
        .filter(|w| {
            !matches!(
                w.as_str(),
                "the" | "a" | "an" | "him" | "her" | "them" | "team" | "everyone" | "all"
            )
        })
        .collect()
}

static GREETING: Rx = Rx::new(
    r"^\W*(?:hi|hello|hey|dear|good\s+(?:morning|afternoon|evening))\b[\s,]+@?(?P<who>[A-Z][\w'-]+)",
    true,
);

/// AP-3: the first name a message greets in its first line (`Hi Dana,` -> `dana`).
#[must_use]
pub fn greets(message: &str) -> Option<String> {
    let first = message.lines().find(|l| !l.trim().is_empty())?;
    let t = chars(first);
    GREETING
        .get()
        .match_start(&t)
        .and_then(|m| GREETING.get().named(&t, &m, "who"))
        .map(|w| w.to_lowercase())
}

/// AP-3: the reader reports what the counterpart answered (`<Name> said no`, `<Name> agreed`, `<Name> doesn't plan to`).
#[must_use]
pub fn reports_answer(sentence: &str, first_name: &str) -> bool {
    if first_name.chars().count() < 2 {
        return false;
    }
    let pat = format!(
        r"(?<![\w]){}(?![\w])\s+(?:said|says|told\s+me|replied|answered|agreed|declined|confirmed|decided|is\s+(?:not\s+)?(?:going|planning)\s+to|(?:does\s*n[o']?t|doesnt|won[’']?t|will\s+not)\s+(?:plan|want|need)\b)",
        crate::py::re_escape(first_name)
    );
    crate::py::rx(&pat, true).search(&chars(sentence)).is_some()
}

/// AP-3: a ticket message about the ticket's own state: `Some(true)` resolved or closed, `Some(false)` reopened, `None` neither.
static REOPENED: Rx = Rx::new(r"\bre-?open(?:ed|ing|s)?\b(?![^.\n]{0,40}\buntil\b)", true);

#[must_use]
pub fn ticket_state(message: &str) -> Option<bool> {
    let closed = message
        .split(['.', '\n'])
        .any(|s| crate::closure::says_ticket_closed(s) && !s.to_lowercase().contains(" will "));
    if closed {
        return Some(true);
    }
    REOPENED.found(message).then_some(false)
}
