//! Class-level regression tests of name-match NM-1 (rust-port-common "CLASS-LEVEL REGRESSION TESTS"; dd-noise CHANGED-ROWS: a
//! question about one person kept the rows about a namesake because a row that wrote only the shared first name named every holder).
//!
//! `class_nm_shared_first_name_needs_the_documents_context`: a question about nothing but a person named by their full name keeps a
//! document that writes only their first name when the document names them by a strong form (a 1:1 whose title holds their login, a
//! row with their full name or surname), drops a document that writes the first name alone when another registry person has it (by
//! name or alias), and drops every document that names the other person (a registry person or a sender known only by the header). A
//! namesake known only by a sender header does not make the first name ambiguous elsewhere.
//! `class_nm_first_name_near_misses`: a first name nobody else has still counts; a nickname question (`what has Teju been asking`, the
//! first name alone) keeps today's behaviour; a first name that is also a common word (`will`, `Mark ... mark`) counts only as a name;
//! a surname written alone names the person. Six variants each, invented names, years 2029-2031, 0 and 25 unrelated rows.
#![allow(
    clippy::unwrap_used,
    clippy::panic,
    clippy::cast_possible_truncation,
    clippy::too_many_lines,
    clippy::needless_pass_by_value
)] // a test fails by panicking; generated rows
use super::people_fake::{Binding, Opts, People};
use super::*;

/// The shared fake read side (T-2, [`super::people_fake`]): key binding of senders and owners, aliases and the real namesake rule.
type Fake = People;
const OPTS: Opts = Opts {
    aliases: true,
    namesakes: true,
    binding: Binding::Key,
};

fn row(id: &str, doc: &str, date: &str, text: &str, by: &str) -> Value {
    json!({"kind": "commitment", "id": id, "doc_id": doc, "doc_date": date, "date": date, "doc_title": format!("thread {doc}"),
           "text": text, "quote": text, "status": "open", "record_kind": "action", "stated_by": by, "owner_surface": "", "flags": []})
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

/// (first, last, login of the asked person; the namesake's last name and login; how the namesake is known: entity with the first name
/// as an alias, entity by name only, or a sender header only; whether the asked person is an entity)
struct Who {
    first: &'static str,
    last: &'static str,
    login: &'static str,
    other_last: &'static str,
    other_login: &'static str,
    other_kind: u8,
    asked_entity: bool,
}

const WHO: [Who; 6] = [
    Who {
        first: "Brannoc",
        last: "Tull",
        login: "btull",
        other_last: "Marr",
        other_login: "bmarr",
        other_kind: 0,
        asked_entity: false,
    },
    Who {
        first: "Ysolde",
        last: "Quarry",
        login: "yquarry",
        other_last: "Penhale",
        other_login: "ypenhal",
        other_kind: 1,
        asked_entity: false,
    },
    Who {
        first: "Tamsin",
        last: "Rook",
        login: "trook",
        other_last: "Vell",
        other_login: "tvell",
        other_kind: 2,
        asked_entity: false,
    },
    Who {
        first: "Oswin",
        last: "Carrow",
        login: "ocarrow",
        other_last: "Dree",
        other_login: "odree",
        other_kind: 0,
        asked_entity: true,
    },
    Who {
        first: "Perrin",
        last: "Hask",
        login: "phask",
        other_last: "Lune",
        other_login: "plune",
        other_kind: 2,
        asked_entity: true,
    },
    Who {
        first: "Elowen",
        last: "Brack",
        login: "ebrack",
        other_last: "Sorrel",
        other_login: "esorrel",
        other_kind: 1,
        asked_entity: false,
    },
];

/// The question frames (every word a cue or the person's).
const FRAMES: [&str; 6] = [
    "What has {} been asking me about?",
    "What is {} on the hook for?",
    "What is {} waiting on?",
    "What does {} need from me?",
    "What has {} promised?",
    "What does {} owe me?",
];

struct Case {
    st: Fake,
    q: String,
    want: Vec<String>,
    not: Vec<String>,
}

/// Variant `v`: the asked person's own message, a 1:1 (title with their login) that writes only their first name, a row with their
/// surname alone; the namesake's row with the full name, a stand-up that writes the first name alone, and a message the namesake sent.
/// `namesake`: whether the other person exists (else the first name is the asked person's alone). `filler` unrelated rows.
fn case(v: usize, namesake: bool, filler: usize) -> Case {
    let w = &WHO[v];
    let year = 2029 + (v % 3);
    let d = |m: u32, day: u32| format!("{year}-{m:02}-{day:02}");
    let full = format!("{} {}", w.first, w.last);
    let header = format!("{}, {}", w.last, w.first);
    let other_full = format!("{} {}", w.first, w.other_last);
    let mut st = Fake {
        entities: Vec::new(),
        rows: Vec::new(),
        opts: OPTS,
    };
    if w.asked_entity {
        st.entities
            .push((w.login.to_string(), full.clone(), vec![full.clone()]));
    }
    if namesake {
        match w.other_kind {
            0 => st.entities.push((
                w.other_login.to_string(),
                other_full.clone(),
                vec![other_full.clone(), w.first.to_string()],
            )),
            1 => st.entities.push((
                w.other_login.to_string(),
                other_full.clone(),
                vec![other_full.clone()],
            )),
            _ => {}
        }
    }
    for f in 0..filler {
        st.rows.push(row(
            &format!("f{f}"),
            &format!("ms-old{v}{f}"),
            &format!("{year}-03-{:02}", 1 + f % 20),
            &format!("The larch{f} ledger was reviewed."),
            "Lark, Ottilie",
        ));
    }
    let mine = format!("Could the reader send the brine{v} sign-off before the review?");
    st.rows.push(row(
        &format!("m{v}"),
        &format!("em-brine{v}"),
        &d(11, 20),
        &mine,
        &header,
    ));
    let mut one = row(
        &format!("o{v}"),
        &format!("ms-{year}1118-0{v}"),
        &d(11, 18),
        &format!(
            "{} will send the quill{v} planning sheet after the break.",
            w.first
        ),
        "",
    );
    one["doc_title"] = if w.asked_entity {
        json!(format!("Meeting summary: 1:1 {}/cwren", w.login))
    } else {
        json!(format!("Meeting summary: 1:1 {full} / Calla Wren"))
    };
    st.rows.push(one);
    let surname = format!("{} still owes the heron{v} capacity numbers.", w.last);
    st.rows.push(row(
        &format!("s{v}"),
        &format!("sl-heron{v}"),
        &d(11, 17),
        &surname,
        READER,
    ));
    let not_full = format!("{other_full} will own closing out the tarn{v} change.");
    let not_standup = format!("{} noted progress on the fjord{v} backend work.", w.first);
    let not_sent = format!("Thanks for the gorse{v} help, I owe you one.");
    if namesake {
        st.rows.push(row(
            &format!("a{v}"),
            &format!("sl-tarn{v}"),
            &d(11, 16),
            &not_full,
            READER,
        ));
        if w.other_kind == 2 {
            st.rows.push(row(
                &format!("c{v}"),
                &format!("sl-gorse{v}"),
                &d(11, 15),
                &not_sent,
                &format!("{}, {}", w.other_last, w.first),
            ));
        }
    }
    st.rows.push(row(
        &format!("b{v}"),
        &format!("ms-{year}1114-0{v}"),
        &d(11, 14),
        &not_standup,
        "",
    ));
    let mut not = vec![not_full];
    let mut want = vec![
        mine,
        format!(
            "{} will send the quill{v} planning sheet after the break.",
            w.first
        ),
        surname,
    ];
    // a namesake in the registry makes the stand-up's bare first name ambiguous; a namesake known only by a sender header does not
    // (the registry decides who is known), but the documents that name that sender stay out
    if namesake && w.other_kind < 2 {
        not.push(not_standup);
    } else {
        want.push(not_standup);
    }
    if namesake && w.other_kind == 2 {
        not.push(not_sent);
    }
    Case {
        st,
        q: FRAMES[v].replace("{}", &full),
        want,
        not,
    }
}

fn check(c: &Case, as_of: &str, tag: &str, bad: &mut Vec<String>) {
    let texts = page_texts(&ask(&c.st, &c.q, as_of));
    for w in &c.want {
        if !texts.contains(w) {
            bad.push(format!("{tag} {:?}: missing {w:?}; page {texts:?}", c.q));
        }
    }
    for n in &c.not {
        if texts.contains(n) {
            bad.push(format!(
                "{tag} {:?}: the namesake's row {n:?} is on the page",
                c.q
            ));
        }
    }
}

/// NM-1: six people (asked as a sender header or an entity, the namesake an entity holding the first name as an alias, an entity by
/// name, or a sender header) x six frames x 0 / 25 unrelated rows: the person's own message, their 1:1 that writes only the first name
/// and a row with their surname alone are on the page; the namesake's full-name row and the namesake's own message are not, and a
/// stand-up that writes only the shared first name is not when the namesake is a registry person (it is when they are a sender only).
#[test]
fn class_nm_shared_first_name_needs_the_documents_context() {
    let mut bad = Vec::new();
    for v in 0..6 {
        for filler in [0usize, 25] {
            let c = case(v, true, filler);
            check(
                &c,
                &format!("{}-12-01", 2029 + v % 3),
                &format!("v{v} g{filler}"),
                &mut bad,
            );
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

/// NM-1 near misses: (a) a first name nobody else has still counts in a document that writes it alone; (b) a question that names the
/// person by the first name alone (a nickname, `What has Brannoc been asking me about?`) keeps every capitalised use, as before; (c) a
/// first name that is also a common word counts only written as a name; (d) a surname alone names the person even with a namesake.
#[test]
fn class_nm_first_name_near_misses() {
    let mut bad = Vec::new();
    for v in 0..6 {
        let as_of = format!("{}-12-01", 2029 + v % 3);
        for filler in [0usize, 25] {
            // (a) unique first name: the stand-up row counts
            let c = case(v, false, filler);
            check(&c, &as_of, &format!("unique v{v} g{filler}"), &mut bad);
        }
        // (b) a bare first-name question about an entity holding the first name: today's behaviour, the stand-up row is on the page
        let w = &WHO[v];
        let mut c = case(v, true, 0);
        c.st.entities.retain(|(id, _, _)| id != w.login);
        c.st.entities.push((
            w.login.to_string(),
            format!("{} {}", w.first, w.last),
            vec![w.first.to_string()],
        ));
        c.st.entities.retain(|(id, _, _)| id != w.other_login);
        let q = FRAMES[v].replace("{}", w.first);
        let texts = page_texts(&ask(&c.st, &q, &as_of));
        let standup = format!("{} noted progress on the fjord{v} backend work.", w.first);
        if !texts.contains(&standup) {
            bad.push(format!(
                "bare v{v} {q:?}: the stand-up row is missing; page {texts:?}"
            ));
        }
        // (d) the surname row with a namesake present (part of `want` of every shared case)
        let c = case(v, true, 3);
        let texts = page_texts(&ask(&c.st, &c.q, &as_of));
        if !texts.iter().any(|t| t.starts_with(w.last)) {
            bad.push(format!("surname v{v}: missing; page {texts:?}"));
        }
    }
    // (c) common-word first names: `Will` (a stop word) and `Mark` (written in lower case in the same row)
    for (v, (first, last, use_, plain)) in [
        (
            "Will",
            "Harlow",
            "Thanks Will, the brine sign-off is waiting on you.",
            "We will send the waiting brine numbers by Friday.",
        ),
        (
            "Mark",
            "Pellow",
            "Thanks Mark, the brine sign-off is waiting.",
            "Mark the waiting brine item done and mark the copy too.",
        ),
        (
            "Will",
            "Ostrey",
            "Ask Will about the waiting brine sign-off.",
            "Will the waiting brine numbers land by Friday?",
        ),
        (
            "Mark",
            "Tregar",
            "Ping Mark about the waiting brine sign-off.",
            "Mark the waiting brine row as done, then mark the next.",
        ),
        (
            "Will",
            "Fenwick",
            "Per Will the brine sign-off is waiting.",
            "Will we need the waiting brine sign-off again?",
        ),
        (
            "Mark",
            "Coyle",
            "Talked to Mark about the waiting brine sign-off.",
            "Mark this waiting brine thread resolved and mark it read.",
        ),
    ]
    .iter()
    .enumerate()
    {
        let year = 2029 + v % 3;
        let st = Fake {
            entities: Vec::new(),
            rows: vec![
                row(
                    "m",
                    &format!("em-x{v}"),
                    &format!("{year}-11-20"),
                    "Could the reader send the plan?",
                    &format!("{last}, {first}"),
                ),
                row("u", &format!("sl-u{v}"), &format!("{year}-11-19"), use_, READER),
                row(
                    "p",
                    &format!("sl-p{v}"),
                    &format!("{year}-11-18"),
                    plain,
                    "Lark, Ottilie",
                ),
            ],
            opts: OPTS,
        };
        let q = format!("What is {first} {last} waiting on?");
        let texts = page_texts(&ask(&st, &q, &format!("{year}-12-01")));
        if !texts.iter().any(|t| t == use_) {
            bad.push(format!(
                "common v{v} {q:?}: the name use {use_:?} is missing; page {texts:?}"
            ));
        }
        if texts.iter().any(|t| t == plain) {
            bad.push(format!(
                "common v{v} {q:?}: the common word row {plain:?} is on the page"
            ));
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

/// NM-1's helpers, unit-tested by table: `written_as_name`, `names::key` and `names::short_form`. Not a class test (debt-pass4
/// T-1, debt7 D8F-3): it has no `class_` name, so it does not count in the class inventory.
#[test]
fn nm_name_helper_tables() {
    for (text, word, want) in [
        ("Jory will send it", "jory", true),
        ("Thanks Will for it", "will", true),
        ("Will we send it?", "will", false),
        ("we will send it", "will", false),
        ("Mark the row done and mark the copy", "mark", false),
        ("Thanks Mark, mark the copy", "mark", true),
        ("@Jory said so", "jory", true),
        ("Joryx said so", "jory", false),
        ("Done. Will sent it", "will", false),
        ("(Mark) sent it", "mark", true),
    ] {
        assert_eq!(namesake::written_as_name(text, word), want, "{text:?} {word}");
    }
    for (a, b) in [
        ("Tull, Brannoc", "brannoc tull"),
        ("Brannoc Tull", "brannoc tull"),
        ("Brannoc Q Tull", "brannoc tull"),
        ("btull", "btull"),
    ] {
        assert_eq!(crate::names::key(a), b);
    }
    assert!(
        crate::names::short_form("dug", "dugald")
            && !crate::names::short_form("du", "dugald")
            && !crate::names::short_form("dugal", "dug")
    );
}
