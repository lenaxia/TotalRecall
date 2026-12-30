//! Class-level regression test (rust-port-common "CLASS-LEVEL REGRESSION TESTS") for AG-1, the answering procedure (thread 477, O3+L):
//! after `tks_recall`, read the full text of the 3 to 5 most relevant documents, always including the newest one on the topic; answer
//! every part; never claim absence or "still open" without reading the newest document. What is deterministic, and tested here:
//! - every transport that serves MCP (the `tks mcp` binary, every catalogue and protocol version) gives the procedure in the
//!   `initialize` instructions (beside RC-19's next-page rule, which it must not contradict), and every catalogue that lists `tks_recall` gives it in that description; no other tool grows it and no
//!   text anywhere limits the answer's length;
//! - the recall page, over MCP (`tks_recall` with `full`, the text block) and the CLI (`tks recall --json`), makes the newest document
//!   on the topic identifiable: its doc id and date head a group, and it is the newest-dated group on the topic, when a follow-up
//!   supersedes the first document (mail reply, ticket comment, later meeting, status mail after a design table, chat, revised plan),
//!   in either ingestion order and as unrelated documents are added. Near-misses: a back-dated restatement ingested last, and a newer
//!   document of another subject sharing the question's words, are never taken as the newest on the topic.
//!
//! No model is called: the procedure's text is checked where a model reads it, and the page is checked for what the procedure needs.
//! Invented names, 2029-2031.
#![allow(
    clippy::too_many_lines,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::needless_pass_by_value,
    clippy::similar_names,
    clippy::items_after_statements,
    clippy::type_complexity,
    clippy::many_single_char_names
)] // class tests: a test fails by panicking; tables and generated text

use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use tks_sdk::{Api, CreateOptions, OpenOptions, Tks};
use tks_workspace::SettableClock;

fn tks() -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_tks"));
    c.env_remove("TKS_HTTP_TOKEN")
        .env_remove("TKS_CORPUS")
        .env_remove("TKS_DB");
    c
}

/// The sentences of the procedure, as a model reads them (instructions) and as the `tks_recall` description states them.
const INSTRUCTION_PARTS: [&str; 5] = [
    "read the full text (tks_document with include_text) of the 3 to 5 most relevant documents, always including the newest one on the topic",
    "answer every part of the question (facts, decisions, dates, owners, reasons, current status), newest state first",
    "Before calling an item open, overdue or absent, read the newest document on it",
    "Start a question with tks_recall",
    "read the next page (tks_recall with the page's `cursor`)",
];
const RECALL_PARTS: [&str; 4] = [
    "read the full text (tks_document, include_text: true) of the 3 to 5 most relevant documents, always including the newest one on the topic",
    "answer every part (facts, decisions, dates, owners, reasons, current status), newest state first",
    "check them and the newest document before calling anything still open, overdue or absent",
    "call tks_recall again with the same question and that `cursor`",
];

/// A text that limits an answer's length ("1-5 sentences", "in 2 to 4 sentences", "be brief", "at most 3 sentences").
fn limits_length(t: &str) -> Option<String> {
    let re = regex_lite(t);
    re.or_else(|| {
        let l = t.to_lowercase();
        [
            "be brief",
            "keep answers short",
            "keep it short",
            "one sentence",
            "a single sentence",
        ]
        .iter()
        .find(|p| l.contains(*p))
        .map(|p| (*p).to_string())
    })
}

/// `N-M sentences`, `N to M sentences`, `at most N sentences`, `N sentences` (no regex crate in this test's dependencies).
fn regex_lite(t: &str) -> Option<String> {
    let w: Vec<String> = t
        .to_lowercase()
        .split(|c: char| c.is_whitespace() || c == ',' || c == '(' || c == ')')
        .map(str::to_string)
        .collect();
    for (i, x) in w.iter().enumerate() {
        if x.starts_with("sentence") && i > 0 {
            let prev = &w[i - 1];
            let numeric =
                |s: &str| !s.is_empty() && s.chars().all(|c| c.is_ascii_digit() || c == '-' || c == '–');
            if numeric(prev) {
                return Some(w[i.saturating_sub(3)..=i].join(" "));
            }
        }
    }
    None
}

struct Mcp {
    child: std::process::Child,
    out: BufReader<std::process::ChildStdout>,
    n: u64,
}

impl Mcp {
    fn start(ws: &Path, catalogue: &str) -> Self {
        let mut child = tks()
            .args(["mcp", "--workspace", ws.to_str().unwrap(), "--tools", catalogue])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let out = BufReader::new(child.stdout.take().unwrap());
        Self { child, out, n: 0 }
    }

    fn rpc(&mut self, method: &str, params: Value) -> Value {
        self.n += 1;
        let msg = json!({"jsonrpc": "2.0", "id": self.n, "method": method, "params": params});
        let stdin = self.child.stdin.as_mut().unwrap();
        writeln!(stdin, "{msg}").unwrap();
        stdin.flush().unwrap();
        let mut line = String::new();
        self.out.read_line(&mut line).unwrap();
        serde_json::from_str(&line).unwrap_or_else(|e| panic!("{e}: {line:?}"))
    }

    fn finish(mut self) {
        drop(self.child.stdin.take());
        let _ = self.child.wait();
    }
}

fn create(dir: &Path) -> (PathBuf, Tks) {
    let seed = json!({"persons": {"ivo": {"type": "Person", "name": "Ivo Brandt", "aliases": ["Ivo Brandt", "Ivo"]}}});
    let opts = OpenOptions {
        clock: Some(Arc::new(SettableClock::at(1_930_000_000))),
        require_keys: false,
        ..OpenOptions::default()
    };
    let root = dir.join("ws");
    let t = Tks::create(
        &root,
        &CreateOptions {
            seed: Some(seed),
            ..CreateOptions::default()
        },
        &opts,
    )
    .unwrap();
    (root, t)
}

/// One document: id, date, text, and one fact (subject, predicate, object) whose quote is the text's last line.
struct Doc {
    id: &'static str,
    date: &'static str,
    text: String,
    fact: (&'static str, &'static str, &'static str),
}

fn put(t: &Tks, d: &Doc) {
    t.call(
        "poc.ingest_doc",
        &json!({"text": d.text, "source": format!("{}.md", d.id), "date": d.date, "doc_id": d.id}),
    )
    .unwrap();
    let quote = d
        .text
        .trim_end()
        .lines()
        .last()
        .unwrap()
        .trim_start_matches("- ")
        .trim();
    let (s, p, o) = d.fact;
    let fact = json!({"subject": s, "predicate": p, "object": o, "qualifiers": {}, "quote": quote,
                      "assertion_mode": "OBSERVATION", "time_resolution": "EXPLICIT_DATE", "valid_from": d.date, "supersedes": null});
    t.call(
        "poc.apply_response",
        &json!({"doc_id": d.id, "response": {"facts": [fact]}}),
    )
    .unwrap();
}

/// A variant: the topic (as written in its documents), the question, the first document, the follow-up that supersedes it, and
/// whether the follow-up is ingested first.
struct Variant {
    name: &'static str,
    topic: &'static str,
    question: &'static str,
    first: Doc,
    follow: Doc,
    follow_first: bool,
}

fn variants() -> Vec<Variant> {
    vec![
        Variant {
            name: "mail thread reply",
            topic: "Halvard cutover",
            question: "Is the Halvard cutover still blocked?",
            first: Doc {
                id: "m-halvard-1",
                date: "2030-03-02",
                text: "Subject: Halvard cutover\n\nHi all,\n\nThe Halvard cutover is blocked on the vendor certificate.\n".into(),
                fact: ("Halvard cutover", "status", "blocked"),
            },
            follow: Doc {
                id: "m-halvard-2",
                date: "2030-03-20",
                text: "Subject: Re: Halvard cutover\n\nFollowing up on the thread below.\n\nThe Halvard cutover is done; the certificate arrived.\n".into(),
                fact: ("Halvard cutover", "status", "done"),
            },
            follow_first: false,
        },
        Variant {
            name: "ticket comment",
            topic: "Corvid-7 importer",
            question: "What is the status of the Corvid-7 importer lag ticket?",
            first: Doc {
                id: "t-corvid-1",
                date: "2029-08-11",
                text: "Ticket TT-4417: Corvid-7 importer lag\nSeverity 3\n\nThe Corvid-7 importer fix is in development.\n".into(),
                fact: ("Corvid-7 importer", "status", "in development"),
            },
            follow: Doc {
                id: "t-corvid-2",
                date: "2029-09-02",
                text: "Ticket TT-4417: Corvid-7 importer lag (comment)\n\nResolved. The Corvid-7 importer fix is done and deployed.\n".into(),
                fact: ("Corvid-7 importer", "status", "done"),
            },
            follow_first: true,
        },
        Variant {
            name: "later meeting moves a date",
            topic: "Quillon migration",
            question: "When is the Quillon migration planned?",
            first: Doc {
                id: "n-quillon-1",
                date: "2030-11-04",
                text: "Quillon migration sync\nAttendees: Ivo Brandt\n\nDiscussion\n- The Quillon migration target date is 2031-02-01.\n".into(),
                fact: ("Quillon migration", "target_date", "2031-02-01"),
            },
            follow: Doc {
                id: "n-quillon-2",
                date: "2030-12-09",
                text: "Quillon migration sync\nAttendees: Ivo Brandt\n\nDiscussion\n- The Quillon migration target date moved to 2031-03-15.\n".into(),
                fact: ("Quillon migration", "target_date", "2031-03-15"),
            },
            follow_first: false,
        },
        Variant {
            name: "status mail after a design table",
            topic: "Brindle export",
            question: "Is the Brindle export at risk?",
            first: Doc {
                id: "d-brindle-1",
                date: "2030-06-04",
                text: "# Brindle export design\n\n## Risks\n\n| item | state |\n|---|---|\n| Brindle export | at risk |\n".into(),
                fact: ("Brindle export", "status", "at risk"),
            },
            follow: Doc {
                id: "m-brindle-2",
                date: "2030-07-19",
                text: "Subject: Brindle export weekly status\n\nThe Brindle export is on track again after the schema fix.\n".into(),
                fact: ("Brindle export", "status", "on track"),
            },
            follow_first: true,
        },
        Variant {
            name: "chat follow-up",
            topic: "Marlow ingest",
            question: "Why is the Marlow ingest paused?",
            first: Doc {
                id: "c-marlow-1",
                date: "2029-11-03",
                text: "DM with Ivo Brandt\n\nIvo Brandt: the Marlow ingest is paused until the quota bump lands\n".into(),
                fact: ("Marlow ingest", "status", "paused"),
            },
            follow: Doc {
                id: "c-marlow-2",
                date: "2029-11-28",
                text: "DM with Ivo Brandt\n\nIvo Brandt: quota bump landed, the Marlow ingest is ga now\n".into(),
                fact: ("Marlow ingest", "status", "ga"),
            },
            follow_first: false,
        },
        Variant {
            name: "revised plan among other plans",
            topic: "Tessaly beta",
            question: "Has the Tessaly beta date slipped?",
            first: Doc {
                id: "p-tessaly-1",
                date: "2030-08-14",
                text: "# Tessaly plan\n\n## Dates\n\nThe Tessaly beta target date is 2030-10-10.\n".into(),
                fact: ("Tessaly beta", "target_date", "2030-10-10"),
            },
            follow: Doc {
                id: "p-tessaly-2",
                date: "2030-09-30",
                text: "# Tessaly plan (rev 2)\n\n## Dates\n\nThe Tessaly beta target date is now 2030-12-01.\n".into(),
                fact: ("Tessaly beta", "target_date", "2030-12-01"),
            },
            follow_first: true,
        },
    ]
}

/// The near-misses added to every variant's workspace: a back-dated restatement of the first state, ingested last, and a newer
/// document about another subject that shares the question's words.
fn near_misses(v: &Variant) -> Vec<Doc> {
    let (s, p, o) = v.first.fact;
    vec![
        Doc {
            id: "z-restated",
            date: "2029-01-15",
            text: format!(
                "Background notes\n\nAs noted earlier, the {} status was {o}.\n",
                v.topic
            ),
            fact: (s, p, o),
        },
        Doc {
            id: "z-other",
            date: "2031-06-30",
            text: "Subject: Ormond status\n\nWhy is the Ormond rollout still blocked or paused, and when is it planned? The Ormond date slipped; its risk is open.\n"
                .to_string(),
            fact: ("Ormond rollout", "status", "blocked"),
        },
    ]
}

/// Unrelated documents of other subjects (corpus growth).
fn growth(t: &Tks, n: usize) {
    for g in 0..n {
        let date = format!("2030-{:02}-{:02}", 1 + g % 12, 1 + g % 27);
        let text = format!("Heater log {g}\n\nThe heater unit {g} cycled twice and is on track.\n");
        let id: &'static str = Box::leak(format!("g{g}").into_boxed_str());
        let subj: &'static str = Box::leak(format!("heater unit {g}").into_boxed_str());
        let date: &'static str = Box::leak(date.into_boxed_str());
        put(
            t,
            &Doc {
                id,
                date,
                text,
                fact: (subj, "status", "on track"),
            },
        );
    }
}

/// What a reader following AG-1 takes as "the newest document on the topic": among the page's slot answers (and their history
/// values) and document groups that name the topic's distinctive word (its first word) in a title, claim, quote or subject, the one
/// with the latest date (doc id breaks ties). `None` when nothing on the page names it.
fn newest_on_topic(page: &Value, topic: &str) -> Option<(String, String)> {
    let word = topic.split_whitespace().next().unwrap().to_lowercase();
    let names = |v: &Value| {
        ["title", "claim", "quote", "subject", "doc_title"]
            .iter()
            .any(|k| v[*k].as_str().unwrap_or_default().to_lowercase().contains(&word))
    };
    let mut cands: Vec<(String, String)> = Vec::new();
    let mut take = |v: &Value| {
        if let (Some(id), Some(date)) = (v["doc_id"].as_str(), v["date"].as_str()) {
            cands.push((id.to_string(), date.to_string()));
        }
    };
    for a in page["answer"].as_array().into_iter().flatten() {
        if names(a) {
            take(a);
            for h in a["history"].as_array().into_iter().flatten() {
                take(h);
            }
        }
    }
    for g in page["groups"].as_array().into_iter().flatten() {
        if names(g) || g["rows"].as_array().into_iter().flatten().any(&names) {
            take(g);
        }
    }
    cands
        .into_iter()
        .max_by(|(ia, da), (ib, db)| (da, ia).cmp(&(db, ib)))
}

/// AG-1: the procedure is where every MCP client reads it; nothing else grows it or limits the answer's length.
#[test]
fn class_answer_reads_newest_doc_guidance_on_every_transport() {
    let tmp = tempfile::tempdir().unwrap();
    let (root, t) = create(tmp.path());
    drop(t);
    let mut bad = Vec::new();
    for catalogue in tks_mcp::CATALOGUES {
        for proto in ["2025-06-18", "2025-03-26", "2024-11-05", "1999-01-01"] {
            let mut m = Mcp::start(&root, catalogue);
            let init = m.rpc("initialize", json!({"protocolVersion": proto, "capabilities": {}, "clientInfo": {"name": "t", "version": "1"}}));
            let ins = init["result"]["instructions"]
                .as_str()
                .unwrap_or_default()
                .to_string();
            for p in INSTRUCTION_PARTS {
                if !ins.contains(p) {
                    bad.push(format!("{catalogue} {proto}: instructions lack {p:?}"));
                }
            }
            if let Some(l) = limits_length(&ins) {
                bad.push(format!(
                    "{catalogue} {proto}: instructions limit the length: {l:?}"
                ));
            }
            let list = m.rpc("tools/list", json!({}));
            for tool in list["result"]["tools"].as_array().unwrap() {
                let name = tool["name"].as_str().unwrap();
                let d = tool["description"].as_str().unwrap_or_default();
                if name == "tks_recall" {
                    for p in RECALL_PARTS {
                        if !d.contains(p) {
                            bad.push(format!("{catalogue} {proto}: tks_recall lacks {p:?}"));
                        }
                    }
                } else if d.contains("newest one on the topic") || d.contains("3 to 5 most relevant") {
                    // near-miss: the catalogue stays small, only tks_recall carries the procedure
                    bad.push(format!("{catalogue}: {name} repeats the procedure"));
                }
                if let Some(l) = limits_length(d) {
                    bad.push(format!("{catalogue}: {name} limits the answer length: {l:?}"));
                }
            }
            if tks_mcp::is_daily_family(catalogue)
                && !list["result"]["tools"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|x| x["name"] == "tks_recall")
            {
                bad.push(format!("{catalogue}: no tks_recall"));
            }
            m.finish();
        }
    }
    // the detector itself: near-misses it must flag and must not flag
    for (s, want) in [
        ("Give a direct, complete answer in 1-5 sentences.", true),
        ("Answer in 2 to 4 sentences.", true),
        ("Keep it short.", true),
        ("Use as many sentences as that takes.", false),
        ("Read the 3 to 5 most relevant documents.", false),
        ("Answer every part of the question.", false),
    ] {
        assert_eq!(limits_length(s).is_some(), want, "{s}");
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

/// AG-1: the recall page makes the newest document on the topic identifiable (doc id and date head its group; it is the newest-dated
/// group naming the topic) over MCP and the CLI, for six follow-up shapes, both ingestion orders, near-misses and corpus growth.
#[test]
fn class_answer_reads_newest_doc_recall_page_identifies_it() {
    let mut bad = Vec::new();
    for n in [0usize, 15, 45] {
        for v in variants() {
            let tmp = tempfile::tempdir().unwrap();
            let (root, t) = create(tmp.path());
            if v.follow_first {
                put(&t, &v.follow);
                put(&t, &v.first);
            } else {
                put(&t, &v.first);
                put(&t, &v.follow);
            }
            growth(&t, n);
            for d in near_misses(&v) {
                put(&t, &d);
            }
            drop(t);
            let want = (v.follow.id.to_string(), v.follow.date.to_string());
            // MCP: the full page as structuredContent, and the text block a model reads
            let mut m = Mcp::start(&root, "daily");
            m.rpc("initialize", json!({"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "t", "version": "1"}}));
            let r = m.rpc(
                "tools/call",
                json!({"name": "tks_recall", "arguments": {"question": v.question, "full": true}}),
            );
            let page = &r["result"]["structuredContent"];
            let text = r["result"]["content"][0]["text"]
                .as_str()
                .unwrap_or_default()
                .to_string();
            // the lean call (what the daily catalogue answers by default) carries the same group heads
            let lean = m.rpc(
                "tools/call",
                json!({"name": "tks_recall", "arguments": {"question": v.question}}),
            );
            let lean_groups = lean["result"]["structuredContent"]["groups"].clone();
            m.finish();
            let got = newest_on_topic(page, v.topic);
            if got.as_ref() != Some(&want) {
                bad.push(format!(
                    "growth {n} {}: mcp newest on topic {got:?}, want {want:?}",
                    v.name
                ));
            }
            // hint-b SIF-3: the page hint keeps AG-1's step in its shorter form (the MCP instructions and the tks_recall
            // description name tks_document)
            if !text.contains("Then read the top documents in full, the newest included.") {
                bad.push(format!(
                    "growth {n} {}: the page footer lacks the AG-1 clause",
                    v.name
                ));
            }
            let head = format!("== {} {}", want.0, want.1);
            if !text.contains(&head) {
                bad.push(format!("growth {n} {}: the text block lacks {head:?}", v.name));
            }
            if !lean_groups
                .as_array()
                .into_iter()
                .flatten()
                .any(|g| g["doc_id"] == want.0 && g["date"] == want.1)
            {
                bad.push(format!(
                    "growth {n} {}: the lean index lacks the follow-up's doc id and date",
                    v.name
                ));
            }
            // near-misses: neither the back-dated restatement nor the newer other-subject document is the newest on the topic
            for nm in ["z-restated", "z-other"] {
                if got.as_ref().is_some_and(|(id, _)| id == nm) {
                    bad.push(format!(
                        "growth {n} {}: {nm} taken as the newest on the topic",
                        v.name
                    ));
                }
            }
            // the CLI (`tks recall --json`, the SDK page) agrees
            let out = tks()
                .args([
                    "--workspace",
                    root.to_str().unwrap(),
                    "recall",
                    v.question,
                    "--json",
                ])
                .stdin(Stdio::null())
                .output()
                .unwrap();
            assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
            let cli: Value = serde_json::from_slice(&out.stdout).unwrap();
            let got_cli = newest_on_topic(&cli, v.topic);
            if got_cli.as_ref() != Some(&want) {
                bad.push(format!(
                    "growth {n} {}: cli newest on topic {got_cli:?}, want {want:?}",
                    v.name
                ));
            }
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}
