use super::*;

#[test]
fn golden_q3_table() {
    let table: [(f64, i128); 14] = [
        (0.0, 0),
        (-0.0, 0),
        (0.5, 500),
        (0.0005, 1),
        (-0.0005, -1),
        (0.0004999, 0),
        (0.8049999, 805),
        (0.8050001, 805),
        (1.0005, 1001),
        (2.675, 2675),
        (1e-7, 0),
        (123_456_789.1234, 123_456_789_123),
        (1.0, 1000),
        (0.8049, 805),
    ];
    for (x, want) in table {
        assert_eq!(q3(x).unwrap(), want, "q3({x})");
    }
}

#[test]
fn half_up_is_not_python_round() {
    assert_eq!(quantise(2.675, 2).unwrap(), 268); // round(2.675, 2) == 2.67
    assert_eq!(quantise(1.005, 2).unwrap(), 101); // round(1.005, 2) == 1.0
    assert_eq!(quantise(-1.5, 0).unwrap(), -2);
    assert_eq!(quantise(0.12345, 4).unwrap(), 1235);
    assert_eq!(quantise(0.85, 2).unwrap(), 85);
    assert_eq!(quantise(2.5, 0).unwrap(), 3);
    assert_eq!(quantise(0.0, 4).unwrap(), 0);
}

#[test]
fn integers_and_text() {
    assert_eq!(q3_int(1).unwrap(), 1000);
    assert_eq!(q3_int(-3).unwrap(), -3000);
    assert_eq!(quantise_text("  2.5  ", 3).unwrap(), 2500);
    assert_eq!(quantise_text("0.1234", 3).unwrap(), 123);
    assert_eq!(quantise_text("1e-3", 3).unwrap(), 1);
    assert_eq!(quantise_text("+7", 1).unwrap(), 70);
    assert!(quantise_text("abc", 3).is_err());
    assert!(quantise_text("", 3).is_err());
    assert!(quantise_text("1.2.3", 3).is_err());
}

/// Found by the Python differential test: two 17-digit strings round-trip, Python's `repr` takes the one closest to the exact value
/// (`...443.25` ties to the even digit), Rust's plain `{:e}` takes the other.
#[test]
fn shortest_repr_matches_python_on_exact_ties() {
    assert_eq!(q3(-1_982_426_649_562_443.2).unwrap(), -1_982_426_649_562_443_200);
    assert_eq!(q3(1_982_426_649_562_443.2).unwrap(), 1_982_426_649_562_443_200);
    assert_eq!(shortest_repr(0.1), "1e-1");
    assert_eq!(shortest_repr(5e-324), "5e-324");
    assert_eq!(shortest_repr(2.5), "2.5e0");
}

#[test]
fn non_finite_and_huge() {
    assert_eq!(q3(f64::NAN).unwrap_err().kind, crate::FaultKind::InvalidValue);
    assert_eq!(
        q3(f64::INFINITY).unwrap_err().kind,
        crate::FaultKind::InvalidValue
    );
    assert_eq!(q3(1e300).unwrap_err().kind, crate::FaultKind::OutOfRange);
    assert_eq!(q3(1e-300).unwrap(), 0);
}

#[test]
fn floats_back_and_text() {
    assert_eq!(q3f(0.8049999).unwrap().to_bits(), 0.805f64.to_bits());
    assert_eq!(qf(2.675, 2).unwrap().to_bits(), 2.68f64.to_bits());
    assert_eq!(fmt(2.675, 2).unwrap(), "2.68");
    assert_eq!(fmt(-0.0005, 3).unwrap(), "-0.001");
    assert_eq!(fmt(0.5, 0).unwrap(), "1");
    assert_eq!(fmt(12.0, 2).unwrap(), "12.00");
    assert_eq!(fmt(0.07, 2).unwrap(), "0.07");
}
