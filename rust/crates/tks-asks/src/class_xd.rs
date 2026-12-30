//! Class tests of closure-x XD-1 / XD-2 (blind audit #8 is a DEV set): an ask closed by a later message in ANOTHER document, and a
//! promise stored done although its document shows no completion. Synthetic worlds (invented people and products, years 2029-2031)
//! read through `commitments.asks` as the product does; near-misses for each class; corpus-growth variants x 0 / 30 unrelated
//! documents.
//!
//! - `class_xd_cross_doc_closure_closes_ask` (XD-1): a mail ask closed by the reader's reply on the ticket that follows it (shared
//!   code-like names), a promise without an object of its own (`Will get it done tonight`) closed the same way, a promise to inform
//!   closed by the next day's DM, a question answered in the next day's DM, a promise in one channel closed in another by a shared
//!   ticket id, a mail ask closed by a later mail with the same link, an act closed in another channel by its own nouns. Near-misses: a
//!   progress note, a different item with the same person, a shared id with another person's act, an acknowledgement, a question in
//!   between, an unrelated next message.
//! - `class_xd_done_not_shown_reopens_promise` (XD-2): the reader's firm promise stored done while its document only reports a wait
//!   (`now waiting on 2 sign-offs`) is listed open, and a later `all approvals received` does not close it; a completion in the
//!   document or a later linked completion keeps it done.

#![allow(clippy::too_many_lines)] // tables of synthetic variants

use serde_json::{Map, Value, json};

use super::{D, R, World, asks_at, growth, r, world};
use crate::crossdoc::{Act, act_of, code_like, completes, others_act, statement, strong_words};

pub(super) const ME: &str = "Tull, Brannoc <btull@example.com>";
pub(super) const YS: &str = "Marr, Ysolde <ymarr@example.com>";
pub(super) const CR: &str = "Rook, Caspian <crook@example.com>";

/// A chat document of one conversation and day (`(author, HH:MM, text)` in order).
pub(super) fn chat(
    key: &'static str,
    date: &'static str,
    chan: &str,
    id: &str,
    msgs: &[(&str, &str, &str)],
) -> D {
    let body: Vec<String> = msgs
        .iter()
        .map(|(a, t, x)| format!("--- {a} @ {date}T{t}:00Z\n{x}\n"))
        .collect();
    D {
        key,
        date,
        body: format!(
            "Source: slack\nId: sl-{id}-{}\nSubject: {chan}: conversation\nFrom: {ME}\nDate: {date}\nChannel: {chan}\n\n{}\n",
            date.replace('-', ""),
            body.join("\n")
        ),
    }
}

/// A mail thread (`(author, timestamp, text)`), newest message first as the pull writes it.
pub(super) fn mail(key: &'static str, date: &'static str, subject: &str, msgs: &[(&str, &str, &str)]) -> D {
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

/// A ticket with its description and comments (`(login, timestamp, text)`).
pub(super) fn ticket(
    key: &'static str,
    date: &'static str,
    subject: &str,
    desc: &str,
    msgs: &[(&str, &str, &str)],
) -> D {
    let body: Vec<String> = msgs
        .iter()
        .map(|(a, ts, t)| format!("--- {a} @ {ts} (correspondence)\n{t}\n"))
        .collect();
    D {
        key,
        date,
        body: format!(
            "Source: ticket\nSubject: {subject}\nFrom: ymarr (requester: ymarr)\nDate: {date}\nRequester: ymarr\n\n{desc}\n\n{}\n",
            body.join("\n")
        ),
    }
}

pub(super) fn with_growth(docs: &[D], recs: &[R], n: usize) -> World {
    let (gd, gr) = growth(n);
    let mut d = docs.to_vec();
    d.extend(gd);
    let mut rs = recs.to_vec();
    rs.extend(gr);
    world(&d, &rs)
}

/// The day three days after the newest of `docs` (`YYYY-MM-DD`), a real calendar add (debt-pass3 Q4-3, AG-3: the earlier
/// `format!("{}-{:02}", month, day + 3)` wrote `2030-02-31` from day 26 of a short month).
pub(super) fn three_days_after_newest(docs: &[D]) -> String {
    let max = docs.iter().map(|d| d.date).max().unwrap();
    let part = |a: usize, b: usize| -> i64 { max[a..b].parse().unwrap() };
    let d = tks_dates::valid_date(part(0, 4), part(5, 7), part(8, 10)).unwrap();
    tks_dates::shift_days(d, 3).unwrap().to_string()
}

/// The band and closure basis of record `id` in the widest view.
pub(super) fn band_basis(w: &World, as_of: &str, id: &str) -> (String, String) {
    let mut a: Map<String, Value> =
        json!({"include_waiting": true, "include_done": true, "include_lapsed": true, "include_stale": true,
                                          "include_involved": true, "limit": 200, "max_bytes": 28000})
        .as_object()
        .cloned()
        .unwrap_or_default();
    a.insert("as_of".into(), json!(as_of));
    let v = asks_at(&w.root, as_of, &Value::Object(a));
    v["asks"]
        .as_array()
        .unwrap()
        .iter()
        // `?<quote>`: the ask read from the document itself (an unrowed question gets a derived record id)
        .find(|x| {
            id.strip_prefix('?')
                .map_or(x["rec_id"] == id, |q| x["quote"] == q)
        })
        .map_or_else(
            || {
                (
                    format!(
                        "missing among {:?}",
                        v["asks"]
                            .as_array()
                            .unwrap()
                            .iter()
                            .map(|x| (x["rec_id"].clone(), x["quote"].clone()))
                            .collect::<Vec<_>>()
                    ),
                    String::new(),
                )
            },
            |x| {
                (
                    x["band"].as_str().unwrap_or("").to_string(),
                    x["closure"]["basis"].as_str().unwrap_or("").to_string(),
                )
            },
        )
}

#[test]
pub(super) fn class_xd_cross_doc_closure_closes_ask() {
    // the pure rules
    assert_eq!(
        act_of("Will let you know as soon as I get word from them", false),
        Act::Inform
    );
    assert_eq!(
        act_of(
            "did you move the spare drives out of the rack, or was I dreaming?",
            true
        ),
        Act::Answer
    );
    assert_eq!(act_of("can you move the spare drives?", true), Act::Do);
    assert_eq!(act_of("Will get it done tonight.", false), Act::Do);
    for (w, want) in [
        ("QuillonPy", true),
        ("lumen-api", false),
        ("sign-off", false),
        ("pir_pipeline", true),
        ("ops4", true),
        ("5pm", false),
        ("8gb", false),
        ("Quillon", false),
        ("2030-01-02", false),
    ] {
        assert_eq!(code_like(w), want, "{w}");
    }
    assert!(strong_words("move QuillonCDK and QuillonPy by 5pm").contains("quillonpy"));
    for (s, want) in [
        ("Done, and deployed to prod on 2030-04-02.", true),
        ("filed the TK-48213 follow-up", true),
        (
            "Started on the QuillonPy migration, should be done tomorrow",
            false,
        ),
        ("ok the doc is submitted and now waiting on 2 sign-offs", false),
        ("all approvals received", false),
        (
            "Looking. The change has been deployed everywhere but one region",
            false,
        ),
        ("is it merged?", false),
    ] {
        assert_eq!(completes(s), want, "{s}");
    }
    let other = |w: &str| w == "Caspian";
    assert!(others_act("Caspian merged the TK-48213 fix", &other));
    assert!(!others_act("merged the TK-48213 fix", &other));
    assert!(!others_act("Caspian, I merged the TK-48213 fix", &other));
    assert!(statement("I did not, all of them still have drives in them"));
    assert!(!statement("lunch at noon?"));

    // (variant, documents, records, the ask, expected band, expected basis)
    type Case = (
        &'static str,
        Vec<D>,
        Vec<R>,
        &'static str,
        &'static str,
        &'static str,
    );
    let ask_mail = |key: &'static str, date: &'static str| {
        mail(
            key,
            date,
            "Reply by Mar 30: move the Quillon packages off the old runtime",
            &[
                (
                    YS,
                    &*format!("{date}T02:35:14Z"),
                    "Hi Brannoc,\nLeadership asks every team to move the QuillonCDK and QuillonPy packages off the old runtime by Apr 15. \
                     We filed a ticket to track your reply.",
                ),
                (ME, &*format!("{date}T08:06:29Z"), "Will get it done tonight."),
            ],
        )
    };
    let ask_recs = |key: &'static str| {
        vec![
            R {
                stated_by: Some("Marr, Ysolde"),
                ..r(
                    "m",
                    key,
                    "Brannoc must move the QuillonCDK and QuillonPy packages off the old runtime by Apr 15.",
                    "Leadership asks every team to move the QuillonCDK and QuillonPy packages off the old runtime by Apr 15.",
                )
            },
            r(
                "t",
                key,
                "Brannoc Tull answered that he would finish it the same evening.",
                "Will get it done tonight.",
            ),
        ]
    };
    let tk = |key: &'static str, date: &'static str, reply: &str| {
        ticket(
            key,
            date,
            "Quillon: 2 packages use the old runtime",
            "Our scan found the old runtime in QuillonCDK and QuillonPy. Please reply on this ticket.",
            &[("btull", &*format!("{date}T09:56:56Z"), reply)],
        )
    };
    let mut cases: Vec<Case> = Vec::new();
    // 1 the mail ask, closed by the reader's reply on the ticket that follows it (shared code-like names)
    let done_reply = "Done, and deployed to prod today.\n\nPlan: move every call in QuillonPy and QuillonCDK to the new runtime.";
    cases.push((
        "ticket reply closes mail ask",
        vec![ask_mail("m1", "2030-03-22"), tk("k1", "2030-03-22", done_reply)],
        ask_recs("m1"),
        "m",
        "done",
        "xd_done",
    ));
    // 2 the promise without an object of its own, closed by the same reply
    cases.push((
        "ticket reply closes bare promise",
        vec![ask_mail("m1", "2030-03-22"), tk("k1", "2030-03-22", done_reply)],
        ask_recs("m1"),
        "t",
        "done",
        "xd_done",
    ));
    // 3 near-miss: a progress note on the ticket
    cases.push((
        "progress note",
        vec![
            ask_mail("m1", "2030-03-22"),
            tk(
                "k1",
                "2030-03-22",
                "Started on the QuillonPy migration, should be done tomorrow.",
            ),
        ],
        ask_recs("m1"),
        "m",
        "answered",
        "",
    ));
    // 4 near-miss: the shared names, another person's act
    cases.push((
        "another person's act",
        vec![
            ask_mail("m1", "2030-03-22"),
            tk("k1", "2030-03-22", "Caspian merged the QuillonPy runtime change."),
        ],
        ask_recs("m1"),
        "m",
        "answered",
        "",
    ));
    // 5 a promise to inform, closed by the next day's DM with the same person
    let dm = |key: &'static str, date: &'static str, msgs: &[(&str, &str, &str)]| {
        chat(key, date, "DM with Ysolde Marr", "D07YSOLDE", msgs)
    };
    let inform = vec![
        dm(
            "d1",
            "2030-05-11",
            &[
                (
                    ME,
                    "01:25",
                    "Hey Ysolde, the Saltreed transfer should be in your inbox for approval.",
                ),
                (YS, "01:26", "Nothing yet but will check"),
                (
                    ME,
                    "01:27",
                    "Guess the finance approver has to sign off before. Will let you know as soon as I get word from them",
                ),
            ],
        ),
        dm(
            "d2",
            "2030-05-12",
            &[(
                ME,
                "20:04",
                "ok got the finance approval and have submitted the Saltreed transfer now, it went to you first.",
            )],
        ),
    ];
    let inform_rec = vec![r(
        "i",
        "d1",
        "Brannoc Tull will tell Ysolde Marr as soon as he gets word from the finance approver.",
        "Guess the finance approver has to sign off before. Will let you know as soon as I get word from them",
    )];
    cases.push((
        "next DM informs",
        inform.clone(),
        inform_rec.clone(),
        "i",
        "done",
        "xd_informed",
    ));
    // 6 near-miss: the next message to the same person is about something else
    let mut unrelated = inform.clone();
    unrelated[1] = dm(
        "d2",
        "2030-05-12",
        &[(
            ME,
            "20:04",
            "lunch at noon tomorrow? the Wrenfield crowd is going too",
        )],
    );
    cases.push(("next DM is unrelated", unrelated, inform_rec, "i", "undated", ""));
    // 7 a question to the reader, answered in the next day's DM
    let q = "I thought you took the spare drives out of the Ossory boxes I bought from you, was I dreaming?";
    let question = |reply: &str, between: Option<&str>| {
        let mut m2: Vec<(&str, &str, &str)> = Vec::new();
        if let Some(b) = between {
            m2.push((YS, "20:00", b));
        }
        m2.push((ME, "20:27", reply));
        vec![
            dm("d3", "2030-07-01", &[(YS, "19:30", q)]),
            dm("d4", "2030-07-02", &m2),
        ]
    };
    // the question has no record: the view reads it from the direct message (an unrowed question, a derived record id)
    let qrec: Vec<R> = Vec::new();
    let qid: &'static str = Box::leak(format!("?{q}").into_boxed_str());
    cases.push((
        "next DM answers",
        question(
            "I did not, I made sure all of them had at least something in them",
            None,
        ),
        qrec.clone(),
        qid,
        "done",
        "xd_answered",
    ));
    // 8 near-miss: an acknowledgement is no answer
    cases.push((
        "acknowledgement",
        question("no worries, have fun there", None),
        qrec.clone(),
        qid,
        "undated",
        "",
    ));
    // 9 near-miss: the asker asked something else first
    cases.push((
        "question in between",
        question(
            "No, it is the blue one",
            Some("also which cable did you use for the Brisklane switch?"),
        ),
        qrec,
        qid,
        "undated",
        "",
    ));
    // 10 one channel to another, a shared ticket id
    let ch = |key: &'static str, date: &'static str, chan: &str, id: &str, msgs: &[(&str, &str, &str)]| {
        chat(key, date, chan, id, msgs)
    };
    cases.push((
        "another channel, shared id",
        vec![
            ch(
                "c1",
                "2031-02-03",
                "#tidewell-team",
                "C01TIDE",
                &[
                    (CR, "10:00", "who takes the TK-48213 follow-up?"),
                    (
                        ME,
                        "10:05",
                        "I'll file the TK-48213 follow-up for the alarm thresholds",
                    ),
                ],
            ),
            ch(
                "c2",
                "2031-02-04",
                "#ops-review",
                "C02OPS",
                &[(ME, "15:00", "filed the TK-48213 follow-up, details in the ticket")],
            ),
        ],
        vec![r(
            "c",
            "c1",
            "Brannoc will file the TK-48213 follow-up for the alarm thresholds.",
            "I'll file the TK-48213 follow-up for the alarm thresholds",
        )],
        "c",
        "done",
        "xd_done",
    ));
    // 11 a mail ask, closed by a later mail of the reader with the same link
    let link = "https://wiki.example.com/Pennant/Design-Review";
    cases.push((
        "later mail, same link",
        vec![
            mail(
                "m3",
                "2029-11-04",
                "Design review",
                &[(
                    YS,
                    "2029-11-04T16:00:00Z",
                    &*format!("Brannoc, can you review {link} before Friday?"),
                )],
            ),
            mail(
                "m4",
                "2029-11-06",
                "Pennant notes",
                &[(
                    ME,
                    "2029-11-06T18:00:00Z",
                    &*format!("Ysolde, I reviewed {link} and left my comments inline."),
                )],
            ),
        ],
        vec![R {
            stated_by: Some("Marr, Ysolde"),
            ..r(
                "l",
                "m3",
                &format!("Brannoc is asked to review {link} before Friday."),
                &format!("Brannoc, can you review {link} before Friday?"),
            )
        }],
        "l",
        "done",
        "xd_done",
    ));
    // 12 only nouns: the act closed in another channel by its own words
    cases.push((
        "only nouns, another channel",
        vec![
            dm(
                "d5",
                "2031-04-07",
                &[
                    (
                        YS,
                        "09:00",
                        "can you send the Marrowgate Brisklane forecast to finance?",
                    ),
                    (
                        ME,
                        "09:02",
                        "will send the Marrowgate Brisklane forecast to finance this week",
                    ),
                ],
            ),
            ch(
                "c3",
                "2031-04-09",
                "#finance-requests",
                "C03FIN",
                &[(
                    ME,
                    "11:00",
                    "I sent the Marrowgate Brisklane forecast to finance this morning.",
                )],
            ),
        ],
        vec![r(
            "n",
            "d5",
            "Brannoc will send the Marrowgate Brisklane forecast to finance this week.",
            "will send the Marrowgate Brisklane forecast to finance this week",
        )],
        "n",
        "done",
        "xd_done",
    ));
    // 13 near-miss: a different item with the same person
    cases.push((
        "different item, same person",
        vec![
            dm(
                "d6",
                "2031-04-07",
                &[(ME, "09:02", "I'll send you the Tidewell budget")],
            ),
            dm("d7", "2031-04-08", &[(ME, "11:00", "sent the Pennant slides")]),
        ],
        vec![r(
            "p",
            "d6",
            "Brannoc will send Ysolde the Tidewell budget.",
            "I'll send you the Tidewell budget",
        )],
        "p",
        "undated",
        "",
    ));
    // 14 near-miss: a sibling of the same template names another thing (`zephyr-index` for `umbra-relay`)
    cases.push((
        "template sibling, another name",
        vec![
            mail(
                "m5",
                "2030-11-09",
                "Launch checklist",
                &[(
                    YS,
                    "2030-11-09T10:00:00Z",
                    "Brannoc, can you sign off on the umbra-relay launch checklist by 11/20?",
                )],
            ),
            ticket(
                "k5",
                "2030-11-23",
                "Launch readiness",
                "Checklists for the launches.",
                &[(
                    "btull",
                    "2030-11-23T15:47:00Z",
                    "Done: the zephyr-index launch checklist sign-off is taken care of.",
                )],
            ),
        ],
        vec![R {
            stated_by: Some("Marr, Ysolde"),
            ..r(
                "s",
                "m5",
                "Ysolde Marr asked Brannoc Tull to sign off on the umbra-relay launch checklist by 11/20.",
                "Brannoc, can you sign off on the umbra-relay launch checklist by 11/20?",
            )
        }],
        "s",
        "undated",
        "",
    ));
    for (name, docs, recs, id, want_band, want_basis) in &cases {
        for grow in [0usize, 30] {
            let w = with_growth(docs, recs, grow);
            // three days after the newest document (an unrowed question is read for two weeks)
            let as_of = three_days_after_newest(docs);
            let (band, basis) = band_basis(&w, &as_of, id);
            assert_eq!(
                (band.as_str(), basis.as_str()),
                (*want_band, *want_basis),
                "{name} (+{grow})"
            );
        }
    }
}

#[test]
pub(super) fn class_xd_done_not_shown_reopens_promise() {
    let dm = |key: &'static str, date: &'static str, msgs: &[(&str, &str, &str)]| {
        chat(key, date, "DM with Caspian Rook", "D08CASPIAN", msgs)
    };
    let promise = "I will be able to get the doc over to you today or tomorrow I think.";
    let rec = |status: &'static str| {
        vec![R {
            status,
            due: Some("2030-09-15"),
            ..r(
                "a",
                "d1",
                "Brannoc committed to get the doc to Caspian today or tomorrow.",
                promise,
            )
        }]
    };
    // (variant, the promise's document, later documents, stored status, expected band, expected basis)
    let first = |later: &str| {
        dm(
            "d1",
            "2030-09-14",
            &[
                (CR, "17:45", "Is there any update for me?"),
                (ME, "18:33", &*format!("Hi yes there is movement. {promise}")),
                (ME, "19:06", later),
            ],
        )
    };
    let cases: Vec<(&str, Vec<D>, &str, &str, &str)> = vec![
        (
            "a wait reported, nothing finished",
            vec![first("ok the doc is submitted and now waiting on 2 sign-offs")],
            "done",
            "due_soon",
            "done_not_shown",
        ),
        (
            "approvals received is no delivery",
            vec![
                first("ok the doc is submitted and now waiting on 2 sign-offs"),
                dm(
                    "d2",
                    "2030-09-15",
                    &[(ME, "16:33", "all approvals received. we can meet today.")],
                ),
            ],
            "done",
            "due_soon",
            "done_not_shown",
        ),
        (
            "a completion in the document",
            vec![first("ok sent you the doc, have a look")],
            "done",
            "done",
            "",
        ),
        ("no wait reported", vec![first("talk soon")], "done", "done", ""),
        (
            "stored open stays open",
            vec![first("ok the doc is submitted and now waiting on 2 sign-offs")],
            "open",
            "due_soon",
            "",
        ),
    ];
    for (name, docs, status, want_band, want_basis) in cases {
        for grow in [0usize, 30] {
            let w = with_growth(&docs, &rec(status), grow);
            let (band, basis) = band_basis(&w, "2030-09-15", "a");
            assert_eq!(
                (band.as_str(), basis.as_str()),
                (want_band, want_basis),
                "{name} (+{grow})"
            );
        }
    }
}

#[test]
fn xd_constants_compile() {
    for rx in crate::crossdoc::xd_constants() {
        rx.check().unwrap();
    }
}

/// Q4-3 (AG-3): the as-of day of the cross-document cases is a real calendar day past a month or year end.
#[test]
fn three_days_after_newest_is_a_calendar_day() {
    let d = |date: &'static str| D {
        key: "k",
        date,
        body: String::new(),
    };
    for (dates, want) in [
        (vec!["2030-02-27", "2030-01-30"], "2030-03-02"),
        (vec!["2031-12-30"], "2032-01-02"),
        (vec!["2032-02-27"], "2032-03-01"),
        (vec!["2029-04-28", "2029-04-02"], "2029-05-01"),
        (vec!["2030-03-22"], "2030-03-25"),
    ] {
        let docs: Vec<D> = dates.into_iter().map(d).collect();
        assert_eq!(three_days_after_newest(&docs), want);
    }
}
