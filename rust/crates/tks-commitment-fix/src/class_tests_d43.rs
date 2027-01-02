//! Class test of D43: a reconcile keeps the commitment fix hides while the row's evidence is unchanged.
//! `commitments apply` (the store write of `passes reconcile`, `tasks.reconcile` and the daily finish) derives a row's flags again
//! from its record, which drops a fix's hide flag (`duplicate`, `template,noise`, `stale`); `reapply_corrections` put it back only
//! when no other column of the same correction had moved, and put it back even when the row's document had changed. Now the hide is
//! kept while the evidence the correction was applied on (D58's evidence: the documents its rule reads and the row's extracted
//! words) is unchanged, whatever other column the reconcile wrote, and dropped when the evidence changed, so the row is planned
//! again.
//! Generated worlds: hide kind (duplicate through the real rule, template and stale corrections) x reconcile variant x mail /
//! ticket / chat x 0 / 20 unrelated documents. Near misses: another row of the document is rewritten, an unrelated document is
//! edited. Invented names, years 2029-2031.
#![allow(
    clippy::too_many_lines,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic
)] // class tests

use std::path::Path;

use serde_json::{Map, Value, json};
use tks_store::{OpenMode, SqliteStore, Store};
use tks_workspace::Workspace;

use crate::ops;

fn layout(root: &Path) {
    std::fs::create_dir_all(root.join("docs")).unwrap();
    std::fs::create_dir_all(root.join("out").join("c_responses")).unwrap();
    std::fs::write(root.join("seed.json"), "{}").unwrap();
    std::fs::write(root.join("manifest.json"), "{}").unwrap();
    let wj = json!({"created_at": "2030-01-01T00:00:00Z", "location": {"backend": "sqlite", "path": "tks.db"}, "name": "tks-quill",
                    "ontology_version": 5, "poc": {"corpus_dir": ".", "out_dir": "out"}, "policies": {}});
    std::fs::write(root.join("workspace.json"), wj.to_string()).unwrap();
}

fn open(root: &Path) -> (Workspace, SqliteStore) {
    let ws = Workspace::open(root, false, None).unwrap();
    let st = SqliteStore::open(&ws.db_path, OpenMode::ReadWrite, "2031-01-10T00:00:00Z").unwrap();
    st.ensure_commitments().unwrap();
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

fn set_answers(ws: &Workspace, answers: &Map<String, Value>) {
    std::fs::create_dir_all(ws.corpus_out().join("c_responses")).unwrap();
    std::fs::write(
        ws.corpus_out().join("c_responses").join("batch-passes.json"),
        Value::Object(answers.clone()).to_string(),
    )
    .unwrap();
}

/// The store write of a reconcile (`tasks.reconcile` -> `commitments::apply_selected`), every document.
fn reconcile(ws: &Workspace, st: &SqliteStore) {
    tks_engine::commitments::apply_selected(ws, st, None, false).unwrap();
}

fn col(st: &SqliteStore, rid: &str, c: &str) -> Value {
    st.query(
        &format!("SELECT {c} FROM commitments WHERE rec_id=?"),
        &[json!(rid)],
    )
    .unwrap()
    .remove(0)
    .get(c)
    .cloned()
    .unwrap_or(Value::Null)
}

fn rid(st: &SqliteStore, doc: &str, quote: &str) -> String {
    st.query(
        "SELECT rec_id FROM commitments WHERE source_doc=? AND quote=?",
        &[json!(doc), json!(quote)],
    )
    .unwrap()
    .remove(0)["rec_id"]
        .as_str()
        .unwrap()
        .to_string()
}

fn hidden(st: &SqliteStore, rid: &str) -> Option<&'static str> {
    crate::hidden_reason(col(st, rid, "flags").as_str())
}

/// Document `doc` in `form` (0 mail, 1 ticket, 2 chat) holding `lines`.
fn body(form: usize, doc: &str, i: usize, lines: &[&str]) -> String {
    let l = lines.join("\n");
    match form {
        0 => format!("Source: email\nSubject: Quill {doc}\nFrom: Brannoch Vel\nDate: 2030-03-1{i}\n\n{l}\n"),
        1 => format!(
            "Source: ticket\nId: 4c2{i:05}-0000-4000-8000-000000000000\nSubject: Quill {doc}\nDate: 2030-03-1{i}\n\n{l}\n"
        ),
        _ => format!(
            "Source: slack\nSubject: #quill-{doc}\nDate: 2030-03-1{i}\n\n--- orvane @ 2030-03-1{i}T09:00:00Z\n{l}\n"
        ),
    }
}

/// The item both documents state (the copy in `b` is a cross-document duplicate of the one in `a`), and one more item of `b`.
/// A writer and the day it was written, as a record gives them.
type Who<'a> = Option<(&'a str, &'a str)>;

const ITEM: &str = "Brannoch will send the tollmere rollout checklist to Ysolde by Thursday.";
const OTHER: &str = "Ysolde asked who owns the pellacorn migration runbook.";

fn rec(quote: &str, text: &str, stated: Option<(&str, &str)>) -> Value {
    let mut r = json!({"kind": "action", "text": text, "quote": quote, "owner": "Brannoch Vel", "owner_unverified": true});
    if let Some((by, at)) = stated {
        r["stated_by"] = json!(by);
        r["stated_at"] = json!(at);
    }
    r
}

#[derive(Clone, Copy, Debug)]
enum Hide {
    /// rule `duplicate` across documents (the real plan)
    Duplicate,
    /// rule `template`'s correction (`template,noise`)
    Template,
    /// rule `stale`'s correction
    Stale,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Change {
    /// the same answers again
    Same,
    /// the reconcile writes another `stated_at` for the row (the correction set one): a column moved, the evidence did not
    StatedAt,
    /// the reconcile writes another writer for the row (the correction set one)
    StatedBy,
    /// the row's own document file is edited (the evidence changed)
    EditOwnDoc,
    /// the canonical's document is edited (a duplicate's evidence reads it)
    EditCanonicalDoc,
    /// near miss: another row of the same document gets another writer
    OtherRow,
    /// near miss: an unrelated document is edited
    EditUnrelated,
}

const CHANGES: [Change; 7] = [
    Change::Same,
    Change::StatedAt,
    Change::StatedBy,
    Change::EditOwnDoc,
    Change::EditCanonicalDoc,
    Change::OtherRow,
    Change::EditUnrelated,
];

fn world(hide: Hide, change: Change, form: usize, grow: usize) {
    let name = format!("{hide:?} {change:?} form {form} +{grow}");
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("tks-quill");
    layout(&root);
    let lines_b = [ITEM, OTHER];
    add_doc(&root, "qa", "2030-03-11", &body(form, "qa", 1, &[ITEM]));
    add_doc(&root, "qb", "2030-03-12", &body(form, "qb", 2, &lines_b));
    for j in 0..grow {
        add_doc(
            &root,
            &format!("qx{j}"),
            "2030-03-13",
            &format!(
                "Subject: Quill kettle rota {j}\n\nThe kettle in the north kitchen needs descaling, round {j}.\n"
            ),
        );
    }
    let (ws, st) = open(&root);
    let text = "send the tollmere rollout checklist to Ysolde";
    let other_text = "find the owner of the pellacorn migration runbook";
    // the answers: the writer of the item in `qa`, in `qb`, and of the other row of `qb`
    let answers = |stated_a: Who<'_>, stated_b: Who<'_>, stated_other: Who<'_>| -> Map<String, Value> {
        let mut m = Map::new();
        m.insert(
            "qa".into(),
            json!({"records": [rec(ITEM, text, stated_a)], "entities": []}),
        );
        m.insert(
            "qb".into(),
            json!({"records": [rec(ITEM, text, stated_b), rec(OTHER, other_text, stated_other)], "entities": []}),
        );
        for j in 0..grow {
            m.insert(format!("qx{j}"), json!({"records": [], "entities": []}));
        }
        m
    };
    set_answers(&ws, &answers(None, None, None));
    reconcile(&ws, &st);
    let (ra, rb, ro) = (rid(&st, "qa", ITEM), rid(&st, "qb", ITEM), rid(&st, "qb", OTHER));
    assert_eq!(
        col(&st, &rb, "flags"),
        json!("owner_unverified"),
        "{name}: derived flag"
    );
    // a fix before the hide sets each item row's writer (as rule `stated_by` does), so the hide's correction also sets `stated_by`
    let who = ("Corvayne Thule", "2030-03-12");
    let mut pre = Map::new();
    for (r, d) in [(&ra, "qa"), (&rb, "qb")] {
        pre.insert(r.clone(), json!({"rec_id": r, "doc": d, "rules": ["stated_by"], "source": "rule",
            "set": {"stated_by": who.0, "stated_at": who.1, "flags": "owner_unverified,fix_stated_by"},
            "old": {"stated_by": null, "stated_at": null, "flags": "owner_unverified"}, "evidence": ["stated_by: the message block"]}));
    }
    ops::apply(
        &st,
        &ws,
        &json!({"corrections": pre}),
        &ws.out_dir.join("undo-0.json"),
        false,
    )
    .unwrap();
    let day = chrono::NaiveDate::from_ymd_opt(2030, 9, 20);
    // (the hidden row, its document, the canonical's document)
    let (copy, copy_doc, canon_doc, want) = match hide {
        Hide::Duplicate => {
            let plan = ops::plan(&st, &ws, &["duplicate"], None, day).unwrap();
            let corr = plan["corrections"].as_object().unwrap();
            assert_eq!(corr.len(), 1, "{name}: one copy is planned: {plan}");
            let (c, e) = corr.iter().next().unwrap();
            assert_eq!(
                e["canonical"].as_str(),
                Some(if *c == ra { rb.as_str() } else { ra.as_str() }),
                "{name}"
            );
            ops::apply(&st, &ws, &plan, &ws.out_dir.join("undo-1.json"), false).unwrap();
            let (cd, kd) = if *c == ra { ("qa", "qb") } else { ("qb", "qa") };
            (c.clone(), cd, kd, "duplicate")
        }
        Hide::Template | Hide::Stale => {
            let (rule, flags, why) = if matches!(hide, Hide::Template) {
                (
                    "template",
                    "owner_unverified,fix_stated_by,template,noise",
                    "noise",
                )
            } else {
                ("stale", "owner_unverified,fix_stated_by,stale", "stale")
            };
            let plan = json!({"corrections": {rb.clone(): {"rec_id": rb, "doc": "qb", "rules": [rule], "source": "rule",
                "set": {"flags": flags}, "old": {"flags": "owner_unverified,fix_stated_by"}, "evidence": [format!("{rule}: invented")],
                "hide": why}}});
            ops::apply(&st, &ws, &plan, &ws.out_dir.join("undo-1.json"), false).unwrap();
            (rb.clone(), "qb", "qa", why)
        }
    };
    let canon = if copy == ra { rb.clone() } else { ra.clone() };
    assert_eq!(hidden(&st, &copy), Some(want), "{name}: hidden by the fix");
    assert_eq!(hidden(&st, &canon), None, "{name}: the canonical is shown");
    // the reconcile: the new writer goes to the hidden row's record
    let on_copy = |w: Who<'static>| -> Map<String, Value> {
        if copy_doc == "qa" {
            answers(w, None, None)
        } else {
            answers(None, w, None)
        }
    };
    let mut ans = match change {
        Change::StatedAt => on_copy(Some((who.0, "2030-03-14"))),
        Change::StatedBy => on_copy(Some(("Merrow Tasq", who.1))),
        Change::OtherRow => answers(None, None, Some(("Merrow Tasq", "2030-03-14"))),
        _ => answers(None, None, None),
    };
    let edit = |doc: &str| {
        let p = root.join("docs").join(format!("{doc}.md"));
        let mut t = std::fs::read_to_string(&p).unwrap();
        t.push_str("Addendum: the tollmere window moved to the afternoon.\n");
        std::fs::write(&p, t).unwrap();
    };
    match change {
        Change::EditOwnDoc => edit(copy_doc),
        Change::EditCanonicalDoc => edit(canon_doc),
        Change::EditUnrelated => {
            add_doc(
                &root,
                "qz",
                "2030-03-15",
                "Subject: Quill lunch\n\nLunch moves to noon.\n",
            );
            ans.insert("qz".into(), json!({"records": [], "entities": []}));
            edit("qz");
        }
        _ => {}
    }
    set_answers(&ws, &ans);
    reconcile(&ws, &st);
    let evidence_changed = match change {
        Change::EditOwnDoc => true,
        // a template or stale correction reads only the row's own document
        Change::EditCanonicalDoc => matches!(hide, Hide::Duplicate),
        _ => false,
    };
    if evidence_changed {
        assert_eq!(
            hidden(&st, &copy),
            None,
            "{name}: the evidence changed, so the hide is dropped and the row is planned again"
        );
        if matches!(hide, Hide::Duplicate) {
            let plan = ops::plan(&st, &ws, &["duplicate"], None, day).unwrap();
            assert!(
                plan["corrections"].get(&copy).is_some(),
                "{name}: the copy is planned again: {plan}"
            );
        }
    } else {
        assert_eq!(
            hidden(&st, &copy),
            Some(want),
            "{name}: the fix's hide survives a reconcile on unchanged evidence (flags {})",
            col(&st, &copy, "flags")
        );
        if matches!(hide, Hide::Duplicate) {
            let plan = ops::plan(&st, &ws, &["duplicate"], None, day).unwrap();
            assert!(
                plan["corrections"].get(&copy).is_none(),
                "{name}: nothing to plan again for the copy: {plan}"
            );
        }
    }
    if change == Change::StatedBy {
        assert_eq!(
            col(&st, &copy, "stated_by"),
            json!("Merrow Tasq"),
            "{name}: the reconcile's writer stays (only the hide is kept)"
        );
    }
    // the other rows are what the reconcile wrote
    assert_eq!(hidden(&st, &canon), None, "{name}: the canonical is shown");
    assert_eq!(hidden(&st, &ro), None, "{name}: the other row is shown");
    if change == Change::OtherRow {
        assert_eq!(
            col(&st, &ro, "stated_by"),
            json!("Merrow Tasq"),
            "{name}: the other row's new writer"
        );
    }
}

#[test]
fn class_reconcile_keeps_fix_hides() {
    let mut failed: Vec<String> = Vec::new();
    let mut n = 0;
    for hide in [Hide::Duplicate, Hide::Template, Hide::Stale] {
        for change in CHANGES {
            for form in 0..3 {
                for grow in [0, 20] {
                    n += 1;
                    if std::panic::catch_unwind(|| world(hide, change, form, grow)).is_err() {
                        failed.push(format!("{hide:?} {change:?} form {form} +{grow}"));
                    }
                }
            }
        }
    }
    assert!(
        failed.is_empty(),
        "{} of {n} worlds failed: {failed:?}",
        failed.len()
    );
}
