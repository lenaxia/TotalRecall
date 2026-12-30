//! Class tests of the chat and meeting promises (DECISIONS AC-6..AC-8): a short-horizon promise made in a chat or a meeting lapses once
//! its window has passed by more than the grace period (`class_short_horizon_promise_lapses`), another person's suggestion is no ask of
//! the reader (`class_suggestion_is_not_an_ask`), and the reader's later message in the same conversation or the meeting held answers
//! the promise (`class_chat_followup_answers_promise`). Invented people and products, years 2029-2031.

use serde_json::{Map, Value, json};

use super::{D, R, READER, World, asks_at, growth, r, world};

const ME: &str = "Tull, Brannoc <btull@example.com>";
const YS: &str = "Marr, Ysolde <ymarr@example.com>";
const CR: &str = "Rook, Caspian <crook@example.com>";

/// A chat document of one channel and day: its messages in the given order (`(author, time, text)`).
fn chat(key: &'static str, date: &'static str, chan: &str, msgs: &[(&str, &str, &str)]) -> D {
    let body: Vec<String> = msgs
        .iter()
        .map(|(a, t, x)| format!("--- {a} @ {date}T{t}:00Z\n{x}\n"))
        .collect();
    D {
        key,
        date,
        body: format!(
            "Source: slack\nSubject: {chan}\nDate: {date}\nChannel: {chan}\n\n{}\n",
            body.join("\n")
        ),
    }
}

fn note(key: &'static str, source: &str, date: &'static str, title: &str, body: &str) -> D {
    D {
        key,
        date,
        body: format!("Source: {source}\nSubject: {title}\nDate: {date}\n\n{body}\n"),
    }
}

/// Every ask with every band listed, by rec id, and the answer's counts.
fn every(w: &World, as_of: &str) -> (Map<String, Value>, Value) {
    let v = asks_at(
        &w.root,
        as_of,
        &json!({"include_done": true, "include_stale": true, "include_involved": true, "include_lapsed": true,
                "limit": 200, "max_bytes": 28000}),
    );
    let mut out = Map::new();
    for x in v["asks"].as_array().unwrap() {
        out.insert(x["rec_id"].as_str().unwrap().to_string(), x.clone());
    }
    (out, v["counts"].clone())
}

fn band_of(w: &World, as_of: &str, id: &str) -> String {
    every(w, as_of)
        .0
        .get(id)
        .map_or_else(|| "missing".into(), |x| x["band"].as_str().unwrap().to_string())
}

fn with_growth(docs: &[D], recs: &[R], n: usize) -> World {
    let (gd, gr) = growth(n);
    let mut d = docs.to_vec();
    d.extend(gd);
    let mut rs = recs.to_vec();
    rs.extend(gr);
    world(&d, &rs)
}

/// A promise of the reader stated in `doc` on `day`, due `due` from the phrase `raw`.
fn promise(
    id: &'static str,
    doc: &'static str,
    day: &'static str,
    text: &str,
    quote: &str,
    due: Option<&'static str>,
    raw: &'static str,
) -> R {
    R {
        kind: "action",
        status: "planned",
        due,
        due_raw: Some(raw),
        stated_by: Some("Tull, Brannoc"),
        stated_at: Some(day),
        ..r(id, doc, text, quote)
    }
}

#[test]
pub(super) fn class_short_horizon_promise_lapses() {
    // (variant, docs, the promise, its window end, expected band four days after it)
    type Case = (&'static str, Vec<D>, R, &'static str, &'static str);
    let cases: Vec<Case> = vec![
        (
            "minutes, DM, last message",
            vec![chat(
                "a1",
                "2030-03-04",
                "DM with Ysolde Marr",
                &[
                    (YS, "09:00", "Kestrel status call is starting"),
                    (ME, "09:05", "I'll hop on in a few min"),
                ],
            )],
            promise(
                "p",
                "a1",
                "2030-03-04",
                "Brannoc Tull will join the Kestrel status call in a few minutes.",
                "I'll hop on in a few min",
                Some("2030-03-04"),
                "in a few min",
            ),
            "2030-03-04",
            "lapsed",
        ),
        (
            "about N minutes, channel, first message",
            vec![chat(
                "a2",
                "2031-01-14",
                "#harbor-ops",
                &[
                    (ME, "13:00", "need to chat, will ping you in about 20"),
                    (CR, "13:02", "sure"),
                ],
            )],
            promise(
                "p",
                "a2",
                "2031-01-14",
                "Brannoc Tull and Caspian Rook will chat in about 20 minutes about the Harbor rollout.",
                "need to chat, will ping you in about 20",
                Some("2031-01-14"),
                "in about 20",
            ),
            "2031-01-14",
            "lapsed",
        ),
        (
            "tomorrow morning, undated record",
            vec![chat(
                "a3",
                "2029-11-20",
                "DM with Caspian Rook",
                &[
                    (CR, "16:00", "are you coming to the Ferro planning session?"),
                    (ME, "16:10", "yes, i will be there tomorrow morning"),
                ],
            )],
            promise(
                "p",
                "a3",
                "2029-11-20",
                "Brannoc Tull will attend the Ferro planning session tomorrow morning.",
                "yes, i will be there tomorrow morning",
                None,
                "tomorrow morning",
            ),
            "2029-11-21",
            "lapsed",
        ),
        (
            "after standup, middle message",
            vec![chat(
                "a4",
                "2030-08-12",
                "#quarry-team",
                &[
                    (YS, "08:50", "is the Quarry runbook ready?"),
                    (
                        ME,
                        "08:55",
                        "will finish cleaning up the Quarry runbook after standup",
                    ),
                    (YS, "08:56", "thanks"),
                ],
            )],
            promise(
                "p",
                "a4",
                "2030-08-12",
                "Brannoc Tull will finish cleaning up the Quarry runbook after standup.",
                "will finish cleaning up the Quarry runbook after standup",
                Some("2030-08-12"),
                "after standup",
            ),
            "2030-08-12",
            "lapsed",
        ),
        (
            "when I get home",
            vec![chat(
                "a5",
                "2030-02-02",
                "DM with Ysolde Marr",
                &[
                    (YS, "18:00", "the Lindel beta endpoint still points at staging"),
                    (ME, "18:03", "I'll redirect it when I get home"),
                ],
            )],
            promise(
                "p",
                "a5",
                "2030-02-02",
                "Brannoc Tull will redirect the Lindel beta endpoint to production when he gets home.",
                "I'll redirect it when I get home",
                Some("2030-02-02"),
                "when I get home",
            ),
            "2030-02-02",
            "lapsed",
        ),
        (
            "a coordination, today or tomorrow",
            vec![chat(
                "a6",
                "2031-05-06",
                "DM with Caspian Rook",
                &[(
                    ME,
                    "11:00",
                    "will cancel the Sorrel sync invite today or tomorrow",
                )],
            )],
            promise(
                "p",
                "a6",
                "2031-05-06",
                "Brannoc Tull will cancel the Sorrel sync invite.",
                "will cancel the Sorrel sync invite today or tomorrow",
                Some("2031-05-07"),
                "today or tomorrow",
            ),
            "2031-05-07",
            "lapsed",
        ),
        (
            "spoken form in a meeting record",
            vec![note(
                "a7",
                "meeting-summary",
                "2030-10-01",
                "Meeting summary: Corran weekly",
                "Attendees: Brannoc Tull, Ysolde Marr.\nBrannoc said he would send the Corran draft right after this meeting.",
            )],
            promise(
                "p",
                "a7",
                "2030-10-01",
                "Brannoc Tull will send the Corran draft right after this meeting.",
                "Brannoc said he would send the Corran draft right after this meeting.",
                Some("2030-10-01"),
                "right after this meeting",
            ),
            "2030-10-01",
            "lapsed",
        ),
        (
            "an ask of the reader by someone else, today",
            vec![chat(
                "a8",
                "2029-09-17",
                "DM with Ysolde Marr",
                &[(
                    YS,
                    "07:59",
                    "would it be possible to get a minute in the Wexham review today?",
                )],
            )],
            R {
                stated_by: Some("Marr, Ysolde"),
                ..promise(
                    "p",
                    "a8",
                    "2029-09-17",
                    "Ysolde Marr asks Brannoc Tull for a minute in today's Wexham review.",
                    "would it be possible to get a minute in the Wexham review today?",
                    Some("2029-09-17"),
                    "today",
                )
            },
            "2029-09-17",
            "lapsed",
        ),
        // near-misses: no lapse
        (
            "a deliverable due tomorrow in mail",
            vec![note(
                "n1",
                "email",
                "2030-03-04",
                "Halyard figures",
                "From: Ysolde Marr\n\nBrannoc, please send the Halyard figures by tomorrow.",
            )],
            R {
                stated_by: Some("Marr, Ysolde"),
                ..promise(
                    "p",
                    "n1",
                    "2030-03-04",
                    "Brannoc Tull to send the Halyard figures.",
                    "Brannoc, please send the Halyard figures by tomorrow.",
                    Some("2030-03-05"),
                    "tomorrow",
                )
            },
            "2030-03-05",
            "overdue",
        ),
        (
            "a deliverable due tomorrow in a ticket",
            vec![note(
                "n2",
                "ticket",
                "2031-02-10",
                "Upgrade Fenwick agents",
                "Requester: Caspian Rook\n\nUpgrade the Fenwick agents tomorrow.",
            )],
            promise(
                "p",
                "n2",
                "2031-02-10",
                "Brannoc Tull will upgrade the Fenwick agents.",
                "Upgrade the Fenwick agents tomorrow.",
                Some("2031-02-11"),
                "tomorrow",
            ),
            "2031-02-11",
            "overdue",
        ),
        (
            "a meeting's action item due Today",
            vec![note(
                "n3",
                "meeting-summary",
                "2030-06-08",
                "Meeting summary: Tamar standup",
                "Action items\nBrannoc | Today\nReview the Tamar unit test changes",
            )],
            promise(
                "p",
                "n3",
                "2030-06-08",
                "Review the Tamar unit test changes.",
                "Review the Tamar unit test changes",
                Some("2030-06-08"),
                "Today",
            ),
            "2030-06-08",
            "overdue",
        ),
        (
            "chat, a weekday",
            vec![chat(
                "n4",
                "2029-10-01",
                "DM with Caspian Rook",
                &[(ME, "10:00", "I will schedule the Brisk survey on Friday")],
            )],
            promise(
                "p",
                "n4",
                "2029-10-01",
                "Brannoc Tull will schedule the Brisk survey on Friday.",
                "I will schedule the Brisk survey on Friday",
                Some("2029-10-05"),
                "on Friday",
            ),
            "2029-10-05",
            "overdue",
        ),
        (
            "chat, next week",
            vec![chat(
                "n5",
                "2030-04-02",
                "#kelda",
                &[(ME, "10:00", "I will run the Kelda load test next week")],
            )],
            promise(
                "p",
                "n5",
                "2030-04-02",
                "Brannoc Tull will run the Kelda load test next week.",
                "I will run the Kelda load test next week",
                Some("2030-04-08"),
                "next week",
            ),
            "2030-04-08",
            "overdue",
        ),
        (
            "chat, restated later by the reader",
            vec![
                chat(
                    "n6",
                    "2031-03-02",
                    "DM with Ysolde Marr",
                    &[(ME, "10:00", "will review the Pellow PIR draft tonight")],
                ),
                chat(
                    "n6b",
                    "2031-03-03",
                    "DM with Ysolde Marr",
                    &[(ME, "09:00", "sorry, I will review the Pellow PIR draft today")],
                ),
            ],
            promise(
                "p",
                "n6",
                "2031-03-02",
                "Brannoc Tull will review the Pellow PIR draft tonight.",
                "will review the Pellow PIR draft tonight",
                Some("2031-03-02"),
                "tonight",
            ),
            "2031-03-02",
            "overdue",
        ),
    ];
    for (name, docs, rec, end, want) in &cases {
        let end_n = crate::my_asks::day_number(end).unwrap();
        let after = crate::chat::iso_of(end_n + crate::chat::LAPSE_GRACE_DAYS + 1).unwrap();
        let within = crate::chat::iso_of(end_n + crate::chat::LAPSE_GRACE_DAYS).unwrap();
        for grow in [0usize, 30] {
            let w = with_growth(docs, std::slice::from_ref(rec), grow);
            let (rows, counts) = every(&w, &after);
            let row = rows.get("p").unwrap_or_else(|| panic!("{name}: missing"));
            assert_eq!(row["band"], json!(want), "{name} (+{grow}) at {after}: {row}");
            // never marked done, the stored status and the provenance stay
            assert_eq!(row["status"], json!("planned"), "{name}");
            if *want == "lapsed" {
                assert_eq!(row["lapsed"]["window_end"], json!(end), "{name}");
                assert_eq!(row["lapsed"]["doc_id"], rec.doc, "{name}");
                assert_eq!(counts["lapsed"], json!(1), "{name}");
                // within the grace period it is still overdue (or undated without a due)
                let b = band_of(&w, &within, "p");
                assert!(b == "overdue" || b == "undated", "{name}: {b} at {within}");
                // the default view counts it and does not list it; include_lapsed lists it
                let dflt = asks_at(&w.root, &after, &json!({"limit": 200}));
                assert!(
                    dflt["asks"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .all(|x| x["rec_id"] != "p"),
                    "{name}"
                );
                assert_eq!(dflt["counts"]["lapsed"], json!(1), "{name}");
                assert!(!dflt["listed"].as_array().unwrap().contains(&json!("lapsed")));
                let text = crate::my_asks::render(&dflt);
                assert!(
                    text.contains("1 lapsed") && text.contains("include_lapsed"),
                    "{name}: {text}"
                );
            }
        }
    }
}

#[test]
pub(super) fn class_suggestion_is_not_an_ask() {
    // (variant, doc, text, quote, stated by, expected band)
    type Case = (
        &'static str,
        D,
        &'static str,
        &'static str,
        &'static str,
        &'static str,
    );
    let day = "2030-05-12";
    let cases: Vec<Case> = vec![
        (
            "named suggests, chat",
            chat(
                "s1",
                day,
                "#vane",
                &[(
                    CR,
                    "10:00",
                    "if you cut a ticket for the Vane team as I mentioned",
                )],
            ),
            "Caspian Rook suggests cutting a ticket for the Vane team so they can send the notice.",
            "if you cut a ticket for the Vane team as I mentioned",
            "Rook, Caspian",
            "involves",
        ),
        (
            "named proposed, mail",
            note(
                "s2",
                "email",
                day,
                "Ossory move",
                "From: Ysolde Marr\n\nOne thought on the Ossory move.",
            ),
            "Ysolde Marr proposed moving the Ossory backup window to Sunday.",
            "One thought on the Ossory move.",
            "Marr, Ysolde",
            "involves",
        ),
        (
            "it might be good to, chat",
            chat(
                "s3",
                day,
                "DM with Ysolde Marr",
                &[(
                    YS,
                    "09:00",
                    "it might be good to add a canary for the Pennant deploy",
                )],
            ),
            "Add a canary for the Pennant deploy.",
            "it might be good to add a canary for the Pennant deploy",
            "Marr, Ysolde",
            "involves",
        ),
        (
            "we could, meeting",
            note(
                "s4",
                "meeting-summary",
                day,
                "Meeting summary: Tidewell sync",
                "Elowen: we could split the Tidewell import job in two",
            ),
            "Split the Tidewell import job in two.",
            "we could split the Tidewell import job in two",
            "Fyfe, Elowen",
            "involves",
        ),
        (
            "how about, chat",
            chat(
                "s5",
                day,
                "#brisk",
                &[(
                    CR,
                    "11:00",
                    "how about we move the Brisk forecast review to Thursday",
                )],
            ),
            "Move the Brisk forecast review to Thursday.",
            "how about we move the Brisk forecast review to Thursday",
            "Rook, Caspian",
            "involves",
        ),
        (
            "one option is, ticket",
            note(
                "s6",
                "ticket",
                day,
                "Wrenfield audit",
                "Requester: Tamsin Gale\n\nOne option is to rotate the Wrenfield audit keys first.",
            ),
            "Rotate the Wrenfield audit keys first.",
            "One option is to rotate the Wrenfield audit keys first.",
            "Gale, Tamsin",
            "involves",
        ),
        (
            "I'd suggest, chat",
            chat(
                "s7",
                day,
                "DM with Oriel Vance",
                &[(
                    "Vance, Oriel <ovance@example.com>",
                    "08:00",
                    "I'd suggest pausing the Marrow export until Monday",
                )],
            ),
            "Pause the Marrow export until Monday.",
            "I'd suggest pausing the Marrow export until Monday",
            "Vance, Oriel",
            "involves",
        ),
        // near-misses: asks of the reader
        (
            "asked by name",
            chat(
                "m1",
                day,
                "DM with Ysolde Marr",
                &[(YS, "10:00", "can you cut a ticket for the Vane team?")],
            ),
            "Ysolde Marr asks Brannoc Tull to cut a ticket for the Vane team.",
            "can you cut a ticket for the Vane team?",
            "Marr, Ysolde",
            "undated",
        ),
        (
            "please",
            chat(
                "m2",
                day,
                "#vane",
                &[(CR, "10:00", "please add a canary for the Pennant deploy")],
            ),
            "Add a canary for the Pennant deploy.",
            "please add a canary for the Pennant deploy",
            "Rook, Caspian",
            "undated",
        ),
        (
            "asked to decide, with a suggestion",
            chat(
                "m3",
                day,
                "DM with Caspian Rook",
                &[(
                    CR,
                    "10:00",
                    "should we page the Ferro vendor now or wait? I suggest waiting",
                )],
            ),
            "Brannoc Tull is asked to decide whether to page the Ferro vendor now or wait; Caspian Rook suggests waiting.",
            "should we page the Ferro vendor now or wait? I suggest waiting",
            "Rook, Caspian",
            "undated",
        ),
        (
            "the reader's own proposal",
            chat(
                "m4",
                day,
                "#tidewell",
                &[(
                    ME,
                    "10:00",
                    "we could split the Tidewell import job, I will do it",
                )],
            ),
            "Brannoc Tull will split the Tidewell import job.",
            "we could split the Tidewell import job, I will do it",
            "Tull, Brannoc",
            "undated",
        ),
    ];
    for (name, d, text, quote, by, want) in &cases {
        let rec = R {
            stated_by: Some(by),
            stated_at: Some(day),
            ..r("x", d.key, text, quote)
        };
        for grow in [0usize, 30] {
            let w = with_growth(std::slice::from_ref(d), std::slice::from_ref(&rec), grow);
            let (rows, _) = every(&w, "2030-05-20");
            let got = rows.get("x").map_or("missing", |x| x["band"].as_str().unwrap());
            assert_eq!(got, *want, "{name} (+{grow})");
            if *want == "involves" {
                assert_eq!(rows["x"]["involves"]["reason"], json!("suggestion"), "{name}");
                let dflt = asks_at(&w.root, "2030-05-20", &json!({"limit": 200}));
                assert!(
                    dflt["asks"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .all(|x| x["rec_id"] != "x"),
                    "{name}"
                );
            }
        }
    }
}

#[test]
pub(super) fn class_chat_followup_answers_promise() {
    let ask = |doc: &'static str, day: &'static str, text: &str, quote: &str| {
        promise("p", doc, day, text, quote, None, "later")
    };
    // (variant, docs, the promise, expected band, expected basis)
    type Case = (&'static str, Vec<D>, R, &'static str, Option<&'static str>);
    let cases: Vec<Case> = vec![
        (
            "same DM, a later message",
            vec![chat(
                "f1",
                "2030-09-03",
                "DM with Ysolde Marr",
                &[
                    (ME, "10:00", "I'll update the Saltreed onboarding checklist"),
                    (YS, "10:01", "thanks"),
                    (
                        ME,
                        "15:00",
                        "the Saltreed onboarding checklist has the new steps now",
                    ),
                ],
            )],
            ask(
                "f1",
                "2030-09-03",
                "Brannoc Tull will update the Saltreed onboarding checklist.",
                "I'll update the Saltreed onboarding checklist",
            ),
            // debt8-fix RX3-AC8: a DM is said to its counterpart, so this own promise is not an unasked plan (RX-3): answered again
            "answered",
            Some("reader_message"),
        ),
        (
            "next day, same channel, says done",
            vec![
                chat(
                    "f2",
                    "2031-04-08",
                    "#harbor",
                    &[(ME, "10:00", "will cancel the Harbor ops invite for Thursday")],
                ),
                chat(
                    "f2b",
                    "2031-04-09",
                    "#harbor",
                    &[(ME, "09:00", "Cancelled the Harbor ops invite.")],
                ),
            ],
            ask(
                "f2",
                "2031-04-08",
                "Brannoc Tull will cancel the Harbor ops invite for Thursday.",
                "will cancel the Harbor ops invite for Thursday",
            ),
            "done",
            Some("reader_message"),
        ),
        (
            "a week later, DM, answered in a longer message",
            vec![
                chat(
                    "f3",
                    "2029-12-01",
                    "DM with Caspian Rook",
                    &[(ME, "10:00", "let me look into the Fenwick latency graphs")],
                ),
                chat(
                    "f3b",
                    "2029-12-08",
                    "DM with Caspian Rook",
                    &[(
                        ME,
                        "09:00",
                        "Morning. The Fenwick latency graphs show the spike at 02:00. More soon",
                    )],
                ),
            ],
            ask(
                "f3",
                "2029-12-01",
                "Brannoc Tull will look into the Fenwick latency graphs.",
                "let me look into the Fenwick latency graphs",
            ),
            // debt8-fix RX3-AC8: a DM is said to its counterpart, so this own promise is not an unasked plan (RX-3): answered again
            "answered",
            Some("reader_message"),
        ),
        (
            "an ask by someone else, answered the next day",
            vec![
                chat(
                    "f4",
                    "2030-01-15",
                    "DM with Ysolde Marr",
                    &[(YS, "10:00", "could you share the Corvid incident timeline?")],
                ),
                chat(
                    "f4b",
                    "2030-01-16",
                    "DM with Ysolde Marr",
                    &[(ME, "09:00", "shared the Corvid incident timeline in the doc")],
                ),
            ],
            R {
                stated_by: Some("Marr, Ysolde"),
                ..ask(
                    "f4",
                    "2030-01-15",
                    "Ysolde Marr asks Brannoc Tull to share the Corvid incident timeline.",
                    "could you share the Corvid incident timeline?",
                )
            },
            "done",
            Some("reader_message"),
        ),
        (
            "the meeting held inside the window",
            vec![
                chat(
                    "f5",
                    "2030-11-02",
                    "DM with Caspian Rook",
                    &[(
                        ME,
                        "17:00",
                        "I will attend the Kestrel bar review tomorrow morning",
                    )],
                ),
                note(
                    "f5m",
                    "meeting-summary",
                    "2030-11-03",
                    "Meeting summary: Kestrel bar review",
                    "Attendees: Brannoc Tull, Caspian Rook\nThe Kestrel bar review covered two candidates.",
                ),
            ],
            promise(
                "p",
                "f5",
                "2030-11-02",
                "Brannoc Tull will attend the Kestrel bar review tomorrow morning.",
                "I will attend the Kestrel bar review tomorrow morning",
                None,
                "tomorrow morning",
            ),
            "answered",
            Some("meeting_held"),
        ),
        (
            "a sync held the same day, a channel",
            vec![
                chat(
                    "f6",
                    "2031-06-10",
                    "#larch",
                    &[(
                        ME,
                        "09:00",
                        "Elowen and I will have a quick sync on the Larch headcount in 30 min",
                    )],
                ),
                note(
                    "f6m",
                    "meeting-summary",
                    "2031-06-10",
                    "Meeting summary: Larch headcount sync",
                    "Attendees: Brannoc Tull, Elowen Fyfe",
                ),
            ],
            promise(
                "p",
                "f6",
                "2031-06-10",
                "Brannoc Tull and Elowen Fyfe will have a quick sync on the Larch headcount.",
                "Elowen and I will have a quick sync on the Larch headcount in 30 min",
                Some("2031-06-10"),
                "in 30 min",
            ),
            "answered",
            Some("meeting_held"),
        ),
        // near-misses
        (
            "another channel",
            vec![
                chat(
                    "g1",
                    "2030-09-03",
                    "DM with Ysolde Marr",
                    &[(ME, "10:00", "I'll update the Saltreed onboarding checklist")],
                ),
                chat(
                    "g1b",
                    "2030-09-04",
                    "DM with Caspian Rook",
                    &[(
                        ME,
                        "15:00",
                        "the Saltreed onboarding checklist has the new steps now",
                    )],
                ),
            ],
            ask(
                "g1",
                "2030-09-03",
                "Brannoc Tull will update the Saltreed onboarding checklist.",
                "I'll update the Saltreed onboarding checklist",
            ),
            "undated",
            None,
        ),
        (
            "another person's later message",
            vec![chat(
                "g2",
                "2030-09-03",
                "DM with Ysolde Marr",
                &[
                    (ME, "10:00", "I'll update the Saltreed onboarding checklist"),
                    (
                        YS,
                        "15:00",
                        "the Saltreed onboarding checklist still lacks the new steps",
                    ),
                ],
            )],
            ask(
                "g2",
                "2030-09-03",
                "Brannoc Tull will update the Saltreed onboarding checklist.",
                "I'll update the Saltreed onboarding checklist",
            ),
            "undated",
            None,
        ),
        (
            "a reminder of it",
            vec![chat(
                "g3",
                "2030-09-03",
                "#saltreed",
                &[
                    (
                        ME,
                        "10:00",
                        "please add your Saltreed onboarding checklist items by noon",
                    ),
                    (
                        ME,
                        "11:30",
                        "just a reminder: Saltreed onboarding checklist items by noon",
                    ),
                ],
            )],
            ask(
                "g3",
                "2030-09-03",
                "Brannoc Tull will merge the Saltreed onboarding checklist items after noon.",
                "please add your Saltreed onboarding checklist items by noon",
            ),
            "undated",
            None,
        ),
        (
            "restated, still ahead",
            vec![
                chat(
                    "g4",
                    "2030-09-03",
                    "DM with Ysolde Marr",
                    &[(ME, "10:00", "I'll update the Saltreed onboarding checklist")],
                ),
                chat(
                    "g4b",
                    "2030-09-04",
                    "DM with Ysolde Marr",
                    &[(
                        ME,
                        "15:00",
                        "will update the Saltreed onboarding checklist tonight, sorry",
                    )],
                ),
            ],
            ask(
                "g4",
                "2030-09-03",
                "Brannoc Tull will update the Saltreed onboarding checklist.",
                "I'll update the Saltreed onboarding checklist",
            ),
            "undated",
            None,
        ),
        (
            "one shared word",
            vec![chat(
                "g5",
                "2030-09-03",
                "DM with Ysolde Marr",
                &[
                    (ME, "10:00", "I'll update the Saltreed onboarding checklist"),
                    (ME, "15:00", "the Brisk checklist is done"),
                ],
            )],
            ask(
                "g5",
                "2030-09-03",
                "Brannoc Tull will update the Saltreed onboarding checklist.",
                "I'll update the Saltreed onboarding checklist",
            ),
            "undated",
            None,
        ),
        (
            "the meeting without the reader",
            vec![
                chat(
                    "g6",
                    "2030-11-02",
                    "DM with Caspian Rook",
                    &[(
                        ME,
                        "17:00",
                        "I will attend the Kestrel bar review tomorrow morning",
                    )],
                ),
                note(
                    "g6m",
                    "meeting-summary",
                    "2030-11-03",
                    "Meeting summary: Kestrel bar review",
                    "Attendees: Caspian Rook, Ysolde Marr",
                ),
            ],
            promise(
                "p",
                "g6",
                "2030-11-02",
                "Brannoc Tull will attend the Kestrel bar review tomorrow morning.",
                "I will attend the Kestrel bar review tomorrow morning",
                None,
                "tomorrow morning",
            ),
            "lapsed",
            None,
        ),
        (
            "a meeting a week later",
            vec![
                chat(
                    "g7",
                    "2030-11-02",
                    "DM with Caspian Rook",
                    &[(
                        ME,
                        "17:00",
                        "I will attend the Kestrel bar review tomorrow morning",
                    )],
                ),
                note(
                    "g7m",
                    "meeting-summary",
                    "2030-11-09",
                    "Meeting summary: Kestrel bar review",
                    "Attendees: Brannoc Tull, Caspian Rook",
                ),
            ],
            promise(
                "p",
                "g7",
                "2030-11-02",
                "Brannoc Tull will attend the Kestrel bar review tomorrow morning.",
                "I will attend the Kestrel bar review tomorrow morning",
                None,
                "tomorrow morning",
            ),
            "lapsed",
            None,
        ),
    ];
    let _ = READER;
    for (name, docs, rec, want, basis) in &cases {
        let last = docs.iter().map(|d| d.date).max().unwrap();
        let as_of = crate::chat::iso_of(crate::my_asks::day_number(last).unwrap() + 10).unwrap();
        for grow in [0usize, 30] {
            let w = with_growth(docs, std::slice::from_ref(rec), grow);
            let (rows, _) = every(&w, &as_of);
            let row = rows.get("p").unwrap_or_else(|| panic!("{name}: missing"));
            assert_eq!(row["band"], json!(want), "{name} (+{grow}): {row}");
            if let Some(b) = basis {
                assert_eq!(row["closure"]["basis"], json!(b), "{name}: {row}");
                assert_eq!(row["closure"]["derived"], json!(true), "{name}");
            }
        }
    }
}

/// C5 (asks-fix-a3, DECISIONS AF3-6): in a chat, a promise whose due phrase is a bare clock time (`at 430`, `4:30`, `330pm today`, `by
/// 3:15`) has the day it was said as its window: a same-day short horizon (`tks_dates::horizon`), so it lapses once the grace period has
/// passed. Near-misses: a clock time in a meeting record's due cell stays overdue (AC-6 day forms), a bare hour without am/pm or a
/// colon (`at 4`) and a year (`by 2030`) are no clock time, a clock time of tomorrow ends a day later, a mail is no conversation that
/// lapses.
#[test]
pub(super) fn class_chat_clock_time_lapses() {
    use tks_dates::horizon::{HorizonClass as C, short_horizon};
    // the grammar: every same-day clock form, and its near-misses
    for (p, days) in [
        ("430", 0),
        ("at 430", 0),
        ("4:30", 0),
        ("by 3:15", 0),
        ("330pm today", 0),
        ("around 11:45am PT", 0),
        ("at 1230", 0),
        ("3pm", 0),
        ("16:20", 0),
        ("at 4:30 tomorrow", 1),
    ] {
        let h = short_horizon(p).unwrap_or_else(|| panic!("{p}: not short-horizon"));
        assert_eq!((h.class, h.days), (C::DayPart, days), "{p}");
    }
    for p in [
        "at 4",
        "by 2030",
        "2031",
        "at 1960",
        "by 12/2",
        "3/15",
        "at 4:75",
        "430 Friday",
        "4:30 next week",
        "in 430",
        // debt7-fix CW-AF3: a month-day written without its slash after a deadline preposition
        "by 1215",
        "by 1130",
        "before 1015",
        "until 1231",
        "no later than 1101",
        "till 1209",
    ] {
        assert_eq!(short_horizon(p), None, "{p}");
    }
    // near misses that stay clock times: `at`, a colon, am / pm, a zone, three digits, no valid day
    for p in [
        "at 1215",
        "by 12:15",
        "by 1215pm",
        "by 1215 pt",
        "by 430",
        "by 1245",
        "around 1130",
    ] {
        let h = short_horizon(p).unwrap_or_else(|| panic!("{p}: not short-horizon"));
        assert_eq!((h.class, h.days), (C::DayPart, 0), "{p}");
    }
    // (variant, docs, the promise, its window end, expected band four days after it)
    type Case = (&'static str, Vec<D>, R, &'static str, &'static str);
    let cases: Vec<Case> = vec![
        (
            "bare digits, DM, after an ask for a chat",
            vec![chat(
                "k1",
                "2030-06-11",
                "DM with Ysolde Marr",
                &[
                    (
                        YS,
                        "15:40",
                        "Brannoc, got a few minutes for the Lindqvist intake today?",
                    ),
                    (ME, "15:58", "yep, free to go over it at 430"),
                    (YS, "15:59", "great"),
                ],
            )],
            promise(
                "p",
                "k1",
                "2030-06-11",
                "Brannoc Tull will go over the Lindqvist intake with Ysolde Marr at 4:30 on 2030-06-11.",
                "yep, free to go over it at 430",
                Some("2030-06-11"),
                "430",
            ),
            "2030-06-11",
            "lapsed",
        ),
        (
            "colon time, channel, first message",
            vec![chat(
                "k2",
                "2031-02-03",
                "#tern-launch",
                &[
                    (ME, "09:10", "I'll post the Tern rollout checklist by 3:15"),
                    (CR, "09:12", "thanks"),
                ],
            )],
            promise(
                "p",
                "k2",
                "2031-02-03",
                "Brannoc Tull will post the Tern rollout checklist by 3:15.",
                "I'll post the Tern rollout checklist by 3:15",
                Some("2031-02-03"),
                "by 3:15",
            ),
            "2031-02-03",
            "lapsed",
        ),
        (
            "am/pm with today, group DM, middle of the thread",
            vec![chat(
                "k3",
                "2029-11-20",
                "Group DM with Caspian Rook, Ysolde Marr",
                &[
                    (CR, "10:00", "can someone walk me through the Quillon dashboard?"),
                    (
                        ME,
                        "10:05",
                        "I can do a walkthrough of the Quillon dashboard 330pm today",
                    ),
                    (YS, "10:06", "I'll join too"),
                ],
            )],
            promise(
                "p",
                "k3",
                "2029-11-20",
                "Brannoc Tull will walk Caspian Rook through the Quillon dashboard at 3:30 PM.",
                "I can do a walkthrough of the Quillon dashboard 330pm today",
                Some("2029-11-20"),
                "330pm today",
            ),
            "2029-11-20",
            "lapsed",
        ),
        (
            "clock time with a zone, no stored due",
            vec![chat(
                "k4",
                "2030-08-14",
                "DM with Caspian Rook",
                &[
                    (CR, "08:00", "need the Marrow cost numbers for the review"),
                    (ME, "08:03", "will send the Marrow cost numbers around 11:45am PT"),
                ],
            )],
            promise(
                "p",
                "k4",
                "2030-08-14",
                "Brannoc Tull will send Caspian Rook the Marrow cost numbers around 11:45 AM PT.",
                "will send the Marrow cost numbers around 11:45am PT",
                None,
                "around 11:45am PT",
            ),
            "2030-08-14",
            "lapsed",
        ),
        (
            "clock time of tomorrow, window a day later",
            vec![chat(
                "k5",
                "2031-04-08",
                "DM with Ysolde Marr",
                &[(ME, "17:30", "let's sync on the Sorrel migration at 4:30 tomorrow")],
            )],
            promise(
                "p",
                "k5",
                "2031-04-08",
                "Brannoc Tull will sync with Ysolde Marr on the Sorrel migration at 4:30 tomorrow.",
                "let's sync on the Sorrel migration at 4:30 tomorrow",
                Some("2031-04-09"),
                "at 4:30 tomorrow",
            ),
            "2031-04-09",
            "lapsed",
        ),
        (
            "near-miss: a clock time in a meeting record's due cell",
            vec![note(
                "k6",
                "meeting-summary",
                "2030-09-17",
                "Meeting summary: Fennick planning",
                "Attendees: Brannoc Tull, Ysolde Marr.\nAction items: Brannoc Tull to send the Fennick estimate (due 4:30).",
            )],
            promise(
                "p",
                "k6",
                "2030-09-17",
                "Brannoc Tull will send the Fennick estimate by 4:30.",
                "Brannoc Tull to send the Fennick estimate (due 4:30).",
                Some("2030-09-17"),
                "4:30",
            ),
            "2030-09-17",
            "overdue",
        ),
        (
            "near-miss: a bare hour without am/pm",
            vec![chat(
                "k7",
                "2030-05-06",
                "DM with Ysolde Marr",
                &[(ME, "11:00", "I'll have the Pellow budget sheet for you at 4")],
            )],
            promise(
                "p",
                "k7",
                "2030-05-06",
                "Brannoc Tull will have the Pellow budget sheet for Ysolde Marr at 4.",
                "I'll have the Pellow budget sheet for you at 4",
                Some("2030-05-06"),
                "at 4",
            ),
            "2030-05-06",
            "overdue",
        ),
        (
            "near-miss (debt7-fix CW-AF3): by MMDD is a month-day, DM",
            vec![chat(
                "m1",
                "2030-11-28",
                "DM with Ysolde Marr",
                &[
                    (ME, "10:00", "I'll send you the Corvel deck by 1215"),
                    (YS, "10:02", "ok, thanks"),
                ],
            )],
            promise(
                "p",
                "m1",
                "2030-11-28",
                "Brannoc Tull will send Ysolde Marr the Corvel deck by 2030-12-15.",
                "I'll send you the Corvel deck by 1215",
                Some("2030-12-15"),
                "by 1215",
            ),
            "2030-12-15",
            "overdue",
        ),
        (
            "near-miss (debt7-fix CW-AF3): before MMDD is a month-day, channel",
            vec![chat(
                "m2",
                "2031-11-02",
                "#ondrel-ops",
                &[
                    (
                        ME,
                        "10:00",
                        "I will close out the Ondrel quota review before 1130",
                    ),
                    (YS, "10:02", "ok, thanks"),
                ],
            )],
            promise(
                "p",
                "m2",
                "2031-11-02",
                "Brannoc Tull will close out the Ondrel quota review before 2031-11-30.",
                "I will close out the Ondrel quota review before 1130",
                Some("2031-11-30"),
                "before 1130",
            ),
            "2031-11-30",
            "overdue",
        ),
        (
            "near-miss (debt7-fix CW-AF3): until MMDD is a month-day, DM",
            vec![chat(
                "m3",
                "2029-10-01",
                "DM with Ysolde Marr",
                &[
                    (ME, "10:00", "I can cover the Saltreed pager until 1015"),
                    (YS, "10:02", "ok, thanks"),
                ],
            )],
            promise(
                "p",
                "m3",
                "2029-10-01",
                "Brannoc Tull will cover the Saltreed pager until 2029-10-15.",
                "I can cover the Saltreed pager until 1015",
                Some("2029-10-15"),
                "until 1015",
            ),
            "2029-10-15",
            "overdue",
        ),
        (
            "near-miss: a clock time in a mail",
            vec![note(
                "k8",
                "email",
                "2029-12-04",
                "Wrenfield vendor call",
                "--- Tull, Brannoc <btull@example.com> @ 2029-12-04T10:00:00Z\nI will call the Wrenfield vendor at 4:30.\n",
            )],
            promise(
                "p",
                "k8",
                "2029-12-04",
                "Brannoc Tull will call the Wrenfield vendor at 4:30.",
                "I will call the Wrenfield vendor at 4:30.",
                Some("2029-12-04"),
                "at 4:30",
            ),
            "2029-12-04",
            "overdue",
        ),
    ];
    for (name, docs, rec, end, want) in &cases {
        let end_n = crate::my_asks::day_number(end).unwrap();
        let after = crate::chat::iso_of(end_n + crate::chat::LAPSE_GRACE_DAYS + 1).unwrap();
        let within = crate::chat::iso_of(end_n + crate::chat::LAPSE_GRACE_DAYS).unwrap();
        for grow in [0usize, 5, 30] {
            let w = with_growth(docs, std::slice::from_ref(rec), grow);
            let (rows, _) = every(&w, &after);
            let row = rows.get("p").unwrap_or_else(|| panic!("{name}: missing"));
            let got = row["band"].as_str().unwrap_or("");
            // a near-miss stays overdue, or undated when nothing resolved its day
            if *want == "overdue" {
                assert!(
                    got == "overdue" || got == "undated",
                    "{name} (+{grow}) at {after}: {row}"
                );
            } else {
                assert_eq!(got, *want, "{name} (+{grow}) at {after}: {row}");
                assert_eq!(row["lapsed"]["window_end"], json!(end), "{name}");
                let b = band_of(&w, &within, "p");
                assert!(b == "overdue" || b == "undated", "{name}: {b} at {within}");
            }
            assert_eq!(row["status"], json!("planned"), "{name}");
        }
    }
}

/// ax3 LP-1 (class `a short-horizon promise lapses although the extractor left its phrase out`): a chat promise whose due the
/// extractor resolved without writing `due_raw` (empty, or the due's own date) takes the short-horizon phrase its quote states for
/// that due, and lapses like AC-6's. Near-misses: a quote with no such phrase, a phrase whose window ends on another day than the due,
/// the same promise in a mail.
#[test]
pub(super) fn class_short_horizon_lapses_without_due_raw() {
    // (variant, docs, the promise, expected band well after its window)
    type Case = (&'static str, Vec<D>, R, &'static str);
    let one = |key: &'static str, date: &'static str, chan: &str, text: &'static str| {
        vec![chat(
            key,
            date,
            chan,
            &[(YS, "09:00", "status call is starting"), (ME, "09:05", text)],
        )]
    };
    let cases: Vec<Case> = vec![
        (
            "in a few min, no due_raw",
            one(
                "l1",
                "2030-03-04",
                "DM with Ysolde Marr",
                "I'll hop on in a few min",
            ),
            promise(
                "p",
                "l1",
                "2030-03-04",
                "Brannoc Tull will join the Kestrel call in a few minutes.",
                "I'll hop on in a few min",
                Some("2030-03-04"),
                "",
            ),
            "lapsed",
        ),
        (
            "in 10 minutes, due_raw is the date",
            one("l2", "2029-08-19", "#larch-ops", "will ping you in 10 minutes"),
            promise(
                "p",
                "l2",
                "2029-08-19",
                "Brannoc Tull will ping Ysolde about the Larch canary.",
                "will ping you in 10 minutes",
                Some("2029-08-19"),
                "2029-08-19",
            ),
            "lapsed",
        ),
        (
            "tonight, no due_raw",
            one(
                "l3",
                "2031-02-10",
                "DM with Caspian Rook",
                "I'll send the Quarry numbers tonight",
            ),
            promise(
                "p",
                "l3",
                "2031-02-10",
                "Brannoc Tull will send the Quarry numbers.",
                "I'll send the Quarry numbers tonight",
                Some("2031-02-10"),
                "",
            ),
            "lapsed",
        ),
        (
            "tomorrow morning, no due_raw",
            one(
                "l4",
                "2030-11-05",
                "Group DM",
                "will look at the Vellum alarm tomorrow morning",
            ),
            promise(
                "p",
                "l4",
                "2030-11-05",
                "Brannoc Tull will look at the Vellum alarm.",
                "will look at the Vellum alarm tomorrow morning",
                Some("2030-11-06"),
                "",
            ),
            "lapsed",
        ),
        (
            "in 20 minutes, no due at all",
            one(
                "l5",
                "2029-12-03",
                "DM with Caspian Rook",
                "will send the Saltreed sheet in 20 minutes",
            ),
            promise(
                "p",
                "l5",
                "2029-12-03",
                "Brannoc Tull will send the Saltreed sheet.",
                "will send the Saltreed sheet in 20 minutes",
                None,
                "",
            ),
            "lapsed",
        ),
        (
            "in an hour, no due at all",
            one(
                "l6",
                "2031-10-27",
                "#heron-ops",
                "I'll flip the Heron flag in an hour",
            ),
            promise(
                "p",
                "l6",
                "2031-10-27",
                "Brannoc Tull will flip the Heron flag.",
                "I'll flip the Heron flag in an hour",
                None,
                "",
            ),
            "lapsed",
        ),
        (
            "when I get home, no due at all",
            one(
                "l7",
                "2030-10-08",
                "DM with Ysolde Marr",
                "I'll redirect the Vellum endpoint when I get home",
            ),
            promise(
                "p",
                "l7",
                "2030-10-08",
                "Brannoc Tull will redirect the Vellum endpoint.",
                "I'll redirect the Vellum endpoint when I get home",
                None,
                "",
            ),
            "lapsed",
        ),
        // near-misses
        (
            "no due, no phrase",
            one(
                "n0",
                "2031-07-21",
                "DM with Ysolde Marr",
                "I'll write up the Pellow notes",
            ),
            promise(
                "p",
                "n0",
                "2031-07-21",
                "Brannoc Tull will write up the Pellow notes.",
                "I'll write up the Pellow notes",
                None,
                "",
            ),
            "undated",
        ),
        (
            "no due, an event form",
            one(
                "n01",
                "2029-09-16",
                "DM with Caspian Rook",
                "I'll ping you after lunch",
            ),
            promise(
                "p",
                "n01",
                "2029-09-16",
                "Brannoc Tull will ping Caspian.",
                "I'll ping you after lunch",
                None,
                "",
            ),
            "undated",
        ),
        (
            "no due, another person's ask",
            one(
                "n02",
                "2030-08-26",
                "DM with Ysolde Marr",
                "can you send it in 10 minutes",
            ),
            R {
                stated_by: Some("Marr, Ysolde"),
                stated_at: Some("2030-08-26"),
                status: "open",
                ..r(
                    "p",
                    "n02",
                    "Ysolde asks Brannoc to send it.",
                    "can you send it in 10 minutes",
                )
            },
            "undated",
        ),
        (
            "no due, a day part",
            one(
                "n00",
                "2030-02-11",
                "DM with Caspian Rook",
                "I'll draft the Pellow plan tomorrow",
            ),
            promise(
                "p",
                "n00",
                "2030-02-11",
                "Brannoc Tull will draft the Pellow plan.",
                "I'll draft the Pellow plan tomorrow",
                None,
                "",
            ),
            "undated",
        ),
        (
            "no phrase in the quote",
            one(
                "n1",
                "2030-03-04",
                "DM with Ysolde Marr",
                "I'll send the Kelda notes",
            ),
            promise(
                "p",
                "n1",
                "2030-03-04",
                "Brannoc Tull will send the Kelda notes.",
                "I'll send the Kelda notes",
                Some("2030-03-04"),
                "",
            ),
            "overdue",
        ),
        (
            "a phrase for another day",
            one(
                "n2",
                "2029-06-11",
                "DM with Ysolde Marr",
                "I'll ping you in a few min about the Friday review",
            ),
            promise(
                "p",
                "n2",
                "2029-06-11",
                "Brannoc Tull will run the Friday review.",
                "I'll ping you in a few min about the Friday review",
                Some("2029-06-15"),
                "",
            ),
            "overdue",
        ),
        (
            "a mail",
            vec![note(
                "n3",
                "email",
                "2031-04-14",
                "Kestrel call",
                "From: Tull, Brannoc <btull@example.com>\n\nI'll hop on in a few min",
            )],
            promise(
                "p",
                "n3",
                "2031-04-14",
                "Brannoc Tull will join the Kestrel call.",
                "I'll hop on in a few min",
                Some("2031-04-14"),
                "",
            ),
            "overdue",
        ),
    ];
    for (name, docs, rec, want) in &cases {
        let end_n =
            crate::my_asks::day_number(rec.due.unwrap_or_else(|| rec.stated_at.unwrap())).unwrap() + 1;
        let after = crate::chat::iso_of(end_n + crate::chat::LAPSE_GRACE_DAYS + 5).unwrap();
        for grow in [0usize, 30] {
            let w = with_growth(docs, std::slice::from_ref(rec), grow);
            let (rows, _) = every(&w, &after);
            let row = rows.get("p").unwrap_or_else(|| panic!("{name}: missing"));
            if *want == "lapsed" {
                assert_eq!(row["band"], json!(want), "{name} (+{grow}) at {after}: {row}");
                assert_eq!(row["lapsed"]["basis"], json!("short_horizon"), "{name}");
            } else {
                // not a short-horizon lapse; a past call may still lapse as a past appointment (APP-1, stale-asks)
                assert_ne!(
                    row["lapsed"]["basis"],
                    json!("short_horizon"),
                    "{name} (+{grow}) at {after}: {row}"
                );
                if row["lapsed"]["basis"] != json!("appointment_past") {
                    assert_ne!(row["band"], json!("lapsed"), "{name} (+{grow}) at {after}: {row}");
                }
            }
        }
    }
}
