//! `validate_pass1`, `validate_chunk_response` and the coverage proof of an empty or independent answer
//! (`tks/passes.py`, `tks/passes_independent.py`). Nothing is stored here; the callers store what comes back clean.

use crate::config::{
    CATEGORY_TYPES, ITEM_KINDS, PASS3_PARAGRAPH_MIN_SLACK, PASS3_PARAGRAPH_TOLERANCE, PASS3_ROW_TOLERANCE,
};
use crate::session::{ChunkInfo, Result, Session};
use crate::terms::validate_term;
use crate::util::{
    as_int, decimal_value, fault_type_name, find_bad_text, head_chars, int_list_repr, is_int, py_strip,
    round_half_even,
};
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, BTreeSet};
use tks_chunker::{locate, norm_ws};
use tks_core::SortDyn;
use tks_core::pyval::truthy;
use tks_engine::registry::StoreRegistry;
use tks_ontology::{json_type, py_repr, show};
use tks_textnorm::{is_alnum, lone::utf8_ok, quote_in_text};
use tks_validate::Rejection;
use tks_validate::commitments::{validate_entities_why, validate_record};
use tks_validate::extract::validate_fact;

pub const COVERAGE_KEYS: [&str; 2] = ["paragraphs_checked", "rows_checked"];
pub const IDENTITY_KEYS: [&str; 4] = ["stage", "chunk", "step", "step_token"];
const KNOWN_KEYS: [&str; 14] = [
    "facts",
    "records",
    "entities",
    "new_terms",
    "unresolved_mentions",
    "no_item",
    "paragraphs_checked",
    "rows_checked",
    "stage",
    "chunk",
    "step",
    "step_token",
    "corrections",
    "rejects",
];
const CONTENT_KEYS_NO_ITEM: [&str; 5] = ["entities", "facts", "new_terms", "records", "unresolved_mentions"];

/// What a validator returns for one answer.
#[derive(Debug, Default)]
pub struct Checked {
    /// the clean answer (`None` = rejected)
    pub clean: Option<Value>,
    pub errors: Vec<String>,
    pub warnings: Vec<String>,
    pub dropped: Vec<Value>,
}

fn unwrap_doc<'v>(sess: &Session<'_>, obj: &'v Value) -> &'v Value {
    if let Some(m) = obj.as_object()
        && m.len() == 1
        && let Some(inner) = m.get(&sess.doc_id).filter(|v| v.is_object())
    {
        return inner;
    }
    obj
}

/// The first run of decimal digits of a text (`re.search(r"\d+", s)`), converted like `int()`.
enum Digits {
    /// the text has no digit
    Absent,
    /// the number does not fit (it can name no chunk)
    Huge,
    Value(u64),
}

fn first_number(s: &str) -> Digits {
    let mut run: Vec<u32> = Vec::new();
    for c in s.chars() {
        match decimal_value(c) {
            Some(d) => run.push(d),
            None if !run.is_empty() => break,
            None => {}
        }
    }
    if run.is_empty() {
        return Digits::Absent;
    }
    let mut n: u64 = 0;
    for d in run {
        n = match n.checked_mul(10).and_then(|x| x.checked_add(u64::from(d))) {
            Some(v) => v,
            None => return Digits::Huge,
        };
    }
    Digits::Value(n)
}

/// `_norm_chunk_id(x, ids)`: `c001` for 1, "1", "chunk 1", `c001`; `None` when it names no chunk of this document.
#[must_use]
pub fn norm_chunk_id(x: &Value, ids: &[String]) -> Option<String> {
    let text = match x {
        Value::String(s) => s.clone(),
        Value::Number(_) if is_int(x) => {
            let n = as_int(x)?;
            if !(0..1_000_000).contains(&n) {
                return None;
            }
            n.to_string()
        }
        _ => return None,
    };
    let Digits::Value(n) = first_number(&text) else {
        return None;
    };
    let cid = format!("c{n:03}");
    ids.contains(&cid).then_some(cid)
}

fn lower_key(s: &str, spaces_too: bool) -> String {
    let t = py_strip(s).to_lowercase();
    let t = if spaces_too { t.replace(' ', "_") } else { t };
    t.replace('-', "_")
}

// -------------------------------------------------------------------------------------------------------------------
// pass 1
// -------------------------------------------------------------------------------------------------------------------

/// `validate_pass1(sess, obj)`.
#[allow(clippy::too_many_lines)] // one validator, ported statement for statement
pub fn validate_pass1(sess: &Session<'_>, obj: &Value) -> Result<Checked> {
    let (mut errs, mut warns): (Vec<String>, Vec<String>) = (Vec::new(), Vec::new());
    let obj = unwrap_doc(sess, obj);
    let Some(m) = obj.as_object() else {
        return Ok(Checked {
            errors: vec!["the response must be one JSON object".into()],
            ..Checked::default()
        });
    };
    let ids = sess.chunk_ids()?;
    let mut cat = m.get("category").cloned().unwrap_or(Value::Null);
    let mut ctype = m.get("category_type").cloned().unwrap_or(Value::Null);
    if let Value::Object(c) = &cat {
        if !truthy(&ctype) {
            ctype = c.get("type").cloned().unwrap_or(Value::Null);
        }
        let t = c.get("text").cloned().unwrap_or(Value::Null);
        cat = if truthy(&t) {
            t
        } else {
            c.get("label").cloned().unwrap_or(Value::Null)
        };
    }
    let cat = cat.as_str().map(norm_ws).unwrap_or_default();
    if cat.is_empty() {
        errs.push("category: free text is required".into());
    }
    let ctype = ctype.as_str().map(|s| lower_key(s, true)).unwrap_or_default();
    if !CATEGORY_TYPES.contains(&ctype.as_str()) {
        errs.push(format!(
            "category_type must be one of {}, got {}",
            CATEGORY_TYPES.join("|"),
            show(m.get("category_type").unwrap_or(&Value::Null))
        ));
    }
    let purpose = m
        .get("purpose")
        .and_then(Value::as_str)
        .map(norm_ws)
        .unwrap_or_default();
    if purpose.is_empty() {
        errs.push("purpose: one sentence is required".into());
    }
    let mut topics: Vec<Value> = Vec::new();
    match m.get("topics") {
        Some(Value::Array(list)) => {
            let chunks = sess.chunks()?;
            for (i, t) in list.iter().enumerate() {
                let name = t.get("name").and_then(Value::as_str);
                let tchunks = t
                    .get("chunks")
                    .and_then(Value::as_array)
                    .filter(|a| !a.is_empty());
                let (Some(name), Some(tchunks)) = (name.filter(|n| !norm_ws(n).is_empty()), tchunks) else {
                    errs.push(format!("topics[{i}]: needs a name and a non-empty `chunks` list"));
                    continue;
                };
                if !t.is_object() {
                    errs.push(format!("topics[{i}]: needs a name and a non-empty `chunks` list"));
                    continue;
                }
                let mut good: BTreeSet<String> = BTreeSet::new();
                for c in tchunks {
                    match norm_chunk_id(c, &ids) {
                        None => {
                            if let (Some(first), Some(last)) = (ids.first(), ids.last()) {
                                errs.push(format!(
                                    "topics[{i}]: chunk {} does not exist (chunks are {first}..{last})",
                                    show(c)
                                ));
                            } else {
                                errs.push(format!("topics[{i}]: no chunks"));
                            }
                        }
                        Some(cid) => {
                            good.insert(cid);
                        }
                    }
                }
                let spans: Vec<Value> = good
                    .iter()
                    .filter_map(|c| chunks.iter().find(|x| &x.id == c))
                    .map(|c| json!([c.own_start, c.end]))
                    .collect();
                topics.push(
                    json!({"name": norm_ws(name), "chunks": good.iter().collect::<Vec<_>>(), "spans": spans}),
                );
            }
        }
        _ => errs.push("topics must be a list of {name, chunks}".into()),
    }
    let mut terms: Vec<Value> = Vec::new();
    match m.get("key_terms") {
        Some(Value::Array(list)) => {
            for (i, t) in list.iter().enumerate() {
                let (clean, e) = validate_term(t, &sess.text, &format!("key_terms[{i}]"));
                errs.extend(e);
                if let Some(c) = clean {
                    terms.push(c);
                }
            }
        }
        _ => errs.push("key_terms must be a list (it may be empty)".into()),
    }
    let mut kinds: Vec<Value> = Vec::new();
    match m.get("expected_item_kinds") {
        Some(Value::Array(list)) => {
            for (i, e) in list.iter().enumerate() {
                let k = e
                    .get("kind")
                    .and_then(Value::as_str)
                    .map(|s| py_strip(s).to_lowercase().replace(' ', "_"))
                    .unwrap_or_default();
                let (lo, hi) = (e.get("min"), e.get("max"));
                let ints = lo.zip(hi).and_then(|(a, b)| as_int(a).zip(as_int(b)));
                if !ITEM_KINDS.contains(&k.as_str()) {
                    errs.push(format!(
                        "expected_item_kinds[{i}]: kind must be one of {}",
                        ITEM_KINDS.join("|")
                    ));
                } else if let Some((lo, hi)) = ints.filter(|&(a, b)| 0 <= a && a <= b) {
                    kinds.push(json!({"kind": k, "min": i128_json(lo), "max": i128_json(hi)}));
                } else {
                    errs.push(format!(
                        "expected_item_kinds[{i}]: min and max must be integers with 0 <= min <= max"
                    ));
                }
            }
        }
        _ => errs.push("expected_item_kinds must be a list of {kind, min, max}".into()),
    }
    let notes = match m.get("reading_notes") {
        None => String::new(),
        Some(Value::String(s)) => s.clone(),
        Some(_) => {
            errs.push("reading_notes must be a string (it may be empty)".into());
            String::new()
        }
    };
    let mut sugg: Vec<i128> = Vec::new();
    let raw_sugg = m.get("suggested_chunking").cloned().unwrap_or_else(|| json!([]));
    let raw_sugg = if raw_sugg.is_null() || raw_sugg.as_str() == Some("") {
        json!([])
    } else {
        raw_sugg
    };
    match raw_sugg.as_array().filter(|a| a.iter().all(is_int)) {
        None => {
            errs.push("suggested_chunking must be a list of integer character offsets (may be empty)".into());
        }
        Some(a) => {
            let n = i128::try_from(sess.n_chars()).unwrap_or(i128::MAX);
            let all: Vec<i128> = a.iter().filter_map(as_int).collect();
            let bad: Vec<i128> = all.iter().copied().filter(|x| !(0 < *x && *x < n)).collect();
            if !bad.is_empty() {
                warns.push(format!(
                    "suggested_chunking: ignored offsets outside the document: {}",
                    int_list_repr(&bad[..bad.len().min(5)])
                ));
            }
            let set: BTreeSet<i128> = all.into_iter().filter(|x| 0 < *x && *x < n).collect();
            sugg = set.into_iter().collect();
        }
    }
    if !errs.is_empty() {
        return Ok(Checked {
            errors: errs,
            warnings: warns,
            ..Checked::default()
        });
    }
    Ok(Checked {
        clean: Some(json!({
            "category": cat, "category_type": ctype, "purpose": purpose, "topics": topics, "key_terms": terms,
            "expected_item_kinds": kinds, "reading_notes": py_strip(&notes),
            "suggested_chunking": sugg.iter().map(|x| i128_json(*x)).collect::<Vec<_>>(),
        })),
        errors: Vec::new(),
        warnings: warns,
        dropped: Vec::new(),
    })
}

fn i128_json(x: i128) -> Value {
    i64::try_from(x).map_or_else(|_| u64::try_from(x).map_or(Value::Null, Value::from), Value::from)
}

// -------------------------------------------------------------------------------------------------------------------
// coverage proof (passes_independent)
// -------------------------------------------------------------------------------------------------------------------

/// Blocks of the chunk's own text separated by blank lines (a table chunk counts its data rows).
#[must_use]
pub fn paragraph_count(sess: &Session<'_>, c: &ChunkInfo) -> i64 {
    if c.kind == "table" {
        return i64::try_from(c.rows.len()).unwrap_or(i64::MAX);
    }
    let body: Vec<char> = sess.sl(c.own_start, c.end).chars().collect();
    let mut blocks: Vec<String> = Vec::new();
    let (mut cur, mut i) = (String::new(), 0usize);
    while i < body.len() {
        if body[i] == '\n' {
            let mut j = i + 1;
            while j < body.len() && (body[j] == ' ' || body[j] == '\t') {
                j += 1;
            }
            if j < body.len() && body[j] == '\n' {
                blocks.push(std::mem::take(&mut cur));
                i = j + 1;
                continue;
            }
        }
        cur.push(body[i]);
        i += 1;
    }
    blocks.push(cur);
    let n = blocks
        .iter()
        .filter(|b| b.chars().any(|c| c == '_' || is_alnum(c)))
        .count();
    i64::try_from(n).unwrap_or(i64::MAX)
}

/// `int(len(rows) * PASS3_ROW_TOLERANCE)`: how many rows of `rows_checked` may be missing.
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // small non-negative product
fn allowed_missing_rows(n: usize) -> usize {
    (f64::from(u32::try_from(n).unwrap_or(u32::MAX)) * PASS3_ROW_TOLERANCE) as usize
}

pub(crate) fn slack(n: i64, tol: f64, minimum: i64) -> i64 {
    // `int(round(n * tol))`
    minimum.max(round_half_even(
        f64::from(i32::try_from(n).unwrap_or(i32::MAX)) * tol,
    ))
}

/// `coverage(sess, chunk, obj)` -> `(errors, coverage dict stored with the step)`.
#[must_use]
pub fn coverage(sess: &Session<'_>, c: &ChunkInfo, obj: &Value) -> (Vec<String>, Value) {
    let mut errs = Vec::new();
    let Some(m) = obj.as_object() else {
        return (errs, json!({}));
    };
    if c.kind == "table" {
        let rows: BTreeSet<i64> = c.rows.iter().map(|r| r.n).collect();
        let (lo, hi) = (
            rows.iter().next().copied().unwrap_or(0),
            rows.iter().next_back().copied().unwrap_or(0),
        );
        let Some(raw) = m.get("rows_checked").and_then(Value::as_array) else {
            return (
                vec![format!(
                    "rows_checked is required for an independent pass 3 of a table chunk: the list of the table's own row numbers you checked ({lo}-{hi})"
                )],
                json!({}),
            );
        };
        let valid = |x: &Value| {
            as_int(x)
                .and_then(|n| i64::try_from(n).ok())
                .filter(|n| rows.contains(n))
        };
        let bad: Vec<&Value> = raw.iter().filter(|x| valid(x).is_none()).collect();
        if !bad.is_empty() {
            let shown: Vec<String> = bad
                .iter()
                .take(5)
                .map(|x| match as_int(x) {
                    Some(n) if n.abs() < 1_000_000_000 => n.to_string(),
                    _ => show(x),
                })
                .collect();
            errs.push(format!(
                "rows_checked: [{}] are not rows of this chunk ({lo}-{hi})",
                shown.join(", ")
            ));
        }
        let got: BTreeSet<i64> = raw.iter().filter_map(valid).collect();
        let allowed_missing = allowed_missing_rows(rows.len());
        let missing: Vec<i64> = rows.difference(&got).copied().collect();
        if missing.len() > allowed_missing {
            let shown: Vec<String> = missing.iter().take(12).map(ToString::to_string).collect();
            errs.push(format!(
                "you reported {} of {} rows (not reported: {}{}); check every row",
                got.len(),
                rows.len(),
                shown.join(", "),
                if missing.len() > 12 { "..." } else { "" }
            ));
        }
        return (
            errs,
            json!({"rows_checked": got.iter().collect::<Vec<_>>(), "rows_total": rows.len()}),
        );
    }
    let mm = paragraph_count(sess, c);
    let n = m
        .get("paragraphs_checked")
        .and_then(as_int_opt)
        .filter(|n| (0..=1_000_000_000).contains(n));
    let Some(n) = n else {
        return (
            vec![
                "paragraphs_checked is required for an independent pass 3: the number of paragraphs (blocks separated by blank lines) you read in this chunk, as an integer"
                    .into(),
            ],
            json!({}),
        );
    };
    let n = i64::try_from(n).unwrap_or(0);
    let sl = slack(mm, PASS3_PARAGRAPH_TOLERANCE, PASS3_PARAGRAPH_MIN_SLACK);
    let lo = if mm > 0 { 1.max(mm - sl) } else { 0 };
    if n < lo {
        errs.push(format!(
            "you reported {n} of {mm} paragraphs: read the whole chunk and report the number of paragraphs you checked (blocks separated by blank lines; accepted {lo}-{})",
            mm + sl
        ));
    } else if n > mm + sl {
        errs.push(format!(
            "you reported {n} paragraphs but the chunk has {mm} (accepted {lo}-{}): count blocks separated by blank lines in the chunk text only",
            mm + sl
        ));
    }
    (errs, json!({"paragraphs_checked": n, "paragraphs_total": mm}))
}

fn as_int_opt(v: &Value) -> Option<i128> {
    as_int(v)
}

fn proof_hint(sess: &Session<'_>, c: &ChunkInfo) -> String {
    if c.kind == "table" {
        return match (c.rows.first(), c.rows.last()) {
            (Some(a), Some(b)) => format!(
                "add \"nothing_missing\": true and \"rows_checked\": the list of the table's own row numbers ({}-{}) you checked",
                a.n, b.n
            ),
            _ => "add \"nothing_missing\": true and \"rows_checked\": [...]".into(),
        };
    }
    format!(
        "add \"nothing_missing\": true and \"paragraphs_checked\": the number of paragraphs (blocks separated by blank lines) you read in this chunk (it has {})",
        paragraph_count(sess, c)
    )
}

// -------------------------------------------------------------------------------------------------------------------
// pass 2 / 3
// -------------------------------------------------------------------------------------------------------------------

/// `shapes.problem(item, kind)` for facts and records: `None` when the stored item can be read.
pub(crate) fn problem(item: &Value, kind: &str) -> Option<String> {
    let Some(m) = item.as_object() else {
        return Some(format!("{kind} is not an object"));
    };
    let fields: &[&str] = if kind == "fact" {
        &[
            "subject",
            "predicate",
            "object",
            "object_kind",
            "object_raw",
            "valid_from",
            "valid_from_raw",
            "date_direction",
            "time_resolution",
            "assertion_mode",
            "supersedes",
            "subject_type_guess",
            "object_type_guess",
            "quote",
            "derived_from",
            "rule",
            "derive_rule",
            "stage_reason",
        ]
    } else {
        &[
            "kind",
            "text",
            "owner",
            "subject",
            "due",
            "due_raw",
            "date_direction",
            "status",
            "quote",
            "owner_dropped",
        ]
    };
    for k in fields {
        match m.get(*k) {
            None | Some(Value::Null) => {}
            Some(Value::String(s)) => {
                if !utf8_ok(s) {
                    return Some(format!(
                        "bad type: {k} is not valid Unicode text (lone surrogate)"
                    ));
                }
            }
            Some(other) => {
                return Some(format!(
                    "bad type: {k} must be a string, got {}",
                    json_type(other)
                ));
            }
        }
    }
    if let Some(src) = m.get("sources").filter(|v| !v.is_null()) {
        let ok = src
            .as_array()
            .is_some_and(|a| a.iter().all(|s| s.as_str().is_some_and(utf8_ok)));
        if !ok {
            return Some("bad type: sources must be a list of strings".into());
        }
    }
    if kind == "fact"
        && let Some(q) = m.get("qualifiers").filter(|v| truthy(v))
    {
        let ok = q.as_object().is_some_and(|o| {
            o.iter()
                .all(|(a, b)| utf8_ok(a) && b.as_str().is_some_and(utf8_ok))
        });
        if !ok {
            return Some("bad type: qualifiers must be an object of string -> string".into());
        }
    }
    None
}

/// `readable(listed(resp, key), kind)`: the position and the items of a stored list that can be read.
pub(crate) fn readable<'v>(resp: &'v Value, key: &str, kind: &str) -> Vec<(usize, &'v Value)> {
    resp.get(key)
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .enumerate()
                .filter(|(_, it)| problem(it, kind).is_none())
                .collect()
        })
        .unwrap_or_default()
}

/// `(label, kind, text, quote)` of the items of a stored pass-2 answer (`_p2_labelled`).
fn p2_labelled(p2: Option<&Value>) -> Vec<(String, Option<String>)> {
    let mut out = Vec::new();
    let Some(r) = p2.and_then(|p| p.get("response")) else {
        return out;
    };
    for (k, f) in readable(r, "facts", "fact") {
        out.push((
            format!("F{}", k + 1),
            f.get("quote").and_then(Value::as_str).map(str::to_string),
        ));
    }
    for (k, x) in readable(r, "records", "record") {
        out.push((
            format!("R{}", k + 1),
            x.get("quote").and_then(Value::as_str).map(str::to_string),
        ));
    }
    out
}

/// `row_coverage(sess, chunk, items)`: `{row number: [item labels]}` for the rows the items' quotes fall in.
fn row_coverage(
    sess: &Session<'_>,
    c: &ChunkInfo,
    items: &[(String, Option<String>)],
) -> BTreeMap<i64, Vec<String>> {
    let mut cov: BTreeMap<i64, Vec<String>> = BTreeMap::new();
    for (label, quote) in items {
        let q = norm_ws(quote.as_deref().unwrap_or(""));
        let span =
            locate(&sess.text, &q, i64::try_from(c.start).unwrap_or(0)).or_else(|| locate(&sess.text, &q, 0));
        let Some((s0, s1)) = span else {
            continue;
        };
        for r in &c.rows {
            if r.start < s1 && s0 < r.end + 1 {
                cov.entry(r.n).or_default().push(label.clone());
            }
        }
    }
    cov
}

fn in_chunk(cand: &Value, c: &ChunkInfo, ctext: &str) -> Option<String> {
    if let Some(q) = cand.get("quote").filter(|q| !q.is_null())
        && !q.is_string()
    {
        return Some(format!("bad type: quote must be a string, got {}", json_type(q)));
    }
    let q = cand
        .get("quote")
        .and_then(Value::as_str)
        .map(norm_ws)
        .unwrap_or_default();
    if q.is_empty() {
        return Some("quote is missing".into());
    }
    if !quote_in_text(&q, ctext) {
        return Some(format!(
            "quote is not a verbatim substring of this chunk ({}): {}; copy it from the CHUNK TEXT of this step",
            c.id,
            py_repr(&head_chars(&q, 70))
        ));
    }
    None
}

/// The text of a rejection the way the reference prints the exception that carried it: a `ValidationError` as its message, any
/// other exception as `Type: message`; with `value_error_plain` a `ValueError` is also printed plain (records).
pub(crate) fn rejection_text(r: &Rejection, value_error_plain: bool) -> String {
    match r {
        Rejection::Rejected(m) | Rejection::BadType(m) => m.clone(),
        Rejection::Fault(f) => {
            if value_error_plain && f.kind == tks_core::FaultKind::InvalidValue {
                f.message.clone()
            } else {
                format!("{}: {}", fault_type_name(f.kind), f.message)
            }
        }
    }
}

/// The text of a fact rejection (`str(exception)` for a validation error, `Type: message` otherwise).
pub(crate) fn rejection_message(r: &Rejection) -> String {
    rejection_text(r, false)
}

const EMPTY_KEYS: [&str; 7] = [
    "facts",
    "records",
    "entities",
    "new_terms",
    "no_item",
    "corrections",
    "rejects",
];

/// `validate_chunk_response(sess, stage, chunk, obj, drop_invalid, independent)`: the same rules `check` and `submit` apply.
/// `independent` (pass 3 of a separate reviewer session) additionally demands the coverage proof (`clean.coverage`).
#[allow(clippy::too_many_lines)] // one validator, ported statement for statement
pub fn validate_chunk_response(
    sess: &Session<'_>,
    stage: &str,
    chunk: &ChunkInfo,
    obj: &Value,
    drop_invalid: bool,
    independent: bool,
) -> Result<Checked> {
    let (mut errs, mut warns, mut dropped): (Vec<String>, Vec<String>, Vec<Value>) =
        (Vec::new(), Vec::new(), Vec::new());
    let obj = unwrap_doc(sess, obj);
    let Some(m) = obj.as_object() else {
        return Ok(Checked {
            errors: vec!["the response must be one JSON object".into()],
            ..Checked::default()
        });
    };
    if m.is_empty() {
        return Ok(Checked {
            errors: vec![format!(
                "an empty object `{{}}` is not an answer for {stage} {}: reply with the JSON object of the step (facts, records, entities, new_terms, unresolved_mentions) or, when the chunk really holds nothing to add, with the coverage proof (`nothing_missing` + paragraphs_checked / rows_checked)",
                chunk.id
            )],
            ..Checked::default()
        });
    }
    let expected = |k: &String| {
        KNOWN_KEYS.contains(&k.as_str()) && !IDENTITY_KEYS.contains(&k.as_str()) || k == "nothing_missing"
    };
    if !m.keys().any(expected) {
        return Ok(Checked {
            errors: vec![format!(
                "none of the expected keys ({}) is present",
                CONTENT_KEYS_NO_ITEM.join(", ")
            )],
            ..Checked::default()
        });
    }
    let mut extra: Vec<&String> = m
        .keys()
        .filter(|k| !KNOWN_KEYS.contains(&k.as_str()) && k.as_str() != "nothing_missing")
        .collect();
    extra.sort_dyn();
    if !extra.is_empty() {
        warns.push(format!(
            "ignored unknown keys: {}",
            extra.iter().map(|s| s.as_str()).collect::<Vec<_>>().join(", ")
        ));
    }
    let ctext = sess.ctext(chunk);
    let mut clean: Map<String, Value> = Map::new();
    for k in [
        "facts",
        "records",
        "entities",
        "new_terms",
        "unresolved_mentions",
        "no_item",
    ] {
        clean.insert(k.into(), json!([]));
    }
    let mut item_error = |msg: String, cand: &Value, errs: &mut Vec<String>| {
        if drop_invalid {
            dropped.push(json!({"error": msg, "candidate": cand}));
        } else {
            errs.push(msg);
        }
    };
    for key in [
        "facts",
        "records",
        "entities",
        "new_terms",
        "no_item",
        "unresolved_mentions",
    ] {
        if let Some(v) = m.get(key).filter(|v| !v.is_null())
            && !v.is_array()
        {
            errs.push(format!("{key} must be a list"));
        }
    }
    let reg = StoreRegistry::new(sess.store);
    let mut kept_facts: Vec<Value> = Vec::new();
    for (i, f) in m
        .get("facts")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .enumerate()
    {
        let mut e = if f.is_object() {
            in_chunk(f, chunk, &ctext)
        } else {
            Some("fact is not an object".to_string())
        };
        if e.is_none() {
            if let Err(r) = validate_fact(f, &sess.text, &sess.meta, &reg) {
                e = Some(rejection_text(&r, false));
            }
            reg.check()?;
        }
        match e {
            Some(msg) => item_error(format!("facts[{i}]: {msg}"), f, &mut errs),
            None => kept_facts.push(f.clone()),
        }
    }
    let mut unverified: Vec<String> = Vec::new();
    let mut kept_records: Vec<Value> = Vec::new();
    let meta_text = sess
        .chunking()?
        .value
        .get("meta_text")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let hdr_text = tks_owner_rule::metadata_header_text(&sess.text, &meta_text, 40);
    for (i, r) in m
        .get("records")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .enumerate()
    {
        let mut e = if r.is_object() {
            in_chunk(r, chunk, &ctext)
        } else {
            Some("record is not an object".to_string())
        };
        let mut rec = r.clone();
        if e.is_none() {
            match validate_record(r, &sess.text, &sess.meta, &reg, Some(&ctext), &hdr_text) {
                Ok(vr) => {
                    if vr.owner_unverified && truthy(&vr.owner_dropped) {
                        if let Some(d) = vr.owner_dropped.as_str() {
                            unverified.push(d.to_string());
                        }
                        if let Some(rm) = rec.as_object_mut() {
                            rm.insert("owner".into(), Value::Null);
                            rm.insert("owner_unverified".into(), Value::Bool(true));
                            rm.insert("owner_dropped".into(), vr.owner_dropped.clone());
                        }
                    }
                }
                Err(rej) => e = Some(rejection_text(&rej, true)),
            }
            reg.check()?;
        }
        match e {
            Some(msg) => item_error(format!("records[{i}]: {msg}"), r, &mut errs),
            None => kept_records.push(rec),
        }
    }
    if !unverified.is_empty() {
        let mut names: Vec<String> = unverified.clone();
        names.sort_dyn();
        names.dedup();
        warns.push(format!(
            "{} record owner(s) not found in this chunk's text were set to null and flagged owner_unverified: {}",
            unverified.len(),
            names.iter().take(6).cloned().collect::<Vec<_>>().join(", ")
        ));
    }
    clean.insert("facts".into(), Value::Array(kept_facts));
    clean.insert("records".into(), Value::Array(kept_records));
    if let Some(Value::Array(_)) = m.get("entities") {
        let mut why = Vec::new();
        match validate_entities_why(m.get("entities"), &ctext, &mut why) {
            Ok((kept, n_dropped)) => {
                clean.insert("entities".into(), Value::Array(kept));
                if n_dropped > 0 {
                    let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
                    for w in &why {
                        *counts.entry(w.reason).or_insert(0) += 1;
                    }
                    warns.push(format!(
                        "{n_dropped} entity entr{} dropped (quote missing or not verbatim in this chunk) [{}]",
                        if n_dropped == 1 { "y" } else { "ies" },
                        counts.iter().map(|(k, n)| format!("{k}={n}")).collect::<Vec<_>>().join(", ")
                    ));
                }
            }
            Err(b) => errs.push(b.message),
        }
    }
    let mut kept_terms: Vec<Value> = Vec::new();
    for (i, t) in m
        .get("new_terms")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .enumerate()
    {
        let (c, e) = validate_term(t, &ctext, &format!("new_terms[{i}]"));
        match c {
            Some(c) => kept_terms.push(c),
            None => {
                for msg in e {
                    item_error(msg, t, &mut errs);
                }
            }
        }
    }
    clean.insert("new_terms".into(), Value::Array(kept_terms));
    if let Some(Value::Array(list)) = m.get("unresolved_mentions") {
        let kept: Vec<Value> = list
            .iter()
            .filter(|x| x.as_str().is_some_and(|s| !py_strip(s).is_empty() && utf8_ok(s)))
            .cloned()
            .collect();
        clean.insert("unresolved_mentions".into(), Value::Array(kept));
    }
    let facts_c = clean.get("facts").cloned().unwrap_or_default();
    let records_c = clean.get("records").cloned().unwrap_or_default();

    if chunk.kind == "table" && stage == "pass3" {
        let valid_rows: BTreeSet<i64> = chunk.rows.iter().map(|r| r.n).collect();
        let (lo, hi) = (
            valid_rows.iter().next().copied().unwrap_or(0),
            valid_rows.iter().next_back().copied().unwrap_or(0),
        );
        let mut no_item: BTreeMap<i64, String> = BTreeMap::new();
        for (i, x) in m
            .get("no_item")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .enumerate()
        {
            let row = x.get("row");
            let reason = x
                .get("reason")
                .and_then(Value::as_str)
                .map(norm_ws)
                .unwrap_or_default();
            let row_n = row
                .and_then(as_int)
                .and_then(|n| i64::try_from(n).ok())
                .filter(|n| valid_rows.contains(n));
            match row_n {
                None => errs.push(format!(
                    "no_item[{i}]: row {} is not a row of this chunk ({lo}-{hi})",
                    row.map_or_else(|| "None".to_string(), show)
                )),
                Some(n) if reason.is_empty() => errs.push(format!("no_item[{i}]: row {n} needs a reason")),
                Some(n) => {
                    no_item.insert(n, reason);
                }
            }
        }
        clean.insert(
            "no_item".into(),
            Value::Array(
                no_item
                    .iter()
                    .map(|(r, s)| json!({"row": r, "reason": s}))
                    .collect(),
            ),
        );
        let p2 = sess.load_resp("pass2", &chunk.id);
        let mut items = p2_labelled(p2.as_ref());
        for f in facts_c.as_array().into_iter().flatten() {
            items.push((
                "new".into(),
                f.get("quote").and_then(Value::as_str).map(str::to_string),
            ));
        }
        for r in records_c.as_array().into_iter().flatten() {
            items.push((
                "new".into(),
                r.get("quote").and_then(Value::as_str).map(str::to_string),
            ));
        }
        let mut covered: BTreeSet<i64> = row_coverage(sess, chunk, &items).keys().copied().collect();
        covered.extend(no_item.keys().copied());
        let missing: Vec<String> = valid_rows.difference(&covered).map(ToString::to_string).collect();
        if !missing.is_empty() {
            errs.push(format!(
                "table rows not covered: {} - add a record whose quote lies in the row, or list it in `no_item` with a reason",
                missing.join(", ")
            ));
        }
    } else if m.get("no_item").is_some_and(truthy) {
        warns.push("no_item is only used for table chunks in pass 3; ignored".into());
    }
    if independent && stage == "pass3" {
        // XF-7: the reviewer's corrections and rejects of the listed pass-2 items
        let reg = StoreRegistry::new(sess.store);
        let (corr, rej, edit_problems) = crate::review::validate_edits(sess, chunk, m, &ctext, &reg);
        errs.extend(edit_problems);
        if !corr.is_empty() {
            clean.insert("corrections".into(), Value::Array(corr));
        }
        if !rej.is_empty() {
            clean.insert("rejects".into(), Value::Array(rej));
        }
    } else if crate::review::EDIT_KEYS.iter().any(|k| m.contains_key(*k)) {
        warns.push("corrections / rejects are only used by an independent review (pass 3 of another session); ignored".into());
    }
    let empty = !EMPTY_KEYS.iter().any(|k| {
        clean
            .get(*k)
            .and_then(Value::as_array)
            .is_some_and(|a| !a.is_empty())
    });
    if independent && stage == "pass3" {
        let (cerrs, cov) = coverage(sess, chunk, obj);
        errs.extend(cerrs);
        clean.insert("coverage".into(), cov);
    } else if empty && errs.is_empty() {
        // an answer with nothing in it proves nothing: it is accepted only together with the coverage proof of the step
        let (cerrs, cov) = coverage(sess, chunk, obj);
        if let Some(first) = cerrs.first() {
            errs.push(format!(
                "empty answer for {stage} {} not accepted: {}. An answer without any item is accepted only with the coverage proof showing you read the chunk: {}",
                chunk.id,
                first.replace("for an independent pass 3", "for an empty answer"),
                proof_hint(sess, chunk)
            ));
        } else {
            clean.insert("coverage".into(), cov);
        }
    } else if COVERAGE_KEYS.iter().any(|k| m.contains_key(*k)) {
        warns.push(
            "paragraphs_checked / rows_checked are only used for an empty answer or an independent pass 3 (--pass 3); ignored".into(),
        );
    }
    if !errs.is_empty() {
        return Ok(Checked {
            errors: errs,
            warnings: warns,
            dropped,
            clean: None,
        });
    }
    Ok(Checked {
        clean: Some(Value::Object(clean)),
        errors: Vec::new(),
        warnings: warns,
        dropped,
    })
}

/// `find_bad_text` of the whole answer (a lone surrogate anywhere is refused before the validators run).
#[must_use]
pub fn bad_text(obj: &Value) -> Option<String> {
    find_bad_text(obj, "the answer", 0)
}

/// `readable(listed(resp, key), "term")`: the position and the entries of a stored list of terms that can be read.
pub fn term_items<'v>(resp: &'v Value, key: &str) -> Vec<(usize, &'v Value)> {
    let ok = |t: &Value| -> bool {
        let Some(m) = t.as_object() else {
            return false;
        };
        for k in [
            "term",
            "kind_guess",
            "definition",
            "definition_form",
            "expansion",
            "quote",
        ] {
            match m.get(k) {
                None | Some(Value::Null) => {}
                Some(Value::String(s)) if utf8_ok(s) => {}
                _ => return false,
            }
        }
        m.get("term")
            .and_then(Value::as_str)
            .is_some_and(|t| !py_strip(t).is_empty())
    };
    resp.get(key)
        .and_then(Value::as_array)
        .map(|a| a.iter().enumerate().filter(|(_, t)| ok(t)).collect())
        .unwrap_or_default()
}
