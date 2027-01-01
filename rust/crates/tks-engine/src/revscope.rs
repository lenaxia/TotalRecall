//! Known-by and document revisions (`tks/history.py`, sections "known-by" and "revisions"; `_doc_rows`, `revision_scope`): the rows
//! one document revision states. Read by `ask` (`revision`, `revision_scope`), `facts.history` and `documents.diff` (tks-history).

use crate::read::Retriever;
use crate::revisions::{anchor_of, doc_row, revision_text};
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, BTreeSet};
use tks_core::SortDyn;
use tks_core::{Error, ErrorCode};
use tks_store::{Result, Row, Store};

type Obj = Map<String, Value>;

fn s<'a>(r: &'a Row, k: &str) -> Option<&'a str> {
    r.get(k).and_then(Value::as_str)
}

fn t<'a>(r: &'a Row, k: &str) -> Option<&'a str> {
    s(r, k).filter(|x| !x.is_empty())
}

fn i(r: &Row, k: &str) -> Option<i64> {
    r.get(k).and_then(Value::as_i64)
}

/// `(s or "")[:10]`.
#[must_use]
pub fn day(v: Option<&str>) -> String {
    v.unwrap_or("").chars().take(10).collect()
}

fn bad(msg: impl Into<String>, field: &str) -> Error {
    let mut e = Error::new(ErrorCode::InvalidRequest, msg);
    e.details = Some(json!({"field": field}));
    e
}

/// `known(row, as_of)`: the row's document (revision) is dated on or before `as_of` (no `as_of`: always).
#[must_use]
pub fn known(r: &Row, as_of: Option<&str>) -> bool {
    as_of.is_none_or(|a| {
        let d = day(s(r, "observed_at"));
        (if d.is_empty() { "0000".to_string() } else { d }).as_str() <= a
    })
}

/// `known_valid(row, as_of)`: known on `as_of` and valid on it.
#[must_use]
pub fn known_valid(r: &Row, as_of: Option<&str>) -> bool {
    as_of.is_none_or(|a| known(r, Some(a)) && t(r, "valid_from").is_some_and(|v| v <= a))
}

/// `revisions._quote_of(kind, row)`: a commitment's `quote`, else the first source span when it is a string.
#[must_use]
pub fn quote_of(kind: &str, r: &Row) -> Option<String> {
    if kind == "commitment" {
        return s(r, "quote").map(str::to_string);
    }
    let spans: Value = tks_core::json::parse_str(t(r, "source_spans_json").unwrap_or("[]")).ok()?;
    spans.as_array()?.first()?.as_str().map(str::to_string)
}

/// `revision_for_date`: the revision current on `as_of` (newest with `anchor_date <= as_of`); `None` before the document existed.
pub fn revision_for_date(store: &dyn Store, doc_id: &str, as_of: &str) -> Result<Option<i64>> {
    Ok(store
        .query(
            "SELECT revision FROM document_revisions WHERE doc_id=? AND anchor_date<=? ORDER BY revision DESC LIMIT 1",
            &[json!(doc_id), json!(as_of)],
        )?
        .first()
        .and_then(|r| i(r, "revision")))
}

/// The rows one document revision states, per kind (`fact`, `staged`, `commitment`), in the reference's dict order; each row carries
/// `_revision`.
#[derive(Debug, Default)]
pub struct RevRows {
    pub fact: Vec<(String, Row)>,
    pub staged: Vec<(String, Row)>,
    pub commitment: Vec<(String, Row)>,
}

impl RevRows {
    /// `(kind, rows)` in the reference's key order.
    #[must_use]
    pub fn kinds(&self) -> [(&'static str, &Vec<(String, Row)>); 3] {
        [
            ("fact", &self.fact),
            ("staged", &self.staged),
            ("commitment", &self.commitment),
        ]
    }
}

fn opt_str(r: &Row, k: &str) -> Option<String> {
    s(r, k).map(str::to_string)
}

/// `rows_at_revision(store, doc_id, revision)`: rows created by a revision <= N whose quote is in the text of revision N (a statement
/// re-extracted by a later revision counts once, the newest).
pub fn rows_at_revision(store: &dyn Store, doc_id: &str, revision: i64) -> Result<RevRows> {
    let mut out = RevRows::default();
    let Some(text) = revision_text(store, doc_id, revision)? else {
        return Ok(out);
    };
    let mut revs: BTreeMap<(String, String), i64> = BTreeMap::new();
    for r in store.query(
        "SELECT row_kind, row_id, revision FROM row_revisions WHERE doc_id=? ORDER BY row_kind, row_id",
        &[json!(doc_id)],
    )? {
        revs.insert(
            (
                opt_str(&r, "row_kind").unwrap_or_default(),
                opt_str(&r, "row_id").unwrap_or_default(),
            ),
            i(&r, "revision").unwrap_or(1),
        );
    }
    let sqls: [(&str, &str, &str); 3] = [
        (
            "fact",
            "SELECT * FROM facts WHERE doc_id=? ORDER BY fact_id",
            "fact_id",
        ),
        (
            "staged",
            "SELECT * FROM staged_facts WHERE doc_id=? AND status IN ('open','promoted') ORDER BY fact_id",
            "fact_id",
        ),
        (
            "commitment",
            "SELECT * FROM commitments WHERE source_doc=? ORDER BY rec_id",
            "rec_id",
        ),
    ];
    for (kind, sql, idc) in sqls {
        if kind == "staged" && !store.has_table("staged_facts")? {
            continue;
        }
        // ident -> (revision, row), in first-insertion order
        let mut order: Vec<(Option<String>, Option<String>)> = Vec::new();
        let mut best: BTreeMap<(Option<String>, Option<String>), (i64, Row)> = BTreeMap::new();
        for r in store.query(sql, &[json!(doc_id)])? {
            let id = opt_str(&r, idc).unwrap_or_default();
            let rv = revs.get(&(kind.to_string(), id)).copied().unwrap_or(1);
            if rv > revision {
                continue;
            }
            let q = quote_of(kind, &r);
            if let Some(q) = q.as_deref().filter(|x| !x.is_empty())
                && !tks_textnorm::quote_in_text(q, &text)
            {
                continue;
            }
            let ident = if kind == "commitment" {
                (opt_str(&r, "kind"), opt_str(&r, "text"))
            } else {
                (opt_str(&r, "claim_key"), q)
            };
            match best.get(&ident) {
                Some((cur, _)) if rv <= *cur => {}
                Some(_) => {
                    best.insert(ident, (rv, r));
                }
                None => {
                    order.push(ident.clone());
                    best.insert(ident, (rv, r));
                }
            }
        }
        let dst = match kind {
            "fact" => &mut out.fact,
            "staged" => &mut out.staged,
            _ => &mut out.commitment,
        };
        let mut seen: BTreeSet<String> = BTreeSet::new();
        for k in order {
            if let Some((rv, mut r)) = best.remove(&k) {
                r.insert("_revision".into(), json!(rv));
                let id = opt_str(&r, idc).unwrap_or_default();
                if seen.insert(id.clone()) {
                    dst.push((id, r));
                } else if let Some(slot) = dst.iter_mut().find(|(x, _)| *x == id) {
                    slot.1 = r;
                }
            }
        }
    }
    Ok(out)
}

/// The row ids one document revision states, with its `meta` (`{doc_id, revision, current_revision, revision_date}`).
#[derive(Debug, Clone)]
pub struct RowSet {
    pub ids: BTreeSet<String>,
    pub meta: Obj,
}

impl RowSet {
    #[must_use]
    pub fn contains(&self, id: &str) -> bool {
        self.ids.contains(id)
    }
}

fn norm_words(x: &str) -> String {
    let f = tks_textnorm::casefold(x);
    let mut words: Vec<String> = Vec::new();
    let mut cur = String::new();
    for c in f.chars() {
        if tks_dates::pyre::is_word(c) {
            cur.push(c);
        } else if !cur.is_empty() {
            words.push(std::mem::take(&mut cur));
        }
    }
    if !cur.is_empty() {
        words.push(cur);
    }
    words.join(" ")
}

fn current_of(store: &dyn Store, did: &str) -> Result<Option<i64>> {
    Ok(doc_row(store, did)?.and_then(|r| i(&r, "current_revision")))
}

/// `_doc_rows(rt, doc, revision, as_of)`: the ids of the rows of one document revision (`doc` names exactly one document; `revision`,
/// else the revision current on `as_of`, else the current one).
pub fn doc_rows(rt: &Retriever<'_>, doc: &Value, revision: &Value, as_of: Option<&str>) -> Result<RowSet> {
    if doc.is_null() {
        return Err(bad(
            "revision needs doc (the document it is a revision of)",
            "doc",
        ));
    }
    let keys = rt.catalog.resolve_spec(doc)?.unwrap_or_default();
    let mut ids: Vec<String> = Vec::new();
    for k in &keys {
        if doc_row(rt.store, k)?.is_some() {
            ids.push(k.clone());
        }
    }
    ids.sort_dyn();
    if ids.len() > 1
        && let Value::String(d) = doc
    {
        let want = norm_words(d);
        let exact: Vec<String> = ids
            .iter()
            .filter(|k| norm_words(rt.catalog.item(k, false)["title"].as_str().unwrap_or("")) == want)
            .cloned()
            .collect();
        if exact.len() == 1 {
            ids = exact;
        }
    }
    if ids.len() != 1 {
        let mut cands = Vec::new();
        for k in ids.iter().take(10) {
            cands.push(json!({"doc_id": k, "title": rt.catalog.item(k, false)["title"], "revisions": current_of(rt.store, k)?}));
        }
        let mut e = Error::new(
            ErrorCode::InvalidRequest,
            format!(
                "doc must name exactly one stored document (it names {}); give its doc_id",
                ids.len()
            ),
        );
        e.details = Some(json!({"field": "doc", "candidates": cands}));
        return Err(e);
    }
    let did = ids.remove(0);
    let cur = current_of(rt.store, &did)?.unwrap_or(1);
    // `rev = revision; rev = rev or revision_for_date(as_of) (when revision is None); rev = rev or cur`
    let mut rev: Value = revision.clone();
    if rev.is_null()
        && let Some(a) = as_of
    {
        rev = revision_for_date(rt.store, &did, a)?.map_or(Value::Null, |x| json!(x));
    }
    if !tks_core::pyval::truthy(&rev) {
        rev = json!(cur);
    }
    let r = match &rev {
        Value::Number(n) if !n.is_f64() => n.as_i64().filter(|x| (1..=cur).contains(x)),
        _ => None,
    };
    let Some(r) = r else {
        return Err(bad(format!("revision must be 1..{cur}"), "revision"));
    };
    let rows = rows_at_revision(rt.store, &did, r)?;
    let mut set: BTreeSet<String> = BTreeSet::new();
    for (_, rs) in rows.kinds() {
        set.extend(rs.iter().map(|(id, _)| id.clone()));
    }
    let mut meta = Obj::new();
    meta.insert("doc_id".into(), json!(did));
    meta.insert("revision".into(), json!(r));
    meta.insert("current_revision".into(), json!(cur));
    meta.insert(
        "revision_date".into(),
        anchor_of(rt.store, &did, r, None)?.map_or(Value::Null, Value::String),
    );
    Ok(RowSet { ids: set, meta })
}

/// `revision_scope(rt, doc, revision, as_of, required)`: `required=False` (`doc` + `as_of` without `revision`) gives `None` unless `doc` names
/// exactly one document that has two revisions or more.
pub fn revision_scope(
    rt: &Retriever<'_>,
    doc: &Value,
    revision: &Value,
    as_of: Option<&str>,
    required: bool,
) -> Result<Option<RowSet>> {
    if !required {
        let keys = if doc.is_null() {
            None
        } else {
            rt.catalog.resolve_spec(doc)?
        };
        let keys = keys.unwrap_or_default();
        let mut n = 0;
        for k in &keys {
            if current_of(rt.store, k)?.unwrap_or(1) >= 2 {
                n += 1;
            }
        }
        if n != 1 || keys.len() != 1 {
            return Ok(None);
        }
    }
    doc_rows(rt, doc, revision, as_of).map(Some)
}
