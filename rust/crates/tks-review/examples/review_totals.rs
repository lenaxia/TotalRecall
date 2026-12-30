//! `cargo run --release -p tks-review --example review_totals -- WORKSPACE_DIR`: the open review items of a workspace (RB-1: blocking,
//! dormant, expired, settled; by kind), read only. A measuring tool for the review bound.
fn main() -> Result<(), String> {
    let dir = std::env::args()
        .nth(1)
        .ok_or("usage: review_totals WORKSPACE_DIR")?;
    let ws =
        tks_workspace::Workspace::open(std::path::Path::new(&dir), true, None).map_err(|e| e.to_string())?;
    let tks = tks_engine::facade::Tks::open(ws, true).map_err(|e| e.message)?;
    let t = tks_review::pack::totals(&tks.store, &tks.ws).map_err(|e| e.to_string())?;
    println!("{}", serde_json::to_string_pretty(&t).map_err(|e| e.to_string())?);
    Ok(())
}
