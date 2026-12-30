//! Class tests of the `my_asks` fixes of person-recall (DECISIONS PH-1, PH-2, PH-3; blind audit #7 is a DEV set). Synthetic worlds
//! (invented people and products, years 2029-2031) read through `commitments.asks` as the product does; near-misses for each class;
//! corpus-growth variants x 0 / 30 unrelated documents.
//!
//! - `class_an_unrowed_dm_question_is_an_ask` (PH-1)
//! - `class_a_request_to_try_the_readers_thing_is_an_ask` (PH-2)
//! - `class_a_review_handoff_event_is_an_open_ask` (PH-3)

#![allow(clippy::needless_range_loop)] // the variant index names the record id and the message

use serde_json::{Map, Value, json};

use super::{D, R, World, asks_at, growth, r, world};

const ME: &str = "Tull, Brannoc <btull@example.com>";

/// A direct message (`Channel: DM with <name>`, a `D...` channel id) of one day: `(author, HH:MM, text)` in order.
fn dm(key: &'static str, date: &'static str, with: &str, msgs: &[(&str, &str, &str)]) -> D {
    let body: Vec<String> = msgs
        .iter()
        .map(|(a, t, x)| format!("--- {a} @ {date}T{t}:00-08:00\n{x}\n"))
        .collect();
    D {
        key,
        date,
        body: format!(
            "Source: slack\nId: sl-D0{}-{}\nSubject: DM with {with}: conversation\nDate: {date}\nChannel: DM with {with}\n\n{}\n",
            key.len(),
            date.replace('-', ""),
            body.join("\n")
        ),
    }
}

fn leak(s: String) -> &'static str {
    Box::leak(s.into_boxed_str())
}

fn with_growth(docs: &[D], recs: &[R], n: usize) -> World {
    let (gd, gr) = growth(n);
    let mut d = docs.to_vec();
    d.extend(gd);
    let mut rs = recs.to_vec();
    rs.extend(gr);
    world(&d, &rs)
}

/// The default view's asks, by rec id.
fn default_view(w: &World, as_of: &str) -> Map<String, Value> {
    let v = asks_at(&w.root, as_of, &json!({"limit": 200, "max_bytes": 28000}));
    let mut out = Map::new();
    for x in v["asks"].as_array().unwrap() {
        out.insert(x["rec_id"].as_str().unwrap().to_string(), x.clone());
    }
    out
}

const ASKERS: [&str; 6] = [
    "Marr, Ysolde <ymarr@example.com>",
    "Rook, Caspian <crook@example.com>",
    "Fyfe, Elowen <efyfe@example.com>",
    "Gale, Tamsin <tgale@example.com>",
    "Vance, Oriel <ovance@example.com>",
    "Quarry, Linnet <lquarry@example.com>",
];

/// PH-1: a direct message whose newest message from the other person is a question to the reader and no record holds it is an
/// open ask (an addressed action, asked by the author), in six wordings (one about a day still ahead); near-misses: the reader answered
/// after it, a record holds the question, small talk, a message to the room of a group conversation, a question more than two weeks
/// old, a reply that only quotes a question (`> ...`), a question about a day that passed more than the grace days ago.
#[test]
pub(super) fn class_an_unrowed_dm_question_is_an_ask() {
    let questions = [
        "I thought you took the cards out of all the Saltreed boxes I bought from you, was I wrong?",
        "did you get a chance to look at the Quillon draft?",
        "which day works for the Wrenfield sync next week?",
        "any idea where the Tidecall runbook lives these days?",
        "are you free for the Pennant review next Friday?",
        "Here is the Ossory plan for your review: https://docs.example.com/ossory",
    ];
    for n in [0usize, 30] {
        let mut docs = Vec::new();
        let mut recs = Vec::new();
        for (v, q) in questions.iter().enumerate() {
            let key = leak(format!("sl-2030-q{v}"));
            let date = leak(format!("2030-03-{:02}", 10 + v));
            docs.push(dm(
                key,
                date,
                &ASKERS[v].split('<').next().unwrap().trim().replace(',', ""),
                &[(ASKERS[v], "10:00", q)],
            ));
        }
        // near-misses
        docs.push(dm(
            "sl-2030-n0",
            "2030-03-12",
            "Ysolde Marr",
            &[
                (ASKERS[0], "09:00", "did you see the Marrowgate numbers?"),
                (ME, "09:30", "yes, looks good"),
            ],
        ));
        docs.push(dm(
            "sl-2030-n1",
            "2030-03-12",
            "Caspian Rook",
            &[(ASKERS[1], "09:00", "can you send the Hollin export today?")],
        ));
        recs.push(R {
            stated_by: Some("Rook, Caspian"),
            ..r(
                "n1rec",
                "sl-2030-n1",
                "Caspian Rook asks Brannoc Tull to send the Hollin export today.",
                "can you send the Hollin export today?",
            )
        });
        docs.push(dm(
            "sl-2030-n2",
            "2030-03-13",
            "Elowen Fyfe",
            &[(ASKERS[2], "09:00", "how was your weekend?")],
        ));
        docs.push(D {
            key: "sl-2030-n3",
            date: "2030-03-13",
            body: format!(
                "Source: slack\nId: sl-G0group-20300313\nSubject: Group DM with Gale and Vance: x\nDate: 2030-03-13\nChannel: Group DM with Tamsin Gale, Oriel Vance\n\n--- {} @ 2030-03-13T09:00:00-08:00\nwho has the Kestrel key?\n",
                ASKERS[3]
            ),
        });
        docs.push(dm(
            "sl-2030-n4",
            "2030-02-01",
            "Oriel Vance",
            &[(ASKERS[4], "09:00", "did the Fernhall rollout finish?")],
        ));
        // a reply that quotes the reader's question and answers it; a question about a day that has passed
        docs.push(dm(
            "sl-2030-n5",
            "2030-03-14",
            "Linnet Quarry",
            &[(
                ASKERS[5],
                "09:00",
                "> has this been raised with the Hollin leads yet?\nIt is going to be now",
            )],
        ));
        docs.push(dm(
            "sl-2030-n6",
            "2030-03-11",
            "Ysolde Marr",
            &[(ASKERS[0], "09:00", "You around this Wednesday?")],
        ));
        let w = with_growth(&docs, &recs, n);
        let view = default_view(&w, "2030-03-20");
        let unrowed: Vec<&Value> = view
            .values()
            .filter(|x| x["rec_id"].as_str().unwrap().starts_with("dmq-"))
            .collect();
        for (v, q) in questions.iter().enumerate() {
            let key = format!("sl-2030-q{v}");
            let hit = unrowed.iter().find(|x| x["source"]["doc_id"] == key.as_str());
            let x = hit.unwrap_or_else(|| {
                panic!(
                    "n={n} v{v}: the question {q:?} is no ask; view {:?}",
                    view.keys().collect::<Vec<_>>()
                )
            });
            assert_eq!(x["status"], "open", "n={n} v{v}");
            assert!(
                x["asked_by"]
                    .as_str()
                    .unwrap()
                    .contains(ASKERS[v].split(',').next().unwrap()),
                "n={n} v{v}: {x}"
            );
            assert!(
                x["quote"].as_str().unwrap().starts_with(&q[..20]),
                "n={n} v{v}: {x}"
            );
        }
        for k in [
            "sl-2030-n0",
            "sl-2030-n1",
            "sl-2030-n2",
            "sl-2030-n3",
            "sl-2030-n4",
            "sl-2030-n5",
            "sl-2030-n6",
        ] {
            assert!(
                !unrowed.iter().any(|x| x["source"]["doc_id"] == k),
                "n={n}: a near-miss {k} was made an unrowed ask"
            );
        }
    }
}

/// PH-2: someone else's request to try, test or use the reader's thing (`was wondering if I could try out your harness`) is an ask of
/// the reader, in six wordings; near-misses: the reader's own such question, a sentence that names nothing of the reader's (`could I
/// try the new build tonight`), a report with no leave asked.
#[test]
pub(super) fn class_a_request_to_try_the_readers_thing_is_an_ask() {
    let quotes = [
        "Was wondering if i could try out your harness for the Quillon checks on a fresh repo",
        "Could I test your Saltreed script on our staging account?",
        "would it be ok if I used your Tidecall dashboard template for our team?",
        "mind if we try your Wrenfield linter on the Pennant repo?",
        "Curious whether we could pilot your Ossory runner next sprint",
        "can we borrow your Hollin load test setup for the Kestrel launch?",
    ];
    let askers = [
        "Marr, Ysolde",
        "Rook, Caspian",
        "Fyfe, Elowen",
        "Gale, Tamsin",
        "Vance, Oriel",
        "Marr, Ysolde",
    ];
    for n in [0usize, 30] {
        let mut docs = Vec::new();
        let mut recs = Vec::new();
        for (v, q) in quotes.iter().enumerate() {
            let key = leak(format!("sl-2031-t{v}"));
            docs.push(dm(
                key,
                "2031-05-04",
                "someone",
                &[("Marr, Ysolde <ymarr@example.com>", "10:00", q)],
            ));
            recs.push(R {
                stated_by: Some(askers[v]),
                ..r(
                    leak(format!("t{v}")),
                    key,
                    &format!(
                        "{} asked Brannoc Tull whether they can try his tool (case {v}).",
                        askers[v]
                    ),
                    q,
                )
            });
        }
        let near = [
            (
                "Tull, Brannoc",
                "Could I try your Fernhall exporter on my laptop?",
            ),
            ("Rook, Caspian", "could I try the new Marrowgate build tonight"),
            (
                "Fyfe, Elowen",
                "We tried the Saltreed script yesterday and it worked.",
            ),
        ];
        for (k, (by, q)) in near.iter().enumerate() {
            let key = leak(format!("sl-2031-x{k}"));
            docs.push(dm(
                key,
                "2031-05-04",
                "someone",
                &[("Marr, Ysolde <ymarr@example.com>", "10:00", q)],
            ));
            recs.push(R {
                stated_by: Some(by),
                ..r(
                    leak(format!("x{k}")),
                    key,
                    &format!("{by} wondered about trying a tool."),
                    q,
                )
            });
        }
        let w = with_growth(&docs, &recs, n);
        let view = default_view(&w, "2031-05-06");
        // an ask of the reader is listed as asked of them (role `owner` or `addressee`); the reader's own action item is role `own`
        for v in 0..quotes.len() {
            let x = view
                .get(&format!("t{v}"))
                .unwrap_or_else(|| panic!("n={n} v{v}: {:?} is no ask", quotes[v]));
            assert_ne!(
                x["role"], "own",
                "n={n} v{v}: {:?} listed as the reader's own item",
                quotes[v]
            );
        }
        for k in 0..near.len() {
            if let Some(x) = view.get(&format!("x{k}")) {
                assert_eq!(
                    x["role"], "own",
                    "n={n}: near-miss {:?} read as an ask of the reader",
                    near[k]
                );
            }
        }
    }
}

/// PH-3: an event of someone else that says they sent the reader something for review (`X sent Brannoc Tull her draft for review`,
/// `Here's my summary for your review`) is an open ask of the reader with no due day, in six wordings; near-misses: sent to someone
/// else, shared with no review asked, the reader's own sending.
#[test]
pub(super) fn class_a_review_handoff_event_is_an_open_ask() {
    let cases = [
        (
            "Ysolde Marr sent Brannoc Tull her 2030 summary for review.",
            "Here's my 2030 summary for your review.",
        ),
        (
            "Caspian Rook shared the Quillon design with Brannoc for feedback.",
            "Sharing the Quillon design for your feedback",
        ),
        (
            "Elowen Fyfe sent Brannoc Tull the Saltreed budget for approval.",
            "Attached is the Saltreed budget for your approval.",
        ),
        (
            "Tamsin Gale forwarded Brannoc the Tidecall runbook for sign-off.",
            "Forwarding the Tidecall runbook for sign-off",
        ),
        (
            "Oriel Vance sent Brannoc Tull the Pennant plan.",
            "Could you take a look at the Pennant plan when you can?",
        ),
        (
            "Ysolde Marr gave Brannoc her Ossory notes.",
            "Here are my Ossory notes, let me know what you think",
        ),
    ];
    let by = [
        "Marr, Ysolde",
        "Rook, Caspian",
        "Fyfe, Elowen",
        "Gale, Tamsin",
        "Vance, Oriel",
        "Marr, Ysolde",
    ];
    for n in [0usize, 30] {
        let mut docs = Vec::new();
        let mut recs = Vec::new();
        for (v, (t, q)) in cases.iter().enumerate() {
            let key = leak(format!("em-2029-h{v}"));
            docs.push(D {
                key,
                date: "2029-11-20",
                body: format!(
                    "Source: email\nSubject: summary {v}\nFrom: {}\nDate: 2029-11-20\n\n{q}\n",
                    by[v]
                ),
            });
            recs.push(R {
                kind: "event",
                status: "done",
                owner: None,
                owner_surface: Some(by[v]),
                stated_by: Some(by[v]),
                due: Some("2029-11-20"),
                ..r(leak(format!("h{v}")), key, t, q)
            });
        }
        let near = [
            (
                "Marr, Ysolde",
                "Ysolde Marr sent Caspian Rook her summary for review.",
                "Here's my summary for your review.",
            ),
            (
                "Rook, Caspian",
                "Caspian Rook shared his planning notes with Brannoc Tull.",
                "I have shared my notes at the link.",
            ),
            (
                "Tull, Brannoc",
                "Brannoc Tull sent Ysolde the draft for review.",
                "Here's the draft for your review.",
            ),
        ];
        for (k, (b, t, q)) in near.iter().enumerate() {
            let key = leak(format!("em-2029-x{k}"));
            docs.push(D {
                key,
                date: "2029-11-20",
                body: format!("Source: email\nSubject: n {k}\nFrom: {b}\nDate: 2029-11-20\n\n{q}\n"),
            });
            recs.push(R {
                kind: "event",
                status: "done",
                owner: None,
                owner_surface: Some(b),
                stated_by: Some(b),
                ..r(leak(format!("hx{k}")), key, t, q)
            });
        }
        let w = with_growth(&docs, &recs, n);
        let view = default_view(&w, "2029-11-25");
        for v in 0..cases.len() {
            let x = view
                .get(&format!("h{v}"))
                .unwrap_or_else(|| panic!("n={n} v{v}: {:?} is no ask", cases[v].0));
            assert_eq!(x["status"], "open", "n={n} v{v}");
            assert!(
                x["due"].is_null(),
                "n={n} v{v}: the sending day is no due day: {x}"
            );
            assert_ne!(x["band"], "done", "n={n} v{v}");
        }
        for k in 0..near.len() {
            assert!(
                !view.contains_key(&format!("hx{k}")),
                "n={n}: near-miss {:?} listed",
                near[k].1
            );
        }
    }
}
