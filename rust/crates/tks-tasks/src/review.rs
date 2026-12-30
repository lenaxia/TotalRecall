//! Corrections and rejects of the independent review (pass 3), decision XF-7 (`tks/passes_independent.py` `validate_edits`,
//! `apply_edits`): the reviewer edits the listed pass-2 items, reconcile applies the edits to copies; the stored files never change.

use crate::session::{ChunkInfo, Session};
use serde_json::{Map, Value, json};
use std::collections::BTreeSet;
use std::sync::OnceLock;
use tks_dates::pyre::Regex;
use tks_ontology::py_repr;
use tks_ontology::show;
use tks_validate::commitments::{KINDS, STATUSES};

/// `EDIT_FIELDS`: what a correction may change (records).
pub const EDIT_FIELDS: [&str; 8] = [
    "kind",
    "status",
    "owner",
    "subject",
    "due",
    "due_raw",
    "date_direction",
    "text",
];
/// `EDIT_KEYS`: the answer keys of the edits.
pub const EDIT_KEYS: [&str; 2] = ["corrections", "rejects"];
const DIRECTIONS: [&str; 3] = ["past", "future", "unknown"];

fn id_rx() -> &'static Regex {
    static CELL: OnceLock<Regex> = OnceLock::new();
    CELL.get_or_init(|| {
        Regex::new_py(r"^\s*([RF])\s*([0-9]{1,4})\s*$", true).unwrap_or_else(|_| Regex::never())
    })
}

/// `_ID.match(id)` -> the normalised id (`R` / `F` upper-cased, the digits as written).
fn norm_id(v: Option<&Value>) -> Option<String> {
    let s: Vec<char> = v?.as_str()?.chars().collect();
    let m = id_rx().match_start(&s)?;
    let g = |i: usize| {
        m.span(i)
            .map(|(a, b)| s[a..b].iter().collect::<String>())
            .unwrap_or_default()
    };
    Some(g(1).to_uppercase() + &g(2))
}

use tks_textnorm::py_strip as strip;

fn head(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

/// `_listed_ids(sess, chunk)`: the ids the review prompt lists without a `p3` tag (`F1..` facts, then `R1..` records of the pass-2
/// answer).
fn listed_ids(sess: &Session<'_>, chunk: &ChunkInfo) -> Vec<String> {
    let r = sess
        .load_resp("pass2", &chunk.id)
        .and_then(|st| st.get("response").cloned())
        .unwrap_or(Value::Null);
    let mut out = Vec::new();
    for (key, tag) in [("facts", "F"), ("records", "R")] {
        if let Some(a) = r.get(key).and_then(Value::as_array) {
            out.extend((1..=a.len()).map(|k| format!("{tag}{k}")));
        }
    }
    out
}

fn sorted_join(v: &[&str]) -> String {
    let mut s: Vec<&str> = v.to_vec();
    s.sort_unstable();
    s.join(", ")
}

/// `validate_edits(sess, chunk, obj, ctext)`: `(corrections, rejects, errors)` of an independent pass-3 answer, each entry
/// normalised (`id` upper case).
#[allow(clippy::too_many_lines)] // follows the reference check by check
pub fn validate_edits(
    sess: &Session<'_>,
    chunk: &ChunkInfo,
    obj: &Map<String, Value>,
    ctext: &str,
    reg: &dyn tks_ontology::EntityRegistry,
) -> (Vec<Value>, Vec<Value>, Vec<String>) {
    let (mut errs, mut corr, mut rej) = (Vec::new(), Vec::new(), Vec::new());
    let listed = listed_ids(sess, chunk);
    let mut listed_sorted: Vec<&str> = listed.iter().map(String::as_str).collect();
    listed_sorted.sort_unstable();
    let listed_txt = if listed_sorted.is_empty() {
        "none".to_string()
    } else {
        listed_sorted.join(", ")
    };
    let mut seen: BTreeSet<(String, String)> = BTreeSet::new();
    for key in EDIT_KEYS {
        if obj.get(key).is_some_and(|v| !v.is_null() && !v.is_array()) {
            errs.push(format!("{key} must be a list"));
        }
    }
    let list = |key: &str| {
        obj.get(key)
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default()
    };
    for (i, c) in list("corrections").iter().enumerate() {
        let w = format!("corrections[{i}]");
        let Some(c) = c.as_object() else {
            errs.push(format!("{w}: must be an object"));
            continue;
        };
        let cid = norm_id(c.get("id"));
        let Some(cid) = cid.filter(|x| listed.contains(x)) else {
            errs.push(format!(
                "{w}: id {} is not an item listed for this chunk ({listed_txt})",
                show(c.get("id").unwrap_or(&Value::Null))
            ));
            continue;
        };
        if cid.starts_with('F') {
            errs.push(format!(
                "{w}: {cid} is a fact; facts can be rejected, not corrected"
            ));
            continue;
        }
        let field = c
            .get("field")
            .and_then(Value::as_str)
            .filter(|f| EDIT_FIELDS.contains(f));
        let Some(field) = field else {
            errs.push(format!("{w}: field must be one of {}", EDIT_FIELDS.join(", ")));
            continue;
        };
        let reason = c
            .get("reason")
            .and_then(Value::as_str)
            .filter(|r| !strip(r).is_empty());
        let Some(reason) = reason else {
            errs.push(format!("{w}: a reason is required"));
            continue;
        };
        let value = c.get("value");
        if value.is_some_and(|v| !v.is_null() && !v.is_string()) {
            errs.push(format!("{w}: value must be a string or null"));
            continue;
        }
        let v: Option<&str> = value.and_then(Value::as_str).map(strip);
        let vs = v.unwrap_or("");
        let fail = match field {
            "kind" if !v.is_some_and(|x| KINDS.contains(&x)) => {
                Some(format!("{w}: kind must be one of {}", sorted_join(&KINDS)))
            }
            "status" if !v.is_some_and(|x| STATUSES.contains(&x)) => {
                Some(format!("{w}: status must be one of {}", sorted_join(&STATUSES)))
            }
            "due" if v.is_some_and(|x| !tks_dates::is_iso_date_str(x)) => Some(format!(
                "{w}: due must be YYYY-MM-DD or null (a date without a year goes into due_raw)"
            )),
            "date_direction" if v.is_some_and(|x| !DIRECTIONS.contains(&x)) => Some(format!(
                "{w}: date_direction must be past, future, unknown or null"
            )),
            "due_raw" if !vs.is_empty() && !tks_textnorm::quote_in_text(vs, ctext) => Some(format!(
                "{w}: due_raw {} is not written in this chunk",
                py_repr(&head(vs, 40))
            )),
            "owner" if !vs.is_empty() && !tks_owner_rule::owner_supported(vs, ctext, "", Some(reg)) => Some(
                format!("{w}: owner {} is not named in this chunk", py_repr(&head(vs, 40))),
            ),
            "text" | "kind" | "status" if vs.is_empty() => Some(format!("{w}: {field} cannot be empty")),
            _ => None,
        };
        if let Some(e) = fail {
            errs.push(e);
            continue;
        }
        if !seen.insert((cid.clone(), field.to_string())) {
            errs.push(format!("{w}: {cid} {field} is corrected twice"));
            continue;
        }
        corr.push(
            json!({"id": cid, "field": field, "value": if vs.is_empty() { Value::Null } else { json!(vs) },
                         "reason": head(strip(reason), 300)}),
        );
    }
    let mut rej_ids: BTreeSet<String> = BTreeSet::new();
    for (i, c) in list("rejects").iter().enumerate() {
        let w = format!("rejects[{i}]");
        let Some(c) = c.as_object() else {
            errs.push(format!("{w}: must be an object"));
            continue;
        };
        let Some(cid) = norm_id(c.get("id")).filter(|x| listed.contains(x)) else {
            errs.push(format!(
                "{w}: id {} is not an item listed for this chunk ({listed_txt})",
                show(c.get("id").unwrap_or(&Value::Null))
            ));
            continue;
        };
        let Some(reason) = c
            .get("reason")
            .and_then(Value::as_str)
            .filter(|r| !strip(r).is_empty())
        else {
            errs.push(format!("{w}: a reason is required"));
            continue;
        };
        if !rej_ids.insert(cid.clone()) {
            continue;
        }
        rej.push(json!({"id": cid, "reason": head(strip(reason), 300)}));
    }
    if corr
        .iter()
        .any(|c| c["id"].as_str().is_some_and(|i| rej_ids.contains(i)))
    {
        errs.push("an item is both corrected and rejected: keep one".into());
    }
    (corr, rej, errs)
}

/// `apply_edits(stored)`: the corrections and rejects of every pass-3 answer applied to the pass-2 answer of the same chunk ->
/// (stored list with edited copies of the pass-2 answers, log `[{chunk, id, action, field?, old?, new?, reason}]`).
#[must_use]
pub fn apply_edits(stored: &[Value]) -> (Vec<Value>, Vec<Value>) {
    let mut edits: Map<String, Value> = Map::new();
    for s in stored {
        let resp = s.get("response").filter(|r| r.is_object());
        let has = |k: &str| resp.and_then(|r| r.get(k)).is_some_and(tks_core::pyval::truthy);
        if s.get("stage").and_then(Value::as_str) == Some("pass3")
            && (has("corrections") || has("rejects"))
            && let (Some(c), Some(r)) = (s.get("chunk").and_then(Value::as_str), resp)
        {
            edits.insert(c.to_string(), r.clone());
        }
    }
    if edits.is_empty() {
        return (stored.to_vec(), Vec::new());
    }
    let (mut log, mut out) = (Vec::new(), Vec::new());
    for s in stored {
        let chunk = s.get("chunk").and_then(Value::as_str).unwrap_or("");
        let e = if s.get("stage").and_then(Value::as_str) == Some("pass2") {
            edits.get(chunk)
        } else {
            None
        };
        let (Some(e), Some(resp0)) = (e, s.get("response").and_then(Value::as_object)) else {
            out.push(s.clone());
            continue;
        };
        let mut resp = resp0.clone();
        let facts: Vec<Value> = resp
            .get("facts")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let mut recs: Vec<Value> = resp
            .get("records")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let list = |k: &str| e.get(k).and_then(Value::as_array).cloned().unwrap_or_default();
        let idx = |c: &Value| -> Option<(char, usize)> {
            let id = c.get("id")?.as_str()?;
            let mut cs = id.chars();
            let t = cs.next()?;
            let k: usize = cs.as_str().parse().ok()?;
            Some((t, k.checked_sub(1)?))
        };
        for c in list("corrections") {
            let Some(('R', k)) = idx(&c) else { continue };
            let Some(Value::Object(r)) = recs.get_mut(k) else {
                continue;
            };
            let field = c.get("field").and_then(Value::as_str).unwrap_or("").to_string();
            let new = c.get("value").cloned().unwrap_or(Value::Null);
            let old = r.get(&field).cloned().unwrap_or(Value::Null);
            r.insert(field.clone(), new.clone());
            if field == "due" && tks_core::pyval::truthy(&new) {
                r.insert("due_raw".into(), Value::Null); // the reviewer's day replaces the written text the resolver would read again
            }
            let reason = c.get("reason").cloned().unwrap_or(Value::Null);
            let entry = json!({"field": field, "old": old, "new": new, "reason": reason});
            match r.get_mut("review_corrected") {
                Some(Value::Array(a)) => a.push(entry),
                _ => {
                    r.insert("review_corrected".into(), json!([entry]));
                }
            }
            log.push(json!({"chunk": chunk, "id": c["id"], "action": "correct", "field": field, "old": old, "new": new,
                            "reason": reason}));
        }
        let rejects = list("rejects");
        let ids_of = |t: char| -> BTreeSet<usize> {
            rejects
                .iter()
                .filter_map(|c| idx(c).filter(|(x, _)| *x == t).map(|(_, k)| k))
                .collect()
        };
        let (drop_r, drop_f) = (ids_of('R'), ids_of('F'));
        for c in &rejects {
            log.push(json!({"chunk": chunk, "id": c["id"], "action": "reject", "reason": c.get("reason").cloned().unwrap_or(Value::Null)}));
        }
        let keep = |v: Vec<Value>, d: &BTreeSet<usize>| -> Vec<Value> {
            v.into_iter()
                .enumerate()
                .filter(|(k, _)| !d.contains(k))
                .map(|(_, x)| x)
                .collect()
        };
        recs = keep(recs, &drop_r);
        resp.insert("records".into(), Value::Array(recs));
        resp.insert("facts".into(), Value::Array(keep(facts, &drop_f)));
        let mut s2 = s.as_object().cloned().unwrap_or_default();
        s2.insert("response".into(), Value::Object(resp));
        out.push(Value::Object(s2));
    }
    (out, log)
}
