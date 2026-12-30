//! Class-level regression test of WP3-5 (rust-port-common "CLASS-LEVEL REGRESSION TESTS"): the kind of document a dated question asks
//! for is decided by the one source-kind test (`tks_textnorm::kind`). Recall had no chat kind (805 of 1,342 live documents are
//! `Source: slack`), and read `Source: issue` / `bug` as no ticket and `mail` / `outlook` as no mail. Invented names, years 2029-2031.
#![allow(
    clippy::unwrap_used,
    clippy::panic,
    clippy::too_many_lines,
    clippy::needless_pass_by_value
)] // a test fails by panicking
use super::*;

/// A read side with only `documents.list`: the documents of one window.
struct Docs {
    items: Vec<Value>,
}

impl Api for Docs {
    fn call(&self, op: &str, req: &Value) -> Result<Value, TksError> {
        Ok(match op {
            "documents.list" => {
                let (from, to) = (s(req, "date_from"), s(req, "date_to"));
                json!({"items": self.items.iter().filter(|d| s(d, "date") >= from && s(d, "date") <= to).cloned().collect::<Vec<_>>()})
            }
            _ => json!({"rows": [], "values": [], "matches": [], "commitments": [], "asks": [], "items": []}),
        })
    }
}

fn doc(id: &str, date: &str, title: &str, source_type: &str, kind: &str) -> Value {
    json!({"doc_id": id, "date": date, "title": title, "source_type": source_type, "kind": kind})
}

fn anchor(items: Vec<Value>, question: &str) -> Vec<String> {
    let r = recall(
        &Docs { items },
        &json!({"question": question, "as_of": "2030-03-20", "debug": true})
            .as_object()
            .cloned()
            .unwrap(),
    )
    .unwrap();
    r["debug"]["anchor"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|x| x["doc_id"].as_str().map(str::to_string))
        .collect()
}

/// WP3-5 `class_a_question_naming_a_kind_finds_that_kind_of_document`: a dated question that names a kind of document (chat, mail,
/// ticket, meeting, design) and no title word anchors the documents of that kind on that day, whatever `Source:` type or manifest type
/// spells the kind (slack / teams / im / a `SLACK` manifest type; email / mail / outlook; ticket / issue / bug; meeting-summary / an
/// `STT_SUMMARY` type; design-doc / a `DESIGN_DOC` type). Near misses: a question with no kind word anchors nothing; a kind word with no
/// document of that kind anchors nothing; a document of the kind on a day outside the window is not anchored. Growth: 0 / 20 documents
/// of other kinds on the same day.
#[test]
fn class_a_question_naming_a_kind_finds_that_kind_of_document() {
    let day = "2030-03-03";
    // (kind words in the question, documents of that kind: (source_type, manifest type))
    let kinds: [(&str, &[(&str, &str)]); 5] = [
        (
            "in Slack",
            &[
                ("slack", "RAW_TRANSCRIPT"),
                ("teams", "RAW_TRANSCRIPT"),
                ("im", "RAW_TRANSCRIPT"),
                ("", "SLACK"),
            ],
        ),
        (
            "in the email",
            &[
                ("email", "RAW_TRANSCRIPT"),
                ("mail", "RAW_TRANSCRIPT"),
                ("outlook", "RAW_TRANSCRIPT"),
                ("", "EMAIL"),
            ],
        ),
        (
            "on the ticket",
            &[
                ("ticket", "TICKET"),
                ("issue", "RAW_TRANSCRIPT"),
                ("bug", "RAW_TRANSCRIPT"),
            ],
        ),
        (
            "in the meeting",
            &[("meeting-summary", "STT_SUMMARY"), ("", "STT_SUMMARY")],
        ),
        (
            "in the design doc",
            &[("design-doc", "DESIGN_DOC"), ("", "DESIGN_DOC")],
        ),
    ];
    let other = |k: usize, n: usize| -> Vec<Value> {
        // documents of every OTHER kind on the same day, titles sharing no question word
        let mut v = Vec::new();
        for (j, (_, forms)) in kinds.iter().enumerate() {
            if j == k {
                continue;
            }
            for (i, (st, ty)) in forms.iter().enumerate().take(n) {
                v.push(doc(
                    &format!("x{j}{i}"),
                    day,
                    &format!("Gorse ledger {j}{i}"),
                    st,
                    ty,
                ));
            }
        }
        v
    };
    let mut bad = Vec::new();
    for (k, (words, forms)) in kinds.iter().enumerate() {
        for (st, ty) in *forms {
            for growth in [0usize, 20] {
                let mut items = other(k, 1);
                for g in 0..growth {
                    let (gs, gt) = kinds[(k + 1 + g % (kinds.len() - 1)) % kinds.len()].1[0];
                    items.push(doc(
                        &format!("g{g:02}"),
                        day,
                        &format!("Bracken notes {g}"),
                        gs,
                        gt,
                    ));
                }
                items.push(doc("hit", day, "Quarry status", st, ty));
                items.push(doc("far", "2030-01-02", "Quarry status", st, ty));
                let q = format!("What did Orla Venn say {words} on March 3, 2030?");
                let got = anchor(items.clone(), &q);
                if got != vec!["hit".to_string()] {
                    bad.push(format!(
                        "{words} ({st:?}, {ty}) growth {growth}: anchored {got:?}"
                    ));
                }
                // near miss: no kind word
                let none = anchor(items.clone(), "What did Orla Venn say on March 3, 2030?");
                if !none.is_empty() {
                    bad.push(format!(
                        "no kind word ({st:?}, {ty}) growth {growth}: anchored {none:?}"
                    ));
                }
                // near miss: the kind's documents removed
                let without: Vec<Value> = items
                    .into_iter()
                    .filter(|d| d["doc_id"] != "hit" && d["doc_id"] != "far")
                    .collect();
                let without = without
                    .into_iter()
                    .filter(|d| {
                        tks_textnorm::kind::doc_kind(
                            Some(s(d, "source_type")).filter(|x| !x.is_empty()),
                            Some(s(d, "kind")),
                        ) != tks_textnorm::kind::doc_kind(Some(*st).filter(|x| !x.is_empty()), Some(*ty))
                    })
                    .collect();
                let got = anchor(without, &q);
                if !got.is_empty() {
                    bad.push(format!(
                        "{words} with no such document ({st:?}, {ty}) growth {growth}: anchored {got:?}"
                    ));
                }
            }
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}
