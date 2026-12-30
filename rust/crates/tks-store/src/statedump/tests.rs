use super::*;
use crate::{OpenMode, SqliteStore};
use serde_json::json;

fn mem() -> SqliteStore {
    SqliteStore::open(":memory:", OpenMode::ReadWrite, "2026-12-09T00:00:00Z").unwrap()
}

#[test]
fn empty_database_dumps_eight_empty_lists() {
    let s = mem();
    let text = canonical_json(&logical_state(&s).unwrap());
    assert_eq!(
        text,
        "{\n \"auto_decisions\": [],\n \"clarification_answers\": [],\n \"dismissed_claims\": [],\n \"entities\": [],\n \
         \"entity_aliases\": [],\n \"external_refs\": [],\n \"ignore_surfaces\": [],\n \"retypes\": []\n}"
    );
}

#[test]
fn rows_are_sorted_and_clarification_kind_is_masked() {
    let s = mem();
    s.add_entity("b", "Person", "B", &["z".into(), "a".into()])
        .unwrap();
    s.add_entity("a", "Service", "A", &[]).unwrap();
    s.resolve_clarification("Foo", "alias", Some("a"), Some("Service"), "t")
        .unwrap();
    s.resolve_clarification("Bar", "new_entity", Some("bar"), Some("Project"), "t")
        .unwrap();
    let st = logical_state(&s).unwrap();
    let ids: Vec<&str> = st["entities"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["entity_id"].as_str().unwrap())
        .collect();
    assert_eq!(ids, ["a", "b", "bar"]);
    assert_eq!(
        st["clarification_answers"][0],
        json!({"id": "2c26b46b68ffc68f", "surface": "foo", "status": "alias", "entity_id": "a", "kind": null})
    );
    assert_eq!(
        st["clarification_answers"][1],
        json!({"id": "fcde2b2edba56bf4", "surface": "bar", "status": "new_entity", "entity_id": "bar", "kind": "Project"})
    );
}

#[test]
fn auto_decision_json_columns_are_parsed_and_confidence_is_q3() {
    let s = mem();
    s.insert_auto_decision(&crate::AutoDecisionRow {
        decision_id: "d1".into(),
        surface_key: "ta".into(),
        surface: "TA".into(),
        confidence: Some(0.924),
        evidence: json!([{"doc": "x", "strength": 0.92}]),
        rule: json!({}),
        created_at: "t".into(),
        state: "auto".into(),
        touched: json!({"facts": [], "entity": null}),
        ..Default::default()
    })
    .unwrap();
    s.insert_auto_decision(&crate::AutoDecisionRow {
        decision_id: "d2".into(),
        surface_key: "h".into(),
        surface: "H".into(),
        state: "held".into(),
        ..Default::default()
    })
    .unwrap();
    let st = logical_state(&s).unwrap();
    let rows = st["auto_decisions"].as_array().unwrap();
    assert_eq!(rows.len(), 1, "held rows are not dumped");
    assert_eq!(rows[0]["confidence"], json!(924));
    assert_eq!(rows[0]["evidence_json"][0]["strength"], json!(0.92));
}
