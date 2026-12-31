//! docs-cli DC-3: `tks agent add --kind` took the add kinds (meeting, transcript, mail, ticket, design, note, slack) only, while
//! `pull_sources.json` and the adapter spec name the same kinds `email`, `meeting_summary`, `design_doc` (spec/source-adapter.md,
//! docs/document-format.md section 3): `--kind design_doc` was refused. The class
//! `class_add_kind_takes_the_source_kind_names`: every source-kind name is an alias of its add kind, so `add FILE --kind <alias>`
//! stores exactly what `--kind <add kind>` stores (kind, doc-id prefix, fidelity, `kind_source` "argument"), whatever the document
//! says about itself (mail headers, a `Source:` line of another kind, a meeting word in the title) and whatever its date. Near
//! misses: other spellings (`design-doc`, `Design_Doc`, `emails`, `meeting summary`, `chat`, `doc`, an empty kind) are refused, and
//! the refusal lists the add kinds and the source-kind names both.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)] // class tests: a test fails by panicking

use crate::add::{AddArgs, KIND_ALIASES, KINDS, add, add_kind, kind_error};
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

/// Documents whose own text points at some other kind than the one `--kind` names.
const DOCS: [&str; 5] = [
    "From: Ilka Dravenmoor <ilka@example.com>\nSubject: Sluice gate redesign\nDate: 2030-02-14\n\nThe gate moves to a two-stage seal.\n",
    "Source: ticket\nSubject: Quarn ledger sync\n\nPascoe Venn will shard the ledger by 2029-12-01.\n",
    "# Weekly sync minutes\n\nRiya Halloway owns the Halden cache.\n",
    "Source: meeting-summary\nSubject: Vault rotation\nDate: 2031-01-09\n\nKeys rotate every 30 days.\n",
    "Tobiah Kerrow: the Oriel intake form ships on 2030-06-30.\nMireille Asante: agreed.\n",
];

/// `add FILE --kind K` through the `tks agent` parser: (doc id, kind, fidelity, kind source).
fn added(
    l1: &L1,
    tmp: &tempfile::TempDir,
    kind: &str,
    n: usize,
    text: &str,
) -> (String, String, String, String) {
    let f = tmp.path().join(format!("doc-{kind}-{n}.md"));
    std::fs::write(&f, text).unwrap();
    let argv: Vec<String> = ["add", &f.display().to_string(), "--kind", kind]
        .iter()
        .map(ToString::to_string)
        .collect();
    let a = crate::cli::parse(&argv).unwrap();
    let r = add(
        l1,
        &AddArgs {
            source: a.positional[0].clone(),
            kind: a.kind.clone(),
            date: Some(format!("{}-0{}-1{}", 2029 + n % 3, n % 9 + 1, n % 10)),
            external_key: Some(format!("dc3-{kind}-{n}")),
            ..Default::default()
        },
    )
    .unwrap();
    let g = |k: &str| r[k].as_str().unwrap_or_default().to_string();
    (g("doc_id"), g("kind"), g("fidelity"), g("kind_source"))
}

#[test]
fn class_add_kind_takes_the_source_kind_names() {
    assert_eq!(
        KIND_ALIASES,
        [
            ("email", "mail"),
            ("meeting_summary", "meeting"),
            ("design_doc", "design")
        ]
    );
    let tmp = tempfile::tempdir().unwrap();
    let l1 = workspace(&tmp);
    for (alias, kind) in KIND_ALIASES {
        let prefix = KINDS.iter().find(|k| k.0 == kind).unwrap().1;
        for (n, text) in DOCS.iter().enumerate() {
            let (a_id, a_kind, a_fid, a_src) = added(&l1, &tmp, alias, n, text);
            let (k_id, k_kind, k_fid, k_src) = added(&l1, &tmp, kind, n, text);
            assert_eq!(a_kind, kind, "--kind {alias}, doc {n}");
            assert_eq!(
                (&a_kind, &a_fid, &a_src),
                (&k_kind, &k_fid, &k_src),
                "--kind {alias} == --kind {kind}, doc {n}"
            );
            assert_eq!(a_src, "argument");
            assert!(
                a_id.starts_with(&format!("{prefix}-")) && k_id.starts_with(&format!("{prefix}-")),
                "{alias} {n}: {a_id} / {k_id}"
            );
        }
    }
    // every add kind is still taken as itself
    for (kind, _, _) in KINDS {
        assert_eq!(add_kind(kind), Some(kind));
    }
}

#[test]
fn class_add_kind_refuses_other_spellings_and_names_both() {
    let tmp = tempfile::tempdir().unwrap();
    let l1 = workspace(&tmp);
    let f = tmp.path().join("doc.md");
    std::fs::write(&f, DOCS[0]).unwrap();
    for bad in [
        "design-doc",
        "Design_Doc",
        "DESIGN",
        "emails",
        "meeting summary",
        "meeting-summary",
        "chat",
        "doc",
        "",
    ] {
        assert_eq!(add_kind(bad), None, "{bad:?}");
        let e = add(
            &l1,
            &AddArgs {
                source: f.display().to_string(),
                kind: Some(bad.to_string()),
                ..Default::default()
            },
        )
        .unwrap_err();
        let crate::pipeline::PipeError::Config(crate::transports::ConfigError(e)) = e else {
            panic!("{bad:?}: {e:?}")
        };
        for (k, _, _) in KINDS {
            assert!(e.contains(k), "{bad:?}: {e}");
        }
        for (alias, kind) in KIND_ALIASES {
            assert!(e.contains(&format!("{alias} = {kind}")), "{bad:?}: {e}");
        }
        assert!(e.contains(&kind_error()), "{bad:?}: {e}");
    }
}
