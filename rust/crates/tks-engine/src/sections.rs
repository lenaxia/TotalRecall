//! MS-1: the section a meeting-summary row stands in (blind audit #6 W2-04, a DEV set). A meeting summary groups its records under
//! topic lines (`SAR and Sentinel risk detectors goal`); XF-1 (`record_project`) takes such a line as a project container only when it
//! names a registered Project, so a row whose own text does not name its topic loses it (`The QLS teams responsible for creating the
//! golden dataset committed ...` reads as any golden dataset). The label is computed from the stored document text and the row's
//! quote: the nearest heading line above the quote ([`label`]), no model and no re-extraction. Stored in a sidecar,
//! `<corpus_out>/record_sections.json` (`{version, sections: {rec_id: label}}`), not a column: every read of `commitments` is `SELECT *`,
//! and a column would change every wire row. Written when a meeting's rows are applied ([`assign`], `commitments apply`), and for stored
//! rows by [`plan`] / [`apply`] / [`undo`] (`tks commitments sections plan|apply|undo`). Read by the recall (`recall.sections`), which
//! shows the label on a row whose claim does not already say it.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use tks_core::CollectBTree;

use serde_json::{Map, Value, json};
use tks_store::Store;
use tks_workspace::Workspace;

type Result<T> = std::result::Result<T, tks_core::Error>;

#[cfg(test)]
mod class_tests;
#[cfg(test)]
mod class_tests_b;

pub const SIDECAR: &str = "record_sections.json";
pub const VERSION: i64 = 1;
/// A label longer than this is cut (a heading is at most a line).
pub const LABEL_MAX: usize = 120;
/// The document types whose rows get a section label: meeting summaries (`record_project::CONVERSATION_TYPES`).
pub const MEETING_TYPES: [&str; 1] = crate::record_project::CONVERSATION_TYPES;

/// `<corpus_out>/record_sections.json`.
#[must_use]
pub fn sidecar_path(corpus_out: &Path) -> PathBuf {
    corpus_out.join(SIDECAR)
}

/// The stored labels, `rec_id -> label`; a missing or malformed file is empty.
#[must_use]
pub fn load(corpus_out: &Path) -> BTreeMap<String, String> {
    std::fs::read_to_string(sidecar_path(corpus_out))
        .ok()
        .and_then(|t| tks_core::json::parse_str(&t).ok())
        .and_then(|v: Value| v.get("sections").and_then(Value::as_object).cloned())
        .map(|m| {
            m.into_iter()
                .filter_map(|(k, v)| v.as_str().map(|s| (k, s.to_string())))
                .collect_btree()
        })
        .unwrap_or_default()
}

fn write(corpus_out: &Path, map: &BTreeMap<String, String>) -> Result<()> {
    let p = sidecar_path(corpus_out);
    if map.is_empty() && !p.exists() {
        return Ok(());
    }
    std::fs::create_dir_all(corpus_out).map_err(io)?;
    let secs: Map<String, Value> = map.iter().map(|(k, v)| (k.clone(), json!(v))).collect();
    let body = tks_core::pyjson::dumps_indent(&json!({"version": VERSION, "sections": secs}), 1);
    let tmp = p.with_extension(format!("json.tmp{}", std::process::id()));
    private_write(&tmp, body.as_bytes())?;
    std::fs::rename(&tmp, &p).map_err(io)
}

/// Write a file readable by its owner only: the labels quote private documents, like the passes files.
fn private_write(p: &Path, body: &[u8]) -> Result<()> {
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
    std::io::Write::write_all(&mut o.open(p).map_err(io)?, body).map_err(io)
}

#[allow(clippy::needless_pass_by_value)] // used as `map_err(io)`
fn io(e: std::io::Error) -> tks_core::Error {
    tks_core::Error::new(tks_core::ErrorCode::Internal, format!("record sections: {e}"))
}

/// Is the document a meeting summary (`type` of its manifest entry)?
#[must_use]
pub fn is_meeting(meta: &Value) -> bool {
    meta.get("type")
        .and_then(Value::as_str)
        .is_some_and(|t| MEETING_TYPES.contains(&t))
}

/// The section label of `quote` in a meeting summary's `text`: the nearest heading line above the quote's line (a Markdown heading, a
/// bold line, or a plain-text topic line: a capitalised line of at most [`LABEL_MAX`] characters with no sentence stop, the way a
/// summary writes its topics), when that line is no recording time (`00:53:25 [02:06 PM - 03:00 PM EST]`), no section name every
/// meeting has ([`GENERIC`]), no bare name, no sentence, and no item of a list whose layout was lost ([`in_a_list`]). The search stops
/// at the first heading-like line: a row under a list item has no label.
#[must_use]
pub fn label(text: &str, quote: Option<&str>) -> Option<String> {
    let q = tks_chunker::norm_ws(quote?);
    if q.is_empty() {
        return None;
    }
    let (pos, _) = tks_chunker::locate(text, &q, 0)?;
    let lines: Vec<&str> = text.split('\n').collect();
    let (mut at, mut qi) = (0usize, 0usize);
    for (i, ln) in lines.iter().enumerate() {
        let n = ln.chars().count() + 1;
        if at + n > pos {
            qi = i;
            break;
        }
        at += n;
    }
    // an attendee block is no topic and ends the one above it (`Internal participants9/9 joined NAME ...`)
    if participants(lines[qi]) {
        return None;
    }
    // a quote that opens a heading line stands under that heading, not the one before it, when the line is laid out as a heading
    // (prose follows it); a line of an action table (`Ship the Larch fix` / `TBD`) stays an item
    let from = if pos == at && heading_at(&lines, qi).is_some() && prose_follows(&lines, qi) {
        qi + 1
    } else {
        qi
    };
    let mut found = None;
    for i in (0..from).rev() {
        if participants(lines[i]) {
            return None;
        }
        if let Some(l) = heading_at(&lines, i) {
            found = Some((i, l));
            break;
        }
    }
    let (i, l) = found?;
    let c: Vec<char> = l.chars().collect();
    let clock = c.first().is_some_and(char::is_ascii_digit) && c.iter().take(3).any(|x| *x == ':');
    if clock || generic(&l) || name_only(&l) || sentence(&l) || glued_items(&l) || in_a_list(&lines, i, &l) {
        return None;
    }
    Some(l)
}

/// Line `i` as a heading: [`heading_line`], or a line that starts with no capital (`.com versus .edu naming`, `iOS rollout`) but is
/// laid out as one ([`layout_heading`]).
fn heading_at(lines: &[&str], i: usize) -> Option<String> {
    heading_line(lines[i]).or_else(|| layout_heading(lines, i))
}

/// A heading whose first character is no capital or digit, told by its layout rather than its first character (MS-1b): a short line
/// of at least two words with no sentence stop, after a paragraph that ends with one (or a blank line after it) and before a longer
/// paragraph that ends with one; no list item, table row, `key: value` line or sentence (a wrapped prose line is passed over, and the
/// search goes on to the heading above it).
fn layout_heading(lines: &[&str], i: usize) -> Option<String> {
    let t = lines[i].trim();
    let n = t.chars().count();
    let first = t.chars().next()?;
    if first.is_uppercase()
        || first.is_ascii_digit()
        || !(3..=LABEL_MAX).contains(&n)
        || t.split_whitespace().count() < 2
        || !t.chars().any(char::is_alphabetic)
        || t.ends_with(['.', '!', '?', ';', ':', ','])
        || t.starts_with(['-', '*', '•', '>', '|', '#', '+'])
        || t.contains('|')
        || t.contains(": ")
        || sentence(t)
    {
        return None;
    }
    let prev = lines[..i]
        .iter()
        .rev()
        .map(|x| x.trim())
        .find(|x| !x.is_empty())?;
    (prev.ends_with(['.', '!', '?']) && prose_follows(lines, i)).then(|| t.to_string())
}

/// The next non-empty line after line `i` is a paragraph: longer than line `i` and ending with a sentence stop.
fn prose_follows(lines: &[&str], i: usize) -> bool {
    let n = lines[i].trim().chars().count();
    lines[i + 1..]
        .iter()
        .map(|x| x.trim())
        .find(|x| !x.is_empty())
        .is_some_and(|x| x.ends_with(['.', '!', '?']) && x.chars().count() > n)
}

/// An attendee block (`Internal participants`, `Attendees: ...`, `Participants12/30 joined`, `9/9 joined`): meeting metadata, never
/// a topic. A heading that goes on with words (`Participants feedback on Larch`) is no such block.
fn participants(ln: &str) -> bool {
    let t = ln.trim().to_lowercase();
    let t = t
        .strip_prefix("internal ")
        .or_else(|| t.strip_prefix("external "))
        .unwrap_or(&t);
    let keyed = ["participants", "attendees", "attendance", "invitees"]
        .iter()
        .any(|k| {
            t.strip_prefix(k).is_some_and(|r| {
                r.is_empty()
                    || r.starts_with(|c: char| c.is_ascii_digit() || matches!(c, ':' | '(' | '-' | '/'))
            })
        });
    keyed || joined_count(t)
}

/// `4/14 joined`: the attendance count of a meeting tool.
fn joined_count(t: &str) -> bool {
    let mut it = t.splitn(2, ' ');
    let (Some(a), Some(b)) = (it.next(), it.next()) else {
        return false;
    };
    let mut ab = a.splitn(2, '/');
    let num = |x: Option<&str>| x.is_some_and(|x| !x.is_empty() && x.chars().all(|c| c.is_ascii_digit()));
    num(ab.next()) && num(ab.next()) && b.starts_with("joined")
}

/// Two `key: value` items of a list glued by a lost line break (`North and East: weekly refreshSouth: daily refresh`): the line is a
/// list line, not a heading. A glue point is a lower-case letter followed by a capital inside one word; both sides hold `: `.
fn glued_items(l: &str) -> bool {
    let c: Vec<char> = l.chars().collect();
    let mut segs = Vec::new();
    let mut start = 0;
    for k in 1..c.len().saturating_sub(1) {
        if c[k - 1].is_alphabetic() && c[k].is_lowercase() && c[k + 1].is_uppercase() {
            segs.push(c[start..=k].iter().collect::<String>());
            start = k + 1;
        }
    }
    segs.push(c[start..].iter().collect::<String>());
    segs.iter().filter(|s| s.contains(": ")).count() >= 2
}

/// A heading-like line, its text: `# text`, `**text**`, or a capitalised line of at most [`LABEL_MAX`] characters that holds a
/// letter and ends with no sentence stop, is no list item, no table row and no `key: value` line.
/// The head lines of a source document (`Id: ...`, `Subject: ...`): metadata, not a section.
const HEAD_KEYS: [&str; 10] = [
    "Source", "Id", "Subject", "From", "Date", "To", "Cc", "Channel", "Url", "Title",
];

fn heading_line(ln: &str) -> Option<String> {
    let t = ln.trim();
    let t = t.trim_start_matches('#').trim();
    let t = t
        .strip_prefix("**")
        .and_then(|x| x.strip_suffix("**"))
        .unwrap_or(t)
        .trim();
    let n = t.chars().count();
    if !(3..=LABEL_MAX).contains(&n) || !t.chars().any(char::is_alphabetic) {
        return None;
    }
    let first = t.chars().next()?;
    if !(first.is_uppercase() || first.is_ascii_digit())
        || t.ends_with(['.', '!', '?', ';', ':', ','])
        || t.starts_with(['-', '*', '•', '>', '|'])
        || t.contains('|')
        || HEAD_KEYS
            .iter()
            .any(|k| t.strip_prefix(k).is_some_and(|r| r.starts_with(':')))
    {
        return None;
    }
    Some(t.to_string())
}

/// A section name every meeting has (`Decisions`, `Action items`, `Next steps`): it says nothing about the topic.
const GENERIC: [&str; 25] = [
    "decisions",
    "decision",
    "action items",
    "action item",
    "actions",
    "next steps",
    "summary",
    "notes",
    "key points",
    "takeaways",
    "key takeaways",
    "discussion",
    "open questions",
    "follow-ups",
    "follow ups",
    "followups",
    "agenda",
    "attendees",
    "overview",
    "updates",
    "highlights",
    "risks",
    "announcements",
    "meeting summary",
    "meeting notes",
];

/// One or two capitalised words and nothing else (`Ysolde`, `Caspian Rook`): in a meeting summary an owner cell of an action table
/// whose layout was lost, or a person's own section; the row's owner says who, and the label would name the wrong one.
fn name_only(l: &str) -> bool {
    let w: Vec<&str> = l.split(' ').collect();
    w.len() <= 2
        && w.iter().all(|x| {
            let mut c = x.chars();
            c.next().is_some_and(char::is_uppercase)
                && x.chars().all(|y| y.is_alphabetic() || y == '\'' || y == '-')
        })
}

/// A line with a finite verb (`Audit work will be handled by Ana`, `Two key risks were identified`) is a sentence whose
/// final stop is missing, not a heading.
fn sentence(l: &str) -> bool {
    const VERBS: [&str; 16] = [
        "will", "is", "are", "was", "were", "has", "have", "had", "should", "must", "can", "cannot", "did",
        "does", "do", "would",
    ];
    l.split(|c: char| !c.is_alphanumeric())
        .any(|w| VERBS.contains(&w.to_lowercase().as_str()))
}

/// A section every meeting has, in its exact name ([`GENERIC`]) or decorated (MS-1b): a heading led by a generic head word
/// ([`GENERIC_HEADS`]: `Open questions and unresolved items`, `Next steps and follow-up sessions`, `Miscellaneous observations`) or
/// about the meeting itself (`Meeting context and purpose`, `Logistics and attendance`, `Introductions and background`), whose every
/// other word is a word of such sections ([`META_WORDS`]). One word naming a subject keeps the label (`Open questions on Larch
/// billing`, `Next sprint planning`, `Action items review`, `Background and architecture`).
fn generic(l: &str) -> bool {
    let k: String = l
        .to_lowercase()
        .trim_matches(|c: char| !c.is_alphanumeric())
        .to_string();
    if GENERIC.contains(&k.as_str()) {
        return true;
    }
    let words: Vec<&str> = k
        .split(|c: char| {
            c.is_whitespace() || matches!(c, '/' | ',' | '&' | '+' | ':' | '(' | ')' | '—' | '–')
        })
        .map(|w| w.trim_matches(|c: char| !c.is_alphanumeric()))
        .filter(|w| !w.is_empty() && !LINK_WORDS.contains(w))
        .collect();
    words.first().is_some_and(|w| GENERIC_HEADS.contains(w))
        && words
            .iter()
            .all(|w| META_WORDS.contains(w) || GENERIC_HEADS.contains(w))
}

/// Words that join the parts of a heading.
const LINK_WORDS: [&str; 7] = ["and", "of", "the", "for", "a", "an", "to"];

/// The words that lead a generic section's heading: the head words of [`GENERIC`], a catch-all (`Miscellaneous`, `Other`,
/// `Closing`) or the meeting itself (`Meeting`, `Logistics`, `Introductions`, `Context`, `Background`).
const GENERIC_HEADS: [&str; 37] = [
    "decisions",
    "decision",
    "action",
    "actions",
    "next",
    "summary",
    "notes",
    "key",
    "takeaways",
    "discussion",
    "open",
    "follow-up",
    "follow-ups",
    "followup",
    "followups",
    "follow",
    "agenda",
    "attendees",
    "overview",
    "updates",
    "highlights",
    "risks",
    "announcements",
    "meeting",
    "miscellaneous",
    "misc",
    "other",
    "closing",
    "logistics",
    "introductions",
    "introduction",
    "background",
    "context",
    "participants",
    "housekeeping",
    "wrap-up",
    "questions",
];

/// The other words of a generic section's heading: they name the meeting's own parts, no subject.
const META_WORDS: [&str; 34] = [
    "items",
    "item",
    "steps",
    "step",
    "points",
    "questions",
    "question",
    "unresolved",
    "observations",
    "sessions",
    "session",
    "coordination",
    "timeline",
    "purpose",
    "format",
    "structure",
    "attendance",
    "remarks",
    "comments",
    "topics",
    "business",
    "up",
    "ups",
    "meetings",
    "next",
    "open",
    "agenda",
    "overview",
    "logistics",
    "context",
    "background",
    "introductions",
    "summary",
    "notes",
];

/// A short unpunctuated line next to other such lines (or `cell | cell` rows) is an item of a list whose layout was lost (`Run Larch
/// load testsYsolde | This morning`), not a heading: the line after it is a row or another item, the two lines above it are items, or
/// its end glues two cells (`... rolloutCaspian`, `... deployedTBD`).
fn in_a_list(lines: &[&str], i: usize, l: &str) -> bool {
    let lc: Vec<char> = l.chars().collect();
    // the word that holds the glue point starts in lower case (`testsYsolde`): a CamelCase name (`SiteBuild`) is one word
    let word_start = |k: usize| {
        lc[..=k]
            .iter()
            .rev()
            .take_while(|c| !c.is_whitespace())
            .last()
            .is_some_and(|c| !c.is_uppercase())
    };
    let glued = lc.windows(2).enumerate().any(|(k, w)| {
        (w[0].is_lowercase() || w[0] == ')')
            && w[1].is_uppercase()
            && lc.len() - k > 2
            && lc[k + 1..].iter().all(|c| c.is_alphabetic())
            && word_start(k)
    });
    if glued {
        return true;
    }
    let short_item = |x: &str| {
        x.chars().count() <= 70
            && x.chars().next().is_some_and(char::is_uppercase)
            && !x.ends_with(['.', '!', '?', ':', ';'])
            && !x.starts_with(['-', '*', '#', '•'])
    };
    let above: Vec<&str> = lines[..i]
        .iter()
        .rev()
        .map(|x| x.trim())
        .filter(|x| !x.is_empty())
        .take(2)
        .collect();
    let (prev, prev2) = (above.first().copied(), above.get(1).copied());
    let item = |x: Option<&str>| x.is_some_and(|x| x.contains(" | ") || short_item(x));
    let Some(next) = lines[i + 1..].iter().map(|x| x.trim()).find(|x| !x.is_empty()) else {
        return false;
    };
    // a heading is followed by its text; a line with no stop after another such line is the next item
    let unstopped = |x: &str| {
        x.chars().next().is_some_and(char::is_uppercase)
            && !x.ends_with(['.', '!', '?', ':', ';'])
            && !x.starts_with(['-', '*', '#', '•'])
    };
    next.contains(" | ")
        || (unstopped(l) && unstopped(next) && next.chars().count() > 3)
        || (short_item(l) && (prev.is_some_and(|p| p.contains(" | ")) || (item(prev) && item(prev2))))
}

/// At `commitments apply` of one document: the labels of its applied rows (`(rec_id, quote)`), written to the sidecar (a row with no
/// label loses a stored one). A document that is no meeting summary changes nothing. -> rows whose stored label changed.
///
/// # Errors
/// The sidecar cannot be written.
pub fn assign(ws: &Workspace, text: &str, meta: &Value, rows: &[(String, String)]) -> Result<usize> {
    if rows.is_empty() || !is_meeting(meta) {
        return Ok(0);
    }
    let out = ws.corpus_out();
    let mut map = load(&out);
    let mut n = 0;
    for (rid, quote) in rows {
        let new = label(text, Some(quote));
        if map.get(rid) != new.as_ref() {
            n += 1;
            match new {
                Some(l) => map.insert(rid.clone(), l),
                None => map.remove(rid),
            };
        }
    }
    if n > 0 {
        write(&out, &map)?;
    }
    Ok(n)
}

/// The label every stored row of a meeting summary should carry, from the newest revision text that holds its quote (the manifest's
/// file when the store keeps no revision), against the sidecar: `{rows: [{rec_id, doc, label, old}] (only changes), counts: {rows,
/// meeting_rows, labelled, set, changed, cleared}}`. Reads only.
///
/// # Errors
/// A store error.
pub fn plan(store: &dyn Store, ws: &Workspace) -> Result<Value> {
    let man = crate::extract::load_manifest(ws).unwrap_or_default();
    let cur = load(&ws.corpus_out());
    let has_rev = store.has_table("document_revisions")?;
    let mut by_doc: BTreeMap<String, Vec<(String, String)>> = BTreeMap::new();
    let all = store.query(
        "SELECT rec_id, source_doc, quote FROM commitments ORDER BY rec_id",
        &[],
    )?;
    for r in &all {
        let g = |k: &str| r.get(k).and_then(Value::as_str).unwrap_or("").to_string();
        by_doc
            .entry(g("source_doc"))
            .or_default()
            .push((g("rec_id"), g("quote")));
    }
    let (mut meeting_rows, mut labelled) = (0usize, 0usize);
    let (mut set, mut changed, mut cleared) = (0usize, 0usize, 0usize);
    let mut rows = Vec::new();
    for (sd, recs) in &by_doc {
        let key = sd.strip_suffix(".md").unwrap_or(sd);
        let Some(meta) = man.get(key).or_else(|| man.get(sd.as_str())) else {
            continue;
        };
        if !is_meeting(meta) {
            continue;
        }
        let mut texts: Vec<String> = Vec::new();
        if has_rev {
            for r in store.query(
                "SELECT text FROM document_revisions WHERE doc_id=? ORDER BY revision DESC",
                &[json!(key)],
            )? {
                texts.push(r.get("text").and_then(Value::as_str).unwrap_or("").to_string());
            }
        }
        if texts.is_empty()
            && let Ok(t) = crate::extract::doc_text(ws, meta)
        {
            texts.push(t);
        }
        for (rid, quote) in recs {
            meeting_rows += 1;
            let new = texts.iter().find_map(|t| label(t, Some(quote)));
            labelled += usize::from(new.is_some());
            let old = cur.get(rid);
            if old == new.as_ref() {
                continue;
            }
            match (&new, old) {
                (Some(_), None) => set += 1,
                (Some(_), Some(_)) => changed += 1,
                (None, _) => cleared += 1,
            }
            rows.push(json!({"rec_id": rid, "doc": key, "label": new, "old": old}));
        }
    }
    Ok(
        json!({"version": VERSION, "rows": rows, "counts": {"rows": all.len(), "meeting_rows": meeting_rows, "labelled": labelled,
               "set": set, "changed": changed, "cleared": cleared}}),
    )
}

/// Write a [`plan`]'s labels to the sidecar, after saving the sidecar as it was to `undo_file` (`{version, existed, sections}`).
/// A row whose stored label is no longer the plan's `old` is skipped and counted. -> `{applied, skipped, sidecar, undo_file}`.
///
/// # Errors
/// The undo file or the sidecar cannot be written.
pub fn apply(ws: &Workspace, plan: &Value, undo_file: &Path) -> Result<Value> {
    let out = ws.corpus_out();
    let before = load(&out);
    let existed = sidecar_path(&out).exists();
    let saved: Map<String, Value> = before.iter().map(|(k, v)| (k.clone(), json!(v))).collect();
    if let Some(d) = undo_file.parent() {
        std::fs::create_dir_all(d).map_err(io)?;
    }
    private_write(
        undo_file,
        tks_core::pyjson::dumps_indent(
            &json!({"version": VERSION, "existed": existed, "sections": saved}),
            1,
        )
        .as_bytes(),
    )?;
    let mut map = before;
    let (mut applied, mut skipped) = (0usize, 0usize);
    for r in plan.get("rows").and_then(Value::as_array).into_iter().flatten() {
        let Some(rid) = r.get("rec_id").and_then(Value::as_str) else {
            continue;
        };
        if map.get(rid).map(String::as_str) != r.get("old").and_then(Value::as_str) {
            skipped += 1;
            continue;
        }
        match r.get("label").and_then(Value::as_str) {
            Some(l) => map.insert(rid.to_string(), l.to_string()),
            None => map.remove(rid),
        };
        applied += 1;
    }
    write(&out, &map)?;
    Ok(
        json!({"applied": applied, "skipped": skipped, "sidecar": sidecar_path(&out).display().to_string(),
              "undo_file": undo_file.display().to_string()}),
    )
}

/// Restore the sidecar an [`apply`] saved (removed when there was none). -> `{restored}` (labels).
///
/// # Errors
/// The undo file cannot be read, or the sidecar written.
pub fn undo(ws: &Workspace, undo_file: &Path) -> Result<Value> {
    let t = std::fs::read_to_string(undo_file).map_err(io)?;
    let v: Value = tks_core::json::parse_str(&t).map_err(|e| {
        tks_core::Error::new(
            tks_core::ErrorCode::InvalidRequest,
            format!("record sections undo: {e}"),
        )
    })?;
    let out = ws.corpus_out();
    let map: BTreeMap<String, String> = v
        .get("sections")
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
        .filter_map(|(k, x)| x.as_str().map(|s| (k.clone(), s.to_string())))
        .collect_btree();
    if v.get("existed").and_then(Value::as_bool) == Some(false) {
        let p = sidecar_path(&out);
        if p.exists() {
            std::fs::remove_file(p).map_err(io)?;
        }
    } else {
        write(&out, &map)?;
    }
    Ok(json!({"restored": map.len()}))
}
