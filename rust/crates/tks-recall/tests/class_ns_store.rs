//! Class-level regression test of NS-1's store side (rust-port-common "CLASS-LEVEL REGRESSION TESTS"; blind audit #10 W10N-03 /
//! W10N-19, a ticket's old blocked state answered as current while a newer document on the same named object says otherwise):
//! `recall.newer` answers, for a blocked row or a status fact whose subject names an object (a code-like surface, or an entity the
//! registry types a Service or a Project), the commitment rows (blocker, event, milestone) of OTHER documents on that subject stated
//! after it and not after `until`, newest first; `pick` then takes the newest document that shares a word with the blocked row.
//! Invented names, 2029-2031; near misses; growth 0 / 5 / 30 unrelated documents.
#![allow(
    clippy::unwrap_used,
    clippy::panic,
    clippy::needless_pass_by_value,
    clippy::too_many_lines,
    clippy::format_push_string
)] // class tests: a test fails by panicking

use serde_json::{Value, json};
use std::sync::Arc;
use tks_recall::newer::{Generic, newer, pick};
use tks_sdk::{Api, CreateOptions, OpenOptions, Tks};
use tks_store::Store as _;
use tks_workspace::SettableClock;

fn workspace(dir: &std::path::Path) -> Tks {
    let opts = OpenOptions {
        clock: Some(Arc::new(SettableClock::at(1_930_000_000))),
        require_keys: false,
        ..OpenOptions::default()
    };
    Tks::create(dir.join("ws"), &CreateOptions::default(), &opts).unwrap()
}

fn put(tks: &Tks, id: &str, date: &str, kind: &str, body: &str) {
    let text = format!("Source: {kind}\nId: {id}\nSubject: {id} notes\nDate: {date}\n\n{body}\n");
    tks.call(
        "documents.put",
        &json!({"external_key": id, "text": text, "date": date, "doc_id": id, "fidelity": "RAW_TRANSCRIPT"}),
    )
    .unwrap();
}

fn q(s: &str) -> String {
    if s.is_empty() {
        "NULL".into()
    } else {
        format!("'{}'", s.replace('\'', "''"))
    }
}

/// One commitment row: id, kind, status, subject surface, subject entity, document, stated day, text.
#[allow(clippy::too_many_arguments)]
fn row(
    id: &str,
    kind: &str,
    status: &str,
    surface: &str,
    entity: &str,
    doc: &str,
    day: &str,
    text: &str,
) -> String {
    format!(
        "INSERT INTO commitments (rec_id, kind, text, subject_surface, subject_entity_id, status, source_doc, observed_at, stated_at, \
         quote, extractor_ver) VALUES ({}, {}, {}, {}, {}, {}, {}, '{day}T00:00:00Z', '{day}', '', 'test');",
        q(id),
        q(kind),
        q(text),
        q(surface),
        q(entity),
        q(status),
        q(doc)
    )
}

fn ids(v: &[Value]) -> Vec<String> {
    v.iter()
        .map(|r| r["id"].as_str().unwrap_or("").to_string())
        .collect()
}

/// The rows `pick` shows for open row `id` (its text `text`).
fn shown(tks: &Tks, id: &str, text: &str, until: &str) -> Vec<String> {
    let r = newer(tks, &json!({"ids": [id], "until": until})).unwrap();
    let Some(x) = r["rows"].as_array().and_then(|a| a.first()) else {
        return Vec::new();
    };
    let cands: Vec<Value> = x["candidates"].as_array().cloned().unwrap_or_default();
    let set = |k: &str| {
        r[k].as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(str::to_string)
            .collect()
    };
    let generic = Generic {
        words: set("generic"),
        codes: set("generic_codes"),
    };
    ids(&pick(
        &json!({"text": text, "quote": ""}),
        x["subject"].as_str().unwrap_or(""),
        x["day"].as_str().unwrap_or(""),
        &cands,
        &[],
        &generic,
    ))
}

/// `class_newer_state_of_a_named_object`: six subjects (a CamelCase service, a `Pipeline:N` id, a hyphenated stage, an entity
/// typed Service with a plain surface, a Project entity, a status fact on a Service entity), the blocked row in a ticket, a mail or a
/// chat document and the newer states in a chat triage, a mail and a meeting summary; 0 / 5 / 30 unrelated documents. The newest
/// other document that shares a word gives its rows. Near misses that give nothing: a newer row of the SAME document; one stated
/// before the blocked row; one after `until`; a newer row on another subject that shares every word; the newest row of the subject
/// sharing no word (an older sharing one is shown instead); an action (not a state); a subject that names no object ("the team"); a
/// Person entity.
#[test]
fn class_newer_state_of_a_named_object() {
    let mut bad = Vec::new();
    for grow in [0usize, 5, 30] {
        let dir = tempfile::tempdir().unwrap();
        let tks = workspace(dir.path());
        let mut sql = String::from(
            "INSERT INTO entities (entity_id, type_id, name) VALUES ('ledger-svc-1a2b', 'Service', 'Orbit Ledger'); \
             INSERT INTO entities (entity_id, type_id, name) VALUES ('tidepool-proj-3c4d', 'Project', 'Tidepool Launch'); \
             INSERT INTO entities (entity_id, type_id, name) VALUES ('quarry-svc-5e6f', 'Service', 'Quarry Feed'); \
             INSERT INTO entities (entity_id, type_id, name) VALUES ('rina-vale', 'Person', 'Rina Vale');",
        );
        for g in 0..grow {
            let d = format!("u{g:02}");
            put(&tks, &d, "2030-06-10", "mail", &format!("Lunch order {g}."));
            sql += &row(
                &format!("{d}r"),
                "event",
                "done",
                "Saltreed offsite",
                "",
                &d,
                "2030-06-10",
                "Lunch was ordered.",
            );
        }
        let subjects: [(&str, &str); 6] = [
            ("BrantleighIngestService", ""),
            ("Pipeline:7702394", ""),
            ("qb-west-9-ledger-sync", ""),
            ("Orbit Ledger", "ledger-svc-1a2b"),
            ("Tidepool Launch", "tidepool-proj-3c4d"),
            ("", "quarry-svc-5e6f"),
        ];
        for (v, (surf, ent)) in subjects.iter().enumerate() {
            let year = 2029 + v % 3;
            let day = |d: u32| format!("{year}-04-{d:02}");
            let kinds = ["ticket", "mail", "chat"];
            let (a, b, c, m) = (format!("a{v}"), format!("b{v}"), format!("c{v}"), format!("m{v}"));
            put(&tks, &a, &day(3), kinds[v % 3], "The promotion is blocked.");
            put(&tks, &b, &day(20), "chat", "Triage.");
            put(&tks, &c, &day(12), "mail", "Update.");
            put(&tks, &m, &day(25), "meeting", "Summary.");
            let text = "The north promotion is blocked by the failed canary.";
            if v == 5 {
                // a status fact on a Service entity
                sql += &format!(
                    "INSERT INTO facts (fact_id, claim_key, subject, predicate, qualifiers_json, slot_key, object, valid_from, \
                     observed_at, ingested_at, assertion_mode, time_resolution, source_fidelity, source_doc, extractor_ver, doc_id) \
                     VALUES ('f{v}', 'k{v}', '{ent}', 'status', '{{}}', 's{v}', 'blocked', '{d}', '{d}T00:00:00Z', \
                     '{d}T00:00:00Z', 'asserted', 'day', 'RAW_TRANSCRIPT', '{a}.md', 'test', '{a}');",
                    d = day(3)
                );
            } else {
                sql += &row(
                    &format!("{a}r"),
                    "blocker",
                    "blocked",
                    surf,
                    ent,
                    &a,
                    &day(3),
                    text,
                );
            }
            // the newer states: c (day 12, shares `promotion`), b (day 20, shares `canary`): b is shown
            sql += &row(
                &format!("{c}r"),
                "event",
                "done",
                surf,
                ent,
                &c,
                &day(12),
                "The promotion went through.",
            );
            sql += &row(
                &format!("{b}r"),
                "event",
                "done",
                surf,
                ent,
                &b,
                &day(20),
                "The canary passed and the block cleared.",
            );
            sql += &row(
                &format!("{b}s"),
                "blocker",
                "blocked",
                surf,
                ent,
                &b,
                &day(20),
                "The canary stage holds one rollout.",
            );
            // near misses
            sql += &row(
                &format!("{m}r"),
                "event",
                "done",
                surf,
                ent,
                &m,
                &day(25),
                "Lunch was ordered.",
            );
            sql += &row(
                &format!("{m}x"),
                "action",
                "open",
                surf,
                ent,
                &m,
                &day(25),
                "Retry the north canary promotion.",
            );
            sql += &row(
                &format!("{a}y"),
                "event",
                "done",
                surf,
                ent,
                &a,
                &day(28),
                "The north canary promotion cleared.",
            );
            sql += &row(
                &format!("{a}z"),
                "event",
                "done",
                surf,
                ent,
                &c,
                &day(2),
                "The north canary promotion was blocked.",
            );
            sql += &row(
                &format!("{a}o"),
                "event",
                "done",
                "OtherFeedService",
                "",
                &m,
                &day(26),
                text,
            );
        }
        tks.with_dispatcher(|x| x.tks.store.execute_batch(&sql))
            .unwrap()
            .unwrap();
        for v in 0..6usize {
            let year = 2029 + v % 3;
            let id = if v == 5 { format!("f{v}") } else { format!("a{v}r") };
            let text = "The north promotion is blocked by the failed canary.";
            let got = shown(&tks, &id, text, &format!("{year}-12-31"));
            if got != vec![format!("b{v}r"), format!("b{v}s")] {
                bad.push(format!("+{grow} v{v}: {got:?}"));
            }
            // until before b: c is the newest that shares a word
            let got = shown(&tks, &id, text, &format!("{year}-04-15"));
            if got != vec![format!("c{v}r")] {
                bad.push(format!("+{grow} v{v} until: {got:?}"));
            }
            // until before every newer row: nothing
            if !shown(&tks, &id, text, &format!("{year}-04-05")).is_empty() {
                bad.push(format!("+{grow} v{v}: a row before the blocked one"));
            }
        }
        // near misses: no object in the subject, a Person entity
        let nm = row(
            "p0",
            "blocker",
            "blocked",
            "the team",
            "",
            "a0",
            "2029-04-03",
            "The north promotion is blocked.",
        ) + &row(
            "p1",
            "blocker",
            "blocked",
            "Rina Vale",
            "rina-vale",
            "a0",
            "2029-04-03",
            "The north promotion is blocked.",
        ) + &row(
            "p2",
            "event",
            "done",
            "the team",
            "",
            "b0",
            "2029-04-20",
            "The north promotion cleared.",
        ) + &row(
            "p3",
            "event",
            "done",
            "Rina Vale",
            "rina-vale",
            "b0",
            "2029-04-20",
            "The north promotion cleared.",
        );
        tks.with_dispatcher(|x| x.tks.store.execute_batch(&nm))
            .unwrap()
            .unwrap();
        let r = newer(&tks, &json!({"ids": ["p0", "p1"], "until": "2031-12-31"})).unwrap();
        if r["rows"].as_array().is_some_and(|a| !a.is_empty()) {
            bad.push(format!("+{grow}: a subject naming no object answered {r}"));
        }
    }
    assert!(bad.is_empty(), "{bad:#?}");
}

/// `class_newer_state_event_date_guard` (NS-2, ns1-guard): an event stated after the blocked row whose own date (`due`) is on or
/// before the blocked row's day happened before it (a later document recounting it), so `recall.newer` does not offer it; an event
/// due after that day, an event with no date and a milestone due before it are offered. Six subjects, chat / mail / ticket
/// documents, years 2029-2031, 0 / 5 / 30 unrelated documents; the next row in line is then shown.
#[test]
fn class_newer_state_event_date_guard() {
    let mut bad = Vec::new();
    for grow in [0usize, 5, 30] {
        let dir = tempfile::tempdir().unwrap();
        let tks = workspace(dir.path());
        let mut sql = String::new();
        for g in 0..grow {
            let d = format!("u{g:02}");
            put(&tks, &d, "2030-06-10", "mail", &format!("Lunch order {g}."));
            sql += &row(
                &format!("{d}r"),
                "event",
                "done",
                "Saltreed offsite",
                "",
                &d,
                "2030-06-10",
                "Lunch was ordered.",
            );
        }
        let subjects = [
            "BrantleighIngestService",
            "Pipeline:7702394",
            "qb-west-9-ledger-sync",
            "QuillFeed2",
            "OstravelQueueWorker",
            "deploy/ledger/main",
        ];
        for (v, surf) in subjects.iter().enumerate() {
            let year = 2029 + v % 3;
            let day = |d: u32| format!("{year}-04-{d:02}");
            let kinds = ["ticket", "mail", "chat"];
            let (a, b, c, m) = (format!("a{v}"), format!("b{v}"), format!("c{v}"), format!("m{v}"));
            put(&tks, &a, &day(10), kinds[v % 3], "The promotion is blocked.");
            put(&tks, &b, &day(24), kinds[(v + 1) % 3], "Recap.");
            put(&tks, &c, &day(20), kinds[(v + 2) % 3], "Update.");
            put(&tks, &m, &day(22), "meeting", "Summary.");
            sql += &row(
                &format!("{a}r"),
                "blocker",
                "blocked",
                surf,
                "",
                &a,
                &day(10),
                "The north canary promotion is blocked.",
            );
            // b (day 24) recounts the canary alarm of day 8 (before) and of day 10 (the same day): not offered
            sql += &row(
                &format!("{b}r"),
                "event",
                "done",
                surf,
                "",
                &b,
                &day(24),
                "The north canary alarm fired.",
            );
            sql += &format!(
                "UPDATE commitments SET due = '{}T21:10:00Z' WHERE rec_id = '{b}r';",
                day(8)
            );
            sql += &row(
                &format!("{b}s"),
                "event",
                "done",
                surf,
                "",
                &b,
                &day(24),
                "The north canary alarm fired again.",
            );
            sql += &format!(
                "UPDATE commitments SET due = '{}' WHERE rec_id = '{b}s';",
                day(10)
            );
            // m (day 22): a milestone due before the blocked row is offered (the guard is for events only) ...
            sql += &row(
                &format!("{m}r"),
                "milestone",
                "planned",
                surf,
                "",
                &m,
                &day(22),
                "The north canary promotion was planned.",
            );
            sql += &format!("UPDATE commitments SET due = '{}' WHERE rec_id = '{m}r';", day(5));
            // ... c (day 20): an event due after the blocked row and one with no date are offered
            sql += &row(
                &format!("{c}r"),
                "event",
                "done",
                surf,
                "",
                &c,
                &day(20),
                "The north canary promotion cleared.",
            );
            sql += &format!(
                "UPDATE commitments SET due = '{}' WHERE rec_id = '{c}r';",
                day(19)
            );
            sql += &row(
                &format!("{c}s"),
                "event",
                "done",
                surf,
                "",
                &c,
                &day(20),
                "The north canary passed.",
            );
        }
        tks.with_dispatcher(|x| x.tks.store.execute_batch(&sql))
            .unwrap()
            .unwrap();
        for v in 0..6usize {
            let year = 2029 + v % 3;
            let r = newer(
                &tks,
                &json!({"ids": [format!("a{v}r")], "until": format!("{year}-12-31")}),
            )
            .unwrap();
            let offered: Vec<String> = r["rows"]
                .as_array()
                .and_then(|a| a.first())
                .map(|x| ids(x["candidates"].as_array().unwrap()))
                .unwrap_or_default();
            if offered != vec![format!("m{v}r"), format!("c{v}r"), format!("c{v}s")] {
                bad.push(format!("+{grow} v{v}: offered {offered:?}"));
            }
            let got = shown(
                &tks,
                &format!("a{v}r"),
                "The north canary promotion is blocked.",
                &format!("{year}-12-31"),
            );
            if got != vec![format!("m{v}r")] {
                bad.push(format!("+{grow} v{v}: shown {got:?}"));
            }
        }
    }
    assert!(bad.is_empty(), "{bad:#?}");
}

/// `class_newer_state_common_vocabulary` (NS-3, ns1-guard): `recall.newer` reports which of the candidates' word and code keys are
/// the store's common vocabulary, from the store itself: a word held by at least 5% of the commitment rows and a code held by at
/// least 2% (the code key of `zork-wave-5` and `zork-wave-6` is their first 6 characters), and nothing in a store of fewer than
/// 2,000 rows. Invented words; 0 / 300 / 2,100 filler rows (the last a large store), filler in chat / mail / ticket documents. Near
/// miss: a word held by 1% of the rows is not common.
#[test]
fn class_newer_state_common_vocabulary() {
    let mut bad = Vec::new();
    for fill in [0usize, 300, 2100] {
        let dir = tempfile::tempdir().unwrap();
        let tks = workspace(dir.path());
        let mut sql = String::new();
        for (k, kind) in ["chat", "mail", "ticket"].iter().enumerate() {
            put(&tks, &format!("f{k}"), "2030-01-05", kind, "Filler.");
        }
        for i in 0..fill {
            let mut t = format!("Filler row {i} about the yarrowind queue.");
            if i % 10 == 0 {
                t += " The fernwick window passed.";
            }
            if i % 100 == 0 {
                t += " The quillop gate held.";
            }
            if i % 25 == 0 {
                t += " Deployed to zork-wave-5.";
            }
            if i % 100 == 1 {
                t += " Deployed to zork-wave-6.";
            }
            sql += &row(
                &format!("r{i}"),
                "event",
                "done",
                "Saltreed offsite",
                "",
                &format!("f{}", i % 3),
                "2030-01-05",
                &t,
            );
        }
        put(&tks, "a0", "2030-03-02", "ticket", "Blocked.");
        put(&tks, "b0", "2030-03-09", "chat", "Later.");
        sql += &row(
            "a0r",
            "blocker",
            "blocked",
            "BrantleighIngestService",
            "",
            "a0",
            "2030-03-02",
            "The fernwick quillop gate on zork-wave-5 is blocked.",
        );
        sql += &row(
            "b0r",
            "event",
            "done",
            "BrantleighIngestService",
            "",
            "b0",
            "2030-03-09",
            "The fernwick quillop gate on zork-wave-5 and zork-wave-6 passed.",
        );
        tks.with_dispatcher(|x| x.tks.store.execute_batch(&sql))
            .unwrap()
            .unwrap();
        let r = newer(&tks, &json!({"ids": ["a0r"], "until": "2030-12-31"})).unwrap();
        let list = |k: &str| -> Vec<String> {
            r[k].as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        };
        let (words, codes) = (list("generic"), list("generic_codes"));
        let want_words: Vec<String> = if fill >= 2000 {
            vec!["fernwi".into(), "zork-w".into()]
        } else {
            Vec::new()
        };
        let want_codes = want_words.clone();
        if !want_words.iter().all(|w| words.contains(w))
            || (fill < 2000 && !words.is_empty())
            || words.contains(&"quillo".to_string())
        {
            bad.push(format!("fill {fill}: generic words {words:?}"));
        }
        if !want_codes.iter().all(|w| codes.contains(w))
            || (fill < 2000 && !codes.is_empty())
            || codes.contains(&"quillo".to_string())
        {
            bad.push(format!("fill {fill}: generic codes {codes:?}"));
        }
    }
    assert!(bad.is_empty(), "{bad:#?}");
}

/// `class_newer_state_switch` (NS-5, ns1-guard): `policies.recall.newer_state` off makes `recall.newer` answer no rows for every
/// blocked row (the page is the one without NS-1); on, and absent (the default), it answers as before. Only the switch turned off is
/// written to `workspace.json`. Six subjects (the first four answered, `SUBJECTS_MAX`), 0 / 5 / 30 unrelated documents.
#[test]
fn class_newer_state_switch() {
    let mut bad = Vec::new();
    for (policy, want_rows) in [(None, true), (Some(true), true), (Some(false), false)] {
        for grow in [0usize, 5, 30] {
            let dir = tempfile::tempdir().unwrap();
            let opts = OpenOptions {
                clock: Some(Arc::new(SettableClock::at(1_930_000_000))),
                require_keys: false,
                ..OpenOptions::default()
            };
            let create = CreateOptions {
                policies: policy.map(|on| tks_workspace::WorkspacePolicies {
                    newer_state: on,
                    ..tks_workspace::WorkspacePolicies::default()
                }),
                ..CreateOptions::default()
            };
            let tks = Tks::create(dir.path().join("ws"), &create, &opts).unwrap();
            let mut sql = String::new();
            for g in 0..grow {
                let d = format!("u{g:02}");
                put(&tks, &d, "2030-06-10", "mail", &format!("Lunch order {g}."));
                sql += &row(
                    &format!("{d}r"),
                    "event",
                    "done",
                    "Saltreed offsite",
                    "",
                    &d,
                    "2030-06-10",
                    "Lunch was ordered.",
                );
            }
            let subjects = [
                "BrantleighIngestService",
                "Pipeline:7702394",
                "qb-west-9-ledger-sync",
                "QuillFeed2",
                "OstravelQueueWorker",
                "deploy/ledger/main",
            ];
            for (v, surf) in subjects.iter().enumerate() {
                let year = 2029 + v % 3;
                let (a, b) = (format!("a{v}"), format!("b{v}"));
                put(
                    &tks,
                    &a,
                    &format!("{year}-04-03"),
                    ["ticket", "mail", "chat"][v % 3],
                    "Blocked.",
                );
                put(&tks, &b, &format!("{year}-04-20"), "chat", "Triage.");
                sql += &row(
                    &format!("{a}r"),
                    "blocker",
                    "blocked",
                    surf,
                    "",
                    &a,
                    &format!("{year}-04-03"),
                    "The north canary promotion is blocked.",
                );
                sql += &row(
                    &format!("{b}r"),
                    "event",
                    "done",
                    surf,
                    "",
                    &b,
                    &format!("{year}-04-20"),
                    "The north canary promotion cleared.",
                );
            }
            tks.with_dispatcher(|x| x.tks.store.execute_batch(&sql))
                .unwrap()
                .unwrap();
            let ids: Vec<String> = (0..6).map(|v| format!("a{v}r")).collect();
            let r = newer(&tks, &json!({"ids": ids, "until": "2031-12-31"})).unwrap();
            let n = r["rows"].as_array().map_or(0, Vec::len);
            if (n > 0) != want_rows {
                bad.push(format!("{policy:?} +{grow}: {n} rows"));
            }
            let manifest = std::fs::read_to_string(dir.path().join("ws").join("workspace.json")).unwrap();
            if manifest.contains("newer_state") != (policy == Some(false)) {
                bad.push(format!("{policy:?} +{grow}: manifest {manifest}"));
            }
        }
    }
    assert!(bad.is_empty(), "{bad:#?}");
}
