//! The keyed (idempotent) work-item operations of `tks.api.TKS` (`tasks_plan`, `tasks_next`, `tasks_heartbeat`, `tasks_submit`,
//! `tasks_release`, `tasks_requeue`) and the read operations (`tasks_get`, `tasks_status`).
//!
//! Every mutating operation runs under `idempotency_key` (`tks_workspace::idempotency`): a retried `next` returns the same
//! lease, a retried `submit` the same result, neither has a second effect. Every result carries the spec `receipt`, with or
//! without a key (without one the key is `none-<12 hex of the request>` and `replayed` is false).

use crate::config::PassConfig;
use crate::tasks::{Tasks, worker_ref};
use serde_json::{Map, Value, json};
use tks_core::SortDyn;
use tks_core::ids::{Part, stable_hex};
use tks_core::{Error, ErrorCode};
use tks_store::Store;
use tks_textnorm::lone::{has_lone, is_lone_marker};
use tks_workspace::idempotency::{self, Receipt, audit_id, request_sha256};
use tks_workspace::{Workspace, canon};

type Result<T> = std::result::Result<T, Error>;

/// The JSON form of a receipt.
#[must_use]
pub fn receipt_json(r: &Receipt) -> Value {
    let mut v = json!({"idempotency_key": r.idempotency_key, "replayed": r.replayed, "audit_id": r.audit_id, "at": r.at});
    // D25: who the effect was recorded for, when the call named an actor
    if let Some(a) = &r.actor {
        v["actor"] = a.clone();
    }
    v
}

/// `scrub(v)`: a copy of `v` that can always be written as canonical JSON (used to HASH a request that may hold anything): a lone
/// surrogate becomes `?` (the reference's docstring says U+FFFD, its `str.encode("utf-8", "replace")` writes `?`), nesting beyond
/// 100 levels becomes `{"unprintable": "deep"}`.
#[must_use]
pub fn scrub(v: &Value, depth: usize) -> Value {
    if depth > 100 {
        return json!({"unprintable": "deep"});
    }
    let fix = |s: &str| -> String {
        if has_lone(s) {
            s.chars()
                .map(|c| if is_lone_marker(c) { '?' } else { c })
                .collect()
        } else {
            s.to_string()
        }
    };
    match v {
        Value::String(s) => Value::String(fix(s)),
        Value::Array(a) => Value::Array(a.iter().map(|x| scrub(x, depth + 1)).collect()),
        Value::Object(m) => Value::Object(
            m.iter()
                .map(|(k, x)| (fix(k), scrub(x, depth + 1)))
                .collect::<Map<_, _>>(),
        ),
        other => other.clone(),
    }
}

/// `TKS._task_op`: run `f` under the idempotency key and add the spec `receipt` to its result.
pub fn task_op(
    store: &dyn Store,
    ws: &Workspace,
    operation: &str,
    key: Option<&str>,
    request: &Value,
    f: impl FnOnce() -> Result<Value>,
) -> Result<Value> {
    if key.is_some() && store.is_read_only() {
        return Err(Error::new(
            ErrorCode::ReadOnly,
            format!("the workspace is open read-only; {operation} is a write"),
        ));
    }
    let (res, receipt) = idempotency::run(store, ws, operation, key, request, f)?;
    let mut res = if res.is_object() {
        res
    } else {
        json!({"result": res})
    };
    let rc = if let Some(r) = receipt {
        receipt_json(&r)
    } else {
        let h =
            stable_hex("rcpt", &[Part::Str(operation), Part::Str(&canon(request))], 24).unwrap_or_default();
        let k = format!("none-{}", &h[..12]);
        let sha = request_sha256(request);
        json!({"idempotency_key": k, "replayed": false, "audit_id": audit_id(operation, &k, &sha), "at": ws.now_iso()})
    };
    if let Some(m) = res.as_object_mut() {
        m.insert("receipt".into(), rc);
    }
    Ok(res)
}

fn opt_list(v: Option<&[String]>) -> Value {
    v.map_or(Value::Null, |l| json!(l))
}

/// The work-item operations of one workspace handle.
pub struct TasksFacade<'a> {
    pub store: &'a dyn Store,
    pub ws: &'a Workspace,
    pub cfg: PassConfig,
}

impl std::fmt::Debug for TasksFacade<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TasksFacade").finish_non_exhaustive()
    }
}

impl<'a> TasksFacade<'a> {
    #[must_use]
    pub fn new(store: &'a dyn Store, ws: &'a Workspace) -> Self {
        Self {
            store,
            ws,
            cfg: PassConfig::default(),
        }
    }

    fn tasks(&self) -> Result<Tasks<'a>> {
        Tasks::new(self.store, self.ws, self.cfg.clone())
    }

    /// `tasks.plan`: create the work item of each document's current step; replanning inserts nothing.
    pub fn plan(
        &self,
        doc_ids: Option<&[String]>,
        kinds: Option<&[String]>,
        key: Option<&str>,
    ) -> Result<Value> {
        let t = self.tasks()?;
        let req = json!({"doc_ids": opt_list(doc_ids), "kinds": opt_list(kinds)});
        task_op(self.store, self.ws, "tasks.plan", key, &req, || {
            t.plan(doc_ids, kinds)
        })
    }

    /// `tasks.next`: lease the next work item(s) to `worker` (`{id, kind, model}` or an id). The same key returns the same lease.
    pub fn next(
        &self,
        worker: &Value,
        kinds: Option<&[String]>,
        doc_id: Option<&str>,
        max_items: i64,
        lease_seconds: Option<i64>,
        key: Option<&str>,
    ) -> Result<Value> {
        let t = self.tasks()?;
        let w = worker_ref(worker)?;
        let req = json!({"worker": w, "kinds": opt_list(kinds), "doc_id": doc_id, "max_items": max_items, "lease_seconds": lease_seconds});
        task_op(self.store, self.ws, "tasks.next", key, &req, || {
            t.next(&w, kinds, doc_id, max_items, lease_seconds)
        })
    }

    /// `tasks.next` with the ingest-scale selection (`doc_ids` in order, `exclude_doc_ids`, `prescan`, `reclaim_own`). The hashed request
    /// carries `doc_ids` / `exclude_doc_ids` (sorted) / `reclaim_own` only when given, so older keys replay.
    #[allow(clippy::too_many_arguments)] // the reference's signature
    pub fn next_with(
        &self,
        worker: &Value,
        kinds: Option<&[String]>,
        doc_id: Option<&str>,
        max_items: i64,
        lease_seconds: Option<i64>,
        opts: &crate::tasks::NextOpts,
        key: Option<&str>,
    ) -> Result<Value> {
        let t = self.tasks()?;
        let w = worker_ref(worker)?;
        let mut req = json!({"worker": w, "kinds": opt_list(kinds), "doc_id": doc_id, "max_items": max_items, "lease_seconds": lease_seconds});
        if let Some(d) = &opts.doc_ids {
            req["doc_ids"] = json!(d);
        }
        if !opts.exclude_doc_ids.is_empty() {
            let mut ex = opts.exclude_doc_ids.clone();
            ex.sort_dyn();
            req["exclude_doc_ids"] = json!(ex);
        }
        if opts.reclaim_own {
            req["reclaim_own"] = json!(true);
        }
        task_op(self.store, self.ws, "tasks.next", key, &req, || {
            t.next_with(&w, kinds, doc_id, max_items, lease_seconds, opts)
        })
    }

    /// `Tasks.serveable(kinds, doc_ids, exclude_doc_ids)`: the read phase of `tasks.next`, without the write lock.
    pub fn serveable(
        &self,
        kinds: Option<&[String]>,
        doc_ids: Option<&[String]>,
        exclude_doc_ids: &[String],
    ) -> Result<std::collections::BTreeSet<String>> {
        self.tasks()?.serveable(kinds, doc_ids, exclude_doc_ids)
    }

    /// `tasks.heartbeat`: extend a live lease.
    pub fn heartbeat(
        &self,
        work_item_id: &str,
        lease_id: &str,
        extend_seconds: Option<i64>,
        key: Option<&str>,
    ) -> Result<Value> {
        let t = self.tasks()?;
        let req =
            json!({"work_item_id": work_item_id, "lease_id": lease_id, "extend_seconds": extend_seconds});
        task_op(self.store, self.ws, "tasks.heartbeat", key, &req, || {
            t.heartbeat(work_item_id, lease_id, extend_seconds)
        })
    }

    /// `tasks.submit`: a rejected answer is IN-BAND (`accepted: false`, `issues`).
    pub fn submit(
        &self,
        work_item_id: &str,
        lease_id: &str,
        response: &Value,
        key: Option<&str>,
        worker_id: Option<&str>,
        step_token: Option<&str>,
    ) -> Result<Value> {
        let t = self.tasks()?;
        // the request is only HASHED: a malformed answer is scrubbed for the hash; the answer itself reaches the validators.
        // `step_token` is part of the hash only when present (keys issued before the field existed still replay).
        let mut req = json!({"work_item_id": work_item_id, "lease_id": lease_id, "response": scrub(response, 0), "worker_id": worker_id});
        if let Some(tok) = step_token {
            req["step_token"] = scrub(&json!(tok), 0);
        }
        task_op(self.store, self.ws, "tasks.submit", key, &req, || {
            t.submit(work_item_id, lease_id, response, worker_id, step_token)
        })
    }

    /// `tasks.submit` with `answered_by` (the request's `actor.id`: who wrote the answer when it is not the lease holder).
    #[allow(clippy::too_many_arguments)] // the reference's signature
    pub fn submit_as(
        &self,
        work_item_id: &str,
        lease_id: &str,
        response: &Value,
        key: Option<&str>,
        worker_id: Option<&str>,
        step_token: Option<&str>,
        answered_by: Option<&str>,
    ) -> Result<Value> {
        let t = self.tasks()?;
        let mut req = json!({"work_item_id": work_item_id, "lease_id": lease_id, "response": scrub(response, 0), "worker_id": worker_id});
        if let Some(tok) = step_token {
            req["step_token"] = scrub(&json!(tok), 0);
        }
        // D25: who wrote the answer (the request's actor) is recorded, not hashed: a retry with another actor replays
        task_op(self.store, self.ws, "tasks.submit", key, &req, || {
            t.submit_as(
                work_item_id,
                lease_id,
                response,
                worker_id,
                step_token,
                answered_by,
            )
        })
    }

    /// `tasks.release`: give an item back.
    pub fn release(
        &self,
        work_item_id: &str,
        lease_id: &str,
        reason: &str,
        note: Option<&str>,
        key: Option<&str>,
    ) -> Result<Value> {
        let t = self.tasks()?;
        let req = json!({"work_item_id": work_item_id, "lease_id": lease_id, "reason": reason, "note": note});
        task_op(self.store, self.ws, "tasks.release", key, &req, || {
            t.release(work_item_id, lease_id, reason, note)
        })
    }

    /// `tasks.requeue` (POC extension): a human returns a `needs_attention` / `cancelled` item to the pool.
    pub fn requeue(&self, work_item_id: &str, key: Option<&str>) -> Result<Value> {
        let t = self.tasks()?;
        let req = json!({"work_item_id": work_item_id});
        task_op(self.store, self.ws, "tasks.requeue", key, &req, || {
            t.requeue(work_item_id)
        })
    }

    /// `tasks.get`: one work item.
    pub fn get(&self, work_item_id: &str, include_prompt: bool) -> Result<Value> {
        self.tasks()?.get(work_item_id, include_prompt)
    }

    /// `tasks.status`: per-document progress and the items that need attention.
    pub fn status(&self, doc_id: Option<&str>) -> Result<Value> {
        self.tasks()?.status(doc_id)
    }
}
