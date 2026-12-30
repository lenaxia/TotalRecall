//! Class-level regression tests for the fixrules pass (DECISIONS FR-1..FR-5): the corrections sidecar follows the workspace's own
//! identity (and a plan refuses a sidecar that is not the rows'), plans never list a correction that changes nothing and converge,
//! completion evidence of a later message wins over a quote's condition, a colon-less clock time is not a year, and a machine
//! timestamp quoted in a document is not a due date for `stale`. Generated workspaces, documents and rows; invented names, years
//! 2029-2031; near-misses for each class.
#![allow(
    clippy::too_many_lines,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::needless_pass_by_value,
    clippy::similar_names,
    clippy::items_after_statements,
    clippy::format_collect,
    clippy::type_complexity,
    clippy::needless_range_loop
)] // class tests: a test fails by panicking; tables and generated text

use std::path::{Path, PathBuf};

use serde_json::{Map, Value, json};
use tks_store::{OpenMode, Row, SqliteStore, Store};
use tks_workspace::Workspace;

use crate::ops;
use crate::rules::{DocCtx, is_machine_timestamp, rule_due, rule_stale};

const RULES: [&str; 9] = crate::ALL_RULES;

/// A workspace laid out as live: `workspace.json` at `root`, the corpus directory IS the root (`poc.corpus_dir = "."`), `out/`.
fn live_layout(parent: &Path, dir: &str, name: &str) -> PathBuf {
    let root = parent.join(dir);
    std::fs::create_dir_all(root.join("docs")).unwrap();
    std::fs::create_dir_all(root.join("out")).unwrap();
    std::fs::write(root.join("seed.json"), "{}").unwrap();
    std::fs::write(root.join("manifest.json"), "{}").unwrap();
    let wj = json!({"created_at": "2030-01-01T00:00:00Z", "location": {"backend": "sqlite", "path": "tks.db"}, "name": name,
                    "ontology_version": 5, "poc": {"corpus_dir": ".", "out_dir": "out"}, "policies": {}});
    std::fs::write(root.join("workspace.json"), wj.to_string()).unwrap();
    root
}

fn open(root: &Path) -> (Workspace, SqliteStore) {
    let ws = Workspace::open(root, false, None).unwrap();
    let st = SqliteStore::open(&ws.db_path, OpenMode::ReadWrite, "2031-01-10T00:00:00Z").unwrap();
    (ws, st)
}

fn add_doc(root: &Path, doc: &str, date: &str, text: &str) {
    std::fs::write(root.join("docs").join(format!("{doc}.md")), text).unwrap();
    let p = root.join("manifest.json");
    let mut m: Map<String, Value> = serde_json::from_str(&std::fs::read_to_string(&p).unwrap()).unwrap();
    m.insert(
        doc.into(),
        json!({"file": format!("{doc}.md"), "date": date, "title": doc}),
    );
    std::fs::write(&p, Value::Object(m).to_string()).unwrap();
}

fn add_row(st: &SqliteStore, v: &Value) {
    let g = |k: &str| v.get(k).cloned().unwrap_or(Value::Null);
    st.execute(
        "INSERT INTO commitments (rec_id, kind, text, owner_surface, due, due_raw, due_basis, status, source_doc, observed_at, quote, \
         extractor_ver, flags) VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?)",
        &[
            g("rec_id"),
            g("kind"),
            g("text"),
            g("owner_surface"),
            g("due"),
            g("due_raw"),
            g("due_basis"),
            g("status"),
            g("source_doc"),
            json!("2031-01-10T00:00:00Z"),
            g("quote"),
            json!("t"),
            g("flags"),
        ],
    )
    .unwrap();
}

fn row(v: &Value) -> Row {
    v.as_object().unwrap().clone()
}

fn row_of(st: &SqliteStore, rid: &str) -> Row {
    st.query("SELECT * FROM commitments WHERE rec_id=?", &[json!(rid)])
        .unwrap()
        .remove(0)
}

fn plan_all(ws: &Workspace, st: &SqliteStore) -> Value {
    ops::plan(st, ws, &RULES, None, chrono::NaiveDate::from_ymd_opt(2031, 1, 10)).unwrap()
}

fn apply(ws: &Workspace, st: &SqliteStore, plan: &Value, n: usize) {
    let undo = ws.out_dir.join(format!("undo-{n}.json"));
    ops::apply(st, ws, plan, &undo, false).unwrap();
}

fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap().flatten() {
        let p = e.path();
        let q = to.join(e.file_name());
        if p.is_dir() {
            copy_dir(&p, &q);
        } else {
            std::fs::copy(&p, &q).unwrap();
        }
    }
}

// ------------------------------------------------------------------------------------------------ thread documents

/// The surface of one thread message: ticket correspondence, a mail reply, a chat export line.
fn block(style: usize, who: (&str, &str), at: &str, body: &str) -> String {
    match style % 3 {
        0 => format!("--- {} @ {at} (correspondence)\n{body}\n\n", who.0.to_lowercase()),
        1 => format!(
            "--- {}, {} <{}@example.invalid> @ {at}\n{body}\n\n",
            who.1,
            who.0,
            who.0.to_lowercase()
        ),
        _ => format!("--- {} {} @ {at} (reply)\n{body}\n\n", who.0, who.1),
    }
}

/// A thread whose blocks are written newest first (as the sources export them): `blocks` = `(person, iso time, body)`, oldest first.
fn thread(style: usize, subject: &str, blocks: &[((&str, &str), &str, &str)]) -> String {
    let mut t = format!(
        "Subject: {subject}\nDate: {}\n\n",
        &blocks.last().unwrap().1[..10]
    );
    for (who, at, body) in blocks.iter().rev() {
        t.push_str(&block(style, *who, at, body));
    }
    t
}

const PEOPLE: [(&str, &str); 6] = [
    ("Orla", "Venn"),
    ("Tibor", "Askew"),
    ("Mirela", "Quist"),
    ("Hollis", "Brandvold"),
    ("Ines", "Marrow"),
    ("Pavo", "Lindqvist"),
];

/// FR-3: a row whose quote only states a condition for later (`... when X is back`) and a LATER message of the thread that reports
/// the work complete or closes the ticket: the row ends `done`, from any stored status, every thread surface and wording, and a
/// second plan lists nothing for it (FR-2 convergence). Near-misses stay `hedged`: no later message, a completion only BEFORE the
/// quote, a later question, a later completion taken back in the same message (`It will remain open until ...`).
#[test]
fn class_closure_evidence_wins_over_a_condition_for_later() {
    let tmp = tempfile::tempdir().unwrap();
    let root = live_layout(tmp.path(), "ws-closure", "ws-closure");
    let (ws, st) = open(&root);
    let conds = [
        "This will be taken care of tomorrow when {b} is back in office.",
        "We will handle the badge removal once {b} returns from leave.",
        "I can finish the access cleanup when {b} approves it.",
        "This gets done after {b} is back next week.",
        "The handover will happen when {b} is online again.",
        "We will close it out once {b} signs off.",
    ];
    let closes = [
        "This ticket is now resolved.",
        "This has been completed. The request has been closed.",
        "Thanks all, the task is now done.",
        "The issue was resolved.",
        "This request has been completed.",
        "The case is now closed.",
    ];
    let mut want_done: Vec<String> = Vec::new();
    let mut want_hedged: Vec<String> = Vec::new();
    for (i, cond) in conds.iter().enumerate() {
        for (j, close) in closes.iter().enumerate() {
            let (a, b) = (PEOPLE[i % 6], PEOPLE[(i + j + 1) % 6]);
            let quote = cond.replace("{b}", b.0);
            let y = 2029 + (i + j) % 3;
            let (t1, t2) = (
                format!("{y}-03-0{}T15:36:23Z", 1 + j % 5),
                format!("{y}-03-1{}T17:21:14Z", j % 9),
            );
            for (k, status) in ["hedged", "open", "done"].iter().enumerate() {
                let doc = format!("th-{i}-{j}-{k}");
                let text = thread(
                    i + j + k,
                    &format!("Offboarding {i}{j}"),
                    &[(a, &t1, &quote), (b, &t2, close)],
                );
                add_doc(&root, &doc, &t2[..10], &text);
                let rid = format!("c{i}{j}{k}");
                add_row(
                    &st,
                    &json!({"rec_id": rid, "kind": "action", "text": format!("{} will finish the work when {} is back", a.0, b.0),
                            "owner_surface": a.0, "status": status, "source_doc": doc, "quote": quote}),
                );
                want_done.push(rid);
            }
        }
    }
    // near-misses
    let cond = conds[0].replace("{b}", "the site lead");
    let near: [(&str, Vec<((&str, &str), String, String)>); 5] = [
        ("none", vec![(PEOPLE[1], "2030-05-01T09:00:00Z".into(), cond.clone()), (PEOPLE[2], "2030-05-02T09:00:00Z".into(), "Noted, thanks.".into())]),
        ("before", vec![(PEOPLE[2], "2030-05-01T09:00:00Z".into(), "The earlier request is now resolved.".into()), (PEOPLE[1], "2030-05-02T09:00:00Z".into(), cond.clone())]),
        ("question", vec![(PEOPLE[1], "2030-05-01T09:00:00Z".into(), cond.clone()), (PEOPLE[2], "2030-05-02T09:00:00Z".into(), "Is this ticket resolved yet?".into())]),
        ("retracted", vec![(PEOPLE[1], "2030-05-01T09:00:00Z".into(), cond.clone()), (PEOPLE[2], "2030-05-02T09:00:00Z".into(), "This ticket was marked resolved by its owner. It will stay open until every check is verified fixed.".into())]),
        ("reopened", vec![(PEOPLE[1], "2030-05-01T09:00:00Z".into(), cond.clone()), (PEOPLE[2], "2030-05-02T09:00:00Z".into(), "This ticket is now resolved. The ticket was reopened by the scanner.".into())]),
    ];
    for (n, (tag, bl)) in near.iter().enumerate() {
        let doc = format!("near-{tag}");
        let refs: Vec<((&str, &str), &str, &str)> =
            bl.iter().map(|(w, t, b)| (*w, t.as_str(), b.as_str())).collect();
        add_doc(&root, &doc, &bl[1].1[..10], &thread(n, "Badge cleanup", &refs));
        let rid = format!("n-{tag}");
        add_row(
            &st,
            &json!({"rec_id": rid, "kind": "action", "text": "Keld finishes the lanyard audit for the site lead", "owner_surface": "Keld",
                    "status": "hedged", "source_doc": doc, "quote": cond}),
        );
        want_hedged.push(rid);
    }
    let p1 = plan_all(&ws, &st);
    apply(&ws, &st, &p1, 1);
    for rid in &want_done {
        assert_eq!(
            row_of(&st, rid)["status"],
            json!("done"),
            "{rid}: {}",
            p1["corrections"].get(rid.as_str()).cloned().unwrap_or_default()
        );
    }
    for rid in &want_hedged {
        assert_eq!(
            row_of(&st, rid)["status"],
            json!("hedged"),
            "{rid}: {}",
            p1["corrections"].get(rid.as_str()).cloned().unwrap_or_default()
        );
    }
    let p2 = plan_all(&ws, &st);
    assert_eq!(
        p2["corrections"],
        json!({}),
        "a second plan lists nothing (converges)"
    );
}

// ------------------------------------------------------------------------------------------------ no-op corrections

/// FR-2: a correction is a no-op when every column it sets already holds that value: NULL and a missing old value alike, flags
/// compared as a set (order and repeats do not matter). Near-misses: any one column different, a flag added or removed.
#[test]
fn class_a_correction_that_changes_nothing_is_a_no_op() {
    let noop = [
        json!({"set": {"status": "hedged", "flags": "fix_thread,fix_status"}, "old": {"status": "hedged", "flags": "fix_thread,fix_status"}}),
        json!({"set": {"flags": "fix_status,fix_thread"}, "old": {"flags": "fix_thread,fix_status"}}),
        json!({"set": {"due": null, "due_end": null}, "old": {}}),
        json!({"set": {"flags": ""}, "old": {"flags": null}}),
        json!({"set": {"owner_surface": "Ines Marrow", "owner_entity_id": "ines"}, "old": {"owner_surface": "Ines Marrow", "owner_entity_id": "ines"}}),
        json!({"set": {}, "old": {"status": "open"}}),
        json!({"set": {"flags": "template,fix_status,fix_thread"}, "old": {"flags": "fix_thread,template,fix_status"}}),
    ];
    for e in &noop {
        assert!(ops::is_no_op(e), "{e}");
    }
    let real = [
        json!({"set": {"status": "done", "flags": "fix_thread,fix_status"}, "old": {"status": "hedged", "flags": "fix_thread,fix_status"}}),
        json!({"set": {"flags": "fix_status,fix_thread,stale"}, "old": {"flags": "fix_thread,fix_status"}}),
        json!({"set": {"due": "2030-04-01"}, "old": {}}),
        json!({"set": {"flags": "fix_due"}, "old": {"flags": null}}),
        json!({"set": {"owner_surface": "Ines Marrow", "owner_entity_id": "ines"}, "old": {"owner_surface": "Ines Marrow", "owner_entity_id": null}}),
        json!({"set": {"flags": "fix_status"}, "old": {"flags": "fix_status,fix_thread"}}),
    ];
    for e in &real {
        assert!(!ops::is_no_op(e), "{e}");
    }
}

// ------------------------------------------------------------------------------------------------ sidecar identity

fn seed_marked(root: &Path) {
    let (ws, st) = open(root);
    for (i, p) in PEOPLE.iter().enumerate() {
        let doc = format!("dup-{i}");
        let line = format!("{} will send the rack inventory to facilities.", p.0);
        add_doc(
            root,
            &doc,
            "2030-06-0{i}",
            &format!("Subject: Rack {i}\n\n{line}\nThe aisle {i} audit follows.\n{line}\n"),
        );
        for k in 0..2 {
            add_row(
                &st,
                &json!({"rec_id": format!("d{i}{k}"), "kind": "action", "text": format!("{} sends the rack inventory", p.0),
                        "owner_surface": p.0, "status": "open", "source_doc": doc, "quote": line}),
            );
        }
    }
    // and a row the `status` rule closes (a `fix_status` mark)
    let quote = "We will swap the rack fans once Ines is back.";
    let text = thread(
        0,
        "Rack fans",
        &[
            (PEOPLE[1], "2030-06-08T09:00:00Z", quote),
            (PEOPLE[4], "2030-06-09T09:00:00Z", "This ticket is now resolved."),
        ],
    );
    add_doc(root, "fans", "2030-06-09", &text);
    add_row(
        &st,
        &json!({"rec_id": "fans1", "kind": "action", "text": "Tibor swaps the rack fans", "owner_surface": "Tibor", "status": "open",
                "source_doc": "fans", "quote": quote}),
    );
    let p = plan_all(&ws, &st);
    assert!(
        !p["corrections"].as_object().unwrap().is_empty(),
        "the seed has duplicates to hide"
    );
    assert_eq!(
        p["corrections"]["fans1"]["set"]["status"],
        json!("done"),
        "{}",
        p["corrections"]
    );
    apply(&ws, &st, &p, 0);
}

/// FR-1: a workspace whose corpus directory is its root keeps its outputs under `out/<workspace.json name>`. A copy under any other
/// directory name plans exactly what the original plans (also when a read already made `out/<copy name>/`), and a copy whose
/// `out/<name>` is gone refuses to plan or apply, naming the sidecar. Near-misses: a new workspace (no marks, no sidecar) plans; a
/// standard layout (`corpus/` under the root) keeps `out/corpus`; a sidecar of another workspace is refused.
#[test]
fn class_the_sidecar_follows_the_workspace_identity() {
    let tmp = tempfile::tempdir().unwrap();
    let orig = live_layout(tmp.path(), "tks-halden", "tks-halden");
    seed_marked(&orig);
    // a new correction to plan after the seed's are applied (a stale milestone)
    {
        let (_ws, st) = open(&orig);
        add_doc(
            &orig,
            "old-plan",
            "2029-01-05",
            "Subject: Plan\n\nPhase one completes on 2029-02-01.\n",
        );
        add_row(
            &st,
            &json!({"rec_id": "m1", "kind": "milestone", "text": "Phase one completes", "status": "planned", "source_doc": "old-plan",
                    "quote": "Phase one completes on 2029-02-01.", "due": "2029-02-01", "due_raw": "2029-02-01"}),
        );
    }
    let want = {
        let (ws, st) = open(&orig);
        assert_eq!(ws.corpus_out(), orig.join("out").join("tks-halden"));
        plan_all(&ws, &st)["corrections"].clone()
    };
    assert!(want.get("m1").is_some(), "{want}");
    for (n, dir) in [
        "copy",
        "tks-halden-2030",
        "x",
        "halden.bak",
        "tks-live",
        "Tks-Halden",
    ]
    .iter()
    .enumerate()
    {
        let to = tmp.path().join(format!("c{n}")).join(dir);
        copy_dir(&orig, &to);
        if n % 2 == 1 {
            std::fs::create_dir_all(to.join("out").join(dir).join("cache")).unwrap(); // made by an earlier read
        }
        let (ws, st) = open(&to);
        assert_eq!(ws.corpus_out(), to.join("out").join("tks-halden"), "{dir}");
        assert_eq!(plan_all(&ws, &st)["corrections"], want, "copy in {dir}");
        // the identity's output directory removed: refuse, naming the sidecar
        std::fs::rename(to.join("out").join("tks-halden"), to.join("out").join("moved")).unwrap();
        let (ws, st) = open(&to);
        let e = ops::plan(&st, &ws, &RULES, None, None).unwrap_err();
        assert!(
            e.message.contains("commitment_fixes.json") && e.message.contains("missing or empty"),
            "{dir}: {}",
            e.message
        );
        let e = ops::apply(&st, &ws, &json!({"corrections": {}}), &to.join("u.json"), false).unwrap_err();
        assert!(e.message.contains("missing or empty"), "{dir}: {}", e.message);
    }
    // two sidecars that disagree (a copy corrected under its own directory name): refuse, naming both; the same file twice passes
    let to = tmp.path().join("two").join("halden-rehearsal");
    copy_dir(&orig, &to);
    std::fs::create_dir_all(to.join("out").join("halden-rehearsal")).unwrap();
    let own = to.join("out").join("tks-halden").join(crate::SIDECAR);
    let theirs = to.join("out").join("halden-rehearsal").join(crate::SIDECAR);
    std::fs::copy(&own, &theirs).unwrap();
    let (ws, st) = open(&to);
    assert!(
        ops::plan(&st, &ws, &RULES, None, None).is_ok(),
        "the same sidecar twice"
    );
    std::fs::write(
        &theirs,
        json!({"version": 1, "corrections": {"d00": {"rec_id": "d00", "set": {}, "old": {}}}}).to_string(),
    )
    .unwrap();
    let e = ops::plan(&st, &ws, &RULES, None, None).unwrap_err();
    assert!(
        e.message.contains("disagree") && e.message.contains("halden-rehearsal"),
        "{}",
        e.message
    );
    // near-miss: a new workspace with no marks and no sidecar plans
    let fresh = live_layout(tmp.path(), "fresh-dir", "another-name");
    let (ws, st) = open(&fresh);
    add_doc(
        &fresh,
        "f1",
        "2030-07-01",
        "Subject: x\n\nKeld will order the cables.\n",
    );
    add_row(
        &st,
        &json!({"rec_id": "f1", "kind": "action", "text": "Keld orders cables", "status": "open", "source_doc": "f1", "quote": "Keld will order the cables."}),
    );
    assert!(ops::plan(&st, &ws, &RULES, None, None).is_ok());
    assert_eq!(
        ws.corpus_out(),
        fresh.join("out").join("fresh-dir"),
        "no out/<name>: named after the directory"
    );
    // near-miss: hide flags alone (no `fix_*` mark) without a sidecar plan
    add_row(
        &st,
        &json!({"rec_id": "f2", "kind": "action", "text": "Keld labels the cables", "status": "open", "source_doc": "f1", "quote": "q2", "flags": "stale"}),
    );
    assert!(
        ops::plan(&st, &ws, &RULES, None, None).is_ok(),
        "a hide flag alone is not a correction mark"
    );
    // near-miss: the standard layout keeps out/corpus
    let std_ws = Workspace::create(
        &tmp.path().join("std-root"),
        Some("tks-halden"),
        None,
        None,
        false,
        None,
    )
    .unwrap();
    std::fs::create_dir_all(std_ws.out_dir.join("tks-halden")).unwrap();
    assert_eq!(std_ws.corpus_out(), std_ws.out_dir.join("corpus"));
    // a sidecar of another workspace: none of its rows is stored here
    let other = live_layout(tmp.path(), "tks-other", "tks-other");
    let (ws, st) = open(&other);
    add_row(
        &st,
        &json!({"rec_id": "zz1", "kind": "action", "text": "Keld orders cables", "status": "open", "source_doc": "f1", "quote": "q"}),
    );
    std::fs::create_dir_all(ws.corpus_out()).unwrap();
    std::fs::copy(
        orig.join("out").join("tks-halden").join(crate::SIDECAR),
        ws.corpus_out().join(crate::SIDECAR),
    )
    .unwrap();
    let e = ops::plan(&st, &ws, &RULES, None, None).unwrap_err();
    assert!(e.message.contains("another workspace"), "{}", e.message);
}

// ------------------------------------------------------------------------------------------------ clock times are not years

/// FR-4: a 4-digit number after a month and day followed by a clock word is a time written without its colon, not a year. Through the date reader and through the `due` fix rule on stored rows (which reads the
/// phrase again and takes the document's year). Near-misses: a real year, with or without a clock time after it, keeps its year.
#[test]
fn class_a_time_without_a_colon_is_not_a_year() {
    let clocky = [
        ("November 23 1030 AM", 11, 23),
        ("Nov 4 0930 a.m.", 11, 4),
        ("23 March 1415 PT", 3, 23),
        ("December 2 2030 hrs", 12, 2),
        ("Jan 9 1145 pm", 1, 9),
        ("February 14 0800 UTC", 2, 14),
        ("July 3 1230 o'clock", 7, 3),
        ("5 June 1600 h", 6, 5),
    ];
    for (raw, m, d) in clocky {
        let p = tks_dates::parse_partial(raw, None)
            .unwrap()
            .unwrap_or_else(|| panic!("{raw}"));
        assert_eq!((p.month, p.day, p.year), (Some(m), Some(d), None), "{raw}");
        assert!(tks_dates::full_dates(raw, None).unwrap().is_empty(), "{raw}");
    }
    let yeary = [
        ("November 23 2030", 2030),
        ("November 23, 2031 at 10:30 AM", 2031),
        ("23 March 2029, 14:15 PT", 2029),
        ("December 2 2030", 2030),
        ("March 2031", 2031),
        ("Jan 9, 2029 11:45 pm", 2029),
    ];
    for (raw, y) in yeary {
        let p = tks_dates::parse_partial(raw, None)
            .unwrap()
            .unwrap_or_else(|| panic!("{raw}"));
        assert_eq!(p.year, Some(y), "{raw}");
    }
    // stored rows: the due rule reads the phrase again
    let tmp = tempfile::tempdir().unwrap();
    let root = live_layout(tmp.path(), "ws-clock", "ws-clock");
    let (ws, st) = open(&root);
    for (i, (raw, m, d)) in clocky.iter().enumerate() {
        let year = 2029 + i32::try_from(i % 3).unwrap();
        let written = format!("{year}-{:02}-01", (*m).min(11));
        let quote = format!("We will reach out about an hour before {raw}.");
        let text = match i % 4 {
            0 => format!("Subject: slot\nDate: {written}\n\n{quote}\n"),
            1 => format!("--- sana @ {written}T09:00:00Z (correspondence)\n{quote}\n"),
            2 => format!("# Meeting notes {written}\n\n- {quote}\n"),
            _ => format!("# Design: cutover\n\n| step | when |\n|---|---|\n| call | {raw} |\n\n{quote}\n"),
        };
        let meta = json!({"date": written, "file": "d.md"});
        let ctx = DocCtx::new(&ws, &st, "d", meta, text);
        let digits: i32 = raw
            .split_whitespace()
            .find(|w| w.len() == 4 && w.chars().all(|c| c.is_ascii_digit()))
            .unwrap()
            .parse()
            .unwrap();
        let bad = format!("{digits:04}-{m:02}-{d:02}");
        let basis =
            json!({"iso": bad, "confidence": "high", "basis": "explicit-year", "raw": raw}).to_string();
        let good_raw = format!("{m}/{d}/{year}");
        let good_basis =
            json!({"iso": format!("{year}-{m:02}-{d:02}"), "basis": "explicit-year", "raw": good_raw})
                .to_string();
        let rows = vec![
            row(
                &json!({"rec_id": "bad", "kind": "action", "status": "planned", "quote": quote, "text": "reach out",
                "due": bad, "due_raw": raw, "due_basis": basis, "flags": null}),
            ),
            row(
                &json!({"rec_id": "good", "kind": "action", "status": "planned", "quote": format!("call on {good_raw}"), "text": "reach out",
                "due": format!("{year}-{m:02}-{d:02}"), "due_raw": good_raw, "due_basis": good_basis, "flags": null}),
            ),
        ];
        let got = rule_due(&ctx, &rows).unwrap();
        match got.iter().find(|(id, _)| id == "bad") {
            Some(c) => {
                let due = c.1.set["due"].as_str().unwrap();
                assert!(
                    due.ends_with(&format!("-{m:02}-{d:02}"))
                        && (2029..=2032).contains(&due[..4].parse::<i32>().unwrap()),
                    "{raw}: {due}"
                );
            }
            // read again it is the same day (the clock digits happened to equal the document's year)
            None => assert!((1970..=2100).contains(&digits), "{raw}: no repair of {bad}"),
        }
        assert!(got.iter().all(|(id, _)| id != "good"), "{raw}: {got:?}");
    }
}

// ------------------------------------------------------------------------------------------------ timestamps are not dues

/// FR-5: a row whose due was read from a machine timestamp the document quotes (ISO with `T`, seconds or a zone, the basic form,
/// an epoch) is judged by the document's own date: a current document keeps it visible, whatever the kind. Near-misses: a written
/// day (`2029-07-17`, `July 17, 2029`, `2029-07-17 10:00`) long past still makes the row stale; a timestamp in an OLD document
/// still goes stale by the document's date.
#[test]
fn class_a_quoted_machine_timestamp_is_not_a_due() {
    let stamps = [
        "2029-07-17T05:41:31.792Z",
        "2029-07-17T05:41Z",
        "2029-07-17T05:41:31+02:00",
        "2029-07-17 05:41:31",
        "2029-07-17 05:41 UTC",
        "20290717T054131Z",
        "`2029-07-17T05:41:31Z`",
        "1878787291",
        "1878787291000",
    ];
    let written = ["2029-07-17", "July 17, 2029", "2029-07-17 10:00", "17 July 2029"];
    for s in stamps {
        assert!(is_machine_timestamp(s), "{s}");
    }
    for s in written {
        assert!(!is_machine_timestamp(s), "{s}");
    }
    let tmp = tempfile::tempdir().unwrap();
    let root = live_layout(tmp.path(), "ws-ts", "ws-ts");
    let (ws, st) = open(&root);
    let today = chrono::NaiveDate::from_ymd_opt(2031, 3, 1).unwrap();
    let kinds = ["event", "action", "milestone", "blocker"];
    let bodies = [
        "Source: ticket\nSubject: stale advisor warning\nDate: {d}\n\nThe resource is `status=warning`, last updated `{s}`.\n",
        "Subject: RE: dashboard\n\n--- Quist, Mirela <mq@example.invalid> @ {d}T10:00:00Z\nThe record shows lastModified {s}. No update since.\n",
        "# Meeting notes {d}\n\n- The export carries timestamp {s}; the team will re-run it.\n",
        "# Design: sync\n\n| field | value |\n|---|---|\n| updated | {s} |\n",
    ];
    for (doc_day, fresh) in [("2031-02-20", true), ("2029-08-01", false)] {
        let mut rows = Vec::new();
        for (i, s) in stamps.iter().enumerate() {
            rows.push(row(&json!({"rec_id": format!("ts{i}"), "kind": kinds[i % 4], "status": "open", "due": "2029-07-17",
                                  "due_raw": s, "quote": format!("last updated {s}"), "text": "warning still shown", "flags": null})));
        }
        for (i, w) in written.iter().enumerate() {
            rows.push(row(&json!({"rec_id": format!("w{i}"), "kind": kinds[i % 4], "status": "open", "due": "2029-07-17",
                                  "due_raw": w, "quote": format!("due {w}"), "text": "finish the export", "flags": null})));
        }
        for (b, body) in bodies.iter().enumerate() {
            let text = body.replace("{d}", doc_day).replace("{s}", stamps[b]);
            let ctx = DocCtx::new(&ws, &st, "d", json!({"date": doc_day, "file": "d.md"}), text);
            let got = rule_stale(&ctx, &rows, today);
            let hidden: std::collections::BTreeSet<&str> = got.iter().map(|(id, _)| id.as_str()).collect();
            for i in 0..stamps.len() {
                let id = format!("ts{i}");
                assert_eq!(
                    hidden.contains(id.as_str()),
                    !fresh,
                    "{} in a document of {doc_day} (body {b})",
                    stamps[i]
                );
            }
            for i in 0..written.len() {
                assert!(
                    hidden.contains(format!("w{i}").as_str()),
                    "{} (body {b}, {doc_day})",
                    written[i]
                );
            }
        }
    }
}
