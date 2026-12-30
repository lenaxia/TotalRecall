//! PC-1 (pc-followups): one surface that names two or more existing people. The class
//! `class_people_answer_names_each_person_of_one_surface`: whatever separator joins them (` / `, `/`, ` and `, `&`), however many
//! people (2-4), and whichever way a part is written (a registered form, `Last, First`, a leading `@`), the pack offers
//! `people:<id>+<id>` exactly when EVERY part resolves to a registry Person; the judges' agreement on it is pre-filled (never
//! automatic); applying it makes the surface an alias of each person (the mention names each), resolves it to none of them (a
//! commitment with that owner text keeps no single owner, the group role of D63), records the answer on the clarification and in
//! the registry log, replays the same on a rebuild, and undoes completely. Near misses: one part unresolved, a part that is a
//! Service, the same person twice, a lone `Last, First` name, a word that merely contains `and`; and refusals: a Service id, one
//! id, an unknown id, a surface already bound to someone else.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::too_many_lines,
    clippy::assert_is_empty
)] // class tests: a test fails by panicking

use crate::pack::{apply_prefill, people_choice};
use crate::precheck::{Outcome, Policy, judge_pair, norm_answer};
use serde_json::{Map, Value, json};
use tks_store::{SqliteStore, Store};
use tks_triage::DecideOpts;

/// Invented people: (id, name, a registered short form).
const PEOPLE: [(&str, &str, &str); 6] = [
    ("ilvarr", "Ilse Varrow", "Ilse"),
    ("tquent", "Teodor Quenby", "Teodor"),
    ("mekwas", "Marisol Ekwasi", "Marisol"),
    ("bokanu", "Bram Okanu", "Bram"),
    ("svarnl", "Saskia Varnell", "Saskia"),
    ("olindh", "Otto Lindhagen", "Otto"),
];

fn seed_json(extra: usize) -> Value {
    let mut people = Map::new();
    for (id, name, short) in PEOPLE {
        people.insert(
            id.into(),
            json!({"type": "Person", "name": name, "aliases": [name, short]}),
        );
    }
    let mut services = Map::new();
    services.insert(
        "quillmoss".into(),
        json!({"type": "Service", "name": "Quillmoss", "aliases": ["Quillmoss", "Bramble"]}),
    );
    // corpus growth: unrelated entities
    for i in 0..extra {
        services.insert(
            format!("filler-{i}"),
            json!({"type": "Concept", "name": format!("Filler {i} 2030"), "aliases": [format!("Filler {i} 2030")]}),
        );
    }
    json!({"people": people, "services": services})
}

fn store_in(dir: &std::path::Path, extra: usize) -> SqliteStore {
    std::fs::write(dir.join("seed.json"), tks_core::pyjson::dumps(&seed_json(extra))).unwrap();
    if !dir.join("registry_log.jsonl").exists() {
        std::fs::write(dir.join("registry_log.jsonl"), "").unwrap();
    }
    let s = SqliteStore::memory().unwrap();
    tks_engine::seed::seed(&s, dir).unwrap();
    s
}

/// How part `k` of a surface writes person `p`: the registered short form, the full name, `Last, First`, or `@` + short form.
fn written(p: usize, k: usize) -> String {
    let (_, name, short) = PEOPLE[p];
    match k % 4 {
        0 => short.to_string(),
        1 => name.to_string(),
        2 => {
            let (first, last) = name.split_once(' ').unwrap();
            format!("{last}, {first}")
        }
        _ => format!("@{short}"),
    }
}

const SEPS: [&str; 4] = [" / ", "/", " and ", " & "];

/// The surface of variant `v`: `n` people joined by separator `sep` (an `and` list puts `, ` between the first parts when n > 2
/// would be an Oxford list; here every joint is the same separator).
fn surface(v: usize, n: usize, sep: &str) -> (String, Vec<String>) {
    let ps: Vec<usize> = (0..n).map(|i| (v + i) % PEOPLE.len()).collect();
    let parts: Vec<String> = ps.iter().enumerate().map(|(k, p)| written(*p, k + v)).collect();
    (
        parts.join(sep),
        ps.iter().map(|p| PEOPLE[*p].0.to_string()).collect(),
    )
}

fn on() -> Policy {
    Policy {
        enabled: true,
        auto_resolve: true,
        prefill: true,
        promote: true,
        choices: true,
        ..Policy::default()
    }
}

#[test]
fn class_people_answer_names_each_person_of_one_surface() {
    let mut v = 0usize;
    for (si, sep) in SEPS.iter().enumerate() {
        for n in 2..=4usize {
            v += 1;
            let tmp = tempfile::tempdir().unwrap();
            let store = store_in(tmp.path(), (v % 3) * 4);
            let (surf, ids) = surface(v + si, n, sep);
            // ---- choices: the pack offers people:<ids> in the surface's order
            let (label, answer) = people_choice(&store, &surf, std::slice::from_ref(&surf))
                .unwrap()
                .unwrap_or_else(|| panic!("variant {v} `{surf}`: no people choice"));
            assert_eq!(answer, format!("people:{}", ids.join("+")), "`{surf}`");
            assert!(label.starts_with("People: "), "{label}");
            // ---- prefill: both judges give it, in any order of ids: pre-filled, never automatic
            let mut rev = ids.clone();
            rev.reverse();
            assert_eq!(
                norm_answer(&answer),
                norm_answer(&format!("people:{}", rev.join("+")))
            );
            let item = json!({"key": "k", "kind": "entity", "members": [surf], "head": surf, "n_docs": 3, "task_phrase": null,
                              "person_like": true, "choices": [{"label": label, "answer": answer}]});
            let doc = format!(
                "{surf} will reseal sluice gate {v} by 2030-0{}-1{}.",
                1 + v % 8,
                v % 9
            );
            let load = |_: &str| Some(doc.clone());
            let exists = |e: &str| ids.iter().any(|x| x == e);
            let va = json!({"class": "already-answered", "answer": answer, "confidence": 0.95,
                            "quotes": [{"doc_id": "d", "quote": doc}]});
            let vb = json!({"class": "already-answered", "answer": format!("people:{}", rev.join("+")), "confidence": 0.9,
                            "quotes": [{"doc_id": "d", "quote": doc}]});
            let (oc, got, _) = judge_pair(&item, Some(&va), Some(&vb), &on(), &load, &exists);
            assert_eq!(
                oc,
                Outcome::Prefilled,
                "variant {v}: a people answer is pre-filled only"
            );
            assert_eq!(got.as_deref(), Some(answer.as_str()));
            let pf = json!({"fingerprint": "fp", "answer": answer, "label": label, "why": "both judges agree",
                            "quotes": [{"doc_id": "d", "quote": doc}], "confidence": 0.9});
            let mut q = Map::new();
            q.insert("text".into(), json!("Group."));
            q.insert("choices".into(), json!([label.clone(), "Skip"]));
            let (mut keys, mut entry) = (
                Map::new(),
                json!({"choices": [{"label": label, "answer": answer}]}),
            );
            apply_prefill(&mut q, &mut keys, &mut entry, &pf, "fp");
            assert_eq!(keys["a"], json!(label));
            // ---- apply: key `a` of the pack, through the pack's own interpreter and decide
            store.ensure_commitments().unwrap();
            store
                .execute(
                    "INSERT INTO commitments (rec_id, kind, text, owner_surface, owner_entity_id, status, source_doc, observed_at, quote, \
                     extractor_ver) VALUES (?, 'action', 'reseal the gate', ?, NULL, 'open', 'd', '2030-01-01', ?, 'x')",
                    &[json!(format!("r{v}")), json!(surf), json!(doc)],
                )
                .unwrap();
            let pentry = json!({"members": [surf], "head": surf, "choices": {label.clone(): answer}});
            let d =
                tks_triage::bulk::interpret_pack_answer(&store, &pentry, Some(&json!(label)), None).unwrap();
            assert_eq!(d["action"], "people");
            let res = tks_triage::decide(
                &store,
                std::slice::from_ref(&surf),
                &d,
                &DecideOpts {
                    source: "apply-pack",
                    log_dir: Some(tmp.path()),
                    ..DecideOpts::default()
                },
            )
            .unwrap_or_else(|e| panic!("variant {v} `{surf}`: {e:?}"));
            assert_eq!(res["owners"], 0, "no single owner is bound: {res}");
            for id in &ids {
                assert!(
                    !store
                        .query(
                            "SELECT 1 FROM entity_aliases WHERE entity_id=? AND alias=?",
                            &[json!(id), json!(surf)]
                        )
                        .unwrap()
                        .is_empty(),
                    "`{surf}` is an alias of {id}"
                );
            }
            assert_eq!(
                store.resolve_entity(&surf).unwrap(),
                None,
                "`{surf}` resolves to none of them"
            );
            let c = store
                .query(
                    "SELECT status, kind, entity_id FROM clarifications WHERE surface=?",
                    &[json!(surf)],
                )
                .unwrap();
            assert_eq!(c[0]["status"], "people");
            assert_eq!(c[0]["kind"], json!(ids.join("+")));
            let own = store
                .query(
                    "SELECT owner_entity_id FROM commitments WHERE rec_id=?",
                    &[json!(format!("r{v}"))],
                )
                .unwrap();
            assert!(
                own[0]["owner_entity_id"].is_null(),
                "the owner text keeps no single entity"
            );
            // the mention and the owner text name each person, and no one else
            let prov = tks_engine::read::Provenance::default();
            let rt = tks_engine::read::Retriever::new(&store, None, &prov).unwrap();
            for (pid, _, _) in PEOPLE {
                let mf = tks_history::mention::MentionForms::new(&rt, pid);
                let want = ids.iter().any(|x| x == pid);
                assert_eq!(mf.names(Some(&surf)), want, "{pid} named by `{surf}`");
                assert_eq!(
                    mf.mentioned(&[Some(&doc)]),
                    want,
                    "{pid} mentioned in the document of `{surf}`"
                );
            }
            drop(rt);
            // ---- rebuild: the registry log replays the same aliases and answer
            let tmp2 = tempfile::tempdir().unwrap();
            std::fs::copy(
                tmp.path().join("registry_log.jsonl"),
                tmp2.path().join("registry_log.jsonl"),
            )
            .unwrap();
            let s2 = store_in(tmp2.path(), (v % 3) * 4);
            for id in &ids {
                assert!(
                    !s2.query(
                        "SELECT 1 FROM entity_aliases WHERE entity_id=? AND alias=?",
                        &[json!(id), json!(surf)]
                    )
                    .unwrap()
                    .is_empty(),
                    "rebuilt: `{surf}` is an alias of {id}"
                );
            }
            let c2 = s2
                .query(
                    "SELECT status, kind FROM clarifications WHERE surface=?",
                    &[json!(surf)],
                )
                .unwrap();
            assert_eq!(
                (&c2[0]["status"], &c2[0]["kind"]),
                (&json!("people"), &json!(ids.join("+")))
            );
            assert_eq!(s2.resolve_entity(&surf).unwrap(), None);
            // ---- undo: every alias and the answer go
            let aid = res["audit_id"].as_str().unwrap();
            tks_triage::undo_audit(&store, aid, Some(tmp.path())).unwrap();
            assert!(
                store
                    .query("SELECT 1 FROM entity_aliases WHERE alias=?", &[json!(surf)])
                    .unwrap()
                    .is_empty()
            );
            let c3 = store
                .query(
                    "SELECT status FROM clarifications WHERE surface=?",
                    &[json!(surf)],
                )
                .unwrap();
            assert!(c3.is_empty() || c3[0]["status"] != "people", "{c3:?}");
            let tmp3 = tempfile::tempdir().unwrap();
            std::fs::copy(
                tmp.path().join("registry_log.jsonl"),
                tmp3.path().join("registry_log.jsonl"),
            )
            .unwrap();
            let s3 = store_in(tmp3.path(), 0);
            assert!(
                s3.query("SELECT 1 FROM entity_aliases WHERE alias=?", &[json!(surf)])
                    .unwrap()
                    .is_empty(),
                "rebuilt after the undo: no alias"
            );
        }
    }
    assert_eq!(v, 12);

    // ---- near misses: no people choice
    let tmp = tempfile::tempdir().unwrap();
    let store = store_in(tmp.path(), 2);
    for s in [
        "Ilse / Wendeline Arrocha", // one part unresolved
        "Teodor and Quillmoss",     // a part that is a Service
        "Bramble & Otto",           // a Service alias
        "Marisol / Marisol Ekwasi", // the same person twice
        "Varrow, Ilse",             // one person, Last, First, no separator
        "Saskia Varnell",           // one person
        "Brandon Okanu",            // `and` inside a word
        "Otto / ",                  // an empty part
    ] {
        assert!(
            people_choice(&store, s, &[s.to_string()]).unwrap().is_none(),
            "no people choice for `{s}`"
        );
    }
    // a member offers it when the head does not
    let got = people_choice(&store, "TA leads", &["TA leads".into(), "Ilse & Otto".into()]).unwrap();
    assert_eq!(got.map(|(_, a)| a).as_deref(), Some("people:ilvarr+olindh"));
    // ---- refusals of decide
    let bad = [
        json!({"action": "people", "entity_ids": ["ilvarr", "quillmoss"]}),
        json!({"action": "people", "entity_ids": ["ilvarr"]}),
        json!({"action": "people", "entity_ids": ["ilvarr", "ilvarr"]}),
        json!({"action": "people", "entity_ids": ["ilvarr", "nobody-x"]}),
    ];
    for d in &bad {
        assert!(
            tks_triage::decide(
                &store,
                &["Ilse and Teodor".into()],
                d,
                &DecideOpts {
                    log_dir: Some(tmp.path()),
                    ..DecideOpts::default()
                }
            )
            .is_err(),
            "{d}"
        );
    }
    // a form already bound to another person is a conflict
    let d = json!({"action": "people", "entity_ids": ["tquent", "mekwas"]});
    assert!(
        tks_triage::decide(
            &store,
            &["Ilse".into()],
            &d,
            &DecideOpts {
                log_dir: Some(tmp.path()),
                ..DecideOpts::default()
            }
        )
        .is_err()
    );
    // the text forms
    assert_eq!(
        tks_triage::text::parse_answer("people:ilvarr+tquent")
            .unwrap()
            .unwrap(),
        json!({"action": "people", "entity_ids": ["ilvarr", "tquent"]})
    );
    assert!(tks_triage::text::parse_answer("people:ilvarr").is_err());
    assert!(tks_triage::text::parse_answer("people:ilvarr+").is_err());
    assert_eq!(
        tks_triage::text::answer_text(&json!({"action": "people", "entity_ids": ["a", "b", "c"]})).unwrap(),
        "people:a+b+c"
    );
}
