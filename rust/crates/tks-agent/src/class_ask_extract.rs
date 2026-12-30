//! ask-extract AX-1 (asks-a3 class C1, F2b): a question or request put directly to the reader in a chat or a mail (a direct
//! message, an @-mention, a message that opens with the reader's name) had no record, so `my_asks` never listed it. The pass-2 prompt
//! (`record_head.txt`) now asks the extractor for an action of the person asked (owner as the message names them, null in a direct
//! message that names nobody; done when a later message answers it). This test runs `tks agent run`'s pipeline (post-passes and fix
//! rules on) over generated chats and mails with a scripted extractor that follows the prompt's rule only when the prompt carries it,
//! and checks the reader's `my_asks`: open asks listed, answered ones done, asks of another person and the rule's exclusions not the
//! reader's. Invented names, years 2029-2031, a corpus-growth variant (x 0 / 5 unrelated documents).
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::too_many_lines,
    clippy::needless_pass_by_value
)] // class tests: a test fails by panicking; generated text

use crate::client::L1;
use crate::drain::DrainOptions;
use crate::pipeline::Pipeline;
use crate::runlog::ProgressLog;
use crate::transports::{ModelRequest, ModelTransport, TransportError};
use serde_json::{Map, Value, json};

/// A stable piece of the prompt's rule: the scripted extractor applies the rule only when the prompt holds it.
const RULE: &str = "is an action of the person asked: quote = the question or request";

const READER: (&str, &str, &str) = ("Tull, Brannoc", "btull", "btull@example.com");
const OTHERS: [(&str, &str, &str); 4] = [
    ("Marr, Ysolde", "ymarr", "ymarr@example.com"),
    ("Rook, Caspian", "crook", "crook@example.com"),
    ("Gale, Tamsin", "tgale", "tgale@example.com"),
    ("Voss, Idris", "ivoss", "ivoss@example.com"),
];

/// What the asked sentence is, and what the reader's `my_asks` must show for it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Want {
    /// listed in the default view (open)
    Open,
    /// listed as answered or done (not in the default view)
    Done,
    /// a record exists (the rule applies) but it is not the reader's
    NotReaders,
    /// the rule excludes it: no record, nothing listed
    NoRecord,
}

struct Case {
    id: String,
    day: String,
    text: String,
    /// the sentence that asks, verbatim in the text
    ask: String,
    /// the owner the rule gives (as the message names the person; null in a direct message that names nobody)
    owner: Option<String>,
    status: &'static str,
    want: Want,
}

fn hdr(kind: &str, who: (&str, &str, &str), day: &str, hh: usize) -> String {
    match kind {
        "chat" => format!("--- {} <{}> @ {day}T{hh:02}:15:00-08:00", who.0, who.2),
        _ => format!("--- {} <{}> @ {day}T{hh:02}:05:00Z", who.0, who.2),
    }
}

/// `v`: the variant (names, dates, wording); each variant yields one case per shape.
fn cases(v: usize) -> Vec<Case> {
    let year = 2029 + (v % 3);
    let day = format!("{year}-{:02}-{:02}", 1 + (v % 9), 4 + v);
    let o = OTHERS[v % OTHERS.len()];
    let o2 = OTHERS[(v + 1) % OTHERS.len()];
    let first = |n: &str| n.split(", ").nth(1).unwrap_or(n).to_string();
    let full = |n: &str| {
        let mut p = n.split(", ");
        let last = p.next().unwrap_or_default();
        format!("{} {last}", p.next().unwrap_or_default())
    };
    let topic = [
        "quarry runbook",
        "heron rollout",
        "kestrel migration",
        "larch canary",
        "moraine alarm",
        "vellum cache",
        "juniper badge",
    ][v % 7];
    let mut out = Vec::new();
    let chat_head = |chan: &str, subj: &str| {
        format!(
            "Source: slack\nId: sl-D{}{v}-{}\nSubject: {chan}: {subj}\nFrom: {} <{}>\nDate: {day}\nChannel: {chan}\n\n",
            subj.to_uppercase().replace(' ', ""),
            day.replace('-', ""),
            o.0,
            o.2
        )
    };
    let mail_head = |subj: &str| {
        format!(
            "Source: email\nSubject: RE: {subj}\nFrom: {} <{}>\nTo: {} <{}>\nDate: {day}\n\n",
            o.0, o.2, READER.0, READER.2
        )
    };
    let dm = format!("DM with {}", full(o.0));
    // 1. a request in a direct message that names nobody, unanswered: open, owner null (bound to the reader as the person spoken to)
    let ask = [
        format!("Can you send me the {topic} link when you get a chance?"),
        format!("Could you take a look at the {topic} numbers before the review?"),
        format!("Would you approve the {topic} change today?"),
    ][v % 3]
        .clone();
    out.push(Case {
        id: format!("dm-open-{v}"),
        day: day.clone(),
        text: format!("{}{}\n{ask}\n", chat_head(&dm, "hello"), hdr("chat", o, &day, 9)),
        ask,
        owner: None,
        status: "open",
        want: Want::Open,
    });
    // 1b. a request in a direct message that opens with the reader's name: open, owner as the message names them
    let ask = [
        format!("Please let me know if I can reach out to anyone about the {topic}."),
        format!("can you check on the {topic} when you are back?"),
        format!("could you share the {topic} sheet with me?"),
    ][v % 3]
        .clone();
    out.push(Case {
        id: format!("dm-named-{v}"),
        day: day.clone(),
        text: format!(
            "{}{}\nHi {}, sorry to bother you. {ask}\n",
            chat_head(&dm, "greeting"),
            hdr("chat", o, &day, 9),
            first(READER.0)
        ),
        ask,
        owner: Some(first(READER.0)),
        status: "open",
        want: Want::Open,
    });
    // 2. a question in a direct message that the reader answers later: done
    let ask = [
        format!("Will {} be a good point of contact for the {topic}?", first(o2.0)),
        format!("Do you know who signs off on the {topic}?"),
        format!("Is the {topic} still planned for this sprint?"),
    ][v % 3]
        .clone();
    out.push(Case {
        id: format!("dm-done-{v}"),
        day: day.clone(),
        text: format!(
            "{}{}\n{ask}\n\n{}\nyes, that works. I checked with the team this morning.\n",
            chat_head(&dm, "question"),
            hdr("chat", o, &day, 10),
            hdr("chat", READER, &day, 11)
        ),
        ask,
        owner: Some(READER.0.to_string()),
        status: "done",
        want: Want::Done,
    });
    // 2b. a request in a direct message the reader agrees to but has not done: open, owner the reader as the headers write them
    let ask = [
        format!("Can you send me the {topic} deck?"),
        format!("Could you review the {topic} plan this week?"),
        format!("Can you add me to the {topic} channel?"),
    ][v % 3]
        .clone();
    let agree = [
        "sure, will do tonight",
        "will take a look tomorrow",
        "yes, I'll do it after lunch",
    ][v % 3];
    out.push(Case {
        id: format!("dm-agreed-{v}"),
        day: day.clone(),
        text: format!(
            "{}{}\n{ask}\n\n{}\n{agree}\n",
            chat_head(&dm, "request"),
            hdr("chat", o, &day, 10),
            hdr("chat", READER, &day, 11)
        ),
        ask,
        owner: Some(READER.0.to_string()),
        status: "open",
        want: Want::Open,
    });
    // 3. an @-mention of the reader in a channel: open, owner as written
    let ask = format!("@{} could you review the {topic} doc by Friday?", full(READER.0));
    out.push(Case {
        id: format!("at-open-{v}"),
        day: day.clone(),
        text: format!(
            "{}{}\nUpdated the tracker with the latest status.\n{ask}\n",
            chat_head("#larch-devs", "tracker"),
            hdr("chat", o, &day, 12)
        ),
        ask,
        owner: Some(full(READER.0)),
        status: "open",
        want: Want::Open,
    });
    // 4. a mail that opens with the reader's name: open, owner as written
    let ask = format!("could you confirm the {topic} request went through?");
    out.push(Case {
        id: format!("mail-open-{v}"),
        day: day.clone(),
        text: format!(
            "{}{}\n{},\n\nThanks for the update yesterday. {ask}\n\nBest,\n{}\n",
            mail_head(topic),
            hdr("mail", o, &day, 15),
            first(READER.0),
            first(o.0)
        ),
        ask,
        owner: Some(first(READER.0)),
        status: "open",
        want: Want::Open,
    });
    // 5. near miss: the request @-mentions another person: a record of that person, not the reader's
    let ask = format!("@{} can you restart the {topic} job?", full(o2.0));
    out.push(Case {
        id: format!("at-other-{v}"),
        day: day.clone(),
        text: format!(
            "{}{}\n{ask}\n",
            chat_head("#larch-devs", "restart"),
            hdr("chat", o, &day, 13)
        ),
        ask,
        owner: Some(full(o2.0)),
        status: "open",
        want: Want::NotReaders,
    });
    // 6-8. near misses the rule excludes: a group question, small talk, an FYI to the reader
    let excluded = [
        (
            format!("Does anyone know who owns the {topic}?"),
            "#larch-devs".to_string(),
        ),
        (
            [
                "How was the trip to the coast?",
                "How was your weekend?",
                "Isn't that great?",
            ][v % 3]
                .to_string(),
            dm.clone(),
        ),
        (
            format!("FYI @{} the {topic} build is green.", first(READER.0)),
            "#larch-devs".to_string(),
        ),
    ];
    for (k, (ask, chan)) in excluded.into_iter().enumerate() {
        out.push(Case {
            id: format!("excl{k}-{v}"),
            day: day.clone(),
            text: format!(
                "{}{}\n{ask}\n",
                chat_head(&chan, "note"),
                hdr("chat", o, &day, 14)
            ),
            ask,
            owner: None,
            status: "open",
            want: Want::NoRecord,
        });
    }
    out
}

/// The scripted extractor: the asks of the generated documents become records exactly when the prompt carries the rule.
struct Scripted {
    asks: Vec<(String, Option<String>, &'static str)>,
}

impl ModelTransport for Scripted {
    fn name(&self) -> String {
        "scripted".into()
    }
    fn local(&self) -> bool {
        true
    }
    fn complete(&self, req: &mut ModelRequest) -> Result<String, TransportError> {
        let v = match req.kind.as_str() {
            "categorize_document" => {
                let ct = if req.prompt.contains("Source: slack") {
                    "chat"
                } else {
                    "email_thread"
                };
                json!({"category": "thread", "category_type": ct, "expected_item_kinds": [], "key_terms": [],
                       "purpose": "Synthetic.", "reading_notes": "Short.", "suggested_chunking": [], "topics": []})
            }
            "extract_chunk" => {
                let records: Vec<Value> = if req.prompt.contains(RULE) {
                    self.asks
                        .iter()
                        .filter(|(q, _, _)| req.prompt.contains(q.as_str()))
                        .map(|(q, owner, st)| json!({"kind": "action", "text": q, "quote": q, "owner": owner, "status": st, "due": null}))
                        .collect()
                } else {
                    Vec::new()
                };
                json!({"entities": [], "facts": [], "new_terms": [], "records": records, "unresolved_mentions": []})
            }
            other => panic!("unexpected model step {other}"),
        };
        Ok(tks_core::pyjson::dumps(&v))
    }
}

fn filler(g: usize) -> (String, String, String) {
    let day = format!("{}-{:02}-{:02}", 2030 + (g % 2), 2 + g, 20 + g);
    (
        format!("mtg-{g}"),
        day.clone(),
        format!(
            "Source: meeting-summary\nSubject: Saffron weekly {g}\nDate: {day}\n\nMeeting {g} agreed the saffron rollout waits for the review.\n"
        ),
    )
}

/// Run the pipeline over the cases (and `growth` unrelated documents); the client and every stored record.
fn run(cs: &[Case], growth: usize) -> (tempfile::TempDir, L1, Vec<Value>) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("ws");
    let seed = json!({"persons": {READER.1: {"type": "Person", "name": full_name(READER.0), "aliases": [READER.0, first_name(READER.0)]}}});
    let tks = tks_sdk::Tks::create(
        &root,
        &tks_sdk::CreateOptions {
            seed: Some(seed),
            policies: Some(tks_workspace::WorkspacePolicies {
                owner: Some(READER.1.to_string()),
                ..tks_workspace::WorkspacePolicies::default()
            }),
            ..tks_sdk::CreateOptions::default()
        },
        &tks_sdk::OpenOptions::default(),
    )
    .unwrap();
    let l1 = L1::new(Box::new(tks), "inprocess");
    let mut docs: Vec<(String, String, String)> = cs
        .iter()
        .map(|c| (c.id.clone(), c.day.clone(), c.text.clone()))
        .collect();
    docs.extend((0..growth).map(filler));
    for (id, day, text) in &docs {
        let fid = if id.starts_with("mtg-") {
            "STT_SUMMARY"
        } else {
            "RAW_TRANSCRIPT"
        };
        l1.call(
            "documents.put",
            &json!({"external_key": id, "text": text, "date": day, "fidelity": fid, "idempotency_key": format!("put-{id}")}),
        )
        .unwrap();
    }
    let transport = Scripted {
        asks: cs
            .iter()
            .filter(|c| c.want != Want::NoRecord)
            .map(|c| (c.ask.clone(), c.owner.clone(), c.status))
            .collect(),
    };
    let log = ProgressLog::default();
    let state_dir = dir.path().join("state");
    let mut pipe = Pipeline::new(&l1, state_dir.clone(), &Map::new(), &log);
    let mut opts = DrainOptions {
        backoff_base: 0.0,
        ..DrainOptions::default()
    };
    pipe.postpass = Some((root.clone(), state_dir.join("runs").join(&opts.run_id)));
    let rep = pipe.run(&mut opts, &transport, None, None, true, None).unwrap();
    assert_eq!(rep["docs"]["incomplete"], json!(0), "{rep}");
    let rows = l1.call("commitments.query", &json!({"limit": 1000})).unwrap()["commitments"]
        .as_array()
        .cloned()
        .unwrap();
    (dir, l1, rows)
}

/// The reader's asks at `as_of` in every band by rec id (copies included), and the default view's rec ids.
fn views(l1: &L1, as_of: &str) -> (Map<String, Value>, Vec<String>) {
    let all = l1
        .call(
            "commitments.asks",
            &json!({"as_of": as_of, "include_done": true, "include_stale": true, "include_involved": true, "include_lapsed": true,
                    "limit": 200, "max_bytes": 60000}),
        )
        .unwrap();
    let mut by = Map::new();
    for x in all["asks"].as_array().unwrap() {
        by.insert(x["rec_id"].as_str().unwrap().to_string(), x.clone());
        for c in x["copies"].as_array().into_iter().flatten() {
            by.insert(c.as_str().unwrap().to_string(), x.clone());
        }
    }
    let def = l1
        .call(
            "commitments.asks",
            &json!({"as_of": as_of, "limit": 200, "max_bytes": 60000}),
        )
        .unwrap();
    let ids = def["asks"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| x["rec_id"].as_str().unwrap().to_string())
        .collect();
    (by, ids)
}

fn full_name(n: &str) -> String {
    let mut p = n.split(", ");
    let last = p.next().unwrap_or_default();
    format!("{} {last}", p.next().unwrap_or_default())
}

fn first_name(n: &str) -> String {
    n.split(", ").nth(1).unwrap_or(n).to_string()
}

/// AX-1 (class `a question or request put directly to the reader is an action row`).
#[test]
fn class_direct_ask_to_reader_is_an_action_row() {
    let cs: Vec<Case> = (0..6).flat_map(cases).collect();
    for growth in [0, 5] {
        let (_dir, l1, rows) = run(&cs, growth);
        for c in &cs {
            // two days after the message: the ask is fresh
            let as_of = format!("{}{:02}", &c.day[..8], c.day[8..].parse::<u32>().unwrap() + 2);
            let (asks, default_ids) = views(&l1, &as_of);
            let row = rows.iter().find(|r| r["quote"].as_str() == Some(c.ask.as_str()));
            match c.want {
                Want::NoRecord => {
                    assert!(
                        row.is_none(),
                        "{} (+{growth}): excluded ask got a record: {row:?}",
                        c.id
                    );
                    continue;
                }
                _ => {
                    assert!(row.is_some(), "{} (+{growth}): no record for {:?}", c.id, c.ask);
                }
            }
            let row = row.unwrap();
            assert_eq!(row["kind"], json!("action"), "{} (+{growth}): {row}", c.id);
            let rid = row["rec_id"].as_str().unwrap();
            let listed = asks.get(rid);
            match c.want {
                Want::Open => {
                    assert!(
                        default_ids.iter().any(|x| x == rid)
                            || listed.is_some_and(
                                |x| default_ids.contains(&x["rec_id"].as_str().unwrap().to_string())
                            ),
                        "{} (+{growth}): open ask to the reader not in the default my_asks view: {row} / {listed:?}",
                        c.id
                    );
                }
                Want::Done => {
                    // answered in the thread: a done row, never in the default view (listed, if at all, as answered or done)
                    assert_eq!(row["status"], json!("done"), "{} (+{growth}): {row}", c.id);
                    assert!(
                        !default_ids.iter().any(|y| y == rid),
                        "{} (+{growth}): answered ask in the default view",
                        c.id
                    );
                    if let Some(x) = listed {
                        assert!(
                            matches!(x["band"].as_str(), Some("done" | "answered")),
                            "{} (+{growth}): answered ask not done: {x}",
                            c.id
                        );
                    }
                }
                Want::NotReaders => {
                    assert!(
                        !default_ids.iter().any(|y| y == rid),
                        "{} (+{growth}): another person's ask in the reader's view: {row}",
                        c.id
                    );
                    if let Some(x) = listed {
                        assert_ne!(
                            x["role"],
                            json!("own"),
                            "{} (+{growth}): another person's ask is the reader's own: {x}",
                            c.id
                        );
                    }
                }
                Want::NoRecord => unreachable!(),
            }
        }
    }
}
