//! AQ-1 (blind audit #10 W10K-27 / W10N-20, "the question says the acronym, the rows say the name"): a question that writes an acronym
//! (`QVX`) is answered by rows that write its expansion (`Quorum Vault Exchange`), and the mapping from one to the other is only in
//! the extractor's term definitions (`term_evidence.expansion`, which the extractor fills only when the text spells the term out) or
//! the registry (an entity named or aliased by the acronym whose other name spells it).
//!
//! The question side ([`expand_terms`]): an acronym of the question (2 to 6 capital letters as written, not a stop word, in a
//! question that is not written in capitals) with ONE known expansion is a synonym of it: the acronym's term is held by a row that
//! holds the acronym or every content word of the expansion (the folded-compound form `acronym|part+part`, [`crate::holds`]), with
//! the acronym's own weight. One search brings the rows that write every word of the expansion and not the acronym (with the
//! question's rarest other word when they hold it), which no search for the acronym reaches. No term is added, so the other words
//! of the question keep their weights, and no row is required to hold the expansion. Measured on the audit dev sets (DECISIONS
//! AQ-1): appending the expansion to the question as text lost key quotes on every set (its words crowd out the question's own); the
//! same search without the filter (rows that also write the acronym) lost key quotes on page 1; the filtered rows as reached rows
//! (R5-1) or a second look into the documents that write only the expansion gained nothing.
//!
//! The expansion ([`pick`]): the expansions written for the acronym, grouped by their content words' stems; a group's support is the
//! distinct documents that write it, and a registry name counts [`ALIAS_SUPPORT`]. The best group is taken when its support is at
//! least [`MIN_SUPPORT`] and at least [`DOMINANCE`] times the next group's; else (one document only, or two expansions about as
//! well supported) the acronym is left as written. No acronym is named in code.

use super::{Run, cues, s, stem, toks};
use serde_json::{Value, json};
use tks_core::ErrorCode;
use tks_core::SortDyn;
use tks_sdk::{Tks, TksError};
use tks_store::Store as _;

/// The read source of the acronyms' written expansions (not an operation of the dispatcher).
pub const ACRONYMS_OP: &str = "recall.acronyms";
/// At most this many acronyms of a question are looked up.
pub(crate) const ACRONYMS_MAX: usize = 3;
/// The least support an expansion needs (distinct documents; a registry name counts [`ALIAS_SUPPORT`]).
pub(crate) const MIN_SUPPORT: usize = 2;
/// What a registry name (an entity named or aliased by the acronym) counts as support.
pub(crate) const ALIAS_SUPPORT: usize = 2;
/// The best expansion must have at least this many times the support of the next one.
pub(crate) const DOMINANCE: usize = 2;
const ROWS_MAX: usize = 200;

fn store_err(e: impl std::fmt::Display) -> TksError {
    TksError::new(ErrorCode::Internal, format!("{ACRONYMS_OP}: {e}"))
}

/// The written expansions of `acronyms` (as written, 2 to 6 letters, at most [`ACRONYMS_MAX`]): `{rows: [{acronym, expansion,
/// doc}], names: [{acronym, name, entity}]}`. Rows: the term definitions of documents dated on or before `until` whose term is the
/// acronym and whose expansion is set; names: the other names (entity name or alias, two words or more) of the entities named or
/// aliased by the acronym.
///
/// # Errors
/// `INVALID_REQUEST` without acronyms; a store error as `INTERNAL`.
pub fn acronyms(tks: &Tks, req: &Value) -> Result<Value, TksError> {
    let acrs: Vec<String> = req
        .get("acronyms")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .filter(|a| is_acronym(a))
        .take(ACRONYMS_MAX)
        .map(str::to_string)
        .collect();
    if acrs.is_empty() {
        return Err(TksError::new(
            ErrorCode::InvalidRequest,
            "recall.acronyms: acronyms are required",
        ));
    }
    let until = req.get("until").and_then(Value::as_str).unwrap_or("9999-12-31");
    let until = until.get(..10).unwrap_or(until).to_string();
    let q = |sql: &str, p: &[Value]| {
        tks.with_dispatcher(|d| d.tks.store.query(sql, p))?
            .map_err(store_err)
    };
    let mut rows = Vec::new();
    let mut names = Vec::new();
    for a in &acrs {
        let te = q(
            &format!(
                "SELECT t.expansion, t.doc FROM term_evidence t JOIN documents d ON d.doc_id = t.doc JOIN document_revisions r ON \
                 r.doc_id = d.doc_id AND r.revision = d.current_revision WHERE t.term_norm = ?1 AND coalesce(t.expansion, '') != '' \
                 AND coalesce(r.anchor_date, '') <= ?2 ORDER BY t.doc, t.expansion LIMIT {ROWS_MAX}"
            ),
            &[json!(a.to_lowercase()), json!(until)],
        )?;
        for r in te {
            rows.push(
                json!({"acronym": a, "expansion": r.get("expansion").cloned().unwrap_or(Value::Null),
                             "doc": r.get("doc").cloned().unwrap_or(Value::Null)}),
            );
        }
        let ent = q(
            "SELECT e.entity_id, e.name AS name FROM entities e WHERE e.name = ?1 OR e.entity_id IN (SELECT entity_id FROM \
             entity_aliases WHERE alias = ?1) UNION SELECT a.entity_id, a.alias AS name FROM entity_aliases a WHERE a.entity_id IN \
             (SELECT entity_id FROM entities WHERE name = ?1 UNION SELECT entity_id FROM entity_aliases WHERE alias = ?1) \
             ORDER BY 1, 2 LIMIT 40",
            &[json!(a)],
        )?;
        for r in ent {
            let n = r.get("name").and_then(Value::as_str).unwrap_or("");
            if n != a && n.split_whitespace().count() >= 2 {
                names.push(json!({"acronym": a, "name": n, "entity": r.get("entity_id").cloned().unwrap_or(Value::Null)}));
            }
        }
    }
    Ok(json!({"rows": rows, "names": names}))
}

/// 2 to 6 ASCII capital letters, nothing else.
pub(crate) fn is_acronym(w: &str) -> bool {
    (2..=6).contains(&w.len()) && w.bytes().all(|b| b.is_ascii_uppercase())
}

/// The acronyms a question writes (first occurrence first, at most [`ACRONYMS_MAX`]): words of 2 to 6 capital letters that are not
/// a stop word in lower case. None when the question is written in capitals (most of its words have no small letter).
pub(crate) fn in_question(q: &str) -> Vec<String> {
    let words: Vec<&str> = q
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|w| w.chars().any(|c| c.is_ascii_alphabetic()))
        .collect();
    let small = words
        .iter()
        .filter(|w| w.chars().any(|c| c.is_ascii_lowercase()))
        .count();
    if small * 2 <= words.len() {
        return Vec::new();
    }
    let stop = &cues().stop;
    let mut out: Vec<String> = Vec::new();
    for w in words {
        if is_acronym(w) && !stop.contains(&w.to_lowercase()) && !out.iter().any(|x| x == w) {
            out.push(w.to_string());
        }
    }
    out.truncate(ACRONYMS_MAX);
    out
}

/// The content words of an expansion, lower case (stop words and one-letter words left out).
pub(crate) fn content(exp: &str) -> Vec<String> {
    let stop = &cues().stop;
    toks(exp)
        .into_iter()
        .filter(|w| w.chars().count() >= 2 && !stop.contains(w))
        .collect()
}

/// The one expansion of `acronym` (its content words, as most documents write them), from the term definitions' expansions `te`
/// ((expansion, doc)) and the registry's names `names`; `None` when it is not supported enough or not the only well supported one
/// (see the module doc). An expansion of fewer than two content words, one that does not start with the acronym's first letter, or
/// one that holds the acronym itself is no expansion.
pub(crate) fn pick(acronym: &str, te: &[(String, String)], names: &[String]) -> Option<Vec<String>> {
    struct Group {
        key: Vec<String>,
        docs: Vec<String>,
        named: bool,
        forms: Vec<(Vec<String>, usize)>,
    }
    let first = acronym.chars().next()?.to_ascii_lowercase();
    let low = acronym.to_lowercase();
    let usable = |w: &[String]| w.len() >= 2 && w[0].starts_with(first) && !w.contains(&low);
    let mut groups: Vec<Group> = Vec::new();
    let mut add = |words: Vec<String>, doc: Option<&str>| {
        let key: Vec<String> = words.iter().map(|w| stem(w)).collect();
        let i = groups.iter().position(|g| g.key == key).unwrap_or_else(|| {
            groups.push(Group {
                key,
                docs: Vec::new(),
                named: false,
                forms: Vec::new(),
            });
            groups.len() - 1
        });
        let g = &mut groups[i];
        match doc {
            Some(d) if !g.docs.iter().any(|x| x == d) => g.docs.push(d.to_string()),
            Some(_) => {}
            None => g.named = true,
        }
        if let Some(f) = g.forms.iter_mut().find(|f| f.0 == words) {
            f.1 += 1;
        } else {
            g.forms.push((words, 1));
        }
    };
    for (e, d) in te {
        let w = content(e);
        if usable(&w) {
            add(w, Some(d));
        }
    }
    for n in names {
        let w = content(n);
        if usable(&w) {
            add(w, None);
        }
    }
    let support = |g: &Group| g.docs.len() + if g.named { ALIAS_SUPPORT } else { 0 };
    let mut ranked: Vec<(usize, usize)> = groups.iter().enumerate().map(|(i, g)| (support(g), i)).collect();
    ranked.sort_by_dyn(|a, b| b.0.cmp(&a.0).then(groups[a.1].key.cmp(&groups[b.1].key)));
    let (best, i) = *ranked.first()?;
    let next = ranked.get(1).map_or(0, |x| x.0);
    if best < MIN_SUPPORT || best < DOMINANCE * next {
        return None;
    }
    let mut forms = std::mem::take(&mut groups[i].forms);
    forms.sort_by_dyn(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    forms.into_iter().next().map(|f| f.0)
}

/// An acronym taken and its expansion's content words.
pub(crate) type Expansion = (String, Vec<String>);

/// AQ-1, the question side (see the module doc): the terms with each acronym's term made a synonym of its expansion, and the
/// expansions taken ((acronym, content words)), in the question's order. The question's terms are unchanged when it writes no
/// acronym, when the read source is not served, when no acronym has one well supported expansion, or when the question already
/// writes every word of it.
pub(crate) fn expand_terms(
    run: &mut Run<'_>,
    question: &str,
    terms: Vec<(String, String)>,
) -> (Vec<(String, String)>, Vec<Expansion>) {
    let acrs: Vec<String> = in_question(question)
        .into_iter()
        .filter(|a| {
            let l = a.to_lowercase();
            terms.iter().any(|(w, _)| *w == l)
        })
        .collect();
    if acrs.is_empty() {
        return (terms, Vec::new());
    }
    let r = run.call(
        ACRONYMS_OP,
        json!({"acronyms": acrs, "until": run.base.get("until").cloned().unwrap_or(Value::Null)}),
    );
    if r.is_null() {
        return (terms, Vec::new());
    }
    let qstems: Vec<String> = toks(question).iter().map(|w| stem(w)).collect();
    let mut terms = terms;
    let mut taken = Vec::new();
    for a in acrs {
        let te: Vec<(String, String)> = r
            .get("rows")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter(|x| s(x, "acronym") == a)
            .map(|x| (s(x, "expansion").to_string(), s(x, "doc").to_string()))
            .collect();
        let names: Vec<String> = r
            .get("names")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter(|x| s(x, "acronym") == a)
            .map(|x| s(x, "name").to_string())
            .collect();
        let Some(words) = pick(&a, &te, &names) else {
            continue;
        };
        let parts: Vec<String> = words.iter().map(|w| stem(w)).collect();
        if parts.iter().all(|p| qstems.contains(p)) {
            continue;
        }
        let l = a.to_lowercase();
        if let Some(t) = terms.iter_mut().find(|(w, st)| *w == l && !st.contains('|')) {
            t.1 = format!("{}|{}", t.1, parts.join("+"));
            taken.push((a, words));
        }
    }
    (terms, taken)
}
