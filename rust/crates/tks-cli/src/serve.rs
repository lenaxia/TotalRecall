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
                 [--host-lock FILE (or env TKS_HOST_LOCK)] [--clock-file FILE]   (the last one is for tests: the workspace clock is read from FILE)";

/// The options `serve` and `mcp` share: which workspace, how it opens.
pub const WORKSPACE_VALUED: &[&str] = &["workspace", "passes-config", "clock-file", "host-lock"];
pub const WORKSPACE_SWITCHES: &[&str] = &["read-only", "no-require-keys"];

/// The single-writer lock (`<out_dir>/.workspace.lock`, [`tks_workspace::Workspace::lock`]) a WRITABLE `tks serve` / `tks mcp` holds
/// for its whole life, so a second writer on the same workspace is refused at start (lock-fix) instead of both accepting writes. Not
/// waited for: the second process exits at once with a one-line `WORKSPACE_LOCKED: <lock path> ...` message. `--read-only` (or a
/// manifest with `read_only: true`) takes no lock and may run beside a writer. The CLI maintenance commands take the same lock with
/// their own wait (60 / 120 s), so while a writable server runs they fail with `WORKSPACE_LOCKED` instead of writing beside it.
pub fn writer_lock(
    root: &str,
    read_only: bool,
    kind: &str,
) -> Result<Option<tks_workspace::LockGuard>, String> {
    if read_only {
        return Ok(None);
    }
    let ws = tks_workspace::Workspace::open(Path::new(root), false, None)
        .map_err(|e| format!("cannot open the workspace {root}: {e}"))?;
    if ws.read_only {
        return Ok(None);
    }
    match ws.lock(0.0, 0.05) {
        Ok(mut g) => {
            // who holds it, for the refusal of the next writer and for `tks agent` / `tks daily` in process
            g.record_holder(&serde_json::json!({"pid": std::process::id(), "kind": kind}));
            Ok(Some(g))
        }
        Err(e) if e.code == tks_core::ErrorCode::WorkspaceLocked => {
            Err(locked_message(&ws.lock_path(), ws.lock_holder().as_ref()))
        }
        Err(e) => Err(format!("cannot lock the workspace {root}: {e}")),
    }
}

/// The opt-in host lock (singleton): `--host-lock PATH`, else `TKS_HOST_LOCK`; empty means none.
#[must_use]
pub fn host_lock_path(f: &Flags) -> Option<PathBuf> {
    let v = match f.value("host-lock") {
        Some(v) => v.to_string(),
        None => std::env::var("TKS_HOST_LOCK").unwrap_or_default(),
    };
    (!v.trim().is_empty()).then(|| PathBuf::from(v.trim()))
}

/// The host-wide single-writer lock a WRITABLE `tks serve` / `tks mcp` holds for its life beside the workspace lock (singleton),
/// so two writers on DIFFERENT workspaces of one host (two containers bind-mounting the same host file, or a container and a native
/// process) cannot both run. An exclusive, non-blocking `flock` on an EXISTING regular file: never created, so a missing bind mount
/// (or the directory docker makes for a missing `-v` source) fails loudly instead of locking a private file. Released by the kernel
/// when the process dies; the holder record is cleared on drop and by the next holder.
pub struct HostLock {
    file: std::fs::File,
    recorded: bool,
}

impl Drop for HostLock {
    fn drop(&mut self) {
        if self.recorded {
            let _ = self.file.set_len(0);
        }
        let _ = self.file.unlock();
    }
}

/// Take the host lock at `path` for a writable session of `kind` on `workspace`; a busy lock is `HOST_LOCKED: ...`.
pub fn host_lock(path: &Path, kind: &str, workspace: &str) -> Result<HostLock, String> {
    use std::io::{Read as _, Write as _};
    let shown = path.display();
    let meta = std::fs::metadata(path).map_err(|e| {
        format!("--host-lock / TKS_HOST_LOCK {shown}: {} (create it on the host and bind-mount that file; it is never created here)", e.kind())
    })?;
    if !meta.is_file() {
        return Err(format!(
            "--host-lock / TKS_HOST_LOCK {shown}: not a regular file (a directory usually means the host file was missing when the container started)"
        ));
    }
    let (mut file, writable) = match std::fs::OpenOptions::new().read(true).write(true).open(path) {
        Ok(f) => (f, true),
        Err(_) => (
            std::fs::File::open(path).map_err(|e| format!("--host-lock {shown}: {}", e.kind()))?,
            false,
        ),
    };
    match file.try_lock() {
        Ok(()) => {}
        Err(std::fs::TryLockError::WouldBlock) => {
            let mut body = String::new();
            let _ = file.read_to_string(&mut body);
            let who = tks_core::json::parse_str(body.trim()).ok().map_or_else(
                || "another writable TotalRecall on this host".to_string(),
                |h: Value| {
                    let s = |k: &str| h.get(k).and_then(Value::as_str).unwrap_or("?").to_string();
                    format!(
                        "another writable TotalRecall on this host (`{}`, workspace {}, pid {} in its own pid namespace, hostname {})",
                        s("kind"),
                        s("workspace"),
                        h.get("pid").and_then(Value::as_u64).unwrap_or(0),
                        s("hostname")
                    )
                },
            );
            return Err(format!(
                "HOST_LOCKED: {shown} is held by {who}; stop it, or start this one with --read-only"
            ));
        }
        Err(std::fs::TryLockError::Error(e)) => {
            return Err(format!("--host-lock {shown}: cannot lock: {}", e.kind()));
        }
    }
    let mut recorded = false;
    if writable && file.set_len(0).is_ok() {
        let host = std::fs::read_to_string("/proc/sys/kernel/hostname").unwrap_or_default();
        let rec = serde_json::json!({"pid": std::process::id(), "kind": kind, "workspace": workspace, "hostname": host.trim()});
        recorded = file.write_all(tks_core::pyjson::dumps(&rec).as_bytes()).is_ok();
    }
    Ok(HostLock { file, recorded })
}

/// The workspace lock, then (only when that was taken: a writable session) the host lock of `--host-lock` / `TKS_HOST_LOCK`.
/// The workspace lock comes first, so a second writer on the SAME workspace still gets the more specific `WORKSPACE_LOCKED`.
pub fn writer_locks(
    f: &Flags,
    root: &str,
    read_only: bool,
    kind: &str,
) -> Result<(Option<tks_workspace::LockGuard>, Option<HostLock>), String> {
    let ws = writer_lock(root, read_only, kind)?;
    let host = match (&ws, host_lock_path(f)) {
        (Some(_), Some(p)) => Some(host_lock(&p, kind, root)?),
        _ => None,
    };
    Ok((ws, host))
}

/// The one line a refused second writer prints (after `error: `).
#[must_use]
pub fn locked_message(lock: &Path, holder: Option<&Value>) -> String {
    let who = holder.map_or_else(
        || "another writer (a writable `tks serve` or `tks mcp`, or a maintenance command)".to_string(),
        |h| {
            format!(
                "a writable `{}` (pid {})",
                h.get("kind").and_then(Value::as_str).unwrap_or("tks"),
                h.get("pid").and_then(Value::as_u64).unwrap_or(0)
            )
        },
    );
    format!(
        "WORKSPACE_LOCKED: {} is held by {who}; stop it, or start this one with --read-only",
        lock.display()
    )
}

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
    // lock-fix: held until this function returns (after the server stopped and the owner closed the workspace)
    let _writer = writer_locks(&f, &workspace, options.read_only, "tks serve")?;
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
    // a read-only server beside a live writer leaves the writer's file alone (the CLI keeps finding the writer)
    if f.switch("read-only") && live_discovery(&path) {
        return None;
    }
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

/// Does `path` name a server process that is still running (not this one)?
fn live_discovery(path: &Path) -> bool {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|t| tks_core::json::parse_str(&t).ok())
        .and_then(|v| v.get("pid").and_then(Value::as_u64))
        .is_some_and(|pid| {
            pid != u64::from(std::process::id()) && Path::new(&format!("/proc/{pid}")).exists()
        })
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

/// The usage line of `init` (both forms).
pub const INIT_USAGE: &str = "usage: tks --workspace DIR init [--name NAME] [--seed seed.json] [--policies policies.json] [--owner ENTITY_ID]   (or: tks init DIR ...)";

/// `tks --workspace DIR init [...]`: [`init`] with the directory `--workspace` names; a second directory is a usage error.
pub fn init_in(dir: &str, rest: &[String]) -> ExitCode {
    if rest.first().is_some_and(|a| !a.starts_with("--")) {
        eprintln!(
            "error: the workspace is named twice (--workspace {dir} and {}); {INIT_USAGE}",
            rest[0]
        );
        return ExitCode::from(2);
    }
    let mut args = vec![dir.to_string()];
    args.extend_from_slice(rest);
    init(&args)
}

/// `tks init DIR [--name N] [--seed FILE] [--policies FILE] [--owner ID]`: create a workspace (`workspace.json`, `corpus/`, `out/`).
///
/// `--policies FILE` (WP05): the workspace's `policies` object (the SDK's `CreateOptions.policies`). The file is read by the same
/// reader as a stored `policies` block (`WorkspacePolicies::from_value`) and written back by its manifest form, which keeps every
/// key (D07); a value it refuses (D31), a file that is missing or not JSON stops the command (exit 2) before anything is written.
/// `--owner` writes `policies.poc.owner` (the reader `tks asks` answers for when no `--person` is given; an entity id, e.g. one of
/// the seed). With both, `--owner` sets the owner of the file's policies; a file that names a different owner is refused (exit 2).
pub fn init(args: &[String]) -> ExitCode {
    let r = (|| -> Result<(), String> {
        let Some((dir, rest)) = args.split_first().filter(|(d, _)| !d.starts_with("--")) else {
            return Err(INIT_USAGE.into());
        };
        let f = Flags::parse(rest, &["name", "seed", "policies", "owner"], &[])
            .map_err(|e| format!("{e}; {INIT_USAGE}"))?;
        let json_file = |p: &str| -> Result<Value, String> {
            let t = std::fs::read_to_string(p).map_err(|e| format!("{p}: {}", e.kind()))?;
            tks_core::json::parse_str(&t).map_err(|e| format!("{p} is not JSON: {e}"))
        };
        let seed = f.value("seed").map(json_file).transpose()?;
        let from_file = match f.value("policies") {
            Some(p) => Some(
                tks_workspace::WorkspacePolicies::from_value(Some(&json_file(p)?))
                    .map_err(|e| format!("{p}: {}", e.message))?,
            ),
            None => None,
        };
        let policies = match f.value("owner").map(str::trim) {
            Some("") => return Err(format!("--owner needs an entity id; {INIT_USAGE}")),
            Some(o) => {
                // the owner is read only when it is an entity of the registry (`tks_asks::view::owner_of_workspace`)
                let known = seed
                    .as_ref()
                    .and_then(Value::as_object)
                    .is_some_and(|g| g.values().any(|e| e.get(o).is_some()));
                if !known {
                    return Err(format!(
                        "--owner {o}: not an entity of the seed; name yourself in seed.json and pass it with --seed, e.g. \
                         {{\"people\": {{\"{o}\": {{\"type\": \"Person\", \"name\": \"Your Name\", \"aliases\": []}}}}}}"
                    ));
                }
                let mut pol = from_file.unwrap_or_default();
                if let Some(other) = pol.owner.as_deref().filter(|x| *x != o) {
                    return Err(format!(
                        "--owner {o} and the policies file's owner {other} differ; pass one of them"
                    ));
                }
                pol.owner = Some(o.to_string());
                Some(pol)
            }
            None => from_file,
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
        if let Some(o) = f.value("owner") {
            println!("owner: {o} (policies.poc.owner; `tks --workspace {dir} asks` answers for {o})");
        } else {
            println!(
                "no owner: `tks --workspace {dir} asks` needs --person until policies.poc.owner of workspace.json names your entity id \
                 (or create the workspace with --seed seed.json --owner ID)"
            );
        }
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
