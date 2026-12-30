//! Class-level regression tests (rust-port-common "CLASS-LEVEL REGRESSION TESTS") for credential redaction (SEC-1) and the offsets
//! that follow it (SEC-1b): every credential form, document kinds and positions, invented values; near-misses stay untouched.
#![allow(
    clippy::format_push_string,
    clippy::too_many_lines,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss,
    clippy::needless_pass_by_value,
    clippy::similar_names,
    clippy::items_after_statements,
    clippy::many_single_char_names,
    clippy::type_complexity,
    clippy::needless_range_loop,
    clippy::assert_is_empty,
    clippy::format_collect,
    clippy::single_match_else
)] // class tests: a test fails by panicking; tables and generated text

use crate::redact::{offset_map, redact_secrets};

/// (credential text with `{v}` for the secret value, the value)
const FORMS: [(&str, &str); 10] = [
    ("Passcode: {v}", "66634180"),
    ("Pass code: {v}", "4471902"),
    ("Meeting password: {v}", "Kx9!pQz7"),
    ("Meeting passcode = {v}", "Tr4ilM1x"),
    ("PIN: {v}", "9182 3346"),
    ("Meeting PIN: {v}", "5512 0099 18"),
    (
        "https://acme.meet.example.com/j/91234500017?pwd={v}",
        "YT7aIaaAs4zbiA5132p9SHpIQ.1",
    ),
    ("https://meet.example.org/1234567890?tk={v}", "abcDEF123xyz"),
    (
        "https://acme.meet.example.com/meet/x?passcode={v}&other=1",
        "98765432",
    ),
    ("One tap: +1 669 900 6833,,91234500017#,,,,*{v}#", "55127766"),
];

fn docs(cred: &str) -> Vec<String> {
    vec![
        format!(
            "Subject: Halvard cutover review\n\nJoin Zoom Meeting\n{cred}\nMeeting ID: 91234500017\n\nAgenda: the runbook.\n"
        ),
        format!(
            "Tamsin sync\nAttendees: Ivo Brandt, Nell Fisk\n\nConference Bridge Information\n{cred}\n\nDiscussion\n- The importer lag is fixed.\n"
        ),
        format!(
            "Source: ticket\nSubject: Bridge for the vendor call\n\n--- quella @ 2030-03-05T09:00:00Z (correspondence)\nUse this bridge.\n{cred}\nDial-in: 888 788 0099 (US toll free)\n"
        ),
        format!("{cred}\nJoin by Telephone\nDial: 888 788 0099\n"),
        format!(
            "Calendar: Corvid weekly\n\nWhen: 2031-01-06 10:00\nJoin by Telephone\n{cred} and again {cred}\n"
        ),
    ]
}

/// SEC-1: every credential form, in a mail invite, meeting notes, a ticket comment, at the start and twice in one line: the value
/// never survives redaction, the meeting id, dial-in numbers and dates do, redaction is idempotent, and the chunk-plan offset map
/// (SEC-1b) aligns the old text with the new one line by line.
#[test]
fn class_credentials_are_redacted_wherever_they_stand() {
    for (form, value) in FORMS {
        let cred = form.replace("{v}", value);
        for doc in docs(&cred) {
            let (out, n) = redact_secrets(&doc);
            assert!(!out.contains(value), "{value:?} survived in\n{out}");
            assert!(n >= 1, "{cred}");
            for keep in ["91234500017", "888 788 0099", "2030-03-05", "2031-01-06"] {
                assert_eq!(
                    doc.contains(keep),
                    out.contains(keep),
                    "{keep} lost from {cred:?}"
                );
            }
            let (again, m) = redact_secrets(&out);
            assert_eq!((again.as_str(), m), (out.as_str(), 0), "idempotent: {cred}");
            let map = offset_map(&doc, &out)
                .unwrap_or_else(|| panic!("no offset map for {cred:?}:\n{doc}\n---\n{out}"));
            let o: Vec<char> = doc.chars().collect();
            let nw: Vec<char> = out.chars().collect();
            assert_eq!((map.len(), map[o.len()]), (o.len() + 1, nw.len()));
            for (i, c) in o.iter().enumerate() {
                if i == 0 || o[i - 1] == '\n' {
                    assert_eq!(nw[map[i]], *c, "line start {i} of {cred:?}");
                }
            }
        }
    }
}

/// SEC-1 near-misses: words that look like a credential label, ids and dates, a `Password:` line in a text with no conference
/// bridge (the exclusion decides there), a tracking parameter of another site: left exactly as they are.
#[test]
fn class_credential_near_misses_are_untouched() {
    for t in [
        "Please pass code review before Friday.",
        "PIN the ticket TT-4471 to the board.",
        "Date: 2030-12-09 ticket TT-4471 review RV-7731",
        "run pwd and paste the output",
        "the tk= parameter of https://example.com/x?tk=123 is a tracking id",
        "Password: hunter22 (no bridge in this text: the exclusion decides)",
        "Meeting ID: 91234500017",
        "+1 669 900 6833,,91234500017#",
        "The passcode policy changes next quarter.",
        "Rotate the PIN pad firmware on the kiosks.",
    ] {
        for doc in [
            t.to_string(),
            format!("Subject: x\n\n{t}\n"),
            format!("Notes\n- {t}\n"),
        ] {
            assert_eq!(redact_secrets(&doc), (doc.clone(), 0), "{doc:?}");
        }
    }
}
