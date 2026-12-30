//! Document addressing helpers (`tks/doccat.py`, the pure functions).

use crate::tokens::{stem, tokenize};
use std::collections::HashSet;
use tks_textnorm::{casefold, is_py_space};

/// `source_doc` -> the document key (a trailing `.md`, lower case, is not part of it).
#[must_use]
pub fn doc_key(doc: Option<&str>) -> String {
    let d = doc.unwrap_or("");
    d.strip_suffix(".md").unwrap_or(d).to_string()
}

/// `row_doc`: the document id of a fact / staged fact / commitment row: its `doc_id` column (storage migration 5) when set, else
/// [`doc_key`] of its `source_doc`.
#[must_use]
pub fn row_doc(doc_id: Option<&str>, source_doc: Option<&str>) -> String {
    match doc_id {
        Some(d) if !d.is_empty() => d.to_string(),
        _ => doc_key(source_doc),
    }
}

use tks_textnorm::py_strip;

/// `^([A-Za-z][A-Za-z0-9_-]{0,30}):[ \t]*(.*)$` on one line: `(name, value)`.
fn header_line(line: &str) -> Option<(&str, &str)> {
    let b = line.as_bytes();
    if !b.first().is_some_and(u8::is_ascii_alphabetic) {
        return None;
    }
    let mut n = 1;
    while n < b.len() && (b[n].is_ascii_alphanumeric() || b[n] == b'_' || b[n] == b'-') {
        n += 1;
    }
    if n > 31 || b.get(n) != Some(&b':') {
        return None;
    }
    let rest = line[n + 1..].trim_start_matches([' ', '\t']);
    Some((&line[..n], rest))
}

/// `(title, source_type)` from the first characters of a document: the `Subject:` / `Title:` header line, else the first
/// Markdown heading, else the first non-empty line (at most 200 characters, whitespace collapsed); `Source:` header.
#[must_use]
pub fn head_of(text: &str) -> (Option<String>, Option<String>) {
    let norm = text.replace("\r\n", "\n").replace('\r', "\n");
    let lines: Vec<&str> = norm.split('\n').collect();
    let mut header: Vec<(String, String)> = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        let Some((k, v)) = header_line(lines[i]) else {
            break;
        };
        let key = casefold(py_strip(k));
        let val = py_strip(v).to_string();
        match header.iter_mut().find(|(hk, _)| *hk == key) {
            Some(slot) => slot.1 = val,
            None => header.push((key, val)),
        }
        i += 1;
    }
    let get = |k: &str| {
        header
            .iter()
            .find(|(hk, _)| hk == k)
            .map(|(_, v)| v.as_str())
            .filter(|v| !v.is_empty())
    };
    let source_type = get("source").map(str::to_string);
    let mut title: Option<String> = get("subject").or_else(|| get("title")).map(str::to_string);
    if title.is_none() {
        let body: Vec<&str> = lines[i..]
            .iter()
            .map(|l| py_strip(l))
            .filter(|l| !py_strip(l.trim_matches('#')).is_empty())
            .collect();
        for ln in body.iter().take(40) {
            if ln.starts_with('#') {
                let t = py_strip(ln.trim_start_matches('#'));
                if !t.is_empty() {
                    title = Some(t.to_string());
                    break;
                }
            }
        }
        if title.is_none() {
            title = body.first().map(|s| (*s).to_string());
        }
    }
    let title = title.and_then(|t| {
        let collapsed = t
            .split(is_py_space)
            .filter(|w| !w.is_empty())
            .collect::<Vec<_>>()
            .join(" ");
        let cut: String = collapsed.chars().take(200).collect();
        if cut.is_empty() { None } else { Some(cut) }
    });
    (title, source_type)
}

/// Token based title test: every query token has a title token with the same stem, or a title token that starts with it
/// (length >= 3); a title token also stands for two adjacent title tokens joined (`kick off` is `kickoff`). No query tokens
/// match every title; a missing title matches nothing.
#[must_use]
pub fn title_matches(title: Option<&str>, query_tokens: &[String]) -> bool {
    if query_tokens.is_empty() {
        return true;
    }
    let Some(title) = title.filter(|t| !t.is_empty()) else {
        return false;
    };
    let ts = tokenize(title);
    let mut forms: Vec<String> = ts.clone();
    forms.extend(ts.windows(2).map(|w| format!("{}{}", w[0], w[1])));
    let stems: HashSet<String> = forms.iter().map(|t| stem(t)).collect();
    query_tokens.iter().all(|q| {
        stems.contains(&stem(q))
            || (q.chars().count() >= 3 && forms.iter().any(|t| t.starts_with(q.as_str())))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys() {
        assert_eq!(doc_key(Some("ms-1.md")), "ms-1");
        assert_eq!(doc_key(Some("x.MD")), "x.MD");
        assert_eq!(doc_key(Some("a.md.md")), "a.md");
        assert_eq!(doc_key(None), "");
    }

    #[test]
    fn head() {
        let (t, s) = head_of("Source: email\nSubject:  Weekly   sync \n\nbody");
        assert_eq!((t.as_deref(), s.as_deref()), (Some("Weekly sync"), Some("email")));
        let (t, s) = head_of("# Plan\n\ntext");
        assert_eq!((t.as_deref(), s), (Some("Plan"), None));
        let (t, _) = head_of("\n\n  first line  \nsecond");
        assert_eq!(t.as_deref(), Some("first line"));
        assert_eq!(head_of("").0, None);
        assert_eq!(head_of("Subject:\n").0, None);
        let long = "x".repeat(300);
        assert_eq!(head_of(&long).0.map(|t| t.len()), Some(200));
        // a key longer than 31 characters is no header
        let key = "k".repeat(32);
        assert_eq!(
            head_of(&format!("{key}: v")).0.as_deref(),
            Some("kkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkk: v")
        );
    }

    #[test]
    fn titles() {
        let q = |s: &str| tokenize(s);
        assert!(title_matches(Some("Quarterly Review"), &q("review quarterly")));
        assert!(title_matches(Some("Project Kick Off"), &q("kickoff")));
        assert!(title_matches(Some("Planning meeting"), &q("plan")));
        assert!(!title_matches(Some("Planning"), &q("zzz")));
        assert!(!title_matches(None, &q("plan")));
        assert!(title_matches(None, &[]));
    }
}
