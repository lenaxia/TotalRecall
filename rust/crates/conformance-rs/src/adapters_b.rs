//! Adapters of the rustB worker (matcher family: `candidates.*`, later `chunker.*`, `retrieve.*`, `scope_match.*`,
//! `ontology.*`, `fold.*`). Same pattern as `adapters.rs`: decode the language-neutral `input`, call the crate, encode the
//! neutral result; a [`Fault`] kind is what an `expected.error` compares. Kept in its own file so two workers can register
//! functions without editing the same table.

// every adapter has the fixed signature `fn(&Value) -> Result<Value, Fault>`, also those that cannot fail
#![allow(clippy::unnecessary_wraps)]

use serde_json::{Value, json};
use tks_candidates as cand;
use tks_chunker as chunker;
use tks_core::Fault;
use tks_matcher as matcher;
use tks_ontology as ontology;
use tks_ontology::fold;

pub type Adapter = fn(&Value) -> Result<Value, Fault>;

/// `(function id, adapter)` of every function of this file.
pub const ADAPTERS: &[(&str, Adapter)] = &[
    ("candidates.pair_score", c_pair_score),
    ("candidates.normalize", c_normalize),
    ("candidates.phonetic_key", c_phonetic_key),
    ("candidates.levenshtein", c_levenshtein),
    ("candidates.make_form", c_make_form),
    ("candidates.token_weights", c_token_weights),
    ("candidates.align_pairs", c_align_pairs),
    ("candidates.pair_conflict", c_pair_conflict),
    ("candidates.token_conflict", c_token_conflict),
    ("candidates.identifier_conflict", c_identifier_conflict),
    ("candidates.stem", c_stem),
    ("candidates.band", c_band),
    ("candidates.classify", c_classify),
    ("candidates.score_forms", c_score_forms),
    ("candidates.propose", c_propose),
    ("candidates.cluster_surfaces", c_cluster_surfaces),
    ("triage.person_shape", m_person_shape),
    ("scope_match.trust_cap", m_trust_cap),
    ("scope_match.is_person_like", m_is_person_like),
    ("retrieve.surface_vs_entity", m_surface_vs_entity),
    ("ontology.slot_key", o_slot_key),
    ("ontology.canonical_qualifiers", o_canonical_qualifiers),
    ("extract.validate_qualifiers", o_validate_qualifiers),
    ("extract.normalize_type_guess", o_normalize_type_guess),
    ("fold.resolve_slot", f_resolve_slot),
    ("fold.resolve_set_slot", f_resolve_set_slot),
    ("fold.resolve_slot_as_of", f_resolve_slot_as_of),
    ("chunker.chunk_document", ch_chunk_document),
    ("chunker.chunk_text", ch_chunk_text),
    ("chunker.row_of", ch_row_of),
    ("chunker.locate", ch_locate),
    ("chunker.norm_ws", ch_norm_ws),
    ("chunker.plan_texts", ch_plan_texts),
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

/// A string parameter; absent or null is `""` (the reference's `s or ""`).
fn str_or_empty(i: &Value, key: &str) -> Result<String, Fault> {
    match i.get(key) {
        None | Some(Value::Null) => Ok(String::new()),
        Some(Value::String(s)) => Ok(s.clone()),
        Some(other) => Err(bad_type(key, "str", other)),
    }
}

/// A required string parameter (`i["key"]`): absent is `missing_key`, null or another type is `invalid_type`.
fn req_str(i: &Value, key: &str) -> Result<String, Fault> {
    match i.get(key) {
        None => Err(Fault::missing_key(key.to_string())),
        Some(Value::String(s)) => Ok(s.clone()),
        Some(other) => Err(bad_type(key, "str", other)),
    }
}

fn opt_bool(i: &Value, key: &str) -> Result<bool, Fault> {
    match i.get(key) {
        None | Some(Value::Null) => Ok(false),
        Some(Value::Bool(b)) => Ok(*b),
        Some(other) => Err(bad_type(key, "bool", other)),
    }
}

fn q3_value(x: f64) -> Result<Value, Fault> {
    Ok(json!(
        i64::try_from(tks_core::numeric::q3(x)?).map_err(|_| Fault::out_of_range("score"))?
    ))
}

fn score_object(score: f64, reasons: &[String]) -> Result<Value, Fault> {
    Ok(json!({"score_q3": q3_value(score)?, "score_ref": score, "reasons": reasons}))
}

fn form_of(i: &Value, key: &str) -> Result<cand::Form, Fault> {
    Ok(cand::make_form(&req_str(i, key)?))
}

fn opt_str(s: Option<String>) -> Value {
    s.map_or(Value::Null, Value::String)
}

// --------------------------------------------------------------------------------------------- candidates

fn c_pair_score(i: &Value) -> Result<Value, Fault> {
    let (score, reasons) = cand::pair_score(&req_str(i, "a")?, &req_str(i, "b")?, opt_bool(i, "person")?);
    score_object(score, &reasons)
}

fn c_normalize(i: &Value) -> Result<Value, Fault> {
    Ok(json!(cand::normalize(&str_or_empty(i, "s")?)))
}

fn c_phonetic_key(i: &Value) -> Result<Value, Fault> {
    Ok(json!(cand::phonetic_key(&str_or_empty(i, "s")?)))
}

fn c_levenshtein(i: &Value) -> Result<Value, Fault> {
    Ok(json!(cand::levenshtein(&req_str(i, "a")?, &req_str(i, "b")?)))
}

fn c_make_form(i: &Value) -> Result<Value, Fault> {
    let f = cand::make_form(&req_str(i, "s")?);
    Ok(
        json!({"toks": f.toks, "stoks": f.stoks, "key": f.key, "compact": f.compact, "phon": f.phon,
              "has_digit": f.has_digit, "idents": f.idents}),
    )
}

fn c_token_weights(i: &Value) -> Result<Value, Fault> {
    let raw = match i.get("surfaces") {
        Some(Value::Array(a)) => a,
        None => return Err(Fault::missing_key("surfaces")),
        Some(other) => return Err(bad_type("surfaces", "list", other)),
    };
    let forms = raw
        .iter()
        .map(|v| match v {
            Value::String(s) => Ok(cand::make_form(s)),
            other => Err(bad_type("surfaces[]", "str", other)),
        })
        .collect::<Result<Vec<_>, _>>()?;
    let mut out = serde_json::Map::new();
    for (k, v) in cand::token_weights(&forms) {
        out.insert(k, q3_value(v)?);
    }
    Ok(Value::Object(out))
}

fn c_align_pairs(i: &Value) -> Result<Value, Fault> {
    let pairs = cand::align_pairs(&form_of(i, "a")?, &form_of(i, "b")?);
    Ok(json!(
        pairs.iter().map(|(x, y)| json!([x, y])).collect::<Vec<_>>()
    ))
}

fn c_pair_conflict(i: &Value) -> Result<Value, Fault> {
    Ok(opt_str(cand::pair_conflict(&req_str(i, "x")?, &req_str(i, "y")?)))
}

fn c_token_conflict(i: &Value) -> Result<Value, Fault> {
    Ok(opt_str(cand::token_conflict(
        &form_of(i, "a")?,
        &form_of(i, "b")?,
    )))
}

fn c_identifier_conflict(i: &Value) -> Result<Value, Fault> {
    Ok(cand::identifier_conflict(&form_of(i, "a")?, &form_of(i, "b")?).map_or(Value::Null, |s| json!(s)))
}

fn c_stem(i: &Value) -> Result<Value, Fault> {
    Ok(json!(cand::stem(&req_str(i, "t")?)))
}

fn c_band(i: &Value) -> Result<Value, Fault> {
    let score = match i.get("score") {
        Some(Value::Number(n)) => n.as_f64().unwrap_or(f64::NAN),
        None => return Err(Fault::missing_key("score")),
        Some(other) => return Err(bad_type("score", "number", other)),
    };
    Ok(json!(cand::band(score)))
}

fn c_classify(i: &Value) -> Result<Value, Fault> {
    Ok(cand::classify(&str_or_empty(i, "s")?).map_or(Value::Null, |s| json!(s)))
}

fn c_score_forms(i: &Value) -> Result<Value, Fault> {
    let weights_from: Vec<cand::Form> = match i.get("weights_from") {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::Array(a)) => a
            .iter()
            .map(|v| match v {
                Value::String(s) => Ok(cand::make_form(s)),
                other => Err(bad_type("weights_from[]", "str", other)),
            })
            .collect::<Result<_, _>>()?,
        Some(other) => return Err(bad_type("weights_from", "list", other)),
    };
    let weights = cand::token_weights(&weights_from);
    let (score, reasons) = cand::score_forms(
        &form_of(i, "a")?,
        &form_of(i, "b")?,
        &weights,
        opt_bool(i, "a_person")?,
        opt_bool(i, "b_person")?,
    );
    score_object(score, &reasons)
}

// --------------------------------------------------------------------------------------------- chunker

fn usize_field(cfg: &serde_json::Map<String, Value>, key: &str, default: usize) -> Result<usize, Fault> {
    match cfg.get(key) {
        None | Some(Value::Null) => Ok(default),
        Some(Value::Number(n)) if !n.is_f64() => n
            .as_u64()
            .and_then(|x| usize::try_from(x).ok())
            .ok_or_else(|| Fault::invalid_value(format!("config.{key} must be >= 0"))),
        Some(other) => Err(bad_type(&format!("config.{key}"), "int", other)),
    }
}

fn chunk_config(i: &Value) -> Result<chunker::ChunkConfig, Fault> {
    let empty = serde_json::Map::new();
    let cfg = match i.get("config") {
        None | Some(Value::Null) => &empty,
        Some(Value::Object(m)) => m,
        Some(other) => return Err(bad_type("config", "dict", other)),
    };
    let d = chunker::ChunkConfig::default();
    Ok(chunker::ChunkConfig {
        chunk_target: usize_field(cfg, "chunk_target", d.chunk_target)?,
        chunk_hard_max: usize_field(cfg, "chunk_hard_max", d.chunk_hard_max)?,
        table_row_group: usize_field(cfg, "table_row_group", d.table_row_group)?,
        overlap_max_chars: usize_field(cfg, "overlap_max_chars", d.overlap_max_chars)?,
        min_chunk: usize_field(cfg, "min_chunk", d.min_chunk)?,
        min_adopted_piece: usize_field(cfg, "min_adopted_piece", d.min_adopted_piece)?,
        lead_in_max: usize_field(cfg, "lead_in_max", d.lead_in_max)?,
    })
}

fn forced_breaks(i: &Value) -> Result<Vec<i64>, Fault> {
    match i.get("forced_breaks") {
        None | Some(Value::Null) => Ok(Vec::new()),
        Some(Value::Array(a)) => a
            .iter()
            .map(|v| v.as_i64().ok_or_else(|| bad_type("forced_breaks[]", "int", v)))
            .collect(),
        Some(other) => Err(bad_type("forced_breaks", "list", other)),
    }
}

fn plan_of(i: &Value) -> Result<(String, chunker::Plan), Fault> {
    let text = req_str(i, "text")?;
    let plan = chunker::chunk_document(&text, &chunk_config(i)?, &forced_breaks(i)?);
    Ok((text, plan))
}

fn chunk_index(i: &Value, plan: &chunker::Plan) -> Result<usize, Fault> {
    let idx = match i.get("index") {
        None | Some(Value::Null) => 0,
        Some(v) => v.as_i64().ok_or_else(|| bad_type("index", "int", v))?,
    };
    let n = i64::try_from(plan.chunks.len()).unwrap_or(i64::MAX);
    let at = if idx < 0 { idx + n } else { idx };
    usize::try_from(at)
        .ok()
        .filter(|a| *a < plan.chunks.len())
        .ok_or_else(|| Fault::out_of_range("list index out of range"))
}

fn ch_chunk_document(i: &Value) -> Result<Value, Fault> {
    let (_, plan) = plan_of(i)?;
    serde_json::to_value(&plan).map_err(|e| Fault::new(tks_core::FaultKind::Other, e.to_string()))
}

fn ch_chunk_text(i: &Value) -> Result<Value, Fault> {
    let (text, plan) = plan_of(i)?;
    let k = chunk_index(i, &plan)?;
    Ok(json!(chunker::chunk_text(&text, &plan.chunks[k])))
}

fn ch_row_of(i: &Value) -> Result<Value, Fault> {
    let (_, plan) = plan_of(i)?;
    let k = chunk_index(i, &plan)?;
    let offset = match i.get("offset") {
        None => return Err(Fault::missing_key("offset")),
        Some(v) => v.as_i64().ok_or_else(|| bad_type("offset", "int", v))?,
    };
    // `r["start"] <= offset < r["end"] + 1` with a negative offset never holds
    Ok(usize::try_from(offset)
        .ok()
        .and_then(|o| chunker::row_of(&plan.chunks[k], o))
        .map_or(Value::Null, |n| json!(n)))
}

fn ch_locate(i: &Value) -> Result<Value, Fault> {
    let start = match i.get("start") {
        None | Some(Value::Null) => 0,
        Some(v) => v.as_i64().ok_or_else(|| bad_type("start", "int", v))?,
    };
    let r = chunker::locate(&req_str(i, "text")?, &req_str(i, "quote")?, start);
    Ok(r.map_or(Value::Null, |(s, e)| json!({"start": s, "end": e})))
}

fn ch_norm_ws(i: &Value) -> Result<Value, Fault> {
    Ok(json!(chunker::norm_ws(&str_or_empty(i, "s")?)))
}

fn ch_plan_texts(i: &Value) -> Result<Value, Fault> {
    let (text, plan) = plan_of(i)?;
    Ok(json!(plan
        .chunks
        .iter()
        .map(|c| json!({"start": c.start, "end": c.end, "own_start": c.own_start, "header_repeat": c.header_repeat,
                        "text": chunker::chunk_text(&text, c)}))
        .collect::<Vec<_>>()))
}

// --------------------------------------------------------------------------------------------- matcher

fn opt_string(i: &Value, key: &str) -> Result<Option<String>, Fault> {
    match i.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => Ok(Some(s.clone())),
        Some(other) => Err(bad_type(key, "str", other)),
    }
}

/// `registry` as the adapters of the reference build it: `Store.add_entity` for each entry, in order.
fn registry_of(v: &Value) -> Result<matcher::Registry, Fault> {
    let Value::Array(rows) = v else {
        return Err(bad_type("registry", "list", v));
    };
    let mut reg = matcher::Registry::new();
    for e in rows {
        let aliases: Vec<String> = match e.get("aliases") {
            None | Some(Value::Null) => Vec::new(),
            Some(Value::Array(a)) => a
                .iter()
                .map(|x| {
                    x.as_str()
                        .map(str::to_string)
                        .ok_or_else(|| bad_type("aliases[]", "str", x))
                })
                .collect::<Result<_, _>>()?,
            Some(other) => return Err(bad_type("aliases", "list", other)),
        };
        reg.add_entity(
            &req_str(e, "entity_id")?,
            &req_str(e, "type")?,
            &req_str(e, "name")?,
            &aliases,
        );
    }
    Ok(reg)
}

fn c_propose(i: &Value) -> Result<Value, Fault> {
    let reg = registry_of(i.get("registry").ok_or_else(|| Fault::missing_key("registry"))?)?;
    let top = match i.get("top") {
        None | Some(Value::Null) => 3,
        Some(v) => usize::try_from(v.as_i64().ok_or_else(|| bad_type("top", "int", v))?).unwrap_or(0),
    };
    let out = matcher::propose(
        &req_str(i, "surface")?,
        &reg,
        opt_string(i, "type_guess")?.as_deref(),
        top,
    );
    let rows = out
        .iter()
        .map(|o| {
            Ok(json!({"entity_id": o.entity_id, "score_q3": q3_value(o.score)?, "score_ref": o.score, "band": o.band,
                      "reasons": o.reasons}))
        })
        .collect::<Result<Vec<_>, Fault>>()?;
    Ok(Value::Array(rows))
}

fn doc_label(v: &Value) -> String {
    v.as_str()
        .map_or_else(|| tks_core::ids::canonical_json(v), str::to_string)
}

fn c_cluster_surfaces(i: &Value) -> Result<Value, Fault> {
    let Some(Value::Object(raw)) = i.get("items") else {
        return Err(Fault::missing_key("items"));
    };
    let mut items = std::collections::BTreeMap::new();
    for (surface, v) in raw {
        let docs = match v.get("docs") {
            None | Some(Value::Null) => matcher::Docs::Count(0),
            Some(Value::Array(a)) => matcher::Docs::Set(a.iter().map(doc_label).collect()),
            Some(Value::Number(n)) if !n.is_f64() => matcher::Docs::Count(n.as_i64().unwrap_or(0)),
            Some(other) => return Err(bad_type("docs", "int|list", other)),
        };
        items.insert(
            surface.clone(),
            matcher::Item {
                docs,
                type_guess: opt_string(v, "type_guess")?,
            },
        );
    }
    let reg = match i.get("registry") {
        None | Some(Value::Null) => None,
        Some(v) => Some(registry_of(v)?),
    };
    let threshold = match i.get("threshold") {
        None | Some(Value::Null) => tks_candidates::LIKELY,
        Some(v) => v.as_f64().ok_or_else(|| bad_type("threshold", "number", v))?,
    };
    let clusters = matcher::cluster_surfaces(&items, reg.as_ref(), threshold);
    let rows = clusters
        .iter()
        .map(|c| {
            let members = c
                .members
                .iter()
                .map(|m| Ok(json!({"surface": m.surface, "docs": m.docs, "score_q3": q3_value(m.score)?})))
                .collect::<Result<Vec<_>, Fault>>()?;
            let suggestion = match &c.suggestion {
                None => Value::Null,
                Some(s) => json!({"entity_id": s.entity_id, "score_q3": q3_value(s.score)?, "band": s.band}),
            };
            Ok(
                json!({"head": c.head, "members": members, "doc_count": c.doc_count, "docs": c.docs,
                      "type_guess": c.type_guess, "suggestion": suggestion}),
            )
        })
        .collect::<Result<Vec<_>, Fault>>()?;
    Ok(Value::Array(rows))
}

fn m_person_shape(i: &Value) -> Result<Value, Fault> {
    Ok(matcher::person_shape(&str_or_empty(i, "s")?).map_or(Value::Null, |s| json!(s)))
}

fn truthy(v: Option<&Value>) -> bool {
    match v {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_f64().is_some_and(|x| x != 0.0),
        Some(Value::String(s)) => !s.is_empty(),
        Some(Value::Array(a)) => !a.is_empty(),
        Some(Value::Object(o)) => !o.is_empty(),
    }
}

fn m_trust_cap(i: &Value) -> Result<Value, Fault> {
    let trust = match i.get("trust") {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) => Some(s.as_str()),
        // any other hashable value is an unknown trust: the reference reads it as `advisory`
        Some(_) => Some(""),
    };
    let verified = match i.get("verified") {
        Some(Value::Bool(b)) => Some(*b),
        _ => None,
    };
    q3_value(matcher::trust_cap(
        trust,
        truthy(i.get("cited")),
        truthy(i.get("unverified")),
        verified,
    ))
}

fn m_is_person_like(i: &Value) -> Result<Value, Fault> {
    Ok(json!(matcher::is_person_like(
        &str_or_empty(i, "s")?,
        opt_string(i, "type_guess")?.as_deref()
    )))
}

fn m_surface_vs_entity(i: &Value) -> Result<Value, Fault> {
    let reg = registry_of(i.get("registry").ok_or_else(|| Fault::missing_key("registry"))?)?;
    let retriever = matcher::Retriever::new(&reg);
    let r = retriever.surface_vs_entity(
        &req_str(i, "surface")?,
        &req_str(i, "entity_id")?,
        opt_string(i, "type_guess")?.as_deref(),
        truthy(i.get("weak")),
    )?;
    match r {
        None => Ok(Value::Null),
        Some(m) => Ok(
            json!({"kind": m.kind, "score_q3": q3_value(m.score)?, "score_ref": m.score, "reasons": m.reasons}),
        ),
    }
}

// --------------------------------------------------------------------------------------------- ontology

/// `qualifiers` of a case: an object whose values are strings (the spec requires strings; the reference would print `True`/`1.0`).
fn qualifier_pairs(i: &Value) -> Result<Vec<(String, String)>, Fault> {
    match i.get("qualifiers") {
        None | Some(Value::Null) => Ok(Vec::new()),
        Some(Value::Object(m)) => m
            .iter()
            .map(|(k, v)| match v {
                Value::String(s) => Ok((k.clone(), s.clone())),
                other => Err(bad_type(&format!("qualifiers.{k}"), "str", other)),
            })
            .collect(),
        Some(other) => Err(bad_type("qualifiers", "dict", other)),
    }
}

fn borrowed(pairs: &[(String, String)]) -> impl Iterator<Item = (&str, &str)> {
    pairs.iter().map(|(k, v)| (k.as_str(), v.as_str()))
}

fn o_slot_key(i: &Value) -> Result<Value, Fault> {
    let pairs = qualifier_pairs(i)?;
    Ok(json!(ontology::slot_key(
        &req_str(i, "subject")?,
        &req_str(i, "predicate")?,
        borrowed(&pairs)
    )))
}

fn o_canonical_qualifiers(i: &Value) -> Result<Value, Fault> {
    let pairs = qualifier_pairs(i)?;
    Ok(json!(ontology::canonical_qualifiers(borrowed(&pairs))))
}

fn o_validate_qualifiers(i: &Value) -> Result<Value, Fault> {
    let predicate = i.get("predicate").unwrap_or(&Value::Null);
    match ontology::validate_qualifiers_value(predicate, i.get("qualifiers")) {
        Ok(q) => Ok(json!({"qualifiers": Value::Object(q)})),
        Err(ontology::OntologyError::BadType(_)) => Ok(json!({"rejected": "bad_type"})),
        Err(ontology::OntologyError::Fault(f)) => Err(f),
        Err(_) => Ok(json!({"rejected": "qualifier_not_allowed"})),
    }
}

fn o_normalize_type_guess(i: &Value) -> Result<Value, Fault> {
    // a guess that is not a string reads as empty, as in the reference
    let guess = i.get("guess").and_then(Value::as_str).unwrap_or("");
    Ok(json!(ontology::normalize_type_guess(guess)))
}

// --------------------------------------------------------------------------------------------- fold

fn fold_fact(d: &Value) -> Result<fold::Fact, Fault> {
    let quals = match d.get("qualifiers") {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::Array(a)) => a
            .iter()
            .map(|v| {
                v.as_str()
                    .map(str::to_string)
                    .ok_or_else(|| bad_type("qualifiers[]", "str", v))
            })
            .collect::<Result<_, _>>()?,
        Some(other) => return Err(bad_type("qualifiers", "list", other)),
    };
    Ok(fold::Fact {
        fact_id: req_str(d, "fact_id")?,
        subject: req_str(d, "subject")?,
        predicate: req_str(d, "predicate")?,
        qualifiers: quals,
        object: req_str(d, "object")?,
        valid_from: req_str(d, "valid_from")?,
        assertion_mode: req_str(d, "assertion_mode")?,
        source_fidelity: req_str(d, "source_fidelity")?,
        supersedes: opt_string(d, "supersedes")?,
        slot_key: opt_string(d, "slot_key")?.unwrap_or_default(),
        dismissed: truthy(d.get("dismissed")),
        observed_at: opt_string(d, "observed_at")?.unwrap_or_default(),
    })
}

pub(crate) fn fold_facts(i: &Value) -> Result<Vec<fold::Fact>, Fault> {
    match i.get("facts") {
        Some(Value::Array(a)) => a.iter().map(fold_fact).collect(),
        None => Err(Fault::missing_key("facts")),
        Some(other) => Err(bad_type("facts", "list", other)),
    }
}

fn close_edges(i: &Value) -> Result<Vec<(String, String)>, Fault> {
    match i.get("close_edges") {
        None | Some(Value::Null) => Ok(Vec::new()),
        Some(Value::Array(a)) => a
            .iter()
            .map(|e| match e.as_array().map(Vec::as_slice) {
                Some([Value::String(t), Value::String(vf)]) => Ok((t.clone(), vf.clone())),
                _ => Err(bad_type("close_edges[]", "[str, str]", e)),
            })
            .collect(),
        Some(other) => Err(bad_type("close_edges", "list", other)),
    }
}

fn fold_result(r: &fold::Resolution) -> Value {
    let ids = |xs: &[fold::Fact]| xs.iter().map(|f| f.fact_id.clone()).collect::<Vec<_>>();
    json!({"status": r.status, "winner": r.winner.as_ref().map(|f| f.fact_id.clone()), "shadowed": ids(&r.shadowed),
           "sides": ids(&r.sides), "evidence": ids(&r.evidence), "dismissed": ids(&r.dismissed),
           "decomposed_into": r.decomposed_into, "conflicts": ids(&r.conflicts)})
}

fn f_resolve_slot(i: &Value) -> Result<Value, Fault> {
    Ok(fold_result(&fold::resolve_slot(
        &fold_facts(i)?,
        &close_edges(i)?,
    )?))
}

fn f_resolve_set_slot(i: &Value) -> Result<Value, Fault> {
    Ok(fold_result(&fold::resolve_set_slot(&fold_facts(i)?)))
}

fn f_resolve_slot_as_of(i: &Value) -> Result<Value, Fault> {
    let as_of = req_str(i, "as_of")?;
    Ok(fold_result(&fold::resolve_slot_as_of(
        &fold_facts(i)?,
        &as_of,
        &close_edges(i)?,
    )?))
}
