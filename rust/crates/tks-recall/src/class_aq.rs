//! Class-level regression tests of AQ-1 (rust-port-common "CLASS-LEVEL REGRESSION TESTS"; blind audit #10 W10K-27 / W10N-20): a
//! question that writes an acronym is answered by rows that write its expansion and not the acronym. With one well supported
//! expansion (term definitions of two documents or more, or a registry name), the acronym's term is held by the expansion's words
//! and the rows that write the expansion (not the acronym) are searched; without one (no expansion, one document only, two
//! expansions about as well supported, a common word written in capitals, a question written in capitals) the page is as before.
//! A fake read side: the store's word search over commitment rows (chat, mail and design documents), `recall.acronyms` answered from
//! the case's term definitions and registry names. Invented acronyms and names, years 2029-2031.
#![allow(
    clippy::unwrap_used,
    clippy::panic,
    clippy::too_many_lines,
    clippy::format_push_string
)] // a test fails by panicking
use super::acronym::{expand_terms, in_question, pick};
use super::class_xc::Store;
use super::*;

/// (acronym, its expansion, the question's other words, the word the answer row shares with the question)
const CASES: [(&str, &str, &str, &str); 6] = [
    ("QVX", "Quorum Vault Exchange", "ingest path", "ingest"),
    (
        "BRAMS",
        "Basalt Relay Archive Metering Service",
        "retention window",
        "retention",
    ),
    ("TLK", "Tidal Ledger Keeper", "replay backlog", "replay"),
    ("OSW", "Orchid Shard Warden", "failover drill", "failover"),
    ("PMR", "Pellucid Metric Router", "sampling budget", "sampling"),
    ("ZEF", "Zircon Export Funnel", "partner feed", "partner"),
];

/// Where the expansion is known: the term definitions of two documents, or a registry name.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Known {
    Terms,
    Alias,
    /// near miss: no expansion anywhere
    None,
    /// near miss: one document only
    OneDoc,
    /// near miss: two expansions, each in two documents
    Ambiguous,
}

/// The crowd: rows of chat documents that write the acronym and the question's words (more than two pages of them).
const CROWD: usize = 84;

/// An invented word per number (distinct rows: near-identical rows are one row on a page).
fn word(n: usize) -> String {
    const S: [&str; 8] = ["ka", "ro", "mi", "tu", "se", "la", "po", "ne"];
    format!("{}{}{}", S[n % 8], S[(n / 8) % 8], S[(n * 3 + 1) % 8])
}

struct Fake {
    st: Store,
    te: Vec<(String, String, String)>,
    names: Vec<(String, String)>,
}

impl Api for Fake {
    fn call(&self, op: &str, req: &Value) -> Result<Value, TksError> {
        if op == acronym::ACRONYMS_OP {
            let asked: Vec<&str> = req["acronyms"]
                .as_array()
                .unwrap()
                .iter()
                .filter_map(Value::as_str)
                .collect();
            let rows: Vec<Value> = self
                .te
                .iter()
                .filter(|(a, _, _)| asked.contains(&a.as_str()))
                .map(|(a, e, d)| json!({"acronym": a, "expansion": e, "doc": d}))
                .collect();
            let names: Vec<Value> = self
                .names
                .iter()
                .filter(|(a, _)| asked.contains(&a.as_str()))
                .map(|(a, n)| json!({"acronym": a, "name": n, "entity": format!("ent-{a}")}))
                .collect();
            return Ok(json!({"rows": rows, "names": names}));
        }
        self.st.call(op, req)
    }
}

fn row(st: &mut Store, doc: &str, date: &str, title: &str, text: &str) {
    let i = st.rows.len();
    st.rows.push(json!({"kind": "commitment", "id": format!("{doc}#{i}"), "doc_id": doc, "doc_date": date, "doc_title": title,
                        "text": text, "quote": "", "status": "open", "record_kind": "action", "flags": []}));
}

/// The answer row of case `v` (it writes the expansion, never the acronym), in a chat, mail or design document (`kind` 0, 1, 2);
/// a crowd of [`CROWD`] rows of chat documents that write the acronym and the question's words; `filler` unrelated documents.
fn fake(v: usize, kind: usize, known: Known, filler: usize) -> (Fake, String, String) {
    let (acr, exp, other, shared) = CASES[v];
    let year = 2029 + (v % 3);
    let day = |d: u32| format!("{year}-04-{d:02}");
    let mut st = Store::default();
    for g in 0..filler {
        row(
            &mut st,
            &format!("dd-{year}04{g:02}-77"),
            &day(2),
            &format!("unrelated plan {g}"),
            &format!("The kestrel {g} rollout waits on the quarterly gravel audit."),
        );
    }
    for c in 0..CROWD {
        let d = c / 6;
        row(
            &mut st,
            &format!("sl-{year}04{:02}-{v}{d}", 12 + d),
            &day(12 + u32::try_from(d).unwrap()),
            &format!("chat about {acr} {d}"),
            &format!(
                "{acr} {other} note {c}: the {acr} team owns the {other} item {c} for the next {} sprint.",
                word(c)
            ),
        );
    }
    let (doc, title) = [
        (format!("sl-{year}0411-{v}9"), "#platform-intake"),
        (format!("em-{year}0411-{v}9"), "Re: how feeds arrive"),
        (format!("dd-{year}0411-{v}9"), "Intake design"),
    ][kind]
        .clone();
    let want =
        format!("The {exp} writes each {shared} batch to the staging bucket before the nightly merge.");
    row(&mut st, &doc, &day(11), title, &want);
    let (mut te, mut names) = (Vec::new(), Vec::new());
    let def = |d: &str, e: &str| (acr.to_string(), e.to_string(), d.to_string());
    match known {
        Known::Terms => {
            te.push(def(&format!("dd-{year}0301-{v}1"), exp));
            te.push(def(&format!("sl-{year}0302-{v}2"), exp));
        }
        Known::Alias => names.push((acr.to_string(), exp.to_string())),
        Known::None => {}
        Known::OneDoc => te.push(def(&format!("dd-{year}0301-{v}1"), exp)),
        Known::Ambiguous => {
            let first = &acr[..1];
            let alt = format!("{first}ranite Cobalt Unit");
            for d in ["a", "b"] {
                te.push(def(&format!("dd-{year}0301-{v}{d}"), exp));
                te.push(def(&format!("em-{year}0302-{v}{d}"), &alt));
            }
        }
    }
    let q = format!("How does {acr} data get into the {other}, and who owns the {acr} {shared} step?");
    (Fake { st, te, names }, q, want)
}

fn on_pages(api: &dyn Api, q: &str, want: &str, as_of: &str) -> bool {
    let mut req = json!({"question": q, "as_of": as_of});
    for _ in 0..2 {
        let p = recall(api, req.as_object().unwrap()).unwrap();
        let claims: Vec<String> = p["groups"]
            .as_array()
            .into_iter()
            .flatten()
            .flat_map(|g| g["rows"].as_array().cloned().unwrap_or_default())
            .map(|r| r["claim"].as_str().unwrap_or("").to_string())
            .collect();
        if claims.iter().any(|c| c.contains(&want[..40])) {
            return true;
        }
        let Some(c) = p["page"]["next_cursor"].as_str() else {
            return false;
        };
        req["cursor"] = json!(c);
    }
    false
}

/// `class_an_acronym_question_finds_rows_that_write_its_expansion`: 6 invented acronyms x the expansion's source (term definitions of
/// two documents, a registry name) x the answer row's document (chat, mail, design) x 0 / 5 / 30 unrelated documents: the row that
/// writes the expansion and not the acronym is on the first two pages. Near misses (the same corpora): no expansion, an expansion of
/// one document only, two expansions each of two documents: the acronym is left as written and the row is not brought.
#[test]
fn class_an_acronym_question_finds_rows_that_write_its_expansion() {
    let mut bad = Vec::new();
    for (v, case) in CASES.iter().enumerate() {
        let as_of = format!("{}-04-25", 2029 + (v % 3));
        for kind in 0..3 {
            for filler in [0usize, 5, 30] {
                for known in [
                    Known::Terms,
                    Known::Alias,
                    Known::None,
                    Known::OneDoc,
                    Known::Ambiguous,
                ] {
                    let (f, q, want) = fake(v, kind, known, filler);
                    let got = on_pages(&f, &q, &want, &as_of);
                    let expect = matches!(known, Known::Terms | Known::Alias);
                    if got != expect {
                        bad.push(format!(
                            "{} kind {kind} filler {filler} {known:?}: on pages {got}, want {expect}",
                            case.0
                        ));
                    }
                }
            }
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

/// `class_an_acronym_takes_its_one_supported_expansion` (the rule, [`pick`]): support is distinct documents (a registry name counts
/// two), forms that differ only by a plural are one expansion, the most written form is taken. Near misses: one document, two
/// expansions about as well supported, an expansion of one word, one that does not start with the acronym's letter, one that holds
/// the acronym.
#[test]
fn class_an_acronym_takes_its_one_supported_expansion() {
    type Case = (
        &'static str,
        Vec<(String, String)>,
        Vec<String>,
        Option<Vec<String>>,
    );
    let te = |v: &[(&str, &str)]| {
        v.iter()
            .map(|(e, d)| ((*e).to_string(), (*d).to_string()))
            .collect::<Vec<_>>()
    };
    let names = |v: &[&str]| v.iter().map(|n| (*n).to_string()).collect::<Vec<_>>();
    let w = |s: &str| Some(s.split(' ').map(str::to_string).collect::<Vec<_>>());
    let cases: Vec<Case> = vec![
        (
            "QVX",
            te(&[("Quorum Vault Exchange", "d1"), ("Quorum Vault Exchange", "d2")]),
            vec![],
            w("quorum vault exchange"),
        ),
        (
            "BRAMS",
            te(&[]),
            names(&["Basalt Relay Archive Metering Service"]),
            w("basalt relay archive metering service"),
        ),
        (
            "TLK",
            te(&[
                ("Tidal Ledger Keeper", "d1"),
                ("Tidal Ledgers Keeper", "d2"),
                ("Tidal Ledgers Keeper", "d3"),
            ]),
            vec![],
            w("tidal ledgers keeper"),
        ),
        (
            "OSW",
            te(&[
                ("Orchid Shard Warden", "d1"),
                ("Orchid Shard Warden", "d2"),
                ("Orchid Shard Warden", "d3"),
                ("Opal Side Wall", "d4"),
            ]),
            vec![],
            w("orchid shard warden"),
        ),
        (
            "PMR",
            te(&[("Pellucid Metric Router", "d1"), ("Pellucid Metric Router", "d1")]),
            vec![],
            None,
        ),
        (
            "ZEF",
            te(&[
                ("Zircon Export Funnel", "d1"),
                ("Zircon Export Funnel", "d2"),
                ("Zinc Edge Filter", "d3"),
                ("Zinc Edge Filter", "d4"),
            ]),
            vec![],
            None,
        ),
        ("KRT", te(&[("Kortex", "d1"), ("Kortex", "d2")]), vec![], None),
        (
            "MXD",
            te(&[("Rapid Mixed Dispatch", "d1"), ("Rapid Mixed Dispatch", "d2")]),
            vec![],
            None,
        ),
        (
            "NLV",
            te(&[("NLV Ledger View", "d1"), ("NLV Ledger View", "d2")]),
            vec![],
            None,
        ),
        ("GVT", te(&[]), names(&["Garnet"]), None),
    ];
    let mut bad = Vec::new();
    for (a, t, n, want) in cases {
        let got = pick(a, &t, &n);
        if got != want {
            bad.push(format!("{a}: {got:?}, want {want:?}"));
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

/// `class_an_acronym_is_written_in_capitals_in_a_normal_question` ([`in_question`]): 2 to 6 capital letters as written, first
/// occurrence first; near misses: a stop word written in capitals, a word of seven capitals or one letter, a mixed-case name, a
/// question written in capitals, a lower-case acronym.
#[test]
fn class_an_acronym_is_written_in_capitals_in_a_normal_question() {
    let cases: [(&str, &[&str]); 8] = [
        ("How does QVX data reach the BRAMS archive?", &["QVX", "BRAMS"]),
        ("who owns TLK's replay step, and is TLK late?", &["TLK"]),
        ("Is the OSW drill on for 2030-05-02 (PMR too)?", &["OSW", "PMR"]),
        ("What did WHO say about the ALL hands slot for ZEF?", &["ZEF"]),
        ("Is KORTEXA or Q ready for the Zircon launch?", &[]),
        ("Did Qvx ship the Basalt relay?", &[]),
        ("WHAT IS THE STATUS OF QVX TODAY", &[]),
        ("when does qvx move to the new brams cluster?", &[]),
    ];
    let mut bad = Vec::new();
    for (q, want) in cases {
        let got = in_question(q);
        if got != want {
            bad.push(format!("{q:?}: {got:?}, want {want:?}"));
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

/// `class_an_acronym_term_is_held_by_its_expansion` ([`expand_terms`] and [`holds`]): the acronym's term is held by a text that
/// writes the acronym or every word of the expansion; not by a text with part of the expansion, and no term is added. A question that
/// already writes the expansion's words, or names an acronym without one, keeps its terms.
#[test]
fn class_an_acronym_term_is_held_by_its_expansion() {
    let mut bad = Vec::new();
    for (v, (acr, exp, other, shared)) in CASES.iter().enumerate() {
        let (f, q, _) = fake(v, v % 3, Known::Terms, 0);
        let mut run = Run {
            api: &f,
            base: Map::new(),
            calls: Vec::new(),
        };
        let terms = terms_of(&q);
        let (got, taken) = expand_terms(&mut run, &q, terms.clone());
        if got.len() != terms.len() || taken.len() != 1 {
            bad.push(format!("{acr}: terms {got:?} taken {taken:?}"));
            continue;
        }
        let t = got
            .iter()
            .find(|(w, _)| *w == acr.to_lowercase())
            .unwrap()
            .1
            .clone();
        let st = |x: &str| toks(x).iter().map(|w| stem(w)).collect::<HashSet<_>>();
        let words: Vec<&str> = exp.split(' ').collect();
        for (text, want) in [
            (format!("the {exp} batch"), true),
            (format!("the {acr} batch"), true),
            (format!("the {} batch", words[..words.len() - 1].join(" ")), false),
            (format!("the {other} {shared} batch"), false),
        ] {
            if holds(&st(&text), &t) != want {
                bad.push(format!("{acr}: {text:?} held {}", !want));
            }
        }
        let q2 = format!("How does the {exp} ({acr}) handle the {other}?");
        let (_, taken2) = expand_terms(&mut run, &q2, terms_of(&q2));
        if !taken2.is_empty() {
            bad.push(format!("{acr}: expanded a question that writes the expansion"));
        }
        let (g, _, _) = fake(v, 0, Known::None, 0);
        let mut run = Run {
            api: &g,
            base: Map::new(),
            calls: Vec::new(),
        };
        let (got3, taken3) = expand_terms(&mut run, &q, terms.clone());
        if got3 != terms || !taken3.is_empty() {
            bad.push(format!("{acr}: changed without an expansion"));
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

/// A backend without the read source (`UNSUPPORTED`, as an HTTP client answers) gives the page without AQ-1.
#[test]
fn class_an_acronym_without_the_read_source_is_left_as_written() {
    struct Plain(Store);
    impl Api for Plain {
        fn call(&self, op: &str, req: &Value) -> Result<Value, TksError> {
            if op == acronym::ACRONYMS_OP {
                return Err(TksError::new(tks_core::ErrorCode::Unsupported, "no"));
            }
            self.0.call(op, req)
        }
    }
    let (f, q, want) = fake(0, 2, Known::Terms, 5);
    assert!(!on_pages(&Plain(f.st), &q, &want, "2029-04-25"));
}
