//! LG-1 (lease-golden, the 12-23 daily): `tks agent next --docs D` must only ever lease and print items of D. Class
//! `next --docs D answers items of D only`: two answerers with disjoint document sets, six document kinds (mail, ticket, meeting,
//! design, chat, a table document), interleaved `next` calls with nothing answered between them (so each answerer holds a lease on
//! every document it touched), a revision of a leased document, and unrelated documents added mid-run (corpus growth). Before LG-1 a
//! `next --docs D` printed every item the answerer held, of any document, as a PROMPT line. Near misses: `next` without `--docs`
//! still serves every document; `--docs D` on a document the answerer holds prints that held item again; a third answerer asking for
//! a leased document gets nothing of another document (and that document's step only when it is free). The server side:
//! `tasks.next` with `doc_ids` and the links kind serves no links item of another document.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::too_many_lines
)] // class tests: a test fails by panicking

use std::collections::{BTreeMap, BTreeSet};

use crate::client::L1;
use crate::drain::EXTRACTION_KINDS;
use crate::pull::Pull;
use serde_json::{Value, json};

/// Invented people and places; years 2029-2031.
const NAMES: [&str; 6] = [
    "Ilse Brandvold",
    "Teodor Quill",
    "Marisol Ekwueme",
    "Bram Okonkwo",
    "Saskia Varn",
    "Otto Lindqvist",
];
const PLACES: [&str; 6] = [
    "Kestrel yard",
    "Umber depot",
    "Juniper wharf",
    "Corvid annex",
    "Basalt lab",
    "Tamarind hall",
];

/// Document `v` of kind `kind`: its external key, day, fidelity and text (three paragraphs, so a document has more than one chunk
/// after categorization; only the first step is ever leased here).
fn doc(kind: &str, v: usize) -> (String, String, &'static str, String) {
    let year = 2029 + (v % 3);
    let day = format!("{year}-{:02}-{:02}", 1 + (v % 11), 1 + (v % 27));
    let (who, place) = (NAMES[v % NAMES.len()], PLACES[(v + 2) % PLACES.len()]);
    let body = format!(
        "{who} will move the spare pumps to the {place} by {day}.\n\nThe {place} audit is blocked until the crane permit arrives.\n\n\
         We decided to keep the night shift at the {place} for wave {v}.\n"
    );
    let (head, fid) = match kind {
        "mail" => (
            format!(
                "Source: email\nSubject: RE: pumps {v}\nFrom: {who} <p{v}@example.invalid>\nDate: {day}\n"
            ),
            "RAW_TRANSCRIPT",
        ),
        "ticket" => (
            format!(
                "Source: ticket\nSubject: Ticket {v}: pump move\nFrom: user{v} (requester: user{v})\nDate: {day}\n"
            ),
            "RAW_TRANSCRIPT",
        ),
        "meeting" => (
            format!("Source: meeting-summary\nSubject: Pump weekly {v}\nDate: {day}\n\nAttendees: {who}\n"),
            "STT_SUMMARY",
        ),
        "design" => (
            format!("# Pump layout design {v}\n\nAuthor: {who}\nDate: {day}\n"),
            "DESIGN_DOC",
        ),
        "chat" => (
            format!(
                "Source: slack\nSubject: #pumps-{v}: thread\nFrom: {who} <p{v}@example.invalid>\nDate: {day}\nChannel: #pumps-{v}\n"
            ),
            "RAW_TRANSCRIPT",
        ),
        _ => (
            format!(
                "# Pump moves {v}\n\nDate: {day}\n\n| pump | owner | place |\n|---|---|---|\n| p1 | {who} | {place} |\n| p2 | {who} | {place} |\n"
            ),
            "DERIVED",
        ),
    };
    (format!("lg-{kind}-{v}"), day, fid, format!("{head}\n{body}"))
}

const KINDS: [&str; 6] = ["mail", "ticket", "meeting", "design", "chat", "table"];

fn put(l1: &L1, kind: &str, v: usize, rev: usize) -> String {
    let (key, day, fid, mut text) = doc(kind, v);
    if rev > 0 {
        text.push_str(&format!(
            "\nRevision {rev}: the crane permit for wave {v} was filed.\n"
        ));
    }
    let r = l1
        .call(
            "documents.put",
            &json!({"external_key": key, "text": text, "date": day, "fidelity": fid, "idempotency_key": format!("put-{key}-{rev}")}),
        )
        .unwrap();
    r["doc_id"]
        .as_str()
        .or_else(|| r["document"]["doc_id"].as_str())
        .unwrap_or_else(|| panic!("no doc_id in {r}"))
        .to_string()
}

fn pull<'a>(l1: &'a L1, dir: &std::path::Path, who: &str, docs: &[String]) -> Pull<'a> {
    let d = dir.join(who);
    std::fs::create_dir_all(&d).unwrap();
    Pull::new(
        l1,
        who,
        d,
        docs.to_vec(),
        vec![],
        600,
        Some(EXTRACTION_KINDS.iter().map(|s| (*s).to_string()).collect()),
    )
    .unwrap()
}

fn docs_of(res: &Value) -> Vec<String> {
    res["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i["doc_id"].as_str().unwrap_or_default().to_string())
        .collect()
}

/// Every live lease of the workspace: work item -> (worker, document).
fn leases(l1: &L1, ids: &BTreeSet<String>) -> BTreeMap<String, (String, String)> {
    let mut out = BTreeMap::new();
    for wid in ids {
        let w = l1.call("tasks.get", &json!({"work_item_id": wid})).unwrap()["work_item"].clone();
        if w["state"] == "leased" {
            out.insert(
                wid.clone(),
                (
                    w["lease"]["worker_id"].as_str().unwrap_or_default().to_string(),
                    w["doc_id"].as_str().unwrap_or_default().to_string(),
                ),
            );
        }
    }
    out
}

#[test]
fn class_next_docs_leases_items_of_those_docs_only() {
    for (growth, order) in [(0usize, 0usize), (3, 1), (5, 2)] {
        let tmp = tempfile::tempdir().unwrap();
        let tks = tks_sdk::Tks::create(
            tmp.path().join("ws"),
            &tks_sdk::CreateOptions::default(),
            &tks_sdk::OpenOptions::default(),
        )
        .unwrap();
        let l1 = L1::new(Box::new(tks), "inprocess");
        // answerer A: one document of each kind (variant 2k), B: the other one of each kind (variant 2k+1); disjoint
        let mut a_docs = Vec::new();
        let mut b_docs = Vec::new();
        for (k, kind) in KINDS.iter().enumerate() {
            a_docs.push(put(&l1, kind, 2 * k + 10 * order, 0));
            b_docs.push(put(&l1, kind, 2 * k + 1 + 10 * order, 0));
        }
        assert!(
            a_docs.iter().all(|d| !b_docs.contains(d)),
            "the sets are disjoint"
        );
        let (a_id, b_id) = ("lg-answerer-2", "lg-answerer-3");
        let mut a = pull(&l1, tmp.path(), a_id, &[]);
        let mut b = pull(&l1, tmp.path(), b_id, &[]);
        let x_id = "lg-answerer-9";
        let z = put(&l1, "ticket", 90 + order, 0);
        let mut x = pull(&l1, tmp.path(), x_id, std::slice::from_ref(&z));
        let mut seen: BTreeSet<String> = BTreeSet::new();
        let owner = |d: &str| if a_docs.iter().any(|x| x == d) { a_id } else { b_id };
        // interleaved: A, B, A, B ... over the documents, in an order that differs per variant; nothing is answered, so every
        // earlier lease is still held when the next `next --docs D` runs
        for round in 0..(2 * KINDS.len() + 4) {
            let k = (round / 2 + order * (round % 3)) % KINDS.len();
            let (p, mine, id) = if round % 2 == 0 {
                (&mut a, &a_docs, a_id)
            } else {
                (&mut b, &b_docs, b_id)
            };
            let d = mine[k].clone();
            p.doc_ids = vec![d.clone()];
            let res = p.next(5).unwrap();
            let got = docs_of(&res);
            assert!(!got.is_empty(), "round {round}: {id} got nothing for {d}: {res}");
            assert!(
                got.iter().all(|g| *g == d),
                "round {round} (growth {growth}): `next --as {id} --docs {d}` printed items of {got:?}"
            );
            for i in res["items"].as_array().unwrap() {
                seen.insert(i["work_item_id"].as_str().unwrap().to_string());
            }
            if round == 5 {
                // a revision of a document A holds a lease on, and unrelated documents (corpus growth)
                put(&l1, KINDS[k], 2 * k + 10 * order, 1);
                for g in 0..growth {
                    put(&l1, KINDS[g % KINDS.len()], 100 + g, 0);
                }
            }
            // a third answerer asking for this document while it is leased gets no item of another document, and none of this one
            // unless its current step is free (a revision's new step is)
            x.doc_ids = vec![z.clone()];
            let other = x.next(5).unwrap();
            x.doc_ids = vec![d.clone()];
            let other2 = x.next(5).unwrap();
            assert!(
                docs_of(&other2).iter().all(|g| *g == d),
                "round {round}: {x_id} asking for {d} printed {:?} (before: {:?})",
                docs_of(&other2),
                docs_of(&other)
            );
            assert_eq!(
                docs_of(&other),
                vec![z.clone()],
                "round {round}: {x_id} --docs {z}"
            );
        }
        // the server's view: every live lease is on a document of its own answerer's set
        for (wid, (worker, d)) in leases(&l1, &seen) {
            assert_eq!(worker, owner(&d), "{wid} of {d} is leased by {worker}");
        }
        for i in [&a_docs, &b_docs] {
            assert!(i.iter().all(|d| !d.is_empty()));
        }
        // near miss: `--docs D` on a document the answerer holds prints that held item again (same document)
        a.doc_ids = vec![a_docs[0].clone()];
        assert_eq!(docs_of(&a.next(5).unwrap()), vec![a_docs[0].clone()]);
        // near miss: without `--docs` the answerer still gets items of every document it may take (its held ones and new ones)
        let mut c = pull(&l1, tmp.path(), "lg-answerer-4", &[]);
        let free = docs_of(&c.next(10).unwrap());
        assert!(!free.is_empty(), "no selection serves the unleased documents");
    }
}

#[test]
fn class_next_docs_serves_no_links_item_of_another_doc() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("ws");
    let tks = tks_sdk::Tks::create(
        &root,
        &tks_sdk::CreateOptions::default(),
        &tks_sdk::OpenOptions::default(),
    )
    .unwrap();
    let l1 = L1::new(Box::new(tks), "inprocess");
    let mut ids = Vec::new();
    for (k, kind) in KINDS.iter().enumerate() {
        ids.push(put(&l1, kind, 40 + k, 0));
    }
    // a pending links item on every document but the first (as the links plan writes them)
    let db = [root.clone(), root.join("out")]
        .iter()
        .flat_map(|d| {
            std::fs::read_dir(d)
                .into_iter()
                .flatten()
                .flatten()
                .map(|e| e.path())
        })
        .find(|p| p.extension().is_some_and(|x| x == "db"))
        .expect("the workspace database");
    let c = rusqlite::Connection::open(&db).unwrap();
    for (n, d) in ids.iter().enumerate().skip(1) {
        let inputs = json!({"kind": "extract_links", "doc_id": d, "stage": "links", "chunk": "c001", "step": "links:c001", "sentences": ["x"]});
        c.execute(
            "INSERT INTO work_items (work_item_id, kind, state, template_id, template_version, response_schema_id, response_schema_version, \
             inputs, priority, attempts, max_attempts, depends_on, doc_id, state_digest, created_at, updated_at) \
             VALUES (?1,'extract_links','pending','extract_links',1,'ExtractLinksResponse',1,?2,90,0,3,'[]',?3,'x','2030-01-01T00:00:00Z','2030-01-01T00:00:00Z')",
            rusqlite::params![format!("wi_lglinks{n:07}"), inputs.to_string(), d],
        )
        .unwrap();
    }
    drop(c);
    for (variant, kinds) in [
        ("links alone", json!(["extract_links"])),
        (
            "links with the cursor kinds",
            json!(["extract_links", "categorize_document", "extract_chunk"]),
        ),
    ] {
        let r = l1
            .call(
                "tasks.next",
                &json!({"worker": {"id": "lg-links", "kind": "agent"}, "kinds": kinds, "max_items": 5, "doc_ids": [ids[0]],
                        "idempotency_key": format!("lg-links-{}", variant.replace(' ', "-"))}),
            )
            .unwrap_or_else(|e| panic!("{variant}: {e:?}"));
        let got = docs_of(&r);
        assert!(
            got.iter().all(|g| *g == ids[0]),
            "{variant}: tasks.next --doc_ids [{}] served {got:?}",
            ids[0]
        );
    }
    // near miss: `exclude_doc_ids` naming every links document serves none of them
    let r = l1
        .call(
            "tasks.next",
            &json!({"worker": {"id": "lg-links2", "kind": "agent"}, "kinds": ["extract_links"], "max_items": 5,
                    "exclude_doc_ids": ids[1..], "idempotency_key": "lg-links-ex"}),
        )
        .unwrap();
    assert_eq!(docs_of(&r), Vec::<String>::new());
}
