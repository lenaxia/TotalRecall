//! D51: a resolved item closes its asks. The pure half of the rule [`crate::evidence`] applies in the asks view (the derive chain's
//! AP-3 step, where every other later closure of an ask is read):
//!
//! - an item's current status is the `Status:` line of its document header (an adapter's `meta.status`, any kind), with who set it
//!   (`Resolved by:`) and when (`Resolved at:`); [`item_status`] reads them;
//! - a status is closed (`Resolved`, `Closed`, `Done`, `Completed`, `Fixed`), open (`Open`, `Reopened`, `Assigned`, `Pending`,
//!   `Researching`, `Work in progress`, ...) or unknown ([`status_state`]); only its first words count, so `Resolved - fixed` is
//!   closed and `Pending resolution` is open;
//! - a ticket comment of the owner that resolves the item (`resolving it`, `closing this ticket`, `marking it as resolved`) is the
//!   same signal when the item gives no closed status ([`resolves_item`]); a future, a condition or a question resolves nothing;
//! - an ask that names the item (one of its identifiers, `this ticket`, `the review`, or two of its subject's item words) is about
//!   the item ([`about_item`]): when someone other than the ask's owner resolved the item, only such an ask closes.

use std::collections::BTreeSet;

use crate::py::Rx;

/// The status lines of an item's document header.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ItemStatus {
    /// the status as written
    pub status: String,
    /// `Some(true)` closed, `Some(false)` open, `None` neither ([`status_state`])
    pub closed: Option<bool>,
    /// who resolved it, as written (`Resolved by:`)
    pub by: Option<String>,
    /// when it was resolved, as written (`Resolved at:`, an ISO time)
    pub at: Option<String>,
}

fn field<'a>(line: &'a str, name: &str) -> Option<&'a str> {
    let (k, v) = line.split_once(':')?;
    k.trim().eq_ignore_ascii_case(name).then(|| v.trim())
}

/// The `Status:`, `Resolved by:` and `Resolved at:` lines of a document's leading header (the lines before the first blank one);
/// `None` without a `Status:` line.
#[must_use]
pub fn item_status(doc: &str) -> Option<ItemStatus> {
    let mut out = ItemStatus::default();
    let mut seen = false;
    for ln in doc.lines().take(40) {
        if ln.trim().is_empty() {
            break;
        }
        if let Some(v) = field(ln, "Status").filter(|v| !v.is_empty())
            && !seen
        {
            seen = true;
            out.status = v.to_string();
            out.closed = status_state(v);
        } else if let Some(v) = field(ln, "Resolved by").filter(|v| !v.is_empty()) {
            out.by.get_or_insert_with(|| v.to_string());
        } else if let Some(v) = field(ln, "Resolved at").filter(|v| !v.is_empty()) {
            out.at.get_or_insert_with(|| v.to_string());
        }
    }
    seen.then_some(out)
}

static CLOSED_STATUS: Rx = Rx::new(
    r"^\W*(?:resolved|closed|done|completed?|fixed|finished)\b(?!\s*(?:pending|soon|later|\?))",
    true,
);
static OPEN_STATUS: Rx = Rx::new(
    r"^\W*(?:open(?:ed)?|re-?opened|new|assigned|pending|researching|investigating|in\s+progress|work\s+in\s+progress|wip|waiting|on\s+hold|blocked|acknowledged|triaged|in\s+review|not\s+(?:resolved|closed|done|started))\b",
    true,
);

/// Is a status closed (`Some(true)`), open (`Some(false)`) or neither (`None`)? An open word first wins (`Pending resolution`).
#[must_use]
pub fn status_state(status: &str) -> Option<bool> {
    if OPEN_STATUS.found(status) {
        Some(false)
    } else if CLOSED_STATUS.found(status) {
        Some(true)
    } else {
        None
    }
}

/// A sentence that resolves the item it is written in: `resolving it`, `resolved this`, `closing the ticket`, `marking it (as)
/// resolved / done`, `resolved.` alone.
static RESOLVES: Rx = Rx::new(
    r"\b(?:resolv|clos)(?:ing|ed|e)\s+(?:it|this(?:\s+(?:one|ticket|issue|case|request|review|item))?|the\s+(?:ticket|issue|case|request|review|item))\b|\bmark(?:ing|ed)?\s+(?:it|this(?:\s+(?:ticket|issue|case|request|review|item))?)\s+(?:as\s+)?(?:resolved|closed|done|complete[d]?)\b|^\W*(?:resolved|closed|done)\W*$",
    true,
);
/// What keeps a sentence from resolving anything: a future, a condition, a negation, a request (`can you close it?`).
static NOT_YET: Rx = Rx::new(
    r"\b(?:will|won'?t|would|should|shall|going\s+to|about\s+to|plan\s+to|once|when|if|unless|until|before|after|not|never|can'?t|cannot|don'?t|didn'?t|can\s+you|could\s+you|please)\b|\?",
    true,
);

/// A sentence that opens with a condition (`Once X confirms, resolving it`) resolves nothing yet.
static CONDITION_FIRST: Rx = Rx::new(
    r"^\W*(?:once|if|when|whenever|after|until|unless|before|as\s+soon\s+as)\b",
    true,
);
/// The breaks between the clauses of a sentence.
static CLAUSE_BREAK: Rx = Rx::new(r",|\s(?:and|so|then|but)\s|\s[-–—]\s|:", true);

/// Does a message (an owner's ticket comment) resolve the item it is written in? Some sentence of it says so, with no future,
/// condition, negation or request in the clause that says it, and the sentence is no question.
#[must_use]
pub fn resolves_item(message: &str) -> bool {
    message
        .split(['.', '\n', ';', '!'])
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.contains('?') && !CONDITION_FIRST.found(s))
        .any(|s| {
            let t = crate::py::chars(s);
            let mut from = 0;
            while let Some(m) = RESOLVES.get().search_from(&t, from) {
                // the clause around the match: from the last break before it to the first break after it
                let mut start = 0;
                let mut i = 0;
                while let Some(b) = CLAUSE_BREAK.get().search_from(&t, i) {
                    if b.end() > m.start() {
                        break;
                    }
                    start = b.end();
                    i = b.end().max(i + 1);
                }
                let end = CLAUSE_BREAK
                    .get()
                    .search_from(&t, m.end())
                    .map_or(t.len(), |b| b.start());
                let clause: String = t[start..end].iter().collect();
                if !NOT_YET.found(&clause) {
                    return true;
                }
                from = m.end().max(from + 1);
            }
            false
        })
}

/// A deictic reference to the item an ask was extracted from.
static THE_ITEM: Rx = Rx::new(
    r"\b(?:this|the|that)\s+(?:ticket|issue|case|request|review|incident|item|task|investigation|approval|attestation)\b",
    true,
);

/// Is an ask (its text and quote) about the item it was extracted from: it names one of the item's identifiers (`ids`), refers to
/// the item (`this ticket`, `the review`), or shares two of the item's subject words (`subject_words`, stemmed, from
/// [`crate::closure::item_words`])?
#[must_use]
pub fn about_item(
    ask: &str,
    ids: &BTreeSet<String>,
    subject_words: &BTreeSet<String>,
    skip: &dyn Fn(&str) -> bool,
) -> bool {
    if !ids.is_empty() && !crate::closure::ids_in(ask).is_disjoint(ids) {
        return true;
    }
    if THE_ITEM.found(ask) {
        return true;
    }
    crate::closure::item_words(ask, skip)
        .intersection(subject_words)
        .count()
        >= 2
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn patterns_compile() {
        for r in [
            &CLOSED_STATUS,
            &OPEN_STATUS,
            &RESOLVES,
            &NOT_YET,
            &THE_ITEM,
            &CLAUSE_BREAK,
        ] {
            r.check().unwrap();
        }
    }

    #[test]
    fn status_words() {
        for s in [
            "Resolved",
            "Closed",
            "Done",
            "Completed",
            "Resolved - fixed",
            "fixed",
            "CLOSED (auto)",
        ] {
            assert_eq!(status_state(s), Some(true), "{s}");
        }
        for s in [
            "Pending",
            "Researching",
            "Assigned",
            "Work In Progress",
            "Reopened",
            "Pending resolution",
            "Open",
            "Not resolved",
        ] {
            assert_eq!(status_state(s), Some(false), "{s}");
        }
        assert_eq!(status_state("Unknown-42"), None);
    }

    #[test]
    fn header_lines() {
        let d = "Source: ticket\nId: QT-1\nStatus: Resolved\nResolved by: Tull, Brannoc\nResolved at: 2030-05-02T17:00:00Z\n\nbody\nStatus: Open\n";
        let s = item_status(d).unwrap();
        assert_eq!(s.closed, Some(true));
        assert_eq!(s.by.as_deref(), Some("Tull, Brannoc"));
        assert_eq!(s.at.as_deref(), Some("2030-05-02T17:00:00Z"));
        assert!(item_status("Source: ticket\n\nStatus: Resolved\n").is_none());
    }

    #[test]
    fn owner_comments() {
        for m in [
            "Confirmed with the team, resolving it.",
            "All transfers reviewed. Closing this ticket",
            "Marking it as resolved",
            "Resolved.",
            "Nothing here is out of policy and there is no further action, resolving it.",
        ] {
            assert!(resolves_item(m), "{m}");
        }
        for m in [
            "I will resolve it tomorrow.",
            "Can you close this ticket?",
            "Not resolving it until the review is back.",
            "Once Oriel confirms, resolving it",
            "The intake desk owns it.",
            "Leaving it open for now, not closing this ticket yet.",
            "Checked the list, resolving it?",
        ] {
            assert!(!resolves_item(m), "{m}");
        }
    }
}
