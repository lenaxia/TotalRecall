//! Class test of DQ-1 (blind audit #6 W7-08, a DEV set): a question that asks when a period is brings the matched documents' rows that
//! state a period with its dates, though they share no word with it; a question that asks what happens on a day brings the rows dated
//! that day from documents of other days. Near-misses (not a `when` question, a period noun that names a project, a single date, a
//! document the question did not match, a day question that asks something else); a corpus-growth variant (x 0 / 30 unrelated
//! documents with period rows); every page twice, byte-identical. A fake read side; invented names, years 2029-2031.
#![allow(
    clippy::unwrap_used,
    clippy::panic,
    clippy::cast_possible_truncation,
    clippy::too_many_lines,
    clippy::needless_pass_by_value
)] // a test fails by panicking; generated rows
use super::super::*;
use super::{asks_on_day, asks_when_period, is_period};

struct Fake {
    rows: Vec<Value>,
}

impl Api for Fake {
    fn call(&self, op: &str, req: &Value) -> Result<Value, TksError> {
        let lim = req.get("limit").and_then(Value::as_u64).unwrap_or(10) as usize;
        let docs: Option<Vec<String>> = req
            .get("doc")
            .and_then(Value::as_array)
            .map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect());
        let in_docs = |r: &Value| {
            docs.as_ref()
                .is_none_or(|d| d.iter().any(|x| x == s(r, "doc_id")))
        };
        Ok(match op {
            "facts.search" => {
                let words: Vec<String> = terms_of(s(req, "text")).into_iter().map(|(_, st)| st).collect();
                let all = s(req, "match") == "all";
                let mut hits: Vec<(usize, &Value)> = self
                    .rows
                    .iter()
                    .map(|r| {
                        let rw = row_stems(r);
                        (words.iter().filter(|w| rw.contains(*w)).count(), r)
                    })
                    .filter(|(hit, r)| {
                        !words.is_empty() && (if all { *hit == words.len() } else { *hit > 0 }) && in_docs(r)
                    })
                    .collect();
                hits.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| s(a.1, "id").cmp(s(b.1, "id"))));
                let n = hits.len();
                json!({"total": n, "rows": hits.into_iter().take(lim).map(|(_, r)| r.clone()).collect::<Vec<_>>()})
            }
            "commitments.query" => {
                let (a, b) = (s(req, "due_after").to_string(), s(req, "due_before").to_string());
                let out: Vec<Value> = self
                    .rows
                    .iter()
                    .filter(|r| in_docs(r))
                    .filter(|r| {
                        if a.is_empty() && b.is_empty() {
                            docs.is_some()
                        } else {
                            !s(r, "due").is_empty() && s(r, "due") >= a.as_str() && s(r, "due") <= b.as_str()
                        }
                    })
                    .take(lim)
                    .map(|r| {
                        json!({"rec_id": s(r, "id"), "source_doc": s(r, "doc_id"), "doc_date": s(r, "doc_date"), "doc_title": s(r, "doc_title"),
                               "text": s(r, "text"), "quote": s(r, "text"), "kind": s(r, "record_kind"), "status": s(r, "status"),
                               "due": s(r, "due")})
                    })
                    .collect();
                json!({"commitments": out, "total": out.len()})
            }
            _ => json!({"rows": [], "values": [], "matches": [], "commitments": [], "asks": [], "items": []}),
        })
    }
}

fn row(id: &str, doc: &str, doc_date: &str, due: &str, text: &str) -> Value {
    json!({"kind": "commitment", "id": id, "doc_id": doc, "doc_date": doc_date, "doc_title": format!("thread {doc}"), "text": text,
           "status": "planned", "record_kind": "milestone", "due": due, "flags": []})
}

/// (variant, question, the rows of the matched document (the first is the one that must come), expected on page 1)
/// (variant, question, the rows of the matched document (text, due), expected on page 1)
type Case = (
    &'static str,
    &'static str,
    Vec<(&'static str, &'static str)>,
    bool,
);

fn cases() -> Vec<Case> {
    vec![
        (
            "block days the plan works around",
            "When are the block days the Quarry plan has to work around?",
            vec![
                ("Winter change window from 12/21 to 1/1.", "2030-12-21"),
                (
                    "The Quarry plan lands GA around 12/18, limited by the winter window.",
                    "2030-12-18",
                ),
            ],
            true,
        ),
        (
            "change freeze",
            "When is the change freeze for the Larch rollout?",
            vec![
                (
                    "No production changes December 18 through January 4.",
                    "2030-12-18",
                ),
                ("The Larch rollout waits for the freeze to lift.", ""),
            ],
            true,
        ),
        (
            "blackout, ISO dates",
            "When is the Saltash blackout?",
            vec![
                (
                    "Deployments stop from 2030-11-25 to 2030-11-30 for the holiday.",
                    "2030-11-25",
                ),
                ("The Saltash blackout covers every region.", ""),
            ],
            true,
        ),
        (
            "holidays the team plans around",
            "When are the holidays the Fenwick team plans around?",
            vec![
                ("Office closed for the holidays 12/24-12/26.", "2030-12-24"),
                ("The Fenwick team plans its sprint around the break.", ""),
            ],
            true,
        ),
        (
            "shutdown, month names",
            "When will the Pellow shutdown start?",
            vec![
                ("Systems offline from Mar 3 until Mar 5.", "2031-03-03"),
                ("The Pellow shutdown needs a customer notice.", ""),
            ],
            true,
        ),
        (
            "maintenance window",
            "When is the Tidewell maintenance window?",
            vec![
                ("Maintenance runs 4/2 until 4/3 overnight.", "2031-04-02"),
                ("Tidewell maintenance needs two engineers.", ""),
            ],
            true,
        ),
        // near-misses
        (
            "not a when question",
            "Who owns the block days plan for Quarry?",
            vec![
                ("Winter change window from 12/21 to 1/1.", "2030-12-21"),
                ("The Quarry plan for the block days is owned by Ysolde.", ""),
            ],
            false,
        ),
        (
            "a period noun that names a project",
            "When do the Lockdown Project endpoints for Brisk go live?",
            vec![
                ("Office closed for the winter break 12/24-12/26.", "2030-12-24"),
                (
                    "The Brisk endpoints for the Lockdown Project go live with the regional launch.",
                    "",
                ),
            ],
            false,
        ),
        (
            "a single date is no period",
            "When are the block days the Wexcombe plan has to work around?",
            vec![
                ("Winter change window starts 12/21.", "2030-12-21"),
                (
                    "The Wexcombe plan lands GA around 12/18, limited by the block days.",
                    "2030-12-18",
                ),
            ],
            false,
        ),
    ]
}

fn page_ids(p: &Value) -> Vec<String> {
    p["groups"]
        .as_array()
        .into_iter()
        .flatten()
        .flat_map(|g| g["rows"].as_array().cloned().unwrap_or_default())
        .map(|r| r["id"].as_str().unwrap_or("").to_string())
        .collect()
}

fn ask(api: &Fake, q: &str, as_of: &str) -> Value {
    let mut req = Map::new();
    req.insert("question".into(), json!(q));
    req.insert("as_of".into(), json!(as_of));
    recall(api, &req).unwrap()
}

/// DQ-1 (class `a date-anchored question brings rows by their date`).
#[test]
fn class_a_date_anchored_question_brings_rows_by_their_date() {
    for grow in [0usize, 30] {
        for (name, q, rows, want) in cases() {
            let mut all: Vec<Value> = rows
                .iter()
                .enumerate()
                .map(|(i, (t, due))| row(&format!("m{i}"), "sl-20301101-01", "2030-11-01", due, t))
                .collect();
            // another document the question matches, with words of the question and no period
            all.push(row(
                "o1",
                "ms-20301102-01",
                "2030-11-02",
                "",
                &format!("Notes on: {q}"),
            ));
            // growth: documents the question does not match, each with a period row
            for g in 0..grow {
                all.push(row(
                    &format!("g{g:02}"),
                    &format!("tk-2030{g:02}"),
                    "2030-10-01",
                    "2030-10-05",
                    &format!("Ossory rotation {g} runs 10/5 to 10/7."),
                ));
            }
            let api = Fake { rows: all };
            let p = ask(&api, q, "2030-12-01");
            let ids = page_ids(&p);
            if ids.contains(&"m0".to_string()) != want {
                let mut req = Map::new();
                req.insert("question".into(), json!(q));
                req.insert("as_of".into(), json!("2030-12-01"));
                req.insert("debug".into(), json!(true));
                let d = recall(&api, &req).unwrap();
                panic!("{name} (+{grow}): {ids:?} {}", d["debug"]["queries"]);
            }
            assert!(
                !ids.iter().any(|i| i.starts_with('g')),
                "{name} (+{grow}): an unmatched document's period row: {ids:?}"
            );
            assert_eq!(
                p,
                ask(&api, q, "2030-12-01"),
                "{name} (+{grow}): the page is the same twice"
            );
        }
    }
}

/// DQ-1 (class `a date-anchored question brings rows by their date`, the day form).
#[test]
fn class_a_day_question_brings_the_rows_dated_that_day() {
    // (variant, question, expected: the row due that day is on page 1)
    let cases = [
        ("what is due on", "What is due on 3/4?", true),
        ("what happened on, month name", "What happened on March 4?", true),
        (
            "anything planned for",
            "Is anything planned for 3/4 on the Ivel side?",
            true,
        ),
        (
            "what is scheduled around",
            "What is scheduled around March 4th?",
            true,
        ),
        (
            "near-miss: a decision of a dated meeting",
            "What did we decide in the 3/4 sync?",
            false,
        ),
        ("near-miss: a bound, not a day", "What happened since 3/4?", false),
    ];
    for grow in [0usize, 30] {
        let mut all = vec![
            row(
                "d0",
                "em-20310220-01",
                "2031-02-20",
                "2031-03-04",
                "The Ivel report goes out to the leads.",
            ),
            row(
                "d1",
                "em-20310221-01",
                "2031-02-21",
                "2031-03-20",
                "The Pellow audit closes.",
            ),
        ];
        for g in 0..grow {
            all.push(row(
                &format!("g{g:02}"),
                &format!("tk-2031{g:02}"),
                "2031-01-05",
                "2031-01-10",
                &format!("Ossory item {g} closes."),
            ));
        }
        let api = Fake { rows: all };
        for (name, q, want) in cases {
            let p = ask(&api, q, "2031-03-10");
            let ids = page_ids(&p);
            assert_eq!(ids.contains(&"d0".to_string()), want, "{name} (+{grow}): {ids:?}");
            assert!(
                !ids.contains(&"d1".to_string()),
                "{name} (+{grow}): a row of another day: {ids:?}"
            );
            assert_eq!(
                p,
                ask(&api, q, "2031-03-10"),
                "{name} (+{grow}): the page is the same twice"
            );
        }
    }
}

#[test]
fn class_dq_cues() {
    for (q, w) in [
        (
            "When are the block days the Quarry plan has to work around?",
            true,
        ),
        ("When is the code freeze?", true),
        ("when does the change window open", true),
        ("When is Halim back from leave?", false),
        (
            "When do the private endpoints need to be live for QZN318 and the Project Lockdown zones?",
            false,
        ),
        ("When is the on-call playbook due?", false),
        ("Who decided the block days?", false),
    ] {
        assert_eq!(asks_when_period(q), w, "{q}");
    }
    for (q, w) in [
        ("What is due on 12/21?", true),
        ("What happened on Monday?", true),
        ("Who owns the 12/21 plan?", false),
    ] {
        assert_eq!(asks_on_day(q), w, "{q}");
    }
    for (t, w) in [
        ("Winter change window from 12/21 to 1/1.", true),
        ("Block days run November 23 through December 3.", true),
        (
            "The planned cutover falls squarely inside the block days 11/18-12/3.",
            true,
        ),
        ("Launch on 1/24 at low confidence, or 2/7 at medium.", false),
        ("Version 1.2-1.3 ships.", false),
    ] {
        assert_eq!(is_period(&json!({"text": t})), w, "{t}");
    }
}
