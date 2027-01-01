//! D29 (WP18), class `class_a_decomposed_ask_names_its_members_and_slots`: a subject-directed `facts.ask` whose slot a cross-slot edge
//! (`supersedes: SLOT:<slot>`) closed answers `DECOMPOSED` with the decomposition shape of `tks_ask.output`: `decomposed_into` (the
//! closed slot) and `members` (each slot carrying the edge, resolved: `who`, `qualifiers`, `as_of`, `source`, oldest first), never
//! the `evidence` list of an undecided slot. Variants: a split into 1-3 milestones, another subject taking over the same object, edges
//! dated apart, facts ingested in another order, and unrelated closed slots added (corpus growth). Near misses: a slot no edge closes,
//! an edge dated after `as_of`, and an edge to another slot, stay `RESOLVED` with no members. Invented names, years 2029-2031.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::too_many_lines,
    clippy::needless_pass_by_value
)] // a test fails by panicking; variant tables

use crate::ask::{Scope, answer};
use serde_json::{Value, json};
use tks_store::{OpenMode, SqliteStore, Store};

#[allow(clippy::too_many_arguments)]
fn fact(
    subject: &str,
    pred: &str,
    quals: Value,
    object: &str,
    oe: Option<&str>,
    from: &str,
    doc: &str,
    sup: Option<&str>,
) -> Value {
    json!({"subject": subject, "predicate": pred, "qualifiers": quals, "object": object, "object_entity_id": oe,
        "valid_from": from, "valid_to": null, "observed_at": from, "ingested_at": "2031-12-31T00:00:00Z",
        "assertion_mode": "FORWARD_DECISION", "time_resolution": "EXPLICIT_DATE", "source_fidelity": "STT_SUMMARY",
        "source_doc": doc, "source_spans": [format!("{subject} {pred} {object}.")], "extractor_ver": "t@1",
        "supersedes": sup, "date_basis": null, "date_confidence": null})
}

fn open() -> SqliteStore {
    let s = SqliteStore::open(":memory:", OpenMode::ReadWrite, "2031-12-31T00:00:00Z").unwrap();
    for (id, ty) in [
        ("orrery", "Project"),
        ("lena", "Person"),
        ("kai", "Person"),
        ("omar", "Person"),
        ("tamsin", "Person"),
    ] {
        s.add_entity(id, ty, id, &[]).unwrap();
    }
    s
}

fn noise(s: &SqliteStore, n: usize) {
    for k in 0..n {
        let p = format!("noise-{k}");
        s.add_entity(&p, "Project", &p, &[]).unwrap();
        s.ingest_fact(&fact(
            &p,
            "target_date",
            json!({}),
            "2030-01-01",
            None,
            "2029-02-01",
            &format!("n{k}a.md"),
            None,
        ))
        .unwrap();
        let sup = format!("SLOT:{p}|target_date|");
        s.ingest_fact(&fact(
            &p,
            "target_date",
            json!({"milestone": "alpha"}),
            "2030-05-05",
            None,
            "2029-09-01",
            &format!("n{k}b.md"),
            Some(&sup),
        ))
        .unwrap();
    }
}

fn ask(s: &SqliteStore, subject: &str, pred: &str, as_of: Option<&str>) -> Value {
    answer(
        Scope {
            store: s,
            docs: None,
            ids: None,
        },
        subject,
        pred,
        as_of,
    )
    .unwrap()
}

fn assert_decomposed(r: &Value, closed: &str, want: &[(&str, Value, &str, &str)], ctx: &str) {
    assert_eq!(r["status"], json!("DECOMPOSED"), "{ctx}: {r}");
    assert_eq!(r["decomposed_into"], json!([closed]), "{ctx}: {r}");
    assert!(r.get("evidence").is_none(), "{ctx}: no evidence list: {r}");
    let m = r["members"]
        .as_array()
        .unwrap_or_else(|| panic!("{ctx}: no members: {r}"));
    let got: Vec<(String, Value, String, String)> = m
        .iter()
        .map(|x| {
            let keys: Vec<&str> = x.as_object().unwrap().keys().map(String::as_str).collect();
            assert_eq!(keys, ["who", "qualifiers", "as_of", "source"], "{ctx}: {x}");
            (
                x["who"].as_str().unwrap().to_string(),
                x["qualifiers"].clone(),
                x["as_of"].as_str().unwrap().to_string(),
                x["source"].as_str().unwrap().to_string(),
            )
        })
        .collect();
    let want: Vec<(String, Value, String, String)> = want
        .iter()
        .map(|(w, q, a, d)| ((*w).to_string(), q.clone(), (*a).to_string(), (*d).to_string()))
        .collect();
    assert_eq!(got, want, "{ctx}");
}

#[test]
fn class_a_decomposed_ask_names_its_members_and_slots() {
    for extra in [0, 9] {
        // a target date split into milestones (the subject's own qualified slots), 1 to 3 of them, ingested in two orders
        let splits: [&[(&str, &str, &str)]; 3] = [
            &[("beta", "2029-11-30", "2029-07-01")],
            &[
                ("beta", "2029-11-30", "2029-07-01"),
                ("ga", "2030-03-31", "2029-07-20"),
            ],
            &[
                ("ga", "2030-03-31", "2029-08-02"),
                ("beta", "2029-12-15", "2029-07-05"),
                ("rc", "2030-01-31", "2029-07-30"),
            ],
        ];
        for (i, split) in splits.iter().enumerate() {
            for reverse in [false, true] {
                let s = open();
                noise(&s, extra);
                let base = fact(
                    "orrery",
                    "target_date",
                    json!({}),
                    "2029-09-30",
                    None,
                    "2029-03-02",
                    "orrery-plan.md",
                    None,
                );
                let mut rows: Vec<Value> = split
                    .iter()
                    .map(|(ms, due, from)| {
                        fact(
                            "orrery",
                            "target_date",
                            json!({"milestone": ms}),
                            due,
                            None,
                            from,
                            &format!("orrery-{ms}.md"),
                            Some("SLOT:orrery|target_date|"),
                        )
                    })
                    .collect();
                rows.insert(0, base);
                if reverse {
                    rows.reverse();
                }
                for r in &rows {
                    s.ingest_fact(r).unwrap();
                }
                let mut want: Vec<(&str, Value, &str, &str)> = split
                    .iter()
                    .map(|(ms, due, from)| (*due, json!({"milestone": ms}), *from, ""))
                    .collect();
                want.sort_by(|a, b| a.2.cmp(b.2));
                let docs: Vec<String> = want
                    .iter()
                    .map(|w| format!("orrery-{}.md", w.1["milestone"].as_str().unwrap()))
                    .collect();
                let want: Vec<(&str, Value, &str, &str)> = want
                    .iter()
                    .zip(&docs)
                    .map(|(w, d)| (w.0, w.1.clone(), w.2, d.as_str()))
                    .collect();
                let ctx = format!("split {i} reverse {reverse} extra {extra}");
                assert_decomposed(
                    &ask(&s, "orrery", "target_date", None),
                    "orrery|target_date|",
                    &want,
                    &ctx,
                );
                assert_decomposed(
                    &ask(&s, "orrery", "target_date", Some("2031-01-01")),
                    "orrery|target_date|",
                    &want,
                    &ctx,
                );
                // near miss: as of a day before the first edge the slot is still open
                let r = ask(&s, "orrery", "target_date", Some("2029-06-01"));
                assert_eq!(r["status"], json!("RESOLVED"), "{ctx} as of 2029-06-01: {r}");
                assert!(
                    r.get("members").is_none() && r.get("decomposed_into").is_none(),
                    "{ctx}: {r}"
                );
            }
        }
        // another subject takes over the same object: the member is the subject that holds it now
        let s = open();
        noise(&s, extra);
        s.ingest_fact(&fact(
            "lena",
            "reports_to",
            json!({}),
            "Omar",
            Some("omar"),
            "2029-02-14",
            "org-1.md",
            None,
        ))
        .unwrap();
        s.ingest_fact(&fact(
            "kai",
            "reports_to",
            json!({}),
            "Omar",
            Some("omar"),
            "2030-04-01",
            "org-2.md",
            Some("SLOT:lena|reports_to|"),
        ))
        .unwrap();
        assert_decomposed(
            &ask(&s, "lena", "reports_to", None),
            "lena|reports_to|",
            &[("kai", json!({}), "2030-04-01", "org-2.md")],
            &format!("takeover extra {extra}"),
        );
        // near misses: a slot no edge closes, and an edge to ANOTHER slot, leave this one resolved
        s.ingest_fact(&fact(
            "tamsin",
            "reports_to",
            json!({}),
            "Lena",
            Some("lena"),
            "2029-05-05",
            "org-3.md",
            None,
        ))
        .unwrap();
        s.ingest_fact(&fact(
            "omar",
            "reports_to",
            json!({}),
            "Tamsin",
            Some("tamsin"),
            "2029-06-06",
            "org-4.md",
            Some("SLOT:kai|status|"),
        ))
        .unwrap();
        for (subj, obj) in [("tamsin", "Lena"), ("omar", "Tamsin")] {
            let r = ask(&s, subj, "reports_to", None);
            assert_eq!(
                (r["status"].clone(), r["answer"].clone()),
                (json!("RESOLVED"), json!(obj)),
                "{subj}: {r}"
            );
            assert!(r.get("members").is_none(), "{subj}: {r}");
        }
    }
}
