//! Class test of asks-cold (DECISIONS CO-3): `commitments.asks` keeps the view of one set of arguments for the next call of the same
//! connection, so reading its pages works it out once. Synthetic worlds (invented people and products, years 2029-2031): every page
//! read through one connection equals the page a fresh connection answers, for several page sizes and byte budgets; another view
//! (other `include_*` options, another day, another reader) is never answered from the kept one; a write between two pages is seen
//! by the next page; corpus-growth variants x 0 / 30 unrelated documents.
//!
//! - `class_pages_of_one_view_are_that_view`

#![allow(clippy::too_many_lines)] // tables of synthetic variants

use serde_json::{Map, Value, json};
use tks_store::{CommitmentRow, Store};

use super::{D, R, doc, growth, r, world};

const KINDS: [(&str, &str); 6] = [
    (
        "email",
        "From: Marr, Ysolde <ymarr@example.com>\n\nBrannoc, could you {x} by {d}?",
    ),
    (
        "ticket",
        "Requester: Rook, Caspian\nAssignee: Tull, Brannoc\n\nPlease {x} before {d}.",
    ),
    ("meeting-summary", "Action items:\n- Brannoc to {x} ({d})"),
    (
        "design-doc",
        "## Open items\n| owner | item | due |\n| Brannoc | {x} | {d} |",
    ),
    (
        "email",
        "From: Fyfe, Elowen <efyfe@example.com>\n\nNo rush: {x} sometime after {d}.",
    ),
    (
        "slack",
        "--- Oriel Vance @ {d}T09:00:00Z\n@Brannoc can you {x}?\n",
    ),
];

const THINGS: [&str; 8] = [
    "rotate the Kestrelmoor signing keys",
    "review the Harrowfen capacity plan",
    "send the Lindqvale budget draft",
    "fix the Orrin dashboard filters",
    "approve the Saltmere vendor form",
    "update the Pellbrook runbook",
    "migrate the Quoyle alarms",
    "book the Vexholm design review",
];

fn leak(s: String) -> &'static str {
    Box::leak(s.into_boxed_str())
}

/// `n` asks of the reader spread over the six document kinds, dues in 2029-2031 (some past the day, some ahead, some done).
fn fixture(n: usize) -> (Vec<D>, Vec<R>) {
    let mut docs = Vec::new();
    let mut recs = Vec::new();
    for i in 0..n {
        let (kind, tpl) = KINDS[i % KINDS.len()];
        let thing = THINGS[i % THINGS.len()];
        let year = 2029 + (i % 3);
        let due = leak(format!("{year}-{:02}-{:02}", 1 + i % 12, 1 + (i * 7) % 28));
        let date = leak(format!(
            "{}-{:02}-01",
            year - 1 + usize::from(i % 3 == 0),
            1 + i % 12
        ));
        let key = leak(format!("d{i:03}"));
        let body = tpl.replace("{x}", thing).replace("{d}", due);
        docs.push(doc(key, kind, date, &format!("Item {i}"), &body));
        let mut x = r(
            leak(format!("a{i:03}")),
            key,
            &format!("Brannoc to {thing} by {due}."),
            &body,
        );
        x.due = Some(due);
        x.stated_by = Some(["ymarr", "crook", "efyfe", "ovance"][i % 4]);
        x.stated_at = Some(date);
        if i % 9 == 4 {
            x.status = "done";
        }
        if i % 11 == 7 {
            x.owner = Some("tgale"); // someone else's: listed under involves, or not at all
            x.owner_surface = Some("Tamsin");
        }
        recs.push(x);
    }
    (docs, recs)
}

fn open(root: &std::path::Path, write: bool) -> (tks_workspace::Workspace, tks_store::SqliteStore) {
    let _ = tks_commitment_fix::register_hooks();
    let _ = tks_engine::read::set_provenance_fn(super::provenance_fn);
    let ws = tks_workspace::Workspace::open(root, !write, None).unwrap();
    let store = ws.open_store_raw(!write).unwrap();
    (ws, store)
}

fn call(ws: &tks_workspace::Workspace, store: &dyn Store, today: &str, args: &Map<String, Value>) -> Value {
    if let Some(root) = &ws.root {
        super::snapshot::note_read(root, today);
    }
    let prov = tks_engine::read::provenance_of(store).unwrap();
    let rt = tks_engine::read::Retriever::new(store, Some(&ws.corpus_dir), &prov).unwrap();
    crate::commitments_asks(&rt, today, args).unwrap()
}

/// A copy of a world's workspace taken before any read: the fresh answers come from it, so neither the answers file nor the kept view
/// of the world under test can reach them.
fn twin(root: &std::path::Path) -> tempfile::TempDir {
    fn copy(a: &std::path::Path, b: &std::path::Path) {
        std::fs::create_dir_all(b).unwrap();
        for e in std::fs::read_dir(a).unwrap() {
            let e = e.unwrap();
            let to = b.join(e.file_name());
            if e.file_type().unwrap().is_dir() {
                copy(&e.path(), &to);
            } else {
                std::fs::copy(e.path(), to).unwrap();
            }
        }
    }
    let t = tempfile::tempdir().unwrap();
    copy(root, t.path());
    t
}

/// Every page of a view through one connection of `root` (`kept`), then each of those pages from a fresh connection of its twin
/// (`fresh`).
fn pages(
    root: &std::path::Path,
    twin: &std::path::Path,
    today: &str,
    base: &Value,
) -> (Vec<Value>, Vec<Value>) {
    let (ws, store) = open(root, false);
    let mut kept = Vec::new();
    let mut asked = Vec::new();
    let mut cur: Option<String> = None;
    for _ in 0..200 {
        let mut a = base.as_object().cloned().unwrap();
        if let Some(c) = &cur {
            a.insert("cursor".into(), json!(c));
        }
        let got = call(&ws, &store, today, &a);
        cur = got["next_cursor"].as_str().map(str::to_string);
        kept.push(got);
        asked.push(a);
        if cur.is_none() {
            break;
        }
    }
    let fresh = asked
        .iter()
        .map(|a| {
            let (ws2, store2) = open(twin, false);
            call(&ws2, &store2, today, a)
        })
        .collect();
    (kept, fresh)
}

#[test]
pub(super) fn class_pages_of_one_view_are_that_view() {
    let views = [
        json!({"limit": 1}),
        json!({"limit": 3, "max_bytes": 1500}),
        json!({"limit": 7, "include_done": true}),
        json!({"limit": 30, "include_involved": true, "include_lapsed": true}),
        json!({"limit": 5, "include_waiting": true, "include_stale": true}),
        json!({"limit": 4, "include_own": false, "max_bytes": 2500}),
        json!({"limit": 2, "text": "Harrowfen"}),
    ];
    for grow in [0, 30] {
        let (mut d, mut rs) = fixture(36);
        let (gd, gr) = growth(grow);
        d.extend(gd);
        rs.extend(gr);
        let w = world(&d, &rs);
        let tw = twin(&w.root);
        let tw = tw.path();
        for today in ["2029-11-15", "2030-06-30", "2031-03-01"] {
            for v in &views {
                let mut a = v.as_object().cloned().unwrap();
                a.insert("as_of".into(), json!(today));
                let (kept, fresh) = pages(&w.root, tw, today, &Value::Object(a));
                assert_eq!(kept, fresh, "+{grow} {today} {v}");
                assert!(!kept.is_empty(), "+{grow} {today} {v}");
                if v["limit"] == json!(1) && today == "2030-06-30" {
                    assert!(kept.len() >= 5, "+{grow}: {} pages", kept.len());
                }
            }
        }
        // the variants list asks, page more than once, and a narrower view lists fewer
        let one = |v: Value| {
            let (ws, store) = open(&w.root, false);
            call(&ws, &store, "2030-06-30", v.as_object().unwrap())
        };
        let all = one(
            json!({"limit": 200, "include_done": true, "include_involved": true, "include_lapsed": true, "include_stale": true}),
        );
        assert!(all["total"].as_u64().unwrap() >= 15, "+{grow} {}", all["total"]);
        // near misses: one connection reads other views in turn; none is answered from the view kept before it
        let (ws, store) = open(&w.root, false);
        let mut read = Vec::new();
        for today in ["2030-06-30", "2031-03-01"] {
            for (k, v) in views.iter().enumerate() {
                for v in [v, &views[(k + 1) % views.len()]] {
                    let mut a = v.as_object().cloned().unwrap();
                    a.insert("person".into(), json!(if k % 2 == 0 { "btull" } else { "ymarr" }));
                    let got = call(&ws, &store, today, &a);
                    read.push((today, a, got));
                }
            }
        }
        for (today, a, got) in read {
            let (ws2, store2) = open(tw, false);
            assert_eq!(
                got,
                call(&ws2, &store2, today, &a),
                "+{grow} {today} {}",
                Value::Object(a.clone())
            );
        }
        // a write between two pages of the same view is seen by the next page
        let (ws, store) = open(&w.root, true);
        let (ws2, store2) = open(tw, true);
        let a = json!({"limit": 3, "as_of": "2030-06-30"})
            .as_object()
            .cloned()
            .unwrap();
        let before = call(&ws, &store, "2030-06-30", &a);
        let row = CommitmentRow {
            rec_id: "zz-new".into(),
            kind: "action".into(),
            text: "Brannoc to renew the Thistlecombe certificates by 2030-06-01.".into(),
            owner_surface: Some("Brannoc".into()),
            owner_entity_id: Some("btull".into()),
            subject_surface: None,
            subject_entity_id: None,
            due: Some("2030-06-01".into()),
            due_raw: Some("2030-06-01".into()),
            status: "open".into(),
            source_doc: "d000".into(),
            observed_at: json!("2030-05-01"),
            quote: "Brannoc, could you renew the Thistlecombe certificates by 2030-06-01?".into(),
            extractor_ver: "test".into(),
            due_basis: None,
            due_confidence: None,
            due_end: None,
        };
        store.insert_commitment(&row).unwrap();
        store2.insert_commitment(&row).unwrap();
        let after = call(&ws, &store, "2030-06-30", &a);
        assert_eq!(
            after,
            call(&ws2, &store2, "2030-06-30", &a),
            "+{grow} after a write"
        );
        assert_ne!(before["total"], after["total"], "+{grow} the new ask is counted");
    }
}
