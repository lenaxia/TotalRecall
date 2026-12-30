//! TF-2 (tokfold2) class tests: which open pairs fold into a closed compound (swap17: S1-12's `fix it` folded into the one `fixit`
//! of `fixit tools` and pushed the gold document off pages 1 and 2).
//!
//! * a verb plus a pronoun, determiner or other function word (`fix it`, `do it`, `see this`, `call me`, `ask them`, `help us`) never
//!   folds, even when the corpus writes the closed form;
//! * a verb plus a particle (`follow up`, `set up`, `roll out`, `clean up`, `check in`, `sign off`) folds when the corpus writes the
//!   compound as one word (closed or hyphenated) in at least as many rows as it writes the open pair, and stays two words otherwise;
//! * the TF-1 compounds without a particle (`hard coded`) fold as before.
//!
//! Each case in a mail / ticket / meeting / design row, the closed and the open rows in either order, invented names, years
//! 2029-2031, and a corpus grown by 0 and 50 unrelated rows.
#![allow(clippy::unwrap_used, clippy::panic, clippy::needless_pass_by_value)] // a test fails by panicking; generated rows

use crate::compound::compounds;
use crate::corpus::{RankRow, rank_rows};

const KINDS: [&str; 4] = ["mail", "ticket", "meeting", "design"];

fn row(id: &str, text: &str, kind_ix: usize) -> RankRow {
    RankRow {
        id: id.to_string(),
        kind: "fact".to_string(),
        body: vec![text.to_string()],
        entity: Vec::new(),
        title: vec![format!("{} 2030 Varnholt", KINDS[kind_ix % 4])],
        context: Vec::new(),
    }
}

/// A corpus: `closed` rows that write `closed_text`, `open` rows that write `open_text`, `growth` unrelated rows; ids say which.
fn corpus(
    closed_text: &str,
    closed: usize,
    open_text: &str,
    open: usize,
    growth: usize,
    flip: bool,
) -> Vec<RankRow> {
    let mut rows = Vec::new();
    let mut c: Vec<RankRow> = (0..closed)
        .map(|i| {
            row(
                &format!("closed-{i}"),
                &format!("{closed_text} for the Quillon launch of 2031, owner Teodora Brask"),
                i,
            )
        })
        .collect();
    let mut o: Vec<RankRow> = (0..open)
        .map(|i| {
            row(
                &format!("open-{i}"),
                &format!(
                    "Ines Pardoe: {open_text} on the Merrion board by 2029-0{}-1{i}",
                    1 + i % 8
                ),
                i + 1,
            )
        })
        .collect();
    if flip {
        rows.append(&mut o);
        rows.append(&mut c);
    } else {
        rows.append(&mut c);
        rows.append(&mut o);
    }
    rows.extend((0..growth).map(|g| {
        row(
            &format!("noise-{g}"),
            &format!("Brannock{g} ledger for Osterwald, week {g} of 2030"),
            g,
        )
    }));
    rows
}

fn ids(rows: &[RankRow], q: &str) -> Vec<String> {
    rank_rows(rows, q, "any", None)
        .unwrap()
        .into_iter()
        .map(|r| r.id)
        .collect()
}

/// (open pair, closed word, a sentence that writes the closed word, a sentence that writes the pair open)
const PRONOUNS: [(&str, &str, &str, &str); 8] = [
    (
        "fix it",
        "fixit",
        "the fixit tools",
        "can you fix it before Friday",
    ),
    ("do it", "doit", "the doit runner", "I will do it tonight"),
    (
        "see this",
        "seethis",
        "the seethis dashboard",
        "did you see this alarm",
    ),
    (
        "call me",
        "callme",
        "the callme bridge",
        "please call me about the outage",
    ),
    (
        "ask them",
        "askthem",
        "the askthem form",
        "we should ask them for the logs",
    ),
    (
        "help us",
        "helpus",
        "the helpus queue",
        "could you help us with the migration",
    ),
    (
        "check that",
        "checkthat",
        "the checkthat linter",
        "please check that the quota is raised",
    ),
    (
        "move them",
        "movethem",
        "the movethem script",
        "we will move them to the new cell",
    ),
];

/// TF-2 (class `a verb and a pronoun or function word never fold`).
#[test]
fn class_a_verb_and_a_function_word_never_fold() {
    for growth in [0usize, 50] {
        for (k, (pair, closed, closed_text, open_text)) in PRONOUNS.iter().enumerate() {
            assert!(
                compounds(open_text).iter().all(|c| c.word != *closed),
                "{open_text}: {:?}",
                compounds(open_text)
            );
            // the closed word is common, and still the open pair stays two words
            let rows = corpus(closed_text, 6, open_text, 2, growth, k % 2 == 1);
            let got = ids(&rows, &format!("Why did we {pair}?"));
            assert!(
                !got.iter().any(|i| i.starts_with("closed-")),
                "{pair} x{growth}: {got:?}"
            );
            // and the closed word finds no open row
            let got = ids(&rows, closed);
            assert!(
                !got.iter().any(|i| i.starts_with("open-")),
                "{closed} x{growth}: {got:?}"
            );
        }
    }
}

/// (open pair, hyphenated, closed, a closed sentence, an open sentence)
const PARTICLES: [(&str, &str, &str, &str); 6] = [
    (
        "follow up",
        "follow-up",
        "the followup with Quillon",
        "we will follow up with Ines",
    ),
    (
        "set up",
        "set-up",
        "the setup of the cell",
        "Teodora will set up the cell",
    ),
    (
        "roll out",
        "roll-out",
        "the rollout to Merrion",
        "they roll out the fleet",
    ),
    (
        "clean up",
        "clean-up",
        "the cleanup of old stacks",
        "please clean up the old stacks",
    ),
    (
        "check in",
        "check-in",
        "the checkin of the fix",
        "we check in the fix",
    ),
    (
        "sign off",
        "sign-off",
        "the signoff from Brask",
        "Brask will sign off the plan",
    ),
];

/// TF-2 (class `a verb and a particle fold when the corpus writes the compound as one word`).
#[test]
fn class_a_particle_pair_folds_when_the_corpus_writes_it_as_one_word() {
    for growth in [0usize, 50] {
        for (k, (pair, hyph, closed_text, open_text)) in PARTICLES.iter().enumerate() {
            let closed = closed_text.split(' ').nth(1).unwrap();
            // closed as often as open (3 / 3), more often (5 / 2), closed plus hyphenated (1 + 2 / 3)
            for (nc, no, hyphen) in [(3usize, 3usize, false), (5, 2, false), (1, 3, true)] {
                let mut rows = corpus(closed_text, nc, open_text, no, growth, k % 2 == 0);
                if hyphen {
                    rows.push(row("hyph-0", &format!("the {hyph} of 2030 with Varnholt"), k));
                    rows.push(row("hyph-1", &format!("a second {hyph} for Osterwald"), k + 1));
                }
                let got = ids(&rows, &format!("When did we {pair}?"));
                assert!(
                    got.iter().any(|i| i.starts_with("closed-")),
                    "{pair} {nc}/{no} x{growth}: {got:?}"
                );
                let got = ids(&rows, closed);
                assert!(
                    got.iter().any(|i| i.starts_with("open-")),
                    "{closed} {nc}/{no} x{growth}: {got:?}"
                );
            }
        }
    }
}

/// TF-2 negatives (class `a verb and a particle stay two words when the corpus mostly writes them open`).
#[test]
fn class_a_particle_pair_stays_open_when_the_corpus_mostly_writes_it_open() {
    for growth in [0usize, 50] {
        for (k, (pair, _, closed_text, open_text)) in PARTICLES.iter().enumerate() {
            let closed = closed_text.split(' ').nth(1).unwrap();
            for (nc, no) in [(1usize, 2usize), (2, 6)] {
                let rows = corpus(closed_text, nc, open_text, no, growth, k % 2 == 1);
                let got = ids(&rows, &format!("When did we {pair}?"));
                assert!(
                    !got.iter().any(|i| i.starts_with("closed-")),
                    "{pair} {nc}/{no} x{growth}: {got:?}"
                );
                let got = ids(&rows, closed);
                assert!(
                    !got.iter().any(|i| i.starts_with("open-")),
                    "{closed} {nc}/{no} x{growth}: {got:?}"
                );
            }
        }
    }
}

/// TF-1 still holds for a compound without a particle: `hard coded` meets `hardcoded` even when the open form is the more common.
#[test]
fn class_a_compound_without_a_particle_folds_as_before() {
    for growth in [0usize, 50] {
        for (open_text, closed_text, closed) in [
            (
                "the threshold is hard coded here",
                "a hardcoded threshold",
                "hardcoded",
            ),
            ("the run book for Merrion", "the runbook of Quillon", "runbook"),
        ] {
            let rows = corpus(closed_text, 1, open_text, 4, growth, false);
            let got = ids(&rows, closed);
            assert!(
                got.iter().any(|i| i.starts_with("open-")),
                "{closed} x{growth}: {got:?}"
            );
        }
    }
}
