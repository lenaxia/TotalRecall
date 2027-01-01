//! D13 (WP15), class `class_index_built_across_a_write_and_its_undo_is_not_kept`: the search index is never kept under the stamp
//! of another snapshot. The read path runs no unit of work, so the index's stamp and the rows it indexes are separate reads; a write
//! that commits after the stamp was read and is undone before the build ends (a fix applied, then undone) leaves a stamp equal to the
//! first one, because the content is the same again. An index of the middle state kept under that stamp would answer every later
//! read. The test writes and undoes one row from a second connection at the build's steps (the hook `BUILD_HOOK`), then asks a
//! fresh retriever: its answers are the database's, never the middle state's.
//!
//! Variants: the written table and kind of change (a commitment's text, a new commitment, a fact's quote, a staged fact's quote, a
//! fact deleted and put back, a commitment's owner), a read-only and a read-write reader, and a corpus that grows (unrelated
//! commitments). Near misses: no write during the build (the index IS kept: the next retriever gets the same one), and a write that
//! is not undone (the next answers show it). Invented names, 2030-2031.
#![allow(clippy::unwrap_used, clippy::too_many_lines)] // class tests: a test fails by panicking

use super::read::{BUILD_HOOK, Provenance, Retriever, register_workspace, search};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use tks_store::{CommitmentRow, OpenMode, SqliteStore, Store};

const NOW: &str = "2030-06-02T09:00:00Z";

struct World {
    _dir: tempfile::TempDir,
    db: PathBuf,
    corpus: PathBuf,
}

fn commitment(id: &str, text: &str, owner: Option<(&str, &str)>, doc: &str, at: &str) -> CommitmentRow {
    CommitmentRow {
        rec_id: id.into(),
        kind: "action".into(),
        text: text.into(),
        owner_surface: owner.map(|o| o.0.into()),
        owner_entity_id: owner.map(|o| o.1.into()),
        subject_surface: None,
        subject_entity_id: None,
        due: Some("2030-07-15".into()),
        due_raw: Some("2030-07-15".into()),
        status: "open".into(),
        source_doc: doc.into(),
        observed_at: json!(at),
        quote: text.into(),
        extractor_ver: "t".into(),
        due_basis: None,
        due_confidence: None,
        due_end: None,
    }
}

fn fact(quote: &str, doc: &str, at: &str) -> Value {
    json!({"subject": "odile", "predicate": "owns", "object": "kettle-service", "object_entity_id": "kettle-service",
        "valid_from": at, "observed_at": at, "ingested_at": NOW, "assertion_mode": "FORWARD_DECISION",
        "time_resolution": "EXPLICIT_DATE", "source_fidelity": "STT_SUMMARY", "source_doc": doc, "source_spans": [quote],
        "extractor_ver": "t", "qualifiers": {}})
}

/// A workspace on disk (database, corpus, read caches): two people, one service, facts of a meeting and a mail, one staged fact,
/// four commitments, and `extra` unrelated commitments.
fn world(extra: usize) -> World {
    let dir = tempfile::tempdir().unwrap();
    let corpus = dir.path().join("corpus");
    let out = dir.path().join("out");
    std::fs::create_dir_all(corpus.join("docs")).unwrap();
    std::fs::create_dir_all(&out).unwrap();
    for (f, head) in [
        (
            "mt-20300510-01.md",
            "Subject: Kettle service sync\nSource: meeting-summary\n\nnotes\n",
        ),
        (
            "em-20300512-01.md",
            "Subject: Kettle rollout plan\nFrom: someone\n\nbody\n",
        ),
        (
            "tk-20300514-01.md",
            "Title: Kettle latency ticket\nSource: ticket\n\nbody\n",
        ),
        ("dd-20300516-01.md", "# Kettle storage design\n\ntext\n"),
    ] {
        std::fs::write(corpus.join("docs").join(f), head).unwrap();
    }
    std::fs::write(
        corpus.join("manifest.json"),
        json!({
            "mt-20300510-01": {"file": "mt-20300510-01.md", "type": "STT_SUMMARY", "date": "2030-05-10"},
            "em-20300512-01": {"file": "em-20300512-01.md", "type": "STT_SUMMARY", "date": "2030-05-12"},
            "tk-20300514-01": {"file": "tk-20300514-01.md", "type": "STT_SUMMARY", "date": "2030-05-14"},
            "dd-20300516-01": {"file": "dd-20300516-01.md", "type": "DESIGN_DOC", "date": "2030-05-16"},
        })
        .to_string(),
    )
    .unwrap();
    let db = out.join("t.db");
    let st = SqliteStore::open(&db, OpenMode::ReadWrite, NOW).unwrap();
    st.add_entity("odile", "Person", "Odile Brack", &["Odile".to_string()])
        .unwrap();
    st.add_entity("fenn", "Person", "Fenn Garrow", &["Fenn".to_string()])
        .unwrap();
    st.add_entity("kettle-service", "Service", "Kettle Service", &[])
        .unwrap();
    st.ensure_commitments().unwrap();
    st.ingest_fact(&fact(
        "Odile owns the kettle service rollout.",
        "mt-20300510-01",
        "2030-05-10",
    ))
    .unwrap();
    st.ingest_fact(&fact(
        "Kettle storage sign-off is with Odile.",
        "dd-20300516-01",
        "2030-05-16",
    ))
    .unwrap();
    st.ingest_staged(
        &fact(
            "Odile may move the kettle cutover.",
            "em-20300512-01",
            "2030-05-12",
        ),
        "s-kettle-cutover",
        "staged-kettle-cutover",
    )
    .unwrap();
    for c in [
        commitment(
            "c-kettle-1",
            "Odile sends the kettle rollout plan to Fenn",
            Some(("Odile", "odile")),
            "em-20300512-01",
            "2030-05-12",
        ),
        commitment(
            "c-kettle-2",
            "Fenn reviews the kettle latency ticket",
            Some(("Fenn", "fenn")),
            "tk-20300514-01",
            "2030-05-14",
        ),
        commitment(
            "c-kettle-3",
            "Book the kettle storage review",
            None,
            "dd-20300516-01",
            "2030-05-16",
        ),
        commitment(
            "c-kettle-4",
            "Odile confirms the kettle service owner",
            Some(("Odile", "odile")),
            "mt-20300510-01",
            "2030-05-10",
        ),
    ] {
        st.insert_commitment(&c).unwrap();
    }
    for n in 0..extra {
        st.insert_commitment(&commitment(
            &format!("c-other-{n:03}"),
            &format!("Fenn files the harbour inventory note {n}"),
            Some(("Fenn", "fenn")),
            "tk-20300514-01",
            "2030-05-14",
        ))
        .unwrap();
    }
    drop(st);
    register_workspace(&db, &corpus, &out);
    World {
        _dir: dir,
        db,
        corpus,
    }
}

/// One change written and undone during the build: the SQL of the write, the SQL of its undo, a word only the middle state holds
/// (`None`: the write removes a row), and a word (with the row that holds it) the database holds before and after.
struct Change {
    name: &'static str,
    write: &'static str,
    undo: &'static str,
    middle_word: Option<&'static str>,
    kept_word: (&'static str, &'static str),
}

const CHANGES: [Change; 6] = [
    Change {
        name: "commitment text",
        write: "UPDATE commitments SET text='Odile sends the zephyrine handover to Fenn', quote='Odile sends the zephyrine handover to Fenn' WHERE rec_id='c-kettle-1'",
        undo: "UPDATE commitments SET text='Odile sends the kettle rollout plan to Fenn', quote='Odile sends the kettle rollout plan to Fenn' WHERE rec_id='c-kettle-1'",
        middle_word: Some("zephyrine"),
        kept_word: ("rollout plan", "c-kettle-1"),
    },
    Change {
        name: "new commitment",
        write: "INSERT INTO commitments (rec_id, kind, text, owner_surface, owner_entity_id, due, due_raw, status, source_doc, observed_at, quote, extractor_ver) SELECT 'c-quill-9', kind, 'Fenn drafts the quillmore budget', 'Fenn', 'fenn', due, due_raw, status, source_doc, observed_at, 'Fenn drafts the quillmore budget', extractor_ver FROM commitments WHERE rec_id='c-kettle-2'",
        undo: "DELETE FROM commitments WHERE rec_id='c-quill-9'",
        middle_word: Some("quillmore"),
        kept_word: ("latency ticket", "c-kettle-2"),
    },
    Change {
        name: "fact quote",
        write: "UPDATE facts SET source_spans_json='[\"Odile owns the marrowgate rollout.\"]' WHERE source_doc='mt-20300510-01'",
        undo: "UPDATE facts SET source_spans_json='[\"Odile owns the kettle service rollout.\"]' WHERE source_doc='mt-20300510-01'",
        middle_word: Some("marrowgate"),
        kept_word: ("service owner", "c-kettle-4"),
    },
    Change {
        name: "staged fact quote",
        write: "UPDATE staged_facts SET source_spans_json='[\"Odile may move the tamberlin cutover.\"]' WHERE claim_key='staged-kettle-cutover'",
        undo: "UPDATE staged_facts SET source_spans_json='[\"Odile may move the kettle cutover.\"]' WHERE claim_key='staged-kettle-cutover'",
        middle_word: Some("tamberlin"),
        kept_word: ("storage review", "c-kettle-3"),
    },
    Change {
        name: "commitment deleted and put back",
        write: "CREATE TABLE IF NOT EXISTS wp15_keep AS SELECT * FROM commitments WHERE rec_id='c-kettle-2'; DELETE FROM commitments WHERE rec_id='c-kettle-2'",
        undo: "INSERT INTO commitments SELECT * FROM wp15_keep; DROP TABLE wp15_keep",
        middle_word: None,
        kept_word: ("latency ticket", "c-kettle-2"),
    },
    Change {
        name: "commitment owner",
        write: "UPDATE commitments SET text='Wren Tamsin confirms the kettle service owner', quote='Wren Tamsin confirms the kettle service owner', owner_surface='Wren Tamsin', owner_entity_id=NULL WHERE rec_id='c-kettle-4'",
        undo: "UPDATE commitments SET text='Odile confirms the kettle service owner', quote='Odile confirms the kettle service owner', owner_surface='Odile', owner_entity_id='odile' WHERE rec_id='c-kettle-4'",
        middle_word: Some("tamsin"),
        kept_word: ("service owner", "c-kettle-4"),
    },
];

fn ids(v: &Value) -> Vec<String> {
    v["rows"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|r| r["id"].as_str().map(str::to_string))
        .collect()
}

fn open(db: &Path, read_only: bool) -> SqliteStore {
    SqliteStore::open(
        db,
        if read_only {
            OpenMode::ReadOnly
        } else {
            OpenMode::ReadWrite
        },
        NOW,
    )
    .unwrap()
}

/// The hook writes `write` at `index:stamped` and `undo` at `index:built`, from its own connection (`None`: no write; `undo`
/// `None`: the write stays).
fn install(db: &Path, write: Option<&'static str>, undo: Option<&'static str>) {
    let w = SqliteStore::open(db, OpenMode::ReadWrite, NOW).unwrap();
    BUILD_HOOK.with(|h| {
        *h.borrow_mut() = Some(Box::new(move |point: &str| {
            let sql = match point {
                "index:stamped" => write,
                "index:built" => undo,
                _ => None,
            };
            if let Some(sql) = sql {
                w.execute_batch(sql).unwrap();
            }
        }));
    });
}

fn uninstall() {
    BUILD_HOOK.with(|h| *h.borrow_mut() = None);
}

/// D13: an index built across a write and its undo is never kept; a later read answers from the database.
#[test]
fn class_index_built_across_a_write_and_its_undo_is_not_kept() {
    let prov = Provenance::default();
    let mut failures: Vec<String> = Vec::new();
    for extra in [0usize, 40] {
        for read_only in [true, false] {
            for c in &CHANGES {
                let w = world(extra);
                let label = format!("{} (read_only {read_only}, +{extra} rows)", c.name);
                let st = open(&w.db, read_only);
                install(&w.db, Some(c.write), Some(c.undo));
                {
                    let rt = Retriever::new(&st, Some(&w.corpus), &prov).unwrap();
                    rt.search_index().unwrap();
                }
                uninstall();
                let st2 = open(&w.db, read_only);
                let rt = Retriever::new(&st2, Some(&w.corpus), &prov).unwrap();
                if let Some(word) = c.middle_word {
                    let hit = ids(&search(&rt, word, &json!({})).unwrap());
                    if !hit.is_empty() {
                        failures.push(format!(
                            "{label}: `{word}` of the undone write still found: {hit:?}"
                        ));
                    }
                }
                let (word, row) = c.kept_word;
                let hit = ids(&search(&rt, word, &json!({})).unwrap());
                if !hit.iter().any(|h| h == row) {
                    failures.push(format!("{label}: `{word}` no longer finds {row}: {hit:?}"));
                }
            }
        }
    }
    assert!(
        failures.is_empty(),
        "{} failures:\n{}",
        failures.len(),
        failures.join("\n")
    );
}

/// Near misses of D13: a build with no write is kept (the next retriever of the same state gets that index, nothing is built
/// again), and a write that is not undone shows in the next answers.
#[test]
fn class_index_built_across_a_write_and_its_undo_is_not_kept_near_misses() {
    let prov = Provenance::default();
    for read_only in [true, false] {
        let w = world(12);
        let st = open(&w.db, read_only);
        let rt = Retriever::new(&st, Some(&w.corpus), &prov).unwrap();
        let first: *const _ = rt.search_index().unwrap();
        let st2 = open(&w.db, read_only);
        let rt2 = Retriever::new(&st2, Some(&w.corpus), &prov).unwrap();
        let second: *const _ = rt2.search_index().unwrap();
        assert!(
            std::ptr::eq(first, second),
            "read_only {read_only}: an index of one state is kept"
        );
        drop((rt, rt2));
        for c in CHANGES.iter().filter(|c| c.middle_word.is_some()) {
            let w = world(0);
            let st = open(&w.db, read_only);
            install(&w.db, Some(c.write), None);
            {
                let rt = Retriever::new(&st, Some(&w.corpus), &prov).unwrap();
                rt.search_index().unwrap();
            }
            uninstall();
            let st2 = open(&w.db, read_only);
            let rt = Retriever::new(&st2, Some(&w.corpus), &prov).unwrap();
            let word = c.middle_word.unwrap();
            assert!(
                !ids(&search(&rt, word, &json!({})).unwrap()).is_empty(),
                "{} (read_only {read_only}): the write that stays is found",
                c.name
            );
        }
    }
}
