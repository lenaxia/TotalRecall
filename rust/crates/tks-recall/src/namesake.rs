//! name-match NM-1: a first name alone names a person only when it is theirs.
//!
//! DN-3 keeps, for a question about nothing but a person, the rows of the documents that name them (`person::docs_naming`). A person's
//! forms held their first name, so a row that wrote only `Brannoc` named every Brannoc: a question about one person kept the rows of
//! their namesake (dd-noise CHANGED-ROWS). Now a person's forms are split into STRONG forms (surname, login, id, every token of a name of two or more
//! words but its first) and WEAK forms (the first word of a name of two or more words, the entity's name or a sender header's first
//! name, and the short form of it the question used, `Doug` for `Douglas`; DECISIONS NM-1). A
//! strong form names the person as before. A weak form, written capitalised, names them in a document only when
//! * the document's own rows (text, quote, owner, sender, title) name the person by a strong form (their 1:1, their DM, their thread), or
//! * no other registry person has that first name ([`NAMESAKES_OP`]), and the document names none of the other known people who have
//!   it (a registry person, or a sender known only by the header: `Tull, Brannoc`) by a strong form.
//!
//! A question that names the person by a weak form only (`what did Brannoc say`) keeps today's behaviour: every capitalised use counts.

use super::{Run, cues, s, stem, toks};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use tks_core::SortDyn;

/// A store row's string cell (empty when absent).
fn cell<'a>(r: &'a serde_json::Map<String, Value>, k: &str) -> &'a str {
    r.get(k).and_then(Value::as_str).unwrap_or("")
}

/// The pseudo-operation of the known people who share a first name (name-match NM-1; not an operation of the dispatcher).
pub const NAMESAKES_OP: &str = "recall.namesakes";
/// At most this many first names per request.
const FIRSTS_MAX: usize = 4;

/// Another known person who has one of the asked person's first names: their identity keys and their strong forms.
#[derive(Debug, Clone, Default)]
pub(crate) struct Other {
    /// entity id, sender surfaces and `first last` name keys
    pub keys: HashSet<String>,
    /// lower-case stems of their surname, login and id
    pub strong: HashSet<String>,
    /// their sender surfaces as written
    pub senders: Vec<String>,
    /// a registry person (else a sender known only by the header)
    pub registry: bool,
}

/// A person's name as the namesake test reads it.
#[derive(Debug, Clone, Default)]
pub(crate) struct Names {
    /// the first-name forms (the first word of a name of two or more words, the question's short form of it)
    pub weak: HashSet<String>,
    /// the person's identity keys (id, sender surfaces, `first last` keys), to tell them from the others
    pub keys: HashSet<String>,
    /// per weak form: the other known people who have it
    pub others: HashMap<String, Vec<Other>>,
    /// the question named the person by weak forms only (`what did Brannoc say`): every use of a weak form counts
    pub bare: bool,
}

/// Whether `text` writes `word` (lower case) as a name: capitalised, as a whole word. A first name that is also a common word (a stop
/// word such as `Will`, or a word the same text also writes in lower case, `Mark ... mark it done`) must not open a sentence.
pub(crate) fn written_as_name(text: &str, word: &str) -> bool {
    let chars: Vec<char> = text.chars().collect();
    let w: Vec<char> = word.chars().collect();
    if w.is_empty() || chars.len() < w.len() {
        return false;
    }
    let common = cues().stop.contains(word) || lower_word_in(&chars, &w);
    let mut i = 0;
    while i + w.len() <= chars.len() {
        let before_ok = i == 0 || !chars[i - 1].is_alphanumeric();
        let after_ok = i + w.len() == chars.len() || !chars[i + w.len()].is_alphanumeric();
        if before_ok
            && after_ok
            && chars[i].is_uppercase()
            && chars[i..i + w.len()]
                .iter()
                .zip(&w)
                .all(|(a, b)| a.to_lowercase().eq(b.to_lowercase()))
        {
            if !common {
                return true;
            }
            // a sentence start: the text's start, or a `.`, `!`, `?`, `:` or a line break before it (spaces skipped)
            let mut j = i;
            while j > 0 && chars[j - 1] == ' ' {
                j -= 1;
            }
            if !(j == 0 || matches!(chars[j - 1], '.' | '!' | '?' | ':' | '\n' | '|' | '-' | '*')) {
                return true;
            }
        }
        i += 1;
    }
    false
}

/// Whether `chars` holds the lower-case word `w` written in lower case, as a whole word.
fn lower_word_in(chars: &[char], w: &[char]) -> bool {
    (0..=chars.len() - w.len()).any(|i| {
        (i == 0 || !chars[i - 1].is_alphanumeric())
            && (i + w.len() == chars.len() || !chars[i + w.len()].is_alphanumeric())
            && chars[i..i + w.len()] == *w
    })
}

/// Reads [`NAMESAKES_OP`] for the people's weak forms and fills `others` (the people who share each one). One read for all of them.
pub(crate) fn fill(run: &mut Run<'_>, names: &mut [Names]) {
    let mut firsts: Vec<String> = names
        .iter()
        .filter(|n| !n.bare)
        .flat_map(|n| n.weak.iter().cloned())
        .collect();
    firsts.sort_dyn();
    firsts.dedup();
    firsts.truncate(FIRSTS_MAX);
    if firsts.is_empty() {
        return;
    }
    let r = run.call(NAMESAKES_OP, json!({"firsts": firsts}));
    for row in r.get("rows").and_then(Value::as_array).into_iter().flatten() {
        let f = s(row, "first").to_string();
        let mut o = Other {
            registry: !s(row, "id").starts_with('~'),
            ..Other::default()
        };
        for k in ["id", "key"] {
            if !s(row, k).is_empty() {
                o.keys.insert(s(row, k).to_lowercase());
            }
        }
        for x in row.get("senders").and_then(Value::as_array).into_iter().flatten() {
            if let Some(x) = x.as_str() {
                o.keys.insert(x.to_lowercase());
                o.keys.insert(crate::names::key(x));
                o.senders.push(x.to_string());
            }
        }
        for x in row.get("strong").and_then(Value::as_array).into_iter().flatten() {
            if let Some(x) = x.as_str() {
                o.strong.insert(stem(x));
            }
        }
        for n in names.iter_mut() {
            if n.bare || !n.weak.contains(&f) || o.keys.iter().any(|k| n.keys.contains(k)) {
                continue;
            }
            n.others.entry(f.clone()).or_default().push(o.clone());
        }
    }
}

/// The words of a row's fields that name people, lower-case stems, and the raw text of those fields.
pub(crate) fn row_words(r: &Value) -> (HashSet<String>, String) {
    let mut words: HashSet<String> = HashSet::new();
    let mut raw = String::new();
    for k in [
        "text",
        "quote",
        "subject",
        "object",
        "subject_surface",
        "owner_surface",
        "stated_by",
        "doc_title",
        "title",
    ] {
        let v = s(r, k);
        // a title's `1:1 jdoe/cwren` is two logins
        for w in toks(v) {
            words.extend(w.split(['/', '@']).filter(|x| !x.is_empty()).map(stem));
            words.insert(stem(&w));
        }
        raw.push_str(v);
        raw.push('\n');
    }
    (words, raw)
}

/// Whether a row names another known person (`o`) by a strong form or as its sender.
pub(crate) fn names_other(words: &HashSet<String>, r: &Value, o: &Other) -> bool {
    o.strong.iter().any(|f| words.contains(f)) || o.senders.iter().any(|x| x == s(r, "stated_by"))
}

/// The namesake read source: for each first name of `firsts` (lower case, at most 4), every known person who has it: a registry person
/// whose name's first word, or a one-word alias, or the first word of an alias of two or more words, is it (or its long form: `dug`
/// for `Dugald`), and every sender surface of two or more words (no digits, `-` or `_`) whose first name is it. A sender whose surface
/// resolves to a registry person is that person. Rows: `{first, id, key, senders, strong}` (`strong`: the surname, login and id
/// words, lower case).
///
/// # Errors
/// `INVALID_REQUEST` without first names; a store error as `INTERNAL`.
pub fn namesakes(tks: &tks_sdk::Tks, req: &Value) -> Result<Value, tks_sdk::TksError> {
    use tks_core::ErrorCode;
    use tks_store::Store as _;
    let firsts: Vec<String> = req
        .get("firsts")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(|f| f.trim().to_lowercase())
        .filter(|f| f.chars().count() >= 2)
        .take(FIRSTS_MAX)
        .collect();
    if firsts.is_empty() {
        return Err(tks_sdk::TksError::new(
            ErrorCode::InvalidRequest,
            "recall.namesakes: firsts are required",
        ));
    }
    let rows = tks
        .with_dispatcher(|d| -> tks_store::Result<Vec<Value>> {
            let st = &d.tks.store;
            let mut people: Vec<Registered> = Vec::new();
            if st.has_table("entities")? {
                let mut al: HashMap<String, Vec<String>> = HashMap::new();
                if st.has_table("entity_aliases")? {
                    for r in st.query(
                        "SELECT entity_id, alias FROM entity_aliases ORDER BY entity_id, alias",
                        &[],
                    )? {
                        al.entry(cell(&r, "entity_id").to_string())
                            .or_default()
                            .push(cell(&r, "alias").to_string());
                    }
                }
                for r in st.query(
                    "SELECT entity_id, name FROM entities WHERE type_id = 'Person' ORDER BY entity_id",
                    &[],
                )? {
                    let id = cell(&r, "entity_id").to_string();
                    let aliases = al.remove(&id).unwrap_or_default();
                    people.push(Registered {
                        id,
                        name: cell(&r, "name").to_string(),
                        aliases,
                    });
                }
            }
            let mut senders: Vec<(String, Option<String>)> = Vec::new();
            if st.has_table("commitments")? && st.has_column("commitments", "stated_by")? {
                for r in st.query(
                    "SELECT DISTINCT stated_by AS s FROM commitments WHERE stated_by IS NOT NULL AND stated_by <> '' ORDER BY stated_by",
                    &[],
                )? {
                    let sf = cell(&r, "s").to_string();
                    // only a person-like header of two or more words can share a first name; resolve only those
                    if sender_key(&sf).is_some_and(|k| firsts.iter().any(|f| crate::names::short_form(f, k.split(' ').next().unwrap_or("")))) {
                        let eid = st.resolve_entity(&sf)?;
                        senders.push((sf, eid));
                    }
                }
            }
            Ok(firsts
                .iter()
                .flat_map(|f| known_with_first(f, &people, &senders))
                .collect())
        })?
        .map_err(|e| tks_sdk::TksError::new(ErrorCode::Internal, format!("recall.namesakes: {e}")))?;
    Ok(json!({"rows": rows}))
}

/// A registry person: id, name, aliases.
pub(crate) struct Registered {
    pub id: String,
    pub name: String,
    pub aliases: Vec<String>,
}

/// One known person of [`known_with_first`] while it is assembled.
struct Found {
    id: String,
    key: String,
    senders: Vec<String>,
    strong: HashSet<String>,
}

/// The `first last` key of a person-like sender header (two or more words, no digits, `-` or `_`), else `None`.
fn sender_key(sf: &str) -> Option<String> {
    if crate::names::is_machine(sf) {
        return None;
    }
    let k = crate::names::key(sf);
    (k.split(' ').count() >= 2).then_some(k)
}

/// The rows of [`namesakes`] for one first name `f`: the registry people who have it (name, alias), then the senders (`(surface, the
/// entity it resolves to)`) who have it, a sender of a registry person joining that person.
pub(crate) fn known_with_first(
    f: &str,
    people: &[Registered],
    senders: &[(String, Option<String>)],
) -> Vec<Value> {
    let mut found: Vec<Found> = Vec::new();
    for p in people {
        let nt = toks(&p.name);
        let holds = (nt.len() >= 2 && crate::names::short_form(f, &nt[0]))
            || p.aliases.iter().any(|a| {
                let at = toks(a);
                a.chars().next().is_some_and(char::is_uppercase)
                    && !at.is_empty()
                    && crate::names::short_form(f, &at[0])
            });
        if !holds {
            continue;
        }
        let mut strong: HashSet<String> = toks(&p.id).into_iter().collect();
        strong.extend(nt.iter().skip(1).cloned());
        for a in &p.aliases {
            let at = toks(a);
            if at.len() >= 2 {
                strong.extend(at.iter().skip(1).cloned());
            } else if a.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
                && a.chars().count() >= 4
            {
                strong.extend(at);
            }
        }
        strong.retain(|w| w.chars().count() >= 3 && !cues().stop.contains(w) && w != f);
        found.push(Found {
            id: p.id.clone(),
            key: crate::names::key(&p.name),
            senders: Vec::new(),
            strong,
        });
    }
    for (sf, eid) in senders {
        let Some(k) = sender_key(sf) else { continue };
        let kt: Vec<&str> = k.split(' ').collect();
        if !crate::names::short_form(f, kt[0]) {
            continue;
        }
        let slot = found
            .iter_mut()
            .find(|x| eid.as_deref().is_some_and(|e| e == x.id) || (eid.is_none() && x.key == k));
        if let Some(x) = slot {
            x.senders.push(sf.clone());
        } else {
            let strong: HashSet<String> = kt[1..]
                .iter()
                .map(|w| (*w).to_string())
                .filter(|w| w.chars().count() >= 3 && !cues().stop.contains(w))
                .collect();
            found.push(Found {
                id: eid.clone().unwrap_or_else(|| format!("~{k}")),
                key: k,
                senders: vec![sf.clone()],
                strong,
            });
        }
    }
    found
        .into_iter()
        .map(|x| {
            let mut strong: Vec<String> = x.strong.into_iter().collect();
            strong.sort_dyn();
            json!({"first": f, "id": x.id, "key": x.key, "senders": x.senders, "strong": strong})
        })
        .collect()
}
