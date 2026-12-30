//! Class-level regression test of LR-1's store side (rust-port-common "CLASS-LEVEL REGRESSION TESTS"): `recall.conversation` with
//! `later_days` reads the LATER documents of a chat document's channel from a real store, as the Slack source writes them, and counts
//! what each shares with it: participants other than the reader (authors, `@`-mentioned people), content words of the message bodies
//! without the header lines and the people's names, identifiers (ticket, review and change ids, document ids in links). Invented names,
//! 2029-2031; growth.
#![allow(
    clippy::unwrap_used,
    clippy::panic,
    clippy::needless_pass_by_value,
    clippy::too_many_lines,
    clippy::format_push_string,
    clippy::many_single_char_names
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

fn by_id<'a>(v: &'a Value, id: &str) -> Option<&'a Value> {
    v.as_array()
        .unwrap()
        .iter()
        .find(|n| n["doc_id"].as_str() == Some(id))
}

fn n(v: &Value, k: &str) -> u64 {
    v[k].as_u64().unwrap_or(u64::MAX)
}

/// `class_later_neighbours_read_the_window_and_what_they_share`: six channels (DMs named and unnamed, a group DM, channels) in three
/// years. With `later_days` 7, a direct conversation's neighbours are the same channel's documents from `days` before it to 7 days
/// after it, not after `as_of`; a channel's, and any without `later_days`, those of the CN-1 window only. Each neighbour counts the participants it shares (an author the document
/// `@`-mentions), the identifiers (a ticket id, a review id, a document id in a link) and the content words. Near misses: a name
/// written in plain text is no participant and no shared word; header lines and message headers share nothing; a document eight days
/// later, another channel's document with the same words, a mail key. Growth: 0 / 20 documents of other channels.
#[test]
fn class_later_neighbours_read_the_window_and_what_they_share() {
    let dir = tempfile::tempdir().unwrap();
    let tks = workspace(dir.path());
    let mut bad = Vec::new();
    for v in 0..6usize {
        let year = 2029 + (v % 3);
        let ch = format!("{}0LRS{v}QQ", ["D", "D", "C", "C", "G", "D"][v]);
        let header = [
            "DM with Odile Varga",
            "DM",
            "#sorrel-devs",
            "#basalt-ops",
            "Group DM with Teju Okafor, Maren Lind",
            "DM",
        ][v];
        let day = |d: u32| format!("{year}-04-{d:02}");
        let key = |d: u32| format!("sl-{ch}-{year}04{d:02}");
        let ticket = format!("V{}0917733", 3 + v);
        let review = format!("RV-{}1188203", 4 + v);
        let a = format!("lr{v}-a");
        put(
            &tks,
            &a,
            &key(10),
            &day(10),
            header,
            &[
                (
                    "Kell, Rhea <rkell@example.com>",
                    &format!(
                        "@Odile Varga please check {ticket} and https://docs.example.com/QwErTyUiOp{v}9/Plan the cutover budget forecast headcount"
                    ),
                ),
                ("Varga, Odile <odvar@example.com>", "on it"),
            ],
        );
        put(
            &tks,
            &format!("lr{v}-before"),
            &key(8),
            &day(8),
            header,
            &[("Lind, Maren <malin@example.com>", "lunch")],
        );
        put(
            &tks,
            &format!("lr{v}-ticket"),
            &key(11),
            &day(11),
            header,
            &[("Varga, Odile <odvar@example.com>", &format!("closed {ticket}"))],
        );
        put(
            &tks,
            &format!("lr{v}-words"),
            &key(17),
            &day(17),
            header,
            &[(
                "Usk, Bram <brusk@example.com>",
                "the cutover budget forecast headcount is approved",
            )],
        );
        put(
            &tks,
            &format!("lr{v}-link"),
            &key(16),
            &day(16),
            header,
            &[(
                "Usk, Bram <brusk@example.com>",
                &format!("revised https://docs.example.com/QwErTyUiOp{v}9/Other {review}"),
            )],
        );
        put(
            &tks,
            &format!("lr{v}-name"),
            &key(14),
            &day(14),
            header,
            &[(
                "Usk, Bram <brusk@example.com>",
                "Odile Varga said Rhea Kell will call",
            )],
        );
        put(
            &tks,
            &format!("lr{v}-far"),
            &key(18),
            &day(18),
            header,
            &[(
                "Varga, Odile <odvar@example.com>",
                &format!("{ticket} cutover budget forecast headcount"),
            )],
        );
        put(
            &tks,
            &format!("lr{v}-other"),
            &format!("sl-D9LRO{v}Z-{year}0412"),
            &day(12),
            header,
            &[(
                "Varga, Odile <odvar@example.com>",
                &format!("{ticket} cutover budget forecast headcount"),
            )],
        );
        put(
            &tks,
            &format!("lr{v}-mail"),
            &format!("em-{year}0412-0{v}"),
            &day(12),
            header,
            &[(
                "Varga, Odile <odvar@example.com>",
                &format!("{ticket} cutover budget forecast"),
            )],
        );
        for g in 0..(if v % 2 == 0 { 20 } else { 0 }) {
            put(
                &tks,
                &format!("lr{v}-g{g}"),
                &format!("sl-C7LRGW{g:02}X-{year}0411"),
                &day(11),
                "#elsewhere",
                &[(
                    "Holm, Ilse <ilsho@example.com>",
                    &format!("{ticket} cutover budget"),
                )],
            );
        }
        let ask = |later: Option<i64>, as_of: Option<String>| {
            let mut req = json!({"docs": [a.clone()], "days": 2});
            if let Some(l) = later {
                req["later_days"] = json!(l);
            }
            if let Some(d) = as_of {
                req["as_of"] = json!(d);
            }
            let r = conversation(&tks, &req).unwrap();
            r["docs"][0]["neighbours"].clone()
        };
        let names = |v: &Value| -> Vec<String> {
            v.as_array()
                .unwrap()
                .iter()
                .map(|n| n["doc_id"].as_str().unwrap().to_string())
                .collect()
        };
        let direct = !header.starts_with('#');
        // a direct conversation's window reaches 7 days later; a channel's stays the CN-1 window (its later days hold other
        // conversations)
        let all: &[&str] = if direct {
            &["before", "ticket", "name", "link", "words"]
        } else {
            &["before", "ticket"]
        };
        let want: Vec<String> = all.iter().map(|s| format!("lr{v}-{s}")).collect();
        let got = ask(Some(7), None);
        if names(&got) != want {
            bad.push(format!("v{v}: later neighbours {:?}, want {want:?}", names(&got)));
            continue;
        }
        if names(&ask(None, None)) != want[..2].to_vec() {
            bad.push(format!(
                "v{v}: without later_days the CN-1 window only: {:?}",
                names(&ask(None, None))
            ));
        }
        let cut = if direct { 3 } else { 2 };
        if names(&ask(Some(7), Some(day(14)))) != want[..cut].to_vec() {
            bad.push(format!("v{v}: as_of: {:?}", names(&ask(Some(7), Some(day(14))))));
        }
        let t = by_id(&got, &format!("lr{v}-ticket")).unwrap();
        if (n(t, "shared_people"), n(t, "shared_ids")) != (1, 1) {
            bad.push(format!(
                "v{v}: the mentioned author and the ticket id are shared: {t}"
            ));
        }
        let b = by_id(&got, &format!("lr{v}-before")).unwrap();
        if (n(b, "shared_people"), n(b, "shared_words"), n(b, "shared_ids")) != (0, 0, 0) {
            bad.push(format!(
                "v{v}: header lines and message headers share nothing: {b}"
            ));
        }
        if !direct {
            continue;
        }
        let w = by_id(&got, &format!("lr{v}-words")).unwrap();
        if n(w, "shared_words") < 4 || n(w, "shared_people") != 0 || n(w, "shared_ids") != 0 {
            bad.push(format!("v{v}: four content words, no participant, no id: {w}"));
        }
        let l = by_id(&got, &format!("lr{v}-link")).unwrap();
        if n(l, "shared_ids") != 1 {
            bad.push(format!(
                "v{v}: the document id of the link is shared (not the review id): {l}"
            ));
        }
        let m = by_id(&got, &format!("lr{v}-name")).unwrap();
        if (n(m, "shared_people"), n(m, "shared_words"), n(m, "shared_ids")) != (0, 0, 0) {
            bad.push(format!("v{v}: a name in plain text shares nothing: {m}"));
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}
