//! SG3-1 (debt10-fix SG3-UNDO, debt-pass10 row 3): class `class_sg3_undo_sticks_until_the_evidence_changes`. A person's undo of an
//! automatic close keeps the row open at every later run (`finish` runs `autoclose::run` twice a day) while the evidence the close
//! read is unchanged: the entities the registry answers the surface with, and the documents rule B reads with their current
//! revisions. A new answer or a new revision lets the rules decide again.
//! - rule A, undone: kept open; the alias moved to another entity: closed again, to that entity.
//! - rule B, undone: kept open; the first document revised again (the surface still gone): closed again.
//! - near misses: an unrelated document revised, an unrelated entity added (kept open); a close written before SG3-1 (no evidence in
//!   its audit, kept open for good); a row nobody undid closes as before; a row closed again on new evidence and not undone stays
//!   closed. 6 worlds (mail / ticket / meeting / chat / design documents, 2029-2031, invented names) x 0 / 30 unrelated rows.
#![allow(clippy::unwrap_used, clippy::panic, clippy::too_many_lines)] // class tests: a test fails by panicking

use crate::autoclose::run;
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

/// The audit id of `surface` in a run's decisions.
fn aid(rep: &Value, surface: &str) -> String {
    rep["decisions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["surface"] == json!(surface))
        .unwrap_or_else(|| panic!("no decision for {surface}: {rep}"))["audit_id"]
        .as_str()
        .unwrap()
        .to_string()
}

#[test]
fn class_sg3_undo_sticks_until_the_evidence_changes() {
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
            let d = |i: usize| format!("{}-{y}0{}2{v}-0{i}", k(i), 1 + i % 8);
            let svc = [
                "Gannetry",
                "Cobble Gate",
                "MireDesk",
                "Wren Ledger",
                "Pallhook",
                "Osric Relay",
            ][v];
            let alias = format!("{svc} Portal");
            let other_svc = format!("{svc} Core");
            s.add_entity(
                &format!("s{v}"),
                "Service",
                svc,
                &[svc.to_string(), alias.clone()],
            )
            .unwrap();
            s.add_entity(
                &format!("t{v}"),
                "Service",
                &other_svc,
                std::slice::from_ref(&other_svc),
            )
            .unwrap();
            let swept = format!(
                "the {} drill {y}",
                ["heron", "basalt", "cinder", "lichen", "surf", "quartz"][v]
            );
            let legacy = format!("Juniper{v} desk");
            let plain = format!("{svc} Hub");
            let twice = format!("Marten{v} feed");
            s.add_entity(&format!("h{v}"), "Service", &plain, std::slice::from_ref(&plain))
                .unwrap();
            s.add_entity(&format!("m{v}"), "Service", &twice, std::slice::from_ref(&twice))
                .unwrap();
            s.add_entity(
                &format!("j{v}"),
                "Service",
                &legacy,
                std::slice::from_ref(&legacy),
            )
            .unwrap();
            // rows: rule A by an alias (undone), rule B (undone), rule A by a name (undone in a pre-SG3-1 audit), rule A (not undone),
            // rule A by a name (undone, nothing changes)
            let rows = [
                (alias.to_uppercase(), d(0)),
                (swept.clone(), d(1)),
                (legacy.to_lowercase(), d(2)),
                (plain.clone(), d(3)),
                (twice.clone(), d(4)),
            ];
            for i in [0, 2, 3, 4] {
                doc(&s, &d(i), &["notes"]);
            }
            doc(
                &s,
                &d(1),
                &[&format!("We run {swept} on Friday."), "The drill moved."],
            );
            let unrelated = format!("sl-{y}1201-unrel{v}");
            doc(&s, &unrelated, &["Nothing about it.", "Still nothing."]);
            for (surf, first) in &rows {
                s.open_clarification(surf, &format!("{first}.md"), "open", None, None, None)
                    .unwrap();
            }
            for f in 0..growth {
                let id = format!("{}-{y}0401-g{f:02}", KINDS[f % 5]);
                doc(
                    &s,
                    &id,
                    &[
                        &format!("Filler {f} text."),
                        &format!("Brackwater Unit {f} again."),
                    ],
                );
                s.open_clarification(&format!("Brackwater Unit {f}"), &id, "open", None, None, None)
                    .unwrap();
            }
            let logs = tempfile::tempdir().unwrap();
            let first = run(&s, false).unwrap();
            assert_eq!(
                first["closed"],
                json!({"A": 4, "B": 1}),
                "v{v} g{growth}: {first}"
            );
            // a person undoes four of the closes; the pre-SG3-1 one loses its evidence, as an audit written before SG3-1 has none
            for i in [0, 1, 2, 4] {
                crate::undo_audit(&s, &aid(&first, &rows[i].0), Some(logs.path())).unwrap();
            }
            s.execute(
                "UPDATE review_audit SET before_json = json_remove(before_json, '$.evidence') WHERE audit_id=?",
                &[json!(aid(&first, &rows[2].0))],
            )
            .unwrap();
            // nothing changed: the undo sticks, at every run
            for n in 0..2 {
                let again = run(&s, false).unwrap();
                assert_eq!(
                    again["closed"],
                    json!({"A": 0, "B": 0}),
                    "v{v} g{growth} run {n}: {again}"
                );
                assert_eq!(again["undone_kept"], json!(4), "v{v} g{growth} run {n}: {again}");
                for i in [0, 1, 2, 4] {
                    assert_eq!(status(&s, &rows[i].0).0, "open", "v{v} run {n}: `{}`", rows[i].0);
                }
                assert_eq!(status(&s, &rows[3].0).0, "auto", "v{v}: a row nobody undid");
            }
            // unrelated evidence changes: still kept
            doc(
                &s,
                &unrelated,
                &["Nothing about it.", "Still nothing.", "Nor now."],
            );
            s.add_entity(
                &format!("u{v}"),
                "Service",
                "Unrelated Thing",
                &["Unrelated Thing".to_string()],
            )
            .unwrap();
            let still = run(&s, false).unwrap();
            assert_eq!(
                still["closed"],
                json!({"A": 0, "B": 0}),
                "v{v} g{growth}: {still}"
            );
            // the evidence of rows 0 and 1 changes: the alias moves to another entity; the first document is revised again
            s.execute(
                "UPDATE entity_aliases SET entity_id=? WHERE entity_id=? AND alias=?",
                &[json!(format!("t{v}")), json!(format!("s{v}")), json!(alias)],
            )
            .unwrap();
            doc(
                &s,
                &d(1),
                &[
                    &format!("We run {swept} on Friday."),
                    "The drill moved.",
                    "The drill moved again.",
                ],
            );
            let changed = run(&s, false).unwrap();
            assert_eq!(
                changed["closed"],
                json!({"A": 1, "B": 1}),
                "v{v} g{growth}: {changed}"
            );
            assert_eq!(
                status(&s, &rows[0].0),
                ("auto".to_string(), json!(format!("t{v}"))),
                "v{v}: new answer"
            );
            assert_eq!(
                status(&s, &rows[1].0).0,
                crate::autoclose::SUPERSEDED,
                "v{v}: new revision"
            );
            assert_eq!(
                status(&s, &rows[2].0).0,
                "open",
                "v{v}: a pre-SG3-1 undo is kept for good"
            );
            assert_eq!(status(&s, &rows[4].0).0, "open", "v{v}: unchanged undo");
            // a close of the new evidence that nobody undid stays closed (the newest close is not undone)
            let last = run(&s, false).unwrap();
            assert_eq!(last["closed"], json!({"A": 0, "B": 0}), "v{v}: {last}");
            assert_eq!(last["undone_kept"], json!(2), "v{v}: {last}");
            assert_eq!(status(&s, &rows[0].0).0, "auto", "v{v}");
            for f in 0..growth {
                assert_eq!(
                    status(&s, &format!("Brackwater Unit {f}")).0,
                    "open",
                    "v{v}: unrelated row {f}"
                );
            }
        }
    }
}
