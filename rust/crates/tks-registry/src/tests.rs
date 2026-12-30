use crate::events::{keys, live};
use crate::log::{legacy_id, parse, reverted_ids, stamp};
use serde_json::json;

#[test]
fn stamp_adds_the_envelope_last_and_keeps_given_keys() {
    let ev = json!({"status": "alias", "surface": "Ada", "entity_id": "ent_ada"});
    let out = stamp(&[ev], 3, Some("ada-brook"), "2026-12-14T00:00:00Z").unwrap();
    let keys: Vec<&str> = out[0].keys().map(String::as_str).collect();
    assert_eq!(
        keys,
        [
            "status",
            "surface",
            "entity_id",
            "event_id",
            "actor",
            "decided_at"
        ]
    );
    assert_eq!(out[0]["actor"], json!("ada-brook"));
    let auto = stamp(
        &[json!({"status": "auto_decision", "created_at": "x"})],
        1,
        Some("ada-brook"),
        "now",
    )
    .unwrap();
    assert_eq!(auto[0]["actor"], json!("auto"));
    assert_eq!(auto[0]["decided_at"], json!("x"));
}

#[test]
fn a_reverted_revert_names_nothing() {
    let lines = [
        r#"{"status": "alias", "surface": "A", "entity_id": "e", "event_id": "rev-1"}"#,
        r#"{"status": "revert", "reverts": ["rev-1"], "event_id": "rev-2"}"#,
        r#"{"status": "revert", "reverts": ["rev-2"], "event_id": "rev-3"}"#,
    ];
    let evs = parse(lines, true).unwrap();
    let rv = reverted_ids(&evs);
    assert!(rv.contains("rev-2") && !rv.contains("rev-1"));
    assert_eq!(live(&evs).len(), 1);
    let (r, w) = keys(&evs[0].ev);
    assert!(r.contains("entity:e") && w.contains("alias:a"));
    assert!(legacy_id(1, "x").unwrap().starts_with("rev-"));
}
