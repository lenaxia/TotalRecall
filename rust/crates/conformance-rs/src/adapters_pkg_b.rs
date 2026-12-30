//! R-1 port package (b) adapters: the conformance functions package b ports.
//! Registered FIRST in `adapters::lookup`, so an entry here replaces an M7 adapter of the same function id. Same fixed signature as the
//! other adapter files; only package b edits this file.

use serde_json::{Map, Value, json};
use tks_core::Fault;
use tks_store::{CommitmentRow, OpenMode, SqliteStore, Store};

pub type Adapter = fn(&Value) -> Result<Value, Fault>;

/// `(function id, adapter)` of every function of this file.
pub const ADAPTERS: &[(&str, Adapter)] = &[
    ("addressee.addressee_of", addressee_of),
    ("my_asks.band_of", band_of),
    ("my_asks.is_stale", is_stale),
    ("commitment_fix.plan_rows", plan_rows),
    ("commitments.for_person", for_person),
];

#[must_use]
pub fn lookup(function: &str) -> Option<Adapter> {
    ADAPTERS.iter().find(|(f, _)| *f == function).map(|(_, a)| *a)
}

fn other(e: impl std::fmt::Display) -> Fault {
    Fault::invalid_value(e.to_string())
}

fn strs(v: Option<&Value>) -> Option<Vec<String>> {
    v.and_then(Value::as_array)
        .map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect())
}

/// `ev_addressee` of `conformance/runner/adapters2.py`.
#[allow(clippy::unnecessary_wraps)] // the fixed adapter signature
fn addressee_of(i: &Value) -> Result<Value, Fault> {
    use tks_asks::addressee::{BlockCtx, DocInfo, Owner};
    let owner = i.get("owner").filter(|o| o.is_object()).map(|o| {
        Owner::new(
            o["entity_id"].as_str().unwrap_or(""),
            &strs(o.get("forms")).unwrap_or_default(),
            &strs(o.get("roles")).unwrap_or_default(),
        )
    });
    let d = i.get("doc").cloned().unwrap_or(Value::Null);
    let flag = d.get("mentions_owner").map(tks_core::pyval::truthy);
    let mut ctx = BlockCtx::default();
    let mut any = false;
    if let Some(b) = d
        .get("block")
        .filter(|b| b.as_object().is_some_and(|m| !m.is_empty()))
    {
        any = true;
        ctx.greeting = b.get("greeting").and_then(Value::as_str).map(str::to_string);
        ctx.recipients = strs(b.get("recipients"));
        ctx.replying_to = b.get("replying_to").and_then(Value::as_str).map(str::to_string);
    }
    if let Some(g) = d.get("greeting") {
        any = true;
        ctx.greeting = g.as_str().map(str::to_string);
    }
    let mo = move || flag.unwrap_or(false);
    let co = move |_q: &str| Some(ctx.clone());
    let doc = DocInfo {
        source_type: d.get("source_type").and_then(Value::as_str).map(str::to_string),
        recipients: strs(d.get("recipients")),
        mentions_owner: flag.is_some().then_some(&mo as &dyn Fn() -> bool),
        context_of: any.then_some(&co as &dyn Fn(&str) -> Option<BlockCtx>),
        ..DocInfo::default()
    };
    Ok(json!({"addressee": tks_asks::addressee_of(&i["row"], &doc, owner.as_ref())}))
}

fn day(v: &Value) -> Result<i64, Fault> {
    v.as_str()
        .and_then(tks_asks::my_asks::day_number)
        .ok_or_else(|| other("bad as_of"))
}

fn band_of(i: &Value) -> Result<Value, Fault> {
    let (b, d) = tks_asks::my_asks::band_of(
        i["status"].as_str().unwrap_or(""),
        i.get("due").and_then(Value::as_str),
        i.get("due_end").and_then(Value::as_str),
        day(&i["as_of"])?,
    );
    Ok(json!([b, d]))
}

fn is_stale(i: &Value) -> Result<Value, Fault> {
    Ok(json!(tks_asks::my_asks::is_stale(
        i.get("due").and_then(Value::as_str),
        i.get("due_end").and_then(Value::as_str),
        i.get("observed").and_then(Value::as_str),
        day(&i["as_of"])?
    )))
}

/// The corpus of a case (`docs`: id -> `{text, date, type, date_kind}`) under `root`: `corpus/docs/<id>.md`, `manifest.json`, `seed.json`.
fn write_corpus(i: &Value, root: &std::path::Path) -> Result<std::path::PathBuf, Fault> {
    let corpus = root.join("corpus");
    std::fs::create_dir_all(corpus.join("docs")).map_err(other)?;
    std::fs::write(corpus.join("seed.json"), "{}").map_err(other)?;
    let mut man = Map::new();
    for (did, d) in i["docs"].as_object().into_iter().flatten() {
        std::fs::write(
            corpus.join("docs").join(format!("{did}.md")),
            d["text"].as_str().unwrap_or(""),
        )
        .map_err(other)?;
        let mut m = json!({"date": d["date"], "type": d.get("type").cloned().unwrap_or_else(|| json!("STT_SUMMARY")), "file": format!("{did}.md")});
        if let Some(k) = d.get("date_kind").filter(|v| tks_core::pyval::truthy(v)) {
            m["date_kind"] = k.clone();
        }
        man.insert(did.clone(), m);
    }
    std::fs::write(corpus.join("manifest.json"), Value::Object(man).to_string()).map_err(other)?;
    Ok(corpus)
}

/// Stored commitment rows of a case (any column; those outside the insert, such as `flags`, are set afterwards).
fn insert_rows(store: &SqliteStore, rows: &Value) -> Result<(), Fault> {
    for r in rows.as_array().into_iter().flatten() {
        let g = |k: &str| r.get(k).and_then(Value::as_str).map(str::to_string);
        store
            .insert_commitment(&CommitmentRow {
                rec_id: g("rec_id").unwrap_or_default(),
                kind: g("kind").unwrap_or_default(),
                text: g("text").unwrap_or_default(),
                owner_surface: g("owner_surface"),
                owner_entity_id: g("owner_entity_id"),
                subject_surface: g("subject_surface"),
                subject_entity_id: g("subject_entity_id"),
                due: g("due"),
                due_raw: g("due_raw"),
                status: g("status").unwrap_or_else(|| "open".into()),
                source_doc: g("source_doc").unwrap_or_default(),
                observed_at: r.get("observed_at").cloned().unwrap_or(Value::Null),
                quote: g("quote").unwrap_or_default(),
                extractor_ver: g("extractor_ver").unwrap_or_else(|| "case".into()),
                due_basis: g("due_basis"),
                due_confidence: g("due_confidence"),
                due_end: g("due_end"),
            })
            .map_err(other)?;
        let extra: Vec<(&String, &Value)> = r
            .as_object()
            .into_iter()
            .flatten()
            .filter(|(k, _)| !COLS.contains(&k.as_str()))
            .collect();
        if !extra.is_empty() {
            let sets: Vec<String> = extra.iter().map(|(k, _)| format!("{k}=?")).collect();
            let mut params: Vec<Value> = extra.iter().map(|(_, v)| (*v).clone()).collect();
            params.push(r["rec_id"].clone());
            store
                .execute(
                    &format!("UPDATE commitments SET {} WHERE rec_id=?", sets.join(", ")),
                    &params,
                )
                .map_err(other)?;
        }
    }
    Ok(())
}

/// `ev_commitments_for` of `conformance/runner/adapters2.py`: `commitments.query(for_person=...)` on a temporary knowledge base (the
/// workspace owner from `owner`) -> `{rows: [[rec_id, addressee]]}`.
fn for_person(i: &Value) -> Result<Value, Fault> {
    let _ = tks_commitment_fix::register_hooks();
    let tmp = tempfile::tempdir().map_err(other)?;
    let corpus = write_corpus(i, tmp.path())?;
    let db = tmp.path().join("t.db");
    let store = SqliteStore::open(
        db.to_str().unwrap_or(":memory:"),
        OpenMode::ReadWrite,
        "2026-12-09T00:00:00Z",
    )
    .map_err(other)?;
    for e in i.get("registry").and_then(Value::as_array).into_iter().flatten() {
        let aliases = strs(e.get("aliases")).unwrap_or_default();
        store
            .add_entity(
                e["entity_id"].as_str().unwrap_or(""),
                e["type"].as_str().unwrap_or(""),
                e["name"].as_str().unwrap_or(""),
                &aliases,
            )
            .map_err(other)?;
    }
    store.ensure_commitments().map_err(other)?;
    insert_rows(&store, &i["commitments"])?;
    tks_asks::register_owner_policy(
        store.path(),
        tks_asks::OwnerPolicy {
            owner: i.get("owner").and_then(Value::as_str).map(str::to_string),
            owner_roles: Vec::new(),
        },
    );
    let prov = tks_engine::read::Provenance::default();
    let rt = tks_engine::read::Retriever::new(&store, Some(&corpus), &prov).map_err(other)?;
    let r = tks_engine::read::commitments_query(&rt, &json!({"for_person": i["for"], "limit": 200}))
        .map_err(other)?;
    let rows: Vec<Value> = r["commitments"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|x| json!([x["rec_id"], x.get("addressee").cloned().unwrap_or(Value::Null)]))
        .collect();
    Ok(json!({"rows": rows}))
}

const COLS: [&str; 17] = [
    "rec_id",
    "kind",
    "text",
    "owner_surface",
    "owner_entity_id",
    "subject_surface",
    "subject_entity_id",
    "due",
    "due_raw",
    "status",
    "source_doc",
    "observed_at",
    "quote",
    "extractor_ver",
    "due_basis",
    "due_confidence",
    "due_end",
];

/// `cf_plan_rows` of `conformance/runner/adapters_ops.py`: stored rows as an older extractor wrote them over documents and a registry
/// -> the plan of every rule (or `rules`), then apply / undo / reapply on it.
#[allow(clippy::too_many_lines)] // the reference adapter, step for step
fn plan_rows(i: &Value) -> Result<Value, Fault> {
    use tks_commitment_fix::ops;
    let tmp = tempfile::tempdir().map_err(other)?;
    let corpus = write_corpus(i, tmp.path())?;
    let db = tmp.path().join("t.db");
    let today = i
        .get("today")
        .and_then(Value::as_str)
        .unwrap_or("2026-12-01")
        .to_string();
    let epoch = tks_asks::my_asks::day_number(&today).map_or(0, |d| {
        (d - tks_asks::my_asks::day_number("1970-01-01").unwrap_or(0)) * 86_400
    });
    let mut ws = tks_workspace::Workspace::at(&db, &corpus, Some(tmp.path().to_path_buf()), Some("cf"))
        .with_clock(std::sync::Arc::new(tks_workspace::clock::SettableClock::at(
            epoch,
        )));
    ws.policies.owner = i.get("owner").and_then(Value::as_str).map(str::to_string);
    ws.policies.owner_roles = strs(i.get("owner_roles")).unwrap_or_default();
    let store = SqliteStore::open(
        db.to_str().unwrap_or(":memory:"),
        OpenMode::ReadWrite,
        &ws.now_iso(),
    )
    .map_err(other)?;
    for e in i.get("registry").and_then(Value::as_array).into_iter().flatten() {
        let aliases = strs(e.get("aliases")).unwrap_or_default();
        store
            .add_entity(
                e["entity_id"].as_str().unwrap_or(""),
                e["type"].as_str().unwrap_or(""),
                e["name"].as_str().unwrap_or(""),
                &aliases,
            )
            .map_err(other)?;
    }
    store.ensure_commitments().map_err(other)?;
    insert_rows(&store, &i["commitments"])?;
    let rules: Vec<String> = strs(i.get("rules")).filter(|r| !r.is_empty()).unwrap_or_else(|| {
        tks_commitment_fix::ALL_RULES
            .iter()
            .map(|s| (*s).to_string())
            .collect()
    });
    let rr: Vec<&str> = rules.iter().map(String::as_str).collect();
    let before = ops::digest(&store).map_err(other)?;
    let today_d = tks_dates::parse_date_value(&json!(today));
    let p = ops::plan(&store, &ws, &rr, None, today_d).map_err(other)?;
    let undo = tmp.path().join("undo").join("undo.json");
    let a = ops::apply(&store, &ws, &p, &undo, true).map_err(other)?;
    let after = ops::digest(&store).map_err(other)?;
    let cm = tks_commitment_fix::corrections_map(&ws.corpus_out());
    ops::undo(&store, &ws, &undo, true).map_err(other)?;
    let restored = ops::digest(&store).map_err(other)? == before;
    std::fs::create_dir_all(ws.corpus_out()).map_err(other)?;
    std::fs::write(
        tks_commitment_fix::sidecar_path(&ws.corpus_out()),
        json!({"version": 1, "corrections": p["corrections"]}).to_string(),
    )
    .map_err(other)?;
    let re = ops::reapply(&store, &ws).map_err(other)?;
    let corr = p["corrections"].as_object().cloned().unwrap_or_default();
    let mut keys: Vec<&String> = corr.keys().collect();
    keys.sort();
    let plan_out = json!({"corrections": keys.iter().map(|k| corr[*k].clone()).collect::<Vec<_>>(), "counts": p["counts"], "rows": p["rows"]});
    Ok(
        json!({"plan": plan_out, "applied": a["applied"], "also_in": cm.also_in, "undo_restores": restored, "reapplied": re,
              "reapply_equals_apply": ops::digest(&store).map_err(other)? == after}),
    )
}
