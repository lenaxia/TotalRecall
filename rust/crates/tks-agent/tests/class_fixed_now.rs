//! `class_one_fixed_now_parser` (GEC-1, debt-pass11 GE1-CLOCK): every reader of `TKS_FIXED_NOW` (the store's clock, the daily's
//! inbox and run stamps in tks-pull, the agent's run log) pins the SAME instant for a well-formed value and pins NOTHING for a
//! malformed one. Before GEC-1, tks-pull parsed it itself (length 20 + `Z`, no `T` or range check) and the run log took any set
//! value as pinned. `TKS_FIXED_NOW` is read once per process, so each value runs in a child process (this test binary, the ignored
//! `child_readers` test).
#![allow(
    clippy::unwrap_used,
    clippy::panic,
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation
)] // a test fails by panicking

use std::process::Command;

fn now() -> i64 {
    i64::try_from(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs(),
    )
    .unwrap()
}

/// The three readers in this process: `store make_doc runlog utc_now_iso`.
#[test]
#[ignore = "run by class_one_fixed_now_parser in a child with TKS_FIXED_NOW set"]
fn child_readers() {
    let store = tks_store::fixed_now().map_or("none".to_string(), |t| t.to_string());
    let pull = tks_pull::make_doc::fixed_now().map_or("none".to_string(), |t| t.to_string());
    let log = tks_agent::runlog::now_secs();
    println!(
        "READERS {store} {pull} {log} {}",
        tks_pull::make_doc::utc_now_iso()
    );
}

fn readers(value: &str) -> (String, String, f64, String) {
    let out = Command::new(std::env::current_exe().unwrap())
        .args(["--ignored", "--exact", "child_readers", "--nocapture"])
        .env("TKS_FIXED_NOW", value)
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&out.stdout).to_string();
    let line = text
        .lines()
        .find_map(|l| l.strip_prefix("READERS "))
        .unwrap_or_else(|| panic!("no READERS line for {value:?}: {text}"));
    let f: Vec<&str> = line.split(' ').collect();
    (
        f[0].to_string(),
        f[1].to_string(),
        f[2].parse().unwrap(),
        f[3].to_string(),
    )
}

#[test]
fn class_one_fixed_now_parser() {
    // well-formed: every reader pins it (a leading or trailing space is trimmed, as the store always did)
    let good = [
        ("2030-06-03T09:00:00Z", "2030-06-03T09:00:00Z"),
        ("2029-01-01T00:00:00Z", "2029-01-01T00:00:00Z"),
        ("2031-12-31T23:59:59Z", "2031-12-31T23:59:59Z"),
        (" 2030-02-28T12:30:05Z", "2030-02-28T12:30:05Z"),
        ("2030-11-15T07:45:00Z\n", "2030-11-15T07:45:00Z"),
        ("2029-07-04T18:00:00Z ", "2029-07-04T18:00:00Z"),
    ];
    // malformed: no reader pins anything (the wall clock everywhere)
    let bad = [
        "2030-06-03 09:00:00Z",
        "2030-13-03T09:00:00Z",
        "2030-06-32T09:00:00Z",
        "2030-06-03T24:00:00Z",
        "2030-06-03T09:61:00Z",
        "2030-06-03T09:00:00z",
        "2030-06-03T09:00:00",
        "2030-06-03",
        "yesterday",
        "",
    ];
    let mut wrong = Vec::new();
    for (v, iso) in good {
        let (store, pull, log, utc) = readers(v);
        let pinned = store.parse::<i64>().ok();
        if pinned.is_none() || pull != store || (log - pinned.unwrap() as f64).abs() > 0.0 || utc != iso {
            wrong.push(format!("{v:?}: store {store} pull {pull} log {log} utc {utc}"));
        }
    }
    for v in bad {
        let t0 = now();
        let (store, pull, log, utc) = readers(v);
        let t1 = now();
        let wall = (t0 - 1) as f64 <= log && log <= (t1 + 1) as f64;
        if store != "none" || pull != "none" || !wall || utc.starts_with("2030") {
            wrong.push(format!("{v:?}: store {store} pull {pull} log {log} utc {utc}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}
