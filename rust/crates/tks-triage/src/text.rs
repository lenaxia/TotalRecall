//! Pure helpers of `tks/triage.py` (no store): keys and ids, slugs, entity types, the answer grammar, the review-file
//! (markdown) parser and the one-line texts of a question pack.
//!
//! Every function replicates the Python reference with its `str` semantics: `strip()` / `split()` use `str.isspace`
//! ([`tks_textnorm::is_py_space`]), lengths and slices count Unicode scalar values, `lower()` is the full Unicode lowercase mapping.
//! Errors that the reference raises as `ValueError` are [`Fault`]s of kind `invalid_value` whose message is the reference's text.

use std::fmt::Write as _;

use serde_json::{Map, Value, json};
use tks_core::{Fault, FaultKind};
use tks_textnorm::is_py_space;

/// Longest text of a question in a pack (`PACK_TEXT_MAX`).
pub const PACK_TEXT_MAX: usize = 600;

/// Label of a quote that does not contain the surface (`NO_SURFACE`).
pub const NO_SURFACE: &str = "record text (surface not in quote)";

/// Header of a review file (`PREAMBLE`).
pub const PREAMBLE: &str = "# TKS review file\n# One block per concept group. Edit the `answer:` line, then run: tks clarify apply review.md\n# answer forms:  alias:<entity_id> | new:<Type>:<id>[:definition] | noise | merge | skip | (blank = leave open)\n# Answers pre-filled from a suggestion scoring >= likely_variant are APPLIED AS WRITTEN: delete or change\n# them if wrong. Blocks with a blank answer are never touched. Do not edit the `members:` line.\n";

// ---------------------------------------------------------------------------------------------
// Python `str` helpers
// ---------------------------------------------------------------------------------------------

/// `s.strip()`.
#[must_use]
pub fn py_strip(s: &str) -> &str {
    s.trim_matches(is_py_space)
}

/// `s.split()`: the non-empty runs between whitespace characters (`str.isspace`).
#[must_use]
pub fn py_split(s: &str) -> Vec<&str> {
    s.split(is_py_space).filter(|w| !w.is_empty()).collect()
}

/// `" ".join(s.split())`.
#[must_use]
pub fn norm_ws(s: &str) -> String {
    py_split(s).join(" ")
}

/// `repr()` of a `str` (informational: used in error messages only).
#[must_use]
pub fn py_repr(s: &str) -> String {
    let quote = if s.contains('\'') && !s.contains('"') {
        '"'
    } else {
        '\''
    };
    let mut out = String::from(quote);
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c == quote => {
                out.push('\\');
                out.push(c);
            }
            c if (c as u32) < 0x20 || c as u32 == 0x7f => {
                let _ = write!(out, "\\x{:02x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push(quote);
    out
}

/// Python's `str(value)` of a JSON value, as an f-string would show it.
#[must_use]
pub fn py_str(v: &Value) -> String {
    match v {
        Value::Null => "None".to_string(),
        Value::Bool(true) => "True".to_string(),
        Value::Bool(false) => "False".to_string(),
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        other => other.to_string(),
    }
}

pub use tks_core::pyval::truthy;

// ---------------------------------------------------------------------------------------------
// small helpers
// ---------------------------------------------------------------------------------------------

/// `key_of(s)`: the identity key of a surface (`textnorm.match_key`).
#[must_use]
pub fn key_of(s: &str) -> String {
    tks_textnorm::match_key(s)
}

/// `cid_of(surface)`: the clarification id (`ids.clarification_id`).
#[must_use]
pub fn cid_of(surface: &str) -> String {
    tks_core::ids::clarification_id(surface)
}

/// `slugify(s)`: lowercase, runs of anything but `a-z0-9` become one `-`, trimmed of `-`; `entity` when nothing is left.
#[must_use]
pub fn slugify(s: &str) -> String {
    let mut out = String::new();
    let mut pending = false;
    for c in s.to_lowercase().chars() {
        if c.is_ascii_lowercase() || c.is_ascii_digit() {
            if pending && !out.is_empty() {
                out.push('-');
            }
            pending = false;
            out.push(c);
        } else {
            pending = true;
        }
    }
    if out.is_empty() { "entity".to_string() } else { out }
}

/// `canon_type(t)`: the entity type spelled case-insensitively (surrounding whitespace ignored), else `None`.
#[must_use]
pub fn canon_type(t: Option<&str>) -> Option<String> {
    let key = py_strip(t.unwrap_or("")).to_lowercase();
    tks_ontology::ENTITY_TYPES
        .iter()
        .find(|x| x.to_lowercase() == key)
        .map(|x| (*x).to_string())
}

/// `type_letters()`: one key per entity type (initial letter, `j` for Project because `p` is Person, else the first free letter
/// outside `aqukmx`), in the order of `sorted(ENTITY_TYPES)`.
#[must_use]
pub fn type_letters() -> Vec<(char, String)> {
    let mut types: Vec<&str> = tks_ontology::ENTITY_TYPES.to_vec();
    types.sort_unstable();
    let mut used: Vec<char> = Vec::new();
    let mut out = Vec::new();
    for t in types {
        let pref = match t {
            "Person" => Some('p'),
            "Service" => Some('s'),
            "Team" => Some('t'),
            "Concept" => Some('c'),
            "Project" => Some('j'),
            _ => None,
        };
        let key = pref.or_else(|| {
            t.to_lowercase()
                .chars()
                .find(|ch| ch.is_alphabetic() && !used.contains(ch) && !"aqukmx".contains(*ch))
        });
        if let Some(k) = key
            && !used.contains(&k)
        {
            out.push((k, t.to_string()));
            used.push(k);
        }
    }
    out
}

/// `SLUG_RE.match(s)`: `^[A-Za-z0-9][A-Za-z0-9._-]*\Z` (row 33, D90: an id with a trailing newline is not an id).
#[must_use]
pub fn slug_ok(s: &str) -> bool {
    let mut it = s.chars();
    it.next().is_some_and(|c| c.is_ascii_alphanumeric())
        && it.all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
}

/// `_distinct(forms)`: the forms with a distinct, non-empty key, whitespace collapsed, first spelling kept.
#[must_use]
pub fn distinct<S: AsRef<str>>(forms: &[S]) -> Vec<String> {
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    for f in forms {
        let k = key_of(f.as_ref());
        if !k.is_empty() && seen.insert(k) {
            out.push(norm_ws(f.as_ref()));
        }
    }
    out
}

/// `_spans(text)`: the string items of a JSON list text; anything unreadable is an empty list.
#[must_use]
pub fn spans(text: Option<&str>) -> Vec<String> {
    let t = text.filter(|t| !t.is_empty()).unwrap_or("[]");
    match tks_core::json::parse_str(t) {
        Ok(Value::Array(items)) => items
            .into_iter()
            .filter_map(|v| if let Value::String(s) = v { Some(s) } else { None })
            .collect(),
        _ => Vec::new(),
    }
}

/// `_one_line(s, width)`: whitespace collapsed; longer than `width` characters is cut to `width - 1` plus an ellipsis.
#[must_use]
pub fn one_line(s: &str, width: usize) -> String {
    let s = norm_ws(s);
    if s.chars().count() <= width {
        s
    } else {
        let mut cut: String = s.chars().take(width.saturating_sub(1)).collect();
        cut.push('\u{2026}');
        cut
    }
}

/// `title_of(g)`: the members of a group joined with ` / `.
#[must_use]
pub fn title_of<S: AsRef<str>>(members: &[S]) -> String {
    members.iter().map(AsRef::as_ref).collect::<Vec<_>>().join(" / ")
}

// ---------------------------------------------------------------------------------------------
// answers
// ---------------------------------------------------------------------------------------------

fn sorted_types_repr() -> String {
    let mut types: Vec<&str> = tks_ontology::ENTITY_TYPES.to_vec();
    types.sort_unstable();
    format!(
        "[{}]",
        types.iter().map(|t| py_repr(t)).collect::<Vec<_>>().join(", ")
    )
}

/// `parse_answer(text)`: `alias:<id>` | `new:<Type>:<id>[:definition]` | `noise` | `skip` | `merge`; blank is `Ok(None)`.
/// The result is the decision dict of the reference (`action`, and `entity_id` / `type` / `definition` where they apply).
pub fn parse_answer(text: &str) -> Result<Option<Value>, Fault> {
    let t = py_strip(text);
    if t.is_empty() {
        return Ok(None);
    }
    let low = t.to_lowercase();
    if matches!(low.as_str(), "noise" | "skip" | "merge") {
        return Ok(Some(json!({"action": low})));
    }
    if let Some(rest) = t
        .get(..crate::people::PREFIX.len())
        .filter(|p| p.eq_ignore_ascii_case(crate::people::PREFIX))
        .map(|_| &t[crate::people::PREFIX.len()..])
    {
        // PC-1: one surface that names each of several existing people
        let Some(ids) = crate::people::parse_ids(rest) else {
            return Err(Fault::invalid_value(
                "people: needs two or more entity ids, people:<id>+<id>",
            ));
        };
        return Ok(Some(json!({"action": "people", "entity_ids": ids})));
    }
    if low.starts_with("alias:") {
        let eid = py_strip(t.split_once(':').map_or("", |(_, rest)| rest));
        if eid.is_empty() {
            return Err(Fault::invalid_value("alias: needs an entity id"));
        }
        return Ok(Some(json!({"action": "alias", "entity_id": eid})));
    }
    if low.starts_with("new:") {
        let parts: Vec<&str> = t.splitn(4, ':').collect();
        if parts.len() < 3 || py_strip(parts[2]).is_empty() {
            return Err(Fault::invalid_value("new: needs <Type>:<id>[:definition]"));
        }
        let Some(typ) = canon_type(Some(parts[1])) else {
            return Err(Fault::invalid_value(format!(
                "unknown type {}; expected one of {}",
                py_repr(parts[1]),
                sorted_types_repr()
            )));
        };
        let eid = py_strip(parts[2]);
        if !slug_ok(eid) {
            return Err(Fault::invalid_value(format!(
                "bad entity id {} (letters, digits, . _ - only)",
                py_repr(eid)
            )));
        }
        let definition = parts.get(3).map(|p| py_strip(p)).filter(|p| !p.is_empty());
        return Ok(Some(
            json!({"action": "new", "type": typ, "entity_id": eid, "definition": definition}),
        ));
    }
    Err(Fault::invalid_value(format!(
        "cannot read answer {}; use alias:<id> | new:<Type>:<id>[:definition] | noise | skip | merge",
        py_repr(t)
    )))
}

/// `answer_text(d)`: the answer string of a decision dict (inverse of [`parse_answer`]).
pub fn answer_text(d: &Value) -> Result<String, Fault> {
    let get = |k: &str| {
        d.get(k)
            .ok_or_else(|| Fault::new(FaultKind::MissingKey, format!("'{k}'")))
    };
    let a = get("action")?;
    match a.as_str() {
        Some("alias") => Ok(format!("alias:{}", py_str(get("entity_id")?))),
        Some("new") => {
            let mut out = format!("new:{}:{}", py_str(get("type")?), py_str(get("entity_id")?));
            if let Some(def) = d.get("definition").filter(|v| truthy(v)) {
                out.push(':');
                out.push_str(&py_str(def));
            }
            Ok(out)
        }
        Some("people") => {
            let ids: Vec<String> = get("entity_ids")?
                .as_array()
                .into_iter()
                .flatten()
                .map(py_str)
                .collect();
            Ok(crate::people::answer_of(&ids))
        }
        Some(other) => Ok(other.to_string()),
        None => Err(Fault::new(FaultKind::Other, "action is not a string")),
    }
}

/// The three counters of `triage.counts`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Counts {
    pub open_clarifications: i64,
    pub staged_open: i64,
    pub owners_unresolved: i64,
}

/// `format_counts(before, after, promoted, owners, subjects)`.
#[must_use]
pub fn format_counts(before: &Counts, after: &Counts, promoted: i64, owners: i64, subjects: i64) -> String {
    let mut out = format!(
        "open clarifications {} -> {}; open staged facts {} -> {} (moved {promoted} to facts); unresolved owners {} -> {} (bound {owners} owner(s)",
        before.open_clarifications,
        after.open_clarifications,
        before.staged_open,
        after.staged_open,
        before.owners_unresolved,
        after.owners_unresolved,
    );
    if subjects != 0 {
        let _ = write!(out, ", {subjects} subject(s)");
    }
    out.push(')');
    out
}

/// `attach_external(d, answer, ext)`: attach the source's external ref (and canonical name) to decision `d` when `answer` is
/// exactly the answer the source evidence supports (same action and entity id); any other answer leaves the decision untouched.
pub fn attach_external(
    mut d: Map<String, Value>,
    answer: Option<&str>,
    ext: Option<&Value>,
) -> Result<Map<String, Value>, Fault> {
    let Some(ext) = ext.filter(|e| truthy(e)) else {
        return Ok(d);
    };
    let Some(answer) = answer.filter(|a| !a.is_empty()) else {
        return Ok(d);
    };
    let Ok(want) = parse_answer(answer) else {
        return Ok(d);
    };
    let Some(want) = want else {
        return Ok(d);
    };
    let null = Value::Null;
    // no entity id on either side (noise / skip / merge) is not "the same entity": a source never backs those (row 40, D90)
    if want.get("action") != d.get("action")
        || !want.get("entity_id").is_some_and(truthy)
        || want.get("entity_id").unwrap_or(&null) != d.get("entity_id").unwrap_or(&null)
    {
        return Ok(d);
    }
    let r = ext
        .get("ref")
        .ok_or_else(|| Fault::new(FaultKind::MissingKey, "'ref'"))?;
    let Value::Object(r) = r else {
        return Err(Fault::new(FaultKind::Other, "ref is not a mapping"));
    };
    d.insert("external_ref".to_string(), Value::Object(r.clone()));
    if d.get("action").and_then(Value::as_str) == Some("new")
        && let Some(name) = ext.get("name").filter(|n| truthy(n))
    {
        d.entry("name").or_insert_with(|| name.clone());
        d.entry("extra_aliases").or_insert_with(|| json!([name]));
    }
    Ok(d)
}

// ---------------------------------------------------------------------------------------------
// markdown review file
// ---------------------------------------------------------------------------------------------

/// One `### title` block of a review file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Block {
    /// The block's lines joined with `\n`, heading included.
    pub raw: String,
    /// The heading without `### `.
    pub title: String,
    /// `key: value` lines in file order (a key may repeat).
    pub fields: Vec<(String, String)>,
}

/// `parse_markdown(text)`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Parsed {
    pub preamble: String,
    pub blocks: Vec<Block>,
    /// Index of the first heading line (the number of preamble lines).
    pub pre_end: usize,
}

/// `re.match(r"^([a-z_]+):\s?(.*)$", line)`.
fn field_of(line: &str) -> Option<(String, String)> {
    let key_len = line
        .bytes()
        .take_while(|b| b.is_ascii_lowercase() || *b == b'_')
        .count();
    if key_len == 0 || line.as_bytes().get(key_len) != Some(&b':') {
        return None;
    }
    let rest = &line[key_len + 1..];
    let mut chars = rest.chars();
    let value = match chars.next() {
        Some(c) if is_py_space(c) => chars.as_str(),
        _ => rest,
    };
    Some((line[..key_len].to_string(), value.to_string()))
}

/// `parse_markdown(text)` -> preamble and blocks; `render_markdown(&parse_markdown(t)) == t` for any `t` (lossless).
#[must_use]
pub fn parse_markdown(text: &str) -> Parsed {
    let lines: Vec<&str> = text.split('\n').collect();
    let heads: Vec<usize> = lines
        .iter()
        .enumerate()
        .filter(|(_, l)| l.starts_with("### "))
        .map(|(i, _)| i)
        .collect();
    let pre_end = heads.first().copied().unwrap_or(lines.len());
    let mut blocks = Vec::new();
    for (bi, &h) in heads.iter().enumerate() {
        let end = heads.get(bi + 1).copied().unwrap_or(lines.len());
        let seg = &lines[h..end];
        let fields = seg[1..].iter().filter_map(|l| field_of(l)).collect();
        blocks.push(Block {
            raw: seg.join("\n"),
            title: seg[0]["### ".len()..].to_string(),
            fields,
        });
    }
    Parsed {
        preamble: lines[..pre_end].join("\n"),
        blocks,
        pre_end,
    }
}

/// `render_markdown(parsed)`.
#[must_use]
pub fn render_markdown(parsed: &Parsed) -> String {
    let mut parts: Vec<&str> = Vec::new();
    if parsed.pre_end > 0 {
        parts.push(&parsed.preamble);
    }
    parts.extend(parsed.blocks.iter().map(|b| b.raw.as_str()));
    parts.join("\n")
}

// ---------------------------------------------------------------------------------------------
// question packs
// ---------------------------------------------------------------------------------------------

/// The evidence quote a pack text shows: the first picked evidence of a group.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackEvidence<'a> {
    pub quote: &'a str,
    /// The evidence is the record text that does not contain the surface (`source == NO_SURFACE`).
    pub no_surface: bool,
}

/// What `pack_text` reads of a group.
#[derive(Debug, Clone)]
pub struct PackParts<'a> {
    /// `title_of(g)`.
    pub title: &'a str,
    /// `g["type_guess"]` (`unknown` is shown as `unknown type`).
    pub type_guess: &'a str,
    /// `len(g["docs"])`.
    pub docs: usize,
    /// `g["facts_alone"]`.
    pub facts_alone: i64,
    /// `len(g["owners"])`.
    pub owners: usize,
    /// `len(g["subjects"])`.
    pub subjects: usize,
    /// `pick_evidence(g, 1)[0]`, if any.
    pub evidence: Option<PackEvidence<'a>>,
}

/// `pack_text(g)`: one question text, at most [`PACK_TEXT_MAX`] characters (evidence truncated first).
#[must_use]
pub fn pack_text(p: &PackParts<'_>) -> String {
    let tg = if p.type_guess == "unknown" {
        "unknown type"
    } else {
        p.type_guess
    };
    let head = format!("{} ({tg}, {} doc(s)). ", p.title, p.docs);
    let tail = format!(
        " Answering promotes ~{} fact(s), binds ~{} owner(s) and ~{} subject(s).",
        p.facts_alone, p.owners, p.subjects
    );
    let mut q = String::new();
    if let Some(ev) = &p.evidence {
        let fixed = head.chars().count()
            + tail.chars().count()
            + " Record text (surface not in quote): \"\".".chars().count();
        let room =
            i64::try_from(PACK_TEXT_MAX).unwrap_or(i64::MAX) - i64::try_from(fixed).unwrap_or(i64::MAX);
        if room > 20 {
            let room = usize::try_from(room).unwrap_or(0);
            let label = if ev.no_surface {
                "Record text (surface not in quote)"
            } else {
                "Evidence"
            };
            let qt = if ev.quote.chars().count() <= room {
                ev.quote.to_string()
            } else {
                let mut cut: String = ev.quote.chars().take(room - 1).collect();
                cut.push('\u{2026}');
                cut
            };
            q = format!(" {label}: \"{qt}\".");
        }
    }
    format!("{head}{q}{tail}").chars().take(PACK_TEXT_MAX).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kind(r: Result<Option<Value>, Fault>) -> String {
        r.err().map_or_else(String::new, |f| f.message)
    }

    #[test]
    fn slugs() {
        assert_eq!(slugify("Ada L."), "ada-l");
        assert_eq!(slugify("!!!"), "entity");
        assert_eq!(slugify("-a-"), "a");
        assert_eq!(slugify("Caf\u{e9} Ledger"), "caf-ledger");
        assert_eq!(slugify("a--b"), "a-b");
        assert_eq!(slugify("\u{2a}\u{212a}"), "k");
    }

    #[test]
    fn types() {
        assert_eq!(canon_type(Some(" person ")).as_deref(), Some("Person"));
        assert_eq!(canon_type(Some("persons")), None);
        assert_eq!(canon_type(None), None);
        let letters: Vec<String> = type_letters().iter().map(|(k, t)| format!("{k}={t}")).collect();
        assert_eq!(
            letters,
            ["c=Concept", "p=Person", "j=Project", "s=Service", "t=Team"]
        );
    }

    #[test]
    fn answers() {
        assert_eq!(parse_answer("  ").ok(), Some(None));
        assert_eq!(
            parse_answer("new:Project:hydra:a:b:c").ok().flatten(),
            Some(json!({"action": "new", "type": "Project", "entity_id": "hydra", "definition": "a:b:c"}))
        );
        assert_eq!(
            parse_answer("alias:a b").ok().flatten(),
            Some(json!({"action": "alias", "entity_id": "a b"}))
        );
        assert_eq!(parse_answer("\u{212a}IP").ok().flatten(), None);
        assert_eq!(
            kind(parse_answer("new::x")),
            "unknown type ''; expected one of ['Concept', 'Person', 'Project', 'Service', 'Team']"
        );
        assert_eq!(
            kind(parse_answer("new:Project:")),
            "new: needs <Type>:<id>[:definition]"
        );
        assert_eq!(
            kind(parse_answer("new:Service:x/y")),
            "bad entity id 'x/y' (letters, digits, . _ - only)"
        );
        assert_eq!(kind(parse_answer("alias:")), "alias: needs an entity id");
        assert_eq!(
            answer_text(&json!({"action": "new", "type": "Team", "entity_id": "t", "definition": ""}))
                .ok()
                .as_deref(),
            Some("new:Team:t")
        );
        assert_eq!(
            answer_text(&json!({"action": "noise"})).ok().as_deref(),
            Some("noise")
        );
    }

    #[test]
    fn counts() {
        let b = Counts {
            open_clarifications: 5,
            staged_open: 4,
            owners_unresolved: 3,
        };
        let a = Counts {
            open_clarifications: 4,
            staged_open: 2,
            owners_unresolved: 2,
        };
        assert_eq!(
            format_counts(&b, &a, 2, 1, 2),
            "open clarifications 5 -> 4; open staged facts 4 -> 2 (moved 2 to facts); unresolved owners 3 -> 2 (bound 1 owner(s), 2 subject(s))"
        );
    }

    #[test]
    fn markdown_round_trip() {
        for t in [
            "",
            "x",
            "### A\r\nanswer: noise\r\n",
            "pre\n### A\nanswer:   spaced  \n###B no\n",
            "\n\n### A\nmembers: [\"A\"]\n",
        ] {
            assert_eq!(render_markdown(&parse_markdown(t)), t);
        }
        let p = parse_markdown("pre\n### A\nKey: no\nanswer:   spaced  \n");
        assert_eq!(p.preamble, "pre");
        assert_eq!(
            p.blocks[0].fields,
            vec![("answer".to_string(), "  spaced  ".to_string())]
        );
        let p = parse_markdown("### A\r\nanswer:\r\n");
        assert_eq!(p.blocks[0].title, "A\r");
        assert_eq!(p.blocks[0].fields, vec![("answer".to_string(), String::new())]);
    }

    #[test]
    fn attach() {
        let d = json!({"action": "new", "entity_id": "dara", "type": "Person"});
        let ext = json!({"name": "Dara Okoye", "ref": {"id": "g022"}});
        let Value::Object(d) = d else { return };
        let out = attach_external(d.clone(), Some("new:Person:dara"), Some(&ext)).unwrap_or_default();
        assert_eq!(out["name"], "Dara Okoye");
        assert_eq!(out["extra_aliases"], json!(["Dara Okoye"]));
        assert_eq!(out["external_ref"], json!({"id": "g022"}));
        assert_eq!(
            attach_external(d.clone(), Some("bogus"), Some(&ext)).unwrap_or_default(),
            d
        );
        assert_eq!(
            attach_external(d.clone(), None, Some(&ext)).unwrap_or_default(),
            d
        );
    }

    #[test]
    fn pack_text_cap() {
        let long = "q".repeat(900);
        let p = PackParts {
            title: "X",
            type_guess: "unknown",
            docs: 1,
            facts_alone: 0,
            owners: 0,
            subjects: 0,
            evidence: Some(PackEvidence {
                quote: &long,
                no_surface: false,
            }),
        };
        let t = pack_text(&p);
        assert!(t.chars().count() <= PACK_TEXT_MAX);
        assert!(t.starts_with("X (unknown type, 1 doc(s)).  Evidence: \"qqq"));
        assert!(t.contains('\u{2026}'));
        assert!(t.ends_with("and ~0 subject(s)."));
    }

    #[test]
    fn small_helpers() {
        assert_eq!(
            distinct(&["Hydra", "HYDRA ", "Hydra  Project"]),
            ["Hydra", "Hydra Project"]
        );
        assert_eq!(spans(Some("[\"a\", 1, \"b\"]")), ["a", "b"]);
        assert_eq!(spans(Some("{")), Vec::<String>::new());
        assert_eq!(one_line("a  b\n c", 220), "a b c");
        assert_eq!(one_line("abcdef", 4), "abc\u{2026}");
        assert!(
            slug_ok("A.b_c-d") && !slug_ok("a\n") && !slug_ok("-x") && !slug_ok("") && !slug_ok("\u{e9}")
        );
    }
}
