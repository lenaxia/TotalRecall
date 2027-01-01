//! Asks addressed to the reader: the `addressee` of a commitment record (port of `tks/addressee.py`, docs/OWNER.md section 15,
//! decisions EV-5..EV-6, AS-4..AS-5, CF-5, SJ-7..SJ-10). The rules 1-10 of the reference's module docstring, in the same order;
//! every pattern is copied from the reference and runs on the Python-compatible engine (`pyre`).
//!
//! Pure: `addressee_of(row, doc, owner)` reads a row, what is known about its document ([`DocInfo`]) and the workspace owner
//! ([`Owner`]). The document lookups (headers, blocks, sections) are built by the store-backed caller (`tks-engine`).

use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap, HashSet};

use serde_json::Value;
use tks_chunker::correspondence::Block;
use tks_core::SortDyn;
use tks_owner_rule::surface::{composite_parts, same_surface, tokens as sm_tokens};

use crate::py::{
    Rx, casefold, chars, cslice, isalpha, plen, re_escape, rx, split, split_ws, splitlines, strip,
    strip_chars,
};

pub use tks_textnorm::kind::{MAIL_SOURCES, TICKET_SOURCES};
/// A milestone row can carry an ask of the reader too (`Owner: you | due 12/04`; SJ-6).
pub const ASK_KINDS: [&str; 2] = ["action", "milestone"];
/// The statuses of an OPEN ask (`tks.my_asks`).
pub const OPEN_STATUSES: [&str; 4] = ["open", "planned", "blocked", "hedged"];
pub const HEAD_LINES: usize = 40;
/// `passes_config.ADDRESSEE_JOINT_VERBS`.
pub const ADDRESSEE_JOINT_VERBS: [&str; 20] = [
    r"discuss(?:es|ed|ing)?",
    r"work(?:s|ed|ing)?",
    r"sync(?:s|ed|ing)?",
    r"check(?:s|ed|ing)?",
    r"align(?:s|ed|ing)?",
    r"meet(?:s|ing)?",
    r"met",
    r"talk(?:s|ed|ing)?",
    r"coordinat(?:e|es|ed|ing)",
    r"confirm(?:s|ed|ing)?",
    r"rais(?:e|es|ed|ing)",
    r"follow(?:s|ed|ing)?\s+up",
    r"connect(?:s|ed|ing)?",
    r"decid(?:e|es|ed|ing)",
    r"agree(?:s|d|ing)?",
    r"prioriti[sz](?:e|es|ed|ing)",
    r"chat(?:s|ted|ting)?",
    r"partner(?:s|ed|ing)?",
    r"escalat(?:e|es|ed|ing)",
    r"brainstorm(?:s|ed|ing)?",
];

#[must_use]
pub fn is_mail(source_type: Option<&str>) -> bool {
    tks_textnorm::kind::source_kind(source_type) == Some(tks_textnorm::kind::SourceKind::Mail)
}

#[must_use]
pub fn is_ticket(source_type: Option<&str>) -> bool {
    tks_textnorm::kind::source_kind(source_type) == Some(tks_textnorm::kind::SourceKind::Ticket)
}

#[must_use]
pub fn is_open(status: Option<&str>) -> bool {
    status.is_some_and(|s| OPEN_STATUSES.contains(&s))
}

static SECOND_PERSON: Rx = Rx::new(
    r"\b(you|your|yours|yourself|yourselves|please|pls|kindly)\b",
    true,
);
static FORMULAS: Rx = Rx::new(
    r"\b(thank\s+you|thanks\s+you|see\s+you|if\s+you\s+have\s+any\s+questions?|let\s+me\s+know|as\s+you\s+(?:may\s+)?know|you\s+(?:may|might)\s+have\s+(?:seen|heard))\b",
    true,
);
static HEADER: Rx = Rx::new(r"^([A-Za-z][A-Za-z0-9_-]{0,30}):[ \t]*(.*)$", false);
/// A leading conditional (`If ...`, `When ...`, `In case ...`, `Should you ...`). Shared with `direct.rs` (D3F-4, Q1-8: the two
/// copies were byte-equal).
pub(crate) static CONDITIONAL: Rx = Rx::new(r"^\W*(?:if|when|in\s+case|should\s+you)\b", true);
static PERMISSION: Rx = Rx::new(r"^\W*(?:\w+\s+){0,2}you\s+(?:can|could|may|might)\b", true);
static IMPERATIVE: Rx = Rx::new(
    r"^\W*(?:(?i:(?:please\s+)?(?:do\s+not|don'?t|never|make\s+sure|be\s+sure|ensure|remember\s+to))\b|(?P<v>[A-Z][a-z]{2,})\s+(?:the|a|an|your|our|any|all|this|these|those|each|every|it|them)\b)",
    false,
);
const NOT_VERB: &str = "the this these those our your their all each every any some we they he she it you there here what when where who why how if as in on at for after before during with from by once since thanks thank hello hi dear team note also and btw plus oh ps";
static PLEASE: Rx = Rx::new(r"\b(?:please|pls|kindly)\b", true);
static SALUTE: Rx = Rx::new(
    r"^\s*(?:hi|hello|hey|dear|greetings)\b[ ,]*([^,\n!:]{0,80})[,!:]?\s*$",
    true,
);
static INCLUDE_ME: Rx = Rx::new(
    r"\b(?:loop(?:ing)?\s+(?:in\s+)?(?:me|myself)\b|loop(?:ing)?\b[^.;]{0,60}\b(?:me|myself)\b(?:\s+in\b)?|keep\s+me\s+(?:posted|informed|in\s+the\s+loop|updated|in\s+mind)|(?:cc|bcc|copy|include|add)\s+me\b)",
    true,
);
static JOINT: Rx = Rx::new(
    r"\b(?:discuss(?:es|ed|ing)?|work(?:s|ed|ing)?|sync(?:s|ed|ing)?|check(?:s|ed|ing)?|align(?:s|ed|ing)?|meet(?:s|ing)?|met|talk(?:s|ed|ing)?|coordinat(?:e|es|ed|ing)|confirm(?:s|ed|ing)?|rais(?:e|es|ed|ing)|follow(?:s|ed|ing)?\s+up|connect(?:s|ed|ing)?|decid(?:e|es|ed|ing)|agree(?:s|d|ing)?|prioriti[sz](?:e|es|ed|ing)|chat(?:s|ted|ting)?|partner(?:s|ed|ing)?|escalat(?:e|es|ed|ing)|brainstorm(?:s|ed|ing)?)\b",
    true,
);
/// QB-2: a collective subject that takes in every participant, followed by an ask or a commitment (`All contributors were asked to ...`,
/// `Both agreed to ...`). `The team ...` is not one: it names the group, not each member.
static COLLECTIVE: Rx = Rx::new(
    r"^\W*(?:both(?:\s+of\s+(?:us|them))?|everyone|everybody|(?:all|each|every)\s+(?:participants?|attendees?|contributors?|members?|team\s+members?))\s+(?:(?:were|was|are|is|have\s+been|has\s+been)\s+)?(?:asked|agreed|expected|required|requested|reminded|committed|will|must|should|needs?\s+to|to)\b",
    true,
);
/// QB-3: an obligation in a record's text (`... must complete ...`).
static OBLIGED: Rx = Rx::new(
    r"\b(?:must|should|needs?\s+to|(?:is|are)\s+required\s+to|(?:were|was|are|is)\s+asked\s+to)\b",
    true,
);
/// Another person addressed by an @-mention. Shared with `direct.rs` (D3F-4, Q1-8: it was `AT_OTHER` there, byte-equal).
pub(crate) static OTHER_AT: Rx = Rx::new(r"(?<![\w.@])@[A-Za-z]", false);
/// The words that name a group of readers (`all`, `team`, `folks`, ...), shared by two readers (debt-pass4 AK-G, DECISIONS AG-1):
/// rule 8's block greeting test [`GROUP`] (here; it adds `both`, `there`, `greetings`) and AK-10's opening-line greeting
/// `closure::GROUP_GREETING` (it adds `managers`, `colleagues`). The extras stay per reader: `Hi there,` and `Hi both,` greet one or
/// two people, which rule 8 lets through but which must not make a message a list announcement.
macro_rules! group_words {
    () => {
        "all|team|teams|everyone|everybody|folks|leaders|guys|y'?all"
    };
}
pub(crate) use group_words;
static GROUP: Rx = Rx::new(
    concat!(r"\b(?:", group_words!(), r"|both|there|greetings)\b"),
    true,
);
static GROUP_MODAL: Rx = Rx::new(
    r"(?:^\W*|[,;:]\s+|\b(?:and|so|but)\s+)(?P<g>[A-Za-z][A-Za-z /&-]{1,40}?)\s+(?:should|must|shall|need\s+to|needs\s+to|have\s+to|has\s+to|are\s+(?:asked|expected|required|requested|encouraged|reminded)\s+to|is\s+(?:asked|expected|required|requested)\s+to)\b",
    true,
);
static GROUP_OWNER: Rx = Rx::new(
    r"(?:(?:all|the|our|your)\s+)?(?:(?:service|engineering|dev|product)\s+)?(?:teams?|owners|everyone|everybody|folks|all)",
    true,
);
static ROLE_LEAD: Rx = Rx::new(r"^\W*(?:all\s+|the\s+|our\s+|your\s+|each\s+|every\s+)?", true);
static ROLE_UNIT: Rx = Rx::new(r"^(?:(?:service|engineering|dev|product|team|project)\s+)", true);
static ROLE_ORG: Rx = Rx::new(r"^(?:[A-Z][\w&.-]*\s+){1,2}", false);
static ROLE_SUBJECT: Rx = Rx::new(
    r"^\W*(?:the\s+|our\s+)?(?P<r>[A-Za-z][A-Za-z -]{1,40}?)\s+(?:will|to|should|must|needs?\s+to|is\s+to|is\s+going\s+to|committed|agreed|plans?\s+to|takes?|owns?)\b",
    true,
);
static VOCATIVE: Rx = Rx::new(r"^\W*([A-Za-z][A-Za-z /&.'-]{0,60}?),\s", false);
static LIST_WORDS: Rx = Rx::new(
    r"\b(?:team|teams|all|list|dl|group|leads|leaders|managers|sdms?|tpms?|partners|org|everyone|staff|members)\b",
    true,
);
static RECIPIENT_FIELD: Rx = Rx::new(r"^\s*(?:>+\s*)*(to|cc)\s*:\s*(.*)$", true);
static ANY_FIELD: Rx = Rx::new(r"^\s*(?:>+\s*)*[A-Za-z][A-Za-z -]{0,20}:", false);
static ISO_TS: Rx = Rx::new(r"^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}(?::\d{2})?", false);
static TICKET_FIELD: Rx = Rx::new(
    r"^(assignee|assigned\s+to|assigned|requester|requested\s+by|reporter)\s*:\s*(.+)$",
    true,
);
static FROM_REQUESTER: Rx = Rx::new(r"\(requester:\s*([^)]+)\)", true);
static LOGIN: Rx = Rx::new(r"[A-Za-z][A-Za-z0-9._-]{1,63}", false);
static LOWER_LOGIN: Rx = Rx::new(r"[a-z][a-z0-9._-]{3,}", false);
static NAMES_SPLIT: Rx = Rx::new(r",|&|/|\band\b", false);
static RECIP_SPLIT: Rx = Rx::new(r"[;\n]|,(?=\s*[^,]*@)|\s{2,}", false);
static LIST_SPLIT: Rx = Rx::new(r"[;\n]|,(?=\s*[^,]*@)", false);
static ANGLE: Rx = Rx::new(r"<[^>]*>", false);
static LOCAL_PART: Rx = Rx::new(r"([A-Za-z0-9._%+-]+)@", false);
static HYPHEN: Rx = Rx::new(r"[-_]", false);
static VERB_SUFFIX: Rx = Rx::new(r"(?:s|ed|ing|ly)$", false);
static CLAUSE_SPLIT: Rx = Rx::new(r"[.;:!?]", false);
static WITH_BEFORE: Rx = Rx::new(
    r"\bwith\s+(?:the\s+|their\s+|his\s+|her\s+|your\s+)?(?:[a-z]+\s+\()?@?$",
    true,
);
static MD_LINK: Rx = Rx::new(r"\[([^\]]*)\]\([^)]*\)", false);

/// An exact prefilter for the case-insensitive patterns below: an ASCII text that contains none of `needles` (lower case) cannot
/// match (every match of such a pattern contains one of them, and for ASCII text `re.I` folds only ASCII letters).
fn ascii_lacks(text: &str, needles: &[&str]) -> bool {
    text.is_ascii() && {
        let low = text.to_ascii_lowercase();
        !needles.iter().any(|n| low.contains(n))
    }
}

fn ne(s: Option<&str>) -> Option<&str> {
    s.filter(|x| !x.is_empty())
}

/// An order without `you` (`Do not onboard ...`, `Review the wiki ...`): rule 6 for an imperative sentence (SJ-7). Not a conditional.
#[must_use]
pub fn imperative(quote: Option<&str>) -> bool {
    let Some(quote) = quote else { return false };
    if CONDITIONAL.get().match_start(&chars(quote)).is_some() {
        return false;
    }
    let Some((text, caps)) = IMPERATIVE.match_at0(quote) else {
        return false;
    };
    match IMPERATIVE.get().named(&text, &caps, "v") {
        None => true,
        Some(verb) => {
            let key = casefold(&verb);
            !NOT_VERB.split(' ').any(|w| w == key) && !VERB_SUFFIX.found(&verb)
        }
    }
}

/// Rule 6: second person or `please` in the quote once the empty formulas are removed; not a conditional and not a permission
/// (`you can ...`) unless it also says please.
#[must_use]
pub fn speaks_to_reader(quote: Option<&str>) -> bool {
    spoken(quote).is_some()
}

/// [`speaks_to_reader`] with the quote once the empty formulas are removed (`FORMULAS.sub`), which the RAS-2 tests read next: the
/// quote is read once (asks-consol AK-3, Q1-19).
fn spoken(quote: Option<&str>) -> Option<String> {
    let quote = quote?;
    if strip(quote).is_empty() {
        return None;
    }
    if ascii_lacks(quote, &["you", "pls", "please", "kindly", "loop", "me"]) {
        return None; // neither SECOND_PERSON nor INCLUDE_ME can match
    }
    let q = FORMULAS.sub(" ", quote);
    let cond = CONDITIONAL.get().match_start(&chars(&q)).is_some();
    if INCLUDE_ME.found(&q) && !cond {
        return Some(q); // `loop me in`: an ask of the reader (AS-5)
    }
    if !SECOND_PERSON.found(&q) || cond {
        return None;
    }
    (PERMISSION.get().match_start(&chars(&q)).is_none() || PLEASE.found(&q)).then_some(q)
}

/// RAS-2: the forms that put a second-person sentence under an obligation or make it a request of the reader: a question to them
/// (`can you ...`, `do you have ...?`), `you` under a modal of obligation, someone wanting / asking / needing them to act, their thing
/// being needed or due, a thing assigned to them. Second person alone (`your move is planned for Q1`, `you'll hear more next year`,
/// `you are done when ...`) informs and asks nothing.
static DIRECTIVE: Rx = Rx::new(
    r"\b(?:can|could|would|will|won[’']t|wouldn[’']t)\s+(?:you|your)\b|\b(?:I|we)(?:[’']d|\s+would)?\s+(?:do\s+|really\s+|also\s+)?(?:need|want|require|expect|request|like)\b|\b(?:do|does|did|have|had|are|were|is)\s+you\b[^.!\n]*\?|\byou(?:[’']ll|[’']d|\s+will|\s+would)?\s+(?:must|should|need\s+to|have\s+to|are\s+(?:asked|expected|required|requested|encouraged|reminded|supposed)\s+to|be\s+(?:asked|expected|required)\s+to)\b|\byou[’']re\s+(?:asked|expected|required|requested|supposed)\s+to\b|\byou\s+(?:are|[’']re)\s+(?:on\s+the\s+hook|responsible|accountable)\b|\b(?:need|needs|want|wants|ask|asks|asking|asked|require|requires|expect|expects|expecting|invite|encourage|remind|urge|like)\s+(?:(?:all|each|both|any|some)\s+(?:of\s+)?)?you\s+to\b|\byour\s+(?:[\w-]+\s+){0,3}(?:is|are)\s+(?:needed|required|requested|due|expected|overdue)\b|\byour\s+(?:[\w-]+\s+){0,3}(?:must|should|needs?\s+to|has\s+to|have\s+to)\b|\b(?:assigned|over)\s+to\s+you\b|\bfor\s+you\s+to\b|\b(?:make|be)\s+sure\s+(?:you|your)\b|\bensure\s+(?:you|your)\b",
    true,
);

/// RAS-2: the quote directs the reader: [`speaks_to_reader`] with a directive form ([`DIRECTIVE`]) or `please`, not only a second
/// person. A permission or an option (`you can get that from X`, `where you can`) is not one.
#[must_use]
pub fn directs_reader(quote: Option<&str>) -> bool {
    spoken(quote).is_some_and(|q| directive_form(&q))
}

/// RAS-2: a directive form of a quote that speaks to the reader (`q`: [`spoken`]'s text).
fn directive_form(q: &str) -> bool {
    INCLUDE_ME.found(q) || PLEASE.found(q) || DIRECTIVE.found(q) || leads_with_verb(q)
}

/// PL-7: base-form verbs that end in `-ing` or `-ly` (everything else ending in `-ing` is read as a participle, in `-ly` as an adverb).
const BASE_VERBS: &str = "ping bring sing ring sting swing cling fling sling spring string wring reply apply supply comply imply multiply rely ally rally tally fly";

/// The words that follow a subject, never an imperative's object (`Field move ...` is a verb, `Field is ...` is not).
const AUX: &str = "is are was were will would has have had can could may might should must shall does do did";

/// RAS-2: the sentence opens with a verb in its base form (`Assess your service now ...`, `Kick off your plan ...`): a capitalised
/// word that is no determiner, pronoun or other [`NOT_VERB`] word, no inflected form (`-ed`, `-ing`, `-ly`, a final `s` that is not
/// `ss`), followed by no auxiliary. Wider than [`imperative`], which also needs a determiner after the verb; used only for a quote
/// that already speaks to the reader.
fn leads_with_verb(q: &str) -> bool {
    let words: Vec<&str> = q
        .split(|c: char| !(c.is_alphanumeric() || c == '\'' || c == '’'))
        .filter(|w| !w.is_empty())
        .take(2)
        .collect();
    let Some(w1) = words.first() else { return false };
    let mut cs = w1.chars();
    let head_ok = cs.next().is_some_and(|c| c.is_ascii_uppercase());
    if !head_ok || w1.chars().count() < 2 || !cs.all(|c| c.is_ascii_lowercase()) {
        return false;
    }
    let low = w1.to_ascii_lowercase();
    // PL-7: a verb whose base form ends in `-ing` or `-ly` (`Ping ...`, `Bring ...`, `Reply ...`, `Apply ...`) is no participle or adverb
    let base = BASE_VERBS.split(' ').any(|w| w == low);
    let inflected = low.ends_with("ed")
        || (low.ends_with("ing") && !base)
        || (low.ends_with("ly") && !base)
        || (low.ends_with('s') && !low.ends_with("ss"));
    let w2 = words.get(1).map(|w| w.to_ascii_lowercase()).unwrap_or_default();
    !inflected
        && !NOT_VERB.split(' ').any(|w| w == low)
        && !["you", "your", "i", "my"].contains(&low.as_str())
        && !AUX.split(' ').any(|w| w == w2)
}

/// PL-7: a lead-in before a sentence's main clause: connectives (`Also,`, `And`, `Oh and`, `Btw`, `PS:`, `Finally,`) and one leading
/// subordinate clause that ends at a comma (`if you already filed one,`, `when you get a chance,`, `once it is merged,`).
static LEAD_IN: Rx = Rx::new(
    r"^\W*(?:(?:also|and|plus|oh\s+and|btw|by\s+the\s+way|ps|p\.s\.|finally|lastly|additionally|separately|one\s+more\s+thing)\b[\s,:;.!-]*)+",
    true,
);
static SUB_CLAUSE: Rx = Rx::new(
    r"^\W*(?:if|when|whenever|once|after|before|as\s+soon\s+as|in\s+case|until)\b[^,;.!?\n]{1,120},\s*",
    true,
);

/// The main clause of a sentence once its lead-in ([`LEAD_IN`], then at most one [`SUB_CLAUSE`]) is cut, when there was one.
fn main_clause(q: &str) -> Option<String> {
    let mut t = chars(q);
    let mut cut = false;
    for rx in [&LEAD_IN, &SUB_CLAUSE] {
        if let Some(m) = rx.get().match_start(&t)
            && m.end() > 0
            && m.end() < t.len()
        {
            t = t[m.end()..].to_vec();
            cut = true;
        }
    }
    cut.then(|| t.into_iter().collect())
}

/// PL-7 (the RAS-2 test of the reader's own rows): the quote directs the reader ([`directs_reader`]); or its main clause after a
/// lead-in opens with a verb in its base form (`Also, if you already filed a PIR, reply with its id.`, `And when you get a chance,
/// send me the doc.`: the lead-in hides the imperative from [`leads_with_verb`], which reads the sentence's first word); or one of its
/// sentences that speaks to the reader is a question (`Checking in to see if you're tracking this as green?`, `you think he'd be open
/// to it?`: a question put to the reader asks for an answer whether or not it inverts `do you`).
/// Test-only (simp-g-fix G-7): the view reads [`informs_only`].
#[cfg(test)]
#[must_use]
pub fn own_row_directs(quote: Option<&str>) -> bool {
    spoken(quote).is_some_and(|q| own_row_form(&q))
}

/// RAS-2 / PL-7 for the reader's own rows: the quote speaks to the reader and does not direct them ([`speaks_to_reader`] and not
/// `own_row_directs`), so it only informs. The quote is read once (asks-consol AK-3, Q1-19: the view read it three times).
#[must_use]
pub fn informs_only(quote: Option<&str>) -> bool {
    spoken(quote).is_some_and(|q| !own_row_form(&q))
}

/// `own_row_directs` on [`spoken`]'s text.
fn own_row_form(q: &str) -> bool {
    if directive_form(q) {
        return true;
    }
    let lead_in = main_clause(q).is_some_and(|m| {
        let mut cs = m.chars();
        let head: String = cs
            .next()
            .map(|c| c.to_uppercase().collect::<String>())
            .unwrap_or_default();
        let m = format!("{head}{}", cs.as_str());
        CONDITIONAL.get().match_start(&chars(&m)).is_none() && leads_with_verb(&m)
    });
    lead_in
        || q.split_inclusive(['.', '!', '?', '\n'])
            .any(|sent| sent.trim_end().ends_with('?') && SECOND_PERSON.found(sent))
}

/// A third-person ask of a group the reader is in (`Service teams should ...`; CF-5). Not a conditional.
#[must_use]
pub fn group_ask(quote: Option<&str>, owner: Option<&Owner>) -> bool {
    let Some(quote) = quote else { return false };
    if ascii_lacks(
        quote,
        &[
            "should",
            "must",
            "shall",
            "need",
            "have",
            "has",
            "asked",
            "expected",
            "required",
            "requested",
            "encouraged",
            "reminded",
        ],
    ) {
        return false; // GROUP_MODAL needs one of its modal verbs
    }
    let t = chars(quote);
    if CONDITIONAL.get().match_start(&t).is_some() {
        return false;
    }
    let re = GROUP_MODAL.get();
    for m in re.find_all(&t) {
        let g = re.named(&t, &m, "g").unwrap_or_default();
        let g = strip(&g);
        if GROUP_OWNER.full(g) || owner.is_some_and(|o| o.holds_role(Some(g))) {
            return true;
        }
    }
    false
}

/// The names a correspondence block greets (`Hi Dana,` -> `Dana`), within its first lines; `Some("")` when it greets nobody by name,
/// `None` when there is no greeting.
#[must_use]
pub fn salutation(block_text: &str) -> Option<String> {
    for line in splitlines(block_text).into_iter().take(6) {
        if let Some((t, m)) = SALUTE.match_at0(line) {
            return Some(strip(&m.text(&t, 1).unwrap_or_default()).to_string());
        }
    }
    None
}

/// The `To:` / `Cc:` values of the leading header block of a document, or `None` when it has neither.
#[must_use]
pub fn header_recipients(text: &str) -> Option<Vec<String>> {
    let mut got = Vec::new();
    let mut seen = false;
    for (i, line) in splitlines(text).into_iter().enumerate() {
        if i >= HEAD_LINES {
            break;
        }
        let Some((t, m)) = HEADER.match_at0(line) else {
            if !strip(line).is_empty() {
                break;
            }
            continue;
        };
        let k = casefold(&m.text(&t, 1).unwrap_or_default());
        if k == "to" || k == "cc" {
            seen = true;
            got.push(m.text(&t, 2).unwrap_or_default());
        }
    }
    seen.then_some(got)
}

/// The workspace owner: an entity id with its registry forms (id, name, aliases) and the roles it holds (policy `poc.owner_roles`).
#[derive(Debug)]
pub struct Owner {
    pub entity_id: String,
    pub forms: Vec<String>,
    pub roles: Vec<String>,
    role: Option<String>,
    keys: HashSet<String>,
    at: Option<String>,
    full: Vec<String>,
    firsts: BTreeSet<String>,
    nrx: Option<String>,
    crx: Option<String>,
    memo: RefCell<HashMap<(char, String), bool>>,
}

fn alt_desc(mut alts: Vec<String>) -> String {
    alts.sort_dyn();
    alts.dedup();
    alts.sort_by_key_dyn(|a| std::cmp::Reverse(plen(a)));
    alts.join("|")
}

impl Owner {
    #[must_use]
    pub fn new(entity_id: &str, forms: &[String], roles: &[String]) -> Self {
        let forms: Vec<String> = forms.iter().filter(|f| !strip(f).is_empty()).cloned().collect();
        let roles: Vec<String> = roles
            .iter()
            .map(|r| strip(r).to_string())
            .filter(|r| !r.is_empty())
            .collect();
        let role = (!roles.is_empty()).then(|| {
            format!(
                r"(?:{})(?:s|es)?",
                alt_desc(roles.iter().map(|r| re_escape(r)).collect())
            )
        });
        let keys = forms.iter().map(|f| casefold(f)).collect();
        let logins: Vec<&String> = forms
            .iter()
            .filter(|f| LOGIN.full(f) && sm_tokens(f).len() == 1)
            .collect();
        let names: Vec<&String> = forms.iter().filter(|f| sm_tokens(f).len() >= 2).collect();
        let mut alts: Vec<String> = logins.iter().map(|x| re_escape(x)).collect();
        alts.extend(names.iter().map(|n| re_escape(n)));
        for n in &names {
            let t = split_ws(n);
            if t.len() == 2 {
                alts.push(re_escape(&format!("{}, {}", t[1], t[0])));
            }
        }
        let at = (!alts.is_empty()).then(|| format!(r"@(?:{})\b", alt_desc(alts)));
        let full: Vec<String> = names.iter().map(|s| (*s).clone()).collect();
        let firsts: BTreeSet<String> = full
            .iter()
            .filter_map(|f| sm_tokens(f).into_iter().next())
            .collect();
        // _name_rx
        let mut nfull: Vec<String> = forms
            .iter()
            .filter(|f| plen(f) >= 4 && (sm_tokens(f).len() >= 2 || LOWER_LOGIN.full(f)))
            .cloned()
            .collect();
        for n in nfull.clone() {
            let t = split_ws(&n);
            if t.len() == 2 && !n.contains(',') {
                nfull.push(format!("{}, {}", t[1], t[0]));
            }
        }
        let nrx = (!nfull.is_empty()).then(|| {
            format!(
                r"(?<![\w])@?(?:{})(?![\w])",
                alt_desc(nfull.iter().map(|f| re_escape(f)).collect())
            )
        });
        let fs: Vec<String> = firsts
            .iter()
            .filter(|f| plen(f) >= 3 && isalpha(f))
            .map(|f| {
                let mut c = f.chars();
                let head: String = c.next().map(|x| x.to_uppercase().collect()).unwrap_or_default();
                re_escape(&format!("{head}{}", c.as_str()))
            })
            .collect();
        let crx = (!fs.is_empty()).then(|| {
            format!(
                r"\b(?i:with)\s+(?:(?i:the|their|his|her|your)\s+)?(?:[a-z]+\s+\()?@?(?:{})\b(?!\s+[A-Z])",
                alt_desc(fs)
            )
        });
        Self {
            entity_id: entity_id.to_string(),
            forms,
            roles,
            role,
            keys,
            at,
            full,
            firsts,
            nrx,
            crx,
            memo: RefCell::new(HashMap::new()),
        }
    }

    fn memo(&self, k: char, s: &str, f: impl FnOnce() -> bool) -> bool {
        let key = (k, s.to_string());
        if let Some(v) = self.memo.borrow().get(&key) {
            return *v;
        }
        let v = f();
        self.memo.borrow_mut().insert(key, v);
        v
    }

    /// Does `surface` name the owner (an id / alias equal after case folding, or the same name by `surface_match`)?
    pub fn names(&self, surface: Option<&str>) -> bool {
        let Some(surface) = surface else { return false };
        if strip(surface).is_empty() {
            return false;
        }
        self.memo('n', surface, || {
            let s = strip(surface);
            self.keys.contains(&casefold(s)) || self.full.iter().any(|f| same_surface(s, f))
        })
    }

    /// Does a greeting / list text name the owner (any part of `A, B and C`)?
    pub fn names_in(&self, text: &str) -> bool {
        self.memo('i', text, || {
            split(NAMES_SPLIT.get(), text)
                .iter()
                .map(|p| strip(p))
                .filter(|p| !p.is_empty())
                .any(|p| {
                    if self.names(Some(p)) {
                        return true;
                    }
                    let t = sm_tokens(p);
                    t.len() == 1 && self.firsts.contains(&t[0])
                })
        })
    }

    /// Does `surface` name a role the owner holds (`the team lead`, `SDMs`, `all managers`)?
    pub fn holds_role(&self, surface: Option<&str>) -> bool {
        let Some(role) = &self.role else { return false };
        let Some(surface) = surface else { return false };
        if strip(surface).is_empty() {
            return false;
        }
        self.memo('r', surface, || {
            let r = rx(role, true);
            let fm = |s: &str| r.fullmatch(&chars(s)).is_some();
            let lead = ROLE_LEAD.sub("", strip(surface));
            let mut s = strip_chars(&lead, " .,:;").to_string();
            if !fm(&s) {
                s = ROLE_UNIT.sub("", &s);
            }
            if !fm(&s) {
                s = ROLE_ORG.sub("", &s); // an organisation's name before the role (`Acme SDMs`, SJ-8)
            }
            fm(&s)
        })
    }

    /// Does the sentence START with a role the owner holds as its subject (`The manager will ...`)?
    pub fn role_subject(&self, quote: Option<&str>) -> bool {
        if self.role.is_none() {
            return false;
        }
        let Some(q) = quote else { return false };
        let Some((t, m)) = ROLE_SUBJECT.match_at0(q) else {
            return false;
        };
        self.holds_role(ROLE_SUBJECT.get().named(&t, &m, "r").as_deref())
    }

    pub fn mentioned(&self, text: Option<&str>) -> bool {
        match (&self.at, text) {
            (Some(a), Some(t)) => rx(a, true).search(&chars(t)).is_some(),
            _ => false,
        }
    }

    /// AP-4: the text routes an item to the owner for an approval, a review or a sign-off (`submit the plan to <Name> for L2
    /// approval`, `for <Name>'s review`, `pending <Name>'s sign-off`): the owner's part is to give it. A first name counts here, as
    /// in an action list a meeting summary writes.
    pub fn routed_to(&self, text: Option<&str>) -> bool {
        let Some(text) = text else { return false };
        if ascii_lacks(
            text,
            &[
                "approv", "review", "sign", "feedback", "input", "decision", "go-ahead",
            ],
        ) {
            return false;
        }
        let mut alts: Vec<String> = self.full.iter().map(|f| re_escape(f)).collect();
        alts.extend(
            self.firsts
                .iter()
                .filter(|f| plen(f) >= 3 && isalpha(f))
                .map(|f| re_escape(f)),
        );
        alts.extend(
            self.forms
                .iter()
                .filter(|f| LOGIN.full(f) && sm_tokens(f).len() == 1)
                .map(|f| re_escape(f)),
        );
        if alts.is_empty() {
            return false;
        }
        let who = alt_desc(alts);
        let noun = r"(?:(?:his|her|their|an?|the)\s+)?(?:[A-Z]\d\s+|final\s+|formal\s+)?(?:approval|review|sign[- ]?off|feedback|input|decision|go-ahead)\b";
        let pat = format!(
            r"\b(?:to|for|with)\s+@?(?:{who})\b\s+for\s+{noun}|\bfor\s+@?(?:{who})[’']s\s+{noun}|\b(?:pending|awaiting|needs?|requires?|requiring)\s+@?(?:{who})(?:[’']s)?\s+{noun}"
        );
        rx(&pat, true).search(&chars(text)).is_some()
    }

    /// Does the text name the owner by a full name, `Last, First` or login (not a first name alone)?
    pub fn named_in(&self, text: Option<&str>) -> bool {
        match (&self.nrx, text) {
            (Some(a), Some(t)) => rx(a, true).search(&chars(t)).is_some(),
            _ => false,
        }
    }

    /// Is the owner the counterpart of the action, the person it is done WITH (`discuss X with Dana`; SJ-9)?
    pub fn counterpart_in(&self, text: Option<&str>) -> bool {
        let Some(text) = text else { return false };
        if ascii_lacks(text, &["with"]) {
            return false; // both ways in need a `with` before the owner
        }
        let t = chars(text);
        let mut at: Vec<usize> = Vec::new();
        if let Some(c) = &self.crx {
            at.extend(rx(c, false).find_all(&t).iter().map(tks_dates::pyre::Caps::start));
        }
        if let Some(n) = &self.nrx {
            for m in rx(n, true).find_all(&t) {
                let lo = m.start().saturating_sub(40);
                let win: String = t[lo..m.start()].iter().collect();
                if let Some(w) = WITH_BEFORE.get().search(&chars(&win)) {
                    at.push(lo + w.start());
                }
            }
        }
        for pos in at {
            let head: String = t[..pos].iter().collect();
            let parts = split(CLAUSE_SPLIT.get(), &head);
            let last = parts.last().map_or("", String::as_str);
            let words = split_ws(last);
            let tail = &words[words.len().saturating_sub(10)..];
            if JOINT.found(&tail.join(" ")) {
                return true;
            }
        }
        false
    }

    pub fn in_recipients(&self, values: &[String]) -> bool {
        let k = values.join("\u{0}\u{1}");
        self.memo('c', &k, || self.in_recipients_(values))
    }

    fn in_recipients_(&self, values: &[String]) -> bool {
        for v in values {
            for part in split(RECIP_SPLIT.get(), v) {
                let p0 = ANGLE.sub(" ", &part);
                let p = strip_chars(strip(&p0), "\"");
                if p.is_empty() {
                    continue;
                }
                let local = if p.contains('@') && !p.contains(' ') {
                    p.split('@').next().unwrap_or("")
                } else {
                    p
                };
                if self.names(Some(p))
                    || self.names(Some(local))
                    || self
                        .at
                        .as_ref()
                        .is_some_and(|a| rx(a, true).search(&chars(&format!("@{p}"))).is_some())
                {
                    return true;
                }
            }
            let cv = casefold(v);
            if self
                .forms
                .iter()
                .any(|f| plen(f) >= 4 && cv.contains(&casefold(f)))
            {
                return true;
            }
        }
        false
    }
}

/// Does a `To:` / `Cc:` value hold a distribution list rather than only persons?
#[must_use]
pub fn is_list_address(value: &str) -> bool {
    for part in split(LIST_SPLIT.get(), value) {
        let p0 = ANGLE.sub(" ", &part);
        let p = strip_chars(strip(&p0), "\"");
        if p.is_empty() {
            continue;
        }
        if LIST_WORDS.found(p) {
            return true;
        }
        let t = chars(&part);
        if let Some(m) = LOCAL_PART.get().search(&t)
            && HYPHEN.found(&m.text(&t, 1).unwrap_or_default())
        {
            return true;
        }
    }
    false
}

/// What a correspondence block says about who it speaks to (`_context_lookup` of the reference).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BlockCtx {
    pub greeting: Option<String>,
    pub recipients: Option<Vec<String>>,
    pub replying_to: Option<String>,
    pub quoted: bool,
}

/// The person fields of a ticket document (SJ-10).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TicketFields {
    pub assignee: Option<String>,
    pub requester: Option<String>,
    pub greeting: Option<String>,
}

/// A lookup of the block context of a quote.
pub type ContextFn<'a> = &'a dyn Fn(&str) -> Option<BlockCtx>;
/// A lookup of the section label of a quote.
pub type SectionFn<'a> = &'a dyn Fn(&str) -> Option<String>;

/// What `addressee_of` knows about a row's document. The lookups are computed on first use by the caller.
#[derive(Default)]
pub struct DocInfo<'a> {
    pub source_type: Option<String>,
    pub recipients: Option<Vec<String>>,
    pub context_of: Option<ContextFn<'a>>,
    pub mentions_owner: Option<&'a dyn Fn() -> bool>,
    pub section_of: Option<SectionFn<'a>>,
    pub ticket_fields: Option<TicketFields>,
    pub ticket_to_owner: bool,
    /// OA-4: is the message holding a quote spoken to the reader ([`crate::direct::direct_to_reader`])?
    pub spoken_to_reader: Option<&'a dyn Fn(&str) -> bool>,
}

impl std::fmt::Debug for DocInfo<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DocInfo")
            .field("source_type", &self.source_type)
            .field("recipients", &self.recipients)
            .field("ticket_fields", &self.ticket_fields)
            .field("ticket_to_owner", &self.ticket_to_owner)
            .finish_non_exhaustive()
    }
}

/// The `To:` / `Cc:` values written in a correspondence block's own header, or `None`. `text` as code points.
#[must_use]
pub fn block_recipients(text: &[char], b: &Block) -> Option<Vec<String>> {
    let head: Vec<String> = b.header.split(" | ").map(str::to_string).collect();
    let hlen = head.len();
    let body: String = text[b.body_start.min(text.len())..b.end.min(text.len())]
        .iter()
        .collect();
    let mut lines = head;
    lines.extend(body.split('\n').take(12).map(str::to_string));
    let mut got = Vec::new();
    let mut started = false;
    for (k, ln) in lines.iter().enumerate() {
        if let Some((t, m)) = RECIPIENT_FIELD.match_at0(ln) {
            got.push(m.text(&t, 2).unwrap_or_default());
            started = true;
            continue;
        }
        if strip(ln).is_empty() || ANY_FIELD.get().match_start(&chars(ln)).is_some() {
            continue;
        }
        if k >= hlen && (started || !strip(ln).is_empty()) {
            break;
        }
    }
    (!got.is_empty()).then_some(got)
}

/// The author of the message `blocks[bi]` answers: the latest earlier top-level message by another author, or `None`.
#[must_use]
pub fn replying_to(blocks: &[Block], bi: usize) -> Option<String> {
    let key = |x: &Block| -> Option<String> {
        let ts = strip(x.timestamp.as_deref().unwrap_or(""));
        ISO_TS
            .get()
            .match_start(&chars(ts))
            .is_some()
            .then(|| cslice(ts, 0, 19))
    };
    let b = &blocks[bi];
    let me = key(b)?;
    if b.quoted || b.parent.is_some() {
        return None;
    }
    let mut best: Option<(String, usize)> = None;
    for (i, x) in blocks.iter().enumerate() {
        if i == bi
            || x.quoted
            || x.parent.is_some()
            || ne(x.author.as_deref()).is_none()
            || x.author == b.author
        {
            continue;
        }
        if let Some(k) = key(x)
            && k < me
            && best.as_ref().is_none_or(|(bk, _)| k > *bk)
        {
            best = Some((k, i));
        }
    }
    let x = &blocks[best?.1];
    let a = ne(x.author.as_deref())?;
    if x.author_kind != "person" || !(a.contains(',') || split_ws(a).len() >= 2) {
        return None; // a bot or a bare word: nobody to be spoken to
    }
    Some(a.to_string())
}

/// `_context_lookup(path)(quote)`: the block context of a quote in a document `body` (also as code points, `text`) with its blocks.
#[must_use]
pub fn context_of(text: &[char], body: &str, blocks: &[Block], quote: &str) -> Option<BlockCtx> {
    if strip(quote).is_empty() || blocks.is_empty() {
        return None;
    }
    let raw_at = crate::locate::locate(body, quote, crate::locate::Policy::BodyFirst)?.at(body);
    let b = tks_chunker::correspondence::block_at(blocks, raw_at, None)?;
    let bi = blocks.iter().position(|x| std::ptr::eq(x, b))?;
    let body: String = text[b.body_start.min(text.len())..b.end.min(text.len())]
        .iter()
        .collect();
    Some(BlockCtx {
        greeting: salutation(&body),
        recipients: block_recipients(text, b),
        replying_to: replying_to(blocks, bi),
        quoted: b.quoted,
    })
}

/// `str.find` over code points.
#[must_use]
pub fn find_chars(hay: &[char], needle: &[char]) -> Option<usize> {
    if needle.is_empty() {
        return Some(0);
    }
    if needle.len() > hay.len() {
        return None;
    }
    (0..=hay.len() - needle.len()).find(|&i| hay[i..i + needle.len()] == *needle)
}

/// `_mentions_lookup`: does the document name the owner anywhere (a participant list, a mention, a login)?
#[must_use]
pub fn mentions_owner(text: &str, owner: Option<&Owner>) -> bool {
    let forms: Vec<String> = owner.map_or_else(Vec::new, |o| {
        o.forms
            .iter()
            .filter(|x| plen(x) >= 4)
            .map(|x| re_escape(x))
            .collect()
    });
    if forms.is_empty() {
        return false;
    }
    let t = chars(text);
    if rx(&format!(r"(?<![\w@])(?:{})(?![\w])", forms.join("|")), true)
        .search(&t)
        .is_some()
    {
        return true;
    }
    // QB-4: a participant table flattened to text runs its cells together (`<full name><login><role>`): the owner's full name followed
    // at once by their login names them too (the cell before runs into the name as well, so no boundary is asked for)
    let Some(o) = owner else { return false };
    let names: Vec<String> = o
        .forms
        .iter()
        .filter(|f| sm_tokens(f).len() >= 2)
        .map(|x| re_escape(x))
        .collect();
    let logins: Vec<String> = o
        .forms
        .iter()
        .filter(|f| LOGIN.full(f) && sm_tokens(f).len() == 1 && plen(f) >= 4)
        .map(|x| re_escape(x))
        .collect();
    !names.is_empty()
        && !logins.is_empty()
        && rx(&format!(r"(?:{})(?:{})", names.join("|"), logins.join("|")), true)
            .search(&t)
            .is_some()
}

/// The person fields of a ticket document (SJ-10): `Assignee:` / `Requester:` header lines, the `(requester: X)` of `From:`, and
/// the greeting that opens the body.
#[must_use]
pub fn ticket_fields(head: &str) -> TicketFields {
    let mut out = TicketFields::default();
    let lines = splitlines(head);
    let mut body_from = None;
    for (i, ln) in lines.iter().enumerate() {
        if strip(ln).is_empty() {
            body_from = Some(i + 1);
            break;
        }
        if let Some((t, m)) = TICKET_FIELD.match_at0(strip(ln)) {
            let k = m.text(&t, 1).unwrap_or_default().to_lowercase();
            let v = strip(&m.text(&t, 2).unwrap_or_default()).to_string();
            let slot = if k.starts_with("assign") {
                &mut out.assignee
            } else {
                &mut out.requester
            };
            if slot.is_none() {
                *slot = Some(v);
            }
        }
        if ln.to_lowercase().starts_with("from:") {
            let t = chars(ln);
            if let Some(r) = FROM_REQUESTER.get().search(&t)
                && out.requester.is_none()
            {
                out.requester = Some(strip(&r.text(&t, 1).unwrap_or_default()).to_string());
            }
        }
    }
    if let Some(bf) = body_from {
        for ln in lines.iter().skip(bf).take(4) {
            let g = salutation(&MD_LINK.sub(r"\1", ln).replace('@', " "));
            if g.is_some() {
                out.greeting = g;
                break;
            }
        }
    }
    out
}

/// Is a ticket the reader's: assigned to them, or its body greets them by name?
#[must_use]
pub fn ticket_to(fields: &TicketFields, owner: Option<&Owner>) -> bool {
    let Some(owner) = owner else { return false };
    if let Some(a) = ne(fields.assignee.as_deref()) {
        return owner.in_recipients(&[a.to_string()]);
    }
    ne(fields.greeting.as_deref()).is_some_and(|g| owner.names_in(g))
}

fn field<'a>(row: &'a Value, k: &str) -> Option<&'a str> {
    row.get(k).and_then(Value::as_str)
}

/// The addressee of one commitment row (rules 1-10 of the reference's module docstring).
#[must_use]
#[allow(clippy::too_many_lines)]
pub fn addressee_of(row: &Value, doc: &DocInfo<'_>, owner: Option<&Owner>) -> Option<String> {
    let owner = owner?;
    if !field(row, "kind").is_some_and(|k| ASK_KINDS.contains(&k)) {
        return None;
    }
    let me = Some(owner.entity_id.clone());
    let quote = field(row, "quote").unwrap_or("");
    let qc = chars(quote);
    let voc = VOCATIVE.get().match_start(&qc).and_then(|m| m.text(&qc, 1));
    let direct = owner.mentioned(Some(quote)) || voc.as_deref().is_some_and(|v| owner.names_in(v));
    let oe0 = ne(field(row, "owner_entity_id"));
    let os0 = ne(field(row, "owner_surface"));
    let stated_by = field(row, "stated_by");
    let role = (oe0.is_none()
        && owner.holds_role(os0)
        && (directs_reader(Some(quote)) || owner.role_subject(Some(quote))))
        || (oe0.is_none() && os0.is_none() && owner.role_subject(Some(quote)))
        || voc.as_deref().is_some_and(|v| owner.holds_role(Some(v)));
    let mail = is_mail(doc.source_type.as_deref());
    if role && !owner.names(stated_by) && (mail || doc.mentions_owner.is_some_and(|f| f())) {
        return me; // an ask of a role the reader holds
    }
    if owner.names(stated_by) {
        return None;
    }
    if oe0.is_some_and(|e| e != owner.entity_id) || os0.is_some_and(|o| !owner.names(Some(o))) {
        if owner.counterpart_in(Some(quote)) {
            return me; // SJ-9: someone else's action that needs the reader
        }
        if crate::direct::consent_question(quote)
            && crate::chat::is_chat(doc.source_type.as_deref())
            && doc.spoken_to_reader.is_some_and(|f| f(quote))
        {
            return me; // OA-4: a question to the reader asking their consent (`Can I set up some time with you?`)
        }
    } else if oe0.is_none() && os0.is_none() && owner.named_in(Some(quote)) {
        return me; // SJ-9: an action row that names the reader and nobody else
    }
    if oe0.is_none()
        && os0.is_none()
        && !mail
        && doc.mentions_owner.is_some_and(|f| f())
        && COLLECTIVE.get().match_start(&qc).is_some()
    {
        return me; // QB-2: an ask or commitment of every participant of a meeting the reader took part in
    }
    if oe0.is_none_or(|e| e != owner.entity_id) && !direct {
        // QB-3: the record's text puts the reader among the people under an obligation (before its modal: `A's reports (B, C, the
        // reader) must complete ...`), though its quote does not name them
        if let Some(text) = field(row, "text") {
            let t = chars(text);
            if let Some(m) = OBLIGED.get().search(&t) {
                let before: String = t[..m.start()].iter().collect();
                if owner.named_in(Some(&before)) {
                    return me;
                }
            }
        }
    }
    let tf = doc.ticket_fields.clone().unwrap_or_default();
    if doc.ticket_to_owner
        && oe0.is_none()
        && os0.is_none()
        && !ne(tf.requester.as_deref()).is_some_and(|r| owner.in_recipients(&[r.to_string()]))
    {
        return me; // SJ-10
    }
    if oe0.is_none_or(|e| e != owner.entity_id) && !owner.names(os0) && owner.routed_to(Some(quote)) {
        return me; // AP-4: the source's words route an item to the reader for an approval, a review or a sign-off
    }
    if !direct && !mail {
        return None;
    }
    if let Some(rec) = &doc.recipients
        && !direct
        && !owner.in_recipients(rec)
        && !rec.iter().any(|v| is_list_address(v))
    {
        return None; // rule 5
    }
    let grp = group_ask(Some(quote), Some(owner))
        || (os0.is_some() && oe0.is_none() && group_ask(field(row, "text"), Some(owner)));
    if !direct && !directs_reader(Some(quote)) && !grp && !imperative(Some(quote)) {
        let lead = doc.section_of.and_then(|f| f(quote));
        if !lead
            .as_deref()
            .is_some_and(|l| !l.is_empty() && speaks_to_reader(Some(l)))
        {
            return None; // rule 6
        }
    }
    let ctx = doc.context_of.and_then(|f| f(quote)).unwrap_or_default();
    if !direct {
        let greet = ne(ctx.greeting.as_deref());
        if let Some(g) = greet
            && !GROUP.found(g)
            && !owner.names_in(g)
        {
            return None; // rule 8
        }
        if OTHER_AT.found(quote) {
            return None; // rule 7: it @-mentions other people
        }
        if let Some(brec) = &ctx.recipients
            && !brec.is_empty()
            && !owner.in_recipients(brec)
            && !brec.iter().any(|v| is_list_address(v))
        {
            return None; // rule 9
        }
        if greet.is_none()
            && let Some(prev) = ne(ctx.replying_to.as_deref())
            && !owner.names(Some(prev))
            && !GROUP.found(&FORMULAS.sub(" ", quote))
        {
            return None; // rule 10
        }
    }
    let (oe, osurf) = (oe0, os0);
    if oe == Some(owner.entity_id.as_str()) || owner.names(osurf) {
        return me;
    }
    let grp_or_role = |x: &str| GROUP_OWNER.full(strip(x)) || owner.holds_role(Some(x));
    if !direct
        && voc
            .as_deref()
            .is_some_and(|v| GROUP_OWNER.full(strip(v)) || owner.holds_role(Some(v)))
    {
        return me;
    }
    if grp && osurf.is_none_or(grp_or_role) {
        return me;
    }
    if let Some(o) = osurf
        && oe.is_none()
        && grp_or_role(o)
    {
        return me;
    }
    if let (Some(o), Some(sb)) = (osurf, ne(stated_by))
        && same_surface(o, sb)
        && PLEASE.found(quote)
    {
        return me;
    }
    if oe.is_some() || osurf.is_some() {
        let parts = osurf.and_then(|o| composite_parts(o, None));
        let hit = parts
            .as_ref()
            .is_some_and(|ps| ps.iter().any(|p| owner.names(Some(p)) || owner.names_in(p)));
        if !hit {
            return None; // rule 7
        }
    }
    me
}

#[cfg(test)]
pub(crate) fn constants() -> Vec<&'static Rx> {
    vec![
        &SECOND_PERSON,
        &FORMULAS,
        &HEADER,
        &CONDITIONAL,
        &LEAD_IN,
        &SUB_CLAUSE,
        &PERMISSION,
        &DIRECTIVE,
        &IMPERATIVE,
        &PLEASE,
        &SALUTE,
        &INCLUDE_ME,
        &JOINT,
        &OTHER_AT,
        &COLLECTIVE,
        &OBLIGED,
        &GROUP,
        &GROUP_MODAL,
        &GROUP_OWNER,
        &ROLE_LEAD,
        &ROLE_UNIT,
        &ROLE_ORG,
        &ROLE_SUBJECT,
        &VOCATIVE,
        &LIST_WORDS,
        &RECIPIENT_FIELD,
        &ANY_FIELD,
        &ISO_TS,
        &TICKET_FIELD,
        &FROM_REQUESTER,
        &LOGIN,
        &LOWER_LOGIN,
        &NAMES_SPLIT,
        &RECIP_SPLIT,
        &LIST_SPLIT,
        &ANGLE,
        &LOCAL_PART,
        &HYPHEN,
        &VERB_SUFFIX,
        &CLAUSE_SPLIT,
        &WITH_BEFORE,
        &MD_LINK,
    ]
}

#[cfg(test)]
pub(crate) fn joint_pattern() -> &'static str {
    JOINT.pattern
}
