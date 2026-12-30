//! `tks-validate`: the pure validators of the extraction pipeline.
//!
//! * [`extract`]: `validate_fact` (one extracted candidate -> the normalised fact the store ingests or stages), `fact_key_ids`,
//!   `parse_response`, `surface_in_source`, `type_conflicts`, `extends_wrong_type` (`tks/extract.py`);
//! * [`commitments`]: `valid_date`, `validate_record`, `validate_entities` (`tks/commitments.py`).
//!
//! No store, no model, no clock, no file: the registry is an [`tks_ontology::EntityRegistry`] (the reference passes its `Store`),
//! the document text and the manifest entry are arguments. What needs the store (`apply_doc`, `store_fact`, `eval`,
//! `staged_with_suggestions`, `rebind`) is the M6 engine.
//!
//! **Dynamic typing.** The candidates are what a model wrote, so every field can have any JSON type. The validators take
//! `serde_json::Value` and follow Python's rules where the reference does: `x or ""` for a falsy value, `TypeError` (kind
//! `invalid_type`) for a truthy non-string passed to a string function, `AttributeError` (kind `other`) for `.strip()` on a
//! non-string, `str()` / `repr()` of any value in messages. A rejection of the reference (`ValidationError` / `ValueError`) is
//! [`Rejection::Rejected`] with the reference's exact message; every other exception is [`Rejection::Fault`].

pub mod commitments;
pub mod dateraw;
pub mod extract;
pub mod jsonpy;
mod pyops;

use tks_core::Fault;

/// Why a candidate was not accepted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Rejection {
    /// The reference raised `ValidationError` (`extract`) or `ValueError` (`commitments`): a reportable defect of the candidate.
    Rejected(String),
    /// `BadType` (a `ValidationError` too, issue code `BAD_TYPE`): a field of the wrong JSON type, or text that is not valid
    /// Unicode. The message names the field and the JSON type, never the value.
    BadType(String),
    /// Any other exception of the reference (a wrong type reaching a string function, a missing key of the manifest entry).
    Fault(Fault),
}

impl Rejection {
    pub(crate) fn rejected(message: impl Into<String>) -> Self {
        Self::Rejected(message.into())
    }

    /// The text of the reference's exception.
    #[must_use]
    pub fn message(&self) -> &str {
        match self {
            Self::Rejected(m) | Self::BadType(m) => m,
            Self::Fault(f) => &f.message,
        }
    }
}

impl std::fmt::Display for Rejection {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.message())
    }
}

impl std::error::Error for Rejection {}

impl From<Fault> for Rejection {
    fn from(f: Fault) -> Self {
        Self::Fault(f)
    }
}

impl Rejection {
    /// The issue code of the rejection when it has one (`BAD_TYPE`).
    #[must_use]
    pub fn code(&self) -> Option<&'static str> {
        matches!(self, Self::BadType(_)).then_some("BAD_TYPE")
    }
}

impl From<tks_ontology::BadType> for Rejection {
    fn from(b: tks_ontology::BadType) -> Self {
        Self::BadType(b.message)
    }
}

impl From<tks_ontology::OntologyError> for Rejection {
    fn from(e: tks_ontology::OntologyError) -> Self {
        match e {
            tks_ontology::OntologyError::Fault(f) => Self::Fault(f),
            tks_ontology::OntologyError::BadType(b) => Self::BadType(b.message),
            other => Self::Rejected(other.message()),
        }
    }
}

impl From<Rejection> for Fault {
    fn from(r: Rejection) -> Self {
        match r {
            Rejection::Fault(f) => f,
            Rejection::Rejected(m) | Rejection::BadType(m) => Fault::invalid_value(m),
        }
    }
}

#[cfg(test)]
mod tests;
