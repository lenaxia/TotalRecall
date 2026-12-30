//! Class-level regression test of ET-1 (rust-port-common "CLASS-LEVEL REGRESSION TESTS"; empty-titles, 12-26: 107 headings and
//! `also matched` entries of the 591 DEV recall pages read `""`): every document heading of a recall page shows a title. A row that
//! carries no `doc_title` (a newer-state or later-on row of NS-1 / NS-4, a term row, a passage or history row whose
//! `documents.get` gave the manifest title only) no longer fixes an empty title for its document: a row of the document that has
//! one gives it, and a document no row gave one gets the title the document catalogue gives a search row (`recall.doc_titles`).
//! The store side has its own class test (`tests/class_et_store.rs`). Invented names, years 2029-2031.
#![allow(
    clippy::unwrap_used,
    clippy::panic,
    clippy::cast_possible_truncation,
    clippy::too_many_lines
)] // a test fails by panicking; generated rows
use super::*;

/// A fake read side: `facts.search` over its rows, `recall.newer` from a table, `recall.doc_titles` from the catalogue table
/// (`catalog: None` answers an error, as a backend without the read source does).
#[derive(Default, Clone)]
struct Store {
    rows: Vec<Value>,
    newer: Vec<(String, Vec<Value>)>,
    subject: String,
    /// the word keys `recall.newer` reports as the store's common vocabulary (NS-3)
    generic: Vec<String>,
    catalog: Option<Vec<(String, String)>>,
    /// the manifest titles `documents.get` answers (most documents have none: their title is in the file's `Subject:` line)
    manifest: Vec<(String, String)>,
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
            "documents.get" => {
                let d = s(req, "doc_id");
                let t = self
                    .manifest
                    .iter()
                    .find(|(k, _)| k == d)
                    .map_or(Value::Null, |(_, t)| json!(t));
                json!({"document": {"doc_id": d, "date": "2030-01-01", "title": t}})
            }
            newer::NEWER_OP => {
                let ids: Vec<&str> = req["ids"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .filter_map(Value::as_str)
                    .collect();
                let out: Vec<Value> = self
                    .newer
                    .iter()
                    .filter(|(id, _)| ids.contains(&id.as_str()))
                    .map(|(id, c)| json!({"id": id, "subject": self.subject, "candidates": c}))
                    .collect();
                json!({"rows": out, "generic": self.generic, "generic_codes": []})
            }
            DOC_TITLES_OP => {
                let Some(cat) = &self.catalog else {
                    return Err(TksError::new(ErrorCode::Unsupported, "no read source"));
                };
                let ids: Vec<&str> = req["ids"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .filter_map(Value::as_str)
                    .collect();
                let m: Map<String, Value> = cat
                    .iter()
                    .filter(|(d, _)| ids.contains(&d.as_str()))
                    .map(|(d, t)| (d.clone(), json!(t)))
                    .collect();
                json!({"titles": m})
            }
            _ => json!({"rows": [], "values": [], "matches": [], "commitments": [], "asks": [], "items": []}),
        })
    }
}

/// The source kinds of the documents: (id prefix, the catalogue title of a document of that kind).
const KINDS: [(&str, &str); 6] = [
    ("tk", "Ticket: Quellbrook ledger rollout stuck in gamma"),
    ("em", "Re: Marrowfen intake plan for the spring"),
    ("ms", "Meeting summary: Tessaly standup"),
    ("sl", "DM with Orla Vintry: can you look at the Kestrow alarm ..."),
    ("bu", "Saltreed Cache Design"),
    ("dd", "KT: Pellucid Rule Engine"),
];

const OBJECTS: [&str; 6] = [
    "QuillmoorIngestService",
    "Pipeline:7702394",
    "qb-west-9-ledger-sync",
    "BrantleighRelay2",
    "gamma-kx-dataplane",
    "OstravelQueueWorker",
];

fn ask(st: &dyn Api, q: &str) -> Value {
    recall(st, &json!({"question": q}).as_object().cloned().unwrap()).unwrap()
}

/// Every heading and `also matched` entry of a page: (doc id, title).
fn heads(p: &Value) -> Vec<(String, String)> {
    p["groups"]
        .as_array()
        .into_iter()
        .flatten()
        .chain(p["also"].as_array().into_iter().flatten())
        .map(|g| (s(g, "doc_id").to_string(), s(g, "title").to_string()))
        .collect()
}

fn commitment(
    doc: &str,
    i: usize,
    date: &str,
    title: Option<&str>,
    kind: &str,
    status: &str,
    text: &str,
) -> Value {
    let mut r = json!({"kind": "commitment", "id": format!("{doc}#{i}"), "doc_id": doc, "doc_date": date, "text": text, "quote": "",
                       "status": status, "record_kind": kind, "flags": []});
    if let Some(t) = title {
        r["doc_title"] = json!(t);
    }
    r
}

/// Variant `v`: the blocked row in a document of kind `v`, its newer state (`shows`: it shows the blocked row's issue, so
/// `relation: newer`; else `later_on`) in a document of kind `v + 1` that has (`own`) or has not its own direct row, with `noise`
/// unrelated documents. The blocked row's document's rows carry their title only when `titled`. Returns the store, the question
/// and the newer document's id.
fn case(v: usize, shows: bool, own: bool, titled: bool, noise: usize) -> (Store, String, String) {
    let year = 2029 + v % 3;
    let date = |d: usize| format!("{year}-0{}-{:02}", 2 + v % 7, 3 + d);
    let obj = OBJECTS[v];
    let (ka, ta) = KINDS[v];
    let (kb, tb) = KINDS[(v + 1) % 6];
    let a = format!("{ka}-{year}0{}-0{v}", 2 + v % 7);
    let b = format!("{kb}-{year}0{}-1{v}", 2 + v % 7);
    let mut st = Store {
        subject: obj.to_string(),
        catalog: Some(vec![(a.clone(), ta.to_string()), (b.clone(), tb.to_string())]),
        ..Store::default()
    };
    let ta_row = titled.then_some(ta);
    st.rows.push(commitment(
        &a,
        0,
        &date(0),
        ta_row,
        "blocker",
        "blocked",
        &format!("The {obj} promotion to every stage is blocked by the failed rollout ({v})."),
    ));
    st.rows.push(commitment(
        &a,
        1,
        &date(0),
        ta_row,
        "action",
        "open",
        &format!("Retry the {obj} rollout once the stack is fixed."),
    ));
    if own {
        // the newer document's own row: lower on the page than the blocked row, so its newer row is read first
        st.rows.push(commitment(
            &b,
            5,
            &date(9),
            Some(tb),
            "action",
            "open",
            &format!("Write the {obj} rollout runbook."),
        ));
    }
    for n in 0..noise {
        let d = format!("ms-{year}0{}-9{n:02}", 2 + v % 7);
        st.catalog
            .as_mut()
            .unwrap()
            .push((d.clone(), format!("Meeting summary: Saltreed offsite {n}")));
        st.rows.push(commitment(
            &d,
            0,
            &date(1),
            None,
            "event",
            "done",
            &format!("The {obj} rollout: lunch order {n} for the Saltreed offsite."),
        ));
    }
    let text = format!("All {obj} promotions promoted with no failures; the block cleared.");
    if !shows {
        // NS-4: every word the newer row shares with the blocked row is common in the store, so it is a later row on the object
        st.subject = obj.to_lowercase();
        st.generic = ["promot", "block", "rollou", "failed", "fail"]
            .iter()
            .map(|x| (*x).to_string())
            .collect();
    }
    // a newer-state row carries no doc_title (newer.rs), like the live rows of NS-1
    let cand = json!({"kind": "commitment", "id": format!("{b}#0"), "doc_id": b, "doc_date": date(9), "date": date(9), "text": text,
                      "quote": "", "status": if shows { "done" } else { "open" }, "record_kind": "event",
                      "flags": [], "relation": newer::RELATION});
    st.newer.push((format!("{a}#0"), vec![cand]));
    (st, format!("Why is the {obj} rollout stuck?"), b)
}

/// `class_every_document_heading_has_a_title`: six source kinds (ticket, mail, meeting, chat DM, design, KT doc) for the blocked
/// row's document and the newer state's, the newer state marked `newer` or `later on`, its document with and without a direct row of
/// its own, the blocked row's rows with and without a title, 0 / 45 unrelated documents (the headings hold as unrelated documents are added;
/// a second page is read when there is one). Every heading and `also matched` entry on page 1 and page 2 has a title: the one its rows carry, else the catalogue's; the
/// text block has no `""` title; the rows of the page are the rows without the fix (only titles change). Near misses: a row's own
/// title is kept when the catalogue says something else; a backend without `recall.doc_titles` gives the same rows, its documents
/// without a title stay without one (nothing is invented).
#[test]
fn class_every_document_heading_has_a_title() {
    let mut bad = Vec::new();
    let mut seen_rel = HashSet::new();
    for v in 0..6usize {
        for shows in [true, false] {
            for own in [true, false] {
                for titled in [true, false] {
                    for noise in [0usize, 45] {
                        let tag = format!("v{v} shows{shows} own{own} titled{titled} n{noise}");
                        let (st, q, b) = case(v, shows, own, titled, noise);
                        let page = ask(&st, &q);
                        let text = page::render(&page);
                        for l in text.lines() {
                            if l.contains("    newer state: ") {
                                seen_rel.insert("newer");
                            }
                            if l.contains("    later on ") {
                                seen_rel.insert("later_on");
                            }
                        }
                        if !text.contains(&format!(" in {b} ")) {
                            bad.push(format!("{tag}: no newer row of {b}: {text}"));
                        }
                        let cat = st.catalog.clone().unwrap();
                        let want = |d: &str| {
                            cat.iter()
                                .find(|(k, _)| k == d)
                                .map(|(_, t)| t.clone())
                                .unwrap_or_default()
                        };
                        let mut pages = vec![page.clone()];
                        if let Some(c) = page["page"]["next_cursor"].as_str() {
                            pages.push(
                                recall(
                                    &st,
                                    &json!({"question": q, "cursor": c}).as_object().cloned().unwrap(),
                                )
                                .unwrap(),
                            );
                        }
                        for p in &pages {
                            for (d, t) in heads(p) {
                                if t.is_empty() || t != want(&d) {
                                    bad.push(format!("{tag}: {d} titled {t:?}, want {:?}", want(&d)));
                                }
                            }
                            let tx = page::render(p);
                            if tx.lines().any(|l| l.starts_with("== ") && l.contains(" \"\":"))
                                || tx.contains(" \"\";")
                            {
                                bad.push(format!("{tag}: empty title in the text block"));
                            }
                        }
                        // without the read source: the same rows, only titles differ, and none is invented
                        let mut off = st.clone();
                        off.catalog = None;
                        let p0 = ask(&off, &q);
                        let ids = |p: &Value| {
                            let mut x: Vec<String> = p["groups"]
                                .as_array()
                                .into_iter()
                                .flatten()
                                .flat_map(|g| g["rows"].as_array().cloned().unwrap_or_default())
                                .map(|r| s(&r, "id").to_string())
                                .collect();
                            x.sort();
                            x
                        };
                        if ids(&p0) != ids(&page) {
                            bad.push(format!("{tag}: rows moved without the read source"));
                        }
                        for (d, t) in heads(&p0) {
                            if !t.is_empty() && t != want(&d) {
                                bad.push(format!("{tag}: {d} invented {t:?}"));
                            }
                        }
                        // near miss: the rows' own title wins over a different catalogue title
                        if titled {
                            let mut other = st.clone();
                            for c in other.catalog.as_mut().unwrap() {
                                c.1 = format!("{} (catalogue)", c.1);
                            }
                            let a = s(&st.rows[0], "doc_id").to_string();
                            let got = heads(&ask(&other, &q))
                                .into_iter()
                                .find(|(d, _)| *d == a)
                                .map(|(_, t)| t);
                            if got.as_deref() != Some(want(&a).as_str()) {
                                bad.push(format!("{tag}: the row's title was replaced: {got:?}"));
                            }
                        }
                    }
                }
            }
        }
    }
    if seen_rel.len() != 2 {
        bad.push(format!("the variants do not cover both relations: {seen_rel:?}"));
    }
    assert!(bad.is_empty(), "{bad:#?}");
}

/// `class_title_of_rows_without_one`: the titles of a page's documents from rows in any order. Every row kind that carries no title
/// (term, passage, history, a newer or later-on row) before or after a row that carries one, for six source kinds, with the manifest
/// title (`documents.get`) present or absent: the document's title is the first title a row gives, else the manifest's, else the
/// catalogue's. Near misses: two rows with two titles keep the first; a document no source names stays untitled.
#[test]
fn class_title_of_rows_without_one() {
    let mut bad = Vec::new();
    let untitled = |kind: &str, doc: &str, i: usize| -> Value {
        match kind {
            "term" => {
                json!({"kind": "term", "id": format!("{doc}#doc#Zarrow{i}"), "doc_id": doc, "text": "Zarrow: a feed",
                             "quote": "", "subject": "Zarrow"})
            }
            "passage" => {
                json!({"kind": "passage", "id": format!("{doc}@{i}"), "doc_id": doc, "doc_date": "2030-04-02",
                                "doc_title": "", "text": "The Zarrow feed is the largest.", "flags": []})
            }
            "history" => json!({"kind": "history", "doc_id": doc, "flags": []}),
            rel => {
                json!({"kind": "commitment", "id": format!("{doc}#n{i}"), "doc_id": format!("{doc}.md"), "doc_date": "2030-04-09",
                          "text": "The Zarrow rollout finished.", "status": "done", "record_kind": "event", "flags": [], "relation": rel})
            }
        }
    };
    for (v, (k, cat_title)) in KINDS.iter().enumerate() {
        let year = 2029 + v % 3;
        let doc = format!("{k}-{year}0410-0{v}");
        for kind in ["term", "passage", "history", newer::RELATION, newer::LATER_ON] {
            for first in [true, false] {
                for manifest in [true, false] {
                    for titled_row in [true, false] {
                        let tag = format!("v{v} {kind} first{first} manifest{manifest} titled{titled_row}");
                        let st = Store {
                            catalog: Some(vec![(doc.clone(), (*cat_title).to_string())]),
                            manifest: if manifest {
                                vec![(doc.clone(), format!("{cat_title} [manifest]"))]
                            } else {
                                vec![]
                            },
                            ..Store::default()
                        };
                        let titled = commitment(
                            &doc,
                            0,
                            "2030-04-02",
                            Some(&format!("{cat_title} [row]")),
                            "action",
                            "open",
                            "Retry the Zarrow rollout.",
                        );
                        let plain = commitment(
                            &doc,
                            0,
                            "2030-04-02",
                            None,
                            "action",
                            "open",
                            "Retry the Zarrow rollout.",
                        );
                        let other = if titled_row { titled } else { plain };
                        let rows: Vec<Value> = if first {
                            vec![untitled(kind, &doc, v), other]
                        } else {
                            vec![other, untitled(kind, &doc, v)]
                        };
                        let got = titles_of(&st, &rows);
                        let want = if titled_row {
                            format!("{cat_title} [row]")
                        } else if manifest && !matches!(kind, "passage") {
                            // a passage row says its own (empty) title; the manifest title is read for the other rows' document
                            format!("{cat_title} [manifest]")
                        } else {
                            (*cat_title).to_string()
                        };
                        let g = got.get(&doc).and_then(Value::as_str).unwrap_or("");
                        // the manifest title and the catalogue's are the same document's title: either is right when no row gives one
                        let ok = if titled_row {
                            g == want
                        } else {
                            g == want || g == *cat_title || g == format!("{cat_title} [manifest]")
                        };
                        if !ok || g.is_empty() {
                            bad.push(format!("{tag}: {g:?}, want {want:?}"));
                        }
                    }
                }
            }
        }
        // near miss: two rows with two titles: the first one is kept
        let st = Store {
            catalog: Some(vec![]),
            ..Store::default()
        };
        let r1 = commitment(
            &doc,
            0,
            "2030-04-02",
            Some("First title"),
            "action",
            "open",
            "One.",
        );
        let r2 = commitment(
            &doc,
            1,
            "2030-04-02",
            Some("Second title"),
            "action",
            "open",
            "Two.",
        );
        if titles_of(&st, &[r1, r2]).get(&doc).and_then(Value::as_str) != Some("First title") {
            bad.push(format!("v{v}: the first title is not kept"));
        }
        // near miss: no source names it: nothing is invented
        let none = commitment(&doc, 0, "2030-04-02", None, "action", "open", "One.");
        if titles_of(&st, &[untitled("term", &doc, v), none])
            .get(&doc)
            .and_then(Value::as_str)
            != Some("")
        {
            bad.push(format!("v{v}: a title was invented"));
        }
    }
    assert!(bad.is_empty(), "{bad:#?}");
}

/// The titles a recall gives the documents of `rows`, as `recall` computes them (document metadata, evidence rows, ET-1 fill).
fn titles_of(api: &dyn Api, rows: &[Value]) -> Map<String, Value> {
    let mut run = Run {
        api,
        base: Map::new(),
        calls: Vec::new(),
    };
    let refs: Vec<&Value> = rows.iter().collect();
    let meta = (doc_meta(&mut run, &refs), HashMap::new());
    let mut titles = Map::new();
    for r in rows {
        let _ = evidence_row(r, &meta, &mut titles);
    }
    fill_titles(&run, &mut titles);
    titles
}
