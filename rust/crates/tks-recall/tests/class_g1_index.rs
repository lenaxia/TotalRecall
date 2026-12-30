//! Class-level regression tests (rust-port-common "CLASS-LEVEL REGRESSION TESTS") for the relational index on disk (DECISIONS
//! GI-1..GI-4, class `class_relational_index_never_stale`): a process that starts after a write to anything the index reads must
//! never serve the index an earlier process wrote. Each variant (six invented casts, years 2029-2031, six document kinds) writes the
//! file, then applies one event; the next "process" (the in-memory index dropped) must miss the file and answer exactly what a build
//! from the store answers. Positive events: a document added, a revision of a document, a commitment added, a registry split, an
//! alias removal, the undo of each, a run of unrelated documents (corpus growth). Near misses that must NOT invalidate (the file is
//! read): a new handle on the same workspace, a read, a work-queue write. A damaged file is rebuilt, never trusted in part.
#![allow(
    clippy::too_many_lines,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::doc_markdown,
    clippy::many_single_char_names
)] // class tests: a test fails by panicking; tables and generated text

use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tks_recall::Backed;
use tks_recall::relational::{RELATIONAL_OP, disk, forget_index};
use tks_sdk::{Api, CreateOptions, OpenOptions, Tks};
use tks_store::Store as _;
use tks_workspace::{SettableClock, WorkspacePolicies};

struct Cast {
    first: &'static str,
    last: &'static str,
    login: &'static str,
    topic: &'static str,
    year: i32,
    /// the kind of the document the "document added" event brings (each variant another)
    kind: &'static str,
}

const CASTS: [Cast; 6] = [
    Cast {
        first: "Orla",
        last: "Vanterre",
        login: "ovantree",
        topic: "Quillmesh",
        year: 2029,
        kind: "slack",
    },
    Cast {
        first: "Tavish",
        last: "Morrow",
        login: "tmorvan",
        topic: "Ferrowind",
        year: 2030,
        kind: "email",
    },
    Cast {
        first: "Ysolde",
        last: "Karimova",
        login: "ykarimov",
        topic: "Brightloom",
        year: 2031,
        kind: "ticket",
    },
    Cast {
        first: "Calder",
        last: "Ashby",
        login: "cashby",
        topic: "Marrowgate",
        year: 2029,
        kind: "meeting-summary",
    },
    Cast {
        first: "Neveah",
        last: "Strand",
        login: "nstrand",
        topic: "Cindervale",
        year: 2030,
        kind: "design-doc",
    },
    Cast {
        first: "Ilario",
        last: "Penhallow",
        login: "ipenhall",
        topic: "Tallowmere",
        year: 2031,
        kind: "wiki",
    },
];

fn opts() -> OpenOptions {
    OpenOptions {
        clock: Some(Arc::new(SettableClock::at(1_925_000_000))),
        require_keys: false,
        ..OpenOptions::default()
    }
}

fn workspace(dir: &Path, c: &Cast) -> Tks {
    let seed = json!({
        "persons": {
            c.login: {"type": "Person", "name": format!("{} {}", c.first, c.last),
                      "aliases": [format!("{} {}", c.first, c.last), c.first, nick(c)]},
            "wakely": {"type": "Person", "name": "Wendeline Akers", "aliases": ["Wendeline Akers", "Wendeline"]},
        },
        "concepts": {c.topic.to_lowercase(): {"type": "Concept", "name": c.topic, "aliases": [c.topic]}},
    });
    Tks::create(
        dir.join("ws"),
        &CreateOptions {
            seed: Some(seed),
            policies: Some(WorkspacePolicies {
                relational_block: true,
                owner: Some("readerx".into()),
                ..WorkspacePolicies::default()
            }),
            ..CreateOptions::default()
        },
        &opts(),
    )
    .unwrap()
}

/// A nickname alias of the person, only in the registry (the alias removal takes it away).
fn nick(c: &Cast) -> String {
    format!("{}ix", &c.first[..3])
}

fn put(tks: &Tks, id: &str, date: &str, text: &str) {
    tks.call(
        "poc.ingest_doc",
        &json!({"text": text, "source": format!("{id}.md"), "date": date, "doc_id": id}),
    )
    .unwrap();
}

fn sql(tks: &Tks, s: &str) {
    tks.with_dispatcher(|x| x.tks.store.execute_batch(s))
        .unwrap()
        .unwrap();
}

/// A document of `kind` that reaches the person through its own edge (header, From line, requester, body mention, title).
fn doc_of(c: &Cast, kind: &str, n: usize) -> String {
    let (f, l, lg, t, y) = (c.first, c.last, c.login, c.topic, c.year);
    match kind {
        "slack" => format!(
            "Source: slack\nSubject: #crew: item {n}\n\n--- {l}, {f} <{lg}@example.com> @ {y}-03-1{n}T10:00:00-07:00\nMoved the {t} canary {n}.\n"
        ),
        "email" => format!(
            "Source: email\nSubject: Re: {t} plan {n}\n\nFrom: {f} {l} <{lg}@example.com>\nPlan {n} holds.\n"
        ),
        "ticket" => {
            format!("Source: ticket\nSubject: {t} disk {n}\nRequester: {lg}\n\nThe host ran out of space.\n")
        }
        "meeting-summary" => {
            format!(
                "Source: meeting-summary\nSubject: Meeting summary: sync {n}\n\nNotes\n{f} {l} said {t} wave {n} holds.\n"
            )
        }
        "design-doc" => {
            format!("Source: design-doc\nSubject: {t} layout {n}\n\n# Overview\n{f} {l} keeps two tiers.\n")
        }
        _ => format!("Source: wiki\nSubject: Run book {n}\n\n## {t} restart\n{f} {l} restarts the queue.\n"),
    }
}

fn file_of(tks: &Tks) -> PathBuf {
    tks.with_dispatcher(|x| tks_engine::read::cache_file(&x.tks.store, disk::NAME))
        .unwrap()
        .expect("a workspace has a cache directory")
}

/// The block of a question as a NEW process answers it (the in-memory index dropped), and whether the file was read.
fn cold(tks: &Tks, q: &str, as_of: &str) -> (Value, bool) {
    forget_index();
    let (h0, _) = disk::stats();
    let v = Backed(tks)
        .call(
            RELATIONAL_OP,
            &json!({"question": q, "as_of": as_of, "page": [], "rules": "v5.1", "force": true}),
        )
        .unwrap();
    (v, disk::stats().0 > h0)
}

/// The block a build from the store answers (no file, no index in memory); it writes the file again.
fn truth(tks: &Tks, q: &str, as_of: &str) -> Value {
    let _ = std::fs::remove_file(file_of(tks));
    let (v, hit) = cold(tks, q, as_of);
    assert!(!hit);
    v
}

fn questions(c: &Cast) -> [String; 4] {
    [
        format!("What has {} been up to lately?", nick(c)),
        format!("What has {} {} been working on lately?", c.first, c.last),
        format!("What is {} up to this week?", c.first),
        format!("What is the status of the {} design?", c.topic),
    ]
}

/// Every question: the next process misses the file (`want_hit` false) or reads it (true), and answers what a build answers.
fn check(tks: &Tks, c: &Cast, event: &str, want_hit: bool, bad: &mut Vec<String>) -> Vec<Value> {
    let as_of = format!("{}-03-20", c.year);
    let mut out = Vec::new();
    for (i, q) in questions(c).iter().enumerate() {
        let (got, hit) = cold(tks, q, &as_of);
        // only the first question of a state can miss: it rewrites the file for the next ones
        let want = want_hit || i > 0;
        if hit != want {
            bad.push(format!(
                "{} {event}: {q:?} read the file: {hit}, want {want}",
                c.login
            ));
        }
        let t = truth(tks, q, &as_of);
        if got != t {
            bad.push(format!(
                "{} {event}: {q:?} STALE\n got  {}\n want {}",
                c.login, got["text"], t["text"]
            ));
        }
        out.push(t);
    }
    out
}

#[test]
fn class_relational_index_never_stale() {
    let mut bad = Vec::new();
    for (vi, c) in CASTS.iter().enumerate() {
        let tmp = tempfile::tempdir().unwrap();
        let tks = workspace(tmp.path(), c);
        let y = c.year;
        for i in 0..20 {
            put(
                &tks,
                &format!("fl-{i:03}"),
                &format!("{y}-01-{:02}", 1 + i % 28),
                &format!("Source: email\nSubject: Note {i}\n\nRoutine note {i} about the cafeteria menu.\n"),
            );
        }
        put(
            &tks,
            &format!("ms-{y}0312-01"),
            &format!("{y}-03-12"),
            &doc_of(c, "meeting-summary", 1),
        );
        put(
            &tks,
            &format!("sl-{y}0313-01"),
            &format!("{y}-03-13"),
            &doc_of(c, "slack", 2),
        );
        assert!(
            tks.with_dispatcher(|x| tks_engine::read::counters_token(&x.tks.store))
                .unwrap()
                .is_some(),
            "the per-table counters are installed (the work-queue near miss depends on them)"
        );
        // the first process writes the file; the next one reads it
        let base = check(&tks, c, "start", false, &mut bad);
        if !file_of(&tks).is_file() {
            bad.push(format!("{}: no file written", c.login));
        }
        check(&tks, c, "unchanged", true, &mut bad);

        // near misses: a new handle on the workspace, a work-queue write, a read
        drop(tks);
        let tks = Tks::open(tmp.path().join("ws"), &opts()).unwrap();
        check(&tks, c, "reopened", true, &mut bad);
        sql(
            &tks,
            &format!(
                "INSERT INTO idempotency_keys VALUES ('k-{vi}', 'tasks.next', 'x', '{{}}', '{y}-03-20T00:00:00Z');"
            ),
        );
        check(&tks, c, "work-queue write", true, &mut bad);
        tks.call("documents.get", &json!({"doc_id": format!("ms-{y}0312-01")}))
            .unwrap();
        check(&tks, c, "read", true, &mut bad);

        // a document added (a kind of its own per variant)
        let added = format!("ad-{y}0315-0{vi}");
        put(&tks, &added, &format!("{y}-03-15"), &doc_of(c, c.kind, 3));
        let after_add = check(&tks, c, "document added", false, &mut bad);
        if after_add == base {
            bad.push(format!("{}: the added document changed no block", c.login));
        }
        // a revision of a document: the meeting summary no longer names the person
        let rev = format!("ms-{y}0312-01");
        put(
            &tks,
            &rev,
            &format!("{y}-03-12"),
            "Source: meeting-summary\nSubject: Meeting summary: sync 1\n\nNotes\nThe plan holds.\n",
        );
        let revs = tks
            .with_dispatcher(|x| {
                x.tks.store.query(
                    &format!("select current_revision from documents where doc_id='{rev}'"),
                    &[],
                )
            })
            .unwrap()
            .unwrap();
        if revs
            .first()
            .and_then(|r| r.get("current_revision"))
            .and_then(Value::as_i64)
            != Some(2)
        {
            bad.push(format!("{}: no revision 2 of {rev}: {revs:?}", c.login));
        }
        check(&tks, c, "revision", false, &mut bad);
        // a commitment owned by the person on a filler document
        sql(
            &tks,
            &format!(
                "INSERT INTO commitments (rec_id, kind, text, owner_entity_id, status, source_doc, observed_at, quote, extractor_ver) \
             VALUES ('r-{vi}', 'action', 'Review the {t} plan', '{lg}', 'open', 'fl-005', '{y}-03-01T00:00:00Z', 'q', 'test');",
                t = c.topic,
                lg = c.login
            ),
        );
        check(&tks, c, "commitment added", false, &mut bad);
        // a registry split (as swap21 F1/F3): the first name moves to a new person
        let before_split = check(&tks, c, "before split", true, &mut bad);
        let sp = tks
            .call(
                "entities.split",
                &json!({"entity_id": c.login, "new_entity_id": format!("{}x", c.login), "name": format!("{} Other", c.first),
                        "type": "Person", "aliases": [c.first], "reason": "class test"}),
            )
            .unwrap();
        let after_split = check(&tks, c, "split", false, &mut bad);
        if after_split == before_split {
            bad.push(format!("{}: the split changed no block", c.login));
        }
        // the registry event of a split or an alias removal (its `split-...` / `alias_remove-...` id is in the event)
        let ev = |v: &Value| {
            let id = v
                .as_object()
                .into_iter()
                .flatten()
                .find_map(|(_, x)| {
                    x.as_str()
                        .filter(|s| s.starts_with("split-") || s.starts_with("alias_remove-"))
                })
                .unwrap_or_else(|| panic!("no decision id in {v}"))
                .to_string();
            let evs = tks.call("registry.events", &json!({"limit": 50})).unwrap();
            let hit = |e: &Value| e.to_string().contains(&format!("\"{id}\""));
            evs.as_object()
                .into_iter()
                .flat_map(|m| m.values())
                .filter_map(Value::as_array)
                .flatten()
                .filter(|e| hit(e))
                .find_map(|e| e.get("event_id").and_then(Value::as_str).map(str::to_string))
                .unwrap_or_else(|| panic!("no registry event for {id} in {evs}"))
        };
        tks.call("registry.undo", &json!({"event_id": ev(&sp)})).unwrap();
        let undone = check(&tks, c, "undo split", false, &mut bad);
        if undone != before_split {
            bad.push(format!(
                "{}: the undo of the split did not restore the blocks",
                c.login
            ));
        }
        // an alias removal (as swap21 F2/F4-F6), then its undo
        let full = format!("{} {}", c.first, c.last);
        let ar = tks
            .call(
                "entities.alias_remove",
                &json!({"entity_id": c.login, "aliases": [nick(c)], "reason": "class test"}),
            )
            .unwrap();
        let after_rm = check(&tks, c, "alias removal", false, &mut bad);
        if after_rm == undone {
            bad.push(format!(
                "{}: the alias removal changed no block ({full})",
                c.login
            ));
        }
        tks.call("registry.undo", &json!({"event_id": ev(&ar)})).unwrap();
        let undone2 = check(&tks, c, "undo alias removal", false, &mut bad);
        if undone2 != undone {
            bad.push(format!(
                "{}: the undo of the alias removal did not restore the blocks",
                c.login
            ));
        }
        // corpus growth: unrelated documents, three rounds
        for round in 0..3 {
            for j in 0..5 {
                put(
                    &tks,
                    &format!("gx-{round}-{j}"),
                    &format!("{y}-03-0{}", 1 + j),
                    &format!(
                        "Source: slack\nSubject: #misc: {round} {j}\n\n--- Akers, Wendeline <wakely@example.com> @ {y}-03-01T09:00:00-07:00\nLunch {j}.\n"
                    ),
                );
            }
            let g = check(&tks, c, &format!("growth {round}"), false, &mut bad);
            if g != undone2 {
                bad.push(format!(
                    "{}: unrelated documents moved a block (round {round})",
                    c.login
                ));
            }
        }
        // a damaged file (truncated, or another key's bytes) is rebuilt
        let f = file_of(&tks);
        let bytes = std::fs::read(&f).unwrap();
        std::fs::write(&f, &bytes[..bytes.len() / 2]).unwrap();
        check(&tks, c, "truncated file", false, &mut bad);
        let mut other = bytes.clone();
        if let Some(b) = other.get_mut(12) {
            *b ^= 0x20;
        }
        std::fs::write(&f, &other).unwrap();
        check(&tks, c, "foreign key", false, &mut bad);
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}
