//! Unit tests of the document-revision module: hashes, chunk diff, put rules, backfill, withdrawn marks, batch payloads, state layout.
//! (The shared cases are the `revisions.*` functions of `conformance/`; the differential against Python is `diff_docrev_l.py`.)

use super::*;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use tks_chunker::ChunkConfig;
use tks_store::{OpenMode, SqliteStore, Store, row_i64};
use tks_workspace::Workspace;

/// The failure points of `tks-core` are process-global: the tests of this module run one at a time.
static SERIAL: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn guard() -> std::sync::MutexGuard<'static, ()> {
    SERIAL.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn cfg() -> ChunkConfig {
    ChunkConfig {
        chunk_target: 260,
        chunk_hard_max: 520,
        table_row_group: 2,
        ..ChunkConfig::default()
    }
}

fn workspace() -> (tempfile::TempDir, Workspace, SqliteStore) {
    let dir = tempfile::tempdir().unwrap();
    let c = dir.path().join("corpus");
    std::fs::create_dir_all(c.join("docs")).unwrap();
    std::fs::write(c.join("seed.json"), "{}").unwrap();
    std::fs::write(c.join("manifest.json"), "{}").unwrap();
    let ws = Workspace::at(
        dir.path().join("t.db"),
        &c,
        Some(dir.path().to_path_buf()),
        Some("corpus"),
    );
    let st = SqliteStore::open(&ws.db_path, OpenMode::ReadWrite, "2026-12-09T09:00:00Z").unwrap();
    (dir, ws, st)
}

fn put<'a>(st: &SqliteStore, ws: &Workspace, key: &'a str, text: &'a str, date: &'a str) -> PutResult {
    let c = cfg();
    put_document(
        st,
        ws,
        &PutArgs {
            external_key: key,
            text,
            date,
            fidelity: "DESIGN_DOC",
            doc_id: None,
            revision: None,
            file_name: None,
            cfg: &c,
            extra_meta: None,
        },
    )
    .unwrap()
}

fn plan(n: usize) -> String {
    let secs: Vec<String> = (1..=n)
        .map(|i| {
            format!(
                "## Phase {i}\n\nImani Okoro owns Harbor Dredging. Tobias Wren will inspect barge {i} by 2026-0{}-15. Notes about phase {i}: {}",
                i % 8 + 1,
                "ground conditions are stable. ".repeat(4)
            )
        })
        .collect();
    format!("# Dredging plan\n\n{}\n", secs.join("\n\n"))
}

#[test]
fn hashes_ignore_whitespace_and_newline_style_but_not_case() {
    let _g = guard();
    let (a, b) = ("Alpha  beta\n\ngamma\n", "Alpha beta\n\n\n\n   gamma  \n");
    assert_eq!(text_sha256(a), text_sha256(b));
    assert_ne!(raw_sha256(a), raw_sha256(b));
    assert_eq!(text_sha256("x\r\ny"), text_sha256("x\ny"));
    assert_eq!(text_sha256("Cafe\u{301} bar"), text_sha256("Caf\u{e9} bar"));
    assert_ne!(text_sha256("Alpha beta"), text_sha256("Alpha  Beta"));
    assert_eq!(text_sha256("x").len(), 64);
}

#[test]
fn a_new_document_id_depends_on_the_nfc_key_only() {
    let _g = guard();
    let i = new_doc_id("plans/dredging.md");
    assert!(i.starts_with("doc_") && i.len() == 28);
    assert_eq!(i, new_doc_id("plans/dredging.md"));
    assert_ne!(i, new_doc_id("plans/dredging2.md"));
    assert_eq!(new_doc_id("Cafe\u{301}"), new_doc_id("Caf\u{e9}"));
}

fn counts(old: &str, new: &str) -> Value {
    let keys = |t: &str| {
        let plan = tks_chunker::chunk_document(t, &cfg(), &[]);
        let spans: Vec<ChunkSpan> = plan.chunks.iter().map(ChunkSpan::from_chunk).collect();
        chunk_keys(t, &spans)
    };
    diff_chunks(&keys(old), &keys(new)).counts()
}

#[test]
fn the_chunk_diff_counts_added_removed_changed_and_moved_chunks() {
    let _g = guard();
    let base = plan(5);
    assert_eq!(
        counts(&base, &base),
        json!({"new": 0, "changed": 0, "unchanged": 5, "removed": 0, "total": 5})
    );
    let added = format!(
        "{}\n{}\n",
        base.trim_end(),
        "## Phase 6\n\nMei Tanaka owns Glass Atrium. ".to_string() + &"x. ".repeat(60)
    );
    let c = counts(&base, &added);
    assert_eq!(
        (c["new"].as_u64(), c["unchanged"].as_u64(), c["total"].as_u64()),
        (Some(1), Some(5), Some(6))
    );
    let changed = base.replace("by 2026-04-15", "by 2026-09-30");
    let c = counts(&base, &changed);
    assert_eq!(
        (
            c["changed"].as_u64(),
            c["unchanged"].as_u64(),
            c["removed"].as_u64()
        ),
        (Some(1), Some(4), Some(0))
    );
}

#[test]
fn map_offset_follows_unchanged_lines_only() {
    let _g = guard();
    let (old, new) = ("a\nb\nc\nd\n", "a\nB!\nc\nd\n");
    assert_eq!(map_offset(old, new, 0), Some(0));
    assert_eq!(map_offset(old, new, 2), None); // the changed line
    assert_eq!(map_offset(old, new, 4), Some(5)); // `c` moved by the longer line before it
}

#[test]
fn put_makes_revisions_and_whitespace_is_a_no_op() {
    let _g = guard();
    let (dir, ws, st) = workspace();
    let t1 = plan(3);
    let r1 = put(&st, &ws, "plans/a.md", &t1, "2026-03-01");
    assert!(r1.created && r1.revision == 1 && r1.diff.is_none());
    assert_eq!(r1.doc_id, new_doc_id("plans/a.md"));
    assert!(
        dir.path()
            .join("corpus/docs")
            .join(format!("{}.md", r1.doc_id))
            .is_file()
    );
    // the same text with other whitespace and another date: nothing written
    let r1b = put(
        &st,
        &ws,
        "plans/a.md",
        &format!("{}  \n\n", t1.replace(". ", ".  ")),
        "2026-03-09",
    );
    assert!(r1b.unchanged && r1b.revision == 1 && r1b.diff.is_none());
    // a changed text is revision 2: the old text is kept, the manifest gets `revision` / `revisions`
    let t2 = t1.replace("by 2026-03-15", "by 2026-10-15");
    let r2 = put(&st, &ws, "plans/a.md", &t2, "2026-04-01");
    assert!(r2.revision_changed && r2.revision == 2);
    let d = r2.diff.unwrap();
    assert_eq!(d["previous_revision"], json!(1));
    assert_eq!(d["chunks"]["total"], json!(3));
    assert_eq!(
        revision_text(&st, &r2.doc_id, 1).unwrap().as_deref(),
        Some(t1.as_str())
    );
    assert_eq!(
        revision_text(&st, &r2.doc_id, 2).unwrap().as_deref(),
        Some(t2.as_str())
    );
    let man = read_manifest(&ws);
    assert_eq!(man[&r2.doc_id]["revision"], json!(2));
    assert_eq!(man[&r2.doc_id]["revisions"].as_array().unwrap().len(), 2);
    assert!(archive_path(&ws, &r2.doc_id, 1).is_file() && archive_path(&ws, &r2.doc_id, 2).is_file());
    // a repeated put of a revised document names its state
    let again = put(&st, &ws, "plans/a.md", &t2, "2026-05-01");
    assert!(again.unchanged && again.diff.unwrap()["unchanged"] == json!(true));
}

#[test]
fn put_refuses_conflicting_revisions_and_keys_with_a_code() {
    let _g = guard();
    let (_d, ws, st) = workspace();
    let c = cfg();
    let first = put(&st, &ws, "k/a.md", "One.\n\nTwo.\n", "2026-03-01");
    let args = |text: &'static str,
                revision: Option<i64>,
                doc_id: Option<&'static str>,
                key: &'static str| PutArgs {
        external_key: key,
        text,
        date: "2026-03-02",
        fidelity: "DESIGN_DOC",
        doc_id,
        revision,
        file_name: None,
        cfg: &c,
        extra_meta: None,
    };
    let e = put_document(&st, &ws, &args("Other.\n", Some(1), None, "k/a.md")).unwrap_err();
    assert_eq!(e.code, tks_core::ErrorCode::DocumentTextConflict);
    let e = put_document(&st, &ws, &args("Other.\n", Some(7), None, "k/a.md")).unwrap_err();
    assert_eq!(e.code, tks_core::ErrorCode::DocumentTextConflict);
    let e = put_document(
        &st,
        &ws,
        &args("Third.\n", None, Some("doc_of_another_key"), "k/b.md"),
    )
    .map(|_| ());
    assert!(
        e.is_ok(),
        "an explicit id that does not exist yet is a new document"
    );
    let e = put_document(
        &st,
        &ws,
        &PutArgs {
            doc_id: Some(&first.doc_id),
            ..args("Third.\n", None, None, "k/c.md")
        },
    )
    .unwrap_err();
    assert_eq!(e.code, tks_core::ErrorCode::DocumentKeyConflict);
    // `revision` = current + 1 is fine
    let ok = put_document(&st, &ws, &args("Other.\n", Some(2), None, "k/a.md")).unwrap();
    assert_eq!(ok.revision, 2);
}

#[test]
fn a_failure_inside_a_put_leaves_no_trace() {
    let _g = guard();
    let (dir, ws, st) = workspace();
    let r1 = put(&st, &ws, "k/a.md", &plan(2), "2026-03-01");
    let before = std::fs::read(dir.path().join("corpus/manifest.json")).unwrap();
    tks_core::failpoint::arm("revision:after_manifest", 1);
    let c = cfg();
    let e = put_document(
        &st,
        &ws,
        &PutArgs {
            external_key: "k/a.md",
            text: &plan(3),
            date: "2026-04-01",
            fidelity: "DESIGN_DOC",
            doc_id: None,
            revision: None,
            file_name: None,
            cfg: &c,
            extra_meta: None,
        },
    );
    tks_core::failpoint::disarm_all();
    assert!(e.is_err());
    assert_eq!(
        std::fs::read(dir.path().join("corpus/manifest.json")).unwrap(),
        before
    );
    assert_eq!(current_revision(&st, &r1.doc_id).unwrap(), 1);
    assert!(!archive_path(&ws, &r1.doc_id, 2).exists());
}

#[test]
fn backfill_turns_legacy_manifest_entries_into_revision_one() {
    let _g = guard();
    let (dir, ws, st) = workspace();
    std::fs::write(
        dir.path().join("corpus/docs/2026-03-02-d1.md"),
        "Plan.\n\nOwner owns thing.\n",
    )
    .unwrap();
    std::fs::write(
        dir.path().join("corpus/manifest.json"),
        json!({"d1": {"file": "2026-03-02-d1.md", "type": "DESIGN_DOC", "date": "2026-03-02", "source": "notes/d1"}, "d2": {"file": "2026-03-02-d1.md", "type": "X", "date": "2026-03-03", "source": "notes/d1"}})
            .to_string(),
    )
    .unwrap();
    let n = backfill(&st, &ws).unwrap();
    assert_eq!((n.documents, n.revisions), (2, 2));
    assert_eq!(
        doc_row(&st, "d1").unwrap().unwrap()["external_key"],
        json!("notes/d1")
    );
    assert_eq!(doc_row(&st, "d2").unwrap().unwrap()["external_key"], json!("d2")); // the key was taken: the id
    assert_eq!(backfill(&st, &ws).unwrap(), backfill::BackfillCounts::default()); // idempotent
}

mod backfill {
    pub use crate::revisions::docs::BackfillCounts;
}

fn commitment(st: &SqliteStore, id: &str, doc: &str, quote: &str) {
    st.ensure_commitments().unwrap();
    st.execute(
        "INSERT INTO commitments (rec_id, kind, text, status, source_doc, observed_at, quote, extractor_ver) VALUES (?,?,?,?,?,?,?,?)",
        &[json!(id), json!("action"), json!(id), json!("open"), json!(doc), json!("2026-01-01"), json!(quote), json!("t")],
    )
    .unwrap();
}

#[test]
fn a_row_whose_quote_left_the_text_is_withdrawn_and_a_returning_quote_clears_it() {
    let _g = guard();
    let (_d, ws, st) = workspace();
    let a = "# Notes\n\nMei owns Kelp.\n\nTobias will inspect pier 4.\n";
    let b = "# Notes\n\nMei owns Kelp.\n";
    let r1 = put(&st, &ws, "k/n.md", a, "2026-03-01");
    commitment(&st, "ra", &r1.doc_id, "Tobias will inspect pier 4.");
    commitment(&st, "rb", &r1.doc_id, "Mei owns Kelp.");
    let r2 = put(&st, &ws, "k/n.md", b, "2026-04-01");
    let marks = |st: &SqliteStore| -> BTreeMap<String, Option<i64>> {
        st.query(
            "SELECT row_id, withdrawn_in_revision FROM row_revisions ORDER BY row_id",
            &[],
        )
        .unwrap()
        .iter()
        .map(|r| {
            (
                r["row_id"].as_str().unwrap().to_string(),
                row_i64(r, "withdrawn_in_revision"),
            )
        })
        .collect()
    };
    assert_eq!(marks(&st), BTreeMap::from([("ra".to_string(), Some(2))]));
    put(&st, &ws, "k/n.md", a, "2026-05-01"); // revision 3 states it again
    assert_eq!(marks(&st).get("ra"), Some(&None));
    assert_eq!(r2.revision, 2);
}

#[test]
fn split_for_apply_groups_by_revision_tag_and_keeps_the_single_revision_path() {
    let _g = guard();
    let (_d, ws, st) = workspace();
    let r1 = put(&st, &ws, "k/n.md", "# A\n\nOne.\n", "2026-03-01");
    let single = split_for_apply(
        &st,
        &ws,
        &r1.doc_id,
        &r1.meta,
        "# A\n\nOne.\n",
        &json!({"facts": [{"quote": "One."}]}),
        &["facts"],
    )
    .unwrap();
    assert_eq!(single.len(), 1);
    let r2 = put(&st, &ws, "k/n.md", "# A\n\nTwo.\n", "2026-04-01");
    let obj = json!({"facts": [{"quote": "One."}, {"quote": "Two.", "revision": 2}], "unresolved_mentions": ["Zed"]});
    let g = split_for_apply(&st, &ws, &r2.doc_id, &r2.meta, "# A\n\nTwo.\n", &obj, &["facts"]).unwrap();
    assert_eq!(g.len(), 2);
    assert_eq!(g[0].0["date"], json!("2026-03-01"));
    assert!(g[0].0.get("revision").is_none() && g[0].2.get("unresolved_mentions").is_none());
    assert_eq!(g[1].0["revision"], json!(2));
    assert_eq!(g[1].0["date"], json!("2026-04-01"));
    assert_eq!(g[1].2["unresolved_mentions"], json!(["Zed"]));
}

#[test]
fn relations_helpers_follow_the_documented_rules() {
    let _g = guard();
    let ids: Vec<String> = ["c001", "c002", "c003"].iter().map(ToString::to_string).collect();
    let missing = vec!["c002".to_string()];
    assert_eq!(relations_chunk_ids(&ids, 1, 1, &missing, &[]), ids);
    assert_eq!(
        relations_chunk_ids(&ids, 2, 1, &missing, &[]),
        vec!["c001".to_string(), "c003".to_string()]
    );
    assert_eq!(relations_chunk_ids(&ids, 2, 2, &missing, &[]), ids);
    assert_eq!(
        relations_chunk_ids(&ids, 2, 1, &missing, &["c002".to_string()]),
        ids
    );
    let mut map = BTreeMap::new();
    map.insert(
        "c001".to_string(),
        MapEntry {
            change: "unchanged",
            from_chunk: Some("c001".into()),
        },
    );
    map.insert(
        "c002".to_string(),
        MapEntry {
            change: "changed",
            from_chunk: Some("c002".into()),
        },
    );
    assert_eq!(
        relations_missing_reused(&map, false, &[], &[]),
        vec!["c001".to_string()]
    );
    assert_eq!(
        relations_missing_reused(&map, true, &[], &[]),
        Vec::<String>::new()
    );
    assert_eq!(
        relations_missing_reused(&map, true, &[], &["c001".to_string()]),
        vec!["c001".to_string()]
    );
}

#[test]
fn the_state_directory_of_a_revision_has_its_own_layout() {
    let _g = guard();
    let (_d, ws, _st) = workspace();
    let p = state_dir(&ws, "doc1", 1);
    assert!(p.ends_with("passes/doc1"));
    assert!(state_dir(&ws, "doc1", 3).ends_with("passes/doc1/r3"));
    assert_eq!(dir_of(&p, 2), p.join("r2"));
}
