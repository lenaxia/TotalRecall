//! `tks ask | query` and `tks retrieve ask | query | documents | commitments | search | describe | serve`: the retrieval commands of
//! `python3 -m tks.api_cli` (`ask`, `query`) and `python3 -m tks.ask` over the Rust libraries, plus the JSON-lines entry point the
//! differential harness (`conformance/runner/rust/diff_retrieve_k.py`) talks to. Nothing is written: the database is opened read-only.
//!
//! ```text
//! tks ask SUBJECT PREDICATE --db DB --corpus DIR [--as-of D] [--object] [--doc D] [--clean-only] [--weak] [--json]
//! tks query TEXT --db DB --corpus DIR [--predicate P] [--doc D] [--limit 50] [--clean-only] [--weak] [--json]
//! tks retrieve ask --db DB --corpus DIR (--subject S | --object X) --predicate P [--as-of D] [--clean-only] [--weak]   (python -m tks.ask)
//! tks retrieve documents|commitments|search|reindex ...          (same flags as `tks documents` etc.)
//! tks retrieve describe --db DB --corpus DIR --subject S [--predicate P] [--as-of D] [--json]
//! tks retrieve serve --db DB --corpus DIR                        (JSON lines on stdin -> `<id>TAB<json.dumps(result)>` on stdout)
//! ```
//!
//! `--db` / `--corpus` default to `out/$TKS_DB` and `$TKS_CORPUS` (the reference's defaults `tks.db` and `corpus`). Without `--json` the
//! output is the text of the Python CLI; with it, `json.dumps(result, indent=2)`.

use crate::read::{commitments, documents, e, flag, has, int, provenance, search, show};
use serde_json::{Map, Value, json};
use std::io::{BufRead, Write};
use std::path::PathBuf;
use tks_core::SortDyn;
use tks_engine::ask::{AskArgs, answer_with_unconfirmed};
use tks_engine::read::{self, Retriever};
use tks_engine::render::{format_ask, format_result};
use tks_engine::render::{repr, s};
use tks_engine::retrieve::{self, QueryArgs};
use tks_store::SqliteStore;

fn paths(args: &[String]) -> (PathBuf, PathBuf) {
    let db = flag(args, "--db").map_or_else(
        || PathBuf::from("out").join(std::env::var("TKS_DB").unwrap_or_else(|_| "tks.db".into())),
        PathBuf::from,
    );
    let corpus = flag(args, "--corpus").map_or_else(
        || PathBuf::from(std::env::var("TKS_CORPUS").unwrap_or_else(|_| "corpus".into())),
        PathBuf::from,
    );
    (db, corpus)
}

pub(crate) fn provenance_fn(store: &dyn tks_store::Store) -> tks_store::Result<read::Provenance> {
    let m = tks_autopromote::review::provenance_maps(store)?;
    Ok(read::Provenance {
        facts: m.facts,
        records: m.records,
        entities: m.entities,
    })
}

/// The positional arguments of `args` (everything that is not a flag or the value of a value flag).
fn positionals<'a>(args: &'a [String], value_flags: &[&str]) -> Vec<&'a str> {
    let mut out = Vec::new();
    let mut skip = false;
    for a in args {
        if skip {
            skip = false;
        } else if value_flags.contains(&a.as_str()) {
            skip = true;
        } else if !a.starts_with("--") {
            out.push(a.as_str());
        }
    }
    out
}

const VALUE_FLAGS: [&str; 6] = ["--db", "--corpus", "--as-of", "--doc", "--predicate", "--limit"];

fn open_store(db: &std::path::Path) -> Result<SqliteStore, String> {
    SqliteStore::open_read_only(db).map_err(e)
}

fn ask_args_from(subject: &str, predicate: &str, args: &[String], via_object: bool) -> AskArgs {
    let mut a = AskArgs::new(subject, predicate);
    a.as_of = flag(args, "--as-of");
    a.via_object = via_object;
    a.include_unconfirmed = !has(args, "--clean-only");
    a.include_weak = has(args, "--weak");
    a.doc = flag(args, "--doc").map_or(Value::Null, Value::String);
    a.compact = has(args, "--compact");
    a.include_history = has(args, "--history");
    a
}

fn cmd_ask(rt: &Retriever<'_>, args: &[String], legacy: bool) -> Result<(), String> {
    let (subject, predicate, via_object) = if legacy {
        // `python -m tks.ask`: --subject S | --object X (the object's value), --predicate P
        let obj = flag(args, "--object");
        let subj = obj
            .clone()
            .or_else(|| flag(args, "--subject"))
            .ok_or("ask needs --subject or --object")?;
        (
            subj,
            flag(args, "--predicate").ok_or("ask needs --predicate")?,
            obj.is_some(),
        )
    } else {
        let pos = positionals(args, &VALUE_FLAGS);
        if pos.len() < 2 {
            return Err("ask needs SUBJECT PREDICATE".into());
        }
        (pos[0].to_string(), pos[1].to_string(), has(args, "--object"))
    };
    let a = ask_args_from(&subject, &predicate, args, via_object);
    let res = answer_with_unconfirmed(rt, &a).map_err(e)?;
    if has(args, "--json") {
        out!("{}", tks_core::pyjson::dumps_indent(&res, 2));
    } else {
        out!("{}", format_ask(&res));
    }
    Ok(())
}

fn query_args_from(text: &str, args: &[String]) -> Result<(String, QueryArgs), String> {
    let a = QueryArgs {
        predicate: flag(args, "--predicate"),
        include_unconfirmed: !has(args, "--clean-only"),
        include_weak: has(args, "--weak"),
        doc: flag(args, "--doc").map_or(Value::Null, Value::String),
        limit: json!(int(args, "--limit", 50)?),
        include: json!("doc"),
        compact: has(args, "--compact"),
        include_history: has(args, "--history"),
        ..QueryArgs::default()
    };
    Ok((text.to_string(), a))
}

fn cmd_query(rt: &Retriever<'_>, args: &[String]) -> Result<(), String> {
    let pos = positionals(args, &VALUE_FLAGS);
    let text = pos.first().ok_or("query needs TEXT")?;
    let (text, a) = query_args_from(text, args)?;
    let res = retrieve::search(rt, &text, &a).map_err(e)?;
    show(&res, args, format_result);
    Ok(())
}

/// `python -m tks.ask --all`: the golden questions of `<corpus>/questions.json` (`ask.run_all`).
#[allow(clippy::too_many_lines)] // one function in the reference
fn cmd_all(rt: &Retriever<'_>, corpus: &std::path::Path) -> Result<(), String> {
    use tks_engine::ask::{Scope, answer, answer_set, answer_set_forward, answer_via_object};
    let text = std::fs::read_to_string(corpus.join("questions.json"))
        .map_err(|x| format!("questions.json: {}", x.kind()))?;
    let doc: Value = tks_core::json::parse_str(&text).map_err(|x| format!("questions.json: {x}"))?;
    let qs = doc["questions"].as_array().cloned().unwrap_or_default();
    let sc = Scope {
        store: rt.store,
        docs: None,
        ids: None,
    };
    let py = tks_core::pyval::py_repr;
    let strs = |v: &Value| -> Vec<String> {
        v.as_array()
            .map_or_else(Vec::new, |a| a.iter().map(tks_core::pyval::py_str).collect())
    };
    let mut passed = 0;
    for q in &qs {
        let (subject, predicate) = (
            q["subject"].as_str().unwrap_or_default(),
            q["predicate"].as_str().unwrap_or_default(),
        );
        let as_of = q.get("as_of").and_then(Value::as_str);
        let truthy = |k: &str| q.get(k).is_some_and(tks_core::pyval::truthy);
        let label = format!("{:<55}", q["q"].as_str().unwrap_or_default());
        let exp = &q["expect"];
        if truthy("set") {
            let got = if truthy("set_forward") {
                answer_set_forward(sc, subject, predicate, as_of)
            } else {
                answer_set(sc, subject, predicate, as_of)
            }
            .map_err(e)?;
            let mut have: Vec<String> = got["members"].as_array().map_or_else(Vec::new, |m| {
                m.iter().map(|x| tks_core::pyval::py_str(&x["who"])).collect()
            });
            have.sort_dyn();
            have.dedup();
            let mut want = strs(&exp["members"]);
            want.sort_dyn();
            want.dedup();
            let ok = exp["status"] == json!("SET") && have == want;
            let show =
                |v: &[String]| format!("[{}]", v.iter().map(|x| repr(x)).collect::<Vec<_>>().join(", "));
            out!(
                "[{}] {label} -> {} (expected {})",
                if ok { "PASS" } else { "FAIL" },
                show(&have),
                show(&want)
            );
            passed += i32::from(ok);
            continue;
        }
        let got = if truthy("via_object") {
            answer_via_object(sc, subject, predicate, as_of)
        } else {
            answer(sc, subject, predicate, as_of)
        }
        .map_err(e)?;
        let multi = tks_ontology::predicate(predicate)
            .is_some_and(|p| p.cardinality == tks_ontology::Cardinality::Multi);
        if multi {
            let members: Vec<Value> = if got["status"] == json!("SET") {
                got["members"].as_array().cloned().unwrap_or_default()
            } else {
                Vec::new()
            };
            let est = exp["status"].as_str().unwrap_or_default();
            let ok = match est {
                "RESOLVED" => {
                    !members.is_empty()
                        && (exp.get("object").is_none_or(Value::is_null)
                            || members[0]["who"] == exp["object"])
                }
                "ONLY_EVIDENCE" => {
                    matches!(got["status"].as_str(), Some("SET" | "NO_EVIDENCE")) && members.is_empty()
                }
                "DECOMPOSED" => exp["decomposed_members"].as_object().is_none_or(|want| {
                    want.iter().all(|(w, r)| {
                        members
                            .iter()
                            .find(|m| m["who"].as_str() == Some(w.as_str()))
                            .map(|m| m["qualifiers"].get("region").cloned().unwrap_or(Value::Null))
                            .as_ref()
                            == Some(r)
                            || (members.iter().all(|m| m["who"].as_str() != Some(w.as_str())) && r.is_null())
                    })
                }),
                _ => got["status"] == exp["status"],
            };
            passed += i32::from(ok);
            let who: Vec<String> = members
                .iter()
                .map(|m| repr(m["who"].as_str().unwrap_or_default()))
                .collect();
            let shown = match exp
                .get("object")
                .filter(|v| tks_core::pyval::truthy(v))
                .or_else(|| {
                    exp.get("decomposed_members")
                        .filter(|v| tks_core::pyval::truthy(v))
                }) {
                Some(v) => {
                    if v.is_string() {
                        tks_core::pyval::py_str(v)
                    } else {
                        py(v)
                    }
                }
                None => String::new(),
            };
            out!(
                "[{}] {label} -> SET [{}] (expected {est} {shown}; set predicate: judged on the set)",
                if ok { "PASS" } else { "FAIL" },
                who.join(", ")
            );
            continue;
        }
        let ok = got["status"] == exp["status"]
            && (exp.get("object").is_none_or(Value::is_null) || got.get("answer") == exp.get("object"));
        passed += i32::from(ok);
        let detail = if got["status"] == json!("RESOLVED") {
            format!(
                "-> {} (expected {})",
                got.get("answer")
                    .map_or_else(|| "None".to_string(), tks_core::pyval::py_str),
                exp.get("object")
                    .map_or_else(|| "None".to_string(), tks_core::pyval::py_str)
            )
        } else {
            format!("-> {}", s(&got, "status"))
        };
        out!("[{}] {label} {detail}", if ok { "PASS" } else { "FAIL" });
        if !ok && got["status"] == json!("CONTESTED") {
            for sd in got["sides"].as_array().map_or(&[][..], Vec::as_slice) {
                out!(
                    "        side: {} @ {} ({})",
                    s(sd, "object"),
                    s(sd, "valid_from"),
                    s(sd, "source")
                );
            }
        }
    }
    out!("\n{passed}/{} golden questions pass", qs.len());
    Ok(())
}

/// `tks ask|query ...` and `tks retrieve <sub> ...`.
pub fn run(cmd: &str, args: &[String]) -> Result<(), String> {
    let _ = read::set_provenance_fn(provenance_fn);
    // `tks retrieve <sub> ...` -> the sub-command and its own argument list
    let (sub, rest): (&str, &[String]) = if cmd == "retrieve" {
        (
            args.get(1).map_or("", String::as_str),
            args.get(2..).unwrap_or(&[]),
        )
    } else {
        (cmd, args.get(1..).unwrap_or(&[]))
    };
    let (db, corpus) = paths(rest);
    let store = open_store(&db)?;
    let prov = provenance(&store)?;
    let rt = Retriever::new(&store, Some(&corpus), &prov).map_err(e)?;
    match sub {
        "ask" if has(rest, "--all") => cmd_all(&rt, &corpus),
        "ask" => cmd_ask(&rt, rest, cmd == "retrieve"),
        "query" => cmd_query(&rt, rest),
        "documents" => documents(&store, &corpus, rest),
        "search" => search_cmd(&rt, rest),
        "commitments" => commitments_cmd(&rt, rest),
        "describe" => cmd_describe(&rt, rest),
        "serve" => serve(&rt),
        other => Err(format!("unknown retrieval command {other:?}")),
    }
}

/// `tks retrieve describe --fact-id ID | --claim-key KEY | --staged-fact-id ID`: `facts.describe` (docs/INTERFACE.md; no Python reference).
fn cmd_describe(rt: &Retriever<'_>, args: &[String]) -> Result<(), String> {
    let mut a = Map::new();
    for (name, key) in [
        ("--fact-id", "fact_id"),
        ("--claim-key", "claim_key"),
        ("--staged-fact-id", "staged_fact_id"),
    ] {
        if let Some(v) = flag(args, name) {
            a.insert(key.into(), json!(v));
        }
    }
    let res = tks_engine::describe::describe(rt, &Value::Object(a)).map_err(e)?;
    out!("{}", tks_core::pyjson::dumps_indent(&res, 2));
    Ok(())
}

fn search_cmd(rt: &Retriever<'_>, args: &[String]) -> Result<(), String> {
    // `search` takes TEXT at index 1 of its argument list (after the command name)
    let mut a = vec!["search".to_string()];
    a.extend(args.iter().cloned());
    search(rt, &a)
}

fn commitments_cmd(rt: &Retriever<'_>, args: &[String]) -> Result<(), String> {
    commitments(rt, args)
}

// ---------------------------------------------------------------------------------------------------------------------
// serve: JSON lines
// ---------------------------------------------------------------------------------------------------------------------

fn obj_of(v: &Value) -> Map<String, Value> {
    v.as_object().cloned().unwrap_or_default()
}

fn str_arg(a: &Map<String, Value>, k: &str) -> Option<String> {
    a.get(k).and_then(Value::as_str).map(str::to_string)
}

fn bool_arg(a: &Map<String, Value>, k: &str, default: bool) -> bool {
    match a.get(k) {
        Some(Value::Null) | None => default,
        Some(v) => tks_core::pyval::truthy(v),
    }
}

/// One request: `{"op": ..., "args": {...}}` -> the result (or the error) as JSON.
fn handle(
    rt: &Retriever<'_>,
    idx: &mut Option<read::SearchIndex>,
    req: &Value,
) -> Result<Value, tks_core::Error> {
    let op = req.get("op").and_then(Value::as_str).unwrap_or_default();
    let a = obj_of(req.get("args").unwrap_or(&Value::Null));
    match op {
        "ask" => {
            let mut x = AskArgs::new(
                &str_arg(&a, "subject").unwrap_or_default(),
                &str_arg(&a, "predicate").unwrap_or_default(),
            );
            x.as_of = str_arg(&a, "as_of");
            x.via_object = bool_arg(&a, "via_object", false);
            x.include_unconfirmed = bool_arg(&a, "include_unconfirmed", true);
            x.include_weak = bool_arg(&a, "include_weak", false);
            x.doc = a.get("doc").cloned().unwrap_or(Value::Null);
            x.include = a.get("include").cloned().unwrap_or(Value::Null);
            x.compact = bool_arg(&a, "compact", false);
            x.include_history = bool_arg(&a, "include_history", false);
            answer_with_unconfirmed(rt, &x)
        }
        "query" | "retrieve_search" => {
            let default_include = if op == "query" { json!("doc") } else { Value::Null };
            let q = QueryArgs {
                predicate: str_arg(&a, "predicate"),
                include_unconfirmed: bool_arg(&a, "include_unconfirmed", true),
                include_weak: bool_arg(&a, "include_weak", false),
                doc: a.get("doc").cloned().unwrap_or(Value::Null),
                limit: a.get("limit").cloned().unwrap_or(Value::Null),
                with_commitments: bool_arg(&a, "with_commitments", true),
                subject_only: bool_arg(&a, "subject_only", false),
                include: a.get("include").cloned().unwrap_or(default_include),
                compact: bool_arg(&a, "compact", false),
                include_history: bool_arg(&a, "include_history", false),
            };
            retrieve::search(rt, &str_arg(&a, "text").unwrap_or_default(), &q)
        }
        "search" => {
            let mut kw = a.clone();
            let text = kw
                .shift_remove("text")
                .and_then(|v| v.as_str().map(str::to_string))
                .unwrap_or_default();
            if idx.is_none() {
                *idx = Some(read::build_index(rt)?);
            }
            let ix = idx
                .as_ref()
                .ok_or_else(|| tks_core::Error::new(tks_core::ErrorCode::Internal, "no index"))?;
            read::search_in(rt, ix, &text, &Value::Object(kw))
        }
        "documents" => read::documents_list(&rt.catalog, &Value::Object(a)),
        "commitments" => {
            let needs = a
                .get("text")
                .is_some_and(|t| t.as_str().is_some_and(|x| !x.is_empty()));
            if needs && idx.is_none() {
                *idx = Some(read::build_index(rt)?);
            }
            read::commitments_query_in(rt, idx.as_ref(), &Value::Object(a))
        }
        "describe" => tks_engine::describe::describe(rt, &Value::Object(a)),
        "reindex" => read::reindex(rt),
        other => Err(tks_core::Error::new(
            tks_core::ErrorCode::InvalidRequest,
            format!("unknown op {other}"),
        )),
    }
}

fn error_json(err: &tks_core::Error) -> Value {
    json!({"error": {"code": err.code.as_str(), "message": err.message}})
}

/// `tks retrieve serve`: read JSON lines `{"id": n, "op": ..., "args": {...}}`, write `<id>TAB<json.dumps(result)>` (an error is
/// `{"error": {"code", "message"}}`). The retriever and the search index are built once.
fn serve(rt: &Retriever<'_>) -> Result<(), String> {
    let stdin = std::io::stdin();
    let stdout = std::io::stdout();
    let mut out = std::io::BufWriter::new(stdout.lock());
    let mut idx: Option<read::SearchIndex> = None;
    for line in stdin.lock().lines() {
        let line = line.map_err(|x| x.to_string())?;
        if line.trim().is_empty() {
            continue;
        }
        let req: Value = tks_core::json::parse_str(&line).map_err(|x| format!("bad request line: {x}"))?;
        let id = req.get("id").map_or_else(String::new, Value::to_string);
        let res = handle(rt, &mut idx, &req).unwrap_or_else(|err| error_json(&err));
        writeln!(out, "{id}\t{}", tks_core::pyjson::dumps(&res)).map_err(|x| x.to_string())?;
        out.flush().map_err(|x| x.to_string())?;
    }
    Ok(())
}
