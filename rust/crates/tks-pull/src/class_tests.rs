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

/// SEC-2: (a line holding a built-in secret shape with `{v}` for the value, the value, what must stay of the line). Invented values.
const SHAPES: [(&str, &str, &str); 12] = [
    (
        "aws_access_key_id = {v}",
        "AKIAIOSFODNN7EXAMPLE",
        "aws_access_key_id = ",
    ),
    ("key {v} in the log", "ASIAIOSFODNN7EXAMPLE", "key "),
    (
        "Authorization: Bearer {v}",
        "abcdefghijklmnopqrstuvwxyz0123456789",
        "Authorization: Bearer ",
    ),
    (
        "token=Bearer {v}",
        "eyJhbGciOi.JIUzI1NiJ9-x_y.zzzzzzzzzz",
        "token=Bearer ",
    ),
    ("password: {v}", "correcthorsebattery", "password: "),
    ("Password={v}", "Tr0ub4dor&3x", "Password="),
    ("secret_key: {v}", "s3cr3t-k3y-value-2030", "secret_key: "),
    (
        "SECRET_ACCESS_KEY = {v}",
        "wJalrXUtnFEMIK7MDENGbPxRfiCYEXAMPLEKEY",
        "SECRET_ACCESS_KEY = ",
    ),
    ("api_key: {v}", "Zx81Qw72Er63Ty54Ui", "api_key: "),
    ("X-Api-Key={v}", "abcd1234efgh5678ijkl", "X-Api-Key="),
    (
        "-----BEGIN RSA PRIVATE KEY-----\n{v}\n-----END RSA PRIVATE KEY-----",
        "MIIEpAIBAAKCAQEAinventedinventedinvented0123",
        "",
    ),
    (
        "-----BEGIN OPENSSH PRIVATE KEY-----\n{v}",
        "b3BlbnNzaC1rZXktdjEinventedAAAA",
        "",
    ),
];

fn shape_docs(line: &str) -> Vec<String> {
    vec![
        format!("# Halvard deploy design\n\nDate: 2030-04-02\n\n{line}\n\nThe rollout starts 2030-04-09.\n"),
        format!(
            "Source: email\nSubject: creds for the Umber box\nDate: 2031-01-06\n\nHi Ivo,\n{line}\nThanks, Nell\n"
        ),
        format!("{line}\n\nNotes from 2029-11-30: the Corvid importer is fixed."),
        format!("Ticket TT-4471 (2030-05-05)\n- step one\n- {line}\n- step three\n"),
    ]
}

/// SEC-2: every built-in secret shape, in a design doc, a mail, at the start and in a list: the value never survives
/// [`redact_known_secrets`], the label before it and every other line do, redaction is idempotent, and the count is reported.
#[test]
fn class_known_secret_shapes_are_redacted_wherever_they_stand() {
    use crate::redact::{REDACTED, SecretRules, redact_for_store, redact_known_secrets};
    let rules = SecretRules::builtin();
    assert_eq!(
        rules.names(),
        [
            "aws_access_key_id",
            "private_key_block",
            "password_line",
            "secret_key_line",
            "api_key_line",
            "bearer_token"
        ]
    );
    for (form, value, keep) in SHAPES {
        let line = form.replace("{v}", value);
        for doc in shape_docs(&line) {
            let (out, n) = redact_known_secrets(&doc, &rules);
            assert!(!out.contains(value), "{form:?}: value survived");
            assert!(n >= 1 && out.contains(REDACTED), "{form:?}");
            assert!(
                out.contains(&format!("{keep}{REDACTED}")),
                "{form:?}: label lost:\n{out}"
            );
            for stay in [
                "2030-04-09",
                "Thanks, Nell",
                "the Corvid importer is fixed",
                "- step three",
                "Date: 20",
            ] {
                assert_eq!(doc.contains(stay), out.contains(stay), "{stay} lost for {form:?}");
            }
            assert_eq!(
                redact_known_secrets(&out, &rules),
                (out.clone(), 0),
                "idempotent: {form:?}"
            );
            let (both, m) = redact_for_store(&doc, &rules);
            assert!(!both.contains(value) && m >= 1);
        }
    }
}

/// SEC-2 near misses: the word "password" in prose, a 15-character AKIA string, a short bearer word, an api key that is too short,
/// a public key block, a "secret key" without a value: left exactly as they are by the built-in shapes.
#[test]
fn class_known_secret_near_misses_are_untouched() {
    use crate::redact::{SecretRules, redact_known_secrets};
    let rules = SecretRules::builtin();
    for t in [
        "Reset your password before 2030-02-01 via the portal.",
        "The password policy: twelve characters, rotated yearly.",
        "password: abc",
        "id AKIAQWERTYUIOPASDF is fifteen after the prefix",
        "AKIAQWERTYUIOPASDFGHJ is too long to be a key id",
        "akiaqwertyuiopasdfgh is lower case",
        "Authorization: Bearer short-token",
        "the Bearer of bad news arrived on 2031-03-03",
        "api_key: tooShort123",
        "-----BEGIN PUBLIC KEY-----",
        "Keep the secret key in the vault, not in the wiki.",
        "secret_key: abc",
    ] {
        for doc in [
            t.to_string(),
            format!("Subject: x\n\n{t}\n"),
            format!("Notes\n- {t}\n"),
        ] {
            assert_eq!(redact_known_secrets(&doc, &rules), (doc.clone(), 0), "{doc:?}");
        }
    }
}

/// SEC-2: the workspace's `config/excludes.toml` `[secrets]` patterns are redacted too (an owner pattern replaces its whole match);
/// a pattern equal to a built-in is not applied twice; no file, a file without the table, or an invalid pattern keep the built-ins.
#[test]
fn class_workspace_secret_patterns_are_redacted_too() {
    use crate::redact::{SecretRules, redact_known_secrets};
    for (i, (pat, hit)) in [
        (r"tok_[0-9a-f]{12}", "tok_0123456789ab"),
        (r"(?i)vault-pin\s*:\s*\d{6}", "Vault-PIN: 662211"),
        (r"\bSESS-[A-Z]{5}\b", "SESS-QWERT"),
    ]
    .iter()
    .enumerate()
    {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("excludes.toml"),
            format!(
                "ids = []\n[secrets]\nowner_{i} = '{pat}'\npassword_line = '(?i)\\bpassword\\s*[:=]\\s*\\S{{4,}}'\nbad = '(unclosed'\n"
            ),
        )
        .unwrap();
        let rules = SecretRules::for_config_dir(Some(dir.path()));
        assert_eq!(rules.names().len(), 7, "{:?}", rules.names());
        let doc = format!("Notes 2030-06-01\nuse {hit} for the job\npassword: hunter2222\n");
        let (out, n) = redact_known_secrets(&doc, &rules);
        assert_eq!(n, 2, "{out}");
        assert!(!out.contains(hit) && !out.contains("hunter2222"), "{out}");
        assert!(out.contains("Notes 2030-06-01") && out.contains("password: [REDACTED]"));
        // near miss: without the workspace file the owner pattern is not known
        let (plain, _) = redact_known_secrets(&doc, &SecretRules::for_config_dir(None));
        assert!(plain.contains(hit));
        std::fs::write(dir.path().join("excludes.toml"), "ids = []\n").unwrap();
        assert_eq!(SecretRules::for_config_dir(Some(dir.path())).names().len(), 6);
    }
}
