//! Class-level regression tests of LR-1 and LR-2 (rust-port-common "CLASS-LEVEL REGRESSION TESTS"; blind audit #6, retrieval class
//! 1: a later reply stored as its own document).
//!
//! LR-1: a chat document that matches the question, of any length, brings the LATER documents of its conversation that never name the
//! topic: in a direct conversation (a DM or group DM) its reply (the next documents up to one business day later) and, up to a week
//! later, a document that shares an identifier or four content words with it; in a channel, a document of the next business day that
//! shares a participant (an author, or a person one of them `@`-mentions) and an identifier or words, ranked by its own words. A fake
//! read side: chat documents written as the Slack source writes them (header block, `--- Name <login@host> @ time` message headers),
//! `recall.conversation` answered with the real link test ([`later::Link`]), commitment rows, word search like the store's.
//!
//! LR-2: a question about nothing but a person (`What is <name> working on?`) brings the person's own newest records to its first page
//! though rows that merely name the person crowd every search. Invented names, years 2029-2031.
#![allow(
    clippy::unwrap_used,
    clippy::panic,
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::too_many_lines,
    clippy::needless_pass_by_value,
    clippy::format_push_string,
    clippy::many_single_char_names
)] // a test fails by panicking; generated rows
use super::*;

const READER: &str = "rkell";
const READER_HEADER: &str = "Kell, Rhea <rkell@example.com>";

struct Doc {
    id: String,
    channel: String,
    date: String,
    text: String,
}

#[derive(Default)]
struct Store {
    docs: Vec<Doc>,
    rows: Vec<Value>,
}

impl Store {
    /// A chat document: its messages `(author header, text)` and its rows.
    fn add(
        &mut self,
        id: &str,
        channel: &str,
        date: &str,
        header: &str,
        msgs: &[(&str, &str)],
        rows: &[&str],
    ) {
        let mut text = format!(
            "Source: slack\nId: sl-{channel}-x\nSubject: {header}: {}\nDate: {date}\nChannel: {header}\n\n",
            msgs[0].1
        );
        for (who, t) in msgs {
            text.push_str(&format!("--- {who} @ {date}T10:00:00-08:00\n{t}\n\n"));
        }
        self.docs.push(Doc {
            id: id.into(),
            channel: channel.into(),
            date: date.into(),
            text,
        });
        for (i, t) in rows.iter().enumerate() {
            self.rows.push(json!({"kind": "commitment", "id": format!("{id}#{i}"), "doc_id": id, "doc_date": date,
                                  "doc_title": format!("chat {id}"), "text": t, "quote": "", "status": "open", "record_kind": "action", "flags": []}));
        }
    }
}

fn signed(a: &str, b: &str) -> i64 {
    let p = |d: &str| chrono::NaiveDate::parse_from_str(d, "%Y-%m-%d").unwrap();
    (p(b) - p(a)).num_days()
}

impl Api for Store {
    fn call(&self, op: &str, req: &Value) -> Result<Value, TksError> {
        let lim = req.get("limit").and_then(Value::as_u64).unwrap_or(10) as usize;
        Ok(match op {
            "facts.search" => {
                let words: Vec<String> = toks(s(req, "text"))
                    .iter()
                    .filter(|w| !cues().stop.contains(*w))
                    .map(|w| stem(w))
                    .collect();
                if words.is_empty() {
                    return Ok(json!({"total": 0, "rows": []}));
                }
                let all = s(req, "match") == "all";
                let doc = req
                    .get("doc")
                    .and_then(Value::as_array)
                    .and_then(|a| a.first())
                    .and_then(Value::as_str);
                let as_of = if s(req, "until").is_empty() {
                    s(req, "as_of")
                } else {
                    s(req, "until")
                };
                let mut hits: Vec<(usize, &Value)> = self
                    .rows
                    .iter()
                    .map(|r| {
                        let rw = row_stems(r);
                        (words.iter().filter(|w| rw.contains(*w)).count(), r)
                    })
                    .filter(|(hit, r)| {
                        (if all { *hit == words.len() } else { *hit > 0 })
                            && doc.is_none_or(|d| d == s(r, "doc_id"))
                            && (as_of.is_empty() || s(r, "doc_date") <= as_of)
                    })
                    .collect();
                hits.sort_by_key(|h| std::cmp::Reverse(h.0));
                let n = hits.len();
                json!({"total": n, "rows": hits.into_iter().take(lim).map(|(_, r)| r.clone()).collect::<Vec<_>>()})
            }
            "commitments.query" => {
                let docs: Vec<&str> = req
                    .get("doc")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .collect();
                let out: Vec<Value> = self
                    .rows
                    .iter()
                    .filter(|r| docs.contains(&s(r, "doc_id")))
                    .take(lim)
                    .map(|r| {
                        json!({"rec_id": s(r, "id"), "source_doc": s(r, "doc_id"), "doc_date": s(r, "doc_date"), "doc_title": s(r, "doc_title"),
                               "text": s(r, "text"), "quote": "", "kind": "action", "status": "open"})
                    })
                    .collect();
                json!({"commitments": out})
            }
            source::CONVERSATION_OP => {
                let days = req.get("days").and_then(Value::as_i64).unwrap_or(0);
                let later_days = req
                    .get("later_days")
                    .and_then(Value::as_i64)
                    .unwrap_or(0)
                    .max(days);
                let as_of = s(req, "as_of").to_string();
                let asked: Vec<&str> = req["docs"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .filter_map(Value::as_str)
                    .collect();
                let docs: Vec<Value> = self
                    .docs
                    .iter()
                    .filter(|d| asked.contains(&d.id.as_str()))
                    .map(|d| {
                        let link = later::Link::of(&d.text, READER);
                        let mut near: Vec<&Doc> = self
                            .docs
                            .iter()
                            .filter(|n| {
                                let g = signed(&d.date, &n.date);
                                n.id != d.id
                                    && n.channel == d.channel
                                    && g >= -days
                                    && g <= later_days
                                    && (as_of.is_empty() || n.date <= as_of)
                            })
                            .collect();
                        near.sort_by(|a, b| a.date.cmp(&b.date).then(a.id.cmp(&b.id)));
                        let near: Vec<Value> = near
                            .into_iter()
                            .map(|n| {
                                let (people, words, ids) = link.shared(&n.text);
                                let a: Vec<String> = later::authors(&n.text).into_iter().map(|(l, _)| l).collect();
                                json!({"doc_id": n.id, "date": n.date, "authors": a, "messages": n.text.matches("\n--- ").count(),
                                       "shared_people": people, "shared_words": words, "shared_ids": ids})
                            })
                            .collect();
                        let a: Vec<String> = later::authors(&d.text).into_iter().map(|(l, _)| l).collect();
                        json!({"doc_id": d.id, "date": d.date, "channel": d.channel, "direct": !d.text.contains("Channel: #"),
                               "authors": a, "messages": d.text.matches("\n--- ").count(), "neighbours": near})
                    })
                    .collect();
                json!({"docs": docs, "reader": READER})
            }
            _ => json!({"rows": [], "values": [], "matches": [], "commitments": [], "asks": [], "items": []}),
        })
    }
}

fn ask(st: &dyn Api, q: &str, as_of: &str) -> Value {
    recall(
        st,
        &json!({"question": q, "as_of": as_of, "debug": true})
            .as_object()
            .cloned()
            .unwrap(),
    )
    .unwrap()
}

/// (claim, the document it continues) of every row on the first page
fn page_rows(p: &Value) -> Vec<(String, String)> {
    p["groups"]
        .as_array()
        .into_iter()
        .flatten()
        .flat_map(|g| g["rows"].as_array().cloned().unwrap_or_default())
        .map(|r| {
            (
                r["claim"].as_str().unwrap_or("").to_string(),
                r[CONTEXT_KEY].as_str().unwrap_or("").to_string(),
            )
        })
        .collect()
}

const PEOPLE: [(&str, &str); 6] = [
    ("Varga, Odile <odvar@example.com>", "Odile Varga"),
    ("Okafor, Teju <tejok@example.com>", "Teju Okafor"),
    ("Lind, Maren <malin@example.com>", "Maren Lind"),
    ("Usk, Bram <brusk@example.com>", "Bram Usk"),
    ("Holm, Ilse <ilsho@example.com>", "Ilse Holm"),
    ("Pell, Quentin <quenp@example.com>", "Quentin Pell"),
];

struct Case {
    q: String,
    st: Store,
    /// the later rows that must be on the first page, marked as continuing the matching document
    want: Vec<(String, String)>,
    /// rows that must not be on the first page
    not: Vec<String>,
}

/// The matching document's messages: `n` messages that name the topic (a long document is a conversation of its own).
fn talk(n: usize, who: &'static str, topic: &str, extra: &str) -> Vec<(&'static str, String)> {
    (0..n)
        .map(|k| {
            if k % 2 == 0 {
                (who, format!("Where are we on the {topic}? {extra} part {k}"))
            } else {
                (READER_HEADER, format!("Looking at the {topic} now, part {k}"))
            }
        })
        .collect()
}

/// The six surfaces of LR-1: (0) a DM, a long matching document on a Friday and its reply on the Monday; (1) a group DM, the reply in
/// a thread document of the same day that shares one word with the matching row; (2) a DM, a document five days later that shares a
/// ticket id; (3) a DM, a document six days later that shares four content words; (4) a channel thread and the channel's day
/// document by another author who `@`-mentions the thread's author (a participant, no shared author); (5) a group DM, a long matching
/// document and a document four days later that shares a review id.
fn case(v: usize, filler: usize) -> Case {
    let (who, name) = PEOPLE[v];
    let first = name.split(' ').next().unwrap();
    let year = 2029 + (v % 3);
    let topic = [
        "sorrel ledger",
        "basalt importer",
        "quill canary",
        "marrow quota",
        "larch export",
        "fjord digest",
    ][v];
    let t0 = topic.split(' ').next().unwrap();
    let (w0, w1, w2, w3) = [
        ("cutover", "signoff", "midnight", "bakeoff"),
        ("scoping", "estimate", "rotation", "handover"),
        ("rollback", "alarm", "regional", "pager"),
        ("budget", "headcount", "forecast", "savings"),
        ("retention", "purge", "schedule", "archive"),
        ("weekly", "rollout", "template", "ownership"),
    ][v];
    let ticket = format!("V{}4091{v}77", 3 + v);
    let review = format!("RV-{}88{v}1203", 4 + v);
    let mut st = Store::default();
    let chan = format!("D0LR{v}AAA");
    let dm = format!("DM with {name}");
    let (q, mut want, mut not) = (format!("Where are we on the {topic}?"), Vec::new(), Vec::new());
    // (matching document, channel, date, header, direct)
    let (anchor, achan, adate, header, direct);
    match v {
        0 => {
            // 2029-03-09 is a Friday
            (anchor, achan, adate, header, direct) = (
                "lr0-a".to_string(),
                chan.clone(),
                "2029-03-09".to_string(),
                dm.clone(),
                true,
            );
            let m = talk(6, who, topic, &format!("the {w0} needs a {w1}"));
            let m: Vec<(&str, &str)> = m.iter().map(|(a, b)| (*a, b.as_str())).collect();
            st.add(
                &anchor,
                &achan,
                &adate,
                &header,
                &m,
                &[&format!("{first} asks whether the {topic} {w0} has a {w1} yet.")],
            );
            let f = format!("{first} gave the {w1} after the weekend; nothing else is pending.");
            st.add(
                "lr0-b",
                &achan,
                "2029-03-12",
                &header,
                &[(who, "done, signed it this morning")],
                &[&f],
            );
            want.push((f, anchor.clone()));
        }
        1 => {
            (anchor, achan, adate, header, direct) = (
                "lr1-a".to_string(),
                chan.clone(),
                format!("{year}-05-14"),
                format!("Group DM with {name}, Bram Usk"),
                true,
            );
            let m = talk(5, who, topic, &format!("has the {w0} been done"));
            let m: Vec<(&str, &str)> = m.iter().map(|(a, b)| (*a, b.as_str())).collect();
            st.add(
                &anchor,
                &achan,
                &adate,
                &header,
                &m,
                &[&format!(
                    "{first} asks whether the {topic} has been through {w0}."
                )],
            );
            let f = format!("Ines starts after her {w2} ends and gives an {w1} once the {w0} is written.");
            st.add(
                "lr1-b",
                &achan,
                &adate,
                &header,
                &[(PEOPLE[3].0, "Yes, that is covered."), (who, "thanks")],
                &[&f],
            );
            want.push((f, anchor.clone()));
        }
        2 => {
            (anchor, achan, adate, header, direct) = (
                "lr2-a".to_string(),
                chan.clone(),
                format!("{year}-07-06"),
                dm.clone(),
                true,
            );
            st.add(
                &anchor,
                &achan,
                &adate,
                &header,
                &[
                    (
                        who,
                        &format!("the {topic} customer ticket {ticket} is waiting on us"),
                    ),
                    (READER_HEADER, "will look"),
                ],
                &[&format!(
                    "{first} reports the {topic} ticket {ticket} waits on the reader."
                )],
            );
            st.add(
                "lr2-gap",
                &achan,
                &format!("{year}-07-08"),
                &header,
                &[(who, "lunch?")],
                &[],
            );
            let f = format!("{ticket} was answered and closed by {first}.");
            st.add(
                "lr2-b",
                &achan,
                &format!("{year}-07-11"),
                &header,
                &[(who, &format!("closed {ticket}, sent the reply"))],
                &[&f],
            );
            want.push((f, anchor.clone()));
        }
        3 => {
            (anchor, achan, adate, header, direct) = (
                "lr3-a".to_string(),
                chan.clone(),
                format!("{year}-09-02"),
                dm.clone(),
                true,
            );
            let words = format!("the {w0} {w1} {w2} {w3} plan");
            let m = talk(6, who, topic, &words);
            let m: Vec<(&str, &str)> = m.iter().map(|(a, b)| (*a, b.as_str())).collect();
            st.add(
                &anchor,
                &achan,
                &adate,
                &header,
                &m,
                &[&format!("{first} asks for the {topic} {w0} plan.")],
            );
            st.add(
                "lr3-gap",
                &achan,
                &format!("{year}-09-05"),
                &header,
                &[(who, "running late")],
                &[],
            );
            let f = format!("The {w0} plan was approved with the {w1} {w2} numbers.");
            st.add(
                "lr3-b",
                &achan,
                &format!("{year}-09-08"),
                &header,
                &[(who, &format!("approved: {w0} {w1} {w2} {w3} all fine"))],
                &[&f],
            );
            want.push((f, anchor.clone()));
        }
        4 => {
            let ch = format!("C0LR{v}BBB");
            (anchor, achan, adate, header, direct) = (
                "lr4-thread".to_string(),
                ch.clone(),
                format!("{year}-10-19"),
                format!("#{t0}-ops"),
                false,
            );
            st.add(
                &anchor,
                &achan,
                &adate,
                &header,
                &[
                    (READER_HEADER, &format!("@{name} any {topic} to review tomorrow?")),
                    (who, "nothing this week"),
                    (READER_HEADER, "ok"),
                ],
                &[&format!("{first} decided there is no {topic} review tomorrow.")],
            );
            let f = format!("The reader proposed another {t0} candidate for the review.");
            st.add(
                "lr4-day",
                &achan,
                &adate,
                &header,
                &[
                    (PEOPLE[(v + 1) % 6].0, &format!("@{name} should be fixed now")),
                    (READER_HEADER, "how about the other one for review"),
                ],
                &[&f],
            );
            want.push((f, anchor.clone()));
        }
        _ => {
            (anchor, achan, adate, header, direct) = (
                "lr5-a".to_string(),
                chan.clone(),
                format!("{year}-11-14"),
                format!("Group DM with {name}, Ilse Holm"),
                true,
            );
            let m = talk(6, who, topic, &format!("review {review} is up"));
            let m: Vec<(&str, &str)> = m.iter().map(|(a, b)| (*a, b.as_str())).collect();
            st.add(
                &anchor,
                &achan,
                &adate,
                &header,
                &m,
                &[&format!("{first} put the {topic} change up for review.")],
            );
            st.add(
                "lr5-gap",
                &achan,
                &format!("{year}-11-16"),
                &header,
                &[(who, "coffee?")],
                &[],
            );
            let f = format!("{review} merged after the second approval.");
            st.add(
                "lr5-b",
                &achan,
                &format!("{year}-11-18"),
                &header,
                &[(who, &format!("{review} merged"))],
                &[&f],
            );
            want.push((f, anchor.clone()));
        }
    }
    let day = chrono::NaiveDate::parse_from_str(&adate, "%Y-%m-%d").unwrap();
    let shift = |n: i64| (day + chrono::Duration::days(n)).to_string();
    // near misses, each sharing the matching document's id and words: (a) the same conversation nine days later; (b) another
    // conversation on the same day; (c) after `as_of`
    let shared_text = format!("about {ticket} {review} {w0} {w1} {w2} {w3}");
    let far = format!("A later note on the {w0} {w1} for {first}.");
    st.add(
        &format!("nm{v}-far"),
        &achan,
        &shift(9),
        &header,
        &[(who, &shared_text)],
        &[&far],
    );
    not.push(far);
    let other = format!("Notes on the {w0} {w1} in another conversation.");
    st.add(
        &format!("nm{v}-other"),
        &format!("D0NM{v}ZZZ"),
        &adate,
        &dm,
        &[(who, &shared_text)],
        &[&other],
    );
    not.push(other);
    if direct {
        // (d) the same conversation four days later, sharing nothing with it
        let quiet = format!("{first} booked the offsite room.");
        st.add(
            &format!("nm{v}-quiet"),
            &achan,
            &shift(4),
            &header,
            &[(who, "room booked for the offsite")],
            &[&quiet],
        );
        not.push(quiet);
    } else {
        // (e) the next business day with the words and ids but no participant in common; (f) two business days later with them
        let stranger = format!("A {w0} {w1} remark in the channel.");
        st.add(
            &format!("nm{v}-stranger"),
            &achan,
            &shift(1),
            &header,
            &[("Nadal, Yvo <yvopa@example.com>", &shared_text)],
            &[&stranger],
        );
        not.push(stranger);
        let late = format!("The {w0} {w1} came up again for {first}.");
        st.add(
            &format!("nm{v}-late"),
            &achan,
            &shift(5),
            &header,
            &[(who, &shared_text)],
            &[&late],
        );
        not.push(late);
        // (g) the next day by the same author with the ids and words: a channel's next day holds other conversations
        let next = format!("{first} posted about the {w0} {w1} next morning.");
        st.add(
            &format!("nm{v}-next"),
            &achan,
            &shift(1),
            &header,
            &[(who, &shared_text)],
            &[&next],
        );
        not.push(next);
    }
    for g in 0..filler {
        st.add(
            &format!("fill-{v}-{g}"),
            &format!("C0FL{g}XYZ"),
            &shift(-(g as i64 % 20) - 10),
            "#elsewhere",
            &[("Xanth, Ora <oxanth@example.com>", "unrelated")],
            &[&format!("Someone mentioned the {t0} {g} in passing.")],
        );
    }
    Case { q, st, want, not }
}

/// LR-1 `class_a_chat_conversation_brings_its_later_state`: six surfaces (a DM reply after a weekend to a long document, a group DM
/// thread reply sharing one word, a DM document five days later sharing a ticket id, one six days later sharing four words, a
/// channel's day document whose author `@`-mentions the thread's author, a group DM document four days after a long one sharing a
/// review id), each with the later row on the first page marked as continuing the matching document. Near misses never brought: the
/// same conversation nine days later, another conversation the same day (both sharing ids and words), a direct conversation's
/// document four days later sharing nothing, a channel document of the next day by a stranger or by the same author (with the ids
/// and words), a channel document five days later. Growth: 0 / 30 unrelated documents holding a question word.
#[test]
fn class_a_chat_conversation_brings_its_later_state() {
    let mut bad = Vec::new();
    for v in 0..6 {
        for filler in [0usize, 30] {
            let c = case(v, filler);
            let year = 2029 + (v % 3);
            let p = ask(&c.st, &c.q, &format!("{year}-12-31"));
            let rows = page_rows(&p);
            for (t, from) in &c.want {
                if !rows.iter().any(|(x, f)| x == t && f == from) {
                    bad.push(format!(
                        "v{v} g{filler} {:?}: {t:?} (continues {from}) not on the first page: {rows:?}",
                        c.q
                    ));
                }
            }
            for t in &c.not {
                if rows.iter().any(|(x, _)| x == t) {
                    bad.push(format!("v{v} g{filler} {:?}: near miss {t:?} brought", c.q));
                }
            }
            // the later document after `as_of` is not brought
            let before =
                c.st.docs
                    .iter()
                    .find(|d| c.want.iter().any(|w| w.1 == d.id))
                    .map(|d| d.date.clone())
                    .unwrap();
            let p = ask(&c.st, &c.q, &before);
            for (t, _) in &c.want {
                let later_doc =
                    c.st.rows
                        .iter()
                        .find(|r| s(r, "text") == t)
                        .map(|r| s(r, "doc_date").to_string())
                        .unwrap();
                if later_doc > before && page_rows(&p).iter().any(|(x, _)| x == t) {
                    bad.push(format!("v{v} g{filler}: {t:?} brought before it was written"));
                }
            }
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

/// The same pages twice, and the same page whatever order the store keeps its documents in: the later documents are chosen by the
/// store's order and the link counts only.
#[test]
fn class_later_state_is_deterministic() {
    let plain = |st: &Store, q: &str| {
        recall(
            st,
            &json!({"question": q, "as_of": "2031-12-31"})
                .as_object()
                .cloned()
                .unwrap(),
        )
        .unwrap()
    };
    for v in 0..6 {
        let c = case(v, 30);
        let a = plain(&c.st, &c.q);
        let b = plain(&c.st, &c.q);
        assert_eq!(a, b, "v{v}");
        let mut r = case(v, 30);
        r.st.docs.reverse();
        let x = plain(&r.st, &r.q);
        assert_eq!(page_rows(&a), page_rows(&x), "v{v} reversed store");
    }
}

/// The link test on its own: participants by login or mention, identifiers in text and links, words without the people's names.
#[test]
fn class_later_link_reads_people_ids_and_words() {
    let a = "Channel: #ops\n\n--- Kell, Rhea <rkell@example.com> @ t\n@Odile Varga can you look at T30409177 and https://docs.example.com/MzXyQwErTy12/x the cutover budget forecast plan\n";
    let b = "Channel: #ops\n\n--- Varga, Odile <odvar@example.com> @ t\nT30409177 closed; cutover budget forecast plan signed\n";
    let c = "Channel: #ops\n\n--- Nadal, Yvo <yvopa@example.com> @ t\nOdile Varga said lunch\n";
    let l = later::Link::of(a, READER);
    let (p, w, i) = l.shared(b);
    assert_eq!(
        (p, i),
        (1, 1),
        "the mentioned author is a participant; the ticket id is shared"
    );
    assert!(w >= 4, "{w}");
    let (p, w, i) = l.shared(c);
    assert_eq!(
        (p, w, i),
        (0, 0, 0),
        "a name in plain text is no participant and no shared word"
    );
    // a document id in a link
    let d = "Channel: #x\n\n--- Usk, Bram <brusk@example.com> @ t\nrevised https://docs.example.com/MzXyQwErTy12/Other-Title\n";
    assert_eq!(l.shared(d).2, 1);
    // the reader is no shared participant
    let e = "Channel: #x\n\n--- Kell, Rhea <rkell@example.com> @ t\nhello\n";
    assert_eq!(l.shared(e).0, 0);
}

// ---------------------------------------------------------------------------------------------------------------------------------
// LR-2

struct People {
    /// (entity id, name, forms)
    people: Vec<(&'static str, &'static str, Vec<&'static str>)>,
    rows: Vec<Value>,
}

impl People {
    fn person_of(&self, who: &str) -> Option<&'static str> {
        let w = who.to_lowercase();
        self.people
            .iter()
            .find(|(id, n, f)| *id == w || n.to_lowercase() == w || f.iter().any(|x| x.to_lowercase() == w))
            .map(|e| e.0)
    }
}

impl Api for People {
    fn call(&self, op: &str, req: &Value) -> Result<Value, TksError> {
        let lim = req.get("limit").and_then(Value::as_u64).unwrap_or(10) as usize;
        Ok(match op {
            "entities.search" => {
                let m: Vec<Value> = self
                    .person_of(s(req, "text"))
                    .and_then(|id| self.people.iter().find(|p| p.0 == id))
                    .map(|(id, n, _)| json!({"entity": {"entity_id": id, "type": "Person", "name": n}, "how": "alias", "score": 1.0}))
                    .into_iter()
                    .collect();
                json!({"matches": m})
            }
            "commitments.query" => {
                let who = req
                    .get("stated_by")
                    .and_then(Value::as_str)
                    .and_then(|w| self.person_of(w));
                let mut c: Vec<&Value> = self
                    .rows
                    .iter()
                    .filter(|r| who.is_some_and(|w| self.person_of(s(r, "stated_by")) == Some(w)))
                    .collect();
                c.sort_by(|a, b| s(b, "doc_date").cmp(s(a, "doc_date")));
                let out: Vec<Value> = c
                    .into_iter()
                    .take(lim)
                    .map(|r| {
                        json!({"rec_id": s(r, "id"), "source_doc": s(r, "doc_id"), "doc_date": s(r, "doc_date"), "doc_title": s(r, "doc_title"),
                               "text": s(r, "text"), "quote": s(r, "text"), "kind": "event", "status": "done", "stated_by": s(r, "stated_by"),
                               "stated_at": s(r, "doc_date")})
                    })
                    .collect();
                json!({"commitments": out, "total": out.len()})
            }
            "facts.search" => {
                if req.get("owner").is_some() {
                    return Ok(json!({"total": 0, "rows": []}));
                }
                let words: Vec<String> = toks(s(req, "text")).iter().map(|w| stem(w)).collect();
                let all = s(req, "match") == "all";
                let mut hits: Vec<(usize, &Value)> = self
                    .rows
                    .iter()
                    .map(|r| {
                        let rw = row_stems(r);
                        (words.iter().filter(|w| rw.contains(*w)).count(), r)
                    })
                    .filter(|(hit, _)| if all { *hit == words.len() } else { *hit > 0 })
                    .collect();
                hits.sort_by_key(|h| std::cmp::Reverse(h.0));
                let n = hits.len();
                json!({"total": n, "rows": hits.into_iter().take(lim).map(|(_, r)| r.clone()).collect::<Vec<_>>()})
            }
            _ => json!({"rows": [], "values": [], "matches": [], "commitments": [], "asks": [], "items": []}),
        })
    }
}

fn prow(id: &str, doc: &str, date: &str, text: &str, by: &str) -> Value {
    json!({"kind": "commitment", "id": id, "doc_id": doc, "doc_date": date, "date": date, "doc_title": format!("thread {doc}"),
           "text": text, "status": "done", "record_kind": "event", "stated_by": by, "owner_surface": "", "flags": []})
}

const WHO: [(&str, &str, &[&str]); 3] = [
    ("ovarga", "Odile Varga", &["Odile", "Varga, Odile", "ovarga"]),
    ("tejuo", "Teju Okafor", &["Teju", "Okafor, Teju", "tejuo"]),
    ("mlind", "Maren Lind", &["Maren", "Lind, Maren", "mlind"]),
];

/// A store where `filler` older rows name the person (they crowd every search, and each says all the question asks), the person's
/// own three newest records in a ticket, a chat and a meeting summary never name them, and another person writes newer records still.
fn people(v: usize, filler: usize) -> (People, Vec<String>, Vec<String>) {
    let (_, pname, forms) = WHO[v % 3];
    let (_, _, oforms) = WHO[(v + 1) % 3];
    let year = 2029 + (v % 3);
    let first = pname.split(' ').next().unwrap();
    let mut st = People {
        people: WHO.iter().map(|(i, n, f)| (*i, *n, f.to_vec())).collect(),
        rows: Vec::new(),
    };
    for f in 0..filler.max(4) {
        let d = format!("{year}-02-{:02}", 1 + f % 20);
        st.rows.push(prow(
            &format!("f{v}x{f}"),
            &format!("ms-{v}-{f}"),
            &d,
            &format!("{first} mentioned the gorse{f} ledger."),
            "Holm, Ilse",
        ));
    }
    let mut own = Vec::new();
    for (k, (doc, text)) in [
        (
            format!("own-tk-{v}"),
            format!("Mitigated the larch{v} write failures at 00:01Z; waiting on the stream team."),
        ),
        (
            format!("own-sl-{v}"),
            format!("Increasing the quill{v} shadow mode to 50% after three clean days."),
        ),
        (
            format!("own-ms-{v}"),
            format!("Will own the marrow{v} link-up next month."),
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let d = format!("{year}-11-{:02}", 10 + k);
        st.rows
            .push(prow(&format!("o{v}x{k}"), &doc, &d, &text, forms[1]));
        own.push(text);
    }
    let mut others = Vec::new();
    for k in 0..2 {
        let text = format!("Rotated the fjord{v} keys for batch {k}.");
        st.rows.push(prow(
            &format!("x{v}x{k}"),
            &format!("sl-{v}-o{k}"),
            &format!("{year}-11-2{k}"),
            &text,
            oforms[1],
        ));
        others.push(text);
    }
    (st, own, others)
}

/// LR-2 `class_a_bare_person_question_brings_their_newest_own_records`: a question about nothing but a person, worded six ways
/// (`working on`, `been working on`, `busy with`, `on <name>'s plate`, `focused on`, with `lately`), naming them by login, name or first
/// name, has the person's three newest own records (ticket, chat, meeting; none names the person) on its first page, though older rows
/// that name the person crowd every search. Near misses: a topic question about the person (`... working on for the gorse3 ledger`)
/// brings no own records; another person's newer records are never brought. Growth: 4 / 25 crowding rows.
#[test]
fn class_a_bare_person_question_brings_their_newest_own_records() {
    let qs = [
        "What is {who} working on?",
        "What's {who} been working on?",
        "What is {who} busy with?",
        "What's on {who}'s plate?",
        "What is {who} focused on?",
        "What has {who} been working on lately?",
    ];
    let mut bad = Vec::new();
    for v in 0..6 {
        for filler in [4usize, 25] {
            let (st, own, others) = people(v, filler);
            let (pid, pname, forms) = WHO[v % 3];
            let who = [pid, pname, forms[0]][v % 3];
            let year = 2029 + (v % 3);
            let q = qs[v].replace("{who}", who);
            let p = ask(&st, &q, &format!("{year}-12-01"));
            let texts: Vec<String> = page_rows(&p).into_iter().map(|(t, _)| t).collect();
            let found = own.iter().filter(|o| texts.contains(o)).count();
            if found < 3 {
                bad.push(format!(
                    "v{v} g{filler} {q:?}: {found} of 3 own records on the first page: {texts:?}"
                ));
            }
            if others.iter().any(|o| texts.contains(o)) {
                bad.push(format!("v{v} g{filler} {q:?}: another person's record brought"));
            }
            let p = ask(
                &st,
                &format!("What is {who} working on for the gorse3 ledger?"),
                &format!("{year}-12-01"),
            );
            let own_brought = p["debug"]["people"]
                .as_array()
                .into_iter()
                .flatten()
                .any(|l| l["what"] == "own");
            if own_brought {
                bad.push(format!("v{v} g{filler}: a topic question brought own records"));
            }
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}
