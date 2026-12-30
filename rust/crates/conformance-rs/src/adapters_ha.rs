//! rustH adapters: the autopromote `auto_run` op of the session. (`lookups.auto_run`, `run` with a roster source, went with the lookup
//! sources, sources-prune SP-2.)
//!
//! * `auto_run_op` is the `auto_run` branch of `conformance/runner/adapters2.py::session` (role T's driver in `adapters_h.rs`
//!   calls it): `autopromote.run(store, docs=..., ..., sources=None)` on the session's knowledge base, answered as the step
//!   `{"op": "auto_run", "report": <_report_view>}`.

use crate::adapters_g::{Kb, meta_of, other, s_or};
use serde_json::{Map, Value, json};
use tks_autopromote::model::{DocEntry, Docs, Report, Res, RunOpts};
use tks_autopromote::run::run;
use tks_core::Fault;
use tks_core::pyval::truthy;

/// A failure of `run`. The reference's `KeyError` (an entity the index built before the run does not know: see `evaluate_group`)
/// is the neutral kind `missing_key`; everything else is `other`.
fn run_fault(e: &tks_core::Error) -> Fault {
    match e.message.strip_prefix("KeyError: ") {
        Some(key) => Fault::missing_key(key.to_string()),
        None => other(e),
    }
}

fn q3_of(x: Option<f64>) -> Result<Value, Fault> {
    match x {
        None => Ok(Value::Null),
        Some(v) => Ok(json!(
            i64::try_from(tks_core::numeric::q3(v)?).map_err(|_| Fault::out_of_range("q3"))?
        )),
    }
}

fn f64_opt(v: Option<&Value>) -> Option<f64> {
    v.and_then(Value::as_f64)
}

/// `kbharness.docs_arg`: `{doc_id: {text, type, date}}` -> `{doc_id: (text, meta)}` in the order given.
pub(crate) fn docs_arg(docs: Option<&Value>) -> Docs {
    docs.and_then(Value::as_object)
        .map(|m| {
            m.iter()
                .map(|(d, v)| {
                    (
                        d.clone(),
                        DocEntry {
                            text: s_or(v, "text", "").to_string(),
                            meta: meta_of(s_or(v, "date", "2026-03-01"), s_or(v, "type", "STT_SUMMARY"), d),
                        },
                    )
                })
                .collect()
        })
        .unwrap_or_default()
}

/// `_report_view(rep)`.
fn report_view(rep: &Report) -> Result<Value, Fault> {
    let rule_f = |r: &Res, k: &str| r.rule.get(k).and_then(Value::as_f64);
    let cand = |r: &Res| -> Result<Value, Fault> {
        Ok(
            json!({"surface": r.surface, "status": r.status, "action": r.action, "entity_id": r.entity_id,
                  "confidence_q3": q3_of(Some(r.confidence))?, "reason": r.reason, "applied": r.applied,
                  "docs": r.rule.get("docs").cloned().unwrap_or(Value::Null),
                  "route": r.rule.get("route").cloned().unwrap_or(Value::Null),
                  "pattern": r.rule.get("pattern").cloned().unwrap_or(Value::Null),
                  "threshold_q3": q3_of(rule_f(r, "threshold"))?, "bonus_q3": q3_of(rule_f(r, "bonus"))?,
                  "match_factor_q3": q3_of(rule_f(r, "match_factor"))?, "held": r.held}),
        )
    };
    let applied: Result<Vec<Value>, Fault> = rep
        .applied
        .iter()
        .map(|a| {
            Ok(json!({"surface": a.res.surface, "action": a.res.action, "entity_id": a.entity_id,
                      "confidence_q3": q3_of(Some(a.res.confidence))?, "promoted": a.promoted, "owners": a.owners}))
        })
        .collect();
    let list = |rs: &[Res]| -> Result<Vec<Value>, Fault> { rs.iter().map(cand).collect() };
    let pairs = |p: &[(String, String)]| -> Vec<Value> { p.iter().map(|(a, b)| json!([a, b])).collect() };
    Ok(
        json!({"applied": applied?, "flagged": list(&rep.flagged)?, "held": list(&rep.held)?,
              "candidates": list(&rep.candidates)?, "skipped": pairs(&rep.skipped), "evaluated": rep.evaluated,
              "reevaluated": pairs(&rep.reevaluated)}),
    )
}

fn str_list(v: Option<&Value>) -> Option<Vec<String>> {
    v.and_then(Value::as_array)
        .map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect())
}

/// The `auto_run` op of `adapters2.py::session` -> the step object (`{"op": "auto_run", "report": ...}`).
pub(crate) fn auto_run_op(kb: &mut Kb, op: &Value) -> Result<Value, Fault> {
    let empty = Value::Object(Map::new());
    let o = op.get("options").filter(|v| v.is_object()).unwrap_or(&empty);
    let opts = RunOpts {
        docs: docs_arg(op.get("docs")),
        only_docs: str_list(o.get("only_docs")),
        dry_run: o.get("dry_run").is_some_and(truthy),
        alias_threshold: f64_opt(o.get("alias_threshold")),
        new_threshold: f64_opt(o.get("new_threshold")),
        min_confidence: f64_opt(o.get("min_confidence")),
        full: o.get("full").is_some_and(truthy),
        log_dir: Some(kb.ws.corpus_dir.as_path()),
        quiet: true,
    };
    let rep = run(&kb.store, &kb.ws, &opts, &mut std::io::sink()).map_err(|e| run_fault(&e))?;
    Ok(json!({"op": "auto_run", "report": report_view(&rep)?}))
}
