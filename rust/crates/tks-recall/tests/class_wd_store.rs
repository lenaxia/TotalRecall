//! Class-level regression tests of WD-1..WD-4 (wording, rust-port-common "CLASS-LEVEL REGRESSION TESTS" and "PARAPHRASE BAR"): recall
//! reads a question the same way whatever ordinary wording carries it. A REAL workspace (`tks_sdk::Tks` through `Backed`); invented
//! names, 2029-2031; mail, meeting, plan and ticket documents; 0 / 10 / 40 unrelated documents that share the questions' words.
#![allow(clippy::unwrap_used, clippy::panic, clippy::too_many_lines)] // class tests: a test fails by panicking

use serde_json::{Map, Value, json};
use std::sync::Arc;
use tks_recall::{Backed, recall};
use tks_sdk::{Api, CreateOptions, OpenOptions, Tks};
use tks_workspace::SettableClock;

fn workspace(dir: &std::path::Path) -> Tks {
    let seed = json!({
        "projects": {"halvard": {"type": "Project", "name": "Halvard cutover", "aliases": ["Halvard cutover", "Halvard"]}},
        "teams": {"larkspur": {"type": "Team", "name": "Larkspur squad", "aliases": ["Larkspur squad", "Larkspur"]}},
        "persons": {"ivo": {"type": "Person", "name": "Ivo Brandt", "aliases": ["Ivo Brandt", "Ivo", "ibrandt"]}}});
    let opts = OpenOptions {
        clock: Some(Arc::new(SettableClock::at(1_925_000_000))),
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

fn fact(subject: &str, predicate: &str, object: &str, quote: &str, day: &str) -> Value {
    json!({"subject": subject, "predicate": predicate, "object": object, "qualifiers": {}, "quote": quote,
           "assertion_mode": "OBSERVATION", "time_resolution": "EXPLICIT_DATE", "valid_from": day, "supersedes": null})
}

/// Larkspur squad's ownership and the Halvard cutover's target date (three statements each) in a mail, meeting notes, a plan and a
/// ticket; the Quillon cache's and the Marrow gateway's failures; then `growth` documents that share the questions' words.
fn corpus(tks: &Tks, growth: usize) {
    let kinds = [
        "Subject: Weekly status\n\nHi all,\n\n",
        "Tamsin sync\nAttendees: Ivo Brandt\n\nDiscussion\n- ",
        "# Plan\n\n## Owners and dates\n\n",
        "Ticket HX-2041: cutover checklist\nStatus: open\n\n",
    ];
    for (i, (day, service, due)) in [
        ("2030-02-03", "Ferrow pipeline", "2030-06-01"),
        ("2030-04-07", "Quillon cache", "2030-07-15"),
        ("2030-06-02", "Marrow gateway", "2030-09-30"),
    ]
    .iter()
    .enumerate()
    {
        let own = format!("Larkspur squad owns the {service}.");
        let date = format!("The Halvard cutover target date is now {due}.");
        let text = format!("{}{own}\n{date}\n", kinds[i]);
        put(
            tks,
            &format!("s{i}"),
            day,
            &text,
            &[
                fact("Larkspur squad", "owns", service, &own, day),
                fact("Halvard cutover", "target_date", due, &date, day),
            ],
        );
    }
    let fail =
        "The Quillon cache rollout failed twice because the Marrow gateway rejected the new certificates.";
    put(
        tks,
        "f0",
        "2030-06-10",
        &format!("{}{fail}\n", kinds[3]),
        &[fact(
            "Quillon cache rollout",
            "status",
            "blocked",
            fail,
            "2030-06-10",
        )],
    );
    put(
        tks,
        "t0",
        "2030-06-20",
        &format!(
            "{}Larkspur squad shared the design notes and the runbooks for the cutover milestones.\n",
            kinds[3]
        ),
        &[],
    );
    for g in 0..growth {
        let day = format!("2031-{:02}-{:02}", 1 + g % 9, 1 + g % 27);
        put(
            tks,
            &format!("g{g}"),
            &day,
            &format!(
                "Notes {g}\n\nThe design notes for caches, gateways and milestones item {g} were read again.\n"
            ),
            &[],
        );
    }
}

fn page(tks: &Tks, q: &str) -> Value {
    let mut m = Map::new();
    m.insert("question".into(), json!(q));
    m.insert("debug".into(), json!(true));
    recall(&Backed(tks), &m).unwrap()
}

/// What a page answers: its answer block's kinds and the ids of its first rows.
fn shape(p: &Value) -> (Vec<String>, Vec<String>) {
    let kinds = p["answer"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|a| {
            format!(
                "{}:{}",
                a["kind"].as_str().unwrap_or(""),
                a["predicate"].as_str().unwrap_or("")
            )
        })
        .collect();
    let rows = p["groups"]
        .as_array()
        .into_iter()
        .flatten()
        .flat_map(|g| g["rows"].as_array().cloned().unwrap_or_default())
        .take(6)
        .map(|r| r["id"].as_str().unwrap_or("").to_string())
        .collect();
    (kinds, rows)
}

/// `class_a_request_frame_reads_as_the_question` (WD-1): a request frame in front of a question (`Can you remind me ...`, `Quick
/// check: ...`, `Could you walk me through ...`, `I need to know ...`, `Give me a rundown of ...`, `Catch me up on ...`, `Explain
/// ...`, `Do you know ...`) gives the plain question's answer block and first rows: owner, date, why and person questions, 10 frames
/// each. Near misses whose frame-like verb is the topic (`Did Ivo Brandt show ...`, `What did Ivo Brandt explain to ...`, `the
/// walk-through doc`, `Can you merge ...`, `Show ...` without `me`) are read as written.
#[test]
fn class_a_request_frame_reads_as_the_question() {
    let plain = [
        "Who owns the Quillon cache now?",
        "When is the Halvard cutover due?",
        "Why did the Quillon cache rollout fail?",
        "What is Ivo Brandt working on?",
        "How does the Halvard cutover checklist get updated?",
        "What did Larkspur squad share for the cutover milestones?",
    ];
    let frames = [
        "Can you remind me {lc}",
        "Could you please tell me {lc}",
        "Quick check: {lc}",
        "I need to know {lc}",
        "I'd like to understand {lc}",
        "Can you walk me through {lc}",
        "Could you explain {lc}",
        "Do you know {lc}",
        "Please remind me {lc}",
        "Quick question, {lc}",
    ];
    let near = [
        "Did Ivo Brandt show the Halvard cutover checklist to Larkspur squad?",
        "What did Ivo Brandt explain to Larkspur squad about the Quillon cache?",
        "Where is the walk-through doc for the Halvard cutover?",
        "Can you merge the Halvard cutover runbooks?",
        "Show the Halvard cutover checklist to Larkspur squad?",
        "Check status of the Quillon cache rollout?",
        "Which design notes did Ivo Brandt list for the cutover milestones?",
    ];
    let mut bad = Vec::new();
    for growth in [0, 10, 40] {
        let tmp = tempfile::tempdir().unwrap();
        let tks = workspace(tmp.path());
        corpus(&tks, growth);
        for q in plain {
            let want = shape(&page(&tks, q));
            let lc = format!("{}{}", q[..1].to_lowercase(), &q[1..]);
            for f in frames {
                let fq = f.replace("{lc}", &lc);
                let p = page(&tks, &fq);
                if shape(&p) != want {
                    bad.push(format!(
                        "growth {growth}: {fq:?} {:?} != {q:?} {want:?}",
                        shape(&p)
                    ));
                }
                if p["question"] != json!(fq) {
                    bad.push(format!("growth {growth}: {fq:?} is not echoed as asked"));
                }
            }
        }
        for q in near {
            let p = page(&tks, q);
            if !p["debug"]["read_as"].is_null() {
                bad.push(format!(
                    "growth {growth}: near miss {q:?} read as {}",
                    p["debug"]["read_as"]
                ));
            }
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

/// `class_a_question_about_a_person_and_their_work_only_is_about_them` (WD-2): a question that names a person and only asks what
/// they are on (`responsible for at the moment`, `recent activity`, `open items`, `requesting`, `on their plate at this point`,
/// `tasks they worked on`) is about the person (LR-2), as `What is <name> working on?` is; near misses that add a topic (`about
/// the Quillon cache`, `the Marrow gateway rollout`, `the cutover runbooks`) are not.
#[test]
fn class_a_question_about_a_person_and_their_work_only_is_about_them() {
    let only = [
        "What is Ivo Brandt working on?",
        "What is Ivo Brandt responsible for at the moment?",
        "Any recent activity from Ivo Brandt?",
        "What open items does Ivo Brandt have?",
        "What has ibrandt been requesting lately?",
        "What's on Ivo Brandt's plate at this point?",
        "Which tasks has ibrandt worked on recently?",
    ];
    let topic = [
        "What did Ivo Brandt say about the Quillon cache?",
        "What is Ivo Brandt responsible for on the Marrow gateway rollout?",
        "Which cutover runbooks has ibrandt worked on?",
        "What items did Ivo Brandt raise about the Halvard cutover checklist?",
        "Ivo Brandt certificates activity?",
        "What has ibrandt been requesting for the Ferrow pipeline?",
    ];
    let mut bad = Vec::new();
    for growth in [0, 10, 40] {
        let tmp = tempfile::tempdir().unwrap();
        let tks = workspace(tmp.path());
        corpus(&tks, growth);
        for q in only {
            if page(&tks, q)["debug"]["person_only"] != json!(true) {
                bad.push(format!("growth {growth}: {q:?} is not about the person only"));
            }
        }
        for q in topic {
            if page(&tks, q)["debug"]["person_only"] == json!(true) {
                bad.push(format!(
                    "growth {growth}: near miss {q:?} is read as about the person only"
                ));
            }
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

/// `class_a_cue_synonym_asks_as_the_cue` (WD-3, narrowed by wd-fix WF-2): `the reason`, `reasoning`, `in charge of`, `expected` ask
/// what `why`, `owns`, `when` ask (the question's intent, and the same answer block); near misses keep their own reading (`what did
/// the cache charge`). The cause words no longer ask why: `class_a_cause_question_does_not_open_the_decision_history`.
#[test]
fn class_a_cue_synonym_asks_as_the_cue() {
    let pairs = [
        ("What's the reason the Quillon cache rollout failed?", "decision"),
        ("Reasoning behind the Quillon cache rollout failure?", "decision"),
        ("Who's in charge of the Quillon cache now?", "owner"),
        ("Who is in charge of the Marrow gateway?", "owner"),
        ("When is the Halvard cutover expected now?", "date"),
        ("Is the Halvard cutover still expected in September?", "date"),
    ];
    let near = [
        ("What does the Quillon cache charge per request?", "owner"),
        ("Which design notes did Larkspur squad share?", "decision"),
        ("Which runbooks mention the Ferrow pipeline?", "date"),
    ];
    let mut bad = Vec::new();
    for growth in [0, 10, 40] {
        let tmp = tempfile::tempdir().unwrap();
        let tks = workspace(tmp.path());
        corpus(&tks, growth);
        for (q, want) in pairs {
            let p = page(&tks, q);
            if !p["debug"]["intent"].as_array().unwrap().iter().any(|x| x == want) {
                bad.push(format!(
                    "growth {growth}: {q:?} does not ask {want}: {}",
                    p["debug"]["intent"]
                ));
            }
        }
        for (q, not) in near {
            let p = page(&tks, q);
            if p["debug"]["intent"].as_array().unwrap().iter().any(|x| x == not) {
                bad.push(format!("growth {growth}: near miss {q:?} asks {not}"));
            }
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

/// `class_a_slash_joined_name_is_its_names` (WD-4, narrowed by wd-fix WF-1): `Larkspur/Halvard`, `Halvard/Ivo Brandt`,
/// `IVO/LARKSPUR` name the things a text names apart: each part is still looked up (an `entities.search` of the part), as a search
/// span. It never names a block subject: `class_a_slash_part_never_names_the_block_subject`. A date or a ratio (`6/10`, `3/4`) is
/// no name.
#[test]
fn class_a_slash_joined_name_is_its_names() {
    let qs = [
        (
            "What did Larkspur/Halvard notes say about the runbooks?",
            ["Larkspur", "Halvard"],
        ),
        (
            "Who owns the Halvard/Larkspur runbooks now?",
            ["Halvard", "Larkspur"],
        ),
        ("Runbooks for Larkspur/Halvard?", ["Larkspur", "Halvard"]),
        ("Why did Larkspur/Ivo Brandt slip?", ["Larkspur", "Ivo"]),
        (
            "What changed for Halvard/Larkspur since June?",
            ["Halvard", "Larkspur"],
        ),
        ("Any news on Ivo/Halvard?", ["Ivo", "Halvard"]),
    ];
    let looked_up = |p: &Value, part: &str| {
        p["debug"]["queries"]
            .as_array()
            .into_iter()
            .flatten()
            .any(|c| c["op"] == json!("entities.search") && c["text"].as_str() == Some(part))
    };
    let dates = ["What failed on 6/10?", "What is 3/4 done on the Halvard cutover?"];
    let mut bad = Vec::new();
    for growth in [0, 10, 40] {
        let tmp = tempfile::tempdir().unwrap();
        let tks = workspace(tmp.path());
        corpus(&tks, growth);
        for (q, parts) in qs {
            let p = page(&tks, q);
            for part in parts {
                if !looked_up(&p, part) {
                    bad.push(format!(
                        "growth {growth}: {q:?} does not look up its part {part:?}"
                    ));
                }
            }
        }
        for q in dates {
            let p = page(&tks, q);
            let terms: Vec<&str> = p["debug"]["terms"]
                .as_array()
                .unwrap()
                .iter()
                .filter_map(Value::as_str)
                .collect();
            if !terms.iter().any(|t| t.contains('/')) {
                bad.push(format!("growth {growth}: the date of {q:?} was split: {terms:?}"));
            }
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

/// The entity ids a page's answer block reads (its `debug.entities`, the subjects of the owner / slip / decision histories) and the
/// subjects of its slot rows (`debug.slots`), and whether it read any history (`facts.history`).
fn block_subjects(p: &Value) -> (Vec<String>, Vec<String>, bool) {
    let ids = |k: &str, f: &str| -> Vec<String> {
        let mut v: Vec<String> = p["debug"][k]
            .as_array()
            .into_iter()
            .flatten()
            .map(|e| e[f].as_str().unwrap_or("").to_string())
            .collect();
        v.sort();
        v
    };
    let hist = p["debug"]["queries"]
        .as_array()
        .into_iter()
        .flatten()
        .any(|c| c["op"] == json!("facts.history"));
    (ids("entities", "entity_id"), ids("slots", "subject"), hist)
}

/// `class_a_slash_part_never_names_the_block_subject` (wd-fix WF-1): a part of a slash-joined name (`Halvard` of `Halvard/Larkspur`,
/// `LARKSPUR` of `QUILLON/LARKSPUR`, `Ivo` of `Halvard/Ivo Brandt`) never becomes the subject of the answer block: no slot row, no
/// owner / slip / decision history is read for it, for owner, date and why questions, in upper and mixed case, the slash name first
/// or last. wd-read: WD-4 gave two slash-name questions one part's unqualified target date. Near misses: the same
/// questions with one whole name (`the Halvard cutover`, `Larkspur squad`) keep their slot and history. The parts are still looked up
/// (`class_a_slash_joined_name_is_its_names`).
#[test]
fn class_a_slash_part_never_names_the_block_subject() {
    let slash = [
        "When is the Halvard/Larkspur cutover due?",
        "Who owns the Larkspur/Halvard work now?",
        "What is the QUILLON/HALVARD target date now?",
        "Why did the Halvard/Marrow plan change?",
        "When is Larkspur/Halvard expected now?",
        "Current owner of Ferrow/Larkspur?",
        "Halvard/Ivo Brandt due date?",
        "Who decided the Marrow/Halvard cutover order?",
    ];
    let whole = [
        ("When is the Halvard cutover due?", "halvard"),
        ("What is the Halvard cutover target date now?", "halvard"),
        ("Why did the Halvard cutover plan change?", "halvard"),
        ("When is the Halvard cutover expected now?", "halvard"),
        ("Who in Larkspur squad owns things now?", "larkspur"),
    ];
    let mut bad = Vec::new();
    for growth in [0, 10, 40] {
        let tmp = tempfile::tempdir().unwrap();
        let tks = workspace(tmp.path());
        corpus(&tks, growth);
        for q in slash {
            let (ents, slots, hist) = block_subjects(&page(&tks, q));
            if !ents.is_empty() || !slots.is_empty() || hist {
                bad.push(format!(
                    "growth {growth}: {q:?} names a block subject from a slash part: entities {ents:?} slots {slots:?} history {hist}"
                ));
            }
        }
        for (q, id) in whole {
            let (ents, _, hist) = block_subjects(&page(&tks, q));
            if !ents.iter().any(|e| e == id) || !hist {
                bad.push(format!(
                    "growth {growth}: near miss {q:?} lost its subject {id}: entities {ents:?} history {hist}"
                ));
            }
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

/// `class_a_cause_question_does_not_open_the_decision_history` (wd-fix WF-2): a question that asks what caused something (`what
/// caused`, `what causes`, `what was causing`, `which change caused`, `the cause of`, `caused by what`) does not ask why: it opens no
/// decision history of the entity it names (wd-read: WD-3's cause words put off-topic decisions, and a wrong PIR, in the block and
/// pushed the cause rows down). Near misses that ask why (`why`, `the reason`, `reasoning`, `decide`) still open it.
#[test]
fn class_a_cause_question_does_not_open_the_decision_history() {
    let cause = [
        "What caused the Halvard cutover to slip?",
        "What causes the Halvard cutover delays?",
        "What was causing the Larkspur squad handoff failures?",
        "Which change caused the Halvard cutover regression?",
        "What is the cause of the Larkspur squad backlog?",
        "The Halvard cutover slip was caused by what?",
        "Causes of the Halvard cutover rollback?",
    ];
    let why = [
        "Why did the Halvard cutover slip?",
        "What's the reason the Halvard cutover slipped?",
        "Reasoning behind the Larkspur squad handoff?",
        "What did Larkspur squad decide about the handoff?",
    ];
    let decisions = |p: &Value| {
        p["debug"]["queries"]
            .as_array()
            .into_iter()
            .flatten()
            .any(|c| c["op"] == json!("facts.history") && c["view"] == json!("decisions"))
    };
    let mut bad = Vec::new();
    for growth in [0, 10, 40] {
        let tmp = tempfile::tempdir().unwrap();
        let tks = workspace(tmp.path());
        corpus(&tks, growth);
        for q in cause {
            let p = page(&tks, q);
            if decisions(&p)
                || p["debug"]["intent"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|x| x == "decision")
            {
                bad.push(format!("growth {growth}: {q:?} opens the decision history"));
            }
        }
        for q in why {
            if !decisions(&page(&tks, q)) {
                bad.push(format!(
                    "growth {growth}: near miss {q:?} opens no decision history"
                ));
            }
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}
