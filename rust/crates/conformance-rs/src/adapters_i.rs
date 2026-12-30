//! rustI adapters: ontology version 3 (`ontology.cardinality`, `ontology.table`), the set fold state (`fold.resolve_set_state`) and
//! the pocfix6 / multicard functions that need no store. Shapes follow `conformance/runner/adapters2.py` (`mc_*`, `pf6_*`).

// every adapter has the fixed signature `fn(&Value) -> Result<Value, Fault>`, also those that cannot fail
#![allow(clippy::unnecessary_wraps)]

use serde_json::{Value, json};
use tks_core::{Fault, FaultKind};
use tks_ontology::{Cardinality, ONTOLOGY_VERSION, ObjectKind, PREDICATES};

pub type Adapter = fn(&Value) -> Result<Value, Fault>;

/// `(function id, adapter)` of every function of this file.
pub const ADAPTERS: &[(&str, Adapter)] = &[
    ("ontology.cardinality", o_cardinality),
    ("ontology.table", o_table),
    ("fold.resolve_set_state", f_set_state),
];

#[must_use]
pub fn lookup(function: &str) -> Option<Adapter> {
    ADAPTERS
        .iter()
        .chain(ADAPTERS_P6)
        .find(|(f, _)| *f == function)
        .map(|(_, a)| *a)
}

fn card_name(c: Cardinality) -> &'static str {
    match c {
        Cardinality::Single => "single",
        Cardinality::Multi => "multi",
    }
}

fn o_cardinality(i: &Value) -> Result<Value, Fault> {
    let pid = i
        .get("predicate")
        .and_then(Value::as_str)
        .ok_or_else(|| Fault::new(FaultKind::MissingKey, "'predicate'"))?;
    let p = PREDICATES.iter().find(|p| p.id == pid);
    Ok(
        json!({"known": p.is_some(), "cardinality": p.map(|p| card_name(p.cardinality)),
              "multi": p.is_some_and(|p| p.cardinality == Cardinality::Multi)}),
    )
}

fn o_table(_: &Value) -> Result<Value, Fault> {
    let kind = |k: ObjectKind| match k {
        ObjectKind::Entity => "entity",
        ObjectKind::Value => "value",
        ObjectKind::Date => "date",
    };
    let preds: Vec<Value> = PREDICATES
        .iter()
        .map(|p| {
            let mut q: Vec<&str> = p.qualifiers.to_vec();
            q.sort_unstable();
            json!({"id": p.id, "cardinality": card_name(p.cardinality), "subject_types": p.subject_types, "object_types": p.object_types,
                   "object_kind": kind(p.object_kind), "recency_first": p.recency_first, "qualifiers": q, "aliases": p.aliases})
        })
        .collect();
    Ok(json!({"version": ONTOLOGY_VERSION, "predicates": preds}))
}

/// The whole set fold: ids of the live members (ascending, the last is the winner), of the removals, of the evidence and of the
/// dismissed claims.
fn f_set_state(i: &Value) -> Result<Value, Fault> {
    let r = tks_ontology::fold::resolve_set_slot(&crate::adapters_b::fold_facts(i)?);
    let ids = |xs: &[tks_ontology::fold::Fact]| xs.iter().map(|f| f.fact_id.clone()).collect::<Vec<_>>();
    let mut live = ids(&r.shadowed);
    live.extend(r.winner.as_ref().map(|f| f.fact_id.clone()));
    Ok(
        json!({"live": live, "removed": ids(&r.removed), "evidence": ids(&r.evidence), "dismissed": ids(&r.dismissed)}),
    )
}

// ============================================================================================ pocfix6 (D90, rows 26-47)

use crate::adapters_g::{Kb, list, meta_of, other, s_or};
use std::sync::Arc;
use std::sync::atomic::{AtomicI64, Ordering};
use tks_store::{OpenMode, SqliteStore, Store, row_str};

/// The pocfix6 functions of this file (registered next to `ADAPTERS`).
pub const ADAPTERS_P6: &[(&str, Adapter)] = &[
    ("triage.audit_id_for", t_audit_id_for),
    ("autopromote.decision_id_for", a_decision_id_for),
    ("autopromote.decision_order", a_decision_order),
    ("autopromote.run_ids", a_run_ids),
    ("store.atomic", s_atomic),
    ("commitments.coverage", c_coverage),
    ("passes.now_utc", p_now_utc),
    ("shapes.problem", sh_problem),
    ("due_resolve.anchor_for", d_anchor_for),
    ("doccat.documents_list", dc_documents_list),
    ("triage.slug_ok", t_slug_ok),
    ("relations.coverage_bounds", rl_bounds),
    ("relations.normalize_item", rl_normalize),
    ("relations.reply_format", rl_reply_format),
    ("relations.task", |_| Ok(json!(tks_tasks::relations::TASK))),
    ("relations.guide_section", |_| {
        Ok(json!(tks_tasks::relations::guide_section()))
    }),
    ("relations.listing", rl_listing),
    ("passes_compact.guide_body", rl_guide_body),
    ("passes_compact.guide_version", rl_guide_version),
    ("differential.probe_document", probe_document),
];

// ---- `conformance/runner/probes.py`: the document probe of the differential harness ------------------------------------------------
const MON: &str = r"(?:Jan(?:uary)?|Feb(?:ruary)?|Mar(?:ch)?|Apr(?:il)?|May|Jun(?:e)?|Jul(?:y)?|Aug(?:ust)?|Sep(?:t(?:ember)?)?|Oct(?:ober)?|Nov(?:ember)?|Dec(?:ember)?)";
const MAX_PAIR_SURFACES: usize = 14;
const MAX_DATES: usize = 60;
const MAX_SURFACES: usize = 60;

fn call(name: &str, input: &Value) -> Result<Value, Fault> {
    crate::adapters::lookup(name).ok_or_else(|| Fault::invalid_value(format!("no adapter {name}")))?(input)
}

#[allow(clippy::too_many_lines, clippy::many_single_char_names)] // the probe of `probes.py`, statement for statement
fn probe_document(i: &Value) -> Result<Value, Fault> {
    use tks_dates::pyre::Regex;
    let text0 = req_str(i, "text")?;
    let meta = i
        .get("meta")
        .filter(|m| m.as_object().is_some_and(|o| !o.is_empty()))
        .cloned()
        .unwrap_or_else(|| json!({}));
    let text = call("textnorm.normalize_newlines", &json!({"s": text0}))?
        .as_str()
        .unwrap_or_default()
        .to_string();
    let plan = call("chunker.chunk_document", &json!({"text": text}))?;
    let chunks: Vec<Value> = plan["chunks"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|c| {
            json!({"start": c["start"], "end": c["end"], "own_start": c.get("own_start").cloned().unwrap_or(Value::Null),
                   "kind": c.get("kind").cloned().unwrap_or(Value::Null),
                   "header_repeat": c.get("header_repeat").is_some_and(tks_core::pyval::truthy),
                   "rows": c.get("rows").and_then(Value::as_array).map_or(0, Vec::len)})
        })
        .collect();
    let chars: Vec<char> = text.chars().collect();
    let pats = [
        r"\b[0-9]{4}-[0-9]{2}-[0-9]{2}\b".to_string(),
        format!(r"\b{MON}\.? [0-9]{{1,2}}(?:st|nd|rd|th)?(?:, [0-9]{{4}})?\b"),
        format!(r"\b[0-9]{{1,2}}(?:st|nd|rd|th)? {MON}\.?(?: [0-9]{{4}})?\b"),
        r"\b[0-9]{1,2}/[0-9]{1,2}(?:/[0-9]{2,4})?\b".to_string(),
        format!(r"\b(?:early|mid|late|end of) (?:{MON})\b"),
        r"\b[QH][1-4](?: [0-9]{4})?\b".to_string(),
    ];
    let mut found: std::collections::BTreeSet<(usize, usize, String)> = std::collections::BTreeSet::new();
    for (k, p) in pats.iter().enumerate() {
        let rx = Regex::new_py(p, k == 4).map_err(Fault::invalid_value)?;
        for m in rx.find_all(&chars) {
            found.insert((m.start(), m.end(), chars[m.start()..m.end()].iter().collect()));
        }
    }
    let mut dates: Vec<Value> = Vec::new();
    for (s, _e, raw) in found.into_iter().take(MAX_DATES) {
        let a = chars[..s].iter().rposition(|c| *c == '\n').map_or(0, |p| p + 1);
        let b = chars[s..]
            .iter()
            .position(|c| *c == '\n')
            .map_or(chars.len(), |p| s + p);
        let line: String = chars[a..b].iter().collect();
        let mut row = json!({"raw": raw, "line": line.chars().take(200).collect::<String>(), "at": s});
        for (key, dir) in [("resolved", Value::Null), ("resolved_future", json!("future"))] {
            let r = call(
                "dates.resolve",
                &json!({"raw": raw, "meta": meta, "text": text, "quote": line, "direction": dir}),
            );
            row[key] = match r {
                Ok(Value::Null) => Value::Null,
                Ok(v) => {
                    json!({"iso": v["iso"], "confidence": v["confidence"], "basis": v["basis"], "direction": v["direction"], "end": v["end"], "period": v["period"]})
                }
                Err(f) => json!({"error": tks_tasks::util::fault_type_name(f.kind)}),
            };
        }
        dates.push(row);
    }
    let mut surfaces: Vec<String> = Vec::new();
    for p in [
        r"\b(?:[A-Z][a-z]+(?: [A-Z][a-z]+){1,2})\b",
        r"\b[A-Z]{2,6}[0-9]{0,2}\b",
    ] {
        let rx = Regex::new_py(p, false).map_err(Fault::invalid_value)?;
        for m in rx.find_all(&chars) {
            let s: String = chars[m.start()..m.end()].iter().collect();
            if !surfaces.contains(&s) {
                surfaces.push(s);
            }
        }
    }
    surfaces.sort();
    surfaces.truncate(MAX_SURFACES);
    let mut sv: Vec<Value> = Vec::new();
    let mut pool: Vec<String> = Vec::new();
    for s in &surfaces {
        let classify = call("candidates.classify", &json!({"s": s}))?;
        let normalize = call("candidates.normalize", &json!({"s": s}))?;
        let phon = call("candidates.make_form", &json!({"s": s}))?["phon"].clone();
        if classify.is_null() {
            pool.push(s.clone());
        }
        sv.push(json!({"surface": s, "normalize": normalize, "classify": classify, "phon": phon}));
    }
    pool.truncate(MAX_PAIR_SURFACES);
    let mut pairs: Vec<Value> = Vec::new();
    for (k, a) in pool.iter().enumerate() {
        for b in &pool[k + 1..] {
            let r = call("candidates.pair_score", &json!({"a": a, "b": b}))?;
            let sc = r["score_ref"].as_f64().unwrap_or(0.0);
            if sc > 0.0 {
                pairs.push(json!({"a": a, "b": b, "score_q3": r["score_q3"], "reasons": r["reasons"]}));
            }
        }
    }
    Ok(json!({"chunks": chunks, "stats": plan["stats"], "dates": dates, "surfaces": sv, "pairs": pairs}))
}

fn rl_bounds(i: &Value) -> Result<Value, Fault> {
    let n = i.get("n").and_then(Value::as_i64).unwrap_or(0);
    let (lo, hi) = tks_tasks::relations::coverage_bounds(n);
    Ok(json!([lo, hi]))
}

fn rl_normalize(i: &Value) -> Result<Value, Fault> {
    let meta = i
        .get("meta")
        .cloned()
        .filter(|m| m.as_object().is_some_and(|o| !o.is_empty()))
        .unwrap_or_else(|| json!({}));
    Ok(tks_tasks::relations::normalize_item(
        i.get("fact").unwrap_or(&Value::Null),
        &meta,
    ))
}

fn rl_reply_format(i: &Value) -> Result<Value, Fault> {
    Ok(json!(tks_tasks::relations::reply_format(
        i.get("table").is_some_and(tks_core::pyval::truthy)
    )))
}

fn rl_listing(i: &Value) -> Result<Value, Fault> {
    let load = |stage: &str| -> Option<Value> {
        let facts = i.get(stage).filter(|v| tks_core::pyval::truthy(v))?;
        Some(json!({"response": {"facts": facts}}))
    };
    let cap = i
        .get("cap")
        .and_then(Value::as_u64)
        .filter(|c| *c > 0)
        .map_or(tks_tasks::relations::MAX_LISTED, |c| {
            usize::try_from(c).unwrap_or(usize::MAX)
        });
    Ok(json!(tks_tasks::relations::listing_with(&load, cap)))
}

fn rules_of(i: &Value) -> Vec<Value> {
    i.get("digest_rules")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
}

fn rl_guide_body(i: &Value) -> Result<Value, Fault> {
    let rel = i.get("relations").is_some_and(tks_core::pyval::truthy);
    Ok(json!(tks_tasks::guide::guide_body_for(&rules_of(i), Some(rel))))
}

fn rl_guide_version(i: &Value) -> Result<Value, Fault> {
    let rel = i.get("relations").is_some_and(tks_core::pyval::truthy);
    Ok(json!(tks_tasks::guide::guide_version_for(
        &rules_of(i),
        Some(rel)
    )))
}

fn t_slug_ok(i: &Value) -> Result<Value, Fault> {
    Ok(json!(tks_triage::text::slug_ok(req_str(i, "id")?)))
}

fn req<'a>(i: &'a Value, key: &str) -> Result<&'a Value, Fault> {
    i.get(key)
        .ok_or_else(|| Fault::new(FaultKind::MissingKey, format!("'{key}'")))
}

fn req_str<'a>(i: &'a Value, key: &str) -> Result<&'a str, Fault> {
    req(i, key)?
        .as_str()
        .ok_or_else(|| Fault::invalid_type(format!("{key}: expected str")))
}

fn ids_fault(e: &tks_core::Error) -> Fault {
    other(e)
}

fn t_audit_id_for(i: &Value) -> Result<Value, Fault> {
    let forms: Vec<String> = req(i, "forms")?
        .as_array()
        .map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect())
        .unwrap_or_default();
    let seq = req(i, "seq")?
        .as_i64()
        .ok_or_else(|| Fault::invalid_type("seq: expected int"))?;
    let id = tks_triage::audit_id_for(
        seq,
        req_str(i, "source")?,
        req_str(i, "action")?,
        req_str(i, "answer")?,
        &forms,
    )
    .map_err(|e| ids_fault(&e))?;
    Ok(json!(id))
}

fn a_decision_id_for(i: &Value) -> Result<Value, Fault> {
    let seq = req(i, "seq")?
        .as_u64()
        .ok_or_else(|| Fault::invalid_type("seq: expected int"))?;
    let opt = |k: &str| i.get(k).and_then(Value::as_str);
    let ev = i
        .get("evidence")
        .filter(|v| !v.is_null())
        .cloned()
        .unwrap_or_else(|| json!([]));
    let id = tks_autopromote::run::decision_id_for(
        seq,
        req_str(i, "surface_key")?,
        req_str(i, "state")?,
        opt("action"),
        opt("entity_id"),
        opt("detail"),
        i.get("confidence").and_then(Value::as_f64),
        &ev,
    )
    .map_err(|e| ids_fault(&e))?;
    Ok(json!(id))
}

fn a_decision_order(i: &Value) -> Result<Value, Fault> {
    let st =
        SqliteStore::open(":memory:", OpenMode::ReadWrite, "1970-01-01T00:00:00Z").map_err(|e| other(&e))?;
    st.execute_batch("CREATE TABLE auto_decisions_t (decision_id TEXT PRIMARY KEY, created_at TEXT)")
        .map_err(|e| other(&e))?;
    for r in list(i, "rows") {
        st.execute(
            "INSERT INTO auto_decisions_t VALUES (?,?)",
            &[
                json!(s_or(r, "decision_id", "")),
                json!(s_or(r, "created_at", "")),
            ],
        )
        .map_err(|e| other(&e))?;
    }
    let order = |desc: bool| -> Result<Vec<Value>, Fault> {
        let sql = format!(
            "SELECT decision_id FROM auto_decisions_t ORDER BY {}",
            st.dialect().decision_order(desc)
        );
        Ok(st
            .query(&sql, &[])
            .map_err(|e| other(&e))?
            .iter()
            .map(|r| json!(row_str(r, "decision_id")))
            .collect())
    };
    Ok(json!({"asc": order(false)?, "desc": order(true)?}))
}

/// `adapters2._clock(iso, step)`: base + step * n seconds at the n-th reading.
#[derive(Debug)]
struct StepClock {
    base: i64,
    step: i64,
    n: AtomicI64,
}

impl tks_workspace::Clock for StepClock {
    fn now_epoch(&self) -> i64 {
        let n = self.n.fetch_add(1, Ordering::SeqCst) + 1;
        self.base + self.step * n
    }
}

fn a_run_ids(i: &Value) -> Result<Value, Fault> {
    let mut kb = Kb::open(i.get("spec").unwrap_or(&Value::Null))?;
    let base = tks_workspace::parse_iso(req_str(i, "clock")?).ok_or_else(|| Fault::invalid_value("clock"))?;
    let step = i.get("step").and_then(Value::as_i64).unwrap_or(0);
    kb.ws = kb.ws.with_clock(Arc::new(StepClock {
        base,
        step,
        n: AtomicI64::new(0),
    }));
    kb.store.set_clock(kb.ws.store_clock());
    let opts = tks_autopromote::model::RunOpts {
        docs: crate::adapters_ha::docs_arg(i.get("docs")),
        only_docs: None,
        dry_run: false,
        alias_threshold: None,
        new_threshold: None,
        min_confidence: None,
        full: false,
        log_dir: Some(kb.ws.corpus_dir.as_path()),
        quiet: true,
    };
    let rep =
        tks_autopromote::run::run(&kb.store, &kb.ws, &opts, &mut std::io::sink()).map_err(|e| other(&e))?;
    let log_path = kb.ws.corpus_dir.join("registry_log.jsonl");
    let mut log = Vec::new();
    if let Ok(text) = std::fs::read_to_string(&log_path) {
        for ln in text.lines().filter(|l| !l.trim().is_empty()) {
            let mut d: Value =
                serde_json::from_str(ln).map_err(|e| Fault::new(FaultKind::Other, e.to_string()))?;
            if let Some(m) = d.as_object_mut() {
                m.remove("decided_at");
                // the lines an auto decision carries hold their clock too (RE-1): `json.dumps` of each without `decided_at`
                if let Some(Value::Array(ll)) = m.get_mut("log_lines") {
                    for x in ll.iter_mut() {
                        if let Some(Ok(Value::Object(mut o))) = x.as_str().map(serde_json::from_str::<Value>)
                        {
                            o.remove("decided_at");
                            *x = Value::String(tks_core::pyval::py_json_dumps(&Value::Object(o)));
                        }
                    }
                }
            }
            log.push(d);
        }
    }
    let col = |sql: &str, k: &str| -> Result<Vec<Value>, Fault> {
        Ok(kb
            .store
            .query(sql, &[])
            .map_err(|e| other(&e))?
            .iter()
            .map(|r| json!(row_str(r, k)))
            .collect())
    };
    let years: std::collections::BTreeSet<String> = kb
        .store
        .query("SELECT created_at FROM auto_decisions", &[])
        .map_err(|e| other(&e))?
        .iter()
        .map(|r| {
            row_str(r, "created_at")
                .unwrap_or_default()
                .chars()
                .take(4)
                .collect()
        })
        .collect();
    Ok(json!({
        "applied": rep.applied.iter().map(|a| a.res.surface.clone()).collect::<Vec<_>>(),
        "decision_ids": col(&format!("SELECT decision_id FROM auto_decisions ORDER BY {}", kb.store.dialect().decision_order(false)), "decision_id")?,
        "audit_ids": col("SELECT audit_id FROM review_audit ORDER BY seq", "audit_id")?,
        "created_at_years": years,
        "log": log,
    }))
}

/// `adapters2._atomic_snapshot`: the tables a half-applied operation could leave a trace in.
fn atomic_snapshot(kb: &Kb) -> Result<String, Fault> {
    let q = |sql: &str| -> Result<Vec<Value>, Fault> {
        Ok(kb
            .store
            .query(sql, &[])
            .map_err(|e| other(&e))?
            .into_iter()
            .map(Value::Object)
            .collect())
    };
    Ok(json!([
        q("SELECT * FROM clarifications ORDER BY id")?,
        q("SELECT * FROM entities ORDER BY entity_id")?,
        q("SELECT * FROM entity_aliases ORDER BY entity_id, alias")?,
        q("SELECT audit_id, seq, action, answer, undone_at FROM review_audit ORDER BY seq")?,
        q("SELECT * FROM ignore_surfaces ORDER BY surface")?,
        q("SELECT decision_id, state FROM auto_decisions ORDER BY decision_id")?,
        q("SELECT rec_id FROM commitments ORDER BY rec_id")?,
    ])
    .to_string())
}

fn log_text(kb: &Kb) -> String {
    std::fs::read_to_string(kb.ws.corpus_dir.join("registry_log.jsonl")).unwrap_or_default()
}

#[allow(clippy::too_many_lines)] // one scenario table, as in the reference
fn s_atomic(i: &Value) -> Result<Value, Fault> {
    use tks_core::failpoint;
    failpoint::disarm_all();
    let r = s_atomic_inner(i);
    failpoint::disarm_all();
    r
}

#[allow(clippy::too_many_lines)] // one scenario table, as in the reference
fn s_atomic_inner(i: &Value) -> Result<Value, Fault> {
    use tks_core::failpoint;
    use tks_triage::{DecideOpts, decide, undo_audit};
    let mut kb = Kb::open(i.get("spec").unwrap_or(&json!({})))?;
    let sc = req_str(i, "scenario")?;
    let entity = i
        .get("entity")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let corpus = kb.ws.corpus_dir.clone();
    let dopts = || DecideOpts {
        log_dir: Some(corpus.as_path()),
        ..DecideOpts::default()
    };
    let alias = json!({"action": "alias", "entity_id": entity});
    let shed = vec!["Shed Tool".to_string()];
    let mut audit_id = String::new();
    if sc == "answer_unknown_entity" {
        kb.store
            .open_clarification("Shed Tool", "d1", "open", None, None, None)
            .map_err(|e| other(&e))?;
    }
    if sc == "undo_fails_after_log_removal" {
        let res = decide(&kb.store, &shed, &alias, &dopts())
            .map_err(|e| Fault::new(FaultKind::Other, e.to_string()))?;
        audit_id = res["audit_id"].as_str().unwrap_or_default().to_string();
    }
    let before = atomic_snapshot(&kb)?;
    let log0 = log_text(&kb);
    let docs = || crate::adapters_ha::docs_arg(i.get("docs"));
    let fail = |r: Result<(), Fault>| r.is_err();
    let raised = match sc {
        "answer_unknown_entity" => kb
            .store
            .resolve_clarification(
                "Shed Tool",
                "alias",
                Some("no-such-entity"),
                None,
                &kb.store.now_iso(),
            )
            .is_err(),
        "decide_fails_after_log" => {
            failpoint::arm("triage.insert_audit", 1);
            decide(&kb.store, &shed, &alias, &dopts()).is_err()
        }
        "undo_fails_after_log_removal" => {
            failpoint::arm("triage.remove_log_lines_after", 1);
            undo_audit(&kb.store, &audit_id, Some(corpus.as_path())).is_err()
        }
        "run_fails_second_group" => {
            failpoint::arm("autopromote.evaluate_group", 2);
            let o = auto_opts(docs(), corpus.as_path());
            fail(
                tks_autopromote::run::run(&kb.store, &kb.ws, &o, &mut std::io::sink())
                    .map(|_| ())
                    .map_err(|e| other(&e)),
            )
        }
        "apply_doc_fails_partway" => {
            failpoint::arm("commitments.validate_record", 2);
            apply_partway(&kb, i).is_err()
        }
        other_sc => return Err(Fault::new(FaultKind::MissingKey, format!("'{other_sc}'"))),
    };
    failpoint::disarm_all();
    let store_same = atomic_snapshot(&kb)? == before;
    let log_same = log_text(&kb) == log0;
    // the connection is usable afterwards and the operation can be done for real
    let then_ok = match sc {
        "answer_unknown_entity" => {
            kb.store
                .resolve_clarification("Shed Tool", "alias", Some(&entity), None, &kb.store.now_iso())
                .map_err(|e| other(&e))?;
            kb.store
                .resolve_entity("Shed Tool")
                .map_err(|e| other(&e))?
                .as_deref()
                == Some(entity.as_str())
        }
        "decide_fails_after_log" => {
            decide(&kb.store, &shed, &alias, &dopts())
                .map_err(|e| Fault::new(FaultKind::Other, e.to_string()))?;
            kb.store
                .resolve_entity("Shed Tool")
                .map_err(|e| other(&e))?
                .as_deref()
                == Some(entity.as_str())
                && log_text(&kb).matches('\n').count() == log0.matches('\n').count() + 1
        }
        "undo_fails_after_log_removal" => {
            undo_audit(&kb.store, &audit_id, Some(corpus.as_path()))
                .map_err(|e| Fault::new(FaultKind::Other, e.to_string()))?;
            kb.store
                .resolve_entity("Shed Tool")
                .map_err(|e| other(&e))?
                .is_none()
                && tks_registry::parse(log_text(&kb).lines(), true)
                    .is_ok_and(|evs| tks_registry::live(&evs).is_empty())
        }
        "run_fails_second_group" => {
            let o = auto_opts(docs(), corpus.as_path());
            let rep = tks_autopromote::run::run(&kb.store, &kb.ws, &o, &mut std::io::sink())
                .map_err(|e| other(&e))?;
            i.get("applied_after").and_then(Value::as_u64) == Some(rep.applied.len() as u64)
        }
        _ => {
            let n = apply_partway_ok(&mut kb, i)?;
            n.0 == list(i, "records").len() && n.1
        }
    };
    Ok(json!({"raised": raised, "store_same": store_same, "log_same": log_same, "then_ok": then_ok}))
}

fn auto_opts(
    docs: tks_autopromote::model::Docs,
    log_dir: &std::path::Path,
) -> tks_autopromote::model::RunOpts<'_> {
    tks_autopromote::model::RunOpts {
        docs,
        only_docs: None,
        dry_run: false,
        alias_threshold: None,
        new_threshold: None,
        min_confidence: None,
        full: false,
        log_dir: Some(log_dir),
        quiet: true,
    }
}

fn apply_partway(kb: &Kb, i: &Value) -> Result<(), tks_core::Error> {
    let meta = meta_of("2026-03-01", "STT_SUMMARY", "dz");
    let obj = json!({"records": i.get("records").cloned().unwrap_or_else(|| json!([])), "entities": []});
    let mut errs = Vec::new();
    let mut stats = tks_engine::commitments::DocStats::default();
    tks_engine::commitments::apply_doc(
        &kb.store,
        &kb.ws,
        tks_engine::commitments::DocInput {
            id: "dz",
            meta: &meta,
            text: s_or(i, "text", ""),
        },
        &obj,
        &mut errs,
        &mut stats,
    )
    .map(|_| ())
}

fn apply_partway_ok(kb: &mut Kb, i: &Value) -> Result<(usize, bool), Fault> {
    let meta = meta_of("2026-03-01", "STT_SUMMARY", "dz");
    let obj = json!({"records": i.get("records").cloned().unwrap_or_else(|| json!([])), "entities": []});
    let mut errs = Vec::new();
    let mut stats = tks_engine::commitments::DocStats::default();
    let (kept, _) = tks_engine::commitments::apply_doc(
        &kb.store,
        &kb.ws,
        tks_engine::commitments::DocInput {
            id: "dz",
            meta: &meta,
            text: s_or(i, "text", ""),
        },
        &obj,
        &mut errs,
        &mut stats,
    )
    .map_err(|e| other(&e))?;
    Ok((kept, errs.is_empty()))
}

fn c_coverage(i: &Value) -> Result<Value, Fault> {
    let kb = Kb::open(i.get("spec").unwrap_or(&json!({})))?;
    let docs: Option<Vec<String>> = i
        .get("docs")
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect());
    let cov = tks_engine::commitments::coverage_db(&kb.store, docs.as_deref()).map_err(|e| other(&e))?;
    let stated = tks_engine::commitments::stated_count(&kb.store, docs.as_deref()).map_err(|e| other(&e))?;
    Ok(
        json!({"coverage": {"action_records": cov.action_records, "explicit": cov.explicit, "inferred_author": cov.inferred_author,
                           "tbd": cov.tbd, "absent": cov.absent}, "stated": stated}),
    )
}

fn p_now_utc(i: &Value) -> Result<Value, Fault> {
    Ok(json!(tks_tasks::submit::stamp(req_str(i, "clock")?)))
}

fn sh_problem(i: &Value) -> Result<Value, Fault> {
    Ok(json!(tks_owner_rule::shapes::problem(
        req(i, "item")?,
        req_str(i, "kind")?
    )))
}

fn d_anchor_for(i: &Value) -> Result<Value, Fault> {
    let meta = req(i, "meta")?;
    let is_meeting = i.get("is_meeting").and_then(Value::as_bool).unwrap_or(false);
    let a = tks_owner_rule::due_resolve::anchor_for(None, &[], is_meeting, meta)?;
    Ok(a.map_or(Value::Null, |a| json!({"date": a.date, "basis": a.basis})))
}

fn dc_documents_list(i: &Value) -> Result<Value, Fault> {
    let dir = tempfile::tempdir().map_err(|e| Fault::new(FaultKind::Other, e.to_string()))?;
    let corpus = dir.path().join("corpus");
    std::fs::create_dir_all(corpus.join("docs")).map_err(|e| Fault::new(FaultKind::Other, e.to_string()))?;
    let mut man = serde_json::Map::new();
    if let Some(docs) = i.get("docs").and_then(Value::as_object) {
        for (did, d) in docs {
            std::fs::write(corpus.join("docs").join(format!("{did}.md")), s_or(d, "text", ""))
                .map_err(|e| Fault::new(FaultKind::Other, e.to_string()))?;
            man.insert(did.clone(), json!({"date": s_or(d, "date", ""), "type": s_or(d, "type", ""), "file": format!("{did}.md")}));
        }
    }
    std::fs::write(corpus.join("manifest.json"), Value::Object(man).to_string())
        .map_err(|e| Fault::new(FaultKind::Other, e.to_string()))?;
    let store =
        SqliteStore::open(":memory:", OpenMode::ReadWrite, "2026-12-09T00:00:00Z").map_err(|e| other(&e))?;
    store.ensure_commitments().map_err(|e| other(&e))?;
    let cat = tks_engine::read::DocCatalog::new(&store, Some(&corpus)).map_err(|e| other(&e))?;
    let kw = match i.get("state") {
        Some(s) => json!({"state": s}),
        None => json!({}),
    };
    let r = tks_engine::read::documents_list(&cat, &kw).map_err(|e| other(&e))?;
    let ids: Vec<Value> = r["items"]
        .as_array()
        .map_or_else(Vec::new, |a| a.iter().map(|x| x["doc_id"].clone()).collect());
    Ok(json!({"total": r["total"], "ids": ids}))
}
