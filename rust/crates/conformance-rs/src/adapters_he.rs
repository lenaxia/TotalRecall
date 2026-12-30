//! rustH adapters (role e): the due3 functions (`dates.resolve_week_of`, `due_resolve.*`, `layouts.parse_trailing_sections`,
//! `owner_fix.analyse_doc`). The decoding follows `conformance/runner/adapters2.py` (section due3).

use crate::adapters::Adapter;
use serde_json::{Value, json};
use tks_chunker::correspondence::correspondence_blocks;
use tks_chunker::layouts::parse_trailing_sections;
use tks_core::Fault;
use tks_ontology::truthy;
use tks_owner_rule::analyse::{ChunkSpan, analyse_doc};
use tks_owner_rule::due_resolve::{apply_fixes, decide, find_phrases, info_from_resolve};
use tks_owner_rule::fix_key;

macro_rules! dates_adapters {
    ($($id:literal),* $(,)?) => {
        const DATES: &[(&str, Adapter)] = &[
            $(($id, |i| tks_dates::adapt::call($id, i).unwrap_or_else(|| Err(Fault::missing_key($id))))),*
        ];
    };
}

dates_adapters!("dates.resolve_week_of");

const ADAPTERS: &[(&str, Adapter)] = &[
    ("due_resolve.find_phrases", dr_find_phrases),
    ("due_resolve.decide", dr_decide),
    ("due_resolve.apply_fixes", dr_apply_fixes),
    ("due_resolve.info_from_resolve", dr_info_from_resolve),
    ("layouts.parse_trailing_sections", ly_parse_trailing_sections),
    ("owner_fix.analyse_doc", of_analyse_doc),
];

#[must_use]
pub fn lookup(function: &str) -> Option<Adapter> {
    DATES
        .iter()
        .chain(ADAPTERS)
        .find(|(f, _)| *f == function)
        .map(|(_, a)| *a)
}

use tks_core::pyval::py_type_name as type_name;

fn required<'a>(i: &'a Value, key: &str) -> Result<&'a Value, Fault> {
    i.get(key).ok_or_else(|| Fault::missing_key(key.to_string()))
}

fn required_str<'a>(i: &'a Value, key: &str) -> Result<&'a str, Fault> {
    match required(i, key)? {
        Value::String(s) => Ok(s),
        other => Err(Fault::invalid_type(format!(
            "{key}: expected str, got {}",
            type_name(other)
        ))),
    }
}

/// `layouts.parse_trailing_sections(text)` as the adapter of the reference prints it.
fn ly_parse_trailing_sections(i: &Value) -> Result<Value, Fault> {
    let text = required_str(i, "text")?;
    Ok(Value::Array(
        parse_trailing_sections(text)
            .iter()
            .map(|s| {
                json!({
                    "header": s.header,
                    "confidence": s.confidence,
                    "n_tails": s.n_tails,
                    "ratio_q2": (s.ratio * 100.0).round_ties_even(),
                    "items": s.items.iter().map(|it| json!({
                        "text": it.text, "owner": it.owner, "due": it.due, "has_tail": it.has_tail,
                    })).collect::<Vec<_>>(),
                })
            })
            .collect(),
    ))
}

#[allow(clippy::unnecessary_wraps)] // the adapter signature
fn dr_find_phrases(i: &Value) -> Result<Value, Fault> {
    let null = Value::Null;
    let relaxed = i.get("relaxed").is_some_and(truthy);
    Ok(Value::Array(
        find_phrases(i.get("text").unwrap_or(&null), relaxed)
            .iter()
            .map(tks_owner_rule::due_resolve::Phrase::to_value)
            .collect(),
    ))
}

/// `due_resolve.decide` for the record whose quote is `needle` in `text` (`meeting`: a meeting summary; `due`, `due_raw` as given).
fn dr_decide(i: &Value) -> Result<Value, Fault> {
    let null = Value::Null;
    let text = required_str(i, "text")?;
    let needle = required_str(i, "needle")?;
    let (s, e, found) = crate::adapters_ho::span_of_needle(text, needle);
    let span = found.then_some((s, e));
    let meeting = i.get("meeting").is_some_and(truthy);
    let meta_in = i.get("meta").unwrap_or(&null);
    let blocks = if meeting {
        Vec::new()
    } else {
        correspondence_blocks(text, meta_in)
    };
    let rec = json!({"kind": "action", "text": "x", "quote": needle,
                     "due": i.get("due").unwrap_or(&null), "due_raw": i.get("due_raw").unwrap_or(&null)});
    let meta = if truthy(meta_in) {
        meta_in.clone()
    } else {
        json!({})
    };
    decide(&rec, span, &blocks, meeting, &meta, "")
}

/// The fixes of a case: a fix with `for: n` gets the key of record n (unless it names one).
fn fixes_with_keys(i: &Value, recs: &[Value]) -> Result<Vec<Value>, Fault> {
    let mut out = Vec::new();
    for f in required(i, "fixes")?.as_array().map_or(&[][..], Vec::as_slice) {
        let Some(m) = f.as_object().filter(|m| m.contains_key("for")) else {
            out.push(f.clone());
            continue;
        };
        let mut g = m.clone();
        let target = g.remove("for");
        if !g.contains_key("key") {
            let n = target
                .as_ref()
                .and_then(Value::as_u64)
                .and_then(|n| usize::try_from(n).ok())
                .ok_or_else(|| Fault::invalid_type("for: expected an index"))?;
            let rec = recs
                .get(n)
                .ok_or_else(|| Fault::invalid_value("for: out of range"))?;
            g.insert("key".into(), json!(fix_key(rec)?));
        }
        out.push(Value::Object(g));
    }
    Ok(out)
}

fn dr_apply_fixes(i: &Value) -> Result<Value, Fault> {
    let mut recs: Vec<Value> = required(i, "records")?.as_array().cloned().unwrap_or_default();
    let fixes = fixes_with_keys(i, &recs)?;
    let counts = apply_fixes(&mut recs, &fixes, None, "", true)?;
    Ok(json!({"counts": counts.to_value(), "records": recs}))
}

#[allow(clippy::unnecessary_wraps)] // the adapter signature
fn dr_info_from_resolve(i: &Value) -> Result<Value, Fault> {
    let null = Value::Null;
    Ok(
        match info_from_resolve(i.get("dr").unwrap_or(&null), i.get("due").unwrap_or(&null)) {
            None => Value::Null,
            Some((iso, info, flag)) => json!({"iso": iso, "info": info, "flag": flag}),
        },
    )
}

/// `owner_fix.analyse_doc` on a document cut into chunks at `cuts`: the `layout` fixes (patch, old values) and the counts.
fn of_analyse_doc(i: &Value) -> Result<Value, Fault> {
    let text = required_str(i, "text")?;
    let n = text.chars().count();
    let mut bounds = vec![0usize];
    for c in i
        .get("cuts")
        .and_then(Value::as_array)
        .map_or(&[][..], Vec::as_slice)
    {
        bounds.push(
            c.as_u64()
                .and_then(|c| usize::try_from(c).ok())
                .ok_or_else(|| Fault::invalid_type("cuts: expected integers"))?,
        );
    }
    bounds.push(n);
    let chunks: Vec<ChunkSpan> = bounds
        .iter()
        .zip(bounds.iter().skip(1))
        .enumerate()
        .map(|(k, (a, b))| ChunkSpan {
            id: format!("c{:03}", k + 1),
            start: *a,
            end: *b,
        })
        .collect();
    let recs: Vec<Value> = required(i, "records")?.as_array().cloned().unwrap_or_default();
    let meta = json!({"date": "2026-03-02"});
    let found = analyse_doc(text, &chunks, &meta, &recs, None)?;
    let mut keys = std::collections::BTreeMap::new();
    for (k, r) in recs.iter().enumerate() {
        keys.insert(fix_key(r)?, k);
    }
    let null = Value::Null;
    let fixes: Vec<Value> = found
        .fixes
        .iter()
        .map(|f| {
            let key = f.get("key").and_then(Value::as_str).unwrap_or("");
            json!({"record": keys.get(key), "kind": f.get("kind"), "chunk": f.get("chunk"),
                   "patch": f.get("patch").unwrap_or(&null), "old": f.get("old").unwrap_or(&null)})
        })
        .collect();
    Ok(
        json!({"sections": found.sections, "items": found.items, "mapped": found.mapped, "corrected": found.corrected,
              "unverified": found.unverified, "fixes": fixes}),
    )
}
