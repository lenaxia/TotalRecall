//! `tks documents | search | commitments | reindex`: the read side (`python3 -m tks.api_cli documents|search|commitments|reindex`)
//! over the Rust libraries. Nothing is written: the database is opened read-only.
//!
//! ```text
//! tks documents   --db DB --corpus DIR [--title W] [--from D] [--to D] [--kind K] [--source-type S] [--possible-hr|--no-possible-hr]
//!                 [--with-rows] [--limit 50] [--offset 0] [--json]
//! tks search TEXT --db DB --corpus DIR [--kind K]... [--since D] [--until D] [--doc D] [--owner O] [--stated-by W] [--status S]...
//!                 [--unconfirmed|--confirmed] [--possible-hr|--no-possible-hr] [--predicate P] [--match auto|all|any] [--limit 20] [--offset 0] [--detail] [--weak] [--json]
//! tks commitments --db DB --corpus DIR [--text W] [--kind K]... [--status S]... [--owner O] [--stated-by W] [--subject S]
//!                 [--unresolved-owner|--resolved-owner] [--has-owner] [--due-after D] [--due-before D] [--has-due] [--overdue]
//!                 [--as-of D] [--since D] [--until D] [--doc D] [--clean-only] [--weak] [--order observed|due|relevance]
//!                 [--group-by doc|owner|entity] [--with-rows] [--limit 50] [--offset 0] [--json]
//! tks reindex     --db DB --corpus DIR
//! ```
//!
//! `--corpus DIR` holds `manifest.json` and `docs/` (and the registry log the provenance of automatic decisions is read from the
//! database, not from it). Without `--json` the output is the text of `api_cli`; with it, the JSON result (indent 2).

use serde_json::{Map, Value, json};
use tks_engine::read::{self, DocCatalog, Provenance, Retriever};
use tks_engine::render::{format_commitments, format_documents, format_search};
use tks_store::SqliteStore;

pub(crate) fn flag(args: &[String], name: &str) -> Option<String> {
    args.iter()
        .position(|a| a == name)
        .and_then(|i| args.get(i + 1))
        .cloned()
}

pub(crate) fn flags(args: &[String], name: &str) -> Vec<String> {
    args.iter()
        .enumerate()
        .filter(|(_, a)| *a == name)
        .filter_map(|(i, _)| args.get(i + 1).cloned())
        .collect()
}

pub(crate) fn has(args: &[String], name: &str) -> bool {
    args.iter().any(|a| a == name)
}

pub(crate) fn e(err: impl std::fmt::Display) -> String {
    err.to_string()
}

pub(crate) fn int(args: &[String], name: &str, default: u64) -> Result<u64, String> {
    match flag(args, name) {
        None => Ok(default),
        Some(v) => v.parse().map_err(|_| format!("{name}: not a number: {v}")),
    }
}

pub(crate) fn put(m: &mut Map<String, Value>, k: &str, v: Option<Value>) {
    if let Some(v) = v {
        m.insert(k.to_string(), v);
    }
}

pub(crate) fn list_or_none(v: &[String]) -> Option<Value> {
    if v.is_empty() { None } else { Some(json!(v)) }
}

pub(crate) fn show(res: &Value, args: &[String], text: fn(&Value) -> String) {
    if has(args, "--json") {
        out!("{}", tks_core::pyjson::dumps_indent(res, 2));
    } else {
        out!("{}", text(res));
    }
}

pub(crate) fn documents(
    store: &SqliteStore,
    corpus: &std::path::Path,
    args: &[String],
) -> Result<(), String> {
    let cat = DocCatalog::new(store, Some(corpus)).map_err(e)?;
    let mut a = Map::new();
    put(&mut a, "title", flag(args, "--title").map(Value::from));
    put(&mut a, "date_from", flag(args, "--from").map(Value::from));
    put(&mut a, "date_to", flag(args, "--to").map(Value::from));
    put(&mut a, "kind", flag(args, "--kind").map(Value::from));
    put(
        &mut a,
        "source_type",
        flag(args, "--source-type").map(Value::from),
    );
    if has(args, "--possible-hr") {
        a.insert("possible_hr".into(), json!(true));
    } else if has(args, "--no-possible-hr") {
        a.insert("possible_hr".into(), json!(false));
    }
    if has(args, "--with-rows") {
        a.insert("with_rows".into(), json!(true));
    }
    a.insert("limit".into(), json!(int(args, "--limit", 50)?));
    a.insert("offset".into(), json!(int(args, "--offset", 0)?));
    let res = read::documents_list(&cat, &Value::Object(a)).map_err(e)?;
    show(&res, args, format_documents);
    Ok(())
}

pub(crate) fn search(rt: &Retriever<'_>, args: &[String]) -> Result<(), String> {
    let text = args
        .get(1)
        .filter(|t| !t.starts_with("--"))
        .ok_or("search needs TEXT")?;
    let mut a = Map::new();
    put(&mut a, "kind", list_or_none(&flags(args, "--kind")));
    put(&mut a, "since", flag(args, "--since").map(Value::from));
    put(&mut a, "until", flag(args, "--until").map(Value::from));
    put(&mut a, "doc", flag(args, "--doc").map(Value::from));
    put(&mut a, "owner", flag(args, "--owner").map(Value::from));
    put(&mut a, "stated_by", flag(args, "--stated-by").map(Value::from));
    put(&mut a, "status", list_or_none(&flags(args, "--status")));
    put(&mut a, "predicate", flag(args, "--predicate").map(Value::from));
    if has(args, "--possible-hr") {
        a.insert("possible_hr".into(), json!(true));
    } else if has(args, "--no-possible-hr") {
        a.insert("possible_hr".into(), json!(false));
    }
    if has(args, "--unconfirmed") {
        a.insert("unconfirmed".into(), json!(true));
    } else if has(args, "--confirmed") {
        a.insert("unconfirmed".into(), json!(false));
    }
    a.insert(
        "match".into(),
        json!(flag(args, "--match").unwrap_or_else(|| "auto".into())),
    );
    a.insert("limit".into(), json!(int(args, "--limit", 20)?));
    a.insert("offset".into(), json!(int(args, "--offset", 0)?));
    a.insert("detail".into(), json!(has(args, "--detail")));
    a.insert("include_weak".into(), json!(has(args, "--weak")));
    if has(args, "--compact") {
        a.insert("compact".into(), json!(true));
    }
    if has(args, "--history") {
        a.insert("include_history".into(), json!(true));
    }
    let res = read::search(rt, text, &Value::Object(a)).map_err(e)?;
    show(&res, args, format_search);
    Ok(())
}

pub(crate) fn commitments(rt: &Retriever<'_>, args: &[String]) -> Result<(), String> {
    let mut a = Map::new();
    put(&mut a, "text", flag(args, "--text").map(Value::from));
    put(&mut a, "kind", list_or_none(&flags(args, "--kind")));
    put(&mut a, "status", list_or_none(&flags(args, "--status")));
    for (name, key) in [
        ("--owner", "owner"),
        ("--stated-by", "stated_by"),
        ("--subject", "subject"),
        ("--due-after", "due_after"),
        ("--due-before", "due_before"),
        ("--as-of", "as_of"),
        ("--since", "since"),
        ("--until", "until"),
        ("--doc", "doc"),
        ("--order", "order"),
        ("--group-by", "group_by"),
    ] {
        put(&mut a, key, flag(args, name).map(Value::from));
    }
    if has(args, "--unresolved-owner") {
        a.insert("unresolved_owner".into(), json!(true));
    } else if has(args, "--resolved-owner") {
        a.insert("unresolved_owner".into(), json!(false));
    }
    for (name, key) in [
        ("--has-owner", "has_owner"),
        ("--has-due", "has_due"),
        ("--with-rows", "with_rows"),
    ] {
        if has(args, name) {
            a.insert(key.into(), json!(true));
        }
    }
    if has(args, "--compact") {
        a.insert("compact".into(), json!(true));
    }
    if has(args, "--history") {
        a.insert("include_history".into(), json!(true));
    }
    a.insert("overdue".into(), json!(has(args, "--overdue")));
    a.insert("include_unconfirmed".into(), json!(!has(args, "--clean-only")));
    a.insert("include_weak".into(), json!(has(args, "--weak")));
    a.insert("limit".into(), json!(int(args, "--limit", 50)?));
    a.insert("offset".into(), json!(int(args, "--offset", 0)?));
    let res = read::commitments_query(rt, &Value::Object(a)).map_err(e)?;
    show(&res, args, format_commitments);
    Ok(())
}

pub(crate) fn provenance(store: &SqliteStore) -> Result<Provenance, String> {
    let m = tks_autopromote::review::provenance_maps(store).map_err(e)?;
    Ok(Provenance {
        facts: m.facts,
        records: m.records,
        entities: m.entities,
    })
}
