//! Class-level regression test of recall-r6 R6-1 (rust-port-common "CLASS-LEVEL REGRESSION TESTS"): the newest matching document's
//! best row was moved up to place 4 (RC-18), but the page then hid it because an older open row showed it as its `later` ("[closed by
//! ...]"), so the newest document had no group of its own, or one far down the page. A fake read side ranked like the store (more
//! question words first, then the store's order): invented names, years 2029-2031, mail / ticket / meeting / design / chat documents,
//! both store orders, growth.
#![allow(
    clippy::unwrap_used,
    clippy::panic,
    clippy::cast_possible_truncation,
    clippy::too_many_lines,
    clippy::format_collect,
    clippy::needless_pass_by_value
)] // a test fails by panicking; generated rows
use super::*;

struct Store {
    rows: Vec<Value>,
}

impl Api for Store {
    fn call(&self, op: &str, req: &Value) -> Result<Value, TksError> {
        if op != "facts.search" {
            return Ok(json!({"rows": [], "values": [], "matches": []}));
        }
        let words: Vec<String> = toks(s(req, "text")).iter().map(|w| stem(w)).collect();
        let all = s(req, "match") == "all";
        let doc = req
            .get("doc")
            .and_then(Value::as_array)
            .and_then(|a| a.first())
            .and_then(Value::as_str);
        let mut hits: Vec<(usize, &Value)> = self
            .rows
            .iter()
            .map(|r| {
                let rw = row_stems(r);
                (words.iter().filter(|w| rw.contains(*w)).count(), r)
            })
            .filter(|(hit, r)| {
                (if all { *hit == words.len() } else { *hit > 0 }) && doc.is_none_or(|d| d == s(r, "doc_id"))
            })
            .collect();
        hits.sort_by_key(|h| std::cmp::Reverse(h.0));
        let n = hits.len();
        let lim = req.get("limit").and_then(Value::as_u64).unwrap_or(10) as usize;
        Ok(
            json!({"total": n, "rows": hits.into_iter().take(lim).map(|(_, r)| r.clone()).collect::<Vec<_>>()}),
        )
    }
}

fn row(id: &str, doc: &str, date: &str, kind: &str, text: &str, status: &str, rk: &str) -> Value {
    json!({"kind": "commitment", "id": id, "doc_id": doc, "doc_date": date, "doc_title": format!("{kind} {doc}"),
           "text": text, "status": status, "record_kind": rk, "flags": []})
}

/// Words of its own for row `id`, so that no two generated rows are near-duplicates.
fn own(id: &str) -> String {
    (0..3).map(|j| format!(" y{id}v{j}")).collect()
}

/// The groups of a page, in order.
fn groups(p: &Value) -> Vec<String> {
    p["groups"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|g| g["doc_id"].as_str().unwrap_or("").to_string())
        .collect()
}

/// Is `doc` one of the first four groups of the page?
fn in_top4(p: &Value, doc: &str) -> bool {
    groups(p).iter().take(4).any(|d| d == doc)
}

const SUBJECTS: [&str; 6] = [
    "Brannock gamma promotion",
    "Quillon ledger export",
    "Marrow canary rollout",
    "Tessel quota increase",
    "Ormond billing cutover",
    "Vashti replica failover",
];
const KINDS: [&str; 5] = ["mail", "ticket", "meeting", "design", "chat"];

/// A topic: older documents whose rows hold every question word (`filler` of them, three rows each), an older open row on the topic
/// (`host`, a blocker) and the newest document, whose best row reports the blocker cleared, so the page shows it as the host's
/// `later`; the newest document has `extra` weaker rows besides. `newest_date` dates the newest document.
fn topic(v: usize, filler: usize, extra: usize, newest_date: &str) -> (String, Vec<Value>) {
    let subj = SUBJECTS[v % SUBJECTS.len()];
    let kind = |k: usize| KINDS[(v + k) % KINDS.len()];
    let mut rows = Vec::new();
    for d in 0..filler {
        for j in 0..3 {
            let id = format!("f{d}{j}");
            rows.push(row(
                &id,
                &format!("old{d}"),
                &format!("2030-0{}-0{}", 1 + d % 8, 1 + j),
                kind(d),
                &format!("{subj} still blocked, note {d}.{j}{}", own(&id)),
                "open",
                "action",
            ));
        }
    }
    rows.push(row(
        "host",
        "hostdoc",
        "2030-10-14",
        kind(7),
        &format!("The {subj} is held by the standing approval gate for revision sixty"),
        "blocked",
        "blocker",
    ));
    rows.push(row(
        "news",
        "newest",
        newest_date,
        kind(8),
        &format!("The standing approval gate for revision sixty cleared and the {subj} went through"),
        "done",
        "event",
    ));
    for e in 0..extra {
        let id = format!("x{e}");
        rows.push(row(
            &id,
            "newest",
            newest_date,
            kind(9),
            &format!("{} rota posted{}", subj.split(' ').next().unwrap(), own(&id)),
            "done",
            "event",
        ));
    }
    (format!("Is the {subj} still blocked?"), rows)
}

fn growth(n: usize) -> Vec<Value> {
    (0..n)
        .map(|i| {
            let id = format!("u{i}");
            row(
                &id,
                &format!("unrelated{i}"),
                "2031-02-11",
                "mail",
                &format!("Pellucid lunch roster week {i} posted{}", own(&id)),
                "done",
                "event",
            )
        })
        .collect()
}

/// R6-1 `class_the_newest_matching_document_has_one_of_the_first_four_groups`: the newest matching document's best row is another
/// row's `later` (a blocker it reports cleared), and the newest document is still one of the first four groups, with that row shown
/// in its own group as well as under the blocker; six subjects in five document kinds, 2 to 6 older documents, 0 to 2 weaker rows of
/// the newest document, both store orders, 0 and 30 unrelated documents. Near-misses: a newer document that matches only weakly is not
/// moved up; of two documents on the same newest date the better ranked one is; a back-dated restatement stored last is not the newest.
#[test]
fn class_the_newest_matching_document_has_one_of_the_first_four_groups() {
    for v in 0..6 {
        for filler in [2usize, 4, 6] {
            for extra in [0usize, 1, 2] {
                for rev in [false, true] {
                    for grow in [0usize, 30] {
                        let (q, mut rows) =
                            topic(v, filler, extra, &format!("2031-0{}-2{}", 1 + v % 5, v % 8));
                        if rev {
                            rows.reverse();
                        }
                        rows.extend(growth(grow));
                        let p = recall(
                            &Store { rows },
                            &json!({"question": q}).as_object().cloned().unwrap(),
                        )
                        .unwrap();
                        let tag = format!("v{v} filler{filler} extra{extra} rev{rev} +{grow}");
                        assert!(in_top4(&p, "newest"), "{tag}: {:?}", groups(&p));
                        // the newest row is in the newest document's group, and the blocker still says what happened later
                        let g = p["groups"]
                            .as_array()
                            .unwrap()
                            .iter()
                            .find(|g| g["doc_id"] == "newest")
                            .unwrap();
                        assert!(
                            g["rows"].as_array().unwrap().iter().any(|r| r["id"] == "news"),
                            "{tag}: {g}"
                        );
                        let host = p["groups"]
                            .as_array()
                            .unwrap()
                            .iter()
                            .find(|g| g["doc_id"] == "hostdoc");
                        if let Some(h) = host {
                            let later = h["rows"][0]["later"].as_array().cloned().unwrap_or_default();
                            assert!(later.iter().any(|l| l["id"] == "news"), "{tag}: {h}");
                        }
                        assert!(p.to_string().find(page::PIN).is_none(), "{tag}: the mark leaked");
                    }
                }
            }
        }
        // near-miss: a newer document that shares one question word only does not match and is not moved up
        let (q, mut rows) = topic(v, 6, 0, "2031-01-20");
        let subj = SUBJECTS[v % SUBJECTS.len()];
        rows.push(row(
            "weak",
            "weakdoc",
            "2031-06-30",
            "chat",
            &format!("{} rota posted{}", subj.split(' ').next().unwrap(), own("weak")),
            "done",
            "event",
        ));
        let p = recall(
            &Store { rows },
            &json!({"question": q}).as_object().cloned().unwrap(),
        )
        .unwrap();
        assert!(!in_top4(&p, "weakdoc"), "v{v} weak: {:?}", groups(&p));
        assert!(in_top4(&p, "newest"), "v{v} weak: {:?}", groups(&p));
        // near-miss: a row of an older document that another row shows as `later` is still not shown again on its own
        let (q, mut rows) = topic(v, 4, 1, "2031-02-02");
        rows.push(row(
            "host2",
            "hostdoc2",
            "2030-04-01",
            "ticket",
            &format!("The {subj} canary bake waits for the replica sign-off review"),
            "blocked",
            "blocker",
        ));
        rows.push(row(
            "closer",
            "closerdoc",
            "2030-05-01",
            "mail",
            &format!("The replica sign-off review for the {subj} canary bake is done, bake waits no more"),
            "done",
            "event",
        ));
        let p = recall(
            &Store { rows },
            &json!({"question": q}).as_object().cloned().unwrap(),
        )
        .unwrap();
        let shown: Vec<&Value> = p["groups"]
            .as_array()
            .unwrap()
            .iter()
            .flat_map(|g| g["rows"].as_array().unwrap())
            .collect();
        let host2 = shown.iter().find(|r| r["id"] == "host2");
        if host2.is_some_and(|h| {
            h["later"]
                .as_array()
                .is_some_and(|l| l.iter().any(|x| x["id"] == "closer"))
        }) {
            assert!(
                !shown.iter().any(|r| r["id"] == "closer"),
                "v{v} older later row shown twice: {:?}",
                groups(&p)
            );
        } else {
            panic!(
                "v{v}: the older blocker and its later row are not on the page: {:?}",
                groups(&p)
            );
        }
        assert!(in_top4(&p, "newest"), "v{v} older later: {:?}", groups(&p));
        // near-miss: two documents on the same newest date; the one whose best row ranks higher is the newest document
        let (q, mut rows) = topic(v, 4, 0, "2031-03-03");
        rows.push(row(
            "twin",
            "twindoc",
            "2031-03-03",
            "meeting",
            &format!("{subj} twin note{}", own("twin")),
            "done",
            "event",
        ));
        let p = recall(
            &Store { rows },
            &json!({"question": q}).as_object().cloned().unwrap(),
        )
        .unwrap();
        assert!(
            in_top4(&p, "newest") || in_top4(&p, "twindoc"),
            "v{v} twin: {:?}",
            groups(&p)
        );
        // near-miss: a back-dated restatement stored last (an older date) is not the newest document
        let (q, mut rows) = topic(v, 4, 0, "2031-04-04");
        rows.push(row(
            "back",
            "backdated",
            "2029-05-05",
            "design",
            &format!(
                "The standing approval gate for revision sixty cleared and the {subj} went through, restated"
            ),
            "done",
            "event",
        ));
        let p = recall(
            &Store { rows },
            &json!({"question": q}).as_object().cloned().unwrap(),
        )
        .unwrap();
        assert!(in_top4(&p, "newest"), "v{v} back-dated: {:?}", groups(&p));
    }
}
