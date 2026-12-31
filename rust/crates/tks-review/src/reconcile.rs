//! `incremental.reconcile_and_apply` / `sync_term_evidence` / `stale_documents` over the Rust passes engine (IC-1..IC-4, SJ-4).

use crate::Result;
use serde_json::{Value, json};
use std::collections::BTreeSet;
use tks_incremental::{DigestInput, close_replaced, input_digest, is_current, stamp, stored_digest};
use tks_store::Store;
use tks_tasks::config::PassConfig;
use tks_tasks::session::{Env, Session};
use tks_workspace::Workspace;

/// The pass configuration of a workspace (`PassConfig.of(policies.passes)`).
#[must_use]
pub fn pass_config(ws: &Workspace) -> PassConfig {
    let o: serde_json::Map<String, Value> = ws
        .policies
        .passes
        .iter()
        .map(|(k, v)| (k.clone(), json!(v)))
        .collect();
    PassConfig::default().with_overrides(&Value::Object(o))
}

/// The documents with multi-pass state (`passes/<doc>/`), or `only`.
pub fn doc_ids(ws: &Workspace, only: Option<&[String]>) -> Result<Vec<String>> {
    match only.filter(|o| !o.is_empty()) {
        Some(o) => Ok(o.to_vec()),
        None => tks_passes::document::doc_ids(&ws.passes_base(), None),
    }
}

fn digest_input<'s>(ws: &Workspace, sess: &'s Session<'_>, cfg: &'s Value) -> DigestInput<'s> {
    DigestInput {
        doc_id: &sess.doc_id,
        sha: &sess.sha,
        revision: sess.revision,
        meta: &sess.meta,
        cfg,
        derive: ws.policies.derive,
        derive_rule_version: ws.policies.derive_rule_version,
        doc_dir: &sess.doc_dir,
    }
}

fn session<'a>(ws: &Workspace, store: &'a dyn Store, id: &str, cfg: &PassConfig) -> Result<Session<'a>> {
    let (meta, text) = Env { ws }.doc(id)?;
    Ok(
        Session::new(id, meta, text, store, &ws.passes_base(), cfg.clone(), true)
            .with_corpus_dir(&ws.corpus_dir)
            // `derive.rule_version(store)`: the workspace policy, else the built-in rule set
            .with_derive_rule_version(ws.policies.derive_rule_version),
    )
}

/// What one `reconcile_and_apply` did.
#[derive(Debug, Clone, Default)]
pub struct Reconciled {
    pub results: Vec<Value>,
    pub reconciled: Vec<String>,
    pub unchanged: Vec<String>,
    pub replaced_staged: Vec<String>,
}

/// `tasks.reconcile`: pass 4 for the documents whose inputs changed (all named ones with `force`), then apply, one auto-promotion
/// pass, then stamp.
pub fn reconcile_and_apply(
    ws: &Workspace,
    store: &dyn Store,
    only: Option<&[String]>,
    force: bool,
) -> Result<Reconciled> {
    reconcile_and_apply_with(ws, store, only, force, &pass_config(ws))
}

/// [`reconcile_and_apply`] with an explicit pass configuration (the dispatcher's `passes_cfg`, already merged with the policy).
pub fn reconcile_and_apply_with(
    ws: &Workspace,
    store: &dyn Store,
    only: Option<&[String]>,
    force: bool,
    cfg: &PassConfig,
) -> Result<Reconciled> {
    reconcile_and_apply_opts(ws, store, only, force, cfg, None)
}

/// The documents [`reconcile_and_apply_with`] would reconcile, in its order, writing nothing (`tasks.reconcile {dry_run: true}`,
/// DECISIONS QF-4).
pub fn plan_with(
    ws: &Workspace,
    store: &dyn Store,
    only: Option<&[String]>,
    cfg: &PassConfig,
) -> Result<Vec<String>> {
    let cfgv = cfg.asdict();
    let mut out = Vec::new();
    for id in doc_ids(ws, only)? {
        let sess = session(ws, store, &id, cfg)?;
        if sess.p(&["chunks.json"]).exists() && !is_current(&digest_input(ws, &sess, &cfgv), &sess.dir) {
            out.push(id);
        }
    }
    Ok(out)
}

/// [`reconcile_and_apply_with`] with the derive step forced on or off for this call (`tasks.reconcile {derive}`, QF-4). A call whose
/// derive setting differs from the workspace policy does not stamp its documents current, so the next ordinary reconcile redoes them
/// under the policy.
pub fn reconcile_and_apply_opts(
    ws: &Workspace,
    store: &dyn Store,
    only: Option<&[String]>,
    force: bool,
    cfg: &PassConfig,
    derive: Option<bool>,
) -> Result<Reconciled> {
    let derive_now = derive.unwrap_or(ws.policies.derive);
    let stamp_current = derive_now == ws.policies.derive;
    let cfgv = cfg.asdict();
    let base = ws.passes_base();
    let mut out = Reconciled::default();
    let mut again: BTreeSet<String> = BTreeSet::new();
    let mut batch = tks_passes::document::Batch::new(); // the batch-file entries of every reconciled document: one write per file
    let mut todo: Vec<(String, std::path::PathBuf, String)> = Vec::new();
    for id in doc_ids(ws, only)? {
        let sess = session(ws, store, &id, cfg)?;
        if !sess.p(&["chunks.json"]).exists() {
            continue;
        }
        let di = digest_input(ws, &sess, &cfgv);
        if !force && is_current(&di, &sess.dir) {
            out.unchanged.push(id);
            continue;
        }
        // reconciled before (SJ-4): a stamp, or a reconcile output of a document a same-revision redo reopened (`tks agent redo`
        // RP-2 removes the stamp; D34, WP07): the open staged facts its new answers no longer state are closed as replaced
        if stored_digest(&sess.dir).is_some()
            || (sess.p(&["reconciled.json"]).exists() && tks_tasks::redo::was_redone(&sess))
        {
            again.insert(id.clone());
        }
        let dg = input_digest(&di);
        let mut res = tks_passes::document::reconcile_doc_into(&sess, &base, derive_now, Some(&mut batch))
            .map_err(|e| tks_core::Error::new(tks_core::ErrorCode::Internal, e.to_string()))?;
        if let Some(m) = res.as_object_mut() {
            m.insert("doc".into(), json!(id));
        }
        out.results.push(res);
        todo.push((id, sess.dir.clone(), dg));
    }
    tks_passes::document::flush_batch(&mut batch)
        .map_err(|e| tks_core::Error::new(tks_core::ErrorCode::Internal, e.to_string()))?;
    let changed: Vec<String> = todo.iter().map(|t| t.0.clone()).collect();
    if !changed.is_empty() {
        tks_engine::extract::apply_selected(ws, store, Some(&changed), false)?;
        let made: BTreeSet<String> = tks_tasks::json::read_json(&ws.corpus_out().join("extractions.json"))
            .and_then(|v| v.as_array().cloned())
            .unwrap_or_default()
            .iter()
            .filter_map(|f| f.get("fact_id").and_then(Value::as_str).map(str::to_string))
            .collect();
        let again_changed: Vec<String> = changed.iter().filter(|d| again.contains(*d)).cloned().collect();
        out.replaced_staged = close_replaced(store, &again_changed, &made)?;
        tks_engine::commitments::apply_selected(ws, store, Some(&changed), false)?;
        tks_engine::after_ingest(store, ws, Some(&changed))?;
        // then the backlog rules over what the documents left open (`autopromote.after_ingest(backlog=True)`, the whole-ingest pass)
        if ws.policies.auto_promotion.enabled
            && let Err(e) = crate::backlog::run(store, ws, Some(&changed), None)
        {
            eprintln!("backlog rules skipped: {}: {}", e.code, e.message);
        }
        if stamp_current {
            for (_, dir, dg) in &todo {
                stamp(dir, dg)?;
            }
        }
    }
    out.reconciled = changed;
    Ok(out)
}

/// Term evidence of every named document (default: all) from its multi-pass state, as a reconcile writes it. Idempotent.
pub fn sync_term_evidence(ws: &Workspace, store: &dyn Store, only: Option<&[String]>) -> Result<usize> {
    let cfg = pass_config(ws);
    let mut n = 0;
    for id in doc_ids(ws, only)? {
        let sess = session(ws, store, &id, &cfg)?;
        if sess.p(&["chunks.json"]).exists() {
            n += tks_passes::document::sync_all_term_evidence(&sess)
                .map_err(|e| tks_core::Error::new(tks_core::ErrorCode::Internal, e.to_string()))?;
        }
    }
    Ok(n)
}

/// Documents with multi-pass state that are not current (a run would reconcile them).
pub fn stale_documents(ws: &Workspace, store: &dyn Store, only: Option<&[String]>) -> Result<Vec<String>> {
    let cfg = pass_config(ws);
    let cfgv = cfg.asdict();
    let mut out = Vec::new();
    for id in doc_ids(ws, only)? {
        let sess = session(ws, store, &id, &cfg)?;
        if sess.p(&["chunks.json"]).exists() && !is_current(&digest_input(ws, &sess, &cfgv), &sess.dir) {
            out.push(id);
        }
    }
    Ok(out)
}
