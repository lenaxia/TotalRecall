//! R5-4: a bare first name as a record's owner is bound by the document it is written in.
//!
//! The registry resolves a first name (`Juno`) to the one entity that holds it as an alias. When the document itself names a different
//! person with that first name (`Juno Shelby`, `Shelby, Juno`), the owner is that person, not the registry's: the binding moves to that
//! person when the registry knows them, and is dropped otherwise. When the document names two or more people with that first name, the
//! owner is ambiguous and stays unbound. A document that names only the registry's person (or nobody with that first name) keeps the
//! registry's binding.

use std::collections::BTreeSet;
use tks_ontology::EntityRegistry;

/// What the document says about a first-name owner.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Binding {
    /// The registry's binding stands.
    Keep,
    /// Bind to this entity instead: the one person of that first name the document names (the evidence: that full name).
    Rebind(String, String),
    /// No binding: the person the document names is not in the registry, or several people share the first name (the full names).
    Unbind(String),
}

/// Capitalised words that follow a first name without being a last name (sentence and heading words, days, months).
const NOT_A_LAST_NAME: [&str; 44] = [
    "The",
    "And",
    "Or",
    "But",
    "To",
    "For",
    "From",
    "With",
    "Will",
    "Would",
    "Can",
    "Could",
    "Should",
    "Has",
    "Had",
    "Is",
    "Was",
    "Said",
    "Asked",
    "Team",
    "Monday",
    "Tuesday",
    "Wednesday",
    "Thursday",
    "Friday",
    "Saturday",
    "Sunday",
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
    "Early",
    "Christmas",
    "Thanksgiving",
    "Easter",
    "Diwali",
];

/// A single capitalised word of letters: the shape of a first name used alone.
#[must_use]
pub fn is_first_name(owner: &str) -> bool {
    let t = owner.trim();
    let mut cs = t.chars();
    cs.next().is_some_and(char::is_uppercase)
        && t.chars().count() >= 2
        && t.chars().all(|c| c.is_alphabetic() || c == '-' || c == '\'')
        && t.chars().skip(1).any(char::is_lowercase)
}

fn name_word(w: &str) -> bool {
    let mut cs = w.chars();
    cs.next().is_some_and(char::is_uppercase)
        && w.chars().count() >= 2
        && w.chars()
            .skip(1)
            .all(|c| c.is_lowercase() || c == '-' || c == '\'')
        && !NOT_A_LAST_NAME.contains(&w)
}

/// A last name: a name word the text never writes in lower case (`Today`, `New`, `This` are words the text also writes as `today`, ...)
/// and that is no first name or alias the registry knows (`Ana Bea` in a list of first names).
fn last_name(w: &str, text: &str, reg: &dyn EntityRegistry) -> bool {
    if !name_word(w) || reg.resolve_entity(w).is_some() {
        return false;
    }
    let lower: String = w.chars().flat_map(char::to_lowercase).collect();
    !text
        .split(|c: char| !c.is_alphanumeric() && c != '-' && c != '\'')
        .any(|t| t == lower)
}

/// Where a full name stands as a name (not as the first words of a sentence, `Lorne Today we ...`): opened by the line start, a list
/// or table marker, `(`, `,`, `:`, `;`, `/` or `with` / `and` / `between`; closed by the line end, `)`, `(`, `,`, `;`, `.`, `<`, `|`, `/` or
/// ` and `. A full name the registry knows stands as a name anywhere.
fn opens(before: &str) -> bool {
    let t = before.trim_end();
    t.is_empty()
        || t.ends_with(['(', ',', ':', ';', '|', '/', '-', '*', '['])
        || [" with", " and", " between", " to"]
            .iter()
            .any(|w| t.ends_with(w) || t == w.trim())
}

fn closes(after: &str) -> bool {
    let t = after.trim_start();
    t.is_empty() || t.starts_with([')', '(', ',', ';', '.', '<', '|', '/', ']']) || t.starts_with("and ")
}

fn opens_directory(before: &str) -> bool {
    let t = before.trim_end();
    t.is_empty() || t.ends_with([':', '|', '(', '-', '*', '['])
}

fn closes_directory(after: &str) -> bool {
    let t = after.trim_start();
    t.is_empty() || t.starts_with(['<', '(', ')', '|', ';'])
}

/// The full names `First Last` and `Last, First` the text writes for `first` (as `First Last`) where a name stands (see [`opens`]),
/// in order of first appearance.
#[must_use]
pub fn full_names(first: &str, text: &str, reg: &dyn EntityRegistry) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut add = |n: String| {
        if !out.contains(&n) {
            out.push(n);
        }
    };
    let word_end = |t: &str| {
        t.find(|c: char| !(c.is_alphabetic() || c == '-' || c == '\''))
            .unwrap_or(t.len())
    };
    for line in text.lines() {
        let mut from = 0;
        while let Some(k) = line[from..].find(first) {
            let at = from + k;
            from = at + first.len();
            let before = &line[..at];
            if before.chars().last().is_some_and(char::is_alphanumeric) {
                continue;
            }
            let rest = &line[from..];
            // `First Last`
            if let Some(r) = rest.strip_prefix(' ') {
                let n = word_end(r);
                let last = &r[..n];
                let last = last.strip_suffix("'s").unwrap_or(last);
                let known = reg.resolve_entity(&format!("{first} {last}")).is_some();
                if !last.is_empty()
                    && last != first
                    && last_name(last, text, reg)
                    && (known || (opens(before) && closes(&r[n..])))
                {
                    add(format!("{first} {last}"));
                }
            }
            // `Last, First` as a directory writes it (a mailbox, an attendee line): never inside a comma list (`the team, Ana, Bo`)
            if let Some(b) = before.strip_suffix(", ") {
                let st = b
                    .rfind(|c: char| !(c.is_alphabetic() || c == '-' || c == '\''))
                    .map_or(0, |i| i + 1);
                let last = &b[st..];
                let tail = rest.chars().next().is_none_or(|c| !c.is_alphanumeric());
                if tail
                    && last != first
                    && last_name(last, text, reg)
                    && opens_directory(&b[..st])
                    && closes_directory(rest)
                {
                    add(format!("{first} {last}"));
                }
            }
        }
    }
    out
}

/// The binding of the owner `owner` (registry binding `bound`) in a document of text `text`. Only a bare first name bound to a
/// Person is examined; every other owner keeps its binding.
#[must_use]
pub fn bind(owner: &str, bound: Option<&str>, text: &str, reg: &dyn EntityRegistry) -> Binding {
    let Some(bound) = bound.filter(|b| !b.is_empty()) else {
        return Binding::Keep;
    };
    if !is_first_name(owner) || reg.entity_type(bound).as_deref() != Some("Person") {
        return Binding::Keep;
    }
    let first = owner.trim();
    let resolve = |x: &str| reg.resolve_entity(x);
    let names = full_names(first, text, reg);
    // one person per resolved entity; an unknown full name is its own person
    let mut people: BTreeSet<String> = BTreeSet::new();
    let mut other: Vec<(String, Option<String>)> = Vec::new();
    for n in &names {
        let id = resolve(n).filter(|x| !x.is_empty());
        let key = id.clone().unwrap_or_else(|| format!("?{n}"));
        if people.insert(key) && id.as_deref() != Some(bound) {
            other.push((n.clone(), id));
        }
    }
    if other.is_empty() {
        return Binding::Keep;
    }
    let all: Vec<&str> = names.iter().map(String::as_str).collect();
    if people.len() >= 2 {
        return Binding::Unbind(all.join(" / "));
    }
    match other.into_iter().next() {
        Some((n, Some(id))) => Binding::Rebind(id, n),
        Some((n, None)) => Binding::Unbind(n),
        None => Binding::Keep,
    }
}

#[cfg(test)]
mod tests;
