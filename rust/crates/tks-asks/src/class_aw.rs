//! Class tests of asks-waiting (DECISIONS AW-1, AW-2; blind audits #5 and #6 are DEV sets). Synthetic worlds (invented people and
//! products, years 2029-2031) read through `commitments.asks` as the product does; near-misses for each class; corpus-growth variants
//! x 0 / 30 unrelated documents.
//!
//! - `class_a_request_of_another_is_waiting` (AW-1): an open action of another person that the reader requested is listed in the band
//!   `waiting` with its owner, only with `include_waiting`; an offer, advice, a standing instruction, a relayed plan, a schedule, an
//!   unowned or someone else's record is not; the owner's answer closes it, an acknowledgement does not; a day long past lapses it.
//! - `class_a_blocker_addressed_to_the_reader_is_an_ask` (AW-2): a blocker record that asks the reader to remove the obstacle (`you
//!   might have to give permissions`, `only @<reader> can resolve these`) is an ask of the reader in the default view; the reader's own
//!   obstacle, a status report naming them owner, a blocker spoken to nobody and one with no request are not.

#![allow(clippy::too_many_lines)] // tables of synthetic variants

use serde_json::{Map, Value, json};

use super::{D, R, World, asks_at, doc, growth, r, world};
use crate::waiting::{asks_reader, is_request, mentioned_in, same_person, wants_answer};

const ME: &str = "Tull, Brannoc <btull@example.com>";
const YS: &str = "Marr, Ysolde <ymarr@example.com>";
const CR: &str = "Rook, Caspian <crook@example.com>";
const EF: &str = "Fyfe, Elowen <efyfe@example.com>";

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
            "Source: slack\nSubject: {chan}: conversation\nDate: {date}\nChannel: {chan}\n\n{}\n",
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

/// The asks of a view by rec id.
fn view(w: &World, as_of: &str, args: &Value) -> (Map<String, Value>, Value) {
    let mut a = args.as_object().cloned().unwrap_or_default();
    a.insert("limit".into(), json!(200));
    a.insert("max_bytes".into(), json!(28000));
    let v = asks_at(&w.root, as_of, &Value::Object(a));
    let mut out = Map::new();
    for x in v["asks"].as_array().unwrap() {
        out.insert(x["rec_id"].as_str().unwrap().to_string(), x.clone());
    }
    (out, v)
}

/// A record of another person's action stated by the reader.
fn req(
    id: &'static str,
    doc: &'static str,
    owner: (&'static str, &'static str),
    text: &str,
    quote: &str,
) -> R {
    R {
        owner: Some(owner.0),
        owner_surface: Some(owner.1),
        stated_by: Some("Tull, Brannoc"),
        ..r(id, doc, text, quote)
    }
}

#[test]
pub(super) fn class_a_request_of_another_is_waiting() {
    for rx in crate::waiting::constants() {
        rx.check().unwrap();
    }
    let me = |s: &str| ["Brannoc", "Brannoc Tull", "Tull, Brannoc"].contains(&s);
    // the rule: a request in the reader's words or a reported asking; not an offer, advice, a standing instruction, a relayed plan
    for (text, quote, want) in [
        (
            "Ysolde is asked to send the rollout plan.",
            "can you send me the rollout plan?",
            true,
        ),
        (
            "Brannoc Tull asked Caspian Rook to approve RV-90211.",
            "https://review.example.com/RV-90211",
            true,
        ),
        (
            "On 2030-03-02 Brannoc Tull followed up asking Elowen whether the audit started.",
            "just checking back in",
            true,
        ),
        (
            "Tamsin should review the Pennant budget.",
            "please review the Pennant budget by Friday",
            true,
        ),
        (
            "Oriel is asked whether the vendor replied.",
            "any update from the vendor?",
            true,
        ),
        (
            "Caspian is looking at the outage with Brannoc.",
            "Caspian is looking at this with me",
            false,
        ),
        (
            "Ysolde will rename the endpoint.",
            "the platform team will rename it for us",
            false,
        ),
        (
            "Elowen should coordinate with on-call if needed.",
            "please sync with the duty engineer if you need help",
            false,
        ),
        (
            "Brannoc advises Caspian to talk to Oriel first.",
            "I'd chat with Oriel first",
            false,
        ),
        (
            "Tamsin should account for dependency effort.",
            "make sure you account for any effort from the dependencies",
            false,
        ),
        (
            "Ysolde is encouraged to send a recap.",
            "I encourage you to send a recap",
            false,
        ),
        (
            "The recipient can deploy whenever.",
            "you can push to staging whenever you get a chance",
            false,
        ),
        (
            "Dana Ivo asked Caspian to file the ticket.",
            "Dana wants the ticket filed",
            false,
        ),
    ] {
        assert_eq!(is_request(text, quote, &me), want, "{text} | {quote}");
    }
    assert!(same_person("Lee", "Park, Lee <lpark@example.com>"));
    assert!(same_person("Park, Lee", "Park, Lee <lpark@example.com>"));
    assert!(!same_person("Lee Kim", "Park, Lee <lpark@example.com>"));
    assert!(mentioned_in("@Ysolde Marr is it blocked on @Caspian Rook?", CR));
    assert!(!mentioned_in("is it blocked on Caspian?", CR));
    assert!(wants_answer("", "can you confirm the gamma stage is idle?"));
    assert!(!wants_answer("", "Are you able to add me as an owner?"));

    // the store: one world per variant, read with and without include_waiting
    let ys = ("ymarr", "Ysolde");
    let cr = ("crook", "Caspian Rook");
    let ef = ("efyfe", "Elowen Fyfe");
    #[allow(clippy::type_complexity)]
    let cases: Vec<(&str, Vec<D>, Vec<R>, &str, &str)> = vec![
        // a DM request with no reply: waiting
        (
            "dm request",
            vec![chat(
                "c1",
                "2030-04-02",
                "DM with Ysolde Marr",
                &[(
                    ME,
                    "10:00",
                    "@Ysolde Marr can you send me the Quillon rollout plan?",
                )],
            )],
            vec![req(
                "a",
                "c1",
                ys,
                "Ysolde is asked to send the Quillon rollout plan.",
                "can you send me the Quillon rollout plan?",
            )],
            "2030-04-20",
            "waiting",
        ),
        // a mail request with a due day still ahead: waiting (the due is kept)
        (
            "mail with due",
            vec![doc(
                "m1",
                "email",
                "2031-01-10",
                "Budget",
                &format!(
                    "--- {ME} @ 2031-01-10T09:00:00Z\nCaspian, please review the Tidecall budget by 1/20.\n"
                ),
            )],
            vec![R {
                due: Some("2031-01-20"),
                ..req(
                    "a",
                    "m1",
                    cr,
                    "Caspian Rook must review the Tidecall budget by 2031-01-20.",
                    "please review the Tidecall budget by 1/20",
                )
            }],
            "2031-01-15",
            "waiting",
        ),
        // the text reports the reader asking, the quote is a link
        (
            "reported asking",
            vec![chat(
                "c1",
                "2029-11-04",
                "#harrow-devs",
                &[(ME, "15:00", "https://review.example.com/RV-77120")],
            )],
            vec![req(
                "a",
                "c1",
                cr,
                "Brannoc Tull asks Caspian Rook to approve RV-77120.",
                "https://review.example.com/RV-77120",
            )],
            "2029-11-20",
            "waiting",
        ),
        // the owner answered an information question in the thread: done
        (
            "answered question",
            vec![chat(
                "c1",
                "2030-02-03",
                "DM with Caspian Rook",
                &[
                    (
                        ME,
                        "10:00",
                        "@Caspian Rook can you confirm the Marrowgate gamma is not serving traffic?",
                    ),
                    (CR, "10:05", "Correct, no traffic there"),
                ],
            )],
            vec![req(
                "a",
                "c1",
                cr,
                "Brannoc asked Caspian to confirm the Marrowgate gamma is idle.",
                "can you confirm the Marrowgate gamma is not serving traffic?",
            )],
            "2030-02-20",
            "done",
        ),
        // an acknowledgement answers nothing: still waiting
        (
            "acknowledged",
            vec![chat(
                "c1",
                "2030-02-03",
                "DM with Caspian Rook",
                &[
                    (
                        ME,
                        "10:00",
                        "can you please make sure you clicked the Saltreed verification link?",
                    ),
                    (CR, "11:00", "Yes, taking a look now"),
                ],
            )],
            vec![req(
                "a",
                "c1",
                cr,
                "Caspian must confirm the Saltreed verification.",
                "can you please make sure you clicked the Saltreed verification link?",
            )],
            "2030-02-20",
            "waiting",
        ),
        // a progress question takes any reply, `not yet` included: done
        (
            "progress question",
            vec![chat(
                "c1",
                "2029-10-13",
                "DM with Elowen Fyfe",
                &[
                    (
                        ME,
                        "09:00",
                        "Hey Elowen, have you had a chance to try the Brisklane portal?",
                    ),
                    (EF, "13:00", "I haven't yet, the need has not come up"),
                ],
            )],
            vec![req(
                "a",
                "c1",
                ef,
                "Brannoc asks Elowen whether she tried the Brisklane portal.",
                "Hey Elowen, have you had a chance to try the Brisklane portal?",
            )],
            "2029-10-30",
            "done",
        ),
        // the owner's answer in the next day's document of the same conversation, on the same item: done
        (
            "answer next day",
            vec![
                chat(
                    "c1",
                    "2030-05-14",
                    "Group DM with Elowen Fyfe",
                    &[(
                        ME,
                        "13:30",
                        "@Elowen Fyfe can you explain how the Wrenfield metrics are used?",
                    )],
                ),
                chat(
                    "c2",
                    "2030-05-15",
                    "Group DM with Elowen Fyfe",
                    &[(
                        EF,
                        "09:00",
                        "The Wrenfield metrics are the adoption numbers the planning team asked for",
                    )],
                ),
            ],
            vec![req(
                "a",
                "c1",
                ef,
                "Brannoc asked Elowen to explain how the Wrenfield metrics are used.",
                "@Elowen Fyfe can you explain how the Wrenfield metrics are used?",
            )],
            "2030-05-30",
            "done",
        ),
        // the day it was wanted for is long past: lapsed, never done
        (
            "long past",
            vec![chat(
                "c1",
                "2030-09-01",
                "DM with Ysolde Marr",
                &[(ME, "10:00", "Are you able to present the Ossory review on 9/3?")],
            )],
            vec![R {
                due: Some("2030-09-03"),
                ..req(
                    "a",
                    "c1",
                    ys,
                    "Brannoc asked Ysolde whether she can present the Ossory review on 2030-09-03.",
                    "Are you able to present the Ossory review on 9/3?",
                )
            }],
            "2030-10-30",
            "lapsed",
        ),
        // near-misses: not listed anywhere
        (
            "relayed plan",
            vec![chat(
                "c1",
                "2030-04-02",
                "#harrow-devs",
                &[(ME, "10:00", "Caspian is looking at the Tidewell outage with me")],
            )],
            vec![req(
                "a",
                "c1",
                cr,
                "Caspian is investigating the Tidewell outage with Brannoc.",
                "Caspian is looking at the Tidewell outage with me",
            )],
            "2030-04-20",
            "missing",
        ),
        (
            "offer",
            vec![chat(
                "c1",
                "2030-04-02",
                "DM with Ysolde Marr",
                &[(
                    ME,
                    "10:00",
                    "please sync with the duty engineer if you need help next week",
                )],
            )],
            vec![req(
                "a",
                "c1",
                ys,
                "Ysolde should coordinate with the on-call if support is needed.",
                "please sync with the duty engineer if you need help next week",
            )],
            "2030-04-20",
            "missing",
        ),
        (
            "standing instruction",
            vec![chat(
                "c1",
                "2030-04-02",
                "DM with Ysolde Marr",
                &[(
                    ME,
                    "10:00",
                    "please make sure you finish the asks before you sign off",
                )],
            )],
            vec![req(
                "a",
                "c1",
                ys,
                "Ysolde should finish the asks before signing off.",
                "please make sure you finish the asks before you sign off",
            )],
            "2030-04-20",
            "missing",
        ),
        (
            "schedule",
            vec![chat(
                "c1",
                "2030-12-16",
                "#harrow-devs",
                &[(ME, "10:00", "| Thu 12/24 | Caspian |")],
            )],
            vec![R {
                status: "planned",
                ..req(
                    "a",
                    "c1",
                    cr,
                    "Caspian is on call on Thu 12/24.",
                    "| Thu 12/24 | Caspian |",
                )
            }],
            "2030-12-20",
            "missing",
        ),
        (
            "no owner",
            vec![chat(
                "c1",
                "2030-04-02",
                "#harrow-devs",
                &[(ME, "10:00", "@here please review the Pennant schedule")],
            )],
            vec![R {
                owner: None,
                owner_surface: None,
                ..req(
                    "a",
                    "c1",
                    cr,
                    "Team members are asked to review the Pennant schedule.",
                    "@here please review the Pennant schedule",
                )
            }],
            "2030-04-20",
            "missing",
        ),
        (
            "someone else's words",
            vec![chat(
                "c1",
                "2030-04-02",
                "#harrow-devs",
                &[(YS, "10:00", "Caspian can you send the Pennant schedule?")],
            )],
            vec![R {
                stated_by: Some("Marr, Ysolde"),
                ..req(
                    "a",
                    "c1",
                    cr,
                    "Ysolde asked Caspian to send the Pennant schedule.",
                    "Caspian can you send the Pennant schedule?",
                )
            }],
            "2030-04-20",
            "missing",
        ),
    ];
    for (name, docs, recs, as_of, want) in &cases {
        for grow in [0usize, 30] {
            let w = with_growth(docs, recs, grow);
            let (wide, res) = view(
                &w,
                as_of,
                &json!({"include_waiting": true, "include_done": true, "include_lapsed": true, "include_stale": true}),
            );
            let got = wide.get("a").map_or("missing", |x| x["band"].as_str().unwrap());
            assert_eq!(got, *want, "{name} (+{grow}): {:?}", wide.get("a"));
            if got != "missing" {
                assert_eq!(wide["a"]["role"], json!("waiting"), "{name}");
                assert!(
                    wide["a"]["owner"].as_str().is_some_and(|o| !o.is_empty()),
                    "{name}"
                );
                assert!(res["counts"]["waiting"].is_number(), "{name}");
            }
            // never in the default view, and the default answer has no waiting count
            let (def, dres) = view(&w, as_of, &json!({}));
            assert!(
                !def.contains_key("a"),
                "{name} (+{grow}) default: {:?}",
                def.get("a")
            );
            assert!(dres["counts"].get("waiting").is_none(), "{name}");
            assert!(
                !dres["listed"].as_array().unwrap().contains(&json!("waiting")),
                "{name}"
            );
        }
    }
    // a request in a different year and wording, and its text block names the owner
    let docs = vec![chat(
        "c1",
        "2029-06-05",
        "DM with Caspian Rook",
        &[(
            ME,
            "08:00",
            "Hi Caspian, what is the process for the Ossory sign-off?",
        )],
    )];
    let recs = vec![req(
        "a",
        "c1",
        cr,
        "Brannoc asked Caspian what the process for the Ossory sign-off is.",
        "Hi Caspian, what is the process for the Ossory sign-off?",
    )];
    let w = world(&docs, &recs);
    let (_, answer) = view(&w, "2029-06-20", &json!({"include_waiting": true}));
    let text = crate::my_asks::render(&answer);
    assert!(
        text.contains("[waiting]") && text.contains("waiting on Caspian Rook"),
        "{text}"
    );
}

#[test]
pub(super) fn class_a_blocker_addressed_to_the_reader_is_an_ask() {
    for (q, want) in [
        (
            "guess you might have to grant me access - right now i'm unable to open it",
            true,
        ),
        (
            "is there a list you need to put Caspian on so he can view it?",
            true,
        ),
        ("you'll need to approve the Pennant change first", true),
        ("can you grant me access to the Wrenfield dashboard?", true),
        ("i'm not able to see it", false),
        ("it might need more permissions", false),
        ("we are blocked on the vendor", false),
    ] {
        assert_eq!(asks_reader(q), want, "{q}");
    }
    let blk = |id: &'static str, doc: &'static str, by: &'static str, text: &str, quote: &str| R {
        kind: "blocker",
        status: "blocked",
        owner: None,
        owner_surface: None,
        stated_by: Some(by),
        ..r(id, doc, text, quote)
    };
    #[allow(clippy::type_complexity)]
    let cases: Vec<(&str, Vec<D>, Vec<R>, &str, bool)> = vec![
        // a channel reply to the reader's message that asks them to grant access
        (
            "reply asks the reader",
            vec![chat(
                "c1",
                "2030-09-29",
                "#harrow-general",
                &[
                    (
                        ME,
                        "10:16",
                        "@Ysolde Marr can you please look at https://tickets.example.com/D4910?",
                    ),
                    (
                        CR,
                        "10:17",
                        "guess you might have to grant me access - right now i'm unable to open it",
                    ),
                ],
            )],
            vec![blk(
                "a",
                "c1",
                "Rook, Caspian",
                "Caspian Rook cannot see ticket D4910 and needs permissions.",
                "guess you might have to grant me access - right now i'm unable to open it",
            )],
            "2030-10-10",
            true,
        ),
        // a direct message asking the reader to add someone to a group
        (
            "dm asks the reader",
            vec![chat(
                "c1",
                "2031-02-06",
                "DM with Elowen Fyfe",
                &[(
                    EF,
                    "23:00",
                    "Caspian said he cant view the findings, is there a list you need to put Caspian on so he can view them?",
                )],
            )],
            vec![blk(
                "a",
                "c1",
                "Fyfe, Elowen",
                "Caspian cannot view the findings, so he cannot fix them.",
                "is there a list you need to put Caspian on so he can view them?",
            )],
            "2031-02-20",
            true,
        ),
        // near-misses
        (
            "the reader's own obstacle",
            vec![chat(
                "c1",
                "2030-09-29",
                "DM with Ysolde Marr",
                &[(
                    ME,
                    "10:00",
                    "I need access to the Wrenfield doc, you might have to share it",
                )],
            )],
            vec![R {
                owner: Some("btull"),
                owner_surface: Some("Brannoc"),
                ..blk(
                    "a",
                    "c1",
                    "Tull, Brannoc",
                    "Brannoc needs access to the Wrenfield doc.",
                    "I need access to the Wrenfield doc, you might have to share it",
                )
            }],
            "2030-10-10",
            false,
        ),
        (
            "a status report naming the reader owner",
            vec![chat(
                "c1",
                "2030-11-24",
                "#harrow-devs",
                &[(
                    YS,
                    "08:00",
                    "still blocked - approval 7b56 failed, no retry fired",
                )],
            )],
            vec![R {
                owner: Some("btull"),
                owner_surface: Some("Brannoc Tull"),
                ..blk(
                    "a",
                    "c1",
                    "Marr, Ysolde",
                    "The Tidewell pipeline is still blocked: the approval gate failed.",
                    "still blocked - approval 7b56 failed, no retry fired",
                )
            }],
            "2030-12-01",
            false,
        ),
        (
            "spoken to nobody",
            vec![chat(
                "c1",
                "2030-04-02",
                "#harrow-devs",
                &[
                    (YS, "09:00", "deploy is stuck"),
                    (
                        CR,
                        "09:05",
                        "you might have to give the role permissions, I can't see it",
                    ),
                ],
            )],
            vec![blk(
                "a",
                "c1",
                "Rook, Caspian",
                "Caspian cannot see the role.",
                "you might have to give the role permissions, I can't see it",
            )],
            "2030-04-20",
            false,
        ),
        (
            "no request",
            vec![chat(
                "c1",
                "2030-04-02",
                "DM with Ysolde Marr",
                &[
                    (ME, "09:00", "can you look at D5512?"),
                    (YS, "09:05", "dont have access"),
                ],
            )],
            vec![blk(
                "a",
                "c1",
                "Marr, Ysolde",
                "Ysolde has no access to D5512.",
                "dont have access",
            )],
            "2030-04-20",
            false,
        ),
    ];
    for (name, docs, recs, as_of, want) in &cases {
        for grow in [0usize, 30] {
            let w = with_growth(docs, recs, grow);
            let (def, _) = view(&w, as_of, &json!({}));
            assert_eq!(
                def.contains_key("a"),
                *want,
                "{name} (+{grow}): {:?}",
                def.get("a")
            );
            if *want {
                assert_eq!(def["a"]["role"], json!("addressee"), "{name}");
            }
        }
    }
}
