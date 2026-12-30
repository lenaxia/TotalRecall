//! `tks.idempotency.prune_settled` (ingest-scale, docs/DECISIONS.md IS-6): after a reconcile, delete the keys older than the retention
//! window and the receipts that protect nothing any more: `tasks.next` calls whose every lease is released (or that leased nothing) and
//! `tasks.plan` calls that created nothing. Without it `idempotency_keys` grows with every drain.

use serde_json::{Value, json};
use std::collections::BTreeSet;
use tks_store::{Store, row_str};
use tks_workspace::Workspace;

/// `-> {"expired": n, "settled": m}`; nothing without the `idempotency_keys` or `leases` table.
pub(crate) fn prune_settled(store: &dyn Store, ws: &Workspace) -> tks_store::Result<Value> {
    if !store.has_table("idempotency_keys")? || !store.has_table("leases")? {
        return Ok(json!({"expired": 0, "settled": 0}));
    }
    let expired = tks_workspace::idempotency::prune(store, ws, None)?;
    let live: BTreeSet<String> = store
        .query(
            "SELECT lease_id FROM leases WHERE released_at IS NULL ORDER BY lease_id",
            &[],
        )?
        .iter()
        .filter_map(|r| row_str(r, "lease_id").map(str::to_string))
        .collect();
    let mut drop: Vec<(String, String)> = Vec::new();
    for r in store
        .query(
            "SELECT operation, idempotency_key, result FROM idempotency_keys WHERE operation IN ('tasks.next', 'tasks.plan') \
             ORDER BY operation, idempotency_key",
            &[],
        )
        ?
    {
        let (Some(op), Some(key)) = (row_str(&r, "operation"), row_str(&r, "idempotency_key")) else { continue };
        let Some(res) = row_str(&r, "result").and_then(|t| tks_core::json::parse_str(t).ok()) else { continue };
        let settled = if op == "tasks.plan" {
            !res.get("created").is_some_and(tks_core::pyval::truthy)
        } else {
            !res.get("items").and_then(Value::as_array).into_iter().flatten().any(|it| {
                it.pointer("/lease/lease_id").and_then(Value::as_str).is_some_and(|l| live.contains(l))
            })
        };
        if settled {
            drop.push((op.to_string(), key.to_string()));
        }
    }
    if !drop.is_empty() {
        tks_store::in_transaction(store, || {
            for (op, key) in &drop {
                store.execute(
                    "DELETE FROM idempotency_keys WHERE operation=? AND idempotency_key=?",
                    &[json!(op), json!(key)],
                )?;
            }
            Ok(())
        })?;
    }
    Ok(json!({"expired": expired, "settled": drop.len()}))
}
