//! Class-level regression tests (rust-port-common "CLASS-LEVEL REGRESSION TESTS"): each test names a bug CLASS fixed since the
//! cutover and checks it over generated surfaces (wording, names, dates 2029-2031, document kinds, position, table vs prose, order),
//! with near-misses that must not trigger. Expected values come from an independent oracle in the test, not from the code under test.
//! Names are invented.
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

use crate::anchored::Calendar;
use crate::correspondence::correspondence_blocks;
use crate::stated::stated_on;
use chrono::{Datelike, Duration, NaiveDate, Weekday};
use serde_json::Value;

fn d(s: &str) -> NaiveDate {
    NaiveDate::parse_from_str(s, "%Y-%m-%d").unwrap()
}

fn nth_weekday(y: i32, m: u32, wd: Weekday, n: u8) -> NaiveDate {
    NaiveDate::from_weekday_of_month_opt(y, m, wd, n).unwrap()
}

fn last_weekday(y: i32, m: u32, wd: Weekday) -> NaiveDate {
    let mut x = NaiveDate::from_ymd_opt(y + i32::from(m == 12), if m == 12 { 1 } else { m + 1 }, 1).unwrap()
        - Duration::days(1);
    while x.weekday() != wd {
        x -= Duration::days(1);
    }
    x
}

/// The test's own oracle for the holidays it uses (US federal rules), independent of the calendar file.
fn holidays(y: i32) -> Vec<(&'static [&'static str], NaiveDate)> {
    vec![
        (
            &["Presidents' Day", "presidents day"][..],
            nth_weekday(y, 2, Weekday::Mon, 3),
        ),
        (
            &["Memorial Day", "memorial day"][..],
            last_weekday(y, 5, Weekday::Mon),
        ),
        (&["Juneteenth"][..], NaiveDate::from_ymd_opt(y, 6, 19).unwrap()),
        (
            &["Independence Day", "the Fourth of July"][..],
            NaiveDate::from_ymd_opt(y, 7, 4).unwrap(),
        ),
        (
            &["Labor Day", "Labour Day"][..],
            nth_weekday(y, 9, Weekday::Mon, 1),
        ),
        (
            &["Thanksgiving", "Thanksgiving Day"][..],
            nth_weekday(y, 11, Weekday::Thu, 4),
        ),
    ]
}

fn monday(x: NaiveDate) -> NaiveDate {
    x - Duration::days(i64::from(x.weekday().num_days_from_monday()))
}

fn first_after(x: NaiveDate, wd: Weekday) -> NaiveDate {
    let mut y = x + Duration::days(1);
    while y.weekday() != wd {
        y += Duration::days(1);
    }
    y
}

fn last_before(x: NaiveDate, wd: Weekday) -> NaiveDate {
    let mut y = x - Duration::days(1);
    while y.weekday() != wd {
        y -= Duration::days(1);
    }
    y
}

const WEEKDAYS: [(&str, Weekday); 5] = [
    ("Monday", Weekday::Mon),
    ("Tuesday", Weekday::Tue),
    ("Wednesday", Weekday::Wed),
    ("Thursday", Weekday::Thu),
    ("Friday", Weekday::Fri),
];

/// RX-1: a relative due phrase whose day depends on ANOTHER day (a named holiday, its week) resolves against that day, not against
/// the bare weekday inside it ("the Friday after X" is never "the coming Friday"). Shapes x holidays x years x surfaces, embedded in
/// sentences of several document kinds; the occurrence still ahead of the anchor is taken.
#[test]
fn class_anchored_relative_dates_resolve_against_their_reference() {
    let cal = Calendar::default_calendar();
    let frames: [fn(&str) -> String; 4] = [
        |p| p.to_string(),
        |p| format!("Action: Ivo Brandt to send the vendor list {p}."),
        |p| format!("--- Pell, Ansa <ansa@example.net> @ 2029-01-02T10:00:00Z\nCan we close this out {p}?"),
        |p| format!("| Inventory refresh | Quella Marsh | {p} |"),
    ];
    let mut checked = 0;
    for y in [2029, 2030, 2031] {
        let anchor = NaiveDate::from_ymd_opt(y, 1, 2).unwrap();
        for (names, h) in holidays(y) {
            for (i, name) in names.iter().enumerate() {
                let (wname, wd) = WEEKDAYS[(i + usize::try_from(y).unwrap()) % 5];
                let cases: Vec<(String, NaiveDate, Option<NaiveDate>)> = vec![
                    (format!("the {wname} after {name}"), first_after(h, wd), None),
                    (format!("{wname} following {name}"), first_after(h, wd), None),
                    (format!("the {wname} before {name}"), last_before(h, wd), None),
                    (format!("the day after {name}"), h + Duration::days(1), None),
                    (format!("the day before {name}"), h - Duration::days(1), None),
                    (
                        format!("the {wname} of {name} week"),
                        monday(h) + Duration::days(i64::from(wd.num_days_from_monday())),
                        None,
                    ),
                    (
                        format!("the {wname} after {name} week"),
                        first_after(monday(h) + Duration::days(6), wd),
                        None,
                    ),
                    (
                        format!("the week after {name}"),
                        monday(h) + Duration::days(7),
                        Some(monday(h) + Duration::days(13)),
                    ),
                    (
                        format!("end of the week after {name}"),
                        monday(h) + Duration::days(11),
                        None,
                    ),
                ];
                for (phrase, want, want_end) in cases {
                    for surface in [phrase.clone(), phrase.to_uppercase(), phrase.to_lowercase()] {
                        for frame in &frames {
                            let text = frame(&surface);
                            let got = cal
                                .resolve(&text, anchor)
                                .unwrap_or_else(|| panic!("no day for {text:?} at {anchor}"));
                            assert_eq!(got.iso, want.to_string(), "{text:?} at {anchor}");
                            assert_eq!(got.end, want_end.map(|e| e.to_string()), "{text:?} end");
                            assert_eq!(got.confidence, "high", "{text:?}: a named holiday is high");
                            checked += 1;
                        }
                    }
                }
            }
        }
    }
    assert!(checked > 1000);
}

/// RX-1: written after this year's occurrence, the phrase means next year's (the occurrence not over at the anchor), every holiday.
#[test]
fn class_anchored_dates_take_the_occurrence_still_ahead() {
    let cal = Calendar::default_calendar();
    for y in [2029, 2030] {
        for ((names, h), (_, h_next)) in holidays(y).into_iter().zip(holidays(y + 1)) {
            let anchor = h + Duration::days(10);
            let p = format!("the day after {}", names[0]);
            assert_eq!(
                cal.resolve(&p, anchor).unwrap().iso,
                (h_next + Duration::days(1)).to_string(),
                "{p} at {anchor}"
            );
            // the day before the holiday itself, written the day before: still this year's
            let p = format!("the Friday after {}", names[0]);
            let a = h - Duration::days(1);
            assert_eq!(
                cal.resolve(&p, a).unwrap().iso,
                first_after(h, Weekday::Fri).to_string(),
                "{p} at {a}"
            );
        }
    }
}

/// RX-1 near-misses: no calendar reference, an unknown reference, a holiday word that is not a reference: never an anchored day.
#[test]
fn class_anchored_dates_near_misses_resolve_to_nothing() {
    let cal = Calendar::default_calendar();
    for p in [
        "Friday",
        "by Friday",
        "next week",
        "after lunch",
        "the holiday party",
        "holiday pay is due",
        "the week of review",
        "the Monday after the offsite",
        "before the design review",
        "the day after the launch",
        "Labor pains",
        "the memorial service",
        "by 12/04",
        "in two weeks",
    ] {
        for y in [2029, 2030, 2031] {
            let a = NaiveDate::from_ymd_opt(y, 3, 3).unwrap();
            assert!(
                cal.resolve(p, a).is_none(),
                "{p:?} at {a} resolved to {:?}",
                cal.resolve(p, a).map(|r| r.iso)
            );
        }
    }
}

/// RX-10: a document that states a history of one value (table with a WHEN column, a dated bullet list, `as of` prose, a change verb
/// with its date) dates each value by its OWN date, not the document's, whatever the row order or the date format; so the latest
/// stated value is the newest. Several documents (retro, status mail, meeting notes), three row orders, three years.
#[test]
fn class_stated_on_dates_each_value_of_a_history() {
    type Render = fn(&NaiveDate, &NaiveDate) -> String;
    // (shape, header, row renderer (set day, value), quote of the row)
    let shapes: [(&str, &str, Render); 5] = [
        (
            "when-set table",
            "| When set | Target | Source |\n| --- | --- | --- |\n",
            |s, v| {
                format!(
                    "| {}/{}/{} | Launch {}/{}/{} | plan |\n",
                    s.month(),
                    s.day(),
                    s.year(),
                    v.month(),
                    v.day(),
                    v.year()
                )
            },
        ),
        (
            "as-of column table",
            "| As of | Go-live | Note |\n|---|---|---|\n",
            |s, v| {
                format!(
                    "| {} | {} | revised |\n",
                    s.format("%B %-d, %Y"),
                    v.format("%B %-d, %Y")
                )
            },
        ),
        ("dated bullets", "", |s, v| {
            format!(
                "- {}/{}/{}: the ship date moved to {}/{}/{}.\n",
                s.month(),
                s.day(),
                s.year(),
                v.month(),
                v.day(),
                v.year()
            )
        }),
        ("as-of prose", "", |s, v| {
            format!(
                "As of {}, the launch target is {}.\n",
                s.format("%B %-d, %Y"),
                v.format("%B %-d, %Y")
            )
        }),
        ("change verb", "", |s, v| {
            format!(
                "The launch date was set on {}/{}/{} to {}/{}/{}.\n",
                s.month(),
                s.day(),
                s.year(),
                v.month(),
                v.day(),
                v.year()
            )
        }),
    ];
    let preambles = [
        "# Retro: Halvard data move\n\n## How the target moved\n\n",
        "Subject: Weekly status, Corvid ingest\nFrom: Petra Ilse\n\nHi all,\n\nThe plan so far:\n\n",
        "Meeting notes: Tamsin sync\nAttendees: Bram Oyelaran, Nell Fisk\n\nDiscussion\n\n",
    ];
    let mut n = 0;
    for y in [2029, 2030, 2031] {
        let sets = [
            d(&format!("{y}-01-14")),
            d(&format!("{y}-03-02")),
            d(&format!("{y}-05-20")),
            d(&format!("{y}-08-07")),
        ];
        let values: Vec<NaiveDate> = sets.iter().map(|s| *s + Duration::days(75)).collect();
        let doc_date = NaiveDate::from_ymd_opt(y, 12, 1).unwrap();
        for (shape, header, render) in shapes {
            for order in [[0, 1, 2, 3], [3, 2, 1, 0], [2, 0, 3, 1]] {
                for pre in preambles {
                    let mut text = format!("{pre}{header}");
                    let rows: Vec<String> = order.iter().map(|&i| render(&sets[i], &values[i])).collect();
                    for r in &rows {
                        text.push_str(r);
                    }
                    text.push_str("\nNext review in two weeks.\n");
                    let mut stated: Vec<(NaiveDate, usize)> = Vec::new();
                    for (k, &i) in order.iter().enumerate() {
                        let quote = rows[k].trim_end().trim_start_matches("- ").trim_end_matches('.');
                        let got = stated_on(&text, quote, Some(values[i]), doc_date, Some("MDY"))
                            .unwrap_or_else(|| panic!("{shape}: no stated-on date for {quote:?} in\n{text}"));
                        assert_eq!(got.iso, sets[i], "{shape} {order:?}: {quote:?}");
                        assert!(got.iso < doc_date);
                        stated.push((got.iso, i));
                        n += 1;
                    }
                    // the newest statement is the last value set, in every row order
                    assert_eq!(stated.iter().max().unwrap().1, 3, "{shape} {order:?}");
                }
            }
        }
    }
    assert!(n >= 500);
}

/// RX-10 near-misses: a table of values (no WHEN column), a date that is the value itself, a date after the document, a sentence
/// that carries no date of its own: no stated-on date (the document date stands).
#[test]
fn class_stated_on_near_misses_keep_the_document_date() {
    for y in [2029, 2030, 2031] {
        let doc = NaiveDate::from_ymd_opt(y, 9, 1).unwrap();
        let v = NaiveDate::from_ymd_opt(y, 11, 3).unwrap();
        let vs = format!("{}/{}/{}", v.month(), v.day(), v.year());
        let later = format!("10/2/{y}");
        let cases = [
            (
                format!("| Milestone | Owner | Date |\n|---|---|---|\n| Beta | Rowan Velt | {vs} |\n"),
                format!("| Beta | Rowan Velt | {vs} |"),
            ),
            (
                format!("| Item | Target | Note |\n|---|---|---|\n| Cutover | {vs} | firm |\n"),
                format!("| Cutover | {vs} | firm |"),
            ),
            (
                format!("Notes.\n\nWe ship on {vs}.\n"),
                format!("We ship on {vs}"),
            ),
            (
                format!("Notes.\n\nAs of {later}, the launch target is {vs}.\n"),
                format!("As of {later}, the launch target is {vs}"),
            ),
            (
                format!("Plan.\n\nThe launch target is {vs}, firm.\n"),
                format!("The launch target is {vs}, firm"),
            ),
            (
                format!("Plan.\n\nTarget: {vs} (from 7/7/{y} to 9/9/{y} in review).\n"),
                format!("Target: {vs}"),
            ),
        ];
        for (text, quote) in cases {
            assert!(
                stated_on(&text, &quote, Some(v), doc, Some("MDY")).is_none(),
                "{quote:?} in {text:?}"
            );
        }
    }
}

/// RX-8: every message separator a writer produces (`--- <author> @ <ts>`, with the pull tool's `Last, First <addr>` form, a
/// three-part or non-ASCII name, a `(reply)` label, `Z` or offset timestamps) is one block of that author dated by its timestamp,
/// at any position in the thread; an address alone, a body line with `@` and a date, a markdown rule, or a machine identity (a URL:
/// `system`) is never a top-level block of a person.
#[test]
fn class_message_separators_are_blocks_of_their_author() {
    let authors = [
        ("Mensah, Kofi <kmensah@example.org>", "Mensah, Kofi"),
        ("Rask, Tobi Lee <tobi+ops@mail.example.org>", "Rask, Tobi Lee"),
        ("Oyelaran, Bram", "Oyelaran, Bram"),
        ("Ilse Petra", "Ilse Petra"),
        ("Núñez, Ana <ana@example.es>", "Núñez, Ana"),
        ("quella", "quella"),
    ];
    let stamps = [
        ("2029-02-03T09:00:00Z", "2029-02-03"),
        ("2030-07-11T16:45:00-07:00", "2030-07-11"),
        ("2031-12-30T23:10:00Z", "2031-12-30"),
    ];
    for (k, (stamp, day)) in stamps.iter().enumerate() {
        for rot in 0..authors.len() {
            let mut text = String::from("Subject: Pump parts order\n\n");
            let mut want = Vec::new();
            for j in 0..3 {
                let (hdr, name) = authors[(rot + j) % authors.len()];
                let label = if (j + k) % 2 == 1 { " (reply)" } else { "" };
                text.push_str(&format!(
                    "--- {hdr} @ {stamp}{label}\nMessage {j} body: please confirm by Friday.\n\n"
                ));
                want.push((Some((*name).to_string()), Some((*day).to_string())));
            }
            let got: Vec<(Option<String>, Option<String>)> = correspondence_blocks(&text, &Value::Null)
                .into_iter()
                .filter(|b| !b.quoted)
                .map(|b| (b.author, b.block_date))
                .collect();
            assert_eq!(got, want, "{text}");
        }
    }
    for text in [
        "--- <kmensah@example.org> @ 2029-02-03T09:00:00Z\nx\n",
        "Please mail ops@example.org @ 2029-02-03T09:00:00Z about it.\n",
        "---\nA markdown rule, not a message.\n",
        "--- https://example.org/page @ 2029-02-03T09:00:00Z\nx\n",
    ] {
        let top: Vec<_> = correspondence_blocks(text, &Value::Null)
            .into_iter()
            .filter(|b| !b.quoted && b.author_kind == "person")
            .collect();
        assert!(
            top.is_empty(),
            "{text:?} gave {:?}",
            top.iter().map(|b| b.author.clone()).collect::<Vec<_>>()
        );
    }
}

/// WP3-3 (every thread layout, both readers): tks-threads and tks-asks split a thread document with ONE splitter
/// (`correspondence::top_messages`), so a message both read has one author and one time. Layouts: pull-tool mail separators with and
/// without an address, ticket separators with a `(label)`, `==` and `**` leads, a non-ISO header time, comment-verb lines, the
/// timestamp-first comment list a ticket notification quotes, and a chat log; each in file order and reversed (newest first). Near
/// misses: a separator whose author is a sentence, a timestamp-first line that ends in prose, the same line inside a `>` quote, a
/// line over 140 characters, and a document with no header (one description message). Expected values from the test's own table.
#[test]
fn class_one_splitter_for_every_thread_layout() {
    use crate::correspondence::{correspondence_blocks, top_messages};
    use serde_json::Value;
    // (layout, [(header line, author, day)], tail lines that must not start a message)
    type M = (&'static str, &'static str, &'static str);
    let layouts: Vec<(&str, Vec<M>)> = vec![
        (
            "mail",
            vec![
                (
                    "--- Vellum, Ansa <avellum@example.net> @ 2030-05-04T10:00:00Z",
                    "Vellum, Ansa",
                    "2030-05-04",
                ),
                (
                    "--- Brask, Otto <obrask@example.net> @ 2030-05-06T08:30:00Z",
                    "Brask, Otto",
                    "2030-05-06",
                ),
            ],
        ),
        (
            "mail no address",
            vec![
                (
                    "--- Vellum, Ansa @ 2030-05-04T10:00:00Z",
                    "Vellum, Ansa",
                    "2030-05-04",
                ),
                (
                    "--- Brask, Otto @ 2030-05-07T11:00:00Z",
                    "Brask, Otto",
                    "2030-05-07",
                ),
            ],
        ),
        (
            "ticket",
            vec![
                (
                    "--- avellum @ 2031-01-12T09:00:00Z (correspondence)",
                    "avellum",
                    "2031-01-12",
                ),
                (
                    "--- obrask @ 2031-01-14T16:20:00Z (correspondence)",
                    "obrask",
                    "2031-01-14",
                ),
            ],
        ),
        (
            "leads",
            vec![
                (
                    "== Vellum, Ansa @ 2029-09-02T10:00:00Z ==",
                    "Vellum, Ansa",
                    "2029-09-02",
                ),
                (
                    "** Brask, Otto @ 2029-09-03T10:00:00Z **",
                    "Brask, Otto",
                    "2029-09-03",
                ),
            ],
        ),
        (
            "non-iso time",
            vec![
                (
                    "--- Vellum, Ansa @ Mon, Nov 4, 2030 at 10:00 AM PST",
                    "Vellum, Ansa",
                    "2030-11-04",
                ),
                (
                    "--- Brask, Otto @ Tue, Nov 5, 2030 at 9:15 AM PST",
                    "Brask, Otto",
                    "2030-11-05",
                ),
            ],
        ),
        (
            "comment verb",
            vec![
                ("avellum commented on 2030-07-01 09:00", "avellum", "2030-07-01"),
                ("obrask commented on 2030-07-02 10:30", "obrask", "2030-07-02"),
            ],
        ),
        (
            "comment list",
            vec![
                (
                    "2031-02-03 23:42:14 PST (GMT-0800) avellum commented:",
                    "avellum",
                    "2031-02-03",
                ),
                (
                    "2031-02-03 23:03:48 PST (GMT-0800) A Robot commented:",
                    "Robot",
                    "2031-02-03",
                ),
                (
                    "2031-02-04 08:26:17 PST (GMT-0800) obrask commented:",
                    "obrask",
                    "2031-02-04",
                ),
            ],
        ),
        (
            "chat",
            vec![
                (
                    "[2030-03-02 09:00] Ansa Vellum: the quorum export is stuck",
                    "Ansa Vellum",
                    "2030-03-02",
                ),
                (
                    "[2030-03-02 09:05] Otto Brask: rerunning it now",
                    "Otto Brask",
                    "2030-03-02",
                ),
                (
                    "[2030-03-02 09:09] Ansa Vellum: thanks",
                    "Ansa Vellum",
                    "2030-03-02",
                ),
            ],
        ),
    ];
    let near: [&str; 4] = [
        "--- the build failed for the pipeline again. @ 2030-05-05T10:00:00Z",
        "2030-05-05 10:00 and then the whole team replied to it in the end.",
        "> 2030-05-05 11:00:00 PST (GMT-0800) qlund commented:",
        "2030-05-05 12:00:00 PST (GMT-0800) qlund commented: and then a very long sentence that goes on and on well past the limit of one hundred and forty characters",
    ];
    let mut bad = Vec::new();
    for (name, msgs) in &layouts {
        for reversed in [false, true] {
            let mut ms: Vec<&M> = msgs.iter().collect();
            if reversed {
                ms.reverse();
            }
            let chat = *name == "chat";
            let mut text = String::from(
                "Subject: Quorum export\nFrom: Vellum, Ansa <avellum@example.net>\n\nOpening note of the thread.\n\n",
            );
            for (i, (h, _, _)) in ms.iter().enumerate() {
                text.push_str(h);
                text.push('\n');
                if !chat {
                    text.push_str(&format!("Body {i} of the thread about the quorum export.\n"));
                    if i == 0 {
                        for n in &near {
                            text.push_str(n);
                            text.push('\n');
                        }
                    }
                    text.push('\n');
                }
            }
            let blocks = correspondence_blocks(&text, &Value::Null);
            let top = top_messages(&text, &blocks);
            let got: Vec<(Option<String>, Option<String>)> = top
                .iter()
                .filter(|m| !m.description)
                .map(|m| (m.author.clone(), m.day.clone()))
                .collect();
            let want: Vec<(Option<String>, Option<String>)> = ms
                .iter()
                .map(|(_, a, d)| (Some((*a).to_string()), Some((*d).to_string())))
                .collect();
            if got != want {
                bad.push(format!("{name} reversed={reversed}: {got:?}, want {want:?}"));
                continue;
            }
            // one description first, offsets in characters and bytes agree, messages tile the text after the description
            if !top[0].description || top[0].author.is_some() {
                bad.push(format!("{name}: no description first"));
            }
            for (i, m) in top.iter().enumerate() {
                let by_char: String = text.chars().skip(m.start).take(m.end - m.start).collect();
                if by_char != text[m.byte_start..m.byte_end] {
                    bad.push(format!("{name} message {i}: char and byte offsets disagree"));
                }
                if i > 0 && top[i - 1].end != m.start {
                    bad.push(format!(
                        "{name} message {i}: does not start where message {} ends",
                        i - 1
                    ));
                }
                if i > 0
                    && m.ts
                        .as_deref()
                        .is_none_or(|t| !t.starts_with(m.day.as_deref().unwrap_or("-")))
                {
                    bad.push(format!(
                        "{name} message {i}: time {:?} is not on its day {:?}",
                        m.ts, m.day
                    ));
                }
            }
            if !chat
                && !text[top[1].byte_start..top[1].byte_end].contains("the build failed for the pipeline")
            {
                bad.push(format!("{name}: a near miss started a message"));
            }
        }
    }
    // a document with no header is one description message
    let plain = "Subject: Quorum export\n\nNo replies here; 2030-05-05 the team replied.\n";
    let top = top_messages(plain, &correspondence_blocks(plain, &Value::Null));
    if top.len() != 1 || !top[0].description {
        bad.push(format!("plain document: {} messages", top.len()));
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

/// DR-1 `class_a_date_range_keeps_its_last_day`: a raw date that is a range of two days keeps its first day as the date and its last day
/// as `end`, through `resolve_field` (the validator's entry point), for every separator (`-`, en dash, `to`, `till`, `until`,
/// `through`), both date shapes (`m/d`, month names, ISO), a bare second day (`Nov 3-9`), a range that crosses the new year, a weekday
/// in front, and kinds of document (chat message, mail, meeting notes, plan). Near-misses keep no `end`: one day, a list of days
/// (`or`, `,`, `and`), an end before the start written with its year, a span longer than a year, a fraction-like `2/3 of the team`,
/// and a version range.
#[test]
fn class_a_date_range_keeps_its_last_day() {
    use crate::resolve_field;
    use serde_json::json;
    let docs = [
        (
            "chat",
            "Source: slack\nDate: {doc}\n\n--- Orla Venn @ {doc}T10:00:00-08:00\n{quote}\n",
        ),
        (
            "mail",
            "Source: mail\nDate: {doc}\nFrom: Ines Paley\n\nHi team,\n{quote}\nThanks\n",
        ),
        (
            "meeting",
            "Source: meeting-summary\nDate: {doc}\n\nAction items\n- {quote}\n",
        ),
        (
            "plan",
            "Source: notes\nDate: {doc}\n\nKestrel plan\n| When | What |\n| --- | --- |\n| {quote} |\n",
        ),
    ];
    let mut bad = Vec::new();
    let mut n = 0;
    for (v, year) in [2029, 2030, 2031].into_iter().enumerate() {
        let doc = format!("{year}-10-20");
        // (raw, sentence, first day, last day)
        let cases: Vec<(String, String, String, Option<String>)> = vec![
            (
                "12/6 till 1/19".into(),
                "Tamsin is OOO from 12/6 till 1/19".into(),
                format!("{year}-12-06"),
                Some(format!("{}-01-19", year + 1)),
            ),
            (
                "12/21 to 1/1".into(),
                "12/21 to 1/1: holiday change window".into(),
                format!("{year}-12-21"),
                Some(format!("{}-01-01", year + 1)),
            ),
            (
                "11/23-11/24".into(),
                "Bram is off 11/23-11/24".into(),
                format!("{year}-11-23"),
                Some(format!("{year}-11-24")),
            ),
            (
                "Nov 3 \u{2013} Nov 9".into(),
                "the gorse freeze runs Nov 3 \u{2013} Nov 9".into(),
                format!("{year}-11-03"),
                Some(format!("{year}-11-09")),
            ),
            (
                "November 3-9".into(),
                "Kestrel block days November 3-9".into(),
                format!("{year}-11-03"),
                Some(format!("{year}-11-09")),
            ),
            (
                "Mon 11/2 through Fri 11/6".into(),
                "load tests Mon 11/2 through Fri 11/6".into(),
                format!("{year}-11-02"),
                Some(format!("{year}-11-06")),
            ),
            (
                "from 11/12 until 11/17".into(),
                "ramp from 11/12 until 11/17".into(),
                format!("{year}-11-12"),
                Some(format!("{year}-11-17")),
            ),
            (
                format!("{year}-11-30 to {}-01-04", year + 1),
                format!("on leave {year}-11-30 to {}-01-04", year + 1),
                format!("{year}-11-30"),
                Some(format!("{}-01-04", year + 1)),
            ),
            // near-misses: no end
            (
                "11/25".into(),
                "Bram cannot make 11/25".into(),
                format!("{year}-11-25"),
                None,
            ),
            (
                "11/5 or 11/6".into(),
                "the review is 11/5 or 11/6".into(),
                format!("{year}-11-05"),
                None,
            ),
            (
                "11/5, 11/6".into(),
                "free on 11/5, 11/6".into(),
                format!("{year}-11-05"),
                None,
            ),
            (
                "11/5 and 11/9".into(),
                "the drills are 11/5 and 11/9".into(),
                format!("{year}-11-05"),
                None,
            ),
            (
                format!("11/20 to 11/2/{year}"),
                format!("from 11/20 to 11/2/{year}"),
                format!("{year}-11-20"),
                None,
            ),
            (
                format!("11/20/{year} to 12/1/{}", year + 2),
                format!("11/20/{year} to 12/1/{}", year + 2),
                format!("{year}-11-20"),
                None,
            ),
        ];
        for (k, (raw, sentence, first, last)) in cases.iter().enumerate() {
            let (kind, tpl) = docs[(k + v) % docs.len()];
            let text = tpl.replace("{doc}", &doc).replace("{quote}", sentence);
            let meta = json!({"date": doc});
            let (iso, info) = resolve_field(
                &Value::Null,
                &json!(raw),
                &meta,
                &text,
                sentence,
                Some("future"),
                &Value::Null,
            )
            .unwrap();
            n += 1;
            if iso.as_deref() != Some(first.as_str()) {
                bad.push(format!("{kind} {raw:?}: first day {iso:?}, want {first}"));
            }
            let end = info.get("end").and_then(Value::as_str).map(str::to_string);
            if end != *last {
                bad.push(format!("{kind} {raw:?}: end {end:?}, want {last:?}"));
            }
            if last.is_some() && crate::info_precision(&info) != "day" {
                bad.push(format!(
                    "{kind} {raw:?}: a range of days is shown by its first day"
                ));
            }
        }
        // not a date at all: no end and no day
        for raw in ["2/3 of the team", "v1.2-1.4"] {
            let (_, info) = resolve_field(
                &Value::Null,
                &json!(raw),
                &json!({"date": doc}),
                "",
                raw,
                None,
                &Value::Null,
            )
            .unwrap();
            if info.get("end").is_some_and(|e| !e.is_null()) {
                bad.push(format!("{raw:?}: not a range of days, end {:?}", info.get("end")));
            }
        }
    }
    assert!(n >= 40, "{n}");
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}
