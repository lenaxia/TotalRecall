//! Class-level regression tests of dd-noise DN-2 and DN-3 (rust-port-common "CLASS-LEVEL REGRESSION TESTS"; the design documents of
//! the kt-ingest of 2026-12-24 leaked into unrelated recall pages).
//!
//! DN-2 `class_dn_design_table_row_is_no_page_row`: a staged fact of a design document whose text and quote are one table row is a
//! grid cell, not a claim, and is no page row. The same row from a ticket, a chat or meeting notes stays (a ticket's table is often
//! the data itself), and so do a design document's prose staged fact and its record quoting the same table row.
//! DN-3 `class_dn_person_question_keeps_documents_that_name_them`: a question about nothing but a person (`what has <name> been asking
//! me about`) keeps the rows of the documents that name the person (their own messages, the replies in their threads, a DM whose title
//! names them) and drops a row of a document that never names them but shares a cue word (`asked`, `hook`, `pending`). Near misses: a
//! question with a topic, a question with no person, a person nobody knows. A fake read side; invented names, years 2029-2031.
#![allow(
    clippy::unwrap_used,
    clippy::panic,
    clippy::cast_possible_truncation,
    clippy::too_many_lines,
    clippy::needless_pass_by_value
)] // a test fails by panicking; generated rows
use super::people_fake::{Binding, Opts, People};
use super::*;

/// The shared fake read side (T-2, [`super::people_fake`]): surface binding of senders and owners.
type Fake = People;
const OPTS: Opts = Opts {
    aliases: false,
    namesakes: false,
    binding: Binding::Surface,
};

#[allow(clippy::too_many_arguments)]
fn row(id: &str, doc: &str, date: &str, text: &str, by: &str, owner: &str) -> Value {
    json!({"kind": "commitment", "id": id, "doc_id": doc, "doc_date": date, "date": date, "doc_title": format!("thread {doc}"),
           "text": text, "quote": text, "status": "open", "record_kind": "action", "stated_by": by, "owner_surface": owner, "flags": []})
}

fn staged(id: &str, doc: &str, doc_kind: &str, date: &str, text: &str) -> Value {
    json!({"kind": "staged", "id": id, "doc_id": doc, "doc_date": date, "date": date, "doc_title": format!("notes {doc}"),
           "doc_kind": doc_kind, "text": text, "quote": text, "subject": "", "object": "", "flags": ["unconfirmed"]})
}

fn ask(st: &dyn Api, q: &str, as_of: &str) -> Value {
    recall(
        st,
        json!({"question": q, "as_of": as_of, "debug": true})
            .as_object()
            .unwrap(),
    )
    .unwrap()
}

fn page_texts(p: &Value) -> Vec<String> {
    p["groups"]
        .as_array()
        .into_iter()
        .flatten()
        .flat_map(|g| g["rows"].as_array().cloned().unwrap_or_default())
        .map(|r| r["claim"].as_str().unwrap_or("").to_string())
        .collect()
}

const READER: &str = "Wren, Calla";

/// The people of the DN-3 variants: (sender header, how the question names them).
const PEOPLE: [(&str, &str); 6] = [
    ("Avery, Douglas", "Doug Avery"),
    ("Okafor, Teju", "Teju Okafor"),
    ("Pell, Quentin", "Quentin Pell"),
    ("Lind, Maren", "Maren Lind"),
    ("Holm, Ilse", "Ilse Holm"),
    ("Varga, Bertil", "Bertil Varga"),
];

/// The question frames of the DN-3 variants (every word a cue or the person's) and the cue word an unrelated row shares.
const FRAMES: [(&str, &str); 6] = [
    (
        "What has {} been asking me about?",
        "We asked the heron{v} team whether their accounts can go on the skip list.",
    ),
    (
        "What is {} on the hook for?",
        "The tarn{v} test hook adds a region early for the test accounts.",
    ),
    (
        "What is {} waiting on?",
        "The fjord{v} rollout is waiting on the capacity numbers.",
    ),
    (
        "What is pending with {}?",
        "Two pending gorse{v} findings stay open until the next scan.",
    ),
    (
        "What does {} need from me?",
        "The marrow{v} pipeline needs a new approval step.",
    ),
    (
        "What has {} promised?",
        "The sedge{v} vendor promised a fix in the next release.",
    ),
];

/// The document kinds an unrelated row comes from (none of them names the person).
const KINDS: [&str; 6] = ["dd", "ms", "tk", "sl", "em", "bu"];

struct Case {
    st: Fake,
    q: String,
    want: Vec<String>,
    not: Vec<String>,
}

/// DN-3 variant `v` with `filler` older unrelated rows that share the cue word: the person's own message and the reader's reply in
/// that thread, another writer's row in a DM whose title names the person, and an unrelated row of kind `KINDS[v]`.
fn case(v: usize, filler: usize) -> Case {
    let year = 2029 + (v % 3);
    let d = |m: u32, day: u32| format!("{year}-{m:02}-{day:02}");
    let (header, named) = PEOPLE[v];
    let (frame, unrelated) = FRAMES[v];
    let mut st = Fake {
        entities: Vec::new(),
        rows: Vec::new(),
        opts: OPTS,
    };
    let unrelated = unrelated.replace("{v}", &v.to_string());
    let cue_row = |i: usize, kind: &str, day: u32| {
        row(
            &format!("u{v}x{i}"),
            &format!("{kind}-{year}11{day:02}-0{i}"),
            &format!("{year}-11-{day:02}"),
            &unrelated.replace(&format!("{v} "), &format!("{v}x{i} ")),
            "Lark, Ottilie",
            "",
        )
    };
    for f in 0..filler {
        st.rows
            .push(cue_row(f + 1, KINDS[(v + f) % KINDS.len()], 1 + (f as u32 % 20)));
    }
    let mine = format!("Could the reader send the brine{v} sign-off before the review?");
    st.rows.push(row(
        &format!("m{v}"),
        &format!("em-brine{v}"),
        &d(11, 22),
        &mine,
        header,
        READER,
    ));
    let reply = format!("The reader will send the brine{v} sign-off tomorrow.");
    st.rows.push(row(
        &format!("r{v}"),
        &format!("em-brine{v}"),
        &d(11, 23),
        &reply,
        READER,
        "",
    ));
    let mut dm = row(
        &format!("t{v}"),
        &format!("sl-dm{v}"),
        &d(11, 24),
        &format!("Still on for the quill{v} sync?"),
        READER,
        "",
    );
    dm["doc_title"] = json!(format!("DM with {named}"));
    st.rows.push(dm);
    let not_row = row(
        &format!("n{v}"),
        &format!("{}-{year}1125-01", KINDS[v]),
        &d(11, 25),
        &unrelated,
        "Lark, Ottilie",
        "",
    );
    st.rows.push(not_row);
    Case {
        st,
        q: frame.replace("{}", named),
        want: vec![mine, reply],
        not: vec![unrelated],
    }
}

/// DN-3: six people (a sender header asked by a short or full name) x six question frames x six document kinds of the unrelated row,
/// with 0 and 25 older unrelated rows (corpus growth): the person's message and the reader's reply are on the first page, the rows of
/// documents that never name the person are on no page.
#[test]
fn class_dn_person_question_keeps_documents_that_name_them() {
    let mut bad = Vec::new();
    for v in 0..6 {
        for filler in [0usize, 25] {
            let c = case(v, filler);
            let year = 2029 + (v % 3);
            let p = ask(&c.st, &c.q, &format!("{year}-12-01"));
            let texts = page_texts(&p);
            for w in &c.want {
                if !texts.contains(w) {
                    bad.push(format!("v{v} g{filler} {:?}: missing {w:?}; page {texts:?}", c.q));
                }
            }
            if texts.iter().any(|t| t.starts_with(&c.not[0][..12])) {
                bad.push(format!(
                    "v{v} g{filler} {:?}: an unrelated row on the page {texts:?}",
                    c.q
                ));
            }
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

/// DN-3 near misses: a question with a topic (`about the <topic>`), a question that names no person, and a person nobody knows keep
/// the row that shares their words, wherever it comes from.
#[test]
fn class_dn_person_scope_near_misses() {
    let mut bad = Vec::new();
    for v in 0..6 {
        let c = case(v, 3);
        let year = 2029 + (v % 3);
        let as_of = format!("{year}-12-01");
        let (_, named) = PEOPLE[v];
        let topic = ["heron", "tarn", "fjord", "gorse", "marrow", "sedge"][v];
        for (q, why) in [
            (
                format!("What did {named} say about the {topic}{v} team?"),
                "a topic question",
            ),
            (format!("What is the {topic}{v} status?"), "no person"),
            (
                format!("What has Zorba Quill been asking about the {topic}{v}?"),
                "an unknown person",
            ),
        ] {
            let texts = page_texts(&ask(&c.st, &q, &as_of));
            if !texts.iter().any(|t| *t == c.not[0]) {
                bad.push(format!(
                    "v{v} {q:?} ({why}): the {topic} row is missing; page {texts:?}"
                ));
            }
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

/// DN-2: table rows of six shapes (checkmarks, a number column, a sentence cell, two columns, six columns, padded) staged from a
/// design document are on no page; the same rows staged from a ticket, a chat or meeting notes are, and so are the design document's
/// prose staged fact and its record quoting the table row. 0 and 25 unrelated rows (corpus growth).
#[test]
fn class_dn_design_table_row_is_no_page_row() {
    let shapes = [
        "| Quillfen{v} |  |  | ✓ |",
        "| **Quillfen{v}** | 102 | olind |",
        "| Quillfen{v} | In the heron account, created by hand | Yes |",
        "| Quillfen{v} | Streaming |",
        "| Quillfen{v} | a | b | c | d | e |",
        "  | Quillfen{v} | Gamma only |  ",
    ];
    let mut bad = Vec::new();
    for (v, shape) in shapes.iter().enumerate() {
        for filler in [0usize, 25] {
            let year = 2029 + (v % 3);
            let d = format!("{year}-10-1{}", v % 10);
            let cell = shape.replace("{v}", &v.to_string());
            let mut st = Fake {
                entities: Vec::new(),
                rows: Vec::new(),
                opts: OPTS,
            };
            for f in 0..filler {
                st.rows.push(row(
                    &format!("f{f}"),
                    &format!("ms-old{f}"),
                    &d,
                    &format!("The larch{f} ledger was reviewed."),
                    "Lark, Ottilie",
                    "",
                ));
            }
            st.rows.push(staged(
                "sd",
                &format!("dd-{year}1010-0{v}"),
                "DESIGN_DOC",
                &d,
                &cell,
            ));
            let prose = format!("Quillfen{v} writes its findings through the heron{v} queue.");
            st.rows.push(staged(
                "sp",
                &format!("dd-{year}1010-0{v}"),
                "DESIGN_DOC",
                &d,
                &prose,
            ));
            let mut rec = row(
                "rc",
                &format!("dd-{year}1010-0{v}"),
                &d,
                &format!("Quillfen{v} is listed in the parity table."),
                "",
                "",
            );
            rec["quote"] = json!(cell.trim());
            st.rows.push(rec);
            let other = ["RAW_TRANSCRIPT", "RAW_TRANSCRIPT", "STT_SUMMARY"][v % 3];
            let kept = format!("| Quillfen{v} | heron{v}-console | moved |");
            st.rows
                .push(staged("st", &format!("tk-{year}1011-0{v}"), other, &d, &kept));
            let p = ask(
                &st,
                &format!("What do we know about Quillfen{v}?"),
                &format!("{year}-12-01"),
            );
            let texts = page_texts(&p);
            if texts.iter().any(|t| t.trim() == cell.trim()) {
                bad.push(format!(
                    "v{v} g{filler}: the design table row {cell:?} is on the page {texts:?}"
                ));
            }
            for w in [prose.as_str(), kept.as_str()] {
                if !texts.iter().any(|t| t == w) {
                    bad.push(format!("v{v} g{filler}: missing {w:?}; page {texts:?}"));
                }
            }
            if !texts
                .iter()
                .any(|t| t.starts_with(&format!("Quillfen{v} is listed")))
            {
                bad.push(format!(
                    "v{v} g{filler}: the record of the table row is missing; page {texts:?}"
                ));
            }
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

/// DN-2 `table_fragment` table-driven: what reads as one table row, and the near misses.
#[test]
fn class_dn_table_fragment_shapes() {
    let yes = ["| a | b |", "  | x |  |  ", "| **A** | 1 | 2 |"];
    let no = [
        "a | b",
        "| only one bar",
        "Quillfen | moved to | gamma",
        "",
        "Use `a|b` here",
    ];
    for t in yes {
        assert!(
            table_fragment(&staged("s", "dd-x", "DESIGN_DOC", "2030-01-01", t)),
            "{t:?}"
        );
        assert!(
            !table_fragment(&staged("s", "tk-x", "RAW_TRANSCRIPT", "2030-01-01", t)),
            "ticket {t:?}"
        );
    }
    for t in no {
        assert!(
            !table_fragment(&staged("s", "dd-x", "DESIGN_DOC", "2030-01-01", t)),
            "{t:?}"
        );
    }
    let mut r = staged("s", "dd-x", "DESIGN_DOC", "2030-01-01", "| a | b |");
    r["kind"] = json!("commitment");
    assert!(!table_fragment(&r), "a record is no staged fact");
}
