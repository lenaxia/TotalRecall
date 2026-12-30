//! What a recall reads beyond the dispatcher's operations: the read sources, pseudo-operations named `recall.*` that no dispatcher
//! serves (RC-6), listed once in [`READ_SOURCES`]. The first was the term definitions the extractor keeps with their verbatim quote
//! (`term_evidence`, RC-7, [`TERMS_OP`]).
//!
//! The contract (D3F-2): only [`Backed`] serves the read sources; any other [`Api`] (an HTTP `tks_sdk::Client`, a plain `Tks` as in
//! the conformance adapter) answers `UNSUPPORTED`, and each recall step that asks for one degrades to its no-op, so the page is as
//! without that step.

use serde_json::{Value, json};
use tks_core::ErrorCode;
use tks_core::SortDyn;
use tks_sdk::{Api, Tks, TksError};
use tks_store::Store;

/// The pseudo-operation of the term rows (not an operation of the dispatcher).
pub const TERMS_OP: &str = "recall.terms";
const TERMS_MAX: usize = 40;

/// The `term_evidence` rows whose term, definition or quote holds any of `words` (lower case, at most 4), as recall rows.
///
/// # Errors
/// `INVALID_REQUEST` without words; a store error as `INTERNAL`.
pub fn terms(tks: &Tks, req: &Value) -> Result<Value, TksError> {
    let words: Vec<String> = req
        .get("words")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .filter(|w| w.chars().count() >= 3)
        .take(4)
        .map(|w| w.to_lowercase().replace(['%', '_'], ""))
        .collect();
    if words.is_empty() {
        return Err(TksError::new(
            ErrorCode::InvalidRequest,
            "recall.terms: words are required",
        ));
    }
    let mut cond = Vec::new();
    let mut params = Vec::new();
    for w in &words {
        cond.push("(term_norm LIKE ? OR lower(coalesce(definition, '')) LIKE ? OR lower(coalesce(quote, '')) LIKE ?)");
        for _ in 0..3 {
            params.push(json!(format!("%{w}%")));
        }
    }
    let sql = format!(
        "SELECT term_surface, kind_guess, definition, quote, doc, chunk FROM term_evidence WHERE {} ORDER BY doc, chunk, term_norm LIMIT {TERMS_MAX}",
        cond.join(" OR ")
    );
    let rows = tks
        .with_dispatcher(|d| d.tks.store.query(&sql, &params))?
        .map_err(|e| TksError::new(ErrorCode::Internal, format!("recall.terms: {e}")))?;
    let out: Vec<Value> = rows
        .iter()
        .map(|r| {
            let g = |k: &str| r.get(k).and_then(Value::as_str).unwrap_or("").to_string();
            let def = g("definition");
            let text = if def.is_empty() { g("quote") } else { format!("{}: {def}", g("term_surface")) };
            json!({"kind": "term", "id": format!("{}#{}#{}", g("doc"), g("chunk"), g("term_surface")), "doc_id": g("doc"),
                   "text": text, "quote": g("quote"), "subject": g("term_surface"), "term_kind": g("kind_guess")})
        })
        .collect();
    Ok(json!({"rows": out}))
}

/// ST-2 / ST-4: the pseudo-operation of the documents whose text holds an identifier (not an operation of the dispatcher).
pub const HOLDERS_OP: &str = "recall.holders";
const HOLDERS_MAX: usize = 8;

/// The documents whose current text holds one of `ids` (as written, at most 3 of 3+ characters), newest first (`until`: none after
/// that day), at most `limit` (8): `{rows: [{doc_id, date}]}`.
///
/// # Errors
/// `INVALID_REQUEST` without ids; a store error as `INTERNAL`.
pub fn holders(tks: &Tks, req: &Value) -> Result<Value, TksError> {
    let ids: Vec<String> = req
        .get("ids")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .filter(|w| w.chars().count() >= 3)
        .take(3)
        .map(str::to_string)
        .collect();
    if ids.is_empty() {
        return Err(TksError::new(
            ErrorCode::InvalidRequest,
            "recall.holders: ids are required",
        ));
    }
    let limit = req
        .get("limit")
        .and_then(Value::as_u64)
        .and_then(|n| usize::try_from(n).ok())
        .map_or(HOLDERS_MAX, |n| n.clamp(1, HOLDERS_MAX));
    let until = req.get("until").and_then(Value::as_str).unwrap_or("9999-12-31");
    let has: Vec<String> = (0..ids.len())
        .map(|i| format!("instr(r.text, ?{}) > 0", i + 3))
        .collect();
    // `source`: only documents whose leading `Source:` header names that type (`ticket`)
    let source = req
        .get("source")
        .and_then(Value::as_str)
        .map(|t| format!("Source: {t}\n"));
    let sql = format!(
        "SELECT d.doc_id, r.anchor_date FROM documents d JOIN document_revisions r ON r.doc_id = d.doc_id AND r.revision = \
         d.current_revision WHERE r.anchor_date <= ?1 AND (?2 = '' OR substr(r.text, 1, length(?2)) = ?2) AND ({}) \
         ORDER BY r.anchor_date DESC, d.doc_id DESC LIMIT {limit}",
        has.join(" OR ")
    );
    let mut params = vec![
        json!(until.get(..10).unwrap_or(until)),
        json!(source.unwrap_or_default()),
    ];
    params.extend(ids.iter().map(|i| json!(i)));
    let rows = tks
        .with_dispatcher(|d| d.tks.store.query(&sql, &params))?
        .map_err(|e| TksError::new(ErrorCode::Internal, format!("recall.holders: {e}")))?;
    let out: Vec<Value> = rows
        .iter()
        .map(|r| json!({"doc_id": r.get("doc_id").cloned().unwrap_or(Value::Null), "date": r.get("anchor_date").cloned().unwrap_or(Value::Null)}))
        .collect();
    Ok(json!({"rows": out}))
}

/// The pseudo-operation of the slot subjects (RC-9; not an operation of the dispatcher).
pub const SUBJECTS_OP: &str = "recall.subjects";
const SUBJECTS_MAX: usize = 20;

/// The subjects a slot question can name by a shorter surface (RC-9): open staged facts of `predicate` whose subject or subject surface
/// holds `text`, and registered entities whose name or an alias holds it. Case-insensitive substring here; the caller keeps only
/// word-bounded matches. Rows: `{subject, kind: "staged" | "entity", n}`.
///
/// # Errors
/// `INVALID_REQUEST` without text or predicate; a store error as `INTERNAL`.
pub fn subjects(tks: &Tks, req: &Value) -> Result<Value, TksError> {
    let g = |k: &str| {
        req.get(k)
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_string()
    };
    let text = g("text").to_lowercase().replace(['%', '_'], "");
    let pred = g("predicate");
    if text.chars().count() < 2 || pred.is_empty() {
        return Err(TksError::new(
            ErrorCode::InvalidRequest,
            "recall.subjects: text and predicate are required",
        ));
    }
    let like = json!(format!("%{text}%"));
    let sql = format!(
        "SELECT subject, kind, n FROM (\
           SELECT subject, 'staged' AS kind, count(*) AS n FROM staged_facts WHERE predicate = ?1 AND status = 'open' \
             AND (lower(subject) LIKE ?2 OR lower(coalesce(subject_surface, '')) LIKE ?2) GROUP BY subject \
           UNION ALL \
           SELECT e.entity_id AS subject, 'entity' AS kind, 1 AS n FROM entities e WHERE lower(e.name) LIKE ?2 \
             OR e.entity_id IN (SELECT entity_id FROM entity_aliases WHERE lower(alias) LIKE ?2)) \
         ORDER BY length(subject), subject LIMIT {SUBJECTS_MAX}"
    );
    let rows = tks
        .with_dispatcher(|d| d.tks.store.query(&sql, &[json!(pred), like]))?
        .map_err(|e| TksError::new(ErrorCode::Internal, format!("recall.subjects: {e}")))?;
    let names: Vec<Value> = rows
        .iter()
        .map(|r| {
            json!({"subject": r.get("subject").cloned().unwrap_or(Value::Null), "kind": r.get("kind").cloned().unwrap_or(Value::Null),
                   "n": r.get("n").cloned().unwrap_or(Value::Null)})
        })
        .collect();
    Ok(json!({"rows": names}))
}

/// The pseudo-operation of the message senders (PR-1; not an operation of the dispatcher).
pub const SENDERS_OP: &str = "recall.senders";

/// TF-1: the pseudo-operation that tells which closed compound words are words of the corpus (not an operation of the dispatcher).
pub const WORDS_OP: &str = "recall.words";
const WORDS_MAX: usize = 16;

/// The words of `words` (at most [`WORDS_MAX`]) whose stem is a term of the search index: `{live: [..]}`.
///
/// # Errors
/// `INVALID_REQUEST` without words; a store error as `INTERNAL`.
pub fn live_words(tks: &Tks, req: &Value) -> Result<Value, TksError> {
    let words: Vec<String> = req
        .get("words")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .filter(|w| !w.is_empty())
        .take(WORDS_MAX)
        .map(str::to_string)
        .collect();
    if words.is_empty() {
        return Err(TksError::new(
            ErrorCode::InvalidRequest,
            "recall.words: words are required",
        ));
    }
    let live = tks
        .with_dispatcher(|d| d.tks.live_words(&words))?
        .map_err(|e| TksError::new(ErrorCode::Internal, format!("recall.words: {e:?}")))?;
    Ok(json!({"live": live}))
}
/// At most this many names per request, and this many senders per name.
const SENDER_NAMES_MAX: usize = 4;
const SENDERS_PER_NAME: usize = 6;

/// PR-1: the senders a person's name in a question can be: every distinct `stated_by` surface (the block header of a mail, a chat
/// message, a ticket comment) that [`crate::person::name_matches`] a name of `names`, with its record count and the entity its surface
/// resolves to. Rows: `{name, surface, n, entity_id}`. A sender with no entity is still a person the corpus knows by their header.
///
/// # Errors
/// `INVALID_REQUEST` without names; a store error as `INTERNAL`.
pub fn senders(tks: &Tks, req: &Value) -> Result<Value, TksError> {
    let names: Vec<String> = req
        .get("names")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::trim)
        .filter(|n| n.chars().count() >= 2)
        .take(SENDER_NAMES_MAX)
        .map(str::to_string)
        .collect();
    if names.is_empty() {
        return Err(TksError::new(
            ErrorCode::InvalidRequest,
            "recall.senders: names are required",
        ));
    }
    let rows = tks
        .with_dispatcher(|d| -> tks_store::Result<Vec<Value>> {
            let st = &d.tks.store;
            if !st.has_table("commitments")? || !st.has_column("commitments", "stated_by")? {
                return Ok(Vec::new());
            }
            let all = st.query(
                "SELECT stated_by AS s, count(*) AS n FROM commitments WHERE stated_by IS NOT NULL AND stated_by <> '' GROUP BY stated_by ORDER BY stated_by",
                &[],
            )?;
            let mut out = Vec::new();
            for name in &names {
                let mut hit: Vec<(String, i64)> = all
                    .iter()
                    .filter_map(|r| {
                        let sf = r.get("s").and_then(Value::as_str)?;
                        crate::person::name_matches(name, sf)
                            .then(|| (sf.to_string(), r.get("n").and_then(Value::as_i64).unwrap_or(0)))
                    })
                    .collect();
                hit.sort_by_dyn(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
                hit.truncate(SENDERS_PER_NAME);
                for (sf, n) in hit {
                    let eid = st.resolve_entity(&sf)?;
                    out.push(json!({"name": name, "surface": sf, "n": n, "entity_id": eid}));
                }
            }
            Ok(out)
        })?
        .map_err(|e| TksError::new(ErrorCode::Internal, format!("recall.senders: {e}")))?;
    Ok(json!({"rows": rows}))
}

/// The pseudo-operation of the section labels of meeting rows (MS-1; not an operation of the dispatcher).
pub const SECTIONS_OP: &str = "recall.sections";
const SECTIONS_IDS_MAX: usize = 200;

/// MS-1: the stored section labels ([`tks_engine::sections`], the sidecar of the workspace's output directory) of the given row ids
/// (at most 200): `{sections: {rec_id: label}}`, rows with no label left out. The sidecar is read once per change of its modification
/// time.
///
/// # Errors
/// `INVALID_REQUEST` without ids.
pub fn sections(tks: &Tks, req: &Value) -> Result<Value, TksError> {
    type Cached = Option<(
        std::path::PathBuf,
        Option<std::time::SystemTime>,
        std::sync::Arc<std::collections::BTreeMap<String, String>>,
    )>;
    static CACHE: std::sync::Mutex<Cached> = std::sync::Mutex::new(None);
    let ids: Vec<&str> = req
        .get("ids")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .take(SECTIONS_IDS_MAX)
        .collect();
    if ids.is_empty() {
        return Err(TksError::new(
            ErrorCode::InvalidRequest,
            "recall.sections: ids are required",
        ));
    }
    let out = tks.with_dispatcher(|d| d.tks.ws.corpus_out())?;
    let path = tks_engine::sections::sidecar_path(&out);
    let mtime = std::fs::metadata(&path).and_then(|m| m.modified()).ok();
    let map = {
        let mut c = CACHE
            .lock()
            .map_err(|_| TksError::new(ErrorCode::Internal, "recall.sections: cache"))?;
        match c.as_ref() {
            Some((p, t, m)) if *p == path && *t == mtime => std::sync::Arc::clone(m),
            _ => {
                let m = std::sync::Arc::new(tks_engine::sections::load(&out));
                *c = Some((path, mtime, std::sync::Arc::clone(&m)));
                m
            }
        }
    };
    let found: serde_json::Map<String, Value> = ids
        .iter()
        .filter_map(|i| map.get(*i).map(|l| ((*i).to_string(), json!(l))))
        .collect();
    Ok(json!({"sections": found}))
}

/// debt9-fix SC-COST: the pseudo-operation of the multi-word subjects of open staged facts, by document (CELL-1's pre-check).
pub const CELLS_OP: &str = "recall.cells";
const CELLS_DOCS_MAX: usize = 200;

/// SC-COST: `{subjects: {doc_id: [subject, ...]}}` for the given documents (at most 200): every subject (as written, and as stored)
/// of an open staged fact of the document that has two or more words, lower case. The store's whole table is read once per read
/// token and kept, so a recall after the first reads no row; CELL-1 searches only when one of these subjects can join the page.
///
/// # Errors
/// `INVALID_REQUEST` without docs.
pub fn cells(tks: &Tks, req: &Value) -> Result<Value, TksError> {
    type Map = std::collections::HashMap<String, Vec<String>>;
    static CACHE: crate::token_cache::Slot<Map> = std::sync::Mutex::new(None);
    let docs: Vec<&str> = req
        .get("docs")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .take(CELLS_DOCS_MAX)
        .collect();
    if docs.is_empty() {
        return Err(TksError::new(
            ErrorCode::InvalidRequest,
            "recall.cells: docs are required",
        ));
    }
    let map = crate::token_cache::per_token(&CACHE, tks, || {
        let rows = tks
        .with_dispatcher(|d| {
            d.tks.store.query(
                "SELECT DISTINCT coalesce(doc_id, replace(source_doc, '.md', '')) AS doc, subject, coalesce(subject_surface, '') AS surf \
                 FROM staged_facts WHERE status = 'open'",
                &[],
            )
        })?
        .map_err(|e| TksError::new(ErrorCode::Internal, format!("recall.cells: {e}")))?;
        let mut m: Map = Map::new();
        for r in &rows {
            let doc = r
                .get("doc")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim_end_matches(".md")
                .to_string();
            for k in ["subject", "surf"] {
                let v = r
                    .get(k)
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .trim()
                    .to_lowercase();
                if v.split_whitespace().count() >= 2 {
                    let e = m.entry(doc.clone()).or_default();
                    if !e.contains(&v) {
                        e.push(v);
                    }
                }
            }
        }
        Ok(m)
    })?;
    let found: serde_json::Map<String, Value> = docs
        .iter()
        .filter_map(|d| {
            map.get(d.trim_end_matches(".md"))
                .map(|v| ((*d).to_string(), json!(v)))
        })
        .collect();
    Ok(json!({"subjects": found}))
}

/// ET-1: the pseudo-operation of document titles (not an operation of the dispatcher).
pub const DOC_TITLES_OP: &str = "recall.doc_titles";

/// ET-1: the title of each given document (at most 200), as the document catalogue gives every search row its `doc_title`
/// ([`tks_engine::read::DocCatalog::item`]: the file's `Subject:` / `Title:` header, its first heading or its first line,
/// [`tks_search::doccat::head_of`]); a document with no file has its manifest title, else the head of its current revision's text.
/// `{titles: {doc_id: title}}`, documents with no title at all left out.
///
/// # Errors
/// `INVALID_REQUEST` without ids.
pub fn doc_titles(tks: &Tks, req: &Value) -> Result<Value, TksError> {
    let ids: Vec<String> = req
        .get("ids")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .filter(|i| !i.is_empty())
        .take(SECTIONS_IDS_MAX)
        .map(str::to_string)
        .collect();
    if ids.is_empty() {
        return Err(TksError::new(
            ErrorCode::InvalidRequest,
            "recall.doc_titles: ids are required",
        ));
    }
    let found = tks
        .with_dispatcher(|d| -> tks_store::Result<serde_json::Map<String, Value>> {
            let store: &dyn Store = &d.tks.store;
            // the retriever of this database state is cached (the recall's searches built it), and with it the catalogue
            let prov = tks_engine::read::provenance_of(store)?;
            let rt = tks_engine::read::Retriever::new(store, Some(&d.tks.ws.corpus_dir), &prov)?;
            let cat = &rt.catalog;
            let mut out = serde_json::Map::new();
            for id in &ids {
                let mut t = cat
                    .item(id, false)
                    .get("title")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                if t.is_empty() {
                    t = cat
                        .entry(id)
                        .and_then(|m| m.get("title"))
                        .and_then(Value::as_str)
                        .map_or_else(String::new, |x| x.trim().to_string());
                }
                if t.is_empty()
                    && let Some(row) = tks_engine::revisions::doc_row(store, id)?
                {
                    let rev = tks_store::row_i64(&row, "current_revision").unwrap_or(1);
                    if let Some(text) = tks_engine::revisions::revision_text(store, id, rev)? {
                        t = tks_search::doccat::head_of(&text).0.unwrap_or_default();
                    }
                }
                if !t.is_empty() {
                    out.insert(id.clone(), json!(t));
                }
            }
            Ok(out)
        })?
        .map_err(|e| TksError::new(ErrorCode::Internal, format!("recall.doc_titles: {e}")))?;
    Ok(json!({"titles": found}))
}

/// HD-1: the pseudo-operation of document dates (not an operation of the dispatcher).
pub const DOC_DATES_OP: &str = "recall.doc_dates";

/// HD-1: a calendar day `YYYY-MM-DD` in `t`: the first ISO day (`2030-04-07`, `2030/04/07`) or US day (`04/07/2030`) that is a real
/// date, as `YYYY-MM-DD`.
#[must_use]
pub fn day_in(t: &str) -> Option<String> {
    let b: Vec<char> = t.chars().collect();
    let num = |i: usize, n: usize| -> Option<u32> {
        let w: String = b.get(i..i + n)?.iter().collect();
        (w.chars().all(|c| c.is_ascii_digit()))
            .then(|| w.parse().ok())
            .flatten()
    };
    let edge = |i: usize| i == 0 || !b[i - 1].is_ascii_alphanumeric();
    let end = |i: usize| b.get(i).is_none_or(|c| !c.is_ascii_alphanumeric());
    let ok = |y: u32, m: u32, d: u32| {
        chrono::NaiveDate::from_ymd_opt(i32::try_from(y).ok()?, m, d)
            .map(|x| x.format("%Y-%m-%d").to_string())
    };
    for i in 0..b.len() {
        if !edge(i) {
            continue;
        }
        // ISO: YYYY-MM-DD or YYYY/MM/DD
        if let (Some(y), Some(m), Some(d)) = (num(i, 4), num(i + 5, 2), num(i + 8, 2))
            && matches!(b.get(i + 4), Some('-' | '/'))
            && b.get(i + 7) == b.get(i + 4)
            && end(i + 10)
            && (1900..2200).contains(&y)
            && let Some(x) = ok(y, m, d)
        {
            return Some(x);
        }
        // US: MM/DD/YYYY
        if let (Some(m), Some(d), Some(y)) = (num(i, 2), num(i + 3, 2), num(i + 6, 4))
            && b.get(i + 2) == Some(&'/')
            && b.get(i + 5) == Some(&'/')
            && end(i + 10)
            && (1900..2200).contains(&y)
            && let Some(x) = ok(y, m, d)
        {
            return Some(x);
        }
    }
    None
}

/// HD-1: the day of a document's first message: its `Date:` header, else the time of its first `--- Name <login> @ time` message
/// block (a chat, a mail thread), within the first 4,000 characters.
#[must_use]
pub fn first_message_day(text: &str) -> Option<String> {
    let head: String = text.chars().take(4000).collect();
    for l in head.lines() {
        if let Some(v) = l.strip_prefix("Date:")
            && let Some(d) = day_in(v)
        {
            return Some(d);
        }
        if l.is_empty() {
            break;
        }
    }
    head.lines().filter_map(|l| l.strip_prefix("--- ")).find_map(|h| {
        h.split_once(" @ ")
            .and_then(|(_, t)| day_in(t.get(..10).unwrap_or(t)))
    })
}

/// HD-1: a document's date, in this order (the first that gives one wins), with the step that gave it: `catalog` the date a search
/// row of the document carries (the document's anchor, else its manifest date, else when it was first observed), `anchor` its
/// current revision's anchor date, `title` the day its title states, `first_message` the day of its first message
/// ([`first_message_day`]), `revision` the day its current revision was ingested. `None` when none gives a day.
#[must_use]
pub fn pick_doc_date(
    catalog: &str,
    anchor: &str,
    title: &str,
    text: Option<&str>,
    ingested: &str,
) -> Option<(String, &'static str)> {
    let iso = |t: &str| day_in(t.get(..10).unwrap_or(t));
    iso(catalog)
        .map(|d| (d, "catalog"))
        .or_else(|| iso(anchor).map(|d| (d, "anchor")))
        .or_else(|| day_in(title).map(|d| (d, "title")))
        .or_else(|| text.and_then(first_message_day).map(|d| (d, "first_message")))
        .or_else(|| iso(ingested).map(|d| (d, "revision")))
}

/// HD-1: the date of each given document (at most 200) by [`pick_doc_date`]'s order. `{dates: {doc_id: {date, basis}}}`, documents
/// with no date at all left out. A recall asks it only for the documents none of whose rows on the page carries a date.
///
/// # Errors
/// `INVALID_REQUEST` without ids.
pub fn doc_dates(tks: &Tks, req: &Value) -> Result<Value, TksError> {
    let ids: Vec<String> = req
        .get("ids")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .filter(|i| !i.is_empty())
        .take(SECTIONS_IDS_MAX)
        .map(str::to_string)
        .collect();
    if ids.is_empty() {
        return Err(TksError::new(
            ErrorCode::InvalidRequest,
            "recall.doc_dates: ids are required",
        ));
    }
    let found = tks
        .with_dispatcher(|d| -> tks_store::Result<serde_json::Map<String, Value>> {
            let store: &dyn Store = &d.tks.store;
            let prov = tks_engine::read::provenance_of(store)?;
            let rt = tks_engine::read::Retriever::new(store, Some(&d.tks.ws.corpus_dir), &prov)?;
            let cat = &rt.catalog;
            let mut out = serde_json::Map::new();
            for id in &ids {
                let item = cat.item(id, false);
                let g = |k: &str| item.get(k).and_then(Value::as_str).unwrap_or("").to_string();
                let catalog = g("date");
                // the title as `recall.doc_titles` reads it: the file's, else the manifest's
                let mut title = g("title");
                if title.is_empty() {
                    title = cat
                        .entry(id)
                        .and_then(|m| m.get("title"))
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string();
                }
                let mut anchor = String::new();
                let mut ingested = String::new();
                let mut text: Option<String> = None;
                for key in [id.clone(), format!("{id}.md")] {
                    let Some(row) = tks_engine::revisions::doc_row(store, &key)? else {
                        continue;
                    };
                    let cur = tks_store::row_i64(&row, "current_revision").unwrap_or(1);
                    for r in tks_engine::revisions::list_revisions(store, &key)? {
                        if tks_store::row_i64(&r, "revision") == Some(cur) {
                            anchor = tks_store::row_str(&r, "anchor_date").unwrap_or("").to_string();
                            ingested = tks_store::row_str(&r, "ingested_at").unwrap_or("").to_string();
                        }
                    }
                    if day_in(&catalog).is_none() && day_in(&anchor).is_none() && day_in(&title).is_none() {
                        text = tks_engine::revisions::revision_text(store, &key, cur)?;
                    }
                    break;
                }
                if let Some((date, basis)) =
                    pick_doc_date(&catalog, &anchor, &title, text.as_deref(), &ingested)
                {
                    out.insert(id.clone(), json!({"date": date, "basis": basis}));
                }
            }
            Ok(out)
        })?
        .map_err(|e| TksError::new(ErrorCode::Internal, format!("recall.doc_dates: {e}")))?;
    Ok(json!({"dates": found}))
}

/// The pseudo-operation of the chat conversations (CN-1; not an operation of the dispatcher).
pub const CONVERSATION_OP: &str = "recall.conversation";
/// At most this many documents per request, and this many neighbours per document.
const CONVERSATION_DOCS: usize = 20;
const NEIGHBOURS_MAX: usize = 12;
/// LR-1: at most this many later neighbours per document (a busy channel writes several documents a day), and this many days.
const LATER_MAX: usize = 40;
const LATER_DAYS_MAX: i64 = 14;

const ONE: &str = "SELECT d.doc_id, d.external_key, r.anchor_date, r.text FROM documents d \
    JOIN document_revisions r ON r.doc_id = d.doc_id AND r.revision = d.current_revision";

/// The authors of a chat document's messages (the login of each `--- Name <login@host> @ time` block header; a bot's header has no
/// address) and the number of its messages, bots included.
fn chat_authors(text: &str) -> (Vec<String>, usize) {
    let mut authors: Vec<String> = Vec::new();
    let mut messages = 0;
    for l in text.lines() {
        let Some(h) = l.strip_prefix("--- ") else {
            continue;
        };
        if !h.contains(" @ ") {
            continue;
        }
        messages += 1;
        let login = h
            .split_once('<')
            .and_then(|(_, r)| r.split_once('>'))
            .map(|(a, _)| a.split('@').next().unwrap_or("").trim().to_lowercase())
            .filter(|a| !a.is_empty());
        if let Some(a) = login
            && !authors.contains(&a)
        {
            authors.push(a);
        }
    }
    authors.sort_dyn();
    (authors, messages)
}

/// Whether a chat document is a direct conversation: its `Channel:` header names no `#channel` (a DM or a group DM).
fn is_direct(text: &str) -> bool {
    text.lines()
        .take(12)
        .take_while(|l| !l.trim().is_empty())
        .find_map(|l| l.strip_prefix("Channel:"))
        .is_some_and(|c| !c.trim().starts_with('#'))
}

/// The conversation of each chat document of `docs` (CN-1): its channel (the channel of its source key, `sl-<channel>-<thread or
/// day>`, `tks_pull::chatkey::parse_key`; the `Channel:` header names a DM only as `DM` when the person's name is unknown, so it is not
/// the key), whether it is a direct conversation, its authors and message count, and the other documents of the same channel dated
/// within `days` days of it (and not after `as_of`), each with its date and authors. LR-1: with `later_days`, also a direct
/// conversation's documents up to that many days after it (at most [`LATER_MAX`]), and for every neighbour what it shares with the document
/// (`later::Link`): participants other than the reader (`shared_people`: authors, and people a message `@`-mentions), content words
/// of the message bodies without the people's names (`shared_words`), identifiers (`shared_ids`). Documents of other sources are left
/// out.
/// `reader` is the workspace owner's login (an author every conversation of the reader shares).
///
/// # Errors
/// `INVALID_REQUEST` without documents; a store error as `INTERNAL`.
#[allow(clippy::too_many_lines)] // one pass: each document, its channel's documents in the window, what they share with it
pub fn conversation(tks: &Tks, req: &Value) -> Result<Value, TksError> {
    let docs: Vec<String> = req
        .get("docs")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(|d| d.trim_end_matches(".md").to_string())
        .take(CONVERSATION_DOCS)
        .collect();
    if docs.is_empty() {
        return Err(TksError::new(
            ErrorCode::InvalidRequest,
            "recall.conversation: docs are required",
        ));
    }
    let days = req.get("days").and_then(Value::as_i64).unwrap_or(0).clamp(0, 7);
    // LR-1: the later documents of the conversation, up to `later_days` after the document (at least `days`)
    let later_days = req
        .get("later_days")
        .and_then(Value::as_i64)
        .unwrap_or(0)
        .clamp(0, LATER_DAYS_MAX)
        .max(days);
    // XC-1: the documents of other channels within `linked_days` days that share a distinctive identifier (0: none)
    let linked_days = req
        .get("linked_days")
        .and_then(Value::as_i64)
        .unwrap_or(0)
        .clamp(0, LATER_DAYS_MAX);
    // the documents to link (the recall asks only for those whose rows can be shown); absent: every document
    let wanted: Option<Vec<String>> = req.get("linked").and_then(Value::as_array).map(|a| {
        a.iter()
            .filter_map(Value::as_str)
            .map(|d| d.trim_end_matches(".md").to_string())
            .collect()
    });
    let wants_link = |d: &str| wanted.as_ref().is_none_or(|w| w.iter().any(|x| x == d));
    let mut pending: Vec<Pending> = Vec::new();
    let as_of = req
        .get("as_of")
        .and_then(Value::as_str)
        .unwrap_or("9999-12-31")
        .to_string();
    let err =
        |e: &dyn std::fmt::Display| TksError::new(ErrorCode::Internal, format!("recall.conversation: {e}"));
    let g = |r: &tks_store::Row, k: &str| r.get(k).and_then(Value::as_str).unwrap_or("").to_string();
    let reader = tks
        .with_dispatcher(|x| x.tks.ws.policies.owner.clone())?
        .unwrap_or_default()
        .to_lowercase();
    // the recall's own request (`lean`, LR-3): only what its read side uses is computed: the first `anchors_max` documents with
    // messages, no neighbours for a channel document of more than `short_messages` messages (no channel neighbour of it is ever
    // shown), only the shared people of a channel's neighbours, and only the shared words and identifiers of a direct conversation's
    // LATER documents (the counts a neighbour does not get are absent)
    let lean = req.get("lean").and_then(Value::as_bool).unwrap_or(false);
    let anchors_max = req
        .get("anchors_max")
        .and_then(Value::as_u64)
        .map_or(usize::MAX, |n| usize::try_from(n).unwrap_or(usize::MAX));
    let short_messages = req
        .get("short_messages")
        .and_then(Value::as_u64)
        .map_or(usize::MAX, |n| usize::try_from(n).unwrap_or(usize::MAX));
    let mut anchors = 0usize;
    let mut out = Vec::new();
    for d in &docs {
        if lean && anchors >= anchors_max {
            break;
        }
        let sql = format!("{ONE} WHERE d.doc_id = ?1 OR d.doc_id = ?1 || '.md'");
        let rows = tks
            .with_dispatcher(|x| x.tks.store.query(&sql, &[json!(d)]))?
            .map_err(|e| err(&e))?;
        let Some(r) = rows.first() else {
            continue;
        };
        let Some(unit) = tks_pull::chatkey::parse_key(&g(r, "external_key")) else {
            continue;
        };
        let date = g(r, "anchor_date");
        let (Ok(day), text) = (chrono::NaiveDate::parse_from_str(&date, "%Y-%m-%d"), g(r, "text")) else {
            continue;
        };
        let (authors, messages) = chat_authors(&text);
        // a channel's later days hold other conversations: its window stays `days` (the read side brings none of them)
        let direct = is_direct(&text);
        if messages > 0 {
            anchors += 1;
        }
        // XC-1: a document asked to be linked across channels (`linked`, else any of the first [`LINKED_ANCHORS`] with messages)
        if linked_days > 0 && messages > 0 && pending.len() < LINKED_ANCHORS && wants_link(d) {
            let ids = super::later::link_ids(&text, LINK_IDS);
            if !ids.is_empty() {
                pending.push(Pending {
                    at: out.len(),
                    doc: g(r, "doc_id"),
                    channel: unit.channel().to_string(),
                    day,
                    ids,
                });
            }
        }
        if lean && !direct && messages > short_messages {
            out.push(
                json!({"doc_id": d, "date": date, "channel": unit.channel(), "direct": direct, "authors": authors,
                            "messages": messages, "neighbours": []}),
            );
            continue;
        }
        let later_days = if direct { later_days } else { days };
        let (from, to) = (
            (day - chrono::Duration::days(days)).to_string(),
            (day + chrono::Duration::days(later_days))
                .to_string()
                .min(as_of.clone()),
        );
        let cap = if later_days > days {
            LATER_MAX
        } else {
            NEIGHBOURS_MAX
        };
        let sql = format!(
            "{ONE} WHERE d.external_key >= ?1 AND d.external_key < ?5 AND r.anchor_date >= ?2 AND r.anchor_date <= ?3 AND d.doc_id <> ?4 \
             ORDER BY r.anchor_date, d.doc_id LIMIT {cap}"
        );
        // the channel's keys, `sl-<channel>-` up to `sl-<channel>.` (`.` follows `-`): a range the key's unique index serves
        let (lo, hi) = (
            format!("sl-{}-", unit.channel()),
            format!("sl-{}.", unit.channel()),
        );
        let near = tks
            .with_dispatcher(|x| {
                x.tks.store.query(
                    &sql,
                    &[
                        json!(lo),
                        json!(from),
                        json!(to),
                        json!(g(r, "doc_id")),
                        json!(hi),
                    ],
                )
            })?
            .map_err(|e| err(&e))?;
        // LR-1: what each neighbour shares with the document (participants, content words, identifiers)
        let link = super::later::Link::of(&text, &reader);
        let neighbours: Vec<Value> = near
            .iter()
            .filter(|n| {
                tks_pull::chatkey::parse_key(&g(n, "external_key")).is_some_and(|u| u.channel() == unit.channel())
            })
            .map(|n| {
                let nt = g(n, "text");
                let (who, count) = chat_authors(&nt);
                let mut v = json!({"doc_id": g(n, "doc_id").trim_end_matches(".md"), "date": g(n, "anchor_date"), "authors": who,
                                   "messages": count});
                let o = super::later::Other::of(&nt);
                if !lean || !direct {
                    v["shared_people"] = json!(link.shared_people(&o));
                }
                if !lean || (direct && g(n, "anchor_date").as_str() > date.as_str()) {
                    let (words, ids) = link.shared_words_ids(&o);
                    v["shared_words"] = json!(words);
                    v["shared_ids"] = json!(ids);
                }
                v
            })
            .collect();
        let doc = json!({"doc_id": d, "date": date, "channel": unit.channel(), "direct": direct, "authors": authors,
                         "messages": messages, "neighbours": neighbours});
        out.push(doc);
    }
    if !pending.is_empty() {
        for (at, v) in linked(tks, &pending, linked_days, &as_of)? {
            out[at]["linked"] = v;
        }
    }
    Ok(json!({"docs": out, "reader": reader}))
}

/// XC-1: at most this many documents of a request are linked across channels, each by at most [`LINK_IDS`] identifiers.
const LINKED_ANCHORS: usize = 2;
const LINK_IDS: usize = 3;
/// XC-1: an identifier held by more than this many chat documents of the window (the document itself included) is no link: a
/// pipeline, a dashboard or a channel's standing link recurs in many conversations.
const LINK_DOCS_MAX: usize = 4;
/// XC-1: at most this many linked documents per document, nearest first.
const LINKED_MAX: usize = 4;

/// XC-1: a document to link across channels: its place in the answer, id, channel, date and identifiers.
struct Pending {
    at: usize,
    doc: String,
    channel: String,
    day: chrono::NaiveDate,
    ids: Vec<String>,
}

/// XC-1: for each pending document, the chat documents of OTHER channels dated within `days` days of it (either side, not after
/// `as_of`) that hold one of its distinctive identifiers ([`super::later::link_ids`]; distinctive: held by at most
/// [`LINK_DOCS_MAX`] chat documents of its window, any channel, itself included), nearest first, each with its date, channel and the
/// number of such identifiers it holds (`shared_ids`). One query over the chat documents (the source-key range `sl-` .. `sl.`) dated
/// in any of the windows that hold any of the identifiers as written; it returns only those documents.
#[allow(clippy::too_many_lines)] // one pass: the query, then each document's links
fn linked(tks: &Tks, pending: &[Pending], days: i64, as_of: &str) -> Result<Vec<(usize, Value)>, TksError> {
    let win = |p: &Pending| {
        (
            (p.day - chrono::Duration::days(days)).to_string(),
            (p.day + chrono::Duration::days(days))
                .to_string()
                .min(as_of.to_string()),
        )
    };
    let mut ids: Vec<&str> = Vec::new();
    for p in pending {
        for i in &p.ids {
            if !ids.contains(&i.as_str()) {
                ids.push(i);
            }
        }
    }
    let first_id = 2 * pending.len();
    let dated: Vec<String> = (0..pending.len())
        .map(|k| {
            format!(
                "(r.anchor_date >= ?{} AND r.anchor_date <= ?{})",
                2 * k + 1,
                2 * k + 2
            )
        })
        .collect();
    let has: Vec<String> = (0..ids.len())
        .map(|i| format!("instr(r.text, ?{}) > 0", first_id + i + 1))
        .collect();
    let sql = format!(
        "SELECT d.doc_id, d.external_key, r.anchor_date, {} FROM documents d JOIN document_revisions r ON r.doc_id = d.doc_id \
         AND r.revision = d.current_revision WHERE d.external_key >= 'sl-' AND d.external_key < 'sl.' AND ({}) AND ({}) \
         ORDER BY r.anchor_date, d.doc_id",
        has.iter()
            .enumerate()
            .map(|(i, h)| format!("{h} AS i{i}"))
            .collect::<Vec<_>>()
            .join(", "),
        dated.join(" OR "),
        has.join(" OR ")
    );
    let mut params: Vec<Value> = Vec::new();
    for p in pending {
        let (a, b) = win(p);
        params.extend([json!(a), json!(b)]);
    }
    params.extend(ids.iter().map(|i| json!(i)));
    let rows = tks
        .with_dispatcher(|x| x.tks.store.query(&sql, &params))?
        .map_err(|e| TksError::new(ErrorCode::Internal, format!("recall.conversation: {e}")))?;
    let g = |r: &tks_store::Row, k: &str| r.get(k).and_then(Value::as_str).unwrap_or("").to_string();
    // per chat document that holds an identifier: id, date, channel, which of each pending document's identifiers it holds
    let mut held: Vec<(String, String, String, Vec<Vec<bool>>)> = Vec::new();
    for r in &rows {
        let Some(u) = tks_pull::chatkey::parse_key(&g(r, "external_key")) else {
            continue;
        };
        let (id, date) = (
            g(r, "doc_id").trim_end_matches(".md").to_string(),
            g(r, "anchor_date"),
        );
        let on = |i: usize| {
            r.get(&format!("i{i}"))
                .is_some_and(|v| v.as_i64().is_some_and(|n| n > 0) || v.as_bool() == Some(true))
        };
        let hits: Vec<Vec<bool>> = pending
            .iter()
            .map(|p| {
                let (a, b) = win(p);
                if date < a || date > b || id == p.doc.trim_end_matches(".md") {
                    return Vec::new();
                }
                p.ids
                    .iter()
                    .map(|x| ids.iter().position(|y| y == x).is_some_and(on))
                    .collect()
            })
            .collect();
        if hits.iter().any(|h| h.contains(&true)) {
            held.push((id, date, u.channel().to_string(), hits));
        }
    }
    let mut out = Vec::new();
    for (k, p) in pending.iter().enumerate() {
        // how many chat documents of the window hold each identifier (the document itself is one)
        let n: Vec<usize> = (0..p.ids.len())
            .map(|i| 1 + held.iter().filter(|h| h.3[k].get(i) == Some(&true)).count())
            .collect();
        let mut found: Vec<(i64, &str, Value)> = held
            .iter()
            .filter(|h| h.2 != p.channel)
            .filter_map(|h| {
                let shared = h.3[k]
                    .iter()
                    .enumerate()
                    .filter(|(i, x)| **x && n[*i] <= LINK_DOCS_MAX)
                    .count();
                let day = chrono::NaiveDate::parse_from_str(&h.1, "%Y-%m-%d").ok()?;
                (shared > 0).then(|| {
                    (
                        (day - p.day).num_days().abs(),
                        h.0.as_str(),
                        json!({"doc_id": h.0, "date": h.1, "channel": h.2, "shared_ids": shared}),
                    )
                })
            })
            .collect();
        found.sort_by_dyn(|a, b| a.0.cmp(&b.0).then(a.1.cmp(b.1)));
        out.push((
            p.at,
            Value::Array(found.into_iter().take(LINKED_MAX).map(|x| x.2).collect()),
        ));
    }
    Ok(out)
}

/// QS-1 (qslot): `facts.ask` of `request` without its `qualified` key, plus `qualified`: every qualified slot of the same subject and
/// predicate (`milestone=...`; [`tks_engine::retrieve::qualified_slot_views`]) with its qualifiers, status and newest
/// [`QUALIFIED_VALUES`] values, the slot with the newest value first. Only for a recency-first predicate asked of its subject; the
/// subject is the one `facts.ask` resolved. Not a key of the dispatcher's `facts.ask`, whose wire shape stays as it is: recall asks it
/// of a local workspace ([`Backed`]), and another backend answers the plain operation.
///
/// # Errors
/// What `facts.ask` answers; a store error as `INTERNAL`.
fn ask_qualified(tks: &Tks, request: &Value) -> Result<Value, TksError> {
    let mut req = request.clone();
    if let Some(m) = req.as_object_mut() {
        m.remove("qualified");
    }
    let mut v = tks.call("facts.ask", &req)?;
    let pred = req.get("predicate").and_then(Value::as_str).unwrap_or("");
    if !tks_ontology::is_recency_first(pred)
        || v.get("status").and_then(Value::as_str) == Some("AMBIGUOUS_SUBJECT")
    {
        return Ok(v);
    }
    let key = v
        .pointer("/subject_resolution/entity_id")
        .and_then(Value::as_str)
        .or_else(|| req.get("subject").and_then(Value::as_str))
        .unwrap_or("")
        .to_string();
    let as_of = req
        .get("as_of")
        .and_then(Value::as_str)
        .filter(|x| !x.is_empty())
        .map(str::to_string);
    let q = tks
        .with_dispatcher(|d| -> tks_store::Result<Vec<Value>> {
            let store: &dyn Store = &d.tks.store;
            let prov = tks_engine::read::provenance_of(store)?;
            let rt = tks_engine::read::Retriever::new(store, Some(&d.tks.ws.corpus_dir), &prov)?;
            if as_of.is_some() {
                rt.include_history.set(true);
            }
            let sc = tks_engine::ask::Scope { store, docs: None, ids: None };
            Ok(tks_engine::retrieve::qualified_slot_views(&rt, sc, &key, pred, as_of.as_deref())?
                .into_iter()
                .map(|(slot, quals, view)| {
                    let values: Vec<Value> = view
                        .get("values")
                        .and_then(Value::as_array)
                        .map(|x| x.iter().take(QUALIFIED_VALUES).cloned().collect())
                        .unwrap_or_default();
                    json!({"slot": slot, "qualifiers": quals, "status": view.get("status").cloned().unwrap_or(Value::Null), "values": values})
                })
                .collect())
        })?
        .map_err(|e| TksError::new(ErrorCode::Internal, format!("facts.ask qualified: {e}")))?;
    if let Some(m) = v.as_object_mut() {
        m.insert("qualified".into(), Value::Array(q));
    }
    Ok(v)
}

/// QS-1: the values of each qualified slot [`ask_qualified`] lists (newest first)
const QUALIFIED_VALUES: usize = 5;

/// A handler of one read source: the workspace and the request, the answer or an error.
pub type ReadSource = fn(&Tks, &Value) -> Result<Value, TksError>;

/// The read sources (D3F-2, debt-pass3 Q2-1): every `recall.*` pseudo-operation, its name and the function that serves it, in the
/// order [`Backed::call`] has always tried them. This is the one list: [`Backed::call`] dispatches from it, `tks mcp`'s read-only
/// open asks [`is_read_source`] (RX-14), and the recall tests build their read-operations allowlist from it. A new read source is
/// added here and nowhere else.
///
/// Every source only reads. `recall.holders` is also read by the daily `tks_search` fallback ([`crate::status`]), so these are
/// "read sources", not "recall steps". Not here: `facts.recall` (the MCP and CLI entry, [`crate::OPERATION`], never sent to a
/// backend) and the MCP render keys `facts.recall.full` / `facts.search.lean` (tks-mcp), which name a rendering, not an operation.
pub const READ_SOURCES: &[(&str, ReadSource)] = &[
    (TERMS_OP, terms),
    (SUBJECTS_OP, subjects),
    (CONVERSATION_OP, conversation),
    (SECTIONS_OP, sections),
    (DOC_TITLES_OP, doc_titles),
    (CELLS_OP, cells),
    (DOC_DATES_OP, doc_dates),
    (SENDERS_OP, senders),
    (crate::namesake::NAMESAKES_OP, crate::namesake::namesakes),
    (WORDS_OP, live_words),
    (HOLDERS_OP, holders),
    (crate::about::ABOUT_OP, crate::about::about),
    (crate::xlink::LINKS_OP, crate::xlink::links),
    (crate::newer::NEWER_OP, crate::newer::newer),
    (crate::ours::OURS_OP, crate::ours::ours),
    (crate::intake::INTAKE_OP, crate::intake::intake),
    (crate::relational::RELATIONAL_OP, crate::relational::relational),
    (crate::acronym::ACRONYMS_OP, crate::acronym::acronyms),
];

/// Is `operation` one of the [`READ_SOURCES`]?
#[must_use]
pub fn is_read_source(operation: &str) -> bool {
    READ_SOURCES.iter().any(|(name, _)| *name == operation)
}

/// A local workspace as the backend of a recall: the dispatcher's operations plus every one of the [`READ_SOURCES`]. Any other
/// backend answers an error for a read source (see the module doc).
pub struct Backed<'a>(pub &'a Tks);

impl std::fmt::Debug for Backed<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Backed")
    }
}

/// R6-2: the search index files this process has read through once (by path).
static WARMED: std::sync::Mutex<Vec<std::path::PathBuf>> = std::sync::Mutex::new(Vec::new());

/// Read the workspace's search index file once per process, front to back, before a recall's first read (R6-2). A recall counts
/// every question word (R5-5), and each count decodes the matching rows of the index, which a new process reads row by row from disk:
/// on a cold page cache that is about a second of scattered reads, against about 0.1 s for one sequential read of the file (35 MB on
/// live) and 3 ms when it is cached. Only the page cache changes: the rows, counts and page are the same.
fn warm(tks: &Tks) {
    let Ok(Some(path)) = tks.with_dispatcher(|d| tks_engine::read::cache_file(&d.tks.store, "search_index"))
    else {
        return;
    };
    {
        let Ok(mut seen) = WARMED.lock() else {
            return;
        };
        if seen.contains(&path) {
            return;
        }
        seen.push(path.clone());
    }
    if let Ok(mut f) = std::fs::File::open(&path) {
        let mut buf = vec![0_u8; 1 << 20];
        while matches!(std::io::Read::read(&mut f, &mut buf), Ok(n) if n > 0) {}
    }
}

impl Api for Backed<'_> {
    fn call(&self, operation: &str, request: &Value) -> Result<Value, TksError> {
        if operation == "facts.search" {
            warm(self.0);
        }
        // QS-1: recall's slot path asks `facts.ask` with `qualified: true` (not a key of the operation)
        if operation == "facts.ask" && request.get("qualified") == Some(&Value::Bool(true)) {
            return ask_qualified(self.0, request);
        }
        if let Some((_, serve)) = READ_SOURCES.iter().find(|(name, _)| *name == operation) {
            return serve(self.0, request);
        }
        self.0.call(operation, request)
    }
}
