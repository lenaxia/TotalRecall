#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::too_many_lines,
    clippy::needless_pass_by_value
)] // a test fails by panicking; variant tables

//! D29 (WP18): what the MCP catalogues say about their tools matches what the tools do.
//!
//! * `class_every_listed_tool_states_all_four_hints`: every tool of every catalogue states `readOnlyHint`, `destructiveHint`,
//!   `idempotentHint` and `openWorldHint` as booleans, false ones included (an absent hint takes the MCP default: a write reads as
//!   destructive, every tool as open-world), exactly as `spec/mcp-tools.json` states them for its operation, and a tool listed in
//!   several catalogues states the same hints in each.
//! * `class_enum_parameter_texts_list_every_value`: a parameter description that lists values (`a | b | c`) lists every value its
//!   schema's `enum` allows.
//! * `class_order_words_match_the_listing_order`: "newest first" / "newest last" in a tool text is the order the operation lists in.
//! * (`class_unknown_catalogue_message_lists_every_catalogue` is in `tks-cli/tests/class_mcp_catalogue_name.rs`: it runs `tks mcp`.)
//! * `class_crate_texts_name_every_catalogue`: the crate doc and the Cargo description name every catalogue and no stale tool count.
//!
//! Each checker also runs on invented listings: variants that must be caught and near misses that must pass.

use serde_json::{Map, Value, json};
use std::collections::BTreeMap;
use tks_mcp::{CATALOGUES, Catalogue, DAILY_TOOLS, OWNER_TOOLS};

/// The 4 MCP tool hints (`tks_mcp::HINTS`, written out so that this test also builds against a tree without it).
const HINTS: [&str; 4] = [
    "readOnlyHint",
    "destructiveHint",
    "idempotentHint",
    "openWorldHint",
];

/// `operation -> annotations` of `spec/mcp-tools.json` (read from the repository, not from the crate's compiled copy).
fn spec_hints() -> BTreeMap<String, Value> {
    let p = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../spec/mcp-tools.json");
    let doc: Value = serde_json::from_str(&std::fs::read_to_string(p).unwrap()).unwrap();
    doc["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| {
            (
                t["operation"].as_str().unwrap().to_string(),
                t["annotations"].clone(),
            )
        })
        .collect()
}

/// What is wrong with one listing's `annotations` (empty: nothing). `spec` is the spec entry of the tool's operation, if any.
fn hint_findings(listing: &Value, spec: Option<&Value>, mutating: Option<bool>) -> Vec<String> {
    let name = listing["name"].as_str().unwrap_or("?");
    let Some(a) = listing.get("annotations").and_then(Value::as_object) else {
        return vec![format!("{name}: no annotations object")];
    };
    let mut out = Vec::new();
    for k in a.keys() {
        if !HINTS.contains(&k.as_str()) {
            out.push(format!("{name}: unknown hint {k}"));
        }
    }
    for k in HINTS {
        match a.get(k) {
            None => out.push(format!("{name}: {k} missing")),
            Some(v) if !v.is_boolean() => out.push(format!("{name}: {k} is {v}, not a boolean")),
            Some(v) => {
                if let Some(want) = spec.and_then(|s| s.get(k))
                    && want != v
                {
                    out.push(format!("{name}: {k} {v}, the spec states {want}"));
                }
            }
        }
    }
    let b = |k: &str| a.get(k).and_then(Value::as_bool);
    if b("readOnlyHint") == Some(true) && b("destructiveHint") == Some(true) {
        out.push(format!("{name}: read-only and destructive"));
    }
    if let (Some(m), Some(ro)) = (mutating, b("readOnlyHint"))
        && m == ro
    {
        out.push(format!(
            "{name}: readOnlyHint {ro} on an operation that mutating={m}"
        ));
    }
    out
}

fn mutating(op: &str) -> Option<bool> {
    if op == "facts.recall" {
        return Some(false);
    }
    tks_l1::OPS.iter().find(|o| o.name == op).map(|o| o.mutating)
}

#[test]
fn class_every_listed_tool_states_all_four_hints() {
    let spec = spec_hints();
    let mut findings = Vec::new();
    // a tool name that calls the same operation in several catalogues states the same hints in each
    let mut by_name: BTreeMap<(String, &str), (String, Value)> = BTreeMap::new();
    let mut counted = 0;
    for which in CATALOGUES {
        let cat = Catalogue::get(which).unwrap();
        assert!(!cat.tools.is_empty(), "{which}");
        for t in &cat.tools {
            counted += 1;
            findings.extend(
                hint_findings(&t.listing, spec.get(t.operation), mutating(t.operation))
                    .into_iter()
                    .map(|f| format!("{which} {f}")),
            );
            let a = t.listing.get("annotations").cloned().unwrap_or(Value::Null);
            let key = (t.name.clone(), t.operation);
            if let Some((w0, a0)) = by_name.get(&key)
                && *a0 != a
            {
                findings.push(format!("{}: {a} in {which}, {a0} in {w0}", t.name));
            }
            by_name.entry(key).or_insert((which.to_string(), a));
        }
    }
    // the profiles are cuts of full: same tools, same hints
    let full = Catalogue::get("full").unwrap();
    for (which, names) in [("daily", &DAILY_TOOLS[..]), ("owner", &OWNER_TOOLS[..])] {
        let c = Catalogue::get(which).unwrap();
        for n in names {
            assert_eq!(
                c.tool(n).map(|t| &t.listing["annotations"]),
                full.tool(n).map(|t| &t.listing["annotations"]),
                "{which} {n}"
            );
        }
    }
    assert!(counted > 150, "{counted} tools checked");
    assert!(
        findings.is_empty(),
        "{} finding(s):\n{}",
        findings.len(),
        findings.join("\n")
    );
    hint_variants_are_caught();
    hint_near_misses_pass();
}

fn listing(name: &str, a: Value) -> Value {
    let mut m = Map::new();
    m.insert("name".into(), json!(name));
    m.insert("description".into(), json!("an invented tool"));
    if !a.is_null() {
        m.insert("annotations".into(), a);
    }
    Value::Object(m)
}

fn all4([ro, de, id, ow]: [bool; 4]) -> Value {
    json!({"readOnlyHint": ro, "destructiveHint": de, "idempotentHint": id, "openWorldHint": ow})
}

fn hint_variants_are_caught() {
    let write_spec = all4([false, false, true, false]);
    let read_spec = all4([true, false, true, false]);
    let cases: Vec<(&str, Value, Option<&Value>, Option<bool>)> = vec![
        // the old daily shape: only the true hints kept
        (
            "tks_kestrel_put",
            json!({"idempotentHint": true}),
            Some(&write_spec),
            Some(true),
        ),
        (
            "tks_kestrel_read",
            json!({"readOnlyHint": true, "idempotentHint": true}),
            Some(&read_spec),
            Some(false),
        ),
        // the old tks_poc_* shape: readOnlyHint alone
        ("tks_poc_marten", json!({"readOnlyHint": false}), None, Some(true)),
        // no annotations at all (the old legacy shape)
        ("tks_heron", Value::Null, Some(&read_spec), Some(false)),
        // a hint that is not a boolean
        (
            "tks_osprey",
            json!({"readOnlyHint": "true", "destructiveHint": false, "idempotentHint": true, "openWorldHint": false}),
            None,
            None,
        ),
        // a value the spec does not state
        (
            "tks_plover",
            all4([false, true, true, false]),
            Some(&write_spec),
            Some(true),
        ),
        (
            "tks_plover_open",
            all4([true, false, true, true]),
            Some(&read_spec),
            Some(false),
        ),
        // a key that is not a hint
        (
            "tks_tern",
            json!({"readOnlyHint": true, "destructiveHint": false, "idempotentHint": true, "openWorldHint": false, "title": "x"}),
            None,
            None,
        ),
        // read-only and destructive at once
        ("tks_wren", all4([true, true, true, false]), None, None),
        // a write advertised as read-only
        (
            "tks_finch_write",
            all4([true, false, true, false]),
            None,
            Some(true),
        ),
    ];
    for (name, a, spec, m) in cases {
        assert!(
            !hint_findings(&listing(name, a.clone()), spec, m).is_empty(),
            "{name} {a} not caught"
        );
    }
}

fn hint_near_misses_pass() {
    let write_spec = all4([false, false, true, false]);
    let destructive_spec = all4([false, true, true, false]);
    let cases: Vec<(&str, Value, Option<&Value>, Option<bool>)> = vec![
        (
            "tks_kestrel_put",
            all4([false, false, true, false]),
            Some(&write_spec),
            Some(true),
        ),
        (
            "tks_kestrel_drop",
            all4([false, true, true, false]),
            Some(&destructive_spec),
            Some(true),
        ),
        (
            "tks_kestrel_read",
            all4([true, false, true, false]),
            None,
            Some(false),
        ),
        // key order does not matter
        (
            "tks_heron",
            json!({"openWorldHint": false, "idempotentHint": true, "destructiveHint": false, "readOnlyHint": true}),
            None,
            Some(false),
        ),
        (
            "tks_poc_marten",
            all4([false, false, true, false]),
            None,
            Some(true),
        ),
        ("tks_unknown_op", all4([true, false, false, false]), None, None),
    ];
    for (name, a, spec, m) in cases {
        let f = hint_findings(&listing(name, a.clone()), spec, m);
        assert!(f.is_empty(), "{name} {a}: {f:?}");
    }
}

/// Parameters whose description lists values (`a | b | c`) but leaves out a value of the schema's `enum`.
fn enum_findings(tool: &Value) -> Vec<String> {
    let mut out = Vec::new();
    let name = tool["name"].as_str().unwrap_or("?");
    for (k, p) in tool["inputSchema"]["properties"]
        .as_object()
        .into_iter()
        .flatten()
    {
        let (Some(d), Some(en)) = (
            p.get("description").and_then(Value::as_str),
            p.get("enum").and_then(Value::as_array),
        ) else {
            continue;
        };
        if !d.contains(" | ") {
            continue;
        }
        let words: Vec<&str> = d
            .split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
            .filter(|w| !w.is_empty())
            .collect();
        for v in en.iter().filter_map(Value::as_str) {
            if !words.contains(&v) {
                out.push(format!("{name}.{k}: the description leaves out {v:?}"));
            }
        }
    }
    out
}

#[test]
fn class_enum_parameter_texts_list_every_value() {
    let mut findings = Vec::new();
    let mut listed = 0;
    for which in CATALOGUES {
        for t in Catalogue::get(which).unwrap().listing() {
            listed += t["inputSchema"]["properties"]
                .as_object()
                .into_iter()
                .flatten()
                .filter(|(_, p)| {
                    p.get("enum").is_some() && p["description"].as_str().is_some_and(|d| d.contains(" | "))
                })
                .count();
            findings.extend(enum_findings(&t).into_iter().map(|f| format!("{which} {f}")));
        }
    }
    assert!(listed > 0, "no enum parameter lists its values");
    assert!(findings.is_empty(), "{}", findings.join("\n"));
    let tool = |d: &str, en: Value| json!({"name": "tks_invented", "inputSchema": {"type": "object", "properties": {"mode": {"type": "string", "description": d, "enum": en}}}});
    // variants: a value left out at the start, the middle, the end, of a two-value list, and one only a prefix of a listed value
    for (d, en) in [
        ("beta | gamma", json!(["alpha", "beta", "gamma"])),
        ("alpha | gamma", json!(["alpha", "beta", "gamma"])),
        ("alpha | beta", json!(["alpha", "beta", "gamma"])),
        ("north | south (the default)", json!(["north", "south", "east"])),
        ("left | right", json!(["left", "middle"])),
        ("alphabet | beta", json!(["alpha", "beta"])),
    ] {
        assert!(!enum_findings(&tool(d, en.clone())).is_empty(), "{d} {en}");
    }
    // near misses: every value listed (any order, with notes), a description that lists nothing, a schema with no enum
    for (d, en) in [
        ("gamma | alpha | beta", json!(["alpha", "beta", "gamma"])),
        (
            "alpha (first) | beta; gamma (the rest)",
            json!(["alpha", "beta", "gamma"]),
        ),
        ("which mode to use", json!(["alpha", "beta"])),
        ("left | right", Value::Null),
        ("up_one | down_two", json!(["up_one", "down_two"])),
        ("x | y", json!(["x", "y"])),
    ] {
        let mut t = tool(d, en.clone());
        if en.is_null() {
            t["inputSchema"]["properties"]["mode"]
                .as_object_mut()
                .unwrap()
                .remove("enum");
        }
        assert!(enum_findings(&t).is_empty(), "{d} {en}");
    }
}

/// The order a text states: `Some(true)` newest first, `Some(false)` newest last / oldest first, `None` none stated.
fn stated_order(d: &str) -> Option<bool> {
    let d = d.to_lowercase();
    let first = d.contains("newest first") || d.contains("oldest last");
    let last = d.contains("newest last") || d.contains("oldest first");
    match (first, last) {
        (true, false) => Some(true),
        (false, true) => Some(false),
        _ => None,
    }
}

/// `Some(true)` when the line numbers decrease (newest first), `Some(false)` when they increase, `None` with fewer than 2.
fn observed_order(lines: &[u64]) -> Option<bool> {
    if lines.len() < 2 {
        return None;
    }
    if lines.windows(2).all(|w| w[0] > w[1]) {
        Some(true)
    } else if lines.windows(2).all(|w| w[0] < w[1]) {
        Some(false)
    } else {
        None
    }
}

fn events(n: usize, statuses: &[&str]) -> Vec<tks_registry::Event> {
    (1..=n)
        .map(|i| {
            let st = statuses[i % statuses.len()];
            let ev: Map<String, Value> = json!({"status": st, "surface": format!("Corvid {i}"), "entity_id": format!("corvid-{i}"),
                                                "decided_at": format!("2030-0{}-1{}T00:00:00Z", 1 + i % 9, i % 10)})
            .as_object()
            .unwrap()
            .clone();
            tks_registry::Event {
                lineno: i,
                raw: Value::Object(ev.clone()).to_string(),
                ev,
                event_id: format!("ev-{i:04}"),
            }
        })
        .collect()
}

#[test]
fn class_order_words_match_the_listing_order() {
    // the operation's order, over several logs (sizes, status mixes, a status filter, paging)
    let mut seen = Vec::new();
    for (n, sts, filter, off) in [
        (3, &["alias"][..], None, 0),
        (7, &["alias", "new_entity"][..], None, 0),
        (12, &["alias", "new_entity", "split"][..], Some("alias"), 0),
        (9, &["junk", "alias"][..], None, 2),
        (
            25,
            &["retype", "alias", "new_entity", "split"][..],
            Some("new_entity"),
            1,
        ),
        (40, &["alias"][..], None, 10),
    ] {
        let r = tks_registry::events::listing(&events(n, sts), filter, None, false, 50, off);
        let lines: Vec<u64> = r["events"]
            .as_array()
            .unwrap()
            .iter()
            .map(|e| e["line"].as_u64().unwrap())
            .collect();
        seen.push(observed_order(&lines).unwrap_or_else(|| panic!("{n} {filter:?}: {lines:?}")));
    }
    assert!(
        seen.iter().all(|x| *x),
        "registry.events lists newest first: {seen:?}"
    );
    // every tool of registry.events says so
    let mut checked = 0;
    for which in CATALOGUES {
        for t in &Catalogue::get(which).unwrap().tools {
            if t.operation != "registry.events" {
                continue;
            }
            let d = t.listing["description"].as_str().unwrap_or_default();
            if let Some(o) = stated_order(d) {
                checked += 1;
                assert_eq!(o, seen[0], "{which} {}: {d}", t.name);
            }
        }
    }
    assert!(
        checked >= 2,
        "the daily-family tks_events states its order ({checked})"
    );
    // the checkers on invented texts and orders
    for (d, want) in [
        ("The nests, newest first, with ids.", Some(true)),
        ("The nests (oldest last).", Some(true)),
        ("The nests, Newest Last, with ids.", Some(false)),
        ("The nests, oldest first.", Some(false)),
        ("The nests with their ids.", None),
        ("newest first or newest last", None),
    ] {
        assert_eq!(stated_order(d), want, "{d}");
    }
    for (l, want) in [
        (&[9u64, 4, 1][..], Some(true)),
        (&[1, 4, 9][..], Some(false)),
        (&[4, 9, 1][..], None),
        (&[5][..], None),
        (&[30, 29][..], Some(true)),
        (&[2, 2][..], None),
    ] {
        assert_eq!(observed_order(l), want, "{l:?}");
    }
}

/// The catalogue names a text leaves out, and the daily tool counts it states that are not the real ones.
fn crate_text_findings(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let words: Vec<&str> = text
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect();
    for c in CATALOGUES {
        if !words.contains(&c) {
            out.push(format!("does not name {c}"));
        }
    }
    let daily = DAILY_TOOLS.len();
    for (i, _) in text.match_indices("`daily`") {
        let tail: String = text[i..].chars().take(80).collect();
        let n: Option<usize> = tail
            .split(|c: char| !c.is_ascii_digit())
            .find(|w| !w.is_empty())
            .and_then(|w| w.parse().ok());
        if let Some(n) = n
            && n != daily
        {
            out.push(format!("says daily has {n} tools ({tail})"));
        }
    }
    out
}

#[test]
fn class_crate_texts_name_every_catalogue() {
    let lib = include_str!("../src/lib.rs");
    let doc: String = lib
        .lines()
        .take_while(|l| l.starts_with("//!"))
        .collect::<Vec<_>>()
        .join("\n");
    let toml = include_str!("../Cargo.toml");
    let desc = toml
        .lines()
        .find(|l| l.starts_with("description"))
        .unwrap_or_default();
    for (what, text) in [("lib.rs doc", doc.as_str()), ("Cargo description", desc)] {
        let f = crate_text_findings(text);
        assert!(f.is_empty(), "{what}: {f:?}");
    }
    // variants: a catalogue left out (3 places), a stale daily count
    for t in [
        "`daily`, `spec`, `legacy`, `all`",
        "the daily, spec, legacy and all catalogues",
        "`daily` (8 tools), `owner`, `full`, `spec`, `all`",
        "`daily` (the default, 21 task-shaped tools), `owner`, `full`, `spec`, `legacy`, `all`",
        "`owner`, `full`, `spec`, `legacy`, `all`",
        "`daily` (22 tools), `owner`, `full`, `spec`, `legacy`, `all`",
    ] {
        assert!(!crate_text_findings(t).is_empty(), "{t}");
    }
    // near misses
    for t in [
        "`daily` (the default: the 8 answerer tools), `owner`, `full`, `spec`, `legacy`, `all`",
        "the daily, owner, full, spec, legacy and all catalogues",
        "`daily`, `owner`, `full`, `spec`, `legacy`, `all`",
    ] {
        let f = crate_text_findings(t);
        assert!(f.is_empty(), "{t}: {f:?}");
    }
}
