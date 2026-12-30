//! rows-a4 (audit #4 backlog items 4 and 5): the rows a question about a PERSON needs that no word search ranks.
//!
//! * Item 4 (T-11, "what has <login> been doing on our tickets"): the person's own messages. A commenter on a ticket is in no row's
//!   owner or text, only in the block header of the message (`stated_by`), so a question naming the person found their messages only
//!   when a sentence also named them. A login written in lower case was no entity span at all. Now the person (a capitalised span, or a
//!   rare word of the question that is a person's id or alias) brings their own records (`commitments.query stated_by`), newest
//!   message first: those in the kind of document the question names (`documents.list kind`, the one source-kind test of WP3-5), else
//!   those that share a topic word with the question.
//! * Item 5 (H1-10, H1-12, "is the work going to hit Halim's ECD", "when is Halim out"): the person's leave and availability. A
//!   question that asks about a date or someone's time brings the person's own availability records (`tks_dates::items::availability`),
//!   nearest the day the question names, else nearest today (DR-2), newest first among equals.
//!
//! Both are candidate lists like every other search of the recall: they join the pool, and only coverage and rank fusion place them.

use super::{Run, TEXT_MAX, clip_chars, cues, question_day, s, stem, terms_of, today_of, toks};
use chrono::NaiveDate;
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use tks_core::SortDyn;

/// The score a row of a person list adds (as an ask row adds `W_ASK`).
pub(crate) const W_PERSON: f64 = 0.3;
/// At most this many people per question.
const PEOPLE_MAX: usize = 2;
/// The rare question words looked up as a person's id or alias (when no capitalised span named a person).
const WORD_LOOKUPS: usize = 2;
/// The person's newest own records read, and how many of them join the pool.
const OWN_READ: usize = 60;
const OWN_KEEP: usize = 8;
/// At most this many of a person's own messages per document.
const OWN_PER_DOC: usize = 1;
/// PR-2: the same for a question about nothing but the person.
const OWN_PER_DOC_ABOUT: usize = 2;
/// PR-2: the person's open records (they own), the newest rows of other people's text that name them, and the newest rows others
/// wrote after the person's message in the documents of their newest messages (the replies), each at most this many, one per document
/// (the replies two).
const OWNED_KEEP: usize = 4;
const MENTION_READ: usize = 200;
const MENTION_KEEP: usize = 4;
const REPLY_DOCS: usize = 3;
const REPLY_PER_DOC: usize = 2;
/// The person's availability records that join the pool.
const AVAIL_KEEP: usize = 5;
/// The words a search for availability records holds (any of them).
const AVAIL_WORDS: &str =
    "leave out off ooo pto vacation available unavailable availability wfh away back holiday flying travel";
/// CN-2: the words a search for a person's departure holds (any of them); [`is_departure`] keeps the records that say it.
const DEPART_WORDS: &str = "leave leaving left quit move moving moved transfer transferring transferred switch switching join joining last";
/// Question words that ask about someone's time.
const TIME_WORDS: [&str; 9] = [
    "leave",
    "available",
    "availability",
    "ooo",
    "pto",
    "vacation",
    "holiday",
    "holidays",
    "absent",
];

/// One candidate list of a person: whose, what (`own` messages or `availability`), its rows, whether they get [`W_PERSON`].
#[derive(Debug)]
pub(crate) struct List {
    pub person: String,
    pub what: &'static str,
    pub rows: Vec<Value>,
    pub boost: bool,
}

/// One person the question names.
#[derive(Debug, Clone)]
pub(crate) struct Person {
    pub id: String,
    /// lower-case word stems of the person's name and of the question words that named them
    pub forms: HashSet<String>,
    /// PR-1: the sender surfaces (`stated_by`) of a person the corpus knows only by their message headers (no entity); empty for an
    /// entity, whose id matches every surface that resolves to it
    pub senders: Vec<String>,
    /// PR-2: the words of the question that named the person (what a mention of them in someone else's text holds)
    pub named_by: Vec<String>,
    /// NM-1: the person's first-name forms and the other known people who share them
    pub names: crate::namesake::Names,
}

fn person_of(e: &Value, named_by: &str) -> Option<Person> {
    if s(e, "type") != "Person" || s(e, "entity_id").is_empty() {
        return None;
    }
    let mut forms: HashSet<String> = toks(s(e, "name")).iter().map(|w| stem(w)).collect();
    forms.extend(toks(named_by).iter().map(|w| stem(w)));
    forms.extend(toks(s(e, "entity_id")).iter().map(|w| stem(w)));
    // NM-1: the first word of a name of two or more words is a first name
    let mut names = crate::namesake::Names::default();
    let nt = toks(s(e, "name"));
    if nt.len() >= 2 {
        names.weak.insert(nt[0].clone());
    }
    names.keys.insert(s(e, "entity_id").to_lowercase());
    names.keys.insert(crate::names::key(s(e, "name")));
    Some(Person {
        id: s(e, "entity_id").to_string(),
        forms,
        senders: Vec::new(),
        named_by: toks(named_by),
        names,
    })
}

/// The people a question names: the person entities the spans resolved to, then the rarest question words that are a person's id
/// or alias (a login in lower case is no span).
pub(crate) fn people(
    run: &mut Run<'_>,
    question: &str,
    entities: &[Value],
    rare: &[&(String, String)],
) -> Vec<Person> {
    let mut out: Vec<Person> = entities.iter().filter_map(|e| person_of(e, "")).collect();
    let mut looked = 0;
    for (w, st) in rare {
        if out.len() >= PEOPLE_MAX || looked >= WORD_LOOKUPS {
            break;
        }
        if w.chars().count() < 4
            || !w.chars().all(char::is_alphabetic)
            || out.iter().any(|p| p.forms.contains(st))
        {
            continue;
        }
        // a capitalised word was a span already; only a word the question writes in lower case is looked up here
        if !toks(question).contains(w)
            || question.split_whitespace().any(|x| {
                x.trim_matches(|c: char| !c.is_alphanumeric()) == w && x.starts_with(char::is_uppercase)
            })
        {
            continue;
        }
        looked += 1;
        let r = run.call(
            "entities.search",
            json!({"text": clip_chars(w, TEXT_MAX), "limit": 1}),
        );
        let Some(m) = r.get("matches").and_then(Value::as_array).and_then(|a| a.first()) else {
            continue;
        };
        let exact = matches!(s(m, "how"), "id" | "alias" | "name")
            && m.get("score").and_then(Value::as_f64).unwrap_or(0.0) >= 0.9;
        if let Some(p) = m.get("entity").filter(|_| exact).and_then(|e| person_of(e, w))
            && !out.iter().any(|x| x.id == p.id)
        {
            out.push(p);
        }
    }
    if out.len() < PEOPLE_MAX {
        senders_of(run, question, &mut out);
    }
    out.truncate(PEOPLE_MAX);
    // the question words that named each person
    let q = toks(question);
    for p in &mut out {
        if p.named_by.is_empty() {
            p.named_by = q
                .iter()
                .filter(|w| p.forms.contains(&stem(w)) && w.chars().count() >= 3)
                .cloned()
                .collect();
        }
        // NM-1: the question's short form of a first name is a first name too; a question that names the person by first names only
        // is a bare first-name question
        let firsts: Vec<String> = p.names.weak.iter().cloned().collect();
        for w in &p.named_by {
            if firsts.iter().any(|f| crate::names::short_form(w, f)) {
                p.names.weak.insert(w.clone());
            }
        }
        p.names.bare = !p.named_by.is_empty() && p.named_by.iter().all(|w| p.names.weak.contains(w));
    }
    out
}

/// PR-1: the people a question names whom no entity resolved, known by the sender headers of their messages (`stated_by`): each
/// capitalised span no person entity covers, and each lower-case question word that may be a login, looked up among the senders
/// ([`SENDERS_OP`](crate::SENDERS_OP)). A name matches a sender by [`name_matches`]; a first name alone (`Doug`) that matches more
/// than one person is a namesake and names nobody. A sender whose surface resolves to an entity is that entity.
fn senders_of(run: &mut Run<'_>, question: &str, out: &mut Vec<Person>) {
    let covered = |out: &[Person], sp: &str| {
        let w = toks(sp);
        !w.is_empty() && out.iter().any(|p| w.iter().all(|x| p.forms.contains(&stem(x))))
    };
    let mut names: Vec<String> = Vec::new();
    for sp in super::spans(question) {
        let w = toks(&sp);
        if (1..=3).contains(&w.len())
            && w.iter()
                .all(|x| x.chars().count() >= 2 && x.chars().all(char::is_alphabetic))
            && !covered(out, &sp)
            && !w.iter().all(|x| words_are_cues(&stem(x)))
        {
            names.push(sp);
        }
    }
    let raw: Vec<&str> = question.split_whitespace().collect();
    for w in toks(question) {
        // a login is written in lower case: a word of 4 or more letters that no capitalised span holds
        if w.chars().count() >= 4
            && w.chars().all(|c| c.is_ascii_lowercase())
            && !cues().stop.contains(&w)
            && !words_are_cues(&stem(&w))
            && raw
                .iter()
                .any(|x| x.trim_matches(|c: char| !c.is_alphanumeric()) == w)
            && !covered(out, &w)
            && !names.iter().any(|n| toks(n).contains(&w))
        {
            names.push(w);
        }
    }
    names.truncate(4);
    if names.is_empty() {
        return;
    }
    let r = run.call(crate::SENDERS_OP, json!({"names": names}));
    let rows: Vec<Value> = r
        .get("rows")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    for name in &names {
        let hits: Vec<&Value> = rows.iter().filter(|x| s(x, "name") == name).collect();
        // one person per entity, else per surface's name key (`Last, First` and `First Last` are one person)
        let mut groups: Vec<(String, Vec<&Value>)> = Vec::new();
        for h in hits {
            let key = h
                .get("entity_id")
                .and_then(Value::as_str)
                .filter(|e| !e.is_empty())
                .map_or_else(
                    || format!("~{}", crate::names::key(s(h, "surface"))),
                    str::to_string,
                );
            match groups.iter_mut().find(|(k, _)| *k == key) {
                Some((_, v)) => v.push(h),
                None => groups.push((key, vec![h])),
            }
        }
        // a first name alone that names two people names nobody (a namesake)
        if groups.is_empty() || (groups.len() > 1 && toks(name).len() == 1) {
            continue;
        }
        let (key, members) = &groups[0];
        let mut forms: HashSet<String> = toks(name).iter().map(|w| stem(w)).collect();
        for m in members {
            forms.extend(toks(&crate::names::key(s(m, "surface"))).iter().map(|w| stem(w)));
        }
        // NM-1: the first names of the person's surfaces, and the question's word that is one of them (or its short form)
        let mut names = crate::namesake::Names::default();
        for m in members {
            let k = crate::names::key(s(m, "surface"));
            let kt: Vec<&str> = k.split(' ').collect();
            if kt.len() >= 2 {
                names.weak.insert(kt[0].to_string());
            }
            names.keys.insert(k.clone());
            names.keys.insert(s(m, "surface").to_lowercase());
        }
        let p = if key.starts_with('~') {
            names.keys.insert(s(members[0], "surface").to_lowercase());
            Person {
                id: s(members[0], "surface").to_string(),
                forms,
                senders: members.iter().map(|m| s(m, "surface").to_string()).collect(),
                named_by: toks(name),
                names,
            }
        } else {
            forms.extend(toks(key).iter().map(|w| stem(w)));
            names.keys.insert(key.to_lowercase());
            Person {
                id: key.clone(),
                forms,
                senders: Vec::new(),
                named_by: toks(name),
                names,
            }
        };
        if !out.iter().any(|x| x.id == p.id) && out.len() < PEOPLE_MAX {
            out.push(p);
        }
    }
}

/// PR-1: whether a person's name as a question writes it names a sender surface (`Rutherford, Douglas`, `Douglas Rutherford`,
/// `dougrut`). A login (one word, the surface's only word) must be equal. `First Last` needs the surname equal and the first name
/// equal or its short form (`Doug` for `Douglas`, `Matt` for `Matthew`: a prefix of 3 or more letters). One word alone is the
/// first name (or its short form) or the surname of a sender of two or more words. A surface of a machine (digits, `-` or `_` in a
/// word) matches only a login.
pub(crate) fn name_matches(name: &str, surface: &str) -> bool {
    let n: Vec<String> = name
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_lowercase)
        .collect();
    if n.is_empty() || n.len() > 3 || n.iter().any(|w| w.chars().count() < 2) {
        return false;
    }
    let (first, last, all) = crate::names::parts(surface);
    if all.is_empty() {
        return false;
    }
    let machine = crate::names::is_machine(surface);
    let short = crate::names::short_form;
    if all.len() == 1 {
        return n.len() == 1 && n[0] == all[0];
    }
    if machine {
        return false;
    }
    match n.as_slice() {
        [one] => one.chars().count() >= 3 && (short(one, &first) || *one == last),
        [f, .., l] => short(f, &first) && *l == last,
        [] => false,
    }
}

/// A `commitments.query` row as a search row (kind `commitment`), dated by its record's day (WP3-1 `record_day`).
fn as_row(c: &Value) -> Value {
    let day = tks_dates::record_day(
        c.get("stated_at").and_then(Value::as_str),
        c.get("doc_date").and_then(Value::as_str),
    )
    .unwrap_or_default();
    json!({"kind": "commitment", "id": s(c, "rec_id"), "doc_id": s(c, "source_doc"), "doc_date": s(c, "doc_date"), "date": day,
           "doc_title": s(c, "doc_title"), "text": s(c, "text"), "quote": s(c, "quote"), "status": c.get("status").cloned().unwrap_or(Value::Null),
           "record_kind": s(c, "kind"), "due": c.get("due_display").or_else(|| c.get("due")).cloned().unwrap_or(Value::Null),
           "owner_surface": c.get("owner_name").filter(|v| !v.is_null()).or_else(|| c.get("owner_surface")).cloned().unwrap_or(Value::Null),
           "stated_by": c.get("stated_by").cloned().unwrap_or(Value::Null),
           "flags": c.get("flags").cloned().unwrap_or_else(|| json!([]))})
}

/// The kinds of document the question names (`kind_*` cues, WP3-5).
fn asked_kinds(question: &str) -> Vec<tks_textnorm::kind::SourceKind> {
    let raw: Vec<String> = toks(question);
    let hit = |w: &str| {
        raw.iter()
            .any(|t| t == w || stem(t) == stem(w) || t.strip_suffix('s') == Some(w))
    };
    cues()
        .kinds
        .iter()
        .filter(|(_, ws)| ws.iter().any(|w| hit(w)))
        .map(|(k, _)| *k)
        .collect()
}

fn newest_first(rows: &mut [Value]) {
    rows.sort_by_dyn(|a, b| {
        s(b, "date")
            .cmp(s(a, "date"))
            .then_with(|| s(a, "id").cmp(s(b, "id")))
    });
}

/// The candidate lists for the people a question names (see the module documentation), each with whether its rows get [`W_PERSON`].
#[allow(clippy::too_many_lines)] // one candidate list per person and what it brings, in order
pub(crate) fn lists(
    run: &mut Run<'_>,
    question: &str,
    as_of: Option<&str>,
    people: &[Person],
    date_intent: bool,
) -> Vec<List> {
    let mut out = Vec::new();
    if people.is_empty() {
        return out;
    }
    let kinds = asked_kinds(question);
    let about_time = asks_about_time(question, date_intent);
    let qday: Option<NaiveDate> =
        today_of(as_of).and_then(|t| question_day(question, t).or_else(|| month_named(question, t)));
    // the documents of the kinds the question names (newest 200 of each)
    let mut kind_docs: Option<HashSet<String>> = None;
    for k in &kinds {
        let mut q = json!({"kind": k.name(), "limit": 200});
        if let Some(d) = as_of {
            q["date_to"] = json!(d);
        }
        let r = run.call("documents.list", q);
        let set = kind_docs.get_or_insert_with(HashSet::new);
        for d in r.get("items").and_then(Value::as_array).into_iter().flatten() {
            set.insert(s(d, "doc_id").trim_end_matches(".md").to_string());
        }
    }
    for p in people {
        let topic: Vec<String> = terms_of(question)
            .into_iter()
            .map(|(_, st)| st)
            .filter(|st| !p.forms.contains(st) && !words_are_cues(st))
            .collect();
        // item 4: the person's own messages, when the question names a kind of document or nothing but the person (and cue words)
        let mut own: Vec<Value> = Vec::new();
        if kind_docs.is_some() || topic.is_empty() {
            // PR-1: a person known only by their headers is looked up by each of their sender surfaces
            let whose: Vec<String> = if p.senders.is_empty() {
                vec![p.id.clone()]
            } else {
                p.senders.clone()
            };
            for who in &whose {
                let mut q = json!({"stated_by": who, "limit": OWN_READ});
                if let Some(d) = as_of {
                    q["as_of"] = json!(d);
                }
                if let Some(docs) = &kind_docs {
                    let mut ids: Vec<&String> = docs.iter().collect();
                    ids.sort_dyn();
                    q["doc"] = json!(ids);
                }
                own.extend(
                    run.call("commitments.query", q)
                        .get("commitments")
                        .and_then(Value::as_array)
                        .into_iter()
                        .flatten()
                        .map(as_row),
                );
            }
            let mut seen_own = HashSet::new();
            own.retain(|r| seen_own.insert(s(r, "id").to_string()));
            let mut keep: Vec<Value> = own
                .iter()
                .filter(|r| {
                    kind_docs
                        .as_ref()
                        .is_none_or(|docs| docs.contains(s(r, "doc_id").trim_end_matches(".md")))
                })
                .cloned()
                .collect();
            // the newest messages first (what someone has been doing lately), one per document: of a document's messages the one whose
            // text names the person (it says what they did), else the newest
            newest_first(&mut keep);
            let names = |r: &Value| toks(s(r, "text")).iter().any(|w| p.forms.contains(&stem(w)));
            let mut first_of: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
            for (i, r) in keep.iter().enumerate() {
                first_of.entry(s(r, "doc_id").to_string()).or_insert(i);
            }
            keep.sort_by_key_dyn(|r| (first_of[s(r, "doc_id")], !names(r)));
            // PR-2: a question about nothing but the person reads two of a document's messages (an ask and its date are often two)
            let each = if topic.is_empty() {
                OWN_PER_DOC_ABOUT
            } else {
                OWN_PER_DOC
            };
            let keep = per_doc(keep, each, OWN_KEEP);
            if !keep.is_empty() {
                out.push(List {
                    person: p.id.clone(),
                    what: "own",
                    rows: keep.clone(),
                    boost: true,
                });
            }
            if topic.is_empty() {
                out.extend(about_lists(run, as_of, p, &keep));
            }
        }
        // item 5: the person's availability; CN-2: also when the question asks about nothing but the person (`what's going on with
        // <name>`), with the person's departure (leaving the team, moving to another team), newest first
        let about_person = topic.is_empty();
        if about_time || about_person {
            let mut req = run.base.clone();
            let words: String = std::iter::once(AVAIL_WORDS.to_string())
                .chain(tks_site::site().away_words.iter().cloned())
                .collect::<Vec<_>>()
                .join(" ");
            req.insert("text".into(), json!(words));
            req.insert("limit".into(), json!(50));
            req.insert("match".into(), json!("any"));
            req.insert("owner".into(), json!(p.id));
            let found = run.call("facts.search", Value::Object(req.clone()));
            let depart = if about_person {
                req.insert("text".into(), json!(DEPART_WORDS));
                run.call("facts.search", Value::Object(req))
            } else {
                Value::Null
            };
            let rows_of = |v: &Value| {
                v.get("rows")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default()
            };
            let mut avail: Vec<Value> = rows_of(&found)
                .iter()
                .chain(own.iter())
                .filter(|r| {
                    s(r, "kind") == "commitment"
                        && tks_dates::items::availability::is_availability(s(r, "text"))
                })
                .chain(
                    rows_of(&depart)
                        .iter()
                        .filter(|r| s(r, "kind") == "commitment" && is_departure(s(r, "text"))),
                )
                .cloned()
                .collect();
            let mut seen = HashSet::new();
            avail.retain(|r| seen.insert(s(r, "id").to_string()));
            if let Some(d) = qday {
                avail.sort_by_key_dyn(|r| (days_from(r, d), s(r, "id").to_string()));
            } else {
                // DR-2: a question that names no day asks about now: the record nearest today first (a period it names that holds
                // today is 0 days away), the newest first among equals
                newest_first(&mut avail);
                if let Some(t) = today_of(as_of) {
                    avail.sort_by_key_dyn(|r| days_from(r, t));
                }
            }
            let avail = per_doc(avail, 1, AVAIL_KEEP);
            if !avail.is_empty() {
                out.push(List {
                    person: p.id.clone(),
                    what: "availability",
                    rows: avail,
                    boost: true,
                });
            }
        }
    }
    out
}

/// PR-2: the lists of a question about nothing but a person (`what has <name> been asking me`, `what is <name> on the hook for`,
/// `what's changed for <name>`), besides their own messages (`own`): what they own and is open (`owned`), the newest rows of other
/// people's text that name them (`mentioned`; mail and posts about them), and what others wrote after the person's message in the
/// documents of their newest messages (`replies`: the answer to their ask, a correction of their note). Newest first, bounded.
fn about_lists(run: &mut Run<'_>, as_of: Option<&str>, p: &Person, own: &[Value]) -> Vec<List> {
    let mut out = Vec::new();
    let mut taken: HashSet<String> = own.iter().map(|r| s(r, "id").to_string()).collect();
    let commitments = |run: &mut Run<'_>, q: Value| -> Vec<Value> {
        run.call("commitments.query", q)
            .get("commitments")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .map(as_row)
            .collect()
    };
    // owned: the person's records still ahead (open, planned or blocked), newest first
    let mut q = json!({"owner": if p.senders.is_empty() { p.id.clone() } else { p.senders[0].clone() }, "status": ["open", "planned", "blocked"], "limit": OWN_READ});
    if let Some(d) = as_of {
        q["as_of"] = json!(d);
    }
    let mut owned = commitments(run, q);
    owned.retain(|r| !taken.contains(s(r, "id")));
    newest_first(&mut owned);
    let owned = per_doc(owned, 1, OWNED_KEEP);
    taken.extend(owned.iter().map(|r| s(r, "id").to_string()));
    if !owned.is_empty() {
        out.push(List {
            person: p.id.clone(),
            what: "owned",
            rows: owned,
            boost: true,
        });
    }
    // mentioned: rows whose text names the person by the words the question named them with, newest first
    if !p.named_by.is_empty() {
        let mut req = run.base.clone();
        req.insert("text".into(), json!(clip_chars(&p.named_by.join(" "), TEXT_MAX)));
        req.insert("limit".into(), json!(MENTION_READ));
        req.insert("match".into(), json!("all"));
        let r = run.call("facts.search", Value::Object(req));
        let mut rows: Vec<Value> = r
            .get("rows")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter(|x| !taken.contains(s(x, "id")) && s(x, "kind") != "document")
            .cloned()
            .collect();
        newest_first(&mut rows);
        let rows = per_doc(rows, 1, MENTION_KEEP);
        taken.extend(rows.iter().map(|r| s(r, "id").to_string()));
        if !rows.is_empty() {
            out.push(List {
                person: p.id.clone(),
                what: "mentioned",
                rows,
                boost: true,
            });
        }
    }
    // replies: in the documents of the person's newest messages, the newest rows someone else wrote on or after the person's day
    let mut docs: Vec<(String, String)> = Vec::new();
    for r in own {
        let d = s(r, "doc_id").to_string();
        if !d.is_empty() && !docs.iter().any(|(x, _)| *x == d) {
            docs.push((d, s(r, "date").to_string()));
        }
    }
    let mut replies: Vec<Value> = Vec::new();
    for (d, day) in docs.iter().take(REPLY_DOCS) {
        let mut q = json!({"doc": [d], "limit": OWN_READ});
        if let Some(a) = as_of {
            q["as_of"] = json!(a);
        }
        let mut rows: Vec<Value> = commitments(run, q)
            .into_iter()
            .filter(|x| {
                let by = s(x, "stated_by");
                !by.is_empty()
                    && !taken.contains(s(x, "id"))
                    && s(x, "date") >= day.as_str()
                    && !p.senders.iter().any(|w| w == by)
                    && !(p.senders.is_empty()
                        && (by == p.id || toks(by).iter().all(|w| p.forms.contains(&stem(w)))))
            })
            .collect();
        newest_first(&mut rows);
        replies.extend(rows.into_iter().take(REPLY_PER_DOC));
    }
    if !replies.is_empty() {
        out.push(List {
            person: p.id.clone(),
            what: "replies",
            rows: replies,
            boost: true,
        });
    }
    out
}

/// LR-2: whether a question asks about nothing but the people it names (`What is <name> working on?`, `What's going on with <name>?`):
/// every word of it is a person's, a cue or a stop word. Such a question asks what the person is doing now.
pub(crate) fn about_them_only(question: &str, people: &[Person]) -> bool {
    !people.is_empty()
        && terms_of(question)
            .into_iter()
            .all(|(_, st)| people.iter().any(|p| p.forms.contains(&st)) || words_are_cues(&st))
}

/// Whether a question asks about a date or someone's time: a date question, a question that reads as availability itself, a word
/// that is always about someone's time (`leave`, `vacation`, `available`), or `out` / `off` / `away` / `back` right after a form of
/// `be` and a name (`is Halim out`, `when is Teju back`).
fn asks_about_time(question: &str, date_intent: bool) -> bool {
    let w = toks(question);
    date_intent
        || tks_dates::items::availability::is_availability(question)
        || w.iter()
            .any(|x| TIME_WORDS.contains(&x.as_str()) || tks_site::site().away_words.iter().any(|a| a == x))
        || w.iter().enumerate().any(|(i, x)| {
            matches!(x.as_str(), "out" | "off" | "away" | "back")
                && (1..=2).any(|k| {
                    i.checked_sub(k).is_some_and(|j| {
                        matches!(w[j].as_str(), "is" | "are" | "was" | "were" | "be" | "will")
                    })
                })
        })
}

/// CN-2: whether a record says that someone leaves their team or company or moves to another team (`will leave the team at the end
/// of this week`, `decided to move to a different team`, `transferring to another org`, `Friday is her last day`). A verb of leaving
/// or moving with a team or company word after it, or `last day`; not `leave a comment`, `moved the meeting`, `left a note`.
pub(crate) fn is_departure(text: &str) -> bool {
    static R: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let rx = R.get_or_init(|| {
        regex::Regex::new(
            r"(?i)\b(?:(?:leav(?:e|es|ing)|left|quit(?:s|ting)?)(?:\s+(?:the|our|my|his|her|their|this|that|(?-i:[A-Z])\S*)){0,3}\s+(?:team|company|org|organi[sz]ation|group)\b|(?:mov(?:e|es|ed|ing)|transfer(?:s|red|ring)?|switch(?:es|ed|ing)?|join(?:s|ed|ing)?)\s+(?:over\s+)?(?:to|into)?\s*(?:a|an|the)?\s*(?:different|another|new|other)\s+(?:team|org|organi[sz]ation|group|role)\b|last\s+day\b)",
        )
        .unwrap_or_else(|_| unreachable!())
    });
    rx.is_match(text)
}

/// A question word that only asks for a time, a kind of document or the reader (no topic).
fn words_are_cues(st: &str) -> bool {
    let c = cues();
    c.general.iter().any(|w| stem(w) == st)
        || c.person.iter().any(|w| stem(w) == st)
        || c.bound.contains(st)
        || c.relative.contains(st)
        || c.now.contains(st)
        || c.kinds.iter().any(|(_, ws)| ws.iter().any(|w| stem(w) == st))
        || c.me.contains(st)
        || c.person_more.iter().any(|w| stem(w) == st)
}

/// At most `each` rows of a document, in the rows' order, at most `n` in all (one document never fills a person's list).
fn per_doc(rows: Vec<Value>, each: usize, n: usize) -> Vec<Value> {
    let mut seen: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    rows.into_iter()
        .filter(|r| {
            let c = seen.entry(s(r, "doc_id").to_string()).or_default();
            *c += 1;
            *c <= each
        })
        .take(n)
        .collect()
}

/// How far a record's time is from `day`: 0 when `day` lies inside a period the text names (`from 9/28 until 10/26`,
/// `11/26-12/01`), else the fewest days between `day` and the record's day or a date its text names. A year-less `m/d` takes the
/// record's year (the next year when it reads more than six months before the record's day).
fn days_from(r: &Value, day: NaiveDate) -> i64 {
    let own = if s(r, "date").is_empty() {
        s(r, "doc_date")
    } else {
        s(r, "date")
    };
    let Some(base) = tks_dates::parse_date_value(&json!(own)) else {
        return i64::MAX;
    };
    let mut dates = vec![base];
    dates.extend(text_dates(s(r, "text"), base));
    let mut best = dates
        .iter()
        .map(|x| (*x - day).num_days().abs())
        .min()
        .unwrap_or(i64::MAX);
    let named: Vec<NaiveDate> = dates[1..].to_vec();
    for w in named.windows(2) {
        if w[0] <= day && day <= w[1] {
            best = 0;
        }
    }
    best
}

/// The dates a text names, in order: ISO days and `m/d` days (the year of `base`, or the next one).
fn text_dates(text: &str, base: NaiveDate) -> Vec<NaiveDate> {
    use chrono::Datelike;
    static RX: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let rx = RX.get_or_init(|| {
        regex::Regex::new(r"\b(\d{4})-(\d{2})-(\d{2})\b|\b(\d{1,2})/(\d{1,2})\b")
            .unwrap_or_else(|_| unreachable!())
    });
    let n = |c: Option<regex::Match<'_>>| c.and_then(|m| m.as_str().parse::<u32>().ok());
    rx.captures_iter(text)
        .filter_map(|c| {
            if let (Some(y), Some(m), Some(d)) = (n(c.get(1)), n(c.get(2)), n(c.get(3))) {
                return NaiveDate::from_ymd_opt(i32::try_from(y).ok()?, m, d);
            }
            let (m, d) = (n(c.get(4))?, n(c.get(5))?);
            let x = NaiveDate::from_ymd_opt(base.year(), m, d)?;
            if (base - x).num_days() > 183 {
                NaiveDate::from_ymd_opt(base.year() + 1, m, d)
            } else {
                Some(x)
            }
        })
        .collect()
}

/// The middle of the month a question names by its name alone (`in October`), in the year of `today` or the one before it when that
/// month is still to come.
fn month_named(question: &str, today: NaiveDate) -> Option<NaiveDate> {
    use chrono::Datelike;
    const NAMES: [&str; 12] = [
        "january",
        "february",
        "march",
        "april",
        "may",
        "june",
        "july",
        "august",
        "september",
        "october",
        "november",
        "december",
    ];
    let w = toks(question);
    let m = w.iter().find_map(|x| {
        NAMES
            .iter()
            .position(|n| n == x || (x.len() >= 3 && n.starts_with(x.as_str()) && x != "may"))
    })?;
    let m = u32::try_from(m + 1).ok()?;
    let y = if m > today.month() {
        today.year() - 1
    } else {
        today.year()
    };
    NaiveDate::from_ymd_opt(y, m, 15)
}

/// DN-3: whether a row names the person by a STRONG form (NM-1): a word of its text, quote, subject, owner, sender or document title
/// is one of the person's forms that is not a first name, an entity field is the person's id, or its sender is one of their surfaces.
fn strongly_names(words: &HashSet<String>, r: &Value, p: &Person) -> bool {
    let weak: HashSet<String> = p.names.weak.iter().map(|w| stem(w)).collect();
    p.forms.iter().any(|f| !weak.contains(f) && words.contains(f))
        || ["owner_entity_id", "subject_entity_id", "subject", "object"]
            .iter()
            .any(|k| !p.id.is_empty() && s(r, k) == p.id)
        || p.senders.iter().any(|x| x == s(r, "stated_by"))
}

/// NM-1: whether a weak form `w` of person `p` used in a document names them: the document names the person by a strong form, or the
/// question named them by a first name only, or no other REGISTRY person has that first name and the document names none of the
/// other known people who have it (a registry person or a sender known by the header) by a strong form.
fn weak_counts(p: &Person, w: &str, ctx_p: bool, ctx_other: bool) -> bool {
    if ctx_p || p.names.bare {
        return true;
    }
    let shared = p
        .names
        .others
        .get(w)
        .is_some_and(|os| os.iter().any(|o| o.registry));
    !shared && !ctx_other
}

/// DN-3: the documents (keys without `.md`) of the rows the person lists brought and of the documents that name one of the people:
/// by a strong form in any of its candidate rows, or by a first name written as a name when [`weak_counts`] (NM-1).
pub(crate) fn docs_naming<'a>(
    rows: impl Iterator<Item = &'a Value>,
    people: &[Person],
    person_keys: &HashSet<String>,
    key: fn(&Value) -> String,
) -> HashSet<String> {
    #[derive(Default)]
    struct Doc {
        named: bool,
        ctx: Vec<bool>,
        // per (person, weak form): used as a name / another person who has it named
        weak: HashMap<(usize, String), (bool, bool)>,
    }
    let mut docs: HashMap<String, Doc> = HashMap::new();
    for r in rows {
        let d = s(r, "doc_id").trim_end_matches(".md").to_string();
        if d.is_empty() {
            continue;
        }
        let doc = docs.entry(d).or_default();
        doc.ctx.resize(people.len(), false);
        if person_keys.contains(&key(r)) {
            doc.named = true;
        }
        let (words, raw) = crate::namesake::row_words(r);
        for (i, p) in people.iter().enumerate() {
            if strongly_names(&words, r, p) {
                doc.ctx[i] = true;
            }
            for w in &p.names.weak {
                let used = crate::namesake::written_as_name(&raw, w);
                let other = p
                    .names
                    .others
                    .get(w)
                    .is_some_and(|os| os.iter().any(|o| crate::namesake::names_other(&words, r, o)));
                if used || other {
                    let e = doc.weak.entry((i, w.clone())).or_default();
                    e.0 |= used;
                    e.1 |= other;
                }
            }
        }
    }
    docs.into_iter()
        .filter(|(_, doc)| {
            doc.named
                || doc.ctx.iter().any(|x| *x)
                || doc
                    .weak
                    .iter()
                    .any(|((i, w), (used, other))| *used && weak_counts(&people[*i], w, doc.ctx[*i], *other))
        })
        .map(|(d, _)| d)
        .collect()
}
