//! OW-1 (blind audit #10 W10K-08, "which of OUR services ..."): the reader's team and what it owns.
//!
//! A question that asks `which of our ...` / `any of my team's ...` / `what do we own` asks about the set of things the reader's team
//! owns, and the answer has to intersect a list (the services still on V1) with that set. No search brings the ownership statement (`<Team> own A, B and C`): it names the
//! team, and the question does not. This step reads the reader's team from the registry and gives the team's ownership statement
//! as a row of the page:
//!
//! - the reader is the workspace owner (`policies.owner`); the team is the Team entity the reader is a member of (`member_of`), else
//!   the Team entity that owns the most of what the reader owns (`owns` facts of both on the same entity);
//! - the statement is the document with the most distinct `owns` facts of the team (the newest first on a tie): a list of what it
//!   owns. Its `owns` rows join the page like a status row ([`W_OURS`]), at most [`OURS_ROWS`].
//!
//! Only the registry's structure is read (entity types, `owns` / `member_of` facts, the owner login): no name in code.

use super::{Run, s};
use serde_json::{Map, Value, json};
use tks_core::ErrorCode;
use tks_sdk::{Tks, TksError};
use tks_store::Store as _;

/// The read source of the reader's team (not an operation of the dispatcher).
pub const OURS_OP: &str = "recall.ours";
/// The boost of the team's ownership rows (as a status row's).
pub(crate) const W_OURS: f64 = 1.0;
/// At most this many ownership rows join the page.
pub(crate) const OURS_ROWS: usize = 2;

fn store_err(e: impl std::fmt::Display) -> TksError {
    TksError::new(ErrorCode::Internal, format!("{OURS_OP}: {e}"))
}

fn g(r: &Map<String, Value>, k: &str) -> String {
    r.get(k).and_then(Value::as_str).unwrap_or("").to_string()
}

/// The reader's team and its ownership statement: `{team, name, doc}` (all empty when the workspace has no owner, the owner no team,
/// or the team no `owns` fact); `until`: no document after that day.
///
/// # Errors
/// A store error as `INTERNAL`.
pub fn ours(tks: &Tks, req: &Value) -> Result<Value, TksError> {
    let none = json!({"team": "", "name": "", "doc": ""});
    let Some(reader) = tks.with_dispatcher(|x| x.tks.ws.policies.owner.clone())? else {
        return Ok(none);
    };
    let until = req.get("until").and_then(Value::as_str).unwrap_or("9999-12-31");
    let until = until.get(..10).unwrap_or(until).to_string();
    let q = |sql: &str, p: &[Value]| -> Result<Vec<Map<String, Value>>, TksError> {
        tks.with_dispatcher(|d| d.tks.store.query(sql, p))?
            .map_err(store_err)
    };
    let member = q(
        "SELECT e.entity_id AS team, e.name FROM facts f JOIN entities e ON e.entity_id = f.object_entity_id AND e.type_id = 'Team' \
         WHERE f.subject = ?1 AND f.predicate = 'member_of' GROUP BY e.entity_id ORDER BY count(*) DESC, e.entity_id LIMIT 1",
        &[json!(reader)],
    )?;
    let team = if member.is_empty() {
        q(
            "SELECT e.entity_id AS team, e.name FROM facts f1 JOIN facts f2 ON f2.object_entity_id = f1.object_entity_id AND \
             f2.predicate = 'owns' JOIN entities e ON e.entity_id = f2.subject AND e.type_id = 'Team' WHERE f1.subject = ?1 AND \
             f1.predicate = 'owns' AND f1.object_entity_id IS NOT NULL GROUP BY e.entity_id ORDER BY count(DISTINCT \
             f2.object_entity_id) DESC, e.entity_id LIMIT 1",
            &[json!(reader)],
        )?
    } else {
        member
    };
    let Some(t) = team.first() else {
        return Ok(none);
    };
    let (id, name) = (g(t, "team"), g(t, "name"));
    let doc = q(
        "SELECT coalesce(f.doc_id, replace(f.source_doc, '.md', '')) AS doc, count(DISTINCT f.object_entity_id) AS n, max(r.anchor_date) AS day FROM \
         facts f JOIN document_revisions r ON r.doc_id = coalesce(f.doc_id, replace(f.source_doc, '.md', '')) JOIN documents d ON d.doc_id = r.doc_id \
         AND d.current_revision = r.revision WHERE f.subject = ?1 AND f.predicate = 'owns' AND r.anchor_date <= ?2 GROUP BY doc \
         ORDER BY n DESC, day DESC, doc LIMIT 1",
        &[json!(id), json!(until)],
    )?;
    let doc = doc.first().map(|r| g(r, "doc")).unwrap_or_default();
    Ok(json!({"team": if doc.is_empty() { String::new() } else { id }, "name": name, "doc": doc}))
}

/// Does the question ask which of the reader's own team's things (`which of our services`, `any of my team's checks`, `what do we
/// own`)? `of` + a group possessive (`of our`, `of ours`), `of my` + a group noun, or `we` + the ownership verb; the words are in
/// `data/cues.json` (`ours`, `ours_group`, `ours_own`). A plain `our` (`our tickets`, `our target date`) asks no such subset.
#[must_use]
pub fn asks_ours(question: &str) -> bool {
    let w = super::toks(question);
    let c = &super::cues().ours;
    let (poss, group, own) = (&c[0], &c[1], &c[2]);
    w.windows(2).any(|p| p[0] == "of" && poss.contains(&p[1]))
        || w.windows(3)
            .any(|p| p[0] == "of" && p[1] == "my" && group.contains(&p[2]))
        || w.windows(2).any(|p| p[0] == "we" && own.contains(&p[1]))
}

/// The ownership rows of the reader's team for the page: the `owns` rows of the team's ownership statement, at most [`OURS_ROWS`].
pub(crate) fn rows(run: &mut Run<'_>, as_of: Option<&str>) -> Vec<Value> {
    let mut req = json!({});
    if let Some(d) = as_of {
        req["until"] = json!(d);
    }
    let r = run.call(OURS_OP, req);
    let (team, name, doc) = (s(&r, "team"), s(&r, "name"), s(&r, "doc"));
    if team.is_empty() || doc.is_empty() {
        return Vec::new();
    }
    let (team, name, doc) = (team.to_string(), name.to_string(), doc.to_string());
    run.search(&format!("{name} own"), 20, "any", &[("doc", json!([doc]))])
        .into_iter()
        .filter(|x| s(x, "predicate") == "owns" && s(x, "subject") == team)
        .take(OURS_ROWS)
        .collect()
}
