//! Class-level regression test of TF-1 (tokfold; blind audit #7 D2-25, a DEV set): a compound word written open, hyphenated or
//! closed (`hard coded` / `hard-coded` / `hardcoded`) is one search key when the corpus writes it closed somewhere, so a question in
//! one spelling finds the rows written in another. Every read goes through the dispatcher's `facts.search` over a generated
//! workspace: eight compounds (six with all three forms, two with no open form), each form in a document of another kind (mail,
//! ticket, meeting notes, design doc), asked in each form; near-misses that must not fold (two words never written closed, a
//! hyphenated proper name, a number range, ids, dates, a pair broken by a line or a comma); a corpus-growth variant (0 and 50
//! unrelated documents), and the incremental index (the closed form arrives in a later document, and rows built before it fold).
//! Invented names, years 2029-2031.
#![allow(
    clippy::unwrap_used,
    clippy::too_many_lines,
    clippy::panic,
    clippy::format_collect,
    clippy::needless_pass_by_value
)] // class tests: a test fails by panicking; tables and generated text

use crate::Dispatcher;
use serde_json::json;
use std::collections::BTreeSet;
use tks_engine::facade::Tks;
use tks_store::Store;
use tks_tasks::PassConfig;
use tks_workspace::Workspace;

const KINDS: [&str; 4] = ["EMAIL", "TICKET", "STT_SUMMARY", "DESIGN_DOC"];

fn open() -> (tempfile::TempDir, Dispatcher) {
    let dir = tempfile::tempdir().unwrap();
    let corpus = dir.path().join("corpus");
    std::fs::create_dir_all(corpus.join("docs")).unwrap();
    std::fs::write(corpus.join("seed.json"), "{}").unwrap();
    std::fs::write(corpus.join("manifest.json"), "{}").unwrap();
    let ws = Workspace::at(
        dir.path().join("t.db"),
        &corpus,
        Some(dir.path().to_path_buf()),
        Some("t"),
    );
    let tks = Tks::open(ws, false).unwrap();
    crate::ops::register(&tks);
    (dir, Dispatcher::new(tks, PassConfig::default(), false))
}

/// One document with one record whose quote is its sentence.
fn add(d: &mut Dispatcher, id: &str, kind: &str, date: &str, sentence: &str) {
    let text = format!("Quarry notes {id}\n\n{sentence}\n");
    d.call(
        "poc.ingest_doc",
        &json!({"text": text, "source": format!("{id}.md"), "date": date, "doc_id": id}),
    )
    .unwrap();
    let meta = json!({"date": date, "type": kind, "file": format!("{id}.md")});
    let mut stats = tks_engine::commitments::DocStats::default();
    let mut errors = Vec::new();
    d.tks.store.ensure_commitments().unwrap();
    tks_engine::commitments::apply_doc(
        &d.tks.store,
        &d.tks.ws,
        tks_engine::commitments::DocInput {
            id,
            meta: &meta,
            text: &text,
        },
        &json!({"records": [{"kind": "action", "text": sentence, "quote": sentence, "owner": "Ysolde Brannock", "status": "open"}]}),
        &mut errors,
        &mut stats,
    )
    .unwrap();
    assert!(errors.is_empty(), "{errors:?}");
}

/// The documents of the commitment rows `facts.search` finds for `q`, in rank order (first row of each).
fn ranked_docs(d: &mut Dispatcher, q: &str) -> Vec<String> {
    let r = d.call("facts.search", &json!({"text": q, "limit": 100})).unwrap();
    let mut out: Vec<String> = Vec::new();
    for x in r["rows"].as_array().into_iter().flatten() {
        if x["kind"] != "commitment" {
            continue;
        }
        if let Some(doc) = x["doc_id"].as_str()
            && !out.iter().any(|o| o == doc)
        {
            out.push(doc.to_string());
        }
    }
    out
}

fn docs_of(d: &mut Dispatcher, q: &str) -> BTreeSet<String> {
    ranked_docs(d, q).into_iter().collect()
}

/// (open, hyphenated, closed, the sentence around the compound: `{}` is the form)
const COMPOUNDS: [(Option<&str>, &str, &str, &str); 8] = [
    (
        Some("hard coded"),
        "hard-coded",
        "hardcoded",
        "the Pellow test keeps a {} tenant id",
    ),
    (
        Some("follow up"),
        "follow-up",
        "followup",
        "Caspian owes a {} on the Wexcombe gamma alarm",
    ),
    (
        Some("sign off"),
        "sign-off",
        "signoff",
        "the Saltash launch waits for a {} from legal",
    ),
    (
        Some("re run"),
        "re-run",
        "rerun",
        "Ivel will {} the Fenwick load suite tonight",
    ),
    (
        Some("hand off"),
        "hand-off",
        "handoff",
        "the Tidewell {} to the night shift slipped",
    ),
    (
        Some("run book"),
        "run-book",
        "runbook",
        "the Ossory {} lacks the failover step",
    ),
    (None, "on-call", "oncall", "the Larch {} rotation starts in March"),
    (None, "e-mail", "email", "send the Brisk {} digest to the vendor"),
];

/// TF-1 (class `a compound meets its open, hyphenated and closed forms`).
#[test]
fn class_a_compound_meets_its_open_hyphenated_and_closed_forms() {
    for growth in [0usize, 50] {
        let (_dir, mut d) = open();
        for g in 0..growth {
            add(
                &mut d,
                &format!("u{g}"),
                KINDS[g % 4],
                "2029-11-02",
                &format!("Marrow batch {g} moved to the Quillon queue without a hard limit on code size"),
            );
        }
        let mut want: Vec<(usize, Vec<String>)> = Vec::new();
        for (i, (open, hy, closed, sent)) in COMPOUNDS.iter().enumerate() {
            let mut ids = Vec::new();
            for (k, form) in [*open, Some(*hy), Some(*closed)].iter().enumerate() {
                let Some(form) = form else { continue };
                let id = format!("c{i}f{k}");
                add(
                    &mut d,
                    &id,
                    KINDS[(i + k) % 4],
                    &format!("2030-0{}-1{k}", 1 + i % 9),
                    &format!(
                        "{} ({})",
                        sent.replace("{}", form),
                        [
                            "per Amberly",
                            "Dorrit confirmed it",
                            "noted at the Kestle standup"
                        ][k]
                    ),
                );
                ids.push(id);
            }
            want.push((i, ids));
        }
        for (i, ids) in &want {
            let (open, hy, closed, _) = COMPOUNDS[*i];
            let expect: BTreeSet<String> = ids.iter().cloned().collect();
            for q in [open, Some(hy), Some(closed)].into_iter().flatten() {
                // every form ranks first: before any document that holds only one word of the compound (`hand off` for `sign
                // off`) and before the unrelated ones (`hard limit`, `code size`)
                let got = ranked_docs(&mut d, q);
                let head: BTreeSet<String> = got.iter().take(expect.len()).cloned().collect();
                assert_eq!(
                    head, expect,
                    "growth {growth}: {q:?} ranked {got:?}, every form of {closed} is {expect:?}"
                );
            }
        }
    }
}

/// TF-1 negatives: two words the corpus never writes closed, a hyphenated proper name, a number range, ids, dates, a pair broken
/// by a sentence end or by a comma, a single letter and a word (`a part`), a closed form written only as an identifier.
#[test]
fn class_a_compound_fold_negatives() {
    for growth in [0usize, 50] {
        let (_dir, mut d) = open();
        for g in 0..growth {
            add(
                &mut d,
                &format!("u{g}"),
                KINDS[g % 4],
                "2029-11-02",
                &format!("Marrow batch {g} moved to the Quillon queue"),
            );
        }
        let docs = [
            ("n1", "the Pellow data set is stale since the reindex"),
            ("n2", "Jean-Luc Varga will review the Brisk alarms"),
            ("n3", "pages 12-16 of the Saltash design are missing"),
            ("n4", "build 1216 of the Saltash design failed"),
            ("n5", "see RV-12345 and tk-20301221-03 for the Ossory patch"),
            (
                "n6",
                "the Ossory patch is CR12345 in tk20301221 and sl-20301222-01",
            ),
            ("n7", "the Fenwick cutover moved to 2030-01-02"),
            ("n8", "the Fenwick cutover moved to 20300102 in the planner"),
            ("n9", "a part of the Tidewell budget is unspent"),
            ("n10", "kept apart from the Tidewell budget"),
            ("n11", "the Wexcombe team pushed hard. Code freeze starts Monday"),
            ("n12", "the Wexcombe team, hard, coded the limit by hand"),
            ("n13", "the Wexcombe hardcode is gone"),
            ("n14", "the Quillon IteratorAge alarm fired twice"),
            ("n15", "the Quillon iterator-age alarm fired again"),
            ("n16", "Marrow added a pollQueue probe"),
            ("n17", "Marrow will poll queue depth every hour"),
        ];
        for (i, (id, t)) in docs.iter().enumerate() {
            add(&mut d, id, KINDS[i % 4], &format!("2031-02-{:02}", i + 1), t);
        }
        let set = |v: &[&str]| -> BTreeSet<String> { v.iter().map(|s| (*s).to_string()).collect() };
        // `dataset` is no word of the corpus: nothing folds, and the open pair still finds its own document
        assert_eq!(docs_of(&mut d, "dataset"), set(&[]), "growth {growth}");
        assert_eq!(docs_of(&mut d, "\"data set\""), set(&["n1"]), "growth {growth}");
        // a hyphenated name keeps its parts and is no closed word
        assert_eq!(docs_of(&mut d, "jeanluc"), set(&[]), "growth {growth}");
        assert_eq!(docs_of(&mut d, "Jean-Luc"), set(&["n2"]), "growth {growth}");
        // a number range, an id and a date are not compounds even when the corpus writes the digits closed
        assert_eq!(docs_of(&mut d, "1216"), set(&["n4"]), "growth {growth}");
        assert_eq!(docs_of(&mut d, "cr12345"), set(&["n6"]), "growth {growth}");
        assert_eq!(docs_of(&mut d, "tk20301221"), set(&["n6"]), "growth {growth}");
        assert_eq!(docs_of(&mut d, "20300102"), set(&["n8"]), "growth {growth}");
        // a single letter and a word is no compound (`a part` is not `apart`)
        assert_eq!(docs_of(&mut d, "apart"), set(&["n10"]), "growth {growth}");
        // `hard` and `code` across a sentence end or a comma are no compound of `hardcode`
        assert_eq!(docs_of(&mut d, "hardcode"), set(&["n13"]), "growth {growth}");
        // a word the corpus writes only as an identifier (`IteratorAge`, `pollQueue`) is a name, no closed compound
        assert_eq!(docs_of(&mut d, "iteratorage"), set(&["n14"]), "growth {growth}");
        assert_eq!(
            docs_of(&mut d, "\"iterator-age\""),
            set(&["n15"]),
            "growth {growth}"
        );
        assert_eq!(docs_of(&mut d, "pollqueue"), set(&["n16"]), "growth {growth}");
        assert!(!docs_of(&mut d, "poll queue").contains("n16"), "growth {growth}");
    }
}

/// TF-1, the incremental index: rows indexed while the corpus had no closed form fold once a later document writes it closed (the
/// rows are reused from the earlier index, not rebuilt).
#[test]
fn class_a_compound_folds_when_the_closed_form_arrives_later() {
    let (_dir, mut d) = open();
    add(
        &mut d,
        "h1",
        "TICKET",
        "2030-05-01",
        "the Pellow test keeps a hard-coded tenant id",
    );
    add(
        &mut d,
        "h2",
        "EMAIL",
        "2030-05-02",
        "the Pellow tenant id is hard coded in two suites",
    );
    let set = |v: &[&str]| -> BTreeSet<String> { v.iter().map(|s| (*s).to_string()).collect() };
    assert_eq!(docs_of(&mut d, "hardcoded"), set(&[]));
    assert_eq!(docs_of(&mut d, "hard-coded"), set(&["h1", "h2"]));
    add(
        &mut d,
        "h3",
        "STT_SUMMARY",
        "2030-05-03",
        "Ysolde removed one hardcoded tenant id",
    );
    assert_eq!(docs_of(&mut d, "hardcoded"), set(&["h1", "h2", "h3"]));
    assert_eq!(docs_of(&mut d, "hard coded"), set(&["h1", "h2", "h3"]));
    assert_eq!(docs_of(&mut d, "hard-coded"), set(&["h1", "h2", "h3"]));
}
