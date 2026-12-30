//! `cargo run --release -p tks-review --example review_reference -- WORKSPACE_DIR`: the review groups DN-1 keeps out of the daily
//! review (named in one design document only), one line each: `blocking|dormant <TAB> head <TAB> members <TAB> documents`, where
//! `blocking` means the item would block an answer and is now dormant for that reason alone. Read only. A measuring tool for DN-1.
fn main() -> Result<(), String> {
    let dir = std::env::args()
        .nth(1)
        .ok_or("usage: review_reference WORKSPACE_DIR")?;
    let ws =
        tks_workspace::Workspace::open(std::path::Path::new(&dir), true, None).map_err(|e| e.to_string())?;
    let tks = tks_engine::facade::Tks::open(ws, true).map_err(|e| e.message)?;
    let prov = tks_engine::read::provenance_of(&tks.store).map_err(|e| e.to_string())?;
    let rt = tks_engine::read::Retriever::new(&tks.store, Some(&tks.ws.corpus_dir), &prov)
        .map_err(|e| e.to_string())?;
    let a = tks_review::bound::assess(&tks.store, &tks.ws, &rt).map_err(|e| e.to_string())?;
    let refs = tks_review::bound::reference_groups(&tks.store, &tks.ws, &a.st).map_err(|e| e.to_string())?;
    for x in &a.items {
        let Some(gi) = x.group.filter(|gi| refs.contains(gi)) else {
            continue;
        };
        let g = &a.st.groups[gi];
        let docs: Vec<&str> = g.docs.iter().map(String::as_str).collect();
        println!(
            "{}\t{}\t{}\t{}",
            if x.blocks.is_empty() {
                "dormant"
            } else {
                "blocking"
            },
            g.head,
            g.members.join(" / "),
            docs.join(",")
        );
    }
    Ok(())
}
