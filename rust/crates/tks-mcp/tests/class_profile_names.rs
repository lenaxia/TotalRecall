//! SB-1, class `class_every_tool_named_in_a_profile_text_is_in_the_profile`: a catalogue profile names, in its tool descriptions,
//! parameter descriptions and `initialize` instructions, only tools it lists. The real profiles are checked, and the checker itself on
//! invented catalogues where a name sits in each kind of place (variants) and on near misses that name no tool (negatives).

use serde_json::{Value, json};
use std::collections::HashSet;
use tks_mcp::{ArgMap, Catalogue, Tool};

fn tool(name: &str, description: &str, param: &str) -> Tool {
    let schema = json!({"type": "object", "properties": {"x": {"type": "string", "description": param}}});
    Tool {
        name: name.into(),
        operation: "facts.search",
        args: ArgMap::Identity,
        schema: schema.clone(),
        listing: json!({"name": name, "description": description, "inputSchema": schema, "annotations": {}}),
    }
}

fn cat(tools: Vec<Tool>) -> Catalogue {
    Catalogue {
        which: "daily",
        tools,
        derive_keys: HashSet::new(),
    }
}

#[test]
fn class_every_tool_named_in_a_profile_text_is_in_the_profile() {
    // the shipped profiles: nothing outside
    for which in ["daily", "owner", "full"] {
        let c = Catalogue::get(which).unwrap();
        assert!(!c.tools.is_empty(), "{which}");
        let out = c.names_outside(tks_mcp::instructions(which));
        assert!(out.is_empty(), "{which} names tools it does not list: {out:?}");
    }
    // a cut of full that drops a named tool is caught: the reason the profiles carry their own texts
    let full = Catalogue::get("full").unwrap();
    let cut = cat(full
        .tools
        .iter()
        .filter(|t| t.name != "tks_review_next")
        .cloned()
        .collect());
    let out = cut.names_outside(tks_mcp::instructions("full"));
    assert!(
        out.contains(&("tks_review_answer".into(), "tks_review_next".into())),
        "{out:?}"
    );
    assert!(
        out.contains(&("initialize".into(), "tks_review_next".into())),
        "{out:?}"
    );
    variants_are_caught();
    near_misses_pass();
}

fn variants_are_caught() {
    // variants: an absent tool named in each kind of place and surface form (invented names)
    let base = || {
        vec![
            tool("tks_zephyr", "Finds the quill rows.", "a row id"),
            tool("tks_marlow", "Reads one ledger.", "ledger id"),
        ]
    };
    let variants: [(&str, &str, &str, &str); 8] = [
        ("description, plain", "Use tks_osprey first.", "", "tks_osprey"),
        (
            "description, backticked",
            "Ids come from `tks_osprey`.",
            "",
            "tks_osprey",
        ),
        (
            "description, possessive",
            "See tks_osprey's page.",
            "",
            "tks_osprey",
        ),
        (
            "description, end of sentence",
            "Undo with tks_osprey.",
            "",
            "tks_osprey",
        ),
        (
            "description, in brackets with digits",
            "an id (from tks_ledger2031_rows)",
            "",
            "tks_ledger2031_rows",
        ),
        (
            "parameter description",
            "Reads one ledger.",
            "the index tks_heron_next gives",
            "tks_heron_next",
        ),
        ("instructions, slash list", "Reads one ledger.", "", "tks_kestrel"),
        (
            "instructions, sentence start",
            "Reads one ledger.",
            "",
            "tks_wren",
        ),
    ];
    for (i, (what, desc, param, want)) in variants.iter().enumerate() {
        let mut tools = base();
        tools[1] = tool(
            "tks_marlow",
            desc,
            if param.is_empty() { "ledger id" } else { param },
        );
        let instr = match i {
            6 => "Use tks_zephyr / tks_kestrel / tks_marlow for one slot.",
            7 => "tks_wren lists the questions.",
            _ => "Start with tks_zephyr.",
        };
        let out = cat(tools).names_outside(instr);
        let names: Vec<&str> = out.iter().map(|(_, n)| n.as_str()).collect();
        assert_eq!(names, vec![*want], "{what}: {out:?}");
        let place = if i >= 6 { "initialize" } else { "tks_marlow" };
        assert_eq!(out[0].0, place, "{what}");
    }
}

fn near_misses_pass() {
    // negatives: listed tools in every form, and text that names no tool
    let negatives: [(&str, &str); 7] = [
        (
            "listed, possessive and backticked",
            "Then `tks_zephyr` and tks_marlow's page.",
        ),
        ("inside a longer word", "the mytks_osprey field and xtks_osprey"),
        ("dotted module path", "as tks.osprey_rows and tks_l1.OPS say"),
        ("upper case", "TKS_OSPREY and Tks_Osprey are no tools"),
        ("bare prefix", "every tks_ name, and tks_ alone"),
        (
            "the product name",
            "TKS: a personal knowledge store; the tks binary",
        ),
        ("listed, at sentence end", "Read it with tks_marlow."),
    ];
    for (what, text) in negatives {
        let tools = vec![
            tool("tks_zephyr", text, text),
            tool("tks_marlow", "Reads one ledger.", "ledger id"),
        ];
        let out = cat(tools).names_outside(text);
        assert!(out.is_empty(), "{what}: {out:?}");
    }
    assert_eq!(
        tks_mcp::named_tools("tks_a, tks_b_c. tks_a again"),
        vec!["tks_a", "tks_b_c"]
    );
    let v: Value = json!(tks_mcp::named_tools(""));
    assert_eq!(v, json!([]));
}
