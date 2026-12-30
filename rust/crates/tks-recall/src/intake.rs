//! PX-1 (blind audit #10 W10K-27 / W10N-20, "how does X's data get into Y"): the intake path from a producer to the system it feeds.
//!
//! A question that asks how one system's output reaches another (`how do X's results get into Y`, `how does X feed Y`) is answered
//! by the rows of the INTERMEDIATE that carries the data (an intake service, a feed processor, a consumer): the producer is listed
//! as one of the intermediate's sources in one place (`X uses Z`, often a cell of a table), and the intermediate's own rows say how
//! it writes into the destination (`Z uses Y`: a row of Z that names Y as where its data goes). Those rows name the
//! intermediate and the destination, not the producer, so no search for the question's words brings them. This step walks the
//! relation edges of the store:
//!
//! - the question's names are its runs of capitalised words, each with the expansion AQ-1 took for it ([`name_groups`]);
//! - a name that resolves to a registry entity (name or alias) is a destination; a name that resolves to none is a producer (a
//!   registered producer is read by its own rows and edges: its histories, the searches for its names);
//! - for each producer, the intermediates are the entities at the other end of a `uses` / `depends_on` / `part_of` edge (facts and open
//!   staged facts, none after `until`) whose end writes that name, which are not themselves named by the question and have an edge
//!   to a destination. The best one has the most documents linking it to the name, then the most documents linking it
//!   to a destination, then the smaller id;
//! - its rows are the record of a linking document that writes both the name and the intermediate (the newest; the linking edge
//!   itself is often a table cell), then the intermediate's other edges in the documents that link it to the name: to a destination
//!   first, then those where it uses an entity, then the rest; facts before staged facts, newest first; at most [`INTAKE_ROWS`]
//!   edges. They join the page like a status row ([`W_INTAKE`]).
//!
//! Only the registry's structure is read (entities, aliases, relation edges, document ids): no name in code.

use super::{Run, s};
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use tks_core::{ErrorCode, SortDyn};
use tks_sdk::{Tks, TksError};
use tks_store::Store as _;

/// The read source of the intake path (not an operation of the dispatcher).
pub const INTAKE_OP: &str = "recall.intake";
/// The boost of the intermediate's rows (as a status row's).
pub(crate) const W_INTAKE: f64 = 1.0;
/// At most this many rows of the intermediate join the page.
pub const INTAKE_ROWS: usize = 3;
/// At most this many names of a question are walked.
const NAMES_MAX: usize = 6;
/// The relation predicates an intake path is made of.
const PATH_PREDICATES: &str = "('uses', 'depends_on', 'part_of')";

fn store_err(e: impl std::fmt::Display) -> TksError {
    TksError::new(ErrorCode::Internal, format!("{INTAKE_OP}: {e}"))
}

fn g(r: &Map<String, Value>, k: &str) -> String {
    r.get(k).and_then(Value::as_str).unwrap_or("").to_string()
}

/// Does the question ask how something gets into something else: a move verb (`get`, `flow`, `feed`, `land`, ...) followed by
/// `into` within three words, or a take word (`consume`, `ingest`)? The words are in `data/cues.json` (`intake_move`,
/// `intake_take`).
#[must_use]
pub fn asks_intake(question: &str) -> bool {
    let w = super::toks(question);
    let c = &super::cues().intake;
    let (moves, takes) = (&c[0], &c[1]);
    w.iter().any(|x| takes.contains(x))
        || w.iter()
            .enumerate()
            .any(|(i, x)| moves.contains(x) && w.iter().skip(i + 1).take(3).any(|y| y == "into"))
}

/// A word of a name: it holds a capital letter and is no stop word (`How`, `What` and `Who` start a question, not a name).
fn name_word(w: &str) -> bool {
    w.chars().any(|c| c.is_ascii_uppercase()) && !super::cues().stop.contains(&w.to_lowercase())
}

/// The names a question writes (runs of capitalised words, first occurrence first, at most [`NAMES_MAX`]), each followed by the
/// expansion AQ-1 took for it (`expansions`: (acronym, content words)).
#[must_use]
pub fn name_groups(question: &str, expansions: &[(String, Vec<String>)]) -> Vec<Vec<String>> {
    let words: Vec<&str> = question
        .split(|c: char| !(c.is_ascii_alphanumeric() || c == '-' || c == '_'))
        .collect();
    let mut runs: Vec<Vec<&str>> = Vec::new();
    let mut cur: Vec<&str> = Vec::new();
    for w in words {
        if w.is_empty() {
            continue;
        }
        if name_word(w) {
            cur.push(w);
        } else if !cur.is_empty() {
            runs.push(std::mem::take(&mut cur));
        }
    }
    if !cur.is_empty() {
        runs.push(cur);
    }
    let mut out: Vec<Vec<String>> = Vec::new();
    for r in runs {
        let name = r.join(" ");
        if name.chars().count() < 2 || out.iter().any(|g| g[0] == name) {
            continue;
        }
        let mut group = vec![name.clone()];
        if let Some((_, e)) = expansions.iter().find(|(a, _)| *a == name) {
            group.push(e.join(" "));
        }
        out.push(group);
    }
    out.truncate(NAMES_MAX);
    out
}

/// One end of a relation edge: the entity it resolves to (empty when none) and the texts it is written as (lower case).
struct End {
    entity: String,
    texts: Vec<String>,
}

struct Edge {
    id: String,
    a: End,
    b: End,
    doc: String,
    day: String,
    fact: bool,
    /// the predicate is `uses` / `depends_on` (the subject takes from the object)
    takes: bool,
}

/// The best intermediate so far: the documents linking it to the name (`docs`, with the `linking` edges), the number of documents
/// linking it to a destination, and the name's group.
struct Best<'g> {
    dest_docs: usize,
    via: String,
    docs: BTreeSet<String>,
    linking: BTreeSet<usize>,
    producer: &'g [String],
}

/// The order of an intermediate's rows: (class, staged, newest first, id).
type RowKey<'a> = (u8, bool, std::cmp::Reverse<&'a str>, &'a str);

/// Does `text` (lower case) write `phrase` (lower case) as whole words?
fn writes(text: &str, phrase: &str) -> bool {
    let word = |c: char| c.is_ascii_alphanumeric();
    text.match_indices(phrase).any(|(i, m)| {
        !text[..i].chars().next_back().is_some_and(word)
            && !text[i + m.len()..].chars().next().is_some_and(word)
    })
}

/// The intake path of a question's names: `{via, name, search, docs, ids}` (the intermediate entity, its name, the search text of
/// its rows, the documents that link it to the producer, and the ids of its rows for the page in order: the record that writes the
/// producer and the intermediate, then at most [`INTAKE_ROWS`] edges), all empty when there is none. Request: `groups` (the names, each
/// with its expansion, see [`name_groups`]) and `until` (no row after that day).
///
/// # Errors
/// A store error as `INTERNAL`.
#[allow(clippy::too_many_lines)] // one walk: the names, the edges, the intermediates, the rows
pub fn intake(tks: &Tks, req: &Value) -> Result<Value, TksError> {
    let none = json!({"via": "", "name": "", "docs": [], "ids": []});
    let groups: Vec<Vec<String>> = req
        .get("groups")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|g| {
            g.as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .map(str::to_lowercase)
                .filter(|x| x.chars().count() >= 2)
                .collect::<Vec<_>>()
        })
        .filter(|g| !g.is_empty())
        .collect();
    if groups.len() < 2 {
        return Ok(none);
    }
    let until = req.get("until").and_then(Value::as_str).unwrap_or("9999-12-31");
    let until = until.get(..10).unwrap_or(until).to_string();
    let q = |sql: &str, p: &[Value]| -> Result<Vec<Map<String, Value>>, TksError> {
        tks.with_dispatcher(|d| d.tks.store.query(sql, p))?
            .map_err(store_err)
    };
    let mut kind: HashMap<String, String> = HashMap::new();
    let mut texts: HashMap<String, Vec<String>> = HashMap::new();
    let mut by_text: HashMap<String, BTreeSet<String>> = HashMap::new();
    for r in q("SELECT entity_id, type_id, name FROM entities", &[])? {
        let (id, name) = (g(&r, "entity_id"), g(&r, "name").to_lowercase());
        kind.insert(id.clone(), g(&r, "type_id"));
        by_text.entry(name.clone()).or_default().insert(id.clone());
        texts.entry(id).or_default().push(name);
    }
    for r in q("SELECT entity_id, alias FROM entity_aliases", &[])? {
        let (id, alias) = (g(&r, "entity_id"), g(&r, "alias").to_lowercase());
        if kind.contains_key(&id) {
            by_text.entry(alias.clone()).or_default().insert(id.clone());
            texts.entry(id).or_default().push(alias);
        }
    }
    let end = |entity: String, surface: String| -> End {
        let entity = if kind.contains_key(&entity) {
            entity
        } else {
            String::new()
        };
        let mut t = vec![surface.to_lowercase()];
        if let Some(x) = texts.get(&entity) {
            t.extend(x.iter().cloned());
        }
        End { entity, texts: t }
    };
    let mut edges: Vec<Edge> = Vec::new();
    for r in q(
        &format!(
            "SELECT fact_id, predicate, subject, object, coalesce(object_entity_id, '') AS oe, coalesce(doc_id, replace(source_doc, \
             '.md', '')) AS doc, substr(observed_at, 1, 10) AS day FROM facts WHERE predicate IN {PATH_PREDICATES} AND \
             substr(observed_at, 1, 10) <= ?1"
        ),
        &[json!(until)],
    )? {
        edges.push(Edge {
            id: g(&r, "fact_id"),
            a: end(g(&r, "subject"), g(&r, "subject")),
            b: end(g(&r, "oe"), g(&r, "object")),
            doc: g(&r, "doc"),
            day: g(&r, "day"),
            fact: true,
            takes: g(&r, "predicate") != "part_of",
        });
    }
    for r in q(
        &format!(
            "SELECT fact_id, predicate, coalesce(subject_entity_id, subject) AS se, coalesce(subject_surface, subject) AS ss, \
             coalesce(object_entity_id, object) AS oe, coalesce(object_surface, object) AS os, coalesce(doc_id, replace(source_doc, \
             '.md', '')) AS doc, substr(observed_at, 1, 10) AS day FROM staged_facts WHERE status = 'open' AND predicate IN \
             {PATH_PREDICATES} AND substr(observed_at, 1, 10) <= ?1"
        ),
        &[json!(until)],
    )? {
        edges.push(Edge {
            id: g(&r, "fact_id"),
            a: end(g(&r, "se"), g(&r, "ss")),
            b: end(g(&r, "oe"), g(&r, "os")),
            doc: g(&r, "doc"),
            day: g(&r, "day"),
            fact: false,
            takes: g(&r, "predicate") != "part_of",
        });
    }
    let person = |e: &str| kind.get(e).is_some_and(|k| k == "Person");
    let resolved = |gr: &[String]| -> BTreeSet<String> {
        gr.iter()
            .filter_map(|t| by_text.get(t))
            .flatten()
            .filter(|e| !person(e))
            .cloned()
            .collect()
    };
    let named: BTreeSet<String> = groups.iter().flat_map(|gr| resolved(gr)).collect();
    let mut best: Option<Best<'_>> = None;
    for gr in &groups {
        // the producer is a name the registry does not hold: a registered one is read by its own rows and edges (its histories,
        // the searches for its names)
        if !resolved(gr).is_empty() {
            continue;
        }
        // debt9-fix PX-PERSON: a name that resolves only to people names someone, not a producer (nor a destination)
        if gr
            .iter()
            .any(|t| by_text.get(t).is_some_and(|e| e.iter().any(|x| person(x))))
        {
            continue;
        }
        let dest: BTreeSet<&String> = named.iter().collect();
        if dest.is_empty() {
            continue;
        }
        let names_it = |e: &End| gr.iter().any(|p| e.texts.iter().any(|t| writes(t, p)));
        // the intermediate -> (the documents linking it to the name, those edges)
        let mut via: BTreeMap<String, (BTreeSet<String>, BTreeSet<usize>)> = BTreeMap::new();
        for (i, e) in edges.iter().enumerate() {
            for (x, z) in [(&e.a, &e.b), (&e.b, &e.a)] {
                if z.entity.is_empty() || named.contains(&z.entity) || person(&z.entity) || !names_it(x) {
                    continue;
                }
                let v = via.entry(z.entity.clone()).or_default();
                v.0.insert(e.doc.clone());
                v.1.insert(i);
            }
        }
        for (z, (docs, linking)) in via {
            let out: BTreeSet<&str> = edges
                .iter()
                .filter(|e| {
                    (e.a.entity == z && dest.contains(&e.b.entity))
                        || (e.b.entity == z && dest.contains(&e.a.entity))
                })
                .map(|e| e.doc.as_str())
                .collect();
            if out.is_empty() {
                continue;
            }
            let better = best.as_ref().is_none_or(|b| {
                (docs.len(), out.len()) > (b.docs.len(), b.dest_docs)
                    || ((docs.len(), out.len()) == (b.docs.len(), b.dest_docs) && z < b.via)
            });
            if better {
                best = Some(Best {
                    dest_docs: out.len(),
                    via: z,
                    docs,
                    linking,
                    producer: gr,
                });
            }
        }
    }
    let Some(Best {
        via: z,
        docs,
        linking,
        producer,
        ..
    }) = best
    else {
        return Ok(none);
    };
    // the intermediate's other edges in the linking documents: to a destination, then those where it takes from an entity, then the
    // rest; facts first, newest first, then by id
    let mut rows: Vec<(RowKey<'_>, &str)> = edges
        .iter()
        .enumerate()
        .filter(|(i, e)| {
            !linking.contains(i)
                && docs.contains(&e.doc)
                && (e.a.entity == z || e.b.entity == z)
                && !person(&e.a.entity)
                && !person(&e.b.entity)
        })
        .map(|(_, e)| {
            let other = if e.a.entity == z { &e.b } else { &e.a };
            let class = if named.contains(&other.entity) {
                0
            } else if e.a.entity == z && e.takes && !other.entity.is_empty() {
                1
            } else if e.a.entity == z {
                2
            } else {
                3
            };
            (
                (class, !e.fact, std::cmp::Reverse(e.day.as_str()), e.id.as_str()),
                e.id.as_str(),
            )
        })
        .collect();
    rows.sort_by_dyn(|a, b| a.0.cmp(&b.0));
    let mut ids: Vec<String> = rows
        .into_iter()
        .map(|(_, id)| id.to_string())
        .take(INTAKE_ROWS)
        .collect();
    if ids.is_empty() {
        return Ok(none);
    }
    // the row that says the producer goes through the intermediate: a record of a linking document that writes both (newest first)
    let ztexts = texts.get(&z).cloned().unwrap_or_default();
    let mut link: Option<(String, String)> = None;
    for d in &docs {
        for r in q(
            "SELECT rec_id, text, substr(observed_at, 1, 10) AS day FROM commitments WHERE replace(source_doc, '.md', '') = ?1 AND \
             substr(observed_at, 1, 10) <= ?2",
            &[json!(d), json!(until)],
        )? {
            let t = g(&r, "text").to_lowercase();
            if producer.iter().any(|p| writes(&t, p)) && ztexts.iter().any(|x| writes(&t, x)) {
                let key = (g(&r, "day"), g(&r, "rec_id"));
                if link
                    .as_ref()
                    .is_none_or(|l| key.0 > l.0 || (key.0 == l.0 && key.1 < l.1))
                {
                    link = Some(key);
                }
            }
        }
    }
    if let Some((_, id)) = link {
        ids.insert(0, id);
    }
    let name = q("SELECT name FROM entities WHERE entity_id = ?1", &[json!(z)])?
        .first()
        .map(|r| g(r, "name"))
        .unwrap_or_default();
    // the search that finds the rows: the intermediate's name and its other names
    let mut search = name.clone();
    for t in &ztexts {
        if !writes(&search.to_lowercase(), t) && search.len() + t.len() < 190 {
            search = format!("{search} {t}");
        }
    }
    Ok(json!({"via": z, "name": name, "search": search, "docs": docs, "ids": ids}))
}

/// The intermediate's rows for the page, in the order [`intake`] gives (at most [`INTAKE_ROWS`]).
pub(crate) fn rows(run: &mut Run<'_>, groups: &[Vec<String>], as_of: Option<&str>) -> Vec<Value> {
    let mut req = json!({"groups": groups});
    if let Some(d) = as_of {
        req["until"] = json!(d);
    }
    let r = run.call(INTAKE_OP, req);
    let ids: Vec<String> = r
        .get("ids")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_string)
        .collect();
    let text = s(&r, "search").to_string();
    if ids.is_empty() || text.is_empty() {
        return Vec::new();
    }
    let docs = r.get("docs").cloned().unwrap_or_else(|| json!([]));
    let found = run.search(&text, 100, "any", &[("doc", docs)]);
    let want: HashSet<&str> = ids.iter().map(String::as_str).collect();
    let mut got: Vec<Value> = found.into_iter().filter(|x| want.contains(s(x, "id"))).collect();
    got.sort_by_key_dyn(|x| ids.iter().position(|i| i == s(x, "id")).unwrap_or(usize::MAX));
    got.dedup_by(|a, b| s(a, "id") == s(b, "id"));
    got
}
