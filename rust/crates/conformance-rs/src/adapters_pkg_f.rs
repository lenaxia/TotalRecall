//! R-1 port package (f) adapters: the conformance functions package f ports.
//! Registered FIRST in `adapters::lookup`, so an entry here replaces an M7 adapter of the same function id. Same fixed signature as the
//! other adapter files; only package f edits this file.

// every adapter has the fixed signature `fn(&Value) -> Result<Value, Fault>`, also those that cannot fail
#![allow(clippy::unnecessary_wraps)]

use serde_json::{Value, json};
use std::collections::BTreeSet;
use tks_core::Fault;
use tks_ontology::rules::{phrases, predicate};
use tks_tasks::tasks::{PLAN_KINDS, STAGES, TEMPLATE_KINDS, kind_of_stage, priority, template};

pub type Adapter = fn(&Value) -> Result<Value, Fault>;

/// `(function id, adapter)` of every function of this file.
pub const ADAPTERS: &[(&str, Adapter)] = &[
    ("derive.full", derive_full),
    ("derive.rule", derive_rule),
    ("phrases.task_phrase", task_phrase),
    ("predicate_rules.depends_rewrite", depends_rewrite),
    ("predicate_rules.owns_mismatch", owns_mismatch),
    ("predicate_rules.stale_plan", stale_plan),
    ("tasks.item_kinds", item_kinds),
];

#[must_use]
pub fn lookup(function: &str) -> Option<Adapter> {
    ADAPTERS.iter().find(|(f, _)| *f == function).map(|(_, a)| *a)
}

/// `tasks.item_kinds`: `KIND_OF_STAGE`, `TEMPLATES`, `PRIORITY` (the cursor kinds and `extract_links`), `PLAN_KINDS`.
fn item_kinds(_i: &Value) -> Result<Value, Fault> {
    let mut kos = serde_json::Map::new();
    for s in STAGES {
        if let Some(k) = kind_of_stage(s) {
            kos.insert(s.to_string(), json!(k));
        }
    }
    let mut tmpl = serde_json::Map::new();
    let mut prio = serde_json::Map::new();
    for k in TEMPLATE_KINDS {
        let (a, b, c, d) = template(k);
        tmpl.insert(k.to_string(), json!([a, b, c, d]));
        prio.insert(k.to_string(), json!(priority(k)));
    }
    Ok(json!({"kind_of_stage": kos, "templates": tmpl, "priority": prio, "plan_kinds": PLAN_KINDS}))
}

fn s<'a>(i: &'a Value, k: &str) -> &'a str {
    i.get(k).and_then(Value::as_str).unwrap_or("")
}

fn strs<'a>(i: &'a Value, k: &str) -> Vec<&'a str> {
    i.get(k)
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default()
}

fn opt(v: Option<impl Into<Value>>) -> Value {
    v.map_or(Value::Null, Into::into)
}

fn task_phrase(i: &Value) -> Result<Value, Fault> {
    let texts: Option<BTreeSet<String>> = i
        .get("texts")
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect());
    let r = phrases::task_phrase(s(i, "surface"), texts.as_ref(), phrases::default_lexicon());
    Ok(opt(r))
}

fn depends_rewrite(i: &Value) -> Result<Value, Fault> {
    let r = predicate::depends_rewrite(s(i, "quote"), strs(i, "subject_forms"), strs(i, "object_forms"));
    Ok(r.map_or(Value::Null, |w| json!({"swap": w.swap, "cue": w.cue})))
}

fn owns_mismatch(i: &Value) -> Result<Value, Fault> {
    Ok(opt(predicate::owns_mismatch(
        s(i, "quote"),
        strs(i, "object_forms"),
    )))
}

fn stale_plan(i: &Value) -> Result<Value, Fault> {
    let anchor = i
        .get("anchor")
        .and_then(Value::as_str)
        .and_then(|a| chrono::NaiveDate::parse_from_str(a, "%Y-%m-%d").ok());
    let r = predicate::stale_plan(s(i, "quote"), i.get("object_iso").and_then(Value::as_str), anchor);
    Ok(opt(r))
}

// ------------------------------------------------------------------------------------------- area deriverules (adapters_rare.py)

fn str_arg<'a>(a: &'a Value, k: &str) -> &'a str {
    a.get(k).and_then(Value::as_str).unwrap_or("")
}

fn anchor_arg(a: &Value) -> Result<Option<chrono::NaiveDate>, Fault> {
    match a.get("anchor").and_then(Value::as_str).filter(|s| !s.is_empty()) {
        None => Ok(None),
        Some(s) => chrono::NaiveDate::parse_from_str(s, "%Y-%m-%d")
            .map(Some)
            .map_err(|_| Fault::invalid_value(format!("Invalid isoformat string: '{s}'"))),
    }
}

/// `derive.full` `{text, meta, records, facts?, entities?, rule_version?}`: `tks.derive.derive` with every output. A record (an object
/// with a string quote and no `sources`) gets the chunk its quote lies in (none: `sources: []`); anything else is passed as it is.
#[allow(clippy::similar_names, clippy::many_single_char_names)]
fn derive_full(i: &Value) -> Result<Value, Fault> {
    use tks_passes::derive;
    let text = i.get("text").and_then(Value::as_str).unwrap_or("");
    let cfg = tks_tasks::PassConfig::default();
    let plan = tks_chunker::chunk_document(text, &cfg.chunk_config(), &[]);
    let plan =
        serde_json::to_value(&plan).map_err(|e| Fault::new(tks_core::FaultKind::Other, e.to_string()))?;
    let chunks: Vec<Value> = plan
        .get("chunks")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let mut recs = i.get("records").cloned().unwrap_or(Value::Null);
    if let Value::Array(list) = &mut recs {
        for r in list.iter_mut() {
            let Some(q) = r.get("quote").and_then(Value::as_str).map(str::to_string) else {
                continue;
            };
            if !r.is_object() || r.get("sources").is_some() {
                continue;
            }
            let cid = tks_chunker::locate(text, &q, 0).and_then(|(pos, _)| {
                chunks.iter().find_map(|c| {
                    let at = |k: &str| {
                        usize::try_from(c.get(k).and_then(Value::as_u64).unwrap_or(0)).unwrap_or(usize::MAX)
                    };
                    (at("start") <= pos && pos < at("end").saturating_add(1))
                        .then(|| c.get("id").and_then(Value::as_str))?
                })
            });
            r["sources"] = cid.map_or_else(|| json!([]), |c| json!([format!("pass2:{c}")]));
        }
    }
    let meta = i.get("meta").cloned().unwrap_or(Value::Null);
    let facts = i.get("facts").cloned().unwrap_or_else(|| json!([]));
    let entities = i.get("entities").cloned().unwrap_or_else(|| json!([]));
    let version = i.get("rule_version").and_then(Value::as_i64);
    let res = derive::with_rule_version(version, || {
        derive::derive(text, &meta, &chunks, &recs, &facts, Some(&entities), None)
    });
    let sorted = |m: &serde_json::Map<String, Value>| -> Value {
        Value::Object(
            m.iter()
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect::<std::collections::BTreeMap<_, _>>()
                .into_iter()
                .collect(),
        )
    };
    // `summarize`: "derived N fact(s)" and the count per predicate
    let mut by_pred: std::collections::BTreeMap<String, usize> = std::collections::BTreeMap::new();
    for f in &res.facts {
        *by_pred
            .entry(
                f.get("predicate")
                    .map(tks_core::pyval::py_str)
                    .unwrap_or_default(),
            )
            .or_insert(0) += 1;
    }
    let mut summary = format!("derived {} fact(s)", res.facts.len());
    if !by_pred.is_empty() {
        let parts: Vec<String> = by_pred.iter().map(|(k, v)| format!("{k} {v}")).collect();
        let _ = std::fmt::Write::write_fmt(&mut summary, format_args!(" ({})", parts.join(", ")));
    }
    Ok(
        json!({"facts": res.facts, "fired": sorted(&res.fired), "skipped": sorted(&res.skipped), "queued": sorted(&res.queued),
              "rule_version": res.rule_version, "summary": summary}),
    )
}

/// `derive.rule` `{fn, args}`: one rule predicate of `tks.derive`; dates as ISO strings.
#[allow(clippy::many_single_char_names)]
fn derive_rule(i: &Value) -> Result<Value, Fault> {
    use tks_passes::derive;
    let f = i.get("fn").and_then(Value::as_str).unwrap_or("");
    let a = i.get("args").cloned().unwrap_or_else(|| json!({}));
    let opt = |o: Option<String>| o.map_or(Value::Null, Value::String);
    Ok(match f {
        "forward_looking" => {
            let parts: Vec<&str> = a
                .get("parts")
                .and_then(Value::as_array)
                .map(|v| v.iter().filter_map(Value::as_str).collect())
                .unwrap_or_default();
            opt(derive::forward_looking(&parts))
        }
        "common_tokens" => {
            let n = usize::try_from(a.get("n").and_then(Value::as_u64).unwrap_or(0)).unwrap_or(0);
            json!(
                derive::common_tokens(str_arg(&a, "text"), n)
                    .into_iter()
                    .collect::<Vec<_>>()
            )
        }
        "stale_reason" => opt(derive::stale_reason(
            str_arg(&a, "text"),
            a.get("meta").unwrap_or(&Value::Null),
        )),
        "closure_after" => {
            let common: BTreeSet<String> = a
                .get("common")
                .and_then(Value::as_array)
                .map(|v| v.iter().filter_map(Value::as_str).map(str::to_string).collect())
                .unwrap_or_default();
            let region_end = a
                .get("region_end")
                .and_then(Value::as_u64)
                .and_then(|n| usize::try_from(n).ok());
            opt(derive::closure_after(
                str_arg(&a, "text"),
                str_arg(&a, "quote"),
                str_arg(&a, "subject"),
                str_arg(&a, "item_text"),
                region_end,
                &common,
            ))
        }
        "completed_state" => opt(derive::completed_state(str_arg(&a, "quote"), anchor_arg(&a)?)),
        "deprecation_supported" => json!(derive::deprecation_supported(
            str_arg(&a, "quote"),
            anchor_arg(&a)?
        )),
        "fact_status_supported" => {
            json!(derive::fact_status_supported(
                a.get("fact").unwrap_or(&Value::Null),
                a.get("meta").filter(|m| !m.is_null())
            ))
        }
        "blocker_stated" => json!(derive::blocker_stated(
            str_arg(&a, "quote"),
            str_arg(&a, "subject")
        )),
        "status_guard" => json!(derive::status_guard(
            str_arg(&a, "value"),
            str_arg(&a, "quote"),
            str_arg(&a, "subject"),
            str_arg(&a, "evidence_text"),
            a.get("meta").unwrap_or(&Value::Null)
        )),
        _ => return Err(Fault::invalid_value(format!("unknown derive rule '{f}'"))),
    })
}

// ------------------------------------------------------------------------------------------- harness ops (adapters_rare.py)

/// The `derive` harness op of `l1.session` (`adapters_rare.derive`): the derive rules over one document's reconciled records (pass 4
/// in memory without derive, `compute_reconciled(derive=False)`), at rule `version` (`None`: the workspace's policy) ->
/// `{facts, fired, skipped, queued}`. Package d's `run_calls` resolves `$doc` and calls it with the session's store and workspace.
pub fn harness_derive(
    store: &dyn tks_store::Store,
    ws: &tks_workspace::Workspace,
    doc_id: &str,
    version: Option<i64>,
) -> Result<Value, Fault> {
    let other = |m: String| Fault::new(tks_core::FaultKind::Other, m);
    let env = tks_tasks::session::Env { ws };
    let (meta, text) = env.doc(doc_id).map_err(|e| other(e.message))?;
    let cfg = tks_tasks::PassConfig::default().with_policy(&ws.policies.passes);
    let sess = tks_tasks::session::Session::new(doc_id, meta, text, store, &ws.passes_base(), cfg, true)
        .with_corpus_dir(&ws.corpus_dir)
        .with_derive_rule_version(ws.policies.derive_rule_version);
    let r = tks_passes::document::compute_reconciled(&sess, false, Some(false), true)
        .map_err(|e| other(format!("{e:?}")))?;
    let chunks: Vec<Value> = sess
        .chunking()
        .map_err(|e| other(e.message))?
        .value
        .get("chunks")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let v = version.or(ws.policies.derive_rule_version);
    let res = tks_passes::derive::with_rule_version(v, || {
        tks_passes::derive::derive(
            &sess.text,
            &sess.meta,
            &chunks,
            &r["records"],
            &r["facts"],
            r.get("entities"),
            Some(store),
        )
    });
    Ok(json!({"facts": res.facts, "fired": res.fired, "skipped": res.skipped, "queued": res.queued}))
}
