#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::cast_possible_truncation,
    clippy::needless_pass_by_value,
    clippy::assert_is_empty
)] // a test fails by panicking
use super::*;
use std::sync::Mutex;

/// A fake read side: canned search rows filtered by word, one entity, an owner history, one flagged document.
struct Fake {
    rows: Vec<Value>,
    seen: Mutex<Vec<String>>,
}

impl Fake {
    fn new() -> Self {
        let row = |id: &str, doc: &str, date: &str, text: &str, status: &str| {
            json!({"kind": "commitment", "id": id, "doc_id": doc, "doc_date": date, "doc_title": format!("title {doc}"),
                   "text": text, "summary": text, "status": status, "record_kind": "action", "owner_surface": "Ana", "flags": [], "score": 1.0})
        };
        Self {
            rows: vec![
                row(
                    "r1",
                    "d1",
                    "2026-03-01",
                    "Ana to migrate the billing queue to the new cluster",
                    "open",
                ),
                {
                    let mut r = row(
                        "r2",
                        "d2",
                        "2026-03-09",
                        "Ana finished the migration of the billing queue to the new cluster",
                        "done",
                    );
                    r["flags"] = json!(["possible_hr"]);
                    r
                },
                row(
                    "r3",
                    "d3",
                    "2026-02-01",
                    "Weekly lunch moved to Thursday",
                    "planned",
                ),
                json!({"kind": "fact", "id": "f1", "doc_id": "d4", "doc_date": "2026-01-05", "doc_title": "title d4", "text": "Ana owns Orbit",
                       "subject": "Orbit", "predicate": "owns", "object": "Ana", "flags": []}),
            ],
            seen: Mutex::new(Vec::new()),
        }
    }
}

impl Api for Fake {
    fn call(&self, op: &str, req: &Value) -> Result<Value, TksError> {
        self.seen.lock().unwrap().push(op.to_string());
        match op {
            "facts.search" => {
                let words = content_words(s(req, "text"));
                let all = s(req, "match") == "all";
                let doc = req
                    .get("doc")
                    .and_then(Value::as_array)
                    .and_then(|a| a.first())
                    .and_then(Value::as_str);
                let since = s(req, "since");
                let rows: Vec<Value> = self
                    .rows
                    .iter()
                    .filter(|r| {
                        let rw = content_words(&format!("{} {}", s(r, "text"), s(r, "subject")));
                        let hit = words.iter().filter(|w| rw.contains(*w)).count();
                        (if all {
                            hit == words.len() && hit > 0
                        } else {
                            hit > 0
                        }) && doc.is_none_or(|d| d == s(r, "doc_id"))
                            && s(r, "doc_date") >= since
                    })
                    .cloned()
                    .collect();
                let n = rows.len();
                let lim = req.get("limit").and_then(Value::as_u64).unwrap_or(10) as usize;
                Ok(
                    json!({"query": s(req, "text"), "total": n, "rows": rows.into_iter().take(lim).collect::<Vec<_>>()}),
                )
            }
            "entities.search" => Ok(if s(req, "text") == "Orbit" {
                json!({"matches": [{"entity": {"entity_id": "orbit", "name": "Orbit"}, "score": 1.0}]})
            } else {
                json!({"matches": []})
            }),
            "facts.history" => Ok(
                json!({"changes": [{"fact_id": "h1", "doc_id": "d5", "changed_on": "2026-02-10", "doc_title": "title d5",
                "quote": "Orbit moves from Ana to Bo.", "old_name": "Ana", "new_name": "Bo", "subject_name": "Orbit"}]}),
            ),
            "documents.get" => Ok(json!({"document": {"possible_hr": s(req, "doc_id") == "d5"}})),
            "commitments.asks" => Ok(json!({"asks": []})),
            "documents.list" => Ok(
                if s(req, "date_from") <= "2026-11-19" && s(req, "date_to") >= "2026-11-19" {
                    json!({"items": [
                    {"doc_id": "m1", "date": "2026-11-19", "title": "Meeting summary: Harbor weekly sync", "source_type": "meeting-summary", "kind": "STT_SUMMARY"},
                    {"doc_id": "m2", "date": "2026-11-19", "title": "Meeting summary: Lantern standup", "source_type": "meeting-summary", "kind": "STT_SUMMARY"},
                    {"doc_id": "e1", "date": "2026-11-20", "title": "Re: Lantern budget", "source_type": "email", "kind": "RAW_TRANSCRIPT"}]})
                } else {
                    json!({"items": []})
                },
            ),
            "commitments.query" => Ok(if s(req, "doc") == "m2" {
                json!({"commitments": [{"rec_id": "c9", "kind": "action", "text": "Bo to file the capacity request", "status": "open",
                       "source_doc": "m2", "doc_date": "2026-11-19", "doc_title": "Meeting summary: Lantern standup", "quote": "Bo will file it",
                       "owner_surface": "Bo", "flags": []}]})
            } else {
                json!({"commitments": []})
            }),
            // a staged subject the question names by its first word only (no registered entity)
            SUBJECTS_OP => Ok(
                if s(req, "text").to_lowercase() == "kestrel-2" && s(req, "predicate") == "target_date" {
                    json!({"rows": [{"subject": "Kestrel-2 rollout", "kind": "staged", "n": 2},
                                {"subject": "Kestrel-20 cleanup", "kind": "staged", "n": 1}]})
                } else {
                    json!({"rows": []})
                },
            ),
            "facts.ask" => Ok(if s(req, "subject") == "Kestrel-2 rollout" {
                json!({"slot": "Kestrel-2 rollout|target_date", "subject_resolution": {"surface": "Kestrel-2 rollout", "name": null},
                       "values": [
                         {"value": "2026-06-03", "valid_from": "2026-04-01", "role": "unconfirmed", "fact_id": "k2", "source_doc": "d7.md",
                          "doc_date": "2026-05-27", "doc_title": "title d7", "quote": "| Prod 6/3/2026 |", "flags": ["unconfirmed"]},
                         {"value": "2026-01-23", "valid_from": "2025-10-31", "role": "unconfirmed", "fact_id": "k1", "source_doc": "d5.md",
                          "doc_date": "2025-11-02", "doc_title": "title d5", "quote": "launch 1/23/2026", "flags": ["unconfirmed"],
                          "stated_on": {"date": "2025-10-31", "raw": "Late 2025"}}],
                       "unconfirmed": [{"fact_id": "k2", "qualifiers": ["milestone=prod"]}]})
            } else {
                json!({"status": "NO_EVIDENCE", "values": []})
            }),
            _ => Err(TksError::new(ErrorCode::InvalidRequest, "unexpected")),
        }
    }
}

fn req(v: Value) -> Map<String, Value> {
    v.as_object().cloned().unwrap()
}

/// Every row of a page: the answer rows, then each group's rows with the group's document.
fn ev(r: &Value) -> Vec<Value> {
    let mut out: Vec<Value> = r["answer"].as_array().cloned().unwrap_or_default();
    for g in r["groups"].as_array().into_iter().flatten() {
        for x in g["rows"].as_array().into_iter().flatten() {
            let mut x = x.clone();
            x["doc_id"] = g["doc_id"].clone();
            out.push(x);
        }
    }
    out
}

#[test]
fn terms_drop_question_words_and_stem() {
    let t = terms_of("Who owns the billing queues now?");
    let w: Vec<&str> = t.iter().map(|(w, _)| w.as_str()).collect();
    assert_eq!(w, ["owns", "billing", "queues"]);
    assert_eq!(t[2].1, "queu");
}

#[test]
fn spans_are_capitalised_runs_and_ids() {
    assert_eq!(
        spans("Who runs Orbit Prime and RV-12 for Bo?"),
        ["Orbit Prime", "RV-12", "Bo"]
    );
    assert!(spans("What is due?").is_empty());
}

#[test]
fn date_spans_are_not_entity_spans() {
    assert!(is_date_span("February 2025"));
    assert!(is_date_span("Dec 12"));
    assert!(is_date_span("Monday"));
    assert!(!is_date_span("Orbit"));
    assert!(!is_date_span("2025"));
    assert!(!is_date_span("March Gateway"));
    assert_eq!(
        spans("What did Ana ask me for in February 2025?"),
        vec!["Ana".to_string()]
    );
}

#[test]
fn intent_reads_generic_cues() {
    let i = intent_of("When did the billing target date slip?");
    assert!(i.date && !i.owner && !i.asks);
    assert!(intent_of("What does Ana need from me?").asks);
    assert!(intent_of("Who has owned Orbit over time?").owner);
}

#[test]
fn recall_merges_cites_and_links_later_rows() {
    let f = Fake::new();
    let r = recall(
        &f,
        &req(json!({"question": "Where are we on the billing queue migration?", "limit": 5})),
    )
    .unwrap();
    let ev = ev(&r);
    assert!(!ev.is_empty());
    let open = ev.iter().find(|e| e["id"] == "r1").expect("the open item");
    assert_eq!(
        open["claim"],
        "Ana to migrate the billing queue to the new cluster"
    );
    assert_eq!(open["owner"], "Ana");
    let later = open["later"].as_array().expect("later rows");
    assert_eq!(later[0]["id"], "r2");
    assert!(
        later[0]["flags"]
            .as_array()
            .unwrap()
            .iter()
            .any(|x| x == "possible_hr")
    );
    // the title once, in its document's group; the row shown as `later` is shown again on its own only because it is the newest
    // matching document's best row (R6-1), once, in that document's group
    assert!(
        r["groups"]
            .as_array()
            .unwrap()
            .iter()
            .any(|g| g["doc_id"] == "d1" && g["title"].is_string())
    );
    assert_eq!(ev.iter().filter(|e| e["id"] == "r2").count(), 1);
    let d2 = r["groups"]
        .as_array()
        .unwrap()
        .iter()
        .find(|g| g["doc_id"] == "d2")
        .expect("the newest document's group");
    assert_eq!(d2["rows"][0]["id"], "r2");
    let text = render(&r);
    assert!(text.contains("later: [action/done] 2026-03-09 d2"), "{text}");
    assert!(text.contains("== d1 "), "{text}");
    // the page is raised to the floor
    assert_eq!(r["page"]["limit"], MIN_LIMIT);
    assert_eq!(r["page"]["asked"], 5);
    // read operations only
    let ops = f.seen.lock().unwrap().clone();
    // (D3F-2: the read sources come from the one table, so a new source needs no edit here)
    assert!(ops.iter().all(|o| {
        [
            "facts.search",
            "entities.search",
            "facts.history",
            "documents.get",
            "commitments.asks",
        ]
        .contains(&o.as_str())
            || crate::is_read_source(o)
    }));
}

#[test]
fn recall_adds_the_owner_history_of_a_named_entity() {
    let f = Fake::new();
    let r = recall(
        &f,
        &req(json!({"question": "Who has owned Orbit over time?", "debug": true})),
    )
    .unwrap();
    // a history row is answer-shaped: it is in `answer`, before the groups
    let h = r["answer"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["kind"] == "history")
        .expect("history row");
    assert_eq!(h["change"]["new_name"], "Bo");
    // HR-0: a document's `possible_hr` (which the catalogue never reports any more) adds no flag
    assert!(h.get("flags").is_none());
    assert_eq!(r["debug"]["entities"][0]["entity_id"], "orbit");
}

#[test]
fn recall_refuses_bad_requests() {
    let f = Fake::new();
    assert!(recall(&f, &req(json!({}))).is_err());
    assert!(recall(&f, &req(json!({"question": "x", "limit": 0}))).is_err());
    assert!(recall(&f, &req(json!({"question": "x", "limit": 41}))).is_err());
    assert!(recall(&f, &req(json!({"question": "x", "bogus": 1}))).is_err());
}

#[test]
fn lean_search_keeps_what_an_answer_needs() {
    let full = json!({"query": "q", "parsed": {"units": []}, "match": "auto", "total": 3, "offset": 0, "truncated": true, "rows": [
        {"kind": "commitment", "id": "a", "score": 3.0, "doc_id": "d1", "doc_title": "T", "doc_date": "2026-01-02", "date": "2026-01-02",
         "text": "x", "summary": "x", "quote": "x said", "matched": {"units": ["q"]}, "status": "open", "due": null, "owner_surface": "Bo",
         "owner_entity_id": null, "flags": ["possible_hr"], "complete": true}]});
    let l = lean_search(&full);
    assert!(l.get("parsed").is_none());
    assert_eq!(l["next_offset"], 1);
    let row = &l["rows"][0];
    assert_eq!(row["owner"], "Bo");
    assert_eq!(row["quote"], "x said");
    assert!(row.get("summary").is_none() && row.get("score").is_none() && row.get("due").is_none());
    assert_eq!(l["docs"]["d1"], "T");
    let t = render_search(&l);
    assert!(
        t.contains("- [commitment/open] 2026-01-02 d1 (owner Bo): x {possible_hr}"),
        "{t}"
    );
}

#[test]
fn recall_puts_the_newest_value_of_a_staged_slot_first() {
    let f = Fake::new();
    let r = recall(
        &f,
        &req(
            json!({"question": "what is the current launch target for Kestrel-2", "limit": 5, "debug": true}),
        ),
    )
    .unwrap();
    // no registered entity: the slot is found through the staged subject that holds the question's id-like word as a whole word
    assert_eq!(r["debug"]["entities"], json!([]));
    assert_eq!(r["debug"]["slots"][0]["subject"], "Kestrel-2 rollout");
    let top = &r["answer"][0];
    assert_eq!(top["kind"], "slot");
    assert_eq!(top["object"], "2026-06-03");
    assert_eq!(top["doc_id"], "d7");
    let h = top["history"].as_array().unwrap();
    assert_eq!(h.len(), 2);
    assert_eq!(h[0]["qualifiers"], "milestone=prod");
    assert_eq!(h[1]["stated_on"], "2025-10-31");
    // HR-0: a document's `possible_hr` (which the catalogue never reports any more) adds no flag
    assert_eq!(h[1]["flags"], json!(["unconfirmed"]));
    assert!(ev(&r).len() <= MIN_LIMIT);
    let t = render(&r);
    assert!(
        t.contains("    value 2026-01-23 stated 2025-10-31 (\"Late 2025\") [unconfirmed] 2025-11-02 d5"),
        "{t}"
    );
}

#[test]
fn a_question_about_a_past_time_asks_no_slot() {
    let f = Fake::new();
    let r = recall(
        &f,
        &req(json!({"question": "what launch target did Kestrel-2 have in March 2025", "debug": true})),
    )
    .unwrap();
    assert_eq!(r["debug"]["slots"], json!([]));
    assert!(!f.seen.lock().unwrap().iter().any(|o| o == "facts.ask"));
}

fn day(s: &str) -> NaiveDate {
    NaiveDate::parse_from_str(s, "%Y-%m-%d").unwrap()
}

#[test]
fn question_day_reads_one_date_and_refuses_bounds_and_ranges() {
    let today = day("2026-12-18"); // a Friday
    let q = |x: &str| question_day(x, today).map(|d| d.to_string());
    assert_eq!(
        q("What did Bo pick up at the Nov 19 standup?").as_deref(),
        Some("2026-11-19")
    );
    assert_eq!(q("the 12/10 retro").as_deref(), Some("2026-12-10"));
    assert_eq!(q("the sync on December 15, 2025").as_deref(), Some("2025-12-15"));
    // a year-less date is read in the year that puts it nearest today
    assert_eq!(q("the January 5 review").as_deref(), Some("2027-01-05"));
    assert_eq!(
        q("my action item from Monday's standup").as_deref(),
        Some("2026-12-14")
    );
    assert_eq!(q("last Friday's meeting").as_deref(), Some("2026-12-11"));
    assert_eq!(q("what was decided yesterday").as_deref(), Some("2026-12-17"));
    assert_eq!(q("What happened on the ticket after Dec 7?"), None);
    assert_eq!(q("As of July 4, 2026, who owned it?"), None);
    assert_eq!(q("pushed out between December 1, 2024 and March 31, 2025"), None);
    assert_eq!(q("what happened in March 2025"), None);
}

#[test]
fn a_dated_question_anchors_the_document_of_that_day() {
    let f = Fake::new();
    let r = recall(
        &f,
        &req(json!({"question": "Which action items came out of the Lantern standup on November 19?", "as_of": "2026-12-01", "debug": true})),
    )
    .unwrap();
    assert_eq!(
        r["debug"]["anchor"],
        json!([{"doc_id": "m2", "date": "2026-11-19"}])
    );
    assert!(ev(&r).iter().any(|e| e["id"] == "c9"), "{r}");
    // no date: no anchor
    let r = recall(
        &f,
        &req(json!({"question": "Which action items came out of the Lantern standup?", "debug": true})),
    )
    .unwrap();
    assert_eq!(r["debug"]["anchor"], json!([]));
}

#[test]
fn the_current_value_stays_first_as_the_corpus_grows() {
    // more and more rows that share the question's words, newer than the slot's newest value, never push the slot's answer down
    for n in [0usize, 10, 40, 120] {
        let mut f = Fake::new();
        for i in 0..n {
            f.rows.push(json!({"kind": "commitment", "id": format!("g{i}"), "doc_id": format!("g{i}"), "doc_date": "2026-12-01",
                "doc_title": "growth", "text": format!("current launch target for Kestrel-2 was discussed again, note {i}"),
                "status": "open", "record_kind": "milestone", "due": "2026-01-23", "flags": []}));
        }
        let r = recall(
            &f,
            &req(json!({"question": "what is the current launch target for Kestrel-2"})),
        )
        .unwrap();
        let top = &r["answer"][0];
        assert_eq!(top["kind"], "slot", "n={n}");
        assert_eq!(top["object"], "2026-06-03", "n={n}");
    }
}

#[test]
fn a_plain_slot_question_gets_the_slot_answer_first() {
    let f = Fake::new();
    let r = recall(
        &f,
        &req(json!({"question": "when is the launch target for Kestrel-2"})),
    )
    .unwrap();
    assert_eq!(r["answer"][0]["kind"], "slot");
}

#[test]
fn a_span_of_question_words_names_no_slot_subject() {
    let f = Fake::new();
    let r = recall(
        &f,
        &req(json!({"question": "How did the ECD slip on the cleanup?", "debug": true})),
    )
    .unwrap();
    assert_eq!(r["debug"]["slots"], json!([]));
    assert!(!f.seen.lock().unwrap().iter().any(|o| o == SUBJECTS_OP));
}

/// A store with `n` rows of one item kind across documents, each `len` characters long, newer documents later.
fn many(n: usize, len: usize) -> Fake {
    let mut f = Fake::new();
    for i in 0..n {
        // words of its own, so no two rows are near-duplicates
        let filler = (0..=len / 6).fold(String::new(), |mut a, j| {
            let _ = write!(a, "t{i}x{j} ");
            a
        });
        f.rows.push(json!({"kind": "commitment", "id": format!("m{i}"), "doc_id": format!("doc{}", i % 7),
            "doc_date": format!("2026-04-{:02}", 1 + i % 7), "doc_title": format!("title doc{}", i % 7),
            "text": clip(&format!("billing queue migration step {i} {filler}"), len), "quote": format!("step {i} was noted"),
            "status": if i % 3 == 0 { "done" } else { "open" }, "record_kind": "action", "flags": []}));
    }
    f
}

#[test]
fn a_small_limit_is_raised_and_the_page_is_cut_by_bytes() {
    // short rows: the floor of 20 rows fits easily
    let f = many(60, 80);
    let r = recall(
        &f,
        &req(json!({"question": "billing queue migration", "limit": 6})),
    )
    .unwrap();
    assert_eq!(r["page"]["limit"], MIN_LIMIT);
    assert_eq!(ev(&r).len(), MIN_LIMIT, "{}", r["page"]);
    // long rows: the page stops at the byte budget, whatever the limit
    let f = many(60, 320);
    let r = recall(
        &f,
        &req(json!({"question": "billing queue migration", "limit": 40})),
    )
    .unwrap();
    let text = render(&r);
    let size = text.len() + index(&r).to_string().len();
    assert!(size <= PAGE_BYTES, "{size}");
    assert!(ev(&r).len() < 40 && r["page"]["more"] == true, "{}", r["page"]);
    // the default page takes more rows than the old default of 12 in the same bytes
    let f = many(60, 160);
    let r = recall(&f, &req(json!({"question": "billing queue migration"}))).unwrap();
    assert!(ev(&r).len() >= 20, "{}", r["page"]);
}

#[test]
fn groups_give_each_document_once_with_a_summary_and_newest_rows_first() {
    let mut fake = Fake::new();
    let mut row = |id: &str, day: &str, status: &str, kind: &str, words: &str| {
        fake.rows.push(json!({"kind": "commitment", "id": id, "doc_id": "t1", "doc_date": "2026-05-01", "date": day,
            "doc_title": "ticket t1", "text": format!("ledger export {words}"), "quote": format!("the ledger export {words}"),
            "status": status, "record_kind": kind, "flags": []}));
    };
    row("a", "2026-04-20", "open", "action", "retry queued alpha");
    row("b", "2026-04-28", "done", "event", "nightly finished beta");
    row("c", "2026-04-24", "open", "risk", "gamma flagged slowly");
    fake.rows.push(json!({"kind": "document", "id": "t1", "doc_id": "t1", "doc_date": "2026-05-01", "doc_title": "ticket t1",
        "text": "ticket t1 ledger export retry", "flags": []}));
    let page = recall(&fake, &req(json!({"question": "ledger export"}))).unwrap();
    let g = page["groups"]
        .as_array()
        .unwrap()
        .iter()
        .find(|g| g["doc_id"] == "t1")
        .unwrap();
    let ids: Vec<&str> = g["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| x["id"].as_str().unwrap())
        .collect();
    // the document row is the header; the rows newest first by their own day
    assert_eq!(ids, ["b", "c", "a"], "{g}");
    assert_eq!(g["title"], "ticket t1");
    assert!(
        g["summary"].as_str().unwrap().contains("1 event (done)")
            && g["summary"]
                .as_str()
                .unwrap()
                .contains("dated 2026-04-20..2026-04-28"),
        "{g}"
    );
    // a row's own day is kept when it is not the document's; a quote that only restates the claim is dropped
    assert_eq!(g["rows"][0]["event_date"], "2026-04-28");
    assert!(g["rows"][0].get("quote").is_none());
    let text = render(&page);
    assert!(text.contains("== t1 2026-05-01 \"ticket t1\": "), "{text}");
    assert!(
        text.contains("- [event/done] (on 2026-04-28): ledger export nightly finished beta"),
        "{text}"
    );
    // the structured index names the rows, the claims are in the text only
    let idx = index(&page);
    let ig = idx["groups"]
        .as_array()
        .unwrap()
        .iter()
        .find(|g| g["doc_id"] == "t1")
        .unwrap();
    assert_eq!(ig["rows"][0]["id"], "b");
    assert!(ig["rows"][0].get("claim").is_none() && ig.get("title").is_none());
}

#[test]
fn a_quote_in_other_words_is_kept() {
    assert!(restates(
        "Ana will migrate the queue",
        "Ana to migrate the billing queue to the new cluster"
    ));
    assert!(!restates(
        "I am OOO till January 3",
        "Ana is out of the office until January 3"
    ));
}

/// MS-1 (class `a meeting row shows its section when the claim does not say it`): the stored label of a commitment or ask row is on
/// the row (and its text line) when the claim and subject leave some of its words out; a label the claim already holds, a row with
/// no label, and a fact row stay as they were.
#[test]
fn class_a_meeting_row_shows_its_section_when_the_claim_does_not_say_it() {
    let secs: Secs = [
        ("c1", "Quarry and Tidewell risk detectors goal"),
        ("c2", "Brisk canary goal"),
        ("c3", "Saltash migration (yellow)"),
        ("a1", "Fenwick dashboard review"),
        ("f1", "Larch program"),
    ]
    .into_iter()
    .map(|(k, v)| (k.to_string(), v.to_string()))
    .collect();
    let both = (Meta::new(), secs);
    // (variant, row, expected label)
    let cases: Vec<(&str, Value, Option<&str>)> = vec![
        (
            "claim leaves the topic out",
            json!({"kind": "commitment", "id": "c1", "doc_id": "ms-2030", "text": "The Pellow teams committed to finish the reference set by March 16th."}),
            Some("Quarry and Tidewell risk detectors goal"),
        ),
        (
            "subject leaves part out",
            json!({"kind": "commitment", "id": "c3", "doc_id": "ms-2030", "text": "The Ivel callers have a week to answer.", "subject": "Saltash"}),
            Some("Saltash migration (yellow)"),
        ),
        (
            "an ask row",
            json!({"kind": "ask", "id": "a1", "doc_id": "ms-2031", "text": "Add an alarm for the latency spikes."}),
            Some("Fenwick dashboard review"),
        ),
        (
            "claim already says it",
            json!({"kind": "commitment", "id": "c2", "doc_id": "ms-2030", "text": "The Brisk canary goal is green after the soak."}),
            None,
        ),
        (
            "subject says it",
            json!({"kind": "commitment", "id": "c2", "doc_id": "ms-2030", "text": "It is green.", "subject": "Brisk canary goal"}),
            None,
        ),
        (
            "no stored label",
            json!({"kind": "commitment", "id": "c9", "doc_id": "ms-2030", "text": "Rerun the builds on Friday."}),
            None,
        ),
    ];
    for (name, row, want) in cases {
        let mut docs = Map::new();
        let e = evidence_row(&row, &both, &mut docs);
        assert_eq!(e.get(SECTION_KEY).and_then(Value::as_str), want, "{name}");
        let line = page::row_line_for_test(&Value::Object(e));
        assert_eq!(line.contains("section: "), want.is_some(), "{name}: {line}");
    }
}

/// D3F-2 (class `a read source is listed once`, debt-pass3 Q2-1): every `recall.*` pseudo-operation the crate names is in
/// [`crate::READ_SOURCES`] exactly once, so `Backed` serves it, `tks mcp` opens it read-only and the tests allow it, from that one
/// list. Variants: every `*_OP` constant of every source file (scanned from the source, so a new constant fails here until it is
/// listed). Near-misses that are not read sources: the dispatcher's reads, the MCP entry and its render keys, unknown names.
#[test]
fn class_read_source_listed_once() {
    let files = [
        include_str!("source.rs"),
        include_str!("about.rs"),
        include_str!("relational.rs"),
        include_str!("lib.rs"),
        include_str!("status.rs"),
        include_str!("conversation.rs"),
        include_str!("namesake.rs"),
        include_str!("xlink.rs"),
        include_str!("newer.rs"),
        include_str!("ours.rs"),
        include_str!("acronym.rs"),
        include_str!("intake.rs"),
    ];
    let re = regex::Regex::new(r#"(?m)^pub const [A-Z_]+_OP: &str = "(recall\.[a-z_]+)";"#).unwrap();
    let mut named: Vec<String> = files
        .iter()
        .flat_map(|f| re.captures_iter(f).map(|c| c[1].to_string()).collect::<Vec<_>>())
        .collect();
    named.sort();
    let mut listed: Vec<String> = crate::READ_SOURCES
        .iter()
        .map(|(n, _)| (*n).to_string())
        .collect();
    listed.sort();
    assert!(named.len() >= 9, "{named:?}");
    assert_eq!(named, listed, "every recall.* constant is a read source, once");
    let mut dedup = listed.clone();
    dedup.dedup();
    assert_eq!(dedup, listed, "no read source is listed twice");
    for n in &named {
        assert!(crate::is_read_source(n), "{n}");
    }
    for near in [
        "facts.search",
        "facts.recall",
        "facts.recall.full",
        "facts.search.lean",
        "commitments.asks",
        "recall",
        "recall.unknown",
        "Recall.terms",
        "",
    ] {
        assert!(!crate::is_read_source(near), "{near}");
    }
}
