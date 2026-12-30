//! Class-level regression tests of closure-x ST-1..ST-4 (rust-port-common "CLASS-LEVEL REGRESSION TESTS"; blind audit #8 is a DEV
//! set): the newest status document wins a status question (ST-1 status tables, ST-2 the newest holder), a ticket's own state changes
//! are rows (ST-3), and `tks_search` reads document text for an identifier no row holds (ST-4). A fake read side holds documents
//! (text as the pulls write it) and rows; `recall.holders` answers with the store's rule (the documents whose text holds an id, newest
//! first). Invented names, years 2029-2031; corpus-growth variants x 0 / 30 unrelated documents.
#![allow(
    clippy::unwrap_used,
    clippy::panic,
    clippy::cast_possible_truncation,
    clippy::too_many_lines,
    clippy::format_push_string
)]
use super::*;
use crate::status::{asks_transitions, code_like, search_fallback, table_rows, transition};

#[derive(Default)]
struct Fake {
    docs: Vec<(String, String, String)>, // id, date, text
    rows: Vec<Value>,
}

impl Fake {
    fn doc(&mut self, id: &str, date: &str, text: &str) {
        self.docs.push((id.into(), date.into(), text.into()));
    }
    fn row(&mut self, id: &str, date: &str, text: &str, status: &str) {
        let n = self.rows.len();
        self.rows.push(json!({"kind": "commitment", "id": format!("{id}#{n}"), "doc_id": id, "doc_date": date, "doc_title": format!("doc {id}"),
                              "text": text, "quote": "", "status": status, "record_kind": "blocker", "flags": []}));
    }
    fn grow(&mut self, n: usize) {
        for i in 0..n {
            let id = format!("g{i:02}");
            self.doc(&id, "2030-02-01", &format!("Source: slack\nSubject: chatter {i}\n\n--- Vance, Oriel @ 2030-02-01T10:00:00Z\nthe Saltreed lunch order {i} is in\n"));
            self.row(
                &id,
                "2030-02-01",
                &format!("The Saltreed lunch order {i} was placed."),
                "done",
            );
        }
    }
}

impl Api for Fake {
    fn call(&self, op: &str, req: &Value) -> Result<Value, TksError> {
        let lim = req.get("limit").and_then(Value::as_u64).unwrap_or(10) as usize;
        let until = if s(req, "until").is_empty() {
            "9999"
        } else {
            s(req, "until")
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
                            && s(r, "doc_date") <= until
                    })
                    .collect();
                hits.sort_by_key(|h| std::cmp::Reverse(h.0));
                json!({"total": hits.len(), "rows": hits.into_iter().take(lim).map(|(_, r)| r.clone()).collect::<Vec<_>>()})
            }
            "documents.get" => {
                let d = self.docs.iter().find(|d| d.0 == s(req, "doc_id")).unwrap();
                json!({"document": {"doc_id": d.0, "date": d.1, "title": format!("doc {}", d.0), "flags": []}, "text": d.2})
            }
            source::HOLDERS_OP => {
                let ids: Vec<&str> = req["ids"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .filter_map(Value::as_str)
                    .collect();
                let src = req
                    .get("source")
                    .and_then(Value::as_str)
                    .map(|t| format!("Source: {t}\n"));
                let mut ds: Vec<&(String, String, String)> = self
                    .docs
                    .iter()
                    .filter(|d| {
                        d.1.as_str() <= until
                            && ids.iter().any(|i| d.2.contains(i))
                            && src.as_ref().is_none_or(|p| d.2.starts_with(p.as_str()))
                    })
                    .collect();
                ds.sort_by(|a, b| b.1.cmp(&a.1).then(b.0.cmp(&a.0)));
                json!({"rows": ds.into_iter().take(lim).map(|d| json!({"doc_id": d.0, "date": d.1})).collect::<Vec<_>>()})
            }
            _ => json!({}),
        })
    }
}

fn page1(f: &Fake, q: &str, as_of: &str) -> Vec<Value> {
    let mut req = Map::new();
    req.insert("question".into(), json!(q));
    req.insert("as_of".into(), json!(as_of));
    let r = recall(f, &req).unwrap();
    // the page's rows with their document and text (`claim`), as the answerer reads them
    r["groups"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|g| {
            let doc = g["doc_id"].clone();
            g["rows"]
                .as_array()
                .cloned()
                .unwrap_or_default()
                .into_iter()
                .map(move |mut x| {
                    x["doc_id"] = doc.clone();
                    x["text"] = x["claim"].clone();
                    x
                })
        })
        .collect()
}

fn report(date: &str, rows: &[(&str, &str)]) -> String {
    let mut t = format!(
        "Source: slack\nSubject: #quillon-devs: daily report\nDate: {date}\nChannel: #quillon-devs\n\n--- Herald @ {date}T09:00:06-08:00 (bot)\nPipeline Report\n\n| Status | Pipeline | Blocked For (hours) |\n| --- | --- | --- |\n"
    );
    for (st, name) in rows {
        t.push_str(&format!(
            "| {st} | https://pipes.example.com/pipelines/{name} | 3 |\n"
        ));
    }
    t
}

#[test]
fn class_newest_status_doc_wins() {
    // ST-1 the table lines, one row each, with the status in words and the message time
    let t = report(
        "2030-03-03",
        &[
            (":white_check_mark:", "QuillonMetricsInfra"),
            (":octagonal_sign:", "SaltreedPublicApi"),
        ],
    );
    let rows = table_rows(&t);
    assert_eq!(rows.len(), 2);
    assert!(
        rows[0].2.contains("green (ok)")
            && rows[0].2.contains("QuillonMetricsInfra")
            && rows[0].1.starts_with("2030-03-03T09:00")
    );
    assert!(rows[1].2.contains("red (blocked)") && rows[1].2.contains("Blocked For (hours): 3"));
    for (cell, want) in [
        ("✅", "green"),
        (":no_entry_sign:", "red"),
        (":warning:", "amber"),
        ("passing", "green"),
        ("failed", "red"),
    ] {
        let r = table_rows(&report("2030-03-03", &[(cell, "WrenfieldDns")]));
        assert!(r.first().is_some_and(|x| x.2.contains(want)), "{cell}");
    }
    // a table without a status cell is no status table
    assert_eq!(
        table_rows("| Owner | Pipeline |\n| --- | --- |\n| Oriel | QuillonMetricsInfra |\n"),
        vec![]
    );
    for (w, want) in [
        ("QuillonMetricsInfra", true),
        ("Non-Human", false),
        ("iterator-age", false),
        ("pir_pipeline", true),
        ("5pm", false),
        ("Quillon", false),
    ] {
        assert_eq!(code_like(w), want, "{w}");
    }

    // ST-2 (variant, the newest document's text, the row text a page-1 row must hold)
    let variants: Vec<(&str, String, &str)> = vec![
        ("report table, emoji", report("2030-03-03", &[(":white_check_mark:", "QuillonMetricsInfra"), (":octagonal_sign:", "SaltreedPublicApi")]), "green (ok)"),
        ("report table, word", report("2030-03-03", &[("passing", "QuillonMetricsInfra")]), "green (ok)"),
        ("report table, other order", report("2030-03-03", &[(":octagonal_sign:", "SaltreedPublicApi"), ("✅", "QuillonMetricsInfra")]), "green (ok)"),
        (
            "a sentence, no table",
            "Source: slack\nSubject: #quillon-devs: update\n\n--- Rook, Caspian @ 2030-03-03T11:00:00Z\nQuillonMetricsInfra is green again after the rollback of the bad config.\n".to_string(),
            "green again",
        ),
        ("still blocked in the newest report", report("2030-03-03", &[(":octagonal_sign:", "QuillonMetricsInfra")]), "red (blocked)"),
        (
            "a mail",
            "Source: email\nSubject: Quillon status\n\n--- Rook, Caspian <crook@example.com> @ 2030-03-03T11:00:00Z\nUpdate: QuillonMetricsInfra deploys are flowing again, no blocker left.\n".to_string(),
            "flowing again",
        ),
    ];
    for (name, newest, want) in &variants {
        for grow in [0usize, 30] {
            let mut f = Fake::default();
            f.doc("old1", "2030-03-01", "Source: slack\nSubject: triage\n\n--- Rook, Caspian @ 2030-03-01T10:00:00Z\nQuillonMetricsInfra blocked on the gamma approval\n");
            f.row(
                "old1",
                "2030-03-01",
                "QuillonMetricsInfra is blocked by the failed gamma approval step.",
                "blocked",
            );
            // a newer document that quotes the older status
            f.doc("old2", "2030-03-02", "Source: slack\nSubject: triage\n\n--- Rook, Caspian @ 2030-03-02T10:00:00Z\nyesterday's report: QuillonMetricsInfra still blocked\n");
            f.row(
                "old2",
                "2030-03-02",
                "QuillonMetricsInfra remains blocked per yesterday's report.",
                "blocked",
            );
            f.doc("new", "2030-03-03", newest);
            f.grow(grow);
            let rows = page1(
                &f,
                "What was blocking QuillonMetricsInfra, and is it still blocked?",
                "2030-03-05",
            );
            assert!(
                rows.iter()
                    .any(|r| s(r, "doc_id") == "new" && s(r, "text").contains(want)),
                "{name} (+{grow}): {rows:?}"
            );
        }
    }
    // near-misses: not a status question; the newest document is after as_of
    let mut f = Fake::default();
    f.doc(
        "old1",
        "2030-03-01",
        "Source: slack\nSubject: triage\n\nQuillonMetricsInfra blocked\n",
    );
    f.row(
        "old1",
        "2030-03-01",
        "QuillonMetricsInfra is blocked by the failed gamma approval step.",
        "blocked",
    );
    f.doc(
        "new",
        "2030-03-03",
        &report("2030-03-03", &[(":white_check_mark:", "QuillonMetricsInfra")]),
    );
    let rows = page1(&f, "Who owns QuillonMetricsInfra?", "2030-03-05");
    assert!(
        !rows.iter().any(|r| s(r, "doc_id") == "new"),
        "not a status question"
    );
    let rows = page1(&f, "Is QuillonMetricsInfra still blocked?", "2030-03-02");
    assert!(!rows.iter().any(|r| s(r, "doc_id") == "new"), "after as_of");
}

fn tk(id: &str, date: &str, msgs: &[(&str, &str, &str)]) -> String {
    let mut t =
        format!("Source: ticket\nSubject: [ALARM] Tidewell {id} alarm\nDate: {date}\n\nAlarm fired.\n\n");
    for (who, ts, x) in msgs {
        t.push_str(&format!("--- {who} @ {ts} (correspondence)\n{x}\n\n"));
    }
    t
}

#[test]
fn class_ticket_state_change_is_a_row() {
    for (m, want) in [
        (
            "Caused by the regional event, same as the last one. Alarm OK since 03:10Z. Resolving.",
            Some("resolved"),
        ),
        (
            "**Resolving as transient.** No customer impact.",
            Some("resolved"),
        ),
        ("Updating Status to Resolved", Some("resolved")),
        ("Closing this ticket.", Some("resolved")),
        ("status: Closed", Some("resolved")),
        (
            "[triage-bot] Pausing after 3 failed runs in a row; next try in roughly 24h.",
            Some("paused"),
        ),
        // near-misses
        ("Will resolve once the fix deploys.", None),
        ("not resolving yet, waiting on the owner", None),
        ("Reopening: the alarm fired again.", None),
        ("Resolving the dependency first, then the alarm.", None),
        ("[triage-bot] Run started.", None),
    ] {
        assert_eq!(transition(m), want, "{m}");
    }
    assert!(asks_transitions("What did tgale close out this week?"));
    assert!(asks_transitions("Which tickets did the triage agent give up on?"));
    assert!(!asks_transitions("Who owns the Tidewell alarm?"));
    for grow in [0usize, 30] {
        let mut f = Fake::default();
        f.doc(
            "t1",
            "2031-01-05",
            &tk(
                "t1",
                "2031-01-05",
                &[(
                    "tgale",
                    "2031-01-05T05:35:39Z",
                    "Alarm OK since 2031-01-04. Resolving.",
                )],
            ),
        );
        f.row(
            "t1",
            "2031-01-05",
            "The Tidewell t1 alarm fired on the gamma stack.",
            "open",
        );
        f.doc(
            "t2",
            "2031-01-05",
            &tk(
                "t2",
                "2031-01-05",
                &[(
                    "triage-agent",
                    "2031-01-05T03:49:46Z",
                    "[triage-bot] Pausing after 3 failed runs in a row; next try in roughly 24h.",
                )],
            ),
        );
        f.row(
            "t2",
            "2031-01-05",
            "The Tidewell t2 alarm fired on the prod stack.",
            "open",
        );
        f.doc(
            "t3",
            "2031-01-05",
            &tk(
                "t3",
                "2031-01-05",
                &[(
                    "tgale",
                    "2031-01-05T06:00:00Z",
                    "Looking into it, will resolve once the fix deploys.",
                )],
            ),
        );
        f.row("t3", "2031-01-05", "The Tidewell t3 alarm fired.", "open");
        f.grow(grow);
        let rows = page1(&f, "What did tgale close out over the last day?", "2031-01-06");
        assert!(
            rows.iter().any(|r| s(r, "doc_id") == "t1"
                && s(r, "status") == "done"
                && s(r, "text").contains("tgale resolved")),
            "+{grow}: {rows:?}"
        );
        assert!(
            !rows
                .iter()
                .any(|r| s(r, "doc_id") == "t3" && s(r, "text").contains("resolved (closed)")),
            "+{grow}"
        );
        let rows = page1(
            &f,
            "Which Tidewell tickets did the triage agent give up on?",
            "2031-01-06",
        );
        assert!(
            rows.iter()
                .any(|r| s(r, "doc_id") == "t2" && s(r, "text").contains("paused")),
            "+{grow}: {rows:?}"
        );
    }
}

#[test]
fn class_search_text_fallback_for_ids() {
    let mut f = Fake::default();
    f.doc("k1", "2031-05-02", "Source: ticket\nSubject: qzb alarm\n\n**Potential fixes** (from the analysis in [OrbTicket-47215](https://t.example.com/P1) and [OrbTicket-47216](https://t.example.com/P2)):\n");
    f.row(
        "k2",
        "2031-04-20",
        "The earlier dive in OrbTicket-51804 found 60 errors per hour.",
        "done",
    );
    f.doc(
        "k2",
        "2031-04-20",
        "Source: ticket\nSubject: dive\n\nOrbTicket-51804 found 60 errors\n",
    );
    f.doc("k3", "2031-05-03", "Source: slack\nSubject: chat\n\n--- Rook, Caspian @ 2031-05-03T10:00:00Z\nsee 4417203 for the Saltreed retry change\n");
    let search = |f: &Fake, text: &str| {
        let req = json!({"text": text});
        let r = f.call("facts.search", &req).unwrap();
        search_fallback(f, &req, r)
    };
    for grow in [0usize, 30] {
        let mut g = Fake {
            docs: f.docs.clone(),
            rows: f.rows.clone(),
        };
        g.grow(grow);
        // an id only document text holds: its line, ahead of any relaxed row
        for (q, doc) in [
            ("OrbTicket-47215", "k1"),
            ("OrbTicket-47216", "k1"),
            ("what is OrbTicket-47215", "k1"),
            ("4417203", "k3"),
        ] {
            let r = search(&g, q);
            assert_eq!(r["rows"][0]["doc_id"], doc, "{q} (+{grow}): {r}");
            assert_eq!(r["rows"][0]["kind"], "passage");
            assert!(r["text_fallback"].as_u64().unwrap() >= 1);
        }
        // near-misses: a row holds the id as written; no identifier in the text
        let r = search(&g, "OrbTicket-51804");
        assert!(r.get("text_fallback").is_none(), "held (+{grow})");
        let r = search(&g, "errors per hour");
        assert!(r.get("text_fallback").is_none(), "no id (+{grow})");
    }
}
