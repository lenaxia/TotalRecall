//! LR-1 (blind audit #6, retrieval class 1): what ties a chat document to the later documents of its conversation.
//!
//! A chat source writes one document per thread and one per channel and day, so the reply that settles a question (a bare
//! `yes`, `approved`, `sent it`, `still slipping`) is often its own document, a day or a week
//! after the one that named the topic, and it rarely repeats the topic. CN-1 brought the neighbours of short documents only, within
//! two days, and in a channel only when they shared an author. These are the structural tests the read side needs to bring the LATER
//! state of a conversation of any length: who takes part (the message authors and the people a message `@`-mentions), what two
//! documents share (content words of their message bodies, without the header lines and without the participants' own names, and
//! identifiers: ticket, review and change ids, long numbers, document ids in links), and business days between two dates. Only the
//! text's structure is read; no word list of any corpus.

use chrono::{Datelike, NaiveDate, Weekday};
use std::collections::HashSet;
use std::sync::OnceLock;
use tks_core::SortDyn;

/// The header lines a chat document starts with (not part of what its messages say).
const HEADERS: [&str; 7] = ["Source:", "Id:", "Subject:", "From:", "Date:", "Channel:", "Url:"];

fn rx(cell: &'static OnceLock<regex::Regex>, pat: &str) -> &'static regex::Regex {
    cell.get_or_init(|| regex::Regex::new(pat).unwrap_or_else(|_| unreachable!()))
}

/// A person's name as one key: lower case, `Last, First` turned into `first last`, spaces collapsed.
#[must_use]
pub fn name_key(name: &str) -> String {
    let n = name.trim();
    let n = match n.split_once(',') {
        Some((last, first)) if !first.trim().is_empty() => format!("{} {}", first.trim(), last.trim()),
        _ => n.to_string(),
    };
    n.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase()
}

/// The authors of a chat document as (login, name key), from the `--- Name <login@host> @ time` message headers (a bot's header has
/// no address and gives no author), in the order they first write.
#[must_use]
pub fn authors(text: &str) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    for l in text.lines() {
        let Some(h) = l.strip_prefix("--- ") else {
            continue;
        };
        if !h.contains(" @ ") {
            continue;
        }
        let Some((name, rest)) = h.split_once('<') else {
            continue;
        };
        let login = rest
            .split_once('>')
            .map(|(a, _)| a.split('@').next().unwrap_or("").trim().to_lowercase())
            .unwrap_or_default();
        if !login.is_empty() && !out.iter().any(|(x, _)| *x == login) {
            out.push((login, name_key(name)));
        }
    }
    out
}

/// The people a chat document's messages `@`-mention, as name keys (`@First Last`, at most three capitalised words).
#[cfg(test)]
#[must_use]
pub fn mentions(text: &str) -> Vec<String> {
    mentions_in(&body(text))
}

/// [`mentions`] of a body already read.
fn mentions_in(body: &str) -> Vec<String> {
    static R: OnceLock<regex::Regex> = OnceLock::new();
    let r = rx(&R, r"@((?:[A-Z][\p{L}'’.-]*)(?:[ \t]+[A-Z][\p{L}'’.-]*){0,2})");
    let mut out: Vec<String> = Vec::new();
    for c in r.captures_iter(body) {
        let k = name_key(c.get(1).map_or("", |m| m.as_str()));
        if !k.is_empty() && !out.contains(&k) {
            out.push(k);
        }
    }
    out
}

/// What a chat document's messages say: its text without the header block and without the message header lines.
#[must_use]
pub fn body(text: &str) -> String {
    let mut out = String::new();
    let mut head = true;
    for l in text.lines() {
        if head {
            if l.trim().is_empty() {
                head = false;
                continue;
            }
            if HEADERS.iter().any(|h| l.starts_with(h)) {
                continue;
            }
            head = false;
        }
        if l.starts_with("--- ") && l.contains(" @ ") {
            continue;
        }
        out.push_str(l);
        out.push('\n');
    }
    out
}

/// The participants of a chat document: its authors' logins, and the people it mentions, each as the login of an author of `known`
/// (`(login, name key)` of the documents compared) with that name, else as `@<name key>`.
#[cfg(test)]
#[must_use]
pub fn participants(text: &str, known: &[(String, String)]) -> HashSet<String> {
    people_of(&authors(text), &mentions(text), known)
}

fn people_of(
    authors: &[(String, String)],
    mentioned: &[String],
    known: &[(String, String)],
) -> HashSet<String> {
    let mut out: HashSet<String> = authors.iter().map(|(l, _)| l.clone()).collect();
    for m in mentioned {
        let login = known
            .iter()
            .find(|(_, n)| n == m || (!n.is_empty() && n.split(' ').next() == Some(m.as_str())))
            .map(|(l, _)| l.clone());
        out.insert(login.unwrap_or_else(|| format!("@{m}")));
    }
    out
}

/// The identifiers a text writes: an id with a prefix (`RV-4419021`, `CHG-77012`), a letter and digits (`T30409177`), a
/// number of five digits or more, and a document id in a link (a path segment of ten letters and digits or more that mixes case or
/// holds a digit). Lower case.
#[must_use]
pub fn ids(text: &str) -> HashSet<String> {
    ids_as_written(text)
        .into_iter()
        .map(|i| i.to_lowercase())
        .collect()
}

/// [`ids`] as the text writes them (case kept).
fn ids_as_written(text: &str) -> HashSet<String> {
    static ID: OnceLock<regex::Regex> = OnceLock::new();
    static URL: OnceLock<regex::Regex> = OnceLock::new();
    let id = rx(&ID, r"\b(?:[A-Za-z]{1,8}-\d{4,}|[A-Za-z]{1,3}\d{5,}|\d{5,})\b");
    let url = rx(&URL, r"https?://[^\s<>|)\]]+");
    let mut out: HashSet<String> = id.find_iter(text).map(|m| m.as_str().to_string()).collect();
    for u in url.find_iter(text) {
        let path = u.as_str().split_once("://").map_or("", |(_, p)| p);
        for seg in path.split(|c: char| !c.is_ascii_alphanumeric()).skip(1) {
            let digit = seg.chars().any(|c| c.is_ascii_digit());
            let upper = seg.chars().any(|c| c.is_ascii_uppercase());
            let lower = seg.chars().any(|c| c.is_ascii_lowercase());
            if seg.len() >= 10 && lower && (upper || digit) {
                out.insert(seg.to_string());
            }
        }
    }
    out
}

/// XC-1: the identifiers of a chat document's message bodies that may tie it to a document of ANOTHER channel, most specific first
/// (a document id in a link, then an id with a prefix or a letter, then a number, longer first; then the text order of a sort), at
/// most `max`, as written (a link, a ticket or a review id is copied, not retyped). Whether an identifier is distinctive is the store's
/// to say (how many documents of the window hold it).
#[must_use]
pub fn link_ids(text: &str, max: usize) -> Vec<String> {
    let mut v: Vec<String> = ids_as_written(&body(text)).into_iter().collect();
    // 0: a document id in a link (letters, or long), 1: an id with a prefix or a short letter-and-digits id, 2: a number
    let class = |s: &str| {
        if s.chars().all(|c| c.is_ascii_digit()) {
            2
        } else {
            u8::from(s.contains('-') || (s.chars().any(|c| c.is_ascii_digit()) && s.len() < 10))
        }
    };
    v.sort_by_dyn(|a, b| class(a).cmp(&class(b)).then(b.len().cmp(&a.len())).then(a.cmp(b)));
    v.truncate(max);
    v
}

/// The weekdays after `from` up to and including `to` (0 for the same day, 1 from a Friday to the Monday after); negative when `to`
/// is earlier.
#[must_use]
pub fn business_days(from: NaiveDate, to: NaiveDate) -> i64 {
    let (a, b, sign) = if to >= from { (from, to, 1) } else { (to, from, -1) };
    let mut n = 0;
    let mut d = a;
    while d < b {
        d = d.succ_opt().unwrap_or(b);
        if !matches!(d.weekday(), Weekday::Sat | Weekday::Sun) {
            n += 1;
        }
    }
    sign * n
}

/// A chat document as it is compared with the documents of its channel.
#[derive(Debug)]
pub struct Link {
    authors: Vec<(String, String)>,
    mentions: Vec<String>,
    words: HashSet<String>,
    ids: HashSet<String>,
    reader: String,
}

/// The content words of a body (as the recall reads words: longer than two characters, no stop word, letters only), without the
/// words of the people's names.
fn body_words(body: &str, names: &HashSet<String>) -> HashSet<String> {
    super::content_words(body)
        .into_iter()
        .filter(|w| w.chars().all(char::is_alphabetic) && !names.contains(w))
        .collect()
}

fn name_words(people: &[(String, String)], mentioned: &[String]) -> HashSet<String> {
    people
        .iter()
        .flat_map(|(l, n)| std::iter::once(l.clone()).chain(n.split(' ').map(str::to_string)))
        .chain(
            mentioned
                .iter()
                .flat_map(|m| m.split(' ').map(str::to_string).collect::<Vec<_>>()),
        )
        .collect()
}

impl Link {
    /// The document `text` of a reader (the workspace owner's login).
    #[must_use]
    pub fn of(text: &str, reader: &str) -> Self {
        let authors = authors(text);
        let b = body(text);
        let mentions = mentions_in(&b);
        let names = name_words(&authors, &mentions);
        Self {
            words: body_words(&b, &names),
            ids: ids(&b),
            authors,
            mentions,
            reader: reader.to_lowercase(),
        }
    }

    /// What another document of the channel shares with this one: participants who are not the reader (an author or a mentioned
    /// person of one that writes or is mentioned in the other), content words, identifiers.
    #[must_use]
    #[cfg(test)]
    pub fn shared(&self, other: &str) -> (usize, usize, usize) {
        let o = Other::of(other);
        let (w, i) = self.shared_words_ids(&o);
        (self.shared_people(&o), w, i)
    }

    /// The participants `other` shares with this document (not the reader): [`Link::shared`]'s first count.
    #[must_use]
    pub fn shared_people(&self, o: &Other) -> usize {
        let mut known = self.authors.clone();
        known.extend(o.authors.iter().cloned());
        let mine = people_of(&self.authors, &self.mentions, &known);
        let theirs = people_of(&o.authors, &o.mentions, &known);
        mine.intersection(&theirs).filter(|p| **p != self.reader).count()
    }

    /// The content words and identifiers `other` shares with this document: [`Link::shared`]'s second and third counts.
    #[must_use]
    pub fn shared_words_ids(&self, o: &Other) -> (usize, usize) {
        let mut known = self.authors.clone();
        known.extend(o.authors.iter().cloned());
        let mut names = name_words(&known, &o.mentions);
        names.extend(name_words(&[], &self.mentions));
        let shared_words = body_words(&o.body, &names).intersection(&self.words).count();
        let shared_ids = ids(&o.body).intersection(&self.ids).count();
        (shared_words, shared_ids)
    }
}

/// The other document of a comparison, read once: its authors, its body, the people its body mentions.
#[derive(Debug)]
pub struct Other {
    authors: Vec<(String, String)>,
    body: String,
    mentions: Vec<String>,
}

impl Other {
    #[must_use]
    pub fn of(text: &str) -> Self {
        let body = body(text);
        Self {
            authors: authors(text),
            mentions: mentions_in(&body),
            body,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DOC: &str = "Source: slack\nId: sl-C1-20300304\nSubject: #ops: hi @Ana Ruiz\nChannel: #ops\n\n--- Ruiz, Ana <aruiz@example.com> @ 2030-03-04 10:00\n@Bo Chen can you look at RV-4419021 https://docs.example.com/AbCdEfGhIjKl/Some-Title\n--- Slackbot @ 2030-03-04 10:01\nok\n";

    #[test]
    fn reads_authors_mentions_body_and_ids() {
        assert_eq!(authors(DOC), vec![("aruiz".to_string(), "ana ruiz".to_string())]);
        assert_eq!(mentions(DOC), vec!["bo chen".to_string()]);
        assert!(!body(DOC).contains("Subject"));
        assert!(!body(DOC).contains("aruiz@"));
        let i = ids(DOC);
        assert!(i.contains("rv-4419021") && i.contains("abcdefghijkl"), "{i:?}");
        assert!(!i.contains("some"));
        let p = participants(DOC, &[("bchen".into(), "bo chen".into())]);
        assert!(p.contains("aruiz") && p.contains("bchen"));
    }

    #[test]
    fn counts_business_days() {
        let d = |s: &str| NaiveDate::parse_from_str(s, "%Y-%m-%d").unwrap_or_default();
        // 2030-03-08 is a Friday
        assert_eq!(business_days(d("2030-03-08"), d("2030-03-11")), 1);
        assert_eq!(business_days(d("2030-03-08"), d("2030-03-08")), 0);
        assert_eq!(business_days(d("2030-03-11"), d("2030-03-08")), -1);
        assert_eq!(business_days(d("2030-03-04"), d("2030-03-11")), 5);
    }
}
