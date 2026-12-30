//! Unit tests; the expected values were produced by the reference (`tks/candidates.py`, Python 3.9).

use super::*;
use crate::difflib::{Tag, matching_blocks, opcodes};

fn chars(s: &str) -> Vec<char> {
    s.chars().collect()
}

#[test]
fn stem_follows_the_naive_suffix_rules() {
    for (t, want) in [
        ("series", "sery"),
        ("buses", "buse"),
        ("batteries", "battery"),
        ("boxes", "box"),
        ("glasses", "glass"),
        ("bus", "bus"),
        ("class", "class"),
        ("x2s", "x2s"),
        ("ab", "ab"),
    ] {
        assert_eq!(stem(t), want, "{t}");
    }
}

#[test]
fn phonetic_keys() {
    for (w, want) in [
        ("Knight", "nt"),
        ("phone", "fn"),
        ("Schmidt", "skmdt"),
        ("Thomas", "tms"),
        ("xerox", "srks"),
        ("cage", "kj"),
        ("Catherine", "ktrn"),
        ("judge", "j"),
        ("wright", "rt"),
        ("", ""),
        ("---", ""),
    ] {
        assert_eq!(phonetic_key(w), want, "{w}");
    }
}

#[test]
fn levenshtein_counts_code_points() {
    assert_eq!(levenshtein("kitten", "sitting"), 3);
    assert_eq!(levenshtein("\u{1f600}", "a"), 1);
    assert_eq!(levenshtein("", "abc"), 3);
    assert_eq!(levenshtein("abc", "abc"), 0);
    assert!((ratio("", "") - 1.0).abs() < f64::EPSILON);
}

#[test]
fn difflib_matches_python_opcodes() {
    let (a, b) = (chars("abxcd"), chars("abycd"));
    assert_eq!(
        opcodes(&a, &b),
        vec![
            (Tag::Equal, 0, 2, 0, 2),
            (Tag::Replace, 2, 3, 2, 3),
            (Tag::Equal, 3, 5, 3, 5)
        ]
    );
    let (a, b) = (chars("qabxcd"), chars("abycdf"));
    assert_eq!(matching_blocks(&a, &b), vec![(1, 0, 2), (4, 3, 2), (6, 6, 0)]);
    assert_eq!(
        opcodes(&a, &b),
        vec![
            (Tag::Delete, 0, 1, 0, 0),
            (Tag::Equal, 1, 3, 0, 2),
            (Tag::Replace, 3, 4, 2, 3),
            (Tag::Equal, 4, 6, 3, 5),
            (Tag::Insert, 6, 6, 5, 6),
        ]
    );
}

#[test]
fn scores_and_reasons_of_the_reference() {
    let (s, r) = pair_score("Sync Engine", "Sink Enjin", false);
    assert!((s - 0.9).abs() < 1e-12);
    assert_eq!(r, vec!["sounds alike (phonetic key 'snkenjn')"]);
    let (s, r) = pair_score("ABC60", "ABC62", false);
    assert!((s - 0.35).abs() < 1e-12);
    assert_eq!(r, vec!["identifiers differ in digits: not treated as a variant"]);
    let (s, r) = pair_score("UI-V2", "API-V2", false);
    assert!((s - 0.255).abs() < 1e-12);
    assert_eq!(r, Vec::<String>::new());
    let (s, r) = pair_score("WHO", "World Health Organization", false);
    assert!((s - 0.88).abs() < 1e-12);
    assert_eq!(r, vec!["'WHO' is the initialism of 'World Health Organization'"]);
    let (s, r) = pair_score("J. Smith", "John Smith", true);
    assert!((s - 0.74).abs() < 1e-12);
    assert_eq!(
        r,
        vec![
            "initial + surname of 'John Smith'",
            "short tokens 'j' / 'john' differ: capped at possible_variant"
        ]
    );
}

#[test]
fn bands_use_the_quantised_score() {
    assert_eq!(band(0.85), "likely_variant");
    assert_eq!(band(0.8499), "possible_variant");
    assert_eq!(band(0.6), "possible_variant");
    assert_eq!(band(0.59), "new_concept");
}

#[test]
fn classify_generic_surfaces() {
    for s in [
        "the team",
        "http://x.io/a",
        "12/25/2026",
        "Q3 2026",
        "$1,200.50",
        "next week",
        "someone",
        "a.b.com",
        "fy25",
        "1 2 3",
        "(42)",
        "",
        "  ",
        "www.example.org/x",
        "2026-3-4",
        "h2",
    ] {
        assert_eq!(classify(s), Some("generic"), "{s:?}");
    }
    for s in [
        "WHO",
        "Alice Smith",
        "Sync Engine",
        "may",
        "Project Hydra",
        "v2 api",
    ] {
        assert_eq!(classify(s), None, "{s:?}");
    }
}

#[test]
fn python_character_classes() {
    assert!(pychars::is_digit('\u{b2}'));
    assert!(pychars::is_digit('\u{24ea}'));
    assert!(!pychars::is_decimal('\u{b2}'));
    assert!(pychars::is_decimal('\u{0663}'));
    assert!(pychars::is_alpha('\u{4e00}'));
    assert!(!pychars::is_alpha('\u{b2}'));
    assert!(pychars::is_word('_'));
    assert!(!pychars::is_word('-'));
}

#[test]
fn forms_of_identifiers() {
    let f = make_form("v2.1");
    assert_eq!(f.stoks, ["v2", "1"]);
    assert_eq!(f.compact, "v21");
    assert!(f.has_digit);
    assert_eq!(f.idents, vec![vec!["v".to_string(), "2".into(), "1".into()]]);
    let g = make_form("Harbor-View vs harbour-view");
    assert_eq!(
        identifier_conflict(&make_form("harbor-view"), &make_form("harbour-view")),
        None
    );
    assert_eq!(g.idents.len(), 2);
}

#[test]
fn token_weights_down_weight_repeated_and_generic_words() {
    let forms: Vec<Form> = ["Hydra team", "Orca team", "Nova team"]
        .iter()
        .map(|s| make_form(s))
        .collect();
    let w = token_weights(&forms);
    assert_eq!(w.get("team"), Some(&0.35));
    assert_eq!(w.get("hydra"), None);
}

#[test]
fn most_frequent_is_order_and_seed_independent() {
    assert_eq!(most_frequent(&["Person", "Project"]).as_deref(), Some("Person"));
    assert_eq!(most_frequent(&["Project", "Person"]).as_deref(), Some("Person"));
    assert_eq!(
        most_frequent(&["Project", "Person", "Project"]).as_deref(),
        Some("Project")
    );
    assert_eq!(most_frequent(&["beta", "Alpha"]).as_deref(), Some("Alpha"));
    assert_eq!(
        most_frequent(&["person", "Person"]).as_deref(),
        Some("Person"),
        "casefold tie: code point order"
    );
    assert_eq!(most_frequent(&["", ""]), None);
    assert_eq!(most_frequent::<&str>(&[]), None);
    assert_eq!(
        most_frequent_counts([("Person", 2), ("Project", 3), ("Team", 0)]).as_deref(),
        Some("Project")
    );
    assert_eq!(most_frequent_counts([("Person", 0)]), None);
}

#[test]
fn ratio_at_least_equals_the_full_ratio_above_the_floor() {
    let alpha = ['a', 'b', 'c', 'é', 'x'];
    let mut seed: u64 = 7;
    let mut word = |n: usize| -> String {
        (0..n)
            .map(|_| {
                seed = seed
                    .wrapping_mul(6_364_136_223_846_793_005)
                    .wrapping_add(1_442_695_040_888_963_407);
                alpha[usize::try_from(seed >> 61).unwrap_or(0) % alpha.len()]
            })
            .collect()
    };
    for i in 0..3000 {
        let (a, b) = (word(i % 13), word((i * 7) % 11));
        for floor in [0.7, 0.85, crate::DISTINCT_RATIO] {
            let full = crate::ratio(&a, &b);
            let want = if full >= floor { full } else { 0.0 };
            assert_eq!(
                crate::ratio_at_least(&a, &b, floor).to_bits(),
                want.to_bits(),
                "{a} {b} {floor}"
            );
        }
    }
}

#[test]
fn score_memo_and_disk_cache_return_the_uncached_score() {
    let raws = [
        "Payments Service",
        "payment svc",
        "PaySvc",
        "Ana Lopez",
        "A. Lopez",
        "billing-v2",
        "billing v3",
        "ledger",
    ];
    let forms: Vec<crate::Form> = raws.iter().map(|r| crate::make_form(r)).collect();
    let w = crate::token_weights(&forms);
    let dir = std::env::temp_dir().join(format!("tks-cand-memo-{}", std::process::id()));
    let path = crate::score_cache_path(&dir, "pair_scores.marshal", false);
    for round in 0..3 {
        crate::memo::clear_memos();
        let g = crate::PersistentScores::open(path.clone());
        for a in &forms {
            for b in &forms {
                for p in [false, true] {
                    let want = crate::score_forms_uncached(a, b, &w, p, false);
                    assert_eq!(crate::score_forms(a, b, &w, p, false), want, "round {round}");
                    assert_eq!(
                        crate::score_forms(a, b, &w, p, false),
                        want,
                        "round {round} (memo)"
                    );
                }
            }
        }
        drop(g);
        assert!(path.as_ref().is_some_and(|p| p.exists()));
    }
    let _ = std::fs::remove_dir_all(dir);
}

/// `TKS_BENCH_SURFACES=<file, one surface per line> cargo test --release -p tks-candidates bench_pairs -- --ignored --nocapture`
#[test]
#[ignore = "benchmark"]
fn bench_pairs() {
    let Ok(p) = std::env::var("TKS_BENCH_SURFACES") else {
        return;
    };
    let text = std::fs::read_to_string(p).unwrap_or_default();
    let forms: Vec<crate::Form> = text.lines().map(crate::make_form).collect();
    let w = crate::token_weights(&forms);
    let run = |f: &dyn Fn(&crate::Form, &crate::Form) -> f64| {
        let t = std::time::Instant::now();
        let mut s = 0.0;
        for a in &forms {
            for b in &forms {
                s += f(a, b);
            }
        }
        (t.elapsed(), s)
    };
    let (t0, s0) = run(&|a, b| crate::score_forms_uncached(a, b, &w, false, false).0);
    let (tn, sn) = run(&|a, b| crate::score_forms(a, b, &w, false, false).0);
    assert_eq!(s0.to_bits(), sn.to_bits());
    let scope = crate::MemoScope::open();
    crate::memo::clear_memos();
    let (t1, s1) = run(&|a, b| crate::score_forms(a, b, &w, false, false).0);
    let (t2, s2) = run(&|a, b| crate::score_forms(a, b, &w, false, false).0);
    assert_eq!(s0.to_bits(), s1.to_bits());
    assert_eq!(s0.to_bits(), s2.to_bits());
    drop(scope);
    let dir = std::env::temp_dir().join(format!("tks-cand-bench-{}", std::process::id()));
    let path = crate::score_cache_path(&dir, "pair_scores", false);
    drop(crate::PersistentScores::open(path.clone()));
    let g = crate::PersistentScores::open(path.clone());
    let (t3, s3) = run(&|a, b| crate::score_forms(a, b, &w, false, false).0);
    drop(g);
    crate::memo::clear_memos();
    let g = crate::PersistentScores::open(path);
    let (t4, s4) = run(&|a, b| crate::score_forms(a, b, &w, false, false).0);
    drop(g);
    let _ = std::fs::remove_dir_all(dir);
    assert_eq!((s0.to_bits(), s0.to_bits()), (s3.to_bits(), s4.to_bits()));
    eprintln!(
        "{} pairs: uncached {t0:?}, no scope {tn:?}, memo filling {t1:?}, memo {t2:?}, disk filling {t3:?}, next process from disk {t4:?}",
        forms.len() * forms.len()
    );
}
