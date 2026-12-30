//! SID-1 / SID-2 (sid-close): the AC-1a `shared_id` closure and the XD-1 closure linked by a shared identifier, made to read what
//! the closing record says and what the ask's own thread says after it.
//!
//! - SID-1: a later finished record that names the ask's identifier (a CR, a ticket, a PIR, a change) closes the ask only when it reports
//!   a completion of the ACT the ask asks for: a review ask by an approval, a review, a merge or the reviewed thing going out; a fix ask
//!   by a fix, a merge or a release; a deploy ask by a release. A request (`sent for review`), a new revision of the item, a status that
//!   is still open, or a mention of the identifier closes nothing.
//! - SID-2: a later message of the ask's own thread that says the item is still open or pending (`both of our CRs are still open`,
//!   `not merged yet`) re-opens it, unless a still later message of the thread reports it finished.
//!
//! Layout and grammatical cues only (a completion verb in a finished clause, the act verb of the ask, `still` / `remains` before an
//! open state); none names a word, person or document of a data set.

use std::collections::BTreeSet;

use crate::closure::finished_verbs;
use crate::py::{Rx, chars};

/// The act an ask asks for, read from its verbs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum AskAct {
    /// review, approve, sign off, look over
    Review,
    /// fix, resolve, address, remediate, mitigate, patch
    Fix,
    /// deploy, release, ship, roll out, launch
    Deploy,
}

static ACT_REVIEW: Rx = Rx::new(
    r"\b(?:review(?:s|ed|ing|er|ers)?|re-?review|approv(?:e|es|ed|ing|al|als)|sign(?:s|ed)?[\s-]+off|sign-?off|lgtm|look\s+over|take\s+a\s+look)\b",
    true,
);
static ACT_FIX: Rx = Rx::new(
    r"\b(?:fix(?:es|ed|ing)?|resolv(?:e|es|ing)|address(?:es|ing)?|remediat(?:e|es|ing|ion)|mitigat(?:e|es|ing|ion)|patch(?:es|ing)?|repair(?:s|ing)?)\b",
    true,
);
static ACT_DEPLOY: Rx = Rx::new(
    r"\b(?:deploy(?:s|ing|ment|ments)?|releas(?:e|es|ing)|ship(?:s|ping)?|roll(?:s|ing)?\s+(?:it\s+|them\s+)?out|rollout|launch(?:es|ing)?)\b",
    true,
);

/// The acts the ask asks for (empty: no review, fix or deploy verb; any completion closes it, as before SID-1).
#[must_use]
pub fn ask_acts(ask_text: &str) -> BTreeSet<AskAct> {
    let mut out = BTreeSet::new();
    for (rx, act) in [
        (&ACT_REVIEW, AskAct::Review),
        (&ACT_FIX, AskAct::Fix),
        (&ACT_DEPLOY, AskAct::Deploy),
    ] {
        if rx.found(ask_text) {
            out.insert(act);
        }
    }
    out
}

/// The finished verbs SID-1 reads: the AC-1 completion verbs and the verbs of a finished review, fix or rollout.
static SID_FINISHED: Rx = Rx::new(
    r"\b(?:approved|reviewed|merged|shipped|deployed|released|resolved|closed|completed|finished|fixed|submitted|sent|shared|delivered|signed\s+off|landed|launched|cancell?ed|abandoned|withdrawn|done|took\s+place|happened|met|rolled\s+out|mitigated|remediated|patched)\b",
    true,
);

/// A finished end of the item whatever the act: it is over (`completed`, `closed`, `resolved`, `cancelled`).
const ANY_ACT: [&str; 8] = [
    "completed",
    "finished",
    "done",
    "closed",
    "resolved",
    "cancelled",
    "canceled",
    "abandoned",
];
const REVIEW_DONE: [&str; 10] = [
    "approved",
    "reviewed",
    "merged",
    "signed off",
    "landed",
    "shipped",
    "deployed",
    "released",
    "launched",
    "sent",
];
const FIX_DONE: [&str; 10] = [
    "fixed",
    "merged",
    "landed",
    "shipped",
    "deployed",
    "released",
    "launched",
    "mitigated",
    "remediated",
    "patched",
];
const DEPLOY_DONE: [&str; 5] = ["deployed", "released", "shipped", "launched", "rolled out"];

/// The verb hands the item to someone for an act (`sent for review`, `submitted to Ana for approval`): a request, not its completion.
static FOR_REQUEST: Rx = Rx::new(
    r"^(?:\s+[\w'’-]+){0,5}?\s+for\s+(?:a\s+|an\s+|another\s+|the\s+|final\s+|further\s+|their\s+|her\s+|his\s+)?(?:re-?review|review|approval|feedback|comments?|sign[\s-]?off|input|look)\b",
    true,
);
/// A new revision of the item (`revision 6`, `rev 3`, `a new revision`): the item changed, nobody finished it.
static REVISION: Rx = Rx::new(
    r"\brev(?:ision)?\s*#?\d+\b|\b(?:new|next|another|newer|updated)\s+(?:revision|rev|version|draft)\b",
    true,
);
/// debt7-fix CW-SID: `sent` completes a review ask only when the reviewed thing went out to its audience (`sent to every account`,
/// `sent to the customers`); `sent RV-1 to Oriel` hands it to a person, a request.
static AUDIENCE: Rx = Rx::new(
    r"^(?:\s+[\w'’-]+){0,4}?\s+to\s+(?:every|all|each|everyone|everybody|(?:the\s+|our\s+|all\s+)?(?:customers?|users?|accounts?|subscribers?|partners?|public)\b|the\s+(?:whole\s+)?(?:org|organization|field|mailing\s+list)\b)",
    true,
);

/// debt7-fix CW-SID: a clause states something of its item: a finished verb or a state (`is still in review`, `remains open`).
static CLAUSE_STATE: Rx = Rx::new(
    r"\b(?:is|are|was|were|still|remains?|not|pending|open|has|have|awaiting|waiting)\b",
    true,
);

/// The verbs a new revision is published with.
const REVISION_VERBS: [&str; 4] = ["submitted", "sent", "shared", "delivered"];

fn norm(v: &str) -> String {
    v.to_lowercase().split_whitespace().collect::<Vec<_>>().join(" ")
}

/// SID-1: the closing record reports a completion of the act the ask asks for (see the module doc). `id` (the identifier the ask and
/// the record share): when the record names another identifier too, only the clause of `id` is read ([`id_clause`]).
#[must_use]
pub fn completes_asked(ask_text: &str, closing_text: &str, id: Option<&str>) -> bool {
    let acts = ask_acts(ask_text);
    let closing = id.map_or_else(|| closing_text.to_string(), |i| id_clause(closing_text, i));
    let closing_text = closing.as_str();
    let t = chars(closing_text);
    let revision = REVISION.found(closing_text);
    finished_verbs(&SID_FINISHED, closing_text)
        .into_iter()
        .any(|(verb, end)| {
            let v = norm(&verb);
            if FOR_REQUEST.get().match_start(&t[end..]).is_some() {
                return false;
            }
            if revision && REVISION_VERBS.contains(&v.as_str()) {
                return false;
            }
            if acts.is_empty() || ANY_ACT.contains(&v.as_str()) {
                return true;
            }
            acts.iter().any(|a| match a {
                AskAct::Review => {
                    REVIEW_DONE.contains(&v.as_str())
                        && (v != "sent" || AUDIENCE.get().match_start(&t[end..]).is_some())
                }
                AskAct::Fix => FIX_DONE.contains(&v.as_str()),
                AskAct::Deploy => DEPLOY_DONE.contains(&v.as_str()),
            })
        })
}

/// debt7-fix CW-SID: the part of `text` that speaks of identifier `id` when it names another identifier too (`RV-1 was merged; RV-2
/// is still in review`, `RV-1 was merged and RV-2 is still open`): its sentences naming `id`, each cut before an identifier that
/// starts a new clause (after `,`, `:`, `and`, `but`, `while`, `whereas` or `yet`, the text before it stating something:
/// [`CLAUSE_STATE`] or a finished verb). A piece that states nothing of its own (`Merged RV-1 and RV-2`) shares the clause before it.
/// A text naming one identifier is read whole.
#[must_use]
pub fn id_clause(text: &str, id: &str) -> String {
    let ids = crate::closure::ids_in(text);
    if ids.len() < 2 || !ids.contains(id) {
        return text.to_string();
    }
    let says = |p: &str| CLAUSE_STATE.found(p) || SID_FINISHED.found(p);
    let mut out = Vec::new();
    for sentence in text.split(['.', ';', '!', '?', '\n']) {
        let sids = crate::closure::ids_in(sentence);
        if !sids.contains(id) {
            continue;
        }
        let low = sentence.to_lowercase();
        let mut at: Vec<(usize, &str)> = sids
            .iter()
            .flat_map(|x| {
                let hay = if x.contains(char::is_lowercase) {
                    low.as_str()
                } else {
                    sentence
                };
                hay.match_indices(x.as_str())
                    .map(|(p, _)| (p, x.as_str()))
                    .collect::<Vec<_>>()
            })
            .collect();
        at.sort_unstable();
        let mut pieces: Vec<(usize, usize)> = Vec::new();
        let mut start = 0;
        for &(p, _) in &at {
            let before = sentence[start..p].trim_end();
            let lb = before.to_lowercase();
            let sep = before.ends_with([',', ':'])
                || [" and", " but", " while", " whereas", " yet"]
                    .iter()
                    .any(|w| lb.ends_with(w));
            if p > start && sep && says(before) {
                pieces.push((start, p));
                start = p;
            }
        }
        pieces.push((start, sentence.len()));
        for (k, &(a, b)) in pieces.iter().enumerate() {
            let piece = &sentence[a..b];
            if !at.iter().any(|&(p, x)| x == id && p >= a && p < b) {
                continue;
            }
            if k > 0 && !says(piece) {
                out.push(sentence[pieces[k - 1].0..b].to_string());
            } else {
                out.push(piece.to_string());
            }
        }
    }
    out.join(". ")
}

/// SID-2: a statement that the item is still open (`are still open`, `still pending review`, `remains unresolved`, `not merged yet`,
/// `hasn't been approved`).
static STILL_OPEN: Rx = Rx::new(
    r"\bstill\s+(?:(?:open|pending|outstanding|unresolved|unmerged|unapproved|unreviewed|blocked|waiting|awaiting|active)\b|in\s+(?:review|progress)\b|under\s+review\b|not\s+(?:been\s+)?(?:merged|approved|reviewed|fixed|deployed|resolved|closed|done|shipped|released)\b)|\bremains?\s+(?:open|pending|outstanding|unresolved|blocked)\b|\bnot\s+(?:yet\s+)?(?:been\s+)?(?:merged|approved|reviewed|fixed|deployed|resolved|closed|shipped|released)\s+yet\b|\bnot\s+yet\s+(?:been\s+)?(?:merged|approved|reviewed|fixed|deployed|resolved|closed|shipped|released)\b|(?:\w+n[’']t|\b(?:hasnt|havent|isnt|arent))\s+(?:yet\s+)?(?:been\s+)?(?:merged|approved|reviewed|fixed|deployed|resolved|closed|shipped|released)\b",
    true,
);

/// SID-2: the sentence says the item is still open (a question asks it and says nothing).
#[must_use]
pub fn still_open(sentence: &str) -> bool {
    !sentence.trim_end().ends_with('?') && STILL_OPEN.found(sentence)
}

/// The kinds of tracked item a text names (`CR`, `PR`, `ticket`, ...; the site profile's `artifact_words` add the organisation's
/// own), singular and lower-cased: a thread sentence that names the ask's kind of item (`both of our PRs`) is about it.
fn artifact() -> &'static Rx {
    static CELL: std::sync::OnceLock<Rx> = std::sync::OnceLock::new();
    tks_site::cached(&CELL, || {
        let mut extra = String::new();
        for w in &tks_site::site().artifact_words {
            extra.push('|');
            extra.push_str(&tks_site::escape(w));
            extra.push_str("s?");
        }
        Rx::new(
            Box::leak(
                format!(
                    r"\b(?:crs?|prs?|code\s+reviews?|change\s+requests?|tickets?|issues?|cases?{extra})\b"
                )
                .into_boxed_str(),
            ),
            true,
        )
    })
}

/// The tracked-item kinds of a text (see [`artifact`]).
#[must_use]
pub fn artifact_kinds(text: &str) -> BTreeSet<String> {
    let t = chars(text);
    artifact()
        .get()
        .find_all(&t)
        .into_iter()
        .map(|m| {
            let w: String = t[m.start()..m.end()].iter().collect();
            let w = norm(&w);
            w.strip_suffix('s').map_or(w.clone(), str::to_string)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sid_regexes_compile() {
        for r in [
            &ACT_REVIEW,
            &ACT_FIX,
            &ACT_DEPLOY,
            &SID_FINISHED,
            &FOR_REQUEST,
            &REVISION,
            &STILL_OPEN,
            artifact(),
            &AUDIENCE,
            &CLAUSE_STATE,
        ] {
            r.check().unwrap();
        }
    }
}
