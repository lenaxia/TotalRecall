//! The read side of the provisional entities (EA-4): `entities.search` and `entities.get` through the Level-1 dispatcher.
//!
//! * `entities.search`: `matches` is never changed (recall and every other caller that reads it see exactly what they saw); the
//!   provisional matches of the text are added under `provisional`, only when there is one.
//! * `entities.get`: `entity_id` = a provisional id (`anchor:<kind>:<key>`) gives the surface page of its name with a `provisional`
//!   block; a `surface` that is a form of a provisional entity gets the block on its surface page (or a page of the block alone when the
//!   phrase is in no stored row). A surface that names a registry entity keeps its entity page unchanged.
//! * WP3-2: [`forms`] is the one resolver of a provisional entity (its id or one of its forms -> its name and aliases). The page by id
//!   and the page by any form show the rows and documents of every form ([`tks_history::surface::surface_page_forms`]); an operation
//!   that takes a fact subject ([`FACT_SUBJECT_ARGS`]) refuses an `anchor:` id instead of matching it as text ([`refuse_fact_subject`]).

use serde_json::{Map, Value, json};
use std::path::Path;
use tks_core::{Error, ErrorCode};
use tks_engine::read::Retriever;

use crate::Known;

fn known_of(rt: &Retriever<'_>) -> Vec<Known> {
    rt.idx
        .entities
        .iter()
        .map(|e| Known {
            entity_id: e.entity_id.clone(),
            type_id: e.type_id.clone(),
            name: e.name.clone(),
            forms: e.aliases.clone(),
        })
        .collect()
}

/// R5-3: what a person does to make a provisional entity a registry entity, with the anchor's own type: a review answer
/// (`clarify resolve ... new <Type> <id>`), never automatic (EA-2). Replaces the surface page's `new:Concept` suggestion, which read as if
/// the phrase were nothing yet.
fn promote(name: &str, block: &Value) -> Value {
    let ty = block["type"].as_str().unwrap_or("Concept");
    let sl = tks_history::surface::slug(name);
    json!({"operation": "poc.resolve_clarification", "args": {"surface": name, "action": format!("new:{ty}:{sl}")},
           "cli": format!("tks clarify resolve {} new {ty} {sl}", tks_history::surface::shq(name)),
           "why": format!("a person's answer makes this provisional {ty} a registry entity; until then it is never a fact subject")})
}

fn with_block(page: &mut Value, name: &str, block: Value) {
    if let Some(o) = page.as_object_mut() {
        o.insert("suggest".into(), promote(name, &block));
        o.insert("provisional".into(), block);
    }
}

fn minimal(name: &str, block: &Value) -> Value {
    json!({"suggest": promote(name, block), "page": "surface", "surface": name, "entity": null,
           "resolution": {"surface": name, "status": "provisional", "how": "provisional"},
           "variants": [], "candidates": [], "documents": block["doc_ids"].as_array().map(|d| d.iter().rev().take(20).map(|x| json!({"doc_id": x})).collect::<Vec<_>>()),
           "counts": {"documents": block["docs"]}, "provisional": block})
}

/// The prefix of every provisional entity id (`anchor:<kind>:<key>`).
pub const ID_PREFIX: &str = "anchor:";

/// A provisional entity as every read resolves it (WP3-2): its id, name, aliases and the block a page shows.
#[derive(Debug, Clone)]
pub struct Forms {
    pub entity_id: String,
    pub name: String,
    /// every form, the name first, each once (compared case-insensitively)
    pub forms: Vec<String>,
    pub block: Value,
}

/// WP3-2, the one resolver: the provisional entity `args` name (`entity_id` = its id, or `surface` = one of its forms), when the
/// workspace has provisional entities and the policy is on. `None` for anything else, a registry entity's name included.
#[must_use]
pub fn forms(
    root: Option<&Path>,
    corpus_dir: &Path,
    args: &Map<String, Value>,
    known: &[Known],
) -> Option<Forms> {
    let block = crate::lookup_get(root, corpus_dir, args, known)?;
    let name = block["name"].as_str().unwrap_or("").to_string();
    let mut forms: Vec<String> = vec![name.clone()];
    for a in block["aliases"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
    {
        if !forms.iter().any(|f| f.to_lowercase() == a.to_lowercase()) {
            forms.push(a.to_string());
        }
    }
    Some(Forms {
        entity_id: block["entity_id"].as_str().unwrap_or("").to_string(),
        name,
        forms,
        block,
    })
}

/// The arguments that name a fact subject (an entity or a phrase resolved to one), per operation: an `anchor:` id there is refused.
pub const FACT_SUBJECT_ARGS: [(&str, &[&str]); 7] = [
    ("facts.ask", &["subject"]),
    ("facts.timeline", &["text"]),
    ("facts.query", &["text"]),
    ("facts.history", &["text"]),
    ("graph.neighbourhood", &["entity"]),
    ("graph.path", &["source", "target"]),
    ("commitments.query", &["owner", "subject"]),
];

/// WP3-2: an operation that takes a fact subject refuses a provisional id (`NOT_FOUND`): a provisional entity is never a fact
/// subject (EA-2), and an id is never searched as text. The error names the entity's forms and its page, so the caller can ask about a
/// form. `None` when no subject argument of `op` is an `anchor:` id.
#[must_use]
pub fn refuse_fact_subject(
    op: &str,
    root: Option<&Path>,
    corpus_dir: &Path,
    args: &Map<String, Value>,
    rt: &Retriever<'_>,
) -> Option<Error> {
    let keys = FACT_SUBJECT_ARGS.iter().find(|(o, _)| *o == op)?.1;
    let (key, id) = keys.iter().find_map(|k| {
        args.get(*k)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|v| v.starts_with(ID_PREFIX))
            .map(|v| (*k, v.to_string()))
    })?;
    let mut by_id = Map::new();
    by_id.insert("entity_id".into(), json!(id));
    let f = if crate::dir(corpus_dir).is_dir() {
        forms(root, corpus_dir, &by_id, &known_of(rt))
    } else {
        None
    };
    let mut e = Error::new(
        ErrorCode::NotFound,
        match &f {
            Some(f) => format!(
                "{id} is a provisional entity ({}), never a fact subject: ask about one of its forms, or read its page (entities.get entity_id {id})",
                f.forms.join(", ")
            ),
            None => format!("no provisional entity {id}"),
        },
    );
    e.details = Some(
        json!({"argument": key, "entity_id": id, "provisional": f.is_some(),
                            "forms": f.as_ref().map(|f| f.forms.clone()), "page": {"operation": "entities.get", "args": {"entity_id": id}}}),
    );
    Some(e)
}

/// `entities.search` / `entities.get` result `res` with the provisional entities of the workspace.
///
/// # Errors
/// The original error of `res` when nothing provisional applies.
pub fn augment(
    op: &str,
    root: Option<&Path>,
    corpus_dir: &Path,
    args: &Map<String, Value>,
    rt: &Retriever<'_>,
    res: Result<Value, Error>,
) -> Result<Value, Error> {
    if !crate::policy(root, corpus_dir).on {
        return res;
    }
    let known = known_of(rt);
    if op == "entities.search" {
        let mut v = res?;
        crate::augment_search(root, corpus_dir, args, &known, &mut v);
        return Ok(v);
    }
    let Some(f) = forms(root, corpus_dir, args, &known) else {
        return res;
    };
    let Forms {
        name,
        forms: all,
        block,
        ..
    } = f;
    let surface = args
        .get("surface")
        .and_then(Value::as_str)
        .filter(|x| !x.is_empty() && !x.trim().starts_with(ID_PREFIX))
        .map_or_else(|| name.clone(), str::to_string);
    match res {
        Ok(v) if v.get("page").and_then(Value::as_str) != Some("surface") => Ok(v), // a registry entity's page: unchanged
        Ok(_)
        | Err(Error {
            code: ErrorCode::NotFound,
            ..
        }) => {
            // WP3-2: by id or by any form, the page of every form
            let include = args
                .get("include_unconfirmed")
                .is_none_or(|x| x.as_bool().unwrap_or(true));
            let compact = args.get("compact").and_then(Value::as_bool).unwrap_or(false);
            let as_of = tks_history::util::check_date("as_of", args.get("as_of").unwrap_or(&Value::Null))?;
            let others: Vec<String> = all
                .into_iter()
                .filter(|x| x.to_lowercase() != surface.to_lowercase())
                .collect();
            let page = tks_history::surface::surface_page_forms(
                rt,
                &surface,
                &others,
                as_of.as_deref(),
                include,
                args.get("limits").and_then(Value::as_object),
                compact,
                None,
            );
            Ok(match page {
                Ok(mut p) if p.get("page").and_then(Value::as_str) == Some("surface") => {
                    if let Some(o) = p.as_object_mut() {
                        o.insert("forms".into(), json!(others));
                    }
                    with_block(&mut p, &name, block);
                    p
                }
                _ => minimal(&name, &block),
            })
        }
        Err(e) => Err(e),
    }
}
