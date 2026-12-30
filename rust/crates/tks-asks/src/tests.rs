use serde_json::Value;

use crate::addressee::{self, BlockCtx, DocInfo, Owner};

fn cases(function: &str) -> Vec<Value> {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../conformance/cases");
    let mut out = Vec::new();
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let name = e.file_name().to_string_lossy().to_string();
        if name.starts_with(&format!("{function}.")) || name.starts_with(&format!("{function}+")) {
            for ln in std::fs::read_to_string(e.path()).unwrap_or_default().lines() {
                if let Ok(v) = tks_core::json::parse_str(ln) {
                    out.push(v);
                }
            }
        }
    }
    out
}

fn strs(v: Option<&Value>) -> Option<Vec<String>> {
    v.and_then(Value::as_array)
        .map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect())
}

/// The adapter of `addressee.addressee_of` (conformance/runner/adapters2.py `ev_addressee`).
pub(crate) fn ev_addressee(i: &Value) -> Value {
    let owner = i.get("owner").filter(|o| o.is_object()).map(|o| {
        Owner::new(
            o["entity_id"].as_str().unwrap_or(""),
            &strs(o.get("forms")).unwrap_or_default(),
            &strs(o.get("roles")).unwrap_or_default(),
        )
    });
    let d = i.get("doc").cloned().unwrap_or(Value::Null);
    let flag = d
        .get("mentions_owner")
        .map(|v| v.as_bool().unwrap_or(!v.is_null()));
    let mut ctx = BlockCtx::default();
    let mut any = false;
    if let Some(b) = d
        .get("block")
        .filter(|b| b.as_object().is_some_and(|m| !m.is_empty()))
    {
        any = true;
        ctx.greeting = b.get("greeting").and_then(Value::as_str).map(str::to_string);
        ctx.recipients = strs(b.get("recipients"));
        ctx.replying_to = b.get("replying_to").and_then(Value::as_str).map(str::to_string);
    }
    if let Some(g) = d.get("greeting") {
        any = true;
        ctx.greeting = g.as_str().map(str::to_string);
    }
    let mo = move || flag.unwrap_or(false);
    let co = move |_q: &str| Some(ctx.clone());
    let doc = DocInfo {
        source_type: d.get("source_type").and_then(Value::as_str).map(str::to_string),
        recipients: strs(d.get("recipients")),
        mentions_owner: flag.is_some().then_some(&mo as &dyn Fn() -> bool),
        context_of: any.then_some(&co as &dyn Fn(&str) -> Option<BlockCtx>),
        ..DocInfo::default()
    };
    serde_json::json!({"addressee": addressee::addressee_of(&i["row"], &doc, owner.as_ref())})
}

#[test]
fn constants_compile() {
    for r in addressee::constants() {
        assert!(r.check().is_ok(), "{}", r.pattern);
    }
    assert_eq!(
        addressee::joint_pattern(),
        format!(r"\b(?:{})\b", addressee::ADDRESSEE_JOINT_VERBS.join("|"))
    );
}

#[test]
fn addressee_cases() {
    let all = cases("addressee.addressee_of");
    assert!(all.len() > 30);
    let mut bad = Vec::new();
    for c in &all {
        let got = ev_addressee(&c["input"]);
        if got != c["expected"]["result"] {
            bad.push(format!("{} {} got {got}", c["id"], c["notes"]));
        }
    }
    assert!(
        bad.is_empty(),
        "{} of {} fail:\n{}",
        bad.len(),
        all.len(),
        bad.join("\n")
    );
}

#[allow(clippy::needless_pass_by_value)] // a test helper called with temporaries
fn ask(row: Value, doc: Value) -> Value {
    let owner = serde_json::json!({"entity_id": "dana", "forms": ["dana", "Dana Reyes", "Reyes, Dana"], "roles": ["manager"]});
    ev_addressee(&serde_json::json!({"owner": owner, "row": row, "doc": doc}))["addressee"].clone()
}

#[test]
fn collective_asks_in_a_meeting_the_reader_attended() {
    // QB-2: every participant is asked / agreed; the team as a group is not
    let meet = serde_json::json!({"source_type": "STT_SUMMARY", "mentions_owner": true});
    let row = |q: &str| serde_json::json!({"kind": "action", "text": q, "quote": q, "owner": null, "status": "open"});
    for q in [
        "All contributors were asked to finalize their sections by Friday.",
        "Both agreed to follow up on the migration plan.",
        "Each participant will review the draft.",
    ] {
        assert_eq!(ask(row(q), meet.clone()), Value::from("dana"), "{q}");
    }
    for q in [
        "The team will share the final numbers next week.",
        "Each team member maintains their own review agent.",
    ] {
        assert_eq!(ask(row(q), meet.clone()), Value::Null, "{q}");
    }
    let absent = serde_json::json!({"source_type": "STT_SUMMARY", "mentions_owner": false});
    assert_eq!(ask(row("Both agreed to follow up."), absent), Value::Null);
}

#[test]
fn the_text_puts_the_reader_under_the_obligation() {
    // QB-3: the record's text names the reader before its modal; naming them after it (a recipient) is not enough
    let mail = serde_json::json!({"source_type": "EMAIL"});
    let row = |t: &str| {
        serde_json::json!({"kind": "action", "text": t, "quote": "The people listed below missed the due date.", "owner": "Lee",
                           "owner_entity_id": "lee", "status": "open"})
    };
    assert_eq!(
        ask(
            row("Lee's reports (Sam Ota, Dana Reyes) must complete the review."),
            mail.clone()
        ),
        Value::from("dana")
    );
    assert_eq!(
        ask(row("Lee must send Dana Reyes the review."), mail),
        Value::Null
    );
}

#[test]
fn a_flattened_participant_table_names_the_reader() {
    // QB-4: `<name><login><role>` cells run together
    let owner = Owner::new("dana", &["dana".into(), "Dana Reyes".into()], &[]);
    assert!(addressee::mentions_owner(
        "NAMEALIASROLEKim LeekimlSr. ManagerDana ReyesdanaSoftware Dev Manager",
        Some(&owner)
    ));
    assert!(!addressee::mentions_owner(
        "NAMEALIASROLEKim LeekimlSr. Manager",
        Some(&owner)
    ));
}

#[test]
fn a_second_person_sentence_asks_only_with_a_directive_form() {
    // RAS-2: synthetic sentences, none from a corpus
    for q in [
        "Can you review the rollout plan by Friday?",
        "Could your team take the on-call shift next week?",
        "Please send the numbers.",
        "You need to renew the certificate before it expires.",
        "Your sign-off is needed before the launch.",
        "Do you have an estimate for the migration?",
        "Assess your service now and raise blockers early.",
        "We would like you to present the results.",
        "I encourage all of you to sign up for the workshop.",
    ] {
        assert!(addressee::directs_reader(Some(q)), "{q}");
    }
    for q in [
        "Your move to the new portal is planned for next quarter.",
        "You'll start to hear more about these efforts in the new year.",
        "You are done when every listed host reports green.",
        "It is all budget codes and you can get that from the finance desk.",
        "The cluster your service runs on retires on 3/1.",
        "If you have questions, join the office hours.",
    ] {
        assert!(!addressee::directs_reader(Some(q)), "{q}");
    }
}
