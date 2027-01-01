//! Extraction ingest (`tks/extract.py`): validate the stored model responses, route each fact to `facts` or `staged_facts`, open
//! one clarification per unresolved surface, refresh the suggestions. Nothing here calls a model: the saved response IS the
//! extraction.

use crate::registry::{StoreRegistry, matcher_registry};
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use tks_core::CollectBTree;
use tks_core::SortDyn;
use tks_core::pyval::truthy;
use tks_core::{Error, ErrorCode};
use tks_matcher::{Index, best_suggestion};
use tks_store::{Store, Suggestion, in_transaction, row_str};
use tks_textnorm::{is_py_space, match_key};
use tks_validate::Rejection;
use tks_validate::extract::{parse_response, validate_fact};
use tks_workspace::Workspace;

type Result<T> = std::result::Result<T, Error>;

fn bad(msg: impl Into<String>) -> Error {
    Error::new(ErrorCode::InvalidRequest, msg)
}

/// `Rejection::Fault` is a defect of the reference that raises something other than `ValidationError`: it aborts the run there
/// (one malformed field kills the document), so it aborts here with the neutral kind in the message.
fn fault(f: &tks_core::Fault) -> Error {
    Error::new(
        ErrorCode::Internal,
        format!("validator fault ({}): {}", f.kind.as_str(), f.message),
    )
}

/// Qualified replacement: a fact that supersedes `SLOT` and carries qualifiers supersedes the UNQUALIFIED slot that held its
/// object (a regional split of an owner), as the cross-slot edge `SLOT:<key>`.
pub fn rewrite_cross_slot(store: &dyn Store, fact: &mut Value) -> Result<()> {
    let quals = fact.get("qualifiers").is_some_and(truthy);
    let obj_entity = fact
        .get("object_entity_id")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    if fact.get("supersedes").and_then(Value::as_str) == Some("SLOT")
        && quals
        && let (Some(oe), Some(pred)) = (obj_entity, fact.get("predicate").and_then(Value::as_str))
        && let Some(sk) = store.unqualified_slot_of_object(pred, &oe)?
    {
        fact["supersedes"] = Value::String(format!("SLOT:{sk}"));
    }
    Ok(())
}

fn str_of<'a>(f: &'a Value, k: &str) -> &'a str {
    f.get(k).and_then(Value::as_str).unwrap_or_default()
}

fn with_doc_id(fact: &Value, doc_id: &str) -> Value {
    let mut f = fact.clone();
    if let Some(m) = f.as_object_mut() {
        m.insert("doc_id".into(), json!(doc_id));
    }
    f
}

/// Route a validated fact: resolved -> `facts` (+ legacy soft links), staged -> `staged_facts` plus one clarification per
/// unresolved surface. Sets `fact_id`, `claim_key`, `inserted`, `doc` on the fact.
pub fn store_fact(store: &dyn Store, fact: &mut Value, doc_id: &str) -> Result<()> {
    let (fid, ck) = tks_validate::extract::fact_key_ids(fact).map_err(|f| fault(&f))?;
    fact["fact_id"] = json!(fid);
    fact["claim_key"] = json!(ck);
    if fact.get("staged").is_some_and(truthy) {
        // the row's `doc_id` column is the manifest id (migration 5); `source_doc` stays the file name the fact id hashes
        let inserted = store.ingest_staged(&with_doc_id(fact, doc_id), &fid, &ck)?;
        fact["inserted"] = json!(inserted);
        let doc = str_of(fact, "source_doc").to_string();
        if fact.get("subject_entity_id").is_none_or(|v| !truthy(v)) {
            store.open_clarification(
                str_of(fact, "subject_surface"),
                &doc,
                "open",
                None,
                None,
                fact.get("subject_type_guess").and_then(Value::as_str),
            )?;
        }
        if fact.get("object_surface").is_some_and(truthy)
            && fact.get("object_entity_id").is_none_or(|v| !truthy(v))
        {
            store.open_clarification(
                str_of(fact, "object_surface"),
                &doc,
                "open",
                None,
                None,
                fact.get("object_type_guess").and_then(Value::as_str),
            )?;
        }
    } else {
        rewrite_cross_slot(store, fact)?;
        let inserted = store.ingest_fact(&with_doc_id(fact, doc_id))?;
        let mv = fact.get("matched_via").cloned().unwrap_or(Value::Null);
        let fuzzy = |k: &str| mv.get(k).and_then(Value::as_str) == Some("fuzzy");
        if inserted && (fuzzy("subject") || fuzzy("object")) {
            // `fact["matched_via"]["confidence"] or 0.0`: a bool is an int in the reference (True counts as 1.0)
            let conf = match mv.get("confidence") {
                Some(Value::Bool(b)) => f64::from(u8::from(*b)),
                Some(v) => v.as_f64().unwrap_or(0.0),
                None => 0.0,
            };
            let surface = str_of(fact, "fuzzy_surface").to_string();
            let target = fact
                .get("object_entity_id")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| str_of(fact, "object"))
                .to_string();
            store.add_soft_link(&fid, &surface, &target, conf, str_of(fact, "ingested_at"))?;
            if conf < 0.8 {
                store.open_clarification(
                    &surface,
                    doc_id,
                    "open",
                    Some(conf),
                    fact.get("object_entity_id").and_then(Value::as_str),
                    None,
                )?;
            }
        }
        fact["inserted"] = json!(inserted);
    }
    fact["doc"] = json!(doc_id);
    // provenance of a row created by revision >= 2 (INSERT OR IGNORE: an older row keeps its revision)
    let rev = fact
        .get("revision")
        .and_then(Value::as_i64)
        .filter(|r| *r != 0)
        .unwrap_or(1);
    if rev >= 2 {
        let kind = if fact.get("staged").is_some_and(truthy) {
            "staged"
        } else {
            "fact"
        };
        crate::revisions::tag_row(store, kind, &fid, doc_id, rev)?;
    }
    Ok(())
}

pub(crate) use tks_core::pyval::json_type;

/// One rejected item (or a whole list / answer when `index` is `None`): doc, index, reason, the candidate when there is one, and
/// the issue code `BAD_TYPE` when the rejection says the value has the wrong JSON type.
pub(crate) fn reject(
    errors: &mut Vec<Value>,
    doc_id: &str,
    index: Option<usize>,
    msg: &str,
    item: Option<&Value>,
) {
    reject_code(
        errors,
        doc_id,
        index,
        msg,
        msg.starts_with("bad type:").then_some("BAD_TYPE"),
        item,
    );
}

/// `_reject` with the issue code of the rejection (`Rejection::code`), not guessed from the message.
pub(crate) fn reject_code(
    errors: &mut Vec<Value>,
    doc_id: &str,
    index: Option<usize>,
    msg: &str,
    code: Option<&str>,
    item: Option<&Value>,
) {
    let mut e = json!({"doc": doc_id, "index": index, "error": msg});
    if let Some(c) = item {
        e["candidate"] = c.clone();
    }
    if let Some(c) = code {
        e["code"] = json!(c);
    }
    errors.push(e);
}

pub(crate) fn bad_type(what: &str, expected: &str, got: &Value) -> String {
    format!("bad type: {what} must be {expected}, got {}", json_type(got))
}

/// Validate and store one document's parsed response (what `apply` does per document): the candidates of `obj["facts"]` and the
/// notable surfaces of `obj["unresolved_mentions"]`. A rejected candidate is appended to `errors`; stored facts to `all_facts`.
pub fn apply_doc(
    store: &dyn Store,
    doc_id: &str,
    meta: &Value,
    text: &str,
    obj: &Value,
    errors: &mut Vec<Value>,
    all_facts: &mut Vec<Value>,
) -> Result<()> {
    let date = meta
        .get("date")
        .and_then(Value::as_str)
        .ok_or_else(|| bad("manifest entry has no date"))?;
    // a malformed answer never aborts the run: ONE error entry (index null) and the document contributes what is well formed
    if !obj.is_object() {
        reject(
            errors,
            doc_id,
            None,
            &bad_type("the answer", "an object", obj),
            None,
        );
        return Ok(());
    }
    let cands: Vec<Value> = match obj.get("facts") {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::Array(a)) => a.clone(),
        Some(other) => {
            reject(errors, doc_id, None, &bad_type("facts", "a list", other), None);
            Vec::new()
        }
    };
    let noise: BTreeSet<String> = store.ignore_surfaces_list()?.into_iter().collect();
    let raw_mentions: &[Value] = match obj.get("unresolved_mentions") {
        None | Some(Value::Null) => &[],
        Some(Value::Array(a)) => a,
        Some(other) => {
            reject(
                errors,
                doc_id,
                None,
                &bad_type("unresolved_mentions", "a list", other),
                None,
            );
            &[]
        }
    };
    let mentions: Vec<String> = raw_mentions
        .iter()
        .filter_map(Value::as_str)
        .filter(|m| {
            !m.trim_matches(is_py_space).is_empty() && !tks_textnorm::lone::has_lone(m) && !noise.contains(*m)
        })
        .map(str::to_string)
        .collect();
    in_transaction(store, || {
        if !mentions.is_empty() {
            store.add_unresolved(doc_id, &mentions, &format!("{date}T00:00:00Z"))?;
            for m in &mentions {
                store.open_clarification(m, doc_id, "open", None, None, None)?;
            }
        } else if obj.get("unresolved_mentions").is_some_and(Value::is_array)
            && store.has_table("unresolved_mentions")?
        {
            // D34 (WP07): an answer's `unresolved_mentions` is the document's whole set; an apply after a redo whose new answer lists
            // none clears the set the superseded answer left (an empty list was skipped before, so the old surfaces stayed)
            store.execute("DELETE FROM unresolved_mentions WHERE doc=?", &[json!(doc_id)])?;
        }
        let reg = StoreRegistry::new(store);
        for (i, cand) in cands.iter().enumerate() {
            let res = validate_fact(cand, text, meta, &reg);
            reg.check()?;
            match res {
                Ok(fact) => {
                    let mut fv = fact.to_value();
                    store_fact(store, &mut fv, doc_id)?;
                    all_facts.push(fv);
                }
                Err(Rejection::Rejected(msg)) => reject_code(errors, doc_id, Some(i), &msg, None, Some(cand)),
                Err(Rejection::BadType(msg)) => {
                    reject_code(errors, doc_id, Some(i), &msg, Some("BAD_TYPE"), Some(cand));
                }
                Err(Rejection::Fault(f)) => return Err(fault(&f)),
            }
        }
        Ok(())
    })
}

/// Recompute suggestion + document count for every open clarification that is not a fuzzy-confirm one.
fn doc_key_of(d: &str) -> String {
    d.strip_suffix(".md").unwrap_or(d).to_string()
}

pub fn refresh_suggestions(store: &dyn Store) -> Result<()> {
    let pending: Vec<_> = store
        .pending_clarifications()?
        .into_iter()
        .filter(|c| c.get("confidence").is_none_or(Value::is_null))
        .collect();
    if pending.is_empty() {
        return Ok(());
    }
    let idx = Index::new(&matcher_registry(store)?);
    let mut docs: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for r in store.staged_surface_rows("open")? {
        docs.entry(match_key(row_str(&r, "surface").unwrap_or_default()))
            .or_default()
            .insert(doc_key_of(row_str(&r, "doc").unwrap_or_default())); // `x` and `x.md` are one document
    }
    for r in store.query(
        "SELECT surface, doc FROM unresolved_mentions ORDER BY surface, doc",
        &[],
    )? {
        docs.entry(match_key(row_str(&r, "surface").unwrap_or_default()))
            .or_default()
            .insert(doc_key_of(row_str(&r, "doc").unwrap_or_default())); // `x` and `x.md` are one document
    }
    in_transaction(store, || {
        for c in &pending {
            let surface = row_str(c, "surface").unwrap_or_default();
            let n = docs
                .get(&match_key(surface))
                .filter(|d| !d.is_empty())
                .map_or(1, BTreeSet::len);
            let sg = best_suggestion(surface, &idx, row_str(c, "type_guess")).map(|p| Suggestion {
                entity_id: p.entity_id,
                score: p.score,
                reasons: p.reasons,
                band: p.band.to_string(),
            });
            // `_refresh`: a row is written only when its suggestion or count changed (`_suggestion_of(c) != _suggestion_key(sug, n)`)
            let want: (Value, Value, Value, Value, Value) = match &sg {
                Some(x) => (
                    json!(x.entity_id),
                    json!(x.score),
                    json!(tks_core::pyval::py_json_dumps(&json!(x.reasons))),
                    json!(x.band),
                    json!(n),
                ),
                None => (
                    Value::Null,
                    Value::Null,
                    Value::Null,
                    json!("new_concept"),
                    json!(n),
                ),
            };
            let col = |k: &str| c.get(k).cloned().unwrap_or(Value::Null);
            let have = if col("suggested_entity_id").is_null() {
                (
                    Value::Null,
                    Value::Null,
                    Value::Null,
                    col("suggestion_band"),
                    col("doc_count"),
                )
            } else {
                (
                    col("suggested_entity_id"),
                    col("suggestion_score"),
                    col("suggestion_reasons"),
                    col("suggestion_band"),
                    col("doc_count"),
                )
            };
            let num_eq = |a: &Value, b: &Value| match (a.as_f64(), b.as_f64()) {
                (Some(x), Some(y)) => x.to_bits() == y.to_bits(),
                _ => a == b,
            };
            let same = want.0 == have.0
                && num_eq(&want.1, &have.1)
                && want.2 == have.2
                && want.3 == have.3
                && num_eq(&want.4, &have.4);
            if !same {
                store.set_suggestion(surface, sg.as_ref(), n)?;
            }
        }
        Ok(())
    })
}

/// Counts of one `apply` run (what the reference prints).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ApplySummary {
    pub ingested: usize,
    pub staged: usize,
    pub type_conflicts: usize,
    pub flagged: usize,
    pub errors: usize,
}

impl ApplySummary {
    #[must_use]
    pub fn line(&self) -> String {
        format!(
            "ingested {} facts, staged {} open-world facts (type_conflicts={}, flagged={}); {} validation errors -> out/validation_errors.json",
            self.ingested, self.staged, self.type_conflicts, self.flagged, self.errors
        )
    }
}

/// The manifest of the corpus (`manifest.json`): doc id -> metadata, in doc id order.
pub fn load_manifest(ws: &Workspace) -> Result<BTreeMap<String, Value>> {
    let text = std::fs::read_to_string(ws.manifest_path())
        .map_err(|e| Error::new(ErrorCode::NotFound, format!("manifest.json: {}", e.kind())))?;
    let v: Value =
        tks_core::json::parse_str(&text).map_err(|e| bad(format!("manifest.json is not JSON: {e}")))?;
    v.as_object()
        .map(|m| m.iter().map(|(k, x)| (k.clone(), x.clone())).collect_btree())
        .ok_or_else(|| bad("manifest.json is not an object"))
}

/// `lookups.doc_flags_loader(ws)`: `callable(doc_id or file name) -> the document's flags | None` (None: the document or the manifest is
/// unknown), the one reader of manifest flags for the lookup steps (autopromote, clarify). HR-0 / WP2-2: an old `possible_hr` flag is
/// dropped, as the catalogue drops it ([`crate::read::RETIRED_HR_FLAG`]).
pub fn doc_flags_loader(ws: &Workspace) -> impl Fn(&str) -> Option<Vec<String>> + Send + Sync + 'static {
    let man = load_manifest(ws).unwrap_or_default();
    let by_file: BTreeMap<String, String> = man
        .iter()
        .filter_map(|(k, m)| {
            m.get("file")
                .and_then(Value::as_str)
                .map(|f| (f.to_string(), k.clone()))
        })
        .collect();
    move |doc: &str| {
        if doc.is_empty() {
            return None;
        }
        let key = if man.contains_key(doc) {
            Some(doc.to_string())
        } else {
            by_file.get(doc).cloned().or_else(|| {
                doc.strip_suffix(".md")
                    .filter(|d| man.contains_key(*d))
                    .map(str::to_string)
            })
        }?;
        Some(
            man[&key]
                .get("flags")
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .filter_map(Value::as_str)
                        .filter(|f| *f != crate::read::RETIRED_HR_FLAG)
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default(),
        )
    }
}

/// The text of a document (`doc_text`): the file under `<corpus>/docs/`, BOM dropped, newlines normalised.
pub fn doc_text(ws: &Workspace, meta: &Value) -> Result<String> {
    let file = meta
        .get("file")
        .and_then(Value::as_str)
        .ok_or_else(|| bad("manifest entry has no file"))?;
    let bytes = std::fs::read(ws.corpus_dir.join("docs").join(file))
        .map_err(|e| Error::new(ErrorCode::NotFound, format!("document {file}: {}", e.kind())))?;
    Ok(tks_textnorm::decode_bytes(&bytes))
}

/// `str(UnicodeDecodeError)` of the reference for invalid UTF-8 (`'utf-8' codec can't decode byte 0xNN in position P: reason`).
pub(crate) fn utf8_message(e: &std::string::FromUtf8Error) -> String {
    let bytes = e.as_bytes();
    let up = e.utf8_error().valid_up_to();
    let b = bytes.get(up).copied().unwrap_or(0);
    let reason = match e.utf8_error().error_len() {
        None => "unexpected end of data",
        Some(_) if (0xC2..=0xF4).contains(&b) => "invalid continuation byte",
        Some(_) => "invalid start byte",
    };
    format!("'utf-8' codec can't decode byte 0x{b:02x} in position {up}: {reason}")
}

/// `json.loads(path.read_text())` with the reference's error text (`BadType` for a number with too many digits or nesting too
/// deep); a read or decode failure is its own message.
pub(crate) fn read_loads(path: &Path) -> std::result::Result<Value, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("cannot read: {}", e.kind()))?;
    let text = String::from_utf8(bytes).map_err(|e| utf8_message(&e))?;
    match tks_validate::jsonpy::loads(&text) {
        Ok(v) => Ok(v),
        Err(tks_validate::jsonpy::JsonError::Decode { text, .. }) => Err(text),
        Err(tks_validate::jsonpy::JsonError::TooManyDigits) => {
            Err("bad type: a number in the response has too many digits".into())
        }
        Err(tks_validate::jsonpy::JsonError::TooDeep) => {
            Err("bad type: the response is nested too deeply".into())
        }
    }
}

/// The files `batch-*.json` of a directory, by name.
pub(crate) fn batch_files(dir: &Path) -> Vec<std::path::PathBuf> {
    let mut v: Vec<std::path::PathBuf> = std::fs::read_dir(dir)
        .map(|rd| {
            rd.filter_map(std::result::Result::ok)
                .map(|e| e.path())
                .filter(|p| {
                    p.file_name()
                        .and_then(|n| n.to_str())
                        .is_some_and(|n| n.starts_with("batch-"))
                        && p.extension().is_some_and(|e| e == "json")
                })
                .collect()
        })
        .unwrap_or_default();
    v.sort_dyn();
    v
}

pub(crate) fn write_json(path: &Path, v: &Value) -> Result<()> {
    if let Some(d) = path.parent() {
        std::fs::create_dir_all(d)
            .map_err(|e| Error::new(ErrorCode::Internal, format!("create dir: {}", e.kind())))?;
    }
    // `json.dumps(v, indent=2)`: keys in insertion order (extractions.json, validation_errors.json, c_errors.json)
    std::fs::write(path, tks_core::pyval::py_dumps(v, Some(2), true)).map_err(|e| {
        Error::new(
            ErrorCode::Internal,
            format!("write {}: {}", path.display(), e.kind()),
        )
    })
}

/// `extract apply`: every document of the manifest from `out/<corpus>/responses/<doc>.json` or the `batch-*.json` files, then the
/// suggestions, then `extractions.json` and `validation_errors.json` next to them.
pub fn apply(ws: &Workspace, store: &dyn Store) -> Result<ApplySummary> {
    apply_selected(ws, store, None, true)
}

/// `cmd_apply(doc_ids=, auto=)`: [`apply`] of the documents `doc_ids` only (an incremental apply; the output files then describe
/// them only), `None` = every document. `auto = false`: no auto-promotion at the end (the caller runs one pass for the whole ingest).
pub fn apply_selected(
    ws: &Workspace,
    store: &dyn Store,
    doc_ids: Option<&[String]>,
    auto: bool,
) -> Result<ApplySummary> {
    let only: Option<std::collections::BTreeSet<&str>> =
        doc_ids.map(|d| d.iter().map(String::as_str).collect());
    let resp = ws.corpus_out().join("responses");
    let mut all_facts: Vec<Value> = Vec::new();
    let mut errors: Vec<Value> = Vec::new();
    let mut batch_data: Map<String, Value> = Map::new();
    for bf in batch_files(&resp) {
        let name = bf
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        match read_loads(&bf) {
            Ok(Value::Object(m)) => batch_data.extend(m),
            Ok(other) => errors.push(json!({
                "doc": name, "index": null, "code": "BAD_TYPE",
                "error": format!(
                    "bad type: the batch file must be an object of document id -> answer, got {}",
                    json_type(&other)
                ),
            })),
            Err(msg) => errors.push(json!({"doc": name, "error": format!("unparseable batch: {msg}")})),
        }
    }
    for (doc_id, meta) in load_manifest(ws)? {
        if only.as_ref().is_some_and(|o| !o.contains(doc_id.as_str())) {
            continue;
        }
        let rf = resp.join(format!("{doc_id}.json"));
        let obj: Value = if rf.exists() {
            let raw = match std::fs::read(&rf) {
                Ok(b) => b,
                Err(e) => {
                    return Err(Error::new(
                        ErrorCode::Internal,
                        format!("read response: {}", e.kind()),
                    ));
                }
            };
            let parsed = match String::from_utf8(raw) {
                Ok(t) => parse_response(&t).map_err(|e| e.message()),
                Err(e) => Err(utf8_message(&e)),
            };
            match parsed {
                Ok(v) => v,
                Err(msg) => {
                    errors.push(json!({"doc": doc_id, "error": format!("unparseable: {msg}")}));
                    continue;
                }
            }
        } else {
            let Some(v) = batch_data.get(&doc_id) else {
                errors.push(json!({"doc": doc_id, "error": "missing response file"}));
                continue;
            };
            v.clone()
        };
        let text = doc_text(ws, &meta)?;
        // one group per revision of a revised document (a document with one revision gives exactly this one call)
        for (m_, t_, o_) in
            crate::revisions::split_for_apply(store, ws, &doc_id, &meta, &text, &obj, &["facts"])?
        {
            apply_doc(store, &doc_id, &m_, &t_, &o_, &mut errors, &mut all_facts)?;
        }
        if crate::revisions::meta_revision(&meta) >= 2 {
            in_transaction(store, || {
                crate::revisions::refresh_withdrawn(store, &doc_id, ws).map(|_| ())
            })?;
        }
    }
    refresh_suggestions(store)?;
    let truthy_field = |f: &Value, k: &str| f.get(k).is_some_and(truthy);
    let summary = ApplySummary {
        staged: all_facts.iter().filter(|f| truthy_field(f, "staged")).count(),
        ingested: all_facts.len() - all_facts.iter().filter(|f| truthy_field(f, "staged")).count(),
        type_conflicts: all_facts
            .iter()
            .filter(|f| truthy_field(f, "type_conflict"))
            .count(),
        flagged: all_facts.iter().filter(|f| truthy_field(f, "flags")).count(),
        errors: errors.len(),
    };
    write_json(
        &ws.corpus_out().join("extractions.json"),
        &Value::Array(all_facts),
    )?;
    write_json(
        &ws.corpus_out().join("validation_errors.json"),
        &Value::Array(errors),
    )?;
    if auto {
        crate::after_ingest(store, ws, doc_ids)?;
    }
    Ok(summary)
}
