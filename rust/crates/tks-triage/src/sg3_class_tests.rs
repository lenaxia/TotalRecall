//! SG-3 (sg-fix): class `class_sg3_autoclose_closes_only_answered_rows`. `autoclose::run` closes an open review row that the registry
//! already answers (rule A: the surface, case and whitespace folded, is the name or alias of exactly one entity) or that a revision
//! superseded (rule B: its first document was revised and no current text of a document naming it holds the surface), one undoable
//! decision each; `undo_audit` gives the row back as it was; a superseded row comes back by itself when a later revision names it
//! again. Near-misses: a revised document whose name no revision ever held (the extractor's wording), a name of two entities, a part of a name, a revised document that still names it, another document that still
//! names it, an unrevised document, a row already answered. 6 worlds (mail / ticket / meeting / chat / design documents, years
//! 2029-2031, invented names) x 0 / 30 unrelated documents and rows; a dry run writes nothing.
#![allow(clippy::unwrap_used, clippy::panic, clippy::too_many_lines)] // class tests: a test fails by panicking

use crate::autoclose::{SUPERSEDED, run};
use serde_json::{Value, json};
use tks_store::{SqliteStore, Store, row_str};

const KINDS: [&str; 5] = ["em", "tk", "ms", "sl", "dd"];

fn doc(s: &SqliteStore, id: &str, texts: &[&str]) {
    s.execute(
        "INSERT OR REPLACE INTO documents (doc_id, external_key, current_revision, file, created_at, updated_at) VALUES (?,?,?,?,?,?)",
        &[json!(id), json!(id), json!(texts.len()), json!(format!("{id}.md")), json!("2030-01-01T00:00:00Z"), json!("2030-01-02T00:00:00Z")],
    )
    .unwrap();
    for (n, t) in texts.iter().enumerate() {
        s.execute(
            "INSERT OR REPLACE INTO document_revisions (doc_id, revision, text, text_sha256, raw_sha256, anchor_date, ingested_at) \
             VALUES (?,?,?,?,?,?,?)",
            &[json!(id), json!(n + 1), json!(t), json!("x"), json!("x"), json!("2030-01-01"), json!("2030-01-01T00:00:00Z")],
        )
        .unwrap();
    }
}

fn status(s: &SqliteStore, surface: &str) -> (String, Value) {
    let r = s
        .query(
            "SELECT status, entity_id FROM clarifications WHERE surface=?",
            &[json!(surface)],
        )
        .unwrap();
    (
        row_str(&r[0], "status").unwrap_or_default().to_string(),
        r[0]["entity_id"].clone(),
    )
}

#[test]
fn class_sg3_autoclose_closes_only_answered_rows() {
    for v in 0..6usize {
        for growth in [0usize, 30] {
            let s = SqliteStore::memory().unwrap();
            for t in [
                "CREATE TABLE IF NOT EXISTS documents (doc_id TEXT PRIMARY KEY, external_key TEXT NOT NULL, current_revision INTEGER NOT NULL, \
                 file TEXT, created_at TEXT NOT NULL, updated_at TEXT NOT NULL)",
                "CREATE TABLE IF NOT EXISTS document_revisions (doc_id TEXT NOT NULL, revision INTEGER NOT NULL, text TEXT NOT NULL, \
                 text_sha256 TEXT NOT NULL, raw_sha256 TEXT NOT NULL, anchor_date TEXT NOT NULL, ingested_at TEXT NOT NULL, \
                 supersedes_revision INTEGER, PRIMARY KEY (doc_id, revision))",
            ] {
                s.execute(t, &[]).unwrap();
            }
            let y = 2029 + v % 3;
            let k = |i: usize| KINDS[(v + i) % KINDS.len()];
            let d = |i: usize| format!("{}-{y}0{}1{v}-0{i}", k(i), 1 + i % 8);
            let name = [
                "Orrin Vale",
                "Vesna Kroll",
                "Ilse Okonkwo",
                "Talmor Bry",
                "Quell Ostrander",
                "Pim Harrow",
            ][v];
            let svc = [
                "Ferrowind",
                "Brine Gate",
                "QuillDesk",
                "Heron Ledger",
                "Tarnhook",
                "Varga Relay",
            ][v];
            s.add_entity(&format!("p{v}"), "Person", name, &[name.to_string()])
                .unwrap();
            s.add_entity(
                &format!("s{v}"),
                "Service",
                svc,
                &[svc.to_string(), format!("{svc} API")],
            )
            .unwrap();
            // a surface two entities answer: ambiguous
            s.add_entity(&format!("x{v}"), "Project", "Lumen", &["Lumen".to_string()])
                .unwrap();
            s.add_entity(&format!("z{v}"), "Service", "Lumen Svc", &["lumen".to_string()])
                .unwrap();
            let gone = format!(
                "the {} sweep {y}",
                ["kelp", "slate", "ember", "moss", "tide", "flint"][v]
            );
            let kept = format!("Project Wren{v}");
            let elsewhere = format!("Opal{v} runbook");
            let unrevised = format!("Saffron{v} board");
            let worded = format!("the follow-up on the Corvid{v} rollout");
            // rows: (surface, first doc, want status after run; None = stays open)
            let rows: Vec<(String, String, Option<&str>)> = vec![
                (name.to_lowercase(), d(0), Some("auto")), // A: the name, another case
                (format!("{}   API", svc.to_uppercase()), d(1), Some("auto")), // A: an alias, other spacing and case
                ("LUMEN".into(), d(2), None),                                  // two entities
                (name.split(' ').next().unwrap().to_string(), d(3), None),     // a part of a name
                (gone.clone(), d(4), Some(SUPERSEDED)),                        // B
                (kept.clone(), d(5), None),                                    // revised, still named
                (elsewhere.clone(), d(6), None), // revised away, another document names it
                (unrevised.clone(), d(7), None), // not revised
                (worded.clone(), d(8), None), // revised, but no revision ever held it (the extractor's wording)
            ];
            doc(&s, &d(0), &["a"]);
            doc(&s, &d(1), &["b"]);
            doc(&s, &d(2), &["c"]);
            doc(&s, &d(3), &["d"]);
            doc(
                &s,
                &d(4),
                &[
                    &format!("We start {gone} on Monday."),
                    "The plan moved to next quarter.",
                ],
            );
            doc(
                &s,
                &d(5),
                &[&format!("{kept} kicks off."), &format!("{kept} slipped a week.")],
            );
            doc(&s, &d(6), &[&format!("See {elsewhere}."), "Nothing here now."]);
            doc(&s, &d(7), &["No such name here."]);
            doc(
                &s,
                &d(8),
                &["Corvid rollout: we will follow up.", "Corvid rollout done."],
            );
            let other = format!("sl-{y}1201-other{v}");
            doc(
                &s,
                &other,
                &[&format!("The {} still applies.", elsewhere.to_lowercase())],
            );
            s.add_unresolved(&other, std::slice::from_ref(&elsewhere), "2030-01-01T00:00:00Z")
                .unwrap();
            for (surf, first, _) in &rows {
                s.open_clarification(surf, &format!("{first}.md"), "open", None, None, None)
                    .unwrap();
            }
            s.open_clarification("Settled Thing", &d(0), "open", None, None, None)
                .unwrap();
            s.resolve_clarification(
                "Settled Thing",
                "alias",
                Some(&format!("p{v}")),
                None,
                "2030-01-01T00:00:00Z",
            )
            .unwrap();
            for f in 0..growth {
                let id = format!("{}-{y}0301-g{f:02}", KINDS[f % 5]);
                doc(
                    &s,
                    &id,
                    &[&format!("Filler {f} text."), &format!("Gromwell Unit {f} again.")],
                );
                s.open_clarification(&format!("Gromwell Unit {f}"), &id, "open", None, None, None)
                    .unwrap();
            }
            // a dry run writes nothing
            let dry = run(&s, true).unwrap();
            assert_eq!(dry["closed"], json!({"A": 2, "B": 1}), "v{v} g{growth}: {dry}");
            assert!(
                rows.iter().all(|(surf, _, _)| status(&s, surf).0 == "open"),
                "v{v}: the dry run wrote"
            );
            let rep = run(&s, false).unwrap();
            assert_eq!(rep["closed"], json!({"A": 2, "B": 1}), "v{v} g{growth}: {rep}");
            for (surf, _, want) in &rows {
                assert_eq!(
                    status(&s, surf).0,
                    want.unwrap_or("open"),
                    "v{v} g{growth} `{surf}`"
                );
            }
            assert_eq!(status(&s, &rows[0].0).1, json!(format!("p{v}")));
            assert_eq!(status(&s, &rows[1].0).1, json!(format!("s{v}")));
            assert_eq!(
                status(&s, "Settled Thing").0,
                "alias",
                "an answered row is left alone"
            );
            for f in 0..growth {
                assert_eq!(
                    status(&s, &format!("Gromwell Unit {f}")).0,
                    "open",
                    "v{v}: unrelated row {f}"
                );
            }
            // a second run closes nothing more
            assert_eq!(run(&s, false).unwrap()["closed"], json!({"A": 0, "B": 0}), "v{v}");
            // undo gives the rows back as they were
            let aid = rep["decisions"]
                .as_array()
                .unwrap()
                .iter()
                .find(|x| x["surface"] == json!(rows[0].0))
                .unwrap()["audit_id"]
                .clone();
            let logs = tempfile::tempdir().unwrap();
            crate::undo_audit(&s, aid.as_str().unwrap(), Some(logs.path())).unwrap();
            assert_eq!(
                status(&s, &rows[0].0),
                ("open".to_string(), Value::Null),
                "v{v}: undo"
            );
            assert_eq!(status(&s, &rows[1].0).0, "auto", "v{v}: undo touched another row");
            // the superseded row comes back when a revision names it again
            let mut texts = vec![
                format!("We start {gone} on Monday."),
                "The plan moved.".to_string(),
            ];
            texts.push(format!("Back on: {}.", gone.to_uppercase()));
            doc(&s, &d(4), &texts.iter().map(String::as_str).collect::<Vec<_>>());
            let again = run(&s, false).unwrap();
            assert_eq!(
                again["reopened"].as_array().map(Vec::len),
                Some(1),
                "v{v}: {again}"
            );
            assert_eq!(status(&s, &gone).0, "open", "v{v}: reopened");
        }
    }
}
