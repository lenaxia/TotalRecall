//! R-1 port package (a) adapters: the conformance functions package a ports.
//! Registered FIRST in `adapters::lookup`, so an entry here replaces an M7 adapter of the same function id. Same fixed signature as the
//! other adapter files; only package a edits this file.

// every adapter has the fixed signature `fn(&Value) -> Result<Value, Fault>`, also those that cannot fail
#![allow(clippy::unnecessary_wraps)]

use crate::adapters_kr::kb_build;
use serde_json::{Map, Value, json};
use std::path::Path;
use tks_core::{Fault, FaultKind};
use tks_engine::read::{Provenance, Retriever};
use tks_history::items;

pub type Adapter = fn(&Value) -> Result<Value, Fault>;

/// `(function id, adapter)` of every function of this file.
pub const ADAPTERS: &[(&str, Adapter)] = &[
    ("items.item_of", items_item_of),
    ("items.section_label", items_section_label),
    ("items.same_item", items_same_item),
    ("items.short_names", items_short_names),
    ("docdiff.text_diff", docdiff_text_diff),
    ("docdiff.passages", docdiff_passages),
    ("docdiff.sections", docdiff_sections),
    ("date_clause.other_clause", date_other_clause),
    ("retrieve.values_headline", retrieve_values_headline),
    ("retrieve.record_confirmed", retrieve_record_confirmed),
    ("ask.values", ask_values),
    ("entity.page", entity_page),
    ("l1.scale_session", crate::adapters_pkg_a::scale::scale_session),
    ("facts.timeline", facts_timeline),
];

#[must_use]
pub fn lookup(function: &str) -> Option<Adapter> {
    ADAPTERS.iter().find(|(f, _)| *f == function).map(|(_, a)| *a)
}

fn s<'a>(i: &'a Value, k: &str) -> Option<&'a str> {
    i.get(k).and_then(Value::as_str)
}

fn strs(i: &Value, k: &str) -> Vec<String> {
    i.get(k)
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect())
        .unwrap_or_default()
}

fn need<'a>(i: &'a Value, k: &str) -> Result<&'a str, Fault> {
    s(i, k).ok_or_else(|| Fault::missing_key(k))
}

fn other(e: &tks_core::Error) -> Fault {
    Fault::new(FaultKind::Code(e.code), e.message.clone())
}

fn items_item_of(i: &Value) -> Result<Value, Fault> {
    let ms = i
        .get("qualifiers")
        .and_then(|q| q.get("milestone"))
        .and_then(Value::as_str);
    Ok(
        items::item_of(s(i, "quote"), &strs(i, "forms"), need(i, "predicate")?, ms)
            .map_or(Value::Null, |x| json!([x.key, x.label, x.rule])),
    )
}

fn items_section_label(i: &Value) -> Result<Value, Fault> {
    Ok(items::section_label(s(i, "text"), s(i, "quote")).map_or(Value::Null, Value::String))
}

fn items_same_item(i: &Value) -> Result<Value, Fault> {
    Ok(json!(items::same_item(need(i, "a")?, need(i, "b")?)))
}

fn items_short_names(i: &Value) -> Result<Value, Fault> {
    Ok(json!(items::short_names(&strs(i, "names"))))
}

fn usize_of(i: &Value, k: &str, default: usize) -> usize {
    i.get(k)
        .and_then(Value::as_u64)
        .and_then(|x| usize::try_from(x).ok())
        .unwrap_or(default)
}

fn docdiff_text_diff(i: &Value) -> Result<Value, Fault> {
    Ok(tks_history::docdiff::text_diff(
        need(i, "old")?,
        need(i, "new")?,
        usize_of(i, "max_sections", 40),
        usize_of(i, "offset", 0),
    ))
}

fn docdiff_passages(i: &Value) -> Result<Value, Fault> {
    Ok(Value::Array(tks_history::docdiff::passages(
        need(i, "text")?,
        need(i, "surface")?,
        usize_of(i, "limit", 8),
    )))
}

fn docdiff_sections(i: &Value) -> Result<Value, Fault> {
    Ok(Value::Array(
        tks_history::docdiff::sections(need(i, "text")?)
            .into_iter()
            .map(|x| json!({"heading": x.heading, "key": x.key, "lines": x.lines}))
            .collect(),
    ))
}

fn date_other_clause(i: &Value) -> Result<Value, Fault> {
    let why = items::other_clause(s(i, "quote"), &strs(i, "forms"));
    Ok(json!({"rule": why.map(|w| w.split(':').next().unwrap_or("").to_string())}))
}

fn retrieve_values_headline(i: &Value) -> Result<Value, Fault> {
    let vals: Vec<Map<String, Value>> = i
        .get("values")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|v| v.as_object().cloned())
        .collect();
    Ok(json!({"headline": tks_engine::retrieve::values_headline(&vals, need(i, "predicate")?)}))
}

fn retrieve_record_confirmed(i: &Value) -> Result<Value, Fault> {
    let (_tmp, store, corpus) = kb_build(&json!({"registry": i["registry"]}))?;
    let prov = Provenance::default();
    let rt = Retriever::new(&store, Some(Path::new(&corpus)), &prov).map_err(|e| other(&e))?;
    let row = i
        .get("row")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    Ok(json!({"confirmed": tks_engine::read::record_confirmed(&rt, &row, s(i, "addressee"))}))
}

/// The knowledge base of a case, with the workspace owner registered for package b's addressee rules (cleared again on drop).
struct Kb {
    _tmp: tempfile::TempDir,
    store: tks_store::SqliteStore,
    corpus: String,
}

impl Kb {
    fn new(i: &Value) -> Result<Self, Fault> {
        let (tmp, store, corpus) = kb_build(i)?;
        let _ = tks_commitment_fix::register_hooks();
        tks_asks::register_owner_policy(
            tks_store::Store::path(&store),
            tks_asks::OwnerPolicy {
                owner: s(i, "owner").map(str::to_string),
                owner_roles: Vec::new(),
            },
        );
        Ok(Self {
            _tmp: tmp,
            store,
            corpus,
        })
    }
}

impl Drop for Kb {
    fn drop(&mut self) {
        tks_asks::register_owner_policy(
            tks_store::Store::path(&self.store),
            tks_asks::OwnerPolicy {
                owner: None,
                owner_roles: Vec::new(),
            },
        );
    }
}

fn ask_values(i: &Value) -> Result<Value, Fault> {
    let kb = Kb::new(i)?;
    let a = i.get("ask").ok_or_else(|| Fault::missing_key("ask"))?;
    let mut args =
        tks_engine::ask::AskArgs::new(s(a, "subject").unwrap_or(""), s(a, "predicate").unwrap_or(""));
    args.as_of = s(a, "as_of").map(str::to_string);
    args.via_object = a.get("via_object").and_then(Value::as_bool).unwrap_or(false);
    args.include_unconfirmed = a
        .get("include_unconfirmed")
        .and_then(Value::as_bool)
        .unwrap_or(true);
    args.doc = a.get("doc").cloned().unwrap_or(Value::Null);
    args.compact = a.get("compact").and_then(Value::as_bool).unwrap_or(false);
    let prov = Provenance::default();
    let rt = Retriever::new(&kb.store, Some(Path::new(&kb.corpus)), &prov).map_err(|e| other(&e))?;
    let res = tks_engine::ask::answer_with_unconfirmed(&rt, &args).map_err(|e| other(&e))?;
    let keys = [
        "role",
        "value",
        "who",
        "source_doc",
        "doc_title",
        "doc_date",
        "valid_from",
        "quote",
        "quote_truncated",
        "confirmed",
        "flags",
        "mode",
        "fidelity",
    ];
    let values: Vec<Value> = res["values"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|v| {
            let mut m = Map::new();
            for k in keys {
                if let Some(x) = v.get(k) {
                    m.insert(k.to_string(), x.clone());
                } else if k == "role" {
                    m.insert(k.to_string(), Value::Null);
                }
            }
            Value::Object(m)
        })
        .collect();
    let mut out = Map::new();
    out.insert("status".into(), res["status"].clone());
    out.insert("confirmed".into(), res["confirmed"].clone());
    out.insert("subject_resolution".into(), res["subject_resolution"].clone());
    out.insert("values".into(), Value::Array(values));
    if let Some(m) = res.get("members").and_then(Value::as_array) {
        out.insert(
            "members".into(),
            Value::Array(m.iter().map(|x| x["who"].clone()).collect()),
        );
    }
    if let Some(c) = res.get("candidates").and_then(Value::as_array) {
        out.insert(
            "candidates".into(),
            Value::Array(
                c.iter()
                    .map(|x| json!({"entity_id": x["entity_id"], "how": x["how"], "docs": x["docs"]}))
                    .collect(),
            ),
        );
    }
    if let Some(r) = res.get("related_rows").and_then(Value::as_array) {
        out.insert(
            "related".into(),
            Value::Array(r.iter().map(|x| json!({"kind": x["kind"], "doc_id": x["doc_id"], "quote": x.get("quote").cloned().unwrap_or(Value::Null)})).collect()),
        );
    }
    out.insert(
        "unconfirmed".into(),
        json!(
            res.get("unconfirmed")
                .and_then(Value::as_array)
                .map_or(0, Vec::len)
        ),
    );
    if let Some(h) = res.get("headline") {
        out.insert("headline".into(), h.clone());
    }
    Ok(Value::Object(out))
}

fn arr(v: &Value) -> Vec<Value> {
    v.as_array().cloned().unwrap_or_default()
}

fn rec(rows: &Value) -> Value {
    Value::Array(
        arr(rows)
            .iter()
            .map(|r| {
                let mut roles: Vec<String> = arr(&r["roles"])
                    .iter()
                    .filter_map(|x| x.as_str().map(str::to_string))
                    .collect();
                roles.sort();
                json!([r["rec_id"], roles])
            })
            .collect(),
    )
}

fn entity_page(i: &Value) -> Result<Value, Fault> {
    let kb = Kb::new(i)?;
    let prov = Provenance::default();
    let rt = Retriever::new(&kb.store, Some(Path::new(&kb.corpus)), &prov).map_err(|e| other(&e))?;
    let mut kw = Map::new();
    kw.insert("surface".into(), i.get("surface").cloned().unwrap_or(Value::Null));
    kw.insert("as_of".into(), i.get("as_of").cloned().unwrap_or(Value::Null));
    kw.insert(
        "include_unconfirmed".into(),
        i.get("include_unconfirmed").cloned().unwrap_or(json!(true)),
    );
    let p = match tks_history::entities_get(&rt, &kw) {
        Ok(p) => p,
        Err(e) if e.code == tks_core::ErrorCode::NotFound => {
            return Ok(
                json!({"not_found": true, "status": e.details.as_ref().and_then(|d| d.get("status")).cloned().unwrap_or(Value::Null)}),
            );
        }
        Err(e) => return Err(other(&e)),
    };
    if p.get("page").and_then(Value::as_str) == Some("surface") {
        return Ok(
            json!({"page": "surface", "counts": p["counts"], "variants": arr(&p["variants"]).iter().map(|v| v["entity_id"].clone()).collect::<Vec<_>>(),
            "suggest": p.get("suggest").and_then(|x| x.get("args")).cloned().unwrap_or(Value::Null),
            "documents": arr(&p["documents"]).iter().map(|d| json!([d["doc_id"], arr(&d["rows"]).iter().map(|r| r["id"].clone()).collect::<Vec<_>>(),
                arr(d.get("passages").unwrap_or(&Value::Null)).len()])).collect::<Vec<_>>()}),
        );
    }
    Ok(
        json!({"entity": p["entity"]["entity_id"], "aliases": p["entity"]["aliases"], "how": p["resolution"]["how"], "counts": p["counts"],
        "actions_as_of": p["actions_as_of"], "possibly_stale": arr(&p["actions_possibly_stale"]["rows"]).iter().map(|r| r["rec_id"].clone()).collect::<Vec<_>>(),
        "relations": arr(&p["relations"]).iter().map(|r| json!([r["relation"], r["other"], r["role"], r["confirmed"]])).collect::<Vec<_>>(),
        "actions": rec(&p["actions"]), "decision_records": rec(&p["decision_records"]), "risks": rec(&p["risks"]),
        "timeline": arr(&p["timeline"]).iter().map(|v| json!([v["predicate"], v["value"], v["role"], v["doc_id"]])).collect::<Vec<_>>(),
        "documents": arr(&p["documents"]).iter().map(|d| json!([d["doc_id"], d["roles"], arr(&d["gist"]).iter().map(|g| g["rec_id"].clone()).collect::<Vec<_>>()])).collect::<Vec<_>>()}),
    )
}

fn facts_timeline(i: &Value) -> Result<Value, Fault> {
    let kb = Kb::new(i)?;
    let prov = Provenance::default();
    let rt = Retriever::new(&kb.store, Some(Path::new(&kb.corpus)), &prov).map_err(|e| other(&e))?;
    let mut kw = Map::new();
    kw.insert("text".into(), i.get("text").cloned().unwrap_or(Value::Null));
    kw.insert("docs".into(), i.get("max_docs").cloned().unwrap_or(json!(10)));
    kw.insert("per_doc".into(), i.get("per_doc").cloned().unwrap_or(json!(5)));
    let r = tks_history::facts_timeline(&rt, &kw).map_err(|e| other(&e))?;
    Ok(
        json!({"headline": r["headline"], "entity": r["entity"].get("entity_id").cloned().unwrap_or(Value::Null), "counts": r["counts"],
        "documents": arr(&r["documents"]).iter().map(|d| json!([d["doc_id"],
            arr(&d["values"]).iter().map(|v| json!([v["predicate"], v["value"], v["role"]])).collect::<Vec<_>>(),
            arr(&d["records"]).iter().map(|x| json!([x["rec_id"], x.get("superseded_by").cloned().unwrap_or(Value::Null)])).collect::<Vec<_>>()])).collect::<Vec<_>>()}),
    )
}

/// Area `scale` (coverage round 2): `l1.scale_session`, the Rust side of `conformance/runner/adapters_scale.py`. A Level-1 session over a
/// GENERATED corpus: the generator (`conformance/tools/corpusgen/lanterns.py`, standard-library Python, deterministic; the interpreter
/// is `$TKS_CONF_PYTHON`, else `python3` on the caller's PATH, else `/usr/bin/python3`: `scale::python_interpreter`) writes the documents and their ground truth; the case's sha256 of the slice proves the input
/// is the reference's. The setup (seed registry, `documents.put` of each document, `tasks.plan`, `drain` with the ground truth as the
/// model's answer, reconcile) is built once per (corpus, policies, start) and copied for each case, as the reference does.
/// TL-1: removes the scale area's cached workspace directories; `main` calls it before the process exits.
pub(crate) fn release_scratch() {
    scale::release();
}

mod scale {
    use crate::adapters_pkg_d::{Session, open, run_calls};

    /// The scale area's start time when a case names none (`adapters_scale._build`).
    const SCALE_START: &str = "2026-12-12T09:00:00Z";
    use serde_json::{Map, Value, json};
    use sha2::{Digest, Sha256};
    use std::collections::{BTreeSet, HashMap};
    use std::path::Path;
    use std::sync::{Arc, Mutex, OnceLock};
    use tks_core::{Fault, FaultKind};
    use tks_store::Store as _;

    fn other(e: impl std::fmt::Display) -> Fault {
        Fault::new(FaultKind::Other, e.to_string())
    }

    struct Corpus {
        docs: Vec<(String, String, String, String)>,
        gt: Value,
    }

    type Corpora = Mutex<HashMap<(String, i64), Arc<Corpus>>>;

    fn corpora() -> &'static Corpora {
        static C: OnceLock<Corpora> = OnceLock::new();
        C.get_or_init(Mutex::default)
    }

    /// A built workspace: its directory (removed when the last holder drops it) and the setup counts.
    type Built = (Arc<tempfile::TempDir>, Value);

    /// The workspaces built so far in this process, by case spec. A static is never dropped, so `release` (called by `main` before
    /// the process exits) empties it and the directories go (TL-1: they were `keep()`ed and outlived every run).
    fn built() -> &'static Mutex<HashMap<String, Built>> {
        static B: OnceLock<Mutex<HashMap<String, Built>>> = OnceLock::new();
        B.get_or_init(Mutex::default)
    }

    /// TL-1: removes every cached workspace directory (and drops the cached corpora); `main` calls it before exiting.
    pub(crate) fn release() {
        let held: Vec<Built> = built()
            .lock()
            .map(|mut m| m.drain().map(|(_, v)| v).collect())
            .unwrap_or_default();
        drop(held);
        if let Ok(mut m) = corpora().lock() {
            m.clear();
        }
    }

    /// PE-2: the interpreter of the corpus generator, resolved BEFORE the child's environment is cleared: a non-empty
    /// `TKS_CONF_PYTHON`, else the first executable `python3` on the caller's `PATH`, else `/usr/bin/python3` (when it exists).
    /// The child itself still runs with a clean environment (`PATH=/usr/bin:/bin`, `PYTHONHASHSEED=0`).
    pub(crate) fn python_interpreter(
        conf: Option<&std::ffi::OsStr>,
        path: Option<&std::ffi::OsStr>,
    ) -> Option<std::path::PathBuf> {
        if let Some(c) = conf.filter(|c| !c.is_empty()) {
            return Some(c.into());
        }
        let found = path
            .into_iter()
            .flat_map(std::env::split_paths)
            .filter(|d| d.is_absolute())
            .map(|d| d.join("python3"))
            .find(|p| is_executable(p));
        found.or_else(|| {
            let p = std::path::PathBuf::from("/usr/bin/python3");
            is_executable(&p).then_some(p)
        })
    }

    fn is_executable(p: &std::path::Path) -> bool {
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::metadata(p).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
    }

    fn generate(generator: &str, seed: i64) -> Result<Arc<Corpus>, Fault> {
        let key = (generator.to_string(), seed);
        if let Some(c) = corpora().lock().map_err(other)?.get(&key) {
            return Ok(c.clone());
        }
        if generator != "lanterns" {
            return Err(Fault::invalid_value(format!("unknown generator {generator:?}")));
        }
        // LG-3: the generator is read from the case files' checkout (`--repo`), never from the path this binary was built at: a stored
        // golden's binary outlives its build worktree
        let script = crate::repo_root().join("conformance/tools/corpusgen/lanterns.py");
        let guard = crate::scratch::tempdir(&format!("tks-conf-gen-{generator}-{seed}-")).map_err(other)?;
        // TL-1: a guard, not `keep()`: the directory goes on every return, the error paths included
        let out = guard.path();
        let py = python_interpreter(
            std::env::var_os("TKS_CONF_PYTHON").as_deref(),
            std::env::var_os("PATH").as_deref(),
        )
        .ok_or_else(|| {
            other("corpus generator: no python3 (set TKS_CONF_PYTHON, or put python3 on PATH)".to_string())
        })?;
        let st = std::process::Command::new(py)
            .arg(&script)
            .arg("--out")
            .arg(out)
            .arg("--seed")
            .arg(seed.to_string())
            .env_clear()
            .env("PYTHONHASHSEED", "0")
            .env("PATH", "/usr/bin:/bin")
            .output()
            .map_err(other)?;
        if !st.status.success() {
            return Err(other(format!(
                "corpus generator failed: {}",
                String::from_utf8_lossy(&st.stderr)
            )));
        }
        let read = |f: &str| std::fs::read_to_string(out.join(f)).map_err(other);
        let man: Map<String, Value> = serde_json::from_str(&read("manifest.json")?).map_err(other)?;
        let mut docs = Vec::new();
        for (k, v) in man {
            let text = read(v["file"].as_str().unwrap_or_default())?;
            let g = |f: &str| v[f].as_str().unwrap_or_default().to_string();
            docs.push((k, g("date"), g("type"), text));
        }
        let gt = serde_json::from_str(&read("ground_truth.json")?).map_err(other)?;
        let c = Arc::new(Corpus { docs, gt });
        corpora().lock().map_err(other)?.insert(key, c.clone());
        Ok(c)
    }

    fn st(v: &Value, k: &str) -> String {
        v[k].as_str().unwrap_or_default().to_string()
    }

    /// `seed_of`: every person (id = login; aliases: given name, login, "Surname, Given"), project (id = lower-case code) and service.
    fn seed_of(gt: &Value) -> Value {
        let w = &gt["world"];
        let mut persons = Map::new();
        for p in w["people"].as_array().into_iter().flatten() {
            persons.insert(
                st(p, "login"),
                json!({"type": "Person", "name": p["name"], "aliases": [p["given"], p["login"], format!("{}, {}", st(p, "surname"), st(p, "given"))]}),
            );
        }
        let mut projects = Map::new();
        let mut services = Map::new();
        for p in w["projects"].as_array().into_iter().flatten() {
            projects.insert(
                st(p, "code").to_lowercase().replace(' ', "-"),
                json!({"type": "Project", "name": p["code"], "aliases": []}),
            );
        }
        for p in w["projects"].as_array().into_iter().flatten() {
            for sv in p["services"].as_array().into_iter().flatten() {
                let n = sv.as_str().unwrap_or_default().to_string();
                services
                    .entry(n)
                    .or_insert_with(|| json!({"type": "Service", "name": sv, "aliases": []}));
            }
        }
        json!({"persons": persons, "projects": projects, "services": services, "concepts": {}})
    }

    fn status_of(o: &Value) -> Value {
        let s = o.as_str().unwrap_or_default();
        match s {
            "planning" => json!("planned"),
            "in progress" => json!("in development"),
            "done" => json!("done"),
            "cancelled" => json!("deprecated"),
            _ if s.starts_with("dial-up") => json!("beta"),
            _ => o.clone(),
        }
    }

    /// `answers_of`: `{doc id: {"extract_chunk": ExtractChunkResponse}}` from the ground truth's records and facts.
    fn answers_of(gt: &Value, keys: &[&str]) -> Value {
        let names: HashMap<String, Value> = gt["world"]["people"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|p| (st(p, "login"), p["name"].clone()))
            .collect();
        let nm = |x: &Value| {
            x.as_str()
                .and_then(|k| names.get(k))
                .cloned()
                .unwrap_or_else(|| x.clone())
        };
        let mut out: Map<String, Value> = keys
            .iter()
            .map(|k| ((*k).to_string(), json!({"facts": [], "records": [], "entities": [], "new_terms": [], "unresolved_mentions": []})))
            .collect();
        for r in gt["records"].as_array().into_iter().flatten() {
            let Some(o) = out.get_mut(&st(r, "doc")) else {
                continue;
            };
            let owner = if r.get("owner").is_some_and(tks_core::pyval::truthy) {
                nm(&r["owner"])
            } else {
                Value::Null
            };
            let mut rec = json!({"kind": r["kind"], "text": r["text"], "owner": owner, "subject": r.get("subject").cloned().unwrap_or(Value::Null),
                                 "due": r.get("due").cloned().unwrap_or(Value::Null), "status": r["status"], "quote": r["quote"]});
            if r.get("due_raw").is_some_and(tks_core::pyval::truthy) {
                rec["due_raw"] = r["due_raw"].clone();
            }
            if let Some(a) = o["records"].as_array_mut() {
                a.push(rec);
            }
        }
        for f in gt["facts"].as_array().into_iter().flatten() {
            let Some(o) = out.get_mut(&st(f, "doc")) else {
                continue;
            };
            let (mut s, p, mut ob) = (f["subject"].clone(), st(f, "predicate"), f["object"].clone());
            if p == "owns" {
                (s, ob) = (nm(&ob), s);
            } else if p == "status" {
                ob = status_of(&ob);
            }
            let sup = matches!(p.as_str(), "owns" | "target_date" | "status");
            let fact = json!({"subject": s, "predicate": p, "qualifiers": {}, "object": ob,
                "valid_from": f["valid_from"], "time_resolution": "EXPLICIT_DATE", "assertion_mode": "OBSERVATION",
                "supersedes_slot": sup, "retracts": false, "quote": f["quote"]});
            if let Some(a) = o["facts"].as_array_mut() {
                a.push(fact);
            }
        }
        Value::Object(
            out.into_iter()
                .map(|(k, v)| (k, json!({"extract_chunk": v})))
                .collect(),
        )
    }

    fn count(s: &Session, table: &str) -> Result<Value, Fault> {
        s.tks
            .with_dispatcher(|d| {
                d.tks
                    .store
                    .query(&format!("SELECT COUNT(*) AS n FROM {table}"), &[])
            })
            .map_err(|e| other(e.message))?
            .map_err(other)
            .map(|r| r.first().and_then(|x| x.get("n")).cloned().unwrap_or(json!(0)))
    }

    #[allow(clippy::many_single_char_names)]
    fn build(i: &Value, c: &Corpus, n: usize) -> Result<Built, Fault> {
        let mut spec =
            json!({"seed": seed_of(&c.gt), "policies": i.get("policies").cloned().unwrap_or(Value::Null)});
        // `i.get("start_time", "2026-12-12T09:00:00Z")` of adapters_scale (not the l1.session default)
        spec["start_time"] = i.get("start_time").cloned().unwrap_or_else(|| json!(SCALE_START));
        let s = open(&spec, false)?;
        let docs = &c.docs[..n];
        let mut calls: Vec<Value> = docs
            .iter()
            .map(|(k, dt, ty, t)| {
                let fid = match ty.as_str() {
                    "EMAIL" | "TICKET" => "RAW_TRANSCRIPT",
                    x => x,
                };
                json!({"op": "documents.put", "args": {"external_key": k, "text": t, "date": dt, "fidelity": fid}})
            })
            .collect();
        let keys: Vec<&str> = docs.iter().map(|d| d.0.as_str()).collect();
        calls.push(json!({"op": "tasks.plan"}));
        calls.push(
            json!({"op": "drain", "args": {"responses": answers_of(&c.gt, &keys), "cap": 20 * n + 100}}),
        );
        let res = run_calls(&s, &calls)?;
        if let Some(bad) = res.iter().find(|r| r.get("error").is_some()) {
            return Err(Fault::invalid_value(format!("scale setup failed: {bad}")));
        }
        let served = res
            .last()
            .and_then(|r| r.pointer("/result/served"))
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let codes: BTreeSet<String> = served
            .iter()
            .flat_map(|x| x[4].as_array().cloned().unwrap_or_default())
            .filter_map(|c| c.as_str().map(str::to_string))
            .collect();
        let mut setup = Map::new();
        for t in ["documents", "facts", "staged_facts", "commitments", "entities"] {
            setup.insert(t.into(), count(&s, t)?);
        }
        setup.insert("submissions".into(), json!(served.len()));
        setup.insert(
            "accepted".into(),
            json!(served.iter().filter(|x| tks_core::pyval::truthy(&x[3])).count()),
        );
        setup.insert("issue_codes".into(), json!(codes));
        let Session { tmp, clock: _, tks } = s;
        drop(tks);
        Ok((Arc::new(tmp), Value::Object(setup)))
    }

    fn copy_dir(src: &Path, dst: &Path) -> std::io::Result<()> {
        std::fs::create_dir_all(dst)?;
        for e in std::fs::read_dir(src)? {
            let e = e?;
            let to = dst.join(e.file_name());
            if e.file_type()?.is_dir() {
                copy_dir(&e.path(), &to)?;
            } else {
                std::fs::copy(e.path(), to)?;
            }
        }
        Ok(())
    }

    /// The case's session on a copy of the built workspace: `open` makes the fresh directory (seed, clock, policies, dispatcher) and the
    /// built database and corpus replace its own before the store is opened.
    fn session_on(src: &Path, i: &Value, seed: &Value) -> Result<Session, Fault> {
        let mut spec = json!({"seed": seed, "policies": i.get("policies").cloned().unwrap_or(Value::Null)});
        // `i.get("start_time", "2026-12-12T09:00:00Z")` of adapters_scale (not the l1.session default)
        spec["start_time"] = i.get("start_time").cloned().unwrap_or_else(|| json!(SCALE_START));
        let s = open(&spec, false)?;
        let dst = s.tmp.path().to_path_buf();
        let Session { tmp, clock, tks } = s;
        drop(tks);
        for e in std::fs::read_dir(&dst).map_err(other)? {
            let p = e.map_err(other)?.path();
            if p.is_dir() {
                std::fs::remove_dir_all(&p)
            } else {
                std::fs::remove_file(&p)
            }
            .map_err(other)?;
        }
        copy_dir(src, &dst).map_err(other)?;
        let policies = tks_workspace::WorkspacePolicies::from_value(i.get("policies"))?;
        let ws = tks_workspace::Workspace::at(
            dst.join("t.db"),
            dst.join("corpus"),
            Some(dst.join("out")),
            Some("ops"),
        )
        .with_policies(policies)
        .with_clock(Arc::new(clock.clone()));
        let passes = i.pointer("/policies/poc/passes").cloned().unwrap_or(Value::Null);
        let kb = tks_engine::facade::Tks::open(ws, false).map_err(|e| other(e.message))?;
        let d = tks_l1::Dispatcher::new(
            kb,
            tks_tasks::PassConfig::default().with_overrides(&passes),
            false,
        );
        Ok(Session {
            tmp,
            clock,
            tks: Arc::new(tks_sdk::Tks::from_dispatcher(d)),
        })
    }

    #[allow(clippy::many_single_char_names)]
    pub(super) fn scale_session(i: &Value) -> Result<Value, Fault> {
        let spec = &i["corpus"];
        let generator = spec
            .get("generator")
            .and_then(Value::as_str)
            .unwrap_or("lanterns");
        let seed = spec["seed"]
            .as_i64()
            .ok_or_else(|| Fault::invalid_value("corpus.seed"))?;
        let c = generate(generator, seed)?;
        let n = spec
            .get("first")
            .and_then(Value::as_u64)
            .and_then(|x| usize::try_from(x).ok())
            .filter(|x| *x > 0)
            .map_or(c.docs.len(), |x| x.min(c.docs.len()));
        let mut h = Sha256::new();
        let mut bytes = 0usize;
        for (k, d, t, text) in &c.docs[..n] {
            h.update(format!("{k}\0{d}\0{t}\0").as_bytes());
            h.update(text.as_bytes());
            h.update(b"\0");
            bytes += text.len();
        }
        let sha = format!("{:x}", h.finalize());
        if let Some(want) = spec
            .get("sha256")
            .and_then(Value::as_str)
            .filter(|x| !x.is_empty())
            && want != sha
        {
            return Err(Fault::invalid_value(format!(
                "generated corpus differs from the case's: {sha}"
            )));
        }
        let key = format!(
            "{spec}|{}|{}",
            i.get("policies").unwrap_or(&Value::Null),
            i.get("start_time").unwrap_or(&Value::Null)
        );
        let hit = built().lock().map_err(other)?.get(&key).cloned();
        let (src, setup) = if let Some(x) = hit {
            x
        } else {
            let x = build(i, &c, n)?;
            built().lock().map_err(other)?.insert(key, x.clone());
            x
        };
        let s = session_on(src.path(), i, &seed_of(&c.gt))?;
        let calls = i
            .get("calls")
            .and_then(Value::as_array)
            .map_or(&[][..], Vec::as_slice);
        let out = run_calls(&s, calls)?;
        Ok(json!({"corpus": {"docs": n, "bytes": bytes, "sha256": sha}, "setup": setup, "calls": out}))
    }
}

/// PE-2 class test: the corpus generator's interpreter is resolved from the caller's environment before the child's is cleared.
#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod class_corpus_python_resolved {
    use super::scale::python_interpreter;
    use std::ffi::OsString;
    use std::os::unix::fs::PermissionsExt as _;
    use std::path::{Path, PathBuf};

    fn exe(dir: &Path, mode: u32) -> PathBuf {
        std::fs::create_dir_all(dir).unwrap();
        let p = dir.join("python3");
        std::fs::write(&p, "#!/bin/sh\n").unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(mode)).unwrap();
        p
    }

    fn path_of(dirs: &[&Path]) -> OsString {
        std::env::join_paths(dirs).unwrap()
    }

    fn fallback() -> Option<PathBuf> {
        let p = PathBuf::from("/usr/bin/python3");
        p.is_file().then_some(p)
    }

    #[test]
    fn class_corpus_python_resolved_before_env_clear() {
        let t = tempfile::tempdir().unwrap();
        let a = t.path().join("a");
        let b = t.path().join("b");
        let c = t.path().join("c");
        let pa = exe(&a, 0o755);
        let pb = exe(&b, 0o755);
        exe(&c, 0o644); // a near miss: there, but not executable
        let empty = t.path().join("empty");
        std::fs::create_dir_all(&empty).unwrap();

        // TKS_CONF_PYTHON wins over PATH, as given (a name or a path)
        let conf = OsString::from("/opt/example.com/py");
        assert_eq!(
            python_interpreter(Some(&conf), Some(&path_of(&[&a]))),
            Some(PathBuf::from("/opt/example.com/py"))
        );
        // an empty TKS_CONF_PYTHON is unset (near miss)
        assert_eq!(
            python_interpreter(Some(&OsString::new()), Some(&path_of(&[&a]))),
            Some(pa.clone())
        );
        // the first executable python3 on the caller's PATH, in PATH order
        assert_eq!(
            python_interpreter(None, Some(&path_of(&[&empty, &b, &a]))),
            Some(pb)
        );
        assert_eq!(
            python_interpreter(None, Some(&path_of(&[&a, &b]))),
            Some(pa.clone())
        );
        // a non-executable python3 is skipped
        assert_eq!(python_interpreter(None, Some(&path_of(&[&c, &a]))), Some(pa));
        // a relative PATH entry is never searched (it would depend on the cwd)
        let rel = OsString::from("a");
        assert_eq!(python_interpreter(None, Some(&rel)), fallback());
        // nothing on PATH, no PATH at all: /usr/bin/python3 when it exists, else none
        assert_eq!(
            python_interpreter(None, Some(&path_of(&[&empty, &c]))),
            fallback()
        );
        assert_eq!(python_interpreter(None, None), fallback());
    }
}
