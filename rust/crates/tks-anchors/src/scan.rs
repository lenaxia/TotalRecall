//! The identity-anchor scan (EA-1): deterministic, pure. Every anchor comes from a structured identifier whose identity is certain, and
//! its type comes from the identifier's kind:
//!
//! | kind | where | type |
//! |---|---|---|
//! | `login` | a mailbox `Last, First <login@host>` or `First Last <login@host>` | Person |
//! | `work_item` | a numbered work item `ABC-123456` / `ABC 123456`, its prefix used by >= 3 distinct ids (a numbering scheme) | Concept |
//! | `ticket` | a ticket id (a letter and 9-10 digits) in a URL path or after the word ticket / issue (or a `ticket_id_words` word of the site profile) | Concept |
//! | site kinds | a pattern of the site profile's `anchor_patterns` (`tks_site`), e.g. a repository path | the pattern's type |
//! | `queue` | an `Assignee:` header naming a queue (the site profile's `queue_kind` renames the kind) | Team |
//! | `channel` | a `Channel: #name` header | Concept |
//! | `service_name` | a name of the workspace's configured service list, as a whole token | Service |
//! | `acronym` | an explicit document definition (`term_evidence`) whose expansion spells the acronym, one expansion or a dominant one | head noun, else the definition's kind |
//!
//! A form of a registry entity is never a new anchor: an anchor that meets exactly one registry entity adds its other forms as
//! provisional aliases of it (a login whose person's name shares no word with the entity's name is a conflict, reported, not added).

use regex::Regex;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::OnceLock;
use tks_core::CollectBTree;
use tks_core::SortDyn;

/// One document of the corpus.
#[derive(Debug, Clone)]
pub struct Doc {
    pub id: String,
    pub text: String,
}

/// An explicit definition of the store's `term_evidence` (`definition_form = explicit`, with an expansion).
#[derive(Debug, Clone)]
pub struct Term {
    pub surface: String,
    pub expansion: String,
    pub kind_guess: String,
    pub doc: String,
    pub quote: String,
}

/// A registry entity and its forms (name, id, aliases).
#[derive(Debug, Clone)]
pub struct Known {
    pub entity_id: String,
    pub type_id: String,
    pub name: String,
    pub forms: Vec<String>,
}

/// What the scan may create.
#[derive(Debug, Clone)]
pub struct Config {
    pub kinds: BTreeSet<String>,
    pub service_names: Vec<String>,
}

/// Every generic identifier kind, in merge priority order ([`kinds`] adds the site profile's).
pub const KINDS: [&str; 8] = [
    "login",
    "work_item",
    "ticket",
    "queue",
    "channel",
    "service_name",
    "acronym",
    "first_name",
];

/// The kind of a ticket's `Assignee:` queue.
#[must_use]
pub fn queue_kind() -> &'static str {
    tks_site::site().queue_kind.as_deref().unwrap_or("queue")
}

/// Every identifier kind of this site, in merge priority order: [`KINDS`] with the site profile's anchor kinds after `ticket`
/// and `queue` renamed by its `queue_kind`.
#[must_use]
pub fn kinds() -> &'static [String] {
    static K: OnceLock<Vec<String>> = OnceLock::new();
    tks_site::cached(&K, || {
        let mut out: Vec<String> = Vec::new();
        for k in KINDS {
            let k = if k == "queue" { queue_kind() } else { k };
            if !out.iter().any(|x| x == k) {
                out.push(k.to_string());
            }
            if k == "ticket" {
                for a in &tks_site::site().anchor_patterns {
                    if !out.contains(&a.kind) {
                        out.push(a.kind.clone());
                    }
                }
            }
        }
        out
    })
}

/// A numbering scheme is a prefix with at least this many distinct ids.
pub const MIN_SCHEME_IDS: usize = 3;
/// A dominant expansion of an acronym is defined in at least this many documents (and >= 2/3 of the defining documents).
pub const MIN_DOMINANT_DOCS: usize = 3;

impl Default for Config {
    fn default() -> Self {
        Self {
            kinds: kinds().iter().cloned().collect(),
            service_names: Vec::new(),
        }
    }
}

/// A provisional entity.
#[derive(Debug, Clone, PartialEq)]
pub struct Anchor {
    pub entity_id: String,
    pub kinds: Vec<String>,
    pub type_id: String,
    pub name: String,
    pub aliases: Vec<String>,
    pub docs: Vec<String>,
    pub evidence: Vec<(String, String)>,
}

/// A provisional alias of a registry entity.
#[derive(Debug, Clone, PartialEq)]
pub struct AliasAnchor {
    pub entity_id: String,
    pub alias: String,
    pub kind: String,
    pub docs: Vec<String>,
}

/// An anchor whose identity contradicts the registry entity it meets.
#[derive(Debug, Clone, PartialEq)]
pub struct Conflict {
    pub entity_id: String,
    pub entity_name: String,
    pub anchor: String,
    pub kind: String,
}

/// What a scan found.
#[derive(Debug, Clone, Default)]
pub struct Scan {
    pub anchors: Vec<Anchor>,
    pub aliases: Vec<AliasAnchor>,
    pub conflicts: Vec<Conflict>,
}

/// The match key of a form: the fuzzy-matcher key without a leading `@`.
#[must_use]
pub fn nkey(s: &str) -> String {
    tks_textnorm::loose_key(s.trim().trim_start_matches('@'), false)
}

/// The singular key: the compact key of the words without a plural `s` (`Estimated Completion Dates` = `estimated completion date`).
#[must_use]
pub fn skey(s: &str) -> String {
    nkey(s)
        .split(' ')
        .map(|w| w.strip_suffix('s').filter(|x| x.len() > 2).unwrap_or(w))
        .collect::<String>()
}

/// The compact key: the match key without spaces (`Harbor Ledger` = `HarborLedger`).
#[must_use]
pub fn ckey(s: &str) -> String {
    nkey(s).replace(' ', "")
}

/// R5-3: the type of a ticket or numbered work item. The ontology has no `Ticket` or `WorkItem` type; Concept is the closest one that is not
/// Project (a ticket is one piece of work, not a project; EA-1 typed them Project).
pub const ITEM_TYPE: &str = "Concept";

/// The anchor kinds typed [`ITEM_TYPE`].
pub const ITEM_KINDS: [&str; 2] = ["ticket", "work_item"];

fn rx(p: &str) -> Regex {
    Regex::new(p).unwrap_or_else(|_| unreachable!("static pattern"))
}

struct Rx {
    p1: Regex,
    p2: Regex,
    work: Regex,
    ticket: Regex,
    assignee: Regex,
    chan: Regex,
    acr: Regex,
    words: Regex,
}

fn rxs() -> &'static Rx {
    static R: OnceLock<Rx> = OnceLock::new();
    tks_site::cached(&R, || {
        let mail = r"<([a-z][a-z0-9._\-]{1,30})@[a-z0-9.\-]+\.[a-z]{2,}>";
        Rx {
            p1: rx(&format!(
                r#"(?m)(?:^|[\s"(,;:\[])([A-Z][A-Za-z'’\-]+(?: [A-Z][A-Za-z'’.\-]+)?), ([A-Z][A-Za-z'’\-]+(?: [A-Z][A-Za-z'’.\-]+)*) {mail}"#
            )),
            p2: rx(&format!(
                r#"(?m)(?:^|[\s"(,;:\[])([A-Z][A-Za-z'’\-]+(?: [A-Z][A-Za-z'’.\-]+)*) ([A-Z][A-Za-z'’\-]+) {mail}"#
            )),
            work: rx(r"\b([A-Z]{2,5})([- ]?)#?([0-9]{5,10})\b"),
            ticket: rx(&format!(
                r"(?:/|\b(?i:tickets?|issues?{})\s+#?)([A-Z][0-9]{{9,10}})\b",
                tks_site::site()
                    .ticket_id_words
                    .iter()
                    .fold(String::new(), |mut a, w| {
                        a.push('|');
                        a.push_str(&regex::escape(w));
                        a
                    })
            )),
            assignee: rx(r"(?m)^Assignee: ([a-z][a-z0-9]*(?:-[a-z0-9]+)+)\s*$"),
            chan: rx(r"(?m)^Channel: (#[a-z0-9][a-z0-9_\-]{1,79})\s*$"),
            acr: rx(r"^[A-Z][A-Z0-9]{1,7}s?$"),
            words: rx(r"[A-Za-z0-9]+"),
        }
    })
}

/// Words of a mailbox display name that make it a mailbox of a tool, list or meeting, not a person (generic English).
const NOT_A_PERSON: [&str; 26] = [
    "meeting",
    "meetings",
    "summary",
    "team",
    "group",
    "noreply",
    "reply",
    "notification",
    "notifications",
    "notifier",
    "alerts",
    "bot",
    "mailer",
    "digest",
    "review",
    "access",
    "automation",
    "system",
    "systems",
    "service",
    "services",
    "admin",
    "robot",
    "scheduler",
    "monitor",
    "report",
];

/// The line of `text` around `[i, j)`, clipped to about 260 characters.
fn quote_at(text: &str, i: usize, j: usize) -> String {
    let a = text[..i].rfind('\n').map_or(0, |p| p + 1);
    let b = text[j..].find('\n').map_or(text.len(), |p| j + p);
    let line = text[a..b].trim();
    if line.chars().count() <= 260 {
        return line.to_string();
    }
    let off = text[a..i].chars().count().saturating_sub(120);
    line.chars().skip(off).take(260).collect()
}

/// Whether `text[i..j]` stands as a whole token (no letter, digit, `_`, `/` or `-` next to it).
fn whole(text: &str, i: usize, j: usize) -> bool {
    let bad = |c: char| c.is_alphanumeric() || c == '_' || c == '/' || c == '-';
    !text[..i].chars().next_back().is_some_and(bad) && !text[j..].chars().next().is_some_and(bad)
}

#[derive(Debug, Default)]
struct Raw {
    kind: String,
    key: String,
    type_id: String,
    names: BTreeMap<String, usize>,
    aliases: BTreeSet<String>,
    docs: BTreeSet<String>,
    evidence: Vec<(String, String)>,
}

#[derive(Default)]
struct Acc {
    raws: BTreeMap<String, Raw>,
}

impl Acc {
    #[allow(clippy::too_many_arguments)]
    fn add(
        &mut self,
        kind: &str,
        key: &str,
        name: &str,
        ty: &str,
        aliases: &[String],
        doc: &Doc,
        at: (usize, usize),
    ) {
        let id = format!("{kind}:{key}");
        let r = self.raws.entry(id).or_insert_with(|| Raw {
            kind: kind.into(),
            key: key.into(),
            type_id: ty.into(),
            ..Raw::default()
        });
        *r.names.entry(name.to_string()).or_insert(0) += 1;
        r.aliases
            .extend(aliases.iter().filter(|a| !a.is_empty()).cloned());
        r.docs.insert(doc.id.clone());
        if r.evidence.len() < 3 && !r.evidence.iter().any(|(d, _)| *d == doc.id) {
            r.evidence.push((doc.id.clone(), quote_at(&doc.text, at.0, at.1)));
        }
    }
}

/// Whether the words of `exp` spell the acronym `a` by their initials (all words, or the words that are not function words; or the
/// capitals of a one- or two-word compound such as `LedgerSyncService`).
#[must_use]
pub fn initials_spell(a: &str, exp: &str) -> bool {
    let core: String = a.chars().filter(char::is_ascii_alphanumeric).collect();
    let core = if core.len() > 2 && core.ends_with('s') {
        core[..core.len() - 1].to_string()
    } else {
        core
    }
    .to_uppercase();
    let ws: Vec<&str> = rxs().words.find_iter(exp).map(|m| m.as_str()).collect();
    if ws.is_empty() {
        return false;
    }
    let init = |w: &&str| w.chars().next().map(|c| c.to_ascii_uppercase());
    let full: String = ws.iter().filter_map(init).collect();
    let func = ["of", "and", "the", "for", "to", "a", "an", "in", "on"];
    let sig: String = ws
        .iter()
        .filter(|w| !func.contains(&w.to_lowercase().as_str()))
        .filter_map(init)
        .collect();
    let camel: String = ws.concat().chars().filter(char::is_ascii_uppercase).collect();
    core == full || core == sig || (ws.len() <= 2 && camel == core)
}

fn exp_key(x: &str) -> String {
    nkey(x)
        .split(' ')
        .map(|w| w.strip_suffix('s').filter(|s| s.len() > 2).unwrap_or(w))
        .collect::<Vec<_>>()
        .join(" ")
}

#[allow(clippy::many_single_char_names)] // the capture groups of one pattern
fn scan_logins(acc: &mut Acc, d: &Doc) {
    let r = rxs();
    let mut taken: Vec<(usize, usize)> = Vec::new();
    for (two, re) in [(false, &r.p1), (true, &r.p2)] {
        for c in re.captures_iter(&d.text) {
            let (Some(m), Some(a), Some(b), Some(l)) = (c.get(0), c.get(1), c.get(2), c.get(3)) else {
                continue;
            };
            if taken.iter().any(|&(x, y)| x <= m.end() && m.start() <= y) {
                continue;
            }
            taken.push((m.start(), m.end()));
            let (first, last) = if two {
                (a.as_str(), b.as_str())
            } else {
                (b.as_str(), a.as_str())
            };
            let full = format!("{first} {last}");
            if full
                .split(' ')
                .any(|w| NOT_A_PERSON.contains(&w.to_lowercase().as_str()))
            {
                continue;
            }
            let login = l.as_str();
            if login.split(['.', '_', '-']).any(|w| NOT_A_PERSON.contains(&w)) {
                continue; // a tool's mailbox (`notifier@`, `noreply@`)
            }
            acc.add(
                "login",
                login,
                &full,
                "Person",
                &[full.clone(), format!("{last}, {first}"), login.to_string()],
                d,
                (m.start(), m.end()),
            );
        }
    }
}

fn scan_paths(acc: &mut Acc, d: &Doc) {
    let r = rxs();
    for c in r.ticket.captures_iter(&d.text) {
        if let Some(m) = c.get(1) {
            let id = m.as_str();
            acc.add(
                "ticket",
                &id.to_lowercase(),
                id,
                ITEM_TYPE,
                &[id.to_string()],
                d,
                (m.start(), m.end()),
            );
        }
    }
    for a in &tks_site::site().anchor_patterns {
        for c in a.pattern.captures_iter(&d.text) {
            let Some(m) = c.get(1) else { continue };
            let (n, key) = if a.camel {
                let n = m.as_str().trim_end_matches(['.', '-', '_']);
                if !n.chars().any(|ch| ch.is_ascii_uppercase()) || n.len() < 3 {
                    continue;
                }
                (n, ckey(n))
            } else {
                let n = m.as_str().trim_end_matches('-');
                (n, n.to_string())
            };
            acc.add(
                &a.kind,
                &key,
                n,
                &a.entity_type,
                &[n.to_string()],
                d,
                (m.start(), m.end()),
            );
        }
    }
    for c in r.assignee.captures_iter(&d.text) {
        let Some(m) = c.get(1) else { continue };
        let n = m.as_str().trim_end_matches('-');
        acc.add(
            queue_kind(),
            n,
            n,
            "Team",
            &[n.to_string()],
            d,
            (m.start(), m.end()),
        );
    }
    for c in r.chan.captures_iter(&d.text) {
        if let Some(m) = c.get(1) {
            let n = m.as_str();
            acc.add(
                "channel",
                &n[1..],
                n,
                "Concept",
                &[n.to_string()],
                d,
                (m.start(), m.end()),
            );
        }
    }
}

/// `(prefix, digits, separator)` of the numbered work items of a document.
fn work_ids(text: &str) -> Vec<(String, String, String, (usize, usize))> {
    rxs()
        .work
        .captures_iter(text)
        .filter_map(|c| {
            let m = c.get(0)?;
            Some((
                c.get(1)?.as_str().to_string(),
                c.get(3)?.as_str().to_string(),
                c.get(2).map_or("", |x| x.as_str()).to_string(),
                (m.start(), m.end()),
            ))
        })
        .collect()
}

fn scan_work_items(acc: &mut Acc, docs: &[Doc]) {
    let mut schemes: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for d in docs {
        for (p, n, _, _) in work_ids(&d.text) {
            schemes.entry(p).or_default().insert(n);
        }
    }
    for d in docs {
        for (p, n, sep, at) in work_ids(&d.text) {
            if schemes.get(&p).map_or(0, BTreeSet::len) < MIN_SCHEME_IDS {
                continue;
            }
            let name = format!("{p}{sep}{n}");
            let forms = [format!("{p}-{n}"), format!("{p} {n}"), format!("{p}{n}")];
            acc.add(
                "work_item",
                &format!("{}-{n}", p.to_lowercase()),
                &name,
                ITEM_TYPE,
                &forms,
                d,
                at,
            );
        }
    }
}

fn scan_service_names(acc: &mut Acc, d: &Doc, names: &[String]) {
    for n in names {
        if n.trim().len() < 2 {
            continue;
        }
        let mut from = 0;
        while let Some(p) = d.text[from..].find(n.as_str()) {
            let (i, j) = (from + p, from + p + n.len());
            if whole(&d.text, i, j) {
                acc.add(
                    "service_name",
                    &ckey(n),
                    n,
                    "Service",
                    std::slice::from_ref(n),
                    d,
                    (i, j),
                );
                break;
            }
            from = j;
        }
    }
}

/// The defining documents of one expansion key and the counts of its spellings.
type Spellings = (BTreeSet<String>, BTreeMap<String, usize>);

fn scan_acronyms(acc: &mut Acc, terms: &[Term], docs: &BTreeMap<&str, &Doc>) {
    let lex = tks_ontology::rules::phrases::Lexicon::default();
    let mut by: BTreeMap<String, BTreeMap<String, Spellings>> = BTreeMap::new();
    let mut kinds: BTreeMap<String, BTreeMap<String, usize>> = BTreeMap::new();
    let mut quotes: BTreeMap<(String, String), String> = BTreeMap::new();
    for t in terms {
        let s = t.surface.trim();
        let e = t.expansion.trim();
        if !rxs().acr.is_match(s) || e.is_empty() || !initials_spell(s, e) {
            continue;
        }
        if tks_ontology::rules::phrases::task_phrase(e, None, &lex).is_some() {
            continue; // a definition that states an action names no thing
        }
        let g = by
            .entry(s.to_string())
            .or_default()
            .entry(exp_key(e))
            .or_default();
        g.0.insert(t.doc.clone());
        *g.1.entry(e.to_string()).or_insert(0) += 1;
        *kinds
            .entry(s.to_string())
            .or_default()
            .entry(t.kind_guess.clone())
            .or_insert(0) += 1;
        quotes
            .entry((s.to_string(), t.doc.clone()))
            .or_insert_with(|| t.quote.clone());
    }
    for (s, groups) in by {
        let all: BTreeSet<&String> = groups.values().flat_map(|g| g.0.iter()).collect();
        let Some((top, (tdocs, spellings))) = groups
            .iter()
            .max_by(|a, b| a.1.0.len().cmp(&b.1.0.len()).then_with(|| b.0.cmp(a.0)))
        else {
            continue;
        };
        // one expansion, or a dominant one (>= 2/3 of the defining documents, >= MIN_DOMINANT_DOCS); else the identity is not certain
        if groups.len() > 1 && !(tdocs.len() * 3 >= 2 * all.len() && tdocs.len() >= MIN_DOMINANT_DOCS) {
            continue;
        }
        let _ = top;
        let exp = spellings
            .iter()
            .max_by(|a, b| a.1.cmp(b.1).then_with(|| b.0.cmp(a.0)))
            .map(|(x, _)| x.clone())
            .unwrap_or_default();
        let kg = kinds
            .get(&s)
            .and_then(|m| m.iter().max_by(|a, b| a.1.cmp(b.1).then_with(|| b.0.cmp(a.0))))
            .map_or("", |(k, _)| k.as_str());
        let ty = tks_ontology::rules::phrases::head_type(&exp).unwrap_or(match kg {
            "service" => "Service",
            "project" => "Project",
            "team" => "Team",
            _ => "Concept",
        });
        for dd in tdocs {
            let Some(d) = docs.get(dd.as_str()) else { continue };
            let q = quotes.get(&(s.clone(), dd.clone())).cloned().unwrap_or_default();
            let at = d.text.find(&s).map_or((0, 0), |i| (i, i + s.len()));
            acc.add(
                "acronym",
                &s.to_lowercase(),
                &exp,
                ty,
                &[exp.clone(), s.clone()],
                d,
                at,
            );
            if let Some(r) = acc.raws.get_mut(&format!("acronym:{}", s.to_lowercase()))
                && let Some(ev) = r.evidence.iter_mut().find(|(x, _)| x == dd)
                && !q.is_empty()
            {
                ev.1.clone_from(&q);
            }
        }
    }
}

/// The documents an anchor's forms occur in (logins only as a login: `<login@`, `@login`, `requester: login`).
struct DocIndex<'a> {
    docs: &'a [Doc],
    toks: Vec<BTreeSet<&'a str>>,
    lower: Vec<String>,
}

impl<'a> DocIndex<'a> {
    fn new(docs: &'a [Doc]) -> Self {
        let tok = |t: &'a str| -> BTreeSet<&'a str> {
            t.split(|c: char| !(c.is_alphanumeric() || "_#.-".contains(c)))
                .map(|w| w.trim_end_matches(['.', '-']))
                .filter(|w| !w.is_empty())
                .collect()
        };
        Self {
            docs,
            toks: docs.iter().map(|d| tok(&d.text)).collect(),
            lower: docs.iter().map(|d| d.text.to_lowercase()).collect(),
        }
    }

    #[allow(clippy::many_single_char_names)]
    fn has(&self, i: usize, form: &str, login: bool) -> bool {
        let t = &self.docs[i].text;
        if login {
            return t.contains(&format!("<{form}@"))
                || t.contains(&format!("@{form} "))
                || t.contains(&format!("@{form}\n"))
                || t.contains(&format!("@{form},"))
                || self.lower[i].contains(&format!("requester: {form}"));
        }
        if !form.contains(' ') {
            if self.toks[i].contains(form) {
                return true;
            }
            let cased = form
                .chars()
                .any(|c| c.is_uppercase() || c.is_ascii_digit() || "#-".contains(c));
            if cased {
                return false;
            }
        }
        let f = form.to_lowercase();
        let first = f.split(' ').next().unwrap_or("");
        if !self.lower[i].contains(first) {
            return false;
        }
        let l = &self.lower[i];
        let mut from = 0;
        while let Some(p) = l[from..].find(&f) {
            let (a, b) = (from + p, from + p + f.len());
            if whole(l, a, b) {
                return true;
            }
            from = b;
        }
        false
    }
}

fn is_login(s: &str) -> bool {
    let mut cs = s.chars();
    cs.next().is_some_and(|c| c.is_ascii_lowercase())
        && s.len() <= 31
        && s.chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || "._-".contains(c))
        && !s.contains(' ')
}

/// The documents each anchor's forms occur in (a login only as a login), sorted.
#[must_use]
pub fn documents_of(docs: &[Doc], anchors: &[Anchor]) -> Vec<(String, Vec<String>)> {
    let index = DocIndex::new(docs);
    anchors
        .iter()
        .map(|a| {
            let login = a.kinds.iter().any(|k| k == "login");
            let ds: Vec<String> = docs
                .iter()
                .enumerate()
                .filter(|(i, _)| a.aliases.iter().any(|f| index.has(*i, f, login && is_login(f))))
                .map(|(_, d)| d.id.clone())
                .collect();
            (a.entity_id.clone(), ds)
        })
        .collect()
}

/// The scan: anchors new to the registry, provisional aliases of registry entities, and conflicts.
#[must_use]
#[allow(clippy::too_many_lines)]
pub fn scan(docs: &[Doc], terms: &[Term], known: &[Known], cfg: &Config) -> Scan {
    let on = |k: &str| cfg.kinds.contains(k);
    let mut acc = Acc::default();
    let by_id: BTreeMap<&str, &Doc> = docs.iter().map(|d| (d.id.as_str(), d)).collect_btree();
    for d in docs {
        if on("login") {
            scan_logins(&mut acc, d);
        }
        scan_paths(&mut acc, d);
        if on("service_name") {
            scan_service_names(&mut acc, d, &cfg.service_names);
        }
    }
    if on("work_item") {
        scan_work_items(&mut acc, docs);
    }
    if on("acronym") {
        scan_acronyms(&mut acc, terms, &by_id);
    }
    acc.raws.retain(|_, r| on(&r.kind));
    // registry forms
    let mut ex: BTreeMap<String, BTreeSet<usize>> = BTreeMap::new();
    for (i, k) in known.iter().enumerate() {
        for f in k.forms.iter().chain([&k.name, &k.entity_id]) {
            for key in [nkey(f), ckey(f), skey(f)] {
                if !key.is_empty() {
                    ex.entry(key).or_default().insert(i);
                }
            }
        }
    }
    // merge anchors that share a form and a type, in kind priority order
    let mut raws: Vec<Raw> = acc.raws.into_values().collect();
    raws.sort_by_key_dyn(|r| {
        (
            kinds().iter().position(|k| *k == r.kind).unwrap_or(99),
            r.key.clone(),
        )
    });
    let mut merged: Vec<Raw> = Vec::new();
    let mut idx: BTreeMap<String, usize> = BTreeMap::new();
    let mut extra_kinds: BTreeMap<usize, BTreeSet<String>> = BTreeMap::new();
    for r in raws {
        let hit = r.aliases.iter().find_map(|a| idx.get(&ckey(a)).copied());
        if let Some(h) = hit.filter(|h| merged[*h].type_id == r.type_id) {
            let m = &mut merged[h];
            m.aliases.extend(r.aliases.iter().cloned());
            m.docs.extend(r.docs.iter().cloned());
            for e in r.evidence {
                if m.evidence.len() < 3 && !m.evidence.iter().any(|(d, _)| *d == e.0) {
                    m.evidence.push(e);
                }
            }
            extra_kinds.entry(h).or_default().insert(r.kind.clone());
            for a in &r.aliases {
                idx.entry(ckey(a)).or_insert(h);
            }
            continue;
        }
        let mut r = r;
        if hit.is_some() {
            // the same form as an anchor of another type: that form names neither for certain
            let taken: BTreeSet<String> = r
                .aliases
                .iter()
                .filter(|a| idx.contains_key(&ckey(a)))
                .cloned()
                .collect();
            r.aliases.retain(|a| !taken.contains(a));
            if r.aliases.is_empty() {
                continue;
            }
        }
        let i = merged.len();
        for a in &r.aliases {
            idx.entry(ckey(a)).or_insert(i);
        }
        merged.push(r);
    }
    let index = DocIndex::new(docs);
    let mut out = Scan::default();
    let mut seen_alias: BTreeSet<String> = BTreeSet::new();
    for (i, r) in merged.into_iter().enumerate() {
        let mut kinds = vec![r.kind.clone()];
        kinds.extend(extra_kinds.remove(&i).unwrap_or_default());
        let name = r
            .names
            .iter()
            .max_by(|a, b| a.1.cmp(b.1).then_with(|| b.0.cmp(a.0)))
            .map(|(n, _)| n.clone())
            .unwrap_or_default();
        let hits: BTreeSet<usize> = r
            .aliases
            .iter()
            .flat_map(|a| [nkey(a), ckey(a), skey(a)])
            .filter_map(|k| ex.get(&k))
            .flatten()
            .copied()
            .collect();
        let mut docs_of: BTreeSet<String> = r.docs.clone();
        for (di, d) in docs.iter().enumerate() {
            if !docs_of.contains(&d.id)
                && r.aliases
                    .iter()
                    .any(|a| index.has(di, a, r.kind == "login" && is_login(a)))
            {
                docs_of.insert(d.id.clone());
            }
        }
        let docs_v: Vec<String> = docs_of.iter().cloned().collect();
        if !hits.is_empty() {
            if hits.len() != 1 {
                continue; // forms of two registry entities: nothing is certain
            }
            let k = &known[*hits.iter().next().unwrap_or(&0)];
            if kinds.iter().any(|x| x == "login") {
                let ew: BTreeSet<String> = nkey(&k.name).split(' ').map(str::to_string).collect();
                if !nkey(&name).split(' ').any(|w| ew.contains(w)) {
                    out.conflicts.push(Conflict {
                        entity_id: k.entity_id.clone(),
                        entity_name: k.name.clone(),
                        anchor: name.clone(),
                        kind: "login".into(),
                    });
                    continue;
                }
            }
            for a in &r.aliases {
                if ex.contains_key(&nkey(a))
                    || ex.contains_key(&ckey(a))
                    || ex.contains_key(&skey(a))
                    || !seen_alias.insert(ckey(a))
                {
                    continue;
                }
                out.aliases.push(AliasAnchor {
                    entity_id: k.entity_id.clone(),
                    alias: a.clone(),
                    kind: r.kind.clone(),
                    docs: docs_v.clone(),
                });
            }
            continue;
        }
        out.anchors.push(Anchor {
            entity_id: format!("anchor:{}:{}", r.kind, r.key),
            kinds,
            type_id: r.type_id.clone(),
            name,
            aliases: r.aliases.iter().cloned().collect(),
            docs: docs_v,
            evidence: r.evidence,
        });
    }
    out.anchors.sort_by_dyn(|a, b| a.entity_id.cmp(&b.entity_id));
    out.aliases
        .sort_by_dyn(|a, b| (&a.entity_id, &a.alias).cmp(&(&b.entity_id, &b.alias)));
    out
}
