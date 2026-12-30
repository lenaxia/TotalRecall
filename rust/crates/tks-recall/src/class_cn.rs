//! Class-level regression test of CN-1 (rust-port-common "CLASS-LEVEL REGRESSION TESTS"): a short chat turn that matches the question
//! brings the turns of its conversation that never name the topic (the same DM or group DM within two days; the same channel on the
//! same day when another author than the reader takes part in both). A fake read side: chat documents with a channel, a date, their
//! authors and message count (`recall.conversation` as the store answers it), commitment rows, word search like the store's.
//! Invented names, years 2029-2031.
#![allow(
    clippy::unwrap_used,
    clippy::panic,
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::too_many_lines,
    clippy::needless_pass_by_value
)] // a test fails by panicking; generated rows
use super::*;

const READER: &str = "rkell";

struct Doc {
    id: String,
    channel: String,
    date: String,
    direct: bool,
    authors: Vec<String>,
    messages: usize,
}

#[derive(Default)]
struct Store {
    docs: Vec<Doc>,
    rows: Vec<Value>,
}

impl Store {
    #[allow(clippy::too_many_arguments)]
    fn add(
        &mut self,
        id: &str,
        channel: &str,
        date: &str,
        direct: bool,
        authors: &[&str],
        messages: usize,
        texts: &[&str],
    ) {
        self.docs.push(Doc {
            id: id.into(),
            channel: channel.into(),
            date: date.into(),
            direct,
            authors: authors.iter().map(|a| (*a).to_string()).collect(),
            messages,
        });
        for (i, t) in texts.iter().enumerate() {
            self.rows.push(json!({"kind": "commitment", "id": format!("{id}#{i}"), "doc_id": id, "doc_date": date,
                                  "doc_title": format!("chat {id}"), "text": t, "quote": "", "status": "open", "record_kind": "action", "flags": []}));
        }
    }
}

fn gap(a: &str, b: &str) -> i64 {
    let p = |d: &str| chrono::NaiveDate::parse_from_str(d, "%Y-%m-%d").unwrap();
    (p(a) - p(b)).num_days().abs()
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
                        let near: Vec<Value> = self
                            .docs
                            .iter()
                            .filter(|n| n.id != d.id && n.channel == d.channel && gap(&n.date, &d.date) <= days)
                            .map(|n| json!({"doc_id": n.id, "date": n.date, "authors": n.authors, "messages": n.messages}))
                            .collect();
                        json!({"doc_id": d.id, "date": d.date, "channel": d.channel, "direct": d.direct, "authors": d.authors,
                               "messages": d.messages, "neighbours": near})
                    })
                    .collect();
                json!({"docs": docs, "reader": READER})
            }
            _ => json!({"rows": [], "values": [], "matches": [], "commitments": [], "asks": [], "items": []}),
        })
    }
}

fn ask(st: &Store, q: &str, as_of: &str) -> Value {
    recall(
        st,
        &json!({"question": q, "as_of": as_of})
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

/// One generated conversation: the question, the store, the follow-up text that must be on the first page (with the document it
/// continues), and texts that must not be.
struct Case {
    q: String,
    st: Store,
    want: Vec<(String, String)>,
    not: Vec<String>,
}

const NAMES: [(&str, &str); 6] = [
    ("odvar", "Odile Varga"),
    ("tejok", "Teju Okafor"),
    ("malin", "Maren Lind"),
    ("brusk", "Bram Usk"),
    ("ilsho", "Ilse Holm"),
    ("quenp", "Quentin Pell"),
];

/// The six surfaces of the class: (0) a DM, the follow-up the next day; (1) a DM, the request two days before the short reply;
/// (2) a channel thread and the channel's day document, same day, a shared author; (3) a group DM, same day; (4) a DM whose header
/// names no person (`DM`), the follow-up one day later; (5) a channel, the follow-up is the earlier message of the day.
fn case(v: usize, filler: usize) -> Case {
    let (login, name) = NAMES[v];
    let first = name.split(' ').next().unwrap();
    let year = 2029 + (v % 3);
    let d = |m: u32, day: u32| format!("{year}-{m:02}-{day:02}");
    let topic = [
        "sorrel ledger",
        "basalt importer",
        "quill canary",
        "marrow quota",
        "larch export",
        "fjord digest",
    ][v];
    // two words of the matching row that the question does not use: what a follow-up of the conversation shares with it
    let (c0, c1) = [
        ("midnight", "signoff"),
        ("deadline", "office"),
        ("timelines", "scoping"),
        ("tonight", "counts"),
        ("weekend", "graphs"),
        ("lunchtime", "slides"),
    ][v];
    let mut st = Store::default();
    let chan = format!("D0CN{v}AAA");
    let (q, f, anchor, achan, adate);
    match v {
        0 | 4 => {
            (anchor, achan, adate) = (format!("dm-{v}-a"), chan.clone(), d(3, 7));
            st.add(
                &anchor,
                &chan,
                &adate,
                true,
                &[READER],
                1,
                &[&format!(
                    "Reader will review the {topic} for {c1} after the {c0} cutoff."
                )],
            );
            f = format!("Reader approved it; the {c1} was due at {c0}.");
            st.add(
                &format!("dm-{v}-b"),
                &chan,
                &d(3, 8),
                true,
                &[login, READER],
                2,
                &[&f],
            );
            q = format!("What did I promise to do about the {topic}?");
        }
        1 => {
            (anchor, achan, adate) = (format!("dm-{v}-a"), chan.clone(), d(5, 4));
            f = format!("{name} asked for a sign off before the {c0} and the {c1} visit.");
            st.add(&format!("dm-{v}-b"), &chan, &d(5, 2), true, &[login], 1, &[&f]);
            st.add(
                &anchor,
                &chan,
                &adate,
                true,
                &[READER],
                1,
                &[&format!(
                    "Reader will look at the {topic} at the {c1} before the {c0}."
                )],
            );
            q = format!("When will I look at the {topic}?");
        }
        2 | 5 => {
            let ch = format!("C0CN{v}BBB");
            (anchor, achan, adate) = (format!("ch-{v}-thread"), ch.clone(), d(9, 13));
            st.add(
                &anchor,
                &ch,
                &adate,
                false,
                &[READER, login],
                2,
                &[&format!(
                    "{first} updated the {topic} items {c0} but {c1} is still needed."
                )],
            );
            f = format!("The reader is asked whether someone will help with that {c0} {c1} writing.");
            st.add(
                &format!("ch-{v}-day"),
                &ch,
                &adate,
                false,
                &["zarne", login],
                2,
                &[&f],
            );
            q = format!("What's the status of the {topic} items with {first}?");
        }
        _ => {
            (anchor, achan, adate) = (format!("gdm-{v}-a"), chan.clone(), d(11, 20));
            st.add(
                &anchor,
                &chan,
                &adate,
                true,
                &[READER, login, "zarne"],
                3,
                &[&format!(
                    "{first} will rerun the {topic} {c0} and check the {c1}."
                )],
            );
            f = format!("Confirmed it finished and the {c1} match {c0} now.");
            st.add(&format!("gdm-{v}-b"), &chan, &adate, true, &[login], 1, &[&f]);
            q = format!("Did {first} rerun the {topic}?");
        }
    }
    let day = chrono::NaiveDate::parse_from_str(&adate, "%Y-%m-%d").unwrap();
    let shift = |n: i64| (day + chrono::Duration::days(n)).to_string();
    let direct = !matches!(v, 2 | 5);
    let mut not = Vec::new();
    // near misses, each sharing the matching row's two words: (a) four days away in the same conversation; (b) the same day in
    // another conversation; (c) a turn of the same conversation that shares nothing; (d) for a channel, the same day with only the
    // reader shared, and the next day with the author shared
    let far = format!("Pointers on the {c0} {c1} sent later.");
    st.add(
        &format!("nm-{v}-far"),
        &achan,
        &shift(4),
        direct,
        &[login],
        1,
        &[&far],
    );
    not.push(far);
    let other = format!("Notes on the {c0} {c1} in another conversation.");
    st.add(
        &format!("nm-{v}-other"),
        &format!("D0NM{v}ZZZ"),
        &adate,
        true,
        &[login, READER],
        1,
        &[&other],
    );
    not.push(other);
    let quiet = "Thanks, see you soon.".to_string();
    st.add(
        &format!("nm-{v}-quiet"),
        &achan,
        &adate,
        direct,
        &["yvopa", login],
        1,
        &[&quiet],
    );
    not.push(quiet);
    if !direct {
        let reader_only = format!("The reader posted the {c0} {c1} roundup.");
        st.add(
            &format!("nm-{v}-reader"),
            &achan,
            &adate,
            false,
            &[READER, "wenlo"],
            2,
            &[&reader_only],
        );
        not.push(reader_only);
        let next_day = format!("A later {c0} {c1} remark in the channel.");
        st.add(
            &format!("nm-{v}-next"),
            &achan,
            &shift(1),
            false,
            &[login],
            1,
            &[&next_day],
        );
        not.push(next_day);
    }
    let t0 = topic.split(' ').next().unwrap();
    for g in 0..filler {
        st.add(
            &format!("fill-{v}-{g}"),
            &format!("C0FL{g}XYZ"),
            &shift(-(g as i64 % 20) - 10),
            false,
            &["xanth"],
            3,
            &[&format!("Someone mentioned the {t0} {g} in passing.")],
        );
    }
    Case {
        q,
        st,
        want: vec![(f, anchor)],
        not,
    }
}

/// CN-1 `class_a_short_chat_turn_brings_its_conversation`: six surfaces (DM next day, DM request before the reply, channel thread and
/// day document with a shared author, group DM, a DM with an unnamed header, the earlier message of a channel day), each with the
/// follow-up on the first page marked as continuing the matching document. Near misses never brought: the same conversation four days
/// away, another conversation the same day, a turn sharing nothing with the question or the matching row, a channel neighbour sharing
/// only the reader; a long matching document (6 messages) brings no earlier turn and no channel document of the day, and (LR-1) its
/// later reply in a direct conversation. Growth: 0 / 30 unrelated documents holding a question word.
#[test]
fn class_a_short_chat_turn_brings_its_conversation() {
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
            // a long matching document is a conversation of its own: it brings no earlier turn and no channel document of the day;
            // in a direct conversation it brings its later reply (LR-1)
            let mut long = case(v, filler);
            for d in &mut long.st.docs {
                if long.want.iter().any(|(_, a)| *a == d.id) {
                    d.messages = 6;
                }
            }
            let p = ask(&long.st, &long.q, &format!("{year}-12-31"));
            let rows = page_rows(&p);
            if matches!(v, 1 | 2 | 5) && rows.iter().any(|(_, f)| !f.is_empty()) {
                bad.push(format!(
                    "v{v} g{filler}: a long matching document brought an earlier turn or a channel neighbour"
                ));
            }
            if matches!(v, 0 | 3 | 4) && !long.want.iter().all(|w| rows.contains(w)) {
                bad.push(format!(
                    "v{v} g{filler}: a long matching document did not bring its later reply: {rows:?}"
                ));
            }
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

/// The same pages twice: the neighbours are read from the store's order only (CN-1 keeps a page deterministic).
#[test]
fn class_conversation_neighbours_are_deterministic() {
    for v in 0..6 {
        let c = case(v, 30);
        let a = ask(&c.st, &c.q, "2031-12-31");
        let b = ask(&c.st, &c.q, "2031-12-31");
        assert_eq!(a, b, "v{v}");
    }
}
