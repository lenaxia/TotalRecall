//! sg3-fix: class `class_sg3_finish_postpass_writes_on_the_workspace`. `tks daily finish`'s auto-close step
//! (`daily::finish_autoclose`: `postpass::autoclose` under the pull lock, on the workspace opened from its `workspace.json`) closes the
//! rows SG-3's rules answer ON DISK, reports no `error` and adds no digest failure line, and its decisions undo. The SG-3 class test
//! called `tks_triage::autoclose::run` on an in-memory store, so the wrapper's read-only open went unseen. 6 worlds (mail / ticket /
//! meeting / chat / design documents, 2029-2031, invented names) x 0 / 30 unrelated rows; near-misses stay open (two entities, a part
//! of a name, an unrevised document, the extractor's wording). Second class `class_postpass_store_open_matches_its_writes`: every
//! post-pass of `postpass.rs` that opens the store read-only is one that only reads it (today `anchors`, whose writes are event files).
#![allow(clippy::unwrap_used, clippy::panic, clippy::too_many_lines)] // class tests: a test fails by panicking

use serde_json::json;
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

fn status(s: &SqliteStore, surface: &str) -> String {
    let r = s
        .query(
            "SELECT status FROM clarifications WHERE surface=?",
            &[json!(surface)],
        )
        .unwrap();
    row_str(&r[0], "status").unwrap_or_default().to_string()
}

#[test]
fn class_sg3_finish_postpass_writes_on_the_workspace() {
    for v in 0..6usize {
        for growth in [0usize, 30] {
            let dir = tempfile::tempdir().unwrap();
            let mut pol = tks_workspace::WorkspacePolicies::default();
            pol.auto_promotion.enabled = false;
            let ws = tks_workspace::Workspace::create(dir.path(), Some("t"), Some(pol), None, false, None)
                .unwrap();
            let root = ws.root.clone().unwrap();
            let s = ws.open_store_raw(false).unwrap();
            let y = 2029 + v % 3;
            let k = |i: usize| KINDS[(v + i) % KINDS.len()];
            let d = |i: usize| format!("{}-{y}0{}2{v}-0{i}", k(i), 1 + i % 8);
            let name = [
                "Brannoc Tealby",
                "Odile Marsk",
                "Ferenc Ubaldo",
                "Yarrow Penhale",
                "Imke Sorrel",
                "Caspian Drue",
            ][v];
            let svc = [
                "Glimmerbank",
                "Rookfield Hub",
                "Partwell",
                "Sable Index",
                "Mirefold",
                "Kestrane Bus",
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
            s.add_entity(&format!("x{v}"), "Project", "Corrib", &["Corrib".to_string()])
                .unwrap();
            s.add_entity(&format!("z{v}"), "Service", "Corrib Svc", &["corrib".to_string()])
                .unwrap();
            let gone = format!(
                "the {} audit {y}",
                ["heath", "loam", "cinder", "sedge", "brook", "shale"][v]
            );
            let unrevised = format!("Tamsin{v} queue");
            let worded = format!("the check-in on the Plover{v} cutover");
            // (surface, first doc, status after finish; None = stays open)
            let rows: Vec<(String, String, Option<&str>)> = vec![
                (name.to_uppercase(), d(0), Some("auto")), // A: the name, another case
                (format!("{}  api", svc.to_lowercase()), d(1), Some("auto")), // A: an alias, other spacing and case
                ("corrib".into(), d(2), None),                                // two entities
                (name.split(' ').nth(1).unwrap().to_string(), d(3), None),    // a part of a name
                (gone.clone(), d(4), Some(tks_triage::autoclose::SUPERSEDED)), // B
                (unrevised.clone(), d(5), None),                              // not revised
                (worded.clone(), d(6), None),                                 // no revision ever held it
            ];
            doc(&s, &d(0), &["a"]);
            doc(&s, &d(1), &["b"]);
            doc(&s, &d(2), &["c"]);
            doc(&s, &d(3), &["d"]);
            doc(
                &s,
                &d(4),
                &[&format!("We begin {gone} next week."), "The work was dropped."],
            );
            doc(&s, &d(5), &["Nothing named here."]);
            doc(
                &s,
                &d(6),
                &["Plover cutover: we will check in.", "Plover cutover finished."],
            );
            for (surf, first, _) in &rows {
                s.open_clarification(surf, &format!("{first}.md"), "open", None, None, None)
                    .unwrap();
            }
            for f in 0..growth {
                let id = format!("{}-{y}0401-u{f:02}", KINDS[f % 5]);
                doc(
                    &s,
                    &id,
                    &[&format!("Filler {f}."), &format!("Harlow Bay {f} still on.")],
                );
                s.open_clarification(&format!("Harlow Bay {f}"), &id, "open", None, None, None)
                    .unwrap();
            }
            drop(s);
            let o = crate::daily::Opts {
                workspace: root.clone(),
                config: root.join("tks-agent.toml"),
                run_root: root.join("runs"),
                run: None,
                backup_dest: String::new(),
                keep: 14,
                review_dir: String::new(),
                pull_lock_wait: 1.0,
                mcp_cmd: None,
            };
            let mut failures: Vec<String> = Vec::new();
            let rep = crate::daily::finish_autoclose(&o, &mut failures);
            assert!(rep.get("error").is_none(), "v{v} g{growth}: {rep}");
            assert!(failures.is_empty(), "v{v} g{growth}: {failures:?}");
            assert_eq!(rep["closed"], json!({"A": 2, "B": 1}), "v{v} g{growth}: {rep}");
            // the rows closed on disk: a new open of the workspace's store sees them
            let s = ws.open_store_raw(true).unwrap();
            for (surf, _, want) in &rows {
                assert_eq!(
                    status(&s, surf),
                    want.unwrap_or("open"),
                    "v{v} g{growth} `{surf}`"
                );
            }
            for f in 0..growth {
                assert_eq!(
                    status(&s, &format!("Harlow Bay {f}")),
                    "open",
                    "v{v}: unrelated row {f}"
                );
            }
            drop(s);
            // the next finish closes nothing more and reports no failure
            let again = crate::daily::finish_autoclose(&o, &mut failures);
            assert_eq!(again["closed"], json!({"A": 0, "B": 0}), "v{v}: {again}");
            assert!(failures.is_empty(), "v{v}: {failures:?}");
            // every decision undoes: the row is open again
            let s = ws.open_store_raw(false).unwrap();
            let logs = tempfile::tempdir().unwrap();
            for x in rep["decisions"].as_array().unwrap() {
                let Some(aid) = x["audit_id"].as_str() else {
                    continue;
                };
                tks_triage::undo_audit(&s, aid, Some(logs.path())).unwrap();
                let surf = x["surface"].as_str().unwrap();
                assert_eq!(status(&s, surf), "open", "v{v}: undo `{surf}`");
            }
            assert!(
                rows.iter().all(|(surf, _, _)| status(&s, surf) == "open"),
                "v{v}: after undo"
            );
            drop(s);
            // SG3-1 (debt10-fix SG3-UNDO): the next finish keeps a person's undo; nothing changed, so nothing closes again
            let after = crate::daily::finish_autoclose(&o, &mut failures);
            assert_eq!(after["closed"], json!({"A": 0, "B": 0}), "v{v}: {after}");
            assert_eq!(after["undone_kept"], json!(3), "v{v}: {after}");
            let s = ws.open_store_raw(true).unwrap();
            assert!(
                rows.iter().all(|(surf, _, _)| status(&s, surf) == "open"),
                "v{v}: an undone close came back"
            );
        }
    }
}

/// Every `pub fn` of `postpass.rs` that opens the store read-only must be one that only reads it; a new writing post-pass that copies
/// a read-only open fails here (sg3-fix: `autoclose` did).
#[test]
fn class_postpass_store_open_matches_its_writes() {
    const READ_ONLY: [&str; 1] = ["anchors"]; // the store is only queried; its writes are event files under corpus/
    let src = include_str!("postpass.rs");
    let mut seen = Vec::new();
    for part in src.split("\npub fn ").skip(1) {
        let name: String = part
            .chars()
            .take_while(|c| c.is_alphanumeric() || *c == '_')
            .collect();
        let body = part.split("\n}\n").next().unwrap_or("");
        if body.contains("open_store_raw(true)") {
            assert!(
                READ_ONLY.contains(&name.as_str()),
                "postpass::{name} opens the store read-only"
            );
            seen.push(name);
        }
    }
    assert_eq!(seen, ["anchors"], "the read-only list is current");
    // near-misses the scan must not trip on: the writing post-passes open read-write
    for w in ["autoclose", "prune_responses", "fixes", "prune_pending"] {
        let part = src.split(&format!("\npub fn {w}(")).nth(1).unwrap();
        let body = part.split("\n}\n").next().unwrap();
        assert!(body.contains("open_store_raw(false)"), "postpass::{w}");
    }
}
