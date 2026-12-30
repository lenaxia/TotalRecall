//! `extract.cmd_promote` over any [`Store`] (the engine's facade carries the same logic on its own store), `triage.post_apply`,
//! `triage.rebind_commitments` and `triage.counts`.

use crate::error::Result;
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, BTreeSet};
use tks_core::CollectBTree;
use tks_core::ids::{FactKey, fact_ids};
use tks_core::{Error, ErrorCode};
use tks_engine::extract::rewrite_cross_slot;
use tks_engine::registry::StoreRegistry;
use tks_store::{Row, Store, row_str};
use tks_validate::extract::{FLAG_DATE_UNRESOLVED, FLAG_DODGE, conflict_reason, type_conflicts};

use tks_validate::extract::HOLD_FLAGS;

/// What `cmd_promote` returns.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct PromoteCounts {
    pub promoted: usize,
    pub rejected: usize,
    pub still_open: usize,
    /// rows the promotion gate held (PG-1)
    pub held: usize,
    /// rows kept open by a type conflict or a rephrased surface (`n_conflict` of the reference's message)
    pub conflicts: usize,
}

/// The promotion gate of a workspace (`policies.poc.promote_gate`, the backlog's task verbs, the corpus for quotes and dates);
/// `None` = gate off.
pub fn gate_for<'a>(
    store: &'a dyn Store,
    corpus_dir: Option<&std::path::Path>,
) -> Option<crate::promote_gate::Gate<'a>> {
    let ws = corpus_dir
        .and_then(std::path::Path::parent)
        .and_then(|root| tks_workspace::Workspace::open(root, true, None).ok());
    let pol = ws.as_ref().map(|w| w.policies.clone()).unwrap_or_default();
    if !pol.promote_gate {
        return None;
    }
    let corpus = corpus_dir.map(std::path::Path::to_path_buf);
    let cat = tks_engine::read::DocCatalog::new(store, corpus.as_deref()).ok();
    let doc_date: crate::promote_gate::DocDateFn<'a> = Box::new(move |doc: Option<&str>| {
        let info = cat.as_ref()?.info(doc);
        let v = info.get("doc_date").and_then(Value::as_str)?;
        chrono::NaiveDate::parse_from_str(&v.chars().take(10).collect::<String>(), "%Y-%m-%d").ok()
    });
    Some(crate::promote_gate::Gate::new(
        store,
        corpus.map(|c| c.join("docs")),
        doc_date,
        crate::backlog::lexicon(&pol.backlog),
    ))
}

fn text_of(r: &Row, k: &str) -> String {
    row_str(r, k).unwrap_or_default().to_string()
}

fn non_empty<'a>(r: &'a Row, k: &str) -> Option<&'a str> {
    row_str(r, k).filter(|s| !s.is_empty())
}

/// Re-resolve open staged facts; fully resolved + type-valid -> facts. A fact whose endpoint type conflicts stays OPEN (reason
/// `type_conflict: ...`) until the entity is retyped or the fact is judged invalid. Idempotent.
#[allow(clippy::too_many_lines)]
pub fn promote(store: &dyn Store) -> Result<PromoteCounts> {
    promote_in(store, None)
}

/// [`promote`] with the workspace's corpus directory: the promotion gate (PG-1) holds a fact that fails a fresh-confirmation check
/// with the endpoints it now resolves to (`extract._cmd_promote`).
pub fn promote_in(store: &dyn Store, corpus_dir: Option<&std::path::Path>) -> Result<PromoteCounts> {
    promote_only(store, corpus_dir, None)
}

/// [`promote_in`] over the open staged rows named in `only` (all when `None`): the same gate, the same reasons, the same
/// promotion; the other rows are not read (PF-4, `tks staged recheck`).
#[allow(clippy::too_many_lines)]
pub fn promote_only(
    store: &dyn Store,
    corpus_dir: Option<&std::path::Path>,
    only: Option<&BTreeSet<String>>,
) -> Result<PromoteCounts> {
    let mut counts = PromoteCounts::default();
    let mut ready: Vec<(Row, String, Option<String>)> = Vec::new();
    let reg = StoreRegistry::new(store);
    for r in store.staged_facts(Some("open"))? {
        if only.is_some_and(|o| !o.contains(row_str(&r, "fact_id").unwrap_or_default())) {
            continue;
        }
        let flags = row_str(&r, "flags").unwrap_or_default().to_string();
        if flags.contains(FLAG_DATE_UNRESOLVED) || HOLD_FLAGS.iter().any(|h| flags.contains(h)) {
            counts.still_open += 1;
            continue;
        }
        let subj_surface =
            non_empty(&r, "subject_surface").map_or_else(|| text_of(&r, "subject"), str::to_string);
        let subj_id = match non_empty(&r, "subject_entity_id") {
            Some(s) => Some(s.to_string()),
            None => store.resolve_entity(&subj_surface)?,
        };
        let obj_surface = non_empty(&r, "object_surface").map(str::to_string);
        let obj_id = match &obj_surface {
            None => None,
            Some(os) => match non_empty(&r, "object_entity_id") {
                Some(s) => Some(s.to_string()),
                None => store.resolve_entity(os)?,
            },
        };
        let fid = text_of(&r, "fact_id");
        let Some(subj_id) = subj_id.filter(|_| obj_surface.is_none() || obj_id.is_some()) else {
            counts.still_open += 1;
            if crate::promote_gate::is_held(row_str(&r, "reject_reason")) {
                // it waits on an entity again (an undone decision): the hold no longer applies
                store.set_staged_status(&fid, "open", None, None)?;
            }
            continue;
        };
        let pred = text_of(&r, "predicate");
        let conflicts = type_conflicts(&pred, Some(&subj_id), obj_id.as_deref(), &reg).map_err(|f| {
            Error::new(
                ErrorCode::Internal,
                format!("validator fault ({}): {}", f.kind.as_str(), f.message),
            )
        })?;
        reg.check()?;
        let reject = row_str(&r, "reject_reason").map(str::to_string);
        if flags.contains(FLAG_DODGE) || !conflicts.is_empty() {
            let reason = if conflicts.is_empty() {
                "rephrased: the surface extends a known entity; confirm it is that entity or discard"
                    .to_string()
            } else {
                conflict_reason(&conflicts)
            };
            if reject.as_deref() != Some(reason.as_str()) {
                store.set_staged_status(&fid, "open", None, Some(&reason))?;
            }
            counts.still_open += 1;
            counts.conflicts += 1;
            continue;
        }
        ready.push((r, subj_id, if obj_surface.is_some() { obj_id } else { None }));
    }
    let gate = gate_for(store, corpus_dir);
    let held = match &gate {
        Some(g) => {
            let bound: Vec<crate::promote_gate::Bound<'_>> =
                ready.iter().map(|(r, s, o)| (r, s.clone(), o.clone())).collect();
            crate::promote_gate::gate_pass(g, &bound)?
        }
        None => BTreeMap::new(),
    };
    for (r, subj_id, obj_id) in &ready {
        let fid = text_of(r, "fact_id");
        if let Some(why) = held.get(&fid) {
            counts.still_open += 1;
            counts.held += 1;
            if row_str(r, "reject_reason") != Some(why.as_str()) {
                store.set_staged_status(&fid, "open", None, Some(why))?;
            }
            continue;
        }
        let r = r.clone();
        let subj_id = subj_id.clone();
        let pred = text_of(&r, "predicate");
        let obj_surface = obj_id.clone();
        let obj_id = obj_id.clone();
        let quals: Map<String, Value> = row_str(&r, "qualifiers_json")
            .filter(|t| !t.is_empty())
            .and_then(|t| serde_json::from_str::<Vec<String>>(t).ok())
            .unwrap_or_default()
            .iter()
            .filter_map(|q| q.split_once('=').map(|(a, b)| (a.to_string(), json!(b))))
            .collect();
        let object = if obj_surface.is_some() {
            obj_id.clone().unwrap_or_default()
        } else {
            text_of(&r, "object")
        };
        let parse = |k: &str| {
            row_str(&r, k)
                .filter(|t| !t.is_empty())
                .and_then(|t| tks_core::json::parse_str(t).ok())
        };
        let mut fact = json!({"subject": subj_id, "predicate": pred, "qualifiers": quals, "object": object,
            "object_entity_id": if obj_surface.is_some() { json!(obj_id) } else { Value::Null },
            "valid_from": r.get("valid_from"), "valid_to": r.get("valid_to"), "observed_at": r.get("observed_at"),
            "ingested_at": r.get("ingested_at"), "assertion_mode": r.get("assertion_mode"),
            "time_resolution": r.get("time_resolution"), "source_fidelity": r.get("source_fidelity"),
            "source_doc": r.get("source_doc"), "doc_id": r.get("doc_id"), "source_spans": parse("source_spans_json").unwrap_or_else(|| json!([])),
            "extractor_ver": r.get("extractor_ver"), "supersedes": r.get("supersedes"),
            "date_basis": parse("date_basis"), "date_confidence": r.get("date_confidence")});
        rewrite_cross_slot(store, &mut fact)?;
        store.ingest_fact(&fact)?;
        let pairs: Vec<(String, String)> = quals
            .iter()
            .map(|(k, v)| (k.clone(), v.as_str().unwrap_or_default().to_string()))
            .collect();
        let refs: Vec<(&str, &str)> = pairs.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
        let id_vf = tks_core::ids::id_valid_from_row(row_str(&r, "valid_from"), row_str(&r, "date_basis")); // RX-10
        let (pf, _) = fact_ids(&FactKey {
            subject: &subj_id,
            predicate: &pred,
            qualifiers: &refs,
            object: fact["object"].as_str().unwrap_or_default(),
            observed_at: &text_of(&r, "observed_at"),
            source_doc: &text_of(&r, "source_doc"),
            assertion_mode: &text_of(&r, "assertion_mode"),
            valid_from: id_vf.as_deref(),
        });
        store.set_staged_status(&fid, "promoted", Some(&pf), None)?;
        counts.promoted += 1;
    }
    Ok(counts)
}

/// Bind owner/subject surfaces that now resolve in the glossary (what a re-run of `commitments apply` would see). Only ever fills a
/// NULL entity id. `[{rec, side, entity}]`.
pub fn rebind_commitments(store: &dyn Store) -> Result<Vec<Value>> {
    rebind_commitments_in(store, None)
}

/// [`rebind_commitments`], then (given the workspace's corpus directory `log_dir`) the derived project of every stored row is
/// recomputed (`record_project.refresh(store, only_null=False)`, XF-1): a registry change can name, or once undone un-name, the
/// project of a row; a row newly linked is reported as side `project`.
pub fn rebind_commitments_in(store: &dyn Store, log_dir: Option<&std::path::Path>) -> Result<Vec<Value>> {
    let mut done: Vec<Value> = tks_engine::commitments::rebind(store)?
        .into_iter()
        .map(|b| json!({"rec": b.rec, "side": b.side, "entity": b.entity}))
        .collect();
    let Some(corpus) = log_dir else {
        return Ok(done);
    };
    if !store.has_column("commitments", "project_entity_id")? {
        return Ok(done);
    }
    let linked = |st: &dyn Store| -> Result<Vec<Row>> {
        st.query(
            "SELECT rec_id, project_entity_id FROM commitments WHERE project_entity_id IS NOT NULL ORDER BY rec_id",
            &[],
        )
    };
    let before: BTreeSet<String> = linked(store)?.iter().map(|r| text_of(r, "rec_id")).collect();
    // a database that is not a file (an in-memory store) keeps the refresh's cache beside the corpus, not in the current directory
    let db = std::path::Path::new(store.path());
    let out = db
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .map(std::path::Path::to_path_buf)
        .or_else(|| corpus.parent().map(std::path::Path::to_path_buf));
    let ws = tks_workspace::Workspace::at(store.path(), corpus, out, None);
    let res = tks_engine::record_project::refresh(store, &ws, None, false)?;
    if res.get("changed").and_then(Value::as_u64).unwrap_or(0) > 0 {
        for r in linked(store)? {
            if !before.contains(&text_of(&r, "rec_id")) {
                done.push(json!({"rec": r["rec_id"], "side": "project", "entity": r["project_entity_id"]}));
            }
        }
    }
    Ok(done)
}

/// Promote staged facts that now validate + re-bind commitments. Returns the exact effects:
/// `{"promoted": [{staged, fact, was_new, reject_reason}], "bound": [{rec, side, entity}]}`.
pub fn post_apply(store: &dyn Store) -> Result<Value> {
    post_apply_in(store, None)
}

/// [`post_apply`] with the workspace's corpus directory, so the derived projects are refreshed too ([`rebind_commitments_in`]).
pub fn post_apply_in(store: &dyn Store, log_dir: Option<&std::path::Path>) -> Result<Value> {
    let pre_facts: BTreeSet<String> = store
        .query("SELECT fact_id FROM facts", &[])?
        .iter()
        .map(|r| text_of(r, "fact_id"))
        .collect();
    let before_open: BTreeMap<String, Value> = store
        .staged_facts(Some("open"))?
        .iter()
        .map(|r| {
            (
                text_of(r, "fact_id"),
                r.get("reject_reason").cloned().unwrap_or(Value::Null),
            )
        })
        .collect_btree();
    promote_in(store, log_dir)?;
    let mut promoted = Vec::new();
    for r in store.query(
        "SELECT fact_id, promoted_fact_id FROM staged_facts WHERE status='promoted' ORDER BY fact_id",
        &[],
    )? {
        let fid = text_of(&r, "fact_id");
        if let Some(reason) = before_open.get(&fid) {
            let pf = text_of(&r, "promoted_fact_id");
            promoted.push(
                json!({"staged": fid, "fact": r.get("promoted_fact_id"), "was_new": !pre_facts.contains(&pf),
                                 "reject_reason": reason}),
            );
        }
    }
    // PG-1: rows the promotion gate held in this pass; undo restores their reason
    let mut held = Vec::new();
    for r in store.staged_facts(Some("open"))? {
        let fid = text_of(&r, "fact_id");
        if let Some(before) = before_open.get(&fid) {
            let now = row_str(&r, "reject_reason");
            if crate::promote_gate::is_held(now) && now != before.as_str() {
                held.push(json!({"staged": fid, "reject_reason": before}));
            }
        }
    }
    let mut out = json!({"promoted": promoted, "bound": rebind_commitments_in(store, log_dir)?});
    if !held.is_empty() {
        out["held"] = Value::Array(held);
    }
    Ok(out)
}

/// `counts`: `{open_clarifications, staged_open, owners_unresolved}`.
pub fn counts(store: &dyn Store) -> Result<Value> {
    let n = |sql: &str| -> Result<i64> {
        Ok(store
            .query(sql, &[])?
            .first()
            .and_then(|r| r.get("n"))
            .and_then(Value::as_i64)
            .unwrap_or(0))
    };
    let owners = if store.has_table("commitments")? {
        n("SELECT COUNT(*) n FROM commitments WHERE owner_surface IS NOT NULL AND owner_entity_id IS NULL")?
    } else {
        0
    };
    Ok(
        json!({"open_clarifications": n("SELECT COUNT(*) n FROM clarifications WHERE status='open'")?,
              "staged_open": n("SELECT COUNT(*) n FROM staged_facts WHERE status='open'")?,
              "owners_unresolved": owners}),
    )
}
