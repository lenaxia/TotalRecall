//! CELL-1 (a10-resid, W10X-04 class): a fact that only an open staged fact carries, next to a row of the first page.
//!
//! A design document's table cell often holds several facts about one subject (`<subject> | <where it is configured>. <who
//! approves a change>. <how much a client needs> ...`). The extractor writes one record for the cell's main claim (a
//! risk, on the page) and stages the rest as facts of the cell's subject (`<subject> part_of <config>`, `<subject> depends_on
//! <team>`). Those staged rows hold only the subject's words of the question, so they rank far down, and the cell's other facts never
//! reach the page. Rule: for a row of the first page (a record or a fact) whose text names, word for word, the multi-word subject of
//! an open staged fact of the same document, and that subject holds at least [`QUESTION_WORDS`] content words of the question, the
//! staged fact joins the page right after the first page (as XL-1's linked rows do), marked unconfirmed on the default page (SC-MARK). At
//! most [`MAX_ROWS`] rows per page; one read (the open staged rows of the first page's documents that hold a word of the question, at
//! most [`STAGED_LIMIT`]); only the store's rows are read.

use std::collections::HashSet;

use serde_json::{Value, json};

use crate::{Run, content_words, cues, row_key, s};

/// A staged subject must hold this many of the question's content words (measured on the DEV sets: 1 brings a staged row on a third
/// of the questions, almost none of them on point).
pub(crate) const QUESTION_WORDS: usize = 2;
/// At most this many staged rows per page.
pub(crate) const MAX_ROWS: usize = 2;
/// The staged rows of the first page's documents read (one search).
const STAGED_LIMIT: usize = 100;

/// The marker of a row CELL-1 brought (the record id of the first-page row it sits beside).
pub(crate) const CELL_KEY: &str = "_cell_of";
/// SC-MARK (debt9-fix): an CELL-1 row says on the default page that it is unconfirmed (`[staged, unconfirmed]`, and the flag kept in its
/// index row); every other row's `unconfirmed` flag stays shown only with `full`.
pub(crate) const UNCONFIRMED_KEY: &str = "unconfirmed";

/// A subject of two or more words and eight or more characters, written whole in `text` (case-insensitive, at word bounds).
fn names(text: &str, subject: &str) -> bool {
    let subj = subject.trim().to_lowercase();
    if subj.split_whitespace().count() < 2 || subj.chars().count() < 8 {
        return false;
    }
    let t = text.to_lowercase();
    let mut from = 0;
    while let Some(p) = t[from..].find(&subj) {
        let at = from + p;
        let end = at + subj.len();
        let before = t[..at].chars().next_back().is_none_or(|c| !c.is_alphanumeric());
        let after = t[end..].chars().next().is_none_or(|c| !c.is_alphanumeric());
        if before && after {
            return true;
        }
        from = at + subj.len().max(1);
        while !t.is_char_boundary(from) {
            from += 1;
        }
    }
    false
}

/// SC-FRAG (debt9-fix): the claim has a subject of its own, so it reads as a sentence on the page, where the staged row's subject
/// is not shown. A grammar test, no list of the fragments' words: the claim is no table row and says more than its staged subject;
/// it is not led by an auxiliary (`is late by ...`), nor by a lower-case open word that continues the staged subject (`pending a
/// fix ...`, `waiting for ...`) unless it opens with that subject, nor by a participle before a function word
/// (`Capped by ...`); and a predicate (an auxiliary, or a lower-case word ending in `-ed` or a verb's `-s`) follows a lead that
/// holds a word of two or more characters that is no function word (`If the CR goes ...` holds `CR`; a bare pronoun does not: `It
/// moved ...`); an imperative or a label has no predicate (`Check the ... before ...`).
fn own_subject(claim: &str, subject: &str) -> bool {
    let c = cues();
    let claim = claim.trim();
    if claim.starts_with('|') {
        return false;
    }
    let w: Vec<&str> = claim
        .split(|ch: char| !ch.is_alphanumeric())
        .filter(|x| !x.is_empty())
        .collect();
    let low = |x: &str| x.to_lowercase();
    let open = |x: &str| x.chars().count() > 2 && !c.stop.contains(&low(x));
    let Some(first) = w.first() else { return false };
    if content_words(claim).is_subset(&content_words(subject)) || c.aux.contains(&low(first)) {
        return false;
    }
    let lead = claim.to_lowercase();
    let subj = subject.trim().to_lowercase();
    let opens = !subj.is_empty()
        && lead.starts_with(&subj)
        && lead[subj.len()..]
            .chars()
            .next()
            .is_none_or(|ch| !ch.is_alphanumeric());
    if first.chars().next().is_some_and(char::is_lowercase) && open(first) && !opens {
        return false;
    }
    let f = low(first);
    if f.chars().count() >= 5
        && (f.ends_with("ed") || f.ends_with("ing"))
        && w.get(1)
            .is_some_and(|x| c.stop.contains(&low(x)) && !c.aux.contains(&low(x)))
    {
        return false;
    }
    let verb = |x: &str| {
        let l = low(x);
        c.aux.contains(&l)
            || (x.chars().next().is_some_and(char::is_lowercase)
                && l.chars().count() >= 4
                && (l.ends_with("ed")
                    || (l.ends_with('s') && !l.ends_with("ss") && !l.ends_with("us") && !l.ends_with("is"))))
    };
    (1..w.len()).find(|&i| verb(w[i])).is_some_and(|p| {
        w[..p]
            .iter()
            .any(|x| x.chars().count() > 1 && !c.stop.contains(&low(x)))
    })
}

/// The staged rows CELL-1 adds after the first page, in the order of the first page's rows they sit beside.
pub(crate) fn rows(run: &mut Run<'_>, question: &str, picked: &[&Value], first_rows: usize) -> Vec<Value> {
    let qw = content_words(question);
    let on: HashSet<String> = picked.iter().map(|r| row_key(r)).collect();
    let page: Vec<&Value> = picked
        .iter()
        .take(first_rows)
        .copied()
        .filter(|r| matches!(s(r, "kind"), "commitment" | "fact") && !s(r, "doc_id").is_empty())
        .collect();
    let mut docs: Vec<&str> = Vec::new();
    for r in &page {
        if !docs.contains(&s(r, "doc_id")) {
            docs.push(s(r, "doc_id"));
        }
    }
    if docs.is_empty() {
        return Vec::new();
    }
    // debt9-fix SC-COST: no search when no first-page row names a 2+-word subject of an open staged fact of its document that holds
    // QUESTION_WORDS of the question (`recall.cells`, cached per read token; a backend without it answers an error: search)
    if let Ok(r) = run.api.call(crate::source::CELLS_OP, &json!({"docs": docs})) {
        let subjects = r.get("subjects").and_then(Value::as_object);
        let can = page.iter().any(|row| {
            subjects
                .and_then(|m| m.get(s(row, "doc_id")))
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .any(|subj| {
                    content_words(subj).intersection(&qw).count() >= QUESTION_WORDS
                        && names(s(row, "text"), subj)
                })
        });
        if !can {
            return Vec::new();
        }
    }
    // one read: the open staged rows of the first page's documents that hold a word of the question
    let staged = run.search(
        question,
        STAGED_LIMIT,
        "any",
        &[("doc", json!(docs)), ("kind", json!(["staged"]))],
    );
    let mut out: Vec<Value> = Vec::new();
    for r in &page {
        let text = s(r, "text");
        for x in &staged {
            if s(x, "kind") != "staged"
                || s(x, "doc_id") != s(r, "doc_id")
                || on.contains(&row_key(x))
                || out.iter().any(|o| row_key(o) == row_key(x))
            {
                continue;
            }
            let subj = s(x, "subject");
            if !names(text, subj)
                || content_words(subj).intersection(&qw).count() < QUESTION_WORDS
                || !own_subject(s(x, "text"), subj)
            {
                continue;
            }
            // SC-DUP (debt9-fix): two staged rows of one cell that say the same thing (one holds most of the other's content words,
            // RC-14's `restates`) take one slot, the one that says more
            let same =
                |o: &Value| s(o, "doc_id") == s(x, "doc_id") && s(o, "subject").eq_ignore_ascii_case(subj);
            if out
                .iter()
                .any(|o| same(o) && crate::restates(s(x, "text"), s(o, "text")))
            {
                continue;
            }
            let mut x = x.clone();
            x[CELL_KEY] = json!(s(r, "id"));
            x[UNCONFIRMED_KEY] = json!(true);
            if let Some(i) = out
                .iter()
                .position(|o| same(o) && crate::restates(s(o, "text"), s(&x, "text")))
            {
                out[i] = x;
                continue;
            }
            // at most MAX_ROWS; a later row may still take the slot of one it says more than
            if out.len() < MAX_ROWS {
                out.push(x);
            }
        }
    }
    out
}
