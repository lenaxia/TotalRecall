//! `tks.passes.Env` and `tks.passes.Session`: the state of one document under `out/<corpus>/passes/<doc>/`.
//!
//! The step files are the source of truth for the CONTENT of every step (`chunks.json`, `pass1.json`, `pass2/<chunk>.json`,
//! `pass3/<chunk>.json`); everything else (`terms.json`, `records.json`, `current.json`, `prompts/`) is derived and rebuilt by
//! whoever needs it. A Rust process and a Python process can therefore continue each other's documents.

use crate::config::{
    HINTS_CHUNKS, HINTS_CURRENT, HINTS_ERRORS, HINTS_PASS1, HINTS_RECORDS, HINTS_TERMS, PassConfig,
};
use crate::json::{read_json, write_json};
use serde_json::{Map, Value, json};
use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use tks_chunker::chunk_document;
use tks_core::SortDyn;
use tks_core::{Error, ErrorCode};
use tks_store::Store;
use tks_textnorm::CharIndex;
use tks_workspace::Workspace;

pub type Result<T> = std::result::Result<T, Error>;

pub(crate) use tks_core::error::internal;

/// A data row of a table chunk.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RowSpan {
    pub n: i64,
    pub start: usize,
    pub end: usize,
}

/// The fields of a chunk that the protocol reads (the stored chunk object keeps everything else).
#[derive(Debug, Clone)]
pub struct ChunkInfo {
    pub id: String,
    pub kind: String,
    pub start: usize,
    pub own_start: usize,
    pub end: usize,
    pub header_repeat: bool,
    pub header_text: String,
    pub rows: Vec<RowSpan>,
}

fn uz(v: Option<&Value>) -> usize {
    v.and_then(Value::as_u64)
        .and_then(|n| usize::try_from(n).ok())
        .unwrap_or(0)
}

impl ChunkInfo {
    fn from_value(v: &Value) -> Self {
        let rows = v
            .get("rows")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .map(|r| RowSpan {
                        n: r.get("n").and_then(Value::as_i64).unwrap_or(0),
                        start: uz(r.get("start")),
                        end: uz(r.get("end")),
                    })
                    .collect()
            })
            .unwrap_or_default();
        Self {
            id: v
                .get("id")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
            kind: v
                .get("kind")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
            start: uz(v.get("start")),
            own_start: uz(v.get("own_start")),
            end: uz(v.get("end")),
            header_repeat: v.get("header_repeat").and_then(Value::as_bool).unwrap_or(false),
            header_text: v
                .get("header_text")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
            rows,
        }
    }
}

/// The chunk plan of a document: the stored object and the fields read from it.
#[derive(Debug, Clone)]
pub struct Chunking {
    pub value: Value,
    pub chunks: Vec<ChunkInfo>,
}

impl Chunking {
    fn new(value: Value) -> Self {
        let chunks = value
            .get("chunks")
            .and_then(Value::as_array)
            .map(|a| a.iter().map(ChunkInfo::from_value).collect())
            .unwrap_or_default();
        Self { value, chunks }
    }
}

/// `step_key`: `pass2:c003` / `pass1` (the id used by identity checks and stale markers).
#[must_use]
pub fn step_key(stage: &str, chunk: Option<&str>) -> String {
    match chunk {
        Some(c) if !c.is_empty() => format!("{stage}:{c}"),
        _ => stage.to_string(),
    }
}

/// `sha1("<doc>|<stage>|<chunk or None>|<text digest>|<accepted steps>")[:8]`: the step token as a pure function (`digest` is the
/// first 16 hex digits of the SHA-256 of the document text, `applied` the number of accepted steps).
#[must_use]
pub fn step_token_of(doc_id: &str, stage: &str, chunk: Option<&str>, digest: &str, applied: usize) -> String {
    let raw = format!("{doc_id}|{stage}|{}|{digest}|{applied}", chunk.unwrap_or("None"));
    tks_owner_rule::sha1_hex(raw.as_bytes())[..8].to_string()
}

/// The next step of a document (`Session.step`): `stage` is `pass1`, `pass2`, `pass3`, `done`, `done-1`, `done-12` or `blocked`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Step {
    pub stage: String,
    pub chunk: Option<String>,
    pub index: usize,
    pub total: usize,
    pub reason: Option<String>,
}

impl Step {
    fn at(stage: &str, chunk: Option<String>, index: usize, total: usize) -> Self {
        Self {
            stage: stage.into(),
            chunk,
            index,
            total,
            reason: None,
        }
    }

    /// A step with its position (`{stage, chunk, index, total}`), for `passes plan`.
    #[must_use]
    pub fn probe_at(stage: &str, chunk: Option<&str>, index: usize, total: usize) -> Self {
        Self::at(stage, chunk.map(str::to_string), index, total)
    }

    /// A bare `{stage, chunk}` step (what an item's `inputs` name), for `step_token` and the identity checks.
    #[must_use]
    pub fn probe(stage: &str, chunk: Option<&str>) -> Self {
        Self::at(stage, chunk.map(str::to_string), 0, 0)
    }

    #[must_use]
    pub fn key(&self) -> String {
        step_key(&self.stage, self.chunk.as_deref())
    }

    /// Does the step ask for an answer (`pass1`, `pass2`, `pass3`, `relations`)?
    #[must_use]
    pub fn is_work(&self) -> bool {
        matches!(self.stage.as_str(), "pass1" | "pass2" | "pass3" | "relations")
    }

    /// The step a [`Step::to_value`] wrote (a cached cursor step).
    #[must_use]
    pub fn from_value(v: &Value) -> Self {
        let us = |k: &str| {
            v.get(k)
                .and_then(Value::as_u64)
                .and_then(|n| usize::try_from(n).ok())
                .unwrap_or(0)
        };
        Self {
            stage: v
                .get("stage")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
            chunk: v.get("chunk").and_then(Value::as_str).map(str::to_string),
            index: us("index"),
            total: us("total"),
            reason: v.get("reason").and_then(Value::as_str).map(str::to_string),
        }
    }

    #[must_use]
    pub fn to_value(&self) -> Value {
        let mut m = Map::new();
        m.insert("stage".into(), json!(self.stage));
        m.insert("chunk".into(), json!(self.chunk));
        m.insert("index".into(), json!(self.index));
        m.insert("total".into(), json!(self.total));
        if let Some(r) = &self.reason {
            m.insert("reason".into(), json!(r));
        }
        Value::Object(m)
    }
}

/// `Env`: where the documents are.
#[derive(Debug, Clone, Copy)]
pub struct Env<'a> {
    pub ws: &'a Workspace,
}

impl Env<'_> {
    /// `manifest.json` as an object (document id -> `{file, type, date, ...}`).
    pub fn manifest(&self) -> Result<Map<String, Value>> {
        Ok((*self.manifest_shared()?).clone())
    }

    /// The parsed manifest, shared per process while the file is unchanged (`jsonio.read_json_shared`: keyed by path, size and
    /// mtime; a file modified within the last 2 seconds is parsed again, the "racy" rule). Do not mutate it.
    pub fn manifest_shared(&self) -> Result<std::sync::Arc<Map<String, Value>>> {
        type Cached = (
            std::path::PathBuf,
            u64,
            std::time::SystemTime,
            std::sync::Arc<Map<String, Value>>,
        );
        static CACHE: std::sync::Mutex<Option<Cached>> = std::sync::Mutex::new(None);
        let path = self.ws.manifest_path();
        let md = std::fs::metadata(&path).ok();
        let key = md.as_ref().and_then(|m| Some((m.len(), m.modified().ok()?)));
        let racy = key.is_none_or(|(_, t)| {
            std::time::SystemTime::now()
                .duration_since(t)
                .map_or(true, |d| d.as_secs_f64() < 2.0)
        });
        if let (Some((len, mt)), false) = (key, racy)
            && let Ok(g) = CACHE.lock()
            && let Some((p, l, t, m)) = g.as_ref()
            && *p == path
            && *l == len
            && *t == mt
        {
            return Ok(std::sync::Arc::clone(m));
        }
        let text = std::fs::read_to_string(&path)
            .map_err(|e| Error::new(ErrorCode::NotFound, format!("manifest.json: {}", e.kind())))?;
        let m = match tks_core::json::parse_str(&text) {
            Ok(Value::Object(m)) => std::sync::Arc::new(m),
            _ => return Err(internal("manifest.json is not a JSON object")),
        };
        if let (Some((len, mt)), false) = (key, racy)
            && let Ok(mut g) = CACHE.lock()
        {
            *g = Some((path, len, mt, std::sync::Arc::clone(&m)));
        }
        Ok(m)
    }

    /// The document ids in sorted order (`sorted(manifest)`).
    pub fn docs(&self) -> Result<Vec<String>> {
        let mut ids: Vec<String> = self.manifest_shared()?.keys().cloned().collect();
        ids.sort_dyn();
        Ok(ids)
    }

    /// `(manifest entry, text)`; a document outside the manifest is `NOT_FOUND`.
    pub fn doc(&self, doc_id: &str) -> Result<(Value, String)> {
        let man = self.manifest_shared()?;
        let Some(meta) = man.get(doc_id) else {
            let mut e = Error::new(
                ErrorCode::NotFound,
                format!(
                    "unknown document id {} (not in {})",
                    tks_ontology::py_repr(doc_id),
                    self.ws.manifest_path().display()
                ),
            );
            e.details = Some(json!({"doc_id": doc_id}));
            return Err(e);
        };
        let text = tks_engine::extract::doc_text(self.ws, meta)?;
        Ok((meta.clone(), text))
    }
}

/// `prompt_name(step)`: the file name of a step's prompt under `passes/<doc>/prompts/` (only the current step's prompt is kept).
#[must_use]
pub fn prompt_name(step: &Step) -> String {
    format!("{}-{}.txt", step.stage, step.chunk.as_deref().unwrap_or("doc"))
}

/// The state of one document.
pub struct Session<'a> {
    pub doc_id: String,
    pub meta: Value,
    pub text: String,
    pub store: &'a dyn Store,
    /// the state directory of this revision: `passes/<doc>/` for revision 1 (the legacy path), `passes/<doc>/r<N>/` for N >= 2
    pub dir: PathBuf,
    /// 1 for every document that was never revised (`docs/DOCUMENT_REVISIONS.md`)
    pub revision: i64,
    /// `passes/<doc>/`: the directory of the document (every revision lives under it)
    pub doc_dir: PathBuf,
    pub cfg: PassConfig,
    pub persist: bool,
    /// the guide version the agent says it holds (stored with the answer)
    pub agent_guide_version: Option<String>,
    /// the corpus directory (`digest.json` for the prompts and the guide version); empty when unknown
    pub corpus_dir: PathBuf,
    pub sha: String,
    ci: CharIndex,
    chunking: RefCell<Option<Rc<Chunking>>>,
    /// relation facts the last [`Session::stored`] left out (XF-3)
    pub relations_filtered: std::cell::Cell<usize>,
    /// policy `derive_rule_version` of the workspace (`None` = the built-in rule set)
    pub derive_rule_version: Option<i64>,
}

impl std::fmt::Debug for Session<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Session")
            .field("doc_id", &self.doc_id)
            .field("dir", &self.dir)
            .finish_non_exhaustive()
    }
}

impl<'a> Session<'a> {
    #[must_use]
    pub fn new(
        doc_id: &str,
        meta: Value,
        text: String,
        store: &'a dyn Store,
        passes_base: &std::path::Path,
        cfg: PassConfig,
        persist: bool,
    ) -> Self {
        let sha = tks_store::sha256_hex(text.as_bytes())[..16].to_string();
        let ci = CharIndex::new(&text);
        let revision = tks_engine::revisions::meta_revision(&meta);
        let doc_dir = passes_base.join("passes").join(doc_id);
        Self {
            doc_id: doc_id.into(),
            meta,
            text,
            store,
            dir: tks_engine::revisions::dir_of(&doc_dir, revision),
            revision,
            doc_dir,
            cfg,
            persist,
            agent_guide_version: None,
            corpus_dir: PathBuf::new(),
            sha,
            ci,
            chunking: RefCell::new(None),
            relations_filtered: std::cell::Cell::new(0),
            derive_rule_version: None,
        }
    }

    /// The corpus directory of the workspace this session belongs to (`W.of(sess.store).corpus_dir` of the reference).
    #[must_use]
    pub fn with_corpus_dir(mut self, dir: &std::path::Path) -> Self {
        self.corpus_dir = dir.to_path_buf();
        self
    }

    /// The workspace policy `derive_rule_version` (`derive.rule_version(store)`: `None` = the built-in rule set) the reconcile of
    /// this session derives with.
    #[must_use]
    pub fn with_derive_rule_version(mut self, v: Option<i64>) -> Self {
        self.derive_rule_version = v;
        self
    }

    // -- paths ------------------------------------------------------------------------------
    #[must_use]
    pub fn p(&self, parts: &[&str]) -> PathBuf {
        let mut p = self.dir.clone();
        for x in parts {
            p.push(x);
        }
        p
    }

    #[must_use]
    pub fn resp_path(&self, stage: &str, cid: &str) -> PathBuf {
        self.p(&[stage, &format!("{cid}.json")])
    }

    // -- text -----------------------------------------------------------------------------------
    /// `text[a:b]` in code points (Python slicing: out-of-range ends are clamped).
    #[must_use]
    pub fn sl(&self, a: usize, b: usize) -> &str {
        let n = self.ci.len();
        let (a, b) = (a.min(n), b.min(n));
        if a >= b {
            return "";
        }
        match (self.ci.byte_of(a), self.ci.byte_of(b)) {
            (Some(x), Some(y)) => &self.text[x..y],
            _ => "",
        }
    }

    /// Number of code points of the document text.
    #[must_use]
    pub fn n_chars(&self) -> usize {
        self.ci.len()
    }

    /// `chunker.chunk_text`: the slice, preceded by the repeated header for table chunks that do not physically contain it.
    #[must_use]
    pub fn ctext(&self, c: &ChunkInfo) -> String {
        let body = self.sl(c.start, c.end);
        if c.header_repeat && !c.header_text.is_empty() {
            format!("{}\n{body}", c.header_text)
        } else {
            body.to_string()
        }
    }

    // -- pass 0 -----------------------------------------------------------------------------
    /// The chunk plan; saved to `chunks.json` on first use. A saved plan of another text version is refused.
    pub fn chunking(&self) -> Result<Rc<Chunking>> {
        if let Some(c) = self.chunking.borrow().as_ref() {
            return Ok(Rc::clone(c));
        }
        let saved = if self.persist {
            read_json(&self.p(&["chunks.json"]))
        } else {
            None
        };
        if let Some(saved) = saved.filter(tks_core::pyval::truthy) {
            if saved.get("text_sha").and_then(Value::as_str) != Some(self.sha.as_str()) {
                return Err(internal(format!(
                    "{}: the document changed since it was chunked; run `tks passes reset {}` to start over",
                    self.doc_id, self.doc_id
                )));
            }
            let c = Rc::new(Chunking::new(saved));
            *self.chunking.borrow_mut() = Some(Rc::clone(&c));
            return Ok(c);
        }
        let plan = chunk_document(&self.text, &self.cfg.chunk_config(), &[]);
        let value = self.plan_value(&plan, "pending")?;
        let c = Rc::new(Chunking::new(value));
        *self.chunking.borrow_mut() = Some(Rc::clone(&c));
        if self.persist {
            write_json(&self.p(&["chunks.json"]), &c.value, HINTS_CHUNKS)?;
        }
        Ok(c)
    }

    fn plan_value(&self, plan: &tks_chunker::Plan, adoption: &str) -> Result<Value> {
        let mut v = serde_json::to_value(plan).map_err(|e| internal(format!("chunk plan: {e}")))?;
        if let Some(m) = v.as_object_mut() {
            m.insert("doc_id".into(), json!(self.doc_id));
            m.insert("text_sha".into(), json!(self.sha));
            m.insert("config".into(), self.cfg.asdict());
            m.insert("adoption".into(), json!(adoption));
        }
        Ok(v)
    }

    pub fn chunks(&self) -> Result<Vec<ChunkInfo>> {
        Ok(self.chunking()?.chunks.clone())
    }

    pub fn chunk(&self, cid: &str) -> Result<ChunkInfo> {
        self.chunking()?
            .chunks
            .iter()
            .find(|c| c.id == cid)
            .cloned()
            .ok_or_else(|| {
                Error::new(
                    ErrorCode::Internal,
                    format!("KeyError: {}", tks_ontology::py_repr(cid)),
                )
            })
    }

    pub fn chunk_ids(&self) -> Result<Vec<String>> {
        Ok(self.chunking()?.chunks.iter().map(|c| c.id.clone()).collect())
    }

    // -- stored responses ---------------------------------------------------------------------
    /// `pass1.json` (the stored, validated pass-1 answer), when there is one. An empty object counts as none (`not p1`).
    #[must_use]
    pub fn pass1(&self) -> Option<Value> {
        read_json(&self.p(&["pass1.json"])).filter(tks_core::pyval::truthy)
    }

    #[must_use]
    pub fn load_resp(&self, stage: &str, cid: &str) -> Option<Value> {
        read_json(&self.resp_path(stage, cid))
    }

    pub fn done(&self, stage: &str) -> Result<Vec<String>> {
        Ok(self
            .chunk_ids()?
            .into_iter()
            .filter(|c| self.resp_path(stage, c).exists())
            .collect())
    }

    // -- adoption of the model's suggested chunk boundaries (before any pass-2 work) ----------
    pub fn maybe_adopt(&self) -> Result<()> {
        let ch = self.chunking()?;
        let Some(mut p1) = self.pass1() else {
            return Ok(());
        };
        if ch.value.get("adoption").and_then(Value::as_str) == Some("done")
            || !self.done("pass2")?.is_empty()
            || !self.persist
        {
            return Ok(());
        }
        let offs: Vec<i64> = p1
            .get("suggested_chunking")
            .and_then(Value::as_array)
            .map(|a| a.iter().filter_map(Value::as_i64).collect())
            .unwrap_or_default();
        if offs.is_empty() {
            let mut v = ch.value.clone();
            if let Some(m) = v.as_object_mut() {
                m.insert("adoption".into(), json!("done"));
            }
            write_json(&self.p(&["chunks.json"]), &v, HINTS_CHUNKS)?;
            *self.chunking.borrow_mut() = Some(Rc::new(Chunking::new(v)));
            return Ok(());
        }
        let new = chunk_document(&self.text, &self.cfg.chunk_config(), &offs);
        let new_v = self.plan_value(&new, "done")?;
        let new_c = Chunking::new(new_v.clone());
        if let Some(topics) = p1.get_mut("topics").and_then(Value::as_array_mut) {
            for t in topics {
                let spans: Vec<(usize, usize)> =
                    match t.get("spans").and_then(Value::as_array).filter(|a| !a.is_empty()) {
                        Some(sp) => sp.iter().map(|s| (uz(s.get(0)), uz(s.get(1)))).collect(),
                        None => t
                            .get("chunks")
                            .and_then(Value::as_array)
                            .map(|a| {
                                a.iter()
                                    .filter_map(Value::as_str)
                                    .filter_map(|c| ch.chunks.iter().find(|x| x.id == c))
                                    .map(|c| (c.own_start, c.end))
                                    .collect()
                            })
                            .unwrap_or_default(),
                    };
                let mut ids: Vec<String> = new_c
                    .chunks
                    .iter()
                    .filter(|c| spans.iter().any(|&(a, b)| c.own_start < b && a < c.end))
                    .map(|c| c.id.clone())
                    .collect();
                ids.sort_dyn();
                ids.dedup();
                if !ids.is_empty()
                    && let Some(m) = t.as_object_mut()
                {
                    m.insert("chunks".into(), json!(ids));
                }
            }
        }
        if let Some(m) = p1.as_object_mut() {
            m.insert(
                "adopted_breaks".into(),
                new_v.get("adopted_breaks").cloned().unwrap_or(json!([])),
            );
        }
        write_json(&self.p(&["pass1.json"]), &p1, HINTS_PASS1)?;
        write_json(&self.p(&["chunks.json"]), &new_v, HINTS_CHUNKS)?;
        *self.chunking.borrow_mut() = Some(Rc::new(new_c));
        Ok(())
    }

    /// Forget the in-memory chunk plan (after `pass1.json` was written, the reference sets `_chunking = None`).
    pub fn reset_chunking_cache(&self) {
        *self.chunking.borrow_mut() = None;
    }

    // -- progress -----------------------------------------------------------------------------
    /// The next step. `scope` limits what this session may be served (independent pass 3): `all`, `1`, `12`, `3`.
    pub fn step(&self, adopt: bool, scope: &str) -> Result<Step> {
        if adopt {
            self.maybe_adopt()?;
        }
        let ids = self.chunk_ids()?;
        let n = ids.len();
        let p1 = self.pass1();
        if scope == "3" {
            let miss2 = ids
                .iter()
                .filter(|c| !self.resp_path("pass2", c).exists())
                .count();
            if p1.is_none() || miss2 > 0 {
                let why = if p1.is_none() {
                    "pass 1 is not done".to_string()
                } else {
                    format!("pass 2 is not complete ({} of {n} chunks done)", n - miss2)
                };
                return Ok(Step {
                    stage: "blocked".into(),
                    chunk: None,
                    index: 0,
                    total: n,
                    reason: Some(format!(
                        "{why}; the passes 1-2 session must finish first (`next {} --pass 12` prints DONE-12 when it has)",
                        self.doc_id
                    )),
                });
            }
        } else if p1.is_none() {
            return Ok(Step::at("pass1", None, 1, 1));
        } else if scope == "1" {
            return Ok(Step::at("done-1", None, 1, 1));
        }
        if scope == "3" && !self.review_on() {
            return Ok(Step::at("done", None, n, n)); // XF-7: the review pass is off: nothing for a reviewer session
        }
        let with_rel = scope == "all" && self.relations_enabled();
        let review = self.review_on();
        let stages: &[&str] = match scope {
            "3" => &["pass3"],
            "12" => &["pass2"],
            _ if with_rel && review => &["pass2", "pass3", "relations"],
            _ if with_rel => &["pass2", "relations"],
            _ if review => &["pass2", "pass3"],
            _ => &["pass2"],
        };
        let rel_ids: std::collections::BTreeSet<String> = if stages.contains(&"relations") {
            self.relations_ids()?.into_iter().collect()
        } else {
            std::collections::BTreeSet::new()
        };
        for stage in stages {
            for (i, cid) in ids.iter().enumerate() {
                if *stage == "relations" && !rel_ids.contains(cid) {
                    continue;
                }
                if !self.resp_path(stage, cid).exists() {
                    return Ok(Step::at(stage, Some(cid.clone()), i + 1, n));
                }
            }
        }
        Ok(Step::at(
            if scope == "12" { "done-12" } else { "done" },
            None,
            n,
            n,
        ))
    }

    /// `Session.review_on()`: does this document get the review step (pass 3)? `PassConfig.review`, off by default since XF-7.
    #[must_use]
    pub fn review_on(&self) -> bool {
        self.cfg.review != 0
    }

    /// `passes_relations.enabled(sess)`: does this document get relations steps? (config 2: always; 1: only when its pass 1 was
    /// answered with the switch on; no pass 1 yet: yes.)
    #[must_use]
    pub fn relations_enabled(&self) -> bool {
        match self.cfg.relations {
            0 => false,
            m if m >= 2 => true,
            // every revision >= 2 (state directory r<N>) asks for its changed chunks, whatever revision 1 did
            _ if self.revision >= 2 => true,
            _ => self
                .pass1()
                .is_none_or(|p1| p1.get("relations").is_some_and(tks_core::pyval::truthy)),
        }
    }

    /// Chunks of a revision >= 2 that reuse answers of a revision WITHOUT relations steps and so stay without relations (`reuse.json`,
    /// `docs/DOCUMENT_REVISIONS.md` 4b); empty for revision 1 and for a revision whose predecessor had the step.
    pub fn relations_missing_reused(&self) -> Result<Vec<String>> {
        if self.revision < 2 {
            return Ok(Vec::new());
        }
        let r = read_json(&self.p(&["reuse.json"])).unwrap_or(Value::Null);
        let ids: std::collections::BTreeSet<String> = self.chunk_ids()?.into_iter().collect();
        Ok(r.get("relations_missing_reused")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(Value::as_str)
                    .filter(|c| ids.contains(*c))
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default())
    }

    /// `_reuse_summary`: `{from_revision, unchanged, changed, new, removed}` of a revision seeded from the previous one (`reuse.json`).
    #[must_use]
    pub fn reuse_summary(&self) -> Option<Value> {
        let r = read_json(&self.p(&["reuse.json"])).filter(tks_core::pyval::truthy)?;
        let chunks = r.get("chunks").and_then(Value::as_object);
        let count = |k: &str| {
            chunks.map_or(0, |m| {
                m.values()
                    .filter(|v| v.get("change").and_then(Value::as_str) == Some(k))
                    .count()
            })
        };
        Some(json!({
            "from_revision": r.get("from_revision").cloned().unwrap_or(Value::Null),
            "unchanged": count("unchanged"), "changed": count("changed"), "new": count("new"),
            "removed": r.get("removed").and_then(Value::as_array).map_or(0, Vec::len),
        }))
    }

    /// The chunk ids that get a relations step (all of them, less the `relations_missing_reused` ones under switch 1).
    pub fn relations_ids(&self) -> Result<Vec<String>> {
        let ids = self.chunk_ids()?;
        let missing = self.relations_missing_reused()?;
        let answered = self.done("relations")?;
        Ok(tks_engine::revisions::relations_chunk_ids(
            &ids,
            self.revision,
            self.cfg.relations,
            &missing,
            &answered,
        ))
    }

    /// `Session.stored()`: the ordered list of validated chunk answers `[{stage, chunk, response, by}]` of passes 2, 3 and the
    /// relations step (in that order, each in chunk order).
    ///
    /// XF-3: with the relations pass off its stored answers are not read, and a relations answer is read through
    /// [`crate::relations::filter_answer`] (the count of left-out facts is in [`Session::relations_filtered`]). XF-7: the stored
    /// review (pass 3) answers are not read while the review is off. The links work items (`links/<chunk>.json`) come last.
    pub fn stored(&self) -> Result<Vec<Value>> {
        let mut out = Vec::new();
        let rel_on = self.relations_enabled();
        let mut resolver = crate::relations::Resolver::new(self.store);
        self.relations_filtered.set(0);
        for stage in ["pass2", "pass3", "relations", "links"] {
            if (stage == "relations" && !rel_on) || (stage == "pass3" && !self.review_on()) {
                continue;
            }
            for cid in self.chunk_ids()? {
                if let Some(r) = self.load_resp(stage, &cid).filter(tks_core::pyval::truthy) {
                    let mut resp = r.get("response").cloned().unwrap_or(Value::Null);
                    if stage == "relations" {
                        let (kept, dropped) = crate::relations::filter_answer(resp, &mut resolver)?;
                        resp = kept;
                        self.relations_filtered
                            .set(self.relations_filtered.get() + dropped.len());
                    }
                    out.push(json!({"stage": stage, "chunk": cid, "response": resp,
                                    "by": r.get("by").cloned().unwrap_or(Value::Null)}));
                }
            }
        }
        Ok(out)
    }

    // -- rolling indexes (terms.json, records.json), rebuilt from the step files when stale ---------------------
    /// `(terms, records)` of the document so far: the stored indexes when they were written for exactly the applied steps, else
    /// rebuilt from the step files.
    pub fn indexes(&self) -> Result<(Map<String, Value>, Vec<Value>)> {
        let want = json!(self.applied()?);
        let (t, r) = (
            read_json(&self.p(&["terms.json"])),
            read_json(&self.p(&["records.json"])),
        );
        if let (Some(t), Some(r)) = (&t, &r)
            && t.get("applied") == Some(&want)
            && r.get("applied") == Some(&want)
            && let (Some(terms), Some(records)) = (
                t.get("terms").and_then(Value::as_object),
                r.get("records").and_then(Value::as_array),
            )
        {
            return Ok((terms.clone(), records.clone()));
        }
        self.rebuild_indexes()
    }

    /// Rebuild `terms.json` and `records.json` from the step files (a crash loses at most the step in flight).
    pub fn rebuild_indexes(&self) -> Result<(Map<String, Value>, Vec<Value>)> {
        let mut terms: Map<String, Value> = Map::new();
        let mut records: Vec<Value> = Vec::new();
        if let Some(p1) = self.pass1() {
            for (_, kt) in crate::validate::term_items(&p1, "key_terms") {
                crate::terms::merge_term(&mut terms, kt, "p1", "pass1");
            }
        }
        for stage in ["pass2", "pass3", "relations"] {
            if stage == "pass3" && !self.review_on() {
                continue; // XF-7: stored review answers are not read while the review is off
            }
            for cid in self.done(stage)? {
                let resp = self
                    .load_resp(stage, &cid)
                    .and_then(|e| e.get("response").cloned())
                    .unwrap_or(Value::Null);
                self.index_response(&mut terms, &mut records, stage, &cid, &resp)?;
            }
        }
        if self.persist {
            self.write_indexes(&terms, &records)?;
        }
        Ok((terms, records))
    }

    fn write_indexes(&self, terms: &Map<String, Value>, records: &[Value]) -> Result<()> {
        let applied = json!(self.applied()?);
        write_json(
            &self.p(&["records.json"]),
            &json!({"applied": applied, "records": records}),
            HINTS_RECORDS,
        )?;
        write_json(
            &self.p(&["terms.json"]),
            &json!({"doc": self.doc_id, "applied": applied, "terms": terms}),
            HINTS_TERMS,
        )
    }

    fn index_response(
        &self,
        terms: &mut Map<String, Value>,
        records: &mut Vec<Value>,
        stage: &str,
        cid: &str,
        resp: &Value,
    ) -> Result<()> {
        for (_, t) in crate::validate::term_items(resp, "new_terms") {
            crate::terms::merge_term(terms, t, cid, stage);
        }
        let chunk = self.chunk(cid)?;
        crate::terms::touch_terms(terms, cid, &self.ctext(&chunk));
        let text = |v: &Value, k: &str| {
            v.get(k)
                .and_then(Value::as_str)
                .map_or_else(|| "None".to_string(), str::to_string)
        };
        for (k, f) in crate::validate::readable(resp, "facts", "fact") {
            records.push(json!({
                "id": format!("{stage}:{cid}:F{}", k + 1), "stage": stage, "chunk": cid, "type": "fact",
                "kind": f.get("predicate").cloned().unwrap_or(Value::Null),
                "text": format!("{} {} {}", text(f, "subject"), text(f, "predicate"), text(f, "object")),
                "owner": f.get("subject").cloned().unwrap_or(Value::Null),
            }));
        }
        for (k, r) in crate::validate::readable(resp, "records", "record") {
            records.push(json!({
                "id": format!("{stage}:{cid}:R{}", k + 1), "stage": stage, "chunk": cid, "type": "record",
                "kind": r.get("kind").cloned().unwrap_or(Value::Null), "text": r.get("text").cloned().unwrap_or(Value::Null),
                "owner": r.get("owner").cloned().unwrap_or(Value::Null),
            }));
        }
        Ok(())
    }

    /// Entries applied so far: `p1`, `p2:<chunk>`, `p3:<chunk>` (what the rolling indexes are built from).
    pub fn applied(&self) -> Result<Vec<String>> {
        let mut out = Vec::new();
        if self.pass1().is_some() {
            out.push("p1".to_string());
        }
        for (stage, tag) in [("pass2", "p2"), ("pass3", "p3"), ("relations", "pr")] {
            out.extend(self.done(stage)?.into_iter().map(|c| format!("{tag}:{c}")));
        }
        Ok(out)
    }

    pub fn n_applied(&self) -> Result<usize> {
        Ok(self.applied()?.len())
    }

    /// Identity token of the CURRENT step: changes whenever a step is accepted or reopened, so a file written for another step
    /// (a chained `submit` after a rejected one) is recognised.
    pub fn step_token(&self, step: Option<&Step>) -> Result<String> {
        let cur;
        let step = if let Some(s) = step {
            s
        } else {
            cur = self.step(false, "all")?;
            &cur
        };
        Ok(step_token_of(
            &self.doc_id,
            &step.stage,
            step.chunk.as_deref(),
            &self.sha,
            self.n_applied()?,
        ))
    }

    /// `[(step key, stored entry)]` for every accepted step (pass 1 included).
    pub fn step_entries(&self) -> Result<Vec<(String, Value)>> {
        let mut out = Vec::new();
        if let Some(p1) = self.pass1() {
            out.push(("pass1".to_string(), p1));
        }
        for stage in ["pass2", "pass3", "relations"] {
            for cid in self.done(stage)? {
                out.push((
                    format!("{stage}:{cid}"),
                    self.load_resp(stage, &cid).unwrap_or_else(|| json!({})),
                ));
            }
        }
        Ok(out)
    }

    /// `{guide_version | "unknown": number of steps answered under it}`.
    pub fn guide_versions(&self) -> Result<std::collections::BTreeMap<String, usize>> {
        let mut n = std::collections::BTreeMap::new();
        for (_, e) in self.step_entries()? {
            let v = e
                .get("guide_version")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .unwrap_or("unknown")
                .to_string();
            *n.entry(v).or_insert(0) += 1;
        }
        Ok(n)
    }

    // -- errors log ---------------------------------------------------------------------------
    /// `errors.json`: counters and the last 30 entries (`entry.kind == "failed"` counts a failed submit).
    pub fn log_errors(&self, entry: &Value) -> Result<()> {
        if !self.persist {
            return Ok(());
        }
        let path = self.p(&["errors.json"]);
        let mut e = read_json(&path)
            .filter(tks_core::pyval::truthy)
            .unwrap_or_else(|| json!({"failed_submits": 0, "dropped_items": 0, "log": []}));
        let failed = entry.get("kind").and_then(Value::as_str) == Some("failed");
        let dropped = entry.get("dropped").and_then(Value::as_array).map_or(0, Vec::len);
        let m = e
            .as_object_mut()
            .ok_or_else(|| internal("errors.json is not an object"))?;
        if failed {
            let n = m.get("failed_submits").and_then(Value::as_i64).unwrap_or(0) + 1;
            m.insert("failed_submits".into(), json!(n));
        }
        let d =
            m.get("dropped_items").and_then(Value::as_i64).unwrap_or(0) + i64::try_from(dropped).unwrap_or(0);
        m.insert("dropped_items".into(), json!(d));
        let mut log: Vec<Value> = m
            .get("log")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        log.push(entry.clone());
        let skip = log.len().saturating_sub(30);
        m.insert("log".into(), Value::Array(log.split_off(skip)));
        write_json(&path, &e, HINTS_ERRORS)
    }

    /// `write_current`: the step the session is on (`current.json`) and its prompt file (`prompts/`).
    pub fn write_current(&self, step: &Step, prompt: Option<&str>, scope: &str) -> Result<()> {
        if !self.persist {
            return Ok(());
        }
        let Some(prompt) = prompt else {
            return write_json(
                &self.p(&["current.json"]),
                &json!({"doc": self.doc_id, "stage": step.stage}),
                HINTS_CURRENT,
            );
        };
        let token = self.step_token(Some(step))?;
        let name = prompt_name(step);
        let pf = self.p(&["prompts", &name]);
        if let Some(d) = pf.parent() {
            std::fs::create_dir_all(d)
                .map_err(|e| internal(format!("cannot create prompts/: {}", e.kind())))?;
        }
        std::fs::write(&pf, prompt).map_err(|e| internal(format!("cannot write a prompt: {}", e.kind())))?;
        let table = match &step.chunk {
            Some(c) => self.chunk(c)?.kind == "table",
            None => false,
        };
        let mut keys = if step.stage == "pass1" {
            "category, category_type, purpose, topics, key_terms, expected_item_kinds, reading_notes, suggested_chunking".to_string()
        } else if step.stage == crate::relations::STAGE {
            "facts, items_checked, no_relations".to_string()
        } else {
            let mut k = "facts, records, entities, new_terms, unresolved_mentions".to_string();
            if step.stage == "pass3" && table {
                k.push_str(", no_item");
            }
            k
        };
        if scope == "3" && step.stage == "pass3" {
            keys.push_str(if table {
                ", rows_checked"
            } else {
                ", paragraphs_checked"
            });
        }
        let chars = prompt.chars().count();
        let approx = crate::config::estimated_tokens(chars);
        write_json(
            &self.p(&["current.json"]),
            &json!({
                "doc": self.doc_id, "stage": step.stage, "chunk": step.chunk, "index": step.index, "total": step.total,
                "step_token": token, "expects": format!("one strict JSON object with keys: {keys}"),
                "prompt_file": pf.display().to_string(), "prompt_chars": chars, "approx_tokens": approx,
            }),
            HINTS_CURRENT,
        )
    }
}
