//! Class tests of stale-asks APP-1 (C3-3 (a), critic3; the live rows `Attend the ... Talk on <day>` and `will have a follow-up on
//! Monday` are DEV): an open ask to attend an appointment whose day has passed lapses, basis `appointment_past`.
//! Synthetic worlds (invented people and products, years 2029-2031) read through `commitments.asks`: a mail invite, a chat promise, a
//! meeting summary's follow-up, a ticket's sync, a 1:1 the reader agreed to continue, a talk asked of the reader, at several dates;
//! near-misses (a task around a meeting: schedule / reach out / discuss / share in the team chat; `meet the deadline`; a proposed time
//! still waiting on the reader; `pending ... confirmation`; the reader's fallback offer to run a meeting, which keeps A6b-2's
//! `fallback_past`; a day still ahead or within AC-6's grace; no day); corpus growth x 0 / 30 unrelated documents.

#![allow(clippy::too_many_lines)] // tables of synthetic variants

use serde_json::{Map, Value, json};

use super::{D, R, World, asks_at, doc, growth, r, world};

const ME: &str = "Tull, Brannoc <btull@example.com>";
const YS: &str = "Marr, Ysolde <ymarr@example.com>";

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

/// Every ask in every band by rec id, and the default view's rec ids.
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

/// (id, source kind, record text, quote, due, `as_of`, lapses?)
type Case = (
    &'static str,
    &'static str,
    &'static str,
    &'static str,
    &'static str,
    &'static str,
    bool,
);

#[test]
pub(super) fn class_st_past_appointment_lapses() {
    for (t, q, want) in [
        (
            "Attend the Larch all-hands on Tuesday, March 4, 10:00-11:00 AM PT.",
            "Please attend the Larch all-hands",
            true,
        ),
        (
            "Brannoc Tull will have a follow-up on Monday about the Quarry outage.",
            "will have a follow up on Monday",
            true,
        ),
        (
            "Brannoc Tull agreed to continue the 1:1 with Ysolde Marr today.",
            "sure, lets continue today",
            true,
        ),
        (
            "Brannoc Tull will join the Saltash design review on 2030-02-11.",
            "I'll join the Saltash review",
            true,
        ),
        (
            "Brannoc Tull and Oriel Vance will meet on Thursday to go over the Tidewell numbers.",
            "let's meet Thursday",
            true,
        ),
        (
            "Brannoc Tull will hop on the Pellow call tomorrow morning.",
            "I'll hop on tomorrow",
            true,
        ),
        (
            "Brannoc Tull will schedule a meeting with the Larch team.",
            "I'll set something up",
            false,
        ),
        (
            "Brannoc Tull will reach out to Oriel Vance about the Quarry hosts.",
            "I'll reach out to him",
            false,
        ),
        (
            "Discuss the Saltash launch plan with the product team.",
            "Discuss the plan",
            false,
        ),
        (
            "Brannoc Tull will share the Pellow skill package in the team chat today.",
            "share it in the chat",
            false,
        ),
        (
            "Brannoc Tull must meet the Tidewell deadline on Friday.",
            "we need to meet the deadline",
            false,
        ),
        (
            "Brannoc Tull and Ysolde Marr will meet on Wednesday at 9am, pending Brannoc's confirmation.",
            "does 9am work?",
            false,
        ),
        (
            "Ysolde Marr asked Brannoc Tull whether 3pm works for the Ivel sync.",
            "does 3pm work for the sync?",
            false,
        ),
        (
            "By 3/14, confirm with leadership whether each Brisk pipeline meets the goal metrics.",
            "please confirm",
            false,
        ),
    ] {
        assert_eq!(crate::appointment::is_appointment(t, q), want, "{t} | {q}");
    }
    let cases: [Case; 15] = [
        (
            "p1",
            "email",
            "Attend the Larch all-hands on Tuesday, March 4, 10:00-11:00 AM PT.",
            "Please attend the Larch all-hands on Tuesday",
            "2030-03-04",
            "2030-03-20",
            true,
        ),
        (
            "p2",
            "slack",
            "Brannoc Tull will have a follow-up on Monday about the Quarry outage.",
            "will have a follow up on Monday",
            "2029-11-12",
            "2029-12-01",
            true,
        ),
        (
            "p3",
            "meeting-summary",
            "Brannoc Tull will join the Saltash design review on 2030-02-11.",
            "Brannoc to join the Saltash design review",
            "2030-02-11",
            "2030-02-20",
            true,
        ),
        (
            "p4",
            "ticket",
            "Brannoc Tull will attend the Tidewell launch sync on 2031-01-15.",
            "Brannoc will attend the launch sync",
            "2031-01-15",
            "2031-03-01",
            true,
        ),
        (
            "p5",
            "slack",
            "Brannoc Tull agreed to continue the 1:1 with Ysolde Marr today.",
            "sure, lets continue today",
            "2030-06-02",
            "2030-06-09",
            true,
        ),
        (
            "p6",
            "email",
            "Brannoc Tull and Oriel Vance will meet on Thursday to go over the Pellow numbers.",
            "let's meet Thursday",
            "2029-09-06",
            "2029-10-30",
            true,
        ),
        // near-misses
        (
            "n1",
            "slack",
            "Brannoc Tull will schedule a meeting with the Larch team next week.",
            "I'll set something up next week",
            "2030-03-04",
            "2030-03-20",
            false,
        ),
        (
            "n2",
            "slack",
            "Brannoc Tull will have someone reach out to Oriel Vance about the Quarry hosts.",
            "I'll have someone reach out to you",
            "2029-11-12",
            "2029-12-01",
            false,
        ),
        (
            "n3",
            "meeting-summary",
            "Discuss the Saltash launch plan with the product team and evaluate the risk.",
            "Discuss the launch plan",
            "2030-02-11",
            "2030-02-20",
            false,
        ),
        (
            "n4",
            "meeting-summary",
            "Brannoc Tull will share the Pellow skill package in the team chat today.",
            "share it in the team chat",
            "2030-06-02",
            "2030-06-09",
            false,
        ),
        (
            "n5",
            "slack",
            "Brannoc Tull and Ysolde Marr will meet on Wednesday at 9am, pending Brannoc's confirmation.",
            "No problem, does 9am work for you?",
            "2030-05-07",
            "2030-06-30",
            false,
        ),
        (
            "n6",
            "email",
            "Brannoc Tull must meet the Tidewell deadline on Friday.",
            "we need to meet the deadline",
            "2031-01-17",
            "2031-02-01",
            false,
        ),
        (
            "n7",
            "email",
            "Attend the Ivel all-hands on Tuesday, March 4, 10:00-11:00 AM PT.",
            "Please attend the Ivel all-hands on Tuesday",
            "2030-03-04",
            "2030-03-02",
            false,
        ),
        (
            "n8",
            "ticket",
            "Brannoc Tull will attend the Brisk launch sync.",
            "Brannoc will attend the launch sync",
            "",
            "2031-03-01",
            false,
        ),
        (
            "n9",
            "meeting-summary",
            "Brannoc Tull will join the Ossory design review on 2030-02-11.",
            "Brannoc to join the Ossory design review",
            "2030-02-11",
            "2030-02-13",
            false,
        ),
    ];
    let mut checked = 0;
    for (id, kind, text, quote, due, as_of, lapses) in cases {
        let key = leak(format!("st-{id}"));
        let day = if due.is_empty() {
            "2031-02-20"
        } else {
            leak(format!("{}-01", &due[..7]))
        };
        let body = if kind == "slack" {
            format!("--- {YS} @ {day}T09:00:00Z\ncan you make it?\n\n--- {ME} @ {day}T09:05:00Z\n{quote}\n")
        } else {
            format!("--- {YS} @ {day}T09:00:00Z\n{quote}\n")
        };
        let docs = vec![doc(key, kind, day, &format!("Brisk notes {id}"), &body)];
        let recs = vec![R {
            due: (!due.is_empty()).then_some(due),
            ..r(id, key, text, quote)
        }];
        for grow in [0usize, 30] {
            let w = with_growth(&docs, &recs, grow);
            let (all, def) = views(&w, as_of);
            let x = all.get(id).unwrap_or_else(|| panic!("{id} (+{grow}) listed"));
            let basis = x["lapsed"]["basis"].as_str().unwrap_or("");
            if lapses {
                assert_eq!(x["band"], json!("lapsed"), "{id} (+{grow}): {x}");
                assert_eq!(basis, "appointment_past", "{id} (+{grow})");
                assert_eq!(x["lapsed"]["window_end"], json!(due), "{id}");
                assert!(!def.contains(&id.to_string()), "{id}: out of the default view");
            } else {
                assert_ne!(basis, "appointment_past", "{id} (+{grow}): {x}");
                assert_ne!(x["band"], json!("lapsed"), "{id} (+{grow}): {x}");
            }
            checked += 1;
        }
    }
    // an earlier lapse keeps its own basis: the reader's fallback offer to run a meeting (A6b-2 `fallback_past`) for a past day
    for (id, q) in [
        (
            "f1",
            "if both Ysolde and Caspian are out I can moderate the Larch sync meeting",
        ),
        ("f2", "If Oriel is OOO I'll host the Quarry review meeting"),
    ] {
        let key = leak(format!("st-{id}"));
        let docs = vec![doc(
            key,
            "slack",
            "2030-05-05",
            &format!("Larch leads {id}"),
            &format!(
                "--- {YS} @ 2030-05-05T09:00:00Z\nwho runs it tomorrow?\n\n--- {ME} @ 2030-05-05T09:05:00Z\n{q}\n"
            ),
        )];
        let recs = vec![R {
            status: "hedged",
            due: Some("2030-05-06"),
            stated_by: Some("Tull, Brannoc"),
            stated_at: Some("2030-05-05"),
            ..r(
                id,
                key,
                &format!("Brannoc Tull will run the meeting if others are out ({id})."),
                q,
            )
        }];
        for grow in [0usize, 30] {
            let w = with_growth(&docs, &recs, grow);
            let (all, _) = views(&w, "2030-05-25");
            let x = &all[id];
            assert_eq!(x["band"], json!("lapsed"), "{id} (+{grow}): {x}");
            assert_eq!(
                x["lapsed"]["basis"],
                json!("fallback_past"),
                "{id} (+{grow}): {x}"
            );
            checked += 1;
        }
    }
    assert_eq!(checked, 34);
}
