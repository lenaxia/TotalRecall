//! Provenance of rows: `tag_row`, `refresh_withdrawn`, [`RevisionView`] (`docs/DOCUMENT_REVISIONS.md` section 5).

use super::Result;
use super::docs::read_manifest;
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, HashMap};
use tks_core::CollectBTree;
use tks_store::{Store, row_i64, row_str};
use tks_textnorm::{quote_in_text, quote_key};
use tks_workspace::Workspace;

const COLS: [&str; 5] = [
    "row_kind",
    "row_id",
    "doc_id",
    "revision",
    "withdrawn_in_revision",
];

/// Record that revision >= 2 produced the row (`INSERT OR IGNORE`: the first writer of a row id keeps it).
pub fn tag_row(store: &dyn Store, kind: &str, row_id: &str, doc_id: &str, revision: i64) -> Result<()> {
    if revision >= 2 {
        store.execute(
            &store.dialect().insert_ignore("row_revisions", &COLS),
            &[
                json!(kind),
                json!(row_id),
                json!(doc_id),
                json!(revision),
                Value::Null,
            ],
        )?;
    }
    Ok(())
}

/// The first source span of a fact / staged row, or the quote of a commitment.
fn quote_of_spans(spans_json: Option<&str>) -> Option<String> {
    let v: Value = tks_core::json::parse_str(spans_json.filter(|s| !s.is_empty()).unwrap_or("[]")).ok()?;
    v.as_array()?.first()?.as_str().map(str::to_string)
}

type Ident = (&'static str, String, String);

/// Set `withdrawn_in_revision` on every row of the document that the CURRENT text no longer supports: its quote is gone from the current text
/// (the value is the first revision of the trailing run without it), or a later revision re-extracted the same statement (same claim and quote
/// for a fact, same kind and text for a commitment) and replaced it (the value is that revision). Cleared where neither holds any more. Rows of
/// the current revision are never withdrawn. Returns `(withdrawn, cleared)`.
#[allow(clippy::too_many_lines)] // one pass over the rows of a document, as `refresh_withdrawn` of the reference
pub fn refresh_withdrawn(store: &dyn Store, doc_id: &str, ws: &Workspace) -> Result<(usize, usize)> {
    let Some(row) = super::docs::doc_row(store, doc_id)? else {
        return Ok((0, 0));
    };
    let cur = row_i64(&row, "current_revision").unwrap_or(1);
    if cur < 2 {
        return Ok((0, 0));
    }
    let texts: BTreeMap<i64, String> = store
        .query(
            "SELECT revision, text FROM document_revisions WHERE doc_id=? ORDER BY revision",
            &[json!(doc_id)],
        )?
        .iter()
        .filter_map(|r| Some((row_i64(r, "revision")?, row_str(r, "text")?.to_string())))
        .collect_btree();
    let manifest = read_manifest(ws);
    let fname = manifest
        .get(doc_id)
        .and_then(|m| m.get("file"))
        .and_then(Value::as_str)
        .filter(|f| !f.is_empty())
        .map(str::to_string)
        .or_else(|| {
            row_str(&row, "file")
                .filter(|f| !f.is_empty())
                .map(str::to_string)
        })
        .unwrap_or_default();
    let mut tagged: HashMap<(String, String), (i64, Option<i64>)> = HashMap::new();
    for r in store.query(
        "SELECT * FROM row_revisions WHERE doc_id=? ORDER BY row_kind, row_id",
        &[json!(doc_id)],
    )? {
        tagged.insert(
            (
                row_str(&r, "row_kind").unwrap_or_default().to_string(),
                row_str(&r, "row_id").unwrap_or_default().to_string(),
            ),
            (
                row_i64(&r, "revision").unwrap_or(1),
                row_i64(&r, "withdrawn_in_revision"),
            ),
        );
    }
    let mut present_cache: HashMap<(String, i64), bool> = HashMap::new();
    let mut present = |q: &str, rev: i64| -> bool {
        *present_cache
            .entry((q.to_string(), rev))
            .or_insert_with(|| quote_in_text(q, texts.get(&rev).map_or("", String::as_str)))
    };
    // (kind, id, quote, identity of the statement: what a re-extraction of the SAME sentence reproduces)
    let mut todo: Vec<(&'static str, String, Option<String>, Ident)> = Vec::new();
    for (kind, table) in [("fact", "facts"), ("staged", "staged_facts")] {
        let sql = format!(
            "SELECT fact_id AS id, claim_key, source_spans_json FROM {table} WHERE source_doc=? ORDER BY fact_id"
        );
        for r in store.query(&sql, &[json!(fname)])? {
            let q = quote_of_spans(row_str(&r, "source_spans_json"));
            let ident = (
                kind,
                row_str(&r, "claim_key").unwrap_or_default().to_string(),
                quote_key(q.as_deref().unwrap_or("")),
            );
            todo.push((kind, row_str(&r, "id").unwrap_or_default().to_string(), q, ident));
        }
    }
    if store.has_table("commitments")? {
        for r in store.query(
            "SELECT rec_id AS id, kind, text, quote FROM commitments WHERE source_doc=? ORDER BY rec_id",
            &[json!(doc_id)],
        )? {
            let q = row_str(&r, "quote").map(str::to_string);
            let ident = (
                "commitment",
                row_str(&r, "kind").unwrap_or_default().to_string(),
                quote_key(&row_str(&r, "text").unwrap_or_default().to_lowercase()),
            );
            todo.push((
                "commitment",
                row_str(&r, "id").unwrap_or_default().to_string(),
                q,
                ident,
            ));
        }
    }
    // a row that a LATER revision re-extracted (same statement) is replaced by it: the older row is history even though its sentence is still in the text
    let mut revs_of: HashMap<Ident, Vec<i64>> = HashMap::new();
    for (kind, rid, _q, ident) in &todo {
        let rev = tagged.get(&((*kind).to_string(), rid.clone())).map_or(1, |t| t.0);
        revs_of.entry(ident.clone()).or_default().push(rev);
    }
    let (mut n_w, mut n_c) = (0usize, 0usize);
    for (kind, rid, q, ident) in &todo {
        let t = tagged.get(&((*kind).to_string(), rid.clone())).copied();
        let rev = t.map_or(1, |t| t.0);
        let mut want: Option<i64> = None;
        match q.as_deref().filter(|q| !q.is_empty()) {
            Some(q) if rev < cur && !present(q, cur) => {
                let mut first = cur;
                let mut k = cur - 1;
                while k > rev {
                    if present(q, k) {
                        break;
                    }
                    first = k;
                    k -= 1;
                }
                want = Some(first); // the trailing run of revisions without the quote
            }
            _ => {}
        }
        let later_min = revs_of
            .get(ident)
            .and_then(|v| v.iter().copied().filter(|x| *x > rev).min());
        if let Some(l) = later_min
            && want.is_none_or(|w| l < w)
        {
            want = Some(l); // replaced by the re-extraction of revision `l`
        }
        let have = t.and_then(|t| t.1);
        if want == have {
            continue;
        }
        match t {
            None => {
                store.execute(
                    &store.dialect().insert_ignore("row_revisions", &COLS),
                    &[
                        json!(kind),
                        json!(rid),
                        json!(doc_id),
                        json!(rev),
                        want.map_or(Value::Null, |w| json!(w)),
                    ],
                )?;
            }
            Some(_) => {
                store.execute(
                    "UPDATE row_revisions SET withdrawn_in_revision=? WHERE row_kind=? AND row_id=?",
                    &[want.map_or(Value::Null, |w| json!(w)), json!(kind), json!(rid)],
                )?;
            }
        }
        if want.is_some() {
            n_w += 1;
        } else {
            n_c += 1;
        }
    }
    Ok((n_w, n_c))
}

/// Read-side provenance, loaded once per retrieval call. `active` is false when no document has two revisions (then every method is a
/// no-op: the single-revision world is byte-identical).
#[derive(Debug, Clone, Default)]
pub struct RevisionView {
    pub active: bool,
    /// doc id -> current revision (>= 2 only)
    pub cur: HashMap<String, i64>,
    /// manifest file name -> doc id (>= 2 only)
    pub by_file: HashMap<String, String>,
    /// (kind, id) -> (doc id, revision, withdrawn)
    pub rows: HashMap<(String, String), (String, i64, Option<i64>)>,
}

impl RevisionView {
    /// Load the view; a store without the revision tables gives the inactive view.
    #[must_use]
    pub fn load(store: &dyn Store) -> Self {
        Self::try_load(store).unwrap_or_default()
    }

    fn try_load(store: &dyn Store) -> Result<Self> {
        let mut v = Self::default();
        if !store.has_table("documents")? {
            return Ok(v);
        }
        for r in store.query("SELECT doc_id, current_revision, file FROM documents WHERE current_revision >= 2 ORDER BY doc_id", &[])? {
            let id = row_str(&r, "doc_id").unwrap_or_default().to_string();
            v.cur.insert(id.clone(), row_i64(&r, "current_revision").unwrap_or(1));
            if let Some(f) = row_str(&r, "file").filter(|f| !f.is_empty()) {
                v.by_file.insert(f.to_string(), id);
            }
        }
        if !v.cur.is_empty() {
            v.active = true;
            for r in store.query(
                "SELECT row_kind, row_id, doc_id, revision, withdrawn_in_revision FROM row_revisions ORDER BY row_kind, row_id",
                &[],
            )? {
                v.rows.insert(
                    (row_str(&r, "row_kind").unwrap_or_default().to_string(), row_str(&r, "row_id").unwrap_or_default().to_string()),
                    (
                        row_str(&r, "doc_id").unwrap_or_default().to_string(),
                        row_i64(&r, "revision").unwrap_or(1),
                        row_i64(&r, "withdrawn_in_revision"),
                    ),
                );
            }
        }
        Ok(v)
    }

    fn doc_of<'a>(&'a self, kind: &str, source_doc: Option<&'a str>) -> Option<&'a str> {
        let sd = source_doc?;
        if kind == "commitment" {
            self.cur.contains_key(sd).then_some(sd)
        } else {
            self.by_file.get(sd).map(String::as_str)
        }
    }

    /// `None` for a row of a document with one revision; else `{revision, older_revision, [withdrawn_in_revision]}`.
    #[must_use]
    pub fn info(&self, kind: &str, source_doc: Option<&str>, row_id: &str) -> Option<Map<String, Value>> {
        if !self.active {
            return None;
        }
        let doc = self.doc_of(kind, source_doc)?;
        let (rev, wd) = self
            .rows
            .get(&(kind.to_string(), row_id.to_string()))
            .map_or((1, None), |(_, r, w)| (*r, *w));
        let cur = *self.cur.get(doc)?;
        let mut out = Map::new();
        out.insert("revision".into(), json!(rev));
        out.insert("older_revision".into(), json!(rev < cur));
        if let Some(w) = wd.filter(|w| *w != 0) {
            out.insert("withdrawn_in_revision".into(), json!(w));
        }
        Some(out)
    }

    /// Is the row withdrawn by a newer revision of its document?
    #[must_use]
    pub fn withdrawn(&self, kind: &str, source_doc: Option<&str>, row_id: &str) -> bool {
        self.info(kind, source_doc, row_id)
            .is_some_and(|i| i.contains_key("withdrawn_in_revision"))
    }

    /// Add the keys of [`RevisionView::info`] to a row object.
    pub fn decorate(&self, kind: &str, row: &mut Map<String, Value>, source_doc: Option<&str>, row_id: &str) {
        if let Some(i) = self.info(kind, source_doc, row_id) {
            for (k, v) in i {
                row.insert(k, v);
            }
        }
    }
}
