//! asks-fix-a3 AF3-3 (XC-3, DECISIONS AF3-3): the counterpart of the reader's promise releases it in their thread (`we should be good
//! until the new year`, `no need`, `not needed anymore`, `don't worry about it`, `never mind`; debt7-fix REL-1: an acceptance such as
//! `all good` only with a scope, `all good until Friday`): the promise is settled. Pure
//! rules over one sentence; [`crate::evidence`] finds the counterpart's later message and applies them when the view is built; nothing
//! here changes a stored row.
//!
//! Every rule is a grammatical cue; none names a word, person or document of a data set.

use crate::py::{Rx, chars};

/// A release: the asker no longer needs the promised act (`no need`, `not needed (anymore)`, `don't worry about it`, `never mind`, `you
/// can skip it`). debt7-fix REL-1: an acceptance (`that's fine`, `we're good`, `all good`) is a release only with a scope after it
/// ([`SCOPED`]); `no need to` does not release when its verb is patience or courtesy (`no need to rush`, `to worry`, `to apologize`); `you can drop it` is an
/// instruction when a place or time follows (`drop it off`, `drop it at`, `by`).
static RELEASE: Rx = Rx::new(
    r"\b(?:(?:there[’']?s\s+)?no\s+need(?:\s+to\b(?!\s+(?:rush|hurry|worry|stress|panic|apologi[sz]e|be\s+sorry|feel\s+bad|thank))|\s+(?:for|anymore)\b|\s+any\s+more|(?=\s*[.!,;])|\s*$)|(?:not|no\s+longer)\s+needed(?:\s+anymore)?|don[’']?t\s+worry\s+about\s+(?:it|that|this)|never\s*mind|nvm|(?:you\s+can|feel\s+free\s+to)\s+(?:skip|drop)\s+(?:it|that|this)(?!\s+(?:off|at|by)\b))\b",
    true,
);

/// REL-1: an acceptance that releases: it states for how long the asker does without the act (`we should be good until the new year`,
/// `we're fine for now`, `all good through March`). Without the scope (`that's fine`, `I'm good`, `all good, thanks`, `that's covered in
/// the agenda`) it accepts the promise and releases nothing.
static SCOPED: Rx = Rx::new(
    r"\b(?:(?:we|i|it|that|this)(?:[’']?re|[’']?s|\s+are|\s+am|\s+is|[’']m)?\s+(?:should\s+be\s+|will\s+be\s+|would\s+be\s+)?(?:good|fine|ok|okay|all\s+set|all\s+good|covered|sorted)|(?:it[’']?s\s+)?all\s+good)\s+(?:for\s+now|until|till|through)\b",
    true,
);

/// A condition the release depends on (`if you ...`, `once you ...`, `unless`, `as long as you ...`): no release yet. `as long as` with
/// another subject (`as long as we are getting replies`) states how things already are, and releases.
/// debt7-fix COND-1: the condition words are AF3-4's (`crate::condition_words`), and the conditions on the asker.
static CONDITION: Rx = Rx::new(
    concat!(
        r"\b(?:(?:",
        crate::condition_words!(),
        r")\b|after\s+you|when\s+you|as\s+long\s+as\s+(?:you|u|your)\b)"
    ),
    true,
);

/// A sentence that only asks (`are we good?`) or negates the release (`we are not good`, `still need it`).
static NOT_RELEASE: Rx = Rx::new(
    r"\b(?:not\s+(?:good|fine|ok|okay|all\s+set|covered|sorted)|still\s+need|do\s+need|need\s+(?:it|this|that)\s+(?:by|before|asap))\b",
    true,
);

/// AF3-3: does the sentence release the promise without a condition?
#[must_use]
pub fn releases(sentence: &str) -> bool {
    let s = sentence.trim();
    if s.ends_with('?') || NOT_RELEASE.found(s) {
        return false;
    }
    let t = chars(s);
    let found = |rx: &Rx| rx.get().search(&t);
    let Some(m) = found(&RELEASE).or_else(|| found(&SCOPED)) else {
        return false;
    };
    // a condition anywhere in the sentence before the release, or right after it (`we're good if you ...`)
    let before: String = t[..m.start()].iter().collect();
    let after: String = t[m.end()..].iter().take(40).collect();
    !CONDITION.found(&before) && !CONDITION.found(&after)
}

/// ax2 RL-1: a sentence that credits the act to another person, the person written `XPERSONX` (`thank you XPERSONX`, `done
/// @XPERSONX`, `XPERSONX will take it`, `XPERSONX took the shift`, `assigned to XPERSONX`).
static CREDIT: Rx = Rx::new(
    r"\b(?:thanks?|thank\s+you|thx|ty|kudos\s+to)\s*,?\s+(?:so\s+much\s+|again\s+)?XPERSONX\b|\bdone\W+XPERSONX\b|\bXPERSONX\s+(?:will|[’']ll|can|is\s+going\s+to|is\s+gonna)\s+(?:take|do|cover|handle|host|run|own|lead|pick)\b|\bXPERSONX\s+(?:took|has\s+taken|is\s+taking|is\s+covering|covered|did|has\s+done|is\s+on\s+it|has\s+it|got\s+it|volunteered|stepped\s+(?:up|in)|picked\s+(?:it\s+|this\s+|that\s+)?up)\b|\b(?:assigned|given|handed|going|went)\s+(?:it\s+|this\s+|that\s+)?(?:over\s+)?to\s+XPERSONX\b",
    true,
);

/// ax2 RL-1: is the promise sentence a conditional offer (a condition word in it: `if <A> and <B> are out I can cover it`, `I
/// can cover the review if <A> cannot make it`)? debt8-fix COND-3: it reads AF3-4's one condition regex
/// ([`crate::promise::CONDITION`]), anywhere in the sentence. The one placement rule: a condition BEFORE the promise in its sentence makes
/// it a branch of a plan, not a promise (AF3-4, [`crate::promise::first_person_promise`]); a condition anywhere (before or trailing)
/// makes a promise a conditional offer (RL-1). So a trailing `I can cover it if <A> is out` is a promise (AF3-4) and a conditional
/// offer (RL-1): the two rules answer different questions and agree on the sentence.
#[must_use]
pub fn conditional_offer(sentence: &str) -> bool {
    crate::promise::CONDITION.found(sentence)
}

/// ax2 RL-1: does the sentence credit the act to the person called `name` (a first name; an `@`, and a capitalised last name after
/// it, are allowed)? A question credits nobody (`can <A> take it?`).
#[must_use]
pub fn credits(sentence: &str, name: &str) -> bool {
    let s = sentence.trim();
    if s.ends_with('?') || name.chars().count() < 2 {
        return false;
    }
    let lower = |c: char| c.to_lowercase().next().unwrap_or(c);
    let sc: Vec<char> = s.chars().collect();
    let nl: Vec<char> = name.chars().map(lower).collect();
    let alnum = |k: usize| sc.get(k).is_some_and(|c| c.is_alphanumeric());
    let mut out = String::new();
    let mut hit = false;
    let mut i = 0;
    while i < sc.len() {
        let at = i + nl.len() <= sc.len()
            && sc[i..i + nl.len()].iter().zip(&nl).all(|(a, b)| lower(*a) == *b)
            && (i == 0 || !alnum(i - 1))
            && !alnum(i + nl.len());
        if at {
            let mut j = i + nl.len();
            // a capitalised last name right after the first name (`<A> <Last>`)
            if sc.get(j) == Some(&' ') && sc.get(j + 1).is_some_and(|c| c.is_uppercase()) {
                j += 1;
                while alnum(j) {
                    j += 1;
                }
            }
            if out.ends_with('@') {
                out.pop();
            }
            out.push_str("XPERSONX");
            hit = true;
            i = j;
            continue;
        }
        out.push(sc[i]);
        i += 1;
    }
    hit && CREDIT.found(&out)
}

/// The capitalised words of the promise sentence after its condition word (`if <A> and <B> are out`): the people the offer
/// steps in for. `I` and sentence-initial words are not names.
#[must_use]
pub fn condition_names(sentence: &str) -> Vec<String> {
    let t = crate::py::chars(sentence);
    let Some(m) = crate::promise::CONDITION.get().search(&t) else {
        return Vec::new();
    };
    let after: String = t[m.end()..].iter().collect();
    let mut out = Vec::new();
    for w in after.split(|c: char| !(c.is_alphanumeric() || c == '\'' || c == '’')) {
        let w = w.trim_end_matches("'s").trim_end_matches("’s");
        let mut cs = w.chars();
        if w.chars().count() >= 2
            && cs.next().is_some_and(char::is_uppercase)
            && cs.all(char::is_lowercase)
            && !out.iter().any(|x: &String| x == w)
        {
            out.push(w.to_string());
        }
    }
    out
}

/// Every regex of this module, for the compile test.
#[cfg(test)]
pub(crate) fn release_constants() -> Vec<&'static Rx> {
    vec![&RELEASE, &SCOPED, &CONDITION, &NOT_RELEASE, &CREDIT]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn release_constants_compile() {
        for rx in release_constants() {
            rx.check().unwrap();
        }
    }
}
