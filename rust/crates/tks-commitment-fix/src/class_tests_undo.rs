//! D06 class tests: an undo never overwrites a later write. `commitments fix undo` put every saved column of every row back,
//! whatever happened to the row after the apply: a later reconcile, a later review answer or a person's edit of the same row was
//! lost, and the corrections sidecar was replaced whole (dropping the later corrections of other rows). The prune restore did the
//! same for the rows whose duplicate hide it released.
//!
//! Generated worlds: 1 / 3 / 7 rows, the later write on the first, a middle or the last row, before or after an unrelated apply,
//! three kinds of later write (a reconcile of a new revision rewriting the column, a review answer through `apply`, a person's
//! direct edit); an undo file of the old format (no `after`). Near misses that must still restore: no later write, a later
//! write to another row, a later write to a column the apply did not change, a later write that sets the value the apply set.
//! Invented names, years 2029-2031.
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

use crate::{load_sidecar, ops, prune, sidecar_path};

const NAMES: [&str; 7] = [
    "Orla Venn",
    "Tamsin Grue",
    "Pell Arkwright",
    "Ines Calloway",
    "Bram Oduya",
    "Sefa Lindqvist",
    "Wren Halloran",
];

fn layout(root: &Path) {
    std::fs::create_dir_all(root.join("docs")).unwrap();
    std::fs::create_dir_all(root.join("out")).unwrap();
    std::fs::write(root.join("seed.json"), "{}").unwrap();
    std::fs::write(root.join("manifest.json"), "{}").unwrap();
    let wj = json!({"created_at": "2030-01-01T00:00:00Z", "location": {"backend": "sqlite", "path": "tks.db"}, "name": "tks-quarn",
                    "ontology_version": 5, "poc": {"corpus_dir": ".", "out_dir": "out"}, "policies": {}});
    std::fs::write(root.join("workspace.json"), wj.to_string()).unwrap();
}

fn open(root: &Path) -> (Workspace, SqliteStore) {
    let ws = Workspace::open(root, false, None).unwrap();
    let st = SqliteStore::open(&ws.db_path, OpenMode::ReadWrite, "2031-01-10T00:00:00Z").unwrap();
    st.ensure_commitments().unwrap();
    (ws, st)
}

fn rid(i: usize) -> String {
    format!("cq{i:02}")
}

/// `n` open actions of invented owners, due in 2030.
fn seed_rows(st: &SqliteStore, n: usize) {
    for i in 0..n {
        st.execute(
            "INSERT INTO commitments (rec_id, kind, text, owner_surface, due, status, source_doc, observed_at, quote, \
             extractor_ver, flags) VALUES (?, 'action', ?, ?, ?, 'open', ?, '2030-04-02', ?, 'v1', '')",
            &[
                json!(rid(i)),
                json!(format!("Send the mooring survey {i} to the harbour board")),
                json!(NAMES[i % NAMES.len()]),
                json!(format!("2030-05-{:02}", 10 + i)),
                json!(format!("mt-2030040{}-01", i % 9)),
                json!(format!("{} sends the mooring survey {i}", NAMES[i % NAMES.len()])),
            ],
        )
        .unwrap();
    }
}

fn get(st: &SqliteStore, id: &str, col: &str) -> Value {
    st.query(
        &format!("SELECT {col} FROM commitments WHERE rec_id=?"),
        &[json!(id)],
    )
    .unwrap()
    .remove(0)
    .remove(col)
    .unwrap_or(Value::Null)
}

/// A rule plan moving each row of `ids` to a new due date and status `done`.
fn rule_plan(st: &SqliteStore, ids: &[String], year: i32) -> Value {
    let mut corr = Map::new();
    for (k, id) in ids.iter().enumerate() {
        corr.insert(
            id.clone(),
            json!({"old": {"due": get(st, id, "due"), "status": get(st, id, "status")},
                   "set": {"due": format!("{year}-07-{:02}", 1 + k), "status": "done"},
                   "rules": ["done_evidence"], "evidence": [format!("mt-{year}0611-02")], "source": "rule"}),
        );
    }
    json!({"corrections": corr})
}

/// A review answer through `apply` (what `clarifications.apply_pack` / `fix answer` write): the row is still open.
fn review_answer(st: &SqliteStore, ws: &Workspace, id: &str, undo: &Path) {
    let plan = json!({"corrections": {id: {"old": {"status": get(st, id, "status")}, "set": {"status": "open"},
                                            "rules": [], "evidence": [], "source": "review"}}});
    ops::apply(st, ws, &plan, undo, false).unwrap();
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Later {
    /// a reconcile of a new revision rewrites the due date the apply set
    Reconcile,
    /// a review answer (through `apply`) sets the status back to open
    Review,
    /// a person edits the owner and the due date by hand
    Person,
    /// near miss: no later write
    Nothing,
    /// near miss: a later write to a row the apply did not change
    OtherRow,
    /// near miss: a later write to a column the apply did not change
    OtherColumn,
    /// near miss: a later write that sets exactly what the apply set
    SameValue,
}

struct Case {
    name: &'static str,
    rows: usize,
    /// the row of the later write (an index; `rows` = a row outside the apply)
    at: usize,
    later: Later,
    /// an unrelated apply on another row before the later write
    interleave: bool,
    year: i32,
}

fn cases() -> Vec<Case> {
    let mut v = Vec::new();
    for (later, year) in [
        (Later::Reconcile, 2029),
        (Later::Review, 2030),
        (Later::Person, 2031),
        (Later::Nothing, 2029),
        (Later::OtherRow, 2030),
        (Later::OtherColumn, 2031),
        (Later::SameValue, 2029),
    ] {
        for (rows, at, interleave) in [(1, 0, false), (3, 1, true), (7, 6, false), (7, 0, true)] {
            v.push(Case {
                name: "",
                rows,
                at: if later == Later::OtherRow { rows } else { at },
                later,
                interleave,
                year,
            });
        }
    }
    for (i, c) in v.iter_mut().enumerate() {
        c.name = Box::leak(
            format!(
                "{:?} rows={} at={} interleave={} #{i}",
                c.later, c.rows, c.at, c.interleave
            )
            .into_boxed_str(),
        );
    }
    v
}

#[test]
fn class_undo_never_overwrites_a_later_write() {
    for c in cases() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        layout(root);
        let (ws, st) = open(root);
        // one row more than the apply touches (the target of `OtherRow` and of the interleaved apply)
        seed_rows(&st, c.rows + 2);
        let ids: Vec<String> = (0..c.rows).map(rid).collect();
        let before: Vec<(Value, Value, Value)> = ids
            .iter()
            .map(|id| {
                (
                    get(&st, id, "due"),
                    get(&st, id, "status"),
                    get(&st, id, "owner_surface"),
                )
            })
            .collect();
        let undo = root.join("out").join("undo").join("fix-1.json");
        ops::apply(&st, &ws, &rule_plan(&st, &ids, c.year), &undo, false).unwrap();
        let written: Value = serde_json::from_str(&std::fs::read_to_string(&undo).unwrap()).unwrap();
        assert_eq!(written["version"], json!(crate::UNDO_VERSION), "{}", c.name);
        let issues = tks_schema::validate_file("state/commitment_fix_undo.schema.json", &written);
        assert!(
            issues.is_empty(),
            "{}: the undo file matches its schema: {issues:?}",
            c.name
        );
        let extra = rid(c.rows + 1);
        if c.interleave {
            ops::apply(
                &st,
                &ws,
                &rule_plan(&st, std::slice::from_ref(&extra), c.year),
                &root.join("out/undo/fix-x.json"),
                false,
            )
            .unwrap();
        }
        let target = rid(c.at);
        let mut kept: Option<(&str, Value)> = None;
        match c.later {
            Later::Reconcile => {
                st.execute(
                    "UPDATE commitments SET due=? WHERE rec_id=?",
                    &[json!(format!("{}-09-30", c.year)), json!(target)],
                )
                .unwrap();
                kept = Some(("due", json!(format!("{}-09-30", c.year))));
            }
            Later::Review => {
                review_answer(&st, &ws, &target, &root.join("out/undo/review-1.json"));
                kept = Some(("status", json!("open")));
            }
            Later::Person => {
                st.execute(
                    "UPDATE commitments SET owner_surface=?, due=? WHERE rec_id=?",
                    &[
                        json!("Hedda Moorcroft"),
                        json!(format!("{}-11-02", c.year)),
                        json!(target),
                    ],
                )
                .unwrap();
                kept = Some(("due", json!(format!("{}-11-02", c.year))));
            }
            Later::OtherRow => {
                st.execute(
                    "UPDATE commitments SET due=? WHERE rec_id=?",
                    &[json!(format!("{}-12-01", c.year)), json!(target)],
                )
                .unwrap();
            }
            Later::OtherColumn => {
                st.execute(
                    "UPDATE commitments SET owner_surface=? WHERE rec_id=?",
                    &[json!("Hedda Moorcroft"), json!(target)],
                )
                .unwrap();
            }
            Later::SameValue => {
                let due = get(&st, &target, "due");
                st.execute(
                    "UPDATE commitments SET due=?, status='done' WHERE rec_id=?",
                    &[due, json!(target)],
                )
                .unwrap();
            }
            Later::Nothing => {}
        }
        let r = ops::undo(&st, &ws, &undo, false).unwrap();
        for (i, id) in ids.iter().enumerate() {
            let (due, status, owner) = &before[i];
            if *id == target
                && let Some((col, v)) = &kept
            {
                assert_eq!(
                    &get(&st, id, col),
                    v,
                    "{}: the later write of {id}.{col} is kept",
                    c.name
                );
                let skipped = r["skipped"].as_array().cloned().unwrap_or_default();
                assert!(
                    skipped
                        .iter()
                        .any(|s| s["rec_id"] == json!(id) && s["column"] == json!(col)),
                    "{}: {id} reported as kept: {r}",
                    c.name
                );
                continue;
            }
            assert_eq!(&get(&st, id, "due"), due, "{}: {id} due restored: {r}", c.name);
            assert_eq!(
                &get(&st, id, "status"),
                status,
                "{}: {id} status restored: {r}",
                c.name
            );
            if c.later == Later::OtherColumn && *id == target {
                assert_eq!(
                    get(&st, id, "owner_surface"),
                    json!("Hedda Moorcroft"),
                    "{}: a column the apply did not set stays",
                    c.name
                );
            } else {
                assert_eq!(&get(&st, id, "owner_surface"), owner, "{}: {id} owner", c.name);
            }
        }
        let n_kept = usize::from(kept.is_some());
        assert_eq!(r["restored"], json!(c.rows - n_kept), "{}: {r}", c.name);
        if kept.is_none() {
            assert!(
                r.get("skipped").is_none(),
                "{}: nothing reported as kept: {r}",
                c.name
            );
        }
        // the sidecar loses only this file's corrections of the restored rows: the interleaved apply's correction stays
        let side = load_sidecar(&ws.corpus_out())["corrections"].clone();
        if c.interleave {
            assert!(
                side.get(&extra).is_some(),
                "{}: the other apply's correction stays: {side}",
                c.name
            );
            assert_eq!(
                get(&st, &extra, "status"),
                json!("done"),
                "{}: the other apply's row stays",
                c.name
            );
        }
        for id in &ids {
            let has = side.get(id).is_some();
            // a kept row keeps its correction (as if the undo had not named it); a restored row's goes
            let want = *id == target && kept.is_some();
            assert_eq!(has, want, "{}: sidecar entry of {id}: {side}", c.name);
        }
    }
}

/// An undo file written before D06 (version 1, no `after`): its rows are not checked, so nothing is written; every row is
/// reported `unchecked` and keeps what it holds, whether or not a later write happened. The sidecar is left as it is.
#[test]
fn class_undo_never_overwrites_a_later_write_old_format_file() {
    for (rows, later, year) in [
        (1, true, 2029),
        (3, false, 2030),
        (5, true, 2031),
        (7, false, 2029),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        layout(root);
        let (ws, st) = open(root);
        seed_rows(&st, rows);
        let ids: Vec<String> = (0..rows).map(rid).collect();
        let undo = root.join("out").join("undo").join("fix-1.json");
        ops::apply(&st, &ws, &rule_plan(&st, &ids, year), &undo, false).unwrap();
        // the format of the base: version 1, rows and sidecar_before only
        let mut f: Map<String, Value> =
            serde_json::from_str(&std::fs::read_to_string(&undo).unwrap()).unwrap();
        f.retain(|k, _| ["version", "workspace", "rows", "sidecar_before"].contains(&k.as_str()));
        f.insert("version".into(), json!(1));
        let issues =
            tks_schema::validate_file("state/commitment_fix_undo.schema.json", &Value::Object(f.clone()));
        assert!(
            issues.is_empty(),
            "a version 1 file matches the schema: {issues:?}"
        );
        std::fs::write(&undo, Value::Object(f).to_string()).unwrap();
        if later {
            st.execute(
                "UPDATE commitments SET due=? WHERE rec_id=?",
                &[json!(format!("{year}-10-10")), json!(rid(rows - 1))],
            )
            .unwrap();
        }
        let side_before = std::fs::read_to_string(sidecar_path(&ws.corpus_out())).unwrap();
        let dump = |st: &SqliteStore| {
            json!(
                st.query("SELECT * FROM commitments ORDER BY rec_id", &[])
                    .unwrap()
            )
            .to_string()
        };
        let rows_before = dump(&st);
        let r = ops::undo(&st, &ws, &undo, false).unwrap();
        assert_eq!(
            dump(&st),
            rows_before,
            "rows={rows} later={later}: nothing written: {r}"
        );
        assert_eq!(
            std::fs::read_to_string(sidecar_path(&ws.corpus_out())).unwrap(),
            side_before,
            "sidecar unchanged"
        );
        assert_eq!(r["restored"], json!(0), "{r}");
        let mut un: Vec<String> = r["unchecked"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap().into())
            .collect();
        un.sort();
        assert_eq!(un, ids, "every row of the file is reported unchecked: {r}");
    }
}

/// The prune restore: a released duplicate hide is put back only where the row still holds what the prune set; a later write is
/// kept and reported. Near misses (no later write, a later write to another column) restore.
#[test]
fn class_undo_never_overwrites_a_later_write_prune_restore() {
    for (n, later, year) in [
        (1, Some("flags"), 2029),
        (3, Some("flags"), 2030),
        (3, None, 2031),
        (5, Some("owner_surface"), 2029),
        (7, Some("flags"), 2031),
        (2, None, 2030),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        layout(root);
        let (ws, st) = open(root);
        seed_rows(&st, n);
        // each row carries a duplicate hide of a pruned canonical row: `released` holds the row before, the correction its hide
        let mut corrections = Vec::new();
        let mut released = Vec::new();
        let mut side = Map::new();
        for i in 0..n {
            let id = rid(i);
            st.execute(
                "UPDATE commitments SET flags='duplicate,fix_dup', due=? WHERE rec_id=?",
                &[json!(format!("{year}-03-{:02}", 1 + i)), json!(id)],
            )
            .unwrap();
            let c = json!({"old": {"flags": ""}, "set": {"flags": "duplicate,fix_dup"}, "rules": ["duplicate"], "source": "rule",
                           "canonical": format!("gone{i}")});
            side.insert(id.clone(), c.clone());
            corrections.push(json!([i, id, c]));
            released.push(Value::Object(
                st.query("SELECT * FROM commitments WHERE rec_id=?", &[json!(id)])
                    .unwrap()
                    .remove(0),
            ));
        }
        std::fs::create_dir_all(ws.corpus_out()).unwrap();
        std::fs::write(
            sidecar_path(&ws.corpus_out()),
            json!({"version": 1, "corrections": side}).to_string(),
        )
        .unwrap();
        let doc = json!({"rows": [], "row_revisions": [], "corrections": corrections, "released": released,
                         "sidecar_sha256_before": null});
        let a = prune::apply(&st, &ws, &doc).unwrap();
        assert_eq!(a["released"], json!(n), "{a}");
        let target = rid(n - 1);
        match later {
            Some("flags") => {
                st.execute(
                    "UPDATE commitments SET flags='noise' WHERE rec_id=?",
                    &[json!(target)],
                )
                .unwrap();
            }
            Some(col) => {
                st.execute(
                    &format!("UPDATE commitments SET {col}='Hedda Moorcroft' WHERE rec_id=?"),
                    &[json!(target)],
                )
                .unwrap();
            }
            None => {}
        }
        let r = prune::restore(&st, &ws, &doc).unwrap();
        for i in 0..n {
            let id = rid(i);
            let flags = get(&st, &id, "flags");
            if id == target && later == Some("flags") {
                assert_eq!(
                    flags,
                    json!("noise"),
                    "n={n}: the later write of {id} is kept: {r}"
                );
                assert!(
                    r["skipped"]
                        .as_array()
                        .is_some_and(|s| s.iter().any(|x| x["rec_id"] == json!(id))),
                    "n={n}: {id} reported: {r}"
                );
            } else {
                assert_eq!(
                    flags,
                    json!("duplicate,fix_dup"),
                    "n={n} later={later:?}: {id} restored: {r}"
                );
            }
            if id == target && later == Some("owner_surface") {
                assert_eq!(
                    get(&st, &id, "owner_surface"),
                    json!("Hedda Moorcroft"),
                    "n={n}: a column the prune did not set stays"
                );
            }
        }
        if later != Some("flags") {
            assert!(r.get("skipped").is_none(), "n={n}: {r}");
        }
        let side = load_sidecar(&ws.corpus_out())["corrections"].clone();
        assert_eq!(
            side.get(&target).is_some(),
            later != Some("flags"),
            "n={n} later={later:?}: the hide of a kept row is not put back: {side}"
        );
    }
}
