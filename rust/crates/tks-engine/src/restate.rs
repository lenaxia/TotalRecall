//! `restate` (DECISIONS RX-10): re-date STORED facts by their stated-on date (`tks_dates::stated`), the same rule `validate_fact`
//! applies to new ones. A fact whose `valid_from` is its document's date and whose quote's row or sentence (or the document's
//! history of the same value) gives an earlier date gets that date; `date_basis.stated_on` keeps how it was found, its confidence,
//! the document date (`reported_on`) and the extraction's `valid_from`, which the fact id keeps hashing (`tks_core::ids::id_valid_from`),
//! so no id changes and nothing that references a fact moves.
//!
//! [`plan`] reads only; [`apply`] writes the plan's rows in one transaction, guarded by each row's old `valid_from`, and writes an
//! undo file first; [`undo`] restores the rows of an undo file that still carry the re-dated value.

use serde_json::{Map, Value, json};
use std::collections::BTreeMap;
use std::path::Path;
use tks_core::{Error, ErrorCode};
use tks_store::{Row, Store, in_transaction, row_i64, row_str};
use tks_workspace::Workspace;

type Result<T> = std::result::Result<T, Error>;

/// The tables a fact lives in.
pub const TABLES: [&str; 2] = ["facts", "staged_facts"];

fn io(e: &std::io::Error, what: &str) -> Error {
    Error::new(ErrorCode::Internal, format!("{what}: {e}"))
}

fn doc_key(r: &Row) -> String {
    row_str(r, "doc_id").filter(|s| !s.is_empty()).map_or_else(
        || {
            let s = row_str(r, "source_doc").unwrap_or("");
            s.rsplit('/')
                .next()
                .unwrap_or(s)
                .trim_end_matches(".md")
                .to_string()
        },
        str::to_string,
    )
}

fn quote_of(r: &Row) -> Option<String> {
    let spans: Value = tks_core::json::parse_str(row_str(r, "source_spans_json")?).ok()?;
    spans
        .as_array()?
        .iter()
        .find_map(|v| v.as_str().filter(|s| !s.trim().is_empty()).map(str::to_string))
}

struct Texts<'a> {
    ws: &'a Workspace,
    store: &'a dyn Store,
    manifest: BTreeMap<String, Value>,
    revisions: bool,
    cache: BTreeMap<(String, i64), Option<String>>,
}

impl Texts<'_> {
    /// The text of `doc` at `revision`: the stored revision text, else the corpus file of the manifest entry.
    fn get(&mut self, doc: &str, revision: i64) -> Result<Option<String>> {
        let k = (doc.to_string(), revision);
        if let Some(t) = self.cache.get(&k) {
            return Ok(t.clone());
        }
        let mut text = None;
        if self.revisions {
            text = self
                .store
                .query(
                    "SELECT text FROM document_revisions WHERE doc_id=? AND revision=?",
                    &[json!(doc), json!(revision)],
                )?
                .first()
                .and_then(|r| row_str(r, "text").map(str::to_string));
        }
        if text.is_none()
            && let Some(m) = self.manifest.get(doc)
        {
            text = crate::extract::doc_text(self.ws, m).ok();
        }
        self.cache.insert(k, text.clone());
        Ok(text)
    }
}

fn revision_of(store: &dyn Store, tagged: bool, kind: &str, fid: &str) -> Result<i64> {
    if !tagged {
        return Ok(1);
    }
    Ok(store
        .query(
            "SELECT revision FROM row_revisions WHERE row_kind=? AND row_id=? ORDER BY revision LIMIT 1",
            &[json!(kind), json!(fid)],
        )?
        .first()
        .and_then(|r| row_i64(r, "revision"))
        .unwrap_or(1))
}

fn worst(a: Option<&str>, b: &str) -> String {
    let rank = |c: &str| match c {
        "high" => 0,
        "medium" => 1,
        _ => 2,
    };
    match a {
        Some(x) if rank(x) >= rank(b) => x.to_string(),
        _ => b.to_string(),
    }
}

/// One row of the plan: the row's identity, its old date fields and the new ones.
fn change(
    table: &str,
    r: &Row,
    doc: &str,
    rev: i64,
    quote: &str,
    st: &tks_dates::stated::StatedOn,
    basis: Option<Value>,
) -> Value {
    let vf = row_str(r, "valid_from");
    let reported = row_str(r, "observed_at")
        .unwrap_or("")
        .get(..10)
        .unwrap_or("")
        .to_string();
    let info = st.info(&reported, vf);
    let mut nb: Map<String, Value> = basis.and_then(|b| b.as_object().cloned()).unwrap_or_default();
    nb.insert("stated_on".into(), info.clone());
    let tres = row_str(r, "time_resolution").unwrap_or("");
    let new_tres = match (tres, st.precision) {
        ("DEFAULTED_TO_OBSERVED", "before") => "RELATIVE_RESOLVED",
        ("DEFAULTED_TO_OBSERVED", _) => "EXPLICIT_DATE",
        _ => tres,
    };
    json!({
        "table": table, "fact_id": row_str(r, "fact_id"), "doc_id": doc, "revision": rev,
        "subject": row_str(r, "subject"), "predicate": row_str(r, "predicate"), "object": row_str(r, "object"),
        "status": row_str(r, "status"), "quote": quote,
        "old": {"valid_from": vf, "time_resolution": tres, "date_basis": row_str(r, "date_basis"),
                "date_confidence": row_str(r, "date_confidence")},
        "new": {"valid_from": st.iso.format("%Y-%m-%d").to_string(), "time_resolution": new_tres,
                "date_basis": tks_core::pyval::py_json_dumps(&Value::Object(nb)),
                "date_confidence": worst(row_str(r, "date_confidence"), st.confidence)},
        "stated_on": info,
    })
}

/// The re-dating plan: `{counts, changes}`. `docs` limits it to those documents (manifest ids). Read only.
pub fn plan(ws: &Workspace, store: &dyn Store, docs: Option<&[String]>) -> Result<Value> {
    let manifest = crate::extract::load_manifest(ws).unwrap_or_default();
    let mut texts = Texts {
        ws,
        store,
        revisions: store.has_table("document_revisions")?,
        manifest,
        cache: BTreeMap::new(),
    };
    let tagged = store.has_table("row_revisions")?;
    let mut changes: Vec<Value> = Vec::new();
    let mut checked = 0usize;
    let mut no_text = 0usize;
    let mut by_basis: BTreeMap<String, usize> = BTreeMap::new();
    let mut by_pred: BTreeMap<String, usize> = BTreeMap::new();
    let mut by_table: BTreeMap<String, usize> = BTreeMap::new();
    let mut by_conf: BTreeMap<String, usize> = BTreeMap::new();
    let mut doc_set: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();
    for table in TABLES {
        if !store.has_table(table)? {
            continue;
        }
        let status = if table == "staged_facts" {
            " AND status != 'rejected'"
        } else {
            ""
        };
        let rows = store.query(
            &format!(
                "SELECT * FROM {table} WHERE valid_from IS NOT NULL AND valid_from = substr(observed_at, 1, 10) \
                 AND source_fidelity != 'DERIVED'{status} ORDER BY fact_id"
            ),
            &[],
        )?;
        let kind = if table == "facts" { "fact" } else { "staged" };
        for r in rows {
            let doc = doc_key(&r);
            if docs.is_some_and(|d| !d.contains(&doc)) {
                continue;
            }
            let basis: Option<Value> =
                row_str(&r, "date_basis").and_then(|t| tks_core::json::parse_str(t).ok());
            if basis.as_ref().is_some_and(|b| b.get("stated_on").is_some()) {
                continue;
            }
            checked += 1;
            let fid = row_str(&r, "fact_id").unwrap_or("").to_string();
            let Some(quote) = quote_of(&r) else { continue };
            let rev = revision_of(store, tagged, kind, &fid)?;
            let Some(text) = texts.get(&doc, rev)? else {
                no_text += 1;
                continue;
            };
            let meta = texts.manifest.get(&doc).cloned().unwrap_or(Value::Null);
            let order = tks_dates::order_hint(&meta, &[&text])
                .map_err(|f| Error::new(ErrorCode::Internal, f.message))?;
            let vf = row_str(&r, "valid_from");
            let Some(st) = tks_dates::stated::restate(
                &text,
                &quote,
                row_str(&r, "predicate").unwrap_or(""),
                row_str(&r, "object").unwrap_or(""),
                vf,
                row_str(&r, "observed_at").unwrap_or(""),
                order,
            ) else {
                continue;
            };
            *by_basis.entry(st.basis.to_string()).or_default() += 1;
            *by_pred
                .entry(row_str(&r, "predicate").unwrap_or("").to_string())
                .or_default() += 1;
            *by_table.entry(table.to_string()).or_default() += 1;
            *by_conf.entry(st.confidence.to_string()).or_default() += 1;
            doc_set.insert(doc.clone());
            changes.push(change(table, &r, &doc, rev, &quote, &st, basis));
        }
    }
    Ok(json!({
        "counts": {"rows_checked": checked, "rows_without_text": no_text, "changes": changes.len(), "documents": doc_set.len(),
                   "by_table": by_table, "by_predicate": by_pred, "by_basis": by_basis, "by_confidence": by_conf},
        "changes": changes,
    }))
}

fn set_row(store: &dyn Store, table: &str, fid: &str, from_vf: &Value, to: &Value) -> Result<usize> {
    if !TABLES.contains(&table) {
        return Err(Error::new(
            ErrorCode::InvalidRequest,
            format!("unknown table {table}"),
        ));
    }
    store.execute(
        &format!(
            "UPDATE {table} SET valid_from=?, time_resolution=?, date_basis=?, date_confidence=? WHERE fact_id=? AND valid_from IS ?"
        ),
        &[
            to["valid_from"].clone(),
            to["time_resolution"].clone(),
            to["date_basis"].clone(),
            to["date_confidence"].clone(),
            json!(fid),
            from_vf.clone(),
        ],
    )
}

/// Write the plan's rows (undo file first). `{applied, skipped, undo_file}`; a row whose `valid_from` changed since the plan is
/// skipped.
pub fn apply(store: &dyn Store, plan: &Value, undo_file: &Path) -> Result<Value> {
    let changes = plan["changes"].as_array().cloned().unwrap_or_default();
    let undo = json!({"kind": "tks-restate-undo", "rows": changes.iter().map(|c| json!({
        "table": c["table"], "fact_id": c["fact_id"], "old": c["old"], "new_valid_from": c["new"]["valid_from"]})).collect::<Vec<_>>()});
    if let Some(p) = undo_file.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(p).map_err(|e| io(&e, "undo file directory"))?;
    }
    // D3F-7 (Q3-1): never replace an existing undo file (a re-run of the same apply line would leave only its own, empty, undo), and
    // write it atomically (a temporary file beside it, then a rename)
    if undo_file.exists() {
        return Err(Error::new(
            ErrorCode::InvalidRequest,
            format!(
                "undo file {} exists: it may be the undo of an earlier apply; pass a new path",
                undo_file.display()
            ),
        ));
    }
    let tmp = std::path::PathBuf::from(format!("{}.tmp-{}", undo_file.display(), std::process::id()));
    std::fs::write(&tmp, tks_store::pyjson::dumps_sorted(&undo)).map_err(|e| io(&e, "undo file"))?;
    std::fs::rename(&tmp, undo_file).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        io(&e, "undo file")
    })?;
    let (mut applied, mut skipped) = (0usize, 0usize);
    in_transaction(store, || {
        for c in &changes {
            let n = set_row(
                store,
                c["table"].as_str().unwrap_or(""),
                c["fact_id"].as_str().unwrap_or(""),
                &c["old"]["valid_from"],
                &c["new"],
            )?;
            if n == 0 {
                skipped += 1;
            } else {
                applied += 1;
            }
        }
        Ok(())
    })?;
    Ok(json!({"applied": applied, "skipped": skipped, "undo_file": undo_file.display().to_string()}))
}

/// Restore the rows of an undo file that still carry the re-dated `valid_from`.
pub fn undo(store: &dyn Store, undo_file: &Path) -> Result<Value> {
    let text = std::fs::read_to_string(undo_file).map_err(|e| io(&e, "undo file"))?;
    let u: Value = tks_core::json::parse_str(&text)
        .map_err(|e| Error::new(ErrorCode::InvalidRequest, format!("undo file: {e}")))?;
    if u["kind"] != "tks-restate-undo" {
        return Err(Error::new(ErrorCode::InvalidRequest, "not a restate undo file"));
    }
    let rows = u["rows"].as_array().cloned().unwrap_or_default();
    let (mut restored, mut skipped) = (0usize, 0usize);
    in_transaction(store, || {
        for r in &rows {
            let n = set_row(
                store,
                r["table"].as_str().unwrap_or(""),
                r["fact_id"].as_str().unwrap_or(""),
                &r["new_valid_from"],
                &r["old"],
            )?;
            if n == 0 {
                skipped += 1;
            } else {
                restored += 1;
            }
        }
        Ok(())
    })?;
    Ok(json!({"restored": restored, "skipped": skipped}))
}
