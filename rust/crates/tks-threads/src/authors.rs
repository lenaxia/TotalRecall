//! The author tests of an automation's line that two rules share (debt-pass5 XP-M, debt5-fix D6F-8): `tks-commitment-fix`'s A9F-4
//! (an event reported by a broadcast line is its own document's) and `tks-recall`'s XP-1 (`xlink`: a linked document's lines an
//! automation wrote). One copy of each:
//!
//! * [`PEOPLE_SQL`] and [`people_of`]: the people of the registry (ids, names, aliases), lower case;
//! * [`is_person`]: is a message author a person of the registry (`Name <login@host>`, `login`, `Last, First`);
//! * [`block_author`]: the author of a message block header line (`--- <author> @ <time>`);
//! * [`header`] and [`ticket_thread`]: a header line's value, and a ticket's thread key `ticket:<Id>` (XP-T, debt5-fix D6F-7: both
//!   rules key a ticket by its `Id:`; THR, debt6-fix).
//!
//! The thresholds stay with their rules (A9F-4 / RX-2 `template.rs`, XP-1 `xlink.rs` restates them and says so), and so does each
//! rule's thread key for a document that is not a ticket (A9F-4: the title's thread, `template::thread_of`; XP-1: the `Subject:` /
//! `Title:` line, else the id). Pure: the caller runs the query.

use serde_json::{Map, Value};
use std::collections::HashSet;
use std::hash::BuildHasher;

/// The registry's people with every form they go by, as `(id, s)` rows: each person's id, name and aliases (`s`), the id beside it.
/// debt7-fix PEOPLE-1: the one query of the registry's people; [`people_of`] (XP-M) and tks-asks' `objects::People` (DP-1) read it.
pub const PEOPLE_SQL: &str = "SELECT e.entity_id AS id, e.entity_id AS s FROM entities e WHERE e.type_id = 'Person' \
     UNION SELECT e.entity_id AS id, e.name AS s FROM entities e WHERE e.type_id = 'Person' \
     UNION SELECT a.entity_id AS id, a.alias AS s FROM entity_aliases a JOIN entities e ON e.entity_id = a.entity_id \
     WHERE e.type_id = 'Person'";

/// The lower-case, trimmed values of [`PEOPLE_SQL`]'s rows (every id, name and alias).
pub fn people_of<'a>(rows: impl IntoIterator<Item = &'a Map<String, Value>>) -> HashSet<String> {
    let mut out = HashSet::new();
    for r in rows {
        for k in ["id", "s"] {
            if let Some(x) = r.get(k).and_then(Value::as_str) {
                out.insert(x.trim().to_lowercase());
            }
        }
    }
    out
}

/// Is `author` (`Name <login@host>`, `login`, `Last, First`) a person of `people` ([`people_of`])? The login inside `<...@`, the
/// name before `<`, and a `Last, First` name read as `First Last`.
#[must_use]
pub fn is_person<S: BuildHasher>(people: &HashSet<String, S>, author: &str) -> bool {
    let a = author.trim();
    let login = a
        .find('<')
        .zip(a.find('@'))
        .filter(|(x, y)| x < y)
        .map_or(a, |(x, y)| &a[x + 1..y]);
    let name = a.split('<').next().unwrap_or(a).trim();
    // `Last, First` as `First Last`
    let flipped = name
        .split_once(',')
        .map(|(l, f)| format!("{} {}", f.trim(), l.trim()).to_lowercase());
    people.contains(&login.trim().to_lowercase())
        || people.contains(&name.to_lowercase())
        || flipped.is_some_and(|f| people.contains(&f))
}

/// The value of the header line `key` (`Source:`, `Id:`), trimmed: the first such line of the document's header, its first 12 lines
/// up to the first blank one.
#[must_use]
pub fn header(text: &str, key: &str) -> Option<String> {
    text.lines()
        .take(12)
        .take_while(|l| !l.trim().is_empty())
        .find_map(|l| l.strip_prefix(key).map(|v| v.trim().to_string()))
}

/// A ticket's thread key: `ticket:<Id>` for a document with a `Source: ticket` (any case) and a non-empty `Id:` header line, else
/// `None` (the caller's own key). A ticket is its own thread ("`AppSec` tickets share one title").
#[must_use]
pub fn ticket_thread(text: &str) -> Option<String> {
    match (header(text, "Source:"), header(text, "Id:")) {
        (Some(src), Some(id)) if src.eq_ignore_ascii_case("ticket") && !id.is_empty() => {
            Some(format!("ticket:{id}"))
        }
        _ => None,
    }
}

/// The author of a message block header line `--- <author> @ <time>` (trimmed); `None` for any other line.
#[must_use]
pub fn block_author(line: &str) -> Option<&str> {
    let h = line.strip_prefix("--- ")?;
    h.find(" @ ").map(|i| h[..i].trim())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn authors_are_read_as_both_rules_read_them() {
        let rows: Vec<Map<String, Value>> = [
            json!({"id": "ivobr", "s": "ivobr"}),
            json!({"id": "ivobr", "s": "Ivo Brandt"}),
            json!({"id": "ivobr", "s": " Selma "}),
        ]
        .into_iter()
        .map(|v| v.as_object().cloned().unwrap_or_default())
        .collect();
        let p = people_of(&rows);
        assert_eq!(p.len(), 3);
        for a in [
            "Ivo Brandt",
            "Brandt, Ivo",
            "X Y <ivobr@example.invalid>",
            "selma",
            " ivobr ",
        ] {
            assert!(is_person(&p, a), "{a}");
        }
        for a in ["Robot", "x-autoops-agent", "Brandt", "<ivo@x>"] {
            assert!(!is_person(&p, a), "{a}");
        }
        assert_eq!(block_author("--- Robot @ 2030-01-01T10:00:00Z"), Some("Robot"));
        assert_eq!(block_author("---  Ada Wren  @ 2030-01-01"), Some("Ada Wren"));
        assert_eq!(block_author("--- no time here"), None);
        assert_eq!(block_author("-- Robot @ x"), None);
    }

    #[test]
    fn a_ticket_is_keyed_by_its_id() {
        let t = |h: &str| format!("{h}\n\nbody\nId: LATE-9\n");
        assert_eq!(
            ticket_thread(&t("Source: ticket\nId: QX-1042")),
            Some("ticket:QX-1042".into())
        );
        assert_eq!(
            ticket_thread(&t("Id:  QX-7 \nSource: TICKET")),
            Some("ticket:QX-7".into())
        );
        for h in [
            "Source: ticket\nId: ",
            "Source: mail\nId: QX-1",
            "Source: ticket",
            "Id: QX-1",
        ] {
            assert_eq!(ticket_thread(&t(h)), None, "{h}");
        }
        // a header line after the blank line, or past the 12th line, is the body's
        let deep = format!("Source: ticket\n{}Id: QX-2\n", "X-Pad: 1\n".repeat(11));
        assert_eq!(ticket_thread(&deep), None);
        assert_eq!(
            header("Subject: a\nFrom:  Ada <a@x> \n", "From:"),
            Some("Ada <a@x>".into())
        );
    }
}
