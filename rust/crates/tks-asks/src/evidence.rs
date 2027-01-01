//! The store side of the derived ask states (AC-1..AC-3): [`StoreDerive`] reads every stored record once, indexes the finished ones by
//! the identifiers and item words they name, lists the workspace's meeting summaries, and answers [`crate::my_asks::Derive`] for each
//! ask with the rules of [`crate::closure`]. Read-only; the answer of `commitments.asks` is the only thing it changes.

use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap};

use serde_json::{Map, Value, json};
use tks_engine::read::Retriever;
use tks_store::Store;

use crate::addressee::{self, Owner};
use crate::basis;
use crate::chat;
use crate::closure::{self, Ev};
use crate::locate;
use crate::my_asks::{Derive, Derived, Joins};
use crate::precision;
use crate::py::{cslice, strip};
use crate::resolved;
use crate::view::Addressees;

mod chain;
use chain::{AskCtx, DERIVE_CHAIN, MAIN_ASK_CLOSERS};
use tks_core::SortDyn;

/// The kinds whose finished record can show an ask done (a decision or a risk records no completion of an ask).
const DONE_KINDS: [&str; 3] = ["action", "milestone", "event"];
/// At most this many meetings are listed as partial evidence.
const MAX_MEETINGS: usize = 5;
/// The leading characters of a meeting summary that are read for its participants and topic.
const MEETING_HEAD: usize = 2_000;

/// AC-8: a reader's later message is looked for in the same conversation up to this many days after the promise.
const FOLLOWUP_DAYS: i64 = 14;
/// Function words a content-word count leaves out (AF3-5).
/// AF3-5: the words a short acknowledgment is made of besides the function words of tks-dates' `ITEM_FUNCTION_WORDS` (debt7-fix
/// TOPIC-1: one function-word list; these are the courtesy and pronoun words that list does not hold).
const ACK_WORDS: &str = "doing you your yours our ours his her hers its their theirs them they this that these those just also too very than then there here what when where which who whom whose why how all any some each every one ones off out over yes yeah okay thanks thank please";

/// The distinct content words of a text: words of three or more letters or digits that are no function word (AF3-5).
fn content_word_count(text: &str) -> usize {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|w| w.chars().count() >= 3)
        .map(str::to_lowercase)
        .filter(|w| {
            !tks_dates::items::cues::ITEM_FUNCTION_WORDS.contains(&w.as_str())
                && !ACK_WORDS.split(' ').any(|f| f == w)
        })
        .collect::<BTreeSet<_>>()
        .len()
}

/// XC-1 (asks-fix-a3 AF3-1): a message's identity across documents: its timestamp to the second, its author ([`crate::crossdoc::author_key`])
/// and its text with spacing and case folded. debt7-fix IDENT-1: the one key of `same_message` and `copies_of`.
fn message_key(m: &(String, String, String)) -> (String, String, String) {
    (
        cslice(&m.0, 0, 19),
        crate::crossdoc::author_key(&m.1),
        m.2.split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .to_lowercase(),
    )
}

/// AF3-5: a quote of at least this many content words joins two records of different conversations (shorter quotes are said again
/// and again: `thanks, will take a look`).
const QUOTE_JOIN_WORDS: usize = 8;

/// The messages of a document: `(time, author, text)`.
type Messages = Vec<(String, String, String)>;

/// Chat channel -> its documents `(date, doc)`.
type ChannelDocs = HashMap<String, Vec<(String, String)>>;

/// One meeting summary of the workspace: `(doc, date, title, head text)`.
#[derive(Debug, Clone)]
struct Meeting {
    doc: String,
    date: String,
    title: String,
}

/// XC-1: the other documents holding one message.
type Copies = std::rc::Rc<Vec<String>>;

/// debt7-fix COST-A: a dated catalog document: `(day number, date, key, source type)`.
type CatalogDay = (i64, String, String, Option<String>);

/// [`Derive`] over a retriever's store.
#[allow(missing_debug_implementations)] // holds the retriever and the lookup, which print nothing useful
pub struct StoreDerive<'a, 'r> {
    rt: &'a Retriever<'r>,
    adr: &'a Addressees,
    owner: &'a Owner,
    me: BTreeSet<String>,
    as_of: String,
    rows: Vec<Ev>,
    by_id: HashMap<String, usize>,
    by_doc: HashMap<String, Vec<usize>>,
    /// identifier -> finished rows that name it
    ids: HashMap<String, Vec<usize>>,
    /// item word -> finished rows (of [`DONE_KINDS`]) that hold it
    words: HashMap<String, Vec<usize>>,
    /// rows with a due date whose text moves a due date, by item word
    moves: HashMap<String, Vec<usize>>,
    /// AC-6: open actions and milestones by item word (a later open record of the same item says the work is not finished)
    open_words: HashMap<String, Vec<usize>>,
    /// AC-8: chat channel -> its documents `(date, doc)`, read on first use
    channel_docs: RefCell<Option<ChannelDocs>>,
    /// the item words of each row, computed once
    row_words: Vec<BTreeSet<String>>,
    /// every stemmed token of each row's text, quote and subject (the distinctive-word check)
    row_tokens: Vec<BTreeSet<String>>,
    /// the reader's records (any status): a finished one is the reader's own record of the item
    mine: BTreeSet<String>,
    meetings: Vec<Meeting>,
    meeting_text: RefCell<HashMap<String, String>>,
    skip: BTreeSet<String>,
    person: RefCell<HashMap<String, bool>>,
    channels: RefCell<HashMap<String, Option<String>>>,
    msg_ts: RefCell<HashMap<(String, String), Option<String>>>,
    /// XC-1: (document, quote head) -> the other documents holding the same message, read on first use
    copies: RefCell<HashMap<(String, String), Copies>>,
    /// CO-4: message text -> its paragraphs that take an ask back (AP-3), in order; every ask of a channel reads the same messages
    withdrawals: RefCell<HashMap<String, std::rc::Rc<Vec<String>>>>,
    /// XD-1: document -> its identifiers, links and code-like names, read on first use
    xd_strong: RefCell<HashMap<String, std::rc::Rc<BTreeSet<String>>>>,
    /// simp-g-fix G-8: message text (or one of its sentences, or the document subject with it) -> its strong keys; every ask that
    /// shares a thread reads the same later messages
    xd_text_strong: RefCell<HashMap<String, std::rc::Rc<BTreeSet<String>>>>,
    /// debt7-fix COST-A: the catalog's documents as `(day number, date, key, source type)`, sorted, built on first use (`docs_between`)
    catalog_days: std::cell::OnceCell<Vec<CatalogDay>>,
    /// debt7-fix COST-A: each row's `loose_key` of its quote, built on first use (`copies_of`)
    row_loose: std::cell::OnceCell<Vec<String>>,
    /// DP-1: the people of the registry, read on first use
    objects: std::cell::OnceCell<crate::objects::People>,
}

fn s(r: &Map<String, Value>, k: &str) -> Option<String> {
    r.get(k)
        .and_then(Value::as_str)
        .filter(|x| !x.is_empty())
        .map(str::to_string)
}

/// How [`message_holding`] matches a quote's first 40 characters against a message (Q1-4: each caller keeps the variant it had).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum InMessage {
    /// the message text as written (AW-1 `owner_answer`)
    Raw,
    /// the message text stripped like the quote (A6b-4 `handed_off`, XD-1 `xd_ask`)
    Stripped,
}

/// The first message of `msgs` that holds the first 40 characters of the stripped quote, read message by message (a chat document's
/// `Subject:` repeats its first message, so the document head is never searched); `None` for an empty quote.
fn message_holding<'m>(
    msgs: &'m [(String, String, String)],
    quote: &str,
    how: InMessage,
) -> Option<&'m (String, String, String)> {
    let needle = locate::needle(quote, locate::Form::Stripped);
    let holds = |text: &str| locate::locate_needle(text, &needle, locate::Policy::BodyFirst).is_some();
    msgs.iter().find(|m| match how {
        InMessage::Raw => holds(&m.2),
        InMessage::Stripped => holds(strip(&m.2)),
    })
}

impl<'a, 'r> StoreDerive<'a, 'r> {
    /// The other documents `(date, doc)` of the ask's conversation (its channel, by date) on or after the ask's day, at most `days`
    /// later and on or before `as_of` (AC-8 followups, AP-3 withdrawn, AW-1 `owner_answer` since AK-6); none without a channel.
    fn conversation_days(&self, ask: &Ev, start: Option<i64>, days: i64) -> Vec<(String, String)> {
        let Some(c) = self.channel(&ask.doc) else {
            return Vec::new();
        };
        self.docs_of_channel(&c)
            .into_iter()
            .filter(|(d, k)| {
                k != &ask.doc
                    && d.as_str() >= ask.day.as_str()
                    && d.as_str() <= self.as_of.as_str()
                    && matches!((start, crate::my_asks::day_number(d)), (Some(a), Some(n)) if n - a <= days)
            })
            .collect()
    }

    /// Read the store's records and the workspace's meeting list. `mine`: the rec ids of the reader's records (`commitments.query
    /// for_person` rows of every status); `me`: the reader's entity ids.
    #[allow(clippy::too_many_lines)] // one pass over the records, then the meeting list
    pub fn new(
        rt: &'a Retriever<'r>,
        adr: &'a Addressees,
        owner: &'a Owner,
        me: BTreeSet<String>,
        mine: BTreeSet<String>,
        as_of: &str,
    ) -> Option<Self> {
        let store: &dyn Store = rt.store;
        let found = store
            .query(
                "SELECT rec_id, kind, status, text, quote, owner_entity_id, owner_surface, stated_by, stated_at, observed_at, \
                 source_doc, due, due_end, due_raw, subject_surface FROM commitments WHERE kind IN ('action', 'milestone', 'event') \
                 ORDER BY rec_id",
                &[],
            )
            .ok()?;
        let mut skip: BTreeSet<String> = BTreeSet::new();
        for f in &owner.forms {
            for w in tks_search::tokens::tokenize(f) {
                skip.insert(tks_search::tokens::stem(&w));
                skip.insert(w);
            }
        }
        let mut me_ = Self {
            rt,
            adr,
            owner,
            me,
            as_of: as_of.to_string(),
            rows: Vec::with_capacity(found.len()),
            by_id: HashMap::new(),
            by_doc: HashMap::new(),
            ids: HashMap::new(),
            words: HashMap::new(),
            moves: HashMap::new(),
            open_words: HashMap::new(),
            channel_docs: RefCell::new(None),
            row_words: Vec::with_capacity(found.len()),
            row_tokens: Vec::with_capacity(found.len()),
            mine,
            meetings: Vec::new(),
            meeting_text: RefCell::new(HashMap::new()),
            skip,
            person: RefCell::new(HashMap::new()),
            channels: RefCell::new(HashMap::new()),
            withdrawals: RefCell::new(HashMap::new()),
            xd_strong: RefCell::new(HashMap::new()),
            xd_text_strong: RefCell::new(HashMap::new()),
            objects: std::cell::OnceCell::new(),
            catalog_days: std::cell::OnceCell::new(),
            row_loose: std::cell::OnceCell::new(),
            msg_ts: RefCell::new(HashMap::new()),
            copies: RefCell::new(HashMap::new()),
        };
        for r in &found {
            let day = tks_dates::record_day(s(r, "stated_at").as_deref(), s(r, "observed_at").as_deref())
                .unwrap_or_default();
            let ev = Ev {
                rec_id: s(r, "rec_id").unwrap_or_default(),
                kind: s(r, "kind").unwrap_or_default(),
                status: s(r, "status").unwrap_or_default(),
                text: s(r, "text").unwrap_or_default(),
                quote: s(r, "quote").unwrap_or_default(),
                owner_eid: s(r, "owner_entity_id"),
                owner_surface: s(r, "owner_surface"),
                stated_by: s(r, "stated_by"),
                day,
                doc: crate::view::row_doc(r),
                due: s(r, "due"),
                due_end: s(r, "due_end"),
                due_raw: s(r, "due_raw"),
                subject: s(r, "subject_surface"),
            };
            let i = me_.rows.len();
            let words = me_.words_of(&closure::item_part(&ev.text));
            me_.by_id.insert(ev.rec_id.clone(), i);
            me_.by_doc.entry(ev.doc.clone()).or_default().push(i);
            if ev.status == "done" && DONE_KINDS.contains(&ev.kind.as_str()) {
                let done_text = format!("{} {}", ev.text, ev.quote);
                // a finished action or milestone is finished by its own status; an event only when it says so in a finished clause
                if ev.kind != "event" || closure::says_completed(&done_text) {
                    for id in closure::ids_in(&done_text) {
                        me_.ids.entry(id).or_default().push(i);
                    }
                    for w in &words {
                        me_.words.entry(w.clone()).or_default().push(i);
                    }
                }
            }
            if ev.kind != "event" && addressee::is_open(Some(&ev.status)) {
                for w in &words {
                    me_.open_words.entry(w.clone()).or_default().push(i);
                }
            }
            if ev.due.is_some() && closure::moves_due(&format!("{}. {}", ev.quote, ev.text)) {
                for w in &words {
                    me_.moves.entry(w.clone()).or_default().push(i);
                }
            }
            me_.row_words.push(words);
            me_.row_tokens
                .push(tks_search::tokens::stems(&ev.all_text()).into_iter().collect());
            me_.rows.push(ev);
        }
        for key in rt.catalog.keys() {
            let it = rt.catalog.item(&key, false);
            if !chat::is_meeting(it.get("source_type").and_then(Value::as_str)) {
                continue;
            }
            let Some(date) = it.get("date").and_then(Value::as_str) else {
                continue;
            };
            me_.meetings.push(Meeting {
                doc: key.clone(),
                date: cslice(date, 0, 10),
                title: it.get("title").and_then(Value::as_str).unwrap_or("").to_string(),
            });
        }
        me_.meetings
            .sort_by_dyn(|a, b| a.date.cmp(&b.date).then(a.doc.cmp(&b.doc)));
        Some(me_)
    }

    fn words_of(&self, text: &str) -> BTreeSet<String> {
        closure::item_words(text, &|w| self.skip.contains(w))
    }

    /// The stems of the capitalised words of a text that name a person of the registry (who asked or who is involved is no part of
    /// what the item is).
    fn person_stems(&self, text: &str) -> BTreeSet<String> {
        let words: Vec<&str> = text
            .split(|c: char| !(c.is_alphanumeric() || c == '\'' || c == '-'))
            .map(|w| w.trim_end_matches("'s"))
            .filter(|w| !w.is_empty())
            .collect();
        let cap = |w: &str| w.chars().next().is_some_and(char::is_uppercase) && w.chars().count() >= 2;
        let mut out = BTreeSet::new();
        let mut k = 0;
        while k < words.len() {
            if !cap(words[k]) {
                k += 1;
                continue;
            }
            let mut e = k;
            while e < words.len() && e < k + 3 && cap(words[e]) {
                e += 1;
            }
            // the longest run of capitalised words from k that names a person, else each word alone
            let hit = (k + 1..=e)
                .rev()
                .find(|&end| self.is_person(&words[k..end].join(" ")));
            let end = hit.unwrap_or(k + 1);
            if hit.is_some() {
                for w in &words[k..end] {
                    for t in tks_search::tokens::tokenize(w) {
                        out.insert(tks_search::tokens::stem(&t));
                    }
                }
            }
            k = end;
        }
        out
    }

    /// The text without the reader's own names, for the sibling test: the reader as the one who did it is no slot of what was done
    /// (another person's name is: `get A access` and `get B access` are two items).
    fn without_reader(&self, text: &str) -> String {
        text.split_whitespace()
            .filter(|w| {
                let t = tks_search::tokens::tokenize(w);
                t.is_empty() || !t.iter().all(|x| self.skip.contains(x))
            })
            .collect::<Vec<_>>()
            .join(" ")
    }

    /// Siblings of one template ([`closure::template_siblings`]) once who asks whom and the reader's names are left out.
    fn siblings(&self, a: &str, b: &str) -> bool {
        closure::template_siblings(
            &self.without_reader(&closure::item_part(a)),
            &self.without_reader(&closure::item_part(b)),
        )
    }

    /// `(item words, required words)` of an ask's text: its [`closure::item_words`] without the people it names, and the words a record
    /// of the same item must also hold: its distinctive words ([`closure::distinctive`]) that are item words (no person, no short word).
    fn item_of(&self, text: &str) -> (BTreeSet<String>, BTreeSet<String>) {
        let text = &closure::item_part(text);
        let people = self.person_stems(text);
        let aw: BTreeSet<String> = self.words_of(text).difference(&people).cloned().collect();
        let req: BTreeSet<String> = closure::distinctive(text, &|w| self.skip.contains(&w.to_lowercase()))
            .intersection(&aw)
            .cloned()
            .collect();
        (aw, req)
    }

    fn is_reader(&self, eid: Option<&str>, surface: Option<&str>) -> bool {
        eid.is_some_and(|e| self.me.contains(e))
            || self.owner.names(surface)
            || surface.is_some_and(|x| self.owner.names_in(x))
    }

    /// Is `surface` a person of the registry other than the reader?
    fn is_person(&self, surface: &str) -> bool {
        if let Some(v) = self.person.borrow().get(surface) {
            return *v;
        }
        let v = self
            .rt
            .resolve(surface, false, false)
            .first()
            .and_then(|t| self.rt.store.entity_type(&t.entity_id).ok().flatten())
            .is_some_and(|t| t.eq_ignore_ascii_case("person"));
        self.person.borrow_mut().insert(surface.to_string(), v);
        v
    }

    /// The conversation a document continues (its `Channel:` header: a chat channel or a direct message, written one document per
    /// day), `None` for a document without one.
    fn channel(&self, doc: &str) -> Option<String> {
        if let Some(v) = self.channels.borrow().get(doc) {
            return v.clone();
        }
        let v = self
            .adr
            .with_body(doc, |b| {
                // OA-5: the source key's channel id; the `Channel:` header only when there is no key and it names someone (a bare
                // `DM` / `Group DM` header is shared by the DMs of different people)
                crate::direct::conversation_id(b)
                    .map(|c| format!("id:{c}"))
                    .or_else(|| {
                        b.lines()
                            .take(12)
                            .take_while(|l| !l.trim().is_empty())
                            .find_map(|l| l.strip_prefix("Channel:").map(|c| c.trim().to_lowercase()))
                            .filter(|c| c != "dm" && c != "group dm")
                    })
            })
            .flatten()
            .filter(|c| !c.is_empty());
        self.channels.borrow_mut().insert(doc.to_string(), v.clone());
        v
    }

    /// Two documents of one conversation (AC-1b): the same channel, so a later day's record of the same item may say it in fewer
    /// shared words.
    fn same_conversation(&self, a: &str, b: &str) -> bool {
        self.channel(a)
            .is_some_and(|x| self.channel(b).as_ref() == Some(&x))
    }

    /// The timestamp of the message of a thread document that holds the quote (`None` outside a thread).
    fn ts(&self, doc: &str, quote: &str) -> Option<String> {
        let k = (doc.to_string(), cslice(quote, 0, 60));
        if let Some(v) = self.msg_ts.borrow().get(&k) {
            return v.clone();
        }
        let v = self.adr.message_ts(doc, quote);
        self.msg_ts.borrow_mut().insert(k, v.clone());
        v
    }

    /// Was `cand` stated after `ask`? A later day, or on the same day a later message of the same thread; a record of the same
    /// document without messages is never later (a meeting's record of the same item describes the same moment).
    fn later(&self, ask: &Ev, cand: &Ev) -> bool {
        if cand.doc == ask.doc {
            return match (self.ts(&ask.doc, &ask.quote), self.ts(&cand.doc, &cand.quote)) {
                (Some(a), Some(c)) => c > a,
                _ => false,
            };
        }
        !cand.day.is_empty() && cand.day >= ask.day && cand.day <= self.as_of
    }

    /// RX-6: the ask's owner is a person other than the reader: a person of the registry (by entity id or owner surface), or an owner
    /// surface written as a person's `Last, First` (the form a pull writes message authors in).
    fn owned_by_other(&self, ask: &Ev) -> bool {
        if self.is_reader(ask.owner_eid.as_deref(), ask.owner_surface.as_deref()) {
            return false;
        }
        let people = self.registry_people();
        [ask.owner_eid.as_deref(), ask.owner_surface.as_deref()]
            .into_iter()
            .flatten()
            .any(|x| !people.named_in(x).is_empty() || last_first(x))
    }

    /// RX-1: the finished record reports an ask ([`closure::ask_reporter`]) that is not this one: by someone who is not the ask's asker
    /// (who wrote the ask's message, who it was stated by, or the asker its own text reports), or, by the same or an unknown asker
    /// (a meeting's action item, a status digest), one that does not name the ask's subject (the same person's other request). A report
    /// of the same ask told again (`Dana asked Lee to share the cost breakdown` for `the cost breakdown` asked of Lee) may close it.
    fn reports_other_ask(&self, ask: &Ev, c: &Ev, ad: &BTreeSet<String>) -> bool {
        let Some(who) = closure::ask_reporter(&c.text) else {
            return false;
        };
        let people = self.registry_people();
        // the names of each side: the record's asker and who said it; the ask's author, who it was stated by and the asker its text
        // reports
        let author = message_holding(&self.adr.messages(&ask.doc), &ask.quote, InMessage::Stripped)
            .map(|m| m.1.clone());
        let theirs = [Some(who), c.stated_by.clone()];
        let ours = [author, ask.stated_by.clone(), closure::ask_reporter(&ask.text)];
        let ids = |v: &[Option<String>]| -> BTreeSet<String> {
            v.iter().flatten().flat_map(|x| people.named_in(x)).collect()
        };
        let words = |v: &[Option<String>]| -> BTreeSet<String> {
            v.iter().flatten().flat_map(|x| name_words(x)).collect()
        };
        let (our_ids, our_words) = (ids(&ours), words(&ours));
        let other_asker = !(our_ids.is_empty() && our_words.is_empty())
            && ids(&theirs).is_disjoint(&our_ids)
            && words(&theirs).is_disjoint(&our_words);
        // the same or an unknown asker: the report is this ask only when it names the ask's subject (an ask with no subject: its
        // distinctive words, which the same-item test requires; an ask with neither has nothing a report could name)
        let names_it = if self.has_subject(ask) {
            self.names_subject(ask, c)
        } else {
            !ad.is_empty()
        };
        other_asker || !names_it
    }

    /// The record names a subject with words (`subject_surface`).
    fn has_subject(&self, e: &Ev) -> bool {
        e.subject.as_deref().is_some_and(|x| !self.words_of(x).is_empty())
    }

    /// RX-1 / RX-2: `other` names `e`'s subject in full (every item word of it in `other`'s text, quote or subject).
    /// ax3 SI-1: and every short word of the subject's name (under four characters, not a number: `org ops meeting`, `Q3 plan`,
    /// `QA signoff`), which the item words leave out: without them a subject is reduced to its head noun (`meeting`), which any other
    /// meeting's record names.
    fn names_subject(&self, e: &Ev, other: &Ev) -> bool {
        e.subject.as_deref().is_some_and(|sub| {
            let w = self.words_of(sub);
            if w.is_empty() || !w.is_subset(&self.words_of(&other.all_text())) {
                return false;
            }
            let short: BTreeSet<String> = tks_search::tokens::tokenize(sub)
                .into_iter()
                .filter(|t| t.chars().count() < 4 && t.chars().any(char::is_alphabetic))
                .map(|t| tks_search::tokens::stem(&t))
                .filter(|t| !self.skip.contains(t))
                .collect();
            short.is_empty()
                || short.is_subset(
                    &tks_search::tokens::stems(&other.all_text())
                        .into_iter()
                        .collect::<BTreeSet<String>>(),
                )
        })
    }

    /// RX-2: a finished record of the same-item test shares something with the ask besides its words: the same conversation (the
    /// ask's document, its channel, a copy of its message), a person of the registry other than the reader (named in the text, the
    /// quote, the owner or who said it), or an object (an identifier, account or region both name; the subject one of them names in
    /// full in the other's words; for an ask with no subject, its distinctive words `ad`). Two records of two conversations that share
    /// only vocabulary (`provide`, a project name) and not the ask's subject are two items.
    fn shares_context(&self, ask: &Ev, c: &Ev, ad: &BTreeSet<String>) -> bool {
        if c.doc == ask.doc
            || self.same_conversation(&ask.doc, &c.doc)
            || self.copies_of(&ask.doc, &ask.quote).contains(&c.doc)
        {
            return true;
        }
        let people = self.registry_people();
        let named = |e: &Ev| -> BTreeSet<String> {
            let mut out = people.named_in(&format!("{} {}", e.text, e.quote));
            for x in [e.owner_surface.as_deref(), e.stated_by.as_deref()]
                .into_iter()
                .flatten()
            {
                out.extend(people.named_in(x));
            }
            out.extend(e.owner_eid.iter().cloned());
            out.retain(|p| !self.me.contains(p));
            out
        };
        if !named(ask).is_disjoint(&named(c)) {
            return true;
        }
        let sa = crate::objects::slots(&ask.all_text(), None, None, people);
        let sc = crate::objects::slots(&c.all_text(), None, None, people);
        if !sa.ids.is_disjoint(&sc.ids) || sa.share_shape(&sc) {
            return true;
        }
        // an ask that names no subject has its distinctive words for its object (the same-item test already holds them all)
        self.names_subject(ask, c) || self.names_subject(c, ask) || (!self.has_subject(ask) && !ad.is_empty())
    }

    /// The finished record is the reader's or the asked person's: the reader's own record, the same owner, or a reply in the ask's
    /// thread.
    fn same_party(&self, ask: &Ev, cand: &Ev) -> bool {
        if self.mine.contains(&cand.rec_id)
            || self.is_reader(cand.owner_eid.as_deref(), cand.owner_surface.as_deref())
        {
            // RX-6: an ask another person owns (the reader waits on them) is never finished by the reader's own record
            return !self.owned_by_other(ask);
        }
        if let (Some(a), Some(c)) = (&ask.owner_eid, &cand.owner_eid) {
            return a == c;
        }
        cand.doc == ask.doc
            || cand
                .stated_by
                .as_deref()
                .is_some_and(|b| self.owner.names(Some(b)))
    }

    fn ask_ev(&self, head: &Map<String, Value>) -> Ev {
        let rid = head.get("rec_id").and_then(Value::as_str).unwrap_or("");
        if let Some(&i) = self.by_id.get(rid) {
            return self.rows[i].clone();
        }
        Ev {
            rec_id: rid.to_string(),
            kind: s(head, "kind").unwrap_or_default(),
            status: s(head, "status").unwrap_or_default(),
            text: s(head, "text").unwrap_or_default(),
            quote: s(head, "quote").unwrap_or_default(),
            day: s(head, "observed_at")
                .map(|d| cslice(&d, 0, 10))
                .unwrap_or_default(),
            doc: head["source"]["doc_id"].as_str().unwrap_or("").to_string(),
            ..Ev::default()
        }
    }

    /// AC-2: why the ask is not the reader's own, if it is not.
    fn involves(&self, ask: &Ev, head: &Map<String, Value>) -> Option<Value> {
        let reader_owner = self.is_reader(ask.owner_eid.as_deref(), ask.owner_surface.as_deref());
        let singled = self.owner.mentioned(Some(&ask.quote))
            || reader_is_subject(self.owner, &ask.text)
            || reader_is_subject(self.owner, &ask.quote);
        let ev = |reason: &str, owner: Option<&str>| json!({"reason": reason, "owner": owner, "doc_id": ask.doc, "rec_id": ask.rec_id});
        // the source's own words (the quote), not the extraction's text: a summary line glued to the next owner line reads `owner TBD`
        // in an extracted text whose source names the owner (measured on the full-review holdout)
        if ask.owner_surface.as_deref().is_some_and(closure::no_owner) || closure::says_no_owner(&ask.quote) {
            return Some(ev(basis::NO_OWNER, None));
        }
        // AK-10: a list mail's announcement whose only ask is to read it or to reach out with questions informs the reader
        if ask.due.is_none()
            && closure::read_or_questions_only(&ask.text, &ask.quote)
            && self
                .message_of(&ask.doc, &ask.quote)
                .is_some_and(|m| closure::to_group(&m.2))
        {
            return Some(ev(basis::BROADCAST, None));
        }
        // AC-7: another person's suggestion or proposal is no ask of the reader unless it directs them (RAS-2)
        if let Some(who) = self.suggestion(ask, head) {
            return Some(
                json!({"reason": basis::SUGGESTION, "owner": who, "doc_id": ask.doc, "rec_id": ask.rec_id}),
            );
        }
        if reader_owner || singled {
            return None;
        }
        if closure::universal_ask(&ask.quote) || closure::universal_ask(&ask.text) {
            return Some(ev(basis::GROUP, None));
        }
        let other =
            ask.owner_eid.is_some() || ask.owner_surface.as_deref().is_some_and(|o| self.is_person(o));
        if other
            && (self.owner.counterpart_in(Some(&ask.quote)) || self.owner.counterpart_in(Some(&ask.text)))
        {
            return Some(ev(basis::COUNTERPART, ask.owner_surface.as_deref()));
        }
        None
    }

    /// AC-7: who proposed it, when the ask is another person's suggestion or proposal that does not direct the reader: the record's text
    /// reports a suggestion of a named person other than the reader (`<Name> suggests ...`), or the source's words propose (`it might
    /// be good to`, `we could`) and were not said by the reader. A quote that directs the reader (`can you`, `please`, an imperative to
    /// them: RAS-2) stays an ask.
    fn suggestion(&self, ask: &Ev, head: &Map<String, Value>) -> Option<String> {
        let is_me = |x: &str| self.owner.names(Some(x)) || self.owner.names_in(x);
        if addressee::directs_reader(Some(&ask.quote))
            || closure::asked_frame(&ask.text)
            || crate::my_asks::asked_of(&Value::Object(head.clone()), &is_me)
        {
            return None;
        }
        if let Some(who) = chat::suggester(&ask.text)
            && !self.owner.names(Some(&who))
            && !self.owner.names_in(&who)
        {
            return Some(who);
        }
        if !chat::proposes(&ask.quote) {
            return None;
        }
        let by = ask.stated_by.as_deref().filter(|b| !b.is_empty())?;
        if self.owner.names(Some(by)) || self.owner.names_in(by) {
            return None;
        }
        // the message that holds the quote, when the document has messages, decides who said it
        if let Some(m) = self.message_of(&ask.doc, &ask.quote)
            && (self.owner.names(Some(&m.1)) || self.owner.in_recipients(std::slice::from_ref(&m.1)))
        {
            return None;
        }
        Some(by.to_string())
    }

    /// `(timestamp, author, text)` of the message of a document that holds a quote.
    fn message_of(&self, doc: &str, quote: &str) -> Option<(String, String, String)> {
        let ts = self.ts(doc, quote)?;
        self.adr.messages(doc).into_iter().find(|m| m.0 == ts)
    }

    /// XC-1 message identity: the message holding `qa` in `da` and the one holding `qb` in `db` are one message posted in two
    /// documents (a cross-post, a forward into a second channel): the same author, the same timestamp to the second, the same text
    /// (case and spacing folded).
    fn same_message(&self, da: &str, qa: &str, db: &str, qb: &str) -> bool {
        if da == db {
            return false;
        }
        let (Some(a), Some(b)) = (self.message_of(da, qa), self.message_of(db, qb)) else {
            return false;
        };
        message_key(&a) == message_key(&b)
    }

    /// XC-1: the other documents (chats, mails and tickets, from the message's day for [`CLOSE_DAYS`]) that hold the message holding `quote`
    /// in `doc`: the same author, the same timestamp to the second and the same text (a cross-post, a forward into a second
    /// channel). Closure (AC-1's same-conversation test), AC-8 follow-ups, AR-3, SID-2 and XC-3 read the later messages of every copy.
    fn copies_of(&self, doc: &str, quote: &str) -> Copies {
        let key = (doc.to_string(), cslice(quote, 0, 60));
        if let Some(v) = self.copies.borrow().get(&key) {
            return std::rc::Rc::clone(v);
        }
        let mut out: Vec<String> = Vec::new();
        if let Some(m) = self.message_of(doc, quote) {
            let mk = message_key(&m);
            let keep =
                |st: Option<&str>| chat::is_chat(st) || addressee::is_mail(st) || addressee::is_ticket(st);
            let lk = tks_textnorm::loose_key(quote, false);
            let loose = self.row_loose.get_or_init(|| {
                self.rows
                    .iter()
                    .map(|r| tks_textnorm::loose_key(&r.quote, false))
                    .collect()
            });
            for (_, k) in self.docs_between(&cslice(&m.0, 0, 10), &keep) {
                // a copy that holds a record of the same quote is that record's own (A6b-5 reads its thread)
                let rowed = self
                    .by_doc
                    .get(&k)
                    .is_some_and(|v| v.iter().any(|&i| loose[i] == lk));
                if k != doc && !rowed && self.adr.messages(&k).iter().any(|x| message_key(x) == mk) {
                    out.push(k);
                }
            }
        }
        let v = std::rc::Rc::new(out);
        self.copies.borrow_mut().insert(key, std::rc::Rc::clone(&v));
        v
    }

    /// Is a message author the reader?
    fn reader_wrote(&self, author: &str) -> bool {
        self.owner.names(Some(author)) || self.owner.in_recipients(&[author.to_string()])
    }

    /// The chat documents of one channel, `(date, doc)` by date.
    fn docs_of_channel(&self, channel: &str) -> Vec<(String, String)> {
        if self.channel_docs.borrow().is_none() {
            let mut m: HashMap<String, Vec<(String, String)>> = HashMap::new();
            for key in self.rt.catalog.keys() {
                let it = self.rt.catalog.item(&key, false);
                if !chat::is_chat(it.get("source_type").and_then(Value::as_str)) {
                    continue;
                }
                let date = it.get("date").and_then(Value::as_str).map(|d| cslice(d, 0, 10));
                if let (Some(c), Some(d)) = (self.channel(&key), date) {
                    m.entry(c).or_default().push((d, key.clone()));
                }
            }
            for v in m.values_mut() {
                v.sort_dyn();
            }
            *self.channel_docs.borrow_mut() = Some(m);
        }
        self.channel_docs
            .borrow()
            .as_ref()
            .and_then(|m| m.get(channel).cloned())
            .unwrap_or_default()
    }

    /// AC-8: the reader's later message in the same chat conversation (the rest of the ask's document, then the channel's later
    /// documents for [`FOLLOWUP_DAYS`]) that is about the same item, with the AC-1 guards: two shared item words, every distinctive
    /// word, no template sibling. A message that reports the work finished closes it `done`; any other `answered`.
    ///
    /// RX-3: the reader's own action that the reader stated and nobody asked for ([`Self::own_unasked`]) is not `answered` by the
    /// reader's own later message (a later message that says it is finished still closes it).
    fn followup(&self, cx: &AskCtx) -> Option<Value> {
        let unasked = self.own_unasked(&cx.ev);
        cx.followups(self)
            .iter()
            .find(|f| {
                let st = f.get("state").and_then(Value::as_str);
                st != Some("restated") && !(unasked && st == Some("answered"))
            })
            .cloned()
    }

    /// The source type of a document: the addressee lookup's, else (a copy without records of its own has none there) the catalog
    /// head's. debt7-fix SRC-1: the one reader of A9F-3, XC-3 and XC-2.
    fn source_type_of(&self, doc: &str) -> Option<String> {
        self.adr.source_type(doc).or_else(|| {
            self.rt
                .catalog
                .item(doc, false)
                .get("source_type")
                .and_then(Value::as_str)
                .map(str::to_string)
        })
    }

    /// debt7-fix THR-2: the documents of an ask's thread: its own document, then every other document holding its message (XC-1).
    fn thread_docs(&self, ask: &Ev) -> Vec<String> {
        let mut docs = vec![ask.doc.clone()];
        for k in self.copies_of(&ask.doc, &ask.quote).iter() {
            if !docs.contains(k) {
                docs.push(k.clone());
            }
        }
        docs
    }

    /// debt7-fix THR-2: the one reader of "the later messages of a thread": every message of `docs` (in that order, each document's
    /// messages in their order; `sorted`: all of them by time, stable) for which `after(ts)` holds and whose day is not after `as_of`,
    /// as `(doc, ts, author, its own words)` ([`chat::own_part`]). Each rule keeps its own window and its own test of what the message
    /// is about (AC-8, AR-3, SID-2).
    fn thread_after(
        &self,
        docs: &[String],
        after: &dyn Fn(&str) -> bool,
        sorted: bool,
    ) -> Vec<(String, String, String, String)> {
        let mut out: Vec<(String, String, String, String)> = docs
            .iter()
            .flat_map(|k| {
                self.adr
                    .messages(k)
                    .into_iter()
                    .map(move |(ts, author, text)| (k.clone(), ts, author, text))
            })
            .filter(|(_, ts, _, _)| after(ts) && ts.get(..10).is_none_or(|d| d <= self.as_of.as_str()))
            .map(|(k, ts, author, text)| {
                let own = chat::own_part(&text);
                (k, ts, author, own)
            })
            .collect();
        if sorted {
            out.sort_by_dyn(|a, b| a.1.cmp(&b.1));
        }
        out
    }

    /// RX-3: the reader's own action (owner the reader) stated by the reader whose text reports nobody asking for it (no `<A> asked
    /// ...`, `<A> asked <B> to ...`, `is asked to`) and names nobody it is for (no person of the registry but the reader): the reader's
    /// own plan. debt8-fix RX3-AC8: and its message has no audience: not a direct message, nor a group DM in which one other person
    /// wrote ([`Self::spoken_to_one`]: the one person it is said to, XC-3's counterpart).
    fn own_unasked(&self, ask: &Ev) -> bool {
        if !self.is_reader(ask.owner_eid.as_deref(), ask.owner_surface.as_deref())
            || self.spoken_to_one(&ask.doc)
            || !ask
                .stated_by
                .as_deref()
                .is_some_and(|b| self.owner.names(Some(b)))
            || closure::reports_an_ask(&ask.text)
        {
            return false;
        }
        self.registry_people()
            .named_in(&ask.text)
            .iter()
            .all(|p| self.me.contains(p))
    }

    /// AC-8: the reader's later sentences about the same item in the same chat conversation, earliest first, each as a closure
    /// (`state` `done`, `answered` or `restated`); reminders are left out. Read once per ask ([`AskCtx::followups`]).
    fn followups_inner(&self, cx: &AskCtx) -> Option<Vec<Value>> {
        let ask = &cx.ev;
        if !chat::is_chat(self.adr.source_type(&ask.doc).as_deref()) {
            return None;
        }
        let at = self.ts(&ask.doc, &ask.quote)?;
        let (aw, ad) = cx.item(self);
        if aw.len() < 2 {
            return None;
        }
        let start = crate::my_asks::day_number(&ask.day)?;
        let mut docs: Vec<String> = vec![ask.doc.clone()];
        docs.extend(
            self.conversation_days(ask, Some(start), FOLLOWUP_DAYS)
                .into_iter()
                .map(|(_, k)| k),
        );
        // XC-1: the later messages of every document holding the ask's message
        for k in self.thread_docs(ask).into_iter().skip(1) {
            if !docs.contains(&k) {
                docs.push(k);
            }
        }
        let mut out = Vec::new();
        for k in &docs {
            for (_, ts, author, text) in
                self.thread_after(std::slice::from_ref(k), &|ts| ts > at.as_str(), false)
            {
                if !self.reader_wrote(&author) {
                    continue;
                }
                // the sentence that is about the item decides what the message says of it
                for sent in chat::sentences(&text) {
                    let words = self.words_of(&sent);
                    let toks: BTreeSet<String> = tks_search::tokens::stems(&sent).into_iter().collect();
                    if aw.intersection(&words).count() < 2
                        || !ad.is_subset(&toks)
                        || self.siblings(&ask.text, &sent)
                    {
                        continue;
                    }
                    let state = chat::followup_state(&sent);
                    if state == "reminder" {
                        continue;
                    }
                    out.push(json!({"state": state, "basis": basis::READER_MESSAGE, "date": cslice(&ts, 0, 10), "at": ts, "doc_id": k,
                                    "reply": cslice(&sent, 0, 200), "derived": true}));
                    break;
                }
            }
        }
        Some(out)
    }

    /// AR-3: in a chat, the reader's later message of the ask's own document opens with a bare completion (`just submitted it`,
    /// `done`, `sent!`: [`closure::bare_completion`]), the ask is the reader's newest open action of the document before that message,
    /// and nobody else asked a question in between (the pronoun then names another thing): `done`, basis `reader_says_done`.
    fn said_done(&self, ask: &Ev) -> Option<Value> {
        if !chat::is_chat(self.adr.source_type(&ask.doc).as_deref())
            || !self.is_reader(ask.owner_eid.as_deref(), ask.owner_surface.as_deref())
        {
            return None;
        }
        let at = self.ts(&ask.doc, &ask.quote)?;
        // XC-1: the ask's document, then every other document holding its message (a cross-post's own thread)
        self.thread_docs(ask)
            .into_iter()
            .find_map(|doc| self.said_done_in(ask, &doc, &at))
    }

    /// AR-3 in one document holding the ask's message (sent at `at`).
    fn said_done_in(&self, ask: &Ev, doc: &str, at: &str) -> Option<Value> {
        // the times of the reader's other open actions of the document
        let others: Vec<String> = self
            .by_doc
            .get(doc)
            .map_or(&[][..], Vec::as_slice)
            .iter()
            .map(|&i| &self.rows[i])
            .filter(|c| {
                c.rec_id != ask.rec_id
                    && c.kind == "action"
                    && addressee::is_open(Some(&c.status))
                    && self.is_reader(c.owner_eid.as_deref(), c.owner_surface.as_deref())
            })
            .filter_map(|c| self.ts(&c.doc, &c.quote))
            .collect();
        let mut asked = false;
        for (_, ts, author, text) in self.thread_after(&[doc.to_string()], &|ts| ts > at, false) {
            if !self.reader_wrote(&author) {
                // RX-5: a request without a question mark (`can you respond to the email`, `please send ...`) asks too
                asked |= text.contains('?') || closure::requests(&text);
                continue;
            }
            let Some(first) = chat::sentences(&text).into_iter().next() else {
                continue;
            };
            if !closure::bare_completion(&first) {
                continue;
            }
            if asked || others.iter().any(|o| o.as_str() > at && o.as_str() < ts.as_str()) {
                return None;
            }
            return Some(
                json!({"state": "done", "basis": basis::READER_SAYS_DONE, "date": cslice(&ts, 0, 10), "at": ts,
                               "doc_id": doc, "reply": cslice(&first, 0, 200), "derived": true}),
            );
        }
        None
    }

    /// XC-3 (asks-fix-a3): the counterpart of the reader's own promise releases it in its thread (`we should be good until the new
    /// year`, `no need`, `not needed anymore`, `don't worry about it`, `all good`, `never mind`: [`crate::release::releases`], no
    /// condition): `done`, basis `released`. The counterpart is the author of the last message of someone else before the promise's
    /// message (the one the reader answered), else the conversation's one other author. The release must be about the promise: its
    /// message shares two item words with it, or it is the next message after the promise's (no message of the reader in between) and
    /// the promise is the reader's only open own action of that message. The reader's own words, a third person, a later day than
    /// [`CLOSE_DAYS`] after the promise, or after `as_of` release nothing.
    fn released(&self, cx: &AskCtx) -> Option<Value> {
        // XC-1: the promise's document, then every other document holding its message
        let ask = &cx.ev;
        self.thread_docs(ask)
            .into_iter()
            .find_map(|doc| self.released_in(cx, &doc))
    }

    /// XC-3 in one document holding the promise's message.
    fn released_in(&self, cx: &AskCtx, doc: &str) -> Option<Value> {
        let ask = &cx.ev;
        // a copy without records of its own has no source type in the addressee lookup: the catalog's head has it
        let st = self.source_type_of(doc);
        if !matches!(ask.kind.as_str(), "action" | "milestone")
            || !(chat::is_chat(st.as_deref()) || addressee::is_mail(st.as_deref()))
            || !self.is_reader(ask.owner_eid.as_deref(), ask.owner_surface.as_deref())
        {
            return None;
        }
        let at = self.ts(&ask.doc, &ask.quote)?;
        let start = crate::my_asks::day_number(&ask.day)?;
        let mut msgs = self.adr.messages(doc);
        msgs.sort_by_dyn(|a, b| a.0.cmp(&b.0));
        let pi = msgs.iter().position(|m| m.0 == at)?;
        let key = crate::crossdoc::author_key;
        let counterpart = msgs[..pi]
            .iter()
            .rev()
            .find(|m| !self.reader_wrote(&m.1))
            .map(|m| key(&m.1))
            .or_else(|| match self.other_authors(doc).as_slice() {
                [one] => Some(key(one)),
                _ => None,
            })?;
        // the promise is the reader's only open own action of its message
        let alone = self
            .by_doc
            .get(&ask.doc)
            .map_or(&[][..], Vec::as_slice)
            .iter()
            .map(|&i| &self.rows[i])
            .filter(|c| {
                c.rec_id != ask.rec_id
                    && !cx.group.contains(c.rec_id.as_str())
                    && matches!(c.kind.as_str(), "action" | "milestone")
                    && addressee::is_open(Some(&c.status))
                    && self.is_reader(c.owner_eid.as_deref(), c.owner_surface.as_deref())
            })
            .all(|c| self.ts(&c.doc, &c.quote).as_deref() != Some(at.as_str()));
        let (aw, _) = cx.item(self);
        // ax2 RL-1: a conditional offer (`if <A> and <B> are out I can cover it`) is released when the counterpart credits the
        // act to another person: one the offer's condition names, or one who wrote after the offer (`Thank you <A>!`, `Done
        // @<A>`, `<A> will take it`)
        let first_name = |a: &str| {
            a.split_once(", ")
                .map_or_else(
                    || a.split_whitespace().next().unwrap_or(a),
                    |(_, f)| f.split_whitespace().next().unwrap_or(f),
                )
                .to_string()
        };
        let offer = crate::release::conditional_offer(&ask.quote);
        let mut stand_ins: Vec<String> = if offer {
            crate::release::condition_names(&ask.quote)
                .into_iter()
                .filter(|n| !self.owner.names(Some(n)) && first_name(&counterpart) != *n)
                .collect()
        } else {
            Vec::new()
        };
        for (n, (ts, author, text)) in msgs.iter().enumerate().skip(pi + 1) {
            if ts.get(..10).is_some_and(|d| d > self.as_of.as_str())
                || crate::my_asks::day_number(cslice(ts, 0, 10).as_str())
                    .is_none_or(|d| d - start > CLOSE_DAYS)
            {
                break;
            }
            if offer && !self.reader_wrote(author) && key(author) != counterpart {
                let f = first_name(author);
                if !stand_ins.contains(&f) {
                    stand_ins.push(f);
                }
            }
            // the reader's own words and a third person release nothing; the next message after the promise's is its first reply
            if self.reader_wrote(author) || key(author) != counterpart {
                continue;
            }
            let first_reply = n == pi + 1;
            let own = crate::chat::own_part(text);
            if offer
                && let Some(sent) = chat::sentences(&own)
                    .into_iter()
                    .find(|x| stand_ins.iter().any(|p| crate::release::credits(x, p)))
            {
                return Some(
                    json!({"state": "done", "basis": basis::RELEASED, "date": cslice(ts, 0, 10), "at": ts, "doc_id": doc,
                                   "by": author, "reply": cslice(&sent, 0, 200), "derived": true}),
                );
            }
            let Some(sent) = chat::sentences(&own)
                .into_iter()
                .find(|x| crate::release::releases(x))
            else {
                continue;
            };
            let about = aw.intersection(&self.words_of(&own)).count() >= 2;
            if about || (first_reply && alone) {
                return Some(
                    json!({"state": "done", "basis": basis::RELEASED, "date": cslice(ts, 0, 10), "at": ts, "doc_id": doc,
                                   "by": author, "reply": cslice(&sent, 0, 200), "derived": true}),
                );
            }
        }
        None
    }

    /// AC-8: a promise to attend or hold a meeting, and a meeting summary of that day or the next that the reader attended and that
    /// names the meeting's topic or the people it was with: the meeting happened (`answered`, basis `meeting_held`).
    fn meeting_held(&self, cx: &AskCtx, end: &str) -> Option<Value> {
        let ask = &cx.ev;
        if !chat::attends(&ask.text) {
            return None;
        }
        let stop = |w: &str| chat::MEETING_NOUNS.split(' ').any(|n| n == w);
        let (aw, _) = cx.item(self);
        let mut topic: BTreeSet<String> = aw.iter().filter(|w| !stop(w)).cloned().collect();
        topic.extend(closure::party_words(
            &closure::counterpart_phrase(&ask.text),
            &|w| self.skip.contains(w) || self.skip.contains(&tks_search::tokens::stem(w)),
        ));
        if topic.is_empty() {
            return None;
        }
        let last = crate::my_asks::day_number(end)
            .map(|n| n + 1)
            .and_then(chat::iso_of)?;
        for m in &self.meetings {
            if m.date < ask.day || m.date > last || m.date.as_str() > self.as_of.as_str() || m.doc == ask.doc
            {
                continue;
            }
            let head = self.meeting_head(m);
            if !(self.owner.named_in(Some(&m.title))
                || self.owner.names_in(&m.title)
                || self.owner.named_in(Some(&head)))
            {
                continue;
            }
            let words: BTreeSet<String> = self.words_of(&m.title);
            let low = m.title.to_lowercase();
            let toks: BTreeSet<&str> = low
                .split(|c: char| !(c.is_alphanumeric() || c == '\'' || c == '-'))
                .collect();
            if topic
                .iter()
                .any(|w| words.contains(w) || toks.contains(w.as_str()))
            {
                return Some(
                    json!({"state": "answered", "basis": basis::MEETING_HELD, "date": m.date, "doc_id": m.doc,
                                   "text": cslice(&m.title, 0, 120), "derived": true}),
                );
            }
        }
        None
    }

    /// AC-6: a later open record of the same item (the reader's, the same owner's or in the ask's thread) says the work is not done.
    fn still_open(&self, cx: &AskCtx) -> bool {
        let (ask, group) = (&cx.ev, &cx.group);
        if cx
            .followups(self)
            .iter()
            .any(|f| f.get("state").and_then(Value::as_str) == Some("restated"))
        {
            return true;
        }
        let (aw, ad) = cx.item(self);
        let mut seen: BTreeSet<usize> = BTreeSet::new();
        for w in aw {
            for &i in self.open_words.get(w).map_or(&[][..], Vec::as_slice) {
                if !seen.insert(i) {
                    continue;
                }
                let c = &self.rows[i];
                if group.contains(c.rec_id.as_str()) || c.day <= ask.day || !self.later(ask, c) {
                    continue;
                }
                // a restatement: the same item (AC-1b) that holds two thirds of the ask's item words (a later ask on a related topic
                // shares a few words, not most)
                let shared = aw.intersection(&self.row_words[i]).count();
                if closure::same_item_strict(aw, ad, &self.row_words[i], &self.row_tokens[i])
                    && 3 * shared >= 2 * aw.len().min(self.row_words[i].len())
                    && !self.siblings(&ask.text, &c.text)
                    && self.same_party(ask, c)
                {
                    return true;
                }
            }
        }
        false
    }

    /// AC-6: the short-horizon window of a chat or meeting promise: the phrase its shown due came from (the record of the group that
    /// holds it, a moved due's own phrase), and no later open record of the same item.
    fn lapse(&self, cx: &AskCtx, moved: Option<&Value>) -> Option<Value> {
        let (ask, ids) = (&cx.ev, cx.ids);
        let head = cx.head?;
        let kind = chat::conversation_kind(self.adr.source_type(&ask.doc).as_deref())?;
        let due = s(head, "due");
        let due_end = s(head, "due_end");
        let (phrase, said) = if let Some(m) = moved {
            let last = m
                .get("history")
                .and_then(Value::as_array)
                .and_then(|h| h.last())?;
            (
                last.get("due_raw").and_then(Value::as_str).map(str::to_string),
                last.get("date")
                    .and_then(Value::as_str)
                    .unwrap_or(&ask.day)
                    .to_string(),
            )
        } else {
            let holder = ids
                .iter()
                .filter_map(|r| self.by_id.get(r).map(|&i| &self.rows[i]))
                .find(|r| r.due.is_some() && r.due == due)
                .unwrap_or(ask);
            // LP-1: a promise with no due phrase (`due_raw` empty or the due itself) takes the short-horizon phrase its quote states
            let raw = holder
                .due_raw
                .clone()
                .filter(|x| !x.trim().is_empty() && Some(x.trim()) != holder.due.as_deref())
                .or_else(|| {
                    // with no due at all, only the reader's own promise in a chat (theirs to do, said by them)
                    let own = self.is_reader(holder.owner_eid.as_deref(), holder.owner_surface.as_deref())
                        && holder
                            .stated_by
                            .as_deref()
                            .is_some_and(|b| self.owner.names(Some(b)));
                    if holder.due.is_none() && !(own && kind == "chat") {
                        return None;
                    }
                    chat::horizon_in(&holder.quote, &holder.day, holder.due.as_deref())
                });
            (raw, holder.day.clone())
        };
        let phrase = phrase?;
        let (h, end) = chat::window(Some(&phrase), due.as_deref(), due_end.as_deref(), &said)?;
        if !chat::lapses_in(kind, h) {
            return None;
        }
        if self.still_open(cx) {
            return None;
        }
        Some(chat::lapse_provenance(
            h,
            &phrase,
            &end,
            kind,
            &ask.doc,
            &ask.rec_id,
        ))
    }

    /// AC-1a/b: the earliest later finished record of the same item.
    fn done(&self, cx: &AskCtx) -> Option<Value> {
        let (ask, group) = (&cx.ev, &cx.group);
        let ask_text = format!("{} {}", ask.text, ask.quote);
        let mut best: Option<(String, usize, &'static str)> = None;
        let take = |i: usize, basis: &'static str, best: &mut Option<(String, usize, &'static str)>| {
            let c = &self.rows[i];
            if group.contains(c.rec_id.as_str()) || !self.later(ask, c) {
                return;
            }
            let key = (c.day.clone(), i);
            if best.as_ref().is_none_or(|b| (b.0.clone(), b.1) > key) {
                *best = Some((key.0, key.1, basis));
            }
        };
        for id in closure::ids_in(&ask_text) {
            for &i in self.ids.get(&id).map_or(&[][..], Vec::as_slice) {
                // SID-1: the record reports a completion of the act asked for; SID-2: the ask's thread does not say it is still open
                // after it
                let c = &self.rows[i];
                if !crate::sid::completes_asked(&ask_text, &format!("{} {}", c.text, c.quote), Some(&id))
                    || self.reopened_after(ask, &c.day)
                {
                    continue;
                }
                take(i, basis::SHARED_ID, &mut best);
            }
        }
        // AK-7 (Q1-15): a ticket whose newest message reopens it is not closed by an earlier finished record that says closed (AP-3
        // `ticket_resolved` reads the same newest state)
        if addressee::is_ticket(self.adr.source_type(&ask.doc).as_deref())
            && self.ticket_newest_state(ask).is_none_or(|(_, closed)| closed)
        {
            for &i in self.by_doc.get(&ask.doc).map_or(&[][..], Vec::as_slice) {
                let c = &self.rows[i];
                if c.status == "done" && closure::says_ticket_closed(&format!("{} {}", c.text, c.quote)) {
                    take(i, basis::TICKET_CLOSED, &mut best);
                }
            }
        }
        let (aw, ad) = cx.item(self);
        let mut seen: BTreeSet<usize> = BTreeSet::new();
        for w in aw {
            for &i in self.words.get(w).map_or(&[][..], Vec::as_slice) {
                if !seen.insert(i) {
                    continue;
                }
                let c = &self.rows[i];
                // A6-8: the looser test of one conversation (two shared words) holds in the follow-up window (AC-8's
                // FOLLOWUP_DAYS); a later episode of the same channel must pass the full same-item test
                let in_window = || {
                    matches!((crate::my_asks::day_number(&ask.day), crate::my_asks::day_number(&c.day)),
                             (Some(a), Some(b)) if b - a <= FOLLOWUP_DAYS)
                };
                let item = closure::same_item_strict(aw, ad, &self.row_words[i], &self.row_tokens[i])
                    || (c.doc != ask.doc
                        && (self.same_conversation(&ask.doc, &c.doc)
                            || self.copies_of(&ask.doc, &ask.quote).contains(&c.doc))
                        && aw.intersection(&self.row_words[i]).count() >= 2
                        && ad.is_subset(&self.row_tokens[i])
                        && in_window());
                // A6-8: a record of someone asking a question (`<A> asked <B> whether ...`) finishes nothing but the asking
                // A6-8 / RX-1: a record that reports someone asking (`<A> asked <B> whether ...`, `<A> asked <B> to ...`,
                // `<A> requested that <B> ...`) finishes nothing but its own ask
                if item
                    && !closure::reports_asking(&c.text)
                    && !self.reports_other_ask(ask, c, ad)
                    && self.shares_context(ask, c, ad)
                    && closure::numbers_named(&ask_text)
                        .is_subset(&closure::numbers_named(&format!("{} {}", c.text, c.quote)))
                    && !self.siblings(&ask.text, &c.text)
                    && self.same_party(ask, c)
                    && (!closure::passes_along(&c.text, &c.quote) || closure::ask_passes_along(&ask.text))
                {
                    take(i, basis::SAME_ITEM, &mut best);
                }
            }
        }
        let (_, i, basis) = best?;
        Some(closure::provenance("done", basis, &self.rows[i]))
    }

    /// SID-2: a message of the ask's own thread dated after `day` (and on or before `as_of`) says the item is still open, and no still
    /// later message of the thread reports it finished. A sentence is about the item when it names one of the ask's identifiers, the
    /// ask's kind of tracked item (`our CRs`), or two of its item words; a question says nothing.
    fn reopened_after(&self, ask: &Ev, day: &str) -> bool {
        let ask_text = format!("{} {}", ask.text, ask.quote);
        let ids = closure::ids_in(&ask_text);
        let kinds = crate::sid::artifact_kinds(&ask_text);
        let words = self.words_of(&ask_text);
        let about = |s: &str| {
            !closure::ids_in(s).is_disjoint(&ids)
                || !crate::sid::artifact_kinds(s).is_disjoint(&kinds)
                || self.words_of(s).intersection(&words).count() >= 2
        };
        // XC-1: the later messages of every document holding the ask's message
        let mut open = false;
        for (_, _, _, text) in self.thread_after(
            &self.thread_docs(ask),
            &|ts| cslice(ts, 0, 10).as_str() > day,
            true,
        ) {
            for sent in chat::sentences(&text) {
                if sent.trim_end().ends_with('?') || !about(&sent) {
                    continue;
                }
                if crate::sid::still_open(&sent) {
                    open = true;
                } else if closure::says_completed(&sent) || closure::bare_completion(&sent) {
                    open = false;
                }
            }
        }
        open
    }

    /// AC-1d: the later meetings the reader attended with the people or team the ask names.
    fn partial(&self, ask: &Ev) -> Option<Value> {
        if !closure::conversational(&ask.text) {
            return None;
        }
        let party = closure::party_words(&closure::counterpart_phrase(&ask.text), &|w| {
            self.skip.contains(w) || self.skip.contains(&tks_search::tokens::stem(w))
        });
        if party.is_empty() {
            return None;
        }
        let mut hits: Vec<Value> = Vec::new();
        for m in &self.meetings {
            if m.date <= ask.day || m.date > self.as_of || m.doc == ask.doc {
                continue;
            }
            let head = self.meeting_head(m);
            let attended = self.owner.named_in(Some(&m.title))
                || self.owner.names_in(&m.title)
                || self.owner.named_in(Some(&head));
            if !attended {
                continue;
            }
            let low = format!("{} {}", m.title, head).to_lowercase();
            let toks: BTreeSet<&str> = low
                .split(|c: char| !(c.is_alphanumeric() || c == '\'' || c == '-'))
                .collect();
            if !party.iter().any(|p| toks.contains(p.as_str())) {
                continue;
            }
            hits.push(json!({"doc_id": m.doc, "date": m.date, "title": cslice(&m.title, 0, 120)}));
        }
        if hits.is_empty() {
            return None;
        }
        let last = hits.last().cloned().unwrap_or(Value::Null);
        hits.truncate(MAX_MEETINGS);
        Some(
            json!({"state": "partial", "basis": basis::MEETING, "date": last["date"], "doc_id": last["doc_id"],
                    "text": format!("met in {} later meeting(s)", hits.len()), "meetings": hits, "derived": true}),
        )
    }

    fn meeting_head(&self, m: &Meeting) -> String {
        if let Some(t) = self.meeting_text.borrow().get(&m.doc) {
            return t.clone();
        }
        let t = self
            .adr
            .with_body(&m.doc, |b| {
                let end = b.char_indices().nth(MEETING_HEAD).map_or(b.len(), |(i, _)| i);
                b[..end].to_string()
            })
            .unwrap_or_default();
        self.meeting_text.borrow_mut().insert(m.doc.clone(), t.clone());
        t
    }

    /// AC-3: the newest later record of the same item that moves its due date (or a later reply in its thread with another date).
    fn due(&self, cx: &AskCtx) -> Option<Value> {
        let (ask, group) = (&cx.ev, &cx.group);
        let ask_due = ask.due.clone()?;
        let (aw, ad) = cx.item(self);
        let mut cands: BTreeSet<usize> = BTreeSet::new();
        for w in aw {
            cands.extend(self.moves.get(w).map_or(&[][..], Vec::as_slice));
        }
        let thread: Vec<usize> = self
            .by_doc
            .get(&ask.doc)
            .map_or(&[][..], Vec::as_slice)
            .iter()
            .copied()
            .filter(|&i| self.rows[i].due.is_some())
            .collect();
        let mut moved: Vec<(String, Option<String>, usize)> = Vec::new();
        for i in cands.into_iter().chain(thread) {
            let c = &self.rows[i];
            if group.contains(c.rec_id.as_str())
                || c.due.is_none()
                || c.due == ask.due
                || !["action", "milestone"].contains(&c.kind.as_str())
            {
                continue;
            }
            let cue = closure::moves_due(&format!("{}. {}", c.quote, c.text));
            let open = addressee::is_open(Some(&c.status));
            let item = closure::same_item_strict(aw, ad, &self.row_words[i], &self.row_tokens[i])
                && !self.siblings(&ask.text, &c.text);
            let linked = item && if c.doc == ask.doc { cue || open } else { cue };
            if !linked || !self.later(ask, c) {
                continue;
            }
            let ts = (c.doc == ask.doc).then(|| self.ts(&c.doc, &c.quote)).flatten();
            moved.push((c.day.clone(), ts, i));
        }
        if moved.is_empty() {
            return None;
        }
        moved.sort_dyn();
        moved.dedup_by_key(|m| m.2);
        let mut history = vec![
            json!({"due": ask_due, "due_raw": ask.due_raw, "date": ask.day, "doc_id": ask.doc, "rec_id": ask.rec_id}),
        ];
        for (_, _, i) in &moved {
            let c = &self.rows[*i];
            history.push(json!({"due": c.due, "due_raw": c.due_raw, "date": c.day, "doc_id": c.doc, "rec_id": c.rec_id}));
        }
        let newest = &self.rows[moved.last()?.2];
        Some(
            json!({"due": newest.due, "due_end": newest.due_end, "due_display": newest.due_raw,
                    "due_confidence": Value::Null, "history": history}),
        )
    }
}

impl StoreDerive<'_, '_> {
    /// D47: the clause of the ask's own message (else its document), anchored at the item's creation (`Created:`), else the time of
    /// the message that states it, else the document date; then the first later report that it was escalated: a later message of
    /// the same document, or a later document (dated up to `as_of`) that names one of the ask document's identifiers.
    fn escalation_of(&self, ids: &[String]) -> Option<Value> {
        use tks_pull::automation as au;
        let ask = ids
            .iter()
            .find_map(|i| self.by_id.get(i))
            .map(|i| &self.rows[*i])?;
        let doc = ask.doc.as_str();
        let msgs = self.adr.messages(doc);
        let qb = cslice(&ask.quote, 0, 40);
        let own = msgs
            .iter()
            .position(|(_, _, t)| !qb.is_empty() && t.contains(qb.as_str()));
        let body = self.adr.with_body(doc, str::to_string)?;
        let created = body
            .lines()
            .take(20)
            .find_map(|l| l.strip_prefix("Created:"))
            .map(str::trim)
            .and_then(|c| tks_pull::make_doc::local_date(c, "America/Los_Angeles").ok());
        let local = |ts: &str| tks_pull::make_doc::local_date(ts, "America/Los_Angeles").ok();
        let mut found: Option<(au::Clause, Option<usize>)> = None;
        if let Some(i) = own {
            let anchor = created
                .clone()
                .or_else(|| local(&msgs[i].0))
                .unwrap_or_else(|| ask.day.clone());
            found = au::escalation_clause(&msgs[i].2, &anchor).map(|c| (c, Some(i)));
        }
        if found.is_none() {
            let anchor = created.clone().unwrap_or_else(|| ask.day.clone());
            found = au::escalation_clause(&body, &anchor).map(|c| (c, None));
            // a clause inside a message is anchored at that message's time when the item gives no creation time
            if let (Some((c, _)), None) = (&found, &created)
                && let Some(i) = msgs.iter().position(|(_, _, t)| {
                    t.contains(c.to.as_str()) && au::escalation_clause(t, &ask.day).is_some()
                })
                && let Some(a) = local(&msgs[i].0)
            {
                found = au::escalation_clause(&msgs[i].2, &a).map(|c| (c, Some(i)));
            }
        }
        let (clause, at_msg) = found?;
        let mut out =
            json!({"due": clause.due, "escalates": {"to": clause.to, "at": clause.at, "doc_id": doc}});
        // a later message of the same thread that reports the escalation
        let mut docs: Vec<(String, String)> = Vec::new();
        let from = at_msg.or(own).map_or(0, |i| i + 1);
        for (ts, _, t) in msgs.iter().skip(from) {
            if au::escalated_notice(t) {
                docs.push((local(ts).unwrap_or_else(|| ask.day.clone()), doc.to_string()));
                break;
            }
        }
        // a later document that names the item and reports it
        let head: String = body.chars().take(1500).collect();
        let keys = closure::ids_in(&format!("{head} {} {}", ask.quote, ask.text));
        if !keys.is_empty() {
            let mut later: Vec<(&String, &String)> = self
                .by_doc
                .iter()
                .filter_map(|(d, rows)| Some((d, &self.rows[*rows.first()?].day)))
                .filter(|(d, day)| {
                    d.as_str() != doc
                        && day.as_str() >= ask.day.as_str()
                        && day.as_str() <= self.as_of.as_str()
                })
                .collect();
            later.sort_by_dyn(|a, b| (a.1, a.0).cmp(&(b.1, b.0)));
            for (d, day) in later {
                let hit = self
                    .adr
                    .with_body(d, |b| {
                        keys.iter().any(|k| b.contains(k.as_str())) && au::escalated_notice(b)
                    })
                    .unwrap_or(false);
                if hit {
                    docs.push((day.clone(), d.clone()));
                }
            }
        }
        if !docs.is_empty() {
            docs.sort_dyn();
            out["escalated"] = json!({"at": docs[0].0, "doc_id": docs[0].1,
                                      "docs": docs.iter().map(|(_, d)| d.clone()).collect::<Vec<_>>()});
        }
        Some(out)
    }
}

/// Is the reader the subject of the ask: named before its first `to`, `will`, `should`, `must`, `needs to` or `is asked to`?
fn reader_is_subject(owner: &Owner, text: &str) -> bool {
    static SUBJECT_END: crate::py::Rx = crate::py::Rx::new(
        r"\b(?:to|will|shall|should|must|needs?\s+to|has\s+to|have\s+to|(?:is|are|was|were)\s+(?:asked|expected|required)\s+to|agreed\s+to|offered\s+to|committed\s+to)\b",
        true,
    );
    let t = crate::py::chars(text);
    let Some(m) = SUBJECT_END.get().search(&t) else {
        return false;
    };
    let before: String = t[..m.start()].iter().collect();
    let before = strip(&before);
    !before.is_empty()
        && before.split_whitespace().count() <= 8
        && (owner.named_in(Some(before)) || owner.names_in(before))
}

impl Derive for StoreDerive<'_, '_> {
    fn joins(&self, found: &[Value]) -> Joins {
        self.join_pairs(found)
    }

    fn distinct(&self, a: &str, b: &str) -> bool {
        let (Some(x), Some(y)) = (
            self.by_id.get(a).map(|i| &self.rows[*i]),
            self.by_id.get(b).map(|i| &self.rows[*i]),
        ) else {
            return false;
        };
        if x.doc == y.doc {
            return false;
        }
        let people = self.registry_people();
        let sl = |e: &crate::closure::Ev| {
            crate::objects::slots(
                &e.text,
                e.owner_surface.as_deref(),
                e.owner_eid.as_deref(),
                people,
            )
        };
        crate::objects::differ(&sl(x), &sl(y))
    }

    /// AF3-5: two records with the same quote are two asks when they were said in two chat conversations with different people: two
    /// documents of different channels, each with someone other than the reader in it, no person in common, not one message posted in
    /// both (XC-1 identity) and a quote shorter than [`QUOTE_JOIN_WORDS`] content words. A short acknowledgment said to two people
    /// (`thanks, will take a look`) is two asks. Anything else stays one ask as before: the same document, the same channel, a forward
    /// (the copy's conversation has only the reader in it), a mail and the ticket it notifies of, a long quote.
    fn quote_join(&self, a: &str, b: &str) -> bool {
        let (Some(&ia), Some(&ib)) = (self.by_id.get(a), self.by_id.get(b)) else {
            return true;
        };
        let (x, y) = (&self.rows[ia], &self.rows[ib]);
        let chat_of = |d: &str| chat::is_chat(self.adr.source_type(d).as_deref());
        if x.doc == y.doc
            || !chat_of(&x.doc)
            || !chat_of(&y.doc)
            || self.same_conversation(&x.doc, &y.doc)
            || content_word_count(&x.quote) >= QUOTE_JOIN_WORDS
            || self.same_message(&x.doc, &x.quote, &y.doc, &y.quote)
        {
            return true;
        }
        let party = |doc: &str| -> BTreeSet<String> {
            self.other_authors(doc)
                .iter()
                .map(|w| crate::crossdoc::author_key(w))
                .collect()
        };
        let (pa, pb) = (party(&x.doc), party(&y.doc));
        pa.is_empty() || pb.is_empty() || !pa.is_disjoint(&pb)
    }

    fn copy_closure(&self, copies: &[String]) -> Option<Value> {
        copies.iter().find_map(|rid| {
            let c = &self.rows[*self.by_id.get(rid)?];
            let row: Map<String, Value> = [
                ("rec_id", json!(c.rec_id)),
                ("kind", json!(c.kind)),
                ("status", json!(c.status)),
                ("text", json!(c.text)),
                ("quote", json!(c.quote)),
                ("owner_entity_id", json!(c.owner_eid)),
                ("owner_surface", json!(c.owner_surface)),
                ("source_doc", json!(c.doc)),
            ]
            .into_iter()
            .map(|(k, v)| (k.to_string(), v))
            .collect();
            let mut got = self.adr.closure(&row)?;
            if got.get("state").and_then(Value::as_str) != Some("answered") {
                return None;
            }
            if let Some(o) = got.as_object_mut() {
                o.insert("copy".into(), json!(c.rec_id));
            }
            Some(got)
        })
    }

    fn not_shown_done(&self, head: &Map<String, Value>, ids: &[String]) -> Option<Value> {
        let ask = self.ask_ev(head);
        // a group with another finished record of the item keeps it finished
        if ids.len() > 1 {
            return None;
        }
        self.xd_not_shown(&ask)
    }

    fn escalation(&self, _head: &Map<String, Value>, ids: &[String]) -> Option<Value> {
        self.escalation_of(ids)
    }

    fn waiting(&self, head: &Map<String, Value>, ids: &[String]) -> Option<Value> {
        let cx = AskCtx::new(self.ask_ev(head), Some(head), ids);
        // AC-1a/b: a later finished record of the same item; else the owner's own answer in the request's thread
        self.done(&cx).or_else(|| self.owner_answer(&cx.ev))
    }

    fn derive(&self, head: &Map<String, Value>, ids: &[String]) -> Derived {
        let cx = AskCtx::new(self.ask_ev(head), Some(head), ids);
        let ask = &cx.ev;
        let mut out = Derived {
            // D-1 AP-2 reported, D-2/D-3 AC-2 / AC-7: an ask that is not the reader's own is decided here and nothing else is read
            involves: self.reported(ask).or_else(|| self.involves(ask, head)),
            conditional: closure::conditional_owner(&ask.text) || closure::conditional_owner(&ask.quote),
            chat: chat::is_chat(self.adr.source_type(&ask.doc).as_deref()),
            reader_words: self.skip.clone(),
            ..Derived::default()
        };
        if out.involves.is_some() {
            return out;
        }
        chain::run(self, &cx, DERIVE_CHAIN, &mut out);
        out
    }
}

/// A row of `commitments.query`.
type Row<'a> = &'a Map<String, Value>;

/// AP-3: how far after an ask the words that close it are looked for (the asker's withdrawal, the reader's message to the person to
/// contact, the reader's report of the counterpart's answer).
const CLOSE_DAYS: i64 = 14;

/// Seconds since the epoch of an ISO timestamp with `Z` or an offset (`2030-01-02T03:04:05-08:00`); a timestamp without a zone is
/// read as UTC. `None` when it does not parse, or (D44) its hour, minute or second is out of range.
fn epoch(ts: &str) -> Option<i64> {
    let day = crate::my_asks::day_number(ts.get(..10)?)?;
    let rest = ts.get(11..).unwrap_or("");
    let num = |a: usize, b: usize| rest.get(a..b).and_then(|x| x.parse::<i64>().ok());
    let (h, m) = (num(0, 2).unwrap_or(0), num(3, 5).unwrap_or(0));
    let sec = num(6, 8).unwrap_or(0);
    if !(0..=23).contains(&h) || !(0..=59).contains(&m) || !(0..=59).contains(&sec) {
        return None;
    }
    let zone = rest.get(8..).unwrap_or("");
    let zone = zone.trim_start_matches(|c: char| c == '.' || c.is_ascii_digit());
    let off = match zone.chars().next() {
        Some(c @ ('+' | '-')) => {
            let zh = zone.get(1..3).and_then(|x| x.parse::<i64>().ok()).unwrap_or(0);
            let zm = zone.get(4..6).and_then(|x| x.parse::<i64>().ok()).unwrap_or(0);
            let o = zh * 3600 + zm * 60;
            if c == '-' { -o } else { o }
        }
        _ => 0,
    };
    Some(day * 86_400 + h * 3600 + m * 60 + sec - off)
}

impl StoreDerive<'_, '_> {
    /// AW-1: the request's owner answered it in its own thread: a later message of the owner that reports the work finished, or, for
    /// an information question (`Can you confirm X?`, `Is it Y?`, `<Owner> is asked whether ...`), any answer that is no deferral and no
    /// question back. `done`, basis `owner_done` / `owner_answered`. AR-2: the owner's first reply in the request's document that says
    /// they cannot act (`dont have access`: basis `owner_blocked`, the request now waits on whoever unblocks it) or that is a bare yes
    /// to a request to act now (`Yes`: basis `owner_agreed`; a yes to an act put off, `when you get into the office`, accepts it).
    fn owner_answer(&self, ask: &Ev) -> Option<Value> {
        let owner = ask.owner_surface.as_deref().filter(|o| !o.is_empty())?;
        // the message that holds the quote (a chat document's `Subject:` repeats its first message, so the head is skipped)
        let msgs = self.adr.messages(&ask.doc);
        let at = message_holding(&msgs, &ask.quote, InMessage::Raw).and_then(|(t, _, _)| epoch(t))?;
        let info = crate::waiting::wants_answer(&ask.text, &ask.quote);
        let status = crate::waiting::status_question(&ask.text, &ask.quote);
        let ask_words = format!("{} {}", ask.text, ask.quote);
        let skip = |w: &str| self.skip.contains(w);
        let item = closure::item_words(&ask_words, &skip);
        // the request's document, then the later documents of its conversation (a thread stored apart, the next day's messages)
        // within the window: there only a progress question takes any reply, an information request a reply on the same item
        let mut docs: Vec<(String, Messages)> = vec![(ask.doc.clone(), msgs)];
        let first = crate::my_asks::day_number(&ask.day);
        for (_, k) in self.conversation_days(ask, first, crate::waiting::WAIT_ANSWER_DAYS) {
            let m = self.adr.messages(&k);
            docs.push((k, m));
        }
        let mut first = true;
        for (n, (doc, ms)) in docs.into_iter().enumerate() {
            for (t, a, x) in ms {
                // AK-6 (Q1-12): a reply after `as_of` was not written yet
                if epoch(&t).is_none_or(|e| e <= at)
                    || t.get(..10).is_some_and(|d| d > self.as_of.as_str())
                    || !(crate::waiting::same_person(owner, &a)
                        || crate::waiting::mentioned_in(&ask.quote, &a))
                {
                    continue;
                }
                // AR-2: the owner's first reply in the request's own document, read as a whole
                let next = n == 0 && std::mem::replace(&mut first, false);
                let on_item = || !closure::item_words(&x, &skip).is_disjoint(&item);
                let basis = if n == 0 && closure::says_completed(&x) && closure::answer_about(&x, &ask_words)
                {
                    basis::OWNER_DONE
                } else if status || (info && crate::waiting::answers(&x) && (n == 0 || on_item())) {
                    basis::OWNER_ANSWERED
                } else if next && crate::waiting::blocked_reply(&x) {
                    basis::OWNER_BLOCKED
                } else if next
                    && !info
                    && crate::waiting::agrees(&x)
                    && crate::waiting::immediate_act(&ask.quote)
                {
                    basis::OWNER_AGREED
                } else {
                    continue;
                };
                return Some(
                    json!({"state": "done", "basis": basis, "date": cslice(&t, 0, 10), "at": t, "doc_id": doc, "by": a,
                                   "reply": cslice(x.trim(), 0, 200), "derived": true}),
                );
            }
        }
        None
    }

    /// The text of every message of a document (its whole body when it has no messages), with each message's time and author.
    fn message_texts(&self, doc: &str) -> Vec<(Option<String>, Option<String>, String)> {
        let msgs = self.adr.messages(doc);
        if msgs.is_empty() {
            return self
                .adr
                .with_body(doc, |b| vec![(None, None, b.to_string())])
                .unwrap_or_default();
        }
        msgs.into_iter().map(|(t, a, x)| (Some(t), Some(a), x)).collect()
    }

    /// A meeting summary's action-item section, read once per document.
    fn section(&self, doc: &str) -> Option<Vec<String>> {
        if !chat::is_meeting(self.adr.source_type(doc).as_deref()) {
            return None;
        }
        self.adr.with_body(doc, precision::action_section).flatten()
    }

    /// The item words of a record's text and quote without the people it names (the narrative test).
    fn record_words(&self, text: &str, quote: &str) -> BTreeSet<String> {
        let (mut a, _) = self.item_of(text);
        a.extend(self.item_of(quote).0);
        a
    }

    /// AP-2: another person's message that says the reader will do something, told to someone else: `involves`, reason `reported`.
    fn reported(&self, ask: &Ev) -> Option<Value> {
        let st = self.adr.source_type(&ask.doc);
        if !(chat::is_chat(st.as_deref()) || addressee::is_mail(st.as_deref())) {
            return None;
        }
        let (_, author, _) = self.message_of(&ask.doc, &ask.quote)?;
        if self.reader_wrote(&author) {
            return None;
        }
        let names =
            |x: &str| self.owner.named_in(Some(x)) || self.owner.mentioned(Some(x)) || self.owner.names_in(x);
        precision::reports_reader(&ask.quote, &names).then(
            || json!({"reason": basis::REPORTED, "owner": author, "doc_id": ask.doc, "rec_id": ask.rec_id}),
        )
    }

    /// AP-3: later words that close the ask: the asker withdraws it, the reader writes to the person it was to contact, the ticket's
    /// own later message resolves it, the reader reports the counterpart's answer.
    fn closed_later(&self, cx: &AskCtx) -> Option<Value> {
        let ask = &cx.ev;
        self.withdrawn(cx)
            .or_else(|| self.handed_off(ask))
            .or_else(|| self.item_resolved(ask))
            .or_else(|| self.ticket_resolved(ask))
            .or_else(|| self.contacted(ask))
            .or_else(|| self.outcome_reported(cx))
    }

    /// A6b-4: a routing or delegation ask (`help me with a POC to prioritise <ticket>`, `will have my on-call look at <account>`) that
    /// the reader later handed to another person: an action of someone else, requested in a message the reader wrote, within
    /// [`CLOSE_DAYS`], that names one of the ask's identifiers (a ticket key, a long number) and reports no question: `done`, basis
    /// `handed_off`.
    fn handed_off(&self, ask: &Ev) -> Option<Value> {
        if !(crate::settle::routes_work(&ask.quote) || crate::settle::routes_work(&ask.text)) {
            return None;
        }
        let ids = crate::settle::identifiers(&format!("{} {}", ask.text, ask.quote));
        if ids.is_empty() {
            return None;
        }
        let start = crate::my_asks::day_number(&ask.day)?;
        let mut best: Option<(String, usize)> = None;
        for (i, c) in self.rows.iter().enumerate() {
            if c.rec_id == ask.rec_id
                || c.kind != "action"
                || c.owner_surface.is_none()
                || self.is_reader(c.owner_eid.as_deref(), c.owner_surface.as_deref())
                || closure::reports_asking(&c.text)
                || !self.later(ask, c)
                || crate::my_asks::day_number(&c.day).is_none_or(|n| n - start > CLOSE_DAYS)
                || crate::settle::identifiers(&format!("{} {}", c.text, c.quote)).is_disjoint(&ids)
            {
                continue;
            }
            // the message that holds the request (read by its words: a chat document's `Subject:` repeats its first message)
            let by_reader = c.stated_by.as_deref().is_some_and(|b| self.owner.names(Some(b)))
                || message_holding(&self.adr.messages(&c.doc), &c.quote, InMessage::Stripped)
                    .is_some_and(|m| self.reader_wrote(&m.1));
            if !by_reader {
                continue;
            }
            let key = (c.day.clone(), i);
            if best.as_ref().is_none_or(|b| *b > key) {
                best = Some(key);
            }
        }
        let c = &self.rows[best?.1];
        let mut v = closure::provenance("done", basis::HANDED_OFF, c);
        if let Some(o) = v.as_object_mut() {
            o.insert("owner".into(), json!(c.owner_surface));
        }
        Some(v)
    }

    /// The documents of the kinds `keep` dated from `from` to `from + CLOSE_DAYS` (and to `as_of`), with their dates.
    fn docs_between(&self, from: &str, keep: &dyn Fn(Option<&str>) -> bool) -> Vec<(String, String)> {
        let Some(start) = crate::my_asks::day_number(from) else {
            return Vec::new();
        };
        // debt7-fix COST-A: the catalog's dated documents once per derive, sorted by day; a window is a binary search
        let days = self.catalog_days.get_or_init(|| {
            let mut v: Vec<CatalogDay> = self
                .rt
                .catalog
                .keys()
                .into_iter()
                .filter_map(|key| {
                    let it = self.rt.catalog.item(&key, false);
                    let d = it.get("date").and_then(Value::as_str).map(|d| cslice(d, 0, 10))?;
                    let n = crate::my_asks::day_number(&d)?;
                    let st = it.get("source_type").and_then(Value::as_str).map(str::to_string);
                    Some((n, d, key.clone(), st))
                })
                .collect();
            v.sort_dyn();
            v
        });
        let lo = days.partition_point(|x| x.0 < start);
        let mut out: Vec<(String, String)> = days[lo..]
            .iter()
            .take_while(|x| x.0 - start <= CLOSE_DAYS)
            .filter(|x| keep(x.3.as_deref()) && x.1.as_str() <= self.as_of.as_str())
            .map(|x| (x.1.clone(), x.2.clone()))
            .collect();
        out.sort_dyn();
        out
    }

    /// Is a message (of `doc`, at `ts`) after the ask? With both times known, by the clock; otherwise a later day.
    fn after_ask(&self, ask: &Ev, at: Option<i64>, doc_day: &str, ts: Option<&str>) -> bool {
        if ts
            .and_then(|t| t.get(..10))
            .is_some_and(|d| d > self.as_of.as_str())
        {
            return false;
        }
        match (at, ts.and_then(epoch)) {
            (Some(a), Some(t)) => t > a,
            _ => doc_day > ask.day.as_str(),
        }
    }

    /// AP-3: the asker's later message in the same conversation (the ask's document, then the channel's later documents) with a
    /// paragraph that takes an ask back and is about the same item (two shared item words and one of its distinctive words): state
    /// `withdrawn`.
    fn withdrawn(&self, cx: &AskCtx) -> Option<Value> {
        let ask = &cx.ev;
        let (ats, asker, _) = self.message_of(&ask.doc, &ask.quote)?;
        if self.reader_wrote(&asker) {
            return None;
        }
        let at = epoch(&ats);
        let (aw, ad) = cx.item(self);
        if aw.len() < 2 {
            return None;
        }
        let mut docs = vec![(ask.day.clone(), ask.doc.clone())];
        if self.channel(&ask.doc).is_some() {
            let start = crate::my_asks::day_number(&ask.day)?;
            docs.extend(self.conversation_days(ask, Some(start), CLOSE_DAYS));
        }
        for (day, k) in docs {
            for (ts, author, text) in self.adr.messages(&k) {
                if author != asker || !self.after_ask(ask, at, &day, Some(&ts)) {
                    continue;
                }
                for p in self.withdrawing_paragraphs(&text).iter() {
                    let toks: BTreeSet<String> = tks_search::tokens::stems(p).into_iter().collect();
                    let words = self.words_of(p);
                    if aw.intersection(&words).count() >= 2 && (ad.is_empty() || !ad.is_disjoint(&toks)) {
                        return Some(
                            json!({"state": "withdrawn", "basis": basis::WITHDRAWN, "date": cslice(&ts, 0, 10), "at": ts,
                                           "doc_id": k, "by": asker, "reply": cslice(p, 0, 200), "derived": true}),
                        );
                    }
                }
            }
        }
        None
    }

    /// The paragraphs of a message that take an ask back ([`precision::withdraws`]), in order; worked out once per message text.
    fn withdrawing_paragraphs(&self, text: &str) -> std::rc::Rc<Vec<String>> {
        if let Some(v) = self.withdrawals.borrow().get(text) {
            return std::rc::Rc::clone(v);
        }
        let v: std::rc::Rc<Vec<String>> = std::rc::Rc::new(
            precision::paragraphs(text)
                .into_iter()
                .filter(|p| precision::withdraws(p))
                .collect(),
        );
        self.withdrawals
            .borrow_mut()
            .insert(text.to_string(), std::rc::Rc::clone(&v));
        v
    }

    /// D51: the item the ask was extracted from is resolved now: its current status ([`resolved::item_status`], the header's
    /// `Status:` line) is closed and was set after the ask and on or before `as_of`, or (a ticket with no closed status) the reader's
    /// own later comment resolves it ([`resolved::resolves_item`]) and no later message reopens it. Resolved by the reader (or with
    /// the reader's own comment): every ask of the item closes; resolved by someone else, or by nobody named: only an ask about the
    /// item ([`resolved::about_item`]). An open current status (`Reopened`, `Pending`) closes nothing. `done`, basis
    /// `item_resolved`, `at` = the resolution time (the ask's `done_at`), `status` = the item's status as written, `by` = who resolved
    /// it.
    fn item_resolved(&self, ask: &Ev) -> Option<Value> {
        let head = self
            .adr
            .with_body(&ask.doc, |b| b.lines().take(40).collect::<Vec<_>>().join("\n"))?;
        let st = resolved::item_status(&head);
        if st.as_ref().is_some_and(|s| s.closed == Some(false)) {
            return None;
        }
        let msgs = self.adr.messages(&ask.doc);
        // when the ask was made: its own message, else (an ask of the item's description) the item's creation (`Created:`), else its
        // first message; the document's date is its last update and says nothing about it. Unknown: any time.
        let ask_at = self
            .ts(&ask.doc, &ask.quote)
            .as_deref()
            .and_then(epoch)
            .or_else(|| {
                head.lines()
                    .find_map(|l| l.strip_prefix("Created:"))
                    .and_then(|c| epoch(c.trim()))
            })
            .or_else(|| msgs.iter().filter_map(|m| epoch(&m.0)).min());
        let after_ask = |ts: &str| ask_at.is_none_or(|a| epoch(ts).is_none_or(|t| t >= a));
        let in_view = |ts: &str| ts.get(..10).is_some_and(|d| d <= self.as_of.as_str());
        let (status, by, at) = if let Some(s) = st.filter(|s| s.closed == Some(true)) {
            // the resolution time: as written, else the item's newest message, else its document date
            let at =
                s.at.clone()
                    .or_else(|| msgs.iter().map(|m| m.0.clone()).max())
                    .unwrap_or_else(|| ask.day.clone());
            if !in_view(&at) || !after_ask(&at) {
                return None;
            }
            (s.status, s.by, at)
        } else {
            if !addressee::is_ticket(self.adr.source_type(&ask.doc).as_deref()) {
                return None;
            }
            let (idx, msg) = msgs
                .iter()
                .enumerate()
                .filter(|(_, m)| in_view(&m.0) && after_ask(&m.0))
                .filter(|(_, m)| self.reader_wrote(&m.1) && resolved::resolves_item(&m.2))
                .max_by(|x, y| x.1.0.cmp(&y.1.0))?;
            // a later message that reopens it keeps the ask open
            let when = epoch(&msg.0);
            if msgs.iter().enumerate().any(|(j, later)| {
                j != idx
                    && in_view(&later.0)
                    && matches!((when, epoch(&later.0)), (Some(x), Some(y)) if y > x)
                    && precision::ticket_state(&later.2) == Some(false)
            }) {
                return None;
            }
            (
                "resolved by comment".to_string(),
                Some(msg.1.clone()),
                msg.0.clone(),
            )
        };
        let by_reader = by.as_deref().is_some_and(|b| self.reader_wrote(b));
        if !by_reader {
            let ids: BTreeSet<String> = closure::ids_in(&head);
            let subject = head
                .lines()
                .find_map(|l| l.strip_prefix("Subject:"))
                .unwrap_or("");
            let skip = |w: &str| self.skip.contains(&w.to_lowercase());
            let words = closure::item_words(subject, &skip);
            if !resolved::about_item(&format!("{} {}", ask.text, ask.quote), &ids, &words, &skip) {
                return None;
            }
        }
        Some(
            json!({"state": "done", "basis": basis::ITEM_RESOLVED, "date": cslice(&at, 0, 10), "at": at, "doc_id": ask.doc,
                    "status": status, "by": by, "derived": true}),
        )
    }

    /// AP-3: in a ticket, the newest later message about the ticket's own state says it is resolved or closed (a later reopening
    /// keeps the ask open): `done`, basis `ticket_message`.
    fn ticket_resolved(&self, ask: &Ev) -> Option<Value> {
        if !addressee::is_ticket(self.adr.source_type(&ask.doc).as_deref()) {
            return None;
        }
        let (ts, closed) = self.ticket_newest_state(ask)?;
        closed.then(|| json!({"state": "done", "basis": basis::TICKET_MESSAGE, "date": cslice(&ts, 0, 10), "at": ts, "doc_id": ask.doc,
                               "derived": true}))
    }

    /// The newest state the ticket's own messages give after the ask and up to `as_of` ([`precision::ticket_state`]): `(time,
    /// closed)`, `closed` false for a reopen; `None` when no message says either.
    fn ticket_newest_state(&self, ask: &Ev) -> Option<(String, bool)> {
        // D51: an item whose current status is open (`Reopened`, `Pending`) is open, whatever an earlier message said
        if let Some(st) = self
            .adr
            .with_body(&ask.doc, resolved::item_status)
            .flatten()
            .filter(|s| s.closed == Some(false))
        {
            return Some((st.at.unwrap_or_else(|| ask.day.clone()), false));
        }
        let at = self.ts(&ask.doc, &ask.quote).as_deref().and_then(epoch);
        let mut states: Vec<(i64, String, bool)> = Vec::new();
        for (ts, _, text) in self.adr.messages(&ask.doc) {
            let Some(t) = epoch(&ts) else { continue };
            if at.is_some_and(|a| t <= a) || ts.get(..10).is_some_and(|d| d > self.as_of.as_str()) {
                continue;
            }
            if let Some(st) = precision::ticket_state(&text) {
                states.push((t, ts, st));
            }
        }
        states.sort_dyn();
        states.pop().map(|(_, ts, closed)| (ts, closed))
    }

    /// AP-3: an ask to contact a named person (`reach out to <Name>`) and the reader's later message in a chat or mail that greets
    /// that person by name (`Hi <Name>,`) and is about the ask (one of its item words, or another person it names): `done`, basis
    /// `contacted`.
    fn contacted(&self, ask: &Ev) -> Option<Value> {
        let targets: BTreeSet<String> = precision::contact_targets(&ask.text)
            .into_iter()
            .chain(precision::contact_targets(&ask.quote))
            .filter(|w| !self.skip.contains(w))
            .collect();
        if targets.is_empty() {
            return None;
        }
        let at = self.ts(&ask.doc, &ask.quote).as_deref().and_then(epoch);
        let keep = |st: Option<&str>| chat::is_chat(st) || addressee::is_mail(st);
        // the message is about the ask: an item word of the ask, or another person the ask names (`about <Name>'s case`)
        let ask_text = format!("{} {}", ask.text, ask.quote);
        let (aw, _) = self.item_of(&ask_text);
        let others: BTreeSet<String> = self
            .person_stems(&ask_text)
            .into_iter()
            .filter(|p| !targets.iter().any(|t| tks_search::tokens::stem(t) == *p))
            .collect();
        for (day, k) in self.docs_between(&ask.day, &keep) {
            for (ts, author, text) in self.adr.messages(&k) {
                if !self.reader_wrote(&author) || !self.after_ask(ask, at, &day, Some(&ts)) {
                    continue;
                }
                let toks: BTreeSet<String> = tks_search::tokens::stems(&text).into_iter().collect();
                if aw.is_disjoint(&self.words_of(&text)) && others.is_disjoint(&toks) {
                    continue;
                }
                if closure::only_passes_along(&text) && !closure::ask_passes_along(&ask.text) {
                    continue; // OA-3: a forward, FYI or cc line is no contact about the ask
                }
                if let Some(g) = precision::greets(&text).filter(|g| targets.contains(g)) {
                    return Some(
                        json!({"state": "done", "basis": basis::CONTACTED, "date": cslice(&ts, 0, 10), "at": ts, "doc_id": k,
                                       "reply": cslice(text.trim(), 0, 200), "to": g, "derived": true}),
                    );
                }
            }
        }
        None
    }

    /// AP-3: a conversation the reader was to have with a named person, and the reader's later chat message that reports what that
    /// person answered (`<Name> said no`), in a document about the same item (one shared item word that is not the conversation's
    /// own verb): `done`, basis `outcome_reported`.
    fn outcome_reported(&self, cx: &AskCtx) -> Option<Value> {
        let ask = &cx.ev;
        if !closure::conversational(&ask.text) {
            return None;
        }
        let phrase = closure::counterpart_phrase(&ask.text);
        let who: Vec<String> = phrase
            .split(|c: char| !(c.is_alphanumeric() || c == '\'' || c == '-'))
            .filter(|w| w.chars().next().is_some_and(char::is_uppercase) && w.chars().count() >= 2)
            .filter(|w| self.is_person(w) && !self.owner.names(Some(w)) && !self.owner.names_in(w))
            .map(str::to_string)
            .collect();
        if who.is_empty() {
            return None;
        }
        let converse = |w: &str| closure::conversational(w);
        let people: BTreeSet<String> = who
            .iter()
            .flat_map(|w| tks_search::tokens::tokenize(w))
            .map(|w| tks_search::tokens::stem(&w))
            .collect();
        let topic: BTreeSet<String> = cx
            .item(self)
            .0
            .iter()
            .filter(|w| !converse(w) && !people.contains(*w))
            .cloned()
            .collect();
        if topic.is_empty() {
            return None;
        }
        let at = self.ts(&ask.doc, &ask.quote).as_deref().and_then(epoch);
        for (day, k) in self.docs_between(&ask.day, &|st| chat::is_chat(st)) {
            let msgs = self.adr.messages(&k);
            let doc_words: BTreeSet<String> = msgs.iter().flat_map(|m| self.words_of(&m.2)).collect();
            if topic.is_disjoint(&doc_words) {
                continue;
            }
            for (ts, author, text) in &msgs {
                if !self.reader_wrote(author) || !self.after_ask(ask, at, &day, Some(ts)) {
                    continue;
                }
                for sent in chat::sentences(text) {
                    if who.iter().any(|w| precision::reports_answer(&sent, w)) {
                        return Some(
                            json!({"state": "done", "basis": basis::OUTCOME_REPORTED, "date": cslice(ts, 0, 10), "at": ts,
                                           "doc_id": k, "reply": cslice(&sent, 0, 200), "derived": true}),
                        );
                    }
                }
            }
        }
        None
    }

    /// AP-1: the records of `found` that are one ask.
    fn join_pairs(&self, found: &[Value]) -> Joins {
        let mut out = Joins::default();
        let mut by_doc: HashMap<String, Vec<&Map<String, Value>>> = HashMap::new();
        for r in found.iter().filter_map(Value::as_object) {
            by_doc.entry(crate::view::row_doc(r)).or_default().push(r);
        }
        let sv = |r: &Map<String, Value>, k: &str| r.get(k).and_then(Value::as_str).unwrap_or("").to_string();
        let own = |r: &Map<String, Value>| {
            !r.get("addressee")
                .and_then(Value::as_str)
                .is_some_and(|a| self.me.contains(a))
        };
        let mut docs: Vec<&String> = by_doc.keys().collect();
        docs.sort_dyn();
        for doc in docs {
            let rows = &by_doc[doc];
            // (a) the steps of one assignment, the branches of one request: items of one list of one message
            if rows.len() >= 2 {
                for (_, _, text) in self.message_texts(doc) {
                    for block in precision::lists(&text)
                        .into_iter()
                        .filter(precision::ListBlock::one_ask)
                    {
                        let mut hit: Vec<(usize, String)> = rows
                            .iter()
                            .filter_map(|r| {
                                let q = sv(r, "quote");
                                if !locate::holds(&text, &q) {
                                    return None;
                                }
                                block.item_of(&q).map(|i| (i, sv(r, "rec_id")))
                            })
                            .collect();
                        hit.sort_dyn();
                        for w in hit.windows(2) {
                            out.pairs.push((w[0].1.clone(), w[1].1.clone()));
                        }
                        // the first step heads the assignment; the steps that are no branch on another's outcome stay to be done
                        if hit.len() >= 2 {
                            out.prefer.insert(hit[0].1.clone());
                            for (i, rid) in &hit {
                                if !block.alternatives() && !precision::is_branch(&block.items[*i]) {
                                    out.steps.insert(rid.clone());
                                }
                            }
                        }
                    }
                }
            }
            // (c) A6-3: one meeting moved: the reader's own records of one document about the same meeting (one subject that names a
            // meeting) whose acts all reschedule it (`I'll be moving it`, `I will schedule for that time now`) are one act
            let resched: Vec<&Ev> = rows
                .iter()
                .filter(|r| own(r) && sv(r, "kind") == "action")
                .filter_map(|r| self.by_id.get(&sv(r, "rec_id")).map(|&i| &self.rows[i]))
                .filter(|e| {
                    e.subject.as_deref().is_some_and(closure::meeting_subject)
                        && e.owner_eid.is_some()
                        && closure::reschedules(&format!("{} {}", e.text, e.quote))
                })
                .collect();
            for (i, a) in resched.iter().enumerate() {
                for b in &resched[i + 1..] {
                    let subj = |e: &Ev| e.subject.as_deref().unwrap_or("").to_lowercase();
                    if a.owner_eid == b.owner_eid && subj(a) == subj(b) {
                        out.pairs.push((a.rec_id.clone(), b.rec_id.clone()));
                    }
                }
            }
            // (b) a meeting's narrative row that restates one of its action-list rows
            if let Some(sec) = self.section(doc) {
                let (list, narr): (Vec<&Row<'_>>, Vec<&Row<'_>>) = rows
                    .iter()
                    .partition(|r| precision::quotes_section(&sec, &sv(r, "quote")));
                for l in &list {
                    out.prefer.insert(sv(l, "rec_id"));
                }
                // a narrative row of the reader's own (no request framed in it) that is the same item as a listed row (AC-1b's test:
                // three shared item words that are half of the shorter set)
                for n in narr
                    .iter()
                    .filter(|n| own(n) && !closure::asked_frame(&sv(n, "text")))
                {
                    let nw = self.record_words(&sv(n, "text"), &sv(n, "quote"));
                    let best = list
                        .iter()
                        .filter(|l| own(l))
                        .filter_map(|l| {
                            let lw = self.record_words(&sv(l, "text"), &sv(l, "quote"));
                            // the same action, not only the same topic: the list line's own verb is in the narrative row
                            let verb = precision::lead_verb(&sv(l, "quote"))?;
                            let ntoks: BTreeSet<String> =
                                tks_search::tokens::stems(&format!("{} {}", sv(n, "text"), sv(n, "quote")))
                                    .into_iter()
                                    .collect();
                            (closure::same_item(&lw, &nw) && ntoks.contains(&verb))
                                .then(|| (nw.intersection(&lw).count(), sv(l, "rec_id")))
                        })
                        .max();
                    if let Some((_, l)) = best {
                        out.pairs.push((l, sv(n, "rec_id")));
                    }
                }
            }
        }
        out
    }
}

/// The rec ids of a set of `commitments.query` rows.
#[must_use]
pub fn rec_ids(rows: &[Value]) -> BTreeSet<String> {
    rows.iter()
        .filter_map(|r| r.get("rec_id").and_then(Value::as_str).map(str::to_string))
        .collect()
}

/// XD-1: a reply reports the act finished in its first sentences; a long message further down (a pasted document) reports other things.
const REPLY_HEAD: usize = 3;
/// XD-1: a finished sentence names the item with an identifier or code-like name of the ask, or with this many of its item words (two
/// are shared by many items of one team: `link`, `alarm`).
const ITEM_SENT_WORDS: usize = 3;

/// XD-1: what an ask is linked by (see [`crate::crossdoc`]).
struct XdAsk {
    /// item words of the ask's context (its own words and, for an ask without an object of its own (`will get it done tonight`),
    /// a promise to inform or a question, the earlier messages of its conversation and the document's subject), and of the ask's
    /// own text and quote
    ctx_words: BTreeSet<String>,
    own_words: BTreeSet<String>,
    /// identifiers, links, long numbers and code-like names of `ctx` and of the ask's own words
    ctx_strong: BTreeSet<String>,
    own_strong: BTreeSet<String>,
    /// proper nouns of `ctx` (no person)
    nouns: BTreeSet<String>,
    act: crate::crossdoc::Act,
    /// the time of the ask's message (seconds), the person on the other side of it (its author, or the one other author of a
    /// conversation the reader wrote it in), and the ask's conversation
    at: Option<i64>,
    counterpart: Option<String>,
    conv: Option<String>,
    /// SX-1: the text of the ask's message when another person wrote it and it addresses the reader (`@`-mention or name) together
    /// with other people it `@`-mentions: those people are the reader's co-askees
    co_text: Option<String>,
    /// the author key of the ask's message when another person wrote it
    asker: Option<String>,
}

impl StoreDerive<'_, '_> {
    /// XD-1: identifiers, links, long numbers and code-like names of a text, one key each.
    fn strong_of(text: &str) -> BTreeSet<String> {
        let mut out = crate::crossdoc::strong_words(text);
        out.extend(closure::ids_in(text).into_iter().map(|i| i.to_lowercase()));
        out.extend(crate::crossdoc::urls(text));
        out.extend(closure::numbers_named(text));
        out
    }

    /// XD-1: [`Self::strong_of`] of a later message's text, read once per distinct text (G-8; `strong_of` is pure).
    fn text_strong(&self, text: &str) -> std::rc::Rc<BTreeSet<String>> {
        if let Some(v) = self.xd_text_strong.borrow().get(text) {
            return std::rc::Rc::clone(v);
        }
        let v = std::rc::Rc::new(Self::strong_of(text));
        self.xd_text_strong
            .borrow_mut()
            .insert(text.to_string(), std::rc::Rc::clone(&v));
        v
    }

    /// XD-1: the strong keys of a document's whole text, read once.
    fn doc_strong(&self, doc: &str) -> std::rc::Rc<BTreeSet<String>> {
        if let Some(v) = self.xd_strong.borrow().get(doc) {
            return std::rc::Rc::clone(v);
        }
        let v = std::rc::Rc::new(self.adr.with_body(doc, Self::strong_of).unwrap_or_default());
        self.xd_strong
            .borrow_mut()
            .insert(doc.to_string(), std::rc::Rc::clone(&v));
        v
    }

    fn xd_ask(&self, ask: &Ev) -> XdAsk {
        let msgs = self.adr.messages(&ask.doc);
        // the message that holds the quote (a chat document's `Subject:` repeats its first message, so the head is not searched)
        let msg = self
            .message_of(&ask.doc, &ask.quote)
            .or_else(|| message_holding(&msgs, &ask.quote, InMessage::Stripped).cloned());
        let at = msg.as_ref().and_then(|m| epoch(&m.0));
        let asker = msg
            .as_ref()
            .map(|m| m.1.clone())
            .filter(|a| !self.reader_wrote(a));
        let act = crate::crossdoc::act_of(&ask.quote, asker.is_some());
        let asker_known = asker.is_some();
        let own = format!("{} {}", ask.text, ask.quote);
        let own_words = self.item_of(&own).0;
        let mut ctx = own.clone();
        let subject = self
            .adr
            .with_body(&ask.doc, crate::crossdoc::subject_of)
            .unwrap_or_default();
        // the earlier messages of the conversation give the topic of an ask without an object, of a promise to inform and of a question
        let quote_words = self.item_of(&ask.quote).0;
        if quote_words.len() < 2 || act != crate::crossdoc::Act::Do {
            let earlier: Vec<&(String, String, String)> = msgs
                .iter()
                .filter(|m| at.is_some_and(|a| epoch(&m.0).is_some_and(|t| t < a)))
                .collect();
            let prev = earlier
                .iter()
                .filter(|m| !self.reader_wrote(&m.1))
                .max_by_key(|m| epoch(&m.0));
            if act == crate::crossdoc::Act::Do {
                if let Some(p) = prev {
                    ctx.push('\n');
                    ctx.push_str(&p.2);
                }
            } else {
                for m in earlier {
                    ctx.push('\n');
                    ctx.push_str(&m.2);
                }
            }
            ctx.push('\n');
            ctx.push_str(&subject);
        }
        let others: BTreeSet<String> = msgs
            .iter()
            .filter(|m| !self.reader_wrote(&m.1))
            .map(|m| crate::crossdoc::author_key(&m.1))
            .collect();
        let counterpart = asker.map(|a| crate::crossdoc::author_key(&a)).or_else(|| {
            (others.len() == 1)
                .then(|| others.iter().next().cloned())
                .flatten()
        });
        let people = |w: &str| self.skip.contains(&w.to_lowercase()) || self.is_person(w);
        let co_text = msg
            .as_ref()
            .filter(|m| !self.reader_wrote(&m.1) && m.2.matches('@').count() >= 2)
            .filter(|m| self.owner.mentioned(Some(&m.2)) || self.owner.names_in(&m.2))
            .map(|m| m.2.clone());
        XdAsk {
            co_text,
            ctx_words: self.item_of(&ctx).0,
            own_words,
            ctx_strong: Self::strong_of(&ctx),
            own_strong: Self::strong_of(&own),
            nouns: crate::crossdoc::nouns(&ctx, &people),
            act,
            at,
            asker: counterpart.clone().filter(|_| asker_known),
            counterpart,
            conv: self.channel(&ask.doc),
        }
    }

    /// XD-1: a later message of the reader in ANOTHER document, linked to the ask by an identifier, a link, a code-like name, two proper
    /// nouns with two item words, or the same pair of people within [`crate::crossdoc::PAIR_DAYS`], that closes it for its act (see
    /// [`crate::crossdoc`]): `done`, basis `xd_done` / `xd_informed` / `xd_answered`, with `link` naming what tied the documents.
    #[allow(clippy::too_many_lines)] // one pass over the window's documents, the three acts side by side
    fn cross_doc(&self, ask: &Ev) -> Option<Value> {
        use crate::crossdoc::{Act, LINK_DOCS_MAX, PAIR_DAYS, XD_DAYS};
        if !matches!(ask.kind.as_str(), "action" | "milestone") {
            return None;
        }
        // A9F-3: a promised document carried by a later mail or message of the reader to the person
        if let Some(v) = self.doc_sent(ask) {
            return Some(v);
        }
        // XC-2: a promise to inform someone kept by the reader's later message to them on the same topic
        if let Some(v) = self.informed(ask) {
            return Some(v);
        }
        let x = self.xd_ask(ask);
        let start = crate::my_asks::day_number(&ask.day)?;
        let window: Vec<(String, String)> = self
            .docs_between(&ask.day, &|_| true)
            .into_iter()
            .filter(|(d, _)| crate::my_asks::day_number(d).is_some_and(|n| n - start <= XD_DAYS))
            .collect();
        // how many documents of the window hold each strong key of the ask (a key many documents repeat ties nothing)
        let mut df: HashMap<&str, usize> = HashMap::new();
        let mut df_done = false;
        let rare = |k: &str, df: &HashMap<&str, usize>| df.get(k).is_some_and(|n| *n <= LINK_DOCS_MAX);
        for (day, k) in &window {
            if *k == ask.doc {
                continue;
            }
            let msgs = self.adr.messages(k);
            // SX-1: a co-askee's message counts for the work finished (never for an answer or a promise to inform)
            let co = |a: &str| {
                matches!(x.act, Act::Do | Act::Status)
                    && x.co_text
                        .as_deref()
                        .is_some_and(|t| crate::waiting::mentioned_in(t, a))
                    && x.asker.as_deref() != Some(crate::crossdoc::author_key(a).as_str())
                    && !self.reader_wrote(a)
            };
            let mine: Vec<&(String, String, String)> = msgs
                .iter()
                .filter(|m| {
                    (self.reader_wrote(&m.1) || co(&m.1)) && self.after_ask(ask, x.at, day, Some(&m.0))
                })
                .collect();
            if mine.is_empty() {
                continue;
            }
            if !df_done {
                for (_, w) in &window {
                    let s = self.doc_strong(w);
                    for key in x.ctx_strong.iter().filter(|key| s.contains(*key)) {
                        *df.entry(key.as_str()).or_default() += 1;
                    }
                }
                df_done = true;
            }
            let n = crate::my_asks::day_number(day).unwrap_or(start) - start;
            let authors: BTreeSet<String> = msgs
                .iter()
                .filter(|m| !self.reader_wrote(&m.1))
                .map(|m| crate::crossdoc::author_key(&m.1))
                .collect();
            let same_conv = x.conv.is_some() && self.channel(k) == x.conv;
            let with_counterpart = x.counterpart.as_ref().is_some_and(|c| {
                let st = self.adr.source_type(k);
                (chat::is_chat(st.as_deref()) || addressee::is_mail(st.as_deref()))
                    && authors.len() == 1
                    && authors.contains(c)
            });
            let pair = n <= PAIR_DAYS && (same_conv || with_counterpart);
            let subject = self
                .adr
                .with_body(k, crate::crossdoc::subject_of)
                .unwrap_or_default();
            let mut first = true;
            for m in &mine {
                let by_reader = self.reader_wrote(&m.1);
                let text = crate::chat::own_part(&m.2);
                let linktext = format!("{subject}\n{text}");
                // the item words of the message, read once however many tests below ask for them
                let text_words: std::cell::OnceCell<BTreeSet<String>> = std::cell::OnceCell::new();
                let tw = || text_words.get_or_init(|| self.words_of(&text));
                let strong: Vec<String> = self
                    .text_strong(&linktext)
                    .intersection(&x.ctx_strong)
                    .filter(|key| rare(key, &df))
                    .cloned()
                    .collect();
                let words = self.words_of(&linktext);
                let people = |w: &str| self.skip.contains(&w.to_lowercase()) || self.is_person(w);
                let (nn, nw) = (
                    x.nouns
                        .intersection(&crate::crossdoc::nouns(&linktext, &people))
                        .count(),
                    x.ctx_words.intersection(&words).count(),
                );
                // two proper nouns and two item words (one noun is too weak: a team or a call name recurs across items)
                let noun = nn >= 2 && nw >= 2;
                let linked = !strong.is_empty() || noun;
                let via = if !strong.is_empty() {
                    json!({"kind": "shared_id", "keys": strong.iter().take(3).collect::<Vec<_>>()})
                } else if noun {
                    json!({"kind": "shared_nouns"})
                } else {
                    json!({"kind": "same_people"})
                };
                let completion = match x.act {
                    Act::Do | Act::Status if linked || (pair && by_reader) => {
                        let sents = chat::sentences(&text);
                        let is_other = |w: &str| {
                            !self.owner.names(Some(w)) && !self.owner.names_in(w) && self.is_person(w)
                        };
                        // an ask that names a thing by a code-like name or an identifier is named only by it (`the umbra-relay
                        // launch checklist` and `the zephyr-index launch checklist` share every other word)
                        let names_item = |s: &str| {
                            if x.own_strong.is_empty() {
                                x.own_words.intersection(&self.words_of(s)).count() >= ITEM_SENT_WORDS
                                    && !self.siblings(&ask.text, s)
                            } else {
                                !self.text_strong(s).is_disjoint(&x.own_strong)
                            }
                        };
                        let done_sent = |s: &str| {
                            crate::crossdoc::completes(s) && !crate::crossdoc::others_act(s, &is_other)
                        };
                        // the finished sentence names the item; with an identifier or code-like name of its own, a bare first sentence
                        // of a message about the item does too
                        let item_sent = sents
                            .iter()
                            .take(REPLY_HEAD)
                            .any(|s| done_sent(s) && names_item(s));
                        let about = !x.ctx_words.is_disjoint(tw())
                            || !self.text_strong(&text).is_disjoint(&x.ctx_strong);
                        let bare = !strong.is_empty()
                            && about
                            && sents
                                .first()
                                .is_some_and(|s| done_sent(s) && closure::bare_completion(s));
                        let opens_waiting = sents
                            .first()
                            .is_some_and(|s| crate::crossdoc::reports_progress(s));
                        // FD-1 (ask-status): an ask to find something out is done by the reader's finding about it in the same
                        // conversation (`Root cause: ...`, `it turned out to be ...`): the finding names the cause, not the ask's words
                        let finding = pair
                            && by_reader
                            && about
                            && crate::crossdoc::finds(ask, &sents[..sents.len().min(REPLY_HEAD)]);
                        !opens_waiting
                            && (item_sent || bare || finding)
                            && (!closure::only_passes_along(&text) || closure::ask_passes_along(&ask.text))
                    }
                    _ => false,
                };
                let found = completion
                    || match x.act {
                        // the reader's NEXT message in a conversation with the counterpart, about the ask's topic
                        Act::Inform if by_reader && first && pair => {
                            crate::crossdoc::statement(&text) && !x.ctx_words.is_disjoint(tw())
                        }
                        Act::Answer | Act::Status
                            if by_reader && first && pair && n <= crate::crossdoc::XD_ANSWER_DAYS =>
                        {
                            // the asker asked nothing else before the reader's message
                            let asked_again = msgs.iter().any(|o| {
                                !self.reader_wrote(&o.1)
                                    && o.2.contains('?')
                                    && epoch(&o.0).is_some_and(|t| epoch(&m.0).is_some_and(|me| t < me))
                            });
                            let shares = !x.own_words.is_disjoint(tw());
                            !asked_again && crate::crossdoc::answers(&text, shares)
                        }
                        _ => false,
                    };
                if by_reader {
                    first = false;
                }
                // SID-2: a closure linked by a shared identifier stands only while the ask's thread does not say it is still open
                let found = found && (strong.is_empty() || !self.reopened_after(ask, &cslice(&m.0, 0, 10)));
                if found {
                    let basis = match x.act {
                        Act::Do => basis::XD_DONE,
                        Act::Status if completion => basis::XD_DONE,
                        Act::Inform => basis::XD_INFORMED,
                        Act::Answer | Act::Status => basis::XD_ANSWERED,
                    };
                    let mut link = via;
                    if pair && !linked {
                        link["kind"] = json!("same_people");
                    }
                    let mut out = json!({"state": "done", "basis": basis, "date": cslice(&m.0, 0, 10), "at": m.0, "doc_id": k,
                                         "reply": cslice(text.trim(), 0, 200), "link": link, "derived": true});
                    if !by_reader {
                        out["by"] = json!(m.1);
                        out["basis"] = json!(basis::XD_DONE_BY_COASKEE);
                    }
                    return Some(out);
                }
                if matches!(x.act, Act::Inform | Act::Answer) && pair {
                    break; // only the reader's next message to the counterpart says whether it was told
                }
            }
            if matches!(x.act, Act::Inform | Act::Answer) && pair {
                return None; // the conversation went on without it
            }
        }
        None
    }

    /// CP-1 (closure-p): an alternative ask (`If a ticket for this exists already, add its link here`; [`closure::alternative_ask`])
    /// is settled when the main ask of the same message (another action or milestone whose quote is in that message and is no
    /// alternative) is finished: stored done, or closed by AC-1, a later record, the reader's own words or XD-1. The closure is `done`,
    /// basis `alternative_settled`, with the main ask's record id and its closing evidence. An unsettled main ask leaves it as it is.
    fn alternative_settled(&self, ask: &Ev) -> Option<Value> {
        if !matches!(ask.kind.as_str(), "action" | "milestone")
            || !(closure::alternative_ask(&ask.quote) || closure::alternative_ask(&ask.text))
        {
            return None;
        }
        let at = self.ts(&ask.doc, &ask.quote)?;
        for &i in self.by_doc.get(&ask.doc)? {
            let main = &self.rows[i];
            if main.rec_id == ask.rec_id
                || !matches!(main.kind.as_str(), "action" | "milestone")
                || closure::alternative_ask(&main.quote)
                || self.ts(&main.doc, &main.quote).as_deref() != Some(at.as_str())
            {
                continue;
            }
            let settled = if main.status == "done" {
                Some(closure::provenance("done", basis::STORED_DONE, main))
            } else {
                // CP-1 reads the main ask's closers of MAIN_ASK_CLOSERS only, a named subset of its own chain (Q1-14)
                let mut o = Derived::default();
                chain::run(
                    self,
                    &AskCtx::new(main.clone(), None, &[]),
                    MAIN_ASK_CLOSERS,
                    &mut o,
                );
                o.done
            };
            if let Some(c) = settled.filter(|c| c.get("state").and_then(Value::as_str) == Some("done")) {
                let g = |k: &str| c.get(k).cloned().unwrap_or(Value::Null);
                return Some(
                    json!({"state": "done", "basis": basis::ALTERNATIVE_SETTLED, "main": main.rec_id,
                                   "main_basis": g("basis"), "date": g("date"), "at": g("at"), "doc_id": g("doc_id"),
                                   "rec_id": g("rec_id"), "reply": g("reply"), "derived": true}),
                );
            }
        }
        None
    }

    /// XD-2: the reader's own firm promise in a chat (`I will have the doc to you today`) that the extraction stored done, although
    /// its document shows no completion: the reader's later messages there report a wait (`just waiting for 2 approvals`) and none
    /// reports the act finished, and no later document closes it (XD-1). The stored row stays; the view lists it open.
    fn xd_not_shown(&self, ask: &Ev) -> Option<Value> {
        if ask.kind != "action"
            || ask.status != "done"
            || !chat::is_chat(self.adr.source_type(&ask.doc).as_deref())
            || !self.is_reader(ask.owner_eid.as_deref(), ask.owner_surface.as_deref())
            || !crate::crossdoc::only_promises(&ask.quote)
        {
            return None;
        }
        let at = self.ts(&ask.doc, &ask.quote)?;
        let mut wait: Option<(String, String)> = None;
        // only the reader's messages of the next few hours speak of this promise's progress
        for (ts, author, text) in self.adr.messages(&ask.doc) {
            if ts <= at
                || !self.reader_wrote(&author)
                || ts.get(..10).is_some_and(|d| d > self.as_of.as_str())
            {
                continue;
            }
            for s in chat::sentences(&text) {
                if crate::crossdoc::completes(&s) {
                    return None;
                }
                if crate::crossdoc::reports_progress(&s) && wait.is_none() {
                    wait = Some((ts.clone(), s));
                }
            }
        }
        let (ts, s) = wait?;
        let open = Ev {
            status: "open".into(),
            ..ask.clone()
        };
        if self.cross_doc(&open).is_some() {
            return None;
        }
        Some(
            json!({"state": "open", "basis": basis::DONE_NOT_SHOWN, "date": cslice(&ts, 0, 10), "at": ts, "doc_id": ask.doc,
                    "reply": cslice(&s, 0, 200), "derived": true}),
        )
    }
}

/// A9F-3: how far after the promise a mail or message that carries the document is read (days), as XD-1.
const SENT_DAYS: i64 = crate::crossdoc::XD_DAYS;

/// XC-2: how many days after the promise the reader's message informing the person keeps it.
const INFORM_DAYS: i64 = 3;

/// XC-2: a greeting to a group (`Hi all`, `Hello team`, `Dear everyone`) opens a message to everyone.
static GROUP_GREETING: crate::py::Rx = crate::py::Rx::new(
    r"^\W*(?:hi|hello|hey|dear|good\s+(?:morning|afternoon))\s+(?:all|everyone|everybody|team|folks|y[’']?all)\b",
    true,
);

impl StoreDerive<'_, '_> {
    /// The other people of a conversation document: every author line that is not the reader's.
    /// debt8-fix RX3-AC8: the conversation of `doc` is said to one person without naming them: a direct message
    /// ([`direct::one_to_one`]), or a group DM in which exactly one other person wrote (XC-3's `other_authors` counterpart).
    fn spoken_to_one(&self, doc: &str) -> bool {
        let (one, group) = self
            .adr
            .with_body(doc, |b| {
                (crate::direct::one_to_one(b), crate::direct::group_dm(b))
            })
            .unwrap_or((false, false));
        one || (group && self.other_authors(doc).len() == 1)
    }

    fn other_authors(&self, doc: &str) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for m in self.adr.messages(doc) {
            if !self.reader_wrote(&m.1) && !out.contains(&m.1) {
                out.push(m.1.clone());
            }
        }
        out
    }

    /// A9F-1 (a9-fix): a sub-ask that only serves an appointment (`let me know when you are here`, `ping me when you come down`,
    /// `I'll text you when I'm downstairs`; [`crate::followthrough::arrival_ask`]) is settled once the appointment it serves is: a
    /// meeting record of the same document (another action, milestone or event that meets, joins or talks: [`chat::attends`]) whose
    /// day (its due, else its own day) is the ask's day, stored done (basis `appointment_done`) or of a day before `as_of` (basis
    /// `appointment_past`). Without such a record nothing changes.
    fn appointment_settled(&self, ask: &Ev) -> Option<Value> {
        if !matches!(ask.kind.as_str(), "action" | "milestone")
            || !crate::followthrough::arrival_ask(&ask.quote)
        {
            return None;
        }
        let mut best: Option<(&Ev, &'static str, String)> = None;
        for &i in self.by_doc.get(&ask.doc)? {
            let m = &self.rows[i];
            if m.rec_id == ask.rec_id
                || !matches!(m.kind.as_str(), "action" | "milestone" | "event")
                || crate::followthrough::arrival_ask(&m.quote)
                || !chat::attends(&m.text)
            {
                continue;
            }
            let day = m
                .due
                .as_deref()
                .map_or_else(|| m.day.clone(), |d| cslice(d, 0, 10));
            if day != ask.day || day.as_str() > self.as_of.as_str() {
                continue;
            }
            let basis = if m.status == "done" {
                basis::APPOINTMENT_DONE
            } else if day.as_str() < self.as_of.as_str() && m.status != "cancelled" {
                basis::APPOINTMENT_PAST
            } else {
                continue;
            };
            // a stored-done record first, then a milestone (the appointment itself), then an event, over an action that mentions it
            let rank = |e: &Ev, b: &str| {
                (
                    b == basis::APPOINTMENT_DONE,
                    e.kind == "milestone",
                    e.kind != "action",
                )
            };
            if best.as_ref().is_none_or(|(e, b, _)| rank(m, basis) > rank(e, b)) {
                best = Some((m, basis, day));
            }
        }
        let (m, basis, day) = best?;
        Some(
            json!({"state": "done", "basis": basis, "date": day, "doc_id": m.doc, "rec_id": m.rec_id,
                    "reply": cslice(&m.text, 0, 200), "derived": true}),
        )
    }

    /// A9F-2 (a9-fix): the reader's promise in a chat to tell the counterpart a time (`Will let you know when I'll be by`;
    /// [`crate::followthrough::informs_time`]) is kept by the reader's later message in the same conversation (the rest of the
    /// document, then the channel's documents of the next [`crate::crossdoc::PAIR_DAYS`]) with a sentence that names a time or a day
    /// ([`crate::followthrough::states_time`]): `done`, basis `told_time`. Only in a conversation of the reader with one other
    /// person (in a channel of many the time may be told to someone else).
    fn told_time(&self, ask: &Ev) -> Option<Value> {
        if !matches!(ask.kind.as_str(), "action" | "milestone")
            || !chat::is_chat(self.adr.source_type(&ask.doc).as_deref())
            || !self.is_reader(ask.owner_eid.as_deref(), ask.owner_surface.as_deref())
            || !crate::followthrough::informs_time(&ask.quote)
        {
            return None;
        }
        let at = epoch(&self.ts(&ask.doc, &ask.quote)?)?;
        let others = self.other_authors(&ask.doc);
        let [other] = others.as_slice() else {
            return None;
        };
        let who = crate::crossdoc::author_key(other);
        let start = crate::my_asks::day_number(&ask.day)?;
        let mut docs: Vec<String> = vec![ask.doc.clone()];
        if let Some(c) = self.channel(&ask.doc) {
            for (d, k) in self.docs_of_channel(&c) {
                if k != ask.doc
                    && d.as_str() >= ask.day.as_str()
                    && d.as_str() <= self.as_of.as_str()
                    && crate::my_asks::day_number(&d).is_some_and(|n| n - start <= crate::crossdoc::PAIR_DAYS)
                {
                    docs.push(k);
                }
            }
        }
        for k in docs {
            if k != ask.doc
                && self
                    .other_authors(&k)
                    .iter()
                    .any(|a| crate::crossdoc::author_key(a) != who)
            {
                continue;
            }
            for (ts, author, text) in self.adr.messages(&k) {
                if !self.reader_wrote(&author)
                    || epoch(&ts).is_none_or(|t| t <= at)
                    || ts.get(..10).is_some_and(|d| d > self.as_of.as_str())
                {
                    continue;
                }
                if let Some(sent) = chat::sentences(&text)
                    .into_iter()
                    .find(|s| crate::followthrough::states_time(s))
                {
                    return Some(
                        json!({"state": "done", "basis": basis::TOLD_TIME, "date": cslice(&ts, 0, 10), "at": ts,
                                       "doc_id": k, "reply": cslice(&sent, 0, 200), "derived": true}),
                    );
                }
            }
        }
        None
    }

    /// XC-2: the words that name the recipient of an informing promise (lower case; empty for a group). debt7-fix CW-AF3: a first name
    /// alone does not name the person: it stands for the one person of the registry with that first name (their full name must be in
    /// the conversation), and for nobody (`None`) when none or several go by it.
    fn recipient_name(&self, rec: &crate::followthrough::Recipient) -> Option<BTreeSet<String>> {
        use crate::followthrough::Recipient;
        let Recipient::Person(n) = rec else {
            return Some(BTreeSet::new());
        };
        let name: BTreeSet<String> = n
            .split(|c: char| !c.is_alphanumeric())
            .filter(|w| w.chars().count() >= 2)
            .map(str::to_lowercase)
            .collect();
        if name.len() != 1 {
            return Some(name);
        }
        self.registry_people()
            .full_name_of(n.trim())
            .map(|w| w.into_iter().collect())
    }

    /// DP-1: the people of the registry, read on first use.
    fn registry_people(&self) -> &crate::objects::People {
        self.objects.get_or_init(|| {
            crate::objects::People::from_rows(
                &self
                    .rt
                    .store
                    .query(crate::objects::PEOPLE_SQL, &[])
                    .unwrap_or_default(),
            )
        })
    }

    /// XC-2 (asks-fix-a3): the reader's promise to inform someone (`I'll let him know`, recorded as `<reader> will tell <X> the PIR is
    /// pushed out`; `send an email to everyone about <T>`: [`crate::followthrough::informing`]) is kept by the reader's later message,
    /// within [`INFORM_DAYS`] days and on or before `as_of`, in a conversation that includes X (its `Channel:` / `Subject:` header, its
    /// `To:` / `Cc:` or another author of it names X: a DM, a group DM, a mail), or for everyone / the team a mail of the reader to three
    /// or more people (three recipients or authors, or a `Hi all` greeting), whose own lines (no quoted lines) are not only questions
    /// and share two of the promise's topic words (all of them when it has one). `done`, basis `informed`. A promise with no topic words
    /// is not read.
    fn informed(&self, ask: &Ev) -> Option<Value> {
        use crate::followthrough::{Recipient, informing, topic_words};
        if !self.is_reader(ask.owner_eid.as_deref(), ask.owner_surface.as_deref()) {
            return None;
        }
        let lower_first = |t: &str| {
            let mut c = t.trim_start().chars();
            c.next()
                .map(|f| f.to_lowercase().chain(c).collect::<String>())
                .unwrap_or_default()
        };
        let (rec, topic) = informing(&ask.text)
            .or_else(|| informing(&lower_first(&ask.text)))
            .or_else(|| informing(&ask.quote))?;
        if topic.is_empty() {
            return None;
        }
        let need = topic.len().min(2);
        let name = self.recipient_name(&rec)?;
        let at = self.ts(&ask.doc, &ask.quote).and_then(|t| epoch(&t));
        let start = crate::my_asks::day_number(&ask.day)?;
        for (day, k) in self.docs_between(&ask.day, &|_| true) {
            let st = self.source_type_of(&k);
            let mail = addressee::is_mail(st.as_deref());
            if !(mail || chat::is_chat(st.as_deref())) {
                continue;
            }
            let others = self.other_authors(&k);
            let recipients = self
                .adr
                .with_body(&k, addressee::header_recipients)
                .flatten()
                .unwrap_or_default();
            let with_x = match &rec {
                Recipient::Person(_) => self.conversation_names(&k, &name, &others, &recipients),
                Recipient::Group => mail,
            };
            if !with_x {
                continue;
            }
            for (ts, author, text) in self.adr.messages(&k) {
                let Some(n) = crate::my_asks::day_number(cslice(&ts, 0, 10).as_str()) else {
                    continue;
                };
                if !self.reader_wrote(&author)
                    || n - start > INFORM_DAYS
                    || ts.get(..10).is_some_and(|d| d > self.as_of.as_str())
                    || !self.after_ask(ask, at, &day, Some(&ts))
                {
                    continue;
                }
                let own = crate::chat::own_part(&text);
                let sents = chat::sentences(&own);
                // debt7-fix CW-AF3: a question or another promise (`I'll fill you in on it tomorrow`) informs nobody yet
                let told: Vec<&String> = sents
                    .iter()
                    .filter(|x| !x.trim_end().ends_with('?') && !crate::promise::first_person_promise(x))
                    .collect();
                if told.is_empty() {
                    continue;
                }
                if matches!(rec, Recipient::Group)
                    && recipients.len() < 3
                    && others.len() < 3
                    && !GROUP_GREETING.found(&own)
                {
                    continue;
                }
                let said: String = told.iter().map(|x| x.as_str()).collect::<Vec<_>>().join(" ");
                if topic_words(&said, &name).intersection(&topic).count() < need {
                    continue;
                }
                return Some(
                    json!({"state": "done", "basis": basis::INFORMED, "date": cslice(&ts, 0, 10), "at": ts,
                                   "doc_id": k, "reply": cslice(sents[0].as_str(), 0, 200), "derived": true}),
                );
            }
        }
        None
    }

    /// XC-2: does the conversation of `doc` include the person named by `name` (every word of it in the `Channel:` / `Subject:` header,
    /// the other authors or the `To:` / `Cc:` recipients)?
    fn conversation_names(
        &self,
        doc: &str,
        name: &BTreeSet<String>,
        others: &[String],
        recipients: &[String],
    ) -> bool {
        let head = self
            .adr
            .with_body(doc, |b| {
                b.lines()
                    .take(12)
                    .take_while(|l| !l.trim().is_empty())
                    .filter(|l| l.starts_with("Channel:") || l.starts_with("Subject:"))
                    .collect::<Vec<_>>()
                    .join(" ")
            })
            .unwrap_or_default();
        let words: BTreeSet<String> = format!("{head} {} {}", others.join(" "), recipients.join(" "))
            .split(|c: char| !c.is_alphanumeric())
            .map(str::to_lowercase)
            .collect();
        !name.is_empty() && name.is_subset(&words)
    }

    /// A9F-3 (a9-fix): the reader's promise to send or get a document to a person (`I will have the doc to you today`, `will send
    /// you the budget deck`; [`crate::followthrough::delivery`]) is kept by a later item of the reader to that person within
    /// [`SENT_DAYS`] that carries a document of the same kind ([`crate::followthrough::carries`]):
    /// - a mail the reader wrote (its first message is the reader's) whose subject carries it and that is addressed to the person:
    ///   its `To:` / `Cc:` names them, or its subject names their login or their full name (an empty body still counts: the
    ///   document is the attachment);
    /// - a message of the reader in a conversation with that person alone (the promise's own conversation or a direct one) whose
    ///   first line carries it and hands it over (a link, `here's`, `attached`, `sharing`: [`crate::followthrough::hands_over`]).
    ///
    /// The person is the one other author of the promise's conversation. `done`, basis `doc_sent`.
    #[allow(clippy::too_many_lines)] // one pass over the window: mails, then conversations
    fn doc_sent(&self, ask: &Ev) -> Option<Value> {
        use crate::followthrough::{carries, delivery, hands_over};
        if !matches!(ask.kind.as_str(), "action" | "milestone")
            || !self.is_reader(ask.owner_eid.as_deref(), ask.owner_surface.as_deref())
        {
            return None;
        }
        let (kind, quals) = delivery(&ask.quote).or_else(|| delivery(&ask.text))?;
        let at = self.ts(&ask.doc, &ask.quote).and_then(|t| epoch(&t));
        let others = self.other_authors(&ask.doc);
        let [other] = others.as_slice() else {
            return None;
        };
        let key = crate::crossdoc::author_key(other);
        // the person's login: their address in an author line of the conversation (`Marr, Ysolde <ymarr@x>`), else the key
        let login = self
            .adr
            .with_body(&ask.doc, |b| {
                b.lines().find_map(|l| {
                    let i = l.find(other.as_str())?;
                    let rest = l[i + other.len()..].trim_start();
                    let rest = rest.strip_prefix('<')?;
                    let at = rest.find('@')?;
                    Some(rest[..at].trim().to_lowercase())
                })
            })
            .flatten()
            .unwrap_or_else(|| key.clone());
        // the person's name words from the author line (`Marr, Ysolde <ymarr@x>` -> marr, ysolde)
        let name: Vec<String> = other
            .split('<')
            .next()
            .unwrap_or("")
            .split(|c: char| !c.is_alphanumeric())
            .filter(|w| w.chars().count() >= 2)
            .map(str::to_lowercase)
            .collect();
        let names_person = |text: &str| {
            let toks: BTreeSet<String> = tks_search::tokens::tokenize(text)
                .into_iter()
                .map(|w| w.to_lowercase())
                .collect();
            (login.chars().count() >= 4 && toks.contains(&login))
                || (name.len() >= 2 && name.iter().all(|w| toks.contains(w)))
        };
        let start = crate::my_asks::day_number(&ask.day)?;
        let conv = self.channel(&ask.doc);
        for (day, k) in self.docs_between(&ask.day, &|_| true) {
            if crate::my_asks::day_number(&day).is_none_or(|n| n - start > SENT_DAYS) {
                continue;
            }
            // a document without records of its own has no source type in the addressee lookup: the catalog's head has it
            let st = self.source_type_of(&k);
            let msgs = self.adr.messages(&k);
            if addressee::is_mail(st.as_deref()) && k != ask.doc {
                let Some(first) = msgs.iter().min_by_key(|m| epoch(&m.0)) else {
                    continue;
                };
                if !self.reader_wrote(&first.1) || !self.after_ask(ask, at, &day, Some(&first.0)) {
                    continue;
                }
                let subject = self
                    .adr
                    .with_body(&k, crate::crossdoc::subject_of)
                    .unwrap_or_default();
                let to = self
                    .adr
                    .with_body(&k, addressee::header_recipients)
                    .flatten()
                    .unwrap_or_default()
                    .join(" ");
                if carries(&subject, kind, &quals) && (names_person(&to) || names_person(&subject)) {
                    return Some(
                        json!({"state": "done", "basis": basis::DOC_SENT, "date": cslice(&first.0, 0, 10), "at": first.0,
                                       "doc_id": k, "reply": cslice(&subject, 0, 200), "derived": true}),
                    );
                }
                continue;
            }
            if !chat::is_chat(st.as_deref()) {
                continue;
            }
            let with_person = (k == ask.doc || (conv.is_some() && self.channel(&k) == conv) || {
                let o = self.other_authors(&k);
                !o.is_empty() && o.iter().all(|a| crate::crossdoc::author_key(a) == key)
            }) && self
                .other_authors(&k)
                .iter()
                .all(|a| crate::crossdoc::author_key(a) == key);
            if !with_person {
                continue;
            }
            for (ts, author, text) in &msgs {
                if !self.reader_wrote(author) || !self.after_ask(ask, at, &day, Some(ts)) {
                    continue;
                }
                let Some(line) = text.lines().map(str::trim).find(|l| !l.is_empty()) else {
                    continue;
                };
                if carries(line, kind, &quals) && hands_over(line) {
                    return Some(
                        json!({"state": "done", "basis": basis::DOC_SENT, "date": cslice(ts, 0, 10), "at": ts,
                                       "doc_id": k, "reply": cslice(line, 0, 200), "derived": true}),
                    );
                }
            }
        }
        None
    }
}

/// RX-1: the name words of a person's surface (`Lee, Dana <dlee@example.com>` -> `lee`, `dana`): capitalised words of three letters or
/// more, lower-cased, the mail address left out.
fn name_words(surface: &str) -> BTreeSet<String> {
    let head = surface.split('<').next().unwrap_or("");
    head.split(|c: char| !(c.is_alphabetic() || c == '\'' || c == '-'))
        .filter(|w| w.chars().count() >= 3 && w.chars().next().is_some_and(char::is_uppercase))
        .map(str::to_lowercase)
        .collect()
}

/// RX-6: a surface written as one person's `Last, First` (`Lee, Dana`, `Varga-Lind, Osric`): two capitalised words around one comma.
fn last_first(surface: &str) -> bool {
    let cap = |w: &str| {
        let w = w.trim();
        !w.is_empty()
            && !w.contains(' ')
            && w.chars().next().is_some_and(char::is_uppercase)
            && w.chars().all(|c| c.is_alphabetic() || c == '-' || c == '\'')
    };
    matches!(surface.split_once(','), Some((a, b)) if !b.contains(',') && cap(a) && cap(b))
}

#[cfg(test)]
mod accessor_tests {
    /// debt8-fix DUP-ACC, class `class_registry_people_has_one_accessor`: one accessor had two names (`people()`, a one-line wrapper of
    /// `registry_people()`, which RX-1 / RX-6 called while PEOPLE-1 / CW-AF3 called the other). The guard: this module defines the
    /// registry's people accessor once, and no method of it only forwards to another accessor of the people.
    #[test]
    fn class_registry_people_has_one_accessor() {
        let src = include_str!("evidence.rs");
        let defs: Vec<&str> = src
            .lines()
            .filter(|l| l.trim_start().starts_with("fn ") && l.contains("-> &crate::objects::People"))
            .collect();
        assert_eq!(defs.len(), 1, "accessors of the registry's people: {defs:?}");
        assert!(defs[0].contains("fn registry_people(&self)"), "{defs:?}");
    }
}

#[cfg(test)]
mod epoch_tests {
    /// D44, class `class_iso_times_out_of_range_are_refused_never_panic` (the message-time reader of the ask evidence): a time with
    /// an out-of-range month or day (`day_number`) or hour 24 / minute 60 / second 60 is no time (`None`, never a panic, never rolled
    /// into the next day); the last second of 2030 in `Z` and an offset, a leap day, and a date without a time read as before.
    #[test]
    fn class_iso_times_out_of_range_are_refused_never_panic() {
        for bad in [
            "2030-00-10T12:00:00Z",
            "2030-13-10T12:00:00Z",
            "2030-05-32T12:00:00Z",
            "2029-02-29T12:00:00Z",
            "2030-02-30T12:00:00Z",
            "2030-04-31T12:00:00-07:00",
            "2030-06-15T24:00:00Z",
            "2030-06-15T23:60:00Z",
            "2030-06-15T23:59:60+02:00",
        ] {
            assert_eq!(
                std::panic::catch_unwind(|| super::epoch(bad)).ok(),
                Some(None),
                "{bad}"
            );
        }
        // the reader counts from its own day origin, so the near-misses are checked relative to each other
        let e = |t: &str| super::epoch(t).unwrap();
        assert_eq!(e("2030-12-31T23:59:59Z") - e("2030-12-31"), 86_399);
        assert_eq!(e("2030-12-31T15:59:59-08:00"), e("2030-12-31T23:59:59Z"));
        assert_eq!(e("2028-03-01") - e("2028-02-29"), 86_400);
    }
}
