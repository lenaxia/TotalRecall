//! The pure half of `tks/commitments.py`: the date rule, one record, the entity entries of a response.

use crate::Rejection;
use crate::pyops::{clip_chars, lower, py_repr, truthy, type_name};
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};
use tks_core::{Fault, FaultKind};
use tks_ontology::{BadType, EntityRegistry, bad_type, json_type, show, want_str};
use tks_owner_rule::surface::{COMPOSITE_FLAG, composite_parts};
use tks_textnorm::lone::has_lone;
use tks_textnorm::{collapse_ws, quote_in_text};

pub const KINDS: [&str; 6] = ["action", "decision", "blocker", "milestone", "event", "risk"];
pub const STATUSES: [&str; 5] = ["open", "done", "blocked", "planned", "hedged"];
pub const EXTRACTOR_VER: &str = "commit-2";

/// `_valid_date`: a real calendar date written `YYYY-MM-DD` with ASCII digits only. Unpadded forms (`2026-3-5`) are NOT accepted:
/// one rule everywhere (`dates.is_iso_date`, the facts path, the spec's `IsoDate`).
#[must_use]
pub fn valid_date(s: &Value) -> bool {
    tks_dates::is_iso_date(s)
}

/// What `validate_record` returns: the normalised record.
#[derive(Debug, Clone, PartialEq)]
#[allow(clippy::struct_excessive_bools)] // the record dict of the reference: one key per flag
pub struct Record {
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
    pub observed_at: Value,
    pub quote: String,
    /// the date provenance object (`confidence`, `basis`, `direction`, ...) when the record has a date text or a due day
    pub due_basis: Option<Value>,
    pub due_confidence: Option<String>,
    pub due_end: Option<String>,
    pub owner_unverified: bool,
    pub owner_dropped: Value,
    /// the owner is the author of a correspondence block, inferred by `tks_owner_rule::infer` (D58); the key is in the dict only when true
    pub owner_inferred_author: bool,
    /// the owner text was a placeholder (`TBD`, `unassigned`, ...): no owner, flagged (D60); the key is in the dict only when true
    pub owner_tbd: bool,
    /// who wrote the sentence the quote sits in (`tks_owner_rule::stated`, D62): a fact about the text, never fills `owner`; the key is in the dict only when set
    pub stated_by: Option<String>,
    /// the date of that writer's header; kept only next to `stated_by`
    pub stated_at: Option<String>,
    /// the owner text names several owners (D63): kept as written, flagged; the key is in the dict only when true
    pub owner_composite: bool,
    /// the component surfaces of a composite owner text (`owner_provenance.owner_components`)
    pub owner_components: Vec<String>,
    /// `due` is a day the post-pass resolved against an anchor (`due_resolved_postpass`); the key is in the dict only when true
    pub due_resolved_postpass: bool,
    /// the text names a PERIOD: `due` stays null (`due_period`); the key is in the dict only when true
    pub due_period: bool,
}

pub use tks_owner_rule::infer::{INFER_FLAG, INFER_TBD_FLAG};
/// `passes_config.COMPOSITE_FLAG`
pub const COMPOSITE: &str = COMPOSITE_FLAG;
/// `passes_config.DUE_RESOLVED_FLAG` (`due_resolve.RESOLVE_FLAG`)
pub const DUE_RESOLVED_FLAG: &str = "due_resolved_postpass";
/// `passes_config.DUE_PERIOD_FLAG` (`due_resolve.PERIOD_FLAG`)
pub const DUE_PERIOD_FLAG: &str = "due_period";

impl Record {
    /// `json.dumps(due_basis)` as the reference stores it: keys in insertion order (not sorted), as the reference builds them.
    #[must_use]
    pub fn due_basis_json(&self) -> Option<String> {
        self.due_basis.as_ref().map(tks_core::pyval::py_json_dumps)
    }

    /// The dict of the reference, with `due_basis` as the JSON text.
    #[must_use]
    pub fn to_value(&self) -> Value {
        let mut m = Map::new();
        let opt = |s: &Option<String>| s.as_ref().map_or(Value::Null, |x| Value::String(x.clone()));
        m.insert("rec_id".into(), Value::String(self.rec_id.clone()));
        m.insert("kind".into(), Value::String(self.kind.clone()));
        m.insert("text".into(), Value::String(self.text.clone()));
        m.insert("owner_surface".into(), opt(&self.owner_surface));
        m.insert("owner_entity_id".into(), opt(&self.owner_entity_id));
        m.insert("subject_surface".into(), opt(&self.subject_surface));
        m.insert("subject_entity_id".into(), opt(&self.subject_entity_id));
        m.insert("due".into(), opt(&self.due));
        m.insert("due_raw".into(), opt(&self.due_raw));
        m.insert("status".into(), Value::String(self.status.clone()));
        m.insert("observed_at".into(), self.observed_at.clone());
        m.insert("quote".into(), Value::String(self.quote.clone()));
        m.insert(
            "due_basis".into(),
            self.due_basis_json().map_or(Value::Null, Value::String),
        );
        m.insert("due_confidence".into(), opt(&self.due_confidence));
        m.insert("due_end".into(), opt(&self.due_end));
        m.insert("owner_unverified".into(), Value::Bool(self.owner_unverified));
        m.insert("owner_dropped".into(), self.owner_dropped.clone());
        if self.owner_inferred_author {
            m.insert(INFER_FLAG.into(), Value::Bool(true));
        }
        if self.owner_tbd {
            m.insert(INFER_TBD_FLAG.into(), Value::Bool(true));
        }
        if let Some(by) = &self.stated_by {
            m.insert("stated_by".into(), Value::String(by.clone()));
            if let Some(at) = &self.stated_at {
                m.insert("stated_at".into(), Value::String(at.clone()));
            }
        }
        if self.due_resolved_postpass {
            m.insert(DUE_RESOLVED_FLAG.into(), Value::Bool(true));
        }
        if self.due_period {
            m.insert(DUE_PERIOD_FLAG.into(), Value::Bool(true));
        }
        if self.owner_composite {
            m.insert(COMPOSITE.into(), Value::Bool(true));
            m.insert(
                "owner_provenance".into(),
                serde_json::json!({"owner_components": self.owner_components}),
            );
        }
        Value::Object(m)
    }
}

fn meta_get<'a>(meta: &'a Value, key: &str) -> Result<&'a Value, Fault> {
    match meta {
        Value::Object(m) => m.get(key).ok_or_else(|| Fault::missing_key(format!("'{key}'"))),
        other => Err(Fault::new(
            FaultKind::InvalidType,
            format!("'{}' object is not subscriptable", type_name(other)),
        )),
    }
}

/// A `PartialDate` (`spec/schemas/PartialDate.json`: exactly `iso`, `raw` and `direction`, each a string or null; `direction` one of
/// past / future / unknown) as `(due, due_raw, date_direction)`; `None` for any other value.
fn partial_date(v: &Value) -> Option<(Value, Value, Value)> {
    let o = v.as_object()?;
    if o.len() != 3 || !["iso", "raw", "direction"].iter().all(|k| o.contains_key(*k)) {
        return None;
    }
    let ok = |k: &str| matches!(o[k], Value::Null | Value::String(_));
    let dir_ok =
        o["direction"].is_null() || matches!(o["direction"].as_str(), Some("past" | "future" | "unknown"));
    (ok("iso") && ok("raw") && dir_ok).then(|| (o["iso"].clone(), o["raw"].clone(), o["direction"].clone()))
}

/// Validate one record -> the normalised record. `scope_text` (the chunk text the record came from, when known) switches on the
/// owner validity rule (`tks_owner_rule`): an owner the scope text and `header_text` do not support is set to null and the
/// result carries `owner_unverified` + `owner_dropped` (the record is kept).
///
/// A field of the wrong JSON type (a number or a list where a string is required) is [`Rejection::BadType`] (issue code
/// `BAD_TYPE`), checked where the field is first read, in the order of the reference.
#[allow(clippy::too_many_lines)] // one validator, ported statement for statement from the reference function of the same name
pub fn validate_record(
    rec: &Value,
    text: &str,
    meta: &Value,
    reg: &dyn EntityRegistry,
    scope_text: Option<&str>,
    header_text: &str,
) -> Result<Record, Rejection> {
    let Some(map) = rec.as_object() else {
        return Err(Rejection::rejected("record is not an object"));
    };
    let kind_in = want_str(map, "kind", None)?;
    let Some(kind) = kind_in.filter(|k| KINDS.contains(k)) else {
        return Err(Rejection::rejected(format!(
            "bad kind {}",
            kind_in.map_or_else(|| "None".to_string(), tks_ontology::py_repr)
        )));
    };
    let body = collapse_ws(want_str(map, "text", None)?.unwrap_or(""));
    if body.is_empty() {
        return Err(Rejection::rejected("empty text"));
    }
    let status_in = want_str(map, "status", None)?
        .filter(|s| !s.is_empty())
        .unwrap_or("open");
    if !STATUSES.contains(&status_in) {
        return Err(Rejection::rejected(format!(
            "bad status {}",
            tks_ontology::py_repr(status_in)
        )));
    }
    let status = status_in;
    let quote = collapse_ws(want_str(map, "quote", None)?.unwrap_or(""));
    if quote.is_empty() || !quote_in_text(&quote, text) {
        return Err(Rejection::rejected(format!(
            "quote not verbatim: {}",
            tks_ontology::py_repr(&clip_chars(&quote, 60))
        )));
    }
    // QF-9: the spec's PartialDate object (`{iso, raw, direction}`, RecordCandidate.due) is read as `due` + `due_raw` +
    // `date_direction`; the reference refused it (BAD_TYPE) and took only the flat fields
    let flat;
    let map = if let Some(p) = map.get("due").and_then(partial_date) {
        let mut m = map.clone();
        m.insert("due".into(), p.0);
        if want_str(map, "due_raw", None)?.is_none_or(str::is_empty) {
            m.insert("due_raw".into(), p.1);
        }
        if want_str(map, "date_direction", None)?.is_none() {
            m.insert("date_direction".into(), p.2);
        }
        flat = m;
        &flat
    } else {
        map
    };
    // C-02: a calendar day written as text in `due` (`12/14`) is its raw date (crate::dateraw)
    let moved;
    let raw_empty = match map.get("due_raw") {
        None | Some(Value::Null) => true,
        Some(Value::String(s)) => s.trim().is_empty(),
        Some(_) => false,
    };
    let due_text = crate::dateraw::as_raw(map.get("due"), &quote).filter(|_| raw_empty);
    let map = if let Some(raw) = &due_text {
        let mut m = map.clone();
        m.insert("due".into(), Value::Null);
        m.insert("due_raw".into(), Value::String(raw.clone()));
        moved = m;
        &moved
    } else {
        map
    };
    let null = Value::Null;
    let due = map.get("due").unwrap_or(&null);
    if !due.is_null() && !due.is_string() {
        return Err(Rejection::BadType(format!(
            "bad due date {} (bad type: due must be a string YYYY-MM-DD, got {})",
            show(due),
            json_type(due)
        )));
    }
    if !due.is_null() && !valid_date(due) {
        return Err(Rejection::rejected(format!("bad due date {}", py_repr(due))));
    }
    let due_raw = Some(collapse_ws(want_str(map, "due_raw", None)?.unwrap_or(""))).filter(|s| !s.is_empty());
    let raw_value = due_raw.as_ref().map_or(Value::Null, |s| Value::String(s.clone()));
    // a relative phrase written in a dated correspondence block resolves against that date (`due_anchor`, set by the owner inference)
    let anchor = match map.get("due_anchor") {
        Some(a @ Value::String(_)) => {
            tks_dates::parse_date_value(a).map_or(Value::Null, |d| Value::String(d.to_string()))
        }
        _ => Value::Null,
    };
    let direction = want_str(map, "date_direction", None)?;
    // year-less / raw dates: code resolves them (tks.dates); full ISO from the LLM is kept
    let (mut due_iso, mut info) =
        tks_dates::resolve_field(due, &raw_value, meta, text, &quote, direction, &anchor)?;
    if due_text.is_some() {
        crate::dateraw::mark(&mut info);
    }
    // a day (or a period) the post-pass `due_resolve` found for a null due: its basis replaces the resolver's
    let mut due_flag: Option<&'static str> = None;
    if let Some(dr) = map.get("due_resolve").filter(|v| !v.is_null()) {
        let due_now = due_iso.clone().map_or(Value::Null, Value::String);
        if let Some((d, i, f)) = tks_owner_rule::due_resolve::info_from_resolve(dr, &due_now) {
            (due_iso, info, due_flag) = (d, i, Some(f));
        }
    }
    let bind = |key: &str| -> Result<(Option<String>, Option<String>), Rejection> {
        let s = collapse_ws(want_str(map, key, None)?.unwrap_or(""));
        if s.is_empty() {
            return Ok((None, None));
        }
        let id = reg.resolve_entity(&s);
        Ok((Some(s), id))
    };
    let (mut o_s, mut o_id) = bind("owner")?;
    // R5-4: a bare first name binds to the person of that first name the document itself names (or to nobody when that person is
    // unknown or several share it), not to the registry's holder of the alias
    if let (Some(o), Some(id)) = (&o_s, &o_id) {
        match tks_owner_rule::first_name::bind(o, Some(id), text, reg) {
            tks_owner_rule::first_name::Binding::Rebind(e, _) => o_id = Some(e),
            tks_owner_rule::first_name::Binding::Unbind(_) => o_id = None,
            tks_owner_rule::first_name::Binding::Keep => {}
        }
    }
    let (s_s, s_id) = bind("subject")?;
    let mut owner_unverified = map.get("owner_unverified").is_some_and(truthy);
    let mut owner_dropped =
        want_str(map, "owner_dropped", None)?.map_or(Value::Null, |s| Value::String(s.to_string()));
    let mut owner_tbd = map.get(INFER_TBD_FLAG).is_some_and(truthy);
    if o_s.as_deref().is_some_and(tks_owner_rule::is_placeholder) {
        // `TBD` / `unassigned` is no person: no owner, flagged (never a staged entity)
        (o_s, o_id, owner_tbd) = (None, None, true);
    }
    let mut inferred = map.get(INFER_FLAG).is_some_and(truthy) && o_s.is_some();
    if let (Some(scope), Some(owner)) = (scope_text, o_s.clone())
        && !tks_owner_rule::owner_supported(&owner, scope, header_text, Some(reg))
    {
        if inferred && inferred_basis_ok(map, &owner, text) {
            // the owner is the author named by a header line of the document
        } else {
            owner_unverified = true;
            owner_dropped = Value::String(owner);
            o_s = None;
            o_id = None;
            inferred = false;
        }
    }
    let stated_by =
        Some(collapse_ws(want_str(map, "stated_by", None)?.unwrap_or(""))).filter(|s| !s.is_empty());
    let stated_at = want_str(map, "stated_at", None)?
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    if let Some(at) = &stated_at
        && !valid_date(&Value::String(at.clone()))
    {
        return Err(Rejection::rejected(format!(
            "bad stated_at date {}",
            tks_ontology::py_repr(at)
        )));
    }
    // several owners in one text: kept as written, flagged, components listed; never merged with a part (D63)
    let composite = match (&o_s, &o_id) {
        (Some(o), None) => {
            let known = |x: &str| reg.resolve_entity(x).is_some_and(|id| !id.is_empty());
            composite_parts(o, Some(&known))
        }
        _ => None,
    };
    let file = match meta_get(meta, "file")? {
        Value::String(f) => f.clone(),
        other => {
            return Err(Rejection::Fault(Fault::new(
                FaultKind::InvalidType,
                format!(
                    "sequence item 0: expected str instance, {} found",
                    type_name(other)
                ),
            )));
        }
    };
    let rec_id = {
        // revision >= 2 hashes the revision too: a changed due date of the same commitment text is a NEW row (DOCUMENT_REVISIONS section 4)
        let rev = meta
            .get("revision")
            .filter(|v| !v.is_boolean())
            .and_then(Value::as_i64)
            .unwrap_or(1);
        let mut parts: Vec<String> = vec![file.clone(), kind.to_string(), lower(&body)];
        if rev >= 2 {
            parts.push(format!("r{rev}"));
        }
        let digest = Sha256::digest(parts.join("|").as_bytes());
        // hexdigest()[:16]: the first eight bytes
        let mut head = [0u8; 8];
        head.copy_from_slice(&digest[..8]);
        format!("{:016x}", u64::from_be_bytes(head))
    };
    let observed_at = meta_get(meta, "date")?.clone();
    let has_info = truthy(&info);
    let info_str = |k: &str| info.get(k).and_then(Value::as_str).map(str::to_string);
    Ok(Record {
        rec_id,
        kind: kind.to_string(),
        text: body,
        owner_surface: o_s,
        owner_entity_id: o_id,
        subject_surface: s_s,
        subject_entity_id: s_id,
        due: due_iso,
        due_raw,
        status: status.to_string(),
        observed_at,
        quote,
        due_confidence: if has_info { info_str("confidence") } else { None },
        due_end: if has_info { info_str("end") } else { None },
        due_basis: if has_info { Some(info) } else { None },
        owner_unverified,
        owner_dropped,
        owner_inferred_author: inferred,
        owner_tbd,
        stated_at: stated_by.as_ref().and(stated_at),
        stated_by,
        owner_composite: composite.is_some(),
        owner_components: composite.unwrap_or_default(),
        due_resolved_postpass: due_flag == Some(DUE_RESOLVED_FLAG),
        due_period: due_flag == Some(DUE_PERIOD_FLAG),
    })
}

/// `_inferred_basis_ok`: an inferred owner (`owner_inferred_author`) is supported by the document when the header line recorded as
/// its basis (`provenance.owner_header`) is in the document verbatim and names the owner.
fn inferred_basis_ok(rec: &Map<String, Value>, owner: &str, text: &str) -> bool {
    let header = rec
        .get("provenance")
        .and_then(Value::as_object)
        .and_then(|p| p.get("owner_header"))
        .and_then(Value::as_str);
    header.is_some_and(|h| {
        let h = collapse_ws(h);
        !h.is_empty() && quote_in_text(&h, text) && tks_owner_rule::owner_supported(owner, &h, "", None)
    })
}

/// Why an entity entry is dropped (`ENTITY_DROP_REASONS`).
pub const ENTITY_DROP_REASONS: [&str; 5] = [
    "not_an_object",
    "bad_type",
    "quote_missing",
    "quote_not_verbatim",
    "empty_surface",
];

/// One dropped entity entry: its index and the reason (one of [`ENTITY_DROP_REASONS`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Dropped {
    pub index: usize,
    pub reason: &'static str,
}

/// `validate_entities(entities, text, reasons)` -> `(kept, dropped)`. An entity entry is kept only when it has a surface and its
/// `quote` is a verbatim (whitespace-normalised) substring of the document, the same test records get. Entries that fail are
/// DROPPED (counted, `reasons` says why), never an error: not an object, a surface / quote that is not a string (`bad_type`), a
/// missing quote (`quote_missing`), a quote that is not verbatim (`quote_not_verbatim`), a falsy or blank surface
/// (`empty_surface`). `entities` itself must be a list (or null = none): anything else is `BadType`.
pub fn validate_entities_why(
    entities: Option<&Value>,
    text: &str,
    reasons: &mut Vec<Dropped>,
) -> Result<(Vec<Value>, usize), BadType> {
    let items: &[Value] = match entities {
        None | Some(Value::Null) => &[],
        Some(Value::Array(a)) => a,
        Some(other) => return Err(bad_type("entities", "a list", other)),
    };
    let (mut kept, mut dropped) = (Vec::new(), 0);
    let mut drop_at = |i: usize, why: &'static str| {
        dropped += 1;
        reasons.push(Dropped {
            index: i,
            reason: why,
        });
    };
    for (i, e) in items.iter().enumerate() {
        let Some(map) = e.as_object() else {
            drop_at(i, "not_an_object");
            continue;
        };
        let bad = ["quote", "surface"].iter().any(|k| match map.get(*k) {
            None | Some(Value::Null) => false,
            Some(Value::String(s)) => has_lone(s),
            Some(_) => true,
        });
        // `type_guess` that is not text is ignored (stored as null), but text that cannot be stored (a lone surrogate) would abort the
        // whole run at the INSERT: the entry is rejected like any other bad text (row 41, D90)
        let bad = bad || matches!(map.get("type_guess"), Some(Value::String(s)) if has_lone(s));
        if bad {
            drop_at(i, "bad_type");
            continue;
        }
        let q = collapse_ws(map.get("quote").and_then(Value::as_str).unwrap_or(""));
        if q.is_empty() {
            drop_at(i, "quote_missing");
            continue;
        }
        if !quote_in_text(&q, text) {
            drop_at(i, "quote_not_verbatim");
            continue;
        }
        if collapse_ws(map.get("surface").and_then(Value::as_str).unwrap_or("")).is_empty() {
            drop_at(i, "empty_surface");
            continue;
        }
        kept.push(e.clone());
    }
    Ok((kept, dropped))
}

/// `validate_entities(entities, text)` without the reasons.
pub fn validate_entities(entities: Option<&Value>, text: &str) -> Result<(Vec<Value>, usize), BadType> {
    validate_entities_why(entities, text, &mut Vec::new())
}
