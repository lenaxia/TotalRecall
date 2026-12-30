//! Class-level regression test of XC-1's store side (rust-port-common "CLASS-LEVEL REGRESSION TESTS"; blind audits #5 and #6, a
//! conversation that continues in another channel or DM): `recall.conversation` with `linked_days` names, per chat document, the chat
//! documents of OTHER channels dated within that many days (either side, not after `as_of`) that hold one of its distinctive
//! identifiers (a document id in a link, a ticket, a review, an account or a long number; distinctive: held by at most four chat
//! documents of the window). Invented names, 2029-2031; growth.
#![allow(
    clippy::unwrap_used,
    clippy::panic,
    clippy::needless_pass_by_value,
    clippy::too_many_lines,
    clippy::format_push_string
)] // class tests: a test fails by panicking

use serde_json::{Value, json};
use std::sync::Arc;
use tks_recall::conversation;
use tks_sdk::{Api, CreateOptions, OpenOptions, Tks};
use tks_workspace::SettableClock;

fn workspace(dir: &std::path::Path) -> Tks {
    let opts = OpenOptions {
        clock: Some(Arc::new(SettableClock::at(1_930_000_000))),
        require_keys: false,
        ..OpenOptions::default()
    };
    Tks::create(dir.join("ws"), &CreateOptions::default(), &opts).unwrap()
}

/// One chat document: its id, source key, date, `Channel:` header and messages `(author header, text)`.
fn put(tks: &Tks, id: &str, key: &str, date: &str, channel: &str, msgs: &[(&str, &str)]) {
    let mut text = format!(
        "Source: slack\nId: {key}\nSubject: {channel}: {}\nDate: {date}\nChannel: {channel}\n\n",
        msgs[0].1
    );
    for (who, t) in msgs {
        text.push_str(&format!("--- {who} @ {date}T10:00:00-08:00\n{t}\n\n"));
    }
    tks.call(
        "documents.put",
        &json!({"external_key": key, "text": text, "date": date, "doc_id": id, "fidelity": "RAW_TRANSCRIPT"}),
    )
    .unwrap();
}

fn linked_ids(v: &Value) -> Vec<String> {
    v["docs"][0]["linked"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|n| n["doc_id"].as_str().map(str::to_string))
        .collect()
}

const WHO: [&str; 4] = [
    "Varga, Odile <odvar@example.com>",
    "Okafor, Teju <tejok@example.com>",
    "Lind, Maren <malin@example.com>",
    "Usk, Bram <brusk@example.com>",
];

/// `class_a_shared_id_links_a_conversation_across_channels`: six surfaces, each an identifier the matching document writes and a
/// document of another channel or DM that writes it too, within seven days: (0) a document id in a link, DM to channel, four days
/// LATER; (1) a ticket id, channel to DM, three days EARLIER; (2) a review id, group DM to DM, the same day; (3) a twelve-digit account,
/// DM to channel; (4) a commit in a code link, channel to group DM; (5) a seven-digit number, DM to DM. Near misses: the same
/// identifier eight days away, in the same channel (CN-1 / LR-1's), in a mail, after `as_of`, in five chat documents of the window (no
/// longer distinctive: a dashboard or a pipeline's link), a four-digit number, words only. Growth: 0 / 25 unrelated chat documents.
#[test]
fn class_a_shared_id_links_a_conversation_across_channels() {
    let dir = tempfile::tempdir().unwrap();
    let tks = workspace(dir.path());
    let mut bad = Vec::new();
    for v in 0..6usize {
        let year = 2029 + (v % 3);
        let day = |d: u32| format!("{year}-06-{d:02}");
        let id = [
            format!("https://docs.example.com/PqRsTuVwXy{v}Z/Draft-plan"),
            format!("V{}3301947", 5 + v),
            format!("RV-{}7712048", 3 + v),
            format!("{}0482617733", 31 + v),
            format!("https://code.example.com/packages/Orbit/commits/{v}f3a9c21d0be4417aa9{v}"),
            format!("{}482219", 6 + v),
        ][v]
            .clone();
        let (ach, ahead, lch, lhead, ld) = [
            ("D1XAQQ", "DM with Odile Varga", "C1XBQQ", "#sorrel-devs", 14),
            ("C2XAQQ", "#basalt-ops", "D2XBQQ", "DM with Teju Okafor", 7),
            ("G3XAQQ", "Group DM with Maren Lind, Bram Usk", "D3XBQQ", "DM", 10),
            ("D4XAQQ", "DM", "C4XBQQ", "#quill-alerts", 12),
            (
                "C5XAQQ",
                "#marrow-devs",
                "G5XBQQ",
                "Group DM with Odile Varga, Teju Okafor",
                9,
            ),
            ("D6XAQQ", "DM with Bram Usk", "D6XBQQ", "DM with Maren Lind", 13),
        ][v];
        let key = |ch: &str, d: u32, _n: u32| format!("sl-{ch}{v}-{year}06{d:02}");
        let a = format!("xc{v}-a");
        put(
            &tks,
            &a,
            &key(ach, 10, 0),
            &day(10),
            ahead,
            &[
                (
                    WHO[v % 4],
                    &format!("can you look at {id} before the review? also 4471"),
                ),
                ("Kell, Rhea <rkell@example.com>", "yes"),
            ],
        );
        let want = format!("xc{v}-linked");
        put(
            &tks,
            &want,
            &key(lch, ld, 1),
            &day(ld),
            lhead,
            &[(WHO[(v + 1) % 4], &format!("update on {id}: signed off"))],
        );
        // near misses
        put(
            &tks,
            &format!("xc{v}-far"),
            &key(lch, 18, 2),
            &day(18),
            lhead,
            &[(WHO[(v + 2) % 4], &format!("{id} again"))],
        );
        put(
            &tks,
            &format!("xc{v}-same"),
            &key(ach, 11, 3),
            &day(11),
            ahead,
            &[(WHO[v % 4], &format!("{id} is next"))],
        );
        put(
            &tks,
            &format!("xc{v}-mail"),
            &format!("em-{year}06{v}1-01"),
            &day(11),
            "mail",
            &[(WHO[3], &format!("re: {id}"))],
        );
        put(
            &tks,
            &format!("xc{v}-late"),
            &key("D9XLQQ", 15, 4),
            &day(15),
            "DM",
            &[(WHO[2], &format!("{id} later on"))],
        );
        put(
            &tks,
            &format!("xc{v}-small"),
            &key("D8XSQQ", 11, 5),
            &day(11),
            "DM",
            &[(WHO[1], "the 4471 one, can you review before the plan")],
        );
        for g in 0..(if v % 2 == 0 { 25 } else { 0 }) {
            put(
                &tks,
                &format!("xc{v}-g{g}"),
                &format!("sl-C7XGQ{g:02}{v}-{year}0611"),
                &day(11),
                "#elsewhere",
                &[(WHO[g % 4], &format!("unrelated note {g} about the weekly plan"))],
            );
        }
        let ask = |as_of: &str| {
            conversation(
                &tks,
                &json!({"docs": [a.clone()], "days": 2, "later_days": 7, "linked_days": 7, "as_of": as_of}),
            )
            .unwrap()
        };
        let got = linked_ids(&ask(&day(14)));
        let expect = vec![want.clone()];
        if got != expect {
            bad.push(format!("v{v} as_of {}: linked {got:?}, want {expect:?}", day(14)));
        }
        // after `as_of`, the late one is not read; with the window's end at the 18th the far one (8 days) is still out
        let got = linked_ids(&ask(&day(30)));
        let mut expect = vec![want.clone(), format!("xc{v}-late")];
        expect.sort_by_key(|d| {
            let n = if d.ends_with("late") { 15 } else { ld };
            ((i64::from(n) - 10).abs(), d.clone())
        });
        if got != expect {
            bad.push(format!("v{v} as_of later: linked {got:?}, want {expect:?}"));
        }
        // without `linked_days` nothing is linked (the op answers as before)
        let plain = conversation(&tks, &json!({"docs": [a.clone()], "days": 2})).unwrap();
        if plain["docs"][0].get("linked").is_some() {
            bad.push(format!("v{v}: linked without linked_days"));
        }
    }
    // an identifier in five chat documents of the window is not distinctive
    let year = 2031;
    let common = "https://dash.example.com/MnBvCxZlKj7Q/board";
    put(
        &tks,
        "xcc-a",
        &format!("sl-D0XCAQQ-{year}0910"),
        &format!("{year}-09-10"),
        "DM",
        &[(WHO[0], &format!("see {common}"))],
    );
    for k in 0..4u32 {
        put(
            &tks,
            &format!("xcc-{k}"),
            &format!("sl-C0XCQQ{k}-{year}091{k}"),
            &format!("{year}-09-1{k}"),
            "#ops",
            &[(WHO[1], &format!("board {common}"))],
        );
    }
    let r = conversation(
        &tks,
        &json!({"docs": ["xcc-a"], "days": 2, "later_days": 7, "linked_days": 7, "as_of": format!("{year}-12-31")}),
    )
    .unwrap();
    if !linked_ids(&r).is_empty() {
        bad.push(format!(
            "an identifier in five documents linked {:?}",
            linked_ids(&r)
        ));
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

/// `class_cross_channel_link_is_deterministic`: the same answer twice, and with the documents written in the reverse order.
#[test]
fn class_cross_channel_link_is_deterministic() {
    let mut answers = Vec::new();
    for rev in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let tks = workspace(dir.path());
        let mut docs: Vec<(String, String, String)> =
            vec![("xd-a".into(), "sl-D1XDAQQ-20300310".into(), "2030-03-10".into())];
        for k in 0..3u32 {
            docs.push((
                format!("xd-{k}"),
                format!("sl-C{k}XDBQQ-2030031{k}"),
                format!("2030-03-1{k}"),
            ));
        }
        if rev {
            docs.reverse();
        }
        for (id, key, date) in &docs {
            put(
                &tks,
                id,
                key,
                date,
                "DM",
                &[(WHO[0], "about V4410229 and RV-5512034")],
            );
        }
        let r = conversation(
            &tks,
            &json!({"docs": ["xd-a"], "days": 2, "later_days": 7, "linked_days": 7, "as_of": "2030-12-31"}),
        )
        .unwrap();
        for _ in 0..2 {
            let again = conversation(
                &tks,
                &json!({"docs": ["xd-a"], "days": 2, "later_days": 7, "linked_days": 7, "as_of": "2030-12-31"}),
            )
            .unwrap();
            assert_eq!(again["docs"][0]["linked"], r["docs"][0]["linked"]);
        }
        answers.push(r["docs"][0]["linked"].clone());
    }
    assert_eq!(answers[0], answers[1]);
    assert_eq!(answers[0].as_array().unwrap().len(), 3, "{}", answers[0]);
}
