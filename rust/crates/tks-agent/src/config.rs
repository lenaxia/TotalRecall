//! `tks_agent/config.py`: one TOML (or JSON) file, `${ENV}` expansion for secrets, a 0600 check, strict keys, no ambient default for
//! a model.

use serde_json::{Map, Value, json};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use tks_core::CollectBTree;
use tks_pull::pyjson::{py_str, truthy};
use tks_pull::pyrx::Regex;

use crate::client::L1;
use crate::transports::{self, ConfigError, ModelTransport};

pub const BUDGET_KEYS: [&str; 4] = ["max_steps", "max_chars", "max_tokens", "max_wall_seconds"];
const TOP_KEYS: [&str; 10] = [
    "budget",
    "client",
    "daily",
    "defaults",
    "drain",
    "passes",
    "safety",
    "state_dir",
    "transport",
    "workspace",
];
const SAFETY_KEYS: [&str; 3] = ["allow_hr", "blocked_flags", "debug_dir"];
const CLIENT_KEYS: [&str; 4] = ["mode", "url", "token_env", "timeout_seconds"];
const DEFAULTS_KEYS: [&str; 2] = ["fidelity", "flags"];
static VAR: LazyLock<Regex> =
    LazyLock::new(|| Regex::constant(r"\$\{([A-Za-z_][A-Za-z0-9_]*)(?::-([^}]*))?\}", 0));

/// `DRAIN_DEFAULTS` (insertion order is the reference's).
#[must_use]
pub fn drain_defaults() -> Map<String, Value> {
    let mut m = Map::new();
    for (k, v) in [
        ("workers", json!(1)),
        ("lease_seconds", json!(900)),
        ("max_item_tries", json!(3)),
        ("backoff_base_seconds", json!(2.0)),
        ("backoff_max_seconds", json!(60.0)),
        ("poll_seconds", json!(1.0)),
        ("heartbeat", json!(true)),
    ] {
        m.insert(k.into(), v);
    }
    m
}

/// The environment the config sees.
pub type Env = std::collections::BTreeMap<String, String>;

/// The process environment.
#[must_use]
pub fn process_env() -> Env {
    std::env::vars().collect_btree()
}

/// `expand_env`: `${NAME}` / `${NAME:-default}` in every string.
pub fn expand_env(v: &Value, env: &Env, wherep: &str) -> Result<Value, ConfigError> {
    Ok(match v {
        Value::String(s) => {
            let mut err = None;
            let out = VAR.sub_with(s, |t, c| {
                let name = c.text(t, 1).unwrap_or_default();
                if let Some(val) = env.get(&name).filter(|v| !v.is_empty()) {
                    return val.clone();
                }
                if let Some(d) = c.text(t, 2) {
                    return d;
                }
                err.get_or_insert_with(|| {
                    ConfigError(format!(
                        "{}: the environment variable {name} is not set (it is referenced as ${{{name}}})",
                        if wherep.is_empty() { "the config" } else { wherep }
                    ))
                });
                String::new()
            });
            if let Some(e) = err {
                return Err(e);
            }
            Value::String(out)
        }
        Value::Array(a) => Value::Array(
            a.iter()
                .map(|x| expand_env(x, env, wherep))
                .collect::<Result<_, _>>()?,
        ),
        Value::Object(m) => {
            let mut o = Map::new();
            for (k, x) in m {
                let w = if wherep.is_empty() {
                    k.clone()
                } else {
                    format!("{wherep}.{k}")
                };
                o.insert(k.clone(), expand_env(x, env, &w)?);
            }
            Value::Object(o)
        }
        other => other.clone(),
    })
}

/// The config file must not be readable by group or others.
pub fn check_private(path: &Path) -> Result<(), ConfigError> {
    use std::os::unix::fs::PermissionsExt;
    let mode = std::fs::metadata(path)
        .map_err(|e| ConfigError(format!("{}: {e}", path.display())))?
        .permissions()
        .mode()
        & 0o7777;
    if mode & 0o077 != 0 {
        return Err(ConfigError(format!(
            "{} is readable by group or others (mode {mode:04o}); it may name secrets and endpoints: run `chmod 600 {}`",
            path.display(),
            path.display()
        )));
    }
    Ok(())
}

pub use tks_backup::expand_user;

/// The loaded configuration.
#[derive(Debug, Clone)]
pub struct AgentConfig {
    pub path: Option<PathBuf>,
    pub workspace: Option<PathBuf>,
    pub state_dir: Option<PathBuf>,
    pub client: Map<String, Value>,
    pub transport: Option<Map<String, Value>>,
    pub drain: Map<String, Value>,
    pub budget: Map<String, Value>,
    pub passes: Map<String, Value>,
    pub safety: Map<String, Value>,
    pub defaults: Map<String, Value>,
    pub env: Env,
    /// tests: the clock of the in-process Level 1 is read from this file (`tks agent --clock-file`)
    pub clock_file: Option<PathBuf>,
}

impl AgentConfig {
    fn new(env: Env) -> Self {
        let obj = |v: Value| v.as_object().cloned().unwrap_or_default();
        Self {
            path: None,
            workspace: None,
            state_dir: None,
            client: obj(json!({"mode": "inprocess"})),
            transport: None,
            drain: drain_defaults(),
            budget: Map::new(),
            passes: Map::new(),
            safety: obj(json!({"allow_hr": false, "debug_dir": "", "blocked_flags": []})),
            defaults: obj(json!({"fidelity": "STT_SUMMARY", "flags": []})),
            env,
            clock_file: None,
        }
    }

    /// The directory of the config file (relative paths of a transport are resolved from it), else the current directory.
    #[must_use]
    pub fn base_dir(&self) -> PathBuf {
        self.path
            .as_ref()
            .and_then(|p| p.parent().map(Path::to_path_buf))
            .unwrap_or_else(|| std::env::current_dir().unwrap_or_default())
    }

    #[must_use]
    pub fn resolved_state_dir(&self) -> PathBuf {
        if let Some(s) = &self.state_dir {
            return s.clone();
        }
        if let Some(w) = &self.workspace {
            return w.join(".tks-agent");
        }
        let base = self
            .env
            .get("XDG_STATE_HOME")
            .filter(|v| !v.is_empty())
            .map_or_else(|| expand_user("~/.local/state"), PathBuf::from);
        base.join("tks-agent")
    }

    /// The Level-1 handle of `[client]`.
    pub fn make_client(&self) -> Result<L1, ConfigError> {
        let mode = self
            .client
            .get("mode")
            .map_or_else(|| "inprocess".to_string(), py_str);
        if mode == "http" {
            let url = self
                .client
                .get("url")
                .filter(|v| truthy(v))
                .map(py_str)
                .ok_or_else(|| ConfigError("client.mode = 'http' needs client.url".into()))?;
            let mut c =
                tks_sdk::Client::new(&url).map_err(|e| ConfigError(format!("client.url: {}", e.message)))?;
            if let Some(te) = self.client.get("token_env").filter(|v| truthy(v)).map(py_str) {
                let tok =
                    self.env.get(&te).filter(|v| !v.is_empty()).ok_or_else(|| {
                        ConfigError(format!("client.token_env names {te}, which is not set"))
                    })?;
                c = c.with_token(tok.clone());
            }
            let secs = self
                .client
                .get("timeout_seconds")
                .and_then(Value::as_f64)
                .unwrap_or(120.0);
            c = c.with_timeout(std::time::Duration::from_secs_f64(secs.max(0.001)));
            return Ok(L1::new(Box::new(c), "http"));
        }
        if mode != "inprocess" {
            return Err(ConfigError("client.mode must be inprocess or http".into()));
        }
        let ws = self.workspace.as_ref().ok_or_else(|| {
            ConfigError("no workspace: set `workspace = \"...\"` in the config or pass --workspace".into())
        })?;
        refuse_beside_a_server(ws)?;
        let mut opts = tks_sdk::OpenOptions::default();
        if let Some(cf) = &self.clock_file {
            let c = tks_sdk::FileClock::open(cf.clone()).map_err(ConfigError)?;
            opts.clock = Some(std::sync::Arc::new(c));
        }
        let tks = tks_sdk::Tks::open(ws, &opts).map_err(|e| {
            ConfigError(format!(
                "the workspace {} does not open: {}: {}",
                ws.display(),
                e.code,
                e.message
            ))
        })?;
        // the reference's `InProcessClient`: `PassConfig.of(ws.policies.passes, **passes)` when `[passes]` is given, else no config (the
        // work-item operations then use the workspace policy); no `TKS_PASSES_*` environment
        if !self.passes.is_empty() {
            let over = Value::Object(self.passes.clone());
            tks.with_dispatcher(|d| {
                d.passes_cfg = tks_tasks::PassConfig::default()
                    .with_overrides(&over)
                    .with_policy(&d.tks.ws.policies.passes);
            })
            .map_err(|e| {
                ConfigError(format!(
                    "the workspace {} does not open: {}: {}",
                    ws.display(),
                    e.code,
                    e.message
                ))
            })?;
        }
        Ok(L1::new(Box::new(tks), "inprocess"))
    }

    pub fn make_transport(&self) -> Result<Box<dyn ModelTransport>, ConfigError> {
        transports::build_transport(self.transport.as_ref(), &self.base_dir())
    }

    #[must_use]
    pub fn has_transport(&self) -> bool {
        self.transport
            .as_ref()
            .is_some_and(|t| t.get("type").is_some_and(truthy))
    }
}

fn unknown(
    section: &str,
    m: &Map<String, Value>,
    allowed: &[&str],
    list_allowed: bool,
) -> Result<(), ConfigError> {
    let mut bad: Vec<&str> = m
        .keys()
        .map(String::as_str)
        .filter(|k| !allowed.contains(k))
        .collect();
    bad.sort_unstable();
    if bad.is_empty() {
        return Ok(());
    }
    let mut msg = format!("{section}: unknown key(s) {}", bad.join(", "));
    if list_allowed {
        msg.push_str(&format!(" (allowed: {})", allowed.join(", ")));
    }
    Err(ConfigError(msg))
}

/// `v` against the config's directory, with `.` components dropped (CX-1: `workspace = "."` printed `<ws>/./.tks-agent`); `..` is kept,
/// since it may cross a symlink.
fn rel(base: &Path, v: &str) -> PathBuf {
    let p = expand_user(v);
    let joined = if p.is_absolute() { p } else { base.join(p) };
    joined
        .components()
        .filter(|c| !matches!(c, std::path::Component::CurDir))
        .collect()
}

/// `load_config(path, env, workspace, overrides)`.
pub fn load_config(
    path: Option<&str>,
    env: Env,
    workspace: Option<&str>,
    overrides: &[(&str, &str, Value)],
) -> Result<AgentConfig, ConfigError> {
    let mut cand = path
        .map(str::to_string)
        .filter(|s| !s.is_empty())
        .or_else(|| env.get("TKS_AGENT_CONFIG").filter(|s| !s.is_empty()).cloned());
    if cand.is_none()
        && let Some(w) = workspace
        && expand_user(w).join("tks-agent.toml").exists()
    {
        cand = Some(
            expand_user(w)
                .join("tks-agent.toml")
                .to_string_lossy()
                .to_string(),
        );
    }
    let mut raw = Map::new();
    let mut cfgpath = None;
    if let Some(c) = cand {
        let p = expand_user(&c);
        if !p.is_file() {
            return Err(ConfigError(format!("config file {} does not exist", p.display())));
        }
        check_private(&p)?;
        let text = std::fs::read_to_string(&p).map_err(|e| ConfigError(format!("{}: {e}", p.display())))?;
        let json = p.extension().is_some_and(|e| e == "json");
        let parsed = if json {
            tks_core::json::parse_str(&text).map_err(|e| e.to_string())
        } else {
            tks_pull::toml::loads(&text).map_err(|e| e.0)
        };
        match parsed {
            Ok(Value::Object(m)) => raw = m,
            Ok(_) => return Err(ConfigError(format!("{}: not a table", p.display()))),
            Err(e) => {
                return Err(ConfigError(format!(
                    "{}: not valid {} ({e})",
                    p.display(),
                    if json { "JSON" } else { "TOML" }
                )));
            }
        }
        cfgpath = Some(p);
    }
    let mut bad: Vec<&str> = raw
        .keys()
        .map(String::as_str)
        .filter(|k| !TOP_KEYS.contains(k))
        .collect();
    bad.sort_unstable();
    if !bad.is_empty() {
        return Err(ConfigError(format!(
            "{}: unknown key(s) {} (allowed: {})",
            cfgpath
                .as_ref()
                .map_or_else(|| "None".to_string(), |p| p.display().to_string()),
            bad.join(", "),
            TOP_KEYS.join(", ")
        )));
    }
    let Value::Object(raw) = expand_env(&Value::Object(raw), &env, "")? else {
        return Err(ConfigError("config".into()));
    };
    let mut cfg = AgentConfig::new(env);
    let base = cfgpath
        .as_ref()
        .and_then(|p| p.parent().map(Path::to_path_buf))
        .unwrap_or_else(|| std::env::current_dir().unwrap_or_default());
    cfg.path = cfgpath;
    let ws = workspace
        .map(str::to_string)
        .or_else(|| raw.get("workspace").filter(|v| truthy(v)).map(py_str));
    cfg.workspace = ws.as_deref().map(|w| rel(&base, w));
    cfg.state_dir = raw
        .get("state_dir")
        .filter(|v| truthy(v))
        .map(|v| rel(&base, &py_str(v)));
    // D32: a section that is not a table is refused, as an unknown key is (it was ignored: `client = "http"` meant in-process)
    let mut sections: Vec<&str> = TOP_KEYS
        .iter()
        .copied()
        .filter(|k| !matches!(*k, "workspace" | "state_dir"))
        .filter(|k| raw.get(*k).is_some_and(|v| !v.is_object()))
        .collect();
    sections.sort_unstable();
    if let Some(k) = sections.first() {
        return Err(ConfigError(format!(
            "{}: [{k}] must be a table",
            cfg.path
                .as_ref()
                .map_or_else(|| "None".to_string(), |p| p.display().to_string())
        )));
    }
    let section = |k: &str| raw.get(k).and_then(Value::as_object).cloned();
    if let Some(c) = section("client") {
        unknown("client", &c, &CLIENT_KEYS, false)?;
        let mut m = Map::new();
        m.insert("mode".into(), json!("inprocess"));
        m.extend(c);
        cfg.client = m;
    }
    if let Some(t) = section("transport").filter(|t| !t.is_empty()) {
        cfg.transport = Some(t);
    }
    if let Some(d) = section("drain") {
        let allowed: Vec<String> = drain_defaults().keys().cloned().collect();
        let a: Vec<&str> = allowed.iter().map(String::as_str).collect();
        unknown("drain", &d, &a, true)?;
        let mut m = drain_defaults();
        m.extend(d);
        cfg.drain = m;
    }
    if let Some(b) = section("budget") {
        unknown("budget", &b, &BUDGET_KEYS, true)?;
        cfg.budget = b;
    }
    if let Some(p) = section("passes") {
        // D32: the PassConfig field names, each an integer (the workspace policy `poc.passes` takes the same names)
        unknown("passes", &p, &tks_workspace::policies::PASS_CONFIG_NAMES, true)?;
        let mut keys: Vec<&String> = p.keys().collect();
        keys.sort_unstable();
        if let Some(k) = keys.into_iter().find(|k| !p[k.as_str()].is_i64()) {
            return Err(ConfigError(format!("passes: {k} must be an integer")));
        }
        cfg.passes = p;
    }
    if let Some(s) = section("safety") {
        let mut sk = SAFETY_KEYS.to_vec();
        sk.sort_unstable();
        unknown("safety", &s, &sk, true)?;
        cfg.safety.extend(s);
    }
    if let Some(d) = section("defaults") {
        unknown("defaults", &d, &DEFAULTS_KEYS, false)?;
        cfg.defaults.extend(d);
    }
    for (sec, k, v) in overrides {
        if v.is_null() {
            continue;
        }
        let target = match *sec {
            "drain" => &mut cfg.drain,
            "budget" => &mut cfg.budget,
            "safety" => &mut cfg.safety,
            "defaults" => &mut cfg.defaults,
            "client" => &mut cfg.client,
            _ => &mut cfg.passes,
        };
        target.insert((*k).to_string(), v.clone());
    }
    if cfg.drain.get("workers").and_then(Value::as_f64).unwrap_or(1.0) < 1.0 {
        return Err(ConfigError("drain.workers must be >= 1".into()));
    }
    Ok(cfg)
}

/// lock-fix: an in-process client does not hold the workspace lock for its life (its own post-passes, `redo` and the commitment
/// fixes take `ws.lock` per step from this same process, and `tks daily` runs several `tks agent` processes one after another and
/// beside each other, so a lifetime lock would refuse them or itself), but it refuses to write beside a live writable `tks serve` /
/// `tks mcp` (the holder recorded in `out/.workspace.lock`): `WORKSPACE_LOCKED`, naming the server, so the config is switched to
/// `[client] mode = "http"` instead of two processes writing one database.
fn refuse_beside_a_server(ws: &Path) -> Result<(), ConfigError> {
    let Ok(w) = tks_workspace::Workspace::open(ws, true, None) else {
        return Ok(()); // the open below reports it
    };
    let Some(h) = w.lock_holder() else {
        return Ok(());
    };
    Err(ConfigError(format!(
        "WORKSPACE_LOCKED: {} is held by a writable `{}` (pid {}): talk to it with [client] mode = \"http\" (its URL is in {}), or stop it",
        w.lock_path().display(),
        h.get("kind").and_then(Value::as_str).unwrap_or("tks"),
        h.get("pid").and_then(Value::as_u64).unwrap_or(0),
        w.out_dir.join(".tks-server.json").display()
    )))
}
