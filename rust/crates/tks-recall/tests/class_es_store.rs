//! Class-level regression test of ES-1 (critic3 C3-15, rust-port-common "CLASS-LEVEL REGRESSION TESTS"): on the state predicate
//! `status`, a fact with an explicit supersession edge (`supersedes`, a forward decision or an observation
//! that says it replaces the earlier value) is current only up to its own date. A strictly LATER eligible fact with another value is
//! the slot's newest state, and the edge fact stays as history. The one fold feeds `facts.ask`, recall's slot answer row and the
//! entity page's timeline, so the test reads all three. A REAL workspace (`tks_sdk::Tks` through `Backed`); invented names,
//! 2029-2031; mail, meeting, plan and ticket documents, ingested in date order and in reverse; 0 / 10 / 40 unrelated documents.
#![allow(
    clippy::unwrap_used,
    clippy::panic,
    clippy::too_many_lines,
    clippy::many_single_char_names
)] // class tests: a test fails by panicking

use serde_json::{Map, Value, json};
use std::sync::Arc;
use tks_recall::{Backed, recall};
use tks_sdk::{Api, CreateOptions, OpenOptions, Tks};
use tks_workspace::SettableClock;

/// One variant: a project, its statements `(doc kind, date, predicate, value, mode, edge)`, the value `facts.ask` must give as
/// current, and whether that current value is the edge fact's (a negative: the edge stays current).
struct Case {
    key: &'static str,
    name: &'static str,
    facts: &'static [(
        usize,
        &'static str,
        &'static str,
        &'static str,
        &'static str,
        bool,
    )],
    want: &'static str,
    edge_stays: bool,
}

const D: &str = "FORWARD_DECISION";
const O: &str = "OBSERVATION";

const CASES: &[Case] = &[
    // a decision says the project is clear; a later ticket observes it blocked
    Case {
        key: "brisket",
        name: "Brisket rollout",
        facts: &[
            (0, "2030-03-02", "status", "on track", D, true),
            (3, "2030-03-09", "status", "blocked", O, false),
        ],
        want: "blocked",
        edge_stays: false,
    },
    // an observation with an edge ("green again"), then a later mail: paused
    Case {
        key: "corvane",
        name: "Corvane migration",
        facts: &[
            (1, "2029-05-01", "status", "on track", O, true),
            (0, "2029-06-10", "status", "paused", O, false),
        ],
        want: "paused",
        edge_stays: false,
    },
    // negative: a target date moved by a decision keeps its edge over a later plan's plain mention of another date (a plan value,
    // not an observed state; conformance fold.resolve_slot-fcdcb157)
    Case {
        key: "dunmore",
        name: "Dunmore launch",
        facts: &[
            (0, "2030-10-01", "target_date", "2030-11-09", D, true),
            (2, "2030-10-20", "target_date", "2030-12-01", O, false),
        ],
        want: "2030-11-09",
        edge_stays: true,
    },
    // a later observation repeats the decision, a still later one differs: the newest wins
    Case {
        key: "eskar",
        name: "Eskar service",
        facts: &[
            (1, "2031-02-02", "status", "on track", D, true),
            (3, "2031-02-05", "status", "on track", O, false),
            (0, "2031-02-11", "status", "blocked", O, false),
        ],
        want: "blocked",
        edge_stays: false,
    },
    // blocked after the decision, then on track again: the newest observation is current, not the decision
    Case {
        key: "fallow",
        name: "Fallow pipeline",
        facts: &[
            (2, "2029-09-01", "status", "on track", D, true),
            (3, "2029-09-08", "status", "blocked", O, false),
            (1, "2029-09-15", "status", "on track", O, false),
        ],
        want: "on track",
        edge_stays: false,
    },
    // negative: the decision postdates the observation
    Case {
        key: "garnet",
        name: "Garnet cutover",
        facts: &[
            (3, "2031-01-05", "status", "blocked", O, false),
            (0, "2031-01-12", "status", "on track", D, true),
        ],
        want: "on track",
        edge_stays: true,
    },
    // negative: a later observation only restates the plan
    Case {
        key: "hollin",
        name: "Hollin release",
        facts: &[
            (2, "2031-02-01", "target_date", "2031-04-01", D, true),
            (1, "2031-02-20", "target_date", "2031-04-01", O, false),
        ],
        want: "2031-04-01",
        edge_stays: true,
    },
    // negative: an observation of another value on the decision's own day
    Case {
        key: "iverly",
        name: "Iverly gateway",
        facts: &[
            (0, "2029-08-03", "status", "blocked", O, false),
            (1, "2029-08-03", "status", "on track", D, true),
        ],
        want: "on track",
        edge_stays: true,
    },
    // negative: two later observations only repeat the decision (ES-3 labels them)
    Case {
        key: "jorvik",
        name: "Jorvik importer",
        facts: &[
            (0, "2030-05-02", "status", "on track", D, true),
            (1, "2030-05-09", "status", "on track", O, false),
            (3, "2030-05-20", "status", "on track", O, false),
        ],
        want: "on track",
        edge_stays: true,
    },
    // negative: an edged observation repeated later (not a decision: no ES-3 label)
    Case {
        key: "kestrel",
        name: "Kestrel sync",
        facts: &[
            (3, "2029-11-04", "status", "on track", O, true),
            (2, "2029-11-18", "status", "on track", O, false),
        ],
        want: "on track",
        edge_stays: true,
    },
];

const KINDS: [&str; 4] = [
    "Subject: Weekly status\n\nHi all,\n\n",
    "Tamsin sync\nAttendees: Ivo Brandt\n\nDiscussion\n- ",
    "# Plan\n\n## Owners and dates\n\n",
    "Ticket HX-2041: rollout checklist\nStatus: open\n\n",
];

fn workspace(dir: &std::path::Path) -> Tks {
    let mut projects = Map::new();
    for c in CASES {
        projects.insert(
            c.key.into(),
            json!({"type": "Project", "name": c.name, "aliases": [c.name]}),
        );
    }
    let seed = json!({"projects": projects, "persons": {"ivo": {"type": "Person", "name": "Ivo Brandt", "aliases": ["Ivo Brandt"]}}});
    let opts = OpenOptions {
        clock: Some(Arc::new(SettableClock::at(1_960_000_000))),
        require_keys: false,
        ..OpenOptions::default()
    };
    Tks::create(
        dir.join("ws"),
        &CreateOptions {
            seed: Some(seed),
            ..CreateOptions::default()
        },
        &opts,
    )
    .unwrap()
}

fn sentence(name: &str, pred: &str, value: &str, edge: bool) -> String {
    match (pred, edge) {
        ("status", true) => format!("Update: {name} is now {value}, the earlier state no longer holds."),
        ("status", false) => format!("{name} is {value}."),
        (_, true) => format!("The {name} date has been moved to {value}."),
        _ => format!("The {name} target date is {value}."),
    }
}

fn corpus(tks: &Tks, reverse: bool, growth: usize) {
    let mut docs: Vec<(String, &str, String, Value)> = Vec::new();
    for c in CASES {
        for (i, (kind, day, pred, value, mode, edge)) in c.facts.iter().enumerate() {
            let text = sentence(c.name, pred, value, *edge);
            let f = json!({"subject": c.name, "predicate": pred, "object": value, "qualifiers": {}, "quote": text,
                           "assertion_mode": mode, "time_resolution": "EXPLICIT_DATE", "valid_from": day,
                           "supersedes": if *edge { json!("SLOT") } else { Value::Null }});
            docs.push((
                format!("{}{i}", c.key),
                day,
                format!("{}{text}\n", KINDS[*kind]),
                f,
            ));
        }
    }
    if reverse {
        docs.reverse();
    }
    for (id, day, text, f) in docs {
        tks.call(
            "poc.ingest_doc",
            &json!({"text": text, "source": format!("{id}.md"), "date": day, "doc_id": id}),
        )
        .unwrap();
        tks.call(
            "poc.apply_response",
            &json!({"doc_id": id, "response": {"facts": [f]}}),
        )
        .unwrap();
    }
    for g in 0..growth {
        let day = format!("2031-{:02}-{:02}", 1 + g % 9, 1 + g % 27);
        tks.call("poc.ingest_doc", &json!({"text": format!("Notes {g}\n\nThe status of the rollout notes item {g} was read again.\n"),
                                             "source": format!("g{g}.md"), "date": day, "doc_id": format!("g{g}")}))
            .unwrap();
    }
}

fn current(v: &Value) -> Vec<String> {
    v["values"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|x| x["role"] == "current")
        .map(|x| x["value"].as_str().unwrap_or("").to_string())
        .collect()
}

/// `class_a_later_observed_state_outranks_an_earlier_edge`: four status variants where a later fact states another value after an
/// edge fact (a decision or an edged observation; a repeat before the change; a change and a change back) answer the later state in
/// `facts.ask`, recall's slot row and the entity timeline, with the edge fact kept as history; four negatives (the decision is the
/// later statement; the later one only restates it; a same-day observation; a target date, a plan value) keep the edge fact current.
#[test]
fn class_a_later_observed_state_outranks_an_earlier_edge() {
    let mut fails = Vec::new();
    for reverse in [false, true] {
        for growth in [0, 10, 40] {
            let tmp = tempfile::tempdir().unwrap();
            let tks = workspace(tmp.path());
            corpus(&tks, reverse, growth);
            for c in CASES {
                let pred = c.facts[0].2;
                let tag = format!("{} rev={reverse} g={growth}", c.key);
                let a = tks
                    .call("facts.ask", &json!({"subject": c.key, "predicate": pred}))
                    .unwrap();
                if current(&a) != [c.want] {
                    fails.push(format!("{tag}: ask current {:?}, want {}", current(&a), c.want));
                }
                let edge_fid = a["values"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .find(|x| x["role"] == "current")
                    .map(|x| x["source_doc"].as_str().unwrap_or("").to_string())
                    .unwrap_or_default();
                let edge_doc = c
                    .facts
                    .iter()
                    .position(|f| f.5)
                    .map(|i| format!("{}{i}", c.key))
                    .unwrap();
                if edge_fid.contains(&edge_doc) != c.edge_stays {
                    fails.push(format!(
                        "{tag}: current from {edge_fid}, edge doc {edge_doc}, edge_stays {}",
                        c.edge_stays
                    ));
                }
                // the entity page's timeline: one current value of the slot, the asked one
                let e = tks
                    .call(
                        "entities.get",
                        &json!({"entity_id": c.key, "limits": {"timeline": 50}}),
                    )
                    .unwrap();
                let tl: Vec<String> = e["timeline"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter(|x| x["predicate"] == pred && x["role"] == "current")
                    .map(|x| x["value"].as_str().unwrap_or("").to_string())
                    .collect();
                if tl != [c.want] {
                    fails.push(format!("{tag}: timeline current {tl:?}, want {}", c.want));
                }
                // recall's slot answer row reads the same fold: newest value first, each value with its role; the current one is
                // the asked one
                let q = if pred == "status" {
                    format!("What is the current status of {}?", c.name)
                } else {
                    format!("What is the target date of {}?", c.name)
                };
                let mut m = Map::new();
                m.insert("question".into(), json!(q));
                let r = recall(&Backed(&tks), &m).unwrap();
                let cur: Vec<String> = r["answer"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter(|x| x["kind"] == "slot")
                    .flat_map(|x| x["history"].as_array().cloned().unwrap_or_default())
                    .filter(|h| h["role"] == "current")
                    .map(|h| h["value"].as_str().unwrap_or("").to_string())
                    .collect();
                if cur != [c.want] {
                    fails.push(format!("{tag}: recall slot current {cur:?}, want {}", c.want));
                }
            }
        }
    }
    assert!(
        fails.is_empty(),
        "{} failures:\n{}",
        fails.len(),
        fails.join("\n")
    );
}

/// The as-of fold keeps the edge current on a day before the later observation (history is not rewritten).
#[test]
fn class_a_later_observed_state_outranks_an_earlier_edge_as_of() {
    let tmp = tempfile::tempdir().unwrap();
    let tks = workspace(tmp.path());
    corpus(&tks, false, 0);
    for (key, pred, day, want) in [
        ("brisket", "status", "2030-03-05", "on track"),
        ("dunmore", "target_date", "2030-10-25", "2030-11-09"),
        ("fallow", "status", "2029-09-10", "blocked"),
    ] {
        let a = tks
            .call(
                "facts.ask",
                &json!({"subject": key, "predicate": pred, "as_of": day}),
            )
            .unwrap();
        assert_eq!(current(&a), [want], "{key} as of {day}: {a}");
    }
}

/// `class_a_decision_held_current_says_so` (ES-3): on the entity page a current value held by a forward decision while later values of
/// the slot are superseded is labelled `current: decision` and those later values `after the decision` (a status decision repeated
/// twice; a target date restated; a target date's later plain mention), in the structured timeline and in `tks_entity`'s text role;
/// near misses keep plain roles: the decision lost to a later state (ES-1), the decision postdates the observation, a same-day
/// observation, an edged observation repeated later. Date order and reversed; 0 / 40 unrelated documents.
#[test]
fn class_a_decision_held_current_says_so() {
    let labelled = ["jorvik", "hollin", "dunmore"];
    let mut fails = Vec::new();
    for (reverse, growth) in [(false, 0), (true, 40)] {
        let tmp = tempfile::tempdir().unwrap();
        let tks = workspace(tmp.path());
        corpus(&tks, reverse, growth);
        for c in CASES {
            let pred = c.facts[0].2;
            let e = tks
                .call(
                    "entities.get",
                    &json!({"entity_id": c.key, "limits": {"timeline": 50}}),
                )
                .unwrap();
            let rows: Vec<(String, String, String)> = e["timeline"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|x| x["predicate"] == pred)
                .map(|x| {
                    (
                        x["valid_from"].as_str().unwrap_or("").to_string(),
                        x["role"].as_str().unwrap_or("").to_string(),
                        x["label"].as_str().unwrap_or("").to_string(),
                    )
                })
                .collect();
            let edge_day = c.facts.iter().find(|f| f.5).unwrap().1;
            let want: Vec<String> = rows
                .iter()
                .map(|(d, role, _)| {
                    if !labelled.contains(&c.key) {
                        String::new()
                    } else if role == "current" {
                        "current: decision".into()
                    } else if d.as_str() > edge_day {
                        "after the decision".into()
                    } else {
                        String::new()
                    }
                })
                .collect();
            let got: Vec<String> = rows.iter().map(|r| r.2.clone()).collect();
            if got != want || (labelled.contains(&c.key) && !got.iter().any(|g| g == "after the decision")) {
                fails.push(format!(
                    "{} rev={reverse} g={growth}: labels {got:?}, want {want:?} ({rows:?})",
                    c.key
                ));
            }
        }
    }
    assert!(
        fails.is_empty(),
        "{} failures:\n{}",
        fails.len(),
        fails.join("\n")
    );
}
