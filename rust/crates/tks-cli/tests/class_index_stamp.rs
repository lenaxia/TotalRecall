//! ST-1 class test: an in-place edit of any value the search index reads is seen by the next read. Before ST-1 the index's
//! validity stamp hashed only row ids and the owner / subject entity columns (`search._stamp` of the reference), so an UPDATE of a
//! commitment's text, date, status, due or `stated_by` (the daily finish's `commitments fix apply`, a restate, a post-pass, a
//! review answer) kept the stamp: a new process loaded the persisted index of the old values and a long-running MCP server kept
//! its in-memory one. Found by swap8 after `commitments fix apply`: search showed the row with its old date and no `stated_by`.
//!
//! Every edit kind below is followed by `search`, `recall` and `entity` reads, each through the CLI (a new process every read) and
//! through ONE `tks mcp` session that lives for the whole test; each must show the new values. The near misses (a no-op UPDATE, a
//! repeated `fix apply`, a write to a row or table the index does not read, a `fix plan`) must neither change an answer nor rebuild
//! the index (its file keeps its inode and modification time). The whole round runs again after 14 unrelated documents are added
//! (corpus growth). Invented names, dates in 2029-2031, documents of five kinds.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::too_many_lines,
    clippy::needless_pass_by_value,
    clippy::many_single_char_names,
    clippy::similar_names,
    clippy::type_complexity
)] // class tests: a test fails by panicking; tables of generated edits

use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use tks_store::Store as _;

fn tks() -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_tks"));
    c.env_remove("TKS_HTTP_TOKEN")
        .env_remove("TKS_CORPUS")
        .env_remove("TKS_DB")
        .env_remove("TKS_INDEX_CACHE")
        .stdin(Stdio::null());
    c
}

fn cli(ws: &Path, args: &[&str]) -> Value {
    let out = tks().arg("--workspace").arg(ws).args(args).output().unwrap();
    assert!(
        out.status.success(),
        "{args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout)
        .unwrap_or_else(|e| panic!("{args:?}: {e}: {}", String::from_utf8_lossy(&out.stdout)))
}

fn cli_text(ws: &Path, args: &[&str]) -> String {
    let out = tks().arg("--workspace").arg(ws).args(args).output().unwrap();
    assert!(
        out.status.success(),
        "{args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).into_owned()
}

struct Mcp {
    child: std::process::Child,
    out: BufReader<std::process::ChildStdout>,
    n: u64,
}

impl Mcp {
    fn start(ws: &Path) -> Self {
        let mut child = tks()
            // read-only: the CLI writes (`commitments fix apply`, ...) while this session lives, and a writable session would
            // hold the workspace lock (lock-fix) and refuse them with WORKSPACE_LOCKED
            .args(["mcp", "--workspace", ws.to_str().unwrap(), "--read-only"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let out = BufReader::new(child.stdout.take().unwrap());
        let mut m = Self { child, out, n: 0 };
        m.rpc(
            "initialize",
            json!({"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "st1", "version": "1"}}),
        );
        m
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

    fn tool(&mut self, name: &str, args: Value) -> Value {
        let r = self.rpc("tools/call", json!({"name": name, "arguments": args}));
        assert!(r.get("result").is_some(), "{name} {args}: {r}");
        r["result"]["structuredContent"].clone()
    }
}

impl Drop for Mcp {
    fn drop(&mut self) {
        drop(self.child.stdin.take());
        let _ = self.child.wait();
    }
}

/// The generated workspace: documents of five kinds, one commitment row per edit kind, facts, a staged fact, a dismissed fact.
struct Fixture {
    _tmp: tempfile::TempDir,
    ws: PathBuf,
    d: tks_l1::Dispatcher,
}

struct Doc {
    id: &'static str,
    kind: &'static str,
    date: &'static str,
    text: &'static str,
    records: Value,
    facts: Value,
}

fn docs() -> Vec<Doc> {
    vec![
        Doc {
            id: "m1",
            kind: "STT_SUMMARY",
            date: "2030-03-04",
            text: "Kestrel sync\nAttendees: Tobin Ashgrove, Ilse Varga\n\nKestrel owns the Larkspur service.\n\nAction items\n\
                   - Tobin Ashgrove will draft the Larkspur rollout checklist by 2030-06-03.\n",
            records: json!([{"kind": "action", "text": "Tobin drafts the Larkspur rollout checklist", "owner": "Tobin Ashgrove",
                             "quote": "Tobin Ashgrove will draft the Larkspur rollout checklist by 2030-06-03.", "status": "open",
                             "due": "2030-06-03"}]),
            facts: json!([{"subject": "kestrel", "predicate": "owns", "object": "larkspur", "object_kind": "entity",
                           "quote": "Kestrel owns the Larkspur service."}]),
        },
        Doc {
            id: "t1",
            kind: "TICKET",
            date: "2030-03-12",
            text: "Source: ticket\nSubject: Fenwick import lag\nDate: 2030-03-12\n\nIlse Varga owns the Fenwick importer.\n\n\
                   --- ilse @ 2030-03-05T09:00:00Z (correspondence)\nIlse Varga will rerun the Fenwick import job.\n",
            records: json!([{"kind": "action", "text": "Ilse reruns the Fenwick import job", "owner": "Ilse Varga",
                             "quote": "Ilse Varga will rerun the Fenwick import job.", "status": "open",
                             "stated_by": "ilse", "stated_at": "2030-03-05"}]),
            facts: json!([{"subject": "ilse", "predicate": "owns", "object": "fenwick", "object_kind": "entity",
                           "quote": "Ilse Varga owns the Fenwick importer."}]),
        },
        Doc {
            id: "e1",
            kind: "EMAIL",
            date: "2030-03-20",
            text: "Subject: RE: Marrow budget\n\n--- Pell, Ansa <ansa@example.net> @ 2030-03-14T10:00:00Z\n\
                   Tobin, can you send the Marrow budget sheet before the quarterly review?\n\n\
                   --- Ashgrove, Tobin <tobin@example.net> @ 2030-03-20T11:00:00Z\nThanks, on it.\n",
            // no stated_by: the stated_by fix rule reads it from the block header (the real writer of this edit kind)
            records: json!([{"kind": "action", "text": "Tobin sends the Marrow budget sheet", "owner": "Tobin Ashgrove",
                             "quote": "Tobin, can you send the Marrow budget sheet before the quarterly review?", "status": "open"}]),
            facts: json!([]),
        },
        Doc {
            id: "g1",
            kind: "DESIGN_DOC",
            date: "2030-04-02",
            text: "# Design: Quarry storage tiers\n\n| Step | Owner |\n|---|---|\n| Migrate the Quarry export | Ilse Varga |\n",
            records: json!([{"kind": "milestone", "text": "Migrate the Quarry export", "owner": "Ilse Varga",
                             "quote": "| Migrate the Quarry export | Ilse Varga |", "status": "planned"}]),
            facts: json!([]),
        },
        Doc {
            id: "c1",
            kind: "CHAT",
            date: "2030-04-09",
            text: "Source: slack\n\n--- Ilse Varga @ 2030-04-08T15:00:00Z\nSomeone should archive the Thistle dashboards.\n\
                   The Ombra cluster status is at risk.\nThe Pellucid cluster status is paused.\n",
            records: json!([{"kind": "action", "text": "archive the Thistle dashboards", "owner": "someone",
                             "quote": "Someone should archive the Thistle dashboards.", "status": "open",
                             "stated_by": "Ilse Varga", "stated_at": "2030-04-08"}]),
            facts: json!([{"subject": "Ombra cluster", "predicate": "status", "object": "at risk", "object_kind": "literal",
                           "quote": "The Ombra cluster status is at risk."},
                          {"subject": "Pellucid cluster", "predicate": "status", "object": "paused", "object_kind": "literal",
                           "quote": "The Pellucid cluster status is paused."}]),
        },
    ]
}

fn fixture() -> Fixture {
    let tmp = tempfile::tempdir().unwrap();
    let seed = tmp.path().join("seed.json");
    std::fs::write(
        &seed,
        json!({"persons": {"tobin": {"type": "Person", "name": "Tobin Ashgrove", "aliases": ["Tobin Ashgrove", "Tobin", "Ashgrove, Tobin"]},
                           "ilse": {"type": "Person", "name": "Ilse Varga", "aliases": ["Ilse Varga", "Ilse", "ilse"]}},
               "teams": {"kestrel": {"type": "Team", "name": "Kestrel", "aliases": ["Kestrel"]}},
               "services": {"larkspur": {"type": "Service", "name": "Larkspur", "aliases": ["Larkspur"]},
                            "fenwick": {"type": "Service", "name": "Fenwick importer", "aliases": ["Fenwick importer", "Fenwick"]}}})
        .to_string(),
    )
    .unwrap();
    let ws = tmp.path().join("ws");
    let out = tks()
        .args(["init", ws.to_str().unwrap(), "--seed", seed.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let w = tks_workspace::Workspace::open(&ws, false, None).unwrap();
    let t = tks_engine::facade::Tks::open(w, false).unwrap();
    tks_l1::register(&t);
    let mut d = tks_l1::Dispatcher::new(t, tks_tasks::PassConfig::default(), false);
    for doc in docs() {
        put(&mut d, &doc);
    }
    // a rejected staged fact: a row the index does not read (a near miss edits it)
    let n = d
        .tks
        .store
        .execute(
            "UPDATE staged_facts SET status='rejected' WHERE source_spans_json LIKE '%Pellucid cluster%'",
            &[],
        )
        .unwrap();
    assert_eq!(n, 1);
    Fixture { _tmp: tmp, ws, d }
}

fn put(d: &mut tks_l1::Dispatcher, doc: &Doc) {
    d.call(
        "poc.ingest_doc",
        &json!({"text": doc.text, "source": format!("{}.md", doc.id), "date": doc.date, "doc_id": doc.id,
                "source_type": doc.kind}),
    )
    .or_else(|_| {
        d.call(
            "poc.ingest_doc",
            &json!({"text": doc.text, "source": format!("{}.md", doc.id), "date": doc.date, "doc_id": doc.id}),
        )
    })
    .unwrap();
    let facts: Vec<Value> = doc
        .facts
        .as_array()
        .unwrap()
        .iter()
        .map(|f| {
            let mut f = f.clone();
            for (k, v) in [
                ("assertion_mode", json!("OBSERVATION")),
                ("time_resolution", json!("EXPLICIT_DATE")),
                ("valid_from", json!(doc.date)),
                ("qualifiers", json!({})),
                ("supersedes", Value::Null),
            ] {
                f[k] = v;
            }
            f
        })
        .collect();
    if !facts.is_empty() {
        d.call(
            "poc.apply_response",
            &json!({"doc_id": doc.id, "response": {"facts": facts}}),
        )
        .unwrap();
    }
    if doc.records.as_array().is_some_and(|a| !a.is_empty()) {
        let meta = json!({"date": doc.date, "type": doc.kind, "file": format!("{}.md", doc.id)});
        let mut stats = tks_engine::commitments::DocStats::default();
        let mut errors = Vec::new();
        d.tks.store.ensure_commitments().unwrap();
        tks_engine::commitments::apply_doc(
            &d.tks.store,
            &d.tks.ws,
            tks_engine::commitments::DocInput {
                id: doc.id,
                meta: &meta,
                text: doc.text,
            },
            &json!({"records": doc.records}),
            &mut errors,
            &mut stats,
        )
        .unwrap();
        assert!(errors.is_empty(), "{errors:?}");
    }
}

impl Fixture {
    fn exec(&self, sql: &str, params: &[Value]) -> usize {
        self.d.tks.store.execute(sql, params).unwrap()
    }

    fn one(&self, sql: &str, params: &[Value]) -> String {
        let r = self.d.tks.store.query(sql, params).unwrap();
        assert_eq!(r.len(), 1, "{sql} {params:?}: {r:?}");
        r[0].values().next().unwrap().as_str().unwrap().to_string()
    }

    fn rec(&self, quote_part: &str) -> String {
        self.one(
            "SELECT rec_id FROM commitments WHERE quote LIKE ?",
            &[json!(format!("%{quote_part}%"))],
        )
    }

    fn fact(&self, table: &str, quote_part: &str) -> String {
        self.one(
            &format!("SELECT fact_id FROM {table} WHERE source_spans_json LIKE ?"),
            &[json!(format!("%{quote_part}%"))],
        )
    }

    /// The search index files (one per binary version, MV-1) and their (inode, modification time): a rebuild writes a new file by a
    /// rename.
    fn index_sig(&self) -> Option<std::collections::BTreeMap<PathBuf, (u64, std::time::SystemTime)>> {
        use std::os::unix::fs::MetadataExt as _;
        let mut stack = vec![self.ws.clone()];
        let mut found = std::collections::BTreeMap::new();
        while let Some(dir) = stack.pop() {
            for e in std::fs::read_dir(&dir).unwrap().flatten() {
                let m = e.metadata().unwrap();
                let n = e.file_name().to_string_lossy().into_owned();
                if m.is_dir() {
                    stack.push(e.path());
                } else if n.starts_with("search_index") && e.path().extension().is_some_and(|x| x == "bin") {
                    found.insert(e.path(), (m.ino(), m.modified().unwrap()));
                }
            }
        }
        (!found.is_empty()).then_some(found)
    }
}

/// What a read must show of the row `id` after the edit.
#[derive(Clone)]
enum Want {
    /// the row is there and each `(field, value)` it carries is as given (a field the read does not show is skipped; at least one
    /// of them must be shown)
    Fields(Vec<(&'static str, Value)>),
    /// the row is there
    Present,
    /// the row is not there
    Absent,
}

/// Every object of `v` whose `id` (or `rec_id` / `fact_id`) is `id`.
fn objects_with_id<'v>(v: &'v Value, id: &str, out: &mut Vec<&'v serde_json::Map<String, Value>>) {
    match v {
        Value::Object(m) => {
            if ["id", "rec_id", "fact_id"]
                .iter()
                .any(|k| m.get(*k).and_then(Value::as_str) == Some(id))
            {
                out.push(m);
            }
            for x in m.values() {
                objects_with_id(x, id, out);
            }
        }
        Value::Array(a) => {
            for x in a {
                objects_with_id(x, id, out);
            }
        }
        _ => {}
    }
}

/// The field of a row under any of the names the reads give it.
fn field<'m>(m: &'m serde_json::Map<String, Value>, f: &str) -> Option<&'m Value> {
    let alts: &[&str] = match f {
        "text" => &["text", "claim", "summary"],
        "date" => &["date", "event_date"],
        other => return m.get(other),
    };
    alts.iter().find_map(|k| m.get(*k))
}

fn check(what: &str, answer: &Value, id: &str, want: &Want, bad: &mut Vec<String>) {
    let mut hits = Vec::new();
    objects_with_id(answer, id, &mut hits);
    match want {
        Want::Absent => {
            if !hits.is_empty() {
                bad.push(format!("{what}: {id} still shown"));
            }
        }
        Want::Present => {
            if hits.is_empty() {
                bad.push(format!("{what}: {id} not shown"));
            }
        }
        Want::Fields(fs) => {
            if hits.is_empty() {
                bad.push(format!("{what}: {id} not shown"));
                return;
            }
            let mut shown = 0;
            for (f, v) in fs {
                // every object of the row the read shows must agree (a page may show a row twice: a group and a `later`)
                for m in &hits {
                    match field(m, f) {
                        Some(got) => {
                            shown += 1;
                            if got != v {
                                bad.push(format!("{what}: {id}.{f} = {got}, want {v}"));
                            }
                        }
                        // a lean row leaves out a null field: absent is the null it wants
                        None if v.is_null() => shown += 1,
                        None => {}
                    }
                }
            }
            if shown == 0 {
                bad.push(format!(
                    "{what}: {id} shows none of {:?}",
                    fs.iter().map(|x| x.0).collect::<Vec<_>>()
                ));
            }
        }
    }
}

/// One edit kind: its name (the writer it stands for), the edit, and the reads that must show it.
struct Edit {
    name: String,
    id: String,
    search: &'static str,
    recall: Option<&'static str>,
    entity: Option<&'static str>,
    want: Want,
}

fn reads(f: &Fixture, mcp: &mut Mcp, e: &Edit, bad: &mut Vec<String>) {
    let w = &f.ws;
    let a = cli(w, &["search", e.search, "--limit", "50", "--json"]);
    check(&format!("{} cli search", e.name), &a, &e.id, &e.want, bad);
    let a = mcp.tool("tks_search", json!({"text": e.search, "limit": 50, "full": true}));
    check(&format!("{} mcp search", e.name), &a, &e.id, &e.want, bad);
    if let Some(q) = e.recall {
        let a = cli(w, &["recall", q, "--json"]);
        check(&format!("{} cli recall", e.name), &a, &e.id, &e.want, bad);
        let a = mcp.tool("tks_recall", json!({"question": q, "full": true}));
        check(&format!("{} mcp recall", e.name), &a, &e.id, &e.want, bad);
    }
    if let Some(s) = e.entity {
        let a = cli(w, &["entity", s, "--json"]);
        check(&format!("{} cli entity", e.name), &a, &e.id, &e.want, bad);
        let a = mcp.tool("tks_entity", json!({"surface": s}));
        check(&format!("{} mcp entity", e.name), &a, &e.id, &e.want, bad);
    }
}

/// The answers of every read of the round (for the near misses: nothing may change).
fn all_answers(f: &Fixture, mcp: &mut Mcp) -> Vec<Value> {
    let mut out = Vec::new();
    for q in [
        "Larkspur rollout checklist",
        "Fenwick import job",
        "Marrow budget sheet",
        "Quarry export",
        "Thistle dashboards",
        "Ombra cluster",
    ] {
        out.push(cli(&f.ws, &["search", q, "--limit", "50", "--json"]));
        out.push(mcp.tool("tks_search", json!({"text": q, "limit": 50, "full": true})));
    }
    out.push(cli(&f.ws, &["entity", "Tobin Ashgrove", "--json"]));
    out.push(mcp.tool("tks_entity", json!({"surface": "Ilse Varga"})));
    out.push(mcp.tool(
        "tks_recall",
        json!({"question": "Who will rerun the Fenwick import job?", "full": true}),
    ));
    out
}

/// A no-op write: nothing any read shows may change, and the index is not rebuilt (by the CLI or by the MCP session).
fn near_miss(
    f: &mut Fixture,
    mcp: &mut Mcp,
    name: &str,
    write: &dyn Fn(&mut Fixture),
    bad: &mut Vec<String>,
) {
    let before = all_answers(f, mcp);
    let sig = f.index_sig();
    assert!(sig.is_some(), "the index is on disk before {name}");
    write(f);
    let after = all_answers(f, mcp);
    if f.index_sig() != sig {
        bad.push(format!("near miss {name}: the index was rebuilt"));
    }
    for (i, (a, b)) in before.iter().zip(&after).enumerate() {
        if a != b {
            bad.push(format!("near miss {name}: answer {i} changed"));
        }
    }
}

fn round(f: &mut Fixture, mcp: &mut Mcp, r: usize, bad: &mut Vec<String>) {
    let ws = f.ws.clone();
    let w = ws.to_str().unwrap().to_string();
    let y = 2029 + r; // the values of this round
    let ids = (
        f.rec("Larkspur rollout checklist"),
        f.rec("Fenwick import job"),
        f.rec("Marrow budget sheet"),
        f.rec("Migrate the Quarry export"),
        f.rec("Thistle dashboards"),
    );
    let (r_due, r_status, r_mail, r_design, r_chat) = ids;
    let f_owns = f.fact("facts", "Kestrel owns the Larkspur service.");
    let f_fen = f.fact("facts", "Ilse Varga owns the Fenwick importer.");
    let s_ombra = f.fact("staged_facts", "The Ombra cluster status is at risk.");
    // warm both read paths on the current state (the disk index and the session's in-memory one)
    let _ = all_answers(f, mcp);

    let mut edits: Vec<(Edit, Box<dyn Fn(&mut Fixture)>)> = Vec::new();
    // 1. commitments fix apply (the stated_by rule; the real writer, through the CLI)
    {
        let plan = ws.join(format!("plan{r}.json"));
        let undo = ws.join(format!("undo{r}.json"));
        let (p, u, wsx) = (plan.clone(), undo.clone(), ws.clone());
        edits.push((
            Edit {
                name: format!("r{r} fix apply stated_by (mail)"),
                id: r_mail.clone(),
                search: "Marrow budget sheet",
                recall: Some("Who asked Tobin for the Marrow budget sheet?"),
                entity: Some("Tobin Ashgrove"),
                want: Want::Fields(vec![
                    ("stated_by", json!("Pell, Ansa")),
                    ("date", json!("2030-03-14")),
                ]),
            },
            Box::new(move |_f| {
                let s = cli_text(
                    &wsx,
                    &[
                        "commitments",
                        "fix",
                        "plan",
                        "--rules",
                        "stated_by",
                        // D58: the second round re-applies what the first round's undo took back; a person's undo sticks, so
                        // that is a re-apply by hand
                        "--include-undone",
                        "--out",
                        p.to_str().unwrap(),
                    ],
                );
                assert!(
                    s.contains("stated_by"),
                    "the stated_by rule proposes the mail row: {s}"
                );
                cli_text(
                    &wsx,
                    &[
                        "commitments",
                        "fix",
                        "apply",
                        "--plan",
                        p.to_str().unwrap(),
                        "--undo-file",
                        u.to_str().unwrap(),
                    ],
                );
            }),
        ));
        // 2. commitments fix undo (the real writer): every touched row back
        let (u2, wsx) = (undo.clone(), ws.clone());
        edits.push((
            Edit {
                name: format!("r{r} fix undo (mail)"),
                id: r_mail.clone(),
                search: "Marrow budget sheet",
                recall: Some("Who asked Tobin for the Marrow budget sheet?"),
                entity: Some("Tobin Ashgrove"),
                want: Want::Fields(vec![("stated_by", Value::Null), ("date", json!("2030-03-20"))]),
            },
            Box::new(move |_f| {
                cli_text(&wsx, &["commitments", "fix", "undo", u2.to_str().unwrap()]);
            }),
        ));
    }
    // 3. status (the status / thread fix rules, a review correction): ticket thread
    let rs = r_status.clone();
    edits.push((
        Edit {
            name: format!("r{r} status (ticket)"),
            id: r_status.clone(),
            search: "Fenwick import job",
            recall: Some("Who will rerun the Fenwick import job?"),
            entity: Some("Ilse Varga"),
            want: Want::Fields(vec![("status", json!(if r == 0 { "done" } else { "blocked" }))]),
        },
        Box::new(move |f| {
            f.exec(
                "UPDATE commitments SET status=? WHERE rec_id=?",
                &[json!(if r == 0 { "done" } else { "blocked" }), json!(rs)],
            );
        }),
    ));
    // 4. due (the due fix rule, dueresolve post-pass): meeting notes
    let (rd, due) = (r_due.clone(), format!("{}-01-15", y + 1));
    edits.push((
        Edit {
            name: format!("r{r} due (meeting)"),
            id: r_due.clone(),
            search: "Larkspur rollout checklist",
            recall: Some("When is the Larkspur rollout checklist due?"),
            entity: Some("Tobin Ashgrove"),
            want: Want::Fields(vec![("due", json!(due.clone()))]),
        },
        Box::new(move |f| {
            f.exec(
                "UPDATE commitments SET due=?, due_raw=? WHERE rec_id=?",
                &[json!(due), json!(due), json!(rd)],
            );
        }),
    ));
    // 5. text (the layout fix rule, a reconcile): design table row; the new word is found, the old one no longer
    let (rt, word) = (r_design.clone(), if r == 0 { "Wrenfield" } else { "Saltmarsh" });
    edits.push((
        Edit {
            name: format!("r{r} text (design table)"),
            id: r_design.clone(),
            search: if r == 0 {
                "Quarry export Wrenfield"
            } else {
                "Quarry export Saltmarsh"
            },
            recall: None,
            entity: Some("Ilse Varga"),
            want: Want::Fields(vec![(
                "text",
                json!(format!("Migrate the Quarry export to {word}")),
            )]),
        },
        Box::new(move |f| {
            f.exec(
                "UPDATE commitments SET text=? WHERE rec_id=?",
                &[json!(format!("Migrate the Quarry export to {word}")), json!(rt)],
            );
        }),
    ));
    // 6. stated_at and stated_by (the thread post-pass, a restate of a stored row): chat
    let (rc, day) = (r_chat.clone(), format!("{y}-11-02"));
    edits.push((
        Edit {
            name: format!("r{r} stated_at (chat)"),
            id: r_chat.clone(),
            search: "Thistle dashboards",
            recall: Some("Who should archive the Thistle dashboards?"),
            entity: None,
            want: Want::Fields(vec![
                ("date", json!(day.clone())),
                ("stated_by", json!("Tobin Ashgrove")),
            ]),
        },
        Box::new(move |f| {
            f.exec(
                "UPDATE commitments SET stated_at=?, stated_by='Tobin Ashgrove' WHERE rec_id=?",
                &[json!(day), json!(rc)],
            );
        }),
    ));
    // 7. owner_surface (fixowners / inferowners post-passes): chat, the owner stays unresolved
    let rc2 = r_chat.clone();
    let surf = if r == 0 {
        "Ilse Varga team"
    } else {
        "the Thistle owners"
    };
    edits.push((
        Edit {
            name: format!("r{r} owner_surface (chat)"),
            id: r_chat.clone(),
            search: "Thistle dashboards",
            recall: None,
            entity: None,
            want: Want::Fields(vec![("owner_surface", json!(surf))]),
        },
        Box::new(move |f| {
            f.exec(
                "UPDATE commitments SET owner_surface=? WHERE rec_id=?",
                &[json!(surf), json!(rc2)],
            );
        }),
    ));
    // 8. a fact's date (restate of a stored fact): meeting
    let (fo, obs) = (f_owns.clone(), format!("{y}-02-27"));
    edits.push((
        Edit {
            name: format!("r{r} fact observed_at (meeting)"),
            id: f_owns.clone(),
            search: "Kestrel owns Larkspur",
            recall: None,
            entity: None,
            want: Want::Fields(vec![("date", json!(obs.clone()))]),
        },
        Box::new(move |f| {
            f.exec(
                "UPDATE facts SET observed_at=? WHERE fact_id=?",
                &[json!(format!("{obs}T00:00:00Z")), json!(fo)],
            );
        }),
    ));
    // 9. a staged fact's value (a review correction of an open staged fact): chat
    let (so, val) = (s_ombra.clone(), if r == 0 { "on track" } else { "blocked" });
    edits.push((
        Edit {
            name: format!("r{r} staged object (chat)"),
            id: s_ombra.clone(),
            search: "Ombra cluster",
            recall: None,
            entity: None,
            want: Want::Fields(vec![("object", json!(val))]),
        },
        Box::new(move |f| {
            f.exec(
                "UPDATE staged_facts SET object=? WHERE fact_id=?",
                &[json!(val), json!(so)],
            );
        }),
    ));
    // 10. an entity renamed in place (a review answer, registry rename): the fact is found by the new name
    let new_name = if r == 0 { "Halyard" } else { "Gannetry" };
    edits.push((
        Edit {
            name: format!("r{r} entity name (registry)"),
            id: f_owns.clone(),
            search: new_name,
            recall: None,
            entity: None,
            want: Want::Present,
        },
        Box::new(move |f| {
            f.exec(
                "UPDATE entities SET name=? WHERE entity_id='kestrel'",
                &[json!(new_name)],
            );
        }),
    ));
    // 11. an alias edited in place (a review answer, alias correction): the Fenwick fact is found by the new alias
    let (old_alias, new_alias) = if r == 0 {
        ("Fenwick", "Brackenfold")
    } else {
        ("Brackenfold", "Mossgate")
    };
    edits.push((
        Edit {
            name: format!("r{r} alias (registry)"),
            id: f_fen.clone(),
            search: new_alias,
            recall: None,
            entity: None,
            want: Want::Present,
        },
        Box::new(move |f| {
            f.exec(
                "UPDATE entity_aliases SET alias=? WHERE entity_id='fenwick' AND alias=?",
                &[json!(new_alias), json!(old_alias)],
            );
        }),
    ));
    // 12. a dismissal moved in place (an event row rewritten): the Fenwick fact is dismissed, then the event is pointed at the
    // Kestrel fact, which disappears (the Fenwick fact comes back)
    let (fk_owns, fk_fen) = (
        f.one("SELECT claim_key FROM facts WHERE fact_id=?", &[json!(f_owns)]),
        f.one("SELECT claim_key FROM facts WHERE fact_id=?", &[json!(f_fen)]),
    );
    let (to, from) = (fk_owns.clone(), fk_fen);
    edits.push((
        Edit {
            name: format!("r{r} dismissal moved (events)"),
            id: f_owns.clone(),
            search: "Kestrel owns Larkspur",
            recall: None,
            entity: None,
            want: Want::Absent,
        },
        Box::new(move |f| {
            f.d.call(
                "facts.dismiss",
                &json!({"claim_key": from, "reason": "class test"}),
            )
            .unwrap();
            let n = f.exec(
                "UPDATE events SET claim_key=? WHERE kind='JUNK' AND claim_key=?",
                &[json!(to), json!(from)],
            );
            assert_eq!(n, 1);
        }),
    ));
    // 13. the dismissal undone (its event row removed): the Kestrel fact is back
    let back = fk_owns;
    edits.push((
        Edit {
            name: format!("r{r} dismissal undone (events)"),
            id: f_owns.clone(),
            search: "Kestrel owns Larkspur",
            recall: None,
            entity: None,
            want: Want::Present,
        },
        Box::new(move |f| {
            assert_eq!(
                f.exec(
                    "DELETE FROM events WHERE kind='JUNK' AND claim_key=?",
                    &[json!(back)]
                ),
                1
            );
        }),
    ));

    // 14. an edit while the change counters are gone (a full ANALYZE drops them, LV-2): the content is read in full
    let ra = r_status.clone();
    edits.push((
        Edit {
            name: format!("r{r} status without the change counters (ticket)"),
            id: r_status.clone(),
            search: "Fenwick import job",
            recall: Some("Who will rerun the Fenwick import job?"),
            entity: Some("Ilse Varga"),
            want: Want::Fields(vec![("status", json!("paused"))]),
        },
        Box::new(move |f| {
            f.d.tks.store.execute_batch("ANALYZE").unwrap();
            f.exec(
                "UPDATE commitments SET status='paused' WHERE rec_id=?",
                &[json!(ra)],
            );
        }),
    ));

    // 15. an edit rolled back after a read inside its unit of work (that read saw the uncommitted value and the uncommitted counter
    // bump), then another edit committed: every read, in this process too, shows the committed value
    {
        // the counters as a writer's open installs them (edit 14 of the previous round dropped them)
        tks_engine::read::ensure_table_versions(&f.d.tks.store).unwrap();
        assert!(tks_engine::read::table_versions(&f.d.tks.store).is_some());
        f.d.tks.store.begin().unwrap();
        f.d.tks
            .store
            .execute(
                "UPDATE commitments SET status='blocked' WHERE rec_id=?",
                &[json!(r_status)],
            )
            .unwrap();
        let _ =
            f.d.call(
                "facts.search",
                &json!({"text": "Fenwick import job", "limit": 50}),
            )
            .unwrap();
        f.d.tks.store.rollback().unwrap();
        f.exec(
            "UPDATE commitments SET status='planned' WHERE rec_id=?",
            &[json!(r_status)],
        );
        let e = Edit {
            name: format!("r{r} status after a rolled-back edit (ticket)"),
            id: r_status.clone(),
            search: "Fenwick import job",
            recall: Some("Who will rerun the Fenwick import job?"),
            entity: Some("Ilse Varga"),
            want: Want::Fields(vec![("status", json!("planned"))]),
        };
        reads(f, mcp, &e, bad);
        let a =
            f.d.call(
                "facts.search",
                &json!({"text": "Fenwick import job", "limit": 50}),
            )
            .unwrap();
        check(&format!("{} in-process search", e.name), &a, &e.id, &e.want, bad);
    }

    for (e, write) in &edits {
        write(f);
        reads(f, mcp, e, bad);
    }

    // the near misses: no answer changes, the index is not rebuilt
    let rid = r_due.clone();
    near_miss(
        f,
        mcp,
        &format!("r{r} no-op UPDATE of a commitment"),
        &|f| {
            assert_eq!(
                f.exec(
                    "UPDATE commitments SET text=text, due=due WHERE rec_id=?",
                    &[json!(rid)]
                ),
                1
            );
        },
        bad,
    );
    near_miss(
        f,
        mcp,
        &format!("r{r} a staged row the index does not read"),
        &|f| {
            let v = if r == 0 { "blocked" } else { "paused" };
            assert_eq!(
                f.exec(
                    "UPDATE staged_facts SET object=? WHERE status='rejected'",
                    &[json!(v)]
                ),
                1
            );
        },
        bad,
    );
    near_miss(
        f,
        mcp,
        &format!("r{r} a table the index does not read"),
        &|f| {
            f.exec("UPDATE documents SET doc_id=doc_id", &[]);
        },
        bad,
    );
    let wsx = w.clone();
    near_miss(
        f,
        mcp,
        &format!("r{r} fix plan (reads only)"),
        &|_f| {
            cli_text(
                Path::new(&wsx),
                &[
                    "commitments",
                    "fix",
                    "plan",
                    "--out",
                    Path::new(&wsx).join("plan-nm.json").to_str().unwrap(),
                ],
            );
        },
        bad,
    );
    let wsx = w.clone();
    near_miss(
        f,
        mcp,
        &format!("r{r} fix apply that changes nothing"),
        &|_f| {
            let p = Path::new(&wsx).join(format!("plan-empty{r}.json"));
            // a plan of the rules that propose nothing on these rows
            cli_text(
                Path::new(&wsx),
                &[
                    "commitments",
                    "fix",
                    "plan",
                    "--rules",
                    "template",
                    "--out",
                    p.to_str().unwrap(),
                ],
            );
            cli_text(
                Path::new(&wsx),
                &[
                    "commitments",
                    "fix",
                    "apply",
                    "--plan",
                    p.to_str().unwrap(),
                    "--undo-file",
                    Path::new(&wsx)
                        .join(format!("undo-empty{r}.json"))
                        .to_str()
                        .unwrap(),
                ],
            );
        },
        bad,
    );
}

/// Corpus growth: unrelated documents with facts and commitment rows.
fn grow(f: &mut Fixture, n: usize) {
    let kinds = ["STT_SUMMARY", "TICKET", "EMAIL", "DESIGN_DOC", "CHAT"];
    for i in 0..n {
        let id: &'static str = Box::leak(format!("x{i}").into_boxed_str());
        let quote: &'static str =
            Box::leak(format!("Orrin Tull will file the Bellweather report {i}.").into_boxed_str());
        let text: &'static str = Box::leak(format!("Bellweather notes {i}\n\n{quote}\n").into_boxed_str());
        let date: &'static str = Box::leak(format!("2031-01-{:02}", i + 1).into_boxed_str());
        put(
            &mut f.d,
            &Doc {
                id,
                kind: kinds[i % kinds.len()],
                date,
                text,
                records: json!([{"kind": "action", "text": format!("file the Bellweather report {i}"), "owner": "Orrin Tull",
                                 "quote": quote, "status": "open"}]),
                facts: json!([]),
            },
        );
    }
}

#[test]
fn class_an_in_place_edit_is_seen_by_every_read() {
    let mut f = fixture();
    let mut mcp = Mcp::start(&f.ws);
    let mut bad = Vec::new();
    round(&mut f, &mut mcp, 0, &mut bad);
    grow(&mut f, 14);
    round(&mut f, &mut mcp, 1, &mut bad);
    assert!(bad.is_empty(), "{} failure(s):\n{}", bad.len(), bad.join("\n"));
}
