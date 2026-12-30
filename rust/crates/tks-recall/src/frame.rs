//! WD-1 (wording): a request frame in front of a question (`Can you remind me when ...`, `Quick check: ...`, `I need to understand
//! how ...`, `Walk me through ...`, `Give me a rundown of ...`) says how the reader wants the answer, not what it is about. Its words are
//! no terms, no cue and no clause of the question: [`unframe`] removes it before the question's terms, intent, main clause, spans and
//! person scope read it. A verb that is the question's topic keeps its place: it is a frame verb only at the start, in the frame's
//! shape (`Did Ivo show the demo?`, `What did Halvard explain to the customer?`, `the walk-through doc` keep every word).
//!
//! The frame words are ordinary English in `data/cues.json` (`frame_*`).

use crate::cues;
use regex::Regex;
use std::sync::OnceLock;

fn word_rx() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| Regex::new(r"[A-Za-z0-9][A-Za-z0-9_.\-/]*").unwrap_or_else(|_| unreachable!()))
}

/// The question without its leading request frame, first letter upper-cased as a question starts; `None` when it has none (or when
/// nothing but stop words would be left).
pub(crate) fn unframe(text: &str) -> Option<String> {
    let cu = cues();
    let fr = &cu.frame;
    // (lower-cased word, its start, its end) of the question
    let words: Vec<(String, usize, usize)> = word_rx()
        .find_iter(text)
        .map(|m| {
            (
                m.as_str().trim_end_matches(['.', '-', '/']).to_lowercase(),
                m.start(),
                m.end(),
            )
        })
        .filter(|(x, _, _)| !x.is_empty())
        .collect();
    let at = |i: usize| words.get(i).map_or("", |(x, _, _)| x.as_str());
    let is = |i: usize, set: &std::collections::HashSet<String>| set.contains(at(i));
    let me = |i: usize| matches!(at(i), "me" | "us");
    // the text between word i and the next: a `:` `,` or dash ends a lead (`Quick check: ...`)
    let sep_after = |i: usize| {
        words.get(i).is_some_and(|(_, _, end)| {
            let rest = words
                .get(i + 1)
                .map_or(&text[*end..], |(_, beg, _)| &text[*end..*beg]);
            rest.contains([':', ',', '-', '\u{2013}', '\u{2014}'])
        })
    };
    let mut pos = 0usize;
    // a lead: `please`, or two or more lead words before a separator or a particle (`quick check:`, `quick question,`)
    let lead = (0..words.len()).take_while(|&i| is(i, &fr.lead)).count();
    if lead >= 2 && (sep_after(lead - 1) || is(lead, &fr.part)) {
        pos = lead;
    }
    while at(pos) == "please" {
        pos += 1;
    }
    let start = pos;
    // A: `can/could you (please) <verb> (me)`; B: an imperative `<verb> me`, or a bare verb before a stop word (`explain how`)
    let modal = is(pos, &fr.modal) && at(pos + 1) == "you";
    if modal {
        pos += 2;
        while at(pos) == "please" {
            pos += 1;
        }
    }
    if is(pos, &fr.me) && me(pos + 1) {
        pos += 2;
    } else if is(pos, &fr.bare) && (modal || cu.stop.contains(at(pos + 1)) || sep_after(pos)) {
        pos += 1;
        if me(pos) {
            pos += 1;
        }
    } else if modal {
        // `can you <anything else>` is the question itself (`can you merge X`)
        pos = start;
    } else if at(pos) == "i" {
        // C: `I need to know`, `I'd like to understand`, `I'm wondering`
        let mut q2 = pos + 1;
        while matches!(at(q2), "m" | "am" | "was" | "d" | "would" | "really" | "just") {
            q2 += 1;
        }
        if is(q2, &fr.want) && at(q2 + 1) == "to" && is(q2 + 2, &fr.know) {
            pos = q2 + 3;
        } else if (is(q2, &fr.want) && noun_run(&words, q2 + 1, fr) > 0)
            || matches!(at(q2), "wondering" | "wonder")
        {
            pos = q2 + 1;
        }
    } else if matches!(at(pos), "do" | "does") && at(pos + 1) == "you" && is(pos + 2, &fr.know) {
        // D: `do you know ...`
        pos += 3;
    }
    if pos == start {
        return (start > 0).then(|| rest(text, &words, start)).flatten();
    }
    // the frame's particles (`walk me through`, `catch me up on`, `bring me up to speed on`) and its noun (`a rundown of`)
    while is(pos, &fr.part) {
        pos += 1;
    }
    pos += noun_run(&words, pos, fr);
    while is(pos, &fr.tail) {
        pos += 1;
    }
    rest(text, &words, pos)
}

/// The words of a frame noun phrase at `i` (`a quick rundown of`, `an overview on`): a determiner, then frame nouns and their
/// adjectives, then a preposition; 0 when the words there are not one.
fn noun_run(w: &[(String, usize, usize)], i: usize, f: &crate::Frame) -> usize {
    let at = |k: usize| w.get(k).map_or("", |(x, _, _)| x.as_str());
    let mut k = i;
    if matches!(at(k), "a" | "an" | "the" | "some") {
        k += 1;
    }
    let nouns = (k..w.len()).take_while(|&j| f.noun.contains(at(j))).count();
    if nouns == 0 || !matches!(at(k + nouns), "of" | "on" | "about" | "for") {
        return 0;
    }
    k + nouns + 1 - i
}

/// The question from word `i` on, its first letter upper-cased; `None` when no word there is a content word.
fn rest(text: &str, words: &[(String, usize, usize)], i: usize) -> Option<String> {
    let cu = cues();
    if !words.get(i..)?.iter().any(|(x, _, _)| !cu.stop.contains(x)) {
        return None;
    }
    // a name right after the frame stays a name: its particle stays in front of it (`catch me up on Ivo` -> `On Ivo`), as a name at
    // a question's first word is no span
    let cap = text[words[i].1..].starts_with(char::is_uppercase) && !cu.stop.contains(&words[i].0);
    let i = if cap && i > 0 && cu.frame.part.contains(&words[i - 1].0) && cu.stop.contains(&words[i - 1].0) {
        i - 1
    } else {
        i
    };
    let (_, start, _) = &words[i];
    let tail = text[*start..].trim_start();
    let mut ch = tail.chars();
    let first = ch.next()?;
    Some(first.to_uppercase().chain(ch).collect())
}
