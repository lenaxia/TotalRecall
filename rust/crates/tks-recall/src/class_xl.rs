//! Class-level regression test of XL-1's page side (rust-port-common "CLASS-LEVEL REGRESSION TESTS"; blind audit #9 W9-28, a
//! ticket whose later state is in another document that repeats no word of the question). The store side (`recall.links`) has its
//! own class test (`tests/class_xl_store.rs`); here a fake read side answers `recall.links` from a table, so the test pins what the page
//! does with a link: the linked document's newest rows come after every direct row of the first page, marked with the document and
//! the identifier they are linked by, and displace no direct row (XL-3). Invented names, years 2029-2031.
#![allow(
    clippy::unwrap_used,
    clippy::panic,
    clippy::cast_possible_truncation,
    clippy::too_many_lines,
    clippy::needless_pass_by_value
)] // a test fails by panicking; generated rows
use super::*;

#[derive(Default, Clone)]
struct Store {
    rows: Vec<Value>,
    /// (linking document, identifier it must ask with, linked document)
    links: Vec<(String, String, String)>,
}

impl Store {
    fn add(&mut self, doc: &str, date: &str, kind: &str, texts: &[String]) {
        for (i, t) in texts.iter().enumerate() {
            self.rows.push(json!({"kind": "commitment", "id": format!("{doc}#{i}"), "doc_id": doc, "doc_date": date,
                                  "doc_title": format!("{kind} {doc}"), "text": t, "quote": "", "status": "open",
                                  "record_kind": "action", "flags": []}));
        }
    }
}

impl Api for Store {
    fn call(&self, op: &str, req: &Value) -> Result<Value, TksError> {
        let lim = req.get("limit").and_then(Value::as_u64).unwrap_or(10) as usize;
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
            "commitments.query" => {
                let doc = req
                    .get("doc")
                    .and_then(|d| {
                        d.as_str()
                            .map(str::to_string)
                            .or_else(|| d.get(0).and_then(Value::as_str).map(str::to_string))
                    })
                    .unwrap_or_default();
                let out: Vec<Value> = self
                    .rows
                    .iter()
                    .filter(|r| s(r, "doc_id") == doc)
                    .take(lim)
                    .map(|r| {
                        json!({"rec_id": s(r, "id"), "source_doc": s(r, "doc_id"), "doc_date": s(r, "doc_date"),
                               "doc_title": s(r, "doc_title"), "text": s(r, "text"), "quote": "", "kind": "action", "status": "open"})
                    })
                    .collect();
                json!({"commitments": out})
            }
            xlink::LINKS_OP => {
                let out: Vec<Value> = req["anchors"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|a| {
                        let d = s(a, "doc_id");
                        let ids: Vec<&str> = a["ids"]
                            .as_array()
                            .unwrap()
                            .iter()
                            .filter_map(Value::as_str)
                            .collect();
                        let linked: Vec<Value> = self
                            .links
                            .iter()
                            .filter(|(from, id, _)| from == d && ids.contains(&id.as_str()))
                            .map(|(_, id, to)| json!({"doc_id": to, "date": "", "by": [id]}))
                            .collect();
                        json!({"doc_id": d, "linked": linked})
                    })
                    .collect();
                json!({"links": out})
            }
            _ => json!({"rows": [], "values": [], "matches": [], "commitments": [], "asks": [], "items": []}),
        })
    }
}

fn ask(st: &dyn Api, q: &str) -> Value {
    recall(st, &json!({"question": q}).as_object().cloned().unwrap()).unwrap()
}

/// (row id, linked-from) of every row of the first page, in page order
fn page_rows(p: &Value) -> Vec<(String, String)> {
    p["groups"]
        .as_array()
        .into_iter()
        .flatten()
        .flat_map(|g| g["rows"].as_array().cloned().unwrap_or_default())
        .map(|r| (s(&r, "id").to_string(), s(&r, xlink::LINK_KEY).to_string()))
        .collect()
}

const SYL: [&str; 12] = [
    "ka", "ro", "mi", "tel", "vu", "san", "dor", "pi", "lex", "qua", "zen", "bo",
];

/// Seven invented words of their own for row `n` (so no two generated rows are near-duplicates of each other).
fn words(n: usize) -> String {
    (0..7)
        .map(|k| {
            let x = n * 7 + k;
            format!("{}{}{}", SYL[x % 12], SYL[(x / 12) % 12], SYL[(x / 144) % 12])
        })
        .collect::<Vec<_>>()
        .join(" ")
}

const TOPICS: [&str; 6] = [
    "Quillmoor relay drops",
    "Brantleigh shard stalls",
    "Ostravel queue backlog",
    "Pemberly cache misses",
    "Toskane ledger drift",
    "Wexmoor probe timeouts",
];

/// Variant `v`: the matching document A (its kind and the way its rows write the identifier vary), its follow-up B (a later state
/// that repeats no word of the question), `filler` direct documents and `noise` unrelated rows. Returns the store with the link,
/// the same store without it, the question, A's id and B's id.
fn case(v: usize, filler: usize, noise: usize) -> (Store, Store, String, String, String) {
    let year = 2029 + v % 3;
    let date = |d: usize| format!("{year}-0{}-{:02}", 2 + v % 7, 3 + d);
    let topic = TOPICS[v];
    let (kind, id, a_text) = match v {
        0 => (
            "ticket",
            format!("V{}3307714", 4 + v),
            format!("{topic} again; see V{}3307714 for the history.", 4 + v),
        ),
        1 => (
            "mail",
            format!("RV-{}8821044", 1 + v),
            format!("The fix for {topic} is out for review in RV-{}8821044.", 1 + v),
        ),
        2 => (
            "meeting",
            format!("{}64410", 3 + v),
            format!("{topic}: the team read PIR {}64410 before deciding.", 3 + v),
        ),
        3 => (
            "design",
            format!("P{}5530019", 2 + v),
            format!(
                "{topic} are tracked in https://tix.example.com/browse/P{}5530019 for now.",
                2 + v
            ),
        ),
        4 => (
            "ticket",
            format!("T{}0982231", 5 + v),
            format!("Mitigated {topic} for the night (T{}0982231).", 5 + v),
        ),
        _ => (
            "mail",
            format!("TKT-{}7710", 6 + v),
            format!("Raised {topic} with the owners as TKT-{}7710 yesterday.", 6 + v),
        ),
    };
    let (a, b) = (format!("x{v}a"), format!("x{v}b"));
    let mut st = Store::default();
    st.add(
        &a,
        &date(0),
        kind,
        &[a_text, format!("Owners agreed to look at {topic} next sprint.")],
    );
    st.add(
        &b,
        &date(2 + v),
        "ticket",
        &[
            format!("Filed the root-cause ticket; the long-term fix is tracked by Ilse Varga ({v})."),
            "Closed as resolved after the host group was replaced.".to_string(),
        ],
    );
    // many direct documents also write long rows, so the first page is cut by its byte limit and a second page follows
    let tail = if filler > 20 {
        " The on-call notes list each retry window, each host group and each operator step taken.".repeat(24)
    } else {
        String::new()
    };
    for f in 0..filler {
        st.add(
            &format!("x{v}f{f}"),
            &date(1),
            "mail",
            &[format!("{topic}: {}.{tail}", words(v * 100 + f))],
        );
    }
    for n in 0..noise {
        st.add(
            &format!("x{v}n{n}"),
            &date(1),
            "mail",
            &[format!("Lunch order {n} for the Saltreed offsite.")],
        );
    }
    let plain = st.clone();
    st.links.push((a.clone(), id, b.clone()));
    (st, plain, format!("What happened with the {topic}?"), a, b)
}

/// `class_a_linked_document_follows_the_direct_rows`: six surfaces (ticket, mail, meeting, design; the identifier as a short id, a
/// review id, a PIR number, a link's last segment, in parentheses, a TKT id), each with 0 / 12 / 45 direct documents and 0 / 30 unrelated
/// rows (corpus growth; 45 gives a second page). The linked document's rows are on the first page, after every direct row, marked `linked` by A; every direct
/// row of the page without the link is still there, in the same order. Near misses: an identifier the link table does not hold (no
/// document) and the same identifier deep inside an unrelated link: the page is byte-identical to the page without links.
#[test]
fn class_a_linked_document_follows_the_direct_rows() {
    tks_site::with_site(
        tks_site::Site::example(),
        class_a_linked_document_follows_the_direct_rows_body,
    );
}

fn class_a_linked_document_follows_the_direct_rows_body() {
    let mut bad = Vec::new();
    for v in 0..6usize {
        for (filler, noise) in [(0usize, 0usize), (12, 0), (12, 30), (45, 30)] {
            let (st, plain, q, a, b) = case(v, filler, noise);
            let with = page_rows(&ask(&st, &q));
            let without = page_rows(&ask(&plain, &q));
            let linked: Vec<usize> = with
                .iter()
                .enumerate()
                .filter(|(_, r)| r.0.starts_with(&format!("{b}#")))
                .map(|(i, _)| i)
                .collect();
            if linked.is_empty() || linked.iter().any(|i| with[*i].1 != a) {
                bad.push(format!(
                    "v{v} f{filler} n{noise}: linked rows {linked:?} in {with:?}"
                ));
                continue;
            }
            let direct: Vec<&(String, String)> = with.iter().filter(|r| r.1.is_empty()).collect();
            if direct.len() != without.len() || direct.iter().zip(&without).any(|(x, y)| x.0 != y.0) {
                bad.push(format!(
                    "v{v} f{filler} n{noise}: direct rows moved {direct:?} vs {without:?}"
                ));
            }
            if linked.iter().any(|i| *i < direct.len()) {
                bad.push(format!(
                    "v{v} f{filler} n{noise}: a linked row before a direct row {with:?}"
                ));
            }
            // the next page is the page without the link: no direct row was pushed off the first page or past the second
            let second = |st: &Store| {
                ask(st, &q)["page"]["next_cursor"].as_str().map(|c| {
                    page_rows(
                        &recall(
                            st,
                            &json!({"question": q, "cursor": c}).as_object().cloned().unwrap(),
                        )
                        .unwrap(),
                    )
                })
            };
            let (s_with, s_plain) = (second(&st), second(&plain));
            if s_with != s_plain {
                bad.push(format!(
                    "v{v} f{filler} n{noise}: page 2 moved {s_with:?} vs {s_plain:?}"
                ));
            }
            if filler == 45 && s_plain.is_none() {
                bad.push(format!("v{v}: the large variant has no second page"));
            }
            // near miss: the table links another identifier only, so nothing is linked and the page is the plain one
            let mut other = plain.clone();
            other.links.push((a.clone(), format!("Z{v}0912345"), b.clone()));
            if ask(&other, &q) != ask(&plain, &q) {
                bad.push(format!(
                    "v{v} f{filler} n{noise}: an identifier of no document changed the page"
                ));
            }
        }
        // near miss: the identifier only deep inside an unrelated site's link is not asked with
        let mut deep = Store::default();
        let topic = TOPICS[v % TOPICS.len()];
        deep.add(
            "d0",
            "2030-04-04",
            "mail",
            &[format!(
                "{topic}: dashboard https://metrics.example.com/d/K{v}4419220/view?p=1"
            )],
        );
        deep.add("d1", "2030-04-06", "ticket", &["Closed as resolved.".to_string()]);
        let plain = deep.clone();
        deep.links
            .push(("d0".into(), format!("K{v}4419220"), "d1".into()));
        let q = format!("What happened with the {topic}?");
        if ask(&deep, &q) != ask(&plain, &q) {
            bad.push(format!(
                "v{v}: an identifier inside an unrelated link linked a document"
            ));
        }
    }
    assert!(bad.is_empty(), "{bad:#?}");
}

/// `class_linked_rows_are_deterministic`: the same store asked twice gives the same page (the link step reads no clock and no
/// unordered map order).
#[test]
fn class_linked_rows_are_deterministic() {
    for v in 0..6usize {
        let (st, _, q, ..) = case(v, 12, 30);
        assert_eq!(ask(&st, &q), ask(&st, &q), "v{v}");
    }
}
