//! R-1 port package (e) adapters: the conformance functions package e ports.
//! Registered FIRST in `adapters::lookup`, so an entry here replaces an M7 adapter of the same function id. Same fixed signature as the
//! other adapter files; only package e edits this file.
//!
//! Level-2 functions of area `livews` (`tks-pull`; `conformance/runner/adapters_livews.py` is the Python reference of each). An input the
//! tool refuses (`MakeDocError` / `StateError`) is the result `{"refused": true}`; a `ValueError` of a date is the error kind
//! `invalid_value`.

use serde_json::{Value, json};
use tks_core::{Fault, FaultKind};
use tks_pull::make_doc::{self as md, PullError};
use tks_pull::{html_to_text, state};

pub type Adapter = fn(&Value) -> Result<Value, Fault>;

/// `(function id, adapter)` of every function of this file.
pub const ADAPTERS: &[(&str, Adapter)] = &[
    ("pull.header_lines", header_lines),
    ("pull.clean_text", clean_text),
    ("pull.one_line", one_line),
    ("pull.local_date", local_date),
    ("pull.cut_quote", cut_quote),
    ("pull.compose_email_thread", compose_email_thread),
    ("pull.compose_ticket", compose_ticket),
    ("pull.hr_screen", hr_screen),
    ("pull.match_excludes", match_excludes),
    ("pull.known_decision", known_decision),
    ("pull.build_document", build_document),
    ("pull.sources", pull_sources),
    ("config.load", config_load),
    ("config.word_line", config_word_line),
    ("html_to_text.convert", html_convert),
    ("pull_state.advance", state_advance),
    ("cli.session", cli_session),
];

#[must_use]
pub fn lookup(function: &str) -> Option<Adapter> {
    ADAPTERS.iter().find(|(f, _)| *f == function).map(|(_, a)| *a)
}

fn req<'a>(i: &'a Value, k: &str) -> Result<&'a Value, Fault> {
    i.get(k)
        .ok_or_else(|| Fault::new(FaultKind::MissingKey, k.to_string()))
}

fn text(i: &Value, k: &str) -> Result<String, Fault> {
    Ok(match req(i, k)? {
        Value::Null => String::new(),
        v => tks_pull::pyjson::py_str(v),
    })
}

fn guard(r: Result<Value, PullError>) -> Result<Value, Fault> {
    match r {
        Ok(v) => Ok(v),
        Err(PullError::Refused(_)) => Ok(json!({"refused": true})),
        Err(PullError::Value(m)) => Err(Fault::invalid_value(m)),
    }
}

fn header_lines(i: &Value) -> Result<Value, Fault> {
    guard(
        md::header_lines(
            &text(i, "source")?,
            &text(i, "doc_id")?,
            &text(i, "subject")?,
            &text(i, "sender")?,
            &text(i, "date")?,
            &[],
        )
        .map(Value::from),
    )
}

fn clean_text(i: &Value) -> Result<Value, Fault> {
    Ok(json!(tks_pull::pystr::clean_text(&text(i, "text")?)))
}

fn one_line(i: &Value) -> Result<Value, Fault> {
    Ok(json!(tks_pull::pystr::one_line(&text(i, "text")?)))
}

fn local_date(i: &Value) -> Result<Value, Fault> {
    let tz = i
        .get("tz")
        .filter(|v| tks_pull::pyjson::truthy(v))
        .map_or_else(|| "America/Los_Angeles".to_string(), tks_pull::pyjson::py_str);
    guard(md::local_date(&text(i, "received_at")?, &tz).map(Value::from))
}

fn cut_quote(i: &Value) -> Result<Value, Fault> {
    Ok(json!(md::cut_quote(&text(i, "text")?)))
}

fn list<'a>(i: &'a Value, k: &str) -> Result<&'a [Value], Fault> {
    req(i, k)?
        .as_array()
        .map(Vec::as_slice)
        .ok_or_else(|| Fault::invalid_type(format!("{k} must be a list")))
}

fn compose_email_thread(i: &Value) -> Result<Value, Fault> {
    Ok(json!(md::compose_email_thread(list(i, "messages")?)))
}

fn compose_ticket(i: &Value) -> Result<Value, Fault> {
    Ok(json!(md::compose_ticket(
        &text(i, "description")?,
        list(i, "entries")?
    )))
}

/// DECISIONS HR-0 / WP2-3: the keyword screen is gone from the product; its 13 cases are quarantined (`retired-by-decision`), so this
/// entry exists only to reach the quarantine (and answers `--run-quarantined` with a refusal).
fn hr_screen(_i: &Value) -> Result<Value, Fault> {
    Err(Fault::new(
        FaultKind::Other,
        "pull.hr_screen is retired (DECISIONS HR-0): no keyword screen",
    ))
}

fn match_excludes(i: &Value) -> Result<Value, Fault> {
    let keys: Vec<String> = list(i, "keys")?.iter().map(tks_pull::pyjson::py_str).collect();
    let (s, t) = (text(i, "subject")?, text(i, "text")?);
    guard(md::parse_excludes(req(i, "rules")?).map(|r| json!(md::match_excludes(&r, &keys, &s, &t))))
}

fn known_decision(i: &Value) -> Result<Value, Fault> {
    Ok(json!(md::known_decision(
        &text(i, "kind")?,
        req(i, "meta")?,
        i.get("entry")
    )))
}

fn build_document(i: &Value) -> Result<Value, Fault> {
    let run = || -> Result<Value, PullError> {
        let rules = match i.get("rules") {
            Some(r) if !r.is_null() => Some(md::parse_excludes(r)?),
            _ => None,
        };
        // HR-0 / WP2-3: an input `keywords` list is not read (there is no screen)
        md::build_document(
            &i["meta"],
            rules.as_ref(),
            i.get("known").filter(|k| !k.is_null()),
        )
    };
    req(i, "meta")?;
    guard(run())
}

/// D19: `pull_sources.json` as the daily run loads it (`sources::sources`): each source's resolved settings, or `{"refused": true}`.
fn pull_sources(i: &Value) -> Result<Value, Fault> {
    let cfg = req(i, "config")?;
    Ok(match tks_pull::sources::sources(cfg) {
        Ok(all) => {
            json!({"sources": all.iter().map(|s| json!({"name": s.name, "kind": s.kind, "add_kind": s.add_kind,
            "day_window": s.day_window, "label": s.label, "pulled": s.pulled, "prefix": s.prefix(),
            "drop_folder": s.is_drop_folder()})).collect::<Vec<_>>()})
        }
        Err(_) => json!({"refused": true}),
    })
}

/// WP17 (D32): one workspace configuration file read by its loader: `{"file": <name>, "text": <contents>}` -> what the loader keeps,
/// or `{"refused": true}` for a file it refuses. `tks-agent.toml` (or `tks-agent.json`) is written to a private temporary file and
/// loaded by `load_config` with the variables of the optional `env` object; its `[daily]` table is read and its transport built, as
/// `tks agent` and `tks daily` do (`transport_refused`).
fn config_load(i: &Value) -> Result<Value, Fault> {
    let file = text(i, "file")?;
    let body = text(i, "text")?;
    let refused = |_| json!({"refused": true});
    Ok(match file.as_str() {
        "alias_guard.json" => tks_registry::alias_guard::parse_config(&body)
            .map_or_else(refused, |m| json!({"config": Value::Object(m)})),
        "entity_anchors.json" => {
            tks_anchors::parse_service_names(&body).map_or_else(refused, |n| json!({"service_names": n}))
        }
        "holidays.json" => tks_dates::anchored::Calendar::from_json(&body).map_or_else(refused, |c| {
            json!({"holidays": c.holidays.iter().map(|h| json!({"name": h.name, "names": h.names, "major": h.major,
                "through": h.through.is_some()})).collect::<Vec<_>>()})
        }),
        "seed.json" => match tks_engine::seed::entities(&body) {
            Ok((e, w)) => json!({"entities": e.iter().map(|(id, t, n, a)| json!([id, t, n, a])).collect::<Vec<_>>(),
                                  "warnings": w.len()}),
            Err(_) => json!({"refused": true}),
        },
        "tks-agent.toml" | "tks-agent.json" => {
            let dir = tempfile::tempdir().map_err(|e| Fault::invalid_value(e.to_string()))?;
            let p = dir.path().join(&file);
            std::fs::write(&p, &body).map_err(|e| Fault::invalid_value(e.to_string()))?;
            let mut perm = std::fs::metadata(&p).map_err(|e| Fault::invalid_value(e.to_string()))?.permissions();
            std::os::unix::fs::PermissionsExt::set_mode(&mut perm, 0o600);
            std::fs::set_permissions(&p, perm).map_err(|e| Fault::invalid_value(e.to_string()))?;
            // `env`: the variables `${NAME}` expands from (none by default)
            let env: tks_agent::config::Env = i
                .get("env")
                .and_then(Value::as_object)
                .into_iter()
                .flatten()
                .map(|(k, v)| (k.clone(), tks_pull::pyjson::py_str(v)))
                .collect();
            // what `tks agent` / `tks daily` do with the file: load it (a refusal there is `refused`), read its `[daily]` table (a
            // TOML file only: the daily reads `tks-agent.toml`), and build its transport: `transport_refused` says whether that step
            // refuses it (an unknown type or key, a fixture file that is absent, an http transport without `allow_network`)
            let daily = |p: &std::path::Path| {
                if std::path::Path::new(&file).extension().is_some_and(|e| e.eq_ignore_ascii_case("toml")) {
                    tks_agent::daily::daily_section(p)
                } else {
                    Ok(serde_json::Map::new())
                }
            };
            match tks_agent::config::load_config(Some(p.to_string_lossy().as_ref()), env, None, &[]) {
                Ok(c) => match daily(&p) {
                    Ok(d) => json!({"passes": Value::Object(c.passes.clone()),
                        "transport": c.transport.as_ref().and_then(|t| t.get("type")).cloned().unwrap_or(Value::Null),
                        "transport_refused": c.has_transport() && c.make_transport().is_err(),
                        "daily": Value::Object(d)}),
                    Err(_) => json!({"refused": true}),
                },
                Err(_) => json!({"refused": true}),
            }
        }
        other => return Err(Fault::invalid_value(format!("config.load: no loader for {other}"))),
    })
}

/// WP17 (D32): the entry of one word-file line (`null`: no entry).
fn config_word_line(i: &Value) -> Result<Value, Fault> {
    Ok(json!(tks_registry::alias_guard::word_of_line(&text(i, "line")?)))
}

fn html_convert(i: &Value) -> Result<Value, Fault> {
    Ok(json!(html_to_text::convert(&text(i, "html")?)))
}

fn state_advance(i: &Value) -> Result<Value, Fault> {
    let seen: Vec<Value> = i
        .get("seen")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let force = i.get("force").is_some_and(tks_pull::pyjson::truthy);
    guard(state::advance(
        req(i, "state")?,
        &text(i, "source")?,
        &text(i, "when")?,
        &seen,
        force,
    ))
}

// ------------------------------------------------------------------------------------------------ cli.session (area `cli`)

const CLI_START: &str = "2026-12-09T09:00:00Z";

/// The `tks` binary the commands run: `$TKS_RS_BIN`, else the `tks` beside this executable.
fn tks_bin() -> std::path::PathBuf {
    std::env::var_os("TKS_RS_BIN").map_or_else(
        || {
            std::env::current_exe()
                .ok()
                .and_then(|p| p.parent().map(|d| d.join("tks")))
                .unwrap_or_else(|| "tks".into())
        },
        std::path::PathBuf::from,
    )
}

/// `{"$doc": key}` -> the document id of the key (`revisions.new_doc_id`); `{"$ref": "<label>.<path>"}` -> a value of a setup result.
fn cli_resolve(v: &Value, labels: &std::collections::HashMap<String, Value>) -> Option<Value> {
    if let Some(k) = v.get("$doc").and_then(Value::as_str) {
        return Some(json!(tks_engine::revisions::new_doc_id(k)));
    }
    if let Some(r) = v.get("$ref").and_then(Value::as_str) {
        let mut parts = r.split('.');
        let mut cur = labels.get(parts.next()?)?.clone();
        for p in parts {
            cur = match cur {
                Value::Array(a) => a.get(p.parse::<usize>().ok()?)?.clone(),
                Value::Object(m) => m.get(p)?.clone(),
                _ => return None,
            };
        }
        return Some(cur);
    }
    Some(v.clone())
}

/// What a `cli.session` command runs: the Rust command line for the reference's launcher, or `None` for a command another package
/// ports (the core CLIs: `tools/tks_ws.py api_cli | clarify | commitments | extract | seed | statedump`, `-m tks.<module>`; package d).
/// A Rust command line and the environment it adds.
type Launch = (Vec<String>, Vec<(String, String)>);

fn cli_argv(argv: &[String], ws: &str, clock: &str) -> Option<Launch> {
    let agent = |rest: &[String], cfg: Option<String>| {
        let mut v = vec!["agent".to_string()];
        match cfg {
            Some(c) => v.extend(["--config".into(), c]),
            None => v.extend(["--workspace".into(), ws.to_string()]),
        }
        v.extend(["--clock-file".into(), clock.to_string()]);
        v.extend(rest.iter().cloned());
        (v, Vec::new())
    };
    match (argv.first().map(String::as_str), argv.get(1).map(String::as_str)) {
        (Some("tks_agent"), _) => Some(agent(&argv[1..], None)),
        (Some("tools/tks_ws.py"), Some("add")) => {
            let cfg = std::path::Path::new(ws).join("tks-agent.toml");
            Some(agent(
                &argv[1..],
                cfg.is_file().then(|| cfg.to_string_lossy().to_string()),
            ))
        }
        (Some("tools/tks_ws.py"), Some("check")) => {
            let mut v = vec!["check".to_string(), "--workspace".into(), ws.to_string()];
            v.extend(argv[2..].iter().cloned());
            Some((v, Vec::new()))
        }
        (Some("tools/tks_ws.py"), Some("passes")) => {
            // the legacy file loop: `tks passes` reads its workspace from the environment, run in the workspace directory
            let mut v = vec!["passes".to_string()];
            v.extend(argv[2..].iter().cloned());
            Some((
                v,
                vec![
                    ("TKS_CORPUS".into(), "corpus".into()),
                    ("TKS_OUT".into(), "out".into()),
                    ("TKS_CLOCK_FILE".into(), clock.to_string()),
                ],
            ))
        }
        _ => crate::adapters_pkg_d::cli_argv_d(argv, ws, clock),
    }
}

/// The workspace, the temporary root and the repository replaced as `adapters_cli._scrub` does, and the search index's cache stamp.
fn cli_scrub(s: &str, ws: &str, tmp: &str) -> String {
    let mut out = s.replace(ws, "<ws>").replace(tmp, "<tmp>");
    if let Some(repo) = repo_root() {
        out = out.replace(&repo, "<repo>");
    }
    let rx = tks_pull::pyrx::Regex::constant(r#""stamp": "[0-9a-f]{16}""#, 0);
    rx.sub(&out, r#""stamp": "<index stamp>""#)
}

/// The repository root: the nearest ancestor of the working directory holding `conformance/cases`.
fn repo_root() -> Option<String> {
    let cwd = std::env::current_dir().ok()?;
    cwd.ancestors()
        .find(|d| d.join("conformance").join("cases").is_dir())
        .map(|d| d.to_string_lossy().to_string())
}

/// The `tks` binary is there (else ONE fault naming it, not every command of every case failing; checked once per process). A binary
/// older than its sources (`rust/crates/*/{src,data}`, `build.rs`, the conformance crate left out) is a warning on stderr, not a fault:
/// mtimes also move on a rebase or a checkout that leaves the content as it was.
fn tks_bin_checked() -> Result<std::path::PathBuf, Fault> {
    static CHECK: std::sync::OnceLock<Result<std::path::PathBuf, String>> = std::sync::OnceLock::new();
    CHECK
        .get_or_init(|| {
            let bin = tks_bin();
            let built = std::fs::metadata(&bin)
                .and_then(|m| m.modified())
                .map_err(|_| format!("tks binary not found at {}", bin.display()))?;
            let crates = repo_root().map(|r| std::path::Path::new(&r).join("rust").join("crates"));
            if let Some(newest) = crates.as_deref().and_then(newest_source)
                && newest.1 > built {
                    eprintln!(
                        "warning: cli.session: the tks binary at {} is older than the sources ({}); if they changed, build it first \
                         (cargo build --release -p tks-cli)",
                        bin.display(),
                        newest.0.display()
                    );
                }
            Ok(bin)
        })
        .clone()
        .map_err(|m| Fault::new(FaultKind::Other, m))
}

/// The newest file under `crates/<crate>/{src,data}` and `crates/<crate>/build.rs` (the conformance crate left out), with its mtime.
fn newest_source(crates: &std::path::Path) -> Option<(std::path::PathBuf, std::time::SystemTime)> {
    fn walk(d: &std::path::Path, best: &mut Option<(std::path::PathBuf, std::time::SystemTime)>) {
        for e in std::fs::read_dir(d).into_iter().flatten().flatten() {
            let p = e.path();
            match e.file_type() {
                Ok(t) if t.is_dir() => walk(&p, best),
                Ok(t) if t.is_file() => {
                    if let Ok(m) = e.metadata().and_then(|m| m.modified())
                        && best.as_ref().is_none_or(|b| m > b.1)
                    {
                        *best = Some((p, m));
                    }
                }
                _ => {}
            }
        }
    }
    let mut best = None;
    for c in std::fs::read_dir(crates).ok()?.flatten() {
        let dir = c.path();
        if dir.file_name().is_some_and(|n| n == "conformance-rs") {
            continue;
        }
        walk(&dir.join("src"), &mut best);
        walk(&dir.join("data"), &mut best);
        let b = dir.join("build.rs");
        if let Ok(m) = std::fs::metadata(&b).and_then(|m| m.modified())
            && best
                .as_ref()
                .is_none_or(|x: &(std::path::PathBuf, std::time::SystemTime)| m > x.1)
        {
            best = Some((b, m));
        }
    }
    best
}

/// `cli.session` `{seed?, policies?, start_time?, setup[l1 calls], commands[{argv, stdin?, files?}]}` -> `{setup_errors, commands[{argv,
/// exit, stdout, stderr}]}`. The workspace is created at `<tmp>/ws` (name `ops`) with the case's fixed clock (a clock file every command reads);
/// the commands run the `tks` binary with no `TKS_*` environment.
#[allow(clippy::too_many_lines)]
fn cli_session(i: &Value) -> Result<Value, Fault> {
    let other = |e: &dyn std::fmt::Display| Fault::new(FaultKind::Other, e.to_string());
    let bin = tks_bin_checked()?;
    let tmpd = crate::scratch::tempdir("tks-conf-cli-").map_err(|e| other(&e))?;
    let tmp = tmpd.path().to_path_buf();
    let root = tmp.join("ws");
    let clock_path = tmp.join("clock");
    std::fs::write(
        &clock_path,
        i.get("start_time").and_then(Value::as_str).unwrap_or(CLI_START),
    )
    .map_err(|e| other(&e))?;
    let mut seed = json!({"persons": {}, "projects": {}, "services": {}, "concepts": {}});
    for (k, v) in i.get("seed").and_then(Value::as_object).into_iter().flatten() {
        seed[k] = v.clone();
    }
    let policies = tks_workspace::WorkspacePolicies::from_value(i.get("policies"))?;
    let start = i.get("start_time").and_then(Value::as_str).unwrap_or(CLI_START);
    let sclock = tks_workspace::SettableClock::at(
        tks_workspace::parse_iso(start).ok_or_else(|| Fault::invalid_value("start_time"))?,
    );
    let opts = tks_sdk::OpenOptions {
        clock: Some(std::sync::Arc::new(sclock.clone())),
        require_keys: false,
        ..tks_sdk::OpenOptions::default()
    };
    let create = tks_sdk::CreateOptions {
        name: Some("ops".into()),
        seed: Some(seed),
        policies: Some(policies),
    };
    let calls: Vec<Value> = i
        .get("setup")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let mut labels = std::collections::HashMap::new();
    let (setup_errors, tmpd_keep) = {
        let tks = tks_sdk::Tks::create(&root, &create, &opts).map_err(|e| other(&e.message))?;
        // the setup runs as an `l1.session` (package d's harness: plain operations, drain, render, the fix ops, advance)
        let sess = crate::adapters_pkg_d::Session {
            tmp: tmpd,
            clock: sclock.clone(),
            tks: std::sync::Arc::new(tks),
        };
        let recs = crate::adapters_pkg_d::run_calls(&sess, &calls)?;
        for (c, r) in calls.iter().zip(&recs) {
            if let (Some(l), Some(v)) = (c.get("as").and_then(Value::as_str), r.get("result")) {
                labels.insert(l.to_string(), v.clone());
            }
        }
        let errors: Vec<Value> = recs.into_iter().filter(|r| r.get("error").is_some()).collect();
        // the commands read the clock where the setup left it (an `advance` moves it)
        std::fs::write(
            &clock_path,
            tks_workspace::iso(tks_workspace::Clock::now_epoch(&sclock)),
        )
        .map_err(|e| other(&e))?;
        (errors, sess.tmp)
    };
    let (ws_s, tmp_s) = (
        root.to_string_lossy().to_string(),
        tmp.to_string_lossy().to_string(),
    );
    let mut out = Vec::new();
    for c in i.get("commands").and_then(Value::as_array).into_iter().flatten() {
        for (name, text) in c.get("files").and_then(Value::as_object).into_iter().flatten() {
            let p = root.join(name);
            if let Some(d) = p.parent() {
                std::fs::create_dir_all(d).map_err(|e| other(&e))?;
            }
            std::fs::write(&p, text.as_str().unwrap_or_default()).map_err(|e| other(&e))?;
        }
        let argv: Vec<String> = c["argv"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|a| cli_resolve(a, &labels).map(|v| tks_pull::pyjson::py_str(&v).replace("{ws}", &ws_s)))
            .collect::<Option<_>>()
            .ok_or_else(|| Fault::invalid_value("unresolved argument"))?;
        let Some((rs_argv, env)) = cli_argv(&argv, &ws_s, &clock_path.to_string_lossy()) else {
            return Err(Fault::new(
                FaultKind::Other,
                format!(
                    "cli.session: {:?} is a core command line (package d)",
                    argv.iter().take(2).collect::<Vec<_>>()
                ),
            ));
        };
        let mut cmd = std::process::Command::new(&bin);
        cmd.args(&rs_argv)
            .current_dir(&root)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped());
        for (k, _) in std::env::vars().filter(|(k, _)| k.starts_with("TKS_")) {
            cmd.env_remove(k);
        }
        cmd.envs(env)
            .env("COLUMNS", "80")
            .env(tks_registry::alias_guard::DICT_ROOT_ENV, crate::dict_root());
        let mut child = cmd.spawn().map_err(|e| other(&e))?;
        if let Some(mut si) = child.stdin.take() {
            use std::io::Write as _;
            let _ = si.write_all(
                c.get("stdin")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .as_bytes(),
            );
        }
        let o = child.wait_with_output().map_err(|e| other(&e))?;
        out.push(json!({"argv": c["argv"], "exit": o.status.code().unwrap_or(1),
                        "stdout": cli_scrub(&String::from_utf8_lossy(&o.stdout), &ws_s, &tmp_s),
                        "stderr": cli_scrub(&String::from_utf8_lossy(&o.stderr), &ws_s, &tmp_s)}));
    }
    drop(tmpd_keep);
    Ok(json!({"setup_errors": setup_errors, "commands": out}))
}
