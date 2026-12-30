//! Python's value rules for the few operations the validators apply to untyped candidate fields.

pub(crate) use tks_core::pyval::{clip_chars, py_repr, py_str, truthy};

pub(crate) use tks_core::pyval::py_type_name as type_name;

/// `str.lower()` of Python for the strings the validators compare: Rust's lowercase mapping agrees (final sigma included).
pub(crate) fn lower(s: &str) -> String {
    s.to_lowercase()
}
