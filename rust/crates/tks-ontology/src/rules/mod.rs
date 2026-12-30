//! `tks-rules`: pure wording rules of the extraction pipeline, shared by the validators (`tks-validate`), the derived facts
//! (`tks-passes`) and the decision side (backlog, promotion gate).
//!
//! * [`phrases`]: `tks/phrases.py`, task phrases (a surface that states an action, not a thing) and head-noun types (GQ-1);
//! * [`predicate`]: `tks/predicate_rules.py`, `uses` read as `depends_on` (GQ-5), `owns` of something else (GQ-6), rows of an old plan
//!   (GQ-10).
//!
//! Patterns run on `tks_dates::pyre` (Python `re` semantics); character classes follow Python's `str` methods.

#![forbid(unsafe_code)]
#![allow(clippy::many_single_char_names)] // short names of the reference (q, s, o, m) kept for side-by-side reading

pub mod phrases;
pub mod predicate;
mod pystr;

#[cfg(test)]
mod tests;
