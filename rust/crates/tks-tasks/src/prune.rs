//! Retention of `work_item_responses` (sources-prune RS-1..RS-4): policy `retention.keep_responses_days` takes effect.
//!
//! A response row is the audit of one submission (accepted or not). Its readers are the work-item protocol itself:
//!
//! * `next_seq` numbers the next submission of an item by `COUNT(*)` of its rows, so an item loses either ALL its rows or none
//!   (a partial delete would hand out an attempt number that is still taken);
//! * `did_earlier_pass` (policy `lease.independent_review`) asks whether a worker answered an extraction step of a document, so no row
//!   of a document goes while any work item of that document is still open (`pending`, `leased`, `needs_attention`);
//! * the acceptance check of `take` reads the rows of an OPEN item only.
//!
//! Nothing else reads them (no undo, replay or registry path does). So the rule: every row of a work item is deleted when the item is
//! settled (`submitted` or `cancelled`), every work item of its document is settled too, and the item's NEWEST row is older than
//! `keep_responses_days` days (strictly before `now - days`). An item that `passes redo` reopened is `pending` again and keeps its
//! rows. `keep_responses_days` <= 0 turns pruning off (keep everything); unset it is 90, the policy default.

use serde_json::{Value, json};
use tks_store::{Result, Store, in_transaction, row_i64};
use tks_workspace::Workspace;

/// The work-item states that take no further submission until a person or `passes redo` reopens the item.
pub const SETTLED: [&str; 2] = ["submitted", "cancelled"];

/// The selection: the work items whose rows go, with the cutoff as the only parameter.
const ELIGIBLE: &str = "SELECT r.work_item_id AS work_item_id FROM work_item_responses r \
     JOIN work_items w ON w.work_item_id = r.work_item_id \
     WHERE w.state IN ('submitted', 'cancelled') \
       AND (w.doc_id IS NULL OR NOT EXISTS (SELECT 1 FROM work_items o WHERE o.doc_id = w.doc_id \
            AND o.state NOT IN ('submitted', 'cancelled'))) \
     GROUP BY r.work_item_id HAVING MAX(r.submitted_at) < ?";

/// The cutoff of a policy value at `now` (epoch seconds): `None` when pruning is off.
#[must_use]
pub fn cutoff(days: i64, now: i64) -> Option<String> {
    (days > 0).then(|| tks_workspace::iso(now.saturating_sub(days.saturating_mul(86_400))))
}

/// `{keep_responses_days, cutoff, dry_run, items, rows, bytes, deleted, remaining}` for the workspace's policy at its clock: the
/// rows the rule selects, their response and issue bytes, and (unless `dry_run`) deletes them in one transaction.
pub fn prune_responses(store: &dyn Store, ws: &Workspace, dry_run: bool) -> Result<Value> {
    prune_at(
        store,
        ws.policies.retention.keep_responses_days,
        ws.now_epoch(),
        dry_run,
    )
}

/// [`prune_responses`] with the policy value and the clock given.
pub fn prune_at(store: &dyn Store, days: i64, now: i64, dry_run: bool) -> Result<Value> {
    let total = |s: &dyn Store| -> Result<i64> {
        Ok(s.query("SELECT COUNT(*) n FROM work_item_responses", &[])?
            .first()
            .and_then(|r| row_i64(r, "n"))
            .unwrap_or(0))
    };
    let have = store.has_table("work_item_responses")? && store.has_table("work_items")?;
    let cut = cutoff(days, now);
    let mut out = json!({"keep_responses_days": days, "cutoff": cut, "dry_run": dry_run, "items": 0, "rows": 0, "bytes": 0,
                         "deleted": 0, "remaining": if have { total(store)? } else { 0 }});
    let (Some(cut), true) = (cut, have) else {
        return Ok(out);
    };
    let sel = store.query(
        &format!(
            "SELECT COUNT(DISTINCT r.work_item_id) items, COUNT(*) n, \
             COALESCE(SUM(LENGTH(r.response) + LENGTH(r.issues)), 0) b FROM work_item_responses r \
             WHERE r.work_item_id IN ({ELIGIBLE})"
        ),
        &[json!(cut)],
    )?;
    let g = |k: &str| sel.first().and_then(|r| row_i64(r, k)).unwrap_or(0);
    let (items, rows, bytes) = (g("items"), g("n"), g("b"));
    out["items"] = json!(items);
    out["rows"] = json!(rows);
    out["bytes"] = json!(bytes);
    if dry_run || rows == 0 {
        return Ok(out);
    }
    let deleted = in_transaction(store, || {
        store.execute(
            &format!("DELETE FROM work_item_responses WHERE work_item_id IN ({ELIGIBLE})"),
            &[json!(cut)],
        )
    })?;
    out["deleted"] = json!(deleted);
    out["remaining"] = json!(total(store)?);
    Ok(out)
}

/// One line of the report: `responses: 12 rows of 4 settled work items older than 90 days (31,200 B) deleted; 3,378 kept`.
#[must_use]
pub fn line(r: &Value) -> String {
    let n = |k: &str| r[k].as_i64().unwrap_or(0);
    if r["cutoff"].is_null() {
        return format!(
            "responses: pruning off (retention.keep_responses_days {}); {} kept",
            n("keep_responses_days"),
            n("remaining")
        );
    }
    let verb = if r["dry_run"] == true {
        "would be deleted"
    } else {
        "deleted"
    };
    let kept = if r["dry_run"] == true {
        n("remaining") - n("rows")
    } else {
        n("remaining")
    };
    format!(
        "responses: {} rows of {} settled work items older than {} days (before {}, {} B) {verb}; {kept} kept",
        n("rows"),
        n("items"),
        n("keep_responses_days"),
        r["cutoff"].as_str().unwrap_or(""),
        n("bytes")
    )
}

#[cfg(test)]
mod tests {
    use super::{cutoff, line, prune_at};
    use serde_json::json;
    use tks_store::{OpenMode, SqliteStore, Store};

    const DAY: i64 = 86_400;

    /// 2030-06-01T00:00:00Z
    const NOW: i64 = 1_906_502_400;

    fn store() -> (tempfile::TempDir, SqliteStore) {
        let d = tempfile::tempdir().expect("tempdir");
        let s = SqliteStore::open(d.path().join("t.db"), OpenMode::ReadWrite, "2030-06-01T00:00:00Z")
            .expect("store");
        (d, s)
    }

    fn item(s: &SqliteStore, id: &str, kind: &str, state: &str, doc: Option<&str>) {
        s.execute(
            "INSERT INTO work_items (work_item_id, kind, state, template_id, template_version, response_schema_id, \
             response_schema_version, inputs, priority, attempts, max_attempts, depends_on, doc_id, state_digest, created_at, updated_at) \
             VALUES (?, ?, ?, 't', 1, 's', 1, '{}', 50, 1, 3, '[]', ?, 'x', '2029-01-01T00:00:00Z', '2029-01-01T00:00:00Z')",
            &[json!(id), json!(kind), json!(state), json!(doc)],
        )
        .expect("item");
    }

    fn response(s: &SqliteStore, item: &str, attempt: i64, at: i64, body: &str) {
        s.execute(
            "INSERT INTO work_item_responses (response_id, work_item_id, attempt, worker_id, accepted, response, issues, submitted_at) \
             VALUES (?, ?, ?, 'w-orchid', 1, ?, '[]', ?)",
            &[json!(format!("{item}-{attempt}")), json!(item), json!(attempt), json!(body), json!(tks_workspace::iso(at))],
        )
        .expect("response");
    }

    fn left(s: &SqliteStore, item: &str) -> i64 {
        s.query(
            "SELECT COUNT(*) n FROM work_item_responses WHERE work_item_id=?",
            &[json!(item)],
        )
        .expect("count")[0]["n"]
            .as_i64()
            .unwrap_or(-1)
    }

    /// The class (RS-2): a response row goes only when its work item and every work item of its document are settled and the item's
    /// newest row is older than the policy's days; an item loses all its rows or none. Variants differ in kind, state, document,
    /// age, attempts and position; near-misses (open, reopened, a sibling still open, the boundary second, a fresh last attempt, the
    /// policy at 0) keep every row.
    /// `(item, kind, state, doc, ages of its rows in seconds, rows left after the prune)`
    type Case<'a> = (&'a str, &'a str, &'a str, Option<&'a str>, &'a [i64], i64);

    #[test]
    #[allow(clippy::too_many_lines)]
    fn class_settled_old_responses_are_pruned_and_nothing_an_open_item_needs() {
        let (_d, s) = store();
        let cases: &[Case<'_>] = &[
            (
                "wi_answered_old",
                "extract_chunk",
                "submitted",
                Some("doc-kestrel"),
                &[100 * DAY, 95 * DAY],
                0,
            ),
            (
                "wi_cancelled_old",
                "review_chunk",
                "cancelled",
                Some("doc-kestrel"),
                &[200 * DAY],
                0,
            ),
            (
                "wi_answered_recent",
                "categorize_document",
                "submitted",
                Some("doc-heron"),
                &[10 * DAY],
                1,
            ),
            (
                "wi_last_attempt_fresh",
                "extract_chunk",
                "submitted",
                Some("doc-heron"),
                &[120 * DAY, 30 * DAY],
                2,
            ),
            (
                "wi_boundary_second",
                "extract_chunk",
                "submitted",
                Some("doc-ibis"),
                &[90 * DAY],
                1,
            ),
            (
                "wi_one_second_older",
                "extract_chunk",
                "submitted",
                Some("doc-jacana"),
                &[90 * DAY + 1],
                0,
            ),
            (
                "wi_open_pending",
                "extract_chunk",
                "pending",
                Some("doc-lark"),
                &[300 * DAY],
                1,
            ),
            (
                "wi_open_leased",
                "review_chunk",
                "leased",
                Some("doc-lark"),
                &[300 * DAY],
                1,
            ),
            (
                "wi_needs_attention",
                "extract_chunk",
                "needs_attention",
                Some("doc-merlin"),
                &[300 * DAY],
                1,
            ),
            // reopened by `passes redo`: pending again
            (
                "wi_reopened",
                "extract_chunk",
                "pending",
                Some("doc-nene"),
                &[300 * DAY, 250 * DAY],
                2,
            ),
            // settled, but its document still has an open review step: independent review reads it
            (
                "wi_sibling_open_extract",
                "extract_chunk",
                "submitted",
                Some("doc-osprey"),
                &[300 * DAY],
                1,
            ),
            (
                "wi_sibling_open_review",
                "review_chunk",
                "pending",
                Some("doc-osprey"),
                &[],
                0,
            ),
            // no document at all
            (
                "wi_no_doc",
                "categorize_document",
                "submitted",
                None,
                &[400 * DAY],
                0,
            ),
        ];
        for (id, kind, state, doc, ages, _) in cases {
            item(&s, id, kind, state, *doc);
            for (k, a) in ages.iter().enumerate() {
                response(
                    &s,
                    id,
                    i64::try_from(k).unwrap_or(0) + 1,
                    NOW - a,
                    &format!("{{\"records\": [\"{id}\"]}}"),
                );
            }
        }
        let before = s
            .query("SELECT COUNT(*) n FROM work_item_responses", &[])
            .expect("n")[0]["n"]
            .as_i64()
            .unwrap_or(0);
        let dry = prune_at(&s, 90, NOW, true).expect("dry");
        assert_eq!(dry["rows"], json!(5), "{dry}");
        assert_eq!(dry["items"], json!(4), "{dry}");
        assert_eq!(dry["deleted"], json!(0));
        assert_eq!(
            s.query("SELECT COUNT(*) n FROM work_item_responses", &[])
                .expect("n")[0]["n"]
                .as_i64(),
            Some(before),
            "a dry run deletes nothing"
        );
        let r = prune_at(&s, 90, NOW, false).expect("prune");
        assert_eq!(r["deleted"], json!(5), "{r}");
        assert_eq!(r["remaining"], json!(before - 5));
        for (id, _, _, _, _, want) in cases {
            assert_eq!(left(&s, id), *want, "{id}");
        }
        // idempotent: the second run finds nothing
        assert_eq!(prune_at(&s, 90, NOW, false).expect("again")["deleted"], json!(0));
        // the line names the counts
        assert!(
            line(&r).starts_with("responses: 5 rows of 4 settled work items older than 90 days"),
            "{}",
            line(&r)
        );
    }

    /// Unset is the policy default (90); 0 and negative turn pruning off; corpus growth (unrelated fresh items) changes nothing.
    #[test]
    fn class_keep_responses_days_zero_or_negative_keeps_everything() {
        let (_d, s) = store();
        item(&s, "wi_old", "extract_chunk", "submitted", Some("doc-petrel"));
        response(&s, "wi_old", 1, NOW - 1000 * DAY, "{}");
        for days in [0, -1, -30] {
            let r = prune_at(&s, days, NOW, false).expect("off");
            assert_eq!(r["cutoff"], json!(null));
            assert_eq!(r["deleted"], json!(0));
            assert!(line(&r).starts_with("responses: pruning off"), "{}", line(&r));
        }
        assert_eq!(left(&s, "wi_old"), 1);
        assert_eq!(
            tks_workspace::WorkspacePolicies::default()
                .retention
                .keep_responses_days,
            90,
            "unset keeps the policy default"
        );
        for k in 0..20 {
            let id = format!("wi_fresh_{k}");
            item(
                &s,
                &id,
                "extract_chunk",
                "submitted",
                Some(&format!("doc-quail-{k}")),
            );
            response(&s, &id, 1, NOW - DAY, "{}");
        }
        let r = prune_at(&s, 90, NOW, false).expect("prune");
        assert_eq!(r["deleted"], json!(1));
        assert_eq!(r["remaining"], json!(20));
        assert_eq!(cutoff(90, NOW).as_deref(), Some("2030-03-03T00:00:00Z"));
        assert_eq!(cutoff(0, NOW), None);
    }

    /// After a prune, a reopened item numbers its next submission from 1 again and the UNIQUE `(work_item_id, attempt)` holds: an item
    /// loses all its rows, never a prefix.
    #[test]
    fn class_pruned_item_reopened_numbers_from_one_without_a_clash() {
        let (_d, s) = store();
        item(&s, "wi_redo", "extract_chunk", "submitted", Some("doc-rail"));
        for a in 1..=3 {
            response(&s, "wi_redo", a, NOW - (100 + a) * DAY, "{}");
        }
        assert_eq!(prune_at(&s, 90, NOW, false).expect("prune")["deleted"], json!(3));
        // `next_seq`: COUNT(*) + 1
        let next = s
            .query(
                "SELECT COUNT(*) n FROM work_item_responses WHERE work_item_id='wi_redo'",
                &[],
            )
            .expect("n")[0]["n"]
            .as_i64()
            .unwrap_or(0)
            + 1;
        response(&s, "wi_redo", next, NOW, "{}");
        assert_eq!(left(&s, "wi_redo"), 1);
    }
}
