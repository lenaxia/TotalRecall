//! D20 / WSC-5, WSC-6, WSC-7 (tests/e2e E-FM-1, E-FM-3): a front matter written with a UTF-8 BOM or CRLF line ends was not read
//! (no title, no flags, the `---` lines stayed in the text), and one unknown key (`owner: rowan`, an upper-case `Date:`) silently
//! turned the whole block into text. The class `class_front_matter_survives_bom_crlf_and_reports_unknown_keys`: for every line-end
//! / BOM variant (LF, CRLF, BOM + LF, BOM + CRLF) and every position of one or two unknown keys, the known keys are read, the
//! block is not in the body, and there is exactly one warning per unknown key naming its key and its 1-based line in the file.
//! Through `tks agent add` (in-process) the stored document has the title and flag and no `---` line, and the result lists the
//! warnings. Near misses: a `---` horizontal rule in a body without front matter, a prose block between two rules, a pasted mail
//! header between two rules, and a document with no front matter at all are returned unchanged, without a warning.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)] // class tests: a test fails by panicking

use crate::add::{AddArgs, add};
use crate::client::L1;
use crate::pipeline::{FrontWarning, parse_front_matter, read_front_matter};
use serde_json::{Value, json};

/// (name, BOM prefix, line end)
const ENDS: [(&str, &str, &str); 4] = [
    ("lf", "", "\n"),
    ("crlf", "", "\r\n"),
    ("bom-lf", "\u{feff}", "\n"),
    ("bom-crlf", "\u{feff}", "\r\n"),
];

const UNKNOWN: [(&str, &str); 3] = [
    ("owner", "rowan"),
    ("Date", "2030-03-19"),
    ("reviewer_2", "Mira Solberg"),
];

fn doc(bom: &str, nl: &str, lines: &[String], body: &[&str]) -> String {
    let mut s = format!("{bom}---{nl}");
    for l in lines {
        s.push_str(l);
        s.push_str(nl);
    }
    s.push_str("---");
    s.push_str(nl);
    for l in body {
        s.push_str(l);
        s.push_str(nl);
    }
    s
}

fn known_lines(v: usize) -> Vec<String> {
    vec![
        format!("title: Offsite notes {v}"),
        format!("date: 2030-03-{:02}", 10 + v),
        "flags: draft".to_string(),
    ]
}

#[test]
fn class_front_matter_survives_bom_crlf_and_reports_unknown_keys() {
    let body = [
        "Offsite notes, 2030-03-19.",
        "",
        "Mira Solberg runs the beacon audit dry run on 2030-03-26.",
    ];
    for (name, bom, nl) in ENDS {
        for v in 0..3 {
            // no unknown key: the control
            let fm = read_front_matter(&doc(bom, nl, &known_lines(v), &body));
            assert_eq!(
                fm.meta["title"],
                json!(format!("Offsite notes {v}")),
                "{name} {v}"
            );
            assert_eq!(
                fm.meta["date"],
                json!(format!("2030-03-{:02}", 10 + v)),
                "{name} {v}"
            );
            assert_eq!(fm.meta["flags"], json!(["draft"]), "{name} {v}");
            assert!(fm.warnings.is_empty(), "{name} {v}: {:?}", fm.warnings);
            assert!(
                !fm.body.contains("---") && !fm.body.contains('\u{feff}'),
                "{name} {v}: {:?}",
                fm.body
            );
            assert!(
                fm.body.starts_with("Offsite notes, 2030-03-19."),
                "{name} {v}: {:?}",
                fm.body
            );
            assert_eq!(
                fm.body.replace("\r\n", "\n"),
                body.join("\n") + "\n",
                "{name} {v}"
            );
            // the compatibility wrapper agrees
            let (m2, b2) = parse_front_matter(&doc(bom, nl, &known_lines(v), &body));
            assert_eq!((m2, b2), (fm.meta.clone(), fm.body.clone()), "{name} {v}");

            // one unknown key at each position (first, middle, last), and two at once
            for (uk, uv) in UNKNOWN {
                for pos in 0..=3 {
                    let mut lines = known_lines(v);
                    lines.insert(pos, format!("{uk}: {uv}"));
                    let fm = read_front_matter(&doc(bom, nl, &lines, &body));
                    let tag = format!("{name} v{v} {uk}@{pos}");
                    assert_eq!(fm.meta["title"], json!(format!("Offsite notes {v}")), "{tag}");
                    assert_eq!(fm.meta["flags"], json!(["draft"]), "{tag}");
                    assert!(!fm.meta.contains_key(uk), "{tag}");
                    assert!(
                        !fm.body.contains("---") && !fm.body.contains(uk),
                        "{tag}: {:?}",
                        fm.body
                    );
                    assert_eq!(
                        fm.warnings,
                        vec![FrontWarning {
                            line: pos + 2,
                            key: Some(uk.into()),
                            text: format!("{uk}: {uv}")
                        }],
                        "{tag}"
                    );
                    let msg = fm.warnings[0].message();
                    assert!(
                        msg.contains(&format!("line {}", pos + 2)) && msg.contains(&format!("`{uk}: {uv}`")),
                        "{tag}: {msg}"
                    );
                    assert!(!msg.contains('\n') && !msg.contains('\r'), "{tag}: {msg:?}");
                }
            }
            let mut lines = known_lines(v);
            lines.insert(0, "owner: rowan".into());
            lines.push("Date: 2030-03-19".into());
            let fm = read_front_matter(&doc(bom, nl, &lines, &body));
            let got: Vec<(usize, Option<String>)> =
                fm.warnings.iter().map(|w| (w.line, w.key.clone())).collect();
            assert_eq!(
                got,
                vec![(2, Some("owner".into())), (6, Some("Date".into()))],
                "{name} {v}"
            );
            assert!(
                fm.warnings[1].message().contains("did you mean `date`"),
                "{name} {v}"
            );
            assert_eq!(
                fm.meta["date"],
                json!(format!("2030-03-{:02}", 10 + v)),
                "{name} {v}"
            );
        }
    }
}

#[test]
fn class_front_matter_near_misses_are_unchanged() {
    for (name, bom, nl) in ENDS {
        let j = |ls: &[&str]| format!("{bom}{}{nl}", ls.join(nl));
        let cases = [
            // a horizontal rule in a body without front matter
            j(&[
                "# Beacon audit",
                "",
                "Step one.",
                "",
                "---",
                "",
                "Step two on 2030-03-26.",
                "---",
                "end",
            ]),
            // prose between two rules at the very top
            j(&["---", "This is a note about the audit.", "---", "More text."]),
            // a pasted mail header between two rules: only unknown keys, no known one
            j(&[
                "---",
                "From: Ilka Dravenmoor <ilka@example.com>",
                "Subject: Sluice gate",
                "---",
                "Body text.",
            ]),
            // no front matter at all
            j(&[
                "title: not front matter",
                "flags: draft",
                "",
                "Just text from 2031-01-09.",
            ]),
            // an opening rule never closed
            j(&[
                "---",
                "title: Plan",
                "flags: draft",
                "text without the closing rule",
            ]),
        ];
        for (i, t) in cases.iter().enumerate() {
            let fm = read_front_matter(t);
            assert!(fm.meta.is_empty(), "{name} case {i}: {:?}", fm.meta);
            assert_eq!(&fm.body, t, "{name} case {i}");
            assert!(fm.warnings.is_empty(), "{name} case {i}: {:?}", fm.warnings);
        }
        // a block meant as front matter (a known key) with a line that is not `key: value`: kept as text, reported once
        let t = j(&["---", "title: Plan", "this line has no colon", "---", "Body."]);
        let fm = read_front_matter(&t);
        assert!(fm.meta.is_empty() && fm.body == t, "{name}");
        assert_eq!(fm.warnings.len(), 1, "{name}");
        assert_eq!(
            (fm.warnings[0].line, fm.warnings[0].key.clone()),
            (3, None),
            "{name}"
        );
        assert!(fm.warnings[0].message().contains("line 3"), "{name}");
    }
}

fn workspace(tmp: &tempfile::TempDir) -> L1 {
    let tks = tks_sdk::Tks::create(
        tmp.path().join("ws"),
        &tks_sdk::CreateOptions::default(),
        &tks_sdk::OpenOptions::default(),
    )
    .unwrap();
    L1::new(Box::new(tks), "inprocess")
}

#[test]
fn class_front_matter_add_stores_title_flags_and_reports_the_line() {
    let tmp = tempfile::tempdir().unwrap();
    let l1 = workspace(&tmp);
    let body = [
        "Offsite notes, 2030-03-19.",
        "",
        "Mira Solberg runs the beacon audit dry run on 2030-03-26.",
    ];
    for (n, (name, bom, nl)) in ENDS.iter().enumerate() {
        for unknown in [false, true] {
            let mut lines = known_lines(n);
            if unknown {
                lines.insert(1, "owner: rowan".into());
            }
            let f = tmp.path().join(format!("fm-{name}-{unknown}.md"));
            std::fs::write(&f, doc(bom, nl, &lines, &body)).unwrap();
            let r = add(
                &l1,
                &AddArgs {
                    source: f.display().to_string(),
                    kind: Some("note".into()),
                    date: Some("2030-03-18".into()),
                    external_key: Some(format!("fm-{name}-{unknown}")),
                    ..Default::default()
                },
            )
            .unwrap();
            let tag = format!("{name} unknown={unknown}");
            assert_eq!(r["title"], json!(format!("Offsite notes {n}")), "{tag}");
            assert_eq!(r["flags"], json!(["draft"]), "{tag}");
            let w: Vec<String> = r["warnings"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|x| x.as_str().unwrap().to_string())
                .collect();
            if unknown {
                assert_eq!(w.len(), 1, "{tag}: {w:?}");
                assert!(
                    w[0].contains("line 3") && w[0].contains("owner: rowan"),
                    "{tag}: {w:?}"
                );
            } else {
                assert!(w.is_empty(), "{tag}: {w:?}");
            }
            let d = l1
                .call(
                    "documents.get",
                    &json!({"doc_id": r["doc_id"], "include_text": true}),
                )
                .unwrap();
            let text = d["document"]["text"]
                .as_str()
                .or_else(|| d["text"].as_str())
                .unwrap_or_default()
                .to_string();
            assert!(text.starts_with("Offsite notes, 2030-03-19."), "{tag}: {text:?}");
            assert!(
                !text.lines().any(|l| l.trim() == "---") && !text.contains("owner"),
                "{tag}: {text:?}"
            );
            assert_eq!(
                d["document"]["title"],
                Value::from(format!("Offsite notes {n}")),
                "{tag}"
            );
        }
    }
}

/// `tks agent ingest` reads the same front matter as `add` (BOM, CRLF, unknown key reported in the item and the log) and takes
/// the same date (WSC-11: `--date` first, then the front matter); without `--date` the front matter date is used.
#[test]
fn class_front_matter_ingest_agrees_with_add() {
    use crate::pipeline::Pipeline;
    use crate::runlog::ProgressLog;
    let tmp = tempfile::tempdir().unwrap();
    let l1 = workspace(&tmp);
    let body = [
        "Vendor notes: Pellworth sends the renewal quote by 2030-03-29.",
        "",
        "Rowan Ilves agreed.",
    ];
    for (n, (name, bom, nl)) in ENDS.iter().enumerate() {
        for explicit in [Some("2030-03-18"), None] {
            let mut lines = known_lines(n);
            lines.insert(2, "owner: rowan".into());
            let f = tmp.path().join(format!("in-{name}-{}.md", explicit.is_some()));
            std::fs::write(&f, doc(bom, nl, &lines, &body)).unwrap();
            let log_path = tmp
                .path()
                .join(format!("log-{name}-{}.jsonl", explicit.is_some()));
            let log = ProgressLog::new(Some(log_path.clone()), None, false);
            let pipe = Pipeline::new(
                &l1,
                tmp.path().join(format!("state-{name}-{}", explicit.is_some())),
                &serde_json::Map::new(),
                &log,
            );
            let r = pipe
                .ingest(&[f.display().to_string()], None, explicit, &[], None)
                .unwrap();
            let tag = format!("{name} {explicit:?}");
            let item = &r["items"][0];
            assert_eq!(item["flags"], json!(["draft"]), "{tag}: {r}");
            let want = explicit.map_or_else(|| format!("2030-03-{:02}", 10 + n), str::to_string);
            assert_eq!(item["date"], json!(want), "{tag}");
            assert_eq!(
                item["date_source"],
                json!(if explicit.is_some() {
                    "argument"
                } else {
                    "front_matter"
                }),
                "{tag}"
            );
            let w = item["warnings"].as_array().unwrap();
            assert_eq!(w.len(), 1, "{tag}");
            assert!(
                w[0].as_str().unwrap().contains("line 4") && w[0].as_str().unwrap().contains("owner: rowan"),
                "{tag}"
            );
            let logged = std::fs::read_to_string(&log_path).unwrap();
            assert!(
                logged.contains("\"warning\"") && logged.contains("owner: rowan"),
                "{tag}: {logged}"
            );
            let d = l1
                .call(
                    "documents.get",
                    &json!({"doc_id": item["doc_id"], "include_text": true}),
                )
                .unwrap();
            let text = d["document"]["text"]
                .as_str()
                .or_else(|| d["text"].as_str())
                .unwrap_or_default()
                .to_string();
            assert!(
                text.starts_with("Vendor notes:") && !text.contains("---"),
                "{tag}: {text:?}"
            );
            assert_eq!(
                d["document"]["title"],
                Value::from(format!("Offsite notes {n}")),
                "{tag}"
            );
        }
    }
}
