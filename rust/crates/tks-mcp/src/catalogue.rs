//! The tool catalogues of `tks/mcp_server.py` (`Catalogue`) and `tks/mcp_daily.py` (`DAILY`, `daily_schema`), ported so that
//! `tools/list` writes the reference's bytes:
//!
//! * `full`: the 21 task-shaped tools of [`DAILY`] (the reference's `daily`) and `tks_recall`, each ONE operation with the spec schema of
//!   the keys it exposes, every `$ref` inlined, nested descriptions dropped, `actor` left out, `idempotency_key` optional (derived from
//!   the call when absent);
//! * `daily` (the default, SB-1): the 8 answerer tools of [`DAILY_TOOLS`], each listed exactly as in `full`;
//! * `owner` (SB-1): [`OWNER_TOOLS`], the answerer tools, the owner's 4 writing tools and the 3 read tools those take their ids from;
//! * `spec`: one tool per operation of `spec/mcp-tools.json` the dispatcher serves (the request schema cut to the operation's keys, the id
//!   classes widened to strings), then `tks_poc_<verb>` for the `poc.*` extensions;
//! * `legacy`: the 17 tools of the proof of concept (`data/legacy-tools.json`, written by `rust/tools/gen_mcp_legacy.py`) with their argument
//!   maps; `all` = spec + legacy.

#![allow(clippy::items_after_statements)] // the walkers sit next to the step that uses them, as in the reference

use serde_json::{Map, Value, json};
use std::collections::HashSet;
use std::fmt::Write as _;
use std::sync::OnceLock;
use tks_core::SortDyn;
use tks_l1::OPS;

/// The tools of `spec/mcp-tools.json`, cut to the keys a catalogue reads (`build.rs`)
const SPEC: &str = include_str!(concat!(env!("OUT_DIR"), "/mcp-tools-min.json"));
const LEGACY: &str = include_str!(concat!(env!("OUT_DIR"), "/legacy-tools-min.json"));

/// RC-4, AG-1: what the daily `tks_recall` tool says it does, and how to answer with it (general guidance, no example of any data set).
pub const RECALL_DESCRIPTION: &str = "Start here for a question in words. Runs the searches an answer needs (the question, its rare words alone and in pairs, the named entities' owner / target-date / decision history, the reader's asks, the best documents again), merges them and returns one page of cited rows (30 by default, up to 40) of at most about 12 KB. `answer` comes first: an owner, target-date or status question gets the slot's own answer (the newest value, then every value with when it was stated), and named entities their owner / date / decision changes. Then one group per document: its id, date, title and a one-line summary once, its rows newest first (claim, status, owner, due, its own date, the quote when it adds to the claim). An open item comes with `later`: later rows on it that report it done or happened; check them and the newest document before calling anything still open, overdue or absent. Keep the default limit: a smaller one is raised to 30, and the page is cut by bytes, not rows. No document fills a page while others match; the newest matching document is always on the first page; documents that did not fit are listed under `also matched`. When `next page` says more rows remain, call tks_recall again with the same question and that `cursor`. Read the next page, or call tks_recall again naming the subject or document, for an owner, date, what-changed or cross-source question, a list or several-part question, or whenever a point is still missing. Then read the full text (tks_document, include_text: true) of the 3 to 5 most relevant documents, always including the newest one on the topic, and answer every part (facts, decisions, dates, owners, reasons, current status), newest state first; tks_search (rare words) finds more.";
/// RC-13: what the `limit` of `tks_recall` does.
pub const RECALL_LIMIT: &str = "rows on the page: 30 by default and at least (a smaller value is raised), at most 40; the page stops at about 12 KB either way";

/// RC-1, RC-4: the daily `tks_search` description (the reference's, plus the lean rows and when to filter by document).
pub const SEARCH_DESCRIPTION: &str = "Ranked word search over facts, staged facts, commitments and document titles; \"quoted\" = phrase, -word excludes. Use for topics and for the rare words of a question. Rows are lean (claim, date, owner, status, due, short quote; titles once in `docs`); full: true for every field. Give `doc` only when the question names that document: a guessed document hides the rows that answer.";

/// `tks.l1_ops.KEY_RE.pattern`
pub const KEY_PATTERN: &str = "^[A-Za-z0-9._:-]{8,128}$";

/// The catalogues `--tools` accepts: the 3 profiles of the daily tools first (SB-1), then the reference's other catalogues.
pub const CATALOGUES: [&str; 6] = ["daily", "owner", "full", "spec", "legacy", "all"];

/// D29 (MCP-7): the one message for a catalogue name that is not one of [`CATALOGUES`], shared by `tks mcp --tools` and the conformance
/// adapter: the name as given (JSON-quoted) and every catalogue.
#[must_use]
pub fn unknown_catalogue(which: &str) -> String {
    format!(
        "unknown catalogue {}: one of {}",
        Value::String(which.to_string()),
        CATALOGUES.join(", ")
    )
}

/// SB-1: the answerer catalogue, the default (settle S3: on 105 questions the 8-tool and the 22-tool catalogues both score 87.6%, paired
/// +0.0 [-2.1, +1.9], 0 confident-wrong, and 8 tools cost 11% fewer credits per answer). Listed in `full`'s order.
pub const DAILY_TOOLS: [&str; 8] = [
    "tks_recall",
    "tks_search",
    "tks_entity",
    "tks_doc_diff",
    "tks_commitments",
    "tks_my_asks",
    "tks_documents",
    "tks_document",
];

/// SB-1: the owner's catalogue: [`DAILY_TOOLS`], the 4 writing tools (`tks_undo` was used by the owner on 2026-12-19), and the 3 read
/// tools those 4 name as the source of their ids (`tks_review_next`: the index `tks_review_answer` takes; `tks_query`: the claim keys
/// `tks_dismiss` takes; `tks_events`: the event ids `tks_undo` takes), so that no description names a tool the profile lacks.
pub const OWNER_TOOLS: [&str; 15] = [
    "tks_recall",
    "tks_query",
    "tks_search",
    "tks_entity",
    "tks_doc_diff",
    "tks_commitments",
    "tks_my_asks",
    "tks_documents",
    "tks_document",
    "tks_add_document",
    "tks_review_next",
    "tks_review_answer",
    "tks_dismiss",
    "tks_events",
    "tks_undo",
];

/// Is `which` one of the profiles of the daily tools (`daily`, `owner`, `full`)? They share tools, schemas, descriptions and results.
#[must_use]
pub fn is_daily_family(which: &str) -> bool {
    matches!(which, "daily" | "owner" | "full")
}

/// The tools a profile of the daily tools keeps (`None`: every tool of `full`, or not a profile).
fn profile_tools(which: &str) -> Option<&'static [&'static str]> {
    match which {
        "daily" => Some(&DAILY_TOOLS),
        "owner" => Some(&OWNER_TOOLS),
        _ => None,
    }
}

/// SB-1: the tool names (`tks_` and a lowercase word, not inside a longer word or a dotted path) a text names, in order of first
/// mention, each once.
#[must_use]
pub fn named_tools(text: &str) -> Vec<String> {
    let b = text.as_bytes();
    let word = |c: u8| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'_';
    let mut out: Vec<String> = Vec::new();
    let mut i = 0;
    while let Some(k) = text[i..].find("tks_") {
        let s = i + k;
        let mut e = s + 4;
        while e < b.len() && word(b[e]) {
            e += 1;
        }
        let starts_word =
            s == 0 || !(b[s - 1].is_ascii_alphanumeric() || b[s - 1] == b'_' || b[s - 1] == b'.');
        // a module path (`tks_l1.OPS`) is no tool; a sentence's full stop is
        let path = b.get(e) == Some(&b'.') && b.get(e + 1).is_some_and(u8::is_ascii_alphanumeric);
        let name = text[s..e].trim_end_matches('_');
        if starts_word && !path && name.len() > 4 && !out.iter().any(|x| x == name) {
            out.push(name.to_string());
        }
        i = e.max(s + 4);
    }
    out
}

/// How a tool's arguments become the operation request (`mcp_server.LEGACY`; every other tool passes them through).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArgMap {
    /// the arguments as they are
    Identity,
    /// `tks_ask`: drop `qualifiers`
    DropQualifiers,
    /// `tks_query`: `limit` 50 and `include` "doc" unless given
    QueryDefaults,
}

/// One tool: what `tools/list` shows and how a call reaches its operation.
#[derive(Debug, Clone)]
pub struct Tool {
    pub name: String,
    pub operation: &'static str,
    pub args: ArgMap,
    /// the schema the arguments are validated against
    pub schema: Value,
    /// the `tools/list` entry
    pub listing: Value,
}

/// The tools one server lists, in the reference's order, and which of them derive an idempotency key.
#[derive(Debug)]
pub struct Catalogue {
    pub which: &'static str,
    pub tools: Vec<Tool>,
    pub derive_keys: HashSet<String>,
}

#[derive(Debug)]
pub(crate) struct Daily {
    pub name: &'static str,
    pub operation: &'static str,
    pub keys: Option<&'static [&'static str]>,
    pub description: &'static str,
    pub params: &'static [(&'static str, &'static str)],
}

pub(crate) static DAILY: &[Daily] = &[
    Daily {
        name: "tks_ask",
        operation: "facts.ask",
        keys: Some(&[
            "subject",
            "predicate",
            "as_of",
            "via_object",
            "doc",
            "revision",
            "include_unconfirmed",
            "compact",
        ]),
        description: "The folded answer for one slot (who owns X, status of Y) with the quote behind each value. 'who owns X' = subject X, via_object true.",
        params: &[
            ("subject", "entity id or name / alias / login"),
            ("as_of", "YYYY-MM-DD: only what was known then"),
            ("revision", "with doc (one document): what that version said"),
            ("via_object", "answer 'who <predicate> subject'"),
            ("doc", "only facts from these documents (id or title words)"),
            ("include_unconfirmed", "also staged facts (default true)"),
            ("compact", "drop quotes"),
        ],
    },
    Daily {
        name: "tks_query",
        operation: "facts.query",
        keys: Some(&[
            "text",
            "predicate",
            "doc",
            "include_unconfirmed",
            "limit",
            "compact",
        ]),
        description: "Everything known about an entity, surface or phrase: facts and commitments, each with its quote.",
        params: &[("text", "entity, surface or phrase")],
    },
    Daily {
        name: "tks_search",
        operation: "facts.search",
        keys: Some(&[
            "text",
            "kind",
            "since",
            "until",
            "doc",
            "owner",
            "stated_by",
            "status",
            "predicate",
            "limit",
            "offset",
            "compact",
        ]),
        description: "Ranked word search over facts, staged facts, commitments and document titles; \"quoted\" = phrase, -word excludes. Use for topics.",
        params: &[
            ("kind", "fact | staged | commitment | document"),
            ("owner", "commitment owner"),
            ("stated_by", "who wrote the sentence"),
            ("status", "commitment status"),
        ],
    },
    Daily {
        name: "tks_entity",
        operation: "entities.get",
        keys: None,
        description: "The page of one entity (relations, open actions fresh first, decisions, risks, timeline, documents), or for a phrase that is no entity its topic page: every quote that names it, by document.",
        params: &[
            ("surface", "name, alias, login, 'Last, First' or any phrase"),
            ("limits", "per-section caps (lifts the 18 KB cut)"),
        ],
    },
    Daily {
        name: "tks_entities",
        operation: "entities.search",
        keys: Some(&["text", "types", "limit"]),
        description: "Find entities by name, alias, login or a likely variant; best first.",
        params: &[],
    },
    Daily {
        name: "tks_timeline",
        operation: "facts.timeline",
        keys: Some(&["text", "since", "until", "as_of", "docs", "per_doc", "compact"]),
        description: "How a thing changed: status / target_date values and dated records by document; for an entity the history of target date, status and owner and its decision chains.",
        params: &[("text", "entity or surface")],
    },
    Daily {
        name: "tks_history",
        operation: "facts.history",
        keys: Some(&[
            "view",
            "text",
            "predicate",
            "as_of",
            "since",
            "until",
            "doc",
            "revision",
            "only_changed",
            "limit",
            "offset",
        ]),
        description: "Change over time. slot: every value of a slot, where stated, what superseded it; slips: target-date changes (old, new, days); owners: owner changes; decisions: what reversed them.",
        params: &[
            ("view", "slot (default) | slips | owners | decisions"),
            ("predicate", "slot: target_date (default), status, owner, ..."),
            ("since", "changes on or after"),
            ("only_changed", "decisions: only superseded ones"),
        ],
    },
    Daily {
        name: "tks_doc_diff",
        operation: "documents.diff",
        keys: Some(&[
            "doc_id",
            "from_rev",
            "to_rev",
            "include_rows",
            "max_sections",
            "offset",
        ]),
        description: "What changed between two versions of a document: changed lines by section, and facts / records added, withdrawn or changed. Versions: tks_document / documents.revisions.",
        params: &[
            ("from_rev", "default to_rev - 1"),
            ("to_rev", "default the current version"),
        ],
    },
    Daily {
        name: "tks_neighbours",
        operation: "graph.neighbourhood",
        keys: Some(&[
            "entity",
            "depth",
            "kinds",
            "include_staged",
            "mentions",
            "as_of",
            "max_nodes",
        ]),
        description: "What an entity is connected to (owns, uses, member_of, depends_on, ...), every edge with its quotes.",
        params: &[
            ("kinds", "predicates or inverse names"),
            ("mentions", "add co-mention suggestions (never facts)"),
        ],
    },
    Daily {
        name: "tks_path",
        operation: "graph.path",
        keys: Some(&[
            "source",
            "target",
            "max_hops",
            "k",
            "include_staged",
            "mentions",
            "as_of",
        ]),
        description: "How two entities are related: the shortest paths, each hop with its quote; NO_PATH when nothing connects them.",
        params: &[],
    },
    Daily {
        name: "tks_commitments",
        operation: "commitments.query",
        keys: Some(&[
            "text",
            "kind",
            "status",
            "owner",
            "for_person",
            "subject",
            "due_after",
            "due_before",
            "overdue",
            "as_of",
            "since",
            "until",
            "doc",
            "order",
            "group_by",
            "limit",
            "offset",
            "compact",
        ]),
        description: "Actions, decisions, risks and milestones with filters. What a person must do: for_person (+ status open, order due).",
        params: &[
            ("for_person", "what this person owns or was asked to do"),
            ("overdue", "not done, due before as_of (as_of required)"),
            ("group_by", "counts instead of rows"),
        ],
    },
    Daily {
        name: "tks_my_asks",
        operation: "commitments.asks",
        keys: Some(&[
            "person",
            "as_of",
            "include_done",
            "include_stale",
            "include_own",
            "include_involved",
            "include_lapsed",
            "include_waiting",
            "text",
            "limit",
            "cursor",
            "max_bytes",
        ]),
        description: "What people asked me to do and is still open, most urgent first, with due date, status, who asked and the source; copies collapsed.",
        params: &[
            ("person", "default: the workspace owner"),
            ("as_of", "YYYY-MM-DD (default today)"),
            ("include_stale", "asks more than a year old"),
            (
                "include_own",
                "my own action items too (default true; false = asks of me only)",
            ),
            (
                "include_involved",
                "also asks that only involve me (someone else's action, a group ask, an unassigned owner)",
            ),
            (
                "include_lapsed",
                "also short-horizon chat or meeting promises whose window passed days ago",
            ),
            (
                "include_waiting",
                "also what I asked other people to do that is still open (band waiting, with the owner)",
            ),
            ("cursor", "next_cursor of the previous page"),
        ],
    },
    Daily {
        name: "tks_documents",
        operation: "documents.list",
        keys: Some(&[
            "title",
            "date_from",
            "date_to",
            "kind",
            "possible_hr",
            "limit",
            "offset",
        ]),
        description: "Find documents by title words, date range or kind; pass a doc_id as `doc` to the other tools.",
        params: &[],
    },
    Daily {
        name: "tks_document",
        operation: "documents.get",
        keys: Some(&["doc_id", "include_text", "revision"]),
        description: "One document's metadata, and its text with include_text.",
        params: &[],
    },
    Daily {
        name: "tks_add_document",
        operation: "documents.put",
        keys: Some(&["external_key", "text", "date", "fidelity", "title", "flags"]),
        description: "Add (or revise) a document. Extraction runs later in the model step; the same text again is a no-op.",
        params: &[
            ("external_key", "stable source key (path, URL, ticket id)"),
            ("date", "YYYY-MM-DD"),
            (
                "fidelity",
                "STT_SUMMARY (meeting notes), RAW_TRANSCRIPT, DESIGN_DOC, DERIVED",
            ),
            (
                "flags",
                "sensitive, draft or generated; possible_hr is accepted and ignored",
            ),
        ],
    },
    Daily {
        name: "tks_review_next",
        operation: "clarifications.pack",
        keys: Some(&["kind", "limit", "offset"]),
        description: "The clarification questions worth answering now (unknown names), with evidence and choices, plus the index tks_review_answer needs.",
        params: &[(
            "kind",
            "person | service | project | team | concept | unknown | any (one group kind); commitment (the commitment corrections) | all (one review across kinds, ranked by payoff)",
        )],
    },
    Daily {
        name: "tks_review_answer",
        operation: "clarifications.apply_pack",
        keys: Some(&["index", "answers", "dry_run"]),
        description: "Answer review questions: answers [{id, choice (a choice label), other}] and the index entries of those ids from tks_review_next.",
        params: &[("dry_run", "report what would happen")],
    },
    Daily {
        name: "tks_dismiss",
        operation: "facts.dismiss",
        keys: Some(&["claim_key", "reason"]),
        description: "Mark a claim wrong by its claim_key (on tks_query fact rows); later extractions of it stay dismissed. Undo with tks_undo.",
        params: &[],
    },
    Daily {
        name: "tks_events",
        operation: "registry.events",
        keys: Some(&["status", "entity_id", "limit", "offset"]),
        description: "The registry decisions (answers, aliases, new entities, splits, retypes, dismissals), newest first, with their event ids.",
        params: &[("status", "event kind, e.g. alias, new_entity, split, junk")],
    },
    Daily {
        name: "tks_undo",
        operation: "registry.undo",
        keys: Some(&["event_id"]),
        description: "Undo one registry decision by event id (from tks_events). Refused while a later decision depends on it.",
        params: &[],
    },
    Daily {
        name: "tks_stats",
        operation: "workspace.stats",
        keys: Some(&[]),
        description: "Counts: facts, staged facts, entities, open clarifications, contested slots.",
        params: &[],
    },
];

const DROP_ANNOTATIONS: [&str; 5] = ["description", "$schema", "title", "examples", "$comment"];
/// id classes of the spec the proof of concept does not issue yet (docs/DEFECTS.md G06): validated as plain strings
const WIDENED_IDS: [&str; 9] = [
    "EntityId",
    "DocId",
    "FactId",
    "ClaimKey",
    "StagedFactId",
    "CommitmentId",
    "ClarificationGroupId",
    "DecisionId",
    "AuditId",
];

fn parse(text: &str) -> Value {
    // compiled in and checked by the tests; a failure is a build defect
    tks_core::json::parse_str(text).unwrap_or(Value::Null)
}

fn spec_doc() -> &'static Value {
    static S: OnceLock<Value> = OnceLock::new();
    S.get_or_init(|| parse(SPEC))
}

fn legacy_doc() -> &'static Value {
    static S: OnceLock<Value> = OnceLock::new();
    S.get_or_init(|| parse(LEGACY))
}

/// `tks.mcp_server.SERVER_INFO`
#[must_use]
pub fn server_info() -> Value {
    legacy_doc()
        .get("server_info")
        .cloned()
        .unwrap_or_else(|| json!({"name": "tks", "version": "0.7.0"}))
}

/// The keys an operation takes (`OpDef.required + optional`, with `idempotency_key` and `actor` for a mutating one).
fn allowed(o: &tks_l1::OpDef) -> Vec<&'static str> {
    let mut v: Vec<&'static str> = o.required.iter().chain(o.optional).copied().collect();
    if o.mutating {
        v.extend(["idempotency_key", "actor"]);
    }
    v
}

/// `mcp_server._restrict`: the spec request schema cut to the keys the operation takes, the id classes widened.
fn restrict(schema: &Value, o: &tks_l1::OpDef) -> Value {
    let mut s = schema.clone();
    let allowed = allowed(o);
    if let Some(defs) = s.get_mut("$defs").and_then(Value::as_object_mut) {
        // D25: `actor` as the dispatcher reads it (tks_l1::rules::actor_ref): the id alone, or {id, kind?, on_behalf_of?}
        if let Some(old) = defs.get("ActorRef") {
            let desc = old.get("description").cloned().unwrap_or_else(|| json!(""));
            defs.insert(
                "ActorRef".into(),
                json!({"type": ["string", "object"], "minLength": 1, "maxLength": 128, "description": desc,
                       "properties": {"id": {"type": "string", "minLength": 1, "maxLength": 128},
                                      "kind": {"type": "string", "enum": tks_l1::rules::ACTOR_KINDS},
                                      "on_behalf_of": {"type": ["string", "null"], "minLength": 1, "maxLength": 128}},
                       "required": ["id"], "additionalProperties": false}),
            );
        }
        for nm in WIDENED_IDS {
            let key = format!("Common_{nm}");
            if let Some(old) = defs.get(&key) {
                let desc = old.get("description").cloned().unwrap_or_else(|| json!(""));
                defs.insert(
                    key,
                    json!({"type": "string", "minLength": 1, "maxLength": 300, "description": desc}),
                );
            }
        }
    }
    fn cut(node: &mut Value, allowed: &[&'static str]) {
        let Some(m) = node.as_object_mut() else {
            return;
        };
        if let Some(props) = m.get("properties").and_then(Value::as_object).cloned() {
            let pos = |k: &str| props.keys().position(|x| x == k);
            let mut keys: Vec<&str> = allowed.to_vec();
            keys.sort_by_dyn(|a, b| {
                let (pa, pb) = (pos(a), pos(b));
                (pa.is_none(), pa.unwrap_or(0), *a).cmp(&(pb.is_none(), pb.unwrap_or(0), *b))
            });
            let mut out = Map::new();
            for k in keys {
                out.insert(k.to_string(), props.get(k).cloned().unwrap_or_else(|| json!({})));
            }
            let req: Vec<Value> = m
                .get("required")
                .and_then(Value::as_array)
                .map(|r| {
                    r.iter()
                        .filter(|k| k.as_str().is_some_and(|k| allowed.contains(&k)))
                        .cloned()
                        .collect()
                })
                .unwrap_or_default();
            m.insert("properties".into(), Value::Object(out));
            m.insert("required".into(), Value::Array(req));
        }
        for k in ["oneOf", "anyOf"] {
            if let Some(subs) = m.get_mut(k).and_then(Value::as_array_mut) {
                for sub in subs {
                    cut(sub, allowed);
                }
            }
        }
    }
    cut(&mut s, &allowed);
    s
}

/// `mcp_daily._inline`: every `#/$defs/X` replaced by a copy of X, the annotation keywords dropped (property NAMES are kept).
fn inline(node: &Value, defs: &Map<String, Value>, stack: &mut Vec<String>) -> Value {
    match node {
        Value::Array(a) => Value::Array(a.iter().map(|x| inline(x, defs, stack)).collect()),
        Value::Object(m) => {
            if let Some(r) = m.get("$ref").and_then(Value::as_str) {
                let name = r.rsplit('/').next().unwrap_or(r).to_string();
                if stack.contains(&name) {
                    return node.clone(); // recursive definition: the spec has none (the reference raises)
                }
                let mut merged = defs
                    .get(&name)
                    .and_then(Value::as_object)
                    .cloned()
                    .unwrap_or_default();
                for (k, v) in m {
                    if k != "$ref" {
                        merged.insert(k.clone(), v.clone());
                    }
                }
                stack.push(name);
                let out = inline(&Value::Object(merged), defs, stack);
                stack.pop();
                return out;
            }
            let mut out = Map::new();
            for (k, v) in m {
                if DROP_ANNOTATIONS.contains(&k.as_str()) || k == "$defs" {
                    continue;
                }
                if (k == "properties" || k == "patternProperties") && v.is_object() {
                    let mut p = Map::new();
                    for (pk, pv) in v.as_object().into_iter().flatten() {
                        p.insert(pk.clone(), inline(pv, defs, stack));
                    }
                    out.insert(k.clone(), Value::Object(p));
                } else {
                    out.insert(k.clone(), inline(v, defs, stack));
                }
            }
            Value::Object(out)
        }
        other => other.clone(),
    }
}

/// `mcp_daily._merge_branches`: a `oneOf` of closed object branches over the same keys -> one property list + `oneOf` of `required`s.
fn merge_branches(s: &mut Value) {
    let Some(m) = s.as_object_mut() else {
        return;
    };
    let Some(br) = m.get("oneOf").and_then(Value::as_array).cloned() else {
        return;
    };
    if br.is_empty() || m.contains_key("properties") {
        return;
    }
    let closed = br.iter().all(|b| {
        b.as_object().is_some_and(|o| {
            o.get("type") == Some(&json!("object"))
                && o.get("additionalProperties") == Some(&json!(false))
                && o.keys()
                    .all(|k| ["type", "additionalProperties", "properties", "required"].contains(&k.as_str()))
        })
    });
    if !closed {
        return;
    }
    let keysets: Vec<Vec<String>> = br
        .iter()
        .map(|b| {
            let mut k: Vec<String> = b["properties"]
                .as_object()
                .map(|p| p.keys().cloned().collect())
                .unwrap_or_default();
            k.sort_dyn();
            k
        })
        .collect();
    if keysets.iter().any(|k| *k != keysets[0]) {
        return;
    }
    let mut props = Map::new();
    for b in &br {
        for (k, v) in b["properties"].as_object().into_iter().flatten() {
            let empty = v.as_object().is_some_and(Map::is_empty);
            if !empty || !props.contains_key(k) {
                let val = if empty {
                    props.get(k).cloned().unwrap_or_else(|| json!({}))
                } else {
                    v.clone()
                };
                props.insert(k.clone(), val);
            }
        }
    }
    m.insert("additionalProperties".into(), json!(false));
    m.insert("properties".into(), Value::Object(props));
    m.insert(
        "oneOf".into(),
        Value::Array(
            br.iter()
                .map(|b| json!({"required": b.get("required").cloned().unwrap_or_else(|| json!([]))}))
                .collect(),
        ),
    );
}

/// `mcp_daily.daily_schema`: the compact, exact input schema of a daily tool.
fn daily_schema(spec_schema: &Value, keys: Option<&[&str]>, descriptions: &[(&str, &str)]) -> Value {
    let mut s = spec_schema.clone();
    let defs = s
        .get("$defs")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    fn cut(node: &mut Value, keys: Option<&[&str]>) {
        let Some(m) = node.as_object_mut() else {
            return;
        };
        if let Some(props) = m.get("properties").and_then(Value::as_object).cloned() {
            let kept: Map<String, Value> = props
                .into_iter()
                .filter(|(k, _)| {
                    k != "actor" && (keys.is_none_or(|ks| ks.contains(&k.as_str())) || k == "idempotency_key")
                })
                .collect();
            let req: Vec<Value> = m
                .get("required")
                .and_then(Value::as_array)
                .map(|r| {
                    r.iter()
                        .filter(|k| {
                            k.as_str()
                                .is_some_and(|k| kept.contains_key(k) && k != "idempotency_key")
                        })
                        .cloned()
                        .collect()
                })
                .unwrap_or_default();
            m.insert("properties".into(), Value::Object(kept));
            if req.is_empty() {
                m.shift_remove("required");
            } else {
                m.insert("required".into(), Value::Array(req));
            }
        }
        for k in ["oneOf", "anyOf"] {
            if let Some(subs) = m.get_mut(k).and_then(Value::as_array_mut) {
                for sub in subs {
                    cut(sub, keys);
                }
            }
        }
    }
    cut(&mut s, keys);
    let mut out = inline(&s, &defs, &mut Vec::new());
    merge_branches(&mut out);
    fn describe(node: &mut Value, descriptions: &[(&str, &str)]) {
        let Some(m) = node.as_object_mut() else {
            return;
        };
        if let Some(props) = m.get_mut("properties").and_then(Value::as_object_mut) {
            for (k, v) in props.iter_mut() {
                if let Some(vm) = v.as_object_mut() {
                    if let Some((_, d)) = descriptions.iter().find(|(n, _)| n == k) {
                        vm.insert("description".into(), json!(d));
                    }
                    if k == "idempotency_key" {
                        vm.insert(
                            "description".into(),
                            json!("optional; derived from the call when absent"),
                        );
                    }
                }
            }
        }
        for k in ["oneOf", "anyOf"] {
            if let Some(subs) = m.get_mut(k).and_then(Value::as_array_mut) {
                for sub in subs {
                    describe(sub, descriptions);
                }
            }
        }
    }
    describe(&mut out, descriptions);
    out
}

fn poc_schema(o: &tks_l1::OpDef) -> Value {
    let mut props = Map::new();
    for k in allowed(o) {
        props.insert(k.to_string(), json!({}));
    }
    let mut required: Vec<Value> = o.required.iter().map(|k| json!(k)).collect();
    if o.mutating {
        props.insert(
            "idempotency_key".into(),
            json!({"type": "string", "pattern": KEY_PATTERN}),
        );
        required.push(json!("idempotency_key"));
    }
    json!({"type": "object", "additionalProperties": false, "properties": props, "required": required})
}

/// The 4 MCP tool hints, in the order MCP lists them.
pub const HINTS: [&str; 4] = [
    "readOnlyHint",
    "destructiveHint",
    "idempotentHint",
    "openWorldHint",
];

/// The `poc.*` operations that remove stored records (the only destructive ones of the extension).
const DESTRUCTIVE_POC: [&str; 1] = ["poc.prune_idempotency"];

/// D29: the `annotations` of every tool that calls `operation`, all 4 hints always present (false ones included). An operation of
/// `spec/mcp-tools.json` states them as its spec entry does; the operations the spec does not list (`facts.recall`, `poc.*`) state
/// them from the dispatcher's table: read-only when not mutating, destructive only for [`DESTRUCTIVE_POC`], idempotent (a read, or a
/// write that takes an idempotency key: required by the spec and `tks_poc_*` schemas, derived for the daily and legacy tools), never
/// open-world (TKS reads and writes its own workspace only).
#[must_use]
pub fn hints(operation: &str) -> Value {
    let stated = spec_doc()
        .get("tools")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .find(|t| t["operation"] == json!(operation))
        .and_then(|t| t.get("annotations"))
        .and_then(Value::as_object);
    let read_only = operation == tks_recall::OPERATION || op_static(operation).is_some_and(|o| !o.mutating);
    let derived = [read_only, DESTRUCTIVE_POC.contains(&operation), true, false];
    let mut m = Map::new();
    for (k, d) in HINTS.iter().zip(derived) {
        let v = stated
            .and_then(|a| a.get(*k))
            .and_then(Value::as_bool)
            .unwrap_or(d);
        m.insert((*k).to_string(), Value::Bool(v));
    }
    Value::Object(m)
}

fn op_static(name: &str) -> Option<&'static tks_l1::OpDef> {
    OPS.iter().find(|o| o.name == name)
}

/// The combinators a client's `input_schema` may not have at its top level (some clients' tool APIs refuse a tool whose schema
/// starts with `oneOf`, `anyOf`, `allOf` or `not`).
pub const TOP_LEVEL_REFUSED: [&str; 4] = ["oneOf", "anyOf", "allOf", "not"];

/// A list of argument names as `` `a` `` / `` `a` + `b` ``.
fn names(req: Option<&Value>) -> String {
    let v: Vec<String> = req
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(|k| format!("`{k}`"))
        .collect();
    if v.is_empty() {
        "no argument".to_string()
    } else {
        v.join(" + ")
    }
}

/// MCP-1: the `tools/list` form of an input schema: the top-level combinators ([`TOP_LEVEL_REFUSED`]) folded away (a `oneOf` /
/// `anyOf` of object branches becomes one property list, required only where every branch requires it), and the rule they stated as
/// a sentence for the description (`None` when there was none). The call is still checked against the original schema
/// ([`Tool::schema`]), so a call that breaks the rule is refused with the same error as before.
#[must_use]
pub fn advertised(schema: &Value) -> (Value, Option<String>) {
    let Some(m) = schema.as_object() else {
        return (schema.clone(), None);
    };
    if !TOP_LEVEL_REFUSED.iter().any(|k| m.contains_key(*k)) && m.get("type") == Some(&json!("object")) {
        return (schema.clone(), None);
    }
    let mut out = m.clone();
    let mut rules: Vec<String> = Vec::new();
    for k in TOP_LEVEL_REFUSED {
        let Some(sub) = out.shift_remove(k) else { continue };
        let branches: Vec<Value> = match sub {
            Value::Array(a) => a,
            other => vec![other],
        };
        if k == "not" {
            rules.push("Some argument combinations are refused (see the error of a refused call).".into());
            continue;
        }
        let common = merge_props(&mut out, &branches);
        if k == "allOf" {
            // every branch applies: their requirements together
            let mut all: Vec<Value> = out
                .get("required")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            for b in &branches {
                for r in b.get("required").and_then(Value::as_array).into_iter().flatten() {
                    if !all.contains(r) {
                        all.push(r.clone());
                    }
                }
            }
            if !all.is_empty() {
                out.insert("required".into(), Value::Array(all));
            }
            continue;
        }
        let mut req: Vec<Value> = out
            .get("required")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        for r in common {
            if !req.contains(&r) {
                req.push(r);
            }
        }
        if !req.is_empty() {
            out.insert("required".into(), Value::Array(req.clone()));
        }
        let alts: Vec<String> = branches
            .iter()
            .map(|b| {
                let own: Vec<Value> = b
                    .get("required")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter(|x| !req.contains(x))
                    .cloned()
                    .collect();
                names(Some(&Value::Array(own)))
            })
            .collect();
        rules.push(if k == "oneOf" {
            format!("Give exactly one of: {}.", alts.join(" or "))
        } else {
            format!("Give at least one of: {}.", alts.join(" or "))
        });
    }
    out.insert("type".into(), json!("object"));
    (Value::Object(out), (!rules.is_empty()).then(|| rules.join(" ")))
}

/// The properties of `branches` merged into `out` (a typed definition wins over an empty one), `additionalProperties: false` when a
/// branch is closed; the arguments every branch requires.
fn merge_props(out: &mut Map<String, Value>, branches: &[Value]) -> Vec<Value> {
    let mut props = out
        .get("properties")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let mut common: Option<Vec<Value>> = None;
    for b in branches {
        for (pk, pv) in b
            .get("properties")
            .and_then(Value::as_object)
            .into_iter()
            .flatten()
        {
            let empty = pv.as_object().is_some_and(Map::is_empty);
            if !props.contains_key(pk) || (!empty && props[pk].as_object().is_some_and(Map::is_empty)) {
                props.insert(pk.clone(), pv.clone());
            }
        }
        let req: Vec<Value> = b
            .get("required")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        common = Some(match common {
            None => req,
            Some(c) => c.into_iter().filter(|x| req.contains(x)).collect(),
        });
        if b.get("additionalProperties") == Some(&json!(false)) && !out.contains_key("additionalProperties") {
            out.insert("additionalProperties".into(), json!(false));
        }
    }
    if !props.is_empty() {
        out.insert("properties".into(), Value::Object(props));
    }
    common.unwrap_or_default()
}

impl Catalogue {
    fn push(&mut self, mut t: Tool) {
        // MCP-1: the advertised schema has no top-level combinator; the rule moves into the description
        if let Some(sch) = t.listing.get("inputSchema") {
            let (adv, rule) = advertised(sch);
            t.listing["inputSchema"] = adv;
            if let Some(r) = rule {
                let d = t.listing["description"].as_str().unwrap_or_default();
                t.listing["description"] = json!(if d.is_empty() { r } else { format!("{d} {r}") });
            }
        }
        if let Some(i) = self.tools.iter().position(|x| x.name == t.name) {
            self.tools[i] = t; // a dict assignment: the first position, the last value
        } else {
            self.tools.push(t);
        }
    }

    /// The catalogue `which` (one of [`CATALOGUES`]), or `None` for another name.
    #[must_use]
    #[allow(clippy::too_many_lines)] // the reference's one constructor, branch for branch
    pub fn build(which: &str) -> Option<Self> {
        let which: &'static str = CATALOGUES.iter().find(|c| **c == which)?;
        let mut cat = Self {
            which,
            tools: Vec::new(),
            derive_keys: HashSet::new(),
        };
        let spec_tools: &[Value] = spec_doc()
            .get("tools")
            .and_then(Value::as_array)
            .map_or(&[], Vec::as_slice);
        if is_daily_family(which) {
            for d in DAILY {
                let (Some(t), Some(o)) = (
                    spec_tools.iter().find(|t| t["operation"] == json!(d.operation)),
                    op_static(d.operation),
                ) else {
                    continue;
                };
                let sch = daily_schema(&restrict(&t["inputSchema"], o), d.keys, d.params);
                // D29: all four hints as the spec entry states them, false ones included (an absent hint takes the MCP default, which
                // reads a write as destructive and every tool as open-world)
                let listing = json!({"name": d.name, "description": d.description, "inputSchema": sch.clone(),
                                     "annotations": hints(o.name)});
                cat.push(Tool {
                    name: d.name.to_string(),
                    operation: o.name,
                    args: ArgMap::Identity,
                    schema: sch,
                    listing,
                });
                if o.mutating {
                    cat.derive_keys.insert(d.name.to_string());
                }
            }
        }
        if is_daily_family(which) {
            cat.recall_overlay();
        }
        if let Some(keep) = profile_tools(which) {
            cat.tools.retain(|t| keep.contains(&t.name.as_str()));
            cat.derive_keys.retain(|n| keep.contains(&n.as_str()));
        }
        if which == "all" || which == "spec" {
            for t in spec_tools {
                let Some(o) = t["operation"].as_str().and_then(op_static) else {
                    continue;
                };
                let sch = restrict(&t["inputSchema"], o);
                let name = t["name"].as_str().unwrap_or_default().to_string();
                let listing = json!({"name": name, "description": t["description"], "inputSchema": sch.clone(),
                                     "annotations": hints(o.name)});
                cat.push(Tool {
                    name,
                    operation: o.name,
                    args: ArgMap::Identity,
                    schema: sch,
                    listing,
                });
            }
            let mut poc: Vec<&'static tks_l1::OpDef> =
                OPS.iter().filter(|o| o.name.starts_with("poc.")).collect();
            poc.sort_by_key_dyn(|o| o.name);
            for o in poc {
                let name = format!("tks_poc_{}", &o.name[4..]);
                let sch = poc_schema(o);
                let listing = json!({"name": name, "description": format!("proof-of-concept extension {} (facade shapes)", o.name),
                                     "inputSchema": sch.clone(), "annotations": hints(o.name)});
                cat.push(Tool {
                    name,
                    operation: o.name,
                    args: ArgMap::Identity,
                    schema: sch,
                    listing,
                });
            }
        }
        if which == "all" || which == "legacy" {
            let doc = legacy_doc();
            for t in doc.get("tools").and_then(Value::as_array).into_iter().flatten() {
                let name = t["name"].as_str().unwrap_or_default().to_string();
                let Some(o) = doc["operations"][&name].as_str().and_then(op_static) else {
                    continue;
                };
                let args = match name.as_str() {
                    "tks_ask" => ArgMap::DropQualifiers,
                    "tks_query" => ArgMap::QueryDefaults,
                    _ => ArgMap::Identity,
                };
                if o.mutating {
                    cat.derive_keys.insert(name.clone());
                }
                // D29: the legacy tools state the hints of the operation they call, as every other catalogue does
                let mut listing = t.clone();
                listing["annotations"] = hints(o.name);
                cat.push(Tool {
                    name,
                    operation: o.name,
                    args,
                    schema: t["inputSchema"].clone(),
                    listing,
                });
            }
        }
        Some(cat)
    }

    /// RC-1, RC-4: the daily catalogue's Rust additions: `tks_recall` first, and `tks_search` with `full` (lean rows by default) and the
    /// answering guidance in its description. The reference's other tools are unchanged.
    fn recall_overlay(&mut self) {
        if let Some(t) = self.tools.iter_mut().find(|t| t.name == "tks_search") {
            let full = json!({"type": "boolean", "description": "every field of the operation's rows (default: lean rows)"});
            for sch in [&mut t.schema, &mut t.listing["inputSchema"]] {
                if let Some(p) = sch.get_mut("properties").and_then(Value::as_object_mut) {
                    p.insert("full".into(), full.clone());
                }
            }
            t.listing["description"] = json!(SEARCH_DESCRIPTION);
        }
        let schema = json!({
            "type": "object",
            "properties": {
                "question": {"type": "string", "minLength": 1, "maxLength": 1000, "description": "the question, in words"},
                "as_of": {"type": "string", "pattern": "^[0-9]{4}-[0-9]{2}-[0-9]{2}$", "description": "YYYY-MM-DD: only documents up to then"},
                "limit": {"type": "integer", "minimum": 1, "maximum": tks_recall::MAX_LIMIT, "description": RECALL_LIMIT},
                "full": {"type": "boolean", "description": "every field of each row in structuredContent (default: the rows by id; the text block has the claims)"},
                "cursor": {"type": "string", "minLength": 1, "maxLength": 64, "description": "the `next_cursor` of the previous page (same question, as_of and limit): the next page"},
            },
            "required": ["question"],
            "additionalProperties": false,
        });
        let listing = json!({"name": "tks_recall", "description": RECALL_DESCRIPTION, "inputSchema": schema.clone(),
                             "annotations": hints(tks_recall::OPERATION)});
        self.tools.insert(
            0,
            Tool {
                name: "tks_recall".into(),
                operation: tks_recall::OPERATION,
                args: ArgMap::Identity,
                schema,
                listing,
            },
        );
    }

    /// The catalogue `which`, built once per process when it is first asked for (the spec file is parsed then, not at startup).
    #[must_use]
    pub fn get(which: &str) -> Option<&'static Self> {
        static C: [OnceLock<Option<Catalogue>>; CATALOGUES.len()] =
            [const { OnceLock::new() }; CATALOGUES.len()];
        let i = CATALOGUES.iter().position(|c| *c == which)?;
        C[i].get_or_init(|| Self::build(CATALOGUES[i])).as_ref()
    }

    /// No tools (a defect fallback; never reached with the compiled-in files).
    #[must_use]
    pub fn empty() -> &'static Self {
        static E: OnceLock<Catalogue> = OnceLock::new();
        E.get_or_init(|| Self {
            which: "daily",
            tools: Vec::new(),
            derive_keys: HashSet::new(),
        })
    }

    /// SB-1: the tool names that a text of this catalogue (every string of every listing, and `instructions`) names and the catalogue
    /// does not list, each as (where, name): `where` is the tool's name, or `initialize` for `instructions`.
    #[must_use]
    pub fn names_outside(&self, instructions: &str) -> Vec<(String, String)> {
        fn strings<'a>(v: &'a Value, out: &mut Vec<&'a str>) {
            match v {
                Value::String(s) => out.push(s),
                Value::Array(a) => a.iter().for_each(|x| strings(x, out)),
                Value::Object(m) => m.values().for_each(|x| strings(x, out)),
                _ => {}
            }
        }
        let listed: HashSet<&str> = self.tools.iter().map(|t| t.name.as_str()).collect();
        let mut out = Vec::new();
        let mut texts: Vec<(String, Vec<&str>)> = vec![("initialize".into(), vec![instructions])];
        for t in &self.tools {
            let mut v = Vec::new();
            strings(&t.listing, &mut v);
            texts.push((t.name.clone(), v));
        }
        for (place, v) in texts {
            for text in v {
                for n in named_tools(text) {
                    if !listed.contains(n.as_str()) && !out.iter().any(|(p, x)| *p == place && *x == n) {
                        out.push((place.clone(), n));
                    }
                }
            }
        }
        out
    }

    /// The `tools/list` entries.
    #[must_use]
    pub fn listing(&self) -> Vec<Value> {
        self.tools.iter().map(|t| t.listing.clone()).collect()
    }

    #[must_use]
    pub fn tool(&self, name: &str) -> Option<&Tool> {
        self.tools.iter().find(|t| t.name == name)
    }

    /// UA-1: for a call with top-level arguments `tool` does not take, what it takes (the advertised properties, in listing order) and,
    /// per unknown key, the other tools of this catalogue that take it. `None` when every key is known.
    #[must_use]
    pub fn unknown_argument_hint(
        &self,
        tool: &Tool,
        args: &Map<String, Value>,
    ) -> Option<UnknownArgumentHint> {
        let props = |t: &Tool| -> Vec<String> {
            t.listing["inputSchema"]["properties"]
                .as_object()
                .map(|m| m.keys().cloned().collect())
                .unwrap_or_default()
        };
        let accepted = props(tool);
        let unknown: Vec<&String> = args.keys().filter(|k| !accepted.contains(*k)).collect();
        if unknown.is_empty() {
            return None;
        }
        let mut text = if accepted.is_empty() {
            format!("; {} takes no arguments", tool.name)
        } else {
            format!("; {} accepts: {}", tool.name, accepted.join(", "))
        };
        let mut elsewhere = Map::new();
        for k in unknown {
            let others: Vec<&str> = self
                .tools
                .iter()
                .filter(|t| t.name != tool.name && props(t).contains(k))
                .map(|t| t.name.as_str())
                .collect();
            if !others.is_empty() {
                let _ = write!(
                    text,
                    "; {} is an argument of {}",
                    tks_core::pyval::py_repr_str(k),
                    others.join(", ")
                );
            }
            elsewhere.insert(k.clone(), json!(others));
        }
        Some(UnknownArgumentHint {
            text,
            accepted,
            elsewhere,
        })
    }
}

/// What [`Catalogue::unknown_argument_hint`] tells a caller.
#[derive(Debug, Clone, PartialEq)]
pub struct UnknownArgumentHint {
    /// appended to the refusal's message
    pub text: String,
    /// the tool's arguments, in listing order
    pub accepted: Vec<String>,
    /// per unknown key: the other tools that take it (empty when none does)
    pub elsewhere: Map<String, Value>,
}

impl ArgMap {
    /// The operation request of a call's arguments.
    #[must_use]
    pub fn apply(self, args: &Map<String, Value>) -> Map<String, Value> {
        match self {
            Self::Identity => args.clone(),
            Self::DropQualifiers => args
                .iter()
                .filter(|(k, _)| *k != "qualifiers")
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect(),
            Self::QueryDefaults => {
                let mut m = Map::new();
                m.insert("limit".into(), json!(50));
                m.insert("include".into(), json!("doc"));
                for (k, v) in args {
                    m.insert(k.clone(), v.clone());
                }
                m
            }
        }
    }
}

#[cfg(test)]
mod recall_prose_tests {
    use super::{RECALL_DESCRIPTION, RECALL_LIMIT};

    /// The numbers the recall texts write by hand are the constants of tks-recall (default, maximum, the byte budget in KB).
    #[test]
    fn recall_prose_numbers_follow_the_recall_constants() {
        let (d, m, kb) = (
            tks_recall::DEFAULT_LIMIT,
            tks_recall::MAX_LIMIT,
            tks_recall::PAGE_BYTES / 1000,
        );
        assert_eq!(tks_recall::MIN_LIMIT, d);
        assert!(RECALL_LIMIT.contains(&format!("{d} by default")));
        assert!(RECALL_LIMIT.contains(&format!("at most {m};")));
        assert!(RECALL_LIMIT.contains(&format!("about {kb} KB")));
        assert!(
            RECALL_DESCRIPTION.contains(&format!("({d} by default, up to {m}) of at most about {kb} KB"))
        );
        assert!(RECALL_DESCRIPTION.contains(&format!("a smaller one is raised to {d}")));
    }
}
