//! rustL adapters (stream `l`): the `revisions.*` functions of the area `docrev` (`conformance/runner/adapters_docrev.py` is the Python reference of
//! each). Same fixed signature as the other adapter files.
#![allow(clippy::unnecessary_wraps)]

use serde_json::{Map, Value, json};
use std::collections::BTreeMap;
use tks_core::{Fault, FaultKind};
use tks_engine::facade::Tks;
use tks_engine::revisions::{self, ChunkSpan, MapEntry};
use tks_l1::Dispatcher;
use tks_store::{Store, row_i64, row_str};
use tks_tasks::PassConfig;
use tks_workspace::Workspace;

pub type Adapter = fn(&Value) -> Result<Value, Fault>;

/// `(function id, adapter)` of every function of this file.
pub const ADAPTERS: &[(&str, Adapter)] = &[
    ("revisions.text_hashes", rv_text_hashes),
    ("revisions.new_doc_id", rv_new_doc_id),
    ("revisions.chunk_diff", rv_chunk_diff),
    ("revisions.map_offset", rv_map_offset),
    ("revisions.relations_missing_reused", rv_relations_missing_reused),
    ("revisions.relations_chunk_ids", rv_relations_chunk_ids),
    ("revisions.put_sequence", rv_put_sequence),
    ("revisions.withdrawn", rv_withdrawn),
];

#[must_use]
pub fn lookup(function: &str) -> Option<Adapter> {
    ADAPTERS.iter().find(|(f, _)| *f == function).map(|(_, a)| *a)
}

fn missing(key: &str) -> Fault {
    Fault::new(FaultKind::MissingKey, key.to_string())
}

fn other(e: impl std::fmt::Display) -> Fault {
    Fault::new(FaultKind::Other, e.to_string())
}

fn req_str<'a>(i: &'a Value, key: &str) -> Result<&'a str, Fault> {
    match i.get(key) {
        None => Err(missing(key)),
        Some(Value::String(s)) => Ok(s),
        Some(_) => Err(Fault::invalid_type(format!("{key}: expected str"))),
    }
}

fn strings(v: Option<&Value>) -> Vec<String> {
    v.and_then(Value::as_array)
        .map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect())
        .unwrap_or_default()
}

fn rv_text_hashes(i: &Value) -> Result<Value, Fault> {
    let t = req_str(i, "text")?;
    Ok(json!({"text_sha256": revisions::text_sha256(t), "raw_sha256": revisions::raw_sha256(t)}))
}

fn rv_new_doc_id(i: &Value) -> Result<Value, Fault> {
    Ok(json!(revisions::new_doc_id(req_str(i, "external_key")?)))
}

fn pass_config(i: &Value) -> PassConfig {
    PassConfig::default().with_overrides(i.get("config").unwrap_or(&Value::Null))
}

fn keys_of(text: &str, cfg: &PassConfig) -> Vec<revisions::ChunkKey> {
    let plan = tks_chunker::chunk_document(text, &cfg.chunk_config(), &[]);
    let spans: Vec<ChunkSpan> = plan.chunks.iter().map(ChunkSpan::from_chunk).collect();
    revisions::chunk_keys(text, &spans)
}

fn rv_chunk_diff(i: &Value) -> Result<Value, Fault> {
    let cfg = pass_config(i);
    let d = revisions::diff_chunks(
        &keys_of(req_str(i, "old")?, &cfg),
        &keys_of(req_str(i, "new")?, &cfg),
    );
    let map: Map<String, Value> = d
        .map
        .iter()
        .map(|(k, v)| (k.clone(), json!([v.change, v.from_chunk])))
        .collect();
    Ok(json!({"counts": d.counts(), "map": Value::Object(map), "removed": d.removed}))
}

fn rv_map_offset(i: &Value) -> Result<Value, Fault> {
    let off = i
        .get("offset")
        .and_then(Value::as_i64)
        .ok_or_else(|| missing("offset"))?;
    Ok(revisions::map_offset(req_str(i, "old")?, req_str(i, "new")?, off).map_or(Value::Null, |n| json!(n)))
}

fn rv_relations_missing_reused(i: &Value) -> Result<Value, Fault> {
    let mut mapping: BTreeMap<String, MapEntry> = BTreeMap::new();
    if let Some(m) = i.get("mapping").and_then(Value::as_object) {
        for (cid, v) in m {
            let change = match v.get("change").and_then(Value::as_str) {
                Some("unchanged") => "unchanged",
                Some("changed") => "changed",
                _ => "new",
            };
            mapping.insert(
                cid.clone(),
                MapEntry {
                    change,
                    from_chunk: v.get("from_chunk").and_then(Value::as_str).map(str::to_string),
                },
            );
        }
    }
    let started = i.get("old_started").is_some_and(tks_core::pyval::truthy);
    Ok(json!(revisions::relations_missing_reused(
        &mapping,
        started,
        &strings(i.get("old_answered")),
        &strings(i.get("old_missing"))
    )))
}

fn rv_relations_chunk_ids(i: &Value) -> Result<Value, Fault> {
    let revision = i
        .get("revision")
        .and_then(Value::as_i64)
        .ok_or_else(|| missing("revision"))?;
    let mode = i
        .get("mode")
        .and_then(Value::as_i64)
        .ok_or_else(|| missing("mode"))?;
    Ok(json!(revisions::relations_chunk_ids(
        &strings(i.get("ids")),
        revision,
        mode,
        &strings(i.get("missing")),
        &strings(i.get("answered"))
    )))
}

fn workspace(dir: &tempfile::TempDir, name: &str) -> Result<Workspace, Fault> {
    Workspace::create(dir.path(), Some(name), None, None, false, Some(&json!({}))).map_err(other)
}

fn rv_put_sequence(i: &Value) -> Result<Value, Fault> {
    let dir = tempfile::tempdir().map_err(other)?;
    let ws = workspace(&dir, "docrev")?;
    let kb = Tks::open(ws, false).map_err(|e| other(&e.message))?;
    let mut d = Dispatcher::new(kb, pass_config(i), true);
    let mut out: Vec<Value> = Vec::new();
    let mut ids: Vec<String> = Vec::new();
    for (n, p) in i
        .get("puts")
        .and_then(Value::as_array)
        .map_or(&[][..], Vec::as_slice)
        .iter()
        .enumerate()
    {
        let mut args = Map::new();
        for k in ["external_key", "text", "date"] {
            args.insert(k.into(), p.get(k).cloned().unwrap_or(Value::Null));
        }
        args.insert(
            "fidelity".into(),
            p.get("fidelity").cloned().unwrap_or_else(|| json!("DESIGN_DOC")),
        );
        args.insert("idempotency_key".into(), json!(format!("conf-put-{:04}", n + 1)));
        for k in ["revision", "doc_id"] {
            if let Some(v) = p.get(k) {
                args.insert(k.into(), v.clone());
            }
        }
        match d.call("documents.put", &Value::Object(args)) {
            Err(e) => out.push(json!({"error": e.code.as_str()})),
            Ok(r) => {
                let did = r["document"]["doc_id"].as_str().unwrap_or_default().to_string();
                if !ids.contains(&did) {
                    ids.push(did.clone());
                }
                let doc = ids.iter().position(|x| *x == did).unwrap_or(0);
                let diff = r
                    .get("revision_diff")
                    .filter(|v| !v.is_null())
                    .map_or(Value::Null, |rd| {
                        let mut m = Map::new();
                        for k in ["revision", "previous_revision", "unchanged", "chunks", "warnings"] {
                            m.insert(k.into(), rd.get(k).cloned().unwrap_or(Value::Null));
                        }
                        Value::Object(m)
                    });
                out.push(json!({
                    "doc": doc, "revision": r["document"]["revision"], "created": r["created"],
                    "revision_changed": r["revision_changed"], "diff": diff
                }));
            }
        }
    }
    let mut revs = Map::new();
    for (n, did) in ids.iter().enumerate() {
        let r = d
            .call("documents.revisions", &json!({"doc_id": did}))
            .map_err(|e| other(&e.message))?;
        let rows: Vec<Value> = r["revisions"]
            .as_array()
            .map_or(&[][..], Vec::as_slice)
            .iter()
            .map(|x| {
                let sha = x["text_sha256"].as_str().unwrap_or_default();
                json!([
                    x["revision"],
                    &sha[..12.min(sha.len())],
                    x["anchor_date"],
                    x["supersedes_revision"]
                ])
            })
            .collect();
        revs.insert(n.to_string(), Value::Array(rows));
    }
    Ok(json!({"outcomes": out, "revisions": Value::Object(revs)}))
}

fn rv_withdrawn(i: &Value) -> Result<Value, Fault> {
    let dir = tempfile::tempdir().map_err(other)?;
    let ws = workspace(&dir, "docrev")?;
    let kb = Tks::open(ws.clone(), false).map_err(|e| other(&e.message))?;
    let store: &dyn Store = &kb.store;
    store.ensure_commitments().map_err(other)?;
    let cfg = PassConfig::default().chunk_config();
    let rows: Vec<Value> = i
        .get("rows")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let insert = |row: &Value, doc: &str| -> Result<(), Fault> {
        store
            .execute(
                "INSERT INTO commitments (rec_id, kind, text, status, source_doc, observed_at, quote, extractor_ver) VALUES (?,?,?,?,?,?,?,?)",
                &[row["id"].clone(), json!("action"), row["id"].clone(), json!("open"), json!(doc), json!("2026-01-01"), row["quote"].clone(), json!("conf")],
            )
            .map(|_| ())
            .map_err(other)
    };
    for (n, rev) in i
        .get("revisions")
        .and_then(Value::as_array)
        .map_or(&[][..], Vec::as_slice)
        .iter()
        .enumerate()
    {
        let r = revisions::put_document(
            store,
            &ws,
            &revisions::PutArgs {
                external_key: "conf/doc",
                text: rev["text"].as_str().unwrap_or_default(),
                date: rev["date"].as_str().unwrap_or_default(),
                fidelity: "DESIGN_DOC",
                doc_id: None,
                revision: None,
                file_name: None,
                cfg: &cfg,
                extra_meta: None,
            },
        )
        .map_err(other)?;
        let did = r.doc_id;
        let n1 = i64::try_from(n + 1).unwrap_or(1);
        if n == 0 {
            for row in rows.iter().filter(|r| r["revision"].as_i64() == Some(1)) {
                insert(row, &did)?;
            }
        }
        if n1 >= 2 {
            for row in rows.iter().filter(|r| r["revision"].as_i64() == Some(n1)) {
                insert(row, &did)?;
                revisions::tag_row(
                    store,
                    "commitment",
                    row["id"].as_str().unwrap_or_default(),
                    &did,
                    n1,
                )
                .map_err(other)?;
            }
            revisions::refresh_withdrawn(store, &did, &ws).map_err(other)?;
        }
    }
    let got: BTreeMap<String, Option<i64>> = store
        .query(
            "SELECT row_id, withdrawn_in_revision FROM row_revisions ORDER BY row_id",
            &[],
        )
        .map_err(other)?
        .iter()
        .map(|r| {
            (
                row_str(r, "row_id").unwrap_or_default().to_string(),
                row_i64(r, "withdrawn_in_revision"),
            )
        })
        .collect();
    let mut sorted: Vec<&Value> = rows.iter().collect();
    sorted.sort_by(|a, b| a["id"].as_str().cmp(&b["id"].as_str()));
    let mut out = Map::new();
    for row in sorted {
        let id = row["id"].as_str().unwrap_or_default();
        out.insert(
            id.to_string(),
            got.get(id).copied().flatten().map_or(Value::Null, |w| json!(w)),
        );
    }
    Ok(Value::Object(out))
}
