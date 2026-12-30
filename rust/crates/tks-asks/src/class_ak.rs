//! asks-consol (AK-n; debt-pass3 Q1-17, Q1-12, Q1-15): class tests of the measured `my_asks` fixes. Synthetic worlds (invented people
//! and products, years 2029-2031) read through `commitments.asks` as the product does; near-misses for each class; corpus-growth
//! variants x 0 / 30 unrelated documents.

#![allow(clippy::too_many_lines, clippy::type_complexity)] // tables of synthetic variants

use std::fmt::Write as _;

use serde_json::{Map, Value, json};

use super::{D, R, World, asks_at, growth, r, world};

const ME: &str = "Tull, Brannoc <btull@example.com>";
const YS: &str = "Marr, Ysolde <ymarr@example.com>";
const CR: &str = "Rook, Caspian <crook@example.com>";

/// A chat document of one conversation and day (`(author, HH:MM, text)` in order) whose `Subject:` repeats the start of its first
/// message, as the chat pull writes it.
fn chat_subject(key: &'static str, date: &'static str, chan: &str, msgs: &[(&str, &str, &str)]) -> D {
    let body: Vec<String> = msgs
        .iter()
        .map(|(a, t, x)| format!("--- {a} @ {date}T{t}:00Z\n{x}\n"))
        .collect();
    let first: String = msgs[0].2.chars().take(60).collect();
    D {
        key,
        date,
        body: format!(
            "Source: slack\nSubject: {chan}: {first} ...\nDate: {date}\nChannel: {chan}\n\n{}\n",
            body.join("\n")
        ),
    }
}

/// The same, with a `Subject:` that does not repeat the first message.
fn chat_plain(key: &'static str, date: &'static str, chan: &str, msgs: &[(&str, &str, &str)]) -> D {
    let mut d = chat_subject(key, date, chan, msgs);
    let first: String = msgs[0].2.chars().take(60).collect();
    d.body = d.body.replacen(&format!("{first} ..."), "conversation", 1);
    d
}

pub(super) fn with_growth(docs: &[D], recs: &[R], n: usize) -> World {
    let (gd, gr) = growth(n);
    let mut d = docs.to_vec();
    d.extend(gd);
    let mut rs = recs.to_vec();
    rs.extend(gr);
    world(&d, &rs)
}

/// Record `id` in the widest view, or `None`.
pub(super) fn widest(w: &World, as_of: &str, id: &str) -> Option<Map<String, Value>> {
    let v = asks_at(
        &w.root,
        as_of,
        &json!({"include_waiting": true, "include_done": true, "include_lapsed": true, "include_stale": true,
                "include_involved": true, "limit": 200, "max_bytes": 28000}),
    );
    v["asks"]
        .as_array()
        .unwrap_or_else(|| panic!("{v}"))
        .iter()
        .find(|x| x["rec_id"] == id)
        .and_then(|x| x.as_object().cloned())
}

/// `(band, closure basis)` of record `id` in the widest view.
pub(super) fn band_basis(w: &World, as_of: &str, id: &str) -> (String, String) {
    widest(w, as_of, id).map_or_else(
        || ("missing".to_string(), String::new()),
        |x| {
            (
                x.get("band").and_then(Value::as_str).unwrap_or("").to_string(),
                x.get("closure")
                    .and_then(|c| c.get("basis"))
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string(),
            )
        },
    )
}

/// AK-5 (Q1-17, class `a quote of a chat's first message is read in that message`): a chat document's `Subject:` repeats the start
/// of its first message, so the quote of an ask made in that message was found in the header first and had no message timestamp:
/// every rule that needs it (AR-3, AC-8, CP-1, XD-2, the same-document `later`) skipped the ask. The timestamp is now read at the
/// quote's first place after the header lines. Variants: DM and channel, the reader's bare completion (AR-3) and the reader's later
/// sentence on the item (AC-8), different wording, times and years, the first message being the only or one of several messages.
/// Near-misses: the quote held only by the header (no message has it) stays without a message (no author, so RAS-2 still drops it); another person's `sent!`; a quote of
/// a ticket's description (no message) that a later reminder repeats keeps the description's place (no timestamp, so the ticket's own
/// resolving message, earlier than the reminder, still closes it). Every case also with a `Subject:` that does not repeat the first
/// message (the answer must be the same). Corpus growth: 0 and 30 unrelated documents.
#[test]
pub(super) fn class_a_first_message_quote_is_read_in_its_message() {
    // (name, channel, date, messages, record text, due, expected (band, basis))
    type Case = (
        &'static str,
        &'static str,
        &'static str,
        Vec<(&'static str, &'static str, &'static str)>,
        &'static str,
        &'static str,
        (&'static str, &'static str),
    );
    let cases: Vec<Case> = vec![
        (
            "AR-3 DM bare done",
            "DM with Ysolde Marr",
            "2031-04-14",
            vec![
                (ME, "09:00", "I'll send you the Tidecall deck in a bit"),
                (YS, "09:05", "thanks!"),
                (ME, "09:40", "sent!"),
            ],
            "Brannoc Tull will send the Tidecall deck to Ysolde Marr.",
            "2031-04-14",
            ("done", "reader_says_done"),
        ),
        (
            "AR-3 channel submitted",
            "#pennant-release",
            "2030-02-11",
            vec![
                (
                    ME,
                    "14:21",
                    "Will get you the Quillon entry by eod today, just checking the numbers.",
                ),
                (CR, "14:24", "Sounds good!"),
                (ME, "17:20", "just submitted it"),
            ],
            "Brannoc Tull will submit the Quillon entry by end of day.",
            "2030-02-11",
            ("done", "reader_says_done"),
        ),
        (
            "AR-3 only the promise then done",
            "DM with Caspian Rook",
            "2029-10-02",
            vec![
                (ME, "08:15", "I will file the Saltreed access ticket this morning"),
                (ME, "10:30", "done"),
            ],
            "Brannoc Tull will file the Saltreed access ticket.",
            "2029-10-02",
            ("done", "reader_says_done"),
        ),
        (
            "AR-3 shared them",
            "#wrenfield-team",
            "2030-07-19",
            vec![
                (
                    ME,
                    "11:00",
                    "I'll share the Wrenfield retro notes with the team after lunch",
                ),
                (YS, "11:02", "great"),
                (ME, "13:45", "ok, I've shared them"),
            ],
            "Brannoc Tull will share the Wrenfield retro notes with the team.",
            "2030-07-19",
            ("done", "reader_says_done"),
        ),
        // near-misses
        (
            "another person says sent",
            "DM with Ysolde Marr",
            "2031-04-14",
            vec![
                (ME, "09:00", "I'll send you the Tidecall deck in a bit"),
                (YS, "09:40", "sent!"),
            ],
            "Brannoc Tull will send the Tidecall deck to Ysolde Marr.",
            "2031-04-14",
            ("due_soon", ""),
        ),
        (
            "a completion with its own object",
            "#pennant-release",
            "2030-02-11",
            vec![
                (ME, "09:00", "I'll send you the Brindle budget in a bit"),
                (ME, "09:40", "just submitted the Pennant forecast"),
            ],
            "Brannoc Tull will send the Brindle budget.",
            "2030-02-11",
            ("due_soon", ""),
        ),
    ];
    for (name, chan, date, msgs, text, due, want) in &cases {
        let recs = vec![R {
            due: Some(due),
            stated_by: Some("Tull, Brannoc"),
            ..r("a", "c1", text, msgs[0].2)
        }];
        for (form, d) in [
            ("subject repeats", chat_subject("c1", date, chan, msgs)),
            ("plain subject", chat_plain("c1", date, chan, msgs)),
        ] {
            for grow in [0usize, 30] {
                let w = with_growth(std::slice::from_ref(&d), &recs, grow);
                let (b, basis) = band_basis(&w, date, "a");
                assert_eq!((b.as_str(), basis.as_str()), *want, "{name} / {form} (+{grow})");
            }
        }
    }
    // near-miss: the quote is held only by the header (the first message says something else): no message, no completion read
    let msgs = [
        (ME, "09:00", "morning! quick one on Tidecall"),
        (ME, "09:40", "done"),
    ];
    let mut d = chat_plain("c1", "2031-04-14", "DM with Ysolde Marr", &msgs);
    d.body = d.body.replacen(
        "DM with Ysolde Marr: conversation",
        "DM with Ysolde Marr: I'll send you the Tidecall deck in a bit",
        1,
    );
    let recs = vec![R {
        due: Some("2031-04-14"),
        stated_by: Some("Tull, Brannoc"),
        ..r(
            "a",
            "c1",
            "Brannoc Tull will send the Tidecall deck to Ysolde Marr.",
            "I'll send you the Tidecall deck in a bit",
        )
    }];
    for grow in [0usize, 30] {
        let w = with_growth(std::slice::from_ref(&d), &recs, grow);
        assert_eq!(
            band_basis(&w, "2031-04-14", "a"),
            // no message holds it: no author, so RAS-2 drops the sentence that speaks to the reader, as before; never `done`
            ("missing".to_string(), String::new()),
            "header only (+{grow})"
        );
    }
    // near-miss: a ticket's description is no message; a later reminder that repeats it is not where the ask was made, so the
    // ticket's own resolving message (before the reminder) still closes it (AP-3 ticket_message)
    let ask = "Please rotate the Brindle signing keys before the audit.";
    let body = format!(
        "Source: ticket\nId: 7d1e\nSubject: Rotate the Brindle signing keys\nDate: 2030-05-02\nAssignee: btull\n\n{ask}\n\n\
         --- Vance, Oriel <ovance@example.com> @ 2030-05-04T10:00:00Z (correspondence)\nThis ticket is now resolved.\n\n\
         --- Vance, Oriel <ovance@example.com> @ 2030-05-06T09:00:00Z (correspondence)\nReminder: {ask}\n"
    );
    let d = D {
        key: "tk1",
        date: "2030-05-02",
        body,
    };
    let recs = vec![r(
        "t",
        "tk1",
        "Brannoc Tull must rotate the Brindle signing keys before the audit.",
        ask,
    )];
    for grow in [0usize, 30] {
        let w = with_growth(std::slice::from_ref(&d), &recs, grow);
        assert_eq!(
            band_basis(&w, "2030-05-08", "t"),
            ("done".to_string(), "ticket_message".to_string()),
            "ticket description (+{grow})"
        );
    }
}

/// A chat document whose messages carry their own timestamps (`(author, ts, text)`), so a thread can hold a later day's reply.
fn chat_at(key: &'static str, date: &'static str, chan: &str, msgs: &[(&str, &str, &str)]) -> D {
    let body: Vec<String> = msgs
        .iter()
        .map(|(a, t, x)| format!("--- {a} @ {t}\n{x}\n"))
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

/// AK-6 (Q1-12, class `an answer after as_of does not close a request`): AW-1's `owner_answer` read the owner's replies with no
/// `as_of` bound, so a request read as of a past day was closed by a reply written later (every other closer is bounded). Variants:
/// a reply in the next day's document of the channel, a later day's reply in the request's own thread, a reply two days later, each
/// for a yes (`owner_agreed`), a block (`owner_blocked`) and a progress answer (`owner_answered`), names and years 2029-2031.
/// Near-misses: the same worlds read on the reply's day are closed with the same basis; a reply before `as_of` in the same
/// thread closes it. Corpus growth: 0 and 30 unrelated documents.
#[test]
pub(super) fn class_an_answer_after_as_of_does_not_close_a_request() {
    let cr = ("crook", "Caspian Rook");
    let ys = ("ymarr", "Ysolde Marr");
    // (name, owner, owner author, request, reply, basis)
    let asks: [(&str, (&str, &str), &str, &str, &str, &str); 3] = [
        (
            "yes",
            cr,
            CR,
            "can you add Oriel to the Quillon meeting",
            "Yes",
            "owner_agreed",
        ),
        (
            "blocked",
            ys,
            YS,
            "@Ysolde Marr can you please look at TICKET-77310?",
            "dont have access",
            "owner_blocked",
        ),
        (
            "status",
            cr,
            CR,
            "any update on the Saltreed migration?",
            "still running, about half the hosts so far",
            "owner_answered",
        ),
    ];
    // (layout, request day, reply ts, reply day, day before the reply)
    let layouts: [(&str, &str, &str, &str, &str); 3] = [
        (
            "next day's document",
            "2030-03-11",
            "2030-03-12T09:10:00Z",
            "2030-03-12",
            "2030-03-11",
        ),
        (
            "later reply in the thread",
            "2029-11-05",
            "2029-11-06T08:00:00Z",
            "2029-11-06",
            "2029-11-05",
        ),
        (
            "two days later",
            "2031-01-20",
            "2031-01-22T16:45:00Z",
            "2031-01-22",
            "2031-01-21",
        ),
    ];
    // a yes and a block are read in the request's own document only (AR-2), so they get the thread layout; a status answer every one
    let mut cases = Vec::new();
    for (aname, owner, by, request, reply, basis) in asks {
        for layout in layouts {
            if aname == "status" || layout.0 == "later reply in the thread" {
                cases.push((aname, owner, by, request, reply, basis, layout));
            }
        }
    }
    cases.push((
        "status 2",
        ys,
        YS,
        "any update on the Pennant rollout?",
        "about 40 hosts left, should finish tonight",
        "owner_answered",
        layouts[0],
    ));
    for (aname, owner, by, request, reply, basis, layout) in cases {
        {
            let (lname, day, reply_ts, reply_day, before) = layout;
            let chan = "DM with the team";
            let req_ts = format!("{day}T11:30:00Z");
            let mut docs = vec![];
            if lname == "later reply in the thread" {
                docs.push(chat_at(
                    "c1",
                    day,
                    chan,
                    &[(ME, &req_ts, request), (by, reply_ts, reply)],
                ));
            } else {
                docs.push(chat_at("c1", day, chan, &[(ME, &req_ts, request)]));
                docs.push(chat_at("c2", reply_day, chan, &[(by, reply_ts, reply)]));
            }
            let recs = vec![R {
                owner: Some(owner.0),
                owner_surface: Some(owner.1),
                stated_by: Some("Tull, Brannoc"),
                ..r("a", "c1", &format!("Brannoc asked {} to act.", owner.1), request)
            }];
            for grow in [0usize, 30] {
                let w = with_growth(&docs, &recs, grow);
                let name = format!("{aname} / {lname} (+{grow})");
                assert_eq!(
                    band_basis(&w, before, "a"),
                    ("waiting".to_string(), String::new()),
                    "{name}: before the reply"
                );
                // near-misses: on the reply's day the reply closes it
                assert_eq!(
                    band_basis(&w, reply_day, "a"),
                    ("done".to_string(), basis.to_string()),
                    "{name}: as of {reply_day}"
                );
            }
        }
    }
    // near-miss: a same-day reply before as_of closes it
    let docs = vec![chat_at(
        "c1",
        "2030-07-07",
        "DM with Caspian Rook",
        &[
            (
                ME,
                "2030-07-07T11:30:00Z",
                "can you add Oriel to the Quillon meeting",
            ),
            (CR, "2030-07-07T11:31:00Z", "Yes"),
        ],
    )];
    let recs = vec![R {
        owner: Some(cr.0),
        owner_surface: Some(cr.1),
        stated_by: Some("Tull, Brannoc"),
        ..r(
            "a",
            "c1",
            "Brannoc asked Caspian Rook to act.",
            "can you add Oriel to the Quillon meeting",
        )
    }];
    let w = with_growth(&docs, &recs, 0);
    assert_eq!(
        band_basis(&w, "2030-07-07", "a"),
        ("done".to_string(), "owner_agreed".to_string())
    );
}

/// AK-7 (Q1-15, class `a reopened ticket is not closed by an earlier close`): AC-1a `ticket_closed` took any later finished record of
/// the ticket that says it is closed, while AP-3 `ticket_resolved` follows the ticket's newest state; so a ticket reopened after its
/// resolution was `done` by the old close. `ticket_closed` now defers to the newest state of the ticket's own messages. Variants: the
/// close worded `resolved` / `closed` / `marked the issue resolved`, the reopen worded `Reopening` / `re-opened` / `reopens`, a reply
/// between them, names and years 2029-2031. Near-misses: no reopen (closed, `ticket_closed`); a reopen and a second resolution (closed
/// again, `ticket_closed`); `will stay open until` / `we may reopen it until` (no reopen: the REOPENED pattern skips `until`); x 0 / 30
/// unrelated documents.
#[test]
pub(super) fn class_a_reopened_ticket_is_not_closed_by_an_earlier_close() {
    let ov = "Vance, Oriel <ovance@example.com>";
    let ask = "Brannoc can you rotate the Brindle signing keys before the audit?";
    // (name, date, close message, the close record's text, later messages, expected (band, basis))
    let cases: Vec<(&str, &str, &str, &str, Vec<&str>, (&str, &str))> = vec![
        (
            "reopening",
            "2030-05-02",
            "This ticket is now resolved.",
            "Oriel Vance resolved the ticket after the Brindle key rotation.",
            vec!["Reopening: the old Brindle key is still served by two hosts."],
            ("undated", ""),
        ),
        (
            "re-opened after a reply",
            "2029-08-14",
            "Closing this ticket, keys rotated.",
            "Oriel Vance closed the ticket for the Brindle key rotation.",
            vec![
                "thanks!",
                "Ticket re-opened, the audit found a stale Brindle key.",
            ],
            ("undated", ""),
        ),
        (
            "reopens",
            "2031-02-27",
            "I marked the issue resolved.",
            "Oriel Vance marked the issue resolved for the Brindle signing keys.",
            vec!["The scanner reopens this: Brindle signing keys still old in eu-west."],
            ("undated", ""),
        ),
        // near-misses
        (
            "no reopen",
            "2030-05-02",
            "This ticket is now resolved.",
            "Oriel Vance resolved the ticket after the Brindle key rotation.",
            vec!["thanks for the quick turnaround"],
            ("done", "ticket_closed"),
        ),
        (
            "reopened then resolved again",
            "2029-08-14",
            "Closing this ticket, keys rotated.",
            "Oriel Vance closed the ticket for the Brindle key rotation.",
            vec![
                "Reopening, one host missed.",
                "Resolved the ticket again: the last host has the new Brindle key.",
            ],
            ("done", "ticket_closed"),
        ),
        (
            "until is no reopen",
            "2031-02-27",
            "This ticket is now resolved.",
            "Oriel Vance resolved the ticket after the Brindle key rotation.",
            vec!["We may reopen it until the audit signs off, no action needed."],
            ("done", "ticket_closed"),
        ),
    ];
    for (name, date, close, close_text, later, want) in &cases {
        let mut body = format!(
            "Source: ticket\nId: 7d1e\nSubject: Rotate the Brindle signing keys\nDate: {date}\nAssignee: btull\n\nKey rotation request.\n\n\
             --- {ov} @ {date}T09:00:00Z (correspondence)\n{ask}\n\n--- {ov} @ {date}T15:00:00Z (correspondence)\n{close}\n"
        );
        for (i, m) in later.iter().enumerate() {
            let _ = write!(
                body,
                "\n--- {ov} @ {date}T{:02}:30:00Z (correspondence)\n{m}\n",
                16 + i
            );
        }
        let d = D {
            key: "tk1",
            date,
            body,
        };
        let recs = vec![
            r(
                "t",
                "tk1",
                "Brannoc Tull must rotate the Brindle signing keys before the audit.",
                ask,
            ),
            R {
                status: "done",
                owner: Some("ovance"),
                owner_surface: Some("Oriel Vance"),
                ..r("c", "tk1", close_text, close)
            },
        ];
        for grow in [0usize, 30] {
            let w = with_growth(std::slice::from_ref(&d), &recs, grow);
            let (b, basis) = band_basis(&w, date, "t");
            assert_eq!((b.as_str(), basis.as_str()), *want, "{name} (+{grow})");
        }
    }
}

/// AK-8 (Q1-11, class `a lapse without a phrase names its basis`): the text answer printed every lapse as `(lapsed: '<phrase>' said in
/// <source>, window ended <day>)`, but the lapses of A6b-2 (`fallback_past`), A6b-6 (`in_progress`) and AW-1 (`waiting_past`) have no
/// phrase and no source, so they read `(lapsed: '' said in , window ended ...)`. A lapse without a phrase now prints its basis.
/// Variants: each of the three bases, other days, waiting and own rows, a lapse whose phrase is the empty string. Near-misses: an AC-6
/// `short_horizon` lapse with its phrase and source keeps its line; a row without a lapse prints none.
#[test]
pub(super) fn class_a_lapse_without_a_phrase_names_its_basis() {
    let lapse_row = |rid: &str, role: &str, lapsed: &Value| {
        json!({"rec_id": rid, "kind": "action", "status": "open", "text": format!("Brannoc Tull keeps the Quillon item {rid}."),
               "quote": "q", "due": null, "band": "lapsed", "days": null, "role": role, "asked_by": null, "copies": [],
               "source": {"doc_id": format!("c-{rid}"), "title": "t", "date": "2030-04-02"}, "lapsed": lapsed})
    };
    let cases = [
        (
            json!({"basis": "fallback_past", "window_end": "2030-04-03", "grace_days": 1}),
            "(lapsed: fallback_past, window ended 2030-04-03)",
        ),
        (
            json!({"basis": "in_progress", "window_end": "2029-12-01", "grace_days": 1}),
            "(lapsed: in_progress, window ended 2029-12-01)",
        ),
        (
            json!({"basis": "waiting_past", "window_end": "2031-07-15", "grace_days": 7}),
            "(lapsed: waiting_past, window ended 2031-07-15)",
        ),
        (
            json!({"basis": "in_progress", "window_end": "2030-02-28", "grace_days": 1, "phrase": ""}),
            "(lapsed: in_progress, window ended 2030-02-28)",
        ),
        (
            json!({"basis": "waiting_past", "window_end": "2029-06-30", "grace_days": 7}),
            "(lapsed: waiting_past, window ended 2029-06-30)",
        ),
        (
            json!({"basis": "fallback_past", "window_end": "2031-01-09", "grace_days": 1}),
            "(lapsed: fallback_past, window ended 2031-01-09)",
        ),
        // near-miss: an AC-6 lapse with its phrase keeps its line
        (
            json!({"basis": "short_horizon", "phrase": "after lunch", "source": "chat", "window_end": "2030-04-02", "grace_days": 1}),
            "(lapsed: 'after lunch' said in chat, window ended 2030-04-02)",
        ),
    ];
    for (i, (lapsed, want)) in cases.iter().enumerate() {
        for role in ["own", "waiting"] {
            let rid = format!("r{i}");
            let result = json!({"asks": [lapse_row(&rid, role, lapsed)], "counts": {"lapsed": 1}, "total": 1, "listed": ["lapsed"],
                                "person": "Brannoc Tull", "as_of": "2031-08-01", "offset": 0});
            let text = crate::my_asks::render(&result);
            assert!(text.contains(want), "{i} {role}: {text}");
            assert!(!text.contains("said in ,"), "{i} {role}: {text}");
        }
    }
    // near-miss: a row without a lapse prints no lapse
    let mut row = lapse_row("n", "own", &Value::Null);
    row.as_object_mut().unwrap().remove("lapsed");
    row["band"] = json!("undated");
    let text = crate::my_asks::render(
        &json!({"asks": [row], "counts": {"undated": 1}, "total": 1, "listed": ["undated"],
                                              "person": "Brannoc Tull", "as_of": "2031-08-01", "offset": 0}),
    );
    assert!(!text.contains("lapsed:"), "{text}");
}

/// AK-10 (class `a list announcement that only asks to read it informs the reader`): a mail to a group (`Hi Folks,`, `Hello all`,
/// `Dear team`, `Team,`) whose only ask is to read something already sent (`Please read the below message`, `see the attached`,
/// `review the earlier email`) or to reach out with questions (`don't hesitate to reach out`, `let us know if you have any
/// questions`), with no deliverable and no deadline, is an announcement: it goes to `involves` (reason `broadcast`), counted and
/// listable, out of the default view. Variants: six greetings and wordings on list mails, names and years 2029-2031. Near-misses: a
/// review with a deadline on a list mail (`please review the Quillon draft by Friday`), a read with a deliverable (`read the below and
/// send me your comments`), the same read ask to one person (`Hi Brannoc,`), a list mail asking to register; x 0 / 30 unrelated
/// documents.
#[test]
pub(super) fn class_a_list_announcement_that_only_asks_to_read_informs() {
    // (name, source, greeting, quote, record text, broadcast?)
    let cases: [(&str, &str, &str, &str, &str, bool); 10] = [
        (
            "folks read below",
            "email",
            "Hi Folks,",
            "Please read the below note regarding the 2030 Quillon office move.",
            "Recipients should read the earlier note about the 2030 Quillon office move.",
            true,
        ),
        (
            "all see attached",
            "email",
            "Hello all,",
            "Please see the attached Pennant roadmap. Feel free to reach out with questions.",
            "Recipients should see the attached Pennant roadmap and reach out with questions.",
            true,
        ),
        (
            "team earlier email",
            "email",
            "Dear team,",
            "Please review the earlier email on the Tidecall offsite and don't hesitate to reach out to me.",
            "The team should review the earlier email on the Tidecall offsite.",
            true,
        ),
        (
            "team colon following",
            "email",
            "Team:",
            "Please read the following announcement about Brindle access changes.",
            "Team members should read the following announcement about Brindle access changes.",
            true,
        ),
        (
            "everyone questions",
            "email",
            "Hi everyone,",
            "Please reach out to Ysolde or me with any questions about the Saltreed policy.",
            "Recipients can contact Ysolde Marr with questions about the Saltreed policy (see the attached note).",
            true,
        ),
        (
            "morning all go through",
            "email",
            "Good morning all,",
            "Please go through the attached Wrenfield FAQ; let us know if you have any questions.",
            "Everyone should go through the attached Wrenfield FAQ.",
            true,
        ),
        // near-misses
        (
            "review by friday",
            "email",
            "Hi all,",
            "Please review the Quillon draft by Friday.",
            "Recipients should review the Quillon draft by Friday.",
            false,
        ),
        (
            "read and send comments",
            "email",
            "Hello all,",
            "Please read the below and send me your comments.",
            "Recipients should read the below proposal and send comments.",
            false,
        ),
        (
            "one person",
            "email",
            "Hi Brannoc,",
            "Please read the below note regarding the 2030 Quillon office move.",
            "Brannoc should read the earlier note about the 2030 Quillon office move.",
            false,
        ),
        (
            "register",
            "email",
            "Hi Folks,",
            "Please register for the Pennant summit, see the attached agenda.",
            "Recipients should register for the Pennant summit (see the attached agenda).",
            false,
        ),
    ];
    check_broadcast(&cases);
}

/// AK-10's world for one list-mail case each: `(name, source, greeting, quote, record text, broadcast?)` x 0 / 30 unrelated documents.
fn check_broadcast(cases: &[(&str, &str, &str, &str, &str, bool)]) {
    for (i, (name, source, greeting, quote, text, broadcast)) in cases.iter().enumerate() {
        let key: &'static str = ["m0", "m1", "m2", "m3", "m4", "m5", "m6", "m7", "m8", "m9"][i];
        let date: &'static str = [
            "2030-03-04",
            "2029-11-12",
            "2031-05-20",
            "2030-08-01",
            "2029-02-14",
            "2031-09-09",
            "2030-03-04",
            "2029-11-12",
            "2031-05-20",
            "2030-08-01",
        ][i];
        let body = format!(
            "Source: {source}\nId: x{i}\nSubject: An update for the group\nFrom: Marr, Ysolde\nDate: {date}\n\n\
             --- {YS} @ {date}T09:00:00Z\n{greeting}\n\n{quote}\n\nThanks,\nYsolde\n"
        );
        let d = D { key, date, body };
        let recs = vec![R {
            owner: None,
            owner_surface: None,
            stated_by: Some("Marr, Ysolde"),
            ..r("a", key, text, quote)
        }];
        for grow in [0usize, 30] {
            let w = with_growth(std::slice::from_ref(&d), &recs, grow);
            let row = widest(&w, date, "a");
            let reason = row
                .as_ref()
                .and_then(|x| x.get("involves"))
                .and_then(|v| v.get("reason"))
                .and_then(Value::as_str);
            let band = row
                .as_ref()
                .and_then(|x| x.get("band"))
                .and_then(Value::as_str)
                .unwrap_or("missing")
                .to_string();
            if *broadcast {
                assert_eq!(
                    (band.as_str(), reason),
                    ("involves", Some("broadcast")),
                    "{name} (+{grow})"
                );
            } else {
                assert!(
                    reason != Some("broadcast") && band != "missing",
                    "{name} (+{grow}): {band} {reason:?}"
                );
            }
        }
    }
}

/// AG-L (debt-pass5; debt7 D8F-7), class `class_ag_a_bare_group_word_opening_is_a_group_greeting`: a list mail that opens with a
/// group word alone (`Teams,`, `Leaders:`, `Guys!`) is written to a group like one that opens `Team:` or `Folks,`: AK-10's bare
/// branch reads rule 8's group words ([`crate::addressee::group_words`]), every one of them. Variants: six bare openings (three of
/// the words the bare branch lacked, three it had) with `,` / `:` / `!`, names and years 2029-2031. Near-misses: a group word that
/// starts a phrase (`Team leads:`), a longer word (`Leadership,`, `Guysborough crew,`), one person; x 0 / 30 unrelated documents.
#[test]
pub(super) fn class_ag_a_bare_group_word_opening_is_a_group_greeting() {
    let q = "Please read the below note regarding the 2030 Quillon office move.";
    let t = "Recipients should read the earlier note about the 2030 Quillon office move.";
    let cases: [(&str, &str, &str, &str, &str, bool); 10] = [
        ("teams comma", "email", "Teams,", q, t, true),
        ("leaders colon", "email", "Leaders:", q, t, true),
        (
            "guys bang",
            "email",
            "Guys!",
            "Please see the attached Pennant roadmap. Feel free to reach out with questions.",
            "Recipients should see the attached Pennant roadmap and reach out with questions.",
            true,
        ),
        ("everybody colon", "email", "Everybody:", q, t, true),
        (
            "yall comma",
            "email",
            "Y'all,",
            "Please go through the attached Wrenfield FAQ; let us know if you have any questions.",
            "Everyone should go through the attached Wrenfield FAQ.",
            true,
        ),
        ("folks bang", "email", "Folks!", q, t, true),
        // near-misses
        ("team leads", "email", "Team leads:", q, t, false),
        ("leadership", "email", "Leadership,", q, t, false),
        ("guysborough", "email", "Guysborough crew,", q, t, false),
        (
            "one person",
            "email",
            "Brannoc,",
            q,
            "Brannoc should read the earlier note about the 2030 Quillon office move.",
            false,
        ),
    ];
    check_broadcast(&cases);
    // every group word opens a group message bare, and the greeting branch keeps them too
    for w in crate::addressee::group_words!()
        .replace("y'?all", "y'all|yall")
        .split('|')
    {
        for sep in [",", ":", "!"] {
            let line = format!("{}{sep} please read the below.", w[..1].to_uppercase() + &w[1..]);
            assert!(crate::closure::to_group(&line), "{line}");
        }
        assert!(
            crate::closure::to_group(&format!("Hi {w}, please read the below.")),
            "Hi {w}"
        );
    }
}
