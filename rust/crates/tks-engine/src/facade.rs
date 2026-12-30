//! A small SDK-like facade over the engine: the functions the executable scenarios (`conformance/scenarios/poc-*`) need, with the
//! result shapes of the reference's `tks.api.TKS` where a scenario looks at them. It is NOT the SDK of `docs/archive/RUST_PLAN.md` M7 (no work items,
//! no review queue, no auto-promotion): see `docs/archive/RUST_HISTORY.md (rustG)` for what is missing.
//!
//! Every mutating method takes an optional idempotency key and runs through [`tks_workspace::idempotency::run`] like the
//! reference's `_keyed`.

use crate::ask::{AskArgs, answer_with_unconfirmed};
use crate::extract::{doc_text, load_manifest, refresh_suggestions, store_fact};
use crate::read::{self, Retriever};
use crate::registry::StoreRegistry;
use crate::retrieve::{self, QueryArgs};
use crate::seed::seed_if_changed;
use serde_json::{Map, Value, json};
use std::collections::BTreeSet;
use tks_core::ids::{Part, stable_id};
use tks_core::pyval::{py_repr, truthy};
use tks_core::{Error, ErrorCode};
use tks_ontology::fold::{CONTESTED, Fact as FoldFact};
use tks_ontology::{Cardinality, ENTITY_TYPES, predicate};
use tks_store::{OpenMode, Row, SqliteStore, Store, row_str};
use tks_textnorm::normalize_newlines;
use tks_validate::Rejection;
use tks_validate::extract::{parse_response, validate_fact};
use tks_workspace::idempotency::{self, Receipt};
use tks_workspace::{Workspace, idempotency::prune};

/// A facade failure: the scenario `kind` (`validation_error`, `invalid_value`, `missing_key`, `read_only`, or a stable spec code)
/// plus the underlying error.
#[derive(Debug, Clone)]
pub struct FacadeError {
    pub kind: String,
    pub message: String,
}

impl FacadeError {
    /// A facade failure of the scenario `kind` (also built by the `tks-l1` dispatcher).
    pub fn new(kind: &str, message: impl Into<String>) -> Self {
        Self {
            kind: kind.into(),
            message: message.into(),
        }
    }
}

impl From<Error> for FacadeError {
    fn from(e: Error) -> Self {
        let kind = match e.code {
            ErrorCode::ReadOnly => "read_only".to_string(),
            c => c.as_str().to_string(),
        };
        Self {
            kind,
            message: e.message,
        }
    }
}

type Res<T> = std::result::Result<T, FacadeError>;

/// The facade over one workspace.
#[derive(Debug)]
pub struct Tks {
    pub ws: Workspace,
    pub store: SqliteStore,
    pub readonly: bool,
    pub last_receipt: Option<Receipt>,
}

fn s_of(v: &Value, k: &str) -> String {
    v.get(k).and_then(Value::as_str).unwrap_or_default().to_string()
}

fn text_of(r: &Row, k: &str) -> String {
    row_str(r, k).unwrap_or_default().to_string()
}

fn to_fact(r: &Row) -> FoldFact {
    let quals: Vec<String> = row_str(r, "qualifiers_json")
        .and_then(|t| serde_json::from_str::<Vec<String>>(t).ok())
        .unwrap_or_default();
    FoldFact {
        fact_id: text_of(r, "fact_id"),
        subject: text_of(r, "subject"),
        predicate: text_of(r, "predicate"),
        qualifiers: quals,
        object: text_of(r, "object"),
        valid_from: text_of(r, "valid_from"),
        assertion_mode: text_of(r, "assertion_mode"),
        source_fidelity: text_of(r, "source_fidelity"),
        supersedes: row_str(r, "supersedes").map(str::to_string),
        slot_key: text_of(r, "slot_key"),
        dismissed: r.get("dismissed").and_then(Value::as_bool).unwrap_or(false),
        observed_at: text_of(r, "observed_at"),
    }
}

fn fault_err(f: &tks_core::Fault) -> FacadeError {
    FacadeError::new(f.kind.as_str(), f.message.clone())
}

impl Tks {
    /// Open the workspace database; a writable open replays the registry (seed).
    pub fn open(ws: Workspace, readonly: bool) -> Res<Self> {
        let store = if readonly {
            let s = SqliteStore::open(&ws.db_path, OpenMode::ReadOnly, &ws.now_iso())?;
            s.set_clock(ws.store_clock());
            s.set_actor(ws.actor.clone());
            s
        } else {
            std::fs::create_dir_all(&ws.out_dir).map_err(|e| FacadeError::new("other", e.to_string()))?;
            let s = SqliteStore::open(&ws.db_path, OpenMode::ReadWrite, &ws.now_iso())?;
            s.set_clock(ws.store_clock());
            s.set_actor(ws.actor.clone());
            // the per-table change counters of the read caches (an unnumbered, idempotent step; failure only costs cache hits), before
            // the seed: the seed is skipped when they show no write since the last one (LV-1)
            let _ = crate::read::ensure_table_versions(&s);
            seed_if_changed(&s, &ws.corpus_dir)?;
            s
        };
        crate::read::register_workspace(&ws.db_path, &ws.corpus_dir, &ws.corpus_out());
        Ok(Self {
            ws,
            store,
            readonly,
            last_receipt: None,
        })
    }

    /// `rebuild_db`: delete the database and replay the registry log into a new one.
    pub fn rebuild_db(self) -> Res<Self> {
        let ws = self.ws.clone();
        drop(self);
        for suffix in ["", "-wal", "-shm"] {
            let p = std::path::PathBuf::from(format!("{}{suffix}", ws.db_path.display()));
            if p.exists() {
                std::fs::remove_file(&p).map_err(|e| FacadeError::new("other", e.to_string()))?;
            }
        }
        Self::open(ws, false)
    }

    fn keyed(
        &mut self,
        operation: &str,
        key: Option<&str>,
        request: &Value,
        f: impl FnOnce(&Self) -> Res<Value>,
    ) -> Res<Value> {
        if key.is_some() && self.readonly {
            return Err(FacadeError::new(
                "READ_ONLY",
                format!("the workspace is open read-only; {operation} is a write"),
            ));
        }
        // D24 (API-I6): the receipt is this call's or none
        self.last_receipt = None;
        let mut inner: Option<FacadeError> = None;
        let this: &Self = self;
        let r = idempotency::run(&this.store, &this.ws, operation, key, request, || match f(this) {
            Ok(v) => Ok(v),
            Err(e) => {
                let code = ErrorCode::Internal;
                inner = Some(e);
                Err(Error::new(code, "inner failure"))
            }
        });
        match r {
            Ok((v, rc)) => {
                self.last_receipt = rc;
                Ok(v)
            }
            Err(e) => Err(inner.unwrap_or_else(|| e.into())),
        }
    }

    /// One idempotent unit of work for a caller outside this crate (the `tks-l1` dispatcher): [`Tks::keyed`], or with `atomic` the
    /// effect and the stored key as ONE transaction ([`Tks::keyed_atomic`]). `last_receipt` is set on success.
    pub fn keyed_op(
        &mut self,
        operation: &str,
        key: Option<&str>,
        request: &Value,
        atomic: bool,
        f: impl FnOnce(&Self) -> Res<Value>,
    ) -> Res<Value> {
        if atomic {
            self.keyed_atomic(operation, key, request, f)
        } else {
            self.keyed(operation, key, request, f)
        }
    }

    /// As [`Tks::keyed`], and the effect, the registry-log lines and the stored key are ONE unit of work: an error restores the
    /// store and the log (D90, rule c).
    fn keyed_atomic(
        &mut self,
        operation: &str,
        key: Option<&str>,
        request: &Value,
        f: impl FnOnce(&Self) -> Res<Value>,
    ) -> Res<Value> {
        self.store.begin()?;
        let r = self.keyed(operation, key, request, f);
        if r.is_ok() {
            self.store.commit()?;
        } else {
            let _ = self.store.rollback();
        }
        r
    }

    // ------------------------------------------------------------------------------------------ documents and responses
    /// Queue a document for extraction; the prompt is the reference's `build_prompt` ([`crate::prompt`]).
    pub fn ingest_doc(
        &mut self,
        text: &str,
        source: &str,
        date: &str,
        doc_id: Option<&str>,
        doc_type: &str,
        key: Option<&str>,
    ) -> Res<Value> {
        self.ingest_doc_stored(text, text, source, date, doc_id, doc_type, key)
    }

    /// [`Tks::ingest_doc`] that stores `stored` (the caller's redacted text) while the idempotency key is checked against the
    /// request as sent (`text`). Keyed under its own operation name `poc.ingest_doc` (D24, API-I1).
    #[allow(clippy::too_many_arguments)] // the operation's fields
    pub fn ingest_doc_stored(
        &mut self,
        text: &str,
        stored: &str,
        source: &str,
        date: &str,
        doc_id: Option<&str>,
        doc_type: &str,
        key: Option<&str>,
    ) -> Res<Value> {
        let req =
            json!({"text": text, "source": source, "date": date, "doc_id": doc_id, "doc_type": doc_type});
        // D05: the manifest's read-modify-write (a new document) under the database write lock, in one unit with the stored key
        self.keyed_atomic("poc.ingest_doc", key, &req, |me| {
            me.ingest_doc_inner(stored, source, date, doc_id, doc_type)
        })
    }

    fn ingest_doc_inner(
        &self,
        text: &str,
        source: &str,
        date: &str,
        doc_id: Option<&str>,
        doc_type: &str,
    ) -> Res<Value> {
        let text = normalize_newlines(text);
        let doc_id = match doc_id {
            Some(d) => d.to_string(),
            None => stable_id(&format!("doc-{date}"), &[Part::Str(source)], 24).map_err(|f| fault_err(&f))?,
        };
        let fname = format!("{date}-{doc_id}.md");
        let store: &dyn Store = &self.store;
        crate::revisions::backfill(store, &self.ws)?;
        let prior = crate::revisions::doc_row(store, &doc_id)?;
        let prior_rev = match &prior {
            Some(p) => crate::revisions::revision_row(
                store,
                &doc_id,
                tks_store::row_i64(p, "current_revision").unwrap_or(1),
            )?,
            None => None,
        };
        let prior = prior.filter(|_| prior_rev.is_some());
        let render = |meta: &Value| -> Res<String> {
            Ok(crate::prompt::build_prompt(
                &text,
                meta,
                store,
                &self.ws.corpus_dir,
            )?)
        };
        if let (Some(prior), Some(prior_rev)) = (&prior, &prior_rev) {
            if row_str(prior_rev, "text_sha256") != Some(crate::revisions::text_sha256(&text).as_str()) {
                // a known document with changed text is its next revision (docs/DOCUMENT_REVISIONS.md): the old text is kept, nothing is overwritten
                let cfg = tks_chunker::ChunkConfig::default();
                let r = crate::revisions::put_document(
                    store,
                    &self.ws,
                    &crate::revisions::PutArgs {
                        external_key: row_str(prior, "external_key").unwrap_or_default(),
                        text: &text,
                        date,
                        fidelity: doc_type,
                        doc_id: Some(&doc_id),
                        revision: None,
                        file_name: None,
                        cfg: &cfg,
                        extra_meta: None,
                    },
                )?;
                return Ok(
                    json!({"doc_id": doc_id, "prompt": render(&r.meta)?, "meta": r.meta, "pending": self.pending()?,
                                  "revision": r.revision, "revision_diff": r.diff}),
                );
            }
            // the same text again: nothing to write (a revised document keeps its manifest entry)
            let meta = crate::revisions::read_manifest(&self.ws)
                .get(&doc_id)
                .cloned()
                .unwrap_or_else(|| json!({}));
            return Ok(
                json!({"doc_id": doc_id, "prompt": render(&meta)?, "meta": meta, "pending": self.pending()?}),
            );
        }
        let docs = self.ws.corpus_dir.join("docs");
        std::fs::create_dir_all(&docs).map_err(|e| FacadeError::new("other", e.to_string()))?;
        std::fs::write(docs.join(&fname), text.as_bytes())
            .map_err(|e| FacadeError::new("other", e.to_string()))?;
        let mut manifest: Map<String, Value> = if self.ws.manifest_path().exists() {
            serde_json::from_str(
                &std::fs::read_to_string(self.ws.manifest_path())
                    .map_err(|e| FacadeError::new("other", e.to_string()))?,
            )
            .map_err(|e| FacadeError::new("invalid_value", e.to_string()))?
        } else {
            Map::new()
        };
        let meta = json!({"file": fname, "type": doc_type, "date": date});
        manifest.insert(doc_id.clone(), meta.clone());
        std::fs::write(
            self.ws.manifest_path(),
            tks_core::pyjson::dumps_indent(&Value::Object(manifest), 2),
        )
        .map_err(|e| FacadeError::new("other", e.to_string()))?;
        let prompt = render(&meta)?;
        Ok(json!({"doc_id": doc_id, "prompt": prompt, "meta": meta, "pending": self.pending()?}))
    }

    /// Validate and ingest one document's model answer (the single-answer entry point: the first invalid fact raises).
    pub fn apply_response(&mut self, doc_id: &str, response: &Value, key: Option<&str>) -> Res<Value> {
        let req = json!({"doc_id": doc_id, "response": response});
        self.keyed("poc.apply_response", key, &req, |me| {
            me.apply_response_inner(doc_id, response)
        })
    }

    fn apply_response_inner(&self, doc_id: &str, response: &Value) -> Res<Value> {
        let manifest = load_manifest(&self.ws)?;
        let meta = manifest
            .get(doc_id)
            .ok_or_else(|| FacadeError::new("missing_key", doc_id))?
            .clone();
        let text = doc_text(&self.ws, &meta)?;
        let obj = match response {
            Value::String(s) => {
                parse_response(s).map_err(|e| FacadeError::new("validation_error", e.message()))?
            }
            other => other.clone(),
        };
        if !obj.is_object() {
            return Err(FacadeError::new(
                "validation_error",
                "bad type: the answer must be an object",
            ));
        }
        let cands: Vec<Value> = match obj.get("facts") {
            None | Some(Value::Null) => Vec::new(),
            Some(Value::Array(a)) => a.clone(),
            Some(_) => {
                return Err(FacadeError::new(
                    "validation_error",
                    "bad type: facts must be a list",
                ));
            }
        };
        let noise: BTreeSet<String> = self.store.ignore_surfaces_list()?.into_iter().collect();
        let mentions: Vec<String> = match obj.get("unresolved_mentions") {
            None | Some(Value::Null) => Vec::new(),
            Some(Value::Array(a)) => a
                .iter()
                .filter_map(Value::as_str)
                .filter(|m| !tks_textnorm::lone::has_lone(m) && !noise.contains(*m))
                .map(str::to_string)
                .collect(),
            Some(_) => {
                return Err(FacadeError::new(
                    "validation_error",
                    "bad type: unresolved_mentions must be a list",
                ));
            }
        };
        let date = s_of(&meta, "date");
        if !mentions.is_empty() {
            self.store
                .add_unresolved(doc_id, &mentions, &format!("{date}T00:00:00Z"))?;
            for m in &mentions {
                self.store
                    .open_clarification(m, doc_id, "open", None, None, None)?;
            }
        }
        let (mut ingested, mut staged) = (0, 0);
        for cand in &cands {
            let reg = StoreRegistry::new(&self.store);
            let res = validate_fact(cand, &text, &meta, &reg);
            reg.check()?;
            let fact = match res {
                Ok(f) => f,
                Err(Rejection::Rejected(m) | Rejection::BadType(m)) => {
                    return Err(FacadeError::new("validation_error", m));
                }
                Err(Rejection::Fault(f)) => return Err(fault_err(&f)),
            };
            let mut fv = fact.to_value();
            store_fact(&self.store, &mut fv, doc_id)?;
            if fv.get("inserted").and_then(Value::as_bool) == Some(true) {
                if fv.get("staged").is_some_and(truthy) {
                    staged += 1;
                } else {
                    ingested += 1;
                }
            }
        }
        refresh_suggestions(&self.store)?;
        Ok(json!({"doc_id": doc_id, "ingested": ingested, "staged": staged, "pending": self.pending()?}))
    }

    // ------------------------------------------------------------------------------------------ the inbox
    /// Everything that needs the user: unknown surfaces, fuzzy confirmations, contested slots.
    pub fn pending(&self) -> Res<Vec<Value>> {
        let mut items = Vec::new();
        for c in self.store.pending_clarifications()? {
            let surface = text_of(&c, "surface");
            let fuzzy = c.get("confidence").is_some_and(|v| !v.is_null());
            if !fuzzy && tks_candidates::is_generic(&surface) {
                continue;
            }
            if fuzzy {
                let conf = c.get("confidence").and_then(Value::as_f64).unwrap_or(0.0);
                items.push(json!({"type": "confirm_fuzzy", "id": surface,
                    "question": format!("Is {} really {}? (matched at {:.0}%, doc {})", py_repr(&json!(surface)),
                                        c.get("entity_id").map_or_else(|| "None".to_string(), py_repr), conf * 100.0, text_of(&c, "first_doc")),
                    "options": ["alias:<entity_id>", "noise"]}));
            } else {
                let mut item = json!({"type": "unknown_entity", "id": surface,
                    "question": format!("What is {}? (first seen in {})", py_repr(&json!(surface)), text_of(&c, "first_doc")),
                    "options": ["alias:<entity_id>", "new:<Type>:<entity_id>", "noise"]});
                if let Some(sg) = row_str(&c, "suggested_entity_id").filter(|s| !s.is_empty()) {
                    let score = c.get("suggestion_score").and_then(Value::as_f64).unwrap_or(0.0);
                    let reasons: Value = row_str(&c, "suggestion_reasons")
                        .and_then(|t| tks_core::json::parse_str(t).ok())
                        .unwrap_or_else(|| json!([]));
                    item["suggestion"] = json!({"entity_id": sg, "score": score, "band": c.get("suggestion_band"), "reasons": reasons,
                                                "doc_count": c.get("doc_count")});
                    let q = format!(
                        " Possibly {} ({}, {}).",
                        py_repr(&json!(sg)),
                        text_of(&c, "suggestion_band"),
                        tks_core::numeric::fmt(score, 2).unwrap_or_default()
                    );
                    item["question"] = json!(format!("{}{q}", s_of(&item, "question")));
                }
                items.push(item);
            }
        }
        for slot in self.contested()? {
            let sides = slot["sides"].as_array().cloned().unwrap_or_default();
            let text = sides
                .iter()
                .map(|s| format!("{} ({})", s_of(s, "object"), s_of(s, "source")))
                .collect::<Vec<_>>()
                .join(", ");
            items.push(json!({"type": "adjudicate", "id": slot["slot_key"],
                "question": format!("Conflicting truth for {}: {text}. Which side is right? (correct the other via claim_key)", s_of(&slot, "slot_key")),
                "sides": sides, "options": ["correct:<claim_key>", "keep-both"]}));
        }
        Ok(items)
    }

    /// Slots whose fold is CONTESTED (single-cardinality predicates).
    pub fn contested(&self) -> Res<Vec<Value>> {
        let mut out = Vec::new();
        let edges = edges_of(&self.store)?;
        for r in self
            .store
            .query("SELECT DISTINCT slot_key FROM facts ORDER BY slot_key", &[])?
        {
            let sk = text_of(&r, "slot_key");
            let parts: Vec<&str> = sk.split('|').collect();
            let (subject, pred) = (
                parts.first().copied().unwrap_or_default(),
                parts.get(1).copied().unwrap_or_default(),
            );
            let quals: Vec<(String, String)> = parts
                .get(2)
                .copied()
                .unwrap_or_default()
                .split(',')
                .filter(|q| !q.is_empty())
                .filter_map(|q| q.split_once('=').map(|(a, b)| (a.to_string(), b.to_string())))
                .collect();
            let rows = self.store.load_slot_facts(subject, pred, &quals)?;
            if predicate(pred).is_some_and(|p| p.cardinality == Cardinality::Multi) {
                continue;
            }
            let facts: Vec<FoldFact> = rows.iter().map(to_fact).collect();
            let res = tks_ontology::fold::resolve_slot(&facts, &edges).map_err(|f| fault_err(&f))?;
            if res.status == CONTESTED {
                let sides: Vec<Value> = res
                    .sides
                    .iter()
                    .map(|s| {
                        let row = rows.iter().find(|x| row_str(x, "fact_id") == Some(&s.fact_id));
                        json!({"object": s.object, "valid_from": s.valid_from,
                               "source": row.and_then(|x| x.get("source_doc").cloned()), "claim_key": row.and_then(|x| x.get("claim_key").cloned())})
                    })
                    .collect();
                out.push(json!({"slot_key": sk, "predicate": pred, "sides": sides}));
            }
        }
        Ok(out)
    }

    pub fn stats(&self) -> Res<Value> {
        Ok(
            json!({"facts": self.store.all_facts()?.len(), "staged": self.store.staged_facts(Some("open"))?.len(),
                  "entities": self.store.entities_all()?.len(), "pending": self.pending()?.len(), "contested": self.contested()?.len()}),
        )
    }

    // ------------------------------------------------------------------------------------------ corrections and answers
    pub fn correct(&mut self, claim_key: &str, reason: &str, key: Option<&str>) -> Res<Value> {
        let req = json!({"claim_key": claim_key, "reason": reason});
        self.keyed_atomic("facts.dismiss", key, &req, |me| {
            // QF-2: a claim key no fact or staged fact states, and that is not already dismissed, is NOT_FOUND (the reference
            // recorded the dismissal anyway)
            let known = me.store.is_read_only() // a read-only workspace answers READ_ONLY at the write, as before
                || me.store.claim_seen(claim_key)?
                || !me
                    .store
                    .query("SELECT 1 FROM staged_facts WHERE claim_key=? LIMIT 1", &[json!(claim_key)])?
                    .is_empty()
                || me.store.dismissed_claims()?.contains(claim_key);
            if !known {
                return Err(FacadeError::new("NOT_FOUND", format!("no fact states the claim key {claim_key:?}")));
            }
            let now = me.ws.now_iso();
            // one dismissal event per claim; a counted id after a restore (registry_events.junk_event_id, RE-4)
            let eid = tks_registry::undo::junk_event_id(&me.ws.registry_log(), claim_key)?;
            if me.store.add_junk_event(&eid, claim_key, reason, &now)? {
                me.ws.append_registry_in(&[json!({"status": "junk", "event_id": eid, "claim_key": claim_key, "reason": reason, "created_at": now})], None, Some(&me.store))?;
            }
            Ok(json!({"dismissed": claim_key}))
        })
    }

    pub fn resolve_clarification(&mut self, surface: &str, action: &str, key: Option<&str>) -> Res<Value> {
        let req = json!({"surface": surface, "action": action});
        self.keyed_atomic("poc.resolve_clarification", key, &req, |me| {
            let (status, entity, kind) = parse_action(action)?;
            me.store.resolve_clarification(surface, status, entity.as_deref(), kind.as_deref(), &me.ws.now_iso())?;
            let c = me.store.resolved_clarification(surface)?.unwrap_or_default();
            me.ws.append_registry_in(&[json!({"surface": surface, "status": c.get("status"), "entity_id": c.get("entity_id"), "kind": c.get("kind")})], None, Some(&me.store))?;
            let docs: BTreeSet<String> = me.store.docs_mentioning(surface)?.into_iter().collect();
            Ok(json!({"resolved": surface, "requeue": docs}))
        })
    }

    pub fn retype_entity(&mut self, entity_id: &str, new_type: &str, key: Option<&str>) -> Res<Value> {
        let req = json!({"entity_id": entity_id, "new_type": new_type});
        self.keyed_atomic("entities.retype", key, &req, |me| {
            let want = new_type.trim().to_lowercase();
            let Some(matched) = ENTITY_TYPES.iter().find(|t| t.to_lowercase() == want) else {
                return Err(FacadeError::new("invalid_value", format!("unknown type {new_type:?}")));
            };
            let old = me.store.retype_entity(entity_id, matched, None).map_err(|e| {
                if e.code == ErrorCode::NotFound { FacadeError::new("missing_key", e.message) } else { e.into() }
            })?;
            if old != *matched {
                me.ws.append_registry_in(&[json!({"surface": entity_id, "status": "retype", "entity_id": entity_id, "kind": matched})], None, Some(&me.store))?;
            }
            Ok(json!({"entity_id": entity_id, "old": old, "new": matched}))
        })
    }

    pub fn harvest(&self) -> Res<Value> {
        Ok(json!(
            self.store
                .harvest_unresolved()?
                .into_iter()
                .map(|(s, n, d)| json!({"surface": s, "n": n, "docs": d}))
                .collect::<Vec<_>>()
        ))
    }

    pub fn prune_idempotency(&self, days: Option<i64>) -> Res<usize> {
        Ok(prune(&self.store, &self.ws, days)?)
    }

    // ------------------------------------------------------------------------------------------ query
    /// `TKS.ask` with the defaults of the scenario executor: fold the slot over the CONFIRMED facts; unless `include_unconfirmed`
    /// is false, list the staged facts of the slot under `unconfirmed`. See [`Tks::ask_with`] for every argument.
    pub fn ask(
        &self,
        subject: &str,
        pred: &str,
        as_of: Option<&str>,
        via_object: bool,
        include_unconfirmed: bool,
    ) -> Res<Value> {
        let mut a = AskArgs::new(subject, pred);
        a.as_of = as_of.map(str::to_string);
        a.via_object = via_object;
        a.include_unconfirmed = include_unconfirmed;
        self.ask_with(&a)
    }

    /// `TKS.ask`: the whole read entry point (`tks.ask.answer_with_unconfirmed`), every argument.
    pub fn ask_with(&self, a: &AskArgs) -> Res<Value> {
        let prov = read::provenance_of(&self.store)?;
        let rt = Retriever::new(&self.store, Some(&self.ws.corpus_dir), &prov)?;
        Ok(answer_with_unconfirmed(&rt, a)?)
    }

    /// `TKS.query(text, predicate, include_unconfirmed, include_weak, doc, limit, include="doc")`: everything known about an entity, a
    /// surface or free text.
    pub fn query_with(&self, text: &str, a: &QueryArgs) -> Res<Value> {
        let prov = read::provenance_of(&self.store)?;
        let rt = Retriever::new(&self.store, Some(&self.ws.corpus_dir), &prov)?;
        Ok(retrieve::search(&rt, text, a)?)
    }

    /// TF-1: the words of `words` whose stem is a term of the search index (a compound's closed form the corpus writes).
    pub fn live_words(&self, words: &[String]) -> Res<Vec<String>> {
        let prov = read::provenance_of(&self.store)?;
        let rt = Retriever::new(&self.store, Some(&self.ws.corpus_dir), &prov)?;
        let idx = rt.search_index()?;
        Ok(words
            .iter()
            .filter(|w| {
                let st = tks_search::tokens::stems(w);
                st.len() == 1 && idx.corpus().live(&st[0])
            })
            .cloned()
            .collect())
    }

    /// `TKS.query` with the scenario defaults (`include="doc"`: every row carries its document).
    pub fn query(&self, text: &str, include_unconfirmed: bool) -> Res<Value> {
        let a = QueryArgs {
            include_unconfirmed,
            include: json!("doc"),
            ..QueryArgs::default()
        };
        self.query_with(text, &a)
    }
}

fn edges_of(store: &dyn Store) -> Res<Vec<(String, String)>> {
    Ok(store
        .close_edges()?
        .into_iter()
        .map(|(t, vf)| (t, vf.unwrap_or_default()))
        .collect())
}

/// `_parse_action`: `alias:<id>` | `new:<Type>:<id>` | `noise`.
fn parse_action(action: &str) -> Res<(&'static str, Option<String>, Option<String>)> {
    if let Some(rest) = action.strip_prefix("alias:") {
        return Ok(("alias", Some(rest.to_string()), None));
    }
    if let Some(rest) = action.strip_prefix("new:") {
        let mut it = rest.splitn(2, ':');
        let (kind, eid) = (it.next().unwrap_or_default(), it.next());
        return match eid {
            Some(e) => Ok(("new_entity", Some(e.to_string()), Some(kind.to_string()))),
            None => Err(FacadeError::new("invalid_value", "not enough values to unpack")),
        };
    }
    if action == "noise" {
        return Ok(("noise", None, None));
    }
    Err(FacadeError::new(
        "invalid_value",
        format!("bad action {}", tks_core::pyval::py_repr_str(action)),
    ))
}
