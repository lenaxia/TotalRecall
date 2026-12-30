//! asks-fix-a3 AF3-4 (DECISIONS AF3-4): a record the extraction stored as a `decision` that is the reader's own promise (`<reader> will
//! create the goal`, quoted `let me create it`, `I'll take it`) is an own action of the reader in `my_asks`. Pure rules over the
//! record's text and quote; [`crate::view`] queries the rows and applies them when the view is built; nothing here changes a stored
//! row.
//!
//! Every rule is a grammatical cue; none names a word, person or document of a data set.

use crate::py::{Rx, chars};

/// The text's subject and its future verb: up to 8 words, then `will` / `is going to` / `plans to` and a verb that is no auxiliary
/// (`will be sent` reports what happens to something, `will have been` is no act).
static WILL_VERB: Rx = Rx::new(
    r"^\W*(?P<subj>(?:[\w'’.,-]+\s+){1,8}?)(?:will|is\s+going\s+to|plans\s+to|intends\s+to|offered\s+to|agreed\s+to)\s+(?:also\s+|personally\s+|then\s+|now\s+|first\s+)?(?P<verb>[a-z][\w-]*)\b",
    true,
);

/// A first-person promise in the quote: `let me <verb>`, `I'll <verb>`, `I will <verb>`, `I can take <it>`.
static FIRST_PERSON: Rx = Rx::new(
    r"\b(?:let\s+me|i[’']ll|i\s+will|ill|i\s+can\s+take|i[’']m\s+going\s+to|i\s+am\s+going\s+to)\s+(?:also\s+|just\s+|go\s+ahead\s+and\s+)?(?P<verb>[a-z][\w-]*)\b",
    true,
);

/// Words after `will` that are no act of the subject.
const NOT_ACT: &str = "be being been have not never no probably likely still also need needs";

/// AF3-4: the decision's text opens with the reader alone as its subject and a promised act: `<reader> will create ...`. The subject
/// is the reader's name and nothing else (at most 4 capitalised words that `is_reader` names): a joint subject (`<reader> and <X> will
/// meet`), a clause before it (`If X returns, <reader> will ...`), someone else (`X will move to <reader>'s team`) or a thing (`A
/// Planned Comm will be sent`) is no promise of the reader alone.
#[must_use]
pub fn reader_will(text: &str, is_reader: &dyn Fn(&str) -> bool) -> bool {
    let t = chars(text);
    let Some(m) = WILL_VERB.get().search(&t) else {
        return false;
    };
    let g = |n: &str| WILL_VERB.get().named(&t, &m, n).unwrap_or_default();
    let (subj, verb) = (g("subj"), g("verb").to_lowercase());
    let words: Vec<&str> = subj.split_whitespace().collect();
    !NOT_ACT.split(' ').any(|w| w == verb)
        && !words.is_empty()
        && words.len() <= 4
        && words.iter().all(|w| {
            w.chars().next().is_some_and(char::is_uppercase)
                && w.chars().all(|c| c.is_alphabetic() || "'’.,-".contains(c))
        })
        && is_reader(subj.trim())
}

/// The words that introduce a condition (`if`, `unless`, `in case`, `once`, `otherwise`, `depending on`, `whether`, `assuming`,
/// `provided`, `only when`, `as soon as`), as a regex alternation. debt7-fix COND-1: the one list; AF3-4 ([`CONDITION`]) and AF3-3
/// (`crate::release`, which adds its conditions on the asker: `after you`, `when you`, `as long as you`) read it.
#[macro_export]
#[doc(hidden)]
macro_rules! condition_words {
    () => {
        r"if|unless|in\s+case|once|otherwise|depending\s+on|whether|assuming|provided|only\s+when|as\s+soon\s+as"
    };
}

/// A condition the promise depends on ([`condition_words`]): before the promise in its sentence, it makes the promise a plan for one
/// outcome. debt8-fix COND-3: the one condition regex; RL-1's `release::conditional_offer` reads it too (it was a second static of the
/// same `concat!`).
pub(crate) static CONDITION: Rx = Rx::new(concat!(r"\b(?:", condition_words!(), r")\b"), true);

/// AF3-4: the quote is a first-person promise of an act (`let me create it`, `I'll take it`) that no condition before it in its
/// sentence makes one branch of a plan (`If X returns then I will hand it over`).
#[must_use]
pub fn first_person_promise(quote: &str) -> bool {
    crate::chat::sentences(quote).iter().any(|sent| {
        let t = chars(sent);
        FIRST_PERSON.get().find_all(&t).iter().any(|m| {
            let before: String = t[..m.start()].iter().collect();
            !CONDITION.found(&before)
                && FIRST_PERSON.get().named(&t, m, "verb").is_some_and(|v| {
                    !NOT_ACT.split(' ').any(|w| w == v.to_lowercase()) && v.to_lowercase() != "know"
                })
        })
    })
}

/// Every regex of this module, for the compile test.
#[cfg(test)]
pub(crate) fn promise_constants() -> Vec<&'static Rx> {
    vec![&WILL_VERB, &FIRST_PERSON, &CONDITION]
}

#[cfg(test)]
mod tests {
    use super::*;

    /// debt8-fix COND-3, class `class_condition_words_build_one_regex`: a second static built from the bare condition words (RL-1's
    /// `OFFER_CONDITION` beside AF3-4's `CONDITION`, the same `concat!`). The guard: in every source file of the crate the bare form
    /// (the words alone, word-bounded) is built once; a regex that adds to the words (AF3-3's conditions on the asker) is another one.
    #[test]
    fn class_condition_words_build_one_regex() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let tail = concat!("condition_words!(), r", "\")\\b\")");
        let mut sites = Vec::new();
        for e in std::fs::read_dir(&dir).unwrap() {
            let p = e.unwrap().path();
            if p.extension().is_some_and(|x| x == "rs") {
                let text = std::fs::read_to_string(&p).unwrap();
                for (i, l) in text.lines().enumerate() {
                    if l.contains(tail) && !l.trim_start().starts_with("let tail") {
                        sites.push(format!("{}:{}", p.file_name().unwrap().to_string_lossy(), i + 1));
                    }
                }
            }
        }
        assert_eq!(sites.len(), 1, "the bare condition regex is built at {sites:?}");
        assert!(sites[0].starts_with("promise.rs:"), "{sites:?}");
        // the one rule on its place (RL-1 and AF3-4 agree on a trailing condition)
        assert!(first_person_promise(
            "I'll cover the Kestrel review if Tamsin cannot make it"
        ));
        assert!(crate::release::conditional_offer(
            "I'll cover the Kestrel review if Tamsin cannot make it"
        ));
        assert!(!first_person_promise(
            "if Tamsin cannot make it I'll cover the Kestrel review"
        ));
        assert!(crate::release::conditional_offer(
            "if Tamsin cannot make it I'll cover the Kestrel review"
        ));
        // COND-2's widened words, one row each (AF3-4: before the promise; RL-1: anywhere)
        for w in [
            "only when",
            "as soon as",
            "in case",
            "otherwise",
            "depending on",
            "whether",
        ] {
            let lead = format!("{w} the Larch vendor replies, I will send the summary");
            assert!(!first_person_promise(&lead), "{lead}");
            assert!(crate::release::conditional_offer(&lead), "{lead}");
        }
        assert!(!crate::release::conditional_offer(
            "I'll cover the Kestrel review on Monday"
        ));
        assert!(first_person_promise("I'll cover the Kestrel review on Monday"));
    }

    #[test]
    fn promise_constants_compile() {
        for rx in promise_constants() {
            rx.check().unwrap();
        }
    }
}
