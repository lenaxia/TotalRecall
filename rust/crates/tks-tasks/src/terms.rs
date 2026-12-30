//! `tks/passes_terms.py`: term validation, the rolling terms and the `term_evidence` table.

use crate::config::{DEFINITION_FORMS, TERM_KINDS};
use crate::util::{py_strip, str_field_errors};
use serde_json::{Map, Value, json};
use tks_candidates::normalize;
use tks_chunker::norm_ws;
use tks_core::Error;
use tks_core::pyval::truthy;
use tks_ontology::show;
use tks_store::Store;
use tks_textnorm::quote_in_text;

/// `term_norm(surface)`: the normalised surface, else the stripped lower-case text.
#[must_use]
pub fn term_norm(surface: &str) -> String {
    let n = normalize(surface);
    if n.is_empty() {
        py_strip(surface).to_lowercase()
    } else {
        n
    }
}

/// True when `term` occurs in `text` as whole words (case, punctuation and spacing insensitive).
#[must_use]
pub fn contains_term(text: &str, term: &str) -> bool {
    let nt = term_norm(term);
    !nt.is_empty() && format!(" {} ", normalize(text)).contains(&format!(" {nt} "))
}

/// `phrase` occurs in `text` after normalisation (substring, not whole words).
#[must_use]
pub fn contains_text(text: &str, phrase: &str) -> bool {
    let p = normalize(phrase);
    !p.is_empty() && normalize(text).contains(&p)
}

fn text_of(raw: &Map<String, Value>, k: &str) -> String {
    raw.get(k).and_then(Value::as_str).unwrap_or_default().to_string()
}

fn none_if_empty(s: String) -> Option<String> {
    if s.is_empty() { None } else { Some(s) }
}

/// `validate_term(raw, text, label)` -> `(clean term | None, errors)`. `text` is what quotes are verified against.
#[must_use]
pub fn validate_term(raw: &Value, text: &str, label: &str) -> (Option<Value>, Vec<String>) {
    let Some(raw) = raw.as_object() else {
        return (None, vec![format!("{label}: not an object")]);
    };
    let wrong = str_field_errors(
        raw,
        &[
            "term",
            "kind_guess",
            "definition_form",
            "definition",
            "quote",
            "expansion",
        ],
        label,
    );
    if !wrong.is_empty() {
        return (None, wrong);
    }
    let mut errs: Vec<String> = Vec::new();
    let term = norm_ws(&text_of(raw, "term"));
    if term.is_empty() {
        errs.push(format!("{label}: `term` is empty"));
    }
    let kind = py_strip(&text_of(raw, "kind_guess"))
        .to_lowercase()
        .replace(' ', "_");
    if !TERM_KINDS.contains(&kind.as_str()) {
        errs.push(format!(
            "{label}: kind_guess {} must be one of {}",
            show(raw.get("kind_guess").unwrap_or(&Value::Null)),
            TERM_KINDS.join("|")
        ));
    }
    let form = py_strip(&text_of(raw, "definition_form")).to_lowercase();
    if !DEFINITION_FORMS.contains(&form.as_str()) {
        errs.push(format!(
            "{label} ({}): definition_form is REQUIRED and must be 'explicit' (the document's own words define the term) or \
             'inferred' (deduced from use), got {}",
            tks_ontology::py_repr(&term),
            show(raw.get("definition_form").unwrap_or(&Value::Null))
        ));
    }
    if !raw.contains_key("expansion") {
        errs.push(format!(
            "{label} ({}): `expansion` is REQUIRED (null unless the text spells the term out)",
            tks_ontology::py_repr(&term)
        ));
    }
    let definition = none_if_empty(norm_ws(&text_of(raw, "definition")));
    let quote = none_if_empty(norm_ws(&text_of(raw, "quote")));
    let expansion = none_if_empty(norm_ws(&text_of(raw, "expansion")));
    let tr = tks_ontology::py_repr(&term);
    match &quote {
        Some(q) if !quote_in_text(q, text) => errs.push(format!(
            "{label} ({tr}): quote is not verbatim in the text: {}",
            tks_ontology::py_repr(&crate::util::head_chars(q, 60))
        )),
        _ if form == "explicit" => {
            if definition.is_none() {
                errs.push(format!("{label} ({tr}): an explicit term needs a `definition`"));
            }
            match &quote {
                None => errs.push(format!(
                    "{label} ({tr}): an explicit definition needs a verbatim `quote`"
                )),
                Some(q) if !contains_term(q, &term) => {
                    errs.push(format!(
                        "{label} ({tr}): the quote of an explicit definition must contain the term itself"
                    ));
                }
                Some(_) => {}
            }
        }
        _ => {}
    }
    if let Some(x) = &expansion
        && !contains_text(text, x)
    {
        errs.push(format!(
                "{label} ({tr}): expansion {} does not appear in the text; give null unless the text spells it out",
                tks_ontology::py_repr(x)
            ));
    }
    if !errs.is_empty() {
        return (None, errs);
    }
    (
        Some(
            json!({"term": term, "kind_guess": kind, "definition": definition, "definition_form": form, "expansion": expansion, "quote": quote}),
        ),
        Vec::new(),
    )
}

/// `add_term_evidence(store, doc, chunk, t)`: one idempotent row of `term_evidence`; true when it was new.
pub fn add_term_evidence(store: &dyn Store, doc: &str, chunk: &str, t: &Value) -> Result<bool, Error> {
    let text = |k: &str| t.get(k).and_then(Value::as_str).map(str::to_string);
    let term = text("term").unwrap_or_default();
    let opt = |s: Option<String>| s.map_or(Value::Null, Value::String);
    let sql = store.dialect().insert_ignore(
        "term_evidence",
        &[
            "term_norm",
            "term_surface",
            "kind_guess",
            "definition",
            "quote",
            "doc",
            "chunk",
            "definition_form",
            "expansion",
        ],
    );
    let n = store.execute(
        &sql,
        &[
            json!(term_norm(&term)),
            json!(term),
            opt(text("kind_guess")),
            json!(text("definition").filter(|s| !s.is_empty()).unwrap_or_default()),
            json!(text("quote").filter(|s| !s.is_empty()).unwrap_or_default()),
            json!(doc),
            json!(chunk),
            opt(text("definition_form")),
            opt(text("expansion")),
        ],
    )?;
    Ok(n > 0)
}

// ---------------------------------------------------------------------------------------------------------------------
// rolling terms
// ---------------------------------------------------------------------------------------------------------------------

fn tokens(s: &str) -> std::collections::BTreeSet<String> {
    normalize(s)
        .split(' ')
        .filter(|t| !t.is_empty())
        .map(str::to_string)
        .collect()
}

fn same_definition(a: &str, b: &str) -> bool {
    let (ta, tb) = (tokens(a), tokens(b));
    if ta.is_empty() || tb.is_empty() {
        return true;
    }
    let inter = ta.intersection(&tb).count();
    let union = ta.union(&tb).count();
    f64::from(u32::try_from(inter).unwrap_or(u32::MAX)) / f64::from(u32::try_from(union).unwrap_or(u32::MAX))
        >= 0.8
}

fn text_field(v: &Value, k: &str) -> Option<String> {
    v.get(k)
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

/// `merge_term`: merge one validated term into the rolling-terms dict (keyed by normalised surface). The FIRST definition is
/// kept; a later one that differs materially is stored as an alternate.
pub fn merge_term(terms: &mut Map<String, Value>, t: &Value, chunk: &str, origin: &str) {
    let surface = t
        .get("term")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let key = term_norm(&surface);
    let kind = t.get("kind_guess").cloned().unwrap_or(Value::Null);
    let e = terms.entry(key).or_insert_with(|| {
        json!({
            "term": surface, "surfaces": [surface], "kind_guess": kind, "definition": null, "definition_form": null,
            "expansion": null, "quote": null, "alternates": [], "first_chunk": chunk, "last_chunk": chunk, "seen": [chunk],
            "origin": origin,
        })
    });
    let Some(m) = e.as_object_mut() else {
        return;
    };
    let push_unique = |m: &mut Map<String, Value>, k: &str, v: &str| {
        if let Some(a) = m.get_mut(k).and_then(Value::as_array_mut)
            && !a.iter().any(|x| x.as_str() == Some(v))
        {
            a.push(json!(v));
        }
    };
    push_unique(m, "surfaces", &surface);
    if m.get("kind_guess").and_then(Value::as_str) == Some("unknown")
        && t.get("kind_guess").and_then(Value::as_str) != Some("unknown")
    {
        m.insert("kind_guess".into(), kind);
    }
    push_unique(m, "seen", chunk);
    m.insert("last_chunk".into(), json!(chunk));
    if let Some(x) = text_field(t, "expansion")
        && !m.get("expansion").is_some_and(truthy)
    {
        m.insert("expansion".into(), json!(x));
    }
    if let Some(def) = text_field(t, "definition") {
        let have = m
            .get("definition")
            .and_then(Value::as_str)
            .filter(|d| !d.is_empty())
            .map(str::to_string);
        match have {
            None => {
                m.insert("definition".into(), json!(def));
                m.insert(
                    "definition_form".into(),
                    t.get("definition_form").cloned().unwrap_or(Value::Null),
                );
                m.insert("quote".into(), t.get("quote").cloned().unwrap_or(Value::Null));
            }
            Some(first) => {
                let alts: Vec<Value> = m
                    .get("alternates")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default();
                let seen_alt = alts.iter().any(|a| {
                    same_definition(
                        a.get("definition").and_then(Value::as_str).unwrap_or_default(),
                        &def,
                    )
                });
                if !same_definition(&first, &def) && !seen_alt {
                    let mut alts = alts;
                    alts.push(json!({
                        "definition": def, "definition_form": t.get("definition_form").cloned().unwrap_or(Value::Null),
                        "expansion": t.get("expansion").cloned().unwrap_or(Value::Null), "chunk": chunk,
                        "quote": t.get("quote").cloned().unwrap_or(Value::Null),
                    }));
                    m.insert("alternates".into(), Value::Array(alts));
                }
            }
        }
    } else if !m.get("definition_form").is_some_and(truthy) {
        m.insert(
            "definition_form".into(),
            t.get("definition_form").cloned().unwrap_or(Value::Null),
        );
    }
}

/// `touch_terms`: record that known terms occur in this chunk (drives recency / frequency ranking).
pub fn touch_terms(terms: &mut Map<String, Value>, chunk_id: &str, chunk_text: &str) {
    let nx = format!(" {} ", normalize(chunk_text));
    for (key, e) in terms.iter_mut() {
        if !key.is_empty()
            && nx.contains(&format!(" {key} "))
            && let Some(m) = e.as_object_mut()
        {
            if let Some(a) = m.get_mut("seen").and_then(Value::as_array_mut)
                && !a.iter().any(|x| x.as_str() == Some(chunk_id))
            {
                a.push(json!(chunk_id));
            }
            m.insert("last_chunk".into(), json!(chunk_id));
        }
    }
}
