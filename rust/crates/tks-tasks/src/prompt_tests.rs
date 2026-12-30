//! Unit tests of the prompt building blocks. The expected texts are what the reference (`tks.passes`, `tks.passes_terms`,
//! `tks.layouts`) prints for the same inputs; the whole prompts are compared by `conformance/runner/rust/diff_prompts_k.py`.

use crate::prompt_text::{
    fill, last_n, py_splitlines, render_block, render_records, render_term, select_terms, trim_to,
};
use serde_json::{Value, json};

#[test]
fn splitlines_knows_the_python_line_boundaries() {
    assert_eq!(
        py_splitlines("a\r\nb\x0bc\x1dd\u{2028}e\u{85}f\n"),
        ["a", "b", "c", "d", "e", "f"]
    );
    assert_eq!(py_splitlines(""), Vec::<&str>::new());
    assert_eq!(py_splitlines("x\n\ny"), ["x", "", "y"]);
}

#[test]
fn trim_cuts_with_an_ellipsis_after_stripping() {
    assert_eq!(trim_to("  abc  ", 10), "abc");
    assert_eq!(trim_to("abcdefghij", 5), "abcd…");
    assert_eq!(trim_to("abc def ghi", 5), "abc…");
}

#[test]
fn last_n_of_zero_or_less_is_empty() {
    let v = [1, 2, 3];
    assert_eq!(last_n(&v, 2), [2, 3]);
    let none: &[i32] = &[];
    assert_eq!(last_n(&v, 0), none);
    assert_eq!(last_n(&v, -1), none);
    assert_eq!(last_n(&v, 9), [1, 2, 3]);
}

#[test]
fn fill_scans_the_template_once() {
    assert_eq!(
        fill("a @@X@@ b @@Y@@@@X@@ @@Z@@", &[("X", "@@Y@@"), ("Y", "2")]),
        "a @@Y@@ b 2@@Y@@ @@Z@@"
    );
}

#[test]
fn a_term_line_shows_form_expansion_and_the_first_alternates() {
    let e = json!({"term": "SRC", "kind_guess": "service", "definition": "  Security and Regulatory Compliance  ",
        "definition_form": "explicit", "expansion": "Sec Reg", "alternates": [{"definition": "x".repeat(100), "chunk": "c002"}]});
    assert_eq!(
        render_term(&e),
        format!(
            "- SRC (service) [explicit]: Security and Regulatory Compliance (expansion: Sec Reg) | alternate: \"{}\" (c002)",
            "x".repeat(80)
        )
    );
}

#[test]
fn terms_in_the_chunk_come_first_then_the_best_scored_others() {
    let mk = |t: &str, def: Value, form: Value, seen: &[&str], last: &str| {
        json!({"term": t, "kind_guess": "x", "definition": def, "definition_form": form, "expansion": null,
               "alternates": [], "seen": seen, "last_chunk": last})
    };
    let terms = json!({
        "src": mk("SRC", json!("d"), json!("explicit"), &["c001"], "c001"),
        "abc": mk("ABC", Value::Null, Value::Null, &["c001", "c002"], "c002"),
        "zed": mk("Zed", json!("d"), json!("inferred"), &["c002"], "c002"),
    });
    let terms = terms.as_object().cloned().unwrap_or_default();
    let ids: Vec<String> = ["c001", "c002", "c003"].iter().map(ToString::to_string).collect();
    let names = |sel: Vec<&Value>| -> Vec<String> {
        sel.iter()
            .map(|e| e["term"].as_str().unwrap_or_default().to_string())
            .collect()
    };
    assert_eq!(
        names(select_terms(&terms, "nothing here", &ids, 2)),
        ["Zed", "SRC"]
    );
    assert_eq!(
        names(select_terms(&terms, "about zed and abc", &ids, 2)),
        ["ABC", "Zed"]
    );
    assert_eq!(
        names(select_terms(&terms, "about zed and abc", &ids, 0)),
        ["ABC", "Zed"]
    );
}

#[test]
fn earlier_records_are_counted_when_the_cap_cuts_them() {
    let recs = vec![
        json!({"chunk": "c001", "kind": "action", "text": "x".repeat(100), "owner": "Bob", "type": "record"}),
        json!({"chunk": "c002", "kind": "fact", "text": "S p o", "owner": "S", "type": "fact"}),
    ];
    assert_eq!(
        render_records(&recs, 5, 5000),
        format!(
            "- [c001] action: {} (owner: Bob)\n- [c002] fact: S p o",
            "x".repeat(80)
        )
    );
    assert_eq!(
        render_records(&recs, 1, 5000),
        "(1 earlier records omitted)\n- [c002] fact: S p o"
    );
    assert_eq!(render_records(&[], 5, 5000), "(none yet)");
}

#[test]
fn the_layout_block_repeats_no_rule_and_shows_python_floats() {
    let hints = vec![
        json!({"kind": "trailing_metadata", "confidence": 0.8, "evidence": ["a", "b"], "instruction": "do it", "span": [1, 2]}),
        json!({"kind": "owner_first_list @ c002", "confidence": 1.0, "evidence": [], "instruction": "do it", "span": null}),
    ];
    let head = "LAYOUT HINTS (detected by code from the text above; advisory, check them against the text):";
    assert_eq!(
        render_block(&hints, 2400),
        format!(
            "{head}\n- trailing_metadata (confidence 0.8): do it\n  evidence: \"a\" || \"b\"\n- owner_first_list @ c002 (confidence 1.0): same rule as above."
        )
    );
    assert_eq!(render_block(&hints, 100), format!("{head}\n- trail…"));
    assert_eq!(render_block(&[], 100), "");
}
