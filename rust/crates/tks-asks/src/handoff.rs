//! PH-2, PH-3 (person-recall): two kinds of ask of the reader that no `can you` cue marks.
//!
//! * PH-2, a request to try or test something of the reader's (`Was wondering if I could borrow your rig for a run`, `could we test
//!   your parser on our feed`, `would it be ok if I ran your script`): the asker asks the reader's leave, and the reader's part is to
//!   answer it. Only someone else's words (the reader asking to try someone's tool is their own question), and only when the
//!   sentence names the reader's thing or the reader (`your`, `you`).
//! * PH-3, a hand-off for the reader's review stored as an event (`Here's my 2026 summary for your review`, recorded as "X sent
//!   <reader> her summary for review"): the record reports a sending, but what it hands over waits on the reader. An event of someone
//!   else whose record names the reader as the one it was sent or shared with and whose words ask for review, feedback, approval or
//!   sign-off is read as an open ask of the reader (its status is the event's sending, not the review).

use crate::py::{Rx, chars};

/// PH-2: the asker asks leave to try, test or use something (`wondering if I could`, `could I try`, `would it be ok if I`).
static PERMISSION: Rx = Rx::new(
    r"\b(?:wonder(?:ing|ed)?|curious)\s+(?:if|whether)\s+(?:i|we)\s+(?:could|can|might|may)\b|\b(?:can|could|may|might)\s+(?:i|we)\s+(?:please\s+)?(?:try|test|use|borrow|reuse|pilot|trial|adopt|run|copy|fork|clone)\b|\b(?:would|will|is)\s+it\s+be\s+(?:ok|okay|alright|all\s+right|possible|fine)\s+(?:if|for)\s+(?:i|me|we|us)\b|\b(?:mind|ok|okay)\s+if\s+(?:i|we)\s+(?:try|test|use|borrow|reuse|run|copy)\b",
    true,
);
/// The words of the try or test the leave is asked for.
static TRY: Rx = Rx::new(
    r"\b(?:try|tries|tried|trying|test|tested|testing|use|used|uses|using|borrow|borrowed|reuse|reused|pilot|piloted|trial|adopt|adopted|run|ran|copy|copied|fork|forked|clone|cloned)\b",
    true,
);
/// The reader is the one spoken to (their thing, or them).
static YOU: Rx = Rx::new(r"\b(?:you|your|yours|u|ur)\b", true);

/// PH-2: does the sentence ask the person spoken to for leave to try, test or use something of theirs?
#[must_use]
pub fn asks_to_try(quote: &str) -> bool {
    PERMISSION.found(quote) && TRY.found(quote) && YOU.found(quote)
}

/// PH-3: the words of a hand-off for review (`for your review`, `please review`, `could you take a look`, `for feedback`).
static FOR_REVIEW: Rx = Rx::new(
    r"\bfor\s+(?:a\s+|your\s+|the\s+)?(?:first\s+|quick\s+|final\s+|second\s+|initial\s+)?(?:review|feedback|approval|sign[- ]?off|comments?|input|thoughts)\b|\bplease\s+(?:review|take\s+a\s+look|have\s+a\s+look|look\s+over|sign\s+off)\b|\b(?:can|could|would)\s+you\s+(?:please\s+)?(?:review|take\s+a\s+look|have\s+a\s+look|look\s+over|sign\s+off)\b|\blet\s+me\s+know\s+what\s+you\s+think\b",
    true,
);
/// PH-3: whom the record says the thing was sent or shared with (`sent Ysolde her summary`, `shared the doc with Ysolde`).
static SENT_TO: Rx = Rx::new(
    r"\b(?:sent|sends|shared|shares|handed|hands|submitted|submits|forwarded|forwards|gave|gives|passed)\s+(?:(?:[\w'-]+\s+){0,6}?(?:over\s+)?(?:with|to)\s+)?(?P<who>@?[A-Z][\w.'-]+(?:\s+[A-Z][\w'-]+)?)",
    false,
);

/// PH-3: is the event a hand-off of something for the reader's review? `names_reader(surface)` names the reader.
#[must_use]
pub fn review_handoff(text: &str, quote: &str, names_reader: &dyn Fn(&str) -> bool) -> bool {
    if !(FOR_REVIEW.found(quote) || FOR_REVIEW.found(text)) {
        return false;
    }
    let tc = chars(text);
    let re = SENT_TO.get();
    re.find_all(&tc).iter().any(|m| {
        let who = re.named(&tc, m, "who").unwrap_or_default();
        let who = who.trim_start_matches('@');
        let parts: Vec<&str> = who.split_whitespace().collect();
        names_reader(who) || (parts.len() == 2 && names_reader(parts[0]))
    })
}
