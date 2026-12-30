//! rustK adapters (stream `k`): see NOTES-K. Same fixed signature as the other adapter files.
#![allow(clippy::unnecessary_wraps)]

use serde_json::Value;
use serde_json::json;
use tks_core::{Fault, FaultKind};

pub type Adapter = fn(&Value) -> Result<Value, Fault>;

/// `(function id, adapter)` of every function of this file.
pub const ADAPTERS: &[(&str, Adapter)] = &[
    ("ontology.recency_first", o_recency_first),
    ("passes_reconcile.merge_facts", e_merge_facts),
    ("derive.project", e_derive_project),
];

#[must_use]
pub fn lookup(function: &str) -> Option<Adapter> {
    ADAPTERS.iter().find(|(f, _)| *f == function).map(|(_, a)| *a)
}

fn o_recency_first(i: &Value) -> Result<Value, Fault> {
    let pid = i
        .get("predicate")
        .and_then(Value::as_str)
        .ok_or_else(|| Fault::new(FaultKind::MissingKey, "'predicate'"))?;
    Ok(
        json!({"known": tks_ontology::predicate(pid).is_some(), "recency_first": tks_ontology::is_recency_first(pid)}),
    )
}

fn req_str<'a>(i: &'a Value, key: &str) -> Result<&'a str, Fault> {
    i.get(key)
        .ok_or_else(|| Fault::new(FaultKind::MissingKey, format!("'{key}'")))?
        .as_str()
        .ok_or_else(|| Fault::invalid_type(format!("{key}: expected str")))
}

/// `PassConfig()` chunking of `text`, as the chunk objects of `chunks.json`.
fn chunks_of(text: &str, config: &Value) -> Result<Vec<Value>, Fault> {
    let cfg = tks_tasks::PassConfig::default().with_overrides(config);
    let plan = tks_chunker::chunk_document(text, &cfg.chunk_config(), &[]);
    let v = serde_json::to_value(&plan).map_err(|e| Fault::new(FaultKind::Other, e.to_string()))?;
    Ok(v.get("chunks")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default())
}

/// `adapters2.rl_merge`: chunk the text with the config, reconcile the stored answers (the registry `{surface lower case: entity
/// id}` resolves subjects and objects), show the facts. The two tdate2 stats are shown only when not 0.
fn e_merge_facts(i: &Value) -> Result<Value, Fault> {
    let text = req_str(i, "text")?;
    let chunks = chunks_of(text, i.get("config").unwrap_or(&Value::Null))?;
    let stored: Vec<Value> = i
        .get("stored")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let registry: std::collections::BTreeMap<String, String> = i
        .get("registry")
        .and_then(Value::as_object)
        .map(|m| {
            m.iter()
                .filter_map(|(k, v)| v.as_str().map(|e| (tks_textnorm::casefold(k), e.to_string())))
                .collect()
        })
        .unwrap_or_default();
    let resolve = |s: &str| registry.get(&tks_textnorm::casefold(s)).cloned();
    let resolver: Option<tks_passes::reconcile::Resolver<'_>> =
        if registry.is_empty() { None } else { Some(&resolve) };
    let out = tks_passes::reconcile::reconcile(text, &chunks, &stored, i.get("meta"), resolver);
    let keep = [
        "subject",
        "predicate",
        "object",
        "sources",
        "conflict",
        "conflict_with",
        "pass",
        "assertion_mode",
        "related_subject",
        "evidence_quotes",
    ];
    let facts: Vec<Value> = out
        .facts()
        .iter()
        .map(|f| {
            Value::Object(
                keep.iter()
                    .filter_map(|k| f.get(*k).map(|v| ((*k).to_string(), v.clone())))
                    .collect(),
            )
        })
        .collect();
    let base = [
        "input_facts",
        "output_facts",
        "exact_duplicates_dropped",
        "near_duplicates_merged",
        "conflict_items",
    ];
    let extra = ["related_subject_items", "merged_with_evidence"];
    let stats: serde_json::Map<String, Value> = out.value["stats"]
        .as_object()
        .map(|m| {
            m.iter()
                .filter(|(k, v)| {
                    base.contains(&k.as_str()) || (extra.contains(&k.as_str()) && tks_core::pyval::truthy(v))
                })
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect()
        })
        .unwrap_or_default();
    Ok(json!({"facts": facts, "stats": stats}))
}

/// `adapters2.td_derive`: `{text, meta, records, rule_version?}` -> `{rule_version, facts [{subject, predicate, object, rule,
/// version}], skipped (sorted)}`. A record without `sources` gets the chunk its quote lies in.
fn e_derive_project(i: &Value) -> Result<Value, Fault> {
    let text = req_str(i, "text")?;
    let chunks = chunks_of(text, &Value::Null)?;
    let meta = i
        .get("meta")
        .ok_or_else(|| Fault::new(FaultKind::MissingKey, "'meta'"))?;
    let mut records = Vec::new();
    for r in i
        .get("records")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
    {
        let mut r = r;
        if !r.get("sources").is_some_and(tks_core::pyval::truthy) {
            let quote = r.get("quote").and_then(Value::as_str).unwrap_or("");
            let (pos, _) = tks_chunker::locate(text, quote, 0)
                .ok_or_else(|| Fault::new(FaultKind::Other, "quote not located"))?;
            let cid = chunks
                .iter()
                .find(|c| {
                    let at = |k: &str| {
                        usize::try_from(c.get(k).and_then(Value::as_u64).unwrap_or(0)).unwrap_or(usize::MAX)
                    };
                    at("start") <= pos && pos < at("end").saturating_add(1)
                })
                .and_then(|c| c.get("id").and_then(Value::as_str))
                .ok_or_else(|| Fault::new(FaultKind::Other, "no chunk"))?
                .to_string();
            r["sources"] = json!([format!("pass2:{cid}")]);
        }
        records.push(r);
    }
    let version = i.get("rule_version").and_then(Value::as_i64);
    let res = tks_passes::derive::with_rule_version(version, || {
        tks_passes::derive::derive(
            text,
            meta,
            &chunks,
            &Value::Array(records),
            &json!([]),
            Some(&json!([])),
            None,
        )
    });
    let facts: Vec<Value> = res
        .facts
        .iter()
        .map(|f| {
            json!({"subject": f.get("subject"), "predicate": f.get("predicate"), "object": f.get("object"),
                   "rule": f.get("rule"), "version": f.get("derive_rule_version")})
        })
        .collect();
    let skipped: std::collections::BTreeMap<&String, &Value> = res.skipped.iter().collect();
    Ok(json!({"rule_version": res.rule_version, "facts": facts, "skipped": skipped}))
}
