use super::*;

#[test]
fn sha1_known_vectors() {
    assert_eq!(sha1_hex(b"abc"), "a9993e364706816aba3e25717850c26c9cd0d89d");
    assert_eq!(sha1_hex(b""), "da39a3ee5e6b4b0d3255bfef95601890afd80709");
    assert_eq!(
        sha1_hex(b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"),
        "84983e441c3bd26ebaae4aa1f95129e5e54670f1"
    );
}

#[test]
fn tokens_split_camel_and_fold() {
    assert_eq!(tokens("reportRonan"), ["report", "ronan"]);
    assert_eq!(tokens("Jane  O'Doe_x"), ["jane", "o", "doe", "x"]);
    assert_eq!(tokens(""), Vec::<String>::new());
}

#[test]
fn split_owner_pieces() {
    assert_eq!(split_owner("Ada and Mina"), ["Ada", "Mina"]);
    assert_eq!(split_owner("Ada, Mina & Zed"), ["Ada", "Mina", "Zed"]);
    assert_eq!(split_owner("Sandy"), ["Sandy"]);
    assert_eq!(split_owner("AND"), ["", ""]);
    assert_eq!(split_owner("Ada anD Mina"), ["Ada", "Mina"]);
    assert_eq!(split_owner("brandy and"), ["brandy", ""]);
}

#[test]
fn header_lines() {
    let t = "From: Ada L\nSubject: x\nCreated By :  Mina\nnoise: no";
    assert_eq!(metadata_header_text(t, "", 40), "Ada L\nMina");
    assert_eq!(metadata_header_text("From: a", "Owner: b\nFrom: c", 40), "b\nc");
}

#[test]
fn owner_rule_basics() {
    let mut reg = tks_ontology::MemRegistry::new();
    reg.add_entity(
        "jdoe",
        "Person",
        "Jane Doe",
        &["Jane Doe".to_string(), "JD".to_string()],
    );
    assert!(owner_supported("", "x", "", None));
    assert!(owner_supported("TBD", "x", "", None));
    assert!(owner_supported("Ada", "Ada will do it", "", None));
    assert!(!owner_supported("Ada", "Mina will do it", "", None));
    assert!(owner_supported("Ada Lovelace", "Ada will do it", "", None)); // given name
    assert!(owner_supported("jdoe", "Jane Doe is here", "", Some(&reg)));
    assert!(!owner_supported("jdoe", "Jane Doe is here", "", None));
    assert!(owner_supported("Ada and Mina", "Ada Mina", "", None));
    assert!(!owner_supported("Ada and Zed", "Ada Mina", "", None));
}

#[test]
fn fix_helpers() {
    let a: Vec<String> = ["a", "b", "c"].iter().map(ToString::to_string).collect();
    let b: Vec<String> = ["b", "c"].iter().map(ToString::to_string).collect();
    assert!((overlap(&a, &b) - 2.0 / 3.0).abs() < 1e-12);
    assert!(same_person("Jane", "Jane Doe", None));
    assert!(!same_person("Jane", "Mina", None));
    assert_eq!(due_iso("Tomorrow", "2026-03-01").as_deref(), Some("2026-03-02"));
    assert_eq!(due_iso("today", "2026-03-01").as_deref(), Some("2026-03-01"));
    assert_eq!(due_iso("friday", "2026-03-01"), None);
    assert_eq!(due_iso("today", ""), None);
    // D53: the day after 9999-12-31 does not exist: unresolved, no exception
    assert_eq!(due_iso("tomorrow", "9999-12-31"), None);
    assert_eq!(due_iso("tomorrow", "9999-12-30").as_deref(), Some("9999-12-31"));
    assert_eq!(due_iso("today", "9999-12-31").as_deref(), Some("9999-12-31"));
}
