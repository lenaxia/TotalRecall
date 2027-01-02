//! D58: class `class_undone_fix_is_not_reapplied_until_its_evidence_changes`. A person's undo of the daily's commitment fixes
//! (`tks commitments fix undo --run RUN`, `ops::undo_run` over the run's undo files newest first) restored the rows and took the
//! corrections out of the sidecar but recorded nothing, so the next post-pass (`tks daily postpass`, the next `finish`:
//! `postpass::fixes`) planned and applied the same corrections again on unchanged evidence (TLA+ `UndoComposition` `StickyUndo`).
//!
//! Generated worlds: 6 variants of the document kind (ticket correspondence, mail replies, chat export), wording, invented names
//! and years 2029-2031, 1 to 3 closed threads in a first run and 3 in a second, two runs whose undo files are undone newest first, and 0 / 5 / 20
//! unrelated documents (corpus growth). Each world: the post-pass corrects the rows; the person undoes both runs; the post-pass
//! then applies nothing to them and `fix plan` lists them in `undone_kept`. Then: the evidence of one row changes (its document
//! file is edited, or its document gets a new revision): that row is planned and corrected again, the others stay undone. Near
//! miss: a later document restates an undone row, so the duplicate rule hides it (a different correction of the same row) while
//! its undone status correction stays out. Undo of the undo: the person re-applies the run's plan by hand, which drops the marks;
//! a later writer that sets the row back is then corrected by the post-pass as before.
#![allow(clippy::unwrap_used, clippy::panic, clippy::too_many_lines)] // class tests: a test fails by panicking

use std::path::{Path, PathBuf};

use serde_json::{Map, Value, json};
use tks_store::{OpenMode, SqliteStore, Store};
use tks_workspace::Workspace;

use tks_commitment_fix::ops;

fn layout(parent: &Path, name: &str) -> PathBuf {
    let root = parent.join(name);
    std::fs::create_dir_all(root.join("docs")).unwrap();
    std::fs::create_dir_all(root.join("out")).unwrap();
    std::fs::write(root.join("seed.json"), "{}").unwrap();
    std::fs::write(root.join("manifest.json"), "{}").unwrap();
    let wj = json!({"created_at": "2030-01-01T00:00:00Z", "location": {"backend": "sqlite", "path": "tks.db"}, "name": name,
                    "ontology_version": 5, "poc": {"corpus_dir": ".", "out_dir": "out"}, "policies": {}});
    std::fs::write(root.join("workspace.json"), wj.to_string()).unwrap();
    root
}

fn open(root: &Path) -> (Workspace, SqliteStore) {
    let ws = Workspace::open(root, false, None).unwrap();
    let st = SqliteStore::open(&ws.db_path, OpenMode::ReadWrite, "2031-01-10T00:00:00Z").unwrap();
    st.ensure_commitments().unwrap();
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

fn add_row(st: &SqliteStore, rid: &str, doc: &str, owner: &str, quote: &str, observed: &str) {
    st.execute(
        "INSERT INTO commitments (rec_id, kind, text, owner_surface, status, source_doc, observed_at, quote, extractor_ver, flags) \
         VALUES (?, 'action', ?, ?, 'open', ?, ?, ?, 't', '')",
        &[
            json!(rid),
            json!(format!("{owner}: {quote}")),
            json!(owner),
            json!(doc),
            json!(observed),
            json!(quote),
        ],
    )
    .unwrap();
}

fn col(st: &SqliteStore, rid: &str, c: &str) -> Value {
    st.query(
        &format!("SELECT {c} FROM commitments WHERE rec_id=?"),
        &[json!(rid)],
    )
    .unwrap()
    .remove(0)
    .remove(c)
    .unwrap_or(Value::Null)
}

fn hidden(st: &SqliteStore, rid: &str) -> bool {
    tks_commitment_fix::hidden_reason(col(st, rid, "flags").as_str()).is_some()
}

/// A thread message in one of three export styles.
fn block(style: usize, who: &str, at: &str, body: &str) -> String {
    match style % 3 {
        0 => format!("--- {} @ {at} (correspondence)\n{body}\n\n", who.to_lowercase()),
        1 => format!(
            "--- {who} <{}@example.invalid> @ {at}\n{body}\n\n",
            who.to_lowercase()
        ),
        _ => format!("--- {who} @ {at} (reply)\n{body}\n\n"),
    }
}

/// A thread written newest first: `blocks` oldest first, `(who, iso time, body)`.
fn thread(style: usize, subject: &str, blocks: &[(&str, String, String)]) -> String {
    let mut t = format!(
        "Subject: {subject}\nDate: {}\n\n",
        &blocks.last().unwrap().1[..10]
    );
    for (who, at, body) in blocks.iter().rev() {
        t.push_str(&block(style, who, at, body));
    }
    t
}

const PEOPLE: [&str; 6] = ["Quenby", "Ravel", "Osric", "Talwyn", "Brisk", "Ondine"];
const ASKS: [&str; 6] = [
    "I will send the harbour ledger export to the audit desk",
    "I will rotate the signing keys for the Veltmoor gateway",
    "I will book the cold-room inspection with the facilities desk",
    "I will draft the handover notes for the Pellory migration",
    "I will archive the stale Quillon build artifacts",
    "I will renew the Marrowick vendor certificate",
];
const CLOSES: [&str; 6] = [
    "This ticket is now resolved.",
    "This has been completed. The request has been closed.",
    "Thanks all, the task is now done.",
    "The issue was resolved.",
    "This request has been completed.",
    "The case is now closed.",
];

/// One closed thread: an ask and a later message that reports it complete; the row `rid` stays `open` until the status rule runs.
fn closed_thread(root: &Path, st: &SqliteStore, v: usize, i: usize, year: i32) -> (String, String) {
    let (a, b) = (PEOPLE[(v + i) % 6], PEOPLE[(v + i + 1) % 6]);
    let ask = format!("{} {}.", ASKS[(v + 2 * i) % 6], i + 1);
    let doc = format!("th-{v}-{i}");
    let t1 = format!("{year}-03-0{}T09:1{}:00Z", 1 + i % 5, i % 10);
    let t2 = format!("{year}-03-1{}T16:4{}:00Z", i % 9, v % 10);
    let text = thread(
        v + i,
        &format!("Request {v}{i}"),
        &[
            (a, t1, ask.clone()),
            (b, t2.clone(), CLOSES[(v + i) % 6].to_string()),
        ],
    );
    add_doc(root, &doc, &t2[..10], &text);
    let rid = format!("r{v}{i}");
    add_row(st, &rid, &doc, a, &ask, &format!("{year}-03-20T00:00:00Z"));
    (rid, ask)
}

fn unrelated(root: &Path, st: &SqliteStore, n: usize, year: i32) -> Vec<String> {
    (0..n)
        .map(|j| {
            let doc = format!("kt-{j}");
            add_doc(
                root,
                &doc,
                &format!("{year}-02-11"),
                &format!("Subject: Kettle rota {j}\n\nThe kettle {j} needs descaling.\n"),
            );
            add_row(
                st,
                &format!("g{j:02}"),
                &doc,
                "Nobody",
                &format!("Descale the kettle {j} on the third floor before the visit."),
                &format!("{year}-02-11T00:00:00Z"),
            );
            doc
        })
        .collect()
}

fn postpass(root: &Path, docs: &[String], run: &Path) -> Value {
    std::fs::create_dir_all(run).unwrap();
    crate::postpass::fixes(root, docs, run)
}

fn undo_runs(ws: &Workspace, st: &SqliteStore, runs: &[&Path]) {
    for run in runs {
        let files = ops::run_undo_files(&run.join("postpass"));
        assert!(!files.is_empty(), "{}: no undo file", run.display());
        ops::undo_run(st, ws, &files, &std::collections::BTreeMap::new(), true).unwrap();
    }
}

fn kept(plan: &Value) -> Vec<String> {
    let mut v: Vec<String> = plan["undone_kept"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|k| k["rec_id"].as_str().map(str::to_string))
        .collect();
    v.dedup();
    v
}

#[test]
fn class_undone_fix_is_not_reapplied_until_its_evidence_changes() {
    let (mut worlds, mut by_hand) = (0, 0);
    for v in 0..6usize {
        for growth in [0usize, 5, 20] {
            let year = 2029 + i32::try_from(v % 3).unwrap();
            let tmp = tempfile::tempdir().unwrap();
            let root = layout(tmp.path(), &format!("ws-undo-{v}-{growth}"));
            let name = format!("v{v} growth {growth}");
            let (ws, st) = open(&root);
            let n1 = 1 + v % 3;
            // run 1: n1 closed threads; run 2: two more, added later
            let mut r1: Vec<(String, String)> =
                (0..n1).map(|i| closed_thread(&root, &st, v, i, year)).collect();
            let other = unrelated(&root, &st, growth, year);
            let docs1: Vec<String> = (0..n1).map(|i| format!("th-{v}-{i}")).collect();
            // each run's plan (what its post-pass applies), kept for the undo of the undo below
            let plan_of = |docs: &[String]| {
                ops::plan_scoped(&st, &ws, &crate::postpass::auto_rules(), Some(docs), None, true).unwrap()
            };
            let mut saved = plan_of(&docs1)["corrections"]
                .as_object()
                .cloned()
                .unwrap_or_default();
            let run1 = tmp.path().join("run1");
            let f1 = postpass(&root, &docs1, &run1);
            assert!(
                f1["corrections"].as_u64().unwrap_or(0) >= n1 as u64,
                "{name}: run 1 fixes {f1}"
            );
            let r2: Vec<(String, String)> = (n1..n1 + 3)
                .map(|i| closed_thread(&root, &st, v, i, year))
                .collect();
            let docs2: Vec<String> = (n1..n1 + 3).map(|i| format!("th-{v}-{i}")).collect();
            saved.extend(
                plan_of(&docs2)["corrections"]
                    .as_object()
                    .cloned()
                    .unwrap_or_default(),
            );
            let run2 = tmp.path().join("run2");
            let f2 = postpass(&root, &docs2, &run2);
            assert!(
                f2["corrections"].as_u64().unwrap_or(0) >= 3,
                "{name}: run 2 fixes {f2}"
            );
            r1.extend(r2);
            let rows: Vec<String> = r1.iter().map(|(r, _)| r.clone()).collect();
            for r in &rows {
                assert_eq!(col(&st, r, "status"), json!("done"), "{name}: {r} corrected");
            }
            assert_eq!(plan_of(&docs1)["corrections"], json!({}), "{name}: converged");
            // the person undoes both runs, newest first
            undo_runs(&ws, &st, &[&run2, &run1]);
            for r in &rows {
                assert_eq!(col(&st, r, "status"), json!("open"), "{name}: {r} restored");
            }
            let all_docs: Vec<String> = docs1
                .iter()
                .chain(docs2.iter())
                .chain(other.iter())
                .cloned()
                .collect();
            // the next post-pass (`tks daily postpass`) re-applies nothing the person undid
            let again = postpass(&root, &all_docs, &tmp.path().join("run3"));
            assert_eq!(
                again["corrections"],
                json!(0),
                "{name}: post-pass after the undo: {again}"
            );
            assert_eq!(again["undone_kept"], json!(rows.len()), "{name}: {again}");
            for r in &rows {
                assert_eq!(col(&st, r, "status"), json!("open"), "{name}: {r} stays undone");
            }
            // `fix plan` shows why nothing was planned
            let p = ops::plan(&st, &ws, &crate::postpass::auto_rules(), None, None).unwrap();
            assert_eq!(p["corrections"], json!({}), "{name}: {p}");
            assert_eq!(kept(&p), rows, "{name}: undone_kept {p}");

            // evidence changes for the first row (file edited) and, in odd variants, the second (a new revision)
            let (e1, _) = &r1[0];
            let d1 = format!("th-{v}-0");
            let f = root.join("docs").join(format!("{d1}.md"));
            let mut t = std::fs::read_to_string(&f).unwrap();
            t.push_str(&format!(
                "(Forwarded to the {} archive on {year}-04-02.)\n",
                PEOPLE[v]
            ));
            std::fs::write(&f, t).unwrap();
            let mut changed = vec![e1.clone()];
            if v % 2 == 1 && r1.len() > 1 {
                let d = format!("th-{v}-1");
                st.execute(
                    "INSERT OR REPLACE INTO documents (doc_id, external_key, current_revision, file, created_at, updated_at) \
                     VALUES (?,?,2,?,?,?)",
                    &[json!(d), json!(d), json!(format!("{d}.md")), json!("2030-01-01T00:00:00Z"), json!("2030-01-02T00:00:00Z")],
                )
                .unwrap();
                changed.push(r1[1].0.clone());
            }
            let p = postpass(&root, &all_docs, &tmp.path().join("run4"));
            assert_eq!(
                p["corrections"],
                json!(changed.len()),
                "{name}: evidence changed: {p}"
            );
            for r in &rows {
                let want = if changed.contains(r) { "done" } else { "open" };
                assert_eq!(
                    col(&st, r, "status"),
                    json!(want),
                    "{name}: {r} after the evidence changed"
                );
            }
            // near miss: a later document restates an undone row: the duplicate rule hides it, its status stays undone
            let (nr, nq) = r1.last().unwrap().clone();
            let later = format!("fw-{v}");
            add_doc(
                &root,
                &later,
                &format!("{year}-05-02"),
                &format!("Subject: Fwd: Request {v}\nDate: {year}-05-02\n\nForwarding the open item: {nq}\n"),
            );
            add_row(
                &st,
                &format!("s{v}"),
                &later,
                PEOPLE[(v + r1.len() - 1) % 6],
                &nq,
                &format!("{year}-05-02T00:00:00Z"),
            );
            let mut docs5 = all_docs.clone();
            docs5.push(later.clone());
            let p = postpass(&root, &docs5, &tmp.path().join("run5"));
            assert!(
                hidden(&st, &nr),
                "{name}: {nr} hidden as a copy (a different correction of the row): {p}"
            );
            assert_eq!(
                col(&st, &nr, "status"),
                json!("open"),
                "{name}: {nr}'s undone status correction stays out"
            );
            // undo of the undo: the person re-applies the run's correction of a row by hand (`fix apply --plan FILE`)
            let h = rows.iter().find(|r| !changed.contains(r) && **r != nr).unwrap();
            {
                assert!(saved.contains_key(h), "{name}: the runs' plans hold {h}");
                let hand = json!({"corrections": {h.clone(): saved[h].clone()}});
                ops::apply(&st, &ws, &hand, &tmp.path().join("by-hand.json"), true).unwrap();
                assert_eq!(
                    col(&st, h, "status"),
                    json!("done"),
                    "{name}: {h} re-applied by hand"
                );
                let side = tks_commitment_fix::load_sidecar(&ws.corpus_out());
                assert!(
                    side["undone"].get(h.as_str()).is_none(),
                    "{name}: {h}'s mark dropped: {side}"
                );
                // a later writer sets the row back: no mark holds it, so the post-pass corrects it again
                st.execute("UPDATE commitments SET status='open' WHERE rec_id=?", &[json!(h)])
                    .unwrap();
                let p = postpass(&root, &docs5, &tmp.path().join("run6"));
                assert_eq!(
                    col(&st, h, "status"),
                    json!("done"),
                    "{name}: {h} corrected again: {p}"
                );
                by_hand += 1;
            }
            worlds += 1;
        }
    }
    assert_eq!((worlds, by_hand), (18, 18));
}
