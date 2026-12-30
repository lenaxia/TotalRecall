//! Class-level regression tests of the pack pre-check and the proposal fixes (DECISIONS RA-1..RA-7, `docs/CLASS_TESTS.md`). Invented
//! names, years 2029-2031, every document kind, near misses that must NOT trigger.

use crate::precheck::{Outcome, Policy, judge_pair, norm_answer, quote_in, short_acronym};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use tks_store::{SqliteStore, Store};

fn on() -> Policy {
    Policy {
        enabled: true,
        auto_resolve: true,
        prefill: true,
        promote: true,
        ..Policy::default()
    }
}

/// Six documents of six kinds, each stating a different answer, plus their ids.
fn docs() -> BTreeMap<&'static str, String> {
    let mut d = BTreeMap::new();
    d.insert("mail-2029-03", "From: Okonkwo, Ilse <ilseok@example.com>\nSubject: Ferrowind cutover\n\nFerrowind is the ingestion service the Lumen team owns.".to_string());
    d.insert("tk-2030-11", "Ticket: Quillmoss table cleanup. The **Quillmoss** service keeps its rows in the `quillmoss_rows` table.".to_string());
    d.insert("ms-2031-01", "Meeting summary\nOrrin | Next week\nOrrin to retire the Brasswick queue. Brasswick was renamed Tidecall in 2030.".to_string());
    d.insert(
        "design-2029-07",
        "Design: “Glimmerfen” is our team’s scheduling service — it replaces the cron hosts.".to_string(),
    );
    d.insert(
        "chat-2030-05",
        "Vesna: done, the Kestrel dashboard is live. Thanks!".to_string(),
    );
    d.insert(
        "mail-2031-08",
        "Hi team, the five Ravelstone blockers each have one owner now.".to_string(),
    );
    d
}

fn item(kind: &str, members: &[&str], n_docs: u64) -> Value {
    json!({"key": "k", "kind": kind, "members": members, "head": members[0], "n_docs": n_docs, "task_phrase": null,
           "person_like": false, "choices": []})
}

fn verdict(class: &str, answer: &str, doc: &str, quote: &str, conf: f64) -> Value {
    json!({"key": "k", "class": class, "answer": answer, "confidence": conf, "quotes": [{"doc_id": doc, "quote": quote}]})
}

fn run(it: &Value, a: &Value, b: &Value, pol: &Policy) -> Outcome {
    let d = docs();
    let load = |id: &str| d.get(id).cloned();
    let exists = |e: &str| e.starts_with("known-");
    judge_pair(it, Some(a), Some(b), pol, &load, &exists).0
}

#[test]
#[allow(clippy::too_many_lines)] // the table of cases
fn class_precheck_auto_only_on_stated_agreement_with_verified_quotes() {
    let pol = on();
    // (item, verdict a, verdict b, expected): mail / ticket / meeting / design / chat variants
    let cases: Vec<(Value, Value, Value, Outcome)> = vec![
        // stated, agreed, quoted in a mail: auto
        (
            item("entity", &["Ferrowind"], 3),
            verdict(
                "already-answered",
                "new:Service",
                "mail-2029-03",
                "Ferrowind is the ingestion service the Lumen team owns",
                0.9,
            ),
            verdict(
                "already-answered",
                "new:Service",
                "mail-2029-03",
                "ingestion service the Lumen team owns.",
                0.85,
            ),
            Outcome::AutoResolved,
        ),
        // a ticket: a table of a known service, stated, aliased
        (
            item("entity", &["Quillmoss table"], 2),
            verdict(
                "already-answered",
                "alias:known-quillmoss",
                "tk-2030-11",
                "service keeps its rows in the `quillmoss_rows` table",
                0.9,
            ),
            verdict(
                "already-answered",
                "alias:known-quillmoss",
                "tk-2030-11",
                "The Quillmoss service keeps its rows",
                0.9,
            ),
            Outcome::AutoResolved,
        ),
        // a meeting: renamed -> obsolete, the answer is noise
        (
            item("entity", &["Brasswick queue"], 2),
            verdict(
                "obsolete",
                "noise",
                "ms-2031-01",
                "Brasswick was renamed Tidecall in 2030.",
                0.85,
            ),
            verdict(
                "already-answered",
                "noise",
                "ms-2031-01",
                "Orrin to retire the Brasswick queue.",
                0.8,
            ),
            Outcome::AutoResolved,
        ),
        // a chat reply closes a commitment
        (
            item("commitment", &["r1"], 1),
            verdict(
                "already-answered",
                "cfix:apply:r1",
                "chat-2030-05",
                "done, the Kestrel dashboard is live",
                0.9,
            ),
            verdict(
                "already-answered",
                "cfix:apply",
                "chat-2030-05",
                "Vesna: done, the Kestrel dashboard is live.",
                0.95,
            ),
            Outcome::AutoResolved,
        ),
        // NEAR MISS: the judges differ on the type
        (
            item("entity", &["Ferrowind"], 3),
            verdict(
                "already-answered",
                "new:Service",
                "mail-2029-03",
                "Ferrowind is the ingestion service the Lumen team owns",
                0.9,
            ),
            verdict(
                "already-answered",
                "new:Project",
                "mail-2029-03",
                "Ferrowind is the ingestion service the Lumen team owns",
                0.9,
            ),
            Outcome::Human,
        ),
        // NEAR MISS: one judge needs a person
        (
            item("entity", &["Glimmerfen"], 2),
            verdict(
                "already-answered",
                "new:Service",
                "design-2029-07",
                "is our team's scheduling service",
                0.9,
            ),
            verdict(
                "needs-human",
                "new:Service",
                "design-2029-07",
                "is our team's scheduling service",
                0.4,
            ),
            Outcome::Human,
        ),
        // NEAR MISS: a paraphrase, not in the document -> pre-filled only
        (
            item("entity", &["Glimmerfen"], 2),
            verdict(
                "already-answered",
                "new:Service",
                "design-2029-07",
                "Glimmerfen schedules jobs for the team instead of cron",
                0.9,
            ),
            verdict(
                "already-answered",
                "new:Service",
                "design-2029-07",
                "it replaces the cron hosts",
                0.9,
            ),
            Outcome::Prefilled,
        ),
        // NEAR MISS: implied, not stated (answerable) and below the promotion confidence -> pre-filled
        (
            item("entity", &["Glimmerfen"], 2),
            verdict(
                "answerable-from-evidence",
                "new:Service",
                "design-2029-07",
                "it replaces the cron hosts",
                0.7,
            ),
            verdict(
                "answerable-from-evidence",
                "new:Service",
                "design-2029-07",
                "it replaces the cron hosts",
                0.7,
            ),
            Outcome::Prefilled,
        ),
        // NEAR MISS: an edit of a commitment is never applied automatically
        (
            item("commitment", &["r2"], 1),
            verdict(
                "already-answered",
                "edit:status=done",
                "chat-2030-05",
                "done, the Kestrel dashboard is live",
                0.9,
            ),
            verdict(
                "already-answered",
                "edit:status=done",
                "chat-2030-05",
                "done, the Kestrel dashboard is live",
                0.9,
            ),
            Outcome::Prefilled,
        ),
        // NEAR MISS: an alias of an entity that is not in the registry
        (
            item("entity", &["Quillmoss table"], 2),
            verdict(
                "already-answered",
                "alias:missing-quillmoss",
                "tk-2030-11",
                "The Quillmoss service keeps its rows",
                0.9,
            ),
            verdict(
                "already-answered",
                "alias:missing-quillmoss",
                "tk-2030-11",
                "The Quillmoss service keeps its rows",
                0.9,
            ),
            Outcome::Prefilled,
        ),
        // the E4 verifier (Part C): implied, both sure, two documents -> promoted
        (
            item("entity", &["Glimmerfen"], 2),
            verdict(
                "answerable-from-evidence",
                "new:Service",
                "design-2029-07",
                "it replaces the cron hosts",
                0.9,
            ),
            verdict(
                "already-answered",
                "new:Service",
                "design-2029-07",
                "is our team's scheduling service",
                0.9,
            ),
            Outcome::Promoted,
        ),
    ];
    for (n, (it, a, b, want)) in cases.iter().enumerate() {
        assert_eq!(&run(it, a, b, &pol), want, "case {n}: {a} / {b}");
    }
    // every switch off: nothing is decided or pre-filled
    let (it, a, b, _) = &cases[0];
    assert_eq!(run(it, a, b, &Policy::default()), Outcome::Human);
    let only_prefill = Policy {
        enabled: true,
        prefill: true,
        ..Policy::default()
    };
    assert_eq!(run(it, a, b, &only_prefill), Outcome::Prefilled);
}

#[test]
fn class_precheck_new_entity_guard_gq13() {
    let pol = on();
    let stated = |d: &str, q: &str| verdict("already-answered", "new:Project", d, q, 0.95);
    let cases: Vec<(Value, bool)> = vec![
        (item("entity", &["Ravelstone blockers"], 1), false), // one document
        (
            {
                let mut i = item("entity", &["Ravelstone migration"], 4);
                i["task_phrase"] = json!("imperative");
                i
            },
            false,
        ), // a task phrase
        (
            {
                let mut i = item("entity", &["Ilse Okonkwo"], 3);
                i["person_like"] = json!(true);
                i
            },
            false,
        ), // a person's name
        (item("entity", &["FWX"], 6), false),                 // a short acronym
        (item("entity", &["FWXs"], 6), false),                // its plural
        (item("entity", &["Ravelstone"], 2), true),           // two documents, a name: allowed
        (item("entity", &["FERROWIND"], 3), true),            // a long capitalised name is no short acronym
    ];
    for (n, (it, auto)) in cases.iter().enumerate() {
        let a = stated(
            "mail-2031-08",
            "the five Ravelstone blockers each have one owner now",
        );
        let got = run(it, &a, &a.clone(), &pol);
        assert_eq!(got == Outcome::AutoResolved, *auto, "case {n}: {it} -> {got:?}");
        if !auto {
            assert_eq!(
                got,
                Outcome::Prefilled,
                "case {n}: a guarded item is still pre-filled"
            );
        }
    }
    assert!(
        short_acronym("QX", 5)
            && short_acronym("A2B", 5)
            && !short_acronym("Q", 5)
            && !short_acronym("Qx", 5)
    );
}

#[test]
fn class_precheck_quote_verification() {
    let d = docs();
    let yes = [
        (
            "design-2029-07",
            "\"Glimmerfen\" is our team's scheduling service - it replaces the cron hosts",
        ), // curly quotes, dash
        (
            "tk-2030-11",
            "The Quillmoss service keeps its rows in the quillmoss_rows table",
        ), // markdown, backticks
        (
            "ms-2031-01",
            "Orrin to retire the Brasswick queue. Brasswick was renamed",
        ), // across a line
        (
            "mail-2029-03",
            "Subject: Ferrowind cutover ... the ingestion service the Lumen team owns",
        ), // cut with ...
        ("chat-2030-05", "VESNA: DONE, THE KESTREL DASHBOARD IS LIVE"), // case
        (
            "mail-2031-08",
            "the five   Ravelstone blockers\neach have one owner",
        ), // whitespace
    ];
    for (doc, q) in yes {
        assert!(quote_in(&d[doc], q), "{doc}: {q}");
        // corpus growth: unrelated text before and after does not change the verdict
        let grown = format!(
            "{}\n\n{}\n\n{}",
            "Unrelated 2030 notes. ".repeat(200),
            d[doc],
            "Footer 2031. ".repeat(200)
        );
        assert!(quote_in(&grown, q), "grown {doc}: {q}");
    }
    let no = [
        (
            "design-2029-07",
            "Glimmerfen is the scheduling project of another team",
        ), // paraphrase
        ("tk-2030-11", "short"), // too short to mean anything
        (
            "ms-2031-01",
            "Brasswick was renamed ... Orrin to retire the Brasswick",
        ), // pieces out of order
        ("mail-2029-03", "Ferrowind is the billing service"), // a different claim
        ("chat-2030-05", "the Kestrel dashboard is not live"), // negated
        ("mail-2031-08", "the six Ravelstone blockers"), // a different number
    ];
    for (doc, q) in no {
        assert!(!quote_in(&d[doc], q), "{doc}: {q}");
    }
}

#[test]
fn class_precheck_answers_compare_by_meaning() {
    let same = [
        ("cfix:apply:3f2a", "cfix:apply"),
        ("new:Service", "NEW:service"),
        ("other: alias:known-x", "alias:known-x"),
        ("split:B=noise;A=new:Team", "split:a=new:team; b=noise"),
        ("noise", " Noise "),
        ("anchor:anchor:login:ilseok", "anchor:anchor:login:ilseok"),
    ];
    for (a, b) in same {
        assert_eq!(norm_answer(a), norm_answer(b), "{a} / {b}");
    }
    let differ = [
        ("cfix:apply", "cfix:keep"),
        ("new:Service", "new:Project"),
        ("alias:known-x", "alias:known-y"),
        ("split:a=noise;b=new:team", "split:a=new:team;b=noise"),
        ("noise", "new:Concept"),
        ("anchor:anchor:login:ilseok", "new:Person"),
    ];
    for (a, b) in differ {
        assert_ne!(norm_answer(a), norm_answer(b), "{a} / {b}");
    }
}

fn store_with(entities: &[(&str, &str, &str, &[&str])]) -> SqliteStore {
    let s = SqliteStore::memory().unwrap_or_else(|_| unreachable!());
    for (id, ty, name, aliases) in entities {
        let a: Vec<String> = aliases.iter().map(ToString::to_string).collect();
        s.add_entity(id, ty, name, &a).unwrap_or_else(|_| unreachable!());
    }
    s
}

#[test]
fn class_split_answer_is_per_member() {
    let s = store_with(&[
        ("ilseok", "Person", "Ilse Okonkwo", &["Ilse Okonkwo"]),
        ("ferrowind", "Service", "Ferrowind", &["Ferrowind"]),
    ]);
    let entry = json!({"members": ["Ilse / Ferrowind", "Ilse", "Ferrowind ingest", "FW", "Ferrowind 2030", "fw team"],
                       "head": "Ilse / Ferrowind", "choices": {"Split": "split"}});
    let ok = [
        "Ilse = Ilse Okonkwo; Ferrowind ingest = ferrowind",
        "ilse = alias:ilseok; FW = noise",
        "Ferrowind 2030 = alias:ferrowind; fw team = new:Team",
        "Ilse=Ilse Okonkwo;Ilse / Ferrowind=noise",
        "FW = noise; fw team = noise; Ilse = ilseok",
        "Ferrowind ingest = new:Service; Ferrowind 2030 = ferrowind",
    ];
    for t in ok {
        let d = tks_triage::bulk::interpret_pack_answer(&s, &entry, Some(&json!("Split")), Some(t))
            .unwrap_or_else(|e| panic!("{t}: {e:?}"));
        assert_eq!(d["action"], "split", "{t}");
        assert!(d["parts"].as_array().is_some_and(|p| p.len() >= 2), "{t}: {d}");
    }
    let bad = [
        "Ilse = Ilse Okonkwo",                         // one part only
        "Ilse = ilseok; Orrin = noise",                // Orrin is not a member
        "Ilse ilseok; FW noise",                       // no `=`
        "",                                            // nothing
        "Ilse = nobody-known; FW = noise",             // an unknown entity
        "Ferrowind ingest = ; Ferrowind 2030 = noise", // an empty answer
    ];
    for t in bad {
        assert!(
            tks_triage::bulk::interpret_pack_answer(&s, &entry, Some(&json!("Split")), Some(t)).is_err(),
            "{t}"
        );
    }
    // alias of another entity: the text names it; an unknown name is refused
    let e2 = json!({"members": ["Ferowind"], "head": "Ferowind", "choices": {"Other": "alias:"}});
    let d = tks_triage::bulk::interpret_pack_answer(&s, &e2, Some(&json!("Other")), Some("Ferrowind"))
        .unwrap_or_else(|e| panic!("{e:?}"));
    assert_eq!(d["entity_id"], "ferrowind");
    assert!(
        tks_triage::bulk::interpret_pack_answer(&s, &e2, Some(&json!("Other")), Some("Brasswick")).is_err()
    );
}

/// PC-5: every pre-filled item shows the LOWER of the two judges' confidences before key `a` takes it; a pre-fill written before PC-5
/// (no number) shows exactly the old text; nothing else of the question moves.
#[test]
#[allow(clippy::too_many_lines, clippy::many_single_char_names)] // the table of cases
fn class_prefill_shows_the_lower_judge_confidence() {
    use crate::pack::apply_prefill;
    use crate::precheck::lower_confidence;
    use serde_json::Map;
    // (judge a, judge b, shown) over six evidence kinds: mail, ticket, meeting, design, chat, table
    let cases: [(f64, f64, &str, &str, &str); 6] = [
        (
            0.45,
            0.55,
            "0.45",
            "mail-2029-03",
            "Ferrowind is the ingestion service the Lumen team owns.",
        ),
        (
            0.85,
            0.6,
            "0.60",
            "tk-2030-11",
            "The **Quillmoss** service keeps its rows",
        ),
        (
            0.78,
            0.78,
            "0.78",
            "ms-2031-01",
            "Brasswick was renamed Tidecall in 2030.",
        ),
        (
            0.97,
            0.999,
            "0.97",
            "design-2029-07",
            "is our team’s scheduling service",
        ),
        (1.0, 0.8, "0.80", "chat-2030-05", "the Kestrel dashboard is live"),
        (
            0.704,
            0.9,
            "0.70",
            "tbl-2031-02",
            "| 1 | Ravelstone blockers | 5 | orrin |",
        ),
    ];
    for (i, (ca, cb, shown, doc, quote)) in cases.iter().enumerate() {
        let a = json!({"confidence": ca});
        let b = json!({"confidence": cb});
        let c = lower_confidence(Some(&a), Some(&b));
        assert_eq!(c, lower_confidence(Some(&b), Some(&a)), "order does not matter");
        let pf = json!({"fingerprint": "fp", "answer": "noise", "label": "Noise / ignore", "why": "both judges agree",
                        "quotes": [{"doc_id": doc, "quote": quote}], "confidence": c});
        let mut q = Map::new();
        q.insert("text".into(), json!(format!("Group {i} of names.")));
        q.insert("choices".into(), json!(["Noise / ignore", "Skip"]));
        let mut keys = Map::new();
        let mut entry = json!({"choices": [{"label": "Noise / ignore", "answer": "noise"}]});
        apply_prefill(&mut q, &mut keys, &mut entry, &pf, "fp");
        let t = q["text"].as_str().unwrap();
        assert!(
            t.starts_with(&format!(
                "Pre-check: Noise / ignore (lower judge confidence {shown}; evidence: {doc}: "
            )),
            "{i}: {t}"
        );
        assert!(t.ends_with(&format!(". Group {i} of names.")), "{t}");
        assert_eq!(keys["a"], "Noise / ignore");
        assert_eq!(
            q["precheck"]["confidence"]
                .as_f64()
                .map(|x| format!("{x:.2}"))
                .as_deref(),
            Some(*shown)
        );
    }
    // a missing judge or number counts as 0; out-of-range numbers are clamped
    assert_eq!(
        lower_confidence(Some(&json!({"confidence": 0.9})), None),
        json!(0.0)
    );
    assert_eq!(
        lower_confidence(Some(&json!({})), Some(&json!({"confidence": 0.9}))),
        json!(0.0)
    );
    assert_eq!(
        lower_confidence(
            Some(&json!({"confidence": 1.7})),
            Some(&json!({"confidence": 1.2}))
        ),
        json!(1.0)
    );
    // near miss: a pre-fill written before PC-5 shows the old text byte for byte (no confidence key in the question either)
    for with_quotes in [true, false] {
        let quotes = if with_quotes {
            json!([{"doc_id": "mail-2029-03", "quote": "Ferrowind is the ingestion service"}])
        } else {
            json!([])
        };
        let pf = json!({"fingerprint": "fp", "answer": "noise", "label": "Noise / ignore", "why": "w", "quotes": quotes});
        let mut q = Map::new();
        q.insert("text".into(), json!("Body."));
        let mut keys = Map::new();
        let mut entry = json!({});
        apply_prefill(&mut q, &mut keys, &mut entry, &pf, "fp");
        let want = if with_quotes {
            "Pre-check: Noise / ignore (evidence: mail-2029-03: \"Ferrowind is the ingestion service\"). Body."
        } else {
            "Pre-check: Noise / ignore. Body."
        };
        assert_eq!(q["text"], want);
        assert!(q["precheck"].get("confidence").is_none());
    }
    // near miss: an item changed since its pre-fill shows nothing
    let pf = json!({"fingerprint": "old", "answer": "noise", "label": "Noise / ignore", "confidence": 0.5, "quotes": []});
    let mut q = Map::new();
    q.insert("text".into(), json!("Body."));
    let mut keys = Map::new();
    let mut entry = json!({});
    apply_prefill(&mut q, &mut keys, &mut entry, &pf, "new");
    assert_eq!(q["text"], "Body.");
    assert!(keys.is_empty() && q.get("precheck").is_none());
}

/// PF-1: a pre-filled split whose members a judge answered with the item's provisional anchor is STORED as it runs: the first such
/// member creates the anchor's entity (`new:<Type>:<id>`, as a whole-answer promotion does), every later one is `alias:<id>` of it,
/// other parts are kept as written; pressing it creates that one entity with every anchored member as an alias.
#[test]
#[allow(clippy::too_many_lines, clippy::type_complexity)] // the table of cases
fn class_split_anchor_answer_is_stored_as_it_runs() {
    use crate::precheck::pack_form;
    // (anchor type, anchor name, its kind, members, judge answer, stored form)
    let cases: [(&str, &str, &str, &[&str], &str, &str); 7] = [
        (
            "Service",
            "Quillmoss",
            "service_name",
            &["Quillmoss", "quill moss", "quill moss CR"],
            "split:Quillmoss=anchor:anchor:service_name:quillmoss;quill moss=anchor:anchor:service_name:quillmoss;quill moss CR=noise",
            "split:Quillmoss=new:Service:quillmoss;quill moss=alias:quillmoss;quill moss CR=noise",
        ),
        (
            "Service",
            "Glimmerfen",
            "service_name",
            &["glimmer fen ticket 2030", "Glimmerfen", "glimmer fen"],
            "split:glimmer fen ticket 2030=noise;Glimmerfen=anchor:anchor:service_name:glimmerfen;glimmer fen=anchor:anchor:service_name:glimmerfen",
            "split:glimmer fen ticket 2030=noise;Glimmerfen=new:Service:glimmerfen;glimmer fen=alias:glimmerfen",
        ),
        (
            "Project",
            "Tidecall",
            "acronym",
            &["TC", "Tidecall", "tide call 2031"],
            "split:TC=anchor:anchor:acronym:tc;Tidecall=anchor:anchor:acronym:tc;tide call 2031=new:Concept",
            "split:TC=new:Project:tidecall;Tidecall=alias:tidecall;tide call 2031=new:Concept",
        ),
        (
            "Service",
            "Brasswick",
            "service_name",
            &["Brasswick", "brass wick", "BrassWick"],
            "split:Brasswick=anchor:anchor:service_name:brasswick;brass wick=anchor:anchor:service_name:brasswick;BrassWick=anchor:anchor:service_name:brasswick",
            "split:Brasswick=new:Service:brasswick;brass wick=alias:brasswick;BrassWick=alias:brasswick",
        ),
        (
            "Team",
            "Kestrel Crew",
            "team_name",
            &["Kestrel Crew", "kestrel crew 2029", "Ferrowind"],
            "split:Kestrel Crew=anchor:anchor:team_name:kestrel-crew;kestrel crew 2029=anchor:anchor:team_name:kestrel-crew;Ferrowind=alias:ferrowind",
            "split:Kestrel Crew=new:Team:kestrel-crew;kestrel crew 2029=alias:kestrel-crew;Ferrowind=alias:ferrowind",
        ),
        // near miss: only one member names the anchor (no alias appears), the other is a new entity of its own
        (
            "Service",
            "Ravelstone",
            "service_name",
            &["Ravelstone", "ravel stone desk"],
            "split:Ravelstone=anchor:anchor:service_name:ravelstone;ravel stone desk=new:Service",
            "split:Ravelstone=new:Service:ravelstone;ravel stone desk=new:Service",
        ),
        // near miss: no anchor part at all: stored exactly as answered
        (
            "Service",
            "Lumen",
            "service_name",
            &["Lumen", "lumen 2030"],
            "split:Lumen=alias:ferrowind;lumen 2030=noise",
            "split:Lumen=alias:ferrowind;lumen 2030=noise",
        ),
    ];
    for (ty, name, kind, members, judged, stored) in cases {
        let s = store_with(&[("ferrowind", "Service", "Ferrowind", &["Ferrowind"])]);
        let slug = tks_triage::slugify(name);
        let item = json!({"key": "k", "kind": "entity", "members": members, "head": members[0],
                          "anchor": {"type": ty, "name": name, "kind": kind, "entity_id": format!("anchor:{kind}:{slug}")}});
        let form = pack_form(&s, &item, judged).unwrap_or_else(|e| panic!("{judged}: {e:?}"));
        assert_eq!(form, stored, "{judged}");
        // pressing the stored form: the anchor becomes ONE entity, every anchored member resolves to it, nothing fails
        let dir = tempfile::tempdir().unwrap_or_else(|_| unreachable!());
        let entry =
            json!({"members": members, "head": members[0], "type_guess": ty, "choices": {"Pre-check": form}});
        let before = s
            .query("SELECT entity_id FROM entities", &[])
            .unwrap_or_default()
            .len();
        let mut out = Vec::new();
        let r = tks_triage::bulk::apply_pack(
            &s,
            &[("q0".to_string(), entry)],
            &json!({"q0": "Pre-check"}),
            &tks_triage::bulk::ApplyOpts {
                log_dir: Some(dir.path()),
                actor: Some("t"),
                ..tks_triage::bulk::ApplyOpts::default()
            },
            &mut out,
        )
        .unwrap_or_else(|_| unreachable!());
        assert!(r.errors.is_empty(), "{stored}: {:?}", r.errors);
        let made = s
            .query("SELECT entity_id FROM entities", &[])
            .unwrap_or_default()
            .len()
            - before;
        let anchored: Vec<&str> = judged
            .trim_start_matches("split:")
            .split(';')
            .filter_map(|p| p.split_once('='))
            .filter(|(_, a)| a.starts_with("anchor:"))
            .map(|(m, _)| m)
            .collect();
        let others_new = judged.matches("=new:").count();
        assert_eq!(made, usize::from(!anchored.is_empty()) + others_new, "{stored}");
        for m in anchored {
            assert_eq!(
                s.resolve_entity(m).unwrap_or_default().as_deref(),
                Some(slug.as_str()),
                "{stored}: {m}"
            );
        }
    }
    // a whole (not split) anchor answer is unchanged: `new:<Type>:<id>`
    let s = store_with(&[]);
    let item = json!({"members": ["Quillmoss"], "head": "Quillmoss",
                      "anchor": {"type": "Service", "name": "Quillmoss", "kind": "service_name", "entity_id": "anchor:service_name:quillmoss"}});
    assert_eq!(
        pack_form(&s, &item, "anchor:anchor:service_name:quillmoss").unwrap_or_default(),
        "new:Service:quillmoss"
    );
}

/// One run file for [`crate::precheck::restore_judged`]: `items` `(key, outcome)`, an optional `judged_marks` record
/// `(key, before, after)`, its prepared file's name, undone / dry run.
fn run_file(
    id: &str,
    items: &[(&str, &str)],
    record: Option<&[(&str, Option<&str>, &str)]>,
    undone: bool,
    dry: bool,
) -> Value {
    let mut r = json!({"run": id, "dry_run": dry, "undone": if undone { json!(true) } else { Value::Null },
                       "prepared": format!("/elsewhere/precheck/prepared-{id}.json"),
                       "items": items.iter().map(|(k, o)| json!({"key": k, "outcome": o})).collect::<Vec<_>>()});
    if let Some(rec) = record {
        r[crate::precheck::JUDGED_MARKS] = rec
            .iter()
            .map(|(k, b, a)| ((*k).to_string(), json!({"before": b, "after": a})))
            .collect::<serde_json::Map<String, Value>>()
            .into();
    }
    r
}

/// Q3-7 (debt5 D5-5): `precheck undo RUN --restore` puts each item's judged mark back to what it was before the run and keeps every
/// mark the run did not change: an item new to the run (removed), one an earlier run had judged under another fingerprint (put back),
/// one judged under the same fingerprint (kept), an `unjudged` item (kept), one judged again by a later run (kept); run files without a
/// record (written before debt5) are read through the prepared files of the run and of the earlier runs, and an unknown earlier mark
/// is removed as plain undo does. Near misses: a dry run and an item the record does not name change nothing; an undone earlier run
/// does not count. Corpus growth: unrelated runs and marks around it change neither the answer nor their own marks.
#[test]
#[allow(clippy::too_many_lines)] // the table of cases
fn class_precheck_undo_restores_only_the_marks_it_changed() {
    use crate::precheck::restore_judged;
    type Fps = BTreeMap<String, BTreeMap<String, String>>;
    let fps_of = |m: &[(&str, &[(&str, &str)])]| -> Fps {
        m.iter()
            .map(|(run, kv)| {
                (
                    format!("/elsewhere/precheck/prepared-{run}.json"),
                    kv.iter()
                        .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
                        .collect(),
                )
            })
            .collect()
    };
    // (name, earlier runs, the run, later runs, prepared fingerprints, judged now, want restored [(key, mark)], want skipped [(key, why)], judged after)
    #[allow(clippy::type_complexity)]
    let cases: Vec<(
        &str,
        Vec<Value>,
        Value,
        Vec<Value>,
        Fps,
        Vec<(&str, &str)>,
        Vec<(&str, Option<&str>)>,
        Vec<(&str, &str)>,
        Vec<(&str, &str)>,
    )> = vec![
        (
            "new item (mail 2029)",
            vec![],
            run_file(
                "pc-2029a",
                &[("ferrowind", "prefilled")],
                Some(&[("ferrowind", None, "fw1")]),
                false,
                false,
            ),
            vec![],
            Fps::new(),
            vec![("ferrowind", "fw1")],
            vec![("ferrowind", None)],
            vec![],
            vec![],
        ),
        (
            "re-judged under a new fingerprint (ticket 2030)",
            vec![run_file(
                "pc-2030a",
                &[("quillmoss", "human")],
                Some(&[("quillmoss", None, "qm1")]),
                false,
                false,
            )],
            run_file(
                "pc-2030b",
                &[("quillmoss", "prefilled")],
                Some(&[("quillmoss", Some("qm1"), "qm2")]),
                false,
                false,
            ),
            vec![],
            Fps::new(),
            vec![("quillmoss", "qm2")],
            vec![("quillmoss", Some("qm1"))],
            vec![],
            vec![("quillmoss", "qm1")],
        ),
        (
            "re-judged, unchanged (meeting 2031)",
            vec![],
            run_file(
                "pc-2031a",
                &[("brasswick", "auto_resolved")],
                Some(&[("brasswick", Some("bw1"), "bw1")]),
                false,
                false,
            ),
            vec![],
            Fps::new(),
            vec![("brasswick", "bw1")],
            vec![],
            vec![("brasswick", "this run did not change its mark")],
            vec![("brasswick", "bw1")],
        ),
        (
            "unjudged in the run (design 2029)",
            vec![],
            run_file("pc-2029b", &[("glimmerfen", "unjudged")], Some(&[]), false, false),
            vec![],
            Fps::new(),
            vec![("glimmerfen", "gf0")],
            vec![],
            vec![("glimmerfen", "not judged by this run")],
            vec![("glimmerfen", "gf0")],
        ),
        (
            "judged again by a later run (chat 2030)",
            vec![],
            run_file(
                "pc-2030c",
                &[("kestrel", "prefilled")],
                Some(&[("kestrel", None, "ks1")]),
                false,
                false,
            ),
            vec![run_file(
                "pc-2030d",
                &[("kestrel", "human")],
                Some(&[("kestrel", Some("ks1"), "ks2")]),
                false,
                false,
            )],
            Fps::new(),
            vec![("kestrel", "ks2")],
            vec![],
            vec![("kestrel", "judged again since this run")],
            vec![("kestrel", "ks2")],
        ),
        (
            "old run, earlier run's prepared file (table 2031)",
            vec![run_file(
                "pc-2031b",
                &[("ravelstone", "human")],
                None,
                false,
                false,
            )],
            run_file("pc-2031c", &[("ravelstone", "prefilled")], None, false, false),
            vec![],
            fps_of(&[
                ("pc-2031b", &[("ravelstone", "rv1")]),
                ("pc-2031c", &[("ravelstone", "rv2")]),
            ]),
            vec![("ravelstone", "rv2")],
            vec![("ravelstone", Some("rv1"))],
            vec![],
            vec![("ravelstone", "rv1")],
        ),
        (
            "old run, same fingerprint as the earlier run (mail 2030)",
            vec![run_file(
                "pc-2030e",
                &[("tidecall", "prefilled")],
                None,
                false,
                false,
            )],
            run_file("pc-2030f", &[("tidecall", "prefilled")], None, false, false),
            vec![],
            fps_of(&[
                ("pc-2030e", &[("tidecall", "tc1")]),
                ("pc-2030f", &[("tidecall", "tc1")]),
            ]),
            vec![("tidecall", "tc1")],
            vec![],
            vec![("tidecall", "this run did not change its mark")],
            vec![("tidecall", "tc1")],
        ),
        (
            "old run, no earlier run (ticket 2029)",
            vec![],
            run_file("pc-2029c", &[("lumenhall", "human")], None, false, false),
            vec![],
            fps_of(&[("pc-2029c", &[("lumenhall", "lh1")])]),
            vec![("lumenhall", "lh1")],
            vec![("lumenhall", None)],
            vec![],
            vec![],
        ),
        (
            "old run, earlier prepared file gone (meeting 2030)",
            vec![run_file(
                "pc-2030g",
                &[("orrinway", "prefilled")],
                None,
                false,
                false,
            )],
            run_file("pc-2030h", &[("orrinway", "prefilled")], None, false, false),
            vec![],
            fps_of(&[("pc-2030h", &[("orrinway", "ow2")])]),
            vec![("orrinway", "ow2")],
            vec![("orrinway", None)],
            vec![],
            vec![],
        ),
        (
            "old run, own prepared file gone, a later run judged it (chat 2031)",
            vec![],
            run_file("pc-2031d", &[("vesnapoint", "prefilled")], None, false, false),
            vec![run_file(
                "pc-2031e",
                &[("vesnapoint", "prefilled")],
                None,
                false,
                false,
            )],
            Fps::new(),
            vec![("vesnapoint", "vp9")],
            vec![],
            vec![("vesnapoint", "judged again since this run")],
            vec![("vesnapoint", "vp9")],
        ),
        (
            "old run, own prepared file gone, earlier mark the same (mail 2029)",
            vec![run_file(
                "pc-2029d",
                &[("marrowfield", "human")],
                None,
                false,
                false,
            )],
            run_file("pc-2029e", &[("marrowfield", "prefilled")], None, false, false),
            vec![],
            fps_of(&[("pc-2029d", &[("marrowfield", "mf1")])]),
            vec![("marrowfield", "mf1")],
            vec![],
            vec![("marrowfield", "this run did not change its mark")],
            vec![("marrowfield", "mf1")],
        ),
        (
            "old run, own prepared file gone, earlier mark another (meeting 2031)",
            vec![run_file(
                "pc-2031j",
                &[("sablecourt", "human")],
                None,
                false,
                false,
            )],
            run_file("pc-2031k", &[("sablecourt", "prefilled")], None, false, false),
            vec![],
            fps_of(&[("pc-2031j", &[("sablecourt", "sc1")])]),
            vec![("sablecourt", "sc2")],
            vec![("sablecourt", Some("sc1"))],
            vec![],
            vec![("sablecourt", "sc1")],
        ),
        // near misses
        (
            "near miss: an undone earlier run does not count (design 2031)",
            vec![run_file(
                "pc-2031f",
                &[("cobblemere", "prefilled")],
                None,
                true,
                false,
            )],
            run_file("pc-2031g", &[("cobblemere", "prefilled")], None, false, false),
            vec![],
            fps_of(&[
                ("pc-2031f", &[("cobblemere", "cm1")]),
                ("pc-2031g", &[("cobblemere", "cm2")]),
            ]),
            vec![("cobblemere", "cm2")],
            vec![("cobblemere", None)],
            vec![],
            vec![],
        ),
        (
            "near miss: a dry run (mail 2031)",
            vec![],
            run_file("pc-2031h", &[("ashgrove", "prefilled")], None, false, true),
            vec![],
            Fps::new(),
            vec![("ashgrove", "ag0")],
            vec![],
            vec![("ashgrove", "not judged by this run")],
            vec![("ashgrove", "ag0")],
        ),
        (
            "near miss: a key the record does not name (ticket 2031)",
            vec![],
            run_file("pc-2031i", &[("pellucid", "human")], Some(&[]), false, false),
            vec![],
            Fps::new(),
            vec![("pellucid", "pl0")],
            vec![],
            vec![("pellucid", "not judged by this run")],
            vec![("pellucid", "pl0")],
        ),
    ];
    assert!(cases.len() >= 6);
    for (name, earlier, run, later, fps, now, want_r, want_s, after) in &cases {
        for growth in [0usize, 3, 25] {
            // unrelated runs and marks: other keys, before and after the run
            let noise = |i: usize| {
                let k = format!("unrelated-{i}");
                run_file(
                    &format!("pc-2029n{i}"),
                    &[(&k, "prefilled")],
                    Some(&[(&k, None, "zz")]),
                    false,
                    false,
                )
            };
            let (mut e, mut l) = (earlier.clone(), later.clone());
            for i in 0..growth {
                if i % 2 == 0 {
                    e.insert(0, noise(i));
                } else {
                    l.push(noise(i));
                }
            }
            let mut judged: serde_json::Map<String, Value> =
                now.iter().map(|(k, v)| ((*k).to_string(), json!(v))).collect();
            for i in 0..growth {
                judged.insert(format!("unrelated-{i}"), json!("zz"));
            }
            let fp = |r: &Value| fps.get(r["prepared"].as_str().unwrap_or("")).cloned();
            let (restored, skipped) = restore_judged(run, &e, &l, &fp, &mut judged);
            let got_r: Vec<(String, Option<String>)> = restored
                .iter()
                .map(|v| {
                    (
                        v["key"].as_str().unwrap().to_string(),
                        v["mark"].as_str().map(str::to_string),
                    )
                })
                .collect();
            let want: Vec<(String, Option<String>)> = want_r
                .iter()
                .map(|(k, m)| ((*k).to_string(), m.map(str::to_string)))
                .collect();
            assert_eq!(got_r, want, "{name} (+{growth}): restored");
            let got_s: Vec<(String, String)> = skipped
                .iter()
                .map(|v| {
                    (
                        v["key"].as_str().unwrap().to_string(),
                        v["why"].as_str().unwrap().to_string(),
                    )
                })
                .collect();
            let want: Vec<(String, String)> = want_s
                .iter()
                .map(|(k, w)| ((*k).to_string(), (*w).to_string()))
                .collect();
            assert_eq!(got_s, want, "{name} (+{growth}): skipped");
            let mine: BTreeMap<String, String> = judged
                .iter()
                .filter(|(k, _)| !k.starts_with("unrelated-"))
                .map(|(k, v)| (k.clone(), v.as_str().unwrap().to_string()))
                .collect();
            let want: BTreeMap<String, String> = after
                .iter()
                .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
                .collect();
            assert_eq!(mine, want, "{name} (+{growth}): judged after");
            assert_eq!(
                judged.len() - mine.len(),
                growth,
                "{name}: an unrelated mark moved"
            );
        }
    }
    // the unknown-before entry says it was removed as plain undo does
    let run = &cases[8].2;
    let mut j = serde_json::Map::new();
    j.insert("orrinway".into(), json!("ow2"));
    let fp = |r: &Value| cases[8].4.get(r["prepared"].as_str().unwrap_or("")).cloned();
    let (r, _) = restore_judged(run, &cases[8].1, &[], &fp, &mut j);
    assert!(
        r[0]["why"].as_str().is_some_and(|w| w.contains("plain undo")),
        "{r:?}"
    );
}
