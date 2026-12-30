use super::*;

#[test]
fn auto_promotion_without_a_hook_is_refused_not_skipped() {
    let ws = tks_workspace::Workspace::at("/x/t.db", "/x/corpus", None, Some("c"));
    let store =
        tks_store::SqliteStore::open(":memory:", tks_store::OpenMode::ReadWrite, "2026-12-09T00:00:00Z")
            .unwrap();
    // no hook is registered in this test binary
    assert_eq!(
        after_ingest(&store, &ws, None).unwrap_err().code,
        ErrorCode::Unsupported
    );
    let mut p = ws.policies.clone();
    p.auto_promotion.enabled = false;
    assert!(after_ingest(&store, &ws.with_policies(p), None).is_ok());
}

mod engine {
    use crate::facade::Tks;
    use crate::{rebuild, seed};
    use serde_json::{Value, json};
    use std::path::Path;
    use tks_store::{OpenMode, SqliteStore, Store};
    use tks_workspace::Workspace;

    const SEED: &str = r#"{"persons": {"priya": {"type": "Person", "name": "Priya Sharma", "aliases": ["Priya Sharma", "Priya"]}},
        "services": {"sync-engine": {"type": "Service", "name": "Sync Engine", "aliases": ["Sync Engine", "sync engine"]}}}"#;

    fn corpus(dir: &Path, log: &[Value]) -> Workspace {
        let c = dir.join("corpus");
        std::fs::create_dir_all(c.join("docs")).unwrap();
        std::fs::write(c.join("seed.json"), SEED).unwrap();
        std::fs::write(c.join("manifest.json"), "{}").unwrap();
        if !log.is_empty() {
            std::fs::write(
                c.join("registry_log.jsonl"),
                log.iter().fold(String::new(), |acc, e| {
                    acc + &e.to_string()
                        + "
"
                }),
            )
            .unwrap();
        }
        let mut ws = Workspace::at(dir.join("t.db"), c, Some(dir.to_path_buf()), Some("corpus"));
        ws.policies.auto_promotion.enabled = false;
        ws
    }

    fn response(object: &str) -> Value {
        json!({"facts": [{"subject": "Priya", "predicate": "owns", "object": object, "object_kind": "entity", "qualifiers": {},
            "assertion_mode": "FORWARD_DECISION", "time_resolution": "EXPLICIT_DATE", "valid_from": "2026-12-01", "supersedes": null,
            "quote": "Priya now owns the sync engine."}], "unresolved_mentions": ["Ledgr"]})
    }

    /// LV-1: a writable open seeds only when something the seed reads changed since the last seed, and the skipped open writes
    /// nothing (the change counters and the database file stay as they were).
    #[test]
    fn a_writable_open_with_nothing_new_does_not_seed_again() {
        let dir = tempfile::tempdir().unwrap();
        let log = [
            json!({"surface": "Syncer", "status": "alias", "entity_id": "sync-engine", "kind": null}),
            json!({"status": "alias_remove", "entity_id": "sync-engine", "aliases": ["Syncer"], "removal_id": "rm-1"}),
        ];
        let ws = corpus(dir.path(), &log);
        let counters = |t: &Tks| crate::read::counters_token(&t.store).expect("counters installed");
        let state = |t: &Tks| {
            tks_store::statedump::canonical_json(&tks_store::statedump::logical_state(&t.store).unwrap())
        };
        let (c1, s1) = {
            let t = Tks::open(ws.clone(), false).unwrap();
            (counters(&t), state(&t))
        };
        let db_sig = || tks_core::fsio::stat_sig(&ws.db_path);
        let sig1 = db_sig();
        {
            let t = Tks::open(ws.clone(), false).unwrap();
            assert_eq!(counters(&t), c1, "nothing new: no seed, no counter moved");
            assert_eq!(state(&t), s1);
        }
        assert_eq!(db_sig(), sig1, "the skipped seed wrote nothing");
        // a write since the last seed (another process): the next open seeds again, and its state is the seeded one
        {
            let s = SqliteStore::open(&ws.db_path, OpenMode::ReadWrite, "t").unwrap();
            s.execute("DELETE FROM entity_aliases WHERE alias = 'Priya'", &[])
                .unwrap();
        }
        let t = Tks::open(ws.clone(), false).unwrap();
        assert_eq!(state(&t), s1, "the seed put the seeded alias back");
        drop(t);
        // a new registry event: seeded at the next open
        let mut text = std::fs::read_to_string(ws.corpus_dir.join("registry_log.jsonl")).unwrap();
        text.push_str(
            &json!({"surface": "Hydra", "status": "new_entity", "entity_id": "hydra", "kind": "Project"})
                .to_string(),
        );
        text.push('\n');
        std::fs::write(ws.corpus_dir.join("registry_log.jsonl"), text).unwrap();
        let t = Tks::open(ws.clone(), false).unwrap();
        assert!(
            t.store.entity_type("hydra").unwrap().is_some(),
            "the new event was replayed"
        );
    }

    #[test]
    fn seed_replays_every_event_kind_and_is_idempotent() {
        let dir = tempfile::tempdir().unwrap();
        let log = [
            json!({"surface": "Hydra", "status": "new_entity", "entity_id": "hydra", "kind": "Project", "definition": "d"}),
            json!({"surface": "Syncer", "status": "alias", "entity_id": "sync-engine", "kind": null}),
            json!({"surface": "chatter", "status": "noise"}),
            json!({"status": "junk", "claim_key": "abc", "reason": "r", "created_at": "t"}),
            json!({"surface": "priya", "status": "retype", "entity_id": "priya", "kind": "Team"}),
        ];
        let ws = corpus(dir.path(), &log);
        let s = SqliteStore::open(&ws.db_path, OpenMode::ReadWrite, "t").unwrap();
        seed::seed(&s, &ws.corpus_dir).unwrap();
        let first = tks_store::statedump::canonical_json(&tks_store::statedump::logical_state(&s).unwrap());
        seed::seed(&s, &ws.corpus_dir).unwrap();
        assert_eq!(
            first,
            tks_store::statedump::canonical_json(&tks_store::statedump::logical_state(&s).unwrap())
        );
        assert_eq!(
            s.resolve_entity("syncer").unwrap().as_deref(),
            Some("sync-engine")
        );
        assert_eq!(s.entity_type("priya").unwrap().as_deref(), Some("Team"));
        assert_eq!(
            s.entity_definitions().unwrap().get("hydra").map(String::as_str),
            Some("d")
        );
        assert_eq!(s.ignore_surfaces_list().unwrap(), vec!["chatter"]);
        assert_eq!(s.dismissed_claims().unwrap().len(), 1);
    }

    fn open_seeded(log: &[Value]) -> (tempfile::TempDir, Workspace, SqliteStore) {
        let dir = tempfile::tempdir().unwrap();
        let ws = corpus(dir.path(), log);
        let s = SqliteStore::open(&ws.db_path, OpenMode::ReadWrite, "t").unwrap();
        (dir, ws, s)
    }

    fn aliases_of(s: &SqliteStore, e: &str) -> Vec<String> {
        s.query(
            "SELECT alias FROM entity_aliases WHERE entity_id=? ORDER BY alias",
            &[json!(e)],
        )
        .unwrap()
        .iter()
        .map(|r| r["alias"].as_str().unwrap().to_string())
        .collect()
    }

    /// POC defect 23, decided in D57: an `alias` event whose `entity_id` is an ALIAS of an entity is applied to that entity, with
    /// one replay note (it used to die with a foreign-key error).
    #[test]
    fn alias_event_naming_an_alias_is_applied_to_the_entity_with_a_note() {
        let (_d, ws, s) = open_seeded(&[
            json!({"surface": "X", "status": "alias", "entity_id": "Priya", "kind": null}),
            json!({"surface": "Y", "status": "alias", "entity_id": "x", "kind": null}),
        ]);
        seed::seed(&s, &ws.corpus_dir).unwrap();
        assert_eq!(aliases_of(&s, "priya"), ["Priya", "Priya Sharma", "X", "Y"]);
        let st = tks_store::statedump::logical_state(&s).unwrap();
        assert_eq!(
            st["replay_notes"],
            json!([
                {"entity_id": "priya", "old_value": "Priya", "new_value": "priya"},
                {"entity_id": "priya", "old_value": "x", "new_value": "priya"},
            ])
        );
        // the clarification row points at the entity, and a second replay changes nothing
        let first = tks_store::statedump::canonical_json(&st);
        seed::seed(&s, &ws.corpus_dir).unwrap();
        assert_eq!(
            first,
            tks_store::statedump::canonical_json(&tks_store::statedump::logical_state(&s).unwrap())
        );
        let c = s
            .query("SELECT entity_id FROM clarifications WHERE surface='X'", &[])
            .unwrap();
        assert_eq!(c[0]["entity_id"], json!("priya"));
        assert_eq!(
            s.query(
                "SELECT COUNT(*) n FROM entity_audit WHERE action='replay_alias_resolved'",
                &[]
            )
            .unwrap()[0]["n"],
            json!(2)
        );
    }

    #[test]
    fn alias_event_naming_an_entity_id_leaves_no_note_and_no_replay_notes_key() {
        let (_d, ws, s) = open_seeded(&[json!({"surface": "X", "status": "alias", "entity_id": "priya"})]);
        seed::seed(&s, &ws.corpus_dir).unwrap();
        assert!(
            tks_store::statedump::logical_state(&s)
                .unwrap()
                .get("replay_notes")
                .is_none()
        );
    }

    #[test]
    fn alias_event_naming_nothing_is_not_found_and_names_the_line() {
        let (_d, ws, s) = open_seeded(&[
            json!({"surface": "X", "status": "alias", "entity_id": "priya"}),
            json!({"surface": "Z", "status": "alias", "entity_id": "ghost"}),
        ]);
        let e = seed::seed(&s, &ws.corpus_dir).unwrap_err();
        assert_eq!(e.code, tks_core::ErrorCode::NotFound);
        assert_eq!(
            e.message,
            "registry_log.jsonl line 2: alias event names 'ghost', which is neither an entity nor an alias or merged surface of one"
        );
        assert_eq!(e.details, Some(json!({"line": 2, "target": "ghost"})));
        // nothing is half-applied, and no Concept named like the target exists
        assert_eq!(s.entity_type("ghost").unwrap(), None);
        assert!(aliases_of(&s, "priya").iter().all(|a| a != "X"));
    }

    #[test]
    fn alias_chain_cycle_and_depth_cap_are_invalid_requests() {
        let (_d, _ws, s) = open_seeded(&[]);
        // dangling alias rows (the foreign key is switched off for the set-up): x -> y -> x, and c0 -> c1 -> ... -> c9
        s.execute_batch("PRAGMA foreign_keys=OFF").unwrap();
        s.execute_batch("INSERT INTO entity_aliases (entity_id, alias) VALUES ('y', 'x'), ('x', 'y')")
            .unwrap();
        let e = seed::canonical_entity(&s, "x", 7, 8).unwrap_err();
        assert_eq!(e.code, tks_core::ErrorCode::InvalidRequest);
        assert_eq!(
            e.message,
            "registry_log.jsonl line 7: alias target 'x' is part of an alias cycle (x -> y -> x)"
        );
        assert_eq!(e.details, Some(json!({"line": 7, "target": "x"})));
        for i in 0..10 {
            s.execute(
                "INSERT INTO entity_aliases (entity_id, alias) VALUES (?, ?)",
                &[json!(format!("c{}", i + 1)), json!(format!("c{i}"))],
            )
            .unwrap();
        }
        let e = seed::canonical_entity(&s, "c0", 3, 8).unwrap_err();
        assert_eq!(e.code, tks_core::ErrorCode::InvalidRequest);
        assert_eq!(
            e.message,
            "registry_log.jsonl line 3: alias target 'c0' needs more than 8 hops to reach an entity"
        );
        // a target that is an entity needs no hop at all; a short chain ends at its entity
        s.execute_batch("INSERT INTO entities (entity_id, type_id, name) VALUES ('c3', 'Concept', 'c3')")
            .unwrap();
        assert_eq!(seed::canonical_entity(&s, "c0", 3, 8).unwrap(), "c3");
    }

    #[test]
    fn alias_event_target_is_matched_ignoring_case_and_a_rebuild_gives_the_same_state() {
        let (_d, ws, s) =
            open_seeded(&[json!({"surface": "X", "status": "alias", "entity_id": "PRIYA sharma"})]);
        seed::seed(&s, &ws.corpus_dir).unwrap();
        assert_eq!(aliases_of(&s, "priya"), ["Priya", "Priya Sharma", "X"]);
        let first = tks_store::statedump::canonical_json(&tks_store::statedump::logical_state(&s).unwrap());
        let (_d2, ws2, s2) =
            open_seeded(&[json!({"surface": "X", "status": "alias", "entity_id": "PRIYA sharma"})]);
        seed::seed(&s2, &ws2.corpus_dir).unwrap();
        assert_eq!(
            first,
            tks_store::statedump::canonical_json(&tks_store::statedump::logical_state(&s2).unwrap())
        );
    }

    #[test]
    fn rebuild_ingests_responses_and_stages_the_rest() {
        let dir = tempfile::tempdir().unwrap();
        let ws = corpus(dir.path(), &[]);
        std::fs::write(
            ws.corpus_dir.join("docs").join("d1.md"),
            "Priya now owns the sync engine.\n",
        )
        .unwrap();
        std::fs::write(
            ws.manifest_path(),
            json!({"d1": {"file": "d1.md", "type": "STT_SUMMARY", "date": "2026-12-01"}}).to_string(),
        )
        .unwrap();
        let resp = ws.corpus_out().join("responses");
        std::fs::create_dir_all(&resp).unwrap();
        std::fs::write(
            resp.join("batch-1.json"),
            json!({"d1": response("sync-engine")}).to_string(),
        )
        .unwrap();
        let cr = ws.corpus_out().join("c_responses");
        std::fs::create_dir_all(&cr).unwrap();
        let rec = json!({"kind": "action", "text": "Priya owns it", "owner": "Priya", "quote": "Priya now owns the sync engine.", "status": "open"});
        std::fs::write(
            cr.join("batch-1.json"),
            json!({"d1": {"records": [rec], "entities": []}}).to_string(),
        )
        .unwrap();
        let r = rebuild::rebuild(&ws).unwrap();
        assert_eq!(
            (r.extract.ingested, r.extract.staged, r.extract.errors),
            (1, 0, 0)
        );
        assert_eq!((r.commitments.kept, r.commitments.errors), (1, 0));
        let s = SqliteStore::open(&ws.db_path, OpenMode::ReadOnly, "").unwrap();
        assert_eq!(s.all_facts().unwrap().len(), 1);
        assert_eq!(
            s.pending_clarifications().unwrap().len(),
            1,
            "the unresolved mention is queued"
        );
        assert!(ws.corpus_out().join("extractions.json").exists());
    }

    /// RX-10: a confirmed fact re-dated by its stated-on date is stored under the id its extraction hashes, and the history row that
    /// replaced it is the current value; `restate` finds nothing left to do and its undo restores nothing that was not changed.
    #[test]
    fn a_history_row_is_stored_on_its_own_date_and_the_later_row_wins() {
        let dir = tempfile::tempdir().unwrap();
        let ws = corpus(dir.path(), &[]);
        let mut kb = Tks::open(ws.clone(), false).unwrap();
        let text = "Sync engine retro.\n\n| When set | Target |\n| --- | --- |\n| 2/2/2026 | sync engine GA 5/5/2026 |\n| 4/1/2026 | sync engine GA 7/7/2026 |\n\n\
- Plan of record: sync engine GA 5/5/2026.\n";
        kb.ingest_doc(text, "retro", "2026-12-01", Some("d1"), "DESIGN_DOC", None)
            .unwrap();
        let f = |obj: &str, quote: &str| {
            json!({"subject": "sync engine", "predicate": "target_date", "object": obj, "qualifiers": {}, "quote": quote,
                   "assertion_mode": "OBSERVATION", "time_resolution": "DEFAULTED_TO_OBSERVED", "valid_from": "2026-12-01",
                   "supersedes": null})
        };
        let resp = json!({"facts": [f("2026-05-05", "- Plan of record: sync engine GA 5/5/2026."),
                                    f("2026-07-07", "| 4/1/2026 | sync engine GA 7/7/2026 |")]});
        let r = kb.apply_response("d1", &resp, None).unwrap();
        assert_eq!(r["ingested"].as_i64(), Some(2));
        let a = kb.ask("sync-engine", "target_date", None, false, true).unwrap();
        assert_eq!(a["answer"], "2026-07-07", "{a}");
        assert_eq!(a["values"][1]["stated_on"]["basis"], "value_dated_in_document");
        // the stored id is the one the extraction's valid_from hashes
        let rows = kb
            .store
            .query(
                "SELECT fact_id, valid_from, date_basis FROM facts ORDER BY valid_from",
                &[],
            )
            .unwrap();
        assert_eq!(rows[0]["valid_from"], "2026-02-02");
        let (fid, _) = tks_core::ids::fact_ids(&tks_core::ids::FactKey {
            subject: "sync-engine",
            predicate: "target_date",
            qualifiers: &[],
            object: "2026-05-05",
            observed_at: "2026-12-01",
            source_doc: "2026-12-01-d1.md",
            assertion_mode: "OBSERVATION",
            valid_from: Some("2026-12-01"),
        });
        assert_eq!(rows[0]["fact_id"].as_str(), Some(fid.as_str()));
        let plan = crate::restate::plan(&ws, &kb.store, None).unwrap();
        assert_eq!(plan["counts"]["changes"], 0, "{plan}");
    }

    #[test]
    fn facade_ingest_ask_correct_and_rebuild() {
        let dir = tempfile::tempdir().unwrap();
        let ws = corpus(dir.path(), &[]);
        let mut kb = Tks::open(ws, false).unwrap();
        let text = "Priya now owns the sync engine.\n";
        let r = kb
            .ingest_doc(text, "notes", "2026-12-01", Some("d1"), "STT_SUMMARY", None)
            .unwrap();
        assert_eq!(r["doc_id"], "d1");
        let r = kb.apply_response("d1", &response("sync-engine"), None).unwrap();
        assert_eq!((r["ingested"].as_i64(), r["staged"].as_i64()), (Some(1), Some(0)));
        let a = kb.ask("sync-engine", "owns", None, true, true).unwrap();
        // ontology 3: `owns` is a set predicate; "who owns X" answers a SET
        assert_eq!(
            (a["status"].as_str(), a["members"][0]["who"].as_str()),
            (Some("SET"), Some("priya"))
        );
        let claim = tks_core::ids::fact_ids(&tks_core::ids::FactKey {
            subject: "priya",
            predicate: "owns",
            qualifiers: &[],
            object: "sync-engine",
            observed_at: "",
            source_doc: "",
            assertion_mode: "OBSERVATION",
            valid_from: None,
        })
        .1;
        kb.correct(&claim, "wrong", None).unwrap();
        assert_eq!(
            kb.ask("sync-engine", "owns", None, true, true).unwrap()["status"],
            "NO_EVIDENCE",
            "every claim dismissed: rejected claims are not evidence"
        );
        let before =
            tks_store::statedump::canonical_json(&tks_store::statedump::logical_state(&kb.store).unwrap());
        let kb = kb.rebuild_db().unwrap();
        assert_eq!(
            before,
            tks_store::statedump::canonical_json(&tks_store::statedump::logical_state(&kb.store).unwrap()),
            "rebuild keeps the state"
        );
    }
}

mod owner3 {
    use crate::commitments::{
        DocInput, DocStats, DueMode, OwnerMode, apply_doc, coverage_db, eval_modes, owner_hit, stated_count,
    };
    use serde_json::{Value, json};
    use tks_store::{OpenMode, SqliteStore, Store};
    use tks_workspace::Workspace;

    const TEXT: &str = "--- odile @ 2026-05-04T09:00:00Z (reply)\nI'll order two new shelves today.\nTamsin / Pia will cover the class.\nWe plan the upgrade next week.\n";

    fn store() -> (SqliteStore, Workspace) {
        let ws = Workspace::at("/x/t.db", "/x/corpus", None, Some("c"));
        let store = SqliteStore::open(":memory:", OpenMode::ReadWrite, "2026-12-09T00:00:00Z").unwrap();
        store.ensure_commitments().unwrap();
        (store, ws)
    }

    fn run(store: &SqliteStore, ws: &Workspace, records: &Value) -> (DocStats, Vec<Value>) {
        let meta = json!({"date": "2026-05-04", "type": "STT_SUMMARY", "file": "kiln.md"});
        let mut stats = DocStats::default();
        let mut errors = Vec::new();
        apply_doc(
            store,
            ws,
            DocInput {
                id: "kiln",
                meta: &meta,
                text: TEXT,
            },
            &json!({"records": records}),
            &mut errors,
            &mut stats,
        )
        .unwrap();
        (stats, errors)
    }

    #[test]
    fn apply_doc_writes_the_writer_columns_the_flags_and_the_counters() {
        let (store, ws) = store();
        let (stats, errors) = run(
            &store,
            &ws,
            &json!([
                {"kind": "action", "text": "order shelves", "quote": "I'll order two new shelves today.", "stated_by": "odile", "stated_at": "2026-05-04", "owner": "TBD"},
                {"kind": "action", "text": "cover class", "quote": "Tamsin / Pia will cover the class.", "owner": "Tamsin / Pia"},
                {"kind": "action", "text": "plan upgrade", "quote": "We plan the upgrade next week.",
                 "due_resolve": {"anchor": "2026-05-04", "basis": "relative_to_block", "rule": "period_week_month", "period": true, "period_label": "next-week", "phrase": "next week"}},
            ]),
        );
        assert!(errors.is_empty(), "{errors:?}");
        assert_eq!(
            (
                stats.stated_by,
                stats.owners_tbd,
                stats.owners_composite,
                stats.dues_period,
                stats.dues_resolved_postpass
            ),
            (1, 1, 1, 1, 0)
        );
        let rows = store
            .query(
                "SELECT text, flags, stated_by, stated_at FROM commitments ORDER BY text",
                &[],
            )
            .unwrap();
        let by = |t: &str| rows.iter().find(|r| r["text"] == t).unwrap().clone();
        assert_eq!(by("order shelves")["stated_by"], "odile");
        assert_eq!(by("order shelves")["stated_at"], "2026-05-04");
        assert_eq!(by("order shelves")["flags"], "owner_tbd");
        assert_eq!(by("cover class")["flags"], "owner_composite");
        assert!(by("cover class")["stated_by"].is_null());
        assert_eq!(by("plan upgrade")["flags"], "due_period");
        assert_eq!(stated_count(&store, None).unwrap(), 1);
        let cov = coverage_db(&store, None).unwrap();
        assert_eq!(
            (cov.action_records, cov.explicit, cov.tbd, cov.absent),
            (3, 1, 1, 1)
        );
        assert!(
            cov.line()
                .starts_with("owner coverage (action records only, 3): explicit 1 (33%)")
        );
    }

    #[test]
    fn eval_modes_count_the_writer_as_the_owner_only_in_author_ok() {
        let (store, ws) = store();
        run(
            &store,
            &ws,
            &json!([{"kind": "action", "text": "order shelves", "quote": "I'll order two new shelves today.", "stated_by": "Fox, Odile", "stated_at": "2026-05-04"}]),
        );
        let gold = json!([{"doc": "kiln", "kind": "action", "must": ["shelves"], "owner": "Odile Fox", "due": "2026-05-04"}]);
        let lines = |o, d| eval_modes(&store, &gold, o, d).unwrap();
        assert_eq!(
            lines(OwnerMode::Strict, DueMode::Strict).last().unwrap(),
            "recall 0/1"
        );
        assert_eq!(
            lines(OwnerMode::AuthorOk, DueMode::Strict).last().unwrap(),
            "recall 0/1"
        );
        let l = lines(OwnerMode::AuthorOk, DueMode::StatedOk);
        assert_eq!(l.last().unwrap(), "recall 1/1");
        assert_eq!(
            l[l.len() - 3],
            "owner modes: strict 0/1, author_ok 0/1 (stated_by on 1 record(s))"
        );
        assert_eq!(l[l.len() - 2], "due modes: strict 0/1, stated_ok 0/1");
    }

    #[test]
    fn owner_hit_loose_uses_the_surface_match_key() {
        let (store, _) = store();
        assert!(!owner_hit(&store, "Odile Fox", Some("Fox, Odile"), None, false).unwrap());
        assert!(owner_hit(&store, "Odile Fox", Some("Fox, Odile"), None, true).unwrap());
        assert!(owner_hit(&store, "ODILE FOX", Some("odile fox"), None, false).unwrap());
        assert!(!owner_hit(&store, "Odile Fox", None, None, true).unwrap());
    }

    #[test]
    fn unknown_modes_are_refused() {
        assert!(OwnerMode::parse("loose").is_err() && DueMode::parse("x").is_err());
        assert!(OwnerMode::parse("author_ok").is_ok() && DueMode::parse("stated_ok").is_ok());
    }
}

/// The read side: `ask` (subject resolution, values, unconfirmed rows) and `query` over a small in-memory registry.
mod retrieval {
    #![allow(clippy::many_single_char_names)]
    use crate::ask::{AskArgs, answer_with_unconfirmed};
    use crate::read::{Provenance, Retriever};
    use crate::retrieve::{self, QueryArgs, order_values};
    use serde_json::{Map, Value, json};
    use tks_store::{OpenMode, SqliteStore, Store};

    fn fact(
        subject: &str,
        pred: &str,
        object: &str,
        ent: Option<&str>,
        from: &str,
        fid: &str,
        doc: &str,
    ) -> Value {
        json!({"subject": subject, "predicate": pred, "qualifiers": {}, "object": object, "object_entity_id": ent,
            "valid_from": from, "valid_to": null, "observed_at": from, "ingested_at": "2026-12-09T00:00:00Z",
            "assertion_mode": "FORWARD_DECISION", "time_resolution": "EXPLICIT_DATE", "source_fidelity": fid,
            "source_doc": doc, "source_spans": [format!("{subject} {pred} {object}.")], "extractor_ver": "t@1",
            "supersedes": null, "date_basis": null, "date_confidence": null})
    }

    fn store() -> SqliteStore {
        let s = SqliteStore::open(":memory:", OpenMode::ReadWrite, "2026-12-09T00:00:00Z").unwrap();
        s.add_entity("priya", "Person", "Priya Sharma", &["Priya".to_string()])
            .unwrap();
        s.add_entity("priya-n", "Person", "Priya Nair", &["Priya".to_string()])
            .unwrap();
        s.add_entity(
            "sync-engine",
            "Service",
            "Sync Engine",
            &["Sync Engine".to_string()],
        )
        .unwrap();
        s.add_entity("falcon", "Project", "Falcon", &[]).unwrap();
        s.ingest_fact(&fact(
            "falcon",
            "status",
            "on track",
            None,
            "2026-03-02",
            "DESIGN_DOC",
            "a.md",
        ))
        .unwrap();
        s.ingest_fact(&fact(
            "falcon",
            "status",
            "at risk",
            None,
            "2026-11-05",
            "STT_SUMMARY",
            "b.md",
        ))
        .unwrap();
        s.ingest_fact(&fact(
            "sync-engine",
            "uses",
            "falcon",
            Some("falcon"),
            "2026-05-01",
            "STT_SUMMARY",
            "a.md",
        ))
        .unwrap();
        s
    }

    #[test]
    fn ask_resolves_the_subject_and_lists_every_value_newest_first() {
        let s = store();
        let prov = Provenance::default();
        let rt = Retriever::new(&s, None, &prov).unwrap();
        let r = answer_with_unconfirmed(&rt, &AskArgs::new("falcon", "status")).unwrap();
        assert_eq!(r["status"], "RESOLVED");
        assert_eq!(r["answer"], "at risk");
        assert_eq!(
            r["subject_resolution"],
            json!({"surface": "falcon", "entity_id": "falcon", "name": "Falcon", "how": "id"})
        );
        let roles: Vec<&str> = r["values"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v["role"].as_str().unwrap())
            .collect();
        assert_eq!(roles, ["current", "superseded"]);
        // key order of the answer: the fold, `confirmed`, `subject_resolution`, `unconfirmed`, `values`
        let keys: Vec<&String> = r.as_object().unwrap().keys().collect();
        let at = |k: &str| keys.iter().position(|x| *x == k).unwrap();
        assert!(
            at("confirmed") < at("subject_resolution")
                && at("subject_resolution") < at("unconfirmed")
                && at("unconfirmed") < at("values")
        );
        // a set predicate, either direction, and `as_of`
        let u = answer_with_unconfirmed(&rt, &AskArgs::new("sync-engine", "uses")).unwrap();
        assert_eq!(u["status"], "SET");
        assert_eq!(u["values"][0]["who"], "falcon");
        let mut a = AskArgs::new("falcon", "uses");
        a.via_object = true;
        let w = answer_with_unconfirmed(&rt, &a).unwrap();
        assert_eq!(w["members"][0]["who"], "sync-engine");
        let mut early = AskArgs::new("falcon", "status");
        early.as_of = Some("2026-06-01".into());
        assert_eq!(
            answer_with_unconfirmed(&rt, &early).unwrap()["answer"],
            "on track"
        );
    }

    #[test]
    fn an_ambiguous_subject_is_not_guessed() {
        let s = store();
        let prov = Provenance::default();
        let rt = Retriever::new(&s, None, &prov).unwrap();
        let r = answer_with_unconfirmed(&rt, &AskArgs::new("Priya", "owns")).unwrap();
        assert_eq!(r["status"], "AMBIGUOUS_SUBJECT");
        assert_eq!(r["candidates"].as_array().unwrap().len(), 2);
        assert_eq!(r["subject_resolution"]["how"], "ambiguous");
        assert_eq!(r["slot"], "Priya|owns");
        // an unknown surface is asked as given
        let n = answer_with_unconfirmed(&rt, &AskArgs::new("nobody", "owns")).unwrap();
        assert_eq!(n["status"], "NO_EVIDENCE");
        assert_eq!(n["subject_resolution"]["how"], "as_given");
    }

    #[test]
    fn query_finds_rows_through_the_entity_and_in_the_quote() {
        let s = store();
        let prov = Provenance::default();
        let rt = Retriever::new(&s, None, &prov).unwrap();
        let q = QueryArgs {
            include: json!("doc"),
            ..QueryArgs::default()
        };
        let r = retrieve::search(&rt, "Falcon", &q).unwrap();
        assert_eq!(r["counts"]["facts_confirmed"], 3);
        assert_eq!(r["facts"][0]["match"], "entity");
        assert_eq!(r["slot_values"][0]["slot"], "falcon|status");
        let text = retrieve::search(&rt, "uses falcon", &q).unwrap();
        assert_eq!(text["facts"][0]["match"], "quote");
        let compact = retrieve::search(
            &rt,
            "Falcon",
            &QueryArgs {
                compact: true,
                ..QueryArgs::default()
            },
        )
        .unwrap();
        assert!(compact["facts"][0].get("quote").is_none());
        assert_eq!(
            retrieve::parse_include(&json!("bogus")).unwrap_err().message,
            "include: unknown value(s) ['bogus']; allowed ['doc']"
        );
    }

    #[test]
    fn values_are_ordered_newest_first_with_undated_last() {
        let e = |id: &str, vf: Value, dd: Value, fid: &str, role: &str| -> Map<String, Value> {
            json!({"fact_id": id, "valid_from": vf, "doc_date": dd, "fidelity": fid, "role": role, "confirmed": true})
                .as_object()
                .unwrap()
                .clone()
        };
        let ids: Vec<String> = order_values(vec![
            e("a", Value::Null, Value::Null, "STT_SUMMARY", "evidence"),
            e("b", json!("2026-01-01"), Value::Null, "DESIGN_DOC", "superseded"),
            e(
                "c",
                json!("2026-11-05"),
                json!("2026-11-05"),
                "STT_SUMMARY",
                "current",
            ),
            e(
                "d",
                json!("2026-11-05"),
                json!("2026-11-05"),
                "DESIGN_DOC",
                "evidence",
            ),
        ])
        .iter()
        .map(|m| m["fact_id"].as_str().unwrap().to_string())
        .collect();
        assert_eq!(ids, ["d", "c", "b", "a"]);
    }
}

/// Class test of dup-precision DP-6 (rederive-drift row 9): the flag `due_resolved_postpass` is never set on a row whose due stays
/// NULL. A row stored before (insert or ignore) keeps its own due; a later apply of the same record with a due the post-pass resolved
/// gave the flag but not the due. Kinds x day phrases x the row new / stored without a due / stored with the due; near-misses: a
/// period without a span keeps `due_period`, a new row gets the flag with its due. Invented names, 2030.
mod class_dp6 {
    use crate::commitments::{DocInput, DocStats, apply_doc};
    use serde_json::{Value, json};
    use tks_store::{OpenMode, SqliteStore, Store};
    use tks_workspace::Workspace;

    fn apply(store: &SqliteStore, ws: &Workspace, text: &str, rec: &Value) -> DocStats {
        let meta = json!({"date": "2030-03-04", "type": "STT_SUMMARY", "file": "orrin.md"});
        let mut stats = DocStats::default();
        let mut errors = Vec::new();
        apply_doc(
            store,
            ws,
            DocInput {
                id: "orrin",
                meta: &meta,
                text,
            },
            &json!({"records": [rec]}),
            &mut errors,
            &mut stats,
        )
        .unwrap();
        assert!(errors.is_empty(), "{errors:?}");
        stats
    }

    fn row(store: &SqliteStore) -> (Value, String) {
        let r = store
            .query("SELECT due, flags FROM commitments", &[])
            .unwrap()
            .remove(0);
        (r["due"].clone(), r["flags"].as_str().unwrap_or("").to_string())
    }

    #[test]
    fn class_dp6_resolved_due_flag_needs_a_due() {
        for kind in ["action", "event", "milestone", "decision"] {
            for (phrase, iso, rule) in [
                ("before year-end", "2030-12-31", "end_of_period"),
                ("by Friday", "2030-03-08", "weekday"),
                ("end of month", "2030-03-31", "end_of_period"),
            ] {
                let quote = format!("The Quillon rollout review happens {phrase}.");
                let text = format!("--- ymarr @ 2030-03-04T09:00:00Z (reply)\n{quote}\n");
                let dr = json!({"anchor": "2030-03-04", "basis": "relative_to_meeting", "rule": rule, "phrase": phrase,
                                "confidence": "medium", "iso": iso});
                let plain = json!({"kind": kind, "text": "Quillon rollout review", "quote": quote});
                let resolved = json!({"kind": kind, "text": "Quillon rollout review", "quote": quote, "due": iso,
                                      "due_resolve": dr, "date_direction": "future"});
                for (variant, first) in [
                    ("stored without a due", Some(&plain)),
                    ("stored without a due, flagged by an earlier apply", Some(&plain)),
                    ("new row", None),
                    ("stored with the due", Some(&resolved)),
                ] {
                    let ws = Workspace::at("/x/t.db", "/x/corpus", None, Some("c"));
                    let store =
                        SqliteStore::open(":memory:", OpenMode::ReadWrite, "2030-03-10T00:00:00Z").unwrap();
                    store.ensure_commitments().unwrap();
                    if let Some(f) = first {
                        apply(&store, &ws, &text, f);
                    }
                    if variant.ends_with("earlier apply") {
                        store
                            .execute("UPDATE commitments SET flags='due_resolved_postpass'", &[])
                            .unwrap();
                    }
                    let st = apply(&store, &ws, &text, &resolved);
                    let (due, flags) = row(&store);
                    let name = format!("{kind} / {phrase} / {variant}: due {due} flags {flags}");
                    if due.is_null() {
                        assert!(!flags.contains("due_resolved_postpass"), "{name}");
                        assert_eq!(st.dues_resolved_postpass, 0, "{name}");
                    } else {
                        assert_eq!(due, json!(iso), "{name}");
                        assert!(flags.contains("due_resolved_postpass"), "{name}");
                    }
                    assert_eq!(
                        variant.starts_with("stored without a due"),
                        due.is_null(),
                        "{name}"
                    );
                }
            }
        }
        // near-miss: a period with no span keeps `due_period` on a NULL due
        let ws = Workspace::at("/x/t.db", "/x/corpus", None, Some("c"));
        let store = SqliteStore::open(":memory:", OpenMode::ReadWrite, "2030-03-10T00:00:00Z").unwrap();
        store.ensure_commitments().unwrap();
        let text = "--- ymarr @ 2030-03-04T09:00:00Z (reply)\nWe revisit the Quillon plan early next year.\n";
        apply(
            &store,
            &ws,
            text,
            &json!({"kind": "action", "text": "revisit the Quillon plan", "quote": "We revisit the Quillon plan early next year.",
                    "due_resolve": {"anchor": "2030-03-04", "basis": "relative_to_block", "rule": "period_week_month", "period": true,
                                    "period_label": "early-next-year", "phrase": "early next year"}}),
        );
        let (due, flags) = row(&store);
        assert!(
            due.is_null() && flags.contains("due_period") && !flags.contains("due_resolved_postpass"),
            "{flags}"
        );
    }
}
