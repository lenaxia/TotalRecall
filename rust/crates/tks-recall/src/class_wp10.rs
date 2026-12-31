//! Class-level regression test of D27 (fix-plan WP10): paging a lean `tks_search` result shows every search row exactly once.
//! The identifier text fallback (ST-4) puts its `passage` rows ahead of the search's own rows on the first page only; they are
//! not in the search's offset space, so `next_offset` must not count them. A fake read side pages its rows by (score, id) as
//! `facts.search` does (ties included) and answers `recall.holders` / `documents.get` for the fallback. Invented names, years
//! 2029-2031; variants: page sizes 1..7, 0..3 fallback rows, results of 0, 1, 5 and 13 rows with tied scores, two identifier
//! wordings, and unrelated documents added (corpus growth).
#![allow(clippy::unwrap_used, clippy::panic, clippy::cast_possible_truncation)]
use crate::lean::lean_search;
use crate::status::{FALLBACK_LINES, search_fallback};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::fmt::Write as _;
use tks_sdk::{Api, TksError};

struct Fake {
    /// (score, id, text): the search rows, none of which holds the identifier as written
    rows: Vec<(u32, String, String)>,
    /// (doc id, date, text): the documents whose text holds the identifier (the holders), newest first
    holders: Vec<(String, String, String)>,
}

impl Fake {
    fn new(n_rows: usize, fallback: usize, id: &str, growth: usize) -> Fake {
        // scores in tiers of 3: rows 0-2 tie, 3-5 tie, ...; ids are not in score order, so a tie is broken by id
        let mut rows: Vec<(u32, String, String)> = (0..n_rows)
            .map(|i| {
                let id = format!("c-{:02}", (i * 7) % 13 + i / 13 * 13);
                (
                    100 - (i / 3) as u32,
                    id,
                    format!(
                        "The Orrin ledger review step {i} was booked for 2030-03-1{}.",
                        i % 9
                    ),
                )
            })
            .collect();
        rows.sort_by(|a, b| a.1.cmp(&b.1)); // the store's own order is not the search's
        // the fallback rows: FALLBACK_LINES from the first holder, the rest from the next one
        let mut holders = Vec::new();
        let mut left = fallback;
        let mut d = 0;
        while left > 0 {
            let take = left.min(FALLBACK_LINES);
            let mut text = format!("Source: ticket\nSubject: Quarrel bay intake {d}\n\n");
            for l in 0..take {
                let _ = writeln!(
                    text,
                    "Line {l}: the Quarrel bay intake waits on {id} for the 2031 audit."
                );
            }
            holders.push((format!("tk-2031010{d}-01"), format!("2031-01-0{}", 9 - d), text));
            left -= take;
            d += 1;
        }
        for g in 0..growth {
            // older documents that name the identifier only in a header line: read, but no row comes from them
            holders.push((
                format!("em-2029{:04}-01", 1201 - g),
                "2029-12-01".into(),
                format!("Subject: Re: {id} follow-up {g}\nThe Yarrow desk lunch moved.\n"),
            ));
        }
        Fake { rows, holders }
    }
}

impl Api for Fake {
    fn call(&self, op: &str, req: &Value) -> Result<Value, TksError> {
        Ok(match op {
            "facts.search" => {
                let off = req.get("offset").and_then(Value::as_u64).unwrap_or(0) as usize;
                let lim = req.get("limit").and_then(Value::as_u64).unwrap_or(10) as usize;
                let mut order: Vec<&(u32, String, String)> = self.rows.iter().collect();
                order.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
                let page: Vec<Value> = order
                    .iter()
                    .skip(off)
                    .take(lim)
                    .map(|(_, id, text)| {
                        json!({"kind": "commitment", "id": id, "doc_id": "ms-20300301-01", "doc_date": "2030-03-01",
                               "doc_title": "Orrin ledger sync", "date": "2030-03-01", "text": text, "quote": "", "flags": []})
                    })
                    .collect();
                let total = order.len();
                json!({"query": req["text"], "total": total, "offset": off, "limit_applied": lim,
                       "truncated": total > off + page.len(), "rows": page})
            }
            "recall.holders" => {
                let rows: Vec<Value> = self
                    .holders
                    .iter()
                    .map(|(d, dt, _)| json!({"doc_id": d, "date": dt}))
                    .collect();
                json!({"rows": rows})
            }
            "documents.get" => {
                let d = req["doc_id"].as_str().unwrap_or("");
                let (id, date, text) = self.holders.iter().find(|h| h.0 == d).unwrap();
                json!({"document": {"doc_id": id, "date": date, "title": format!("intake {id}")}, "text": text})
            }
            _ => panic!("unexpected op {op}"),
        })
    }
}

/// The MCP daily `tks_search` path (tks-mcp `dispatch`): the search, the identifier fallback, the lean form; then the next page
/// with `next_offset`, until a page has none. Returns the pages.
fn walk(api: &Fake, text: &str, limit: usize) -> Vec<Value> {
    let mut pages = Vec::new();
    let mut offset = 0u64;
    loop {
        let req = json!({"text": text, "limit": limit, "offset": offset});
        let lean = lean_search(&search_fallback(
            api,
            &req,
            api.call("facts.search", &req).unwrap(),
        ));
        let next = lean.get("next_offset").and_then(Value::as_u64);
        pages.push(lean);
        match next {
            Some(n) => {
                assert!(n > offset, "next_offset {n} does not advance past {offset}");
                offset = n;
            }
            None => break,
        }
        assert!(pages.len() <= 64, "paging does not end");
    }
    pages
}

/// D27 (fix-plan WP10, MCP-30): every search row appears exactly once across the pages, in the search's order; the fallback
/// rows appear once, on the first page; no page follows the last one (the last page is the first one without `next_offset`,
/// and every page before it holds rows).
#[test]
fn class_lean_search_pages_cover_every_row_once() {
    let mut checked = 0;
    for id in ["Kestrel-7731", "481937"] {
        let text = format!("where is {id} now");
        for n_rows in [0usize, 1, 5, 13] {
            for fallback in 0..=3usize {
                for growth in [0usize, 2] {
                    let api = Fake::new(n_rows, fallback, id, growth);
                    let mut want: Vec<(u32, String)> = api.rows.iter().map(|r| (r.0, r.1.clone())).collect();
                    want.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
                    let want: Vec<String> = want.into_iter().map(|r| r.1).collect();
                    for limit in 1..=7usize {
                        let label =
                            format!("id {id}, {n_rows} rows, {fallback} fallback, +{growth}, limit {limit}");
                        let pages = walk(&api, &text, limit);
                        let mut seen: BTreeMap<String, usize> = BTreeMap::new();
                        let mut order = Vec::new();
                        let mut passages = 0;
                        for (p, page) in pages.iter().enumerate() {
                            let rows = page["rows"].as_array().unwrap();
                            let fb = page.get("text_fallback").and_then(Value::as_u64).unwrap_or(0) as usize;
                            if p > 0 {
                                assert_eq!(fb, 0, "{label}: fallback rows on page {p}");
                                assert!(
                                    !rows.is_empty(),
                                    "{label}: page {p} is empty (a page beyond the last)"
                                );
                            }
                            for (i, r) in rows.iter().enumerate() {
                                if r["kind"] == "passage" {
                                    assert!(i < fb, "{label}: a passage row after the search rows");
                                    passages += 1;
                                    continue;
                                }
                                let rid = r["id"].as_str().unwrap().to_string();
                                *seen.entry(rid.clone()).or_default() += 1;
                                order.push(rid);
                            }
                            let more = page.get("next_offset").is_some();
                            assert_eq!(
                                more,
                                page["truncated"] == true,
                                "{label}: next_offset iff truncated"
                            );
                        }
                        assert_eq!(passages, fallback, "{label}: fallback rows");
                        assert!(
                            seen.values().all(|&n| n == 1),
                            "{label}: a row shown twice: {seen:?}"
                        );
                        assert_eq!(order, want, "{label}: rows missing or out of order");
                        let pages_wanted = n_rows.div_ceil(limit).max(1);
                        assert_eq!(pages.len(), pages_wanted, "{label}: page count");
                        checked += 1;
                    }
                }
            }
        }
    }
    assert_eq!(checked, 2 * 4 * 4 * 2 * 7);
}

/// Near misses: a query that names no identifier and a page past the first never get fallback rows, and their paging is the
/// search's own (`next_offset` = offset + rows).
#[test]
fn class_lean_search_pages_without_fallback_are_the_searchs_own() {
    let api = Fake::new(13, 3, "Kestrel-7731", 0);
    for limit in 1..=7usize {
        let pages = walk(&api, "the Orrin ledger review", limit);
        let n: usize = pages.iter().map(|p| p["rows"].as_array().unwrap().len()).sum();
        assert_eq!(n, 13, "limit {limit}");
        assert!(pages.iter().all(|p| p.get("text_fallback").is_none()));
        for p in &pages {
            if let Some(next) = p.get("next_offset").and_then(Value::as_u64) {
                assert_eq!(
                    next,
                    p["offset"].as_u64().unwrap() + p["rows"].as_array().unwrap().len() as u64
                );
            }
        }
    }
}
