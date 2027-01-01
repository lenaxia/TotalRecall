//! redo-prune RP-2: a supported same-revision redo. `tks agent redo --docs` reopened nothing the daily would re-run by itself before:
//! the drain state skipped a document it had marked reconciled, a reconcile skipped a document whose `input_digest` stamp matched, and
//! the new answers' rows were added beside the old ones (`apply` only inserts). After `redo`, the next run re-extracts the documents,
//! reconciles them, prunes their superseded rows (RP-1) before the fix rules, and the workspace holds exactly the rows a fresh
//! extraction with the new answers gives (with `--vanished`; without it, plus the old rows of the sentence the new answers dropped).
//! Generated worlds: chat / ticket / mail / meeting documents, the redone ones answered in new
//! words with one record dropped; near-misses: a redone document answered byte-identically (nothing pruned, nothing lost), the
//! documents not redone (untouched), a second run (nothing more). Growth: 0 / 5 / 30 unrelated documents. Invented names, 2029-2031.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::too_many_lines
)] // class tests: a test fails by panicking; generated text

use std::collections::BTreeSet;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use crate::client::L1;
use crate::drain::DrainOptions;
use crate::pipeline::Pipeline;
use crate::runlog::ProgressLog;
use crate::transports::{ModelRequest, ModelTransport, TransportError};
use serde_json::{Map, Value, json};

/// Answers the model steps: one record per sentence the chunk holds. Once `version` is 1, a sentence holding a redo marker
/// (`renamed`) is answered in other words, and one holding the drop marker is not answered at all.
struct Scripted {
    sentences: Vec<String>,
    version: Arc<AtomicUsize>,
}

const RENAMED: &str = "brasset";
const DROPPED: &str = "corvane";

impl ModelTransport for Scripted {
    fn name(&self) -> String {
        "scripted".into()
    }
    fn local(&self) -> bool {
        true
    }
    fn complete(&self, req: &mut ModelRequest) -> Result<String, TransportError> {
        let v1 = self.version.load(Ordering::SeqCst) >= 1;
        let v = match req.kind.as_str() {
            "categorize_document" => {
                json!({"category": "thread", "category_type": "meeting_notes", "expected_item_kinds": [], "key_terms": [],
                       "purpose": "Synthetic.", "reading_notes": "Short.", "suggested_chunking": [], "topics": []})
            }
            "extract_chunk" => {
                let records: Vec<Value> = self
                    .sentences
                    .iter()
                    .filter(|s| req.prompt.contains(s.as_str()))
                    .filter(|s| !(v1 && s.contains(DROPPED)))
                    .map(|s| {
                        let text = if v1 && s.contains(RENAMED) {
                            format!("Reported: {}", s.trim_end_matches('.').to_lowercase())
                        } else {
                            s.clone()
                        };
                        json!({"kind": "event", "text": text, "quote": s, "owner": null, "status": "done", "due": null})
                    })
                    .collect();
                json!({"entities": [], "facts": [], "new_terms": [], "records": records, "unresolved_mentions": []})
            }
            other => panic!("unexpected model step {other}"),
        };
        Ok(tks_core::pyjson::dumps(&v))
    }
}

struct Doc {
    key: String,
    day: String,
    fidelity: &'static str,
    text: String,
    sentences: Vec<String>,
}

/// Document `i` of layout `form` (0 chat, 1 ticket, 2 mail, 3 meeting); `redo` documents carry the markers in their sentences:
/// the first is answered in other words after the redo, the second is dropped, the third stays as it was (`same` makes every
/// sentence stay, the byte-identical near-miss).
fn doc(i: usize, form: usize, redo: bool, same: bool) -> Doc {
    let year = 2029 + (i % 3);
    let day = format!("{year}-0{}-{:02}", 1 + (i % 8), 3 + (i % 20));
    let (a, b) = if redo && !same {
        (format!("the {RENAMED} feed"), format!("the {DROPPED} report"))
    } else {
        ("the halvard feed".to_string(), "the orsolin report".to_string())
    };
    let sentences = vec![
        format!("Team {i} switched {a} to the new parser."),
        format!("Team {i} archived {b} for the quarter."),
        format!("Team {i} closed the tessaly incident review."),
    ];
    let body = match form {
        0 => format!(
            "Source: slack\nSubject: #tessaly-{i}: thread\nDate: {day}\nChannel: #tessaly-{i}\n\n--- Varga, Odile <odile@example.net> @ {day}T09:15:00-08:00\n{}\n\n--- Pell, Ansa <ansa@example.net> @ {day}T10:15:00-08:00\n{}\n{}\n",
            sentences[0], sentences[1], sentences[2]
        ),
        1 => format!(
            "Source: ticket\nSubject: Ticket {i}: parser lag\nFrom: ovarga (requester: ovarga)\nDate: {day}\n\n--- ovarga @ {day}T16:40:12Z (correspondence)\n{}\n{}\n\n--- ansap @ {day}T17:40:12Z (correspondence)\n{}\n",
            sentences[0], sentences[1], sentences[2]
        ),
        2 => format!(
            "Source: email\nSubject: RE: parser {i}\nFrom: Varga, Odile <odile@example.net>\nTo: Pell, Ansa <ansa@example.net>\nDate: {day}\n\n{}\n{}\n{}\n",
            sentences[0], sentences[1], sentences[2]
        ),
        _ => format!(
            "Source: meeting-summary\nSubject: Tessaly weekly {i}\nDate: {day}\n\nAttendees: Odile Varga\n\n{}\n{}\n{}\n",
            sentences[0], sentences[1], sentences[2]
        ),
    };
    Doc {
        key: format!("rp-{i}"),
        day,
        fidelity: if form == 3 {
            "STT_SUMMARY"
        } else {
            "RAW_TRANSCRIPT"
        },
        text: body,
        sentences,
    }
}

struct World {
    _dir: tempfile::TempDir,
    root: std::path::PathBuf,
    state_dir: std::path::PathBuf,
    l1: L1,
    transport: Scripted,
    runs: usize,
    /// document id -> external key
    ids: std::collections::BTreeMap<String, String>,
}

fn world(docs: &[Doc], version: usize) -> World {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("ws");
    let tks = tks_sdk::Tks::create(
        &root,
        &tks_sdk::CreateOptions::default(),
        &tks_sdk::OpenOptions::default(),
    )
    .unwrap();
    let l1 = L1::new(Box::new(tks), "inprocess");
    let mut ids = std::collections::BTreeMap::new();
    for d in docs {
        let r = l1
            .call(
                "documents.put",
                &json!({"external_key": d.key, "text": d.text, "date": d.day, "fidelity": d.fidelity,
                    "idempotency_key": format!("put-{}", d.key)}),
            )
            .unwrap();
        let id = r["doc_id"]
            .as_str()
            .or_else(|| r["document"]["doc_id"].as_str())
            .unwrap()
            .to_string();
        ids.insert(id, d.key.clone());
    }
    let transport = Scripted {
        sentences: docs.iter().flat_map(|d| d.sentences.clone()).collect(),
        version: Arc::new(AtomicUsize::new(version)),
    };
    let state_dir = dir.path().join("state");
    World {
        _dir: dir,
        root,
        state_dir,
        l1,
        transport,
        runs: 0,
        ids,
    }
}

impl World {
    fn run(&mut self) -> Value {
        self.runs += 1;
        let log = ProgressLog::default();
        let mut pipe = Pipeline::new(&self.l1, self.state_dir.clone(), &Map::new(), &log);
        let mut opts = DrainOptions {
            backoff_base: 0.0,
            run_id: format!("run-{}", self.runs),
            ..DrainOptions::default()
        };
        pipe.postpass = Some((self.root.clone(), self.state_dir.join("runs").join(&opts.run_id)));
        let rep = pipe
            .run(&mut opts, &self.transport, None, None, true, None)
            .unwrap();
        assert_eq!(rep["docs"]["incomplete"], json!(0), "{rep}");
        rep
    }

    /// (document key, kind, text, quote, flags) of every stored row.
    fn rows(&self) -> BTreeSet<(String, String, String, String, String)> {
        let ws = tks_workspace::Workspace::open(&self.root, true, None).unwrap();
        let st = ws.open_store_raw(true).unwrap();
        let keys = self.keys();
        tks_store::Store::query(
            &st,
            "SELECT source_doc, kind, text, quote, flags FROM commitments ORDER BY rec_id",
            &[],
        )
        .unwrap()
        .into_iter()
        .map(|r| {
            let s = |k: &str| r.get(k).and_then(Value::as_str).unwrap_or("").to_string();
            (
                keys.get(&s("source_doc")).cloned().unwrap_or_default(),
                s("kind"),
                s("text"),
                s("quote"),
                s("flags"),
            )
        })
        .collect()
    }

    fn keys(&self) -> std::collections::BTreeMap<String, String> {
        self.ids.clone()
    }

    fn ids_of(&self, keys: &[String]) -> Vec<String> {
        self.keys()
            .into_iter()
            .filter(|(_, k)| keys.contains(k))
            .map(|(id, _)| id)
            .collect()
    }
}

/// The redone documents end with exactly the rows a fresh extraction with the new answers gives; every other row stays as it was.
#[test]
fn class_redo_same_revision_reextracts_and_prunes() {
    for (variant, (forms, same)) in [
        (vec![0usize, 1], false),
        (vec![2, 3], false),
        (vec![0, 3], false),
        (vec![1, 2], false),
        (vec![3, 0], true),
        (vec![1, 1], true),
    ]
    .into_iter()
    .enumerate()
    {
        for growth in [0usize, 5, 30] {
            let vanished = variant % 2 == 0;
            let mut docs: Vec<Doc> = forms
                .iter()
                .enumerate()
                .map(|(i, f)| doc(i, *f, true, same))
                .collect();
            docs.extend((0..growth).map(|g| doc(10 + g, g % 4, false, false)));
            let redo_keys: Vec<String> = docs.iter().take(forms.len()).map(|d| d.key.clone()).collect();
            let mut w = world(&docs, 0);
            w.run();
            let before = w.rows();
            let others = |rows: &BTreeSet<(String, String, String, String, String)>| {
                rows.iter()
                    .filter(|r| !redo_keys.contains(&r.0))
                    .cloned()
                    .collect::<BTreeSet<_>>()
            };
            // a run without a redo changes nothing
            w.run();
            assert_eq!(w.rows(), before, "variant {variant}: a plain second run");
            let ids = w.ids_of(&redo_keys);
            assert_eq!(ids.len(), redo_keys.len());
            let r = crate::redo::redo(&w.root, &w.state_dir, &ids, "pass2", vanished).unwrap();
            assert!(r["reopened"].as_u64().unwrap() >= ids.len() as u64, "{r}");
            assert_eq!(r["failed"], 0, "{r}");
            assert_eq!(r["pending"], ids.len());
            // a daily run starts with them among its documents
            let mut pd = crate::redo::pending_docs(&w.root);
            pd.sort();
            let mut want = ids.clone();
            want.sort();
            assert_eq!(pd, want);
            w.transport.version.store(1, Ordering::SeqCst);
            let rep = w.run();
            let after = w.rows();
            assert_eq!(
                others(&after),
                others(&before),
                "variant {variant} growth {growth}: other documents untouched"
            );
            // the fresh extraction with the new answers
            let mut f = world(&docs, 0);
            f.transport.version.store(1, Ordering::SeqCst);
            f.run();
            let mut fresh = f.rows();
            if !vanished {
                // without --vanished the rows of the dropped sentence stay, as they were before the redo
                let kept: BTreeSet<_> = after
                    .iter()
                    .filter(|r| redo_keys.contains(&r.0) && r.3.contains(DROPPED))
                    .cloned()
                    .collect();
                assert_eq!(kept.len(), if same { 0 } else { ids.len() }, "{kept:?}");
                for k in &kept {
                    assert!(
                        before
                            .iter()
                            .any(|b| (&b.0, &b.1, &b.2, &b.3) == (&k.0, &k.1, &k.2, &k.3)),
                        "{k:?}"
                    );
                }
                fresh.extend(kept);
            }
            assert_eq!(
                after, fresh,
                "variant {variant} growth {growth}: {}",
                rep["reconcile"]["postpass"]
            );
            let pr = &rep["reconcile"]["postpass"]["prune"];
            let per = if vanished { 2 } else { 1 };
            assert_eq!(pr["removed"], if same { 0 } else { per * ids.len() }, "{pr}");
            assert_eq!(
                pr["vanished_kept"],
                if same || vanished { 0 } else { ids.len() },
                "{pr}"
            );
            if same {
                assert_eq!(after, before, "byte-identical answers: nothing lost");
            }
            // the list is empty again and a third run changes nothing
            let ws = tks_workspace::Workspace::open(&w.root, true, None).unwrap();
            let pend = std::fs::read_to_string(crate::redo::pending_path(&ws)).unwrap();
            assert!(pend.contains("\"docs\": {}"), "{pend}");
            assert_eq!(crate::redo::pending_docs(&w.root), Vec::<String>::new());
            let rep3 = w.run();
            assert!(rep3["reconcile"]["postpass"].get("prune").is_none());
            assert_eq!(w.rows(), after);
            // the undo file of the prune restores the superseded rows
            if !same {
                let ws = tks_workspace::Workspace::open(&w.root, false, None).unwrap();
                let st = ws.open_store_raw(false).unwrap();
                let undo: Value = serde_json::from_str(
                    &std::fs::read_to_string(pr["undo_file"].as_str().unwrap()).unwrap(),
                )
                .unwrap();
                let back = tks_commitment_fix::prune::restore(&st, &ws, &undo).unwrap();
                assert_eq!(back["restored"], per * ids.len());
            }
        }
    }
}

/// `redo` refuses an unknown document and a document without multi-pass state, and changes nothing then.
#[test]
fn class_redo_refuses_unknown_documents() {
    let docs: Vec<Doc> = (0..3).map(|i| doc(i, i % 4, true, false)).collect();
    let mut w = world(&docs, 0);
    w.run();
    let before = w.rows();
    for bad in ["rp-not-a-doc", "../etc", ""] {
        let e = crate::redo::redo(&w.root, &w.state_dir, &[bad.to_string()], "pass2", false).unwrap_err();
        assert!(e.contains("unknown document"), "{e}");
    }
    let ids = w.ids_of(&["rp-0".to_string()]);
    let e = crate::redo::redo(&w.root, &w.state_dir, &ids, "pass9", false).unwrap_err();
    assert!(e.contains("--stage"), "{e}");
    let ws = tks_workspace::Workspace::open(&w.root, true, None).unwrap();
    assert!(!crate::redo::pending_path(&ws).exists());
    assert_eq!(w.rows(), before);
}

/// `class_redo_failed_step_leaves_document_not_pending` (debt7-fix RP-2a): a document a step of which fails to reopen is not redone:
/// its `input_digest` stamps, its drain-state entry and the pending list stay as they were, the answer names it in `not_pending`, and
/// a following run neither reconciles nor prunes it; the other documents of the same call are redone. Two redone documents of mail /
/// ticket / chat / meeting x the failing one first or second x 0 / 5 unrelated documents. Near misses: a call where every step reopens
/// lists nothing in `not_pending`; a document without multi-pass state (`chunks.json` gone) is refused and nothing is written.
#[test]
fn class_redo_failed_step_leaves_document_not_pending() {
    for (variant, forms) in [vec![0usize, 1], vec![2, 3], vec![1, 2], vec![3, 0]]
        .into_iter()
        .enumerate()
    {
        for bad_at in [0usize, 1] {
            for growth in [0usize, 5] {
                let ctx = format!("variant {variant} bad {bad_at} growth {growth}");
                let mut docs: Vec<Doc> = forms
                    .iter()
                    .enumerate()
                    .map(|(i, f)| doc(i, *f, true, false))
                    .collect();
                docs.extend((0..growth).map(|g| doc(10 + g, g % 4, false, false)));
                let keys: Vec<String> = docs.iter().take(forms.len()).map(|d| d.key.clone()).collect();
                let mut w = world(&docs, 0);
                w.run();
                let before = w.rows();
                let ids: Vec<String> = keys
                    .iter()
                    .flat_map(|k| w.ids_of(std::slice::from_ref(k)))
                    .collect();
                let (bad, good) = (ids[bad_at].clone(), ids[1 - bad_at].clone());
                let ws = tks_workspace::Workspace::open(&w.root, false, None).unwrap();
                let dir = ws.passes_base().join("passes").join(&bad);
                // the step's history directory cannot be made: the step fails to reopen
                std::fs::write(dir.join("redo"), "not a directory").unwrap();
                let rec_before = std::fs::read_to_string(dir.join("reconciled.json")).unwrap();
                let state_before: Value =
                    serde_json::from_str(&std::fs::read_to_string(w.state_dir.join("state.json")).unwrap())
                        .unwrap();
                let r = crate::redo::redo(&w.root, &w.state_dir, &ids, "pass2", false).unwrap();
                assert!(r["failed"].as_u64().unwrap() >= 1, "{ctx}: {r}");
                assert_eq!(r["not_pending"], json!([bad]), "{ctx}: {r}");
                assert_eq!(r["docs"][&good]["failed"], json!([]), "{ctx}: {r}");
                assert_eq!(r["pending"], 1, "{ctx}: {r}");
                assert_eq!(crate::redo::pending_docs(&w.root), vec![good.clone()], "{ctx}");
                assert_eq!(
                    std::fs::read_to_string(dir.join("reconciled.json")).unwrap(),
                    rec_before,
                    "{ctx}: stamps kept"
                );
                let state: Value =
                    serde_json::from_str(&std::fs::read_to_string(w.state_dir.join("state.json")).unwrap())
                        .unwrap();
                assert_eq!(
                    state["documents"][&bad], state_before["documents"][&bad],
                    "{ctx}: drain entry kept"
                );
                assert_eq!(
                    state["documents"][&good],
                    json!({"redo": state["documents"][&good]["redo"]}),
                    "{ctx}"
                );
                assert!(
                    crate::redo::line(&r).contains("not redone (a step failed to reopen"),
                    "{ctx}"
                );
                // the next run redoes the good document only; the bad one keeps its rows
                w.transport.version.store(1, Ordering::SeqCst);
                w.run();
                let bad_key = w.keys()[&bad].clone();
                let rows = |x: &BTreeSet<(String, String, String, String, String)>| {
                    x.iter()
                        .filter(|r| r.0 == bad_key)
                        .cloned()
                        .collect::<BTreeSet<_>>()
                };
                assert_eq!(
                    rows(&w.rows()),
                    rows(&before),
                    "{ctx}: the failed document's rows"
                );
            }
        }
    }
    // near miss: every step reopens, nothing is left out
    let docs: Vec<Doc> = (0..2).map(|i| doc(i, i + 1, true, false)).collect();
    let mut w = world(&docs, 0);
    w.run();
    let ids = w.ids_of(&docs.iter().map(|d| d.key.clone()).collect::<Vec<_>>());
    let r = crate::redo::redo(&w.root, &w.state_dir, &ids, "pass2", false).unwrap();
    assert_eq!(r["not_pending"], json!([]), "{r}");
    assert!(!crate::redo::line(&r).contains("not redone"));
    // near miss: a document without multi-pass state is refused before anything is written
    let docs: Vec<Doc> = (0..2).map(|i| doc(i, i, true, false)).collect();
    let mut w = world(&docs, 0);
    w.run();
    let ids = w.ids_of(&docs.iter().map(|d| d.key.clone()).collect::<Vec<_>>());
    let ws = tks_workspace::Workspace::open(&w.root, false, None).unwrap();
    std::fs::remove_file(ws.passes_base().join("passes").join(&ids[1]).join("chunks.json")).unwrap();
    let state_before = std::fs::read_to_string(w.state_dir.join("state.json")).unwrap();
    let e = crate::redo::redo(&w.root, &w.state_dir, &ids, "pass2", false).unwrap_err();
    assert!(e.contains("has no multi-pass state"), "{e}");
    assert!(!crate::redo::pending_path(&ws).exists());
    assert_eq!(
        std::fs::read_to_string(w.state_dir.join("state.json")).unwrap(),
        state_before
    );
}

/// The per-document status the daily's `pending` reads (`tks agent status` = `Pipeline::status`), by document id.
fn status_of(w: &World) -> std::collections::BTreeMap<String, Value> {
    let log = ProgressLog::default();
    let pipe = Pipeline::new(&w.l1, w.state_dir.clone(), &Map::new(), &log);
    pipe.status().unwrap()["documents"]
        .as_array()
        .unwrap()
        .iter()
        .map(|d| (d["doc_id"].as_str().unwrap().to_string(), d.clone()))
        .collect()
}

/// The daily's `left` of a document (`pending_summary`: pending + leased work items).
fn left_of(row: &Value) -> i64 {
    row["pending"].as_i64().unwrap_or(0) + row["leased"].as_i64().unwrap_or(0)
}

/// A `tks agent run` without a `[transport]` (the daily finish's reconcile `run --docs`): its exit (`0` ok, `3` partial) and report.
fn run_without_transport(w: &mut World, docs: Option<&[String]>) -> (i32, Value) {
    w.runs += 1;
    let log = ProgressLog::default();
    let pipe = Pipeline::new(&w.l1, w.state_dir.clone(), &Map::new(), &log);
    let mut opts = DrainOptions {
        backoff_base: 0.0,
        run_id: format!("run-{}", w.runs),
        ..DrainOptions::default()
    };
    let rep = pipe
        .run(&mut opts, &crate::transports::NoTransport, docs, None, true, None)
        .unwrap();
    (if rep["outcome"] == "ok" { 0 } else { 3 }, rep)
}

/// D56, class `class_redone_document_is_offered_to_the_next_daily`: a document reopened by `tks agent redo` (its `pass2` chunks
/// reopened, its stamps removed) has pending work items, so the daily's `pending` lists it in `to_answer` with `left` > 0 and its
/// extractors are offered the reopened chunks; once they answer, nothing is offered again. Before D56 the items stayed `submitted`:
/// `stage reviewed, left 0`, never offered. When a finish drain without a transport has already released the reopened steps to
/// `needs_attention`, a second `redo` of the same documents puts them back. Worlds: chat / ticket / mail / meeting documents,
/// 1 or 2 of them redone, x 0 / 5 unrelated documents (corpus growth). Near misses: before the redo nothing is offered, a document not
/// redone is never offered, a second daily after the extraction offers nothing.
#[test]
fn class_redone_document_is_offered_to_the_next_daily() {
    for (variant, (forms, nredo, drained)) in [
        (vec![0usize, 1], 1usize, false),
        (vec![1, 2], 2, false),
        (vec![2, 3], 1, true),
        (vec![3, 0], 2, true),
        (vec![1, 3], 2, false),
        (vec![0, 2], 1, true),
    ]
    .into_iter()
    .enumerate()
    {
        for growth in [0usize, 5] {
            let ctx = format!("variant {variant} growth {growth}");
            let mut docs: Vec<Doc> = forms
                .iter()
                .enumerate()
                .map(|(i, f)| doc(i, *f, true, false))
                .collect();
            docs.extend((0..growth).map(|g| doc(10 + g, g % 4, false, false)));
            let keys: Vec<String> = docs.iter().take(nredo).map(|d| d.key.clone()).collect();
            let mut w = world(&docs, 0);
            w.run();
            for (d, row) in status_of(&w) {
                assert_eq!(
                    (left_of(&row), row["needs_attention"].as_i64()),
                    (0, Some(0)),
                    "{ctx}: {d} before the redo"
                );
            }
            let mut ids = w.ids_of(&keys);
            ids.sort();
            let r = crate::redo::redo(&w.root, &w.state_dir, &ids, "pass2", false).unwrap();
            assert_eq!(r["failed"], 0, "{ctx}: {r}");
            let issues = tks_schema::validate_file("cli/agent_redo.schema.json", &r);
            assert!(
                issues.is_empty(),
                "{ctx}: the redo answer matches its schema: {issues:?}"
            );
            if drained {
                // a finish drain without a transport ran first: it released the reopened steps as `cannot_do`
                let (code, rep) = run_without_transport(&mut w, None);
                assert_eq!(code, 3, "{ctx}: {rep}");
                let st = status_of(&w);
                for d in &ids {
                    assert!(
                        st[d]["needs_attention"].as_i64().unwrap() >= 1,
                        "{ctx}: {d} {}",
                        st[d]
                    );
                }
                let r2 = crate::redo::redo(&w.root, &w.state_dir, &ids, "pass2", false).unwrap();
                assert_eq!(r2["failed"], 0, "{ctx}: {r2}");
                let issues = tks_schema::validate_file("cli/agent_redo.schema.json", &r2);
                assert!(
                    issues.is_empty(),
                    "{ctx}: the second redo answer matches its schema: {issues:?}"
                );
                assert!(
                    r2["requeued"].as_u64().unwrap_or(0) >= ids.len() as u64,
                    "{ctx}: {r2}"
                );
            }
            let st = status_of(&w);
            let mut to_answer: Vec<String> = st
                .iter()
                .filter(|(_, row)| left_of(row) != 0)
                .map(|(d, _)| d.clone())
                .collect();
            to_answer.sort();
            assert_eq!(to_answer, ids, "{ctx}: the daily's to_answer after the redo");
            for d in &ids {
                assert_eq!(st[d]["needs_attention"], 0, "{ctx}: {d} {}", st[d]);
            }
            assert!(
                r["requeued"].as_u64().unwrap_or(0) >= ids.len() as u64,
                "{ctx}: {r}"
            );
            // the extractors answer the reopened chunks; the next daily offers nothing
            w.transport.version.store(1, Ordering::SeqCst);
            w.run();
            for (d, row) in status_of(&w) {
                assert_eq!(
                    (left_of(&row), row["needs_attention"].as_i64()),
                    (0, Some(0)),
                    "{ctx}: {d} after the extraction"
                );
            }
        }
    }
}

/// D55, class `class_finish_applies_fixes_when_only_unanswerable_items_remain`: `tks daily finish`'s reconcile `run --docs` exits 3
/// when its drain, without a transport, is left with model steps it cannot do (released `cannot_do`, or already waiting for a person).
/// Every other document of the run was reconciled, so the post-pass (prune, commitment fix rules, anchors) runs for them, the documents
/// with the open steps are left out and named in the digest's failure line. Worlds: chat / ticket / mail / meeting documents, 1 or 2
/// of them with a step the drain cannot do, x 0 / 5 unrelated documents (corpus growth: they are fixed too). Near misses (a real
/// reconcile failure still skips the post-pass and reports it): a budget / stop / crash / client stop, a release for another reason, a
/// client error, an incomplete reconcile, no reconcile, a withheld document, no report, an exit 3 that no open step explains, exit 2;
/// and exit 0 runs it for every complete document with no failure line.
#[test]
fn class_finish_applies_fixes_when_only_unanswerable_items_remain() {
    use crate::daily::postpass_rule;
    for (variant, (forms, nstuck)) in [
        (vec![0usize, 1], 1usize),
        (vec![1, 2], 2),
        (vec![2, 3], 1),
        (vec![3, 0], 2),
        (vec![1, 3], 1),
        (vec![0, 2], 2),
    ]
    .into_iter()
    .enumerate()
    {
        for growth in [0usize, 5] {
            let ctx = format!("variant {variant} growth {growth}");
            let mut docs: Vec<Doc> = forms
                .iter()
                .enumerate()
                .map(|(i, f)| doc(i, *f, true, false))
                .collect();
            docs.extend((0..growth).map(|g| doc(10 + g, g % 4, false, false)));
            let keys: Vec<String> = docs.iter().take(nstuck).map(|d| d.key.clone()).collect();
            let mut w = world(&docs, 0);
            w.run();
            let mut stuck = w.ids_of(&keys);
            stuck.sort();
            crate::redo::redo(&w.root, &w.state_dir, &stuck, "pass2", false).unwrap();
            // the steps wait for a person: a drain without a transport released them
            run_without_transport(&mut w, None);
            // the finish: its complete documents (`left` 0), its reconcile run, the status read after it
            let st = status_of(&w);
            let complete: Vec<String> = st
                .iter()
                .filter(|(_, r)| left_of(r) == 0)
                .map(|(d, _)| d.clone())
                .collect();
            assert_eq!(complete.len(), docs.len(), "{ctx}");
            let (code, rep) = run_without_transport(&mut w, Some(&complete));
            assert_eq!(code, 3, "{ctx}: {rep}");
            let st = status_of(&w);
            let rows: Vec<Value> = complete.iter().map(|d| st[d].clone()).collect();
            let rule = postpass_rule(code, Some(&rep), Some(&rows), &complete);
            let want: Vec<String> = complete.iter().filter(|d| !stuck.contains(d)).cloned().collect();
            assert_eq!(rule.docs, want, "{ctx}: {rep}");
            assert_eq!(rule.left_out, stuck, "{ctx}");
            let f = rule.failure.clone().unwrap();
            assert!(
                f.starts_with(&format!("run --docs exit 3: {} doc(s)", stuck.len())),
                "{ctx}: {f}"
            );
            for d in &stuck {
                assert!(f.contains(d.as_str()), "{ctx}: {f}");
            }
            assert!(f.contains(&format!("the other {}", want.len())), "{ctx}: {f}");
            // the fix rules apply to the reconciled documents
            let run_dir = w.state_dir.join("runs").join("finish");
            let fx = crate::postpass::fixes(&w.root, &rule.docs, &run_dir);
            assert!(
                fx.get("error").is_none() && fx.get("corrections").is_some(),
                "{ctx}: {fx}"
            );
            // near misses: a real reconcile failure skips the post-pass and says so
            let mutate = |f: &dyn Fn(&mut Value)| {
                let mut r = rep.clone();
                f(&mut r);
                postpass_rule(3, Some(&r), Some(&rows), &complete)
            };
            let mut near: Vec<(String, crate::daily::PostpassRule)> = Vec::new();
            for stop in [
                "max_steps",
                "max_chars",
                "max_tokens",
                "max_wall",
                "stop_requested",
                "worker_error",
                "client_error",
            ] {
                near.push((
                    stop.into(),
                    mutate(&|r| r["drain"]["stopped_because"] = json!(stop)),
                ));
            }
            near.push((
                "released error".into(),
                mutate(&|r| r["drain"]["counts"]["released"]["error"] = json!(1)),
            ));
            near.push((
                "released too_large".into(),
                mutate(&|r| r["drain"]["counts"]["released"] = json!({"too_large": 1})),
            ));
            near.push((
                "client error".into(),
                mutate(&|r| r["drain"]["counts"]["client_errors"] = json!({"INTERNAL": 1})),
            ));
            near.push((
                "worker crash".into(),
                mutate(&|r| r["drain"]["counts"]["worker_crashes"] = json!({"panic": 1})),
            ));
            near.push((
                "reconcile incomplete".into(),
                mutate(&|r| r["reconcile"]["complete"] = json!(false)),
            ));
            near.push(("no reconcile".into(), mutate(&|r| r["reconcile"] = Value::Null)));
            near.push((
                "withheld".into(),
                mutate(&|r| r["docs"]["withheld_hr"] = json!(1)),
            ));
            near.push(("no report".into(), postpass_rule(3, None, Some(&rows), &complete)));
            let quiet: Vec<Value> = complete
                .iter()
                .map(|d| json!({"doc_id": d, "pending": 0, "leased": 0, "needs_attention": 0}))
                .collect();
            near.push((
                "nothing open".into(),
                postpass_rule(3, Some(&rep), Some(&quiet), &complete),
            ));
            near.push(("no status".into(), postpass_rule(3, Some(&rep), None, &complete)));
            for (what, r) in &near {
                assert!(r.docs.is_empty() && r.left_out.is_empty(), "{ctx}: {what}: {r:?}");
                let f = r.failure.as_deref().unwrap_or("");
                assert!(
                    f.starts_with("run --docs exit 3") && f.contains("the post-pass did not run"),
                    "{ctx}: {what}: {f}"
                );
            }
            let two = postpass_rule(2, Some(&rep), Some(&rows), &complete);
            assert!(
                two.docs.is_empty() && two.failure.is_none(),
                "{ctx}: exit 2 keeps finish's own line"
            );
            let zero = postpass_rule(0, Some(&rep), Some(&rows), &complete);
            assert_eq!(
                (zero.docs.clone(), zero.failure.clone()),
                (complete.clone(), None),
                "{ctx}: exit 0"
            );
        }
    }
}

/// The digest of a finish in a fresh run directory: no source, no asks, the given `pend` rows, failures and \"Needs you\" note.
fn digest_of(pend: &Value, failures: &[String], note: Option<&str>) -> (Vec<String>, Value) {
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path().join("runs").join("20300402T150000Z");
    std::fs::create_dir_all(&d).unwrap();
    let mut run = crate::daily::Run::open(&d);
    run.state = json!({"run_id": "20300402T150000Z", "status": "open", "started": "2030-04-02T15:00:00Z", "config": "cfg.toml",
                       "items": {}, "docs": [], "sources": {}, "windows": {}});
    let inp = crate::digest::Inputs {
        person: "reader".into(),
        today: "2030-04-02".into(),
        ..Default::default()
    };
    let g = crate::daily::build_digest(&run, &inp, &[], &json!({"questions": 0}), pend, failures, note);
    let lines = g["lines"]
        .as_array()
        .unwrap()
        .iter()
        .map(|l| l.as_str().unwrap().to_string())
        .collect();
    (lines, g)
}

/// D57, class `class_digest_does_not_count_a_wait_for_a_person_twice`: when every document the D55 rule leaves out of the finish's
/// post-pass is one the same digest's \"Needs you\" line counts (it waits for a person, who is told there), the D55 line is not a
/// failure: it is not printed, not counted in \"N failure(s)\", and the \"Needs you\" line says that the post-pass ran for the other
/// documents and the next run continues them. Before D57 that digest said \"1 failure(s)\" and named the same documents twice.
/// Worlds: chat / ticket / mail / meeting documents, 1 or 2 of them waiting for a person, with or without another failure beside it,
/// x 0 / 5 unrelated documents (corpus growth). Near misses (the D55 line stays and counts): one left-out document the \"Needs you\"
/// line does not count, no \"Needs you\" line at all; and nothing folds for a real reconcile failure or an exit 0.
#[test]
fn class_digest_does_not_count_a_wait_for_a_person_twice() {
    use crate::daily::{fold_into_attention, postpass_rule};
    for (variant, (forms, nstuck, other)) in [
        (vec![0usize, 1], 1usize, false),
        (vec![1, 2], 2, false),
        (vec![2, 3], 1, true),
        (vec![3, 0], 2, false),
        (vec![1, 3], 1, false),
        (vec![0, 2], 2, true),
    ]
    .into_iter()
    .enumerate()
    {
        for growth in [0usize, 5] {
            let ctx = format!("variant {variant} growth {growth}");
            let mut docs: Vec<Doc> = forms
                .iter()
                .enumerate()
                .map(|(i, f)| doc(i, *f, true, false))
                .collect();
            docs.extend((0..growth).map(|g| doc(10 + g, g % 4, false, false)));
            let keys: Vec<String> = docs.iter().take(nstuck).map(|d| d.key.clone()).collect();
            let mut w = world(&docs, 0);
            w.run();
            let mut stuck = w.ids_of(&keys);
            stuck.sort();
            crate::redo::redo(&w.root, &w.state_dir, &stuck, "pass2", false).unwrap();
            // the steps wait for a person: a drain without a transport released them
            run_without_transport(&mut w, None);
            // the finish: `pending_summary` before the reconcile (what "Needs you" counts), the reconcile, the status after it
            let st = status_of(&w);
            let pend = json!({"documents": st.iter().map(|(d, r)| json!({"doc_id": d, "needs_attention": r["needs_attention"],
                                                                          "left": left_of(r)})).collect::<Vec<_>>()});
            let complete: Vec<String> = st
                .iter()
                .filter(|(_, r)| left_of(r) == 0)
                .map(|(d, _)| d.clone())
                .collect();
            let (code, rep) = run_without_transport(&mut w, Some(&complete));
            assert_eq!(code, 3, "{ctx}: {rep}");
            let after = status_of(&w);
            let rows: Vec<Value> = complete.iter().map(|d| after[d].clone()).collect();
            let rule = postpass_rule(code, Some(&rep), Some(&rows), &complete);
            assert_eq!(rule.left_out, stuck, "{ctx}");
            let base: Vec<String> = if other {
                vec!["source tickets: adapter down".to_string()]
            } else {
                Vec::new()
            };
            // every left-out document is in "Needs you": no D55 line, not counted, the note on the "Needs you" line
            let (failure, note) = fold_into_attention(&rule, &pend);
            let mut fails = base.clone();
            fails.extend(failure.clone());
            let (lines, g) = digest_of(&pend, &fails, note.as_deref());
            let head = &lines[0];
            if other {
                assert!(head.ends_with(" 1 failure(s)."), "{ctx}: {head}");
            } else {
                assert!(head.ends_with(" No failures."), "{ctx}: {head}");
            }
            assert_eq!(failure, None, "{ctx}: {rule:?}");
            assert!(
                !g.to_string().contains("the drain cannot do"),
                "{ctx}: printed twice: {lines:#?}"
            );
            let needs = lines
                .iter()
                .find(|l| l.starts_with("Needs you: "))
                .unwrap_or_else(|| panic!("{ctx}: {lines:#?}"));
            assert!(
                needs.starts_with(&format!("Needs you: {} doc(s) need attention (", stuck.len())),
                "{ctx}: {needs}"
            );
            for d in &stuck {
                assert!(needs.contains(d.as_str()), "{ctx}: {needs}");
            }
            assert!(
                needs.ends_with(&format!(
                    "; the post-pass ran for the other {}, the next run continues them",
                    rule.docs.len()
                )),
                "{ctx}: {needs}"
            );
            // near misses: a left-out document "Needs you" does not count keeps the D55 line, and it counts
            let mut partial = pend.clone();
            for r in partial["documents"].as_array_mut().unwrap() {
                if r["doc_id"] == json!(stuck[0]) {
                    r["needs_attention"] = json!(0);
                }
            }
            let none = json!({"documents": []});
            for (what, p) in [
                ("one left-out document not in Needs you", &partial),
                ("no Needs you", &none),
            ] {
                let (failure, note) = fold_into_attention(&rule, p);
                assert_eq!(failure, rule.failure, "{ctx}: {what}");
                assert_eq!(note, None, "{ctx}: {what}");
                let mut fails = base.clone();
                fails.extend(failure);
                let (lines, _) = digest_of(p, &fails, note.as_deref());
                let want = if other { 2 } else { 1 };
                assert!(
                    lines[0].ends_with(&format!(" {want} failure(s).")),
                    "{ctx}: {what}: {}",
                    lines[0]
                );
                assert!(
                    lines
                        .iter()
                        .any(|l| l.starts_with("Failures: ") && l.contains("the drain cannot do")),
                    "{ctx}: {what}: {lines:#?}"
                );
                assert!(
                    lines.iter().all(
                        |l| !l.contains("the post-pass ran for the other") || l.starts_with("Failures: ")
                    ),
                    "{ctx}: {what}: {lines:#?}"
                );
            }
            // a real reconcile failure and an exit 0 fold nothing
            let mut stop = rep.clone();
            stop["drain"]["stopped_because"] = json!("max_steps");
            let real = postpass_rule(3, Some(&stop), Some(&rows), &complete);
            assert_eq!(
                fold_into_attention(&real, &pend),
                (real.failure.clone(), None),
                "{ctx}"
            );
            assert!(real.failure.is_some(), "{ctx}");
            let zero = postpass_rule(0, Some(&rep), Some(&rows), &complete);
            assert_eq!(fold_into_attention(&zero, &pend), (None, None), "{ctx}");
        }
    }
}
