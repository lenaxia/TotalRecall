//! The links step (graph, ontology 5): ask a model for `replaces` / `part_of` / `depends_on` / `related_to` where the text states them
//! (port of `tks/passes_links.py`; see its module documentation for the selection, the item, the answer and the storage).

use crate::relations::normalize_item;
use crate::session::{ChunkInfo, Session};
use crate::validate::IDENTITY_KEYS;
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::sync::OnceLock;
use tks_candidates::pychars::is_word;
use tks_core::SortDyn;
use tks_dates::pyre::Regex;
use tks_engine::registry::StoreRegistry;
use tks_ontology::{GRAPH_PREDICATES, json_type, py_repr};
use tks_store::Store;

pub const STAGE: &str = "links";
pub const KIND: &str = "extract_links";
pub const PROVENANCE: &str = "links";
const ANSWER_KEYS: [&str; 3] = ["facts", "sentences_checked", "no_links"];
/// `passes_config.LINKS_MIN_ENTITIES`.
pub const LINKS_MIN_ENTITIES: usize = 2;
/// `passes_config.LINKS_MAX_SENTENCE_CHARS`.
pub const LINKS_MAX_SENTENCE_CHARS: usize = 600;
/// `passes_config.LINKS_CUES`: generic English wording of replacement, composition and dependency.
pub const LINKS_CUES: &[&str] = &[
    r"replac(?:e|es|ed|ing|ement)",
    r"in favou?r of",
    r"successor",
    r"supersed\w*",
    r"part of",
    r"(?:an? |integral |sub-?)?components? of",
    r"merg\w* into",
    r"folds? into",
    r"migrat\w* (?:\w+ )?(?:from|to|off|into)",
    r"mov\w* (?:\w+ )?(?:from|off|to)",
    r"depends? on",
    r"dependency on",
    r"built (?:on|upon)",
    r"on top of",
    r"consists? of",
    r"subset of",
    r"front[- ]?end (?:for|of)",
    r"(?:public )?endpoint for",
    r"wrapper (?:for|around)",
    r"backed by",
    r"powered by",
    r"underlying",
];
/// `TASK` of the links prompt.
pub const TASK: &str = "TASK links: the sentences listed below were selected because they may state how two named things relate. Read each one (and the chunk around it) and list every relation of these four kinds that the text STATES, as facts:\n  replaces   the subject is the NEW thing that takes the object's place: \"Y is deprecated in favor of X\", \"X replaces Y\", \"data moves from Y to X\" -> X replaces Y\n  part_of    the subject is a component / module / sub-project of the object: \"X will be an integral component of Y\" -> X part_of Y\n  depends_on a dependency or prerequisite between things that is not a service call: \"X depends on / is built on Y\" -> X depends_on Y\n  related_to the text links two things without saying how; use it only when none of the three fits\nSubject and object are what the text names (use a glossary id when the surface is in the glossary; any other name as written). Never invent a relation the sentence does not state; a plan or intention is assertion_mode FORWARD_DECISION, a maybe is HEDGED.";

fn chars(s: &str) -> Vec<char> {
    s.chars().collect()
}

fn s_of(t: &[char]) -> String {
    t.iter().collect()
}

struct Rx {
    split: Regex,
    cues: Regex,
    acronym: Regex,
    camel: Regex,
}

fn rx() -> &'static Rx {
    static CELL: OnceLock<Rx> = OnceLock::new();
    CELL.get_or_init(|| {
        let mk = |p: &str, i: bool| Regex::new_py(p, i).unwrap_or_else(|_| Regex::never());
        Rx {
            split: mk(r#"\n\s*\n|\n|(?<=[.!?;])\s+(?=[A-Z0-9\"'(*\[])"#, false),
            cues: mk(&format!(r"\b(?:{})\b", LINKS_CUES.join("|")), true),
            acronym: mk(r"[A-Z][A-Z0-9&]{1,5}", false),
            camel: mk(r"[a-z][A-Z]", false),
        }
    })
}

/// `sentences(text)`: split at blank lines, line ends and sentence ends; stripped, empty ones dropped.
#[must_use]
pub fn sentences(text: &str) -> Vec<String> {
    let t = chars(text);
    let mut out = Vec::new();
    let mut pos = 0;
    let mut push = |a: usize, b: usize| {
        let piece = s_of(&t[a..b]);
        let st = piece.trim_matches(tks_textnorm::is_py_space);
        if !st.is_empty() {
            out.push(st.to_string());
        }
    };
    for m in rx().split.find_all(&t) {
        // `re.split` never splits on an empty match at the position the previous piece ended
        if m.end() == m.start() {
            continue;
        }
        push(pos, m.start());
        pos = m.end();
    }
    push(pos, t.len());
    out
}

/// The mention forms of one entity (`entity_view.MentionForms`: `sensitive` acronyms, `insensitive` everything else that can hardly
/// be an ordinary word) and the test `mentioned(text)`.
#[derive(Debug, Clone)]
struct Forms {
    sensitive: Vec<Vec<char>>,
    insensitive: Vec<Vec<char>>,
}

fn lower(c: char) -> char {
    let mut l = c.to_lowercase();
    match (l.next(), l.next()) {
        (Some(x), None) => x,
        _ => c,
    }
}

/// `(?<![\w@])@?(?:forms)(?!\w)` found anywhere in `t`.
fn alt_found(t: &[char], forms: &[Vec<char>], fold: bool) -> bool {
    if forms.is_empty() {
        return false;
    }
    let eq = |a: char, b: char| if fold { lower(a) == lower(b) } else { a == b };
    for p in 0..t.len() {
        if p > 0 && (is_word(t[p - 1]) || t[p - 1] == '@') {
            continue;
        }
        for start in [p, p + 1] {
            if start == p + 1 && t[p] != '@' {
                continue;
            }
            for f in forms {
                let e = start + f.len();
                if e <= t.len()
                    && t[start..e].iter().zip(f).all(|(a, b)| eq(*a, *b))
                    && !(e < t.len() && is_word(t[e]))
                {
                    return true;
                }
            }
        }
    }
    false
}

impl Forms {
    fn mentioned(&self, text: &[char]) -> bool {
        alt_found(text, &self.sensitive, false) || alt_found(text, &self.insensitive, true)
    }
}

/// `(type, name, registry forms (raw, kind))` of one entity, the forms in the reference's order: id, name, aliases.
type EntityForms = (String, String, Vec<(String, &'static str)>);

/// `Mentions(store)`: which registered entities a text names (their mention forms), for every entity of a store.
#[derive(Debug, Clone, Default)]
pub struct Mentions {
    forms: BTreeMap<String, Forms>,
    /// entity id -> (type, name, registry forms `(raw, kind)` in the reference's order: id, name, aliases)
    entities: BTreeMap<String, EntityForms>,
}

impl Mentions {
    pub fn new(store: &dyn Store) -> crate::session::Result<Self> {
        let mut entities: BTreeMap<String, EntityForms> = BTreeMap::new();
        for r in store.query(
            "SELECT entity_id, type_id, name FROM entities ORDER BY entity_id",
            &[],
        )? {
            let g = |k: &str| r.get(k).and_then(Value::as_str).unwrap_or_default().to_string();
            let (eid, name) = (g("entity_id"), g("name"));
            let forms = vec![(eid.clone(), "id"), (name.clone(), "name")];
            entities.insert(eid, (g("type_id"), name, forms));
        }
        for a in store.query(
            "SELECT entity_id, alias FROM entity_aliases ORDER BY entity_id, alias",
            &[],
        )? {
            let g = |k: &str| a.get(k).and_then(Value::as_str).unwrap_or_default().to_string();
            if let Some(e) = entities.get_mut(&g("entity_id")) {
                e.2.push((g("alias"), "alias"));
            }
        }
        // first-name owners among Persons (`first_names`): the first token of every two-token Person form
        let mut first_names: BTreeMap<String, std::collections::BTreeSet<String>> = BTreeMap::new();
        for (oid, (ty, _, fs)) in &entities {
            if ty != "Person" {
                continue;
            }
            for (raw, _) in fs {
                let t = tks_owner_rule::surface::tokens(raw);
                if t.len() >= 2 {
                    first_names.entry(t[0].clone()).or_default().insert(oid.clone());
                }
            }
        }
        let rx = rx();
        let mut forms = BTreeMap::new();
        for (eid, (ty, _, fs)) in &entities {
            let (mut sens, mut ins): (Vec<String>, Vec<String>) = (Vec::new(), Vec::new());
            for (raw, _) in fs {
                let f = raw.trim_matches(tks_textnorm::is_py_space);
                if f.chars().count() < 2 || !f.chars().any(|c| c.is_ascii_alphanumeric()) {
                    continue;
                }
                let fc = chars(f);
                let words = f
                    .split(tks_textnorm::is_py_space)
                    .filter(|w| !w.is_empty())
                    .count();
                if words >= 2 || f == eid {
                    ins.push(f.to_string());
                } else if rx.acronym.fullmatch(&fc).is_some() {
                    sens.push(f.to_string());
                } else if f.chars().any(tks_candidates::pychars::is_digit)
                    || rx.camel.search(&fc).is_some()
                    || f.contains(['-', '_', '@'])
                    || (ty == "Person"
                        && first_names
                            .get(&tks_textnorm::casefold(f))
                            .is_some_and(|s| s.len() == 1 && s.contains(eid))
                        && fc.len() >= 3)
                {
                    ins.push(f.to_string());
                }
            }
            if ty == "Person" {
                // `Last, First` of a two-word Person name (how mail headers and mentions write it)
                for f in ins.clone() {
                    let w: Vec<&str> = f
                        .split(tks_textnorm::is_py_space)
                        .filter(|x| !x.is_empty())
                        .collect();
                    if w.len() == 2 && w.iter().all(|x| x.chars().next().is_some_and(char::is_uppercase)) {
                        ins.push(format!("{}, {}", w[1], w[0]));
                    }
                }
            }
            let prep = |v: Vec<String>| -> Vec<Vec<char>> {
                let set: std::collections::BTreeSet<String> =
                    v.into_iter().filter(|x| !x.is_empty()).collect();
                let mut out: Vec<Vec<char>> = set.into_iter().map(|x| chars(&x)).collect();
                out.sort_by_key_dyn(|f| std::cmp::Reverse(f.len())); // leftmost, then the longest form
                out
            };
            forms.insert(
                eid.clone(),
                Forms {
                    sensitive: prep(sens),
                    insensitive: prep(ins),
                },
            );
        }
        Ok(Self { forms, entities })
    }

    /// `named(text)`: the entity ids (sorted) whose mention forms occur in `text`.
    #[must_use]
    pub fn named(&self, text: &str) -> Vec<String> {
        let t = chars(text);
        self.forms
            .iter()
            .filter(|(_, f)| f.mentioned(&t))
            .map(|(e, _)| e.clone())
            .collect()
    }
}

/// `candidate_sentences(sess, chunk, mentions)`: the chunk's OWN sentences that are link candidates.
#[must_use]
pub fn candidate_sentences(sess: &Session<'_>, chunk: &ChunkInfo, mentions: &Mentions) -> Vec<String> {
    let t = chars(&sess.text);
    let own = s_of(&t[chunk.own_start.min(t.len())..chunk.end.min(t.len())]);
    let mut out: Vec<String> = Vec::new();
    for s in sentences(&own) {
        if rx().cues.search(&chars(&s)).is_some()
            && mentions.named(&s).len() >= LINKS_MIN_ENTITIES
            && !out.contains(&s)
        {
            out.push(s);
        }
    }
    out
}

/// `blocked(sess, allow_flags)`: the privacy flag that keeps this document out of the step. HR-0 / WP2-2: an old `possible_hr` flag
/// of the document never blocks, even when `privacy.blocked_flags` still names it (the default and the echoed policy keep it).
#[must_use]
pub fn blocked(sess: &Session<'_>, blocked_flags: &[String], allow_flags: &[String]) -> Option<String> {
    let flags = sess.meta.get("flags").and_then(Value::as_array)?;
    flags
        .iter()
        .filter_map(Value::as_str)
        .filter(|f| *f != tks_engine::read::RETIRED_HR_FLAG)
        .find(|f| blocked_flags.iter().any(|b| b == f) && !allow_flags.iter().any(|a| a == f))
        .map(str::to_string)
}

/// `reply_format()`.
#[must_use]
pub fn reply_format() -> String {
    format!(
        "{{\"facts\": [{{\"subject\": \"...\", \"predicate\": \"{}\", \"object\": \"...\", \"quote\": \"verbatim span of the chunk\", \"subject_type_guess\": \"optional\", \"object_type_guess\": \"optional\", \"assertion_mode\": \"optional\"}}], \"sentences_checked\": N (the number of candidate sentences listed), \"no_links\": true (only when facts is empty)}}. Only these keys.",
        GRAPH_PREDICATES.join("|")
    )
}

fn meta_str(meta: &Value, k: &str) -> String {
    meta.get(k).map_or_else(|| "None".into(), tks_core::pyval::py_str)
}

/// `build_prompt(sess, chunk, sents, mentions, item_id)`.
pub fn build_prompt(
    sess: &Session<'_>,
    chunk: &ChunkInfo,
    sents: &[String],
    mentions: &Mentions,
    item_id: Option<&str>,
) -> crate::session::Result<String> {
    let ctext = sess.ctext(chunk);
    let mut gl = Vec::new();
    for eid in mentions.named(&ctext) {
        let Some((ty, name, forms)) = mentions.entities.get(&eid) else {
            continue;
        };
        let al: Vec<&str> = forms
            .iter()
            .filter(|(raw, k)| *k == "alias" && *raw != eid)
            .map(|(r, _)| r.as_str())
            .take(6)
            .collect();
        let mut line = format!("  - {eid} ({ty}) — {name}");
        if !al.is_empty() {
            line.push_str(" | aliases: ");
            line.push_str(&al.join("; "));
        }
        gl.push(line);
    }
    let cut = LINKS_MAX_SENTENCE_CHARS;
    let listed: Vec<String> = sents
        .iter()
        .enumerate()
        .map(|(i, s)| {
            let head: String = s.chars().take(cut).collect();
            format!(
                "  {}. \"{head}{}\"",
                i + 1,
                if s.chars().count() > cut { "..." } else { "" }
            )
        })
        .collect();
    let mut head = format!("[tks.links | doc {} | chunk {}", sess.doc_id, chunk.id);
    if let Some(w) = item_id {
        let _ = write!(head, " | item {w}");
    }
    let _ = write!(
        head,
        "]\nDocument {}: type={}; observed_at={}",
        sess.doc_id,
        meta_str(&sess.meta, "type"),
        meta_str(&sess.meta, "date")
    );
    let parts = [
        head,
        TASK.to_string(),
        format!(
            "Glossary (entities named in this chunk):\n{}",
            if gl.is_empty() {
                "(none)".into()
            } else {
                gl.join("\n")
            }
        ),
        format!("Candidate sentences ({}):\n{}", sents.len(), listed.join("\n")),
        crate::prompt::chunk_block(sess, chunk, None)?,
        format!("REPLY FORMAT: {}", reply_format()),
    ];
    Ok(parts.join("\n\n") + "\n")
}

/// `validate(sess, chunk, obj, n_sentences)` -> `(clean, errors, warnings)`; `clean = {"facts": [...]}` (completed, validated).
#[must_use]
#[allow(clippy::too_many_lines)] // `passes_links.validate` check by check
pub fn validate(
    sess: &Session<'_>,
    chunk: &ChunkInfo,
    obj: &Value,
    n_sentences: usize,
) -> (Option<Value>, Vec<String>, Vec<String>) {
    let (mut errs, mut warns) = (Vec::new(), Vec::new());
    let mut obj = obj;
    if let Some(m) = obj.as_object()
        && m.len() == 1
        && let Some(inner) = m.get(&sess.doc_id).filter(|v| v.is_object())
    {
        obj = inner;
    }
    let Some(m) = obj.as_object() else {
        return (None, vec!["the response must be one JSON object".into()], warns);
    };
    if m.is_empty() {
        return (
            None,
            vec![format!(
                "an empty object `{{}}` is not an answer for links {}: reply with {{\"facts\": [...], \"sentences_checked\": N}} or {{\"facts\": [], \"no_links\": true, \"sentences_checked\": N}}",
                chunk.id
            )],
            warns,
        );
    }
    let mut extra: Vec<&String> = m
        .keys()
        .filter(|k| !ANSWER_KEYS.contains(&k.as_str()) && !IDENTITY_KEYS.contains(&k.as_str()))
        .collect();
    extra.sort_dyn();
    if !extra.is_empty() {
        warns.push(format!(
            "ignored keys (the links step takes only facts, sentences_checked, no_links): {}",
            extra.iter().map(|s| s.as_str()).collect::<Vec<_>>().join(", ")
        ));
    }
    let n = m.get("sentences_checked");
    let n_int = n.filter(|v| v.is_i64() || v.is_u64()).and_then(Value::as_i64);
    if n_int != i64::try_from(n_sentences).ok() {
        errs.push(format!(
            "sentences_checked must be {n_sentences} (the number of candidate sentences listed), got {}",
            n_int.map_or_else(
                || json_type(n.unwrap_or(&Value::Null)).to_string(),
                |x| x.to_string()
            )
        ));
    }
    let empty = Vec::new();
    let facts_in = match m.get("facts") {
        None | Some(Value::Null) => &empty,
        Some(Value::Array(a)) => a,
        Some(other) => {
            errs.push(format!(
                "bad type: facts must be a list, got {}",
                json_type(other)
            ));
            return (None, errs, warns);
        }
    };
    let ctext = sess.ctext(chunk);
    let reg = StoreRegistry::new(sess.store);
    let mut clean: Vec<Value> = Vec::new();
    for (i, f) in facts_in.iter().enumerate() {
        let mut e: Option<String> = None;
        let mut g = Value::Null;
        if !f.is_object() {
            e = Some("fact is not an object".into());
        } else if !f
            .get("predicate")
            .and_then(Value::as_str)
            .is_some_and(|p| GRAPH_PREDICATES.contains(&p))
        {
            e = Some(format!(
                "unknown predicate for the links step: {}; use one of {}",
                f.get("predicate")
                    .map_or_else(|| "None".into(), tks_core::pyval::py_repr),
                GRAPH_PREDICATES.join(", ")
            ));
        } else {
            let q = f.get("quote");
            let qn = q
                .and_then(Value::as_str)
                .map(tks_textnorm::collapse_ws)
                .unwrap_or_default();
            if qn.is_empty() {
                e = Some(match q {
                    None | Some(Value::Null | Value::String(_)) => "quote is missing".into(),
                    Some(other) => format!("bad type: quote must be a string, got {}", json_type(other)),
                });
            } else if !tks_textnorm::quote_in_text(&qn, &ctext) {
                e = Some(format!(
                    "quote is not a verbatim substring of this chunk ({}): {}",
                    chunk.id,
                    py_repr(&qn.chars().take(70).collect::<String>())
                ));
            }
        }
        if e.is_none() {
            g = normalize_item(f, &sess.meta);
            g["pass"] = json!(PROVENANCE);
            match tks_validate::extract::validate_fact(&g, &sess.text, &sess.meta, &reg) {
                Ok(v) => {
                    let vv = v.to_value();
                    let k = |x: &Value| {
                        tks_textnorm::casefold(&tks_textnorm::collapse_ws(&tks_core::pyval::py_str(x)))
                    };
                    if k(&vv["subject"]) == k(&vv["object"]) {
                        e = Some("subject and object are the same thing".into());
                    }
                }
                Err(r) => e = Some(r.message().to_string()),
            }
        }
        match e {
            Some(msg) => errs.push(format!("facts[{i}]: {msg}")),
            None => clean.push(g),
        }
    }
    if errs.is_empty() && clean.is_empty() && m.get("no_links") != Some(&json!(true)) {
        errs.push(format!(
            "no link listed for {}: add \"no_links\": true (with sentences_checked) when the sentences state none",
            chunk.id
        ));
    }
    if !errs.is_empty() {
        return (None, errs, warns);
    }
    let mut out = Map::new();
    out.insert("facts".into(), Value::Array(clean));
    (Some(Value::Object(out)), Vec::new(), warns)
}

/// `store_answer(sess, chunk_id, clean, by, answered_at, sents)`.
pub fn store_answer(
    sess: &Session<'_>,
    chunk_id: &str,
    clean: &Value,
    by: &str,
    answered_at: &str,
    sents: &[String],
) -> crate::session::Result<()> {
    crate::json::write_json(
        &sess.resp_path(STAGE, chunk_id),
        &json!({"stage": STAGE, "chunk": chunk_id, "by": by, "answered_at": answered_at, "sentences": sents,
                "coverage": {"sentences_checked": sents.len()}, "response": clean}),
        &[],
    )
}
