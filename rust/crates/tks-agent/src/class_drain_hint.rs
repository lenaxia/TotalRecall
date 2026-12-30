//! agent-ux AU-2: `tks agent drain` accepted extraction steps but its report ended with the counts alone; nothing of those documents
//! was in recall until a later `tks agent run` reconciled them, and nothing said so. `drain` is the model loop alone by design (the
//! reference's `drain` command: `tasks.plan` + the drain; `run` is plan -> drain -> reconcile -> apply; docs/sop/drain.md step C.4
//! "finishes with `run --docs <doc ids>`"), so the fix is the report: a drain that had steps accepted ends with a line naming the
//! documents and the command that reconciles them. The class `class_drain_report_names_the_reconcile_command`: whatever the
//! documents (meeting / chat / ticket / mail, 2029-2031, 1..12 of them), the drain's last line says "not reconciled yet" with the
//! count of documents that had steps accepted and `tks agent <hint>run --docs <their ids>` (`run` alone past 10 ids); recall holds
//! none of their records after the drain and every one after that command. Near misses that must NOT print the line: a drain with
//! nothing to do (no documents, or every step already answered and reconciled), and a drain whose every answer was rejected.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::too_many_lines
)] // class tests: a test fails by panicking; generated text

use crate::cli::fmt_drain;
use crate::client::L1;
use crate::drain::{Drain, DrainOptions};
use crate::pipeline::Pipeline;
use crate::runlog::ProgressLog;
use crate::transports::{ModelRequest, ModelTransport, TransportError};
use serde_json::{Map, Value, json};

/// Answers every step; `bad`: answers an extraction step with a quote that is not in the chunk (always rejected).
struct Scripted {
    sentences: Vec<String>,
    bad: bool,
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
            "categorize_document" if self.bad => json!({"category": 7}),
            "categorize_document" => {
                json!({"category": "thread", "category_type": "meeting_notes", "expected_item_kinds": [], "key_terms": [],
                       "purpose": "Synthetic.", "reading_notes": "Short.", "suggested_chunking": [], "topics": []})
            }
            "extract_chunk" => {
                let records: Vec<Value> = self
                    .sentences
                    .iter()
                    .filter(|s| req.prompt.contains(s.as_str()))
                    .map(|s| json!({"kind": "event", "text": s, "quote": s, "owner": null, "status": "done", "due": null}))
                    .collect();
                json!({"entities": [], "facts": [], "new_terms": [], "records": records, "unresolved_mentions": []})
            }
            other => panic!("unexpected model step {other}"),
        };
        Ok(tks_core::pyjson::dumps(&v))
    }
}

const KINDS: [&str; 4] = ["meeting", "chat", "ticket", "mail"];
const WORDS: [&str; 6] = ["heron", "basalt", "juniper", "quarry", "lumen", "thistle"];

/// Document `v`: one sentence, a head by kind; (external key, day, fidelity, text, sentence).
fn doc(v: usize) -> (String, String, &'static str, String, String) {
    let kind = KINDS[v % KINDS.len()];
    let day = format!("{}-{:02}-{:02}", 2029 + v % 3, 1 + v % 12, 2 + v % 25);
    let s = format!(
        "The {} relay {v} was recalibrated for the night shift.",
        WORDS[v % WORDS.len()]
    );
    let head = match kind {
        "meeting" => format!("Source: meeting-summary\nSubject: Relay weekly {v}\nDate: {day}\n"),
        "chat" => format!("Source: slack\nSubject: #relay-{v}: thread\nDate: {day}\nChannel: #relay-{v}\n"),
        "ticket" => format!("Source: ticket\nSubject: Ticket {v}: relay\nDate: {day}\n"),
        _ => format!(
            "Source: email\nSubject: RE: relay {v}\nFrom: Ines Marlow <ines{v}@example.com>\nDate: {day}\n"
        ),
    };
    let fid = if kind == "meeting" {
        "STT_SUMMARY"
    } else {
        "RAW_TRANSCRIPT"
    };
    (format!("drn-{kind}-{v}"), day, fid, format!("{head}\n{s}\n"), s)
}

struct World {
    _dir: tempfile::TempDir,
    state: std::path::PathBuf,
    l1: L1,
    ids: Vec<String>,
    sentences: Vec<String>,
}

fn world(n: usize, offset: usize) -> World {
    let dir = tempfile::tempdir().unwrap();
    let tks = tks_sdk::Tks::create(
        dir.path().join("ws"),
        &tks_sdk::CreateOptions::default(),
        &tks_sdk::OpenOptions::default(),
    )
    .unwrap();
    let l1 = L1::new(Box::new(tks), "inprocess");
    let (mut ids, mut sentences) = (Vec::new(), Vec::new());
    for v in offset..offset + n {
        let (key, day, fid, text, s) = doc(v);
        let r = l1
            .call(
                "documents.put",
                &json!({"external_key": key, "text": text, "date": day, "fidelity": fid, "idempotency_key": format!("put-{key}")}),
            )
            .unwrap();
        ids.push(
            r["doc_id"]
                .as_str()
                .or_else(|| r["document"]["doc_id"].as_str())
                .unwrap()
                .to_string(),
        );
        sentences.push(s);
    }
    ids.sort();
    World {
        state: dir.path().join("state"),
        _dir: dir,
        l1,
        ids,
        sentences,
    }
}

impl World {
    /// `tks agent drain`: `tasks.plan`, the drain, the text report.
    fn drain(&self, bad: bool, run_id: &str) -> (crate::drain::DrainResult, String) {
        let log = ProgressLog::default();
        self.l1
            .call(
                "tasks.plan",
                &json!({"idempotency_key": format!("{run_id}-plan")}),
            )
            .unwrap();
        let t = Scripted {
            sentences: self.sentences.clone(),
            bad,
        };
        let d = Drain::new(
            &self.l1,
            &t,
            DrainOptions {
                backoff_base: 0.0,
                max_item_tries: 1,
                run_id: run_id.into(),
                ..DrainOptions::default()
            },
            &log,
        );
        let res = d.run();
        let text = fmt_drain(&res, "--workspace /ws ");
        (res, text)
    }

    /// The reconcile the line names: `tks agent run --docs <ids>` (no transport needed: the steps are answered).
    fn run_docs(&self, ids: Option<&[String]>) -> Value {
        let log = ProgressLog::default();
        let pipe = Pipeline::new(&self.l1, self.state.clone(), &Map::new(), &log);
        let mut opts = DrainOptions {
            backoff_base: 0.0,
            run_id: "reconcile-1".into(),
            ..DrainOptions::default()
        };
        let t = Scripted {
            sentences: self.sentences.clone(),
            bad: false,
        };
        pipe.run(&mut opts, &t, ids, None, true, None).unwrap()
    }

    /// How many of the world's sentences recall holds as records.
    fn in_recall(&self) -> usize {
        let rows = self
            .l1
            .call("commitments.query", &json!({"limit": 1000}))
            .unwrap()["commitments"]
            .as_array()
            .cloned()
            .unwrap();
        self.sentences
            .iter()
            .filter(|s| rows.iter().any(|r| r["quote"].as_str() == Some(s.as_str())))
            .count()
    }
}

const LINE: &str = "not reconciled yet:";

#[test]
fn class_drain_report_names_the_reconcile_command() {
    for (n, offset) in [(1usize, 0usize), (3, 5), (4, 11), (10, 2), (12, 7)] {
        let w = world(n, offset);
        let (res, text) = w.drain(false, &format!("drn-{n}"));
        let ctx = format!("{n} docs from {offset}: {text}");
        assert_eq!(res.stopped_because, "drained", "{ctx}");
        assert!(
            res.counts["accepted"].as_i64().unwrap() >= i64::try_from(n).unwrap(),
            "{ctx}"
        );
        assert_eq!(res.accepted_docs, w.ids, "{ctx}");
        let last = text.lines().last().unwrap();
        assert!(last.starts_with(LINE), "{ctx}");
        assert!(
            last.contains(&format!(" {n} document(s) with accepted steps are not in recall")),
            "{ctx}"
        );
        let cmd = last.split("reconcile + apply: ").nth(1).unwrap();
        if n <= 10 {
            assert_eq!(
                cmd,
                format!("tks agent --workspace /ws run --docs {}", w.ids.join(" ")),
                "{ctx}"
            );
        } else {
            assert_eq!(cmd, "tks agent --workspace /ws run", "{ctx}");
        }
        // the line is true: nothing in recall yet ...
        assert_eq!(w.in_recall(), 0, "{ctx}: the drain reconciled after all");
        // ... and the command it names puts every record there
        let ids: Vec<String> = cmd
            .split(" --docs ")
            .nth(1)
            .map_or_else(Vec::new, |s| s.split(' ').map(str::to_string).collect());
        let rep = w.run_docs(if ids.is_empty() { None } else { Some(&ids) });
        assert_eq!(rep["reconcile"]["documents_reconciled"], json!(n), "{ctx}: {rep}");
        assert_eq!(w.in_recall(), n, "{ctx}");
        // near miss: drain again, nothing left to answer, nothing accepted: no line
        let (res2, text2) = w.drain(false, &format!("drn-{n}-again"));
        assert!(res2.accepted_docs.is_empty(), "{ctx}: {text2}");
        assert!(!text2.contains(LINE), "{ctx}: {text2}");
        assert_eq!(text2.lines().count(), 1, "{text2}");
    }
    // near miss: an empty workspace
    let w = world(0, 0);
    let (_, text) = w.drain(false, "drn-empty");
    assert!(!text.contains(LINE), "{text}");
    // near miss: every answer rejected (nothing accepted, nothing to reconcile)
    let w = world(3, 20);
    let (res, text) = w.drain(true, "drn-bad");
    assert_eq!(
        res.counts.get("accepted").and_then(Value::as_i64).unwrap_or(0),
        0,
        "{text}"
    );
    assert!(res.accepted_docs.is_empty(), "{text}");
    assert!(!text.contains(LINE), "{text}");
}
