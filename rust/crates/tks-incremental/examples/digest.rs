//! `cargo run -p tks-incremental --example digest -- ROOT`: the digest of `ROOT/passes/doc1` with the fixed inputs of the
//! differential check against `tks.incremental.input_digest`.
fn main() {
    let root = std::path::PathBuf::from(std::env::args().nth(1).unwrap_or_default());
    let doc = root.join("passes").join("doc1");
    let meta = serde_json::json!({"date": "2026-01-01", "flags": ["z", "a"]});
    let cfg = serde_json::json!({"chunk_target": 1});
    let i = tks_incremental::DigestInput {
        doc_id: "doc1",
        sha: "s",
        revision: 1,
        meta: &meta,
        cfg: &cfg,
        derive: true,
        derive_rule_version: None,
        doc_dir: &doc,
    };
    println!("{}", tks_incremental::input_digest(&i));
}
