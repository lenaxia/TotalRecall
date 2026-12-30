//! Class tests of the `my_asks` fixes of asks-a6b (DECISIONS A6b-1, A6b-2, A6b-4, A6b-5, A6b-6; blind audits #5 and #6 are DEV sets).
//! Synthetic worlds (invented people and products, years 2029-2031) read through `commitments.asks` as the product does; near-misses
//! for each class; corpus-growth variants x 0 / 30 unrelated documents.
//!
//! - `class_a_question_answered_by_another_is_done` (A6b-1)
//! - `class_a_fallback_offer_for_a_past_day_is_moot` (A6b-2)
//! - `class_a_routing_ask_handed_off_is_done` (A6b-4)
//! - `class_a_copy_answered_in_its_thread_answers_the_ask` (A6b-5)
//! - `class_an_act_in_progress_lapses_with_its_day` (A6b-6)

#![allow(clippy::type_complexity)] // tables of synthetic variants

use serde_json::{Map, Value, json};

use super::{D, R, World, asks_at, doc, growth, r, thread, world};
use crate::settle::{answers_question, fallback_offer, identifiers, in_progress, info_question, routes_work};

const ME: &str = "Tull, Brannoc <btull@example.com>";
const YS: &str = "Marr, Ysolde <ymarr@example.com>";
const CR: &str = "Rook, Caspian <crook@example.com>";
const TG: &str = "Gale, Tamsin <tgale@example.com>";

fn leak(s: String) -> &'static str {
    Box::leak(s.into_boxed_str())
}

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

/// Every ask in every band, by rec id (copies included); and the default view's rec ids.
fn views(w: &World, as_of: &str) -> (Map<String, Value>, Vec<String>) {
    let all = asks_at(
        &w.root,
        as_of,
        &json!({"include_done": true, "include_stale": true, "include_involved": true, "include_lapsed": true,
                "limit": 200, "max_bytes": 28000}),
    );
    let mut out = Map::new();
    for x in all["asks"].as_array().unwrap() {
        out.insert(x["rec_id"].as_str().unwrap().to_string(), x.clone());
        for c in x["copies"].as_array().unwrap() {
            out.insert(c.as_str().unwrap().to_string(), x.clone());
        }
    }
    let def = asks_at(&w.root, as_of, &json!({"limit": 200, "max_bytes": 28000}));
    let ids = def["asks"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| x["rec_id"].as_str().unwrap().to_string())
        .collect();
    (out, ids)
}

fn said(
    id: &'static str,
    doc: &'static str,
    text: &str,
    quote: &str,
    by: &'static str,
    at: &'static str,
) -> R {
    R {
        stated_by: Some(by),
        stated_at: Some(at),
        ..r(id, doc, text, quote)
    }
}

fn event(
    id: &'static str,
    doc: &'static str,
    text: &str,
    quote: &str,
    by: &'static str,
    at: &'static str,
) -> R {
    R {
        kind: "event",
        status: "done",
        owner: None,
        owner_surface: None,
        ..said(id, doc, text, quote, by, at)
    }
}

/// A6b-1 (class `a question answered by another participant is done`): an information question put to the reader in a chat thread
/// (`@Brannoc Ivo has 12. Are they all X?`, `Which ...?`, `How many ...?`, a record `<A> asked <B> whether ...`) that another
/// participant answered in the same thread with a finished statement on the same item (`for Ivo, all 12 are X`): band `done`, basis
/// `answered_by_other`. Near-misses stay open: a request to act answered by someone else's report, an answer on another item, a
/// question back, the same in a mail thread, the reader's own commitment.
#[test]
pub(super) fn class_a_question_answered_by_another_is_done() {
    for (t, q, want) in [
        (
            "",
            "@Brannoc Tull Ivo has 12. Are they all Larch cert renewals?",
            true,
        ),
        ("", "Which region is the Quarry canary in?", true),
        (
            "",
            "thanks. How many Saltash hosts are still on the old kernel?",
            true,
        ),
        ("", "Is the Tidewell freeze still on for March?", true),
        (
            "Ysolde asked Brannoc whether the Fenwick alarms are paging.",
            "Fenwick alarms paging?",
            true,
        ),
        ("", "Do the Pellow dashboards use the new schema?", true),
        ("", "Can you fix the Larch cert renewals?", false),
        ("", "Could you send the Quarry canary notes?", false),
        ("", "How about we move the Saltash review?", false),
        ("", "Please review the Tidewell doc.", false),
        ("", "The Ivel numbers are in.", false),
    ] {
        assert_eq!(info_question(t, q), want, "{t} | {q}");
    }
    let none = |_: &str| false;
    let q = "Are all of Ivo's findings Larch cert renewals?";
    assert!(answers_question(
        q,
        "event",
        "done",
        "All of Ivo's findings are Larch cert renewals.",
        &none
    ));
    assert!(answers_question(
        q,
        "decision",
        "done",
        "Ivo's findings are Larch cert renewals, not patching.",
        &none
    ));
    assert!(!answers_question(
        q,
        "action",
        "open",
        "Ivo will check the Larch cert renewals.",
        &none
    ));
    assert!(!answers_question(
        q,
        "event",
        "done",
        "Caspian asked Ivo whether the Larch cert renewals are done.",
        &none
    ));
    assert!(!answers_question(
        q,
        "event",
        "done",
        "The Quarry canary moved to the west region.",
        &none
    ));
    assert!(!answers_question(
        q,
        "event",
        "done",
        "Not sure which Larch cert renewals are Ivo's?",
        &none
    ));
    // in the view: (id, question to the reader, record text, the other's answer, answer record, chat?, expected band)
    let cases: [(&str, &str, &str, &str, &str, bool, &str); 9] = [
        (
            "a1",
            "@Brannoc Tull Ivo has 12. Are they all Larch cert renewals?",
            "Ysolde asked Brannoc whether Ivo's 12 findings are all Larch cert renewals.",
            "for Ivo, all 12 are Larch cert renewals",
            "All 12 of Ivo's findings are Larch cert renewals.",
            true,
            "done",
        ),
        (
            "a2",
            "@Brannoc Tull which region is the Quarry canary running in?",
            "Ysolde asked Brannoc which region the Quarry canary runs in.",
            "The Quarry canary is running in the west region",
            "The Quarry canary runs in the west region.",
            true,
            "done",
        ),
        (
            "a3",
            "@Brannoc Tull how many Saltash hosts are still on the old kernel?",
            "Ysolde asked Brannoc how many Saltash hosts remain on the old kernel.",
            "Nine Saltash hosts are still on the old kernel, the rest moved",
            "Nine Saltash hosts remain on the old kernel.",
            true,
            "done",
        ),
        (
            "a4",
            "@Brannoc Tull is the Tidewell freeze still on for March?",
            "Ysolde asked Brannoc whether the Tidewell freeze is still on for March.",
            "Tidewell freeze is lifted, it ended last week",
            "The Tidewell freeze was lifted.",
            true,
            "done",
        ),
        // near-misses
        (
            "n1",
            "@Brannoc Tull can you fix the Pellow cert renewals?",
            "Ysolde asked Brannoc to fix the Pellow cert renewals.",
            "the Pellow cert renewals are all listed in the Pellow sheet",
            "The Pellow cert renewals are listed in the Pellow sheet.",
            true,
            "undated",
        ),
        (
            "n2",
            "@Brannoc Tull are the Ossory backups encrypted?",
            "Ysolde asked Brannoc whether the Ossory backups are encrypted.",
            "the Wrenfield audit finished yesterday",
            "The Wrenfield access review finished.",
            true,
            "undated",
        ),
        (
            "n3",
            "@Brannoc Tull do the Brisk dashboards use the new schema?",
            "Ysolde asked Brannoc whether the Brisk dashboards use the new schema.",
            "Not sure, are the Brisk dashboards on the new schema?",
            "Caspian asked whether the Brisk dashboards use the new schema.",
            true,
            "undated",
        ),
        (
            "n4",
            "Brannoc, are the Fenwick alarms all paging alarms?",
            "Ysolde asked Brannoc whether the Fenwick alarms are all paging alarms.",
            "All the Fenwick alarms are paging alarms",
            "All the Fenwick alarms are paging alarms.",
            false,
            "undated",
        ),
        (
            "n5",
            "@Brannoc Tull Ivel has 4 left. Are they all Ivel schema fixes?",
            "Brannoc will check whether the 4 Ivel items are all schema fixes.",
            "All 4 Ivel items are Ivel schema fixes",
            "All 4 remaining Ivel items are schema fixes.",
            true,
            "undated",
        ),
    ];
    let mut docs = Vec::new();
    let mut recs = Vec::new();
    for (i, (id, q, text, ans, ans_rec, is_chat, _)) in cases.iter().enumerate() {
        let key = leak(format!("q{i}"));
        let day = leak(format!("2030-0{}-{:02}", 3 + i % 6, 3 + i));
        if *is_chat {
            docs.push(chat(
                key,
                day,
                "#larch-managers",
                &[(YS, "09:00", q), (CR, "09:10", ans)],
            ));
        } else {
            let th = thread(&[
                (YS, &format!("{day}T09:00:00"), q),
                (CR, &format!("{day}T09:10:00"), ans),
            ]);
            docs.push(doc(key, "email", day, "Question", &format!("From: {YS}\n\n{th}")));
        }
        let mut rec = said(id, key, text, q, "Marr, Ysolde", day);
        if *id == "n5" {
            rec.stated_by = Some("Tull, Brannoc"); // the reader's own commitment, not a question to them
        }
        recs.push(rec);
        recs.push(event(
            leak(format!("{id}x")),
            key,
            ans_rec,
            ans,
            "Rook, Caspian",
            day,
        ));
    }
    for grow in [0usize, 30] {
        let w = with_growth(&docs, &recs, grow);
        let (all, def) = views(&w, "2030-12-20");
        for (id, _, _, _, _, _, want) in &cases {
            let x = all.get(*id).unwrap_or_else(|| panic!("{id} (+{grow}) listed"));
            if *id == "n5" {
                assert_ne!(
                    x["closure"]["basis"],
                    json!("answered_by_other"),
                    "{id} (+{grow}): {x}"
                );
                continue;
            }
            assert_eq!(x["band"], json!(want), "{id} (+{grow}): {x}");
            if *want == "done" {
                assert_eq!(x["closure"]["basis"], json!("answered_by_other"), "{id}");
                assert!(!def.contains(&(*id).to_string()), "{id}: out of the default view");
            }
        }
    }
}

/// A6b-2 (class `a fallback offer for a past day is moot`): the reader's own offer to stand in when other people are absent (`if both
/// Ysolde and Caspian are out I can run it`, `if Tamsin is OOO I'll cover`, `in case Caspian can't make it`, `if nobody else can`) for
/// a dated event: once the day has passed by the grace period it is `lapsed` (basis `fallback_past`), never overdue and never done.
/// Near-misses stay overdue or open: a firm promise, someone else's words naming the reader as the fallback, a day not yet past.
#[test]
pub(super) fn class_a_fallback_offer_for_a_past_day_is_moot() {
    for (q, want) in [
        ("if both Ysolde and Caspian are out I can moderate", true),
        ("If Tamsin is OOO tomorrow I'll cover the Larch standup", true),
        (
            "in case Caspian can't make it I can present the Quarry numbers",
            true,
        ),
        ("if nobody else can, I'll take the Saltash demo", true),
        ("if @Oriel is still out I will run the Tidewell review", true),
        ("if Elowen and Ysolde are both away I can host", true),
        ("I will moderate the Larch review", false),
        ("if the Quarry numbers are out I can present them", false),
        ("if you are free, join the Saltash demo", false),
    ] {
        assert_eq!(fallback_offer(q), want, "{q}");
    }
    // (id, quote, by the reader?, due, expected band at as_of)
    let cases: [(&str, &str, bool, &str, &str); 9] = [
        (
            "f1",
            "if both Ysolde and Caspian are out I can moderate the Larch review",
            true,
            "2030-05-06",
            "lapsed",
        ),
        (
            "f2",
            "If Tamsin is OOO I'll cover the Quarry standup",
            true,
            "2030-05-07",
            "lapsed",
        ),
        (
            "f3",
            "in case Caspian can't make it I can present the Saltash numbers",
            true,
            "2030-05-08",
            "lapsed",
        ),
        (
            "f4",
            "if nobody else can, I'll take the Tidewell demo",
            true,
            "2030-05-09",
            "lapsed",
        ),
        (
            "f5",
            "if Oriel is still out I will run the Ivel review",
            true,
            "2030-05-10",
            "lapsed",
        ),
        (
            "f6",
            "if Elowen and Ysolde are both away I can host the Pellow sync",
            true,
            "2030-05-11",
            "lapsed",
        ),
        // near-misses
        (
            "m1",
            "I will moderate the Brisk review",
            true,
            "2030-05-06",
            "overdue",
        ),
        (
            "m2",
            "if both Ysolde and Caspian are out Brannoc can moderate the Ossory review",
            false,
            "2030-05-06",
            "overdue",
        ),
        (
            "m3",
            "if Tamsin is OOO I'll cover the Wexcombe standup",
            true,
            "2030-05-30",
            "due_soon",
        ),
    ];
    let mut docs = Vec::new();
    let mut recs = Vec::new();
    for (i, (id, q, mine, due, _)) in cases.iter().enumerate() {
        let key = leak(format!("f{i}"));
        let day = "2030-05-05";
        let who = if *mine { ME } else { TG };
        docs.push(chat(
            key,
            day,
            "#larch-leads",
            &[(YS, "09:00", "who runs it tomorrow?"), (who, "09:05", q)],
        ));
        recs.push(R {
            status: "hedged",
            due: Some(due),
            ..said(
                id,
                key,
                &format!("Brannoc will stand in ({id})."),
                q,
                if *mine { "Tull, Brannoc" } else { "Gale, Tamsin" },
                day,
            )
        });
    }
    for grow in [0usize, 30] {
        let w = with_growth(&docs, &recs, grow);
        let (all, def) = views(&w, "2030-05-25");
        for (id, _, _, _, want) in &cases {
            let x = all.get(*id).unwrap_or_else(|| panic!("{id} (+{grow}) listed"));
            assert_eq!(x["band"], json!(want), "{id} (+{grow}): {x}");
            if *want == "lapsed" {
                assert_eq!(x["lapsed"]["basis"], json!("fallback_past"), "{id}");
                assert!(!def.contains(&(*id).to_string()), "{id}: out of the default view");
            }
        }
    }
}

/// A6b-4 (class `a routing ask handed off is done`): an ask whose act is to route the work (`find me a POC to triage <ticket>`,
/// `point me to who should own <account>`) or the reader's promise to have someone look at it (`will have my on-call look at it`) is
/// done when the reader, within 14 days, asks another person to do something that names the same identifier (a ticket key, a long
/// number): basis `handed_off`. Near-misses stay open: an ask to do the work itself, a handoff naming another identifier, a request
/// written by someone else, a report of asking, a handoff after the window.
#[test]
pub(super) fn class_a_routing_ask_handed_off_is_done() {
    for (t, want) in [
        ("Can you kindly find me a POC to triage this", true),
        (
            "Ysolde asks Brannoc for a point of contact for ticket LRCH-4411.",
            true,
        ),
        ("point me to who should own the Quarry account", true),
        ("sounds good, I'll have my on call check it", true),
        ("I'll get someone on my team to look at the Saltash alarm", true),
        ("please forward this to the right person", true),
        ("please fix LRCH-4411", false),
        ("can you review the Quarry design", false),
        ("I will look at it", false),
    ] {
        assert_eq!(routes_work(t), want, "{t}");
    }
    assert!(identifiers("finding for account 40221997331.").contains("40221997331"));
    assert!(identifiers("ticket Q520011234 is stuck").contains("Q520011234"));
    assert!(identifiers("costs $12,500.00").is_empty());
    // (id, ask quote, ask text, the reader's later request, its record text, handoff author is the reader, days later, expected)
    let cases: [(&str, &str, &str, &str, &str, bool, usize, &str); 9] = [
        (
            "h1",
            "Can you kindly find me a POC to triage LRCH-4411",
            "Ysolde asks Brannoc for a point of contact to prioritise ticket LRCH-4411.",
            "Hi Caspian, can you please take a look at LRCH-4411?",
            "Caspian agreed to look at ticket LRCH-4411 at Brannoc's request.",
            true,
            2,
            "done",
        ),
        (
            "h2",
            "sounds good, I'll have my on call check it",
            "Brannoc will have his on-call look at the finding for account 40221997331.",
            "Hi Caspian, can you please look at the finding on account 40221997331?",
            "Caspian will look at the finding for account 40221997331.",
            true,
            0,
            "done",
        ),
        (
            "h3",
            "can you point me to who should own QRY-9120",
            "Tamsin asks Brannoc who should own QRY-9120.",
            "Caspian can you own QRY-9120 going forward",
            "Caspian will own QRY-9120.",
            true,
            5,
            "done",
        ),
        (
            "h4",
            "please forward this to the right person: SLT-3304",
            "Ysolde asks Brannoc to forward SLT-3304 to the right person.",
            "Caspian please take SLT-3304",
            "Caspian will take SLT-3304.",
            true,
            1,
            "done",
        ),
        // near-misses
        (
            "k1",
            "please fix TDW-7781",
            "Ysolde asks Brannoc to fix TDW-7781.",
            "Caspian can you look at TDW-7781 too",
            "Caspian will look at TDW-7781.",
            true,
            1,
            "undated",
        ),
        (
            "k2",
            "Could you help me with a POC for IVL-2201",
            "Ysolde asks Brannoc for a POC for IVL-2201.",
            "Caspian can you look at IVL-2299",
            "Caspian will look at IVL-2299.",
            true,
            1,
            "undated",
        ),
        (
            "k3",
            "Could you help me with a POC for PLW-5512",
            "Ysolde asks Brannoc for a POC for PLW-5512.",
            "Caspian can you look at PLW-5512",
            "Caspian will look at PLW-5512.",
            false,
            1,
            "undated",
        ),
        (
            "k4",
            "Could you help me with a POC for BRK-6620",
            "Ysolde asks Brannoc for a POC for BRK-6620.",
            "Caspian did you see BRK-6620?",
            "Brannoc asked Caspian whether he had seen BRK-6620.",
            true,
            1,
            "undated",
        ),
        (
            "k5",
            "Could you help me with a POC for OSR-1180",
            "Ysolde asks Brannoc for a POC for OSR-1180.",
            "Caspian can you take OSR-1180",
            "Caspian will take OSR-1180.",
            true,
            20,
            "undated",
        ),
    ];
    let mut docs = Vec::new();
    let mut recs = Vec::new();
    for (i, (id, q, text, req, req_text, mine, later, _)) in cases.iter().enumerate() {
        let (k1, k2) = (leak(format!("h{i}a")), leak(format!("h{i}b")));
        let day = leak(format!("2031-02-{:02}", 1 + i));
        let then = leak(format!(
            "2031-0{}-{:02}",
            2 + (1 + i + later) / 28,
            1 + (i + later) % 28
        ));
        let own = text.starts_with("Brannoc");
        let first = if own {
            (YS, "09:00", "raising a finding on your account")
        } else {
            (YS, "09:00", *q)
        };
        let mut m = vec![first];
        if own {
            m.push((ME, "09:30", *q));
        }
        docs.push(chat(k1, day, "DM with Ysolde Marr", &m));
        let author = if *mine { ME } else { TG };
        docs.push(chat(
            k2,
            then,
            if *mine {
                "DM with Caspian Rook"
            } else {
                "DM with Tamsin Gale"
            },
            &[(author, "10:00", req), (CR, "10:01", "sure")],
        ));
        recs.push(if own {
            said(id, k1, text, q, "Tull, Brannoc", day)
        } else {
            said(id, k1, text, q, "Marr, Ysolde", day)
        });
        recs.push(R {
            owner: Some("crook"),
            owner_surface: Some("Caspian Rook"),
            ..r(leak(format!("{id}x")), k2, req_text, req)
        });
    }
    for grow in [0usize, 30] {
        let w = with_growth(&docs, &recs, grow);
        let (all, _) = views(&w, "2031-03-28");
        for (id, _, _, _, _, _, _, want) in &cases {
            let x = all.get(*id).unwrap_or_else(|| panic!("{id} (+{grow}) listed"));
            assert_eq!(x["band"], json!(want), "{id} (+{grow}): {x}");
            if *want == "done" {
                assert_eq!(x["closure"]["basis"], json!("handed_off"), "{id}");
                assert_eq!(x["closure"]["owner"], json!("Caspian Rook"), "{id}");
            }
        }
    }
}

/// A6b-6 (class `an act in progress lapses with its day`): the reader's undated words in a chat that report an act in progress (`I'm
/// pushing back on them`, `I'm pinging the owners`) or set it inside the conversation (`I'm on the call now and will reply`,
/// `before the discussion starts`) have the day they were said as their window: `lapsed` (basis `in_progress`) once it is past the
/// grace period. Near-misses keep their band: a plan (`I'm going to`), a time of its own (`tomorrow`, a weekday), a state (`I'm out`),
/// someone else's words, the same words in mail.
#[test]
pub(super) fn class_an_act_in_progress_lapses_with_its_day() {
    for (q, want) in [
        ("I'm pushing back on them but this is not okay", true),
        ("I'm on the call now and will reply to the review notes", true),
        ("Will be in office before discussion starts", true),
        ("I'm pinging the Larch owners now", true),
        ("I am currently drafting the Quarry reply", true),
        ("I'm in the meeting, will answer there", true),
        ("I'm going to push back on the Saltash vendor", false),
        ("I'm planning to send the Tidewell notes", false),
        ("I'm sending the Ivel deck tomorrow", false),
        ("I'm reviewing it Friday", false),
        ("I'm out today", false),
        ("I'm happy to help with Pellow", false),
    ] {
        assert_eq!(in_progress(q), want, "{q}");
    }
    // (id, quote, the reader's words?, chat?, expected band)
    let cases: [(&str, &str, bool, bool, &str); 10] = [
        (
            "p1",
            "I'm pushing back on the Larch vendor, this is not okay",
            true,
            true,
            "lapsed",
        ),
        (
            "p2",
            "I'm on the call now and will reply to the Quarry notes",
            true,
            true,
            "lapsed",
        ),
        (
            "p3",
            "Will be in office before the discussion starts for the Saltash read",
            true,
            true,
            "lapsed",
        ),
        ("p4", "I'm pinging the Tidewell owners now", true, true, "lapsed"),
        (
            "p5",
            "I am currently drafting the Ivel reply",
            true,
            true,
            "lapsed",
        ),
        (
            "p6",
            "I'm in the meeting and will answer the Pellow questions there",
            true,
            true,
            "lapsed",
        ),
        // near-misses
        (
            "o1",
            "I'm going to push back on the Brisk vendor",
            true,
            true,
            "undated",
        ),
        (
            "o2",
            "I'm sending the Ossory deck tomorrow",
            true,
            true,
            "undated",
        ),
        (
            "o3",
            "I'm pushing back on the Wexcombe vendor, this is not okay",
            false,
            true,
            "undated",
        ),
        // not a chat: A6b-6 never lapses it; status-asks SR-1 lists the reader's progress report with the asks that only involve them
        (
            "o4",
            "I'm pushing back on the Fenwick vendor, this is not okay",
            true,
            false,
            "involves",
        ),
    ];
    let mut docs = Vec::new();
    let mut recs = Vec::new();
    for (i, (id, q, mine, is_chat, _)) in cases.iter().enumerate() {
        let key = leak(format!("p{i}"));
        let day = leak(format!("2029-10-{:02}", 2 + i));
        let who = if *mine { ME } else { TG };
        if *is_chat {
            docs.push(chat(
                key,
                day,
                "#larch-leads",
                &[(YS, "09:00", "status on this?"), (who, "09:05", q)],
            ));
        } else {
            let th = thread(&[
                (YS, &format!("{day}T09:00:00"), "status on this?"),
                (who, &format!("{day}T09:05:00"), q),
            ]);
            docs.push(doc(key, "email", day, "Status", &format!("From: {YS}\n\n{th}")));
        }
        recs.push(said(
            id,
            key,
            &format!("Brannoc will handle it ({id})."),
            q,
            if *mine { "Tull, Brannoc" } else { "Gale, Tamsin" },
            day,
        ));
    }
    for grow in [0usize, 30] {
        let w = with_growth(&docs, &recs, grow);
        let (all, def) = views(&w, "2029-11-20");
        for (id, _, mine, _, want) in &cases {
            let x = all.get(*id).unwrap_or_else(|| panic!("{id} (+{grow}) listed"));
            if !*mine {
                assert_ne!(x["band"], json!("lapsed"), "{id} (+{grow}): {x}");
                continue;
            }
            assert_eq!(x["band"], json!(want), "{id} (+{grow}): {x}");
            if *want == "lapsed" {
                assert_eq!(x["lapsed"]["basis"], json!("in_progress"), "{id}");
                assert!(!def.contains(&(*id).to_string()), "{id}: out of the default view");
            }
        }
    }
}

/// Hide each `(copy, canonical)` through the commitment corrections, as the `duplicate` rule does (a sidecar entry with its canonical
/// and the `duplicate` flag), written with `commitments fix apply`.
fn hide_copies(w: &World, pairs: &[(String, String)]) {
    let ws = tks_workspace::Workspace::open(&w.root, false, None).unwrap();
    let store = ws.open_store_raw(false).unwrap();
    let mut corr = Map::new();
    for (dup, canon) in pairs {
        corr.insert(dup.clone(), json!({"rec_id": dup, "doc": "", "rules": ["duplicate"], "set": {"flags": "duplicate"},
            "old": {"flags": Value::Null}, "evidence": ["duplicate: same message"], "canonical": canon, "hide": "duplicate",
            "source": "rule"}));
    }
    let plan = json!({"version": 1, "corrections": corr});
    let undo = w.root.join("undo-copy.json");
    tks_commitment_fix::ops::apply(&store, &ws, &plan, &undo, false).unwrap();
}

/// A6b-5 (class `a copy answered in its thread answers the ask`): one message stored twice (a channel's day document and the thread
/// document of the same message) is one ask with one copy hidden; when the reader answered in the hidden copy's thread (`done`,
/// `filled in mine`), that answer is the ask's (band `done` by AC-1c, or `answered`, with `closure.copy` naming the copy). Near-misses:
/// no reply in the copy's thread, a reply of someone else there, a copy not hidden as a copy (two asks).
#[test]
pub(super) fn class_a_copy_answered_in_its_thread_answers_the_ask() {
    // (id, ask, the reader's reply in the copy's thread (or another's), the reader wrote it, hide the copy, expected band)
    let cases: [(&str, &str, &str, bool, bool, &str); 7] = [
        (
            "c1",
            "@Brannoc Tull please evaluate your Larch rows to fill that column.",
            "done",
            true,
            true,
            "done",
        ),
        (
            "c2",
            "@Brannoc Tull can you add your Quarry estimates to the sheet?",
            "done, added mine",
            true,
            true,
            "done",
        ),
        (
            "c3",
            "@Brannoc Tull please update the Saltash owners in the doc",
            "This has been completed.",
            true,
            true,
            "done",
        ),
        (
            "c4",
            "@Brannoc Tull can you review the Tidewell rollout notes?",
            "will look after lunch",
            true,
            true,
            // ax3 RAS-7: a reply that only puts the ask off answers nothing
            "undated",
        ),
        // near-misses
        (
            "k1",
            "@Brannoc Tull please evaluate your Ivel rows to fill that column.",
            "",
            true,
            true,
            "undated",
        ),
        (
            "k2",
            "@Brannoc Tull can you add your Pellow estimates to the sheet?",
            "done",
            false,
            true,
            "undated",
        ),
        (
            "k3",
            "@Brannoc Tull please update the Brisk owners in the doc",
            "done",
            true,
            false,
            "undated",
        ),
    ];
    let mut docs = Vec::new();
    let mut recs = Vec::new();
    for (i, (id, q, reply, mine, _, _)) in cases.iter().enumerate() {
        let (day_doc, th_doc) = (leak(format!("c{i}d")), leak(format!("c{i}t")));
        let day = leak(format!("2031-0{}-{:02}", 1 + i % 8, 4 + i));
        docs.push(chat(
            day_doc,
            day,
            "#larch-managers",
            &[
                (YS, "11:00", "the sheet is updated"),
                (YS, "13:14", q),
                (CR, "14:00", "I moved my rows"),
            ],
        ));
        let mut th = vec![(TG, "11:39", "also need a separate column"), (YS, "13:14", *q)];
        if !reply.is_empty() {
            th.push((if *mine { ME } else { CR }, "15:35", *reply));
        }
        docs.push(chat(th_doc, day, "#larch-managers", &th));
        let text = format!("Brannoc must do what Ysolde asked ({id}).");
        recs.push(said(id, day_doc, &text, q, "Marr, Ysolde", day));
        recs.push(said(
            leak(format!("{id}c")),
            th_doc,
            &text,
            q,
            "Marr, Ysolde",
            day,
        ));
    }
    for grow in [0usize, 30] {
        let w = with_growth(&docs, &recs, grow);
        let pairs: Vec<(String, String)> = cases
            .iter()
            .filter(|c| c.4)
            .map(|c| (format!("{}c", c.0), c.0.to_string()))
            .collect();
        hide_copies(&w, &pairs);
        let (all, _) = views(&w, "2031-12-20");
        for (id, _, reply, _, hide, want) in &cases {
            let x = all.get(*id).unwrap_or_else(|| panic!("{id} (+{grow}) listed"));
            if !*hide {
                // two asks of one text are one group already (the view's own text key); the copy's thread closure is its own
                continue;
            }
            assert_eq!(
                x["rec_id"],
                json!(id),
                "{id} (+{grow}): the ask heads its copy: {x}"
            );
            assert_eq!(x["band"], json!(want), "{id} (+{grow}): {x}");
            if !reply.is_empty() && *want != "undated" {
                assert_eq!(x["closure"]["copy"], json!(format!("{id}c")), "{id}: {x}");
            }
        }
    }
}
