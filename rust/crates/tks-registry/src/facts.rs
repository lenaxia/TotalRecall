//! Rebinding CONFIRMED facts when a registry decision moves a surface (DECISIONS SF-1..SF-4).
//!
//! A `facts` row stores its subject and entity object as entity ids, not the surface the extraction read, and its `fact_id`,
//! `claim_key` and `slot_key` hash the subject (the id and the claim key also the object). The only written evidence of the
//! surface a row keeps is its quote (`source_spans_json`). So a split or an alias removal rebinds a fact side bound to the old
//! entity when its quote names a surface that now resolves to the other entity AND names no surface that still resolves to the
//! old one (a quote that names both stays put). The row gets the ids the stored answers give it on the next rebuild (the same
//! [`tks_core::ids::fact_ids`] payload with the new entity; RX-10's `valid_from` rule kept), and every structural reference to
//! the old id follows: `staged_facts.promoted_fact_id`, `soft_links.fact_id`, `row_revisions` (kind `fact`), `facts.supersedes`,
//! `review_audit.effects_json` and `auto_decisions.touched_json`. The copies of registry-log lines inside
//! `review_audit.before_json` are history and are never rewritten (the undo of a review row removes those lines by their text).
//!
//! Each rebind is recorded (`{old, new, side, from, to, refs}`) in the registry event, and [`restore`] undoes it exactly: the
//! reverse rebind of the same row and the reverse rewrite of the recorded references only, so `statedump` is equal.

use crate::Result;
use serde_json::{Value, json};
use std::collections::BTreeSet;
use tks_core::ids::{FactKey, canonical_qualifiers, fact_ids, id_valid_from_row};
use tks_store::{Row, Store, row_str};
use tks_textnorm::casefold;

/// The tables and columns whose text may hold a fact id inside JSON (`"<id>"`), keyed by their primary key column.
const JSON_REFS: [(&str, &str, &str); 2] = [
    ("review_audit", "audit_id", "effects_json"),
    ("auto_decisions", "decision_id", "touched_json"),
];

/// Does `hay` (casefolded) contain `needle` (casefolded) with a non-alphanumeric character (or an end) on each side?
fn names(hay: &str, needle: &str) -> bool {
    if needle.is_empty() {
        return false;
    }
    let mut from = 0;
    while let Some(i) = hay[from..].find(needle) {
        let at = from + i;
        let end = at + needle.len();
        let before = hay[..at].chars().next_back().is_none_or(|c| !c.is_alphanumeric());
        let after = hay[end..].chars().next().is_none_or(|c| !c.is_alphanumeric());
        if before && after {
            return true;
        }
        from = at + hay[at..].chars().next().map_or(1, char::len_utf8);
    }
    false
}

fn quote_of(r: &Row) -> String {
    let spans = row_str(r, "source_spans_json")
        .and_then(|t| tks_core::json::parse_str(t).ok())
        .unwrap_or(Value::Null);
    let parts: Vec<String> = spans
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(casefold)
        .collect();
    parts.join("\n")
}

/// `(fact_id, claim_key, slot_key)` of a stored row whose `side` (`subject` / `object`) names `entity`.
fn ids_with(r: &Row, side: &str, entity: &str) -> (String, String, String) {
    let g = |k: &str| row_str(r, k).unwrap_or("").to_string();
    let subject = if side == "subject" {
        entity.to_string()
    } else {
        g("subject")
    };
    let object = if side == "object" {
        entity.to_string()
    } else {
        g("object")
    };
    let quals: Vec<String> = row_str(r, "qualifiers_json")
        .and_then(|t| tks_core::json::parse_str(t).ok())
        .and_then(|v| v.as_array().cloned())
        .unwrap_or_default()
        .iter()
        .filter_map(|v| v.as_str().map(str::to_string))
        .collect();
    let pairs: Vec<(&str, &str)> = quals
        .iter()
        .map(|q| q.split_once('=').unwrap_or((q.as_str(), "")))
        .collect();
    let vf = id_valid_from_row(row_str(r, "valid_from"), row_str(r, "date_basis"));
    let predicate = g("predicate");
    let (fid, ck) = fact_ids(&FactKey {
        subject: &subject,
        predicate: &predicate,
        qualifiers: &pairs,
        object: &object,
        observed_at: row_str(r, "observed_at").unwrap_or(""),
        source_doc: row_str(r, "source_doc").unwrap_or(""),
        assertion_mode: row_str(r, "assertion_mode").unwrap_or(""),
        valid_from: vf.as_deref(),
    });
    let sk = format!(
        "{subject}|{predicate}|{}",
        canonical_qualifiers(pairs.iter().copied()).join(",")
    );
    (fid, ck, sk)
}

fn fact_row(store: &dyn Store, fid: &str) -> Result<Option<Row>> {
    Ok(store
        .query("SELECT * FROM facts WHERE fact_id=?", &[json!(fid)])?
        .into_iter()
        .next())
}

/// Move one row from `from` to `to` on `side`; rewrite the references (all of them when `only` is `None`, else exactly the
/// recorded ones). Returns the new id and the references rewritten, or `None` when the target id is taken (the row stays).
fn rekey(
    store: &dyn Store,
    r: &Row,
    side: &str,
    to: &str,
    only: Option<&[Value]>,
) -> Result<Option<(String, Vec<Value>)>> {
    let old = row_str(r, "fact_id").unwrap_or("").to_string();
    let (nid, ck, sk) = ids_with(r, side, to);
    if nid != old && fact_row(store, &nid)?.is_some() {
        return Ok(None);
    }
    if side == "subject" {
        store.execute(
            "UPDATE facts SET fact_id=?, claim_key=?, slot_key=?, subject=? WHERE fact_id=?",
            &[json!(nid), json!(ck), json!(sk), json!(to), json!(old)],
        )?;
    } else {
        store.execute(
            "UPDATE facts SET fact_id=?, claim_key=?, object=?, object_entity_id=? WHERE fact_id=?",
            &[json!(nid), json!(ck), json!(to), json!(to), json!(old)],
        )?;
    }
    let mut refs = Vec::new();
    let want = |t: &str, k: &str| -> bool {
        only.is_none_or(|o| {
            o.iter().any(|x| {
                x.get(0).and_then(Value::as_str) == Some(t) && x.get(1).and_then(Value::as_str) == Some(k)
            })
        })
    };
    // plain id columns
    for (table, col, extra) in [
        ("staged_facts", "promoted_fact_id", ""),
        ("soft_links", "fact_id", ""),
        ("row_revisions", "row_id", " AND row_kind='fact'"),
        ("facts", "supersedes", ""),
    ] {
        if !store.has_table(table)? {
            continue;
        }
        let tag = format!("{table}.{col}");
        if !want(&tag, "*") {
            continue;
        }
        let n = store.execute(
            &format!("UPDATE {table} SET {col}=? WHERE {col}=?{extra}"),
            &[json!(nid), json!(old)],
        )?;
        if n > 0 {
            refs.push(json!([tag, "*", n]));
        }
    }
    // ids inside JSON text
    let (qo, qn) = (format!("\"{old}\""), format!("\"{nid}\""));
    for (table, keycol, col) in JSON_REFS {
        if !store.has_table(table)? || !store.has_column(table, col)? {
            continue;
        }
        let tag = format!("{table}.{col}");
        for row in store.query(
            &format!("SELECT {keycol} AS k, {col} AS v FROM {table} WHERE {col} LIKE ? ORDER BY {keycol}"),
            &[json!(format!("%{old}%"))],
        )? {
            let (Some(k), Some(v)) = (row_str(&row, "k"), row_str(&row, "v")) else {
                continue;
            };
            if !v.contains(&qo) || !want(&tag, k) {
                continue;
            }
            store.execute(
                &format!("UPDATE {table} SET {col}=? WHERE {keycol}=?"),
                &[json!(v.replace(&qo, &qn)), json!(k)],
            )?;
            refs.push(json!([tag, k]));
        }
    }
    Ok(Some((nid, refs)))
}

/// [`rekey`] of one row with every reference rewritten (the merge of an entity, [`crate::merge`]).
pub(crate) fn rekey_row(
    store: &dyn Store,
    r: &Row,
    side: &str,
    to: &str,
) -> Result<Option<(String, Vec<Value>)>> {
    rekey(store, r, side, to, None)
}

/// The fact id a row gets with `side` naming `to` (what [`rekey`] would give it).
pub(crate) fn id_with(r: &Row, side: &str, to: &str) -> String {
    ids_with(r, side, to).0
}

/// Does any structural reference ([`rekey`]'s list) name fact `fid`?
pub(crate) fn referenced(store: &dyn Store, fid: &str) -> Result<bool> {
    for (table, col, extra) in [
        ("staged_facts", "promoted_fact_id", ""),
        ("soft_links", "fact_id", ""),
        ("row_revisions", "row_id", " AND row_kind='fact'"),
        ("facts", "supersedes", ""),
    ] {
        if store.has_table(table)?
            && !store
                .query(
                    &format!("SELECT 1 AS x FROM {table} WHERE {col}=?{extra} LIMIT 1"),
                    &[json!(fid)],
                )?
                .is_empty()
        {
            return Ok(true);
        }
    }
    for (table, _, col) in JSON_REFS {
        if store.has_table(table)?
            && store.has_column(table, col)?
            && !store
                .query(
                    &format!("SELECT 1 AS x FROM {table} WHERE instr({col}, ?) > 0 LIMIT 1"),
                    &[json!(format!("\"{fid}\""))],
                )?
                .is_empty()
        {
            return Ok(true);
        }
    }
    Ok(false)
}

/// The surfaces of `eid`: its aliases and its name, casefolded.
fn surfaces(store: &dyn Store, eid: &str) -> Result<BTreeSet<String>> {
    let mut s: BTreeSet<String> = store
        .aliases_of(eid)?
        .iter()
        .map(|a| casefold(a.trim()))
        .collect();
    for r in store.query("SELECT name FROM entities WHERE entity_id=?", &[json!(eid)])? {
        if let Some(n) = row_str(&r, "name") {
            s.insert(casefold(n.trim()));
        }
    }
    s.retain(|x| !x.is_empty());
    Ok(s)
}

/// Rebind the confirmed fact sides bound to `from` whose quote names one of `moved` (written surfaces) that now resolves to a
/// single other entity, and no surface `from` still has. Returns the records (`{old, new, side, from, to, refs}`), in order.
pub fn rebind(store: &dyn Store, from: &str, moved: &[String]) -> Result<Vec<Value>> {
    if !store.has_table("facts")? || moved.is_empty() {
        return Ok(Vec::new());
    }
    let kept = surfaces(store, from)?;
    let mut targets: Vec<(String, String)> = Vec::new();
    let mut seen = BTreeSet::new();
    for a in moved {
        let key = casefold(a.trim());
        if key.is_empty() || kept.contains(&key) || !seen.insert(key.clone()) {
            continue;
        }
        if let Some(to) = store.resolve_entity(a)?.filter(|t| t != from) {
            targets.push((key, to));
        }
    }
    if targets.is_empty() {
        return Ok(Vec::new());
    }
    let rows = store.query(
        "SELECT * FROM facts WHERE subject=? OR object_entity_id=? ORDER BY fact_id",
        &[json!(from), json!(from)],
    )?;
    let mut out = Vec::new();
    for r in rows {
        let subj = row_str(&r, "subject") == Some(from);
        let obj = row_str(&r, "object_entity_id") == Some(from);
        if subj && obj {
            continue; // both sides name `from`: the quote cannot say which side moved
        }
        let side = if subj { "subject" } else { "object" };
        let q = quote_of(&r);
        if kept.iter().any(|k| names(&q, k)) {
            continue;
        }
        let tos: BTreeSet<&str> = targets
            .iter()
            .filter(|(k, _)| names(&q, k))
            .map(|(_, t)| t.as_str())
            .collect();
        if tos.len() != 1 {
            continue;
        }
        let Some(to) = tos.into_iter().next() else {
            continue;
        };
        let old = row_str(&r, "fact_id").unwrap_or("").to_string();
        if let Some((nid, refs)) = rekey(store, &r, side, to, None)? {
            out.push(json!({"old": old, "new": nid, "side": side, "from": from, "to": to, "refs": refs}));
        }
    }
    Ok(out)
}

/// Undo the records of [`rebind`] (newest first): each row that still carries its new id goes back to its old entity and id,
/// and exactly the recorded references are rewritten back. Returns how many rows were restored.
pub fn restore(store: &dyn Store, records: &[Value]) -> Result<usize> {
    let mut n = 0;
    for rec in records.iter().rev() {
        let s = |k: &str| rec.get(k).and_then(Value::as_str).unwrap_or("").to_string();
        let (old, new, side, from) = (s("old"), s("new"), s("side"), s("from"));
        if !matches!(side.as_str(), "subject" | "object") {
            continue;
        }
        let Some(r) = fact_row(store, &new)? else {
            continue;
        };
        let refs: Vec<Value> = rec
            .get("refs")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        if let Some((back, _)) = rekey(store, &r, &side, &from, Some(&refs))?
            && back == old
        {
            n += 1;
        }
    }
    Ok(n)
}

/// D3F-8 (Q3-3): the confirmed facts bound to the entity a `removed` surface resolves to now (other than `owner`) whose quote names
/// that surface, and which are not among the `recorded` rebinds: what a catch-up `rebind-facts --removal` moved there, which an
/// undo of the removal alone would leave on that entity. Sorted fact ids.
pub fn unrecorded_naming(
    store: &dyn Store,
    owner: &str,
    removed: &[String],
    recorded: &[Value],
) -> Result<Vec<String>> {
    if !store.has_table("facts")? {
        return Ok(Vec::new());
    }
    let known: BTreeSet<&str> = recorded
        .iter()
        .filter_map(|r| r.get("new").and_then(Value::as_str))
        .collect();
    let mut out = BTreeSet::new();
    for a in removed {
        let key = casefold(a.trim());
        if key.is_empty() {
            continue;
        }
        let Some(to) = store.resolve_entity(a)?.filter(|t| t != owner) else {
            continue;
        };
        for r in store.query(
            "SELECT * FROM facts WHERE subject=? OR object_entity_id=? ORDER BY fact_id",
            &[json!(to), json!(to)],
        )? {
            let id = row_str(&r, "fact_id").unwrap_or("");
            if !known.contains(id) && names(&quote_of(&r), &key) {
                out.insert(id.to_string());
            }
        }
    }
    Ok(out.into_iter().collect())
}

/// M-2 (debt4-fix D4F-2): the confirmed facts bound to `entity` (either side) whose quote names one of `forms` (casefolded, word
/// edges) and whose id is not the `new` id of one of `recorded`. Sorted fact ids. A merge records them at apply (what was already
/// there) and its undo refuses while others exist: facts written after the merge under a name the undo gives back.
pub fn naming_on(
    store: &dyn Store,
    entity: &str,
    forms: &[String],
    recorded: &[Value],
) -> Result<Vec<String>> {
    if !store.has_table("facts")? {
        return Ok(Vec::new());
    }
    let known: BTreeSet<&str> = recorded
        .iter()
        .filter_map(|r| r.get("new").and_then(Value::as_str))
        .collect();
    let keys: Vec<String> = forms
        .iter()
        .map(|a| casefold(a.trim()))
        .filter(|k| !k.is_empty())
        .collect();
    let mut out = Vec::new();
    for r in store.query(
        "SELECT * FROM facts WHERE subject=? OR object_entity_id=? ORDER BY fact_id",
        &[json!(entity), json!(entity)],
    )? {
        let id = row_str(&r, "fact_id").unwrap_or("");
        let q = quote_of(&r);
        if !known.contains(id) && keys.iter().any(|k| names(&q, k)) {
            out.push(id.to_string());
        }
    }
    Ok(out)
}

/// How many of `records` still name their target with their new id (the rows [`restore`] gives back).
pub fn live_count(store: &dyn Store, records: &[Value]) -> Result<i64> {
    let mut n = 0;
    for rec in records {
        if let Some(id) = rec.get("new").and_then(Value::as_str)
            && fact_row(store, id)?.is_some()
        {
            n += 1;
        }
    }
    Ok(n)
}

#[cfg(test)]
mod tests {
    use super::names;

    #[test]
    fn names_needs_word_edges() {
        assert!(names("lamp keepers was sending", "lamp keepers"));
        assert!(names("see (vane) now", "vane"));
        assert!(!names("vanek said", "vane"));
        assert!(!names("aware", "vane"));
        assert!(names("x vane-b1 y", "vane-b1"));
    }
}
