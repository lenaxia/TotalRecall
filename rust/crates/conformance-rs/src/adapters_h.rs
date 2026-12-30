//! rustH adapters: the session driver of `triage.session` and `autopromote.session`: the Rust twin of
//! `conformance/runner/adapters2.py::session` on the `Kb` harness of `adapters_g`.
//!
//! One knowledge base (temporary workspace + database) plus an ordered list of operations; the result is `{steps, state, setup_errors}`.
//! `auto_run` is served by `adapters_ha::auto_run_op` (the autopromote worker).

use crate::adapters::Adapter;
use crate::adapters_g::{Kb, apply_commitment_doc, list, other, s_or, snapshot, stage_candidate};
use regex::Regex;
use serde_json::{Map, Value, json};
use std::path::Path;
use std::sync::LazyLock;
use tks_core::Fault;
use tks_store::Store;
use tks_triage::bulk::{
    ApplyOpts, PackIndex, PageOpts, apply_markdown, apply_pack, export_markdown, interpret_pack_answer,
    make_pack,
};
use tks_triage::{AnalyzeOpts, DecideOpts, TriageError, analyze, decide, kind_of, undo_last};

#[must_use]
pub fn lookup(function: &str) -> Option<Adapter> {
    match function {
        "triage.session" | "autopromote.session" => Some(session),
        "triage.report_session" => Some(report_session),
        _ => None,
    }
}

#[allow(clippy::expect_used)]
static HEX_RUN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[0-9a-f]{12,}").expect("constant pattern"));

fn mask(s: &str) -> String {
    HEX_RUN.replace_all(s, "<id>").into_owned()
}

#[allow(clippy::needless_pass_by_value)]
fn fault(e: tks_core::Error) -> Fault {
    other(&e)
}

fn sorted_pairs(items: &[Value], a: &str, b: &str) -> Value {
    let mut v: Vec<(String, String)> = items
        .iter()
        .map(|x| (s_or(x, a, "").to_string(), s_or(x, b, "").to_string()))
        .collect();
    v.sort();
    Value::Array(v.into_iter().map(|(x, y)| json!([x, y])).collect())
}

fn usize_of(op: &Value, key: &str, default: usize) -> usize {
    op.get(key)
        .and_then(Value::as_u64)
        .map_or(default, |n| usize::try_from(n).unwrap_or(default))
}

fn page_opts(op: &Value, n: usize) -> PageOpts {
    PageOpts {
        n: usize_of(op, "n", n),
        offset: usize_of(op, "offset", 0),
        min_docs: usize_of(op, "min_docs", 1),
        kind: s_or(op, "kind", "any").to_string(),
        show_all: op.get("show_all").is_some_and(tks_core::pyval::truthy),
    }
}

fn flag(op: &Value, key: &str) -> bool {
    op.get(key).is_some_and(tks_core::pyval::truthy)
}

/// `_late(kb, op)`: entities, staged facts, commitments and noise added after the session started.
fn late(kb: &mut Kb, op: &Value) -> Result<(), Fault> {
    for e in list(op, "entities") {
        let name = s_or(e, "name", "");
        let aliases: Vec<String> = list(e, "aliases")
            .iter()
            .filter_map(|a| a.as_str().map(str::to_string))
            .collect();
        let mut all: Vec<String> = Vec::new();
        if !aliases.iter().any(|a| a == name) {
            all.push(name.to_string());
        }
        all.extend(aliases);
        kb.store
            .add_entity(s_or(e, "entity_id", ""), s_or(e, "type", ""), name, &all)
            .map_err(fault)?;
    }
    for st in list(op, "staged") {
        let n = kb.errors.len();
        stage_candidate(kb, st)?;
        if let Some(e) = kb.errors.get(n) {
            // the reference lets the validator's exception escape the session (`validation_error`)
            return Err(Fault::validation_error(e["error"].as_str().unwrap_or("")));
        }
    }
    for c in list(op, "commitments") {
        let n = kb.errors.len();
        apply_commitment_doc(kb, c)?;
        kb.errors.truncate(n); // the reference discards the errors of late commitments
    }
    for s in list(op, "noise") {
        if let Some(s) = s.as_str() {
            kb.store
                .add_ignore_surface(s, "2026-01-01T00:00:00Z")
                .map_err(fault)?;
        }
    }
    Ok(())
}

/// One op of the session vocabulary (everything but `auto_run` and `stage`, which need `&mut Kb`).
#[allow(clippy::too_many_lines)]
fn do_op(
    kb: &Kb,
    log: &Path,
    op: &Value,
    kind: &str,
    parsed: Option<&Value>,
    pack_index: &mut Option<PackIndex>,
) -> Result<Value, TriageError> {
    let store: &dyn Store = &kb.store;
    let tf = |f: Fault| {
        TriageError::Store(tks_core::Error::new(
            tks_core::ErrorCode::Internal,
            format!("fault {}: {}", f.kind.as_str(), f.message),
        ))
    };
    Ok(match kind {
        "decide" => {
            let d = parsed.ok_or_else(|| tf(Fault::invalid_type("answer is empty")))?;
            let members: Vec<String> = list(op, "members")
                .iter()
                .filter_map(|m| m.as_str().map(str::to_string))
                .collect();
            let res = decide(
                store,
                &members,
                d,
                &DecideOpts {
                    source: "apply",
                    actor: Some("conformance"),
                    log_dir: Some(log),
                    type_guess: op.get("type_guess").and_then(Value::as_str),
                    dry_run: flag(op, "dry_run"),
                    auto: false,
                },
            )?;
            let eff = res.get("effects");
            let promoted = eff.and_then(|e| e["promoted"].as_array()).map_or(0, Vec::len);
            let bound = eff
                .and_then(|e| e["bound"].as_array())
                .cloned()
                .unwrap_or_default();
            json!({"op": kind,
                           "result": {"action": res["action"], "forms": res["forms"], "entity_id": res["entity_id"], "promoted": res["promoted"],
                                      "owners": res["owners"], "subjects": res["subjects"], "dry_run": res["dry_run"]},
                           "effects": {"promoted": promoted, "bound": sorted_pairs(&bound, "side", "entity")}})
        }
        "undo_last" => {
            let msgs = undo_last(store, usize_of(op, "n", 1), Some(log))?;
            json!({"op": kind, "messages": msgs})
        }
        "post_apply" => {
            let eff = tks_triage::post_apply(store)?;
            let bound = eff["bound"].as_array().cloned().unwrap_or_default();
            json!({"op": kind, "promoted": eff["promoted"].as_array().map_or(0, Vec::len), "bound": sorted_pairs(&bound, "side", "entity")})
        }
        "queue_groups" => {
            let st = analyze(
                store,
                &AnalyzeOpts {
                    include_generic: flag(op, "show_all"),
                    ..AnalyzeOpts::default()
                },
            )?;
            let groups: Vec<Value> = st
                        .groups
                        .iter()
                        .map(|g| {
                            json!({"members": g.members, "type_guess": g.type_guess, "docs": g.docs.iter().collect::<Vec<_>>(),
                                   "facts_alone": g.facts_alone, "owners": g.owners.len(), "subjects": g.subjects.len(),
                                   "impact": g.impact, "kind": kind_of(g)})
                        })
                        .collect();
            json!({"op": kind, "groups": groups, "hidden_generic": st.hidden_generic})
        }
        "make_pack" => {
            let (pack, index) = make_pack(store, None, &page_opts(op, 10))?;
            let q: Vec<Value> = pack
                .iter()
                .map(|q| json!({"id": q["id"], "text": q["text"], "choices": q["choices"]}))
                .collect();
            let idx: Map<String, Value> = index
                        .iter()
                        .map(|(k, v)| (k.clone(), json!({"members": v["members"], "head": v["head"], "type_guess": v["type_guess"], "choices": v["choices"]})))
                        .collect();
            *pack_index = Some(index);
            json!({"op": kind, "pack": q, "index": idx})
        }
        "apply_pack" => {
            let index: Vec<(String, Value)> = match pack_index.as_ref().filter(|p| !p.is_empty()) {
                Some(p) => p.clone(),
                None => op["index"]
                    .as_object()
                    .map(|m| m.iter().map(|(k, v)| (k.clone(), v.clone())).collect())
                    .unwrap_or_default(),
            };
            let mut sink = Vec::new();
            let r = apply_pack(
                store,
                &index,
                op.get("answers").unwrap_or(&Value::Null),
                &ApplyOpts {
                    dry_run: flag(op, "dry_run"),
                    log_dir: Some(log),
                    actor: Some("conformance"),
                },
                &mut sink,
            )?;
            let errors: Vec<Value> = r
                .errors
                .iter()
                .map(|e| json!({"id": e["id"], "error": mask(e["error"].as_str().unwrap_or(""))}).clone())
                .collect();
            json!({"op": kind, "tally": r.tally, "errors": errors, "promoted": r.promoted, "owners": r.owners})
        }
        "interpret_pack_answer" => {
            let d = interpret_pack_answer(
                store,
                &op["entry"],
                op.get("choice"),
                op.get("other").and_then(Value::as_str),
            )?;
            json!({"op": kind, "decision": d})
        }
        "export_markdown" => {
            let md = export_markdown(
                store,
                None,
                &PageOpts {
                    n: usize_of(op, "n", 100),
                    ..PageOpts::default()
                },
            )?;
            json!({"op": kind, "markdown": md})
        }
        "apply_markdown" => {
            let mut sink = Vec::new();
            let r = apply_markdown(
                store,
                s_or(op, "text", ""),
                &ApplyOpts {
                    dry_run: flag(op, "dry_run"),
                    log_dir: Some(log),
                    actor: Some("conformance"),
                },
                &mut sink,
            )?;
            json!({"op": kind, "tally": r.tally, "errors": r.errors, "promoted": r.promoted, "owners": r.owners,
                           "before": r.before, "after": r.after})
        }
        "add_alias" => {
            store.add_alias(s_or(op, "entity_id", ""), s_or(op, "alias", ""))?;
            json!({"op": kind})
        }
        "human_answer" => {
            store.resolve_clarification(
                s_or(op, "surface", ""),
                s_or(op, "action", ""),
                op.get("entity_id").and_then(Value::as_str),
                None,
                &tks_triage::now_iso(),
            )?;
            json!({"op": kind})
        }
        "counts" => json!({"op": kind, "counts": tks_triage::counts(store)?}),
        _ => return Err(tf(Fault::missing_key(kind.to_string()))),
    })
}

#[allow(clippy::too_many_lines)]
fn session(i: &Value) -> Result<Value, Fault> {
    let spec = i.get("spec").cloned().unwrap_or_else(|| json!({}));
    let mut kb = Kb::open(&spec)?;
    let log = kb.ws.corpus_dir.clone();
    let mut steps: Vec<Value> = Vec::new();
    let mut pack_index: Option<PackIndex> = None;
    for op in list(i, "ops") {
        let kind = s_or(op, "op", "");
        if kind == "auto_run" {
            steps.push(crate::adapters_ha::auto_run_op(&mut kb, op)?);
            continue;
        }
        if kind == "stage" {
            late(&mut kb, op)?;
            steps.push(json!({"op": kind}));
            continue;
        }
        let parsed = if kind == "decide" {
            tks_triage::text::parse_answer(s_or(op, "answer", ""))?
        } else {
            None
        };
        match do_op(&kb, &log, op, kind, parsed.as_ref(), &mut pack_index) {
            Ok(v) => steps.push(v),
            Err(TriageError::Decision(e)) => {
                steps.push(json!({"op": kind, "decision_error": mask(&e.message)}));
            }
            Err(TriageError::Store(e)) => return Err(fault(e)),
        }
    }
    Ok(json!({"steps": steps, "state": snapshot(&kb)?, "setup_errors": kb.errors}))
}

// ================================================================================================= text differential (no committed cases)

fn q3v(x: f64) -> Value {
    tks_core::numeric::q3(x).map_or(Value::Null, |v| json!(v))
}

fn payoff_json(p: &tks_triage::queue::Payoff) -> Value {
    json!({"top": p.top, "facts": p.facts, "facts_total": p.facts_total, "commitments": p.commitments,
           "commitments_total": p.commitments_total, "slots": p.slots, "slots_total": p.slots_total})
}

fn keys_json(p: &tks_triage::queue::PayoffKeys) -> Value {
    json!({"facts": p.facts, "facts_touched": p.facts_touched, "commitments": p.commitments, "slots": p.slots})
}

/// `triage.report_session` (`conformance/runner/rust/jsonl_ht.py`): replay the state-shaping ops of a session, then every text the review
/// queue prints, ending with a scripted `run_review`. Differential only: the reference side is a probe, not a committed case.
#[allow(clippy::too_many_lines)]
fn report_session(i: &Value) -> Result<Value, Fault> {
    let spec = i.get("spec").cloned().unwrap_or_else(|| json!({}));
    let mut kb = Kb::open(&spec)?;
    let log = kb.ws.corpus_dir.clone();
    let docs: std::collections::BTreeMap<String, String> = i
        .get("docs")
        .and_then(Value::as_object)
        .map(|m| {
            m.iter()
                .filter_map(|(k, v)| v.as_str().map(|t| (k.clone(), t.to_string())))
                .collect()
        })
        .unwrap_or_default();
    let loader = (!docs.is_empty()).then(|| tks_triage::DocLoader::new(move |d: &str| docs.get(d).cloned()));
    let mut pack_index: Option<PackIndex> = None;
    let mut applied = 0;
    for op in list(i, "ops") {
        let kind = s_or(op, "op", "");
        match kind {
            "decide" | "undo_last" | "post_apply" | "add_alias" | "human_answer" => {
                let parsed = if kind == "decide" {
                    match tks_triage::text::parse_answer(s_or(op, "answer", "")) {
                        Ok(Some(d)) => Some(d),
                        _ => return Ok(json!({"failed_op": kind})),
                    }
                } else {
                    None
                };
                match do_op(&kb, &log, op, kind, parsed.as_ref(), &mut pack_index) {
                    Ok(_) => applied += 1,
                    Err(TriageError::Decision(_)) => {} // a refused decision changes nothing
                    Err(TriageError::Store(_)) => return Ok(json!({"failed_op": kind})),
                }
            }
            "stage" => {
                if late(&mut kb, op).is_err() {
                    return Ok(json!({"failed_op": kind}));
                }
                applied += 1;
            }
            _ => {}
        }
    }
    let show_all = flag(i, "show_all");
    let store: &dyn Store = &kb.store;
    let st = analyze(
        store,
        &AnalyzeOpts {
            include_generic: show_all,
            doc_loader: loader,
            ..AnalyzeOpts::default()
        },
    )
    .map_err(fault)?;
    let text = |b: Vec<u8>| String::from_utf8_lossy(&b).into_owned();
    let mut q = Vec::new();
    tks_triage::queue::queue_report(store, Some(&st), 100, 0, 1, "any", false, false, &mut q)
        .map_err(fault)?;
    let mut s = Vec::new();
    let stats = tks_triage::queue::stats_report(store, Some(&st), false, true, &mut s).map_err(fault)?;
    let mut groups = Vec::new();
    for g in &st.groups {
        let sg = tks_triage::evidence::suggest(store, &st, g, 3).map_err(fault)?;
        let pre = tks_triage::bulk::prefill(store, &st, g).map_err(fault)?;
        groups.push(json!({
            "gid": g.gid, "rank": g.rank, "kind": kind_of(g),
            "format": tks_triage::queue::format_group(store, &st, g, 6, None).map_err(fault)?,
            "format2": tks_triage::queue::format_group(store, &st, g, 2, None).map_err(fault)?,
            "block": tks_triage::bulk::render_block(store, &st, g, &pre).map_err(fault)?,
            "pack_text": tks_triage::bulk::pack_text(g),
            "pack_choices": tks_triage::bulk::pack_choices(store, &st, g).map_err(fault)?.iter().map(|(a, b)| json!([a, b])).collect::<Vec<_>>(),
            "prefill": pre,
            "evidence": tks_triage::evidence::pick_evidence(g, 3).iter().map(|e| json!([e.quote, e.doc, e.source])).collect::<Vec<_>>(),
            "suggest": sg.iter().map(|p| json!([p.entity_id, q3v(p.score), p.band, p.reasons, p.via, p.ty, p.name, p.definition, p.source])).collect::<Vec<_>>(),
        }));
    }
    let by_kind = stats.by_kind.as_ref().map(|ks| {
        Value::Object(
            ks.iter()
                .map(|k| {
                    (
                        k.kind.to_string(),
                        json!({"groups": k.groups, "all": keys_json(&k.all), "top20": keys_json(&k.top20)}),
                    )
                })
                .collect(),
        )
    });
    let (pk, pidx) = make_pack(store, Some(&st), &PageOpts::default()).map_err(fault)?;
    let pidx: Map<String, Value> = pidx.into_iter().collect();
    let export = export_markdown(store, Some(&st), &PageOpts::default()).map_err(fault)?;
    let mut out = json!({"pack": {"questions": pk, "index": pidx}, "export": export, "applied": applied, "queue": text(q), "stats_text": text(s), "groups": groups,
        "stats": {"groups": stats.groups, "payoff": stats.payoff.iter().map(payoff_json).collect::<Vec<_>>(),
                  "deciles": stats.deciles.iter().map(|r| json!({"decile": r.decile, "groups": r.groups, "impact": r.impact, "share": q3v(r.share)})).collect::<Vec<_>>(),
                  "by_kind": by_kind}});
    if let Some(script) = i.get("script").and_then(Value::as_str) {
        let mut inp = script.as_bytes();
        let mut buf = Vec::new();
        let res = tks_triage::review::run_review(
            store,
            &mut inp,
            &mut buf,
            &tks_triage::review::ReviewOpts {
                n: usize_of(i, "review_n", 30),
                log_dir: Some(&log),
                show_all,
                actor: Some("conformance"),
                ..tks_triage::review::ReviewOpts::default()
            },
        )
        .map_err(fault)?;
        out["review"] = json!({"transcript": text(buf), "result": res});
        out["after"] = snapshot(&kb)?;
    }
    Ok(out)
}
