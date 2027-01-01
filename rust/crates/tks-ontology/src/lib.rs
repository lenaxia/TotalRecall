//! `tks-ontology`: the closed ontology of TKS 1.0 (port of `tks/ontology.py`).
//!
//! The predicate table, the enums and `ONTOLOGY_VERSION` are **generated** into `generated.rs` by `rust/tools/gen_ontology.py` from the
//! spec (`spec/schemas/PredicateRule.json`, `Common.json`, `spec/examples/valid/Capabilities.json`) and checked against `tks/ontology.py`
//! and `tks/workspace.py` before anything is written. Two tests close the loop at every `cargo test`: the table is re-derived from
//! the spec files and compared field by field, and (with `TKS_PY_DIFF=1`, Python available) the generated file is compared with the
//! generator output and with the reference module. A change of the spec or of the reference therefore fails a test until
//! the file is regenerated.
//!
//! Slot identity: [`slot_key`] / [`canonical_qualifiers`] (`subject|predicate|k=v,k=v`, qualifiers sorted by code point).

#[rustfmt::skip] // generated: byte-for-byte what rust/tools/gen_ontology.py prints
mod generated;

mod badtype;
pub mod fold;
mod registry;
pub mod rules;
mod validate;

pub use badtype::{BadType, bad_type, json_type, show, text_ok, truthy, want_str, want_str_list};
pub use registry::{EntityRecord, EntityRegistry, MemRegistry};
pub use validate::{
    OntologyError, Resolve, check_object_type_via, check_subject_type_via, validate_object,
    validate_qualifiers_value, validate_subject,
};

pub use generated::{
    ASSERTION_MODES, ELIGIBLE_MODES, ENTITY_TYPES, FIDELITY_RANK, ONTOLOGY_VERSION, PREDICATES,
    STATUS_VALUES, TIME_RESOLUTIONS, WINNABLE_RESOLUTIONS,
};

use std::collections::BTreeSet;
use std::fmt::{self, Write as _};
use tks_core::SortDyn;
use tks_textnorm::is_py_space;
use unicode_general_category::{GeneralCategory, get_general_category};

pub const FORWARD_DECISION: &str = "FORWARD_DECISION";
pub const BACKGROUND_RESTATEMENT: &str = "BACKGROUND_RESTATEMENT";
pub const OBSERVATION: &str = "OBSERVATION";
pub const HEDGED: &str = "HEDGED";
pub const CONDITIONAL: &str = "CONDITIONAL";
/// Structural removal on multi-cardinality slots.
pub const RETRACTION: &str = "RETRACTION";

pub const DESIGN_DOC: &str = "DESIGN_DOC";
pub const RAW_TRANSCRIPT: &str = "RAW_TRANSCRIPT";
pub const STT_SUMMARY: &str = "STT_SUMMARY";
pub const DERIVED: &str = "DERIVED";

pub const UNKNOWN: &str = "UNKNOWN";

/// Every entity type, in the reference's order (`ALL_TYPES`): the endpoints of `related_to`.
pub const ALL_TYPES: &[&str] = &["Person", "Team", "Service", "Project", "Concept"];
/// The endpoints of `replaces` / `part_of` / `depends_on` (`THING_TYPES`: not a person).
pub const THING_TYPES: &[&str] = &["Team", "Service", "Project", "Concept"];
/// The graph predicates of ontology version 5 (`GRAPH_PREDICATES`).
pub const GRAPH_PREDICATES: &[&str] = &["replaces", "part_of", "depends_on", "related_to"];

/// `extract.MILESTONE_RULE` (SJ-2): the item a target date belongs to when it is not the subject's own end date.
pub const MILESTONE_RULE: &str = "target_date \"milestone\": the sub-item, phase, workstream, scenario or region the date belongs to when the sentence names one that is not the subject's own completion / launch (\"migrate X endpoints to TLS by 12/04\" -> subject X, milestone \"endpoints TLS migration\"; \"begin X before 12/18\" -> milestone \"start\"; \"phase 2 of X in March\" -> \"phase 2\"; a row under a section or group row -> that label); leave {} for the subject's own target date. Two dates of two milestones are two facts with two milestones, never one change";
/// `extract.MILESTONE_RULE_SHORT`: the compact guide's form.
pub const MILESTONE_RULE_SHORT: &str =
    "target_date milestone = the part / phase / start the date is of, when not the subject's own end date";

/// `extract.qualifier_rule(short)`: which predicates take which qualifiers, for the prompts (a qualifier a predicate does not take
/// rejects the whole answer). `short`: the compact guide's form.
#[must_use]
pub fn qualifier_rule(short: bool) -> String {
    let mut pq: Vec<(&str, Vec<&str>)> = PREDICATES
        .iter()
        .map(|p| {
            let mut ks: Vec<&str> = p.qualifiers.to_vec();
            ks.sort_unstable();
            (p.id, ks)
        })
        .collect();
    pq.sort_by_dyn(|a, b| a.0.cmp(b.0));
    if short {
        let parts: Vec<String> = pq
            .iter()
            .flat_map(|(p, ks)| ks.iter().map(move |k| format!("{p} {{\"{k}\"}}")))
            .collect();
        return format!(
            "qualifiers: {}; any other predicate {{}}. {MILESTONE_RULE_SHORT}",
            parts.join(", ")
        );
    }
    let takes: Vec<String> = pq
        .iter()
        .flat_map(|(p, ks)| {
            ks.iter()
                .map(move |k| format!("{p} takes {{\"{k}\": \"...\"}} (optional)"))
        })
        .collect();
    format!(
        "qualifiers: {}; every other predicate takes only {{}}. Any other qualifier key rejects the whole answer: put a date in object / valid_from, never in qualifiers. {MILESTONE_RULE}",
        takes.join("; ")
    )
}

/// `PREDICATE_QUALIFIERS[predicate]`: the qualifier keys a predicate takes (sorted); `None` for an unknown predicate.
#[must_use]
pub fn predicate_qualifiers(id: &str) -> Option<&'static [&'static str]> {
    predicate(id).map(|p| p.qualifiers)
}

/// What a predicate's object is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ObjectKind {
    /// an entity of one of `object_types`
    Entity,
    /// free value (`status`)
    Value,
    /// a calendar date: kept for specs that name it; the reference and the current spec call `target_date`'s kind `value` (D36)
    Date,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cardinality {
    Single,
    Multi,
}

/// One predicate rule (the spec's `PredicateRule`, plus the prompt aliases of the reference).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Predicate {
    pub id: &'static str,
    pub subject_types: &'static [&'static str],
    pub object_types: &'static [&'static str],
    pub object_kind: ObjectKind,
    pub cardinality: Cardinality,
    /// ontology 4: the later statement outranks fidelity (`status`, `target_date`); read by `crate::fold::sort_key`
    pub recency_first: bool,
    /// allowed qualifier keys
    pub qualifiers: &'static [&'static str],
    /// surface phrases the extraction prompt lists for the predicate (reference data, not part of the spec)
    pub aliases: &'static [&'static str],
}

/// The rule of predicate `id`.
#[must_use]
pub fn predicate(id: &str) -> Option<&'static Predicate> {
    PREDICATES.iter().find(|p| p.id == id)
}

/// `ontology.is_recency_first`: false for an unknown predicate.
#[must_use]
pub fn is_recency_first(id: &str) -> bool {
    predicate(id).is_some_and(|p| p.recency_first)
}

/// Rank of a source fidelity (`DESIGN_DOC` 4 .. `DERIVED` 1).
#[must_use]
pub fn fidelity_rank(fidelity: &str) -> Option<u8> {
    FIDELITY_RANK
        .iter()
        .find(|(f, _)| *f == fidelity)
        .map(|(_, r)| *r)
}

/// May a fact of this assertion mode win a slot?
#[must_use]
pub fn is_eligible_mode(mode: &str) -> bool {
    ELIGIBLE_MODES.contains(&mode)
}

// ---------------------------------------------------------------------------------------------
// errors
// ---------------------------------------------------------------------------------------------

/// A candidate that violates the ontology (the reference's `ValidationError`, a `ValueError`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ValidationError {
    pub message: String,
}

impl fmt::Display for ValidationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for ValidationError {}

impl From<ValidationError> for tks_core::Fault {
    fn from(e: ValidationError) -> Self {
        tks_core::Fault::invalid_value(e.message)
    }
}

/// A RESOLVED endpoint whose entity type the predicate does not allow (the reference's `TypeConflict`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TypeConflict {
    /// `subject` or `object`
    pub endpoint: &'static str,
    pub entity_id: String,
    pub entity_type: Option<String>,
    pub predicate: String,
    pub expected: Vec<String>,
}

impl TypeConflict {
    /// The message of the reference: `predicate P requires E type in (..), got T`.
    #[must_use]
    pub fn message(&self) -> String {
        let expected: Vec<String> = self.expected.iter().map(|e| py_repr(e)).collect();
        let tuple = match expected.as_slice() {
            [one] => format!("({one},)"),
            many => format!("({})", many.join(", ")),
        };
        let got = self
            .entity_type
            .as_deref()
            .map_or_else(|| "None".to_string(), py_repr);
        format!(
            "predicate {} requires {} type in {tuple}, got {got}",
            self.predicate, self.endpoint
        )
    }

    /// Short reason shown in review queues: `subject is Person, owns expects ...`.
    #[must_use]
    pub fn reason(&self) -> String {
        let got = self.entity_type.as_deref().unwrap_or("None");
        format!(
            "{} is {got}, {} expects {}",
            self.endpoint,
            self.predicate,
            self.expected.join(", ")
        )
    }
}

/// Python `repr` of a `str` (quote choice and escapes of `repr`; non-printable characters by category).
#[must_use]
pub fn py_repr(s: &str) -> String {
    let quote = if s.contains('\'') && !s.contains('"') {
        '"'
    } else {
        '\''
    };
    let mut out = String::with_capacity(s.len() + 2);
    out.push(quote);
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c == quote => {
                out.push('\\');
                out.push(c);
            }
            c if printable(c) => out.push(c),
            c if (c as u32) < 0x100 => {
                let _ = write!(out, "\\x{:02x}", c as u32);
            }
            c if (c as u32) < 0x1_0000 => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => {
                let _ = write!(out, "\\U{:08x}", c as u32);
            }
        }
    }
    out.push(quote);
    out
}

fn printable(c: char) -> bool {
    use GeneralCategory::{
        Control, Format, LineSeparator, ParagraphSeparator, PrivateUse, SpaceSeparator, Surrogate, Unassigned,
    };
    c == ' '
        || !matches!(
            get_general_category(c),
            Control
                | Format
                | Surrogate
                | PrivateUse
                | Unassigned
                | LineSeparator
                | ParagraphSeparator
                | SpaceSeparator
        )
}

// ---------------------------------------------------------------------------------------------
// qualifiers and slots
// ---------------------------------------------------------------------------------------------

pub use tks_core::ids::canonical_qualifiers;

/// `subject|predicate|k=v,k=v`.
#[must_use]
pub fn slot_key<'a, I>(subject: &str, predicate: &str, qualifiers: I) -> String
where
    I: IntoIterator<Item = (&'a str, &'a str)>,
{
    format!(
        "{subject}|{predicate}|{}",
        canonical_qualifiers(qualifiers).join(",")
    )
}

/// Do the qualifier keys fit the predicate? An unknown predicate allows none.
pub fn validate_qualifiers<'a, I>(predicate: &str, keys: I) -> Result<(), ValidationError>
where
    I: IntoIterator<Item = &'a str>,
{
    let allowed: &[&str] = self::predicate(predicate).map_or(&[], |p| p.qualifiers);
    let bad: BTreeSet<&str> = keys.into_iter().filter(|k| !allowed.contains(k)).collect();
    if bad.is_empty() {
        return Ok(());
    }
    let list: Vec<String> = bad.iter().map(|k| py_repr(k)).collect();
    Err(ValidationError {
        message: format!(
            "predicate {predicate} does not allow qualifiers [{}]",
            list.join(", ")
        ),
    })
}

/// Map an extractor type guess onto [`ENTITY_TYPES`]; anything else is `unknown`.
#[must_use]
pub fn normalize_type_guess(guess: &str) -> &'static str {
    let g = guess.trim_matches(is_py_space).to_lowercase();
    ENTITY_TYPES
        .iter()
        .copied()
        .find(|t| t.to_lowercase() == g)
        .unwrap_or("unknown")
}

// ---------------------------------------------------------------------------------------------
// type signatures and values
// ---------------------------------------------------------------------------------------------

fn conflict(
    endpoint: &'static str,
    pred: &Predicate,
    entity_id: &str,
    etype: Option<&str>,
    expected: &[&str],
) -> TypeConflict {
    TypeConflict {
        endpoint,
        entity_id: entity_id.to_string(),
        entity_type: etype.map(str::to_string),
        predicate: pred.id.to_string(),
        expected: expected.iter().map(|e| (*e).to_string()).collect(),
    }
}

/// Is the entity type allowed as the subject of the predicate? (`check_subject_type` with the type already resolved.)
pub fn check_subject_type(
    predicate: &Predicate,
    entity_id: &str,
    etype: Option<&str>,
) -> Result<(), TypeConflict> {
    match etype {
        Some(t) if predicate.subject_types.contains(&t) => Ok(()),
        _ => Err(conflict(
            "subject",
            predicate,
            entity_id,
            etype,
            predicate.subject_types,
        )),
    }
}

/// Is the entity type allowed as the object of the predicate?
pub fn check_object_type(
    predicate: &Predicate,
    entity_id: &str,
    etype: Option<&str>,
) -> Result<(), TypeConflict> {
    match etype {
        Some(t) if predicate.object_types.contains(&t) => Ok(()),
        _ => Err(conflict(
            "object",
            predicate,
            entity_id,
            etype,
            predicate.object_types,
        )),
    }
}

/// `ontology._is_date`: a real calendar day as padded ASCII `YYYY-MM-DD` (the one canonical rule, `dates.is_iso_date`, D37):
/// `2026-13-45`, `2026-02-30`, `2025-02-29` and non-ASCII digits are refused.
#[must_use]
pub fn is_date(s: &str) -> bool {
    tks_dates::is_iso_date_str(s)
}

/// Value objects of `status` and `target_date`: the status vocabulary and the date shape. Other predicates take any value.
pub fn validate_value_object(predicate: &str, object: &str) -> Result<(), ValidationError> {
    let obj = object.trim_matches(is_py_space);
    if obj.is_empty() {
        return Err(ValidationError {
            message: "empty object".into(),
        });
    }
    if predicate == "status" && !STATUS_VALUES.contains(&obj.to_lowercase().as_str()) {
        let list: Vec<String> = STATUS_VALUES.iter().map(|s| py_repr(s)).collect();
        return Err(ValidationError {
            message: format!(
                "invalid status value: {}; expected one of [{}]",
                py_repr(obj),
                list.join(", ")
            ),
        });
    }
    if predicate == "target_date" && !is_date(obj) {
        return Err(ValidationError {
            message: format!("target_date object must be YYYY-MM-DD, got {}", py_repr(obj)),
        });
    }
    Ok(())
}

#[cfg(test)]
mod tests;
