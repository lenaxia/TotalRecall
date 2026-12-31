//! D20 (the part 146111ec left open: WSC-4, WSC-5 lone CR, WSC-8, WSC-9, WSC-10): the front-matter reader missed an empty block
//! (`---` right after the opening line: it then read body lines up to the next rule as keys), a closing `---` at the end of the
//! text, and a block written with old-style lone CR line ends; it removed every quote at either end of a value (`'Q3' plan` gave
//! `Q3' plan`) and kept the quotes of list items (`flags: ["draft"]` gave the flag `"draft"`, refused by every consumer). The
//! class `class_front_matter_reads_every_line_ending_and_quote_form`: every line end (LF, CRLF, CR, each with and without a BOM,
//! and a block opened with LF over CRLF lines) times every block shape (filled, empty, closed at the end of the text) gives the
//! same map and the same body; every quote form of a value and of a flags list reads to the written value; make-doc's written
//! front matter reads back to the values it was given, quotes included. Through `tks agent add` the stored document has the
//! title and flags of each form. Near misses: a body that starts with a rule but has no closing one, a quote at one end only, and
//! a `- item` line outside a `flags:` list are not changed by the reader.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)] // class tests: a test fails by panicking

use crate::add::{AddArgs, add};
use crate::client::L1;
use crate::pipeline::read_front_matter;
use serde_json::{Map, Value, json};

/// (name, BOM, line end of the block, line end of the body)
const ENDS: [(&str, &str, &str, &str); 7] = [
    ("lf", "", "\n", "\n"),
    ("crlf", "", "\r\n", "\r\n"),
    ("cr", "", "\r", "\r"),
    ("bom-lf", "\u{feff}", "\n", "\n"),
    ("bom-crlf", "\u{feff}", "\r\n", "\r\n"),
    ("bom-cr", "\u{feff}", "\r", "\r"),
    ("lf-open-crlf-rest", "", "\r\n", "\r\n"),
];

fn build(bom: &str, nl: &str, lines: &[&str], body: &[&str], shape: &str, open_lf: bool) -> String {
    let mut s = format!("{bom}---{}", if open_lf { "\n" } else { nl });
    for l in lines {
        s.push_str(l);
        s.push_str(nl);
    }
    s.push_str("---");
    if shape != "eof" {
        s.push_str(nl);
        for l in body {
            s.push_str(l);
            s.push_str(nl);
        }
    }
    s
}

fn errs_of(errs: &mut Vec<String>, tag: &str, got: &Value, want: &Value) {
    if got != want {
        errs.push(format!("{tag}: got {got}, want {want}"));
    }
}

#[test]
#[allow(clippy::too_many_lines)]
fn class_front_matter_reads_every_line_ending_and_quote_form() {
    let mut errs: Vec<String> = Vec::new();
    let body = [
        "Harbor review, 2030-05-14.",
        "",
        "Tamsin Okoro sends the dock survey by 2030-05-21.",
    ];
    let filled = [
        "title: Harbor review",
        "date: 2030-05-14",
        "flags: draft, sensitive",
    ];
    // ---------------------------------------------------------------- line ends x block shapes
    for (name, bom, nl, _) in ENDS {
        let open_lf = name == "lf-open-crlf-rest";
        for shape in ["filled", "empty", "eof", "empty-eof"] {
            let lines: &[&str] = if shape.starts_with("empty") { &[] } else { &filled };
            let sh = if shape.ends_with("eof") { "eof" } else { "body" };
            let text = build(bom, nl, lines, &body, sh, open_lf);
            let fm = read_front_matter(&text);
            let tag = format!("{name}/{shape}");
            let mut want = Map::new();
            if !lines.is_empty() {
                want.insert("title".into(), json!("Harbor review"));
                want.insert("date".into(), json!("2030-05-14"));
                want.insert("flags".into(), json!(["draft", "sensitive"]));
            }
            errs_of(
                &mut errs,
                &format!("{tag} meta"),
                &Value::Object(fm.meta.clone()),
                &Value::Object(want),
            );
            let want_body = if sh == "eof" {
                String::new()
            } else {
                body.join("\n") + "\n"
            };
            if fm.body != want_body {
                errs.push(format!("{tag} body: got {:?}, want {want_body:?}", fm.body));
            }
            if !fm.warnings.is_empty() {
                errs.push(format!("{tag}: warnings {:?}", fm.warnings));
            }
        }
    }
    // an empty block above a body that has a later rule: the body lines are not read as keys and the later rule stays
    for nl in ["\n", "\r\n"] {
        let text = format!("---{nl}---{nl}Intro line{nl}title: not a key{nl}---{nl}Section two{nl}");
        let fm = read_front_matter(&text);
        if !fm.meta.is_empty() || fm.body != "Intro line\ntitle: not a key\n---\nSection two\n" {
            errs.push(format!(
                "empty block over a ruled body {nl:?}: {:?} / {:?}",
                fm.meta, fm.body
            ));
        }
    }
    // ---------------------------------------------------------------- quote forms of a value
    let values: [(&str, &str); 11] = [
        ("Quarry plan", "Quarry plan"),
        ("\"Quarry plan\"", "Quarry plan"),
        ("'Quarry plan'", "Quarry plan"),
        ("'Q3' plan", "'Q3' plan"),
        ("Plan \"B\"", "Plan \"B\""),
        ("\"Plan \\\"B\\\"\"", "Plan \"B\""),
        ("'Orla''s plan'", "Orla's plan"),
        ("\"C:\\\\vault\"", "C:\\vault"),
        ("\"", "\""),
        ("'unclosed", "'unclosed"),
        ("\"\"", ""),
    ];
    for (n, (written, want)) in values.iter().enumerate() {
        for (name, bom, nl, _) in ENDS.iter().take(3) {
            let line = format!("title: {written}");
            let key = format!("external_key: {written}");
            let text = build(bom, nl, &[&line, &key, "date: 2031-02-03"], &body, "body", false);
            let fm = read_front_matter(&text);
            let tag = format!("value {n} {written:?} {name}");
            errs_of(
                &mut errs,
                &format!("{tag} title"),
                fm.meta.get("title").unwrap_or(&Value::Null),
                &json!(want),
            );
            errs_of(
                &mut errs,
                &format!("{tag} key"),
                fm.meta.get("external_key").unwrap_or(&Value::Null),
                &json!(want),
            );
        }
    }
    // ---------------------------------------------------------------- forms of a flags list
    let flags: [(&str, &[&str], Value); 10] = [
        ("flags: draft, sensitive", &[], json!(["draft", "sensitive"])),
        ("flags: [draft, sensitive]", &[], json!(["draft", "sensitive"])),
        (
            "flags: [\"draft\", \"sensitive\"]",
            &[],
            json!(["draft", "sensitive"]),
        ),
        ("flags: ['draft','sensitive']", &[], json!(["draft", "sensitive"])),
        ("flags: \"draft, sensitive\"", &[], json!(["draft", "sensitive"])),
        ("flags: [ \"draft\" ]", &[], json!(["draft"])),
        (
            "flags:",
            &["  - draft", "  - \"sensitive\""],
            json!(["draft", "sensitive"]),
        ),
        ("flags:", &["- 'draft'"], json!(["draft"])),
        ("flags: []", &[], json!([])),
        ("flags:", &[], json!([])),
    ];
    for (n, (first, items, want)) in flags.iter().enumerate() {
        for (name, bom, nl, _) in ENDS {
            let mut lines = vec!["title: Harbor review", *first];
            lines.extend(items.iter());
            lines.push("date: 2030-05-14");
            let text = build(bom, nl, &lines, &body, "body", name == "lf-open-crlf-rest");
            let fm = read_front_matter(&text);
            let tag = format!("flags {n} {first:?} {name}");
            errs_of(
                &mut errs,
                &tag,
                fm.meta.get("flags").unwrap_or(&Value::Null),
                want,
            );
            errs_of(
                &mut errs,
                &format!("{tag} date"),
                fm.meta.get("date").unwrap_or(&Value::Null),
                &json!("2030-05-14"),
            );
            if !fm.warnings.is_empty() || fm.body.contains("---") {
                errs.push(format!("{tag}: warnings {:?} body {:?}", fm.warnings, fm.body));
            }
        }
    }
    // ---------------------------------------------------------------- make-doc writes, the reader gives the same values back
    for title in [
        "Quarry plan",
        "\"Ship it\" review",
        "Review of \"Ship it\"",
        "'Q3' plan",
        "Orla's \"draft\"",
        "\"quoted\"",
        "'",
    ] {
        for ek in ["thread-2a91", "'odd-key'", "key\""] {
            let w = tks_pull::make_doc::front_matter(&json!({
                "external_key": ek, "date": "2029-11-05", "fidelity": "RAW_TRANSCRIPT", "flags": ["draft"], "title": title
            }));
            let fm = read_front_matter(&format!("{w}Body line.\n"));
            let tag = format!("make-doc {title:?} {ek:?}");
            errs_of(
                &mut errs,
                &format!("{tag} title"),
                fm.meta.get("title").unwrap_or(&Value::Null),
                &json!(title),
            );
            errs_of(
                &mut errs,
                &format!("{tag} key"),
                fm.meta.get("external_key").unwrap_or(&Value::Null),
                &json!(ek),
            );
            errs_of(
                &mut errs,
                &format!("{tag} flags"),
                fm.meta.get("flags").unwrap_or(&Value::Null),
                &json!(["draft"]),
            );
        }
    }
    // ---------------------------------------------------------------- near misses: unchanged text
    for text in [
        "---\nNot a block, no closing rule.\n",
        "Intro\n---\ntitle: x\n---\n",
        "--- \ntitle: x\n---\nbody\n",
        "----\ntitle: x\n----\nbody\n",
    ] {
        let fm = read_front_matter(text);
        if !fm.meta.is_empty() || fm.body != text {
            errs.push(format!("near miss {text:?}: {:?} / {:?}", fm.meta, fm.body));
        }
    }
    // a `- item` line outside a flags list: the block is not `key: value` (kept as text, with the one warning of 146111ec)
    let text = "---\ntitle: Harbor review\n- draft\n---\nbody\n";
    let fm = read_front_matter(text);
    if !fm.meta.is_empty() || fm.body != text || fm.warnings.len() != 1 {
        errs.push(format!(
            "list item outside flags: {:?} / {:?} / {:?}",
            fm.meta, fm.body, fm.warnings
        ));
    }
    assert!(errs.is_empty(), "{} finding(s):\n{}", errs.len(), errs.join("\n"));
}

/// Through `tks agent add` (in-process): each form stores the written title and flags, and no `---` line.
#[test]
fn class_front_matter_reads_every_line_ending_and_quote_form_through_add() {
    let tmp = tempfile::tempdir().unwrap();
    let tks = tks_sdk::Tks::create(
        tmp.path().join("ws"),
        &tks_sdk::CreateOptions::default(),
        &tks_sdk::OpenOptions::default(),
    )
    .unwrap();
    let l1 = L1::new(Box::new(tks), "inprocess");
    let mut errs: Vec<String> = Vec::new();
    let forms: [(&str, String); 6] = [
        ("cr", "---\rtitle: 'Orla''s plan'\rflags: [\"draft\"]\r---\rOrla Penhale books the ferry by 2030-07-02.\r".into()),
        ("empty-block", "---\n---\nKestrel sync: Ivo Raske owns the depot move by 2030-07-09.\n".into()),
        ("crlf-quoted", "---\r\ntitle: \"Depot move\"\r\nflags: draft\r\n---".into()),
        ("block-list", "\u{feff}---\ntitle: Depot move\nflags:\n  - draft\n  - 'sensitive'\n---\nIvo Raske owns it.\n".into()),
        ("quoted-list", "---\ntitle: '\"Ship it\" review'\nflags: ['draft', \"sensitive\"]\n---\nNell Varga ships it by 2031-01-15.\n".into()),
        ("one-pair", "---\ntitle: 'Q3' plan\nflags: \"draft\"\n---\nThe Q3 plan holds.\n".into()),
    ];
    let want: [(Value, Value, bool); 6] = [
        (json!("Orla's plan"), json!(["draft"]), true),
        (Value::Null, json!([]), true),
        (json!("Depot move"), json!(["draft"]), false),
        (json!("Depot move"), json!(["draft", "sensitive"]), true),
        (json!("\"Ship it\" review"), json!(["draft", "sensitive"]), true),
        (json!("'Q3' plan"), json!(["draft"]), true),
    ];
    for ((name, text), (title, flags, has_body)) in forms.iter().zip(want.iter()) {
        let f = tmp.path().join(format!("form-{name}.md"));
        // a form that ends at its closing rule: add refuses an empty document, so give it one body line
        let text = if *has_body {
            text.clone()
        } else {
            format!("{text}\r\nIvo Raske owns it.\r\n")
        };
        std::fs::write(&f, &text).unwrap();
        let r = add(
            &l1,
            &AddArgs {
                source: f.display().to_string(),
                kind: Some("note".into()),
                date: Some("2030-07-01".into()),
                external_key: Some(format!("form-{name}")),
                ..Default::default()
            },
        );
        let r = match r {
            Ok(r) => r,
            Err(e) => {
                errs.push(format!("{name}: add refused: {e:?}"));
                continue;
            }
        };
        let d = l1
            .call(
                "documents.get",
                &json!({"doc_id": r["doc_id"], "include_text": true}),
            )
            .unwrap();
        let stored = d["document"]["text"]
            .as_str()
            .or_else(|| d["text"].as_str())
            .unwrap_or_default()
            .to_string();
        if *title != Value::Null && d["document"]["title"] != *title {
            errs.push(format!("{name}: title {} want {title}", d["document"]["title"]));
        }
        if r["flags"] != *flags {
            errs.push(format!("{name}: flags {} want {flags}", r["flags"]));
        }
        if stored.lines().any(|l| l.trim() == "---") || stored.contains("title:") || stored.contains("flags")
        {
            errs.push(format!("{name}: the block is in the stored text {stored:?}"));
        }
    }
    assert!(errs.is_empty(), "{} finding(s):\n{}", errs.len(), errs.join("\n"));
}
