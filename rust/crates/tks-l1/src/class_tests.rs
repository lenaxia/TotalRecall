//! Class-level regression tests (rust-port-common "CLASS-LEVEL REGRESSION TESTS") over EVERY read operation of the dispatcher:
//! cross-cutting invariants that hold for all tools, not one (RAS-4 / RC-8 document flags; RX-11 a row's own date; QF-2 an
//! unknown id writes nothing). Generated workspace: documents of four kinds (meeting notes, ticket thread, mail thread, design
//! doc), facts and commitment rows in each, a claim repeated across documents, flagged documents. Invented names, 2029-2031.
#![allow(
    clippy::format_push_string,
    clippy::too_many_lines,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss,
    clippy::needless_pass_by_value,
    clippy::similar_names,
    clippy::items_after_statements,
    clippy::many_single_char_names,
    clippy::type_complexity,
    clippy::needless_range_loop,
    clippy::assert_is_empty,
    clippy::format_collect,
    clippy::single_match_else
)] // class tests: a test fails by panicking; tables and generated text

use crate::{Dispatcher, OPS};
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, BTreeSet};
use tks_core::ErrorCode;
use tks_engine::facade::Tks;
use tks_store::Store;
use tks_tasks::PassConfig;
use tks_workspace::Workspace;

const HR: &str = "possible_hr";

struct Doc {
    id: &'static str,
    kind: &'static str,
    date: &'static str,
    text: String,
    /// commitment records (quote must be in the text)
    records: Vec<Value>,
}

fn docs() -> Vec<Doc> {
    let shared = "Bram Oyelaran will rotate the staging keys before the vendor audit.";
    vec![
        Doc {
            id: "m1",
            kind: "STT_SUMMARY",
            date: "2030-03-04",
            text: format!("Tamsin weekly sync\nAttendees: Bram Oyelaran, Nell Fisk\n\nCorvid owns the importer.\n\nAction items\n- {shared}\n- Nell Fisk will book the vendor review.\n"),
            records: vec![
                json!({"kind": "action", "text": "Bram rotates the staging keys", "quote": shared, "owner": "Bram Oyelaran", "status": "open"}),
                json!({"kind": "action", "text": "Nell books the vendor review", "quote": "Nell Fisk will book the vendor review.", "owner": "Nell Fisk", "status": "open"}),
            ],
        },
        Doc {
            id: "t1",
            kind: "TICKET",
            date: "2030-03-12",
            text: format!(
                "Source: ticket\nSubject: Corvid importer lag\nDate: 2030-03-12\n\nThe importer lags.\n\n--- quella @ 2030-03-05T09:00:00Z (correspondence)\n{shared}\n\n\
--- nell @ 2030-03-09T10:00:00Z (correspondence)\nWe will run a cleanup job for the stale rows.\n"
            ),
            records: vec![
                json!({"kind": "action", "text": "Bram rotates the staging keys", "quote": shared, "owner": "Bram Oyelaran", "status": "open",
                       "stated_by": "quella", "stated_at": "2030-03-05"}),
                json!({"kind": "action", "text": "cleanup job for stale rows", "quote": "We will run a cleanup job for the stale rows.", "owner": "Nell Fisk",
                       "status": "open", "stated_by": "nell", "stated_at": "2030-03-09"}),
            ],
        },
        Doc {
            id: "e1",
            kind: "EMAIL",
            date: "2030-03-20",
            text: format!(
                "Subject: RE: Halvard cutover\n\n--- Pell, Ansa <ansa@example.net> @ 2030-03-14T10:00:00Z\nHi, {shared}\n\n\
--- Marsh, Quella <qmarsh@example.net> @ 2030-03-20T11:00:00Z\nQuella Marsh will draft the rollback runbook.\nNell, can you confirm the storage budget by Friday?\n"
            ),
            records: vec![
                json!({"kind": "action", "text": "Bram rotates the staging keys", "quote": shared, "owner": "Bram Oyelaran", "status": "open",
                       "stated_by": "Pell, Ansa", "stated_at": "2030-03-14"}),
                json!({"kind": "action", "text": "Quella drafts the rollback runbook", "quote": "Quella Marsh will draft the rollback runbook.",
                       "owner": "Quella Marsh", "status": "open", "stated_by": "Marsh, Quella", "stated_at": "2030-03-20"}),
                json!({"kind": "action", "text": "confirm the storage budget", "quote": "Nell, can you confirm the storage budget by Friday?",
                       "owner": null, "status": "open", "stated_by": "Marsh, Quella", "stated_at": "2030-03-20"}),
            ],
        },
        Doc {
            id: "g1",
            kind: "DESIGN_DOC",
            date: "2030-04-02",
            text: "# Design: Corvid storage tiers\n\nCorvid owns the importer.\n\n| Step | Owner |\n|---|---|\n| Migrate the export job | Quella Marsh |\n".into(),
            records: vec![json!({"kind": "milestone", "text": "Migrate the export job", "quote": "| Migrate the export job | Quella Marsh |",
                                 "owner": "Quella Marsh", "status": "planned"})],
        },
    ]
}

fn open() -> (tempfile::TempDir, Dispatcher) {
    let dir = tempfile::tempdir().unwrap();
    let corpus = dir.path().join("corpus");
    std::fs::create_dir_all(corpus.join("docs")).unwrap();
    let seed = json!({
        "persons": {"bram": {"type": "Person", "name": "Bram Oyelaran", "aliases": ["Bram Oyelaran", "Bram"]},
                    "nell": {"type": "Person", "name": "Nell Fisk", "aliases": ["Nell Fisk", "Nell", "Fisk, Nell", "nfisk"]},
                    "quella": {"type": "Person", "name": "Quella Marsh", "aliases": ["Quella Marsh", "Quella"]}},
        "teams": {"corvid": {"type": "Team", "name": "Corvid", "aliases": ["Corvid"]}},
        "services": {"importer": {"type": "Service", "name": "importer", "aliases": ["importer"]}}});
    std::fs::write(corpus.join("seed.json"), seed.to_string()).unwrap();
    std::fs::write(corpus.join("manifest.json"), "{}").unwrap();
    let mut ws = Workspace::at(
        dir.path().join("t.db"),
        &corpus,
        Some(dir.path().to_path_buf()),
        Some("t"),
    );
    ws.policies.owner = Some("nell".into()); // the reader
    let tks = Tks::open(ws, false).unwrap();
    crate::ops::register(&tks);
    (dir, Dispatcher::new(tks, PassConfig::default(), false))
}

/// The workspace with every document, its facts and its commitment rows; `flagged` documents carry `possible_hr`.
fn workspace(flagged: &[&str]) -> (tempfile::TempDir, Dispatcher) {
    workspace_with(docs(), flagged)
}

fn workspace_with(all: Vec<Doc>, flagged: &[&str]) -> (tempfile::TempDir, Dispatcher) {
    let (dir, mut d) = open();
    for doc in all {
        d.call("poc.ingest_doc", &json!({"text": doc.text, "source": format!("{}.md", doc.id), "date": doc.date, "doc_id": doc.id, "source_type": doc.kind}))
            .or_else(|_| d.call("poc.ingest_doc", &json!({"text": doc.text, "source": format!("{}.md", doc.id), "date": doc.date, "doc_id": doc.id})))
            .unwrap();
        if doc.text.contains("Corvid owns the importer.") {
            let resp = json!({"facts": [{"subject": "corvid", "predicate": "owns", "object": "importer", "object_kind": "entity",
                "assertion_mode": "FORWARD_DECISION", "time_resolution": "EXPLICIT_DATE", "valid_from": doc.date,
                "quote": "Corvid owns the importer.", "qualifiers": {}, "supersedes": null}]});
            d.call("poc.apply_response", &json!({"doc_id": doc.id, "response": resp}))
                .unwrap();
        }
        let meta = json!({"date": doc.date, "type": doc.kind, "file": format!("{}.md", doc.id)});
        let mut stats = tks_engine::commitments::DocStats::default();
        let mut errors = Vec::new();
        d.tks.store.ensure_commitments().unwrap();
        tks_engine::commitments::apply_doc(
            &d.tks.store,
            &d.tks.ws,
            tks_engine::commitments::DocInput {
                id: doc.id,
                meta: &meta,
                text: &doc.text,
            },
            &json!({"records": doc.records}),
            &mut errors,
            &mut stats,
        )
        .unwrap();
        assert!(errors.is_empty(), "{errors:?}");
    }
    // HR-0: a manifest written before the screen was removed still names `possible_hr`; write it as such a manifest would
    if !flagged.is_empty() {
        set_manifest_hr(&d, flagged);
    }
    (dir, d)
}

/// Put `possible_hr` into the manifest entries of `ids` directly (an old manifest; `documents.flag` drops the flag since HR-0).
fn set_manifest_hr(d: &Dispatcher, ids: &[&str]) {
    let path = tks_engine::revisions::manifest_path(&d.tks.ws);
    let mut man = tks_engine::revisions::read_manifest(&d.tks.ws);
    for id in ids {
        let mut e = man
            .get(*id)
            .cloned()
            .unwrap_or_else(|| json!({"file": format!("{id}.md")}));
        e["flags"] = json!([HR]);
        man.insert((*id).to_string(), e);
    }
    std::fs::write(path, tks_engine::revisions::docs::manifest_bytes(&man)).unwrap();
}

/// One request for every read operation (`mutating: false`) the dispatcher serves.
fn read_calls() -> Vec<(&'static str, Value)> {
    vec![
        ("workspace.stats", json!({})),
        ("documents.get", json!({"doc_id": "e1"})),
        ("documents.get", json!({"doc_id": "t1"})),
        ("documents.revisions", json!({"doc_id": "e1"})),
        ("documents.list", json!({})),
        ("documents.list", json!({"with_rows": true})),
        (
            "facts.ask",
            json!({"subject": "importer", "predicate": "owns", "via_object": true}),
        ),
        ("facts.ask", json!({"subject": "corvid", "predicate": "owns"})),
        ("facts.query", json!({"text": "corvid"})),
        ("facts.search", json!({"text": "rotate staging keys"})),
        ("facts.search", json!({"text": "rollback runbook"})),
        ("facts.search", json!({"text": "importer"})),
        ("commitments.query", json!({})),
        ("commitments.query", json!({"include_history": true})),
        ("commitments.query", json!({"group_by": "doc"})),
        ("commitments.asks", json!({"as_of": "2030-04-10"})),
        (
            "commitments.asks",
            json!({"as_of": "2030-04-10", "include_done": true, "include_own": false}),
        ),
        ("entities.get", json!({"entity_id": "bram"})),
        ("entities.get", json!({"entity_id": "quella"})),
        ("entities.get", json!({"entity_id": "corvid"})),
        ("entities.search", json!({"text": "Quella"})),
        ("facts.timeline", json!({"text": "Bram Oyelaran"})),
        ("facts.timeline", json!({"text": "Quella Marsh"})),
        ("facts.timeline", json!({"text": "corvid"})),
        ("facts.history", json!({"view": "owners"})),
        ("facts.history", json!({"view": "slot", "text": "importer"})),
        ("graph.neighbourhood", json!({"entity": "corvid"})),
        ("graph.path", json!({"source": "corvid", "target": "importer"})),
        ("graph.export", json!({})),
        ("clarifications.queue", json!({})),
        ("poc.pending", json!({})),
    ]
}

fn has_flag(o: &Map<String, Value>) -> bool {
    // a document entry or an evidence row says it as `possible_hr: true`, a withheld quote as `quote_withheld`
    if o.get(HR) == Some(&Value::Bool(true)) || o.get("quote_withheld").and_then(Value::as_str) == Some(HR) {
        return true;
    }
    match o.get("flags") {
        Some(Value::Array(a)) => a.iter().any(|f| f == HR),
        Some(Value::String(s)) => s.split(',').any(|f| f.trim() == HR),
        _ => false,
    }
}

/// HR-0 (cross-cutting, every read operation): the `possible_hr` screen is removed, so no answer shows the flag, whatever an old
/// manifest says. A document of each kind (meeting, ticket, mail, design) carries `possible_hr` in the manifest in turn, and two at
/// once: no row, copy, value, history entry or document entry has it in `flags`, as `possible_hr: true`, as `quote_withheld`, or in
/// the text (`[possible_hr]`, `{possible_hr}`), and every row of the document is still served.
#[test]
fn class_no_read_answer_shows_the_retired_hr_flag() {
    let reads: BTreeSet<&str> = OPS.iter().filter(|o| !o.mutating).map(|o| o.name).collect();
    let called: BTreeSet<&str> = read_calls().iter().map(|(op, _)| *op).collect();
    let skipped: BTreeSet<&str> = reads.difference(&called).copied().collect();
    // the read ops this sweep does not call answer no document rows (capabilities, work-queue state, receipts)
    for op in &skipped {
        assert!(
            matches!(
                *op,
                "workspace.capabilities"
                    | "tasks.get"
                    | "tasks.status"
                    | "clarifications.pack"
                    | "registry.events"
                    | "poc.harvest"
                    | "poc.prune_idempotency"
                    | "documents.diff"
            ),
            "read op {op} is not covered by the flag sweep"
        );
    }
    let (_d0, mut plain) = workspace(&[]);
    let baseline: Vec<usize> = read_calls()
        .iter()
        .map(|(op, req)| rows_in(&plain.call(op, req).unwrap()))
        .collect();
    for flagged in [vec!["m1"], vec!["t1"], vec!["e1"], vec!["g1"], vec!["t1", "g1"]] {
        let (_dir, mut d) = workspace(&flagged);
        let mut bad = Vec::new();
        for ((op, req), base) in read_calls().into_iter().zip(&baseline) {
            let got = d.call(op, &req).unwrap_or_else(|e| panic!("{op} {req}: {e:?}"));
            any_hr(&got, op, &mut bad);
            if rows_in(&got) != *base {
                bad.push(format!(
                    "{op}: {} rows, {base} without the old flag (a row was withheld)",
                    rows_in(&got)
                ));
            }
        }
        assert!(
            bad.is_empty(),
            "manifest possible_hr on {flagged:?}:\n{}",
            bad.join("\n")
        );
    }
}

/// HR-0: `documents.flag` / `documents.put` still accept `possible_hr` (old callers, SOP lines) and drop it: after adding it to a
/// document whose rows were read (and cached), every read answers as before, and the manifest does not name it. Each document kind.
#[test]
fn class_adding_the_hr_flag_changes_nothing() {
    for doc in ["m1", "t1", "e1", "g1"] {
        let (_dir, mut d) = workspace(&[]);
        let before: Vec<String> = read_calls()
            .iter()
            .map(|(op, req)| unstamped(d.call(op, req).unwrap()))
            .collect();
        let r = d
            .call("documents.flag", &json!({"doc_id": doc, "add": [HR]}))
            .unwrap();
        assert_eq!(r["document"]["flags"], json!([]), "{r}");
        assert_eq!(r["document"][HR], json!(false), "{r}");
        let man = tks_engine::revisions::read_manifest(&d.tks.ws);
        assert!(
            !man.get(doc).is_some_and(|e| e.to_string().contains(HR)),
            "{doc}: manifest names the flag"
        );
        let after: Vec<String> = read_calls()
            .iter()
            .map(|(op, req)| unstamped(d.call(op, req).unwrap()))
            .collect();
        for (((op, _), b), a) in read_calls().iter().zip(&before).zip(&after) {
            let at = b.chars().zip(a.chars()).take_while(|(x, y)| x == y).count();
            assert_eq!(
                b,
                a,
                "{doc}: {op} changed after adding the retired flag, at {at}: {:?} vs {:?}",
                b.chars()
                    .skip(at.saturating_sub(80))
                    .take(200)
                    .collect::<String>(),
                a.chars()
                    .skip(at.saturating_sub(80))
                    .take(200)
                    .collect::<String>()
            );
        }
    }
}

/// The answer as text without its `stamp` fields.
fn unstamped(mut v: Value) -> String {
    fn walk(v: &mut Value) {
        match v {
            Value::Object(o) => {
                o.remove("stamp");
                o.values_mut().for_each(walk);
            }
            Value::Array(a) => a.iter_mut().for_each(walk),
            _ => {}
        }
    }
    walk(&mut v);
    // an answer that carries JSON as a string keeps its stamp inside the text: blank the hex digits after each `stamp`
    let text = v.to_string();
    let mut out = String::with_capacity(text.len());
    let mut rest = text.as_str();
    while let Some(i) = rest.find("stamp") {
        out.push_str(&rest[..i + 5]);
        rest = &rest[i + 5..];
        let punct = rest.len() - rest.trim_start_matches(['\\', '"', ':']).len();
        out.push_str(&rest[..punct]);
        rest = &rest[punct..];
        rest = rest.trim_start_matches(|c: char| c.is_ascii_hexdigit());
    }
    out.push_str(rest);
    out
}

/// The rows of an answer: objects that name a document.
fn rows_in(v: &Value) -> usize {
    let s = v.to_string();
    s.matches("\"source_doc\"").count() + s.matches("\"doc_id\"").count()
}

fn any_hr(v: &Value, path: &str, out: &mut Vec<String>) {
    match v {
        Value::Object(o) => {
            if has_flag(o) {
                out.push(format!(
                    "{path}: carries the retired flag: {}",
                    Value::Object(o.clone())
                ));
            }
            for (k, x) in o {
                any_hr(x, &format!("{path}.{k}"), out);
            }
        }
        Value::Array(a) => {
            for (i, x) in a.iter().enumerate() {
                any_hr(x, &format!("{path}[{i}]"), out);
            }
        }
        Value::String(s) if s.contains("[possible_hr]") || s.contains("{possible_hr}") => {
            out.push(format!("{path}: text names the retired flag"));
        }
        _ => {}
    }
}

/// RX-11 (every read that dates a row): a commitment row of a thread is dated by the message it was written in (`stated_at`), not by
/// the thread's newest revision: `facts.search` `since` / `until` filter on it and show it as the row's date; a row without
/// `stated_at` keeps its document's date. Each thread row, both bounds, ticket and mail.
#[test]
fn class_a_thread_row_is_dated_by_its_message() {
    let (_dir, mut d) = workspace(&[]);
    // (quote words, document date, message date, the day before, the day after)
    for (text, doc_date, said, before, after) in [
        (
            "cleanup job stale rows",
            "2030-03-12",
            "2030-03-09",
            "2030-03-08",
            "2030-03-10",
        ),
        (
            "rollback runbook",
            "2030-03-20",
            "2030-03-20",
            "2030-03-19",
            "2030-03-21",
        ),
        (
            "rotate staging keys",
            "2030-03-12",
            "2030-03-05",
            "2030-03-04",
            "2030-03-06",
        ),
        (
            "rotate staging keys",
            "2030-03-20",
            "2030-03-14",
            "2030-03-13",
            "2030-03-15",
        ),
    ] {
        let mut rows = |req: Value| -> Vec<Value> {
            let r = d.call("facts.search", &req).unwrap();
            r["rows"]
                .as_array()
                .cloned()
                .unwrap_or_default()
                .into_iter()
                .filter(|x| x["kind"] == "commitment")
                .collect()
        };
        let want_doc = if doc_date == "2030-03-12" { "t1" } else { "e1" };
        let is_it = |x: &Value| {
            x["doc_id"].as_str().map(|s| s.trim_end_matches(".md")) == Some(want_doc)
                && x["date"].as_str().is_some_and(|v| v.starts_with(said))
        };
        // returned as a row, or as a copy (`also`) of the same claim's row
        let shown = |rs: &[Value]| {
            rs.iter()
                .any(|x| is_it(x) || x["also"].as_array().is_some_and(|a| a.iter().any(is_it)))
        };
        let head = |rs: &[Value]| rs.iter().any(is_it);
        assert!(
            shown(&rows(json!({"text": text, "since": said}))),
            "{text}: since {said}"
        );
        assert!(
            shown(&rows(json!({"text": text, "until": said}))),
            "{text}: until {said}"
        );
        assert!(
            !head(&rows(json!({"text": text, "since": after}))),
            "{text}: since the day after"
        );
        if said != doc_date {
            assert!(
                !head(&rows(json!({"text": text, "until": before}))),
                "{text}: until the day before"
            );
        }
    }
    // a row with no message date (meeting notes, design doc) keeps its document's date
    let r = d
        .call(
            "facts.search",
            &json!({"text": "book vendor review", "since": "2030-03-04", "until": "2030-03-04"}),
        )
        .unwrap();
    assert!(
        r["rows"]
            .as_array()
            .unwrap()
            .iter()
            .any(|x| x["kind"] == "commitment"),
        "{r}"
    );
}

/// RX-11 (R5-2, every read that shows a record row's date): a surface page (`entities.get` with `surface`) and `facts.search` give the
/// same row the same date: its message's date (`stated_at`) in a thread, its document's date elsewhere. Ticket, mail (first and last
/// message), meeting notes and a design-doc table row; a surface that names a row in several documents; near-misses where the two
/// documents' dates differ but the row has no message date.
#[test]
fn class_a_row_has_one_date_on_every_read() {
    let (_dir, mut d) = workspace(&[]);
    let mut dated = |req: Value, page: bool| -> Vec<(String, String, String)> {
        let op = if page { "entities.get" } else { "facts.search" };
        let r = d.call(op, &req).unwrap();
        let mut out = Vec::new();
        let mut push = |doc: &str, x: &Value| {
            if x["kind"] == "commitment" {
                out.push((
                    doc.trim_end_matches(".md").to_string(),
                    x["id"].as_str().unwrap_or_default().to_string(),
                    x["date"].as_str().unwrap_or_default().chars().take(10).collect(),
                ));
            }
        };
        if page {
            for g in r["documents"].as_array().cloned().unwrap_or_default() {
                for x in g["rows"].as_array().cloned().unwrap_or_default() {
                    push(g["doc_id"].as_str().unwrap_or_default(), &x);
                }
            }
        } else {
            for x in r["rows"].as_array().cloned().unwrap_or_default() {
                push(x["doc_id"].as_str().unwrap_or_default(), &x);
            }
        }
        out
    };
    // (surface, (document, date) pairs the page must show)
    for (surface, want) in [
        ("cleanup job", vec![("t1", "2030-03-09")]),
        ("rollback runbook", vec![("e1", "2030-03-20")]),
        ("storage budget", vec![("e1", "2030-03-20")]),
        // one claim, three documents: the ticket's and the mail's message dates, the meeting's own date
        (
            "staging keys",
            vec![("t1", "2030-03-05"), ("e1", "2030-03-14"), ("m1", "2030-03-04")],
        ),
        // near-misses: no message date, so the document's date on both reads
        ("vendor review", vec![("m1", "2030-03-04")]),
        ("export job", vec![("g1", "2030-04-02")]),
    ] {
        let page = dated(json!({"surface": surface}), true);
        let search = dated(json!({"text": surface, "limit": 50}), false);
        for (doc, day) in &want {
            assert!(
                page.iter().any(|(d0, _, d1)| d0 == doc && d1 == day),
                "{surface}: the page dates the {doc} row {day}: {page:?}"
            );
        }
        for (doc, id, day) in &page {
            if let Some((_, _, d2)) = search.iter().find(|(d0, i0, _)| d0 == doc && i0 == id) {
                assert_eq!(day, d2, "{surface}: {doc} row {id}: page {day}, search {d2}");
            }
        }
        assert!(
            page.iter()
                .any(|(d0, i0, _)| search.iter().any(|(d1, i1, _)| d0 == d1 && i0 == i1)),
            "{surface}: no row on both reads: {page:?} {search:?}"
        );
    }
}

/// WP3-1 (RX-11, every read that filters commitment records by date): `since` / `until` select a record by its one day, the day
/// of its message (`stated_at`) else its document's, on `facts.search`, `commitments.query` and `facts.history` (decisions);
/// `as_of` bounds what was known, so it selects by the document's observation on `commitments.query`, the entity page and the
/// surface page. Six documents (ticket comments, a mail's first and last message, a chat thread, meeting notes, a design table,
/// a mail decision) whose message days lie 0-19 days before the document, every window over the days that occur, and the
/// unrelated documents of the other class tests as growth. Near misses: records with no message day (meeting, design table)
/// select the same on both rules; a window that ends between a message day and its document's day.
#[test]
fn class_a_record_is_filtered_by_one_date_on_every_read() {
    // (doc id, kind, date, text, [(text, quote, owner, kind, stated_by, stated_at)])
    type R = (
        &'static str,
        &'static str,
        &'static str,
        &'static str,
        Option<&'static str>,
        Option<&'static str>,
    );
    let mine: Vec<(&'static str, &'static str, &'static str, String, Vec<R>)> = vec![
        ("wt1", "TICKET", "2031-02-20",
         "Source: ticket\nSubject: Ostrander feed stalls\n\n--- ilse @ 2031-02-03T09:00:00Z (comment)\nIlse Varga will reindex the ostrander feed.\n\n--- ruan @ 2031-02-11T09:00:00Z (comment)\nRuan Okafor will page the ostrander vendor.\n".into(),
         vec![("Ilse reindexes the ostrander feed", "Ilse Varga will reindex the ostrander feed.", "Ilse Varga", "action", Some("ilse"), Some("2031-02-03")),
              ("Ruan pages the ostrander vendor", "Ruan Okafor will page the ostrander vendor.", "Ruan Okafor", "action", Some("ruan"), Some("2031-02-11"))]),
        ("we1", "EMAIL", "2031-03-02",
         "Subject: RE: Pellucid quotas\n\n--- Varga, Ilse <ilse@example.net> @ 2031-02-12T10:00:00Z\nRuan Okafor will raise the pellucid quota.\n\n--- Okafor, Ruan <ruan@example.net> @ 2031-03-02T11:00:00Z\nIlse Varga will file the pellucid waiver.\n".into(),
         vec![("Ruan raises the pellucid quota", "Ruan Okafor will raise the pellucid quota.", "Ruan Okafor", "action", Some("Varga, Ilse"), Some("2031-02-12")),
              ("Ilse files the pellucid waiver", "Ilse Varga will file the pellucid waiver.", "Ilse Varga", "action", Some("Okafor, Ruan"), Some("2031-03-02"))]),
        ("ws1", "SLACK", "2031-02-27",
         "Source: slack\nChannel: #brackwater\n\n--- Okafor, Ruan @ 2031-02-08T15:00:00Z\nI will rotate the brackwater certs.\n".into(),
         vec![("Ruan rotates the brackwater certs", "I will rotate the brackwater certs.", "Ruan Okafor", "action", Some("Okafor, Ruan"), Some("2031-02-08"))]),
        ("wm1", "STT_SUMMARY", "2031-02-15",
         "Ostrander sync\nAttendees: Ilse Varga, Ruan Okafor\n\nAction items\n- Ilse Varga will draft the ostrander runbook.\n".into(),
         vec![("Ilse drafts the ostrander runbook", "Ilse Varga will draft the ostrander runbook.", "Ilse Varga", "action", None, None)]),
        ("wg1", "DESIGN_DOC", "2031-02-11",
         "# Design: Pellucid shards\n\n| Step | Owner |\n|---|---|\n| Split the pellucid shards | Ruan Okafor |\n".into(),
         vec![("Split the pellucid shards", "| Split the pellucid shards | Ruan Okafor |", "Ruan Okafor", "milestone", None, None)]),
        ("wd1", "EMAIL", "2031-03-10",
         "Subject: Brackwater decision\n\n--- Varga, Ilse <ilse@example.net> @ 2031-02-19T10:00:00Z\nWe decided to retire the brackwater mirror.\n".into(),
         vec![("retire the brackwater mirror", "We decided to retire the brackwater mirror.", "Ilse Varga", "decision", Some("Varga, Ilse"), Some("2031-02-19"))]),
    ];
    let mut all = docs();
    for (id, kind, date, text, recs) in &mine {
        all.push(Doc {
            id,
            kind,
            date,
            text: text.clone(),
            records: recs
                .iter()
                .map(|(t, q, o, k, by, at)| {
                    let mut r = json!({"kind": k, "text": t, "quote": q, "owner": o, "status": if *k == "decision" { "done" } else { "open" }});
                    if let (Some(by), Some(at)) = (by, at) {
                        r["stated_by"] = json!(by);
                        r["stated_at"] = json!(at);
                    }
                    r
                })
                .collect(),
        });
    }
    let (_dir, mut d) = workspace_with(all, &[]);
    // every record of the store: rec_id -> (record day, observation day, kind, quote)
    let rows = d
        .tks
        .store
        .query(
            "SELECT rec_id, stated_at, observed_at, kind, quote FROM commitments",
            &[],
        )
        .unwrap();
    let rec: BTreeMap<String, (String, String, String, String)> = rows
        .iter()
        .map(|r| {
            let g = |k: &str| r.get(k).and_then(Value::as_str).unwrap_or_default().to_string();
            let obs: String = g("observed_at").chars().take(10).collect();
            let st = g("stated_at");
            let iso = st.len() == 10 && st.as_bytes()[4] == b'-' && st.as_bytes()[7] == b'-';
            let day = if iso { st } else { obs.clone() };
            (g("rec_id"), (day, obs, g("kind"), g("quote")))
        })
        .collect();
    let moved = rec.values().filter(|(a, b, _, _)| a != b).count();
    assert!(
        moved >= 7,
        "records whose message day is not their document's: {moved}"
    );
    let mut days: BTreeSet<String> = rec
        .values()
        .flat_map(|(a, b, _, _)| [a.clone(), b.clone()])
        .collect();
    days.insert("2031-02-14".into()); // a day between a message and its document
    let days: Vec<String> = days.into_iter().collect();
    let ids = |v: &Value, key: &str, field: &str| -> BTreeSet<String> {
        v[key]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|x| x[field].as_str().map(str::to_string))
            .collect()
    };
    // what each read shows without a date (copies a read hides stay hidden under any filter)
    let shown_q = ids(
        &d.call("commitments.query", &json!({"limit": 200})).unwrap(),
        "commitments",
        "rec_id",
    );
    let shown_h = ids(
        &d.call("facts.history", &json!({"view": "decisions"})).unwrap(),
        "decisions",
        "rec_id",
    );
    assert!(
        shown_q.len() >= 12 && !shown_h.is_empty(),
        "{shown_q:?} {shown_h:?}"
    );
    let mut bad = Vec::new();
    let mut windows = 0;
    let mut pages = 0;
    for (i, since) in days.iter().enumerate() {
        for until in &days[i..] {
            windows += 1;
            let want = |kind: Option<&str>| -> BTreeSet<String> {
                rec.iter()
                    .filter(|(_, (day, _, k, _))| day >= since && day <= until && kind.is_none_or(|x| x == k))
                    .map(|(id, _)| id.clone())
                    .collect()
            };
            let q = d
                .call(
                    "commitments.query",
                    &json!({"since": since, "until": until, "limit": 200}),
                )
                .unwrap();
            let got = ids(&q, "commitments", "rec_id");
            let w: BTreeSet<String> = want(None).intersection(&shown_q).cloned().collect();
            if got != w {
                bad.push(format!("commitments.query {since}..{until}: {got:?} want {w:?}"));
            }
            let h = d
                .call(
                    "facts.history",
                    &json!({"view": "decisions", "since": since, "until": until}),
                )
                .unwrap();
            let got = ids(&h, "decisions", "rec_id");
            let w: BTreeSet<String> = want(Some("decision")).intersection(&shown_h).cloned().collect();
            if got != w {
                bad.push(format!(
                    "facts.history decisions {since}..{until}: {got:?} want {w:?}"
                ));
            }
            // search collapses copies of one claim to one row: every row it gives is in the window by its day, and it gives one
            // when a record with the word is
            for word in ["ostrander", "pellucid", "brackwater", "staging"] {
                let f = d.call("facts.search", &json!({"text": word, "kind": ["commitment"], "since": since, "until": until, "limit": 200})).unwrap();
                let got: BTreeSet<String> = ids(&f, "rows", "id")
                    .into_iter()
                    .filter(|x| rec.contains_key(x))
                    .collect();
                let out: Vec<&String> = got.iter().filter(|x| !want(None).contains(*x)).collect();
                let any = rec.iter().any(|(id, (day, ..))| {
                    day >= since && day <= until && rec[id].3.to_lowercase().contains(word)
                });
                if !out.is_empty() || got.is_empty() == any {
                    bad.push(format!("facts.search {word} {since}..{until}: {got:?}, outside {out:?}, a record in the window {any}"));
                }
            }
        }
        // as_of: what was known on the day, by the document's observation
        let known: BTreeSet<String> = rec
            .iter()
            .filter(|(_, (_, obs, _, _))| obs <= since)
            .map(|(id, _)| id.clone())
            .collect();
        let q = d
            .call("commitments.query", &json!({"as_of": since, "limit": 200}))
            .unwrap();
        let got = ids(&q, "commitments", "rec_id");
        let known_q: BTreeSet<String> = known.intersection(&shown_q).cloned().collect();
        if got != known_q {
            bad.push(format!(
                "commitments.query as_of {since}: {got:?} want {known_q:?}"
            ));
        }
        for surface in [
            "ostrander feed",
            "pellucid quota",
            "brackwater certs",
            "staging keys",
        ] {
            // a page with nothing known yet is NOT_FOUND
            let Ok(p) = d.call("entities.get", &json!({"surface": surface, "as_of": since})) else {
                continue;
            };
            pages += 1;
            for g in p["documents"].as_array().into_iter().flatten() {
                for x in g["rows"].as_array().into_iter().flatten() {
                    let id = x["id"].as_str().unwrap_or_default();
                    if x["kind"] == "commitment" && rec.contains_key(id) && !known.contains(id) {
                        bad.push(format!(
                            "surface page {surface} as_of {since}: {id} observed {} after it",
                            rec[id].1
                        ));
                    }
                }
            }
        }
    }
    assert!(windows >= 40 && pages >= 20, "{windows} windows, {pages} pages");
    assert!(
        bad.is_empty(),
        "{} failures, first: {}",
        bad.len(),
        bad.iter().take(8).cloned().collect::<Vec<_>>().join("\n")
    );
}

/// WP3-2 (every read that resolves an entity, every provisional kind): a provisional entity is resolved in one place. Its page is the
/// same by its id and by each of its forms (the rows and documents that name any form); every operation that takes a fact subject
/// refuses its id with `NOT_FOUND` naming its forms, instead of matching `anchor:...` as text or answering for nothing. Six
/// provisional entities (acronym with its expansion, login with a display name, pipeline, ticket, work item, channel) named in a
/// meeting, a mail, a ticket, a chat and a design table; a growth variant adds unrelated documents. Near misses: a registry entity
/// keeps its page; an unknown `anchor:` id is refused as unknown on every subject op and not found as a page; a phrase that contains
/// `anchor:` mid-text is searched as text.
#[test]
fn class_a_provisional_entity_resolves_once_on_every_read() {
    // (id, type, name, forms, kind)
    let ents: [(&str, &str, &str, &[&str], &str); 6] = [
        (
            "anchor:acronym:qtm",
            "Service",
            "Quorum Telemetry Mesh",
            &["QTM"],
            "acronym",
        ),
        (
            "anchor:login:pvashti",
            "Person",
            "Pell Vashti",
            &["pvashti", "Vashti, Pell"],
            "login",
        ),
        (
            "anchor:pipeline:larkspurfeed",
            "Service",
            "LarkspurFeed",
            &["larkspur-feed"],
            "pipeline",
        ),
        (
            "anchor:ticket:t740010021",
            "Concept",
            "T740010021",
            &["t740010021"],
            "ticket",
        ),
        (
            "anchor:work_item:ost-880112",
            "Concept",
            "OST-880112",
            &["ost-880112"],
            "work_item",
        ),
        (
            "anchor:channel:ferro-ops",
            "Concept",
            "#ferro-ops",
            &["ferro-ops"],
            "channel",
        ),
    ];
    let texts: Vec<(&str, &str, &str, String, Vec<Value>)> = vec![
        ("pm1", "STT_SUMMARY", "2030-06-03",
         "Larkspur sync\nAttendees: Nell Fisk\n\nAction items\n- Nell Fisk will move QTM alerts to the new pager.\n- Nell Fisk will rerun LarkspurFeed after the patch.\n".into(),
         vec![json!({"kind": "action", "text": "move QTM alerts", "quote": "Nell Fisk will move QTM alerts to the new pager.", "owner": "Nell Fisk", "status": "open"}),
              json!({"kind": "action", "text": "rerun LarkspurFeed", "quote": "Nell Fisk will rerun LarkspurFeed after the patch.", "owner": "Nell Fisk", "status": "open"})]),
        ("pe1", "EMAIL", "2030-06-10",
         "Subject: Quorum Telemetry Mesh capacity\n\n--- Vashti, Pell <pvashti@example.net> @ 2030-06-10T09:00:00Z\nThe Quorum Telemetry Mesh needs two more shards; pvashti will size them.\n".into(),
         vec![json!({"kind": "action", "text": "size the mesh shards", "quote": "The Quorum Telemetry Mesh needs two more shards; pvashti will size them.", "owner": "Pell Vashti", "status": "open",
                     "stated_by": "Vashti, Pell", "stated_at": "2030-06-10"})]),
        ("pt1", "TICKET", "2030-06-12",
         "Source: ticket\nSubject: T740010021 larkspur-feed stalls\n\n--- nell @ 2030-06-12T09:00:00Z (comment)\nThe larkspur-feed stall in T740010021 blocks OST-880112.\n".into(),
         vec![json!({"kind": "blocker", "text": "larkspur-feed stall blocks OST-880112", "quote": "The larkspur-feed stall in T740010021 blocks OST-880112.", "owner": null, "status": "open",
                     "stated_by": "nell", "stated_at": "2030-06-12"})]),
        ("ps1", "SLACK", "2031-01-14",
         "Source: slack\nChannel: #ferro-ops\n\n--- Fisk, Nell @ 2031-01-14T15:00:00Z\nI will post the QTM runbook in #ferro-ops.\n".into(),
         vec![json!({"kind": "action", "text": "post the QTM runbook", "quote": "I will post the QTM runbook in #ferro-ops.", "owner": "Nell Fisk", "status": "open",
                     "stated_by": "Fisk, Nell", "stated_at": "2031-01-14"})]),
        ("pg1", "DESIGN_DOC", "2029-11-20",
         "# Design: Quorum Telemetry Mesh\n\n| Step | Owner |\n|---|---|\n| Shard the QTM ingest for OST-880112 | Pell Vashti |\n".into(),
         vec![json!({"kind": "milestone", "text": "Shard the QTM ingest", "quote": "| Shard the QTM ingest for OST-880112 | Pell Vashti |", "owner": "Pell Vashti", "status": "planned"})]),
    ];
    let subject_ops: [(&str, &str, Value); 8] = [
        ("facts.ask", "subject", json!({"predicate": "owns"})),
        ("facts.timeline", "text", json!({})),
        ("facts.query", "text", json!({})),
        (
            "facts.history",
            "text",
            json!({"view": "slot", "predicate": "owns"}),
        ),
        ("graph.neighbourhood", "entity", json!({})),
        ("graph.path", "source", json!({"target": "corvid"})),
        ("commitments.query", "owner", json!({})),
        ("commitments.query", "subject", json!({})),
    ];
    let mut bad = Vec::new();
    for growth in [0usize, 12] {
        let mut all = docs();
        for (id, kind, date, text, records) in &texts {
            all.push(Doc {
                id,
                kind,
                date,
                text: text.clone(),
                records: records.clone(),
            });
        }
        let filler: Vec<String> = (0..growth).map(|i| format!("pz{i:02}")).collect();
        for (i, id) in filler.iter().enumerate() {
            all.push(Doc {
                id: Box::leak(id.clone().into_boxed_str()),
                kind: "STT_SUMMARY",
                date: "2030-08-01",
                text: format!("Gorse review {i}\n\nThe gorse ledger was reconciled for week {i}.\n"),
                records: vec![],
            });
        }
        let (dir, mut d) = workspace_with(all, &[]);
        let ev_dir = dir.path().join("corpus").join("anchors").join("events");
        std::fs::create_dir_all(&ev_dir).unwrap();
        let entities: Vec<Value> = ents
            .iter()
            .map(|(id, ty, name, forms, kind)| {
                let mut aliases = vec![json!(name)];
                aliases.extend(forms.iter().map(|f| json!(f)));
                json!({"entity_id": id, "type": ty, "name": name, "kinds": [kind], "aliases": aliases, "docs": ["pm1", "pe1", "pt1", "ps1", "pg1"], "evidence": []})
            })
            .collect();
        std::fs::write(
            ev_dir.join("anc-000000000000000000wp32.json"),
            json!({"event_id": "anc-000000000000000000wp32", "created_at": "2031-02-01T00:00:00Z", "entities": entities, "aliases": []}).to_string(),
        )
        .unwrap();
        let page = |d: &mut Dispatcher,
                    args: Value|
         -> Result<(BTreeSet<String>, BTreeSet<String>, Value), String> {
            let p = d.call("entities.get", &args).map_err(|e| format!("{e:?}"))?;
            let docs: BTreeSet<String> = p["documents"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|g| g["doc_id"].as_str().map(str::to_string))
                .collect();
            let rows: BTreeSet<String> = p["documents"]
                .as_array()
                .into_iter()
                .flatten()
                .flat_map(|g| g["rows"].as_array().cloned().unwrap_or_default())
                .filter(|r| r.get("variant").is_none())
                .filter_map(|r| r["id"].as_str().map(str::to_string))
                .collect();
            Ok((docs, rows, p["provisional"]["entity_id"].clone()))
        };
        for (id, _, name, forms, _) in &ents {
            let Ok(by_id) = page(
                &mut d,
                json!({"entity_id": id, "limits": {"documents": 50, "rows_per_doc": 50}}),
            ) else {
                bad.push(format!("growth {growth} {id}: no page by id"));
                continue;
            };
            if by_id.2 != json!(id) {
                bad.push(format!(
                    "growth {growth} {id}: page by id has no provisional block"
                ));
            }
            if by_id.0.is_empty() {
                bad.push(format!("growth {growth} {id}: page by id names no document"));
            }
            for f in std::iter::once(*name).chain(forms.iter().copied()) {
                match page(
                    &mut d,
                    json!({"surface": f, "limits": {"documents": 50, "rows_per_doc": 50}}),
                ) {
                    Ok(p) if p.0 == by_id.0 && p.1 == by_id.1 && p.2 == json!(id) => {}
                    Ok(p) => bad.push(format!(
                        "growth {growth} {id}: page of {f:?} {:?}/{:?}, by id {:?}/{:?}",
                        p.0, p.1, by_id.0, by_id.1
                    )),
                    Err(e) => bad.push(format!("growth {growth} {id}: page of {f:?}: {e}")),
                }
            }
            for (op, key, extra) in &subject_ops {
                let mut a = extra.clone();
                a[*key] = json!(id);
                match d.call(op, &a) {
                    Err(e)
                        if e.code == ErrorCode::NotFound
                            && e.message.contains("provisional")
                            && e.message.contains(name) => {}
                    other => bad.push(format!("growth {growth} {op} {key}={id}: {other:?}")),
                }
            }
        }
        // near misses: an unknown provisional id, a registry entity, an id-shaped word inside a phrase
        for (op, key, extra) in &subject_ops {
            let mut a = extra.clone();
            a[*key] = json!("anchor:acronym:zzq");
            match d.call(op, &a) {
                Err(e) if e.code == ErrorCode::NotFound && e.message.contains("no provisional entity") => {}
                other => bad.push(format!("growth {growth} {op} unknown id: {other:?}")),
            }
            let mut a = extra.clone();
            a[*key] = json!("corvid");
            if let Err(e) = d.call(op, &a)
                && e.message.contains("provisional")
            {
                bad.push(format!("growth {growth} {op} registry entity refused: {e:?}"));
            }
        }
        if page(&mut d, json!({"entity_id": "anchor:acronym:zzq"})).is_ok() {
            bad.push(format!("growth {growth}: an unknown provisional id has a page"));
        }
        let reg = d.call("entities.get", &json!({"entity_id": "corvid"})).unwrap();
        if reg.get("provisional").is_some() || reg["page"] == "surface" {
            bad.push(format!("growth {growth}: the registry entity's page changed"));
        }
        if let Err(e) = d.call("facts.query", &json!({"text": "notes on anchor:acronym:qtm"})) {
            bad.push(format!(
                "growth {growth}: a phrase with an id inside refused: {e:?}"
            ));
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

/// QF-2 (every operation that names a claim, decision, event or document that does not exist): it is refused (`NOT_FOUND` or
/// `INVALID_REQUEST`) and writes nothing: no row of any table and no registry line changes.
#[test]
fn class_an_unknown_target_writes_nothing() {
    let (dir, mut d) = workspace(&[]);
    let snapshot = |d: &Dispatcher| -> (String, String) {
        let tables = d
            .tks
            .store
            .query(
                "SELECT name FROM sqlite_master WHERE type = 'table' ORDER BY name",
                &[],
            )
            .unwrap();
        let mut dump = String::new();
        for t in tables {
            let name = t["name"].as_str().unwrap_or_default().to_string();
            if name.starts_with("sqlite_") || name == "idempotency" {
                continue;
            }
            let rows = d
                .tks
                .store
                .query(&format!("SELECT * FROM \"{name}\""), &[])
                .unwrap();
            let mut lines: Vec<String> = rows
                .iter()
                .map(|r| Value::Object(r.clone()).to_string())
                .collect();
            lines.sort();
            dump.push_str(&format!("{name}:{}\n", lines.join("\n")));
        }
        let log =
            std::fs::read_to_string(dir.path().join("corpus").join("registry_log.jsonl")).unwrap_or_default();
        (dump, log)
    };
    let before = snapshot(&d);
    for (op, req) in [
        (
            "facts.dismiss",
            json!({"claim_key": "nobody|owns|nothing", "reason": "x"}),
        ),
        (
            "facts.dismiss",
            json!({"claim_key": "bram|owns|halvard-9", "reason": "x"}),
        ),
        ("facts.restore", json!({"claim_key": "nobody|owns|nothing"})),
        (
            "auto.revert",
            json!({"decision_id": "dec-none-0001", "reason": "x"}),
        ),
        ("registry.undo", json!({"event_id": "alias-0000000000"})),
        ("clarifications.undo", json!({"decision_id": "dec-none-0002"})),
        ("documents.flag", json!({"doc_id": "zz9", "add": [HR]})),
        (
            "entities.retype",
            json!({"entity_id": "nobody", "new_type": "Team"}),
        ),
        (
            "entities.alias_remove",
            json!({"entity_id": "nobody", "aliases": ["x"], "reason": "x"}),
        ),
    ] {
        let r = d.call(op, &req);
        assert!(r.is_err(), "{op} {req}: {r:?}");
        assert_eq!(snapshot(&d), before, "{op} {req} changed the state");
    }
}

/// RAS-3: the default `commitments.asks` answers "what must I do": the reader's own action items with the asks of them. Absent,
/// null and true `include_own` give the same page; `false` gives the asks only, a subset, and the difference is exactly the own rows
/// (role `own`), counted in `own`. With and without done items, two as-of days.
#[test]
fn class_own_items_are_in_the_default_asks() {
    let (_dir, mut d) = workspace(&[]);
    let ids = |v: &Value, role: Option<&str>| -> BTreeSet<String> {
        v["asks"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|a| role.is_none_or(|r| a["role"] == r))
            .map(|a| a["rec_id"].as_str().unwrap().to_string())
            .collect()
    };
    for as_of in ["2030-04-10", "2031-01-15"] {
        for done in [false, true] {
            let base = json!({"as_of": as_of, "include_done": done});
            let with = |k: Value| {
                let mut r = base.clone();
                if !k.is_null() {
                    r["include_own"] = k;
                }
                r
            };
            let default = d.call("commitments.asks", &base).unwrap();
            for v in [Value::Null, json!(true)] {
                let mut req = with(Value::Null);
                req["include_own"] = v.clone();
                assert_eq!(
                    d.call("commitments.asks", &req).unwrap()["asks"],
                    default["asks"],
                    "include_own {v}"
                );
            }
            let only = d.call("commitments.asks", &with(json!(false))).unwrap();
            let (all, asks, own) = (ids(&default, None), ids(&only, None), ids(&default, Some("own")));
            assert!(asks.is_subset(&all), "{as_of}: {asks:?} not in {all:?}");
            assert_eq!(
                all.difference(&asks).cloned().collect::<BTreeSet<_>>(),
                own,
                "{as_of}"
            );
            assert!(!own.is_empty() && !asks.is_empty(), "{default}");
            assert_eq!(default["own"], json!(own.len()));
        }
    }
}

/// LV-1 / LV-2: an open that changes nothing (a writable open whose seed inputs are unchanged, a read-only open, a checkpoint, the
/// reads of every read operation) leaves the per-table change counters, the key every disk read cache is keyed on, as they were;
/// a real write moves them. Six rounds of each kind of open over the generated workspace.
#[test]
fn class_opens_and_reads_that_change_nothing_keep_the_cache_key() {
    let (_dir, mut d) = workspace(&["e1"]);
    let ws = d.tks.ws.clone();
    let key = |ws: &Workspace| {
        let t = Tks::open(ws.clone(), true).unwrap();
        tks_engine::read::read_token(&t.store)
    };
    // the first writable open may still catch up (documents of the legacy ingest get their revision rows): settle it first
    drop(Tks::open(ws.clone(), false).unwrap());
    let k0 = key(&ws);
    assert!(k0.is_some());
    for round in 0..6 {
        match round % 3 {
            0 => drop(Tks::open(ws.clone(), false).unwrap()),
            1 => {
                let t = Tks::open(ws.clone(), false).unwrap();
                let _ = t.store.query("PRAGMA wal_checkpoint(TRUNCATE)", &[]);
            }
            _ => {
                for (op, req) in read_calls() {
                    d.call(op, &req).unwrap();
                }
            }
        }
        assert_eq!(
            key(&ws),
            k0,
            "round {round}: an open or read that changed nothing moved the cache key"
        );
    }
    d.call("poc.ingest_doc", &json!({"text": "Late note.\n\nNell Fisk will close the review.\n", "source": "z1.md", "date": "2030-05-01", "doc_id": "z1"}))
        .unwrap();
    drop(Tks::open(ws.clone(), false).unwrap());
    assert_ne!(key(&ws), k0, "a write must move the cache key");
}

/// RAS-1: an open ask of the reader in a thread shows where it was left: `answered` when the reader wrote a LATER message (by its
/// timestamp, whatever the order of the file), else `followed_up` when a later message of someone else holds a done record about it;
/// nothing when the thread did not go on after it, when the only reply is older than the ask, or when the later record is about
/// something else. The ask's own status never changes. Mail (pull separators, oldest or newest first), ticket separators, ticket
/// comment lines.
#[test]
fn class_an_ask_shows_a_later_reply_in_its_thread() {
    let ask = "Nell, can you confirm the storage budget by Friday?";
    let quella = |ts: &str| format!("--- Marsh, Quella <qmarsh@example.net> @ {ts}\nHi Nell,\n{ask}\n");
    let reply = |ts: &str| {
        format!(
            "--- Fisk, Nell <nfisk@example.net> @ {ts}\nConfirmed, finance approved the storage budget.\n"
        )
    };
    let ivo_done = "Finance confirmed the storage budget this morning.";
    // (name, text, records after the ask record, expected closure state)
    let cases: Vec<(&str, String, Vec<Value>, Option<&str>)> = vec![
        (
            "mail oldest first",
            format!(
                "Subject: RE: Halvard budget\n\n{}\n{}",
                quella("2030-03-20T10:00:00Z"),
                reply("2030-03-22T09:00:00Z")
            ),
            vec![],
            Some("answered"),
        ),
        (
            "mail newest first",
            format!(
                "Subject: RE: Halvard budget\n\n{}\n{}",
                reply("2030-03-22T09:00:00Z"),
                quella("2030-03-20T10:00:00Z")
            ),
            vec![],
            Some("answered"),
        ),
        (
            "ticket separators",
            format!(
                "Source: ticket\nSubject: Budget\n\nx\n\n--- quella @ 2030-03-20T10:00:00Z (correspondence)\n{ask}\n\n--- nell @ 2030-03-23T10:00:00Z (correspondence)\nDone, approved.\n"
            ),
            vec![],
            Some("answered"),
        ),
        (
            "ticket comment line",
            format!(
                "Source: ticket\nSubject: Budget\n\n--- quella @ 2030-03-20T10:00:00Z (correspondence)\n{ask}\n\n2030-03-24 08:00:00 PST (GMT-0800) nfisk commented:\nApproved.\n"
            ),
            vec![],
            Some("answered"),
        ),
        (
            "followed up by another",
            format!(
                "Subject: RE: Halvard budget\n\n{}\n--- Brandt, Ivo <ibrandt@example.net> @ 2030-03-21T15:00:00Z\n{ivo_done}\n",
                quella("2030-03-20T10:00:00Z")
            ),
            vec![
                json!({"kind": "event", "text": "finance confirmed the storage budget", "quote": ivo_done, "owner": "Ivo Brandt", "status": "done"}),
            ],
            Some("followed_up"),
        ),
        (
            "reply older than the ask",
            format!(
                "Subject: RE: Halvard budget\n\n{}\n{}",
                reply("2030-03-18T09:00:00Z"),
                quella("2030-03-20T10:00:00Z")
            ),
            vec![],
            None,
        ),
        (
            "later message only by the asker",
            format!(
                "Subject: RE: Halvard budget\n\n{}\n--- Marsh, Quella <qmarsh@example.net> @ 2030-03-25T10:00:00Z\nPinging again.\n",
                quella("2030-03-20T10:00:00Z")
            ),
            vec![],
            None,
        ),
        (
            "unrelated later done record",
            format!(
                "Subject: RE: Halvard budget\n\n{}\n--- Brandt, Ivo <ibrandt@example.net> @ 2030-03-21T15:00:00Z\nThe kiosk firmware rollout finished.\n",
                quella("2030-03-20T10:00:00Z")
            ),
            vec![
                json!({"kind": "event", "text": "kiosk firmware rollout finished", "quote": "The kiosk firmware rollout finished.", "owner": "Ivo Brandt", "status": "done"}),
            ],
            None,
        ),
        (
            "no later message",
            format!("Subject: Halvard budget\n\n{}", quella("2030-03-20T10:00:00Z")),
            vec![],
            None,
        ),
    ];
    let mut bad = Vec::new();
    for (name, text, extra, want) in cases {
        let mut records = vec![
            json!({"kind": "action", "text": "confirm the storage budget", "quote": ask, "owner": null, "status": "open",
                                      "stated_by": "Marsh, Quella", "stated_at": "2030-03-20"}),
        ];
        records.extend(extra);
        let doc = Doc {
            id: "b1",
            kind: "EMAIL",
            date: "2030-03-25",
            text,
            records,
        };
        let (_dir, mut d) = workspace_with(vec![doc], &[]);
        let r = d
            .call(
                "commitments.asks",
                &json!({"as_of": "2030-04-01", "include_done": true}),
            )
            .unwrap();
        let Some(head) = r["asks"]
            .as_array()
            .unwrap()
            .iter()
            .find(|a| a["quote"] == ask)
            .cloned()
        else {
            bad.push(format!("{name}: the ask is not listed: {r}"));
            continue;
        };
        if head["status"] != "open" {
            bad.push(format!("{name}: the ask's status changed: {}", head["status"]));
        }
        let mut got = head["closure"]["state"].as_str();
        // AC-1c: a reply that itself reports the work finished closes the ask as `done`, by that answer
        if got == Some("done") && head["closure"]["basis"] == "answer_says_done" && head["band"] == "done" {
            got = Some("answered");
        }
        if got != want {
            bad.push(format!(
                "{name}: closure {got:?}, want {want:?}: {}",
                head["closure"]
            ));
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

/// Every way to drop ONE key from one object of `v` (bounded): the answers a renderer may meet when an optional field is absent.
fn without_one_key(v: &Value, out: &mut Vec<Value>, budget: usize) {
    fn paths(v: &Value, here: &mut Vec<String>, acc: &mut Vec<(Vec<String>, String)>) {
        match v {
            Value::Object(o) => {
                for (k, x) in o {
                    acc.push((here.clone(), k.clone()));
                    here.push(k.clone());
                    paths(x, here, acc);
                    here.pop();
                }
            }
            Value::Array(a) => {
                for (i, x) in a.iter().enumerate().take(3) {
                    here.push(i.to_string());
                    paths(x, here, acc);
                    here.pop();
                }
            }
            _ => {}
        }
    }
    let mut acc = Vec::new();
    paths(v, &mut Vec::new(), &mut acc);
    for (path, key) in acc.into_iter().take(budget) {
        let mut c = v.clone();
        let mut cur = &mut c;
        for p in &path {
            cur = if let Ok(i) = p.parse::<usize>() {
                &mut cur[i]
            } else {
                &mut cur[p.as_str()]
            };
        }
        if let Some(o) = cur.as_object_mut() {
            o.shift_remove(&key);
        }
        out.push(c);
    }
}

/// QF-7 (every text renderer, every optional field): rendering an answer from which any one key of any row is missing never fails;
/// entity pages, entity search, timelines and asks of the generated workspace, each key dropped in turn.
#[test]
fn class_renderers_survive_any_missing_field() {
    let (_dir, mut d) = workspace(&["e1"]);
    type Fmt = fn(&Value) -> String;
    let renderers: [(&str, Value, Fmt); 6] = [
        ("entities.get", json!({"entity_id": "bram"}), |v| {
            tks_history::text::format_entity(v, 80)
        }),
        ("entities.get", json!({"entity_id": "corvid"}), |v| {
            tks_history::text::format_entity(v, 80)
        }),
        (
            "entities.search",
            json!({"text": "Quella"}),
            tks_history::text::format_entity_search,
        ),
        (
            "facts.timeline",
            json!({"text": "Bram Oyelaran"}),
            tks_history::text::format_timeline,
        ),
        (
            "commitments.asks",
            json!({"as_of": "2030-04-10"}),
            tks_asks::format_asks,
        ),
        (
            "commitments.asks",
            json!({"as_of": "2030-04-10"}),
            tks_asks::my_asks::render,
        ),
    ];
    let mut n = 0;
    for (op, req, fmt) in renderers {
        let full = d.call(op, &req).unwrap();
        assert!(!fmt(&full).is_empty(), "{op}");
        let mut variants = Vec::new();
        without_one_key(&full, &mut variants, 400);
        for v in variants {
            let r = std::panic::catch_unwind(|| fmt(&v));
            assert!(r.is_ok(), "{op}: a renderer failed on {v}");
            n += 1;
        }
    }
    assert!(n > 200, "{n}");
}

/// QC-1..QC-9, ST-1 (every read operation): an answer served from the disk read caches is the answer computed without them: cold,
/// warm, after the cache directory is deleted, and after a write (a new document) warm vs cold again.
#[test]
fn class_cached_answers_equal_cold_answers() {
    let (_dir, mut d) = workspace(&["t1"]);
    let cache = tks_engine::read::cache_dir(&d.tks.store);
    let answers = |d: &mut Dispatcher| -> Vec<(String, Value)> {
        read_calls()
            .into_iter()
            .map(|(op, req)| (format!("{op} {req}"), d.call(op, &req).unwrap()))
            .collect()
    };
    let wipe = |c: &Option<std::path::PathBuf>| {
        if let Some(c) = c {
            let _ = std::fs::remove_dir_all(c);
        }
    };
    for round in 0..2 {
        wipe(&cache);
        let cold = answers(&mut d);
        let warm = answers(&mut d);
        if round == 0 {
            assert!(
                cache.as_ref().is_some_and(|c| c.exists()),
                "the read caches are on disk: {cache:?}"
            );
        }
        for ((name, a), (_, b)) in cold.iter().zip(&warm) {
            assert_eq!(a, b, "round {round}: {name}: warm answer differs from cold");
        }
        // a write, then the warm (refreshed) answers against cold ones
        d.call("poc.ingest_doc", &json!({"text": format!("Late note {round}.\n\nQuella Marsh will close the review {round}.\n"),
                                         "source": format!("z{round}.md"), "date": "2030-05-01", "doc_id": format!("z{round}")}))
            .unwrap();
        let warm_after = answers(&mut d);
        wipe(&cache);
        let cold_after = answers(&mut d);
        for ((name, a), (_, b)) in warm_after.iter().zip(&cold_after) {
            assert_eq!(
                a, b,
                "round {round}: {name}: after a write the cached answer is stale"
            );
        }
    }
}

/// T-11 (rows-a4) `class_documents_list_kind_matches_the_kind_of_document`: `documents.list kind=ticket` returned 0 on live because
/// every document's manifest type is a fidelity (`RAW_TRANSCRIPT`) and the filter compared only that. A kind name (and its plural or
/// a `Source:` type) now matches the document's kind by the one source-kind test, in each layout (a fidelity keeps matching the manifest
/// type). Near misses: a kind no document has gives 0; an unknown word gives 0. Growth: 0 / 8 meeting notes.
#[test]
fn class_documents_list_kind_matches_the_kind_of_document() {
    for growth in [0usize, 8] {
        let mut all = Vec::new();
        let layouts = [
            (
                "tka",
                "Source: ticket\nSubject: Ticket lag\nDate: 2030-05-02\n\n--- quella @ 2030-05-01T09:00:00Z (correspondence)\nLooked at it.\n",
            ),
            (
                "tkb",
                "Source: issue\nSubject: Issue lag\nDate: 2030-05-03\n\nBody.\n",
            ),
            (
                "ema",
                "Source: email\nSubject: RE: plan\nDate: 2030-05-04\n\n--- Marsh, Quella <q@example.net> @ 2030-05-04T10:00:00Z\nHi.\n",
            ),
            (
                "cha",
                "Source: slack\nSubject: #larch: lag\nDate: 2030-05-05\n\n--- Fisk, Nell <n@example.net> @ 2030-05-05T10:00:00-08:00\nok\n",
            ),
        ];
        for (id, text) in layouts {
            all.push(Doc {
                id,
                kind: "RAW_TRANSCRIPT",
                date: "2030-05-06",
                text: text.to_string(),
                records: vec![],
            });
        }
        for g in 0..growth {
            let id: &'static str = Box::leak(format!("mtg{g}").into_boxed_str());
            all.push(Doc {
                id,
                kind: "STT_SUMMARY",
                date: "2030-05-07",
                text: format!("Weekly {g}\n\nNotes.\n"),
                records: vec![],
            });
        }
        let (_dir, mut d) = workspace_with(all, &[]);
        let ids = |d: &mut Dispatcher, k: &str| -> BTreeSet<String> {
            d.call("documents.list", &json!({"kind": k})).unwrap()["items"]
                .as_array()
                .unwrap()
                .iter()
                .map(|i| i["doc_id"].as_str().unwrap().to_string())
                .collect()
        };
        let set = |v: &[&str]| v.iter().map(|s| (*s).to_string()).collect::<BTreeSet<_>>();
        for k in ["ticket", "tickets", "Ticket", "issue"] {
            assert_eq!(ids(&mut d, k), set(&["tka", "tkb"]), "g{growth} kind={k}");
        }
        assert_eq!(ids(&mut d, "mail"), set(&["ema"]), "g{growth}");
        assert_eq!(ids(&mut d, "slack"), set(&["cha"]), "g{growth}");
        assert!(ids(&mut d, "design").is_empty(), "g{growth}");
        assert!(ids(&mut d, "tixety").is_empty(), "g{growth}");
    }
}

/// rows-a4 item 5 `class_a_persons_page_shows_their_availability`: a person's entity page has an `availability` section with the
/// leave / out-of-office / days-off records the person owns, newest first by the record's day, in a meeting, a mail, a ticket and a
/// chat. Near misses: a record of the person that only uses a cue word (`turned off`, `leave the flag`), another person's leave, and
/// the page of a non-person (`corvid`) have none. Growth: 0 / 6 unrelated documents.
#[test]
fn class_a_persons_page_shows_their_availability() {
    let rec =
        |t: &str, o: &str| json!({"kind": "event", "text": t, "quote": t, "owner": o, "status": "planned"});
    for growth in [0usize, 6] {
        let mut all = vec![
            Doc { id: "av1", kind: "STT_SUMMARY", date: "2030-06-02", text: "Weekly\n\nBram Oyelaran will go on parental leave starting 2030-06-10.\n".into(),
                  records: vec![rec("Bram Oyelaran will go on parental leave starting 2030-06-10.", "Bram Oyelaran")] },
            Doc { id: "av2", kind: "EMAIL", date: "2030-07-01", text: "Subject: RE: plan\n\n--- Oyelaran, Bram <b@example.net> @ 2030-07-01T10:00:00Z\nI am out of office until 2030-07-08.\n".into(),
                  records: vec![rec("I am out of office until 2030-07-08.", "Bram Oyelaran")] },
            Doc { id: "av3", kind: "TICKET", date: "2030-08-03", text: "Source: ticket\nSubject: lag\nDate: 2030-08-03\n\nBram listed 8/20-8/24 as days off.\n".into(),
                  records: vec![rec("Bram listed 8/20-8/24 as days off.", "Bram Oyelaran")] },
            Doc { id: "av4", kind: "SLACK", date: "2030-09-04", text: "Source: slack\nSubject: #larch\n\nBram is WFH tomorrow.\n".into(),
                  records: vec![rec("Bram is WFH tomorrow.", "Bram Oyelaran")] },
            Doc { id: "nm1", kind: "SLACK", date: "2030-09-05", text: "Source: slack\nSubject: #larch\n\nBram turned off the alarm and will leave the flag on.\nNell Fisk is on leave until 2030-09-30.\n".into(),
                  records: vec![rec("Bram turned off the alarm and will leave the flag on.", "Bram Oyelaran"),
                                rec("Nell Fisk is on leave until 2030-09-30.", "Nell Fisk")] },
        ];
        for g in 0..growth {
            let id: &'static str = Box::leak(format!("gr{g}").into_boxed_str());
            all.push(Doc {
                id,
                kind: "STT_SUMMARY",
                date: "2030-09-06",
                text: format!("Weekly {g}\n\nThe importer backlog is {g} rows.\n"),
                records: vec![],
            });
        }
        let (_dir, mut d) = workspace_with(all, &[]);
        let page = d.call("entities.get", &json!({"entity_id": "bram"})).unwrap();
        let rows: Vec<String> = page["availability"]["rows"]
            .as_array()
            .unwrap_or_else(|| panic!("g{growth}: no availability on {page}"))
            .iter()
            .map(|r| {
                r["doc_id"]
                    .as_str()
                    .unwrap_or("")
                    .trim_end_matches(".md")
                    .to_string()
            })
            .collect();
        assert_eq!(
            rows,
            ["av4", "av3", "av2", "av1"],
            "g{growth}: {}",
            page["availability"]
        );
        assert_eq!(page["availability"]["count"], json!(4), "g{growth}");
        let nell = d.call("entities.get", &json!({"entity_id": "nell"})).unwrap();
        assert_eq!(
            nell["availability"]["count"],
            json!(1),
            "g{growth}: Nell's own leave only"
        );
        let corvid = d.call("entities.get", &json!({"entity_id": "corvid"})).unwrap();
        assert!(corvid.get("availability").is_none(), "g{growth}");
    }
}

/// DY-2, class `class_today_is_the_users_local_day`: with the workspace clock at 23:30 in the user's zone (UTC already on the
/// next day), the default `commitments.asks` reads that local day: an own action due that day is due soon, not overdue, and the
/// answer's `as_of` is the local day. Variants: winter (UTC-8) and summer (UTC-7) days, the eve of both DST switches, a month end,
/// a year end, meeting / ticket / mail / design documents. Near-misses: an item due the day before is overdue, one due the next day
/// is due soon; 00:30 local on the next day moves `as_of` on; an explicit `as_of` is kept as given.
#[test]
fn class_today_is_the_users_local_day() {
    if std::env::var("TZ").is_ok_and(|t| !t.is_empty())
        || tks_dates::tz::Zone::load(tks_dates::tz::USER_ZONE).is_none()
    {
        eprintln!(
            "class_today_is_the_users_local_day: TZ is set or no zone files; the variants are written for America/Los_Angeles"
        );
        return;
    }
    // (local day, its UTC offset in hours, document kind)
    let variants: [(&str, i64, &str); 7] = [
        ("2029-01-14", -8, "MEETING_NOTES"),
        ("2030-07-03", -7, "TICKET"),
        ("2031-03-08", -8, "EMAIL"),
        ("2031-11-01", -7, "DESIGN_DOC"),
        ("2030-02-28", -8, "TICKET"),
        ("2029-12-31", -8, "EMAIL"),
        ("2030-09-30", -7, "MEETING_NOTES"),
    ];
    use tks_dates::tz::{civil_from_days, days_from_civil};
    let day = |s: &str| {
        let n = |a: usize, b: usize| s[a..b].parse::<i64>().unwrap();
        days_from_civil(n(0, 4), n(5, 7), n(8, 10)).unwrap()
    };
    let shift = |s: &str, k: i64| {
        let (y, m, dd) = civil_from_days(day(s) + k);
        format!("{y:04}-{m:02}-{dd:02}")
    };
    let mut all = Vec::new();
    for (i, (d, _, kind)) in variants.iter().enumerate() {
        let id: &'static str = Box::leak(format!("lt{i}").into_boxed_str());
        let date: &'static str = Box::leak(shift(d, -3).into_boxed_str());
        let lines = [
            format!("Nell Fisk will file the vellum audit {i} today."),
            format!("Nell Fisk will close the orrery ticket {i} yesterday's way."),
            format!("Nell Fisk will send the quill summary {i} tomorrow."),
        ];
        all.push(Doc {
            id,
            kind,
            date,
            text: format!("Subject: Plan {i}\nDate: {date}\n\n{}\n", lines.join("\n")),
            records: [(0, 0), (1, -1), (2, 1)]
                .iter()
                .map(|(k, off)| {
                    json!({"kind": "action", "text": lines[*k].trim_end_matches('.'), "quote": lines[*k], "owner": "Nell Fisk",
                           "status": "open", "due": shift(d, *off), "stated_by": "nell", "stated_at": date})
                })
                .collect(),
        });
    }
    let (_dir, mut d) = workspace_with(all, &[]);
    let at = |dd: &str, off_h: i64, hh: i64, mm: i64| {
        let n = day(dd) * 86_400;
        n + hh * 3600 + mm * 60 - off_h * 3600
    };
    for (i, (dd, off, _)) in variants.iter().enumerate() {
        let clock = std::sync::Arc::new(tks_workspace::SettableClock::at(at(dd, *off, 23, 30)));
        d.tks.ws = d.tks.ws.with_clock(clock.clone());
        assert_ne!(
            tks_workspace::clock::iso(at(dd, *off, 23, 30))[..10],
            **dd,
            "the UTC day has moved on"
        );
        let r = d.call("commitments.asks", &json!({"limit": 200})).unwrap();
        assert_eq!(
            r["as_of"],
            json!(dd),
            "variant {i}: the default as_of is the local day"
        );
        let band = |needle: &str| -> String {
            r["asks"]
                .as_array()
                .unwrap()
                .iter()
                .find(|a| a.to_string().contains(needle))
                .map_or_else(
                    || panic!("variant {i}: no ask {needle}: {r}"),
                    |a| a["band"].as_str().unwrap_or("").to_string(),
                )
        };
        assert_eq!(
            band(&format!("vellum audit {i}")),
            "due_soon",
            "variant {i}: due today is not overdue at 23:30"
        );
        assert_eq!(
            band(&format!("orrery ticket {i}")),
            "overdue",
            "variant {i}: due yesterday is overdue"
        );
        assert_eq!(
            band(&format!("quill summary {i}")),
            "due_soon",
            "variant {i}: due tomorrow"
        );
        // near-miss: 00:30 local on the next day is the next day
        clock.set(at(dd, *off, 23, 30) + 3600);
        let r = d.call("commitments.asks", &json!({"limit": 200})).unwrap();
        assert_eq!(
            r["as_of"],
            json!(shift(dd, 1)),
            "variant {i}: after local midnight"
        );
        // near-miss: an explicit as_of is kept
        let r = d
            .call("commitments.asks", &json!({"as_of": shift(dd, -2), "limit": 200}))
            .unwrap();
        assert_eq!(r["as_of"], json!(shift(dd, -2)));
    }
}
