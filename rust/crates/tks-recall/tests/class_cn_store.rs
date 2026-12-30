//! Class-level regression test of CN-1's store side (rust-port-common "CLASS-LEVEL REGRESSION TESTS"): `recall.conversation` reads a
//! chat document's conversation from the store as the Slack source writes it (one document per thread, `sl-<channel>-<thread ts>`,
//! and one per channel and day, `sl-<channel>-<YYYYMMDD>`): the channel from the source key (a DM whose header names no person,
//! `Channel: DM`, is still its own channel), direct or not from the `Channel:` header, the authors and messages from the message
//! headers, and the other documents of the same channel within the days asked, not after `as_of`. Invented names, 2029-2031; growth.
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

fn ids(v: &Value) -> Vec<String> {
    v.as_array()
        .unwrap()
        .iter()
        .map(|n| n["doc_id"].as_str().unwrap().to_string())
        .collect()
}

/// `class_conversation_reads_the_source_key`: six channels (DMs named and unnamed, a group DM, channels with thread and day
/// documents) in three years: each document's neighbours are exactly the same channel's documents within the days asked; the
/// authors are the message logins (a bot has none), the message count includes the bot; direct follows the header. Near misses:
/// another channel on the same day with the same header text, a document a day too far, a document after `as_of`, a mail document
/// (not a chat key), a malformed key. Growth: 0 / 20 documents of other channels.
#[test]
fn class_conversation_reads_the_source_key() {
    let dir = tempfile::tempdir().unwrap();
    let tks = workspace(dir.path());
    let mut bad = Vec::new();
    for v in 0..6usize {
        let year = 2029 + (v % 3);
        let ch = format!("{}0CNV{v}QQ", ["D", "D", "C", "C", "G", "D"][v]);
        let header = [
            "DM with Odile Varga",
            "DM",
            "#sorrel-devs",
            "#basalt-ops",
            "Group DM with Teju Okafor, Maren Lind",
            "DM",
        ][v];
        let direct = !header.starts_with('#');
        let day = |d: u32| format!("{year}-04-{d:02}");
        let a = format!("cn{v}-a");
        let key = |d: u32, k: &str| {
            if k.is_empty() {
                format!("sl-{ch}-{year}04{d:02}")
            } else {
                format!("sl-{ch}-{k}")
            }
        };
        put(
            &tks,
            &a,
            &key(10, "1890000000.000100"),
            &day(10),
            header,
            &[
                ("Kell, Rhea <rkell@example.com>", "Hi, will look at it tomorrow."),
                ("Varga, Odile <odvar@example.com>", "thanks"),
            ],
        );
        put(
            &tks,
            &format!("cn{v}-before"),
            &key(8, ""),
            &day(8),
            header,
            &[("Varga, Odile <odvar@example.com>", "Could you review the draft?")],
        );
        put(
            &tks,
            &format!("cn{v}-after"),
            &key(11, ""),
            &day(11),
            header,
            &[
                ("Brackwell", "(bot) build green"),
                ("Kell, Rhea <rkell@example.com>", "approved"),
            ],
        );
        put(
            &tks,
            &format!("cn{v}-far"),
            &key(13, ""),
            &day(13),
            header,
            &[("Varga, Odile <odvar@example.com>", "later note")],
        );
        put(
            &tks,
            &format!("cn{v}-other"),
            &format!("sl-D9OTHER{v}Z-{year}0410"),
            &day(10),
            header,
            &[("Lind, Maren <malin@example.com>", "same header, other channel")],
        );
        put(
            &tks,
            &format!("cn{v}-mail"),
            &format!("em-{year}0410-0{v}"),
            &day(10),
            header,
            &[("Lind, Maren <malin@example.com>", "a mail")],
        );
        put(
            &tks,
            &format!("cn{v}-bad"),
            &format!("sl-{ch}-notadate"),
            &day(10),
            header,
            &[("Lind, Maren <malin@example.com>", "malformed key")],
        );
        for g in 0..(if v % 2 == 0 { 20 } else { 0 }) {
            put(
                &tks,
                &format!("cn{v}-g{g}"),
                &format!("sl-C7GROW{g:02}X-{year}0409"),
                &day(9),
                "#elsewhere",
                &[("Holm, Ilse <ilsho@example.com>", "noise")],
            );
        }
        for (as_of, want) in [
            (None, vec![format!("cn{v}-before"), format!("cn{v}-after")]),
            (Some(day(10)), vec![format!("cn{v}-before")]),
        ] {
            let mut req =
                json!({"docs": [a.clone(), format!("cn{v}-mail"), format!("cn{v}-bad")], "days": 2});
            if let Some(d) = &as_of {
                req["as_of"] = json!(d);
            }
            let r = conversation(&tks, &req).unwrap();
            let docs = r["docs"].as_array().unwrap();
            if docs.len() != 1 || docs[0]["doc_id"] != a.as_str() {
                bad.push(format!(
                    "v{v} {as_of:?}: only the chat document answers, got {docs:?}"
                ));
                continue;
            }
            let d = &docs[0];
            if ids(&d["neighbours"]) != want {
                bad.push(format!(
                    "v{v} {as_of:?}: neighbours {:?}, want {want:?}",
                    ids(&d["neighbours"])
                ));
            }
            if d["channel"] != ch.as_str()
                || d["direct"] != direct
                || d["messages"] != 2
                || d["authors"] != json!(["odvar", "rkell"])
            {
                bad.push(format!("v{v}: channel / direct / messages / authors wrong: {d}"));
            }
            if let Some(after) = d["neighbours"]
                .as_array()
                .unwrap()
                .iter()
                .find(|n| n["doc_id"] == format!("cn{v}-after").as_str())
                && (after["authors"] != json!(["rkell"]) || after["messages"] != 2)
            {
                bad.push(format!("v{v}: a bot is a message but no author: {after}"));
            }
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}
