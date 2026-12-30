//! pipe-join PJ-1 (gap-map item 4; blind audit #10 W10N-03 / W10N-19): the other names of a newer-state subject.
//!
//! One object is written three ways: its full name (`OrbitLedgerIngestService`, the entity a row is linked to), its numeric id with
//! the kind word (`Pipeline:8812094`, `pipeline 8812094`) and a short name (`OLIS`). A blocker stored on one form and the row that
//! settles it stored on another never met in NS-1, which matched one surface or one entity. The store joins them two ways, both read
//! from its own structure:
//! - the registry's aliases of a Service or Project entity ([`name_like`] ones: one token that is written as a name, not a phrase);
//! - rows that STATE BOTH: a row on the entity whose text puts the kind word and the number right next to one of the entity's names
//!   (`<name> pipeline 8812094`, `<name> 8812094`, `pipeline 8812094 <name>`, `pipeline:8812094 (<name>)`). A number joined to the
//!   name by another word (`promotion 8812094 of <name>`) names a part, not the object, and joins nothing.
//!
//! A surface that only one typed entity answers to is that entity; two or more answer to nothing. No word list of any corpus.

use regex::Regex;
use serde_json::{Map, Value, json};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::OnceLock;
use tks_core::SortDyn;
use tks_sdk::{Tks, TksError};
use tks_store::Store as _;

/// At most this many ids of one entity are joined (the most often stated first).
const IDS_MAX: usize = 8;
/// An id is a number of at least this many digits.
const ID_DIGITS: usize = 6;

/// Is an alias written as a NAME (one token of 3+ characters with a capital, a digit or a separator: `OLIS`, `Pipeline:8812094`,
/// `ledger-svc-1a2b`), not a phrase or a plain word (`ledger`, `orbit feed`)?
#[must_use]
pub fn name_like(a: &str) -> bool {
    let t = a.trim();
    t.chars().count() >= 3
        && !t.chars().any(char::is_whitespace)
        && t.chars().any(char::is_alphanumeric)
        && t.chars()
            .any(|c| c.is_uppercase() || c.is_ascii_digit() || matches!(c, '-' | '_' | ':' | '/'))
}

fn surface_id_rx() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| {
        Regex::new(r"^(?:([a-z]{2,})\s*[:#_\-]?\s*)?(\d{6,})$").unwrap_or_else(|_| unreachable!())
    })
}

/// The (kind word, number) of a surface that is an id (`Pipeline:8812094` gives `("pipeline", "8812094")`, `8812094` gives `("",
/// "8812094")`).
#[must_use]
pub fn surface_id(surface: &str) -> Option<(String, String)> {
    let low = surface.trim().to_lowercase();
    surface_id_rx().captures(&low).map(|c| {
        (
            c.get(1).map_or(String::new(), |m| m.as_str().to_string()),
            c[2].to_string(),
        )
    })
}

/// The surfaces an id is written as (lower case).
#[must_use]
pub fn id_surfaces(kind: &str, num: &str) -> Vec<String> {
    let mut v = vec![num.to_string()];
    if !kind.is_empty() {
        for sep in [":", " ", "-", "_", "#", ""] {
            v.push(format!("{kind}{sep}{num}"));
        }
    }
    v
}

fn alnum(t: &str) -> Vec<String> {
    t.to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_string)
        .collect()
}

/// The ids a text states next to one of `names` (see the module doc): `(kind word, number)`, the kind word empty for `<name>
/// 8812094`.
#[must_use]
pub fn ids_stated_with(text: &str, names: &[String]) -> Vec<(String, String)> {
    let w = alnum(text);
    let spans: Vec<(usize, usize)> = names
        .iter()
        .map(|n| alnum(n))
        .filter(|n| !n.is_empty())
        .flat_map(|n| {
            let k = n.len();
            (0..w.len().saturating_sub(k - 1))
                .filter(|&i| w[i..i + k] == n[..])
                .map(|i| (i, i + k - 1))
                .collect::<Vec<_>>()
        })
        .collect();
    let stop = &super::cues().stop;
    let mut out = Vec::new();
    for (i, t) in w.iter().enumerate() {
        if t.len() < ID_DIGITS || !t.chars().all(|c| c.is_ascii_digit()) {
            continue;
        }
        // debt9-fix PJ-BARE: a token inside a name is that name's, never the id's kind word (`<name> 8812094`)
        let kind = i
            .checked_sub(1)
            .filter(|&j| !spans.iter().any(|&(a, b)| a <= j && j <= b))
            .map(|j| w[j].as_str())
            .filter(|p| p.len() >= 2 && p.chars().all(char::is_alphabetic) && !stop.contains(*p))
            .unwrap_or("");
        let start = if kind.is_empty() { i } else { i - 1 };
        // `<name> [kind] N` (the name right before the id) or `[kind] N <name>` (the name right after it)
        let next_to = spans.iter().any(|&(a, b)| b + 1 == start || a == i + 1);
        if next_to {
            out.push((kind.to_string(), t.clone()));
        }
    }
    out
}

fn q(tks: &Tks, sql: &str, p: &[Value]) -> Result<Vec<Map<String, Value>>, TksError> {
    tks.with_dispatcher(|d| d.tks.store.query(sql, p))?
        .map_err(|e| TksError::new(tks_core::ErrorCode::Internal, format!("recall.newer: {e}")))
}

fn gs(r: &Map<String, Value>, k: &str) -> String {
    r.get(k).and_then(Value::as_str).unwrap_or("").to_string()
}

/// The name-like aliases of an entity, lower case.
fn aliases(tks: &Tks, entity: &str) -> Result<Vec<String>, TksError> {
    let rows = q(
        tks,
        "SELECT alias FROM entity_aliases WHERE entity_id = ?1 UNION SELECT name FROM entities WHERE entity_id = ?1",
        &[json!(entity)],
    )?;
    let mut v: BTreeSet<String> = rows
        .iter()
        .map(|r| gs(r, "alias"))
        .filter(|a| name_like(a))
        .map(|a| a.to_lowercase())
        .collect();
    v.insert(entity.to_lowercase());
    Ok(v.into_iter().collect())
}

/// The Service or Project entity a surface answers to: the one whose alias it is, or, for an id, the one rows state it with. None
/// when no entity or more than one does.
pub fn entity_of(tks: &Tks, surface: &str, types: &[&str]) -> Result<Option<String>, TksError> {
    let low = surface.trim().to_lowercase();
    // debt9-fix PJ-SPACE: an id written with a space after its kind word (`promotion 518840271`) is read as the id it is
    if low.is_empty() || !(name_like(surface) || surface_id(surface).is_some()) {
        return Ok(None);
    }
    let id = surface_id(&low);
    let mut forms = vec![low.clone()];
    if let Some((k, n)) = &id {
        forms.extend(id_surfaces(k, n));
    }
    let marks: Vec<String> = (0..forms.len()).map(|i| format!("?{}", i + 1)).collect();
    let tm: Vec<String> = types.iter().map(|t| format!("'{t}'")).collect();
    let rows = q(
        tks,
        &format!(
            "SELECT DISTINCT a.entity_id AS e FROM entity_aliases a JOIN entities t ON t.entity_id = a.entity_id \
             WHERE t.type_id IN ({}) AND lower(a.alias) IN ({})",
            tm.join(", "),
            marks.join(", ")
        ),
        &forms.iter().map(|f| json!(f)).collect::<Vec<_>>(),
    )?;
    let mut found: HashSet<String> = rows.iter().map(|r| gs(r, "e")).collect();
    if found.is_empty()
        && let Some((kind, num)) = &id
    {
        // rows that state both: a row on a typed entity whose text puts this id next to one of the entity's names
        let rows = q(
            tks,
            &format!(
                "SELECT c.subject_entity_id AS e, c.text AS text, coalesce(c.subject_surface, '') AS surf FROM commitments c \
                 JOIN entities t ON t.entity_id = c.subject_entity_id WHERE t.type_id IN ({}) AND instr(c.text, ?1) > 0",
                tm.join(", ")
            ),
            &[json!(num)],
        )?;
        let mut names: HashMap<String, Vec<String>> = HashMap::new();
        for r in &rows {
            let e = gs(r, "e");
            if !names.contains_key(&e) {
                names.insert(e.clone(), aliases(tks, &e)?);
            }
            let mut ns = names[&e].clone();
            if super::named_object(&gs(r, "surf")) {
                ns.push(gs(r, "surf").to_lowercase());
            }
            if ids_stated_with(&gs(r, "text"), &ns)
                .iter()
                .any(|(k, n)| n == num && (kind.is_empty() || k == kind))
            {
                found.insert(e);
            }
        }
    }
    Ok(if found.len() == 1 {
        found.into_iter().next()
    } else {
        None
    })
}

/// The surfaces (lower case) a subject is written as: its own, the entity's name-like aliases, and every form of the ids rows state
/// with the entity's names (at most [`IDS_MAX`] ids, the most often stated first) or of its own id.
pub fn surfaces(tks: &Tks, surface: &str, entity: &str) -> Result<Vec<String>, TksError> {
    let mut out: BTreeSet<String> = BTreeSet::new();
    let low = surface.trim().to_lowercase();
    if !low.is_empty() {
        out.insert(low.clone());
        if let Some((k, n)) = surface_id(&low) {
            out.extend(id_surfaces(&k, &n));
        }
    }
    if !entity.is_empty() {
        let names = aliases(tks, entity)?;
        let rows = q(
            tks,
            "SELECT text, coalesce(subject_surface, '') AS surf FROM commitments WHERE subject_entity_id = ?1",
            &[json!(entity)],
        )?;
        let mut count: HashMap<(String, String), usize> = HashMap::new();
        for r in &rows {
            let t = gs(r, "text");
            if !t.chars().any(|c| c.is_ascii_digit()) {
                continue;
            }
            let mut ns = names.clone();
            if super::named_object(&gs(r, "surf")) {
                ns.push(gs(r, "surf").to_lowercase());
            }
            for (k, n) in ids_stated_with(&t, &ns) {
                if !k.is_empty() {
                    *count.entry((k, n)).or_default() += 1;
                }
            }
        }
        let mut ids: Vec<((String, String), usize)> = count.into_iter().collect();
        ids.sort_by_dyn(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        for ((k, n), _) in ids.into_iter().take(IDS_MAX) {
            out.extend(id_surfaces(&k, &n));
        }
        out.extend(names);
    }
    Ok(out.into_iter().collect())
}

#[cfg(test)]
mod tests {
    use super::ids_stated_with;

    /// `class_bare_id_after_a_name` (debt9-fix PJ-BARE): `<name> <N>` with no kind word states the id next to the name, whatever the
    /// name's last token is (letters, a word of a two-word name, a mixed token); the kind-word forms still read their kind. Near
    /// misses: the id joined to the name by another word, the id far from the name, a short number.
    #[test]
    fn class_bare_id_after_a_name() {
        let n = |v: &[&str]| v.iter().map(|x| x.to_lowercase()).collect::<Vec<_>>();
        let yes: [(&str, &[&str], (&str, &str)); 7] = [
            (
                "Rolled back OrbitLedgerIngestService 8812094 at noon.",
                &["OrbitLedgerIngestService"],
                ("", "8812094"),
            ),
            (
                "Tidepool Launch 7702394 shipped to the west wave.",
                &["Tidepool Launch"],
                ("", "7702394"),
            ),
            ("the QHS 5510287 rollout is green", &["QHS"], ("", "5510287")),
            (
                "Quill2 6630915 failed its canary in 2030.",
                &["Quill2"],
                ("", "6630915"),
            ),
            (
                "BrantleighFeedService pipeline 7702394 moved.",
                &["BrantleighFeedService"],
                ("pipeline", "7702394"),
            ),
            (
                "pipeline 7702395 (BrantleighFeedService) moved.",
                &["BrantleighFeedService"],
                ("pipeline", "7702395"),
            ),
            (
                "stack 5510288 FennwickRouterService finished.",
                &["FennwickRouterService"],
                ("stack", "5510288"),
            ),
        ];
        for (t, names, want) in yes {
            let got = ids_stated_with(t, &n(names));
            assert!(
                got.contains(&(want.0.to_string(), want.1.to_string())),
                "{t}: {got:?}"
            );
        }
        for (t, names) in [
            (
                "promotion 6630916 of OrbitLedgerIngestService was disabled.",
                &["OrbitLedgerIngestService"][..],
            ),
            (
                "OrbitLedgerIngestService owners met; build 8812095 is someone else's.",
                &["OrbitLedgerIngestService"][..],
            ),
            (
                "Tidepool Launch 42 slides were sent in 2031.",
                &["Tidepool Launch"][..],
            ),
        ] {
            let got = ids_stated_with(t, &n(names));
            assert!(got.is_empty(), "{t}: {got:?}");
        }
    }
}
