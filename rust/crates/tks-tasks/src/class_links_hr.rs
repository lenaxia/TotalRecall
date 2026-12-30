//! WP2-2 (HR-0, class `an old possible_hr flag withholds nothing`, links side): the links step plans every document whose only privacy
//! flag is the retired `possible_hr`, while `privacy.blocked_flags` keeps its echoed default (`["possible_hr"]`) and any other flag the
//! owner names still blocks. Variants: mail, ticket, meeting, design and chat metadata; the flag alone, beside other flags, in a config
//! that names it with others, an allow list; near-misses: another blocked flag still blocks, and the default policy still echoes it.

use serde_json::{Value, json};
use tks_store::{OpenMode, SqliteStore};

use crate::config::PassConfig;
use crate::links::blocked;
use crate::session::Session;

/// (variant, source type, document flags, `blocked_flags`, `allow_flags`, the flag that blocks)
type Case<'a> = (&'a str, &'a str, Value, Vec<String>, Vec<String>, Option<&'a str>);

fn strs(v: &[&str]) -> Vec<String> {
    v.iter().map(|s| (*s).to_string()).collect()
}

#[test]
#[allow(clippy::too_many_lines)] // a table of synthetic variants
fn class_old_possible_hr_flag_does_not_block_links() {
    let tmp = tempfile::tempdir().unwrap_or_else(|_| unreachable!());
    let store = SqliteStore::open(
        tmp.path().join("t.db"),
        OpenMode::ReadWrite,
        "2030-05-01T00:00:00Z",
    )
    .unwrap_or_else(|_| unreachable!());
    let default_blocked = tks_workspace::WorkspacePolicies::default().privacy.blocked_flags;
    assert_eq!(
        default_blocked,
        strs(&["possible_hr"]),
        "the echoed default is unchanged"
    );
    // (variant, source type, document flags, blocked_flags, allow_flags, the flag that blocks)
    let cases: [Case; 9] = [
        (
            "mail, default policy",
            "email",
            json!(["possible_hr"]),
            default_blocked.clone(),
            vec![],
            None,
        ),
        (
            "ticket, beside other flags",
            "ticket",
            json!(["generated", "possible_hr"]),
            default_blocked.clone(),
            vec![],
            None,
        ),
        (
            "meeting, config names it with sensitive",
            "meeting-summary",
            json!(["possible_hr"]),
            strs(&["possible_hr", "sensitive"]),
            vec![],
            None,
        ),
        (
            "design, flag not first",
            "design",
            json!(["draft", "possible_hr"]),
            strs(&["sensitive", "possible_hr"]),
            vec![],
            None,
        ),
        (
            "chat, allow list empty, no flags",
            "slack",
            json!([]),
            default_blocked.clone(),
            vec![],
            None,
        ),
        (
            "mail, no flags key",
            "email",
            Value::Null,
            default_blocked.clone(),
            vec![],
            None,
        ),
        // near-misses: another flag the owner names still blocks, the HR flag beside it does not change that
        (
            "ticket, sensitive blocks",
            "ticket",
            json!(["possible_hr", "sensitive"]),
            strs(&["possible_hr", "sensitive"]),
            vec![],
            Some("sensitive"),
        ),
        (
            "design, draft blocks",
            "design",
            json!(["draft"]),
            strs(&["draft"]),
            vec![],
            Some("draft"),
        ),
        (
            "chat, sensitive allowed",
            "slack",
            json!(["sensitive", "possible_hr"]),
            strs(&["sensitive", "possible_hr"]),
            strs(&["sensitive"]),
            None,
        ),
    ];
    for (i, (name, source, flags, bl, allow, want)) in cases.into_iter().enumerate() {
        let mut meta = json!({"source_type": source, "date": format!("{}-05-0{}", 2029 + i % 3, 1 + i % 9)});
        if !flags.is_null() {
            meta["flags"] = flags;
        }
        let sess = Session::new(
            &format!("x{i}"),
            meta,
            "Quillon Vey will own the Brantley ingest rollout.".into(),
            &store,
            tmp.path(),
            PassConfig::default(),
            false,
        );
        assert_eq!(blocked(&sess, &bl, &allow).as_deref(), want, "{name}");
    }
}

/// The lookup steps' flag reader (`tks_engine::extract::doc_flags_loader`, used by autopromote and clarify): an old `possible_hr`
/// flag is never reported, so `group_context` withholds no quote for it; every other flag is kept. Variants: by id, by file name, by
/// id + `.md`, mail / ticket / meeting / design / chat entries, the flag alone, first, last; near-misses: an unknown document is
/// `None`, an empty id is `None`, another flag survives.
#[test]
fn class_old_possible_hr_flag_is_not_a_lookup_flag() {
    let tmp = tempfile::tempdir().unwrap_or_else(|_| unreachable!());
    let c = tmp.path().join("corpus");
    std::fs::create_dir_all(c.join("docs")).unwrap_or_else(|_| unreachable!());
    let man = json!({
        "em-20290412-01": {"file": "em-20290412-01.md", "source_type": "email", "flags": ["possible_hr"]},
        "tk-20300118-02": {"file": "tk-20300118-02.md", "source_type": "ticket", "flags": ["possible_hr", "sensitive"]},
        "ms-20310903-03": {"file": "notes/standup.md", "source_type": "meeting-summary", "flags": ["generated", "possible_hr"]},
        "bu-20300227-04": {"file": "bu-20300227-04.md", "source_type": "design", "flags": []},
        "sl-20291130-05": {"file": "sl-20291130-05.md", "source_type": "slack"},
    });
    std::fs::write(c.join("manifest.json"), man.to_string()).unwrap_or_else(|_| unreachable!());
    let ws = tks_workspace::Workspace::at(
        tmp.path().join("t.db"),
        &c,
        Some(tmp.path().to_path_buf()),
        Some("corpus"),
    );
    let f = tks_engine::extract::doc_flags_loader(&ws);
    for (doc, want) in [
        ("em-20290412-01", Some(vec![])),
        ("tk-20300118-02", Some(strs(&["sensitive"]))),
        ("notes/standup.md", Some(strs(&["generated"]))),
        ("em-20290412-01.md", Some(vec![])),
        ("bu-20300227-04", Some(vec![])),
        ("sl-20291130-05", Some(vec![])),
        ("em-20290412-99", None),
        ("", None),
    ] {
        assert_eq!(f(doc), want, "{doc}");
    }
}
