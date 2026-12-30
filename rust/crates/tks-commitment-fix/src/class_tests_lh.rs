//! Class test of LH-1 (`rule_addressee`'s hand-off branch, blind audit #5 A4, a DEV set): another person's `let's` proposal, stored as
//! a `decision`, in a message spoken to the reader, whose act falls to the reader (the proposal is conditioned on the reader's state,
//! the speaker keeps the later step, or the reader's next message takes it on) is an action of the reader; the apply writes it with
//! an undo. Generated workspaces, invented names, years 2029-2031; near-misses for each condition; a corpus-growth variant (x 0 / 30
//! unrelated documents).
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

/// A slack document of channel `chan` with `msgs` = `(author, text)` in order, a minute apart.
fn convo(chan: &str, date: &str, msgs: &[(&str, &str)]) -> String {
    let mut t = format!("Source: slack\nSubject: {chan}: conversation\nDate: {date}\nChannel: {chan}\n\n");
    for (i, (a, x)) in msgs.iter().enumerate() {
        t.push_str(&format!("--- {a} @ {date}T09:{i:02}:00Z\n{x}\n\n"));
    }
    t
}

/// A variant: its name, the channel, the messages (the one holding the quote among them), the quote, the stored kind, status and
/// owner, and whether the row becomes the reader's action.
struct Case {
    name: &'static str,
    chan: &'static str,
    msgs: Vec<(&'static str, &'static str)>,
    quote: &'static str,
    kind: &'static str,
    status: &'static str,
    owner: &'static str,
    want: bool,
}

fn case(
    name: &'static str,
    chan: &'static str,
    msgs: Vec<(&'static str, &'static str)>,
    quote: &'static str,
    (kind, status, owner): (&'static str, &'static str, &'static str),
    want: bool,
) -> Case {
    Case {
        name,
        chan,
        msgs,
        quote,
        kind,
        status,
        owner,
        want,
    }
}

const DEC: (&str, &str, &str) = ("decision", "planned", "");

fn cases() -> Vec<Case> {
    let lines = "let's put the Brisk numbers in the tracker\nrow 1: Brisk east\nrow 2: Brisk west\nrow 3: Brisk north\nrow 4: \
                 Brisk south\nrow 5: Brisk core\nrow 6: Brisk edge\nand I can go reconcile them later";
    vec![
        case(
            "you-condition, a two-person channel",
            "#ysolde-direct",
            vec![
                (
                    ME,
                    "I can't open the Quarry console, it says protected. Can you add me?",
                ),
                (
                    YS,
                    "if you dont have access lets just paste the Quarry alarm list in a doc",
                ),
            ],
            "if you dont have access lets just paste the Quarry alarm list in a doc",
            DEC,
            true,
        ),
        case(
            "speaker keeps the later step, a DM",
            "DM with Ysolde Marr",
            vec![
                (ME, "the Saltash changes are ready"),
                (
                    YS,
                    "let's put the Saltash changes in a spreadsheet and I can go apply them on Friday",
                ),
            ],
            "let's put the Saltash changes in a spreadsheet and I can go apply them on Friday",
            DEC,
            true,
        ),
        case(
            "the reader takes it on",
            "DM with Ysolde Marr",
            vec![(YS, "lets file a ticket for the Ivel outage"), (ME, "will do")],
            "lets file a ticket for the Ivel outage",
            ("decision", "open", ""),
            true,
        ),
        case(
            "let us, since you",
            "DM with Ysolde Marr",
            vec![
                (ME, "I still have the Pellow keys"),
                (
                    YS,
                    "Since you have the Pellow keys, let us just rotate them before the audit",
                ),
            ],
            "Since you have the Pellow keys, let us just rotate them before the audit",
            DEC,
            true,
        ),
        case(
            "the speaker as owner, ok I'll",
            "DM with Ysolde Marr",
            vec![
                (YS, "let's write up the Tidewell runbook this week"),
                (ME, "ok I'll draft it tonight"),
            ],
            "let's write up the Tidewell runbook this week",
            ("decision", "open", "Ysolde Marr"),
            true,
        ),
        case(
            "answers the reader, then and I will",
            "#fenwick-pair",
            vec![
                (ME, "who sends the Fenwick summary?"),
                (
                    YS,
                    "lets just send it from your alias, then I will forward it to the leads",
                ),
            ],
            "lets just send it from your alias, then I will forward it to the leads",
            ("decision", "hedged", ""),
            true,
        ),
        // near-misses
        case(
            "the reader's own let's",
            "DM with Ysolde Marr",
            vec![
                (YS, "I can't open the Quarry console"),
                (
                    ME,
                    "if you dont have access lets just paste the Quarry list in a doc",
                ),
            ],
            "if you dont have access lets just paste the Quarry list in a doc",
            DEC,
            false,
        ),
        case(
            "a joint verb",
            "DM with Ysolde Marr",
            vec![
                (ME, "I can't make Tuesday"),
                (YS, "if you can't make it let's meet Thursday instead"),
            ],
            "if you can't make it let's meet Thursday instead",
            DEC,
            false,
        ),
        case(
            "an opinion condition, no taking",
            "DM with Ysolde Marr",
            vec![
                (YS, "if you agree let's ship the Larch canary"),
                (ME, "sounds good"),
            ],
            "if you agree let's ship the Larch canary",
            DEC,
            false,
        ),
        case(
            "not spoken to the reader (a channel of three)",
            "#wexcombe",
            vec![
                (CR, "the Wexcombe sheet is locked"),
                (
                    YS,
                    "if you dont have access lets just put the Wexcombe rows in a doc",
                ),
                (ME, "fyi"),
            ],
            "if you dont have access lets just put the Wexcombe rows in a doc",
            DEC,
            false,
        ),
        case(
            "another person @-mentioned",
            "DM with Ysolde Marr",
            vec![
                (ME, "the Ossory fleet is protected"),
                (
                    YS,
                    "@Caspian if you dont have access lets just list the Ossory hosts in a doc",
                ),
            ],
            "@Caspian if you dont have access lets just list the Ossory hosts in a doc",
            DEC,
            false,
        ),
        case(
            "a third person's decision",
            "DM with Ysolde Marr",
            vec![
                (ME, "the Brisk fleet is protected"),
                (
                    YS,
                    "if you dont have access lets just list the Brisk hosts in a doc",
                ),
            ],
            "if you dont have access lets just list the Brisk hosts in a doc",
            ("decision", "planned", "Caspian Rook"),
            false,
        ),
        case(
            "made (done)",
            "DM with Ysolde Marr",
            vec![
                (ME, "the Larch sheet is locked"),
                (
                    YS,
                    "if you dont have access lets just copy the Larch rows to a doc",
                ),
            ],
            "if you dont have access lets just copy the Larch rows to a doc",
            ("decision", "done", ""),
            false,
        ),
        case(
            "the speaker keeps the act",
            "DM with Ysolde Marr",
            vec![
                (ME, "should we flip Ivel to BUILD?"),
                (
                    YS,
                    "let's park the Ivel change for now. I'll flip it when the stages are ready",
                ),
            ],
            "let's park the Ivel change for now. I'll flip it when the stages are ready",
            DEC,
            false,
        ),
        case(
            "the reader answers without taking it",
            "DM with Ysolde Marr",
            vec![
                (YS, "lets file a ticket for the Saltash outage"),
                (ME, "hmm, not sure we need one"),
            ],
            "lets file a ticket for the Saltash outage",
            DEC,
            false,
        ),
        case(
            "the proposal does not open the quote",
            "DM with Ysolde Marr",
            vec![
                (ME, "could he finish on Tuesday?"),
                (
                    YS,
                    "Yes he could. Given the deadline let's try to get the Tidewell case moved quickly",
                ),
                (ME, "will do"),
            ],
            "Yes he could. Given the deadline let's try to get the Tidewell case moved quickly",
            DEC,
            false,
        ),
        case(
            "a long paste",
            "DM with Ysolde Marr",
            vec![(ME, "here are the Brisk rows"), (YS, lines)],
            "let's put the Brisk numbers in the tracker",
            DEC,
            false,
        ),
    ]
}

/// LH-1 (class `a let's proposal handed to the reader is the reader's action`).
#[test]
fn class_a_lets_proposal_handed_to_the_reader_is_the_readers_action() {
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
        for (i, c) in cs.iter().enumerate() {
            let doc = format!("d{i:02}");
            let date = format!("2030-0{}-{:02}", 1 + i % 9, 2 + i);
            add_doc(&root, &doc, &date, &convo(c.chan, &date, &c.msgs));
            st.execute(
                "INSERT INTO commitments (rec_id, kind, text, owner_surface, owner_entity_id, status, source_doc, observed_at, quote, \
                 extractor_ver) VALUES (?,?,?,?,?,?,?,?,?,?)",
                &[json!(format!("r{i:02}")), json!(c.kind), json!(format!("The rows go into a shared document ({i}).")),
                  if c.owner.is_empty() { Value::Null } else { json!(c.owner) }, Value::Null, json!(c.status), json!(doc),
                  json!(date), json!(c.quote), json!("t")],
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
                    "#ossory",
                    "2030-02-01",
                    &[
                        (CR, "the Ossory backups rotated"),
                        (YS, "let's archive the Ossory logs next"),
                    ],
                ),
            );
            st.execute(
                "INSERT INTO commitments (rec_id, kind, text, owner_surface, owner_entity_id, status, source_doc, observed_at, quote, \
                 extractor_ver) VALUES (?,?,?,?,?,?,?,?,?,?)",
                &[json!(format!("gr{g:02}")), json!("decision"), json!("The Ossory logs are archived next."), Value::Null,
                  Value::Null, json!("planned"), json!(doc), json!("2030-02-01"), json!("let's archive the Ossory logs next"),
                  json!("t")],
            )
            .unwrap();
        }
        let today = chrono::NaiveDate::from_ymd_opt(2031, 1, 10);
        let plan = ops::plan(&st, &ws, &["addressee"], None, today).unwrap();
        let corr = plan["corrections"].as_object().unwrap();
        for (i, c) in cs.iter().enumerate() {
            let got = corr.get(&format!("r{i:02}"));
            assert_eq!(got.is_some(), c.want, "{} (+{grow}): {got:?}", c.name);
            if let Some(x) = got {
                assert_eq!(x["set"]["kind"], json!("action"), "{}", c.name);
                assert_eq!(x["set"]["owner_entity_id"], json!("btull"), "{}", c.name);
                assert_eq!(x["set"]["owner_surface"], json!("Brannoc Tull"), "{}", c.name);
                assert!(x["set"].get("status").is_none(), "{}: the status stays", c.name);
            }
        }
        assert_eq!(
            corr.len(),
            cs.iter().filter(|c| c.want).count(),
            "+{grow}: nothing else changes"
        );
        let undo = root.join("out").join("undo.json");
        ops::apply(&st, &ws, &plan, &undo, false).unwrap();
        let again = ops::plan(&st, &ws, &["addressee"], None, today).unwrap();
        assert!(again["corrections"].as_object().unwrap().is_empty(), "converges");
        ops::undo(&st, &ws, &undo, false).unwrap();
        let row = st
            .query(
                "SELECT kind, owner_entity_id, owner_surface FROM commitments WHERE rec_id='r00'",
                &[],
            )
            .unwrap()
            .remove(0);
        assert_eq!(row["kind"], json!("decision"), "undo");
        assert_eq!(row["owner_entity_id"], Value::Null, "undo");
    }
}
