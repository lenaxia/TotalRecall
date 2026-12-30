//! Class-level regression tests (rust-port-common "CLASS-LEVEL REGRESSION TESTS") for the thread rows (RX-12) and the stored-row
//! repairs (RX-13): generated tickets and mails (invented names, years 2029-2031), every message position, near-misses, and the
//! cross-cutting invariants every added row must keep (verbatim quote, its own message's date, nothing added when covered).
#![allow(
    clippy::format_push_string,
    clippy::too_many_lines,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss,
    clippy::needless_pass_by_value,
    clippy::similar_names,
    clippy::items_after_statements,
    clippy::many_single_char_names,
    clippy::type_complexity,
    clippy::needless_range_loop,
    clippy::assert_is_empty,
    clippy::format_collect,
    clippy::single_match_else
)] // class tests: a test fails by panicking; tables and generated text

use super::*;
use chrono::Datelike;
use serde_json::json;

/// A thread document: `kind` "ticket" (`--- login @ ts (correspondence)` separators) or "mail" (the pull tool's
/// `--- Last, First <addr> @ ts`). `msgs` = (author, day, body); the description comes first.
fn thread_doc(kind: &str, desc: &str, msgs: &[(&str, &str, String)]) -> String {
    let mut t = match kind {
        "ticket" => format!(
            "Source: ticket\nSubject: Feed lag on the Corvid importer\nDate: {}\n\n{desc}\n\n",
            msgs.last().map_or("", |m| m.1)
        ),
        _ => format!("Subject: RE: Halvard cutover\n\n{desc}\n\n"),
    };
    for (i, (author, day, body)) in msgs.iter().enumerate() {
        let hdr = match kind {
            "ticket" => format!("--- {author} @ {day}T{:02}:15:00Z (correspondence)", 8 + i),
            _ => {
                let mut p = author.split(' ');
                let first = p.next().unwrap_or("");
                let last = p.next().unwrap_or("x");
                format!(
                    "--- {last}, {first} <{}@example.net> @ {day}T{:02}:15:00Z",
                    first.to_lowercase(),
                    8 + i
                )
            }
        };
        t.push_str(&format!("{hdr}\n{body}\n\n"));
    }
    t
}

fn meta(date: &str) -> Value {
    json!({"date": date, "type": "TICKET"})
}

fn added<'a>(a: &'a Analysis, rule: &str) -> Vec<&'a Value> {
    a.fixes
        .iter()
        .filter(|f| f["kind"] == "add" && f["rule"] == rule)
        .map(|f| &f["record"])
        .collect()
}

/// The invariant every thread row keeps, whatever rule added it: its quote is text of the document, verbatim; it is marked as a
/// thread row; and its `stated_at` is a real day.
fn check_rows(doc: &str, a: &Analysis) {
    for f in a.fixes.iter().filter(|f| f["kind"] == "add") {
        let r = &f["record"];
        let q = r["quote"].as_str().unwrap_or_default();
        assert!(
            !q.is_empty() && doc.contains(q),
            "{}: quote not in the document: {q:?}",
            f["rule"]
        );
        assert!(
            r["sources"][0]
                .as_str()
                .is_some_and(|s| s.starts_with(SOURCE_PREFIX)),
            "{r}"
        );
        if let Some(at) = r["stated_at"].as_str() {
            assert!(NaiveDate::parse_from_str(at, "%Y-%m-%d").is_ok(), "{r}");
        }
    }
}

const PEOPLE: [&str; 6] = [
    "Ivo Brandt",
    "Ansa Pell",
    "Quella Marsh",
    "Bram Oyelaran",
    "Nell Fisk",
    "Petra Ilse",
];

fn login(p: &str) -> String {
    p.split(' ').next().unwrap_or(p).to_lowercase()
}

/// RX-12 `target`: a person's message that writes a planned-date label and a year-less day gives one planned milestone per distinct
/// day, owned by its author, dated by that message, its year resolved forward from the message; any label, ticket or mail, any
/// position in the thread, across the year end.
#[test]
fn class_ticket_thread_target_comments_are_dated_milestones() {
    let labels = [
        "ECD",
        "ETA",
        "ETC",
        "Target date",
        "New due date",
        "go-live date",
        "Launch date",
        "expected completion date",
    ];
    let forms: [(&str, u32, u32); 4] = [
        ("1/6", 1, 6),
        ("Jan 6", 1, 6),
        ("12/22", 12, 22),
        ("22 Dec", 12, 22),
    ];
    let mut n = 0;
    for kind in ["ticket", "mail"] {
        for (li, label) in labels.iter().enumerate() {
            for pos in 0..3 {
                let (form, m, d) = forms[(li + pos) % forms.len()];
                let year = 2029 + i32::try_from((li + pos) % 3).unwrap();
                let author = PEOPLE[(li + pos) % PEOPLE.len()];
                let wday = NaiveDate::from_ymd_opt(year, 12, 18).unwrap();
                let mut msgs: Vec<(String, String, String)> = vec![
                    (
                        login(PEOPLE[5]),
                        format!("{year}-12-02"),
                        "Seeing lag again on the importer.".into(),
                    ),
                    (
                        login(PEOPLE[4]),
                        format!("{year}-12-09"),
                        "Collecting logs from the last run.".into(),
                    ),
                    (
                        login(PEOPLE[3]),
                        format!("{year}-12-15"),
                        "Thanks, following along.".into(),
                    ),
                ];
                let body = format!("We are rolling out the batching fix. {label}: {form}");
                msgs.insert(
                    pos,
                    (
                        if kind == "ticket" {
                            login(author)
                        } else {
                            author.to_string()
                        },
                        wday.to_string(),
                        body.clone(),
                    ),
                );
                let ms: Vec<(&str, &str, String)> = msgs
                    .iter()
                    .map(|(a, d, b)| (a.as_str(), d.as_str(), b.clone()))
                    .collect();
                let doc = thread_doc(kind, "The importer lags by hours.", &ms);
                let a = analyse(&doc, &meta(&format!("{year}-12-20")), &[]);
                check_rows(&doc, &a);
                let r = added(&a, "target");
                assert_eq!(r.len(), 1, "{kind} {label} pos {pos}: {r:?}\n{doc}");
                let want = if m == 12 {
                    NaiveDate::from_ymd_opt(year, 12, d)
                } else {
                    NaiveDate::from_ymd_opt(year + 1, m, d)
                };
                assert_eq!(
                    r[0]["due"],
                    json!(want.unwrap().to_string()),
                    "{kind} {label} {form}"
                );
                assert_eq!(r[0]["status"], "planned");
                assert_eq!(r[0]["stated_at"], json!(wday.to_string()));
                assert!(
                    r[0]["owner"]
                        .as_str()
                        .is_some_and(|o| o.to_lowercase().contains(&login(author))),
                    "{}",
                    r[0]
                );
                n += 1;
            }
        }
    }
    assert_eq!(n, 48);
}

/// RX-12 `target` near-misses: a target that is said to have passed or been missed, a label with no day, an unknown day, a day
/// not right after the label, and a document with no messages (meeting notes) give no target row.
#[test]
fn class_ticket_thread_target_near_misses_add_nothing() {
    for year in [2029, 2030, 2031] {
        for kind in ["ticket", "mail"] {
            for body in [
                "The ECD of 12/22 has passed and nothing shipped.",
                "We missed the ETA of 12/22 again.",
                "ETA unknown until the vendor replies.",
                "ECD TBD, blocked on review.",
                "The target is to finish before 12/22.",
                "Target audience: 12 teams across the org.",
            ] {
                let day = format!("{year}-12-23");
                let doc = thread_doc(
                    kind,
                    "Importer lag.",
                    &[("quella", &day, body.to_string()), ("ivo", &day, "ok".into())],
                );
                let a = analyse(&doc, &meta(&day), &[]);
                check_rows(&doc, &a);
                assert!(
                    added(&a, "target").is_empty(),
                    "{kind}: {body:?} gave {:?}",
                    added(&a, "target")
                );
            }
        }
        let notes = format!(
            "Tamsin sync {year}-12-20\nAttendees: Ivo Brandt\n\nDiscussion\nECD 12/22 for the batching fix.\n"
        );
        assert!(added(&analyse(&notes, &meta(&format!("{year}-12-20")), &[]), "target").is_empty());
    }
}

/// RX-12 `target` bound and slip history: ten distinct target days in one thread give at most six milestones, the newest stated
/// first; the same day restated later is one row.
#[test]
fn class_ticket_thread_target_slips_are_bounded() {
    let mut msgs = Vec::new();
    for i in 0..10u32 {
        msgs.push((
            "zelpra".to_string(),
            format!("2030-0{}-0{}", 1 + i / 5, 1 + i % 5),
            format!("Pushed again. ECD {}/{}", 3 + i / 5, 10 + i),
        ));
    }
    msgs.push((
        "zelpra".to_string(),
        "2030-02-09".into(),
        "Still on track, ECD 4/18".into(),
    ));
    let ms: Vec<(&str, &str, String)> = msgs
        .iter()
        .map(|(a, d, b)| (a.as_str(), d.as_str(), b.clone()))
        .collect();
    let doc = thread_doc("ticket", "Batching fix.", &ms);
    let a = analyse(&doc, &meta("2030-02-10"), &[]);
    check_rows(&doc, &a);
    let r = added(&a, "target");
    assert_eq!(r.len(), 6, "{r:?}");
    let stated: Vec<&str> = r.iter().map(|x| x["stated_at"].as_str().unwrap()).collect();
    let mut sorted = stated.clone();
    sorted.sort_unstable_by(|x, y| y.cmp(x));
    assert_eq!(stated, sorted, "newest stated first");
}

/// RX-12 `status_count`: a banner `<N> <state> <noun>` with a date (in the description or a message) is a dated status row: open
/// for a positive count of an open state, done for zero or a closed state; per (state, noun) the newest of each distinct count.
#[test]
fn class_ticket_thread_status_banners_are_dated_status_rows() {
    let nouns = ["findings", "tickets", "approvals", "alarms", "issues", "tasks"];
    let states = [
        ("open", "open"),
        ("unresolved", "open"),
        ("pending", "open"),
        ("resolved", "done"),
        ("closed", "done"),
        ("outstanding", "open"),
    ];
    let mut n = 0;
    for (i, noun) in nouns.iter().enumerate() {
        for (j, (state, want)) in states.iter().enumerate() {
            let year = 2029 + i32::try_from((i + j) % 3).unwrap();
            let day = NaiveDate::from_ymd_opt(
                year,
                3 + u32::try_from(j).unwrap(),
                10 + u32::try_from(i).unwrap(),
            )
            .unwrap();
            let count = (i + j) % 4 + 1;
            let banner = match (i + j) % 3 {
                0 => format!(
                    "**This ticket is associated with {count} {state} {noun} as of {}.**",
                    day.format("%-d %b %Y")
                ),
                1 => format!(
                    "As of {}/{}/{}, there are {count} {state} {noun}.",
                    day.month(),
                    day.day(),
                    day.year()
                ),
                _ => format!("Status: {count} {state} {noun} on {day}."),
            };
            let later = (day + Duration::days(3)).to_string();
            let on = day.to_string();
            for in_desc in [true, false] {
                let (desc, msgs) = if in_desc {
                    (
                        banner.clone(),
                        vec![("ivo", later.as_str(), "Looking.".to_string())],
                    )
                } else {
                    (
                        "Importer lag.".to_string(),
                        vec![
                            ("bot", on.as_str(), banner.clone()),
                            ("ivo", later.as_str(), "Looking.".into()),
                        ],
                    )
                };
                let doc = thread_doc("ticket", &desc, &msgs);
                let a = analyse(&doc, &meta(&later), &[]);
                check_rows(&doc, &a);
                let r = added(&a, "status_count");
                assert_eq!(r.len(), 1, "{banner:?} desc={in_desc}: {r:?}");
                assert_eq!(r[0]["status"], json!(want), "{banner:?}");
                assert_eq!(r[0]["stated_at"], json!(day.to_string()), "{banner:?}");
                n += 1;
            }
        }
    }
    assert_eq!(n, 72);
    // a zero count is done whatever the state
    let doc = thread_doc(
        "ticket",
        "x",
        &[
            (
                "bot",
                "2030-05-02",
                "There are no open findings as of 2030-05-02.".into(),
            ),
            ("ivo", "2030-05-03", "ok".into()),
        ],
    );
    assert_eq!(
        added(&analyse(&doc, &meta("2030-05-03"), &[]), "status_count")[0]["status"],
        "done"
    );
}

/// RX-12 `status_count` near-misses: a duration (`3 open days`, `2 pending weeks`), a count with no state word, a state with no
/// count, a version number: no status row.
#[test]
fn class_ticket_thread_status_near_misses_add_nothing() {
    for body in [
        "The ticket sat for 3 open days before triage.",
        "We spent 2 pending weeks on approvals.",
        "There are 4 findings in the report as of 2030-05-02.",
        "Several open findings remain as of 2030-05-02.",
        "Version 2 open beta ships 2030-05-02.",
        "It took 5 active hours as of 2030-05-02.",
    ] {
        let doc = thread_doc(
            "ticket",
            "x",
            &[
                ("ivo", "2030-05-02", body.to_string()),
                ("ansa", "2030-05-03", "ok".into()),
            ],
        );
        let a = analyse(&doc, &meta("2030-05-03"), &[]);
        check_rows(&doc, &a);
        assert!(
            added(&a, "status_count").is_empty(),
            "{body:?}: {:?}",
            added(&a, "status_count")
        );
    }
}

/// RX-12 `notice`: of many SLA notices in a ticket only the newest is a row (the ticket's SLA state), dated by its message; field
/// changes give at most three; notices are found in every wording of a breach.
#[test]
fn class_ticket_thread_sla_notices_keep_the_newest() {
    let wordings = [
        "Team Queue [corvid-team](https://example.invalid/g) failed the Initial Reply SLA.",
        "This ticket breached the Resolution SLA.",
        "The team missed the Response SLA for this item.",
        "SLA breached: Owner Update.",
        "Team queue violated the Update SLA.",
        "SLA at risk for the current assignee.",
    ];
    for k in 0..wordings.len() {
        let mut msgs = Vec::new();
        for (i, w) in wordings.iter().cycle().skip(k).take(4).enumerate() {
            msgs.push(("bot".to_string(), format!("2031-02-1{i}"), (*w).to_string()));
            msgs.push((
                "ivo".to_string(),
                format!("2031-02-1{i}"),
                "Looking into it.".to_string(),
            ));
        }
        let ms: Vec<(&str, &str, String)> = msgs
            .iter()
            .map(|(a, d, b)| (a.as_str(), d.as_str(), b.clone()))
            .collect();
        let doc = thread_doc("ticket", "x", &ms);
        let a = analyse(&doc, &meta("2031-02-14"), &[]);
        check_rows(&doc, &a);
        let sla: Vec<_> = added(&a, "notice")
            .into_iter()
            .filter(|r| r["quote"].as_str().unwrap().contains("SLA"))
            .collect();
        assert_eq!(sla.len(), 1, "{sla:?}");
        assert_eq!(sla[0]["stated_at"], "2031-02-13");
    }
    let mut msgs = Vec::new();
    for i in 0..8 {
        msgs.push((
            "bot".to_string(),
            format!("2029-07-1{i}"),
            format!("Priority changed from {} to {}.", i % 4 + 1, (i + 1) % 4 + 1),
        ));
    }
    let ms: Vec<(&str, &str, String)> = msgs
        .iter()
        .map(|(a, d, b)| (a.as_str(), d.as_str(), b.clone()))
        .collect();
    let doc = thread_doc("ticket", "x", &ms);
    let a = analyse(&doc, &meta("2029-07-20"), &[]);
    assert!(added(&a, "notice").len() <= 3, "{:?}", added(&a, "notice"));
    // a sentence that only talks about SLAs is no notice
    let doc = thread_doc(
        "ticket",
        "x",
        &[(
            "ivo",
            "2029-07-01",
            "Groups can configure SLAs in the portal. Our SLA is 4 hours.".into(),
        )],
    );
    assert!(added(&analyse(&doc, &meta("2029-07-02"), &[]), "notice").is_empty());
}

/// RX-12 `table_row`: a small markdown table (2-6 data rows, 3+ cells, a cell of words) written by a person or in the description
/// gives one row per table row; a longer table, a table of ids and numbers, or a table in a system message is a data listing.
#[test]
fn class_ticket_thread_small_tables_become_rows() {
    let header = "| Step | Owner | Status |\n|---|---|---|\n";
    let row = |i: usize| {
        format!(
            "| Rotate the {} keys | {} | in review |\n",
            ["staging", "canary", "prod", "edge", "batch", "backup", "audit"][i % 7],
            PEOPLE[i % 6]
        )
    };
    for n in 2..=8 {
        let table: String = header.to_string() + &(0..n).map(row).collect::<String>();
        for (where_, kind) in [("desc", "ticket"), ("msg", "ticket"), ("msg", "mail")] {
            let (desc, msgs) = if where_ == "desc" {
                (
                    table.clone(),
                    vec![("Ivo Brandt", "2030-04-02", "Thanks.".to_string())],
                )
            } else {
                (
                    "Rotation plan.".to_string(),
                    vec![("Ivo Brandt", "2030-04-02", format!("Plan below:\n\n{table}"))],
                )
            };
            let doc = thread_doc(kind, &desc, &msgs);
            let a = analyse(&doc, &meta("2030-04-03"), &[]);
            check_rows(&doc, &a);
            let got = added(&a, "table_row").len();
            if n <= 6 {
                assert_eq!(got, n, "{n} rows in {where_} of a {kind}");
            } else {
                assert_eq!(got, 0, "{n} rows is a data listing");
            }
        }
    }
    let ids = "| Id | Count | Size |\n|---|---|---|\n| 1182 | 54 | 3 |\n| 1183 | 12 | 9 |\n";
    let doc = thread_doc("ticket", ids, &[("ivo", "2030-04-02", "ok".into())]);
    assert!(added(&analyse(&doc, &meta("2030-04-03"), &[]), "table_row").is_empty());
}

/// RX-12 `correction`: a later message by ANOTHER author that restates an amount or count written earlier with a correcting word is
/// a correction row of that author and day; the same author, no correcting word, or no earlier amount is not.
#[test]
fn class_ticket_thread_corrections_by_a_later_author() {
    let amounts = [
        "$250",
        "40 hosts",
        "12%",
        "300 users",
        "8 accounts",
        "1,500 requests",
    ];
    let cues = [
        "only",
        "actually",
        "in fact",
        "a typo",
        "the console pre-fill",
        "wrong",
    ];
    for (i, amt) in amounts.iter().enumerate() {
        let cue = cues[i];
        let first = format!("The request needs {amt} per month.");
        let fix = format!("Checked: {amt} is {cue}, the real need is lower.");
        for (author2, want) in [("bram", 1), ("quella", 0)] {
            let doc = thread_doc(
                "ticket",
                "Quota request.",
                &[
                    ("quella", "2029-10-01", first.clone()),
                    (author2, "2029-10-04", fix.clone()),
                ],
            );
            let a = analyse(&doc, &meta("2029-10-05"), &[]);
            check_rows(&doc, &a);
            let r = added(&a, "correction");
            assert_eq!(r.len(), want, "{amt} / {cue} by {author2}: {r:?}");
            if want == 1 {
                assert_eq!(r[0]["stated_at"], "2029-10-04");
                assert!(
                    r[0]["text"]
                        .as_str()
                        .unwrap()
                        .starts_with("Correction (bram, 2029-10-04)"),
                    "{}",
                    r[0]
                );
            }
        }
        let plain = format!("Confirmed {amt} for next month.");
        let doc = thread_doc(
            "ticket",
            "Quota request.",
            &[
                ("quella", "2029-10-01", first.clone()),
                ("bram", "2029-10-04", plain),
            ],
        );
        assert!(
            added(&analyse(&doc, &meta("2029-10-05"), &[]), "correction").is_empty(),
            "{amt}: no correcting word"
        );
    }
}

/// RX-12 `action_item`: an owner list under an Action items / Next steps / Follow-ups / To-dos heading (owner lines, `Name | when`,
/// or `Name: action`) gives one open action per item owned by its owner line (`TBD` owns nothing); a paragraph under such a heading,
/// or a single owner line, is no list.
#[test]
fn class_action_item_owner_lists_give_owned_actions() {
    let headings = [
        "Action Items",
        "Next steps",
        "Follow-ups",
        "To-dos",
        "Action items:",
        "Next Steps",
    ];
    let tasks = [
        "Draft the rollout plan for the importer",
        "Review the storage budget numbers",
        "Book the vendor review session",
    ];
    for (h, heading) in headings.iter().enumerate() {
        let owners = [PEOPLE[h % 6], PEOPLE[(h + 1) % 6], PEOPLE[(h + 2) % 6]];
        let layouts = [
            owners
                .iter()
                .zip(tasks)
                .map(|(o, t)| format!("{o}\n{t}\n"))
                .collect::<String>(),
            owners
                .iter()
                .zip(tasks)
                .map(|(o, t)| format!("- {o}: {t}\n"))
                .collect::<String>(),
            owners
                .iter()
                .zip(tasks)
                .map(|(o, t)| format!("{o} | This week\n{t}\n"))
                .collect::<String>(),
        ];
        for (l, list) in layouts.iter().enumerate() {
            let doc = format!(
                "Subject: Tamsin sync\n\nSummary of the call.\n{heading}\n\n{list}Decisions\n\nKeep the plan.\n"
            );
            let a = analyse(&doc, &meta("2031-05-01"), &[]);
            check_rows(&doc, &a);
            let r = added(&a, "action_item");
            assert_eq!(r.len(), 3, "{heading} layout {l}: {r:?}\n{doc}");
            for (x, o) in r.iter().zip(owners) {
                assert_eq!(x["owner"], json!(o), "{heading} layout {l}");
                assert_eq!(x["status"], "open");
            }
        }
    }
    for doc in [
        "Subject: hi\n\nNext steps\nThank you for your continued work on the goal.\nWe will share more soon.\nBest,\nNell\n",
        "Subject: hi\n\nAction items\nNell Fisk\nDraft the rollout plan for the importer\n",
        "Subject: hi\n\nDiscussion\nIvo Brandt\nDraft the rollout plan for the importer\nAnsa Pell\nReview the storage budget numbers\n",
    ] {
        assert!(
            added(&analyse(doc, &meta("2031-05-01"), &[]), "action_item").is_empty(),
            "{doc}"
        );
    }
    let tbd = "Subject: s\n\nAction items\nTBD | Within 2 days\nLocate the governing page\nNell Fisk\nShare the governing page\n";
    let r = added_owned(tbd);
    assert_eq!(r, vec![None, Some("Nell Fisk".to_string())]);
}

fn added_owned(doc: &str) -> Vec<Option<String>> {
    added(&analyse(doc, &meta("2031-05-01"), &[]), "action_item")
        .iter()
        .map(|x| x["owner"].as_str().map(str::to_string))
        .collect()
}

/// RX-12 coverage: a thread row is added only when no extracted record already quotes most of its text; the same generated
/// threads, each rule, with the covering record worded three ways.
#[test]
fn class_thread_rows_are_added_only_when_not_covered() {
    let body = "We are rolling out the batching fix. ECD 4/18";
    let banner = "There are 3 open findings as of 2030-04-02.";
    for kind in ["ticket", "mail"] {
        let doc = thread_doc(
            kind,
            banner,
            &[
                ("Ivo Brandt", "2030-04-02", body.into()),
                ("Ansa Pell", "2030-04-03", "ok".into()),
            ],
        );
        let a = analyse(&doc, &meta("2030-04-04"), &[]);
        assert_eq!(
            (added(&a, "target").len(), added(&a, "status_count").len()),
            (1, 1),
            "{kind}"
        );
        for (t, b) in [
            (body, banner),
            (
                "rolling out the batching fix ECD 4/18",
                "3 open findings as of 2030-04-02",
            ),
            (
                "We are rolling out the batching fix, ECD 4/18.",
                "There are 3 open findings as of 2030-04-02",
            ),
        ] {
            let recs = vec![
                json!({"kind": "milestone", "text": "Ivo: batching fix ECD", "status": "planned", "quote": t}),
                json!({"kind": "event", "text": "open findings", "status": "open", "quote": b}),
            ];
            let a = analyse(&doc, &meta("2030-04-04"), &recs);
            assert!(
                added(&a, "target").is_empty() && added(&a, "status_count").is_empty(),
                "{kind}: covered by {t:?} / {b:?}: {:?}",
                a.fixes
            );
        }
        // a record about something else covers nothing
        let other = vec![
            json!({"kind": "action", "text": "x", "status": "open", "quote": "Collect the logs from the storage tier"}),
        ];
        assert_eq!(
            added(&analyse(&doc, &meta("2030-04-04"), &other), "target").len(),
            1
        );
    }
}

/// RX-13 (a): a `done` row whose quote only states a condition for later (once / when / if / until / for when, a present or future
/// main clause, no completed verb) is hedged; a completed sentence with the same cue words is not; decisions and risks never are.
#[test]
fn class_a_condition_for_later_is_not_done() {
    let later = [
        "This will be closed once the fix ships",
        "The ticket will get resolved when the vendor patch lands",
        "It is ready if the load comes back",
        "We keep it open until the next release ships",
        "we are all set for when the traffic is increased again",
        "The migration will be done once the backfill lands",
        "The rollout will be completed once the vendor patch ships",
        "seems like we are good to go here whne then load is raised again",
    ];
    let completed = [
        "We fixed it once the config was changed",
        "Resolved the issue when the cache was flushed",
        "The rollout completed when traffic returned",
        "Deployed to all regions",
        "It was closed until the audit reopened it",
        "The backfill finished when the window opened",
    ];
    for (i, q) in later.iter().enumerate() {
        for text in [
            "The team found it resolved",
            "Done",
            &format!("{} closed the item", PEOPLE[i % 6]),
        ] {
            assert!(conditional_cue(q, text).is_some(), "{q:?} / {text:?}");
            for kind in ["action", "event", "milestone"] {
                let rec = json!({"kind": kind, "text": text, "status": "done", "quote": q});
                assert!(
                    matches!(repair("x", &rec, None, false), Some(Repair::Conditional(_))),
                    "{kind}: {q:?}"
                );
            }
            for kind in ["decision", "risk"] {
                let rec = json!({"kind": kind, "text": text, "status": "done", "quote": q});
                assert_eq!(repair("x", &rec, None, false), None, "{kind}: {q:?}");
            }
        }
    }
    for q in completed {
        assert!(
            conditional_cue(q, "The team found it resolved").is_none(),
            "{q:?}"
        );
    }
}

/// RX-13 (b): an owner text that is a role the workspace configures for the reader (one qualifier allowed, singular) becomes the
/// reader when the document names the reader and gives that role to nobody else; a role another named person holds, a plural, an
/// unconfigured role or a role with a unit does not.
#[test]
fn class_a_role_the_reader_holds_becomes_the_reader() {
    let names = |s: &str| matches!(s.to_lowercase().as_str(), "nell" | "nell fisk" | "nfisk");
    let mentioned = |t: &str| t.contains("Nell");
    let r = Reader {
        names: &names,
        mentioned_in: &mentioned,
        roles: vec!["manager".into(), "team lead".into(), "on-call".into()],
        display: "Nell Fisk".into(),
    };
    let rec =
        |owner: &str| json!({"kind": "action", "text": "x", "status": "open", "quote": "y", "owner": owner});
    let docs = [
        "Subject: check-in\n\nNell is covering while the regular lead is out.\n",
        "Tamsin sync\nAttendees: Nell Fisk, Ivo Brandt\n\nNell agreed to help.\n",
        "--- ivo @ 2030-02-02T10:00:00Z (correspondence)\nThanks Nell for picking this up.\n",
    ];
    for doc in docs {
        for (owner, role, q) in [
            ("interim manager", "manager", Some("interim")),
            ("the acting manager", "manager", Some("acting")),
            ("manager", "manager", None),
            ("current team lead", "team lead", Some("current")),
            ("on-call", "on-call", None),
            ("new manager", "manager", Some("new")),
        ] {
            assert_eq!(
                repair(doc, &rec(owner), Some(&r), true),
                Some(Repair::ReaderRole(role.into(), q.map(str::to_string))),
                "{owner:?} in {doc:?}"
            );
        }
        for owner in [
            "managers",
            "team leads",
            "engineering lead",
            "Nell",
            "Ivo Brandt",
            "the vendor",
        ] {
            assert_eq!(repair(doc, &rec(owner), Some(&r), true), None, "{owner:?}");
        }
        assert_eq!(
            repair(doc, &rec("interim manager"), Some(&r), false),
            None,
            "the document does not name the reader"
        );
    }
    for held in [
        "Subject: x\n\nIvo Brandt (the interim manager) set up the call. Nell joined.\n",
        "Subject: x\n\nIvo Brandt, our interim manager, set up the call. Nell joined.\n",
        "Subject: x\n\nIvo Brandt is the interim manager. Nell joined.\n",
    ] {
        assert_eq!(
            repair(held, &rec("interim manager"), Some(&r), true),
            None,
            "another person holds the role: {held:?}"
        );
    }
}

/// A chat thread as the Slack pull writes it: a header, then `--- Last, First <login@host> @ ts` blocks, oldest first.
fn chat_doc(channel: &str, msgs: &[(&str, &str, String)]) -> String {
    let day = msgs.last().map_or("", |m| m.1);
    let mut t = format!("Source: slack\nSubject: {channel}: thread\nDate: {day}\nChannel: {channel}\n\n");
    for (i, (author, day, body)) in msgs.iter().enumerate() {
        let mut p = author.split(' ');
        let first = p.next().unwrap_or("");
        let last = p.next().unwrap_or("x");
        t.push_str(&format!(
            "--- {last}, {first} <{}@example.net> @ {day}T{:02}:15:00-08:00\n{body}\n\n",
            first.to_lowercase(),
            8 + i
        ));
    }
    t
}

/// One of the three thread layouts the pulls write (ticket, mail, chat), for the RT tests.
fn any_doc(layout: usize, msgs: &[(&str, &str, String)]) -> String {
    match layout % 3 {
        0 => chat_doc("#corvid-ops", msgs),
        1 => thread_doc("mail", "Notes on the rota.", msgs),
        _ => thread_doc("ticket", "Notes on the rota.", msgs),
    }
}

/// RT-3 `class_thread_approvals_are_dated_by_their_message`: when two people or more approve in separate short replies to a request
/// for review, every approval gets an event dated by its own message, unless a record stated on that day already quotes it (a
/// record that merged two approvals under the first day covers only that day). Six approval wordings, chat / mail / ticket, two or
/// three approvers, the merged record present or not. Near-misses: one approval only, approvals with no request before them, the
/// same person twice, a long reply that starts like an approval but goes on (21 words or more).
#[test]
fn class_thread_approvals_are_dated_by_their_message() {
    let words = [
        "lgtm",
        "Works for me",
        "Approved.",
        "+1 from me",
        "ship it",
        "No objections from me",
    ];
    let req =
        "Please review the Halyard rota for the spring break and flag anything that looks wrong.".to_string();
    for v in 0..6 {
        for n in [2usize, 3] {
            for merged in [false, true] {
                let mut msgs = vec![("Ivo Brandt", "2030-12-14", req.clone())];
                let days = ["2030-12-15", "2030-12-16", "2030-12-18"];
                for k in 0..n {
                    msgs.push((PEOPLE[1 + k], days[k], words[(v + k) % 6].to_string()));
                }
                let doc = any_doc(v, &msgs);
                // the extraction's merged record: every approver under the first approval's day
                let recs = if merged {
                    vec![
                        json!({"kind": "decision", "status": "done", "quote": words[v % 6], "stated_at": days[0],
                                "text": "Everyone approved the Halyard rota."}),
                    ]
                } else {
                    Vec::new()
                };
                let a = analyse(&doc, &meta("2030-12-19"), &recs);
                check_rows(&doc, &a);
                let r = added(&a, "approval");
                let want = if merged { n - 1 } else { n };
                assert_eq!(r.len(), want, "v{v} n{n} merged {merged}: {r:?}");
                for x in &r {
                    let at = x["stated_at"].as_str().unwrap();
                    assert!(days[..n].contains(&at), "{x}");
                    assert!(x["text"].as_str().unwrap().starts_with("Approval ("), "{x}");
                    if merged {
                        assert_ne!(at, days[0], "the merged record covers the first day: {x}");
                    }
                }
            }
        }
        // near-misses
        let one = any_doc(
            v,
            &[
                ("Ivo Brandt", "2030-12-14", req.clone()),
                (PEOPLE[1], "2030-12-15", words[v].to_string()),
            ],
        );
        assert!(
            added(&analyse(&one, &meta("2030-12-19"), &[]), "approval").is_empty(),
            "v{v}: one approval"
        );
        let unasked = any_doc(
            v,
            &[
                (
                    "Ivo Brandt",
                    "2030-12-14",
                    "The Halyard rota for the winter break is attached.".to_string(),
                ),
                (PEOPLE[1], "2030-12-15", words[v].to_string()),
                (PEOPLE[2], "2030-12-16", words[(v + 1) % 6].to_string()),
            ],
        );
        assert!(
            added(&analyse(&unasked, &meta("2030-12-19"), &[]), "approval").is_empty(),
            "v{v}: no request"
        );
        let twice = any_doc(
            v,
            &[
                ("Ivo Brandt", "2030-12-14", req.clone()),
                (PEOPLE[1], "2030-12-15", words[v].to_string()),
                (PEOPLE[1], "2030-12-16", words[(v + 1) % 6].to_string()),
            ],
        );
        assert!(
            added(&analyse(&twice, &meta("2030-12-19"), &[]), "approval").is_empty(),
            "v{v}: one person twice"
        );
        let long = format!(
            "{} but the second week still has two gaps on the night shift that we need to fill before we can publish it",
            words[v]
        );
        let longd = any_doc(
            v,
            &[
                ("Ivo Brandt", "2030-12-14", req.clone()),
                (PEOPLE[1], "2030-12-15", long.clone()),
                (PEOPLE[2], "2030-12-16", long),
            ],
        );
        assert!(
            added(&analyse(&longd, &meta("2030-12-19"), &[]), "approval").is_empty(),
            "v{v}: a long reply is no approval"
        );
    }
}

/// RT-1 `class_thread_correction_disputes_an_earlier_claim`: a later message of another person that corrects an earlier statement
/// (`Actually, ...`, `Correction: ...`, `X has nothing to do with Y`, `that is not right`, `To clarify, ...`, `No, ...`) and shares
/// three content words with it gets a `dispute` event dated by its message, with the claim in its provenance; also a reply that
/// quotes the claim with `>` and corrects it below. Chat / mail / ticket. Near-misses: the claim's own author, two shared words, a
/// condition (`if this is incorrect`), `actually` inside a sentence, a record that already quotes the correction.
#[test]
fn class_thread_correction_disputes_an_earlier_claim() {
    let claim = "The Larch export retention window is 48 hours and no refresh SLA is published.";
    let fixes = [
        "Actually, the Larch export retention window is 72 hours in every region.",
        "Correction: a refresh SLA is published for the Larch export, at least once a day.",
        "The 48 hours retention window has nothing to do with the Larch export SLA.",
        "That is not right, the Larch retention window changed to 24 hours.",
        "To clarify, the Larch export refresh SLA is published in the public guide.",
        "No, the Larch export window is not 48 hours since the last change.",
    ];
    for (v, fix) in fixes.iter().enumerate() {
        let doc = any_doc(
            v,
            &[
                ("Ivo Brandt", "2031-02-02", claim.to_string()),
                ("Ansa Pell", "2031-02-03", (*fix).to_string()),
            ],
        );
        let a = analyse(&doc, &meta("2031-02-04"), &[]);
        check_rows(&doc, &a);
        let r: Vec<&Value> = a.fixes.iter().filter(|f| f["rule"] == "dispute").collect();
        assert_eq!(r.len(), 1, "v{v}: {:?}", a.fixes);
        assert_eq!(r[0]["record"]["stated_at"], "2031-02-03", "v{v}");
        assert!(
            r[0]["basis"]["corrects"]
                .as_str()
                .unwrap()
                .contains("retention window"),
            "v{v}"
        );
        // the quoted-claim reply: `> claim` then the correction in the same message
        let quoted = any_doc(v, &[("Ansa Pell", "2031-02-03", format!("> {claim}\n{fix}"))]);
        assert_eq!(
            added(&analyse(&quoted, &meta("2031-02-04"), &[]), "dispute").len(),
            1,
            "v{v}: quoted claim"
        );
        // near-misses
        let own = any_doc(
            v,
            &[
                ("Ivo Brandt", "2031-02-02", claim.to_string()),
                ("Ivo Brandt", "2031-02-03", (*fix).to_string()),
            ],
        );
        assert!(
            added(&analyse(&own, &meta("2031-02-04"), &[]), "dispute").is_empty(),
            "v{v}: own author"
        );
        let covered = vec![json!({"kind": "event", "status": "done", "quote": fix, "text": fix})];
        assert!(
            added(&analyse(&doc, &meta("2031-02-04"), &covered), "dispute").is_empty(),
            "v{v}: covered"
        );
    }
    let near = [
        "Actually, the Pellow team is out today.",
        "If this is incorrect, the Larch export retention window needs a ticket.",
        "The Larch export retention window actually held at 48 hours.",
    ];
    for (v, n) in near.iter().enumerate() {
        let doc = any_doc(
            v,
            &[
                ("Ivo Brandt", "2031-02-02", claim.to_string()),
                ("Ansa Pell", "2031-02-03", (*n).to_string()),
            ],
        );
        assert!(
            added(&analyse(&doc, &meta("2031-02-04"), &[]), "dispute").is_empty(),
            "near-miss {n}"
        );
    }
}

/// RT-2 `class_thread_blocker_lifted_by_a_later_message`: a `blocked` record (or an open `blocker`) whose blocker a later message
/// reports lifted (`is unblocked`, `is now fixed`, `no longer blocked`, `works now`, `has been resolved`, `it's fixed`) with three
/// shared content words gets the repair: a `blocker` becomes `done`, another kind `open`. Chat / mail / ticket. Near-misses: a wait or
/// a future (`not fixed yet`, `will be unblocked once`, `should be fixed`), an earlier message, two shared words, the lift quoted
/// from elsewhere (`> ...`).
#[test]
fn class_thread_blocker_lifted_by_a_later_message() {
    let blocker = "The Quarry gamma deploy is blocked by the expired signing certificate on the build fleet.";
    let lifts = [
        "Quarry gamma deploy is unblocked, the signing certificate was rotated.",
        "The expired signing certificate is now fixed and the Quarry gamma deploy went out.",
        "Quarry gamma deploy no longer blocked by the signing certificate.",
        "The Quarry gamma deploy works now with the new signing certificate.",
        "The signing certificate issue on the build fleet has been resolved.",
        "It's fixed: the build fleet signing certificate for Quarry was replaced.",
    ];
    for (v, lift) in lifts.iter().enumerate() {
        for (kind, status, want) in [
            ("blocker", "blocked", "done"),
            ("blocker", "open", "done"),
            ("action", "blocked", "open"),
        ] {
            let doc = any_doc(
                v,
                &[
                    ("Ivo Brandt", "2031-03-02", blocker.to_string()),
                    ("Ansa Pell", "2031-03-05", (*lift).to_string()),
                ],
            );
            let rec = json!({"kind": kind, "status": status, "quote": blocker, "text": blocker});
            let got = lifted(&doc, &meta("2031-03-06"), &[rec]);
            let l = got[0]
                .as_ref()
                .unwrap_or_else(|| panic!("v{v} {kind}/{status}: not lifted"));
            assert_eq!(l.status, want, "v{v}");
            assert_eq!(l.day, "2031-03-05", "v{v}");
        }
    }
    let near = [
        "The Quarry gamma deploy is not fixed yet, the signing certificate is still expired.",
        "Quarry gamma deploy will be unblocked once the signing certificate is rotated.",
        "The Quarry gamma signing certificate should be fixed by Friday.",
        "Quarry deploy is fixed.",
    ];
    let rec = json!({"kind": "blocker", "status": "blocked", "quote": blocker, "text": blocker});
    for (v, n) in near.iter().enumerate() {
        let doc = any_doc(
            v,
            &[
                ("Ivo Brandt", "2031-03-02", blocker.to_string()),
                ("Ansa Pell", "2031-03-05", (*n).to_string()),
            ],
        );
        assert!(
            lifted(&doc, &meta("2031-03-06"), std::slice::from_ref(&rec))[0].is_none(),
            "near-miss {n}"
        );
    }
    // an earlier lift, and a lift quoted from elsewhere
    let earlier = any_doc(
        0,
        &[
            ("Ansa Pell", "2031-03-01", lifts[0].to_string()),
            ("Ivo Brandt", "2031-03-02", blocker.to_string()),
        ],
    );
    assert!(
        lifted(&earlier, &meta("2031-03-06"), std::slice::from_ref(&rec))[0].is_none(),
        "earlier"
    );
    let quoted = any_doc(
        1,
        &[
            ("Ivo Brandt", "2031-03-02", blocker.to_string()),
            (
                "Ansa Pell",
                "2031-03-05",
                format!("> {}\nDo we know when?", lifts[0]),
            ),
        ],
    );
    assert!(
        lifted(&quoted, &meta("2031-03-06"), &[rec])[0].is_none(),
        "quoted"
    );
}
