//! The member-kind guard of the pack pre-check (DECISIONS RG-1, RG-2; ra-guard, from ra-week2's audit).
//!
//! RG-1: an `alias:` / `anchor:` answer folds every member of the group into one thing. When a member names a SUB-THING of that
//! thing, the fold attaches the sub-thing's facts to the thing itself: a milestone or event of it (`<X> GA`, `<X> launch`), a code
//! review of it (`<X> CR`, `PR for <X>`), or one of its packages (`<X>` + a package suffix, written as one compound word). Such an
//! answer is never applied automatically, and the pre-fill becomes a split that keeps those members apart: a member that is itself a
//! registry entity or a provisional anchor goes to it; otherwise a package becomes a new entity of the type the registry's package
//! anchors have (Concept when there are none), and a milestone or a code review is noise (neither is an entity of its own; the
//! thing's dates stay on the thing).
//!
//! The package suffixes come from the data: a provisional package anchor that is another registered thing's name plus one more word
//! (`<Name>` and `<Name><Word>` both registered) teaches `<Word>`, unless it is a kind word (`Service`, `Engine`, ...: such a
//! compound is a thing of its own kind, not a package of the shorter one); a word two or more package anchors teach is learned. A
//! few build-tool words no registry needs to teach are seeded. A member that is a registered thing of its own and extends the target's name is a sub-thing whatever its suffix.
//!
//! RG-2: when both judges answer `split` and every member resolves to a registry Person (a surface naming two people is split on
//! its separators, PC-1), the pre-fill carries that split (`people:` for one surface, `split:<m>=alias:<id>;...` for several)
//! instead of escalating on the class label alone. Never automatic.

use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use tks_anchors::scan::Known;

/// Milestone and event words: a member `<X> <word>` (or `<word> of <X>`) names an end point or event of `<X>`.
pub const MILESTONE_WORDS: &[&str] = &[
    "ga",
    "beta",
    "preview",
    "launch",
    "release",
    "go-live",
    "golive",
    "rollout",
    "roll-out",
    "cutover",
    "cut-over",
    "link-up",
    "dialup",
    "deadline",
    "milestone",
    "migration",
    "deprecation",
    "decommission",
    "sunset",
    "shutdown",
    "freeze",
    "kickoff",
    "kick-off",
    "deployment",
    "outage",
    "incident",
    "general availability",
    "code freeze",
];

/// Code-review words: a member `<X> <word>` (or `<word> for <X>`) names a review of a change to `<X>`. Not the plural `CRs` / `PRs`
/// as one word: an all-capital three-letter word is as often a name of its own.
pub const REVIEW_WORDS: &[&str] = &[
    "cr",
    "pr",
    "code review",
    "code reviews",
    "pull request",
    "pull requests",
    "change request",
];

/// Package suffixes no registry needs to teach: build-tool words of a source package (lower case).
pub const SEED_SUFFIXES: &[&str] = &[
    "tests",
    "test",
    "integtests",
    "integrationtests",
    "canary",
    "canaries",
    "dns",
    "strings",
    "scripts",
    "model",
    "client",
    "config",
    "infra",
    "assets",
];

/// How many package anchors must teach a suffix (RG-1).
pub const MIN_TEACHERS: usize = 2;

/// The connectives of a leading cue (`GA of X`, `CR for X`).
const CONNECTIVES: &[&str] = &["of", "for", "on", "to", "in"];

/// What a sub-thing member is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SubKind {
    Milestone,
    Review,
    Package,
}

impl SubKind {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Milestone => "milestone",
            Self::Review => "code review",
            Self::Package => "package",
        }
    }
}

/// One member kept apart, and the answer it gets.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sub {
    pub member: String,
    pub kind: SubKind,
    pub answer: String,
}

/// A registered thing: a registry entity (answer `alias:<id>`) or a provisional anchor (answer `anchor:<id>`).
#[derive(Debug, Clone)]
pub struct Thing {
    pub id: String,
    pub answer: String,
    pub package: bool,
    pub person: bool,
    pub forms: Vec<String>,
    /// a provisional anchor's block (`entity_id`, `type`, `name`, `kind`, `aliases`), as the pack turns an `anchor:` answer into an
    /// entity
    pub block: Option<Value>,
}

/// The registered things the guard looks members up in, and the package suffixes they teach.
#[derive(Debug, Clone, Default)]
pub struct Registry {
    things: Vec<Thing>,
    by_key: BTreeMap<String, Vec<usize>>,
    suffixes: BTreeSet<String>,
    /// the type most provisional package anchors have (`Concept` when there is none or a tie): a package kept apart without an anchor
    /// of its own becomes a new entity of that type
    package_type: String,
}

/// Lower-case letters and digits only.
#[must_use]
pub fn compact(s: &str) -> String {
    s.chars()
        .filter(char::is_ascii_alphanumeric)
        .flat_map(char::to_lowercase)
        .collect()
}

/// The words of a member, lower case, edge punctuation (`*`, `@`, quotes, commas) dropped.
fn words(s: &str) -> Vec<String> {
    s.split_whitespace()
        .map(|w| {
            w.trim_matches(|c: char| !c.is_alphanumeric() && c != '-')
                .to_lowercase()
        })
        .filter(|w| !w.is_empty())
        .collect()
}

/// The positions (in the letters and digits of `s`) where a new word of a compound starts: a capital after a small letter or a
/// digit, a capital followed by a small letter after a capital (`HTTPServer`: `Server`), a digit after a letter, any letter or digit
/// after a separator.
fn boundaries(s: &str) -> (Vec<char>, BTreeSet<usize>) {
    let mut chars = Vec::new();
    let mut at = BTreeSet::new();
    let mut sep = false;
    for c in s.chars() {
        if !c.is_ascii_alphanumeric() {
            sep = !chars.is_empty();
            continue;
        }
        let i = chars.len();
        if i > 0 {
            let p: char = chars[i - 1];
            let camel = c.is_ascii_uppercase() && (p.is_ascii_lowercase() || p.is_ascii_digit());
            let digit = c.is_ascii_digit() && p.is_ascii_alphabetic();
            if sep || camel || digit {
                at.insert(i);
            }
        }
        chars.push(c);
        sep = false;
    }
    // a capital run then a word: the last capital of the run starts the word
    for i in 1..chars.len().saturating_sub(1) {
        if chars[i - 1].is_ascii_uppercase()
            && chars[i].is_ascii_uppercase()
            && chars[i + 1].is_ascii_lowercase()
        {
            at.insert(i);
        }
    }
    (chars, at)
}

/// The suffix of compound `m` after a word boundary where its first part spells `base` (letters and digits, any case); `None` when
/// `m` is not `base` plus a further word.
#[must_use]
pub fn compound_suffix(m: &str, base: &str) -> Option<String> {
    let b = compact(base);
    if b.is_empty() {
        return None;
    }
    let (chars, at) = boundaries(m);
    let n = b.chars().count();
    if n >= chars.len() || !at.contains(&n) {
        return None;
    }
    let head: String = chars[..n].iter().flat_map(|c| c.to_lowercase()).collect();
    (head == b).then(|| chars[n..].iter().collect())
}

/// The last word of a compound (`OrbitCanary`: `Canary`).
fn last_word(s: &str) -> String {
    let (chars, at) = boundaries(s);
    let from = at.iter().next_back().copied().unwrap_or(0);
    chars[from..].iter().collect()
}

/// Is `w` (lower case) a kind word (`service`, `engine`, `team`, ...): a compound ending in it is a thing of its own kind.
fn kind_word(w: &str) -> bool {
    tks_autopromote::pure::TYPE_WORDS
        .iter()
        .any(|(_, ws)| ws.contains(&w))
}

impl Registry {
    /// The registry entities (`known`) and the provisional entities (`prov`, [`tks_anchors::Provisional::entities`], with their
    /// blocks).
    #[must_use]
    pub fn build(known: &[Known], prov: &[(Value, Value)]) -> Self {
        let mut r = Self::default();
        for k in known {
            let mut forms = vec![k.name.clone()];
            forms.extend(k.forms.iter().cloned());
            r.add(Thing {
                id: k.entity_id.clone(),
                answer: format!("alias:{}", k.entity_id),
                package: false,
                person: k.type_id == "Person",
                forms,
                block: None,
            });
        }
        for (e, block) in prov {
            let id = e["entity_id"].as_str().unwrap_or("").to_string();
            if id.is_empty() {
                continue;
            }
            let mut forms = vec![e["name"].as_str().unwrap_or("").to_string()];
            forms.extend(
                e["aliases"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .map(str::to_string),
            );
            let kind = e["kinds"][0].as_str().unwrap_or("").to_string();
            let mut b = block.clone();
            if b.is_object() {
                b["kind"] = Value::String(kind.clone());
            }
            r.add(Thing {
                id: id.clone(),
                answer: format!("anchor:{id}"),
                package: kind == "package",
                person: e["type"].as_str() == Some("Person"),
                forms,
                block: Some(b),
            });
        }
        r.learn();
        let mut types: BTreeMap<String, usize> = BTreeMap::new();
        for (e, _) in prov
            .iter()
            .filter(|(e, _)| e["kinds"][0].as_str() == Some("package"))
        {
            *types
                .entry(e["type"].as_str().unwrap_or("Concept").to_string())
                .or_insert(0) += 1;
        }
        let top = types.values().copied().max().unwrap_or(0);
        let mut best = types
            .iter()
            .filter(|(_, n)| **n == top && top > 0)
            .map(|(t, _)| t.clone());
        r.package_type = match (best.next(), best.next()) {
            (Some(t), None) => t,
            _ => "Concept".to_string(),
        };
        r
    }

    /// The type a package kept apart without an anchor of its own gets (the type of the registry's package anchors).
    #[must_use]
    pub fn package_type(&self) -> &str {
        if self.package_type.is_empty() {
            "Concept"
        } else {
            &self.package_type
        }
    }

    /// [`Self::build`] from a store and its corpus directory's provisional set.
    ///
    /// # Errors
    /// A store error.
    pub fn from_store(store: &dyn tks_store::Store, corpus_dir: &std::path::Path) -> crate::Result<Self> {
        let known = tks_anchors::load_known(store)?;
        let p = tks_anchors::load(corpus_dir);
        let prov: Vec<(Value, Value)> = p.entities.iter().map(|e| (e.clone(), p.block(e))).collect();
        Ok(Self::build(&known, &prov))
    }

    fn add(&mut self, t: Thing) {
        let i = self.things.len();
        let mut keys: BTreeSet<String> = t.forms.iter().map(String::as_str).map(compact).collect();
        keys.remove("");
        for k in keys {
            self.by_key.entry(k).or_default().push(i);
        }
        self.things.push(t);
    }

    /// A package anchor that is another registered thing's name plus ONE more word teaches that word, unless it is a kind word or
    /// a single letter; a word is learned when at least [`MIN_TEACHERS`] package anchors teach it (one odd package name teaches
    /// nothing).
    fn learn(&mut self) {
        let mut teachers: BTreeMap<String, BTreeSet<usize>> = BTreeMap::new();
        for (i, t) in self.things.iter().enumerate() {
            if !t.package {
                continue;
            }
            for f in &t.forms {
                if f.trim().contains(char::is_whitespace) {
                    continue;
                }
                let (chars, at) = boundaries(f);
                let Some(&n) = at.iter().next_back() else {
                    continue;
                };
                let head: String = chars[..n].iter().flat_map(|c| c.to_lowercase()).collect();
                let other = self.by_key.get(&head).is_some_and(|v| v.iter().any(|&j| j != i));
                let word: String = chars[n..].iter().flat_map(|c| c.to_lowercase()).collect();
                if other
                    && word.chars().count() >= 2
                    && word.chars().any(|c| c.is_ascii_alphabetic())
                    && !kind_word(&word)
                {
                    teachers.entry(word).or_default().insert(i);
                }
            }
        }
        let mut out: BTreeSet<String> = teachers
            .into_iter()
            .filter(|(_, t)| t.len() >= MIN_TEACHERS)
            .map(|(w, _)| w)
            .collect();
        out.extend(SEED_SUFFIXES.iter().map(|s| (*s).to_string()));
        self.suffixes = out;
    }

    /// The package suffixes (lower case): seeded and learned.
    #[must_use]
    pub fn suffixes(&self) -> &BTreeSet<String> {
        &self.suffixes
    }

    fn things_of(&self, s: &str) -> impl Iterator<Item = &Thing> {
        self.by_key
            .get(&compact(s))
            .into_iter()
            .flatten()
            .map(|&i| &self.things[i])
    }

    /// The forms of a registered thing (its name first); empty when unknown.
    #[must_use]
    pub fn forms_of(&self, id: &str) -> Vec<String> {
        self.things
            .iter()
            .find(|t| t.id == id)
            .map(|t| t.forms.clone())
            .unwrap_or_default()
    }

    /// The block of a provisional anchor.
    #[must_use]
    pub fn block_of(&self, id: &str) -> Option<&Value> {
        self.things
            .iter()
            .find(|t| t.id == id)
            .and_then(|t| t.block.as_ref())
    }

    /// The one registry Person a name is a form of (also written `Last, First`); `None` for none or several.
    #[must_use]
    pub fn person_of(&self, part: &str) -> Option<String> {
        let one = |s: &str| {
            let ids: BTreeSet<&str> = self
                .things_of(s)
                .filter(|t| t.person && t.answer.starts_with("alias:"))
                .map(|t| t.id.as_str())
                .collect();
            (ids.len() == 1).then(|| ids.into_iter().next().unwrap_or("").to_string())
        };
        let p = part.trim().trim_start_matches('@');
        one(p).or_else(|| {
            let (last, first) = p.split_once(',')?;
            let (last, first) = (last.trim(), first.trim());
            (!last.is_empty() && !first.is_empty() && !first.contains(','))
                .then(|| one(&format!("{first} {last}")))
                .flatten()
        })
    }

    /// Does a compound suffix name a package (it, or its last word, is a package suffix)?
    fn package_suffix(&self, suffix: &str) -> bool {
        self.suffixes.contains(&suffix.to_lowercase())
            || self.suffixes.contains(&last_word(suffix).to_lowercase())
    }
}

/// The cue a word phrase is (`MILESTONE_WORDS` / `REVIEW_WORDS`).
fn cue_of(phrase: &str) -> Option<SubKind> {
    if MILESTONE_WORDS.contains(&phrase) {
        Some(SubKind::Milestone)
    } else if REVIEW_WORDS.contains(&phrase) {
        Some(SubKind::Review)
    } else {
        None
    }
}

/// `<base> <cue>` or `<cue> [of|for|...] <base>`: the cue when the rest spells one of `keys`.
fn word_cue(m: &str, keys: &BTreeSet<String>) -> Option<SubKind> {
    let w = words(m);
    let n = w.len();
    for k in 1..=2usize.min(n.saturating_sub(1)) {
        if let Some(kind) = cue_of(&w[n - k..].join(" "))
            && keys.contains(&compact(&w[..n - k].concat()))
        {
            return Some(kind);
        }
        if let Some(kind) = cue_of(&w[..k].join(" ")) {
            let rest = if w.get(k).is_some_and(|x| CONNECTIVES.contains(&x.as_str())) {
                &w[k + 1..]
            } else {
                &w[k..]
            };
            if !rest.is_empty() && keys.contains(&compact(&rest.concat())) {
                return Some(kind);
            }
        }
    }
    None
}

/// The members of a group that name a sub-thing of the target (`target_id`, written `target_forms`), each with the answer that keeps
/// it apart. A member that spells a form of the target is the target itself and never a sub-thing.
#[must_use]
pub fn sub_things(members: &[String], target_id: &str, target_forms: &[String], reg: &Registry) -> Vec<Sub> {
    let target_keys: BTreeSet<String> = target_forms
        .iter()
        .map(String::as_str)
        .map(compact)
        .filter(|k| !k.is_empty())
        .collect();
    let mut out = Vec::new();
    for m in members {
        let key = compact(m);
        if key.is_empty() || target_keys.contains(&key) {
            continue;
        }
        // the bases: the target's forms and the other members (`<X>` and `<X>Qpt` in one group)
        let bases: BTreeSet<String> = target_keys
            .iter()
            .cloned()
            .chain(members.iter().map(String::as_str).map(compact))
            .filter(|k| !k.is_empty() && *k != key)
            .collect();
        let own = reg
            .things_of(m)
            .find(|t| t.id != target_id)
            .map(|t| t.answer.clone());
        let mut kind = word_cue(m, &bases);
        if kind.is_none() && !m.trim().contains(char::is_whitespace) {
            let forms: Vec<&String> = target_forms.iter().chain(members.iter()).collect();
            for b in forms {
                if compact(b) == key {
                    continue;
                }
                if let Some(s) = compound_suffix(m.trim().trim_start_matches('@'), b)
                    && (own.is_some() || reg.package_suffix(&s))
                {
                    kind = Some(SubKind::Package);
                    break;
                }
            }
        }
        if let Some(kind) = kind {
            let answer = own.unwrap_or_else(|| match kind {
                SubKind::Review | SubKind::Milestone => "noise".to_string(),
                SubKind::Package => format!("new:{}", reg.package_type()),
            });
            out.push(Sub {
                member: m.clone(),
                kind,
                answer,
            });
        }
    }
    out
}

/// The forms of the target of an agreed `alias:<id>` / `anchor:<id>` answer: the registry's, else the prepared item's anchor block or
/// suggestion, and the id itself.
fn target_forms(item: &Value, na: &str, reg: &Registry) -> Option<(String, Vec<String>)> {
    let id = na
        .strip_prefix("alias:")
        .or_else(|| na.strip_prefix("anchor:"))?
        .trim()
        .to_string();
    if id.is_empty() {
        return None;
    }
    let mut forms = reg.forms_of(&id);
    if item["anchor"]["entity_id"].as_str() == Some(id.as_str()) {
        forms.push(item["anchor"]["name"].as_str().unwrap_or("").to_string());
        forms.extend(
            item["anchor"]["aliases"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .map(str::to_string),
        );
    }
    for s in item["suggestions"].as_array().into_iter().flatten() {
        if s["entity_id"].as_str() == Some(id.as_str()) {
            forms.push(s["name"].as_str().unwrap_or("").to_string());
        }
    }
    // `anchor:service_name:foo` / `alias:foo-1a2b3c4d`: the last part of the id, without a hash tail
    let tail = id.rsplit(':').next().unwrap_or(&id);
    let tail = match tail.rsplit_once('-') {
        Some((h, x)) if x.len() == 8 && x.chars().all(|c| c.is_ascii_hexdigit()) => h,
        _ => tail,
    };
    forms.push(tail.to_string());
    forms.retain(|f| !f.trim().is_empty());
    Some((id, forms))
}

/// RG-1: the split that keeps the sub-thing members of an agreed `alias:` / `anchor:` answer apart, with those members; `None` when
/// no member is a sub-thing. `answer` is the judges' answer as written; `na` its [`crate::precheck::norm_answer`] form. A member
/// holding `;` or `=` cannot be written in a split: the result is then the judges' answer with the subs listed (the caller keeps it
/// from being automatic).
#[must_use]
pub fn guarded(item: &Value, answer: &str, na: &str, reg: &Registry) -> Option<(String, Vec<Sub>)> {
    if item["kind"].as_str() != Some("entity") {
        return None;
    }
    let (id, forms) = target_forms(item, na, reg)?;
    let members: Vec<String> = item["members"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_string)
        .collect();
    let subs = sub_things(&members, &id, &forms, reg);
    if subs.is_empty() {
        return None;
    }
    if members.iter().any(|m| m.contains(';') || m.contains('=')) {
        return Some((answer.trim().to_string(), subs));
    }
    let of = |m: &str| subs.iter().find(|s| s.member == m).map(|s| s.answer.clone());
    if members.len() == 1 {
        return Some((subs[0].answer.clone(), subs));
    }
    let parts: Vec<String> = members
        .iter()
        .map(|m| format!("{m}={}", of(m).unwrap_or_else(|| answer.trim().to_string())))
        .collect();
    Some((format!("split:{}", parts.join(";")), subs))
}

/// RG-2: the people answer of a group whose every member names registry Persons: one member that joins two or more people
/// (`people:<id>+<id>`), or two or more members each one person (`split:<m>=alias:<id>;...`); at least two distinct people.
#[must_use]
pub fn people_split(members: &[String], person: &dyn Fn(&str) -> Option<String>) -> Option<String> {
    if let [m] = members {
        let parts = tks_triage::people::parts_of(m)?;
        let mut ids: Vec<String> = Vec::new();
        for p in parts {
            let id = person(&p)?;
            if !ids.contains(&id) {
                ids.push(id);
            }
        }
        return (ids.len() >= 2).then(|| tks_triage::people::answer_of(&ids));
    }
    if members.len() < 2 || members.iter().any(|m| m.contains(';') || m.contains('=')) {
        return None;
    }
    let mut parts = Vec::new();
    let mut distinct = BTreeSet::new();
    for m in members {
        let id = person(m)?;
        distinct.insert(id.clone());
        parts.push(format!("{m}=alias:{id}"));
    }
    (distinct.len() >= 2).then(|| format!("split:{}", parts.join(";")))
}
