//! Class-level regression tests of PR-1 and PR-2 (rust-port-common "CLASS-LEVEL REGRESSION TESTS"; blind audit #7, retrieval class 1:
//! person-scoped recall).
//!
//! PR-1: a person a question names is found by the sender headers of their messages (`stated_by`) when no entity resolves the name:
//! `Last, First` and `First Last`, a short first name (`Doug` for `Douglas`), a first name alone when only one sender has it, a login.
//! A first name two senders share names nobody (a namesake), and a namesake with another surname is another person.
//! PR-2: a question about nothing but the person (`what has <name> been asking me`, `what is <name> on the hook for`, `what's changed
//! for <name>`) brings, newest first and bounded, the person's own messages, their open records, other people's newest rows that name
//! them, and the replies others wrote after the person's message in the documents of their newest messages. A question with no
//! person, or with a topic, gets none of these lists. A fake read side; invented names, years 2029-2031.
#![allow(
    clippy::unwrap_used,
    clippy::panic,
    clippy::cast_possible_truncation,
    clippy::too_many_lines,
    clippy::needless_pass_by_value,
    clippy::many_single_char_names,
    clippy::needless_late_init
)] // a test fails by panicking; generated rows
use super::people_fake::{Binding, Opts, People, person};
use super::*;

/// The shared fake read side (T-2, [`super::people_fake`]): entity binding of senders and owners.
type Fake = People;
const OPTS: Opts = Opts {
    aliases: false,
    namesakes: false,
    binding: Binding::Entity,
};

fn row(id: &str, doc: &str, date: &str, text: &str, by: &str, owner: &str) -> Value {
    json!({"kind": "commitment", "id": id, "doc_id": doc, "doc_date": date, "date": date, "doc_title": format!("thread {doc}"),
           "text": text, "quote": text, "status": "open", "record_kind": "action", "stated_by": by, "owner_surface": owner, "flags": []})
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

fn lists_of(p: &Value) -> Vec<String> {
    p["debug"]["people"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|l| l["what"].as_str().unwrap_or("").to_string())
        .collect()
}

const READER: &str = "Wren, Calla";

/// One variant of PR-1/PR-2: the store, the question, the rows that must be on page 1, the rows that must not.
struct Case {
    st: Fake,
    q: String,
    want: Vec<String>,
    not: Vec<String>,
}

/// The six surfaces: (0) a mail sender known only by the header `Avery, Douglas`, asked as `Doug Avery`, with the reader's reply in
/// the same thread; (1) a chat author who is an entity, asked by login; (2) a ticket commenter known only by a login; (3) a person
/// named only in other people's rows (`what's outstanding with <name>`); (4) a first name alone that one sender has; (5) a namesake:
/// `Ilse Holm` asked while `Varga, Ilse` also writes, whose rows must not come.
fn case(v: usize, filler: usize) -> Case {
    let year = 2029 + (v % 3);
    let d = |m: u32, day: u32| format!("{year}-{m:02}-{day:02}");
    let mut st = Fake {
        entities: vec![person("tejuo", "Teju Okafor")],
        rows: Vec::new(),
        opts: OPTS,
    };
    // older rows that name the person crowd every search (corpus growth)
    let name_word = ["Avery", "tejuo", "brusk", "Maren", "Quentin", "Holm"][v];
    for f in 0..filler {
        st.rows.push(row(
            &format!("f{v}x{f}"),
            &format!("ms-old-{f}"),
            &d(2, 1 + (f as u32 % 27)),
            &format!("{name_word} reviewed the gorse{f} ledger before the outstanding planning."),
            "Lark, Ottilie",
            "",
        ));
    }
    let mut want = Vec::new();
    let mut not = Vec::new();
    let q;
    match v {
        0 => {
            for (i, t) in [
                format!("The reader must move the tarn{v} packages off the old runtime by {year}-01-15."),
                format!(
                    "The reader must answer on the tracking ticket by {year}-12-30 with the tarn{v} plan."
                ),
            ]
            .into_iter()
            .enumerate()
            {
                st.rows.push(row(
                    &format!("m{i}"),
                    "em-tarn",
                    &d(11, 20),
                    &t,
                    "Avery, Douglas",
                    READER,
                ));
                want.push(t);
            }
            let reply = format!("The reader replied that the tarn{v} plan will be done tonight.");
            st.rows.push(row("m9", "em-tarn", &d(11, 20), &reply, READER, ""));
            want.push(reply);
            q = "What has Doug Avery been asking me about?".to_string();
        }
        1 => {
            for (k, w) in [
                "Rolled the quill shadow traffic to half after three clean days.",
                "Shared the larch dashboard with the oncall.",
                "Sent the moss rollout notes for the weekly sync.",
            ]
            .iter()
            .enumerate()
            {
                let k = k as u32;
                let t = (*w).to_string();
                st.rows.push(row(
                    &format!("t{k}"),
                    &format!("sl-q{k}"),
                    &d(11, 10 + k),
                    &t,
                    "Okafor, Teju",
                    "",
                ));
                want.push(t);
            }
            q = "What has tejuo sent me?".to_string();
        }
        2 => {
            let t = format!("Will post the marrow{v} change date on the case tomorrow.");
            st.rows.push(row("b1", "tk-marrow", &d(11, 15), &t, "brusk", ""));
            want.push(t);
            let r = format!(
                "Please disregard the earlier note about the marrow{v} change: it does not apply here."
            );
            st.rows
                .push(row("b2", "tk-marrow", &d(11, 18), &r, "Lark, Ottilie", ""));
            want.push(r);
            q = "What is brusk on the hook for right now?".to_string();
        }
        3 => {
            for (k, w) in [
                "Promotions of the fjord pipeline are held by the four Maren Lind disables.",
                "Maren Lind still owes the heron capacity numbers to finance.",
            ]
            .iter()
            .enumerate()
            {
                let k = k as u32;
                let t = (*w).to_string();
                st.rows.push(row(
                    &format!("l{k}"),
                    &format!("sl-fj{k}"),
                    &d(11, 20 + k),
                    &t,
                    "Lark, Ottilie",
                    "",
                ));
                want.push(t);
            }
            let o = format!("Remediate the two sedge{v} findings by {year}-12-31.");
            st.rows
                .push(row("l9", "tk-sedge", &d(11, 19), &o, "rules", "Lind, Maren"));
            st.rows.push(row(
                "l8",
                "sl-sedge",
                &d(11, 9),
                &format!("Started on the sedge{v} findings."),
                "Lind, Maren",
                "",
            ));
            want.push(o);
            q = "What's outstanding with Maren Lind?".to_string();
        }
        4 => {
            let t = format!("Could the reader confirm the heath{v} export columns today?");
            st.rows
                .push(row("p1", "sl-heath", &d(11, 21), &t, "Pell, Quentin", READER));
            want.push(t);
            q = "What has Quentin asked me?".to_string();
        }
        _ => {
            let t = format!("Sent the brine{v} review doc for the reader's sign-off.");
            st.rows
                .push(row("h1", "em-brine", &d(11, 22), &t, "Holm, Ilse", READER));
            want.push(t);
            let other = format!("Asked the reader to rotate the cairn{v} keys.");
            st.rows
                .push(row("h2", "em-cairn", &d(11, 23), &other, "Varga, Ilse", READER));
            not.push(other);
            q = "What has Ilse Holm been asking me about?".to_string();
        }
    }
    Case { st, q, want, not }
}

/// PR-1/PR-2 `class_person_scoped_recall_brings_what_they_sent_and_what_is_said_about_them`: six surfaces of a person-scoped question
/// (mail sender by header with a short first name, chat author entity by login, ticket commenter login, a person named only by others,
/// a unique first name, a namesake), each with 0 and 25 older rows that name the person: every wanted row is on the first page, no row
/// of the namesake is.
#[test]
fn class_person_scoped_recall_brings_what_they_sent_and_what_is_said_about_them() {
    let mut bad = Vec::new();
    for v in 0..6 {
        for filler in [0usize, 25] {
            let c = case(v, filler);
            let year = 2029 + (v % 3);
            let p = ask(&c.st, &c.q, &format!("{year}-12-01"));
            let texts = page_texts(&p);
            for w in &c.want {
                if !texts.contains(w) {
                    bad.push(format!(
                        "v{v} g{filler} {:?}: missing {w:?}; page {texts:?}; lists {:?}",
                        c.q,
                        lists_of(&p)
                    ));
                }
            }
            for n in &c.not {
                if texts.contains(n) {
                    bad.push(format!(
                        "v{v} g{filler} {:?}: a namesake's row {n:?} on the page",
                        c.q
                    ));
                }
            }
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

/// PR-1/PR-2 near misses: a first name two senders share names nobody (no person list); a question about a topic that names no person
/// gets no person list; a topic question about a person gets none of PR-2's lists; a person known by no header and no entity brings
/// nothing.
#[test]
fn class_person_scoped_recall_negatives() {
    let mut bad = Vec::new();
    for v in 0..6 {
        let c = case(5, 4 + v);
        let year = 2029 + (v % 3);
        let as_of = format!("{year}-12-01");
        for (q, why) in [
            (
                "What has Ilse been asking me about?".to_string(),
                "a first name two senders share",
            ),
            (
                format!("What is outstanding on the gorse{v} ledger?"),
                "no person",
            ),
            (
                format!("What did Ilse Holm say about the gorse{v} ledger?"),
                "a topic question",
            ),
            (
                "What has Zorba Quill been asking me about?".to_string(),
                "an unknown person",
            ),
        ] {
            let p = ask(&c.st, &q, &as_of);
            let l = lists_of(&p);
            let new_lists = l
                .iter()
                .any(|w| matches!(w.as_str(), "owned" | "mentioned" | "replies"));
            let any = !l.is_empty();
            let wrong = match why {
                "a topic question" => new_lists,
                _ => any,
            };
            if wrong {
                bad.push(format!("v{v} {q:?} ({why}): lists {l:?}"));
            }
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

/// PR-1 `class_sender_name_matches`: the name a question writes against sender surfaces, table-driven.
#[test]
fn class_sender_name_matches() {
    let yes = [
        ("Doug Avery", "Avery, Douglas"),
        ("Douglas Avery", "Avery, Douglas <davery@example.com>"),
        ("Matt Lorne", "Matthew Lorne"),
        ("Quentin", "Pell, Quentin"),
        ("Pell", "Pell, Quentin"),
        ("brusk", "brusk"),
        ("Ilse Holm", "Holm, Ilse"),
    ];
    let no = [
        ("Doug Avery", "Avery, Dana"),
        ("Ilse Holm", "Varga, Ilse"),
        ("Do", "Avery, Douglas"),
        ("brus", "brusk"),
        ("Avery", "ci-build-bot-2030"),
        ("rules", "lintel_rules"),
        ("Douglass Avery", "Avery, Doug"),
    ];
    for (n, s) in yes {
        assert!(person::name_matches(n, s), "{n:?} should name {s:?}");
    }
    for (n, s) in no {
        assert!(!person::name_matches(n, s), "{n:?} should not name {s:?}");
    }
}
