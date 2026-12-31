//! Typed requests and results of the operations the Level-1 dispatcher serves.
//!
//! A request type is named after its operation (`documents.put` -> [`DocumentsPutRequest`]); required properties are plain fields, optional ones
//! `Option<T>` that are left out of the JSON when `None` (the spec rule: a request omits what it does not set), and a writing operation also
//! carries `idempotency_key` and `actor`. Run one with [`crate::ApiExt::run`]:
//!
//! ```
//! # use tks_sdk::{ApiExt, CreateOptions, OpenOptions, Tks};
//! # use tks_sdk::ops::{DocumentsListRequest, DocumentsPutRequest};
//! # let dir = std::env::temp_dir().join(format!("tks-sdk-doc-ops-{}", std::process::id()));
//! # let _ = std::fs::remove_dir_all(&dir);
//! let tks = Tks::create(&dir, &CreateOptions::default(), &OpenOptions::default())?;
//! let put = tks.run(&DocumentsPutRequest {
//!     external_key: "notes/standup.md".into(),
//!     text: "Standup.\n\nPriya owns the sync engine.\n".into(),
//!     date: "2026-12-01".into(),
//!     idempotency_key: Some("put-standup-0001".into()),
//!     ..Default::default()
//! })?;
//! assert!(put.created && put.document.revision == 1);
//! let listed = tks.run(&DocumentsListRequest::default())?;
//! assert_eq!(listed.total, 1);
//! # drop(tks); let _ = std::fs::remove_dir_all(&dir);
//! # Ok::<(), tks_sdk::TksError>(())
//! ```
//!
//! A result type models what the server returns for the properties this SDK knows (every one defaults when absent) and keeps everything else in
//! `extra`, so a server that adds a property never breaks a client. Operations whose result shape is not fixed (the `poc.*` extensions) return
//! [`Reply`], the plain JSON object. `docs/api.md` describes the operations; the drift test of this crate compares the typed
//! request keys with the dispatcher table (`tks_l1::OPS`) and with the spec schemas.

use crate::api::Request;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

/// A result without a fixed shape: the JSON object as the server wrote it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Reply {
    #[serde(flatten)]
    pub fields: Map<String, Value>,
}

/// Who performs a call (spec `ActorRef`; audit only, not authentication). `"ops-bot".into()` is `{id: "ops-bot"}`; the server also
/// reads a plain string as `{id}`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActorRef {
    /// 1..128 characters
    pub id: String,
    /// `human`, `agent`, `script` or `system`
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    /// 1..128 characters: the person the actor works for
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on_behalf_of: Option<String>,
}

impl From<&str> for ActorRef {
    fn from(id: &str) -> Self {
        Self {
            id: id.into(),
            ..Self::default()
        }
    }
}

impl From<String> for ActorRef {
    fn from(id: String) -> Self {
        Self {
            id,
            ..Self::default()
        }
    }
}

macro_rules! requests {
    (read: $($name:ident => $op:literal, $res:ty, [$($rf:ident : $rt:ty),*], [$($of:ident : $ot:ty),*];)*) => {$(
        #[doc = concat!("Request of `", $op, "` (read-only).")]
        #[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
        pub struct $name {
            $(pub $rf: $rt,)*
            $(#[serde(default, skip_serializing_if = "Option::is_none")] pub $of: Option<$ot>,)*
        }
        impl Request for $name {
            const OPERATION: &'static str = $op;
            const REQUIRED: &'static [&'static str] = &[$(stringify!($rf)),*];
            const OPTIONAL: &'static [&'static str] = &[$(stringify!($of)),*];
            const WRITES: bool = false;
            type Result = $res;
        }
    )*};
    (write: $($name:ident => $op:literal, $res:ty, [$($rf:ident : $rt:ty),*], [$($of:ident : $ot:ty),*];)*) => {$(
        #[doc = concat!("Request of `", $op, "` (writes: give an `idempotency_key`).")]
        #[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
        pub struct $name {
            $(pub $rf: $rt,)*
            $(#[serde(default, skip_serializing_if = "Option::is_none")] pub $of: Option<$ot>,)*
            /// 8..128 characters of `[A-Za-z0-9._:-]`; a retry with the same key and request replays the stored result
            #[serde(default, skip_serializing_if = "Option::is_none")]
            pub idempotency_key: Option<String>,
            /// who performs the call (D25): recorded in the receipt and as the actor of the registry events it writes; not part of
            /// the request an idempotency key is checked against
            #[serde(default, skip_serializing_if = "Option::is_none")]
            pub actor: Option<ActorRef>,
        }
        impl Request for $name {
            const OPERATION: &'static str = $op;
            const REQUIRED: &'static [&'static str] = &[$(stringify!($rf)),*];
            const OPTIONAL: &'static [&'static str] = &[$(stringify!($of)),*];
            const WRITES: bool = true;
            type Result = $res;
        }
    )*};
}

macro_rules! result {
    ($($(#[$doc:meta])* $name:ident { $($(#[$fdoc:meta])* $f:ident : $t:ty),* $(,)? })*) => {$(
        $(#[$doc])*
        #[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
        pub struct $name {
            $($(#[$fdoc])* #[serde(default)] pub $f: $t,)*
            /// properties this SDK does not model
            #[serde(flatten)]
            pub extra: Map<String, Value>,
        }
        impl $name {
            /// The JSON property names this type models (the drift test compares them with the spec schema).
            pub const FIELDS: &'static [&'static str] = &[$(stringify!($f)),*];
        }
    )*};
}

result! {
    /// `workspace.capabilities`: what the server offers. Call first.
    Capabilities { spec_version: String, supported_majors: Vec<u32>, storage_schema_version: Option<i64>, ontology_version: Option<u32>,
        implementation: Option<String>, operations: Vec<String>, poc_shaped: Vec<String>, extensions: Vec<String>, work_item_kinds: Value, limits: Value }
    /// `workspace.stats`: counts (the facade shape).
    Stats { facts: i64, staged: i64, entities: i64, pending: i64, contested: i64 }
    /// The receipt of a keyed call: `replayed` is true when the stored result of an earlier call with the same key came back; `actor`
    /// is who the effect was recorded for (the first call's actor, also on a replay), when the call named one.
    Receipt { idempotency_key: String, replayed: bool, audit_id: Option<String>, at: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")] actor: Option<ActorRef> }
    /// A document as `documents.*` describe it.
    Document { doc_id: String, external_key: Option<String>, fidelity: Option<String>, date: Option<String>, title: Option<String>,
        flags: Vec<String>, possible_hr: bool, revision: i64, state: String }
    DocumentsPutResult { document: Document, created: bool, revision_changed: Option<bool>, chunks: Option<i64>, revision_diff: Value, receipt: Option<Receipt> }
    DocumentsGetResult { document: Document, revision: i64, text: Option<String>, chunks: Value }
    DocumentsRevisionsResult { doc_id: String, external_key: Option<String>, current_revision: i64, revisions: Vec<Value> }
    DocumentsListResult { items: Vec<Value>, total: i64, limit_applied: i64, offset: i64, truncated: bool, next_cursor: Option<String> }
    DocumentsFlagResult { document: Document, receipt: Option<Receipt> }
    /// A lease on a work item.
    Lease { lease_id: String, work_item_id: String, worker_id: String, acquired_at: Option<String>, expires_at: String, heartbeat_at: Option<String>, extensions: i64 }
    /// The rendered prompt of a work item (document text only inside `untrusted_spans`).
    Prompt { text: String, chars: i64, estimated_tokens: i64, untrusted_spans: Value }
    /// One unit of work for a model.
    WorkItem { work_item_id: String, kind: String, state: String, doc_id: Option<String>, attempts: i64, max_attempts: i64, priority: Option<i64>,
        template_id: Option<String>, template_version: Option<i64>, step_token: Option<String>, inputs: Value, prompt: Option<Prompt>,
        response_schema: Value, depends_on: Vec<String>, created_at: Option<String>, lease: Option<Lease> }
    TasksPlanResult { created: i64, existing: i64, by_kind: Value, work_item_ids: Vec<String>, receipt: Option<Receipt> }
    TasksGetResult { work_item: WorkItem }
    TasksNextResult { items: Vec<WorkItem>, empty_reason: Option<String>, receipt: Option<Receipt> }
    TasksHeartbeatResult { lease: Lease, receipt: Option<Receipt> }
    /// The verdict on an answer: `accepted`, or `issues` with fix hints (the attempt is counted, the lease is kept).
    TasksSubmitResult { work_item_id: String, accepted: bool, state: String, attempts_used: i64, attempts_left: i64, issues: Vec<Value>,
        warnings: Vec<Value>, effects: Value, next_work_item_ids: Vec<String>, receipt: Option<Receipt> }
    TasksReleaseResult { work_item_id: String, state: String, attempts: i64, receipt: Option<Receipt> }
    TasksStatusResult { documents: Vec<Value>, attention: Vec<Value> }
    TasksReconcileResult { documents_reconciled: i64, facts_stored: i64, facts_staged: i64, records_stored: i64, records_merged: i64, derived_facts: i64,
        clarifications_opened: i64, complete: Value, issues: Vec<Value>, receipt: Option<Receipt> }
    /// `facts.ask`: `status` is `RESOLVED`, `CONTESTED`, `DECOMPOSED`, `SET`, `ONLY_EVIDENCE`, `NO_EVIDENCE` or `AMBIGUOUS_SUBJECT`; the answer proper
    /// (`answer`, `members`, `sides`, ...) is in `extra`.
    AskResult { status: String, slot: Option<String>, confirmed: bool, subject_resolution: Value, unconfirmed: Vec<Value>, values: Vec<Value> }
    QueryResult { query: String, predicate: Option<String>, include_unconfirmed: bool, include_weak: bool, entities: Vec<Value>, facts: Vec<Value>,
        commitments: Vec<Value>, counts: Value, truncated: bool }
    SearchResult { query: String, parsed: Value, r#match: String, relaxed: bool, total: i64, total_complete: i64, limit_applied: i64, offset: i64,
        truncated: bool, rows: Vec<Value>, index: Value }
    CommitmentsQueryResult { commitments: Vec<Value>, groups: Value, total: i64, limit_applied: i64, offset: i64, truncated: bool, next_cursor: Option<String>,
        counts: Value, order: Option<String> }
    QueueResult { items: Vec<Value>, next_cursor: Option<String>, totals: Value }
    PackResult { questions: Vec<Value>, index: Value }
    PendingResult { items: Vec<Value> }
    HarvestResult { surfaces: Vec<Value> }
    PruneResult { pruned: i64 }
    PromoteResult { promoted: Value, rejected: Value, still_open: Value }
}

/// One entry of the request catalogue.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Entry {
    pub operation: &'static str,
    pub required: &'static [&'static str],
    pub optional: &'static [&'static str],
    pub writes: bool,
}

fn entry<R: Request>() -> Entry {
    Entry {
        operation: R::OPERATION,
        required: R::REQUIRED,
        optional: R::OPTIONAL,
        writes: R::WRITES,
    }
}

#[path = "generated.rs"]
mod generated;
pub use generated::*;
