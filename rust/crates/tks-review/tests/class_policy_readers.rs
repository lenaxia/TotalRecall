//! WP05 class tests of the policy readers outside tks-workspace (D07, D31) and of `precheck undo` (the WP04 follow-up).
//!
//! D31: `precheck::policy` and `tks_anchors::policy` read `workspace.json` raw and took the default on a wrong type (`"enabled":
//! "yes"` was off, `"items": "40"` was 30, `"anchors": false` was on) while the workspace opened. Now both read through
//! `WorkspacePolicies`: the workspace refuses such a file, and the anchors reader turns the anchors off. On the live layout both
//! still read every key.
//!
//! Precheck undo: `precheck undo RUN` dropped the commitment undo's result, so a row a later write changed (kept by the D06 check,
//! `skipped`) or one an old undo file cannot check (`unchecked`) was not shown, and the run was marked undone. Now the answer's
//! `kept` lists those items with the undo result, the run file records every item (`undo.items`) and stays not undone, and a
//! second undo does not undo a complete item twice. Variants: 1 / 3 / 5 items, the later write on the first / a middle / the last
//! item's row, a later due edit, a later status edit, an old undo file; near misses: no later write, a write to a row no item
//! touched, a write of the value the apply set. Invented names, years 2029-2031.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::too_many_lines,
    clippy::doc_markdown
)] // class tests: a test fails by panicking

use serde_json::{Value, json};
use std::path::Path;
use tks_store::{OpenMode, SqliteStore, Store};
use tks_workspace::Workspace;

fn write_ws(root: &Path, policies: &Value) {
    std::fs::create_dir_all(root.join("docs")).unwrap();
    std::fs::create_dir_all(root.join("out")).unwrap();
    std::fs::write(root.join("seed.json"), "{}").unwrap();
    std::fs::write(root.join("manifest.json"), "{}").unwrap();
    let wj = json!({"created_at": "2030-01-01T00:00:00Z", "location": {"backend": "sqlite", "path": "tks.db"}, "name": "tks-weir",
                    "ontology_version": 5, "poc": {"corpus_dir": ".", "out_dir": "out"}, "policies": policies});
    std::fs::write(root.join("workspace.json"), wj.to_string()).unwrap();
}

/// D31 (WP05), every reader outside tks-workspace: on the live layout (and variants) the precheck and anchors readers read the
/// stored values; a wrong type refuses the workspace and turns the anchors off instead of taking a default.
#[test]
fn class_policy_values_of_the_wrong_type_are_refused_by_every_reader() {
    // the live layout and variants: every value read
    for (pc, ent, want_items, want_on) in [
        (
            json!({"enabled": true, "choices": true, "proposals": false, "prefill": true, "auto_resolve": false, "promote": false, "items": 40}),
            json!(null),
            40,
            true,
        ),
        (
            json!({"enabled": true, "items": 7, "min_confidence": 0.7}),
            json!({"anchors": "off"}),
            7,
            false,
        ),
        (
            json!({"enabled": false, "items": 500, "future_key_2030": {"x": 1}}),
            json!({"anchors": "provisional", "anchor_kinds": ["login"]}),
            200,
            true,
        ),
        (
            json!({}),
            json!({"anchors": "provisional", "later_2031": true}),
            30,
            true,
        ),
        (json!(null), json!({}), 30, true),
        (
            json!({"items": 0, "promote_min_docs": 0}),
            json!({"anchor_kinds": []}),
            1,
            true,
        ),
    ] {
        let dir = tempfile::tempdir().unwrap();
        write_ws(
            dir.path(),
            &json!({"poc": {"precheck": pc, "entities": ent, "owner": "person:ottilie-brask", "passes": {"relations": 1}},
                                     "threads": {"status_lines": true}}),
        );
        let ws = Workspace::open(dir.path(), true, None).unwrap();
        let p = tks_review::precheck::policy(&ws);
        assert_eq!(p.items, want_items, "{pc}");
        assert_eq!(p.enabled, pc["enabled"].as_bool().unwrap_or(false), "{pc}");
        assert_eq!(
            p.prefill,
            pc["enabled"] == json!(true) && pc["prefill"] == json!(true),
            "{pc}"
        );
        assert_eq!(p.choices, pc["choices"] == json!(true), "{pc}");
        assert_eq!(
            tks_anchors::policy(Some(dir.path()), dir.path()).on,
            want_on,
            "{ent}"
        );
    }
    // wrong types: the workspace refuses them, and the anchors reader creates nothing
    for (pc, ent) in [
        (json!({"enabled": "yes"}), json!(null)),
        (json!({"enabled": true, "items": "40"}), json!(null)),
        (json!({"prefill": 1}), json!(null)),
        (json!({"min_confidence": "high"}), json!(null)),
        (json!({"min_confidence": 2}), json!(null)),
        (json!(false), json!(null)),
        (json!(null), json!({"anchors": false})),
        (json!(null), json!({"anchor_kinds": "login"})),
        (json!(null), json!({"anchor_kinds": ["login", 7]})),
        (json!(null), json!("off")),
    ] {
        let dir = tempfile::tempdir().unwrap();
        write_ws(dir.path(), &json!({"poc": {"precheck": pc, "entities": ent}}));
        let e = Workspace::open(dir.path(), true, None).err();
        assert!(
            e.is_some(),
            "the workspace opens with precheck {pc}, entities {ent}"
        );
        assert!(
            !tks_anchors::policy(Some(dir.path()), dir.path()).on,
            "anchors on with {pc} {ent}"
        );
    }
}

const NAMES: [&str; 5] = [
    "Orla Venn",
    "Tamsin Grue",
    "Bram Oduya",
    "Sefa Lindqvist",
    "Wren Halloran",
];

fn rid(i: usize) -> String {
    format!("pq{i:02}")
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

#[derive(Clone, Copy, Debug, PartialEq)]
enum Later {
    Due,
    Status,
    OldFile,
    Nothing,
    OtherRow,
    SameValue,
}

/// WP05 (WP04's follow-up): `precheck undo` reports the rows the commitment undo kept and leaves that run not undone.
#[test]
fn class_precheck_undo_reports_kept_rows() {
    let mut cases = Vec::new();
    for (n, at) in [(1, 0), (3, 0), (3, 1), (5, 4), (5, 2)] {
        for later in [
            Later::Due,
            Later::Status,
            Later::OldFile,
            Later::Nothing,
            Later::OtherRow,
            Later::SameValue,
        ] {
            cases.push((n, at, later, 2029 + i32::try_from((n + at) % 3).unwrap()));
        }
    }
    for (n, at, later, year) in cases {
        let name = format!("{n} items, later {later:?} on item {at}, {year}");
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        write_ws(root, &json!({}));
        let ws = Workspace::open(root, false, None).unwrap();
        let st = SqliteStore::open(&ws.db_path, OpenMode::ReadWrite, "2031-01-10T00:00:00Z").unwrap();
        st.ensure_commitments().unwrap();
        for i in 0..=n {
            st.execute(
                "INSERT INTO commitments (rec_id, kind, text, owner_surface, due, status, source_doc, observed_at, quote, \
                 extractor_ver, flags) VALUES (?, 'action', ?, ?, ?, 'open', ?, '2030-04-02', ?, 'v1', '')",
                &[
                    json!(rid(i)),
                    json!(format!("Send the weir gauge reading {i}")),
                    json!(NAMES[i % NAMES.len()]),
                    json!(format!("{year}-05-{:02}", 10 + i)),
                    json!(format!("mt-{year}0402-0{}", i % 9)),
                    json!(format!("{} sends the weir gauge reading {i}", NAMES[i % NAMES.len()])),
                ],
            )
            .unwrap();
        }
        // one precheck item per row, each applied through its own commitment-fix undo file
        let mut items = Vec::new();
        for i in 0..n {
            let undo = root.join("out").join("undo").join(format!("pc-{i}.json"));
            let plan = json!({"corrections": {rid(i): {"old": {"status": "open", "due": get(&st, &rid(i), "due")},
                                                       "set": {"status": "done", "due": format!("{year}-07-0{}", 1 + i)},
                                                       "rules": [], "evidence": [], "source": "precheck"}}});
            tks_commitment_fix::ops::apply(&st, &ws, &plan, &undo, false).unwrap();
            items.push(json!({"key": format!("c:{}", rid(i)), "applied": {"kind": "commitment", "undo_file": undo.display().to_string()}}));
        }
        let run = format!("pc-{year}0101T000000Z");
        let runs = root.join("precheck").join("runs");
        std::fs::create_dir_all(&runs).unwrap();
        std::fs::write(
            runs.join(format!("{run}.json")),
            json!({"run": run, "items": items, "counts": {}}).to_string(),
        )
        .unwrap();
        let target = rid(at);
        let kept_expected = match later {
            Later::Due => {
                st.execute(
                    "UPDATE commitments SET due=? WHERE rec_id=?",
                    &[json!(format!("{year}-09-30")), json!(target)],
                )
                .unwrap();
                true
            }
            Later::Status => {
                st.execute(
                    "UPDATE commitments SET status='blocked' WHERE rec_id=?",
                    &[json!(target)],
                )
                .unwrap();
                true
            }
            Later::OldFile => {
                let f = root.join("out").join("undo").join(format!("pc-{at}.json"));
                let mut v: Value = serde_json::from_str(&std::fs::read_to_string(&f).unwrap()).unwrap();
                v.as_object_mut().unwrap().remove("after");
                v.as_object_mut().unwrap().remove("sidecar_after");
                v["version"] = json!(1);
                std::fs::write(&f, v.to_string()).unwrap();
                true
            }
            Later::Nothing => false,
            Later::OtherRow => {
                st.execute(
                    "UPDATE commitments SET due=? WHERE rec_id=?",
                    &[json!(format!("{year}-12-01")), json!(rid(n))],
                )
                .unwrap();
                false
            }
            Later::SameValue => {
                st.execute(
                    "UPDATE commitments SET status='done' WHERE rec_id=?",
                    &[json!(target)],
                )
                .unwrap();
                false
            }
        };
        let out = tks_review::precheck::undo(&st, &ws, &run).unwrap();
        let stored: Value =
            serde_json::from_str(&std::fs::read_to_string(runs.join(format!("{run}.json"))).unwrap())
                .unwrap();
        let kept = out["kept"].as_array().cloned().unwrap_or_default();
        if kept_expected {
            assert_eq!(kept.len(), 1, "{name}: {out}");
            assert_eq!(kept[0]["key"], json!(format!("c:{target}")), "{name}");
            let why = if later == Later::OldFile {
                "unchecked"
            } else {
                "skipped"
            };
            assert!(
                kept[0][why].as_array().is_some_and(|a| !a.is_empty()),
                "{name}: {why} shown: {out}"
            );
            assert_eq!(
                stored["undone"],
                json!(false),
                "{name}: a run with a kept row is not undone"
            );
            // the other items were undone, the kept row keeps the later write
            for i in (0..n).filter(|i| *i != at) {
                assert_eq!(
                    get(&st, &rid(i), "status"),
                    json!("open"),
                    "{name}: item {i} undone"
                );
            }
            match later {
                Later::Due => assert_eq!(get(&st, &target, "due"), json!(format!("{year}-09-30")), "{name}"),
                Later::Status => assert_eq!(get(&st, &target, "status"), json!("blocked"), "{name}"),
                _ => assert_eq!(
                    get(&st, &target, "status"),
                    json!("done"),
                    "{name}: an unchecked row is not written"
                ),
            }
            // a second undo: the complete items are not undone again (no error), the kept one is reported again
            let again = tks_review::precheck::undo(&st, &ws, &run).unwrap();
            assert_eq!(again["errors"], json!([]), "{name}: {again}");
            assert_eq!(again["kept"].as_array().map(Vec::len), Some(1), "{name}: {again}");
            assert_eq!(
                again["undone"],
                json!(1),
                "{name}: only the kept item is tried again: {again}"
            );
        } else {
            assert!(kept.is_empty(), "{name}: {out}");
            assert_eq!(stored["undone"], json!(true), "{name}");
            for i in 0..n {
                assert_eq!(
                    get(&st, &rid(i), "status"),
                    json!("open"),
                    "{name}: item {i} undone"
                );
            }
            assert!(
                tks_review::precheck::undo(&st, &ws, &run).is_err(),
                "{name}: an undone run is not undone twice"
            );
        }
        assert_eq!(out["undone"], json!(n), "{name}");
    }
}
