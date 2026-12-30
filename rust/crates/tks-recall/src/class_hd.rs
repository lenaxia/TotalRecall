//! Class-level regression tests of HD-1 and HD-2 (rust-port-common "CLASS-LEVEL REGRESSION TESTS"; heads-dates, 12-26: 294 of
//! 40,685 recall document headings and 106 `also matched` entries of the DEV pages read an empty date although every one of those
//! documents has one).
//!
//! HD-1: a document heading takes its date from the first row of its document on the page that carries one, so a row without
//! `doc_date` ranked first (a term row; a search row whose document another row made "known", so `documents.get` was not asked)
//! left the heading empty. Now every row of a document without a date takes the date another row of it carries, else the one
//! `recall.doc_dates` gives (catalogue, revision anchor, title, first message, revision ingest day, in that order).
//!
//! HD-2: the lean `tks_search` text block's `docs:` lines carry what a recall heading does (date, title, the kinds and statuses of
//! its rows), while the block stays within its byte cap.
//!
//! Invented names, years 2029-2031.
#![allow(
    clippy::unwrap_used,
    clippy::panic,
    clippy::cast_possible_truncation,
    clippy::too_many_lines,
    clippy::fn_params_excessive_bools
)] // a test fails by panicking; generated rows
use super::*;

/// A fake read side: `facts.search` over its rows, `documents.get` from a manifest table (a date or none), `recall.doc_dates` from
/// a table (`dates: None` answers an error, as a backend without the read source does), `recall.doc_titles` from the catalogue.
#[derive(Default, Clone)]
struct Store {
    rows: Vec<Value>,
    manifest: Vec<(String, String)>,
    dates: Option<Vec<(String, String)>>,
    titles: Vec<(String, String)>,
}

impl Api for Store {
    fn call(&self, op: &str, req: &Value) -> Result<Value, TksError> {
        let lim = req.get("limit").and_then(Value::as_u64).unwrap_or(10) as usize;
        let ids = || -> Vec<String> {
            req["ids"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        };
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
                let date = self
                    .manifest
                    .iter()
                    .find(|(k, _)| k == d)
                    .map_or(Value::Null, |(_, t)| json!(t));
                json!({"document": {"doc_id": d, "date": date, "title": Value::Null}})
            }
            "recall.doc_dates" => {
                let Some(t) = &self.dates else {
                    return Err(TksError::new(ErrorCode::Unsupported, "no read source"));
                };
                let ids = ids();
                let m: Map<String, Value> = t
                    .iter()
                    .filter(|(d, _)| ids.contains(d))
                    .map(|(d, x)| (d.clone(), json!({"date": x, "basis": "anchor"})))
                    .collect();
                json!({"dates": m})
            }
            DOC_TITLES_OP => {
                let ids = ids();
                let m: Map<String, Value> = self
                    .titles
                    .iter()
                    .filter(|(d, _)| ids.contains(d))
                    .map(|(d, t)| (d.clone(), json!(t)))
                    .collect();
                json!({"titles": m})
            }
            _ => json!({"rows": [], "values": [], "matches": [], "commitments": [], "asks": [], "items": []}),
        })
    }
}

/// The source kinds: (id prefix, a title).
const KINDS: [(&str, &str); 6] = [
    ("tk", "Ticket: Quellbrook ledger rollout stuck in gamma"),
    ("em", "Re: Marrowfen intake plan for the spring"),
    ("ms", "Meeting summary: Tessaly standup"),
    ("sl", "DM with Orla Vintry: can you look at the Kestrow alarm ..."),
    ("bu", "Saltreed Cache Design"),
    ("dd", "KT: Pellucid Rule Engine"),
];

const OBJECTS: [&str; 6] = [
    "QuillmoorIngest",
    "Brantleigh",
    "Ostravel",
    "Kestrowfeed",
    "Pellucidsync",
    "Marrowledger",
];

fn row(doc: &str, i: usize, doc_date: &str, own: &str, flags: bool, kind: &str, text: &str) -> Value {
    let mut r = json!({"kind": "commitment", "id": format!("{doc}#{i}"), "doc_id": doc, "doc_date": doc_date, "text": text,
                       "quote": "", "status": "open", "record_kind": kind});
    if flags {
        r["flags"] = json!([]);
    }
    if !own.is_empty() {
        r["date"] = json!(own);
    }
    r
}

/// Every heading and `also matched` entry of a page: (doc id, date).
fn heads(p: &Value) -> Vec<(String, String)> {
    p["groups"]
        .as_array()
        .into_iter()
        .flatten()
        .chain(p["also"].as_array().into_iter().flatten())
        .map(|g| (s(g, "doc_id").to_string(), s(g, "date").to_string()))
        .collect()
}

fn ask(st: &dyn Api, q: &str, cursor: Option<&str>) -> Value {
    let mut r = json!({"question": q});
    if let Some(c) = cursor {
        r["cursor"] = json!(c);
    }
    recall(st, r.as_object().unwrap()).unwrap()
}

/// Variant `v`: document A (kind `v`) whose best row carries no `doc_date` but flags (so A is "known" and `documents.get` is not
/// asked), with (`sibling`) or without a second row of A that carries A's date; document B (kind `v + 1`) whose rows carry no date
/// and no flags, its manifest date present (`manifest`) or not; `noise` unrelated dated documents. The dates `recall.doc_dates`
/// gives are A's and B's own. Returns the store, the question, and the date each of A and B must show.
fn case(v: usize, sibling: bool, manifest: bool, noise: usize) -> (Store, String, [(String, String); 2]) {
    let year = 2029 + v % 3;
    let day = |d: usize| format!("{year}-0{}-{:02}", 2 + v % 7, 3 + d);
    let obj = OBJECTS[v];
    let (ka, ta) = KINDS[v];
    let (kb, tb) = KINDS[(v + 1) % 6];
    let a = format!("{ka}-{year}0{}-0{v}", 2 + v % 7);
    let b = format!("{kb}-{year}0{}-1{v}", 2 + v % 7);
    let mut st = Store {
        titles: vec![(a.clone(), ta.into()), (b.clone(), tb.into())],
        dates: Some(vec![(a.clone(), day(0)), (b.clone(), day(4))]),
        ..Store::default()
    };
    // A's best row: no doc_date; on odd variants its own (comment) day, which is not the document's
    let own = if v % 2 == 1 { day(2) } else { String::new() };
    st.rows.push(row(
        &a,
        0,
        "",
        &own,
        true,
        "blocker",
        &format!("The {obj} rollout is stuck behind the failed {obj} rollout canary ({v})."),
    ));
    if sibling {
        st.rows.push(row(
            &a,
            1,
            &day(0),
            "",
            true,
            "action",
            &format!("Retry the {obj} rollout."),
        ));
    }
    st.rows.push(row(
        &b,
        0,
        "",
        "",
        false,
        "action",
        &format!("Page the {obj} rollout owner about the stuck rollout."),
    ));
    if manifest {
        st.manifest.push((b.clone(), day(4)));
    }
    for n in 0..noise {
        let d = format!("ms-{year}0{}-9{n:02}", 2 + v % 7);
        st.rows.push(row(
            &d,
            0,
            &day(1),
            "",
            true,
            "event",
            &format!("The {obj} rollout: lunch order {n}."),
        ));
    }
    (
        st,
        format!("Why is the {obj} rollout stuck?"),
        [(a, day(0)), (b, day(4))],
    )
}

/// `class_every_document_heading_has_a_date`: six source kinds for the two documents, A's dated sibling row present or not, B's
/// manifest date present or not, a row's own day different from its document's or none, 0 / 45 unrelated documents (the headings
/// hold as unrelated documents are added; page 2 is read when there is one). Every heading and `also matched` entry of page 1 and
/// page 2 has a date, and A and B show their document's date; the text block has no heading without a date; the rows on the page are
/// those without the fix (only dates change); a row's own different day stays its `event_date`. Near misses: a backend without
/// `recall.doc_dates` invents no date (A still takes its sibling's, B its manifest's, else none); a document whose rows carry a date
/// keeps it when `recall.doc_dates` says another.
#[test]
fn class_every_document_heading_has_a_date() {
    let mut bad = Vec::new();
    for v in 0..6usize {
        for sibling in [true, false] {
            for manifest in [true, false] {
                for noise in [0usize, 45] {
                    let tag = format!("v{v} sibling{sibling} manifest{manifest} n{noise}");
                    let (st, q, want) = case(v, sibling, manifest, noise);
                    let page = ask(&st, &q, None);
                    let mut pages = vec![page.clone()];
                    if let Some(c) = page["page"]["next_cursor"].as_str() {
                        pages.push(ask(&st, &q, Some(c)));
                    }
                    let mut seen = HashSet::new();
                    for p in &pages {
                        for (d, date) in heads(p) {
                            if date.is_empty() {
                                bad.push(format!("{tag}: {d} has no date"));
                            }
                            if let Some((_, w)) = want.iter().find(|(x, _)| *x == d) {
                                seen.insert(d.clone());
                                if date != *w {
                                    bad.push(format!("{tag}: {d} dated {date:?}, want {w:?}"));
                                }
                            }
                        }
                        let tx = page::render(p);
                        if tx
                            .lines()
                            .any(|l| l.starts_with("== ") && l.split(' ').nth(2) == Some(""))
                        {
                            bad.push(format!("{tag}: a heading without a date in the text block"));
                        }
                        // the own day of A's best row (odd variants) stays its event date
                        for g in p["groups"].as_array().into_iter().flatten() {
                            for r in g["rows"].as_array().into_iter().flatten() {
                                if s(r, "id").ends_with("#0") && s(g, "doc_id") == want[0].0 {
                                    let ev = s(r, "event_date");
                                    if (v % 2 == 1) != (!ev.is_empty() && ev != want[0].1) {
                                        bad.push(format!("{tag}: A's best row event_date {ev:?}"));
                                    }
                                }
                            }
                        }
                    }
                    if seen.len() != 2 {
                        bad.push(format!("{tag}: A and B are not both on the pages: {seen:?}"));
                    }
                    // without the read source: the same rows, and no date is invented
                    let mut off = st.clone();
                    off.dates = None;
                    let p0 = ask(&off, &q, None);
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
                    for (d, date) in heads(&p0) {
                        let w = if d == want[0].0 {
                            if sibling { want[0].1.clone() } else { String::new() }
                        } else if d == want[1].0 {
                            if manifest {
                                want[1].1.clone()
                            } else {
                                String::new()
                            }
                        } else {
                            continue;
                        };
                        if date != w {
                            bad.push(format!(
                                "{tag}: without the read source {d} dated {date:?}, want {w:?}"
                            ));
                        }
                    }
                    // near miss: a document's own row date wins over another date the read source gives
                    if sibling {
                        let mut other = st.clone();
                        other.dates = Some(vec![(want[0].0.clone(), "2031-12-30".into())]);
                        for (d, date) in heads(&ask(&other, &q, None)) {
                            if d == want[0].0 && date != want[0].1 {
                                bad.push(format!("{tag}: A's row date replaced by {date:?}"));
                            }
                        }
                    }
                }
            }
        }
    }
    assert!(bad.is_empty(), "{bad:#?}");
}

/// `class_search_docs_lines_like_recall_headings` (HD-2): the lean `tks_search` text block names each document once in `docs:`
/// with its date, title and the kinds and statuses of its rows, for six source kinds, documents with one or several rows and a
/// row's own day, and as unrelated rows are added the block never passes its byte cap: a block that would pass it with the longer
/// lines keeps the title-only lines (near miss), byte for byte the lines it had before.
#[test]
fn class_search_docs_lines_like_recall_headings() {
    let mut bad = Vec::new();
    for (v, (k, t)) in KINDS.iter().enumerate() {
        let year = 2029 + v % 3;
        let doc = format!("{k}-{year}0310-0{v}");
        for extra in [0usize, 3, 40] {
            let mut rows = vec![
                json!({"kind": "commitment", "id": format!("{doc}#0"), "doc_id": doc, "doc_date": format!("{year}-03-10"),
                       "doc_title": t, "text": "Retry the Zarrow rollout.", "record_kind": "action", "status": "open", "flags": []}),
                json!({"kind": "commitment", "id": format!("{doc}#1"), "doc_id": doc, "doc_date": format!("{year}-03-10"),
                       "date": format!("{year}-03-12"), "doc_title": t, "text": "The Zarrow rollout finished.", "record_kind": "action",
                       "status": "done", "flags": []}),
            ];
            for n in 0..extra {
                let d = format!("ms-{year}0311-{n:02}");
                rows.push(json!({"kind": "fact", "id": format!("{d}#f"), "doc_id": d, "doc_date": format!("{year}-03-11"),
                                 "doc_title": format!("Meeting summary: Saltreed offsite {n} {}", "x".repeat(150)),
                                 "text": format!("Zarrow lunch {n} {}", "y".repeat(300)), "flags": []}));
            }
            let lean = lean_search(
                &json!({"query": "zarrow", "total": rows.len(), "offset": 0, "truncated": false, "rows": rows}),
            );
            let text = render_search(&lean);
            let tag = format!("v{v} extra{extra}");
            let rich = format!(
                "  {doc} {year}-03-10 {t:?}: 2 actions (1 open, 1 done); dated {year}-03-10..{year}-03-12"
            );
            let plain = format!("  {doc}: {t}");
            let fits = !text.lines().any(|l| l == plain);
            if fits && !text.lines().any(|l| l == rich) {
                bad.push(format!("{tag}: no line {rich:?} in {text}"));
            }
            if text.len() > 8000 && fits {
                bad.push(format!("{tag}: {} bytes with the longer lines", text.len()));
            }
            // near miss: a block that would pass the cap keeps the title-only lines
            if extra == 40 && fits {
                bad.push(format!("{tag}: the long block took the longer lines"));
            }
            if extra < 40 && !fits {
                bad.push(format!("{tag}: a short block kept the title-only lines"));
            }
        }
    }
    assert!(bad.is_empty(), "{bad:#?}");
}
