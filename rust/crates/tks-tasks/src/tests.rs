//! Tests of the work-item protocol, ported from `tests/test_tasks.py` (synthetic lease-review documents, a settable clock, a temp
//! workspace) plus unit tests of the pieces under it (step identity, coverage proof, terms, the state files).

use crate::config::PassConfig;
use crate::facade::TasksFacade;
use crate::session::{Env, Session};
use crate::submit::submit as passes_submit;
use crate::validate::paragraph_count;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;
use tks_core::ErrorCode;
use tks_store::{OpenMode, SqliteStore, Store};
use tks_workspace::{Clock, SettableClock, Workspace, WorkspacePolicies, parse_iso};

fn pad() -> String {
    "The inspection covered the roof, the stairwell and the basement storage rooms. ".repeat(7)
}

fn lease_text() -> String {
    format!(
        "LEASE ADDENDUM REVIEW\n\nMeeting notes for the Harbor Lofts lease review. HVAC means heating, ventilation and air conditioning in this document.\n\n## Repairs\n\nLandlord Dana will repair the north window by 2026-05-01. We decided to renew the lease for one year.\n\n{}\n\nThe HVAC filter swap is blocked until the vendor sends the part.\n\n## Parking schedule\n\n| bay | tenant | action |\n|---|---|---|\n| bay 1 | Pim | repaint lines |\n| bay 2 | Greta | replace sign |\n| bay 3 | Lee | fix gate |\n| bay 4 | Sam | none needed |\n| bay 5 | Ana | clear drain |\n",
        pad()
    )
}

const ROOF: &str = "Roof survey notes.\n\nOwner Kim will inspect the roof by 2026-06-01. We decided to postpone the repaint.\n";
const QUOTES: [(&str, &str, &str, Option<&str>); 7] = [
    (
        "Landlord Dana will repair the north window by 2026-05-01",
        "action",
        "Dana repairs the north window",
        Some("Dana"),
    ),
    (
        "We decided to renew the lease for one year",
        "decision",
        "Renew the lease for one year",
        None,
    ),
    (
        "The HVAC filter swap is blocked until the vendor sends the part",
        "blocker",
        "HVAC filter swap blocked on vendor part",
        None,
    ),
    (
        "| bay 1 | Pim | repaint lines |",
        "action",
        "Pim repaints the bay lines",
        Some("Pim"),
    ),
    (
        "| bay 2 | Greta | replace sign |",
        "action",
        "Greta replaces the bay sign",
        Some("Greta"),
    ),
    (
        "| bay 3 | Lee | fix gate |",
        "action",
        "Lee fixes the gate",
        Some("Lee"),
    ),
    (
        "| bay 5 | Ana | clear drain |",
        "action",
        "Ana clears the drain",
        Some("Ana"),
    ),
];

fn pass1() -> Value {
    json!({
        "category": "lease review meeting notes", "category_type": "meeting_notes",
        "purpose": "Records repair actions and parking jobs from a lease review.",
        "topics": [{"name": "repairs", "chunks": ["c001", "c002"]}, {"name": "parking", "chunks": ["c003"]}],
        "key_terms": [{
            "term": "HVAC", "kind_guess": "concept", "definition": "heating, ventilation and air conditioning",
            "definition_form": "explicit", "expansion": "heating, ventilation and air conditioning",
            "quote": "HVAC means heating, ventilation and air conditioning in this document",
        }],
        "expected_item_kinds": [{"kind": "actions", "min": 3, "max": 6}, {"kind": "decisions", "min": 1, "max": 2}],
        "reading_notes": "Table rows are one job per tenant.", "suggested_chunking": [],
    })
}

fn bad() -> Value {
    json!({"facts": [], "records": [{"kind": "action", "text": "x", "owner": null, "due": null, "status": "open",
                                     "quote": "text that is not in the chunk"}], "new_terms": []})
}

fn cfg() -> PassConfig {
    PassConfig {
        chunk_target: 500,
        chunk_hard_max: 1000,
        min_chunk: 120,
        table_row_group: 3,
        relations: 0, // the passes 1-3 fixtures; the relations step has its own tests (`relations.rs`)
        review: 1,    // the fixtures walk the review step (off by default since XF-7)
        ..PassConfig::default()
    }
}

fn walk(dir: &Path, root: &Path, out: &mut BTreeMap<String, Vec<u8>>) {
    if let Ok(rd) = std::fs::read_dir(dir) {
        for e in rd.flatten() {
            let p = e.path();
            if p.is_dir() {
                walk(&p, root, out);
            } else if let Ok(b) = std::fs::read(&p) {
                out.insert(p.strip_prefix(root).unwrap_or(&p).display().to_string(), b);
            }
        }
    }
}

struct Fx {
    _tmp: tempfile::TempDir,
    root: std::path::PathBuf,
    ws: Workspace,
    clock: SettableClock,
    store: SqliteStore,
}

impl Fx {
    fn new() -> Self {
        Self::with_policies(WorkspacePolicies::default())
    }

    fn with_policies(policies: WorkspacePolicies) -> Self {
        let tmp = tempfile::tempdir().expect("tempdir");
        let root = tmp.path().to_path_buf();
        let corpus = root.join("corpus");
        std::fs::create_dir_all(corpus.join("docs")).expect("docs dir");
        std::fs::write(corpus.join("docs").join("lease.md"), lease_text()).expect("doc");
        std::fs::write(
            corpus.join("manifest.json"),
            json!({"lease": {"file": "lease.md", "type": "NOTE", "date": "2026-04-20"}}).to_string(),
        )
        .expect("manifest");
        let clock = SettableClock::at(parse_iso("2026-12-09T09:00:00Z").expect("start"));
        let mut ws = Workspace::at(root.join("t.db"), &corpus, Some(root.clone()), Some("corpus"));
        ws.policies = policies;
        let ws = ws.with_clock(Arc::new(clock.clone()));
        let store = SqliteStore::open(&ws.db_path, OpenMode::ReadWrite, &ws.now_iso()).expect("store");
        store
            .add_entity("dana", "Person", "Dana", &["Dana".into(), "Landlord Dana".into()])
            .expect("entity");
        store
            .add_entity("lofts", "Project", "Harbor Lofts", &["Harbor Lofts".into()])
            .expect("entity");
        Self {
            _tmp: tmp,
            root,
            ws,
            clock,
            store,
        }
    }

    fn corpus(&self) -> std::path::PathBuf {
        self.root.join("corpus")
    }

    fn f(&self) -> TasksFacade<'_> {
        let mut f = TasksFacade::new(&self.store, &self.ws);
        f.cfg = cfg();
        f
    }

    fn add_second_document(&self) {
        std::fs::write(self.corpus().join("docs").join("roof.md"), ROOF).expect("doc");
        std::fs::write(
            self.corpus().join("manifest.json"),
            json!({
                "lease": {"file": "lease.md", "type": "NOTE", "date": "2026-04-20"},
                "roof": {"file": "roof.md", "type": "NOTE", "date": "2026-05-20"},
            })
            .to_string(),
        )
        .expect("manifest");
    }

    fn next(&self, worker: &str) -> Value {
        self.f()
            .next(&json!(worker), None, None, 1, None, None)
            .expect("next")
    }

    fn next_with(
        &self,
        worker: &str,
        kinds: &[&str],
        key: Option<&str>,
        lease_seconds: Option<i64>,
    ) -> Value {
        let kinds: Vec<String> = kinds.iter().map(|s| (*s).to_string()).collect();
        self.f()
            .next(
                &json!(worker),
                if kinds.is_empty() { None } else { Some(&kinds) },
                None,
                1,
                lease_seconds,
                key,
            )
            .expect("next")
    }

    fn submit(&self, item: &Value, response: &Value) -> Result<Value, tks_core::Error> {
        self.f().submit(
            item["work_item_id"].as_str().unwrap_or_default(),
            item["lease"]["lease_id"].as_str().unwrap_or_default(),
            response,
            None,
            None,
            None,
        )
    }

    fn submit_keyed(&self, item: &Value, response: &Value, key: &str) -> Result<Value, tks_core::Error> {
        self.f().submit(
            item["work_item_id"].as_str().unwrap_or_default(),
            item["lease"]["lease_id"].as_str().unwrap_or_default(),
            response,
            Some(key),
            None,
            None,
        )
    }

    fn rows(&self, table: &str) -> Vec<Value> {
        self.store
            .query(&format!("SELECT * FROM {table} ORDER BY 1, 2"), &[])
            .expect("rows")
            .into_iter()
            .map(Value::Object)
            .collect()
    }

    fn sess(&self) -> Session<'_> {
        let (meta, text) = Env { ws: &self.ws }.doc("lease").expect("doc");
        Session::new(
            "lease",
            meta,
            text,
            &self.store,
            &self.ws.passes_base(),
            cfg(),
            true,
        )
    }

    fn advance(&self, s: i64) {
        self.clock.advance(s);
    }

    /// Everything the protocol owns: the three tables and every byte under `passes/`.
    fn snapshot(&self) -> Value {
        let mut tree = BTreeMap::new();
        walk(&self.ws.passes_base(), &self.ws.passes_base(), &mut tree);
        let files: BTreeMap<String, String> = tree
            .into_iter()
            .map(|(k, v)| (k, tks_store::sha256_hex(&v)))
            .collect();
        json!({
            "work_items": self.rows("work_items"), "leases": self.rows("leases"), "work_item_responses": self.rows("work_item_responses"),
            "passes": files,
        })
    }

    /// `respond(sess, chunk, stage)`: a record for every known quote in this chunk (and not given before).
    fn respond(&self, chunk_id: &str, stage: &str) -> Value {
        let s = self.sess();
        let chunk = s.chunk(chunk_id).expect("chunk");
        let text = s.ctext(&chunk);
        let mut seen: Vec<String> = Vec::new();
        for cid in s.done("pass2").expect("done") {
            let r = s.load_resp("pass2", &cid).expect("resp");
            for rec in r["response"]["records"].as_array().cloned().unwrap_or_default() {
                seen.push(rec["quote"].as_str().unwrap_or_default().to_string());
            }
        }
        let mut recs = Vec::new();
        for (q, kind, body, owner) in QUOTES {
            if text.contains(q) && !seen.iter().any(|x| x == q) {
                let due = if kind == "action" && q.starts_with("Landlord") {
                    json!("2026-05-01")
                } else {
                    Value::Null
                };
                recs.push(json!({"kind": kind, "text": body, "owner": owner, "due": due, "due_raw": null, "status": "open", "quote": q, "subject": null}));
            }
        }
        let mut out = json!({
            "facts": [], "records": if stage == "pass2" { Value::Array(recs) } else { json!([]) }, "entities": [],
            "new_terms": [], "unresolved_mentions": [],
        });
        if stage == "pass3" && chunk.kind == "table" {
            let no_item: Vec<Value> = chunk
                .rows
                .iter()
                .filter(|r| s.sl(r.start, r.end).contains("none needed"))
                .map(|r| json!({"row": r.n, "reason": "nothing to do for this bay"}))
                .collect();
            out["no_item"] = Value::Array(no_item);
        }
        let has_items = ["facts", "records", "entities", "new_terms", "no_item"]
            .iter()
            .any(|k| {
                out.get(*k)
                    .and_then(Value::as_array)
                    .is_some_and(|a| !a.is_empty())
            });
        if !has_items {
            out["nothing_missing"] = json!(true);
            if chunk.kind == "table" {
                out["rows_checked"] = json!(chunk.rows.iter().map(|r| r.n).collect::<Vec<_>>());
            } else {
                out["paragraphs_checked"] = json!(paragraph_count(&s, &chunk));
            }
        }
        out
    }

    /// A valid answer for a leased item (pass 1 / 2 / 3 of the lease-review document).
    fn answer_for(&self, item: &Value) -> Value {
        let inputs = &item["inputs"];
        if inputs["stage"] == "pass1" {
            return pass1();
        }
        let cid = inputs["chunk"].as_str().unwrap_or_default();
        let stage = inputs["stage"].as_str().unwrap_or_default();
        let mut out = self.respond(cid, stage);
        if stage == "pass3" {
            let s = self.sess();
            let chunk = s.chunk(cid).expect("chunk");
            if chunk.kind == "table" {
                out["rows_checked"] = json!(chunk.rows.iter().map(|r| r.n).collect::<Vec<_>>());
            } else {
                out["paragraphs_checked"] = json!(paragraph_count(&s, &chunk));
            }
        }
        out
    }
}

fn first_item(v: &Value) -> Value {
    v["items"][0].clone()
}

fn code_of(r: Result<Value, tks_core::Error>) -> ErrorCode {
    r.expect_err("an error was expected").code
}

// ---------------------------------------------------------------------------------------------------------------------
// exclusive ownership
// ---------------------------------------------------------------------------------------------------------------------
#[test]
fn two_workers_cannot_take_the_same_item() {
    let fx = Fx::new();
    let a = fx.next("w1");
    assert_eq!(a["items"].as_array().map(Vec::len), Some(1));
    assert_eq!(a["items"][0]["kind"], "categorize_document");
    assert_eq!(a["items"][0]["state"], "leased");
    let b = fx.next("w2"); // one document, its only step is leased
    assert_eq!(
        (b["items"].clone(), b["empty_reason"].clone()),
        (json!([]), json!("all_leased"))
    );
    // two documents: each worker gets a different item
    fx.add_second_document();
    let b = fx.next("w2");
    assert_eq!(b["items"].as_array().map(Vec::len), Some(1));
    assert_ne!(b["items"][0]["work_item_id"], a["items"][0]["work_item_id"]);
    let mut docs = [
        a["items"][0]["doc_id"].as_str().unwrap_or_default(),
        b["items"][0]["doc_id"].as_str().unwrap_or_default(),
    ];
    docs.sort_unstable();
    assert_eq!(docs, ["lease", "roof"]);
    assert_eq!(fx.next("w3")["empty_reason"], "all_leased");
}

#[test]
fn a_second_connection_sees_the_first_workers_lease() {
    let fx = Fx::new();
    let a = first_item(&fx.next("w1"));
    let other =
        SqliteStore::open(&fx.ws.db_path, OpenMode::ReadWrite, &fx.ws.now_iso()).expect("second connection");
    let mut f = TasksFacade::new(&other, &fx.ws);
    f.cfg = cfg();
    let b = f.next(&json!("w2"), None, None, 1, None, None).expect("next");
    assert_eq!(
        (b["items"].clone(), b["empty_reason"].clone()),
        (json!([]), json!("all_leased"))
    );
    fx.advance(fx.ws.policies.lease.default_seconds + 1);
    let c = first_item(&f.next(&json!("w2"), None, None, 1, None, None).expect("next"));
    assert_eq!(
        (c["work_item_id"].clone(), c["attempts"].clone()),
        (a["work_item_id"].clone(), json!(1))
    );
}

#[test]
fn the_database_itself_refuses_a_second_active_lease() {
    let fx = Fx::new();
    let a = first_item(&fx.next("w1"));
    let r = fx.store.execute(
        "INSERT INTO leases (lease_id, work_item_id, worker_id, worker_kind, acquired_at, expires_at, extensions) \
         VALUES ('lse_0000000000000000', ?, 'w2', 'script', '2026-12-09T09:00:00Z', '2026-12-09T10:00:00Z', 0)",
        &[a["work_item_id"].clone()],
    );
    assert!(r.is_err());
}

#[test]
fn item_ids_are_deterministic_and_replanning_creates_nothing() {
    let fx = Fx::new();
    let p1 = fx.f().plan(None, None, None).expect("plan");
    assert_eq!(
        (
            p1["created"].clone(),
            p1["existing"].clone(),
            p1["by_kind"]["categorize_document"].clone()
        ),
        (json!(1), json!(0), json!(1))
    );
    let id = p1["work_item_ids"][0].as_str().expect("id").to_string();
    assert!(
        id.starts_with("wi_") && id.len() == 19 && id[3..].chars().all(|c| c.is_ascii_hexdigit()),
        "{id}"
    );
    let p2 = fx.f().plan(None, None, None).expect("plan");
    assert_eq!(
        (
            p2["created"].clone(),
            p2["existing"].clone(),
            p2["work_item_ids"].clone()
        ),
        (json!(0), json!(1), p1["work_item_ids"].clone())
    );
    assert_eq!(fx.next("w1")["items"][0]["work_item_id"], json!(id));
    assert_eq!(fx.rows("work_items").len(), 1);
}

#[test]
fn a_worker_holds_at_most_ten_leases() {
    let fx = Fx::new();
    let mut man = serde_json::Map::new();
    for i in 0..10 {
        std::fs::write(
            fx.corpus().join("docs").join(format!("d{i}.md")),
            format!("Notes {i}.\n\nMax {i} will check the gate by 2026-06-01.\n"),
        )
        .expect("doc");
        man.insert(
            format!("d{i}"),
            json!({"file": format!("d{i}.md"), "type": "NOTE", "date": "2026-05-20"}),
        );
    }
    std::fs::write(fx.corpus().join("manifest.json"), Value::Object(man).to_string()).expect("manifest");
    let got = fx
        .f()
        .next(&json!("greedy"), None, None, 10, None, None)
        .expect("next");
    assert_eq!(got["items"].as_array().map(Vec::len), Some(10));
    let e = fx
        .f()
        .next(&json!("greedy"), None, None, 1, None, None)
        .expect_err("limit");
    assert_eq!(
        (e.code, e.code.http_status(), e.retryable),
        (ErrorCode::WorkerLimit, 429, true)
    );
}

// ---------------------------------------------------------------------------------------------------------------------
// expiry
// ---------------------------------------------------------------------------------------------------------------------
#[test]
fn a_worker_killed_before_submit_loses_the_lease_and_the_item_returns_with_attempt_plus_one() {
    let fx = Fx::new();
    let a = first_item(&fx.next_with("w1", &[], None, Some(60)));
    assert_eq!(a["attempts"], 0);
    fx.advance(59);
    assert_eq!(fx.next("w2")["empty_reason"], "all_leased"); // still held
    fx.advance(1); // expires_at reached: the lease lapsed
    let b = first_item(&fx.next("w2"));
    assert_eq!(b["work_item_id"], a["work_item_id"]);
    assert_eq!(
        (b["attempts"].clone(), b["lease"]["worker_id"].clone()),
        (json!(1), json!("w2"))
    );
    assert_ne!(b["lease"]["lease_id"], a["lease"]["lease_id"]);
    let old = fx
        .store
        .query(
            "SELECT * FROM leases WHERE lease_id=?",
            &[a["lease"]["lease_id"].clone()],
        )
        .expect("lease");
    assert_eq!(
        (old[0]["release_reason"].clone(), old[0]["released_at"].clone()),
        (json!("expired"), json!("2026-12-09T09:01:00Z"))
    );
}

#[test]
fn late_submit_is_refused_and_changes_nothing() {
    let fx = Fx::new();
    let a = first_item(&fx.next_with("w1", &[], None, Some(60)));
    fx.advance(61);
    // the lapse itself (not the refusal) returns the item to the pool: let the first call after the lapse do that
    let _ = fx.f().status(None);
    let before = fx.snapshot();
    let e = fx.submit(&a, &pass1()).expect_err("expired");
    assert_eq!((e.code, e.code.http_status()), (ErrorCode::LeaseExpired, 409));
    let after = fx.snapshot();
    assert_eq!(
        after["passes"], before["passes"],
        "a refused submit wrote passes state"
    );
    assert_eq!(after["work_item_responses"], json!([]));
    assert!(fx.sess().pass1().is_none(), "the step was stored");
    assert_eq!(fx.rows("work_items")[0]["state"], "pending");
    let again = fx.snapshot();
    assert!(fx.submit(&a, &pass1()).is_err());
    assert_eq!(fx.snapshot(), again);
}

#[test]
fn a_late_submit_after_somebody_else_took_over_is_refused_and_the_new_lease_stands() {
    let fx = Fx::new();
    let a = first_item(&fx.next_with("w1", &[], None, Some(60)));
    fx.advance(61);
    let b = first_item(&fx.next("w2"));
    assert_eq!(
        fx.submit(&a, &pass1()).expect_err("expired").code,
        ErrorCode::LeaseExpired
    );
    assert_eq!(fx.submit(&b, &pass1()).expect("accepted")["accepted"], true);
}

#[test]
fn heartbeat_extends_the_lease() {
    let fx = Fx::new();
    let a = first_item(&fx.next_with("w1", &[], None, Some(60)));
    fx.advance(50);
    let hb = fx
        .f()
        .heartbeat(
            a["work_item_id"].as_str().unwrap_or_default(),
            a["lease"]["lease_id"].as_str().unwrap_or_default(),
            Some(60),
            None,
        )
        .expect("heartbeat");
    assert_eq!(
        (
            hb["lease"]["extensions"].clone(),
            hb["lease"]["expires_at"].clone(),
            hb["lease"]["heartbeat_at"].clone()
        ),
        (
            json!(1),
            json!("2026-12-09T09:01:50Z"),
            json!("2026-12-09T09:00:50Z")
        )
    );
    assert_eq!(hb["receipt"]["replayed"], false);
    fx.advance(50); // 100 s after the lease: past the first expiry
    assert_eq!(fx.next("w2")["empty_reason"], "all_leased");
    assert_eq!(fx.submit(&a, &pass1()).expect("submit")["accepted"], true);
    fx.advance(1000);
    let e = fx
        .f()
        .heartbeat(
            a["work_item_id"].as_str().unwrap_or_default(),
            a["lease"]["lease_id"].as_str().unwrap_or_default(),
            None,
            None,
        )
        .expect_err("state");
    assert_eq!(e.code, ErrorCode::WorkItemState);
}

#[test]
fn a_heartbeat_never_shortens_a_lease_and_the_ttl_is_clamped() {
    let fx = Fx::new();
    let a = first_item(&fx.next_with("w1", &[], None, Some(1)));
    assert_eq!(a["lease"]["expires_at"], "2026-12-09T09:00:30Z"); // 1 s is raised to the 30 s floor
    let hb = fx
        .f()
        .heartbeat(
            a["work_item_id"].as_str().unwrap_or_default(),
            a["lease"]["lease_id"].as_str().unwrap_or_default(),
            Some(1),
            None,
        )
        .expect("hb");
    assert_eq!(hb["lease"]["expires_at"], "2026-12-09T09:00:30Z");
    let b = first_item(&fx.next_with("w2", &["extract_chunk"], None, Some(100_000)));
    assert!(b.is_null() || b["lease"].is_null() || b["lease"]["expires_at"] == "2026-12-09T10:00:00Z");
}

#[test]
fn a_lease_of_another_item_or_an_unknown_one_is_a_mismatch() {
    let fx = Fx::new();
    fx.add_second_document();
    let a = first_item(&fx.next("w1"));
    let b = first_item(&fx.next("w2"));
    let (wa, la) = (
        a["work_item_id"].as_str().unwrap_or_default(),
        a["lease"]["lease_id"].as_str().unwrap_or_default(),
    );
    let lb = b["lease"]["lease_id"].as_str().unwrap_or_default();
    assert_eq!(
        code_of(fx.f().submit(wa, lb, &pass1(), None, None, None)),
        ErrorCode::LeaseMismatch
    );
    assert_eq!(
        code_of(fx.f().heartbeat(wa, "lse_ffffffffffffffff", None, None)),
        ErrorCode::LeaseMismatch
    );
    assert_eq!(
        code_of(fx.f().submit(wa, la, &pass1(), None, Some("w9"), None)),
        ErrorCode::LeaseMismatch
    );
    assert_eq!(
        code_of(fx.f().heartbeat("wi_ffffffffffffffff", la, None, None)),
        ErrorCode::NotFound
    );
}

// ---------------------------------------------------------------------------------------------------------------------
// attempts
// ---------------------------------------------------------------------------------------------------------------------
#[test]
fn rejected_answers_are_in_band_and_count_up_to_the_cap() {
    let fx = Fx::new();
    let a = first_item(&fx.next("w1"));
    assert_eq!(fx.submit(&a, &pass1()).expect("p1")["accepted"], true);
    let b = first_item(&fx.next("w1")); // pass 2, chunk 1
    assert_eq!(
        (b["kind"].clone(), b["inputs"]["chunk"].clone()),
        (json!("extract_chunk"), json!("c001"))
    );
    let r1 = fx.submit(&b, &bad()).expect("r1");
    assert_eq!(
        (
            r1["accepted"].clone(),
            r1["state"].clone(),
            r1["attempts_used"].clone(),
            r1["attempts_left"].clone()
        ),
        (json!(false), json!("leased"), json!(1), json!(2))
    );
    assert_eq!(r1["issues"][0]["code"], "QUOTE_NOT_VERBATIM");
    assert!(
        r1["issues"][0]["message"]
            .as_str()
            .unwrap_or_default()
            .contains("verbatim")
    );
    let r2 = fx.submit(&b, &bad()).expect("r2");
    assert_eq!(
        (
            r2["accepted"].clone(),
            r2["attempts_used"].clone(),
            r2["attempts_left"].clone()
        ),
        (json!(false), json!(2), json!(1))
    );
    let r3 = fx.submit(&b, &bad()).expect("r3");
    assert_eq!(
        (
            r3["accepted"].clone(),
            r3["state"].clone(),
            r3["attempts_left"].clone()
        ),
        (json!(false), json!("needs_attention"), json!(0))
    );
    let accepted: Vec<Value> = fx
        .rows("work_item_responses")
        .iter()
        .map(|r| r["accepted"].clone())
        .collect();
    assert_eq!(accepted[1..], [json!(0), json!(0), json!(0)]);
    // dead: a further submit is refused, the item is not served again
    let good = fx.respond("c001", "pass2");
    assert_eq!(code_of(fx.submit(&b, &good)), ErrorCode::WorkItemState);
    assert_eq!(fx.next("w2")["empty_reason"], "nothing_pending");
    let st = fx.f().status(None).expect("status");
    assert_eq!(st["attention"][0]["work_item_id"], b["work_item_id"]);
    // a human puts it back: fresh attempts, served again
    assert_eq!(
        fx.f()
            .requeue(b["work_item_id"].as_str().unwrap_or_default(), None)
            .expect("requeue")["attempts"],
        0
    );
    let c = first_item(&fx.next("w2"));
    assert_eq!(
        (c["work_item_id"].clone(), c["attempts"].clone()),
        (b["work_item_id"].clone(), json!(0))
    );
    assert_eq!(
        fx.submit(&c, &fx.respond("c001", "pass2")).expect("ok")["accepted"],
        true
    );
}

#[test]
fn lapsed_leases_count_as_attempts_too() {
    let fx = Fx::new();
    for n in 0..3 {
        let got = fx.next_with(&format!("w{n}"), &[], None, Some(30));
        assert_eq!(got["items"].as_array().map(Vec::len), Some(1), "{n}");
        fx.advance(31);
    }
    assert_eq!(fx.next("w9")["empty_reason"], "nothing_pending");
    let row = fx.rows("work_items")[0].clone();
    assert_eq!(
        (
            row["state"].clone(),
            row["attempts"].clone(),
            row["max_attempts"].clone()
        ),
        (json!("needs_attention"), json!(3), json!(3))
    );
    assert_eq!(
        fx.f().status(None).expect("status")["attention"][0]["work_item_id"],
        row["work_item_id"]
    );
}

#[test]
fn release_reasons() {
    let fx = Fx::new();
    let f = fx.f();
    let rel = |it: &Value, reason: &str| {
        f.release(
            it["work_item_id"].as_str().unwrap_or_default(),
            it["lease"]["lease_id"].as_str().unwrap_or_default(),
            reason,
            None,
            None,
        )
    };
    let a = first_item(&fx.next("w1"));
    let r = rel(&a, "error").expect("release");
    assert_eq!(
        (r["state"].clone(), r["attempts"].clone()),
        (json!("pending"), json!(1))
    );
    let b = first_item(&fx.next("w2"));
    assert_eq!(b["attempts"], 1);
    let r = f
        .release(
            b["work_item_id"].as_str().unwrap_or_default(),
            b["lease"]["lease_id"].as_str().unwrap_or_default(),
            "too_large",
            Some("chunk is huge"),
            None,
        )
        .expect("release");
    assert_eq!(
        (r["state"].clone(), r["attempts"].clone()),
        (json!("needs_attention"), json!(1))
    );
    f.requeue(b["work_item_id"].as_str().unwrap_or_default(), None)
        .expect("requeue");
    let c = first_item(&fx.next("w3"));
    assert_eq!(
        rel(&c, "cancelled_by_user").expect("release")["state"],
        "cancelled"
    );
    assert_eq!(fx.next("w4")["empty_reason"], "nothing_pending");
    assert_eq!(code_of(rel(&c, "error")), ErrorCode::WorkItemState);
    assert_eq!(code_of(rel(&c, "because")), ErrorCode::InvalidRequest);
}

// ---------------------------------------------------------------------------------------------------------------------
// idempotency
// ---------------------------------------------------------------------------------------------------------------------
#[test]
fn double_submit_is_idempotent() {
    let fx = Fx::new();
    let a = first_item(&fx.next("w1"));
    let first = fx.submit_keyed(&a, &pass1(), "submit-key-0001").expect("first");
    assert_eq!(first["accepted"], true);
    assert_eq!(first["receipt"]["replayed"], false);
    let snap = fx.snapshot();
    let again = fx.submit_keyed(&a, &pass1(), "submit-key-0001").expect("again");
    assert_eq!(again["receipt"]["replayed"], true);
    let strip = |v: &Value| {
        let mut v = v.clone();
        v.as_object_mut().map(|m| m.remove("receipt"));
        v
    };
    assert_eq!(strip(&again), strip(&first));
    assert_eq!(fx.snapshot(), snap, "the replay had an effect");
    assert_eq!(fx.rows("work_item_responses").len(), 1);
    // another key for the same (now submitted) item: refused by state, not applied twice
    assert_eq!(
        code_of(fx.submit_keyed(&a, &pass1(), "submit-key-0002")),
        ErrorCode::WorkItemState
    );
    // the same key with a different answer: a conflict
    let mut other = pass1();
    other["purpose"] = json!("a different purpose");
    assert_eq!(
        code_of(fx.submit_keyed(&a, &other, "submit-key-0001")),
        ErrorCode::IdempotencyMismatch
    );
    assert_eq!(fx.rows("work_item_responses").len(), 1);
}

#[test]
fn a_retried_rejected_submit_does_not_burn_a_second_attempt() {
    let fx = Fx::new();
    let a = first_item(&fx.next("w1"));
    fx.submit(&a, &pass1()).expect("p1");
    let b = first_item(&fx.next("w1"));
    let r1 = fx.submit_keyed(&b, &bad(), "reject-key-0001").expect("r1");
    let r2 = fx.submit_keyed(&b, &bad(), "reject-key-0001").expect("r2");
    assert_eq!(
        (
            r1["attempts_used"].clone(),
            r2["attempts_used"].clone(),
            r2["receipt"]["replayed"].clone()
        ),
        (json!(1), json!(1), json!(true))
    );
    let item = fx
        .store
        .query(
            "SELECT * FROM work_items WHERE work_item_id=?",
            &[b["work_item_id"].clone()],
        )
        .expect("item");
    assert_eq!(item[0]["attempts"], 1);
}

#[test]
fn a_retried_next_returns_the_same_lease() {
    let fx = Fx::new();
    let n1 = fx.next_with("w1", &[], Some("next-key-00001"), None);
    let n2 = fx.next_with("w1", &[], Some("next-key-00001"), None);
    assert_eq!(n2["items"], n1["items"]);
    assert_eq!(n2["receipt"]["replayed"], true);
    assert_eq!(fx.rows("leases").len(), 1);
    let e = fx
        .f()
        .next(&json!("w2"), None, None, 1, None, Some("next-key-00001"))
        .expect_err("mismatch");
    assert_eq!(e.code, ErrorCode::IdempotencyMismatch);
}

#[test]
fn results_carry_a_receipt_with_or_without_a_key() {
    let fx = Fx::new();
    let n = fx.next("w1");
    let mut keys: Vec<&str> = n["receipt"]
        .as_object()
        .map(|m| m.keys().map(String::as_str).collect())
        .unwrap_or_default();
    keys.sort_unstable();
    assert_eq!(keys, ["at", "audit_id", "idempotency_key", "replayed"]);
    assert_eq!(n["receipt"]["replayed"], false);
    assert!(
        n["receipt"]["idempotency_key"]
            .as_str()
            .unwrap_or_default()
            .starts_with("none-")
    );
}

// ---------------------------------------------------------------------------------------------------------------------
// a whole document
// ---------------------------------------------------------------------------------------------------------------------
fn work(fx: &Fx, worker: &str, kinds: &[&str]) -> (usize, Value) {
    for done in 0..60 {
        let got = fx.next_with(worker, kinds, None, None);
        let Some(it) = got["items"].get(0).cloned() else {
            return (done, got["empty_reason"].clone());
        };
        let res = fx.submit(&it, &fx.answer_for(&it)).expect("submit");
        assert_eq!(res["accepted"], true, "{}", res["issues"]);
        assert!(!res["effects"].is_null());
    }
    panic!("did not terminate");
}

#[test]
fn independent_review_needs_a_different_worker() {
    let fx = Fx::new();
    let (n, why) = work(&fx, "extractor", &["categorize_document", "extract_chunk"]);
    assert!(n >= 4, "{n}");
    assert_eq!(why, "nothing_pending");
    // the extractor may not review its own work; a second worker may
    let again = fx.next_with("extractor", &["review_chunk"], None, None);
    assert_eq!(
        (again["items"].clone(), again["empty_reason"].clone()),
        (json!([]), json!("blocked_by_dependencies"))
    );
    let (m, _) = work(&fx, "reviewer", &["review_chunk"]);
    let chunks = fx.sess().chunks().expect("chunks").len();
    assert_eq!(m, chunks);
    let st = fx.f().status(None).expect("status");
    let d = &st["documents"][0];
    assert_eq!(
        (
            d["stage"].clone(),
            d["extract_done"].clone(),
            d["review_done"].clone(),
            d["pending"].clone(),
            d["leased"].clone()
        ),
        (
            json!("reviewed"),
            json!(chunks),
            json!(chunks),
            json!(0),
            json!(0)
        )
    );
    assert_eq!(st["attention"], json!([]));
}

#[test]
fn without_independent_review_the_same_worker_may_review() {
    let mut p = WorkspacePolicies::default();
    p.lease.independent_review = false;
    let fx = Fx::with_policies(p);
    let (n, why) = work(&fx, "solo", &[]);
    let chunks = fx.sess().chunks().expect("chunks").len();
    assert_eq!(n, 1 + 2 * chunks);
    assert_eq!(why, "nothing_pending");
}

#[test]
fn the_passes_state_is_the_source_of_truth_for_content() {
    let fx = Fx::new();
    let a = first_item(&fx.next("w1"));
    assert!(fx.sess().pass1().is_none());
    fx.submit(&a, &pass1()).expect("p1");
    assert!(fx.sess().pass1().is_some());
    let stored: Value = tks_core::json::parse_str(
        &std::fs::read_to_string(fx.ws.passes_base().join("passes/lease/pass1.json")).expect("pass1.json"),
    )
    .expect("json");
    assert_eq!(stored["category"], pass1()["category"]);
    assert_eq!(
        stored["guide_version"],
        crate::guide::current_guide_version(&fx.corpus())
    );
    let labels: Value = tks_core::json::parse_str(
        &std::fs::read_to_string(fx.ws.passes_base().join("passes/lease/labels.json")).expect("labels"),
    )
    .expect("json");
    assert_eq!(labels["pass1"], "w1"); // who answered
    // a step answered through the CLI (no lease) makes the leased item stale
    let b = first_item(&fx.next("w1"));
    let s = fx.sess();
    let ans = fx.respond("c001", "pass2");
    let res = passes_submit(
        &s,
        &ans,
        false,
        false,
        "all",
        None,
        None,
        &fx.ws.now_iso(),
        &fx.corpus(),
    )
    .expect("cli submit");
    assert!(res.ok, "{:?}", res.errors);
    assert_eq!(
        code_of(fx.submit(&b, &fx.respond("c002", "pass2"))),
        ErrorCode::WorkItemState
    );
    let item = fx
        .store
        .query(
            "SELECT * FROM work_items WHERE work_item_id=?",
            &[b["work_item_id"].clone()],
        )
        .expect("item");
    assert_eq!(item[0]["state"], "submitted");
}

#[test]
fn get_returns_the_item_with_and_without_the_prompt() {
    let fx = Fx::new();
    let a = first_item(&fx.next("w1"));
    let id = a["work_item_id"].as_str().unwrap_or_default();
    let g = fx.f().get(id, true).expect("get")["work_item"].clone();
    assert_eq!(g["prompt"]["text"], a["prompt"]["text"]);
    assert!(
        g["prompt"]["text"]
            .as_str()
            .unwrap_or_default()
            .contains("FIRST reader")
    );
    // the full-mode prompt does not carry the token (the compact header does); the item does
    assert_eq!(g["step_token"], json!(fx.sess().step_token(None).expect("token")));
    assert_eq!(g["lease"]["worker_id"], "w1");
    assert!(fx.f().get(id, false).expect("get")["work_item"]["prompt"].is_null());
    assert_eq!(
        (
            g["template_id"].clone(),
            g["template_version"].clone(),
            g["response_schema"].clone()
        ),
        (
            json!("categorize_document"),
            json!(1),
            json!({"id": "CategorizeDocumentResponse", "version": 1})
        )
    );
    assert!(fx.f().get("wi_ffffffffffffffff", false).is_err());
}

// ---------------------------------------------------------------------------------------------------------------------
// the pieces under the protocol
// ---------------------------------------------------------------------------------------------------------------------
#[test]
fn the_step_token_changes_when_a_step_is_accepted() {
    let fx = Fx::new();
    let s = fx.sess();
    let t0 = s.step_token(None).expect("token");
    assert_eq!(t0.len(), 8);
    let a = first_item(&fx.next("w1"));
    fx.submit(&a, &pass1()).expect("p1");
    assert_ne!(fx.sess().step_token(None).expect("token"), t0);
}

#[test]
fn a_file_for_another_step_is_refused_and_never_counted() {
    let fx = Fx::new();
    let a = first_item(&fx.next("w1"));
    fx.submit(&a, &pass1()).expect("p1");
    let s = fx.sess();
    let mut ans = fx.respond("c001", "pass2");
    ans["step"] = json!("pass2:c002");
    let r = passes_submit(
        &s,
        &ans,
        false,
        false,
        "all",
        None,
        None,
        &fx.ws.now_iso(),
        &fx.corpus(),
    )
    .expect("submit");
    assert!(!r.ok);
    assert!(
        r.errors[0].contains("this file is for step 'pass2:c002' but the current step is 'pass2:c001'"),
        "{:?}",
        r.errors
    );
    assert!(
        !fx.sess().p(&["errors.json"]).exists(),
        "a wrong-step file counted as a failed answer"
    );
    let mut ans = fx.respond("c001", "pass2");
    ans["step_token"] = json!("deadbeef");
    let r = passes_submit(
        &s,
        &ans,
        false,
        false,
        "all",
        None,
        None,
        &fx.ws.now_iso(),
        &fx.corpus(),
    )
    .expect("submit");
    assert!(
        r.errors[0].starts_with("step token 'deadbeef' does not match the current step 'pass2:c001'"),
        "{:?}",
        r.errors
    );
}

#[test]
fn an_empty_answer_needs_the_coverage_proof() {
    let fx = Fx::new();
    let a = first_item(&fx.next("w1"));
    fx.submit(&a, &pass1()).expect("p1");
    let s = fx.sess();
    let empty =
        json!({"facts": [], "records": [], "entities": [], "new_terms": [], "unresolved_mentions": []});
    let r = passes_submit(
        &s,
        &empty,
        false,
        true,
        "all",
        None,
        None,
        &fx.ws.now_iso(),
        &fx.corpus(),
    )
    .expect("check");
    assert!(!r.ok);
    assert!(
        r.errors[0].starts_with("empty answer for pass2 c001 not accepted:"),
        "{:?}",
        r.errors
    );
    let chunk = s.chunk("c001").expect("chunk");
    let mut proved = empty.clone();
    proved["nothing_missing"] = json!(true);
    proved["paragraphs_checked"] = json!(paragraph_count(&s, &chunk));
    assert!(
        passes_submit(
            &s,
            &proved,
            false,
            true,
            "all",
            None,
            None,
            &fx.ws.now_iso(),
            &fx.corpus()
        )
        .expect("check")
        .ok
    );
    assert!(
        passes_submit(
            &s,
            &json!({}),
            false,
            true,
            "all",
            None,
            None,
            &fx.ws.now_iso(),
            &fx.corpus()
        )
        .expect("check")
        .errors[0]
            .starts_with("an empty object `{}` is not an answer")
    );
}

#[test]
fn pass1_validation_messages() {
    let fx = Fx::new();
    let s = fx.sess();
    let run = |v: Value| {
        passes_submit(
            &s,
            &v,
            false,
            true,
            "all",
            None,
            None,
            &fx.ws.now_iso(),
            &fx.corpus(),
        )
        .expect("check")
        .errors
    };
    let mut p = pass1();
    p["category_type"] = json!("bogus");
    assert_eq!(
        run(p)[0],
        "category_type must be one of meeting_notes|email_thread|ticket|design_doc|plan_or_schedule|status_report|chat|contract|log_or_alert|other, got 'bogus'"
    );
    let mut p = pass1();
    p["topics"] = json!([{"name": "x", "chunks": ["c999"]}, {"name": "", "chunks": ["c001"]}]);
    let e = run(p);
    assert!(
        e[0].starts_with("topics[0]: chunk 'c999' does not exist (chunks are c001.."),
        "{e:?}"
    );
    assert_eq!(e[1], "topics[1]: needs a name and a non-empty `chunks` list");
    let mut p = pass1();
    p["key_terms"] = json!([{"term": "HVAC", "kind_guess": "concept", "definition": "d", "expansion": null, "quote": "HVAC means heating"}]);
    assert!(run(p)[0].contains("definition_form is REQUIRED"));
    let mut p = pass1();
    p["suggested_chunking"] = json!([0, 5, 1_000_000]);
    let r = passes_submit(
        &s,
        &p,
        false,
        true,
        "all",
        None,
        None,
        &fx.ws.now_iso(),
        &fx.corpus(),
    )
    .expect("check");
    assert!(r.ok);
    assert_eq!(
        r.warnings,
        ["suggested_chunking: ignored offsets outside the document: [0, 1000000]"]
    );
    assert_eq!(run(json!("x")), ["the response must be one JSON object"]);
}

#[test]
fn suggested_chunking_is_adopted_before_pass_2() {
    let fx = Fx::new();
    let a = first_item(&fx.next("w1"));
    let before = fx.sess().chunks().expect("chunks").len();
    let mut p = pass1();
    p["suggested_chunking"] = json!([700]);
    p["topics"] = json!([{"name": "all", "chunks": ["c001"]}]);
    assert_eq!(fx.submit(&a, &p).expect("p1")["accepted"], true);
    let s = fx.sess();
    let after = s.chunks().expect("chunks");
    assert!(after.len() >= before, "{} < {before}", after.len());
    let p1: Value =
        tks_core::json::parse_str(&std::fs::read_to_string(s.p(&["pass1.json"])).expect("pass1.json"))
            .expect("json");
    assert!(
        p1.get("adopted_breaks").is_some_and(Value::is_array),
        "pass1.json records the adopted breaks"
    );
    let chunks_json: Value =
        serde_json::from_str(&std::fs::read_to_string(s.p(&["chunks.json"])).expect("chunks.json"))
            .expect("json");
    assert_eq!(chunks_json["adoption"], "done");
}

#[test]
fn the_terms_of_an_accepted_answer_reach_term_evidence() {
    let fx = Fx::new();
    let a = first_item(&fx.next("w1"));
    fx.submit(&a, &pass1()).expect("p1");
    let rows = fx.rows("term_evidence");
    assert_eq!(rows.len(), 1);
    assert_eq!(
        (
            rows[0]["term_norm"].clone(),
            rows[0]["doc"].clone(),
            rows[0]["definition_form"].clone()
        ),
        (json!("hvac"), json!("lease"), json!("explicit"))
    );
}

#[test]
fn state_files_are_written_with_the_references_layout() {
    let fx = Fx::new();
    let a = first_item(&fx.next("w1"));
    fx.submit(&a, &pass1()).expect("p1");
    let text =
        std::fs::read_to_string(fx.ws.passes_base().join("passes/lease/pass1.json")).expect("pass1.json");
    assert!(
        text.starts_with(
            "{\n \"category\": \"lease review meeting notes\",\n \"category_type\": \"meeting_notes\",\n"
        ),
        "{text}"
    );
    assert!(!text.ends_with('\n'), "json.dump writes no trailing newline");
    let chunks =
        std::fs::read_to_string(fx.ws.passes_base().join("passes/lease/chunks.json")).expect("chunks.json");
    assert!(
        chunks.starts_with("{\n \"chunks\": [\n  {\n   \"id\": \"c001\",\n   \"kind\": \"prose\","),
        "{chunks}"
    );
    // atomic write: no temp file is left behind
    let leftovers: Vec<_> = std::fs::read_dir(fx.ws.passes_base().join("passes/lease"))
        .expect("dir")
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().ends_with(".tmp"))
        .collect();
    assert!(leftovers.is_empty());
}

#[test]
fn a_read_only_handle_cannot_run_a_keyed_operation() {
    let fx = Fx::new();
    fx.next("w1");
    let ro = SqliteStore::open(&fx.ws.db_path, OpenMode::ReadOnly, &fx.ws.now_iso()).expect("ro");
    let mut f = TasksFacade::new(&ro, &fx.ws);
    f.cfg = cfg();
    let e = f.plan(None, None, Some("plan-key-00001")).expect_err("read only");
    assert_eq!(e.code, ErrorCode::ReadOnly);
    // an expired lease is seen but not released by a read-only handle
    fx.advance(4000);
    assert!(f.status(None).is_ok());
    assert_eq!(fx.rows("leases")[0]["released_at"], Value::Null);
}

#[test]
fn clock_is_an_input() {
    let fx = Fx::new();
    let a = first_item(&fx.next("w1"));
    assert_eq!(a["lease"]["acquired_at"], "2026-12-09T09:00:00Z");
    assert_eq!(a["lease"]["expires_at"], "2026-12-09T09:30:00Z");
    assert_eq!(
        Clock::now_epoch(&fx.clock),
        parse_iso("2026-12-09T09:00:00Z").expect("t")
    );
}

// ---------------------------------------------------------------------------------------------------------------------
// redo, status, the CLI under `leases: on`
// ---------------------------------------------------------------------------------------------------------------------
#[test]
fn step_specs_are_read_like_the_reference() {
    use crate::redo::parse_step_spec;
    let ids: Vec<String> = (1..=4).map(|i| format!("c{i:03}")).collect();
    let ok = |s: &str| parse_step_spec(Some(s), None, None, &ids).expect("spec");
    assert_eq!(ok("pass1"), ("pass1".to_string(), None));
    assert_eq!(ok("pass2:c003"), ("pass2".to_string(), Some("c003".to_string())));
    assert_eq!(ok("p2:c3"), ("pass2".to_string(), Some("c003".to_string())));
    assert_eq!(
        ok("  PASS 3 : c002  "),
        ("pass3".to_string(), Some("c002".to_string()))
    );
    assert_eq!(
        parse_step_spec(None, Some("c004"), Some(3), &ids).expect("spec"),
        ("pass3".to_string(), Some("c004".to_string()))
    );
    for bad in [
        "pass9",
        "x",
        "pass2",
        "pass2:c999",
        "pass2:c001 c002",
        "pass2 c001",
    ] {
        assert!(parse_step_spec(Some(bad), None, None, &ids).is_err(), "{bad}");
    }
    assert_eq!(
        parse_step_spec(Some("zzz"), None, None, &ids)
            .expect_err("bad")
            .message,
        "cannot read step 'zzz'; use pass1, pass2:c003, pass3:c003 or relations:c003"
    );
    assert!(parse_step_spec(None, None, None, &ids).is_err());
}

#[test]
fn redo_reopens_one_step_and_keeps_the_rest() {
    use crate::redo::{parse_step_spec, redo_step};
    let fx = Fx::new();
    let (n, _) = work(&fx, "w1", &["categorize_document", "extract_chunk"]);
    assert!(n >= 4);
    let s = fx.sess();
    let ids = s.chunk_ids().expect("ids");
    let (pass, chunk_id) = parse_step_spec(Some("pass2:c002"), None, None, &ids).expect("spec");
    let r = redo_step(&s, &pass, chunk_id.as_deref(), "2026-12-09T09:00:00.000000Z").expect("redo");
    assert_eq!(r["reopened"], "pass2:c002");
    assert_eq!(r["dependents"].as_array().map(Vec::len), Some(ids.len() - 2)); // the later pass-2 steps keep their answers
    assert_eq!(r["next"]["chunk"], "c002");
    assert!(s.resp_path("pass2", "c001").exists() && !s.resp_path("pass2", "c002").exists());
    assert_eq!(std::fs::read_dir(s.p(&["redo"])).expect("redo dir").count(), 1);
    let stale: Value =
        serde_json::from_str(&std::fs::read_to_string(s.p(&["stale.json"])).expect("stale.json"))
            .expect("json");
    assert_eq!(
        (stale["open"].clone(), stale["reconcile_stale"].clone()),
        (json!(["pass2:c002"]), json!(true))
    );
    assert!(crate::redo::reconcile_is_stale(&s));
    // the nothing-to-redo case names the current step
    let e = redo_step(&s, "pass3", Some("c001"), "2026-12-09T09:00:00.000000Z").expect_err("nothing");
    assert!(
        e.message
            .starts_with("pass3:c001 has no stored answer (nothing to redo); the current step is pass2:c002"),
        "{}",
        e.message
    );
    // the reopened step is served again to the next worker, with attempts reset
    let again = first_item(&fx.next_with("w2", &["extract_chunk"], None, None));
    assert_eq!(again["inputs"]["chunk"], "c002");
    assert_eq!(
        fx.submit(&again, &fx.respond("c002", "pass2")).expect("ok")["accepted"],
        true
    );
    let st: Value =
        tks_core::json::parse_str(&std::fs::read_to_string(s.p(&["stale.json"])).expect("stale.json"))
            .expect("json");
    assert_eq!(st["open"], json!([])); // answered again: no longer open, reconcile stays stale until rerun
    crate::redo::clear_stale_after_reconcile(&s).expect("clear");
}

#[test]
fn doc_status_reports_the_sessions_that_did_each_pass() {
    use crate::status::doc_status;
    let fx = Fx::new();
    assert_eq!(
        doc_status(&fx.sess()).expect("status")["stage"],
        "pass0 (not started)"
    );
    work(&fx, "extractor", &["categorize_document", "extract_chunk"]);
    work(&fx, "reviewer", &["review_chunk"]);
    let d = doc_status(&fx.sess()).expect("status");
    assert_eq!(d["stage"], "done");
    assert_eq!(d["p1"], true);
    assert_eq!(d["sessions"]["p2_by"], json!(["extractor"]));
    assert_eq!(d["sessions"]["p3_by"], json!(["reviewer"]));
    assert_eq!(
        (
            d["sessions"]["p2_state"].clone(),
            d["sessions"]["p3_independent"].clone(),
            d["sessions"]["p3_different_label"].clone()
        ),
        (json!("done"), json!(true), json!(true))
    );
    assert_eq!(d["sessions"]["p1_by"], "extractor");
}

#[test]
fn the_cli_takes_and_checks_leases_under_policy_on() {
    use crate::tasks::{CLI_TTL, Tasks};
    let fx = Fx::with_policies(WorkspacePolicies {
        leases: "on".into(),
        ..WorkspacePolicies::default()
    });
    let t = Tasks::new(&fx.store, &fx.ws, cfg()).expect("tasks");
    let s = fx.sess();
    let step = s.step(true, "all").expect("step");
    let ls = t.cli_acquire(&s, &step, "all", "w1").expect("acquire");
    assert_eq!(ls["extensions"], 0);
    assert_eq!(ls["expires_at"], json!("2026-12-09T10:00:00Z")); // CLI_TTL = 3600 s
    assert_eq!(CLI_TTL, 3600);
    let e = t.cli_acquire(&s, &step, "all", "w2").expect_err("held");
    assert!(e.message.contains("is leased by 'w1' until"), "{}", e.message);
    assert_eq!(
        t.cli_acquire(&s, &step, "all", "w1").expect("refresh")["extensions"],
        1
    );
    assert_eq!(fx.rows("leases").len(), 1);
    // submit needs the live lease
    let e = t.cli_before_submit(&s, "all", "w2").expect_err("not the holder");
    assert!(e.message.contains("(it is leased by 'w1')"), "{}", e.message);
    let held = t.cli_before_submit(&s, "all", "w1").expect("held").expect("some");
    let bad_answer = json!({"category": ""});
    let res = passes_submit(
        &s,
        &bad_answer,
        false,
        false,
        "all",
        Some("w1"),
        None,
        &fx.ws.now_iso(),
        &fx.corpus(),
    )
    .expect("submit");
    assert!(!res.ok);
    t.cli_after_submit(&held, res.ok, &res.errors, &bad_answer, "w1")
        .expect("record");
    assert_eq!(fx.rows("work_items")[0]["attempts"], 1);
    let held = t.cli_before_submit(&s, "all", "w1").expect("held").expect("some");
    let res = passes_submit(
        &s,
        &pass1(),
        false,
        false,
        "all",
        Some("w1"),
        None,
        &fx.ws.now_iso(),
        &fx.corpus(),
    )
    .expect("submit");
    assert!(res.ok);
    t.cli_after_submit(&held, res.ok, &res.errors, &pass1(), "w1")
        .expect("record");
    assert_eq!(fx.rows("work_items")[0]["state"], "submitted");
    assert_eq!(
        fx.rows("work_item_responses")
            .iter()
            .map(|r| r["accepted"].clone())
            .collect::<Vec<_>>(),
        [json!(0), json!(1)]
    );
    assert_ne!(fx.rows("leases")[0]["released_at"], Value::Null);
}

// ---------------------------------------------------------------------------------------------------------------------
// tasks2: the relations kind, the step token at the work-item API
// ---------------------------------------------------------------------------------------------------------------------
impl Fx {
    /// The facade with the relations step switched on (`PassConfig.relations` 1).
    fn fr(&self) -> TasksFacade<'_> {
        let mut f = TasksFacade::new(&self.store, &self.ws);
        f.cfg = PassConfig {
            relations: 1,
            ..cfg()
        };
        f
    }

    fn sess_rel(&self) -> Session<'_> {
        let (meta, text) = Env { ws: &self.ws }.doc("lease").expect("doc");
        Session::new(
            "lease",
            meta,
            text,
            &self.store,
            &self.ws.passes_base(),
            PassConfig {
                relations: 1,
                ..cfg()
            },
            true,
        )
    }

    fn next_rel(&self, worker: &str, kinds: &[&str]) -> Value {
        let kinds: Vec<String> = kinds.iter().map(|s| (*s).to_string()).collect();
        self.fr()
            .next(
                &json!(worker),
                if kinds.is_empty() { None } else { Some(&kinds) },
                None,
                1,
                None,
                None,
            )
            .expect("next")
    }

    fn submit_rel(
        &self,
        item: &Value,
        response: &Value,
        token: Option<&str>,
    ) -> Result<Value, tks_core::Error> {
        self.fr().submit(
            item["work_item_id"].as_str().unwrap_or_default(),
            item["lease"]["lease_id"].as_str().unwrap_or_default(),
            response,
            None,
            None,
            token,
        )
    }

    /// A relations answer for a leased relations item: one relation when the chunk holds Dana's repair sentence, else `no_relations`.
    fn relations_answer(&self, item: &Value) -> Value {
        let s = self.sess_rel();
        let chunk = s
            .chunk(item["inputs"]["chunk"].as_str().unwrap_or_default())
            .expect("chunk");
        let n = paragraph_count(&s, &chunk);
        let q = "Landlord Dana will repair the north window by 2026-05-01";
        if s.ctext(&chunk).contains(q) {
            json!({"facts": [{"subject": "Dana", "predicate": "owns", "object": "Harbor Lofts", "quote": q}], "items_checked": n})
        } else {
            json!({"facts": [], "items_checked": n, "no_relations": true})
        }
    }

    /// Run one document through passes 1-3 with one worker and no independent review; returns the relations item the worker holds.
    fn to_relations(&self) -> Value {
        for _ in 0..60 {
            let it = first_item(&self.next_rel("solo", &[]));
            if it["kind"] == "extract_relations" {
                return it;
            }
            let ans = self.answer_for(&it);
            let r = self.submit_rel(&it, &ans, None).expect("submit");
            assert_eq!(r["accepted"], true, "{}", r["issues"]);
        }
        panic!("did not reach the relations step");
    }
}

fn solo() -> Fx {
    let mut p = WorkspacePolicies::default();
    p.lease.independent_review = false;
    Fx::with_policies(p)
}

#[test]
fn the_kind_tables_follow_the_reference() {
    use crate::tasks::{PLAN_KINDS, STAGES, kind_of_stage, priority, template};
    assert_eq!(
        STAGES.iter().filter_map(|s| kind_of_stage(s)).collect::<Vec<_>>(),
        [
            "categorize_document",
            "extract_chunk",
            "review_chunk",
            "extract_relations"
        ]
    );
    assert_eq!(
        template("extract_relations"),
        ("extract_relations", 1, "ExtractRelationsResponse", 1)
    );
    assert_eq!(
        [
            "categorize_document",
            "extract_chunk",
            "review_chunk",
            "extract_relations"
        ]
        .map(priority),
        [60, 50, 40, 30]
    );
    assert_eq!(PLAN_KINDS.len(), 8);
    assert_eq!(PLAN_KINDS[3], "extract_relations");
}

#[test]
fn the_relations_messages_map_before_the_coverage_needles() {
    use crate::tasks::issue_code;
    assert_eq!(
        issue_code("{} is not an answer for relations: items_checked ..."),
        "EMPTY_OBJECT"
    );
    assert_eq!(
        issue_code("no relation listed for this chunk: items_checked"),
        "EMPTY_ANSWER"
    );
    assert_eq!(
        issue_code("you reported items_checked=9 but the chunk has 2"),
        "COVERAGE_PROOF_MISMATCH"
    );
    assert_eq!(
        issue_code("rows_checked misses rows 3"),
        "COVERAGE_PROOF_MISMATCH"
    );
    assert_eq!(issue_code("bad type: x"), "BAD_TYPE");
    assert_eq!(issue_code("something else"), "SCHEMA_VIOLATION");
}

#[test]
fn doc_stage_waits_for_the_relations_steps() {
    use crate::tasks::doc_stage;
    assert_eq!(doc_stage(false, true, 3, 0, 0, false, 0, None), "unplanned");
    assert_eq!(doc_stage(true, false, 3, 0, 0, false, 0, None), "unplanned");
    assert_eq!(doc_stage(true, true, 3, 0, 0, false, 0, None), "categorized");
    assert_eq!(doc_stage(true, true, 3, 3, 0, false, 0, None), "extracted");
    assert_eq!(doc_stage(true, true, 3, 3, 3, false, 0, None), "reviewed");
    assert_eq!(doc_stage(true, true, 3, 3, 3, true, 2, None), "extracted");
    assert_eq!(doc_stage(true, true, 3, 3, 3, true, 3, None), "reviewed");
}

#[test]
fn identity_problems_carry_codes_in_the_order_of_the_checks() {
    use crate::identity::identity_problems_with;
    use crate::session::{Step, step_token_of};
    let step = Step::probe("pass2", Some("c001"));
    let want = step_token_of("d1", "pass2", Some("c001"), "0123456789abcdef", 1);
    let tok = |s: &Step| {
        Ok(step_token_of(
            "d1",
            &s.stage,
            s.chunk.as_deref(),
            "0123456789abcdef",
            1,
        ))
    };
    let codes = |obj: Value, token: Option<&str>| -> Vec<ErrorCode> {
        identity_problems_with("d1", &step, &obj, token, &tok)
            .expect("problems")
            .into_iter()
            .map(|(c, _)| c)
            .collect()
    };
    assert_eq!(codes(json!({}), Some(&want)), []);
    assert_eq!(codes(json!({"stage": "pass3"}), None), [ErrorCode::StepMismatch]);
    assert_eq!(
        codes(json!({"chunk": "c009"}), Some("00000000")),
        [ErrorCode::StepMismatch, ErrorCode::StepTokenMismatch]
    );
    assert_eq!(
        codes(json!({"step_token": "00000000"}), None),
        [ErrorCode::StepTokenMismatch]
    );
    // both given and different: refused (P7-49); the same token twice is not a problem
    assert_eq!(
        codes(json!({"step_token": "00000000"}), Some(&want)),
        [ErrorCode::StepTokenMismatch]
    );
    assert_eq!(codes(json!({"step_token": want}), Some(&want)), []);
    assert_eq!(
        codes(json!({"d1": {"step": "pass2:c002"}}), None),
        [ErrorCode::StepMismatch]
    ); // wrapped as {doc: answer}
    assert_eq!(
        codes(Value::Null, Some("00000000")),
        [ErrorCode::StepTokenMismatch]
    );
    // a message that repeats is listed once
    assert_eq!(
        codes(json!({"d1": {"stage": "pass3"}, "stage": "pass3"}), None).len(),
        1
    );
}

#[test]
fn every_item_carries_the_step_token_of_its_own_step_and_it_moves_with_the_state() {
    let fx = Fx::new();
    let a = first_item(&fx.next("w1"));
    let tok = a["step_token"].as_str().expect("token").to_string();
    assert_eq!(tok.len(), 8);
    assert!(
        tok.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    );
    assert_eq!(
        tok,
        fx.sess()
            .step_token(Some(&crate::session::Step::probe("pass1", None)))
            .expect("token")
    );
    assert_eq!(
        fx.f()
            .get(a["work_item_id"].as_str().expect("id"), false)
            .expect("get")["work_item"]["step_token"],
        tok
    );
    fx.submit(&a, &pass1()).expect("p1");
    // a `get` after another step was accepted shows the NEW value
    let moved = fx
        .f()
        .get(a["work_item_id"].as_str().expect("id"), false)
        .expect("get");
    assert_ne!(moved["work_item"]["step_token"], json!(tok));
    let b = first_item(&fx.next("w1"));
    assert_eq!(b["inputs"]["stage"], "pass2");
    assert_ne!(b["step_token"], a["step_token"]);
}

#[test]
fn a_stale_or_foreign_token_is_refused_and_nothing_is_counted() {
    let fx = Fx::new();
    let a = first_item(&fx.next("w1"));
    let before = fx.snapshot();
    for bad in ["00000000", "ffffffff"] {
        let e = fx.submit_rel(&a, &pass1(), Some(bad)).expect_err("refused");
        assert_eq!(
            (e.code, e.code.http_status(), e.code.retryable()),
            (ErrorCode::StepTokenMismatch, 409, false)
        );
        let d = e.details.expect("details");
        assert_eq!(d["step_token"], a["step_token"]);
        assert_eq!(d["work_item_id"], a["work_item_id"]);
        assert_eq!(d["step"], "pass1");
    }
    assert_eq!(fx.snapshot(), before, "a refused token changed the state");
    // the lease stays: the right token works
    let ok = fx
        .submit_rel(&a, &pass1(), a["step_token"].as_str())
        .expect("right token");
    assert_eq!(
        (ok["accepted"].clone(), ok["attempts_used"].clone()),
        (json!(true), json!(1))
    );
}

#[test]
fn a_token_inside_the_answer_is_checked_and_two_different_tokens_are_refused() {
    let fx = Fx::new();
    let a = first_item(&fx.next("w1"));
    let mut ans = pass1();
    ans["step_token"] = json!("00000000");
    assert_eq!(
        code_of(fx.submit_rel(&a, &ans, None)),
        ErrorCode::StepTokenMismatch
    );
    assert_eq!(fx.rows("work_item_responses").len(), 0);
    // both given and different is refused too (pocfix7 P7-49): nothing is stored and no attempt is counted
    let tok = a["step_token"].as_str().expect("token");
    assert_eq!(
        code_of(fx.submit_rel(&a, &ans, Some(tok))),
        ErrorCode::StepTokenMismatch
    );
    assert_eq!(fx.rows("work_item_responses").len(), 0);
    // the same token twice is fine
    ans["step_token"] = json!(tok);
    let r = fx.submit_rel(&a, &ans, Some(tok)).expect("same token twice");
    assert_eq!(r["accepted"], json!(true));
}

#[test]
fn an_answer_naming_another_step_is_a_step_mismatch_and_wins_over_a_stale_token() {
    let fx = Fx::new();
    let a = first_item(&fx.next("w1"));
    let before = fx.snapshot();
    for naming in [
        json!({"step": "pass2:c003"}),
        json!({"stage": "pass2"}),
        json!({"step": "relations:c001"}),
    ] {
        let mut ans = pass1();
        ans.as_object_mut()
            .expect("object")
            .extend(naming.as_object().cloned().expect("object"));
        assert_eq!(code_of(fx.submit_rel(&a, &ans, None)), ErrorCode::StepMismatch);
    }
    let mut ans = pass1();
    ans["chunk"] = json!("c099");
    ans["stage"] = json!("pass1");
    // a wrong chunk is only a mismatch when the step has a chunk: pass 1 has none, so only the token speaks
    assert_eq!(
        code_of(fx.submit_rel(&a, &ans, Some("00000000"))),
        ErrorCode::StepTokenMismatch
    );
    let mut wrapped = json!({"lease": {"stage": "pass3"}});
    wrapped["lease"]["step"] = json!("pass1");
    assert_eq!(
        code_of(fx.submit_rel(&a, &wrapped, Some("00000000"))),
        ErrorCode::StepMismatch
    );
    assert_eq!(fx.snapshot(), before);
    let mut right = pass1();
    right["step"] = json!("pass1");
    right["stage"] = json!("pass1");
    assert_eq!(
        fx.submit_rel(&a, &right, None)
            .expect("naming the right step is fine")["accepted"],
        true
    );
}

#[test]
fn a_client_without_a_token_is_not_checked_and_a_moved_step_is_still_a_work_item_state() {
    let fx = Fx::new();
    let a = first_item(&fx.next("w1"));
    assert_eq!(fx.submit(&a, &pass1()).expect("no token")["accepted"], true);
    let fx = Fx::new();
    let a = first_item(&fx.next("w1"));
    passes_submit(
        &fx.sess(),
        &pass1(),
        false,
        false,
        "all",
        None,
        None,
        &fx.ws.now_iso(),
        &fx.corpus(),
    )
    .expect("cli");
    assert_eq!(
        code_of(fx.submit_rel(&a, &pass1(), a["step_token"].as_str())),
        ErrorCode::WorkItemState
    );
}

#[test]
fn the_token_is_part_of_the_idempotency_hash_only_when_present() {
    let fx = Fx::new();
    let a = first_item(&fx.next("w1"));
    let (wid, lid) = (
        a["work_item_id"].as_str().expect("id"),
        a["lease"]["lease_id"].as_str().expect("lease"),
    );
    let tok = a["step_token"].as_str();
    let one = fx
        .f()
        .submit(wid, lid, &pass1(), Some("tok-key-0001"), None, tok)
        .expect("first");
    let two = fx
        .f()
        .submit(wid, lid, &pass1(), Some("tok-key-0001"), None, tok)
        .expect("replay");
    assert_eq!(two["receipt"]["replayed"], true);
    assert_eq!(one["attempts_used"], two["attempts_used"]);
    // the same key without a token is another request
    assert_eq!(
        code_of(
            fx.f()
                .submit(wid, lid, &pass1(), Some("tok-key-0001"), None, None)
        ),
        ErrorCode::IdempotencyMismatch
    );
}

#[test]
fn relations_are_served_after_pass_3_to_any_worker_and_finish_the_document() {
    let fx = solo();
    let mut first = Some(fx.to_relations());
    let st = fx.fr().status(None).expect("status");
    let d = &st["documents"][0];
    let n = d["chunks_total"].as_u64().expect("chunks");
    assert_eq!(
        (
            d["stage"].clone(),
            d["review_done"].clone(),
            d["relations_total"].clone(),
            d["relations_done"].clone()
        ),
        (json!("extracted"), json!(n), json!(n), json!(0))
    );
    let mut done = 0;
    for _ in 0..n {
        // any worker may take it
        let it = first
            .take()
            .unwrap_or_else(|| first_item(&fx.next_rel(&format!("any-{done}"), &["extract_relations"])));
        assert_eq!(it["kind"], "extract_relations");
        assert_eq!(it["template_id"], "extract_relations");
        assert_eq!(
            it["response_schema"],
            json!({"id": "ExtractRelationsResponse", "version": 1})
        );
        assert_eq!(it["priority"], 30);
        let step = format!("relations:c{:03}", done + 1);
        assert_eq!(
            it["inputs"],
            json!({"kind": "extract_relations", "doc_id": "lease", "stage": "relations", "chunk": format!("c{:03}", done + 1), "step": step, "scope": "all"})
        );
        let ans = fx.relations_answer(&it);
        let want_facts = ans["facts"].as_array().map_or(0, Vec::len);
        let res = fx
            .submit_rel(&it, &ans, it["step_token"].as_str())
            .expect("submit");
        assert_eq!(res["accepted"], true, "{}", res["issues"]);
        assert_eq!(
            res["effects"],
            json!({"facts_stored": want_facts, "facts_staged": 0, "records_stored": 0, "entities_proposed": 0, "terms_recorded": 0, "clarifications_opened": 0})
        );
        done += 1;
        let d = fx.fr().status(None).expect("status")["documents"][0].clone();
        assert_eq!(d["relations_done"], done);
        assert_eq!(d["stage"], if done == n { "reviewed" } else { "extracted" });
    }
}

#[test]
fn the_relations_answer_goes_through_its_validator_and_the_codes_are_in_band() {
    let fx = solo();
    let it = fx.to_relations();
    assert_eq!(it["kind"], "extract_relations");
    let n = fx.relations_answer(&it)["items_checked"].clone();
    for (ans, code) in [
        (json!({}), "EMPTY_OBJECT"),
        (json!({"facts": [], "items_checked": n}), "EMPTY_ANSWER"),
        (
            json!({"facts": [], "items_checked": 999, "no_relations": true}),
            "COVERAGE_PROOF_MISMATCH",
        ),
    ] {
        let r = fx.submit_rel(&it, &ans, None).expect("in band");
        assert_eq!(r["accepted"], false);
        assert_eq!(r["issues"][0]["code"], code, "{}", r["issues"]);
    }
    let wi = fx
        .rows("work_items")
        .into_iter()
        .find(|r| r["kind"] == "extract_relations")
        .expect("item");
    assert_eq!(wi["attempts"], 3);
}

#[test]
fn relations_are_not_offered_when_the_switch_is_off_and_plan_lists_eight_kinds() {
    let fx = solo();
    let plan = fx.f().plan(None, None, None).expect("plan");
    let keys: Vec<&str> = plan["by_kind"]
        .as_object()
        .expect("by_kind")
        .keys()
        .map(String::as_str)
        .collect();
    assert_eq!(
        keys,
        [
            "categorize_document",
            "extract_chunk",
            "review_chunk",
            "extract_relations",
            "extract_links",
            "lookup",
            "clarify_group",
            "derive"
        ]
    );
    // with `relations` 0 the document is finished at pass 3
    for _ in 0..60 {
        let got = fx.next_with("solo", &[], None, None);
        let Some(it) = got["items"].get(0).cloned() else {
            break;
        };
        assert_ne!(it["kind"], "extract_relations");
        fx.submit(&it, &fx.answer_for(&it)).expect("submit");
    }
    let d = fx.f().status(None).expect("status")["documents"][0].clone();
    assert_eq!(
        (d["stage"].clone(), d["relations_total"].clone()),
        (json!("reviewed"), json!(0))
    );
}

#[test]
fn the_cli_lease_covers_the_relations_step_too() {
    use crate::tasks::Tasks;
    let mut p = WorkspacePolicies::default();
    p.lease.independent_review = false;
    p.leases = "on".into();
    let fx = Fx::with_policies(p);
    let held = fx.to_relations();
    // the work-item lease of the same step blocks a second CLI worker, and the CLI worker can take a step the items left free
    let t = Tasks::new(
        &fx.store,
        &fx.ws,
        PassConfig {
            relations: 1,
            ..cfg()
        },
    )
    .expect("tasks");
    let s = fx.sess_rel();
    let step = s.step(true, "all").expect("step");
    assert_eq!(step.stage, "relations");
    let e = t
        .cli_acquire(&s, &step, "all", "cli")
        .expect_err("held by the item's worker");
    assert!(e.message.contains("is leased by 'solo'"), "{}", e.message);
    fx.fr()
        .release(
            held["work_item_id"].as_str().expect("id"),
            held["lease"]["lease_id"].as_str().expect("lease"),
            "error",
            None,
            None,
        )
        .expect("release");
    let ls = t.cli_acquire(&s, &step, "all", "cli").expect("free now");
    assert_eq!(ls["worker_id"], "cli");
}

#[test]
fn redo_lists_the_relations_answers_as_dependents() {
    let fx = solo();
    let mut it = fx.to_relations();
    let n = fx.sess_rel().chunk_ids().expect("ids").len();
    for k in 0..n {
        if k > 0 {
            it = first_item(&fx.next_rel("solo", &[]));
        }
        let ans = fx.relations_answer(&it);
        assert_eq!(fx.submit_rel(&it, &ans, None).expect("submit")["accepted"], true);
    }
    let s = fx.sess_rel();
    let out = crate::redo::redo_step(&s, "pass2", Some("c001"), "2026-12-09T09:00:00.000000Z").expect("redo");
    let deps: Vec<String> = out["dependents"]
        .as_array()
        .expect("list")
        .iter()
        .map(|v| v.as_str().unwrap_or_default().to_string())
        .collect();
    assert!(
        deps.contains(&"pass3:c001".to_string()) && deps.contains(&"relations:c001".to_string()),
        "{deps:?}"
    );
    let s = fx.sess_rel();
    let out = crate::redo::redo_step(&s, "pass1", None, "2026-12-09T09:00:01.000000Z").expect("redo");
    let deps: Vec<&str> = out["dependents"]
        .as_array()
        .expect("list")
        .iter()
        .filter_map(Value::as_str)
        .collect();
    assert_eq!(deps.iter().filter(|d| d.starts_with("relations:")).count(), n);
}

#[test]
fn the_plan_reports_chunk_counts_and_prompt_sizes_and_writes_nothing() {
    let fx = Fx::new();
    let before = fx.snapshot();
    let pl = crate::plan::plan_doc(
        &fx.ws,
        "lease",
        &PassConfig {
            relations: 1,
            ..cfg()
        },
        &fx.store,
    )
    .expect("plan");
    let n = pl["chunks"].as_u64().expect("chunks");
    assert!(n >= 3);
    assert_eq!(pl["llm_calls"], 1 + 3 * n);
    assert_eq!(pl["compact"]["steps"], 1 + 3 * n);
    let keys: Vec<&str> = pl
        .as_object()
        .expect("object")
        .keys()
        .map(String::as_str)
        .collect();
    assert_eq!(&keys[..4], ["doc", "chars", "chunks", "kinds"]);
    assert!(pl["pass2_prompt_chars"]["min"].as_i64() <= pl["pass2_prompt_chars"]["max"].as_i64());
    assert!(
        pl["compact"]["read_total_empty_state"].as_i64() <= pl["compact"]["read_total_upper_bound"].as_i64()
    );
    assert_eq!(crate::plan::pick_docs(&fx.ws, 5).expect("pick"), ["lease"]);
    assert_eq!(fx.snapshot(), before, "plan wrote something");
}

#[test]
fn python_round_goes_to_the_even_neighbour() {
    // pick_docs spreads N documents with `round(i * (len - 1) / (n - 1))`
    fx_pick(
        &[("a", 10), ("b", 9), ("c", 8), ("d", 7), ("e", 6)],
        2,
        &["a", "e"],
    );
    fx_pick(
        &[("a", 10), ("b", 9), ("c", 8), ("d", 7), ("e", 6)],
        3,
        &["a", "c", "e"],
    );
    fx_pick(
        &[("a", 10), ("b", 9), ("c", 8), ("d", 7), ("e", 6)],
        4,
        &["a", "b", "d", "e"],
    ); // 1.33, 2.67 -> 1, 3
    fx_pick(&[("a", 10), ("b", 9), ("c", 8), ("d", 7), ("e", 6)], 1, &["a"]);
    fx_pick(&[("a", 10), ("b", 9)], 5, &["a", "b"]);
}

fn fx_pick(docs: &[(&str, usize)], n: i64, want: &[&str]) {
    let tmp = tempfile::tempdir().expect("tempdir");
    let corpus = tmp.path().join("corpus");
    std::fs::create_dir_all(corpus.join("docs")).expect("docs");
    let mut man = serde_json::Map::new();
    for (d, len) in docs {
        std::fs::write(corpus.join("docs").join(format!("{d}.md")), "x".repeat(*len)).expect("doc");
        man.insert(
            (*d).to_string(),
            json!({"file": format!("{d}.md"), "type": "NOTE", "date": "2026-01-01"}),
        );
    }
    std::fs::write(corpus.join("manifest.json"), Value::Object(man).to_string()).expect("manifest");
    let ws = Workspace::at(
        tmp.path().join("t.db"),
        &corpus,
        Some(tmp.path().to_path_buf()),
        Some("corpus"),
    );
    assert_eq!(crate::plan::pick_docs(&ws, n).expect("pick"), want, "n={n}");
}

#[test]
fn the_definitions_report_lists_unresolved_surfaces_with_their_evidence() {
    let fx = Fx::new();
    let ex = |sql: &str, p: &[Value]| {
        fx.store.execute(sql, p).expect("insert");
    };
    for (doc, chunk) in [("d1", "c001"), ("d2", "c001")] {
        ex(
            "INSERT INTO term_evidence (term_norm, term_surface, kind_guess, definition, quote, doc, chunk, definition_form, expansion) VALUES (?,?,?,?,?,?,?,?,?)",
            &[
                json!("sync engine"),
                json!("Sync Engine"),
                json!("service"),
                json!("replicates data"),
                json!("the Sync Engine copies rows"),
                json!(doc),
                json!(chunk),
                json!("inferred"),
                Value::Null,
            ],
        );
    }
    ex(
        "INSERT INTO term_evidence (term_norm, term_surface, kind_guess, definition, quote, doc, chunk, definition_form, expansion) VALUES (?,?,?,?,?,?,?,?,?)",
        &[
            json!("lonely"),
            json!("Lonely"),
            Value::Null,
            json!(""),
            json!(""),
            json!("d1"),
            json!("c001"),
            Value::Null,
            Value::Null,
        ],
    );
    let r = crate::definitions::definitions_report(&fx.store, 2, false, None).expect("report");
    assert!(
        r.starts_with(
            "# Term definition evidence\n\n1 unresolved term(s) with evidence in >= 2 document(s)."
        ),
        "{r}"
    );
    assert!(r.contains("## Sync Engine  (2 docs)\n- kind guesses: service x2\n- definitions collected:\n  - [inferred] replicates data -- d1/c001 -- \"the Sync Engine copies rows\""), "{r}");
    assert!(r.ends_with("- documents: d1, d2\n"), "{r}");
    // `min_docs` 1 shows the lonely one, with its blank kind counted as unknown
    let r = crate::definitions::definitions_report(&fx.store, 1, false, None).expect("report");
    assert!(
        r.contains("## Lonely  (1 doc)\n- kind guesses: unknown x1\n- no definition collected"),
        "{r}"
    );
    // a resolvable surface is not unresolved
    let ents: Vec<String> = vec!["Sync Engine".into()];
    fx.store
        .add_entity("syncengine", "Service", "Sync Engine", &ents)
        .expect("entity");
    let r = crate::definitions::definitions_report(&fx.store, 1, false, None).expect("report");
    assert!(!r.contains("Sync Engine  ("), "{r}");
    assert!(
        crate::definitions::definitions_report(&fx.store, 5, false, None)
            .expect("report")
            .ends_with("\n_Nothing to review._\n")
    );
}

#[test]
fn explicit_pass_overrides_beat_the_policy_even_at_their_default_value() {
    // `PassConfig.of([("relations", 1), ("review", 1)], relations=0)` -> relations 0, review 1 (Python 3.9, cbcfe24)
    let pol = vec![
        ("relations".to_string(), 1),
        ("review".to_string(), 1),
        ("chunk_target".to_string(), 2000),
    ];
    let cfg = PassConfig::default()
        .with_overrides(&serde_json::json!({"relations": 0}))
        .with_policy(&pol);
    assert_eq!((cfg.relations, cfg.review, cfg.chunk_target), (0, 1, 2000));
    let of = PassConfig::of(&pol, &serde_json::json!({"relations": 0, "chunk_target": null}));
    assert_eq!((of.relations, of.review, of.chunk_target), (0, 1, 2000));
    // the policy itself is not marked explicit by `of`
    assert!(PassConfig::of(&pol, &serde_json::json!({})).explicit.is_empty());
    // a field assigned directly (not through with_overrides) still counts when it differs from the default
    let direct = PassConfig {
        review: 1,
        ..PassConfig::default()
    }
    .with_policy(&[("review".to_string(), 0)]);
    assert_eq!(direct.review, 1);
    assert_eq!(PassConfig::default().with_policy(&pol).relations, 1);
}
