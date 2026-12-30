//! Class-level regression test of XC-1 (rust-port-common "CLASS-LEVEL REGRESSION TESTS"; blind audits #5 and #6: a conversation that
//! continues in ANOTHER channel or DM). A chat document that matches the question brings one row of a chat document of another channel
//! or DM, dated within a week of it on either side, that holds one of its distinctive identifiers (a document id in a link, a ticket, a
//! review, an account or a long number), after its own channel's neighbours and at most one such row per page. A fake read side: chat
//! documents written as the Slack source writes them, `recall.conversation` answered with the store's rule (the identifiers of
//! [`later::link_ids`], held by at most four chat documents of the window), commitment rows, word search like the store's. Invented
//! names, years 2029-2031.
#![allow(
    clippy::unwrap_used,
    clippy::panic,
    clippy::cast_possible_truncation,
    clippy::too_many_lines,
    clippy::needless_pass_by_value,
    clippy::format_push_string
)] // a test fails by panicking; generated rows
use super::*;

pub(super) struct Doc {
    id: String,
    channel: String,
    date: String,
    text: String,
}

#[derive(Default)]
pub(super) struct Store {
    pub(super) docs: Vec<Doc>,
    pub(super) rows: Vec<Value>,
}

impl Store {
    pub(super) fn add(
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

fn gap(a: &str, b: &str) -> i64 {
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
                let as_of = s(req, "as_of").to_string();
                let days = req.get("linked_days").and_then(Value::as_i64).unwrap_or(0);
                let asked: Vec<&str> = req["docs"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .filter_map(Value::as_str)
                    .collect();
                let wanted: Option<Vec<&str>> = req
                    .get("linked")
                    .and_then(Value::as_array)
                    .map(|a| a.iter().filter_map(Value::as_str).collect());
                let in_win = |d: &Doc, n: &Doc| {
                    gap(&d.date, &n.date).abs() <= days && (as_of.is_empty() || n.date <= as_of)
                };
                let docs: Vec<Value> = self
                    .docs
                    .iter()
                    .filter(|d| asked.contains(&d.id.as_str()))
                    .map(|d| {
                        let a: Vec<String> = later::authors(&d.text).into_iter().map(|(l, _)| l).collect();
                        let mut v = json!({"doc_id": d.id, "date": d.date, "channel": d.channel, "direct": !d.text.contains("Channel: #"),
                                           "authors": a, "messages": d.text.matches("\n--- ").count(), "neighbours": []});
                        if days > 0 && wanted.as_ref().is_none_or(|w| w.contains(&d.id.as_str())) {
                            let ids = later::link_ids(&d.text, 4);
                            let held = |i: &String| {
                                1 + self.docs.iter().filter(|n| n.id != d.id && in_win(d, n) && n.text.contains(i.as_str())).count()
                            };
                            let good: Vec<&String> = ids.iter().filter(|i| held(i) <= 4).collect();
                            let mut l: Vec<(i64, &str, Value)> = self
                                .docs
                                .iter()
                                .filter(|n| n.id != d.id && n.channel != d.channel && in_win(d, n))
                                .filter_map(|n| {
                                    let k = good.iter().filter(|i| n.text.contains(i.as_str())).count();
                                    (k > 0).then(|| {
                                        (gap(&d.date, &n.date).abs(), n.id.as_str(),
                                         json!({"doc_id": n.id, "date": n.date, "channel": n.channel, "shared_ids": k}))
                                    })
                                })
                                .collect();
                            l.sort_by(|x, y| x.0.cmp(&y.0).then(x.1.cmp(y.1)));
                            v["linked"] = Value::Array(l.into_iter().take(4).map(|x| x.2).collect());
                        }
                        v
                    })
                    .collect();
                json!({"docs": docs, "reader": "rkell"})
            }
            _ => json!({"rows": [], "values": [], "matches": [], "commitments": [], "asks": [], "items": []}),
        })
    }
}

pub(super) fn ask(st: &dyn Api, q: &str, as_of: &str) -> Value {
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
pub(super) fn page_rows(p: &Value) -> Vec<(String, String)> {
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
    ("Varga, Odile <odvar@example.com>", "Odile"),
    ("Okafor, Teju <tejok@example.com>", "Teju"),
    ("Lind, Maren <malin@example.com>", "Maren"),
    ("Usk, Bram <brusk@example.com>", "Bram"),
    ("Holm, Ilse <ilsho@example.com>", "Ilse"),
    ("Pell, Quentin <quenp@example.com>", "Quentin"),
];

/// An invented word per number (distinct rows: near-identical rows are one row on a page).
fn word(n: usize) -> String {
    const S: [&str; 8] = ["ka", "ro", "mi", "tu", "se", "la", "po", "ne"];
    format!("{}{}{}", S[n % 8], S[(n / 8) % 8], S[(n * 3 + 1) % 8])
}

struct Case {
    q: String,
    st: Store,
    anchor: String,
    /// the linked row that must be on the first page, marked as continuing `anchor`
    want: String,
    /// its date (not brought before it)
    want_date: String,
    /// rows that must not be on the first page
    not: Vec<String>,
}

/// Six surfaces: the identifier is (0) a document id in a link, DM to channel, four days later; (1) a ticket id, channel to DM, three
/// days earlier; (2) a review id, group DM to DM, the same day; (3) a twelve-digit account, DM to channel; (4) a commit in a code link,
/// channel to group DM; (5) a seven-digit number, DM to DM. Near misses: the same identifier nine days later, a document of another
/// channel that shares the words but no identifier, a four-digit number. Growth: `filler` unrelated documents holding every question
/// word (they outrank the linked row, which says one word of the question, on their own words).
fn case(v: usize, filler: usize) -> Case {
    let (who, first) = PEOPLE[v];
    let other = PEOPLE[(v + 1) % 6].0;
    let year = 2029 + (v % 3);
    let topic = [
        "sorrel ledger",
        "basalt importer",
        "quill canary",
        "marrow quota",
        "larch export",
        "fjord digest",
    ][v];
    let id = [
        format!("https://docs.example.com/PqRsTuVwXy{v}Z/Draft-plan"),
        format!("V{}3301947", 5 + v),
        format!("RV-{}7712048", 3 + v),
        format!("{}0482617733", 31 + v),
        format!("https://code.example.com/packages/Orbit/commits/{v}f3a9c21d0be4417aa9{v}"),
        format!("{}482219", 6 + v),
    ][v]
        .clone();
    let (achan, ahead, lchan, lhead, ld) = [
        ("D1XQQ", "DM with Odile Varga", "C1XQQ", "#orbit-devs", 14),
        ("C2XQQ", "#basalt-ops", "D2XQQ", "DM with Teju Okafor", 7),
        ("G3XQQ", "Group DM with Maren Lind, Bram Usk", "D3XQQ", "DM", 10),
        ("D4XQQ", "DM", "C4XQQ", "#quill-alerts", 12),
        (
            "C5XQQ",
            "#marrow-devs",
            "G5XQQ",
            "Group DM with Odile Varga, Teju Okafor",
            9,
        ),
        ("D6XQQ", "DM with Bram Usk", "D6YQQ", "DM with Maren Lind", 13),
    ][v];
    let day = |d: u32| format!("{year}-06-{d:02}");
    let mut st = Store::default();
    let anchor = format!("xc{v}-a");
    st.add(
        &anchor,
        achan,
        &day(10),
        ahead,
        &[
            (
                who,
                &format!("the {topic} review is in {id}, comments by Friday please (ref 4471)"),
            ),
            ("Kell, Rhea <rkell@example.com>", "will do"),
        ],
        &[&format!(
            "{first} asks for comments on the {topic} review by Friday."
        )],
    );
    let want = format!("{first} signed off the review; it ships on the {}th.", 20 + v);
    st.add(
        &format!("xc{v}-linked"),
        lchan,
        &day(ld),
        lhead,
        &[(other, &format!("{id} is signed off, shipping soon"))],
        &[&want],
    );
    let far = format!("{first} archived the old copy after the launch.");
    st.add(
        &format!("xc{v}-far"),
        "D9XFQ",
        &day(19),
        "DM",
        &[(other, &format!("archived {id}"))],
        &[&far],
    );
    let words = format!("{first} says the comments are in and the review is done by Friday.");
    st.add(
        &format!("xc{v}-words"),
        "C8XWQ",
        &day(11),
        "#elsewhere",
        &[(other, &format!("the {topic} review comments are in"))],
        &[&words],
    );
    let small = format!("{first} filed the expense report for the trip.");
    st.add(
        &format!("xc{v}-small"),
        "D7XSQ",
        &day(11),
        "DM",
        &[(other, "ref 4471 filed")],
        &[&small],
    );
    for g in 0..filler {
        st.add(
            &format!("xc{v}-g{g}"),
            &format!("C{g:02}XGQQ"),
            &day(11),
            "#noise",
            &[(PEOPLE[g % 6].0, "note")],
            &[&format!(
                "The {topic} review of the {} {} went to the {} team.",
                word(g),
                word(g + 7),
                word(g + 19)
            )],
        );
    }
    Case {
        q: format!("Where is the {topic} review?"),
        st,
        anchor,
        want,
        want_date: day(ld),
        not: vec![far, small],
    }
}

/// `class_a_conversation_continues_in_another_channel`: each surface brings its linked row (it says one word of the question, so it
/// ranks below 30 documents that say all of them) to the first page, marked as continuing the matching document; never a near miss;
/// not before the linked document is written.
#[test]
fn class_a_conversation_continues_in_another_channel() {
    let mut bad = Vec::new();
    for v in 0..6 {
        for filler in [0usize, 40] {
            let c = case(v, filler);
            let year = 2029 + (v % 3);
            let rows = page_rows(&ask(&c.st, &c.q, &format!("{year}-12-31")));
            if !rows.iter().any(|(t, f)| *t == c.want && *f == c.anchor) {
                bad.push(format!(
                    "v{v} g{filler}: {:?} (continues {}) not on the first page: {rows:?}",
                    c.want, c.anchor
                ));
            }
            for t in &c.not {
                if rows.iter().any(|(x, _)| x == t) {
                    bad.push(format!("v{v} g{filler}: near miss {t:?} brought"));
                }
            }
            if c.want_date.as_str() > format!("{year}-06-10").as_str() {
                let before = format!("{year}-06-10");
                let rows = page_rows(&ask(&c.st, &c.q, &before));
                if rows.iter().any(|(t, _)| *t == c.want) {
                    bad.push(format!(
                        "v{v} g{filler}: {:?} brought before it was written",
                        c.want
                    ));
                }
            }
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

/// `class_cross_channel_rows_are_one_per_page_after_their_channel`: three matching documents each with a linked document of another
/// channel bring ONE linked row, and a matching DM's own reply (LR-1) is placed before it; an identifier five chat documents of the
/// window hold links nothing.
#[test]
fn class_cross_channel_rows_are_one_per_page_after_their_channel() {
    let mut bad = Vec::new();
    for v in 0..6 {
        let mut c = case(v, 0);
        let year = 2029 + (v % 3);
        let topic =
            c.q.trim_start_matches("Where is the ")
                .trim_end_matches(" review?")
                .to_string();
        // two more matching documents, each with its own linked document
        let mut linked_rows = vec![c.want.clone()];
        for k in 0..2u32 {
            let id = format!("V{}{k}9918274", 7 + v);
            let a = format!("xc{v}-a{k}");
            c.st.add(
                &a,
                &format!("D{k}XMQQ{v}"),
                &format!("{year}-06-1{k}"),
                "DM",
                &[(
                    PEOPLE[k as usize].0,
                    &format!("the {topic} review notes for {id}"),
                )],
                &[&format!("The {topic} review notes for part {k} are ready.")],
            );
            let w = format!("Part {k} went out to the printer on Thursday.");
            c.st.add(
                &format!("xc{v}-l{k}"),
                &format!("C{k}XLQQ{v}"),
                &format!("{year}-06-1{}", k + 2),
                "#orbit",
                &[(PEOPLE[(k + 2) as usize].0, &format!("{id} out"))],
                &[&w],
            );
            linked_rows.push(w);
        }
        let rows = page_rows(&ask(&c.st, &c.q, &format!("{year}-12-31")));
        let n = rows.iter().filter(|(t, _)| linked_rows.contains(t)).count();
        if n != 1 {
            bad.push(format!(
                "v{v}: {n} linked rows on the first page, want 1: {rows:?}"
            ));
        }
    }
    // an identifier in five chat documents of the window is no link
    let mut st = Store::default();
    let common = "https://dash.example.com/MnBvCxZlKj7Q/board";
    st.add(
        "xcc-a",
        "D0XCQQ",
        "2031-09-10",
        "DM",
        &[(PEOPLE[0].0, &format!("the tarn budget review board {common}"))],
        &["Odile asks about the tarn budget review board."],
    );
    for k in 0..4 {
        st.add(
            &format!("xcc-{k}"),
            &format!("C{k}XCQQ"),
            &format!("2031-09-1{k}"),
            "#ops",
            &[(PEOPLE[1].0, &format!("board {common}"))],
            &[&format!("Board snapshot {k} posted.")],
        );
    }
    let rows = page_rows(&ask(&st, "Where is the tarn budget review?", "2031-12-31"));
    if rows.iter().any(|(t, _)| t.starts_with("Board snapshot")) {
        bad.push(format!("a non-distinctive identifier linked: {rows:?}"));
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

/// `class_cross_channel_link_page_is_deterministic`: the same page twice, and the linked row with the store's documents reversed.
#[test]
fn class_cross_channel_link_page_is_deterministic() {
    for v in 0..6 {
        let c = case(v, 40);
        let year = 2029 + (v % 3);
        let a = ask(&c.st, &c.q, &format!("{year}-12-31"));
        let b = ask(&c.st, &c.q, &format!("{year}-12-31"));
        assert_eq!(page_rows(&a), page_rows(&b));
        // reversed, without the crowd (with it, the crowd's rows tie the matching row and the store's order decides which is first)
        let mut r = case(v, 0);
        r.st.docs.reverse();
        r.st.rows.reverse();
        let rows: Vec<(String, String)> = page_rows(&ask(&r.st, &r.q, &format!("{year}-12-31")));
        assert!(
            rows.iter().any(|(t, f)| *t == c.want && *f == c.anchor),
            "v{v} reversed: {rows:?}"
        );
    }
}

/// `class_cross_channel_ids_are_the_specific_ones`: `later::link_ids` takes a link's document id, then prefixed ids, then numbers,
/// at most `max`; no header line, no message header and no short number.
#[test]
fn class_cross_channel_ids_are_the_specific_ones() {
    let t = "Source: slack\nId: sl-D1XQQ-20300101\nUrl: https://chat.example.com/archives/D1XQQ/p1893456789012345\n\n--- Varga, Odile \
             <odvar@example.com> @ 2030-01-01T10:00:00-08:00\nsee https://docs.example.com/AbCdEfGhIjKl/x and V5512094 and RV-77120483, \
             account 31048261773, ref 4471\n";
    let ids = later::link_ids(t, 4);
    assert_eq!(
        ids,
        vec!["AbCdEfGhIjKl", "RV-77120483", "V5512094", "31048261773"],
        "{ids:?}"
    );
    assert_eq!(later::link_ids(t, 2).len(), 2);
    assert_eq!(
        later::link_ids(
            "Source: slack\n\n--- A <a@x> @ 2030-01-01\nno ids here, 4471 only\n",
            4
        ),
        Vec::<String>::new()
    );
}
