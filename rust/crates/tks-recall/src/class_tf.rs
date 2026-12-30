//! Class-level regression test of TF-1 on the recall side (tokfold; blind audit #7 D2-25, a DEV set): recall's own word test (which
//! row, title or passage holds a question word) meets a compound in its other spellings. A row that writes `hard-coded` or `hard
//! coded` holds the question word `hardcoded`; a question that writes `hard-coded` or `hard coded` asks for `hardcoded` or its own
//! words when the corpus has that word (`recall.words` names it), and keeps its own words when it has not. Eight compounds, each form as row and as
//! question; near-misses (two words the corpus never writes closed, a hyphenated name, a number range, an id, a broken pair); a
//! corpus-growth variant (a corpus with 0 and 50 more unrelated words). Invented names, years 2029-2031.
#![allow(clippy::unwrap_used, clippy::panic, clippy::needless_pass_by_value)] // a test fails by panicking; generated rows
use super::*;

/// A read side that answers [`WORDS_OP`] from a word list (the corpus's closed words).
struct Counts {
    closed: Vec<String>,
}

impl Api for Counts {
    fn call(&self, op: &str, req: &Value) -> Result<Value, TksError> {
        if op != WORDS_OP {
            return Ok(json!({"rows": []}));
        }
        let live: Vec<&Value> = req["words"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|w| self.closed.iter().any(|c| w.as_str() == Some(c.as_str())))
            .collect();
        Ok(json!({"live": live}))
    }
}

fn folded(q: &str, closed: &[&str], growth: usize) -> Vec<String> {
    folded_terms(q, closed, growth)
        .into_iter()
        .map(|(_, st)| st)
        .collect()
}

fn folded_terms(q: &str, closed: &[&str], growth: usize) -> Vec<(String, String)> {
    let mut words: Vec<String> = closed.iter().map(|w| (*w).to_string()).collect();
    words.extend((0..growth).map(|g| format!("brannock{g}")));
    let api = Counts { closed: words };
    let mut run = Run {
        api: &api,
        base: Map::new(),
        calls: Vec::new(),
    };
    fold_terms(&mut run, q, terms_of(q))
}

/// (open, hyphenated, closed)
const FORMS: [(Option<&str>, &str, &str); 8] = [
    (Some("hard coded"), "hard-coded", "hardcoded"),
    (Some("follow up"), "follow-up", "followup"),
    (Some("sign off"), "sign-off", "signoff"),
    (Some("re run"), "re-run", "rerun"),
    (Some("hand off"), "hand-off", "handoff"),
    (Some("run book"), "run-book", "runbook"),
    (None, "on-call", "oncall"),
    (None, "e-mail", "email"),
];

/// TF-1 (class `a compound question word holds its other spellings`).
#[test]
fn class_a_compound_question_word_holds_its_other_spellings() {
    for growth in [0usize, 50] {
        for (open, hy, closed) in FORMS {
            let corpus = [closed];
            let key = stem(closed);
            for q in [open, Some(hy), Some(closed)].into_iter().flatten() {
                let question = format!("Did Ysolde drop the Pellow {q} for the 2030 Wexcombe gamma?");
                let terms = folded(&question, &corpus, growth);
                // the question's own words for the compound: the closed word, or every word marked with the closed form
                let mine: Vec<String> = terms
                    .iter()
                    .filter(|t| **t == key || t.starts_with(&format!("{key}|")))
                    .cloned()
                    .collect();
                assert!(!mine.is_empty(), "growth {growth}: {question:?} -> {terms:?}");
                for row_form in [open, Some(hy), Some(closed)].into_iter().flatten() {
                    let row = json!({"text": format!("Caspian said the Pellow {row_form} stays until 2031."), "doc_title": "Pellow triage"});
                    let want = closed_forms(&folded_terms(&question, &corpus, growth));
                    for term in &mine {
                        assert!(
                            holds(&row_stems_for(&row, &want), term),
                            "growth {growth}: row {row_form:?} does not hold {term:?} (question {q:?})"
                        );
                    }
                }
                let term = mine[0].clone();
                // an inflected open form still holds an open question (`holds up` for `hold up`)
                if let (Some(o), true) = (open, q == open.unwrap_or("")) {
                    let (a, b) = o.split_once(' ').unwrap();
                    if a.len() > 3 {
                        let row =
                            json!({"text": format!("Caspian said the Pellow {a}s {b} stays until 2031.")});
                        assert!(holds(&row_stems(&row), &term), "{o}: {term:?}");
                    }
                }
            }
        }
    }
}

/// TF-1 negatives: the corpus has no closed word, a hyphenated name, a number range, an id, a pair broken by a comma.
#[test]
fn class_a_compound_question_word_negatives() {
    for growth in [0usize, 50] {
        // no closed word in the corpus: the question keeps its words
        let t = folded("Is the Pellow data set stale?", &[], growth);
        assert!(!t.iter().any(|x| x.contains('|')), "{t:?}");
        let t = folded("Is the Pellow hard-coded id gone?", &[], growth);
        assert!(
            t.contains(&stem("hard-coded")) && !t.iter().any(|x| x.contains('|')),
            "{t:?}"
        );
        // a hyphenated name whose closed form is no word of the corpus
        let t = folded("What did Jean-Luc decide?", &["hardcoded"], growth);
        assert!(!t.iter().any(|x| x.contains('|')), "{t:?}");
        // a number range, an id, a broken pair
        for (q, w) in [
            ("What is on pages 12-16?", "1216"),
            ("Where is RV-12345?", "cr12345"),
            ("Is tk-20301221-03 done?", "tk2030122103"),
            ("Was it hard, coded by hand?", "hardcoded"),
        ] {
            let t = folded(q, &[w], growth);
            assert!(!t.iter().any(|x| x.contains('|') || *x == stem(w)), "{q}: {t:?}");
        }
        // a row's words apart (a comma, a full stop) hold no closed word
        for text in [
            "They pushed hard. Code freeze is Monday.",
            "hard, coded by hand",
            "a part of the plan",
        ] {
            let st = row_stems(&json!({"text": text}));
            assert!(
                !holds(&st, &stem("hardcoded")) && !holds(&st, &stem("apart")),
                "{text}: {st:?}"
            );
        }
    }
}

/// TF-2 (class `a verb and a function word never fold`, the question side): a question that writes a verb and a pronoun or another
/// function word (`fix it`, `do it`, `see this`, `call me`, `ask them`, `help us`) keeps its words even when the corpus writes the
/// closed form; a particle pair (`follow up`) folds when the corpus keeps the closed form (`recall.words`).
#[test]
fn class_a_verb_and_a_function_word_question_keeps_its_words() {
    for growth in [0usize, 50] {
        for (q, closed) in [
            (
                "Why did the Varnholt KPIs go missing, and who will fix it?",
                "fixit",
            ),
            ("Who said they would do it by 2030-03-01?", "doit"),
            ("Did Teodora see this alarm in 2031?", "seethis"),
            ("Why did Ines ask to call me about Quillon?", "callme"),
            ("Should we ask them for the Merrion logs?", "askthem"),
            ("Can Brask help us with the 2029 migration?", "helpus"),
        ] {
            let t = folded(q, &[closed], growth);
            assert!(
                !t.iter().any(|x| x.contains('|') || *x == stem(closed)),
                "{q}: {t:?}"
            );
        }
        let t = folded("When will Ines follow up on Quillon?", &["followup"], growth);
        assert!(
            t.iter().any(|x| x.starts_with(&format!("{}|", stem("followup")))),
            "{t:?}"
        );
    }
}
