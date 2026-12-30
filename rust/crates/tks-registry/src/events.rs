//! The registry log as events (`tks/registry_events.py`): what the replay applies, the order hazard, stored lines -> ids, the v1
//! line migration and the listing.
//!
//! Keys an event reads (R) and writes (W), used only for the order hazard:
//! `alias` R entity W alias:surface; `new_entity` W entity, alias:surface; `noise` W noise:surface; `retype` R entity W type:entity;
//! `split` R entity:source W entity:new, alias:each moved alias; `merge` R entity:into W entity:source, alias:each
//! source alias, each form the target took (`added`), the source's name and id; `alias_remove` R entity W alias:each; `junk` W `claim:<claim_key>`;
//! `auto_*`, `revert`: none (an automatic decision's effects are its `alias` / `new_entity` lines).

use crate::log::{Event, parse, reverted_ids};
use crate::{Result, err, k, text, truthy};
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use tks_core::pyval::{py_json_dumps, py_repr_str};
use tks_core::{Error, ErrorCode};

/// The events the replay applies, in log order: not reverts, not reverted.
#[must_use]
pub fn live(events: &[Event]) -> Vec<&Event> {
    let rv = reverted_ids(events);
    events
        .iter()
        .filter(|e| !e.is_revert() && !rv.contains(&e.event_id))
        .collect()
}

/// `{event id: event}` (the last line with an id wins, as a dict comprehension does).
#[must_use]
pub fn by_id(events: &[Event]) -> HashMap<&str, &Event> {
    events.iter().map(|e| (e.event_id.as_str(), e)).collect()
}

/// Live events of `status` whose fields equal `matches` (newest last).
#[must_use]
pub fn find<'a>(events: &'a [Event], status: &str, matches: &[(&str, &Value)]) -> Vec<&'a Event> {
    live(events)
        .into_iter()
        .filter(|e| {
            e.status() == Some(status)
                && matches
                    .iter()
                    .all(|(key, v)| e.ev.get(*key).unwrap_or(&Value::Null) == *v)
        })
        .collect()
}

/// Event ids of stored log lines (`review_audit.before_json.log_lines`, an automatic decision's `log_lines`). A line with an
/// `event_id` is that event; an older line is found by its text: the newest occurrence not reverted and not already taken. Lines no
/// longer in the log are skipped.
#[must_use]
pub fn resolve_lines(events: &[Event], lines: &[Value]) -> Vec<String> {
    let ids = by_id(events);
    let rv = reverted_ids(events);
    let mut taken: Vec<String> = Vec::new();
    for ln in lines {
        let Value::String(s) = ln else { continue };
        let Ok(parsed) = tks_core::json::parse_str(s) else {
            continue;
        };
        let eid = parsed
            .as_object()
            .and_then(|m| m.get("event_id"))
            .and_then(Value::as_str)
            .filter(|x| !x.is_empty());
        if let Some(eid) = eid
            && ids.contains_key(eid)
        {
            if !taken.iter().any(|t| t == eid) {
                taken.push(eid.to_string());
            }
            continue;
        }
        for e in events.iter().rev() {
            if e.raw == *s && !rv.contains(&e.event_id) && !taken.contains(&e.event_id) {
                taken.push(e.event_id.clone());
                break;
            }
        }
    }
    taken
}

/// `(reads, writes)` of one event: sets of `entity:<id>`, `alias:<surface>`, `type:<id>`, `noise:<surface>`, `claim:<key>`.
#[must_use]
pub fn keys(ev: &Map<String, Value>) -> (BTreeSet<String>, BTreeSet<String>) {
    let mut r = BTreeSet::new();
    let mut w = BTreeSet::new();
    let st = text(ev, "status").unwrap_or("");
    let eid = ev.get("entity_id").filter(|v| tks_core::pyval::truthy(v));
    let eid_s = eid.map(tks_core::pyval::py_str);
    let surface = ev.get("surface").filter(|v| tks_core::pyval::truthy(v));
    let aliases = || {
        ev.get("aliases")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .map(|a| format!("alias:{}", k(Some(a))))
    };
    match st {
        "alias" if surface.is_some() => {
            if let Some(e) = &eid_s {
                r.insert(format!("entity:{e}"));
            }
            w.insert(format!("alias:{}", k(surface)));
        }
        "new_entity" if eid_s.is_some() => {
            w.insert(format!("entity:{}", eid_s.as_deref().unwrap_or_default()));
            if surface.is_some() {
                w.insert(format!("alias:{}", k(surface)));
            }
        }
        "noise" if surface.is_some() => {
            w.insert(format!("noise:{}", k(surface)));
        }
        "retype" if eid_s.is_some() => {
            let e = eid_s.as_deref().unwrap_or_default();
            r.insert(format!("entity:{e}"));
            w.insert(format!("type:{e}"));
        }
        "split" if eid_s.is_some() && truthy(ev.get("new_entity_id")) => {
            r.insert(format!("entity:{}", eid_s.as_deref().unwrap_or_default()));
            w.insert(format!(
                "entity:{}",
                tks_core::pyval::py_str(&ev["new_entity_id"])
            ));
            w.extend(aliases());
        }
        "merge" if eid_s.is_some() && truthy(ev.get("into_entity_id")) => {
            r.insert(format!(
                "entity:{}",
                tks_core::pyval::py_str(&ev["into_entity_id"])
            ));
            w.insert(format!("entity:{}", eid_s.as_deref().unwrap_or_default()));
            w.extend(aliases());
            // M-1 (debt4-fix D4F-1): every form the target took (`added`, with the source's name and id), so a later split, alias
            // answer or removal of one of them blocks the undo that would give it back to the source
            let added = ev.get("added").and_then(Value::as_array).into_iter().flatten();
            for a in added.chain(ev.get("name")).chain(eid) {
                let key = k(Some(a));
                if !key.is_empty() {
                    w.insert(format!("alias:{key}"));
                }
            }
        }
        "alias_remove" if eid_s.is_some() => {
            r.insert(format!("entity:{}", eid_s.as_deref().unwrap_or_default()));
            w.extend(aliases());
        }
        "junk" if truthy(ev.get("claim_key")) => {
            w.insert(format!("claim:{}", tks_core::pyval::py_str(&ev["claim_key"])));
        }
        _ => {}
    }
    (r, w)
}

/// One later event that depends on what an event to undo wrote.
#[derive(Debug, Clone)]
pub struct Dependent<'a> {
    pub later: &'a Event,
    pub target: String,
    pub key: String,
}

/// Later live events that read or write what one of `ids` wrote. Events in `ids` do not block each other (one decision's lines are
/// undone together).
#[must_use]
pub fn dependents<'a>(events: &'a [Event], ids: &[String]) -> Vec<Dependent<'a>> {
    let rv = reverted_ids(events);
    let targets: BTreeSet<&str> = ids.iter().map(String::as_str).collect();
    let pos: HashMap<&str, usize> = events
        .iter()
        .enumerate()
        .map(|(i, e)| (e.event_id.as_str(), i))
        .collect();
    let mut out = Vec::new();
    for t in ids {
        let Some(&p) = pos.get(t.as_str()) else {
            continue;
        };
        let (_r, wt) = keys(&events[p].ev);
        if wt.is_empty() {
            continue;
        }
        for e in &events[p + 1..] {
            if targets.contains(e.event_id.as_str()) || rv.contains(&e.event_id) || e.is_revert() {
                continue;
            }
            let (r, w) = keys(&e.ev);
            let hit = r.union(&w).filter(|x| wt.contains(*x)).min().cloned();
            if let Some(key) = hit {
                out.push(Dependent {
                    later: e,
                    target: t.clone(),
                    key,
                });
            }
        }
    }
    out
}

/// The `UNDO_BLOCKED` error of a non-empty [`dependents`] list.
#[must_use]
pub fn blocked_error(deps: &[Dependent<'_>]) -> Error {
    let Some(d) = deps.first() else {
        return Error::new(ErrorCode::UndoBlocked, "undo blocked");
    };
    let later: Vec<Value> = deps
        .iter()
        .take(20)
        .map(|x| {
            json!({"event_id": x.later.event_id, "status": x.later.ev.get("status"), "line": x.later.lineno, "key": x.key})
        })
        .collect();
    let what = d.key.split_once(':').map_or("", |(_, b)| b);
    err(
        ErrorCode::UndoBlocked,
        format!(
            "a later event ({}, line {}, {}) depends on {} of {}; undo it first",
            d.later
                .ev
                .get("status")
                .map_or_else(|| "None".to_string(), tks_core::pyval::py_str),
            d.later.lineno,
            d.later.event_id,
            py_repr_str(what),
            d.target
        ),
        json!({"event_id": d.target, "blocked_by": later}),
    )
}

/// The counts of a migration (`registry_events.migrate` report).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MigrateReport {
    pub lines: usize,
    pub migrated: usize,
    pub kept: usize,
    pub time_known: usize,
    pub time_unknown: usize,
    pub log_lines_rewritten: usize,
}

impl MigrateReport {
    /// The report as the reference's dict (key order as written there).
    #[must_use]
    pub fn to_value(&self) -> Value {
        json!({"lines": self.lines, "migrated": self.migrated, "kept": self.kept, "time_known": self.time_known,
               "time_unknown": self.time_unknown, "log_lines_rewritten": self.log_lines_rewritten})
    }
}

/// What one line of a review decision records: who decided it and when (`review_audit` rows of the database).
#[derive(Debug, Clone, Default)]
pub struct Known {
    pub actor: Option<String>,
    pub decided_at: Option<Value>,
}

/// The result of [`migrate`]: the new lines, the line map (old raw -> every new raw it became, in log order), the report.
#[derive(Debug, Clone, Default)]
pub struct Migrated {
    pub lines: Vec<String>,
    pub mapping: BTreeMap<String, Vec<String>>,
    pub report: MigrateReport,
}

/// The v1 line migration: every line without the full envelope gets `event_id` = `legacy_id(line number, raw)`, `actor` and
/// `decided_at` from `known` (raw line -> who and when) or from the automatic decision that lists it, else actor `unknown` (or
/// `auto` for an automatic event) and `decided_at` null; and `"migrated": "envelope-2"`. The `log_lines` an automatic decision
/// carries are rewritten to the new text of those lines. Lines that already carry the envelope are kept byte for byte.
#[allow(clippy::too_many_lines)] // one function in the reference
pub fn migrate(lines: &[String], known: &BTreeMap<String, Known>) -> Result<Migrated> {
    let events = parse(lines.iter().map(String::as_str), false)?;
    let nonblank = lines.iter().filter(|x| !crate::py_strip(x).is_empty()).count();
    if events.len() != nonblank {
        return Err(Error::new(
            ErrorCode::InvalidRequest,
            "the registry log has lines that are not JSON objects; nothing migrated",
        ));
    }
    let mut owner_of: HashMap<String, (String, Value)> = HashMap::new();
    for e in &events {
        if e.status() == Some("auto_decision") {
            for m in
                e.ev.get("log_lines")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
            {
                if let Some(m) = m.as_str() {
                    owner_of.entry(m.to_string()).or_insert_with(|| {
                        (
                            "auto".into(),
                            e.ev.get("decided_at").cloned().unwrap_or(Value::Null),
                        )
                    });
                }
            }
        }
    }
    let mut out = Migrated {
        report: MigrateReport {
            lines: events.len(),
            ..MigrateReport::default()
        },
        ..Migrated::default()
    };
    for e in &events {
        if ["event_id", "actor", "decided_at"]
            .iter()
            .all(|x| e.ev.contains_key(*x))
        {
            out.lines.push(e.raw.clone());
            out.mapping.entry(e.raw.clone()).or_default().push(e.raw.clone());
            out.report.kept += 1;
            continue;
        }
        let mut ev = e.ev.clone();
        if let Some(Value::Array(ll)) = ev
            .get("log_lines")
            .filter(|v| tks_core::pyval::truthy(v))
            .cloned()
        {
            let mut new_ll = Vec::with_capacity(ll.len());
            for m in &ll {
                let cand = m.as_str().and_then(|s| out.mapping.get(s)).and_then(|c| c.last());
                new_ll.push(cand.map_or_else(|| m.clone(), |c| Value::String(c.clone())));
            }
            out.report.log_lines_rewritten += ll.iter().zip(&new_ll).filter(|(a, b)| a != b).count();
            ev.insert("log_lines".into(), Value::Array(new_ll));
        }
        let kn = known.get(&e.raw).cloned().unwrap_or_default();
        let mut actor = kn.actor.clone();
        let mut at = kn.decided_at.clone().filter(tks_core::pyval::truthy);
        if at.is_none()
            && let Some((a, t)) = owner_of.get(&e.raw)
        {
            actor = Some(a.clone());
            at = Some(t.clone());
        }
        ev.entry("event_id")
            .or_insert_with(|| Value::String(e.event_id.clone()));
        let own_actor = ev.get("actor").filter(|v| tks_core::pyval::truthy(v)).cloned();
        let st = text(&ev, "status").unwrap_or("").to_string();
        let a = own_actor.unwrap_or_else(|| {
            Value::String(actor.filter(|x| !x.is_empty()).unwrap_or_else(|| {
                if truthy(ev.get("auto")) || st.starts_with("auto_") {
                    "auto".into()
                } else {
                    "unknown".into()
                }
            }))
        });
        ev.insert("actor".into(), a);
        let dat = ev
            .get("decided_at")
            .filter(|v| tks_core::pyval::truthy(v))
            .or_else(|| ev.get("created_at").filter(|v| tks_core::pyval::truthy(v)))
            .cloned()
            .or(at)
            .unwrap_or(Value::Null);
        if tks_core::pyval::truthy(&dat) {
            out.report.time_known += 1;
        } else {
            out.report.time_unknown += 1;
        }
        ev.insert("decided_at".into(), dat);
        ev.insert("migrated".into(), Value::String("envelope-2".into()));
        let new = py_json_dumps(&Value::Object(ev));
        out.mapping.entry(e.raw.clone()).or_default().push(new.clone());
        out.lines.push(new);
        out.report.migrated += 1;
    }
    Ok(out)
}

/// One row of [`listing`].
fn listing_row(e: &Event, reverted: bool) -> Value {
    json!({"event_id": e.event_id, "line": e.lineno, "status": e.ev.get("status"), "entity_id": e.ev.get("entity_id"),
           "surface": e.ev.get("surface"), "actor": e.ev.get("actor"),
           "decided_at": e.ev.get("decided_at").filter(|v| tks_core::pyval::truthy(v)).or_else(|| e.ev.get("created_at")),
           "reverted": reverted, "event": Value::Object(e.ev.clone())})
}

/// `registry_events.listing`: events of the log, NEWEST first, `{events, total, next_offset}`.
#[must_use]
pub fn listing(
    events: &[Event],
    status: Option<&str>,
    entity_id: Option<&str>,
    include_reverted: bool,
    limit: usize,
    offset: usize,
) -> Value {
    let rv = reverted_ids(events);
    let mut rows = Vec::new();
    for e in events.iter().rev() {
        if status.is_some_and(|s| e.status() != Some(s)) {
            continue;
        }
        if let Some(want) = entity_id
            && e.get_str("entity_id") != Some(want)
            && e.get_str("new_entity_id") != Some(want)
        {
            continue;
        }
        let gone = rv.contains(&e.event_id);
        if !include_reverted && (gone || e.is_revert()) {
            continue;
        }
        rows.push(listing_row(e, gone));
    }
    let total = rows.len();
    let page: Vec<Value> = rows.into_iter().skip(offset).take(limit).collect();
    let end = offset + page.len();
    json!({"events": page, "total": total, "next_offset": if end < total { Some(end) } else { None }})
}
