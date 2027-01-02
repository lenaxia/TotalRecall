//! Class test of D45: an ask in a group direct message (several people, no channel name) is the reader's when it is spoken to
//! them: by name, by `you` in an answer to the reader's message, by an @-mention, in a reply to the reader's post, or in a
//! conversation whose header names one other person only (the reader and that person are the only people it names: `Group DM
//! with <Name>`, read as a direct message). An ask that opens with the name of another participant is spoken to that person, even
//! right after the reader's message (OA-1 bound it to the reader). A question worded for everyone there stays nobody's own to do
//! (as `request_to_you` reads `you all`). Near misses: an ask of another member by name or by @ after the reader's message, a
//! request worded for a group, the reader's own message, an unnamed ask in a three-person conversation the reader did not speak
//! in. Each world runs the real fix plan (`addressee`) and apply, then reads `commitments.asks`; x 0 / 20 unrelated documents.
//! Invented people, years 2029-2031.
#![allow(
    clippy::too_many_lines,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::type_complexity
)] // class tests

use std::fmt::Write as _;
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
        json!({"file": format!("{doc}.md"), "date": date, "title": doc, "type": "NOTE"}),
    );
    std::fs::write(&p, Value::Object(m).to_string()).unwrap();
}

fn add_row(st: &SqliteStore, rid: &str, doc: &str, date: &str, quote: &str, stated_by: &str) {
    st.execute(
        "INSERT INTO commitments (rec_id, kind, text, status, source_doc, observed_at, quote, extractor_ver, stated_by, stated_at) \
         VALUES (?,?,?,?,?,?,?,?,?,?)",
        &[
            json!(rid),
            json!("action"),
            json!(format!("Someone is asked: {quote}")),
            json!("open"),
            json!(doc),
            json!(format!("{date}T00:00:00Z")),
            json!(quote),
            json!("t"),
            json!(stated_by),
            json!(date),
        ],
    )
    .unwrap();
}

/// A chat document under the header the chat pull writes; `msgs` = `(author, HH:MM, text)` in order. `thread`: the source key of
/// a thread (`sl-<channel>-<ts>`) instead of a day.
fn chat(chan: &str, date: &str, thread: bool, msgs: &[(&str, &str, &str)]) -> String {
    let id = if thread {
        format!("sl-G0QUILL01-{}.000100", 1_900_000_000)
    } else {
        format!("sl-G0QUILL01-{}", date.replace('-', ""))
    };
    let mut t =
        format!("Source: slack\nId: {id}\nSubject: {chan}: conversation\nDate: {date}\nChannel: {chan}\n\n");
    for (a, hm, x) in msgs {
        let _ = write!(t, "--- {a} @ {date}T{hm}:00Z\n{x}\n\n");
    }
    t
}

fn seed(st: &SqliteStore) {
    for (id, name, aliases) in [
        ("btull", "Brannoc Tull", vec!["Brannoc", "Tull, Brannoc"]),
        ("ymarr", "Ysolde Marr", vec!["Ysolde", "Marr, Ysolde"]),
        ("crook", "Caspian Rook", vec!["Caspian", "Rook, Caspian"]),
    ] {
        let a: Vec<String> = aliases.iter().map(|x| (*x).to_string()).collect();
        st.add_entity(id, "Person", name, &a).unwrap();
    }
}

const GROUP3: &str = "Group DM with Caspian Rook, Ysolde Marr";
const GROUP2: &str = "Group DM with Ysolde Marr";

/// (variant, document, the quote of the row, its author, the reader's ask?)
type Case = (&'static str, String, &'static str, &'static str, bool);

fn cases() -> Vec<Case> {
    let d = "2030-04-17";
    vec![
        (
            "by name, the reader silent",
            chat(
                GROUP3,
                d,
                false,
                &[
                    (CR, "09:00", "The Quarry budget review is on Friday."),
                    (
                        YS,
                        "09:05",
                        "Brannoc, can you send the Quarry budget sheet by Thursday?",
                    ),
                ],
            ),
            "Brannoc, can you send the Quarry budget sheet by Thursday?",
            YS,
            true,
        ),
        (
            "you, answering the reader's message",
            chat(
                GROUP3,
                d,
                false,
                &[
                    (ME, "09:00", "I drafted the Quarry rollout plan."),
                    (YS, "09:04", "nice, could you add the Quarry cost table to it?"),
                ],
            ),
            "could you add the Quarry cost table to it?",
            YS,
            true,
        ),
        (
            "an @-mention of the reader",
            chat(
                GROUP3,
                d,
                false,
                &[
                    (CR, "09:00", "CR for the Quarry importer is up."),
                    (
                        YS,
                        "09:03",
                        "@Brannoc Tull can you review the Quarry importer CR today?",
                    ),
                ],
            ),
            "@Brannoc Tull can you review the Quarry importer CR today?",
            YS,
            true,
        ),
        (
            "near miss: a question to everyone there",
            chat(
                GROUP3,
                d,
                false,
                &[(
                    YS,
                    "09:00",
                    "Can you all add your Quarry on-call dates to the sheet?",
                )],
            ),
            "Can you all add your Quarry on-call dates to the sheet?",
            YS,
            false,
        ),
        (
            "a reply in a thread to the reader",
            chat(
                GROUP3,
                d,
                true,
                &[
                    (ME, "10:00", "Here is the Quarry design doc for the offsite."),
                    (CR, "10:02", "Need access"),
                ],
            ),
            "Need access",
            CR,
            true,
        ),
        (
            "one other person named, the reader silent",
            chat(
                GROUP2,
                d,
                false,
                &[(
                    YS,
                    "23:12",
                    "Hi, can we please consider adding the Quarry team to this access rule?",
                )],
            ),
            "can we please consider adding the Quarry team to this access rule?",
            YS,
            true,
        ),
        (
            "one other person named, please",
            chat(
                GROUP2,
                "2031-02-03",
                false,
                &[(
                    YS,
                    "08:12",
                    "Please approve the Quarry expense report when you get a chance.",
                )],
            ),
            "Please approve the Quarry expense report when you get a chance.",
            YS,
            true,
        ),
        // near misses
        (
            "near miss: an ask of another member by name, after the reader's message",
            chat(
                GROUP3,
                d,
                false,
                &[
                    (ME, "09:00", "Quarry invoices are due this week."),
                    (
                        YS,
                        "09:02",
                        "Caspian, could you send the Quarry invoice to finance?",
                    ),
                ],
            ),
            "Caspian, could you send the Quarry invoice to finance?",
            YS,
            false,
        ),
        (
            "near miss: an ask of another member by @, after the reader's message",
            chat(
                GROUP3,
                "2029-11-20",
                false,
                &[
                    (ME, "09:00", "Quarry invoices are due this week."),
                    (
                        YS,
                        "09:02",
                        "@Caspian Rook can you send the Quarry invoice to finance?",
                    ),
                ],
            ),
            "@Caspian Rook can you send the Quarry invoice to finance?",
            YS,
            false,
        ),
        (
            "near miss: one other person named, worded for a group",
            chat(
                GROUP2,
                d,
                false,
                &[(
                    YS,
                    "09:00",
                    "I wanted to run the Quarry training past you folks to get feedback.",
                )],
            ),
            "I wanted to run the Quarry training past you folks to get feedback.",
            YS,
            false,
        ),
        (
            "near miss: one other person named, the message greets a team and copies others",
            chat(
                GROUP2,
                "2030-12-02",
                false,
                &[(
                    YS,
                    "22:26",
                    "Hey team, the Quarry peering change is still waiting in your pipeline.\nPlease let us know if there are any issues with promoting it.\ncc @Caspian Rook",
                )],
            ),
            "Please let us know if there are any issues with promoting it.",
            YS,
            false,
        ),
        (
            "near miss: one other person named, the reader's own message",
            chat(
                GROUP2,
                d,
                false,
                &[(ME, "09:00", "Can you please send me the Quarry export?")],
            ),
            "Can you please send me the Quarry export?",
            ME,
            false,
        ),
        (
            "near miss: three people, the reader silent, no name",
            chat(
                GROUP3,
                d,
                false,
                &[
                    (CR, "09:00", "The Quarry export failed again."),
                    (YS, "09:02", "can you rerun the Quarry export?"),
                ],
            ),
            "can you rerun the Quarry export?",
            YS,
            false,
        ),
    ]
}

fn asks(root: &Path, as_of: &str) -> Map<String, Value> {
    let _ = crate::register_hooks();
    let ws = Workspace::open(root, true, None).unwrap();
    let store = ws.open_store_raw(true).unwrap();
    let prov = tks_engine::read::Provenance::default();
    let rt = tks_engine::read::Retriever::new(&store, Some(&ws.corpus_dir), &prov).unwrap();
    let a = json!({"as_of": as_of, "include_done": true, "include_stale": true, "include_involved": true, "include_lapsed": true,
                   "limit": 200, "max_bytes": 60000});
    let v = tks_asks::commitments_asks(&rt, as_of, a.as_object().unwrap()).unwrap();
    v["asks"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| (x["rec_id"].as_str().unwrap().to_string(), x.clone()))
        .collect()
}

/// The default view's bands (`my_asks` without `--include-*`).
const HIDDEN: [&str; 5] = ["done", "stale", "involves", "lapsed", "waiting"];

/// Per variant: (bound by the fix plan, listed in the default view, band).
fn measure(grow: usize) -> Vec<(bool, bool, String)> {
    let tmp = tempfile::tempdir().unwrap();
    let root = layout(tmp.path());
    let ws = Workspace::open(&root, false, None).unwrap();
    let st = SqliteStore::open(&ws.db_path, OpenMode::ReadWrite, "2031-01-10T00:00:00Z").unwrap();
    seed(&st);
    let cs = cases();
    for (i, (_, text, quote, author, _)) in cs.iter().enumerate() {
        let doc = format!("q{i:02}");
        let date = text
            .lines()
            .find_map(|l| l.strip_prefix("Date: "))
            .unwrap()
            .to_string();
        add_doc(&root, &doc, &date, text);
        add_row(&st, &format!("r{i:02}"), &doc, &date, quote, author);
    }
    for g in 0..grow {
        let doc = format!("g{g:02}");
        add_doc(
            &root,
            &doc,
            "2030-02-01",
            &chat(
                GROUP3,
                "2030-02-01",
                false,
                &[
                    (CR, "09:00", &format!("Ossory backup rotation {g} is done.")),
                    (ME, "09:05", "thanks"),
                ],
            ),
        );
    }
    let day = chrono::NaiveDate::from_ymd_opt(2031, 2, 10);
    let plan = ops::plan(&st, &ws, &["addressee"], None, day).unwrap();
    let corr = plan["corrections"].as_object().cloned().unwrap_or_default();
    ops::apply(&st, &ws, &plan, &root.join("out").join("undo.json"), false).unwrap();
    drop(st);
    let got = asks(&root, "2031-02-10");
    (0..cs.len())
        .map(|i| {
            let id = format!("r{i:02}");
            let b = got
                .get(&id)
                .and_then(|x| x["band"].as_str())
                .unwrap_or("missing")
                .to_string();
            let mine = got.get(&id).is_some_and(|x| {
                !HIDDEN.contains(&x["band"].as_str().unwrap_or(""))
                    && matches!(x["role"].as_str(), Some("own" | "addressee" | "owner"))
            });
            (corr.contains_key(&id), mine, b)
        })
        .collect()
}

#[test]
fn class_group_dm_ask_spoken_to_the_reader() {
    let mut bad = Vec::new();
    for grow in [0usize, 20] {
        let m = measure(grow);
        for ((name, _, _, _, want), (bound, listed, band)) in cases().iter().zip(&m) {
            if listed != want {
                bad.push(format!(
                    "+{grow} {name}: listed {listed} (fix binds {bound}, band {band})"
                ));
            }
        }
    }
    assert!(bad.is_empty(), "{} variant(s) wrong: {bad:#?}", bad.len());
}
