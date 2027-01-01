//! DP-1 (dup-precision): the object slots of a stored row, and whether two rows of two documents concern different objects.
//!
//! Two rows of two documents can read alike and still be two items: an offboarding ask for one person and the same ask for
//! another, a step on one change request and the same step on another. A row's object slots are what it names that tells
//! such items apart:
//! * people: a person of the registry named in its text or its owner (a login, a name, an alias; mapped to the person's id);
//! * identifiers: a change, ticket or case id (`ABC-1234`, `CHG-88123`, `V1234567`, a UUID);
//! * the identifier shapes of the site profile (`tks_site` `object_shapes`: an infrastructure account, a region, a zone).
//!
//! Two rows differ in a slot when both fill it and neither's values are a subset of the other's: one row naming fewer people or
//! ids than the other is the same item told with less detail, two rows naming different ones are two items. [`differ`] is
//! true when any slot differs. The rule holds no data-set word: the people come from the registry, the other slots from
//! their shapes. The document-subject slot of templated boilerplate needs the documents' texts; the commitment fix rules apply
//! it (`tks_commitment_fix::ops`, DP-2).

use std::collections::{BTreeSet, HashMap};

use serde_json::{Map, Value};
use tks_core::SortDyn;

/// The people of the registry with every form they go by: `(id, s)` rows (debt7-fix PEOPLE-1: `tks_threads::authors`' one query).
pub use tks_threads::authors::PEOPLE_SQL;

/// Shortest name or alias that counts (shorter ones are initials and labels).
const MIN_NAME: usize = 3;

/// A name's words and the people it names.
type NameForm = (Vec<String>, BTreeSet<String>);

/// The people of a registry, by the forms a text names them with.
#[derive(Debug, Clone, Default)]
pub struct People {
    /// a lower-case login -> the person (a one-word form written in lower case)
    logins: HashMap<String, BTreeSet<String>>,
    /// the first word of a name or alias (case kept) -> (its words, the people it names)
    names: HashMap<String, Vec<NameForm>>,
}

impl People {
    /// From [`PEOPLE_SQL`]'s rows (`id`, `s`).
    #[must_use]
    pub fn from_rows<'a>(rows: impl IntoIterator<Item = &'a Map<String, Value>>) -> Self {
        let mut p = Self::default();
        for r in rows {
            let (Some(id), Some(sf)) = (
                r.get("id").and_then(Value::as_str),
                r.get("s").and_then(Value::as_str),
            ) else {
                continue;
            };
            p.add(id, sf);
        }
        for v in p.names.values_mut() {
            v.sort_by_key_dyn(|(w, _)| std::cmp::Reverse(w.len())); // the longest name first
        }
        p
    }

    fn add(&mut self, id: &str, surface: &str) {
        let words: Vec<String> = tokens(surface).into_iter().map(|(w, _)| w).collect();
        if words.is_empty() || surface.trim().chars().count() < MIN_NAME {
            return;
        }
        if words.len() == 1 && !words[0].chars().any(char::is_uppercase) {
            self.logins
                .entry(words[0].to_lowercase())
                .or_default()
                .insert(id.to_string());
            return;
        }
        if !words[0].chars().next().is_some_and(char::is_uppercase) {
            return; // a capitalised name or alias only: a lower-case phrase is no name
        }
        let v = self.names.entry(words[0].clone()).or_default();
        if let Some(e) = v.iter_mut().find(|(w, _)| *w == words) {
            e.1.insert(id.to_string());
        } else {
            v.push((words, std::iter::once(id.to_string()).collect()));
        }
    }

    /// debt7-fix CW-AF3 (XC-2): the full name of the one person a first name names (`Caspian` -> `caspian vale`, lower case, the longest
    /// form of two words or more); `None` when no person or several people of the registry go by that first name.
    #[must_use]
    pub fn full_name_of(&self, first: &str) -> Option<Vec<String>> {
        let forms: Vec<&NameForm> = self
            .names
            .get(first)?
            .iter()
            .filter(|(w, _)| w.len() >= 2)
            .collect();
        let ids: BTreeSet<&String> = forms.iter().flat_map(|(_, i)| i.iter()).collect();
        if ids.len() != 1 {
            return None;
        }
        forms
            .first()
            .map(|(w, _)| w.iter().map(|x| x.to_lowercase()).collect())
    }

    /// No person known.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.logins.is_empty() && self.names.is_empty()
    }

    /// The people `text` names (a form several people share names none of them).
    #[must_use]
    pub fn named_in(&self, text: &str) -> BTreeSet<String> {
        let toks = tokens(text);
        let mut out = BTreeSet::new();
        let mut i = 0;
        while i < toks.len() {
            let w = &toks[i].0;
            let mut step = 1;
            if let Some(ids) = self.logins.get(&w.to_lowercase())
                && (toks[i].1 || !w.chars().any(char::is_uppercase))
            {
                out.extend(one(ids));
            } else if let Some(cands) = self.names.get(w) {
                for (ws, ids) in cands {
                    if toks.len() >= i + ws.len() && toks[i..i + ws.len()].iter().map(|t| &t.0).eq(ws.iter())
                    {
                        out.extend(one(ids));
                        step = ws.len();
                        break;
                    }
                }
            }
            i += step;
        }
        out
    }
}

/// The person a form names: none when several people share it (it names nobody for sure, so it fills no slot).
fn one(ids: &BTreeSet<String>) -> Vec<String> {
    if ids.len() == 1 {
        ids.iter().cloned().collect()
    } else {
        Vec::new()
    }
}

/// The word tokens of a text, with whether each is written as a login handle (`name@`): runs of letters, digits, `_`, inner
/// `-` and `.`.
fn tokens(text: &str) -> Vec<(String, bool)> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let push = |cur: &mut String, out: &mut Vec<(String, bool)>, at: bool| {
        let t = cur.trim_end_matches(['-', '.']).to_string();
        if !t.is_empty() {
            out.push((t, at));
        }
        cur.clear();
    };
    for c in text.chars() {
        if c.is_alphanumeric() || c == '_' || ((c == '-' || c == '.') && !cur.is_empty()) {
            cur.push(c);
        } else {
            push(&mut cur, &mut out, c == '@');
        }
    }
    push(&mut cur, &mut out, false);
    out
}

/// The object slots of a row.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Slots {
    pub people: BTreeSet<String>,
    pub ids: BTreeSet<String>,
    /// the values of each identifier shape of the site profile (`tks_site` `object_shapes`), by slot name
    pub shapes: std::collections::BTreeMap<String, BTreeSet<String>>,
}

impl Slots {
    /// Do the two rows share a value of a site shape slot?
    #[must_use]
    pub fn share_shape(&self, other: &Self) -> bool {
        self.shapes
            .iter()
            .any(|(k, v)| other.shapes.get(k).is_some_and(|w| !v.is_disjoint(w)))
    }
}

/// The site shape slot a whole token (lower-cased) is a value of (`tks_site` `object_shapes` of scope `all`, first match).
fn shape_of(token: &str) -> Option<&'static str> {
    let token = token.to_lowercase();
    tks_site::site()
        .object_shapes
        .iter()
        .filter(|sh| !sh.siblings_only)
        .find(|sh| {
            sh.pattern
                .find(&token)
                .is_some_and(|m| m.start() == 0 && m.end() == token.len())
        })
        .map(|sh| sh.slot.as_str())
}

/// The slots of a row from its text and its owner (`owner_surface`, `owner_entity_id`).
#[must_use]
pub fn slots(text: &str, owner_surface: Option<&str>, owner_entity: Option<&str>, people: &People) -> Slots {
    let mut s = Slots {
        people: people.named_in(text),
        ..Slots::default()
    };
    if let Some(o) = owner_surface {
        s.people.extend(people.named_in(o));
    }
    if let Some(e) = owner_entity.filter(|e| {
        people
            .logins
            .get(&e.to_lowercase())
            .is_some_and(|ids| ids.contains(*e))
    }) {
        s.people.insert(e.to_string());
    }
    for (t, _) in tokens(text) {
        if let Some(slot) = shape_of(&t) {
            s.shapes
                .entry(slot.to_string())
                .or_default()
                .insert(t.to_lowercase());
        } else {
            // debt7-fix ID-1: an identifier is what AC-1a / SID-1 call one (`closure::ids_in`), one reader for both rules
            s.ids.extend(crate::closure::ids_in(&t));
        }
    }
    s
}

fn apart(a: &BTreeSet<String>, b: &BTreeSet<String>) -> bool {
    !a.is_empty() && !b.is_empty() && !a.is_subset(b) && !b.is_subset(a)
}

/// Do two rows' slots name different objects: a slot both fill with values neither of which contains the other's?
#[must_use]
pub fn differ(a: &Slots, b: &Slots) -> bool {
    apart(&a.people, &b.people)
        || apart(&a.ids, &b.ids)
        || a.shapes
            .iter()
            .any(|(k, v)| b.shapes.get(k).is_some_and(|w| apart(v, w)))
}

/// The slots of a stored row (`text`, `owner_surface`, `owner_entity_id`).
#[must_use]
pub fn row_slots(r: &Map<String, Value>, people: &People) -> Slots {
    let g = |k: &str| r.get(k).and_then(Value::as_str);
    slots(
        g("text").unwrap_or(""),
        g("owner_surface"),
        g("owner_entity_id"),
        people,
    )
}
