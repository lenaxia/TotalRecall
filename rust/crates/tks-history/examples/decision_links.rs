//! `cargo run --release -p tks-history --example decision_links -- WORKSPACE_DIR [SUBJECT ...]`: every decision supersession link
//! (`decision_links`, all decisions, then each SUBJECT's), one JSON line each: `{scope, old, new, basis, score}`. A measuring tool.
fn main() -> Result<(), String> {
    let mut args = std::env::args().skip(1);
    let dir = args
        .next()
        .ok_or("usage: decision_links WORKSPACE_DIR [SUBJECT ...]")?;
    let ws =
        tks_workspace::Workspace::open(std::path::Path::new(&dir), true, None).map_err(|e| e.to_string())?;
    let tks = tks_engine::facade::Tks::open(ws, true).map_err(|e| e.message)?;
    let prov = tks_engine::read::provenance_of(&tks.store).map_err(|e| e.to_string())?;
    let rt = tks_engine::read::Retriever::new(&tks.store, Some(&tks.ws.corpus_dir), &prov)
        .map_err(|e| e.to_string())?;
    let mut scopes: Vec<Option<String>> = vec![None];
    scopes.extend(args.map(Some));
    for sc in scopes {
        let l = tks_history::views::decision_links(&rt, sc.as_deref()).map_err(|e| e.to_string())?;
        for k in l.by_old.values() {
            println!(
                "{}",
                serde_json::json!({"scope": sc, "old": k.old, "new": k.new, "basis": k.basis, "score": k.score})
            );
        }
    }
    Ok(())
}
