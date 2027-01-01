//! D29 (WP18), class `class_history_answers_the_requested_view`: `facts.history` answers with `view` set to the view it was asked for
//! (`slot`, `slips`, `owners`, `decisions`; `slot` when none is given), as the first key, whatever the arguments and the data: no
//! `owner_history` for `owners`, no missing key for `slot`. The text view renders each answer as its own view. Invented names, years
//! 2029-2031; a corpus-growth variant adds unrelated subjects.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::too_many_lines,
    clippy::needless_pass_by_value
)] // a test fails by panicking; variant tables

use crate::{facts_history, format_history};
use serde_json::{Map, Value, json};
use tks_engine::read::{Provenance, Retriever};
use tks_store::{OpenMode, SqliteStore, Store};

fn fact(
    subject: &str,
    pred: &str,
    object: &str,
    object_entity: Option<&str>,
    from: &str,
    doc: &str,
) -> Value {
    json!({"subject": subject, "predicate": pred, "qualifiers": {}, "object": object, "object_entity_id": object_entity,
        "valid_from": from, "valid_to": null, "observed_at": from, "ingested_at": "2031-12-31T00:00:00Z",
        "assertion_mode": "FORWARD_DECISION", "time_resolution": "EXPLICIT_DATE", "source_fidelity": "STT_SUMMARY",
        "source_doc": doc, "source_spans": [format!("{subject} {pred} {object}.")], "extractor_ver": "t@1",
        "supersedes": null, "date_basis": null, "date_confidence": null})
}

/// A store with `extra` unrelated subjects beside the two the questions name.
fn store(extra: usize) -> SqliteStore {
    let s = SqliteStore::open(":memory:", OpenMode::ReadWrite, "2031-12-31T00:00:00Z").unwrap();
    s.add_entity("orrery", "Project", "Orrery", &["Orrery".to_string()])
        .unwrap();
    s.add_entity("vantel", "Service", "Vantel", &["Vantel".to_string()])
        .unwrap();
    s.add_entity("team-sable", "Team", "Team Sable", &["Team Sable".to_string()])
        .unwrap();
    s.add_entity("team-ochre", "Team", "Team Ochre", &["Team Ochre".to_string()])
        .unwrap();
    for (i, (obj, from)) in [
        ("2029-06-30", "2029-03-02"),
        ("2029-09-15", "2029-05-11"),
        ("2030-01-20", "2029-08-03"),
    ]
    .iter()
    .enumerate()
    {
        s.ingest_fact(&fact(
            "orrery",
            "target_date",
            obj,
            None,
            from,
            &format!("orrery-{i}.md"),
        ))
        .unwrap();
    }
    s.ingest_fact(&fact(
        "team-sable",
        "owns",
        "Vantel",
        Some("vantel"),
        "2030-02-01",
        "own-1.md",
    ))
    .unwrap();
    s.ingest_fact(&fact(
        "team-ochre",
        "owns",
        "Vantel",
        Some("vantel"),
        "2030-07-09",
        "own-2.md",
    ))
    .unwrap();
    for k in 0..extra {
        let p = format!("noise-{k}");
        s.add_entity(&p, "Project", &format!("Noise {k}"), &[]).unwrap();
        s.ingest_fact(&fact(
            &p,
            "target_date",
            "2031-03-01",
            None,
            "2030-10-10",
            &format!("n-{k}.md"),
        ))
        .unwrap();
    }
    s
}

fn kw(v: &Value) -> Map<String, Value> {
    v.as_object().unwrap().clone()
}

#[test]
fn class_history_answers_the_requested_view() {
    let calls: Vec<(Option<&str>, Value)> = vec![
        (None, json!({"text": "Orrery"})),
        (
            Some("slot"),
            json!({"view": "slot", "text": "Orrery", "predicate": "target_date"}),
        ),
        (
            Some("slot"),
            json!({"view": "slot", "text": "Orrery", "as_of": "2029-06-01", "limit": 1}),
        ),
        (
            Some("slot"),
            json!({"view": "slot", "text": "Vantel", "predicate": "status"}),
        ),
        (Some("slips"), json!({"view": "slips"})),
        (
            Some("slips"),
            json!({"view": "slips", "text": "Orrery", "since": "2029-01-01", "until": "2031-12-31"}),
        ),
        (Some("owners"), json!({"view": "owners"})),
        (
            Some("owners"),
            json!({"view": "owners", "text": "Vantel", "as_of": "2030-12-31"}),
        ),
        (Some("owners"), json!({"view": "owners", "limit": 1, "offset": 1})),
        (Some("decisions"), json!({"view": "decisions"})),
        (
            Some("decisions"),
            json!({"view": "decisions", "text": "Orrery", "only_changed": true}),
        ),
    ];
    for extra in [0, 12] {
        let s = store(extra);
        let prov = Provenance::default();
        let rt = Retriever::new(&s, None, &prov).unwrap();
        for (want, args) in &calls {
            let r = facts_history(&rt, &kw(args)).unwrap_or_else(|e| panic!("{args}: {e:?}"));
            let want = want.unwrap_or("slot");
            assert_eq!(r["view"], json!(want), "extra {extra} {args}: {r}");
            assert_eq!(
                r.as_object().unwrap().keys().next().map(String::as_str),
                Some("view"),
                "extra {extra} {args}: view is the first key"
            );
            // the text view renders it as that view: a slot heading names the subject, a change list counts its changes
            let text = format_history(&r);
            match want {
                "slips" | "owners" => assert!(text.contains(" change(s) of "), "{args}: {text}"),
                "decisions" => assert!(!text.contains(" change(s) of "), "{args}: {text}"),
                _ => assert!(!text.is_empty(), "{args}"),
            }
        }
        // the owner changes are still found under the requested name
        let r = facts_history(&rt, &kw(&json!({"view": "owners", "text": "Vantel"}))).unwrap();
        assert!(r["total"].as_u64().unwrap_or(0) >= 1, "{r}");
        // near misses: an unknown view is still refused, a view of the wrong type too
        for bad in [
            json!({"view": "owner_history"}),
            json!({"view": "owner"}),
            json!({"view": 3}),
        ] {
            assert!(facts_history(&rt, &kw(&bad)).is_err(), "{bad}");
        }
    }
}
