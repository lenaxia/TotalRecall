//! `tks/tasks.py`: work items and leases around the passes machinery.
//!
//! * ownership: one worker holds one item (partial unique index `ux_leases_active`);
//! * expiry: a lease lapses at `expires_at`; the item returns to `pending` with attempts + 1, at `max_attempts` it becomes
//!   `needs_attention` (not served again until `requeue`);
//! * attempts: every rejected submission and every lapsed lease counts;
//! * audit: every submission (accepted or not) is a row of `work_item_responses`.
//!
//! The content of every step stays in the passes state files; a work item is the pair (document, step) = a row that only carries
//! who may answer it, until when, and how often it was tried. Item id: `wi_` + 16 hex of sha256 over the canonical JSON of
//! `[kind, doc, step, text digest]`.

use crate::config::PassConfig;
use crate::identity::identity_problems;
use crate::prompt::prompt_for;
use crate::redo::last_redo as last_redo_of;
use crate::session::{Env, Result, Session, Step, internal, step_key};
use crate::submit::submit as passes_submit;
use serde_json::{Map, Value, json};
use tks_core::ids::{Part, stable_hex};
use tks_core::{Error, ErrorCode};
use tks_store::{Row, Store, in_transaction, row_i64, row_str, sha256_hex};
use tks_workspace::{Workspace, canon, iso, parse_iso};

pub const WORKER_MAX_LEASES: i64 = 10;
pub const TTL_MIN: i64 = 30;
pub const TTL_MAX: i64 = 3600;
/// The implicit lease of `passes next` (policy `leases: on`).
pub const CLI_TTL: i64 = TTL_MAX;
const RELEASE_REASONS: [&str; 5] = [
    "cannot_do",
    "too_large",
    "privacy_block",
    "error",
    "cancelled_by_user",
];

/// `KIND_OF_STAGE`: the work-item kind of a passes stage.
#[must_use]
pub fn kind_of_stage(stage: &str) -> Option<&'static str> {
    match stage {
        "pass1" => Some("categorize_document"),
        "pass2" => Some("extract_chunk"),
        "pass3" => Some("review_chunk"),
        "relations" => Some("extract_relations"),
        _ => None,
    }
}

/// `STAGE_OF_KIND` order of `KIND_OF_STAGE`.
pub const STAGES: [&str; 4] = ["pass1", "pass2", "pass3", "relations"];

/// `PLAN_KINDS`: the keys of `tasks.plan` `by_kind`, in order.
pub const PLAN_KINDS: [&str; 8] = [
    "categorize_document",
    "extract_chunk",
    "review_chunk",
    "extract_relations",
    "extract_links",
    "lookup",
    "clarify_group",
    "derive",
];

/// The keys of `TEMPLATES` / `PRIORITY`, in order: the cursor kinds and `extract_links` (`LINKS_KIND`, not a cursor step).
pub const TEMPLATE_KINDS: [&str; 5] = [
    "categorize_document",
    "extract_chunk",
    "review_chunk",
    "extract_relations",
    "extract_links",
];
/// `LINKS_KIND` (`tks.passes_links`): planned and served only when `kinds` names it.
pub const LINKS_KIND: &str = "extract_links";

/// `(template id, template version, response schema id, schema version)` of a kind.
#[must_use]
pub fn template(kind: &str) -> (&'static str, i64, &'static str, i64) {
    match kind {
        "categorize_document" => ("categorize_document", 1, "CategorizeDocumentResponse", 1),
        "extract_chunk" => ("extract_chunk", 1, "ExtractChunkResponse", 1),
        "extract_relations" => ("extract_relations", 1, "ExtractRelationsResponse", 1),
        "extract_links" => ("extract_links", 1, "ExtractLinksResponse", 1),
        _ => ("review_chunk", 1, "ReviewChunkResponse", 1),
    }
}

/// `PRIORITY` of a kind.
#[must_use]
pub fn priority(kind: &str) -> i64 {
    match kind {
        "categorize_document" => 60,
        "extract_chunk" => 50,
        "extract_relations" => 30,
        "extract_links" => 20,
        _ => 40,
    }
}

use tks_core::error::with_details as err;

fn s(r: &Row, k: &str) -> String {
    row_str(r, k).unwrap_or_default().to_string()
}

fn i(r: &Row, k: &str) -> i64 {
    row_i64(r, k).unwrap_or(0)
}

/// `WorkerRef` `{id, kind, model}` from a JSON object or a bare id string.
pub fn worker_ref(worker: &Value) -> Result<Value> {
    let bad = |m: &str, path: &str| err(ErrorCode::InvalidRequest, m, json!({"path": path}));
    let obj: Map<String, Value> = match worker {
        Value::String(id) => {
            let mut m = Map::new();
            m.insert("id".into(), json!(id));
            m
        }
        Value::Object(m) => m.clone(),
        _ => return Err(bad("worker.id is required (1..128 characters)", "worker.id")),
    };
    let id = obj
        .get("id")
        .and_then(Value::as_str)
        .filter(|x| !x.is_empty() && x.chars().count() <= 128);
    let Some(id) = id else {
        return Err(bad("worker.id is required (1..128 characters)", "worker.id"));
    };
    let kind = obj.get("kind").cloned().unwrap_or_else(|| json!("script"));
    if !kind
        .as_str()
        .is_some_and(|k| ["agent", "script", "human"].contains(&k))
    {
        return Err(bad("worker.kind must be agent|script|human", "worker.kind"));
    }
    Ok(json!({"id": id, "kind": kind, "model": obj.get("model").cloned().unwrap_or(Value::Null)}))
}

/// `_ISSUE_CODES` (ordered: the relations messages name `items_checked` too, so their needles come first).
const ISSUE_CODES: [(&str, &str); 14] = [
    ("is not an answer for relations", "EMPTY_OBJECT"),
    ("no relation listed for", "EMPTY_ANSWER"),
    ("bad type", "BAD_TYPE"),
    ("unknown predicate", "UNKNOWN_PREDICATE"),
    ("not verbatim", "QUOTE_NOT_VERBATIM"),
    ("verbatim", "QUOTE_NOT_VERBATIM"),
    ("paragraphs_checked", "COVERAGE_PROOF_MISMATCH"),
    ("rows_checked", "COVERAGE_PROOF_MISMATCH"),
    ("items_checked", "COVERAGE_PROOF_MISMATCH"),
    ("bad assertion_mode", "BAD_ENUM_VALUE"),
    ("bad time_resolution", "BAD_ENUM_VALUE"),
    ("bad kind", "BAD_ENUM_VALUE"),
    ("bad status", "BAD_ENUM_VALUE"),
    ("not valid JSON", "JSON_PARSE"),
];

/// The coarse `ValidationIssue.code` of a rejection message (`SCHEMA_VIOLATION` unless it names a known class).
#[must_use]
pub fn issue_code(message: &str) -> &'static str {
    ISSUE_CODES
        .iter()
        .find(|(needle, _)| message.contains(needle))
        .map_or("SCHEMA_VIOLATION", |(_, c)| *c)
}

/// `doc_stage`: the `tasks.status` stage of a document from its counts: `unplanned` < `categorized` < `extracted` (every chunk
/// through pass 2) < `reviewed` (every chunk through pass 3 AND, when the document has the relations step, through it).
/// `n_rel_needed` (document revisions: a revision that reuses chunks of a revision without relations steps needs fewer; `None` = every chunk).
#[must_use]
#[allow(clippy::too_many_arguments)] // the reference's signature
pub fn doc_stage(
    have_chunks: bool,
    has_pass1: bool,
    n_chunks: usize,
    n2: usize,
    n3: usize,
    relations_on: bool,
    n_rel: usize,
    n_rel_needed: Option<usize>,
) -> &'static str {
    let need = n_rel_needed.unwrap_or(n_chunks);
    if !have_chunks || !has_pass1 {
        "unplanned"
    } else if n_chunks > 0 && n3 == n_chunks && (!relations_on || n_rel == need) {
        "reviewed"
    } else if n_chunks > 0 && n2 == n_chunks {
        "extracted"
    } else {
        "categorized"
    }
}

/// `Tasks.effects_from` (P7-48): the `effects` of an accepted submission from the STORED answer of a step; a count is the number of items of a
/// list (0 when the key is absent or not a list). `facts_staged` and `clarifications_opened` are 0 at every step.
#[must_use]
pub fn effects_from(stage: &str, stored: &Value) -> Value {
    let n = |k: &str| stored.get(k).and_then(Value::as_array).map_or(0, Vec::len);
    if stage == "pass1" {
        json!({"facts_stored": 0, "facts_staged": 0, "records_stored": 0, "entities_proposed": 0, "terms_recorded": n("key_terms"),
               "clarifications_opened": 0})
    } else if stage == crate::relations::STAGE {
        json!({"facts_stored": n("facts"), "facts_staged": 0, "records_stored": 0, "entities_proposed": 0, "terms_recorded": 0,
               "clarifications_opened": 0})
    } else {
        json!({"facts_stored": n("facts"), "facts_staged": 0, "records_stored": n("records"), "entities_proposed": n("entities"),
               "terms_recorded": n("new_terms"), "clarifications_opened": 0})
    }
}

/// `Tasks.effects_of(sess, stage, chunk)`: [`effects_from`] over what the session stored for the step.
#[must_use]
pub fn effects_of(sess: &Session<'_>, stage: &str, chunk: Option<&str>) -> Value {
    let stored = if stage == "pass1" {
        sess.pass1().unwrap_or_else(|| json!({}))
    } else {
        sess.load_resp(stage, chunk.unwrap_or_default())
            .and_then(|e| e.get("response").cloned())
            .filter(tks_core::pyval::truthy)
            .unwrap_or_else(|| json!({}))
    };
    effects_from(stage, &stored)
}

/// One validation issue of an in-band rejection (`_issue`): code by the wording of the message, a fix that repeats it.
#[must_use]
pub fn issue(message: &str) -> Value {
    let code = issue_code(message);
    let cut = |n: usize, dflt: &str| {
        let t: String = message.chars().take(n).collect();
        if t.is_empty() { dflt.to_string() } else { t }
    };
    json!({
        "path": "", "code": code, "severity": "error", "message": cut(500, "rejected"),
        "fix": {"action": "replace", "allowed_values": null, "suggested_value": null, "instruction": cut(400, "fix the answer")},
    })
}

/// The stored copy of an answer (`json.dumps(obj, sort_keys=True, default=str)`).
fn dumps_answer(obj: &Value) -> String {
    // a lone surrogate travels as a marker character in this crate; the stored text holds the `\udXXX` escape of the reference
    tks_textnorm::lone::unmark_json_escapes(&tks_core::pyval::py_json_dumps_sorted(obj))
}

/// A candidate (step, scope, kind) a worker may be given.
pub type Candidate = (Step, String, String);

/// `WAITING_MAX`: `tasks.next` `waiting` lists at most this many documents skipped because leased or blocked.
pub const WAITING_MAX: usize = 50;

/// The ingest-scale selection of `tasks.next` (all absent = every document of the manifest, as before).
#[derive(Debug, Clone, Default)]
pub struct NextOpts {
    /// serve only these documents, in this order
    pub doc_ids: Option<Vec<String>>,
    /// never these documents
    pub exclude_doc_ids: Vec<String>,
    /// `serveable` computed before the write lock: only these documents are looked at again
    pub prescan: Option<std::collections::BTreeSet<String>>,
    /// a worker restarted after a crash: the live leases it holds on the selected documents are handed back first (IS-8)
    pub reclaim_own: bool,
}

/// Work-item operations over one store.
pub struct Tasks<'a> {
    pub store: &'a dyn Store,
    pub ws: &'a Workspace,
    pub cfg: PassConfig,
}

impl std::fmt::Debug for Tasks<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Tasks").finish_non_exhaustive()
    }
}

impl<'a> Tasks<'a> {
    #[allow(clippy::needless_pass_by_value)] // the signature every caller uses; the policy is applied on top of it
    pub fn new(store: &'a dyn Store, ws: &'a Workspace, cfg: PassConfig) -> Result<Self> {
        if !store.has_table("work_items")? {
            return Err(Error::new(
                if store.is_read_only() {
                    ErrorCode::ReadOnly
                } else {
                    ErrorCode::InvalidRequest
                },
                "this database has no work-item tables (opened read-only, or not migrated)",
            ));
        }
        let cfg = cfg.with_policy(&ws.policies.passes); // `cfg or PassConfig.of(self.ws.policies.passes)`
        Ok(Self { store, ws, cfg })
    }

    // -- clock / policy ----------------------------------------------------------------------
    fn now(&self) -> i64 {
        self.ws.now_epoch()
    }

    fn iso_now(&self) -> String {
        self.ws.now_iso()
    }

    // -- sessions and steps --------------------------------------------------------------------
    pub fn session(&self, doc_id: &str) -> Result<Session<'a>> {
        let (meta, text) = Env { ws: self.ws }.doc(doc_id)?;
        Ok(Session::new(
            doc_id,
            meta,
            text,
            self.store,
            &self.ws.passes_base(),
            self.cfg.clone(),
            true,
        )
        .with_corpus_dir(&self.ws.corpus_dir)
        .with_derive_rule_version(self.ws.policies.derive_rule_version))
    }

    pub fn docs(&self) -> Result<Vec<String>> {
        Env { ws: self.ws }.docs()
    }

    #[must_use]
    pub fn item_id(kind: &str, doc_id: &str, step: &Step, sess: &Session<'_>) -> String {
        Self::item_id_of(kind, doc_id, step, &sess.sha)
    }

    /// `_wid(kind, doc_id, step, sha)`.
    #[must_use]
    pub fn item_id_of(kind: &str, doc_id: &str, step: &Step, sha: &str) -> String {
        let h = stable_hex(
            "wi",
            &[
                Part::Str(kind),
                Part::Str(doc_id),
                Part::Str(&step.key()),
                Part::Str(sha),
            ],
            24,
        )
        .unwrap_or_default();
        format!("wi_{}", &h[..16])
    }

    fn step_done(sess: &Session<'_>, stage: &str, chunk: Option<&str>) -> bool {
        if stage == "pass1" {
            sess.pass1().is_some()
        } else {
            sess.resp_path(stage, chunk.unwrap_or_default()).exists()
        }
    }

    /// The next step of this document that a worker may be given, with its scope and kind (`None` + reason when nothing).
    pub fn candidates(&self, sess: &Session<'_>, kinds: Option<&[String]>) -> Result<Option<Candidate>> {
        Ok(self.candidate_of(&self.steps_of(sess)?, kinds))
    }

    /// `DocStates.steps_of(t, sess)`: the cursor steps `candidate_of` reads ({scope: step}), computed in the order `candidates`
    /// always computed them (computing them may adopt the model's chunking).
    pub fn steps_of(&self, sess: &Session<'_>) -> Result<Map<String, Value>> {
        let mut steps = Map::new();
        if self.ws.policies.lease.independent_review {
            let st = sess.step(true, "12")?;
            let go_on = st.stage != "pass1" && st.stage != "pass2";
            steps.insert("12".into(), st.to_value());
            if go_on {
                let s3 = sess.step(true, "3")?;
                let done = s3.stage == "done";
                steps.insert("3".into(), s3.to_value());
                if done {
                    steps.insert("all".into(), sess.step(true, "all")?.to_value());
                }
            }
        } else {
            steps.insert("all".into(), sess.step(true, "all")?.to_value());
        }
        Ok(steps)
    }

    /// `candidate_of(steps, kinds)`: `candidates` from the cursor steps of a document (no file read).
    #[must_use]
    pub fn candidate_of(&self, steps: &Map<String, Value>, kinds: Option<&[String]>) -> Option<Candidate> {
        let wanted = |k: &str| kinds.is_none_or(|ks| ks.is_empty() || ks.iter().any(|x| x == k));
        let pick = |step: Step, scope: &str| -> Option<Candidate> {
            let k = kind_of_stage(&step.stage)?;
            wanted(k).then(|| (step, scope.to_string(), k.to_string()))
        };
        let get = |k: &str| steps.get(k).map(Step::from_value);
        if self.ws.policies.lease.independent_review {
            let st = get("12")?;
            if st.stage == "pass1" || st.stage == "pass2" {
                return pick(st, "12");
            }
            let s3 = get("3")?;
            if s3.stage == "pass3" {
                return pick(s3, "3");
            }
            if s3.stage == "done" {
                // passes 1-3 are answered: the relations step (any worker)
                let sa = get("all")?;
                if sa.stage == crate::relations::STAGE {
                    return pick(sa, "all");
                }
            }
            return None;
        }
        pick(get("all")?, "all")
    }

    /// `status_fields(sess)`: the file-derived part of a document's `tasks.status` entry (no adoption, no database).
    pub fn status_fields(&self, sess: &Session<'_>) -> Result<Value> {
        let have_chunks = sess.p(&["chunks.json"]).exists();
        let ids = if have_chunks {
            sess.chunk_ids()?
        } else {
            Vec::new()
        };
        let n2 = if have_chunks { sess.done("pass2")?.len() } else { 0 };
        // XF-7: no review step: nothing to review
        let n3 = if !have_chunks {
            0
        } else if sess.review_on() {
            sess.done("pass3")?.len()
        } else {
            ids.len()
        };
        // a document with a relations step is done only when it is answered
        let rel_on = have_chunks && sess.pass1().is_some() && sess.relations_enabled();
        let nr = if rel_on {
            sess.done(crate::relations::STAGE)?.len()
        } else {
            0
        };
        let rel_ids = if rel_on { sess.relations_ids()? } else { Vec::new() };
        let stage = doc_stage(
            have_chunks,
            have_chunks && sess.pass1().is_some(),
            ids.len(),
            n2,
            n3,
            rel_on,
            nr,
            Some(rel_ids.len()),
        );
        let mut rev = Map::new();
        if sess.revision >= 2 {
            rev.insert("revision".into(), json!(sess.revision));
            if have_chunks && let Some(ru) = sess.reuse_summary() {
                rev.insert("reuse".into(), ru);
            }
        }
        Ok(
            json!({"stage": stage, "chunks_total": ids.len(), "extract_done": n2, "review_done": n3,
                  "relations_total": rel_ids.len(), "relations_done": nr, "rev": rev}),
        )
    }

    // -- rows ----------------------------------------------------------------------------------
    pub fn row(&self, id: &str) -> Result<Option<Row>> {
        Ok(self
            .store
            .query("SELECT * FROM work_items WHERE work_item_id=?", &[json!(id)])?
            .into_iter()
            .next())
    }

    pub fn need(&self, id: &str) -> Result<Row> {
        self.row(id)?.ok_or_else(|| {
            err(
                ErrorCode::NotFound,
                format!("no work item {id}"),
                json!({"work_item_id": id}),
            )
        })
    }

    fn active_lease(&self, id: &str) -> Result<Option<Row>> {
        Ok(self
            .store
            .query(
                "SELECT * FROM leases WHERE work_item_id=? AND released_at IS NULL",
                &[json!(id)],
            )?
            .into_iter()
            .next())
    }

    fn lease_row(&self, id: &str) -> Result<Option<Row>> {
        Ok(self
            .store
            .query("SELECT * FROM leases WHERE lease_id=?", &[json!(id)])?
            .into_iter()
            .next())
    }

    fn ensure_item(&self, sess: &Session<'_>, step: &Step, scope: &str, kind: &str) -> Result<Row> {
        self.ensure_item_of(&sess.doc_id, &sess.sha, step, scope, kind)
    }

    /// `ensure_item(_Doc(doc_id, sha), ...)`: the item of a step from the document id and text digest only (a cached document).
    fn ensure_item_of(&self, doc_id: &str, sha: &str, step: &Step, scope: &str, kind: &str) -> Result<Row> {
        let wid = Self::item_id_of(kind, doc_id, step, sha);
        if let Some(r) = self.row(&wid)? {
            return Ok(r);
        }
        let (tmpl, ver, schema, sver) = template(kind);
        let now = self.iso_now();
        let inputs = json!({"kind": kind, "doc_id": doc_id, "stage": step.stage, "chunk": step.chunk, "step": step.key(), "scope": scope});
        let digest = sha256_hex(canon(&json!([kind, doc_id, step.key(), sha])).as_bytes());
        in_transaction(self.store, || {
            self.store.execute(
                "INSERT INTO work_items (work_item_id, kind, state, template_id, template_version, response_schema_id, \
                 response_schema_version, inputs, priority, attempts, max_attempts, depends_on, doc_id, state_digest, created_at, \
                 updated_at) VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?) ON CONFLICT DO NOTHING",
                &[
                    json!(wid), json!(kind), json!("pending"), json!(tmpl), json!(ver), json!(schema), json!(sver),
                    json!(tks_core::pyval::py_json_dumps_sorted(&inputs)), json!(priority(kind)), json!(0), json!(self.ws.policies.lease.max_attempts),
                    json!("[]"), json!(doc_id), json!(digest), json!(now), json!(now),
                ],
            )?;
            Ok(())
        })?;
        self.need(&wid)
    }

    fn set_state(&self, id: &str, state: &str, attempts: Option<i64>) -> Result<()> {
        match attempts {
            None => self.store.execute(
                "UPDATE work_items SET state=?, updated_at=? WHERE work_item_id=?",
                &[json!(state), json!(self.iso_now()), json!(id)],
            )?,
            Some(a) => self.store.execute(
                "UPDATE work_items SET state=?, attempts=?, updated_at=? WHERE work_item_id=?",
                &[json!(state), json!(a), json!(self.iso_now()), json!(id)],
            )?,
        };
        Ok(())
    }

    fn release_lease(&self, lease_id: &str, reason: &str) -> Result<()> {
        self.store.execute(
            "UPDATE leases SET released_at=?, release_reason=? WHERE lease_id=?",
            &[json!(self.iso_now()), json!(reason), json!(lease_id)],
        )?;
        Ok(())
    }

    // -- expiry --------------------------------------------------------------------------------
    /// Release every lease whose `expires_at` has passed: the item goes back to `pending` with attempts + 1, or to
    /// `needs_attention` at the attempts cap. Called at the start of every operation. Returns the ids of the items it touched.
    pub fn reclaim(&self) -> Result<Vec<String>> {
        let mut out = Vec::new();
        if self.store.is_read_only() {
            return Ok(out); // a read-only handle sees lapsed leases but cannot release them
        }
        let now = self.iso_now();
        let lapsed = self.store.query(
            "SELECT * FROM leases WHERE released_at IS NULL AND expires_at <= ? ORDER BY expires_at, lease_id",
            &[json!(now)],
        )?;
        if lapsed.is_empty() {
            return Ok(out);
        }
        in_transaction(self.store, || {
            // D08 (WP07): the list is read again under the write lock, and a lease is expired only while it is still unreleased: a
            // lease another process released (`submitted`) between the first look and this unit keeps its release and its item
            let lapsed = self.store.query(
                "SELECT * FROM leases WHERE released_at IS NULL AND expires_at <= ? ORDER BY expires_at, lease_id",
                &[json!(now)],
            )?;
            for ls in &lapsed {
                let item = self.need(&s(ls, "work_item_id"))?;
                let attempts = i(&item, "attempts") + 1;
                let dead = attempts >= i(&item, "max_attempts");
                self.store.execute(
                    "UPDATE leases SET released_at=?, release_reason='expired' WHERE lease_id=? AND released_at IS NULL",
                    &[json!(now), json!(s(ls, "lease_id"))],
                )?;
                self.set_state(
                    &s(&item, "work_item_id"),
                    if dead { "needs_attention" } else { "pending" },
                    Some(attempts),
                )?;
                out.push(s(&item, "work_item_id"));
            }
            Ok(())
        })?;
        Ok(out)
    }

    // -- json views ------------------------------------------------------------------------------
    #[must_use]
    pub fn lease_json(ls: Option<&Row>) -> Value {
        let Some(ls) = ls else {
            return Value::Null;
        };
        let g = |k: &str| ls.get(k).cloned().unwrap_or(Value::Null);
        json!({
            "lease_id": g("lease_id"), "work_item_id": g("work_item_id"), "worker_id": g("worker_id"),
            "acquired_at": g("acquired_at"), "expires_at": g("expires_at"), "heartbeat_at": g("heartbeat_at"),
            "extensions": g("extensions"),
        })
    }

    /// `step_token_of`: the identity token of the item's step against the document's state NOW (`None` when the document or the
    /// step cannot be read).
    #[must_use]
    pub fn step_token_of(&self, inputs: &Value, sess: Option<&Session<'_>>) -> Value {
        let stage = inputs.get("stage").and_then(Value::as_str);
        let doc = inputs.get("doc_id").and_then(Value::as_str);
        let (Some(stage), Some(doc)) = (stage, doc) else {
            return Value::Null;
        };
        let owned;
        let sess = if let Some(s) = sess {
            s
        } else {
            let Ok(s) = self.session(doc) else {
                return Value::Null;
            };
            owned = s;
            &owned
        };
        let step = Step::probe(stage, inputs.get("chunk").and_then(Value::as_str));
        sess.step_token(Some(&step)).map_or(Value::Null, Value::String)
    }

    fn item_json(
        &self,
        row: &Row,
        prompt: Option<&str>,
        lease: Option<&Row>,
        sess: Option<&Session<'_>>,
    ) -> Value {
        let g = |k: &str| row.get(k).cloned().unwrap_or(Value::Null);
        let parse = |k: &str, dflt: &str| {
            tks_core::json::parse_str(row_str(row, k).filter(|t| !t.is_empty()).unwrap_or(dflt))
                .unwrap_or(Value::Null)
        };
        let pr = prompt.map_or(Value::Null, |p| {
            let chars = p.chars().count();
            json!({
                "text": p, "chars": chars,
                "estimated_tokens": crate::config::estimated_tokens(chars),
                "untrusted_spans": [],
            })
        });
        let inputs = parse("inputs", "null");
        let token = self.step_token_of(&inputs, sess);
        json!({
            "work_item_id": g("work_item_id"), "kind": g("kind"), "state": g("state"), "template_id": g("template_id"),
            "template_version": g("template_version"),
            "response_schema": {"id": g("response_schema_id"), "version": g("response_schema_version")},
            "inputs": inputs, "prompt": pr, "priority": g("priority"), "attempts": g("attempts"),
            "max_attempts": g("max_attempts"), "depends_on": parse("depends_on", "[]"), "doc_id": g("doc_id"),
            "created_at": g("created_at"), "lease": Self::lease_json(lease), "state_digest": g("state_digest"),
            "step_token": token,
        })
    }

    // -- plan ----------------------------------------------------------------------------------
    /// Create the work item of each document's CURRENT step (the passes cursor); steps further on do not exist until the step
    /// before them is answered, because their prompts contain its answer. Replanning inserts nothing.
    pub fn plan(&self, doc_ids: Option<&[String]>, kinds: Option<&[String]>) -> Result<Value> {
        self.reclaim()?;
        let (mut created, mut existing) = (0, 0);
        let mut by_kind: Map<String, Value> =
            PLAN_KINDS.iter().map(|k| ((*k).to_string(), json!(0))).collect();
        let mut ids: Vec<String> = Vec::new();
        let mut kinds_v: Option<Vec<String>> = kinds.map(<[String]>::to_vec);
        if kinds.is_some_and(|k| k.iter().any(|x| x == LINKS_KIND)) {
            // the links step (graph): its own selection of chunks
            let lp = self.links_plan(doc_ids, &[], None)?;
            created = lp["created"].as_i64().unwrap_or(0);
            existing = lp["existing"].as_i64().unwrap_or(0);
            ids = lp["work_item_ids"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect();
            by_kind.insert(LINKS_KIND.into(), json!(created));
            let rest: Vec<String> = kinds
                .unwrap_or_default()
                .iter()
                .filter(|k| *k != LINKS_KIND)
                .cloned()
                .collect();
            if rest.is_empty() {
                return Ok(
                    json!({"created": created, "existing": existing, "by_kind": by_kind, "work_item_ids": ids}),
                );
            }
            kinds_v = Some(rest);
        }
        let kinds = kinds_v.as_deref();
        let docs = match doc_ids.filter(|d| !d.is_empty()) {
            Some(d) => d.to_vec(),
            None => self.docs()?,
        };
        let st = crate::docstate::DocStates::new(self)?;
        st.expect(&docs);
        for d in docs {
            let (rec, _) = st.get(&d, true)?;
            let Some((step, scope, kind)) =
                self.candidate_of(rec["steps"].as_object().unwrap_or(&Map::new()), kinds)
            else {
                continue;
            };
            let sha = rec["sha"].as_str().unwrap_or_default();
            let wid = Self::item_id_of(&kind, &d, &step, sha);
            let had = self.row(&wid)?.is_some();
            if !had {
                self.ensure_item_of(&d, sha, &step, &scope, &kind)?;
            }
            ids.push(wid);
            if had {
                existing += 1;
            } else {
                created += 1;
                let n = by_kind.get(&kind).and_then(Value::as_i64).unwrap_or(0) + 1;
                by_kind.insert(kind, json!(n));
            }
        }
        st.save();
        Ok(json!({"created": created, "existing": existing, "by_kind": by_kind, "work_item_ids": ids}))
    }

    // -- next ----------------------------------------------------------------------------------
    /// Lease the next work item(s) to `worker`.
    pub fn next(
        &self,
        worker: &Value,
        kinds: Option<&[String]>,
        doc_id: Option<&str>,
        max_items: i64,
        lease_seconds: Option<i64>,
    ) -> Result<Value> {
        self.next_with(
            worker,
            kinds,
            doc_id,
            max_items,
            lease_seconds,
            &NextOpts::default(),
        )
    }

    /// `next(worker, kinds, doc_id, max_items, lease_seconds, doc_ids=, exclude_doc_ids=, prescan=, reclaim_own=)`: lease up to
    /// `max_items` steps: the current step of each document in document order (`doc_id` alone, else `doc_ids` in their order, else
    /// every document of the manifest), skipping `exclude_doc_ids`.
    #[allow(clippy::too_many_lines)] // `Tasks.next` of the reference step by step
    pub fn next_with(
        &self,
        worker: &Value,
        kinds: Option<&[String]>,
        doc_id: Option<&str>,
        max_items: i64,
        lease_seconds: Option<i64>,
        opts: &NextOpts,
    ) -> Result<Value> {
        let worker = worker_ref(worker)?;
        let wid_str = worker["id"].as_str().unwrap_or_default().to_string();
        self.reclaim()?;
        let ttl0 = TTL_MIN.max(
            TTL_MAX.min(
                lease_seconds
                    .filter(|x| *x != 0)
                    .unwrap_or(self.ws.policies.lease.default_seconds),
            ),
        );
        if opts.reclaim_own {
            let own = self.reattach_own(&wid_str, kinds, doc_id, opts, ttl0, max_items)?;
            if !own.is_empty() {
                return Ok(json!({"items": own, "empty_reason": null}));
            }
        }
        let held = self
            .store
            .query(
                "SELECT COUNT(*) n FROM leases WHERE worker_id=? AND released_at IS NULL",
                &[json!(wid_str)],
            )?
            .first()
            .map_or(0, |r| i(r, "n"));
        if held >= WORKER_MAX_LEASES {
            return Err(err(
                ErrorCode::WorkerLimit,
                format!(
                    "worker {} already holds {held} leases",
                    tks_ontology::py_repr(&wid_str)
                ),
                json!({"held": held}),
            ));
        }
        let ttl = TTL_MIN.max(
            TTL_MAX.min(
                lease_seconds
                    .filter(|x| *x != 0)
                    .unwrap_or(self.ws.policies.lease.default_seconds),
            ),
        );
        let room = max_items.max(1).min(WORKER_MAX_LEASES - held);
        let mut items: Vec<Value> = Vec::new();
        let mut reasons: Vec<&str> = Vec::new();
        let full = |items: &Vec<Value>| i64::try_from(items.len()).unwrap_or(i64::MAX) >= room;
        let mut kinds_v: Option<Vec<String>> = kinds.map(<[String]>::to_vec);
        if kinds.is_some_and(|k| k.iter().any(|x| x == LINKS_KIND)) {
            // extract_links items (tks.passes_links), served before the cursor kinds named with them
            let mut mentions: Option<crate::links::Mentions> = None;
            let one = doc_id.filter(|d| !d.is_empty());
            for row in self.links_pending_rows(one)? {
                if full(&items) {
                    break;
                }
                // LG-1: the selection (`doc_ids`, `exclude_doc_ids`) scopes the links items as it scopes the cursor steps
                let d = s(&row, "doc_id");
                if one.is_none()
                    && (opts.doc_ids.as_ref().is_some_and(|l| !l.contains(&d))
                        || opts.exclude_doc_ids.contains(&d))
                {
                    continue;
                }
                let ls = if s(&row, "state") == "pending" {
                    self.take_lease(&row, &worker, ttl)?
                } else {
                    None
                };
                let Some(ls) = ls else {
                    reasons.push("all_leased");
                    continue;
                };
                if mentions.is_none() {
                    mentions = Some(crate::links::Mentions::new(self.store)?);
                }
                let prompt = self.links_prompt_of(&row, mentions.as_ref())?;
                let fresh = self.need(&s(&row, "work_item_id"))?;
                items.push(self.item_json(&fresh, Some(&prompt), Some(&ls), None));
            }
            let rest: Vec<String> = kinds
                .unwrap_or_default()
                .iter()
                .filter(|k| *k != LINKS_KIND)
                .cloned()
                .collect();
            if rest.is_empty() {
                let reason = if !items.is_empty() {
                    Value::Null
                } else if reasons.contains(&"all_leased") {
                    json!("all_leased")
                } else {
                    json!("nothing_pending")
                };
                return Ok(json!({"items": items, "empty_reason": reason}));
            }
            kinds_v = Some(rest);
        }
        let kinds = kinds_v.as_deref();
        let st = crate::docstate::DocStates::new(self)?;
        let mut waiting: Vec<Value> = Vec::new();
        let docs: Vec<String> = match (doc_id.filter(|d| !d.is_empty()), &opts.doc_ids) {
            (Some(d), _) => vec![d.to_string()],
            (None, Some(list)) => list.clone(),
            (None, None) => self.docs()?,
        };
        st.expect(&docs);
        for d in docs {
            if full(&items) {
                break;
            }
            if opts.exclude_doc_ids.contains(&d) {
                continue;
            }
            if opts.prescan.as_ref().is_some_and(|p| !p.contains(&d)) {
                reasons.push("nothing_pending");
                continue;
            }
            let (rec, sess) = st.get(&d, true)?;
            let Some((step, scope, kind)) =
                self.candidate_of(rec["steps"].as_object().unwrap_or(&Map::new()), kinds)
            else {
                reasons.push("nothing_pending");
                continue;
            };
            if sess
                .as_ref()
                .is_some_and(|ss| Self::step_done(ss, &step.stage, step.chunk.as_deref()))
            {
                continue; // cannot happen for a cursor step; defensive
            }
            let sha = rec["sha"].as_str().unwrap_or_default().to_string();
            let wid = Self::item_id_of(&kind, &d, &step, &sha);
            let mut row = match self.row(&wid)? {
                Some(r) => r,
                None => self.ensure_item_of(&d, &sha, &step, &scope, &kind)?,
            };
            if s(&row, "state") == "submitted" {
                // the step was reopened (`passes redo`): back to the pool, under the write lock and only while the passes state still
                // asks for the step (another process may have answered it since this loop read the files). The accepted response of
                // the earlier answer stays accepted until a new answer is accepted, which supersedes it (D34).
                let reopened = in_transaction(self.store, || {
                    let fresh = self.need(&wid)?;
                    if s(&fresh, "state") != "submitted"
                        || Self::step_done(&self.session(&d)?, &step.stage, step.chunk.as_deref())
                    {
                        return Ok(false);
                    }
                    self.set_state(&wid, "pending", Some(0))?;
                    Ok(true)
                })?;
                row = self.need(&wid)?;
                if !reopened && s(&row, "state") == "submitted" {
                    reasons.push("nothing_pending");
                    continue;
                }
            }
            if ["needs_attention", "cancelled"].contains(&s(&row, "state").as_str()) {
                reasons.push("nothing_pending");
                continue;
            }
            if kind == "review_chunk"
                && self.ws.policies.lease.independent_review
                && self.did_earlier_pass(&d, &wid_str)?
            {
                reasons.push("blocked_by_dependencies");
                if waiting.len() < WAITING_MAX {
                    waiting.push(json!({"doc_id": d, "reason": "blocked_by_dependencies"}));
                }
                continue;
            }
            let ls = if s(&row, "state") == "leased" && self.active_lease(&wid)?.is_some() {
                None
            } else {
                self.take_lease(&row, &worker, ttl)?
            };
            let Some(ls) = ls else {
                reasons.push("all_leased");
                if waiting.len() < WAITING_MAX {
                    waiting.push(json!({"doc_id": d, "reason": "all_leased"}));
                }
                continue;
            };
            let sess = match sess {
                Some(ss) => ss,
                None => self.session(&d)?,
            };
            let prompt = prompt_for(&sess, &step, &scope)?;
            sess.write_current(&step, prompt.as_deref(), &scope)?; // keeps current.json in step with the lease
            let fresh = self.need(&s(&row, "work_item_id"))?;
            items.push(self.item_json(&fresh, prompt.as_deref(), Some(&ls), Some(&sess)));
        }
        let reason = if items.is_empty() {
            Some(if reasons.contains(&"all_leased") {
                "all_leased"
            } else if reasons.contains(&"blocked_by_dependencies") {
                "blocked_by_dependencies"
            } else {
                "nothing_pending"
            })
        } else {
            None
        };
        st.save();
        let mut out = json!({"items": items, "empty_reason": reason});
        if !waiting.is_empty() && (opts.doc_ids.is_some() || !opts.exclude_doc_ids.is_empty()) {
            out["waiting"] = Value::Array(waiting); // additive: the selection forms only (older callers see no change)
        }
        Ok(out)
    }

    /// `_reattach_own`: the items `worker` holds a live lease on (in the selection, of `kinds`), each lease extended to now + ttl, their
    /// prompts rendered as `get(include_prompt=True)` renders them. An item whose step is no longer current is left to lapse.
    fn reattach_own(
        &self,
        worker_id: &str,
        kinds: Option<&[String]>,
        doc_id: Option<&str>,
        opts: &NextOpts,
        ttl: i64,
        max_items: i64,
    ) -> Result<Vec<Value>> {
        let rows = self.store.query(
            "SELECT l.lease_id, l.work_item_id FROM leases l WHERE l.worker_id=? AND l.released_at IS NULL ORDER BY l.acquired_at, l.lease_id",
            &[json!(worker_id)],
        )?;
        let sel: Option<Vec<String>> = match (doc_id.filter(|d| !d.is_empty()), &opts.doc_ids) {
            (Some(d), _) => Some(vec![d.to_string()]),
            (None, Some(l)) => Some(l.clone()),
            (None, None) => None,
        };
        let cap = usize::try_from(max_items.max(1)).unwrap_or(1);
        let mut out = Vec::new();
        for r in rows {
            if out.len() >= cap {
                break;
            }
            let wid = s(&r, "work_item_id");
            let Some(item) = self.row(&wid)? else { continue };
            let doc = s(&item, "doc_id");
            if s(&item, "state") != "leased"
                || opts.exclude_doc_ids.contains(&doc)
                || sel.as_ref().is_some_and(|l| !l.contains(&doc))
                || kinds.is_some_and(|k| !k.is_empty() && !k.contains(&s(&item, "kind")))
            {
                continue;
            }
            let got = self.get(&wid, true)?;
            let Some(text) = got["work_item"]["prompt"]["text"]
                .as_str()
                .filter(|t| !t.is_empty())
                .map(str::to_string)
            else {
                continue;
            };
            let now = self.now();
            in_transaction(self.store, || {
                self.store.execute(
                    "UPDATE leases SET expires_at=?, heartbeat_at=? WHERE lease_id=?",
                    &[json!(iso(now + ttl)), json!(iso(now)), json!(s(&r, "lease_id"))],
                )?;
                Ok(())
            })?;
            let sess = self.session(&doc).ok();
            let fresh = self.need(&wid)?;
            let ls = self.lease_row(&s(&r, "lease_id"))?;
            out.push(self.item_json(&fresh, Some(&text), ls.as_ref(), sess.as_ref()));
        }
        Ok(out)
    }

    /// `serveable(kinds, doc_ids, exclude_doc_ids)`: the documents (of `doc_ids`, else of the manifest, less `exclude_doc_ids`) whose
    /// current step is one `kinds` allows: the read phase of `next`, run without the write lock.
    pub fn serveable(
        &self,
        kinds: Option<&[String]>,
        doc_ids: Option<&[String]>,
        exclude_doc_ids: &[String],
    ) -> Result<std::collections::BTreeSet<String>> {
        let mut out = std::collections::BTreeSet::new();
        let docs = match doc_ids {
            Some(d) => d.to_vec(),
            None => self.docs()?,
        };
        let st = crate::docstate::DocStates::new(self)?;
        st.expect(&docs);
        for d in docs {
            if exclude_doc_ids.contains(&d) || out.contains(&d) {
                continue;
            }
            match st.get(&d, true) {
                Err(_) => {
                    out.insert(d); // let the locked phase raise what it raises
                }
                Ok((rec, _)) => {
                    if self
                        .candidate_of(rec["steps"].as_object().unwrap_or(&Map::new()), kinds)
                        .is_some()
                    {
                        out.insert(d);
                    }
                }
            }
        }
        st.save();
        Ok(out)
    }

    // -- the links step (tks.passes_links, kind extract_links) -------------------------------------------------------------------
    /// `passes_links.plan(T, doc_ids, allow_flags)`: the `extract_links` items of every candidate chunk without an answer.
    pub fn links_plan(
        &self,
        doc_ids: Option<&[String]>,
        allow_flags: &[String],
        mentions: Option<&crate::links::Mentions>,
    ) -> Result<Value> {
        self.reclaim()?;
        let owned;
        let mentions = if let Some(m) = mentions {
            m
        } else {
            owned = crate::links::Mentions::new(self.store)?;
            &owned
        };
        let (mut created, mut existing) = (0i64, 0i64);
        let (mut ids, mut flagged): (Vec<String>, Vec<String>) = (Vec::new(), Vec::new());
        let docs = match doc_ids.filter(|d| !d.is_empty()) {
            Some(d) => d.to_vec(),
            None => self.docs()?,
        };
        self.store.begin()?;
        let body = (|| -> Result<()> {
            for d in docs {
                let sess = self.session(&d)?;
                if !sess.p(&["chunks.json"]).exists() {
                    continue;
                }
                if crate::links::blocked(&sess, &self.ws.policies.privacy.blocked_flags, allow_flags)
                    .is_some()
                {
                    flagged.push(d);
                    continue;
                }
                for ch in sess.chunks()? {
                    if sess.resp_path(crate::links::STAGE, &ch.id).exists() {
                        continue;
                    }
                    let sents = crate::links::candidate_sentences(&sess, &ch, mentions);
                    if sents.is_empty() {
                        continue;
                    }
                    let step = format!("{}:{}", crate::links::STAGE, ch.id);
                    let h = stable_hex(
                        "wi",
                        &[
                            Part::Str(LINKS_KIND),
                            Part::Str(&d),
                            Part::Str(&step),
                            Part::Str(&sess.sha),
                        ],
                        24,
                    )
                    .unwrap_or_default();
                    let wid = format!("wi_{}", &h[..16]);
                    if self.row(&wid)?.is_some() {
                        existing += 1;
                        ids.push(wid);
                        continue;
                    }
                    let inputs = json!({"kind": LINKS_KIND, "doc_id": d, "stage": crate::links::STAGE, "chunk": ch.id, "step": step,
                                        "scope": crate::links::STAGE, "sentences": sents});
                    let digest = sha256_hex(canon(&json!([LINKS_KIND, d, step, sess.sha])).as_bytes());
                    let now = self.iso_now();
                    self.store.execute(
                        "INSERT INTO work_items (work_item_id, kind, state, template_id, template_version, response_schema_id, \
                         response_schema_version, inputs, priority, attempts, max_attempts, depends_on, doc_id, state_digest, created_at, \
                         updated_at) VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?) ON CONFLICT DO NOTHING",
                        &[
                            json!(wid), json!(LINKS_KIND), json!("pending"), json!(LINKS_KIND), json!(1), json!("ExtractLinksResponse"),
                            json!(1), json!(tks_core::pyval::py_json_dumps_sorted(&inputs)), json!(20), json!(0),
                            json!(self.ws.policies.lease.max_attempts), json!("[]"), json!(d), json!(digest), json!(now), json!(now),
                        ],
                    )?;
                    created += 1;
                    ids.push(wid);
                }
            }
            Ok(())
        })();
        if let Err(e) = body {
            let _ = self.store.rollback();
            return Err(e);
        }
        self.store.commit()?;
        Ok(
            json!({"created": created, "existing": existing, "work_item_ids": ids, "skipped_flagged": flagged}),
        )
    }

    /// `passes_links.pending_rows(T, doc_id)`.
    pub fn links_pending_rows(&self, doc_id: Option<&str>) -> Result<Vec<Row>> {
        let q = "SELECT * FROM work_items WHERE kind=? AND state IN ('pending','leased')";
        Ok(match doc_id {
            Some(d) => self.store.query(
                &format!("{q} AND doc_id=? ORDER BY priority DESC, doc_id, work_item_id"),
                &[json!(LINKS_KIND), json!(d)],
            )?,
            None => self.store.query(
                &format!("{q} ORDER BY priority DESC, doc_id, work_item_id"),
                &[json!(LINKS_KIND)],
            )?,
        })
    }

    /// `passes_links.prompt_of(T, row, mentions)`.
    pub fn links_prompt_of(&self, row: &Row, mentions: Option<&crate::links::Mentions>) -> Result<String> {
        let inputs: Value = tks_core::json::parse_str(&s(row, "inputs")).unwrap_or(Value::Null);
        let sess = self.session(inputs["doc_id"].as_str().unwrap_or_default())?;
        let chunk = sess.chunk(inputs["chunk"].as_str().unwrap_or_default())?;
        let sents: Vec<String> = inputs["sentences"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(str::to_string)
            .collect();
        let owned;
        let m = if let Some(m) = mentions {
            m
        } else {
            owned = crate::links::Mentions::new(self.store)?;
            &owned
        };
        crate::links::build_prompt(&sess, &chunk, &sents, m, Some(&s(row, "work_item_id")))
    }

    /// `passes_links.submit(T, item, lease, response)`: validate and store the answer of a leased `extract_links` item.
    pub fn links_submit(&self, item: &Row, ls: &Row, response: &Value) -> Result<Value> {
        let inputs: Value = tks_core::json::parse_str(&s(item, "inputs")).unwrap_or(Value::Null);
        let sess = self.session(&s(item, "doc_id"))?;
        let chunk_id = inputs["chunk"].as_str().unwrap_or_default().to_string();
        let sents: Vec<String> = inputs["sentences"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(str::to_string)
            .collect();
        let (mut obj, mut parse_error) = (response.clone(), None::<String>);
        if let Value::String(text) = response {
            match tks_validate::extract::parse_response(text) {
                Ok(v) => obj = v,
                Err(e) => {
                    obj = Value::Null;
                    parse_error = Some(e.message());
                }
            }
        }
        let (clean, errs, warns) = if obj.is_null() {
            let msg = parse_error.map_or_else(
                || "bad type: the answer must be a JSON object, got null".to_string(),
                |e| format!("the answer is not valid JSON: {e}"),
            );
            (None, vec![msg], Vec::new())
        } else if sess.resp_path(crate::links::STAGE, &chunk_id).exists() {
            (
                None,
                vec!["this links step is already answered: nothing was stored".to_string()],
                Vec::new(),
            )
        } else {
            crate::links::validate(&sess, &sess.chunk(&chunk_id)?, &obj, sents.len())
        };
        let accepted = clean.is_some();
        let worker = s(ls, "worker_id");
        if let Some(c) = &clean {
            crate::links::store_answer(&sess, &chunk_id, c, &worker, &self.iso_now(), &sents)?;
        }
        let work_item_id = s(item, "work_item_id");
        let attempt = i(item, "attempts") + 1;
        let max_attempts = i(item, "max_attempts");
        let seq = self.next_seq(&work_item_id)?;
        let issues: Vec<Value> = if accepted {
            Vec::new()
        } else {
            errs.iter().map(|e| issue(e)).collect()
        };
        let rsp_hash = stable_hex("rsp", &[Part::Str(&work_item_id), Part::Int(i128::from(seq))], 24)
            .unwrap_or_default();
        let lease_id = s(ls, "lease_id");
        let mut out = json!({
            "work_item_id": work_item_id, "accepted": accepted, "state": null, "attempts_used": attempt,
            "attempts_left": (max_attempts - attempt).max(0), "issues": issues,
            "warnings": warns.iter().map(|w| { let mut v = issue(w); v["severity"] = json!("warning"); v }).collect::<Vec<_>>(),
            "effects": null, "next_work_item_ids": [],
        });
        in_transaction(self.store, || {
            self.store.execute(
                "INSERT INTO work_item_responses (response_id, work_item_id, attempt, worker_id, accepted, response, issues, submitted_at) \
                 VALUES (?,?,?,?,?,?,?,?)",
                &[
                    json!(format!("rsp_{}", &rsp_hash[..16])), json!(work_item_id), json!(seq), json!(worker), json!(i64::from(accepted)),
                    json!(dumps_answer(&obj)), json!(tks_core::pyval::py_json_dumps_sorted(&Value::Array(issues.clone()))),
                    json!(self.iso_now()),
                ],
            )?;
            if let Some(c) = &clean {
                self.release_lease(&lease_id, "submitted")?;
                self.set_state(&work_item_id, "submitted", Some(attempt))?;
                out["state"] = json!("submitted");
                out["effects"] = json!({"facts_stored": c["facts"].as_array().map_or(0, Vec::len), "facts_staged": 0, "records_stored": 0,
                                        "entities_proposed": 0, "terms_recorded": 0, "clarifications_opened": 0});
            } else {
                let dead = attempt >= max_attempts;
                if dead {
                    self.release_lease(&lease_id, "attempts_exhausted")?;
                }
                self.set_state(
                    &work_item_id,
                    if dead { "needs_attention" } else { "leased" },
                    Some(attempt),
                )?;
                out["state"] = json!(if dead { "needs_attention" } else { "leased" });
            }
            Ok(())
        })?;
        Ok(out)
    }

    /// Ordinal of the next response row of this item (`attempt` of `work_item_responses`: unique per item, never reused).
    fn next_seq(&self, id: &str) -> Result<i64> {
        Ok(self
            .store
            .query(
                "SELECT COUNT(*) n FROM work_item_responses WHERE work_item_id=?",
                &[json!(id)],
            )?
            .first()
            .map_or(0, |r| i(r, "n"))
            + 1)
    }

    /// Independent review: the worker that answered pass 1 or 2 of this document may not review it.
    fn did_earlier_pass(&self, doc_id: &str, worker_id: &str) -> Result<bool> {
        Ok(!self
            .store
            .query(
                "SELECT 1 FROM work_item_responses r JOIN work_items w ON w.work_item_id=r.work_item_id \
                 WHERE w.doc_id=? AND w.kind IN ('categorize_document','extract_chunk') AND r.accepted=1 \
                 AND r.worker_id=? LIMIT 1",
                &[json!(doc_id), json!(worker_id)],
            )?
            .is_empty())
    }

    /// Atomically give the item to `worker`; `None` when somebody else holds it (partial unique index).
    pub fn take_lease(&self, row: &Row, worker: &Value, ttl: i64) -> Result<Option<Row>> {
        let state = s(row, "state");
        if state != "pending" && state != "leased" {
            return Ok(None);
        }
        let wid = s(row, "work_item_id");
        let now = self.now();
        let n = self
            .store
            .query(
                "SELECT COUNT(*) n FROM leases WHERE work_item_id=?",
                &[json!(wid)],
            )?
            .first()
            .map_or(0, |r| i(r, "n"));
        let worker_id = worker["id"].as_str().unwrap_or_default();
        let h = stable_hex(
            "lse",
            &[
                Part::Str(&wid),
                Part::Str(worker_id),
                Part::Str(&iso(now)),
                Part::Int(i128::from(i(row, "attempts"))),
                Part::Int(i128::from(n)),
            ],
            24,
        )
        .unwrap_or_default();
        let lid = format!("lse_{}", &h[..16]);
        self.store.begin()?;
        let ins = self.store.execute(
            "INSERT INTO leases (lease_id, work_item_id, worker_id, worker_kind, acquired_at, expires_at, heartbeat_at, extensions) \
             VALUES (?,?,?,?,?,?,NULL,0)",
            &[
                json!(lid), json!(wid), json!(worker_id), worker["kind"].clone(), json!(iso(now)), json!(iso(now + ttl)),
            ],
        );
        match ins {
            Ok(_) => {}
            Err(e) => {
                let _ = self.store.rollback();
                if self.active_lease(&wid)?.is_some() {
                    return Ok(None);
                }
                return Err(e);
            }
        }
        if let Err(e) = self.set_state(&wid, "leased", None) {
            let _ = self.store.rollback();
            return Err(e);
        }
        self.store.commit()?;
        self.lease_row(&lid)
    }

    // -- lease validation ----------------------------------------------------------------------
    /// `(item row, lease row)` of an ACTIVE lease of this item, else the spec error (state is not changed here).
    pub fn check_lease(
        &self,
        work_item_id: &str,
        lease_id: &str,
        worker_id: Option<&str>,
    ) -> Result<(Row, Row)> {
        self.reclaim()?;
        let item = self.need(work_item_id)?;
        let ls = self.lease_row(lease_id)?;
        let Some(ls) = ls.filter(|l| {
            s(l, "work_item_id") == work_item_id && worker_id.is_none_or(|w| s(l, "worker_id") == w)
        }) else {
            return Err(err(
                ErrorCode::LeaseMismatch,
                "this lease does not belong to the caller or to this work item",
                json!({"work_item_id": work_item_id, "lease_id": lease_id}),
            ));
        };
        if row_str(&ls, "released_at").is_some() {
            if s(&ls, "release_reason") == "expired" {
                return Err(err(
                    ErrorCode::LeaseExpired,
                    format!(
                        "the lease lapsed at {}; the item is back in the pool",
                        s(&ls, "expires_at")
                    ),
                    json!({"work_item_id": work_item_id, "lease_id": lease_id, "expired_at": s(&ls, "expires_at"), "state": s(&item, "state")}),
                ));
            }
            return Err(err(
                ErrorCode::WorkItemState,
                format!(
                    "the lease was released ({}); the item is {}",
                    s(&ls, "release_reason"),
                    s(&item, "state")
                ),
                json!({"work_item_id": work_item_id, "state": s(&item, "state")}),
            ));
        }
        if s(&item, "state") != "leased" {
            return Err(err(
                ErrorCode::WorkItemState,
                format!("the work item is {}", s(&item, "state")),
                json!({"work_item_id": work_item_id, "state": s(&item, "state")}),
            ));
        }
        Ok((item, ls))
    }

    // -- heartbeat / release / requeue ---------------------------------------------------------
    /// Extend a live lease (never shortens it).
    pub fn heartbeat(
        &self,
        work_item_id: &str,
        lease_id: &str,
        extend_seconds: Option<i64>,
    ) -> Result<Value> {
        let (_item, ls) = self.check_lease(work_item_id, lease_id, None)?;
        let now = self.now();
        let ext = TTL_MIN.max(
            TTL_MAX.min(
                extend_seconds
                    .filter(|x| *x != 0)
                    .unwrap_or(self.ws.policies.lease.default_seconds),
            ),
        );
        let new_exp = parse_iso(&s(&ls, "expires_at")).unwrap_or(0).max(now + ext);
        in_transaction(self.store, || {
            self.store.execute(
                "UPDATE leases SET expires_at=?, heartbeat_at=?, extensions=extensions+1 WHERE lease_id=?",
                &[json!(iso(new_exp)), json!(iso(now)), json!(lease_id)],
            )?;
            Ok(())
        })?;
        Ok(json!({"lease": Self::lease_json(self.lease_row(lease_id)?.as_ref())}))
    }

    /// Give an item back (`cannot_do | too_large | privacy_block | error | cancelled_by_user`).
    pub fn release(
        &self,
        work_item_id: &str,
        lease_id: &str,
        reason: &str,
        _note: Option<&str>,
    ) -> Result<Value> {
        if !RELEASE_REASONS.contains(&reason) {
            return Err(err(
                ErrorCode::InvalidRequest,
                format!("unknown release reason {}", tks_ontology::py_repr(reason)),
                json!({"path": "reason"}),
            ));
        }
        let (item, _ls) = self.check_lease(work_item_id, lease_id, None)?;
        let mut attempts = i(&item, "attempts");
        let state = if reason == "error" {
            // a failed attempt: back to the pool, counted
            attempts += 1;
            if attempts >= i(&item, "max_attempts") {
                "needs_attention"
            } else {
                "pending"
            }
        } else if reason == "cancelled_by_user" {
            "cancelled"
        } else {
            "needs_attention" // the worker cannot or may not do it: a human decides
        };
        in_transaction(self.store, || {
            self.release_lease(lease_id, reason)?;
            self.set_state(work_item_id, state, Some(attempts))
        })?;
        Ok(json!({"work_item_id": work_item_id, "state": state, "attempts": attempts}))
    }

    /// A human puts a `needs_attention` / `cancelled` item back into the pool with a fresh attempt count (POC extension).
    pub fn requeue(&self, work_item_id: &str) -> Result<Value> {
        self.reclaim()?;
        let item = self.need(work_item_id)?;
        let st = s(&item, "state");
        if st != "needs_attention" && st != "cancelled" {
            return Err(err(
                ErrorCode::WorkItemState,
                format!("the work item is {st}"),
                json!({"work_item_id": work_item_id, "state": st}),
            ));
        }
        in_transaction(self.store, || self.set_state(work_item_id, "pending", Some(0)))?;
        Ok(json!({"work_item_id": work_item_id, "state": "pending", "attempts": 0}))
    }

    /// D56: the work items of the steps a same-revision redo (`tks agent redo`) left open go back into the pool. A redo reopens a
    /// step in the passes files only; its work item stayed `submitted` (or became `needs_attention` when a drain without a transport
    /// released it), so `tasks.status` counted nothing pending and the daily never offered the document to its extractors. Every item of
    /// `doc_id`'s CURRENT revision (its `state_digest`) in state `submitted` or `needs_attention` whose step the passes state asks for
    /// again becomes `pending` with 0 attempts; an answered step, another revision's item and a pending or leased item are left alone.
    /// Returns the ids it put back, in id order.
    pub fn requeue_reopened(&self, doc_id: &str) -> Result<Vec<String>> {
        let sess = self.session(doc_id)?;
        let rows = self.store.query(
            "SELECT work_item_id, kind, state, inputs, state_digest FROM work_items WHERE doc_id=? \
             AND state IN ('submitted','needs_attention') ORDER BY work_item_id",
            &[json!(doc_id)],
        )?;
        let mut open: Vec<String> = Vec::new();
        for r in &rows {
            let kind = s(r, "kind");
            let inputs: Value = tks_core::json::parse_str(&s(r, "inputs")).unwrap_or(Value::Null);
            let stage = inputs["stage"].as_str().unwrap_or_default();
            if kind_of_stage(stage) != Some(kind.as_str()) {
                continue;
            }
            let step = inputs["step"].as_str().unwrap_or_default();
            let digest = sha256_hex(canon(&json!([kind, doc_id, step, sess.sha])).as_bytes());
            if digest != s(r, "state_digest") || Self::step_done(&sess, stage, inputs["chunk"].as_str()) {
                continue;
            }
            open.push(s(r, "work_item_id"));
        }
        in_transaction(self.store, || {
            for w in &open {
                if ["submitted", "needs_attention"].contains(&s(&self.need(w)?, "state").as_str()) {
                    self.set_state(w, "pending", Some(0))?;
                }
            }
            Ok(())
        })?;
        Ok(open)
    }

    // -- submit --------------------------------------------------------------------------------
    /// Submit the answer of a leased item. A rejected answer is IN-BAND (`accepted: false`, `issues`): the lease stays and
    /// attempts + 1; a stale or foreign lease is an error and changes nothing.
    #[allow(clippy::too_many_lines)] // the reference's `submit`
    pub fn submit(
        &self,
        work_item_id: &str,
        lease_id: &str,
        response: &Value,
        worker_id: Option<&str>,
        step_token: Option<&str>,
    ) -> Result<Value> {
        self.submit_as(work_item_id, lease_id, response, worker_id, step_token, None)
    }

    /// `submit(..., answered_by=)`: `answered_by` (the request's `actor.id`) names who wrote the answer; without it the lease holder
    /// did. It is recorded as the response row's `worker_id`; under `lease.independent_review` a `review_chunk` answer whose answerer
    /// wrote an accepted categorize / extract answer of the same document is refused with `REVIEWER_NOT_INDEPENDENT`.
    #[allow(clippy::too_many_lines)] // `Tasks.submit` of the reference step by step
    pub fn submit_as(
        &self,
        work_item_id: &str,
        lease_id: &str,
        response: &Value,
        worker_id: Option<&str>,
        step_token: Option<&str>,
        answered_by: Option<&str>,
    ) -> Result<Value> {
        // D08 (WP07): the lapsed-lease settlement, the lease check, the step check, the answer files and the rows are ONE unit under
        // the database write lock (`begin` is `BEGIN IMMEDIATE`, WP06), so a second process can neither take the lease over nor submit
        // the same step between this check and this write. A refusal before anything was written commits what the unit settled
        // (lapsed leases, the QF-6 recovery) and then answers its error; a failure after the files were written rolls the rows back
        // (the files are found again by this lease's retry, QF-6).
        self.store.begin()?;
        let mut wrote = false;
        match self.submit_unit(
            work_item_id,
            lease_id,
            response,
            worker_id,
            step_token,
            answered_by,
            &mut wrote,
        ) {
            Ok((mut out, follow)) => {
                self.store.commit()?;
                if let Some(sess) = follow
                    && let Some((step, scope, kind)) = self.candidates(&sess, None)?
                {
                    let row = self.ensure_item(&sess, &step, &scope, &kind)?;
                    out["next_work_item_ids"] = json!([s(&row, "work_item_id")]);
                }
                Ok(out)
            }
            Err(e) => {
                if wrote || self.store.commit().is_err() {
                    let _ = self.store.rollback();
                }
                Err(e)
            }
        }
    }

    /// The body of [`Self::submit_as`], inside its unit. `wrote` is set before the answer files are written. Returns the answer and,
    /// when an accepted answer opened a next step, the session to look it up in (after the unit).
    #[allow(clippy::too_many_arguments, clippy::too_many_lines)]
    fn submit_unit(
        &self,
        work_item_id: &str,
        lease_id: &str,
        response: &Value,
        worker_id: Option<&str>,
        step_token: Option<&str>,
        answered_by: Option<&str>,
        wrote: &mut bool,
    ) -> Result<(Value, Option<Session<'a>>)> {
        let (item, ls) = self.check_lease(work_item_id, lease_id, worker_id)?;
        crate::util::step_hook("submit:checked");
        let answerer = answered_by.map_or_else(|| s(&ls, "worker_id"), str::to_string);
        if s(&item, "kind") == "review_chunk"
            && self.ws.policies.lease.independent_review
            && self.did_earlier_pass(&s(&item, "doc_id"), &answerer)?
        {
            return Err(err(
                ErrorCode::ReviewerNotIndependent,
                format!(
                    "{} answered an extraction step of {}; its review must come from another answerer (policy lease.independent_review)",
                    tks_ontology::py_repr(&answerer),
                    s(&item, "doc_id")
                ),
                json!({"work_item_id": work_item_id, "doc_id": s(&item, "doc_id"), "answerer": answerer}),
            ));
        }
        if s(&item, "kind") == LINKS_KIND {
            return self.links_submit(&item, &ls, response).map(|v| (v, None));
        }
        let inputs: Value = tks_core::json::parse_str(&s(&item, "inputs")).unwrap_or(Value::Null);
        let sess = self.session(&s(&item, "doc_id"))?;
        let scope = inputs["scope"].as_str().unwrap_or("all").to_string();
        let (in_stage, in_chunk) = (
            inputs["stage"].as_str().unwrap_or_default().to_string(),
            inputs["chunk"].as_str().map(str::to_string),
        );
        let cur = sess.step(true, &scope)?;
        let done = Self::step_done(&sess, &in_stage, in_chunk.as_deref());
        if done || (cur.stage.as_str(), cur.chunk.as_deref()) != (in_stage.as_str(), in_chunk.as_deref()) {
            // the passes state moved on without this lease (a CLI submit, a redo): the item is stale
            if done {
                let recovered = self.recovered_answer(&sess, &item, &ls, &in_stage, in_chunk.as_deref())?;
                in_transaction(self.store, || {
                    if let Some((worker, answer)) = &recovered {
                        // QF-6 (RV-1): this lease's own answer reached the passes state before a crash, its response row did not commit
                        let seq = self.next_seq(work_item_id)?;
                        let rsp_hash =
                            stable_hex("rsp", &[Part::Str(work_item_id), Part::Int(i128::from(seq))], 24)
                                .unwrap_or_default();
                        let rsp = format!("rsp_{}", &rsp_hash[..16]);
                        self.store.execute(
                            "INSERT INTO work_item_responses (response_id, work_item_id, attempt, worker_id, accepted, response, issues, submitted_at) \
                             VALUES (?,?,?,?,?,?,?,?)",
                            &[
                                json!(rsp), json!(work_item_id), json!(seq), json!(worker), json!(1),
                                json!(dumps_answer(answer)), json!("[]"), json!(self.iso_now()),
                            ],
                        )?;
                        self.supersede_earlier(
                            &sess,
                            work_item_id,
                            &rsp,
                            &step_key(&in_stage, in_chunk.as_deref()),
                        )?;
                        self.release_lease(lease_id, "submitted")?;
                        return self.set_state(work_item_id, "submitted", Some(i(&item, "attempts") + 1));
                    }
                    self.release_lease(lease_id, "submitted")?;
                    self.set_state(work_item_id, "submitted", None)
                })?;
            }
            return Err(err(
                ErrorCode::WorkItemState,
                "the step of this item is no longer the document's current step",
                json!({"work_item_id": work_item_id, "current": cur.key()}),
            ));
        }
        let (mut obj, mut parse_error) = (response.clone(), None::<String>);
        if let Value::String(text) = response {
            match tks_validate::extract::parse_response(text) {
                Ok(v) => obj = v,
                Err(e) => {
                    obj = Value::Null;
                    parse_error = Some(e.message());
                }
            }
        }
        let worker = answerer;
        let (ok, errors, warnings, next_some) = if obj.is_null() {
            let msg = parse_error.map_or_else(
                || "bad type: the answer must be a JSON object, got null".to_string(),
                |e| format!("the answer is not valid JSON: {e}"),
            );
            (false, vec![msg], Vec::<String>::new(), false)
        } else {
            let problems = identity_problems(&sess, &cur, &obj, step_token)?;
            if !problems.is_empty() {
                // not for the current step: nothing is stored, no attempt is counted, the lease stays
                let code = if problems.iter().any(|(c, _)| *c == ErrorCode::StepMismatch) {
                    ErrorCode::StepMismatch
                } else {
                    ErrorCode::StepTokenMismatch
                };
                let msg: String = problems
                    .iter()
                    .filter(|(c, _)| *c == code)
                    .map(|(_, m)| m.as_str())
                    .collect::<Vec<_>>()
                    .join("; ")
                    .chars()
                    .take(500)
                    .collect();
                return Err(err(
                    code,
                    msg,
                    json!({"work_item_id": work_item_id, "step": cur.key(), "step_token": sess.step_token(Some(&cur))?}),
                ));
            }
            *wrote = true;
            let r = passes_submit(
                &sess,
                &obj,
                false,
                false,
                &scope,
                Some(&worker),
                step_token,
                &self.iso_now(),
                &self.ws.corpus_dir,
            )?;
            (r.ok, r.errors, r.warnings, r.next.is_some())
        };
        let attempt = i(&item, "attempts") + 1;
        let max_attempts = i(&item, "max_attempts");
        let seq = self.next_seq(work_item_id)?;
        let issues: Vec<Value> = if ok {
            Vec::new()
        } else {
            errors.iter().map(|e| issue(e)).collect()
        };
        let rsp_hash =
            stable_hex("rsp", &[Part::Str(work_item_id), Part::Int(i128::from(seq))], 24).unwrap_or_default();
        let rsp = format!("rsp_{}", &rsp_hash[..16]);
        self.store.execute(
            "INSERT INTO work_item_responses (response_id, work_item_id, attempt, worker_id, accepted, response, issues, submitted_at) \
             VALUES (?,?,?,?,?,?,?,?)",
            &[
                json!(rsp), json!(work_item_id), json!(seq), json!(worker), json!(i64::from(ok)),
                json!(dumps_answer(&obj)), json!(tks_core::pyval::py_json_dumps_sorted(&Value::Array(issues.clone()))), json!(self.iso_now()),
            ],
        )?;
        let warn_issues: Vec<Value> = warnings
            .iter()
            .map(|w| {
                let mut v = issue(w);
                if let Some(m) = v.as_object_mut() {
                    m.insert("severity".into(), json!("warning"));
                }
                v
            })
            .collect();
        let mut out = json!({
            "work_item_id": work_item_id, "accepted": ok, "state": null, "attempts_used": attempt,
            "attempts_left": (max_attempts - attempt).max(0), "issues": issues, "warnings": warn_issues, "effects": null,
            "next_work_item_ids": [],
        });
        if ok {
            self.supersede_earlier(
                &sess,
                work_item_id,
                &rsp,
                &step_key(&in_stage, in_chunk.as_deref()),
            )?;
            self.release_lease(lease_id, "submitted")?;
            self.set_state(work_item_id, "submitted", Some(attempt))?;
            out["state"] = json!("submitted");
            out["effects"] = effects_of(&sess, &in_stage, in_chunk.as_deref());
        } else {
            let dead = attempt >= max_attempts;
            if dead {
                self.release_lease(lease_id, "attempts_exhausted")?;
            }
            self.set_state(
                work_item_id,
                if dead { "needs_attention" } else { "leased" },
                Some(attempt),
            )?;
            out["state"] = json!(if dead { "needs_attention" } else { "leased" });
        }
        Ok((out, (ok && next_some).then_some(sess)))
    }

    /// D34: a newly accepted response of `work_item_id` supersedes every earlier accepted one. An item answered again was reopened (a
    /// same-revision redo reuses the item id): the earlier answer left the passes state then, but its row stayed accepted until now.
    /// Each earlier row keeps its body as history, with `accepted = 0` and an issue `superseded` that names the redo file the earlier
    /// answer was moved to (`stale.json` history of the step) and the new response. A reopened item with no new accepted answer yet
    /// keeps its earlier row accepted. Runs inside the unit that inserts `new_rsp`; returns how many rows it superseded.
    fn supersede_earlier(
        &self,
        sess: &Session<'_>,
        work_item_id: &str,
        new_rsp: &str,
        key: &str,
    ) -> Result<usize> {
        let earlier = self.store.query(
            "SELECT response_id, issues FROM work_item_responses WHERE work_item_id=? AND accepted=1 AND response_id<>? \
             ORDER BY attempt, response_id",
            &[json!(work_item_id), json!(new_rsp)],
        )?;
        if earlier.is_empty() {
            return Ok(0);
        }
        let (redo_file, redo_at) = last_redo_of(sess, key);
        let now = self.iso_now();
        let message = format!(
            "{key} reopened by a redo{}{}; superseded by {new_rsp}",
            redo_at.as_deref().map(|a| format!(" at {a}")).unwrap_or_default(),
            redo_file
                .as_deref()
                .map(|f| format!(" ({f})"))
                .unwrap_or_default(),
        );
        for r in &earlier {
            let mut issues: Vec<Value> = tks_core::json::parse_str(&s(r, "issues"))
                .ok()
                .and_then(|v: Value| v.as_array().cloned())
                .unwrap_or_default();
            issues.push(json!({
                "code": "superseded", "severity": "info", "message": message, "step": key, "redo_file": redo_file,
                "superseded_by": new_rsp, "superseded_at": now,
            }));
            self.store.execute(
                "UPDATE work_item_responses SET accepted=0, issues=? WHERE response_id=? AND accepted=1",
                &[
                    json!(tks_core::pyval::py_json_dumps_sorted(&Value::Array(issues))),
                    json!(s(r, "response_id")),
                ],
            )?;
        }
        Ok(earlier.len())
    }

    /// QF-6 (RV-1): the answer of a done step that THIS lease wrote before a crash and that has no accepted response row yet:
    /// `(worker, stored answer)`. The passes entry names its answerer (`by`; `labels.json` for pass 1), so a step another worker
    /// or the CLI answered is not claimed for this lease. D34: only an accepted row of THIS lease counts as "already recorded" (one
    /// submitted at or after the lease was taken and after the step's last redo); the accepted row of an answer a redo moved out of
    /// the passes state does not, so the recovered answer is recorded and supersedes it.
    fn recovered_answer(
        &self,
        sess: &Session<'_>,
        item: &Row,
        ls: &Row,
        stage: &str,
        chunk: Option<&str>,
    ) -> Result<Option<(String, Value)>> {
        let wid = s(item, "work_item_id");
        let (_, redo_at) = last_redo_of(sess, &step_key(stage, chunk));
        let since = |at: &str| -> bool {
            let sec = |x: &str| x.chars().take(19).collect::<String>(); // `...T09:00:00Z` and `...T09:00:00.000000Z` alike
            sec(at) >= sec(&s(ls, "acquired_at")) && redo_at.as_deref().is_none_or(|r| sec(at) >= sec(r))
        };
        let mine = self
            .store
            .query(
                "SELECT submitted_at FROM work_item_responses WHERE work_item_id=? AND accepted=1",
                &[json!(wid)],
            )?
            .iter()
            .any(|r| since(&s(r, "submitted_at")));
        if mine {
            return Ok(None);
        }
        let worker = s(ls, "worker_id");
        let Some(me) = crate::submit::clean_label(Some(&worker)) else {
            return Ok(None);
        };
        let (by, answer) = if stage == "pass1" {
            let by = crate::json::read_json(&sess.p(&["labels.json"]))
                .and_then(|l| l.get("pass1").and_then(Value::as_str).map(str::to_string));
            (by, sess.pass1())
        } else {
            let e = sess.load_resp(stage, chunk.unwrap_or_default());
            let by = e
                .as_ref()
                .and_then(|e| e.get("by").and_then(Value::as_str).map(str::to_string));
            (by, e.and_then(|e| e.get("response").cloned()))
        };
        Ok(match (by, answer) {
            (Some(b), Some(a)) if b == me => Some((worker, a)),
            _ => None,
        })
    }

    // -- the CLI under policy `leases: on` --------------------------------------------------------
    /// `passes next DOC`: take (or refresh) the lease of the current step for `worker_id` (long ttl). Refused (a message for the
    /// CLI to print) when another worker holds it or the step needs attention. Only called when policy `leases` is `on`.
    pub fn cli_acquire(&self, sess: &Session<'_>, step: &Step, scope: &str, worker_id: &str) -> Result<Row> {
        self.reclaim()?;
        let kind = kind_of_stage(&step.stage).ok_or_else(|| internal("cli_acquire: not a work step"))?;
        let mut row = self.ensure_item(sess, step, scope, kind)?;
        let wid = s(&row, "work_item_id");
        if s(&row, "state") == "needs_attention" {
            return Err(Error::new(
                ErrorCode::WorkItemState,
                format!(
                    "[passes] {}: step {} needs attention ({} of {} attempts used); a human requeues it",
                    sess.doc_id,
                    step.key(),
                    i(&row, "attempts"),
                    i(&row, "max_attempts")
                ),
            ));
        }
        if s(&row, "state") == "submitted" {
            // reopened (`passes redo`): back to the pool under the write lock while the step is still the document's to answer; its
            // earlier accepted response stays accepted until a new answer is accepted (D34)
            in_transaction(self.store, || {
                if s(&self.need(&wid)?, "state") == "submitted"
                    && !Self::step_done(&self.session(&sess.doc_id)?, &step.stage, step.chunk.as_deref())
                {
                    self.set_state(&wid, "pending", Some(0))?;
                }
                Ok(())
            })?;
            row = self.need(&wid)?;
        }
        let ls = self.active_lease(&wid)?;
        if let Some(l) = ls.as_ref().filter(|l| s(l, "worker_id") != worker_id) {
            return Err(Error::new(
                ErrorCode::WorkItemState,
                format!(
                    "[passes] {}: step {} is leased by {} until {}",
                    sess.doc_id,
                    step.key(),
                    tks_ontology::py_repr(&s(l, "worker_id")),
                    s(l, "expires_at")
                ),
            ));
        }
        let out = match ls {
            None => self.take_lease(&row, &json!({"id": worker_id, "kind": "script"}), CLI_TTL)?,
            Some(l) => {
                let lid = s(&l, "lease_id");
                in_transaction(self.store, || {
                    self.store.execute(
                        "UPDATE leases SET expires_at=?, heartbeat_at=?, extensions=extensions+1 WHERE lease_id=?",
                        &[json!(iso(self.now() + CLI_TTL)), json!(self.iso_now()), json!(lid)],
                    )?;
                    Ok(())
                })?;
                self.lease_row(&lid)?
            }
        };
        out.ok_or_else(|| internal("the lease could not be taken"))
    }

    /// `passes submit DOC f.json` under `leases: on`: the worker must hold the live lease of the current step. `(item row, lease
    /// row)`, or `None` when nothing is expected (the normal message follows), or the reason as an error (nothing is stored).
    pub fn cli_before_submit(
        &self,
        sess: &Session<'_>,
        scope: &str,
        worker_id: &str,
    ) -> Result<Option<(Row, Row)>> {
        self.reclaim()?;
        let step = sess.step(true, scope)?;
        let Some(kind) = kind_of_stage(&step.stage) else {
            return Ok(None);
        };
        let row = self.row(&Self::item_id(kind, &sess.doc_id, &step, sess))?;
        let ls = match &row {
            Some(r) => self.active_lease(&s(r, "work_item_id"))?,
            None => None,
        };
        match (row, ls) {
            (Some(r), Some(l)) if s(&l, "worker_id") == worker_id => Ok(Some((r, l))),
            (_, ls) => {
                let who = ls
                    .map(|l| {
                        format!(
                            " (it is leased by {})",
                            tks_ontology::py_repr(&s(&l, "worker_id"))
                        )
                    })
                    .unwrap_or_default();
                Err(Error::new(
                    ErrorCode::WorkItemState,
                    format!(
                        "[passes] {}: no live lease of worker {} on step {}{who}; run `next {}` first (policy leases: on)",
                        sess.doc_id,
                        tks_ontology::py_repr(worker_id),
                        step.key(),
                        sess.doc_id
                    ),
                ))
            }
        }
    }

    /// Record the outcome of a CLI submit in the work-item tables (accepted: lease released, item submitted; rejected: attempts + 1,
    /// `needs_attention` at the cap). `ok` / `errors` are the result of `passes.submit`; `obj` the answer. Returns the line the CLI
    /// prints to stderr when the step now needs attention.
    pub fn cli_after_submit(
        &self,
        held: &(Row, Row),
        ok: bool,
        errors: &[String],
        obj: &Value,
        worker_id: &str,
    ) -> Result<Option<String>> {
        let (item, ls) = held;
        let not_counted = |e: &String| {
            e.contains("nothing was stored")
                || e.contains("nothing is expected")
                || e.contains("nothing more is expected")
                || e.starts_with("not accepted:")
        };
        if !ok && errors.iter().all(not_counted) {
            return Ok(None); // a wrong-step file: never counted as an attempt (as `failed_submits`)
        }
        let id = s(item, "work_item_id");
        let attempt = i(item, "attempts") + 1;
        let max = i(item, "max_attempts");
        let seq = self.next_seq(&id)?;
        let issues: Vec<Value> = if ok {
            Vec::new()
        } else {
            errors.iter().map(|e| issue(e)).collect()
        };
        let h = stable_hex("rsp", &[Part::Str(&id), Part::Int(i128::from(seq))], 24).unwrap_or_default();
        let rsp = format!("rsp_{}", &h[..16]);
        let mut note = None;
        in_transaction(self.store, || {
            self.store.execute(
                "INSERT INTO work_item_responses (response_id, work_item_id, attempt, worker_id, accepted, response, issues, submitted_at) \
                 VALUES (?,?,?,?,?,?,?,?)",
                &[
                    json!(rsp), json!(id), json!(seq), json!(worker_id), json!(i64::from(ok)),
                    json!(dumps_answer(obj)), json!(tks_core::pyval::py_json_dumps_sorted(&Value::Array(issues))), json!(self.iso_now()),
                ],
            )?;
            if ok {
                let inputs: Value = tks_core::json::parse_str(&s(item, "inputs")).unwrap_or(Value::Null);
                let key = step_key(
                    inputs["stage"].as_str().unwrap_or_default(),
                    inputs["chunk"].as_str(),
                );
                let sess = self.session(&s(item, "doc_id"))?;
                self.supersede_earlier(&sess, &id, &rsp, &key)?;
                self.release_lease(&s(ls, "lease_id"), "submitted")?;
                self.set_state(&id, "submitted", Some(attempt))
            } else {
                let dead = attempt >= max;
                if dead {
                    self.release_lease(&s(ls, "lease_id"), "attempts_exhausted")?;
                    let step = tks_core::json::parse_str(&s(item, "inputs"))
                        .ok()
                        .and_then(|v| v["step"].as_str().map(str::to_string))
                        .unwrap_or_default();
                    note = Some(format!(
                        "[passes] step {step} used {attempt} of {max} attempts: it now needs attention"
                    ));
                }
                self.set_state(
                    &id,
                    if dead { "needs_attention" } else { "leased" },
                    Some(attempt),
                )
            }
        })?;
        Ok(note)
    }

    // -- read -----------------------------------------------------------------------------------
    /// One work item (a read; lapsed leases are reclaimed first).
    pub fn get(&self, work_item_id: &str, include_prompt: bool) -> Result<Value> {
        self.reclaim()?;
        let row = self.need(work_item_id)?;
        let mut prompt: Option<String> = None;
        let state = s(&row, "state");
        // the document may have left the manifest: no token, no prompt
        let sess = self.session(&s(&row, "doc_id")).ok();
        if include_prompt
            && (state == "pending" || state == "leased")
            && s(&row, "kind") == LINKS_KIND
            && sess.is_some()
        {
            prompt = Some(self.links_prompt_of(&row, None)?);
        } else if include_prompt
            && (state == "pending" || state == "leased")
            && let Some(sess) = &sess
        {
            let inputs: Value = tks_core::json::parse_str(&s(&row, "inputs")).unwrap_or(Value::Null);
            let scope = inputs["scope"].as_str().unwrap_or("all");
            let cur = sess.step(true, scope)?;
            if cur.stage == inputs["stage"].as_str().unwrap_or_default()
                && cur.chunk.as_deref() == inputs["chunk"].as_str()
            {
                prompt = prompt_for(sess, &cur, scope)?;
            }
        }
        let lease = self.active_lease(work_item_id)?;
        Ok(json!({"work_item": self.item_json(&row, prompt.as_deref(), lease.as_ref(), sess.as_ref())}))
    }

    /// Per-document progress and the items that need attention.
    pub fn status(&self, doc_id: Option<&str>) -> Result<Value> {
        self.status_with(doc_id, None)
    }

    /// `tasks.status` of one document, of `doc_ids` (in their order), or of every document of the manifest. A document whose state did
    /// not change since it was last looked at costs a few stat calls (the per-document cache, `crate::docstate`).
    pub fn status_with(&self, doc_id: Option<&str>, doc_ids: Option<&[String]>) -> Result<Value> {
        self.reclaim()?;
        let st = crate::docstate::DocStates::new(self)?;
        let list: Vec<String> = match (doc_id.filter(|d| !d.is_empty()), doc_ids) {
            (Some(d), _) => vec![d.to_string()],
            (None, Some(l)) => l.to_vec(),
            (None, None) => st
                .manifest
                .keys()
                .cloned()
                .collect::<std::collections::BTreeSet<_>>()
                .into_iter()
                .collect(),
        };
        let few = list.len() <= 64;
        let (rows, arows) = if few {
            let marks = if list.is_empty() {
                "NULL".to_string()
            } else {
                vec!["?"; list.len()].join(",")
            };
            let params: Vec<Value> = list.iter().map(|d| json!(d)).collect();
            (
                self.store.query(
                    &format!("SELECT doc_id, state, COUNT(*) n FROM work_items WHERE doc_id IN ({marks}) GROUP BY doc_id, state"),
                    &params,
                )?,
                self.store.query(
                    &format!(
                        "SELECT doc_id, work_item_id, kind, attempts, max_attempts FROM work_items WHERE state='needs_attention' AND doc_id IN ({marks}) ORDER BY doc_id, work_item_id"
                    ),
                    &params,
                )?,
            )
        } else {
            (
                self.store.query("SELECT doc_id, state, COUNT(*) n FROM work_items GROUP BY doc_id, state", &[])?,
                self.store.query(
                    "SELECT doc_id, work_item_id, kind, attempts, max_attempts FROM work_items WHERE state='needs_attention' ORDER BY doc_id, work_item_id",
                    &[],
                )?,
            )
        };
        let mut counts: std::collections::HashMap<String, std::collections::HashMap<String, i64>> =
            std::collections::HashMap::new();
        for r in &rows {
            counts
                .entry(s(r, "doc_id"))
                .or_default()
                .insert(s(r, "state"), i(r, "n"));
        }
        let mut att: std::collections::HashMap<String, Vec<&Row>> = std::collections::HashMap::new();
        for r in &arows {
            att.entry(s(r, "doc_id")).or_default().push(r);
        }
        st.expect(&list);
        let (mut docs, mut attention) = (Vec::new(), Vec::new());
        for d in list {
            let (rec, _) = st.get(&d, false)?;
            let f = &rec["status"];
            let c = |k: &str| counts.get(&d).and_then(|m| m.get(k)).copied().unwrap_or(0);
            let mut item = json!({
                "doc_id": d, "stage": f["stage"], "chunks_total": f["chunks_total"], "extract_done": f["extract_done"],
                "review_done": f["review_done"], "relations_total": f["relations_total"], "relations_done": f["relations_done"],
                "pending": c("pending"), "leased": c("leased"), "needs_attention": c("needs_attention"),
            });
            // additive keys of a document with revision >= 2: `revision` and, when its state was seeded from the previous one, `reuse`
            if let (Some(m), Some(rev)) = (item.as_object_mut(), f["rev"].as_object()) {
                for (k, v) in rev {
                    m.insert(k.clone(), v.clone());
                }
            }
            docs.push(item);
            for r in att.get(&d).into_iter().flatten() {
                attention.push(json!({
                    "work_item_id": s(r, "work_item_id"), "kind": s(r, "kind"),
                    "reason": format!("{} of {} attempts used or released by the worker", i(r, "attempts"), i(r, "max_attempts")),
                }));
            }
        }
        st.save();
        Ok(json!({"documents": docs, "attention": attention}))
    }
}

/// Is `v` a usable list of strings argument (`kinds`, `doc_ids`)?
#[must_use]
pub fn str_list(v: Option<&Value>) -> Option<Vec<String>> {
    match v {
        Some(Value::Array(a)) => Some(a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect()),
        _ => None,
    }
}
