//! Class-level regression tests (rust-port-common "CLASS-LEVEL REGRESSION TESTS"): `documents.diff` matches rows by what they
//! quote (RX-4), over generated revisions of several document kinds and edit shapes. Invented names, years 2029-2031.
#![allow(
    clippy::format_push_string,
    clippy::too_many_lines,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss,
    clippy::needless_pass_by_value,
    clippy::similar_names,
    clippy::items_after_statements,
    clippy::many_single_char_names,
    clippy::type_complexity,
    clippy::needless_range_loop,
    clippy::assert_is_empty,
    clippy::format_collect,
    clippy::single_match_else
)] // class tests: a test fails by panicking; tables and generated text

use crate::docdiff::diff_rows;
use serde_json::{Value, json};
use tks_store::Row;

fn rec(
    id: &str,
    kind: &str,
    status: &str,
    text: &str,
    quote: &str,
    due: Option<&str>,
    owner: Option<&str>,
) -> (&'static str, Row) {
    let v = json!({"rec_id": id, "kind": kind, "status": status, "text": text, "quote": quote, "due": due,
                   "owner_surface": owner, "subject_surface": "importer"});
    ("commitment", v.as_object().cloned().unwrap_or_default())
}

const SENTENCES: [(&str, &str); 6] = [
    (
        "action",
        "Ivo Brandt will rotate the staging keys before the vendor audit.",
    ),
    (
        "milestone",
        "The importer batching fix ships to the canary fleet next sprint.",
    ),
    (
        "decision",
        "We decided to keep the nightly export on the old storage tier.",
    ),
    (
        "risk",
        "The vendor patch may slip and delay the Halvard cutover again.",
    ),
    (
        "action",
        "Quella Marsh to draft the rollback runbook for the export job.",
    ),
    (
        "event",
        "The first canary run finished without errors on the new tier.",
    ),
];

/// The text of a document of `kind` holding `paras` in that order.
fn doc(kind: &str, paras: &[String]) -> String {
    match kind {
        "meeting" => format!(
            "Tamsin sync\nAttendees: Ivo Brandt, Quella Marsh\n\n{}\n",
            paras
                .iter()
                .map(|p| format!("- {p}"))
                .collect::<Vec<_>>()
                .join("\n")
        ),
        "ticket" => format!(
            "Source: ticket\nSubject: Importer lag\n\n{}\n",
            paras.join("\n\n")
        ),
        "mail" => format!(
            "Subject: RE: Halvard cutover\n\n--- Pell, Ansa <ansa@example.net> @ 2030-03-02T10:00:00Z\n{}\n",
            paras.join("\n")
        ),
        _ => format!(
            "# Design: storage tiers\n\n| Item | Note |\n|---|---|\n{}\n",
            paras
                .iter()
                .map(|p| format!("| x | {p} |"))
                .collect::<Vec<_>>()
                .join("\n")
        ),
    }
}

/// RX-4: for every document kind and edit shape (a reply appended, another paragraph edited, paragraphs reordered, the case and
/// spacing of the quoted sentences changed), a row whose quote is in both revisions is never `added` or `withdrawn`: it is
/// `changed` exactly when what it states (status, due, owner, kind) differs, and unchanged rows are not reported; only rows quoting
/// a sentence new to the newer text are `added`, only rows quoting a removed sentence are `withdrawn`.
#[test]
fn class_doc_diff_matches_rows_by_their_quote() {
    let base: Vec<String> = SENTENCES.iter().map(|(_, s)| (*s).to_string()).collect();
    let new_sentence = "Nell Fisk will book the vendor review for the second week of the month.".to_string();
    type Edit = fn(&[String], &str) -> Vec<String>;
    let edits: [(&str, Edit); 5] = [
        ("append", |p, n| {
            p.iter().cloned().chain(std::iter::once(n.to_string())).collect()
        }),
        ("edit-other", |p, n| {
            let mut v = p.to_vec();
            v.push(n.to_string());
            v[5] = "The first canary run on the new tier was postponed by a day.".into();
            v
        }),
        ("reorder", |p, n| {
            let mut v: Vec<String> = p.iter().rev().cloned().collect();
            v.insert(2, n.to_string());
            v
        }),
        ("respace", |p, n| {
            let mut v: Vec<String> = p.iter().map(|s| s.replace(' ', "  ").to_uppercase()).collect();
            v.push(n.to_string());
            v
        }),
        ("drop-last", |p, n| {
            let mut v = p[..5].to_vec();
            v.push(n.to_string());
            v
        }),
    ];
    let mut cases = 0;
    for kind in ["meeting", "ticket", "mail", "design"] {
        for (name, edit) in edits {
            let old_text = doc(kind, &base);
            let new_paras = edit(&base, &new_sentence);
            let new_text = doc(kind, &new_paras);
            let a: Vec<(&'static str, Row)> = SENTENCES
                .iter()
                .enumerate()
                .map(|(i, (k, s))| {
                    rec(
                        &format!("o{i}"),
                        k,
                        "open",
                        &format!("old claim {i}"),
                        s.trim_end_matches('.'),
                        None,
                        Some("Ivo Brandt"),
                    )
                })
                .collect();
            // the newer extraction: every surviving sentence extracted again (new id, other wording); rows 1 and 3 state something new
            let mut b: Vec<(&'static str, Row)> = Vec::new();
            for (i, (k, s)) in SENTENCES.iter().enumerate() {
                let gone = (name == "edit-other" || name == "drop-last") && i == 5;
                if gone {
                    continue;
                }
                let (status, due) = match i {
                    1 => ("done", None),
                    3 => ("open", Some("2030-04-10")),
                    _ => ("open", None),
                };
                b.push(rec(
                    &format!("n{i}"),
                    k,
                    status,
                    &format!("re-extracted claim {i}"),
                    s,
                    due,
                    Some("Ivo Brandt"),
                ));
            }
            b.push(rec(
                "n_new",
                "action",
                "open",
                "Nell books the review",
                new_sentence.trim_end_matches('.'),
                None,
                Some("Nell Fisk"),
            ));
            if name == "edit-other" {
                b.push(rec(
                    "n_edit",
                    "event",
                    "open",
                    "canary run postponed",
                    "The first canary run on the new tier was postponed by a day",
                    None,
                    None,
                ));
            }
            let d = diff_rows(&a, &b, &old_text, &new_text);
            let ids = |k: &str| -> Vec<String> {
                let mut v: Vec<String> = d[k]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|x| x["id"].as_str().unwrap_or_default().to_string())
                    .collect();
                v.sort();
                v
            };
            let mut want_added = vec!["n_new".to_string()];
            if name == "edit-other" {
                want_added.push("n_edit".into());
            }
            want_added.sort();
            let want_withdrawn: Vec<String> = if name == "edit-other" || name == "drop-last" {
                vec!["o5".into()]
            } else {
                vec![]
            };
            assert_eq!(ids("added"), want_added, "{kind}/{name}: {d}");
            assert_eq!(ids("withdrawn"), want_withdrawn, "{kind}/{name}: {d}");
            let changed: Vec<String> = {
                let mut v: Vec<String> = d["changed"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|x| x["new"]["id"].as_str().unwrap_or_default().to_string())
                    .collect();
                v.sort();
                v
            };
            assert_eq!(
                changed,
                vec!["n1".to_string(), "n3".to_string()],
                "{kind}/{name}: {d}"
            );
            cases += 1;
        }
    }
    assert_eq!(cases, 20);
}

/// RX-4 near-misses: two rows of one slot quoting different sentences pair each with its own quote (no cross pairing), and a row
/// whose quote is too short to place still pairs by its slot as before.
#[test]
fn class_doc_diff_does_not_cross_pair_rows_of_one_slot() {
    let old = "Ivo Brandt will rotate the staging keys before the vendor audit.\nIvo Brandt will rotate the canary keys after the vendor audit.\n";
    let new = format!("{old}\n--- quella @ 2031-01-04\nThanks.\n");
    let a = vec![
        rec(
            "o1",
            "action",
            "open",
            "rotate keys",
            "Ivo Brandt will rotate the staging keys before the vendor audit",
            None,
            Some("Ivo Brandt"),
        ),
        rec(
            "o2",
            "action",
            "open",
            "rotate keys",
            "Ivo Brandt will rotate the canary keys after the vendor audit",
            None,
            Some("Ivo Brandt"),
        ),
    ];
    let b = vec![
        rec(
            "n2",
            "action",
            "done",
            "rotate keys",
            "Ivo Brandt will rotate the canary keys after the vendor audit",
            None,
            Some("Ivo Brandt"),
        ),
        rec(
            "n1",
            "action",
            "open",
            "rotate keys",
            "Ivo Brandt will rotate the staging keys before the vendor audit",
            None,
            Some("Ivo Brandt"),
        ),
    ];
    let d = diff_rows(&a, &b, old, &new);
    assert_eq!(
        d["counts"],
        json!({"changed": 1, "added": 0, "withdrawn": 0}),
        "{d}"
    );
    assert_eq!(
        (
            d["changed"][0]["old"]["id"].clone(),
            d["changed"][0]["new"]["id"].clone()
        ),
        (json!("o2"), json!("n2"))
    );
    // a short quote cannot be placed: the slot pairing decides
    let a = vec![rec("o1", "action", "open", "ship", "Ship it", None, None)];
    let b = vec![rec("n1", "action", "open", "ship", "Ship it", None, None)];
    let d = diff_rows(&a, &b, "Ship it.", "Ship it.\nMore.");
    assert_eq!(d["counts"]["added"], Value::from(0), "{d}");
}

/// One relation row as `relations` builds it, before the per-edge step.
fn edge_row(rel: &str, other: &str, confirmed: bool, role: &str, fid: &str) -> crate::util::Obj {
    json!({"relation": rel, "other": other, "confirmed": confirmed, "role": role, "fact_id": fid})
        .as_object()
        .unwrap()
        .clone()
}

/// `class_a_confirmed_edge_hides_its_staged_copy` (ES-2, critic3 C3-15): the entity page lists one row per edge; when a confirmed
/// row of the edge is listed (current, contested or evidence) its staged `?` copy is dropped, whatever the case of the other end. Near
/// misses keep both: another relation to the same entity, the same relation to another entity, a confirmed row that is superseded or
/// retracted (a staged claim may restate an ended edge), and two staged copies (one kept). Invented names; rows in the sorted order
/// `relations` gives (confirmed first).
#[test]
fn class_a_confirmed_edge_hides_its_staged_copy() {
    type Case = (
        &'static str,
        Vec<(&'static str, &'static str, bool, &'static str)>,
        Vec<&'static str>,
    );
    let cases: Vec<Case> = vec![
        (
            "confirmed current + staged",
            vec![
                ("owns", "quillon", true, "current"),
                ("owns", "quillon", false, "unconfirmed"),
            ],
            vec!["a0"],
        ),
        (
            "confirmed evidence + staged",
            vec![
                ("uses", "marrow-gw", true, "evidence"),
                ("uses", "marrow-gw", false, "unconfirmed"),
            ],
            vec!["a0"],
        ),
        (
            "contested + staged, case differs",
            vec![
                ("owned_by", "Ivo-Brandt", true, "contested"),
                ("owned_by", "ivo-brandt", false, "unconfirmed"),
            ],
            vec!["a0"],
        ),
        (
            "two confirmed copies + staged",
            vec![
                ("member_of", "larkspur", true, "current"),
                ("member_of", "larkspur", true, "superseded"),
                ("member_of", "larkspur", false, "unconfirmed"),
            ],
            vec!["a0"],
        ),
        (
            "staged of another edge stays",
            vec![
                ("owns", "quillon", true, "current"),
                ("uses", "quillon", false, "unconfirmed"),
            ],
            vec!["a0", "a1"],
        ),
        (
            "other end differs",
            vec![
                ("owns", "quillon", true, "current"),
                ("owns", "ferrow", false, "unconfirmed"),
            ],
            vec!["a0", "a1"],
        ),
        (
            "superseded confirmed keeps staged",
            vec![
                ("owns", "halvard", true, "superseded"),
                ("owns", "halvard", false, "unconfirmed"),
            ],
            vec!["a0", "a1"],
        ),
        (
            "retracted confirmed keeps staged",
            vec![
                ("owns", "halvard", true, "retraction"),
                ("owns", "halvard", false, "unconfirmed"),
            ],
            vec!["a0", "a1"],
        ),
        (
            "two staged copies",
            vec![
                ("depends_on", "tamsin", false, "unconfirmed"),
                ("depends_on", "tamsin", false, "unconfirmed"),
            ],
            vec!["a0"],
        ),
    ];
    let mut fails = Vec::new();
    for (name, rows, want) in cases {
        let input = rows
            .iter()
            .enumerate()
            .map(|(i, (r, o, c, role))| edge_row(r, o, *c, role, &format!("a{i}")))
            .collect();
        let got: Vec<String> = crate::entity::one_per_edge(input)
            .iter()
            .map(|r| r["fact_id"].as_str().unwrap().to_string())
            .collect();
        if got != want {
            fails.push(format!("{name}: {got:?}, want {want:?}"));
        }
    }
    assert!(fails.is_empty(), "{}", fails.join("\n"));
}
