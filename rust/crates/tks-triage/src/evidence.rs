//! Evidence pickers (`_doc_sentences`, `pick_evidence`, `evidence_label`) and `suggest`: what the review shows next to a group.

use crate::error::Result;
use crate::state::{Group, State, Sugg};
use crate::text::{NO_SURFACE, key_of};
use std::collections::BTreeSet;
use tks_candidates::cues::DETERMINERS;
use tks_core::SortDyn;
use tks_matcher::propose_in;
use tks_store::Store;
use tks_textnorm::{is_alnum, is_py_space};

/// A text predicate (the compiled pattern of the reference).
type BoxedMatcher<'a> = Box<dyn Fn(&str) -> bool + 'a>;

/// `{quote, doc, source}` of an evidence line (`source`: `record`, `document`, `document words` or [`NO_SURFACE`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Evidence {
    pub quote: String,
    pub doc: Option<String>,
    pub source: String,
}

/// Python `\w` for `str`: alphanumeric or underscore.
fn is_word(c: char) -> bool {
    c == '_' || is_alnum(c)
}

/// `re.search(r"(?<!\w)" + re.escape(lit) + r"(?!\w)", text)`.
#[must_use]
pub fn word_search(lit: &str, text: &str) -> bool {
    if lit.is_empty() {
        return false; // surface keys and words are never empty
    }
    let mut from = 0;
    while let Some(off) = text[from..].find(lit) {
        let start = from + off;
        let end = start + lit.len();
        let before_ok = text[..start].chars().next_back().is_none_or(|c| !is_word(c));
        let after_ok = text[end..].chars().next().is_none_or(|c| !is_word(c));
        if before_ok && after_ok {
            return true;
        }
        // overlapping candidates: advance one character
        from = start + text[start..].chars().next().map_or(1, char::len_utf8);
    }
    false
}

/// `re.findall(r"[a-z0-9]{2,}", s)`.
fn tokens2(s: &str) -> Vec<&str> {
    s.split(|c: char| !(c.is_ascii_lowercase() || c.is_ascii_digit()))
        .filter(|t| t.len() >= 2)
        .collect()
}

/// `_SENT_SPLIT = (?<=[.!?])\s+|\n+` applied with `re.split`.
fn sentence_split(text: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut last = 0;
    let mut prev: Option<char> = None;
    let mut it = text.char_indices().peekable();
    while let Some((i, c)) = it.next() {
        let after_punct = prev.is_some_and(|p| matches!(p, '.' | '!' | '?'));
        let end = if after_punct && is_py_space(c) {
            let mut e = i + c.len_utf8();
            while let Some(&(j, d)) = it.peek() {
                if is_py_space(d) {
                    e = j + d.len_utf8();
                    it.next();
                } else {
                    break;
                }
            }
            Some(e)
        } else if c == '\n' {
            let mut e = i + 1;
            while let Some(&(j, d)) = it.peek() {
                if d == '\n' {
                    e = j + 1;
                    it.next();
                } else {
                    break;
                }
            }
            Some(e)
        } else {
            None
        };
        match end {
            Some(e) => {
                out.push(&text[last..i]);
                last = e;
                prev = text[..e].chars().next_back();
            }
            None => prev = Some(c),
        }
    }
    out.push(&text[last..]);
    out
}

fn collapse(s: &str) -> String {
    crate::text::norm_ws(s)
}

/// `_doc_sentences`: sentences of the group's source documents that match any predicate of `pats` (shortest first).
fn doc_sentences(
    g: &Group,
    pats: &[&dyn Fn(&str) -> bool],
    have: &BTreeSet<String>,
    per_doc: usize,
    source: &str,
) -> Vec<Evidence> {
    let Some(loader) = &g.loader else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for doc in &g.docs {
        // a group's documents are keys (`x`); a loader may know the file name (`x.md`)
        let Some(text) = loader
            .load(doc)
            .filter(|t| !t.is_empty())
            .or_else(|| loader.load(&format!("{doc}.md")).filter(|t| !t.is_empty()))
        else {
            continue;
        };
        let mut hits: Vec<String> = sentence_split(&text)
            .into_iter()
            .map(collapse)
            .filter(|x| {
                x.chars().count() >= 8 && !have.contains(x) && pats.iter().any(|p| p(&x.to_lowercase()))
            })
            .collect();
        hits.sort_by_dyn(|a, b| a.chars().count().cmp(&b.chars().count()).then_with(|| a.cmp(b)));
        for x in hits.into_iter().take(per_doc) {
            let mut x = x;
            if x.chars().count() > 320 {
                let low: Vec<char> = x.to_lowercase().chars().collect();
                let joined = g.keys.join(" ");
                let first = tokens2(&joined)
                    .iter()
                    .filter_map(|t| {
                        let tc: Vec<char> = t.chars().collect();
                        (0..low.len().saturating_sub(tc.len()).saturating_add(1))
                            .find(|&i| low[i..].starts_with(&tc))
                    })
                    .min()
                    .unwrap_or(0);
                let chars: Vec<char> = x.chars().collect();
                let a = first.saturating_sub(140).min(chars.len());
                let b = (first + 180).min(chars.len());
                x = chars[a..b].iter().collect();
            }
            out.push(Evidence {
                quote: x,
                doc: Some(doc.clone()),
                source: source.to_string(),
            });
        }
    }
    out
}

/// `_words_matcher(key)`: every word (two or more of a-z0-9, no determiner) of the key occurs as a whole word of the text.
fn words_matcher(key: &str) -> impl Fn(&str) -> bool + use<> {
    let words: Vec<String> = tokens2(key)
        .into_iter()
        .filter(|w| !DETERMINERS.contains(w))
        .map(str::to_string)
        .collect();
    move |text: &str| !words.is_empty() && words.iter().all(|w| word_search(w, text))
}

/// Quotes that CONTAIN the surface (or a variant of its group), shortest first, the second from another document if possible.
/// Order of preference: the records' own quotes; the nearest sentence of the source document; only when neither exists, record
/// text labelled `record text (surface not in quote)`.
#[must_use]
pub fn pick_evidence(g: &Group, k: usize) -> Vec<Evidence> {
    let has = |q: &str| {
        let t = key_of(q);
        g.keys.iter().any(|kk| word_search(kk, &t))
    };
    let mut cands: Vec<Evidence> = g
        .quotes
        .iter()
        .filter(|q| has(&q.quote))
        .map(|q| Evidence {
            quote: q.quote.clone(),
            doc: q.doc.clone(),
            source: "record".into(),
        })
        .collect();
    if cands.len() < k {
        let have: BTreeSet<String> = cands.iter().map(|c| c.quote.clone()).collect();
        let by_key: Vec<BoxedMatcher<'_>> = g
            .keys
            .iter()
            .map(|kk| Box::new(move |t: &str| word_search(kk, t)) as Box<dyn Fn(&str) -> bool>)
            .collect();
        let refs: Vec<&dyn Fn(&str) -> bool> = by_key.iter().map(AsRef::as_ref).collect();
        cands.extend(doc_sentences(g, &refs, &have, 2, "document"));
    }
    if cands.is_empty() {
        let ms: Vec<_> = g.keys.iter().map(|kk| words_matcher(kk)).collect();
        let refs: Vec<&dyn Fn(&str) -> bool> = ms.iter().map(|m| m as &dyn Fn(&str) -> bool).collect();
        cands = doc_sentences(g, &refs, &BTreeSet::new(), 2, "document words");
    }
    if cands.is_empty() {
        cands = g
            .quotes
            .iter()
            .map(|q| Evidence {
                quote: q.quote.clone(),
                doc: q.doc.clone(),
                source: NO_SURFACE.to_string(),
            })
            .collect();
    }
    let floor = g.keys.iter().map(|kk| kk.chars().count()).max().unwrap_or(0) + 12;
    cands.sort_by_dyn(|a, b| {
        let (la, lb) = (a.quote.chars().count(), b.quote.chars().count());
        ((la < floor), la, &a.quote).cmp(&((lb < floor), lb, &b.quote))
    });
    let mut out: Vec<Evidence> = Vec::new();
    let mut seen: BTreeSet<String> = BTreeSet::new();
    for q in &cands {
        if seen.contains(&q.quote) {
            continue;
        }
        if out.len() == 1
            && q.doc == out[0].doc
            && cands
                .iter()
                .any(|x| x.doc != out[0].doc && !seen.contains(&x.quote))
        {
            continue;
        }
        out.push(q.clone());
        seen.insert(q.quote.clone());
        if out.len() >= k {
            break;
        }
    }
    out
}

/// `  [doc, how it was found]` after an evidence quote (empty when there is nothing to say).
#[must_use]
pub fn evidence_label(q: &Evidence) -> String {
    let mut bits: Vec<&str> = q.doc.as_deref().filter(|d| !d.is_empty()).into_iter().collect();
    match q.source.as_str() {
        "document" => bits.push("document text"),
        "document words" => bits.push("document text, all words of the surface"),
        s if s == NO_SURFACE => bits.push(NO_SURFACE),
        _ => {}
    }
    if bits.is_empty() {
        String::new()
    } else {
        format!("  [{}]", bits.join(", "))
    }
}

/// Top entity suggestions for the whole group (best score per entity over all members); people first for person-like groups.
#[allow(clippy::too_many_lines)]
pub fn suggest(store: &dyn Store, st: &State, g: &Group, top: usize) -> Result<Vec<Sugg>> {
    if let Some(v) = g.sugg.get() {
        return Ok(v.iter().take(top).cloned().collect());
    }
    let tg = (g.type_guess != "unknown").then_some(g.type_guess.as_str());
    let key_of_s = |p: &Sugg| {
        p.entity_id
            .clone()
            .unwrap_or_else(|| format!("~{}", p.ext_id.clone().unwrap_or_else(|| "None".into())))
    };
    let mut best: Vec<(String, Sugg)> = Vec::new();
    for m in &g.members {
        let proposals: Vec<Sugg> = propose_in(m, &st.idx, tg, 3)
            .into_iter()
            .map(|p| Sugg {
                entity_id: Some(p.entity_id),
                score: p.score,
                band: p.band.to_string(),
                reasons: p.reasons,
                via: Some(m.clone()),
                ..Sugg::default()
            })
            .collect();
        for cand in proposals {
            let key = key_of_s(&cand);
            match best.iter_mut().find(|(k, _)| *k == key) {
                None => best.push((key, cand)),
                Some((_, cur)) if cand.score > cur.score => *cur = cand,
                Some(_) => {}
            }
        }
    }
    let mut out: Vec<Sugg> = best.into_iter().map(|(_, s)| s).collect();
    out.sort_by_dyn(|a, b| {
        b.score
            .total_cmp(&a.score)
            .then_with(|| key_of_s(a).cmp(&key_of_s(b)))
    });
    let defs = store.entity_definitions()?;
    for p in &mut out {
        let Some(eid) = p.entity_id.clone() else {
            p.definition = None;
            continue;
        };
        if let Some(i) = st.idx.position(&eid) {
            p.ty = Some(st.idx.entities[i].type_id.clone());
            p.name = Some(st.idx.entities[i].name.clone());
        }
        p.definition = defs.get(&eid).cloned();
    }
    if g.person.like && !g.person_cands.is_empty() {
        let lead: Vec<Sugg> = g
            .person_cands
            .iter()
            .map(|c| {
                let mut c = c.clone();
                c.definition = c.entity_id.as_ref().and_then(|e| defs.get(e).cloned());
                c
            })
            .collect();
        let have: BTreeSet<Option<String>> = lead.iter().map(|c| c.entity_id.clone()).collect();
        let rest = out
            .into_iter()
            .filter(|p| !have.contains(&p.entity_id) && p.ty.as_deref() == Some("Person"));
        out = lead.into_iter().chain(rest).collect();
    }
    out.truncate(3);
    let _ = g.sugg.set(out.clone());
    Ok(out.into_iter().take(top).collect())
}
