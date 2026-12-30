//! Chat and meeting promises (decisions AC-6..AC-8), pure rules: a promise whose time is a short-horizon phrase (`in a few min`,
//! `tomorrow morning`, `after standup`; the grammar is `tks_dates::horizon`) made in a chat or a meeting has a window of about a day;
//! once it has passed by more than [`LAPSE_GRACE_DAYS`] without a later sign that the work is still open, the promise has lapsed
//! (AC-6). A suggestion or proposal of another person (`X suggests ...`, `it might be good to ...`, `we could ...`) is no ask of the
//! reader unless it directs them (AC-7). [`crate::evidence`] reads the store; [`crate::my_asks`] applies the answers.

use serde_json::{Value, json};
use tks_dates::horizon::{Horizon, short_horizon};

use crate::py::Rx;

/// AC-6: a short-horizon window that ended more than this many days before `as_of` has lapsed.
pub const LAPSE_GRACE_DAYS: i64 = 3;

/// The `Source:` types of a chat document (one document per channel and day; WP3-5: `tks_textnorm::kind`).
pub use tks_textnorm::kind::CHAT_SOURCES;

/// Is the source type a chat (`Source: slack`, ...)?
#[must_use]
pub fn is_chat(source_type: Option<&str>) -> bool {
    tks_textnorm::kind::source_kind(source_type) == Some(tks_textnorm::kind::SourceKind::Chat)
}

/// Is the source type a meeting record (`Source: meeting-summary`, `meeting notes`, ...)?
#[must_use]
pub fn is_meeting(source_type: Option<&str>) -> bool {
    tks_textnorm::kind::source_kind(source_type) == Some(tks_textnorm::kind::SourceKind::Meeting)
}

/// The kind of conversation a document records, for AC-6: `chat`, `meeting` or `None` (mail, ticket, design document, ...).
#[must_use]
pub fn conversation_kind(source_type: Option<&str>) -> Option<&'static str> {
    if is_chat(source_type) {
        Some("chat")
    } else if is_meeting(source_type) {
        Some("meeting")
    } else {
        None
    }
}

/// AC-6: the window of a promise whose due date came from `phrase`: the short-horizon form and the day the window ends (the due's last
/// day when the phrase resolved to one, else the day it was said plus the form's days). `None` for a phrase that is not short-horizon.
#[must_use]
pub fn window(
    phrase: Option<&str>,
    due: Option<&str>,
    due_end: Option<&str>,
    said: &str,
) -> Option<(Horizon, String)> {
    let h = short_horizon(phrase?)?;
    let end = due_end
        .filter(|x| !x.is_empty())
        .or(due.filter(|x| !x.is_empty()))
        .map(|d| crate::py::cslice(d, 0, 10));
    let end = if let Some(e) = end {
        e
    } else {
        let d = crate::my_asks::day_number(&crate::py::cslice(said, 0, 10))?;
        iso_of(d + h.days)?
    };
    Some((h, end))
}

/// The ISO day of a [`crate::my_asks::day_number`].
#[must_use]
pub fn iso_of(day: i64) -> Option<String> {
    let era = day.div_euclid(146_097);
    let doe = day - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let dd = doy - (153 * mp + 2) / 5 + 1;
    let mm = if mp < 10 { mp + 3 } else { mp - 9 };
    let yy = yoe + era * 400 + i64::from(mm <= 2);
    (1..=9999)
        .contains(&yy)
        .then(|| format!("{yy:04}-{mm:02}-{dd:02}"))
}

/// ax3 LP-1: the short-horizon phrase a record's quote states for its due, when the extractor left `due_raw` empty: the longest run
/// of the quote's words (at most 8) that is a short-horizon phrase ([`short_horizon`]). When the extractor resolved a due, the
/// phrase's window counted from the day it was said must end on that due's day (`I'll hop on in a few min`, said and due on one day:
/// `in a few min`); with no due at all only a duration or a return qualifies (`in a few min`, `in an hour`, `when I get home`),
/// never a day part, an event or `now` (`tomorrow`, `after lunch`), which a due-less record also uses for a plan, small talk or work
/// in progress (CO-1 and A6b-6 read those).
/// `None` when no run qualifies (a due from another sentence, a date written out): AC-6 then has no phrase, as before.
#[must_use]
pub fn horizon_in(quote: &str, said: &str, due: Option<&str>) -> Option<String> {
    let said = crate::my_asks::day_number(&crate::py::cslice(said, 0, 10))?;
    let due = match due {
        Some(d) => Some(crate::my_asks::day_number(&crate::py::cslice(d, 0, 10))?),
        None => None,
    };
    let fits = |h: Horizon| match due {
        Some(d) => said + h.days == d,
        None => matches!(
            h.class,
            tks_dates::horizon::HorizonClass::Duration | tks_dates::horizon::HorizonClass::Return
        ),
    };
    let words: Vec<&str> = quote.split_whitespace().collect();
    for n in (1..=words.len().min(8)).rev() {
        for s in 0..=words.len() - n {
            let phrase = words[s..s + n].join(" ");
            if short_horizon(&phrase).is_some_and(fits) {
                return Some(phrase);
            }
        }
    }
    None
}

/// AC-6: does a promise of this form lapse in this kind of conversation? In a chat every short-horizon form does: the promiser said the
/// time. In a meeting record a day part (`Today`, `Tomorrow`) is the due cell of an action list the meeting assigned, a deadline that
/// stays overdue (measured: the full-review holdout judges those open asks); the spoken forms (`in a few minutes`, `right after this
/// meeting`, `when I get back`) lapse there too.
#[must_use]
pub fn lapses_in(kind: &str, h: Horizon) -> bool {
    kind == "chat" || h.class != tks_dates::horizon::HorizonClass::DayPart
}

/// AC-6: has the window ended more than [`LAPSE_GRACE_DAYS`] before `as_of` (day numbers)?
#[must_use]
pub fn lapsed(window_end: &str, as_of: i64) -> bool {
    crate::my_asks::day_number(window_end).is_some_and(|e| as_of - e > LAPSE_GRACE_DAYS)
}

/// The provenance of a lapse (`lapsed` on the ask).
#[must_use]
pub fn lapse_provenance(h: Horizon, phrase: &str, end: &str, kind: &str, doc: &str, rec: &str) -> Value {
    json!({"basis": crate::basis::SHORT_HORIZON, "phrase": phrase, "form": h.class.name(), "window_end": end, "grace_days": LAPSE_GRACE_DAYS,
           "source": kind, "doc_id": doc, "rec_id": rec, "derived": true})
}

/// AC-7: the record's text reports another person's suggestion (`<Name> suggests|proposes|recommends ...`); the group holds the subject.
static SUGGEST_FRAME: Rx = Rx::new(
    r"^\W*(?P<who>(?:[A-Z][\w'.-]*,?\s+){1,4}?)(?:also\s+|then\s+)?(?:suggests?|suggested|proposes?|proposed|recommends?|recommended|floats?|floated|advises?|advised|offers?\s+the\s+idea)\b",
    false,
);

/// AC-7: the source's words propose rather than ask (`I'd suggest`, `it might be good to`, `we could`, `how about`, `one option is`).
static SUGGEST_QUOTE: Rx = Rx::new(
    r"\bI(?:[’']d|\s+would)?\s+(?:suggest|propose|recommend)\b|\bmy\s+(?:suggestion|proposal|recommendation)\b|\bit\s+(?:might|may|would|could)\s+(?:be\s+)?(?:good|worth|better|nice|helpful|useful|wise|smart)\b|\bmight\s+be\s+worth\b|\bwe\s+(?:could|might)\s+(?:also\s+)?(?!not\b)\w+|\b(?:maybe|perhaps)\s+we\s+(?:should|could|can)\b|\bhow\s+about\b|\bwhat\s+if\s+we\b|\bwhy\s+don[’']?t\s+we\b|\b(?:one|another)\s+option\s+(?:is|would\s+be|could\s+be)\b|\ban?\s+(?:option|idea)\s+(?:is|would\s+be|could\s+be)\s+to\b|\bworth\s+considering\b",
    true,
);

/// AC-7: who the text's suggestion frame names (`<Name> suggests ...` -> `Name`), if any.
#[must_use]
pub fn suggester(text: &str) -> Option<String> {
    let t = crate::py::chars(text);
    let re = SUGGEST_FRAME.get();
    let m = re.search(&t)?;
    let who = re.named(&t, &m, "who")?;
    let who = who.trim().trim_end_matches(',').trim().to_string();
    (!who.is_empty()).then_some(who)
}

/// AC-7: the source's words are a proposal (no request, no commitment).
#[must_use]
pub fn proposes(quote: &str) -> bool {
    SUGGEST_QUOTE.found(quote)
}

/// AC-8: a reminder or bump of a request (`just a reminder`, `friendly ping`, `bumping this`): the request again, no answer to it.
static REMINDER: Rx = Rx::new(
    r"\b(?:reminder|remind(?:ing)?|bump(?:ing)?|re-?ping(?:ing)?|friendly\s+ping|don[’']?t\s+forget|gentle\s+nudge|nudging)\b",
    true,
);

/// AC-8: the speaker still has it ahead (`I'll`, `will`, `going to`, `when I've fixed`, `once I`, `I owe you`, `not yet`, `still need
/// to`): the promise restated, which says the work is still open.
static AHEAD: Rx = Rx::new(
    r"\b(?:will|shall|going\s+to|gonna|plan(?:s|ning)?\s+to|need\s+to|have\s+to|still\s+(?:need|have|got)|owe|when\s+I(?:[’']ve|\s+have)?|once\s+I|as\s+soon\s+as\s+I|not\s+yet|haven[’']?t|hasn[’']?t|yet\s+to)\b|\b(?:I|we|you)[’']ll\b|\bill\s+(?:let|get|do|send|look|have|be|check|fix|follow|update|take)\b",
    true,
);

/// AC-8: what a later sentence of the reader about the same item says: `reminder` (the request again), `restated` (still ahead),
/// `done` (a finished clause), else `answered`.
#[must_use]
pub fn followup_state(sentence: &str) -> &'static str {
    if REMINDER.found(sentence) || crate::chase::chases(sentence) {
        "reminder"
    } else if AHEAD.found(sentence) {
        "restated"
    } else if crate::closure::says_completed(sentence) {
        "done"
    } else {
        "answered"
    }
}

/// The sentences of a message (split at `.`, `!`, `?`, `;` before a space or at a line end, and at blank lines).
#[must_use]
pub fn sentences(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    for line in text.lines() {
        let mut cur = String::new();
        let cs: Vec<char> = line.chars().collect();
        for (i, c) in cs.iter().enumerate() {
            cur.push(*c);
            if matches!(c, '.' | '!' | '?' | ';') && cs.get(i + 1).is_none_or(|n| n.is_whitespace()) {
                if !cur.trim().is_empty() {
                    out.push(cur.trim().to_string());
                }
                cur.clear();
            }
        }
        if !cur.trim().is_empty() {
            out.push(cur.trim().to_string());
        }
    }
    out
}

/// AC-8: a promise to be present at a meeting or call, or to have one (`attend the X review`, `join the call`, `hop on`, `have a sync`).
static ATTEND: Rx = Rx::new(
    r"\b(?:attend(?:s|ing)?|join(?:s|ing)?|hop(?:s|ping)?\s+on(?:to)?|dial(?:s|ing)?\s+in(?:to)?|sit(?:s|ting)?\s+in\s+on|present(?:s|ing)?\s+at|be\s+(?:at|in|on)\s+(?:the|this|that|our)\b|ha(?:ve|s|ving)\s+(?:a|an|the|our)\s+(?:quick\s+|short\s+)?(?:sync|call|chat|meeting|follow[\s-]?up|1:1|talk|review|discussion))\b",
    true,
);

/// APP-1: the text takes part in a meeting by its attendance verbs alone (`attend`, `join`, `hop on`, `have a call`, ...), without
/// [`attends`]'s conversational cues (`reach out`, `discuss`, `get in touch`, which are tasks).
#[must_use]
pub fn attend_words(text: &str) -> bool {
    ATTEND.found(text)
}

/// AC-8: the promise is to take part in a meeting, call or conversation.
#[must_use]
pub fn attends(text: &str) -> bool {
    ATTEND.found(text) || crate::closure::conversational(text)
}

/// The words of a meeting promise that name no meeting at all (`call`, `meeting`, `sync`, ...): a meeting held is matched on the
/// other item words.
pub const MEETING_NOUNS: &str = "meet meeting meetings call calls sync syncs chat chats talk talks attend attending join joining hop dial session discussion discuss follow followup up quick short time today tomorrow morning afternoon evening tonight minute minutes hour hours";

/// A line that starts the quoted history of an earlier mail (`From: ...`, `On ... wrote:`, `-----Original Message-----`).
static QUOTE_HEAD: Rx = Rx::new(
    r"^\s*(?:from:\s|-{2,}\s*original\s+message|on\s.{0,120}\swrote:\s*$|_{5,})",
    true,
);

/// The message's own words: without `>` lines and without the quoted history of an earlier mail below it. debt7-fix OWN-1: the one
/// reader of a message's own words (SID-2, XC-3, XC-2, XD-1, AC-8, AR-3; it was `sid::own_part` beside XD-1's `crossdoc::own_lines`).
#[must_use]
pub fn own_part(message: &str) -> String {
    let mut out = Vec::new();
    for l in message.lines() {
        if QUOTE_HEAD.found(l) {
            break;
        }
        if !l.trim_start().starts_with('>') {
            out.push(l);
        }
    }
    out.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn iso_of_inverts_day_number() {
        for d in ["2029-01-01", "2030-02-28", "2031-12-31", "2028-02-29"] {
            assert_eq!(iso_of(crate::my_asks::day_number(d).unwrap()).as_deref(), Some(d));
        }
    }

    #[test]
    fn window_uses_the_due_or_the_day_said() {
        let (h, e) = window(Some("in a few min"), None, None, "2030-04-02").unwrap();
        assert_eq!((h.days, e.as_str()), (0, "2030-04-02"));
        let (_, e) = window(Some("tomorrow morning"), None, None, "2030-04-02").unwrap();
        assert_eq!(e, "2030-04-03");
        let (_, e) = window(Some("tomorrow"), Some("2030-04-03"), None, "2030-04-02").unwrap();
        assert_eq!(e, "2030-04-03");
        assert!(window(Some("next week"), Some("2030-04-08"), None, "2030-04-02").is_none());
        assert!(window(None, Some("2030-04-08"), None, "2030-04-02").is_none());
    }

    #[test]
    fn followup_states() {
        assert_eq!(
            followup_state("Just a reminder to add your notes before noon"),
            "reminder"
        );
        assert_eq!(
            followup_state("ill let you know when ive fixed the paging bug"),
            "restated"
        );
        assert_eq!(followup_state("I owe you the deeper analysis"), "restated");
        assert_eq!(followup_state("Cancelled the Thursday invite."), "done");
        assert_eq!(
            followup_state("the invite for Thursday is gone from the calendar"),
            "answered"
        );
        assert_eq!(
            sentences("One. Two? three\nfour; five"),
            vec!["One.", "Two?", "three", "four;", "five"]
        );
    }

    #[test]
    fn suggestion_frames() {
        assert_eq!(
            suggester("Ola Brandt suggests cutting a ticket for the pump team").as_deref(),
            Some("Ola Brandt")
        );
        assert_eq!(
            suggester("Brandt, Ola proposed moving the review").as_deref(),
            Some("Brandt, Ola")
        );
        assert!(suggester("Cut a ticket for the pump team").is_none());
        assert!(proposes("it might be good to add a canary first"));
        assert!(proposes("we could also split the job"));
        assert!(!proposes("we could not reach them"));
        assert!(!proposes("please cut a ticket"));
    }

    #[test]
    fn own_part_drops_quoted_lines_and_history() {
        QUOTE_HEAD.check().unwrap();
        assert_eq!(own_part("done\n> can you send it?\nthanks"), "done\nthanks");
        assert_eq!(
            own_part("sent it\n\nOn Mon, Ysolde wrote:\nplease send"),
            "sent it\n"
        );
        assert_eq!(own_part("ok\n-----Original Message-----\nFrom: x"), "ok");
    }
}
