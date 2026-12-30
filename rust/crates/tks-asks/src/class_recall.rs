//! Class tests of the `my_asks` recall pass (DECISIONS OA-2..OA-4; blind audit #5, a DEV set, `my_asks` misses). Synthetic worlds
//! (invented people and products, years 2029-2031) read through `commitments.asks` as the product does:
//! `class_hopeful_firm_commitment_is_an_action` (OA-2), `class_a_pass_along_does_not_finish_an_ask` (OA-3),
//! `class_a_consent_question_to_the_reader_is_an_ask` (OA-4), and the pure grammar of a message spoken to the reader
//! (`class_a_message_spoken_to_the_reader`, the rule OA-1 stores with). Near-misses for each; corpus-growth variants x 0 / 30.

use serde_json::{Map, Value, json};

use super::{D, R, READER, World, as_of_for, asks_at, growth, r, world};
use crate::closure::{not_an_action, only_passes_along, passes_along};
use crate::direct::{consent_question, request_to_you};

const ME: &str = "Tull, Brannoc <btull@example.com>";
const YS: &str = "Marr, Ysolde <ymarr@example.com>";
const CR: &str = "Rook, Caspian <crook@example.com>";
const TG: &str = "Gale, Tamsin <tgale@example.com>";

/// A chat document of one conversation and day (`(author, HH:MM, text)` in order) under the header the chat pull writes.
fn chat(key: &'static str, date: &'static str, chan: &str, msgs: &[(&str, &str, &str)]) -> D {
    let body: Vec<String> = msgs
        .iter()
        .map(|(a, t, x)| format!("--- {a} @ {date}T{t}:00Z\n{x}\n"))
        .collect();
    D {
        key,
        date,
        body: format!(
            "Source: slack\nSubject: {chan}: {}\nDate: {date}\nChannel: {chan}\n\n{}\n",
            msgs.first()
                .map_or("", |m| m.2)
                .chars()
                .take(40)
                .collect::<String>(),
            body.join("\n")
        ),
    }
}

fn with_growth(docs: &[D], recs: &[R], n: usize) -> World {
    let (gd, gr) = growth(n);
    let mut d = docs.to_vec();
    d.extend(gd);
    let mut rs = recs.to_vec();
    rs.extend(gr);
    world(&d, &rs)
}

fn every(w: &World, as_of: &str) -> Map<String, Value> {
    let v = asks_at(
        &w.root,
        as_of,
        &json!({"include_done": true, "include_stale": true, "include_involved": true, "include_lapsed": true,
                "limit": 200, "max_bytes": 28000}),
    );
    let mut out = Map::new();
    for x in v["asks"].as_array().unwrap() {
        out.insert(x["rec_id"].as_str().unwrap().to_string(), x.clone());
        for c in x["copies"].as_array().unwrap() {
            out.insert(c.as_str().unwrap().to_string(), x.clone());
        }
    }
    out
}

fn said(
    id: &'static str,
    doc: &'static str,
    text: &str,
    quote: &str,
    by: &'static str,
    at: &'static str,
) -> R {
    R {
        stated_by: Some(by),
        stated_at: Some(at),
        ..r(id, doc, text, quote)
    }
}

/// OA-2 (class `a hopeful firm commitment is an action`): a leading `hopefully` before the reader's own firm future (`I'll`, `I will`,
/// `I'm going to`) hedges when or whether it works out, not the commitment: the row is the reader's action item. `maybe`, `perhaps`,
/// `possibly`, `hopefully` with no firm future, and `I might` stay hedges (AC-5).
#[test]
pub(super) fn class_hopeful_firm_commitment_is_an_action() {
    let firm = [
        "Hopefully I'll be able to finish the Fenwick cutover today.",
        "hopefully I will have the Larch draft out by Friday",
        "So hopefully I'm going to wrap the Quarry migration tomorrow",
        "ok hopefully I'll get to the Saltash cleanup tonight",
        "Hopefully I’ll ship the Tidewell fix after standup",
        "and hopefully I am going to close out the Brisklane review this week",
    ];
    for q in firm {
        assert_eq!(
            not_an_action("Brannoc Tull will finish the work.", q),
            None,
            "{q}"
        );
    }
    let hedges = [
        "Maybe I'll look at the Fenwick cutover later",
        "Perhaps I will take the Larch draft",
        "Hopefully the Quarry build passes tonight",
        "hopefully we can sync on Saltash next week",
        "I might pick up the Tidewell fix",
        "possibly I'll review Brisklane if I have time",
    ];
    for q in hedges {
        assert_eq!(
            not_an_action("Brannoc Tull may do the work.", q),
            Some("hedged"),
            "{q}"
        );
    }
    // in the view: the reader's hopeful commitment is listed (its short window has lapsed a month later), the hedge is not
    let docs = vec![chat(
        "h1",
        "2030-03-04",
        "#fenwick-ops",
        &[
            (
                ME,
                "10:00",
                "still on the Fenwick redeploy. Hopefully I'll be able to finish it today.",
            ),
            (YS, "10:05", "thanks"),
            (ME, "10:06", "Maybe I'll look at the Ossory cleanup later"),
        ],
    )];
    let recs = vec![
        said(
            "hp",
            "h1",
            "Brannoc Tull is finishing the Fenwick redeploy, hoping to finish today.",
            "Hopefully I'll be able to finish it today.",
            "Tull, Brannoc",
            "2030-03-04",
        ),
        said(
            "hm",
            "h1",
            "Brannoc Tull may look at the Ossory cleanup later.",
            "Maybe I'll look at the Ossory cleanup later",
            "Tull, Brannoc",
            "2030-03-04",
        ),
    ];
    for n in [0, 30] {
        let w = with_growth(&docs, &recs, n);
        let all = every(&w, &as_of_for(&docs));
        assert!(all.contains_key("hp"), "hopeful commitment listed (+{n})");
        assert!(!all.contains_key("hm"), "a maybe is no action item (+{n})");
    }
}

/// OA-3 (class `a pass-along does not finish an ask`): a later finished record that only passes the conversation on (sends a person
/// the reader's way, forwards it to someone, cc's or loops someone in) finishes nothing of the reader's ask on the same topic, and a
/// greeting message of the reader made only of such a line contacts nobody about it (AP-3 `contacted`). Near-misses still close the
/// ask: the record does the ask's own work; the ask's own act is to forward or loop someone in; a contact message about the item.
#[test]
pub(super) fn class_a_pass_along_does_not_finish_an_ask() {
    let along = [
        "Sending tgale@ your way about the Larch hub",
        "forwarding this to @caspian for the Larch hub",
        "cc'ing Tamsin here on the Larch hub",
        "Looping in Caspian on the Larch hub ownership",
        "passing this along to you, Larch hub question",
        "Sent ymarr@ about the Larch hub ownership link",
    ];
    for q in along {
        assert!(passes_along("", q), "{q}");
    }
    let work = [
        "Added the ownership link to the Larch hub",
        "Sent the Larch report to finance",
        "pointing people to the prod Larch URL now",
        "copying the Larch files over tonight",
        "looping back on the Larch hub tomorrow",
        "FYI, I added the link to the Larch hub",
    ];
    for q in work {
        assert!(!passes_along("", q), "{q}");
    }
    assert!(only_passes_along(
        "Hi Oriel, cc'ing Tamsin on the Saltash contract."
    ));
    assert!(!only_passes_along(
        "Hi Oriel, cc'ing Tamsin. I need help with the Saltash contract renewal: the vendor wants a new SLA by the 20th and we have no owner for it yet."
    ));
    // (variant, documents, records, the ask, expected done)
    type Case = (&'static str, Vec<D>, Vec<R>, bool);
    let ask = |doc: &'static str| R {
        stated_by: Some("Marr, Ysolde"),
        stated_at: Some("2030-06-11"),
        ..r(
            "a",
            doc,
            "Brannoc Tull agreed to add a link in the Larch review board wiki stating that his org owns it.",
            "Could you put a link in the Larch review board wiki saying your org owns it?",
        )
    };
    let later = |id: &'static str,
                 doc: &'static str,
                 text: &str,
                 quote: &str,
                 owner: Option<&'static str>,
                 surf: &'static str| R {
        status: "done",
        owner,
        owner_surface: Some(surf),
        stated_at: Some("2030-06-11"),
        ..r(id, doc, text, quote)
    };
    let conv = |key: &'static str, last: (&'static str, &'static str, &'static str)| {
        chat(
            key,
            "2030-06-11",
            "DM with Ysolde Marr",
            &[
                (YS, "09:55", "hey, saw the new hub. Nice work"),
                (
                    YS,
                    "10:00",
                    "Could you put a link in the Larch review board wiki saying your org owns it?",
                ),
                (ME, "10:01", "sure will do."),
                last,
            ],
        )
    };
    let mut cases: Vec<Case> = Vec::new();
    let passes: [(&'static str, &'static str, &'static str, &'static str); 5] = [
        (
            "dp5",
            YS,
            "Sent tgale@ over to you on the Larch review board wiki",
            "Ysolde Marr sent tgale@ over to Brannoc Tull on the Larch review board wiki.",
        ),
        (
            "dp1",
            YS,
            "Sending tgale@ your way about the Larch review board wiki",
            "Ysolde Marr is sending tgale@ to Brannoc Tull about the Larch review board wiki.",
        ),
        (
            "dp2",
            YS,
            "forwarding this to @caspian about the Larch review board wiki",
            "Ysolde Marr is forwarding the thread to Caspian Rook about the Larch review board wiki.",
        ),
        (
            "dp3",
            ME,
            "cc'ing Tamsin here on the Larch review board wiki",
            "Brannoc Tull cc'd Tamsin Gale on the Larch review board wiki.",
        ),
        (
            "dp4",
            YS,
            "Looping in Caspian on the Larch review board wiki",
            "Ysolde Marr looped in Caspian Rook on the Larch review board wiki.",
        ),
    ];
    for (doc, who, line, text) in passes {
        // another person's pass-along carries no resolved owner, as extracted (the owner is checked by the same-document rule)
        let (owner, surf) = if who == ME {
            (Some(READER), "Brannoc Tull")
        } else {
            (None, "Ysolde Marr")
        };
        cases.push((
            doc,
            vec![conv(doc, (who, "10:30", line))],
            vec![ask(doc), later("b", doc, text, line, owner, surf)],
            false,
        ));
    }
    let mail = D {
        key: "dm1",
        date: "2030-06-11",
        body: format!(
            "Source: email\nSubject: Larch review board wiki\nDate: 2030-06-11\nFrom: {YS}\nTo: {ME}\n\n--- {YS} @ 2030-06-11T09:00:00Z\nHi Brannoc,\n\nCould you put a link in the Larch review board wiki saying your org owns it?\n\n--- {ME} @ 2030-06-11T09:30:00Z\nsure will do.\n\n--- {YS} @ 2030-06-11T11:00:00Z\nForwarding this to tgale@ about the Larch review board wiki.\n"
        ),
    };
    cases.push((
        "dm1 (mail)",
        vec![mail],
        vec![
            ask("dm1"),
            later(
                "b",
                "dm1",
                "Ysolde Marr is forwarding the mail to tgale@ about the Larch review board wiki.",
                "Forwarding this to tgale@ about the Larch review board wiki.",
                None,
                "Ysolde Marr",
            ),
        ],
        false,
    ));
    cases.push((
        "near-miss: the record does the work",
        vec![conv(
            "n1",
            (
                ME,
                "10:30",
                "done, put the ownership link in the Larch review board wiki",
            ),
        )],
        vec![
            ask("n1"),
            later(
                "b",
                "n1",
                "Brannoc Tull put the ownership link in the Larch review board wiki.",
                "done, put the ownership link in the Larch review board wiki",
                Some(READER),
                "Brannoc Tull",
            ),
        ],
        true,
    ));
    cases.push((
        "near-miss: the ask is to forward it",
        vec![chat(
            "n2",
            "2030-06-11",
            "DM with Ysolde Marr",
            &[
                (YS, "09:55", "hey, one more thing"),
                (
                    YS,
                    "10:00",
                    "Could you forward the Larch hub owners list to Tamsin?",
                ),
                (ME, "10:01", "sure will do."),
                (ME, "10:30", "Forwarded the Larch hub owners list to tgale@"),
            ],
        )],
        vec![
            R {
                stated_by: Some("Marr, Ysolde"),
                ..r(
                    "a",
                    "n2",
                    "Brannoc Tull agreed to forward the Larch hub owners list to Tamsin Gale.",
                    "Could you forward the Larch hub owners list to Tamsin?",
                )
            },
            later(
                "b",
                "n2",
                "Brannoc Tull forwarded the Larch hub owners list to Tamsin Gale.",
                "Forwarded the Larch hub owners list to tgale@",
                Some(READER),
                "Brannoc Tull",
            ),
        ],
        true,
    ));
    for (name, docs, recs, want) in &cases {
        for n in [0, 30] {
            let w = with_growth(docs, recs, n);
            let all = every(&w, &as_of_for(docs));
            let got = all.get("a").map_or("missing", |x| x["band"].as_str().unwrap());
            assert_eq!(got == "done", *want, "{name} (+{n}): {got}");
        }
    }
    // AP-3 `contacted`: a greeting line made only of a cc does not contact the person about the ask; a real message does
    for (body, want) in [
        ("Hi Oriel, cc'ing Tamsin on the Saltash contract.", false),
        (
            "Hi Oriel,\n\nI need help with the Saltash contract renewal.\n\nThanks,\nBrannoc",
            true,
        ),
    ] {
        let docs = vec![
            chat(
                "c1",
                "2030-12-18",
                "DM with Ysolde Marr",
                &[
                    (
                        YS,
                        "21:00",
                        "Best to follow up with Oriel Vance on the Saltash contract.",
                    ),
                    (ME, "21:05", "Ok, thanks, I will reach out to him."),
                ],
            ),
            chat("c2", "2030-12-18", "DM with Oriel Vance", &[(ME, "22:00", body)]),
        ];
        let recs = vec![said(
            "a",
            "c1",
            "Brannoc will reach out to Oriel Vance about the Saltash contract.",
            "Ok, thanks, I will reach out to him.",
            "Tull, Brannoc",
            "2030-12-18",
        )];
        let w = world(&docs, &recs);
        let all = every(&w, &as_of_for(&docs));
        let got = all.get("a").map_or("missing", |x| x["band"].as_str().unwrap());
        assert_eq!(got == "done", want, "contacted with {body:?}: {got}");
    }
}

/// OA-4 (class `a consent question to the reader is an ask`): in a chat message spoken to the reader (a direct message, a
/// two-person conversation, or an answer to the reader's message), another person's question asking the reader's consent to
/// something they would do with or for the reader (`Can I book half an hour with you next week?`) is an ask of the reader, whoever
/// the extraction made the owner. Near-misses: a group conversation where the question answers someone else, a question to a
/// group or to `someone`, a statement, the reader's own question, a question that @-mentions another person.
#[test]
pub(super) fn class_a_consent_question_to_the_reader_is_an_ask() {
    for q in [
        "Can I book half an hour with you next week?",
        "Could we meet on Thursday to go over the Fenwick plan?",
        "Shall I send you the Larch draft tonight?",
        "can I grab some time with you tomorrow to walk through the Quarry budget?",
        "May I add you as a reviewer on the Saltash doc?",
        "Could we sync Friday on the Tidewell rollout?",
    ] {
        assert!(consent_question(q), "{q}");
    }
    for q in [
        "Can I get a review from someone on the Larch doc?",
        "Can we all meet Friday?",
        "I can set up some time with you next week.",
        "@Caspian can I set up some time with you?",
        "Can I just say the Fenwick dashboard looks great",
        "Can you set up some time next week?",
    ] {
        assert!(!consent_question(q), "{q}");
    }
    // (variant, conversation, author's message, expected addressee of the reader)
    type Consent<'a> = (&'a str, &'a str, Vec<(&'a str, &'a str, &'a str)>, bool);
    let cases: Vec<Consent<'_>> = vec![
        (
            "direct message",
            "DM with Ysolde Marr",
            vec![(
                YS,
                "15:00",
                "I would like to go over your notes on the Larch doc. Can I book half an hour with you next week?",
            )],
            true,
        ),
        (
            "direct message, the reader spoke first",
            "DM with Caspian Rook",
            vec![
                (ME, "09:00", "The Fenwick plan is in the doc."),
                (
                    CR,
                    "09:10",
                    "Could we meet on Thursday to go over the Fenwick plan?",
                ),
            ],
            true,
        ),
        (
            "answer in a channel",
            "#quarry-budget",
            vec![
                (ME, "11:00", "Posted the Quarry budget sheet."),
                (
                    TG,
                    "11:02",
                    "can I grab some time with you tomorrow to walk through the Quarry budget?",
                ),
            ],
            true,
        ),
        (
            "two-person channel",
            "#ysolde-direct",
            vec![
                (ME, "08:00", "Saltash doc is ready for eyes."),
                (YS, "08:30", "May I add you as a reviewer on the Saltash doc?"),
            ],
            true,
        ),
        (
            "near-miss: answers someone else",
            "#quarry-budget",
            vec![
                (ME, "11:00", "Posted the Quarry budget sheet."),
                (CR, "11:01", "Tamsin, the totals look off."),
                (
                    TG,
                    "11:02",
                    "can I grab some time with you tomorrow to walk through the Quarry budget?",
                ),
            ],
            false,
        ),
        (
            "near-miss: a group question",
            "DM with Ysolde Marr",
            vec![(YS, "15:00", "Can we all meet Friday on the Larch doc?")],
            false,
        ),
        (
            "near-miss: a statement",
            "DM with Ysolde Marr",
            vec![(
                YS,
                "15:00",
                "I can set up some time with you next week on the Larch doc.",
            )],
            false,
        ),
        (
            "near-miss: @-mentions another person",
            "#quarry-budget",
            vec![
                (ME, "11:00", "Posted the Quarry budget sheet."),
                (
                    TG,
                    "11:02",
                    "@Caspian can I grab some time with you tomorrow on the Quarry budget?",
                ),
            ],
            false,
        ),
    ];
    for (name, chan, msgs, want) in cases {
        let docs = vec![chat("q1", "2031-02-10", chan, &msgs)];
        let (who, _, quote) = *msgs.last().unwrap();
        let (login, surf, by) = match who {
            YS => ("ymarr", "Ysolde Marr", "Marr, Ysolde"),
            CR => ("crook", "Caspian Rook", "Rook, Caspian"),
            _ => ("tgale", "Tamsin Gale", "Gale, Tamsin"),
        };
        let recs = vec![R {
            status: "planned",
            owner: Some(login),
            owner_surface: Some(surf),
            ..said(
                "q",
                "q1",
                &format!("{surf} wants to set up time with Brannoc Tull."),
                quote,
                by,
                "2031-02-10",
            )
        }];
        for n in [0, 30] {
            let w = with_growth(&docs, &recs, n);
            let all = every(&w, &as_of_for(&docs));
            let role = all.get("q").map(|x| x["role"].as_str().unwrap().to_string());
            if (role.as_deref() == Some("addressee")) != want {
                eprintln!("{name}: {}", serde_json::to_string(&all).unwrap());
            }
            assert_eq!(
                role.as_deref() == Some("addressee"),
                want,
                "{name} (+{n}): {role:?}"
            );
        }
    }
}

/// OA-1's grammar (class `a message spoken to the reader`): a request to the person spoken to (`can you`, `please`, `you need to`,
/// an access request), not worded for a group, a conditional offer or an @-mention of someone else.
#[test]
pub(super) fn class_a_message_spoken_to_the_reader() {
    for q in [
        "Can you update the Larch voting template?",
        "please add the growth areas when you get a chance",
        "Need access",
        "could you send me the Fenwick runbook link",
        "You need to approve the Saltash CR before Friday",
        "I can't open the Quarry doc, can you share it?",
    ] {
        assert!(request_to_you(q), "{q}");
    }
    for q in [
        "please encourage your teams to add questions",
        "Can you all review the Tidewell plan?",
        "@Caspian can you update the template?",
        "please find the Larch notes attached",
        "Thanks for the Fenwick runbook",
        "I need to update the Saltash template",
    ] {
        assert!(!request_to_you(q), "{q}");
    }
    for c in crate::direct::constants() {
        assert!(c.check().is_ok(), "{}", c.pattern);
    }
    for c in crate::closure::oa_constants() {
        assert!(c.check().is_ok(), "{}", c.pattern);
    }
}

/// A chat document with its source key (`Id: sl-<channel>-<day>`) and `Channel:` header.
fn keyed(
    key: &'static str,
    date: &'static str,
    id: Option<&str>,
    chan: &str,
    msgs: &[(&str, &str, &str)],
) -> D {
    let mut d = chat(key, date, chan, msgs);
    if let Some(i) = id {
        d.body = d.body.replacen(
            "Subject:",
            &format!("Id: sl-{i}-{}\nSubject:", date.replace('-', "")),
            1,
        );
    }
    d
}

/// OA-5 (class `one conversation is one channel id`): AC-1b lets a later day's record close an ask on fewer shared words when both
/// documents are one conversation. The conversation is the channel id of the source key, not the `Channel:` header: a header that
/// names nobody (`DM`, `Group DM`) is shared by the DMs of different people. Near-misses still close: the same channel id on a later
/// day (bare or named header), a named channel without a key.
#[test]
pub(super) fn class_one_conversation_is_one_channel_id() {
    // (variant, ask doc (id, header), later doc (id, header), expected done)
    type Side<'a> = (Option<&'a str>, &'a str);
    let cases: [(&str, Side<'_>, Side<'_>, bool); 7] = [
        (
            "two DMs with different people, bare headers",
            (Some("D0AAAA1111"), "DM"),
            (Some("D0BBBB2222"), "DM"),
            false,
        ),
        (
            "two group DMs, bare headers",
            (Some("G0AAAA1111"), "Group DM"),
            (Some("G0BBBB2222"), "Group DM"),
            false,
        ),
        (
            "two DMs without keys, bare headers",
            (None, "DM"),
            (None, "DM"),
            false,
        ),
        (
            "a DM and a channel",
            (Some("D0AAAA1111"), "DM"),
            (Some("C0CCCC3333"), "#larch-ops"),
            false,
        ),
        (
            "near-miss: the same DM the next day",
            (Some("D0AAAA1111"), "DM"),
            (Some("D0AAAA1111"), "DM"),
            true,
        ),
        (
            "near-miss: the same named DM",
            (Some("D0AAAA1111"), "DM with Ysolde Marr"),
            (Some("D0AAAA1111"), "DM with Ysolde Marr"),
            true,
        ),
        (
            "near-miss: a named channel without keys",
            (None, "#larch-ops"),
            (None, "#larch-ops"),
            true,
        ),
    ];
    for (name, (ia, ca), (ib, cb), want) in cases {
        let docs = vec![
            keyed(
                "k1",
                "2030-08-04",
                ia,
                ca,
                &[
                    (YS, "09:00", "hey"),
                    (
                        YS,
                        "09:05",
                        "Can you rotate the Quarry signing key for the backup jobs?",
                    ),
                    (ME, "09:06", "will do"),
                ],
            ),
            keyed(
                "k2",
                "2030-08-05",
                ib,
                cb,
                &[(ME, "10:00", "rotated the Quarry credentials")],
            ),
        ];
        let recs = vec![
            said(
                "a",
                "k1",
                "Brannoc Tull will rotate the Quarry signing key for the backup jobs.",
                "will do",
                "Tull, Brannoc",
                "2030-08-04",
            ),
            R {
                status: "done",
                stated_at: Some("2030-08-05"),
                ..said(
                    "b",
                    "k2",
                    "Brannoc Tull rotated the Quarry credentials.",
                    "rotated the Quarry credentials",
                    "Tull, Brannoc",
                    "2030-08-05",
                )
            },
        ];
        for n in [0, 30] {
            let w = with_growth(&docs, &recs, n);
            let all = every(&w, &as_of_for(&docs));
            let got = all.get("a").map_or("missing", |x| x["band"].as_str().unwrap());
            assert_eq!(got == "done", want, "{name} (+{n}): {got}");
        }
    }
}

/// OA-5b (class `a relative clause withdraws nothing`, found by OA-5 joining a group DM's days): `is / are not needed` withdraws an ask
/// (AP-3) only when the ask's item is its subject, not in a relative clause about other things (`remove the ones that are not needed`).
#[test]
pub(super) fn class_a_relative_clause_withdraws_nothing() {
    use crate::precision::withdraws;
    for p in [
        "The Larch quota report is not needed anymore.",
        "this is not a problem, the restructure clears it",
        "Ossory backfill is not required after all",
        "The Fenwick audit is not necessary now",
        "never mind the Tidewell dashboard",
        "Please disregard my ask about the Saltash export.",
    ] {
        assert!(withdraws(p), "{p}");
    }
    for p in [
        "can you check the Larch packages and drop the ones that are not needed for the public build?",
        "drop the Fenwick rows which are not required by the audit",
        "list the Quarry alarms that are not needed and delete them",
        "clean up the Saltash ones that are not necessary",
        "please flag the Tidewell checks which are not a problem for us",
        "find the Brisklane stacks that is not required",
    ] {
        assert!(!withdraws(p), "{p}");
    }
}
