//! Class-level regression tests of recall-r4 (rust-port-common "CLASS-LEVEL REGRESSION TESTS"): no document fills the page while
//! others match and the newest matching document is always on the first page (RC-18); the page walk through `cursor` (RC-19);
//! `also matched` (RC-20); the `newest status` line and the row markers (RC-21); a done row a later row corrects (RT-1, read side).
//! A fake read side with generated rows: invented names, years 2029-2031, mail / ticket / meeting / design documents, growth.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::cast_possible_truncation,
    clippy::needless_pass_by_value,
    clippy::too_many_lines,
    clippy::type_complexity
)] // a test fails by panicking; tables of generated rows
use super::*;
use std::collections::BTreeSet;

/// A read side of canned rows: `facts.search` returns the rows sharing a word of the request (all words with `match: all`),
/// filtered by `doc`; every other read is empty.
struct Store {
    rows: Vec<Value>,
}

impl Api for Store {
    fn call(&self, op: &str, req: &Value) -> Result<Value, TksError> {
        match op {
            "facts.search" => {
                let words = content_words(s(req, "text"));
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
                        let rw = content_words(s(r, "text"));
                        (words.iter().filter(|w| rw.contains(*w)).count(), r)
                    })
                    .filter(|(hit, r)| {
                        (if all {
                            *hit == words.len() && *hit > 0
                        } else {
                            *hit > 0
                        }) && doc.is_none_or(|d| d == s(r, "doc_id"))
                    })
                    .collect();
                // more of the words first; no date term (`facts.search` has none, RC-16), so ties keep the store's order
                hits.sort_by_key(|h| std::cmp::Reverse(h.0));
                let rows: Vec<Value> = hits.into_iter().map(|(_, r)| r.clone()).collect();
                let n = rows.len();
                let lim = req.get("limit").and_then(Value::as_u64).unwrap_or(10) as usize;
                Ok(json!({"total": n, "rows": rows.into_iter().take(lim).collect::<Vec<_>>()}))
            }
            "documents.get" => Ok(json!({"document": {}})),
            "entities.search" => Ok(json!({"matches": []})),
            "documents.list" | "commitments.query" | "commitments.asks" => Ok(json!({})),
            _ => Ok(json!({"rows": [], "values": []})),
        }
    }
}

fn req(v: Value) -> Map<String, Value> {
    v.as_object().cloned().unwrap()
}

/// Words of its own for row `id`, so that no two generated rows are near-duplicates.
fn own_words(id: &str) -> String {
    (0..4).map(|j| format!("w{id}k{j}")).collect::<Vec<_>>().join(" ")
}

fn row(id: &str, doc: &str, date: &str, kind: &str, text: &str, status: &str) -> Value {
    json!({"kind": "commitment", "id": id, "doc_id": doc, "doc_date": date, "doc_title": format!("{kind} {doc}"),
           "text": format!("{text} ({})", own_words(id)), "status": status, "record_kind": "event", "flags": []})
}

/// `n` unrelated documents (growth): rows that share no word of the questions.
fn growth(n: usize) -> Vec<Value> {
    (0..n)
        .map(|i| {
            row(
                &format!("u{i}"),
                &format!("u{i}"),
                "2031-01-15",
                "mail",
                &format!("Pellucid lunch roster week {i} posted"),
                "done",
            )
        })
        .collect()
}

fn page_rows(p: &Value) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for g in p["groups"].as_array().into_iter().flatten() {
        for r in g["rows"].as_array().into_iter().flatten() {
            out.push((
                g["doc_id"].as_str().unwrap().to_string(),
                r["id"].as_str().unwrap_or("").to_string(),
            ));
        }
    }
    out
}

/// A heavy older document with many matching rows and lighter newer ones, in one of four document kinds, worded per variant.
fn topic(v: usize, heavy: usize, light_docs: usize) -> Vec<Value> {
    let kinds = ["ticket", "mail", "meeting", "design"];
    let subjects = [
        "Corvid importer feed lag",
        "Halvard ledger export backlog",
        "Tidewell quota alarm",
        "Larch billing manifest gap",
        "Quarry gamma deploy hold",
        "Pellow cache warmup failure",
    ];
    let subj = subjects[v % subjects.len()];
    let kind = kinds[v % kinds.len()];
    let mut rows = Vec::new();
    for i in 0..heavy {
        rows.push(row(
            &format!("h{i}"),
            "heavy",
            "2029-03-02",
            kind,
            &format!("{subj} step {i}: the operator noted retry number {i} of the {subj} repair"),
            if i % 2 == 0 { "open" } else { "done" },
        ));
    }
    for k in 0..light_docs {
        for j in 0..2 {
            rows.push(row(
                &format!("l{k}{j}"),
                &format!("light{k}"),
                &format!("2029-0{}-1{k}", 4 + k % 5),
                kinds[(v + k + 1) % kinds.len()],
                &format!("{subj} update {k}.{j}: the owner reported the repair plan changed"),
                "done",
            ));
        }
    }
    rows
}

/// RC-18 `class_one_document_does_not_fill_the_page`: while other documents match, no document has more than a quarter of the page
/// (at most 6 rows) on page 1, and the newest matching document always has a row on page 1; six subjects in four document kinds,
/// 1 to 4 lighter documents, the heavy document's rows first by score, with 0 and 30 unrelated documents added. Near-miss: when only
/// one document matches, its rows fill the page.
#[test]
fn class_one_document_does_not_fill_the_page() {
    for v in 0..6 {
        for light in [1usize, 2, 4] {
            for grow in [0usize, 30] {
                let mut rows = topic(v, 24, light);
                rows.extend(growth(grow));
                let st = Store { rows };
                let subj = s(&st.rows[0], "text").split(" step").next().unwrap().to_string();
                let q = format!("What happened with the {subj} repair?");
                let p = recall(&st, &req(json!({"question": q}))).unwrap();
                let on = page_rows(&p);
                let heavy = on.iter().filter(|(d, _)| d == "heavy").count();
                // a document's 7th row comes only once every matching row of the other documents is on the page
                let light_rows = 2 * light;
                let light_on = on.iter().filter(|(d, _)| d.starts_with("light")).count();
                assert!(
                    heavy <= DOC_CAP_MAX || light_on == light_rows,
                    "v{v} light{light} +{grow}: {heavy} heavy rows with {light_on} of {light_rows} light rows"
                );
                let newest = format!("light{}", light - 1);
                assert!(
                    on.iter().any(|(d, _)| *d == newest),
                    "v{v} light{light} +{grow}: newest {newest} missing: {on:?}"
                );
            }
        }
        // near-miss: one document only
        let st = Store {
            rows: topic(v, 24, 0),
        };
        let subj = s(&st.rows[0], "text").split(" step").next().unwrap().to_string();
        let p = recall(
            &st,
            &req(json!({"question": format!("What happened with the {subj} repair?")})),
        )
        .unwrap();
        let heavy = page_rows(&p).iter().filter(|(d, _)| d == "heavy").count();
        assert!(
            heavy > DOC_CAP_MAX,
            "v{v}: a lone document is not capped ({heavy})"
        );
    }
}

/// RC-18: the newest matching document is moved up even when its row ranks last of the matching rows (it shares fewer question
/// words), in each position of the order; a newer document that does not match (below the share of the best score) is not.
#[test]
fn class_the_newest_matching_document_is_on_the_first_page() {
    let words = ["quota", "alarm", "tidewell", "breach", "region", "paging"];
    for (n, date) in [(5usize, "2030-11-02"), (5, "2030-12-09"), (6, "2031-01-20")] {
        let mut rows = Vec::new();
        // many old rows carrying every question word
        for i in 0..40 {
            rows.push(row(
                &format!("o{i}"),
                &format!("old{}", i % 8),
                "2030-01-05",
                "ticket",
                &format!("{} note {i}", words.join(" ")),
                "open",
            ));
        }
        // the newest document carries `n` of the words
        rows.push(row(
            "new",
            "newest",
            date,
            "mail",
            &format!("{} settled", words[..n].join(" ")),
            "done",
        ));
        // an even newer document carrying one common word only: below the match share
        rows.push(row(
            "noise",
            "noise",
            "2031-06-01",
            "meeting",
            "paging rota posted",
            "done",
        ));
        let st = Store { rows };
        let p = recall(
            &st,
            &req(json!({"question": format!("What is the state of the {} ?", words.join(" "))})),
        )
        .unwrap();
        let on = page_rows(&p);
        // on the page as a row of its own or as the `later` row of an open item
        let as_later = p["groups"]
            .as_array()
            .into_iter()
            .flatten()
            .flat_map(|g| g["rows"].as_array().cloned().unwrap_or_default())
            .any(|r| {
                r["later"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .any(|l| l["doc_id"] == "newest")
            });
        assert!(on.iter().any(|(d, _)| d == "newest") || as_later, "{n}: {on:?}");
    }
}

/// RC-19 `class_recall_pages_through_cursor`: following `next_cursor` from page 1 reaches every ranked row exactly once, each page
/// within the byte budget, the footer names the cursor, and the walk ends without a cursor; the walk holds as unrelated documents
/// are added. A cursor of another question, another limit or a malformed one is refused.
#[test]
fn class_recall_pages_through_cursor() {
    for v in 0..6 {
        for grow in [0usize, 30] {
            let mut rows = topic(v, 40, 4);
            rows.extend(growth(grow));
            let st = Store { rows };
            let subj = s(&st.rows[0], "text").split(" step").next().unwrap().to_string();
            let q = format!("What happened with the {subj} repair?");
            let mut seen: BTreeSet<String> = BTreeSet::new();
            let mut cursor: Option<String> = None;
            let mut pages = 0;
            loop {
                let mut r = json!({"question": q});
                if let Some(c) = &cursor {
                    r["cursor"] = json!(c);
                }
                let p = recall(&st, &req(r)).unwrap();
                pages += 1;
                let text = render(&p);
                assert!(
                    text.len() + index(&p).to_string().len() <= PAGE_BYTES,
                    "v{v} page {pages}"
                );
                for (_, id) in page_rows(&p) {
                    assert!(seen.insert(id.clone()), "v{v} +{grow}: row {id} on two pages");
                }
                match p["page"]["next_cursor"].as_str() {
                    Some(c) => {
                        assert!(text.contains(&format!("cursor=\"{c}\"")), "v{v}: footer: {text}");
                        assert!(p["page"]["remaining"].as_u64().unwrap() > 0);
                        cursor = Some(c.to_string());
                    }
                    None => break,
                }
                assert!(pages < 10, "v{v}: the walk does not end");
            }
            assert!(pages >= 2, "v{v} +{grow}: one page only");
            // every matching row of the topic was reached, up to the pool of three pages
            let topic_rows = st.rows.iter().filter(|r| !s(r, "id").starts_with('u')).count();
            assert!(
                seen.len() >= topic_rows.min(3 * DEFAULT_LIMIT) * 9 / 10,
                "v{v}: {} of {topic_rows}",
                seen.len()
            );
            // refusals
            let p1 = recall(&st, &req(json!({"question": q}))).unwrap();
            let c = p1["page"]["next_cursor"].as_str().unwrap().to_string();
            for bad in [
                json!({"question": "Which other question?", "cursor": c}),
                json!({"question": q, "limit": 35, "cursor": c}),
                json!({"question": q, "cursor": "p2.x.zz"}),
                json!({"question": q, "cursor": "p1.0.abc"}),
            ] {
                assert!(recall(&st, &req(bad.clone())).is_err(), "v{v}: {bad}");
            }
        }
    }
}

/// RC-20 `class_documents_that_do_not_fit_are_named`: a matching document with no row on the page is listed under `also matched`
/// (id, date, title), never one that is on the page; growth does not add unrelated documents to it.
#[test]
fn class_documents_that_do_not_fit_are_named() {
    for v in 0..6 {
        for grow in [0usize, 30] {
            let mut rows = topic(v, 40, 4);
            // 12 more small matching documents
            let subj = s(&rows[0], "text").split(" step").next().unwrap().to_string();
            for k in 0..12 {
                rows.push(row(
                    &format!("x{k}"),
                    &format!("extra{k}"),
                    "2029-02-01",
                    "mail",
                    &format!("{subj} aside {k}"),
                    "done",
                ));
            }
            rows.extend(growth(grow));
            let st = Store { rows };
            let p = recall(
                &st,
                &req(json!({"question": format!("What happened with the {subj} repair?")})),
            )
            .unwrap();
            let on: BTreeSet<String> = page_rows(&p).into_iter().map(|(d, _)| d).collect();
            let also: Vec<String> = p["also"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|a| a["doc_id"].as_str().unwrap().to_string())
                .collect();
            // a document of the next page with no row on this one is named here (up to the list's length)
            if let Some(c) = p["page"]["next_cursor"].as_str() {
                let q = p["question"].as_str().unwrap().to_string();
                let p2 = recall(&st, &req(json!({"question": q, "cursor": c}))).unwrap();
                let mut new_docs: Vec<String> = Vec::new();
                for (d, _) in page_rows(&p2) {
                    if !on.contains(&d) && !new_docs.contains(&d) {
                        new_docs.push(d);
                    }
                }
                for d in new_docs.iter().take(also.len().max(1)) {
                    assert!(
                        also.contains(d),
                        "v{v} +{grow}: {d} of page 2 not named on page 1: {also:?}"
                    );
                }
            }
            for d in &also {
                assert!(!on.contains(d), "v{v}: {d} both on the page and in also");
                assert!(!d.starts_with('u'), "v{v}: unrelated {d} in also");
            }
            let text = render(&p);
            for d in &also {
                assert!(text.contains(d.as_str()), "v{v}: {d} not in the text");
            }
        }
    }
}

/// RC-21 `class_rows_say_what_happened_later`: a row says on its own line what a later row or a derived closure says about it:
/// `[closed by <doc> <day>]` (a later done row), `[updated by ...]` (a later event or status), `[disputed by ...]` (a later
/// correction, RT-1), `[answered on <day> by <doc>]` / `[done on ...]` / `[followed up ...]` (a closure), `[lapsed]`; a group whose first
/// row is not its newest gets a `newest status` line and that row is marked `*`. Near-misses: a row with nothing later has no marker; a
/// group whose first row is its newest has no `newest status` line.
#[test]
fn class_rows_say_what_happened_later() {
    let later = |status: &str, rel: Option<&str>| {
        let mut l = json!({"kind": "commitment", "id": "l1", "doc_id": "sl-x", "date": "2030-07-09", "claim": "later", "status": status});
        if let Some(r) = rel {
            l["relation"] = json!(r);
        }
        l
    };
    let cases: Vec<(Value, &str)> = vec![
        (
            json!({"kind": "commitment", "claim": "a", "status": "open", "later": [later("done", None)]}),
            "[closed by sl-x 2030-07-09]",
        ),
        (
            json!({"kind": "commitment", "claim": "b", "status": "blocked", "later": [later("open", None)]}),
            "[updated by sl-x 2030-07-09]",
        ),
        (
            json!({"kind": "commitment", "claim": "c", "status": "done", "later": [later("done", Some("disputes"))]}),
            "[disputed by sl-x 2030-07-09]",
        ),
        (
            json!({"kind": "ask", "claim": "d", "status": "open", "closure": {"state": "answered", "date": "2030-07-02", "doc_id": "em-y"}}),
            "[answered on 2030-07-02 by em-y]",
        ),
        (
            json!({"kind": "ask", "claim": "e", "status": "open", "closure": {"state": "done", "date": "2031-01-04", "doc_id": "tk-z"}}),
            "[done on 2031-01-04 by tk-z]",
        ),
        (
            json!({"kind": "ask", "claim": "f", "status": "open", "closure": {"state": "followed_up", "date": "2029-12-01", "doc_id": "tk-w"}}),
            "[followed up on 2029-12-01 by tk-w]",
        ),
        (
            json!({"kind": "ask", "claim": "g", "status": "planned", "band": "lapsed"}),
            "[lapsed]",
        ),
    ];
    for (r, want) in &cases {
        let p = json!({"question": "q", "page": {"rows": 1}, "answer": [], "groups": [{"doc_id": "d", "date": "2030-07-01", "title": "t", "summary": "s", "rows": [r]}]});
        let text = render(&p);
        assert!(text.contains(want), "{want}: {text}");
    }
    // near-miss: nothing later, no marker
    let p = json!({"question": "q", "page": {"rows": 1}, "answer": [], "groups": [{"doc_id": "d", "date": "2030-07-01", "title": "t", "summary": "s",
                   "rows": [{"kind": "commitment", "claim": "plain row", "status": "open"}]}]});
    let text = render(&p);
    let line = text.lines().find(|l| l.contains("plain row")).unwrap();
    assert!(
        line == "- [commitment/open]: plain row" && !text.contains("newest status"),
        "{text}"
    );
    // the newest-status line: an answer-shaped older row first, the newest second
    for (first_day, newest_day, want) in [
        ("2030-03-01", "2030-05-02", true),
        ("2030-06-01", "2030-05-02", false),
    ] {
        let p = json!({"question": "q", "page": {"rows": 2}, "answer": [], "groups": [{"doc_id": "d", "date": "2030-07-01", "title": "t", "summary": "s",
                       "rows": [{"kind": "commitment", "claim": "older open", "status": "open", "event_date": first_day, "later": [later("done", None)]},
                                {"kind": "commitment", "record_kind": "event", "claim": "newest word", "status": "done", "event_date": newest_day}]}]});
        let text = render(&p);
        assert_eq!(
            text.contains("newest status: event/done on 2030-05-02"),
            want,
            "{text}"
        );
        assert_eq!(text.contains("* [event/done]"), want, "{text}");
    }
}

/// RT-1 (read side) `class_a_done_row_a_later_row_corrects_is_disputed`: a done row of a thread document whose later row (same
/// document, same day or later) is a correction (`Actually, ...`, `Correction: ...`, `X has nothing to do with Y`, `that is not
/// right`) sharing three content words gets it as `later` with `relation: disputes`; six wordings. Near-misses: a correction in
/// another document, an earlier one, one sharing two words, and an intensifier `actually` inside a sentence.
#[test]
fn class_a_done_row_a_later_row_corrects_is_disputed() {
    let claim = |doc: &str| {
        json!({"kind": "commitment", "id": "c0", "doc_id": doc, "doc_date": "2030-08-04", "doc_title": "DM", "status": "done", "record_kind": "event",
               "text": "The nightly Larch export was dropped because the manifest retention window is 48 hours", "quote": "", "flags": []})
    };
    let corr = |doc: &str, date: &str, text: &str| {
        json!({"kind": "commitment", "id": "c1", "doc_id": doc, "doc_date": date, "doc_title": "DM", "status": "done", "record_kind": "event",
               "text": text, "quote": text, "flags": []})
    };
    let yes = [
        "Actually, the manifest retention window is 24 hours for the Larch export.",
        "Correction: the Larch export retention window is not 48 hours.",
        "The 48 hours manifest retention has nothing to do with the Larch export schedule.",
        "That is not right: the Larch manifest retention window is 72 hours.",
        "To clarify, the Larch export manifest window is set per region.",
        "No, the Larch export was not dropped; the manifest retention changed.",
    ];
    for t in yes {
        let st = Store {
            rows: vec![claim("dm1"), corr("dm1", "2030-08-04", t)],
        };
        let p = recall(&st, &req(json!({"question": "Why was the nightly Larch export dropped and what is the manifest retention window?"}))).unwrap();
        let g = &p["groups"][0];
        let c0 = g["rows"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["id"] == "c0")
            .unwrap();
        assert_eq!(c0["later"][0]["relation"], json!("disputes"), "{t}: {c0}");
        assert!(render(&p).contains("[disputed by dm1"), "{t}");
    }
    let no: [(&str, &str, &str); 4] = [
        (
            "dm2",
            "2030-08-04",
            "Actually, the manifest retention window is 24 hours for the Larch export.",
        ),
        (
            "dm1",
            "2030-08-01",
            "Actually, the manifest retention window is 24 hours for the Larch export.",
        ),
        ("dm1", "2030-08-05", "Actually, the Larch team is out today."),
        (
            "dm1",
            "2030-08-05",
            "The Larch export manifest retention window actually held for 48 hours.",
        ),
    ];
    for (d, day, t) in no {
        let st = Store {
            rows: vec![claim("dm1"), corr(d, day, t)],
        };
        let p = recall(&st, &req(json!({"question": "Why was the nightly Larch export dropped and what is the manifest retention window?"}))).unwrap();
        let rows: Vec<Value> = p["groups"]
            .as_array()
            .unwrap()
            .iter()
            .flat_map(|g| g["rows"].as_array().cloned().unwrap_or_default())
            .collect();
        let c0 = rows.iter().find(|r| r["id"] == "c0").unwrap();
        assert!(c0["later"].is_null(), "near-miss {d} {day} {t}: {c0}");
    }
}

/// WP3-4 (RT-1, both sides) `class_the_read_side_disputes_what_the_write_side_disputes`: recall marks a done row `relation: disputes`
/// exactly when the threads write side would store the later row as its correction (`tks_threads::disputes_claim`), including the
/// words the two tokenizers used to disagree on: stop-list words (`need`, `still`, `want`), short tokens with digits (`v2`, `q3`),
/// hyphenated names (`lark-api`), numbers. Twelve (claim, correction) pairs over mail / chat / ticket wordings, with an expected
/// verdict from the table; near misses a correction sharing two words, a question, an `if` clause, and one without a marker. Each pair
/// also with 0 / 15 unrelated rows of the same document (growth).
#[test]
fn class_the_read_side_disputes_what_the_write_side_disputes() {
    // (claim, correction, disputes)
    let pairs: [(&str, &str, bool); 12] = [
        (
            "We still need the new index for Thornbury",
            "Actually we don't need the new index",
            true,
        ),
        (
            "The v2 rollout of Q3 shards finished",
            "Correction: the v2 rollout of Q3 shards is paused",
            true,
        ),
        (
            "The lark-api cutover finished on Friday",
            "Actually, the lark-api cutover slipped past Friday",
            true,
        ),
        (
            "We want the 48 hour retention window",
            "No, the 48 hour retention window was cut",
            true,
        ),
        (
            "Pell merged the Fenwick schema change",
            "That is not right: the Fenwick schema change was reverted",
            true,
        ),
        (
            "The Ossory export runs nightly at 0200",
            "To clarify, the Ossory export runs nightly at 0300 now",
            true,
        ),
        // near misses
        (
            "The Ossory export runs nightly at 0200",
            "Actually, Ossory is quiet today",
            false,
        ),
        (
            "We still need the new index for Thornbury",
            "Actually, do we still need the new index?",
            false,
        ),
        (
            "The v2 rollout of Q3 shards finished",
            "If the v2 rollout of Q3 shards failed, actually page me",
            false,
        ),
        (
            "Pell merged the Fenwick schema change",
            "Pell merged the Fenwick schema change again",
            false,
        ),
        (
            "The lark-api cutover finished on Friday",
            "Actually, Friday works for lunch",
            false,
        ),
        (
            "We want the 48 hour retention window",
            "Correction: wrong channel",
            false,
        ),
    ];
    let mut bad = Vec::new();
    for (i, (claim, corr, want)) in pairs.iter().enumerate() {
        if tks_threads::disputes_claim(claim, corr) != *want {
            bad.push(format!("pair {i}: write side says {}, table {want}", !want));
        }
        for growth in [0usize, 15] {
            let mut rows = vec![
                json!({"kind": "commitment", "id": "c0", "doc_id": "th1", "doc_date": "2030-09-02", "doc_title": "Thread", "status": "done",
                       "record_kind": "event", "text": claim, "quote": claim, "flags": []}),
                json!({"kind": "commitment", "id": "c1", "doc_id": "th1", "doc_date": "2030-09-03", "doc_title": "Thread", "status": "done",
                       "record_kind": "event", "text": corr, "quote": corr, "flags": []}),
            ];
            for g in 0..growth {
                rows.push(json!({"kind": "commitment", "id": format!("g{g}"), "doc_id": "th1", "doc_date": "2030-09-01", "doc_title": "Thread",
                                 "status": "open", "record_kind": "action", "text": format!("Gorse ledger line {g} was reconciled"),
                                 "quote": format!("Gorse ledger line {g} was reconciled"), "flags": []}));
            }
            let st = Store { rows };
            let p = recall(
                &st,
                &req(json!({"question": format!("what happened with: {claim}")})),
            )
            .unwrap();
            let c0 = p["groups"]
                .as_array()
                .unwrap()
                .iter()
                .flat_map(|g| g["rows"].as_array().cloned().unwrap_or_default())
                .find(|r| r["id"] == "c0");
            let Some(c0) = c0 else {
                bad.push(format!("pair {i} growth {growth}: the claim is not on the page"));
                continue;
            };
            let shown = c0["later"]
                .as_array()
                .is_some_and(|l| l.iter().any(|x| x["relation"] == "disputes"));
            if shown != *want {
                bad.push(format!(
                    "pair {i} growth {growth}: read side {shown}, want {want}: {claim:?} / {corr:?}"
                ));
            }
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}
