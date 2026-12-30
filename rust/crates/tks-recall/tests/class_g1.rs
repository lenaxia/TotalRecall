//! Class-level regression tests (rust-port-common "CLASS-LEVEL REGRESSION TESTS") for the G1 person / topic block (DECISIONS
//! G1P-1..G1P-8) over a REAL workspace: the block's edge rules across six document kinds, a corpus that grows, a person with no
//! document, a topic named in 500 documents (bounded at 4 KB), the v5.1 time-zone near misses, and the switch off = byte-identical
//! page. Invented names, years 2029-2031.
#![allow(
    clippy::too_many_lines,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::needless_pass_by_value,
    clippy::format_collect,
    clippy::similar_names,
    clippy::many_single_char_names,
    clippy::too_many_arguments,
    clippy::useless_format,
    clippy::doc_markdown
)] // class tests: a test fails by panicking; tables and generated text

use serde_json::{Map, Value, json};
use std::sync::Arc;
use tks_recall::relational::{CAP, KEY, RELATIONAL_OP};
use tks_recall::{Backed, recall, render};
use tks_sdk::{Api, CreateOptions, OpenOptions, Tks, TksError};
use tks_store::Store as _;
use tks_workspace::{SettableClock, WorkspacePolicies};

fn req(v: Value) -> Map<String, Value> {
    v.as_object().cloned().unwrap()
}

/// One invented cast: a person (first, last, login), a namesake sharing the first name, a topic, a year.
struct Cast {
    first: &'static str,
    last: &'static str,
    login: &'static str,
    namesake_last: &'static str,
    namesake_login: &'static str,
    topic: &'static str,
    year: i32,
}

const CASTS: [Cast; 6] = [
    Cast {
        first: "Orla",
        last: "Vanterre",
        login: "ovantree",
        namesake_last: "Brennick",
        namesake_login: "obrennic",
        topic: "Quillmesh",
        year: 2029,
    },
    Cast {
        first: "Tavish",
        last: "Morrow",
        login: "tmorvan",
        namesake_last: "Quellen",
        namesake_login: "tquellen",
        topic: "Ferrowind",
        year: 2030,
    },
    Cast {
        first: "Ysolde",
        last: "Karimova",
        login: "ykarimov",
        namesake_last: "Dunmore",
        namesake_login: "ydunmore",
        topic: "Brightloom",
        year: 2031,
    },
    Cast {
        first: "Calder",
        last: "Ashby",
        login: "cashby",
        namesake_last: "Fenwright",
        namesake_login: "cfenwri",
        topic: "Marrowgate",
        year: 2029,
    },
    Cast {
        first: "Neveah",
        last: "Strand",
        login: "nstrand",
        namesake_last: "Oyelaran",
        namesake_login: "noyelar",
        topic: "Cindervale",
        year: 2030,
    },
    Cast {
        first: "Ilario",
        last: "Penhallow",
        login: "ipenhall",
        namesake_last: "Szabo",
        namesake_login: "iszabo",
        topic: "Tallowmere",
        year: 2031,
    },
];

fn workspace(dir: &std::path::Path, c: &Cast, on: bool, extra: &[(&str, &str, &str)]) -> Tks {
    let mut persons = json!({
        c.login: {"type": "Person", "name": format!("{} {}", c.first, c.last), "aliases": [format!("{} {}", c.first, c.last), c.first]},
        c.namesake_login: {"type": "Person", "name": format!("{} {}", c.first, c.namesake_last),
                           "aliases": [format!("{} {}", c.first, c.namesake_last)]},
        "wakely": {"type": "Person", "name": "Wendeline Akers", "aliases": ["Wendeline Akers", "Wendeline"]},
    });
    for (id, name, _) in extra {
        persons[*id] = json!({"type": "Person", "name": name, "aliases": [name]});
    }
    let seed = json!({
        "persons": persons,
        "concepts": {
            c.topic.to_lowercase(): {"type": "Concept", "name": c.topic, "aliases": [c.topic]},
            "edt": {"type": "Concept", "name": "EDT", "aliases": ["EDT"]},
        },
    });
    let opts = OpenOptions {
        clock: Some(Arc::new(SettableClock::at(1_925_000_000))),
        require_keys: false,
        ..OpenOptions::default()
    };
    Tks::create(
        dir.join("ws"),
        &CreateOptions {
            seed: Some(seed),
            policies: Some(WorkspacePolicies {
                relational_block: on,
                owner: Some("readerx".into()),
                ..WorkspacePolicies::default()
            }),
            ..CreateOptions::default()
        },
        &opts,
    )
    .unwrap()
}

/// Unrelated documents in January, so that no named topic is a hub (R4: named in more than 15% of the documents).
fn filler(tks: &Tks, year: i32, n: usize) {
    for i in 0..n {
        put(
            tks,
            &format!("fl-{i:03}"),
            &format!("{year}-01-{:02}", 1 + i % 28),
            &format!("Source: email\nSubject: Note {i}\n\nRoutine note {i} about the cafeteria menu.\n"),
        );
    }
}

fn put(tks: &Tks, id: &str, date: &str, text: &str) {
    tks.call(
        "poc.ingest_doc",
        &json!({"text": text, "source": format!("{id}.md"), "date": date, "doc_id": id}),
    )
    .unwrap();
}

/// A commitment row of a document (owner entity, stated_by, subject entity).
fn commit(
    tks: &Tks,
    rec: &str,
    doc: &str,
    text: &str,
    owner: &str,
    stated_by: &str,
    subject: &str,
    status: &str,
) {
    let sql = commit_sql(rec, doc, text, owner, stated_by, subject, status);
    tks.with_dispatcher(|x| x.tks.store.execute_batch(&sql))
        .unwrap()
        .unwrap();
}

fn commit_sql(
    rec: &str,
    doc: &str,
    text: &str,
    owner: &str,
    stated_by: &str,
    subject: &str,
    status: &str,
) -> String {
    let q = |s: &str| {
        if s.is_empty() {
            "NULL".to_string()
        } else {
            format!("'{}'", s.replace('\'', "''"))
        }
    };
    format!(
        "INSERT INTO commitments (rec_id, kind, text, owner_entity_id, subject_entity_id, status, source_doc, observed_at, quote, \
         extractor_ver, stated_by) VALUES ({}, 'action', {}, {}, {}, {}, {}, '2030-01-01T00:00:00Z', {}, 'test', {});",
        q(rec),
        q(text),
        q(owner),
        q(subject),
        q(status),
        q(doc),
        q(text),
        q(stated_by)
    )
}

fn block(tks: &Tks, q: &str, as_of: &str, rules: &str) -> Value {
    Backed(tks)
        .call(
            RELATIONAL_OP,
            &json!({"question": q, "as_of": as_of, "page": [], "rules": rules, "force": true}),
        )
        .unwrap()
}

/// The block line of a document, if listed.
fn line_of<'a>(b: &'a Value, doc: &str) -> Option<&'a str> {
    b["text"]
        .as_str()
        .unwrap_or("")
        .lines()
        .find(|l| l.starts_with(&format!("- {doc} ")))
}

/// The six document kinds of a cast, dated in March of its year: (id, kind tag expected for the person, for the topic).
fn kinds(tks: &Tks, c: &Cast) -> Vec<(String, &'static str)> {
    let y = c.year;
    let (f, l, lg, t) = (c.first, c.last, c.login, c.topic);
    filler(tks, y, 30);
    let docs = [
        // slack thread: a message header of the person
        (
            format!("sl-{y}0310-01"),
            format!("{y}-03-10"),
            format!(
                "Source: slack\nSubject: #ops-chat: deploy window\n\n--- {l}, {f} <{lg}@example.com> @ {y}-03-10T10:00:00-07:00\nPushed the hotfix to the canary.\n"
            ),
            "participant",
        ),
        // email: a From header
        (
            format!("em-{y}0311-01"),
            format!("{y}-03-11"),
            format!(
                "Source: email\nSubject: Re: quarterly budget\n\nFrom: {f} {l} <{lg}@example.com>\nThe numbers are final.\n"
            ),
            "participant",
        ),
        // ticket: the requester line
        (
            format!("tk-{y}0312-01"),
            format!("{y}-03-12"),
            format!(
                "Source: ticket\nSubject: Disk full on build host\nRequester: {lg}\n\nThe host ran out of space.\n"
            ),
            "participant",
        ),
        // meeting summary: the person named in the body
        (
            format!("ms-{y}0313-01"),
            format!("{y}-03-13"),
            format!(
                "Source: meeting-summary\nSubject: Meeting summary: weekly sync\n\nNotes\n{f} {l} said the plan holds.\n"
            ),
            "mention",
        ),
        // design doc: an owned commitment
        (
            format!("dd-{y}0314-01"),
            format!("{y}-03-14"),
            format!(
                "Source: design-doc\nSubject: Storage layout\n\n# Overview\nThe layout keeps two tiers.\n"
            ),
            "owner",
        ),
        // wiki table: a stated row (stated by \"Last, First\")
        (
            format!("wk-{y}0315-01"),
            format!("{y}-03-15"),
            format!("Source: wiki\nSubject: Run book\n\n| step | who |\n|---|---|\n| restart | team |\n"),
            "stated",
        ),
    ];
    let mut out = Vec::new();
    for (id, date, text, want) in docs {
        put(tks, &id, &date, &text);
        out.push((id, want));
    }
    commit(
        tks,
        &format!("r-{y}-own"),
        &format!("dd-{y}0314-01"),
        "Write the storage layout review",
        lg,
        "",
        "",
        "open",
    );
    commit(
        tks,
        &format!("r-{y}-st"),
        &format!("wk-{y}0315-01"),
        "Restart the queue after the deploy",
        "",
        &format!("{l}, {f}"),
        "",
        "done",
    );
    // topic documents: a design-doc title, a chat first line, a markdown heading, five body uses in a table
    let tdocs = [
        (
            format!("dd-{y}0316-02"),
            format!("{y}-03-16"),
            format!("Source: design-doc\nSubject: {t} design\n\n# Goals\nFaster reads.\n"),
            "title",
        ),
        (
            format!("sl-{y}0316-03"),
            format!("{y}-03-16"),
            format!("Source: slack\nSubject: #ops-chat: is {t} down?\n\nSeems slow.\n"),
            "first_line",
        ),
        (
            format!("wk-{y}0317-02"),
            format!("{y}-03-17"),
            format!("Source: wiki\nSubject: Platform notes\n\n## {t} rollout\nWave one.\n"),
            "heading",
        ),
        (
            format!("wk-{y}0318-03"),
            format!("{y}-03-18"),
            format!(
                "Source: wiki\nSubject: Capacity\n\n| svc | p99 |\n|---|---|\n| {t} a | 1 |\n| {t} b | 2 |\n| {t} c | 3 |\n| {t} d | 4 |\n| {t} e | 5 |\n"
            ),
            "entity_form",
        ),
    ];
    for (id, date, text, want) in tdocs {
        put(tks, &id, &date, &text);
        out.push((id, want));
    }
    out
}

/// R8 across six document kinds and six casts: each kind brings its edge (participant from a slack header, a From line and a
/// requester line; mention in a meeting body; owner and stated rows; title / first_line / heading / entity_form for the topic), a
/// design-doc title outranks a chat first line, and the near misses bring nothing: a first name two people share, a first name
/// followed by another surname (`<First> <Other>` is not the person), a person outside the time scope's mentions.
#[test]
fn class_relational_block_rules_across_doc_kinds() {
    tks_site::with_site(
        tks_site::Site::example(),
        class_relational_block_rules_across_doc_kinds_body,
    );
}

fn class_relational_block_rules_across_doc_kinds_body() {
    let mut bad = Vec::new();
    for c in &CASTS {
        let tmp = tempfile::tempdir().unwrap();
        let tks = workspace(tmp.path(), c, true, &[]);
        let docs = kinds(&tks, c);
        let as_of = format!("{}-03-20", c.year);
        let pq = format!("What has {} {} been working on lately?", c.first, c.last);
        let b = block(&tks, &pq, &as_of, "v5.1");
        for (id, want) in docs.iter().take(6) {
            match line_of(&b, id) {
                Some(l) if l.contains(want) => {}
                other => bad.push(format!("{}: {id} want {want}, got {other:?}", c.login)),
            }
        }
        let tq = format!("What is the status of the {} design?", c.topic);
        let tb = block(&tks, &tq, &as_of, "v5.1");
        for (id, want) in docs.iter().skip(6) {
            match line_of(&tb, id) {
                Some(l) if l.contains(&format!("[{want}")) => {}
                other => bad.push(format!("{}: {id} want {want}, got {other:?}", c.topic)),
            }
        }
        let pos = |d: &str| tb["docs"].as_array().unwrap().iter().position(|x| x == d);
        let (title, chat) = (pos(&docs[6].0), pos(&docs[7].0));
        if !(title.is_some() && chat.is_some() && title < chat) {
            bad.push(format!(
                "{}: title {title:?} not before first line {chat:?}",
                c.topic
            ));
        }
        // near misses: a shared first name alone, a first name with another surname, the namesake's full name
        for q in [
            format!("What has {} been working on lately?", c.first),
            format!("What has {} Hollowell been working on lately?", c.first),
        ] {
            let nb = block(&tks, &q, &as_of, "v5.1");
            if !nb["text"].as_str().unwrap_or("").is_empty() {
                bad.push(format!("{q:?} gave a block: {}", nb["text"]));
            }
        }
        let nb = block(
            &tks,
            &format!("What has {} {} been working on lately?", c.first, c.namesake_last),
            &as_of,
            "v5.1",
        );
        if docs.iter().take(6).any(|(id, _)| line_of(&nb, id).is_some()) {
            bad.push(format!(
                "the namesake {} {} reached {}'s documents: {}",
                c.first, c.namesake_last, c.login, nb["text"]
            ));
        }
        // mentions only inside the time scope: asked a year later with `lately`, the meeting mention is out
        let late = block(&tks, &pq, &format!("{}-03-20", c.year + 1), "v5.1");
        if line_of(&late, &docs[3].0).is_some() {
            bad.push(format!(
                "{}: a mention outside the scope: {}",
                c.login, late["text"]
            ));
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

/// The block for a fixed person question keeps its document as unrelated documents (other people, other topics, the same days)
/// are added: 0, 20, 60.
#[test]
fn class_relational_block_corpus_growth() {
    let mut bad = Vec::new();
    for (i, c) in CASTS.iter().enumerate().take(3) {
        for growth in [0usize, 20, 60] {
            let tmp = tempfile::tempdir().unwrap();
            let extra = [("hgrove", "Hesper Grell", "x")];
            let tks = workspace(tmp.path(), c, true, &extra);
            let y = c.year;
            let gold = format!("sl-{y}0410-0{i}");
            put(
                &tks,
                &gold,
                &format!("{y}-04-10"),
                &format!(
                    "Source: slack\nSubject: #crew: rollback\n\n--- {}, {} <{}@example.com> @ {y}-04-10T09:00:00-07:00\nRolled back the release.\n",
                    c.last, c.first, c.login
                ),
            );
            for gi in 0..growth {
                put(
                    &tks,
                    &format!("gx-{gi:03}"),
                    &format!("{y}-04-{:02}", 1 + gi % 12),
                    &format!(
                        "Source: slack\nSubject: #misc: item {gi}\n\n--- Grell, Hesper <hgrove@example.com> @ {y}-04-01T09:00:00-07:00\nUnrelated note {gi} about lunch.\n"
                    ),
                );
            }
            let b = block(
                &tks,
                &format!("What has {} {} been up to this week?", c.first, c.last),
                &format!("{y}-04-12"),
                "v5.1",
            );
            if line_of(&b, &gold).is_none() {
                bad.push(format!("growth {growth}: {gold} missing: {}", b["text"]));
            }
            if b["text"].as_str().unwrap().contains("gx-") {
                bad.push(format!("growth {growth}: an unrelated document listed"));
            }
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

/// A registry person with no document gets no block, and the recall page is the page without the switch.
#[test]
fn class_relational_block_person_with_no_documents() {
    for c in CASTS.iter().take(2) {
        let tmp = tempfile::tempdir().unwrap();
        let tks = workspace(tmp.path(), c, true, &[]);
        kinds(&tks, c);
        for q in [
            "What is Wendeline Akers working on lately?",
            "What did Wendeline Akers decide this week?",
            "Is Wendeline Akers on the hook for anything?",
        ] {
            let b = block(&tks, q, &format!("{}-03-20", c.year), "v5.1");
            assert_eq!(b["text"], "", "{q}");
            let on = recall(
                &Backed(&tks),
                &req(json!({"question": q, "as_of": format!("{}-03-20", c.year)})),
            )
            .unwrap();
            assert!(on.get(KEY).is_none(), "{q}: {on}");
        }
    }
}

/// A topic of 500 documents. Linked by a commitment in each (their text does not name it): every one is a candidate, the block stops
/// at the first line that does not fit, within 4,096 bytes, with far fewer than 500 lines. Named in the title of 500 of 530 documents:
/// a hub (R4), so no topic block at all.
#[test]
fn class_relational_block_topic_with_500_documents_is_bounded() {
    let c = &CASTS[1];
    let tmp = tempfile::tempdir().unwrap();
    let tks = workspace(tmp.path(), c, true, &[]);
    tks.with_dispatcher(|x| {
        x.tks.store.execute_batch(
            "INSERT INTO entities (entity_id, type_id, name) VALUES ('hubword', 'Concept', 'Hubword'); \
                            INSERT INTO entity_aliases (entity_id, alias) VALUES ('hubword', 'Hubword');",
        )
    })
    .unwrap()
    .unwrap();
    filler(&tks, 2030, 30);
    let topic_id = c.topic.to_lowercase();
    let mut sql = String::from("BEGIN;");
    for i in 0..500 {
        let day = 1 + i % 28;
        let id = format!("tk-{i:04}");
        put(
            &tks,
            &id,
            &format!("2030-05-{day:02}"),
            &format!(
                "Source: ticket\nSubject: Hubword alarm number {i} on the west fleet with a long title\n\nBody {i}.\n"
            ),
        );
        sql.push_str(&commit_sql(
            &format!("r-{i:04}"),
            &id,
            &format!("Check the west fleet alarm {i} again"),
            "",
            "",
            &topic_id,
            "open",
        ));
    }
    sql.push_str("COMMIT;");
    tks.with_dispatcher(|x| x.tks.store.execute_batch(&sql))
        .unwrap()
        .unwrap();
    for q in [
        format!("What is wrong with {}?", c.topic),
        format!("Who owns the {} alarms?", c.topic),
    ] {
        let t0 = std::time::Instant::now();
        let b = block(&tks, &q, "2030-05-30", "v5.1");
        let text = b["text"].as_str().unwrap();
        assert!(text.len() <= CAP, "{} bytes", text.len());
        assert_eq!(b["candidates"], 500, "{q}");
        assert!(
            text.starts_with(&format!(
                "Related documents not on this page ({}; any date..2030-05-30; 500 candidates):\n",
                c.topic
            )),
            "{text}"
        );
        let n = b["docs"].as_array().unwrap().len();
        assert!(n > 10 && n < 60, "{n} lines");
        assert!(t0.elapsed().as_secs() < 5, "{:?}", t0.elapsed());
    }
    for q in [
        "What is wrong with Hubword?",
        "Which Hubword alarms fired this week?",
    ] {
        let b = block(&tks, q, "2030-05-30", "v5.1");
        assert_eq!(b["text"], "", "{q}: a hub is no topic");
    }
}

/// v5.1 (G1P-4): a time-zone token inside a time expression is no use of a topic entity (title, heading, body), and the near misses
/// that name the region stay. v5 keeps the title and heading uses.
#[test]
fn class_relational_block_timezone_not_region() {
    let mut bad = Vec::new();
    for (i, c) in CASTS.iter().enumerate() {
        let tmp = tempfile::tempdir().unwrap();
        let tks = workspace(tmp.path(), c, true, &[]);
        let y = c.year;
        filler(&tks, y, 30);
        let tz_titles = [
            "Retro 11:30 AM - 01:30 PM EDT",
            "Standup at 9am EDT",
            "Deploy window 2031-03-04 14:00 EDT",
            "Bridge 10:15 EDT",
            "Office hours (3 p.m. EDT)",
            "Cutover EDT-04:00 start",
        ];
        let region_titles = [
            "EDT prod rollout",
            "QRX/EDT expansion plan",
            "Ramp in EDT tomorrow",
            "EDT: 99.9 availability",
            "Timeline (EDT region)",
            "EDT host groups cleanup",
        ];
        let tz = format!("ms-{y}0601-{i}");
        let region = format!("ms-{y}0602-{i}");
        put(
            &tks,
            &tz,
            &format!("{y}-06-01"),
            &format!(
                "Source: meeting-summary\nSubject: {}\n\nNotes only.\n",
                tz_titles[i]
            ),
        );
        put(
            &tks,
            &region,
            &format!("{y}-06-02"),
            &format!(
                "Source: meeting-summary\nSubject: {}\n\nNotes only.\n",
                region_titles[i]
            ),
        );
        let body_tz = format!("wk-{y}0603-{i}");
        put(
            &tks,
            &body_tz,
            &format!("{y}-06-03"),
            &format!(
                "Source: wiki\nSubject: Schedule\n\nCall at 9am EDT.\nThen 10:00 EDT.\nAt {y}-06-04 14:00 EDT the bridge.\nNext 11am EDT.\nLast 3 PM EDT.\nOffset EDT-04:00 noted.\n"
            ),
        );
        let heading_tz = format!("wk-{y}0604-{i}");
        put(
            &tks,
            &heading_tz,
            &format!("{y}-06-04"),
            &format!("Source: wiki\nSubject: Logs\n\n### Request logs (05:42 EDT)\nnothing\n"),
        );
        let q = "What happened with EDT?";
        let as_of = format!("{y}-06-10");
        let v51 = block(&tks, q, &as_of, "v5.1");
        let v5 = block(&tks, q, &as_of, "v5");
        for d in [&tz, &body_tz, &heading_tz] {
            if line_of(&v51, d).is_some() {
                bad.push(format!("v5.1 lists the time-zone use {d}: {}", v51["text"]));
            }
        }
        if !line_of(&v51, &region).is_some_and(|l| l.contains("[title")) {
            bad.push(format!(
                "v5.1 lost the region title {}: {}",
                region_titles[i], v51["text"]
            ));
        }
        if line_of(&v5, &tz).is_none() || line_of(&v5, &heading_tz).is_none() {
            bad.push(format!(
                "v5 should keep the title / heading time-zone uses (frozen rules): {}",
                v5["text"]
            ));
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

/// A backend without the block (the switch off, or no `recall.relational`): the recall answers what it answered before.
struct NoBlock<'a>(Backed<'a>);

impl Api for NoBlock<'_> {
    fn call(&self, operation: &str, request: &Value) -> Result<Value, TksError> {
        if operation == RELATIONAL_OP {
            return Err(TksError::new(
                tks_core::ErrorCode::InvalidRequest,
                "no such operation",
            ));
        }
        self.0.call(operation, request)
    }
}

/// The switch off is byte-identical (JSON and text) to a backend that has no block at all, for person, topic, identifier and plain
/// questions; on, the page keeps every field and only adds `related`, rendered before the hint. The manifest of a workspace with the
/// switch off has no `recall` key.
#[test]
fn class_relational_block_off_is_byte_identical() {
    let c = &CASTS[2];
    let questions = [
        format!("What has {} {} been working on lately?", c.first, c.last),
        format!("What is the status of the {} design?", c.topic),
        "Where does the disk full ticket stand?".to_string(),
        "What did we decide about the quarterly budget?".to_string(),
        format!("Did {} {} finish the storage layout review?", c.first, c.last),
        format!("Who wrote about {} in March?", c.topic),
    ];
    for on in [false, true] {
        let tmp = tempfile::tempdir().unwrap();
        let tks = workspace(tmp.path(), c, on, &[]);
        kinds(&tks, c);
        let manifest: Value =
            serde_json::from_slice(&std::fs::read(tmp.path().join("ws").join("workspace.json")).unwrap())
                .unwrap();
        assert_eq!(manifest["policies"].get("recall").is_some(), on, "{manifest}");
        let mut with_block = 0;
        for q in &questions {
            let r = req(json!({"question": q, "as_of": format!("{}-03-20", c.year)}));
            let base = recall(&NoBlock(Backed(&tks)), &r).unwrap();
            let got = recall(&Backed(&tks), &r).unwrap();
            if on {
                let mut stripped = got.clone();
                if let Some(b) = stripped.as_object_mut().and_then(|m| m.remove(KEY)) {
                    with_block += 1;
                    let text = render(&got);
                    let plain = render(&base);
                    let at = plain.find("hint: ").unwrap();
                    assert_eq!(
                        text,
                        format!("{}{}{}", &plain[..at], b.as_str().unwrap(), &plain[at..]),
                        "{q}"
                    );
                }
                assert_eq!(stripped, base, "{q}");
            } else {
                assert_eq!(
                    serde_json::to_string(&got).unwrap(),
                    serde_json::to_string(&base).unwrap(),
                    "{q}"
                );
                assert_eq!(render(&got), render(&base), "{q}");
            }
        }
        if on {
            assert!(with_block >= 1, "{with_block} pages with a block");
        }
    }
}
