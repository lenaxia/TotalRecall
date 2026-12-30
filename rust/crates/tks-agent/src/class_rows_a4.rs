//! rows-a4 item 8 (audit #4 H2-09): a record of a multi-day thread is dated by the message its sentence sits in, whichever path
//! reconciled its document. The daily finish ran the post-passes (`stated_by.json` gives each record its message's day) around the
//! reconcile; `tks agent run --docs` (the drain SOP, the HR-0 catch-up) reconciled alone, so every record of such a document kept the
//! document's day: `event_date` was missing and `since` / `until` (WP3-1's `record_day`) filtered it on the wrong day.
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

/// One generated thread: its source line, document day, the messages (header, day, sentence) and whether it has message blocks.
struct Thread {
    id: String,
    kind: &'static str,
    doc_day: String,
    text: String,
    /// (sentence, the day its record must carry)
    sentences: Vec<(String, String)>,
}

/// Answers the model steps of the generated documents: a fixed categorization, and for an extraction step one record per sentence
/// the chunk holds (the record's quote is the sentence, verbatim).
struct Scripted {
    sentences: Vec<String>,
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
                json!({"category": "thread", "category_type": category_type(&req.prompt), "expected_item_kinds": [],
                                            "key_terms": [], "purpose": "Synthetic.", "reading_notes": "Short.", "suggested_chunking": [],
                                            "topics": []})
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

/// The category a document's `Source:` line gives (what a model answers for it).
fn category_type(prompt: &str) -> &'static str {
    if prompt.contains("Source: slack") {
        "chat"
    } else if prompt.contains("Source: ticket") {
        "ticket"
    } else if prompt.contains("Source: email") {
        "email_thread"
    } else {
        "meeting_notes"
    }
}

const NAMES: [(&str, &str, &str); 6] = [
    ("Varga, Odile", "ovarga", "odile@example.net"),
    ("Pell, Ansa", "ansap", "ansa@example.net"),
    ("Okafor, Teju", "tejuo", "teju@example.net"),
    ("Lind, Maren", "mlind", "maren@example.net"),
    ("Arce, Bruno", "barce", "bruno@example.net"),
    ("Holm, Ilse", "iholm", "ilse@example.net"),
];

const TEAMS: [&str; 6] = ["moraine", "fjord", "caldera", "tundra", "estuary", "mesa"];

const SENTENCES: [&str; 6] = [
    "The quorn importer backfill finished for the eastern shard.",
    "Promotion of the larkspur pipeline stays disabled until the alarm clears.",
    "The vellum cache was rebuilt and the hit rate is back to normal.",
    "We rolled back the tamarind config after the canary failed.",
    "The ostrava dashboard now shows the corrected latency numbers.",
    "The juniper runbook was updated with the new failover steps.",
];

/// The thread of variant `v`: a chat, ticket or mail layout (by `v`), 3 messages over 3 days (the last on the document's day), the
/// sentences placed at the first, middle or last message in turn; a meeting summary (no message blocks) for the near miss.
fn thread(v: usize) -> Thread {
    let year = 2029 + (v % 3);
    let (m, d0) = (1 + (v % 9), 3 + v);
    let day = |k: usize| format!("{year}-{m:02}-{:02}", d0 + 2 * k);
    let doc_day = day(2);
    let (who, login, mail) = NAMES[v % NAMES.len()];
    let (who2, login2, mail2) = NAMES[(v + 1) % NAMES.len()];
    let order = [v % 3, (v + 1) % 3, (v + 2) % 3];
    let mut sentences = Vec::new();
    let kind = ["chat", "ticket", "mail"][v % 3];
    let head = |k: usize| -> String {
        let (w, l, a) = if k.is_multiple_of(2) {
            (who, login, mail)
        } else {
            (who2, login2, mail2)
        };
        match kind {
            "chat" => format!("--- {w} <{a}> @ {}T{:02}:15:00-08:00", day(k), 9 + k),
            "ticket" => format!("--- {l} @ {}T{:02}:40:12Z (correspondence)", day(k), 16 + k),
            _ => format!("--- {w} <{a}> @ {}T{:02}:05:00Z", day(k), 18 + k),
        }
    };
    let source = match kind {
        "chat" => format!(
            "Source: slack\nSubject: #larch-devs: thread {v}\nFrom: {who} <{mail}>\nDate: {doc_day}\nChannel: #larch-devs\n"
        ),
        "ticket" => format!(
            "Source: ticket\nSubject: Ticket {v}: shard lag\nFrom: {login} (requester: {login})\nDate: {doc_day}\n"
        ),
        _ => format!(
            "Source: email\nSubject: RE: cutover {v}\nFrom: {who} <{mail}>\nTo: {who2} <{mail2}>\nDate: {doc_day}\n"
        ),
    };
    let mut text = format!("{source}\nThe opening description of thread {v}.\n\n");
    for k in 0..3 {
        text.push_str(&head(k));
        text.push('\n');
        let base = SENTENCES[(v + order[k]) % SENTENCES.len()].trim_end_matches('.');
        let s = format!(
            "{base} for the {} crew in wave {}.",
            TEAMS[v % TEAMS.len()],
            k + 1
        );
        text.push_str(&format!("{s}\n\n"));
        sentences.push((s, day(k)));
    }
    Thread {
        id: format!("thr-{v}"),
        kind,
        doc_day,
        text,
        sentences,
    }
}

/// The near miss: meeting notes have no message blocks, so their records keep the document's day.
fn meeting(v: usize) -> Thread {
    // a real calendar day (documents.put refuses 2030-52-70 since D23)
    let doc_day = format!(
        "{}-{:02}-{:02}",
        2030 + (v % 2),
        1 + (v + 1) % 12,
        1 + (v + 19) % 28
    );
    let s = format!("Meeting {v} agreed the saffron rollout waits for the security review.");
    let text = format!(
        "Source: meeting-summary\nSubject: Saffron weekly {v}\nDate: {doc_day}\n\nAttendees: Odile Varga\n\n{s}\n"
    );
    Thread {
        id: format!("mtg-{v}"),
        kind: "meeting",
        doc_day: doc_day.clone(),
        text,
        sentences: vec![(s, doc_day)],
    }
}

fn put(l1: &L1, t: &Thread) {
    let fid = if t.kind == "meeting" {
        "STT_SUMMARY"
    } else {
        "RAW_TRANSCRIPT"
    };
    l1.call(
        "documents.put",
        &json!({"external_key": t.id, "text": t.text, "date": t.doc_day, "fidelity": fid, "idempotency_key": format!("put-{}", t.id)}),
    )
    .unwrap();
}

/// Run `tks agent run`'s pipeline over a fresh workspace of `threads`; `postpass` as `run` sets it (without `--no-postpass`).
/// Returns every stored record of the workspace, `(doc id, quote, stated_at, record day of a since/until window)` checked by the caller.
fn run(threads: &[Thread], postpass: bool, growth: usize) -> (tempfile::TempDir, Vec<Value>, L1) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("ws");
    let tks = tks_sdk::Tks::create(
        &root,
        &tks_sdk::CreateOptions::default(),
        &tks_sdk::OpenOptions::default(),
    )
    .unwrap();
    let l1 = L1::new(Box::new(tks), "inprocess");
    let mut all: Vec<&Thread> = threads.iter().collect();
    let extra: Vec<Thread> = (0..growth).map(|g| meeting(50 + g)).collect();
    all.extend(extra.iter());
    for t in &all {
        put(&l1, t);
    }
    let sentences: Vec<String> = all
        .iter()
        .flat_map(|t| t.sentences.iter().map(|(s, _)| s.clone()))
        .collect();
    let transport = Scripted { sentences };
    let log = ProgressLog::default();
    let state_dir = dir.path().join("state");
    let mut pipe = Pipeline::new(&l1, state_dir.clone(), &Map::new(), &log);
    let mut opts = DrainOptions {
        backoff_base: 0.0,
        ..DrainOptions::default()
    };
    if postpass {
        pipe.postpass = Some((root.clone(), state_dir.join("runs").join(&opts.run_id)));
    }
    let rep = pipe.run(&mut opts, &transport, None, None, true, None).unwrap();
    assert_eq!(rep["docs"]["incomplete"], json!(0), "{rep}");
    let rows = l1.call("commitments.query", &json!({"limit": 1000})).unwrap()["commitments"]
        .as_array()
        .cloned()
        .unwrap();
    (dir, rows, l1)
}

fn row_of<'a>(rows: &'a [Value], quote: &str) -> &'a Value {
    rows.iter()
        .find(|r| r["quote"].as_str() == Some(quote))
        .unwrap_or_else(|| panic!("no record quotes {quote:?}"))
}

/// Every record of a chat, ticket or mail thread carries the day of its message (`stated_at`), whatever message it sits in; a
/// `since` / `until` window of that day finds it and the lean search row shows it as `event_date` when it differs from the document's
/// day. Near misses: meeting notes (no message blocks) keep the document's day; the old path (`postpass` off) is the defect itself.
/// Growth: 0 and 4 unrelated meeting documents.
#[test]
fn class_every_reconcile_path_dates_a_record_by_its_message() {
    let threads: Vec<Thread> = (0..6).map(thread).chain((0..2).map(meeting)).collect();
    for growth in [0, 4] {
        let (_dir, rows, l1) = run(&threads, true, growth);
        for t in &threads {
            for (s, day) in &t.sentences {
                let r = row_of(&rows, s);
                if t.kind == "meeting" {
                    assert!(
                        r["stated_at"].is_null(),
                        "{} {s}: a meeting record has no message day: {r}",
                        t.id
                    );
                } else {
                    assert_eq!(
                        r["stated_at"].as_str(),
                        Some(day.as_str()),
                        "{} ({}) {s}: {r}",
                        t.id,
                        t.kind
                    );
                }
                // one rule for every filter (WP3-1): the window of that day alone finds the record
                let w = l1
                    .call(
                        "commitments.query",
                        &json!({"since": day, "until": day, "limit": 1000}),
                    )
                    .unwrap();
                assert!(
                    w["commitments"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .any(|x| x["quote"].as_str() == Some(s.as_str())),
                    "{} {s}: not in the window {day}",
                    t.id
                );
                let q: String = s.split_whitespace().skip(1).take(3).collect::<Vec<_>>().join(" ");
                let hit = l1.call("facts.search", &json!({"text": q, "limit": 50})).unwrap();
                let lean = hit["rows"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .find(|x| x["text"].as_str() == Some(s.as_str()))
                    .cloned();
                // the search row's `date` is the record's day (the MCP lean row shows it as `event_date` beside the document's)
                if let Some(x) = lean {
                    assert_eq!(
                        x["date"].as_str(),
                        Some(day.as_str()),
                        "{} {s}: search row {x}",
                        t.id
                    );
                }
            }
        }
    }
    // the defect: without the post-passes a thread's records all carry the document's day (the test sees the class)
    let (_dir, rows, _l1) = run(&threads[..3], false, 0);
    let undated = threads[..3]
        .iter()
        .flat_map(|t| t.sentences.iter())
        .filter(|(s, _)| row_of(&rows, s)["stated_at"].is_null())
        .count();
    assert_eq!(
        undated, 9,
        "without the post-passes no record has its message day"
    );
}

/// `run` takes `--no-postpass` (the daily finish passes it: it runs the post-passes itself); without it `run` reconciles with them.
/// Near misses: the flag on another command is refused, and `--no-reconcile` alone leaves the post-passes on.
#[test]
fn class_run_runs_the_post_passes_unless_told_not_to() {
    let p = |a: &[&str]| crate::cli::parse(&a.iter().map(|s| (*s).to_string()).collect::<Vec<_>>());
    for (argv, off) in [
        (vec!["run", "--docs", "a", "b"], false),
        (vec!["run", "--no-postpass", "--docs", "a"], true),
        (vec!["run", "--docs", "a", "--no-postpass"], true),
        (vec!["run", "--no-reconcile"], false),
        (vec!["--json", "run", "--no-postpass"], true),
    ] {
        let a = p(&argv).unwrap();
        assert_eq!(a.no_postpass, off, "{argv:?}");
    }
    assert!(p(&["drain", "--no-postpass"]).is_err());
    assert!(p(&["status", "--no-postpass"]).is_err());
}
