//! Adapter conformance: the protocol client (`tks_pull::adapter::Adapter`) and make-doc against every variant of the fake source
//! adapter of the e2e fixtures (`tests/e2e/fixtures/adapter/fake_adapter.py --variant NAME`; TEST-PLAN.md section C). Each
//! variant changes one thing; the table gives today's verdict for it. Where the safe design of TEST-PLAN C differs from today's
//! code the row says `as_is` with the MISMATCHES row, so the test flips (and the row is edited) when the code is fixed.
//! Needs `python3`; skipped without it.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::many_single_char_names
)] // a test fails by panicking

use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::time::Instant;
use tks_pull::adapter::Adapter;
use tks_pull::make_doc;

const NOW: &str = "2030-03-08T23:30:00Z";

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../tests/e2e/fixtures")
}

fn python() -> bool {
    std::process::Command::new("python3")
        .arg("-c")
        .arg("1")
        .stdin(std::process::Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

fn adapter(variant: &str) -> Adapter {
    let fx = fixtures();
    Adapter::from_config(&json!({
        "type": "command",
        "argv": ["/usr/bin/env", format!("TKS_FIXED_NOW={NOW}"), "python3",
                 fx.join("adapter/fake_adapter.py").to_string_lossy(), "--variant", variant,
                 "--corpus", fx.join("corpus/corpus.json").to_string_lossy()],
        "hello_timeout_seconds": 2, "timeout_seconds": 3}))
    .unwrap()
}

/// What one variant does to a request: `Ok(summary)` or `Err(message)`.
fn run(variant: &str, dir: &Path) -> (String, Result<String, String>) {
    let a = adapter(variant);
    let known = dir.join("known.json");
    std::fs::write(&known, "{}").unwrap();
    let h = match a.hello(dir) {
        Ok(h) => h,
        Err(e) => return ("hello".into(), Err(e.to_string())),
    };
    if let Err(e) = h.caps_for("mail", "email") {
        return ("hello".into(), Err(e.to_string()));
    }
    let l = match a.list("mail", "2030-03-01", None, dir, &known, None, None) {
        Ok(l) => l,
        Err(e) => return ("list".into(), Err(e.to_string())),
    };
    let keys: Vec<&str> = l["candidates"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|c| c["key"].as_str())
        .collect();
    let listed = format!("{} candidates, truncated {}", keys.len(), l["truncated"]);
    let (meta, body) = match a.fetch("mail", "m-002", dir) {
        Ok(x) => x,
        Err(e) => return ("fetch".into(), Err(format!("{e:?}"))),
    };
    let mut meta = meta;
    // D17 (ADP-5): the run checks the document against its source (kind email) before it is written
    if let Err(e) = tks_pull::fetched::check_fetched(&mut meta, "email", &json!({})) {
        return ("fetch".into(), Err(e));
    }
    if let Some(b) = body {
        meta["body_html"] = Value::from(b);
    }
    match make_doc::build_document(&meta, None, None) {
        Ok(d) => {
            let text = d["text"].as_str().unwrap_or("");
            // ADP-2: a mail's top-level body_html is not its body
            let html = if text.contains("This HTML body") {
                "body_html in the text"
            } else {
                "body_html not in the text"
            };
            (
                "fetch".into(),
                Ok(format!("{listed}; document kind {}; {html}", meta["kind"])),
            )
        }
        Err(e) => ("make-doc".into(), Err(e.to_string())),
    }
}

/// `(variant, stage it stops at, verdict)`: `Ok` with a substring of the summary, or `Err` with a substring of the message.
/// `as_is` names the MISMATCHES row where the safe verdict of TEST-PLAN C is a refusal and the code still accepts.
enum V {
    Ok(&'static str),
    Err(&'static str),
    AsIs(&'static str, &'static str),
}

const TABLE: &[(&str, &str, V)] = &[
    (
        "good",
        "fetch",
        V::Ok("6 candidates, truncated false; document kind \"email\""),
    ),
    (
        "malformed_line",
        "list",
        V::Err("adapter protocol: line 2 is not one JSON object"),
    ),
    (
        "non_object_line",
        "list",
        V::Err("adapter protocol: line 2 is not one JSON object"),
    ),
    ("unknown_type", "list", V::Err("unknown type")),
    ("missing_type", "list", V::Err("unknown type None")),
    (
        "non_utf8",
        "list",
        V::Err("adapter protocol: stream did not contain valid UTF-8"),
    ),
    ("wrong_version", "hello", V::Err("speaks \"tks-source/2\"")),
    ("minor_version", "hello", V::Err("speaks \"tks-source/1.1\"")),
    ("no_protocol", "hello", V::Err("speaks \"\"")),
    ("hello_missing_source", "hello", V::Err("does not serve mail")),
    ("hello_wrong_kinds", "hello", V::Err("the source is kind email")),
    (
        "hello_bad_marks",
        "hello",
        V::Err("marks must be window or per_channel"),
    ),
    (
        "hello_twice",
        "hello",
        V::Err("hello must print exactly one message"),
    ),
    ("timeout_hello", "hello", V::Err("timed out after 2 s")),
    ("timeout_list", "list", V::Err("timed out after 3 s")),
    ("timeout_fetch", "fetch", V::Err("timed out after 3 s")),
    ("overflow", "list", V::Err("more than 67108864 bytes")),
    ("exit_nonzero_valid", "list", V::Err("adapter exited 5")),
    ("exit_refused_stderr", "list", V::Err("credentials expired")),
    ("exit_usage", "list", V::Err("adapter protocol:")),
    ("signal", "list", V::Err("adapter exited -1")),
    ("grandchild", "list", V::Err("its output stayed open")),
    (
        "missing_last",
        "list",
        V::Err("\"last\" must be an ISO time or null"),
    ),
    ("null_last", "fetch", V::Ok("6 candidates")),
    // ADP-6: since D44 `secs_of_iso` reads a date only with `-` separators and in range (the rule `to_utc_iso` applies), so a
    // `last` of `2030/03/04 09:00` is a protocol error, as the TEST-PLAN expects
    ("bad_last", "list", V::Err("\"last\" must be an ISO time or null")),
    ("offset_last", "fetch", V::Ok("6 candidates")),
    ("missing_key", "list", V::Err("one-line \"key\"")),
    ("multiline_key", "list", V::Err("one-line \"key\"")),
    (
        "dup_key",
        "fetch",
        V::AsIs("ADP-7 (D16): a duplicate key is listed twice", "7 candidates"),
    ),
    ("missing_summary", "list", V::Err("without a summary")),
    ("two_summaries", "list", V::Err("output after the summary")),
    (
        "candidate_after_summary",
        "list",
        V::Err("output after the summary"),
    ),
    ("log_after_summary", "fetch", V::Ok("6 candidates")),
    ("blank_lines", "fetch", V::Ok("6 candidates")),
    ("no_trailing_newline", "fetch", V::Ok("6 candidates")),
    ("truncated", "fetch", V::Ok("2 candidates, truncated true")),
    (
        "cap_ignores_decided",
        "fetch",
        V::Ok("2 candidates, truncated true"),
    ),
    ("unknown_error_code", "list", V::Err("an unknown code")),
    ("error_code_missing", "list", V::Err("no code")),
    (
        "item_code_on_list",
        "list",
        V::Err("the whole source matches an exclusion"),
    ),
    ("error_then_valid", "list", V::Err("server busy")),
    (
        "wrong_kind",
        "fetch",
        V::Err("meta.kind \"ticket\" is not the source's kind \"email\""),
    ),
    ("external_key_differs", "fetch", V::Ok("document kind \"email\"")),
    (
        "fetch_two_documents",
        "fetch",
        V::Err("fetch must print exactly one message"),
    ),
    (
        "fetch_no_document",
        "fetch",
        V::Err("fetch must print exactly one message"),
    ),
    (
        "fetch_email_body_text",
        "make-doc",
        V::Err("`messages` is required"),
    ),
    (
        "fetch_body_html_mail",
        "fetch",
        V::Ok("body_html not in the text"),
    ),
    (
        "fetch_meta_not_object",
        "fetch",
        V::Err("a document needs a \\\"meta\\\" object"),
    ),
    ("fetch_refused", "fetch", V::Err("Refused(\"server error\")")),
    (
        "fetch_failed",
        "fetch",
        V::Err("Refused(\"unexpected answer from the source\")"),
    ),
    ("fetch_excluded", "fetch", V::Err("Excluded(")),
    (
        "automation_judge",
        "fetch",
        V::Ok("6 candidates, truncated false; document kind \"email\""),
    ),
];

#[test]
fn adapter_conformance_every_variant() {
    if !python() {
        eprintln!("python3 not runnable: adapter conformance skipped");
        return;
    }
    let t = tempfile::tempdir().unwrap();
    // every variant of the fake adapter has a row
    let src = std::fs::read_to_string(fixtures().join("adapter/fake_adapter.py")).unwrap();
    let block = &src[src.find("VARIANTS = {").unwrap()..];
    let block = &block[..block.find("\n}\n").unwrap()];
    let names: Vec<&str> = block
        .lines()
        .filter_map(|l| l.trim().strip_prefix('"')?.split('"').next())
        .collect();
    assert_eq!(names.len(), TABLE.len(), "variants {names:?}");
    let mut out = Vec::new();
    for (v, stage, want) in TABLE {
        assert!(names.contains(v), "{v} is not a variant of fake_adapter.py");
        let start = Instant::now();
        let (got_stage, r) = run(v, t.path());
        let secs = start.elapsed().as_secs_f64();
        let ok = got_stage == *stage
            && match (want, &r) {
                (V::Ok(w) | V::AsIs(_, w), Ok(s)) => s.contains(w),
                (V::Err(w), Err(e)) => e.contains(w),
                _ => false,
            };
        if !ok {
            out.push(format!(
                "{v}: want {stage} {}, got {got_stage} {r:?}",
                match want {
                    V::Ok(w) => format!("Ok({w})"),
                    V::Err(w) => format!("Err({w})"),
                    V::AsIs(row, w) => format!("as-is Ok({w}) [{row}]"),
                }
            ));
        }
        // ADP-11 / ADP-12: refusals come at once, never after a hang
        assert!(secs < 15.0, "{v} took {secs:.1} s");
    }
    assert!(out.is_empty(), "{out:#?}");
}

/// ADP-1: the minimal adapter of `spec/source-adapter.md` ("An adapter in a few lines") works end to end: hello, a listing that
/// leaves out a decided item, and a document make-doc accepts.
#[test]
fn adapter_conformance_doc_example() {
    if !python() {
        eprintln!("python3 not runnable: skipped");
        return;
    }
    let page = std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../spec/source-adapter.md"),
    )
    .unwrap();
    let code = page
        .split("```python\n")
        .nth(1)
        .and_then(|b| b.split("\n```").next())
        .expect("the page's python block");
    let t = tempfile::tempdir().unwrap();
    let script = t.path().join("notes_adapter.py");
    std::fs::write(&script, code).unwrap();
    let a = Adapter::from_config(&json!({"type": "command", "argv": ["python3", script.to_string_lossy()]}))
        .unwrap();
    let h = a.hello(t.path()).unwrap();
    assert!(h.caps_for("notes", "email").is_ok());
    let known = t.path().join("known.json");
    std::fs::write(&known, "{}").unwrap();
    let decided = t.path().join("decided.json");
    std::fs::write(&decided, "{}").unwrap();
    let l = a
        .list(
            "notes",
            "2030-03-01",
            None,
            t.path(),
            &known,
            None,
            Some(&decided),
        )
        .unwrap();
    assert_eq!(l["candidates"][0]["key"], "n-1");
    std::fs::write(&decided, r#"{"n-1": "2030-03-04T09:15:00Z"}"#).unwrap();
    let l = a
        .list(
            "notes",
            "2030-03-01",
            None,
            t.path(),
            &known,
            None,
            Some(&decided),
        )
        .unwrap();
    assert_eq!(
        l["candidates"].as_array().map(Vec::len),
        Some(0),
        "a decided item is left out"
    );
    let (meta, _) = a.fetch("notes", "n-1", t.path()).unwrap();
    let d = make_doc::build_document(&meta, None, None).unwrap();
    assert!(d["text"].as_str().unwrap().contains("Ada will ship the beta."));
}

/// D17 (ADP-13): `--since` is checked before it reaches an adapter, as `--until` is: a date or an ISO time passes, anything else
/// is refused with the value named (`tks daily candidates` runs this check; `class_candidate_listing` runs it through the binary).
#[test]
fn adapter_conformance_since_bad() {
    for ok in [
        "2030-03-01",
        "2030-03-01T08:00:00Z",
        "2031-11-30T23:59:59+02:00",
        "2029-07-04T12:00:00.250Z",
    ] {
        assert!(tks_pull::fetched::check_since(ok).is_ok(), "{ok}");
    }
    // D44: a date or time out of range is refused too (it panicked on 2026-13-45 and accepted 2026-02-30)
    for bad in [
        "yesterday",
        "",
        "03/01/2030",
        "2030-3-1",
        "--config",
        "20300301",
        "2026-13-45",
        "2026-02-30T00:00:00Z",
        "2030-06-15T24:00:00Z",
    ] {
        let e = tks_pull::fetched::check_since(bad).unwrap_err();
        assert!(e.contains(&format!("{bad:?}")), "{bad}: {e}");
    }
}

/// D17 (ADP-5 allowed): a document whose `external_key` differs from the requested key passes the source check; ADP-4: the
/// source's `header_source` / `name_prefix` fill the metadata when it has none and never replace the adapter's own.
#[test]
fn adapter_conformance_external_key_differs() {
    let spec = json!({"header_source": "notes-tool", "name_prefix": "nt"});
    let mut m = json!({"kind": "email", "external_key": "m-002-other"});
    tks_pull::fetched::check_fetched(&mut m, "email", &spec).unwrap();
    assert_eq!(m["external_key"], "m-002-other");
    assert_eq!(m["header_source"], "notes-tool");
    assert_eq!(m["name_prefix"], "nt");
    let mut own =
        json!({"kind": "email", "external_key": "k", "header_source": "own-tool", "name_prefix": "ow"});
    tks_pull::fetched::check_fetched(&mut own, "email", &spec).unwrap();
    assert_eq!(own["header_source"], "own-tool");
    assert_eq!(own["name_prefix"], "ow");
    let mut none = json!({"external_key": "k"});
    assert!(tks_pull::fetched::check_fetched(&mut none, "email", &spec).is_err());
}

/// D47: the `automation` capability. A hello that declares `automation: "judge"` makes the run send `--automation judge` on `list`
/// and `fetch`; the adapter then lists an automated item and sends it as a document with `meta.automated`, and without the flag it
/// keeps dropping it itself (`automated`, exit 7). An adapter that does not declare it gets no flag (the run never sends one it did
/// not ask for). A hello with another `automation` value is refused.
#[test]
fn adapter_conformance_automation_judge() {
    if !python() {
        eprintln!("python3 not runnable: adapter conformance skipped");
        return;
    }
    let fx = fixtures();
    let world = fx.join("../escalation/corpus.json");
    let mk = |variant: &str, judge: bool| {
        let mut a = Adapter::from_config(&json!({
            "type": "command",
            "argv": ["/usr/bin/env", "TKS_FIXED_NOW=2030-04-04T23:30:00Z", "python3",
                     fx.join("adapter/fake_adapter.py").to_string_lossy(), "--variant", variant,
                     "--corpus", world.to_string_lossy()],
            "hello_timeout_seconds": 5, "timeout_seconds": 10}))
        .unwrap();
        a.judge_automation = judge;
        a
    };
    let t = tempfile::tempdir().unwrap();
    let known = t.path().join("known.json");
    std::fs::write(&known, "{}").unwrap();
    // the capability is declared by the variant only
    let judge = mk("automation_judge", false).hello(t.path()).unwrap();
    assert!(judge.caps_for("tickets", "ticket").unwrap().automation_judge);
    let good = mk("good", false).hello(t.path()).unwrap();
    assert!(!good.caps_for("tickets", "ticket").unwrap().automation_judge);
    // without the flag: the ticket is the adapter's own `automated` drop, the bot's message is left out of the listing
    let e = mk("automation_judge", false)
        .fetch("tickets", "QT-40417", t.path())
        .unwrap_err();
    assert!(matches!(e, tks_pull::fetch::FetchError::Automated(_)), "{e:?}");
    let l = mk("automation_judge", false)
        .list("chat", "2030-03-31T00:00:00Z", None, t.path(), &known, None, None)
        .unwrap();
    assert_eq!(l["candidates"].as_array().map(Vec::len), Some(0), "{l}");
    assert_eq!(l["dropped"]["automated_sender"], 2, "{l}");
    // with the flag: listed and sent as documents with their facts
    let l = mk("automation_judge", true)
        .list("chat", "2030-03-31T00:00:00Z", None, t.path(), &known, None, None)
        .unwrap();
    assert_eq!(l["candidates"].as_array().map(Vec::len), Some(2), "{l}");
    let (meta, _) = mk("automation_judge", true)
        .fetch("tickets", "QT-40417", t.path())
        .unwrap();
    assert_eq!(meta["automated"], true);
    assert_eq!(meta["created_at"], "2030-04-01T17:00:00Z");
    let f = tks_pull::automation::facts_of(&meta);
    let owner = tks_pull::automation::Owner::from_config(&json!({"owner_names": ["Nell Ashby"]}));
    assert!(matches!(
        tks_pull::automation::judge(&f, &owner),
        tks_pull::automation::Verdict::Keep(_)
    ));
    // a hello with another value refuses
    let bad = Adapter::from_config(&json!({"type": "command", "argv": ["python3", "-c",
        "import json; print(json.dumps({'type': 'hello', 'protocol': 'tks-source/1', 'sources': [{'name': 'mail', 'kinds': ['email'], 'automation': 'drop'}]}))"]}))
    .unwrap();
    let e = bad.hello(t.path()).unwrap_err().to_string();
    assert!(e.contains("automation must be"), "{e}");
}
