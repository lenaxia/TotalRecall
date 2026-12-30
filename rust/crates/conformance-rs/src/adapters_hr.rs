//! rustH adapters (role r): the pure read-side functions `search.*` and `doccat.*` of `tks-search`. The shape of every input and
//! output is the Python adapter in `conformance/runner/adapters2.py` (`se_*`, `dc_*`); scores are `*_q4` integers.

// every adapter has the fixed signature `fn(&Value) -> Result<Value, Fault>`, also those that cannot fail
#![allow(clippy::unnecessary_wraps)]

use serde_json::{Value, json};
use tks_core::numeric::quantise;
use tks_core::{Fault, FaultKind};
use tks_search::corpus::{RankRow, avgdl_of, idf_of, part_of, rank_rows};
use tks_search::{args, doccat, query, tokens};

pub type Adapter = fn(&Value) -> Result<Value, Fault>;

/// `(function id, adapter)` of every function of this file.
pub const ADAPTERS: &[(&str, Adapter)] = &[
    ("search.tokenize", s_tokenize),
    ("search.stem", s_stem),
    ("search.parse_query", s_parse_query),
    ("search.expand_query", s_expand_query),
    ("search.part", s_part),
    ("search.rank", s_rank),
    ("search.window", s_window),
    ("search.overdue", s_overdue),
    ("search.as_set", s_as_set),
    ("search.check_date", s_check_date),
    ("search.check_limit", s_check_limit),
    ("search.check_offset", s_check_offset),
    ("doccat.head_of", d_head_of),
    ("doccat.title_matches", d_title_matches),
    ("doccat.doc_key", d_doc_key),
];

#[must_use]
pub fn lookup(function: &str) -> Option<Adapter> {
    ADAPTERS.iter().find(|(f, _)| *f == function).map(|(_, a)| *a)
}

// --------------------------------------------------------------------------------------------- input decoding

use tks_core::pyval::py_type_name as type_name;

fn bad_type(key: &str, want: &str, got: &Value) -> Fault {
    Fault::invalid_type(format!("{key}: expected {want}, got {}", type_name(got)))
}

/// `i[key]`: absent is `missing_key`.
fn req<'a>(i: &'a Value, key: &str) -> Result<&'a Value, Fault> {
    i.get(key)
        .ok_or_else(|| Fault::new(FaultKind::MissingKey, format!("'{key}'")))
}

fn req_str(i: &Value, key: &str) -> Result<String, Fault> {
    match req(i, key)? {
        Value::String(s) => Ok(s.clone()),
        other => Err(bad_type(key, "str", other)),
    }
}

use tks_core::pyval::truthy;

/// `x or ""` where the result is then used as a string: a falsy value is `""`, another non-string a `TypeError`.
fn text_or_empty(v: Option<&Value>, key: &str) -> Result<String, Fault> {
    match v {
        None | Some(Value::Null) => Ok(String::new()),
        Some(Value::String(s)) => Ok(s.clone()),
        Some(other) if !truthy(other) => Ok(String::new()),
        Some(other) => Err(bad_type(key, "str", other)),
    }
}

/// An optional string (absent or null is `None`).
fn opt_str(i: &Value, key: &str) -> Result<Option<String>, Fault> {
    match i.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => Ok(Some(s.clone())),
        Some(other) => Err(bad_type(key, "str or None", other)),
    }
}

fn req_int(i: &Value, key: &str) -> Result<i64, Fault> {
    match req(i, key)? {
        Value::Number(n) if !n.is_f64() => n
            .as_i64()
            .ok_or_else(|| Fault::out_of_range(format!("{key} does not fit in 64 bits"))),
        Value::Bool(b) => Ok(i64::from(*b)),
        other => Err(bad_type(key, "int", other)),
    }
}

fn q4(x: f64) -> Result<Value, Fault> {
    let n = quantise(x, 4)?;
    i64::try_from(n)
        .map(|v| json!(v))
        .map_err(|_| Fault::out_of_range("score"))
}

fn str_list(v: &Value, key: &str) -> Result<Vec<String>, Fault> {
    match v {
        Value::Array(a) => a
            .iter()
            .map(|x| match x {
                Value::String(s) => Ok(s.clone()),
                other => Err(bad_type(key, "str", other)),
            })
            .collect(),
        other => Err(bad_type(key, "list", other)),
    }
}

// --------------------------------------------------------------------------------------------- tokens and query

fn s_tokenize(i: &Value) -> Result<Value, Fault> {
    Ok(json!(tokens::tokenize(&text_or_empty(
        Some(req(i, "text")?),
        "text"
    )?)))
}

fn s_stem(i: &Value) -> Result<Value, Fault> {
    Ok(json!(tokens::stem(&req_str(i, "token")?)))
}

fn parsed_json(p: &query::Parsed) -> Value {
    json!({
        "units": p.units.iter().map(|u| json!({
            "text": u.raw,
            "alternatives": u.alts.iter().map(|a| json!(a.stems)).collect::<Vec<_>>(),
            "modes": u.alts.iter().map(|a| if a.all_of { "all" } else { "phrase" }).collect::<Vec<_>>(),
        })).collect::<Vec<_>>(),
        "excluded": p.excluded,
    })
}

fn s_parse_query(i: &Value) -> Result<Value, Fault> {
    let text = text_or_empty(Some(req(i, "text")?), "text")?;
    Ok(parsed_json(&query::parse_query(&text)))
}

/// `RegistryView(registry)`: records `{entity_id, name, aliases?}`.
fn registry_of(v: &Value) -> Result<query::RegistryView, Fault> {
    let Value::Array(entities) = v else {
        return Err(bad_type("registry", "list", v));
    };
    let mut rows = Vec::with_capacity(entities.len());
    for e in entities {
        let aliases = match e.get("aliases") {
            None => Vec::new(),
            Some(a) => str_list(a, "aliases")?,
        };
        rows.push((req_str(e, "entity_id")?, req_str(e, "name")?, aliases));
    }
    Ok(query::RegistryView::new(&rows))
}

fn s_expand_query(i: &Value) -> Result<Value, Fault> {
    let reg = registry_of(req(i, "registry")?)?;
    let text = text_or_empty(Some(req(i, "text")?), "text")?;
    let mut p = query::parse_query(&text);
    query::expand_units(&mut p, &reg);
    Ok(parsed_json(&p))
}

// --------------------------------------------------------------------------------------------- scoring

fn s_part(i: &Value) -> Result<Value, Fault> {
    let (n_rows, total_dl) = (req_int(i, "n_rows")?, req_int(i, "total_dl")?);
    let (df, tf, dl) = (req_int(i, "df")?, req_int(i, "tf")?, req_int(i, "dl")?);
    let avgdl = avgdl_of(total_dl, n_rows);
    let idf = idf_of(n_rows, df)?;
    let part = part_of(tf, dl, avgdl, idf)?;
    Ok(json!({"avgdl_q4": q4(avgdl)?, "idf_q4": q4(idf)?, "part_q4": q4(part)?}))
}

fn rank_row_of(v: &Value) -> Result<RankRow, Fault> {
    let field = |key: &str| -> Result<Vec<String>, Fault> {
        match v.get(key) {
            None => Ok(Vec::new()),
            Some(Value::Array(a)) => a.iter().map(|x| text_or_empty(Some(x), key)).collect(),
            Some(other) => Err(bad_type(key, "list", other)),
        }
    };
    Ok(RankRow {
        kind: req_str(v, "kind")?,
        id: req_str(v, "id")?,
        body: field("body")?,
        entity: field("entity")?,
        title: field("title")?,
        context: field("context")?,
    })
}

fn s_rank(i: &Value) -> Result<Value, Fault> {
    let Value::Array(rows) = req(i, "rows")? else {
        return Err(bad_type("rows", "list", req(i, "rows")?));
    };
    let rows = rows.iter().map(rank_row_of).collect::<Result<Vec<_>, _>>()?;
    let query = req_str(i, "query")?;
    let mode = match i.get("match") {
        None => "auto".to_string(),
        Some(Value::String(s)) => s.clone(),
        Some(other) => return Err(bad_type("match", "str", other)),
    };
    let registry = match i.get("registry") {
        Some(r) if truthy(r) => Some(registry_of(r)?),
        _ => None,
    };
    let ranked = rank_rows(&rows, &query, &mode, registry.as_ref())?;
    let mut out = Vec::with_capacity(ranked.len());
    for r in ranked {
        let score = i64::try_from(r.score_q4).map_err(|_| Fault::out_of_range("score"))?;
        out.push(json!({"id": r.id, "kind": r.kind, "score_q4": score, "complete": r.complete}));
    }
    Ok(Value::Array(out))
}

// --------------------------------------------------------------------------------------------- filters and checks

fn s_window(i: &Value) -> Result<Value, Fault> {
    let (due, end) = (opt_str(i, "due")?, opt_str(i, "due_end")?);
    let (after, before) = (opt_str(i, "after")?, opt_str(i, "before")?);
    Ok(json!(args::overlaps_window(
        due.as_deref(),
        end.as_deref(),
        after.as_deref(),
        before.as_deref()
    )))
}

fn s_overdue(i: &Value) -> Result<Value, Fault> {
    let as_of = req_str(i, "as_of")?;
    let (status, due, end) = (opt_str(i, "status")?, opt_str(i, "due")?, opt_str(i, "due_end")?);
    Ok(json!(args::is_overdue(
        status.as_deref(),
        due.as_deref(),
        end.as_deref(),
        &as_of
    )))
}

fn s_as_set(i: &Value) -> Result<Value, Fault> {
    let name = req_str(i, "name")?;
    let allowed = match i.get("allowed") {
        None | Some(Value::Null) => None,
        Some(Value::Array(a)) => Some(a.iter().map(args::py_str).collect::<Vec<_>>()),
        Some(other) => return Err(bad_type("allowed", "list", other)),
    };
    let r = args::as_set(&name, i.get("value").unwrap_or(&Value::Null), allowed.as_deref())?;
    Ok(r.map_or(Value::Null, |s| json!(s.into_iter().collect::<Vec<_>>())))
}

fn s_check_date(i: &Value) -> Result<Value, Fault> {
    let name = req_str(i, "name")?;
    Ok(args::check_date(&name, i.get("value").unwrap_or(&Value::Null))?.map_or(Value::Null, |s| json!(s)))
}

fn s_check_limit(i: &Value) -> Result<Value, Fault> {
    let limit = i.get("limit").unwrap_or(&Value::Null);
    let default = i
        .get("default")
        .cloned()
        .unwrap_or_else(|| json!(args::DEFAULT_LIMIT));
    if limit.is_null() {
        return Ok(default);
    }
    // the default only matters for an absent limit, which the typed check handles with its own default
    Ok(json!(args::check_limit(limit, args::DEFAULT_LIMIT)?))
}

fn s_check_offset(i: &Value) -> Result<Value, Fault> {
    Ok(json!(args::check_offset(
        i.get("offset").unwrap_or(&Value::Null)
    )?))
}

// --------------------------------------------------------------------------------------------- doccat

fn d_head_of(i: &Value) -> Result<Value, Fault> {
    let (title, source_type) = doccat::head_of(&req_str(i, "text")?);
    Ok(json!({"title": title, "source_type": source_type}))
}

fn d_title_matches(i: &Value) -> Result<Value, Fault> {
    let query = req_str(i, "query")?;
    let title = opt_str(i, "title")?;
    Ok(json!(doccat::title_matches(
        title.as_deref(),
        &tokens::tokenize(&query)
    )))
}

fn d_doc_key(i: &Value) -> Result<Value, Fault> {
    let doc = opt_str(i, "doc")?;
    Ok(json!(doccat::doc_key(doc.as_deref())))
}
