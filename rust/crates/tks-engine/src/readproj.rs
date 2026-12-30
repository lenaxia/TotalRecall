//! `tks/readproj.py`: read-time projections of stored rows, applied above the store and nowhere else (RA-4):
//!
//! 1. junk: a fact whose `claim_key` has a JUNK event gets `dismissed: true`;
//! 2. date: a `target_date` fact whose quote makes its date the deadline of another clause (EV-7, `tks_dates::items::other_clause`) is folded
//!    as evidence: `assertion_mode` HEDGED, the stored mode in `stored_assertion_mode`, the reason in `date_other_clause`;
//! 3. addressee: applied by the row builders through `Retriever::addressees`;
//! 4. auto provenance: `read::provenance_of`.

use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use tks_core::CollectBTree;
use tks_store::{Result, Row, Store, row_str};

/// `subject_forms(store, ids)`: `{entity id: [id, names in name order, aliases in alias order]}` in two queries.
pub fn subject_forms(store: &dyn Store, ids: &[String]) -> Result<BTreeMap<String, Vec<String>>> {
    let mut out: BTreeMap<String, Vec<String>> =
        ids.iter().map(|i| (i.clone(), vec![i.clone()])).collect_btree();
    if ids.is_empty() {
        return Ok(out);
    }
    let marks = vec!["?"; ids.len()].join(",");
    let params: Vec<Value> = ids.iter().map(|i| json!(i)).collect();
    for (sql, col) in [
        (
            format!(
                "SELECT entity_id, name FROM entities WHERE entity_id IN ({marks}) ORDER BY entity_id, name"
            ),
            "name",
        ),
        (
            format!(
                "SELECT entity_id, alias FROM entity_aliases WHERE entity_id IN ({marks}) ORDER BY entity_id, alias"
            ),
            "alias",
        ),
    ] {
        for x in store.query(&sql, &params)? {
            if let (Some(e), Some(v)) = (row_str(&x, "entity_id"), x.get(col).and_then(Value::as_str))
                && let Some(slot) = out.get_mut(e)
            {
                slot.push(v.to_string());
            }
        }
    }
    Ok(out)
}

/// The first source span's quote of a fact row (a string, or an object's `quote`).
fn first_quote(r: &Row) -> Option<String> {
    let spans: Value = tks_core::json::parse_str(row_str(r, "source_spans_json").unwrap_or("[]"))
        .unwrap_or(Value::Array(Vec::new()));
    let a = spans.as_array()?;
    let x = a.iter().find(|x| match x {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::String(s) => !s.is_empty(),
        Value::Array(v) => !v.is_empty(),
        Value::Object(o) => !o.is_empty(),
        Value::Number(n) => n.as_f64().is_some_and(|f| f != 0.0),
    })?;
    match x {
        Value::String(s) => Some(s.clone()),
        Value::Object(o) => o.get("quote").and_then(Value::as_str).map(str::to_string),
        _ => None,
    }
}

/// `readproj.facts(store, rows)`: projections 1 and 2 applied to fact rows, in place.
pub fn facts(store: &dyn Store, rows: &mut [Row]) -> Result<()> {
    let dis = store.dismissed_claims()?;
    for r in rows.iter_mut() {
        let d = dis.contains(row_str(r, "claim_key").unwrap_or(""));
        r.insert("dismissed".into(), json!(d));
    }
    let todo: Vec<usize> = rows
        .iter()
        .enumerate()
        .filter(|(_, r)| {
            row_str(r, "predicate") == Some("target_date") && row_str(r, "assertion_mode") != Some("HEDGED")
        })
        .map(|(k, _)| k)
        .collect();
    if todo.is_empty() {
        return Ok(());
    }
    let ids: Vec<String> = todo
        .iter()
        .filter_map(|&k| row_str(&rows[k], "subject").map(str::to_string))
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let forms = subject_forms(store, &ids)?;
    for k in todo {
        let subj = row_str(&rows[k], "subject").unwrap_or("").to_string();
        let empty = Vec::new();
        let f = forms.get(&subj).unwrap_or(&empty);
        if let Some(why) = tks_dates::items::other_clause(first_quote(&rows[k]).as_deref(), f) {
            let r = &mut rows[k];
            let stored = r.get("assertion_mode").cloned().unwrap_or(Value::Null);
            r.insert("stored_assertion_mode".into(), stored);
            r.insert("assertion_mode".into(), json!("HEDGED"));
            r.insert("date_other_clause".into(), json!(why));
        }
    }
    Ok(())
}

fn parse_json(text: Option<&str>, default: Value) -> Value {
    match text.filter(|t| !t.is_empty()) {
        Some(t) => tks_core::json::parse_str(t).unwrap_or(default),
        None => default,
    }
}

/// `auto_basis(d)`: `confidence 0.93, 2 docs` / `confidence 0.93, source:people` / `confidence 0.93, 1 doc, source:people`.
#[must_use]
pub fn auto_basis(d: &Row) -> String {
    let ev = parse_json(row_str(d, "evidence_json"), json!([]));
    let rows = ev.as_array().map_or(&[][..], Vec::as_slice);
    let is_src = |e: &Value| e.get("origin").and_then(Value::as_str) == Some("source");
    let py = tks_core::pyval::py_str;
    let docs: BTreeSet<String> = rows
        .iter()
        .filter(|e| !is_src(e))
        .map(|e| e.get("doc").map_or_else(|| "None".into(), py))
        .collect();
    let srcs: BTreeSet<String> = rows
        .iter()
        .filter(|e| is_src(e))
        .map(|e| e.get("source").map_or_else(|| "None".into(), py))
        .collect();
    let conf = d.get("confidence").and_then(Value::as_f64).unwrap_or(0.0);
    let mut bits = vec![format!(
        "confidence {}",
        tks_core::numeric::fmt(conf, 2).unwrap_or_else(|_| format!("{conf}"))
    )];
    if !docs.is_empty() || srcs.is_empty() {
        let n = docs.len();
        bits.push(format!("{n} doc{}", if n == 1 { "" } else { "s" }));
    }
    bits.extend(srcs.iter().map(|x| format!("source:{x}")));
    bits.join(", ")
}

/// `provenance_maps(store)`: the rows touched by a live automatic decision (state `auto` / `auto_contradicted`), projection 4.
pub fn provenance_maps(store: &dyn Store) -> Result<crate::read::Provenance> {
    let mut out = crate::read::Provenance::default();
    if !store.has_table("auto_decisions")? {
        return Ok(out);
    }
    let py = tks_core::pyval::py_str;
    for d in store.query(
        &format!(
            "SELECT * FROM auto_decisions WHERE state IN ('auto','auto_contradicted') ORDER BY {}",
            store.dialect().decision_order(false)
        ),
        &[],
    )? {
        let mut txt = format!("auto ({})", auto_basis(&d));
        if row_str(&d, "state") == Some("auto_contradicted") {
            txt.push_str(" CONTRADICTED");
        }
        let t = parse_json(row_str(&d, "touched_json"), json!({}));
        for f in t.get("facts").and_then(Value::as_array).into_iter().flatten() {
            out.facts.insert(py(f), txt.clone());
        }
        for r in t.get("records").and_then(Value::as_array).into_iter().flatten() {
            out.records.insert(py(r), txt.clone());
        }
        if let Some(e) = t.get("entity").filter(|e| tks_core::pyval::truthy(e)) {
            out.entities.insert(py(e), txt.clone());
        }
    }
    Ok(out)
}
