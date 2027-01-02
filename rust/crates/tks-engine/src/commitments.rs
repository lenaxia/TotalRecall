//! The commitments layer (`tks/commitments.py`, `triage.rebind_commitments`): ingest the saved records, evaluate recall against
//! hand-labelled gold, list staged surfaces with suggestions, bind owners that now resolve.
//!
//! Records are OPEN-WORLD: an owner or subject that does not resolve is kept as a surface and STAGED for promotion into the
//! glossary (`staged_entities`).

use crate::extract::{batch_files, doc_text, load_manifest, write_json};
use crate::registry::{StoreRegistry, matcher_registry};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use tks_candidates::{LIKELY, is_generic};
use tks_core::CollectBTree;
use tks_core::SortDyn;
use tks_core::pyval::{py_repr, py_str, truthy};
use tks_core::{Error, ErrorCode};
use tks_matcher::{Cluster, Docs, Index, Item, Proposal, best_suggestion, cluster_surfaces};
use tks_store::{CommitmentRow, Store, in_transaction, row_str};
use tks_validate::Rejection;
use tks_validate::commitments::{
    COMPOSITE, DUE_PERIOD_FLAG, DUE_RESOLVED_FLAG, EXTRACTOR_VER, INFER_FLAG, INFER_TBD_FLAG,
    validate_entities_why, validate_record,
};
use tks_workspace::Workspace;

type Result<T> = std::result::Result<T, Error>;

fn fault(f: &tks_core::Fault) -> Error {
    Error::new(
        ErrorCode::Internal,
        format!("validator fault ({}): {}", f.kind.as_str(), f.message),
    )
}

fn norm(s: Option<&Value>) -> String {
    // `_norm(x)`: collapse whitespace of a string; a missing or null value is the empty string
    s.and_then(Value::as_str)
        .map(tks_textnorm::collapse_ws)
        .unwrap_or_default()
}

/// `(scope_text, header_text)` of a record reconciled by the multi-pass pipeline (its `sources`), else `(None, "")`: the text of the chunks
/// it names, read from `passes/<doc>/chunks.json` (`owner_rule.record_scope`; the file of REVISION 1 whatever the revision of the text:
/// the reference reads that path only, see `docs/archive/RUST_PLAN.md` section 11 row 56). `cache` holds the parsed file per document.
#[allow(clippy::many_single_char_names)] // the offsets of `record_scope`, as in the reference
fn scope_of(
    rec: &Value,
    doc_id: &str,
    text: &str,
    cache: &mut BTreeMap<String, Option<Value>>,
    ws: &Workspace,
) -> (Option<String>, String) {
    if !rec.is_object() {
        return (None, String::new());
    }
    let srcs = tks_owner_rule::record_sources(rec);
    if srcs.is_empty() {
        return (None, String::new());
    }
    let data = cache.entry(doc_id.to_string()).or_insert_with(|| {
        let p = ws.passes_base().join("passes").join(doc_id).join("chunks.json");
        std::fs::read(p)
            .ok()
            .and_then(|b| String::from_utf8(b).ok())
            .and_then(|s| tks_core::json::parse_str(&s).ok())
    });
    let Some(data) = data.as_ref().filter(|d| truthy(d)) else {
        return (None, String::new());
    };
    let mut by_id: BTreeMap<&str, &Value> = BTreeMap::new();
    if let Some(chunks) = data.get("chunks").and_then(Value::as_array) {
        for c in chunks {
            if let Some(id) = c.get("id").and_then(Value::as_str) {
                by_id.insert(id, c);
            }
        }
    }
    let ci = tks_textnorm::CharIndex::new(text);
    let chunk_text = |c: &str| -> Option<String> {
        let ch = by_id.get(c)?;
        let (a, b) = (
            ch.get("start")
                .and_then(Value::as_u64)
                .and_then(|n| usize::try_from(n).ok())
                .unwrap_or(0),
            ch.get("end")
                .and_then(Value::as_u64)
                .and_then(|n| usize::try_from(n).ok())
                .unwrap_or(0),
        );
        let n = ci.len();
        let (a, b) = (a.min(n), b.min(n));
        let body = if a >= b {
            String::new()
        } else {
            match (ci.byte_of(a), ci.byte_of(b)) {
                (Some(x), Some(y)) => text[x..y].to_string(),
                _ => String::new(),
            }
        };
        let header = ch.get("header_text").and_then(Value::as_str).unwrap_or_default();
        if ch.get("header_repeat").is_some_and(truthy) && !header.is_empty() {
            Some(format!("{header}\n{body}"))
        } else {
            Some(body)
        }
    };
    let meta_text = data.get("meta_text").and_then(Value::as_str).unwrap_or_default();
    tks_owner_rule::chunk_scope_text(text, meta_text, &srcs, chunk_text)
        .map_or((None, String::new()), |(s, h)| (Some(s), h))
}

/// Counters of an `apply_doc` run (`stats` of the reference).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DocStats {
    pub owners_unverified: usize,
    pub due_unresolved: usize,
    /// records that got a writer (`stated_by`, D62)
    pub stated_by: usize,
    /// owners the inference took from the block author (`owner_inferred_author`)
    pub owners_inferred_author: usize,
    /// owner texts that were placeholders (`owner_tbd`)
    pub owners_tbd: usize,
    /// owner texts naming several owners (`owner_composite`, D63)
    pub owners_composite: usize,
    /// dues the post-pass resolved (`due_resolved_postpass`)
    pub dues_resolved_postpass: usize,
    /// period phrases (`due_period`)
    pub dues_period: usize,
    /// dropped entity entries by reason (`entities dropped by reason: ...` of `commitments apply`)
    pub dropped_by_reason: BTreeMap<&'static str, usize>,
    /// rows whose project changed (`projects_assigned`, XF-1)
    pub projects_assigned: usize,
}

/// One document: its id, manifest entry and text.
#[derive(Debug, Clone, Copy)]
pub struct DocInput<'a> {
    pub id: &'a str,
    pub meta: &'a Value,
    pub text: &'a str,
}

/// Validate and ingest one document's response -> `(records_kept, entities_dropped)`. A bad record becomes an error entry; an
/// entity entry with a missing or wrong quote is dropped and counted.
#[allow(clippy::too_many_lines)] // one function in the reference, ported statement for statement
pub fn apply_doc(
    store: &dyn Store,
    ws: &Workspace,
    doc: DocInput<'_>,
    obj: &Value,
    errors: &mut Vec<Value>,
    stats: &mut DocStats,
) -> Result<(usize, usize)> {
    let DocInput {
        id: doc_id,
        meta,
        text,
    } = doc;
    if !obj.is_object() {
        crate::extract::reject(
            errors,
            doc_id,
            None,
            &crate::extract::bad_type("the answer", "an object", obj),
            None,
        );
        return Ok((0, 0));
    }
    let records: Vec<Value> = match obj.get("records") {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::Array(a)) => a.clone(),
        Some(other) => {
            crate::extract::reject(
                errors,
                doc_id,
                None,
                &crate::extract::bad_type("records", "a list", other),
                None,
            );
            Vec::new()
        }
    };
    in_transaction(store, || {
        let reg = StoreRegistry::new(store);
        let mut kept = 0;
        let mut applied_ids: Vec<String> = Vec::new();
        let mut applied_quotes: Vec<(String, String)> = Vec::new(); // MS-1
        let mut cache: BTreeMap<String, Option<Value>> = BTreeMap::new();
        for (i, rec) in records.iter().enumerate() {
            let (scope, header) = scope_of(rec, doc_id, text, &mut cache, ws);
            tks_core::failpoint::hit("commitments.validate_record")?;
            let res = validate_record(rec, text, meta, &reg, scope.as_deref(), &header);
            reg.check()?;
            let r = match res {
                Ok(r) => r,
                Err(Rejection::Rejected(msg)) => {
                    crate::extract::reject_code(errors, doc_id, Some(i), &msg, None, Some(rec));
                    continue;
                }
                Err(Rejection::BadType(msg)) => {
                    crate::extract::reject_code(errors, doc_id, Some(i), &msg, Some("BAD_TYPE"), Some(rec));
                    continue;
                }
                Err(Rejection::Fault(f)) => return Err(fault(&f)),
            };
            let due_basis = r.due_basis_json();
            let inserted = store.insert_commitment(&CommitmentRow {
                rec_id: r.rec_id.clone(),
                kind: r.kind.clone(),
                text: r.text.clone(),
                owner_surface: r.owner_surface.clone(),
                owner_entity_id: r.owner_entity_id.clone(),
                subject_surface: r.subject_surface.clone(),
                subject_entity_id: r.subject_entity_id.clone(),
                due: r.due.clone(),
                due_raw: r.due_raw.clone(),
                status: r.status.clone(),
                source_doc: doc_id.to_string(),
                observed_at: r.observed_at.clone(),
                quote: r.quote.clone(),
                extractor_ver: EXTRACTOR_VER.to_string(),
                due_basis: due_basis.clone(),
                due_confidence: r.due_confidence.clone(),
                due_end: r.due_end.clone(),
            })?;
            let dup = !inserted;
            // DP-6: the flag `due_resolved_postpass` says the row's due is a day the post-pass resolved. A row stored before (`dup`:
            // insert or ignore) keeps its own due; the flag is set only when the row holds a due, so it never marks a NULL due
            let stored_due: Option<String> = if dup {
                store
                    .query("SELECT due FROM commitments WHERE rec_id=?", &[json!(r.rec_id)])?
                    .first()
                    .and_then(|x| x.get("due").and_then(Value::as_str).map(str::to_string))
            } else {
                r.due.clone()
            };
            kept += 1;
            applied_ids.push(r.rec_id.clone());
            applied_quotes.push((r.rec_id.clone(), r.quote.clone()));
            let rev = meta
                .get("revision")
                .filter(|v| !v.is_boolean())
                .and_then(Value::as_i64)
                .unwrap_or(1);
            if rev >= 2 {
                crate::revisions::tag_row(store, "commitment", &r.rec_id, doc_id, rev)?;
            }
            let due_unresolved = r.due_basis.as_ref().is_some_and(|b| {
                matches!(
                    b.get("basis").and_then(Value::as_str),
                    Some("unresolved" | "llm-iso-unverified")
                )
            });
            if r.stated_by.is_some() {
                // who wrote the sentence and when (`tks_owner_rule::stated`, migration 3); NULL otherwise
                store.execute(
                    "UPDATE commitments SET stated_by=?, stated_at=? WHERE rec_id=?",
                    &[json!(r.stated_by), json!(r.stated_at), json!(r.rec_id)],
                )?;
            }
            let on = [
                ("due_unresolved", due_unresolved),
                ("owner_unverified", r.owner_unverified),
                (INFER_FLAG, r.owner_inferred_author),
                (INFER_TBD_FLAG, r.owner_tbd),
                (COMPOSITE, r.owner_composite),
                (DUE_RESOLVED_FLAG, r.due_resolved_postpass && stored_due.is_some()),
                (DUE_PERIOD_FLAG, r.due_period),
                (
                    "status_later_entry",
                    rec.get("status_later_entry").is_some_and(truthy),
                ), // XF-5 (passes reconcile)
                (
                    "review_corrected",
                    rec.get("review_corrected").is_some_and(truthy),
                ), // XF-7
            ];
            let flags: Vec<&str> = on.iter().filter(|(_, v)| *v).map(|(f, _)| *f).collect();
            if !flags.is_empty() {
                store.set_commitment_flags(&r.rec_id, &flags.join(","))?;
            } else if dup && r.due_resolved_postpass && stored_due.is_none() {
                // DP-6: no flag of the record is set, so the stored flags stay; one an earlier apply set on this NULL due goes
                let now = store
                    .query("SELECT flags FROM commitments WHERE rec_id=?", &[json!(r.rec_id)])?
                    .first()
                    .and_then(|x| x.get("flags").and_then(Value::as_str).map(str::to_string))
                    .unwrap_or_default();
                let kept: Vec<&str> = now
                    .split(',')
                    .filter(|f| !f.is_empty() && *f != DUE_RESOLVED_FLAG)
                    .collect();
                if kept.len() != now.split(',').filter(|f| !f.is_empty()).count() {
                    store.execute(
                        "UPDATE commitments SET flags=? WHERE rec_id=?",
                        &[
                            if kept.is_empty() {
                                Value::Null
                            } else {
                                json!(kept.join(","))
                            },
                            json!(r.rec_id),
                        ],
                    )?;
                }
            }
            if dup {
                let latest = rec.get("status_later_entry").is_some_and(truthy);
                later_status(store, &r.rec_id, &r.status, &r.quote, text, latest)?;
            }
            stats.owners_unverified += usize::from(r.owner_unverified);
            stats.stated_by += usize::from(r.stated_by.is_some());
            stats.owners_inferred_author += usize::from(r.owner_inferred_author);
            stats.owners_tbd += usize::from(r.owner_tbd);
            stats.owners_composite += usize::from(r.owner_composite);
            stats.dues_resolved_postpass += usize::from(r.due_resolved_postpass && stored_due.is_some());
            stats.dues_period += usize::from(r.due_period);
            stats.due_unresolved += usize::from(due_unresolved);
            for (surf, eid) in [
                (&r.owner_surface, &r.owner_entity_id),
                (&r.subject_surface, &r.subject_entity_id),
            ] {
                if let (Some(s), None) = (surf, eid)
                    && !s.is_empty()
                {
                    store.insert_staged_entity(s, doc_id, None, Some(&r.quote))?;
                }
            }
        }
        let mut why = Vec::new();
        let (ents, dropped) = match validate_entities_why(obj.get("entities"), text, &mut why) {
            Ok(r) => r,
            Err(b) => {
                crate::extract::reject_code(errors, doc_id, None, &b.message, Some("BAD_TYPE"), None);
                (Vec::new(), 0)
            }
        };
        for w in &why {
            *stats.dropped_by_reason.entry(w.reason).or_insert(0) += 1;
        }
        // the project of each record from where it stands in the document (XF-1)
        let n_proj = assign_projects(store, ws, text, meta, &applied_ids)?;
        stats.projects_assigned += n_proj;
        // the section a meeting summary's row stands in (MS-1, a sidecar): a label that cannot be written leaves the row without
        // one (`tks sections plan` / `apply` writes it later); it never fails the document
        let _ = crate::sections::assign(ws, text, meta, &applied_quotes);
        for e in &ents {
            let s = norm(e.get("surface"));
            if store.resolve_entity(&s)?.is_none() {
                store.insert_staged_entity(
                    &s,
                    doc_id,
                    e.get("type_guess").and_then(Value::as_str),
                    Some(&norm(e.get("quote"))),
                )?;
            }
        }
        Ok((kept, dropped))
    })
}

/// `LATER_STATUS_FLAG`: a later record of the same item in one document set the status (hygiene2 HY-3).
pub const LATER_STATUS_FLAG: &str = "status_later_record";

/// `_later_status`: the same item twice in one document (same `rec_id`): the record whose quote stands LATER in the document states
/// the newer status and wins; flag `status_later_record`. A status the reconciler took from the item's latest entry (`latest_entry`,
/// XF-5) wins wherever its quote stands.
fn later_status(
    store: &dyn Store,
    rec_id: &str,
    status: &str,
    quote: &str,
    text: &str,
    latest_entry: bool,
) -> Result<()> {
    let old = store.query(
        "SELECT status, quote, flags FROM commitments WHERE rec_id=? ORDER BY rec_id",
        &[json!(rec_id)],
    )?;
    let Some(o) = old.first() else { return Ok(()) };
    if row_str(o, "status") == Some(status) {
        return Ok(());
    }
    // `text.find(quote or "\0")` (code points; only the order matters)
    let find = |q: Option<&str>| -> Option<usize> {
        let q = q.filter(|q| !q.is_empty()).unwrap_or("\0");
        text.find(q)
    };
    let (pos_old, pos_new) = (find(row_str(o, "quote")), find(Some(quote)));
    if !latest_entry && (pos_old.is_none() || pos_new.is_none_or(|n| pos_old.is_some_and(|po| n <= po))) {
        return Ok(());
    }
    let mut set: BTreeSet<String> = row_str(o, "flags")
        .unwrap_or("")
        .split(',')
        .filter(|f| !f.is_empty())
        .map(str::to_string)
        .collect();
    set.insert(LATER_STATUS_FLAG.to_string());
    let flags = set.into_iter().collect::<Vec<_>>().join(",");
    store.execute(
        "UPDATE commitments SET status=?, flags=? WHERE rec_id=?",
        &[json!(status), json!(flags), json!(rec_id)],
    )?;
    Ok(())
}

thread_local! {
    /// `forms_for(store)`: the Project forms, kept while the store's Project registry is unchanged.
    static FORMS: std::cell::RefCell<Option<(String, std::rc::Rc<crate::record_project::ProjectForms>)>> =
        const { std::cell::RefCell::new(None) };
}

/// `record_project.assign(store, doc_id, text, meta, applied_ids)` with the forms of the store kept between documents.
pub fn assign_projects(
    store: &dyn Store,
    ws: &Workspace,
    text: &str,
    meta: &Value,
    rec_ids: &[String],
) -> Result<usize> {
    if rec_ids.is_empty() || !store.has_column("commitments", "project_entity_id")? {
        return Ok(0);
    }
    let sig = store.query(
        "SELECT COUNT(*) AS n, COUNT(DISTINCT a.alias) AS m FROM entities e LEFT JOIN entity_aliases a \
         ON a.entity_id = e.entity_id WHERE e.type_id='Project' ORDER BY 1",
        &[],
    )?;
    let key = format!(
        "{}\u{0}{}",
        store.path(),
        serde_json::to_string(&sig).unwrap_or_default()
    );
    let cached = FORMS.with(|f| {
        f.borrow()
            .as_ref()
            .filter(|(k, _)| *k == key)
            .map(|(_, v)| std::rc::Rc::clone(v))
    });
    let forms = if let Some(f) = cached {
        f
    } else {
        let f = std::rc::Rc::new(crate::record_project::forms_for(store, ws)?);
        FORMS.with(|c| *c.borrow_mut() = Some((key, std::rc::Rc::clone(&f))));
        f
    };
    crate::record_project::assign(store, &forms, text, meta, rec_ids, false)
}

/// DP-4: the flags `now` with a correction's marks: those `set` has and `old` had not are added (in `set`'s order), those `old` had
/// and `set` has not are removed; NULL when none is left.
fn remark(now: &Value, old: &Value, set: &Value) -> Value {
    let split = |v: &Value| -> Vec<String> {
        v.as_str()
            .unwrap_or("")
            .split(',')
            .map(str::trim)
            .filter(|f| !f.is_empty())
            .map(str::to_string)
            .collect()
    };
    let (n, o, w) = (split(now), split(old), split(set));
    let mut out: Vec<String> = n
        .into_iter()
        .filter(|f| w.contains(f) || !o.contains(f))
        .collect();
    for f in w {
        if !o.contains(&f) && !out.contains(&f) {
            out.push(f);
        }
    }
    if out.is_empty() {
        Value::Null
    } else {
        json!(out.join(","))
    }
}

/// D43: the key of a corrections sidecar entry (`commitment_fixes.json`) that holds the evidence the correction was applied on
/// ([`RowEvidence::of`] of the row as the apply left it). `reapply_corrections` keeps the correction's hide while the row's evidence
/// is still this one, and drops the hide once it changed (the row is then planned again). An entry written before D43 has none.
pub const APPLIED_ON: &str = "applied_on";

/// D43: the flags of a correction that hide its row or name the hiding rule (`tks_commitment_fix::hidden_reason` reads the first
/// four; rule `template` sets `template` beside `noise`).
pub const HIDE_MARKS: [&str; 5] = ["duplicate", "superseded_duplicate", "stale", "noise", "template"];

fn doc_key(source_doc: &str) -> String {
    source_doc.strip_suffix(".md").unwrap_or(source_doc).to_string()
}

/// D58 / D43: the evidence a rule correction of a row is planned and applied on: each document its rules read (the row's own
/// document and, for a copy, its canonical's), as `[doc, current revision or null, sha256 of the document file (16 hex) or null]`,
/// and the row's extracted words (`kind`, `text`, `quote`, `source_doc`). A new revision, an edited document file or a re-extracted
/// row changes it; the day a plan runs does not, nor does a column a reconcile derives again (flags, writer, status).
pub struct RowEvidence<'a> {
    store: &'a dyn Store,
    ws: &'a Workspace,
    man: serde_json::Map<String, Value>,
    revisions: bool,
    docs: std::collections::HashMap<String, Value>,
}

impl std::fmt::Debug for RowEvidence<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RowEvidence")
            .field("revisions", &self.revisions)
            .field("docs", &self.docs.len())
            .finish_non_exhaustive()
    }
}

impl<'a> RowEvidence<'a> {
    #[must_use]
    pub fn new(store: &'a dyn Store, ws: &'a Workspace) -> Self {
        let man = std::fs::read_to_string(ws.corpus_dir.join("manifest.json"))
            .ok()
            .and_then(|t| tks_core::json::parse_str(&t).ok())
            .and_then(|v: Value| v.as_object().cloned())
            .unwrap_or_default();
        let revisions = store.has_table("documents").unwrap_or(false);
        RowEvidence {
            store,
            ws,
            man,
            revisions,
            docs: std::collections::HashMap::new(),
        }
    }

    fn doc(&mut self, d: &str) -> Value {
        if let Some(v) = self.docs.get(d) {
            return v.clone();
        }
        let rev = if self.revisions {
            self.store
                .query(
                    "SELECT current_revision FROM documents WHERE doc_id=?",
                    &[json!(d)],
                )
                .ok()
                .and_then(|r| r.into_iter().next())
                .and_then(|r| r.get("current_revision").cloned())
                .unwrap_or(Value::Null)
        } else {
            Value::Null
        };
        let sha = self
            .man
            .get(d)
            .and_then(|m| m.get("file"))
            .and_then(Value::as_str)
            .and_then(|f| std::fs::read(self.ws.corpus_dir.join("docs").join(f)).ok())
            .map_or(Value::Null, |b| {
                json!(tks_store::sha256_hex(&b).chars().take(16).collect::<String>())
            });
        let v = json!([d, rev, sha]);
        self.docs.insert(d.to_string(), v.clone());
        v
    }

    /// The evidence of `row`; `canonical`: the row it is a copy of (a duplicate hide), whose document is read too.
    pub fn of(&mut self, row: &tks_store::Row, canonical: Option<&str>) -> Value {
        let d = doc_key(row_str(row, "source_doc").unwrap_or(""));
        let mut texts = vec![self.doc(&d)];
        if let Some(c) = canonical.filter(|c| !c.is_empty()) {
            let cd = self
                .store
                .query("SELECT source_doc FROM commitments WHERE rec_id=?", &[json!(c)])
                .ok()
                .and_then(|r| r.into_iter().next())
                .and_then(|r| row_str(&r, "source_doc").map(doc_key));
            if let Some(cd) = cd.filter(|cd| *cd != d) {
                texts.push(self.doc(&cd));
            }
        }
        let col = |k: &str| row.get(k).cloned().unwrap_or(Value::Null);
        json!({"texts": texts, "row": {"kind": col("kind"), "text": col("text"), "quote": col("quote"),
                                       "source_doc": col("source_doc")}})
    }
}

/// D43: the hide marks a correction adds (those `set` has and `old` had not).
fn hide_marks(set: &Value, old: &Value) -> Vec<String> {
    let split = |v: &Value| -> Vec<String> {
        v.as_str()
            .unwrap_or("")
            .split(',')
            .map(str::trim)
            .filter(|f| !f.is_empty())
            .map(str::to_string)
            .collect()
    };
    let o = split(old);
    split(set)
        .into_iter()
        .filter(|f| HIDE_MARKS.contains(&f.as_str()) && !o.contains(f))
        .collect()
}

/// The flags `now` with `add` added (in order) and `drop` removed; NULL when none is left.
fn with_marks(now: &Value, add: &[String], drop: &[String]) -> Value {
    let mut out: Vec<String> = now
        .as_str()
        .unwrap_or("")
        .split(',')
        .map(str::trim)
        .filter(|f| !f.is_empty() && !drop.iter().any(|d| d == f))
        .map(str::to_string)
        .collect();
    for f in add {
        if !out.contains(f) {
            out.push(f.clone());
        }
    }
    if out.is_empty() {
        Value::Null
    } else {
        json!(out.join(","))
    }
}

/// Write each `(rec_id, {column: value})` of `todo` in one transaction ([`FIX_COLUMNS`] only).
fn write_fix_rows(store: &dyn Store, todo: &[(String, serde_json::Map<String, Value>)]) -> Result<()> {
    if todo.is_empty() {
        return Ok(());
    }
    in_transaction(store, || {
        for (rid, vals) in todo {
            let cols: Vec<&str> = FIX_COLUMNS
                .iter()
                .copied()
                .filter(|c| vals.contains_key(*c))
                .collect();
            if cols.is_empty() {
                continue;
            }
            let mut params: Vec<Value> = cols.iter().map(|c| vals[*c].clone()).collect();
            params.push(json!(rid));
            let sets: Vec<String> = cols.iter().map(|c| format!("{c}=?")).collect();
            store.execute(
                &format!("UPDATE commitments SET {} WHERE rec_id=?", sets.join(", ")),
                &params,
            )?;
        }
        Ok(())
    })
}

/// The commitment columns a correction sets, in the order an update writes them.
const FIX_COLUMNS: [&str; 13] = [
    "owner_surface",
    "owner_entity_id",
    "due",
    "due_raw",
    "due_basis",
    "due_confidence",
    "due_end",
    "status",
    "stated_by",
    "stated_at",
    "flags",
    "kind",
    "text",
];

/// `commitment_fix.reapply(store, ws)`: after `commitments apply`, every stored correction whose row still holds the values it
/// replaced (or already the values it sets, DP-4) is applied again; a row that changed since is left alone and counted. ->
/// `(reapplied, changed, missing)`.
///
/// D43: `commitments apply` derives a row's flags again, which drops a fix's hide (`duplicate`, `template,noise`, `stale`). The
/// hide is a decision on the row's evidence, not on the other columns of the correction: while the row's evidence is the one the
/// correction was applied on ([`APPLIED_ON`]; an entry without it counts as unchanged), the hide is put back even when another
/// column moved (a reconcile wrote another writer or day). When the evidence changed (an edited document, a new revision, the
/// canonical's document for a copy, a re-extracted row), the correction is not applied again and its hide is taken off the row, so
/// the next fix plan weighs the row again (as a person's undo mark in D58).
pub fn reapply_corrections(store: &dyn Store, ws: &Workspace) -> Result<(usize, usize, usize)> {
    let corpus_out = ws.corpus_out();
    let side = std::fs::read_to_string(corpus_out.join("commitment_fixes.json"))
        .ok()
        .and_then(|t| tks_core::json::parse_str(&t).ok());
    let Some(corr) = side
        .as_ref()
        .and_then(|s| s.get("corrections"))
        .and_then(Value::as_object)
        .filter(|c| !c.is_empty())
    else {
        return Ok((0, 0, 0));
    };
    let rows: BTreeMap<String, tks_store::Row> = store
        .query("SELECT * FROM commitments ORDER BY rec_id", &[])?
        .into_iter()
        .map(|r| (row_str(&r, "rec_id").unwrap_or("").to_string(), r))
        .collect_btree();
    let mut ev = RowEvidence::new(store, ws);
    let mut todo: Vec<(String, serde_json::Map<String, Value>)> = Vec::new();
    let (mut changed, mut missing) = (0usize, 0usize);
    for (rid, e) in corr {
        let Some(r) = rows.get(rid) else {
            missing += 1;
            continue;
        };
        let get = |k: &str| r.get(k).cloned().unwrap_or(Value::Null);
        let set = e
            .get("set")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        let old = e
            .get("old")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        let hides = hide_marks(
            set.get("flags").unwrap_or(&Value::Null),
            old.get("flags").unwrap_or(&Value::Null),
        );
        // D43: the evidence moved under the correction: not applied again, and its hide comes off so the plan sees the row
        if let Some(then) = e.get(APPLIED_ON).filter(|v| !v.is_null()) {
            let canon = e.get("canonical").and_then(Value::as_str);
            if *then != ev.of(r, canon) {
                changed += 1;
                let now = get("flags");
                let want = with_marks(&now, &[], &hides);
                if want != now {
                    let mut vals = serde_json::Map::new();
                    vals.insert("flags".into(), want);
                    todo.push((rid.clone(), vals));
                }
                continue;
            }
        }
        // DP-4 (rederive-drift D4): a correction does not go stale through its own effect. A column that already holds the value
        // the correction sets is done (`apply` inserts or ignores, so a value a fix wrote stays while the flags are derived again);
        // a column still at `old` takes `set`; a column moved to a third value stops the correction (the row changed since). The
        // flags are marks, not one value: the correction's marks are added to and removed from the flags the row holds now.
        let mut vals = serde_json::Map::new();
        let mut moved = false;
        for (k, v) in &set {
            let now = get(k);
            if k == "flags" {
                let want = remark(&now, old.get(k).unwrap_or(&Value::Null), v);
                if want != now {
                    vals.insert(k.clone(), want);
                }
            } else if now != *v {
                if now == *old.get(k).unwrap_or(&Value::Null) {
                    vals.insert(k.clone(), v.clone());
                } else {
                    moved = true;
                }
            }
        }
        if moved {
            changed += 1;
            // D43: the hide stays on unchanged evidence whatever else moved
            let now = get("flags");
            let want = with_marks(&now, &hides, &[]);
            if want != now {
                let mut vals = serde_json::Map::new();
                vals.insert("flags".into(), want);
                todo.push((rid.clone(), vals));
            }
        } else if !vals.is_empty() {
            todo.push((rid.clone(), vals));
        }
    }
    write_fix_rows(store, &todo)?;
    Ok((todo.len(), changed, missing))
}

/// Counts of one `apply` run.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ApplySummary {
    pub kept: usize,
    pub errors: usize,
    pub entities_dropped: usize,
    pub owners_unverified: usize,
    /// dropped entity entries by reason
    pub dropped_by_reason: BTreeMap<&'static str, usize>,
    /// the counters of the run (`stats` of the reference)
    pub stats: DocStats,
    /// `owner_infer.coverage_db` of the table after the run (action rows)
    pub coverage: OwnerCoverage,
    /// rows of the table with a writer (`stated_by.count_db`)
    pub stated: usize,
    /// `commitment_fix.reapply`: corrections applied again, and rows left because they changed since
    pub reapplied: usize,
    pub reapply_changed: usize,
}

/// `owner_infer.coverage_db`: how the owners of the action records stand (explicit, inferred from the author, `TBD`, absent).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct OwnerCoverage {
    pub action_records: usize,
    pub explicit: usize,
    pub inferred_author: usize,
    pub tbd: usize,
    pub absent: usize,
}

impl OwnerCoverage {
    /// `owner_infer.coverage_line`
    #[must_use]
    pub fn line(&self) -> String {
        let n = self.action_records;
        let pct = |k: usize| {
            if n == 0 {
                "-".to_string()
            } else {
                #[allow(clippy::cast_precision_loss)] // small counts
                let p = 100.0 * k as f64 / n as f64;
                format!("{p:.0}%")
            }
        };
        format!(
            "owner coverage (action records only, {n}): explicit {} ({}), inferred_author {} ({}), tbd {} ({}), absent {} ({})",
            self.explicit,
            pct(self.explicit),
            self.inferred_author,
            pct(self.inferred_author),
            self.tbd,
            pct(self.tbd),
            self.absent,
            pct(self.absent)
        )
    }
}

/// `owner_infer.coverage_db(store, docs)`: `docs` (document ids) limits the counts to the records of those documents (what
/// `commitments apply` prints is the coverage of the documents it applied, row 47, D90); `None` is the whole table.
pub fn coverage_db(store: &dyn Store, docs: Option<&[String]>) -> Result<OwnerCoverage> {
    let mut out = OwnerCoverage::default();
    for r in store.query(
        "SELECT owner_surface, flags, source_doc FROM commitments WHERE kind IN ('action') ORDER BY rec_id",
        &[],
    )? {
        if docs.is_some_and(|d| !d.iter().any(|x| Some(x.as_str()) == row_str(&r, "source_doc"))) {
            continue;
        }
        let flags = row_str(&r, "flags").unwrap_or_default();
        let has = |f: &str| flags.split(',').any(|x| x == f);
        out.action_records += 1;
        if row_str(&r, "owner_surface").is_some_and(|s| !s.is_empty()) {
            if has(INFER_FLAG) {
                out.inferred_author += 1;
            } else {
                out.explicit += 1;
            }
        } else if has(INFER_TBD_FLAG) {
            out.tbd += 1;
        } else {
            out.absent += 1;
        }
    }
    Ok(out)
}

/// `stated_by.count_db(store, docs)["stated"]`: rows of the `commitments` table with a writer (limited to `docs` when given).
pub fn stated_count(store: &dyn Store, docs: Option<&[String]>) -> Result<usize> {
    if !store.has_table("commitments")? || !store.has_column("commitments", "stated_by")? {
        return Ok(0);
    }
    Ok(store
        .query(
            "SELECT rec_id, stated_by, source_doc FROM commitments ORDER BY rec_id",
            &[],
        )?
        .iter()
        .filter(|r| docs.is_none_or(|d| d.iter().any(|x| Some(x.as_str()) == row_str(r, "source_doc"))))
        .filter(|r| row_str(r, "stated_by").is_some_and(|s| !s.is_empty()))
        .count())
}

impl ApplySummary {
    /// The printed output of `commitments apply`: the summary line and, when entries were dropped, the reasons.
    #[must_use]
    pub fn line(&self) -> String {
        let mut out = format!(
            "ingested {} records; {} validation errors -> c_errors.json; entities_dropped={}; owners_unverified={}",
            self.kept, self.errors, self.entities_dropped, self.owners_unverified
        );
        if !self.dropped_by_reason.is_empty() {
            let parts: Vec<String> = self
                .dropped_by_reason
                .iter()
                .map(|(k, n)| format!("{k}={n}"))
                .collect();
            out.push_str("\nentities dropped by reason: ");
            out.push_str(&parts.join(", "));
        }
        out.push('\n');
        out.push_str(&self.coverage.line());
        if self.stated > 0 {
            // only when some record has a writer: old runs print the old output
            let _ = write!(out, "\nstated_by set on {} record(s)", self.stated);
        }
        if self.reapplied > 0 || self.reapply_changed > 0 {
            let _ = write!(
                out,
                "\ncommitment corrections: {} re-applied, {} left (the row changed since)",
                self.reapplied, self.reapply_changed
            );
        }
        out
    }
}

/// `commitments apply`: `out/<corpus>/c_responses/batch-*.json`, every document of the manifest.
pub fn apply(ws: &Workspace, store: &dyn Store) -> Result<ApplySummary> {
    apply_selected(ws, store, None, true)
}

/// `commitments.cmd_apply(doc_ids, auto)`: only the documents in `doc_ids` (all when `None`); `auto` runs the flagged
/// auto-promotion afterwards. The stored commitment corrections are re-applied (a rebuild reproduces the corrected rows).
pub fn apply_selected(
    ws: &Workspace,
    store: &dyn Store,
    doc_ids: Option<&[String]>,
    auto: bool,
) -> Result<ApplySummary> {
    store.ensure_commitments()?;
    let dir = ws.corpus_out().join("c_responses");
    let mut data = serde_json::Map::new();
    let mut errors: Vec<Value> = Vec::new();
    for bf in batch_files(&dir) {
        let name = bf
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        match crate::extract::read_loads(&bf) {
            Ok(Value::Object(m)) => data.extend(m),
            Ok(other) => errors.push(json!({
                "doc": name, "index": null, "code": "BAD_TYPE",
                "error": format!(
                    "bad type: the batch file must be an object of document id -> answer, got {}",
                    crate::extract::json_type(&other)
                ),
            })),
            Err(msg) => errors.push(json!({"doc": name, "error": format!("unparseable: {msg}")})),
        }
    }
    let mut out = ApplySummary::default();
    let mut stats = DocStats::default();
    let mut applied_docs: Vec<String> = Vec::new();
    for (doc_id, meta) in load_manifest(ws)? {
        if doc_ids.is_some_and(|o| !o.contains(&doc_id)) {
            continue;
        }
        let Some(obj) = data.get(&doc_id) else {
            errors.push(json!({"doc": doc_id, "error": "missing response"}));
            continue;
        };
        applied_docs.push(doc_id.clone());
        let text = doc_text(ws, &meta)?;
        // one group per revision of a revised document (a document with one revision gives exactly this one call)
        for (m_, t_, o_) in crate::revisions::split_for_apply(
            store,
            ws,
            &doc_id,
            &meta,
            &text,
            obj,
            &["records", "entities"],
        )? {
            let (k, nd) = apply_doc(
                store,
                ws,
                DocInput {
                    id: &doc_id,
                    meta: &m_,
                    text: &t_,
                },
                &o_,
                &mut errors,
                &mut stats,
            )?;
            out.kept += k;
            out.entities_dropped += nd;
        }
        if meta
            .get("revision")
            .and_then(Value::as_i64)
            .is_some_and(|r| r >= 2)
        {
            in_transaction(store, || {
                crate::revisions::refresh_withdrawn(store, &doc_id, ws).map(|_| ())
            })?;
        }
    }
    out.errors = errors.len();
    out.owners_unverified = stats.owners_unverified;
    out.dropped_by_reason = stats.dropped_by_reason.clone();
    out.coverage = coverage_db(store, Some(&applied_docs))?;
    out.stated = stated_count(store, Some(&applied_docs))?;
    out.stats = stats;
    write_json(&ws.corpus_out().join("c_errors.json"), &Value::Array(errors))?;
    let (re, ch, _missing) = reapply_corrections(store, ws)?;
    out.reapplied = re;
    out.reapply_changed = ch;
    if auto {
        crate::after_ingest(store, ws, doc_ids)?;
    }
    Ok(out)
}

/// `commitments.OWNER_MODES`: how a record's owner is compared with the gold owner.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OwnerMode {
    /// the record's owner equals the gold owner (text, case-insensitive, or the same registry entity): the historical rule
    Strict,
    /// the record's owner OR its `stated_by` matches, with the surface match key of `tks_owner_rule::surface` (D63, D64)
    AuthorOk,
}

/// `commitments.DUE_MODES`: how a record's due is compared with the gold due.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DueMode {
    /// the record's `due` equals the gold due
    Strict,
    /// also when the gold due equals the record's `stated_at` (the labelers date many items with the statement date)
    StatedOk,
}

impl OwnerMode {
    /// Parse `strict` | `author_ok`.
    pub fn parse(s: &str) -> Result<Self> {
        match s {
            "strict" => Ok(Self::Strict),
            "author_ok" => Ok(Self::AuthorOk),
            _ => Err(Error::new(
                ErrorCode::InvalidRequest,
                "owner_mode must be one of ['strict', 'author_ok']",
            )),
        }
    }
}

impl DueMode {
    /// Parse `strict` | `stated_ok`.
    pub fn parse(s: &str) -> Result<Self> {
        match s {
            "strict" => Ok(Self::Strict),
            "stated_ok" => Ok(Self::StatedOk),
            _ => Err(Error::new(
                ErrorCode::InvalidRequest,
                "due_mode must be one of ['strict', 'stated_ok']",
            )),
        }
    }
}

/// `commitments.owner_hit`: does a record endpoint (`surface`, `entity_id`) match the gold owner? Strict: the surface equals the gold
/// text ignoring case, or both resolve to the same registry entity. `loose` adds the match key of `tks_owner_rule::surface`: `Last,
/// First` == `First Last`, a `team` / `group` / `org` word is ignored, one middle name or initial (a LOOKUP key, never a merge).
pub fn owner_hit(
    store: &dyn Store,
    gold_owner: &str,
    surface: Option<&str>,
    entity_id: Option<&str>,
    loose: bool,
) -> Result<bool> {
    let go = gold_owner.trim_matches(tks_textnorm::is_py_space).to_lowercase();
    let gid = store.resolve_entity(gold_owner)?.filter(|g| !g.is_empty());
    let surf = surface.unwrap_or_default();
    if go == surf.to_lowercase()
        || gid
            .as_deref()
            .is_some_and(|g| entity_id.is_some_and(|e| !e.is_empty() && e == g))
    {
        return Ok(true);
    }
    if !loose || surf.is_empty() {
        return Ok(false);
    }
    if tks_owner_rule::surface::same_surface(gold_owner, surf) {
        return Ok(true);
    }
    let sid = store.resolve_entity(surf)?.filter(|s| !s.is_empty());
    Ok(matches!((&gid, &sid), (Some(a), Some(b)) if a == b))
}

/// `cmd_eval` with the historical comparison (`strict` / `strict`).
pub fn eval(store: &dyn Store, gold: &Value) -> Result<Vec<String>> {
    eval_modes(store, gold, OwnerMode::Strict, DueMode::Strict)
}

/// `cmd_eval`: the recall of hand-labelled records. Returns the printed lines: `HIT ...` / `MISS ...` per gold row, then (when some
/// record has a `stated_by`) `owner modes: ...` and, when some gold row has a `due`, `due modes: ...`, then the `recall` line of the
/// selected modes.
pub fn eval_modes(
    store: &dyn Store,
    gold: &Value,
    owner_mode: OwnerMode,
    due_mode: DueMode,
) -> Result<Vec<String>> {
    store.ensure_commitments()?;
    let gold = gold
        .as_array()
        .ok_or_else(|| Error::new(ErrorCode::InvalidRequest, "gold is not a list"))?;
    // counts[owner][due]: (strict, author_ok) x (strict, stated_ok)
    let mut counts = [[0_usize; 2]; 2];
    let stated_rows = stated_count(store, None)?;
    let mut lines = Vec::new();
    for g in gold {
        let doc = g
            .get("doc")
            .and_then(Value::as_str)
            .ok_or_else(|| Error::new(ErrorCode::InvalidRequest, "gold entry has no doc"))?;
        let mut ok = [[false; 2]; 2];
        for r in store.commitments_of_doc(doc)? {
            let blob = format!(
                "{} {}",
                row_str(&r, "text").unwrap_or_default(),
                row_str(&r, "quote").unwrap_or_default()
            )
            .to_lowercase();
            if let Some(k) = g.get("kind").filter(|k| truthy(k))
                && r.get("kind") != Some(k)
            {
                continue;
            }
            let must: Vec<&Value> = g
                .get("must")
                .and_then(Value::as_array)
                .map(|a| a.iter().collect())
                .unwrap_or_default();
            if !must.iter().all(|k| blob.contains(&py_str(k).to_lowercase())) {
                continue;
            }
            let gold_due = g.get("due").filter(|d| truthy(d));
            let due_ok = [
                gold_due.is_none_or(|d| r.get("due") == Some(d)),
                gold_due.is_none_or(|d| r.get("due") == Some(d) || r.get("stated_at") == Some(d)),
            ];
            let own = match g.get("owner").filter(|o| truthy(o)).and_then(Value::as_str) {
                Some(owner) => {
                    let (surf, eid) = (row_str(&r, "owner_surface"), row_str(&r, "owner_entity_id"));
                    [
                        owner_hit(store, owner, surf, eid, false)?,
                        owner_hit(store, owner, surf, eid, true)?
                            || owner_hit(store, owner, row_str(&r, "stated_by"), None, true)?,
                    ]
                }
                None => [true, true],
            };
            for (o, owner_ok) in own.iter().enumerate() {
                for (d, due_ok) in due_ok.iter().enumerate() {
                    if *owner_ok && *due_ok {
                        ok[o][d] = true;
                    }
                }
            }
        }
        for o in 0..2 {
            for d in 0..2 {
                counts[o][d] += usize::from(ok[o][d]);
            }
        }
        let (so, sd) = (owner_mode as usize, due_mode as usize);
        lines.push(format!(
            "{}{} {} {}",
            if ok[so][sd] { "HIT  " } else { "MISS " },
            doc,
            g.get("kind").map_or_else(|| "*".to_string(), py_str),
            g.get("must").map_or_else(|| "None".to_string(), py_repr)
        ));
    }
    let n = gold.len();
    if stated_rows > 0 {
        lines.push(format!(
            "owner modes: strict {}/{n}, author_ok {}/{n} (stated_by on {stated_rows} record(s))",
            counts[0][0], counts[1][0]
        ));
        if gold.iter().any(|g| g.get("due").is_some_and(truthy)) {
            lines.push(format!(
                "due modes: strict {}/{n}, stated_ok {}/{n}",
                counts[0][0], counts[0][1]
            ));
        }
    }
    lines.push(format!(
        "recall {}/{n}",
        counts[owner_mode as usize][due_mode as usize]
    ));
    Ok(lines)
}

/// One staged surface with its documents and best candidate entity.
#[derive(Debug, Clone)]
pub struct StagedRow {
    pub surface: String,
    pub docs: usize,
    pub type_guess: Option<String>,
    pub suggestion: Option<Proposal>,
    pub quote: Option<String>,
}

/// Staged surfaces with doc counts, the best candidate entity and clusters of variants of the same new concept (sorted by document
/// count, then surface; `limit` rows).
pub fn staged_with_suggestions(
    store: &dyn Store,
    min_docs: usize,
    limit: usize,
    include_generic: bool,
) -> Result<(Vec<StagedRow>, Vec<Cluster>)> {
    struct Seen {
        docs: BTreeSet<String>,
        type_guess: Option<String>,
        quote: Option<String>,
    }
    let mut items: BTreeMap<String, Seen> = BTreeMap::new();
    for r in store.staged_entities()? {
        let surface = row_str(&r, "surface").unwrap_or_default();
        if !include_generic && is_generic(surface) {
            continue;
        }
        let it = items.entry(surface.to_string()).or_insert_with(|| Seen {
            docs: BTreeSet::new(),
            type_guess: None,
            quote: row_str(&r, "quote").map(str::to_string),
        });
        it.docs.insert(row_str(&r, "doc").unwrap_or_default().to_string());
        if let Some(tg) = row_str(&r, "type_guess").filter(|t| !t.is_empty() && *t != "unknown") {
            it.type_guess = Some(tg.to_string());
        }
    }
    let reg = matcher_registry(store)?;
    let idx = Index::new(&reg);
    let mut rows: Vec<StagedRow> = items
        .iter()
        .filter(|(_, it)| it.docs.len() >= min_docs)
        .map(|(s, it)| StagedRow {
            surface: s.clone(),
            docs: it.docs.len(),
            type_guess: it.type_guess.clone(),
            suggestion: best_suggestion(s, &idx, it.type_guess.as_deref()),
            quote: it.quote.clone(),
        })
        .collect();
    rows.sort_by_dyn(|a, b| b.docs.cmp(&a.docs).then_with(|| a.surface.cmp(&b.surface)));
    rows.truncate(limit);
    let cl_items: BTreeMap<String, Item> = items
        .into_iter()
        .map(|(s, it)| {
            (
                s,
                Item {
                    docs: Docs::Set(it.docs),
                    type_guess: it.type_guess,
                },
            )
        })
        .collect_btree();
    let clusters = cluster_surfaces(&cl_items, Some(&reg), LIKELY)
        .into_iter()
        .filter(|c| c.members.len() > 1)
        .collect();
    Ok((rows, clusters))
}

/// One owner or subject bound by [`rebind`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Bound {
    pub rec: String,
    pub side: &'static str,
    pub entity: String,
}

/// Bind owner and subject surfaces that now resolve in the glossary (what a re-run of `commitments apply` would see). Only ever
/// fills a NULL entity id.
pub fn rebind(store: &dyn Store) -> Result<Vec<Bound>> {
    if !store.has_table("commitments")? {
        return Ok(Vec::new());
    }
    let mut done = Vec::new();
    in_transaction(store, || {
        for side in ["owner", "subject"] {
            for (rec, surface) in store.unbound_commitments(side)? {
                if let Some(eid) = store.resolve_entity(&surface)? {
                    store.bind_commitment(&rec, side, &eid)?;
                    done.push(Bound {
                        rec,
                        side: if side == "owner" { "owner" } else { "subject" },
                        entity: eid,
                    });
                }
            }
        }
        Ok(())
    })?;
    Ok(done)
}

// ------------------------------------------------------------------------------------------------- the `commitments` command line

/// `entity_lines(store)`: the known entities with their aliases (an alias equal to the name or the id after `match_key` is left out).
pub fn entity_lines(store: &dyn Store) -> Result<String> {
    let mut alias_map: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for a in store.query(
        "SELECT entity_id, alias FROM entity_aliases ORDER BY entity_id, alias",
        &[],
    )? {
        alias_map
            .entry(row_str(&a, "entity_id").unwrap_or("").to_string())
            .or_default()
            .push(row_str(&a, "alias").unwrap_or("").to_string());
    }
    let mut out = Vec::new();
    for e in store.query(
        "SELECT entity_id, type_id, name FROM entities ORDER BY type_id, entity_id",
        &[],
    )? {
        let (eid, ty, name) = (
            row_str(&e, "entity_id").unwrap_or(""),
            row_str(&e, "type_id").unwrap_or(""),
            row_str(&e, "name").unwrap_or(""),
        );
        let (kn, ki) = (tks_textnorm::match_key(name), tks_textnorm::match_key(eid));
        let al: Vec<&String> = alias_map
            .get(eid)
            .into_iter()
            .flatten()
            .filter(|x| {
                let k = tks_textnorm::match_key(x);
                k != kn && k != ki
            })
            .collect();
        let mut line = format!("  - {eid} ({ty}) \u{2014} {name}");
        if !al.is_empty() {
            line.push_str(" | aliases: ");
            line.push_str(
                &al.iter()
                    .take(8)
                    .map(|s| s.as_str())
                    .collect::<Vec<_>>()
                    .join("; "),
            );
        }
        out.push(line);
    }
    Ok(out.join("\n"))
}

const PROMPT_HEAD: &str = include_str!("commitments_prompt.txt");

/// `build_prompt(docs, store)` of `tks/commitments.py`: the batch prompt of the commitments extractor (`docs`: id, manifest entry, text).
pub fn build_prompt(docs: &[(String, Value, String)], store: &dyn Store) -> Result<String> {
    let head = PROMPT_HEAD.replace("\u{0}YR\u{0}", &tks_dates::prompt_year_rules("due_raw", "due"));
    let secs: Vec<String> = docs
        .iter()
        .map(|(d, m, t)| {
            format!(
                "### Document id: {d}  (type={}, date={})\n\"\"\"{t}\"\"\"",
                py_str(&m["type"]),
                py_str(&m["date"])
            )
        })
        .collect();
    Ok(format!(
        "{head}\n## Known entities\n{}\n\n## Documents (the date in each header is that document's observed date)\n{}\n",
        entity_lines(store)?,
        secs.join("\n\n")
    ))
}

/// `cmd_prompts(batch)`: `c_prompts/batch-NN.txt`, `batch` documents each, sorted by id -> the printed lines.
pub fn prompts(ws: &Workspace, store: &dyn Store, batch: usize) -> Result<Vec<String>> {
    let items: Vec<(String, Value)> = load_manifest(ws)?.into_iter().collect();
    let dir = ws.corpus_out().join("c_prompts");
    std::fs::create_dir_all(&dir).map_err(|e| Error::new(ErrorCode::Internal, e.to_string()))?;
    let mut out = Vec::new();
    for (n, chunk) in items.chunks(batch.max(1)).enumerate() {
        let mut docs = Vec::new();
        for (k, m) in chunk {
            docs.push((k.clone(), m.clone(), doc_text(ws, m)?));
        }
        let p = dir.join(format!("batch-{:02}.txt", n + 1));
        std::fs::write(&p, build_prompt(&docs, store)?)
            .map_err(|e| Error::new(ErrorCode::Internal, e.to_string()))?;
        out.push(format!("wrote {} ({} docs)", p.display(), docs.len()));
    }
    Ok(out)
}

fn count(store: &dyn Store, sql: &str) -> Result<Value> {
    Ok(store
        .query(sql, &[])?
        .first()
        .and_then(|r| r.get("n").cloned())
        .unwrap_or(Value::Null))
}

/// `cmd_report(show_all)` -> the printed lines.
pub fn report(store: &dyn Store, show_all: bool) -> Result<Vec<String>> {
    store.ensure_commitments()?;
    let mut lines = Vec::new();
    let mut by_kind = serde_json::Map::new();
    for r in store.query(
        "SELECT kind, COUNT(*) n FROM commitments GROUP BY kind ORDER BY kind",
        &[],
    )? {
        by_kind.insert(
            row_str(&r, "kind").unwrap_or("").to_string(),
            r.get("n").cloned().unwrap_or(Value::Null),
        );
    }
    lines.push(format!("by kind: {}", py_repr(&Value::Object(by_kind))));
    let o = store.query(
        "SELECT SUM(owner_entity_id IS NOT NULL) resolved, SUM(owner_surface IS NOT NULL AND owner_entity_id IS NULL) unresolved, \
         SUM(owner_surface IS NULL) none FROM commitments",
        &[],
    )?;
    let mut owners = serde_json::Map::new();
    for k in ["resolved", "unresolved", "none"] {
        owners.insert(
            k.into(),
            o.first().and_then(|r| r.get(k).cloned()).unwrap_or(Value::Null),
        );
    }
    lines.push(format!("owners: {}", py_repr(&Value::Object(owners))));
    lines.push(format!(
        "with due date: {}",
        py_str(&count(
            store,
            "SELECT COUNT(*) n FROM commitments WHERE due IS NOT NULL"
        )?)
    ));
    lines.push(
        "\nstaged surfaces seen in >=2 docs (promotion candidates; suggestions never auto-bind):".into(),
    );
    let (rows, clusters) = staged_with_suggestions(store, 2, 25, show_all)?;
    for r in &rows {
        let hint = r.suggestion.as_ref().map_or(String::new(), |sg| {
            format!(
                "  -> {} ({} {}: {})",
                sg.entity_id,
                tks_core::numeric::fmt(sg.score, 2).unwrap_or_default(),
                sg.band,
                sg.reasons.iter().take(2).cloned().collect::<Vec<_>>().join("; ")
            )
        });
        lines.push(format!("  {}x {}{hint}", r.docs, r.surface));
    }
    if !clusters.is_empty() {
        lines.push("\nsurface variants that look like one new concept:".into());
        for c in clusters.iter().take(15) {
            let names: Vec<&str> = c.members.iter().map(|m| m.surface.as_str()).collect();
            lines.push(format!("  {} doc(s): {}", c.doc_count, names.join(" | ")));
        }
    }
    let low = count(
        store,
        "SELECT COUNT(*) n FROM commitments WHERE due_confidence='low'",
    )?;
    if truthy(&low) {
        lines.push(format!(
            "\n{} commitment(s) have a LOW-confidence resolved due date (check due_basis)",
            py_str(&low)
        ));
    }
    lines.push("\nopen actions with a due date (soonest first):".into());
    for r in store.query(
        "SELECT due, COALESCE(owner_entity_id, owner_surface, '?') o, text, source_doc FROM commitments \
         WHERE kind='action' AND status IN ('open','planned','blocked') AND due IS NOT NULL ORDER BY due, rec_id LIMIT 15",
        &[],
    )? {
        let o = row_str(&r, "o").unwrap_or("");
        let pad = 14usize.saturating_sub(o.chars().count());
        let text: String = row_str(&r, "text").unwrap_or("").chars().take(100).collect();
        lines.push(format!(
            "  {}  {o}{} {text}  [{}]",
            py_str(r.get("due").unwrap_or(&Value::Null)),
            " ".repeat(pad),
            py_str(r.get("source_doc").unwrap_or(&Value::Null))
        ));
    }
    Ok(lines)
}

/// `cmd_check(path)`: validate a response file without ingesting -> the printed lines. The store is only read.
pub fn check(ws: &Workspace, store: &dyn Store, path: &std::path::Path) -> Result<Vec<String>> {
    let man = load_manifest(ws)?;
    let loaded = crate::extract::read_loads(path).map_err(|m| Error::new(ErrorCode::InvalidRequest, m))?;
    let mut lines = Vec::new();
    let Some(obj_map) = loaded.as_object() else {
        lines.push(format!(
            "bad type: the response file must be an object of document id -> answer, got {}",
            crate::extract::json_type(&loaded)
        ));
        return Ok(lines);
    };
    let reg = StoreRegistry::new(store);
    let (mut ok, mut bad, mut ent_dropped, mut unverified) = (0usize, 0usize, 0usize, 0usize);
    let mut cov = OwnerCoverage::default();
    let mut cache: BTreeMap<String, Option<Value>> = BTreeMap::new();
    for (doc_id, obj) in obj_map {
        let Some(meta) = man.get(doc_id) else {
            lines.push(format!("UNKNOWN DOC ID {doc_id}"));
            continue;
        };
        let dtext = doc_text(ws, meta)?;
        if !obj.is_object() {
            bad += 1;
            lines.push(format!(
                "{doc_id} bad type: the answer must be an object, got {}",
                crate::extract::json_type(obj)
            ));
            continue;
        }
        match validate_entities_why(obj.get("entities"), &dtext, &mut Vec::new()) {
            Ok((_, n)) => ent_dropped += n,
            Err(e) => {
                bad += 1;
                lines.push(format!("{doc_id} {}", e.message));
            }
        }
        let mut records: &[Value] = &[];
        match obj.get("records") {
            None | Some(Value::Null) => {}
            Some(Value::Array(a)) => records = a,
            Some(other) => {
                bad += 1;
                lines.push(format!(
                    "{doc_id} bad type: records must be a list, got {}",
                    crate::extract::json_type(other)
                ));
            }
        }
        for (i, rec) in records.iter().enumerate() {
            let (scope, header) = scope_of(rec, doc_id, &dtext, &mut cache, ws);
            let res = validate_record(rec, &dtext, meta, &reg, scope.as_deref(), &header);
            reg.check()?;
            match res {
                Ok(r) => {
                    ok += 1;
                    unverified += usize::from(r.owner_unverified);
                    if r.kind == "action" {
                        cov.action_records += 1;
                        let owner = r
                            .owner_surface
                            .as_deref()
                            .map(|s| s.trim_matches(tks_textnorm::is_py_space))
                            .filter(|s| !s.is_empty());
                        match owner {
                            Some(o) if !tks_owner_rule::is_placeholder(o) => {
                                if r.owner_inferred_author {
                                    cov.inferred_author += 1;
                                } else {
                                    cov.explicit += 1;
                                }
                            }
                            o if r.owner_tbd || o.is_some_and(tks_owner_rule::is_placeholder) => cov.tbd += 1,
                            _ => cov.absent += 1,
                        }
                    }
                }
                Err(Rejection::Rejected(m) | Rejection::BadType(m)) => {
                    bad += 1;
                    lines.push(format!("{doc_id}[{i}] {m}"));
                }
                Err(Rejection::Fault(f)) => return Err(fault(&f)),
            }
        }
    }
    lines.push(format!(
        "valid={ok} invalid={bad} entities_dropped={ent_dropped} owners_unverified={unverified}"
    ));
    lines.push(cov.line());
    Ok(lines)
}

/// The answers `commitments apply` reads (`c_responses/*.json`, later files win), by document id. Unreadable files are skipped: apply
/// reports them, a prune (redo-prune RP-1) then finds no answer for their documents and leaves their rows alone.
#[must_use]
pub fn current_answers(ws: &Workspace) -> serde_json::Map<String, Value> {
    let mut data = serde_json::Map::new();
    for bf in batch_files(&ws.corpus_out().join("c_responses")) {
        if let Ok(Value::Object(m)) = crate::extract::read_loads(&bf) {
            data.extend(m);
        }
    }
    data
}

/// What a document's current answer yields ([`answer_rec_ids`]).
#[derive(Debug, Clone, Default)]
pub struct AnswerIds {
    /// the row ids, exactly as [`apply_selected`] writes them
    pub ids: BTreeSet<String>,
    /// the quotes of those records, whitespace collapsed (the source sentences the answer still extracts)
    pub quotes: BTreeSet<String>,
    /// records the validator rejects
    pub rejected: usize,
    /// debt7-fix PR-1: each record as `(quote whitespace collapsed, kind, text, rec_id)`, in answer order (the prune pairs a stale row
    /// with one record of its sentence and kind)
    pub records: Vec<(String, String, String, String)>,
}

/// redo-prune RP-1 (D3): the row ids document `doc` yields from its current answer `obj`, exactly as [`apply_selected`] would write
/// them (every revision group of [`crate::revisions::split_for_apply`], each record through [`validate_record`]), their quotes, and the
/// count of records the validator rejects. Reads only.
pub fn answer_rec_ids(
    store: &dyn Store,
    ws: &Workspace,
    doc: DocInput<'_>,
    obj: &Value,
) -> Result<AnswerIds> {
    let mut out = AnswerIds::default();
    if !obj.is_object() {
        return Ok(out);
    }
    let reg = StoreRegistry::new(store);
    let mut cache: BTreeMap<String, Option<Value>> = BTreeMap::new();
    for (m_, t_, o_) in crate::revisions::split_for_apply(
        store,
        ws,
        doc.id,
        doc.meta,
        doc.text,
        obj,
        &["records", "entities"],
    )? {
        let Some(Value::Array(records)) = o_.get("records") else {
            continue;
        };
        for rec in records {
            let (scope, header) = scope_of(rec, doc.id, &t_, &mut cache, ws);
            let res = validate_record(rec, &t_, &m_, &reg, scope.as_deref(), &header);
            reg.check()?;
            match res {
                Ok(r) => {
                    let q = tks_textnorm::collapse_ws(&r.quote);
                    out.quotes.insert(q.clone());
                    out.records
                        .push((q, r.kind.clone(), r.text.clone(), r.rec_id.clone()));
                    out.ids.insert(r.rec_id);
                }
                Err(Rejection::Fault(f)) => return Err(fault(&f)),
                Err(_) => out.rejected += 1,
            }
        }
    }
    Ok(out)
}
