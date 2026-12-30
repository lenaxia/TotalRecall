//! Class test of OA-1 (`rule_addressee`, blind audit #5 `my_asks` owner misses, a DEV set): a stored ask with no owner whose source
//! words ask the person spoken to (`can you ...`, `please ...`, `need access`) in a chat message spoken to the reader is the reader's;
//! the rule binds its owner, the apply writes it with an undo, and the asks view lists it. Generated workspaces, invented names, years
//! 2029-2031; near-misses for each condition; a corpus-growth variant (x 0 / 30 unrelated documents).
#![allow(
    clippy::too_many_lines,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::type_complexity,
    clippy::too_many_arguments,
    clippy::format_push_string
)] // class tests: a test fails by panicking; tables of synthetic variants

use std::path::{Path, PathBuf};

use serde_json::{Map, Value, json};
use tks_store::{OpenMode, SqliteStore, Store};
use tks_workspace::Workspace;

use crate::ops;

const ME: &str = "Tull, Brannoc <btull@example.com>";
const YS: &str = "Marr, Ysolde <ymarr@example.com>";
const CR: &str = "Rook, Caspian <crook@example.com>";
const TG: &str = "Gale, Tamsin <tgale@example.com>";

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

fn open(root: &Path) -> (Workspace, SqliteStore) {
    let ws = Workspace::open(root, false, None).unwrap();
    let st = SqliteStore::open(&ws.db_path, OpenMode::ReadWrite, "2031-01-10T00:00:00Z").unwrap();
    (ws, st)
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

fn add_row(
    st: &SqliteStore,
    rid: &str,
    doc: &str,
    kind: &str,
    text: &str,
    quote: &str,
    owner: Option<&str>,
    flags: Option<&str>,
) {
    st.execute(
        "INSERT INTO commitments (rec_id, kind, text, owner_surface, owner_entity_id, status, source_doc, observed_at, quote, \
         extractor_ver, flags) VALUES (?,?,?,?,?,?,?,?,?,?,?)",
        &[
            json!(rid),
            json!(kind),
            json!(text),
            json!(owner),
            json!(owner.map(|_| "ymarr")),
            json!("open"),
            json!(doc),
            json!("2030-01-01T00:00:00Z"),
            json!(quote),
            json!("t"),
            json!(flags),
        ],
    )
    .unwrap();
}

/// A chat document under the header the chat pull writes; `msgs` = `(author, HH:MM, text)` in order.
fn chat(chan: &str, date: &str, msgs: &[(&str, &str, &str)]) -> String {
    let mut t = format!("Source: slack\nSubject: {chan}: conversation\nDate: {date}\nChannel: {chan}\n\n");
    for (a, hm, x) in msgs {
        t.push_str(&format!("--- {a} @ {date}T{hm}:00Z\n{x}\n\n"));
    }
    t
}

fn seed(st: &SqliteStore) {
    for (id, name, aliases) in [
        ("btull", "Brannoc Tull", vec!["Brannoc", "Tull, Brannoc"]),
        ("ymarr", "Ysolde Marr", vec!["Ysolde", "Marr, Ysolde"]),
        ("crook", "Caspian Rook", vec!["Caspian", "Rook, Caspian"]),
        ("tgale", "Tamsin Gale", vec!["Tamsin", "Gale, Tamsin"]),
    ] {
        let a: Vec<String> = aliases.iter().map(|x| (*x).to_string()).collect();
        st.add_entity(id, "Person", name, &a).unwrap();
    }
}

/// (variant, document, the quote of the row, the row's owner surface, its flags, expected: bound to the reader)
type Case = (
    &'static str,
    String,
    &'static str,
    Option<&'static str>,
    Option<&'static str>,
    bool,
);

fn cases() -> Vec<Case> {
    let d = "2030-10-30";
    vec![
        (
            "direct message: can you",
            chat(
                "DM with Ysolde Marr",
                d,
                &[(YS, "15:44", "Can you update the Larch promo voting template?")],
            ),
            "Can you update the Larch promo voting template?",
            None,
            Some("owner_unverified"),
            true,
        ),
        (
            "direct message: please, the reader silent",
            chat(
                "DM with Tamsin Gale",
                "2029-09-22",
                &[(
                    TG,
                    "09:00",
                    "I made the Fenwick growth doc.\nplease add the growth areas when you get a chance",
                )],
            ),
            "please add the growth areas when you get a chance",
            None,
            None,
            true,
        ),
        (
            "group DM: answers the reader's share",
            chat(
                "Group DM with Caspian Rook, Ysolde Marr",
                "2031-01-29",
                &[
                    (
                        ME,
                        "11:09",
                        "Caspian, Ysolde, here's the Quarry runs design doc: https://docs.example.invalid/quarry",
                    ),
                    (CR, "11:09", "Need access"),
                ],
            ),
            "Need access",
            None,
            None,
            true,
        ),
        (
            "channel: answers the reader",
            chat(
                "#saltash-ama",
                "2030-11-18",
                &[
                    (ME, "12:24", "Here is the Saltash retro board for questions."),
                    (
                        CR,
                        "12:30",
                        "I get a permissions error. Could you open the room to my team?",
                    ),
                ],
            ),
            "Could you open the room to my team?",
            None,
            None,
            true,
        ),
        (
            "two-person channel",
            chat(
                "#ysolde-direct",
                "2031-03-02",
                &[
                    (ME, "08:00", "The Tidewell rollout plan is drafted."),
                    (
                        YS,
                        "08:05",
                        "great, then you need to approve the Tidewell CR before Friday",
                    ),
                ],
            ),
            "you need to approve the Tidewell CR before Friday",
            None,
            None,
            true,
        ),
        (
            "direct message: could you send",
            chat(
                "DM with Caspian Rook",
                "2029-05-14",
                &[
                    (ME, "10:00", "morning"),
                    (CR, "10:02", "could you send me the Brisklane runbook link"),
                ],
            ),
            "could you send me the Brisklane runbook link",
            None,
            None,
            true,
        ),
        // near-misses
        (
            "near-miss: group DM, answers someone else",
            chat(
                "Group DM with Caspian Rook, Ysolde Marr",
                "2031-01-29",
                &[
                    (ME, "11:00", "doc is up"),
                    (YS, "11:01", "Caspian, where is the Quarry budget?"),
                    (CR, "11:09", "Need access"),
                ],
            ),
            "Need access",
            None,
            None,
            false,
        ),
        (
            "near-miss: channel post, the reader silent",
            chat(
                "#fenwick-managers",
                "2030-10-08",
                &[(
                    TG,
                    "11:49",
                    "Team, please allocate some effort on Fenwick pipeline improvement",
                )],
            ),
            "please allocate some effort on Fenwick pipeline improvement",
            None,
            None,
            false,
        ),
        (
            "near-miss: worded for a group",
            chat(
                "#saltash-ama",
                "2030-11-18",
                &[
                    (ME, "14:07", "Good questions on the Saltash board!"),
                    (YS, "14:09", "Ya good, please encourage your teams to add more"),
                ],
            ),
            "please encourage your teams to add more",
            None,
            None,
            false,
        ),
        (
            "near-miss: @-mentions another person",
            chat(
                "#saltash-ama",
                "2030-11-18",
                &[
                    (ME, "14:07", "Board is up."),
                    (YS, "14:09", "@Caspian can you add the Saltash questions?"),
                ],
            ),
            "@Caspian can you add the Saltash questions?",
            None,
            None,
            false,
        ),
        (
            "near-miss: a conditional offer",
            chat(
                "DM with Ysolde Marr",
                d,
                &[(
                    YS,
                    "10:46",
                    "If you find the Larch pipeline failing, please let us know.",
                )],
            ),
            "If you find the Larch pipeline failing, please let us know.",
            None,
            None,
            false,
        ),
        (
            "near-miss: a long paste",
            chat(
                "DM with Ysolde Marr",
                d,
                &[
                    (ME, "11:28", "paste me the exchange"),
                    (
                        YS,
                        "11:29",
                        "1. team?\nRopesmiths\n2. API?\nYes\n3. use case?\nOnboarding\n4. constructs?\nNA\n5. region?\nIAD\n6. runtime?\nNo\nPlease include a prod dry-run in the testing.",
                    ),
                ],
            ),
            "Please include a prod dry-run in the testing.",
            None,
            None,
            false,
        ),
        (
            "near-miss: the reader's own message",
            chat(
                "DM with Ysolde Marr",
                d,
                &[(ME, "11:28", "Can you please paste me the entire Larch exchange")],
            ),
            "Can you please paste me the entire Larch exchange",
            None,
            None,
            false,
        ),
        (
            "near-miss: the row has an owner",
            chat(
                "DM with Ysolde Marr",
                d,
                &[(YS, "15:44", "Can you update the Larch promo voting template?")],
            ),
            "Can you update the Larch promo voting template?",
            Some("Ysolde Marr"),
            None,
            false,
        ),
        (
            "near-miss: informational please",
            chat(
                "DM with Ysolde Marr",
                d,
                &[(YS, "15:44", "please find the Larch notes attached")],
            ),
            "please find the Larch notes attached",
            None,
            None,
            false,
        ),
    ]
}

fn mail_case(root: &Path, st: &SqliteStore) {
    add_doc(
        root,
        "m1",
        "2030-10-30",
        &format!(
            "Source: email\nSubject: Larch\nDate: 2030-10-30\nFrom: {YS}\nTo: {ME}\n\n--- {YS} @ 2030-10-30T10:00:00Z\nCan you update the Larch promo voting template?\n"
        ),
    );
    add_row(
        st,
        "m1r",
        "m1",
        "action",
        "Brannoc is asked to update the Larch template.",
        "Can you update the Larch promo voting template?",
        None,
        None,
    );
}

/// OA-1 (class `a request spoken to the reader is theirs`).
#[test]
fn class_a_request_spoken_to_the_reader_is_theirs() {
    for grow in [0usize, 30] {
        let tmp = tempfile::tempdir().unwrap();
        let root = layout(tmp.path());
        let (ws, st) = open(&root);
        seed(&st);
        let cs = cases();
        for (i, (_, text, quote, owner, flags, _)) in cs.iter().enumerate() {
            let doc = format!("d{i:02}");
            add_doc(&root, &doc, "2030-10-30", text);
            add_row(
                &st,
                &format!("r{i:02}"),
                &doc,
                "action",
                "Someone is asked to do it.",
                quote,
                *owner,
                *flags,
            );
        }
        mail_case(&root, &st); // near-miss: mail is read by the addressee rules, not bound here
        for g in 0..grow {
            let doc = format!("g{g:02}");
            add_doc(
                &root,
                &doc,
                "2030-02-01",
                &chat(
                    "DM with Tamsin Gale",
                    "2030-02-01",
                    &[
                        (TG, "09:00", &format!("Ossory backup rotation {g} is done.")),
                        (ME, "09:05", "thanks"),
                    ],
                ),
            );
            add_row(
                &st,
                &format!("gr{g:02}"),
                &doc,
                "event",
                "The Ossory backup rotation is done.",
                &format!("Ossory backup rotation {g} is done."),
                None,
                None,
            );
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
        for (i, (name, _, _, _, _, want)) in cs.iter().enumerate() {
            let got = corr.get(&format!("r{i:02}"));
            assert_eq!(got.is_some(), *want, "{name} (+{grow}): {got:?}");
            if let Some(c) = got {
                assert_eq!(c["set"]["owner_entity_id"], json!("btull"), "{name}");
                assert_eq!(c["set"]["owner_surface"], json!("Brannoc Tull"), "{name}");
                assert!(
                    !c["set"]["flags"]
                        .as_str()
                        .unwrap_or("")
                        .contains("owner_unverified"),
                    "{name}"
                );
            }
        }
        assert!(!corr.contains_key("m1r"), "mail is not bound by this rule");
        assert_eq!(
            corr.len(),
            cs.iter().filter(|c| c.5).count(),
            "+{grow}: nothing else changes"
        );
        // apply writes the owner, undo puts it back; a second plan changes nothing
        let undo = root.join("out").join("undo.json");
        ops::apply(&st, &ws, &plan, &undo, false).unwrap();
        let row = st
            .query(
                "SELECT owner_entity_id, flags FROM commitments WHERE rec_id='r00'",
                &[],
            )
            .unwrap()
            .remove(0);
        assert_eq!(row["owner_entity_id"], json!("btull"));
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
                "SELECT owner_entity_id, flags FROM commitments WHERE rec_id='r00'",
                &[],
            )
            .unwrap()
            .remove(0);
        assert_eq!(row["owner_entity_id"], Value::Null, "undo");
        assert_eq!(row["flags"], json!("owner_unverified"), "undo");
    }
}

fn add_row_status(st: &SqliteStore, rid: &str, doc: &str, quote: &str, status: &str) {
    add_row(
        st,
        rid,
        doc,
        "action",
        "Someone is asked to do it.",
        quote,
        None,
        Some("owner_unverified"),
    );
    st.execute(
        "UPDATE commitments SET status = ? WHERE rec_id = ?",
        &[json!(status), json!(rid)],
    )
    .unwrap();
}

/// A6-9 (class `a question or a review link in a direct message is the reader's`): in a one-to-one conversation (`DM with <Name>`) a
/// stored ask with no owner whose words put a question to the person (`Which days are usually less meeting heavy?`) or send them a
/// link for review (`for a first review <link>`) is the reader's; the rule binds its owner (with OA-1's other conditions: the author's
/// own short message, not a group, nobody else @-mentioned). Near-misses: the same words in a group DM, a channel or a two-person
/// channel (OA-1's wider test of a message spoken to the reader is not enough for a bare question), small talk, a
/// question to someone @-mentioned, the reader's own question, a group question, a suggestion the extraction stored as `hedged`.
#[test]
fn class_a_question_or_a_review_link_in_a_dm_is_the_readers() {
    let d = "2030-09-28";
    let dm = |who: &str, a: &str, x: &str| chat(&format!("DM with {who}"), d, &[(a, "11:00", x)]);
    // (variant, document, quote, status, bound)
    let cases: Vec<(&str, String, &str, &str, bool)> = vec![
        (
            "wh-question",
            dm(
                "Ysolde Marr",
                YS,
                "Thanks for meeting. Which days are usually less meeting heavy for the Larch demo?",
            ),
            "Which days are usually less meeting heavy for the Larch demo?",
            "open",
            true,
        ),
        (
            "yes/no question",
            dm("Caspian Rook", CR, "Is the Quarry rollout still on for Friday?"),
            "Is the Quarry rollout still on for Friday?",
            "open",
            true,
        ),
        (
            "first review link",
            dm(
                "Tamsin Gale",
                TG,
                "for a first review\nhttps://docs.example.invalid/saltash",
            ),
            "for a first review",
            "open",
            true,
        ),
        (
            "for your feedback",
            dm(
                "Ysolde Marr",
                YS,
                "sharing the Tidewell one-pager for your feedback: https://docs.example.invalid/tw",
            ),
            "sharing the Tidewell one-pager for your feedback",
            "open",
            true,
        ),
        (
            "which reviewers",
            dm("Caspian Rook", CR, "which reviewers should I add to the Ivel CR?"),
            "which reviewers should I add to the Ivel CR?",
            "planned",
            true,
        ),
        (
            "for approval",
            dm(
                "Tamsin Gale",
                TG,
                "Pellow budget sheet for approval https://docs.example.invalid/p",
            ),
            "Pellow budget sheet for approval",
            "open",
            true,
        ),
        // near-misses
        (
            "group DM",
            chat(
                "Group DM with Ysolde Marr, Caspian Rook",
                d,
                &[(
                    YS,
                    "11:00",
                    "Which days are usually less meeting heavy for the Brisk demo?",
                )],
            ),
            "Which days are usually less meeting heavy for the Brisk demo?",
            "open",
            false,
        ),
        (
            "channel",
            chat(
                "#ossory-ama",
                d,
                &[(CR, "11:00", "Is the Ossory rollout still on for Friday?")],
            ),
            "Is the Ossory rollout still on for Friday?",
            "open",
            false,
        ),
        (
            "small talk",
            dm("Ysolde Marr", YS, "how was your weekend?"),
            "how was your weekend?",
            "open",
            false,
        ),
        (
            "@-mention",
            dm(
                "Caspian Rook",
                CR,
                "@Tamsin which reviewers should I add to the Wexcombe CR?",
            ),
            "@Tamsin which reviewers should I add to the Wexcombe CR?",
            "open",
            false,
        ),
        (
            "the reader's own",
            dm("Tamsin Gale", ME, "which days work for the Fenwick demo?"),
            "which days work for the Fenwick demo?",
            "open",
            false,
        ),
        (
            "a group question",
            dm(
                "Ysolde Marr",
                YS,
                "can you all tell me which days work for the Larch offsite?",
            ),
            "can you all tell me which days work for the Larch offsite?",
            "open",
            false,
        ),
        (
            "group DM, answers the reader",
            chat(
                "Group DM with Ysolde Marr, Caspian Rook",
                d,
                &[
                    (ME, "10:55", "the Brisk demo is planned for next week"),
                    (YS, "11:00", "Which days work for the Brisk demo?"),
                ],
            ),
            "Which days work for the Brisk demo?",
            "open",
            false,
        ),
        (
            "two-person channel (not a direct message)",
            chat(
                "#brisk-pair",
                d,
                &[
                    (ME, "10:55", "the Tidewell demo is planned"),
                    (YS, "11:00", "Which days work for the Tidewell demo?"),
                ],
            ),
            "Which days work for the Tidewell demo?",
            "open",
            false,
        ),
        (
            "a hedged suggestion",
            dm(
                "Caspian Rook",
                CR,
                "get them to start in interviews? maybe that would be good practice?",
            ),
            "get them to start in interviews? maybe that would be good practice?",
            "hedged",
            false,
        ),
    ];
    for grow in [0usize, 30] {
        let tmp = tempfile::tempdir().unwrap();
        let root = layout(tmp.path());
        let (ws, st) = open(&root);
        seed(&st);
        for (i, (_, text, quote, status, _)) in cases.iter().enumerate() {
            let doc = format!("q{i:02}");
            add_doc(&root, &doc, d, text);
            add_row_status(&st, &format!("q{i:02}"), &doc, quote, status);
        }
        for g in 0..grow {
            let doc = format!("g{g:02}");
            add_doc(
                &root,
                &doc,
                "2030-02-01",
                &chat(
                    "DM with Tamsin Gale",
                    "2030-02-01",
                    &[(TG, "09:00", &format!("Ossory backup rotation {g} is done."))],
                ),
            );
            add_row(
                &st,
                &format!("gr{g:02}"),
                &doc,
                "event",
                "The Ossory backup rotation is done.",
                &format!("Ossory backup rotation {g} is done."),
                None,
                None,
            );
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
        for (i, (name, _, _, _, want)) in cases.iter().enumerate() {
            let got = corr.get(&format!("q{i:02}"));
            assert_eq!(got.is_some(), *want, "{name} (+{grow}): {got:?}");
            if let Some(c) = got {
                assert_eq!(c["set"]["owner_entity_id"], json!("btull"), "{name}");
            }
        }
        assert_eq!(
            corr.len(),
            cases.iter().filter(|c| c.4).count(),
            "+{grow}: nothing else changes"
        );
    }
}
