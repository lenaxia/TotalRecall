//! `tks-recall`: question-shaped retrieval over the read operations of Level 1 (DECISIONS RC-1..RC-6).
//!
//! * [`recall`] answers `tks_recall(question, as_of?, limit?)` (MCP) and `tks --workspace DIR recall "<question>"` (CLI). It runs the
//!   searches an answering agent tends not to run: the question itself, its rarest words together and in pairs, each named entity's
//!   owner / target-date / decision history when the question asks for one, the reader's asks when the question is about the reader, and
//!   a second look inside the two documents that score best. The rows are merged, scored by how much of the question's rare vocabulary
//!   they carry, de-duplicated, capped per document, and returned as compact cited evidence. An open item is followed by the later rows
//!   that share its words and report it done or happened (`later`). Read-only: only read operations are called.
//! * [`lean_search`] and [`render_search`] are the dense form of a `facts.search` result the MCP `tks_search` tool returns by default
//!   (`full: true` keeps the operation's own result).
//!
//! Every word list is in `data/cues.json`: ordinary English words, no names of any knowledge base.
//!
//! # The steps of [`recall`], in order (D3F-3, debt-pass3 Q2-3)
//!
//! Each step names its gate, the read source it asks (see [`READ_SOURCES`]; a backend without it answers an error and the step is a
//! no-op), whether its reads count toward `CALL_BUDGET` (40 reads) (the `over()` check), and its decision id.
//!
//! | # | step | gate | read source | budget | decision |
//! |---|---|---|---|---|---|
//! | 1 | validate the request, the limit floor, the cursor | always | | | RC-1, RC-19 |
//! | 2 | fold compound terms, then count every question word | compound candidates | `recall.words` | yes | TF-1, R5-5 |
//! | 2b | an acronym's term is held by its one supported expansion too | an acronym written in capitals | `recall.acronyms` | yes | AQ-1 |
//! | 3 | list: the question search | always | | yes | RC-3 |
//! | 4 | list: the rarest three words | rare words | | yes | RC-3 |
//! | 4b | (kept apart, pushed after step 11) the rows that write an expansion and not its acronym | an expansion taken | | yes | AQ-1 |
//! | 5 | (kept apart) every row holding the rarest word | the word is rare | | yes | R5-1 |
//! | 6 | list: the dated question's anchor document | a dated question | | yes (never cut) | RC-10 |
//! | 7 | (kept apart) the slot's own answer | `intent.slot` outside relative clauses and qualifying cues | `recall.subjects` | yes | RC-9, SN-1, SN-2 |
//! | 8 | lists: the named entities' histories | owner / date / decision cue outside relative clauses | | yes | RC-4, SN-1 |
//! | 9 | lists: the people the question names | names remain, `over()` | `recall.senders` | yes | PR-1, LR-2 |
//! | 10 | list: the reader's asks | the question is about the reader | | yes | RC-5 |
//! | 11 | lists: a second look in the two best documents | | | yes | RC-3 |
//! | 12 | lists: rows by their date | a date-anchored question | | yes | DQ-1 |
//! | 13 | term definitions and passages | best coverage < `PASSAGE_WHEN`, budget left | `recall.terms` | yes | RC-7 |
//! | 14 | status rows of a code-like name, ticket state changes | status cue, `over()` | `recall.holders` | yes | ST-2, ST-3, ST-4 |
//! | 14b | the reader's team's ownership statement, joined like a status row | `which of our ...` (`ours` cues) | `recall.ours` | listed, never cut | OW-1 |
//! | 14c | the intermediate's rows of a producer -> destination path, joined like a status row | `... into ...` / `consume` (`intake` cues), an unregistered name and a registered one | `recall.intake` | counted, then subtracted | PX-1 |
//! | 15 | one-row lists: project documents about a named Service | always | `recall.about` | counted, then subtracted | PL-2 |
//! | 16 | `merge`: rank fusion over the lists | | | | RC-3 |
//! | 17 | crowding cut, reached rows, status rows join, scoring | | | | RC-18, R5-1, ST-2 |
//! | 18 | pick and `spread`; slot answers first | | | | RC-18, RC-9 |
//! | 19 | conversation neighbours after the matching row | `over(calls - about)` | `recall.conversation` | yes | CN-1, LR-1 |
//! | 20 | `later` and disputes | | | | RC-2, RT-1 |
//! | 20b | newer states: a blocked row's object in the newest other document | a blocker or `status` fact on page 1 | `recall.newer` | listed, never cut | NS-1 |
//! | 20c | a first-page row's table-cell staged facts (their 2+-word subject named by the row, 2+ question words), after the first page | a record or fact on page 1 | `facts.search` (kind staged, the page's documents) | listed, never cut | CELL-1 |
//! | 21 | document metadata, section labels, the titles and dates no row gave | rows on the page | `recall.sections`, `recall.doc_titles`, `recall.doc_dates` | no (`run.api.call`) | MS-1, ET-1, HD-1 |
//! | 22 | render the page, the cursor | | | | RC-19 |
//! | 23 | the person / topic block | page 1, `policies.recall.relational_block` | `recall.relational` | no (`run.api.call`) | G1P-1, GI-1..5 |
//! | 24 | `debug` | `debug: true` | | | |
//!
//! **The push order of steps 3-15 is a tie-break.** `merge` keeps the copy of a row from the first list it appears in and gives the
//! row its place in `order`, and the score sort is stable ([`tks_core::SortDyn`]), so equal scores keep that order. Reordering the
//! steps, or moving a list from one step to another, is a behaviour change even when no score changes: run the gate's golden.
//! The scoring weights are applied at one site (the `score` closure after the crowding cut).

use tks_core::SortDyn;
use tks_textnorm::clip_ellipsis as clip;
pub mod about;
pub mod acronym;
mod cell;
mod conversation;
mod dated;
mod frame;
pub mod intake;
pub mod join;
mod later;
mod lean;
mod names;
mod namesake;
pub mod newer;
pub mod ours;
mod page;
mod person;
pub mod relational;
pub mod siblings;
mod source;
pub mod status;
mod token_cache;
pub mod xlink;

pub use lean::{SEARCH_TEXT_CAP, lean_search, render_search};
pub use namesake::{NAMESAKES_OP, namesakes};
pub use newer::{NEWER_OP, named_object, newer};
pub use page::{PAGE_BYTES, index, render};
pub use source::{
    Backed, CONVERSATION_OP, DOC_DATES_OP, DOC_TITLES_OP, HOLDERS_OP, READ_SOURCES, ReadSource, SECTIONS_OP,
    SENDERS_OP, SUBJECTS_OP, TERMS_OP, WORDS_OP, conversation, doc_dates, doc_titles, holders,
    is_read_source, live_words, sections, senders, subjects, terms,
};

use chrono::{Datelike, NaiveDate};
use regex::Regex;
use serde_json::{Map, Value, json};
use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;
use std::sync::OnceLock;
use std::time::Instant;
use tks_core::ErrorCode;
use tks_sdk::{Api, TksError};

/// The pseudo-operation the MCP server and the CLI name a recall by (not an operation of the dispatcher).
pub const OPERATION: &str = "facts.recall";
/// Evidence rows by default, at least (a smaller `limit` is raised to it: answering agents asked for 6-10 rows and missed what ranked
/// 9-30) and at most (RC-13). The page is also cut at [`page::PAGE_BYTES`], so no row count makes it long.
pub const DEFAULT_LIMIT: usize = 30;
pub const MIN_LIMIT: usize = DEFAULT_LIMIT;
pub const MAX_LIMIT: usize = 40;
/// The longest text a search request takes (the request schema's `maxLength` of `text`).
const TEXT_MAX: usize = 200;

struct Cues {
    stop: HashSet<String>,
    /// SC-FRAG: the auxiliary and modal verbs (`is`, `has`, `will`, `can`): a claim led by one has no subject of its own
    aux: HashSet<String>,
    owner: HashSet<String>,
    /// XT-2: verbs that ask for an owner only in a `who` question (`who's handling X`; not `decide on handling X`)
    owner_who: HashSet<String>,
    date: HashSet<String>,
    status: HashSet<String>,
    decide: HashSet<String>,
    /// WD-3: the words that ask why as `why` does (`the reason`); wd-fix WF-2 took the cause words out (`what caused` opened off-topic
    /// decision history)
    decide_why: HashSet<String>,
    me: HashSet<String>,
    /// OW-1: the reader's group possessives (`our`), group nouns (`team`) and the ownership verb (`own`)
    ours: Vec<Vec<String>>,
    /// PX-1: the move verbs (`get`, `flow`, `feed`) of `... into ...` and the take words (`consume`, `ingest`) of an intake question
    intake: Vec<Vec<String>>,
    ask: HashSet<String>,
    now: HashSet<String>,
    history: HashSet<String>,
    weekdays: Vec<String>,
    bound: HashSet<String>,
    relative: HashSet<String>,
    /// CN-2: words that ask about nothing in particular (`what's going on with ...`, `any news on ...`)
    general: HashSet<String>,
    /// SN-1: the words that open a relative clause after a noun phrase, the determiners that start one, the subordinators
    clause: [HashSet<String>; 3],
    /// SN-2: the prepositions before a gerund (`keep workers from running X`)
    prep: HashSet<String>,
    /// SN2-OVERCUT: the cue nouns that name a slot themselves (`the owner team`, `the target launch` still ask for it)
    head: HashSet<String>,
    /// SN2-OVERCUT: the words before a preposition that make the gerund after it a duty (`in charge of running X`)
    duty: HashSet<String>,
    /// PR-2: words that ask what a person asked, sent, said, owes or has outstanding (`what has <name> been asking me`, `what is
    /// <name> on the hook for`, `what's changed for <name>`): with a person named, the question is about them and nothing else
    person: HashSet<String>,
    /// WD-2: more words that ask about a person's work and nothing else (`activity`, `open items`, `at the moment`, `responsible for`)
    person_more: HashSet<String>,
    /// (the word a document's source type or kind holds, the question words that ask for such a document)
    /// WP3-5: the words of a question that ask for a kind of document, per `tks_textnorm::kind::SourceKind`
    kinds: Vec<(tks_textnorm::kind::SourceKind, HashSet<String>)>,
    /// WD-1: the words of a request frame ([`frame::unframe`])
    frame: Frame,
}

/// WD-1: a request frame's words (`data/cues.json` `frame_*`): leads (`quick check:`), the modals of `can you`, the verbs that take
/// `me` (`remind me`, `walk me through`) and the bare ones (`explain`, `list`), their particles, the nouns of `a rundown of`, the
/// words after a frame (`whether`), and `I need to know`'s verbs.
struct Frame {
    lead: HashSet<String>,
    modal: HashSet<String>,
    me: HashSet<String>,
    bare: HashSet<String>,
    part: HashSet<String>,
    noun: HashSet<String>,
    tail: HashSet<String>,
    want: HashSet<String>,
    know: HashSet<String>,
}

impl Cues {
    /// The cue sets that open the answer block, in [`intent_in`]'s order (owner, owner with `who`, date, status, decide, now,
    /// history); [`is_cue`] reads the same list (SNT-1).
    fn slot_cues(&self) -> [&HashSet<String>; 7] {
        [
            &self.owner,
            &self.owner_who,
            &self.date,
            &self.status,
            &self.decide,
            &self.now,
            &self.history,
        ]
    }
}

/// `data/cues.json`, minified at build time (dist-room DS-2); read by [`cues`] and `newer`.
pub(crate) const CUES_JSON: &str = include_str!(concat!(env!("OUT_DIR"), "/cues.json"));

fn cues() -> &'static Cues {
    static C: OnceLock<Cues> = OnceLock::new();
    C.get_or_init(|| {
        let v: Value = tks_core::json::parse_str(CUES_JSON).unwrap_or(Value::Null);
        let set = |k: &str| -> HashSet<String> {
            v.get(k)
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        };
        Cues {
            stop: set("stop"),
            aux: set("aux"),
            owner: set("owner"),
            owner_who: set("owner_who"),
            date: set("date"),
            status: set("status"),
            decide: set("decide"),
            decide_why: set("decide_why"),
            me: set("self"),
            ours: ["ours", "ours_group", "ours_own"]
                .iter()
                .map(|k| {
                    v.get(*k)
                        .and_then(Value::as_array)
                        .into_iter()
                        .flatten()
                        .filter_map(Value::as_str)
                        .map(str::to_string)
                        .collect()
                })
                .collect(),
            intake: ["intake_move", "intake_take"]
                .iter()
                .map(|k| {
                    v.get(*k)
                        .and_then(Value::as_array)
                        .into_iter()
                        .flatten()
                        .filter_map(Value::as_str)
                        .map(str::to_string)
                        .collect()
                })
                .collect(),
            ask: set("ask"),
            now: set("now"),
            history: set("history"),
            weekdays: v
                .get("weekdays")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect(),
            bound: set("bound"),
            relative: set("relative"),
            general: set("general"),
            clause: [set("cl_open"), set("cl_det"), set("cl_sub")],
            prep: set("cl_prep"),
            head: set("cl_head"),
            duty: set("cl_duty"),
            person: set("person_scope"),
            person_more: set("person_more"),
            kinds: tks_textnorm::kind::SourceKind::ALL
                .into_iter()
                .map(|k| (k, set(&format!("kind_{}", k.name()))))
                .collect(),
            frame: Frame {
                lead: set("frame_lead"),
                modal: set("frame_modal"),
                me: set("frame_me"),
                bare: set("frame_bare"),
                part: set("frame_part"),
                noun: set("frame_noun"),
                tail: set("frame_tail"),
                want: set("frame_want"),
                know: set("frame_know"),
            },
        }
    })
}

fn token_rx() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| {
        Regex::new(r"[a-z0-9][a-z0-9_.\-/]*[a-z0-9]|[a-z0-9]").unwrap_or_else(|_| unreachable!())
    })
}

fn word_rx() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| Regex::new(r"[A-Za-z0-9][A-Za-z0-9_.\-/]*").unwrap_or_else(|_| unreachable!()))
}

/// Lower-cased word tokens (an id such as `rv-123` or `a/b` stays one token).
fn toks(t: &str) -> Vec<String> {
    tok_spans(&t.to_lowercase()).map(|(w, _, _)| w).collect()
}

/// The tokens of an already lower-cased text with their byte spans: the one tokenizer of [`toks`] and [`main_clause`] (SNT-1).
fn tok_spans(low: &str) -> impl Iterator<Item = (String, usize, usize)> + '_ {
    token_rx().find_iter(low).filter_map(|m| {
        let w = m.as_str().trim_matches(|c| c == '.' || c == '-' || c == '/');
        (!w.is_empty()).then(|| (w.to_string(), m.start(), m.end()))
    })
}

/// A light suffix stem, so `owners` / `owned` and `sessions` / `session` meet.
fn stem(w: &str) -> String {
    for suf in [
        "ations", "ation", "ings", "ing", "edly", "ed", "ies", "es", "s", "ly",
    ] {
        if w.len() > suf.len() + 3 && w.ends_with(suf) {
            return w[..w.len() - suf.len()].to_string();
        }
    }
    w.to_string()
}

/// The content words of a question, first occurrence first: (word, stem).
fn terms_of(q: &str) -> Vec<(String, String)> {
    let c = cues();
    let mut out: Vec<(String, String)> = Vec::new();
    for w in toks(q) {
        if w.chars().count() < 2 || c.stop.contains(&w) {
            continue;
        }
        let s = stem(&w);
        if !out.iter().any(|(_, x)| *x == s) {
            out.push((w, s));
        }
    }
    out
}

/// Candidate entity surfaces: runs of capitalised words (not the question's first word) and id-like words (digits, `-`, `_`, all caps).
/// WD-4: a slash-joined name (`ALPHA/BETA`) gives each part as a span of its own (a date or a ratio, `10/27`, is no name). These are
/// the spans that look for people ([`person`]); the answer block's subjects read [`subject_spans`].
fn spans(q: &str) -> Vec<String> {
    span_list(q, true)
}

/// wd-fix WF-1: the spans that may name the subject of an answer block (the slot row of [`slot_subjects`], the owner / slip / decision
/// histories of the named entities): only whole spans, as before WD-4. A part of a slash-joined name (`BETA` of `ALPHA/BETA`) names one
/// of two things the question asks about together; as the block's subject it answers for that one thing alone (wd-read: a part's
/// unqualified target date led the block of a question about both parts' build).
fn subject_spans(q: &str) -> Vec<String> {
    span_list(q, false)
}

/// wd-fix WF-1: the parts of the question's slash-joined names that are not whole spans too ([`spans`] minus [`subject_spans`]): they
/// may resolve a person, never a block subject.
fn slash_part_spans(q: &str) -> Vec<String> {
    let whole = subject_spans(q);
    spans(q).into_iter().filter(|s| !whole.contains(s)).collect()
}

fn span_list(q: &str, split_slash: bool) -> Vec<String> {
    let c = cues();
    let mut out: Vec<String> = Vec::new();
    let mut cur: Vec<&str> = Vec::new();
    for (i, m) in word_rx().find_iter(q).enumerate() {
        let w = m.as_str().trim_end_matches(['.', '-', '/']);
        if w.is_empty() {
            continue;
        }
        // WD-4: `ALPHA/BETA` names two things: each part is a span of its own (a date or a ratio, `10/27`, is no name)
        if split_slash && w.contains('/') && !w.split('/').any(|p| p.chars().all(|ch| ch.is_ascii_digit())) {
            if !cur.is_empty() {
                out.push(cur.join(" "));
                cur.clear();
            }
            out.extend(w.split('/').filter(|p| p.chars().count() > 1).map(str::to_string));
            continue;
        }
        let idlike = w.chars().any(|ch| ch.is_ascii_digit())
            || w.contains('-')
            || w.contains('_')
            || (w.chars().count() > 1 && w.chars().all(|ch| !ch.is_lowercase()));
        let cap =
            i > 0 && w.chars().next().is_some_and(char::is_uppercase) && !c.stop.contains(&w.to_lowercase());
        if idlike || cap {
            cur.push(w);
        } else if !cur.is_empty() {
            out.push(cur.join(" "));
            cur.clear();
        }
    }
    if !cur.is_empty() {
        out.push(cur.join(" "));
    }
    let mut seen = Vec::new();
    for s in out {
        // a date (`February 2025`, `Dec 12`, `Monday`) names no entity; its lookup only costs a miss (RC-11)
        if is_date_span(&s) {
            continue;
        }
        if !seen.contains(&s) {
            seen.push(s);
        }
    }
    seen.truncate(4);
    seen
}

/// Whether a span is a date and nothing else: every word is a month or weekday name (or its abbreviation), a number, or an ordinal.
fn is_date_span(sp: &str) -> bool {
    let c = cues();
    let w = toks(sp);
    let named = |x: &str| {
        tks_dates::is_month_prefix(x) || (x.len() >= 3 && c.weekdays.iter().any(|d| d.starts_with(x)))
    };
    let num = |x: &str| {
        let d = x.trim_end_matches(|ch: char| ch.is_ascii_alphabetic());
        !d.is_empty() && d.chars().all(|ch| ch.is_ascii_digit() || ch == '/' || ch == '-')
    };
    !w.is_empty() && w.iter().any(|x| named(x)) && w.iter().all(|x| named(x) || num(x))
}

fn clip_chars(t: &str, n: usize) -> String {
    t.chars().take(n).collect()
}

fn s<'a>(r: &'a Value, k: &str) -> &'a str {
    r.get(k).and_then(Value::as_str).unwrap_or("")
}

fn row_key(r: &Value) -> String {
    format!("{}:{}", s(r, "kind"), s(r, "id"))
}

/// The stems of a row's words (the fakes of the tests rank by them).
#[cfg(test)]
fn row_stems(r: &Value) -> HashSet<String> {
    row_stems_for(r, &[])
}

/// [`row_stems`] with the closed compound forms (TF-1) among `want` ([`closed_forms`]).
fn row_stems_for(r: &Value, want: &[String]) -> HashSet<String> {
    let mut out = HashSet::new();
    for k in ["text", "subject", "object", "owner_surface", "doc_title"] {
        out.extend(text_stems(s(r, k), want));
    }
    out
}

/// TF-1: the closed forms a text may hold for the question's terms: each term's own stem (a question word written closed) and the
/// closed form of a folded compound (`closed|part+part`, [`fold_terms`]).
fn closed_forms(terms: &[(String, String)]) -> Vec<String> {
    terms
        .iter()
        .map(|(_, st)| st.split_once('|').map_or(st.as_str(), |(c, _)| c).to_string())
        .filter(|st| st.chars().count() >= 4 && st.chars().all(char::is_alphabetic))
        .collect()
}

/// The stems of a text's words, plus (TF-1) the closed form of each of its compound candidates (`hard-coded`, `hard coded`:
/// `hardcod`) that is one of `want`, so a question that writes a compound closed holds a text that writes it open or hyphenated.
/// The compound test ([`tks_search::compound::compounds`]) runs only when two neighbouring words or a hyphenated word joined make
/// one of `want`.
fn text_stems(t: &str, want: &[String]) -> HashSet<String> {
    let words = toks(t);
    let mut out: HashSet<String> = words.iter().map(|w| stem(w)).collect();
    if want.is_empty() {
        return out;
    }
    let joined = |a: &str, b: &str| -> bool {
        let w = format!("{a}{b}");
        want.iter().any(|x| *x == stem(&w))
    };
    let maybe = words.iter().enumerate().any(|(i, a)| match a.split_once('-') {
        Some((x, y)) if !y.contains('-') => joined(x, y),
        _ => words.get(i + 1).is_some_and(|b| {
            want.iter()
                .any(|x| x.len() > a.len() && x.starts_with(a.as_str()))
                && joined(a, b)
        }),
    });
    if maybe {
        out.extend(
            tks_search::compound::compounds(t)
                .into_iter()
                .map(|c| stem(&c.word))
                .filter(|c| want.contains(c)),
        );
    }
    out
}

/// TF-1, the question side: a compound the question writes open or hyphenated (`roll back`, `hard-coded`) is one term when the
/// corpus has its closed form as a word ([`WORDS_OP`], one call for every candidate, at most [`FOLD_CHECKS`]). The term keeps the
/// question's text as its word (the searches send it as written; the read side folds it too), and its stem is `closed|part+part`: a
/// text holds it when it holds the closed form or every part ([`holds`]), so `rolled back` and `rollback` both hold `roll back`. An
/// open pair needs its first word among the terms; its second may be a word the terms drop (`up`, `off`), and then is no part.
fn fold_terms(run: &mut Run<'_>, question: &str, terms: Vec<(String, String)>) -> Vec<(String, String)> {
    let low = question.to_lowercase();
    // (closed word, the question's text, the stems of the terms it stands for)
    let mut cands: Vec<(String, String, Vec<String>)> = Vec::new();
    for c in tks_search::compound::compounds(&low) {
        if cands.len() >= FOLD_CHECKS {
            break;
        }
        let span = &low[c.start..c.end];
        let words: Vec<String> = span
            .split(|ch: char| !ch.is_alphanumeric())
            .filter(|w| !w.is_empty())
            .map(stem)
            .collect();
        let (first, parts) = if c.hyphenated {
            (stem(span), vec![stem(span)])
        } else {
            let parts: Vec<String> = words
                .iter()
                .filter(|p| terms.iter().any(|(_, x)| x == *p))
                .cloned()
                .collect();
            (words.first().cloned().unwrap_or_default(), parts)
        };
        if !terms.iter().any(|(_, x)| *x == first) {
            continue;
        }
        cands.push((c.word, span.to_string(), parts));
    }
    if cands.is_empty() {
        return terms;
    }
    let words: Vec<&str> = cands.iter().map(|(w, _, _)| w.as_str()).collect();
    let r = run.call(WORDS_OP, json!({"words": words}));
    let live: HashSet<String> = r
        .get("live")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_string)
        .collect();
    let mut terms = terms;
    for (word, span, parts) in cands {
        if !live.contains(&word) {
            continue;
        }
        let Some(first) = terms.iter().position(|(_, x)| parts.contains(x)) else {
            continue;
        };
        let folded = (span, format!("{}|{}", stem(&word), parts.join("+")));
        let mut out: Vec<(String, String)> = Vec::with_capacity(terms.len());
        for (i, t) in terms.into_iter().enumerate() {
            if i == first {
                if !out.iter().any(|(_, x)| *x == folded.1) {
                    out.push(folded.clone());
                }
            } else if !parts.contains(&t.1) {
                out.push(t);
            }
        }
        terms = out;
    }
    terms
}

/// XT-1: whether stems `st` (a row's or a text's words, [`stem`]med) hold a question word's stem: the stem itself, or for a hyphenated
/// question word, a run of whole parts of a hyphenated word of `st` (`resource-change` is held by `beta-qa-east-1-svc-resource-change`,
/// `canary-pool` by `qpx-canary-pool-7`): a name written as one hyphenated token is matched by the words it is made of. Not the parts
/// alone, nor a word's parts written apart (measured: splitting every hyphenated word of the rows reshuffled pages on every set).
fn holds(st: &HashSet<String>, term: &str) -> bool {
    if st.contains(term) {
        return true;
    }
    // TF-1: a folded compound (`closed|part+part`, [`fold_terms`]) is held by its closed form or by every part
    if let Some((closed, parts)) = term.split_once('|') {
        return st.contains(closed) || (!parts.is_empty() && parts.split('+').all(|p| holds(st, p)));
    }
    if !term.contains('-') {
        return false;
    }
    let t = format!("-{term}-");
    st.iter()
        .any(|w| w.len() > term.len() && w.contains('-') && format!("-{w}-").contains(&t))
}

fn content_words(t: &str) -> HashSet<String> {
    let c = cues();
    toks(t)
        .into_iter()
        .filter(|w| w.chars().count() > 2 && !c.stop.contains(w))
        .collect()
}

/// What the question asks for, from its own words.
#[derive(Debug, Default, Clone, Copy)]
#[allow(clippy::struct_excessive_bools)] // one flag per kind of question
struct Intent {
    owner: bool,
    date: bool,
    status: bool,
    decide: bool,
    asks: bool,
    /// the question asks for the current value, or every value, of a slot (RC-9)
    slot: bool,
}

/// Whether a question's words name a time: a month or weekday name, a year, a numeric date, or a relative day.
fn names_a_time(words: &HashSet<String>) -> bool {
    let c = cues();
    words.iter().any(|w| {
        tks_dates::is_month_prefix(w)
            || c.weekdays.contains(w)
            || c.relative.contains(w)
            || (w.len() == 4 && w.starts_with(['1', '2']) && w.chars().all(|ch| ch.is_ascii_digit()))
            || (w.contains('/') && w.chars().all(|ch| ch.is_ascii_digit() || ch == '/'))
    })
}

fn intent_of(q: &str) -> Intent {
    intent_in(&toks(q).into_iter().collect())
}

/// [`intent_of`] of a question's words (SN-1: also of the words outside its dependent clauses, [`main_clause`]).
#[inline(never)] // called twice per recall: one copy (dist budget, R-2b)
fn intent_in(words: &HashSet<String>) -> Intent {
    let c = cues();
    let any = |set: &HashSet<String>| words.iter().any(|w| set.contains(w));
    let [owner_s, owner_who, date_s, status_s, decide_s, now_s, history_s] = c.slot_cues();
    // WD-3: `in charge of` asks for an owner, `expected` for a date
    let owner = any(owner_s)
        || (words.contains("who") && any(owner_who))
        || (words.contains("charge") && words.contains("in"));
    let date = any(date_s) || words.contains("expected");
    Intent {
        owner,
        date,
        status: any(status_s),
        decide: any(decide_s) || any(&c.decide_why),
        asks: any(&c.me) && any(&c.ask),
        // the current or every value; or an owner or date question about no particular time (no month, weekday or year in it)
        slot: any(now_s) || any(history_s) || ((owner || date) && !names_a_time(words)),
    }
}

/// SN-1 (critic3 C3-11): the question's words outside its dependent clauses, which say what the answer block is asked for. A relative clause
/// opens at a relative or subject pronoun (`that`, `who`, `they`) right after a noun phrase (a determiner, then 1-4 words that are not
/// stop words) that follows a word of the question's own (`share for the components they own`, `fixing the rules that blocked X`); it
/// runs to the next `,` `;` `?` or `and` / `or` / `but`. A subordinate clause opens at a subordinator (`when`, `if`) after a
/// word of the question's own and runs to the same end. Words that only qualify a thing the question names do not make it an
/// owner, date, status or decision question. A copular question keeps its complement's clause (`who is the person who owns X`: only stop
/// words before the noun phrase), and a clause after a verb (`did Juno say she still owes`) is the question's own.
fn main_clause(q: &str) -> HashSet<String> {
    let c = cues();
    let [open, det, sub] = &c.clause;
    let mut out = HashSet::new();
    let all = toks(q);
    let who = all.iter().any(|w| matches!(w.as_str(), "who" | "whom" | "whose"));
    // SN-2: a `how does X work` question asks how, not where a thing stands: its time adverbs (`now`, `still`) only qualify the verb
    let how_do = all.len() > 1 && all[0] == "how" && matches!(all[1].as_str(), "do" | "does" | "did");
    for seg in q.split([',', ';', '?']) {
        let low = seg.to_lowercase();
        // each word with the text between it and the word before (an apostrophe there marks a possessive: `customers' own`)
        let mut t: Vec<String> = Vec::new();
        let mut poss: Vec<bool> = Vec::new();
        let (mut end, mut prev_s) = (0usize, false);
        for (w, start, stop) in tok_spans(&low) {
            let ap = low[end..start].contains(['\'', '\u{2019}']);
            end = stop;
            // after a word of the question's own (`who's`, `it's` are contractions): `Ivo Brandt's latest` (its `s`), `customers' own`
            let after_own = ap && t.last().is_some_and(|p| !c.stop.contains(p));
            poss.push(prev_s || (after_own && w != "s"));
            prev_s = after_own && w == "s";
            t.push(w);
        }
        // `own`: a word of the question's own (not a stop word) so far; `np`: the last stop word is a determiner after one; `gap`: the
        // words since the last stop word
        let (mut cut, mut own, mut np, mut gap) = (false, false, false, 0usize);
        for (i, w) in t.iter().enumerate() {
            cut &= !matches!(w.as_str(), "and" | "or" | "but");
            cut |= open.contains(w) && np && gap < 5;
            // a subordinate clause (`queues get prioritized when a host picks up work`); `can you tell me when` has only stop words before it
            cut |= own && sub.contains(w);
            if !(cut || only_qualifies(c, &t, &poss, i, who, how_do)) {
                out.insert(w.clone());
            }
            if c.stop.contains(w) {
                np = own && det.contains(w);
                gap = 0;
            } else {
                own = true;
                gap += 1;
            }
        }
    }
    out
}

fn is_cue(w: &str) -> bool {
    cues().slot_cues().iter().any(|s| s.contains(w))
}

/// SN-2: a cue word that only qualifies a thing the question names (the principle is [`main_clause`]'s): a pre-modifier after a
/// determiner or a possessive (`Ivo Brandt's latest reminder`, `customers' own budgets`), a gerund after a preposition outside a
/// `who` question (`keep workers from running X`), a time adverb of a `how does X work` question.
/// SN2-OVERCUT (debt-pass11): not a cue noun that names the slot itself (`the owner team`, `the target launch`, `the deadline
/// extension`: `cl_head`), nor a cue before another cue in its noun phrase (`the latest Halvard status`, `the current owner`; the
/// phrase runs to the next stop word), nor a gerund after a duty phrase (`in charge of running X`, `responsible for running X`: the
/// word before the preposition is a cue or in `cl_duty`).
fn only_qualifies(c: &Cues, t: &[String], poss: &[bool], i: usize, who: bool, how_do: bool) -> bool {
    let w = t[i].as_str();
    if !is_cue(w) {
        return false;
    }
    let prev = if i > 0 { t[i - 1].as_str() } else { "" };
    let next = t.get(i + 1).map_or("", String::as_str);
    let modifier = (c.clause[1].contains(prev) || poss[i])
        && !next.is_empty()
        && !c.stop.contains(next)
        && !c.head.contains(w)
        && !t[i + 1..]
            .iter()
            .take_while(|x| !c.stop.contains(*x))
            .any(|x| is_cue(x));
    let duty = i > 1 && (is_cue(&t[i - 2]) || c.duty.contains(&t[i - 2]));
    let gerund = !who && w.ends_with("ing") && c.prep.contains(prev) && !duty;
    let adverb = how_do && (c.now.contains(w) || w == "still");
    modifier || gerund || adverb
}

struct Run<'a> {
    api: &'a dyn Api,
    base: Map<String, Value>,
    calls: Vec<Value>,
}

impl Run<'_> {
    #[allow(clippy::needless_pass_by_value)] // every caller builds the request for this call
    fn call(&mut self, op: &str, req: Value) -> Value {
        let t = Instant::now();
        let r = self.api.call(op, &req);
        let ms = t.elapsed().as_secs_f64() * 1000.0;
        let mut note = json!({"op": op, "ms": (ms * 10.0).round() / 10.0});
        for k in ["text", "view", "doc", "match"] {
            if let Some(v) = req.get(k) {
                note[k] = v.clone();
            }
        }
        match r {
            Ok(v) => {
                if let Some(t) = v.get("total") {
                    note["total"] = t.clone();
                }
                self.calls.push(note);
                v
            }
            Err(e) => {
                note["error"] = json!(e.code);
                self.calls.push(note);
                Value::Null
            }
        }
    }

    /// D35: a document with its text as it stood on `as_of`: the newest revision stated (anchor date) on or before that day, `Null`
    /// when every revision is later; without `as_of` (or a backend that lists no revisions) the current text.
    fn doc_text(&mut self, doc: &str, as_of: Option<&str>) -> Value {
        let current = json!({"doc_id": doc, "include_text": true});
        let Some(day) = as_of else {
            return self.call("documents.get", current);
        };
        let revs = self.call("documents.revisions", json!({"doc_id": doc}));
        let Some(list) = revs
            .get("revisions")
            .and_then(Value::as_array)
            .filter(|l| !l.is_empty())
        else {
            return self.call("documents.get", current);
        };
        let known = |r: &&Value| {
            let a = s(r, "anchor_date");
            let a = if a.is_empty() { s(r, "ingested_at") } else { a };
            !a.is_empty() && a.get(..10).unwrap_or(a) <= day
        };
        let Some(rev) = list
            .iter()
            .filter(known)
            .filter_map(|r| r.get("revision").and_then(Value::as_i64))
            .max()
        else {
            return Value::Null;
        };
        let cur = revs.get("current_revision").and_then(Value::as_i64);
        if cur == Some(rev) {
            return self.call("documents.get", current);
        }
        self.call(
            "documents.get",
            json!({"doc_id": doc, "include_text": true, "revision": rev}),
        )
    }

    fn search(&mut self, text: &str, limit: usize, matching: &str, extra: &[(&str, Value)]) -> Vec<Value> {
        let mut req = self.base.clone();
        req.insert("text".into(), json!(clip_chars(text, TEXT_MAX)));
        req.insert("limit".into(), json!(limit));
        req.insert("match".into(), json!(matching));
        for (k, v) in extra {
            req.insert((*k).to_string(), v.clone());
        }
        let r = self.call("facts.search", Value::Object(req));
        r.get("rows")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default()
    }

    fn total(&mut self, text: &str) -> u64 {
        let mut req = self.base.clone();
        req.insert("text".into(), json!(clip_chars(text, TEXT_MAX)));
        req.insert("limit".into(), json!(1));
        req.insert("match".into(), json!("all"));
        self.call("facts.search", Value::Object(req))
            .get("total")
            .and_then(Value::as_u64)
            .unwrap_or(0)
    }
}

struct Cand {
    row: Value,
    rrf: f64,
    score: f64,
}

/// The tuned constants (measured on the audit dev set and three holdouts, DECISIONS RC-3).
const K0: f64 = 60.0;
const W_COVER: f64 = 3.0;
const W_RRF: f64 = 20.0;
const W_HISTORY: f64 = 1.5;
const W_ASK: f64 = 0.6;
const W_FIELD: f64 = 0.3;
const W_RECENT: f64 = 0.4;
const W_DOCUMENT: f64 = 0.5;
const DUPLICATE: f64 = 0.85;
/// A passage of document text ranks below a row that says the same (rows carry status, owner and dates).
const W_PASSAGE: f64 = 0.2;
/// Passages are read only when no row carries this share of the question's rare vocabulary (the rows do not answer).
const PASSAGE_WHEN: f64 = 0.7;
const PASSAGE_DOCS: usize = 3;
const PASSAGE_MIN_COVER: f64 = 0.3;
/// TF-1: at most this many compound candidates of a question are looked up.
const FOLD_CHECKS: usize = 12;
const PASSAGES_PER_DOC: usize = 3;
const EXPAND_DOCS: usize = 2;
const EXPAND_LIMIT: usize = 15;
/// PL-2: the rows of each project document about a named Service (`about`).
const ABOUT_ROWS: usize = 1;
/// The row limits of the ranked searches: the question as asked, its three rarest words together, each pair of rare words.
const QUESTION_LIMIT: usize = 50;
const RARE_LIMIT: usize = 30;
const PAIR_LIMIT: usize = 15;
/// After this many reads the optional steps (word pairs, entity histories, asks, the second look) are skipped (RC-3); the answer
/// then says `"cut": true`. R5-5: a count of reads, not milliseconds, so the same question on the same data gives the same page however
/// loaded the host is (the 260 ms budget it replaces cut at a point that moved with the load).
const CALL_BUDGET: usize = 40;

fn history_rows(view: &str, h: &Value) -> Vec<Value> {
    let list = h
        .get("changes")
        .or_else(|| h.get("decisions"))
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    list.iter()
        .map(|c| {
            let mut change = Map::new();
            for k in ["old_name", "new_name", "old", "new", "changed_on", "delta_days", "state"] {
                if let Some(v) = c.get(k).filter(|v| !v.is_null()) {
                    change.insert(k.into(), v.clone());
                }
            }
            let id = [s(c, "fact_id"), s(c, "rec_id"), s(c, "doc_id")]
                .into_iter()
                .find(|x| !x.is_empty())
                .unwrap_or_default();
            let date = [s(c, "changed_on"), s(c, "stated_on")]
                .into_iter()
                .find(|x| !x.is_empty())
                .unwrap_or_default();
            json!({
                "kind": "history", "id": id, "view": view, "doc_id": s(c, "doc_id"), "doc_date": date, "doc_title": s(c, "doc_title"),
                "text": if s(c, "text").is_empty() { s(c, "quote") } else { s(c, "text") },
                "quote": s(c, "quote"), "subject": c.get("subject_name").or_else(|| c.get("subject")).cloned().unwrap_or(Value::Null),
                "status": c.get("status").cloned().unwrap_or(Value::Null), "change": change,
            })
        })
        .collect()
}

/// The slot predicates a current-value or history question asks for (RC-9): a date question the target date, an owner question the
/// owner; a status question only when it asks for neither.
fn slot_predicates(i: Intent) -> Vec<&'static str> {
    let mut p = Vec::new();
    if i.date {
        p.push("target_date");
    }
    if i.owner {
        p.push("owns");
    }
    if p.is_empty() && i.status {
        p.push("status");
    }
    p
}

/// Whether every word of `span` occurs, in order and adjacent, among the words of `name` (`Orbit` names `Orbit rollout`, not `Orbiter`).
fn names_part(span: &[String], name: &str) -> bool {
    let w = toks(name);
    !span.is_empty() && w.windows(span.len()).any(|x| x == span)
}

/// The subjects a span can name for a slot, best first (RC-9): registered entities the question resolved, then the subjects of open staged
/// facts and the entities whose name or alias holds the span as whole words, those whose own words the question uses most first, then the
/// fewest other words, then the most rows.
fn slot_subjects(
    run: &mut Run<'_>,
    question: &str,
    entities: &[Value],
    pred: &str,
) -> Vec<(String, &'static str)> {
    let mut out: Vec<(String, &'static str)> = entities
        .iter()
        .map(|e| (s(e, "entity_id").to_string(), "entity"))
        .collect();
    let qw: HashSet<String> = toks(question).into_iter().collect();
    let c = cues();
    let stop = &c.stop;
    for sp in subject_spans(question).iter().take(2) {
        let words = toks(sp);
        // a span of question words only (`ECD`, `ETA`, `Owner`) names the slot, not its subject
        let cue = |w: &String| {
            [&c.date, &c.owner, &c.status, &c.now, &c.history, &c.stop]
                .iter()
                .any(|set| set.contains(w))
        };
        if words.iter().all(cue) {
            continue;
        }
        let r = run.call(
            SUBJECTS_OP,
            json!({"text": clip_chars(sp, TEXT_MAX), "predicate": pred}),
        );
        let mut found: Vec<(usize, usize, i64, String, &'static str)> = Vec::new();
        for x in r.get("rows").and_then(Value::as_array).into_iter().flatten() {
            let subj = s(x, "subject");
            let how = if s(x, "kind") == "entity" {
                "entity"
            } else {
                "staged"
            };
            // an entity row names its entity by id; its name was matched by the store
            if subj.is_empty() || (how == "staged" && !names_part(&words, subj)) {
                continue;
            }
            let own: Vec<String> = toks(subj).into_iter().filter(|w| !stop.contains(w)).collect();
            let used = own.iter().filter(|w| qw.contains(*w)).count();
            found.push((
                used,
                own.len() - used,
                x.get("n").and_then(Value::as_i64).unwrap_or(0),
                subj.to_string(),
                how,
            ));
        }
        found.sort_by_dyn(|a, b| {
            b.0.cmp(&a.0)
                .then(a.1.cmp(&b.1))
                .then(b.2.cmp(&a.2))
                .then(a.3.cmp(&b.3))
        });
        for (_, _, _, subj, how) in found {
            if !out.iter().any(|(x, _)| *x == subj) {
                out.push((subj, how));
            }
        }
    }
    out
}

/// A slot's answer as one evidence row (RC-9): the newest value of `facts.ask` with its stated-on date and source, and every value of the
/// The document id of a `facts.ask` value as every other row of the page names it: its `doc_id` when given, else its `source_doc`
/// without `.md` and without the `<doc date>-` prefix an ingested file name carries (`2030-02-03-s1.md` -> `s1`), so the slot's
/// values and the groups cite one document by one id (DECISIONS CT-7).
fn value_doc(v: &Value) -> String {
    if let Some(d) = v.get("doc_id").and_then(Value::as_str).filter(|d| !d.is_empty()) {
        return d.to_string();
    }
    let f = s(v, "source_doc").trim_end_matches(".md");
    let date = s(v, "doc_date");
    match f.strip_prefix(date).and_then(|r| r.strip_prefix('-')) {
        Some(id) if !date.is_empty() && !id.is_empty() => id.to_string(),
        _ => f.to_string(),
    }
}

/// slot newest first (`history`). None when the slot has no value.
///
/// qslot QS-2 / QS-3: `a` may carry `qualified` (`facts.ask` with `qualified: true`): the slots of the same subject and predicate that a
/// qualifier names (`milestone=...`). A qualified slot whose qualifier words all occur in the question leads the row (QS-2; the newest
/// stated among those that do), with the unqualified slot as its history. When none does and a qualified value is stated after the
/// unqualified slot's newest one, the row does not call that value the newest (QS-3): for a question about the subject alone it says the
/// subject's dates are per milestone and lists the newest [`PER_MILESTONE`] qualified values; for a question that names more than the
/// subject it is `Null`, no row (the question asks for the date of something no slot of the subject holds). A qualified slot alone, which
/// the question does not name, makes no row. `today`: a QS-2 value before it says the day is past.
fn slot_row(a: &Value, pred: &str, question: &str, today: Option<NaiveDate>) -> Option<Value> {
    let empty = Vec::new();
    let values = a.get("values").and_then(Value::as_array).unwrap_or(&empty);
    let mut quals: HashMap<&str, String> = HashMap::new();
    for u in a
        .get("unconfirmed")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let q: Vec<&str> = u
            .get("qualifiers")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .collect();
        if !q.is_empty() {
            quals.insert(s(u, "fact_id"), q.join(", "));
        }
    }
    let history: Vec<Value> = values
        .iter()
        .take(10)
        .map(|v| slot_entry(v, quals.get(s(v, "fact_id")).map(String::as_str)))
        .collect();
    let subject = a
        .pointer("/subject_resolution/name")
        .and_then(Value::as_str)
        .or_else(|| a.pointer("/subject_resolution/surface").and_then(Value::as_str))
        .unwrap_or("");
    let qualified = qualified_slots(a);
    if let Some(row) = named_milestone_row(&qualified, subject, pred, question, &history, values.len(), today)
    {
        return Some(row);
    }
    let top = values.first()?;
    let value = shown(top);
    // QS-3: a qualified value stated after the unqualified newest: the subject's dates are per milestone
    let newer: Vec<&(String, &Vec<Value>, &Value)> = qualified
        .iter()
        .filter(|(_, vs, _)| slot_stated(&vs[0]) > slot_stated(top))
        .take(PER_MILESTONE)
        .collect();
    if !newer.is_empty() {
        // QS-3: a question that names more than the subject asks for the date of something no slot of it holds: no row (Null)
        if names_more_than(question, subject) {
            return Some(Value::Null);
        }
        let listed: Vec<String> = newer
            .iter()
            .map(|(q, vs, _)| format!("{q}: {}, stated {}", shown(&vs[0]), slot_stated(&vs[0])))
            .collect();
        let mut hist: Vec<Value> = newer
            .iter()
            .map(|(q, vs, _)| slot_entry(&vs[0], Some(q)))
            .collect();
        hist.extend(history.iter().cloned());
        let text = format!(
            "{subject} {pred}: the dates are per milestone ({} qualified slot(s); the question names none); newest by milestone: {}; without a qualifier: {value}, stated {} ({}), {} value(s)",
            qualified.len(),
            listed.join("; "),
            slot_stated(top),
            s(top, "role"),
            values.len()
        );
        return Some(slot_json(s(a, "slot"), top, &text, subject, pred, hist));
    }
    let q = quals
        .get(s(top, "fact_id"))
        .map_or_else(String::new, |q| format!(" ({q})"));
    let mut text = format!(
        "{subject} {pred}: newest value {value}{q}, stated {} ({}); {} value(s) in the slot's history",
        slot_stated(top),
        s(top, "role"),
        values.len()
    );
    // a part or phase of the slot the question names (all the words of a qualifier value occur in it): its own newest value
    let qw: HashSet<String> = toks(question).into_iter().collect();
    if let Some((_, h)) = history.iter().enumerate().find(|(i, h)| {
        *i > 0 && {
            let v = s(h, "qualifiers");
            let words: Vec<String> = v
                .split(", ")
                .flat_map(|x| toks(x.split_once('=').map_or(x, |(_, b)| b)))
                .collect();
            !words.is_empty() && words.iter().all(|w| qw.contains(w))
        }
    }) {
        let _ = write!(
            text,
            "; newest for {} (named in the question): {}, stated {}",
            s(h, "qualifiers"),
            h["value"].as_str().unwrap_or(""),
            s(h, "stated_on")
        );
    }
    Some(slot_json(s(a, "slot"), top, &text, subject, pred, history))
}

/// QS-4: whether a date question asks when something happened: its `when` is followed by a past auxiliary (`When did X fail`, `When
/// was X deployed`, `When were X lifted`) and no other word asks for a planned date (`due`, `target`, `ETA`, `supposed`, `planned`,
/// `expected`, ...). A target-date slot holds a plan, not the day an event took place.
fn past_event(question: &str) -> bool {
    let c = cues();
    let w = toks(question);
    let past = w
        .windows(2)
        .any(|x| x[0] == "when" && matches!(x[1].as_str(), "did" | "was" | "were" | "had"));
    past && !w.iter().any(|x| {
        (x != "when" && c.date.contains(x))
            || matches!(x.as_str(), "supposed" | "expected" | "planned" | "plan" | "meant")
    })
}

/// QS-2: the qualified slots of a `facts.ask` answer that have a value, newest first (`qualified` is ordered so): (qualifiers, values, slot).
fn qualified_slots(a: &Value) -> Vec<(String, &Vec<Value>, &Value)> {
    a.get("qualified")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|x| {
            let vs = x
                .get("values")
                .and_then(Value::as_array)
                .filter(|v| !v.is_empty())?;
            let q: Vec<&str> = x
                .get("qualifiers")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .collect();
            (!q.is_empty()).then(|| (q.join(", "), vs, x))
        })
        .collect()
}

/// QS-2: the slot row of the newest qualified slot whose qualifier words all occur in the question (a qualifier of the subject's own
/// words only names no part of it), with the unqualified slot's values as the rest of its history.
fn named_milestone_row(
    qualified: &[(String, &Vec<Value>, &Value)],
    subject: &str,
    pred: &str,
    question: &str,
    history: &[Value],
    plain: usize,
    today: Option<NaiveDate>,
) -> Option<Value> {
    let qw = qualifier_words(question, false);
    let own = qualifier_words(subject, false);
    let (q, vs, x) = qualified.iter().find(|(q, _, _)| {
        let w = qualifier_words(q, true);
        !w.is_subset(&own) && w.is_subset(&qw)
    })?;
    let top = &vs[0];
    let mut hist: Vec<Value> = vs.iter().map(|v| slot_entry(v, Some(q))).collect();
    hist.extend(history.iter().cloned());
    let text = format!(
        "{subject} {pred} ({q}, named in the question): newest value {}, stated {} ({}); {} value(s) for it, {plain} without a qualifier",
        shown(top),
        slot_stated(top),
        s(top, "role"),
        vs.len(),
    );
    let mut text = text;
    // a planned day already past: the slot does not say whether it held
    if let (Some(t), Some(v)) = (today, top.get("value").and_then(Value::as_str))
        && NaiveDate::parse_from_str(v, "%Y-%m-%d").is_ok_and(|d| d < t)
    {
        let _ = write!(
            text,
            "; that day is past (as of {t}): later rows say whether it held"
        );
    }
    Some(slot_json(s(x, "slot"), top, &text, subject, pred, hist))
}

/// QS-3: whether a question names more than a subject and its slot: a content word that is neither the subject's own, nor a cue word
/// (date, owner, status, now, history), nor an auxiliary, nor a word for the subject itself being done ([`DONE_WORDS`]: `When will
/// Orbit ship?`). `When is the Orbit cutover due?` names `cutover`; `When is Orbit due?`, `What's the current target date for Orbit?`
/// and `When was Orbit supposed to go live?` name nothing more.
fn names_more_than(question: &str, subject: &str) -> bool {
    let c = cues();
    let own = qualifier_words(subject, false);
    let cue = [
        &c.stop,
        &c.aux,
        &c.date,
        &c.owner,
        &c.owner_who,
        &c.status,
        &c.now,
        &c.history,
    ];
    toks(question).iter().any(|w| {
        let st = stem(&w.replace('-', ""));
        w.chars().count() > 2
            && !own.contains(&st)
            && !DONE_WORDS.contains(&st.as_str())
            && !cue.iter().any(|set| set.contains(w))
    })
}

/// QS-3: the stems ([`stem`]) of words for a thing itself being done or due, which name no other thing of it.
const DONE_WORDS: &[&str] = &[
    "ship", "shipp", "launch", "live", "finish", "land", "release", "releas", "ready", "happen", "suppos",
    "plan", "plann", "expect", "deliver", "end", "ends", "complete", "complet", "wrap", "wrapp",
];

/// QS-3: the qualified values a per-milestone slot row lists
const PER_MILESTONE: usize = 3;

/// The day a slot value was stated: its stated-on date, else its `valid_from`.
fn slot_stated(v: &Value) -> String {
    v.pointer("/stated_on/date")
        .and_then(Value::as_str)
        .unwrap_or_else(|| s(v, "valid_from"))
        .to_string()
}

/// A slot value as the row shows it.
fn shown(v: &Value) -> String {
    v.get("value")
        .map(|x| x.as_str().map_or_else(|| x.to_string(), str::to_string))
        .unwrap_or_default()
}

/// One `history` entry of a slot row.
fn slot_entry(v: &Value, quals: Option<&str>) -> Value {
    let mut h = json!({"value": v.get("value").cloned().unwrap_or(Value::Null), "stated_on": slot_stated(v), "role": s(v, "role"),
                       "doc_id": value_doc(v), "date": s(v, "doc_date"),
                       "quote": clip(s(v, "quote"), QUOTE_MAX), "flags": v.get("flags").cloned().unwrap_or_else(|| json!([]))});
    if let Some(q) = quals {
        h["qualifiers"] = json!(q);
    }
    if let Some(r) = v.pointer("/stated_on/raw") {
        h["stated_raw"] = r.clone();
    }
    h
}

fn slot_json(id: &str, top: &Value, text: &str, subject: &str, pred: &str, history: Vec<Value>) -> Value {
    json!({
        "kind": "slot", "id": id, "doc_id": value_doc(top), "doc_date": s(top, "doc_date"),
        "doc_title": s(top, "doc_title"), "text": text, "quote": s(top, "quote"), "subject": subject, "predicate": pred, "object": shown(top),
        "status": s(top, "role"), "flags": top.get("flags").cloned().unwrap_or_else(|| json!([])), "history": Value::Array(history),
    })
}

/// QS-2: the words a qualifier match compares, stemmed and without hyphens (`link-up` is `dialup`): a slash-joined word counts as each
/// of its parts (`NRX/QVL` is `nrx` and `qvl`; in a question also as itself), and in a question two adjacent words also count as one
/// (`cut over` is `cutover`). Of a qualifier (`qual`: `key=value, ...`), the words of its values, without stop words.
fn qualifier_words(t: &str, qual: bool) -> HashSet<String> {
    let c = cues();
    let mut out = HashSet::new();
    let parts: Vec<&str> = if qual {
        t.split(", ")
            .map(|x| x.split_once('=').map_or(x, |(_, b)| b))
            .collect()
    } else {
        vec![t]
    };
    let words: Vec<String> = parts.into_iter().flat_map(toks).collect();
    let norm = |w: &str| stem(&w.replace('-', ""));
    for (i, w) in words.iter().enumerate() {
        if w.contains('/') {
            for p in w.split('/').filter(|p| !p.is_empty()) {
                out.insert(norm(p));
            }
            if qual {
                continue;
            }
        }
        if !qual && let Some(n) = words.get(i + 1) {
            out.insert(norm(&format!("{w}{n}")));
        }
        if !(qual && c.stop.contains(w)) {
            out.insert(norm(w));
        }
    }
    out
}

/// The day a question's own date stands for (RC-10): a calendar date (`December 17`, `12/10`, `Dec 12, 2025`; a year-less one in the
/// year that puts it nearest `today`, on or before it when both are as near), `today`, `yesterday`, or a weekday (`Monday's`,
/// `last Tuesday`: the latest such day before `today`, or on it without `last`). None when the question names no day, names two or
/// more (a range or a comparison), or the day follows a bound word (`since`, `as of`, `between`, ...): that is a time bound, not the date
/// of a document. Not `tks_dates::anchored`: it reads due phrases forward from the day they were written (a result before its anchor is
/// none), while a question looks back.
#[allow(clippy::many_single_char_names)] // date parts
fn question_day(question: &str, today: NaiveDate) -> Option<NaiveDate> {
    let c = cues();
    let q: String = question.split_whitespace().collect::<Vec<_>>().join(" ");
    let chars: Vec<char> = q.chars().collect();
    let mut days: Vec<NaiveDate> = Vec::new();
    let mut bounded = false;
    // a bound word, or `as of`, right before a date
    let is_bound = |w: &[String]| -> bool {
        match w {
            [.., a, b] if a == "as" && b == "of" => true,
            [.., b] => c.bound.contains(b),
            [] => false,
        }
    };
    let before = |end: usize| -> Vec<String> {
        let head: String = chars[..end].iter().collect();
        toks(&head)
    };
    // calendar dates, left to right
    let mut at = 0usize;
    while at < chars.len() {
        if chars[at] == ' ' {
            at += 1;
            continue;
        }
        let rest: String = chars[at..].iter().collect();
        let Ok(Some(p)) = tks_dates::parse_partial(&rest, None) else {
            break;
        };
        let (s0, s1) = (at + p.span.0, at + p.span.1.max(p.span.0 + 1));
        at = s1;
        let (Some(m), Some(d)) = (p.month, p.day) else {
            continue;
        };
        if p.period.is_some() || !p.alts.is_empty() {
            continue;
        }
        let day = if let Some(y) = p.year.filter(|y| *y > 0) {
            tks_dates::valid_date(y, m, d)
        } else {
            let y = i64::from(today.year());
            [y - 1, y, y + 1]
                .into_iter()
                .filter_map(|y| tks_dates::valid_date(y, m, d))
                .min_by_key(|x| ((*x - today).num_days().abs(), *x > today))
        };
        if let Some(x) = day {
            if is_bound(&before(s0)) {
                bounded = true;
            }
            days.push(x);
        }
    }
    // relative days
    let words = toks(&q);
    for (i, w) in words.iter().enumerate() {
        let prev = i.checked_sub(1).map(|j| words[j].as_str());
        let x = if w == "today" && c.relative.contains(w) {
            Some(today)
        } else if w == "yesterday" && c.relative.contains(w) {
            today.pred_opt()
        } else if let Some(k) = c.weekdays.iter().position(|d| d == w) {
            let back = (i64::from(today.weekday().num_days_from_monday()) - i64::try_from(k).unwrap_or(0))
                .rem_euclid(7);
            let back = if back == 0 && prev == Some("last") {
                7
            } else {
                back
            };
            today.checked_sub_signed(chrono::Duration::days(back))
        } else {
            None
        };
        if let Some(x) = x {
            if is_bound(&words[..i]) {
                bounded = true;
            }
            days.push(x);
        }
    }
    days.sort_dyn();
    days.dedup();
    (days.len() == 1 && !bounded).then(|| days[0])
}

/// The day recall reads relative dates from: `as_of`, else `TKS_FIXED_NOW`, else the clock, as the user's local day (DY-2).
fn today_of(as_of: Option<&str>) -> Option<NaiveDate> {
    if let Some(d) = as_of.and_then(|d| NaiveDate::parse_from_str(d, "%Y-%m-%d").ok()) {
        return Some(d);
    }
    let secs = tks_store::fixed_now().or_else(|| {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .ok()
            .and_then(|d| i64::try_from(d.as_secs()).ok())
    })?;
    NaiveDate::parse_from_str(&tks_dates::tz::local_day(secs), "%Y-%m-%d").ok()
}

/// Documents dated this many days either side of the question's day are candidates (a summary is often filed the next day).
const ANCHOR_WINDOW: i64 = 1;
/// A row of the anchored document ranks this much higher.
const W_ANCHOR: f64 = 1.0;
/// At most this many anchored documents.
const ANCHOR_MAX: usize = 2;

/// The document a dated question names (RC-10): of the documents dated within [`ANCHOR_WINDOW`] days of its day, the one whose title
/// shares the most of the question's words (a date word does not count), then whose kind the question names (`meeting`, `mail`,
/// `ticket`, `design`), then dated on the day itself; documents that tie all count (two syncs of one day with one title), at most
/// [`ANCHOR_MAX`]. Empty without a title word or a kind word in common.
fn anchor_doc(run: &mut Run<'_>, question: &str, day: NaiveDate) -> Vec<(String, String)> {
    let c = cues();
    let shift = |n: i64| {
        day.checked_add_signed(chrono::Duration::days(n))
            .map(|d| d.to_string())
    };
    let (Some(from), Some(to)) = (shift(-ANCHOR_WINDOW), shift(ANCHOR_WINDOW)) else {
        return Vec::new();
    };
    let r = run.call(
        "documents.list",
        json!({"date_from": from, "date_to": to, "limit": 200}),
    );
    let qw: HashSet<String> = terms_of(question)
        .into_iter()
        .map(|(_, st)| st)
        .filter(|w| {
            !w.chars().all(|ch| ch.is_ascii_digit())
                && !tks_dates::is_month_prefix(w)
                && !c.weekdays.contains(w)
                && !c.relative.contains(w)
        })
        .collect();
    let want: Vec<String> = qw
        .iter()
        .filter(|w| w.chars().count() >= 4 && w.chars().all(char::is_alphabetic))
        .cloned()
        .collect();
    let raw: HashSet<String> = toks(question).into_iter().collect();
    let asked: Vec<tks_textnorm::kind::SourceKind> = c
        .kinds
        .iter()
        .filter(|(_, ws)| ws.iter().any(|w| raw.contains(w)))
        .map(|(k, _)| *k)
        .collect();
    let mut best: Option<(usize, bool, bool)> = None;
    let mut out: Vec<(String, String)> = Vec::new();
    for d in r.get("items").and_then(Value::as_array).into_iter().flatten() {
        let title = s(d, "title");
        let tw: HashSet<String> = text_stems(title, &want);
        let shared = qw.iter().filter(|w| holds(&tw, w)).count();
        // WP3-5: the document's kind by the one source-kind test (a `Source: slack` document is a chat)
        let dk = tks_textnorm::kind::doc_kind(
            Some(s(d, "source_type")).filter(|x| !x.is_empty()),
            Some(s(d, "kind")),
        );
        let kind = dk.is_some_and(|k| asked.contains(&k));
        if shared == 0 && !kind {
            continue;
        }
        let key = (shared, kind, s(d, "date") == day.to_string());
        if best.is_none_or(|b| key > b) {
            best = Some(key);
            out.clear();
        }
        if best == Some(key) && out.len() < ANCHOR_MAX {
            out.push((s(d, "doc_id").to_string(), s(d, "date").to_string()));
        }
    }
    out
}

/// The rows of one document from `commitments.query`, as search rows (kind `commitment`, the record kind in `record_kind`).
fn doc_rows(run: &mut Run<'_>, doc: &str) -> Vec<Value> {
    commitment_rows(&run.call("commitments.query", json!({"doc": doc, "limit": 40})))
}

/// The rows of a `commitments.query` answer as search rows (kind `commitment`, the record kind in `record_kind`).
fn commitment_rows(r: &Value) -> Vec<Value> {
    r.get("commitments")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|c| {
            json!({"kind": "commitment", "id": s(c, "rec_id"), "doc_id": s(c, "source_doc"), "doc_date": s(c, "doc_date"),
                   "doc_title": s(c, "doc_title"), "text": s(c, "text"), "quote": s(c, "quote"), "status": c.get("status").cloned().unwrap_or(Value::Null),
                   "record_kind": s(c, "kind"), "due": c.get("due_display").or_else(|| c.get("due")).cloned().unwrap_or(Value::Null),
                   "owner_surface": c.get("owner_name").filter(|v| !v.is_null()).or_else(|| c.get("owner_surface")).cloned().unwrap_or(Value::Null),
                   "flags": c.get("flags").cloned().unwrap_or_else(|| json!([]))})
        })
        .collect()
}

fn ask_rows(r: &Value) -> Vec<Value> {
    r.get("asks")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|a| {
            let src = a.get("source").cloned().unwrap_or(Value::Null);
            let mut row = json!({
                "kind": "ask", "id": s(a, "rec_id"), "doc_id": s(&src, "doc_id"), "doc_date": s(&src, "date"), "doc_title": s(&src, "title"),
                "text": s(a, "text"), "quote": s(a, "quote"), "status": a.get("status").cloned().unwrap_or(Value::Null),
                "due": a.get("due_display").or_else(|| a.get("due")).cloned().unwrap_or(Value::Null),
                "asked_by": a.get("asked_by").cloned().unwrap_or(Value::Null), "role": a.get("role").cloned().unwrap_or(Value::Null),
                "band": a.get("band").cloned().unwrap_or(Value::Null),
            });
            // whatever the asks view says about a later answer or closure (Section A) travels with the row
            if let (Some(m), Some(src)) = (row.as_object_mut(), a.as_object()) {
                for (k, v) in src {
                    if (k.starts_with("clos") || k.starts_with("answered") || k.starts_with("superseded") || k == "flags")
                        && !v.is_null()
                    {
                        m.insert(k.clone(), v.clone());
                    }
                }
            }
            row
        })
        .collect()
}

fn merge(lists: &[Vec<Value>]) -> (Vec<String>, HashMap<String, Cand>) {
    let mut order = Vec::new();
    let mut cand: HashMap<String, Cand> = HashMap::new();
    for li in lists {
        for (rank, r) in li.iter().enumerate() {
            let k = row_key(r);
            #[allow(clippy::cast_precision_loss)] // ranks are below 100
            let add = 1.0 / (K0 + rank as f64);
            if let Some(c) = cand.get_mut(&k) {
                c.rrf += add;
            } else {
                order.push(k.clone());
                cand.insert(
                    k,
                    Cand {
                        row: r.clone(),
                        rrf: add,
                        score: 0.0,
                    },
                );
            }
        }
    }
    (order, cand)
}

/// The share of the question's rare vocabulary a row carries (each word weighted by 1/sqrt(1 + its row count)).
fn coverage(row: &Value, terms: &[(String, String)], idf: &HashMap<String, f64>) -> f64 {
    let total: f64 = terms.iter().map(|(_, s)| idf[s]).sum();
    if total <= 0.0 {
        return 0.0;
    }
    let rw = row_stems_for(row, &closed_forms(terms));
    terms
        .iter()
        .filter(|(_, s)| holds(&rw, s))
        .map(|(_, s)| idf[s])
        .sum::<f64>()
        / total
}

/// The two-sentence windows of a document's text, best first by the question's rare vocabulary they carry (at least
/// [`PASSAGE_MIN_COVER`] of it), at most [`PASSAGES_PER_DOC`], none overlapping.
fn passages(g: &Value, terms: &[(String, String)], idf: &HashMap<String, f64>) -> Vec<Value> {
    let Some(text) = g.get("text").and_then(Value::as_str) else {
        return Vec::new();
    };
    let doc = g
        .pointer("/document/doc_id")
        .and_then(Value::as_str)
        .unwrap_or("");
    let date = g.pointer("/document/date").and_then(Value::as_str).unwrap_or("");
    let title = g.pointer("/document/title").and_then(Value::as_str).unwrap_or("");
    // sentences: lines, split again after a full stop followed by a space; header-like short lines dropped
    let mut sents: Vec<(usize, &str)> = Vec::new();
    let mut pos = 0;
    for line in text.split_inclusive('\n') {
        let mut start = 0;
        let bytes = line.as_bytes();
        for (i, b) in bytes.iter().enumerate() {
            // PW-1: the `.` of a numbered list's marker (`1. `) ends no sentence
            let marker = *b == b'.' && {
                let head = line[start..i].trim_start();
                (1..=3).contains(&head.len()) && head.bytes().all(|c| c.is_ascii_digit())
            };
            if (*b == b'.' || *b == b'?' || *b == b'!') && bytes.get(i + 1) == Some(&b' ') && !marker {
                sents.push((pos + start, &line[start..=i]));
                start = i + 1;
            }
        }
        sents.push((pos + start, &line[start..]));
        pos += line.len();
    }
    let sents: Vec<(usize, &str)> = sents
        .into_iter()
        .map(|(o, t)| (o, t.trim()))
        .filter(|(_, t)| t.split_whitespace().count() >= 4)
        .collect();
    let want = closed_forms(terms);
    let total: f64 = terms.iter().map(|(_, s)| idf[s]).sum();
    if total <= 0.0 {
        return Vec::new();
    }
    let mut scored: Vec<(f64, usize)> = Vec::new();
    for i in 0..sents.len() {
        let win = match sents.get(i + 1) {
            Some(n) => format!("{} {}", sents[i].1, n.1),
            None => sents[i].1.to_string(),
        };
        let st: HashSet<String> = text_stems(&win, &want);
        let c = terms
            .iter()
            .filter(|(_, s)| holds(&st, s))
            .map(|(_, s)| idf[s])
            .sum::<f64>()
            / total;
        if c >= PASSAGE_MIN_COVER {
            scored.push((c, i));
        }
    }
    scored.sort_by_dyn(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
    let mut used: Vec<usize> = Vec::new();
    let mut out = Vec::new();
    for (_, i) in scored {
        if out.len() >= PASSAGES_PER_DOC {
            break;
        }
        if used.iter().any(|u| u.abs_diff(i) <= 1) {
            continue;
        }
        used.push(i);
        let mut t = sents[i].1.to_string();
        if let Some(n) = sents.get(i + 1) {
            t.push(' ');
            t.push_str(n.1);
        }
        // PW-1: a window that ends on an item of a list goes on with the list's next items (the caveat after `only in X:` is the
        // next item), as long as the row stays within its length
        let mut j = i + 1;
        while let (Some(a), Some(b)) = (sents.get(j), sents.get(j + 1)) {
            if !(list_item(a.1) && list_item(b.1))
                || t.chars().count() + 1 + b.1.chars().count() > TEXT_ROW_MAX
            {
                break;
            }
            t.push(' ');
            t.push_str(b.1);
            used.push(j + 1);
            j += 1;
        }
        out.push(json!({"kind": "passage", "id": format!("{doc}@{}", sents[i].0), "doc_id": doc, "doc_date": date, "doc_title": title,
                        "text": clip(&t, TEXT_ROW_MAX), "flags": g.pointer("/document/flags").cloned().unwrap_or_else(|| json!([]))}));
    }
    out
}

/// PW-1: does a sentence of a document start an item of a list (`- `, `* `, `+ `, `1. `, `2) `)?
fn list_item(t: &str) -> bool {
    let t = t.trim_start();
    if ["- ", "* ", "+ "].iter().any(|m| t.starts_with(m)) {
        return true;
    }
    let digits = t.chars().take_while(char::is_ascii_digit).count();
    (1..=3).contains(&digits) && (t[digits..].starts_with(". ") || t[digits..].starts_with(") "))
}

fn over(calls: usize, cut: &mut bool) -> bool {
    if calls >= CALL_BUDGET {
        *cut = true;
    }
    *cut
}

fn is_open(r: &Value) -> bool {
    matches!(
        s(r, "status"),
        "open" | "planned" | "blocked" | "hedged" | "in_progress"
    ) && matches!(s(r, "kind"), "commitment" | "ask")
}

/// The pool holds rows for this many pages (the first page and two more through `cursor`, RC-19).
const POOL_PAGES: usize = 3;
/// R5-1: at most this many documents get a row from the rarest-word read (one row each).
const REACH_DOCS: usize = 2;
/// At most this many rows of one document on a page while other documents match: about a quarter of a page (RC-18).
const DOC_CAP_MAX: usize = 6;
/// A row matches (takes part in the spread and the newest-document rule) when its score is at least [`MATCH_SCORE`] of the best
/// row's, or its coverage of the question's rare words at least [`MATCH_COVER`] of the best coverage: the score also counts how many
/// searches found the row, which the store's order and the searches' limits decide, so a row that says as much as the best ones
/// matches however few searches reached it.
const MATCH_SCORE: f64 = 0.4;
const MATCH_COVER: f64 = 0.8;
/// The best row of the newest matching document is moved up to this place of the order when it ranks lower (RC-18).
const NEWEST_AT: usize = 3;

/// DN-2: a staged fact whose text and quote are one table row (`| a | b |`): a cell of a grid, which names no subject, so the page
/// does not show it (the records of the same table carry the sentence the extractor wrote).
fn table_fragment(r: &Value) -> bool {
    if s(r, "kind") != "staged" || s(r, "doc_kind") != "DESIGN_DOC" {
        return false;
    }
    let row = |t: &str| {
        let t = t.trim();
        t.starts_with('|') && t.matches('|').count() >= 2
    };
    let q = s(r, "quote");
    row(s(r, "text")) && (q.is_empty() || row(q))
}

fn doc_backed(r: &Value) -> bool {
    matches!(
        s(r, "kind"),
        "fact" | "staged" | "commitment" | "ask" | "passage" | "document" | "term"
    ) && !s(r, "doc_id").is_empty()
}

/// The order of the picked rows (best first; `scores` and `covers` their score and coverage) across the pages (RC-18): while two documents or more match, each document's rows are cut
/// into runs of `cap` (a quarter of a page, at most [`DOC_CAP_MAX`]) and the first run of every document comes before any document's
/// second run, each run in score order; rows that do not match come last. Then the newest matching document's best row is moved up to
/// [`NEWEST_AT`], so the latest word on a topic is on the first page whatever an older, longer document holds. The second value is that
/// row's key (R6-1): the page shows it in its own group even when it is also another row's `later` or restates a slot answer, so the
/// newest matching document is one of the first four groups.
fn matching_rows(picked: &[&Value], scores: &[f64], covers: &[f64], reached: &HashSet<String>) -> Vec<bool> {
    let top = scores.first().copied().unwrap_or(0.0);
    let best = covers.iter().copied().fold(0.0_f64, f64::max);
    let by_score = |i: usize| top > 0.0 && scores[i] >= MATCH_SCORE * top;
    // R5-1: a row the rarest-word read reached (`reached`: on a page one document crowds, the best row of at most two other documents
    // that hold the question's rarest word and another of its words, found by no search) matches: its score counts no search
    (0..picked.len())
        .map(|i| {
            by_score(i)
                || (best > 0.0 && covers[i] >= MATCH_COVER * best)
                || reached.contains(&row_key(picked[i]))
        })
        .collect()
}

fn spread<'a>(
    picked: &[&'a Value],
    scores: &[f64],
    covers: &[f64],
    limit: usize,
    reached: &HashSet<String>,
) -> (Vec<&'a Value>, Option<String>) {
    let flags = matching_rows(picked, scores, covers, reached);
    let matching = |i: usize| flags[i];
    let docs: HashSet<&str> = (0..picked.len())
        .filter(|i| matching(*i) && doc_backed(picked[*i]))
        .map(|i| s(picked[i], "doc_id"))
        .collect();
    // the newest matching document (its date, then its best row's rank) and its best row
    let newest = (0..picked.len())
        .filter(|i| matching(*i) && doc_backed(picked[*i]))
        .max_by(|a, b| {
            s(picked[*a], "doc_date")
                .cmp(s(picked[*b], "doc_date"))
                .then(b.cmp(a))
        });
    let pin = newest.map(|n| row_key(picked[n]));
    if docs.len() < 2 {
        return (picked.to_vec(), pin);
    }
    let cap = (limit / 4).clamp(2, DOC_CAP_MAX);
    let mut nth: HashMap<&str, usize> = HashMap::new();
    let mut keyed: Vec<(usize, usize)> = (0..picked.len())
        .map(|i| {
            let tier = if !matching(i) {
                usize::MAX
            } else if doc_backed(picked[i]) {
                let k = nth.entry(s(picked[i], "doc_id")).or_default();
                *k += 1;
                (*k - 1) / cap
            } else {
                0
            };
            (tier, i)
        })
        .collect();
    keyed.sort_unstable();
    let mut out: Vec<usize> = keyed.into_iter().map(|(_, i)| i).collect();
    if let Some(n) = newest
        && let Some(at) = out.iter().position(|i| *i == n).filter(|at| *at > NEWEST_AT)
    {
        out.remove(at);
        out.insert(NEWEST_AT, n);
    }
    (out.into_iter().map(|i| picked[i]).collect(), pin)
}

/// A page cursor (RC-19): `p<page>.<offset>.<fingerprint>`, the fingerprint of the question, `as_of` and `limit` (FNV-1a), so a
/// cursor of another question is refused instead of paging a different list.
fn fingerprint(question: &str, as_of: Option<&str>, limit: usize) -> String {
    let mut h: u32 = 0x811c_9dc5;
    for b in question
        .bytes()
        .chain([0])
        .chain(as_of.unwrap_or("").bytes())
        .chain([0])
        .chain(limit.to_string().bytes())
    {
        h ^= u32::from(b);
        h = h.wrapping_mul(0x0100_0193);
    }
    format!("{h:08x}")
}

fn parse_cursor(c: &str, fp: &str) -> Option<(usize, usize)> {
    let mut it = c.strip_prefix('p')?.splitn(3, '.');
    let page: usize = it.next()?.parse().ok()?;
    let offset: usize = it.next()?.parse().ok()?;
    (it.next()? == fp && page >= 2).then_some((page, offset))
}

/// The request of `tks_recall` / `tks recall`: `question` (required), `as_of`, `limit`, `debug` (adds the calls made).
///
/// # Errors
/// `INVALID_REQUEST` for a missing or empty question, an unknown key, or a limit out of range.
#[allow(clippy::too_many_lines)] // one pipeline, read top to bottom
pub fn recall(api: &dyn Api, req: &Map<String, Value>) -> Result<Value, TksError> {
    for k in req.keys() {
        if !["question", "as_of", "limit", "debug", "cursor"].contains(&k.as_str()) {
            return Err(TksError::new(
                ErrorCode::InvalidRequest,
                format!("tks_recall: unknown key {k:?}"),
            ));
        }
    }
    let question = req.get("question").and_then(Value::as_str).map_or("", str::trim);
    if question.is_empty() {
        return Err(TksError::new(
            ErrorCode::InvalidRequest,
            "tks_recall: `question` is required",
        ));
    }
    // RC-13: a smaller limit is raised to the floor; the page is then cut by bytes, not by rows
    let limit = match req.get("limit") {
        None | Some(Value::Null) => DEFAULT_LIMIT,
        Some(v) => match v.as_u64().and_then(|n| usize::try_from(n).ok()) {
            Some(n) if (1..=MAX_LIMIT).contains(&n) => n.max(MIN_LIMIT),
            _ => {
                return Err(TksError::new(
                    ErrorCode::InvalidRequest,
                    format!("tks_recall: limit must be an integer from 1 to {MAX_LIMIT}"),
                ));
            }
        },
    };
    let limit_used = limit;
    let as_of = req.get("as_of").and_then(Value::as_str).filter(|d| !d.is_empty());
    // RC-19: a later page of the same question, as the previous page's `next_cursor` gives it
    let fp = fingerprint(question, as_of, limit);
    let (page_no, offset) = match req.get("cursor") {
        None | Some(Value::Null) => (1, 0),
        Some(c) => c.as_str().and_then(|c| parse_cursor(c, &fp)).ok_or_else(|| {
            TksError::new(
                ErrorCode::InvalidRequest,
                "tks_recall: `cursor` is not a next_cursor of this question (same question, as_of and limit)",
            )
        })?,
    };
    // WD-1: the question without its request frame is what every rule below reads; the page echoes it as asked
    let full = question;
    let unframed = frame::unframe(question);
    let question: &str = unframed.as_deref().unwrap_or(full);
    let started = Instant::now();
    let mut base = Map::new();
    if let Some(d) = as_of {
        base.insert("until".into(), json!(d));
    }
    let mut run = Run {
        api,
        base,
        calls: Vec::new(),
    };
    let mut cut = false;
    let mut terms = fold_terms(&mut run, question, terms_of(question));
    terms.truncate(8);
    // AQ-1: an acronym with one well supported expansion is held by the expansion's words too ([`acronym`])
    let (terms, expansions) = acronym::expand_terms(&mut run, question, terms);
    let intent = intent_of(question);
    // SN-1: the answer block (the slot rows, the named entities' histories) only for what the question itself asks
    let mut asked = intent_in(&main_clause(question));
    // and no status fallback (RC-9) that only a dropped owner or date cue opens
    asked.status &= !(intent.owner || intent.date);
    // how many rows carry each word: the rarer, the more it says about what is asked
    let mut df: HashMap<String, u64> = HashMap::new();
    // count the likely rare words first (long words, then short, numbers last), so the budget cuts the common ones
    let mut by_cost: Vec<&(String, String)> = terms.iter().collect();
    by_cost.sort_by_key_dyn(|(w, _)| {
        (
            w.chars().all(|c| c.is_ascii_digit()),
            std::cmp::Reverse(w.chars().count()),
        )
    });
    for (w, st) in by_cost {
        // a word left uncounted when the count runs long is treated as common (it then weighs least)
        // R5-5: every word is counted (at most 8): the 120 ms cut of the word counts it replaces made a word's weight depend on the
        // host's load
        df.insert(st.clone(), run.total(w));
    }
    #[allow(clippy::cast_precision_loss)]
    let idf: HashMap<String, f64> = terms
        .iter()
        .map(|(_, st)| (st.clone(), 1.0 / (1.0 + df[st] as f64).sqrt()))
        .collect();
    let mut rare: Vec<&(String, String)> = terms.iter().filter(|(_, st)| df[st] > 0).collect();
    rare.sort_by_key_dyn(|(_, st)| df[st]);
    let mut lists: Vec<Vec<Value>> = vec![run.search(question, QUESTION_LIMIT, "auto", &[])];
    if rare.len() >= 2 {
        let three: Vec<&str> = rare.iter().take(3).map(|(w, _)| w.as_str()).collect();
        let mut l = run.search(&three.join(" "), RARE_LIMIT, "all", &[]);
        if l.is_empty() && three.len() > 2 {
            l = run.search(&three[..2].join(" "), RARE_LIMIT, "all", &[]);
        }
        lists.push(l);
    }
    let mut ax_lists: Vec<Vec<Value>> = Vec::new();
    // AQ-1: the rows that write every word of an acronym's expansion and not the acronym (with the question's rarest other word
    // when they hold it): what a search for the acronym never reaches
    for (a, words) in &expansions {
        if over(run.calls.len(), &mut cut) {
            break;
        }
        let low = a.to_lowercase();
        let other = rare.iter().find(|(w, _)| *w != low).map(|(w, _)| w.as_str());
        let exp = words.join(" ");
        let mut l = other.map_or_else(Vec::new, |o| {
            run.search(&format!("{exp} {o}"), RARE_LIMIT, "all", &[])
        });
        // alone only when the rows that write it are few (as the rarest-word read, R5-1): a common name's rows are no answer
        if l.is_empty() && usize::try_from(run.total(&exp)).unwrap_or(usize::MAX) <= RARE_LIMIT {
            l = run.search(&exp, RARE_LIMIT, "all", &[]);
        }
        let st = stem(&low);
        let parts: Vec<String> = words.iter().map(|w| stem(w)).collect();
        l.retain(|r| {
            let rs = row_stems_for(r, &[]);
            !rs.contains(&st) && parts.iter().all(|p| rs.contains(p))
        });
        ax_lists.push(l);
    }
    // R5-1: every row that holds the question's rarest word, when that word is rare (at most the rows of the pool), is a candidate: the
    // ranked searches have row limits, and the rows of one document whose title holds the question's words outrank every other
    // document's rows in each of them, so a short document holding the rarest word was never a candidate. They join the pool after the
    // other searches and count for no search (no rank fusion share): only what they cover ranks them.
    let mut reach: Vec<Value> = Vec::new();
    if let Some((w, st)) = rare.first() {
        let n = usize::try_from(df[st]).unwrap_or(usize::MAX);
        if n <= limit * POOL_PAGES {
            reach = run.search(w, n, "all", &[]);
        }
    }
    // the document a dated question names (RC-10): its rows, and it is the first document of the second look; not an optional step
    // (two cheap calls), so the time budget never drops it
    let mut anchor: Vec<(String, String)> = Vec::new();
    if let Some(day) = today_of(as_of).and_then(|t| question_day(question, t)) {
        anchor = anchor_doc(&mut run, question, day);
        for (d, _) in &anchor {
            let rows = doc_rows(&mut run, d);
            if !rows.is_empty() {
                lists.push(rows);
            }
        }
    }
    // the named entities' histories, when the question asks for owners, dates or decisions
    let mut entities: Vec<Value> = Vec::new();
    let views: Vec<&str> = [
        (asked.owner, "owners"),
        (asked.date, "slips"),
        (asked.decide, "decisions"),
    ]
    .into_iter()
    .filter(|(on, _)| *on)
    .map(|(_, v)| v)
    .collect();
    for sp in subject_spans(question) {
        if entities.len() >= 2 || over(run.calls.len(), &mut cut) {
            break;
        }
        let r = run.call(
            "entities.search",
            json!({"text": clip_chars(&sp, TEXT_MAX), "limit": 2}),
        );
        if let Some(m) = r.get("matches").and_then(Value::as_array).and_then(|a| a.first())
            && m.get("score").and_then(Value::as_f64).unwrap_or(0.0) >= 0.9
        {
            let e = m.get("entity").cloned().unwrap_or(Value::Null);
            if !s(&e, "entity_id").is_empty() && !entities.iter().any(|x| x["entity_id"] == e["entity_id"]) {
                entities.push(e);
            }
        }
    }
    // WF-1: a slash-joined name's parts (WD-4) may name people the question asks about; they never become a block's subject, so the
    // entities they resolve go to the person lists only
    let mut part_entities: Vec<Value> = Vec::new();
    for sp in slash_part_spans(question) {
        if part_entities.len() >= 2 || over(run.calls.len(), &mut cut) {
            break;
        }
        let r = run.call(
            "entities.search",
            json!({"text": clip_chars(&sp, TEXT_MAX), "limit": 2}),
        );
        if let Some(m) = r.get("matches").and_then(Value::as_array).and_then(|a| a.first())
            && m.get("score").and_then(Value::as_f64).unwrap_or(0.0) >= 0.9
        {
            let e = m.get("entity").cloned().unwrap_or(Value::Null);
            if !s(&e, "entity_id").is_empty()
                && !entities
                    .iter()
                    .chain(&part_entities)
                    .any(|x| x["entity_id"] == e["entity_id"])
            {
                part_entities.push(e);
            }
        }
    }
    // the slot's own answer, when the question asks for the current value or every value of an owner, date or status (RC-9): the
    // subject may be a staged fact's subject the question names by a shorter surface, which no entity search resolves
    let mut slots: Vec<Value> = Vec::new();
    let mut slot_notes: Vec<Value> = Vec::new();
    if asked.slot {
        for pred in slot_predicates(asked) {
            // QS-4: a past event's date (`When did X ...`) is not the planned date of the slot
            if pred == "target_date" && past_event(question) {
                continue;
            }
            for (subj, how) in slot_subjects(&mut run, question, &entities, pred)
                .into_iter()
                .take(3)
            {
                // QS-1: with the subject's qualified slots of the predicate
                let mut q =
                    json!({"subject": clip_chars(&subj, TEXT_MAX), "predicate": pred, "qualified": true});
                if let Some(d) = as_of {
                    q["as_of"] = json!(d);
                }
                let mut a = run.call("facts.ask", q.clone());
                // a backend other than a local workspace refuses the key: the plain operation
                if a.is_null()
                    && let Some(m) = q.as_object_mut()
                {
                    m.remove("qualified");
                    a = run.call("facts.ask", q);
                }
                if let Some(row) = slot_row(&a, pred, question, today_of(as_of)) {
                    // QS-3: the subject's dates are per milestone and the question names none of them
                    if row.is_null() {
                        slot_notes.push(json!({"subject": subj, "predicate": pred, "how": how, "values": 0, "per_milestone": true}));
                        break;
                    }
                    slot_notes.push(json!({"subject": subj, "predicate": pred, "how": how, "values": row["history"].as_array().map_or(0, Vec::len)}));
                    slots.push(row);
                    break;
                }
            }
        }
    }
    let mut hist = Vec::new();
    for e in &entities {
        for v in &views {
            let mut q = json!({"view": v, "text": s(e, "entity_id"), "limit": 10});
            if let Some(d) = as_of {
                q["as_of"] = json!(d);
            }
            let h = run.call("facts.history", q);
            hist.extend(history_rows(v, &h));
        }
    }
    if !hist.is_empty() {
        lists.push(hist);
    }
    // rows-a4 (audit #4 items 4, 5): the people the question names bring their own messages and their availability
    let mut person_keys: HashSet<String> = HashSet::new();
    let mut recent_person = false;
    let mut person_notes: Vec<Value> = Vec::new();
    let mut named_people: Vec<person::Person> = Vec::new();
    if !over(run.calls.len(), &mut cut) {
        let mut by_rarity: Vec<&(String, String)> = terms.iter().collect();
        by_rarity.sort_by_key_dyn(|(_, st)| df[st]);
        let resolved: Vec<Value> = entities.iter().chain(&part_entities).cloned().collect();
        let mut who = person::people(&mut run, question, &resolved, &by_rarity);
        // LR-2: a question about nothing but a person asks what they do now: newer rows rank higher, as for a status question
        recent_person = person::about_them_only(question, &who);
        // NM-1: who else has the person's first name (DN-3 keeps a document that writes only the first name when it is theirs)
        if recent_person {
            let mut names: Vec<namesake::Names> = who.iter().map(|p| p.names.clone()).collect();
            namesake::fill(&mut run, &mut names);
            for (p, n) in who.iter_mut().zip(names) {
                p.names = n;
            }
        }
        named_people.clone_from(&who);
        for l in person::lists(&mut run, question, as_of, &who, intent.date) {
            if l.boost {
                person_keys.extend(l.rows.iter().map(row_key));
            }
            person_notes.push(json!({"person": l.person, "what": l.what, "rows": l.rows.iter().map(|r| s(r, "id")).collect::<Vec<_>>()}));
            lists.push(l.rows);
        }
    }
    // the reader's own asks, when the question is about what someone needs from the reader
    if intent.asks && !rare.is_empty() && !over(run.calls.len(), &mut cut) {
        for n in [2usize, 1] {
            let words: Vec<&str> = rare.iter().take(n).map(|(w, _)| w.as_str()).collect();
            let mut q =
                json!({"text": words.join(" "), "include_done": true, "include_own": true, "limit": 10});
            if let Some(d) = as_of {
                q["as_of"] = json!(d);
            }
            let mut r = run.call("commitments.asks", q.clone());
            if r.is_null() {
                if let Some(m) = q.as_object_mut() {
                    m.remove("include_own");
                }
                r = run.call("commitments.asks", q);
            }
            let rows = ask_rows(&r);
            if !rows.is_empty() || n == 1 {
                if !rows.is_empty() {
                    lists.push(rows);
                }
                break;
            }
        }
    }
    if rare.len() >= 2 {
        // the rare words in pairs, to reach rows that word the rest of the question differently
        for i in 0..rare.len().min(3) {
            for j in (i + 1)..rare.len().min(4) {
                if i == 0 && j <= 2 && rare.len() >= 3 {
                    continue;
                }
                if over(run.calls.len(), &mut cut) {
                    break;
                }
                let l = run.search(&format!("{} {}", rare[i].0, rare[j].0), PAIR_LIMIT, "all", &[]);
                lists.push(l);
            }
        }
    }
    // a second look inside the two documents the rows found so far point at
    let (order, cand) = merge(&lists);
    let pre = |c: &Cand| W_COVER * coverage(&c.row, &terms, &idf) + W_RRF * c.rrf;
    let mut doc_score: Vec<(String, f64)> = Vec::new();
    {
        let mut per: HashMap<String, Vec<f64>> = HashMap::new();
        let mut first: Vec<String> = Vec::new();
        for k in &order {
            let c = &cand[k];
            let d = s(&c.row, "doc_id");
            if d.is_empty() || matches!(s(&c.row, "kind"), "history" | "ask") {
                continue;
            }
            if !per.contains_key(d) {
                first.push(d.to_string());
            }
            per.entry(d.to_string()).or_default().push(pre(c));
        }
        for d in first {
            let mut v = per.remove(&d).unwrap_or_default();
            v.sort_by_dyn(|a, b| b.total_cmp(a));
            doc_score.push((d, v.iter().take(3).sum()));
        }
        doc_score.sort_by_dyn(|a, b| b.1.total_cmp(&a.1));
        for (d, _) in anchor.iter().rev() {
            doc_score.retain(|(x, _)| x != d);
            doc_score.insert(0, (d.clone(), f64::INFINITY));
        }
    }
    for (d, _) in doc_score.iter().take(EXPAND_DOCS.max(anchor.len())) {
        if over(run.calls.len(), &mut cut) {
            break;
        }
        let l = run.search(question, EXPAND_LIMIT, "any", &[("doc", json!([d]))]);
        lists.push(l);
    }
    // AQ-1: the expansion's rows join after the second look, so they do not choose the documents it looks into
    lists.extend(ax_lists);
    // DQ-1: a date-anchored question brings rows by their date (the period rows of the matched documents for `when is <period>`, the
    // rows dated on the day for `what is due on <day>`); only for such a question, so no other page changes
    let mut dated_keys: HashSet<String> = HashSet::new();
    let qday = today_of(as_of).and_then(|t| question_day(question, t));
    let dated_rows = match qday {
        None if dated::asks_when_period(question) && !over(run.calls.len(), &mut cut) => {
            let docs: Vec<String> = doc_score.iter().map(|(d, _)| d.clone()).collect();
            dated::period_rows(&mut run, question, &docs)
        }
        Some(day) if dated::asks_on_day(question) && !over(run.calls.len(), &mut cut) => {
            dated::day_rows(&mut run, question, day)
        }
        _ => Vec::new(),
    };
    let dated_ids: Vec<String> = dated_rows.iter().map(|r| s(r, "id").to_string()).collect();
    if !dated_rows.is_empty() {
        dated_keys.extend(dated_rows.iter().map(row_key));
        lists.push(dated_rows);
    }
    // when no row carries most of the question's rare words: the term definitions that hold them (descriptive statements the record
    // kinds have no slot for) and the passages of the best documents' text that carry them (what no row quotes)
    let (_, sofar) = merge(&lists);
    let best = sofar
        .values()
        .map(|c| coverage(&c.row, &terms, &idf))
        .fold(0.0_f64, f64::max);
    if !rare.is_empty() && best < PASSAGE_WHEN && !over(run.calls.len(), &mut cut) {
        let words: Vec<&str> = rare.iter().take(4).map(|(w, _)| w.as_str()).collect();
        let r = run.call(TERMS_OP, json!({"words": words}));
        let rows: Vec<Value> = r
            .get("rows")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let mut rows: Vec<(f64, Value)> = rows
            .into_iter()
            .map(|x| (coverage(&x, &terms, &idf), x))
            .filter(|(c, _)| *c > 0.0)
            .collect();
        rows.sort_by_dyn(|a, b| b.0.total_cmp(&a.0));
        if !rows.is_empty() {
            lists.push(rows.into_iter().take(15).map(|(_, x)| x).collect());
        }
    }
    for (d, _) in doc_score
        .iter()
        .take(if best < PASSAGE_WHEN { PASSAGE_DOCS } else { 0 })
    {
        if over(run.calls.len(), &mut cut) {
            break;
        }
        let g = run.doc_text(d, as_of);
        let l = passages(&g, &terms, &idf);
        if !l.is_empty() {
            lists.push(l);
        }
    }
    // ST-2: a status question that names a code-like name brings the newest documents that state its status (a report table's line,
    // else the lines naming it); ST-3: the state changes (resolved, closed, paused) of the best ticket documents
    let mut status_keys: HashSet<String> = HashSet::new();
    let mut fetched: HashMap<String, Value> = HashMap::new();
    if intent.status {
        for name in status::names_in(question).into_iter().take(status::STATUS_NAMES) {
            if over(run.calls.len(), &mut cut) {
                break;
            }
            let mut req = json!({"ids": [name], "limit": 4});
            if let Some(d) = as_of {
                req["until"] = json!(d);
            }
            let hs = run.call(HOLDERS_OP, req);
            let hs: Vec<(String, String)> = hs
                .get("rows")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .map(|r| (s(r, "doc_id").to_string(), s(r, "date").to_string()))
                .collect();
            // the newest documents that hold the name (a document's own rows may still quote an older status)
            let mut got: Vec<Value> = Vec::new();
            for (d, _) in hs.iter().take(status::STATUS_DOCS) {
                let g = fetched
                    .entry(d.clone())
                    .or_insert_with(|| run.doc_text(d, as_of))
                    .clone();
                // the question's other rare words (not its status words) are in the document too: a product name that recurs
                // in unrelated tickets (`the north-region Gateway fix`) is no subject of its own
                let low = g.get("text").and_then(Value::as_str).unwrap_or("").to_lowercase();
                let lname = name.to_lowercase();
                let other: Vec<&String> = rare
                    .iter()
                    .filter(|(w, st)| {
                        *w != lname
                            && !cues().status.iter().any(|c| c == w || stem(c) == *st)
                            && !lname.contains(st.as_str())
                    })
                    .map(|(_, st)| st)
                    .take(2)
                    .collect();
                if !other.is_empty() && !other.iter().any(|w| low.contains(w.as_str())) {
                    continue;
                }
                got.extend(status::status_rows(&g, &name));
            }
            // only the newest statement of the status (by the message that holds it), at most 2 rows
            let when = |r: &Value| {
                [s(r, "at"), s(r, "date"), s(r, "doc_date")]
                    .into_iter()
                    .find(|x| !x.is_empty())
                    .unwrap_or("")
                    .to_string()
            };
            let top = got.iter().map(&when).max().unwrap_or_default();
            // a document the searches brought rows of speaks for itself unless the status is in its table (no row says it)
            let (_, sofar) = merge(&lists);
            let has_rows: HashSet<&str> = sofar.values().map(|c| s(&c.row, "doc_id")).collect();
            let rows: Vec<Value> = got
                .into_iter()
                .filter(|r| {
                    when(r) == top
                        && (s(r, "derived") == "status_table" || !has_rows.contains(s(r, "doc_id")))
                })
                .take(2)
                .collect();
            status_keys.extend(rows.iter().map(row_key));
            if !rows.is_empty() {
                lists.push(rows);
            }
        }
    }
    if status::asks_transitions(question) {
        // the documents of the candidate rows, in the order the searches ranked them
        let (_, sofar) = merge(&lists);
        // the newest documents that hold the question's rarest word (a person's login, an agent's name) come first: a question about
        // who closed what names the actor, whose tickets the searches rank below the ones that say the question's other words
        let mut docs: Vec<String> = Vec::new();
        // the two rarest words each (a login or an agent's name is one of them; a cue like `close` may be rarer), and a word no row
        // holds (a login written only in message headers)
        let unrowed: Vec<&(String, String)> = terms
            .iter()
            .filter(|(w, st)| df[st] == 0 && w.chars().count() >= 5)
            .take(1)
            .collect();
        for (w, _) in unrowed.into_iter().chain(rare.iter().copied().take(2)) {
            if over(run.calls.len(), &mut cut) {
                break;
            }
            let mut req = json!({"ids": [w], "limit": status::TICKET_DOCS, "source": "ticket"});
            if let Some(d) = as_of {
                req["until"] = json!(d);
            }
            let hs = run.call(HOLDERS_OP, req);
            for r in hs.get("rows").and_then(Value::as_array).into_iter().flatten() {
                let d = s(r, "doc_id").to_string();
                if !docs.contains(&d) {
                    docs.push(d);
                }
            }
        }
        for (d, _) in &doc_score {
            if !docs.contains(d) {
                docs.push(d.clone());
            }
        }
        let mut more: Vec<(f64, String)> = sofar
            .values()
            .map(|c| (c.rrf, s(&c.row, "doc_id").to_string()))
            .collect();
        more.sort_by_dyn(|a, b| b.0.total_cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
        for (_, d) in more {
            if !d.is_empty() && !docs.contains(&d) {
                docs.push(d);
            }
        }
        for d in docs.iter().take(status::TICKET_DOCS) {
            if over(run.calls.len(), &mut cut) {
                break;
            }
            let g = fetched
                .entry(d.clone())
                .or_insert_with(|| run.doc_text(d, as_of))
                .clone();
            let rows: Vec<Value> = status::ticket_rows(&g).into_iter().take(2).collect();
            status_keys.extend(rows.iter().map(row_key));
            if !rows.is_empty() {
                lists.push(rows);
            }
        }
    }
    // OW-1: a question about the reader's own team's things brings the team's ownership statement (`ours`)
    let mut ours_keys: HashSet<String> = HashSet::new();
    if ours::asks_ours(question) {
        let rows = ours::rows(&mut run, as_of);
        ours_keys.extend(rows.iter().map(row_key));
        if !rows.is_empty() {
            lists.push(rows);
        }
    }
    // PX-1: a question about how one system's data gets into another brings the intermediate's rows (`intake`)
    let mut intake_keys: HashSet<String> = HashSet::new();
    let calls_before_intake = run.calls.len();
    if intake::asks_intake(question) {
        let groups = intake::name_groups(question, &expansions);
        if groups.len() >= 2 {
            let rows = intake::rows(&mut run, &groups, as_of);
            intake_keys.extend(rows.iter().map(row_key));
            if !rows.is_empty() {
                lists.push(rows);
            }
        }
    }
    // PL-2: the project documents about a Service the question names (`about::ABOUT_OP`), each with its best row in a list of its own:
    // ranked by their coverage and that list's rank share only (no boost), below the direct hits. Bounded (one read and at most `about::ABOUT_DOCS`
    // searches) and outside the read budget, so no other step is cut by it.
    // PX-1's dispatcher reads are bounded (two; `recall.intake` reads the whole registry and relation tables inside them) and, like
    // PL-2's, cut no later step
    let intake_calls = run.calls.len() - calls_before_intake;
    let calls_before_about = run.calls.len();
    {
        let mut req = json!({"question": clip_chars(question, TEXT_MAX)});
        if let Some(d) = as_of {
            req["until"] = json!(d);
        }
        let docs: Vec<String> = run
            .call(about::ABOUT_OP, req)
            .get("rows")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .map(|r| s(r, "doc_id").to_string())
            .filter(|d| !d.is_empty())
            .take(about::ABOUT_DOCS)
            .collect();
        for d in docs {
            let l = run.search(question, ABOUT_ROWS, "any", &[("doc", json!([d]))]);
            if !l.is_empty() {
                lists.push(l);
            }
        }
    }
    let about_calls = run.calls.len() - calls_before_about + intake_calls;
    let (mut order, mut cand) = merge(&lists);
    // only when one document holds half or more of the best `limit` rows the searches found (it crowds every search's limit), and only
    // rows of the other documents that carry a second word of the question
    let crowd = {
        let mut top: Vec<&Cand> = cand.values().filter(|c| doc_backed(&c.row)).collect();
        let key = |c: &Cand| W_COVER * coverage(&c.row, &terms, &idf) + W_RRF * c.rrf;
        top.sort_by_dyn(|a, b| {
            key(b)
                .total_cmp(&key(a))
                .then_with(|| row_key(&a.row).cmp(&row_key(&b.row)))
        });
        top.truncate(limit);
        let mut per: HashMap<&str, usize> = HashMap::new();
        for c in &top {
            *per.entry(s(&c.row, "doc_id")).or_default() += 1;
        }
        per.into_iter()
            .max_by(|a, b| a.1.cmp(&b.1).then(b.0.cmp(a.0)))
            .filter(|(_, k)| 2 * k >= top.len().max(1))
            .map(|(d, _)| d.to_string())
    };
    let want = closed_forms(&terms);
    let reach: Vec<Value> = match &crowd {
        Some(d) => reach
            .into_iter()
            .filter(|r| {
                let st = row_stems_for(r, &want);
                s(r, "doc_id") != d && terms.iter().filter(|(_, t)| holds(&st, t)).count() >= 2
            })
            .collect(),
        None => Vec::new(),
    };
    // the best row of each reached document (by coverage), at most [`REACH_DOCS`] documents
    let mut reach: Vec<(f64, Value)> = reach
        .into_iter()
        .map(|r| (coverage(&r, &terms, &idf), r))
        .collect();
    reach.sort_by_dyn(|a, b| {
        b.0.total_cmp(&a.0)
            .then_with(|| row_key(&a.1).cmp(&row_key(&b.1)))
    });
    let mut reached: HashSet<String> = HashSet::new();
    let mut reached_docs: HashSet<String> = HashSet::new();
    for (_, r) in reach {
        let k = row_key(&r);
        if !cand.contains_key(&k)
            && reached_docs.len() < REACH_DOCS
            && reached_docs.insert(s(&r, "doc_id").to_string())
        {
            reached.insert(k.clone());
            order.push(k.clone());
            cand.insert(
                k,
                Cand {
                    row: r,
                    rrf: 0.0,
                    score: 0.0,
                },
            );
        }
    }
    // ST-2 / ST-3: the newest derived status rows join the pool like a reached row
    let mut st_rows: Vec<(String, String)> = status_keys
        .iter()
        .filter_map(|k| cand.get(k).map(|c| (s(&c.row, "date").to_string(), k.clone())))
        .collect();
    st_rows.sort_by_dyn(|a, b| b.cmp(a));
    for (_, k) in st_rows.into_iter().take(status::STATUS_REACH) {
        reached.insert(k);
    }
    // OW-1: the team's ownership rows join the pool like a status row
    for k in &ours_keys {
        if cand.contains_key(k) {
            reached.insert(k.clone());
        }
    }
    // PX-1: the intermediate's rows join the pool like a status row
    for k in &intake_keys {
        if cand.contains_key(k) {
            reached.insert(k.clone());
        }
    }
    let mut dates: Vec<String> = cand.values().map(|c| s(&c.row, "doc_date").to_string()).collect();
    dates.sort_dyn();
    dates.dedup();
    let date_rank: HashMap<&str, usize> = dates.iter().enumerate().map(|(i, d)| (d.as_str(), i)).collect();
    for c in cand.values_mut() {
        let r = &c.row;
        // LR-2: a question about nothing but a person is answered by the person's own records whether or not they name them (their
        // own message, their availability)
        let cover = if recent_person && person_keys.contains(&row_key(r)) {
            1.0
        } else {
            coverage(r, &terms, &idf)
        };
        let mut sc = W_COVER * cover + W_RRF * c.rrf;
        match s(r, "kind") {
            "history" => sc += W_HISTORY,
            "ask" => sc += W_ASK,
            "document" => sc -= W_DOCUMENT,
            "passage" | "term" => sc -= W_PASSAGE,
            _ => {}
        }
        if anchor
            .iter()
            .any(|(d, _)| d == s(r, "doc_id").trim_end_matches(".md"))
        {
            sc += W_ANCHOR;
        }
        // rows-a4: a row the person lists brought (the named person's own message or availability)
        if person_keys.contains(&row_key(r)) {
            sc += person::W_PERSON;
        }
        // DQ-1: a row a dated list brought
        if dated_keys.contains(&row_key(r)) {
            sc += dated::W_DATED;
        }
        // ST-2 / ST-3: the newest status of a named thing, a ticket's own state change
        if status_keys.contains(&row_key(r)) {
            sc += status::W_STATUS;
        }
        // OW-1: the reader's team's ownership statement
        if ours_keys.contains(&row_key(r)) {
            sc += ours::W_OURS;
        }
        // PX-1: the intermediate's rows on the intake path
        if intake_keys.contains(&row_key(r)) {
            sc += intake::W_INTAKE;
        }
        if intent.owner && (s(r, "predicate") == "owns" || !s(r, "owner_surface").is_empty()) {
            sc += W_FIELD;
        }
        if intent.date && (!r.get("due").is_none_or(Value::is_null) || s(r, "predicate") == "target_date") {
            sc += W_FIELD;
        }
        if (intent.status || intent.date || recent_person)
            && dates.len() > 1
            && let Some(i) = date_rank.get(s(r, "doc_date"))
        {
            #[allow(clippy::cast_precision_loss)]
            let f = *i as f64 / (dates.len() - 1) as f64;
            sc += W_RECENT * f;
        }
        c.score = sc;
    }
    // pick: best first, near-duplicates out, enough rows for [`POOL_PAGES`] pages; then [`spread`] orders them so that no document
    // fills a page while other documents match (RC-18)
    let mut pool: Vec<&String> = order.iter().collect();
    pool.sort_by_dyn(|a, b| cand[*b].score.total_cmp(&cand[*a].score));
    let mut picked: Vec<&Value> = Vec::new();
    let mut seen: Vec<(HashSet<String>, String, String)> = Vec::new();
    // DN-3: a question about nothing but a person keeps the rows of the documents that name them
    let naming = recent_person.then(|| {
        person::docs_naming(
            cand.values().map(|c| &c.row),
            &named_people,
            &person_keys,
            row_key,
        )
    });
    let out_of_scope = |r: &Value, k: &str| {
        naming.as_ref().is_some_and(|docs| {
            doc_backed(r)
                && !person_keys.contains(k)
                && !docs.contains(s(r, "doc_id").trim_end_matches(".md"))
        })
    };
    // the slot answers come first and take their places on the first page
    let first_rows = limit.saturating_sub(slots.len()).max(1);
    for k in &pool {
        if picked.len() >= limit * POOL_PAGES {
            break;
        }
        let r = &cand[*k].row;
        if table_fragment(r) {
            continue;
        }
        if out_of_scope(r, k) {
            continue;
        }
        // a near-duplicate says the same thing with the same status (a staged copy of a record, a repeated line); AG-2: a row that
        // states another value of the same fact (`object`: blocked -> done, one date -> another) says something else, and is kept
        let words = content_words(s(r, "text"));
        let status = s(r, "status").to_string();
        let value = s(r, "object").to_lowercase();
        #[allow(clippy::cast_precision_loss)]
        let dup = seen.iter().any(|(w2, st2, v2)| {
            let n = words.len().min(w2.len()).max(1) as f64;
            (*st2 == status || st2.is_empty() || status.is_empty())
                && (value.is_empty() || v2.is_empty() || *v2 == value)
                && words.intersection(w2).count() as f64 >= DUPLICATE * n
        });
        if dup {
            continue;
        }
        seen.push((words, status, value));
        picked.push(r);
    }
    // R5-1: a reached row joins the pool even when the pool is full of rows the searches found
    for k in &reached {
        if let Some(c) = cand.get(k)
            && !picked.iter().any(|r| row_key(r) == *k)
            && !out_of_scope(&c.row, k)
            && !table_fragment(&c.row)
        {
            picked.push(&c.row);
        }
    }
    let covers: Vec<f64> = picked.iter().map(|r| coverage(r, &terms, &idf)).collect();
    let scores: Vec<f64> = picked
        .iter()
        .map(|r| cand.get(&row_key(r)).map_or(0.0, |c| c.score))
        .collect();
    let flags: HashMap<String, bool> = picked
        .iter()
        .zip(matching_rows(&picked, &scores, &covers, &reached))
        .map(|(r, m)| (row_key(r), m))
        .collect();
    let (picked, pin) = spread(&picked, &scores, &covers, limit, &reached);
    // CN-1: the short chat documents that match on the first page bring the documents of their conversation (`conversation`), one row
    // each, right after the matching row; an optional step (the read budget skips it)
    let mut picked = picked;
    let mut context: Vec<Value> = Vec::new();
    if !over(run.calls.len() - about_calls, &mut cut) {
        let matching: Vec<bool> = picked
            .iter()
            .map(|r| flags.get(&row_key(r)).copied().unwrap_or(false))
            .collect();
        context = conversation::neighbours(&mut run, &picked, &matching, first_rows, &terms, &idf, as_of)
            .into_iter()
            .map(|(i, r)| {
                let mut r = r;
                r["_after"] = json!(row_key(picked[i]));
                r
            })
            .collect();
    }
    for r in context.iter().rev() {
        let k = row_key(r);
        picked.retain(|x| row_key(x) != k);
        let after = s(r, "_after");
        // after the matching document's last row on the first page, so its own rows keep their places
        let at = picked
            .iter()
            .position(|x| row_key(x) == after)
            .map_or(picked.len(), |p| {
                let d = s(picked[p], "doc_id");
                (p..picked.len().min(first_rows))
                    .filter(|j| s(picked[*j], "doc_id") == d)
                    .max()
                    .unwrap_or(p)
                    + 1
            });
        picked.insert(at, r);
    }
    // what happened later to an open item: rows of the pool on or after its date that share half its words and report it done or
    // happened
    let all: Vec<&Value> = order.iter().map(|k| &cand[k].row).collect();
    // the commitment rows of the pool, read once: (row, its text's words, its text and quote's words, is it a correction)
    let pre: Vec<(&Value, HashSet<String>, HashSet<String>, bool)> = all
        .iter()
        .copied()
        .filter(|x| s(x, "kind") == "commitment")
        .map(|x| {
            (
                x,
                content_words(s(x, "text")),
                content_words(&format!("{} {}", s(x, "text"), s(x, "quote"))),
                tks_threads::corrects(s(x, "quote")) || tks_threads::corrects(s(x, "text")),
            )
        })
        .collect();
    let mut later: HashMap<String, Vec<Value>> = HashMap::new();
    // RT-1 (read side): a done row that a later row of its own document disputes (`tks_threads::disputes_claim`: `Actually, ...`,
    // `Correction: ...`, `X has nothing to do with Y`, sharing three content words) gets that row as `later`, marked `relation: disputes`
    let mut disputed: HashMap<String, Vec<Value>> = HashMap::new();
    if pre.iter().any(|p| p.3) {
        for r in &picked {
            if s(r, "status") != "done" || !matches!(s(r, "kind"), "commitment" | "fact" | "staged") {
                continue;
            }
            // WP3-4: the write side's test (`tks_threads::disputes_claim`: marker and three shared words of its tokenizer)
            let claim = format!("{} {}", s(r, "text"), s(r, "quote"));
            let d0 = row_day(r);
            if let Some((x, ..)) = pre.iter().find(|(x, _, _, corr)| {
                *corr
                    && s(x, "id") != s(r, "id")
                    && s(x, "doc_id") == s(r, "doc_id")
                    && row_day(x) >= d0
                    && (tks_threads::disputes_claim(&claim, s(x, "quote"))
                        || tks_threads::disputes_claim(&claim, s(x, "text")))
            }) {
                disputed.insert(row_key(r), vec![(*x).clone()]);
            }
        }
    }
    let mut cands: Vec<(&Value, Vec<Value>)> = Vec::new();
    for r in &picked {
        if !is_open(r) {
            continue;
        }
        let rw = content_words(s(r, "text"));
        if rw.len() < 3 {
            continue;
        }
        let d0 = row_day(r).to_string();
        #[allow(clippy::cast_precision_loss)]
        let need = (0.5 * rw.len() as f64).max(3.0);
        let mut found: Vec<Value> = Vec::new();
        for (x, xw, ..) in &pre {
            if s(x, "id") == s(r, "id") || row_day(x) < d0.as_str() {
                continue;
            }
            if s(x, "status") != "done" && s(x, "record_kind") != "event" {
                continue;
            }
            #[allow(clippy::cast_precision_loss)]
            let shared = rw.intersection(xw).count() as f64;
            if shared >= need && !found.iter().any(|f| s(f, "id") == s(x, "id")) {
                found.push((*x).clone());
            }
        }
        if !found.is_empty() {
            found.sort_by_dyn(|a, b| row_day(b).cmp(row_day(a)));
            found.truncate(siblings::SCAN_MAX);
            cands.push((*r, found));
        }
    }
    // SM-1 / SM-2 (sib-marks): a row of another document that names another object, or that is a sibling template document's
    // boilerplate, is another item's row (`other item:`), not the open row's later state. SM-4 (debt10-fix SM-TRUNC): pruned
    // BEFORE the two newest are kept, so a row's own closer behind two sibling rows is still its later state
    siblings::prune(&mut run, &mut cands, as_of);
    for (r, found) in cands {
        later.insert(row_key(r), siblings::keep(r, found));
    }
    // NS-1: an open row of the first page whose record subject names an object as code gets the newest other document's rows on
    // that subject, stated after it, as `later` rows marked `relation: newer` (the open row has no `later` state of its own; SM-4:
    // another item's rows are no state, so they are kept after the newer rows)
    {
        let has: HashSet<String> = later
            .iter()
            .filter(|(_, v)| v.iter().any(|x| s(x, "relation") != siblings::OTHER_ITEM))
            .map(|(k, _)| k)
            .chain(disputed.keys())
            .cloned()
            .collect();
        for (k, mut v) in newer::rows(&mut run, &picked, first_rows, &has, as_of) {
            if let Some(others) = later.remove(&k) {
                v.extend(others);
            }
            later.insert(k, v);
        }
    }
    // XL-1: the documents the first page's documents are linked to by an identifier give their newest rows, ranked below the direct
    // rows (placed after the first page's direct rows below, XL-3); a linked row shows no `later` (so no direct row is hidden as
    // one); their reads are not counted in the read budget (XL-4)
    let xl_rows: Vec<Value> = xlink::rows(&mut run, &picked, first_rows, as_of, &terms);
    let linked_n = xl_rows.len();
    for r in xl_rows.iter().rev() {
        let k = row_key(r);
        picked.retain(|x| row_key(x) != k);
        picked.insert(first_rows.min(picked.len()), r);
    }
    // CELL-1 (a10-resid): the open staged facts of a first-page row's table cell (their subject is named by the row) go right after the
    // first page's direct rows, as XL-1's linked rows do (XL-3 places them)
    let cell_rows: Vec<Value> = cell::rows(&mut run, question, &picked, first_rows);
    let linked_n = linked_n + cell_rows.len();
    for r in cell_rows.iter().rev() {
        let k = row_key(r);
        picked.retain(|x| row_key(x) != k);
        picked.insert(first_rows.min(picked.len()), r);
    }
    // the documents of the rows that carry neither a date nor a title (history and ask rows) are looked up once
    let shown: Vec<Value> = slots
        .iter()
        .flat_map(|x| x["history"].as_array().cloned().unwrap_or_default())
        .map(|h| json!({"kind": "history", "doc_id": h["doc_id"], "flags": h["flags"]}))
        .collect();
    let rows: Vec<&Value> = slots
        .iter()
        .chain(picked.iter().copied())
        .chain(later.values().flatten())
        .chain(disputed.values().flatten())
        .chain(shown.iter())
        .collect();
    let meta = doc_meta(&mut run, &rows);
    let secs = sections_of(&run, &rows);
    let meta = (meta, secs);
    let mut titles = Map::new();
    let mut answer: Vec<Map<String, Value>> = Vec::new();
    for r in &slots {
        let mut e = evidence_row(r, &meta, &mut titles);
        let hist: Vec<Value> = r["history"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|h| {
                let mut h = h.clone();
                if h.get("flags")
                    .and_then(Value::as_array)
                    .is_some_and(Vec::is_empty)
                    && let Some(m) = h.as_object_mut()
                {
                    m.remove("flags");
                }
                h
            })
            .collect();
        e.insert("history".into(), Value::Array(hist));
        answer.push(e);
    }
    let mut ranked: Vec<Map<String, Value>> = Vec::new();
    for r in &picked {
        let mut e = evidence_row(r, &meta, &mut titles);
        if pin.as_deref() == Some(row_key(r).as_str()) {
            e.insert(page::PIN.into(), json!(true));
        }
        // a linked row (XL-1) shows no `later` or dispute: those rows stay direct rows of their own
        let linked = !s(r, xlink::LINK_KEY).is_empty();
        if let Some(l) = later.get(&row_key(r)).filter(|_| !linked) {
            e.insert(
                "later".into(),
                Value::Array(
                    l.iter()
                        .map(|x| {
                            let mut v = evidence_row(x, &meta, &mut titles);
                            // NS-1: a newer state of the row's object, from another document
                            if s(x, "relation") == newer::RELATION {
                                v.insert("relation".into(), json!(newer::RELATION));
                            } else if s(x, "relation") == siblings::OTHER_ITEM {
                                // SM-1 / SM-2: another item's row (a sibling ticket's), not this row's later state
                                v.insert("relation".into(), json!(siblings::OTHER_ITEM));
                            } else if s(x, "relation") == newer::LATER_ON {
                                // NS-4: a later row on the object that does not show the open row's issue
                                v.insert("relation".into(), json!(newer::LATER_ON));
                                v.insert("object".into(), json!(s(x, "object")));
                            }
                            Value::Object(v)
                        })
                        .collect(),
                ),
            );
        } else if let Some(l) = disputed.get(&row_key(r)).filter(|_| !linked) {
            e.insert(
                "later".into(),
                Value::Array(
                    l.iter()
                        .map(|x| {
                            let mut v = evidence_row(x, &meta, &mut titles);
                            v.insert("relation".into(), json!("disputes"));
                            Value::Object(v)
                        })
                        .collect(),
                ),
            );
        }
        ranked.push(e);
    }
    fill_titles(&run, &mut titles);
    fill_dates(&run, &mut answer, &mut ranked);
    let asked = req.get("limit").and_then(Value::as_u64);
    // the question is echoed in the head line and in the index, and the page object carries the cursor (RC-19)
    let fixed = 2 * full.len() + 120;
    let budget = page::PAGE_BYTES.saturating_sub(fixed);
    // XL-3: the linked rows go right after the rows the first page holds without them (so they displace no direct row, on the
    // first page or on any later one); the first page's row limit grows by them and its byte limit by `BYTES_PER_LINKED_ROW` each.
    // The linked rows that do not fit on the first page are left out (all of them when the page with them would hold fewer direct
    // rows). Every page of a recall computes the same order, so its cursor stays valid.
    let mut first_cap = first_rows;
    let mut linked_n = linked_n;
    if linked_n > 0 {
        let (linked, mut direct): (Vec<_>, Vec<_>) = ranked
            .into_iter()
            .partition(|e| e.contains_key(xlink::LINK_KEY) || e.contains_key(cell::CELL_KEY));
        let k0 = page::build(&answer, &direct, first_rows, &titles, budget)
            .taken
            .min(direct.len());
        let tail = direct.split_off(k0);
        let mut with = direct.clone();
        with.extend(linked.iter().cloned());
        let room = budget + linked.len() * xlink::BYTES_PER_LINKED_ROW;
        let fit = page::build(&answer, &with, k0 + linked.len(), &titles, room).taken;
        linked_n = if fit >= k0 {
            (fit - k0).min(linked.len())
        } else {
            0
        };
        first_cap = k0 + linked_n;
        direct.extend(linked.into_iter().take(linked_n));
        direct.extend(tail);
        ranked = direct;
    }
    let offset = offset.min(ranked.len());
    let (head, rows_cap, bytes): (&[Map<String, Value>], usize, usize) = if offset == 0 {
        (
            &answer,
            first_cap,
            budget + linked_n * xlink::BYTES_PER_LINKED_ROW,
        )
    } else {
        (&[], limit, budget)
    };
    let mut built = page::build(head, &ranked[offset..], rows_cap, &titles, bytes);
    page::unmark(&mut built);
    let next = offset + built.taken;
    let remaining = ranked.len() - next;
    let mut pg = json!({"rows": built.rows, "limit": limit_used, "more": remaining > 0, "cut": cut});
    if page_no > 1 {
        pg["number"] = json!(page_no);
    }
    if remaining > 0 {
        pg["remaining"] = json!(remaining);
        pg["next_cursor"] = json!(format!("p{}.{next}.{fp}", page_no + 1));
    }
    let mut out = json!({
        "question": full,
        "as_of": as_of,
        "page": pg,
        "answer": built.answer,
        "groups": built.groups,
    });
    if !built.also.is_empty() {
        out["also"] = Value::Array(built.also);
    }
    if let Some(n) = asked.filter(|n| usize::try_from(*n).ok() != Some(limit_used)) {
        out["page"]["asked"] = json!(n);
    }
    // G1P-1: the person / topic block of page 1 (`policies.recall.relational_block`; a backend with the switch off answers null and
    // the page is unchanged). Like `recall.sections` it goes through `run.api.call`, not `Run::call`: it is asked once, after every
    // search, so it is not counted toward the read budget and not listed in `debug.queries` (routing it through `Run::call` would
    // change `debug.calls`).
    if offset == 0 {
        let docs: Vec<&str> = built.groups.iter().map(|g| s(g, "doc_id")).collect();
        let r = run.api.call(
            relational::RELATIONAL_OP,
            &json!({"question": full, "as_of": as_of, "page": docs}),
        );
        if let Some(t) = r
            .ok()
            .as_ref()
            .and_then(|v| v.get("text"))
            .and_then(Value::as_str)
            .filter(|t| !t.is_empty())
        {
            out[relational::KEY] = json!(t);
        }
    }
    if req.get("debug").and_then(Value::as_bool).unwrap_or(false) {
        let intent_names: Vec<&str> = [
            (intent.owner, "owner"),
            (intent.date, "date"),
            (intent.status, "status"),
            (intent.decide, "decision"),
            (intent.asks, "asks"),
        ]
        .into_iter()
        .filter(|(on, _)| *on)
        .map(|(_, n)| n)
        .collect();
        out["debug"] = json!({
            "terms": terms.iter().map(|(w, _)| w.as_str()).collect::<Vec<_>>(),
            "expansions": expansions.iter().map(|(a, w)| json!({"acronym": a, "expansion": w.join(" ")})).collect::<Vec<_>>(),
            "intent": intent_names,
            "entities": entities.iter().map(|e| json!({"entity_id": s(e, "entity_id"), "name": s(e, "name")})).collect::<Vec<_>>(),
            "slots": slot_notes,
            "anchor": anchor.iter().map(|(d, day)| json!({"doc_id": d, "date": day})).collect::<Vec<_>>(),
            "people": person_notes,
            "dropped_by_bytes": built.dropped,
            "dated": dated_ids,
            "calls": run.calls.len(),
            "queries": run.calls,
            "ms": started.elapsed().as_millis(),
        });
        if unframed.is_some() {
            out["debug"]["read_as"] = json!(question);
        }
        if recent_person {
            out["debug"]["person_only"] = json!(true);
        }
    }
    Ok(out)
}

/// CN-1: the field of a row a conversation neighbour gave (`conversation`), the document whose conversation it continues.
pub(crate) const CONTEXT_KEY: &str = "conversation";

/// What a reader of the page is told once (RC-14). hint-b SIF-3: only what the MCP instructions and the `tks_recall` description do not
/// already say (the markers' meaning and AQ-2's step), 293 bytes.
const HINT: &str = "Newest row on an item = its current state ([closed by ...], [updated by ...], [newer state in ...], `later`; `later on <object>` = other news of that object). A part of the question no row answers: call tks_recall with that part alone. Then read the top documents in full, the newest included.";
/// OI-1 (debt10-fix, debt-pass10 OTHER-ITEM): [`HINT`] on a page that shows an `other item:` line (SM-1 / SM-2): its marker list
/// says what that line is. The clause is not counted in the page budget ([`HINT_COUNTED`]): like NS-1's newer rows it never moves
/// a row to the next page, and a page without such a line is unchanged.
const HINT_OTHER_ITEM: &str = "Newest row on an item = its current state ([closed by ...], [updated by ...], [newer state in ...], `later`; `later on <object>` = other news of that object; `other item:` = another item's row). A part of the question no row answers: call tks_recall with that part alone. Then read the top documents in full, the newest included.";

/// hint-b SIF-3: the page budget counts the whole hint (HINT-98's base hint and NS-1's edits are gone): the hint's bytes take the
/// place of rows, so a shorter hint leaves room for rows.
const HINT_COUNTED: usize = HINT.len();

/// The date and title of the documents of the picked rows that a row does not carry: a search row knows its document; a history or
/// ask row's document is looked up (`documents.get`, metadata only).
fn doc_meta(run: &mut Run<'_>, rows: &[&Value]) -> Meta {
    let mut meta: Meta = HashMap::new();
    let mut known: HashSet<String> = HashSet::new();
    for r in rows {
        if r.get("flags").is_some_and(Value::is_array)
            && matches!(
                s(r, "kind"),
                "fact" | "staged" | "commitment" | "document" | "passage"
            )
        {
            known.insert(s(r, "doc_id").to_string());
        }
    }
    for r in rows {
        let d = s(r, "doc_id");
        if d.is_empty() || known.contains(d) {
            continue;
        }
        known.insert(d.to_string());
        let g = run.call("documents.get", json!({"doc_id": d}));
        let f = |k: &str| {
            g.pointer(&format!("/document/{k}"))
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string()
        };
        meta.insert(d.to_string(), (f("date"), f("title")));
    }
    meta
}

/// doc id -> (date, title) of the documents looked up for rows that carry neither (term rows)
type Meta = HashMap<String, (String, String)>;
/// rec id -> the section label of a meeting row (MS-1)
type Secs = HashMap<String, String>;

/// MS-1: the row key of a section label.
pub const SECTION_KEY: &str = "section";

/// MS-1: the stored section labels of the commitment and ask rows of a page (`recall.sections`; a backend without it answers an
/// error and the page has none). Not counted as a call of the recall: it reads one file, after every search.
fn sections_of(run: &Run<'_>, rows: &[&Value]) -> Secs {
    let mut ids: Vec<&str> = rows
        .iter()
        .filter(|r| matches!(s(r, "kind"), "commitment" | "ask"))
        .map(|r| s(r, "id"))
        .filter(|i| !i.is_empty())
        .collect();
    ids.sort_unstable();
    ids.dedup();
    if ids.is_empty() {
        return Secs::new();
    }
    run.api
        .call(SECTIONS_OP, &json!({"ids": ids}))
        .ok()
        .and_then(|v| v.get("sections").and_then(Value::as_object).cloned())
        .map(|m| {
            m.into_iter()
                .filter_map(|(k, v)| v.as_str().map(|l| (k, l.to_string())))
                .collect()
        })
        .unwrap_or_default()
}

/// The claim (with its subject) already holds half or more of the label's content words (light stems): the label adds little, and
/// every byte of a page is a row it may not show.
fn restates_label(label: &str, claim: &str, subject: &str) -> bool {
    let l: HashSet<String> = content_words(label).iter().map(|w| stem(w)).collect();
    if l.is_empty() {
        return true;
    }
    let c: HashSet<String> = content_words(&format!("{claim} {subject}"))
        .iter()
        .map(|w| stem(w))
        .collect();
    2 * l.intersection(&c).count() >= l.len()
}

/// A shown label is cut to this many characters (the page is cut by bytes).
const SECTION_MAX: usize = 60;

const QUOTE_MAX: usize = 160;
const TEXT_ROW_MAX: usize = 320;
/// A quote whose content words are this much in its claim says nothing the claim does not.
const RESTATES: f64 = 0.8;

/// Whether `claim` already holds most of `quote`'s content words (light stems).
fn restates(quote: &str, claim: &str) -> bool {
    let q: HashSet<String> = content_words(quote).iter().map(|w| stem(w)).collect();
    if q.is_empty() {
        return true;
    }
    let c: HashSet<String> = content_words(claim).iter().map(|w| stem(w)).collect();
    #[allow(clippy::cast_precision_loss)]
    let share = q.intersection(&c).count() as f64 / q.len() as f64;
    share >= RESTATES
}

/// The day a row is about: its own date (a dated comment or update), else its document's.
fn row_day(r: &Value) -> &str {
    let d = s(r, "date");
    if d.is_empty() { s(r, "doc_date") } else { d }
}

/// One evidence row: the claim, its date, owner, status, due date and a short quote, with the document's title once in `docs`.
fn evidence_row(r: &Value, both: &(Meta, Secs), docs: &mut Map<String, Value>) -> Map<String, Value> {
    let (meta, secs) = both;
    let mut e = Map::new();
    let doc = s(r, "doc_id").trim_end_matches(".md").to_string();
    e.insert("kind".into(), json!(s(r, "kind")));
    for k in ["view", "record_kind", "term_kind", "id"] {
        if !s(r, k).is_empty() {
            e.insert(k.into(), json!(s(r, k)));
        }
    }
    e.insert("doc_id".into(), json!(doc));
    let looked = meta.get(&doc);
    let date = if s(r, "doc_date").is_empty() {
        looked.map_or("", |m| m.0.as_str())
    } else {
        s(r, "doc_date")
    };
    e.insert("date".into(), json!(date));
    // the row's own day (a ticket comment, a dated update) when it is not the document's
    let own = s(r, "date");
    if !own.is_empty() && own != date && s(r, "kind") != "history" {
        e.insert("event_date".into(), json!(own));
    }
    let text = s(r, "text");
    e.insert("claim".into(), json!(clip(text, TEXT_ROW_MAX)));
    // MS-1: the section a meeting row stands in, when the claim does not already say it
    if let Some(l) = secs.get(s(r, "id"))
        && !restates_label(l, text, s(r, "subject"))
    {
        e.insert(SECTION_KEY.into(), json!(clip(l, SECTION_MAX)));
    }
    for k in [
        "subject",
        "predicate",
        "object",
        "status",
        "due",
        "asked_by",
        "role",
        "band",
    ] {
        if let Some(v) = r.get(k).filter(|v| !v.is_null() && v.as_str() != Some("")) {
            e.insert(k.into(), v.clone());
        }
    }
    if let Some(o) = r.get("owner_surface").filter(|v| !v.is_null()) {
        e.insert("owner".into(), o.clone());
    }
    // the quote only when it says what the claim does not (RC-14): most of its content words already in the claim, it is dropped
    let quote = s(r, "quote");
    if !quote.is_empty() && quote != text && !restates(quote, text) {
        e.insert("quote".into(), json!(clip(quote, QUOTE_MAX)));
    }
    if let Some(c) = r
        .get("change")
        .filter(|c| c.as_object().is_some_and(|m| !m.is_empty()))
    {
        e.insert("change".into(), c.clone());
    }
    for (k, v) in r.as_object().into_iter().flatten() {
        if (k.starts_with("clos") || k.starts_with("answered") || k.starts_with("superseded")) && !v.is_null()
        {
            e.insert(k.clone(), v.clone());
        }
    }
    let flags: Vec<Value> = r
        .get("flags")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    if !flags.is_empty() {
        e.insert("flags".into(), Value::Array(flags));
    }
    if !s(r, CONTEXT_KEY).is_empty() {
        e.insert(CONTEXT_KEY.into(), json!(s(r, CONTEXT_KEY)));
    }
    if !s(r, cell::CELL_KEY).is_empty() {
        e.insert(cell::CELL_KEY.into(), json!(s(r, cell::CELL_KEY)));
    }
    if r.get(cell::UNCONFIRMED_KEY) == Some(&Value::Bool(true)) {
        e.insert(cell::UNCONFIRMED_KEY.into(), Value::Bool(true));
    }
    if !s(r, xlink::LINK_KEY).is_empty() {
        e.insert(xlink::LINK_KEY.into(), json!(s(r, xlink::LINK_KEY)));
        e.insert(xlink::LINK_ID_KEY.into(), json!(s(r, xlink::LINK_ID_KEY)));
    }
    if !doc.is_empty() {
        let title = if s(r, "doc_title").is_empty() {
            looked.map_or("", |m| m.1.as_str())
        } else {
            s(r, "doc_title")
        };
        // ET-1: a row that gives its document's title replaces the empty title an earlier row of the document left (a newer-state or
        // term row carries none)
        if docs
            .get(&doc)
            .is_none_or(|t| t.as_str().is_none_or(str::is_empty) && !title.is_empty())
        {
            docs.insert(doc, json!(title));
        }
    }
    e
}

/// ET-1: every document of the page has a title. The documents no row gave one (a newer-state, later-on, term or history row
/// carries none, and `documents.get` answers the manifest title only) get the title the document catalogue gives a search row
/// ([`DOC_TITLES_OP`]: the file's `Subject:` / `Title:` header, its first heading or its first line; else the manifest title or the
/// head of the stored revision).
/// Asked once, after every search, through `run.api.call` like `recall.sections`: not counted toward the read budget, not in
/// `debug.queries`. A backend without it answers an error and the titles stay as they are.
fn fill_titles(run: &Run<'_>, titles: &mut Map<String, Value>) {
    let ids: Vec<String> = titles
        .iter()
        .filter(|(_, t)| t.as_str().is_none_or(str::is_empty))
        .map(|(d, _)| d.clone())
        .collect();
    if ids.is_empty() {
        return;
    }
    let Ok(r) = run.api.call(DOC_TITLES_OP, &json!({"ids": ids})) else {
        return;
    };
    for (d, t) in r.get("titles").and_then(Value::as_object).into_iter().flatten() {
        if t.as_str().is_some_and(|t| !t.is_empty()) && titles.contains_key(d) {
            titles.insert(d.clone(), t.clone());
        }
    }
}

/// HD-1: every row (and so every document heading and `also matched` entry) shows its document's date. A row that carries none (a
/// term row, a row whose search hit gave no `doc_date` while another row of its document was known) takes, in this order: the date
/// another row of the same document on the page carries (answer rows, then the ranked rows with their `later` rows, first wins); else
/// the date [`DOC_DATES_OP`] gives the document ([`source::pick_doc_date`]: catalogue, revision anchor, title, first message,
/// revision ingest day). A filled date is marked ([`page::FILLED`]): the page budget counts it as the empty date it was, so filling
/// one never moves a row to another page; the mark is removed before the page is sent ([`page::unmark`]).
fn fill_dates(run: &Run<'_>, answer: &mut [Map<String, Value>], ranked: &mut [Map<String, Value>]) {
    fn each(rows: &mut [Map<String, Value>], f: &mut dyn FnMut(&mut Map<String, Value>)) {
        for r in rows {
            f(r);
            if let Some(Value::Array(l)) = r.get_mut("later") {
                for x in l.iter_mut().filter_map(Value::as_object_mut) {
                    f(x);
                }
            }
        }
    }
    let field = |r: &Map<String, Value>, k: &str| r.get(k).and_then(Value::as_str).unwrap_or("").to_string();
    let mut known: HashMap<String, String> = HashMap::new();
    let mut want: Vec<String> = Vec::new();
    let mut learn = |r: &mut Map<String, Value>| {
        let (doc, date) = (field(r, "doc_id"), field(r, "date"));
        if !doc.is_empty() && !date.is_empty() {
            known.entry(doc).or_insert(date);
        }
    };
    each(answer, &mut learn);
    each(ranked, &mut learn);
    let mut ask = |r: &mut Map<String, Value>| {
        let doc = field(r, "doc_id");
        if !doc.is_empty() && field(r, "date").is_empty() && !known.contains_key(&doc) && !want.contains(&doc)
        {
            want.push(doc);
        }
    };
    each(answer, &mut ask);
    each(ranked, &mut ask);
    if !want.is_empty()
        && let Ok(r) = run.api.call(DOC_DATES_OP, &json!({"ids": want}))
    {
        for (d, v) in r.get("dates").and_then(Value::as_object).into_iter().flatten() {
            if let Some(day) = v.get("date").and_then(Value::as_str).filter(|x| !x.is_empty()) {
                known.entry(d.clone()).or_insert_with(|| day.to_string());
            }
        }
    }
    let mut set = |r: &mut Map<String, Value>| {
        if !field(r, "date").is_empty() || r.get("date").is_none() {
            return;
        }
        if let Some(day) = known.get(&field(r, "doc_id")) {
            r.insert("date".into(), json!(day));
            r.insert(page::FILLED.into(), json!(true));
        }
    };
    each(answer, &mut set);
    each(ranked, &mut set);
}

#[cfg(test)]
mod class_a4;
#[cfg(test)]
mod class_ao;
#[cfg(test)]
mod class_aq;
#[cfg(test)]
mod class_cn;
#[cfg(test)]
mod class_dn;
#[cfg(test)]
mod class_et;
#[cfg(test)]
mod class_g1;
#[cfg(test)]
mod class_hd;
#[cfg(test)]
mod class_hd_order;
#[cfg(test)]
mod class_lr;
#[cfg(test)]
mod class_nm;
#[cfg(test)]
mod class_ns;
#[cfg(test)]
mod class_pl;
#[cfg(test)]
mod class_pr;
#[cfg(test)]
mod class_pw;
#[cfg(test)]
mod class_r4;
#[cfg(test)]
mod class_r5;
#[cfg(test)]
mod class_r6;
#[cfg(test)]
mod class_smt;
#[cfg(test)]
mod class_st;
#[cfg(test)]
mod class_tf;
#[cfg(test)]
mod class_wd;
#[cfg(test)]
mod class_wp10;
#[cfg(test)]
mod class_wp3;
#[cfg(test)]
mod class_xc;
#[cfg(test)]
mod class_xl;
#[cfg(test)]
mod class_xp;
#[cfg(test)]
mod class_xt;
#[cfg(test)]
mod people_fake;
#[cfg(test)]
mod tests;
