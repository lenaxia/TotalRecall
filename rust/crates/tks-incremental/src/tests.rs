use super::*;

#[test]
fn union_keeps_foreign_items_first_and_own_new_items_after() {
    let foreign = vec![json!({"facts": [{"a": 1}], "unresolved_mentions": []})];
    let own = json!({"facts": [{"a": 1}, {"b": 2}], "unresolved_mentions": ["X"], "extra": 1});
    let u = union_entry(&foreign, &own, "responses");
    assert_eq!(
        u,
        json!({"facts": [{"a": 1}, {"b": 2}], "unresolved_mentions": ["X"], "extra": 1})
    );
    assert_eq!(union_entry(&[], &own, "responses"), own);
}

#[test]
fn digest_sorts_files_by_path_parts() {
    let d = tempfile::tempdir().unwrap();
    let doc = d.path().join("passes").join("doc1");
    std::fs::create_dir_all(doc.join("a")).unwrap();
    std::fs::write(doc.join("a").join("b"), "x").unwrap();
    std::fs::write(doc.join("a-b"), "y").unwrap();
    std::fs::write(doc.join("reconciled.json"), "{}").unwrap();
    let meta = json!({"date": "2026-01-01", "flags": ["z", "a"]});
    let cfg = json!({"chunk_target": 1});
    let i = DigestInput {
        doc_id: "doc1",
        sha: "s",
        revision: 1,
        meta: &meta,
        cfg: &cfg,
        derive: true,
        derive_rule_version: None,
        doc_dir: &doc,
    };
    let a = input_digest(&i);
    std::fs::write(doc.join("reconciled.json"), "{\"x\": 1}").unwrap();
    assert_eq!(input_digest(&i), a, "an output file is not an input");
    std::fs::write(doc.join("a-b"), "z").unwrap();
    assert_ne!(input_digest(&i), a);
}
