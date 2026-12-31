//! agent-ux AU-1: `tks agent review-apply PACK.index.json answers.json` run a second time with the same answers is an idempotent
//! replay (Level 1 changes nothing) but printed the first run's tally again ("applied 2 answer(s), ... 3 facts promoted"), as if it had
//! applied them a second time. The class `class_review_apply_twice_reports_already_applied`: whatever the pack (several worlds:
//! document kinds, entity types, years 2029-2031, a growth variant with unrelated groups) and whatever mix of answers (new entity
//! of several types, noise, skip, unanswered), the second run of the same answers reports `applied 0 answer(s), already applied N`, 0 facts
//! promoted, 0 owners bound, and leaves every table of the database and the registry log exactly as the first run left them. Near
//! misses that must NOT say "already applied": the first apply itself, a dry run (before or after), and a second answers file that
//! differs (another question answered): that one is a new apply and counts what it changes. The terminal review's one line
//! (`review`) is held to the same rule through the same helper ([`crate::pipeline::already_applied`]).
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::too_many_lines
)] // class tests: a test fails by panicking

use crate::client::L1;
use crate::pipeline::already_applied;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::Path;

/// One world: the person every fact is about, the document type, the year and the groups of new surfaces (each group a list of
/// variants that the pack asks about together) with the answer key each group gets (`None`: left unanswered).
struct World {
    person: (&'static str, &'static str),
    doc_type: &'static str,
    year: u32,
    groups: Vec<(Vec<String>, Option<&'static str>)>,
}

fn worlds() -> Vec<World> {
    let g = |v: &[&str], a: Option<&'static str>| (v.iter().map(|s| (*s).to_string()).collect(), a);
    vec![
        World {
            person: ("orla", "Orla Penhale"),
            doc_type: "STT_SUMMARY",
            year: 2029,
            groups: vec![
                g(&["Quillmoor", "Quillmoor Service"], Some("New Service")),
                g(&["Brackwater"], Some("Noise / ignore")),
                g(&["Tansy Board"], None),
            ],
        },
        World {
            person: ("idris", "Idris Valcourt"),
            doc_type: "RAW_TRANSCRIPT",
            year: 2030,
            groups: vec![
                g(&["Fernhollow"], Some("New Project")),
                g(&["Gallowmere", "Gallowmere Hub"], Some("New Service")),
                g(&["Wrenfield"], Some("Skip")),
            ],
        },
        World {
            person: ("sabine", "Sabine Okoro"),
            doc_type: "STT_SUMMARY",
            year: 2031,
            groups: vec![
                g(&["Lanternfish", "Lanternfish API"], Some("New Service")),
                g(&["Marrowgate"], Some("New Project")),
            ],
        },
        World {
            person: ("teodor", "Teodor Rask"),
            doc_type: "RAW_TRANSCRIPT",
            year: 2030,
            groups: vec![
                g(&["Cobblewick"], Some("Noise / ignore")),
                g(&["Duskwater"], None),
            ],
        },
    ]
}

/// Put one document per variant: `<person> owns <variant>` (staged until the surface is known).
fn seed_docs(l1: &L1, w: &World, groups: &[(Vec<String>, Option<&'static str>)], tag: &str) {
    for (gi, (vars, _)) in groups.iter().enumerate() {
        for (vi, obj) in vars.iter().enumerate() {
            let id = format!("d-{tag}-{gi}-{vi}");
            let day = format!("{}-{:02}-{:02}", w.year, 1 + gi % 12, 3 + vi);
            let text = format!("Standup notes. {} owns {obj}. Item noted.", w.person.1);
            l1.call(
                "poc.ingest_doc",
                &json!({"text": text, "source": format!("{id}.md"), "date": day, "doc_id": id, "doc_type": w.doc_type,
                        "idempotency_key": format!("ingest-{id}")}),
            )
            .unwrap();
            l1.call(
                "poc.apply_response",
                &json!({"doc_id": id, "idempotency_key": format!("apply-{id}"), "response": {"facts": [{
                    "subject": w.person.0, "predicate": "owns", "qualifiers": {}, "object": obj, "object_kind": "entity",
                    "object_type_guess": "Service", "valid_from": day, "time_resolution": "DEFAULTED_TO_OBSERVED",
                    "assertion_mode": "OBSERVATION", "supersedes": null, "quote": format!("{} owns {obj}.", w.person.1)}],
                    "unresolved_mentions": []}}),
            )
            .unwrap();
        }
    }
}

/// Every table's row count and the registry log's line count: the store as a whole.
fn snapshot(root: &Path) -> BTreeMap<String, i64> {
    let db = root.join("out").join("tks.db");
    let c = rusqlite::Connection::open(&db).unwrap();
    let tables: Vec<String> = c
        .prepare("SELECT name FROM sqlite_master WHERE type='table' ORDER BY name")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    let mut out = BTreeMap::new();
    for t in tables {
        let n: i64 = c
            .query_row(&format!("SELECT COUNT(*) FROM \"{t}\""), [], |r| r.get(0))
            .unwrap();
        out.insert(t, n);
    }
    let log = std::fs::read_to_string(root.join("corpus").join("registry_log.jsonl")).unwrap_or_default();
    out.insert(
        "registry_log.jsonl lines".into(),
        i64::try_from(log.lines().count()).unwrap(),
    );
    out
}

/// `tks agent --workspace <root> <argv...>`: the exit code and the text it printed.
fn agent(root: &Path, state: &Path, argv: &[&str]) -> (u8, String) {
    let mut full: Vec<String> = vec![
        "--workspace".into(),
        root.display().to_string(),
        "--state-dir".into(),
        state.display().to_string(),
    ];
    full.extend(argv.iter().map(|s| (*s).to_string()));
    let a = crate::cli::parse(&full).unwrap();
    let mut out = Vec::new();
    let code = crate::cli::run(&a, &mut out).unwrap_or_else(|e| panic!("{argv:?}: {e:?}"));
    (code, String::from_utf8(out).unwrap())
}

/// The answers file of a pack: one choice key per question whose group has an answer.
fn answers_for(pack: &[Value], index: &[Value], groups: &[(Vec<String>, Option<&'static str>)]) -> Value {
    let mut ans = serde_json::Map::new();
    for e in index {
        let members: Vec<&str> = e["members"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(Value::as_str)
            .collect();
        let Some((_, Some(label))) = groups
            .iter()
            .find(|(vars, _)| vars.iter().any(|v| members.contains(&v.as_str())))
        else {
            continue;
        };
        let id = e["id"].as_str().unwrap();
        let q = pack.iter().find(|q| q["id"].as_str() == Some(id)).unwrap();
        let key = q["keys"]
            .as_object()
            .and_then(|k| {
                k.iter()
                    .find(|(_, v)| v.as_str() == Some(label))
                    .map(|(k, _)| k.clone())
            })
            .unwrap_or_else(|| (*label).to_string());
        ans.insert(id.into(), json!(key));
    }
    Value::Object(ans)
}

fn line_of(text: &str) -> &str {
    text.lines().last().unwrap_or("")
}

/// The number after `label` in `line` (`applied 2 answer(s)` -> 2 for `applied `).
fn num_after(line: &str, label: &str) -> Option<i64> {
    let at = line.find(label)? + label.len();
    line[at..]
        .split(|c: char| !c.is_ascii_digit())
        .next()?
        .parse()
        .ok()
}

#[test]
fn class_review_apply_twice_reports_already_applied() {
    for (wi, w) in worlds().iter().enumerate() {
        for growth in [0usize, 3] {
            let tmp = tempfile::tempdir().unwrap();
            let root = tmp.path().join("ws");
            let state = tmp.path().join("state");
            let seed = json!({"persons": {w.person.0: {"type": "Person", "name": w.person.1,
                                                       "aliases": [w.person.1, w.person.1.split(' ').next().unwrap()]}}});
            let tks = tks_sdk::Tks::create(
                &root,
                &tks_sdk::CreateOptions {
                    seed: Some(seed),
                    ..tks_sdk::CreateOptions::default()
                },
                &tks_sdk::OpenOptions::default(),
            )
            .unwrap();
            let l1 = L1::new(Box::new(tks), "inprocess");
            seed_docs(&l1, w, &w.groups, "w");
            // growth: unrelated groups the answers leave alone (unanswered)
            let extra: Vec<(Vec<String>, Option<&'static str>)> = (0..growth)
                .map(|k| (vec![format!("Saltreach{wi}{k}")], None))
                .collect();
            seed_docs(&l1, w, &extra, "g");
            drop(l1);
            let review = tmp.path().join("review");
            let (code, _) = agent(
                &root,
                &state,
                &["review-pack", "20", "--out", &review.display().to_string()],
            );
            assert_eq!(code, 0);
            let pack: Vec<Value> =
                serde_json::from_str(&std::fs::read_to_string(review.join("pack.json")).unwrap()).unwrap();
            let index: Vec<Value> =
                serde_json::from_str(&std::fs::read_to_string(review.join("pack.index.json")).unwrap())
                    .unwrap();
            let answers = answers_for(&pack, &index, &w.groups);
            let ans_path = tmp.path().join("answers.json");
            std::fs::write(&ans_path, answers.to_string()).unwrap();
            let (idx_s, ans_s) = (
                review.join("pack.index.json").display().to_string(),
                ans_path.display().to_string(),
            );
            let ctx = format!("world {wi} growth {growth} answers {answers}");

            // near miss: a dry run first is not an apply and never "already applied"
            let s0 = snapshot(&root);
            let (_, dry) = agent(&root, &state, &["review-apply", &idx_s, &ans_s, "--dry-run"]);
            assert!(!dry.contains("already applied"), "{ctx}: dry run: {dry}");
            assert_eq!(snapshot(&root), s0, "{ctx}: a dry run wrote");

            // the first apply: counts what it changed
            let (c1, first) = agent(&root, &state, &["review-apply", &idx_s, &ans_s]);
            let first = line_of(&first).to_string();
            assert!(!first.contains("already applied"), "{ctx}: first apply: {first}");
            let s1 = snapshot(&root);
            let applied1 = num_after(&first, "applied ").unwrap();
            // the pack groups variants as the engine sees fit: count the questions answered with something other than Skip
            let decided = answers
                .as_object()
                .unwrap()
                .iter()
                .filter(|(id, k)| {
                    let q = pack
                        .iter()
                        .find(|q| q["id"].as_str() == Some(id.as_str()))
                        .unwrap();
                    q["keys"].get(k.as_str().unwrap()).and_then(Value::as_str) != Some("Skip")
                })
                .count();
            assert!(decided > 0, "{ctx}");
            assert_eq!(applied1, i64::try_from(decided).unwrap(), "{ctx}: {first}");
            assert!(first.ends_with(" 0 error(s)"), "{ctx}: {first}");
            assert_ne!(s1, s0, "{ctx}: the first apply changed nothing: {first}");

            // the replay: nothing changes, and the line says so
            let (c2, second) = agent(&root, &state, &["review-apply", &idx_s, &ans_s]);
            let second = line_of(&second).to_string();
            assert_eq!(c2, c1, "{ctx}");
            assert_eq!(num_after(&second, "applied ").unwrap(), 0, "{ctx}: {second}");
            assert_eq!(
                num_after(&second, "already applied ").unwrap(),
                applied1,
                "{ctx}: {second}"
            );
            assert!(
                second.contains(" 0 facts promoted, 0 owners bound,"),
                "{ctx}: {second}"
            );
            assert_eq!(snapshot(&root), s1, "{ctx}: the replay changed the store");
            // a third time: the same
            let (_, third) = agent(&root, &state, &["review-apply", &idx_s, &ans_s]);
            assert_eq!(line_of(&third), second, "{ctx}");
            assert_eq!(snapshot(&root), s1, "{ctx}");
            // --json carries the same counts
            let (_, js) = agent(&root, &state, &["--json", "review-apply", &idx_s, &ans_s]);
            let js: Value = serde_json::from_str(js.trim()).unwrap();
            assert_eq!(js["applied"], json!(0), "{ctx}: {js}");
            assert_eq!(js["already_applied"], json!(applied1), "{ctx}: {js}");
            assert_eq!(js["facts_promoted"], json!(0), "{ctx}: {js}");

            // near miss: a dry run after the apply is still a dry run, not a replay
            let (_, dry2) = agent(&root, &state, &["review-apply", &idx_s, &ans_s, "--dry-run"]);
            assert!(!dry2.contains("already applied"), "{ctx}: {dry2}");
            assert_eq!(snapshot(&root), s1, "{ctx}");

            // near miss: other answers (an unanswered group of the growth answered now) are a new apply
            if let Some(e) = index.iter().find(|e| {
                e["members"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|m| m.as_str().is_some_and(|m| m.starts_with("Saltreach")))
            }) {
                let id = e["id"].as_str().unwrap();
                let q = pack.iter().find(|q| q["id"].as_str() == Some(id)).unwrap();
                let key = q["keys"]
                    .as_object()
                    .and_then(|k| {
                        k.iter()
                            .find(|(_, v)| v.as_str() == Some("Noise / ignore"))
                            .map(|(k, _)| k.clone())
                    })
                    .unwrap();
                let other = tmp.path().join("answers2.json");
                std::fs::write(&other, json!({id: key}).to_string()).unwrap();
                let (_, l) = agent(
                    &root,
                    &state,
                    &["review-apply", &idx_s, &other.display().to_string()],
                );
                let l = line_of(&l).to_string();
                assert!(!l.contains("already applied"), "{ctx}: {l}");
                assert_eq!(num_after(&l, "applied ").unwrap(), 1, "{ctx}: {l}");
                assert_ne!(snapshot(&root), s1, "{ctx}: the new answer changed nothing");
            }
        }
    }
}

/// The helper itself: only a replayed receipt is rewritten; a fresh or receipt-less result is left exactly as it is.
#[test]
fn class_already_applied_rewrites_only_a_replay() {
    let base = json!({"applied": 3, "skipped": 1, "unanswered": 2, "errors": [], "facts_promoted": 5, "owners_bound": 2});
    let mut fresh = base.clone();
    fresh["receipt"] = json!({"idempotency_key": "pack-x", "replayed": false});
    assert_eq!(already_applied(fresh.clone()), fresh);
    assert_eq!(already_applied(base.clone()), base);
    let mut odd = base.clone();
    odd["receipt"] = json!({"replayed": "yes"});
    assert_eq!(already_applied(odd.clone()), odd);
    for (n, err) in [
        (0, json!([])),
        (2, json!([{"id": "c1", "error": "unknown entity"}])),
    ] {
        let mut r = base.clone();
        r["applied"] = json!(n);
        r["errors"] = err.clone();
        r["receipt"] = json!({"idempotency_key": "pack-x", "replayed": true});
        let got = already_applied(r);
        assert_eq!(got["applied"], json!(0));
        assert_eq!(got["already_applied"], json!(n));
        assert_eq!(got["facts_promoted"], json!(0));
        assert_eq!(got["owners_bound"], json!(0));
        assert_eq!(
            (got["skipped"].clone(), got["unanswered"].clone()),
            (json!(1), json!(2))
        );
        assert_eq!(
            got["errors"], err,
            "a replay keeps the first run's errors: those answers are still not applied"
        );
        let line = crate::cli::fmt_review_apply(&got, false);
        assert_eq!(
            line,
            format!(
                "applied 0 answer(s), already applied {n}, skipped 1, unanswered 2, 0 facts promoted, 0 owners bound, {} error(s)",
                err.as_array().unwrap().len()
            )
        );
    }
}
