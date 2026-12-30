//! The derived state of an ask (decisions AC-1..AC-4), pure rules over stored records: what later record shows it was done (AC-1), whose
//! ask it is (AC-2: the reader's own, or one that only involves them), and which later record moved its due date (AC-3). Nothing here
//! changes a stored row; [`crate::evidence`] reads the store and [`crate::my_asks`] applies the answers when the view is built, so a
//! wrong link is undone by changing a rule, never by repairing data.
//!
//! Every rule is a layout or a grammatical cue (an identifier shape, a completion verb in a finished clause, a move verb with a date, a
//! universal quantifier as the subject, an owner cell after the action in an action list, an availability condition on the owner); none
//! names a word, person or document of a data set.

use std::collections::BTreeSet;

use serde_json::{Value, json};

use crate::py::{Rx, chars, cslice, strip};

/// One stored record as evidence: the fields the rules read (`commitments` columns; `day` is the date it was stated: `stated_at`, else
/// the document's date).
#[derive(Debug, Clone, Default)]
pub struct Ev {
    pub rec_id: String,
    pub kind: String,
    pub status: String,
    pub text: String,
    pub quote: String,
    pub owner_eid: Option<String>,
    pub owner_surface: Option<String>,
    pub stated_by: Option<String>,
    pub day: String,
    pub doc: String,
    pub due: Option<String>,
    pub due_end: Option<String>,
    pub due_raw: Option<String>,
    pub subject: Option<String>,
}

impl Ev {
    /// `text quote subject`, the words the item rules compare.
    #[must_use]
    pub fn all_text(&self) -> String {
        format!(
            "{} {} {}",
            self.text,
            self.quote,
            self.subject.as_deref().unwrap_or("")
        )
    }
}

/// An identifier of a change, ticket or task that two records can share: a key with a letter prefix and a number (`AB-12345`,
/// `XY-120034`), a letter followed by seven digits or more (`P1234567`), or a UUID. Years and quarters (`Q4-2030`, `FY-2031`) are no
/// identifier.
static ID_KEY: Rx = Rx::new(r"\b([A-Z][A-Z0-9]{0,15})-(\d{3,})\b", false);
static ID_NUM: Rx = Rx::new(r"\b[A-Z]\d{7,}\b", false);
static ID_UUID: Rx = Rx::new(
    r"\b[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}\b",
    true,
);
static PERIOD_PREFIX: Rx = Rx::new(r"^(?:[QH]\d|FY\d*|CY\d*|WK\d*|W\d|V\d?)$", false);

/// The identifiers a text names (upper-cased keys, lower-cased UUIDs).
#[must_use]
pub fn ids_in(text: &str) -> BTreeSet<String> {
    let t = chars(text);
    let mut out = BTreeSet::new();
    let re = ID_KEY.get();
    for m in re.find_all(&t) {
        let pre = m.text(&t, 1).unwrap_or_default();
        let num = m.text(&t, 2).unwrap_or_default();
        let year = num.len() == 4 && (num.starts_with("19") || num.starts_with("20"));
        if PERIOD_PREFIX.full(&pre) || year || (pre.len() < 2 && num.len() < 5) {
            continue;
        }
        out.insert(format!("{pre}-{num}"));
    }
    for re in [ID_NUM.get(), ID_UUID.get()] {
        for m in re.find_all(&t) {
            let s: String = t[m.start()..m.end()].iter().collect();
            out.insert(if s.contains('-') { s.to_lowercase() } else { s });
        }
    }
    out
}

/// A finished change of state: the verb of a completed clause.
static COMPLETED: Rx = Rx::new(
    r"\b(?:approved|merged|shipped|deployed|released|resolved|closed|completed|finished|fixed|submitted|sent|shared|delivered|signed\s+off|landed|launched|cancell?ed|abandoned|withdrawn|done|took\s+place|happened|met)\b",
    true,
);
/// What makes a completion verb no completion: a negation, a wait or a condition before it in the same clause (`yet` right after it:
/// [`YET_AFTER`]); the same decision for a reported status, with other sets, is tks-threads' RT-2 `unresolved_rx` and `status_line`'s
/// `no_change_rx` (debt-pass6 RT-SL: an ask's own verb, not a status line; tks-asks does not depend on tks-threads). A contracted negation
/// (`won't`, `hasn't`) is matched as the whole word, whose `n't` has no word boundary before it, and the apostrophe-less chat forms
/// by name (`dont`, `hasnt`; a bare `nt` ending would take `account`, `agent`, `incident`) (WP2-1).
static NOT_YET: Rx = Rx::new(
    r"\b(?:not|never|neither|nor|yet\s+to|pending|awaiting|waiting|until|once|unless|if|when|would|should|could|must|to\s+be|needs?\s+to|plan(?:s|ned)?\s+to|expected\s+to|before)\b|\w+n[’']t\b|\b(?:dont|doesnt|didnt|wont|cant|isnt|arent|wasnt|werent|hasnt|havent|hadnt|shouldnt|couldnt|wouldnt|cannot)\b",
    true,
);
/// WP2-1: a future before the verb (`will`, `'ll` with either apostrophe, `gonna`, `going to`, `about to`, chat `ill get`): the work is
/// still ahead, unless `already` follows the future in the same window (`I'll check, it's already merged`).
static FUTURE_MARK: Rx = Rx::new(
    r"\b(?:will|shall|gonna|going\s+to|about\s+to)\b|\w[’']ll\b|\bill\s+(?:let|get|do|send|look|have|be|check|fix|follow|update|take)\b",
    true,
);
static ALREADY: Rx = Rx::new(r"\balready\b", true);
/// WP2-1: `yet` right after the verb asks or denies it (`is it merged yet?`, `neither is done yet`).
static YET_AFTER: Rx = Rx::new(r"^\s+yet\b", true);
static CLAUSE: Rx = Rx::new(r"[.;!?\n]|\bbut\b", true);

/// The text reports a finished change of state (`was merged`, `approved and shipped`, `resolved on 3/4`), not a future, conditional
/// or negated one (`will be closed once ...`, `not yet merged`, `pending approval`).
#[must_use]
pub fn says_completed(text: &str) -> bool {
    !finished_verbs(&COMPLETED, text).is_empty()
}

/// The matches of `verbs` in `text` that [`says_completed`] counts as finished (no negation, wait, condition or future before them in
/// the clause, no `yet` after them): `(verb as written, char offset of its end)`, in text order (SID-1 reads which verb).
#[must_use]
pub fn finished_verbs(verbs: &Rx, text: &str) -> Vec<(String, usize)> {
    let t = chars(text);
    let mut out = Vec::new();
    for m in verbs.get().find_all(&t) {
        let head: String = t[..m.start()].iter().collect();
        let clause = crate::py::split(CLAUSE.get(), &head);
        let last = clause.last().map_or("", String::as_str);
        let words: Vec<&str> = last.split_whitespace().collect();
        let near = words[words.len().saturating_sub(5)..].join(" ");
        if NOT_YET.found(&near) || YET_AFTER.get().match_start(&t[m.end()..]).is_some() {
            continue;
        }
        let nc = chars(&near);
        let ahead = FUTURE_MARK
            .get()
            .find_all(&nc)
            .last()
            .map(tks_dates::pyre::Caps::end);
        if ahead.is_none_or(|e| ALREADY.get().search(&nc[e..]).is_some()) {
            out.push((t[m.start()..m.end()].iter().collect(), m.end()));
        }
    }
    out
}

/// AR-3: a bare completion: a completion verb with no object or only a pronoun (`just submitted it`, `done`, `sent!`, `ok, filed
/// it`, `I've shared them`), and what follows starts a new clause (`just submitted it will also ping Lee`), not an object of its own
/// (`just submitted the budget`).
static BARE_DONE: Rx = Rx::new(
    r"^\W*(?:(?:ok(?:ay)?|ok\s+so|so|alright|update)\s*[,:!.-]?\s+)?(?:i\s+|i[’']ve\s+|i\s+have\s+)?(?:(?:just|already|finally|now)\s+)?(?:submitted|sent|filed|posted|shared|published|delivered|completed|finished|done|merged|pushed|uploaded|scheduled|booked)(?:\s+(?:it|this|that|them|those|both|everything))?(?:\s+(?:over|in|up|out|now|already|too|as\s+well|just\s+now))*(?:\s*$|\s*[,.!;:)\-–—]|\s*:[\w+-]+:|\s+(?:will|and|also|i|i[’']ll|we|you|lmk|let|please|pls|thanks?|ty|fyi|but)\b)",
    true,
);

/// AR-3: is the sentence a bare completion (see [`BARE_DONE`]; the verb opens it, so no negation or future comes before it), and no
/// question (`done?`)?
#[must_use]
pub fn bare_completion(sentence: &str) -> bool {
    BARE_DONE.found(sentence) && !sentence.trim_end().ends_with('?')
}

/// A ticket's own closing: `the ticket was resolved`, `status changed to Closed`, `closing this issue`.
static TICKET_CLOSED: Rx = Rx::new(
    r"\b(?:ticket|issue|case|request|incident)\b[^.;\n]{0,40}?\b(?:resolved|closed|cancell?ed|completed)\b|\bstatus\b[^.;\n]{0,30}?\b(?:resolved|closed|done|completed|fixed|cancell?ed)\b|\b(?:resolv|clos)(?:ed|ing)\s+(?:this|the)\s+(?:ticket|issue|case|request)\b",
    true,
);

/// [`says_completed`] about the ticket itself.
#[must_use]
pub fn says_ticket_closed(text: &str) -> bool {
    TICKET_CLOSED.found(text) && says_completed(text)
}

/// Words too common to tell two items apart (with the stop words of search and words of four letters or fewer). Every site reads it
/// after dropping the search stop words ([`tks_search::tokens::STOPWORDS`]), so it holds none of them; sorted for the binary search.
#[rustfmt::skip]
const ITEM_COMMON: [&str; 103] = [
    "able", "action", "actions", "already", "april", "asked", "asks", "august", "back", "call", "current", "currently", "date",
    "days", "december", "done", "each", "end", "every", "everyone", "february", "follow", "friday", "gets", "give", "goes",
    "going", "good", "help", "here", "item", "items", "january", "july", "june", "keep", "know", "last", "later", "like", "look",
    "made", "make", "many", "march", "monday", "month", "months", "much", "need", "needs", "next", "note", "november", "october",
    "once", "only", "open", "others", "otherwise", "owner", "part", "people", "person", "plan", "planned", "please", "said",
    "same", "saturday", "september", "someone", "soon", "still", "sunday", "sure", "take", "task", "tasks", "team", "teams",
    "thing", "things", "thursday", "time", "today", "told", "tomorrow", "tuesday", "unless", "until", "update", "updated", "very",
    "want", "wants", "wednesday", "week", "weeks", "well", "whether", "work", "year",
];

fn is_item_common(w: &str) -> bool {
    ITEM_COMMON.binary_search(&w).is_ok()
}

/// The stemmed content words of a text that can identify an item: no stop word, no common word, no number, four characters or more
/// before stemming; `skip(stem)` drops more (the reader's own name forms).
#[must_use]
pub fn item_words(text: &str, skip: &dyn Fn(&str) -> bool) -> BTreeSet<String> {
    tks_search::tokens::tokenize(text)
        .into_iter()
        .filter(|w| w.chars().count() >= 4 && !w.chars().all(|c| c.is_ascii_digit()))
        .filter(|w| !is_item_common(w))
        .map(|w| tks_search::tokens::stem(&w))
        .filter(|s| !skip(s))
        .collect()
}

/// Who asks whom: `<someone> asked <someone> to`, `<Name> to` / `<Name> will` at the start of a record's text.
static FRAMING: Rx = Rx::new(
    r"^\W*(?:.{0,80}?\b(?:asked|asks|wants|wanted|requested|requests|needs|needed|told|reminded|expects|expected)\b\s+(?:.{0,50}?\s)?to|(?:[A-Z][\w'.-]*\s+){0,3}[A-Z][\w'.-]*(?:'s\s+team)?\s+(?:to|will|should|must|needs\s+to|is\s+to|plans\s+to|agreed\s+to|offered\s+to))\s+",
    false,
);

/// The part of a record's text that states the item, without who asks whom (`A asked B to review the X doc` -> `review the X doc`):
/// two records of one item asked by different people, or of two items asked by the same person, are told apart by what they ask.
#[must_use]
pub fn item_part(text: &str) -> String {
    match FRAMING.match_at0(text) {
        Some((t, m)) if m.end() < t.len() => t[m.end()..].iter().collect(),
        _ => text.to_string(),
    }
}

/// Do two records state the same item? `ask` / `cand`: the [`item_words`] of their [`item_part`]s. At least three shared words that
/// are half the words of the shorter record. A shared subject does not count: a project names many items.
#[must_use]
pub fn same_item(ask: &BTreeSet<String>, cand: &BTreeSet<String>) -> bool {
    let shared = ask.intersection(cand).count();
    let short = ask.len().min(cand.len());
    shared >= 3 && 2 * shared >= short
}

/// The distinctive words of a text, the ones that tell one item from another of the same template: a capitalised word that does not
/// open the text, a word with a digit or an inner hyphen, dot or underscore (`lumen-api`, `v2`), an acronym. Stemmed and lower-cased
/// like [`item_words`]; `skip(word)` drops more (the reader's name forms, people of the registry: who asked is no part of what).
#[must_use]
pub fn distinctive(text: &str, skip: &dyn Fn(&str) -> bool) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    let mut first = true;
    for w in text.split(|c: char| c.is_whitespace() || ",;:()[]{}\"'!?/".contains(c)) {
        let w = w.trim_matches(|c: char| !c.is_alphanumeric());
        if w.is_empty() {
            continue;
        }
        let was_first = first;
        first = false;
        let n = w.chars().count();
        let inner = w.contains(['-', '_', '.']) || w.chars().any(|c| c.is_ascii_digit());
        let cap = w.chars().next().is_some_and(char::is_uppercase);
        let acronym = n >= 2 && w.chars().all(|c| c.is_uppercase() || c.is_ascii_digit());
        if !(inner || acronym || (cap && !was_first)) || n < 2 {
            continue;
        }
        if w.chars().all(|c| c.is_ascii_digit() || "-./".contains(c)) {
            continue; // a number or a date
        }
        let low = w.to_lowercase();
        if tks_search::tokens::is_stopword(&low) || is_item_common(&low) || skip(w) {
            continue;
        }
        for t in tks_search::tokens::tokenize(&low) {
            out.insert(tks_search::tokens::stem(&t));
        }
    }
    out
}

/// [`same_item`], and the candidate holds every distinctive word of the ask (`ask_distinct`, [`distinctive`] without the people it
/// names). The caller also rejects [`template_siblings`].
#[must_use]
pub fn same_item_strict(
    ask: &BTreeSet<String>,
    ask_distinct: &BTreeSet<String>,
    cand: &BTreeSet<String>,
    cand_all: &BTreeSet<String>,
) -> bool {
    same_item(ask, cand) && ask_distinct.is_subset(cand_all)
}

/// The longest text (in words, numbers and dates left out) the sibling test compares.
const SIBLING_WORDS: usize = 20;

/// A content word of the sibling test: four characters or more (a first name is one), no stop word, no common word, no number, no completion verb.
fn sibling_word(w: &str) -> bool {
    w.chars().count() >= 4
        && !tks_search::tokens::is_stopword(w)
        && !is_item_common(w)
        && !w.chars().all(|c| c.is_ascii_digit() || c == '-' || c == '/')
        && !COMPLETED.full(w)
}

/// Are two texts siblings of one template (`get X access to the A accounts` / `get X access to the B accounts`): aligned word by word
/// (longest common subsequence of stems, numbers and dates left out), some gap of the alignment (before, between or after the aligned
/// words, never before the first) holds a content word on BOTH sides and at most three words on each: one word put in the place of
/// another. A longer gap
/// is a clause one record adds, not a slot of a template. A record of the
/// same item restates its object and changes only the framing (`asked D to review` / `reviewed`) or the time (`by 6/30` / `on 6/28`).
#[must_use]
#[allow(clippy::many_single_char_names)] // the LCS table of the two texts
pub fn template_siblings(a: &str, b: &str) -> bool {
    let toks = |t: &str| -> Vec<String> {
        let raw: Vec<String> = t
            .to_lowercase()
            .split(|c: char| !(c.is_alphanumeric() || c == '-'))
            .filter(|w| !w.is_empty())
            .map(str::to_string)
            .collect();
        // the time of an item is no part of it: numbers and dates, and the preposition that leads one
        let mut out = Vec::new();
        for (k, w) in raw.iter().enumerate() {
            let next_num = raw
                .get(k + 1)
                .is_some_and(|n| n.chars().any(|c| c.is_ascii_digit()));
            if w.chars().any(|c| c.is_ascii_digit())
                || (next_num && ["by", "before", "on", "until", "due", "at"].contains(&w.as_str()))
            {
                continue;
            }
            out.push(tks_search::tokens::stem(w));
        }
        out
    };
    let (x, y) = (toks(a), toks(b));
    let (n, m) = (x.len(), y.len());
    if n == 0 || m == 0 || n.max(m) > SIBLING_WORDS {
        return false; // a long text is no template line: its gaps are clauses
    }
    let mut l = vec![vec![0u16; m + 1]; n + 1];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            l[i][j] = if x[i] == y[j] {
                l[i + 1][j + 1] + 1
            } else {
                l[i + 1][j].max(l[i][j + 1])
            };
        }
    }
    if l[0][0] == 0 {
        return false; // nothing aligned: no template in common
    }
    // a gap side: (has a content word, words that are no stop word)
    let swap = |gx: (bool, usize), gy: (bool, usize)| gx.0 && gy.0 && gx.1 <= 3 && gy.1 <= 3;
    let side = |g: &mut (bool, usize), w: &str| {
        g.0 |= sibling_word(w);
        g.1 += usize::from(!tks_search::tokens::is_stopword(w));
    };
    let (mut i, mut j) = (0usize, 0usize);
    let (mut gx, mut gy) = ((false, 0usize), (false, 0usize));
    let mut aligned = false;
    while i < n || j < m {
        if i < n && j < m && x[i] == y[j] {
            // a slot lies after an aligned word: two texts that begin differently state different things, not one template
            if aligned && swap(gx, gy) {
                return true;
            }
            aligned = true;
            gx = (false, 0);
            gy = (false, 0);
            i += 1;
            j += 1;
        } else if j >= m || (i < n && l[i + 1][j] >= l[i][j + 1]) {
            side(&mut gx, &x[i]);
            i += 1;
        } else {
            side(&mut gy, &y[j]);
            j += 1;
        }
    }
    swap(gx, gy)
}

/// A move of a due date: `moved to`, `extended until`, `pushed out to`, `new deadline`, `deadline is now`, `now due`.
static MOVES_DUE: Rx = Rx::new(
    r"\b(?:moved|moving|move[sd]?|extended|extending|extends?|pushed(?:\s+(?:out|back))?|postponed|rescheduled|delayed|slipped|shifted|changed|revised|bumped)\b[^.;\n]{0,40}?\b(?:to|until|till|into)\b|\bnew\s+(?:due\s+date|deadline|target(?:\s+date)?|date|eta|ecd|due)\b|\bdeadline\s+(?:is\s+)?now\b|\bnow\s+due\b|\b(?:deadline|due\s+date)\s+(?:has\s+been\s+|was\s+|is\s+)?(?:moved|extended|pushed|changed|postponed)\b",
    true,
);

static NEGATED: Rx = Rx::new(r"\b(?:not|never|no\s+longer)\b|n[’']t\b", true);

/// The text moves a due date (`not moved`, `won't be extended` move nothing).
#[must_use]
pub fn moves_due(text: &str) -> bool {
    let t = chars(text);
    MOVES_DUE.get().find_all(&t).iter().any(|m| {
        let head: String = t[..m.start()].iter().collect();
        let words: Vec<&str> = head.split_whitespace().collect();
        let near = words[words.len().saturating_sub(3)..].join(" ");
        let cue: String = t[m.start()..m.end()].iter().collect();
        !NEGATED.found(&near) && !NEGATED.found(&cue)
    })
}

/// An ask that is a conversation with someone: met, discussed, talked over, got in touch with.
static CONVERSE: Rx = Rx::new(
    r"\b(?:get|got|getting|be|keep)\s+in\s+touch\b|\btouch\s+base\b|\bcatch\s+up\b|\bcheck\s+in\s+with\b|\breach\s+out\b|\b(?:meet|meeting|discuss|discussing|talk|talking|speak|speaking|sync|syncing|connect|connecting|chat|introduce|introduction|one[\s-]on[\s-]one|1:1)\b",
    true,
);

/// The ask is to meet or talk with someone (AC-1d).
#[must_use]
pub fn conversational(text: &str) -> bool {
    CONVERSE.found(text)
}

/// Where the counterpart of a conversation ends: punctuation, or the topic, purpose or time that follows it.
static PARTY_END: Rx = Rx::new(
    r"[.,;:()]|\b(?:about|regarding|re|on\s+(?:whether|how|what|the\s+status)|to\s+(?:discuss|learn|understand|review|align|agree|decide|determine|confirm|get|talk|walk|go)|and\s+(?:determine|decide|evaluate|agree|discuss|confirm|review)|before|by|after|during|for|in\s+person|over|via|once|if|when|so|as)\b",
    true,
);

/// The counterpart of a conversational ask: the words after its `with` / `to` / `in touch with` up to the topic (`get in touch with
/// everyone on the X team before ...` -> `everyone on the X team`). Empty when the ask names none.
#[must_use]
pub fn counterpart_phrase(text: &str) -> String {
    let t = chars(text);
    let Some(m) = CONVERSE.get().search(&t) else {
        return String::new();
    };
    let cue: String = t[m.start()..m.end()].iter().collect::<String>().to_lowercase();
    let rest: String = t[m.end()..].iter().collect();
    let rest = rest.trim_start();
    let low = rest.to_lowercase();
    let after = if cue.ends_with(" with") || cue.ends_with(" to") {
        Some(rest)
    } else {
        ["with ", "to ", "up with ", "in with "]
            .iter()
            .find(|p| low.starts_with(*p))
            .map(|p| &rest[p.len()..])
    };
    let Some(after) = after else {
        return String::new();
    };
    let ac = chars(after);
    let end = PARTY_END.get().search(&ac).map_or(ac.len(), |e| e.start());
    let end = end.min(80);
    ac[..end.min(ac.len())]
        .iter()
        .collect::<String>()
        .trim()
        .to_string()
}

/// The capitalised words of a counterpart phrase ([`counterpart_phrase`]) that are no common word: the people and teams it names
/// (lower-cased). `skip(word)` drops the reader's own name forms.
#[must_use]
pub fn party_words(text: &str, skip: &dyn Fn(&str) -> bool) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    let mut first = false;
    for w in text.split(|c: char| !(c.is_alphanumeric() || c == '\'' || c == '-')) {
        if w.is_empty() {
            continue;
        }
        let was_first = first;
        first = false;
        let mut cs = w.chars();
        if was_first || !cs.next().is_some_and(char::is_uppercase) || w.chars().count() < 3 {
            continue;
        }
        let low = w.to_lowercase();
        if tks_search::tokens::is_stopword(&low)
            || is_item_common(&low)
            || skip(&low)
            || w.chars().all(|c| c.is_uppercase() || c.is_ascii_digit()) && w.chars().count() <= 3
        {
            continue;
        }
        out.insert(low);
    }
    out
}

/// AC-2: a universal quantifier as the subject (`All contributors were asked to`, `Everyone should`, `Each attendee will`): an ask of
/// every participant that does not single the reader out. `Both ...` (two people, one of them the reader) is not one.
static UNIVERSAL: Rx = Rx::new(
    r"^\W*(?:everyone|everybody|anyone|all\s+(?:of\s+(?:us|you|them)|participants?|attendees?|contributors?|members?|team\s+members?|reviewers?|authors?|owners?|engineers?|presenters?)|(?:each|every)\s+(?:participant|attendee|contributor|member|team\s+member|reviewer|author|owner|engineer|presenter))\b",
    true,
);

/// AK-10: an ask to read something already sent (`Please read the below message`, `see the attached`, `review the earlier email`).
static READ_THIS: Rx = Rx::new(
    r"\b(?:read|see|review|look\s+(?:at|over|through)|check\s+out|go\s+through|refer\s+to)\s+(?:the\s+|this\s+|my\s+|our\s+)?(?:below|above|attached|earlier|following|previous|forwarded)\b|\b(?:read|see)\s+(?:the\s+)?(?:e-?mail|message|note|announcement|mail)\s+(?:below|above)\b",
    true,
);
/// AK-10: an offer to answer questions (`reach out to me or Remy with questions`, `don't hesitate to reach out`).
static ASK_QUESTIONS: Rx = Rx::new(
    r"\b(?:reach\s+out|contact|ping|ask|come\s+to)\b[^.!?\n]{0,60}\bquestions?\b|\bdon[’']?t\s+hesitate\b|\bfeel\s+free\s+to\s+(?:reach|contact|ask|ping)\b|\blet\s+(?:me|us)\s+know\s+if\s+you\s+have\s+(?:any\s+)?questions\b",
    true,
);
/// AK-10: a deliverable or a deadline: the ask wants more than a read.
static DELIVERABLE: Rx = Rx::new(
    r"\b(?:by|before|no\s+later\s+than)\s+(?:eod|eow|cob|end|mon|tue|wed|thu|fri|sat|sun|tomorrow|tonight|next|this|today|\d)|\b(?:send|share|provide|submit|approve|confirm|complete|fill|sign|update|reply|respond|comment|comments|feedback|add|fix|acknowledge|register|enroll|attend|join|rsvp|vote|nominate|schedule|book|prepare|decide|choose|sign-?off)\b",
    true,
);

/// AK-10: the ask only wants the reader to read something already sent or to reach out with questions: no deliverable, no deadline.
#[must_use]
pub fn read_or_questions_only(text: &str, quote: &str) -> bool {
    (READ_THIS.found(quote) || ASK_QUESTIONS.found(quote))
        && (READ_THIS.found(text) || ASK_QUESTIONS.found(text))
        && !DELIVERABLE.found(quote)
        && !DELIVERABLE.found(text)
}

/// AK-10: a greeting to a group opens the message (`Hi Folks,`, `Hello all`, `Dear team`, `Greetings everyone`), or a group word
/// alone before `,` / `:` / `!` (`Team:`, `Folks,`). The group words are rule 8's ([`crate::addressee::group_words`], AG-1) in both
/// branches (the bare one kept its own shorter list until debt7 D8F-7, debt-pass5 AG-L: `teams`, `leaders`, `guys` were missing; no
/// DEV message opens with one of them bare); the greeting branch adds `managers` / `colleagues`. AK-10 reads the message's first
/// line, not [`crate::addressee::salutation`] (a greeting alone on its line): measured on the copies (AG-1), five group messages
/// open with the greeting and the text on one line (`Hi team, following up ...`, `Team, the ...`).
static GROUP_GREETING: Rx = Rx::new(
    concat!(
        r"^\W*(?:(?:hi|hello|hey|dear|greetings|good\s+(?:morning|afternoon|evening))\s+(?:",
        crate::addressee::group_words!(),
        r"|managers|colleagues)\b|(?:",
        crate::addressee::group_words!(),
        r")\s*[,:!])"
    ),
    true,
);

/// AK-10: the message is written to a group.
#[must_use]
pub fn to_group(message: &str) -> bool {
    message
        .lines()
        .find(|l| !l.trim().is_empty())
        .is_some_and(|l| GROUP_GREETING.found(l))
}

/// AC-2: the quote or text addresses every participant at once.
#[must_use]
pub fn universal_ask(text: &str) -> bool {
    UNIVERSAL.found(text)
}

/// AC-2: an owner who takes the action only on a condition about other people (`if no other engineer is available`, `unless someone
/// else picks it up`, `as a fallback owner`).
static CONDITIONAL_OWNER: Rx = Rx::new(
    r"\bif\s+(?:no|nobody|no\s+one|none)\b(?:\s+[\w-]+){0,4}?\s+(?:is|are|was|were|can|could|has|have|steps|volunteers?|picks?)\b|\bunless\s+(?:someone|somebody|another|anyone|others?|a\s+volunteer)\b|\bif\s+(?:nobody|no\s+one)\s+else\b|\b(?:as\s+(?:a|the)\s+)?(?:fallback|backup)\s+owner\b|\bif\s+(?:needed|necessary|required)\s*,?\s*(?:otherwise|else)\b",
    true,
);

/// CP-1 (closure-p): an alternative ask, the act asked only if the work is ALREADY tracked or done elsewhere (`If you already have a
/// ticket for this work, link it in ours`, `If a design doc already exists, add it to the tracker`, `If there is already a runbook,
/// ...`). Its condition is about the past, so the message's main ask carries the item: the alternative settles with it. A negated
/// condition (`if you haven't already`, `if not already`) is the main ask itself, and a condition about the future (`If you can`,
/// `If you have time`) is no alternative.
static ALTERNATIVE: Rx = Rx::new(
    r"^\W*(?:(?:and|also|or|otherwise|note|ps)[,:.]?\s+)?if\s+(?:(?:you|we|they|your\s+team|the\s+team|someone|anyone)(?:\s+already|\s+(?:have|has|had)\s+already|['’]ve\s+already)\s+[\w-]+|there\s+(?:is|are|was|were)\s+already\b|there['’]s\s+already\b|(?:a|an|the|this|that|your)\s+(?:[\w-]+\s+){0,6}?(?:already\s+exists?|exists?\s+already|(?:is|are|was)\s+already\s+(?:tracked|filed|open|opened|created|in\s+place))\b)[^,.;?!]*,\s*\S",
    true,
);

/// CP-1: the quote or text is an alternative ask ([`ALTERNATIVE`]).
#[must_use]
pub fn alternative_ask(text: &str) -> bool {
    ALTERNATIVE.found(text)
}

/// AC-2: the action is the owner's only on a condition about other people. Such an ask stays the reader's (a fallback owner still owns
/// it: measured on the full-review holdout) and is marked `conditional`.
#[must_use]
pub fn conditional_owner(text: &str) -> bool {
    CONDITIONAL_OWNER.found(text)
}

/// AC-2: no owner yet (`TBD`, `TBA`, `unassigned`).
static NO_OWNER: Rx = Rx::new(
    r"^\W*(?:tbd|tba|tbc|unassigned|unknown|n/?a|none|nobody|no\s+owner|owner\s+tbd)\W*$",
    true,
);

/// The owner text names nobody yet.
#[must_use]
pub fn no_owner(surface: &str) -> bool {
    NO_OWNER.full(surface)
}

/// AC-2: the record's own text says the owner is not decided (`(owner TBD)`, `owner: unassigned`, `no owner yet`).
static NO_OWNER_SAID: Rx = Rx::new(
    r"\bowner(?:ship)?\s*(?:is\s+|:\s*|-\s*|=\s*)?(?:still\s+)?(?:tbd|tba|unassigned|unknown|not\s+(?:yet\s+)?(?:assigned|decided))\b|\b(?:tbd|tba)\s+owner\b|\bno\s+owner\s+(?:yet|assigned)\b|\bneeds\s+an\s+owner\b",
    true,
);

/// The text says nobody owns the item yet.
#[must_use]
pub fn says_no_owner(text: &str) -> bool {
    NO_OWNER_SAID.found(text)
}

/// The provenance object of a derived state (`closure` of the ask): `{state, basis, date, doc_id, rec_id, text}`.
#[must_use]
pub fn provenance(state: &str, basis: &str, ev: &Ev) -> Value {
    json!({"state": state, "basis": basis, "date": cslice(&ev.day, 0, 10), "doc_id": ev.doc, "rec_id": ev.rec_id,
           "text": cslice(&ev.text, 0, 200), "derived": true})
}

/// AC-5: a hedge on the reader's own words (`Maybe I can pick this up`, `I might`, `if I have time`, `hopefully`): an idea, no
/// commitment.
static LEAD_HEDGE: Rx = Rx::new(
    r"^\W*(?:(?:ok|okay|so|and|but|well|lol|yeah|also)[,.!]?\s+)*(?:maybe|perhaps|possibly|hopefully)\b",
    true,
);
/// OA-2: the hedge is `hopefully`, which hedges the timing or the outcome of a firm commitment, not the commitment.
static LEAD_HOPE: Rx = Rx::new(
    r"^\W*(?:(?:ok|okay|so|and|but|well|lol|yeah|also)[,.!]?\s+)*hopefully\b",
    true,
);
static HEDGE: Rx = Rx::new(
    r"\bI\s+(?:might|may)\s+(?!not\b)\w+|\bif\s+I\s+(?:have|get|find)\s+(?:the\s+|some\s+)?time\b|\bI\s+(?:could|would)\s+(?:maybe|possibly|eventually)\b",
    true,
);
/// A firm commitment in the same words, which no hedge undoes (`I will, maybe Friday`).
static FIRM: Rx = Rx::new(
    r"\bI\s*(?:will|[’']ll|am\s+going\s+to|[’']m\s+going\s+to)\b|\bwill\s+do\b",
    true,
);
/// AC-5: the record's text reports a finished act of its subject (`<Name> raised RV-1 to ...`, `... sent the notes`).
static PAST_ACT: Rx = Rx::new(
    r"^\W*(?:[A-Z][\w'.-]*\s+){1,3}(?:raised|created|opened|filed|submitted|sent|shared|posted|published|merged|deployed|approved|completed|finished|fixed|wrote|built|added|updated|closed|resolved|announced|scheduled|booked|forwarded|replied|answered|reviewed|cancell?ed)\b",
    false,
);
static FUTURE: Rx = Rx::new(
    r"\b(?:will|[’']ll|shall|going\s+to|need\s+to|needs\s+to|must|should|plan(?:s|ning)?\s+to|to\s+be|by\s+\w+day|tomorrow|next\s+week)\b",
    true,
);
/// AC-5: status narration (`trying to get rid of X`, `<Name> is working to ...`): what someone is doing now, no deliverable. A6-1: also
/// with an adverb of the present (`I'm currently trying to`, `we are still working to`), in the present perfect (`We have been working
/// with them to scope ...`), and `working with <someone> to`.
static NARRATION: Rx = Rx::new(
    r"^\W*(?:(?:I|[Ww]e)\s*(?:[’']m|[’']re|am|are|(?:have|[’']ve)\s+been)\s+(?:(?:currently|still|now|just|actively|also)\s+)?|still\s+)?(?:trying|working|hoping|attempting|struggling)(?:\s+with\s+(?:them|him|her|you|the\s+\w+|[A-Z][\w'.-]*))?\s+to\b|^\W*(?:[A-Z][\w'.-]*\s+){1,3}(?:is|are|has\s+been|have\s+been)\s+(?:trying|working|hoping|attempting|struggling)\s+to\b",
    false,
);
/// A6-1: an offer made to the listener, theirs to take up (`Lemme know if there's a part I can take`, `I could ping
/// him, unless you'd rather hold`, `We can see about looping her in if you think it helps`, `I could.`): no commitment until it is
/// accepted, and the acceptance is the listener's record.
static OFFER: Rx = Rx::new(
    r"^\W*(?:(?:ok|okay|so|and|but|also|yeah|sure|happy\s+to\s+help)[,.!]?\s+)*(?:(?:lemme|let\s+me|let\s+us)\s+know|lmk)\s+if\b|\bI\s+could\b(?!\s*(?:not\b|n[’']t\b|never\b|have\b))|\bif\s+you\s+(?:think|want|need|like|prefer|feel|wish|would\s+like)\b|\bunless\s+you\s+(?:want|need|prefer|would\s+rather|[’']d\s+rather)\b|\b(?:we|I)\s+can\s+see\s+about\b",
    true,
);
/// A6-1: a firm future the speaker hedges in the same breath (`I'm probably going to`, `I'll likely`, `I will maybe`): a forecast, no
/// commitment. A hedge after the act (`I'll migrate the cache, maybe Friday`) hedges the day only and is no such hedge.
static PROBABLE: Rx = Rx::new(
    r"\bI\s*(?:[’']ll|will|[’']m|am)\s+(?:probably|likely|maybe|possibly|perhaps)\b|\bI\s+(?:probably|likely|maybe|possibly|perhaps)\s+(?:will|[’']ll|can|could|am\s+going\s+to)\b",
    true,
);
/// A6-1: a wish (`I really want to find a solution to X`, `I'd love to`, `we hope to`): what the speaker would like, no deliverable.
static WISH: Rx = Rx::new(
    r"\b(?:I|we)(?:\s+(?:really\s+|do\s+|would\s+really\s+)?(?:want|wish|hope|would\s+(?:like|love))|[’']d\s+(?:really\s+)?(?:like|love))\s+to\b",
    true,
);
/// AC-5: a capability statement (`basically allows me to open a req`, `this lets us ...`, `I can now ...`): what is possible.
static CAPABILITY: Rx = Rx::new(
    r"\b(?:allows?|enables?|permits?|unblocks?)\s+(?:me|us|you|them|him|her)\s+to\b|\blets\s+(?:me|us|you|them|him|her)\s+\w+|\bI\s+can\s+now\b|\bmakes\s+it\s+possible\b",
    true,
);
/// AC-5: social talk: a chat or sync proposed with no topic (`lets chat after this meeting`, `catch up later?`).
static SOCIAL_CUE: Rx = Rx::new(
    r"\b(?:chat|talk|sync|catch\s+up|grab\s+(?:a\s+)?(?:coffee|lunch)|coffee|lunch|hang\s+out|ping\s+you)\b",
    true,
);
const SOCIAL_WORDS: &str = "lets let's let us we i i'll we'll you me ok okay sure sounds good yes yeah cool can could should shall maybe quick quickly real briefly then soon now later today tomorrow tonight after before during this the a an our meeting call standup sync chat talk catch up grab coffee lunch hang out ping in on for at with about it re offline tmrw next week";

/// AC-5: a record that is no action of anyone: a hedge, a report of a finished act, narration, a capability, social talk. Read on
/// the source's words (`quote`) with the record's text for the subject and verb. `None` when it is a real ask or commitment.
#[must_use]
pub fn not_an_action(text: &str, quote: &str) -> Option<&'static str> {
    // OA-2: a leading `hopefully` before the reader's firm future (`Hopefully I'll be able to finish today`) hedges when, not whether
    if (LEAD_HEDGE.found(quote) && !(LEAD_HOPE.found(quote) && FIRM.found(quote)))
        || (HEDGE.found(quote) && !FIRM.found(quote))
        || PROBABLE.found(quote)
    {
        return Some("hedged");
    }
    if OFFER.found(quote) && !FIRM.found(quote) {
        return Some("offer");
    }
    if WISH.found(quote) && !FIRM.found(quote) {
        return Some("wish");
    }
    // A6-9: a thing sent to someone for their review (`<Name> sent <Reader> the doc for a first review`) asks for the review
    if PAST_ACT.found(text)
        && !FUTURE.found(quote)
        && !FUTURE.found(text)
        && !crate::direct::for_review(quote)
        && !crate::direct::for_review(text)
    {
        return Some("past_event");
    }
    if NARRATION.found(quote) || (NARRATION.found(text) && !FUTURE.found(quote)) {
        return Some("narration");
    }
    if CAPABILITY.found(quote) && !FIRM.found(quote) {
        return Some("capability");
    }
    if SOCIAL_CUE.found(quote) {
        let rest: Vec<String> = quote
            .to_lowercase()
            .split(|c: char| !(c.is_alphanumeric() || c == '\''))
            .filter(|w| !w.is_empty() && !SOCIAL_WORDS.split(' ').any(|s| s == *w))
            .map(str::to_string)
            .collect();
        if rest.is_empty() {
            return Some(crate::basis::SOCIAL);
        }
    }
    None
}

/// A6-3: a subject that names a meeting (`Larch data review meeting`, `the 1:1`, `Friday sync`).
static MEETING_SUBJECT: Rx = Rx::new(
    r"\b(?:meeting|call|sync|1:1|one[- ]on[- ]one|standup|stand-up|review|session|demo|interview|offsite|catch[- ]?up|huddle)s?\b",
    true,
);
/// A6-3: an act that puts a meeting at another time (`schedule`, `reschedule`, `move`, `push`, `postpone`, `shift`, `rebook`).
static RESCHEDULE: Rx = Rx::new(
    r"\b(?:re)?schedul(?:e|es|ed|ing)\b|\b(?:mov|push|postpon|shift|rebook|bump)(?:e|es|ed|ing|s)?\b",
    true,
);

/// A6-3: the subject names a meeting.
#[must_use]
pub fn meeting_subject(subject: &str) -> bool {
    MEETING_SUBJECT.found(subject)
}

/// A6-3: the record's words put a meeting at another time.
#[must_use]
pub fn reschedules(text: &str) -> bool {
    RESCHEDULE.found(text)
}

// debt8-fix ASK-3: the one home of "someone asked". Four regexes answered "does this text report or make an ask" in two modules (A6-8's
// ASKING, RX-1's ASK_REPORT, AC-7's ASKED_FRAME and RX-5's REQUEST, the last two in chat.rs); they live here, side by side, and
// [`reports_an_ask`] is their one union (RX-3 read three of them in a row). Each keeps its own reading: a record that REPORTS an ask
// (`<A> asked <B> whether ...` a question, `<A> asked <B> to ...` a request with its asker, `<B> is asked to ...` a framed one) and a
// message that MAKES one ([`requests`]), whose courtesy closers ask nothing.

/// AC-7: the record's text frames it as a request (`<Name> is asked to decide ...`, `X asks <Name> to ...`, `X requests ...`): an ask,
/// whatever suggestion it also reports.
static ASKED_FRAME: Rx = Rx::new(
    r"\b(?:is|are|was|were|has\s+been|have\s+been|gets?|got)\s+(?:asked|requested|expected|required|told)\s+to\b|\b(?:asks?|asked|requests?|requested|wants?|needs?)\s+(?:[A-Z][\w'.-]*\s+){1,3}(?:to|for)\b",
    false,
);

/// AC-7: the text says someone is asked to do it.
#[must_use]
pub fn asked_frame(text: &str) -> bool {
    ASKED_FRAME.found(text)
}

/// RX-5: a chat message that asks something of the reader without a question mark (`can you respond to the email`, `could you take
/// a look`, `please send it`, `pls check`, `let me know when ...`).
static REQUEST: Rx = Rx::new(
    r"\b(?:can|could|would|will)\s+(?:you|u)\b|\bplease\b|\bpls\b|\bplz\b|\blet\s+me\s+know\b",
    true,
);

/// debt8-fix ASK-3: a courtesy closer that asks nothing (`let me know if you need anything (else)`, `let me know if you have any
/// questions`, `please ignore my last message`, `please disregard ...`): removed before [`REQUEST`] is read.
static COURTESY: Rx = Rx::new(
    r"\blet\s+me\s+know\s+if\s+(?:you\s+|u\s+)?(?:need|have|want)\s+(?:anything|any(?:\s+\w+)?|more|other\s+\w+)(?:\s+(?:else|from\s+me))?\b|\bplease\s+(?:ignore|disregard)\b",
    true,
);

/// RX-5: see [`REQUEST`]; debt8-fix ASK-3: a courtesy closer ([`COURTESY`]) is no request.
#[must_use]
pub fn requests(message: &str) -> bool {
    REQUEST.found(&COURTESY.sub(" ", message))
}

/// debt8-fix ASK-3: the record's text reports an ask of any form: a question ([`reports_asking`]), a request with its asker
/// ([`ask_reporter`]) or a framed one ([`asked_frame`]).
#[must_use]
pub fn reports_an_ask(text: &str) -> bool {
    reports_asking(text) || ask_reporter(text).is_some() || asked_frame(text)
}

/// A6-8: the record reports that someone asked a question (`<A> asked <B> whether they had looked at X`, `<A> asked <B> and <C> if
/// ...`, `<A> pinged <B> about ...`): its act is the asking, which finishes no other item.
static ASKING: Rx = Rx::new(
    r"^\W*(?:[A-Z][\w'.-]*\s+){1,4}(?:asked|asks|is\s+asking|pinged|checked\s+with)\s+(?:(?:[A-Z][\w'.-]*|and|the|team|group|everyone)\s+){0,8}(?:whether|if|about|how|when|what|which|who|why)\b",
    false,
);

/// A6-8: see [`ASKING`].
#[must_use]
pub fn reports_asking(text: &str) -> bool {
    ASKING.found(text)
}

/// RX-1: the record reports that someone made an ask of someone (`<A> asked <B> to <verb> ...`, `<A> asks <B> and <C> to ...`,
/// `<A> requested that <B> ...`, `<A> requested <B> to ...`, `<A> wants <B> to ...`): its act is the asking, so it finishes no
/// other person's ask (its own status is its own ask's). `who` is the asker.
static ASK_REPORT: Rx = Rx::new(
    r"^\W*(?P<who>(?:[A-Z][\w'.-]*,?\s+){1,4}?)(?:also\s+)?(?:(?:asked|asks|is\s+asking|requested|requests|is\s+requesting|wants|wanted|needs|needed|pinged|reminded|told|urged|invited)\s+(?:(?:[A-Z][\w'.-]*|and|the|team|group|everyone|him|her|them|us|me)\s+){1,8}(?:to|for)|(?:asked|asks|requested|requests|is\s+requesting)\s+that)\b",
    false,
);

/// RX-1: who the record reports asking (`Dana asked Lee to ...` -> `Dana`), if it reports an ask ([`ASK_REPORT`]).
#[must_use]
pub fn ask_reporter(text: &str) -> Option<String> {
    let t = chars(text);
    let re = ASK_REPORT.get();
    let m = re.search(&t)?;
    let who = re.named(&t, &m, "who")?;
    Some(who.trim().trim_end_matches(',').trim().to_string())
}

/// A6-8: a number long enough to name one thing (five digits or more: `PIR 414514`, `.../pir/414514/details`, a ticket number), not a
/// year, a date or an amount with separators.
static NUMBER_ID: Rx = Rx::new(r"(?<![\d.,$€£-])\d{5,}(?![\d.,%])", false);

/// A6-8: the numbers of [`NUMBER_ID`] a text names. A later record of a recurring act (`pinged the owners of the PIR Rowan suggested`)
/// finishes an ask that names one instance by number (`pinging the owners of PIR 414514`) only when it names that number too.
#[must_use]
pub fn numbers_named(text: &str) -> BTreeSet<String> {
    let t = chars(text);
    NUMBER_ID
        .get()
        .find_all(&t)
        .into_iter()
        .map(|m| t[m.start()..m.end()].iter().collect())
        .collect()
}

/// A6-4: an ask for a piece of information (`confirmation that X`, `find out if X`, `a high confidence date for X`, `tell us which X`):
/// the answer is the deliverable.
static INFO_ASK: Rx = Rx::new(
    r"\bconfirm(?:ation|s|ed)?\s+(?:that|whether|if)\b|\bfind\s+out\s+(?:if|whether|how|when|what|which|who)\b|\b(?:a|an|the|your)\s+(?:[\w-]+\s+){0,3}(?:date|ETA|ECD|timeline|estimate)\s+(?:for|of|on)\b|\b(?:let\s+(?:me|us)\s+know|tell\s+(?:me|us))\s+(?:[\w-]+\s+){0,3}(?:whether|if|which|what|when|who|how\s+(?:many|much|long))\b",
    true,
);
/// A6-4: a reply that answers nothing yet: it defers (`checking`, `will confirm`, `let me look`), does not know, or asks back.
static DEFERS: Rx = Rx::new(
    r"\b(?:check(?:ing)?|look(?:ing)?\s+into|will\s+(?:confirm|check|look|get\s+back|find\s+out|follow\s+up|ask)|let\s+me\s+(?:check|see|look|confirm|find|ask)|get\s+back\s+to|on\s+it|not\s+sure|don[’']?t\s+know|no\s+idea|tbd|working\s+on\s+it)\b|^\W*[a-z]+ing\W*$|\?\s*$",
    true,
);

/// A6-4: the information asked for is a date or a time (`a high confidence date for`, `your ETA`, `an ECD`, `when`).
static DATE_ASK: Rx = Rx::new(r"\b(?:date|ETA|ECD|timeline|estimate|when)\b", true);
/// A6-4: a written date or time: `11/30`, `2030-04-02`, a month or weekday name, a quarter, `today`, `tomorrow`, `next week`, `EOD`.
static TIME_WORDS: Rx = Rx::new(
    concat!(
        r"\b\d{1,2}/\d{1,2}\b|\b\d{4}-\d{2}(?:-\d{2})?\b|\b",
        month!(),
        r"\.?\s+\d|\b",
        weekday!(),
        r"\b|\bQ[1-4]\b|\b(?:today|tomorrow|tonight|eod|eow|next\s+(?:week|month|quarter))\b"
    ),
    true,
);

/// A6-4: the ask is for a date or a time.
#[must_use]
pub fn asks_date(text: &str) -> bool {
    DATE_ASK.found(text)
}

/// A6-4: the reply names a date or a time.
#[must_use]
pub fn names_time(reply: &str) -> bool {
    TIME_WORDS.found(reply)
}

/// A6-4: the ask asks for information (see [`INFO_ASK`]).
#[must_use]
pub fn asks_information(text: &str) -> bool {
    INFO_ASK.found(text)
}

/// A6-4: the reader's reply gives an answer: something that is no deferral, no `don't know` and no question back (see [`DEFERS`]).
#[must_use]
pub fn gives_answer(reply: &str) -> bool {
    !strip(reply).is_empty() && !DEFERS.found(reply)
}

/// A6-7: most words of a bare completion reply (`Done.`, `This has been completed.`), which needs no word of the ask to answer it.
const BARE_REPLY_WORDS: usize = 6;

/// A6-7: a reply of the reader that reports something finished is about the ask: a bare completion (the whole reply, or its first
/// clause of at most two words: `Done, I'll also post them`), or it shares an item word with the
/// ask's words. A later reply on another topic of the same conversation (`ok fixed based on the feedback`, about another review) finishes
/// nothing of it.
#[must_use]
pub fn answer_about(reply: &str, ask: &str) -> bool {
    // the reply's first clause (`Done, I'll also post them`) or the whole reply is a bare completion
    let first = reply.split([',', '.', ';', '!', '\n']).next().unwrap_or("");
    if reply.split_whitespace().count() <= BARE_REPLY_WORDS || first.split_whitespace().count() <= 2 {
        return true;
    }
    let none = |_: &str| false;
    !item_words(reply, &none).is_disjoint(&item_words(ask, &none))
}

/// OA-3: a message that only passes the conversation on: it sends a person or the thread someone's way (`Sending tholin@ your way about
/// this`, `forwarding this to @dana`), copies or loops someone in (`cc'ing Pat`, `looping in Lee here`), or is a bare heads-up (`FYI ...`).
/// Such a record finishes nothing of another item on the same topic, and a greeting message made only of it contacts nobody about one.
static PASS_ALONG: Rx = Rx::new(
    r"\b(?:send(?:s|ing)?|sent|forward(?:s|ing|ed)?|fwd|pass(?:es|ing|ed)?|point(?:s|ing|ed)?|redirect(?:s|ing|ed)?|refer(?:s|ring|red)?)\s+(?:@?[\w.-]+@?\s+|him\s+|her\s+|them\s+|this\s+|it\s+)?(?:(?:at\s+)?your\s+way|over\s+to\s+(?:you|@?[\w.-]+)|(?:on|along)\s+to\s+(?:you|@?[\w.-]+)|to\s+(?:you|@[\w.-]+|[a-z][\w.-]*@))(?!\w)|\b(?:send(?:s|ing)?|sent|forward(?:s|ing|ed)?)\s+[a-z][\w.-]*@(?=\W|$)|\b(?:cc(?:'?ing|'?d|'?ed)?|bcc(?:'?ing|'?d)?|loop(?:s|ing|ed)?\s+in)\s+@?[A-Za-z][\w.-]*",
    true,
);
/// The act of an ask that is itself passing something on (`forward the deck to Dana`, `loop in Pat`, `cc Lee`): such an ask IS finished by
/// a pass-along.
static PASS_ASK: Rx = Rx::new(
    r"\b(?:send|sent|forward|fwd|pass|point|redirect|refer|cc|bcc|loop|copy|introduc\w*|connect)\w*\b",
    true,
);

/// OA-3: the record only passes the conversation on (its quote, else its text): see [`PASS_ALONG`].
#[must_use]
pub fn passes_along(text: &str, quote: &str) -> bool {
    let q = strip(quote);
    if q.is_empty() {
        PASS_ALONG.found(text)
    } else {
        PASS_ALONG.found(q)
    }
}

/// OA-3: a message made only of a pass-along (at most [`PASS_ONLY_WORDS`] words): it contacts nobody about an item.
#[must_use]
pub fn only_passes_along(text: &str) -> bool {
    PASS_ALONG.found(text) && text.split_whitespace().count() <= PASS_ONLY_WORDS
}

/// A message longer than this says more than the pass-along.
pub const PASS_ONLY_WORDS: usize = 20;

/// OA-3: the ask's own act is to pass something on, so a pass-along can finish it.
#[must_use]
pub fn ask_passes_along(text: &str) -> bool {
    PASS_ASK.found(text)
}

#[cfg(test)]
pub(crate) fn oa_constants() -> Vec<&'static Rx> {
    vec![
        &ASKING,
        &ASKED_FRAME,
        &REQUEST,
        &COURTESY,
        &INFO_ASK,
        &DEFERS,
        &DATE_ASK,
        &TIME_WORDS,
        &NUMBER_ID,
        &MEETING_SUBJECT,
        &RESCHEDULE,
        &NARRATION,
        &OFFER,
        &PROBABLE,
        &WISH,
        &LEAD_HOPE,
        &PASS_ALONG,
        &PASS_ASK,
    ]
}

#[cfg(test)]
mod item_common_tests {
    use super::ITEM_COMMON;

    #[test]
    fn item_common_is_sorted_and_holds_no_search_stop_word() {
        assert!(ITEM_COMMON.windows(2).all(|p| p[0] < p[1]));
        assert!(!ITEM_COMMON.iter().any(|w| tks_search::tokens::is_stopword(w)));
    }
}

#[cfg(test)]
mod ask_home_tests {
    use super::{asked_frame, reports_an_ask, requests};

    #[test]
    fn ask3_asked_home() {
        assert!(asked_frame(
            "Ida Holm is asked to decide whether to page the vendor"
        ));
        assert!(asked_frame("Per Lund asks Ida Holm to pick a date"));
        assert!(!asked_frame("Per Lund suggests a date"));
        assert!(reports_an_ask("Per Lund asked Ida Holm whether the pump ran"));
        assert!(reports_an_ask("Per Lund asked Ida Holm to restart the pump"));
        assert!(!reports_an_ask("Ida Holm will restart the pump"));
        assert!(requests("can you send the deck"));
        assert!(requests("please send it; let me know if you need anything"));
        assert!(!requests("Thanks! Let me know if you need anything else."));
        assert!(!requests("let me know if you have any questions"));
        assert!(!requests("please ignore my last message"));
        assert!(requests("let me know when it lands"));
    }
}
