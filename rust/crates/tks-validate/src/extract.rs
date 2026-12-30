//! The pure half of `tks/extract.py`: validate one extracted candidate, derive the ids of a fact, parse a model response.

use crate::Rejection;
use crate::pyops::{clip_chars, lower, py_repr, py_str, truthy, type_name};
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, BTreeSet};
use tks_core::CollectBTree;
use tks_core::ids::{FactKey, fact_ids};
use tks_core::{Fault, FaultKind};
use tks_ontology::{
    ASSERTION_MODES, EntityRegistry, ObjectKind, OntologyError, Resolve, TIME_RESOLUTIONS, TypeConflict,
    bad_type, check_object_type_via, check_subject_type_via, normalize_type_guess, predicate,
    validate_object, validate_qualifiers_value, validate_subject, want_str, want_str_list,
};
use tks_textnorm::{is_alnum, is_py_space, match_key, quote_in_text};

pub const EXTRACTOR_VER: &str = "poc-2";
/// `passes_config.DERIVE_EXTRACTOR_VER` (rule version 3: no status / `target_date` projection)
pub const DERIVED_EXTRACTOR_VER: &str = "derive-3";
/// `extractor_ver` of a derived fact written under rule version 2 (or an older one)
pub const DERIVED_EXTRACTOR_VER_V2: &str = "derive-2";
/// the rule version of a derived candidate that names none: it was written under rule version 2
pub const DERIVE_RULE_VERSION: i64 = 2;

/// unresolved surface found neither in the quote nor the document
pub const FLAG_COMPOSED: &str = "surface_composed";
/// unresolved surface that only EXTENDS a wrong-type entity
pub const FLAG_DODGE: &str = "rephrased_to_dodge_type";
/// fact projected from a commitment record by `tks.derive` (never extracted)
pub const FLAG_DERIVED: &str = "derived";
/// `target_date` given only as text that code cannot resolve safely
pub const FLAG_DATE_UNRESOLVED: &str = "date_unresolved";
/// Derived facts kept STAGED on purpose: `promote` never moves them (GQ-6, GQ-10, GQ-13: a derived proposal).
pub const HOLD_FLAGS: &[&str] = &[
    "later_closure_possible",
    "stale_context",
    "owns_object_mismatch",
    "stale_plan",
    "proposed",
];

/// `_endpoint_forms(store, surface, entity_id)`: the spellings of a fact endpoint the quote may use: the surface as written, and the
/// name and aliases of the entity it resolves to.
fn endpoint_forms(reg: &dyn EntityRegistry, surface: Option<&Value>, entity_id: Option<&str>) -> Vec<String> {
    let mut forms: Vec<String> = match surface {
        Some(Value::String(s)) if !s.trim_matches(is_py_space).is_empty() => vec![s.clone()],
        _ => Vec::new(),
    };
    let eid = entity_id
        .map(str::to_string)
        .or_else(|| forms.first().and_then(|f| reg.resolve_entity(f)));
    if let Some(eid) = eid.filter(|e| !e.is_empty()) {
        if let Some(e) = reg.entity(&eid) {
            forms.push(e.name);
        }
        forms.extend(reg.aliases_of(&eid));
    }
    forms
}

// ------------------------------------------------------------------------------------------------ small pure functions

/// `_compact`: case, spacing and punctuation insensitive form (letters and digits only, as the matcher normalises).
fn compact(s: &str) -> String {
    tks_candidates::normalize(s).replace(' ', "")
}

/// Is the surface (case, spacing and punctuation ignored) in the document text?
#[must_use]
pub fn surface_in_source(surface: &str, doc_text: &str) -> bool {
    let c = compact(surface);
    !c.is_empty() && compact(doc_text).contains(&c)
}

fn is_word(c: char) -> bool {
    c == '_' || is_alnum(c)
}

/// `_strip_token`: leading and trailing non-word characters off, then a possessive `'s` / `\u2019s`.
fn strip_token(t: &str) -> String {
    let chars: Vec<char> = t.chars().collect();
    let start = chars.iter().position(|c| is_word(*c)).unwrap_or(chars.len());
    let end = chars.iter().rposition(|c| is_word(*c)).map_or(start, |i| i + 1);
    let mut s: Vec<char> = chars[start..end.max(start)].to_vec();
    if s.len() >= 2 && s[s.len() - 1] == 's' && matches!(s[s.len() - 2], '\'' | '\u{2019}') {
        s.truncate(s.len() - 2);
    }
    s.into_iter().collect()
}

fn check_via(
    endpoint_is_subject: bool,
    predicate_id: &str,
    eid: &str,
    resolve: &Resolve<'_>,
) -> Result<(), OntologyError> {
    if endpoint_is_subject {
        check_subject_type_via(predicate_id, eid, resolve)
    } else {
        check_object_type_via(predicate_id, eid, resolve)
    }
}

/// `type_conflicts`: the conflicts of the RESOLVED endpoints (a missing or empty endpoint is skipped).
pub fn type_conflicts(
    predicate_id: &str,
    subject_id: Option<&str>,
    object_id: Option<&str>,
    reg: &dyn EntityRegistry,
) -> Result<Vec<TypeConflict>, Fault> {
    let resolve = |s: &str, w: bool| reg.resolve(s, w);
    let mut out = Vec::new();
    for (is_subject, eid) in [(true, subject_id), (false, object_id)] {
        let Some(eid) = eid.filter(|e| !e.is_empty()) else {
            continue;
        };
        match check_via(is_subject, predicate_id, eid, &resolve) {
            Ok(()) => {}
            Err(OntologyError::TypeConflict(c)) => out.push(c),
            Err(other) => return Err(other.into()),
        }
    }
    Ok(out)
}

/// `extends_wrong_type`: the `TypeConflict` when an UNRESOLVED surface merely extends a surface that resolves to a known entity of
/// the wrong type for this predicate (`ARQ work` while `ARQ` failed the type check): a reworded surface must not dodge the type
/// check. "Merely extends" is narrow: the known surface is the start or the end of the text and exactly ONE extra word is added,
/// in lower case (a capitalised extra word is part of a proper name, `Acme Health`). A base that resolves to a type-valid entity
/// gives `None`.
pub fn extends_wrong_type(
    surface: &str,
    predicate_id: &str,
    endpoint: &str,
    reg: &dyn EntityRegistry,
) -> Result<Option<TypeConflict>, Fault> {
    let toks: Vec<String> = surface
        .split(is_py_space)
        .filter(|x| !x.is_empty())
        .map(strip_token)
        .filter(|t| !t.is_empty())
        .collect();
    if toks.len() < 2 {
        return Ok(None);
    }
    let resolve = |s: &str, w: bool| reg.resolve(s, w);
    let last = toks.len() - 1;
    for (base, extra) in [(&toks[..last], &toks[last]), (&toks[1..], &toks[0])] {
        if toks.len() - base.len() != 1 || !extra.chars().next().is_some_and(char::is_lowercase) {
            continue;
        }
        if let Some(eid) = reg.resolve_entity(&base.join(" ")) {
            match check_via(endpoint == "subject", predicate_id, &eid, &resolve) {
                Ok(()) => {}
                Err(OntologyError::TypeConflict(c)) => return Ok(Some(c)),
                Err(other) => return Err(other.into()),
            }
        }
    }
    Ok(None)
}

/// `conflict_reason`: `type_conflict: <reason>; <reason>`.
#[must_use]
pub fn conflict_reason(conflicts: &[TypeConflict]) -> String {
    let reasons: Vec<String> = conflicts.iter().map(TypeConflict::reason).collect();
    format!("type_conflict: {}", reasons.join("; "))
}

fn worst(confs: &[Option<&str>]) -> Option<String> {
    let rank = |c: &str| match c {
        "low" => Some(0),
        "medium" => Some(1),
        "high" => Some(2),
        _ => None,
    };
    confs
        .iter()
        .flatten()
        .filter_map(|c| rank(c).map(|r| (r, *c)))
        .min_by_key(|(r, _)| *r)
        .map(|(_, c)| c.to_string())
}

fn staged_key(surface: &str) -> String {
    let n = tks_candidates::normalize(surface);
    if n.is_empty() { lower(surface) } else { n }
}

/// `normalize_type_guess` of an untyped field: a non-string is `unknown`.
fn type_guess_of(v: Option<&Value>) -> &'static str {
    match v {
        Some(Value::String(s)) => normalize_type_guess(s),
        _ => "unknown",
    }
}

// ------------------------------------------------------------------------------------------------ validate_fact

/// What `validate_fact` returns: the normalised fact. `staged` facts have an unresolved endpoint, a type conflict or an
/// unresolved date and go to the staging table; the rest to `facts`.
#[derive(Debug, Clone, PartialEq)]
pub struct Fact {
    /// the subject entity id, or the surface as written when it did not resolve
    pub subject: String,
    pub predicate: String,
    pub qualifiers: BTreeMap<String, String>,
    /// the entity id, the surface as written (unresolved entity object) or the value
    pub object: String,
    pub object_entity_id: Option<String>,
    pub valid_from: Option<String>,
    pub observed_at: Value,
    pub ingested_at: String,
    pub assertion_mode: String,
    pub time_resolution: String,
    pub source_fidelity: Value,
    pub source_doc: Value,
    pub source_spans: Vec<Value>,
    pub extractor_ver: &'static str,
    pub supersedes: Option<String>,
    /// `{"subject": glossary|fuzzy, "object": glossary|fuzzy, "confidence": number|null}`
    pub matched_via_subject: String,
    pub matched_via_object: String,
    pub matched_confidence: Option<Value>,
    pub fuzzy_surface: String,
    /// `{"valid_from": info, "object": info, "derive": {...}}` or `None`
    pub date_basis: Option<Map<String, Value>>,
    pub date_confidence: Option<String>,
    pub staged: bool,
    pub subject_surface: String,
    pub object_surface: Option<String>,
    pub subject_entity_id: Option<String>,
    pub subject_type_guess: &'static str,
    pub object_type_guess: Option<&'static str>,
    pub reject_reason: Option<String>,
    /// comma-joined sorted flags
    pub flags: Option<String>,
    pub type_conflict: bool,
    pub derived: bool,
    pub derived_from: Option<Value>,
    /// the revision of the document (`docs/DOCUMENT_REVISIONS.md`): present only for a revised document (revision >= 2)
    pub revision: Option<i64>,
}

impl Fact {
    /// The dict of the reference (`validate_fact`'s return value), key for key.
    #[must_use]
    pub fn to_value(&self) -> Value {
        let mut mv = Map::new();
        mv.insert("subject".into(), json!(self.matched_via_subject));
        mv.insert("object".into(), json!(self.matched_via_object));
        mv.insert(
            "confidence".into(),
            self.matched_confidence.clone().unwrap_or(Value::Null),
        );
        let mut out = json!({
            "subject": self.subject,
            "predicate": self.predicate,
            "qualifiers": self.qualifiers,
            "object": self.object,
            "object_entity_id": self.object_entity_id,
            "valid_from": self.valid_from,
            "valid_to": Value::Null,
            "observed_at": self.observed_at,
            "ingested_at": self.ingested_at,
            "assertion_mode": self.assertion_mode,
            "time_resolution": self.time_resolution,
            "source_fidelity": self.source_fidelity,
            "source_doc": self.source_doc,
            "source_spans": self.source_spans,
            "extractor_ver": self.extractor_ver,
            "supersedes": self.supersedes,
            "matched_via": Value::Object(mv),
            "fuzzy_surface": self.fuzzy_surface,
            "date_basis": self.date_basis.clone().map_or(Value::Null, Value::Object),
            "date_confidence": self.date_confidence,
            "staged": self.staged,
            "subject_surface": self.subject_surface,
            "object_surface": self.object_surface,
            "subject_entity_id": self.subject_entity_id,
            "subject_type_guess": self.subject_type_guess,
            "object_type_guess": self.object_type_guess,
            "reject_reason": self.reject_reason,
            "flags": self.flags,
            "type_conflict": self.type_conflict,
            "derived": self.derived,
            "derived_from": self.derived_from,
        });
        if let (Some(r), Some(m)) = (self.revision, out.as_object_mut()) {
            m.insert("revision".into(), json!(r));
        }
        out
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

/// Is `v` a number the reference's `isinstance(conf, (int, float))` accepts (a `bool` is an `int`)? `Some(f64)` then.
fn number_of(v: &Value) -> Option<f64> {
    match v {
        Value::Bool(b) => Some(f64::from(u8::from(*b))),
        Value::Number(n) => n.as_f64(),
        _ => None,
    }
}

/// Validate one extracted candidate: the normalised fact. Open world: a subject / entity-object that does not resolve does NOT
/// reject; the returned fact has `staged = true` with the surfaces as written and the type guesses. Predicate, quote, mode and
/// time fields are always required.
///
/// `meta` is the manifest entry (`date`, `type`, `file`); `reg` the entity registry (the reference's store).
///
/// A field of the wrong JSON type (a number or a list where a string is required, a lone surrogate) rejects the fact with
/// [`Rejection::BadType`] (issue code `BAD_TYPE`), checked where the field is first read, in the order of the reference. `null`
/// stays "missing".
#[allow(clippy::too_many_lines)] // one validator, ported statement for statement from the reference function of the same name
pub fn validate_fact(
    cand: &Value,
    doc_text: &str,
    meta: &Value,
    reg: &dyn EntityRegistry,
) -> Result<Fact, Rejection> {
    let Some(map) = cand.as_object() else {
        return Err(Rejection::rejected("fact is not an object"));
    };
    let mut cand: Map<String, Value> = map.clone();
    let resolve = |s: &str, w: bool| reg.resolve(s, w);

    // predicate: every string field below is type-checked where it is first read
    let predicate_in = want_str(&cand, "predicate", None)?;
    let Some(p) = predicate_in.and_then(predicate) else {
        return Err(Rejection::rejected(format!(
            "unknown predicate {}",
            predicate_in.map_or_else(|| "None".to_string(), tks_ontology::py_repr)
        )));
    };
    let pid = p.id.to_string();

    // quote
    let quote = tks_textnorm::collapse_ws(want_str(&cand, "quote", None)?.unwrap_or(""));
    if quote.is_empty() || !quote_in_text(&quote, doc_text) {
        return Err(Rejection::rejected(format!(
            "quote not found verbatim in doc: {}",
            tks_ontology::py_repr(&clip_chars(&quote, 60))
        )));
    }

    let mut rewritten: Option<tks_ontology::rules::predicate::Rewrite> = None;
    let mut p = p;
    let mut pid = pid;
    if pid == "uses" && cand.get("derived") != Some(&json!(true)) {
        // GQ-5: an order / prerequisite the quote states between the two ends is `depends_on` (tks.predicate_rules)
        let sf = endpoint_forms(reg, cand.get("subject"), None);
        let of = endpoint_forms(reg, cand.get("object"), None);
        if let Some(rw) = tks_ontology::rules::predicate::depends_rewrite(
            &quote,
            sf.iter().map(String::as_str),
            of.iter().map(String::as_str),
        ) {
            pid = "depends_on".into();
            cand.insert("predicate".into(), json!(pid));
            if rw.swap {
                let (s, o) = (cand.get("subject").cloned(), cand.get("object").cloned());
                let (sg, og) = (
                    cand.get("subject_type_guess").cloned(),
                    cand.get("object_type_guess").cloned(),
                );
                cand.insert("subject".into(), o.unwrap_or(Value::Null));
                cand.insert("object".into(), s.unwrap_or(Value::Null));
                cand.insert("subject_type_guess".into(), og.unwrap_or(Value::Null));
                cand.insert("object_type_guess".into(), sg.unwrap_or(Value::Null));
            }
            rewritten = Some(rw);
            p = predicate("depends_on").unwrap_or(p);
        }
    }

    // subject
    let subj_surface = tks_textnorm::collapse_ws(want_str(&cand, "subject", None)?.unwrap_or(""));
    if subj_surface.is_empty() {
        return Err(Rejection::rejected("empty subject"));
    }
    let ignored: BTreeSet<String> = reg.ignore_surfaces_list().iter().map(|x| match_key(x)).collect();
    if ignored.contains(&match_key(&subj_surface)) {
        return Err(Rejection::rejected(format!(
            "subject {} is a user-declared noise surface",
            tks_ontology::py_repr(&subj_surface)
        )));
    }
    let mut conflicts: Vec<TypeConflict> = Vec::new();
    let mut subject_id = match validate_subject(&pid, &subj_surface, &resolve, true) {
        Ok(id) => id,
        Err(OntologyError::TypeConflict(e)) => {
            let id = e.entity_id.clone();
            conflicts.push(e);
            Some(id)
        }
        Err(other) => return Err(other.into()),
    };
    let mut flags: BTreeSet<String> = BTreeSet::new();
    if subject_id.is_none() {
        if let Some(dodge) = extends_wrong_type(&subj_surface, &pid, "subject", reg)? {
            subject_id = Some(dodge.entity_id.clone());
            conflicts.push(dodge);
            flags.insert(FLAG_DODGE.into());
        } else if !surface_in_source(&subj_surface, doc_text) {
            flags.insert(FLAG_COMPOSED.into());
        }
    }

    // retracts (multi-cardinality removal) -> RETRACTION mode, BEFORE mode validation
    let retracts = cand.get("retracts").is_some_and(truthy);
    if retracts && p.cardinality != tks_ontology::Cardinality::Multi {
        return Err(Rejection::rejected(format!(
            "retracts is only valid on multi-cardinality predicates, not {pid}"
        )));
    }
    let raw_mode = want_str(&cand, "assertion_mode", None)?;
    let mode_in: Option<&str> = if retracts && matches!(raw_mode, Some("HEDGED" | "CONDITIONAL")) {
        raw_mode
    } else if retracts {
        Some("RETRACTION")
    } else {
        raw_mode
    };
    let Some(mode) = mode_in.filter(|m| ASSERTION_MODES.contains(m)) else {
        return Err(Rejection::rejected(format!(
            "bad assertion_mode {}",
            mode_in.map_or_else(|| "None".to_string(), tks_ontology::py_repr)
        )));
    };
    let mode = mode.to_string();
    let tres_in = want_str(&cand, "time_resolution", None)?;
    let Some(mut tres) = tres_in
        .filter(|t| TIME_RESOLUTIONS.contains(t))
        .map(str::to_string)
    else {
        return Err(Rejection::rejected(format!(
            "bad time_resolution {}",
            tres_in.map_or_else(|| "None".to_string(), tks_ontology::py_repr)
        )));
    };

    // dates: code resolves year-less dates (tks.dates); full ISO dates pass through
    let direction = want_str(&cand, "date_direction", None)?.map(str::to_string);
    let mut date_info: Map<String, Value> = Map::new();
    let mut unresolved_date: Option<String> = None;
    let null = Value::Null;
    let valid_from_in: Value = want_str(&cand, "valid_from", None)?.map_or(Value::Null, |s| json!(s));
    let valid_from_raw: Value = want_str(&cand, "valid_from_raw", None)?.map_or(Value::Null, |s| json!(s));
    let (vf_iso, vf_info) = tks_dates::resolve_field(
        &valid_from_in,
        &valid_from_raw,
        meta,
        doc_text,
        &quote,
        direction.as_deref(),
        &null,
    )?;
    let vf_info_truthy = truthy(&vf_info);
    if vf_info_truthy {
        date_info.insert("valid_from".into(), vf_info);
    }
    let mut valid_from: Option<String> = if tres == "UNKNOWN" {
        None
    } else if let Some(iso) = vf_iso.filter(|s| !s.is_empty()) {
        Some(iso)
    } else if vf_info_truthy {
        // raw date present but not safely resolvable -> UNKNOWN, never a guess
        tres = "UNKNOWN".into();
        None
    } else {
        return Err(Rejection::rejected(format!(
            "time_resolution={tres} requires valid_from YYYY-MM-DD, got {}",
            py_repr(&valid_from_in)
        )));
    };

    want_str(&cand, "object", None)?;
    want_str(&cand, "object_raw", None)?;
    // C-02: a calendar day written as text in the object (`12/14`) is its raw date (crate::dateraw)
    let object_text = if pid == "target_date" && !cand.get("object_raw").is_some_and(truthy) {
        crate::dateraw::as_raw(cand.get("object"), &quote)
    } else {
        None
    };
    if let Some(raw) = &object_text {
        cand.insert("object".into(), Value::Null);
        cand.insert("object_raw".into(), json!(raw));
    }
    if pid == "target_date" {
        let (o_iso, mut o_info) = tks_dates::resolve_field(
            cand.get("object").unwrap_or(&null),
            cand.get("object_raw").unwrap_or(&null),
            meta,
            doc_text,
            &quote,
            direction.as_deref(),
            &null,
        )?;
        if object_text.is_some() {
            crate::dateraw::mark(&mut o_info);
        }
        if truthy(&o_info) {
            date_info.insert("object".into(), o_info);
        }
        if let Some(iso) = o_iso.filter(|s| !s.is_empty()) {
            cand.insert("object".into(), json!(iso));
        } else {
            let raw_text = match cand.get("object_raw") {
                Some(v) if truthy(v) => py_str(v),
                _ => String::new(),
            };
            let shown = tks_textnorm::collapse_ws(&raw_text);
            if !shown.is_empty() {
                // the date text is there but code cannot turn it into a day safely: the fact is valid otherwise, so STAGE it
                // flagged instead of rejecting it
                let dir_truthy = direction.as_deref().is_some_and(|d| !d.is_empty());
                date_info.entry("object").or_insert_with(|| {
                    json!({
                        "iso": Value::Null,
                        "confidence": "low",
                        "basis": "unresolved",
                        "raw": shown,
                        "direction": if dir_truthy { json!(direction) } else { json!("unknown") },
                        "direction_source": if dir_truthy { "extractor" } else { "none" },
                    })
                });
                flags.insert(FLAG_DATE_UNRESOLVED.into());
                unresolved_date = Some(shown);
            }
        }
    }

    let obj_kind: Option<String> = if cand.contains_key("object_kind") {
        want_str(&cand, "object_kind", None)?.map(str::to_string)
    } else {
        Some("value".into())
    };
    let is_entity_obj = p.object_kind == ObjectKind::Entity || obj_kind.as_deref() == Some("entity");
    let obj_surface_in = match cand.get("object") {
        Some(v) if truthy(v) => tks_textnorm::collapse_ws(&py_str(v)),
        _ => String::new(),
    };
    if is_entity_obj && ignored.contains(&match_key(&obj_surface_in)) {
        return Err(Rejection::rejected(format!(
            "object {} is a user-declared noise surface",
            tks_ontology::py_repr(&obj_surface_in)
        )));
    }
    let mut obj_norm: Option<String> = if let Some(u) = &unresolved_date {
        Some(u.clone()) // kept as written; staged below, never folded
    } else {
        match validate_object(&Value::Object(cand.clone()), &resolve, true) {
            Ok(v) => v,
            Err(OntologyError::TypeConflict(e)) => {
                let id = e.entity_id.clone();
                conflicts.push(e);
                Some(id)
            }
            Err(other) => return Err(other.into()),
        }
    };
    if is_entity_obj && obj_norm.is_none() {
        if let Some(dodge) = extends_wrong_type(&obj_surface_in, &pid, "object", reg)? {
            obj_norm = Some(dodge.entity_id.clone());
            conflicts.push(dodge);
            flags.insert(FLAG_DODGE.into());
        } else if !surface_in_source(&obj_surface_in, doc_text) {
            flags.insert(FLAG_COMPOSED.into());
        }
    }
    let object_unresolved = is_entity_obj && obj_norm.is_none();
    let obj: String = if object_unresolved {
        obj_surface_in.clone()
    } else {
        obj_norm.clone().unwrap_or_default()
    };

    let supersedes: Option<String> = match cand.get("supersedes") {
        Some(Value::String(s)) if s == "SLOT" => Some("SLOT".into()),
        Some(Value::String(s)) if s.starts_with("SLOT:") && s.chars().count() > 5 => Some(s.clone()),
        _ => None,
    };

    // qualifiers
    let qual_value = cand.get("qualifiers").filter(|v| truthy(v));
    if let Some(q) = qual_value {
        let ok = matches!(q, Value::Object(o) if o.values().all(Value::is_string));
        if !ok {
            return Err(Rejection::rejected(
                "qualifiers must be an object of string->string",
            ));
        }
    }
    let quals: BTreeMap<String, String> = validate_qualifiers_value(&json!(pid), qual_value)?
        .into_iter()
        .filter_map(|(k, v)| v.as_str().map(|s| (k.clone(), s.to_string())))
        .collect_btree();
    let mut quals = quals;
    if let Some(ms) = quals.get("milestone").cloned() {
        let mt = ms.trim_matches(is_py_space);
        let subj = match cand.get("subject") {
            Some(v) if truthy(v) => py_str(v),
            _ => String::new(),
        };
        if mt.is_empty()
            || tks_textnorm::casefold(mt) == tks_textnorm::casefold(subj.trim_matches(is_py_space))
        {
            quals.remove("milestone"); // the subject's own date: no milestone (SJ-2)
        } else if tks_dates::is_iso_date_str(mt)
            || (tks_dates::parse_partial(&ms, None)?.is_some()
                && ms.split(is_py_space).filter(|w| !w.is_empty()).count() <= 3)
        {
            return Err(Rejection::rejected(format!(
                "qualifiers.milestone {} is a date: put the date in object, the milestone NAME in qualifiers",
                tks_ontology::py_repr(&ms)
            )));
        }
    }
    // legacy soft-match fields: fuzzy binds are DECLARED and confidence-gated
    let svia: Option<String> = if cand.contains_key("subject_via") {
        want_str(&cand, "subject_via", None)?.map(str::to_string)
    } else {
        Some("glossary".into())
    };
    let ovia: Option<String> = if cand.contains_key("object_via") {
        want_str(&cand, "object_via", None)?.map(str::to_string)
    } else {
        Some("glossary".into())
    };
    for v in [&svia, &ovia] {
        if !matches!(v.as_deref(), Some("glossary" | "fuzzy")) {
            return Err(Rejection::rejected(format!(
                "matched_via must be glossary|fuzzy, got {}",
                v.as_deref()
                    .map_or_else(|| "None".to_string(), tks_ontology::py_repr)
            )));
        }
    }
    let svia = svia.unwrap_or_default();
    let ovia = ovia.unwrap_or_default();
    let conf_in = cand.get("match_confidence");
    let fuzzy_surface = want_str(&cand, "fuzzy_surface", None)?
        .unwrap_or("")
        .trim_matches(is_py_space)
        .to_string();
    let fuzzy = svia == "fuzzy" || ovia == "fuzzy";
    let conf: Option<Value> = if fuzzy {
        let c = conf_in.and_then(|v| number_of(v).map(|f| (v, f)));
        let Some((cv, cf)) = c.filter(|(_, f)| (0.0..=1.0).contains(f)) else {
            return Err(Rejection::rejected(
                "fuzzy match requires match_confidence in [0,1]",
            ));
        };
        if cf < 0.6 {
            return Err(Rejection::rejected(format!(
                "fuzzy match confidence {} < 0.6: OMIT the fact instead",
                py_str(cv)
            )));
        }
        if fuzzy_surface.is_empty() {
            return Err(Rejection::rejected(
                "fuzzy match requires the original surface in fuzzy_surface",
            ));
        }
        Some(cv.clone())
    } else {
        None
    };

    let mut stale: Option<String> = None;
    if (pid == "status" || pid == "target_date") && cand.get("derived") != Some(&json!(true)) {
        // GQ-10: a row of an old plan in a newer document is history, not the current status / deadline (tks.predicate_rules)
        let anc = tks_dates::doc_anchor(meta).map(|(d, _)| d);
        let oiso = if pid == "target_date" {
            obj_norm.as_deref()
        } else {
            None
        };
        stale = tks_ontology::rules::predicate::stale_plan(&quote, oiso, anc);
        if stale.is_some() {
            flags.insert(tks_ontology::rules::predicate::FLAG_STALE_PLAN.into());
        }
    }
    if let Some(rw) = &rewritten {
        // staged rows; a fact keeps it in date_basis.predicate (a confirmed fact has no flags)
        flags.insert(tks_ontology::rules::predicate::FLAG_FROM_USES.into());
        date_info.insert(
            "predicate".into(),
            json!({"from": "uses", "cue": rw.cue, "swapped": rw.swap}),
        );
    }
    let mut owns_hold: Option<String> = None;
    if pid == "owns" {
        // GQ-6: the quote owns something related to the object, not the object: staged and held (tks.predicate_rules)
        let surface = json!(obj_surface_in);
        let eid = if object_unresolved {
            None
        } else {
            obj_norm.as_deref()
        };
        let forms = endpoint_forms(reg, Some(&surface), eid);
        owns_hold = tks_ontology::rules::predicate::owns_mismatch(&quote, forms.iter().map(String::as_str));
        if owns_hold.is_some() {
            flags.insert(tks_ontology::rules::predicate::FLAG_OWNS_MISMATCH.into());
        }
    }
    // provenance of a fact found by the relations step (tks.passes_relations): visible on staged rows as flag `pass:relations`
    if cand.get("pass") == Some(&json!("relations")) {
        flags.insert("pass:relations".into());
    } else if cand.get("pass") == Some(&json!("links")) {
        flags.insert("pass:links".into()); // the links step (tks.passes_links, ontology 5 relations)
    }
    // derived facts: lowest source fidelity, so they never outrank or contest an extracted fact
    let derived = cand.get("derived") == Some(&json!(true));
    let stage_only = derived && cand.get("stage_only") == Some(&json!(true));
    if derived {
        flags.insert(FLAG_DERIVED.into());
        for fl in want_str_list(&cand, "derive_flags", None)? {
            flags.insert(fl.to_string());
        }
        // provenance for rule-by-rule measurement: which derive rule (and version) produced the fact
        let rule_ver = cand.get("derive_rule_version").filter(|v| !v.is_null());
        if let Some(rv) = rule_ver {
            let int_ok = rv.as_i64().is_some_and(|i| i.unsigned_abs() <= 1_000_000_000) && !rv.is_boolean();
            if !int_ok {
                return Err(bad_type("derive_rule_version", "an integer", rv).into());
            }
        }
        let rule_a = want_str(&cand, "derive_rule", None)?;
        let rule_b = want_str(&cand, "rule", None)?;
        let rule = match rule_a {
            Some(a) if !a.is_empty() => json!(a),
            _ => rule_b.map_or(Value::Null, |b| json!(b)),
        };
        let version = match rule_ver {
            Some(v) if truthy(v) => v.clone(),
            _ => json!(DERIVE_RULE_VERSION),
        };
        let from = want_str(&cand, "derived_from", None)?;
        date_info.insert(
            "derive".into(),
            json!({"rule": rule, "version": version, "from": from}),
        );
        want_str(&cand, "stage_reason", None)?;
    }
    for (k, info) in &date_info {
        let prec = if k == "derive" || k == "predicate" {
            "day"
        } else {
            tks_dates::info_precision(info)
        };
        if prec != "day" {
            flags.insert(format!("date_precision:{prec}"));
        }
    }
    // RX-10: a value whose own row or sentence (or the document's history of it) dates it is stated on that date, not on the
    // document's: the extraction's valid_from (the document date) is kept in date_basis.stated_on and the fact id hashes it
    if !derived {
        let doc_date = meta.get("date").and_then(Value::as_str).unwrap_or("");
        let raw_quote = cand.get("quote").and_then(Value::as_str).unwrap_or(&quote);
        let order = tks_dates::order_hint(meta, &[doc_text])?;
        if let Some(st) = tks_dates::stated::restate(
            doc_text,
            raw_quote,
            &pid,
            obj_norm.as_deref().unwrap_or(""),
            valid_from.as_deref(),
            doc_date,
            order,
        ) {
            date_info.insert("stated_on".into(), st.info(doc_date, valid_from.as_deref()));
            valid_from = Some(st.iso.format("%Y-%m-%d").to_string());
            if tres == "DEFAULTED_TO_OBSERVED" {
                tres = if st.precision == "before" {
                    "RELATIVE_RESOLVED"
                } else {
                    "EXPLICIT_DATE"
                }
                .into();
            }
        }
    }
    let staged = subject_id.is_none()
        || object_unresolved
        || !conflicts.is_empty()
        || unresolved_date.is_some()
        || stage_only
        || owns_hold.is_some()
        || stale.is_some();
    let mut reject_reason = if conflicts.is_empty() {
        None
    } else {
        Some(conflict_reason(&conflicts))
    };
    if let (Some(h), true) = (&owns_hold, conflicts.is_empty()) {
        reject_reason = Some(format!(
            "{}: {h}",
            tks_ontology::rules::predicate::FLAG_OWNS_MISMATCH
        ));
    }
    if let (Some(h), true) = (&stale, conflicts.is_empty()) {
        reject_reason = Some(format!(
            "{}: {h}",
            tks_ontology::rules::predicate::FLAG_STALE_PLAN
        ));
    }
    if stage_only && conflicts.is_empty() {
        reject_reason = Some(match cand.get("stage_reason") {
            Some(v) if truthy(v) => py_str(v),
            _ => "stage_only".into(),
        });
    }
    if let (Some(u), true) = (&unresolved_date, conflicts.is_empty()) {
        reject_reason = Some(format!(
            "date_unresolved: target_date text {} could not be resolved to a day",
            tks_ontology::py_repr(u)
        ));
    }
    let object_entity_id =
        if is_entity_obj && !object_unresolved && reg.resolve_entity(&obj).is_some_and(|e| !e.is_empty()) {
            Some(obj.clone())
        } else {
            None
        };

    // the manifest entry: the reference reads it while building the result dict, in this order
    let observed_at = meta_get(meta, "date")?.clone();
    let ingested_at = match &observed_at {
        Value::String(s) => format!("{s}T00:00:00Z"),
        other => {
            return Err(Rejection::Fault(Fault::new(
                FaultKind::InvalidType,
                format!(
                    "unsupported operand type(s) for +: '{}' and 'str'",
                    type_name(other)
                ),
            )));
        }
    };
    let source_fidelity = if derived {
        json!("DERIVED")
    } else {
        meta_get(meta, "type")?.clone()
    };
    let source_doc = meta_get(meta, "file")?.clone();
    let date_confidence = {
        let confs: Vec<Option<&str>> = date_info
            .values()
            .map(|i| i.get("confidence").and_then(Value::as_str))
            .collect();
        worst(&confs)
    };
    let quote_span = match cand.get("quote") {
        Some(v) if truthy(v) => v.clone(),
        _ => json!(""),
    };
    let flag_list: Vec<String> = flags.into_iter().collect();
    Ok(Fact {
        subject: subject_id.clone().unwrap_or_else(|| subj_surface.clone()),
        predicate: pid,
        qualifiers: quals,
        object: obj,
        object_entity_id,
        valid_from,
        observed_at,
        ingested_at,
        assertion_mode: mode,
        time_resolution: tres,
        source_fidelity,
        source_doc,
        source_spans: vec![quote_span],
        extractor_ver: if derived {
            // `derive-3` when `derive_rule_version >= 3`, else `derive-2`
            if cand
                .get("derive_rule_version")
                .and_then(Value::as_i64)
                .is_some_and(|v| v >= 3)
            {
                DERIVED_EXTRACTOR_VER
            } else {
                DERIVED_EXTRACTOR_VER_V2
            }
        } else {
            EXTRACTOR_VER
        },
        supersedes,
        matched_via_subject: svia,
        matched_via_object: ovia,
        matched_confidence: conf,
        fuzzy_surface,
        date_basis: if date_info.is_empty() {
            None
        } else {
            Some(date_info)
        },
        date_confidence,
        staged,
        subject_surface: subj_surface,
        object_surface: if is_entity_obj { Some(obj_surface_in) } else { None },
        subject_entity_id: subject_id,
        subject_type_guess: type_guess_of(cand.get("subject_type_guess")),
        object_type_guess: if is_entity_obj {
            Some(type_guess_of(cand.get("object_type_guess")))
        } else {
            None
        },
        reject_reason,
        flags: if flag_list.is_empty() {
            None
        } else {
            Some(flag_list.join(","))
        },
        type_conflict: !conflicts.is_empty(),
        derived,
        derived_from: if derived {
            Some(cand.get("derived_from").cloned().unwrap_or(Value::Null))
        } else {
            None
        },
        revision: meta
            .get("revision")
            .filter(|v| !v.is_boolean())
            .and_then(Value::as_i64)
            .filter(|r| *r >= 2),
    })
}

// ------------------------------------------------------------------------------------------------ fact ids

/// `fact_key_ids(fact)`: `(fact_id, claim_key)` of a validated fact dict. Staged endpoints hash on the normalised surface
/// (stable). `fact` needs `subject`, `predicate`, `qualifiers`, `object`, `observed_at`, `source_doc`, `assertion_mode` and
/// `valid_from` (`KeyError` otherwise), all strings except `valid_from` (null hashes as empty) and `qualifiers` (a dict).
pub fn fact_key_ids(fact: &Value) -> Result<(String, String), Fault> {
    let get = |k: &str| -> Result<&Value, Fault> {
        fact.get(k).ok_or_else(|| Fault::missing_key(format!("'{k}'")))
    };
    let flag = |k: &str| fact.get(k).is_some_and(truthy);
    // `_staged_key(v)`: `normalize(v) or v.lower()`; a falsy non-string normalises to "" and then has no `.lower` (AttributeError),
    // a truthy one is the TypeError of `normalize`
    let staged_key_of = |v: &Value| -> Result<String, Fault> {
        match v {
            Value::String(s) => Ok(staged_key(s)),
            x if truthy(x) => Err(Fault::new(
                FaultKind::InvalidType,
                format!("normalize() argument 2 must be str, not {}", type_name(x)),
            )),
            x => Err(Fault::new(
                FaultKind::Other,
                format!(
                    "AttributeError: '{}' object has no attribute 'lower'",
                    type_name(x)
                ),
            )),
        }
    };
    let subject_value = get("subject")?;
    let staged_subject = !flag("subject_entity_id") && flag("staged");
    let subj: Value = if staged_subject {
        Value::String(format!("?{}", staged_key_of(subject_value)?))
    } else {
        subject_value.clone()
    };
    let unresolved_obj = flag("staged")
        && flag("object_surface")
        && !flag("object_entity_id")
        && get("object")? == fact.get("object_surface").unwrap_or(&Value::Null);
    let object_value = get("object")?;
    let obj: Value = if unresolved_obj {
        Value::String(format!("?{}", staged_key_of(object_value)?))
    } else {
        object_value.clone()
    };
    // the arguments of `fact_ids(...)` are read in this order, so a missing key wins over a wrong type
    let predicate = get("predicate")?;
    let quals_value = get("qualifiers")?;
    let observed_at = get("observed_at")?;
    let source_doc = get("source_doc")?;
    let mode = get("assertion_mode")?;
    let valid_from = get("valid_from")?;
    let quals: Vec<(String, String)> = match quals_value {
        Value::Object(o) => o.iter().map(|(k, v)| (k.clone(), py_str(v))).collect(),
        v if !truthy(v) => Vec::new(),
        other => {
            return Err(Fault::new(
                FaultKind::Other,
                format!(
                    "AttributeError: '{}' object has no attribute 'items'",
                    type_name(other)
                ),
            ));
        }
    };
    let string_of = |v: &Value| -> Result<String, Fault> {
        match v {
            Value::String(s) => Ok(s.clone()),
            other => Err(Fault::new(
                FaultKind::InvalidType,
                format!("sequence item: expected str instance, {} found", type_name(other)),
            )),
        }
    };
    // `"|".join([...])` checks the items in order
    let subj = string_of(&subj)?;
    let pred = string_of(predicate)?;
    let obj = string_of(&obj)?;
    let observed_at = string_of(observed_at)?;
    let source_doc = string_of(source_doc)?;
    let mode = string_of(mode)?;
    let valid_from = if truthy(valid_from) {
        Some(string_of(valid_from)?)
    } else {
        None
    };
    // RX-10: a fact re-dated by its stated-on date hashes the valid_from the extraction gave
    let valid_from =
        tks_core::ids::id_valid_from(valid_from.as_deref(), fact.get("date_basis")).map(str::to_string);
    let pairs: Vec<(&str, &str)> = quals.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
    Ok(fact_ids(&FactKey {
        subject: &subj,
        predicate: &pred,
        qualifiers: &pairs,
        object: &obj,
        observed_at: &observed_at,
        source_doc: &source_doc,
        assertion_mode: &mode,
        valid_from: valid_from.as_deref(),
    }))
}

// ------------------------------------------------------------------------------------------------ parse_response

/// Why a response could not be parsed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ParseError {
    /// the reference's `NoJsonObject` (`ValidationError("response contains no JSON object")`)
    NoJsonObject,
    /// the reference's `InvalidJson` (a `json.JSONDecodeError` and a `ValidationError`): the text of the exception
    InvalidJson(String),
    /// `BadType`: a response that is not text, a number with more digits than the interpreter converts, nesting beyond the
    /// recursion limit
    BadType(String),
}

impl ParseError {
    /// The text of the reference's exception.
    #[must_use]
    pub fn message(&self) -> String {
        match self {
            Self::NoJsonObject => "response contains no JSON object".into(),
            Self::InvalidJson(m) | Self::BadType(m) => m.clone(),
        }
    }
}

fn loads_typed(text: &str) -> Result<Value, Result<String, ParseError>> {
    use crate::jsonpy::{JsonError, loads};
    match loads(text) {
        Ok(v) => Ok(v),
        Err(JsonError::Decode { text, .. }) => Err(Ok(text)),
        Err(JsonError::TooManyDigits) => Err(Err(ParseError::BadType(
            "bad type: a number in the response has too many digits".into(),
        ))),
        Err(JsonError::TooDeep) => Err(Err(ParseError::BadType(
            "bad type: the response is nested too deeply".into(),
        ))),
    }
}

/// `parse_response(raw)`: strict JSON with one recovery attempt (markdown fences and leading prose are stripped: the span from
/// the first `{` to the last `}`). Returns whatever JSON value the text holds (an object for a well-formed answer; the callers
/// reject any other top-level shape). Read with [`crate::jsonpy`], the reference's `json.loads`.
pub fn parse_response(raw: &str) -> Result<Value, ParseError> {
    let raw = raw.trim_matches(is_py_space);
    match loads_typed(raw) {
        Ok(v) => Ok(v),
        Err(Err(e)) => Err(e),
        Err(Ok(_)) => {
            let (Some(a), Some(b)) = (raw.find('{'), raw.rfind('}')) else {
                return Err(ParseError::NoJsonObject);
            };
            if b < a {
                return Err(ParseError::NoJsonObject);
            }
            match loads_typed(&raw[a..=b]) {
                Ok(v) => Ok(v),
                Err(Ok(msg)) => Err(ParseError::InvalidJson(msg)),
                Err(Err(e)) => Err(e),
            }
        }
    }
}

/// `parse_response` of an untyped value: a number, a list, null or a boolean is `BadType` (the response must be text).
pub fn parse_response_value(raw: &Value) -> Result<Value, ParseError> {
    match raw {
        Value::String(s) => parse_response(s),
        other => Err(ParseError::BadType(
            tks_ontology::bad_type("the response", "a string of JSON text", other).message,
        )),
    }
}
