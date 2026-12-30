//! Rule `template` (DECISIONS RX-2): template and boilerplate text is not an open action of its own.
//!
//! A line that repeats verbatim (URLs removed, case and punctuation folded) in at least [`TEMPLATE_MIN_DOCS`] documents of at least
//! [`TEMPLATE_MIN_THREADS`] different threads (titles without `Re:` / `Fw:`) is text of a template or a mass message: a
//! standard instruction (`once your fix is ready, submit it for verification`), a footer, a broadcast status line. An open action,
//! blocker or milestone whose quote is such a line, and that names nothing specific (no digit: no date, number or id), gets the flag
//! `template`. It is also hidden (`noise`) when its document has another open item that is not template text: that item is the
//! document's own ask, the template line only repeats the process. A template line that is the only open item of its document
//! stays visible, flagged. A placeholder line (`{{name}}`, `[insert date]`, `<your team>`, `MM/DD/YYYY`, `XX/XX`) is a field
//! nobody filled in: flagged and hidden.
//!
//! The rule counts documents, never phrases: it holds no word list of a data set. Everything it changes is in the reversible
//! commitment sidecar (`commitments fix undo`).

use std::collections::{BTreeMap, BTreeSet, HashMap};

use serde_json::Map;
use tks_dates::pyre::Regex;
use tks_store::Row;

use crate::rules::{Change, Changes, s, set_flag};
use crate::{OPEN, flags_of, hidden_reason};

/// Documents a line must repeat in.
pub const TEMPLATE_MIN_DOCS: usize = 5;
/// Different threads (titles) those documents must belong to.
pub const TEMPLATE_MIN_THREADS: usize = 4;
/// Words a line (and a quote) needs to count: shorter lines are headings and labels.
pub const TEMPLATE_MIN_WORDS: usize = 6;
pub const TEMPLATE_FLAG: &str = "template";
const KINDS: [&str; 3] = ["action", "blocker", "milestone"];

/// One document as the rule reads it.
#[derive(Debug, Clone)]
pub struct DocText {
    pub doc: String,
    pub title: String,
    pub text: String,
}

fn placeholder_rx() -> &'static Regex {
    static P: std::sync::OnceLock<Regex> = std::sync::OnceLock::new();
    P.get_or_init(|| {
        Regex::new_py(
            r"\{\{[^{}\n]{1,40}\}\}|\[(?:insert|enter|add|your|fill in)\b[^\]\n]{0,40}\]|<(?:insert|enter|add|your|fill in)\b[^<>\n]{0,40}>|\b(?:YYYY-MM-DD|MM/DD/YYYY|DD/MM/YYYY|MM/DD/YY|MM/DD)\b|\bXX+(?:/XX+)+\b",
            false,
        )
        .unwrap_or_else(|_| Regex::never())
    })
}

/// True when `text` carries a fill-in placeholder.
#[must_use]
pub fn has_placeholder(text: &str) -> bool {
    let t: Vec<char> = text.chars().collect();
    placeholder_rx().search(&t).is_some()
}

/// The comparison form of a line or a quote: lower case, URLs removed, every run of non-word characters one space.
#[must_use]
pub fn line_key(text: &str) -> String {
    let mut out = String::new();
    for w in text.split_whitespace() {
        let lw = w.to_lowercase();
        if lw.starts_with("http://")
            || lw.starts_with("https://")
            || lw.starts_with("(http")
            || lw.starts_with("<http")
        {
            continue;
        }
        let mut cur = String::new();
        for c in lw.chars() {
            if c.is_alphanumeric() || c == '_' {
                cur.push(c);
            } else if !cur.is_empty() {
                if !out.is_empty() {
                    out.push(' ');
                }
                out.push_str(&std::mem::take(&mut cur));
            }
        }
        if !cur.is_empty() {
            if !out.is_empty() {
                out.push(' ');
            }
            out.push_str(&cur);
        }
    }
    out
}

/// A thread title: lower case, leading `Re:` / `Fw:` / `Fwd:` removed.
#[must_use]
pub fn thread_of(title: &str) -> String {
    let mut t = title.trim().to_lowercase();
    loop {
        let before = t.clone();
        for p in ["re:", "fw:", "fwd:", "aw:", "wg:"] {
            if let Some(rest) = t.strip_prefix(p) {
                t = rest.trim_start().to_string();
            }
        }
        if t == before {
            return t;
        }
    }
}

/// The title of a document: the manifest title, else its first `Subject:` / `Title:` line, else its id.
#[must_use]
pub fn title_of(doc: &str, manifest_title: Option<&str>, text: &str) -> String {
    if let Some(t) = manifest_title.filter(|t| !t.trim().is_empty()) {
        return t.to_string();
    }
    for line in text.lines().take(40) {
        for k in ["Subject:", "Title:"] {
            if let Some(v) = line.strip_prefix(k)
                && !v.trim().is_empty()
            {
                return v.trim().to_string();
            }
        }
    }
    doc.to_string()
}

/// The lines of every document that repeat as template text: line key -> (documents, threads).
#[must_use]
pub fn template_lines(docs: &[DocText]) -> HashMap<String, (usize, usize)> {
    let mut seen: HashMap<String, (BTreeSet<&str>, BTreeSet<String>)> = HashMap::new();
    for d in docs {
        let thread = thread_of(&d.title);
        let mut mine: BTreeSet<String> = BTreeSet::new();
        for line in d.text.lines() {
            let k = line_key(line);
            if k.split(' ').count() >= TEMPLATE_MIN_WORDS {
                mine.insert(k);
            }
        }
        for k in mine {
            let e = seen.entry(k).or_default();
            e.0.insert(d.doc.as_str());
            e.1.insert(thread.clone());
        }
    }
    seen.into_iter()
        .filter(|(_, (ds, ts))| ds.len() >= TEMPLATE_MIN_DOCS && ts.len() >= TEMPLATE_MIN_THREADS)
        .map(|(k, (ds, ts))| (k, (ds.len(), ts.len())))
        .collect()
}

fn open_item(r: &Row) -> bool {
    KINDS.contains(&s(r, "kind").unwrap_or(""))
        && OPEN.contains(&s(r, "status").unwrap_or(""))
        && hidden_reason(s(r, "flags")).is_none()
}

/// `rule_template(docs, rows, canonical)`: the template flag (and `noise` where the document has its own ask) on open items that are template
/// text. `docs` are the documents the rows come from, keyed like `doc_key(source_doc)`.
#[must_use]
pub fn rule_template(
    docs: &[DocText],
    rows: &[Row],
    canonical: &BTreeSet<String>,
    doc_key: &dyn Fn(&str) -> String,
) -> Changes {
    let lines = template_lines(docs);
    let text_of: HashMap<&str, &DocText> = docs.iter().map(|d| (d.doc.as_str(), d)).collect();
    let mut by_doc: BTreeMap<String, Vec<&Row>> = BTreeMap::new();
    // a row that stands for hidden copies of itself (rule `duplicate`) is one item followed from document to document, not a template
    for r in rows
        .iter()
        .filter(|r| open_item(r) && !canonical.contains(s(r, "rec_id").unwrap_or("")))
    {
        by_doc
            .entry(doc_key(s(r, "source_doc").unwrap_or("")))
            .or_default()
            .push(r);
    }
    let mut out = Vec::new();
    for (doc, items) in &by_doc {
        let doc_lines: Vec<String> = text_of
            .get(doc.as_str())
            .map_or_else(Vec::new, |d| d.text.lines().map(line_key).collect());
        let mut verdict: Vec<(&Row, Option<String>, bool)> = Vec::new(); // row, evidence, placeholder
        for r in items {
            let quote = s(r, "quote").unwrap_or("");
            if has_placeholder(quote) {
                verdict.push((r, Some("a placeholder nobody filled in".to_string()), true));
                continue;
            }
            let q = line_key(quote);
            if q.split(' ').count() < TEMPLATE_MIN_WORDS || q.chars().any(|c| c.is_ascii_digit()) {
                verdict.push((r, None, false));
                continue;
            }
            let hit = doc_lines.iter().find_map(|l| {
                if l.contains(q.as_str()) {
                    lines.get(l).copied()
                } else {
                    None
                }
            });
            verdict.push((
                r,
                hit.map(|(nd, nt)| format!("the same line in {nd} documents of {nt} threads")),
                false,
            ));
        }
        let own_ask = verdict.iter().any(|(_, ev, _)| ev.is_none());
        for (r, ev, placeholder) in verdict {
            let Some(ev) = ev else { continue };
            let hide = placeholder || own_ask;
            let fl = flags_of(s(r, "flags"));
            let add: Vec<&str> = if hide {
                vec![TEMPLATE_FLAG, "noise"]
            } else {
                vec![TEMPLATE_FLAG]
            };
            let mut set = Map::new();
            set.insert("flags".into(), set_flag(&fl, &add, &[]));
            out.push((
                s(r, "rec_id").unwrap_or("").to_string(),
                Change {
                    set,
                    evidence: if hide {
                        format!("{ev}; the document has its own open item")
                    } else {
                        ev
                    },
                    hide: hide.then_some("noise"),
                    canonical: None,
                },
            ));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn row(id: &str, doc: &str, kind: &str, status: &str, quote: &str) -> Row {
        let v = json!({"rec_id": id, "source_doc": doc, "kind": kind, "status": status, "quote": quote, "flags": null});
        v.as_object().unwrap().clone()
    }

    fn docs(n: usize, threads: usize) -> Vec<DocText> {
        (0..n)
            .map(|i| DocText {
                doc: format!("d{i}"),
                title: format!("Re: Greenhouse sensor batch {}", i % threads),
                text: format!(
                    "Subject: x\n\nThe humidity probe {i} reads high.\nOnce your repair is ready, file it for inspection through the garden portal (https://example.org/{i}).\nReplace probe {i} by Friday.\n"
                ),
            })
            .collect()
    }

    fn key(d: &str) -> String {
        d.trim_end_matches(".md").to_string()
    }

    #[test]
    fn a_line_in_many_threads_is_template_and_hidden_beside_the_documents_own_ask() {
        let ds = docs(6, 6);
        let rows = vec![
            row(
                "a",
                "d0.md",
                "action",
                "open",
                "Once your repair is ready, file it for inspection through the garden portal",
            ),
            row("b", "d0.md", "action", "open", "Replace probe 0 by Friday."),
        ];
        let got = rule_template(&ds, &rows, &BTreeSet::new(), &key);
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].0, "a");
        assert_eq!(got[0].1.hide, Some("noise"));
        assert_eq!(got[0].1.set["flags"], json!("template,noise"));
    }

    #[test]
    fn the_only_item_of_its_document_stays_visible_with_the_flag() {
        let ds = docs(6, 6);
        let rows = vec![row(
            "a",
            "d1.md",
            "action",
            "open",
            "Once your repair is ready, file it for inspection through the garden portal",
        )];
        let got = rule_template(&ds, &rows, &BTreeSet::new(), &key);
        assert_eq!((got.len(), got[0].1.hide), (1, None));
        assert_eq!(got[0].1.set["flags"], json!("template"));
    }

    #[test]
    fn an_item_repeated_report_after_report_is_not_a_template() {
        let ds = docs(6, 6);
        let rows = vec![
            row(
                "a",
                "d0.md",
                "action",
                "open",
                "Once your repair is ready, file it for inspection through the garden portal",
            ),
            row("b", "d0.md", "action", "open", "Replace probe 0 by Friday."),
        ];
        let canon: BTreeSet<String> = ["a".to_string()].into();
        assert!(rule_template(&ds, &rows, &canon, &key).is_empty());
    }

    #[test]
    fn one_thread_or_few_documents_is_not_a_template() {
        // the same thread (a mail quoted in every reply) is one conversation, not a template
        let rows = vec![
            row(
                "a",
                "d0.md",
                "action",
                "open",
                "Once your repair is ready, file it for inspection through the garden portal",
            ),
            row("b", "d0.md", "action", "open", "Replace probe 0 by Friday."),
        ];
        assert!(rule_template(&docs(8, 1), &rows, &BTreeSet::new(), &key).is_empty());
        assert!(rule_template(&docs(4, 4), &rows, &BTreeSet::new(), &key).is_empty());
    }

    #[test]
    fn a_specific_line_is_never_template_and_done_items_are_left_alone() {
        let mut ds = docs(6, 6);
        for d in &mut ds {
            d.text
                .push_str("We ship the 12 spare probes on 2031-04-02 to every site.\n");
        }
        let rows = vec![
            row(
                "a",
                "d0.md",
                "milestone",
                "planned",
                "We ship the 12 spare probes on 2031-04-02 to every site.",
            ),
            row(
                "b",
                "d0.md",
                "action",
                "done",
                "Once your repair is ready, file it for inspection through the garden portal",
            ),
        ];
        assert!(rule_template(&ds, &rows, &BTreeSet::new(), &key).is_empty());
    }

    #[test]
    fn placeholders() {
        for p in [
            "Owner: {{team name}} to confirm",
            "Due [insert date] for the review",
            "ECD: MM/DD/YYYY",
            "Ship by XX/XX",
        ] {
            assert!(has_placeholder(p), "{p}");
        }
        for p in [
            "See <https://example.org>",
            "Owner TBD",
            "Due 04/02",
            "[Draft] review notes",
        ] {
            assert!(!has_placeholder(p), "{p}");
        }
        let rows = vec![row(
            "p",
            "d0.md",
            "action",
            "open",
            "Assign {{owner}} to the pump repair",
        )];
        let got = rule_template(&docs(1, 1), &rows, &BTreeSet::new(), &key);
        assert_eq!(got[0].1.hide, Some("noise"));
    }

    #[test]
    fn keys_and_threads() {
        assert_eq!(
            line_key("Once your FIX is ready -- see https://x.y/z (portal)!"),
            "once your fix is ready see portal"
        );
        assert_eq!(thread_of("RE: Fw: Pump stalls"), "pump stalls");
        assert_eq!(
            title_of("d", None, "Id: 3\nSubject: Pump stalls\n"),
            "Pump stalls"
        );
    }
}
