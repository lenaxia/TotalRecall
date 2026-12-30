//! Class-level regression tests of rows-a4 items 4 and 5 (rust-port-common "CLASS-LEVEL REGRESSION TESTS"): a question that names a
//! person reaches the person's own messages in the kind of document it asks for (a commenter is in no row's text), and a question
//! about a date or someone's time reaches the person's availability. A fake read side: an entity registry, documents of five kinds,
//! commitment rows with their writer (`stated_by`) and owner, word search like the store's. Invented names, years 2029-2031.
#![allow(
    clippy::unwrap_used,
    clippy::panic,
    clippy::cast_possible_truncation,
    clippy::too_many_lines,
    clippy::needless_pass_by_value
)] // a test fails by panicking; generated rows
use super::*;

struct Store {
    /// (entity id, type, name, forms)
    entities: Vec<(&'static str, &'static str, &'static str, Vec<&'static str>)>,
    /// (doc id, `Source:` type, date)
    docs: Vec<(String, &'static str, String)>,
    rows: Vec<Value>,
}

impl Store {
    fn person_of(&self, who: &str) -> Option<&'static str> {
        let w = who.to_lowercase();
        self.entities
            .iter()
            .find(|(id, _, n, forms)| {
                *id == w || n.to_lowercase() == w || forms.iter().any(|f| f.to_lowercase() == w)
            })
            .map(|e| e.0)
    }
}

impl Api for Store {
    fn call(&self, op: &str, req: &Value) -> Result<Value, TksError> {
        let lim = req.get("limit").and_then(Value::as_u64).unwrap_or(10) as usize;
        Ok(match op {
            "entities.search" => {
                let t = s(req, "text").to_lowercase();
                let m: Vec<Value> = self
                    .entities
                    .iter()
                    .filter(|(id, _, n, forms)| *id == t || n.to_lowercase() == t || forms.iter().any(|f| f.to_lowercase() == t))
                    .map(|(id, ty, n, _)| json!({"entity": {"entity_id": id, "type": ty, "name": n}, "how": "alias", "score": 1.0}))
                    .collect();
                json!({"matches": m})
            }
            "documents.list" => {
                let k = tks_textnorm::kind::named_kind(s(req, "kind"));
                let items: Vec<Value> = self
                    .docs
                    .iter()
                    .filter(|(_, st, _)| k.is_none() || tks_textnorm::kind::source_kind(Some(st)) == k)
                    .map(|(id, st, d)| json!({"doc_id": id, "source_type": st, "date": d, "title": format!("{st} {id}"), "kind": "RAW_TRANSCRIPT"}))
                    .collect();
                json!({"items": items, "total": 0})
            }
            "commitments.query" => {
                let who = req
                    .get("stated_by")
                    .and_then(Value::as_str)
                    .and_then(|w| self.person_of(w));
                let docs: Option<Vec<&str>> = req
                    .get("doc")
                    .and_then(Value::as_array)
                    .map(|a| a.iter().filter_map(Value::as_str).collect());
                let mut c: Vec<&Value> = self
                    .rows
                    .iter()
                    .filter(|r| who.is_some_and(|w| self.person_of(s(r, "stated_by")) == Some(w)))
                    .filter(|r| docs.as_ref().is_none_or(|d| d.contains(&s(r, "doc_id"))))
                    .collect();
                c.sort_by(|a, b| s(b, "doc_date").cmp(s(a, "doc_date")));
                let out: Vec<Value> = c
                    .into_iter()
                    .take(lim)
                    .map(|r| {
                        json!({"rec_id": s(r, "id"), "source_doc": s(r, "doc_id"), "doc_date": s(r, "doc_date"), "doc_title": s(r, "doc_title"),
                               "text": s(r, "text"), "quote": s(r, "text"), "kind": s(r, "record_kind"), "status": s(r, "status"),
                               "stated_by": s(r, "stated_by"), "stated_at": s(r, "date"), "owner_surface": s(r, "owner_surface")})
                    })
                    .collect();
                json!({"commitments": out, "total": out.len()})
            }
            "facts.search" => {
                let words: Vec<String> = toks(s(req, "text")).iter().map(|w| stem(w)).collect();
                let all = s(req, "match") == "all";
                let owner = req
                    .get("owner")
                    .and_then(Value::as_str)
                    .and_then(|w| self.person_of(w));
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
                            && (req.get("owner").is_none()
                                || (owner.is_some() && self.person_of(s(r, "owner_surface")) == owner))
                    })
                    .collect();
                hits.sort_by_key(|h| std::cmp::Reverse(h.0));
                let n = hits.len();
                json!({"total": n, "rows": hits.into_iter().take(lim).map(|(_, r)| r.clone()).collect::<Vec<_>>()})
            }
            _ => json!({"rows": [], "values": [], "matches": [], "commitments": [], "asks": [], "items": []}),
        })
    }
}

#[allow(clippy::too_many_arguments)]
fn row(id: &str, doc: &str, doc_date: &str, day: &str, text: &str, by: &str, owner: &str, rk: &str) -> Value {
    json!({"kind": "commitment", "id": id, "doc_id": doc, "doc_date": doc_date, "date": day, "doc_title": format!("thread {doc}"),
           "text": text, "status": "done", "record_kind": rk, "stated_by": by, "owner_surface": owner, "flags": []})
}

fn page_texts(p: &Value) -> Vec<String> {
    p["groups"]
        .as_array()
        .into_iter()
        .flatten()
        .flat_map(|g| g["rows"].as_array().cloned().unwrap_or_default())
        .map(|r| r["claim"].as_str().unwrap_or("").to_string())
        .collect()
}

/// The row ids the person lists brought (`debug.people`), for `what` (`own` / `availability`).
fn brought(p: &Value, what: &str) -> Vec<String> {
    p["debug"]["people"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|l| l["what"] == what)
        .flat_map(|l| l["rows"].as_array().cloned().unwrap_or_default())
        .map(|r| r.as_str().unwrap_or("").to_string())
        .collect()
}

fn ask(st: &Store, q: &str, as_of: &str) -> Value {
    recall(
        st,
        &json!({"question": q, "as_of": as_of, "debug": true})
            .as_object()
            .cloned()
            .unwrap(),
    )
    .unwrap()
}

const PEOPLE: [(&str, &str, &[&str]); 3] = [
    ("ovarga", "Odile Varga", &["Odile", "Varga, Odile", "ovarga"]),
    ("tejuo", "Teju Okafor", &["Teju", "Okafor, Teju", "tejuo"]),
    ("mlind", "Maren Lind", &["Maren", "Lind, Maren", "mlind"]),
];

/// A store of `filler` chat rows that hold the question's words (`ticket`, the person's name) and crowd every search, plus the
/// person's own messages: comments on three tickets and posts in a chat, none of whose texts names the person.
fn store(v: usize, filler: usize) -> (Store, Vec<String>) {
    let (pid, pname, forms) = PEOPLE[v % PEOPLE.len()];
    let year = 2029 + (v % 3);
    let mut st = Store {
        entities: PEOPLE
            .iter()
            .map(|(i, n, f)| (*i, "Person", *n, f.to_vec()))
            .chain([("quorn", "Service", "Quorn", vec!["quorn"])])
            .collect(),
        docs: Vec::new(),
        rows: Vec::new(),
    };
    let first = pname.split(' ').next().unwrap();
    for f in 0..filler {
        let d = format!("chat-{v}-{f}");
        let day = format!("{year}-03-{:02}", 1 + f % 9);
        st.docs.push((d.clone(), "slack", day.clone()));
        st.rows.push(row(
            &format!("f{v}x{f}"),
            &d,
            &day,
            &day,
            &format!("{first} mentioned a ticket about the gorse{f} ledger in passing."),
            "Holm, Ilse",
            "",
            "event",
        ));
    }
    let mut own = Vec::new();
    for t in 0..3 {
        let d = format!("tk-{v}-{t}");
        let doc_day = format!("{year}-04-{:02}", 10 + t);
        let msg_day = format!("{year}-04-{:02}", 2 + t);
        st.docs
            .push((d.clone(), ["ticket", "issue", "bug"][t % 3], doc_day.clone()));
        let text = match t {
            0 => format!("Tested from a member account: the larch{v} export already works."),
            1 => format!("Rolled the quill{v} canary back after the second alarm."),
            _ => format!("Filed a follow-up for the marrow{v} quota with the storage team."),
        };
        st.rows.push(row(
            &format!("o{v}t{t}"),
            &d,
            &doc_day,
            &msg_day,
            &text,
            forms[1],
            "",
            "event",
        ));
        own.push(text);
    }
    let cd = format!("chat-own-{v}");
    st.docs.push((cd.clone(), "slack", format!("{year}-04-20")));
    st.rows.push(row(
        &format!("o{v}c"),
        &cd,
        &format!("{year}-04-20"),
        &format!("{year}-04-20"),
        "Posted the weekly fjord digest.",
        forms[1],
        "",
        "event",
    ));
    let _ = pid;
    (st, own)
}

/// Item 4 `class_a_named_person_brings_their_own_messages_in_the_kind_asked`: a question naming a person (lower-case login,
/// capitalised name or first name) and a kind of document (tickets, spelled several ways) brings the person's own ticket comments
/// (`debug.people`) and has them on its first page, though no row's text names the person and chat rows naming them crowd every
/// search. Near misses: the same question about a service (no person), or a topic question with no kind, brings no own messages; the
/// person's chat post is never brought for a ticket question. Growth: 0 / 25 crowding rows.
#[test]
fn class_a_named_person_brings_their_own_messages_in_the_kind_asked() {
    let qs = [
        "What has {who} been doing on our tickets lately?",
        "What did {who} do on the tickets this month?",
        "Anything from {who} on our issues?",
        "What has {who} been up to on tickets?",
        "Which tickets did {who} work on?",
        "Show {who}'s ticket activity.",
    ];
    let mut bad = Vec::new();
    for v in 0..6 {
        for filler in [0usize, 25] {
            let (st, own) = store(v, filler);
            let (pid, pname, forms) = PEOPLE[v % PEOPLE.len()];
            let who = [pid, pname, forms[0]][v % 3];
            let q = qs[v].replace("{who}", who);
            let p = ask(&st, &q, "2031-12-01");
            let texts = page_texts(&p);
            let found = own.iter().filter(|o| texts.iter().any(|t| t == *o)).count();
            if found < 3 {
                bad.push(format!(
                    "v{v} g{filler} {q:?}: {found} of 3 own ticket comments on the page"
                ));
            }
            let b = brought(&p, "own");
            if b.len() != 3 || b.iter().any(|id| id.ends_with('c')) {
                bad.push(format!("v{v} g{filler} {q:?}: own messages brought {b:?} (the 3 ticket comments, never the chat post)"));
            }
            let p = ask(&st, &qs[v].replace("{who}", "quorn"), "2031-12-01");
            if !brought(&p, "own").is_empty() {
                bad.push(format!("v{v} g{filler}: a service brought own messages"));
            }
            let p = ask(
                &st,
                &format!("What did {who} say about the gorse3 ledger?"),
                "2031-12-01",
            );
            if !brought(&p, "own").is_empty() {
                bad.push(format!(
                    "v{v} g{filler}: a topic question with no kind brought own messages"
                ));
            }
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

/// Item 5 `class_a_named_person_brings_their_availability`: a question about a date or someone's time that names a person brings the
/// person's availability records (leave, out of office, days off), nearest the day the question names first, and has the nearest on
/// its first page. Near misses: a question with no time in it brings none; another person's leave and a record of the person that
/// only uses a cue word (`turned off`, `leave the flag`) are never brought. Growth: 0 / 25 crowding rows.
#[test]
fn class_a_named_person_brings_their_availability() {
    let mut bad = Vec::new();
    for v in 0..6 {
        for filler in [0usize, 25] {
            let (mut st, _) = store(v, filler);
            let (pid, pname, forms) = PEOPLE[v % PEOPLE.len()];
            let (_, oname, _) = PEOPLE[(v + 1) % PEOPLE.len()];
            let year = 2029 + (v % 3);
            let leave = format!(
                "{pname} will go on parental leave starting {year}-09-28 and is out until {year}-10-26."
            );
            let off = format!("{pname} listed 11/23-11/24 and 11/26-12/01 as days off.");
            let other = format!("{oname} is on leave until {year}-10-30.");
            let noise = format!("{pname} turned off the larch alarm and will leave the flag on.");
            let mut ids = Vec::new();
            for (i, (t, owner, day)) in [
                (&leave, pname, format!("{year}-09-27")),
                (&off, forms[1], format!("{year}-11-09")),
                (&other, oname, format!("{year}-10-02")),
                (&noise, pname, format!("{year}-10-15")),
            ]
            .into_iter()
            .enumerate()
            {
                let d = format!("av-{v}-{i}");
                st.docs.push((d.clone(), "slack", day.clone()));
                ids.push(format!("a{v}{i}"));
                st.rows.push(row(&ids[i], &d, &day, &day, t, "", owner, "event"));
            }
            let who = [pname, forms[0], pid][v % 3];
            for (q, want) in [
                (
                    format!("Is the gorse work going to hit {who}'s 10/21 ECD?"),
                    0usize,
                ),
                (format!("When is {who} out around 11/25?"), 1),
                (format!("Is {who} on leave in October?"), 0),
            ] {
                let p = ask(&st, &q, &format!("{year}-12-01"));
                let wanted = [&leave, &off][want];
                if !page_texts(&p).iter().any(|t| t == wanted) {
                    bad.push(format!("v{v} g{filler} {q:?}: missing {wanted:?} on the page"));
                }
                let b = brought(&p, "availability");
                if b.first() != Some(&ids[want]) {
                    bad.push(format!(
                        "v{v} g{filler} {q:?}: availability brought {b:?}, nearest first should be {}",
                        ids[want]
                    ));
                }
                if b.contains(&ids[2]) || b.contains(&ids[3]) {
                    bad.push(format!(
                        "v{v} g{filler} {q:?}: another person's leave or a cue-word record was brought"
                    ));
                }
            }
            let p = ask(
                &st,
                &format!("What did {who} say about the gorse3 ledger?"),
                &format!("{year}-12-01"),
            );
            if !brought(&p, "availability").is_empty() {
                bad.push(format!(
                    "v{v} g{filler}: a question with no time brought availability"
                ));
            }
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

/// CN-2 `class_a_bare_person_question_brings_their_departure`: a question that asks about nothing but a person (`what's going on with
/// <name>`, `any news on <name>`, `what's happening with <name>`) brings the person's availability and departure records (leaving the
/// team, moving to another team, a last day), newest first, and has the newest departure on its first page, worded six ways in chat,
/// mail and meeting documents. Near misses: a topic question about the person brings none; another person's departure and the
/// person's records that only use a leaving or moving word (`leave a comment on the team doc`, `moved the sync to another day`, `left
/// a note for the team`, `joining the team call`) are never brought. Growth: 0 / 25 crowding rows.
#[test]
fn class_a_bare_person_question_brings_their_departure() {
    let departs = [
        "{p} has chosen to join another team in the division and will leave {r}'s team after this week.",
        "{p} is leaving the team to go to another group next month.",
        "Friday {date} is {p}'s last day before the transfer.",
        "{p} is transferring to another org after the reorg.",
        "{p} will switch to a new team in the platform group.",
        "{p} left the company on {date}.",
    ];
    let noise = [
        "{p} asked everyone to leave a comment on the team doc.",
        "{p} moved the sync to another day.",
        "{p} left a note for the team about the larch alarm.",
        "{p} is joining the team call late.",
    ];
    let qs = [
        "What's going on with {who}?",
        "Any news on {who}?",
        "What's happening with {who}?",
        "What's going on with {who} lately?",
        "Any updates on {who}?",
        "What's new with {who} recently?",
    ];
    let mut bad = Vec::new();
    for v in 0..6 {
        for filler in [0usize, 25] {
            let (mut st, _) = store(v, filler);
            let (pid, pname, forms) = PEOPLE[v % PEOPLE.len()];
            let (_, oname, _) = PEOPLE[(v + 1) % PEOPLE.len()];
            let year = 2029 + (v % 3);
            let fill = |t: &str, p: &str| {
                t.replace("{p}", p)
                    .replace("{r}", "Ilse Holm")
                    .replace("{date}", &format!("{year}-06-12"))
            };
            let older = fill(departs[(v + 3) % 6], pname);
            let newer = fill(departs[v], pname);
            let other = fill(departs[(v + 1) % 6], oname);
            let mut ids = Vec::new();
            for (i, (t, owner, day, kind)) in [
                (older.clone(), pname, format!("{year}-05-02"), "slack"),
                (
                    newer.clone(),
                    forms[0],
                    format!("{year}-06-10"),
                    ["slack", "mail", "meeting-summary"][v % 3],
                ),
                (other.clone(), oname, format!("{year}-06-11"), "slack"),
            ]
            .into_iter()
            .chain(
                noise
                    .iter()
                    .enumerate()
                    .map(|(k, n)| (fill(n, pname), pname, format!("{year}-06-0{}", k + 1), "slack")),
            )
            .enumerate()
            {
                let d = format!("dp-{v}-{i}");
                st.docs.push((d.clone(), kind, day.clone()));
                ids.push(format!("d{v}x{i}"));
                st.rows.push(row(&ids[i], &d, &day, &day, &t, "", owner, "event"));
            }
            let who = [pname, forms[0], pid][v % 3];
            let q = qs[v].replace("{who}", who);
            let p = ask(&st, &q, &format!("{year}-12-01"));
            if !page_texts(&p).contains(&newer) {
                bad.push(format!("v{v} g{filler} {q:?}: missing {newer:?} on the page"));
            }
            let b = brought(&p, "availability");
            if b.first() != Some(&ids[1]) || !b.contains(&ids[0]) {
                bad.push(format!(
                    "v{v} g{filler} {q:?}: departures brought {b:?}, newest first should be {} then {}",
                    ids[1], ids[0]
                ));
            }
            if b.iter().any(|x| ids[2..].contains(x)) {
                bad.push(format!("v{v} g{filler} {q:?}: another person's departure or a leaving-word record was brought: {b:?}"));
            }
            let p = ask(
                &st,
                &format!("What did {who} say about the gorse3 ledger?"),
                &format!("{year}-12-01"),
            );
            if !brought(&p, "availability").is_empty() {
                bad.push(format!("v{v} g{filler}: a topic question brought departures"));
            }
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

/// CN-2: the departure test on its own, six wordings and the near misses that only use a leaving or moving word.
#[test]
fn class_departure_words_need_a_team_or_a_last_day() {
    for t in [
        "Vera has chosen to move to a new team in the division.",
        "Vera will leave Ilse Holm's team at the end of this week.",
        "Vera is leaving the team to go elsewhere.",
        "Friday is Vera's last day.",
        "Vera is transferring to another org.",
        "Vera left the company in 2030.",
        "Vera will switch over to a new role.",
    ] {
        assert!(person::is_departure(t), "{t}");
    }
    for t in [
        "Please leave a comment on the team doc.",
        "Vera moved the sync to another day.",
        "Vera left a note for the team.",
        "Vera is joining the team call.",
        "Leave the flag on for the team.",
        "The team moved to a new building.",
        "Vera will be on leave next week.",
    ] {
        assert!(!person::is_departure(t), "{t}");
    }
}

/// DR-2 `class_a_time_question_with_no_day_brings_the_window_holding_today`: a question about someone's time that names no day (`When
/// is X back?`, `Is X out?`, `Is X on leave?`) brings first the availability record whose period holds today, even when newer records
/// (stated later, about earlier days or with no dates) exist; among records that hold no such period the newest comes first. Near
/// misses: a question that names a day keeps the record nearest that day; with no record holding today the newest stays first. Kinds:
/// a chat thread, a mail, a meeting summary; positions: the window record stated first, last, between. Growth: 0 / 25 crowding rows.
#[test]
fn class_a_time_question_with_no_day_brings_the_window_holding_today() {
    let mut bad = Vec::new();
    for v in 0..6 {
        for filler in [0usize, 25] {
            let (mut st, _) = store(v, filler);
            let (pid, pname, forms) = PEOPLE[v % PEOPLE.len()];
            let year = 2029 + (v % 3);
            let today = format!("{year}-12-21");
            let window = [
                format!("{pname} will be out of office from 12/8 until 1/16."),
                format!("{pname} is OOO 12/14-1/9 and back after the holidays."),
                format!("{pname} will be on leave from 12/18 till 1/5."),
            ][v % 3]
                .clone();
            let past = format!("{pname} is out from 11/24 until 11/30 for the holiday week.");
            let vague = format!("{pname} mentioned they will be OOO.");
            let kinds = ["slack", "mail", "meeting-summary"];
            // (text, day stated): the window record is stated first, between or last
            let mut recs = vec![
                (past.clone(), format!("{year}-11-24")),
                (vague.clone(), format!("{year}-12-01")),
            ];
            recs.insert(v % 3, (window.clone(), format!("{year}-11-18")));
            let mut ids = Vec::new();
            for (i, (t, day)) in recs.iter().enumerate() {
                let d = format!("dw-{v}-{i}");
                st.docs.push((d.clone(), kinds[(v + i) % 3], day.clone()));
                ids.push((format!("w{v}{i}"), t.clone()));
                st.rows.push(row(
                    &ids[i].0,
                    &d,
                    day,
                    day,
                    t,
                    "",
                    [pname, forms[0], forms[1]][i % 3],
                    "event",
                ));
            }
            let id_of = |t: &str| ids.iter().find(|(_, x)| x == t).unwrap().0.clone();
            let who = [pname, forms[0], pid][v % 3];
            for q in [
                format!("When is {who} back from leave?"),
                format!("Is {who} out?"),
                format!("Is {who} on leave?"),
            ] {
                let p = ask(&st, &q, &today);
                let b = brought(&p, "availability");
                if b.first() != Some(&id_of(&window)) {
                    bad.push(format!(
                        "v{v} g{filler} {q:?}: brought {b:?}, the window holding today should be first"
                    ));
                }
                if !page_texts(&p).contains(&window) {
                    bad.push(format!(
                        "v{v} g{filler} {q:?}: the window holding today is not on the page"
                    ));
                }
            }
            // near miss: a named day keeps the record nearest it
            let p = ask(&st, &format!("Was {who} on leave around 11/27?"), &today);
            if brought(&p, "availability").first() != Some(&id_of(&past)) {
                bad.push(format!(
                    "v{v} g{filler}: a named day should bring the record nearest it: {:?} {ids:?}",
                    brought(&p, "availability")
                ));
            }
            // near miss: in February nothing holds today; the newest record comes first
            let p = ask(&st, &format!("Is {who} out?"), &format!("{}-02-20", year + 1));
            let b = brought(&p, "availability");
            if b.first() != Some(&id_of(&window)) && b.first() != Some(&id_of(&vague)) {
                bad.push(format!("v{v} g{filler}: with nothing holding today the nearest or newest should be first, got {b:?}"));
            }
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}
