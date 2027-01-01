//! The [`Store`] trait: primitives plus the domain operations of `tks/store.py` (and the table operations the engine needs:
//! commitments, replayed auto decisions, review audit rows, external references, idempotency keys).

use crate::{Dialect, Result, Row, internal};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use tks_core::CollectBTree;
use tks_core::SortDyn;
use tks_core::ids::{FactKey, clarification_id, fact_ids};
use tks_core::pyval::py_json_dumps;
use tks_core::{Error, ErrorCode};
use tks_ontology::{canonical_qualifiers, slot_key};
use tks_textnorm::{is_py_space, match_key};

/// `row[key]` as text.
#[must_use]
pub fn row_str<'a>(r: &'a Row, key: &str) -> Option<&'a str> {
    r.get(key).and_then(Value::as_str)
}

/// `row[key]` as an integer.
#[must_use]
pub fn row_i64(r: &Row, key: &str) -> Option<i64> {
    r.get(key).and_then(Value::as_i64)
}

fn text_of(r: &Row, key: &str) -> String {
    row_str(r, key).unwrap_or_default().to_string()
}

/// Run `f` inside one transaction (nested calls join the outer one); a failure rolls back.
pub fn in_transaction<S: Store + ?Sized, T>(store: &S, f: impl FnOnce() -> Result<T>) -> Result<T> {
    store.begin()?;
    match f() {
        Ok(v) => {
            store.commit()?;
            Ok(v)
        }
        Err(e) => {
            let _ = store.rollback();
            Err(e)
        }
    }
}

/// A suggestion written on a clarification (`set_suggestion`).
#[derive(Debug, Clone)]
pub struct Suggestion {
    pub entity_id: String,
    pub score: f64,
    pub reasons: Vec<String>,
    pub band: String,
}

/// One `auto_decisions` row to insert (`autopromote._insert_decision`); `None` columns are NULL.
#[derive(Debug, Clone, Default)]
pub struct AutoDecisionRow {
    pub decision_id: String,
    pub surface_key: String,
    pub surface: String,
    pub action: Option<String>,
    pub entity_id: Option<String>,
    pub confidence: Option<f64>,
    pub evidence: Value,
    pub rule: Value,
    pub created_at: String,
    pub state: String,
    pub audit_id: Option<String>,
    pub touched: Value,
    pub detail: Option<String>,
}

/// One `commitments` row to insert (the 17 columns of `commitments.INSERT_SQL`).
#[derive(Debug, Clone, Default)]
pub struct CommitmentRow {
    pub rec_id: String,
    pub kind: String,
    pub text: String,
    pub owner_surface: Option<String>,
    pub owner_entity_id: Option<String>,
    pub subject_surface: Option<String>,
    pub subject_entity_id: Option<String>,
    pub due: Option<String>,
    pub due_raw: Option<String>,
    pub status: String,
    pub source_doc: String,
    pub observed_at: Value,
    pub quote: String,
    pub extractor_ver: String,
    pub due_basis: Option<String>,
    pub due_confidence: Option<String>,
    pub due_end: Option<String>,
}

fn get<'a>(f: &'a Value, k: &str) -> Result<&'a Value> {
    f.get(k).ok_or_else(|| internal(format!("fact has no field {k}")))
}

fn get_str<'a>(f: &'a Value, k: &str) -> Result<&'a str> {
    get(f, k)?
        .as_str()
        .ok_or_else(|| internal(format!("fact field {k} is not text")))
}

fn opt(f: &Value, k: &str) -> Value {
    f.get(k).cloned().unwrap_or(Value::Null)
}

fn qualifier_pairs(f: &Value) -> Vec<(String, String)> {
    f.get("qualifiers")
        .and_then(Value::as_object)
        .map(|m| {
            m.iter()
                .map(|(k, v)| (k.clone(), v.as_str().unwrap_or_default().to_string()))
                .collect()
        })
        .unwrap_or_default()
}

fn json_or_null(v: Option<&Value>) -> Value {
    match v {
        Some(x) if !tks_core::pyval::truthy(x) => Value::Null,
        Some(x) => Value::String(py_json_dumps(x)),
        None => Value::Null,
    }
}

/// The columns of `facts` (`store.FACTS_COLS`).
pub const FACTS_COLS: [&str; 21] = [
    "fact_id",
    "claim_key",
    "subject",
    "predicate",
    "qualifiers_json",
    "slot_key",
    "object",
    "object_entity_id",
    "valid_from",
    "valid_to",
    "observed_at",
    "ingested_at",
    "assertion_mode",
    "time_resolution",
    "source_fidelity",
    "source_doc",
    "source_spans_json",
    "extractor_ver",
    "supersedes",
    "date_basis",
    "date_confidence",
];
/// The columns written to `staged_facts` (`store.STAGED_FACTS_COLS`).
pub const STAGED_FACTS_COLS: [&str; 29] = [
    "fact_id",
    "claim_key",
    "subject",
    "predicate",
    "qualifiers_json",
    "slot_key",
    "object",
    "object_entity_id",
    "valid_from",
    "valid_to",
    "observed_at",
    "ingested_at",
    "assertion_mode",
    "time_resolution",
    "source_fidelity",
    "source_doc",
    "source_spans_json",
    "extractor_ver",
    "supersedes",
    "date_basis",
    "date_confidence",
    "subject_surface",
    "object_surface",
    "subject_entity_id",
    "subject_type_guess",
    "object_type_guess",
    "status",
    "reject_reason",
    "flags",
];

const COMMITMENT_COLS: [&str; 17] = [
    "rec_id",
    "kind",
    "text",
    "owner_surface",
    "owner_entity_id",
    "subject_surface",
    "subject_entity_id",
    "due",
    "due_raw",
    "status",
    "source_doc",
    "observed_at",
    "quote",
    "extractor_ver",
    "due_basis",
    "due_confidence",
    "due_end",
];

/// The portable store. Required: the primitives. Everything else is provided and portable.
#[allow(clippy::missing_errors_doc)]
pub trait Store {
    // ------------------------------------------------------------------------------------------ primitives
    fn dialect(&self) -> Dialect;
    /// The path (or URL reference) this store was opened with.
    fn path(&self) -> &str;
    fn is_read_only(&self) -> bool;
    /// Run a statement that returns rows. Placeholders are `?`; `params` bind in order.
    fn query(&self, sql: &str, params: &[Value]) -> Result<Vec<Row>>;
    /// Run a statement; returns the number of rows it changed.
    fn execute(&self, sql: &str, params: &[Value]) -> Result<usize>;
    /// Run several statements without parameters (DDL).
    fn execute_batch(&self, sql: &str) -> Result<()>;
    /// Start a transaction (nested calls join the outermost one).
    fn begin(&self) -> Result<()>;
    /// Commit the outermost transaction.
    fn commit(&self) -> Result<()>;
    fn rollback(&self) -> Result<()>;
    /// This store as a trait object: the provided methods' bodies take `&dyn Store` so they are compiled once (DECISIONS SW-2).
    fn as_dyn(&self) -> &dyn Store;
    /// Is a unit of work open on this handle (its reads may see changes no file shows yet)? Caches kept outside the database are
    /// neither read nor written then.
    fn in_write_unit(&self) -> bool {
        false
    }
    /// Has the open unit of work written a row yet (ST-1)? A read inside it may then see values a rollback takes back, with change
    /// counters a later commit can reach again: caches keyed on the counters are neither read nor filled then. The default answers
    /// [`Store::in_write_unit`] (any open unit counts as written).
    fn unit_written(&self) -> bool {
        self.in_write_unit()
    }
    /// A cheap token that changes whenever the database content may have changed (any write through this handle, any commit by another
    /// connection); `None` = not available (no caching on it). Equal tokens mean the content is unchanged; read caches are keyed by it.
    fn change_token(&self) -> Option<String> {
        None
    }
    /// ST-1: an order-independent digest of every column of every row `sql` returns (no parameters): equal row multisets give equal
    /// digests, a change to any value of any row gives another. A cache key, never stored with the data. The default reads the rows;
    /// a store may hash them in place.
    fn rows_digest(&self, sql: &str) -> Result<String> {
        provided::rows_digest(self.as_dyn(), sql)
    }
    /// Call BEFORE appending to or rewriting a registry log inside a unit of work: remembers the file so a rollback restores it.
    fn note_log_change(&self, _path: &std::path::Path) {}
    /// The workspace actor (`TKS_ACTOR`) the registry events of this store are recorded for; `None` = none set (`local`).
    fn actor(&self) -> Option<String> {
        None
    }
    /// The workspace clock, epoch seconds (metadata only: `created_at`, `decided_at`; never part of an id).
    fn now_epoch(&self) -> i64 {
        crate::system_epoch()
    }
    /// `%Y-%m-%dT%H:%M:%SZ` of [`Store::now_epoch`].
    fn now_iso(&self) -> String {
        crate::iso_of_epoch(self.now_epoch())
    }

    // ------------------------------------------------------------------------------------------ schema helpers
    fn has_table(&self, name: &str) -> Result<bool> {
        provided::has_table(self.as_dyn(), name)
    }

    fn columns(&self, table: &str) -> Result<Vec<String>> {
        provided::columns(self.as_dyn(), table)
    }

    fn has_column(&self, table: &str, col: &str) -> Result<bool> {
        provided::has_column(self.as_dyn(), table, col)
    }

    /// `ALTER TABLE ADD COLUMN` for every column of `cols` the table lacks.
    fn ensure_columns(&self, table: &str, cols: &[(&str, &str)]) -> Result<()> {
        provided::ensure_columns(self.as_dyn(), table, cols)
    }

    // ------------------------------------------------------------------------------------------ entities
    fn add_entity(&self, entity_id: &str, type_id: &str, name: &str, aliases: &[String]) -> Result<()> {
        provided::add_entity(self.as_dyn(), entity_id, type_id, name, aliases)
    }

    fn add_alias(&self, entity_id: &str, alias: &str) -> Result<()> {
        provided::add_alias(self.as_dyn(), entity_id, alias)
    }

    fn set_definition(&self, entity_id: &str, definition: Option<&str>) -> Result<()> {
        provided::set_definition(self.as_dyn(), entity_id, definition)
    }

    /// `{entity_id: definition}` of the entities that have one.
    fn entity_definitions(&self) -> Result<BTreeMap<String, String>> {
        provided::entity_definitions(self.as_dyn())
    }

    /// `(entity_id, type_id, name)` of every entity, ordered by id.
    fn entities_all(&self) -> Result<Vec<Row>> {
        provided::entities_all(self.as_dyn())
    }

    /// `(entity_id, alias)` of every alias, ordered.
    fn aliases_all(&self) -> Result<Vec<Row>> {
        provided::aliases_all(self.as_dyn())
    }

    fn aliases_of(&self, entity_id: &str) -> Result<Vec<String>> {
        provided::aliases_of(self.as_dyn(), entity_id)
    }

    fn entity_row(&self, entity_id: &str) -> Result<Option<Row>> {
        provided::entity_row(self.as_dyn(), entity_id)
    }

    fn entity_type(&self, entity_id: &str) -> Result<Option<String>> {
        provided::entity_type(self.as_dyn(), entity_id)
    }

    /// Glossary resolution: exact entity id, else alias (see [`Store::lookup_alias`]).
    fn resolve_entity(&self, surface: &str) -> Result<Option<String>> {
        provided::resolve_entity(self.as_dyn(), surface)
    }

    /// The alias half of the resolution: the first entity id (in id order) with an alias equal to the surface, case-insensitively
    /// by `lower()` (ASCII only on SQLite); a non-ASCII surface that finds nothing is compared with `match_key` against every
    /// alias, in `(entity_id, alias)` order.
    fn lookup_alias(&self, surface: &str) -> Result<Option<String>> {
        provided::lookup_alias(self.as_dyn(), surface)
    }

    /// [`Store::lookup_alias`] for a surface that is already stripped.
    fn lookup_alias_stripped(&self, s: &str) -> Result<Option<String>> {
        provided::lookup_alias_stripped(self.as_dyn(), s)
    }

    /// Change an entity's type with an audit row; returns the old type (`NOT_FOUND` for an unknown entity).
    /// Change an entity's type, with an audit row. Returns the old type. `created_at = None` (a live decision): audit id
    /// `e2-<24 hex>`, a hash of (entity, old, new, number of audit rows the entity already has): no clock in it (D90). A replayed
    /// event (`Some("replayed")`) keeps the older content-only formula.
    fn retype_entity(&self, entity_id: &str, new_type: &str, created_at: Option<&str>) -> Result<String> {
        provided::retype_entity(self.as_dyn(), entity_id, new_type, created_at)
    }

    // ------------------------------------------------------------------------------------------ facts
    /// Append-only insert of a validated fact (`Fact::to_value()` shape). `false` when the content-hash id was already there.
    fn ingest_fact(&self, f: &Value) -> Result<bool> {
        provided::ingest_fact(self.as_dyn(), f)
    }

    /// Write-time document id (migration 5, `Store._set_doc_id`): the caller's `doc_id` (the manifest id), else `source_doc` without
    /// `.md`; only where the row has none. No-op on a database without the column.
    fn set_doc_id(&self, table: &str, fact_id: &str, f: &Value) -> Result<()> {
        provided::set_doc_id(self.as_dyn(), table, fact_id, f)
    }

    fn dismissed_claims(&self) -> Result<BTreeSet<String>> {
        provided::dismissed_claims(self.as_dyn())
    }

    fn with_dismissed(&self, rows: Vec<Row>) -> Result<Vec<Row>> {
        provided::with_dismissed(self.as_dyn(), rows)
    }

    fn load_slot_facts(
        &self,
        subject: &str,
        predicate: &str,
        qualifiers: &[(String, String)],
    ) -> Result<Vec<Row>> {
        provided::load_slot_facts(self.as_dyn(), subject, predicate, qualifiers)
    }

    /// Subject-directed lookup over EVERY slot of the subject (all qualifier sets): the facts of a set predicate's members.
    fn load_subject_facts(&self, subject: &str, predicate: &str) -> Result<Vec<Row>> {
        provided::load_subject_facts(self.as_dyn(), subject, predicate)
    }

    fn load_facts_by_object(&self, predicate: &str, entity_id: &str) -> Result<Vec<Row>> {
        provided::load_facts_by_object(self.as_dyn(), predicate, entity_id)
    }

    fn all_facts(&self) -> Result<Vec<Row>> {
        provided::all_facts(self.as_dyn())
    }

    fn claim_seen(&self, claim_key: &str) -> Result<bool> {
        provided::claim_seen(self.as_dyn(), claim_key)
    }

    /// `(target slot key, valid_from)` of the cross-slot supersession edges.
    fn close_edges(&self) -> Result<Vec<(String, Option<String>)>> {
        provided::close_edges(self.as_dyn())
    }

    /// `rewrite_cross_slot`: the first UNQUALIFIED slot (in slot key order) that holds `object_entity_id` for `predicate`.
    fn unqualified_slot_of_object(&self, predicate: &str, object_entity_id: &str) -> Result<Option<String>> {
        provided::unqualified_slot_of_object(self.as_dyn(), predicate, object_entity_id)
    }

    // ------------------------------------------------------------------------------------------ staged facts
    fn ingest_staged(&self, f: &Value, fact_id: &str, claim_key: &str) -> Result<bool> {
        provided::ingest_staged(self.as_dyn(), f, fact_id, claim_key)
    }

    /// Row ids of `kind` (`fact` | `staged` | `commitment`) that a newer revision of their document withdrew (`Store.withdrawn_ids`);
    /// empty when no document was revised.
    fn withdrawn_ids(&self, kind: &str) -> Result<std::collections::BTreeSet<String>> {
        provided::withdrawn_ids(self.as_dyn(), kind)
    }

    /// Staged facts, `status` `None` = all, ordered `observed_at, fact_id`. Rows a newer document revision withdrew are left out (they are
    /// history, never promoted and never evidence for the review queue).
    fn staged_facts(&self, status: Option<&str>) -> Result<Vec<Row>> {
        provided::staged_facts(self.as_dyn(), status)
    }

    /// [`Store::staged_facts`] with the choice of `include_withdrawn`.
    fn staged_facts_with(&self, status: Option<&str>, include_withdrawn: bool) -> Result<Vec<Row>> {
        provided::staged_facts_with(self.as_dyn(), status, include_withdrawn)
    }

    fn set_staged_status(
        &self,
        fact_id: &str,
        status: &str,
        promoted_fact_id: Option<&str>,
        reason: Option<&str>,
    ) -> Result<()> {
        provided::set_staged_status(self.as_dyn(), fact_id, status, promoted_fact_id, reason)
    }

    /// One row per unresolved endpoint surface of the staged facts: `surface, doc, type_guess, quote`.
    fn staged_surface_rows(&self, status: &str) -> Result<Vec<Row>> {
        provided::staged_surface_rows(self.as_dyn(), status)
    }

    // ------------------------------------------------------------------------------------------ events, soft links, mentions
    fn add_junk_event(
        &self,
        event_id: &str,
        claim_key: &str,
        reason: &str,
        created_at: &str,
    ) -> Result<bool> {
        provided::add_junk_event(self.as_dyn(), event_id, claim_key, reason, created_at)
    }

    fn add_soft_link(
        &self,
        fact_id: &str,
        surface: &str,
        entity_id: &str,
        confidence: f64,
        created_at: &str,
    ) -> Result<()> {
        provided::add_soft_link(self.as_dyn(), fact_id, surface, entity_id, confidence, created_at)
    }

    fn soft_links_for(&self, fact_id: &str) -> Result<Vec<Row>> {
        provided::soft_links_for(self.as_dyn(), fact_id)
    }

    /// Replace the omissions ledger of `doc`: sorted distinct surfaces (an empty surface is skipped, the rest stripped).
    fn add_unresolved(&self, doc: &str, surfaces: &[String], created_at: &str) -> Result<()> {
        provided::add_unresolved(self.as_dyn(), doc, surfaces, created_at)
    }

    /// `(surface, n, docs)` by descending count then surface.
    fn harvest_unresolved(&self) -> Result<Vec<(String, usize, String)>> {
        provided::harvest_unresolved(self.as_dyn())
    }

    // ------------------------------------------------------------------------------------------ clarification queue
    fn open_clarification(
        &self,
        surface: &str,
        doc: &str,
        status: &str,
        confidence: Option<f64>,
        entity_id: Option<&str>,
        type_guess: Option<&str>,
    ) -> Result<()> {
        provided::open_clarification(
            self.as_dyn(),
            surface,
            doc,
            status,
            confidence,
            entity_id,
            type_guess,
        )
    }

    fn set_suggestion(&self, surface: &str, suggestion: Option<&Suggestion>, doc_count: usize) -> Result<()> {
        provided::set_suggestion(self.as_dyn(), surface, suggestion, doc_count)
    }

    fn pending_clarifications(&self) -> Result<Vec<Row>> {
        provided::pending_clarifications(self.as_dyn())
    }

    fn resolved_clarification(&self, surface: &str) -> Result<Option<Row>> {
        provided::resolved_clarification(self.as_dyn(), surface)
    }

    fn docs_mentioning(&self, surface: &str) -> Result<Vec<String>> {
        provided::docs_mentioning(self.as_dyn(), surface)
    }

    /// Answer a clarification (`alias` | `new_entity` | `noise` | ...) and apply the registry action.
    fn resolve_clarification(
        &self,
        surface: &str,
        status: &str,
        entity_id: Option<&str>,
        kind: Option<&str>,
        now: &str,
    ) -> Result<()> {
        provided::resolve_clarification(self.as_dyn(), surface, status, entity_id, kind, now)
    }

    fn add_ignore_surface(&self, surface: &str, created_at: &str) -> Result<()> {
        provided::add_ignore_surface(self.as_dyn(), surface, created_at)
    }

    fn ignore_surfaces_list(&self) -> Result<Vec<String>> {
        provided::ignore_surfaces_list(self.as_dyn())
    }

    // ------------------------------------------------------------------------------------------ commitments
    /// Migration 2 of the reference (`Store.ensure_eager_schema`, idempotent): every table, column and index that used to be
    /// created on first use (`commitments` with `flags`, `staged_entities`, `term_evidence`, `entity_external_refs`). Runs once
    /// per database at open ([`crate::migrate`]); the same guarded statements are safe to repeat.
    fn ensure_eager_schema(&self) -> Result<()> {
        provided::ensure_eager_schema(self.as_dyn())
    }

    /// Migration 5 (idempotent): `facts.doc_id` and `staged_facts.doc_id` (nullable) and their indexes. Rows are filled by
    /// [`Store::backfill_doc_ids`] (seed, every writable open) and by every later write; a NULL means "not known yet".
    fn ensure_doc_id_columns(&self) -> Result<()> {
        provided::ensure_doc_id_columns(self.as_dyn())
    }

    /// Migration 6 (idempotent): `commitments.project_entity_id` and `commitments.project_basis` (nullable) and their index.
    fn ensure_project_columns(&self) -> Result<()> {
        provided::ensure_project_columns(self.as_dyn())
    }

    /// `Store.backfill_doc_ids`: set `doc_id` on fact and staged fact rows that have none: the document whose manifest /
    /// `documents` file is the row's `source_doc` (`file_to_doc`, then `documents.file`), else `source_doc` without a trailing
    /// `.md`. Idempotent; returns the number of rows set. No-op on a read-only store or a database without the column.
    fn backfill_doc_ids(&self, file_to_doc: &std::collections::BTreeMap<String, String>) -> Result<usize> {
        provided::backfill_doc_ids(self.as_dyn(), file_to_doc)
    }

    /// Migration 3 (idempotent): `commitments.stated_by` and `commitments.stated_at`, nullable, appended after the existing columns.
    /// No row is touched.
    fn ensure_stated_columns(&self) -> Result<()> {
        provided::ensure_stated_columns(self.as_dyn())
    }

    /// The old lazy `commitments._ensure`: a no-op on a migrated database (every read-write open is migrated), the eager schema
    /// otherwise (a store opened raw). Never writes on a read-only store.
    fn ensure_commitments(&self) -> Result<()> {
        provided::ensure_commitments(self.as_dyn())
    }

    fn insert_commitment(&self, c: &CommitmentRow) -> Result<bool> {
        provided::insert_commitment(self.as_dyn(), c)
    }

    fn set_commitment_flags(&self, rec_id: &str, flags: &str) -> Result<()> {
        provided::set_commitment_flags(self.as_dyn(), rec_id, flags)
    }

    fn insert_staged_entity(
        &self,
        surface: &str,
        doc: &str,
        type_guess: Option<&str>,
        quote: Option<&str>,
    ) -> Result<()> {
        provided::insert_staged_entity(self.as_dyn(), surface, doc, type_guess, quote)
    }

    /// `surface, doc, type_guess, quote` of the staged entities, ordered `surface, doc`.
    fn staged_entities(&self) -> Result<Vec<Row>> {
        provided::staged_entities(self.as_dyn())
    }

    fn commitments_of_doc(&self, doc: &str) -> Result<Vec<Row>> {
        provided::commitments_of_doc(self.as_dyn(), doc)
    }

    /// Commitments whose `side` (`owner` | `subject`) has a surface but no entity: `(rec_id, surface)`, by `rec_id`.
    fn unbound_commitments(&self, side: &str) -> Result<Vec<(String, String)>> {
        provided::unbound_commitments(self.as_dyn(), side)
    }

    /// Fill a NULL `side` entity id.
    fn bind_commitment(&self, rec_id: &str, side: &str, entity_id: &str) -> Result<()> {
        provided::bind_commitment(self.as_dyn(), rec_id, side, entity_id)
    }

    // ------------------------------------------------------------------------------------------ replayed registry events
    fn insert_auto_decision(&self, r: &AutoDecisionRow) -> Result<bool> {
        provided::insert_auto_decision(self.as_dyn(), r)
    }

    /// The `review_audit` row of a replayed auto decision (idempotent on `audit_id`); `seq` = max + 1.
    #[allow(clippy::too_many_arguments)]
    fn insert_review_audit(
        &self,
        audit_id: &str,
        created_at: &str,
        action: &str,
        surfaces_json: &str,
        answer: &str,
        before_json: &str,
        effects_json: &str,
    ) -> Result<()> {
        provided::insert_review_audit(
            self.as_dyn(),
            audit_id,
            created_at,
            action,
            surfaces_json,
            answer,
            before_json,
            effects_json,
        )
    }

    /// `clarifications` row of an auto decision: create it as `auto`, or turn an `open` one into `auto`.
    fn mark_clarification_auto(
        &self,
        surface: &str,
        entity_id: &str,
        kind: Option<&str>,
        decided_at: &str,
    ) -> Result<()> {
        provided::mark_clarification_auto(self.as_dyn(), surface, entity_id, kind, decided_at)
    }

    /// Recreate the resolved clarification row of a human answer; the last event for a surface wins; `auto` rows are left alone.
    fn replay_clarification_answer(
        &self,
        surface: &str,
        status: &str,
        entity_id: Option<&str>,
        kind: Option<&str>,
    ) -> Result<()> {
        provided::replay_clarification_answer(self.as_dyn(), surface, status, entity_id, kind)
    }

    // ------------------------------------------------------------------------------------------ external references
    /// The old lazy `sources.provenance.ensure_table`: a no-op once the table exists (it does from migration 2 on).
    fn ensure_external_refs(&self) -> Result<()> {
        provided::ensure_external_refs(self.as_dyn())
    }

    /// `(source, ext_id)` of the external references of an entity (empty when the table does not exist).
    fn external_ref_keys(&self, entity_id: &str) -> Result<BTreeSet<(String, String)>> {
        provided::external_ref_keys(self.as_dyn(), entity_id)
    }

    #[allow(clippy::too_many_arguments)]
    fn upsert_external_ref(
        &self,
        entity_id: &str,
        source: &str,
        ext_id: &str,
        url: Option<&str>,
        as_of: Option<&str>,
        fetched_at: &str,
        name: Option<&str>,
        snapshot: Option<&str>,
    ) -> Result<()> {
        provided::upsert_external_ref(
            self.as_dyn(),
            entity_id,
            source,
            ext_id,
            url,
            as_of,
            fetched_at,
            name,
            snapshot,
        )
    }

    // ------------------------------------------------------------------------------------------ idempotency keys
    /// `(request_sha256, result, created_at)` of a stored key.
    fn idempotency_get(&self, operation: &str, key: &str) -> Result<Option<(String, String, String)>> {
        provided::idempotency_get(self.as_dyn(), operation, key)
    }

    fn idempotency_delete(&self, operation: &str, key: &str) -> Result<()> {
        provided::idempotency_delete(self.as_dyn(), operation, key)
    }

    fn idempotency_put(
        &self,
        operation: &str,
        key: &str,
        sha: &str,
        result: &str,
        created_at: &str,
    ) -> Result<()> {
        provided::idempotency_put(self.as_dyn(), operation, key, sha, result, created_at)
    }

    /// Delete the keys created before `cutoff`; returns how many.
    fn idempotency_prune(&self, cutoff: &str) -> Result<usize> {
        provided::idempotency_prune(self.as_dyn(), cutoff)
    }
}

/// The bodies of the provided [`Store`] methods, compiled once: a default method is generic over `Self`, so each crate calling it
/// on a concrete store compiled its own copy (size-window, DECISIONS SW-2).
#[allow(clippy::wildcard_imports)]
mod provided {
    use super::*;

    pub(super) fn has_table(this: &dyn Store, name: &str) -> Result<bool> {
        Ok(!this
            .query(this.dialect().table_exists(), &[json!(name)])?
            .is_empty())
    }

    pub(super) fn columns(this: &dyn Store, table: &str) -> Result<Vec<String>> {
        Ok(this
            .query(&this.dialect().columns_sql(table), &[])?
            .iter()
            .map(|r| text_of(r, "name"))
            .collect())
    }

    pub(super) fn has_column(this: &dyn Store, table: &str, col: &str) -> Result<bool> {
        Ok(this.columns(table)?.iter().any(|c| c == col))
    }

    pub(super) fn ensure_columns(this: &dyn Store, table: &str, cols: &[(&str, &str)]) -> Result<()> {
        let have = this.columns(table)?;
        for (name, decl) in cols {
            if !have.iter().any(|c| c == name) {
                this.execute(&format!("ALTER TABLE {table} ADD COLUMN {name} {decl}"), &[])?;
            }
        }
        Ok(())
    }

    pub(super) fn add_entity(
        this: &dyn Store,
        entity_id: &str,
        type_id: &str,
        name: &str,
        aliases: &[String],
    ) -> Result<()> {
        let d = this.dialect();
        in_transaction(this, || {
            this.execute(
                &d.insert_ignore("entities", &["entity_id", "type_id", "name"]),
                &[json!(entity_id), json!(type_id), json!(name)],
            )?;
            for a in aliases {
                this.add_alias(entity_id, a)?;
            }
            Ok(())
        })
    }

    pub(super) fn add_alias(this: &dyn Store, entity_id: &str, alias: &str) -> Result<()> {
        this.execute(
            &this
                .dialect()
                .insert_ignore("entity_aliases", &["entity_id", "alias"]),
            &[json!(entity_id), json!(alias)],
        )?;
        Ok(())
    }

    pub(super) fn set_definition(this: &dyn Store, entity_id: &str, definition: Option<&str>) -> Result<()> {
        let def = definition.filter(|d| !d.is_empty());
        this.execute(
            "UPDATE entities SET definition=? WHERE entity_id=?",
            &[json!(def), json!(entity_id)],
        )?;
        Ok(())
    }

    pub(super) fn entity_definitions(this: &dyn Store) -> Result<BTreeMap<String, String>> {
        if !this.has_column("entities", "definition")? {
            return Ok(BTreeMap::new());
        }
        Ok(this
            .query(
                "SELECT entity_id, definition FROM entities WHERE definition IS NOT NULL AND definition<>'' ORDER BY entity_id",
                &[],
            )?
            .iter()
            .map(|r| (text_of(r, "entity_id"), text_of(r, "definition")))
            .collect_btree())
    }

    pub(super) fn entities_all(this: &dyn Store) -> Result<Vec<Row>> {
        this.query(
            "SELECT entity_id, type_id, name FROM entities ORDER BY entity_id",
            &[],
        )
    }

    pub(super) fn aliases_all(this: &dyn Store) -> Result<Vec<Row>> {
        this.query(
            "SELECT entity_id, alias FROM entity_aliases ORDER BY entity_id, alias",
            &[],
        )
    }

    pub(super) fn aliases_of(this: &dyn Store, entity_id: &str) -> Result<Vec<String>> {
        Ok(this
            .query(
                "SELECT alias FROM entity_aliases WHERE entity_id=? ORDER BY alias",
                &[json!(entity_id)],
            )?
            .iter()
            .map(|r| text_of(r, "alias"))
            .collect())
    }

    pub(super) fn entity_row(this: &dyn Store, entity_id: &str) -> Result<Option<Row>> {
        Ok(this
            .query(
                "SELECT entity_id, type_id, name FROM entities WHERE entity_id=?",
                &[json!(entity_id)],
            )?
            .into_iter()
            .next())
    }

    pub(super) fn entity_type(this: &dyn Store, entity_id: &str) -> Result<Option<String>> {
        Ok(this
            .query(
                "SELECT type_id FROM entities WHERE entity_id=?",
                &[json!(entity_id)],
            )?
            .first()
            .map(|r| text_of(r, "type_id")))
    }

    pub(super) fn resolve_entity(this: &dyn Store, surface: &str) -> Result<Option<String>> {
        let s = surface.trim_matches(is_py_space);
        if let Some(r) = this
            .query("SELECT entity_id FROM entities WHERE entity_id=?", &[json!(s)])?
            .first()
        {
            return Ok(Some(text_of(r, "entity_id")));
        }
        this.lookup_alias_stripped(s)
    }

    pub(super) fn lookup_alias(this: &dyn Store, surface: &str) -> Result<Option<String>> {
        this.lookup_alias_stripped(surface.trim_matches(is_py_space))
    }

    pub(super) fn lookup_alias_stripped(this: &dyn Store, s: &str) -> Result<Option<String>> {
        let sql = format!(
            "SELECT a.entity_id FROM entity_aliases a WHERE {} ORDER BY a.entity_id",
            this.dialect().ci_eq("a.alias")
        );
        // PC-1: a surface that is an alias of several entities (a `people:` answer: it names each of them) resolves to none
        let one = |ids: &mut dyn Iterator<Item = String>| -> Option<String> {
            let first = ids.next()?;
            for x in ids {
                if x != first {
                    return Some(String::new());
                }
            }
            Some(first)
        };
        let rows = this.query(&sql, &[json!(s)])?;
        if let Some(e) = one(&mut rows.iter().map(|r| text_of(r, "entity_id"))) {
            return Ok(Some(e).filter(|e| !e.is_empty()));
        }
        if !s.is_ascii() {
            let key = match_key(s);
            let all = this.aliases_all()?;
            let mut hits = all
                .iter()
                .filter(|r| match_key(&text_of(r, "alias")) == key)
                .map(|r| text_of(r, "entity_id"));
            if let Some(e) = one(&mut hits) {
                return Ok(Some(e).filter(|e| !e.is_empty()));
            }
        }
        Ok(None)
    }

    pub(super) fn retype_entity(
        this: &dyn Store,
        entity_id: &str,
        new_type: &str,
        created_at: Option<&str>,
    ) -> Result<String> {
        let Some(old) = this.entity_type(entity_id)? else {
            return Err(Error::new(
                ErrorCode::NotFound,
                format!("unknown entity {entity_id:?}"),
            ));
        };
        let now = created_at.map_or_else(|| this.now_iso(), str::to_string);
        let aid = if created_at.is_none() {
            let nth = this
                .query(
                    "SELECT COUNT(*) n FROM entity_audit WHERE entity_id=?",
                    &[json!(entity_id)],
                )?
                .first()
                .and_then(|r| r.get("n").and_then(Value::as_i64))
                .unwrap_or(0);
            tks_core::ids::stable_id(
                "e2",
                &[
                    tks_core::ids::Part::Str(entity_id),
                    tks_core::ids::Part::Str("retype"),
                    tks_core::ids::Part::Str(&old),
                    tks_core::ids::Part::Str(new_type),
                    tks_core::ids::Part::Int(i128::from(nth)),
                ],
                24,
            )
            .map_err(|f| Error::new(ErrorCode::Internal, f.message))?
        } else {
            let payload = format!("{entity_id}|retype|{old}|{new_type}|{now}");
            crate::sha256_hex(payload.as_bytes())[..16].to_string()
        };
        let d = this.dialect();
        in_transaction(this, || {
            this.execute(
                "UPDATE entities SET type_id=? WHERE entity_id=?",
                &[json!(new_type), json!(entity_id)],
            )?;
            this.execute(
                &d.insert_ignore(
                    "entity_audit",
                    &[
                        "audit_id",
                        "entity_id",
                        "action",
                        "old_value",
                        "new_value",
                        "created_at",
                    ],
                ),
                &[
                    json!(aid),
                    json!(entity_id),
                    json!("retype"),
                    json!(old),
                    json!(new_type),
                    json!(now),
                ],
            )?;
            Ok(())
        })?;
        Ok(old)
    }

    pub(super) fn ingest_fact(this: &dyn Store, f: &Value) -> Result<bool> {
        let pairs = qualifier_pairs(f);
        let refs: Vec<(&str, &str)> = pairs.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
        // RX-10: a re-dated fact hashes the valid_from the extraction gave
        let valid_from =
            tks_core::ids::id_valid_from(f.get("valid_from").and_then(Value::as_str), f.get("date_basis"));
        let (fact_id, claim_key) = fact_ids(&FactKey {
            subject: get_str(f, "subject")?,
            predicate: get_str(f, "predicate")?,
            qualifiers: &refs,
            object: get_str(f, "object")?,
            observed_at: get_str(f, "observed_at")?,
            source_doc: get_str(f, "source_doc")?,
            assertion_mode: get_str(f, "assertion_mode")?,
            valid_from,
        });
        let quals = canonical_qualifiers(refs.iter().copied());
        let sk = slot_key(
            get_str(f, "subject")?,
            get_str(f, "predicate")?,
            refs.iter().copied(),
        );
        let spans = f
            .get("source_spans")
            .filter(|v| tks_core::pyval::truthy(v))
            .cloned()
            .unwrap_or_else(|| json!([]));
        let n = this.execute(
            &this.dialect().insert_ignore("facts", &FACTS_COLS),
            &[
                json!(fact_id),
                json!(claim_key),
                get(f, "subject")?.clone(),
                get(f, "predicate")?.clone(),
                json!(py_json_dumps(&json!(quals))),
                json!(sk),
                get(f, "object")?.clone(),
                opt(f, "object_entity_id"),
                opt(f, "valid_from"),
                opt(f, "valid_to"),
                get(f, "observed_at")?.clone(),
                get(f, "ingested_at")?.clone(),
                get(f, "assertion_mode")?.clone(),
                get(f, "time_resolution")?.clone(),
                get(f, "source_fidelity")?.clone(),
                get(f, "source_doc")?.clone(),
                json!(py_json_dumps(&spans)),
                get(f, "extractor_ver")?.clone(),
                opt(f, "supersedes"),
                json_or_null(f.get("date_basis")),
                opt(f, "date_confidence"),
            ],
        )?;
        this.set_doc_id("facts", &fact_id, f)?;
        Ok(n > 0)
    }

    pub(super) fn set_doc_id(this: &dyn Store, table: &str, fact_id: &str, f: &Value) -> Result<()> {
        if !this.has_column(table, "doc_id")? {
            return Ok(());
        }
        let sd = f.get("source_doc").and_then(Value::as_str).unwrap_or("");
        let did = f
            .get("doc_id")
            .and_then(Value::as_str)
            .filter(|d| !d.is_empty())
            .map_or_else(
                || sd.strip_suffix(".md").unwrap_or(sd).to_string(),
                str::to_string,
            );
        this.execute(
            &format!("UPDATE {table} SET doc_id=? WHERE fact_id=? AND doc_id IS NULL"),
            &[json!(did), json!(fact_id)],
        )?;
        Ok(())
    }

    pub(super) fn rows_digest(this: &dyn Store, sql: &str) -> Result<String> {
        let mut acc = crate::RowsDigest::default();
        for r in this.query(sql, &[])? {
            let mut row = crate::RowsDigest::row();
            for (k, v) in &r {
                row.put(k.as_bytes());
                row.put(v.to_string().as_bytes());
            }
            acc.add(&row);
        }
        Ok(acc.hex())
    }

    pub(super) fn dismissed_claims(this: &dyn Store) -> Result<BTreeSet<String>> {
        Ok(this
            .query("SELECT claim_key FROM events WHERE kind='JUNK'", &[])?
            .iter()
            .map(|r| text_of(r, "claim_key"))
            .collect())
    }

    pub(super) fn with_dismissed(this: &dyn Store, mut rows: Vec<Row>) -> Result<Vec<Row>> {
        let dis = this.dismissed_claims()?;
        for r in &mut rows {
            let hit = dis.contains(&text_of(r, "claim_key"));
            r.insert("dismissed".into(), Value::Bool(hit));
        }
        Ok(rows)
    }

    pub(super) fn load_slot_facts(
        this: &dyn Store,
        subject: &str,
        predicate: &str,
        qualifiers: &[(String, String)],
    ) -> Result<Vec<Row>> {
        let sk = slot_key(
            subject,
            predicate,
            qualifiers.iter().map(|(k, v)| (k.as_str(), v.as_str())),
        );
        let d = this.dialect();
        let rows = this.query(
            &format!(
                "SELECT * FROM facts WHERE slot_key=? ORDER BY {}, fact_id",
                d.nulls_first("valid_from")
            ),
            &[json!(sk)],
        )?;
        this.with_dismissed(rows)
    }

    pub(super) fn load_subject_facts(this: &dyn Store, subject: &str, predicate: &str) -> Result<Vec<Row>> {
        let d = this.dialect();
        let rows = this.query(
            &format!(
                "SELECT * FROM facts WHERE subject=? AND predicate=? ORDER BY {}, fact_id",
                d.nulls_first("valid_from")
            ),
            &[json!(subject), json!(predicate)],
        )?;
        this.with_dismissed(rows)
    }

    pub(super) fn load_facts_by_object(
        this: &dyn Store,
        predicate: &str,
        entity_id: &str,
    ) -> Result<Vec<Row>> {
        let d = this.dialect();
        let rows = this.query(
            &format!(
                "SELECT * FROM facts WHERE predicate=? AND object_entity_id=? ORDER BY {}, fact_id",
                d.nulls_first("valid_from")
            ),
            &[json!(predicate), json!(entity_id)],
        )?;
        this.with_dismissed(rows)
    }

    pub(super) fn all_facts(this: &dyn Store) -> Result<Vec<Row>> {
        this.query("SELECT * FROM facts ORDER BY observed_at, fact_id", &[])
    }

    pub(super) fn claim_seen(this: &dyn Store, claim_key: &str) -> Result<bool> {
        Ok(!this
            .query(
                "SELECT 1 FROM facts WHERE claim_key=? LIMIT 1",
                &[json!(claim_key)],
            )?
            .is_empty())
    }

    pub(super) fn close_edges(this: &dyn Store) -> Result<Vec<(String, Option<String>)>> {
        let d = this.dialect();
        let sql = format!(
            "SELECT supersedes, valid_from FROM facts WHERE {} ORDER BY {}, supersedes",
            d.starts_with("supersedes", "SLOT:"),
            d.nulls_first("valid_from")
        );
        Ok(this
            .query(&sql, &[])?
            .iter()
            .map(|r| {
                (
                    text_of(r, "supersedes")["SLOT:".len()..].to_string(),
                    row_str(r, "valid_from").map(str::to_string),
                )
            })
            .collect())
    }

    pub(super) fn unqualified_slot_of_object(
        this: &dyn Store,
        predicate: &str,
        object_entity_id: &str,
    ) -> Result<Option<String>> {
        Ok(this
            .query(
                "SELECT DISTINCT slot_key FROM facts WHERE predicate=? AND object_entity_id=? AND qualifiers_json='[]' \
                 ORDER BY slot_key LIMIT 3",
                &[json!(predicate), json!(object_entity_id)],
            )?
            .first()
            .map(|r| text_of(r, "slot_key")))
    }

    pub(super) fn ingest_staged(this: &dyn Store, f: &Value, fact_id: &str, claim_key: &str) -> Result<bool> {
        let pairs = qualifier_pairs(f);
        let refs: Vec<(&str, &str)> = pairs.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
        let quals = canonical_qualifiers(refs.iter().copied());
        let sk = slot_key(
            get_str(f, "subject")?,
            get_str(f, "predicate")?,
            refs.iter().copied(),
        );
        let spans = f
            .get("source_spans")
            .filter(|v| tks_core::pyval::truthy(v))
            .cloned()
            .unwrap_or_else(|| json!([]));
        let n = this.execute(
            &this.dialect().insert_ignore("staged_facts", &STAGED_FACTS_COLS),
            &[
                json!(fact_id),
                json!(claim_key),
                get(f, "subject")?.clone(),
                get(f, "predicate")?.clone(),
                json!(py_json_dumps(&json!(quals))),
                json!(sk),
                get(f, "object")?.clone(),
                opt(f, "object_entity_id"),
                opt(f, "valid_from"),
                opt(f, "valid_to"),
                get(f, "observed_at")?.clone(),
                get(f, "ingested_at")?.clone(),
                get(f, "assertion_mode")?.clone(),
                get(f, "time_resolution")?.clone(),
                get(f, "source_fidelity")?.clone(),
                get(f, "source_doc")?.clone(),
                json!(py_json_dumps(&spans)),
                get(f, "extractor_ver")?.clone(),
                opt(f, "supersedes"),
                json_or_null(f.get("date_basis")),
                opt(f, "date_confidence"),
                opt(f, "subject_surface"),
                opt(f, "object_surface"),
                opt(f, "subject_entity_id"),
                opt(f, "subject_type_guess"),
                opt(f, "object_type_guess"),
                json!("open"),
                opt(f, "reject_reason"),
                opt(f, "flags"),
            ],
        )?;
        this.set_doc_id("staged_facts", fact_id, f)?;
        Ok(n > 0)
    }

    pub(super) fn withdrawn_ids(this: &dyn Store, kind: &str) -> Result<std::collections::BTreeSet<String>> {
        if !this.has_table("row_revisions")? {
            return Ok(std::collections::BTreeSet::new());
        }
        Ok(this
            .query(
                "SELECT row_id FROM row_revisions WHERE row_kind=? AND withdrawn_in_revision IS NOT NULL ORDER BY row_id",
                &[json!(kind)],
            )?
            .iter()
            .filter_map(|r| row_str(r, "row_id").map(str::to_string))
            .collect())
    }

    pub(super) fn staged_facts(this: &dyn Store, status: Option<&str>) -> Result<Vec<Row>> {
        this.staged_facts_with(status, false)
    }

    pub(super) fn staged_facts_with(
        this: &dyn Store,
        status: Option<&str>,
        include_withdrawn: bool,
    ) -> Result<Vec<Row>> {
        let rows = match status {
            None => this.query("SELECT * FROM staged_facts ORDER BY observed_at, fact_id", &[])?,
            Some(s) => this.query(
                "SELECT * FROM staged_facts WHERE status=? ORDER BY observed_at, fact_id",
                &[json!(s)],
            )?,
        };
        let hidden = if include_withdrawn {
            std::collections::BTreeSet::new()
        } else {
            this.withdrawn_ids("staged")?
        };
        if hidden.is_empty() {
            return Ok(rows);
        }
        Ok(rows
            .into_iter()
            .filter(|r| row_str(r, "fact_id").is_none_or(|f| !hidden.contains(f)))
            .collect())
    }

    pub(super) fn set_staged_status(
        this: &dyn Store,
        fact_id: &str,
        status: &str,
        promoted_fact_id: Option<&str>,
        reason: Option<&str>,
    ) -> Result<()> {
        this.execute(
            "UPDATE staged_facts SET status=?, promoted_fact_id=?, reject_reason=? WHERE fact_id=?",
            &[
                json!(status),
                json!(promoted_fact_id),
                json!(reason),
                json!(fact_id),
            ],
        )?;
        Ok(())
    }

    pub(super) fn staged_surface_rows(this: &dyn Store, status: &str) -> Result<Vec<Row>> {
        let mut out = Vec::new();
        for r in this.staged_facts(Some(status))? {
            let spans: Value = row_str(&r, "source_spans_json")
                .filter(|s| !s.is_empty())
                .and_then(|s| tks_core::json::parse_str(s).ok())
                .unwrap_or_else(|| json!([]));
            let quote = spans
                .as_array()
                .and_then(|a| a.first())
                .cloned()
                .unwrap_or(Value::Null);
            let doc = r.get("source_doc").cloned().unwrap_or(Value::Null);
            if row_str(&r, "subject_surface").is_some_and(|s| !s.is_empty())
                && row_str(&r, "subject_entity_id").is_none_or(str::is_empty)
            {
                out.push(Row::from_iter([
                    ("surface".to_string(), r["subject_surface"].clone()),
                    ("doc".to_string(), doc.clone()),
                    ("type_guess".to_string(), r["subject_type_guess"].clone()),
                    ("quote".to_string(), quote.clone()),
                ]));
            }
            if row_str(&r, "object_surface").is_some_and(|s| !s.is_empty())
                && row_str(&r, "object_entity_id").is_none_or(str::is_empty)
            {
                out.push(Row::from_iter([
                    ("surface".to_string(), r["object_surface"].clone()),
                    ("doc".to_string(), doc),
                    ("type_guess".to_string(), r["object_type_guess"].clone()),
                    ("quote".to_string(), quote),
                ]));
            }
        }
        Ok(out)
    }

    pub(super) fn add_junk_event(
        this: &dyn Store,
        event_id: &str,
        claim_key: &str,
        reason: &str,
        created_at: &str,
    ) -> Result<bool> {
        let n = this.execute(
            &this.dialect().insert_ignore(
                "events",
                &["event_id", "kind", "claim_key", "reason", "created_at"],
            ),
            &[
                json!(event_id),
                json!("JUNK"),
                json!(claim_key),
                json!(reason),
                json!(created_at),
            ],
        )?;
        Ok(n > 0)
    }

    pub(super) fn add_soft_link(
        this: &dyn Store,
        fact_id: &str,
        surface: &str,
        entity_id: &str,
        confidence: f64,
        created_at: &str,
    ) -> Result<()> {
        this.execute(
            &this.dialect().insert_ignore(
                "soft_links",
                &["fact_id", "surface", "entity_id", "confidence", "created_at"],
            ),
            &[
                json!(fact_id),
                json!(surface),
                json!(entity_id),
                json!(confidence),
                json!(created_at),
            ],
        )?;
        Ok(())
    }

    pub(super) fn soft_links_for(this: &dyn Store, fact_id: &str) -> Result<Vec<Row>> {
        this.query(
            "SELECT * FROM soft_links WHERE fact_id=? ORDER BY surface, entity_id, created_at",
            &[json!(fact_id)],
        )
    }

    pub(super) fn add_unresolved(
        this: &dyn Store,
        doc: &str,
        surfaces: &[String],
        created_at: &str,
    ) -> Result<()> {
        let d = this.dialect();
        let set: BTreeSet<&String> = surfaces.iter().collect();
        in_transaction(this, || {
            this.execute("DELETE FROM unresolved_mentions WHERE doc=?", &[json!(doc)])?;
            for s in set {
                if !s.is_empty() {
                    this.execute(
                        &d.insert_ignore("unresolved_mentions", &["doc", "surface", "created_at"]),
                        &[json!(doc), json!(s.trim_matches(is_py_space)), json!(created_at)],
                    )?;
                }
            }
            Ok(())
        })
    }

    pub(super) fn harvest_unresolved(this: &dyn Store) -> Result<Vec<(String, usize, String)>> {
        let mut by: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for r in this.query(
            "SELECT DISTINCT surface, doc FROM unresolved_mentions ORDER BY surface, doc",
            &[],
        )? {
            by.entry(text_of(&r, "surface"))
                .or_default()
                .push(text_of(&r, "doc"));
        }
        let mut rows: Vec<(String, usize, String)> =
            by.into_iter().map(|(s, d)| (s, d.len(), d.join(","))).collect();
        rows.sort_by_dyn(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        Ok(rows)
    }

    pub(super) fn open_clarification(
        this: &dyn Store,
        surface: &str,
        doc: &str,
        status: &str,
        confidence: Option<f64>,
        entity_id: Option<&str>,
        type_guess: Option<&str>,
    ) -> Result<()> {
        let cid = clarification_id(surface);
        this.execute(
            &this.dialect().insert_ignore(
                "clarifications",
                &[
                    "id",
                    "surface",
                    "first_doc",
                    "status",
                    "entity_id",
                    "kind",
                    "confidence",
                    "resolved_at",
                    "type_guess",
                ],
            ),
            &[
                json!(cid),
                json!(surface),
                json!(doc),
                json!(status),
                json!(entity_id),
                Value::Null,
                json!(confidence),
                Value::Null,
                json!(type_guess),
            ],
        )?;
        if let Some(tg) = type_guess.filter(|t| !t.is_empty() && *t != "unknown") {
            this.execute(
                "UPDATE clarifications SET type_guess=? WHERE id=? AND (type_guess IS NULL OR type_guess='unknown')",
                &[json!(tg), json!(cid)],
            )?;
        }
        Ok(())
    }

    pub(super) fn set_suggestion(
        this: &dyn Store,
        surface: &str,
        suggestion: Option<&Suggestion>,
        doc_count: usize,
    ) -> Result<()> {
        let cid = clarification_id(surface);
        if let Some(s) = suggestion {
            this.execute(
                "UPDATE clarifications SET suggested_entity_id=?, suggestion_score=?, suggestion_reasons=?, \
                 suggestion_band=?, doc_count=? WHERE id=?",
                &[
                    json!(s.entity_id),
                    json!(s.score),
                    json!(py_json_dumps(&json!(s.reasons))),
                    json!(s.band),
                    json!(doc_count),
                    json!(cid),
                ],
            )?;
        } else {
            this.execute(
                "UPDATE clarifications SET suggested_entity_id=NULL, suggestion_score=NULL, suggestion_reasons=NULL, \
                 suggestion_band='new_concept', doc_count=? WHERE id=?",
                &[json!(doc_count), json!(cid)],
            )?;
        }
        Ok(())
    }

    pub(super) fn pending_clarifications(this: &dyn Store) -> Result<Vec<Row>> {
        this.query(
            "SELECT * FROM clarifications WHERE status='open' ORDER BY surface, id",
            &[],
        )
    }

    pub(super) fn resolved_clarification(this: &dyn Store, surface: &str) -> Result<Option<Row>> {
        let sql = format!(
            "SELECT * FROM clarifications WHERE {} ORDER BY id",
            this.dialect().ci_eq("surface")
        );
        Ok(this.query(&sql, &[json!(surface)])?.into_iter().next())
    }

    pub(super) fn docs_mentioning(this: &dyn Store, surface: &str) -> Result<Vec<String>> {
        let sql = format!(
            "SELECT DISTINCT doc FROM unresolved_mentions WHERE {}",
            this.dialect().ci_eq("surface")
        );
        let docs: BTreeSet<String> = this
            .query(&sql, &[json!(surface)])?
            .iter()
            .map(|r| text_of(r, "doc"))
            .collect();
        Ok(docs.into_iter().collect())
    }

    pub(super) fn resolve_clarification(
        this: &dyn Store,
        surface: &str,
        status: &str,
        entity_id: Option<&str>,
        kind: Option<&str>,
        now: &str,
    ) -> Result<()> {
        let d = this.dialect();
        let cid = clarification_id(surface);
        in_transaction(this, || {
            let n = this.execute(
                "UPDATE clarifications SET status=?, entity_id=?, kind=?, resolved_at=? WHERE id=?",
                &[
                    json!(status),
                    json!(entity_id),
                    json!(kind),
                    json!(now),
                    json!(cid),
                ],
            )?;
            if n == 0 {
                let first_doc = this
                    .docs_mentioning(surface)?
                    .into_iter()
                    .next()
                    .unwrap_or_default();
                this.execute(
                    &d.upsert(
                        "clarifications",
                        &[
                            "id",
                            "surface",
                            "first_doc",
                            "status",
                            "entity_id",
                            "kind",
                            "confidence",
                            "resolved_at",
                        ],
                        &["id"],
                    ),
                    &[
                        json!(cid),
                        json!(surface),
                        json!(first_doc),
                        json!(status),
                        json!(entity_id),
                        json!(kind),
                        Value::Null,
                        json!(now),
                    ],
                )?;
            }
            match (status, entity_id, kind) {
                ("alias", Some(e), _) if !e.is_empty() => this.add_alias(e, surface)?,
                ("new_entity", Some(e), Some(k)) if !e.is_empty() && !k.is_empty() => {
                    this.add_entity(e, k, surface, &[surface.to_string()])?;
                }
                ("noise", _, _) => this.add_ignore_surface(surface, now)?,
                _ => {}
            }
            Ok(())
        })
    }

    pub(super) fn add_ignore_surface(this: &dyn Store, surface: &str, created_at: &str) -> Result<()> {
        this.execute(
            &this
                .dialect()
                .insert_ignore("ignore_surfaces", &["surface", "created_at"]),
            &[json!(surface), json!(created_at)],
        )?;
        Ok(())
    }

    pub(super) fn ignore_surfaces_list(this: &dyn Store) -> Result<Vec<String>> {
        Ok(this
            .query("SELECT surface FROM ignore_surfaces ORDER BY surface", &[])?
            .iter()
            .map(|r| text_of(r, "surface"))
            .collect())
    }

    pub(super) fn ensure_eager_schema(this: &dyn Store) -> Result<()> {
        this.execute_batch(include_str!("../sql/poc_commitments.sql"))?;
        this.execute_batch(include_str!("../sql/poc_term_evidence.sql"))?;
        this.execute_batch(include_str!("../sql/poc_external_refs.sql"))?;
        this.ensure_columns(
            "commitments",
            &[
                ("due_basis", "TEXT"),
                ("due_confidence", "TEXT"),
                ("due_end", "TEXT"),
                ("flags", "TEXT"),
            ],
        )?;
        this.ensure_columns(
            "term_evidence",
            &[("definition_form", "TEXT"), ("expansion", "TEXT")],
        )
    }

    pub(super) fn ensure_doc_id_columns(this: &dyn Store) -> Result<()> {
        this.ensure_columns("facts", &[("doc_id", "TEXT")])?;
        this.ensure_columns("staged_facts", &[("doc_id", "TEXT")])?;
        this.execute_batch(include_str!("../sql/poc_doc_id.sql"))
    }

    pub(super) fn ensure_project_columns(this: &dyn Store) -> Result<()> {
        this.ensure_columns(
            "commitments",
            &[("project_entity_id", "TEXT"), ("project_basis", "TEXT")],
        )?;
        this.execute_batch(include_str!("../sql/poc_project.sql"))
    }

    pub(super) fn backfill_doc_ids(
        this: &dyn Store,
        file_to_doc: &std::collections::BTreeMap<String, String>,
    ) -> Result<usize> {
        if this.is_read_only() || !this.has_column("facts", "doc_id")? {
            return Ok(0);
        }
        let mut fmap = file_to_doc.clone();
        if this.has_table("documents")? {
            for r in this.query(
                "SELECT doc_id, file FROM documents WHERE file IS NOT NULL ORDER BY doc_id",
                &[],
            )? {
                if let (Some(d), Some(f)) = (
                    r.get("doc_id").and_then(Value::as_str),
                    r.get("file").and_then(Value::as_str),
                ) {
                    fmap.entry(f.to_string()).or_insert_with(|| d.to_string());
                }
            }
        }
        let mut n = 0;
        for table in ["facts", "staged_facts"] {
            let todo = this.query(
                &format!("SELECT DISTINCT source_doc FROM {table} WHERE doc_id IS NULL ORDER BY source_doc"),
                &[],
            )?;
            for r in todo {
                let Some(sd) = r.get("source_doc").and_then(Value::as_str) else {
                    continue;
                };
                let did = fmap
                    .get(sd)
                    .cloned()
                    .unwrap_or_else(|| sd.strip_suffix(".md").unwrap_or(sd).to_string());
                n += this.execute(
                    &format!("UPDATE {table} SET doc_id=? WHERE source_doc=? AND doc_id IS NULL"),
                    &[Value::from(did), Value::from(sd)],
                )?;
            }
        }
        Ok(n)
    }

    pub(super) fn ensure_stated_columns(this: &dyn Store) -> Result<()> {
        this.ensure_columns("commitments", &[("stated_by", "TEXT"), ("stated_at", "TEXT")])
    }

    pub(super) fn ensure_commitments(this: &dyn Store) -> Result<()> {
        if this.is_read_only() || this.has_column("commitments", "stated_at")? {
            return Ok(());
        }
        this.ensure_eager_schema()?;
        this.ensure_stated_columns()
    }

    pub(super) fn insert_commitment(this: &dyn Store, c: &CommitmentRow) -> Result<bool> {
        let n = this.execute(
            &this.dialect().insert_ignore("commitments", &COMMITMENT_COLS),
            &[
                json!(c.rec_id),
                json!(c.kind),
                json!(c.text),
                json!(c.owner_surface),
                json!(c.owner_entity_id),
                json!(c.subject_surface),
                json!(c.subject_entity_id),
                json!(c.due),
                json!(c.due_raw),
                json!(c.status),
                json!(c.source_doc),
                c.observed_at.clone(),
                json!(c.quote),
                json!(c.extractor_ver),
                json!(c.due_basis),
                json!(c.due_confidence),
                json!(c.due_end),
            ],
        )?;
        Ok(n > 0)
    }

    pub(super) fn set_commitment_flags(this: &dyn Store, rec_id: &str, flags: &str) -> Result<()> {
        this.execute(
            "UPDATE commitments SET flags=? WHERE rec_id=?",
            &[json!(flags), json!(rec_id)],
        )?;
        Ok(())
    }

    pub(super) fn insert_staged_entity(
        this: &dyn Store,
        surface: &str,
        doc: &str,
        type_guess: Option<&str>,
        quote: Option<&str>,
    ) -> Result<()> {
        this.execute(
            &this
                .dialect()
                .insert_ignore("staged_entities", &["surface", "doc", "type_guess", "quote"]),
            &[json!(surface), json!(doc), json!(type_guess), json!(quote)],
        )?;
        Ok(())
    }

    pub(super) fn staged_entities(this: &dyn Store) -> Result<Vec<Row>> {
        this.query(
            "SELECT surface, doc, type_guess, quote FROM staged_entities ORDER BY surface, doc",
            &[],
        )
    }

    pub(super) fn commitments_of_doc(this: &dyn Store, doc: &str) -> Result<Vec<Row>> {
        this.query(
            "SELECT * FROM commitments WHERE source_doc=? ORDER BY rec_id",
            &[json!(doc)],
        )
    }

    pub(super) fn unbound_commitments(this: &dyn Store, side: &str) -> Result<Vec<(String, String)>> {
        let side = if side == "subject" { "subject" } else { "owner" };
        Ok(this
            .query(
                &format!(
                    "SELECT rec_id, {side}_surface AS s FROM commitments WHERE {side}_surface IS NOT NULL AND \
                     {side}_entity_id IS NULL ORDER BY rec_id"
                ),
                &[],
            )?
            .iter()
            .map(|r| (text_of(r, "rec_id"), text_of(r, "s")))
            .collect())
    }

    pub(super) fn bind_commitment(this: &dyn Store, rec_id: &str, side: &str, entity_id: &str) -> Result<()> {
        let side = if side == "subject" { "subject" } else { "owner" };
        this.execute(
            &format!("UPDATE commitments SET {side}_entity_id=? WHERE rec_id=? AND {side}_entity_id IS NULL"),
            &[json!(entity_id), json!(rec_id)],
        )?;
        Ok(())
    }

    pub(super) fn insert_auto_decision(this: &dyn Store, r: &AutoDecisionRow) -> Result<bool> {
        let n = this.execute(
            &this.dialect().insert_ignore(
                "auto_decisions",
                &[
                    "decision_id",
                    "surface_key",
                    "surface",
                    "action",
                    "entity_id",
                    "confidence",
                    "evidence_json",
                    "rule_json",
                    "created_at",
                    "state",
                    "audit_id",
                    "touched_json",
                    "detail",
                ],
            ),
            &[
                json!(r.decision_id),
                json!(r.surface_key),
                json!(r.surface),
                json!(r.action),
                json!(r.entity_id),
                json!(r.confidence),
                json!(py_json_dumps(&r.evidence)),
                json!(py_json_dumps(&r.rule)),
                json!(r.created_at),
                json!(r.state),
                json!(r.audit_id),
                json!(py_json_dumps(&r.touched)),
                json!(r.detail),
            ],
        )?;
        Ok(n > 0)
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn insert_review_audit(
        this: &dyn Store,
        audit_id: &str,
        created_at: &str,
        action: &str,
        surfaces_json: &str,
        answer: &str,
        before_json: &str,
        effects_json: &str,
    ) -> Result<()> {
        if !this
            .query("SELECT 1 FROM review_audit WHERE audit_id=?", &[json!(audit_id)])?
            .is_empty()
        {
            return Ok(());
        }
        let seq = this
            .query("SELECT COALESCE(MAX(seq),0) m FROM review_audit", &[])?
            .first()
            .and_then(|r| row_i64(r, "m"))
            .unwrap_or(0)
            + 1;
        this.execute(
            &this.dialect().insert_ignore(
                "review_audit",
                &[
                    "audit_id",
                    "seq",
                    "created_at",
                    "actor",
                    "source",
                    "action",
                    "surfaces_json",
                    "answer",
                    "before_json",
                    "effects_json",
                    "undone_at",
                ],
            ),
            &[
                json!(audit_id),
                json!(seq),
                json!(created_at),
                json!("auto"),
                json!("auto"),
                json!(action),
                json!(surfaces_json),
                json!(answer),
                json!(before_json),
                json!(effects_json),
                Value::Null,
            ],
        )?;
        Ok(())
    }

    pub(super) fn mark_clarification_auto(
        this: &dyn Store,
        surface: &str,
        entity_id: &str,
        kind: Option<&str>,
        decided_at: &str,
    ) -> Result<()> {
        let cid = clarification_id(surface);
        this.execute(
            &this.dialect().insert_ignore(
                "clarifications",
                &[
                    "id",
                    "surface",
                    "first_doc",
                    "status",
                    "entity_id",
                    "kind",
                    "confidence",
                    "resolved_at",
                ],
            ),
            &[
                json!(cid),
                json!(surface),
                json!(""),
                json!("auto"),
                json!(entity_id),
                json!(kind),
                Value::Null,
                json!(decided_at),
            ],
        )?;
        this.execute(
            "UPDATE clarifications SET status='auto', entity_id=? WHERE id=? AND status='open'",
            &[json!(entity_id), json!(cid)],
        )?;
        Ok(())
    }

    pub(super) fn replay_clarification_answer(
        this: &dyn Store,
        surface: &str,
        status: &str,
        entity_id: Option<&str>,
        kind: Option<&str>,
    ) -> Result<()> {
        let cid = clarification_id(surface);
        this.execute(
            &this.dialect().insert_ignore(
                "clarifications",
                &[
                    "id",
                    "surface",
                    "first_doc",
                    "status",
                    "entity_id",
                    "kind",
                    "confidence",
                    "resolved_at",
                ],
            ),
            &[
                json!(cid),
                json!(surface),
                json!(""),
                json!(status),
                json!(entity_id),
                json!(kind),
                Value::Null,
                json!("replayed"),
            ],
        )?;
        this.execute(
            "UPDATE clarifications SET status=?, entity_id=?, kind=? WHERE id=? AND status<>'auto'",
            &[json!(status), json!(entity_id), json!(kind), json!(cid)],
        )?;
        Ok(())
    }

    pub(super) fn ensure_external_refs(this: &dyn Store) -> Result<()> {
        if this.is_read_only() || this.has_table("entity_external_refs")? {
            return Ok(());
        }
        this.ensure_eager_schema()?;
        this.ensure_stated_columns()
    }

    pub(super) fn external_ref_keys(this: &dyn Store, entity_id: &str) -> Result<BTreeSet<(String, String)>> {
        if !this.has_table("entity_external_refs")? {
            return Ok(BTreeSet::new());
        }
        Ok(this
            .query(
                "SELECT source, ext_id FROM entity_external_refs WHERE entity_id=?",
                &[json!(entity_id)],
            )?
            .iter()
            .map(|r| (text_of(r, "source"), text_of(r, "ext_id")))
            .collect())
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn upsert_external_ref(
        this: &dyn Store,
        entity_id: &str,
        source: &str,
        ext_id: &str,
        url: Option<&str>,
        as_of: Option<&str>,
        fetched_at: &str,
        name: Option<&str>,
        snapshot: Option<&str>,
    ) -> Result<()> {
        this.ensure_external_refs()?;
        this.execute(
            &this.dialect().upsert(
                "entity_external_refs",
                &[
                    "entity_id",
                    "source",
                    "ext_id",
                    "url",
                    "as_of",
                    "fetched_at",
                    "name",
                    "snapshot",
                ],
                &["entity_id", "source", "ext_id"],
            ),
            &[
                json!(entity_id),
                json!(source),
                json!(ext_id),
                json!(url),
                json!(as_of),
                json!(fetched_at),
                json!(name),
                json!(snapshot),
            ],
        )?;
        Ok(())
    }

    pub(super) fn idempotency_get(
        this: &dyn Store,
        operation: &str,
        key: &str,
    ) -> Result<Option<(String, String, String)>> {
        Ok(this
            .query(
                "SELECT request_sha256, result, created_at FROM idempotency_keys WHERE operation=? AND idempotency_key=?",
                &[json!(operation), json!(key)],
            )?
            .first()
            .map(|r| (text_of(r, "request_sha256"), text_of(r, "result"), text_of(r, "created_at"))))
    }

    pub(super) fn idempotency_delete(this: &dyn Store, operation: &str, key: &str) -> Result<()> {
        this.execute(
            "DELETE FROM idempotency_keys WHERE operation=? AND idempotency_key=?",
            &[json!(operation), json!(key)],
        )?;
        Ok(())
    }

    pub(super) fn idempotency_put(
        this: &dyn Store,
        operation: &str,
        key: &str,
        sha: &str,
        result: &str,
        created_at: &str,
    ) -> Result<()> {
        this.execute(
            "INSERT INTO idempotency_keys (idempotency_key, operation, request_sha256, result, created_at) VALUES (?,?,?,?,?)",
            &[json!(key), json!(operation), json!(sha), json!(result), json!(created_at)],
        )?;
        Ok(())
    }

    pub(super) fn idempotency_prune(this: &dyn Store, cutoff: &str) -> Result<usize> {
        let n = this
            .query(
                "SELECT COUNT(*) n FROM idempotency_keys WHERE created_at < ?",
                &[json!(cutoff)],
            )?
            .first()
            .and_then(|r| row_i64(r, "n"))
            .unwrap_or(0);
        this.execute(
            "DELETE FROM idempotency_keys WHERE created_at < ?",
            &[json!(cutoff)],
        )?;
        Ok(usize::try_from(n).unwrap_or(0))
    }
}
