//! `asks_dump WORKSPACE TODAY ARGS_JSON...`: `commitments.asks` of a workspace, one JSON line per argument set (the differential
//! harness of package b; the Python side is `tools/asks_dump.py` run on the same copy).

use std::path::Path;
use std::time::Instant;

use serde_json::{Map, Value};
use tks_engine::read::{Retriever, provenance_of};

fn main() {
    let a: Vec<String> = std::env::args().collect();
    if a.len() < 4 {
        eprintln!("usage: asks_dump WORKSPACE TODAY ARGS_JSON...");
        std::process::exit(2);
    }
    let _ = tks_commitment_fix::register_hooks();
    let _ = tks_engine::read::set_provenance_fn(provenance_fn);
    let ws = match tks_workspace::Workspace::open(Path::new(&a[1]), true, None) {
        Ok(w) => w,
        Err(e) => {
            eprintln!("workspace: {e}");
            std::process::exit(1);
        }
    };
    let store = match ws.open_store_raw(true) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("store: {e}");
            std::process::exit(1);
        }
    };
    let t0 = Instant::now();
    let prov = provenance_of(&store).unwrap_or_else(|e| {
        eprintln!("provenance: {e}");
        std::process::exit(1)
    });
    let rt = Retriever::new(&store, Some(&ws.corpus_dir), &prov).unwrap_or_else(|e| {
        eprintln!("retriever: {e}");
        std::process::exit(1)
    });
    for (i, s) in a[3..].iter().enumerate() {
        let args: Map<String, Value> = serde_json::from_str(s).unwrap_or_default();
        let t = Instant::now();
        let out = match tks_asks::commitments_asks(&rt, &a[2], &args) {
            Ok(v) => v,
            Err(e) => {
                serde_json::json!({"error": {"code": e.code.as_str(), "message": e.message, "details": e.details}})
            }
        };
        eprintln!(
            "call {i}: {:.3} s (since open {:.3} s)",
            t.elapsed().as_secs_f64(),
            t0.elapsed().as_secs_f64()
        );
        println!("{out}");
    }
}

fn provenance_fn(store: &dyn tks_store::Store) -> tks_store::Result<tks_engine::read::Provenance> {
    let m = tks_autopromote::review::provenance_maps(store)?;
    Ok(tks_engine::read::Provenance {
        facts: m.facts,
        records: m.records,
        entities: m.entities,
    })
}
