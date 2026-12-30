//! `validate_subject`, `validate_object` and the resolve-callback type checks of `tks/ontology.py`.
//!
//! The reference passes `store.resolve_entity` (`resolve_entity(surface, want_type=False)`) into these functions; the Rust form
//! takes the same callback, [`Resolve`] (`(surface, want_type) -> Option<String>`), which an [`EntityRegistry`] provides through
//! [`EntityRegistry::resolve`].
//!
//! Errors: a `ValidationError` / `TypeConflict` of the reference is [`OntologyError::Validation`] / [`OntologyError::TypeConflict`];
//! an exception of another class (a `KeyError` for an unknown predicate, the `AttributeError` of `.strip()` on a non-string object)
//! is [`OntologyError::Fault`] with the neutral kind of the conformance suite.

use crate::{
    BadType, ObjectKind, STATUS_VALUES, TypeConflict, ValidationError, bad_type, check_object_type,
    check_subject_type, is_date, json_type, predicate, py_repr, text_ok, want_str,
};
use serde_json::{Map, Value};
use std::collections::BTreeSet;
use tks_core::Fault;
use tks_textnorm::is_py_space;

/// The resolution callback of the reference: `(surface, want_type)`; `want_type` asks for the type of the entity whose id is the
/// surface, otherwise the entity id the surface resolves to.
pub type Resolve<'a> = dyn Fn(&str, bool) -> Option<String> + 'a;

/// What a validator of this module can raise.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OntologyError {
    /// `ValidationError`
    Validation(ValidationError),
    /// `TypeConflict` (a `ValidationError` subclass in the reference; callers that can stage keep the fact)
    TypeConflict(TypeConflict),
    /// `BadType` (a `ValidationError` subclass, issue code `BAD_TYPE`): a value of the wrong JSON type
    BadType(BadType),
    /// any other exception of the reference (`KeyError`, `AttributeError`, ...)
    Fault(Fault),
}

impl OntologyError {
    fn invalid(message: impl Into<String>) -> Self {
        Self::Validation(ValidationError {
            message: message.into(),
        })
    }

    /// The text of the reference's exception.
    #[must_use]
    pub fn message(&self) -> String {
        match self {
            Self::Validation(v) => v.message.clone(),
            Self::TypeConflict(t) => t.message(),
            Self::BadType(b) => b.message.clone(),
            Self::Fault(f) => f.message.clone(),
        }
    }
}

impl std::fmt::Display for OntologyError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message())
    }
}

impl std::error::Error for OntologyError {}

impl From<BadType> for OntologyError {
    fn from(b: BadType) -> Self {
        Self::BadType(b)
    }
}

impl From<OntologyError> for Fault {
    fn from(e: OntologyError) -> Self {
        match e {
            OntologyError::Fault(f) => f,
            other => Fault::invalid_value(other.message()),
        }
    }
}

fn unknown_predicate(predicate: &str) -> OntologyError {
    OntologyError::Fault(Fault::missing_key(py_repr(predicate)))
}

/// `check_subject_type(predicate, entity_id, resolve_entity)`: the entity's type must be one the predicate allows as a subject.
pub fn check_subject_type_via(
    predicate_id: &str,
    entity_id: &str,
    resolve: &Resolve<'_>,
) -> Result<(), OntologyError> {
    let p = predicate(predicate_id).ok_or_else(|| unknown_predicate(predicate_id))?;
    let etype = resolve(entity_id, true);
    check_subject_type(p, entity_id, etype.as_deref()).map_err(OntologyError::TypeConflict)
}

/// `check_object_type(predicate, entity_id, resolve_entity)`.
pub fn check_object_type_via(
    predicate_id: &str,
    entity_id: &str,
    resolve: &Resolve<'_>,
) -> Result<(), OntologyError> {
    let p = predicate(predicate_id).ok_or_else(|| unknown_predicate(predicate_id))?;
    let etype = resolve(entity_id, true);
    check_object_type(p, entity_id, etype.as_deref()).map_err(OntologyError::TypeConflict)
}

/// `validate_subject(predicate, subject, resolve_entity, allow_unresolved)`: the entity id of the subject. Unresolvable: an error,
/// or `Ok(None)` when `allow_unresolved` and the subject is not blank (the caller stages the fact; type checks are deferred).
pub fn validate_subject(
    predicate_id: &str,
    subject: &str,
    resolve: &Resolve<'_>,
    allow_unresolved: bool,
) -> Result<Option<String>, OntologyError> {
    if predicate(predicate_id).is_none() {
        return Err(OntologyError::invalid(format!(
            "unknown predicate: {predicate_id}"
        )));
    }
    text_ok("subject", subject)?;
    let Some(eid) = resolve(subject, false) else {
        if allow_unresolved && !subject.trim_matches(is_py_space).is_empty() {
            return Ok(None);
        }
        return Err(OntologyError::invalid(format!(
            "subject does not resolve to a known entity: {}",
            py_repr(subject)
        )));
    };
    check_subject_type_via(predicate_id, &eid, resolve)?;
    Ok(Some(eid))
}

/// `validate_qualifiers(predicate, qualifiers)`: the qualifiers a predicate allows, from the untyped JSON values of a candidate.
/// `qualifiers` is an object of string -> string (absent, null and every falsy value mean none); any other value, or a value that
/// is not a string, is `BadType`; keys the predicate does not allow are a `ValidationError`.
pub fn validate_qualifiers_value(
    predicate_value: &Value,
    qualifiers: Option<&Value>,
) -> Result<Map<String, Value>, OntologyError> {
    let Value::String(pid) = predicate_value else {
        return Err(bad_type("predicate", "a string", predicate_value).into());
    };
    let Some(q) = qualifiers.filter(|q| crate::truthy(q)) else {
        return Ok(Map::new());
    };
    let Value::Object(o) = q else {
        return Err(bad_type("qualifiers", "an object of string -> string", q).into());
    };
    for (k, v) in o {
        if !v.is_string() {
            return Err(bad_type(&format!("qualifiers[{}]", py_repr(k)), "a string", v).into());
        }
        text_ok("qualifiers", k)?;
        if let Value::String(sv) = v {
            text_ok(&format!("qualifiers[{}]", py_repr(k)), sv)?;
        }
    }
    let allowed: &[&str] = predicate(pid).map_or(&[], |p| p.qualifiers);
    let bad: BTreeSet<&str> = o
        .keys()
        .map(String::as_str)
        .filter(|k| !allowed.contains(k))
        .collect();
    if !bad.is_empty() {
        let list: Vec<String> = bad.iter().map(|k| py_repr(k)).collect();
        return Err(OntologyError::invalid(format!(
            "predicate {pid} does not allow qualifiers [{}]",
            list.join(", ")
        )));
    }
    Ok(o.clone())
}

/// `validate_object(candidate, resolve_entity, allow_unresolved)`: the object validated against the predicate's typed signature,
/// normalised (the entity id, or the stripped value). An unresolved entity object is an error, or `Ok(None)` when `allow_unresolved`.
///
/// `candidate` is the extractor's dict: `predicate` (required), `object`, `object_kind` (default `value`). A wrong JSON type is
/// [`OntologyError::BadType`], never a fault.
pub fn validate_object(
    candidate: &Value,
    resolve: &Resolve<'_>,
    allow_unresolved: bool,
) -> Result<Option<String>, OntologyError> {
    let Some(map) = candidate.as_object() else {
        return Err(OntologyError::invalid("fact is not an object"));
    };
    let pid = match map.get("predicate") {
        Some(Value::String(s)) if predicate(s).is_some() => s.as_str(),
        Some(Value::String(s)) => {
            return Err(OntologyError::invalid(format!(
                "unknown predicate {}",
                py_repr(s)
            )));
        }
        other => {
            let t = other.map_or("null", json_type);
            return Err(OntologyError::invalid(format!("unknown predicate: {t}")));
        }
    };
    let p = predicate(pid).ok_or_else(|| unknown_predicate(pid))?;
    let kind: Option<&Value> = map.get("object_kind");
    let is_entity_kind = match kind {
        None | Some(Value::Null) => false,
        Some(Value::String(k)) => k == "entity",
        Some(other) => return Err(bad_type("object_kind", "a string", other).into()),
    };
    let obj = want_str(map, "object", None)?
        .unwrap_or("")
        .trim_matches(is_py_space)
        .to_string();
    if obj.is_empty() {
        return Err(OntologyError::invalid("empty object"));
    }
    if p.object_kind == ObjectKind::Entity || is_entity_kind {
        let Some(eid) = resolve(&obj, false) else {
            if allow_unresolved {
                return Ok(None);
            }
            return Err(OntologyError::invalid(format!(
                "object does not resolve to a known entity: {}",
                py_repr(&obj)
            )));
        };
        check_object_type_via(p.id, &eid, resolve)?;
        return Ok(Some(eid));
    }
    if p.id == "status" && !STATUS_VALUES.contains(&obj.to_lowercase().as_str()) {
        let list: Vec<String> = STATUS_VALUES.iter().map(|s| py_repr(s)).collect();
        return Err(OntologyError::invalid(format!(
            "invalid status value: {}; expected one of [{}]",
            py_repr(&obj),
            list.join(", ")
        )));
    }
    if p.id == "target_date" && !is_date(&obj) {
        return Err(OntologyError::invalid(format!(
            "target_date object must be YYYY-MM-DD, got {}",
            py_repr(&obj)
        )));
    }
    Ok(Some(obj))
}
