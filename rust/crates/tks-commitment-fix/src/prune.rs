//! redo-prune RP-1 (rederive-drift D3, dup-precision section 5): prune commitment rows by provenance.
//!
//! `commitments apply` only inserts (or ignores) rows, so a document re-extracted at the same revision, or a record that vanished from
//! its pass outputs, leaves the old rows next to the new ones. After an apply, a row of document D whose `rec_id` no record of D's
//! current answer yields ([`tks_engine::commitments::answer_rec_ids`]: every revision group, every record through the validator) is
//! STALE. [`plan`] lists them per document; [`undo_doc`] gathers everything an [`apply`] removes or changes (the rows, their
//! `row_revisions`, their sidecar corrections with their positions, and the duplicate hides whose canonical row goes) so that
//! [`restore`] puts it back exactly.
//!
//! Three kinds of stale row. SUPERSEDED: the current answer still extracts the row's source sentence (a record of the document has the
//! same quote, whitespace collapsed) and gave it another row (other words). CONTAINED: a record's quote contains the row's quote or is
//! contained in it ([`fold`]ed, the shorter at least [`MIN_CONTAINED`] characters): the sentence is still extracted, cut differently.
//! Both are pruned. debt7-fix PR-1: the record must be of the row's kind or a compatible one ([`compatible_kinds`]: an action and a
//! milestone), and one record stands for one stale row (`pair_stale`); a row whose sentence only a record of another kind holds (an
//! open action re-extracted as a done event, the risk of a sentence that held two items) or whose record already stands for another
//! row of the sentence is VANISHED, with `quoted: kind` / `quoted: taken`. VANISHED: no record of the current answer quotes the sentence any more; the row is kept and
//! reported (`vanished`) unless the caller asks for them too (`include_vanished`), because a re-extraction that drops a sentence can
//! drop a real item (live 12-25: 11 of 41 such rows stated something no surviving row covers; 0 of 7 contained rows did).
//!
//! Never pruned (kept, and reported with the reason): a row a person corrected (a sidecar correction whose `source` is not `rule`), a
//! row with an item in the review queue, and a row a confirmed fact was derived from (`facts.date_basis` `derive.from`). A document
//! with no answer is never touched. A rule correction elsewhere whose `canonical` is a pruned row (a duplicate hide of a surviving
//! row) is released: the row gets the correction's `old` values back where it still holds the correction's `set` values, and the
//! correction goes, so the next fix plan compares the row with the rows that remain.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use tks_core::SortDyn;

use serde_json::{Map, Value, json};
use tks_core::{Error, ErrorCode};
use tks_store::{Row, Store, in_transaction, row_str};
use tks_workspace::Workspace;

use crate::{load_sidecar, sidecar_path};

type Res<T> = Result<T, Error>;

/// The kind named in the undo file header (`undo_file::with_header`).
pub const KIND: &str = "commitments-prune";

/// Why a stale row is kept.
pub const KEEP_CORRECTED: &str = "corrected";
pub const KEEP_QUEUED: &str = "review_queue";
pub const KEEP_FACT: &str = "confirmed_fact";
/// A stale row whose source sentence the current answer no longer extracts (kept unless `include_vanished`).
pub const KEEP_VANISHED: &str = "vanished";

/// The shortest folded quote a containment counts for (a short phrase is in too many sentences).
pub const MIN_CONTAINED: usize = 24;

/// A quote folded for containment: lower case, every run of characters that are not letters or digits one space, trimmed.
#[must_use]
pub fn fold(q: &str) -> String {
    let mut out = String::with_capacity(q.len());
    let mut gap = false;
    for c in q.chars().flat_map(char::to_lowercase) {
        if c.is_alphanumeric() {
            if gap && !out.is_empty() {
                out.push(' ');
            }
            gap = false;
            out.push(c);
        } else {
            gap = true;
        }
    }
    out
}

/// `a` contains `b` or `b` contains `a`, the shorter of the two at least [`MIN_CONTAINED`] characters.
fn contained(a: &str, b: &str) -> bool {
    let (s, l) = if a.chars().count() <= b.chars().count() {
        (a, b)
    } else {
        (b, a)
    };
    s.chars().count() >= MIN_CONTAINED && l.contains(s)
}

fn internal(m: impl Into<String>) -> Error {
    Error::new(ErrorCode::Internal, m)
}

fn write_json(p: &Path, v: &Value) -> Res<()> {
    tks_tasks::json::write_json(p, v, &[]).map_err(|e| internal(e.to_string()))
}

/// `confirmed fact ids by the commitment row they were derived from` (`facts.date_basis` = `{"derive": {"from": rec_id, ...}}`).
fn derived_facts(store: &dyn Store) -> Res<BTreeMap<String, Vec<String>>> {
    let mut out: BTreeMap<String, Vec<String>> = BTreeMap::new();
    if !store.has_table("facts")? || !store.has_column("facts", "date_basis")? {
        return Ok(out);
    }
    for r in store.query(
        "SELECT fact_id, date_basis FROM facts WHERE date_basis LIKE '%\"derive\"%' ORDER BY fact_id",
        &[],
    )? {
        let Some(v) = row_str(&r, "date_basis").and_then(|t| tks_core::json::parse_str(t).ok()) else {
            continue;
        };
        if let Some(from) = v
            .get("derive")
            .and_then(|d| d.get("from"))
            .and_then(Value::as_str)
        {
            out.entry(from.to_string())
                .or_default()
                .push(row_str(&r, "fact_id").unwrap_or_default().to_string());
        }
    }
    Ok(out)
}

/// Row ids with an item in the review queue (`commitment_review.json`).
fn queued(ws: &Workspace) -> BTreeSet<String> {
    let q: Value = std::fs::read_to_string(crate::ops::review_path(ws))
        .ok()
        .and_then(|t| tks_core::json::parse_str(&t).ok())
        .unwrap_or_else(|| json!({"items": []}));
    q["items"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|i| i.get("rec_id").and_then(Value::as_str).map(str::to_string))
        .collect()
}

/// The plan: for every document in scope with an answer, its stale rows (`remove`) and the stale rows kept (`kept`, with the reason).
/// `docs` limits the scope (default: every document of the manifest); `include_vanished` prunes the vanished rows too. Reads only.
///
/// # Errors
/// A store or manifest error, or a validator fault.
pub fn plan(
    store: &dyn Store,
    ws: &Workspace,
    docs: Option<&[String]>,
    include_vanished: bool,
) -> Res<Value> {
    if !store.has_table("commitments")? {
        return Ok(
            json!({"docs_checked": 0, "rows_checked": 0, "records_rejected": 0, "docs_without_answer": [],
                         "remove": [], "kept": [], "by_doc": {}}),
        );
    }
    let answers = tks_engine::commitments::current_answers(ws);
    let side = load_sidecar(&ws.corpus_out());
    let corr = side["corrections"].as_object().cloned().unwrap_or_default();
    let queue = queued(ws);
    let facts = derived_facts(store)?;
    let (mut remove, mut kept) = (Vec::new(), Vec::new());
    let (mut checked, mut rows_seen, mut no_answer, mut rejected) = (0usize, 0usize, Vec::new(), 0usize);
    let manifest = tks_engine::extract::load_manifest(ws)?;
    let wanted: Option<BTreeSet<&str>> = docs.map(|d| d.iter().map(String::as_str).collect());
    for (doc_id, meta) in &manifest {
        if wanted.as_ref().is_some_and(|w| !w.contains(doc_id.as_str())) {
            continue;
        }
        let rows = store.query(
            "SELECT rec_id, kind, text, quote, flags FROM commitments WHERE source_doc=? ORDER BY rec_id",
            &[json!(doc_id)],
        )?;
        let Some(obj) = answers.get(doc_id) else {
            if !rows.is_empty() {
                no_answer.push(json!(doc_id));
            }
            continue;
        };
        checked += 1;
        rows_seen += rows.len();
        let text = tks_engine::extract::doc_text(ws, meta)?;
        let ans = tks_engine::commitments::answer_rec_ids(
            store,
            ws,
            tks_engine::commitments::DocInput {
                id: doc_id,
                meta,
                text: &text,
            },
            obj,
        )?;
        rejected += ans.rejected;
        let stale: Vec<&Row> = rows
            .iter()
            .filter(|r| !ans.ids.contains(row_str(r, "rec_id").unwrap_or_default()))
            .collect();
        let paired = pair_stale(&stale, &ans.records);
        for (r, (state, note)) in stale.into_iter().zip(paired) {
            let rid = row_str(r, "rec_id").unwrap_or_default().to_string();
            let (superseded, is_contained) = (state == Stale::Superseded, state == Stale::Contained);
            let mut why: Vec<&str> = Vec::new();
            if !superseded && !is_contained && !include_vanished {
                why.push(KEEP_VANISHED);
            }
            if corr
                .get(&rid)
                .is_some_and(|c| c.get("source").and_then(Value::as_str) != Some("rule"))
            {
                why.push(KEEP_CORRECTED);
            }
            if queue.contains(&rid) {
                why.push(KEEP_QUEUED);
            }
            if facts.contains_key(&rid) {
                why.push(KEEP_FACT);
            }
            let mut e = json!({"rec_id": rid, "doc": doc_id, "kind": r.get("kind"), "text": r.get("text"),
                               "quote": r.get("quote"), "flags": r.get("flags"),
                               "stale": if superseded { "superseded" } else if is_contained { "contained" } else { "vanished" }});
            if let Some(n) = note {
                e["quoted"] = json!(n);
            }
            if why.is_empty() {
                remove.push(e);
            } else {
                e["keep"] = json!(why);
                if let Some(f) = facts.get(&rid) {
                    e["facts"] = json!(f);
                }
                kept.push(e);
            }
        }
    }
    let mut by_doc: BTreeMap<String, usize> = BTreeMap::new();
    for e in &remove {
        *by_doc
            .entry(e["doc"].as_str().unwrap_or_default().to_string())
            .or_insert(0) += 1;
    }
    Ok(
        json!({"docs_checked": checked, "rows_checked": rows_seen, "records_rejected": rejected,
              "docs_without_answer": no_answer, "remove": remove, "kept": kept, "by_doc": by_doc}),
    )
}

/// debt7-fix PR-1: how a stale row stands to the current answer.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Stale {
    Superseded,
    Contained,
    Vanished,
}

/// PR-1: may a record of kind `b` stand for a stale row of kind `a`? The same kind, or an action and a milestone (both a thing to do).
/// An open action re-extracted as an event (a thing that happened), a risk or a decision is another item.
#[must_use]
pub fn compatible_kinds(a: &str, b: &str) -> bool {
    a == b || matches!((a, b), ("action", "milestone") | ("milestone", "action"))
}

fn words3(t: &str) -> BTreeSet<String> {
    t.split(|c: char| !c.is_alphanumeric())
        .filter(|w| w.chars().count() >= 3)
        .map(str::to_lowercase)
        .collect()
}

/// PR-1: pair the stale rows of one document with the records of its current answer, one record for at most one row. A stale row is
/// SUPERSEDED by a record with its quote (whitespace collapsed) and a [`compatible_kinds`] kind, CONTAINED by one whose quote contains
/// its quote or is contained in it ([`contained`]) with such a kind; pairs with the most shared text words are taken first (then row
/// order, then answer order), exact quotes before containment. Every other stale row is VANISHED; when a record had its sentence the
/// note says why it did not count: `kind` (no record of a compatible kind) or `taken` (each such record already stands for another
/// row: one sentence that held two items re-extracted as one record).
fn pair_stale(
    stale: &[&Row],
    records: &[(String, String, String, String)],
) -> Vec<(Stale, Option<&'static str>)> {
    let quote = |r: &Row| tks_textnorm::collapse_ws(row_str(r, "quote").unwrap_or_default());
    let kind = |r: &Row| row_str(r, "kind").unwrap_or_default().to_string();
    let rq: Vec<String> = stale.iter().map(|r| quote(r)).collect();
    let rk: Vec<String> = stale.iter().map(|r| kind(r)).collect();
    let rw: Vec<BTreeSet<String>> = stale
        .iter()
        .map(|r| words3(row_str(r, "text").unwrap_or_default()))
        .collect();
    let fq: Vec<String> = rq.iter().map(|q| fold(q)).collect();
    let fr: Vec<String> = records.iter().map(|x| fold(&x.0)).collect();
    let mut out: Vec<(Stale, Option<&'static str>)> = vec![(Stale::Vanished, None); stale.len()];
    let mut used = vec![false; records.len()];
    for (state, same) in [(Stale::Superseded, true), (Stale::Contained, false)] {
        let mut pairs: Vec<(usize, usize, usize)> = Vec::new();
        for i in 0..stale.len() {
            if out[i].0 != Stale::Vanished || rq[i].is_empty() {
                continue;
            }
            for (j, rec) in records.iter().enumerate() {
                let hit = if same {
                    rec.0 == rq[i]
                } else {
                    rec.0 != rq[i] && contained(&fq[i], &fr[j])
                };
                if !hit {
                    continue;
                }
                if !compatible_kinds(&rk[i], &rec.1) {
                    out[i].1 = out[i].1.or(Some("kind"));
                    continue;
                }
                pairs.push((rw[i].intersection(&words3(&rec.2)).count(), i, j));
            }
        }
        pairs.sort_by_dyn(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)).then(a.2.cmp(&b.2)));
        for (_, i, j) in pairs {
            if out[i].0 == Stale::Vanished && !used[j] {
                out[i] = (state, None);
                used[j] = true;
            } else if out[i].0 == Stale::Vanished {
                out[i].1 = Some("taken");
            }
        }
    }
    out
}

/// One line of a plan: `prune: N stale row(s) in D document(s) (K kept: ...); checked R rows of C documents`.
#[must_use]
pub fn line(plan: &Value) -> String {
    let n = plan["remove"].as_array().map_or(0, Vec::len);
    let d = plan["by_doc"].as_object().map_or(0, Map::len);
    let kept = plan["kept"].as_array().cloned().unwrap_or_default();
    let mut why: BTreeMap<String, usize> = BTreeMap::new();
    for k in &kept {
        for w in k["keep"].as_array().into_iter().flatten() {
            *why.entry(w.as_str().unwrap_or_default().to_string()).or_insert(0) += 1;
        }
    }
    let w: Vec<String> = why.iter().map(|(k, v)| format!("{k}={v}")).collect();
    format!(
        "prune: {n} stale row(s) in {d} document(s) ({} kept{}); checked {} rows of {} documents",
        kept.len(),
        if w.is_empty() {
            String::new()
        } else {
            format!(": {}", w.join(", "))
        },
        plan["rows_checked"],
        plan["docs_checked"]
    )
}

fn sidecar_text(ws: &Workspace) -> Option<String> {
    std::fs::read_to_string(sidecar_path(&ws.corpus_out())).ok()
}

fn sha(t: Option<&str>) -> Value {
    use sha2::{Digest as _, Sha256};
    t.map_or(Value::Null, |t| {
        json!(
            Sha256::digest(t.as_bytes())
                .iter()
                .fold(String::new(), |mut a, b| {
                    use std::fmt::Write as _;
                    let _ = write!(a, "{b:02x}");
                    a
                })
        )
    })
}

/// Everything [`apply`] removes or changes for `plan`, as the undo file holds it (before the command's header): `rows` (every column
/// of each pruned row), `row_revisions`, `corrections` (`[index in the sidecar, rec_id, entry]`, the pruned rows' own and the released
/// hides'), `released` (the full row before, of each surviving row whose hide is released) and the sidecar digest before.
///
/// # Errors
/// A store error.
pub fn undo_doc(store: &dyn Store, ws: &Workspace, plan: &Value) -> Res<Value> {
    let ids: Vec<String> = plan["remove"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|e| e["rec_id"].as_str().map(str::to_string))
        .collect();
    let set: BTreeSet<&str> = ids.iter().map(String::as_str).collect();
    let mut rows = Vec::new();
    let mut revs = Vec::new();
    for id in &ids {
        rows.extend(store.query("SELECT * FROM commitments WHERE rec_id=?", &[json!(id)])?);
        if store.has_table("row_revisions")? {
            revs.extend(store.query(
                "SELECT * FROM row_revisions WHERE row_kind='commitment' AND row_id=? ORDER BY doc_id, revision",
                &[json!(id)],
            )?);
        }
    }
    let text = sidecar_text(ws);
    let side = load_sidecar(&ws.corpus_out());
    let mut corrections = Vec::new();
    let mut released = Vec::new();
    for (i, (rid, c)) in side["corrections"].as_object().into_iter().flatten().enumerate() {
        let own = set.contains(rid.as_str());
        let orphan = !own
            && c.get("source").and_then(Value::as_str) == Some("rule")
            && c.get("canonical")
                .and_then(Value::as_str)
                .is_some_and(|k| set.contains(k));
        if own || orphan {
            corrections.push(json!([i, rid, c]));
        }
        if orphan
            && let Some(r) = store
                .query("SELECT * FROM commitments WHERE rec_id=?", &[json!(rid)])?
                .into_iter()
                .next()
        {
            released.push(Value::Object(r));
        }
    }
    // D06: the columns the apply sets on each released row (its correction's `old` values), which the restore checks
    let mut after = Map::new();
    for r in &released {
        if let Some(rid) = r["rec_id"].as_str()
            && let Some(a) = release_after(&corrections, r)
        {
            after.insert(rid.to_string(), Value::Object(a));
        }
    }
    Ok(
        json!({"rows": rows, "row_revisions": revs, "corrections": corrections, "released": released, "after": after,
              "sidecar_sha256_before": sha(text.as_deref())}),
    )
}

/// D06: what [`apply`] writes on the released row `r` (as it was before the prune): its correction's `old` values of the columns
/// the correction set, when the row still holds the correction's `set` values; `None` when the apply leaves the row alone.
fn release_after(corrections: &[Value], r: &Value) -> Option<Map<String, Value>> {
    let rid = r["rec_id"].as_str()?;
    let c = corrections.iter().find(|c| c[1].as_str() == Some(rid))?;
    let set = c[2]["set"].as_object()?;
    if !set.iter().all(|(k, v)| r.get(k) == Some(v)) {
        return None;
    }
    Some(
        c[2]["old"]
            .as_object()
            .into_iter()
            .flatten()
            .filter(|(k, _)| set.contains_key(*k))
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect(),
    )
}

fn insert_row(store: &dyn Store, table: &str, r: &Row) -> Res<()> {
    let cols: Vec<&String> = r.keys().collect();
    let sql = format!(
        "INSERT INTO {table} ({}) VALUES ({})",
        cols.iter().map(|c| c.as_str()).collect::<Vec<_>>().join(", "),
        vec!["?"; cols.len()].join(", ")
    );
    let vals: Vec<Value> = cols.iter().map(|c| r[c.as_str()].clone()).collect();
    store.execute(&sql, &vals)?;
    Ok(())
}

fn update_row(store: &dyn Store, r: &Row) -> Res<()> {
    let id = r.get("rec_id").cloned().unwrap_or(Value::Null);
    let cols: Vec<&String> = r.keys().filter(|k| k.as_str() != "rec_id").collect();
    if cols.is_empty() {
        return Ok(());
    }
    let sql = format!(
        "UPDATE commitments SET {} WHERE rec_id=?",
        cols.iter()
            .map(|c| format!("{c}=?"))
            .collect::<Vec<_>>()
            .join(", ")
    );
    let mut vals: Vec<Value> = cols.iter().map(|c| r[c.as_str()].clone()).collect();
    vals.push(id);
    store.execute(&sql, &vals)?;
    Ok(())
}

/// Apply an [`undo_doc`] (written to its file first by the caller): delete the rows and their `row_revisions` in one transaction,
/// release the orphaned duplicate hides, then drop those corrections from the sidecar. Returns `{removed, row_revisions, corrections,
/// released}`.
///
/// # Errors
/// A store or file error (the transaction rolls back; the sidecar is written after it commits).
pub fn apply(store: &dyn Store, ws: &Workspace, undo: &Value) -> Res<Value> {
    let ids: Vec<String> = undo["rows"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|r| r["rec_id"].as_str().map(str::to_string))
        .collect();
    let corr: Vec<(String, Value)> = undo["corrections"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|c| Some((c[1].as_str()?.to_string(), c[2].clone())))
        .collect();
    let mut released = 0usize;
    in_transaction(store, || {
        for id in &ids {
            store.execute("DELETE FROM commitments WHERE rec_id=?", &[json!(id)])?;
            if store.has_table("row_revisions")? {
                store.execute(
                    "DELETE FROM row_revisions WHERE row_kind='commitment' AND row_id=?",
                    &[json!(id)],
                )?;
            }
        }
        for r in undo["released"].as_array().into_iter().flatten() {
            let rid = r["rec_id"].as_str().unwrap_or_default();
            let Some((_, c)) = corr.iter().find(|(k, _)| k == rid) else {
                continue;
            };
            let set = c["set"].as_object().cloned().unwrap_or_default();
            if set.iter().all(|(k, v)| r.get(k) == Some(v)) {
                let mut back = Map::new();
                back.insert("rec_id".into(), json!(rid));
                for (k, v) in c["old"].as_object().into_iter().flatten() {
                    if set.contains_key(k) {
                        back.insert(k.clone(), v.clone());
                    }
                }
                update_row(store, &back)?;
                released += 1;
            }
        }
        Ok(())
    })?;
    let gone: BTreeSet<&str> = corr.iter().map(|(k, _)| k.as_str()).collect();
    if !gone.is_empty() {
        let out = ws.corpus_out();
        let mut side = load_sidecar(&out);
        if let Some(m) = side["corrections"].as_object_mut() {
            m.retain(|k, _| !gone.contains(k.as_str()));
        }
        write_json(&sidecar_path(&out), &side)?;
    }
    Ok(
        json!({"removed": ids.len(), "row_revisions": undo["row_revisions"].as_array().map_or(0, Vec::len),
              "corrections": corr.len(), "released": released}),
    )
}

/// D06, the released rows of [`restore`]: a released row is put back only where it still holds what the apply set (`after`; derived
/// from the corrections for a file written before D06), and only in those columns; a row changed since goes to `kept` / `skipped`.
fn restore_released(
    store: &dyn Store,
    undo: &Value,
    kept: &mut BTreeSet<String>,
    skipped: &mut Vec<Value>,
) -> Res<()> {
    let all_corr: Vec<Value> = undo["corrections"].as_array().cloned().unwrap_or_default();
    for r in undo["released"].as_array().into_iter().flatten() {
        let Some(row) = r.as_object() else { continue };
        let Some(rid) = row.get("rec_id").and_then(Value::as_str) else {
            continue;
        };
        let after = match undo.get("after").and_then(Value::as_object) {
            Some(m) => m.get(rid).and_then(Value::as_object).cloned(),
            None => release_after(&all_corr, r),
        };
        let Some(after) = after else { continue };
        let now = store
            .query("SELECT * FROM commitments WHERE rec_id=?", &[json!(rid)])?
            .into_iter()
            .next();
        let diff = crate::ops::changed_since(rid, now.as_ref(), &after);
        if diff.is_empty() {
            let mut back = Map::new();
            back.insert("rec_id".into(), json!(rid));
            for c in after.keys() {
                back.insert(c.clone(), row.get(c).cloned().unwrap_or(Value::Null));
            }
            update_row(store, &back)?;
        } else {
            kept.insert(rid.to_string());
            skipped.extend(diff);
        }
    }
    Ok(())
}

/// Undo an [`apply`]: re-insert the rows and their `row_revisions`, put the released rows back as they were, and put every
/// correction back at its position in the sidecar. D06: a released row is put back only where it still holds what the apply set
/// (the columns of its `after`); a row a later write changed is kept, reported in `skipped` (`{rec_id, column, now, set_by_apply}`),
/// and its correction is not put back. The sidecar is byte-identical to the one before the prune when nothing else
/// changed it since (`sidecar_identical`). Rows that exist again (a later apply re-created them) are left and counted (`present`).
///
/// # Errors
/// A store or file error.
pub fn restore(store: &dyn Store, ws: &Workspace, undo: &Value) -> Res<Value> {
    let (mut restored, mut present, mut revs) = (0usize, 0usize, 0usize);
    let mut kept: BTreeSet<String> = BTreeSet::new();
    let mut skipped: Vec<Value> = Vec::new();
    in_transaction(store, || {
        for r in undo["rows"].as_array().into_iter().flatten() {
            let Some(r) = r.as_object() else { continue };
            let id = r.get("rec_id").cloned().unwrap_or(Value::Null);
            if store
                .query("SELECT rec_id FROM commitments WHERE rec_id=?", &[id])?
                .is_empty()
            {
                insert_row(store, "commitments", r)?;
                restored += 1;
            } else {
                present += 1;
            }
        }
        for r in undo["row_revisions"].as_array().into_iter().flatten() {
            let Some(r) = r.as_object() else { continue };
            let have = store.query(
                "SELECT row_id FROM row_revisions WHERE row_kind=? AND row_id=? AND doc_id=? AND revision=?",
                &[
                    r.get("row_kind").cloned().unwrap_or(Value::Null),
                    r.get("row_id").cloned().unwrap_or(Value::Null),
                    r.get("doc_id").cloned().unwrap_or(Value::Null),
                    r.get("revision").cloned().unwrap_or(Value::Null),
                ],
            )?;
            if have.is_empty() {
                insert_row(store, "row_revisions", r)?;
                revs += 1;
            }
        }
        restore_released(store, undo, &mut kept, &mut skipped)?;
        Ok(())
    })?;
    let corr: Vec<(usize, String, Value)> = undo["corrections"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|c| {
            Some((
                usize::try_from(c[0].as_u64()?).ok()?,
                c[1].as_str()?.to_string(),
                c[2].clone(),
            ))
        })
        .filter(|(_, rid, _)| !kept.contains(rid))
        .collect();
    let out = ws.corpus_out();
    if !corr.is_empty() {
        let mut side = load_sidecar(&out);
        let now: Vec<(String, Value)> = side["corrections"]
            .as_object()
            .into_iter()
            .flatten()
            .filter(|(k, _)| !corr.iter().any(|(_, c, _)| c == *k))
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        let mut merged: Vec<(String, Value)> = Vec::with_capacity(now.len() + corr.len());
        let mut it = now.into_iter();
        let mut want = corr.clone();
        want.sort_by_key_dyn(|c| c.0);
        let mut wi = want.into_iter().peekable();
        loop {
            if let Some((i, _, _)) = wi.peek()
                && *i <= merged.len()
            {
                let (_, k, v) = wi.next().unwrap_or_default();
                merged.push((k, v));
                continue;
            }
            if let Some(x) = it.next() {
                merged.push(x);
            } else {
                merged.extend(wi.by_ref().map(|(_, k, v)| (k, v)));
                break;
            }
        }
        side["corrections"] = Value::Object(merged.into_iter().collect());
        write_json(&sidecar_path(&out), &side)?;
    }
    let after = sidecar_text(ws);
    let mut result = json!({"restored": restored, "present": present, "row_revisions": revs,
              "corrections": corr.len(), "released": undo["released"].as_array().map_or(0, Vec::len),
              "sidecar_identical": sha(after.as_deref()) == undo["sidecar_sha256_before"]});
    if !skipped.is_empty() {
        result["skipped"] = Value::Array(skipped);
    }
    Ok(result)
}
