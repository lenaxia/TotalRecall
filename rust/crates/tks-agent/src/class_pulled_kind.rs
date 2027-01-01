//! D18 (WSC-3, WSC-16, ADP-16): a pulled document reached `tks add` with its kind only in its `Source:` header word, so an adapter's
//! `header_source` (or a `meta.source`) that is not a kind word filed the document under a kind guessed from that word: a ticket
//! source with `header_source: notes-tool` became a `note`, a summary with `bug-desk` a `ticket`. The class
//! `class_pulled_document_kind_does_not_depend_on_the_header_word`: make-doc writes the add kind into the front matter (the source's
//! `add_kind`, else the add kind of `meta.kind`), so the document `add` stores has that kind and its doc-id prefix whatever word the
//! `Source:` line holds, and `meta.source` follows the same word rule as `header_source`. Variants differ in the kind, the override
//! word and where it comes from, the subject, the sender and the date (2029-2031). Near misses: the default header words give the
//! same kind as before; a valid `meta.source` word is accepted; a `meta.source` or an `add_kind` that breaks the rule is refused.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)] // class tests: a test fails by panicking

use serde_json::{Value, json};
use tks_pull::make_doc::{build_document, front_matter};

use crate::add::{AddArgs, KINDS, add};
use crate::client::L1;

fn workspace(tmp: &tempfile::TempDir) -> L1 {
    let tks = tks_sdk::Tks::create(
        tmp.path().join("ws"),
        &tks_sdk::CreateOptions::default(),
        &tks_sdk::OpenOptions::default(),
    )
    .unwrap();
    L1::new(Box::new(tks), "inprocess")
}

/// The metadata of one pulled item of source kind `kind` (invented names, dates 2029-2031).
fn meta(kind: &str, n: usize) -> Value {
    let date = format!("{}-0{}-1{}", 2029 + n % 3, n % 9 + 1, n % 10);
    let key = format!("d18-{kind}-{n}");
    let who = ["Ilka Dravenmoor", "Pascoe Venn", "Riya Halloway", "Tobiah Kerrow"][n % 4];
    let mut m = json!({"kind": kind, "external_key": key, "date": date, "from": who});
    let line = format!("{who} will move the Quarn ledger to the second vault by {date}.");
    match kind {
        "email" => {
            m["subject"] = json!(format!("Quarn ledger move {n}"));
            m["messages"] = json!([{"sender": who, "at": format!("{date}T10:00:00Z"), "text": line}]);
        }
        "ticket" => {
            m["subject"] = json!(format!("QL-{n} ledger move"));
            m["description"] = json!(line);
            m["entries"] = json!([]);
        }
        "slack" => {
            m["subject"] = json!(format!("#vault-{n}"));
            m["messages"] = json!([{"sender": who, "at": format!("{date}T10:00:00Z"), "text": line}]);
        }
        _ => {
            m["subject"] = json!(format!("Vault plan {n}"));
            m["body_text"] = json!(line);
        }
    }
    m
}

/// `add` of the file make-doc writes for `m` (no `--kind`): (kind, doc id, kind source).
fn added(l1: &L1, tmp: &tempfile::TempDir, n: usize, m: &Value) -> Result<(String, String, String), String> {
    let doc = build_document(m, None, None).map_err(|e| e.to_string())?;
    let f = tmp.path().join(format!("d18-{n}.md"));
    std::fs::write(&f, front_matter(&doc["front"]) + doc["text"].as_str().unwrap()).unwrap();
    let r = add(
        l1,
        &AddArgs {
            source: f.display().to_string(),
            ..Default::default()
        },
    )
    .map_err(|e| format!("{e:?}"))?;
    let g = |k: &str| r[k].as_str().unwrap_or_default().to_string();
    Ok((g("kind"), g("doc_id"), g("kind_source")))
}

fn prefix(kind: &str) -> &'static str {
    KINDS.iter().find(|k| k.0 == kind).unwrap().1
}

#[test]
fn class_pulled_document_kind_does_not_depend_on_the_header_word() {
    let tmp = tempfile::tempdir().unwrap();
    let l1 = workspace(&tmp);
    // (source kind, the override key and word, the source's add_kind, the add kind `add` must store)
    let cases: &[(&str, &str, &str, Option<&str>, &str)] = &[
        ("ticket", "header_source", "notes-tool", None, "ticket"),
        ("meeting_summary", "header_source", "bug-desk", None, "meeting"),
        ("slack", "header_source", "design-chat", None, "slack"),
        ("email", "header_source", "task-mail", None, "mail"),
        ("design_doc", "source", "incident-review", None, "design"),
        ("ticket", "source", "minutes", None, "ticket"),
        ("email", "source", "sync-relay", None, "mail"),
        (
            "meeting_summary",
            "header_source",
            "notes-tool",
            Some("meeting"),
            "meeting",
        ),
        ("design_doc", "header_source", "spec-tool", Some("note"), "note"),
        (
            "ticket",
            "header_source",
            "mail-desk",
            Some("transcript"),
            "transcript",
        ),
        // near misses: the default header word of each kind, and override words that are kind words of the same kind
        ("email", "", "", None, "mail"),
        ("ticket", "", "", None, "ticket"),
        ("meeting_summary", "", "", None, "meeting"),
        ("slack", "", "", None, "slack"),
        ("design_doc", "", "", None, "design"),
        ("ticket", "header_source", "ticket", None, "ticket"),
        ("design_doc", "source", "weekly-notes_2", Some("design"), "design"),
    ];
    let mut bad = Vec::new();
    for (n, (kind, key, word, add_kind, want)) in cases.iter().enumerate() {
        let mut m = meta(kind, n);
        if !key.is_empty() {
            m[*key] = json!(word);
        }
        if let Some(a) = add_kind {
            m["add_kind"] = json!(a);
        }
        match added(&l1, &tmp, n, &m) {
            Ok((got, doc_id, ksrc)) => {
                if got != *want
                    || !doc_id.starts_with(&format!("{}-", prefix(want)))
                    || ksrc != "front_matter"
                {
                    bad.push(format!(
                        "{n} {kind} {key}={word} add_kind={add_kind:?}: stored {got} {doc_id} ({ksrc}), want {want}"
                    ));
                }
            }
            Err(e) => bad.push(format!("{n} {kind} {key}={word}: refused {e}")),
        }
    }
    // the word rule of header_source holds for meta.source too, and add_kind is an add kind: a breach is refused, not written
    let refusals: &[(&str, Value)] = &[
        ("source", json!("Weekly Notes")),
        ("source", json!("BUG")),
        ("source", json!(7)),
        ("source", json!("x".repeat(41))),
        ("add_kind", json!("minutes")),
        ("add_kind", json!("meeting_summary")),
        ("add_kind", json!(["note"])),
    ];
    for (i, (k, v)) in refusals.iter().enumerate() {
        let mut m = meta(["ticket", "email", "design_doc"][i % 3], 40 + i);
        m[*k] = v.clone();
        if build_document(&m, None, None).is_ok() {
            bad.push(format!("{k}={v}: accepted"));
        }
    }
    assert!(bad.is_empty(), "D18: {bad:#?}");
}

/// D18: the add kinds make-doc writes and checks are the add kinds `tks add` takes, and each source kind maps to the add kind its
/// `--kind` alias names.
#[test]
fn make_doc_add_kinds_are_the_add_kinds() {
    let mk: Vec<&str> = tks_pull::make_doc::ADD_KINDS.to_vec();
    let ak: Vec<&str> = KINDS.iter().map(|k| k.0).collect();
    assert_eq!(mk, ak, "make-doc ADD_KINDS vs add KINDS");
    for (sk, _, _, _, _) in tks_pull::make_doc::KINDS {
        assert_eq!(
            tks_pull::make_doc::add_kind_of(sk),
            crate::add::add_kind(sk),
            "{sk}"
        );
    }
}
