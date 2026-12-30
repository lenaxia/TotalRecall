//! Class-level regression test of PX-1 (rust-port-common "CLASS-LEVEL REGRESSION TESTS"; blind audit #10 W10K-27 / W10N-20, "how
//! does X's data get into Y" answered without the intake rows): `recall.intake` finds the intermediate between a producer the
//! question names and a destination it names (a relation edge from the producer to the intermediate, one from the intermediate to
//! the destination) and gives the intermediate's rows of the documents that link it to the producer. Invented names, 2029-2031;
//! near misses; growth 0 / 5 / 30 unrelated documents and edges.
#![allow(
    clippy::unwrap_used,
    clippy::panic,
    clippy::too_many_lines,
    clippy::format_push_string
)] // class tests: a test fails by panicking

use serde_json::{Value, json};
use std::sync::Arc;
use tks_recall::intake::{asks_intake, intake, name_groups};
use tks_sdk::{Api, CreateOptions, OpenOptions, Tks};
use tks_store::Store as _;
use tks_workspace::{SettableClock, WorkspacePolicies};

fn workspace(dir: &std::path::Path) -> Tks {
    let opts = OpenOptions {
        clock: Some(Arc::new(SettableClock::at(1_930_000_000))),
        require_keys: false,
        ..OpenOptions::default()
    };
    Tks::create(
        dir.join("ws"),
        &CreateOptions {
            policies: Some(WorkspacePolicies::default()),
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

/// A fact `subject predicate object` (entity ids) of document `doc` on `day`.
fn fact(n: &str, subject: &str, predicate: &str, object: &str, doc: &str, day: &str) -> String {
    format!(
        "INSERT INTO facts (fact_id, claim_key, subject, predicate, qualifiers_json, slot_key, object, object_entity_id, valid_from, \
         observed_at, ingested_at, assertion_mode, time_resolution, source_fidelity, source_doc, extractor_ver, doc_id) VALUES \
         ('{n}', 'k{n}', '{subject}', '{predicate}', '{{}}', 's{n}', '{object}', '{object}', '{day}', '{day}T00:00:00Z', \
         '{day}T00:00:00Z', 'asserted', 'day', 'RAW_TRANSCRIPT', '{doc}.md', 'test', '{doc}');"
    )
}

/// A fact of an entity and a value written as it is (no object entity).
fn value_fact(n: &str, subject: &str, predicate: &str, object: &str, doc: &str, day: &str) -> String {
    fact(n, subject, predicate, object, doc, day).replace(
        &format!("'{object}', '{object}', '{day}'"),
        &format!("'{object}', NULL, '{day}'"),
    )
}

/// An open staged fact: `subject` / `object` as written, each with its entity id or `NULL`.
fn staged(
    n: &str,
    subject: (&str, &str),
    predicate: &str,
    object: (&str, &str),
    doc: &str,
    day: &str,
) -> String {
    let id = |x: &str| {
        if x.is_empty() {
            "NULL".to_string()
        } else {
            format!("'{x}'")
        }
    };
    format!(
        "INSERT INTO staged_facts (fact_id, claim_key, subject, predicate, qualifiers_json, slot_key, object, object_entity_id, \
         observed_at, ingested_at, assertion_mode, time_resolution, source_fidelity, source_doc, extractor_ver, subject_surface, \
         object_surface, subject_entity_id, doc_id) VALUES ('{n}', 'k{n}', '{s}', '{predicate}', '[]', 's{n}', '{o}', {oe}, \
         '{day}', '{day}T00:00:00Z', 'OBSERVATION', 'day', 'RAW_TRANSCRIPT', '{doc}.md', 'test', '{ss}', '{os}', {se}, '{doc}');",
        s = if subject.1.is_empty() {
            subject.0
        } else {
            subject.1
        },
        o = if object.1.is_empty() { object.0 } else { object.1 },
        oe = id(object.1),
        se = id(subject.1),
        ss = subject.0,
        os = object.0,
    )
}

fn record(n: &str, text: &str, doc: &str, day: &str) -> String {
    format!(
        "INSERT INTO commitments (rec_id, kind, text, status, source_doc, observed_at, quote, extractor_ver) VALUES \
         ('{n}', 'event', '{text}', 'done', '{doc}.md', '{day}', '{text}', 'test');"
    )
}

const ENTITIES: &str = "INSERT INTO entities (entity_id, type_id, name) VALUES ('ledger-relay', 'Service', 'Ledger Relay'); \
    INSERT INTO entity_aliases (entity_id, alias) VALUES ('ledger-relay', 'LRY'); \
    INSERT INTO entities (entity_id, type_id, name) VALUES ('spindle-gate', 'Service', 'Spindle Gate'); \
    INSERT INTO entities (entity_id, type_id, name) VALUES ('tidepool-store', 'Service', 'Tidepool Store'); \
    INSERT INTO entity_aliases (entity_id, alias) VALUES ('tidepool-store', 'TPS'); \
    INSERT INTO entities (entity_id, type_id, name) VALUES ('brindle-advisor', 'Service', 'Brindle Advisor'); \
    INSERT INTO entities (entity_id, type_id, name) VALUES ('kestrel-queue', 'Service', 'Kestrel Queue'); \
    INSERT INTO entities (entity_id, type_id, name) VALUES ('orla-penvane', 'Person', 'Orla Penvane');";

fn groups(g: &[&[&str]]) -> Value {
    json!(g)
}

/// (the intermediate, the row ids) of the intake path
fn ask(tks: &Tks, g: &Value, until: &str) -> (String, Vec<String>) {
    let r = intake(tks, &json!({"groups": g, "until": until})).unwrap();
    (
        r["via"].as_str().unwrap_or("").to_string(),
        r["ids"]
            .as_array()
            .unwrap()
            .iter()
            .map(|x| x.as_str().unwrap().to_string())
            .collect(),
    )
}

fn run(tks: &Tks, sql: &str) {
    tks.with_dispatcher(|x| x.tks.store.execute_batch(sql))
        .unwrap()
        .unwrap();
}

/// `class_intake_path_brings_the_intermediates_rows`: six worlds, each with 0 / 5 / 30 unrelated documents whose own producers feed
/// the same destination through their own intermediates:
/// - v0 the producer known only as written in a staged table cell (`Quill Forge Exchange uses <relay>`), asked by its acronym and
///   expansion; the relay's fact into the destination is the row;
/// - v1 the producer the value of a fact of the intermediate (a mail); the destination asked by its name;
/// - v2 the intermediate `part_of` the destination in another document; the row is the intermediate's use of another service in the
///   linking ticket;
/// - v3 two intermediates: the one linked to the producer by two documents wins over one linked by one;
/// - v4 the edge written the other way (the intermediate depends on the producer) in a meeting summary, and a record of the linking
///   document that writes the producer and the intermediate: that record comes first;
/// - v5 two rows of one class: the fact first, then the newer staged fact; a chat.
#[test]
fn class_intake_path_brings_the_intermediates_rows() {
    let mut bad = Vec::new();
    for grow in [0usize, 5, 30] {
        for v in 0..6usize {
            let dir = tempfile::tempdir().unwrap();
            let tks = workspace(dir.path());
            let year = 2029 + v % 3;
            let day = |d: u32| format!("{year}-03-{d:02}");
            let kinds = ["design", "mail", "ticket", "design", "meeting", "chat"];
            let mut sql = ENTITIES.to_string();
            for g in 0..grow {
                let d = format!("u{g:02}");
                put(&tks, &d, &day(2), "mail", &format!("Feed note {g}."));
                sql += &format!(
                    "INSERT INTO entities (entity_id, type_id, name) VALUES ('other-relay-{g}', 'Service', 'Other Relay {g}');"
                );
                sql += &staged(
                    &format!("ug{g}"),
                    (&format!("Marsh Beacon {g}"), ""),
                    "uses",
                    (&format!("other-relay-{g}"), &format!("other-relay-{g}")),
                    &d,
                    &day(2),
                );
                sql += &fact(
                    &format!("uf{g}"),
                    &format!("other-relay-{g}"),
                    "uses",
                    "tidepool-store",
                    &d,
                    &day(2),
                );
            }
            put(&tks, "link", &day(10), kinds[v], "Producers and their intake.");
            let mut want = ("ledger-relay".to_string(), vec!["zy".to_string()]);
            let mut g = groups(&[&["QFX", "quill forge exchange"], &["TPS"]]);
            match v {
                0 => {
                    sql += &staged(
                        "xz",
                        ("Quill Forge Exchange", ""),
                        "uses",
                        ("ledger-relay", "ledger-relay"),
                        "link",
                        &day(10),
                    );
                    sql += &fact("zy", "ledger-relay", "uses", "tidepool-store", "link", &day(10));
                }
                1 => {
                    g = groups(&[&["Quill Forge"], &["Tidepool Store"]]);
                    sql += &value_fact(
                        "xz",
                        "ledger-relay",
                        "depends_on",
                        "Quill Forge feeds",
                        "link",
                        &day(10),
                    );
                    sql += &fact(
                        "zy",
                        "ledger-relay",
                        "depends_on",
                        "tidepool-store",
                        "link",
                        &day(10),
                    );
                }
                2 => {
                    put(
                        &tks,
                        "other",
                        &day(12),
                        "design",
                        "The relay is part of the store.",
                    );
                    sql += &staged(
                        "xz",
                        ("Quill Forge Exchange", ""),
                        "uses",
                        ("ledger-relay", "ledger-relay"),
                        "link",
                        &day(10),
                    );
                    sql += &fact(
                        "zp",
                        "ledger-relay",
                        "part_of",
                        "tidepool-store",
                        "other",
                        &day(12),
                    );
                    sql += &fact("zw", "ledger-relay", "uses", "kestrel-queue", "link", &day(10));
                    want.1 = vec!["zw".into()];
                }
                3 => {
                    put(&tks, "link2", &day(14), "mail", "More producers.");
                    sql += &staged(
                        "xs",
                        ("Quill Forge Exchange", ""),
                        "uses",
                        ("spindle-gate", "spindle-gate"),
                        "link",
                        &day(10),
                    );
                    sql += &fact("sy", "spindle-gate", "uses", "tidepool-store", "link", &day(10));
                    sql += &staged(
                        "xz",
                        ("Quill Forge Exchange", ""),
                        "uses",
                        ("ledger-relay", "ledger-relay"),
                        "link",
                        &day(10),
                    );
                    sql += &staged(
                        "xz2",
                        ("quill forge exchange feeds", ""),
                        "uses",
                        ("ledger-relay", "ledger-relay"),
                        "link2",
                        &day(14),
                    );
                    sql += &fact("zy", "ledger-relay", "uses", "tidepool-store", "link2", &day(14));
                }
                4 => {
                    sql += &staged(
                        "xz",
                        ("ledger-relay", "ledger-relay"),
                        "depends_on",
                        ("QFX exports", ""),
                        "link",
                        &day(10),
                    );
                    sql += &fact("zy", "ledger-relay", "uses", "tidepool-store", "link", &day(10));
                    sql += &record(
                        "rlink",
                        "Two more QFX checks now go through LRY.",
                        "link",
                        &day(10),
                    );
                    sql += &record("rnone", "QFX had an outage.", "link", &day(10));
                    want.1 = vec!["rlink".into(), "zy".into()];
                }
                _ => {
                    put(&tks, "link2", &day(16), "chat", "Later note.");
                    sql += &staged(
                        "xz",
                        ("Quill Forge Exchange", ""),
                        "uses",
                        ("ledger-relay", "ledger-relay"),
                        "link",
                        &day(10),
                    );
                    sql += &staged(
                        "xz2",
                        ("Quill Forge Exchange", ""),
                        "uses",
                        ("ledger-relay", "ledger-relay"),
                        "link2",
                        &day(16),
                    );
                    sql += &fact("zy", "ledger-relay", "uses", "tidepool-store", "link", &day(10));
                    sql += &staged(
                        "zy2",
                        ("ledger-relay", "ledger-relay"),
                        "uses",
                        ("tidepool-store", "tidepool-store"),
                        "link2",
                        &day(16),
                    );
                    want.1 = vec!["zy".into(), "zy2".into()];
                }
            }
            run(&tks, &sql);
            let got = ask(&tks, &g, &format!("{year}-12-31"));
            if got != want {
                bad.push(format!("+{grow} v{v}: {got:?}, want {want:?}"));
            }
        }
    }
    // near misses: each answers no intermediate
    let near: [(&str, String, Value); 7] = [
        (
            "the producer is a registry entity",
            "INSERT INTO entities (entity_id, type_id, name) VALUES ('quill-forge', 'Service', 'Quill Forge Exchange');".to_string()
                + &fact("xz", "quill-forge", "uses", "ledger-relay", "link", "2030-03-10")
                + &fact("zy", "ledger-relay", "uses", "tidepool-store", "link", "2030-03-10"),
            groups(&[&["Quill Forge Exchange"], &["TPS"]]),
        ),
        (
            "no edge from the intermediate to the destination",
            staged(
                "xz",
                ("Quill Forge Exchange", ""),
                "uses",
                ("ledger-relay", "ledger-relay"),
                "link",
                "2030-03-10",
            ) + &fact(
                "zw",
                "ledger-relay",
                "uses",
                "kestrel-queue",
                "link",
                "2030-03-10",
            ),
            groups(&[&["QFX", "quill forge exchange"], &["TPS"]]),
        ),
        (
            "the intermediate is named by the question",
            staged(
                "xz",
                ("Quill Forge Exchange", ""),
                "uses",
                ("ledger-relay", "ledger-relay"),
                "link",
                "2030-03-10",
            ) + &fact(
                "zy",
                "ledger-relay",
                "uses",
                "tidepool-store",
                "link",
                "2030-03-10",
            ),
            groups(&[&["QFX", "quill forge exchange"], &["LRY"], &["TPS"]]),
        ),
        (
            "the link is after until",
            staged(
                "xz",
                ("Quill Forge Exchange", ""),
                "uses",
                ("ledger-relay", "ledger-relay"),
                "link",
                "2031-03-10",
            ) + &fact(
                "zy",
                "ledger-relay",
                "uses",
                "tidepool-store",
                "link",
                "2030-03-10",
            ),
            groups(&[&["QFX", "quill forge exchange"], &["TPS"]]),
        ),
        (
            "the intermediate is a person",
            staged(
                "xz",
                ("Quill Forge Exchange", ""),
                "uses",
                ("orla-penvane", "orla-penvane"),
                "link",
                "2030-03-10",
            ) + &fact(
                "zy",
                "orla-penvane",
                "uses",
                "tidepool-store",
                "link",
                "2030-03-10",
            ),
            groups(&[&["QFX", "quill forge exchange"], &["TPS"]]),
        ),
        (
            "one name only",
            staged(
                "xz",
                ("Quill Forge Exchange", ""),
                "uses",
                ("ledger-relay", "ledger-relay"),
                "link",
                "2030-03-10",
            ) + &fact(
                "zy",
                "ledger-relay",
                "uses",
                "tidepool-store",
                "link",
                "2030-03-10",
            ),
            groups(&[&["QFX", "quill forge exchange"]]),
        ),
        (
            "the producer written only inside a longer word",
            staged(
                "xz",
                ("Quill Forge Exchanger", ""),
                "uses",
                ("ledger-relay", "ledger-relay"),
                "link",
                "2030-03-10",
            ) + &fact(
                "zy",
                "ledger-relay",
                "uses",
                "tidepool-store",
                "link",
                "2030-03-10",
            ),
            groups(&[&["quill forge exchange"], &["TPS"]]),
        ),
    ];
    for (what, edges, g) in near {
        let dir = tempfile::tempdir().unwrap();
        let tks = workspace(dir.path());
        put(
            &tks,
            "link",
            "2030-03-10",
            "design",
            "Producers and their intake.",
        );
        run(&tks, &(ENTITIES.to_string() + &edges));
        let got = ask(&tks, &g, "2030-12-31");
        if !got.0.is_empty() {
            bad.push(format!("near miss `{what}`: {got:?}"));
        }
    }
    assert!(bad.is_empty(), "{bad:#?}");
}

/// `class_intake_asks_how_data_gets_into`: six phrasings that ask how one thing's data gets into another (a move verb then `into`
/// within three words, a take word) and six near misses; the names of a question with an acronym's expansion.
#[test]
fn class_intake_asks_how_data_gets_into() {
    let yes = [
        "How does the QFX feed data get into Tidepool?",
        "How do Quill Forge's results flow into the Tidepool Store?",
        "Who consumes the Brindle Advisor exports?",
        "What path do Ember logs take to make it into Harbor?",
        "How are Quillsync rows written into Tidepool in 2030?",
        "Where does Kestrel ingestion of the Marsh events happen?",
    ];
    let no = [
        "Who looked into the Tidepool outage?",
        "What went wrong with the Kestrel deploy?",
        "Get me the owner of Tidepool.",
        "How do I log into the Harbor console?",
        "What came out of the Quillsync review?",
        "Did we dig into the duplicate rows in 2031?",
    ];
    let mut bad: Vec<String> = Vec::new();
    bad.extend(
        yes.iter()
            .filter(|q| !asks_intake(q))
            .map(|q| format!("missed: {q}")),
    );
    bad.extend(
        no.iter()
            .filter(|q| asks_intake(q))
            .map(|q| format!("fired: {q}")),
    );
    let exp = vec![(
        "QFX".to_string(),
        vec!["quill".to_string(), "forge".to_string(), "exchange".to_string()],
    )];
    let cases: [(&str, Vec<Vec<&str>>); 4] = [
        (
            "How does QFX's feed data get into Tidepool Store?",
            vec![vec!["QFX", "quill forge exchange"], vec!["Tidepool Store"]],
        ),
        (
            "Ledgerhub data gets into Harbor how?",
            vec![vec!["Ledgerhub"], vec!["Harbor"]],
        ),
        (
            "Who consumes the Brindle Advisor exports, and why did Orla stop?",
            vec![vec!["Brindle Advisor"], vec!["Orla"]],
        ),
        ("how does it get into the store?", vec![]),
    ];
    for (q, want) in cases {
        let got = name_groups(q, &exp);
        let want: Vec<Vec<String>> = want
            .iter()
            .map(|g| g.iter().map(|x| (*x).to_string()).collect())
            .collect();
        if got != want {
            bad.push(format!("{q}: {got:?}, want {want:?}"));
        }
    }
    assert!(bad.is_empty(), "{bad:#?}");
}

fn seeded(dir: &std::path::Path) -> Tks {
    let opts = OpenOptions {
        clock: Some(Arc::new(SettableClock::at(1_930_000_000))),
        require_keys: false,
        ..OpenOptions::default()
    };
    let seed = json!({"services": {
        "ledger-relay": {"type": "Service", "name": "Ledger Relay", "aliases": ["Ledger Relay", "LRY"]},
        "tidepool-store": {"type": "Service", "name": "Tidepool Store", "aliases": ["Tidepool Store", "TPS"]}}});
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

/// A document and its facts (subject, predicate, object, quote).
fn ingest(tks: &Tks, id: &str, date: &str, text: &str, facts: &[(&str, &str, &str, &str)]) {
    tks.call(
        "poc.ingest_doc",
        &json!({"text": text, "source": format!("{id}.md"), "date": date, "doc_id": id}),
    )
    .unwrap();
    let facts: Vec<Value> = facts
        .iter()
        .map(|(s, p, o, q)| {
            json!({"subject": s, "predicate": p, "object": o, "qualifiers": {}, "quote": q, "assertion_mode": "OBSERVATION",
                   "time_resolution": "EXPLICIT_DATE", "valid_from": date, "supersedes": null})
        })
        .collect();
    tks.call(
        "poc.apply_response",
        &json!({"doc_id": id, "response": {"facts": facts}}),
    )
    .unwrap();
}

/// `class_intake_rows_reach_the_first_page`: end to end through `tks_recall`: the intermediate's row, which writes neither the
/// producer nor any word of the question but the destination's short name, is on the first page among 0 / 12 / 45 growth steps (the
/// producer's own rows, at most 20, and as many rows that write the destination's short name).
#[test]
fn class_intake_rows_reach_the_first_page() {
    use tks_recall::{Backed, recall};
    let mut bad = Vec::new();
    for grow in [0usize, 12, 45] {
        let dir = tempfile::tempdir().unwrap();
        let tks = seeded(dir.path());
        ingest(
            &tks,
            "link",
            "2030-04-02",
            "Intake table.\n\n| Quill Forge Exchange | via Ledger Relay |\n\nEach night the relay copies the vendor batches over to Tidepool Store.\n",
            &[
                (
                    "Quill Forge Exchange",
                    "uses",
                    "Ledger Relay",
                    "| Quill Forge Exchange | via Ledger Relay |",
                ),
                (
                    "Ledger Relay",
                    "uses",
                    "Tidepool Store",
                    "Each night the relay copies the vendor batches over to Tidepool Store.",
                ),
            ],
        );
        for g in 0..grow {
            // the producer's own rows (at most 20) and rows that write the destination's short name: neither says how the data gets in
            let w = [
                "amber", "basalt", "cobalt", "dune", "ember", "fjord", "garnet", "heron", "indigo",
            ];
            let tail = format!(
                "{} {} {}",
                w[g % 9],
                w[(g / 9 + 3) % 9],
                ["morning", "evening", "weekly", "monthly", "audit"][g % 5]
            );
            if g < 20 {
                let line = format!("Quill Forge Exchange: the {tail} review number {g}.");
                let other = format!("{} Review {g}", ["Amber", "Basalt", "Cobalt"][g % 3]);
                ingest(
                    &tks,
                    &format!("n{g:02}"),
                    "2030-04-10",
                    &format!("Notes.\n\n{line}\n"),
                    &[("Quill Forge Exchange", "related_to", &other, &line)],
                );
            }
            let line = format!("The TPS {tail} dashboard number {g} was reviewed.");
            let other = format!("{} Board {g}", ["Amber", "Basalt", "Cobalt"][g % 3]);
            ingest(
                &tks,
                &format!("t{g:02}"),
                "2030-04-11",
                &format!("Notes.\n\n{line}\n"),
                &[("Tidepool Store", "related_to", &other, &line)],
            );
        }
        let page = recall(
            &Backed(&tks),
            &json!({"question": "How does Quill Forge Exchange data get into TPS?", "as_of": "2030-12-31"})
                .as_object()
                .cloned()
                .unwrap(),
        )
        .unwrap();
        let text = page.to_string();
        if !text.contains("copies the vendor batches over to Tidepool Store") {
            bad.push(format!(
                "+{grow}: the intermediate's row is not on page 1: {}",
                &text[..text.len().min(1500)]
            ));
        }
    }
    assert!(bad.is_empty(), "{bad:#?}");
}

/// `class_intake_person_is_no_producer` (debt9-fix PX-PERSON): a question name that resolves only to a Person (`How did Orla
/// Penvane's notes get into Tidepool Store?`) is neither a producer nor a destination, so the person's own edges are never walked
/// as an intake path. Six forms: the person's staged edge and fact edge, the edge written the other way, the person's alias, the
/// name in lower case, the person beside an unregistered producer (the producer's path is still found); 0 / 5 / 30 unrelated
/// producers whose intermediates feed the same destination.
#[test]
fn class_intake_person_is_no_producer() {
    let people = "INSERT INTO entities (entity_id, type_id, name) VALUES ('cael-morrow', 'Person', 'Cael Morrow'); \
        INSERT INTO entity_aliases (entity_id, alias) VALUES ('cael-morrow', 'CMW');";
    let path = |a: &str, b: &str| {
        fact("pz", a, "uses", "ledger-relay", "link", "2030-03-10")
            + &fact("zy", "ledger-relay", "uses", b, "link", "2030-03-10")
    };
    // (form, edges, groups, the intermediate wanted: empty = none)
    let forms: [(&str, String, Value, &str); 6] = [
        (
            "a person's fact edge",
            path("orla-penvane", "tidepool-store"),
            groups(&[&["orla penvane"], &["TPS"]]),
            "",
        ),
        (
            "a person's staged edge",
            staged(
                "xz",
                ("Orla Penvane", "orla-penvane"),
                "uses",
                ("ledger-relay", "ledger-relay"),
                "link",
                "2030-03-10",
            ) + &fact(
                "zy",
                "ledger-relay",
                "uses",
                "tidepool-store",
                "link",
                "2030-03-10",
            ),
            groups(&[&["orla penvane"], &["tidepool store"]]),
            "",
        ),
        (
            "the edge the other way",
            fact(
                "pz",
                "ledger-relay",
                "depends_on",
                "cael-morrow",
                "link",
                "2030-03-10",
            ) + &fact(
                "zy",
                "ledger-relay",
                "uses",
                "tidepool-store",
                "link",
                "2030-03-10",
            ),
            groups(&[&["cael morrow"], &["TPS"]]),
            "",
        ),
        (
            "the person's alias",
            path("cael-morrow", "tidepool-store"),
            groups(&[&["cmw"], &["TPS"]]),
            "",
        ),
        (
            "lower case",
            path("cael-morrow", "tidepool-store"),
            groups(&[&["cael morrow"], &["tidepool store"]]),
            "",
        ),
        (
            "a person beside an unregistered producer",
            path("orla-penvane", "tidepool-store")
                + &staged(
                    "xq",
                    ("Quill Forge Exchange", ""),
                    "uses",
                    ("ledger-relay", "ledger-relay"),
                    "link",
                    "2030-03-10",
                ),
            groups(&[&["orla penvane"], &["QFX", "quill forge exchange"], &["TPS"]]),
            "ledger-relay",
        ),
    ];
    let mut bad = Vec::new();
    for grow in [0usize, 5, 30] {
        for (what, edges, g, want) in &forms {
            let dir = tempfile::tempdir().unwrap();
            let tks = workspace(dir.path());
            put(
                &tks,
                "link",
                "2030-03-10",
                "design",
                "Producers and their intake.",
            );
            let mut sql = ENTITIES.to_string() + people + edges;
            for u in 0..grow {
                put(&tks, &format!("u{u:02}"), "2030-02-01", "mail", "Other intake.");
                sql += &format!(
                    "INSERT INTO entities (entity_id, type_id, name) VALUES ('relay-{u}', 'Service', 'Relay Number {u}');"
                );
                sql += &staged(
                    &format!("ua{u}"),
                    (&format!("Producer Number {u}"), ""),
                    "uses",
                    (&format!("relay-{u}"), &format!("relay-{u}")),
                    &format!("u{u:02}"),
                    "2030-02-01",
                );
                sql += &fact(
                    &format!("ub{u}"),
                    &format!("relay-{u}"),
                    "uses",
                    "tidepool-store",
                    &format!("u{u:02}"),
                    "2030-02-01",
                );
            }
            run(&tks, &sql);
            let got = ask(&tks, g, "2030-12-31");
            if got.0 != *want {
                bad.push(format!("+{grow} `{what}`: {got:?}, want {want:?}"));
            }
        }
    }
    assert!(bad.is_empty(), "{bad:#?}");
}
