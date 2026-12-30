//! Differential driver of the read views: `hist_jsonl DB CORPUS_DIR`, one JSON request per stdin line (`{"op": "facts.history", "args":
//! {...}}`), one JSON answer per stdout line (`{"ok": result}` or `{"error": {code, message, details}}`, and `ms`).

use serde_json::{Map, Value, json};
use std::io::{BufRead, Write};
use std::path::Path;
use tks_engine::read::{Retriever, provenance_of};
use tks_store::SqliteStore;

#[allow(clippy::too_many_lines)]
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let (Some(db), Some(corpus)) = (a.get(1), a.get(2)) else {
        eprintln!("usage: hist_jsonl DB CORPUS_DIR");
        std::process::exit(2);
    };
    let store = match SqliteStore::open_read_only(db) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("open: {e}");
            std::process::exit(1);
        }
    };
    let _ = tks_commitment_fix::register_hooks();
    let mut out = std::io::stdout().lock();
    for line in std::io::stdin().lock().lines().map_while(Result::ok) {
        let Ok(req) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        let args: Map<String, Value> = req
            .get("args")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        let t0 = std::time::Instant::now();
        let res = (|| -> Result<Value, tks_core::Error> {
            let prov = provenance_of(&store)?;
            let rt = Retriever::new(&store, Some(Path::new(corpus)), &prov)?;
            match req.get("op").and_then(Value::as_str).unwrap_or("") {
                "facts.history" => tks_history::facts_history(&rt, &args),
                "facts.search" => {
                    let mut kw = args.clone();
                    let text = kw
                        .shift_remove("text")
                        .and_then(|v| v.as_str().map(str::to_string))
                        .unwrap_or_default();
                    tks_engine::read::search(&rt, &text, &Value::Object(kw))
                }
                "commitments.query" => tks_engine::read::commitments_query(&rt, &Value::Object(args.clone())),
                "entities.get" => tks_history::entities_get(&rt, &args),
                "entities.search" => tks_history::entities_search(&rt, &args),
                "format_entity" => {
                    tks_history::entities_get(&rt, &args).map(|v| json!(tks_history::format_entity(&v, 80)))
                }
                "format_timeline" => {
                    tks_history::facts_timeline(&rt, &args).map(|v| json!(tks_history::format_timeline(&v)))
                }
                "format_entity_search" => tks_history::entities_search(&rt, &args)
                    .map(|v| json!(tks_history::format_entity_search(&v))),
                "graph.neighbourhood" => tks_history::graph_neighbourhood(&rt, &args),
                "graph.path" => tks_history::graph_path(&rt, &args),
                "graph.export" => tks_history::graph_export(&rt, &args),
                "format_neighbourhood" => tks_history::graph_neighbourhood(&rt, &args)
                    .map(|v| json!(tks_history::format_neighbourhood(&v, 80))),
                "format_path" => {
                    tks_history::graph_path(&rt, &args).map(|v| json!(tks_history::format_path(&v)))
                }
                "facts.timeline" => tks_history::facts_timeline(&rt, &args),
                "_retriever" => {
                    Ok(json!({"entities": rt.names.len(), "ms": t0.elapsed().as_secs_f64() * 1000.0}))
                }
                "documents.list" => {
                    tks_engine::read::documents_list(&rt.catalog, &Value::Object(args.clone()))
                }
                "_sx1" => tks_engine::read::sx1_check(&rt),
                "_index" => {
                    let t = std::time::Instant::now();
                    let n = rt.search_index().map(tks_engine::read::SearchIndex::len)?;
                    let a = t.elapsed().as_secs_f64();
                    let t = std::time::Instant::now();
                    let m = tks_history::mention::build(&rt);
                    Ok(
                        json!({"index_rows": n, "index_s": a, "mentions_docs": m.n_docs(), "mentions_s": t.elapsed().as_secs_f64()}),
                    )
                }
                "facts.ask" => tks_history::facts_ask(&rt, &args),
                "facts.query" => tks_engine::retrieve::search(
                    &rt,
                    args.get("text").and_then(Value::as_str).unwrap_or(""),
                    &tks_engine::retrieve::QueryArgs::default(),
                ),
                "documents.diff" => tks_history::documents_diff(&rt, &args),
                "revision_page" => {
                    let g = |k: &str| args.get(k).cloned().unwrap_or(Value::Null);
                    let page = tks_history::revision_page(
                        &rt,
                        g("text").as_str().unwrap_or(""),
                        &g("doc"),
                        &g("revision"),
                        &g("as_of"),
                        8,
                    );
                    if args.get("format").is_some() {
                        page.map(|v| json!(tks_history::format_revision_page(&v)))
                    } else {
                        page
                    }
                }
                "format_history" => {
                    tks_history::facts_history(&rt, &args).map(|v| json!(tks_history::format_history(&v)))
                }
                other => Err(tks_core::Error::new(
                    tks_core::ErrorCode::InvalidRequest,
                    format!("unknown op {other}"),
                )),
            }
        })();
        let ms = t0.elapsed().as_secs_f64() * 1000.0;
        let v = match res {
            Ok(v) => json!({"ok": v, "ms": ms}),
            Err(e) => {
                json!({"error": {"code": e.code.as_str(), "message": e.message, "details": e.details}, "ms": ms})
            }
        };
        let _ = writeln!(out, "{v}");
    }
}
