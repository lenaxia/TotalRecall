//! D08 (WP07), class `class_two_workers_submit_one_step_one_answer`: two or three worker PROCESSES answer the same step of one
//! document. Worker A holds the step's lease and submits; it stops inside its submission (after the lease check, or after its answer
//! validated and before the files are written) while B (and C) run with a clock past A's lease: they settle A's lease as lapsed, lease
//! the step and submit it. Then A goes on. Whatever the order, the step ends with exactly ONE accepted response, and it is the answer
//! the passes state holds; no work item ever has two accepted responses. Near-misses: B's clock is A's (A's lease is live, B gets
//! nothing), and B works on another document (it must still be accepted, only later).
//!
//! The children are this test binary run again with `TKS_WP07_CHILD` set ([`wp07_child`]); the barrier is a pair of files the
//! child's step hook ([`crate::util::set_step_hook`]) writes and waits for.

use crate::config::PassConfig;
use crate::session::Session;
use crate::tasks::Tasks;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tks_store::{OpenMode, SqliteStore, Store, row_i64, row_str};
use tks_workspace::{SettableClock, Workspace, parse_iso};

const T0: &str = "2030-03-04T09:00:00Z";

pub(crate) fn cfg() -> PassConfig {
    PassConfig {
        chunk_target: 300,
        chunk_hard_max: 600,
        min_chunk: 80,
        table_row_group: 3,
        relations: 0,
        review: 1, // the review step (pass 3) is one of the variants
        ..PassConfig::default()
    }
}

/// An invented document of `kind` with two sections (two chunks), each with commitments (`X will ...`).
pub(crate) fn doc_text(kind: &str, n: usize) -> String {
    let who = ["Orla", "Teodor", "Yusra", "Bram", "Ines", "Kofi"];
    let a = who[n % who.len()];
    let b = who[(n + 2) % who.len()];
    let c = who[(n + 4) % who.len()];
    let (title, place) = match kind {
        "mail" => ("Re: quarry intake handover", "the intake mailbox"),
        "ticket" => ("TCK-4471 quarry gauge drift", "the gauge queue"),
        "design" => ("Design: quarry ledger split", "the ledger service"),
        _ => ("Quarry weekly sync notes", "the sync room"),
    };
    format!(
        "# {title}\n\n## Intake\n\n{a} will move {place} to the north rack by 2030-04-{d1:02}. The current rack stays read-only until then. \
         {b} will check the cable labels on the north rack.\n\nThe group agreed that the old rack keeps its alarms for one more week.\n\n\
         ## Follow-up\n\n{c} will write the quarry runbook for {place} by 2031-01-{d2:02}. Nobody else owns a task in this part. \
         {a} will tell the night shift once the runbook exists.\n\nThe next review of {place} is set for the first Monday of the month.\n",
        d1 = 10 + n,
        d2 = 12 + n,
    )
}

pub(crate) fn ws_at(root: &Path, now: i64) -> Workspace {
    let mut ws = Workspace::at(
        root.join("t.db"),
        root.join("corpus"),
        Some(root.to_path_buf()),
        Some("corpus"),
    );
    ws.policies.lease.independent_review = false;
    ws.with_clock(Arc::new(SettableClock::at(now)))
}

/// A workspace with the documents `docs` (id, kind) under `root`.
pub(crate) fn new_ws(root: &Path, docs: &[(&str, &str)]) {
    let c = root.join("corpus");
    std::fs::create_dir_all(c.join("docs")).unwrap();
    let mut man = serde_json::Map::new();
    for (n, (id, kind)) in docs.iter().enumerate() {
        std::fs::write(c.join("docs").join(format!("{id}.md")), doc_text(kind, n)).unwrap();
        man.insert(
            (*id).to_string(),
            json!({"file": format!("{id}.md"), "type": "NOTE", "date": format!("2030-03-0{}", 1 + n % 3)}),
        );
    }
    std::fs::write(c.join("manifest.json"), Value::Object(man).to_string()).unwrap();
    let ws = ws_at(root, parse_iso(T0).unwrap());
    let _ = SqliteStore::open(&ws.db_path, OpenMode::ReadWrite, &ws.now_iso()).unwrap();
}

/// The sentences of `text` that carry a commitment.
fn will_sentences(text: &str) -> Vec<String> {
    text.split(['\n', '.'])
        .map(str::trim)
        .filter(|s| s.contains(" will "))
        .map(str::to_string)
        .collect()
}

/// A valid answer for `stage` / `chunk` of `sess`. `variant` 0 states every commitment of the chunk; 1 only the first; 2 also a
/// status fact and an unresolved mention (the redo class test answers a reopened step differently).
pub(crate) fn answer(sess: &Session<'_>, stage: &str, chunk: Option<&str>, variant: u8) -> Value {
    if stage == "pass1" {
        let ids = sess.chunk_ids().unwrap();
        return json!({
            "category": "quarry work notes", "category_type": "meeting_notes", "purpose": "Records who moves and documents the quarry racks.",
            "topics": [{"name": "quarry racks", "chunks": ids}], "key_terms": [],
            "expected_item_kinds": [{"kind": "actions", "min": 0, "max": 9}], "reading_notes": "", "suggested_chunking": [],
        });
    }
    let ch = sess.chunk(chunk.unwrap_or_default()).unwrap();
    let text = sess.ctext(&ch);
    let mut recs: Vec<Value> = Vec::new();
    if stage == "pass2" {
        for (i, q) in will_sentences(&text).into_iter().enumerate() {
            if variant == 1 && i > 0 {
                break;
            }
            let owner = q.split(' ').next().unwrap_or_default().to_string();
            recs.push(json!({"kind": "action", "text": q.clone(), "owner": owner, "due": null, "due_raw": null, "status": "open",
                             "quote": q, "subject": null}));
        }
    }
    let mut out =
        json!({"facts": [], "records": recs, "entities": [], "new_terms": [], "unresolved_mentions": []});
    if stage == "pass2" && variant == 2 {
        if let Some(q) = will_sentences(&text).first() {
            out["facts"] = json!([{"subject": "quarry runbook", "subject_type_guess": "Project", "predicate": "status",
                "object": "planned", "object_kind": "value", "qualifiers": {}, "assertion_mode": "OBSERVATION",
                "time_resolution": "DEFAULTED_TO_OBSERVED", "valid_from": "2029-04-02", "supersedes": null, "quote": q}]);
        }
        out["unresolved_mentions"] = json!(["night shift rota"]);
    }
    if out["records"].as_array().is_none_or(Vec::is_empty)
        && out["facts"].as_array().is_none_or(Vec::is_empty)
    {
        out["nothing_missing"] = json!(true);
        out["paragraphs_checked"] = json!(crate::validate::paragraph_count(sess, &ch));
    }
    if stage == "pass3" {
        out["paragraphs_checked"] = json!(crate::validate::paragraph_count(sess, &ch));
    }
    out
}

/// The answer for a leased item (`inputs.stage`, `inputs.chunk`).
pub(crate) fn answer_for(t: &Tasks<'_>, item: &Value, variant: u8) -> Value {
    let sess = t.session(item["doc_id"].as_str().unwrap_or_default()).unwrap();
    answer(
        &sess,
        item["inputs"]["stage"].as_str().unwrap_or_default(),
        item["inputs"]["chunk"].as_str(),
        variant,
    )
}

fn wait_for(path: &Path, max: Duration) -> bool {
    let t = Instant::now();
    while t.elapsed() < max {
        if path.exists() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    path.exists()
}

fn child_hook(point: &str) {
    let Ok(sync) = std::env::var("TKS_WP07_SYNC") else {
        return;
    };
    if std::env::var("TKS_WP07_PAUSE_AT").is_ok_and(|p| p == point) {
        let sync = PathBuf::from(sync);
        let _ = std::fs::write(sync.join("paused"), point);
        wait_for(&sync.join("go"), Duration::from_secs(20));
    }
}

/// The child: `submit` (the lease and the answer in `<sync>/<name>.in.json`) or `take` (lease the next step of `TKS_WP07_DOC` and
/// answer it) at the clock `TKS_WP07_NOW`. The outcome goes to `<sync>/<name>.out.json`.
#[test]
fn wp07_child() {
    let Ok(root) = std::env::var("TKS_WP07_CHILD") else {
        return;
    };
    crate::util::set_step_hook(child_hook);
    let v = |k: &str| std::env::var(k).unwrap_or_default();
    let now: i64 = v("TKS_WP07_NOW").parse().unwrap();
    let ws = ws_at(Path::new(&root), now);
    let st = SqliteStore::open(&ws.db_path, OpenMode::ReadWrite, &ws.now_iso()).expect("open");
    let t = Tasks::new(&st, &ws, cfg()).expect("tasks");
    let sync = PathBuf::from(v("TKS_WP07_SYNC"));
    let name = v("TKS_WP07_NAME");
    let res = if v("TKS_WP07_ROLE") == "submit" {
        let inp: Value =
            serde_json::from_str(&std::fs::read_to_string(sync.join(format!("{name}.in.json"))).unwrap())
                .unwrap();
        t.submit(
            inp["work_item_id"].as_str().unwrap(),
            inp["lease_id"].as_str().unwrap(),
            &inp["answer"],
            None,
            None,
        )
    } else {
        match t.next(
            &json!(v("TKS_WP07_WORKER")),
            None,
            Some(&v("TKS_WP07_DOC")),
            1,
            Some(60),
        ) {
            Ok(n) if n["items"][0].is_object() => {
                let item = n["items"][0].clone();
                let a = answer_for(&t, &item, 0);
                t.submit(
                    item["work_item_id"].as_str().unwrap(),
                    item["lease"]["lease_id"].as_str().unwrap(),
                    &a,
                    None,
                    None,
                )
            }
            other => other,
        }
    };
    let out = match res {
        Ok(v) => json!({"ok": v}),
        Err(e) => json!({"error": e.code.as_str(), "message": e.message}),
    };
    std::fs::write(sync.join(format!("{name}.out.json")), out.to_string()).unwrap();
}

struct Kid {
    name: String,
    child: Child,
}

fn spawn(root: &Path, sync: &Path, name: &str, role: &str, now: i64, extra: &[(&str, &str)]) -> Kid {
    let mut cmd = Command::new(std::env::current_exe().unwrap());
    cmd.args([
        "--exact",
        "class_wp07::wp07_child",
        "--nocapture",
        "--test-threads",
        "1",
    ])
    .env("TKS_WP07_CHILD", root)
    .env("TKS_WP07_SYNC", sync)
    .env("TKS_WP07_NAME", name)
    .env("TKS_WP07_ROLE", role)
    .env("TKS_WP07_NOW", now.to_string())
    .stdout(Stdio::null())
    .stderr(Stdio::piped());
    for (k, v) in extra {
        cmd.env(k, v);
    }
    Kid {
        name: name.to_string(),
        child: cmd.spawn().unwrap(),
    }
}

fn finish(k: Kid, sync: &Path) -> Value {
    let o = k.child.wait_with_output().unwrap();
    std::fs::read_to_string(sync.join(format!("{}.out.json", k.name)))
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_else(
            || json!({"crashed": String::from_utf8_lossy(&o.stderr).chars().take(400).collect::<String>()}),
        )
}

/// One variant: the document, the step A holds, where A stops, B's (and C's) clock offset, whether B works on another document.
struct Variant {
    name: &'static str,
    kind: &'static str,
    step: &'static str,
    pause: Option<&'static str>,
    late: i64,
    others: usize,
    other_doc: bool,
    b_first: bool,
}

/// Answer every step of `doc` before `step` (worker `w0`), then lease `step` to `wa` (30 s): the item.
pub(crate) fn reach(t: &Tasks<'_>, doc: &str, step: &str) -> Value {
    loop {
        let cur = t.session(doc).unwrap().step(true, "all").unwrap().key();
        let who = if cur == step { "wa" } else { "w0" };
        let n = t
            .next(
                &json!(who),
                None,
                Some(doc),
                1,
                Some(if cur == step { 30 } else { 60 }),
            )
            .unwrap();
        let item = n["items"][0].clone();
        assert!(item.is_object(), "no step {step} in {doc} (current {cur}): {n}");
        if cur == step {
            return item;
        }
        let a = answer_for(t, &item, 0);
        let r = t
            .submit(
                item["work_item_id"].as_str().unwrap(),
                item["lease"]["lease_id"].as_str().unwrap(),
                &a,
                None,
                None,
            )
            .unwrap();
        assert_eq!(r["accepted"], true, "{cur}: {r}");
    }
}

/// The findings of one variant (empty = the class holds).
#[allow(clippy::too_many_lines)] // one scripted scenario with its checks
fn run_variant(v: &Variant) -> Vec<String> {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let docs: Vec<(&str, &str)> = vec![("doc-a", v.kind), ("doc-b", "mail")];
    new_ws(root, &docs);
    let t0 = parse_iso(T0).unwrap();
    let ws = ws_at(root, t0);
    let st = SqliteStore::open(&ws.db_path, OpenMode::ReadWrite, &ws.now_iso()).unwrap();
    let t = Tasks::new(&st, &ws, cfg()).unwrap();
    let item = reach(&t, "doc-a", v.step);
    assert_eq!(item["lease"]["worker_id"], "wa", "{}: {item}", v.name);
    let sync = root.join("sync");
    std::fs::create_dir_all(&sync).unwrap();
    let a_in = json!({"work_item_id": item["work_item_id"], "lease_id": item["lease"]["lease_id"], "answer": answer_for(&t, &item, 0)});
    std::fs::write(sync.join("a.in.json"), a_in.to_string()).unwrap();
    let other = if v.other_doc { "doc-b" } else { "doc-a" };
    let mut outs: Vec<(String, Value)> = Vec::new();
    let late = t0 + v.late;
    let take = |name: &str, who: &str| {
        spawn(
            root,
            &sync,
            name,
            "take",
            late,
            &[("TKS_WP07_WORKER", who), ("TKS_WP07_DOC", other)],
        )
    };
    if v.b_first {
        let b = take("b", "wb");
        outs.push(("b".into(), finish(b, &sync)));
        let a = spawn(root, &sync, "a", "submit", t0, &[]);
        outs.push(("a".into(), finish(a, &sync)));
    } else {
        let a = spawn(
            root,
            &sync,
            "a",
            "submit",
            t0,
            &[("TKS_WP07_PAUSE_AT", v.pause.unwrap_or(""))],
        );
        if v.pause.is_some() && !wait_for(&sync.join("paused"), Duration::from_secs(30)) {
            return vec![format!("{}: A never reached {:?}", v.name, v.pause)];
        }
        let mut kids: Vec<Kid> = Vec::new();
        for (i, who) in ["wb", "wc"].iter().take(v.others).enumerate() {
            kids.push(take(["b", "c"][i], who));
        }
        // the others run while A is stopped: unlocked, they finish; under the write lock, they wait for A's unit
        let t = Instant::now();
        while t.elapsed() < Duration::from_millis(1500)
            && kids
                .iter()
                .any(|k| !sync.join(format!("{}.out.json", k.name)).exists())
        {
            std::thread::sleep(Duration::from_millis(10));
        }
        std::fs::write(sync.join("go"), "go").unwrap();
        outs.push(("a".into(), finish(a, &sync)));
        for k in kids {
            let n = k.name.clone();
            outs.push((n, finish(k, &sync)));
        }
    }
    let mut bad = Vec::new();
    for (n, o) in &outs {
        if o.get("crashed").is_some() {
            bad.push(format!("{}: child {n} crashed: {}", v.name, o["crashed"]));
        }
        if let Some(code) = o.get("error").and_then(Value::as_str)
            && ![
                "LEASE_EXPIRED",
                "WORK_ITEM_STATE",
                "WORKSPACE_LOCKED",
                "LEASE_MISMATCH",
            ]
            .contains(&code)
        {
            bad.push(format!("{}: child {n} failed: {o}", v.name));
        }
        if o["ok"]["accepted"] == false {
            bad.push(format!(
                "{}: child {n} answer refused in band: {}",
                v.name, o["ok"]["issues"]
            ));
        }
    }
    let rows = st
        .query(
            "SELECT w.work_item_id, w.doc_id, w.inputs, COUNT(r.response_id) n, GROUP_CONCAT(r.worker_id) who FROM work_items w \
             LEFT JOIN work_item_responses r ON r.work_item_id=w.work_item_id AND r.accepted=1 GROUP BY w.work_item_id ORDER BY 1",
            &[],
        )
        .unwrap();
    for r in &rows {
        if row_i64(r, "n").unwrap_or(0) > 1 {
            bad.push(format!(
                "{}: work item {} ({}) has {} accepted responses (by {})",
                v.name,
                row_str(r, "work_item_id").unwrap_or_default(),
                row_str(r, "inputs")
                    .unwrap_or_default()
                    .chars()
                    .take(60)
                    .collect::<String>(),
                row_i64(r, "n").unwrap_or(0),
                row_str(r, "who").unwrap_or_default()
            ));
        }
    }
    // the step's one accepted answer is the passes state's
    let wid = item["work_item_id"].as_str().unwrap_or_default();
    let acc = st
        .query(
            "SELECT worker_id FROM work_item_responses WHERE work_item_id=? AND accepted=1",
            &[json!(wid)],
        )
        .unwrap();
    let sess = t.session("doc-a").unwrap();
    let (stage, chunk) = v
        .step
        .split_once(':')
        .map_or((v.step, None), |(a, b)| (a, Some(b)));
    let by = if stage == "pass1" {
        crate::json::read_json(&sess.p(&["labels.json"]))
            .and_then(|l| l["pass1"].as_str().map(str::to_string))
    } else {
        sess.load_resp(stage, chunk.unwrap_or_default())
            .and_then(|e| e["by"].as_str().map(str::to_string))
    };
    if v.other_doc || v.late == 0 {
        // near-misses: A's answer is the step's, and B's other document got its answer too
        if acc.len() != 1 || row_str(&acc[0], "worker_id") != Some("wa") {
            bad.push(format!(
                "{}: the step's accepted answers {acc:?}, expected wa's alone",
                v.name
            ));
        }
        if v.other_doc {
            let b = st
                .query(
                    "SELECT COUNT(*) n FROM work_item_responses r JOIN work_items w ON w.work_item_id=r.work_item_id \
                     WHERE w.doc_id='doc-b' AND r.accepted=1",
                    &[],
                )
                .unwrap();
            if row_i64(&b[0], "n").unwrap_or(0) != 1 {
                bad.push(format!(
                    "{}: the other document's step was not answered: {outs:?}",
                    v.name
                ));
            }
        }
    } else if acc.len() != 1 {
        bad.push(format!(
            "{}: the step has {} accepted responses, expected 1 ({outs:?})",
            v.name,
            acc.len()
        ));
    }
    if let Some(r) = acc.first()
        && by.as_deref() != row_str(r, "worker_id")
    {
        bad.push(format!(
            "{}: the accepted response is {:?}'s, the passes state holds {by:?}'s answer",
            v.name,
            row_str(r, "worker_id")
        ));
    }
    bad
}

/// D08: one step, several worker processes, one accepted answer (see the module text).
#[test]
fn class_two_workers_submit_one_step_one_answer() {
    let variants = [
        Variant {
            name: "meeting pass2:c001, A stops before its write",
            kind: "meeting",
            step: "pass2:c001",
            pause: Some("passes:before_write"),
            late: 3600,
            others: 1,
            other_doc: false,
            b_first: false,
        },
        Variant {
            name: "mail pass1, A stops before its write",
            kind: "mail",
            step: "pass1",
            pause: Some("passes:before_write"),
            late: 3600,
            others: 1,
            other_doc: false,
            b_first: false,
        },
        Variant {
            name: "ticket pass2:c002, A stops after its lease check",
            kind: "ticket",
            step: "pass2:c002",
            pause: Some("submit:checked"),
            late: 90,
            others: 1,
            other_doc: false,
            b_first: false,
        },
        Variant {
            name: "design pass3:c001, A stops before its write",
            kind: "design",
            step: "pass3:c001",
            pause: Some("passes:before_write"),
            late: 7200,
            others: 1,
            other_doc: false,
            b_first: false,
        },
        Variant {
            name: "meeting pass3:c002, two late workers",
            kind: "meeting",
            step: "pass3:c002",
            pause: Some("passes:before_write"),
            late: 3600,
            others: 2,
            other_doc: false,
            b_first: false,
        },
        Variant {
            name: "ticket pass2:c001, B first, then A (refused)",
            kind: "ticket",
            step: "pass2:c001",
            pause: None,
            late: 3600,
            others: 1,
            other_doc: false,
            b_first: true,
        },
        Variant {
            name: "near-miss: mail pass2:c001, B on A's clock (A's lease is live)",
            kind: "mail",
            step: "pass2:c001",
            pause: Some("passes:before_write"),
            late: 0,
            others: 1,
            other_doc: false,
            b_first: false,
        },
        Variant {
            name: "near-miss: design pass2:c002, B on another document",
            kind: "design",
            step: "pass2:c002",
            pause: Some("passes:before_write"),
            late: 3600,
            others: 1,
            other_doc: true,
            b_first: false,
        },
    ];
    let mut bad = Vec::new();
    for v in &variants {
        bad.extend(run_variant(v));
    }
    assert!(bad.is_empty(), "{} findings:\n{}", bad.len(), bad.join("\n"));
}
