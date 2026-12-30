//! Class tests of the `my_asks` fixes after blind audit #6 (DECISIONS A6-1..A6-8; audit #6 is a DEV set). Synthetic worlds (invented
//! people and products, years 2029-2031) read through `commitments.asks` as the product does; near-misses for each class; corpus-growth
//! variants x 0 / 30 unrelated documents.
//!
//! - `class_an_offer_a_wish_or_a_status_is_no_commitment` (A6-1)
//! - `class_one_meeting_moved_is_one_act` (A6-3)
//! - `class_an_answered_question_is_done` (A6-4)
//! - `class_a_reply_on_another_topic_finishes_nothing` (A6-7)
//! - `class_a_question_or_a_later_episode_finishes_nothing` (A6-8)

use serde_json::{Map, Value, json};

use super::{D, R, World, as_of_for, asks_at, doc, growth, r, thread, world};
use crate::closure::{
    answer_about, asks_information, gives_answer, not_an_action, numbers_named, reports_asking,
};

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
            "Source: slack\nSubject: {chan}: conversation\nDate: {date}\nChannel: {chan}\n\n{}\n",
            body.join("\n")
        ),
    }
}

/// [`chat`] with the source key the chat pull writes (`Id: sl-<channel id>-<day>`), which makes documents of one channel one
/// conversation (OA-5).
fn chat_in(key: &'static str, date: &'static str, chan: &str, id: &str, msgs: &[(&str, &str, &str)]) -> D {
    let mut d = chat(key, date, chan, msgs);
    d.body = d.body.replacen(
        "Source: slack\n",
        &format!("Source: slack\nId: sl-{id}-{}\n", date.replace('-', "")),
        1,
    );
    d
}

fn with_growth(docs: &[D], recs: &[R], n: usize) -> World {
    let (gd, gr) = growth(n);
    let mut d = docs.to_vec();
    d.extend(gd);
    let mut rs = recs.to_vec();
    rs.extend(gr);
    world(&d, &rs)
}

/// Every ask in every band, by rec id (copies included); and the default view's rec ids.
fn views(w: &World, as_of: &str) -> (Map<String, Value>, Vec<String>) {
    let all = asks_at(
        &w.root,
        as_of,
        &json!({"include_done": true, "include_stale": true, "include_involved": true, "include_lapsed": true,
                "limit": 200, "max_bytes": 28000}),
    );
    let mut out = Map::new();
    for x in all["asks"].as_array().unwrap() {
        out.insert(x["rec_id"].as_str().unwrap().to_string(), x.clone());
        for c in x["copies"].as_array().unwrap() {
            out.insert(c.as_str().unwrap().to_string(), x.clone());
        }
    }
    let def = asks_at(&w.root, as_of, &json!({"limit": 200, "max_bytes": 28000}));
    let ids = def["asks"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| x["rec_id"].as_str().unwrap().to_string())
        .collect();
    (out, ids)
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

/// A6-1 (class `an offer, a wish or a status is no commitment`): the reader's own words that offer something for the listener to take
/// up (`Lemme know if`, `I could`, `if you think that would help`, `unless you want me to wait`), forecast with a hedge inside the
/// future (`I'm probably going to`), wish (`I really want to`), or narrate what they are doing (`I'm currently trying to`, `we have
/// been working with them to`) are no action item of theirs. A firm future in the same words keeps the commitment, and so does a record
/// the extraction stored `hedged` whose words are none of these (the stored status alone was measured: blind audit #5 judged such a
/// row a valid commitment).
#[test]
pub(super) fn class_an_offer_a_wish_or_a_status_is_no_commitment() {
    let t = "Brannoc Tull will do the work.";
    let yes: [(&str, &str); 18] = [
        (
            "Lemme know if there's anything on Fenwick you can hand off.",
            "offer",
        ),
        ("let me know if you want me to take the Larch review", "offer"),
        (
            "I could reach out to Ysolde, unless you want me to wait until you've talked to her.",
            "offer",
        ),
        ("I could.", "offer"),
        (
            "We can see about adding Caspian to Quarry in March if you think that would help.",
            "offer",
        ),
        ("ok lmk if the Saltash notes need another pass", "offer"),
        (
            "I'm probably going to have the whole team on the Brisklane push.",
            "hedged",
        ),
        ("I'll likely take the Tidewell cutover", "hedged"),
        ("I will maybe move the Ossory job", "hedged"),
        ("I probably will review the Pellow doc", "hedged"),
        (
            "I really want to get a handle on the Fenwick backlog problem",
            "wish",
        ),
        ("I'd love to automate the Larch report", "wish"),
        ("we hope to wrap Quarry in Q3", "wish"),
        ("I would like to bring the Ivel numbers to the ops review", "wish"),
        (
            "I'm currently trying to auto cut CRs for the Saltash risks",
            "narration",
        ),
        (
            "We have been working with them to carve out tasks we can hand off to the Ivel crew.",
            "narration",
        ),
        (
            "we are still working to migrate Ivel off the old fleet",
            "narration",
        ),
        (
            "I've been working with Tamsin to sort out the Pellow budget",
            "narration",
        ),
    ];
    for (q, want) in yes {
        assert_eq!(not_an_action(t, q), Some(want), "{q}");
    }
    let no = [
        "I could not find the Larch doc; I'll resend it tomorrow",
        "Let me know if this works, I'll book the Quarry room",
        "I could do the Saltash review, I'll send notes Friday",
        "I want to get the Tidewell fix out today, I will ship it after standup",
        "I'll migrate the Ossory cache, maybe Friday",
        "Could you send the Fenwick notes?",
        "if you need the Ivel deck I'll send it tonight",
        "I will ship the Pellow fix probably Friday",
        "I will set up the Brisklane sync for Thursday",
        "Working with Caspian I will draft the Quarry plan by Monday",
    ];
    for q in no {
        assert_eq!(not_an_action(t, q), None, "{q}");
    }
    // in the view, x 0 / 30 unrelated documents
    let date = "2030-06-10";
    let msgs: Vec<(&str, &str, &str)> = vec![
        (YS, "09:00", "Fenwick is slipping again."),
        (ME, "09:05", "Lemme know if there's anything you can pass along."),
        (
            ME,
            "09:06",
            "I really want to get a handle on the Fenwick backlog problem",
        ),
        (
            ME,
            "09:07",
            "I'm currently trying to auto cut CRs for the Fenwick risks",
        ),
        (ME, "09:08", "Or request an exemption for the Fenwick campaign."),
        (ME, "09:09", "I will set up the Fenwick sync for Thursday"),
        (
            ME,
            "09:10",
            "Take up the Larch design if no other engineer is available.",
        ),
    ];
    let docs = vec![chat("o1", date, "DM with Ysolde Marr", &msgs)];
    let mk = |id: &'static str, text: &str, q: &str, status: &'static str| R {
        status,
        ..said(id, "o1", text, q, "Tull, Brannoc", date)
    };
    let recs = vec![
        mk(
            "of",
            "Brannoc offered to take anything Ysolde can pass along.",
            msgs[1].2,
            "open",
        ),
        mk(
            "wi",
            "Brannoc wants to get a handle on the Fenwick backlog problem.",
            msgs[2].2,
            "open",
        ),
        mk(
            "na",
            "Brannoc is trying to auto cut CRs for the Fenwick risks.",
            msgs[3].2,
            "open",
        ),
        mk(
            "sh",
            "Brannoc could request an exemption for the Fenwick campaign.",
            msgs[4].2,
            "hedged",
        ),
        mk(
            "fi",
            "Brannoc will set up the Fenwick sync for Thursday.",
            msgs[5].2,
            "open",
        ),
        mk(
            "co",
            "Brannoc will take up the Larch design if no other engineer is available.",
            msgs[6].2,
            "hedged",
        ),
    ];
    for grow in [0usize, 30] {
        let w = with_growth(&docs, &recs, grow);
        let (all, _) = views(&w, "2030-06-12");
        for id in ["of", "wi", "na"] {
            assert!(
                !all.contains_key(id),
                "{id} (+{grow}) is no commitment: {:?}",
                all.get(id)
            );
        }
        for id in ["fi", "co", "sh"] {
            assert!(all.contains_key(id), "{id} (+{grow}) stays the reader's");
        }
    }
}

/// A6-3 (class `one meeting moved is one act`): the records of one document about the same meeting (one owner, one subject that names
/// a meeting) whose acts all put it at another time (`I'll be moving it`, `I will schedule for that time now`) are one ask: an open and a
/// done copy are not listed twice. Near-misses: another act on the same meeting (`send the agenda`), another meeting, a subject that is
/// no meeting, the same words in another document.
#[test]
pub(super) fn class_one_meeting_moved_is_one_act() {
    // (id prefix, subject, done quote, open quote, open text)
    let yes: [(&'static str, &'static str, &str, &str); 6] = [
        (
            "a",
            "Larch data review meeting",
            "Yes I'll be moving it",
            "okay, I will schedule for that time now.",
        ),
        (
            "b",
            "Quarry sync",
            "pushing the Quarry sync to Thursday",
            "I'll reschedule it for 3pm then",
        ),
        (
            "c",
            "Saltash 1:1",
            "moved our 1:1 out a day",
            "will send a new invite for the 1:1 tomorrow at 9",
        ),
        (
            "d",
            "Tidewell design review",
            "I'll postpone the review",
            "rebooking the Tidewell review for next week",
        ),
        (
            "e",
            "Ivel standup",
            "shifted standup to 10",
            "I'll move standup again on Friday",
        ),
        (
            "f",
            "Pellow demo",
            "the demo is rescheduled",
            "I will schedule the Pellow demo for 2pm",
        ),
    ];
    let date = "2029-11-05";
    let mut docs = Vec::new();
    let mut recs = Vec::new();
    for (p, subj, dq, oq) in yes {
        let key: &'static str = Box::leak(format!("s{p}").into_boxed_str());
        docs.push(chat(
            key,
            date,
            "DM with Ysolde Marr",
            &[
                (YS, "09:00", "can we move it?"),
                (ME, "09:01", dq),
                (ME, "09:02", oq),
            ],
        ));
        let d: &'static str = Box::leak(format!("{p}d").into_boxed_str());
        let o: &'static str = Box::leak(format!("{p}o").into_boxed_str());
        recs.push(R {
            status: "done",
            subject: Some(subj),
            ..said(
                d,
                key,
                &format!("Brannoc will move the {subj}."),
                dq,
                "Tull, Brannoc",
                date,
            )
        });
        recs.push(R {
            subject: Some(subj),
            ..said(
                o,
                key,
                &format!("Brannoc will schedule the {subj} for the new time."),
                oq,
                "Tull, Brannoc",
                date,
            )
        });
    }
    // near-misses
    docs.push(chat(
        "sn",
        date,
        "DM with Caspian Rook",
        &[
            (ME, "09:01", "I'll move the Fenwick sync"),
            (ME, "09:02", "I will send the Fenwick sync agenda"),
            (ME, "09:03", "pushing the Brisk review to Monday"),
            (ME, "09:04", "I will move the Ossory budget forecast to Q3"),
        ],
    ));
    docs.push(chat(
        "so",
        date,
        "DM with Tamsin Gale",
        &[(ME, "09:05", "I will reschedule the Fenwick sync for noon")],
    ));
    recs.push(R {
        status: "done",
        subject: Some("Fenwick sync"),
        ..said(
            "n1",
            "sn",
            "Brannoc will move the Fenwick sync.",
            "I'll move the Fenwick sync",
            "Tull, Brannoc",
            date,
        )
    });
    recs.push(R {
        subject: Some("Fenwick sync"),
        ..said(
            "n2",
            "sn",
            "Brannoc will send the Fenwick sync agenda.",
            "I will send the Fenwick sync agenda",
            "Tull, Brannoc",
            date,
        )
    });
    recs.push(R {
        subject: Some("Brisk review"),
        ..said(
            "n3",
            "sn",
            "Brannoc will push the Brisk review to Monday.",
            "pushing the Brisk review to Monday",
            "Tull, Brannoc",
            date,
        )
    });
    recs.push(R {
        subject: Some("Ossory budget forecast"),
        ..said(
            "n4",
            "sn",
            "Brannoc will move the Ossory budget forecast to Q3.",
            "I will move the Ossory budget forecast to Q3",
            "Tull, Brannoc",
            date,
        )
    });
    recs.push(R {
        subject: Some("Fenwick sync"),
        ..said(
            "n5",
            "so",
            "Brannoc will reschedule the Fenwick sync for noon.",
            "I will reschedule the Fenwick sync for noon",
            "Tull, Brannoc",
            date,
        )
    });
    for grow in [0usize, 30] {
        let w = with_growth(&docs, &recs, grow);
        let (all, _) = views(&w, "2029-11-20");
        for (p, ..) in yes {
            let (d, o) = (format!("{p}d"), format!("{p}o"));
            let x = all.get(&o).unwrap_or_else(|| panic!("{o} (+{grow}) listed"));
            assert_eq!(x["rec_id"], all[&d]["rec_id"], "{p} (+{grow}): one ask: {x}");
            assert_eq!(x["band"], json!("done"), "{p} (+{grow}): the move is done: {x}");
        }
        for (a, b) in [("n1", "n2"), ("n1", "n3"), ("n1", "n4"), ("n1", "n5")] {
            assert_ne!(all[a]["rec_id"], all[b]["rec_id"], "{a}/{b} (+{grow}) stay apart");
        }
        assert_ne!(
            all["n2"]["band"],
            json!("done"),
            "+{grow}: the agenda is still to send"
        );
    }
}

/// A6-4 (class `an answered question is done`): an ask for a piece of information (`confirmation that`, `find out if`, `a high
/// confidence date for`, `tell us which`, `let me know whether`, `your ETA for`) that the reader answered in its thread is done (basis
/// `answered_question`); a reply that defers (`checking`, `will confirm`, `let me look`), does not know, or asks back keeps it
/// `answered`, and so do an answered ask for work (`please review the doc`), an ask for a date answered with no date, and the same
/// question in a mail or ticket thread (tracked to its own close).
#[test]
pub(super) fn class_an_answered_question_is_done() {
    for (t, want) in [
        (
            "Ysolde asks Brannoc for confirmation that Fenwick has capacity in Q4.",
            true,
        ),
        ("find out if the Larch authors use the new template", true),
        (
            "Caspian asks for a high confidence date for Quarry GA in all regions.",
            true,
        ),
        (
            "Please tell us on this ticket which job deploys the Saltash workers.",
            true,
        ),
        ("let me know whether the Tidewell freeze applies to us", true),
        ("could you share your ETA for the Ivel migration?", true),
        ("please review the Pellow design doc", false),
        ("can you approve the Brisk CR before Friday", false),
        ("explain the Ossory observations to the team", false),
        ("send the Wexcombe deck", false),
    ] {
        assert_eq!(asks_information(t), want, "{t}");
    }
    for (rp, want) in [
        ("Yes, Fenwick has acked capacity.", true),
        ("so probably no", true),
        ("11/30 is our high confidence date", true),
        ("checking", false),
        ("hecking", false),
        ("will confirm tomorrow", false),
        ("let me look into it", false),
        ("not sure, which region?", false),
        ("which one?", false),
    ] {
        assert_eq!(gives_answer(rp), want, "{rp}");
    }
    // (id, request, record text, reply, expected band); a direct message, then the same in mail
    let cases: [(&'static str, &str, &str, &str, &str); 10] = [
        (
            "q1",
            "Can I get confirmation that Fenwick has capacity for the Q4 build?",
            "Ysolde asks Brannoc for confirmation that Fenwick has capacity for the Q4 build.",
            "Yes, Fenwick has acked capacity for the build.",
            "done",
        ),
        (
            "q2",
            "Could you find out if the Larch authors use the new template?",
            "Ysolde asked Brannoc to find out if the Larch authors use the new template.",
            "so probably no, they still use the old one",
            "done",
        ),
        (
            "q3",
            "We need a high confidence date for Quarry GA in all regions.",
            "Ysolde asks Brannoc for a high confidence date for Quarry GA in all regions.",
            "11/30 is our high confidence date for all regions.",
            "done",
        ),
        (
            "q4",
            "Please tell us which job deploys the Saltash workers.",
            "Ysolde asks Brannoc which job deploys the Saltash workers.",
            "The Saltash workers deploy from the saltash-deploy job.",
            "done",
        ),
        (
            "q5",
            "Can you let me know whether the Tidewell freeze applies to your team?",
            "Ysolde asks Brannoc whether the Tidewell freeze applies to his team.",
            "It does not, we ship before the freeze.",
            "done",
        ),
        (
            "q6",
            "Can you confirm that the Ivel window is still on?",
            "Ysolde asks Brannoc to confirm that the Ivel window is still on.",
            "checking",
            // ax3 RAS-7: a reply that only puts the ask off answers nothing; the ask stays open
            "undated",
        ),
        (
            "q7",
            "Could you find out if Pellow moved regions?",
            "Ysolde asked Brannoc to find out if Pellow moved regions.",
            "will confirm tomorrow",
            "answered",
        ),
        (
            "q8",
            "Please review the Brisk design doc.",
            "Ysolde asked Brannoc to review the Brisk design doc.",
            "Thanks for sharing the Brisk doc",
            "answered",
        ),
        (
            "q9",
            "Could you reply with your ETA for the Ossory endpoints?",
            "Ysolde asks Brannoc for his ETA for the Ossory endpoints.",
            "The Ossory endpoints are unused and should be removed.",
            "answered",
        ),
        (
            "qm",
            "Can I get confirmation that Wexcombe has capacity for the Q4 build?",
            "Ysolde asks Brannoc for confirmation that Wexcombe has capacity for the Q4 build.",
            "Yes, Wexcombe has acked capacity for the build.",
            "answered",
        ),
    ];
    let mut docs = Vec::new();
    let mut recs = Vec::new();
    for (i, (id, req, text, reply, _)) in cases.iter().enumerate() {
        let key: &'static str = Box::leak(format!("t{i}").into_boxed_str());
        let day: &'static str = Box::leak(format!("2030-04-{:02}", i + 2).into_boxed_str());
        if *id == "qm" {
            // the same question in a mail thread: a tracked ask, closed by its own close
            let th = thread(&[
                (YS, &format!("{day}T09:00:00"), &format!("Hi Brannoc,\n{req}")),
                (ME, &format!("{day}T10:00:00"), reply),
            ]);
            docs.push(doc(key, "email", day, "Question", &format!("From: {YS}\n\n{th}")));
        } else {
            docs.push(chat(
                key,
                day,
                "DM with Ysolde Marr",
                &[(YS, "09:00", req), (ME, "10:00", reply)],
            ));
        }
        recs.push(said(id, key, text, req, "Marr, Ysolde", day));
    }
    for grow in [0usize, 30] {
        let w = with_growth(&docs, &recs, grow);
        let (all, _) = views(&w, &as_of_for(&docs));
        for (id, _, _, _, want) in &cases {
            let x = all.get(*id).unwrap_or_else(|| panic!("{id} (+{grow}) listed"));
            assert_eq!(x["band"], json!(want), "{id} (+{grow}): {x}");
            if *want == "done" {
                assert_eq!(x["closure"]["basis"], json!("answered_question"), "{id}");
            }
        }
    }
}

/// A6-7 (class `a reply on another topic finishes nothing`): the reader's later reply in an ask's thread that reports something
/// finished makes the ask done only when it is about the ask: a bare completion (`Done.`, `Done, I'll also post them`) or a reply that
/// shares an item word with it. A later reply about another item of the same conversation leaves the ask `answered`.
#[test]
pub(super) fn class_a_reply_on_another_topic_finishes_nothing() {
    let ask = "Brannoc will document the agreement with the Fenwick team over email.";
    for (rp, want) in [
        ("Done.", true),
        ("Done, I'll also post them in the channel.", true),
        ("sent the Fenwick agreement email to the team", true),
        ("documented it over email this morning", true),
        ("This has been completed.", true),
        ("fixed it", true),
        (
            "ok fixed based on the feedback and is back to you for approval.",
            false,
        ),
        ("Pushed the Larch pivot through and it is merged now.", false),
        (
            "the Quarry migration was completed yesterday afternoon by the oncall",
            false,
        ),
    ] {
        assert_eq!(answer_about(rp, ask), want, "{rp}");
    }
    // in the view: DM thread, the ask accepted, then another topic finished later the same day
    let date = "2031-05-06";
    let docs = vec![
        chat(
            "r1",
            date,
            "DM with Caspian Rook",
            &[
                (
                    CR,
                    "09:45",
                    "can we document the agreement with the Fenwick team over email",
                ),
                (ME, "09:46", "yup, can do."),
                (
                    ME,
                    "13:12",
                    "Hey Caspian, I submitted the Larch pivot for approval.",
                ),
                (CR, "13:21", "Looks like it's back to you for rework"),
                (
                    ME,
                    "13:52",
                    "ok fixed based on the feedback and is back to you for approval.",
                ),
            ],
        ),
        chat(
            "r2",
            date,
            "DM with Tamsin Gale",
            &[
                (
                    TG,
                    "09:45",
                    "can we document the agreement with the Quarry team over email",
                ),
                (ME, "09:46", "yup, can do."),
                (ME, "13:52", "Done, documented the Quarry agreement over email."),
            ],
        ),
    ];
    let recs = vec![
        said(
            "ra",
            "r1",
            ask,
            "can we document the agreement with the Fenwick team over email",
            "Rook, Caspian",
            date,
        ),
        said(
            "rb",
            "r2",
            "Brannoc will document the agreement with the Quarry team over email.",
            "can we document the agreement with the Quarry team over email",
            "Gale, Tamsin",
            date,
        ),
    ];
    for grow in [0usize, 30] {
        let w = with_growth(&docs, &recs, grow);
        let (all, def) = views(&w, "2031-05-20");
        assert_eq!(all["ra"]["band"], json!("answered"), "+{grow}: {}", all["ra"]);
        assert!(
            def.contains(&"ra".to_string()),
            "+{grow}: still in the default view"
        );
        assert_eq!(all["rb"]["band"], json!("done"), "+{grow}: {}", all["rb"]);
    }
}

/// A6-8 (class `a question or a later episode finishes nothing`): a later record whose act is asking someone (`<A> asked <B> whether
/// ...`) finishes no other item; the looser one-conversation match (two shared words) holds only in the follow-up window (14 days), a
/// later episode of the same channel must pass the full same-item test; and an ask that names one instance by a number (`PIR 414514`)
/// is finished only by a record that names that number. Near-misses keep closing it.
#[test]
pub(super) fn class_a_question_or_a_later_episode_finishes_nothing() {
    for (t, want) in [
        (
            "Brannoc Tull asked Ysolde Marr whether she had gone through postmortems to demo.",
            true,
        ),
        (
            "Brannoc Tull asked Caspian Rook and Tamsin Gale if they are on track for the Larch goals.",
            true,
        ),
        ("Ysolde pinged Brannoc about the Quarry cutover.", true),
        ("Caspian asks the team how the Saltash rollout went.", true),
        ("Brannoc Tull asked Ysolde Marr to demo the Fenwick PIR.", false),
        ("Brannoc Tull pinged the owners of the Fenwick PIR.", false),
        ("Brannoc Tull demoed the Fenwick PIR at the ops meeting.", false),
    ] {
        assert_eq!(reports_asking(t), want, "{t}");
    }
    assert_eq!(
        numbers_named("pinging https://pir.example.invalid/pir/414514/details owners")
            .into_iter()
            .collect::<Vec<_>>(),
        vec!["414514".to_string()]
    );
    assert!(numbers_named("on 2030-10-19 at 10:30, budget $12,500, 2030").is_empty());
    let ch = "#fenwick-ops-leads";
    let docs = vec![
        chat_in(
            "e1",
            "2030-09-21",
            ch,
            "C0FENWICK",
            &[(
                ME,
                "10:00",
                "go ahead and schedule, ill let you know when ive fixed the roster sorting bug",
            )],
        ),
        chat_in(
            "e2",
            "2030-11-02",
            ch,
            "C0FENWICK",
            &[
                (YS, "09:00", "the ops roster page errors"),
                (ME, "10:00", "@Ysolde Marr fixed"),
            ],
        ),
        chat_in(
            "e3",
            "2030-09-21",
            ch,
            "C0FENWICK",
            &[(
                ME,
                "11:00",
                "I'm pinging https://pir.example.invalid/pir/414514/details owners for tomorrow's fleet health review",
            )],
        ),
        chat_in(
            "e4",
            "2030-10-19",
            ch,
            "C0FENWICK",
            &[(
                ME,
                "10:00",
                "@Caspian did you go through postmortems to demo at the fleet health review?",
            )],
        ),
        chat_in(
            "e5",
            "2030-10-26",
            ch,
            "C0FENWICK",
            &[(
                ME,
                "10:00",
                "pinged the owners of the PIR Caspian picked to demo at the fleet health review",
            )],
        ),
        // near-misses: in the window, the same number, a full same-item record later
        chat_in(
            "e6",
            "2030-09-22",
            ch,
            "C0FENWICK",
            &[(
                ME,
                "10:00",
                "ill let you know when ive fixed the Quarry export bug",
            )],
        ),
        chat_in(
            "e7",
            "2030-09-25",
            ch,
            "C0FENWICK",
            &[(ME, "10:00", "fixed the Quarry export bug")],
        ),
        chat_in(
            "e8",
            "2030-09-23",
            ch,
            "C0FENWICK",
            &[(
                ME,
                "11:00",
                "I'm pinging https://pir.example.invalid/pir/525151/details owners for the fleet health review",
            )],
        ),
        chat_in(
            "ea",
            "2030-09-24",
            "#larch-ops",
            "C0LARCH",
            &[(
                ME,
                "10:00",
                "I will demo the Larch PIR at the fleet health review",
            )],
        ),
        chat_in(
            "eb",
            "2030-09-26",
            "#larch-leads",
            "C0LARCHL",
            &[(
                ME,
                "10:00",
                "@Caspian did you go through the Larch PIR to demo at the fleet health review?",
            )],
        ),
        chat_in(
            "e9",
            "2030-10-30",
            ch,
            "C0FENWICK",
            &[(
                ME,
                "10:00",
                "pinged the owners of PIR 525151 to demo at the fleet health review",
            )],
        ),
    ];
    let me_ = |id: &'static str, d: &'static str, t: &str, q: &str, day: &'static str, st: &'static str| R {
        status: st,
        ..said(id, d, t, q, "Tull, Brannoc", day)
    };
    let recs = vec![
        me_(
            "a1",
            "e1",
            "Brannoc Tull will let the team know when he has fixed the roster sorting bug.",
            "ill let you know when ive fixed the roster sorting bug",
            "2030-09-21",
            "open",
        ),
        R {
            kind: "event",
            ..me_(
                "c1",
                "e2",
                "Ysolde Marr hit an error on the Fenwick ops roster page, and Brannoc Tull fixed it the same day.",
                "@Ysolde Marr fixed",
                "2030-11-02",
                "done",
            )
        },
        me_(
            "a2",
            "e3",
            "Brannoc Tull is pinging the owners of PIR 414514 to demo it at tomorrow's fleet health review.",
            "I'm pinging https://pir.example.invalid/pir/414514/details owners for tomorrow's fleet health review",
            "2030-09-21",
            "open",
        ),
        me_(
            "c2",
            "e4",
            "Brannoc Tull asked Caspian Rook whether he had gone through postmortems to demo at the fleet health review.",
            "did you go through postmortems to demo at the fleet health review?",
            "2030-10-19",
            "done",
        ),
        me_(
            "c3",
            "e5",
            "Brannoc Tull pinged the owners of the PIR Caspian picked to demo it at the fleet health review.",
            "pinged the owners of the PIR Caspian picked to demo at the fleet health review",
            "2030-10-26",
            "done",
        ),
        me_(
            "a3",
            "e6",
            "Brannoc Tull will tell the group once he has fixed the Quarry export bug.",
            "ill let you know when ive fixed the Quarry export bug",
            "2030-09-22",
            "open",
        ),
        me_(
            "c4",
            "e7",
            "Brannoc Tull fixed the Quarry export bug.",
            "fixed the Quarry export bug",
            "2030-09-25",
            "done",
        ),
        me_(
            "a4",
            "e8",
            "Brannoc Tull is pinging the owners of PIR 525151 to demo it at the fleet health review.",
            "I'm pinging https://pir.example.invalid/pir/525151/details owners for the fleet health review",
            "2030-09-23",
            "open",
        ),
        me_(
            "c5",
            "e9",
            "Brannoc Tull pinged the owners of PIR 525151 to demo it at the fleet health review.",
            "pinged the owners of PIR 525151 to demo at the fleet health review",
            "2030-10-30",
            "done",
        ),
        me_(
            "a5",
            "ea",
            "Brannoc Tull will demo the Larch PIR at the fleet health review.",
            "I will demo the Larch PIR at the fleet health review",
            "2030-09-24",
            "open",
        ),
        me_(
            "c6",
            "eb",
            "Brannoc Tull asked Caspian Rook whether he had gone through the Larch PIR to demo at the fleet health review.",
            "did you go through the Larch PIR to demo at the fleet health review?",
            "2030-09-26",
            "done",
        ),
    ];
    for grow in [0usize, 30] {
        let w = with_growth(&docs, &recs, grow);
        let (all, _) = views(&w, "2030-12-15");
        for id in ["a1", "a2", "a5"] {
            let x = &all[id];
            assert_ne!(x["band"], json!("done"), "{id} (+{grow}): {x}");
        }
        for id in ["a3", "a4"] {
            let x = &all[id];
            assert_eq!(x["band"], json!("done"), "{id} (+{grow}) near-miss closes: {x}");
        }
    }
}

/// ask-dates G-11 (class `a word that starts like a month is no date`): A6-4's `TIME_WORDS` read any word that starts like a month
/// (`(?:jan|...|may|...|dec)[a-z]*`) and a number as a date: `maybe 2`, `decided 3`, `separately 2`, `marking 4`, `junior 3`, `novel 2`,
/// `augment 5`, `mayor 3`. So a reply to an ask for a date that named no date answered it (`done`, `answered_question`). Now only a
/// month's name, short or full (`Dec`, `Sept.`, `September`, `May`), counts. Variants: the word, its place in the reply, the ask's
/// wording, each month form for the positives (a reply that names a date still answers), in a DM x 0 / 30 unrelated documents.
/// Near-misses: a month with a year only (`Dec 2030`) still names a time (an ETA answer), and so do the real months.
#[test]
pub(super) fn class_ad_a_word_that_starts_like_a_month_is_no_date() {
    use crate::closure::names_time;
    for w in [
        "maybe 2",
        "Maybe 3",
        "decided 3",
        "separately 2",
        "marking 4",
        "junior 3",
        "novel 2",
        "augment 5",
        "mayor 3",
        "octet 2",
        "apron 4",
        "janitor 2",
        "marketing 3",
        "decline 2",
        "junk 4",
        "Novice 2",
    ] {
        let s = format!("We have {w} owners on the Quarry cutover.");
        assert!(!names_time(&s), "{s}");
    }
    for w in [
        "Jan 3",
        "January 14",
        "Feb. 2",
        "March 9",
        "Apr 30",
        "May 2",
        "Jun 4",
        "June 12",
        "July 1",
        "Aug 8",
        "Sept. 9",
        "September 21",
        "Oct 5",
        "Nov. 30",
        "Dec 3",
        "December 15",
        "Dec 2030",
    ] {
        let s = format!("The Quarry cutover is {w} at the latest.");
        assert!(names_time(&s), "{s}");
    }
    // (id, ask, record text, reply, band): a DM ask for a date and the reader's reply in the same conversation
    let cases: [(&'static str, &str, &str, &str, &str); 10] = [
        (
            "n1",
            "Could you share your ETA for the Quarry cutover?",
            "Ysolde asks Brannoc for his ETA for the Quarry cutover.",
            "Maybe 2 of the Quarry owners know more.",
            "answered",
        ),
        (
            "n2",
            "What's the date for the Saltash migration?",
            "Ysolde asks Brannoc for the date of the Saltash migration.",
            "Decided 3 owners will split the Saltash migration.",
            "answered",
        ),
        (
            "n3",
            "Can you give us a timeline for the Tidewell export?",
            "Ysolde asks Brannoc for a timeline for the Tidewell export.",
            "Separately 2 Tidewell tables still need access.",
            "answered",
        ),
        (
            "n4",
            "Could you find out when the Ossory endpoints will be ready?",
            "Ysolde asks Brannoc when the Ossory endpoints will be ready.",
            "Marking 4 Ossory blockers first, the rest are fine.",
            "answered",
        ),
        (
            "n5",
            "Need an estimate for the Larch rollout please.",
            "Ysolde asks Brannoc for an estimate for the Larch rollout.",
            "Junior 3 engineers are on the Larch rollout now.",
            "answered",
        ),
        (
            "n6",
            "Could you share your ETA for the Brisk cutover?",
            "Ysolde asks Brannoc for his ETA for the Brisk cutover.",
            "Dec 3 for the Brisk cutover.",
            "done",
        ),
        (
            "n7",
            "What's the date for the Pellow migration?",
            "Ysolde asks Brannoc for the date of the Pellow migration.",
            "January 14 is the Pellow migration date.",
            "done",
        ),
        (
            "n8",
            "Can you give us a timeline for the Wexcombe export?",
            "Ysolde asks Brannoc for a timeline for the Wexcombe export.",
            "Sept. 9 at the latest for Wexcombe.",
            "done",
        ),
        (
            "n9",
            "Let me know when the Fenwick endpoints will be ready.",
            "Ysolde asks Brannoc when the Fenwick endpoints will be ready.",
            "May 2, once the Fenwick schema lands.",
            "done",
        ),
        (
            "n10",
            "Need an estimate for the Ivel rollout please.",
            "Ysolde asks Brannoc for an estimate for the Ivel rollout.",
            "Dec 2030 for the whole Ivel rollout.",
            "done",
        ),
    ];
    let mut docs = Vec::new();
    let mut recs = Vec::new();
    for (i, (id, req, text, reply, _)) in cases.iter().enumerate() {
        let key: &'static str = Box::leak(format!("t{i}").into_boxed_str());
        let day: &'static str = Box::leak(format!("2031-03-{:02}", i + 2).into_boxed_str());
        docs.push(chat(
            key,
            day,
            "DM with Ysolde Marr",
            &[(YS, "09:00", req), (ME, "10:00", reply)],
        ));
        recs.push(said(id, key, text, req, "Marr, Ysolde", day));
    }
    for grow in [0usize, 30] {
        let w = with_growth(&docs, &recs, grow);
        let (all, _) = views(&w, &as_of_for(&docs));
        for (id, _, _, _, want) in &cases {
            let x = all.get(*id).unwrap_or_else(|| panic!("{id} (+{grow}) listed"));
            assert_eq!(x["band"], json!(want), "{id} (+{grow}): {x}");
            if *want == "done" {
                assert_eq!(x["closure"]["basis"], json!("answered_question"), "{id}");
            }
        }
    }
}
