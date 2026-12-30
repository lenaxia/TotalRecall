//! SG-3 (sg-fix): `tks daily finish` closes the open review rows (`clarifications`) that are already answered, each as one automatic
//! decision in `review_audit` (actor `auto`, action [`crate::decide::CLOSE_ACTION`]) that `clarifications.undo {decision_id}` /
//! `auto.revert` undo like any other (only the clarification row is restored):
//!
//! * rule A, merged: the surface (case and whitespace folded) is the name or an alias of exactly one entity: status `auto`, that entity;
//! * rule B, superseded: an earlier revision of the first document naming it held the surface, and no current text of a document that
//!   names it (its first document, its mentions, its staged entities) does: status `superseded`.
//!
//! A row rule B closed is opened again (its decision undone) at a later run when a current text names the surface again. Written with
//! `serde_json` maps only (no new generic collections), to keep the shipped binary small (R-2b).
//!
//! SG3-1 (debt10-fix SG3-UNDO): a person's undo sticks. Each close writes its evidence ([`evidence`]: the entities the registry
//! answers the surface with, and the documents rule B reads with their current revisions) into its audit's `before_json`. A surface
//! whose newest close is undone is not planned again while its evidence equals that close's; a new registry answer or a new
//! revision of one of those documents (or a new document naming it) lets the rules look at it again. A close written before SG3-1
//! (no evidence) keeps its undo for good.

use crate::decide::CLOSE_ACTION;
use crate::error::Result;
use serde_json::{Map, Value, json};
use tks_store::{Store, row_str};

/// The status rule B gives a row.
pub const SUPERSEDED: &str = "superseded";

/// Lower case, whitespace runs as one space, trimmed.
#[must_use]
pub fn fold(s: &str) -> String {
    let mut out = String::new();
    for w in s.split_whitespace() {
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(w);
    }
    out.to_lowercase()
}

fn doc_key(d: &str) -> &str {
    d.strip_suffix(".md").unwrap_or(d)
}

fn text(r: &Map<String, Value>, k: &str) -> String {
    row_str(r, k).unwrap_or_default().to_string()
}

/// `{folded key -> [values]}` of a two-column query.
fn group(store: &dyn Store, sql: &str, key: &str, val: &str, out: &mut Map<String, Value>) -> Result<()> {
    for r in store.query(sql, &[])? {
        let v = json!(doc_key(&text(&r, val)));
        let e = out.entry(fold(&text(&r, key))).or_insert_with(|| json!([]));
        if let Some(a) = e.as_array_mut()
            && !a.contains(&v)
        {
            a.push(v);
        }
    }
    Ok(())
}

/// Is the folded `surface` in no current text of `first` or of a document `named` lists for it? `texts` caches folded texts.
fn gone(
    store: &dyn Store,
    named: &Map<String, Value>,
    texts: &mut Map<String, Value>,
    surface: &str,
    first: &str,
) -> Result<bool> {
    let s = fold(surface);
    let mut docs = vec![json!(doc_key(first))];
    if let Some(a) = named.get(&s).and_then(Value::as_array) {
        docs.extend(a.iter().cloned());
    }
    for d in docs {
        let d = d.as_str().unwrap_or_default().to_string();
        if !texts.contains_key(&d) {
            let rows = store.query(
                "SELECT r.text FROM documents d JOIN document_revisions r ON r.doc_id=d.doc_id AND r.revision=d.current_revision \
                 WHERE d.doc_id=?",
                &[json!(d)],
            )?;
            let t = rows.first().map(|r| fold(&text(r, "text"))).unwrap_or_default();
            texts.insert(d.clone(), json!(t));
        }
        if texts[&d].as_str().is_some_and(|t| t.contains(&s)) {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Rule B's evidence that a revision took the surface out: an earlier revision of `first` names it (a surface no revision ever held
/// is the extractor's wording, not something a revision answered).
fn was_named(store: &dyn Store, first: &str, surface: &str) -> Result<bool> {
    let s = fold(surface);
    for r in store.query(
        "SELECT r.text FROM document_revisions r JOIN documents d ON d.doc_id=r.doc_id WHERE r.doc_id=? AND r.revision < d.current_revision \
         ORDER BY r.revision",
        &[json!(first)],
    )? {
        if fold(&text(&r, "text")).contains(&s) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// SG3-1: the evidence the rules read for a surface: `{entities: [the registry's answers], texts: [[doc, current revision]]}` (the
/// first document, then the documents `named` lists, as [`gone`] reads them).
fn evidence(
    store: &dyn Store,
    entity: &Map<String, Value>,
    named: &Map<String, Value>,
    surface: &str,
    first: &str,
) -> Result<Value> {
    let s = fold(surface);
    let mut texts = Vec::new();
    let mut docs = vec![json!(doc_key(first))];
    if let Some(a) = named.get(&s).and_then(Value::as_array) {
        docs.extend(a.iter().cloned());
    }
    for d in docs {
        let rev = store
            .query(
                "SELECT current_revision FROM documents WHERE doc_id=?",
                std::slice::from_ref(&d),
            )?
            .first()
            .map_or(Value::Null, |r| r["current_revision"].clone());
        texts.push(json!([d, rev]));
    }
    Ok(json!({"entities": entity.get(&s).cloned().unwrap_or_else(|| json!([])), "texts": texts}))
}

/// Close what rules A and B close and reopen what rule B closed and a document names again; `dry_run` writes nothing. Answers
/// `{closed: {A, B}, reopened: [{audit_id, surface}], decisions: [{surface, rule, status, entity_id?, audit_id?}], undone_kept}`
/// (`undone_kept`: open rows a person's undo keeps open, SG3-1).
///
/// # Errors
/// A store failure; nothing is written then.
#[allow(clippy::too_many_lines)]
pub fn run(store: &dyn Store, dry_run: bool) -> Result<Value> {
    let mut entity = Map::new();
    group(
        store,
        "SELECT entity_id, name FROM entities ORDER BY entity_id",
        "name",
        "entity_id",
        &mut entity,
    )?;
    group(
        store,
        "SELECT entity_id, alias FROM entity_aliases ORDER BY entity_id, alias",
        "alias",
        "entity_id",
        &mut entity,
    )?;
    let mut revised = Map::new();
    for r in store.query(
        "SELECT doc_id FROM documents WHERE current_revision > 1 ORDER BY doc_id",
        &[],
    )? {
        revised.insert(text(&r, "doc_id"), Value::Bool(true));
    }
    let mut named = Map::new();
    group(
        store,
        "SELECT surface, doc FROM unresolved_mentions ORDER BY surface, doc",
        "surface",
        "doc",
        &mut named,
    )?;
    group(
        store,
        "SELECT surface, doc FROM staged_entities ORDER BY surface, doc",
        "surface",
        "doc",
        &mut named,
    )?;
    // SG3-1: the newest close of each surface (by its match key): undone or not, and the evidence it closed on
    let mut newest = Map::new();
    for r in store.query(
        "SELECT surfaces_json, before_json, undone_at FROM review_audit WHERE action=? ORDER BY seq",
        &[json!(CLOSE_ACTION)],
    )? {
        let parse =
            |k: &str| tks_core::json::parse_str(row_str(&r, k).unwrap_or("null")).unwrap_or(Value::Null);
        let f = parse("surfaces_json")[0].as_str().unwrap_or_default().to_string();
        let undone = row_str(&r, "undone_at").is_some_and(|u| !u.is_empty());
        newest.insert(
            crate::key_of(&f),
            json!({"undone": undone, "evidence": parse("before_json")["evidence"]}),
        );
    }
    let mut texts = Map::new();
    let mut plan = Vec::new();
    let mut kept = 0;
    for r in store.pending_clarifications()? {
        let (surface, first) = (text(&r, "surface"), text(&r, "first_doc"));
        if let Some(n) = newest.get(&crate::key_of(&surface))
            && n["undone"] == true
            && (n["evidence"].is_null()
                || n["evidence"] == evidence(store, &entity, &named, &surface, &first)?)
        {
            kept += 1;
            continue;
        }
        let es = entity
            .get(&fold(&surface))
            .and_then(Value::as_array)
            .filter(|a| a.len() == 1);
        let (rule, status, e) = if let Some(es) = es {
            ("A", "auto", es[0].clone())
        } else if revised.contains_key(doc_key(&first))
            && gone(store, &named, &mut texts, &surface, &first)?
            && was_named(store, doc_key(&first), &surface)?
        {
            ("B", SUPERSEDED, Value::Null)
        } else {
            continue;
        };
        plan.push((
            r,
            json!({"surface": surface, "rule": rule, "status": status, "entity_id": e}),
            evidence(store, &entity, &named, &surface, &first)?,
        ));
    }
    let mut reopen = Vec::new();
    for r in store.query(
        "SELECT audit_id, surfaces_json, before_json FROM review_audit WHERE action=? AND undone_at IS NULL ORDER BY seq",
        &[json!(CLOSE_ACTION)],
    )? {
        let parse = |k: &str| tks_core::json::parse_str(row_str(&r, k).unwrap_or("null")).unwrap_or(Value::Null);
        let (forms, before) = (parse("surfaces_json"), parse("before_json"));
        let f = forms[0].as_str().unwrap_or_default();
        let first = before["clarifications"][crate::key_of(f)]["first_doc"].as_str().unwrap_or_default();
        if before["rule"] == "B" && !gone(store, &named, &mut texts, f, first)? {
            reopen.push(json!({"audit_id": r["audit_id"], "surface": f}));
        }
    }
    let (mut a, mut b) = (0, 0);
    let mut out = Vec::new();
    store.begin()?;
    let res = (|| -> Result<()> {
        let now = store.now_iso();
        for (r, mut d, ev) in plan {
            let surface = d["surface"].as_str().unwrap_or_default().to_string();
            if d["rule"] == "A" {
                a += 1;
            } else {
                b += 1;
            }
            if !dry_run {
                let before = json!({"clarifications": {crate::key_of(&surface): r}, "rule": d["rule"], "log_lines": [], "evidence": ev});
                let answer = format!("sg3-close-{}", d["rule"].as_str().unwrap_or_default());
                let aid = crate::insert_audit(
                    store,
                    "sg3",
                    CLOSE_ACTION,
                    std::slice::from_ref(&surface),
                    &answer,
                    &before,
                    "auto",
                )?;
                store.execute(
                    "UPDATE clarifications SET status=?, entity_id=?, resolved_at=? WHERE id=? AND status='open'",
                    &[d["status"].clone(), d["entity_id"].clone(), json!(now), crate::cid_of(&surface).into()],
                )?;
                d["audit_id"] = json!(aid);
            }
            out.push(d);
        }
        if !dry_run {
            for x in &reopen {
                match crate::undo_audit_unlogged(store, x["audit_id"].as_str().unwrap_or_default(), None) {
                    Ok(_) => {}
                    Err(crate::TriageError::Store(e)) => return Err(e),
                    Err(crate::TriageError::Decision(d)) => {
                        return Err(tks_core::Error::new(tks_core::ErrorCode::Internal, d.message));
                    }
                }
            }
        }
        Ok(())
    })();
    match res {
        Ok(()) => store.commit()?,
        Err(e) => {
            let _ = store.rollback();
            return Err(e);
        }
    }
    Ok(json!({"closed": {"A": a, "B": b}, "reopened": reopen, "decisions": out, "undone_kept": kept}))
}

#[cfg(test)]
mod measure {
    #![allow(clippy::unwrap_used)]
    /// sg-fix measurement (not in the gate): the rows `autoclose` would close on a store copy, read only. `SG3_DB` the copy's `tks.db`,
    /// `SG3_OUT` the JSON report.
    #[test]
    #[ignore = "measurement on a store copy; SG3_DB / SG3_OUT"]
    fn measure_sg3_on_a_copy() {
        let (Ok(db), Ok(out)) = (std::env::var("SG3_DB"), std::env::var("SG3_OUT")) else {
            return;
        };
        let s = tks_store::SqliteStore::open_read_only(&db).unwrap();
        let rep = super::run(&s, true).unwrap();
        std::fs::write(out, tks_core::pyjson::dumps(&rep)).unwrap();
    }
}
