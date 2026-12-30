//! rustK adapters (stream `kr`, retrieval): `retrieve.order_values`, `retrieve.resolve_subject`, `quotes.*`, `ask.values`, `render.*`
//! (`conformance/runner/adapters2.py`: `td_order_values`, `q_*`, `rt_resolve_subject`, `as_values`, `rd_*`). Same fixed signature as the
//! other adapter files.
#![allow(clippy::unnecessary_wraps)]

use serde_json::{Map, Value, json};
use std::path::Path;
use tks_core::ids::{Part, stable_id};
use tks_core::{Fault, FaultKind};
use tks_engine::ask::{AskArgs, answer_with_unconfirmed};
use tks_engine::read::{Provenance, Retriever};
use tks_engine::retrieve::{order_values, resolve_subject};
use tks_store::{CommitmentRow, OpenMode, SqliteStore, Store};

pub type Adapter = fn(&Value) -> Result<Value, Fault>;

/// `(function id, adapter)` of every function of this file.
pub const ADAPTERS: &[(&str, Adapter)] = &[
    ("retrieve.order_values", r_order_values),
    ("retrieve.resolve_subject", r_resolve_subject),
    ("quotes.view_quote", q_view_quote),
    ("quotes.quote_line", q_quote_line),
    ("quotes.compact_tree", q_compact_tree),
    ("ask.values", a_values),
    ("render.format_search", d_format_search),
    ("render.format_commitments", d_format_commitments),
    ("render.format_ask", d_format_ask),
    ("store.readonly_open", st_readonly_open),
    // pocfix7 (docs/archive/RUST_PLAN.md section 11 rows 48-53)
    ("tasks.effects", p7_effects),
    ("doccat.resolve", p7_doc_resolve),
    ("retrieve.search_limit", p7_search_limit),
    ("render.format_result", p7_format_result),
];

#[must_use]
pub fn lookup(function: &str) -> Option<Adapter> {
    ADAPTERS.iter().find(|(f, _)| *f == function).map(|(_, a)| *a)
}

fn missing(k: &str) -> Fault {
    Fault::new(FaultKind::MissingKey, format!("'{k}'"))
}

fn other(e: impl std::fmt::Display) -> Fault {
    Fault::new(FaultKind::Other, e.to_string())
}

/// `retrieve.order_values`: the fact ids of `entries`, newest first (docs/INTERFACE.md 9.4b).
fn r_order_values(i: &Value) -> Result<Value, Fault> {
    let entries = i
        .get("entries")
        .and_then(Value::as_array)
        .ok_or_else(|| missing("entries"))?;
    let mut maps: Vec<Map<String, Value>> = Vec::new();
    for e in entries {
        maps.push(
            e.as_object()
                .cloned()
                .ok_or_else(|| Fault::invalid_type("entries: expected dict"))?,
        );
    }
    let ids: Vec<Value> = order_values(maps)
        .into_iter()
        .map(|e| e.get("fact_id").cloned().unwrap_or(Value::Null))
        .collect();
    Ok(json!(ids))
}

fn mem_store(registry: &Value) -> Result<SqliteStore, Fault> {
    let s = SqliteStore::open(":memory:", OpenMode::ReadWrite, "2026-12-09T00:00:00Z").map_err(other)?;
    for e in registry.as_array().ok_or_else(|| missing("registry"))? {
        let aliases: Vec<String> = e["aliases"]
            .as_array()
            .map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect())
            .unwrap_or_default();
        s.add_entity(
            e["entity_id"].as_str().unwrap_or_default(),
            e["type"].as_str().unwrap_or_default(),
            e["name"].as_str().unwrap_or_default(),
            &aliases,
        )
        .map_err(other)?;
    }
    Ok(s)
}

/// `retrieve.resolve_subject` over an in-memory registry.
fn r_resolve_subject(i: &Value) -> Result<Value, Fault> {
    let store = mem_store(i.get("registry").ok_or_else(|| missing("registry"))?)?;
    let prov = Provenance::default();
    let rt = Retriever::new(&store, None, &prov).map_err(other)?;
    let text = i
        .get("text")
        .and_then(Value::as_str)
        .ok_or_else(|| missing("text"))?;
    let r = resolve_subject(&rt, text).map_err(other)?;
    let cands: Vec<Value> = r
        .candidates
        .iter()
        .map(|c| json!({"entity_id": c["entity_id"], "how": c["how"], "docs": c["docs"]}))
        .collect();
    Ok(json!({"status": r.status, "entity_id": r.entity_id, "how": r.how, "candidates": cands}))
}

fn quote_of(i: &Value) -> Option<&str> {
    i.get("quote").and_then(Value::as_str)
}

fn q_view_quote(i: &Value) -> Result<Value, Fault> {
    let max = i
        .get("max_chars")
        .and_then(Value::as_u64)
        .map_or(tks_engine::quotes::QUOTE_VIEW_MAX, |n| {
            usize::try_from(n).unwrap_or(usize::MAX)
        });
    let (text, truncated, total) = tks_engine::quotes::view_quote_max(quote_of(i), max);
    Ok(json!({"text": text, "truncated": truncated, "total": total}))
}

fn q_quote_line(i: &Value) -> Result<Value, Fault> {
    let indent = i.get("indent").and_then(Value::as_str).unwrap_or("    ");
    let label = i.get("label").and_then(Value::as_str).unwrap_or("quote");
    Ok(tks_engine::quotes::quote_line_label(quote_of(i), indent, label).map_or(Value::Null, Value::String))
}

fn q_compact_tree(i: &Value) -> Result<Value, Fault> {
    let mut v = i.get("value").cloned().ok_or_else(|| missing("value"))?;
    tks_engine::quotes::compact_tree(&mut v);
    Ok(v)
}

fn str_of(v: &Value, k: &str) -> String {
    v.get(k).and_then(Value::as_str).unwrap_or_default().to_string()
}

fn opt_str(v: &Value, k: &str) -> Option<String> {
    v.get(k).and_then(Value::as_str).map(str::to_string)
}

/// The fact candidate the Python adapter builds from a case fact (`base(f)`).
fn base_fact(f: &Value) -> Value {
    let observed = str_of(f, "observed");
    json!({"subject": f["subject"], "predicate": f["predicate"], "qualifiers": f.get("qualifiers").cloned().unwrap_or_else(|| json!({})),
        "object": f["object"], "object_entity_id": f.get("object_entity").cloned().unwrap_or(Value::Null),
        "valid_from": observed, "valid_to": null, "observed_at": observed, "ingested_at": format!("{observed}T00:00:00Z"),
        "assertion_mode": f.get("mode").cloned().unwrap_or_else(|| json!("OBSERVATION")),
        "time_resolution": "DEFAULTED_TO_OBSERVED",
        "source_fidelity": f.get("fidelity").cloned().unwrap_or_else(|| json!("STT_SUMMARY")),
        "source_doc": format!("{}.md", str_of(f, "doc")), "source_spans": [f["quote"]], "extractor_ver": "case",
        "supersedes": null, "date_basis": null, "date_confidence": null})
}

/// The temporary knowledge base of `ask.values` and `retrieve.search_limit`: a workspace with `docs`, `registry`, `facts`, `staged`,
/// `commitments`. The directory handle is returned so the files outlive the store.
#[allow(clippy::too_many_lines)] // builds the workspace: one case runner
pub(crate) fn kb_build(i: &Value) -> Result<(tempfile::TempDir, tks_store::SqliteStore, String), Fault> {
    let tmp = tempfile::tempdir().map_err(other)?;
    let corpus = tmp.path().join("corpus");
    std::fs::create_dir_all(corpus.join("docs")).map_err(other)?;
    let mut manifest = Map::new();
    if let Some(docs) = i.get("docs").and_then(Value::as_object) {
        for (did, d) in docs {
            std::fs::write(corpus.join("docs").join(format!("{did}.md")), str_of(d, "text"))
                .map_err(other)?;
            manifest.insert(
                did.clone(),
                json!({"date": d["date"], "type": d.get("type").cloned().unwrap_or_else(|| json!("STT_SUMMARY")), "file": format!("{did}.md")}),
            );
        }
    }
    std::fs::write(corpus.join("manifest.json"), Value::Object(manifest).to_string()).map_err(other)?;
    let store = mem_store(i.get("registry").ok_or_else(|| missing("registry"))?)?;
    for f in i.get("facts").and_then(Value::as_array).into_iter().flatten() {
        store.ingest_fact(&base_fact(f)).map_err(other)?;
    }
    for f in i.get("staged").and_then(Value::as_array).into_iter().flatten() {
        let mut d = base_fact(f);
        let subject = f["subject_surface"].clone();
        d["subject"] = subject.clone();
        d["subject_surface"] = subject;
        d["subject_entity_id"] = Value::Null;
        d["subject_type_guess"] = f.get("type_guess").cloned().unwrap_or(Value::Null);
        let (sdoc, obj) = (str_of(&d, "source_doc"), str_of(&d, "object"));
        let (sub, pred) = (str_of(&d, "subject"), str_of(&d, "predicate"));
        let fid = stable_id(
            "sf",
            &[
                Part::Str(&sub),
                Part::Str(&pred),
                Part::Str(&sdoc),
                Part::Str(&obj),
            ],
            24,
        )
        .map_err(other)?;
        let ck = stable_id("ck", &[Part::Str(&sub), Part::Str(&pred), Part::Str(&obj)], 24).map_err(other)?;
        store.ingest_staged(&d, &fid, &ck).map_err(other)?;
    }
    if i.get("commitments")
        .and_then(Value::as_array)
        .is_some_and(|c| !c.is_empty())
    {
        store.ensure_commitments().map_err(other)?;
    }
    for r in i
        .get("commitments")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        store
            .insert_commitment(&CommitmentRow {
                rec_id: str_of(r, "rec_id"),
                kind: str_of(r, "kind"),
                text: str_of(r, "text"),
                owner_surface: opt_str(r, "owner_surface"),
                owner_entity_id: opt_str(r, "owner_entity_id"),
                subject_surface: opt_str(r, "subject_surface"),
                subject_entity_id: opt_str(r, "subject_entity_id"),
                due: opt_str(r, "due"),
                due_raw: opt_str(r, "due_raw"),
                status: str_of(r, "status"),
                source_doc: str_of(r, "source_doc"),
                observed_at: r.get("observed_at").cloned().unwrap_or(Value::Null),
                quote: str_of(r, "quote"),
                extractor_ver: str_of(r, "extractor_ver"),
                due_basis: opt_str(r, "due_basis"),
                due_confidence: opt_str(r, "due_confidence"),
                due_end: opt_str(r, "due_end"),
            })
            .map_err(other)?;
    }
    let corpus = corpus.to_string_lossy().into_owned();
    Ok((tmp, store, corpus))
}

/// `ask.values`: a temporary workspace with `docs`, `registry`, `facts`, `staged`, `commitments` -> the projection of
/// `answer_with_unconfirmed`.
#[allow(clippy::too_many_lines)] // asks and projects: one case runner
fn a_values(i: &Value) -> Result<Value, Fault> {
    let (_tmp, store, corpus) = kb_build(i)?;
    let a = i.get("ask").ok_or_else(|| missing("ask"))?;
    let mut args = AskArgs::new(&str_of(a, "subject"), &str_of(a, "predicate"));
    args.as_of = opt_str(a, "as_of");
    args.via_object = a.get("via_object").and_then(Value::as_bool).unwrap_or(false);
    args.include_unconfirmed = a
        .get("include_unconfirmed")
        .and_then(Value::as_bool)
        .unwrap_or(true);
    args.doc = a.get("doc").cloned().unwrap_or(Value::Null);
    args.compact = a.get("compact").and_then(Value::as_bool).unwrap_or(false);
    let prov = Provenance::default();
    let rt = Retriever::new(&store, Some(Path::new(&corpus)), &prov).map_err(other)?;
    let res = answer_with_unconfirmed(&rt, &args)
        .map_err(|e| Fault::new(FaultKind::Code(e.code), e.message.clone()))?;
    let keys = [
        "role",
        "value",
        "who",
        "source_doc",
        "doc_title",
        "doc_date",
        "valid_from",
        "quote",
        "quote_truncated",
        "confirmed",
        "flags",
        "mode",
        "fidelity",
    ];
    let values: Vec<Value> = res["values"]
        .as_array()
        .map_or(&[][..], Vec::as_slice)
        .iter()
        .map(|v| {
            let mut m = Map::new();
            for k in keys {
                if let Some(x) = v.get(k) {
                    m.insert(k.to_string(), x.clone());
                } else if k == "role" {
                    m.insert(k.to_string(), Value::Null);
                }
            }
            Value::Object(m)
        })
        .collect();
    let mut out = Map::new();
    out.insert("status".into(), res["status"].clone());
    out.insert("confirmed".into(), res["confirmed"].clone());
    out.insert("subject_resolution".into(), res["subject_resolution"].clone());
    out.insert("values".into(), Value::Array(values));
    if let Some(m) = res.get("members").and_then(Value::as_array) {
        out.insert(
            "members".into(),
            Value::Array(m.iter().map(|x| x["who"].clone()).collect()),
        );
    }
    if let Some(c) = res.get("candidates").and_then(Value::as_array) {
        out.insert(
            "candidates".into(),
            Value::Array(
                c.iter()
                    .map(|x| json!({"entity_id": x["entity_id"], "how": x["how"], "docs": x["docs"]}))
                    .collect(),
            ),
        );
    }
    if let Some(r) = res.get("related_rows").and_then(Value::as_array) {
        out.insert(
            "related".into(),
            Value::Array(
                r.iter()
                    .map(|x| json!({"kind": x["kind"], "doc_id": x["doc_id"], "quote": x.get("quote").cloned().unwrap_or(Value::Null)}))
                    .collect(),
            ),
        );
    }
    out.insert(
        "unconfirmed".into(),
        json!(
            res.get("unconfirmed")
                .and_then(Value::as_array)
                .map_or(0, Vec::len)
        ),
    );
    Ok(Value::Object(out))
}

fn result_of(i: &Value) -> Result<&Value, Fault> {
    i.get("result").ok_or_else(|| missing("result"))
}

fn d_format_search(i: &Value) -> Result<Value, Fault> {
    Ok(json!(tks_engine::render::format_search(result_of(i)?)))
}

fn d_format_commitments(i: &Value) -> Result<Value, Fault> {
    Ok(json!(tks_engine::render::format_commitments(result_of(i)?)))
}

fn d_format_ask(i: &Value) -> Result<Value, Fault> {
    Ok(json!(tks_engine::render::format_ask(result_of(i)?)))
}

// ---------------------------------------------------------------------------------------------------- store.readonly_open

/// `store.readonly_open` (D100): a read-only open of a database in the state `mode` and a read through it never changes a byte of the
/// file or its sidecars; an outdated / newer database is refused with a code. -> `{open, found?, required?, bytes_unchanged,
/// sidecars_created, rows}`.
fn st_readonly_open(i: &Value) -> Result<Value, Fault> {
    use std::collections::BTreeSet;
    let mode = i
        .get("mode")
        .and_then(Value::as_str)
        .ok_or_else(|| missing("mode"))?;
    let dir = tempfile::tempdir().map_err(other)?;
    let db = dir.path().join("t.db");
    {
        let s = SqliteStore::open(&db, OpenMode::ReadWrite, "2026-12-09T00:00:00Z").map_err(other)?;
        s.add_entity("e1", "Person", "Eve Roe", &["eve".to_string()])
            .map_err(other)?;
    }
    {
        let raw = SqliteStore::open_raw(&db).map_err(other)?;
        let wal_mode = matches!(mode, "wal_clean" | "wal_live");
        raw.execute_batch(if wal_mode {
            "PRAGMA journal_mode=WAL"
        } else {
            "PRAGMA journal_mode=DELETE"
        })
        .map_err(other)?;
        if mode == "legacy" {
            raw.execute_batch("DELETE FROM schema_migrations WHERE version IN (3, 4)")
                .map_err(other)?;
        }
        if mode == "newer" {
            raw.execute_batch(
                "INSERT INTO schema_migrations VALUES (99, 'future', 'x', '2026-12-09T00:00:00Z')",
            )
            .map_err(other)?;
        }
    }
    let writer = if mode == "wal_live" {
        let w = SqliteStore::open_raw(&db).map_err(other)?;
        w.execute_batch("PRAGMA wal_autocheckpoint=0").map_err(other)?;
        w.execute_batch("INSERT INTO entity_aliases VALUES ('e1', 'evie')")
            .map_err(other)?;
        Some(w)
    } else {
        None
    };
    let snap = || -> Vec<Option<Vec<u8>>> {
        ["", "-wal", "-journal"]
            .iter()
            .map(|s| std::fs::read(format!("{}{s}", db.display())).ok())
            .collect()
    };
    let sidecars = || -> BTreeSet<&'static str> {
        ["-wal", "-shm", "-journal"]
            .into_iter()
            .filter(|s| std::path::Path::new(&format!("{}{s}", db.display())).exists())
            .collect()
    };
    let (before, side0) = (snap(), sidecars());
    let mut out = Map::new();
    match SqliteStore::open_read_only(&db) {
        Ok(ro) => {
            out.insert("open".into(), json!("ok"));
            let rows: Vec<String> = ro
                .query("SELECT alias FROM entity_aliases ORDER BY alias", &[])
                .map_err(other)?
                .iter()
                .map(|r| r["alias"].as_str().unwrap_or_default().to_string())
                .collect();
            out.insert("rows".into(), json!(rows));
        }
        Err(e) => {
            out.insert("open".into(), json!(e.code.as_str()));
            let d = e.details.unwrap_or(Value::Null);
            out.insert("found".into(), d.get("found").cloned().unwrap_or(Value::Null));
            out.insert(
                "required".into(),
                d.get("required").cloned().unwrap_or(Value::Null),
            );
        }
    }
    out.insert("bytes_unchanged".into(), json!(snap() == before));
    out.insert(
        "sidecars_created".into(),
        json!(sidecars().difference(&side0).collect::<Vec<_>>()),
    );
    drop(writer);
    Ok(Value::Object(out))
}

// ---------------------------------------------------------------------------------------------------------------------
// pocfix7 (rows 48-53)
// ---------------------------------------------------------------------------------------------------------------------
fn code_fault(e: &tks_core::Error) -> Fault {
    Fault::new(FaultKind::Code(e.code), e.message.clone())
}

/// `tasks.effects` (row 48): `{stage, stored}` -> the six counts of a submission.
fn p7_effects(i: &Value) -> Result<Value, Fault> {
    let stage = i
        .get("stage")
        .and_then(Value::as_str)
        .ok_or_else(|| missing("stage"))?;
    Ok(tks_tasks::tasks::effects_from(
        stage,
        i.get("stored").unwrap_or(&Value::Null),
    ))
}

/// `doccat.resolve` (row 50): `docs` are written to a temporary corpus; `spec` is the `doc=` argument (JSON), `resolved` a list passed as an
/// already resolved key set. -> `{selected: sorted ids | null}`.
fn p7_doc_resolve(i: &Value) -> Result<Value, Fault> {
    let (_tmp, store, corpus) =
        kb_build(&json!({"docs": i.get("docs").cloned().unwrap_or_else(|| json!({})), "registry": []}))?;
    let sel = if let Some(r) = i.get("resolved").and_then(Value::as_array) {
        Some(
            r.iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect::<std::collections::BTreeSet<_>>(),
        )
    } else {
        let cat = tks_engine::read::DocCatalog::new(&store, Some(Path::new(&corpus)))
            .map_err(|e| code_fault(&e))?;
        cat.resolve_spec(i.get("spec").unwrap_or(&Value::Null))
            .map_err(|e| code_fault(&e))?
    };
    Ok(json!({"selected": sel.map(|s| s.into_iter().collect::<Vec<_>>())}))
}

/// `retrieve.search_limit` (row 51): `query` on the temporary knowledge base of `ask.values` with `limit` -> `{facts, truncated, ids}`.
fn p7_search_limit(i: &Value) -> Result<Value, Fault> {
    let (_tmp, store, corpus) = kb_build(i)?;
    let prov = Provenance::default();
    let rt = Retriever::new(&store, Some(Path::new(&corpus)), &prov).map_err(other)?;
    let a = tks_engine::retrieve::QueryArgs {
        limit: i.get("limit").cloned().unwrap_or(Value::Null),
        ..tks_engine::retrieve::QueryArgs::default()
    };
    let r = tks_engine::retrieve::search(&rt, &str_of(i, "text"), &a).map_err(|e| code_fault(&e))?;
    let facts = r["facts"].as_array().map_or(&[][..], Vec::as_slice);
    Ok(
        json!({"facts": facts.len(), "truncated": r["truncated"], "ids": facts.iter().map(|f| f["source_doc"].clone()).collect::<Vec<_>>()}),
    )
}

/// `render.format_result` (row 53): the text view of `query`.
fn p7_format_result(i: &Value) -> Result<Value, Fault> {
    Ok(json!(tks_engine::render::format_result(result_of(i)?)))
}
