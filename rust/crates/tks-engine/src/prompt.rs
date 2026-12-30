//! The single-document extraction prompt of `tks/extract.py` `build_prompt` (what `ingest_doc` hands to any LLM): the predicate table, the
//! known entities with their aliases, the user's noise list, the corrections digest, and the document. Byte-identical to the reference
//! (`conformance/runner/rust/wire_a_m.py` compares it over every executable scenario).

use serde_json::Value;
use std::path::Path;
use tks_ontology::{Cardinality, ENTITY_TYPES, PREDICATES, STATUS_VALUES};
use tks_store::{Row, Store, row_str};
use tks_textnorm::match_key;

fn text_of(r: &Row, k: &str) -> String {
    row_str(r, k).unwrap_or_default().to_string()
}

/// `meta` is the manifest entry of the document (`file`, `type`, `date`).
#[allow(clippy::too_many_lines)] // the prompt of the reference, section by section
pub fn build_prompt(
    doc_text: &str,
    meta: &Value,
    store: &dyn Store,
    corpus_dir: &Path,
) -> Result<String, tks_core::Error> {
    let s = |k: &str| {
        meta.get(k)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string()
    };
    let multi = |p: &&tks_ontology::Predicate| p.cardinality == Cardinality::Multi;
    let set_preds: Vec<&str> = PREDICATES.iter().filter(multi).map(|p| p.id).collect();
    let single_preds: Vec<&str> = PREDICATES.iter().filter(|p| !multi(p)).map(|p| p.id).collect();
    let preds: Vec<String> = PREDICATES
        .iter()
        .map(|p| {
            let object = if p.object_types.is_empty() {
                match p.object_kind {
                    tks_ontology::ObjectKind::Entity => "ENTITY",
                    tks_ontology::ObjectKind::Value => "VALUE",
                    tks_ontology::ObjectKind::Date => "DATE",
                }
                .to_string()
            } else {
                p.object_types.join(", ")
            };
            format!(
                "  - {}({} -> {})  aliases: {}{}",
                p.id,
                p.subject_types.join(", "),
                object,
                p.aliases.join(", "),
                if multi(&p) { "  [set]" } else { "" }
            )
        })
        .collect();
    let ents = store.query(
        "SELECT entity_id, type_id, name FROM entities ORDER BY type_id, entity_id",
        &[],
    )?;
    let mut alias_map: std::collections::BTreeMap<String, Vec<String>> = std::collections::BTreeMap::new();
    for a in store.query(
        "SELECT entity_id, alias FROM entity_aliases ORDER BY entity_id, alias",
        &[],
    )? {
        alias_map
            .entry(text_of(&a, "entity_id"))
            .or_default()
            .push(text_of(&a, "alias"));
    }
    let ent_lines: Vec<String> = ents
        .iter()
        .map(|e| {
            let (id, name) = (text_of(e, "entity_id"), text_of(e, "name"));
            let (kn, ki) = (match_key(&name), match_key(&id));
            let shown: Vec<&String> = alias_map
                .get(&id)
                .into_iter()
                .flatten()
                .filter(|x| {
                    let k = match_key(x);
                    k != kn && k != ki
                })
                .take(8)
                .collect();
            let al = if shown.is_empty() {
                String::new()
            } else {
                format!(
                    " | aliases: {}",
                    shown.iter().map(|x| x.as_str()).collect::<Vec<_>>().join("; ")
                )
            };
            format!("  - {id} ({}) — {name}{al}", text_of(e, "type_id"))
        })
        .collect();
    let noise = store.ignore_surfaces_list()?;
    let noise_section = if noise.is_empty() {
        String::new()
    } else {
        format!(
            "## User-declared noise — these surfaces are NOT entities; never resolve them\n{}\n\n",
            noise
                .iter()
                .map(|x| format!("- {x}"))
                .collect::<Vec<_>>()
                .join("\n")
        )
    };
    let mut digest_section = String::new();
    if let Ok(text) = std::fs::read_to_string(corpus_dir.join("digest.json")) {
        let rules: Vec<String> = tks_core::json::parse_str(&text)
            .ok()
            .and_then(|v| v.get("rules").and_then(Value::as_array).cloned())
            .unwrap_or_default()
            .iter()
            .map(tks_core::pyval::py_str) // `f"- {r}"`: str(r) of a non-string rule
            .collect();
        if !rules.is_empty() {
            digest_section = format!(
                "## Corrections digest — known past failures; do NOT repeat them\n{}\n\n",
                rules
                    .iter()
                    .map(|r| format!("- {r}"))
                    .collect::<Vec<_>>()
                    .join("\n")
            );
        }
    }
    let mut types: Vec<&str> = ENTITY_TYPES.to_vec();
    types.sort_unstable();
    let mut statuses: Vec<&str> = STATUS_VALUES.to_vec();
    statuses.sort_unstable();
    let status_list = format!(
        "[{}]",
        statuses
            .iter()
            .map(|x| tks_ontology::py_repr(x))
            .collect::<Vec<_>>()
            .join(", ")
    );
    let year_rules = tks_dates::prompt_year_rules("valid_from_raw", "valid_from");
    let date = s("date");
    Ok(format!(
        "You are a knowledge extractor. Extract durable facts from the document below.\n\n\
## Predicates (only these; subject/object must match the types shown)\n{preds}\n\n\
## Known entities (bind ONLY when the surface in the document equals an id, name or alias listed here, ignoring case)\n{ent_lines}\n\n\
## Entity types: {types}\n\n\
## Assertion modes — classify each fact; this gates whether it can ever be current truth\n\
- FORWARD_DECISION: announces a change or a new decision (\"we will now...\", \"X takes over...\", \"decided today...\", \"locked: ...\")\n\
- OBSERVATION: states current state without announcing change (\"X is...\", \"Y owns...\")\n\
- BACKGROUND_RESTATEMENT: restates an OLD decision as context (\"as we decided last quarter...\", \"per the earlier decision...\")\n\
- HEDGED: speculative (\"maybe\", \"might\", \"should probably\")\n\
- CONDITIONAL: gated on something (\"if approved...\", \"unless...\")\n\n\
## Time rules (observed_at for this document: {date})\n\
- valid_from = when the fact became established/true — almost always observed_at.\n\
- Relative phrases that resolve a VALUE (\"two weeks from now\" as a target date): put the resolved date in \"object\"; valid_from = observed_at; time_resolution RELATIVE_RESOLVED.\n\
- Relative phrases that date the establishment itself (\"decided today\", \"since last quarter\"): valid_from = resolved establishment date; RELATIVE_RESOLVED.\n\
- Explicit establishment date in text -> EXPLICIT_DATE, valid_from = that date.\n\
- No time cue -> DEFAULTED_TO_OBSERVED, valid_from = observed_at.\n\
- Cannot resolve (\"sometime next year\") -> UNKNOWN, valid_from = null. UNKNOWN facts never win; prefer omitting them unless clearly load-bearing.\n\
{year_rules} For a target_date fact the same applies to the object: `object_raw` (as written) with `object` null. With a year-less valid_from use time_resolution EXPLICIT_DATE and still fill `valid_from_raw`.\n\n\
## Set predicates ({set}) — a subject can have SEVERAL objects (uses several services, owns several services, is on several teams)\n\
- Stating that the subject has an object: a normal fact, no supersedes. The other objects stay.\n\
- The subject STOPS having an object (leaves, no longer uses it, hands it over): emit the same predicate and object with \"retracts\": true (this removes that object). A hedged or conditional removal (\"might also move off\") still gets retracts:true; it will be gated.\n\
- \"X takes over Y from Z\" = owns(X, Y) as a normal fact plus owns(Z, Y) with retracts:true. Never use supersedes on a set predicate.\n\
- Do NOT use retracts for {single}: a changed value there uses supersedes.\n\n\
## Supersession (single predicates: {single})\n\
Set \"supersedes\": \"SLOT\" ONLY when the text explicitly announces that this fact REPLACES the prior value of the same slot (change language: \"now\", \"moving from X to Y\", \"locked\", \"decided today\"). A restatement or a plain state-of-the-world statement is NOT a supersession, no matter how recent.\n\n\
{noise_section}{digest_section}## Hard rules\n\
- \"quote\" MUST be a verbatim substring of the document.\n\
- Never invent subjects/objects. \"subject\" / \"object\" (entity-valued) = the entity id when the surface equals a listed id/name/alias; otherwise the surface EXACTLY as written in the document. Do NOT bind approximately, do NOT pick the \"closest\" known entity: code proposes matches and a human confirms them.\n\
- For every subject/entity-object that is NOT a listed entity, still emit the fact with the surface as written, and give `subject_type_guess` / `object_type_guess` (one of the entity types above, or \"unknown\"). Do not omit such facts.\n\
- Optional doc-level \"unresolved_mentions\": notable surfaces you saw but could not use in any fact.\n\
- status object must be one of: {status_list}\n\
- target_date object must be YYYY-MM-DD (when the year is written; see the year-less rule above).\n\
- {qrule}.\n\
- Output STRICT JSON only (no markdown, no commentary):\n\
{{\"facts\": [{{\"subject\": \"id or surface as written\", \"subject_type_guess\": \"type|unknown\", \"predicate\": \"...\", \"qualifiers\": {{}}, \"object\": \"id, surface as written, or value\", \"object_type_guess\": \"type|unknown|null for values\", \"object_kind\": \"entity|value\", \"valid_from\": \"YYYY-MM-DD or null\", \"valid_from_raw\": \"date text as written, or null\", \"object_raw\": \"date text as written (target_date only), or null\", \"date_direction\": \"past|future|unknown|null\", \"time_resolution\": \"...\", \"assertion_mode\": \"...\", \"supersedes\": \"SLOT\" or null, \"retracts\": true or absent, \"quote\": \"...\"}}], \"unresolved_mentions\": [\"...\"]}}\n\n\
## Document ({file}, type={dtype}, date={date})\n\"\"\"{doc_text}\"\"\"\n",
        preds = preds.join("\n"),
        qrule = tks_ontology::qualifier_rule(false),
        ent_lines = ent_lines.join("\n"),
        types = types.join(", "),
        set = set_preds.join(", "),
        single = single_preds.join(", "),
        file = s("file"),
        dtype = s("type"),
    ))
}
