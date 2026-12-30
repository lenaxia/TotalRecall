use serde_json::json;

#[test]
fn a_rebuild_replays_the_registry_and_a_second_run_changes_nothing() {
    let d = tempfile::tempdir().unwrap();
    let mut pol = tks_workspace::WorkspacePolicies::default();
    pol.auto_promotion.enabled = false;
    let seed = json!({"persons": {"ada": {"type": "Person", "name": "Ada Lindqvist", "aliases": ["Ada"]}}});
    let ws =
        tks_workspace::Workspace::create(d.path(), Some("t"), Some(pol), None, false, Some(&seed)).unwrap();
    ws.append_registry(
        &[json!({"status": "alias", "surface": "A. Lindqvist", "entity_id": "ada"})],
        None,
    )
    .unwrap();
    let r = crate::rebuild::rebuild(d.path(), "2026-12-14T00:00:00Z", false).unwrap();
    assert_eq!(r.counts["entities"], json!(1));
    let dump = |ws: &tks_workspace::Workspace| {
        let st = ws.open_store_raw(true).unwrap();
        tks_store::statedump::canonical_json(&tks_store::statedump::logical_state(&st).unwrap())
    };
    let first = dump(&ws);
    assert!(first.contains("A. Lindqvist"));
    crate::rebuild::rebuild(d.path(), "2026-12-14T00:00:00Z", true).unwrap();
    assert_eq!(dump(&ws), first);
    assert!(crate::rebuild::rebuild(d.path(), "yesterday", false).is_err());
}
