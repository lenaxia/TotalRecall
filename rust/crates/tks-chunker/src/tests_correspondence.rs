//! `correspondence_blocks`, `author_at`, `block_at`, `authors_in`. Expected values were produced by the reference (Python 3.9).

use crate::correspondence::{
    Block, author_at, authors_in, block_at, correspondence_blocks, patterns_compile,
};
use serde_json::{Value, json};

const TICKET: &str = "--- ravi @ 2026-04-10T09:00:00Z (reply)\nI'll order a gauge today.\n\nOn Tue, Apr 7, 2026, Kofi Mensah wrote:\n> I'll call the supplier.\n";

fn blocks_of(text: &str, meta: &Value) -> Vec<Block> {
    correspondence_blocks(text, meta)
}

fn at(text: &str, needle: &str) -> (usize, usize) {
    let b = text.find(needle).unwrap_or(0);
    let s = text[..b].chars().count();
    (s, s + needle.chars().count())
}

#[test]
fn every_pattern_compiles() {
    assert!(patterns_compile());
}

#[test]
fn separator_block_with_a_quoted_child() {
    let blocks = correspondence_blocks(TICKET, &Value::Null);
    assert_eq!(blocks.len(), 2);
    assert_eq!(
        blocks[0].to_value(),
        json!({"start": 0, "end": 133, "header_end": 39, "body_start": 40, "author": "ravi", "block_date": "2026-04-10",
               "timestamp": "2026-04-10T09:00:00Z", "style": "separator", "label": "reply", "confidence": 0.95, "quoted": false,
               "author_kind": "person", "parent": null, "header": "--- ravi @ 2026-04-10T09:00:00Z (reply)", "own": [[40, 67]]})
    );
    let child = &blocks[1];
    assert_eq!(
        (child.style, child.quoted, child.parent),
        ("wrote", true, Some(0))
    );
    assert_eq!(
        (child.author.as_deref(), child.block_date.as_deref()),
        (Some("Kofi Mensah"), Some("2026-04-07"))
    );
}

#[test]
fn author_at_never_attributes_quoted_text() {
    let blocks = correspondence_blocks(TICKET, &Value::Null);
    let (s, e) = at(TICKET, "I'll order");
    let own = author_at(&blocks, s, Some(e)).unwrap();
    assert_eq!(
        (own.author.as_deref(), own.quoted, own.in_header),
        (Some("ravi"), false, false)
    );
    let (s, e) = at(TICKET, "I'll call");
    let quoted = author_at(&blocks, s, Some(e)).unwrap();
    assert_eq!(
        (quoted.author.as_deref(), quoted.quoted),
        (Some("Kofi Mensah"), true)
    );
    // a span past the end lies in no block; the header itself is `in_header`
    assert!(author_at(&blocks, 500, Some(510)).is_none());
    assert!(author_at(&blocks, 5, Some(9)).unwrap().in_header);
    assert_eq!(block_at(&blocks, 100, None).map(|b| b.style), Some("wrote"));
    assert_eq!(authors_in(&blocks, 0, 50), vec![(0, 0, 50)]);
}

#[test]
fn chat_needs_three_lines_and_machine_authors_are_system() {
    let chat = "[09:00] ravi: I'll do it\n[09:05] ines: ok\n[09:06] ravi: thanks\n";
    let blocks = correspondence_blocks(chat, &Value::Null);
    assert_eq!(
        blocks.iter().map(|b| b.style).collect::<Vec<_>>(),
        ["chat", "chat", "chat"]
    );
    assert_eq!(
        blocks_of("[09:00] ravi: I'll do it\n[09:05] ines: ok\n", &Value::Null).len(),
        0
    );
    let sys = correspondence_blocks(
        "--- svc:deploy/role-7 @ 2026-04-10T09:00:00Z ---\nrun done\n",
        &Value::Null,
    );
    assert_eq!((sys[0].author_kind, sys[0].confidence), ("system", 0.4));
}

#[test]
fn blank_and_unusual_input_gives_no_blocks() {
    assert_eq!(blocks_of("", &Value::Null).len(), 0);
    assert_eq!(blocks_of(" \n\t", &json!({"metadata_end": 3})).len(), 0);
    // the leading `Key: value` block is never a header
    assert_eq!(
        blocks_of("From: ravi @ 2026-04-10\nId: 7\n\nbody\n", &Value::Null).len(),
        0
    );
}

/// RX-8: the mail separator the pull tool writes, `--- Last, First <login@host> @ ts`, is a block of that person.
#[test]
fn a_mail_separator_with_an_address() {
    let mail = "Subject: Pump parts\n\n--- Mensah, Kofi <kmensah@example.org> @ 2031-03-02T09:00:00Z\nPlease confirm the gauge order by Friday.\n\n--- Rask, Tobi Lee <tobi@example.org> @ 2031-03-03T10:30:00Z\nConfirmed, ordered today.\n";
    let blocks = correspondence_blocks(mail, &Value::Null);
    let who: Vec<(Option<&str>, Option<&str>)> = blocks
        .iter()
        .map(|b| (b.author.as_deref(), b.block_date.as_deref()))
        .collect();
    assert_eq!(
        who,
        vec![
            (Some("Mensah, Kofi"), Some("2031-03-02")),
            (Some("Rask, Tobi Lee"), Some("2031-03-03"))
        ]
    );
    assert_eq!((blocks[0].style, blocks[0].author_kind), ("separator", "person"));
    // an address alone, or a sentence before it, is still not an author
    assert_eq!(
        correspondence_blocks(
            "--- <kmensah@example.org> @ 2031-03-02T09:00:00Z\nx\n",
            &Value::Null
        )
        .len(),
        0
    );
}
