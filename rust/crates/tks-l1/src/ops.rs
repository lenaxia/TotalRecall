//! The operation table and the handlers.

use crate::error::OpError;
use serde_json::{Map, Value, json};
use tks_core::ErrorCode;
use tks_engine::facade::{FacadeError, Tks};
use tks_engine::read::{Retriever, documents_list, provenance_of};
use tks_engine::retrieve::QueryArgs;
use tks_ontology::ONTOLOGY_VERSION;
use tks_tasks::PassConfig;
use tks_tasks::facade::{TasksFacade, receipt_json};
use tks_triage::bulk::{ApplyOpts, PageOpts};

pub const SPEC_VERSION: &str = "1.0.0-draft.1";

/// `spec` = the request keys of the spec schema; `poc` = the facade's own shapes (`docs/SPEC_GAPS.md`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shape {
    Spec,
    Poc,
}

/// One operation: its name, required and optional request keys, whether it writes, its shape, and the port package whose engine it
/// still waits for (`None` = served).
#[derive(Debug, Clone, Copy)]
pub struct OpDef {
    pub name: &'static str,
    pub required: &'static [&'static str],
    pub optional: &'static [&'static str],
    pub mutating: bool,
    pub shape: Shape,
    pub pending: Option<&'static str>,
}

const fn op(
    name: &'static str,
    required: &'static [&'static str],
    optional: &'static [&'static str],
    mutating: bool,
    shape: Shape,
    pending: Option<&'static str>,
) -> OpDef {
    OpDef {
        name,
        required,
        optional,
        mutating,
        shape,
        pending,
    }
}

/// The definition of `operation`, or `None` when the reference does not serve it either (`UNSUPPORTED`).
#[must_use]
pub fn op_def(operation: &str) -> Option<&'static OpDef> {
    OPS.iter().find(|o| o.name == operation)
}

use Shape::{Poc, Spec};
use tks_core::SortDyn;

/// Every operation of the reference dispatcher (`tks/l1_ops.py` `OPS`), in its order, with the same request keys (`idempotency_key` and
/// `actor` are added to every mutating operation by the dispatcher). An operation whose `pending` names a port package is validated
/// exactly like the reference and then answers `UNSUPPORTED` with `details.pending`, until that package's engine lands.
pub static OPS: &[OpDef] = &[
    op("workspace.capabilities", &[], &[], false, Spec, None),
    op("workspace.stats", &[], &[], false, Poc, None),
    op(
        "documents.put",
        &["external_key", "text", "date"],
        &["fidelity", "title", "flags", "doc_id", "revision"],
        true,
        Spec,
        None,
    ),
    op(
        "documents.get",
        &["doc_id"],
        &["include_text", "include_chunks", "revision"],
        false,
        Spec,
        None,
    ),
    op(
        "documents.revisions",
        &["doc_id"],
        &["include_text"],
        false,
        Spec,
        None,
    ),
    op(
        "documents.list",
        &[],
        &[
            "title",
            "date_from",
            "date_to",
            "kind",
            "fidelity",
            "source_type",
            "possible_hr",
            "flags_any",
            "with_rows",
            "state",
            "limit",
            "cursor",
            "offset",
        ],
        false,
        Spec,
        None,
    ),
    op(
        "documents.flag",
        &["doc_id"],
        &["add", "remove"],
        true,
        Spec,
        None,
    ),
    op(
        "tasks.plan",
        &[],
        &["doc_ids", "kinds", "priority"],
        true,
        Spec,
        None,
    ),
    op(
        "tasks.get",
        &["work_item_id"],
        &["include_prompt"],
        false,
        Spec,
        None,
    ),
    op(
        "tasks.next",
        &["worker"],
        &[
            "kinds",
            "doc_id",
            "doc_ids",
            "exclude_doc_ids",
            "max_items",
            "lease_seconds",
            "guide_version",
            "reclaim_own",
        ],
        true,
        Spec,
        None,
    ),
    op(
        "tasks.heartbeat",
        &["work_item_id", "lease_id"],
        &["extend_seconds"],
        true,
        Spec,
        None,
    ),
    op(
        "tasks.submit",
        &["work_item_id", "lease_id", "response"],
        &["step_token", "guide_version"],
        true,
        Spec,
        None,
    ),
    op(
        "tasks.release",
        &["work_item_id", "lease_id", "reason"],
        &["note"],
        true,
        Spec,
        None,
    ),
    op("tasks.requeue", &["work_item_id"], &[], true, Spec, None),
    op("tasks.status", &[], &["doc_id", "doc_ids"], false, Spec, None),
    op(
        "tasks.reconcile",
        &[],
        &["doc_ids", "derive", "auto_promote", "dry_run"],
        true,
        Spec,
        None,
    ),
    op(
        "facts.ask",
        &["subject", "predicate"],
        &[
            "as_of",
            "via_object",
            "include_unconfirmed",
            "include_weak",
            "doc",
            "compact",
            "include_history",
            "revision",
        ],
        false,
        Poc,
        None,
    ),
    op(
        "facts.query",
        &["text"],
        &[
            "predicate",
            "include_unconfirmed",
            "include_weak",
            "doc",
            "limit",
            "include",
            "compact",
            "include_history",
        ],
        false,
        Poc,
        None,
    ),
    op(
        "facts.search",
        &["text"],
        &[
            "kind",
            "since",
            "until",
            "doc",
            "owner",
            "stated_by",
            "status",
            "unconfirmed",
            "predicate",
            "possible_hr",
            "match",
            "limit",
            "offset",
            "detail",
            "include_weak",
            "compact",
            "include_history",
        ],
        false,
        Spec,
        None,
    ),
    op(
        "commitments.query",
        &[],
        &[
            "text",
            "kind",
            "status",
            "owner",
            "stated_by",
            "subject",
            "for_person",
            "unresolved_owner",
            "has_owner",
            "has_due",
            "due_after",
            "due_before",
            "overdue",
            "as_of",
            "since",
            "until",
            "doc_id",
            "doc",
            "include_unconfirmed",
            "include_weak",
            "order",
            "group_by",
            "with_rows",
            "limit",
            "offset",
            "cursor",
            "compact",
            "include_history",
        ],
        false,
        Spec,
        None,
    ),
    op(
        "commitments.asks",
        &[],
        &[
            "person",
            "as_of",
            "include_done",
            "include_stale",
            "include_own",
            "include_involved",
            "include_lapsed",
            "include_waiting",
            "text",
            "limit",
            "cursor",
            "max_bytes",
        ],
        false,
        Spec,
        None,
    ),
    op(
        "entities.get",
        &[],
        &[
            "entity_id",
            "surface",
            "as_of",
            "include_unconfirmed",
            "limits",
            "compact",
            "doc",
            "revision",
        ],
        false,
        Poc,
        None,
    ),
    op(
        "entities.search",
        &["text"],
        &["types", "limit", "include_weak"],
        false,
        Poc,
        None,
    ),
    op(
        "facts.timeline",
        &["text"],
        &[
            "docs",
            "per_doc",
            "include_unconfirmed",
            "since",
            "until",
            "compact",
            "as_of",
            "history",
        ],
        false,
        Poc,
        None,
    ),
    op(
        "facts.history",
        &[],
        &[
            "view",
            "text",
            "predicate",
            "as_of",
            "since",
            "until",
            "doc",
            "revision",
            "only_changed",
            "include_unconfirmed",
            "limit",
            "offset",
        ],
        false,
        Spec,
        None,
    ),
    op(
        "documents.diff",
        &["doc_id"],
        &["from_rev", "to_rev", "include_rows", "max_sections", "offset"],
        false,
        Spec,
        None,
    ),
    op(
        "graph.neighbourhood",
        &["entity"],
        &[
            "depth",
            "kinds",
            "include_staged",
            "mentions",
            "as_of",
            "max_nodes",
        ],
        false,
        Poc,
        None,
    ),
    op(
        "graph.path",
        &["source", "target"],
        &["max_hops", "include_staged", "mentions", "k", "as_of"],
        false,
        Poc,
        None,
    ),
    op(
        "graph.export",
        &[],
        &["format", "include_staged", "mentions", "as_of"],
        false,
        Poc,
        None,
    ),
    op(
        "clarifications.queue",
        &[],
        &["kind", "min_docs", "limit", "offset"],
        false,
        Poc,
        None,
    ),
    op(
        "clarifications.pack",
        &[],
        &["kind", "min_docs", "limit", "offset"],
        false,
        Spec,
        None,
    ),
    op(
        "clarifications.apply_pack",
        &["index", "answers"],
        &["dry_run"],
        true,
        Spec,
        None,
    ),
    op("facts.dismiss", &["claim_key", "reason"], &[], true, Poc, None),
    op("facts.restore", &["claim_key"], &["reason"], true, Poc, None),
    op(
        "entities.retype",
        &["entity_id", "new_type"],
        &[],
        true,
        Poc,
        None,
    ),
    op(
        "clarifications.undo",
        &[],
        &["decision_id", "last"],
        true,
        Poc,
        None,
    ),
    op(
        "auto.run",
        &[],
        &["dry_run", "doc_ids", "min_confidence", "full"],
        true,
        Poc,
        None,
    ),
    op("auto.revert", &["decision_id", "reason"], &[], true, Poc, None),
    op(
        "entities.split",
        &["entity_id", "new_entity_id", "name", "type", "aliases", "reason"],
        &["evidence", "dry_run", "allow_unspecific"],
        true,
        Poc,
        None,
    ),
    op(
        "entities.alias_remove",
        &["entity_id", "aliases", "reason"],
        &["dry_run"],
        true,
        Poc,
        None,
    ),
    op("registry.undo", &["event_id"], &["force"], true, Poc, None),
    op(
        "registry.events",
        &[],
        &["status", "entity_id", "include_reverted", "limit", "offset"],
        false,
        Poc,
        None,
    ),
    op(
        "poc.ingest_doc",
        &["text", "source", "date"],
        &["doc_id", "doc_type"],
        true,
        Poc,
        None,
    ),
    op(
        "poc.apply_response",
        &["doc_id", "response"],
        &[],
        true,
        Poc,
        None,
    ),
    op("poc.pending", &[], &[], false, Poc, None),
    op(
        "poc.resolve_clarification",
        &["surface", "action"],
        &[],
        true,
        Poc,
        None,
    ),
    op("poc.answer_group", &["members", "answer"], &[], true, Poc, None),
    op("poc.harvest", &[], &[], false, Poc, None),
    op("poc.prune_idempotency", &[], &["days"], true, Poc, None),
    op("poc.promote", &[], &[], true, Poc, None),
];

/// `^[A-Za-z0-9._:-]{8,128}$`
fn key_ok(k: &str) -> bool {
    (8..=128).contains(&k.len())
        && k.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b':' | b'-'))
}

type Res<T> = Result<T, OpError>;

/// What every process that serves the dispatcher needs before its first call: the process hooks (`hooks::install`: auto-promotion,
/// provenance, package b's commitment hooks; once) and the owner policy of this workspace (`poc.owner`, `poc.owner_roles`), keyed by its database.
pub fn register(tks: &Tks) {
    crate::hooks::install();
    tks_asks::register_owner_policy(
        tks_store::Store::path(&tks.store),
        tks_asks::OwnerPolicy {
            owner: tks.ws.policies.owner.clone(),
            owner_roles: tks.ws.policies.owner_roles.clone(),
        },
    );
}

/// `call(op, args)` over one workspace handle: the engine facade plus the work-item configuration.
#[derive(Debug)]
pub struct Dispatcher {
    pub tks: Tks,
    /// chunk sizes and the relations step of the work-item operations
    pub passes_cfg: PassConfig,
    /// a mutating operation without `idempotency_key` is `INVALID_REQUEST` (off for the legacy scenarios)
    pub require_keys: bool,
}

impl Dispatcher {
    #[must_use]
    pub fn new(tks: Tks, passes_cfg: PassConfig, require_keys: bool) -> Self {
        Self {
            tks,
            passes_cfg,
            require_keys,
        }
    }

    /// One operation. `args` is the request object (`null` = `{}`).
    pub fn call(&mut self, operation: &str, args: &Value) -> Res<Value> {
        call_on(
            &mut self.tks,
            &self.passes_cfg,
            self.require_keys,
            operation,
            args,
        )
    }
}

/// [`Dispatcher::call`] over a borrowed facade (the scenario executor owns its handles).
pub fn call_on(
    tks: &mut Tks,
    cfg: &PassConfig,
    require_keys: bool,
    operation: &str,
    args: &Value,
) -> Res<Value> {
    register(tks);
    // D24 (API-I6): a result carries only THIS call's receipt
    tks.last_receipt = None;
    let Some(d) = op_def(operation) else {
        return Err(OpError::new(
            ErrorCode::Unsupported,
            format!("operation {operation:?} is not implemented by this server"),
        )
        .with_detail("operation", json!(operation)));
    };
    let empty = Map::new();
    let raw: &Map<String, Value> = match args {
        Value::Null => &empty,
        Value::Object(m) => m,
        _ => return Err(OpError::bad("the request must be a JSON object", "")),
    };
    // D25, D26: the request rules every operation shares (null = absent, one limit rule, `actor` as an ActorRef), and every refusal
    // names its key in `details.path`
    let r = call_checked(tks, cfg, require_keys, d, operation, raw);
    r.map_err(|mut e| {
        crate::rules::name_the_key(&mut e, d);
        e
    })
}

fn call_checked(
    tks: &mut Tks,
    cfg: &PassConfig,
    require_keys: bool,
    d: &'static OpDef,
    operation: &str,
    raw: &Map<String, Value>,
) -> Res<Value> {
    let mutating_keys: &[&str] = if d.mutating {
        &["idempotency_key", "actor"]
    } else {
        &[]
    };
    let mut unknown: Vec<&String> = raw
        .keys()
        .filter(|k| {
            !d.required.contains(&k.as_str())
                && !d.optional.contains(&k.as_str())
                && !mutating_keys.contains(&k.as_str())
        })
        .collect();
    unknown.sort_dyn();
    if let Some(first) = unknown.first() {
        let list: Vec<&str> = unknown.iter().map(|s| s.as_str()).collect();
        return Err(
            OpError::bad(format!("unknown request key(s): {}", list.join(", ")), first)
                .with_detail("unknown", json!(list)),
        );
    }
    let checked = crate::rules::apply(d, raw)?;
    let a = &checked;
    for k in d.required {
        if a.get(*k).is_none_or(Value::is_null) {
            return Err(OpError::bad(format!("missing required key {k:?}"), k));
        }
    }
    let key = a.get("idempotency_key").filter(|v| !v.is_null());
    if d.mutating && require_keys && key.is_none() {
        return Err(OpError::bad(
            "a mutating operation needs an idempotency_key",
            "idempotency_key",
        ));
    }
    if let Some(k) = key
        && !k.as_str().is_some_and(key_ok)
    {
        return Err(OpError::bad(
            "idempotency_key must be 8..128 characters of [A-Za-z0-9._:-]",
            "idempotency_key",
        ));
    }
    if d.mutating && tks.readonly {
        return Err(OpError::new(
            ErrorCode::ReadOnly,
            format!("the workspace is read-only; {operation} is a write"),
        ));
    }
    if let Some(pkg) = d.pending {
        return Err(OpError::new(
            ErrorCode::Unsupported,
            format!("operation {operation:?} is not implemented yet by the Rust server (port package {pkg})"),
        )
        .with_detail("operation", json!(operation))
        .with_detail("pending", json!(pkg)));
    }
    // a write that changes what the read views are built from: from its start to the end of the cache refresh, readers answer from
    // the caches as they were before it, and the first read after it is fresh (`Dispatcher.call`, IS-7)
    let reads = d.mutating && !crate::refresh::NO_READ_EFFECT.contains(&operation) && !tks.readonly;
    let _mark = reads.then(|| crate::refresh::start(&tks.ws));
    // D25: the actor is recorded for the call: in the receipt of every keyed write (stored with the key, not hashed) and as the actor
    // of the registry events it writes
    let actor = a.get("actor").cloned();
    let ws_actor = (tks_store::Store::actor(&tks.store), tks.ws.actor.clone());
    if let Some(id) = actor.as_ref().and_then(|v| v.get("id")).and_then(Value::as_str) {
        tks.store.set_actor(Some(id.to_string()));
        tks.ws.actor = Some(id.to_string());
    }
    let mut ctx = Ctx { tks, cfg, a };
    let r = tks_workspace::idempotency::with_call_actor(actor.clone(), || handle(d, &mut ctx));
    if actor.is_some() {
        tks.store.set_actor(ws_actor.0);
        tks.ws.actor = ws_actor.1;
    }
    if reads
        && let Ok(v) = &r
        && !v
            .pointer("/receipt/replayed")
            .and_then(Value::as_bool)
            .unwrap_or(false)
    {
        tks_incremental::refresh_read_caches(&tks.store);
    }
    r
}

/// What a handler sees: the facade, the work-item configuration and the (already checked) request.
struct Ctx<'a> {
    tks: &'a mut Tks,
    cfg: &'a PassConfig,
    a: &'a Map<String, Value>,
}

impl Ctx<'_> {
    fn text(&self, k: &str) -> Option<&str> {
        self.a.get(k).and_then(Value::as_str)
    }

    fn req_text(&self, k: &str) -> Res<&str> {
        self.text(k)
            .ok_or_else(|| OpError::bad(format!("{k} must be a string"), k))
    }

    fn flag(&self, k: &str, default: bool) -> bool {
        match self.a.get(k) {
            None | Some(Value::Null) => default,
            Some(v) => crate_truthy(v),
        }
    }

    fn int(&self, k: &str) -> Res<Option<i64>> {
        match self.a.get(k) {
            None | Some(Value::Null) => Ok(None),
            Some(v) => v
                .as_i64()
                .map(Some)
                .ok_or_else(|| OpError::bad(format!("{k} must be an integer"), k)),
        }
    }

    fn key(&self) -> Option<&str> {
        self.text("idempotency_key")
    }

    fn strings(&self, k: &str) -> Res<Option<Vec<String>>> {
        match self.a.get(k) {
            None | Some(Value::Null) => Ok(None),
            Some(Value::Array(xs)) => xs
                .iter()
                .map(|x| {
                    x.as_str()
                        .map(str::to_string)
                        .ok_or_else(|| OpError::bad(format!("{k} must be a list of strings"), k))
                })
                .collect::<Res<Vec<_>>>()
                .map(Some),
            Some(_) => Err(OpError::bad(format!("{k} must be a list of strings"), k)),
        }
    }

    /// Attach the spec `receipt` of a keyed facade call (`Dispatcher.keyed`): only when this call was keyed, and only its own (D24).
    fn keyed(&self, mut result: Value) -> Value {
        if let Some(k) = self.key()
            && let (Some(rc), Some(m)) = (&self.tks.last_receipt, result.as_object_mut())
            && rc.idempotency_key == k
        {
            m.insert("receipt".into(), receipt_json(rc));
        }
        result
    }
}

/// D25: the `id` of the request's `actor` (already an `ActorRef`, [`crate::rules::apply`]).
fn actor_id(a: &Map<String, Value>) -> Option<&str> {
    a.get("actor").and_then(|v| v.get("id")).and_then(Value::as_str)
}

/// `bool(a.get(k))`
fn truthy_key(a: &Map<String, Value>, k: &str) -> bool {
    a.get(k).is_some_and(crate_truthy)
}

/// Python truthiness of a request flag.
fn crate_truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().is_some_and(|x| x != 0.0),
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
    }
}

fn fac(e: FacadeError) -> OpError {
    e.into()
}

fn core(e: tks_core::Error) -> OpError {
    e.into()
}

/// `Tks::keyed_op` for a closure that fails with a `tks_core::Error`: the facade error keeps only a kind and a message, so the error itself
/// (its `details`) is carried out of the closure on the side and mapped by [`core`].
fn keyed_core(
    tks: &mut Tks,
    operation: &str,
    key: Option<&str>,
    req: &Value,
    f: impl FnOnce(&Tks) -> Result<Value, tks_core::Error>,
) -> Res<Value> {
    keyed_core_atomic(tks, operation, key, req, false, f)
}

/// [`keyed_core`] with the facade's `atomic` flag.
fn keyed_core_atomic(
    tks: &mut Tks,
    operation: &str,
    key: Option<&str>,
    req: &Value,
    atomic: bool,
    f: impl FnOnce(&Tks) -> Result<Value, tks_core::Error>,
) -> Res<Value> {
    let mut slot: Option<tks_core::Error> = None;
    let r = tks.keyed_op(operation, key, req, atomic, |me| match f(me) {
        Ok(v) => Ok(v),
        Err(e) => {
            slot = Some(e.clone());
            Err(e.into())
        }
    });
    match r {
        Ok(v) => Ok(v),
        Err(fe) => Err(slot.map_or_else(|| fac(fe), core)),
    }
}

/// An operation of port package c (`tks_review::ops`): keyed as the facade keys it ([`tks_review::ops::keyed`]).
fn pkg_c(c: &mut Ctx<'_>, name: &str, f: tks_review::ops::Op) -> Res<Value> {
    let a = c.a.clone();
    let r = match tks_review::ops::keyed(name, &a) {
        None => f(&c.tks.store, &c.tks.ws, &a).map_err(core)?,
        Some((op, req, atomic)) => {
            let key = c.key().map(str::to_string);
            keyed_core_atomic(c.tks, op, key.as_deref(), &req, atomic, |me| {
                f(&me.store, &me.ws, &a)
            })?
        }
    };
    Ok(if name == "registry.events" { r } else { c.keyed(r) })
}

#[allow(clippy::too_many_lines)] // one match over the operation table
fn handle(d: &OpDef, c: &mut Ctx<'_>) -> Res<Value> {
    // WP3-2: a provisional id where a fact subject goes is refused (never matched as text), by the one resolver
    let names_anchor = tks_anchors::read::FACT_SUBJECT_ARGS
        .iter()
        .filter(|(o, _)| *o == d.name)
        .flat_map(|(_, ks)| ks.iter())
        .any(|k| {
            c.a.get(*k)
                .and_then(Value::as_str)
                .is_some_and(|v| v.trim().starts_with(tks_anchors::read::ID_PREFIX))
        });
    if names_anchor {
        let prov = provenance_of(&c.tks.store).map_err(core_store)?;
        let rt = Retriever::new(&c.tks.store, Some(&c.tks.ws.corpus_dir), &prov).map_err(core_store)?;
        if let Some(e) = tks_anchors::read::refuse_fact_subject(
            d.name,
            c.tks.ws.root.as_deref(),
            &c.tks.ws.corpus_dir,
            c.a,
            &rt,
        ) {
            return Err(core(e));
        }
    }
    match d.name {
        "workspace.capabilities" => Ok(capabilities()),
        "workspace.stats" => c.tks.stats().map_err(fac),
        "documents.put" => documents_put(c),
        "documents.get" => documents_get(c),
        "documents.revisions" => documents_revisions(c),
        "documents.flag" => documents_flag(c),
        "documents.list" => {
            let prov = provenance_of(&c.tks.store).map_err(core_store)?;
            let rt = Retriever::new(&c.tks.store, Some(&c.tks.ws.corpus_dir), &prov).map_err(core_store)?;
            documents_list(&rt.catalog, &Value::Object(c.a.clone())).map_err(core_store)
        }
        "tasks.plan" => {
            let (docs, kinds) = (c.strings("doc_ids")?, c.strings("kinds")?);
            tasks(c)
                .plan(docs.as_deref(), kinds.as_deref(), c.key())
                .map_err(core)
        }
        "tasks.get" => tasks(c)
            .get(c.req_text("work_item_id")?, c.flag("include_prompt", false))
            .map_err(core),
        "tasks.next" => {
            if c.a.get("doc_id").is_some_and(|v| !v.is_null())
                && c.a.get("doc_ids").is_some_and(|v| !v.is_null())
            {
                return Err(OpError::bad("give doc_id or doc_ids, not both", "doc_ids"));
            }
            let kinds = c.strings("kinds")?;
            let (doc_ids, exclude) = (
                id_list(c, "doc_ids")?,
                id_list(c, "exclude_doc_ids")?.unwrap_or_default(),
            );
            let worker = c.a.get("worker").cloned().unwrap_or(Value::Null);
            let max_items = c.int("max_items")?.filter(|n| *n != 0).unwrap_or(1);
            // phase 1 (no write lock in the reference): the documents that have a step to serve, unless one document is named or the
            // key already has a receipt (a replay answers from it)
            let replay = c.key().is_some_and(|k| {
                tks_store::Store::idempotency_get(&c.tks.store, "tasks.next", k)
                    .ok()
                    .flatten()
                    .is_some()
            });
            let prescan = if c.text("doc_id").is_none() && !replay {
                Some(
                    tasks(c)
                        .serveable(kinds.as_deref(), doc_ids.as_deref(), &exclude)
                        .map_err(core)?,
                )
            } else {
                None
            };
            let opts = tks_tasks::tasks::NextOpts {
                doc_ids,
                exclude_doc_ids: exclude,
                prescan,
                reclaim_own: c.flag("reclaim_own", false),
            };
            tasks(c)
                .next_with(
                    &worker,
                    kinds.as_deref(),
                    c.text("doc_id"),
                    max_items,
                    c.int("lease_seconds")?,
                    &opts,
                    c.key(),
                )
                .map_err(core)
        }
        "tasks.heartbeat" => tasks(c)
            .heartbeat(
                c.req_text("work_item_id")?,
                c.req_text("lease_id")?,
                c.int("extend_seconds")?,
                c.key(),
            )
            .map_err(core),
        "tasks.submit" => {
            let tok = match c.a.get("step_token").filter(|v| !v.is_null()) {
                None => None,
                Some(Value::String(t))
                    if t.len() == 8
                        && t.bytes()
                            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)) =>
                {
                    Some(t.as_str())
                }
                Some(_) => {
                    return Err(OpError::bad(
                        "step_token must be 8 lower-case hex characters (the step_token of the work item)",
                        "step_token",
                    ));
                }
            };
            // `actor.id`: who wrote the answer when it is not the lease holder (the independent-review check compares it)
            let answered_by = match c.a.get("actor").filter(|v| !v.is_null()) {
                None => None,
                Some(Value::Object(m)) => match m.get("id") {
                    Some(Value::String(id)) if (1..=128).contains(&id.chars().count()) => Some(id.as_str()),
                    _ => {
                        return Err(OpError::bad(
                            "actor must be an object with an id of 1..128 characters",
                            "actor.id",
                        ));
                    }
                },
                Some(_) => {
                    return Err(OpError::bad(
                        "actor must be an object with an id of 1..128 characters",
                        "actor.id",
                    ));
                }
            };
            let response = c.a.get("response").unwrap_or(&Value::Null);
            tasks(c)
                .submit_as(
                    c.req_text("work_item_id")?,
                    c.req_text("lease_id")?,
                    response,
                    c.key(),
                    None,
                    tok,
                    answered_by,
                )
                .map_err(core)
        }
        "tasks.release" => {
            let reason = c.req_text("reason")?;
            if ![
                "cannot_do",
                "too_large",
                "privacy_block",
                "error",
                "cancelled_by_user",
            ]
            .contains(&reason)
            {
                return Err(OpError::bad(
                    "reason must be cannot_do|too_large|privacy_block|error|cancelled_by_user",
                    "reason",
                ));
            }
            tasks(c)
                .release(
                    c.req_text("work_item_id")?,
                    c.req_text("lease_id")?,
                    reason,
                    c.text("note"),
                    c.key(),
                )
                .map_err(core)
        }
        "tasks.requeue" => tasks(c)
            .requeue(c.req_text("work_item_id")?, c.key())
            .map_err(core),
        "tasks.status" => {
            if c.a.get("doc_id").is_some_and(|v| !v.is_null())
                && c.a.get("doc_ids").is_some_and(|v| !v.is_null())
            {
                return Err(OpError::bad("give doc_id or doc_ids, not both", "doc_ids"));
            }
            let ids = id_list(c, "doc_ids")?;
            let f = tasks(c);
            tks_tasks::tasks::Tasks::new(&c.tks.store, &c.tks.ws, f.cfg.clone())
                .and_then(|t| t.status_with(c.text("doc_id"), ids.as_deref()))
                .map_err(core)
        }
        "tasks.reconcile" => tasks_reconcile(c),
        "facts.ask" => {
            let prov = provenance_of(&c.tks.store).map_err(core_store)?;
            let rt = Retriever::new(&c.tks.store, Some(&c.tks.ws.corpus_dir), &prov).map_err(core_store)?;
            // RAS-4: a value of a flagged document says so (DECISIONS CT-6)
            let mut v = tks_history::facts_ask(&rt, c.a).map_err(core)?;
            tks_engine::read::mark_doc_flags(&rt, &mut v);
            Ok(v)
        }
        "commitments.asks" => {
            let today = c.tks.ws.today();
            let prov = provenance_of(&c.tks.store).map_err(core_store)?;
            let rt = Retriever::new(&c.tks.store, Some(&c.tks.ws.corpus_dir), &prov).map_err(core_store)?;
            tks_asks::commitments_asks(&rt, &today, c.a).map_err(core)
        }
        "facts.query" => {
            let qa = QueryArgs {
                predicate: c.text("predicate").map(str::to_string),
                include_unconfirmed: c.flag("include_unconfirmed", true),
                include_weak: c.flag("include_weak", false),
                doc: c.a.get("doc").cloned().unwrap_or(Value::Null),
                // `include=""` asks for bare rows; null is absent, so the default `doc` (D26: null = absent everywhere)
                include: match c.a.get("include") {
                    None => json!("doc"),
                    Some(Value::String(t)) if t.is_empty() => Value::Null,
                    Some(v) => v.clone(),
                },
                limit: c
                    .a
                    .get("limit")
                    .cloned()
                    .unwrap_or_else(|| QueryArgs::default().limit),
                compact: c.flag("compact", false),
                include_history: c.flag("include_history", false),
                ..QueryArgs::default()
            };
            let mut v = c.tks.query_with(c.req_text("text")?, &qa).map_err(fac)?;
            let prov = provenance_of(&c.tks.store).map_err(core_store)?;
            let rt = Retriever::new(&c.tks.store, Some(&c.tks.ws.corpus_dir), &prov).map_err(core_store)?;
            tks_engine::read::mark_doc_flags(&rt, &mut v); // RAS-4 (DECISIONS CT-6)
            Ok(v)
        }
        "facts.search" | "commitments.query" => {
            let prov = provenance_of(&c.tks.store).map_err(core_store)?;
            let rt = Retriever::new(&c.tks.store, Some(&c.tks.ws.corpus_dir), &prov).map_err(core_store)?;
            let mut kw = c.a.clone();
            if d.name == "facts.search" {
                kw.shift_remove("text");
                tks_engine::read::search(&rt, c.req_text("text")?, &Value::Object(kw)).map_err(core_store)
            } else {
                tks_engine::read::commitments_query(&rt, &Value::Object(kw)).map_err(core_store)
            }
        }
        "graph.neighbourhood" | "graph.path" | "graph.export" => {
            let prov = provenance_of(&c.tks.store).map_err(core_store)?;
            let rt = Retriever::new(&c.tks.store, Some(&c.tks.ws.corpus_dir), &prov).map_err(core_store)?;
            match d.name {
                "graph.neighbourhood" => tks_history::graph_neighbourhood(&rt, c.a),
                "graph.path" => tks_history::graph_path(&rt, c.a),
                _ => tks_history::graph_export(&rt, c.a),
            }
            .map_err(core)
        }
        "entities.get" | "entities.search" | "facts.timeline" => {
            if d.name == "entities.get" && truthy_key(c.a, "entity_id") == truthy_key(c.a, "surface") {
                return Err(OpError::bad(
                    "give exactly one of entity_id or surface",
                    "entity_id",
                ));
            }
            let prov = provenance_of(&c.tks.store).map_err(core_store)?;
            let rt = Retriever::new(&c.tks.store, Some(&c.tks.ws.corpus_dir), &prov).map_err(core_store)?;
            let res = match d.name {
                "entities.get" => tks_history::entities_get(&rt, c.a),
                "entities.search" => tks_history::entities_search(&rt, c.a),
                _ => tks_history::facts_timeline(&rt, c.a),
            };
            // EA-4: provisional entities (tks_anchors), only when the workspace has an anchors sidecar (`facts.timeline` refused an
            // `anchor:` id above)
            if d.name != "facts.timeline" && tks_anchors::dir(&c.tks.ws.corpus_dir).is_dir() {
                return tks_anchors::read::augment(
                    d.name,
                    c.tks.ws.root.as_deref(),
                    &c.tks.ws.corpus_dir,
                    c.a,
                    &rt,
                    res,
                )
                .map_err(core);
            }
            res.map_err(core)
        }
        "documents.diff" => {
            let prov = provenance_of(&c.tks.store).map_err(core_store)?;
            let rt = Retriever::new(&c.tks.store, Some(&c.tks.ws.corpus_dir), &prov).map_err(core_store)?;
            tks_history::documents_diff(&rt, c.a).map_err(core)
        }
        "facts.history" => {
            let prov = provenance_of(&c.tks.store).map_err(core_store)?;
            let rt = Retriever::new(&c.tks.store, Some(&c.tks.ws.corpus_dir), &prov).map_err(core_store)?;
            tks_history::facts_history(&rt, c.a).map_err(core)
        }
        "clarifications.queue" => queue(c),
        "clarifications.pack" => pack(c),
        "clarifications.apply_pack" => apply_pack(c),
        "poc.ingest_doc" => {
            let (text, source, date) = (
                c.req_text("text")?.to_string(),
                c.req_text("source")?.to_string(),
                c.req_text("date")?.to_string(),
            );
            let doc_type = c.text("doc_type").unwrap_or("STT_SUMMARY").to_string();
            let (doc_id, key) = (c.text("doc_id").map(str::to_string), c.key().map(str::to_string));
            // D03 / SEC-2: the stored text has no meeting-bridge credential and no known secret shape (the same `redact_for_store`
            // as documents.put); the request is hashed as sent
            let stored = tks_pull::redact::redact_for_store(&text, &secret_rules(c.tks)).0;
            let r = c
                .tks
                .ingest_doc_stored(
                    &text,
                    &stored,
                    &source,
                    &date,
                    doc_id.as_deref(),
                    &doc_type,
                    key.as_deref(),
                )
                .map_err(fac)?;
            Ok(c.keyed(r))
        }
        "poc.apply_response" => {
            let doc_id = c.req_text("doc_id")?.to_string();
            let response = c.a.get("response").cloned().unwrap_or(Value::Null);
            let key = c.key().map(str::to_string);
            let r = c
                .tks
                .apply_response(&doc_id, &response, key.as_deref())
                .map_err(fac)?;
            Ok(c.keyed(r))
        }
        "poc.pending" => c.tks.pending().map(|items| json!({"items": items})).map_err(fac),
        "poc.resolve_clarification" => {
            let (surface, action) = (
                c.req_text("surface")?.to_string(),
                c.req_text("action")?.to_string(),
            );
            let key = c.key().map(str::to_string);
            let r = c
                .tks
                .resolve_clarification(&surface, &action, key.as_deref())
                .map_err(fac)?;
            Ok(c.keyed(r))
        }
        "facts.dismiss" => {
            let claim = c.req_text("claim_key")?.to_string();
            let reason = c.req_text("reason")?.to_string();
            let key = c.key().map(str::to_string);
            let r = c.tks.correct(&claim, &reason, key.as_deref()).map_err(fac)?;
            Ok(c.keyed(r))
        }
        "entities.retype" => {
            let (eid, ty) = (
                c.req_text("entity_id")?.to_string(),
                c.req_text("new_type")?.to_string(),
            );
            let key = c.key().map(str::to_string);
            let r = c.tks.retype_entity(&eid, &ty, key.as_deref()).map_err(fac)?;
            Ok(c.keyed(r))
        }
        "poc.answer_group" => answer_group(c),
        "clarifications.undo" => clarifications_undo(c),
        "facts.restore" => pkg_c(c, "facts.restore", tks_review::ops::facts_restore),
        "auto.run" => pkg_c(c, "auto.run", tks_review::ops::auto_run),
        "auto.revert" => pkg_c(c, "auto.revert", tks_review::ops::undo_decision),
        "entities.split" => pkg_c(c, "entities.split", tks_review::ops::entities_split),
        "entities.alias_remove" => pkg_c(c, "entities.alias_remove", tks_review::ops::entities_alias_remove),
        "registry.undo" => pkg_c(c, "registry.undo", tks_review::ops::registry_undo),
        "registry.events" => pkg_c(c, "registry.events", tks_review::ops::registry_events),
        "poc.harvest" => c.tks.harvest().map(|v| json!({"surfaces": v})).map_err(fac),
        "poc.prune_idempotency" => c
            .tks
            .prune_idempotency(c.int("days")?)
            .map(|n| json!({"pruned": n}))
            .map_err(fac),
        "poc.promote" => pkg_c(c, "poc.promote", tks_review::ops::poc_promote),
        other => Err(OpError::new(
            ErrorCode::Unsupported,
            format!("operation {other:?} is not implemented by this server"),
        )),
    }
}

fn core_store(e: tks_core::Error) -> OpError {
    core(e)
}

/// `_id_list`: a list of non-empty document ids, or `None` when absent
fn id_list(c: &Ctx<'_>, k: &str) -> Res<Option<Vec<String>>> {
    match c.a.get(k) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Array(xs)) => xs
            .iter()
            .map(|x| {
                x.as_str()
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
                    .ok_or_else(|| OpError::bad(format!("{k} must be a list of document ids"), k))
            })
            .collect::<Res<Vec<_>>>()
            .map(Some),
        Some(_) => Err(OpError::bad(format!("{k} must be a list of document ids"), k)),
    }
}

fn tasks<'a>(c: &'a Ctx<'_>) -> TasksFacade<'a> {
    let mut f = TasksFacade::new(&c.tks.store, &c.tks.ws);
    f.cfg = c.cfg.clone();
    f
}

fn capabilities() -> Value {
    let names = |shape: Shape, prefix_poc: bool| -> Vec<&'static str> {
        let mut v: Vec<&'static str> = OPS
            .iter()
            .filter(|o| o.shape == shape && o.name.starts_with("poc.") == prefix_poc)
            .map(|o| o.name)
            .collect();
        v.sort_unstable();
        v
    };
    let mut ext: Vec<&str> = OPS
        .iter()
        .filter(|o| o.name.starts_with("poc."))
        .map(|o| o.name)
        .collect();
    ext.sort_unstable();
    json!({
        "spec_version": SPEC_VERSION, "supported_majors": [1], "storage_schema_version": tks_store::SCHEMA_VERSION,
        "ontology_version": ONTOLOGY_VERSION, "implementation": "tks-rust",
        "operations": names(Shape::Spec, false), "poc_shaped": names(Shape::Poc, false), "extensions": ext,
        "work_item_kinds": ["categorize_document", "extract_chunk", "review_chunk", "extract_relations", "extract_links"],
        "limits": {"request_bytes": 2 * 1024 * 1024, "document_chars": 1_048_576, "idempotency_key": [8, 128]},
    })
}

fn limit_arg(c: &Ctx<'_>, default: i64) -> Res<usize> {
    let lim = c.int("limit")?.filter(|n| *n != 0).unwrap_or(default);
    if !(1..=200).contains(&lim) {
        return Err(OpError::bad("limit must be 1..200", "limit"));
    }
    usize::try_from(lim).map_err(|_| OpError::bad("limit must be 1..200", "limit"))
}

fn usize_arg(c: &Ctx<'_>, k: &str, default: usize) -> Res<usize> {
    let n = c
        .int(k)?
        .filter(|n| *n != 0)
        .unwrap_or_else(|| i64::try_from(default).unwrap_or(0));
    usize::try_from(n).map_err(|_| OpError::bad(format!("{k} must not be negative"), k))
}

fn tri(e: impl std::fmt::Display) -> OpError {
    OpError::new(ErrorCode::Internal, format!("unexpected {e}"))
}

/// `clarifications.queue`: ranked groups (facade shape, not the spec's `ReviewQueueItem` yet). The answer is kept in the read-cache
/// directory while the database is unchanged (`read::persisted`, keyed by its arguments; ST-1): the analysis behind it scores every
/// pair of open surfaces (8-25 s on the live workspace), and `tks agent status` asks for it on every call.
#[allow(clippy::redundant_closure_for_method_calls)] // `Reader::str` is not general over the reader's lifetime
fn queue(c: &Ctx<'_>) -> Res<Value> {
    let lim = limit_arg(c, 50)?;
    let (min_docs, off) = (usize_arg(c, "min_docs", 1)?, usize_arg(c, "offset", 0)?);
    let kind = c.text("kind").unwrap_or("any");
    let safe: String = kind.chars().filter(char::is_ascii_alphanumeric).collect();
    let name = format!("clarifications_queue-{lim}-{off}-{min_docs}-{safe}");
    let mut failed: Option<OpError> = None;
    let text = tks_engine::read::persisted(
        &c.tks.store,
        &name,
        || match queue_compute(c, lim, min_docs, off, kind) {
            Ok(v) => Ok(v.to_string()),
            Err(e) => {
                failed = Some(e);
                Err(tks_core::Error::new(ErrorCode::Internal, "queue"))
            }
        },
        |v: &String, w| w.str(v),
        |r| r.str(),
    );
    if let Some(e) = failed {
        return Err(e);
    }
    let text = text.map_err(|e| OpError::new(ErrorCode::Internal, format!("unexpected {e}")))?;
    tks_core::json::parse_str(&text).map_err(|e| OpError::new(ErrorCode::Internal, format!("unexpected {e}")))
}

fn queue_compute(c: &Ctx<'_>, lim: usize, min_docs: usize, off: usize, kind: &str) -> Res<Value> {
    let store = &c.tks.store;
    // the workspace's pair-score file, as `clarify queue` and the review use it (ST-1: without it every call scored every pair again,
    // 16-24 s of CPU on the live workspace for `tks agent status`)
    let opts = tks_triage::AnalyzeOpts {
        // read side too: a reader keeps the scores it computed, as the other read caches (a failed write costs nothing)
        score_cache: tks_candidates::score_cache_path(&c.tks.ws.corpus_out(), "pair_scores.marshal", false),
        ..tks_triage::AnalyzeOpts::default()
    };
    let st = tks_triage::analyze(store, &opts).map_err(tri)?;
    let all = tks_triage::state::filter_groups(&st, min_docs, kind);
    let total = all.len();
    let mut items = Vec::new();
    for g in all.into_iter().skip(off).take(lim) {
        let suggestions: Vec<Value> = tks_triage::evidence::suggest(store, &st, g, 3)
            .map_err(tri)?
            .iter()
            .map(
                |x| json!({"entity_id": x.entity_id, "score": x.score, "band": x.band, "reasons": x.reasons}),
            )
            .collect();
        let evidence: Vec<Value> = tks_triage::evidence::pick_evidence(g, 2)
            .iter()
            .map(|e| json!({"quote": e.quote, "doc": e.doc, "source": e.source}))
            .collect();
        items.push(json!({
            "members": g.members, "type_guess": g.type_guess, "impact": g.impact, "docs": g.docs.len(), "facts": g.facts.len(),
            "facts_alone": g.facts_alone, "owners": g.owners.len(), "subjects": g.subjects.len(),
            "suggestions": suggestions, "evidence": evidence,
        }));
    }
    let contested = c.tks.contested().map_err(fac)?.len();
    Ok(json!({
        "items": items, "next_cursor": Value::Null,
        "totals": {"clarification_groups": total, "contested_slots": contested, "type_conflicts": 0, "auto_review": 0,
                   "stale_decisions": 0, "held_facts": 0},
    }))
}

/// `clarifications.pack`: the questions of the top groups and the index that maps answers back.
fn pack(c: &Ctx<'_>) -> Res<Value> {
    let lim = limit_arg(c, 10)?;
    let opts = PageOpts {
        n: lim,
        offset: usize_arg(c, "offset", 0)?,
        min_docs: usize_arg(c, "min_docs", 1)?,
        kind: c.text("kind").unwrap_or("any").to_string(),
        show_all: false,
    };
    if opts.kind == "all" || opts.kind == "commitment" {
        // one daily review across kinds ranked by payoff (tks.review_pack, HY-4) / the commitment-corrections pack (CF-8)
        let (qs, idx) = if opts.kind == "all" && opts.min_docs > 1 {
            // SG-5: the daily review focused on names in min_docs+ documents or likely variants, with the row counts
            let (qs, idx, (focus, open)) =
                tks_review::pack::pack_focus(&c.tks.store, &c.tks.ws, lim, opts.offset, opts.min_docs)
                    .map_err(core)?;
            return Ok(json!({"questions": qs, "index": idx, "focus": focus, "open": open}));
        } else if opts.kind == "all" {
            tks_review::pack::pack(&c.tks.store, &c.tks.ws, lim, opts.offset).map_err(core)?
        } else {
            tks_commitment_fix::ops::pack(&c.tks.store, &c.tks.ws, lim, opts.offset).map_err(core)?
        };
        return Ok(json!({"questions": qs, "index": idx}));
    }
    let (questions, index) = tks_triage::bulk::make_pack(&c.tks.store, None, &opts).map_err(tri)?;
    let qs: Vec<Value> = questions
        .iter()
        .map(|q| json!({"id": q["id"], "text": q["text"], "choices": q["choices"]}))
        .collect();
    let idx: Vec<Value> = index
        .iter()
        .map(|(qid, e)| {
            let choices: Vec<Value> = e["choices"]
                .as_object()
                .map(|m| {
                    m.iter()
                        .map(|(label, ans)| json!({"label": label, "answer": ans}))
                        .collect()
                })
                .unwrap_or_default();
            json!({"id": qid, "members": e["members"], "head": e.get("head").cloned().unwrap_or(Value::Null),
                   "type_guess": e.get("type_guess").cloned().unwrap_or(Value::Null), "choices": choices})
        })
        .collect();
    Ok(json!({"questions": qs, "index": idx}))
}

/// `clarifications.apply_pack`: answers of a pack applied as decisions (audited, undoable).
fn apply_pack(c: &mut Ctx<'_>) -> Res<Value> {
    let pack_actor = actor_id(c.a).map(str::to_string);
    let (Some(Value::Array(index)), Some(Value::Array(answers))) = (c.a.get("index"), c.a.get("answers"))
    else {
        return Err(OpError::bad("index and answers must be lists", "index"));
    };
    let mut idx: Vec<(String, Value)> = Vec::new();
    for e in index {
        let (Some(id), Some(choices), Some(members)) = (
            e.get("id").and_then(Value::as_str),
            e.get("choices").and_then(Value::as_array),
            e.get("members")
                .filter(|m| m.as_array().is_some_and(|a| !a.is_empty())),
        ) else {
            return Err(OpError::bad(
                "an index entry needs id, members and choices",
                "index",
            ));
        };
        let mut cm = Map::new();
        for ch in choices {
            cm.insert(
                ch["label"].as_str().unwrap_or_default().to_string(),
                ch["answer"].clone(),
            );
        }
        idx.push((
            id.to_string(),
            json!({"members": members, "head": e.get("head").cloned().unwrap_or(Value::Null),
                   "type_guess": e.get("type_guess").cloned().unwrap_or(Value::Null), "choices": cm}),
        ));
    }
    let mut ans = Map::new();
    for x in answers {
        let Some(id) = x.get("id").and_then(Value::as_str) else {
            return Err(OpError::bad("an answer needs an id", "answers"));
        };
        if let Some(ch) = x.get("choice").filter(|v| crate_truthy(v)) {
            ans.insert(id.to_string(), ch.clone());
        }
        if let Some(o) = x.get("other").filter(|v| crate_truthy(v)) {
            ans.insert(format!("{id}_other"), o.clone());
        }
    }
    let dry = c.flag("dry_run", false);
    // commitment corrections (`head` commitment:<rec>): one human data correction each (tks-review, package c)
    let (cfix, idx): (Vec<_>, Vec<_>) = idx.into_iter().partition(|(_, e)| tks_review::pack::is_cfix(e));
    let answers_v = Value::Object(ans);
    let run = |me: &Tks| -> Result<Value, FacadeError> {
        let cf = tks_review::pack::apply_cfix(
            &me.store,
            &me.ws,
            &cfix,
            answers_v.as_object().unwrap_or(&Map::new()),
            dry,
        );
        if idx.is_empty() {
            return Ok(
                json!({"applied": cf.applied, "skipped": 0, "unanswered": cf.unanswered, "errors": cf.errors,
                             "facts_promoted": 0, "owners_bound": 0}),
            );
        }
        let mut sink = std::io::sink();
        let opts = ApplyOpts {
            dry_run: dry,
            log_dir: Some(&me.ws.corpus_dir),
            // D25: the request's actor decides, else the triage default as before
            actor: pack_actor.as_deref(),
        };
        let r = tks_triage::bulk::apply_pack(&me.store, &idx, &answers_v, &opts, &mut sink)
            .map_err(|e| FacadeError::new("other", e.to_string()))?;
        let skipped = r.tally.get("skipped").copied().unwrap_or(0);
        let unanswered = r.tally.get("unanswered").copied().unwrap_or(0);
        let applied: usize = r
            .tally
            .iter()
            .filter(|(k, _)| *k != "skipped" && *k != "unanswered")
            .map(|(_, v)| *v)
            .sum();
        let errors: Vec<Value> = r
            .errors
            .iter()
            .map(|e| json!({"id": e["id"].as_str().map_or_else(|| e["id"].to_string(), str::to_string),
                            "error": e["error"].as_str().unwrap_or_default().chars().take(500).collect::<String>()}))
            .collect();
        Ok(
            json!({"applied": cf.applied + applied, "skipped": skipped, "unanswered": unanswered,
                  "errors": cf.errors.iter().cloned().chain(errors).collect::<Vec<_>>(),
                  "facts_promoted": r.promoted, "owners_bound": r.owners}),
        )
    };
    if dry {
        return run(c.tks).map_err(fac);
    }
    let req = req_without_key(c.a);
    let key = c.key().map(str::to_string);
    let r = c
        .tks
        .keyed_op("clarifications.apply_pack", key.as_deref(), &req, true, run)
        .map_err(fac)?;
    Ok(c.keyed(r))
}

/// `poc.answer_group`: one human answer applied to a group (audited, undoable).
fn answer_group(c: &mut Ctx<'_>) -> Res<Value> {
    let members: Vec<String> = match c.a.get("members") {
        Some(Value::Array(m)) => m.iter().filter_map(|x| x.as_str().map(str::to_string)).collect(),
        _ => return Err(OpError::bad("members must be a list of strings", "members")),
    };
    let answer = c.req_text("answer")?.to_string();
    // D25: the request's actor, else `api` (the reference's `d.kb.answer_group(..., actor="api")`)
    let actor = Some(actor_id(c.a).unwrap_or("api").to_string());
    let req = req_without_key(c.a);
    let key = c.key().map(str::to_string);
    let r = c
        .tks
        .keyed_op("poc.answer_group", key.as_deref(), &req, false, |me| {
            let d = tks_triage::text::parse_answer(&answer)
                .map_err(|f| FacadeError::new(f.kind.as_str(), f.message))?
                .ok_or_else(|| FacadeError::new("invalid_value", "empty answer"))?;
            let res = tks_triage::decide(
                &me.store,
                &members,
                &d,
                &tks_triage::DecideOpts {
                    source: "api",
                    actor: actor.as_deref(),
                    log_dir: Some(&me.ws.corpus_dir),
                    ..tks_triage::DecideOpts::default()
                },
            )
            .map_err(|e| match e {
                tks_triage::TriageError::Decision(d) => FacadeError::new("decision_error", d.message),
                tks_triage::TriageError::Store(s) => FacadeError::new("other", s.to_string()),
            })?;
            let mut out = Map::new();
            for k in [
                "action",
                "entity_id",
                "audit_id",
                "promoted",
                "owners",
                "subjects",
                "message",
            ] {
                out.insert(k.into(), res.get(k).cloned().unwrap_or(Value::Null));
            }
            Ok(Value::Object(out))
        })
        .map_err(fac)?;
    Ok(c.keyed(r))
}

/// `poc.undo`: revert the last `n` decisions.
/// `last` N review decisions (newest first), or ONE `decision_id` (`tks/l1_ops.py` `_cl_undo`). The `decision_id` form needs the
/// decision log of port package c and answers `UNSUPPORTED` until it lands.
fn clarifications_undo(c: &mut Ctx<'_>) -> Res<Value> {
    let (has_id, has_last) = (
        c.a.get("decision_id").is_some_and(|v| !v.is_null()),
        c.a.get("last").is_some_and(|v| !v.is_null()),
    );
    if has_id == has_last {
        return Err(OpError::bad(
            "give exactly one of decision_id or last",
            "decision_id",
        ));
    }
    if has_id {
        return pkg_c(c, "clarifications.undo", tks_review::ops::undo_decision);
    }
    let n = match c.a.get("last") {
        Some(Value::Number(x)) if x.is_i64() => x.as_i64().unwrap_or(0),
        _ => 0,
    };
    if !(1..=20).contains(&n) {
        return Err(OpError::bad("last must be an integer 1..20", "last"));
    }
    let n = usize::try_from(n).unwrap_or(1);
    let key = c.key().map(str::to_string);
    // D24: one hash rule, the request without `idempotency_key` and `actor`
    let req = req_without_key(c.a);
    let r = c
        .tks
        .keyed_op("clarifications.undo", key.as_deref(), &req, false, |me| {
            let msgs = tks_triage::undo_last(&me.store, n, Some(&me.ws.corpus_dir))
                .map_err(|e| FacadeError::new("other", e.to_string()))?;
            Ok(json!({"undone": msgs}))
        })
        .map_err(fac)?;
    Ok(c.keyed(r))
}

// ---------------------------------------------------------------------------------------------------------------------------
// documents (docrev: put creates a document or its next revision; get / revisions read them)
// ---------------------------------------------------------------------------------------------------------------------------
const DOC_FLAGS: [&str; 4] = ["possible_hr", "sensitive", "draft", "generated"];
const FIDELITIES: [&str; 4] = ["DESIGN_DOC", "RAW_TRANSCRIPT", "STT_SUMMARY", "DERIVED"];

fn check_flags(v: Option<&Value>, path: &str) -> Res<Vec<String>> {
    let bad = || {
        OpError::bad(
            format!(
                "flags must be a list of distinct values from [{}]",
                DOC_FLAGS
                    .iter()
                    .map(|f| format!("'{f}'"))
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
            path,
        )
    };
    let items = match v {
        None | Some(Value::Null) => return Ok(Vec::new()),
        Some(Value::Array(a)) if a.is_empty() => return Ok(Vec::new()),
        Some(Value::Array(a)) => a,
        Some(Value::String(s)) if s.is_empty() => return Ok(Vec::new()),
        Some(_) => return Err(bad()),
    };
    let mut out: Vec<String> = Vec::new();
    for f in items {
        let Some(s) = f.as_str().filter(|s| DOC_FLAGS.contains(s)) else {
            return Err(bad());
        };
        if out.iter().any(|o| o == s) {
            return Err(bad());
        }
        out.push(s.to_string());
    }
    // HR-0: `possible_hr` is still accepted (old callers and SOP lines) and dropped: no document is flagged for HR terms any more
    out.retain(|f| f != tks_engine::read::RETIRED_HR_FLAG);
    if out.len() > 8 {
        return Err(bad());
    }
    Ok(out)
}

fn manifest_of(c: &Ctx<'_>) -> Res<Map<String, Value>> {
    let p = c.tks.ws.corpus_dir.join("manifest.json");
    if !p.exists() {
        return Ok(Map::new());
    }
    let text = std::fs::read_to_string(&p)
        .map_err(|e| OpError::new(ErrorCode::Internal, format!("unexpected {}", e.kind())))?;
    match tks_core::json::parse_str(&text) {
        Ok(Value::Object(m)) => Ok(m),
        _ => Err(OpError::new(ErrorCode::Internal, "unexpected ValueError")),
    }
}

/// `_document_json`.
fn document_json(doc_id: &str, meta: &Value, external_key: Option<&str>, revision: Option<i64>) -> Value {
    let mut flags: Vec<String> = meta
        .get("flags")
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect())
        .unwrap_or_default();
    flags.retain(|f| f != tks_engine::read::RETIRED_HR_FLAG);
    flags.sort_dyn();
    let rev = revision.unwrap_or_else(|| meta.get("revision").and_then(Value::as_i64).unwrap_or(1));
    json!({
        "doc_id": doc_id,
        "external_key": external_key.map_or_else(|| meta.get("source").cloned().unwrap_or(Value::Null), |k| json!(k)),
        "fidelity": meta.get("type").cloned().unwrap_or(Value::Null),
        "date": meta.get("date").cloned().unwrap_or(Value::Null),
        "title": meta.get("title").cloned().unwrap_or(Value::Null),
        "possible_hr": flags.iter().any(|f| f == "possible_hr"),
        "flags": flags,
        "revision": rev,
        "state": "active",
    })
}

fn is_nd_date(s: &str) -> bool {
    use unicode_general_category::{GeneralCategory, get_general_category};
    let cs: Vec<char> = s.chars().collect();
    cs.len() == 10
        && cs.iter().enumerate().all(|(i, c)| {
            if i == 4 || i == 7 {
                *c == '-'
            } else {
                get_general_category(*c) == GeneralCategory::DecimalNumber
            }
        })
}

/// The request an idempotency key is checked against: the request as sent without `idempotency_key` and `actor` (D24, the one
/// hash rule; `actor` says who sent it, not what it asks).
pub(crate) fn req_without_key(a: &Map<String, Value>) -> Value {
    Value::Object(
        a.iter()
            .filter(|(k, _)| !matches!(k.as_str(), "idempotency_key" | "actor"))
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect(),
    )
}

/// SEC-2: the secret shapes a store path of this workspace redacts (the built-ins and `<root>/config/excludes.toml` `[secrets]`).
fn secret_rules(tks: &Tks) -> tks_pull::redact::SecretRules {
    let dir = tks.ws.root.as_ref().map(|r| r.join("config"));
    tks_pull::redact::SecretRules::for_config_dir(dir.as_deref())
}

#[allow(clippy::too_many_lines)] // the checks and the body of one operation
fn documents_put(c: &mut Ctx<'_>) -> Res<Value> {
    let ek = match c.a.get("external_key") {
        Some(Value::String(s)) if (1..=512).contains(&s.chars().count()) => s.clone(),
        _ => {
            return Err(OpError::bad(
                "external_key must be a string of 1..512 characters",
                "external_key",
            ));
        }
    };
    let text = match c.a.get("text") {
        Some(Value::String(s)) if s.chars().any(|ch| !tks_textnorm::is_py_space(ch)) => s.clone(),
        _ => return Err(OpError::bad("text must be a non-empty string", "text")),
    };
    if text.chars().count() > 1_048_576 {
        return Err(
            OpError::new(ErrorCode::TooLarge, "documents.put text is limited to 1 MiB")
                .with_detail("path", json!("text")),
        );
    }
    let date = match c.a.get("date") {
        Some(Value::String(s)) if tks_dates::is_iso_date_str(s) => s.clone(),
        // D23: the shape of a date but not a day every read side accepts (2030-02-30, other decimal digits)
        Some(Value::String(s)) if is_nd_date(s) => {
            return Err(OpError::new(
                ErrorCode::BadDate,
                format!(
                    "date {} is not a calendar day (YYYY-MM-DD, ASCII digits)",
                    tks_core::pyval::py_repr_str(s)
                ),
            )
            .with_detail("path", json!("date")));
        }
        _ => return Err(OpError::bad("date must be YYYY-MM-DD", "date")),
    };
    let fid = match c.a.get("fidelity").filter(|v| crate_truthy(v)) {
        None => "STT_SUMMARY".to_string(),
        Some(Value::String(s)) if FIDELITIES.contains(&s.as_str()) => s.clone(),
        Some(_) => {
            return Err(OpError::bad(
                format!(
                    "fidelity must be one of [{}]",
                    FIDELITIES
                        .iter()
                        .map(|f| format!("'{f}'"))
                        .collect::<Vec<_>>()
                        .join(", ")
                ),
                "fidelity",
            ));
        }
    };
    let flags = check_flags(c.a.get("flags").filter(|v| crate_truthy(v)), "flags")?;
    let rev = match c.a.get("revision") {
        None | Some(Value::Null) => None,
        Some(v) => match v.as_i64().filter(|r| *r >= 1 && !v.is_boolean()) {
            Some(r) => Some(r),
            None => return Err(OpError::bad("revision must be an integer >= 1", "revision")),
        },
    };
    let doc_id = c.text("doc_id").map(str::to_string);
    let title_arg = c.text("title").filter(|t| !t.is_empty()).map(str::to_string);
    // SEC-2 (with D03 / SEC-1): known secret shapes and meeting-bridge credentials become `[REDACTED]` before anything is stored,
    // whoever writes (HTTP, MCP, SDK, Level 2 ingest and add); the shapes are the built-ins and the workspace's `config/excludes.toml`
    // `[secrets]`. One redaction (`redact_for_store`) for every store path; the idempotency hash keeps the request as sent (D24 API-I4)
    let rules = secret_rules(c.tks);
    let text_n = tks_textnorm::normalize_newlines(&tks_pull::redact::redact_for_store(&text, &rules).0);
    let title_arg = title_arg.map(|t| tks_pull::redact::redact_for_store(&t, &rules).0);
    let cfg = c.cfg.chunk_config();
    let key = c.key().map(str::to_string);
    let req = req_without_key(c.a);
    // D05: one unit of work from the first read (backfill, the prior manifest entry) to the merged manifest entry and the stored key:
    // under the database write lock ([`tks_store::Store::begin`]), so a put in another process cannot interleave
    let r = keyed_core_atomic(c.tks, "documents.put", key.as_deref(), &req, true, |me| {
        let store: &dyn tks_store::Store = &me.store;
        tks_engine::revisions::backfill(store, &me.ws)?;
        let prior_row = match tks_engine::revisions::doc_by_key(store, &ek)? {
            Some(r) => Some(r),
            None => match &doc_id {
                Some(d) => tks_engine::revisions::doc_row(store, d)?,
                None => None,
            },
        };
        let manifest = tks_engine::revisions::read_manifest(&me.ws);
        let prior: Map<String, Value> = prior_row
            .as_ref()
            .and_then(|r| tks_store::row_str(r, "doc_id"))
            .and_then(|d| manifest.get(d))
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        let mut extra = Map::new();
        if let Some(t) = title_arg.clone().or_else(|| {
            prior
                .get("title")
                .and_then(Value::as_str)
                .filter(|t| !t.is_empty())
                .map(str::to_string)
        }) {
            extra.insert("title".into(), json!(t));
        }
        let mut merged: Vec<String> = prior
            .get("flags")
            .and_then(Value::as_array)
            .map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect())
            .unwrap_or_default();
        merged.extend(flags.iter().cloned());
        merged.sort_dyn();
        merged.dedup();
        if !merged.is_empty() {
            extra.insert("flags".into(), json!(merged));
        }
        let pr = tks_engine::revisions::put_document(
            store,
            &me.ws,
            &tks_engine::revisions::PutArgs {
                external_key: &ek,
                text: &text_n,
                date: &date,
                fidelity: &fid,
                doc_id: doc_id.as_deref(),
                revision: rev,
                file_name: None,
                cfg: &cfg,
                extra_meta: Some(&extra),
            },
        )?;
        let mut meta = pr.meta.clone();
        if pr.unchanged {
            let kept: Map<String, Value> = ["title", "flags"]
                .iter()
                .filter_map(|k| meta.get(*k).map(|v| ((*k).to_string(), v.clone())))
                .collect();
            if extra != kept {
                if let Some(m) = meta.as_object_mut() {
                    for (k, v) in &extra {
                        m.insert(k.clone(), v.clone());
                    }
                }
                let mut man = tks_engine::revisions::read_manifest(&me.ws);
                man.insert(pr.doc_id.clone(), meta.clone());
                std::fs::write(
                    tks_engine::revisions::manifest_path(&me.ws),
                    tks_engine::revisions::docs::manifest_bytes(&man),
                )
                .map_err(|e| {
                    tks_core::Error::new(ErrorCode::Internal, format!("manifest.json: {}", e.kind()))
                })?;
            }
        }
        let mut out = json!({
            "document": document_json(&pr.doc_id, &meta, Some(&ek), Some(pr.revision)),
            "created": pr.created,
            "revision_changed": pr.revision_changed && !pr.created,
            "chunks": 0,
        });
        if let (Some(d), Some(m)) = (pr.diff, out.as_object_mut()) {
            m.insert("revision_diff".into(), d);
        }
        Ok(out)
    })?;
    Ok(c.keyed(r))
}

fn documents_get(c: &mut Ctx<'_>) -> Res<Value> {
    let doc_id = c.req_text("doc_id")?.to_string();
    let store: &dyn tks_store::Store = &c.tks.store;
    if !c.tks.readonly {
        tks_engine::revisions::backfill(store, &c.tks.ws).map_err(core)?;
    }
    let row = tks_engine::revisions::doc_row(store, &doc_id).map_err(core)?;
    // D12 / D30: the entry as the catalogue (`documents.list`) shows it: held to the database's revision, a document not committed
    // yet not shown; its title by the one title rule of the document views
    manifest_of(c)?;
    let (meta, title) =
        match tks_engine::read::document_entry(store, &c.tks.ws.corpus_dir, &doc_id).map_err(core)? {
            Some((m, t)) => (Some(Value::Object(m)), t),
            None => (None, None),
        };
    if row.is_none() && meta.is_none() {
        return Err(
            OpError::new(ErrorCode::NotFound, "no such document").with_detail("doc_id", json!(doc_id))
        );
    }
    let cur = row
        .as_ref()
        .and_then(|r| tks_store::row_i64(r, "current_revision"))
        .unwrap_or_else(|| {
            meta.as_ref()
                .and_then(|m| m.get("revision"))
                .and_then(Value::as_i64)
                .unwrap_or(1)
        });
    let rev = match c.a.get("revision") {
        None => cur,
        Some(v) => match v.as_i64().filter(|r| (1..=cur).contains(r) && !v.is_boolean()) {
            Some(r) => r,
            None => {
                return Err(OpError::bad(
                    format!("revision must be an integer between 1 and {cur}"),
                    "revision",
                ));
            }
        },
    };
    let (want_text, want_chunks) = (c.flag("include_text", false), c.flag("include_chunks", false));
    let mut text: Option<String> = None;
    if want_text || want_chunks {
        text = tks_engine::revisions::revision_text(store, &doc_id, rev).map_err(core)?;
        if text.is_none()
            && rev == cur
            && let Some(f) = meta.as_ref().and_then(|m| m.get("file")).and_then(Value::as_str)
        {
            text = std::fs::read_to_string(c.tks.ws.corpus_dir.join("docs").join(f)).ok();
        }
    }
    let chunks = match (&text, want_chunks) {
        (Some(t), true) => Some(Value::Array(tks_engine::revisions::chunk_list(
            &doc_id,
            rev,
            t,
            &c.cfg.chunk_config(),
        ))),
        _ => None,
    };
    let ek = row
        .as_ref()
        .and_then(|r| tks_store::row_str(r, "external_key").map(str::to_string))
        .or_else(|| {
            meta.as_ref()
                .and_then(|m| m.get("source"))
                .and_then(Value::as_str)
                .map(str::to_string)
        });
    let empty = json!({});
    let mut document = document_json(&doc_id, meta.as_ref().unwrap_or(&empty), ek.as_deref(), Some(cur));
    document["title"] = title.map_or(Value::Null, Value::String);
    Ok(json!({
        "document": document,
        "revision": rev,
        "text": if want_text { text.map_or(Value::Null, Value::String) } else { Value::Null },
        "chunks": chunks.unwrap_or(Value::Null),
    }))
}

fn documents_revisions(c: &mut Ctx<'_>) -> Res<Value> {
    let doc_id = c.req_text("doc_id")?.to_string();
    let store: &dyn tks_store::Store = &c.tks.store;
    if !c.tks.readonly {
        tks_engine::revisions::backfill(store, &c.tks.ws).map_err(core)?;
    }
    let Some(row) = tks_engine::revisions::doc_row(store, &doc_id).map_err(core)? else {
        return Err(
            OpError::new(ErrorCode::NotFound, "no such document").with_detail("doc_id", json!(doc_id))
        );
    };
    let cur = tks_store::row_i64(&row, "current_revision").unwrap_or(1);
    let with_text = c.flag("include_text", false);
    let mut items = Vec::new();
    for r in tks_engine::revisions::list_revisions(store, &doc_id).map_err(core)? {
        let n = tks_store::row_i64(&r, "revision").unwrap_or(1);
        let mut it = Map::new();
        it.insert("revision".into(), json!(n));
        for k in [
            "text_sha256",
            "raw_sha256",
            "anchor_date",
            "ingested_at",
            "supersedes_revision",
            "chars",
        ] {
            it.insert(k.into(), r.get(k).cloned().unwrap_or(Value::Null));
        }
        it.insert("current".into(), json!(n == cur));
        if let Some(ch) = tks_engine::revisions::chunk_counts(store, &doc_id, n).map_err(core)? {
            it.insert("chunks".into(), ch);
        }
        if with_text {
            let t = tks_engine::revisions::revision_text(store, &doc_id, n).map_err(core)?;
            it.insert("text".into(), t.map_or(Value::Null, Value::String));
        }
        items.push(Value::Object(it));
    }
    let mut out = json!({
        "doc_id": doc_id,
        "external_key": row.get("external_key").cloned().unwrap_or(Value::Null),
        "current_revision": cur,
        "revisions": items,
    });
    // RAS-4: a flagged document's revisions (their text with `include_text`) say so, as every read of it (DECISIONS CT-6)
    let flags = manifest_of(c)?
        .get(&doc_id)
        .and_then(|m| m.get("flags"))
        .map(|f| {
            json!(
                f.as_array()
                    .into_iter()
                    .flatten()
                    .filter(|x| x.as_str() != Some(tks_engine::read::RETIRED_HR_FLAG))
                    .collect::<Vec<_>>()
            )
        });
    if let Some(f) = flags.filter(|f| f.as_array().is_some_and(|a| !a.is_empty())) {
        out["flags"] = f;
    }
    Ok(out)
}

fn documents_flag(c: &mut Ctx<'_>) -> Res<Value> {
    let add = check_flags(c.a.get("add").filter(|v| crate_truthy(v)), "add")?;
    let rem = check_flags(c.a.get("remove").filter(|v| crate_truthy(v)), "remove")?;
    let doc_id = c.req_text("doc_id")?.to_string();
    let key = c.key().map(str::to_string);
    let req = req_without_key(c.a);
    // D05: the manifest's read-modify-write and the stored key in one unit of work, under the database write lock
    let r = keyed_core_atomic(c.tks, "documents.flag", key.as_deref(), &req, true, |me| {
        let mut man = tks_engine::revisions::read_manifest(&me.ws);
        let Some(Value::Object(mut meta)) = man.get(&doc_id).cloned() else {
            let mut e = tks_core::Error::new(ErrorCode::NotFound, "no such document");
            e.details = Some(json!({"doc_id": doc_id}));
            return Err(e);
        };
        let mut fl: Vec<String> = meta
            .get("flags")
            .and_then(Value::as_array)
            .map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect())
            .unwrap_or_default();
        fl.extend(add.iter().cloned());
        fl.retain(|f| !rem.contains(f) && f != tks_engine::read::RETIRED_HR_FLAG);
        fl.sort_dyn();
        fl.dedup();
        if fl.is_empty() {
            meta.shift_remove("flags");
        } else {
            meta.insert("flags".into(), json!(fl));
        }
        let meta_v = Value::Object(meta);
        man.insert(doc_id.clone(), meta_v.clone());
        std::fs::write(
            tks_engine::revisions::manifest_path(&me.ws),
            tks_engine::revisions::docs::manifest_bytes(&man),
        )
        .map_err(|e| tks_core::Error::new(ErrorCode::Internal, format!("manifest.json: {}", e.kind())))?;
        let src = meta_v.get("source").and_then(Value::as_str).map(str::to_string);
        Ok(json!({"document": document_json(&doc_id, &meta_v, src.as_deref(), None)}))
    })?;
    Ok(c.keyed(r))
}

// ---------------------------------------------------------------------------------------------------------------------------
// tasks.reconcile: pass 4 (merge the accepted steps of the documents) and the ingest of the merged batch
// ---------------------------------------------------------------------------------------------------------------------------
/// `_counts(kb)`: facts / staged facts / records per the document catalogue and the size of the inbox.
fn counts_of(tks: &Tks) -> Result<(i64, i64, i64, usize), tks_core::Error> {
    // `_counts(kb)`: the sum over every key of ONE catalogue (`cat.keys()`, `counts_of(canonical(k))`)
    let cat = tks_engine::read::DocCatalog::new(&tks.store, Some(&tks.ws.corpus_dir))?;
    let (mut facts, mut staged, mut records) = (0i64, 0i64, 0i64);
    for k in cat.keys() {
        let [f, s, r] = cat.row_counts(&k);
        facts += f;
        staged += s;
        records += r;
    }
    let pending = tks
        .pending()
        .map_err(|e| tks_core::Error::new(ErrorCode::Internal, e.message))?
        .len();
    Ok((facts, staged, records, pending))
}

/// `_apply_issues(kb)`: validation errors the ingest wrote (code + document, never the message text), at most 200.
fn apply_issues(tks: &Tks) -> Vec<Value> {
    let mut out = Vec::new();
    for fname in ["validation_errors.json", "c_validation_errors.json"] {
        let p = tks.ws.corpus_out().join(fname);
        let Some(rows) = std::fs::read(&p)
            .ok()
            .and_then(|b| String::from_utf8(b).ok())
            .and_then(|t| tks_core::json::parse_str(&t).ok())
        else {
            continue;
        };
        for r in rows.as_array().map_or(&[][..], Vec::as_slice) {
            let Some(m) = r.as_object() else { continue };
            if m.get("error").map(tks_pyval_str) == Some("missing response file".into()) {
                continue; // not in this batch: not an error
            }
            out.push(json!({
                "path": m.get("doc").map_or_else(String::new, tks_pyval_str),
                "code": m.get("code").filter(|v| crate_truthy(v)).map_or_else(|| "SCHEMA_VIOLATION".to_string(), tks_pyval_str),
                "severity": "error",
                "message": "an item of the merged batch was rejected by the validators",
                "fix": null,
            }));
        }
    }
    out.truncate(200);
    out
}

fn tks_pyval_str(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

fn tasks_reconcile(c: &mut Ctx<'_>) -> Res<Value> {
    // QF-4 (PF-3): `dry_run` and `derive` are honoured (the reference answered UNSUPPORTED); `auto_promote: false` still is not
    if c.a
        .get("auto_promote")
        .is_some_and(|v| !crate_truthy(v) && !v.is_null())
    {
        return Err(OpError::new(
            ErrorCode::Unsupported,
            "tasks.reconcile runs the workspace's auto-promotion policy (no auto_promote option)",
        ));
    }
    let derive = match c.a.get("derive") {
        None | Some(Value::Null) => None,
        Some(Value::Bool(b)) => Some(*b),
        Some(_) => return Err(OpError::bad("derive must be a boolean", "derive")),
    };
    if c.flag("dry_run", false) {
        let doc_ids = c.strings("doc_ids")?;
        let key = c.key().map(str::to_string);
        let req = req_without_key(c.a);
        let cfg = c.cfg.clone();
        let r = keyed_core(c.tks, "tasks.reconcile", key.as_deref(), &req, |me| {
            let docs = tks_review::reconcile::plan_with(
                &me.ws,
                &me.store,
                doc_ids.as_deref(),
                &cfg.with_policy(&me.ws.policies.passes),
            )?;
            Ok(json!({
                "dry_run": true, "documents": docs, "documents_reconciled": docs.len(), "facts_stored": 0, "facts_staged": 0,
                "records_stored": 0, "records_merged": 0, "derived_facts": 0, "clarifications_opened": 0, "owners_unverified": 0,
                "owners_fixed_by_layout": 0, "auto_decisions": [], "issues": [], "complete": true,
            }))
        })?;
        return Ok(c.keyed(r));
    }
    let doc_ids = c.strings("doc_ids")?;
    let key = c.key().map(str::to_string);
    let req = req_without_key(c.a);
    let cfg = c.cfg.clone();
    let r = keyed_core(c.tks, "tasks.reconcile", key.as_deref(), &req, |me| {
        let before = counts_of(me)?;
        // `IC.reconcile_and_apply`: pass 4 for the documents whose inputs changed, then apply, one auto-promotion pass, then stamp
        let rec = tks_review::reconcile::reconcile_and_apply_opts(
            &me.ws,
            &me.store,
            doc_ids.as_deref(),
            false,
            &cfg.with_policy(&me.ws.policies.passes),
            derive,
        )?;
        let results = rec.results;
        let after = counts_of(me)?;
        let sum = |k: &str| -> i64 {
            results
                .iter()
                .map(|r| {
                    r.get("stats")
                        .and_then(|s| s.get(k))
                        .and_then(Value::as_i64)
                        .unwrap_or(0)
                })
                .sum()
        };
        Ok(json!({
            "documents_reconciled": results.len(),
            "facts_stored": after.0 - before.0,
            "facts_staged": after.1 - before.1,
            "records_stored": after.2 - before.2,
            "records_merged": sum("near_duplicates_merged"),
            "derived_facts": sum("derived_facts"),
            "clarifications_opened": i64::try_from(after.3).unwrap_or(0).saturating_sub(i64::try_from(before.3).unwrap_or(0)).max(0),
            "owners_unverified": 0,
            "owners_fixed_by_layout": 0,
            "auto_decisions": [],
            "issues": if results.is_empty() { Vec::new() } else { apply_issues(me) },
            "complete": results.iter().all(|r| r.get("complete").is_some_and(crate_truthy)),
        }))
    })?;
    // receipts that protect nothing any more (settled leases, no-op calls, expired): after a reconcile that did something
    if r.get("documents_reconciled").and_then(Value::as_u64).unwrap_or(0) > 0
        && !r
            .pointer("/receipt/replayed")
            .and_then(Value::as_bool)
            .unwrap_or(false)
    {
        crate::settled::prune_settled(&c.tks.store, &c.tks.ws).map_err(OpError::from)?;
    }
    Ok(c.keyed(r))
}
