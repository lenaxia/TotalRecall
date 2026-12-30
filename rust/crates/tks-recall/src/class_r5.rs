//! Class-level regression test of recall-r5 R5-1 (rust-port-common "CLASS-LEVEL REGRESSION TESTS"): one document whose rows hold
//! every word of the question crowds every search's limit, and a short document holding the question's rarest word and another of its
//! words was never a candidate. A fake read side ranked like the store (more question words first, then the store's order): invented
//! names, years 2029-2031, mail / ticket / meeting / design / chat documents, growth.
#![allow(
    clippy::unwrap_used,
    clippy::panic,
    clippy::cast_possible_truncation,
    clippy::too_many_lines,
    clippy::format_collect,
    clippy::needless_pass_by_value
)] // a test fails by panicking; generated rows
use super::*;

struct Store {
    rows: Vec<Value>,
    /// a slow host: every read takes this long
    delay_ms: u64,
}

impl Api for Store {
    fn call(&self, op: &str, req: &Value) -> Result<Value, TksError> {
        if self.delay_ms > 0 {
            std::thread::sleep(std::time::Duration::from_millis(self.delay_ms));
        }
        if op != "facts.search" {
            return Ok(json!({"rows": [], "values": [], "matches": []}));
        }
        let words: Vec<String> = toks(s(req, "text")).iter().map(|w| stem(w)).collect();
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
                (if all { *hit == words.len() } else { *hit > 0 }) && doc.is_none_or(|d| d == s(r, "doc_id"))
            })
            .collect();
        hits.sort_by_key(|h| std::cmp::Reverse(h.0));
        let n = hits.len();
        let lim = req.get("limit").and_then(Value::as_u64).unwrap_or(10) as usize;
        Ok(
            json!({"total": n, "rows": hits.into_iter().take(lim).map(|(_, r)| r.clone()).collect::<Vec<_>>()}),
        )
    }
}

fn row(id: &str, doc: &str, date: &str, kind: &str, text: &str) -> Value {
    let own: String = (0..3).map(|j| format!(" z{id}q{j}")).collect();
    json!({"kind": "commitment", "id": id, "doc_id": doc, "doc_date": date, "doc_title": format!("{kind} {doc}"),
           "text": format!("{text}{own}"), "status": "open", "record_kind": "event", "flags": []})
}

/// The heavy document (`heavy` rows holding every question word), 60 rows of other documents holding the common words, the short
/// document's row (`short`) last in the store's order, and `grow` unrelated documents.
fn corpus(subj: &str, kind: &str, heavy: usize, short: &str, heavy_date: &str, grow: usize) -> Vec<Value> {
    let mut rows = Vec::new();
    for i in 0..heavy {
        rows.push(row(
            &format!("h{i}"),
            "heavy",
            heavy_date,
            kind,
            &format!("{subj} metrics missing asked fix step {i}"),
        ));
    }
    for i in 0..60 {
        rows.push(row(
            &format!("n{i}"),
            &format!("noise{}", i % 12),
            "2030-02-02",
            "mail",
            &format!("the metrics missing fix of rota {i}"),
        ));
    }
    for i in 0..grow {
        rows.push(row(
            &format!("g{i}"),
            &format!("grow{i}"),
            "2031-01-15",
            "chat",
            &format!("lunch roster week {i} posted"),
        ));
    }
    rows.push(row("s0", "short", "2030-06-07", "chat", short));
    rows
}

fn on_page(p: &Value, doc: &str) -> usize {
    p["groups"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|g| g["doc_id"] == doc)
        .map(|g| g["rows"].as_array().map_or(0, Vec::len))
        .sum()
}

/// R5-1 `class_a_crowded_page_reaches_the_rarest_word`: six subjects in five document kinds, the heavy document older or newer than
/// the short one, with 0 and 30 unrelated documents: the short document's row (the subject, `metrics` and `asked`, worded per variant)
/// is on page 1 and the heavy document keeps its share of it. Near misses: a short row holding the rarest word alone, and a rarest word
/// too common to read whole (more rows than the pool), stay off page 1.
#[test]
fn class_a_crowded_page_reaches_the_rarest_word() {
    let subjects = [
        "Quillon",
        "Marrowfen",
        "Tessivar",
        "Brackwold",
        "Ulvenhart",
        "Corrimax",
    ];
    let kinds = ["ticket", "mail", "meeting", "design", "chat"];
    let shorts = [
        "{S} metrics were asked about after they dropped to zero",
        "asked: {S} metrics feed stopped",
        "{S} metrics stopped; product sign-off asked",
        "the {S} metrics are not yet in the warehouse, asked the team",
        "| {S} metrics | asked |",
        "{S} metrics gap asked of the BI engineer",
    ];
    for (v, subj) in subjects.iter().enumerate() {
        for heavy_date in ["2030-09-09", "2029-04-04"] {
            for grow in [0usize, 30] {
                let short = shorts[v].replace("{S}", subj);
                let st = Store {
                    delay_ms: 0,
                    rows: corpus(subj, kinds[v % kinds.len()], 40, &short, heavy_date, grow),
                };
                let q = format!("Why did the {subj} metrics go missing, and what is being asked to fix it?");
                let p = recall(&st, &req(json!({"question": q}))).unwrap();
                assert!(
                    on_page(&p, "short") >= 1,
                    "v{v} {heavy_date} +{grow}: short document not on page 1"
                );
                assert!(
                    on_page(&p, "heavy") >= DOC_CAP_MAX,
                    "v{v} {heavy_date} +{grow}: heavy document displaced"
                );
            }
        }
        // near miss: the rarest word alone
        let st = Store {
            delay_ms: 0,
            rows: corpus(
                subj,
                "ticket",
                40,
                &format!("{subj} lunch moved"),
                "2030-09-09",
                0,
            ),
        };
        let q = format!("Why did the {subj} metrics go missing, and what is being asked to fix it?");
        let p = recall(&st, &req(json!({"question": q.clone()}))).unwrap();
        assert_eq!(
            on_page(&p, "short"),
            0,
            "v{v}: a row with the rarest word alone was reached"
        );
        // near miss: the rarest word in more rows than the pool holds
        let st = Store {
            delay_ms: 0,
            rows: corpus(
                subj,
                "ticket",
                100,
                &shorts[v].replace("{S}", subj),
                "2030-09-09",
                0,
            ),
        };
        let p = recall(&st, &req(json!({"question": q}))).unwrap();
        assert_eq!(
            on_page(&p, "short"),
            0,
            "v{v}: a common rarest word was read whole"
        );
    }
}

fn req(v: Value) -> Map<String, Value> {
    v.as_object().cloned().unwrap()
}

/// R5-5 `class_recall_page_does_not_depend_on_load`: the same question on the same data gives the same page (rows, order, `cut`)
/// whether every read takes 0, 8 or 25 ms (the 260 ms time budget cut at a point that moved with the load): six question shapes (why,
/// who owns, when is it due, what was decided, what is asked of me, a dated question), with 0 and 30 unrelated documents.
#[test]
fn class_recall_page_does_not_depend_on_load() {
    let subjects = [
        "Quillon",
        "Marrowfen",
        "Tessivar",
        "Brackwold",
        "Ulvenhart",
        "Corrimax",
    ];
    let shapes = [
        "Why did the {S} metrics go missing, and what is being asked to fix it?",
        "Who owns the {S} metrics fix?",
        "When is the {S} metrics fix due?",
        "What was decided about the {S} metrics?",
        "What did they ask me to do about the {S} metrics?",
        "What happened to the {S} metrics on 2030-06-07?",
    ];
    for (v, subj) in subjects.iter().enumerate() {
        for grow in [0usize, 30] {
            let rows = corpus(
                subj,
                "ticket",
                40,
                &format!("{subj} metrics were asked about"),
                "2030-09-09",
                grow,
            );
            let q = shapes[v].replace("{S}", subj);
            let pages: Vec<Value> = [0u64, 8, 25]
                .into_iter()
                .map(|d| {
                    let st = Store {
                        rows: rows.clone(),
                        delay_ms: d,
                    };
                    let mut p = recall(&st, &req(json!({"question": q, "as_of": "2031-02-01"}))).unwrap();
                    p.as_object_mut().unwrap().remove("debug");
                    p
                })
                .collect();
            assert_eq!(pages[0], pages[1], "v{v} +{grow}: 8 ms reads changed the page");
            assert_eq!(pages[0], pages[2], "v{v} +{grow}: 25 ms reads changed the page");
        }
    }
}
