//! Class-level regression test (DECISIONS GI-3, class `class_relational_index_off_touches_no_file`): with
//! `policies.recall.relational_block` off, recall pages neither write nor read the relational index file (even a file planted
//! where it would be), and the pages are byte-identical to the pages of a twin workspace without the planted file. Six question
//! shapes, invented names, year 2030. Its own test binary: it counts the index loads of the process.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)] // class test: a test fails by panicking

use serde_json::{Map, Value, json};
use std::sync::Arc;
use tks_recall::relational::disk;
use tks_recall::{Backed, recall, render};
use tks_sdk::{Api, CreateOptions, OpenOptions, Tks};
use tks_workspace::{SettableClock, WorkspacePolicies};

fn workspace(dir: &std::path::Path) -> Tks {
    let seed = json!({
        "persons": {"tmorvan": {"type": "Person", "name": "Tavish Morrow", "aliases": ["Tavish Morrow", "Tavish"]}},
        "concepts": {"ferrowind": {"type": "Concept", "name": "Ferrowind", "aliases": ["Ferrowind"]}},
    });
    let tks = Tks::create(
        dir.join("ws"),
        &CreateOptions {
            seed: Some(seed),
            policies: Some(WorkspacePolicies {
                owner: Some("readerx".into()),
                ..WorkspacePolicies::default()
            }),
            ..CreateOptions::default()
        },
        &OpenOptions {
            clock: Some(Arc::new(SettableClock::at(1_925_000_000))),
            require_keys: false,
            ..OpenOptions::default()
        },
    )
    .unwrap();
    for (i, t) in [
        "Source: slack\nSubject: #crew: canary\n\n--- Morrow, Tavish <tmorvan@example.com> @ 2030-03-10T10:00:00-07:00\nMoved the canary.\n",
        "Source: email\nSubject: Re: Ferrowind plan\n\nFrom: Tavish Morrow <tmorvan@example.com>\nThe plan holds.\n",
        "Source: wiki\nSubject: Run book\n\n## Ferrowind restart\nRestart the queue.\n",
        "Source: ticket\nSubject: Disk full\nRequester: tmorvan\n\nThe host ran out of space.\n",
    ]
    .iter()
    .enumerate()
    {
        tks.call(
            "poc.ingest_doc",
            &json!({"text": t, "source": format!("d{i}.md"), "date": format!("2030-03-1{i}"), "doc_id": format!("d{i}")}),
        )
        .unwrap();
    }
    tks
}

fn files_named(dir: &std::path::Path, name: &str, out: &mut Vec<std::path::PathBuf>) {
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let p = e.path();
        if p.is_dir() {
            files_named(&p, name, out);
        } else if p.file_name().is_some_and(|n| n.to_string_lossy() == name) {
            out.push(p);
        }
    }
}

#[test]
fn class_relational_index_off_touches_no_file() {
    let questions = [
        "What has Tavish Morrow been working on lately?",
        "What is Tavish up to this week?",
        "What is the status of the Ferrowind design?",
        "Where does the disk full ticket stand?",
        "What did we decide about the quarterly budget?",
        "Who wrote about Ferrowind in March?",
    ];
    let (plain_dir, planted_dir) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (plain, planted) = (workspace(plain_dir.path()), workspace(planted_dir.path()));
    let f = planted
        .with_dispatcher(|x| tks_engine::read::cache_file(&x.tks.store, disk::NAME))
        .unwrap()
        .unwrap();
    std::fs::create_dir_all(f.parent().unwrap()).unwrap();
    std::fs::write(&f, b"not an index").unwrap();
    let before = disk::stats();
    for q in questions {
        let r: Map<String, Value> = json!({"question": q, "as_of": "2030-03-20"})
            .as_object()
            .cloned()
            .unwrap();
        let (a, b) = (
            recall(&Backed(&plain), &r).unwrap(),
            recall(&Backed(&planted), &r).unwrap(),
        );
        assert!(a.get("related").is_none(), "{q}: a block with the switch off");
        assert_eq!(
            serde_json::to_string(&a).unwrap(),
            serde_json::to_string(&b).unwrap(),
            "{q}"
        );
        assert_eq!(render(&a), render(&b), "{q}");
    }
    assert_eq!(
        disk::stats(),
        before,
        "the index was read or built with the switch off"
    );
    assert_eq!(
        std::fs::read(&f).unwrap(),
        b"not an index",
        "the planted file was rewritten"
    );
    let mut written = Vec::new();
    files_named(
        &plain_dir.path().join("ws"),
        &format!("{}.rs.bin", disk::NAME),
        &mut written,
    );
    assert!(written.is_empty(), "written with the switch off: {written:?}");
}
