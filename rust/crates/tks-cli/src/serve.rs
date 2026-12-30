//! `tks serve`: the HTTP RPC server of Level 1 over one workspace; `tks init`: create a workspace.

use crate::flags::Flags;
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use tks_http::{Config, Owner, Server};
use tks_sdk::{CreateOptions, FileClock, OpenOptions, Tks, TksError};
use tks_tasks::PassConfig;

pub const SERVE_USAGE: &str = "usage: tks serve --workspace DIR [--bind ADDR:PORT] [--token-env VAR | --token-file FILE] [--allow-non-loopback]
                 [--read-only] [--passes-config JSON] [--rate-limit-per-minute N] [--no-require-keys] [--log-requests]
                 [--read-timeout-secs N] [--idle-timeout-secs N] [--call-timeout-secs N] [--max-connections N] [--grace-secs N]
                 [--clock-file FILE]   (the last one is for tests: the workspace clock is read from FILE)";

/// The options `serve` and `mcp` share: which workspace, how it opens.
pub const WORKSPACE_VALUED: &[&str] = &["workspace", "passes-config", "clock-file"];
pub const WORKSPACE_SWITCHES: &[&str] = &["read-only", "no-require-keys"];

/// Open the workspace named by `--workspace` the way the flags say.
pub fn open_workspace(f: &Flags, no_keys: bool) -> Result<Tks, String> {
    let root = f.value("workspace").ok_or("--workspace DIR is required")?;
    let mut options = open_options(f)?;
    if no_keys {
        options.require_keys = false;
    }
    Tks::open(root, &options).map_err(|e| format!("cannot open the workspace {root}: {e}"))
}

pub fn open_options(f: &Flags) -> Result<OpenOptions, String> {
    let overrides: Value = match f.value("passes-config") {
        Some(t) => tks_core::json::parse_str(t).map_err(|e| format!("--passes-config is not JSON: {e}"))?,
        None => Value::Object(serde_json::Map::new()),
    };
    if !overrides.is_object() {
        return Err("--passes-config must be a JSON object".into());
    }
    let clock: Option<Arc<dyn tks_workspace::Clock>> = match f.value("clock-file") {
        Some(p) => Some(Arc::new(FileClock::open(p)?)),
        None => None,
    };
    Ok(OpenOptions {
        read_only: f.switch("read-only") || f.switch("readonly"),
        clock,
        passes: PassConfig::from_env(&overrides),
        require_keys: !f.switch("no-require-keys"),
    })
}

/// The bearer token: `--token-file` (mode 0600 required) or the environment variable of `--token-env` (default `TKS_HTTP_TOKEN`;
/// an explicitly named variable that is not set is an error, so a typo cannot start an open server).
fn read_token(f: &Flags) -> Result<Option<String>, String> {
    if let Some(p) = f.value("token-file") {
        use std::os::unix::fs::PermissionsExt;
        let meta = std::fs::metadata(p).map_err(|e| format!("{p}: {}", e.kind()))?;
        if meta.permissions().mode() & 0o077 != 0 {
            return Err(format!(
                "{p}: the token file must not be readable by group or others (chmod 600)"
            ));
        }
        let t = std::fs::read_to_string(p).map_err(|e| format!("{p}: {}", e.kind()))?;
        return Ok(Some(t.trim().to_string()).filter(|t| !t.is_empty()));
    }
    match f.value("token-env") {
        Some(var) => match std::env::var(var) {
            Ok(v) if !v.is_empty() => Ok(Some(v)),
            _ => Err(format!("--token-env {var}: the variable is not set (or empty)")),
        },
        None => Ok(std::env::var("TKS_HTTP_TOKEN").ok().filter(|v| !v.is_empty())),
    }
}

fn secs(f: &Flags, name: &str) -> Result<Option<Duration>, String> {
    Ok(f.number::<u64>(name)?.map(Duration::from_secs))
}

/// The argument parser of `python3 -m tks.http_server` (`rust/tools/gen_cli_spec.py`): its help text is what `-h` prints.
const HTTP_SERVER_SPEC: &str = include_str!(concat!(env!("OUT_DIR"), "/http_server.json"));

pub fn serve(args: &[String]) -> ExitCode {
    // `-h` / `--help`, anywhere: the reference's argparse help on stdout, exit 0 (the Rust-only flags are extensions, SERVE_USAGE)
    if args.iter().any(|a| a == "-h" || a == "--help") {
        let help = tks_core::json::parse_str(HTTP_SERVER_SPEC)
            .ok()
            .and_then(|v| v.get("help").and_then(Value::as_str).map(str::to_string))
            .unwrap_or_default();
        print!("{help}");
        return ExitCode::SUCCESS;
    }
    match run(args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(m) => {
            eprintln!("error: {m}");
            if m.contains("usage") || m.starts_with("unknown flag") || m.starts_with("unexpected") {
                eprintln!("{SERVE_USAGE}");
            }
            ExitCode::from(2)
        }
    }
}

/// The server settings the flags describe, and the per-call deadline of the owner thread.
fn server_config(f: &Flags) -> Result<(Config, Option<Duration>), String> {
    let mut cfg = Config::default();
    if let Some(b) = f.value("bind") {
        cfg.bind = b
            .parse()
            .map_err(|_| format!("--bind {b:?}: expected ADDR:PORT, like 127.0.0.1:8765"))?;
    } else {
        let host = f.value("host").unwrap_or("127.0.0.1");
        let port: u16 = f.number("port")?.unwrap_or(8765);
        let ip: std::net::IpAddr = host
            .parse()
            .map_err(|_| format!("--host {host:?} is not an IP address"))?;
        cfg.bind = std::net::SocketAddr::new(ip, port);
    }
    cfg.token = read_token(f)?;
    cfg.allow_non_loopback = f.switch("allow-non-loopback");
    cfg.log_requests = f.switch("log-requests");
    cfg.rate_limit_per_minute = f.number("rate-limit-per-minute")?.unwrap_or(0);
    if let Some(d) = secs(f, "read-timeout-secs")? {
        cfg.read_timeout = d;
    }
    if let Some(d) = secs(f, "idle-timeout-secs")? {
        cfg.idle_timeout = d;
    }
    if let Some(n) = f.number::<usize>("max-connections")? {
        cfg.max_connections = n.max(1);
    }
    if let Some(d) = secs(f, "grace-secs")? {
        cfg.grace = d;
    }
    let call_timeout = match f.number::<u64>("call-timeout-secs")? {
        Some(0) => None,
        Some(n) => Some(Duration::from_secs(n)),
        None => Some(Duration::from_secs(30)),
    };
    Ok((cfg, call_timeout))
}

/// SIGINT and SIGTERM stop the server gracefully (requests in flight finish).
fn stop_on_signals(handle: tks_http::ShutdownHandle) -> Result<(), String> {
    let stop = Arc::new(AtomicBool::new(false));
    for sig in [signal_hook::consts::SIGINT, signal_hook::consts::SIGTERM] {
        signal_hook::flag::register(sig, Arc::clone(&stop))
            .map_err(|e| format!("signal handler: {}", e.kind()))?;
    }
    std::thread::Builder::new()
        .name("tks-signal".into())
        .spawn(move || {
            while !handle.is_shutting_down() {
                if stop.load(Ordering::SeqCst) {
                    handle.shutdown();
                    return;
                }
                std::thread::sleep(Duration::from_millis(25));
            }
        })
        .map(|_| ())
        .map_err(|e| format!("cannot start the signal watcher: {}", e.kind()))
}

fn run(args: &[String]) -> Result<(), String> {
    let mut valued = vec![
        "bind",
        "host",
        "port",
        "token-env",
        "token-file",
        "rate-limit-per-minute",
        "read-timeout-secs",
        "idle-timeout-secs",
        "call-timeout-secs",
        "max-connections",
        "grace-secs",
    ];
    valued.extend_from_slice(WORKSPACE_VALUED);
    let mut switches = vec!["allow-non-loopback", "log-requests"];
    switches.extend_from_slice(WORKSPACE_SWITCHES);
    let f = Flags::parse(args, &valued, &switches)?;
    let workspace = f
        .value("workspace")
        .ok_or("--workspace DIR is required (usage)")?
        .to_string();
    let (cfg, call_timeout) = server_config(&f)?;
    // the safety checks first: a refused bind must not open (and lock) the workspace
    let auth = if cfg.token.is_some() {
        "bearer auth"
    } else {
        "loopback, no auth"
    };
    if !tks_http::is_loopback(cfg.bind.ip()) {
        if !cfg.allow_non_loopback {
            return Err(tks_http::StartError::NonLoopbackNotAllowed(cfg.bind.ip().to_string()).to_string());
        }
        if cfg.token.is_none() {
            return Err(tks_http::StartError::NonLoopbackNeedsToken(cfg.bind.ip().to_string()).to_string());
        }
    }
    let options = open_options(&f)?;
    let root = PathBuf::from(&workspace);
    let owner = Arc::new(
        Owner::spawn(move || Tks::open(&root, &options), call_timeout)
            .map_err(|e| format!("cannot open the workspace {workspace}: {e}"))?,
    );
    // the reference writes the file for a bind host in {127.0.0.1, ::1, localhost} only
    let cfg_loopback = cfg.bind.ip() == std::net::IpAddr::from([127, 0, 0, 1])
        || cfg.bind.ip() == std::net::IpAddr::from(std::net::Ipv6Addr::LOCALHOST);
    let has_token = cfg.token.is_some();
    let server = Server::bind(cfg, owner.clone()).map_err(|e| e.to_string())?;
    stop_on_signals(server.shutdown_handle())?;
    eprintln!(
        "tks serve: workspace {} on {} ({auth})",
        f.value("workspace").unwrap_or_default(),
        server.url()
    );
    let disc = write_discovery(&f, &server.url(), cfg_loopback, has_token);
    let left = server.run();
    owner.close();
    remove_discovery(disc.as_deref());
    if left > 0 {
        eprintln!("tks serve: {left} connection(s) were still open when the grace period ended");
    }
    Ok(())
}

/// `http_server.DISCOVERY_FILE`: how a CLI of the same user finds this server
const DISCOVERY_FILE: &str = ".tks-server.json";

/// `<workspace out_dir>/.tks-server.json` (mode 600), as `tks.http_server.write_discovery`: the URL, the pid, read-only, the auth kind and
/// WHERE the token is (its file or its environment variable), never the token. Only for a loopback bind; a failure only loses the file.
fn write_discovery(f: &Flags, url: &str, loopback: bool, token: bool) -> Option<PathBuf> {
    use std::io::Write as _;
    use std::os::unix::fs::OpenOptionsExt as _;
    if !loopback {
        return None;
    }
    let root = PathBuf::from(f.value("workspace")?);
    let ws = tks_workspace::Workspace::open(&root, true, None).ok()?;
    let path = ws.out_dir.join(DISCOVERY_FILE);
    let mut body = serde_json::Map::new();
    body.insert("url".into(), Value::from(url));
    body.insert("pid".into(), Value::from(std::process::id()));
    body.insert("read_only".into(), Value::from(f.switch("read-only")));
    body.insert("auth".into(), Value::from(if token { "bearer" } else { "none" }));
    if token {
        if let Some(tf) = f.value("token-file") {
            let abs = std::fs::canonicalize(tf).unwrap_or_else(|_| PathBuf::from(tf));
            body.insert(
                "token_file".into(),
                Value::from(abs.to_string_lossy().to_string()),
            );
        } else {
            body.insert(
                "token_env".into(),
                Value::from(f.value("token-env").unwrap_or("TKS_HTTP_TOKEN")),
            );
        }
    }
    let tmp = path.with_file_name(format!("{DISCOVERY_FILE}.tmp"));
    let mut fh = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(&tmp)
        .ok()?;
    fh.write_all(tks_core::pyjson::dumps(&Value::Object(body)).as_bytes())
        .ok()?;
    std::fs::rename(&tmp, &path).ok()?;
    Some(path)
}

/// Remove the discovery file when it is still this process's.
fn remove_discovery(path: Option<&Path>) {
    let Some(p) = path else { return };
    let mine = std::fs::read_to_string(p)
        .ok()
        .and_then(|t| tks_core::json::parse_str(&t).ok())
        .is_some_and(|v| v.get("pid").and_then(Value::as_u64) == Some(u64::from(std::process::id())));
    if mine {
        let _ = std::fs::remove_file(p);
    }
}

/// The usage of `tks init`.
pub const INIT_USAGE: &str =
    "usage: tks init DIR [--name NAME] [--seed seed.json] [--policies policies.json]";

/// `tks init DIR [--name N] [--seed FILE] [--policies FILE]`: create a workspace (`workspace.json`, `corpus/`, `out/`).
///
/// `--policies FILE` (WP05): the workspace's `policies` object (the SDK's `CreateOptions.policies`). The file is read by the same
/// reader as a stored `policies` block (`WorkspacePolicies::from_value`) and written back by its manifest form, which keeps every
/// key (D07); a value it refuses (D31), a file that is missing or not JSON stops the command (exit 2) before anything is written.
pub fn init(args: &[String]) -> ExitCode {
    let r = (|| -> Result<(), String> {
        let Some((dir, rest)) = args.split_first().filter(|(d, _)| !d.starts_with("--")) else {
            return Err(INIT_USAGE.into());
        };
        let f = Flags::parse(rest, &["name", "seed", "policies"], &[])?;
        let json_file = |p: &str| -> Result<Value, String> {
            let t = std::fs::read_to_string(p).map_err(|e| format!("{p}: {}", e.kind()))?;
            tks_core::json::parse_str(&t).map_err(|e| format!("{p} is not JSON: {e}"))
        };
        let seed = f.value("seed").map(json_file).transpose()?;
        let policies = match f.value("policies") {
            Some(p) => Some(
                tks_workspace::WorkspacePolicies::from_value(Some(&json_file(p)?))
                    .map_err(|e| format!("{p}: {}", e.message))?,
            ),
            None => None,
        };
        let create = CreateOptions {
            name: f.value("name").map(str::to_string),
            seed,
            policies,
        };
        let tks = Tks::create(Path::new(dir), &create, &OpenOptions::default())
            .map_err(|e: TksError| e.to_string())?;
        drop(tks);
        println!("created workspace {dir} (workspace.json, corpus/, out/tks.db)");
        Ok(())
    })();
    match r {
        Ok(()) => ExitCode::SUCCESS,
        Err(m) => {
            eprintln!("error: {m}");
            ExitCode::from(2)
        }
    }
}
