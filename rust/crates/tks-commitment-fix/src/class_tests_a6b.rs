//! Class test of A6b-3 (`rule_addressee`'s causative branch, blind audit #6 W7-A09, a DEV set): the reader's promise to have another
//! person do something (`I will have Ysolde prioritize X`), stored with that person as its owner, is the reader's commitment; the rule
//! binds its owner to the reader, the apply writes it with an undo. Generated workspaces, invented names, years 2029-2031; near-misses
//! for each condition; a corpus-growth variant (x 0 / 30 unrelated documents).
#![allow(
    clippy::too_many_lines,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::format_push_string
)] // class tests: a table of synthetic variants

use std::path::{Path, PathBuf};

use serde_json::{Map, Value, json};
use tks_store::{OpenMode, SqliteStore, Store};
use tks_workspace::Workspace;

use crate::ops;

const ME: &str = "Tull, Brannoc <btull@example.com>";
const YS: &str = "Marr, Ysolde <ymarr@example.com>";
const CR: &str = "Rook, Caspian <crook@example.com>";

fn layout(parent: &Path) -> PathBuf {
    let root = parent.join("ws");
    std::fs::create_dir_all(root.join("docs")).unwrap();
    std::fs::create_dir_all(root.join("out")).unwrap();
    std::fs::write(root.join("seed.json"), "{}").unwrap();
    std::fs::write(root.join("manifest.json"), "{}").unwrap();
    let wj = json!({"created_at": "2030-01-01T00:00:00Z", "location": {"backend": "sqlite", "path": "tks.db"}, "name": "ws",
                    "ontology_version": 5, "poc": {"corpus_dir": ".", "out_dir": "out"},
                    "policies": {"poc": {"owner": "btull"}}});
    std::fs::write(root.join("workspace.json"), wj.to_string()).unwrap();
    root
}

fn add_doc(root: &Path, doc: &str, date: &str, text: &str) {
    std::fs::write(root.join("docs").join(format!("{doc}.md")), text).unwrap();
    let p = root.join("manifest.json");
    let mut m: Map<String, Value> = serde_json::from_str(&std::fs::read_to_string(&p).unwrap()).unwrap();
    m.insert(
        doc.into(),
        json!({"file": format!("{doc}.md"), "date": date, "title": doc}),
    );
    std::fs::write(&p, Value::Object(m).to_string()).unwrap();
}

/// A document of `source` (`slack`, `email`) with `msgs` = `(author, HH:MM, text)` in order.
fn convo(source: &str, chan: &str, date: &str, msgs: &[(&str, &str, &str)]) -> String {
    let mut t = format!("Source: {source}\nSubject: {chan}: conversation\nDate: {date}\nChannel: {chan}\n\n");
    for (a, hm, x) in msgs {
        t.push_str(&format!("--- {a} @ {date}T{hm}:00Z\n{x}\n\n"));
    }
    t
}

/// (variant, source, author of the message, quote, kind, status, owner surface, owner id, expected: bound to the reader)
type Case = (
    &'static str,
    &'static str,
    &'static str,
    &'static str,
    &'static str,
    &'static str,
    &'static str,
    &'static str,
    bool,
);

fn cases() -> Vec<Case> {
    vec![
        (
            "will have",
            "slack",
            ME,
            "I will have Ysolde prioritize the Larch region build in March.",
            "action",
            "planned",
            "Ysolde",
            "ymarr",
            true,
        ),
        (
            "'ll get ... to",
            "slack",
            ME,
            "I'll get Caspian to look at the Quarry alarms today",
            "action",
            "open",
            "Caspian Rook",
            "crook",
            true,
        ),
        (
            "going to ask ... to",
            "slack",
            ME,
            "I'm going to ask Ysolde to own the Saltash cutover",
            "action",
            "open",
            "Marr, Ysolde",
            "ymarr",
            true,
        ),
        (
            "am going to have",
            "email",
            ME,
            "I am going to have Caspian review the Tidewell plan first.",
            "action",
            "open",
            "Caspian",
            "crook",
            true,
        ),
        (
            "will also have",
            "slack",
            ME,
            "Thanks. I will also have Ysolde send the Ivel numbers.",
            "action",
            "open",
            "Ysolde Marr",
            "ymarr",
            true,
        ),
        (
            "@-name",
            "slack",
            ME,
            "I'll have @Caspian take the Pellow on-call swap",
            "action",
            "open",
            "Caspian",
            "crook",
            true,
        ),
        // near-misses
        (
            "someone else's words",
            "slack",
            YS,
            "I will have Caspian look at the Brisk logs",
            "action",
            "open",
            "Caspian",
            "crook",
            false,
        ),
        (
            "another owner than the one named",
            "slack",
            ME,
            "I will have Ysolde check the Ossory backups",
            "action",
            "open",
            "Caspian",
            "crook",
            false,
        ),
        (
            "not causative",
            "slack",
            ME,
            "Ysolde will prioritize the Wexcombe build",
            "action",
            "open",
            "Ysolde",
            "ymarr",
            false,
        ),
        (
            "unnamed doer",
            "slack",
            ME,
            "I'll have someone reach out to you about Fenwick",
            "action",
            "open",
            "someone",
            "",
            false,
        ),
        (
            "done",
            "slack",
            ME,
            "I will have Ysolde prioritize the Larch canary",
            "action",
            "done",
            "Ysolde",
            "ymarr",
            false,
        ),
        (
            "a decision",
            "slack",
            ME,
            "I will have Caspian lead the Quarry review",
            "decision",
            "open",
            "Caspian",
            "crook",
            false,
        ),
        (
            "quoted region",
            "slack",
            ME,
            "> I will have Ysolde fix the Saltash alarm",
            "action",
            "open",
            "Ysolde",
            "ymarr",
            false,
        ),
    ]
}

/// A6b-3 (class `a causative promise is the speaker's`).
#[test]
fn class_a_causative_promise_is_the_speakers() {
    for grow in [0usize, 30] {
        let tmp = tempfile::tempdir().unwrap();
        let root = layout(tmp.path());
        let ws = Workspace::open(&root, false, None).unwrap();
        let st = SqliteStore::open(&ws.db_path, OpenMode::ReadWrite, "2031-01-10T00:00:00Z").unwrap();
        for (id, name, aliases) in [
            ("btull", "Brannoc Tull", vec!["Brannoc", "Tull, Brannoc"]),
            ("ymarr", "Ysolde Marr", vec!["Ysolde", "Marr, Ysolde"]),
            ("crook", "Caspian Rook", vec!["Caspian", "Rook, Caspian"]),
        ] {
            let a: Vec<String> = aliases.iter().map(|x| (*x).to_string()).collect();
            st.add_entity(id, "Person", name, &a).unwrap();
        }
        let cs = cases();
        for (i, (_, src, author, quote, kind, status, surface, eid, _)) in cs.iter().enumerate() {
            let doc = format!("d{i:02}");
            let date = format!("2030-0{}-{:02}", 1 + i % 9, 2 + i);
            let other = if *author == ME { YS } else { ME };
            add_doc(
                &root,
                &doc,
                &date,
                &convo(
                    src,
                    "DM with Ysolde Marr",
                    &date,
                    &[
                        (other, "09:00", "where are we on this?"),
                        (author, "09:05", quote),
                        (CR, "09:06", "ok"),
                    ],
                ),
            );
            st.execute(
                "INSERT INTO commitments (rec_id, kind, text, owner_surface, owner_entity_id, status, source_doc, observed_at, quote, \
                 extractor_ver) VALUES (?,?,?,?,?,?,?,?,?,?)",
                &[json!(format!("r{i:02}")), json!(kind), json!(format!("Brannoc will have it done ({i}).")), json!(surface),
                  if eid.is_empty() { Value::Null } else { json!(eid) }, json!(status), json!(doc), json!(date),
                  json!(quote.trim_start_matches("> ")), json!("t")],
            )
            .unwrap();
        }
        for g in 0..grow {
            let doc = format!("g{g:02}");
            add_doc(
                &root,
                &doc,
                "2030-02-01",
                &convo(
                    "slack",
                    "#ossory",
                    "2030-02-01",
                    &[(CR, "09:00", &format!("Ossory backup rotation {g} is done."))],
                ),
            );
            st.execute(
                "INSERT INTO commitments (rec_id, kind, text, owner_surface, owner_entity_id, status, source_doc, observed_at, quote, \
                 extractor_ver) VALUES (?,?,?,?,?,?,?,?,?,?)",
                &[json!(format!("gr{g:02}")), json!("action"), json!("Caspian will rotate the Ossory backups."), json!("Caspian"),
                  json!("crook"), json!("open"), json!(doc), json!("2030-02-01"), json!(format!("I will have the Ossory rotation {g} done")), json!("t")],
            )
            .unwrap();
        }
        let plan = ops::plan(
            &st,
            &ws,
            &["addressee"],
            None,
            chrono::NaiveDate::from_ymd_opt(2031, 1, 10),
        )
        .unwrap();
        let corr = plan["corrections"].as_object().unwrap();
        for (i, (name, .., want)) in cs.iter().enumerate() {
            let got = corr.get(&format!("r{i:02}"));
            assert_eq!(got.is_some(), *want, "{name} (+{grow}): {got:?}");
            if let Some(c) = got {
                assert_eq!(c["set"]["owner_entity_id"], json!("btull"), "{name}");
                assert_eq!(c["set"]["owner_surface"], json!("Brannoc Tull"), "{name}");
            }
        }
        assert_eq!(
            corr.len(),
            cs.iter().filter(|c| c.8).count(),
            "+{grow}: nothing else changes"
        );
        let undo = root.join("out").join("undo.json");
        ops::apply(&st, &ws, &plan, &undo, false).unwrap();
        let again = ops::plan(
            &st,
            &ws,
            &["addressee"],
            None,
            chrono::NaiveDate::from_ymd_opt(2031, 1, 10),
        )
        .unwrap();
        assert!(again["corrections"].as_object().unwrap().is_empty(), "converges");
        ops::undo(&st, &ws, &undo, false).unwrap();
        let row = st
            .query(
                "SELECT owner_entity_id, owner_surface FROM commitments WHERE rec_id='r00'",
                &[],
            )
            .unwrap()
            .remove(0);
        assert_eq!(row["owner_entity_id"], json!("ymarr"), "undo");
        assert_eq!(row["owner_surface"], json!("Ysolde"), "undo");
    }
}
