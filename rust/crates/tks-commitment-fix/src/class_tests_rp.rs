//! Class tests of redo-prune RP-1 (rederive-drift D3): `commitments apply` only inserts or ignores rows, so a same-revision redo or a
//! vanished record left the old rows beside the new ones. The prune removes a row whose record the document's current answer no
//! longer yields, keeps a row a person corrected, queued or derived a confirmed fact from, and its undo restores the rows, their
//! `row_revisions` and the corrections sidecar byte for byte.
//! Generated worlds: mail / ticket / chat x two wordings x 0 / 5 / 30 unrelated documents; near-misses: a document without an answer,
//! an unchanged answer (nothing to prune), a rephrased record whose text is the same up to case (the same row id). Invented names,
//! years 2029-2031.
#![allow(
    clippy::too_many_lines,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::needless_range_loop
)] // class tests

use std::path::Path;

use serde_json::{Map, Value, json};
use tks_store::{OpenMode, SqliteStore, Store};
use tks_workspace::Workspace;

use crate::prune;

fn layout(root: &Path) {
    std::fs::create_dir_all(root.join("docs")).unwrap();
    std::fs::create_dir_all(root.join("out").join("c_responses")).unwrap();
    std::fs::write(root.join("seed.json"), "{}").unwrap();
    std::fs::write(root.join("manifest.json"), "{}").unwrap();
    let wj = json!({"created_at": "2030-01-01T00:00:00Z", "location": {"backend": "sqlite", "path": "tks.db"}, "name": "tks-velm",
                    "ontology_version": 5, "poc": {"corpus_dir": ".", "out_dir": "out"}, "policies": {}});
    std::fs::write(root.join("workspace.json"), wj.to_string()).unwrap();
}

fn open(root: &Path) -> (Workspace, SqliteStore) {
    let ws = Workspace::open(root, false, None).unwrap();
    let st = SqliteStore::open(&ws.db_path, OpenMode::ReadWrite, "2031-01-10T00:00:00Z").unwrap();
    st.ensure_commitments().unwrap();
    (ws, st)
}

fn add_doc(root: &Path, doc: &str, text: &str) {
    std::fs::write(root.join("docs").join(format!("{doc}.md")), text).unwrap();
    let p = root.join("manifest.json");
    let mut m: Map<String, Value> = serde_json::from_str(&std::fs::read_to_string(&p).unwrap()).unwrap();
    m.insert(
        doc.into(),
        json!({"file": format!("{doc}.md"), "date": "2030-06-11", "title": doc}),
    );
    std::fs::write(&p, Value::Object(m).to_string()).unwrap();
}

fn set_answers(ws: &Workspace, answers: &Map<String, Value>) {
    std::fs::create_dir_all(ws.corpus_out().join("c_responses")).unwrap();
    std::fs::write(
        ws.corpus_out().join("c_responses").join("batch-passes.json"),
        Value::Object(answers.clone()).to_string(),
    )
    .unwrap();
}

fn apply(ws: &Workspace, st: &SqliteStore) {
    tks_engine::commitments::apply_selected(ws, st, None, false).unwrap();
}

/// Every row of the tables a prune touches, in key order.
fn dump(st: &SqliteStore) -> String {
    let a = st
        .query("SELECT * FROM commitments ORDER BY rec_id", &[])
        .unwrap();
    let b = st
        .query(
            "SELECT * FROM row_revisions ORDER BY row_kind, row_id, doc_id, revision",
            &[],
        )
        .unwrap();
    json!({"c": a, "r": b}).to_string()
}

fn texts(st: &SqliteStore, doc: &str) -> Vec<String> {
    st.query(
        "SELECT text FROM commitments WHERE source_doc=? ORDER BY text",
        &[json!(doc)],
    )
    .unwrap()
    .into_iter()
    .map(|r| r["text"].as_str().unwrap().to_string())
    .collect()
}

fn rid(st: &SqliteStore, doc: &str, text: &str) -> String {
    st.query(
        "SELECT rec_id FROM commitments WHERE source_doc=? AND text=?",
        &[json!(doc), json!(text)],
    )
    .unwrap()
    .remove(0)["rec_id"]
        .as_str()
        .unwrap()
        .to_string()
}

/// The text of document `doc` in `form` (0 mail, 1 ticket, 2 chat), holding every `lines` line.
fn body(form: usize, doc: &str, lines: &[&str]) -> String {
    let l = lines.join("\n");
    match form {
        0 => format!("Source: email\nSubject: Velm {doc}\nFrom: Tarq Ondell\nDate: 2030-06-11\n\n{l}\n"),
        1 => format!(
            "Source: ticket\nId: 7e1{:05}-0000-4000-8000-000000000000\nSubject: Velm {doc}\nDate: 2030-06-11\n\n{l}\n",
            doc.len()
        ),
        _ => format!(
            "Source: slack\nSubject: #velm-{doc}\nDate: 2030-06-11\n\n--- yondra @ 2030-06-11T09:00:00Z\n{l}\n"
        ),
    }
}

fn rec(kind: &str, text: &str, quote: &str) -> Value {
    json!({"kind": kind, "text": text, "quote": quote, "owner": "Tarq Ondell"})
}

/// The sentences of the target document, in two wordings each.
const LINES: [&str; 4] = [
    "Tarq will send the brasswick plan to Ilsa by Friday.",
    "We decided to move the gallowmere cutover to 2030-07-02.",
    "Risk: the fennoch vendor may slip the delivery.",
    "The kestrine review happened on 2030-06-10.",
];

/// (kind, wording 0, wording 1) of the four records of the target.
const RECS: [(&str, &str, &str); 4] = [
    (
        "action",
        "send the brasswick plan to Ilsa",
        "send Ilsa the brasswick plan",
    ),
    (
        "decision",
        "move the gallowmere cutover to 2030-07-02",
        "gallowmere cutover moves to 2030-07-02",
    ),
    (
        "risk",
        "fennoch vendor may slip the delivery",
        "the delivery may slip at the fennoch vendor",
    ),
    (
        "event",
        "kestrine review happened",
        "the kestrine review took place",
    ),
];

/// A world: the target document `t0` with its four records in wording `w`, plus `grow` unrelated documents of two records each.
fn world(root: &Path, form: usize, w: usize, grow: usize) -> (Workspace, SqliteStore, Map<String, Value>) {
    layout(root);
    add_doc(root, "t0", &body(form, "t0", &LINES));
    let mut answers = Map::new();
    let recs: Vec<Value> = RECS
        .iter()
        .zip(LINES)
        .map(|((k, a, b), q)| rec(k, if w == 0 { a } else { b }, q))
        .collect();
    answers.insert("t0".into(), json!({"records": recs}));
    for i in 0..grow {
        let d = format!("u{i}");
        let l1 = format!("Ilsa will book the orvale room {i} for the review.");
        let l2 = format!("We decided the orvale budget line {i} stays.");
        add_doc(root, &d, &body((form + i) % 3, &d, &[&l1, &l2]));
        answers.insert(
            d,
            json!({"records": [rec("action", &format!("book the orvale room {i}"), &l1),
                               rec("decision", &format!("orvale budget line {i} stays"), &l2)]}),
        );
    }
    let (ws, st) = open(root);
    set_answers(&ws, &answers);
    apply(&ws, &st);
    (ws, st, answers)
}

fn unrelated(st: &SqliteStore) -> String {
    json!(
        st.query(
            "SELECT * FROM commitments WHERE source_doc<>'t0' ORDER BY rec_id",
            &[]
        )
        .unwrap()
    )
    .to_string()
}

fn prune_all(
    ws: &Workspace,
    st: &SqliteStore,
    docs: Option<&[String]>,
    vanished: bool,
) -> (Value, Value, Value) {
    let plan = prune::plan(st, ws, docs, vanished).unwrap();
    let undo = prune::undo_doc(st, ws, &plan).unwrap();
    let done = prune::apply(st, ws, &undo).unwrap();
    (plan, undo, done)
}

fn ids(plan: &Value, key: &str) -> Vec<String> {
    let mut v: Vec<String> = plan[key]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["rec_id"].as_str().unwrap().to_string())
        .collect();
    v.sort();
    v
}

/// The same-revision redo: the target re-extracted in the other wording (records 0-2) with record 3 gone. After apply the old
/// rows stand beside the new ones. The prune removes the three SUPERSEDED rows (their sentences now have other rows) and keeps the
/// VANISHED one (no record quotes its sentence any more) unless asked; with it, the workspace equals a fresh apply of the new answer,
/// and nothing else moves.
#[test]
fn class_redo_prune_same_revision_redo_drops_superseded() {
    for form in 0..3 {
        for w in 0..2 {
            for grow in [0usize, 5, 30] {
                for vanished in [false, true] {
                    let tmp = tempfile::tempdir().unwrap();
                    let root = tmp.path().join("tks-velm");
                    let (ws, st, mut answers) = world(&root, form, w, grow);
                    let before_unrelated = unrelated(&st);
                    let gone = rid(&st, "t0", if w == 0 { RECS[3].1 } else { RECS[3].2 });
                    let nw = 1 - w;
                    let recs: Vec<Value> = RECS
                        .iter()
                        .zip(LINES)
                        .take(3)
                        .map(|((k, a, b), q)| rec(k, if nw == 0 { a } else { b }, q))
                        .collect();
                    answers.insert("t0".into(), json!({"records": recs}));
                    set_answers(&ws, &answers);
                    apply(&ws, &st);
                    assert_eq!(texts(&st, "t0").len(), 7, "form {form} w {w}: old and new rows");
                    let (plan, _undo, done) = prune_all(&ws, &st, None, vanished);
                    let n = if vanished { 4 } else { 3 };
                    assert_eq!(done["removed"], n, "form {form} w {w} grow {grow}: {plan}");
                    if vanished {
                        assert_eq!(plan["kept"], json!([]));
                    } else {
                        assert_eq!(ids(&plan, "kept"), vec![gone.clone()]);
                        assert_eq!(plan["kept"][0]["keep"], json!([prune::KEEP_VANISHED]));
                    }
                    assert_eq!(plan["by_doc"].as_object().unwrap().len(), 1);
                    // a fresh workspace given only the new answer has the same rows (and the kept vanished row)
                    let tmp2 = tempfile::tempdir().unwrap();
                    let root2 = tmp2.path().join("tks-velm");
                    let (ws2, st2, _) = world(&root2, form, w, grow);
                    if vanished {
                        st2.execute("DELETE FROM commitments", &[]).unwrap();
                    } else {
                        st2.execute("DELETE FROM commitments WHERE rec_id<>?", &[json!(gone)])
                            .unwrap();
                    }
                    set_answers(&ws2, &answers);
                    apply(&ws2, &st2);
                    assert_eq!(
                        dump(&st),
                        dump(&st2),
                        "form {form} w {w} grow {grow} vanished {vanished}"
                    );
                    assert_eq!(unrelated(&st), before_unrelated, "unrelated rows untouched");
                    // a second prune finds nothing (near-miss: an unchanged answer)
                    assert_eq!(
                        prune::plan(&st, &ws, None, vanished).unwrap()["remove"],
                        json!([])
                    );
                }
            }
        }
    }
}

/// A record that vanished from its answer (one of four, in any position) is reported as vanished and kept, and pruned when asked; a
/// record whose text changed only in case keeps its row id and is never pruned; a document without an answer is never touched.
#[test]
fn class_redo_prune_vanished_record_is_kept_unless_asked() {
    for form in 0..3 {
        for gone in 0..4 {
            for grow in [0usize, 5, 30] {
                let tmp = tempfile::tempdir().unwrap();
                let root = tmp.path().join("tks-velm");
                let (ws, st, mut answers) = world(&root, form, gone % 2, grow);
                let w = gone % 2;
                let gone_id = rid(&st, "t0", if w == 0 { RECS[gone].1 } else { RECS[gone].2 });
                let before_unrelated = unrelated(&st);
                let recs: Vec<Value> = RECS
                    .iter()
                    .zip(LINES)
                    .enumerate()
                    .filter(|(i, _)| *i != gone)
                    .map(|(i, ((k, a, b), q))| {
                        let t = if w == 0 { *a } else { *b };
                        // near-miss: the next record comes back in upper case (same row id)
                        let t = if i == (gone + 1) % 4 {
                            t.to_uppercase()
                        } else {
                            t.to_string()
                        };
                        rec(k, &t, q)
                    })
                    .collect();
                answers.insert("t0".into(), json!({"records": recs}));
                // near-miss: a document with rows and no answer
                if grow > 0 {
                    answers.remove("u0");
                }
                set_answers(&ws, &answers);
                let kept = prune::plan(&st, &ws, None, false).unwrap();
                assert_eq!(kept["remove"], json!([]), "form {form} gone {gone}");
                assert_eq!(ids(&kept, "kept"), vec![gone_id.clone()]);
                assert_eq!(kept["kept"][0]["stale"], "vanished");
                let plan = prune::plan(&st, &ws, None, true).unwrap();
                assert_eq!(
                    ids(&plan, "remove"),
                    vec![gone_id.clone()],
                    "form {form} gone {gone}"
                );
                if grow > 0 {
                    assert_eq!(plan["docs_without_answer"], json!(["u0"]));
                }
                let (_, _, done) = prune_all(&ws, &st, None, true);
                assert_eq!(done["removed"], 1);
                assert_eq!(texts(&st, "t0").len(), 3);
                assert_eq!(unrelated(&st), before_unrelated);
            }
        }
    }
}

/// A record whose quote now contains the row's quote, or is a long enough part of it (the sentence cut differently), makes the row
/// CONTAINED: pruned like a superseded one. Near-miss: a new quote that shares only a short fragment (under `MIN_CONTAINED`) leaves the
/// row vanished and kept.
#[test]
fn class_redo_prune_contained_sentence_is_pruned() {
    let tail = " Ilsa confirmed the slot on the board.";
    for form in 0..3 {
        for grow in [0usize, 5, 30] {
            // (new quote, new text, contained?)
            let cases: [(String, &str, bool); 4] = [
                (
                    format!("{}{tail}", LINES[0]),
                    "send the plan; slot confirmed",
                    true,
                ),
                (
                    "will send the brasswick plan to Ilsa".to_string(),
                    "brasswick plan goes to Ilsa",
                    true,
                ),
                (
                    "Ilsa confirmed the slot on the board.".to_string(),
                    "slot confirmed on the board",
                    false,
                ),
                (
                    "the brasswick plan".to_string(),
                    "the brasswick plan exists",
                    false,
                ),
            ];
            for (i, (q, t, cont)) in cases.iter().enumerate() {
                let tmp = tempfile::tempdir().unwrap();
                let root = tmp.path().join("tks-velm");
                let (ws, st, mut answers) = world(&root, form, 0, grow);
                let old = rid(&st, "t0", RECS[0].1);
                let mut lines = LINES.to_vec();
                let l0 = format!("{}{tail}", LINES[0]);
                lines[0] = &l0;
                std::fs::write(root.join("docs").join("t0.md"), body(form, "t0", &lines)).unwrap();
                let mut recs: Vec<Value> = RECS
                    .iter()
                    .zip(LINES)
                    .skip(1)
                    .map(|((k, a, _), q)| rec(k, a, q))
                    .collect();
                recs.push(rec("action", t, q));
                answers.insert("t0".into(), json!({"records": recs}));
                set_answers(&ws, &answers);
                apply(&ws, &st);
                let plan = prune::plan(&st, &ws, None, false).unwrap();
                if *cont {
                    assert_eq!(
                        ids(&plan, "remove"),
                        vec![old.clone()],
                        "form {form} case {i}: {plan}"
                    );
                    assert_eq!(plan["remove"][0]["stale"], "contained");
                } else {
                    assert_eq!(plan["remove"], json!([]), "form {form} case {i}");
                    assert_eq!(ids(&plan, "kept"), vec![old.clone()]);
                    assert_eq!(plan["kept"][0]["stale"], "vanished");
                }
            }
        }
    }
}

/// A stale row a person corrected (a sidecar correction from a review), that has a review-queue item, or that a confirmed fact was
/// derived from is kept and reported; a stale row with only a rule correction is pruned with it; a surviving row hidden as a
/// duplicate OF a pruned row gets its old flags back. `--docs` limits the scope.
#[test]
fn class_redo_prune_rows_with_corrections_are_kept() {
    for form in 0..3 {
        for grow in [0usize, 5, 30] {
            let tmp = tempfile::tempdir().unwrap();
            let root = tmp.path().join("tks-velm");
            let (ws, st, mut answers) = world(&root, form, 0, grow);
            let r: Vec<String> = RECS.iter().map(|x| rid(&st, "t0", x.1)).collect();
            // the redo keeps only record 3
            answers.insert(
                "t0".into(),
                json!({"records": [rec(RECS[3].0, RECS[3].1, LINES[3])]}),
            );
            set_answers(&ws, &answers);
            let u = if grow > 0 {
                Some(rid(&st, "u0", "book the orvale room 0"))
            } else {
                None
            };
            let src = ["fullreview", "review"][form % 2];
            let mut corr = Map::new();
            corr.insert(
                r[0].clone(),
                json!({"rec_id": r[0], "doc": "t0", "rules": ["fullreview"], "set": {"status": "done"}, "old": {"status": "open"},
                       "source": src}),
            );
            corr.insert(
                r[2].clone(),
                json!({"rec_id": r[2], "doc": "t0", "rules": ["stated_by"], "set": {"stated_by": "Tarq Ondell"}, "old": {"stated_by": null},
                       "source": "rule"}),
            );
            // record 3 survives; it was hidden as a copy of record 2 (rule), which goes
            st.execute(
                "UPDATE commitments SET flags='duplicate' WHERE rec_id=?",
                &[json!(r[3])],
            )
            .unwrap();
            corr.insert(
                r[3].clone(),
                json!({"rec_id": r[3], "doc": "t0", "rules": ["duplicate"], "set": {"flags": "duplicate"}, "old": {"flags": null},
                       "source": "rule", "hide": "duplicate", "canonical": r[2]}),
            );
            if let Some(u) = &u {
                corr.insert(
                    u.clone(),
                    json!({"rec_id": u, "doc": "u0", "rules": ["status"], "set": {"status": "done"}, "old": {"status": "open"}, "source": "rule"}),
                );
            }
            std::fs::write(
                crate::sidecar_path(&ws.corpus_out()),
                tks_core::pyjson::dumps_indent(&json!({"version": 1, "corrections": corr}), 1),
            )
            .unwrap();
            std::fs::write(
                ws.corpus_out().join(crate::REVIEW_QUEUE),
                json!({"version": 1, "items": [{"rec_id": r[1], "doc": "t0", "state": "open"}]}).to_string(),
            )
            .unwrap();
            // a confirmed fact derived from record 1 as well
            st.execute(
                "INSERT INTO facts (fact_id, claim_key, subject, predicate, qualifiers_json, slot_key, object, observed_at, ingested_at, \
                 assertion_mode, time_resolution, source_fidelity, source_doc, source_spans_json, extractor_ver, date_basis) VALUES \
                 ('f1','k1','tarq-ondell','owns','{}','s1','gallowmere','2030-06-11','2030-06-11','HEDGED','day','STT_SUMMARY','t0.md','[]','t',?)",
                &[json!(json!({"derive": {"rule": "owns:marker", "version": 3, "from": r[1]}}).to_string())],
            )
            .unwrap();
            // scoped to another document: nothing
            let other = vec!["u9-not-there".to_string()];
            assert_eq!(
                prune::plan(&st, &ws, Some(&other), true).unwrap()["remove"],
                json!([])
            );
            let (plan, _undo, done) = prune_all(&ws, &st, Some(&["t0".to_string()]), true);
            assert_eq!(ids(&plan, "remove"), vec![r[2].clone()], "form {form}");
            let mut kept = ids(&plan, "kept");
            let mut want = vec![r[0].clone(), r[1].clone()];
            kept.sort();
            want.sort();
            assert_eq!(kept, want);
            let k1 = plan["kept"]
                .as_array()
                .unwrap()
                .iter()
                .find(|e| e["rec_id"] == r[1].as_str())
                .unwrap()
                .clone();
            assert_eq!(k1["keep"], json!([prune::KEEP_QUEUED, prune::KEEP_FACT]));
            assert_eq!(done["released"], 1);
            assert!(
                st.query("SELECT flags FROM commitments WHERE rec_id=?", &[json!(r[3])])
                    .unwrap()[0]["flags"]
                    .is_null()
            );
            let side = crate::load_sidecar(&ws.corpus_out());
            let keys: Vec<&String> = side["corrections"].as_object().unwrap().keys().collect();
            let mut want_keys = vec![&r[0]];
            if let Some(u) = &u {
                want_keys.push(u);
            }
            assert_eq!(
                keys, want_keys,
                "the pruned row's and the released hide's corrections go, the others stay"
            );
        }
    }
}

/// The undo file restores everything byte for byte: the rows, their `row_revisions`, the released hide, and the sidecar file.
#[test]
fn class_redo_prune_undo_restores_byte_for_byte() {
    for form in 0..3 {
        for w in 0..2 {
            for grow in [0usize, 5, 30] {
                let tmp = tempfile::tempdir().unwrap();
                let root = tmp.path().join("tks-velm");
                let (ws, st, mut answers) = world(&root, form, w, grow);
                let r: Vec<String> = RECS
                    .iter()
                    .map(|x| rid(&st, "t0", if w == 0 { x.1 } else { x.2 }))
                    .collect();
                for (i, id) in r.iter().enumerate().take(2) {
                    st.execute(
                        "INSERT INTO row_revisions (row_kind, row_id, doc_id, revision, withdrawn_in_revision) VALUES ('commitment',?,?,1,?)",
                        &[json!(id), json!("t0"), if i == 0 { json!(2) } else { Value::Null }],
                    )
                    .unwrap();
                }
                st.execute(
                    "UPDATE commitments SET flags='duplicate' WHERE rec_id=?",
                    &[json!(r[3])],
                )
                .unwrap();
                let mut corr = Map::new();
                for i in 0..grow.min(3) {
                    let u = rid(&st, "u0", "book the orvale room 0");
                    if i == 0 {
                        corr.insert(u.clone(), json!({"rec_id": u, "source": "rule", "set": {"status": "done"}, "old": {"status": "open"}}));
                    }
                }
                corr.insert(r[1].clone(), json!({"rec_id": r[1], "source": "rule", "set": {"stated_by": "x"}, "old": {"stated_by": null}}));
                corr.insert(
                    r[3].clone(),
                    json!({"rec_id": r[3], "source": "rule", "set": {"flags": "duplicate"}, "old": {"flags": null}, "canonical": r[0]}),
                );
                let side_path = crate::sidecar_path(&ws.corpus_out());
                tks_tasks::json::write_json(&side_path, &json!({"version": 1, "corrections": corr}), &[])
                    .unwrap();
                let side_before = std::fs::read(&side_path).unwrap();
                let recs = vec![
                    rec(RECS[3].0, if w == 0 { RECS[3].1 } else { RECS[3].2 }, LINES[3]),
                    rec(RECS[2].0, if w == 0 { RECS[2].1 } else { RECS[2].2 }, LINES[2]),
                ];
                answers.insert("t0".into(), json!({"records": recs}));
                set_answers(&ws, &answers);
                let before = dump(&st);
                let (_plan, undo, done) = prune_all(&ws, &st, None, true);
                assert_eq!(done["removed"], 2);
                assert_eq!(done["row_revisions"], 2);
                assert_eq!(done["released"], 1);
                assert_ne!(dump(&st), before);
                let back = prune::restore(&st, &ws, &undo).unwrap();
                assert_eq!(back["restored"], 2);
                assert_eq!(back["sidecar_identical"], true, "form {form} w {w} grow {grow}");
                assert_eq!(dump(&st), before, "form {form} w {w} grow {grow}");
                assert_eq!(std::fs::read(&side_path).unwrap(), side_before);
                // a second restore changes nothing (the rows are present)
                let again = prune::restore(&st, &ws, &undo).unwrap();
                assert_eq!(
                    (again["restored"].clone(), again["present"].clone()),
                    (json!(0), json!(2))
                );
                assert_eq!(dump(&st), before);
            }
        }
    }
}

/// The sentences of the PR-1 target document: one sentence holding an action and a risk, one holding two actions, an action, an
/// action whose sentence a longer record contains, and an action re-extracted as a milestone.
const PR_LINES: [&str; 5] = [
    "Tarq will send the brasswick plan to Ilsa by Friday, and the fennoch vendor may slip the delivery.",
    "Ilsa will book the orvale room and Tarq will draft the gallowmere agenda.",
    "Tarq will close the kestrine ticket.",
    "We decided Tarq will review the yarrowby launch checklist on Monday.",
    "Tarq will ship the velm dashboard by 2030-06-20.",
];

/// `class_redo_prune_pairs_one_record_of_its_kind_per_row` (debt7-fix PR-1): a stale row is SUPERSEDED (or CONTAINED) only by a
/// record of its sentence with the same or a compatible kind (an action and a milestone), and one record stands for one stale row.
/// A same-revision redo of the target in two wordings x mail / ticket / chat x 0 / 5 / 30 unrelated documents: the action of the
/// action-and-risk sentence, one action of the two-action sentence (the one sharing the record's words) and the action re-extracted as
/// a milestone are pruned. Near misses kept and reported as vanished: the risk of that sentence re-extracted as nothing (`kind`: its
/// sentence's one record is an action), the second action of the two-action sentence (`taken`), an open action re-extracted as a done
/// event, and an action whose sentence a longer decision contains. With `--vanished` every stale row goes, as before.
#[test]
fn class_redo_prune_pairs_one_record_of_its_kind_per_row() {
    let first = |w: usize| -> Vec<Value> {
        let t = |a: &str, b: &str| if w == 0 { a.to_string() } else { b.to_string() };
        vec![
            rec(
                "action",
                &t("send the brasswick plan to Ilsa", "send Ilsa the brasswick plan"),
                PR_LINES[0],
            ),
            rec(
                "risk",
                &t(
                    "fennoch vendor may slip the delivery",
                    "the delivery may slip at fennoch",
                ),
                PR_LINES[0],
            ),
            rec(
                "action",
                &t("Ilsa books the orvale room", "book the orvale room"),
                PR_LINES[1],
            ),
            rec(
                "action",
                &t("Tarq drafts the gallowmere agenda", "draft the gallowmere agenda"),
                PR_LINES[1],
            ),
            rec(
                "action",
                &t("close the kestrine ticket", "the kestrine ticket gets closed"),
                PR_LINES[2],
            ),
            rec(
                "action",
                &t(
                    "review the yarrowby launch checklist",
                    "yarrowby launch checklist review",
                ),
                "Tarq will review the yarrowby launch checklist",
            ),
            rec(
                "action",
                &t("ship the velm dashboard", "the velm dashboard ships"),
                PR_LINES[4],
            ),
        ]
    };
    let redo = |w: usize| -> Vec<Value> {
        let t = |a: &str, b: &str| if w == 0 { a.to_string() } else { b.to_string() };
        vec![
            rec(
                "action",
                &t(
                    "Tarq sends Ilsa the brasswick plan by Friday",
                    "brasswick plan to Ilsa by Friday",
                ),
                PR_LINES[0],
            ),
            rec(
                "action",
                &t(
                    "draft the gallowmere agenda for the meeting",
                    "gallowmere agenda drafted by Tarq",
                ),
                PR_LINES[1],
            ),
            json!({"kind": "event", "text": t("the kestrine ticket was closed", "kestrine ticket closed"), "quote": PR_LINES[2],
                   "owner": "Tarq Ondell", "status": "done"}),
            rec(
                "decision",
                &t(
                    "Tarq reviews the yarrowby checklist on Monday",
                    "yarrowby checklist review on Monday",
                ),
                PR_LINES[3],
            ),
            rec(
                "milestone",
                &t(
                    "velm dashboard shipped by 2030-06-20",
                    "the velm dashboard ship date",
                ),
                PR_LINES[4],
            ),
        ]
    };
    for form in 0..3 {
        for w in 0..2 {
            for grow in [0usize, 5, 30] {
                for vanished in [false, true] {
                    let tmp = tempfile::tempdir().unwrap();
                    let root = tmp.path().join("tks-velm");
                    let (ws, st, mut answers) = world(&root, form, w, grow);
                    add_doc(&root, "p0", &body(form, "p0", &PR_LINES));
                    answers.insert("p0".into(), json!({"records": first(w)}));
                    set_answers(&ws, &answers);
                    apply(&ws, &st);
                    let old = |text: &str| rid(&st, "p0", text);
                    let firsts = first(w);
                    let id = |i: usize| old(firsts[i]["text"].as_str().unwrap());
                    let (act, risk, two1, two2, closed, held, ship) =
                        (id(0), id(1), id(2), id(3), id(4), id(5), id(6));
                    answers.insert("p0".into(), json!({"records": redo(w)}));
                    set_answers(&ws, &answers);
                    apply(&ws, &st);
                    let docs = vec!["p0".to_string()];
                    let plan = prune::plan(&st, &ws, Some(&docs), vanished).unwrap();
                    let mut want_remove = vec![act.clone(), two2.clone(), ship.clone()];
                    let mut want_kept = vec![risk.clone(), two1.clone(), closed.clone(), held.clone()];
                    if vanished {
                        want_remove.append(&mut want_kept);
                    }
                    want_remove.sort();
                    want_kept.sort();
                    let ctx = format!("form {form} w {w} grow {grow} vanished {vanished}");
                    assert_eq!(ids(&plan, "remove"), want_remove, "{ctx}: {plan:#}");
                    assert_eq!(ids(&plan, "kept"), want_kept, "{ctx}: {plan:#}");
                    let by: std::collections::BTreeMap<String, Value> = plan["remove"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .chain(plan["kept"].as_array().unwrap())
                        .map(|x| (x["rec_id"].as_str().unwrap().to_string(), x.clone()))
                        .collect();
                    for (i, state, note) in [
                        (&act, "superseded", None),
                        (&two2, "superseded", None),
                        (&ship, "superseded", None),
                        (&risk, "vanished", Some("kind")),
                        (&two1, "vanished", Some("taken")),
                        (&closed, "vanished", Some("kind")),
                        (&held, "vanished", Some("kind")),
                    ] {
                        assert_eq!(by[i]["stale"], json!(state), "{ctx} {i}");
                        assert_eq!(by[i].get("quoted").cloned(), note.map(|n| json!(n)), "{ctx} {i}");
                    }
                }
            }
        }
    }
}

/// `class_undo_run_restores_every_pass_newest_first` (debt7-fix UNDO-1): a daily post-pass writes a prune undo file and one fix undo
/// file per fix pass (`prune-undo.json`, then `cfix-undo.json`, `cfix-undo-2.json`); undoing every file of the run newest first
/// (`ops::run_undo_files`, `ops::undo_run`) gives back the rows, their revisions and the corrections sidecar exactly as before the
/// post-pass. mail / ticket / chat x two wordings x 0 / 5 / 30 unrelated documents x one, two or three fix passes. Near miss: undoing
/// only the first fix file (the SOP's old instruction) does not: the later passes' rows stay changed with no correction behind them.
#[test]
fn class_undo_run_restores_every_pass_newest_first() {
    use crate::ops;
    // the order of the files of a run
    let tmp = tempfile::tempdir().unwrap();
    for f in [
        "cfix-undo.json",
        "cfix-undo-2.json",
        "cfix-undo-10.json",
        "prune-undo.json",
        "prune-undo-2.json",
        "cfix-undo-x.json",
        "notes.json",
    ] {
        std::fs::write(tmp.path().join(f), "{}").unwrap();
    }
    let names: Vec<String> = ops::run_undo_files(tmp.path())
        .iter()
        .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
        .collect();
    assert_eq!(
        names,
        [
            "cfix-undo-10.json",
            "cfix-undo-2.json",
            "cfix-undo.json",
            "prune-undo-2.json",
            "prune-undo.json"
        ]
    );
    for form in 0..3 {
        for w in 0..2 {
            for grow in [0usize, 5, 30] {
                for passes in 1..=3usize {
                    let ctx = format!("form {form} w {w} grow {grow} passes {passes}");
                    let r = post_pass(form, w, grow, passes);
                    let files = ops::run_undo_files(&r.post);
                    assert_eq!(files.len(), passes + 1, "{ctx}");
                    let mut prunes = std::collections::BTreeMap::new();
                    prunes.insert(r.post.join("prune-undo.json"), r.undo.clone());
                    let u = ops::undo_run(&r.st, &r.ws, &files, &prunes, true).unwrap();
                    assert_eq!(u["undone"].as_array().unwrap().len(), passes + 1, "{ctx}");
                    assert_eq!(dump(&r.st), r.rows0, "{ctx}: rows");
                    assert_eq!(sidecar_text_of(&r.ws), r.side0, "{ctx}: sidecar");
                    if passes > 1 {
                        // near miss: the first fix file alone (then the prune) leaves the later passes' rows changed
                        let n = post_pass(form, w, grow, passes);
                        let only = vec![n.post.join("cfix-undo.json"), n.post.join("prune-undo.json")];
                        let mut prunes = std::collections::BTreeMap::new();
                        prunes.insert(n.post.join("prune-undo.json"), n.undo.clone());
                        ops::undo_run(&n.st, &n.ws, &only, &prunes, true).unwrap();
                        assert_ne!(dump(&n.st), n.rows0, "{ctx}: one fix file undoes the run");
                    }
                }
            }
        }
    }
}

/// The corrections of the sidecar (an absent sidecar holds none).
fn sidecar_text_of(ws: &Workspace) -> String {
    crate::load_sidecar(&ws.corpus_out())["corrections"].to_string()
}

struct PostPass {
    _tmp: tempfile::TempDir,
    ws: Workspace,
    st: SqliteStore,
    post: std::path::PathBuf,
    undo: Value,
    rows0: String,
    side0: String,
}

/// A world after a run's reconcile (the target re-extracted in the other wording, record 3 gone), then its post-pass: the prune with
/// its undo file, then `passes` fix passes, each with its own undo file and a correction on a row of the target (the third pass sets
/// back a row the first changed).
fn post_pass(form: usize, w: usize, grow: usize, passes: usize) -> PostPass {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("tks-velm");
    let (ws, st, mut answers) = world(&root, form, w, grow);
    let nw = 1 - w;
    let recs: Vec<Value> = RECS
        .iter()
        .zip(LINES)
        .take(3)
        .map(|((k, a, b), q)| rec(k, if nw == 0 { a } else { b }, q))
        .collect();
    answers.insert("t0".into(), json!({"records": recs}));
    set_answers(&ws, &answers);
    apply(&ws, &st);
    let (rows0, side0) = (dump(&st), sidecar_text_of(&ws));
    let post = tmp.path().join("run").join("postpass");
    std::fs::create_dir_all(&post).unwrap();
    let docs = vec!["t0".to_string()];
    let plan = prune::plan(&st, &ws, Some(&docs), false).unwrap();
    let mut undo = prune::undo_doc(&st, &ws, &plan).unwrap();
    undo["kind"] = json!(prune::KIND);
    undo["workspace"] = json!(root.display().to_string());
    std::fs::write(post.join("prune-undo.json"), undo.to_string()).unwrap();
    prune::apply(&st, &ws, &undo).unwrap();
    let live: Vec<String> = st
        .query(
            "SELECT rec_id FROM commitments WHERE source_doc='t0' ORDER BY rec_id",
            &[],
        )
        .unwrap()
        .iter()
        .map(|r| r["rec_id"].as_str().unwrap().to_string())
        .collect();
    for p in 0..passes {
        let rid = &live[[0, 1, 0][p] % live.len()];
        let to = ["done", "blocked", "open"][p];
        let corr = json!({rid.clone(): {"set": {"status": to}, "old": {"status": "open"},
                          "rules": ["thread"], "source": "rule", "reason": format!("pass {p}")}});
        let f = if p == 0 {
            post.join("cfix-undo.json")
        } else {
            post.join(format!("cfix-undo-{}.json", p + 1))
        };
        crate::ops::apply(&st, &ws, &json!({"corrections": corr}), &f, false).unwrap();
    }
    assert_ne!(
        (dump(&st), sidecar_text_of(&ws)),
        (rows0.clone(), side0.clone()),
        "the post-pass changed something"
    );
    PostPass {
        _tmp: tmp,
        ws,
        st,
        post,
        undo,
        rows0,
        side0,
    }
}
