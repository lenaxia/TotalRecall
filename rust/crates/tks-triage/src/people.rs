//! PC-1 (pc-followups): ONE surface that names several existing people (`Mira / Sorin`, `Zeno, Mattias / Kell, Mira`, `Ana and Bo`,
//! `Ana & Bo`). Neither an alias (it keeps only one of them) nor a split (that needs one member per thing) can say it. The answer
//! `people:<id1>+<id2>[+...]` means "this surface refers to EACH of these existing people": the surface becomes an alias of every one
//! of them, so a mention of it is a mention of each, and a surface that names several entities resolves to NONE of them
//! ([`tks_store::Store::lookup_alias`]): a commitment whose owner text is that surface keeps the text with no entity bound, the owner
//! role the store already gives a group (`owner_composite`, D63), and each person's own forms then name it (the owner role on their
//! entity page and in their asks).

use regex::Regex;
use std::sync::LazyLock;
use tks_store::{Result, Store};

/// The answer prefix.
pub const PREFIX: &str = "people:";

/// Separators of a surface that names several people: ` / ` or `/`, `&` (spaced or not), the word `and`.
static SEP: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)\s*/\s*|\s*&\s*|\s+and\s+").unwrap_or_else(|_| unreachable!()));

/// The ids of `people:<id>+<id>...` (the part after the prefix): two or more distinct non-empty ids, in the order given; `None`
/// otherwise.
#[must_use]
pub fn parse_ids(rest: &str) -> Option<Vec<String>> {
    let mut ids: Vec<String> = Vec::new();
    for p in rest.split('+') {
        let p = p.trim();
        if p.is_empty() {
            return None;
        }
        if !ids.iter().any(|x| x == p) {
            ids.push(p.to_string());
        }
    }
    (ids.len() >= 2).then_some(ids)
}

/// `people:<id1>+<id2>...`.
#[must_use]
pub fn answer_of<S: AsRef<str>>(ids: &[S]) -> String {
    format!(
        "{PREFIX}{}",
        ids.iter().map(AsRef::as_ref).collect::<Vec<_>>().join("+")
    )
}

/// The parts of a surface split on the separators (each stripped of spaces, a leading `@` and edge commas), or `None` when it has no
/// separator or a part is empty.
#[must_use]
pub fn parts_of(surface: &str) -> Option<Vec<String>> {
    let s = surface.trim();
    if !SEP.is_match(s) {
        return None;
    }
    let mut out = Vec::new();
    for p in SEP.split(s) {
        let p = p
            .trim()
            .trim_start_matches('@')
            .trim_matches(|c: char| c == ',' || c.is_whitespace());
        if p.is_empty() {
            return None;
        }
        out.push(p.to_string());
    }
    (out.len() >= 2).then_some(out)
}

/// The registry Person one part names: its id when the part resolves to a Person entity, also written `Last, First`; else `None`.
///
/// # Errors
/// A store error.
pub fn person_of(store: &dyn Store, part: &str) -> Result<Option<String>> {
    let is_person = |e: &str| -> Result<bool> { Ok(store.entity_type(e)?.as_deref() == Some("Person")) };
    if let Some(e) = store.resolve_entity(part)?
        && is_person(&e)?
    {
        return Ok(Some(e));
    }
    if let Some((last, first)) = part.split_once(',') {
        let (last, first) = (last.trim(), first.trim());
        if !last.is_empty()
            && !first.is_empty()
            && !first.contains(',')
            && let Some(e) = store.resolve_entity(&format!("{first} {last}"))?
            && is_person(&e)?
        {
            return Ok(Some(e));
        }
    }
    Ok(None)
}

/// The people a surface names when EVERY part (two or more) resolves to a registry Person and they are two or more distinct
/// people: `[(part, person id)]`; `None` when a part does not resolve (the pack then offers no `people:` answer).
///
/// # Errors
/// A store error.
pub fn offer(store: &dyn Store, surface: &str) -> Result<Option<Vec<(String, String)>>> {
    let Some(parts) = parts_of(surface) else {
        return Ok(None);
    };
    let mut out: Vec<(String, String)> = Vec::new();
    for p in parts {
        let Some(e) = person_of(store, &p)? else {
            return Ok(None);
        };
        if !out.iter().any(|(_, x)| *x == e) {
            out.push((p, e));
        }
    }
    Ok((out.len() >= 2).then_some(out))
}

/// The pack's label of a `people:` answer: `People: <name> + <name> (each of them)`.
///
/// # Errors
/// A store error.
pub fn label(store: &dyn Store, ids: &[String]) -> Result<String> {
    let mut names = Vec::new();
    for e in ids {
        let n = store
            .entity_row(e)?
            .and_then(|r| tks_store::row_str(&r, "name").map(str::to_string))
            .unwrap_or_else(|| e.clone());
        names.push(n);
    }
    Ok(format!("People: {} (refers to each of them)", names.join(" + ")))
}
