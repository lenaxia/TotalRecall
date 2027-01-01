//! Class-level regression tests of WP15 (fix-plan D12, D30): the document views never run ahead of the database, and
//! `documents.get` and `documents.list` show one document the same way. Invented names, 2030-2031.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::too_many_lines
)] // class tests: a test fails by panicking

use crate::Dispatcher;
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;
use std::path::Path;
use tks_core::ErrorCode;
use tks_engine::facade::Tks;
use tks_store::{OpenMode, SqliteStore, Store, row_i64, row_str};
use tks_tasks::PassConfig;
use tks_workspace::Workspace;

const NOW: &str = "2030-06-02T09:00:00Z";

fn ws_at(root: &Path) -> Workspace {
    Workspace::at(
        root.join("t.db"),
        root.join("corpus"),
        Some(root.to_path_buf()),
        Some("t"),
    )
}

fn new_root() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let corpus = dir.path().join("corpus");
    std::fs::create_dir_all(corpus.join("docs")).unwrap();
    std::fs::write(
        corpus.join("seed.json"),
        json!({"persons": {"odile": {"type": "Person", "name": "Odile Brack", "aliases": ["Odile Brack"]}}})
            .to_string(),
    )
    .unwrap();
    std::fs::write(corpus.join("manifest.json"), "{}").unwrap();
    dir
}

fn dispatcher(root: &Path, readonly: bool) -> Dispatcher {
    Dispatcher::new(
        Tks::open(ws_at(root), readonly).unwrap(),
        PassConfig::default(),
        true,
    )
}

/// A document of `kind` (mail, ticket, meeting, design, note) whose head names `title`; `n` makes its body its own.
fn text_of(kind: &str, title: &str, n: usize) -> String {
    match kind {
        "mail" => format!(
            "Subject: {title}\nFrom: Fenn Garrow\n\nOdile Brack sends the harbour plan by 2030-07-{:02}.\n",
            10 + n
        ),
        "ticket" => format!("Title: {title}\nSource: ticket\n\nThe harbour gauge reads low ({n}).\n"),
        "meeting" => format!(
            "Subject: {title}\nSource: meeting-summary\n\nOdile Brack owns the gauge rollout ({n}).\n"
        ),
        "design" => format!("# {title}\n\nThe gauge service keeps {n} replicas.\n"),
        _ => format!("{title}\n\nA note about the gauge ({n}).\n"),
    }
}

struct Doc {
    key: String,
    kind: &'static str,
    head: String,
    title_arg: Option<String>,
    flags: Vec<&'static str>,
    revisions: usize,
    date: String,
}

fn put(d: &mut Dispatcher, doc: &Doc, rev: usize, n: usize) -> Value {
    let mut a = json!({"external_key": doc.key, "text": text_of(doc.kind, &doc.head, n * 10 + rev), "date": doc.date,
        "idempotency_key": format!("wp15-{n:03}-{rev}")});
    if let Some(t) = &doc.title_arg {
        a["title"] = json!(t);
    }
    if !doc.flags.is_empty() {
        a["flags"] = json!(doc.flags);
    }
    d.call("documents.put", &a)
        .unwrap_or_else(|e| panic!("put {} r{rev}: {e:?}", doc.key))
}

const KINDS: [&str; 5] = ["mail", "ticket", "meeting", "design", "note"];
const HEADS: [&str; 6] = [
    "Harbour gauge rollout",
    "Quarry latency review",
    "Tamsin storage plan",
    "Vadde cutover notes",
    "Lund billing sync",
    "Selm archive design",
];

/// `documents` of the store: doc id -> current revision.
fn db_revisions(root: &Path) -> BTreeMap<String, i64> {
    let st = SqliteStore::open(root.join("t.db"), OpenMode::ReadOnly, NOW).unwrap();
    st.query(
        "SELECT doc_id, current_revision FROM documents ORDER BY doc_id",
        &[],
    )
    .unwrap()
    .iter()
    .map(|r| {
        (
            row_str(r, "doc_id").unwrap().to_string(),
            row_i64(r, "current_revision").unwrap(),
        )
    })
    .collect()
}

fn list_by_id(d: &mut Dispatcher) -> BTreeMap<String, Value> {
    let l = d.call("documents.list", &json!({"limit": 200})).unwrap();
    l["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| (i["doc_id"].as_str().unwrap().to_string(), i.clone()))
        .collect()
}

fn hex(b: &[u8]) -> String {
    tks_engine::revisions::text_sha256(&String::from_utf8_lossy(b))
}

/// What a put of revision N+1 of `doc_id` writes to the files before it commits (`put_locked`: the archive of N and N+1, the
/// manifest entry of N+1, the document file), with nothing of it committed: the window of a put in another process, and the state a
/// crash there leaves until the next writable open.
fn put_in_window(root: &Path, doc_id: &str, new_text: &str, new_date: &str, cur: i64) {
    let corpus = root.join("corpus");
    let mp = corpus.join("manifest.json");
    let mut man: Map<String, Value> = serde_json::from_str(&std::fs::read_to_string(&mp).unwrap()).unwrap();
    let meta = man.get_mut(doc_id).unwrap().as_object_mut().unwrap();
    let file = meta["file"].as_str().unwrap().to_string();
    let old = std::fs::read(corpus.join("docs").join(&file)).unwrap();
    let arch = corpus.join("docs").join("revisions");
    std::fs::create_dir_all(&arch).unwrap();
    std::fs::write(arch.join(format!("{doc_id}.r{cur}.md")), &old).unwrap();
    std::fs::write(arch.join(format!("{doc_id}.r{}.md", cur + 1)), new_text).unwrap();
    let mut revs = meta
        .get("revisions")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_else(|| vec![json!({"revision": 1, "date": meta["date"], "text_sha256": hex(&old), "raw_sha256": hex(&old)})]);
    revs.push(
        json!({"revision": cur + 1, "date": new_date, "text_sha256": hex(new_text.as_bytes()),
        "raw_sha256": hex(new_text.as_bytes())}),
    );
    meta.insert("revisions".into(), Value::Array(revs));
    meta.insert("revision".into(), json!(cur + 1));
    meta.insert("date".into(), json!(new_date));
    std::fs::write(&mp, serde_json::to_string_pretty(&Value::Object(man)).unwrap()).unwrap();
    std::fs::write(corpus.join("docs").join(file), new_text).unwrap();
}

/// What a put that creates `doc_id` writes before it commits (`create`: the document file, then the manifest entry).
fn create_in_window(root: &Path, doc_id: &str, text: &str, date: &str) {
    let corpus = root.join("corpus");
    std::fs::write(corpus.join("docs").join(format!("{doc_id}.md")), text).unwrap();
    let mp = corpus.join("manifest.json");
    let mut man: Map<String, Value> = serde_json::from_str(&std::fs::read_to_string(&mp).unwrap()).unwrap();
    man.insert(
        doc_id.to_string(),
        json!({"file": format!("{doc_id}.md"), "type": "STT_SUMMARY", "date": date, "source": format!("window/{doc_id}")}),
    );
    std::fs::write(&mp, serde_json::to_string_pretty(&Value::Object(man)).unwrap()).unwrap();
}

fn docs(extra: usize) -> Vec<Doc> {
    let mut v: Vec<Doc> = (0..6)
        .map(|i| Doc {
            key: format!("wp15/doc-{i}"),
            kind: KINDS[i % KINDS.len()],
            head: HEADS[i].to_string(),
            title_arg: (i % 3 == 1).then(|| format!("{} (filed)", HEADS[(i + 2) % HEADS.len()])),
            flags: match i % 3 {
                0 => vec!["sensitive"],
                1 => vec!["possible_hr", "draft"],
                _ => vec![],
            },
            revisions: 1 + i % 3,
            date: format!("2030-0{}-{:02}", 3 + i % 5, 10 + i),
        })
        .collect();
    for j in 0..extra {
        v.push(Doc {
            key: format!("wp15/other-{j}"),
            kind: KINDS[j % KINDS.len()],
            head: format!("Inventory note {j}"),
            title_arg: None,
            flags: vec![],
            revisions: 1,
            date: format!("2031-01-{:02}", 1 + j),
        });
    }
    v
}

/// D12 (TLA `IncrementalIngest` `CatalogFromDb`): the catalogue never shows a revision the database does not hold. While a put of
/// a document's next revision in another process is between its manifest write and its commit (or after a crash there), a
/// read-only reader's `documents.list` and `documents.get` show every document exactly as committed: an entry ahead of the database
/// at the database's revision (its date, its head title, its revision). Near misses: the documents no put touches are unchanged; a
/// new document's entry written before its row exists (as `poc.ingest_doc` leaves one until the next backfill) is listed at
/// revision 1 by both views; a writable open afterwards records the revision (the heal), and then both views show it with the
/// database.
#[test]
fn class_catalogue_never_shows_an_uncommitted_revision() {
    let mut failures: Vec<String> = Vec::new();
    for extra in [0usize, 8] {
        let root = new_root();
        let all = docs(extra);
        let mut w = dispatcher(root.path(), false);
        let mut ids: Vec<String> = Vec::new();
        for (n, doc) in all.iter().enumerate() {
            let mut id = String::new();
            for rev in 1..=doc.revisions {
                id = put(&mut w, doc, rev, n)["document"]["doc_id"]
                    .as_str()
                    .unwrap()
                    .to_string();
            }
            ids.push(id);
        }
        drop(w);
        let mut r = dispatcher(root.path(), true);
        let before = list_by_id(&mut r);
        let gets_before: BTreeMap<String, Value> = ids
            .iter()
            .map(|id| {
                (
                    id.clone(),
                    r.call("documents.get", &json!({"doc_id": id})).unwrap()["document"].clone(),
                )
            })
            .collect();
        drop(r);
        let revs = db_revisions(root.path());
        // every one of the first six documents is in the window of its next revision, each with another kind of text
        for (i, id) in ids.iter().take(6).enumerate() {
            let kind = KINDS[(i + 1) % KINDS.len()];
            put_in_window(
                root.path(),
                id,
                &text_of(kind, &format!("Marrowgate draft {i}"), 90 + i),
                &format!("2031-0{}-2{i}", 1 + i % 6),
                revs[id],
            );
        }
        create_in_window(
            root.path(),
            "nt-20310301-99",
            &text_of("note", "Quillmore window note", 7),
            "2031-03-01",
        );
        let mut r = dispatcher(root.path(), true);
        let after = list_by_id(&mut r);
        for (id, item) in &before {
            match after.get(id) {
                Some(a) if a == item => {}
                Some(a) => failures.push(format!("+{extra} {id}: list shows {a} (committed: {item})")),
                None => failures.push(format!("+{extra} {id}: no longer listed")),
            }
        }
        if after.get("nt-20310301-99").map(|i| i["revision"].clone()) != Some(json!(1)) {
            failures.push(format!(
                "+{extra}: the new document's entry is not listed at revision 1"
            ));
        }
        for (id, doc) in &gets_before {
            let g = r.call("documents.get", &json!({"doc_id": id})).unwrap();
            if &g["document"] != doc {
                failures.push(format!(
                    "+{extra} {id}: get shows {} (committed: {doc})",
                    g["document"]
                ));
            }
            if g["revision"].as_i64() != revs.get(id).copied() {
                failures.push(format!(
                    "+{extra} {id}: get revision {} (database {:?})",
                    g["revision"],
                    revs.get(id)
                ));
            }
        }
        match r.call("documents.get", &json!({"doc_id": "nt-20310301-99"})) {
            Ok(g)
                if g["document"]["title"] == after["nt-20310301-99"]["title"]
                    && g["revision"] == json!(1) => {}
            other => failures.push(format!("+{extra}: get of the new document's entry: {other:?}")),
        }
        drop(r);
        // near miss: a writable open records what the files hold (the heal); the views then follow the database
        let mut w = dispatcher(root.path(), false);
        for id in ids.iter().take(6) {
            w.call("documents.get", &json!({"doc_id": id})).unwrap();
        }
        let healed = db_revisions(root.path());
        let listed = list_by_id(&mut w);
        for id in ids.iter().take(6) {
            if listed[id]["revision"].as_i64() != healed.get(id).copied() {
                failures.push(format!(
                    "+{extra} {id}: after the heal list {} database {:?}",
                    listed[id]["revision"],
                    healed.get(id)
                ));
            }
        }
    }
    assert!(
        failures.is_empty(),
        "{} failures:\n{}",
        failures.len(),
        failures.join("\n")
    );
}

/// D30: `documents.get` and `documents.list` agree on every field both show (title by one rule: the manifest title, else the file's
/// head; revision; flags; `possible_hr`; state; fidelity = kind), and `possible_hr` is a plain flag accepted and ignored the same way by
/// both the write and the filter: a document given it carries no such flag, and the filter returns what no filter returns.
#[test]
fn class_document_get_and_list_agree() {
    let mut failures: Vec<String> = Vec::new();
    for extra in [0usize, 6] {
        let root = new_root();
        let all = docs(extra);
        let mut d = dispatcher(root.path(), false);
        let mut ids: Vec<(String, &Doc)> = Vec::new();
        for (n, doc) in all.iter().enumerate() {
            let mut id = String::new();
            for rev in 1..=doc.revisions {
                id = put(&mut d, doc, rev, n)["document"]["doc_id"]
                    .as_str()
                    .unwrap()
                    .to_string();
            }
            ids.push((id, doc));
        }
        for readonly in [false, true] {
            let mut d = if readonly {
                dispatcher(root.path(), true)
            } else {
                dispatcher(root.path(), false)
            };
            let listed = list_by_id(&mut d);
            for (id, doc) in &ids {
                let g = d.call("documents.get", &json!({"doc_id": id})).unwrap()["document"].clone();
                let l = &listed[id];
                let want_title = doc.title_arg.clone().unwrap_or_else(|| doc.head.clone());
                for (field, gv, lv) in [
                    ("title", &g["title"], &l["title"]),
                    ("revision", &g["revision"], &l["revision"]),
                    ("flags", &g["flags"], &l["flags"]),
                    ("possible_hr", &g["possible_hr"], &l["possible_hr"]),
                    ("state", &g["state"], &l["state"]),
                    ("fidelity/kind", &g["fidelity"], &l["kind"]),
                ] {
                    if gv != lv {
                        failures.push(format!("+{extra} ro {readonly} {id} {field}: get {gv} list {lv}"));
                    }
                }
                if g["title"] != json!(want_title) {
                    failures.push(format!(
                        "+{extra} ro {readonly} {id}: title {} (want {want_title:?})",
                        g["title"]
                    ));
                }
                if g["possible_hr"] != json!(false)
                    || g["flags"].as_array().unwrap().iter().any(|f| f == "possible_hr")
                {
                    failures.push(format!("+{extra} ro {readonly} {id}: possible_hr shown {g}"));
                }
            }
            let plain: Vec<String> = listed.keys().cloned().collect();
            for hr in [json!(true), json!(false), Value::Null] {
                let got: Vec<String> = list_by_id_with(&mut d, &json!({"limit": 200, "possible_hr": hr}));
                if got != plain {
                    failures.push(format!(
                        "+{extra} ro {readonly}: possible_hr {hr} lists {got:?}, no filter {plain:?}"
                    ));
                }
            }
            // near miss: a value of another type is still refused, as for every boolean argument
            match d.call("documents.list", &json!({"possible_hr": "yes"})) {
                Err(e) if e.code == ErrorCode::InvalidRequest => {}
                other => failures.push(format!("+{extra} ro {readonly}: possible_hr \"yes\": {other:?}")),
            }
        }
    }
    assert!(
        failures.is_empty(),
        "{} failures:\n{}",
        failures.len(),
        failures.join("\n")
    );
}

fn list_by_id_with(d: &mut Dispatcher, args: &Value) -> Vec<String> {
    let l = d.call("documents.list", args).unwrap();
    let mut v: Vec<String> = l["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i["doc_id"].as_str().unwrap().to_string())
        .collect();
    v.sort();
    v
}
