//! Loading and producing evidence: the `term_evidence` table and the persisted scan (`scan_evidence`). (The rows from lookup sources
//! went with the sources, sources-prune SP-2.)

use crate::deps::{Hit, canon_type, initials_ok, looks_acronym, nkey, squash};
use crate::model::{Ev, Result, is_expansion_form, is_glossary_form};
use serde_json::{Map, Value, json};
use tks_core::SortDyn;
use tks_core::pyval::{py_str, truthy};
use tks_store::Store;

// ------------------------------------------------------------------------------------------------ term_evidence

fn text_col(r: &Map<String, Value>, k: &str) -> Option<String> {
    r.get(k).filter(|v| truthy(v)).map(py_str)
}

/// `term_evidence_rows(store)`: rows of the multi-pass extractor's `term_evidence` table, tolerant of missing / extra columns.
pub fn term_evidence_rows(store: &dyn Store) -> Result<Vec<Ev>> {
    if !store.has_table("term_evidence")? {
        return Ok(Vec::new());
    }
    let mut cols = store.columns("term_evidence")?;
    cols.sort_dyn();
    cols.dedup();
    let d = store.dialect();
    let order: Vec<String> = cols.iter().map(|c| d.nulls_first(c)).collect();
    let rows = store.query(
        &format!("SELECT * FROM term_evidence ORDER BY {}", order.join(", ")),
        &[],
    )?;
    let has = |c: &str| cols.iter().any(|x| x == c);
    let mut out = Vec::new();
    for r in rows {
        let term = text_col(&r, "term_surface")
            .or_else(|| text_col(&r, "term_norm"))
            .unwrap_or_default();
        let defn: Option<String> = if has("definition") {
            r.get("definition").filter(|v| !v.is_null()).map(py_str)
        } else {
            None
        };
        let doc = text_col(&r, "doc")
            .or_else(|| text_col(&r, "source_doc"))
            .unwrap_or_default();
        if term.is_empty() || doc.is_empty() {
            continue;
        }
        let form = if has("definition_form") {
            text_col(&r, "definition_form").unwrap_or_default().to_lowercase()
        } else {
            String::new()
        };
        let defn_truthy = defn.as_deref().is_some_and(|s| !s.is_empty());
        let (mut exp, mut strength) = (None, 0.6);
        if is_expansion_form(&form)
            || (defn_truthy && looks_acronym(&term) && initials_ok(&term, defn.as_deref().unwrap_or("")))
        {
            exp.clone_from(&defn);
            strength = 0.9;
        } else if is_glossary_form(Some(form.as_str())) {
            strength = 1.0;
        }
        let quote_src = text_col(&r, "quote")
            .or_else(|| defn.clone().filter(|s| !s.is_empty()))
            .unwrap_or_else(|| term.clone());
        let kind_guess = if has("kind_guess") {
            canon_type(
                r.get("kind_guess")
                    .filter(|v| !v.is_null())
                    .map(py_str)
                    .as_deref(),
            )
        } else {
            None
        };
        let consistent = if exp.as_deref().is_some_and(|s| !s.is_empty()) && looks_acronym(&term) {
            Some(true)
        } else {
            None
        };
        out.push(Ev {
            term_norm: nkey(&term),
            term,
            expansion: exp,
            definition: defn,
            pattern: "term_evidence".into(),
            strength,
            start: None,
            end: None,
            quote: squash(&quote_src),
            doc,
            kind_guess,
            consistent,
            fidelity: None,
            reverse: false,
            form: Some(form),
            src: None,
        });
    }
    Ok(out)
}

// ------------------------------------------------------------------------------------------------ the persisted scan

/// `_persist_scan(store, doc, hits, fidelity)`: replace the stored scan rows of one document.
pub fn persist_scan(store: &dyn Store, doc: &str, hits: &[Hit], fidelity: Option<&str>) -> Result<()> {
    store.execute("DELETE FROM scan_evidence WHERE doc=?", &[json!(doc)])?;
    for h in hits {
        store.execute(
            "INSERT INTO scan_evidence (doc, term_norm, term_surface, expansion, definition, quote, start_off, end_off, \
             pattern, strength, kind_guess, fidelity, reverse) VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?)",
            &[
                json!(doc),
                json!(h.term_norm),
                json!(h.term),
                json!(h.expansion),
                json!(h.definition),
                json!(h.quote),
                json!(h.start),
                json!(h.end),
                json!(h.pattern),
                json!(h.strength),
                json!(h.kind_guess),
                json!(fidelity),
                json!(i64::from(h.reverse)),
            ],
        )?;
    }
    Ok(())
}

fn opt_text(v: Option<&Value>) -> Option<String> {
    v.filter(|x| !x.is_null()).map(py_str)
}

/// `_load_scan(store)`: every persisted scan row, in a total order.
pub fn load_scan(store: &dyn Store) -> Result<Vec<Ev>> {
    let d = store.dialect();
    let sql = format!(
        "SELECT * FROM scan_evidence ORDER BY doc, term_norm, {}, {}, pattern, term_surface, quote, {}, {}, strength, {}, {}, reverse",
        d.nulls_first("start_off"),
        d.nulls_first("end_off"),
        d.nulls_first("expansion"),
        d.nulls_first("definition"),
        d.nulls_first("kind_guess"),
        d.nulls_first("fidelity"),
    );
    let mut out = Vec::new();
    for r in store.query(&sql, &[])? {
        let pattern = opt_text(r.get("pattern")).unwrap_or_default();
        out.push(Ev {
            term: opt_text(r.get("term_surface")).unwrap_or_default(),
            term_norm: opt_text(r.get("term_norm")).unwrap_or_default(),
            expansion: opt_text(r.get("expansion")),
            definition: opt_text(r.get("definition")),
            consistent: if pattern == "phrase_initialism" || pattern == "initialism_phrase" {
                Some(true)
            } else {
                None
            },
            pattern,
            strength: r.get("strength").and_then(Value::as_f64).unwrap_or(0.0),
            start: r.get("start_off").and_then(Value::as_i64),
            end: r.get("end_off").and_then(Value::as_i64),
            quote: opt_text(r.get("quote")).unwrap_or_default(),
            doc: opt_text(r.get("doc")).unwrap_or_default(),
            kind_guess: opt_text(r.get("kind_guess")),
            fidelity: opt_text(r.get("fidelity")),
            reverse: r.get("reverse").is_some_and(truthy),
            form: None,
            src: None,
        });
    }
    Ok(out)
}

/// A scanner hit as an evidence row of document `doc` (`{**h, "doc": doc, "fidelity": ftype}`).
#[must_use]
pub fn hit_to_ev(h: &Hit, doc: &str, fidelity: Option<&str>) -> Ev {
    Ev {
        term: h.term.clone(),
        term_norm: h.term_norm.clone(),
        expansion: h.expansion.clone(),
        definition: h.definition.clone(),
        pattern: h.pattern.to_string(),
        strength: h.strength,
        start: Some(h.start),
        end: Some(h.end),
        quote: h.quote.clone(),
        doc: doc.to_string(),
        kind_guess: h.kind_guess.map(str::to_string),
        consistent: h.consistent,
        fidelity: fidelity.map(str::to_string),
        reverse: h.reverse,
        form: None,
        src: None,
    }
}
