//! Class-level regression test of HD-1's fallback order (heads-dates, 12-26): the date `recall.doc_dates` gives a document that no
//! row of a recall page dates. Invented names, years 2029-2031.
#![allow(clippy::unwrap_used, clippy::panic)] // a test fails by panicking

const KINDS: [(&str, &str); 6] = [
    ("tk", "Ticket: Quellbrook ledger rollout stuck in gamma"),
    ("em", "Re: Marrowfen intake plan for the spring"),
    ("ms", "Meeting summary: Tessaly standup"),
    ("sl", "DM with Orla Vintry: can you look at the Kestrow alarm ..."),
    ("bu", "Saltreed Cache Design"),
    ("dd", "KT: Pellucid Rule Engine"),
];

/// `class_doc_date_fallback_order`: the date `recall.doc_dates` gives a document is the first of catalogue, revision anchor, title,
/// first message, revision ingest day that has a day, for six source kinds and three title date forms (ISO, slashed ISO, US).
/// Near misses: digits that are no real day (`2030-02-30`, an issue number `20301301`, a version `1.2030-04-07x`) give none; a
/// document no step dates gets none.
/// (catalogue date, anchor, title, text, ingest time, the date and step wanted)
type Case<'a> = (
    &'a str,
    &'a str,
    &'a str,
    Option<&'a str>,
    &'a str,
    Option<(String, &'a str)>,
);

#[test]
fn class_doc_date_fallback_order() {
    use crate::source::{day_in, first_message_day, pick_doc_date};
    let mut bad = Vec::new();
    let titles = [
        ("Ops review 2030-04-07", "2030-04-07"),
        ("Ops review 2030/04/07 notes", "2030-04-07"),
        ("Quellbrook Project Update: 04/07/2030", "2030-04-07"),
    ];
    for (v, (k, t)) in KINDS.iter().enumerate() {
        let year = 2029 + v % 3;
        let text = format!(
            "Source: {k}\nSubject: {t}\n\n--- Vintry, Orla <orlav@example.com> @ {year}-05-0{}T09:14:00-07:00\nhello\n",
            1 + v % 8
        );
        let msg = format!("{year}-05-0{}", 1 + v % 8);
        let ing = format!("{year}-06-11T03:04:05Z");
        let (title, tday) = titles[v % 3];
        let cases: [Case<'_>; 6] = [
            (
                "2030-01-02",
                "2030-01-03",
                title,
                Some(&text),
                &ing,
                Some(("2030-01-02".into(), "catalog")),
            ),
            (
                "",
                "2030-01-03",
                title,
                Some(&text),
                &ing,
                Some(("2030-01-03".into(), "anchor")),
            ),
            ("", "", title, Some(&text), &ing, Some((tday.into(), "title"))),
            ("", "", t, Some(&text), &ing, Some((msg.clone(), "first_message"))),
            (
                "",
                "",
                t,
                Some("Subject: x\n\nno header here\n"),
                &ing,
                Some((format!("{year}-06-11"), "revision")),
            ),
            ("", "", t, None, "", None),
        ];
        for (i, (c, a, ti, tx, ig, want)) in cases.iter().enumerate() {
            let got = pick_doc_date(c, a, ti, *tx, ig);
            let got = got.map(|(d, b)| (d, b.to_string()));
            let want = want.clone().map(|(d, b)| (d, b.to_string()));
            if got != want {
                bad.push(format!("v{v} case{i}: {got:?}, want {want:?}"));
            }
        }
        // a `Date:` header is the first message's day
        if first_message_day(&format!(
            "Source: mail\nDate: {year}-03-09\n\n--- A @ {year}-03-10T01:00:00Z\n"
        ))
        .as_deref()
            != Some(format!("{year}-03-09").as_str())
        {
            bad.push(format!("v{v}: Date: header not read"));
        }
    }
    for near in [
        "Q2 2030-02-30 plan",
        "Issue 20301301",
        "build 1.2030-04-07x",
        "13/45/2030",
        "no date here",
    ] {
        if let Some(d) = day_in(near) {
            bad.push(format!("near miss {near:?} gave {d}"));
        }
    }
    assert!(bad.is_empty(), "{bad:#?}");
}
