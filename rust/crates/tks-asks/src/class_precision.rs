//! Class tests of the `my_asks` precision pass (DECISIONS AP-1..AP-4; blind audit #4 backlog items 2, 3 and 7). Each test builds small
//! synthetic workspaces (invented people and products, years 2029-2031) and reads `commitments.asks` as the product does:
//! `class_steps_of_one_assignment_are_one_ask` and `class_meeting_narrative_restates_its_action_list` (AP-1),
//! `class_not_an_ask_grammar` and `class_reported_future_is_not_an_ask` (AP-2), `class_later_words_close_an_ask` (AP-3),
//! `class_routed_for_approval_is_an_ask_of_the_reader` (AP-4). Near-misses that must not trigger each rule, and a corpus-growth variant.

use serde_json::{Map, Value, json};

use super::{D, R, World, as_of_for, asks_at, growth, r, world};

const ME: &str = "Tull, Brannoc <btull@example.com>";
const YS: &str = "Marr, Ysolde <ymarr@example.com>";
const CR: &str = "Rook, Caspian <crook@example.com>";
const OV: &str = "Vance, Oriel <ovance@example.com>";

fn note(key: &'static str, source: &str, date: &'static str, title: &str, body: &str) -> D {
    D {
        key,
        date,
        body: format!("Source: {source}\nSubject: {title}\nDate: {date}\n\n{body}\n"),
    }
}

/// A chat document of one channel and day: its messages in order (`(author, HH:MM, text)`).
fn chat(key: &'static str, date: &'static str, chan: &str, msgs: &[(&str, &str, &str)]) -> D {
    let body: Vec<String> = msgs
        .iter()
        .map(|(a, t, x)| format!("--- {a} @ {date}T{t}:00Z\n{x}\n"))
        .collect();
    D {
        key,
        date,
        body: format!(
            "Source: slack\nSubject: {chan}\nDate: {date}\nChannel: {chan}\n\n{}\n",
            body.join("\n")
        ),
    }
}

/// A mail or ticket of messages (`(author, ISO time, text)`) after a description.
fn threaded(
    key: &'static str,
    source: &str,
    date: &'static str,
    title: &str,
    head: &str,
    msgs: &[(&str, &str, &str)],
) -> D {
    let body: Vec<String> = msgs
        .iter()
        .map(|(a, t, x)| format!("--- {a} @ {t}\n{x}\n"))
        .collect();
    D {
        key,
        date,
        body: format!(
            "Source: {source}\nSubject: {title}\nDate: {date}\n\n{head}\n\n{}\n",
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

/// Every ask with every band listed, by rec id.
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
    }
    out
}

/// The default view's rec ids (each ask with its copies).
fn default_ids(w: &World, as_of: &str) -> Vec<Vec<String>> {
    let v = asks_at(&w.root, as_of, &json!({"limit": 200, "max_bytes": 28000}));
    v["asks"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| {
            let mut ids = vec![x["rec_id"].as_str().unwrap().to_string()];
            ids.extend(
                x["copies"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|c| c.as_str().unwrap().to_string()),
            );
            ids
        })
        .collect()
}

/// The ask (head or copy) that holds a record, and its band.
fn holder(all: &Map<String, Value>, id: &str) -> Option<(String, String)> {
    all.values().find_map(|x| {
        let head = x["rec_id"].as_str().unwrap();
        let copy = x["copies"].as_array().unwrap().iter().any(|c| c == id);
        (head == id || copy).then(|| (head.to_string(), x["band"].as_str().unwrap().to_string()))
    })
}

fn step(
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

/// AP-1 (class `steps of one assignment are one ask`): the items of one list inside one message are ONE ask when the message gives
/// the list a single `Owner:` line (the steps of one assignment) or every item opens with a condition (the branches of one either/or
/// request). The first step heads the ask; a step shown done finishes the ask only when every other step is a branch on its outcome
/// (`If it fails again, ...`), otherwise the first step still to do heads it. Near-misses stay separate asks: two owner lines in
/// the message, a next-steps list without an owner line, the same list text in two messages, a list where only one item is a branch.
#[test]
pub(super) fn class_steps_of_one_assignment_are_one_ask() {
    // (variant, documents, records, the records expected as one ask (empty: each its own), expected band of the joined ask)
    type Case = (&'static str, Vec<D>, Vec<R>, Vec<&'static str>, &'static str);
    let mut cases: Vec<Case> = Vec::new();
    cases.push((
        "chat triage, numbered, owner line after",
        vec![chat(
            "c1",
            "2030-04-02",
            "#kestrel-ops",
            &[(
                CR,
                "10:00",
                "*Failure:* the Kestrel canary failed in two regions.\n*Action:* human action required:\n1. Retry the Kestrel canary approval once.\n2. If it fails again, read the Kestrel canary log for the exception class.\n3. Check the Kestrel endpoint health after the 09:30Z redeploy.\n*Owner:* @Brannoc Tull\n",
            )],
        )],
        vec![
            step("s1", "c1", "Retry the Kestrel canary approval once.", "1. Retry the Kestrel canary approval once.", "Rook, Caspian", "2030-04-02"),
            step("s2", "c1", "If it fails again, read the Kestrel canary log for the exception class.", "2. If it fails again, read the Kestrel canary log for the exception class.", "Rook, Caspian", "2030-04-02"),
            step("s3", "c1", "Check the Kestrel endpoint health after the 09:30Z redeploy.", "3. Check the Kestrel endpoint health after the 09:30Z redeploy.", "Rook, Caspian", "2030-04-02"),
        ],
        vec!["s1", "s2", "s3"],
        "undated",
    ));
    cases.push((
        "mail, dash bullets, owner line before",
        vec![threaded(
            "m2",
            "email",
            "2031-02-10",
            "Larch quota",
            "From: Marr, Ysolde <ymarr@example.com>",
            &[(
                YS,
                "2031-02-10T16:00:00Z",
                "Hi Brannoc,\nOwner: Brannoc\n- Raise the Larch storage quota to 40 TB in the console.\n- Confirm the Larch backup job picks up the new quota.\nThanks",
            )],
        )],
        vec![
            step("t1", "m2", "Brannoc to raise the Larch storage quota to 40 TB.", "Raise the Larch storage quota to 40 TB in the console.", "Marr, Ysolde", "2031-02-10"),
            step("t2", "m2", "Brannoc to confirm the Larch backup job picks up the new quota.", "Confirm the Larch backup job picks up the new quota.", "Marr, Ysolde", "2031-02-10"),
        ],
        vec!["t1", "t2"],
        "undated",
    ));
    cases.push((
        "ticket comment, `1)` markers",
        vec![threaded(
            "k3",
            "ticket",
            "2029-09-15",
            "Ossory restore drill",
            "Assignee: btull",
            &[(
                CR,
                "2029-09-15T08:00:00Z",
                "Owner: btull\n1) Run the Ossory restore drill on the staging copy.\n2) Record the Ossory restore duration in the runbook.",
            )],
        )],
        vec![
            step("k1", "k3", "btull runs the Ossory restore drill on the staging copy.", "1) Run the Ossory restore drill on the staging copy.", "Rook, Caspian", "2029-09-15"),
            step("k2", "k3", "btull records the Ossory restore duration in the runbook.", "2) Record the Ossory restore duration in the runbook.", "Rook, Caspian", "2029-09-15"),
        ],
        vec!["k1", "k2"],
        "undated",
    ));
    cases.push((
        "mail, either/or branches",
        vec![threaded(
            "m4",
            "email",
            "2030-11-03",
            "Vendor invoice",
            "From: Marr, Ysolde <ymarr@example.com>",
            &[(
                YS,
                "2030-11-03T12:00:00Z",
                "Hi Brannoc,\nPlease take the action below:\n1. If the Tidewell vendor delivered in October: submit the Tidewell invoice approval form.\n2. If the Tidewell vendor did not deliver: ask them to resend the Tidewell quote.\nThanks",
            )],
        )],
        vec![
            step("b1", "m4", "If the Tidewell vendor delivered, Brannoc must submit the Tidewell invoice approval form.", "If the Tidewell vendor delivered in October: submit the Tidewell invoice approval form.", "Marr, Ysolde", "2030-11-03"),
            step("b2", "m4", "If the Tidewell vendor did not deliver, Brannoc should ask them to resend the Tidewell quote.", "If the Tidewell vendor did not deliver: ask them to resend the Tidewell quote.", "Marr, Ysolde", "2030-11-03"),
        ],
        vec!["b1", "b2"],
        "undated",
    ));
    cases.push((
        "chat, bullet branches `When`",
        vec![chat(
            "c5",
            "2030-06-21",
            "DM with Caspian Rook",
            &[(
                CR,
                "11:00",
                "Brannoc, for the Pennant migration:\n\u{2022} When the dry run passes: approve the Pennant migration ticket.\n\u{2022} When the dry run fails: roll the Pennant schema back.",
            )],
        )],
        vec![
            step("w1", "c5", "When the dry run passes, Brannoc approves the Pennant migration ticket.", "When the dry run passes: approve the Pennant migration ticket.", "Rook, Caspian", "2030-06-21"),
            step("w2", "c5", "When the dry run fails, Brannoc rolls the Pennant schema back.", "When the dry run fails: roll the Pennant schema back.", "Rook, Caspian", "2030-06-21"),
        ],
        vec!["w1", "w2"],
        "undated",
    ));
    cases.push((
        "first step done closes the assignment",
        vec![chat(
            "c6",
            "2029-12-01",
            "#brisk-ops",
            &[(
                YS,
                "09:00",
                "*Action:*\n1. Retry the Brisklane capacity check once.\n2. If it fails again, page the Brisklane storage team.\n*Owner:* @Brannoc Tull",
            )],
        )],
        vec![
            R {
                status: "done",
                ..step("f1", "c6", "Retry the Brisklane capacity check once.", "1. Retry the Brisklane capacity check once.", "Marr, Ysolde", "2029-12-01")
            },
            step("f2", "c6", "If it fails again, page the Brisklane storage team.", "2. If it fails again, page the Brisklane storage team.", "Marr, Ysolde", "2029-12-01"),
        ],
        vec!["f1", "f2"],
        "done",
    ));
    cases.push((
        "first step done, a later step still to do: open",
        vec![chat(
            "c7",
            "2030-01-15",
            "#marrow-ops",
            &[(
                YS,
                "09:00",
                "*Action:*\n1. Run a dry-run merge of the Marrowgate release train.\n2. Resolve the Marrowgate conflict and merge manually.\n3. If the Ossory package is the conflict, decide whether to keep building it.\n*Owner:* @Brannoc Tull",
            )],
        )],
        vec![
            R {
                status: "done",
                ..step("g1", "c7", "Run a dry-run merge of the Marrowgate release train.", "1. Run a dry-run merge of the Marrowgate release train.", "Marr, Ysolde", "2030-01-15")
            },
            step("g2", "c7", "Resolve the Marrowgate conflict and merge manually.", "2. Resolve the Marrowgate conflict and merge manually.", "Marr, Ysolde", "2030-01-15"),
            step("g3", "c7", "If the Ossory package is the conflict, decide whether to keep building it.", "3. If the Ossory package is the conflict, decide whether to keep building it.", "Marr, Ysolde", "2030-01-15"),
        ],
        vec!["g2", "g1", "g3"],
        "undated",
    ));
    // near-misses
    cases.push((
        "near: two owner lines (two findings)",
        vec![chat(
            "n1",
            "2030-04-08",
            "#quarry-ops",
            &[(
                CR,
                "10:00",
                "*Action:*\n1. Rotate the Quarry signing key.\n2. Update the Quarry key reference in the config.\n*Owner:* @Brannoc Tull\n*Second:* the Quarry dashboard is stale.\n*Owner:* @Ysolde Marr",
            )],
        )],
        vec![
            step("x1", "n1", "Rotate the Quarry signing key.", "1. Rotate the Quarry signing key.", "Rook, Caspian", "2030-04-08"),
            step("x2", "n1", "Update the Quarry key reference in the config.", "2. Update the Quarry key reference in the config.", "Rook, Caspian", "2030-04-08"),
        ],
        vec![],
        "",
    ));
    cases.push((
        "near: next-steps list without an owner line",
        vec![note(
            "n2",
            "meeting-summary",
            "2031-03-02",
            "Saltreed sync",
            "Brannoc Tull joined.\nNext steps\n- Send the Saltreed onboarding checklist to the new hires.\n- Book the Saltreed training room for April.\n",
        )],
        vec![
            r("y1", "n2", "Brannoc will send the Saltreed onboarding checklist to the new hires.", "Send the Saltreed onboarding checklist to the new hires."),
            r("y2", "n2", "Brannoc will book the Saltreed training room for April.", "Book the Saltreed training room for April."),
        ],
        vec![],
        "",
    ));
    cases.push((
        "near: the same steps in two messages",
        vec![chat(
            "n3",
            "2030-09-09",
            "#wren-ops",
            &[
                (
                    CR,
                    "10:00",
                    "1. Revoke the Wrenfield audit token.\n*Owner:* @Brannoc Tull",
                ),
                (
                    CR,
                    "11:00",
                    "1. Export the Wrenfield audit report.\n*Owner:* @Brannoc Tull",
                ),
            ],
        )],
        vec![
            step(
                "z1",
                "n3",
                "Revoke the Wrenfield audit token.",
                "1. Revoke the Wrenfield audit token.",
                "Rook, Caspian",
                "2030-09-09",
            ),
            step(
                "z2",
                "n3",
                "Export the Wrenfield audit report.",
                "1. Export the Wrenfield audit report.",
                "Rook, Caspian",
                "2030-09-09",
            ),
        ],
        vec![],
        "",
    ));
    cases.push((
        "near: only one item is a branch",
        vec![threaded(
            "n4",
            "email",
            "2030-10-10",
            "Marrowgate export",
            "From: Marr, Ysolde <ymarr@example.com>",
            &[(
                YS,
                "2030-10-10T10:00:00Z",
                "Hi Brannoc,\n1. Approve the Marrowgate export schedule.\n2. If finance objects, move the Marrowgate export to Monday.\n",
            )],
        )],
        vec![
            step("v1", "n4", "Brannoc must approve the Marrowgate export schedule.", "Approve the Marrowgate export schedule.", "Marr, Ysolde", "2030-10-10"),
            step("v2", "n4", "If finance objects, Brannoc moves the Marrowgate export to Monday.", "If finance objects, move the Marrowgate export to Monday.", "Marr, Ysolde", "2030-10-10"),
        ],
        vec![],
        "",
    ));
    for (name, docs, recs, joined, want) in &cases {
        for grow in [0, 30] {
            let w = with_growth(docs, recs, grow);
            let all = every(&w, &as_of_for(docs));
            let ids: Vec<&str> = recs.iter().map(|x| x.id).collect();
            let heads: Vec<(String, String)> = ids
                .iter()
                .map(|i| holder(&all, i).unwrap_or_else(|| panic!("{name}: {i} missing")))
                .collect();
            if joined.is_empty() {
                let distinct: std::collections::BTreeSet<&String> = heads.iter().map(|h| &h.0).collect();
                assert_eq!(distinct.len(), ids.len(), "{name} (+{grow}): {heads:?}");
            } else {
                assert!(
                    heads.iter().all(|h| h == &heads[0]),
                    "{name} (+{grow}): {heads:?}"
                );
                assert_eq!(
                    heads[0].0, joined[0],
                    "{name} (+{grow}): the first step still to do heads it"
                );
                assert_eq!(heads[0].1, *want, "{name} (+{grow})");
            }
        }
    }
}

/// A meeting summary with an `Action Items` section in the owner-line layout and a narrative paragraph.
fn meeting(key: &'static str, date: &'static str, head: &str, actions: &str, narrative: &str) -> D {
    note(
        key,
        "meeting-summary",
        date,
        "Meeting summary: 1:1",
        &format!(
            "Meeting summary\n\nBrannoc Tull met with Ysolde Marr.\n{head}\n\n{actions}\nDecisions\n\nNone recorded.\n\n{narrative}\n"
        ),
    )
}

/// AP-1 (class `a meeting narrative restates its action list`): in a meeting summary that lists its action items, a row of the
/// reader's own in the narrative that is the same item as a listed row (AC-1b's item test) is one ask with it, and the list line heads
/// the ask. Near-misses stay their own asks: a narrative commitment the list does not hold (a real commitment only the narrative
/// records), a related narrative row that shares a few words, an ask of the reader in the narrative, a meeting without an action
/// section, a mail with an `Action items` heading.
#[test]
pub(super) fn class_meeting_narrative_restates_its_action_list() {
    // (variant, documents, records, record, expected band, expected head)
    type Case = (
        &'static str,
        Vec<D>,
        Vec<R>,
        &'static str,
        &'static str,
        &'static str,
    );
    let list = "Brannoc\nSend the Kestrel latency report to the platform leads\nYsolde\nBook the Kestrel review room";
    let mut cases: Vec<Case> = Vec::new();
    cases.push((
        "narrative restating a listed item",
        vec![meeting("a2", "2031-01-20", "Action Items", list, "Brannoc said he would send the Kestrel latency report with the p99 figures to the platform leads.")],
        vec![
            r("l2", "a2", "Brannoc will send the Kestrel latency report to the platform leads.", "Send the Kestrel latency report to the platform leads"),
            r("n2", "a2", "Brannoc sends the Kestrel latency report with p99 figures to the platform leads.", "Brannoc said he would send the Kestrel latency report with the p99 figures to the platform leads."),
        ],
        "n2",
        "undated",
        "l2",
    ));
    cases.push((
        "`Next steps` heading, dash bullets, other words",
        vec![meeting(
            "a3",
            "2029-10-02",
            "Next steps",
            "- Brannoc: draft the Pennant cutover plan\n- Ysolde: confirm the Pennant freeze window",
            "Brannoc will write the first draft of the Pennant cutover plan, covering the freeze window.",
        )],
        vec![
            r(
                "l3",
                "a3",
                "Brannoc will draft the Pennant cutover plan.",
                "Brannoc: draft the Pennant cutover plan",
            ),
            r(
                "n3",
                "a3",
                "Brannoc will write the first draft of the Pennant cutover plan.",
                "Brannoc will write the first draft of the Pennant cutover plan, covering the freeze window.",
            ),
        ],
        "n3",
        "undated",
        "l3",
    ));
    cases.push((
        "`Follow-ups:` heading, dated listed row heads",
        vec![meeting(
            "a4",
            "2030-07-07",
            "Follow-ups:",
            "Brannoc | Friday\nShare the Ossory restore numbers with the storage team",
            "Brannoc will share the Ossory restore numbers with the storage team once they are final.",
        )],
        vec![
            R {
                due: Some("2030-07-12"),
                ..r(
                    "l4",
                    "a4",
                    "Brannoc will share the Ossory restore numbers with the storage team (Friday).",
                    "Share the Ossory restore numbers with the storage team",
                )
            },
            r(
                "n4",
                "a4",
                "Brannoc will share the final Ossory restore numbers with the storage team.",
                "Brannoc will share the Ossory restore numbers with the storage team once they are final.",
            ),
        ],
        "n4",
        "overdue",
        "l4",
    ));
    cases.push((
        "the list's own row stays listed",
        vec![meeting(
            "a5",
            "2030-05-05",
            "Action Items",
            list,
            "General discussion of the Kestrel roadmap.",
        )],
        vec![r(
            "l5",
            "a5",
            "Brannoc will send the Kestrel latency report to the platform leads.",
            "Send the Kestrel latency report to the platform leads",
        )],
        "l5",
        "undated",
        "l5",
    ));
    cases.push((
        "two narrative restatements of one item",
        vec![meeting("a6", "2031-04-14", "Action Items", list, "Brannoc will send the Kestrel latency report to the platform leads after the review. He will send the Kestrel report latency numbers to the platform leads too.")],
        vec![
            r("l6", "a6", "Brannoc will send the Kestrel latency report to the platform leads.", "Send the Kestrel latency report to the platform leads"),
            r("n6", "a6", "Brannoc will send the Kestrel latency report to the platform leads after the review.", "Brannoc will send the Kestrel latency report to the platform leads after the review."),
            r("m6", "a6", "Brannoc will send the Kestrel report latency numbers to the platform leads.", "He will send the Kestrel report latency numbers to the platform leads too."),
        ],
        "m6",
        "undated",
        "l6",
    ));
    cases.push((
        "near: a narrative commitment the list does not hold",
        vec![meeting(
            "a1",
            "2030-03-04",
            "Action Items",
            list,
            "Brannoc offered to help facilitate a conversation between the Ferro and Quarry teams.",
        )],
        vec![
            r(
                "l1",
                "a1",
                "Brannoc will send the Kestrel latency report to the platform leads.",
                "Send the Kestrel latency report to the platform leads",
            ),
            r(
                "n1",
                "a1",
                "Brannoc offered to facilitate a conversation between the Ferro and Quarry teams.",
                "Brannoc offered to help facilitate a conversation between the Ferro and Quarry teams.",
            ),
        ],
        "n1",
        "undated",
        "n1",
    ));
    cases.push((
        "near: a related narrative row",
        vec![meeting(
            "a7",
            "2030-11-11",
            "Action Items",
            list,
            "Brannoc will ask the platform leads about the Kestrel latency budget for next year.",
        )],
        vec![
            r(
                "l7",
                "a7",
                "Brannoc will send the Kestrel latency report to the platform leads.",
                "Send the Kestrel latency report to the platform leads",
            ),
            r(
                "n7",
                "a7",
                "Brannoc will ask the platform leads about the Kestrel latency budget for next year.",
                "Brannoc will ask the platform leads about the Kestrel latency budget for next year.",
            ),
        ],
        "n7",
        "undated",
        "n7",
    ));
    // near-misses
    cases.push((
        "near: a meeting without an action section",
        vec![note(
            "b1",
            "meeting-summary",
            "2030-03-11",
            "Ferro sync",
            "Brannoc Tull met Ysolde.\nBrannoc will look into the Ferro alerting gaps over the quarter.",
        )],
        vec![r(
            "o1",
            "b1",
            "Brannoc will look into the Ferro alerting gaps over the quarter.",
            "Brannoc will look into the Ferro alerting gaps over the quarter.",
        )],
        "o1",
        "undated",
        "o1",
    ));
    cases.push((
        "near: the action list assigns the reader nothing",
        vec![meeting(
            "b4",
            "2030-10-15",
            "Action Items",
            "Ysolde\nBook the Kestrel review room\nCaspian | Today\nPublish the Kestrel fix",
            "Brannoc mentioned he would also check on the last few stuck Kestrel builds.",
        )],
        vec![r(
            "o4",
            "b4",
            "Brannoc will check on the last few stuck Kestrel builds.",
            "Brannoc mentioned he would also check on the last few stuck Kestrel builds.",
        )],
        "o4",
        "undated",
        "o4",
    ));
    cases.push((
        "near: an ask of the reader in the narrative",
        vec![meeting(
            "b2",
            "2030-08-18",
            "Action Items",
            list,
            "Ysolde asked Brannoc to send the Tidewell vendor list before the review.",
        )],
        vec![
            r(
                "l7",
                "b2",
                "Brannoc will send the Kestrel latency report to the platform leads.",
                "Send the Kestrel latency report to the platform leads",
            ),
            r(
                "o2",
                "b2",
                "Ysolde asked Brannoc to send the Tidewell vendor list before the review.",
                "Ysolde asked Brannoc to send the Tidewell vendor list before the review.",
            ),
        ],
        "o2",
        "undated",
        "o2",
    ));
    cases.push((
        "near: a mail with an action-items heading",
        vec![note("b3", "email", "2031-05-05", "Notes", "From: Marr, Ysolde <ymarr@example.com>\n\nAction items\nBrannoc\nSend the Kestrel latency report\n\nBrannoc will also look into the Ferro alerting gaps.")],
        vec![r("o3", "b3", "Brannoc will look into the Ferro alerting gaps.", "Brannoc will also look into the Ferro alerting gaps.")],
        "o3",
        "undated",
        "o3",
    ));
    for (name, docs, recs, id, want, head) in &cases {
        for grow in [0, 30] {
            let w = with_growth(docs, recs, grow);
            let all = every(&w, &as_of_for(docs));
            let (h, b) = holder(&all, id).unwrap_or_else(|| panic!("{name}: {id} missing"));
            assert_eq!((h.as_str(), b.as_str()), (*head, *want), "{name} (+{grow})");
        }
    }
}

/// AP-2 (class `not an ask`, the grammar): a contingency (`may ... if`), a description of how someone works (`'s approach is to`),
/// an opinion (`worth discussing`), the reader asking someone else (`asked <Name> to`), an acknowledgement whose object is only a
/// pronoun (`OK will look at it later`), and another person's report of what the reader will do. Near-misses: a firm future, an
/// obligation, a plan, a resolved object, a question, a directive.
#[test]
pub(super) fn class_not_an_ask_grammar() {
    use crate::precision::{not_an_ask, reports_reader};
    for p in crate::precision::constants() {
        p.check().unwrap();
    }
    // (text, quote, expected class)
    let cases: Vec<(&str, &str, Option<&str>)> = vec![
        (
            "Brannoc may present the Kestrel roadmap if Ysolde is out.",
            "Brannoc may present the Kestrel roadmap if Ysolde is out",
            Some("contingent"),
        ),
        (
            "Brannoc might cover the Ferro review in case Caspian is delayed.",
            "I might cover the Ferro review in case Caspian is delayed",
            Some("contingent"),
        ),
        (
            "Brannoc may represent the team at the Larch review unless Tamsin returns.",
            "Brannoc may represent the team at the Larch review unless Tamsin returns",
            Some("contingent"),
        ),
        (
            "Brannoc meets each lead before a group session.",
            "Brannoc's approach is to meet each lead before a group session.",
            Some("description"),
        ),
        (
            "Tamsin batches reviews on Fridays.",
            "Tamsin’s preference is to batch reviews on Fridays.",
            Some("description"),
        ),
        (
            "Brannoc thinks the Quarry migration is worth discussing further.",
            "Brannoc indicated this is a topic worth discussing further",
            Some("opinion"),
        ),
        (
            "Brannoc said the Saltreed idea is worth revisiting.",
            "the Saltreed idea is worth revisiting next quarter",
            Some("opinion"),
        ),
        (
            "Brannoc drafted the Ossory escalation and asked Caspian to review the wording.",
            "Any concerns with the above wording?",
            Some("asked_other"),
        ),
        (
            "Brannoc asked the team for volunteers to cover the Pennant on-call.",
            "can someone cover on-call this week?",
            Some("asked_other"),
        ),
        (
            "Brannoc will look at it later.",
            "OK will look at it later.",
            Some("anaphoric"),
        ),
        (
            "Brannoc will check it tomorrow.",
            "sure, I'll check it tomorrow",
            Some("anaphoric"),
        ),
        // near-misses
        (
            "Brannoc will present the Kestrel roadmap if Ysolde is out.",
            "Brannoc will present the Kestrel roadmap if Ysolde is out",
            None,
        ),
        (
            "Brannoc may need to approve the Larch budget if it exceeds the cap.",
            "Brannoc may need to approve the Larch budget if it exceeds the cap",
            None,
        ),
        (
            "Brannoc plans to send the Ferro draft on Friday.",
            "Brannoc's plan is to send the Ferro draft on Friday.",
            None,
        ),
        (
            "Brannoc will set up a Quarry discussion.",
            "Brannoc will set up a discussion since it is worth doing",
            None,
        ),
        (
            "Brannoc will ask Caspian to review the Ossory wording.",
            "I'll ask Caspian to review the wording",
            None,
        ),
        (
            "Brannoc asked Caspian for the numbers and will send the Ossory summary.",
            "I'll send the summary once Caspian replies",
            None,
        ),
        (
            "Brannoc will look at the Kestrel alarm later.",
            "OK will look at the Kestrel alarm later.",
            None,
        ),
        (
            "Brannoc will look at the Quarry invoice later.",
            "will look at it later",
            None,
        ),
        (
            "Caspian Rook asks Brannoc Tull whether he is blocked on the Kestrel build.",
            "Are you blocked on anything?",
            None,
        ),
        (
            "Ysolde asked Brannoc to review the Ferro plan.",
            "can you review the Ferro plan?",
            None,
        ),
    ];
    let me = |s: &str| s.contains("Brannoc");
    for (t, q, want) in &cases {
        assert_eq!(not_an_ask(t, q, &me), *want, "{t} / {q}");
    }
    let reports: Vec<(&str, bool)> = vec![
        (
            "@Brannoc Tull is going to help finish the last edits so it should land soon",
            true,
        ),
        ("Sorry for the delay. Brannoc will take the Friday shift.", true),
        ("Brannoc Tull's gonna sort out the Ferro access tomorrow", false),
        ("@Brannoc Tull is gonna pair with Elowen on the cutover", true),
        // near-misses
        ("@Brannoc Tull will you take this?", false),
        ("Brannoc, can you review the Kestrel draft?", false),
        ("Caspian is going to help finish the last edits", false),
        ("Brannoc will need to sign, please confirm", false),
        ("Brannoc to review the Kestrel draft by Friday", false),
    ];
    for (q, want) in &reports {
        assert_eq!(reports_reader(q, &me), *want, "{q}");
    }
}

/// AP-2 through the store: rows of the classes above leave the default view (a reader's own row is not listed, another person's
/// report goes to `involves` with reason `reported`); their near-misses stay listed.
#[test]
pub(super) fn class_reported_future_is_not_an_ask() {
    // (variant, docs, record, listed by default)
    type Case = (&'static str, Vec<D>, R, bool);
    let cases: Vec<Case> = vec![
        (
            "chat: another person tells a third that the reader will help",
            vec![chat(
                "r1",
                "2030-02-11",
                "#ferro-docs",
                &[(
                    CR,
                    "12:00",
                    "Apologies for the wait. @Brannoc Tull is going to help finish the last edits so it should land soon",
                )],
            )],
            R {
                owner: None,
                owner_surface: None,
                ..step(
                    "q1",
                    "r1",
                    "Brannoc Tull is going to help Caspian finish the last edits.",
                    "@Brannoc Tull is going to help finish the last edits so it should land soon",
                    "Rook, Caspian",
                    "2030-02-11",
                )
            },
            false,
        ),
        (
            "mail: another person reports the reader's plan",
            vec![threaded(
                "r2",
                "email",
                "2031-06-02",
                "Pennant",
                "From: Marr, Ysolde <ymarr@example.com>",
                &[(
                    YS,
                    "2031-06-02T10:00:00Z",
                    "Hi Caspian,\nBrannoc will take the Pennant cutover on Friday.\nYsolde",
                )],
            )],
            step(
                "q2",
                "r2",
                "Brannoc will take the Pennant cutover on Friday.",
                "Brannoc will take the Pennant cutover on Friday.",
                "Marr, Ysolde",
                "2031-06-02",
            ),
            false,
        ),
        (
            "chat: the reader's own pronoun-only acknowledgement",
            vec![chat(
                "r3",
                "2029-11-05",
                "DM with Caspian Rook",
                &[
                    (CR, "10:00", "the Quarry meeting moved"),
                    (ME, "15:00", "OK will look at it later."),
                ],
            )],
            step(
                "q3",
                "r3",
                "Brannoc will look at it later.",
                "OK will look at it later.",
                "Tull, Brannoc",
                "2029-11-05",
            ),
            false,
        ),
        (
            "meeting: a contingency of the reader",
            vec![note(
                "r4",
                "meeting-summary",
                "2030-12-16",
                "Larch sync",
                "Brannoc Tull met Tamsin.\nBrannoc may represent the team at the Larch review if Tamsin is not back in time.",
            )],
            r(
                "q4",
                "r4",
                "Brannoc may represent the team at the Larch review if Tamsin is not back in time.",
                "Brannoc may represent the team at the Larch review if Tamsin is not back in time",
            ),
            false,
        ),
        (
            "chat: the reader asks someone else",
            vec![chat(
                "r5",
                "2030-10-13",
                "DM with Caspian Rook",
                &[(
                    ME,
                    "10:00",
                    "Draft escalation for the Ossory delays below. Any concerns with the above wording?",
                )],
            )],
            step(
                "q5",
                "r5",
                "Brannoc drafted the Ossory escalation and asked Caspian to review the wording.",
                "Any concerns with the above wording?",
                "Tull, Brannoc",
                "2030-10-13",
            ),
            false,
        ),
        (
            "meeting: a description of the reader's approach",
            vec![note(
                "r6",
                "meeting-summary",
                "2031-02-16",
                "Intro",
                "Brannoc Tull met Elowen.\nBrannoc's approach is to hold one-on-ones with every engineer before a joint kickoff.",
            )],
            r(
                "q6",
                "r6",
                "Brannoc will hold one-on-ones with every engineer before a joint kickoff.",
                "Brannoc's approach is to hold one-on-ones with every engineer before a joint kickoff.",
            ),
            false,
        ),
        // near-misses
        (
            "near: another person asks the reader directly",
            vec![chat(
                "s1",
                "2030-02-12",
                "#ferro-docs",
                &[(
                    CR,
                    "12:00",
                    "@Brannoc Tull can you help with the remaining edits?",
                )],
            )],
            R {
                owner: None,
                owner_surface: None,
                ..step(
                    "p1",
                    "s1",
                    "Caspian asked Brannoc Tull to help with the remaining edits.",
                    "@Brannoc Tull can you help with the remaining edits?",
                    "Rook, Caspian",
                    "2030-02-12",
                )
            },
            true,
        ),
        (
            "near: a meeting summary records the reader's action",
            vec![note(
                "s2",
                "meeting-summary",
                "2031-06-03",
                "Pennant sync",
                "Brannoc Tull met Ysolde.\nBrannoc will take the Pennant cutover on Friday.",
            )],
            r(
                "p2",
                "s2",
                "Brannoc will take the Pennant cutover on Friday.",
                "Brannoc will take the Pennant cutover on Friday.",
            ),
            true,
        ),
        (
            "near: the reader's acknowledgement names its object",
            vec![chat(
                "s3",
                "2029-11-06",
                "DM with Caspian Rook",
                &[(ME, "15:00", "OK will look at the Quarry alarm later.")],
            )],
            step(
                "p3",
                "s3",
                "Brannoc will look at the Quarry alarm later.",
                "OK will look at the Quarry alarm later.",
                "Tull, Brannoc",
                "2029-11-06",
            ),
            true,
        ),
    ];
    for (name, docs, rec, listed) in &cases {
        for grow in [0, 30] {
            let w = with_growth(docs, std::slice::from_ref(rec), grow);
            let got = default_ids(&w, &as_of_for(docs))
                .iter()
                .any(|ids| ids.iter().any(|i| i == rec.id));
            assert_eq!(got, *listed, "{name} (+{grow})");
        }
    }
    // the report is kept, under `involves`, with who said it
    let (_, docs, rec, _) = &cases[0];
    let w = world(docs, std::slice::from_ref(rec));
    let all = every(&w, &as_of_for(docs));
    assert_eq!(all["q1"]["involves"]["reason"], "reported");
}

/// AP-3 (class `later words close an ask`): the asker withdraws it (a later message of the same author in the same conversation, a
/// paragraph with a withdrawal verb about the same item: `withdrawn`), the reader writes to the person the ask was to contact (a later
/// message that greets them by name: `done`, basis `contacted`), the ticket's newest message about its own state resolves it
/// (`ticket_message`), the reader reports what the counterpart of a conversation answered (`outcome_reported`), the reader's bare
/// `done` reply in the ask's thread. Near-misses stay open.
#[test]
pub(super) fn class_later_words_close_an_ask() {
    // (variant, docs, records, the ask, expected band, expected basis)
    type Case = (
        &'static str,
        Vec<D>,
        Vec<R>,
        &'static str,
        &'static str,
        Option<&'static str>,
    );
    let ask_of =
        |id: &'static str, doc: &'static str, text: &str, quote: &str, by: &'static str, at: &'static str| {
            R {
                owner: Some(super::READER),
                ..step(id, doc, text, quote, by, at)
            }
        };
    let mut cases: Vec<Case> = Vec::new();
    cases.push((
        "withdrawn later in the same document",
        vec![chat("w1", "2030-05-08", "#fenwick-ops", &[
            (CR, "09:00", "3. @Brannoc Tull: decide whether the 14 Fenwick alarm suppressions added at 20:51Z should stay."),
            (CR, "16:00", "*2. The 14 Fenwick alarm suppressions are expected.* They clear themselves after the restructure, so I am withdrawing my earlier ask for @Brannoc Tull to audit them."),
        ])],
        vec![ask_of("a1", "w1", "Brannoc Tull is asked to decide whether the 14 Fenwick alarm suppressions should stay.", "3. @Brannoc Tull: decide whether the 14 Fenwick alarm suppressions added at 20:51Z should stay.", "Rook, Caspian", "2030-05-08")],
        "a1",
        "done",
        Some("withdrawn"),
    ));
    cases.push((
        "withdrawn the next day, same channel",
        vec![
            chat(
                "w2",
                "2031-01-10",
                "#larch-quota",
                &[(
                    YS,
                    "10:00",
                    "@Brannoc Tull please send the Larch quota report for the storage review",
                )],
            ),
            chat(
                "w3",
                "2031-01-11",
                "#larch-quota",
                &[(
                    YS,
                    "09:00",
                    "Please disregard my ask about the Larch quota report, the storage review was cancelled.",
                )],
            ),
        ],
        vec![ask_of(
            "a2",
            "w2",
            "Brannoc Tull should send the Larch quota report for the storage review.",
            "@Brannoc Tull please send the Larch quota report for the storage review",
            "Marr, Ysolde",
            "2031-01-10",
        )],
        "a2",
        "done",
        Some("withdrawn"),
    ));
    cases.push((
        "contacted by mail the same day",
        vec![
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
            threaded(
                "c2",
                "email",
                "2030-12-18",
                "Saltash contract",
                "From: Tull, Brannoc <btull@example.com>",
                &[(
                    ME,
                    "2030-12-18T22:00:00Z",
                    "Hi Oriel,\n\nI need help with the Saltash contract renewal.\n\nThanks,\nBrannoc",
                )],
            ),
        ],
        vec![step(
            "a3",
            "c1",
            "Brannoc will reach out to Oriel Vance about the Saltash contract.",
            "Ok, thanks, I will reach out to him.",
            "Tull, Brannoc",
            "2030-12-18",
        )],
        "a3",
        "done",
        Some("contacted"),
    ));
    cases.push((
        "contacted by chat the next day",
        vec![
            chat(
                "c3",
                "2029-10-19",
                "DM with Caspian Rook",
                &[(
                    CR,
                    "19:00",
                    "Tamsin is the owner for the badge renewal. Please reach out to her or open a case.",
                )],
            ),
            chat(
                "c4",
                "2029-10-20",
                "DM",
                &[(
                    ME,
                    "11:00",
                    "Hello Tamsin, what is the process for the badge renewal?",
                )],
            ),
        ],
        vec![ask_of(
            "a4",
            "c3",
            "Caspian told Brannoc to reach out to Tamsin about the badge renewal or open a case.",
            "Please reach out to her or open a case.",
            "Rook, Caspian",
            "2029-10-19",
        )],
        "a4",
        "done",
        Some("contacted"),
    ));
    cases.push((
        "ticket resolved by its own later message",
        vec![threaded("t1", "ticket", "2030-11-20", "Offboarding for jdoe", "Assignee: btull\n\nUse the offboarding tool to complete the Wrenfield offboarding for this employee.", &[
            ("system", "2030-11-21T08:00:00Z", "This is a friendly reminder that the offboarding is not yet completed. Once all tasks have been completed, this ticket will be closed automatically."),
            ("system", "2030-12-01T17:00:00Z", "The Wrenfield offboarding for this request was completed.\n\nThe request is resolved now."),
        ])],
        vec![R { owner: Some(super::READER), ..r("a5", "t1", "btull must complete the Wrenfield offboarding in the offboarding tool.", "Use the offboarding tool to complete the Wrenfield offboarding for this employee.") }],
        "a5",
        "done",
        Some("ticket_message"),
    ));
    cases.push((
        "outcome of the conversation reported",
        vec![
            chat(
                "o1",
                "2030-10-14",
                "Group DM with Ysolde Marr, Caspian Rook",
                &[
                    (YS, "08:00", "It may help if Caspian visits the Ferro site."),
                    (
                        ME,
                        "09:00",
                        "I will chat with Caspian about visiting the Ferro site",
                    ),
                ],
            ),
            chat(
                "o2",
                "2030-10-21",
                "DM with Ysolde Marr",
                &[
                    (
                        YS,
                        "12:25",
                        "Just checking in regarding Caspian visiting the Ferro site?",
                    ),
                    (ME, "12:41", "Hey Caspian said no he doesn't plan to go"),
                ],
            ),
        ],
        vec![step(
            "a6",
            "o1",
            "Brannoc will chat with Caspian about visiting the Ferro site.",
            "I will chat with Caspian about visiting the Ferro site",
            "Tull, Brannoc",
            "2030-10-14",
        )],
        "a6",
        "done",
        Some("outcome_reported"),
    ));
    cases.push((
        "the reader's bare `done` reply",
        vec![chat(
            "d1",
            "2031-03-09",
            "#planning",
            &[
                (
                    YS,
                    "13:00",
                    "@Brannoc Tull please evaluate your rows to fill the Brisklane capacity column.",
                ),
                (ME, "15:35", "done"),
            ],
        )],
        vec![ask_of(
            "a7",
            "d1",
            "Brannoc Tull must evaluate his rows and fill the Brisklane capacity column.",
            "@Brannoc Tull please evaluate your rows to fill the Brisklane capacity column.",
            "Marr, Ysolde",
            "2031-03-09",
        )],
        "a7",
        "done",
        None,
    ));
    // near-misses
    cases.push((
        "near: someone other than the asker says no longer needed",
        vec![chat(
            "x1",
            "2030-05-08",
            "#fenwick-ops",
            &[
                (
                    CR,
                    "09:00",
                    "@Brannoc Tull: decide whether the 14 Fenwick alarm suppressions should stay.",
                ),
                (
                    YS,
                    "16:00",
                    "The 14 Fenwick alarm suppressions are not a problem for me.",
                ),
            ],
        )],
        vec![ask_of(
            "b1",
            "x1",
            "Brannoc Tull is asked to decide whether the 14 Fenwick alarm suppressions should stay.",
            "@Brannoc Tull: decide whether the 14 Fenwick alarm suppressions should stay.",
            "Rook, Caspian",
            "2030-05-08",
        )],
        "b1",
        "undated",
        None,
    ));
    cases.push((
        "near: the asker withdraws another item",
        vec![chat(
            "x2",
            "2030-05-09",
            "#fenwick-ops",
            &[
                (
                    CR,
                    "09:00",
                    "@Brannoc Tull: decide whether the 14 Fenwick alarm suppressions should stay.",
                ),
                (
                    CR,
                    "16:00",
                    "The Quarry dashboard request is withdrawn, no action needed on the Quarry dashboard.",
                ),
            ],
        )],
        vec![ask_of(
            "b2",
            "x2",
            "Brannoc Tull is asked to decide whether the 14 Fenwick alarm suppressions should stay.",
            "@Brannoc Tull: decide whether the 14 Fenwick alarm suppressions should stay.",
            "Rook, Caspian",
            "2030-05-09",
        )],
        "b2",
        "undated",
        None,
    ));
    cases.push((
        "near: the reader greets someone else",
        vec![
            chat(
                "x3",
                "2030-12-18",
                "DM with Ysolde Marr",
                &[(
                    ME,
                    "21:05",
                    "I will reach out to Oriel about the Saltash contract.",
                )],
            ),
            threaded(
                "x4",
                "email",
                "2030-12-18",
                "Saltash",
                "From: Tull, Brannoc <btull@example.com>",
                &[(
                    ME,
                    "2030-12-18T22:00:00Z",
                    "Hi Tamsin,\n\nQuestion about the Saltash contract.",
                )],
            ),
        ],
        vec![step(
            "b3",
            "x3",
            "Brannoc will reach out to Oriel Vance about the Saltash contract.",
            "I will reach out to Oriel about the Saltash contract.",
            "Tull, Brannoc",
            "2030-12-18",
        )],
        "b3",
        "undated",
        None,
    ));
    cases.push((
        "near: the reader greets the person about something else",
        vec![
            chat(
                "x10",
                "2030-10-07",
                "DM with Oriel Vance",
                &[
                    (
                        OV,
                        "11:53",
                        "Is there someone who can help with the Brisklane benchmark?",
                    ),
                    (ME, "12:02", "I'll have someone reach out to you"),
                ],
            ),
            chat(
                "x11",
                "2030-10-20",
                "DM with Oriel Vance",
                &[(
                    ME,
                    "22:31",
                    "Hey Oriel, still missing the September numbers for Tidewell",
                )],
            ),
        ],
        vec![step(
            "b9",
            "x10",
            "Brannoc will have someone reach out to Oriel Vance to help with the Brisklane benchmark.",
            "I'll have someone reach out to you",
            "Tull, Brannoc",
            "2030-10-07",
        )],
        "b9",
        "undated",
        None,
    ));
    cases.push((
        "near: the greeting came before the promise",
        vec![
            threaded(
                "x5",
                "email",
                "2030-12-18",
                "Saltash",
                "From: Tull, Brannoc <btull@example.com>",
                &[(
                    ME,
                    "2030-12-18T08:00:00Z",
                    "Hi Oriel,\n\nA first question about the Saltash contract.",
                )],
            ),
            chat(
                "x6",
                "2030-12-18",
                "DM with Ysolde Marr",
                &[(
                    ME,
                    "21:05",
                    "I will reach out to Oriel again about the Saltash contract.",
                )],
            ),
        ],
        vec![step(
            "b4",
            "x6",
            "Brannoc will reach out to Oriel Vance again about the Saltash contract.",
            "I will reach out to Oriel again about the Saltash contract.",
            "Tull, Brannoc",
            "2030-12-18",
        )],
        "b4",
        "undated",
        None,
    ));
    cases.push((
        "near: the ticket was resolved, then reopened",
        vec![threaded("x7", "ticket", "2030-11-20", "Offboarding for kroe", "Assignee: btull\n\nUse the offboarding tool to complete the Marrowgate offboarding for this employee.", &[
            ("system", "2030-11-25T08:00:00Z", "This ticket is now resolved."),
            ("system", "2030-11-27T08:00:00Z", "The offboarding service reopened this ticket: tasks are still pending."),
        ])],
        vec![R { owner: Some(super::READER), ..r("b5", "x7", "btull must complete the Marrowgate offboarding in the offboarding tool.", "Use the offboarding tool to complete the Marrowgate offboarding for this employee.") }],
        "b5",
        "undated",
        None,
    ));
    cases.push((
        "near: the ticket only says it will close",
        vec![threaded("x8", "ticket", "2030-11-20", "Offboarding for lpaw", "Assignee: btull\n\nUse the offboarding tool to complete the Tidewell offboarding for this employee.", &[
            ("system", "2030-11-21T08:00:00Z", "Once all tasks have been completed, this ticket will be resolved automatically."),
        ])],
        vec![R { owner: Some(super::READER), ..r("b6", "x8", "btull must complete the Tidewell offboarding in the offboarding tool.", "Use the offboarding tool to complete the Tidewell offboarding for this employee.") }],
        "b6",
        "undated",
        None,
    ));
    cases.push((
        "near: the reader reports another person's answer",
        vec![
            chat(
                "x9",
                "2030-10-14",
                "Group DM with Ysolde Marr",
                &[(
                    ME,
                    "09:00",
                    "I will chat with Caspian about visiting the Ferro site",
                )],
            ),
            chat(
                "y1",
                "2030-10-21",
                "DM with Ysolde Marr",
                &[
                    (YS, "12:25", "any news on the Ferro site visit?"),
                    (ME, "12:41", "Tamsin said no she doesn't plan to go"),
                ],
            ),
        ],
        vec![step(
            "b7",
            "x9",
            "Brannoc will chat with Caspian about visiting the Ferro site.",
            "I will chat with Caspian about visiting the Ferro site",
            "Tull, Brannoc",
            "2030-10-14",
        )],
        "b7",
        "undated",
        None,
    ));
    cases.push((
        "near: the answer reported in a conversation about something else",
        vec![
            chat(
                "y2",
                "2030-10-14",
                "Group DM with Ysolde Marr",
                &[(
                    ME,
                    "09:00",
                    "I will chat with Caspian about visiting the Ferro site",
                )],
            ),
            chat(
                "y3",
                "2030-10-21",
                "DM with Elowen Fyfe",
                &[(ME, "12:41", "Caspian said no to the Pennant budget")],
            ),
        ],
        vec![step(
            "b8",
            "y2",
            "Brannoc will chat with Caspian about visiting the Ferro site.",
            "I will chat with Caspian about visiting the Ferro site",
            "Tull, Brannoc",
            "2030-10-14",
        )],
        "b8",
        "undated",
        None,
    ));
    for (name, docs, recs, id, want, basis) in &cases {
        for grow in [0, 30] {
            let w = with_growth(docs, recs, grow);
            let all = every(&w, &as_of_for(docs));
            let x = all.get(*id).unwrap_or_else(|| panic!("{name}: {id} missing"));
            assert_eq!(x["band"], *want, "{name} (+{grow}): {x}");
            if let Some(b) = basis {
                assert_eq!(x["closure"]["basis"], *b, "{name} (+{grow}): {x}");
            }
        }
    }
}

/// AP-4 (class `routed for approval is an ask of the reader`): the source's words route an item to the reader for an approval, a
/// review or a sign-off (`submit X to <Reader> for L2 approval`, `for <Reader>'s review`, `pending <Reader>'s sign-off`), whoever
/// owns the routing step: the reader is asked to give it. Near-misses: an item only sent to the reader, the reader routing something
/// to another person, another person's review, a past approval, the routing only in the extraction's text.
#[test]
pub(super) fn class_routed_for_approval_is_an_ask_of_the_reader() {
    // (variant, doc, record, listed as an ask of the reader)
    type Case = (&'static str, D, R, bool);
    let other =
        |id: &'static str, doc: &'static str, text: &str, quote: &str, owner: Option<&'static str>| R {
            owner: None,
            owner_surface: owner,
            ..r(id, doc, text, quote)
        };
    let ms = |key: &'static str, date: &'static str, line: &str| {
        note(
            key,
            "meeting-summary",
            date,
            "Standup",
            &format!(
                "Brannoc Tull, Caspian Rook and Ysolde Marr joined.\nAction Items\n\nTBD | Before March 6\n{line}\n"
            ),
        )
    };
    let cases: Vec<Case> = vec![
        (
            "meeting action line, owner TBD",
            ms(
                "r1",
                "2030-03-02",
                "Submit the Larch change plan to Brannoc for L2 approval after Caspian's review",
            ),
            other(
                "p1",
                "r1",
                "Submit the Larch change plan to Brannoc for L2 approval after Caspian's review.",
                "Submit the Larch change plan to Brannoc for L2 approval after Caspian's review",
                None,
            ),
            true,
        ),
        (
            "meeting action line, another owner",
            ms(
                "r2",
                "2031-01-12",
                "Route the Ferro change to Brannoc Tull for final approval",
            ),
            other(
                "p2",
                "r2",
                "Caspian will route the Ferro change to Brannoc Tull for final approval.",
                "Route the Ferro change to Brannoc Tull for final approval",
                Some("Caspian"),
            ),
            true,
        ),
        (
            "mail, sign-off",
            note(
                "r3",
                "email",
                "2029-08-08",
                "Budget",
                "From: Marr, Ysolde <ymarr@example.com>\n\nI will send the Quarry budget to Brannoc for sign-off on Monday.",
            ),
            other(
                "p3",
                "r3",
                "Ysolde will send the Quarry budget to Brannoc for sign-off.",
                "I will send the Quarry budget to Brannoc for sign-off on Monday.",
                Some("Ysolde Marr"),
            ),
            true,
        ),
        (
            "ticket, pending approval",
            note(
                "r4",
                "ticket",
                "2030-06-06",
                "Saltreed access",
                "Assignee: crook\n\nThe Saltreed access change is ready, pending Brannoc's approval.",
            ),
            other(
                "p4",
                "r4",
                "The Saltreed access change awaits approval.",
                "The Saltreed access change is ready, pending Brannoc's approval.",
                None,
            ),
            true,
        ),
        (
            "chat, for the reader's review",
            chat(
                "r5",
                "2030-09-17",
                "#pennant",
                &[(
                    CR,
                    "10:00",
                    "@Ysolde Marr please share the Pennant deck for Brannoc's review",
                )],
            ),
            other(
                "p5",
                "r5",
                "Ysolde should share the Pennant deck.",
                "@Ysolde Marr please share the Pennant deck for Brannoc's review",
                Some("Ysolde Marr"),
            ),
            true,
        ),
        (
            "meeting narrative, needs sign-off",
            note(
                "r6",
                "meeting-summary",
                "2031-04-04",
                "Ossory review",
                "Brannoc Tull joined.\nThe Ossory restore plan needs Brannoc's sign-off before the drill.",
            ),
            other(
                "p6",
                "r6",
                "The Ossory restore plan needs sign-off before the drill.",
                "The Ossory restore plan needs Brannoc's sign-off before the drill.",
                None,
            ),
            true,
        ),
        // near-misses
        (
            "near: only sent to the reader",
            ms("n1", "2030-03-03", "Send the Larch meeting notes to Brannoc"),
            other(
                "q1",
                "n1",
                "Send the Larch meeting notes to Brannoc.",
                "Send the Larch meeting notes to Brannoc",
                None,
            ),
            false,
        ),
        (
            "near: another person's review",
            ms(
                "n2",
                "2030-03-04",
                "Submit the Larch change plan to Ysolde for L2 approval",
            ),
            other(
                "q2",
                "n2",
                "Submit the Larch change plan to Ysolde for L2 approval.",
                "Submit the Larch change plan to Ysolde for L2 approval",
                None,
            ),
            false,
        ),
        (
            "near: a past approval",
            note(
                "n3",
                "meeting-summary",
                "2030-03-05",
                "Sync",
                "Brannoc Tull joined.\nThe Larch change plan was approved by Brannoc.",
            ),
            other(
                "q3",
                "n3",
                "The Larch change plan was approved.",
                "The Larch change plan was approved by Brannoc.",
                None,
            ),
            false,
        ),
        (
            "near: the routing only in the extraction's text",
            ms(
                "n4",
                "2030-03-06",
                "Add the Larch change plan to the review board list for a board review",
            ),
            other(
                "q4",
                "n4",
                "The Larch change plan goes to the review board list before going to Brannoc for L2 approval.",
                "Add the Larch change plan to the review board list for a board review",
                None,
            ),
            false,
        ),
    ];
    for (name, d, rec, want) in &cases {
        for grow in [0, 30] {
            let w = with_growth(std::slice::from_ref(d), std::slice::from_ref(rec), grow);
            let all = every(&w, &as_of_for(std::slice::from_ref(d)));
            let got = all
                .get(rec.id)
                .is_some_and(|x| x["role"] == "addressee" && x["band"] != "involves");
            assert_eq!(got, *want, "{name} (+{grow}): {:?}", all.get(rec.id));
        }
    }
}
