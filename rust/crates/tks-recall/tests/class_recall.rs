//! Class-level regression tests (rust-port-common "CLASS-LEVEL REGRESSION TESTS") for recall over a REAL workspace (`tks_sdk::Tks`
//! through `Backed`): the slot's current answer first whatever the phrasing, subject shape and corpus size (RC-9), date words are
//! never entity lookups (RC-11), and the page stays within its byte budget at the limit floor (RC-13). Invented names, 2029-2031.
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

use serde_json::{Map, Value, json};
use std::sync::Arc;
use tks_recall::{Backed, MIN_LIMIT, PAGE_BYTES, index, recall, render};
use tks_sdk::{Api, CreateOptions, OpenOptions, Tks};
use tks_workspace::SettableClock;

fn req(v: Value) -> Map<String, Value> {
    v.as_object().cloned().unwrap()
}

fn workspace(dir: &std::path::Path) -> Tks {
    let seed = json!({"projects": {"halvard": {"type": "Project", "name": "Halvard cutover", "aliases": ["Halvard cutover", "Halvard"]}},
                      "persons": {"ivo": {"type": "Person", "name": "Ivo Brandt", "aliases": ["Ivo Brandt", "Ivo"]}}});
    let opts = OpenOptions {
        clock: Some(Arc::new(SettableClock::at(1_925_000_000))),
        require_keys: false,
        ..OpenOptions::default()
    };
    Tks::create(
        dir.join("ws"),
        &CreateOptions {
            seed: Some(seed),
            ..CreateOptions::default()
        },
        &opts,
    )
    .unwrap()
}

fn put(tks: &Tks, id: &str, date: &str, text: &str, facts: &[Value]) {
    tks.call(
        "poc.ingest_doc",
        &json!({"text": text, "source": format!("{id}.md"), "date": date, "doc_id": id}),
    )
    .unwrap();
    if !facts.is_empty() {
        tks.call(
            "poc.apply_response",
            &json!({"doc_id": id, "response": {"facts": facts}}),
        )
        .unwrap();
    }
}

fn target(subject: &str, object: &str, quote: &str, valid_from: &str) -> Value {
    json!({"subject": subject, "predicate": "target_date", "object": object, "qualifiers": {}, "quote": quote,
           "assertion_mode": "OBSERVATION", "time_resolution": "EXPLICIT_DATE", "valid_from": valid_from, "supersedes": null})
}

/// Three statements of each slot (a registered project and a subject only staged facts name), the newest last, in a status mail,
/// meeting notes and a plan; then `growth` newer rows that share the question's words.
fn corpus(tks: &Tks, growth: usize) {
    let slots = [
        ("Halvard cutover", "Halvard cutover"),
        ("Corvid-7 rollout", "Corvid-7 rollout"),
    ];
    for (k, (subject, surface)) in slots.iter().enumerate() {
        for (i, (date, value)) in [
            ("2030-02-03", "2030-06-01"),
            ("2030-04-07", "2030-07-15"),
            ("2030-06-02", "2030-09-30"),
        ]
        .iter()
        .enumerate()
        {
            let id = format!("s{k}{i}");
            let quote = format!("The {surface} target date is now {value}.");
            let text = match i {
                0 => format!("Subject: Weekly status\n\nHi all,\n\n{quote}\n"),
                1 => format!("Tamsin sync\nAttendees: Ivo Brandt\n\nDiscussion\n- {quote}\n"),
                _ => format!("# Plan\n\n## Dates\n\n{quote}\n"),
            };
            put(tks, &id, date, &text, &[target(subject, value, &quote, date)]);
        }
    }
    for g in 0..growth {
        let date = format!("2030-{:02}-{:02}", 7 + g % 5, 1 + g % 27);
        let quote = format!(
            "The current target date for the Halvard cutover and Corvid-7 checklist item {g} was discussed again."
        );
        let fact = json!({"subject": format!("checklist item {g}"), "predicate": "status", "object": "on track", "qualifiers": {}, "quote": quote,
                          "assertion_mode": "OBSERVATION", "time_resolution": "EXPLICIT_DATE", "valid_from": date, "supersedes": null});
        put(
            tks,
            &format!("g{g}"),
            &date,
            &format!("Notes {g}\n\n{quote}\n"),
            &[fact],
        );
    }
}

fn newest(tks: &Tks, subject: &str) -> Value {
    let a = tks
        .call(
            "facts.ask",
            &json!({"subject": subject, "predicate": "target_date"}),
        )
        .unwrap();
    a["values"][0]["value"].clone()
}

/// RC-9: a question that asks for the current (or untimed) target date of a slot gets that slot's own answer first, the value
/// `facts.ask` gives, for a registered subject and its alias and for a subject only staged facts name (by its id-like word), in
/// every phrasing, while 0 / 10 / 40 newer rows sharing the question's words are added. A question naming a time asks no slot.
#[test]
fn class_the_slot_answer_is_first_as_the_corpus_grows() {
    let questions = [
        (
            "What is the current target date for the Halvard cutover?",
            "Halvard cutover",
        ),
        ("When is the Halvard cutover planned?", "Halvard cutover"),
        ("What's the latest target date of Halvard?", "Halvard cutover"),
        (
            "What is the target date for the Halvard cutover now?",
            "Halvard cutover",
        ),
        (
            "What is the current target date for Corvid-7?",
            "Corvid-7 rollout",
        ),
        ("When is Corvid-7 due now?", "Corvid-7 rollout"),
    ];
    for growth in [0, 10, 40] {
        let tmp = tempfile::tempdir().unwrap();
        let tks = workspace(tmp.path());
        corpus(&tks, growth);
        let mut bad = Vec::new();
        for (q, subject) in questions {
            let want = newest(&tks, subject);
            assert!(want.is_string(), "{subject}: {want}");
            let r = recall(&Backed(&tks), &req(json!({"question": q}))).unwrap();
            let top = &r["answer"][0];
            if top["kind"] != "slot" || top["object"] != want {
                bad.push(format!("growth {growth}: {q:?} -> {top} (want {want})"));
            }
        }
        for q in [
            "What was the Halvard cutover target date in March 2030?",
            "What target date did the vendor propose last spring?",
        ] {
            let r = recall(&Backed(&tks), &req(json!({"question": q}))).unwrap();
            if r["answer"]
                .as_array()
                .is_some_and(|a| a.iter().any(|x| x["kind"] == "slot"))
            {
                bad.push(format!("growth {growth}: a slot for {q:?}"));
            }
        }
        assert!(bad.is_empty(), "{}", bad.join("\n"));
    }
}

/// A recorder over the real workspace: every call's operation and text.
struct Seen<'a>(Backed<'a>, std::sync::Mutex<Vec<(String, String)>>);

impl Api for Seen<'_> {
    fn call(&self, op: &str, req: &Value) -> Result<Value, tks_sdk::TksError> {
        self.1.lock().unwrap().push((
            op.to_string(),
            req["text"].as_str().unwrap_or_default().to_string(),
        ));
        self.0.call(op, req)
    }
}

/// RC-11: a span made only of month / weekday names and numbers is never looked up as an entity (it names nothing and costs a
/// fuzzy-match build); a span that holds a name beside such a word still is. Several date forms and positions in the question.
#[test]
fn class_date_spans_are_not_entity_lookups() {
    let tmp = tempfile::tempdir().unwrap();
    let tks = workspace(tmp.path());
    corpus(&tks, 0);
    for (q, date_span) in [
        ("What did Ivo Brandt decide on February 2030?", "February 2030"),
        ("What happened at the sync on Dec 12?", "Dec 12"),
        ("What did we agree on Monday about the Halvard cutover?", "Monday"),
        ("Which items were open in January 2031?", "January 2031"),
        ("What did the Tuesday standup decide?", "Tuesday"),
        ("What changed on March 3rd for Halvard?", "March 3rd"),
    ] {
        let s = Seen(Backed(&tks), std::sync::Mutex::new(Vec::new()));
        recall(&s, &req(json!({"question": q}))).unwrap();
        let looked: Vec<String> =
            s.1.lock()
                .unwrap()
                .iter()
                .filter(|(op, _)| op == "entities.search")
                .map(|(_, t)| t.clone())
                .collect();
        assert!(
            !looked.iter().any(|t| t == date_span),
            "{q:?}: looked up {looked:?}"
        );
    }
}

/// RC-13: whatever limit the caller asks (1..40 or none), the page holds at least the floor's rows when there are that many, never
/// more than the byte budget (text block plus row index), and says `more` when ranked rows were left off; a small corpus and a large
/// one, long and short rows.
#[test]
fn class_the_recall_page_is_bounded_by_bytes_at_the_limit_floor() {
    let tmp = tempfile::tempdir().unwrap();
    let tks = workspace(tmp.path());
    corpus(&tks, 60);
    for limit in [
        None,
        Some(1),
        Some(6),
        Some(12),
        Some(29),
        Some(30),
        Some(35),
        Some(40),
    ] {
        for q in [
            "What was discussed about the Halvard cutover checklist?",
            "Which Corvid-7 checklist items are open?",
        ] {
            let mut r = json!({"question": q});
            if let Some(l) = limit {
                r["limit"] = json!(l);
            }
            let page = recall(&Backed(&tks), &req(r)).unwrap();
            let bytes = render(&page).len() + index(&page).to_string().len();
            assert!(bytes <= PAGE_BYTES, "{q} limit {limit:?}: {bytes} bytes");
            let lim = page["page"]["limit"].as_u64().unwrap();
            assert!(lim as usize >= MIN_LIMIT, "{limit:?}: limit {lim}");
            let rows: usize = page["groups"].as_array().map_or(0, |g| {
                g.iter().map(|x| x["rows"].as_array().map_or(0, Vec::len)).sum()
            });
            assert!(rows >= 1, "{q}");
            if page["page"]["more"] != json!(true) {
                assert!(rows <= lim as usize);
            }
        }
    }
}

/// RC-10: a question that names one day (a date in any form, a weekday, `yesterday`, `last <weekday>`) and words of a document's
/// title anchors that document when it is dated within a day of it, among same-day documents of other titles and growing numbers of
/// unrelated documents of the same days; a bound (`since`, `before`), a range or no day anchors nothing.
#[test]
fn class_a_dated_question_anchors_its_document() {
    use chrono::{Datelike, NaiveDate};
    let day = NaiveDate::from_ymd_opt(2030, 11, 19).unwrap();
    let wd = day.format("%A").to_string();
    for growth in [0, 20, 60] {
        let tmp = tempfile::tempdir().unwrap();
        let tks = workspace(tmp.path());
        put(
            &tks,
            "st",
            "2030-11-19",
            "Tamsin standup\nAttendees: Ivo Brandt\n\nDiscussion\n- The export job moves to the new tier.\n",
            &[],
        );
        put(
            &tks,
            "sy",
            "2030-11-19",
            "Corvid weekly sync\nAttendees: Ivo Brandt\n\nDiscussion\n- The importer lag is fixed.\n",
            &[],
        );
        put(
            &tks,
            "ml",
            "2030-11-20",
            "Subject: Re: Halvard budget\n\nThe budget is approved.\n",
            &[],
        );
        for g in 0..growth {
            let d = format!("2030-11-{}", 18 + g % 3);
            put(
                &tks,
                &format!("x{g}"),
                &d,
                &format!("Heater log {g}\n\nThe heater {g} cycled twice.\n"),
                &[],
            );
        }
        let anchored = |q: &str, as_of: &str| -> Vec<String> {
            let r = recall(
                &Backed(&tks),
                &req(json!({"question": q, "as_of": as_of, "debug": true})),
            )
            .unwrap();
            r["debug"]["anchor"].as_array().map_or_else(Vec::new, |a| {
                a.iter()
                    .filter_map(|x| {
                        x.as_str()
                            .map(str::to_string)
                            .or_else(|| x["doc_id"].as_str().map(str::to_string))
                    })
                    .collect()
            })
        };
        for (q, as_of) in [
            (
                "What did the Tamsin standup on November 19 decide?".to_string(),
                "2030-11-25",
            ),
            (
                "What did the Tamsin standup on Nov 19 decide?".to_string(),
                "2030-11-25",
            ),
            (
                "What came out of the 11/19 Tamsin standup?".to_string(),
                "2030-11-25",
            ),
            (
                "What did the Tamsin standup on November 19, 2030 decide?".to_string(),
                "2031-01-05",
            ),
            (
                "What did yesterday's Tamsin standup decide?".to_string(),
                "2030-11-20",
            ),
            (
                format!("What did last {wd}'s Tamsin standup decide?"),
                "2030-11-25",
            ),
        ] {
            let got = anchored(&q, as_of);
            assert!(
                got.iter().any(|d| d == "st"),
                "growth {growth}: {q:?} as of {as_of}: anchors {got:?}"
            );
            assert!(
                !got.iter().any(|d| d == "ml" || d.starts_with('x')),
                "growth {growth}: {q:?}: {got:?}"
            );
        }
        for (q, as_of) in [
            (
                "What did the Tamsin standup decide since November 19?",
                "2030-11-25",
            ),
            ("What did the Tamsin standup decide before Nov 19?", "2030-11-25"),
            (
                "What did the Tamsin standups decide between Nov 18 and Nov 20?",
                "2030-11-25",
            ),
            ("What did the Tamsin standup decide?", "2030-11-25"),
        ] {
            assert!(
                anchored(q, as_of).is_empty(),
                "growth {growth}: {q:?} anchored {:?}",
                anchored(q, as_of)
            );
        }
        assert_eq!(day.weekday().num_days_from_monday(), 1); // 2030-11-19 is a Tuesday: `last Tuesday` from the 25th is the 19th
    }
}

/// RC-14: a recall page gives each document once, its rows newest first (a row with `later` rows or a closure first), each claim
/// once in the text and never in the row index, and no row both on the page and as another row's `later`; every question shape over
/// a corpus of status mails, meeting notes, plans and growth notes.
#[test]
fn class_a_recall_page_gives_each_document_and_claim_once() {
    let tmp = tempfile::tempdir().unwrap();
    let tks = workspace(tmp.path());
    corpus(&tks, 30);
    for q in [
        "What is the current target date for the Halvard cutover?",
        "What was discussed about the Halvard cutover checklist?",
        "Which Corvid-7 checklist items are open?",
        "What did Ivo Brandt say about the target date?",
        "Halvard cutover",
        "What changed for Corvid-7 rollout?",
    ] {
        let page = recall(&Backed(&tks), &req(json!({"question": q}))).unwrap();
        let groups = page["groups"].as_array().cloned().unwrap_or_default();
        assert!(groups.len() >= 2, "{q}: {page}");
        let claims: usize = groups
            .iter()
            .flat_map(|g| g["rows"].as_array().cloned().unwrap_or_default())
            .filter(|r| r["claim"].is_string())
            .count();
        assert!(claims >= 2, "{q}: no claims to check");
        let mut docs = std::collections::BTreeSet::new();
        let mut on_page = std::collections::BTreeSet::new();
        let mut later = std::collections::BTreeSet::new();
        let text = render(&page);
        let idx = index(&page).to_string();
        for g in &groups {
            assert!(
                docs.insert(g["doc_id"].to_string()),
                "{q}: document {} heads two groups",
                g["doc_id"]
            );
            let rows = g["rows"].as_array().cloned().unwrap_or_default();
            let lead = rows
                .iter()
                .take_while(|r| r.get("later").is_some() || r.get("closure").is_some())
                .count();
            let dates: Vec<String> = rows[lead..]
                .iter()
                .map(|r| {
                    r["event_date"]
                        .as_str()
                        .or(r["date"].as_str())
                        .unwrap_or(g["date"].as_str().unwrap_or(""))
                        .to_string()
                })
                .collect();
            let mut sorted = dates.clone();
            sorted.sort_by(|a, b| b.cmp(a));
            assert_eq!(dates, sorted, "{q}: rows of {} not newest first", g["doc_id"]);
            for r in &rows {
                if let Some(id) = r["id"].as_str() {
                    on_page.insert(id.to_string());
                }
                for l in r["later"].as_array().into_iter().flatten() {
                    if let Some(id) = l["id"].as_str() {
                        later.insert(id.to_string());
                    }
                }
                if let Some(claim) = r["claim"].as_str().filter(|c| c.len() > 20) {
                    assert_eq!(
                        text.matches(claim).count(),
                        1,
                        "{q}: claim {claim:?} not once in the text"
                    );
                    assert!(!idx.contains(claim), "{q}: claim {claim:?} in the row index");
                }
            }
        }
        assert!(
            on_page.is_disjoint(&later),
            "{q}: {:?}",
            on_page.intersection(&later).collect::<Vec<_>>()
        );
    }
}

/// HR-0 on the recall page (real workspace): the `possible_hr` screen is removed, so a document whose OLD manifest entry still says
/// `possible_hr` answers exactly as before: no slot value, history value or group carries the flag, the text has no `{possible_hr}`
/// marker, and no row is withheld. Each document of the history in turn, a slot question and a topic question.
#[test]
fn class_recall_shows_no_retired_hr_flag() {
    let questions = [
        "What is the current target date for the Halvard cutover?",
        "What is the current target date for Corvid-7?",
        "What was discussed about the Halvard cutover checklist?",
    ];
    for flagged in ["s00", "s01", "s02", "s11", "g3"] {
        let tmp = tempfile::tempdir().unwrap();
        let tks = workspace(tmp.path());
        corpus(&tks, 6);
        let before: Vec<Value> = questions
            .iter()
            .map(|q| recall(&Backed(&tks), &req(json!({"question": q}))).unwrap())
            .collect();
        // an old manifest names the flag (`documents.flag` drops it since HR-0)
        tks.call(
            "documents.flag",
            &json!({"doc_id": flagged, "add": ["possible_hr"]}),
        )
        .unwrap();
        set_manifest_flag(tmp.path(), flagged);
        for (q, b) in questions.iter().zip(&before) {
            let page = recall(&Backed(&tks), &req(json!({"question": q}))).unwrap();
            let s = page.to_string();
            assert!(
                !s.contains("possible_hr\"]") && !s.contains("{possible_hr}"),
                "{flagged}: {q}: {s}"
            );
            assert_eq!(&page, b, "{flagged}: {q}: the page changed");
        }
    }
}

/// Put `possible_hr` into one entry of the workspace manifest, as a manifest written before HR-0 holds it.
fn set_manifest_flag(root: &std::path::Path, doc: &str) {
    let mut found = None;
    for d in [
        root.join("ws").join("corpus"),
        root.join("ws"),
        root.to_path_buf(),
    ] {
        if d.join("manifest.json").is_file() {
            found = Some(d.join("manifest.json"));
            break;
        }
    }
    let path = found.or_else(|| {
        std::fs::read_dir(root)
            .ok()?
            .flatten()
            .map(|e| e.path().join("manifest.json"))
            .find(|p| p.is_file())
    });
    let path = path.expect("the workspace has a manifest");
    let mut man: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    man[doc]["flags"] = json!(["possible_hr"]);
    std::fs::write(&path, serde_json::to_string_pretty(&man).unwrap()).unwrap();
}

/// RC-7: a question whose answer only a descriptive sentence holds (no fact or commitment quotes it) gets a passage of that
/// document on the page, wherever the sentence stands (first paragraph, a bullet, a table cell, a message) and in every document
/// kind; a question that the rows already answer fetches no passage. (The fallback reads the documents the search found, by a row
/// or the title: a sentence in a document that nothing else names is out of its reach, RX-3's open item.)
#[test]
fn class_what_no_row_quotes_is_found_as_a_passage() {
    let sentence =
        "The Quillfeather archive holds nine petabytes across three regions and is fourteen years old.";
    let layouts = [
        format!("# Design: Quillfeather archive tiers\n\n{sentence}\n\n## Plan\n\nMove cold data first.\n"),
        format!(
            "Tamsin sync: Quillfeather archive\nAttendees: Ivo Brandt\n\nDiscussion\n- {sentence}\n- Next review in May.\n"
        ),
        format!(
            "Subject: Archive facts\n\nHi all,\n\n| Fact | Note |\n|---|---|\n| {sentence} | from the vendor |\n"
        ),
        format!(
            "Source: ticket\nSubject: Archive sizing\n\nSizing request.\n\n--- quella @ 2030-03-05T09:00:00Z (correspondence)\nContext: {sentence}\n"
        ),
    ];
    for (i, text) in layouts.iter().enumerate() {
        let tmp = tempfile::tempdir().unwrap();
        let tks = workspace(tmp.path());
        corpus(&tks, 6);
        put(&tks, &format!("p{i}"), "2030-03-05", text, &[]);
        let page = recall(
            &Backed(&tks),
            &req(json!({"question": "How big is the Quillfeather archive and how old is it?"})),
        )
        .unwrap();
        let rows: Vec<Value> = page["groups"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|g| g["doc_id"] == json!(format!("p{i}")))
            .flat_map(|g| g["rows"].as_array().cloned().unwrap_or_default())
            .collect();
        assert!(
            rows.iter().any(|r| r["kind"] == "passage"),
            "layout {i}: no passage of the document: {}",
            render(&page)
        );
    }
    // the rows answer it: no passage is fetched
    let tmp = tempfile::tempdir().unwrap();
    let tks = workspace(tmp.path());
    corpus(&tks, 0);
    let page = recall(
        &Backed(&tks),
        &req(json!({"question": "What is the current target date for the Halvard cutover?"})),
    )
    .unwrap();
    assert!(!render(&page).contains("passage"), "{}", render(&page));
}
