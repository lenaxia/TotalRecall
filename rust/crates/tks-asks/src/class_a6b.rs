//! Class-level regression tests of decisions A6b-1..A6b-6 (asks-a6b): synthetic variants, invented names, years 2029-2031.

use crate::settle;

#[test]
fn class_a6b_constants_compile() {
    for r in settle::constants() {
        assert!(r.check().is_ok(), "{}", r.pattern);
    }
}
