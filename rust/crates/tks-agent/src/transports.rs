//! `tks_agent/transports.py`: model access for Level 2, a pluggable [`ModelTransport`]. Nothing is enabled by default.
//!
//! * `command`: a user-configured command, no shell (an argv list); the prompt on stdin, in a 0600 temp file (`{prompt_file}`) or as
//!   the last / `{prompt}` argument; a timeout; a cap on the output; a minimal environment.
//! * `fixture`: replays recorded answers (keys `sha256:<prompt hash>`, `<doc>|<step>`, `<doc>|<kind>`, `<step>`, `<kind>`).
//! * `queue`: writes each prompt to `<dir>/prompts/<id>.json` and waits for `<dir>/answers/<id>.json` (or `.txt`, or `.error`).
//! * `http`: an OpenAI-compatible `POST {base_url}/chat/completions`, refused unless the config says `allow_network = true`.
//!   `http://` (loopback only) is spoken here; `https://` goes through `curl` (this binary carries no TLS stack).
//!
//! `local` (the document text stays on this machine) decides the blocked-flag gate of the drain (HR-0: `possible_hr` is not one). A transport never logs a prompt or
//! an answer; errors name the exit code or the error class, never the content.

use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use std::fmt::Write as _;
use std::io::{Read, Write};
use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::time::{Duration, Instant};
use tks_pull::pyjson::{py_str, truthy};

use crate::answers::strip_ansi;

/// A configuration the user must fix (exit code 2).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfigError(pub String);

impl std::fmt::Display for ConfigError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for ConfigError {}

/// A model call failed. `reason`: `cannot_do` | `too_large` | `error` (it picks the release reason).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TransportError {
    pub message: String,
    pub retryable: bool,
    pub reason: &'static str,
}

impl TransportError {
    #[must_use]
    pub fn new(message: impl Into<String>, retryable: bool, reason: &'static str) -> Self {
        Self {
            message: message.into(),
            retryable,
            reason,
        }
    }
}

impl std::fmt::Display for TransportError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

/// One model request.
#[derive(Debug, Clone, Default)]
pub struct ModelRequest {
    pub prompt: String,
    pub kind: String,
    pub doc_id: String,
    pub work_item_id: String,
    pub step: String,
    pub attempt: i64,
    pub tries: i64,
    pub meta: Map<String, Value>,
}

impl ModelRequest {
    #[must_use]
    pub fn request_id(&self) -> String {
        let base = if self.work_item_id.is_empty() {
            "item"
        } else {
            &self.work_item_id
        };
        let mut id = format!("{base}-n{}", self.attempt);
        if self.tries != 0 {
            id.push_str(&format!("-t{}", self.tries));
        }
        id
    }

    #[must_use]
    pub fn prompt_sha256(&self) -> String {
        tks_pull::make_doc::hex_encode(&Sha256::digest(self.prompt.as_bytes()))
    }
}

/// A model access.
pub trait ModelTransport: Send + Sync {
    fn name(&self) -> String;
    /// the document text stays on this machine
    fn local(&self) -> bool;
    /// The raw answer text. A transport that knows who answered sets `req.meta["answered_by"]`.
    fn complete(&self, req: &mut ModelRequest) -> Result<String, TransportError>;
    fn close(&self) {}
}

/// `run` without a `[transport]` for documents whose model steps are all answered: nothing is ever asked.
#[derive(Debug)]
pub struct NoTransport;

impl ModelTransport for NoTransport {
    fn name(&self) -> String {
        "none".into()
    }
    fn local(&self) -> bool {
        true
    }
    fn complete(&self, _req: &mut ModelRequest) -> Result<String, TransportError> {
        Err(TransportError::new(
            "no model transport is configured",
            false,
            "cannot_do",
        ))
    }
}

// ------------------------------------------------------------------------------------------------ command

const BASE_ENV: [&str; 5] = ["PATH", "LANG", "LC_ALL", "LC_CTYPE", "TERM"];

fn env_for(env_pass: &[String], env_map: &Map<String, Value>) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    let mut set = |k: String, v: String| {
        if let Some(e) = out.iter_mut().find(|(n, _)| *n == k) {
            e.1 = v;
        } else {
            out.push((k, v));
        }
    };
    for k in BASE_ENV {
        if let Ok(v) = std::env::var(k) {
            set(k.to_string(), v);
        }
    }
    for name in env_pass {
        if let Some(prefix) = name.strip_suffix('*') {
            for (k, v) in std::env::vars() {
                if k.starts_with(prefix) {
                    set(k, v);
                }
            }
        } else if let Ok(v) = std::env::var(name) {
            set(name.clone(), v);
        }
    }
    for (k, v) in env_map {
        set(k.clone(), py_str(v));
    }
    out
}

/// The `command` transport.
#[derive(Debug)]
pub struct CommandTransport {
    argv: Vec<String>,
    prompt_via: String,
    timeout: f64,
    max_output: usize,
    max_prompt: usize,
    max_arg: usize,
    env_pass: Vec<String>,
    env_map: Map<String, Value>,
    cwd: Option<PathBuf>,
    local: bool,
}

/// Python's name of an `OSError` subclass for a start failure.
fn os_error_name(e: &std::io::Error) -> &'static str {
    match e.kind() {
        std::io::ErrorKind::PermissionDenied => "PermissionError",
        std::io::ErrorKind::NotFound => "FileNotFoundError",
        _ => "OSError",
    }
}

impl CommandTransport {
    fn from_config(c: &Map<String, Value>) -> Result<Self, ConfigError> {
        let argv = match c.get("argv") {
            Some(Value::Array(a))
                if !a.is_empty() && a.iter().all(|x| x.as_str().is_some_and(|s| !s.is_empty())) =>
            {
                a.iter().map(py_str).collect::<Vec<_>>()
            }
            None => {
                return Err(ConfigError(
                    "transport type 'command': __init__() missing 1 required positional argument: 'argv'"
                        .into(),
                ));
            }
            _ => {
                return Err(ConfigError(
                    "transport.argv must be a non-empty list of strings (no shell is used)".into(),
                ));
            }
        };
        let prompt_via = c.get("prompt_via").map_or_else(|| "stdin".to_string(), py_str);
        if !matches!(prompt_via.as_str(), "stdin" | "file" | "arg") {
            return Err(ConfigError(
                "transport.prompt_via must be stdin, file or arg".into(),
            ));
        }
        if prompt_via == "file" && !argv.iter().any(|a| a.contains("{prompt_file}")) {
            return Err(ConfigError(
                "prompt_via = 'file' needs {prompt_file} in argv".into(),
            ));
        }
        let num = |k: &str, d: f64| c.get(k).and_then(Value::as_f64).unwrap_or(d);
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let int = |k: &str, d: f64| num(k, d).max(0.0) as usize;
        Ok(Self {
            prompt_via,
            timeout: num("timeout_seconds", 600.0),
            max_output: int("max_output_bytes", 2_000_000.0),
            max_prompt: int("max_prompt_chars", 400_000.0),
            max_arg: int("max_arg_chars", 100_000.0),
            env_pass: c
                .get("env_pass")
                .and_then(Value::as_array)
                .map(|a| a.iter().map(py_str).collect())
                .unwrap_or_default(),
            env_map: c
                .get("env")
                .and_then(Value::as_object)
                .cloned()
                .unwrap_or_default(),
            cwd: c
                .get("cwd")
                .filter(|v| truthy(v))
                .map(|v| PathBuf::from(py_str(v))),
            local: c.get("local").is_some_and(truthy),
            argv,
        })
    }

    fn run(&self, argv: &[String], stdin: Option<&[u8]>) -> Result<String, TransportError> {
        let mut cmd = Command::new(&argv[0]);
        cmd.args(&argv[1..])
            .env_clear()
            .envs(env_for(&self.env_pass, &self.env_map))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        if let Some(d) = &self.cwd {
            cmd.current_dir(d);
        }
        let mut child = cmd.spawn().map_err(|e| {
            if e.kind() == std::io::ErrorKind::NotFound {
                TransportError::new(
                    format!(
                        "the command {:?} was not found (check transport.argv and PATH)",
                        argv[0]
                    ),
                    false,
                    "error",
                )
            } else {
                TransportError::new(
                    format!("the command could not be started ({})", os_error_name(&e)),
                    false,
                    "error",
                )
            }
        })?;
        let input = stdin.unwrap_or_default().to_vec();
        let mut si = child.stdin.take();
        let writer = std::thread::spawn(move || {
            if let Some(s) = si.as_mut() {
                let _ = s.write_all(&input);
            }
        });
        let mut so = child.stdout.take();
        let reader = std::thread::spawn(move || {
            let mut b = Vec::new();
            if let Some(s) = so.as_mut() {
                let _ = s.read_to_end(&mut b);
            }
            b
        });
        let mut se = child.stderr.take();
        let ereader = std::thread::spawn(move || {
            let mut b = Vec::new();
            if let Some(s) = se.as_mut() {
                let _ = s.read_to_end(&mut b);
            }
        });
        let deadline = Instant::now() + Duration::from_secs_f64(self.timeout.max(0.0));
        let status = loop {
            match child.try_wait() {
                Ok(Some(s)) => break s,
                Ok(None) if Instant::now() >= deadline => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(TransportError::new(
                        format!("the command did not finish within {:.0} s", self.timeout),
                        true,
                        "error",
                    ));
                }
                Ok(None) => std::thread::sleep(Duration::from_millis(10)),
                Err(e) => {
                    return Err(TransportError::new(
                        format!("the command could not be started ({})", os_error_name(&e)),
                        false,
                        "error",
                    ));
                }
            }
        };
        let _ = writer.join();
        let out = reader.join().unwrap_or_default();
        let _ = ereader.join();
        if out.len() > self.max_output {
            return Err(TransportError::new(
                format!("the command printed more than {} bytes", self.max_output),
                false,
                "error",
            ));
        }
        if !status.success() {
            let code = status.code().unwrap_or_else(|| {
                use std::os::unix::process::ExitStatusExt;
                -status.signal().unwrap_or(0)
            });
            return Err(TransportError::new(
                format!("the command exited with status {code}"),
                true,
                "error",
            ));
        }
        Ok(strip_ansi(&String::from_utf8_lossy(&out)))
    }
}

impl ModelTransport for CommandTransport {
    fn name(&self) -> String {
        "command".into()
    }
    fn local(&self) -> bool {
        self.local
    }
    fn complete(&self, req: &mut ModelRequest) -> Result<String, TransportError> {
        let n = tks_pull::pystr::clen(&req.prompt);
        if n > self.max_prompt {
            return Err(TransportError::new(
                format!("the prompt ({n} chars) exceeds transport.max_prompt_chars"),
                false,
                "too_large",
            ));
        }
        match self.prompt_via.as_str() {
            "stdin" => self.run(&self.argv, Some(req.prompt.as_bytes())),
            "arg" => {
                if n > self.max_arg {
                    return Err(TransportError::new(
                        format!(
                            "the prompt ({n} chars) exceeds transport.max_arg_chars; use prompt_via = stdin or file"
                        ),
                        false,
                        "too_large",
                    ));
                }
                let mut argv: Vec<String> = self
                    .argv
                    .iter()
                    .map(|a| a.replace("{prompt}", &req.prompt))
                    .collect();
                if !self.argv.iter().any(|a| a.contains("{prompt}")) {
                    argv.push(req.prompt.clone());
                }
                self.run(&argv, None)
            }
            _ => {
                let dir = private_tempdir("tks-agent-").map_err(|e| {
                    TransportError::new(
                        format!("the command could not be started ({})", os_error_name(&e)),
                        false,
                        "error",
                    )
                })?;
                let f = dir.join("prompt.txt");
                let res = write_new_private(&f, &req.prompt)
                    .map_err(|e| {
                        TransportError::new(
                            format!("the command could not be started ({})", os_error_name(&e)),
                            false,
                            "error",
                        )
                    })
                    .and_then(|()| {
                        let argv: Vec<String> = self
                            .argv
                            .iter()
                            .map(|a| a.replace("{prompt_file}", &f.to_string_lossy()))
                            .collect();
                        self.run(&argv, None)
                    });
                let _ = std::fs::remove_dir_all(&dir);
                res
            }
        }
    }
}

/// A new 0700 directory under the temp dir.
pub fn private_tempdir(prefix: &str) -> std::io::Result<PathBuf> {
    use std::os::unix::fs::DirBuilderExt;
    let base = std::env::temp_dir();
    for n in 0..1000u32 {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.subsec_nanos());
        let p = base.join(format!("{prefix}{}-{nanos:x}-{n}", std::process::id()));
        match std::fs::DirBuilder::new().mode(0o700).create(&p) {
            Ok(()) => return Ok(p),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e),
        }
    }
    Err(std::io::Error::other("no temp dir"))
}

fn write_new_private(p: &Path, text: &str) -> std::io::Result<()> {
    use std::os::unix::fs::OpenOptionsExt;
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(p)?;
    f.write_all(text.as_bytes())
}

// ------------------------------------------------------------------------------------------------ fixture

/// The `fixture` transport.
#[derive(Debug)]
pub struct FixtureTransport {
    answers: Map<String, Value>,
    latency: f64,
    state: Mutex<(Map<String, Value>, Vec<Value>)>,
}

impl FixtureTransport {
    #[must_use]
    pub fn new(answers: Map<String, Value>, latency: f64) -> Self {
        Self {
            answers,
            latency,
            state: Mutex::new((Map::new(), Vec::new())),
        }
    }

    #[must_use]
    pub fn keys_for(req: &ModelRequest) -> [String; 5] {
        [
            format!("sha256:{}", req.prompt_sha256()),
            format!("{}|{}", req.doc_id, req.step),
            format!("{}|{}", req.doc_id, req.kind),
            req.step.clone(),
            req.kind.clone(),
        ]
    }

    /// `(key, request id, prompt chars)` of every call (never the prompt).
    #[must_use]
    pub fn calls(&self) -> Vec<Value> {
        self.state.lock().map(|s| s.1.clone()).unwrap_or_default()
    }
}

impl ModelTransport for FixtureTransport {
    fn name(&self) -> String {
        "fixture".into()
    }
    fn local(&self) -> bool {
        true
    }
    fn complete(&self, req: &mut ModelRequest) -> Result<String, TransportError> {
        let val = {
            let mut st = self
                .state
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let Some(key) = Self::keys_for(req)
                .into_iter()
                .find(|k| self.answers.contains_key(k))
            else {
                return Err(TransportError::new(
                    format!(
                        "no recorded answer for {}|{} ({})",
                        req.doc_id, req.step, req.kind
                    ),
                    false,
                    "error",
                ));
            };
            let mut val = self.answers[&key].clone();
            if let Value::Array(seq) = &val {
                let n = st.0.get(&key).and_then(Value::as_u64).unwrap_or(0);
                st.0.insert(key.clone(), json!(n + 1));
                let i = usize::try_from(n)
                    .unwrap_or(usize::MAX)
                    .min(seq.len().saturating_sub(1));
                val = seq.get(i).cloned().unwrap_or(Value::Null);
            }
            st.1.push(json!({"key": key, "request_id": req.request_id(), "prompt_chars": tks_pull::pystr::clen(&req.prompt)}));
            val
        };
        if self.latency > 0.0 {
            std::thread::sleep(Duration::from_secs_f64(self.latency));
        }
        if let Value::Object(o) = &val
            && let Some(e) = o.get("__error__")
        {
            return Err(TransportError::new(
                py_str(e),
                o.get("retryable").is_none_or(truthy),
                "error",
            ));
        }
        Ok(match val {
            Value::String(s) => s,
            other => tks_core::pyjson::Dumps::default().sorted(true).dumps(&other),
        })
    }
}

/// Wraps a transport and records its answers as a fixture file (0600), keyed `doc|step`.
#[allow(missing_debug_implementations)]
pub struct RecordingTransport {
    inner: Box<dyn ModelTransport>,
    path: PathBuf,
    recorded: Mutex<Map<String, Value>>,
}

impl RecordingTransport {
    #[must_use]
    pub fn new(inner: Box<dyn ModelTransport>, path: PathBuf) -> Self {
        Self {
            inner,
            path,
            recorded: Mutex::new(Map::new()),
        }
    }
}

impl ModelTransport for RecordingTransport {
    fn name(&self) -> String {
        format!("recording({})", self.inner.name())
    }
    fn local(&self) -> bool {
        self.inner.local()
    }
    fn complete(&self, req: &mut ModelRequest) -> Result<String, TransportError> {
        let raw = self.inner.complete(req)?;
        let mut r = self
            .recorded
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let e = r
            .entry(format!("{}|{}", req.doc_id, req.step))
            .or_insert_with(|| json!([]));
        if let Value::Array(a) = e {
            a.push(json!(raw));
        }
        let _ = tks_pull::make_doc::write_private(
            &self.path,
            &tks_core::pyjson::Dumps::default()
                .indent(1)
                .sorted(true)
                .dumps(&Value::Object(r.clone())),
        );
        Ok(raw)
    }
    fn close(&self) {
        self.inner.close();
    }
}

// ------------------------------------------------------------------------------------------------ queue

pub const ANONYMOUS_ANSWERER: &str = "queue:anonymous";

/// `unwrap_answer`: -> (answer text, answerer id) of the envelope `{"answered_by": ..., "answer": ...}`, else (text, None).
#[must_use]
pub fn unwrap_answer(text: &str) -> (String, Option<String>) {
    let Ok(Value::Object(obj)) = tks_core::json::parse_str(text) else {
        return (text.to_string(), None);
    };
    let keys_ok = obj.keys().all(|k| k == "answered_by" || k == "answer");
    if keys_ok && let (Some(ans), Some(Value::String(who))) = (obj.get("answer"), obj.get("answered_by")) {
        let w = tks_pull::pystr::strip(who);
        let n = tks_pull::pystr::clen(w);
        if (1..=128).contains(&n) {
            let a = match ans {
                Value::String(s) => s.clone(),
                other => tks_core::pyjson::Dumps::default().sorted(true).dumps(other),
            };
            return (a, Some(w.to_string()));
        }
    }
    (text.to_string(), None)
}

/// The `queue` transport.
#[derive(Debug)]
pub struct QueueTransport {
    dir: PathBuf,
    timeout: f64,
    poll: f64,
    local: bool,
}

impl QueueTransport {
    pub fn new(dir: PathBuf, timeout: f64, poll: f64, local: bool) -> Result<Self, ConfigError> {
        for sub in ["prompts", "answers", "prompts/done", "answers/done"] {
            std::fs::create_dir_all(dir.join(sub))
                .map_err(|e| ConfigError(format!("{}: {e}", dir.display())))?;
        }
        let _ = std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700));
        Ok(Self {
            dir,
            timeout,
            poll,
            local,
        })
    }

    fn write_prompt(&self, req: &ModelRequest) -> std::io::Result<PathBuf> {
        let rid = req.request_id();
        let pf = self.dir.join("prompts").join(format!("{rid}.json"));
        if pf.exists() {
            return Ok(pf);
        }
        let mut body = Map::new();
        body.insert("request_id".into(), json!(rid));
        body.insert("kind".into(), json!(req.kind));
        body.insert("doc_id".into(), json!(req.doc_id));
        body.insert("step".into(), json!(req.step));
        body.insert("work_item_id".into(), json!(req.work_item_id));
        body.insert("attempt".into(), json!(req.attempt));
        body.insert("prompt".into(), json!(req.prompt));
        body.insert("answer_file".into(), json!(format!("answers/{rid}.json")));
        body.insert(
            "not_answerable_by".into(),
            req.meta
                .get("not_answerable_by")
                .cloned()
                .unwrap_or_else(|| json!([])),
        );
        body.insert(
            "format".into(),
            json!("write {\"answered_by\": \"<your session id>\", \"answer\": <the ONE JSON object the prompt asks for>} to answer_file (a bare answer object is attributed to queue:anonymous); or write answers/<id>.error to decline"),
        );
        let tmp = pf.with_extension("tmp");
        tks_pull::make_doc::write_private(&tmp, &tks_core::pyjson::dumps(&Value::Object(body)))?;
        std::fs::rename(&tmp, &pf)?;
        Ok(pf)
    }
}

impl ModelTransport for QueueTransport {
    fn name(&self) -> String {
        "queue".into()
    }
    fn local(&self) -> bool {
        self.local
    }
    fn complete(&self, req: &mut ModelRequest) -> Result<String, TransportError> {
        let pf = self.write_prompt(req).map_err(|e| {
            TransportError::new(
                format!("the prompt file could not be written ({})", os_error_name(&e)),
                true,
                "error",
            )
        })?;
        let rid = req.request_id();
        let ans = self.dir.join("answers");
        let deadline = Instant::now() + Duration::from_secs_f64(self.timeout.max(0.0));
        loop {
            for suffix in [".json", ".txt"] {
                let af = ans.join(format!("{rid}{suffix}"));
                if af.exists() {
                    let text = std::fs::read_to_string(&af).unwrap_or_default();
                    if !tks_pull::pystr::strip(&text).is_empty() {
                        let _ =
                            std::fs::rename(&af, ans.join("done").join(af.file_name().unwrap_or_default()));
                        if pf.exists() {
                            let _ = std::fs::rename(
                                &pf,
                                self.dir
                                    .join("prompts")
                                    .join("done")
                                    .join(pf.file_name().unwrap_or_default()),
                            );
                        }
                        let (text, who) = unwrap_answer(&text);
                        req.meta.insert(
                            "answered_by".into(),
                            json!(who.unwrap_or_else(|| ANONYMOUS_ANSWERER.to_string())),
                        );
                        return Ok(text);
                    }
                }
            }
            let ef = ans.join(format!("{rid}.error"));
            if ef.exists() {
                let _ = std::fs::rename(&ef, ans.join("done").join(ef.file_name().unwrap_or_default()));
                return Err(TransportError::new(
                    "the answerer declined this request",
                    false,
                    "cannot_do",
                ));
            }
            if Instant::now() >= deadline {
                return Err(TransportError::new(
                    format!("no answer within {:.0} s", self.timeout),
                    false,
                    "error",
                ));
            }
            std::thread::sleep(Duration::from_secs_f64(self.poll.max(0.0)));
        }
    }
}

// ------------------------------------------------------------------------------------------------ http

/// The `http` transport (OpenAI-compatible chat completions).
#[derive(Debug)]
pub struct HttpTransport {
    base_url: String,
    model: String,
    api_key: Option<String>,
    timeout: f64,
    max_output: usize,
    temperature: f64,
    system: Option<String>,
    headers: Vec<(String, String)>,
    max_prompt: usize,
    local: bool,
    loopback: Option<(String, String)>,
}

fn host_of(url: &str) -> Option<(String, String, String)> {
    let (scheme, rest) = url.split_once("://")?;
    let authority = rest.split('/').next().unwrap_or("");
    let host = if authority.starts_with('[') {
        authority
            .split(']')
            .next()
            .map(|h| h.trim_start_matches('[').to_string())?
    } else {
        authority.split(':').next().unwrap_or("").to_string()
    };
    Some((scheme.to_lowercase(), host.to_lowercase(), authority.to_string()))
}

impl HttpTransport {
    fn from_config(c: &Map<String, Value>) -> Result<Self, ConfigError> {
        if c.get("allow_network") != Some(&Value::Bool(true)) {
            return Err(ConfigError("the http transport is disabled: set `allow_network = true` in the transport config to allow it (prompts, which contain document text, are sent to base_url)".into()));
        }
        let base_url = c.get("base_url").map(py_str).ok_or_else(|| ConfigError("transport type 'http': __init__() missing 2 required positional arguments: 'base_url' and 'model'".into()))?;
        let Some((scheme, host, authority)) =
            host_of(&base_url).filter(|(s, h, _)| matches!(s.as_str(), "http" | "https") && !h.is_empty())
        else {
            return Err(ConfigError("transport.base_url must be an http(s) URL".into()));
        };
        let is_loop = matches!(host.as_str(), "127.0.0.1" | "::1" | "localhost");
        if scheme == "http" && !is_loop {
            return Err(ConfigError(
                "an http:// base_url is only allowed for loopback; use https:// for anything else".into(),
            ));
        }
        let model = c
            .get("model")
            .filter(|v| truthy(v))
            .map(py_str)
            .ok_or_else(|| ConfigError("transport.model is required".into()))?;
        let num = |k: &str, d: f64| c.get(k).and_then(Value::as_f64).unwrap_or(d);
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let int = |k: &str, d: f64| num(k, d).max(0.0) as usize;
        let base_url = base_url.trim_end_matches('/').to_string();
        let path = base_url
            .split_once("://")
            .and_then(|(_, r)| r.find('/').map(|i| r[i..].to_string()))
            .unwrap_or_default();
        Ok(Self {
            loopback: (scheme == "http").then_some((authority, path)),
            base_url,
            model,
            api_key: c.get("api_key").filter(|v| truthy(v)).map(py_str),
            timeout: num("timeout_seconds", 300.0),
            max_output: int("max_output_bytes", 2_000_000.0),
            temperature: num("temperature", 0.0),
            system: c.get("system").filter(|v| truthy(v)).map(py_str),
            headers: c
                .get("extra_headers")
                .and_then(Value::as_object)
                .map(|m| m.iter().map(|(k, v)| (k.clone(), py_str(v))).collect())
                .unwrap_or_default(),
            max_prompt: int("max_prompt_chars", 400_000.0),
            local: c.get("local").is_some_and(truthy) && is_loop,
        })
    }

    fn post(&self, body: &[u8]) -> Result<(u16, Vec<u8>), TransportError> {
        let mut headers = vec![("Content-Type".to_string(), "application/json".to_string())];
        if let Some(k) = &self.api_key {
            headers.push(("Authorization".into(), format!("Bearer {k}")));
        }
        headers.extend(self.headers.iter().cloned());
        let unreachable = |cls: &str| {
            TransportError::new(
                format!("the model endpoint is unreachable ({cls})"),
                true,
                "error",
            )
        };
        if let Some((authority, path)) = &self.loopback {
            let addr = if authority.contains(':') && !authority.ends_with(']') {
                authority.clone()
            } else {
                format!("{authority}:80")
            };
            let mut s = std::net::TcpStream::connect(&addr).map_err(|_| unreachable("URLError"))?;
            let t = Some(Duration::from_secs_f64(self.timeout.max(0.001)));
            let _ = s.set_read_timeout(t);
            let _ = s.set_write_timeout(t);
            let mut req = format!(
                "POST {path}/chat/completions HTTP/1.1\r\nHost: {authority}\r\nContent-Length: {}\r\nConnection: close\r\n",
                body.len()
            );
            for (k, v) in &headers {
                req.push_str(&format!("{k}: {v}\r\n"));
            }
            req.push_str("\r\n");
            s.write_all(req.as_bytes())
                .and_then(|()| s.write_all(body))
                .map_err(|_| unreachable("OSError"))?;
            let mut raw = Vec::new();
            let _ = s
                .take(u64::try_from(self.max_output + 65_536).unwrap_or(u64::MAX))
                .read_to_end(&mut raw);
            let split = raw
                .windows(4)
                .position(|w| w == b"\r\n\r\n")
                .ok_or_else(|| unreachable("RemoteDisconnected"))?;
            let head = String::from_utf8_lossy(&raw[..split]).to_string();
            let status: u16 = head
                .split_whitespace()
                .nth(1)
                .and_then(|x| x.parse().ok())
                .unwrap_or(0);
            let mut payload = raw[split + 4..].to_vec();
            if head.to_lowercase().contains("transfer-encoding: chunked") {
                payload = dechunk(&payload);
            }
            return Ok((status, payload));
        }
        let hdir = private_tempdir("tks-agent-http-").map_err(|_| unreachable("OSError"))?;
        let hfile = hdir.join("headers");
        let htext: String = headers.iter().fold(String::new(), |mut acc, (k, v)| {
            let _ = writeln!(acc, "{k}: {v}");
            acc
        });
        let res = write_new_private(&hfile, &htext)
            .map_err(|_| unreachable("OSError"))
            .and_then(|()| {
                let mut c = Command::new("curl");
                c.args([
                    "-sS",
                    "-X",
                    "POST",
                    "--max-time",
                    &format!("{}", self.timeout),
                    "-o",
                    "-",
                    "-w",
                    "\n%{http_code}",
                    "--data-binary",
                    "@-",
                ]);
                c.arg("-H").arg(format!("@{}", hfile.display()));
                c.arg(format!("{}/chat/completions", self.base_url));
                c.stdin(Stdio::piped())
                    .stdout(Stdio::piped())
                    .stderr(Stdio::null());
                let mut ch = c.spawn().map_err(|_| unreachable("OSError"))?;
                if let Some(mut si) = ch.stdin.take() {
                    let _ = si.write_all(body);
                }
                let out = ch.wait_with_output().map_err(|_| unreachable("OSError"))?;
                if !out.status.success() {
                    return Err(unreachable("URLError"));
                }
                let text = out.stdout;
                let nl = text.iter().rposition(|b| *b == b'\n').unwrap_or(0);
                let code: u16 = String::from_utf8_lossy(&text[nl..]).trim().parse().unwrap_or(0);
                Ok((code, text[..nl].to_vec()))
            });
        let _ = std::fs::remove_dir_all(&hdir);
        res
    }
}

fn dechunk(b: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        let Some(e) = b[i..].windows(2).position(|w| w == b"\r\n") else {
            break;
        };
        let size = usize::from_str_radix(
            String::from_utf8_lossy(&b[i..i + e])
                .split(';')
                .next()
                .unwrap_or("")
                .trim(),
            16,
        )
        .unwrap_or(0);
        i += e + 2;
        if size == 0 || i + size > b.len() {
            break;
        }
        out.extend_from_slice(&b[i..i + size]);
        i += size + 2;
    }
    out
}

impl ModelTransport for HttpTransport {
    fn name(&self) -> String {
        "http".into()
    }
    fn local(&self) -> bool {
        self.local
    }
    fn complete(&self, req: &mut ModelRequest) -> Result<String, TransportError> {
        let n = tks_pull::pystr::clen(&req.prompt);
        if n > self.max_prompt {
            return Err(TransportError::new(
                format!("the prompt ({n} chars) exceeds transport.max_prompt_chars"),
                false,
                "too_large",
            ));
        }
        let mut msgs = Vec::new();
        if let Some(s) = &self.system {
            msgs.push(json!({"role": "system", "content": s}));
        }
        msgs.push(json!({"role": "user", "content": req.prompt}));
        let body = tks_core::pyjson::dumps(
            &json!({"model": self.model, "messages": msgs, "temperature": self.temperature}),
        );
        let (status, raw) = self.post(body.as_bytes())?;
        if status >= 400 || status == 0 {
            return Err(TransportError::new(
                format!("the model endpoint answered HTTP {status}"),
                matches!(status, 408 | 425 | 429) || status >= 500,
                "error",
            ));
        }
        if raw.len() > self.max_output {
            return Err(TransportError::new(
                "the model response exceeds transport.max_output_bytes",
                false,
                "error",
            ));
        }
        let bad = || TransportError::new("the model endpoint returned an unexpected body", false, "error");
        let text = String::from_utf8(raw).map_err(|_| bad())?;
        let v: Value = tks_core::json::parse_str(&text).map_err(|_| bad())?;
        let content = v
            .get("choices")
            .and_then(|c| c.get(0))
            .and_then(|c| c.get("message"))
            .ok_or_else(bad)?
            .get("content")
            .ok_or_else(bad)?;
        Ok(if truthy(content) {
            py_str(content)
        } else {
            String::new()
        })
    }
}

// ------------------------------------------------------------------------------------------------ factory

fn check_keys(t: &str, c: &Map<String, Value>, allowed: &[&str]) -> Result<(), ConfigError> {
    if let Some(k) = c.keys().find(|k| !allowed.contains(&k.as_str())) {
        return Err(ConfigError(format!(
            "transport type {t:?}: __init__() got an unexpected keyword argument {k:?}"
        )));
    }
    Ok(())
}

/// `build_transport(cfg, base_dir)`.
pub fn build_transport(
    cfg: Option<&Map<String, Value>>,
    base_dir: &Path,
) -> Result<Box<dyn ModelTransport>, ConfigError> {
    let Some(cfg) = cfg.filter(|c| c.get("type").is_some_and(truthy)) else {
        return Err(ConfigError("no model transport is configured. Add a [transport] section to the agent config (docs/workspace-config.md section 9; examples in docs/examples/): type = \"command\" | \"queue\" | \"fixture\" | \"http\". Nothing is enabled by default.".into()));
    };
    let t = py_str(&cfg["type"]);
    let mut c: Map<String, Value> = cfg
        .iter()
        .filter(|(k, _)| *k != "type")
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    let rel = |p: &str| {
        let p = crate::config::expand_user(p);
        if p.is_absolute() { p } else { base_dir.join(p) }
    };
    match t.as_str() {
        "command" => {
            check_keys(
                &t,
                &c,
                &[
                    "argv",
                    "prompt_via",
                    "timeout_seconds",
                    "max_output_bytes",
                    "max_prompt_chars",
                    "max_arg_chars",
                    "env_pass",
                    "env",
                    "cwd",
                    "local",
                ],
            )?;
            Ok(Box::new(CommandTransport::from_config(&c)?))
        }
        "fixture" => {
            c.remove("local");
            let latency = c.remove("latency").and_then(|v| v.as_f64()).unwrap_or(0.0);
            if let Some(p) = c.remove("path") {
                check_keys(&t, &c, &[])?;
                let p = rel(&py_str(&p));
                let text = std::fs::read_to_string(&p)
                    .map_err(|e| ConfigError(format!("transport type 'fixture': {}: {e}", p.display())))?;
                let answers: Value = tks_core::json::parse_str(&text)
                    .map_err(|e| ConfigError(format!("transport type 'fixture': {}: {e}", p.display())))?;
                return Ok(Box::new(FixtureTransport::new(
                    answers.as_object().cloned().unwrap_or_default(),
                    latency,
                )));
            }
            let answers = c
                .remove("answers")
                .and_then(|v| v.as_object().cloned())
                .unwrap_or_default();
            check_keys(&t, &c, &[])?;
            Ok(Box::new(FixtureTransport::new(answers, latency)))
        }
        "queue" => {
            let d = c
                .remove("dir")
                .ok_or_else(|| ConfigError("transport type 'queue': missing 'dir'".into()))?;
            check_keys(&t, &c, &["timeout_seconds", "poll_seconds", "local"])?;
            let num = |k: &str, d: f64| c.get(k).and_then(Value::as_f64).unwrap_or(d);
            Ok(Box::new(QueueTransport::new(
                rel(&py_str(&d)),
                num("timeout_seconds", 3600.0),
                num("poll_seconds", 2.0),
                c.get("local").is_some_and(truthy),
            )?))
        }
        "http" => {
            check_keys(
                &t,
                &c,
                &[
                    "base_url",
                    "model",
                    "api_key",
                    "allow_network",
                    "timeout_seconds",
                    "max_output_bytes",
                    "temperature",
                    "system",
                    "local",
                    "extra_headers",
                    "max_prompt_chars",
                ],
            )?;
            Ok(Box::new(HttpTransport::from_config(&c)?))
        }
        _ => Err(ConfigError(format!(
            "unknown transport type {t:?} (command | queue | fixture | http)"
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn locality_and_refusals() {
        let d = Path::new("/");
        let f = build_transport(
            Some(
                &json!({"type": "fixture", "answers": {}})
                    .as_object()
                    .cloned()
                    .unwrap_or_default(),
            ),
            d,
        );
        assert!(f.is_ok_and(|t| t.local()));
        let c = build_transport(
            Some(
                &json!({"type": "command", "argv": ["cat"]})
                    .as_object()
                    .cloned()
                    .unwrap_or_default(),
            ),
            d,
        );
        assert!(c.is_ok_and(|t| !t.local()));
        assert!(
            build_transport(
                Some(
                    &json!({"type": "http", "base_url": "https://x", "model": "m"})
                        .as_object()
                        .cloned()
                        .unwrap_or_default()
                ),
                d
            )
            .is_err()
        );
        assert!(build_transport(None, d).is_err());
    }

    #[test]
    fn command_round_trip() {
        let c = build_transport(
            Some(
                &json!({"type": "command", "argv": ["cat"]})
                    .as_object()
                    .cloned()
                    .unwrap_or_default(),
            ),
            Path::new("/"),
        );
        let Ok(t) = c else { return };
        let mut r = ModelRequest {
            prompt: "{\"a\": 1}".into(),
            ..ModelRequest::default()
        };
        assert_eq!(t.complete(&mut r).ok().as_deref(), Some("{\"a\": 1}"));
    }

    #[test]
    fn envelope() {
        assert_eq!(
            unwrap_answer("{\"answered_by\": \" s1 \", \"answer\": {\"b\": 1, \"a\": 2}}"),
            ("{\"a\": 2, \"b\": 1}".into(), Some("s1".into()))
        );
        assert_eq!(unwrap_answer("{\"answer\": 1}").1, None);
    }
}
