//! Unit tests; expected values were produced by the reference (`tks/chunker.py`, `tks/layouts.py`, Python 3.9).

use super::*;
use crate::layouts::{detect, is_header_line};
use crate::pyre::translate;

fn small() -> ChunkConfig {
    ChunkConfig {
        chunk_target: 60,
        chunk_hard_max: 120,
        min_chunk: 20,
        table_row_group: 2,
        ..ChunkConfig::default()
    }
}

#[test]
fn every_pattern_compiles() {
    // each `py_regex!` static compiles on first use; the forcing functions dereference them, so a bad pattern fails here
    assert_eq!(parser::force_patterns(), 22);
    assert_eq!(layouts::force_patterns(), 15);
    for r in [parser::force_patterns_deref(), layouts::force_patterns_deref()] {
        assert!(r);
    }
}

#[test]
fn shorthands_are_translated() {
    assert_eq!(translate(r"\s+\S"), r"[\s\x1c-\x1f]+[^\s\x1c-\x1f]");
    assert_eq!(translate(r"[\s=\-_]{4,}"), r"[\s\x1c-\x1f=\-_]{4,}");
    assert_eq!(translate(r"[\w.]"), r"[\p{L}\p{N}_.]");
    assert_eq!(translate(r"\d\b"), r"\d\b");
}

#[test]
fn a_table_is_chunked_by_row_groups_with_a_repeated_header() {
    let t = "# Roster\n\nSome intro text here that is long enough.\n\n| id | name | owner |\n|---|---|---|\n| 0 | bed-0 | person0 |\n| 1 | bed-1 | person1 |\n| 2 | bed-2 | person2 |\n\nAfter the table.\n";
    let p = chunk_document(t, &small(), &[]);
    let got: Vec<(&str, usize, usize, bool)> = p
        .chunks
        .iter()
        .map(|c| (c.kind.as_str(), c.start, c.end, c.header_repeat))
        .collect();
    assert_eq!(
        got,
        vec![
            ("prose", 0, 51, false),
            ("table", 53, 136, false),
            ("table", 137, 178, true)
        ]
    );
    assert_eq!(p.chunks[1].context_header, "Roster | table rows 1-2 of 3");
    assert_eq!(p.stats.units, 4);
    assert_eq!(p.stats.kinds.get("table"), Some(&2));
    let text = chunk_text(t, &p.chunks[2]);
    assert!(text.starts_with("| id | name | owner |\n|---|---|---|\n"));
    assert_eq!(row_of(&p.chunks[2], 150), Some(3));
    assert_eq!(row_of(&p.chunks[2], 0), None);
}

#[test]
fn empty_and_blank_documents_have_no_chunks() {
    for t in ["", "   \n\n  "] {
        let p = chunk_document(t, &ChunkConfig::default(), &[]);
        assert!(p.chunks.is_empty());
        assert_eq!(p.stats.units, 0);
    }
}

#[test]
fn offsets_are_code_points() {
    let t = "# \u{1f600} Title\n\ncaf\u{e9} text\n";
    let p = chunk_document(t, &ChunkConfig::default(), &[]);
    assert_eq!(p.stats.chars, t.chars().count());
    assert_eq!(p.chunks[0].end, t.trim_end().chars().count());
}

#[test]
fn trailing_metadata_hint() {
    let txt = "Action Items\nDana | Friday\nOrder the paint samples now pleaseDana | Friday\nWrite the report for the board todayPriya\nFix the build pipeline today thoroughlyRavi | TBD\nClose the old ticket nowMei\n";
    let hints = detect(txt);
    assert_eq!(hints.len(), 1);
    assert_eq!(hints[0].kind, "trailing_metadata");
    assert!((hints[0].confidence - 0.99).abs() < 1e-12);
    assert_eq!(hints[0].span, Some((27, 194)));
    assert_eq!(hints[0].evidence[0], "header: Action Items");
    assert_eq!(
        hints[0].evidence[1],
        "Order the paint samples now pleaseDana | Friday"
    );
}

#[test]
fn owner_first_and_table_hints() {
    let hints = detect(
        "Dana: order the paint samples\nRavi: write the quarterly report\nMei - fix the broken pipeline now\n",
    );
    assert_eq!(hints.len(), 1);
    assert_eq!(hints[0].kind, "owner_first_list");
    assert!((hints[0].confidence - 0.6).abs() < 1e-12);
    let hints = detect(
        "| Task | Owner | Due |\n|---|---|---|\n| a | Dana | Fri |\n| b | Ravi | Sat |\n| c | Mei | Sun |\n",
    );
    assert_eq!(hints[0].kind, "owner_column_table");
    assert!((hints[0].confidence - 0.95).abs() < 1e-12);
}

#[test]
fn header_lines() {
    for s in [
        "Action Items",
        "Owner | Due Date",
        "Next Steps:",
        "TO-DOS",
        "Who / When",
    ] {
        assert_eq!(is_header_line(s), s != "Who / When", "{s}");
    }
}

#[test]
fn norm_ws_and_locate_are_the_textnorm_rules() {
    assert_eq!(norm_ws("  a \u{a0}\n b\u{200b}c "), "a b c");
    assert_eq!(locate("one two  three", "two three", 0), Some((4, 14)));
}

#[test]
fn html_rows_need_no_closing_bracket_of_the_open_tag() {
    // the chunker's row pattern is `<tr\b.*?</tr\s*>`: the open tag may be cut by a newline (found by the differential fuzz)
    let t = "intro line\n\n<table>\n<tr\nhead</tr>\n<tr\nrow one</tr>\n<TR\nrow two</TR >\n</table>\n";
    let p = chunk_document(t, &ChunkConfig::default(), &[]);
    assert_eq!(p.chunks.len(), 1);
    let c = &p.chunks[0];
    assert_eq!((c.kind.as_str(), c.start, c.end), ("table", 0, 77));
    assert_eq!(c.header_text, "<tr\nhead</tr>");
    let rows: Vec<(usize, usize, usize)> = c.rows.iter().map(|r| (r.n, r.start, r.end)).collect();
    assert_eq!(rows, [(1, 34, 50), (2, 51, 68)]);
}
