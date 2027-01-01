#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)] // a test fails by panicking

//! The MCP server against the reference's bytes (`tests/data`, written by `rust/tools/gen_mcp_golden.py` from `tks/mcp_server.py`).

use serde_json::{Value, json};
use std::sync::{Arc, Mutex};
use tks_mcp::{McpServer, Session};
use tks_sdk::{Api, TksError};

/// A backend that records what it was asked and answers a canned result.
#[derive(Default)]
struct Fake {
    calls: Mutex<Vec<(String, Value)>>,
}

impl Api for Fake {
    fn call(&self, op: &str, req: &Value) -> Result<Value, TksError> {
        self.calls.lock().unwrap().push((op.to_string(), req.clone()));
        match op {
            "workspace.stats" => {
                Ok(json!({"facts": 2, "staged": 0, "entities": 3, "pending": 1, "contested": 0}))
            }
            "poc.ingest_doc" => Ok(json!({"doc_id": "d1", "prompt": "héllo wörld", "pending": []})),
            "documents.put" => Ok(json!({"document": {"doc_id": "d", "title": "é"}, "created": true})),
            "facts.search" => Ok(
                json!({"total": 1, "rows": [{"kind": "commitment", "id": "c1", "doc_id": "d1", "doc_date": "2026-01-02",
                "doc_title": "T", "text": "Bo will rotate the ledger keys", "status": "open", "record_kind": "action", "flags": []}]}),
            ),
            _ => Err(TksError::new(tks_core::ErrorCode::NotFound, "nothing here")),
        }
    }
}

fn data(name: &str) -> String {
    std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/data")
            .join(name),
    )
    .unwrap()
}

/// SB-1: the Rust catalogue of a reference catalogue name (the reference's `daily` is Rust's `full` profile).
fn rust_catalogue(reference: &str) -> &str {
    if reference == "daily" { "full" } else { reference }
}

fn server(which: &str) -> (Arc<Fake>, McpServer) {
    let fake = Arc::new(Fake::default());
    let s = McpServer::new(fake.clone(), which).unwrap();
    (fake, s)
}

/// The reference's `tools/list` with MCP-1 applied: each tool's top-level combinator folded into its schema and its rule appended to
/// the description ([`tks_mcp::advertised`]).
fn reference_listing(which: &str) -> Value {
    let mut want: Value = serde_json::from_str(&data(&format!("tools-list-{which}.json"))).unwrap();
    for t in want["result"]["tools"].as_array_mut().unwrap() {
        let (adv, rule) = tks_mcp::advertised(&t["inputSchema"]);
        t["inputSchema"] = adv;
        if let Some(r) = rule {
            t["description"] = json!(format!("{} {r}", t["description"].as_str().unwrap()));
        }
    }
    want
}

/// D25: put the reference's strict `ActorRef` back into every tool of `got` whose `actor` is the dispatcher's (the id alone, or
/// `{id, kind?, on_behalf_of?}`); how many tools had one.
fn actor_refs_back(got: &mut Value, want: &Value) -> usize {
    let mut n = 0;
    for (g, w) in got["result"]["tools"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .zip(want["result"]["tools"].as_array().unwrap())
    {
        if let (Some(g), Some(w)) = (
            g.pointer_mut("/inputSchema/$defs/ActorRef"),
            w.pointer("/inputSchema/$defs/ActorRef"),
        ) {
            assert_eq!(g["type"], json!(["string", "object"]));
            assert_eq!(g["required"], json!(["id"]));
            *g = w.clone();
            n += 1;
        }
    }
    n
}

/// D29 (WP18): every tool states all 4 hints (the reference kept only the true ones in `daily`, `readOnlyHint` alone on `tks_poc_*` and
/// none on the legacy tools), `tks_events` says "newest first" (the order it lists in) and `tks_review_next`'s `kind` names every kind.
/// Put the reference's annotations and those two texts back; how many tools had their hints put back.
fn d29_back(got: &mut Value, want: &Value) -> usize {
    let mut n = 0;
    for (g, w) in got["result"]["tools"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .zip(want["result"]["tools"].as_array().unwrap())
    {
        let a = g.as_object_mut().unwrap().shift_remove("annotations").unwrap();
        assert_eq!(a.as_object().unwrap().len(), 4, "{a}");
        if let Some(wa) = w.get("annotations") {
            g["annotations"] = wa.clone();
        }
        n += 1;
        if g["name"] == "tks_events" {
            let d = g["description"]
                .as_str()
                .unwrap()
                .replace("newest first", "newest last");
            g["description"] = json!(d);
        }
        if g["name"] == "tks_review_next" {
            let k = &mut g["inputSchema"]["properties"]["kind"]["description"];
            assert!(k.as_str().unwrap().contains("commitment"), "{k}");
            *k = w["inputSchema"]["properties"]["kind"]["description"].clone();
        }
    }
    n
}

#[test]
#[allow(clippy::items_after_statements)]
fn tools_list_is_the_reference_for_every_catalogue_but_mcp1() {
    for which in tks_mcp::CATALOGUES {
        // SB-1: the reference's `daily` is Rust's `full` profile; `daily` and `owner` have no reference (rust_profiles_* below)
        let reference = match which {
            "full" => "daily",
            "daily" | "owner" => continue,
            w => w,
        };
        let (_f, s) = server(which);
        let mut out = Vec::new();
        s.serve(
            r#"{"jsonrpc": "2.0", "id": 1, "method": "tools/list"}"#.as_bytes(),
            &mut out,
        )
        .unwrap();
        let mut got: Value = serde_json::from_slice(&out).unwrap();
        let want = reference_listing(reference);
        if reference == "daily" {
            // RC-3: tks_recall first; RC-1 / RC-4: tks_search lean by default (`full`) with the answering guidance
            let tools = got["result"]["tools"].as_array_mut().unwrap();
            assert_eq!(tools[0]["name"], json!("tks_recall"));
            tools.remove(0);
            let i = tools.iter().position(|t| t["name"] == "tks_search").unwrap();
            let search = &mut tools[i];
            assert_eq!(search["description"], json!(tks_mcp::SEARCH_DESCRIPTION));
            assert_eq!(
                search["inputSchema"]["properties"]["full"]["type"],
                json!("boolean")
            );
            search["inputSchema"]["properties"]
                .as_object_mut()
                .unwrap()
                .shift_remove("full");
            let j = want["result"]["tools"]
                .as_array()
                .unwrap()
                .iter()
                .position(|t| t["name"] == "tks_search")
                .unwrap();
            search["description"] = want["result"]["tools"][j]["description"].clone();
            // RC-4: the include_own default of RAS-3 is described
            let k = tools.iter().position(|t| t["name"] == "tks_my_asks").unwrap();
            let own = &mut tools[k]["inputSchema"]["properties"]["include_own"]["description"];
            assert_eq!(
                *own,
                json!("my own action items too (default true; false = asks of me only)")
            );
            *own = json!("also my own action items");
            flags_description_back(tools, &want);
            // AC-2: the asks that only involve the reader are listed on request
            let props = tools[k]["inputSchema"]["properties"].as_object_mut().unwrap();
            assert!(
                props["include_involved"]["description"]
                    .as_str()
                    .unwrap()
                    .contains("involve me")
            );
            props.shift_remove("include_involved");
            // AC-6: the lapsed short-horizon promises are listed on request
            assert!(
                props["include_lapsed"]["description"]
                    .as_str()
                    .unwrap()
                    .contains("window passed")
            );
            props.shift_remove("include_lapsed");
            // AW-1: the requests the reader waits on are listed on request
            assert!(
                props["include_waiting"]["description"]
                    .as_str()
                    .unwrap()
                    .contains("still open")
            );
            props.shift_remove("include_waiting");
        }
        // AC-2, AC-6: every listing of the commitments.asks request has the new include_involved and include_lapsed keys next to
        // include_own
        fn drop_involved(v: &mut Value, n: &mut usize) {
            match v {
                Value::Object(m) => {
                    if m.contains_key("include_own") && m.shift_remove("include_involved").is_some() {
                        *n += 1;
                        m.shift_remove("include_lapsed");
                        m.shift_remove("include_waiting");
                    }
                    m.values_mut().for_each(|x| drop_involved(x, n));
                }
                Value::Array(a) => a.iter_mut().for_each(|x| drop_involved(x, n)),
                _ => {}
            }
        }
        // D25: a spec tool's `actor` is the dispatcher's; the reference listed the strict ActorRef object
        let actors = actor_refs_back(&mut got, &want);
        assert!(d29_back(&mut got, &want) > 0, "{which}");
        assert!(!matches!(reference, "spec" | "all") || actors > 0, "{which}");
        let mut n = 0;
        drop_involved(&mut got, &mut n);
        assert!(
            reference == "daily" || n > 0 || !serde_json::to_string(&want).unwrap().contains("include_own"),
            "{which}"
        );
        assert_eq!(got, want, "{which}");
    }
    let (_f, s) = server("full");
    assert_eq!(s.catalogue().tools.len(), 22);
    assert!(data("tools-list-daily.json").len() < 25_000);
}

/// HR-0 / D30 (WP15): `possible_hr` is a plain flag, accepted and ignored, so `tks_add_document`'s `flags` description names no
/// content for it; the reference's description is put back before the listings are compared.
fn flags_description_back(tools: &mut [Value], want: &Value) {
    let add = |v: &[Value]| v.iter().position(|t| t["name"] == "tks_add_document").unwrap();
    let mine = add(tools);
    let flags = &mut tools[mine]["inputSchema"]["properties"]["flags"]["description"];
    assert_eq!(
        *flags,
        json!("sensitive, draft or generated; possible_hr is accepted and ignored")
    );
    let theirs = &want["result"]["tools"];
    let at = add(theirs.as_array().unwrap());
    *flags = theirs[at]["inputSchema"]["properties"]["flags"]["description"].clone();
}

/// The `tools/list` answer and the `initialize` instructions of `which`, as the server writes them.
fn listing_and_instructions(which: &str) -> (String, String) {
    let (_f, s) = server(which);
    let mut out = Vec::new();
    s.serve(
        concat!(
            r#"{"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {}}"#,
            "\n",
            r#"{"jsonrpc": "2.0", "id": 2, "method": "tools/list"}"#,
            "\n"
        )
        .as_bytes(),
        &mut out,
    )
    .unwrap();
    let text = String::from_utf8(out).unwrap();
    let lines: Vec<&str> = text.lines().collect();
    let init: Value = serde_json::from_str(lines[0]).unwrap();
    (
        format!("{}\n", lines[1]),
        init["result"]["instructions"].as_str().unwrap().to_string(),
    )
}

/// SB-1: the bytes of the Rust profiles' `tools/list` and instructions are the goldens in tests/data (`tools-list-rs-<profile>.json`,
/// `instructions-rs-<profile>.txt`); `TKS_BLESS=1 cargo test -p tks-mcp rust_profiles` rewrites them, so a change shows as their diff.
#[test]
fn rust_profiles_write_their_golden_bytes() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data");
    for which in ["daily", "owner", "full"] {
        let (list, init) = listing_and_instructions(which);
        let (lp, ip) = (
            dir.join(format!("tools-list-rs-{which}.json")),
            dir.join(format!("instructions-rs-{which}.txt")),
        );
        if std::env::var_os("TKS_BLESS").is_some() {
            std::fs::write(&lp, &list).unwrap();
            std::fs::write(&ip, &init).unwrap();
        }
        assert_eq!(
            list,
            std::fs::read_to_string(&lp).unwrap(),
            "{which}: tools/list golden"
        );
        assert_eq!(
            init,
            std::fs::read_to_string(&ip).unwrap(),
            "{which}: instructions golden"
        );
    }
    // the profiles' sizes (SB-1 report): daily < owner < full; full is the 22-tool list of 27 KB (D29: 27,218 B with every tool's false
    // hints stated, +1,259 B)
    let size = |w: &str| listing_and_instructions(w).0.len();
    assert!(size("daily") < size("owner") && size("owner") < size("full") && size("full") < 28_000);
}

/// SB-1: `daily` and `owner` list exactly their tools, in `full`'s order, each entry byte for byte `full`'s; a call to a tool of `full`
/// that the profile does not list is refused as an unknown tool; `full` keeps the reference's guidance, the profiles drop the sentences
/// naming tools they lack; the default of `tks mcp` is `daily`.
#[test]
fn rust_profiles_are_cuts_of_full() {
    let (_f, full) = server("full");
    let full_list = full.catalogue().listing();
    for (which, keep) in [
        ("daily", &tks_mcp::DAILY_TOOLS[..]),
        ("owner", &tks_mcp::OWNER_TOOLS[..]),
    ] {
        let (_f, s) = server(which);
        let got = s.catalogue().listing();
        let want: Vec<Value> = full_list
            .iter()
            .filter(|t| keep.contains(&t["name"].as_str().unwrap()))
            .cloned()
            .collect();
        assert_eq!(got.len(), keep.len(), "{which}");
        assert_eq!(got, want, "{which}");
        for t in &full_list {
            let name = t["name"].as_str().unwrap();
            if keep.contains(&name) {
                continue;
            }
            let msg = json!({"jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": {"name": name, "arguments": {}}});
            let r = s.handle(&msg, &Session::default()).unwrap();
            assert_eq!(
                r["error"]["data"]["code"],
                json!("INVALID_REQUEST"),
                "{which} {name}: {r}"
            );
            assert!(
                r["error"]["message"].as_str().unwrap().contains("unknown tool"),
                "{which} {name}: {r}"
            );
        }
        let d = s
            .catalogue()
            .derive_keys
            .iter()
            .all(|n| keep.contains(&n.as_str()));
        assert!(d, "{which}: a derived key of a tool it does not list");
    }
    assert!(tks_mcp::instructions("full").contains("Use tks_ask / tks_history / tks_timeline"));
    assert_eq!(tks_mcp::instructions("spec"), tks_mcp::instructions("full"));
    assert!(!tks_mcp::instructions("owner").contains("tks_ask"));
    assert!(
        tks_mcp::instructions("owner")
            .ends_with("tks_review_next lists the questions only the owner can answer.")
    );
    assert!(!tks_mcp::instructions("daily").contains("tks_review_next"));
    assert_eq!(tks_mcp::CATALOGUES[0], "daily");
}

/// MCP-1: no client refuses a tool for its schema: each is an object with no `oneOf` / `anyOf` / `allOf` / `not` at the top level;
/// a rule the reference stated with one is in the description.
#[test]
fn every_tool_schema_is_a_plain_object_at_the_top_level() {
    for which in tks_mcp::CATALOGUES {
        let (_f, s) = server(which);
        for t in s.catalogue().listing() {
            let sch = &t["inputSchema"];
            assert_eq!(sch["type"], json!("object"), "{which} {}", t["name"]);
            for k in tks_mcp::TOP_LEVEL_REFUSED {
                assert!(sch.get(k).is_none(), "{which} {}: top-level {k}", t["name"]);
            }
        }
    }
    let (_f, s) = server("daily");
    let t = s.catalogue().tool("tks_entity").unwrap();
    assert!(
        t.listing["description"]
            .as_str()
            .unwrap()
            .ends_with("Give exactly one of: `entity_id` or `surface`."),
        "{}",
        t.listing["description"]
    );
    let props = t.listing["inputSchema"]["properties"].as_object().unwrap();
    assert!(props.contains_key("entity_id") && props.contains_key("surface"));
    // the rule is still enforced on the call (the reference's error: refused_calls_carry_the_reference_envelope)
    assert!(t.schema.get("oneOf").is_some());
}

#[test]
fn refused_calls_carry_the_reference_envelope() {
    for line in data("bad-calls.jsonl").lines() {
        let case: Value = serde_json::from_str(line).unwrap();
        let want = &case["response"];
        if want["error"]["data"]["code"] != json!("INVALID_REQUEST") {
            continue; // reached the backend: not a property of the catalogue
        }
        let (_f, s) = server(rust_catalogue(case["catalogue"].as_str().unwrap()));
        let msg = json!({"jsonrpc": "2.0", "id": 7, "method": "tools/call", "params": {"name": case["name"], "arguments": case["arguments"]}});
        let mut got = s.handle(&msg, &Session::default()).unwrap();
        // UA-1: a refused unknown argument adds what the tool takes to the message and the details; the rest is the reference's
        if want["error"]["data"]["issues"]
            .as_array()
            .unwrap()
            .iter()
            .any(|i| i["message"].as_str().unwrap().starts_with("unknown property "))
        {
            for ptr in ["/error/message", "/error/data/message"] {
                let m = got.pointer_mut(ptr).unwrap();
                let text = m.as_str().unwrap().to_string();
                let cut = text.find("; ").expect("UA-1 hint");
                assert!(
                    text[cut..].contains(" accepts: ") || text[cut..].contains(" takes no arguments"),
                    "{text}"
                );
                *m = json!(text[..cut]);
            }
            let d = got["error"]["data"]["details"].as_object_mut().unwrap();
            assert!(d.shift_remove("accepted").is_some() && d.shift_remove("elsewhere").is_some());
        }
        // D26: a schema refusal names the argument in details.path (the reference had none); another refusal (an unknown tool) does not
        let schema_refusal = got
            .pointer("/error/data/issues")
            .and_then(Value::as_array)
            .is_some_and(|i| !i.is_empty());
        if let Some(d) = got
            .pointer_mut("/error/data/details")
            .and_then(Value::as_object_mut)
        {
            let p = d.shift_remove("path");
            assert_eq!(
                p.as_ref().and_then(Value::as_str).is_some(),
                schema_refusal,
                "{}: {p:?}",
                case["name"]
            );
        }
        assert_eq!(&got, want, "{}", case["name"]);
    }
}

#[test]
fn derived_idempotency_keys_and_argument_maps_are_the_references() {
    for line in data("derived-keys.jsonl").lines() {
        let case: Value = serde_json::from_str(line).unwrap();
        let (_f, s) = server(rust_catalogue(case["catalogue"].as_str().unwrap()));
        let (op, req) = s.request(&case["name"], &case["arguments"]).unwrap();
        assert_eq!(op, case["operation"].as_str().unwrap());
        assert_eq!(req, case["request"], "{}", case["name"]);
    }
}

#[test]
fn sessions_negotiate_and_results_follow_the_protocol() {
    let (fake, s) = server("all");
    let sess = Session::default();
    let init = s
        .handle(&json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": "2024-11-05"}}), &sess)
        .unwrap();
    assert_eq!(init["result"]["protocolVersion"], json!("2024-11-05"));
    assert_eq!(
        init["result"]["serverInfo"],
        json!({"name": "tks", "version": "0.7.0"})
    );
    let r = s
        .handle(&json!({"jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": {"name": "tks_stats", "arguments": {}}}), &sess)
        .unwrap();
    assert_eq!(
        r["result"],
        json!({"content": [{"type": "text", "text": tks_core::pyjson::dumps_indent(&json!({"facts": 2, "staged": 0, "entities": 3, "pending": 1, "contested": 0}), 1)}]})
    );
    let new = Session::default();
    let r = s
        .handle(
            &json!({"jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": {"name": "tks_stats"}}),
            &new,
        )
        .unwrap();
    assert_eq!(
        r["result"]["content"][0]["text"],
        json!("facts 2, staged 0, entities 3, pending 1, contested 0")
    );
    assert_eq!(r["result"]["structuredContent"]["entities"], json!(3));
    let r = s
        .handle(
            &json!({"jsonrpc": "2.0", "id": 4, "method": "tools/call", "params": {"name": "tks_ingest", "arguments": {"text": "t", "source": "s", "date": "2026-01-01"}}}),
            &new,
        )
        .unwrap();
    assert_eq!(
        r["result"]["structuredContent"],
        json!({"doc_id": "d1", "pending": [], "prompt_chars": 11})
    );
    assert_eq!(
        r["result"]["content"][0]["text"],
        json!(r#"{"doc_id":"d1","pending":[],"prompt_chars":11}"#)
    );
    let r = s
        .handle(&json!({"jsonrpc": "2.0", "id": 5, "method": "tools/call", "params": {"name": "tks_documents", "arguments": {}}}), &new)
        .unwrap();
    assert_eq!(r["error"]["code"], json!(-32000));
    assert_eq!(r["error"]["message"], json!("NOT_FOUND: nothing here"));
    assert!(
        s.handle(
            &json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
            &new
        )
        .is_none()
    );
    assert_eq!(
        s.handle(&json!({"jsonrpc": "2.0", "id": 6, "method": "ping"}), &new)
            .unwrap()["result"],
        json!({})
    );
    assert_eq!(
        s.handle(&json!({"jsonrpc": "2.0", "id": 7, "method": "x/y"}), &new)
            .unwrap()["error"],
        json!({"code": -32601, "message": "unknown method 'x/y'"})
    );
    assert_eq!(
        fake.calls.lock().unwrap()[2].1["idempotency_key"],
        json!("mcp-72ffa08aa35c34d339e5e2970062e2ef4ba738a3")
    );
}

/// RC-13 / RC-14: a recall's text block carries the claims once; its structuredContent is the row index unless `full` is set, and the
/// limit is raised to the floor.
#[test]
fn a_recall_sends_its_claims_once() {
    let (_f, s) = server("daily");
    let sess = Session::default();
    let call = |args: Value| {
        s.handle(&json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {"name": "tks_recall", "arguments": args}}), &sess)
            .unwrap()
    };
    let r = call(json!({"question": "who rotates the ledger keys", "limit": 5}));
    let text = r["result"]["content"][0]["text"].as_str().unwrap();
    assert!(text.contains("== d1 2026-01-02 \"T\""), "{text}");
    assert!(text.contains("Bo will rotate the ledger keys"), "{text}");
    let sc = &r["result"]["structuredContent"];
    assert_eq!(sc["groups"][0]["rows"][0]["id"], json!("c1"));
    assert!(sc["groups"][0]["rows"][0].get("claim").is_none(), "{sc}");
    assert_eq!(sc["page"]["limit"], json!(tks_recall::MIN_LIMIT));
    assert_eq!(sc["page"]["asked"], json!(5));
    let r = call(json!({"question": "who rotates the ledger keys", "full": true}));
    let sc = &r["result"]["structuredContent"];
    assert_eq!(
        sc["groups"][0]["rows"][0]["claim"],
        json!("Bo will rotate the ledger keys")
    );
    assert_eq!(sc["groups"][0]["title"], json!("T"));
}
