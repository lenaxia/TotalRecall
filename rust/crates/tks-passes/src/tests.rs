//! Smoke tests of the reconcile engine and the derive projection (the byte-for-byte checks against the reference are the
//! conformance cases `passes_reconcile.merge_facts` and the equivalence runs of `docs/archive/RUST_HISTORY.md (rustI)`).

use crate::reconcile::reconcile;
use serde_json::{Value, json};
use tks_tasks::PassConfig;

fn chunks_of(text: &str) -> Vec<Value> {
    let cfg = PassConfig::default().chunk_config();
    let plan = tks_chunker::chunk_document(text, &cfg, &[]);
    let v = serde_json::to_value(&plan).unwrap();
    v["chunks"].as_array().cloned().unwrap_or_default()
}

fn fact(subject: &str, predicate: &str, object: &str, quote: &str) -> Value {
    json!({"subject": subject, "predicate": predicate, "object": object, "quote": quote, "qualifiers": {},
           "assertion_mode": "OBSERVATION", "object_kind": "entity"})
}

#[test]
fn an_exact_duplicate_is_dropped_and_both_sources_are_kept() {
    let text = "Priya owns the sync engine. Priya owns the sync engine.\n";
    let q = "Priya owns the sync engine.";
    let stored = vec![
        json!({"stage": "pass2", "chunk": "c001", "response": {"facts": [fact("Priya", "owns", "sync-engine", q)], "records": []}}),
        json!({"stage": "pass3", "chunk": "c001", "response": {"facts": [fact("Priya", "owns", "sync-engine", q)], "records": []}}),
    ];
    let r = reconcile(text, &chunks_of(text), &stored, None, None);
    assert_eq!(r.facts().len(), 1);
    assert_eq!(r.value["stats"]["exact_duplicates_dropped"], json!(1));
    assert_eq!(r.facts()[0]["sources"], json!(["pass2:c001", "pass3:c001"]));
}

#[test]
fn two_objects_of_a_single_valued_predicate_conflict_but_a_set_predicate_does_not() {
    let text = "Status is green. Status is red. Priya uses A. Priya uses B.\n";
    let single = vec![json!({"stage": "pass2", "chunk": "c001", "response": {"facts": [
        fact("svc", "status", "green", "Status is green."), fact("svc", "status", "red", "Status is red.")], "records": []}})];
    let r = reconcile(text, &chunks_of(text), &single, None, None);
    assert_eq!(r.value["stats"]["conflict_items"], json!(2));
    let set = vec![json!({"stage": "pass2", "chunk": "c001", "response": {"facts": [
        fact("priya", "uses", "a", "Priya uses A."), fact("priya", "uses", "b", "Priya uses B.")], "records": []}})];
    let r = reconcile(text, &chunks_of(text), &set, None, None);
    assert_eq!(r.value["stats"]["conflict_items"], json!(0));
}

#[test]
fn an_unreadable_stored_item_is_rejected_not_fatal() {
    let text = "Priya owns the sync engine.\n";
    let stored =
        vec![json!({"stage": "pass2", "chunk": "c001", "response": {"facts": [5], "records": ["x"]}})];
    let r = reconcile(text, &chunks_of(text), &stored, None, None);
    assert_eq!(r.facts().len(), 0);
    assert_eq!(r.value["rejected"].as_array().map(Vec::len), Some(2));
}

fn fact_of(subject: &str, predicate: &str, object: &str, quote: &str) -> Value {
    json!({"subject": subject, "predicate": predicate, "object": object, "quote": quote, "qualifiers": {},
           "assertion_mode": "OBSERVATION", "object_kind": "value", "time_resolution": "DEFAULTED_TO_OBSERVED",
           "valid_from": "2026-09-20", "supersedes": null})
}

fn one_chunk(facts: &[Value]) -> Vec<Value> {
    vec![json!({"stage": "pass2", "chunk": "c001", "response": {"facts": facts, "records": []}})]
}

const TDATE_TEXT: &str = "Source: weekly\nDate: 2026-09-20\n\nOrchard operations\n\nThe cider press overhaul will finish on 2026-10-30. \
The cider press overhaul now slips to 2026-11-30.\n\nPruning of block 4 completes on 11/30. Pruning of block 4 completes on November 30th.\n\
Frost cover install finishes on 2026-10-15. Frost cover installation is blocked.\n";

#[test]
fn two_surfaces_of_one_registered_entity_are_one_subject() {
    let stored = one_chunk(&[
        fact_of(
            "Cider press overhaul",
            "target_date",
            "2026-10-30",
            "The cider press overhaul will finish on 2026-10-30",
        ),
        fact_of(
            "Press",
            "target_date",
            "2026-11-30",
            "The cider press overhaul now slips to 2026-11-30",
        ),
    ]);
    let meta = json!({"date": "2026-09-20", "file": "orchard.md", "type": "NOTE"});
    let chunks = chunks_of(TDATE_TEXT);
    let none = reconcile(TDATE_TEXT, &chunks, &stored, Some(&meta), None);
    assert_eq!(
        none.value["stats"]["conflict_items"],
        json!(0),
        "different loose keys: no relation"
    );
    let resolve = |s: &str| {
        matches!(s.to_lowercase().as_str(), "cider press overhaul" | "press").then(|| "ent_press".to_string())
    };
    let with = reconcile(TDATE_TEXT, &chunks, &stored, Some(&meta), Some(&resolve));
    assert_eq!(with.value["stats"]["conflict_items"], json!(2));
    assert_eq!(with.facts()[0]["conflict_with"], json!(["F2"]));
}

#[test]
fn one_day_written_two_ways_is_one_fact_with_both_quotes() {
    let mut second = fact_of(
        "Pruning of block 4",
        "target_date",
        "",
        "Pruning of block 4 completes on November 30th",
    );
    second["object"] = Value::Null;
    second["object_raw"] = json!("November 30th");
    let mut first = fact_of(
        "Pruning of block 4",
        "target_date",
        "11/30",
        "Pruning of block 4 completes on 11/30",
    );
    first["object_raw"] = json!("11/30");
    for f in [&mut first, &mut second] {
        f["date_direction"] = json!("future");
    }
    let meta = json!({"date": "2026-09-20", "file": "orchard.md", "type": "NOTE"});
    let r = reconcile(
        TDATE_TEXT,
        &chunks_of(TDATE_TEXT),
        &one_chunk(&[first, second]),
        Some(&meta),
        None,
    );
    assert_eq!(r.facts().len(), 1);
    assert_eq!(r.facts()[0]["object"], json!("11/30"));
    assert_eq!(
        r.facts()[0]["evidence_quotes"],
        json!([
            "Pruning of block 4 completes on 11/30",
            "Pruning of block 4 completes on November 30th"
        ])
    );
    assert_eq!(r.value["stats"]["merged_with_evidence"], json!(1));
    assert_eq!(r.value["stats"]["near_duplicates_merged"], json!(1));
}

#[test]
fn subjects_that_only_share_words_are_related_not_in_conflict() {
    let stored = one_chunk(&[
        fact_of(
            "Frost cover install",
            "status",
            "done",
            "Frost cover install finishes on 2026-10-15",
        ),
        fact_of(
            "Frost cover installation",
            "status",
            "blocked",
            "Frost cover installation is blocked",
        ),
    ]);
    let r = reconcile(TDATE_TEXT, &chunks_of(TDATE_TEXT), &stored, None, None);
    assert_eq!(r.value["stats"]["conflict_items"], json!(0));
    assert_eq!(r.value["stats"]["related_subject_items"], json!(2));
    assert_eq!(r.facts()[0]["related_subject"], json!(["F2"]));
    assert!(r.facts()[0].get("conflict").is_none());
    // the two tdate2 counters are part of the stats even at 0, in the reference's position (before the output counts)
    let keys: Vec<&String> = r.value["stats"].as_object().unwrap().keys().collect();
    assert_eq!(
        keys[5..],
        [
            "status_guard_dropped",
            "related_subject_items",
            "merged_with_evidence",
            "output_facts",
            "output_records"
        ]
    );
}

#[test]
fn derive_rule_version_3_projects_owns_only_and_counts_the_rest() {
    let text = "# Theatre season board\n\n| task | owner | status | due |\n|---|---|---|---|\n| Build the revolving stage | Odile | in progress | 2026-10-12 |\n";
    let meta = json!({"age": "recent", "date": "2026-09-20", "file": "season.md", "type": "DESIGN_DOC"});
    let rec = json!({"kind": "milestone", "owner": "Odile", "subject": "revolving stage", "text": "Build the revolving stage",
                     "quote": "| Build the revolving stage | Odile | in progress | 2026-10-12 |", "status": "open",
                     "due": "2026-10-12", "due_raw": null, "date_direction": null, "sources": ["pass2:c001"]});
    let chunks = chunks_of(text);
    let run = |v: i64| {
        crate::derive::with_rule_version(Some(v), || {
            crate::derive::derive(
                text,
                &meta,
                &chunks,
                &json!([rec.clone()]),
                &json!([]),
                Some(&json!([])),
                None,
            )
        })
    };
    let v3 = run(3);
    assert_eq!(v3.rule_version, 3);
    assert!(
        v3.facts
            .iter()
            .all(|f| f["predicate"] == json!("owns") && f["derive_rule_version"] == json!(3))
    );
    assert_eq!(v3.skipped.get("status:v3_not_projected"), Some(&json!(1)));
    assert_eq!(v3.skipped.get("target_date:v3_not_projected"), Some(&json!(1)));
    let v2 = run(2);
    assert!(
        v2.facts.iter().any(|f| f["predicate"] == json!("target_date")),
        "version 2 still projects the date"
    );
    assert!(!v2.skipped.keys().any(|k| k.ends_with("v3_not_projected")));
}
