//! Class-level regression test of PW-1 (rust-port-common "CLASS-LEVEL REGRESSION TESTS"; blind audit #10 W10K-01, the answer in the
//! next item of a list after the passage the page showed): a passage window that ends on an item of a list goes on with the list's
//! next items while the row stays within its length. A fake read side serves the rows, the searches and one document's text.
//! Invented names, years 2029-2031.
#![allow(clippy::unwrap_used, clippy::panic, clippy::too_many_lines)] // a test fails by panicking
use super::*;

#[derive(Default, Clone)]
struct Store {
    rows: Vec<Value>,
    docs: Vec<(String, String, String)>,
}

impl Api for Store {
    fn call(&self, op: &str, req: &Value) -> Result<Value, TksError> {
        let lim = usize::try_from(req.get("limit").and_then(Value::as_u64).unwrap_or(10)).unwrap();
        Ok(match op {
            "facts.search" => {
                let words: Vec<String> = toks(s(req, "text"))
                    .iter()
                    .filter(|w| !cues().stop.contains(*w))
                    .map(|w| stem(w))
                    .collect();
                let all = s(req, "match") == "all";
                let doc = req
                    .get("doc")
                    .and_then(Value::as_array)
                    .and_then(|a| a.first())
                    .and_then(Value::as_str);
                let mut hits: Vec<(usize, &Value)> = self
                    .rows
                    .iter()
                    .map(|r| {
                        let rw = row_stems(r);
                        (words.iter().filter(|w| rw.contains(*w)).count(), r)
                    })
                    .filter(|(hit, r)| {
                        !words.is_empty()
                            && (if all { *hit == words.len() } else { *hit > 0 })
                            && doc.is_none_or(|d| d == s(r, "doc_id"))
                    })
                    .collect();
                hits.sort_by_key(|h| std::cmp::Reverse(h.0));
                let n = hits.len();
                json!({"total": n, "rows": hits.into_iter().take(lim).map(|(_, r)| r.clone()).collect::<Vec<_>>()})
            }
            "documents.get" => {
                let d = s(req, "doc_id");
                match self.docs.iter().find(|x| x.0 == d) {
                    Some((id, date, text)) => {
                        json!({"document": {"doc_id": id, "date": date, "title": format!("notes {id}")}, "text": text})
                    }
                    None => json!({"document": {}}),
                }
            }
            _ => json!({"rows": [], "values": [], "matches": [], "commitments": [], "asks": [], "items": []}),
        })
    }
}

const MARKS: [&str; 6] = ["- ", "* ", "+ ", "1. ", "2) ", "- "];
const NAMES: [&str; 6] = [
    "Quillmoor",
    "Brantleigh",
    "Ostravel",
    "Pemberly",
    "Toskane",
    "Wexmoor",
];

/// The document of variant `v`: a lead sentence, then a list whose item `k` says what the question asks, and whose next item is the
/// caveat (no word of the question). `next`: how the line after the asked item is written.
fn doc(v: usize, next: &str) -> String {
    let (m, n) = (MARKS[v], NAMES[v]);
    let m2 = if m.starts_with('1') {
        "2. ".to_string()
    } else if m.starts_with('2') {
        "3) ".to_string()
    } else {
        m.to_string()
    };
    format!(
        "Intro paragraph about the team calendar and the offsite plans for spring.\n\nIf the upload fails, the batch is parked and old rows stay.\n{m}Only in the main region: the {n} feed sweeps stale rows nightly.\n{next}\n{m2}A third item about badge renewals and parking passes.\n",
        next = next.replace("{m2}", &m2)
    )
}

fn store(v: usize, next: &str, noise: usize) -> Store {
    let year = 2029 + v % 3;
    let n = NAMES[v];
    let mut st = Store::default();
    st.docs.push(("d0".into(), format!("{year}-03-04"), doc(v, next)));
    st.rows.push(json!({"kind": "commitment", "id": "d0#0", "doc_id": "d0", "doc_date": format!("{year}-03-04"), "doc_title": "notes d0",
                        "text": format!("The {n} feed has an owner."), "quote": "", "status": "open", "record_kind": "action", "flags": []}));
    for k in 0..noise {
        st.rows.push(json!({"kind": "commitment", "id": format!("u{k}#0"), "doc_id": format!("u{k}"), "doc_date": format!("{year}-03-05"),
                            "doc_title": "lunch", "text": format!("Lunch order {k} for the Saltreed offsite."), "quote": "",
                            "status": "open", "record_kind": "action", "flags": []}));
    }
    st
}

fn passage_texts(p: &Value) -> Vec<String> {
    p["groups"]
        .as_array()
        .into_iter()
        .flatten()
        .flat_map(|g| g["rows"].as_array().cloned().unwrap_or_default())
        .filter(|r| s(r, "kind") == "passage")
        .map(|r| s(&r, "claim").to_string())
        .collect()
}

/// `class_passage_window_goes_on_with_the_list`: six list forms (`- `, `* `, `+ `, `1. `, `2) `), each with 0 / 5 / 30 unrelated
/// documents: the passage that ends on the asked item also carries the list's next item (the caveat `Other regions ... no sweep`).
/// Near misses: the next line is a paragraph, not an item (not carried); the next item would make the row longer than its limit (not
/// carried, the passage is the two sentences as before).
#[test]
fn class_passage_window_goes_on_with_the_list() {
    let mut bad = Vec::new();
    for (v, n) in NAMES.iter().enumerate() {
        let q = format!("How does the {n} feed sweep stale rows when an upload fails?");
        for noise in [0usize, 5, 30] {
            let item = "{m2}Other regions write plain updates and get no sweep at all.";
            let p = recall(
                &store(v, item, noise),
                &json!({"question": q}).as_object().cloned().unwrap(),
            )
            .unwrap();
            let t = passage_texts(&p);
            if !t
                .iter()
                .any(|x| x.contains("sweeps stale rows nightly") && x.contains("get no sweep at all"))
            {
                bad.push(format!("v{v} +{noise}: {t:?}"));
            }
            // near miss: a paragraph after the item
            let para = "Other regions write plain updates and get no sweep at all.";
            let p = recall(
                &store(v, para, noise),
                &json!({"question": q}).as_object().cloned().unwrap(),
            )
            .unwrap();
            let t = passage_texts(&p);
            if !t.iter().any(|x| x.contains("sweeps stale rows nightly"))
                || t.iter().any(|x| x.contains("get no sweep at all"))
            {
                bad.push(format!("v{v} +{noise} paragraph: {t:?}"));
            }
            // near miss: the next item is too long for the row
            let long = format!(
                "{{m2}}Other regions {} get no sweep at all.",
                "write plain updates and ".repeat(12)
            );
            let p = recall(
                &store(v, &long, noise),
                &json!({"question": q}).as_object().cloned().unwrap(),
            )
            .unwrap();
            let t = passage_texts(&p);
            if !t.iter().any(|x| x.contains("sweeps stale rows nightly"))
                || t.iter().any(|x| x.contains("get no sweep at all"))
            {
                bad.push(format!("v{v} +{noise} long: {t:?}"));
            }
        }
    }
    assert!(bad.is_empty(), "{bad:#?}");
}

/// `class_list_item_reads_the_markers`: the markers a list item starts with, and lines that only look like one.
#[test]
fn class_list_item_reads_the_markers() {
    for yes in ["- a b", "* a b", "+ a b", "1. a b", "12) a b", "  - indented"] {
        assert!(list_item(yes), "{yes}");
    }
    for no in [
        "-a b",
        "1.5 GB",
        "2030. was a year",
        "a - b",
        "1234. a",
        "**bold**",
        "",
    ] {
        assert!(!list_item(no), "{no}");
    }
}
