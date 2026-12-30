//! Class tests of asks-relay (DECISIONS AR-1..AR-3; blind audits #4, #5 and #6 are DEV sets). Synthetic worlds (invented people and
//! products, years 2029-2031) read through `commitments.asks` as the product does; near-misses for each class; corpus-growth variants
//! x 0 / 30 unrelated documents.
//!
//! - `class_a_relayed_own_plan_is_no_request` (AR-1): a record whose text is another person's own future or commitment (`Dana will
//!   address the build`, `Dana followed up with Lee and will report back`) is no request of the reader, whatever the reader's words in
//!   the quote; a reported asking or a passive one before the future, and the reader's own plan, still are.
//! - `class_an_owner_yes_or_block_settles_a_request` (AR-2): the owner's first reply in the request's document that is a bare yes to an
//!   act to do now (`Yes`, `yep!`, `will do`) or says they cannot act (`dont have access`) closes the waiting request; a yes to an act
//!   put off, a question back, a conditional echo (`if you dont have access ...`), a yes with a reservation or someone else's yes does not.
//! - `class_a_bare_completion_closes_the_readers_promise` (AR-3): in a chat, the reader's later message of the same document that opens
//!   with a bare completion (`just submitted it`, `done`, `sent!`) closes the reader's newest open promise before it; a completion with
//!   an object of its own, a question of someone else in between, a later promise in between, a negation, another person's words and a
//!   mail document do not.

#![allow(clippy::too_many_lines)] // tables of synthetic variants

use serde_json::{Map, Value, json};

use super::{D, R, World, asks_at, doc, growth, r, world};
use crate::closure::bare_completion;
use crate::waiting::{agrees, blocked_reply, immediate_act, is_request, relays_own_plan};

const ME: &str = "Tull, Brannoc <btull@example.com>";
const YS: &str = "Marr, Ysolde <ymarr@example.com>";
const CR: &str = "Rook, Caspian <crook@example.com>";
const EF: &str = "Fyfe, Elowen <efyfe@example.com>";

/// A chat document of one conversation and day (`(author, HH:MM, text)` in order) under the header the chat pull writes.
fn chat(key: &'static str, date: &'static str, chan: &str, msgs: &[(&str, &str, &str)]) -> D {
    let body: Vec<String> = msgs
        .iter()
        .map(|(a, t, x)| format!("--- {a} @ {date}T{t}:00Z\n{x}\n"))
        .collect();
    D {
        key,
        date,
        body: format!(
            "Source: slack\nSubject: {chan}: conversation\nDate: {date}\nChannel: {chan}\n\n{}\n",
            body.join("\n")
        ),
    }
}

fn with_growth(docs: &[D], recs: &[R], n: usize) -> World {
    let (gd, gr) = growth(n);
    let mut d = docs.to_vec();
    d.extend(gd);
    let mut rs = recs.to_vec();
    rs.extend(gr);
    world(&d, &rs)
}

/// The asks of a view by rec id.
fn view(w: &World, as_of: &str, args: &Value) -> Map<String, Value> {
    let mut a = args.as_object().cloned().unwrap_or_default();
    a.insert("limit".into(), json!(200));
    a.insert("max_bytes".into(), json!(28000));
    let v = asks_at(&w.root, as_of, &Value::Object(a));
    let mut out = Map::new();
    for x in v["asks"].as_array().unwrap() {
        out.insert(x["rec_id"].as_str().unwrap().to_string(), x.clone());
    }
    out
}

/// The band and closure basis of record `a` in the widest view.
fn band_basis(w: &World, as_of: &str, id: &str) -> (String, String) {
    let all = view(
        w,
        as_of,
        &json!({"include_waiting": true, "include_done": true, "include_lapsed": true, "include_stale": true, "include_involved": true}),
    );
    all.get(id).map_or_else(
        || ("missing".to_string(), String::new()),
        |x| {
            (
                x["band"].as_str().unwrap_or("").to_string(),
                x["closure"]["basis"].as_str().unwrap_or("").to_string(),
            )
        },
    )
}

/// A record of another person's action stated by the reader.
fn req(
    id: &'static str,
    doc: &'static str,
    owner: (&'static str, &'static str),
    text: &str,
    quote: &str,
) -> R {
    R {
        owner: Some(owner.0),
        owner_surface: Some(owner.1),
        stated_by: Some("Tull, Brannoc"),
        ..r(id, doc, text, quote)
    }
}

#[test]
pub(super) fn class_a_relayed_own_plan_is_no_request() {
    let me = |s: &str| ["Brannoc", "Brannoc Tull", "Tull, Brannoc", "Tull"].contains(&s);
    for (text, quote, want) in [
        // another person's own future or commitment, relayed by the reader: no request, whatever the quote says
        (
            "Caspian will address the broken Quillon build.",
            "okay, can you also please address the broken Quillon build?",
            false,
        ),
        (
            "Ysolde Marr followed up with Oriel about the Pennant outage and will report back to Brannoc Tull.",
            "ok thanks let me know what she says",
            false,
        ),
        (
            "Elowen'll fix the Tidecall alarm tonight.",
            "please fix the Tidecall alarm",
            false,
        ),
        (
            "Caspian Rook is going to rerun the Saltreed migration.",
            "can you rerun it?",
            false,
        ),
        (
            "Ysolde agreed to own the Wrenfield retro.",
            "could you own the Wrenfield retro?",
            false,
        ),
        (
            "The platform team will rename the Ossory endpoint.",
            "can you rename it for us?",
            false,
        ),
        // near-misses: the asking is reported before the future, or put in the passive, or the future is the reader's own
        (
            "Brannoc Tull asked Caspian whether he will join the Quillon review.",
            "will you join the review?",
            true,
        ),
        (
            "Ysolde is asked to send the Pennant deck and will share it by Friday.",
            "can you send the Pennant deck?",
            true,
        ),
        (
            "On 2030-03-02 Brannoc followed up asking Elowen whether the audit will start.",
            "any update?",
            true,
        ),
        (
            "Brannoc will need Caspian to approve RV-55120.",
            "can you approve RV-55120?",
            true,
        ),
        (
            "Caspian is asked to rerun the Saltreed migration.",
            "can you rerun it?",
            true,
        ),
        (
            "Caspian should review the Tidecall budget.",
            "please review the Tidecall budget",
            true,
        ),
    ] {
        assert_eq!(is_request(text, quote, &me), want, "{text} | {quote}");
    }
    assert!(relays_own_plan("Caspian will address it.", &me));
    assert!(!relays_own_plan("Brannoc Tull will ping Caspian.", &me));
    assert!(!relays_own_plan("Caspian should address it.", &me));

    // the store: the relayed plan is in no view, the reported request next to it is waiting
    let cr = ("crook", "Caspian Rook");
    let ys = ("ymarr", "Ysolde");
    for (name, date, quote, text, want) in [
        (
            "relayed own plan",
            "2030-10-13",
            "okay, can you also please address the broken Quillon merge?",
            "Caspian will address the broken Quillon merge.",
            "missing",
        ),
        (
            "relayed follow-up",
            "2029-12-01",
            "ok thanks let me know what he says",
            "Caspian Rook followed up with Oriel on the Pennant bar-raiser question and will report back to Brannoc.",
            "missing",
        ),
        (
            "reported request",
            "2031-02-11",
            "okay, can you also please address the broken Quillon merge?",
            "Brannoc asked Caspian to address the broken Quillon merge.",
            "waiting",
        ),
    ] {
        let docs = vec![chat("c1", date, "DM with Caspian Rook", &[(ME, "10:00", quote)])];
        let recs = vec![req("a", "c1", cr, text, quote)];
        for grow in [0usize, 30] {
            let w = with_growth(&docs, &recs, grow);
            let (got, _) = band_basis(&w, "2031-03-01", "a");
            assert_eq!(got, want, "{name} (+{grow})");
        }
    }
    // a mail variant of the relayed plan, another owner
    let docs = vec![doc(
        "m1",
        "email",
        "2030-06-02",
        "Wrenfield",
        &format!("--- {ME} @ 2030-06-02T09:00:00Z\nYsolde, could you take the Wrenfield retro?\n"),
    )];
    let recs = vec![req(
        "a",
        "m1",
        ys,
        "Ysolde offered to run the Wrenfield retro.",
        "could you take the Wrenfield retro?",
    )];
    let w = world(&docs, &recs);
    assert_eq!(band_basis(&w, "2030-06-10", "a").0, "missing");
}

#[test]
pub(super) fn class_an_owner_yes_or_block_settles_a_request() {
    for (reply, want) in [
        ("Yes", true),
        ("yep!", true),
        ("will do", true),
        ("Sure thing.", true),
        ("on it :thumbsup:", true),
        ("Yes?", false),
        ("yes, but not until the freeze ends", false),
        ("Yes, taking a look now", false),
    ] {
        assert_eq!(agrees(reply), want, "{reply}");
    }
    for (reply, want) in [
        ("dont have access", true),
        ("I'm not able to see it", true),
        ("no permissions on that account", true),
        ("access denied for me", true),
        (
            "if you dont have access lets just drop it in a doc and I will apply the edits after",
            false,
        ),
        ("do you have access?", false),
        ("I can't see why it failed", false),
        ("they cannot open it either", false),
    ] {
        assert_eq!(blocked_reply(reply), want, "{reply}");
    }
    assert!(immediate_act("can you add Oriel to the meeting"));
    assert!(!immediate_act(
        "can you pick up the Saltreed work when you get into the office?"
    ));
    assert!(!immediate_act("can you send the deck tomorrow?"));

    let cr = ("crook", "Caspian Rook");
    let ef = ("efyfe", "Elowen Fyfe");
    #[allow(clippy::type_complexity)]
    let cases: Vec<(&str, &str, (&str, &str), &str, &str, &str, (&str, &str))> = vec![
        // (name, owner author, owner, request, reply author, reply, (band, basis))
        (
            "yes now",
            CR,
            cr,
            "can you add Oriel to the Quillon meeting",
            CR,
            "Yes",
            ("done", "owner_agreed"),
        ),
        (
            "will do",
            EF,
            ef,
            "Elowen can you please archive the Pennant channel?",
            EF,
            "will do!",
            ("done", "owner_agreed"),
        ),
        (
            "blocked",
            CR,
            cr,
            "@Caspian Rook can you please look at TICKET-88120?",
            CR,
            "dont have access",
            ("done", "owner_blocked"),
        ),
        (
            "not able",
            EF,
            ef,
            "can you review the Tidecall dashboard?",
            EF,
            "I'm not able to open it",
            ("done", "owner_blocked"),
        ),
        // near-misses
        (
            "yes to later",
            CR,
            cr,
            "can you pick up the Saltreed work when you get into the office?",
            CR,
            "Yes",
            ("waiting", ""),
        ),
        (
            "question back",
            CR,
            cr,
            "can you add Oriel to the Quillon meeting",
            CR,
            "yes?",
            ("waiting", ""),
        ),
        (
            "conditional echo",
            EF,
            ef,
            "Are you able to add me as an owner of the Wrenfield fleet?",
            EF,
            "if you dont have access lets drop it in a doc and I will apply the edits after",
            ("waiting", ""),
        ),
        (
            "someone else",
            CR,
            cr,
            "can you add Oriel to the Quillon meeting",
            YS,
            "Yes",
            ("waiting", ""),
        ),
        (
            "reservation",
            EF,
            ef,
            "can you archive the Pennant channel?",
            EF,
            "yes, but not before the freeze ends",
            ("waiting", ""),
        ),
    ];
    for (name, _, owner, request, by, reply, want) in &cases {
        let docs = vec![chat(
            "c1",
            "2030-07-07",
            "Group DM with Caspian Rook, Elowen Fyfe",
            &[(ME, "11:30", request), (by, "11:31", reply)],
        )];
        let recs = vec![req(
            "a",
            "c1",
            *owner,
            &format!("Brannoc asked {} to act.", owner.1),
            request,
        )];
        for grow in [0usize, 30] {
            let w = with_growth(&docs, &recs, grow);
            let (b, basis) = band_basis(&w, "2030-07-20", "a");
            assert_eq!((b.as_str(), basis.as_str()), *want, "{name} (+{grow})");
        }
    }
}

#[test]
pub(super) fn class_a_bare_completion_closes_the_readers_promise() {
    for (s, want) in [
        ("just submitted it will also ping Oriel to take a look", true),
        ("done", true),
        ("sent!", true),
        ("ok, filed it", true),
        ("I've shared them", true),
        ("Done :white_check_mark:", true),
        ("just submitted the Pennant budget", false),
        ("not submitted yet", false),
        ("done with the review?", false),
        ("will send it tonight", false),
    ] {
        assert_eq!(bare_completion(s), want, "{s}");
    }
    #[allow(clippy::type_complexity)]
    let cases: Vec<(&str, &str, Vec<(&str, &str, &str)>, (&str, &str))> = vec![
        (
            "same doc",
            "slack",
            vec![
                (
                    ME,
                    "14:21",
                    "I'll ping my manager. Will get you the Quillon entry by eod today.",
                ),
                (YS, "14:24", "Sounds good!"),
                (
                    ME,
                    "17:20",
                    "just submitted it will also ping Oriel to take a look",
                ),
            ],
            ("done", "reader_says_done"),
        ),
        (
            "bare done",
            "slack",
            vec![
                (ME, "09:00", "I'll send you the Tidecall deck in a bit"),
                (ME, "09:40", "sent!"),
            ],
            ("done", "reader_says_done"),
        ),
        (
            "pronoun plural",
            "slack",
            vec![
                (ME, "09:00", "I'll share the Wrenfield notes with the team"),
                (ME, "10:10", "ok, I've shared them"),
            ],
            ("done", "reader_says_done"),
        ),
        // near-misses
        (
            "an object of its own",
            "slack",
            vec![
                (ME, "09:00", "I'll send you the Tidecall deck in a bit"),
                (ME, "09:40", "just submitted the Pennant budget"),
            ],
            ("due_soon", ""),
        ),
        (
            "question between",
            "slack",
            vec![
                (ME, "09:00", "I'll send you the Tidecall deck in a bit"),
                (YS, "09:20", "did you file the Saltreed ticket?"),
                (ME, "09:40", "just filed it"),
            ],
            ("due_soon", ""),
        ),
        (
            "negated",
            "slack",
            vec![
                (ME, "09:00", "I'll send you the Tidecall deck in a bit"),
                (ME, "09:40", "not sent yet, sorry"),
            ],
            ("due_soon", ""),
        ),
        (
            "someone else",
            "slack",
            vec![
                (ME, "09:00", "I'll send you the Tidecall deck in a bit"),
                (YS, "09:40", "sent!"),
            ],
            ("due_soon", ""),
        ),
    ];
    for (name, _, msgs, want) in &cases {
        let docs = vec![chat("c1", "2031-04-14", "DM with Ysolde Marr", msgs)];
        let recs = vec![R {
            due: Some("2031-04-14"),
            stated_by: Some("Tull, Brannoc"),
            ..r("a", "c1", "Brannoc Tull will deliver the item today.", msgs[0].2)
        }];
        for grow in [0usize, 30] {
            let w = with_growth(&docs, &recs, grow);
            let (b, basis) = band_basis(&w, "2031-04-14", "a");
            assert_eq!((b.as_str(), basis.as_str()), *want, "{name} (+{grow})");
        }
    }
    // a later promise in between takes the completion; the first stays open
    let docs = vec![chat(
        "c1",
        "2029-09-03",
        "DM with Elowen Fyfe",
        &[
            (ME, "09:00", "I'll send you the Ossory draft today"),
            (ME, "09:05", "I'll also file the Ossory access request"),
            (ME, "11:00", "just filed it"),
        ],
    )];
    let recs = vec![
        R {
            due: Some("2029-09-03"),
            ..r(
                "a",
                "c1",
                "Brannoc will send Elowen the Ossory draft today.",
                "I'll send you the Ossory draft today",
            )
        },
        R {
            due: Some("2029-09-03"),
            ..r(
                "b",
                "c1",
                "Brannoc will file the Ossory access request.",
                "I'll also file the Ossory access request",
            )
        },
    ];
    let w = world(&docs, &recs);
    assert_eq!(band_basis(&w, "2029-09-03", "a").0, "due_soon");
    assert_eq!(
        band_basis(&w, "2029-09-03", "b"),
        ("done".to_string(), "reader_says_done".to_string())
    );
    // a mail thread is read by its own replies (AC-1c), not by this rule
    let docs = vec![doc(
        "m1",
        "email",
        "2030-02-02",
        "Deck",
        &format!(
            "--- {ME} @ 2030-02-02T11:00:00Z\nsent!\n\n--- {ME} @ 2030-02-02T09:00:00Z\nI'll send you the Tidecall deck in a bit\n"
        ),
    )];
    let recs = vec![R {
        due: Some("2030-02-02"),
        ..r(
            "a",
            "m1",
            "Brannoc will send the Tidecall deck.",
            "I'll send you the Tidecall deck in a bit",
        )
    }];
    let w = world(&docs, &recs);
    assert_ne!(band_basis(&w, "2030-02-02", "a").1, "reader_says_done");
    let _ = EF;
}
