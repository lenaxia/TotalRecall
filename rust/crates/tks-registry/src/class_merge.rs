//! ED-2 class test (ent-dupes): `merge` binds every row of the source to the target (commitment owner / subject / project,
//! staged subject / object, clarification suggestions, confirmed facts on either side, with the ids a rebuild gives them), moves
//! every form of the source, leaves every other entity's rows alone, and `undo` restores the state byte for byte; the replay is
//! idempotent and re-applies the registry part after a re-seed.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use crate::merge::{self, MergeRequest};
use serde_json::{Value, json};
use tks_store::statedump::dump_text;
use tks_store::{OpenMode, SqliteStore, Store, row_str};

const NOW: &str = "2030-03-01T00:00:00Z";

fn mem() -> SqliteStore {
    SqliteStore::open(":memory:", OpenMode::ReadWrite, NOW).expect("open")
}

fn entity(s: &dyn Store, id: &str, ty: &str, name: &str, aliases: &[&str]) {
    let mut al: Vec<String> = aliases.iter().map(|a| (*a).to_string()).collect();
    al.push(id.to_string());
    al.push(name.to_string());
    s.add_entity(id, ty, name, &al).unwrap();
}

fn fact(subject: &str, object: &str, obj_entity: bool, doc: &str, day: &str, quote: &str) -> Value {
    json!({"subject": subject, "predicate": "uses", "qualifiers": {}, "object": object,
           "object_entity_id": if obj_entity { json!(object) } else { Value::Null },
           "valid_from": day, "valid_to": null, "observed_at": day, "ingested_at": format!("{day}T00:00:00Z"),
           "assertion_mode": "OBSERVATION", "time_resolution": "DEFAULTED_TO_OBSERVED", "source_fidelity": "STT_SUMMARY",
           "source_doc": doc, "source_spans": [quote], "extractor_ver": "poc-2", "supersedes": null,
           "date_basis": null, "date_confidence": null})
}

fn commitment(s: &dyn Store, id: &str, col: &str, eid: &str, doc: &str, text: &str) {
    s.execute(
        &format!(
            "INSERT INTO commitments(rec_id, kind, text, status, source_doc, observed_at, quote, extractor_ver, {col}) \
             VALUES (?, 'action', ?, 'open', ?, '2030-01-02', ?, 'x', ?)"
        ),
        &[json!(id), json!(text), json!(doc), json!(text), json!(eid)],
    )
    .unwrap();
}

fn staged(s: &dyn Store, id: &str, col: &str, eid: &str, doc: &str) {
    s.execute(
        &format!(
            "INSERT INTO staged_facts(fact_id, claim_key, subject, predicate, qualifiers_json, slot_key, object, observed_at, \
             ingested_at, assertion_mode, time_resolution, source_fidelity, source_doc, extractor_ver, status, {col}) \
             VALUES (?, ?, 'x', 'uses', '[]', 'x|uses|', 'y', '2030-01-02', '2030-01-02T00:00:00Z', 'OBSERVATION', \
             'DEFAULTED_TO_OBSERVED', 'STT_SUMMARY', ?, 'x', 'open', ?)"
        ),
        &[json!(id), json!(id), json!(doc), json!(eid)],
    )
    .unwrap();
}

fn clar(s: &dyn Store, id: &str, surface: &str, eid: &str) {
    s.execute(
        "INSERT INTO clarifications(id, surface, first_doc, status, suggested_entity_id) VALUES (?, ?, 'd', 'open', ?)",
        &[json!(id), json!(surface), json!(eid)],
    )
    .unwrap();
}

/// The rows of one variant: (doc, how the row binds `eid`). Every variant is written for the source AND for a bystander.
fn rows(s: &dyn Store, eid: &str, tag: &str) {
    let docs = [
        "em-20290114-01.md",
        "tk-20290302-04.md",
        "ms-20300610-02.md",
        "sl-20301111-07.md",
        "bu-20310105-01.md",
        "ms-20310420-03.md",
        "tk-20311201-02.md",
    ];
    commitment(
        s,
        &format!("{tag}-c1"),
        "owner_entity_id",
        eid,
        docs[0],
        "Halden to send the ledger report",
    );
    commitment(
        s,
        &format!("{tag}-c2"),
        "subject_entity_id",
        eid,
        docs[1],
        "the ledger cutover moves to March",
    );
    commitment(
        s,
        &format!("{tag}-c3"),
        "project_entity_id",
        eid,
        docs[2],
        "close out the ledger migration",
    );
    staged(s, &format!("{tag}-s1"), "subject_entity_id", eid, docs[3]);
    staged(s, &format!("{tag}-s2"), "object_entity_id", eid, docs[4]);
    clar(s, &format!("{tag}-q1"), &format!("{tag} ledger thing"), eid);
    assert!(
        s.ingest_fact(&fact(
            eid,
            "quorra",
            true,
            docs[5],
            "2031-04-20",
            "the ledger uses Quorra"
        ))
        .unwrap()
    );
    assert!(
        s.ingest_fact(&fact(
            "quorra",
            eid,
            true,
            docs[6],
            "2031-12-01",
            "Quorra uses the ledger"
        ))
        .unwrap()
    );
}

fn setup(grow: usize) -> SqliteStore {
    setup_with(grow, false)
}

/// `bare`: the source's alias rows hold neither its name nor its id (a seed entry without them; the merge still moves both).
fn setup_with(grow: usize, bare: bool) -> SqliteStore {
    let s = mem();
    entity(&s, "halden-ledger", "Service", "HLS", &["Halden Ledger"]);
    if bare {
        s.add_entity(
            "haldenledgerservice",
            "Service",
            "HaldenLedgerService",
            &["HLS pipeline".to_string()],
        )
        .unwrap();
    } else {
        entity(
            &s,
            "haldenledgerservice",
            "Service",
            "HaldenLedgerService",
            &["HLS pipeline"],
        );
    }
    entity(&s, "pellmar-queue", "Service", "Pellmar Queue", &["PMQ"]);
    entity(&s, "quorra", "Service", "Quorra", &[]);
    rows(&s, "haldenledgerservice", "src");
    rows(&s, "pellmar-queue", "by");
    for i in 0..grow {
        let e = format!("zentrix-{i}");
        entity(&s, &e, "Concept", &format!("Zentrix Widget {i}"), &[]);
        rows(&s, &e, &format!("g{i}"));
    }
    s
}

fn count(s: &dyn Store, sql: &str, eid: &str) -> i64 {
    s.query(sql, &[json!(eid)]).unwrap()[0]
        .get("n")
        .and_then(Value::as_i64)
        .unwrap()
}

const BOUND: &str = "SELECT (SELECT COUNT(*) FROM commitments WHERE owner_entity_id=?1 OR subject_entity_id=?1 OR project_entity_id=?1) \
    + (SELECT COUNT(*) FROM staged_facts WHERE subject_entity_id=?1 OR object_entity_id=?1) \
    + (SELECT COUNT(*) FROM clarifications WHERE suggested_entity_id=?1) \
    + (SELECT COUNT(*) FROM facts WHERE subject=?1 OR object_entity_id=?1) AS n";

fn req<'a>(from: &'a str, into: &'a str, dry: bool) -> MergeRequest<'a> {
    MergeRequest {
        from,
        into,
        reason: "HaldenLedgerService is the pipeline name of HLS",
        evidence: vec![],
        dry_run: dry,
    }
}

fn check(grow: usize) {
    let s = setup(grow);
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("registry_log.jsonl");
    let before = dump_text(&s).unwrap();
    let by_before = count(&s, BOUND, "pellmar-queue");
    assert_eq!(count(&s, BOUND, "haldenledgerservice"), 8);
    let d = merge::apply(&s, &log, &req("haldenledgerservice", "halden-ledger", true)).unwrap();
    assert_eq!(dump_text(&s).unwrap(), before, "a dry run wrote");
    assert_eq!(d["facts"], json!(2), "{d}");
    let out = merge::apply(&s, &log, &req("haldenledgerservice", "halden-ledger", false)).unwrap();
    assert_eq!(out["rows"], d["rows"]);
    // the source is gone, every form of it names the target, every row followed, the bystander kept every row
    assert!(s.entity_type("haldenledgerservice").unwrap().is_none());
    for f in ["HaldenLedgerService", "haldenledgerservice", "HLS pipeline"] {
        assert_eq!(
            s.resolve_entity(f).unwrap().as_deref(),
            Some("halden-ledger"),
            "{f}"
        );
    }
    assert_eq!(count(&s, BOUND, "haldenledgerservice"), 0);
    assert_eq!(count(&s, BOUND, "halden-ledger"), 8);
    assert_eq!(
        count(&s, BOUND, "pellmar-queue"),
        by_before,
        "a bystander's row moved"
    );
    // a moved fact has the id the rebuild gives it (the same candidate ingested with the target)
    let t = mem();
    entity(&t, "halden-ledger", "Service", "HLS", &[]);
    assert!(
        t.ingest_fact(&fact(
            "halden-ledger",
            "quorra",
            true,
            "ms-20310420-03.md",
            "2031-04-20",
            "the ledger uses Quorra"
        ))
        .unwrap()
    );
    let want = row_str(&t.query("SELECT fact_id FROM facts", &[]).unwrap()[0], "fact_id")
        .unwrap()
        .to_string();
    assert_eq!(
        count(&s, "SELECT COUNT(*) AS n FROM facts WHERE fact_id=?", &want),
        1
    );
    // the replay: a re-seed re-creates the source with its seed aliases; the merge event moves them again, twice is once
    let ev =
        tks_core::json::parse_str(std::fs::read_to_string(&log).unwrap().lines().last().unwrap()).unwrap();
    let after = dump_text(&s).unwrap();
    entity(
        &s,
        "haldenledgerservice",
        "Service",
        "HaldenLedgerService",
        &["HLS pipeline"],
    );
    merge::apply_merge(&s, ev.as_object().unwrap()).unwrap();
    merge::apply_merge(&s, ev.as_object().unwrap()).unwrap();
    assert_eq!(dump_text(&s).unwrap(), after, "the replay is not idempotent");
    // undo: the state before, byte for byte
    merge::undo(&s, &log, out["merge_id"].as_str().unwrap(), false).unwrap();
    assert_eq!(
        dump_text(&s).unwrap(),
        before,
        "merge undo did not restore the state"
    );
}

#[test]
fn class_merge_moves_every_row_and_undo_restores() {
    check(0);
}

#[test]
fn class_merge_moves_every_row_and_undo_restores_as_the_corpus_grows() {
    check(30);
}

#[test]
fn class_merge_refuses_what_is_not_one_thing() {
    let s = setup(0);
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("registry_log.jsonl");
    entity(&s, "halden-crew", "Team", "Halden Crew", &[]);
    let before = dump_text(&s).unwrap();
    for (from, into, reason, code) in [
        ("halden-ledger", "halden-ledger", "x", "INVALID_REQUEST"),
        ("halden-crew", "halden-ledger", "x", "INVALID_REQUEST"),
        ("nope-entity", "halden-ledger", "x", "NOT_FOUND"),
        ("haldenledgerservice", "nope-entity", "x", "NOT_FOUND"),
        ("haldenledgerservice", "halden-ledger", "  ", "INVALID_REQUEST"),
    ] {
        let r = MergeRequest {
            from,
            into,
            reason,
            evidence: vec![],
            dry_run: false,
        };
        let e = merge::apply(&s, &log, &r).unwrap_err();
        assert_eq!(e.code.as_str(), code, "{from} -> {into}: {}", e.message);
    }
    assert_eq!(dump_text(&s).unwrap(), before);
    assert!(!log.exists() || std::fs::read_to_string(&log).unwrap().is_empty());
}

/// A fact the target already holds under its own name (the same claim of the same document, extracted under both names) folds
/// into it: one row, as a rebuild would keep; the same duplicate that something references stays. Undo restores both.
#[test]
fn class_merge_folds_a_fact_the_target_already_holds() {
    for (doc, day, referenced) in [
        ("ms-20310420-03.md", "2031-04-20", false),
        ("tk-20291002-11.md", "2029-10-02", false),
        ("sl-20300815-04.md", "2030-08-15", true),
    ] {
        let s = setup(0);
        let dir = tempfile::tempdir().unwrap();
        let log = dir.path().join("registry_log.jsonl");
        assert!(
            s.ingest_fact(&fact("halden-ledger", "orvik", false, doc, day, "HLS uses orvik"))
                .unwrap()
        );
        assert!(
            s.ingest_fact(&fact(
                "haldenledgerservice",
                "orvik",
                false,
                doc,
                day,
                "HaldenLedgerService uses orvik"
            ))
            .unwrap()
        );
        let dup = row_str(
            &s.query(
                "SELECT fact_id FROM facts WHERE subject='haldenledgerservice' AND object='orvik'",
                &[],
            )
            .unwrap()[0],
            "fact_id",
        )
        .unwrap()
        .to_string();
        if referenced {
            s.execute(
                "INSERT INTO soft_links(fact_id, surface, entity_id, created_at) VALUES (?, 'orvik', 'quorra', ?)",
                &[json!(dup), json!(NOW)],
            )
            .unwrap();
        }
        let before = dump_text(&s).unwrap();
        let out = merge::apply(&s, &log, &req("haldenledgerservice", "halden-ledger", false)).unwrap();
        let n = count(&s, "SELECT COUNT(*) AS n FROM facts WHERE fact_id=?", &dup);
        if referenced {
            assert_eq!(n, 1, "{doc}: a referenced duplicate was folded");
            assert_eq!(out["facts_kept"].as_array().unwrap().len(), 1, "{out}");
        } else {
            assert_eq!(n, 0, "{doc}: the duplicate was not folded");
            assert_eq!(out["facts_folded"].as_array().unwrap().len(), 1, "{out}");
            assert_eq!(
                count(&s, "SELECT COUNT(*) AS n FROM facts WHERE object=?", "orvik"),
                1
            );
        }
        merge::undo(&s, &log, out["merge_id"].as_str().unwrap(), false).unwrap();
        assert_eq!(dump_text(&s).unwrap(), before, "{doc}: undo did not restore");
    }
}

fn fid(s: &dyn Store, doc: &str) -> String {
    row_str(
        &s.query("SELECT fact_id FROM facts WHERE source_doc=?", &[json!(doc)])
            .unwrap()[0],
        "fact_id",
    )
    .unwrap()
    .to_string()
}

fn event_id_of(line: &str) -> String {
    tks_core::json::parse_str(line).unwrap()["event_id"]
        .as_str()
        .unwrap()
        .to_string()
}

/// A later decision of one variant, applied after the merge; returns how to undo it.
enum Later {
    Split(String),
    Removal(String),
    Line(String),
}

fn later(s: &dyn Store, log: &std::path::Path, how: &str, surface: &str) -> Later {
    let t = crate::alias_guard::Target {
        log_path: log,
        root: None,
        corpus_dir: None,
    };
    match how {
        "split" => {
            let aliases = vec![surface.to_string()];
            let out = crate::split::apply(
                s,
                t,
                &crate::split::SplitRequest {
                    source: "halden-ledger",
                    new_id: "halden-annex",
                    name: "Halden Annex",
                    kind: "Service",
                    aliases: &aliases,
                    reason: "the annex is its own service",
                    evidence: vec![],
                    basis: "agent_suggestion",
                    dry_run: false,
                    allow_unspecific: true,
                },
            )
            .unwrap();
            Later::Split(out["split_id"].as_str().unwrap().to_string())
        }
        "remove" => {
            let out = crate::alias_guard::remove(
                s,
                t,
                "halden-ledger",
                &[surface.to_string()],
                "not a name of the ledger",
                "agent_suggestion",
                false,
            )
            .unwrap();
            Later::Removal(out["removal_id"].as_str().unwrap().to_string())
        }
        _ => {
            let lines = crate::write::append_in(
                log,
                &[json!({"status": "alias", "surface": surface, "entity_id": "pellmar-queue", "basis": "agent_suggestion"})],
                s,
            )
            .unwrap();
            Later::Line(event_id_of(&lines[0]))
        }
    }
}

fn undo_later(s: &dyn Store, log: &std::path::Path, l: &Later) {
    match l {
        Later::Split(id) => {
            crate::split::undo(s, log, id, false).unwrap();
        }
        Later::Removal(id) => {
            crate::alias_guard::undo(s, log, id).unwrap();
        }
        Later::Line(id) => {
            crate::write::revert(
                s,
                log,
                std::slice::from_ref(id),
                "test.undo",
                &crate::write::RevertOpts::default(),
            )
            .unwrap();
        }
    }
}

/// M-1 (debt4-fix D4F-1, class `a merge undo waits for a later decision on a form it moved`): the merge event writes every form
/// the target took (the source's name, id and aliases), so a later split of the target that moves one of them, a later alias
/// answer on one, or a later removal of one blocks `merge undo` (`UNDO_BLOCKED`, nothing changes); once the later decision is undone
/// the merge undo restores the state byte for byte. Near-misses: a split, an answer or a removal of a surface the merge did not move
/// (the target's own alias, an unrelated name) does not block. Each with 0 and 25 unrelated entities and rows, and with a source
/// whose alias rows hold its name and id or not (then only `added` names them).
#[test]
fn class_merge_undo_waits_for_a_later_decision_on_a_form_it_moved() {
    let cases = [
        ("split", "HaldenLedgerService", true),
        ("split", "haldenledgerservice", true),
        ("split", "HLS pipeline", true),
        ("answer", "HaldenLedgerService", true),
        ("answer", "hls pipeline", true),
        ("remove", "HaldenLedgerService", true),
        ("split", "Halden Ledger", false),
        ("answer", "Pellmar Ledger", false),
        ("remove", "Halden Ledger", false),
    ];
    for (grow, bare) in [(0, true), (0, false), (25, true)] {
        for (how, surface, blocks) in cases {
            let s = setup_with(grow, bare);
            let dir = tempfile::tempdir().unwrap();
            let log = dir.path().join("registry_log.jsonl");
            let before = dump_text(&s).unwrap();
            let out = merge::apply(&s, &log, &req("haldenledgerservice", "halden-ledger", false)).unwrap();
            let mid = out["merge_id"].as_str().unwrap().to_string();
            let l = later(&s, &log, how, surface);
            let mid_state = dump_text(&s).unwrap();
            let r = merge::undo(&s, &log, &mid, false);
            let tag = format!("+{grow} bare={bare} {how} {surface}");
            if blocks {
                let e = r.unwrap_err();
                assert_eq!(e.code, tks_core::ErrorCode::UndoBlocked, "{tag}: {}", e.message);
                assert_eq!(dump_text(&s).unwrap(), mid_state, "{tag}: a refused undo wrote");
                undo_later(&s, &log, &l);
                merge::undo(&s, &log, &mid, false).unwrap();
                assert_eq!(dump_text(&s).unwrap(), before, "{tag}: not restored");
            } else {
                r.unwrap_or_else(|e| panic!("{tag}: blocked: {}", e.message));
            }
        }
    }
}

/// M-2 (debt4-fix D4F-2, class `a merge undo waits for the facts it would strand`, D3F-8 / SF-2's rule): a confirmed fact bound to
/// the target after the merge whose quote names a form the merge gave it would stay on the target when the undo gives the name
/// back, so `merge undo` refuses (`UNDO_BLOCKED`, `details.facts` = exactly those facts, nothing changes) unless forced; with them
/// gone the undo restores the state byte for byte. Variants: subject and object side, the source's name, alias and id, mail /
/// ticket / meeting / chat documents of 2029-2031, the form at the start, middle and end of the quote, with 0 and 25 unrelated
/// entities and rows. Near-misses (no block): a fact the target held before the merge that names the source's name (recorded at
/// apply), the merge's own rebound facts whose quotes name the source, a later fact on the target naming only the target's own
/// forms, a later fact on a bystander naming the source's name.
#[test]
#[allow(clippy::too_many_lines)] // one table of variants
fn class_merge_undo_waits_for_the_facts_it_would_strand() {
    // (subject, object, doc, day, quote): bound to the target after the merge, naming a moved form
    let strays = [
        (
            "halden-ledger",
            "quorra",
            "em-20290303-02.md",
            "2029-03-03",
            "HaldenLedgerService uses Quorra for replays",
        ),
        (
            "quorra",
            "halden-ledger",
            "tk-20291107-05.md",
            "2029-11-07",
            "Quorra uses the HLS pipeline nightly",
        ),
        (
            "halden-ledger",
            "quorra",
            "ms-20300514-01.md",
            "2030-05-14",
            "the batch side, haldenledgerservice, uses quorra",
        ),
        (
            "quorra",
            "halden-ledger",
            "sl-20300920-03.md",
            "2030-09-20",
            "Quorra now reads from HaldenLedgerService",
        ),
        (
            "halden-ledger",
            "quorra",
            "bu-20310208-02.md",
            "2031-02-08",
            "per the doc HLS PIPELINE uses quorra",
        ),
        (
            "halden-ledger",
            "quorra",
            "tk-20311030-09.md",
            "2031-10-30",
            "replays: HaldenLedgerService",
        ),
    ];
    for grow in [0, 25] {
        let s = setup(grow);
        let dir = tempfile::tempdir().unwrap();
        let log = dir.path().join("registry_log.jsonl");
        // before the merge: a target fact naming the source's name, and a source fact naming it (rebound by the merge)
        assert!(
            s.ingest_fact(&fact(
                "halden-ledger",
                "vantor",
                false,
                "ms-20290110-01.md",
                "2029-01-10",
                "HLS, the old HaldenLedgerService, uses vantor"
            ))
            .unwrap()
        );
        assert!(
            s.ingest_fact(&fact(
                "haldenledgerservice",
                "kelby",
                false,
                "em-20290412-03.md",
                "2029-04-12",
                "HaldenLedgerService uses kelby"
            ))
            .unwrap()
        );
        let before = dump_text(&s).unwrap();
        let out = merge::apply(&s, &log, &req("haldenledgerservice", "halden-ledger", false)).unwrap();
        let mid = out["merge_id"].as_str().unwrap().to_string();
        let ev = tks_core::json::parse_str(std::fs::read_to_string(&log).unwrap().lines().last().unwrap())
            .unwrap();
        assert_eq!(
            ev["facts_named_before"],
            json!([fid(&s, "ms-20290110-01.md")]),
            "+{grow} {ev}"
        );
        // near-misses written after the merge: the target's own forms only, a bystander naming the source's name
        for (subj, doc, quote) in [
            (
                "halden-ledger",
                "ms-20300101-07.md",
                "Halden Ledger uses quorra; HLS too",
            ),
            (
                "pellmar-queue",
                "sl-20300102-08.md",
                "Pellmar Queue calls HaldenLedgerService",
            ),
        ] {
            assert!(
                s.ingest_fact(&fact(subj, "quorra", true, doc, "2030-01-01", quote))
                    .unwrap()
            );
        }
        let quiet = dump_text(&s).unwrap();
        let mut ids = Vec::new();
        for (subj, obj, doc, day, quote) in strays {
            assert!(
                s.ingest_fact(&fact(subj, obj, true, doc, day, quote)).unwrap(),
                "{doc}"
            );
            ids.push(fid(&s, doc));
        }
        ids.sort();
        let mid_state = dump_text(&s).unwrap();
        let e = merge::undo(&s, &log, &mid, false).unwrap_err();
        assert_eq!(e.code, tks_core::ErrorCode::UndoBlocked, "+{grow} {}", e.message);
        assert_eq!(e.details.as_ref().unwrap()["facts"], json!(ids), "+{grow}");
        assert_eq!(dump_text(&s).unwrap(), mid_state, "+{grow}: a refused undo wrote");
        // the strays gone (re-extracted elsewhere), the near-misses stay: the undo runs; dropping the near-misses too is `before`
        for id in &ids {
            s.execute("DELETE FROM facts WHERE fact_id=?", &[json!(id)])
                .unwrap();
        }
        assert_eq!(dump_text(&s).unwrap(), quiet);
        let u = merge::undo(&s, &log, &mid, false).unwrap();
        assert_eq!(u["facts"]["restored"], u["facts"]["recorded"], "+{grow} {u}");
        assert_eq!(u["facts"]["skipped"], json!([]), "+{grow} {u}");
        for doc in ["ms-20300101-07.md", "sl-20300102-08.md"] {
            s.execute("DELETE FROM facts WHERE source_doc=?", &[json!(doc)])
                .unwrap();
        }
        assert_eq!(dump_text(&s).unwrap(), before, "+{grow}: not restored");
    }
    // force: the undo runs and the strays stay on the target
    let s = setup(0);
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("registry_log.jsonl");
    let out = merge::apply(&s, &log, &req("haldenledgerservice", "halden-ledger", false)).unwrap();
    let (subj, obj, doc, day, quote) = strays[0];
    assert!(s.ingest_fact(&fact(subj, obj, true, doc, day, quote)).unwrap());
    merge::undo(&s, &log, out["merge_id"].as_str().unwrap(), true).unwrap();
    assert_eq!(
        count(
            &s,
            "SELECT COUNT(*) AS n FROM facts WHERE fact_id=?",
            &fid(&s, doc)
        ),
        1
    );
}

/// M-4 (debt4-fix D4F-5): the undo names what it restored of what the merge recorded, and the rows it skipped because they
/// changed since the merge (a commitment rebound elsewhere, a fact gone).
#[test]
fn class_merge_undo_names_what_it_skipped() {
    let s = setup(0);
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("registry_log.jsonl");
    let out = merge::apply(&s, &log, &req("haldenledgerservice", "halden-ledger", false)).unwrap();
    s.execute(
        "UPDATE commitments SET owner_entity_id='pellmar-queue' WHERE rec_id='src-c1'",
        &[],
    )
    .unwrap();
    let moved = out["rebound_facts"][0]["new"].as_str().unwrap().to_string();
    s.execute("DELETE FROM facts WHERE fact_id=?", &[json!(moved)])
        .unwrap();
    let u = merge::undo(&s, &log, out["merge_id"].as_str().unwrap(), false).unwrap();
    assert_eq!(u["rows"]["recorded"], json!(6), "{u}");
    assert_eq!(u["rows"]["restored"], json!(5), "{u}");
    assert_eq!(
        u["rows"]["skipped"],
        json!([["commitments", "src-c1", "owner_entity_id"]]),
        "{u}"
    );
    assert_eq!(u["facts"]["recorded"], json!(2), "{u}");
    assert_eq!(u["facts"]["restored"], json!(1), "{u}");
    assert_eq!(u["facts"]["skipped"], json!([moved]), "{u}");
    assert_eq!(
        u["facts_folded"],
        json!({"restored": 0, "recorded": 0, "skipped": []}),
        "{u}"
    );
}
