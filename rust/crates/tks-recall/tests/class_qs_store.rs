//! Class-level regression tests of QS-1..QS-3 (qslot, rust-port-common "CLASS-LEVEL REGRESSION TESTS"): a subject whose dates live in
//! milestone-QUALIFIED slots (`milestone=...`) while its unqualified target-date slot holds an older, unrelated value. A REAL workspace
//! (`tks_sdk::Tks` through `Backed`); invented names, 2030-2031; mail, meeting, plan and ticket documents; 0 / 10 / 40 unrelated
//! documents that share the questions' words.
#![allow(clippy::unwrap_used, clippy::panic, clippy::too_many_lines)] // class tests: a test fails by panicking

use serde_json::{Map, Value, json};
use std::sync::Arc;
use tks_recall::{Backed, recall};
use tks_sdk::{Api, CreateOptions, OpenOptions, Tks};
use tks_workspace::SettableClock;

/// One subject: its name, the unqualified value (stated first), and three milestones (qualifier, value, stated day), in stated order.
struct Variant {
    name: &'static str,
    plain: (&'static str, &'static str),
    milestones: [(&'static str, &'static str, &'static str); 3],
    /// a question naming milestone 0 in other words (`and` for `/`, another order), and the value it must lead with
    named: &'static str,
    /// a question naming milestone 2
    named2: &'static str,
    /// a near miss: one word of a milestone only (no milestone named)
    near: &'static str,
}

const VARIANTS: [Variant; 6] = [
    Variant {
        name: "Corvane",
        plain: ("2031-03-26", "2030-10-01"),
        milestones: [
            ("EU/APAC cutover", "2031-02-12", "2030-11-12"),
            ("APAC unblock", "2031-01-22", "2030-11-14"),
            ("LATAM cutover", "2030-12-17", "2030-11-20"),
        ],
        named: "When is the Corvane cutover for EU and APAC?",
        named2: "When does Corvane cut over in LATAM?",
        near: "When is the Corvane cutover?",
    },
    Variant {
        name: "Pellmar",
        plain: ("2030-08-30", "2030-05-03"),
        milestones: [
            ("north/south launch", "2030-09-15", "2030-06-01"),
            ("west launch", "2030-10-01", "2030-06-08"),
            ("east beta", "2030-07-20", "2030-06-15"),
        ],
        named: "What is the target date of the Pellmar launch in South and North?",
        named2: "When is the Pellmar east beta due?",
        near: "When does the Pellmar beta open?",
    },
    Variant {
        name: "Ostrel",
        plain: ("2031-06-30", "2031-01-04"),
        milestones: [
            ("ledger migration", "2031-04-02", "2031-02-01"),
            ("archive migration", "2031-05-10", "2031-02-07"),
            ("reporting link-up", "2031-03-01", "2031-02-20"),
        ],
        named: "When will the Ostrel ledger migration be done?",
        named2: "What's the ETA for the Ostrel reporting link-up?",
        near: "When will the Ostrel migration be done?",
    },
    Variant {
        name: "Tavrin",
        plain: ("2030-12-01", "2030-07-07"),
        milestones: [
            ("ZK1/ZK2 rollout", "2030-11-03", "2030-08-02"),
            ("ZK3 rollout", "2030-11-24", "2030-08-09"),
            ("canary GA", "2030-10-10", "2030-08-16"),
        ],
        named: "By when is Tavrin's ZK2 and ZK1 rollout planned?",
        named2: "When does the Tavrin canary go GA?",
        near: "When is the Tavrin rollout planned?",
    },
    Variant {
        name: "Quessa",
        plain: ("2031-09-09", "2031-03-03"),
        milestones: [
            ("partner onboarding", "2031-07-01", "2031-04-04"),
            ("billing cutover", "2031-08-15", "2031-04-11"),
            ("pilot signoff", "2031-05-30", "2031-04-18"),
        ],
        named: "What is the Quessa partner onboarding target date?",
        named2: "When is the Quessa pilot signoff expected?",
        near: "When is the Quessa onboarding expected?",
    },
    Variant {
        name: "Liraf",
        plain: ("2030-04-04", "2030-01-10"),
        milestones: [
            ("KRA/QPX link-up", "2030-05-20", "2030-02-02"),
            ("QUB link-up", "2030-06-11", "2030-02-09"),
            ("console launch", "2030-03-30", "2030-02-16"),
        ],
        named: "When is the link-up of Liraf in QPX and KRA due?",
        named2: "When is the Liraf console launch due?",
        near: "When is the link-up of Liraf due?",
    },
];

const KINDS: [&str; 4] = [
    "Subject: Weekly status\n\nHi all,\n\n",
    "Tamsin sync\nAttendees: Ivo Brandt\n\nDiscussion\n- ",
    "# Plan\n\n## Dates\n\n",
    "Ticket HX-2041: date checklist\nStatus: open\n\n",
];

fn workspace(dir: &std::path::Path) -> Tks {
    let mut projects = Map::new();
    for v in &VARIANTS {
        projects.insert(
            v.name.to_lowercase(),
            json!({"type": "Project", "name": v.name, "aliases": [v.name]}),
        );
    }
    // QS negatives: a subject with milestones older than its unqualified value, and one with no milestone at all
    projects.insert(
        "morrow".into(),
        json!({"type": "Project", "name": "Morrow", "aliases": ["Morrow"]}),
    );
    projects.insert(
        "sennet".into(),
        json!({"type": "Project", "name": "Sennet", "aliases": ["Sennet"]}),
    );
    let opts = OpenOptions {
        clock: Some(Arc::new(SettableClock::at(1_960_000_000))),
        require_keys: false,
        ..OpenOptions::default()
    };
    Tks::create(
        dir.join("ws"),
        &CreateOptions {
            seed: Some(json!({"projects": projects})),
            ..CreateOptions::default()
        },
        &opts,
    )
    .unwrap()
}

fn put(tks: &Tks, id: &str, date: &str, text: &str, facts: &[Value]) {
    tks.call(
        "poc.ingest_doc",
        &json!({"text": text, "source": format!("{id}.md"), "date": date, "doc_id": id}),
    )
    .unwrap();
    if !facts.is_empty() {
        tks.call(
            "poc.apply_response",
            &json!({"doc_id": id, "response": {"facts": facts}}),
        )
        .unwrap();
    }
}

fn fact(subject: &str, object: &str, milestone: Option<&str>, quote: &str, day: &str, mode: &str) -> Value {
    let q = milestone.map_or_else(|| json!({}), |m| json!({"milestone": m}));
    json!({"subject": subject, "predicate": "target_date", "object": object, "qualifiers": q, "quote": quote,
           "assertion_mode": mode, "time_resolution": "EXPLICIT_DATE", "valid_from": day, "supersedes": null})
}

fn corpus(tks: &Tks, growth: usize) {
    for (i, v) in VARIANTS.iter().enumerate() {
        let (val, day) = v.plain;
        let q = format!("I'd maybe move the {} due date to {val}.", v.name);
        put(
            tks,
            &format!("{}-p", v.name.to_lowercase()),
            day,
            &format!("{}{q}\n", KINDS[i % 4]),
            &[fact(v.name, val, None, &q, day, "HEDGED")],
        );
        for (j, (m, mv, md)) in v.milestones.iter().enumerate() {
            let q = format!("The {} {m} is planned for {mv}.", v.name);
            put(
                tks,
                &format!("{}-m{j}", v.name.to_lowercase()),
                md,
                &format!("{}{q}\n", KINDS[(i + j + 1) % 4]),
                &[fact(v.name, mv, Some(m), &q, md, "FORWARD_DECISION")],
            );
        }
    }
    // Morrow: milestones stated BEFORE its unqualified value (QS-3 must not fire); Sennet: no milestone
    put(
        tks,
        "morrow-m0",
        "2030-03-01",
        "# Plan\n\nThe Morrow pilot cutover is planned for 2030-05-01.\n",
        &[fact(
            "Morrow",
            "2030-05-01",
            Some("pilot cutover"),
            "The Morrow pilot cutover is planned for 2030-05-01.",
            "2030-03-01",
            "FORWARD_DECISION",
        )],
    );
    put(
        tks,
        "morrow-p",
        "2030-04-01",
        "Subject: Morrow\n\nThe Morrow target date is now 2030-09-01.\n",
        &[fact(
            "Morrow",
            "2030-09-01",
            None,
            "The Morrow target date is now 2030-09-01.",
            "2030-04-01",
            "OBSERVATION",
        )],
    );
    put(
        tks,
        "sennet-p",
        "2030-04-02",
        "Subject: Sennet\n\nThe Sennet target date is now 2030-10-01.\n",
        &[fact(
            "Sennet",
            "2030-10-01",
            None,
            "The Sennet target date is now 2030-10-01.",
            "2030-04-02",
            "OBSERVATION",
        )],
    );
    for g in 0..growth {
        let day = format!("2031-{:02}-{:02}", 1 + g % 9, 1 + g % 27);
        put(
            tks,
            &format!("g{g}"),
            &day,
            &format!(
                "Notes {g}\n\nThe cutover, launch, migration and link-up milestones of item {g} were read again; dates per region.\n"
            ),
            &[],
        );
    }
}

fn page(tks: &Tks, q: &str) -> Value {
    page_at(tks, q, None)
}

fn page_at(tks: &Tks, q: &str, as_of: Option<&str>) -> Value {
    let mut m = Map::new();
    m.insert("question".into(), json!(q));
    if let Some(d) = as_of {
        m.insert("as_of".into(), json!(d));
    }
    m.insert("debug".into(), json!(true));
    recall(&Backed(tks), &m).unwrap()
}

/// The first slot row of the page's answer block.
fn slot(p: &Value) -> Option<Value> {
    p["answer"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|a| a["kind"] == "slot")
        .cloned()
}

fn each_growth(mut f: impl FnMut(usize, &Tks, &mut Vec<String>)) -> Vec<String> {
    let mut bad = Vec::new();
    for growth in [0, 10, 40] {
        let tmp = tempfile::tempdir().unwrap();
        let tks = workspace(tmp.path());
        corpus(&tks, growth);
        f(growth, &tks, &mut bad);
    }
    bad
}

/// `class_qs_named_milestone_leads_the_slot_row` (QS-1, QS-2): a date question that names a milestone of the subject (every word of
/// its qualifier, a slash-joined pair in either order or joined by `and`) gets that milestone's newest value as the slot row's value,
/// with the qualifier, not the unqualified slot's newer-looking unrelated value, and says when that day is past. Near misses that name
/// one word of a milestone only do not pick a milestone.
#[test]
fn class_qs_named_milestone_leads_the_slot_row() {
    let bad = each_growth(|growth, tks, bad| {
        for v in &VARIANTS {
            for (q, (m, mv, _)) in [(v.named, v.milestones[0]), (v.named2, v.milestones[2])] {
                // read after every milestone day: the row says the day is past
                match slot(&page_at(tks, q, Some("2031-12-31"))) {
                    Some(r)
                        if r["object"] == json!(mv)
                            && r["claim"].as_str().unwrap_or("").contains(m)
                            && r["claim"].as_str().unwrap_or("").contains("is past") => {}
                    other => bad.push(format!(
                        "growth {growth}: {q:?} wants {m} {mv}, got {}",
                        other.map_or_else(|| "no slot row".into(), |r| r["claim"].to_string())
                    )),
                }
            }
            let r = slot(&page(tks, v.near));
            let t = r.as_ref().map_or_else(String::new, |r| r["claim"].to_string());
            if t.contains("named in the question") {
                bad.push(format!(
                    "growth {growth}: near miss {:?} picked a milestone: {t}",
                    v.near
                ));
            }
        }
    });
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

/// `class_qs_unnamed_milestones_are_not_the_newest_value` (QS-3): a date question that names no milestone of a subject whose
/// milestone values are stated after its unqualified value does not call the unqualified value the newest: about the subject alone, the
/// row says the dates are per milestone and lists the newest three milestone values; naming more than the subject (one word of a
/// milestone), it gets no slot row. Negatives: a subject whose milestones are older than its unqualified value, and one with no
/// milestone, keep the plain `newest value` row.
#[test]
fn class_qs_unnamed_milestones_are_not_the_newest_value() {
    let bad = each_growth(|growth, tks, bad| {
        for v in &VARIANTS {
            for q in [
                format!("When is {} due?", v.name),
                format!("What's the current target date for {}?", v.name),
                format!("When will {} launch?", v.name),
            ] {
                let r = slot(&page(tks, &q));
                let t = r.as_ref().map_or_else(String::new, |r| r["claim"].to_string());
                let newest = format!("newest value {}", v.plain.0);
                let listed = v
                    .milestones
                    .iter()
                    .filter(|(m, mv, _)| t.contains(m) && t.contains(mv))
                    .count();
                if t.contains(&newest) || !t.contains("per milestone") || listed != 3 {
                    bad.push(format!("growth {growth}: {q:?}: {t}"));
                }
            }
            // naming more than the subject (a milestone word, not a whole milestone): no slot row at all
            if let Some(r) = slot(&page(tks, v.near)) {
                bad.push(format!(
                    "growth {growth}: {:?} has a slot row: {}",
                    v.near, r["claim"]
                ));
            }
        }
        for (q, want) in [
            ("When is Morrow due?", "newest value 2030-09-01"),
            ("When is Sennet due?", "newest value 2030-10-01"),
        ] {
            let r = slot(&page(tks, q));
            let t = r.as_ref().map_or_else(String::new, |r| r["claim"].to_string());
            if !t.contains(want) || t.contains("per milestone") {
                bad.push(format!("growth {growth}: negative {q:?}: {t}"));
            }
        }
    });
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

/// `class_qs_ask_lists_qualified_slots` (QS-1): recall's `facts.ask` with `qualified: true` (its local backend) lists each qualified
/// slot of the subject and predicate with its qualifiers, newest slot first; the rest of the answer is the plain operation's, and the
/// dispatcher's own `facts.ask` still refuses the key.
#[test]
fn class_qs_ask_lists_qualified_slots() {
    let bad = each_growth(|growth, tks, bad| {
        for v in &VARIANTS {
            let plain = tks
                .call(
                    "facts.ask",
                    &json!({"subject": v.name, "predicate": "target_date"}),
                )
                .unwrap();
            if plain.get("qualified").is_some() {
                bad.push(format!(
                    "growth {growth}: {} lists qualified slots unasked",
                    v.name
                ));
            }
            let ask = json!({"subject": v.name, "predicate": "target_date", "qualified": true});
            // the dispatcher's facts.ask keeps its keys (wire shape); recall's local backend answers the flag
            if tks.call("facts.ask", &ask).is_ok() {
                bad.push(format!(
                    "growth {growth}: the dispatcher's facts.ask took `qualified`"
                ));
            }
            let q = Backed(tks).call("facts.ask", &ask).unwrap();
            let mut want: Vec<_> = v.milestones.iter().collect();
            want.sort_by(|a, b| b.2.cmp(a.2));
            let got: Vec<(String, String)> = q["qualified"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|x| {
                    (
                        x["qualifiers"][0].as_str().unwrap_or("").to_string(),
                        x["values"][0]["value"].as_str().unwrap_or("").to_string(),
                    )
                })
                .collect();
            let want: Vec<(String, String)> = want
                .iter()
                .map(|(m, mv, _)| (format!("milestone={m}"), (*mv).to_string()))
                .collect();
            if got != want {
                bad.push(format!("growth {growth}: {}: {got:?} != {want:?}", v.name));
            }
            let mut p = plain.clone();
            let mut qq = q.clone();
            p.as_object_mut().unwrap().remove("qualified");
            qq.as_object_mut().unwrap().remove("qualified");
            if p != qq {
                bad.push(format!(
                    "growth {growth}: {}: qualified changes the rest of the answer",
                    v.name
                ));
            }
        }
    });
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

/// `class_qs_past_event_question_opens_no_target_date_slot` (QS-4): a question that asks when something HAPPENED (`When did X ...`,
/// `When was X ...`, `When were X ...`, `When had X ...`) is not answered with the subject's planned date: no target-date slot row.
/// Near misses that ask for the plan in the past tense (`supposed to`, `planned`, a date word: `target date`, `due date`) and present
/// or future questions keep it.
#[test]
fn class_qs_past_event_question_opens_no_target_date_slot() {
    let bad = each_growth(|growth, tks, bad| {
        for (i, v) in VARIANTS.iter().enumerate() {
            let n = v.name;
            let m = v.milestones[0].0;
            let past = [
                format!("When did {n} fail its smoke test?"),
                format!("When was the {n} incident resolved?"),
                format!("When were the {n} alarms muted, and by whom?"),
                format!("When did the {n} {m} actually happen?"),
                format!("So when had {n} rolled back the change?"),
            ];
            let keep = [
                format!("When was {n} supposed to ship?"),
                format!("When was the {n} target date moved?"),
                format!("When was the {n} due date, as planned?"),
                format!("When is {n} due?"),
                format!("When will {n} go live?"),
                format!("When was {n} planned to finish?"),
            ];
            for q in &past {
                if let Some(r) = slot(&page(tks, q)) {
                    bad.push(format!(
                        "growth {growth} v{i}: past {q:?} has a slot row: {}",
                        r["claim"]
                    ));
                }
            }
            for q in &keep {
                if slot(&page(tks, q)).is_none() {
                    bad.push(format!("growth {growth} v{i}: near miss {q:?} lost its slot row"));
                }
            }
        }
    });
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}
