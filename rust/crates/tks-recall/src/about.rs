//! proj-link PL-2: the project documents ABOUT a service the question names. A document whose title says that it is a project of a
//! registered Service (`<service> <qualifier> Deprecation ...`, `<service> Migration Plan`, `The Launch of <service>`,
//! `<service>-<service> Translation Project Retrospective`) is evidence for that service even where its rows do not name it the way
//! the question does. The recall asks [`ABOUT_OP`] for them and brings a few of their rows, ranked below the direct hits (they get
//! no boost: only the rank fusion share of their own list). Derived when the recall reads, never stored; no model.
//!
//! The rules (all structural, no corpus word):
//! - the question names a Service when one of its forms (name or alias, not an all-lowercase alias without a digit, which is how
//!   speech-to-text variants are written) is a run of the question's words; words are runs of letters and digits, so a hyphenated
//!   compound (`<A>-<B>`) names both parts;
//! - a document's title is its `Subject:` / `Title:` header (first 12 lines), else its first Markdown heading (first 40 lines),
//!   without the reply, forward, meeting-summary and channel prefixes and leading `[...]` tags;
//! - the title is about the service when one of its forms starts within the title's first [`FORM_START`] words and a project noun
//!   ([`PROJECT_NOUNS`]) follows within [`NOUN_WITHIN`] words of it, or the title opens with `[The] <noun> of|for [the] <form>`.

use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::sync::Mutex;
use tks_core::ErrorCode;
use tks_sdk::{Tks, TksError};
use tks_store::Store as _;

/// The pseudo-operation of the project documents (not an operation of the dispatcher).
pub const ABOUT_OP: &str = "recall.about";
/// At most this many documents per question.
pub const ABOUT_DOCS: usize = 3;
/// A service form starts within the title's first this many words.
pub const FORM_START: usize = 3;
/// A project noun follows the form within this many words.
pub const NOUN_WITHIN: usize = 4;
/// How much of a document's text is read for its title.
const HEAD_CHARS: usize = 1200;

/// The nouns (and verb forms) that name a project of a service: its end, its move, its start, its review.
pub const PROJECT_NOUNS: [&str; 34] = [
    "deprecation",
    "deprecations",
    "deprecate",
    "deprecating",
    "migration",
    "migrations",
    "migrate",
    "migrating",
    "launch",
    "launches",
    "launching",
    "retrospective",
    "retro",
    "rollout",
    "cutover",
    "decommission",
    "decommissioning",
    "sunset",
    "sunsetting",
    "offboarding",
    "onboarding",
    "upgrade",
    "transition",
    "modernization",
    "modernisation",
    "replatform",
    "replatforming",
    "consolidation",
    "redesign",
    "rewrite",
    "buildout",
    "expansion",
    "project",
    "postmortem",
];

/// Lower-case runs of letters and digits.
#[must_use]
pub fn words(t: &str) -> Vec<String> {
    t.split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_lowercase)
        .collect()
}

/// Whether a registry form may name its entity in a question or a title (an all-lowercase alias without a digit is a heard variant).
#[must_use]
pub fn usable_form(f: &str) -> bool {
    let n = f.chars().filter(|c| c.is_alphanumeric()).count();
    n >= 2 && (f.chars().any(char::is_uppercase) || f.chars().any(|c| c.is_ascii_digit()))
}

fn position(hay: &[String], needle: &[String]) -> Option<usize> {
    if needle.is_empty() || needle.len() > hay.len() {
        return None;
    }
    (0..=hay.len() - needle.len()).find(|&i| hay[i..i + needle.len()] == *needle)
}

/// Whether the question's words hold one of the forms as a run.
#[must_use]
pub fn names(question: &str, forms: &[String]) -> bool {
    let q = words(question);
    forms
        .iter()
        .filter(|f| usable_form(f))
        .any(|f| position(&q, &words(f)).is_some())
}

/// The title of a document's text: its `Subject:` / `Title:` header, else its first Markdown heading; prefixes stripped.
#[must_use]
pub fn title_of(text: &str) -> String {
    let header = text.lines().take(12).find_map(|l| {
        let t = l.trim_start();
        let (k, v) = t.split_once(':')?;
        (k.eq_ignore_ascii_case("subject") || k.eq_ignore_ascii_case("title")).then(|| v.trim().to_string())
    });
    let raw = header.or_else(|| {
        text.lines().take(40).find_map(|l| {
            let t = l.trim_start_matches(' ');
            let h = t.trim_start_matches('#');
            (h.len() < t.len() && t.len() - h.len() <= 6 && h.starts_with(' '))
                .then(|| h.trim().trim_end_matches('#').trim().to_string())
        })
    });
    strip_prefixes(&raw.unwrap_or_default())
}

/// The title without leading `Re:` / `Fwd:` / `Meeting summary:` / `#channel:` prefixes and `[...]` tags.
#[must_use]
pub fn strip_prefixes(t: &str) -> String {
    let mut s = t.trim().to_string();
    loop {
        let low = s.to_lowercase();
        let next = if let Some(rest) = s.strip_prefix('[') {
            rest.split_once(']').map(|(_, r)| r.trim_start().to_string())
        } else if s.starts_with('#') && s.split_once(':').is_some_and(|(h, _)| !h.contains(' ')) {
            s.split_once(':').map(|(_, r)| r.trim_start().to_string())
        } else {
            ["re:", "fwd:", "fw:", "meeting summary:", "summary:", "notes:"]
                .iter()
                .find(|p| low.starts_with(*p))
                .map(|p| s[p.len()..].trim_start().to_string())
        };
        match next {
            Some(n) if n != s => s = n,
            _ => return s,
        }
    }
}

/// Whether a title is about the entity of `forms`: a form within the first [`FORM_START`] words and a project noun within
/// [`NOUN_WITHIN`] words after it, or `[The] <noun> of|for [the] <form>` at the start.
#[must_use]
pub fn title_about(title: &str, forms: &[String]) -> bool {
    let t = words(title);
    let noun = |w: &String| PROJECT_NOUNS.contains(&w.as_str());
    for f in forms.iter().filter(|f| usable_form(f)) {
        let fw = words(f);
        if let Some(p) = position(&t, &fw)
            && p < FORM_START
            && t.iter().skip(p + fw.len()).take(NOUN_WITHIN).any(noun)
        {
            return true;
        }
        let mut i = usize::from(t.first().is_some_and(|w| w == "the"));
        if t.get(i).is_some_and(noun) && t.get(i + 1).is_some_and(|w| w == "of" || w == "for") {
            i += 2;
            if t.get(i).is_some_and(|w| w == "the") {
                i += 1;
            }
            if t.len() >= i + fw.len() && t[i..i + fw.len()] == *fw {
                return true;
            }
        }
    }
    false
}

/// The registry Services with their usable forms, and every document's title with its date, newest first.
#[derive(Debug, Default)]
pub struct Titles {
    /// `(entity_id, forms)`: the name and the aliases, in registry order.
    pub services: Vec<(String, Vec<String>)>,
    /// `(doc_id, date, title)`, newest first (then the higher id), documents without a title left out.
    pub docs: Vec<(String, String, String)>,
}

/// The documents about a Service the question names, newest first, none dated after `until`, at most [`ABOUT_DOCS`]:
/// `[{doc_id, date, entity_id, title}]`.
#[must_use]
pub fn about_rows(question: &str, until: &str, t: &Titles) -> Vec<Value> {
    let named: Vec<&(String, Vec<String>)> = t.services.iter().filter(|(_, f)| names(question, f)).collect();
    let mut out: Vec<Value> = Vec::new();
    if named.is_empty() {
        return out;
    }
    let until = until.get(..10).unwrap_or(until);
    for (d, date, title) in &t.docs {
        if date.as_str() > until {
            continue;
        }
        if let Some((e, _)) = named.iter().find(|(_, f)| title_about(title, f)) {
            out.push(json!({"doc_id": d, "date": date, "entity_id": e, "title": title}));
            if out.len() >= ABOUT_DOCS {
                break;
            }
        }
    }
    out
}

fn load(tks: &Tks) -> Result<Titles, TksError> {
    let q = |sql: &str, params: &[Value]| {
        tks.with_dispatcher(|d| d.tks.store.query(sql, params))?
            .map_err(|e| TksError::new(ErrorCode::Internal, format!("recall.about: {e}")))
    };
    let g = |r: &tks_store::Row, k: &str| r.get(k).and_then(Value::as_str).unwrap_or("").to_string();
    let mut forms: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for r in q(
        "SELECT entity_id, name FROM entities WHERE type_id = 'Service' ORDER BY entity_id",
        &[],
    )? {
        forms.entry(g(&r, "entity_id")).or_default().push(g(&r, "name"));
    }
    for r in q(
        "SELECT a.entity_id, a.alias FROM entity_aliases a JOIN entities e ON e.entity_id = a.entity_id \
         WHERE e.type_id = 'Service' ORDER BY a.entity_id, a.alias",
        &[],
    )? {
        let (e, a) = (g(&r, "entity_id"), g(&r, "alias"));
        if a != e {
            forms.entry(e).or_default().push(a);
        }
    }
    let mut docs = Vec::new();
    for r in q(
        &format!(
            "SELECT d.doc_id, r.anchor_date, substr(r.text, 1, {HEAD_CHARS}) AS head FROM documents d JOIN document_revisions r \
             ON r.doc_id = d.doc_id AND r.revision = d.current_revision ORDER BY r.anchor_date DESC, d.doc_id DESC"
        ),
        &[],
    )? {
        let title = title_of(&g(&r, "head"));
        if !title.is_empty() {
            docs.push((g(&r, "doc_id"), g(&r, "anchor_date"), title));
        }
    }
    Ok(Titles {
        services: forms.into_iter().collect(),
        docs,
    })
}

static CACHE: crate::token_cache::Slot<Titles> = Mutex::new(None);

/// [`ABOUT_OP`]: `{question, until?}` -> `{rows: [{doc_id, date, entity_id, title}]}` ([`about_rows`]). The registry's Services
/// and the documents' titles are read once per process and read token.
///
/// # Errors
/// `INVALID_REQUEST` without a question; a store error as `INTERNAL`.
pub fn about(tks: &Tks, req: &Value) -> Result<Value, TksError> {
    let question = req.get("question").and_then(Value::as_str).unwrap_or("");
    if question.trim().is_empty() {
        return Err(TksError::new(
            ErrorCode::InvalidRequest,
            "recall.about: question is required",
        ));
    }
    let until = req.get("until").and_then(Value::as_str).unwrap_or("9999-12-31");
    let titles = crate::token_cache::per_token(&CACHE, tks, || load(tks))?;
    Ok(json!({"rows": about_rows(question, until, &titles)}))
}
