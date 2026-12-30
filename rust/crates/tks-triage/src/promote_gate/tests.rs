use super::*;

#[test]
fn held_reasons_and_tables() {
    assert!(is_held(Some("held: item: x")));
    assert_eq!(check_name(Some("held: item: x")).as_deref(), Some("item"));
    assert_eq!(
        summary([Some("held: item: a"), Some("held: item: b"), None]).get("item"),
        Some(&2)
    );
    assert!(table_row("| a | b |"));
    assert!(!table_row("Key: v | Key: v"));
}
