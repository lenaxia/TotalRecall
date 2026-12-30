//! Class tests of sid-close SID-1 / SID-2 (DECISIONS SID-1, SID-2): an ask closed by a later finished record that names its identifier
//! (`shared_id`) is closed only by a completion of the act it asks for, and a later message of the ask's own thread that says the item
//! is still open re-opens it. Synthetic worlds (invented people, products and identifiers, years 2029-2031) read through
//! `commitments.asks` as the product does.
//!
//! - `class_sid_shared_id_needs_completion_of_asked_act` (SID-1): review / fix / deploy asks x CR / ticket / PIR identifiers x chat /
//!   mail / ticket asks, each closed by a completion of its act in another document kind; near-misses that must still close (a ticket
//!   resolved, a CR merged, the reviewed message sent); near-misses that must NOT close: a new request to review, a new revision, a
//!   status still pending, a mention, a completion verb of another act (a fix approved, a deploy merged).
//! - `class_sid_thread_still_open_reopens_shared_id` (SID-2): the same closure with a later message of the ask's thread (chat, mail,
//!   ticket) that says the item is still open: not done; a still later message that reports it finished: done again; a question
//!   about it, or a still-open sentence about another thing: still done.
//!
//! Every variant x 0 / 5 / 30 unrelated documents.

#![allow(clippy::too_many_lines)] // tables of synthetic variants

use super::xd_cases::{CR, ME, YS, band_basis, ticket, with_growth};
use super::{D, R, r};
use crate::sid::{AskAct, ask_acts, completes_asked, still_open};

const D0: &str = "2030-04-02";
const D1: &str = "2030-04-06";
const D2: &str = "2030-04-09";
const D3: &str = "2030-04-12";
const AS_OF: &str = "2030-05-28";

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Chat,
    Mail,
    Ticket,
}

/// A chat document whose messages carry their own timestamps (`(author, timestamp, text)`), oldest first.
fn chat_days(key: &'static str, date: &'static str, msgs: &[(&str, &str, &str)]) -> D {
    let body: Vec<String> = msgs
        .iter()
        .map(|(a, ts, x)| format!("--- {a} @ {ts}\n{x}\n"))
        .collect();
    D {
        key,
        date,
        body: format!(
            "Source: slack\nId: sl-C07HALYARD-{}\nSubject: halyard-ops: conversation\nFrom: {ME}\nDate: {date}\nChannel: halyard-ops\n\n{}\n",
            date.replace('-', ""),
            body.join("\n")
        ),
    }
}

/// A mail thread, newest message first as the pull writes it.
fn mail_days(key: &'static str, date: &'static str, subject: &str, msgs: &[(&str, &str, &str)]) -> D {
    let mut m: Vec<&(&str, &str, &str)> = msgs.iter().collect();
    m.sort_by(|a, b| b.1.cmp(a.1));
    let body: Vec<String> = m
        .iter()
        .map(|(a, ts, t)| format!("--- {a} @ {ts}\n{t}\n"))
        .collect();
    D {
        key,
        date,
        body: format!(
            "Source: email\nSubject: {subject}\nFrom: {YS}\nDate: {date}\n\n{}\n",
            body.join("\n")
        ),
    }
}

/// The ask document of `kind` holding `ask` (from Ysolde on D0) and the later thread messages `(author, timestamp, text)`.
fn ask_doc(kind: Kind, ask: &str, later: &[(&str, &str, &str)]) -> D {
    let first = (YS, &*format!("{D0}T16:05:00Z"), ask);
    let newest = later.iter().map(|m| &m.1[..10]).max().unwrap_or(D0);
    let date = [D0, D1, D2, D3].into_iter().find(|d| *d == newest).unwrap_or(D0);
    match kind {
        Kind::Chat => {
            let mut m = vec![first];
            m.extend(later.iter().copied());
            chat_days("q", date, &m)
        }
        Kind::Mail => {
            let mut m = vec![first];
            m.extend(later.iter().copied());
            mail_days("q", date, "Halyard parser follow-up", &m)
        }
        Kind::Ticket => {
            let login = |a: &str| {
                if a == ME {
                    "btull"
                } else if a == YS {
                    "ymarr"
                } else {
                    "crook"
                }
            };
            let ms: Vec<(&str, &str, &str)> = later.iter().map(|(a, ts, t)| (login(a), *ts, *t)).collect();
            ticket("q", date, "Halyard parser follow-up", ask, &ms)
        }
    }
}

/// The closing document (another kind than the ask's) on D1 with `text`.
fn closing_doc(kind: Kind, text: &str) -> D {
    let msgs = [(CR, &*format!("{D1}T18:20:00Z"), text)];
    match kind {
        Kind::Chat => mail_days("c", D1, "Release notes", &msgs),
        Kind::Mail => ticket("c", D1, "Release tracking", text, &[]),
        Kind::Ticket => chat_days("c", D1, &msgs),
    }
}

fn ask_rec(text: &str, quote: &str) -> R {
    R {
        stated_by: Some("Marr, Ysolde"),
        stated_at: Some(D0),
        ..r("a", "q", text, quote)
    }
}

fn close_rec(kind: &'static str, text: &str) -> R {
    R {
        kind,
        status: "done",
        owner: None,
        owner_surface: None,
        stated_at: Some(D1),
        ..r("z", "c", text, text)
    }
}

/// The ask of `act` about identifier `id`: (message, record text).
fn ask_of(act: AskAct, id: &str) -> (String, String) {
    match act {
        AskAct::Review => (
            format!("Brannoc, please review {id} for the Halyard parser change."),
            format!("Brannoc must review {id} for the Halyard parser change."),
        ),
        AskAct::Fix => (
            format!("Brannoc, can you fix {id} in the Halyard parser this week."),
            format!("Brannoc must fix {id} in the Halyard parser."),
        ),
        AskAct::Deploy => (
            format!("Brannoc, please deploy the Halyard parser change in {id} to the fleet."),
            format!("Brannoc must deploy the Halyard parser change in {id} to the fleet."),
        ),
    }
}

/// A completion of `act` about `id`.
fn completion_of(act: AskAct, id: &str, n: usize) -> String {
    match (act, n % 2) {
        (AskAct::Review, 0) => format!("{id} was approved and merged on 2030-04-06."),
        (AskAct::Review, _) => format!("Caspian Rook reviewed {id} and signed off."),
        (AskAct::Fix, 0) => format!("{id} was fixed and shipped on 2030-04-06."),
        (AskAct::Fix, _) => format!("The fix for {id} was merged."),
        (AskAct::Deploy, 0) => format!("{id} was deployed to every Halyard host on 2030-04-06."),
        (AskAct::Deploy, _) => format!("The change in {id} was released to the fleet."),
    }
}

fn check(name: &str, docs: &[D], recs: &[R], want_done: bool, basis: Option<&str>, checked: &mut usize) {
    for grow in [0, 5, 30] {
        let w = with_growth(docs, recs, grow);
        let (band, b) = band_basis(&w, AS_OF, "a");
        assert!(!band.starts_with("missing"), "{name} (+{grow}): {band}");
        assert_eq!(
            band == "done",
            want_done,
            "{name} (+{grow}): band {band} basis {b}"
        );
        if let Some(want) = basis {
            assert_eq!(b, want, "{name} (+{grow})");
        }
        *checked += 1;
    }
}

#[test]
pub(super) fn class_sid_shared_id_needs_completion_of_asked_act() {
    // the pure rules
    assert_eq!(
        ask_acts("Please review and approve RV-1"),
        [AskAct::Review].into_iter().collect()
    );
    assert!(ask_acts("Look into TK-77 today").is_empty());
    for (ask, close, want) in [
        ("review RV-1", "RV-1 was approved.", true),
        ("review RV-1", "RV-1 was merged into mainline.", true),
        (
            "review the notice MC-2",
            "MC-2 was sent to every account on 2031-02-03.",
            true,
        ),
        (
            "review RV-1",
            "The Wrenfield group must review the newest version (v5) of RV-1.",
            false,
        ),
        (
            "review RV-1",
            "Revision 6 of RV-1 was sent to the reviewers.",
            false,
        ),
        ("review RV-1", "RV-1 was submitted for another review.", false),
        ("review RV-1", "RV-1 was sent to Oriel for approval.", false),
        ("review RV-1", "RV-1 is still pending approval.", false),
        ("review RV-1", "RV-1 has not been approved yet.", false),
        ("fix TK-9", "TK-9 was approved for the next sprint.", false),
        ("fix TK-9", "Ticket TK-9 was resolved.", true),
        ("deploy RV-3", "RV-3 was merged.", false),
        ("deploy RV-3", "RV-3 was rolled out to all regions.", true),
        ("look into TK-9", "TK-9 was submitted to the vendor.", true),
        // debt7-fix CW-SID: `sent` to a person is a hand-over; to the audience the reviewed thing goes out
        ("review RV-101", "Sent RV-101 to Oriel Pask.", false),
        (
            "review RV-101",
            "RV-101 was sent to Tamsin Vey this morning.",
            false,
        ),
        ("review RV-101", "RV-101 was sent.", false),
        (
            "review the notice MC-202",
            "MC-202 was sent to the customers today.",
            true,
        ),
        (
            "review the notice MC-202",
            "The notice MC-202 was sent to all accounts.",
            true,
        ),
        // a record naming two identifiers closes the ask of the one its completion verb governs
        (
            "review RV-102",
            "RV-101 was merged; RV-102 is still in review.",
            false,
        ),
        (
            "review RV-101",
            "RV-101 was merged; RV-102 is still in review.",
            true,
        ),
        (
            "review RV-102",
            "RV-101 was merged and RV-102 is still open.",
            false,
        ),
        (
            "review RV-102",
            "RV-102 is still pending approval, but RV-101 was approved.",
            false,
        ),
        (
            "review RV-101",
            "RV-102 is still pending approval, but RV-101 was approved.",
            true,
        ),
        ("review RV-102", "Merged RV-101 and RV-102.", true),
        ("review RV-102", "RV-101 and RV-102 were approved.", true),
        (
            "fix TK-3302",
            "TK-3301 was fixed, while TK-3302 remains open.",
            false,
        ),
        (
            "fix TK-3301",
            "TK-3301 was fixed, while TK-3302 remains open.",
            true,
        ),
    ] {
        let id = crate::closure::ids_in(ask).into_iter().next();
        assert_eq!(
            completes_asked(ask, close, id.as_deref()),
            want,
            "{ask} / {close}"
        );
    }

    let kinds = [Kind::Chat, Kind::Mail, Kind::Ticket];
    let acts = [AskAct::Review, AskAct::Fix, AskAct::Deploy];
    let prefixes = ["RV", "TK", "PIR"];
    let rec_kinds = ["action", "event", "milestone"];
    let mut checked = 0;
    let mut n = 0usize;
    // closed: every act x id kind x ask document kind, by a completion of the act in another document kind
    for (ai, act) in acts.iter().enumerate() {
        for (pi, pre) in prefixes.iter().enumerate() {
            for (ki, kind) in kinds.iter().enumerate() {
                n += 1;
                let id = format!("{pre}-{}", 4_402_000 + ai * 100 + pi * 10 + ki);
                let (msg, text) = ask_of(*act, &id);
                let close = completion_of(*act, &id, n);
                let docs = vec![ask_doc(*kind, &msg, &[]), closing_doc(*kind, &close)];
                let recs = vec![ask_rec(&text, &msg), close_rec(rec_kinds[n % 3], &close)];
                check(
                    &format!("closes {pre} {ai} {ki}"),
                    &docs,
                    &recs,
                    true,
                    Some("shared_id"),
                    &mut checked,
                );
            }
        }
    }
    // near-misses that must still close
    let still_closes: [(AskAct, &str, Kind, String); 5] = [
        (
            AskAct::Fix,
            "TK-5503117",
            Kind::Chat,
            "Ticket TK-5503117 was resolved on 2030-04-06.".into(),
        ),
        (
            AskAct::Review,
            "RV-5503118",
            Kind::Ticket,
            "RV-5503118 was merged after the last comment.".into(),
        ),
        (
            AskAct::Review,
            "MC-5503119",
            Kind::Mail,
            "MC-5503119 was sent to every Halyard customer.".into(),
        ),
        (
            AskAct::Review,
            "RV-5503120",
            Kind::Chat,
            "RV-5503190 and RV-5503120 were merged after the last comment.".into(),
        ),
        (
            AskAct::Fix,
            "TK-5503121",
            Kind::Mail,
            "TK-5503121 was fixed, while TK-5503191 remains open.".into(),
        ),
    ];
    for (act, id, kind, close) in &still_closes {
        let (msg, text) = ask_of(*act, id);
        let docs = vec![ask_doc(*kind, &msg, &[]), closing_doc(*kind, close)];
        let recs = vec![ask_rec(&text, &msg), close_rec("action", close)];
        check(
            &format!("still closes {id}"),
            &docs,
            &recs,
            true,
            Some("shared_id"),
            &mut checked,
        );
    }
    // near-misses that must NOT close: the record is stored done but reports no completion of the act asked for
    let not_closes: [(AskAct, &str, Kind, String); 11] = [
        (AskAct::Review, "RV-6604121", Kind::Mail, "The Wrenfield group must review the newest version (v5) of RV-6604121; the prior guidance still applies.".into()),
        (AskAct::Review, "RV-6604122", Kind::Chat, "Revision 6 of RV-6604122 was sent to the reviewers.".into()),
        (AskAct::Review, "PIR-6604123", Kind::Ticket, "PIR-6604123 was submitted for another review.".into()),
        (AskAct::Review, "RV-6604124", Kind::Ticket, "RV-6604124 is still pending approval from the service team.".into()),
        (AskAct::Fix, "TK-6604125", Kind::Mail, "Ysolde Marr mentioned TK-6604125 during the planning sync.".into()),
        (AskAct::Fix, "TK-6604126", Kind::Chat, "TK-6604126 was approved for the next sprint.".into()),
        (AskAct::Deploy, "RV-6604127", Kind::Mail, "RV-6604127 was merged into mainline.".into()),
        (AskAct::Deploy, "PIR-6604128", Kind::Chat, "The rollout plan in PIR-6604128 has not been approved yet.".into()),
        (AskAct::Review, "RV-6604129", Kind::Chat, "Sent RV-6604129 to Oriel Pask.".into()),
        (AskAct::Review, "RV-6604130", Kind::Mail, "RV-6604190 was merged; RV-6604130 is still in review.".into()),
        (AskAct::Fix, "TK-6604131", Kind::Ticket, "TK-6604191 was fixed, while TK-6604131 remains open.".into()),
    ];
    for (act, id, kind, close) in &not_closes {
        let (msg, text) = ask_of(*act, id);
        let docs = vec![ask_doc(*kind, &msg, &[]), closing_doc(*kind, close)];
        let recs = vec![ask_rec(&text, &msg), close_rec("action", close)];
        check(
            &format!("does not close {id}"),
            &docs,
            &recs,
            false,
            None,
            &mut checked,
        );
    }
    assert_eq!(checked, (27 + 5 + 11) * 3);
}

#[test]
pub(super) fn class_sid_thread_still_open_reopens_shared_id() {
    for (s, want) in [
        ("Both of our PRs are still open.", true),
        ("The ticket remains open until the vendor replies", true),
        ("It is not merged yet, waiting on one approval.", true),
        ("the fix hasn't been deployed", true),
        ("Is it still open?", false),
        ("Merged, thanks!", false),
    ] {
        assert_eq!(still_open(s), want, "{s}");
    }
    let kinds = [Kind::Chat, Kind::Mail, Kind::Ticket];
    let mut checked = 0;
    for (ki, kind) in kinds.iter().enumerate() {
        let id = format!("PR-{}", 7_705_300 + ki);
        let (msg, text) = ask_of(AskAct::Review, &id);
        let close = format!("{id} was approved on 2030-04-06.");
        let open_msgs = [
            "What's left for this? Both of our PRs are still open.".to_string(),
            format!("{id} is still pending, the service team has not approved it."),
            "Checked again today: the Halyard parser change is still open on their side.".to_string(),
        ];
        let open_msg = &open_msgs[ki];
        let t2 = format!("{D2}T17:40:00Z");
        let t3 = format!("{D3}T09:15:00Z");
        let recs = vec![ask_rec(&text, &msg), close_rec("action", &close)];
        // re-opened by a later message of the thread
        let docs = vec![
            ask_doc(*kind, &msg, &[(ME, &t2, open_msg)]),
            closing_doc(*kind, &close),
        ];
        check(&format!("reopened {ki}"), &docs, &recs, false, None, &mut checked);
        // the asker says it, not the reader
        let docs = vec![
            ask_doc(*kind, &msg, &[(YS, &t2, open_msg)]),
            closing_doc(*kind, &close),
        ];
        check(
            &format!("reopened by asker {ki}"),
            &docs,
            &recs,
            false,
            None,
            &mut checked,
        );
        // re-opened, then reported finished in a still later message
        let fin = format!("{id} is merged now, thanks.");
        let docs = vec![
            ask_doc(*kind, &msg, &[(ME, &t2, open_msg), (CR, &t3, &fin)]),
            closing_doc(*kind, &close),
        ];
        check(
            &format!("reopened then finished {ki}"),
            &docs,
            &recs,
            true,
            None,
            &mut checked,
        );
        // near-misses: a question about it; a still-open sentence about another thing; a still-open message BEFORE the closing day
        let docs = vec![
            ask_doc(*kind, &msg, &[(ME, &t2, "Is it still open on your side?")]),
            closing_doc(*kind, &close),
        ];
        check(
            &format!("question {ki}"),
            &docs,
            &recs,
            true,
            Some("shared_id"),
            &mut checked,
        );
        let docs = vec![
            ask_doc(
                *kind,
                &msg,
                &[(ME, &t2, "The cafeteria is still open late on Fridays.")],
            ),
            closing_doc(*kind, &close),
        ];
        check(
            &format!("other thing {ki}"),
            &docs,
            &recs,
            true,
            Some("shared_id"),
            &mut checked,
        );
        let t_early = format!("{D0}T20:00:00Z");
        let docs = vec![
            ask_doc(*kind, &msg, &[(ME, &t_early, open_msg)]),
            closing_doc(*kind, &close),
        ];
        check(
            &format!("open before closing {ki}"),
            &docs,
            &recs,
            true,
            Some("shared_id"),
            &mut checked,
        );
    }
    assert_eq!(checked, 3 * 6 * 3);
}
