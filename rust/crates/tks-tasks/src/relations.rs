//! The `relations` step (`tks/passes_relations.py`): one more step per chunk, after pass 3, that lists RELATIONS as facts in a short
//! format. Text shown to the agent (guide section, task, reply format, "already extracted" listing), the coverage proof
//! (`items_checked`), `normalize_item` (fills the rest of the fact format) and `validate` (the same fact validation as every
//! other fact, `extract.validate_fact`).

use crate::config::{PASS3_PARAGRAPH_MIN_SLACK, PASS3_PARAGRAPH_TOLERANCE};
use crate::session::{ChunkInfo, Session};
use crate::validate::{Checked, paragraph_count, slack};
use serde_json::{Map, Value, json};
use tks_chunker::norm_ws;
use tks_core::pyval::truthy;
use tks_engine::registry::StoreRegistry;
use tks_ontology::{ASSERTION_MODES, ENTITY_TYPES, PREDICATES, STATUS_VALUES, json_type, py_repr};
use tks_textnorm::quote_in_text;
use tks_validate::extract::validate_fact;

pub const STAGE: &str = "relations";
/// `fact["pass"]`, staged flag `pass:relations`.
pub const PROVENANCE: &str = "relations";
const ANSWER_KEYS: [&str; 3] = ["facts", "items_checked", "no_relations"];
/// facts of the chunk shown as "already extracted" (compact prompt)
pub const MAX_LISTED: usize = 14;
const LIST_QUOTE_CHARS: usize = 50;

fn sorted_join(items: &[&str], sep: &str) -> String {
    let mut v: Vec<&str> = items.to_vec();
    v.sort_unstable();
    v.join(sep)
}

fn predicate_help() -> String {
    format!(
        "uses = X calls / reads / runs on Y; depends_on = X after / blocked by / cannot launch without Y (X contributes to Y: Y depends_on X); owns = who owns the named thing the quote says is owned (never an action item); member_of / reports_to = membership, reporting; status = state of a named thing ({}); target_date = deadline / ECD / due date of a named thing (a part's / phase's date: qualifiers.milestone); replaces = subject is the NEW thing (Y deprecated in favor of X: X replaces Y); part_of = subject is a component of the object; related_to = linked, how unstated (last resort)",
        sorted_join(STATUS_VALUES, ", ")
    )
}

/// The relations part of the guide (printed once by `passes guide`).
#[must_use]
pub fn guide_section() -> String {
    let modes: Vec<&str> = ASSERTION_MODES
        .iter()
        .copied()
        .filter(|m| *m != "RETRACTION")
        .collect();
    format!(
        "## 8. Relations pass (step `relations`, one per chunk, after pass 3)\n\
- Goal: list every RELATION between two named things that the chunk states, as FACTS (no records). Read sentence by sentence; dependencies first.\n\
- Answer: {{\"facts\": [relation, ...], \"items_checked\": N}} (+ \"no_relations\": true when you list none). `{{}}` is never valid.\n\
- relation: {{\"subject\", \"predicate\", \"object\", \"quote\"}} + optional hints: subject_type_guess, object_type_guess ({}|unknown), object_kind (entity|value), object_raw + date_direction (target_date without a year), assertion_mode ({}; default OBSERVATION; HEDGED / CONDITIONAL when the text is speculative or gated), valid_from. Code fills the rest of the fact format. Predicates: {}.\n\
- Endpoints may be anything the text names, known or not: unknown services, teams, projects, work items and activities are fine (open world: they are staged for review, never an error). Use the surface as written. Never invent an endpoint; both must be named in the chunk (or be the document's own subject).\n\
- One relation per distinct pair; the same subject may have several (several `uses` is normal). A relation stated twice: once. Do not repeat the facts listed as already extracted.\n\
- quote = the shortest verbatim span of the chunk that states the relation (a sentence, a list line).\n\
- items_checked = the number of blocks separated by blank lines you read in the chunk text (a heading directly followed by its text is ONE block; ignore the marker lines the tool added), or the number of data rows of a table chunk. Required in every answer; a wrong count is rejected. A chunk without any relation: {{\"facts\": [], \"no_relations\": true, \"items_checked\": N}}.\n",
        sorted_join(ENTITY_TYPES, ", "),
        sorted_join(&modes, ", "),
        predicate_help()
    )
}

pub const TASK: &str = "TASK relations: read the chunk sentence by sentence and list every RELATION between two named things as facts (not records). Dependencies first: X calls / relies on / runs on / is built on / reads from / publishes to Y -> uses; X comes after / is blocked by / cannot launch without Y -> depends_on. Then who owns which named thing -> owns (an action item is not an owns object); membership and reporting; the status of a named thing; deadlines and target dates. Unknown services, teams, projects and work items are fine as endpoints (use the surface as written). Every relation needs a verbatim quote.";

// ------------------------------------------------------------------------------------------------ precision filter (decision XF-3)

/// `RELATION_PREDICATES`: what the filter looks at.
pub const RELATION_PREDICATES: [&str; 6] = [
    "uses",
    "depends_on",
    "part_of",
    "replaces",
    "related_to",
    "member_of",
];
/// `TYPED`: an object of one of these types is a thing, not a concept.
pub const TYPED: [&str; 4] = ["Service", "Project", "Team", "Person"];

/// `resolver(store)`: `resolve(surface) -> (entity id, type)` over the store's registry, memoised.
pub struct Resolver<'s> {
    store: &'s dyn tks_store::Store,
    /// surface -> (entity id, type)
    memo: std::collections::HashMap<String, (Option<String>, Option<String>)>,
}

impl std::fmt::Debug for Resolver<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Resolver")
            .field("memo", &self.memo)
            .finish_non_exhaustive()
    }
}

impl<'s> Resolver<'s> {
    #[must_use]
    pub fn new(store: &'s dyn tks_store::Store) -> Self {
        Self {
            store,
            memo: std::collections::HashMap::new(),
        }
    }

    /// `(entity id, type)` of a surface; `(None, None)` when it resolves to nothing.
    pub fn resolve(
        &mut self,
        s: &str,
    ) -> std::result::Result<(Option<String>, Option<String>), tks_core::Error> {
        if let Some(v) = self.memo.get(s) {
            return Ok(v.clone());
        }
        let eid = self.store.resolve_entity(s)?.filter(|e| !e.is_empty());
        let ty = match &eid {
            Some(e) => self.store.entity_type(e)?,
            None => None,
        };
        self.memo.insert(s.to_string(), (eid.clone(), ty.clone()));
        Ok((eid, ty))
    }
}

/// `str.capitalize()`: the first character upper-cased, the rest lower-cased.
fn capitalize(s: &str) -> String {
    let mut cs = s.chars();
    cs.next().map_or_else(String::new, |c| {
        c.to_uppercase().chain(cs.flat_map(char::to_lowercase)).collect()
    })
}

/// `object_typed(f, resolve)`: is the object of a relation fact explicitly a thing (a registered entity of a [`TYPED`] type, or,
/// unregistered, typed so by the extractor)?
pub fn object_typed(f: &Value, resolver: &mut Resolver<'_>) -> std::result::Result<bool, tks_core::Error> {
    let (eid, ty) = match f.get("object") {
        Some(Value::String(o)) => resolver.resolve(o)?,
        _ => (None, None),
    };
    if eid.is_some() {
        return Ok(ty.as_deref().is_some_and(|t| TYPED.contains(&t)));
    }
    Ok(match f.get("object_type_guess") {
        Some(Value::String(g)) => {
            TYPED.contains(&capitalize(g.trim_matches(tks_textnorm::is_py_space)).as_str())
        }
        _ => false,
    })
}

/// `filter_answer(resp, resolve)`: the answer with the relation facts whose object is not explicitly typed removed, and the removed
/// facts. Other facts are kept.
pub fn filter_answer(
    resp: Value,
    resolver: &mut Resolver<'_>,
) -> std::result::Result<(Value, Vec<Value>), tks_core::Error> {
    let Some(facts) = resp.get("facts").and_then(Value::as_array) else {
        return Ok((resp, Vec::new()));
    };
    if !resp.is_object() {
        return Ok((resp, Vec::new()));
    }
    let (mut keep, mut drop) = (Vec::new(), Vec::new());
    for f in facts {
        let rel = f
            .get("predicate")
            .and_then(Value::as_str)
            .is_some_and(|p| RELATION_PREDICATES.contains(&p));
        if f.is_object() && rel && !object_typed(f, resolver)? {
            drop.push(f.clone());
        } else {
            keep.push(f.clone());
        }
    }
    if drop.is_empty() {
        return Ok((resp, drop));
    }
    let mut out = resp;
    if let Some(o) = out.as_object_mut() {
        o.insert("facts".into(), Value::Array(keep));
    }
    Ok((out, drop))
}

/// `reply_format(table)`.
#[must_use]
pub fn reply_format(table: bool) -> String {
    let unit = if table {
        "data rows read"
    } else {
        "blank-line-separated blocks of the chunk text"
    };
    let preds: Vec<&str> = PREDICATES.iter().map(|p| p.id).collect();
    format!(
        "{{\"facts\": [{{\"subject\": \"...\", \"predicate\": \"{}\", \"object\": \"...\", \"quote\": \"verbatim\", \"subject_type_guess\": \"...\", \"object_type_guess\": \"...\", \"object_raw\": \"date text, target_date without a year\", \"assertion_mode\": \"optional\"}}], \"items_checked\": N ({unit}), \"no_relations\": true (only when facts is empty)}}. Only these keys; hints are optional; code fills the rest.",
        preds.join("|")
    )
}

fn py_str_of(v: Option<&Value>) -> String {
    match v {
        None | Some(Value::Null) => "None".into(),
        Some(Value::String(s)) => s.clone(),
        Some(other) => tks_ontology::show(other),
    }
}

/// `listing(sess, chunk, cap)`: the facts already extracted from this chunk (passes 2-3), one short line each.
/// `load(stage)` is `sess.load_resp(stage, chunk id)`.
pub fn listing_with(load: &dyn Fn(&str) -> Option<Value>, cap: usize) -> String {
    let mut lines: Vec<String> = Vec::new();
    for stage in ["pass2", "pass3"] {
        let st = load(stage);
        let facts = st
            .as_ref()
            .and_then(|s| s.get("response"))
            .and_then(|r| r.get("facts"))
            .and_then(Value::as_array);
        for f in facts.into_iter().flatten() {
            if f.is_object() {
                let q: String = norm_ws(f.get("quote").and_then(Value::as_str).unwrap_or(""))
                    .chars()
                    .take(LIST_QUOTE_CHARS)
                    .collect();
                lines.push(format!(
                    "- {} | {} | {}   [\"{q}\"]",
                    py_str_of(f.get("subject")),
                    py_str_of(f.get("predicate")),
                    py_str_of(f.get("object"))
                ));
            }
        }
    }
    let shown = &lines[..lines.len().min(cap)];
    let more = if lines.len() > shown.len() {
        format!("\n(+{} more)", lines.len() - shown.len())
    } else {
        String::new()
    };
    format!(
        "Facts already extracted from this chunk by passes 2-3 ({}; do not repeat them):\n{}{more}",
        lines.len(),
        if shown.is_empty() {
            "(none)".to_string()
        } else {
            shown.join("\n")
        }
    )
}

/// `listing(sess, chunk, cap)` of a session.
#[must_use]
pub fn listing(sess: &Session<'_>, chunk: &ChunkInfo, cap: usize) -> String {
    listing_with(&|stage| sess.load_resp(stage, &chunk.id), cap)
}

/// `coverage_bounds(m)`: accepted range of `items_checked` for a chunk with `m` blocks.
#[must_use]
pub fn coverage_bounds(m: i64) -> (i64, i64) {
    let sl = slack(m, PASS3_PARAGRAPH_TOLERANCE, PASS3_PARAGRAPH_MIN_SLACK);
    (if m != 0 { 1.max(m - sl) } else { 0 }, m + sl)
}

/// `coverage(sess, chunk, obj)`: the `items_checked` proof -> (errors, coverage dict stored with the step).
#[must_use]
pub fn coverage(sess: &Session<'_>, chunk: &ChunkInfo, obj: &Value) -> (Vec<String>, Value) {
    let n = obj
        .get("items_checked")
        .and_then(Value::as_i64)
        .filter(|n| (0..=1_000_000_000).contains(n));
    let m = paragraph_count(sess, chunk);
    let unit = if chunk.kind == "table" {
        "data rows"
    } else {
        "blocks separated by blank lines"
    };
    let Some(n) = n else {
        return (
            vec![format!(
                "items_checked is required for the relations step: the number of {unit} you read in this chunk (it has {m}), as an integer"
            )],
            json!({}),
        );
    };
    let (lo, hi) = coverage_bounds(m);
    if n < lo || n > hi {
        return (
            vec![format!(
                "you reported items_checked={n} but the chunk has {m} {unit} (accepted {lo}-{hi}): read the whole chunk and count the {unit} of the chunk text only"
            )],
            json!({}),
        );
    }
    (Vec::new(), json!({"items_checked": n, "items_total": m}))
}

/// `normalize_item(f, meta)`: fill the fields the short relation format leaves out.
#[must_use]
pub fn normalize_item(f: &Value, meta: &Value) -> Value {
    let mut g: Map<String, Value> = f.as_object().cloned().unwrap_or_default();
    let pred = g.get("predicate").and_then(Value::as_str).map(str::to_string);
    if !g.contains_key("qualifiers") || g["qualifiers"].is_null() {
        g.insert("qualifiers".into(), json!({}));
    }
    if !g.get("assertion_mode").is_some_and(truthy) {
        g.insert("assertion_mode".into(), json!("OBSERVATION"));
    }
    if g.get("object_kind").is_none_or(Value::is_null) {
        let kind = if matches!(pred.as_deref(), Some("status" | "target_date")) {
            "value"
        } else {
            "entity"
        };
        g.insert("object_kind".into(), json!(kind));
    }
    let date = meta.get("date").cloned().unwrap_or(Value::Null);
    if !g.get("time_resolution").is_some_and(truthy) {
        if g.get("valid_from").is_some_and(truthy) || g.get("valid_from_raw").is_some_and(truthy) {
            g.insert("time_resolution".into(), json!("EXPLICIT_DATE"));
        } else {
            g.insert("time_resolution".into(), json!("DEFAULTED_TO_OBSERVED"));
            g.insert("valid_from".into(), date);
        }
    } else if g["time_resolution"] == json!("DEFAULTED_TO_OBSERVED")
        && !g.get("valid_from").is_some_and(truthy)
    {
        g.insert("valid_from".into(), date);
    }
    if pred.as_deref() == Some("status")
        && let Some(Value::String(o)) = g.get("object")
    {
        let v = crate::util::py_strip(o).to_lowercase();
        g.insert("object".into(), json!(v));
    }
    g.insert("pass".into(), json!(PROVENANCE));
    Value::Object(g)
}

/// `validate(sess, chunk, obj, drop_invalid)`: a relations answer -> clean `{facts, coverage}` or the errors.
#[allow(clippy::too_many_lines)] // `validate` of the reference, statement for statement
pub fn validate(
    sess: &Session<'_>,
    chunk: &ChunkInfo,
    obj: &Value,
    drop_invalid: bool,
) -> crate::session::Result<Checked> {
    let (mut errs, mut warns, mut dropped): (Vec<String>, Vec<String>, Vec<Value>) =
        (Vec::new(), Vec::new(), Vec::new());
    let mut obj = obj;
    if let Some(m) = obj.as_object()
        && m.len() == 1
        && let Some(inner) = m.get(&sess.doc_id).filter(|v| v.is_object())
    {
        obj = inner;
    }
    let fail = |errors: Vec<String>, warnings: Vec<String>| Checked {
        clean: None,
        errors,
        warnings,
        dropped: Vec::new(),
    };
    let Some(m) = obj.as_object() else {
        return Ok(fail(vec!["the response must be one JSON object".into()], warns));
    };
    if m.is_empty() {
        return Ok(fail(
            vec![format!(
                "an empty object `{{}}` is not an answer for relations {}: reply with {{\"facts\": [...], \"items_checked\": N}} or, when the chunk states no relation, {{\"facts\": [], \"no_relations\": true, \"items_checked\": N}}",
                chunk.id
            )],
            warns,
        ));
    }
    let mut extra: Vec<&str> = m
        .keys()
        .filter(|k| {
            !ANSWER_KEYS.contains(&k.as_str()) && !crate::validate::IDENTITY_KEYS.contains(&k.as_str())
        })
        .map(String::as_str)
        .collect();
    extra.sort_unstable();
    if !extra.is_empty() {
        warns.push(format!(
            "ignored keys (the relations step takes only facts, items_checked, no_relations): {}",
            extra.join(", ")
        ));
    }
    let ctext = sess.ctext(chunk);
    let facts_in: Vec<Value> = match m.get("facts") {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::Array(a)) => a.clone(),
        Some(other) => {
            return Ok(fail(
                vec![format!(
                    "bad type: facts must be a list, got {}",
                    json_type(other)
                )],
                warns,
            ));
        }
    };
    let reg = StoreRegistry::new(sess.store);
    let mut clean_facts: Vec<Value> = Vec::new();
    for (i, f) in facts_in.iter().enumerate() {
        let mut e: Option<String> = None;
        if f.is_object() {
            let q = f.get("quote");
            if let Some(q) = q.filter(|q| !q.is_null() && !q.is_string()) {
                e = Some(format!("bad type: quote must be a string, got {}", json_type(q)));
            } else {
                let qn = q.and_then(Value::as_str).map(norm_ws).unwrap_or_default();
                if qn.is_empty() {
                    e = Some("quote is missing".into());
                } else if !quote_in_text(&qn, &ctext) {
                    let head: String = qn.chars().take(70).collect();
                    e = Some(format!(
                        "quote is not a verbatim substring of this chunk ({}): {}; copy it from the CHUNK TEXT of this step",
                        chunk.id,
                        py_repr(&head)
                    ));
                }
            }
        } else {
            e = Some("fact is not an object".into());
        }
        let mut g = Value::Null;
        if e.is_none() {
            g = normalize_item(f, &sess.meta);
            if let Err(r) = validate_fact(&g, &sess.text, &sess.meta, &reg) {
                e = Some(crate::validate::rejection_message(&r));
            }
            reg.check()?;
        }
        match e {
            Some(msg) => {
                let msg = format!("facts[{i}]: {msg}");
                if drop_invalid {
                    dropped.push(json!({"error": msg, "candidate": f}));
                } else {
                    errs.push(msg);
                }
            }
            None => clean_facts.push(g),
        }
    }
    let (cerrs, cov) = coverage(sess, chunk, obj);
    errs.extend(cerrs);
    let no_rel = m.get("no_relations") == Some(&Value::Bool(true));
    if clean_facts.is_empty() && errs.is_empty() && dropped.is_empty() {
        if !no_rel {
            errs.push(format!(
                "no relation listed for {}: add \"no_relations\": true (with items_checked) when the chunk really states none; an empty answer proves nothing",
                chunk.id
            ));
        }
    } else if !clean_facts.is_empty() && no_rel {
        warns.push("no_relations is only used for an answer without relations; ignored".into());
    }
    if !errs.is_empty() {
        return Ok(Checked {
            clean: None,
            errors: errs,
            warnings: warns,
            dropped,
        });
    }
    Ok(Checked {
        clean: Some(json!({"facts": clean_facts, "coverage": cov})),
        errors: Vec::new(),
        warnings: warns,
        dropped,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bounds_follow_the_independent_pass_3_tolerance() {
        assert_eq!(coverage_bounds(0), (0, 1));
        assert_eq!(coverage_bounds(1), (1, 2));
        assert_eq!(coverage_bounds(8), (6, 10));
    }

    #[test]
    fn a_short_relation_gets_the_rest_of_the_fact_format() {
        let f = json!({"subject": "a", "predicate": "status", "object": " Green ", "quote": "q"});
        let g = normalize_item(&f, &json!({"date": "2026-03-02"}));
        assert_eq!(g["assertion_mode"], json!("OBSERVATION"));
        assert_eq!(g["time_resolution"], json!("DEFAULTED_TO_OBSERVED"));
        assert_eq!(g["valid_from"], json!("2026-03-02"));
        assert_eq!(g["object_kind"], json!("value"));
        assert_eq!(g["object"], json!("green"));
        assert_eq!(g["pass"], json!("relations"));
        let h = normalize_item(
            &json!({"predicate": "uses", "valid_from_raw": "Feb 3"}),
            &json!({}),
        );
        assert_eq!(h["time_resolution"], json!("EXPLICIT_DATE"));
        assert_eq!(h["object_kind"], json!("entity"));
    }

    #[test]
    fn the_listing_shows_the_facts_of_passes_2_and_3() {
        let load = |stage: &str| {
            (stage == "pass2").then(|| json!({"response": {"facts": [{"subject": "a", "predicate": "uses", "object": "b", "quote": "a  calls\nb"}]}}))
        };
        assert_eq!(
            listing_with(&load, MAX_LISTED),
            "Facts already extracted from this chunk by passes 2-3 (1; do not repeat them):\n- a | uses | b   [\"a calls b\"]"
        );
        assert!(listing_with(&|_| None, 3).ends_with("(none)"));
    }

    #[test]
    fn the_guide_with_the_relations_step_is_revision_3() {
        use crate::guide::{guide_body_for, guide_version_for};
        assert!(guide_version_for(&[], Some(true)).starts_with("3."));
        assert!(guide_version_for(&[], Some(false)).starts_with("2."));
        assert!(guide_body_for(&[], Some(true)).contains("## 8. Relations pass"));
        assert!(!guide_body_for(&[], Some(false)).contains("Relations pass"));
        let rules = vec![json!("never quote the marker lines")];
        assert!(guide_body_for(&rules, Some(true)).contains("\n## 9. Corrections digest"));
    }
}
