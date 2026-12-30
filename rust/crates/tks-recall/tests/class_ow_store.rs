//! Class-level regression test of OW-1's store side (rust-port-common "CLASS-LEVEL REGRESSION TESTS"; blind audit #10 W10K-08,
//! "which of OUR services are still on V1" answered without resolving `our`): `recall.ours` names the reader's team (the Team entity
//! the workspace owner is a member of, else the Team that owns the most of what the owner owns) and its ownership statement (the
//! document with the most distinct `owns` facts of the team, the newest on a tie, none after `until`). Invented names, 2029-2031;
//! near misses; growth 0 / 5 / 30 unrelated documents.
#![allow(
    clippy::unwrap_used,
    clippy::panic,
    clippy::too_many_lines,
    clippy::format_push_string
)] // class tests: a test fails by panicking

use serde_json::json;
use std::sync::Arc;
use tks_recall::ours::{asks_ours, ours};
use tks_sdk::{Api, CreateOptions, OpenOptions, Tks};
use tks_store::Store as _;
use tks_workspace::{SettableClock, WorkspacePolicies};

fn workspace(dir: &std::path::Path, owner: Option<&str>) -> Tks {
    let opts = OpenOptions {
        clock: Some(Arc::new(SettableClock::at(1_930_000_000))),
        require_keys: false,
        ..OpenOptions::default()
    };
    let policies = WorkspacePolicies {
        owner: owner.map(str::to_string),
        ..WorkspacePolicies::default()
    };
    Tks::create(
        dir.join("ws"),
        &CreateOptions {
            policies: Some(policies),
            ..CreateOptions::default()
        },
        &opts,
    )
    .unwrap()
}

fn put(tks: &Tks, id: &str, date: &str, kind: &str, body: &str) {
    let text = format!("Source: {kind}\nId: {id}\nSubject: {id} notes\nDate: {date}\n\n{body}\n");
    tks.call(
        "documents.put",
        &json!({"external_key": id, "text": text, "date": date, "doc_id": id, "fidelity": "RAW_TRANSCRIPT"}),
    )
    .unwrap();
}

/// One fact `subject predicate object` of document `doc` on `day`.
fn fact(n: &str, subject: &str, predicate: &str, object: &str, doc: &str, day: &str) -> String {
    format!(
        "INSERT INTO facts (fact_id, claim_key, subject, predicate, qualifiers_json, slot_key, object, object_entity_id, valid_from, \
         observed_at, ingested_at, assertion_mode, time_resolution, source_fidelity, source_doc, extractor_ver, doc_id) VALUES \
         ('{n}', 'k{n}', '{subject}', '{predicate}', '{{}}', 's{n}', '{object}', '{object}', '{day}', '{day}T00:00:00Z', \
         '{day}T00:00:00Z', 'asserted', 'day', 'RAW_TRANSCRIPT', '{doc}.md', 'test', '{doc}');"
    )
}

fn ask(tks: &Tks, until: &str) -> (String, String) {
    let r = ours(tks, &json!({"until": until})).unwrap();
    (
        r["team"].as_str().unwrap_or("").to_string(),
        r["doc"].as_str().unwrap_or("").to_string(),
    )
}

const ENTITIES: &str = "INSERT INTO entities (entity_id, type_id, name) VALUES ('sablecrew', 'Team', 'Sablecrew'); \
    INSERT INTO entities (entity_id, type_id, name) VALUES ('rivetops', 'Team', 'Rivetops'); \
    INSERT INTO entities (entity_id, type_id, name) VALUES ('lanternguild', 'Concept', 'Lanternguild'); \
    INSERT INTO entities (entity_id, type_id, name) VALUES ('ledgerhub', 'Service', 'Ledgerhub'); \
    INSERT INTO entities (entity_id, type_id, name) VALUES ('quillsync', 'Service', 'Quillsync'); \
    INSERT INTO entities (entity_id, type_id, name) VALUES ('tidepool', 'Service', 'Tidepool'); \
    INSERT INTO entities (entity_id, type_id, name) VALUES ('brindlecache', 'Service', 'Brindlecache');";

/// `class_ours_names_the_readers_team_and_its_statement`: six worlds (the reader a member of the team; the team found by the
/// services both own; the statement a design document, a mail, a ticket, a meeting summary or a chat; a tie between two statements;
/// the newest statement after `until`), each with 0 / 5 / 30 unrelated documents and facts. Near misses: no owner; the only shared
/// owner typed Concept, not Team (no team of the reader then names the services); a team the reader is a member of wins over one that owns
/// more of the reader's services.
#[test]
fn class_ours_names_the_readers_team_and_its_statement() {
    let mut bad = Vec::new();
    for grow in [0usize, 5, 30] {
        for v in 0..6usize {
            let dir = tempfile::tempdir().unwrap();
            let tks = workspace(dir.path(), Some("readerx"));
            let year = 2029 + v % 3;
            let day = |d: u32| format!("{year}-05-{d:02}");
            let kinds = ["design", "mail", "ticket", "meeting", "chat", "design"];
            let mut sql = ENTITIES.to_string();
            for g in 0..grow {
                let d = format!("u{g:02}");
                put(&tks, &d, &day(2), "mail", &format!("Lunch order {g}."));
                sql += &fact(&format!("u{g}"), "rivetops", "owns", "brindlecache", &d, &day(2));
            }
            // the statement A (three services) and a shorter one B (one service)
            put(
                &tks,
                "sa",
                &day(10),
                kinds[v],
                "Sablecrew own Ledgerhub, Quillsync and Tidepool.",
            );
            put(&tks, "sb", &day(12), "mail", "Sablecrew owns Ledgerhub.");
            for (i, o) in ["ledgerhub", "quillsync", "tidepool"].iter().enumerate() {
                sql += &fact(&format!("a{i}"), "sablecrew", "owns", o, "sa", &day(10));
            }
            sql += &fact("b0", "sablecrew", "owns", "ledgerhub", "sb", &day(12));
            // how the reader's team is known
            if v == 0 {
                sql += &fact("m0", "readerx", "member_of", "sablecrew", "sb", &day(12));
            } else {
                sql += &fact("r0", "readerx", "owns", "quillsync", "sb", &day(12));
            }
            let mut want = ("sablecrew".to_string(), "sa".to_string());
            let mut until = format!("{year}-12-31");
            if v == 4 {
                // a tie: a second three-service statement, newer, wins
                put(
                    &tks,
                    "sc",
                    &day(20),
                    "chat",
                    "Sablecrew own Ledgerhub, Quillsync and Brindlecache.",
                );
                for (i, o) in ["ledgerhub", "quillsync", "brindlecache"].iter().enumerate() {
                    sql += &fact(&format!("c{i}"), "sablecrew", "owns", o, "sc", &day(20));
                }
                want.1 = "sc".into();
            }
            if v == 5 {
                // the newer bigger statement is after `until`: the older one is named
                put(&tks, "sd", &day(28), "design", "Sablecrew own four services.");
                for (i, o) in ["ledgerhub", "quillsync", "tidepool", "brindlecache"]
                    .iter()
                    .enumerate()
                {
                    sql += &fact(&format!("d{i}"), "sablecrew", "owns", o, "sd", &day(28));
                }
                until = day(20);
            }
            tks.with_dispatcher(|x| x.tks.store.execute_batch(&sql))
                .unwrap()
                .unwrap();
            let got = ask(&tks, &until);
            if got != want {
                bad.push(format!("+{grow} v{v}: {got:?}, want {want:?}"));
            }
        }
    }
    // near misses
    let dir = tempfile::tempdir().unwrap();
    let no_owner = workspace(dir.path(), None);
    no_owner
        .with_dispatcher(|x| x.tks.store.execute_batch(ENTITIES))
        .unwrap()
        .unwrap();
    if ask(&no_owner, "2031-12-31") != (String::new(), String::new()) {
        bad.push("no owner named a team".into());
    }
    let dir = tempfile::tempdir().unwrap();
    let lone = workspace(dir.path(), Some("readerx"));
    put(&lone, "sa", "2030-05-10", "design", "Lanternguild own Ledgerhub.");
    let sql = ENTITIES.to_string()
        + &fact("a0", "lanternguild", "owns", "ledgerhub", "sa", "2030-05-10")
        + &fact("r0", "readerx", "owns", "ledgerhub", "sa", "2030-05-10");
    lone.with_dispatcher(|x| x.tks.store.execute_batch(&sql))
        .unwrap()
        .unwrap();
    if ask(&lone, "2031-12-31") != (String::new(), String::new()) {
        bad.push("a Concept owner was taken for a team".into());
    }
    let dir = tempfile::tempdir().unwrap();
    let both = workspace(dir.path(), Some("readerx"));
    put(
        &both,
        "sa",
        "2030-05-10",
        "design",
        "Rivetops own Ledgerhub and Quillsync.",
    );
    put(&both, "sb", "2030-05-11", "mail", "Sablecrew owns Tidepool.");
    let sql = ENTITIES.to_string()
        + &fact("a0", "rivetops", "owns", "ledgerhub", "sa", "2030-05-10")
        + &fact("a1", "rivetops", "owns", "quillsync", "sa", "2030-05-10")
        + &fact("b0", "sablecrew", "owns", "tidepool", "sb", "2030-05-11")
        + &fact("r0", "readerx", "owns", "ledgerhub", "sa", "2030-05-10")
        + &fact("r1", "readerx", "owns", "quillsync", "sa", "2030-05-10")
        + &fact("m0", "readerx", "member_of", "sablecrew", "sb", "2030-05-11");
    both.with_dispatcher(|x| x.tks.store.execute_batch(&sql))
        .unwrap()
        .unwrap();
    if ask(&both, "2031-12-31") != ("sablecrew".to_string(), "sb".to_string()) {
        bad.push(format!("membership did not win: {:?}", ask(&both, "2031-12-31")));
    }
    assert!(bad.is_empty(), "{bad:#?}");
}

/// `class_ours_asks_for_a_subset_of_the_teams_things`: the phrasings that ask which of the reader's team's things, and the ones that
/// only say `our`.
#[test]
fn class_ours_asks_for_a_subset_of_the_teams_things() {
    for yes in [
        "Which of our services are still on the old client?",
        "Are any of our pipelines blocked by the freeze?",
        "Which checks do we own in the north partition?",
        "How many of my team's packages moved to the new builder?",
        "Is one of ours on the deprecated list?",
        "What do we own in the ledger stack?",
    ] {
        assert!(asks_ours(yes), "{yes}");
    }
    for no in [
        "What is our target date for the north launch?",
        "What has Ilse been doing on our tickets lately?",
        "When does the freeze lift for our pipelines?",
        "Which services are still on the old client?",
        "Who owns the ledger stack?",
        "Did my team ship the fix?",
    ] {
        assert!(!asks_ours(no), "{no}");
    }
}
