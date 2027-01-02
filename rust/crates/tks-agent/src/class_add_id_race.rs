//! D48, class `class_concurrent_adds_of_one_kind_and_date_get_distinct_ids`: `add` reads the first free `<prefix>-<date>-NN` with
//! `documents.get` and then puts the document under it, so another `add` of the same kind and date that stores its document in
//! between took that id. The put refuses it (the id holds another external key, checked under the write lock of its unit) and the
//! add failed: the document was not stored. Now the add takes the next free number and puts again.
//!
//! The test runs the race deterministically: an API wrapper runs 1-3 rival adds just before the victim's first `documents.put`,
//! after the victim chose its id. Variants: every add kind, dates 2029-2031, 0-2 documents of that kind and date stored before,
//! 1-3 rivals. Near misses: rivals of another kind or another date (no collision: the victim keeps its first choice), and a
//! victim that re-adds a key stored already (the conflict names the key's own document, which gets the revision; no new id).
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)] // class tests: a test fails by panicking

use std::sync::{Arc, Mutex};

use serde_json::{Value, json};
use tks_sdk::{Api, TksError};

use crate::add::{AddArgs, KINDS, add};
use crate::client::L1;

type Hook = Box<dyn FnOnce() + Send>;
/// (kind, date, key, the add's answer or its error) of each rival
type Rivals = Arc<Mutex<Vec<(String, String, String, Result<Value, String>)>>>;

/// Runs `hook` once, just before the first `documents.put` that passes through.
struct BeforeFirstPut {
    inner: Arc<tks_sdk::Tks>,
    hook: Mutex<Option<Hook>>,
}

impl Api for BeforeFirstPut {
    fn call(&self, operation: &str, request: &Value) -> Result<Value, TksError> {
        if operation == "documents.put" {
            let hook = self.hook.lock().unwrap().take();
            if let Some(f) = hook {
                f();
            }
        }
        self.inner.call(operation, request)
    }
}

fn args(kind: &str, date: &str, key: &str, text: &str) -> AddArgs {
    AddArgs {
        source: "-".into(),
        stdin_text: Some(text.into()),
        kind: Some(kind.into()),
        date: Some(date.into()),
        external_key: Some(key.into()),
        ..Default::default()
    }
}

fn prefix(kind: &str) -> &'static str {
    KINDS.iter().find(|k| k.0 == kind).unwrap().1
}

struct Case {
    kind: &'static str,
    date: &'static str,
    /// documents of the victim's kind and date stored before the race
    before: usize,
    /// the rivals' (kind, date)
    rivals: Vec<(&'static str, &'static str)>,
    /// the victim re-adds the key of the first stored document (with new text)
    readd: bool,
}

const NAMES: [&str; 6] = [
    "Ilsa Brenwick",
    "Tomas Orrery",
    "Kaveh Lindqvist",
    "Perrin Sallow",
    "Odile Marchetti",
    "Yusuf Tarrant",
];

fn text(n: usize, what: &str) -> String {
    let who = NAMES[n % NAMES.len()];
    format!(
        "{who} sends the Veldt {what} notes by 2030-0{}-1{}.\n",
        n % 9 + 1,
        n % 10
    )
}

#[allow(clippy::too_many_lines)]
fn run(n: usize, c: &Case) {
    let tmp = tempfile::tempdir().unwrap();
    let tks = Arc::new(
        tks_sdk::Tks::create(
            tmp.path().join("ws"),
            &tks_sdk::CreateOptions::default(),
            &tks_sdk::OpenOptions::default(),
        )
        .unwrap(),
    );
    let plain = L1::new(Box::new(Arc::clone(&tks)), "inprocess");
    // (key, doc id, text) of every document stored
    let mut stored: Vec<(String, String, String)> = Vec::new();
    for b in 0..c.before {
        let (key, t) = (format!("d48-{n}-before-{b}"), text(n + b, "intake"));
        let r = add(&plain, &args(c.kind, c.date, &key, &t)).unwrap();
        stored.push((key, r["doc_id"].as_str().unwrap().to_string(), t));
    }
    let results: Rivals = Arc::new(Mutex::new(Vec::new()));
    let hook: Hook = {
        let (tks, results) = (Arc::clone(&tks), Arc::clone(&results));
        let rivals: Vec<(String, String, String, String)> = c
            .rivals
            .iter()
            .enumerate()
            .map(|(i, (k, d))| {
                (
                    (*k).to_string(),
                    (*d).to_string(),
                    format!("d48-{n}-rival-{i}"),
                    text(n + 10 + i, "rival"),
                )
            })
            .collect();
        Box::new(move || {
            let l1 = L1::new(Box::new(tks), "inprocess");
            for (k, d, key, t) in rivals {
                let r = add(&l1, &args(&k, &d, &key, &t)).map_err(|e| format!("{e:?}"));
                results
                    .lock()
                    .unwrap()
                    .push((k, d, key, r.map(|v| json!({"doc_id": v["doc_id"], "t": t}))));
            }
        })
    };
    let victim = L1::new(
        Box::new(BeforeFirstPut {
            inner: Arc::clone(&tks),
            hook: Mutex::new(Some(hook)),
        }),
        "inprocess",
    );
    let (vkey, vtext) = if c.readd {
        (stored[0].0.clone(), text(n + 40, "revised"))
    } else {
        (format!("d48-{n}-victim"), text(n + 40, "victim"))
    };
    let vr = add(&victim, &args(c.kind, c.date, &vkey, &vtext))
        .unwrap_or_else(|e| panic!("case {n}: the victim's add failed (the document is not stored): {e:?}"));
    let vid = vr["doc_id"].as_str().unwrap().to_string();
    let base = format!("{}-{}", prefix(c.kind), c.date.replace('-', ""));
    let rivals = results.lock().unwrap().clone();
    assert_eq!(rivals.len(), c.rivals.len(), "case {n}: every rival ran");
    let colliding = c.rivals.iter().filter(|r| **r == (c.kind, c.date)).count();
    for (k, d, key, r) in rivals {
        let v = r.unwrap_or_else(|e| panic!("case {n}: rival {key} failed: {e}"));
        let id = v["doc_id"].as_str().unwrap().to_string();
        assert!(
            id.starts_with(&format!("{}-{}-", prefix(&k), d.replace('-', ""))),
            "case {n}: rival {key} stored as {id}"
        );
        stored.push((key, id, v["t"].as_str().unwrap().to_string()));
    }
    if c.readd {
        // the key's own document gets the revision; no new id
        assert_eq!(vid, stored[0].1, "case {n}: a re-add revises the key's document");
        assert_eq!(vr["revision"], json!(2), "case {n}: {vr}");
        stored[0].2.clone_from(&vtext);
    } else {
        assert!(vr["created"].as_bool().unwrap(), "case {n}: {vr}");
        // the victim chose `before + 1` first; each colliding rival took one number before it
        assert_eq!(
            vid,
            format!("{base}-{:02}", c.before + colliding + 1),
            "case {n}: victim id (before {}, colliding rivals {colliding})",
            c.before
        );
        stored.push((vkey, vid, vtext));
    }
    // every id distinct, every document stored under its own key with its own text
    let mut ids: Vec<&str> = stored.iter().map(|s| s.1.as_str()).collect();
    ids.sort_unstable();
    let len = ids.len();
    ids.dedup();
    assert_eq!(ids.len(), len, "case {n}: ids not distinct: {stored:?}");
    for (key, id, t) in &stored {
        let got = plain
            .call("documents.get", &json!({"doc_id": id, "include_text": true}))
            .unwrap();
        assert_eq!(
            got.pointer("/document/external_key"),
            Some(&json!(key)),
            "case {n}: {id}: {got}"
        );
        assert_eq!(
            got["text"].as_str().map(str::trim),
            Some(t.trim()),
            "case {n}: {id}"
        );
    }
    let listed = plain.call("documents.list", &json!({"limit": 200})).unwrap();
    let count = listed.get("items").and_then(Value::as_array).map_or(0, Vec::len);
    assert_eq!(count, stored.len(), "case {n}: documents listed: {listed}");
}

#[test]
fn class_concurrent_adds_of_one_kind_and_date_get_distinct_ids() {
    let cases = [
        // colliding rivals
        Case {
            kind: "mail",
            date: "2029-04-12",
            before: 0,
            rivals: vec![("mail", "2029-04-12")],
            readd: false,
        },
        Case {
            kind: "ticket",
            date: "2030-11-03",
            before: 1,
            rivals: vec![("ticket", "2030-11-03"); 2],
            readd: false,
        },
        Case {
            kind: "meeting",
            date: "2031-02-28",
            before: 2,
            rivals: vec![("meeting", "2031-02-28"); 3],
            readd: false,
        },
        Case {
            kind: "design",
            date: "2030-06-30",
            before: 0,
            rivals: vec![("design", "2030-06-30"); 2],
            readd: false,
        },
        Case {
            kind: "note",
            date: "2029-12-31",
            before: 1,
            rivals: vec![("note", "2029-12-31")],
            readd: false,
        },
        Case {
            kind: "slack",
            date: "2031-07-09",
            before: 0,
            rivals: vec![("slack", "2031-07-09"); 3],
            readd: false,
        },
        Case {
            kind: "transcript",
            date: "2030-01-15",
            before: 2,
            rivals: vec![("transcript", "2030-01-15")],
            readd: false,
        },
        // mixed: one colliding rival among others
        Case {
            kind: "mail",
            date: "2030-05-20",
            before: 1,
            rivals: vec![
                ("ticket", "2030-05-20"),
                ("mail", "2030-05-20"),
                ("mail", "2030-05-21"),
            ],
            readd: false,
        },
        // near misses: no collision
        Case {
            kind: "ticket",
            date: "2029-08-08",
            before: 0,
            rivals: vec![("mail", "2029-08-08")],
            readd: false,
        },
        Case {
            kind: "note",
            date: "2031-03-03",
            before: 1,
            rivals: vec![("note", "2031-03-04"), ("design", "2031-03-03")],
            readd: false,
        },
        // near misses: a re-add of a stored key revises its document, while rivals take new numbers
        Case {
            kind: "meeting",
            date: "2030-09-17",
            before: 1,
            rivals: vec![("meeting", "2030-09-17")],
            readd: true,
        },
        Case {
            kind: "slack",
            date: "2029-02-01",
            before: 2,
            rivals: vec![("slack", "2029-02-01"); 2],
            readd: true,
        },
    ];
    for (n, c) in cases.iter().enumerate() {
        run(n, c);
    }
}
