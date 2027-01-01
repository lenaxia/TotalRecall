//! The source-adapter protocol, client side (`tks-source/1`; `spec/source-adapter.md`, schemas in
//! `spec/schemas/adapter/`). A source the base does not read itself is an external command, the adapter. The daily run starts it
//! once per request with a subcommand and reads JSON lines from its standard output:
//!
//! ```text
//! <argv...> hello --config DIR
//!     -> {"type":"hello","protocol":"tks-source/1","adapter":"...","version":"...","sources":[{"name":"...","kinds":["email"],
//!         "marks":"window"|"per_channel","until":false}]}
//! <argv...> list --source S --since ISO [--until ISO] --config DIR --known FILE --decided FILE [--marks FILE (a per_channel source)]
//!     -> {"type":"candidate","key":"...","last":"ISO"|null, ...}*  then exactly one {"type":"summary","dropped":{...},"truncated":b, ...}
//! <argv...> fetch --source S --key K --config DIR
//!     -> {"type":"document","meta":{...},"body_html":"..."?}
//! any  -> {"type":"error","code":"refused"|"excluded"|"not_addressed"|"automated"|"usage"|"failed","message":"..."}
//!      -> {"type":"log","message":"..."} (ignored; shown on stderr)
//! ```
//!
//! Exit codes: 0 done, 2 refused, 3 usage or protocol, 4 excluded, 6 not addressed, 7 automated; any other is a failure. An error
//! line wins over the exit code. A request that outlives its timeout is killed and refused. Output after the closing message, a
//! line that is not one JSON object, an unknown `type`, a missing summary and a hello of another protocol major are protocol errors.
//! So is a field of the wrong type or form ([`read_hello`], [`read_listing`]; D15, D16): a `last` the run's one parser
//! ([`crate::chatkey::to_utc_iso`]) does not read, a key listed twice, a hello `marks` / `until` / `kinds` / `sources` of another
//! type, a summary `truncated` / `dropped` / `channels` / `held` of another type; and a timeout of the source's `adapter` object that is
//! not a positive integer refuses the source when it is loaded.
//! The adapter's environment carries `TKS_SOURCE_PROTOCOL=1`.

use serde_json::{Map, Value, json};
use std::io::{BufRead, BufReader, Read as _};
use std::os::unix::process::CommandExt as _;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use crate::fetch::FetchError;
use crate::pyjson::py_str;

/// The protocol name and major version this build speaks.
pub const PROTOCOL: &str = "tks-source/1";
/// The environment variable the adapter receives.
pub const PROTOCOL_ENV: &str = "TKS_SOURCE_PROTOCOL";
pub const EXIT_OK: i32 = 0;
pub const EXIT_REFUSED: i32 = 2;
pub const EXIT_USAGE: i32 = 3;
pub const EXIT_EXCLUDED: i32 = 4;
pub const EXIT_NOT_ADDRESSED: i32 = 6;
pub const EXIT_AUTOMATED: i32 = 7;
/// The default timeouts (seconds) of the three requests.
pub const HELLO_TIMEOUT: u64 = 30;
pub const LIST_TIMEOUT: u64 = 900;
pub const FETCH_TIMEOUT: u64 = 300;
/// The most output one request may write (bytes).
pub const MAX_OUTPUT: usize = 64 * 1024 * 1024;
/// The most standard error kept of one request (bytes).
pub const MAX_STDERR: u64 = 1024 * 1024;

/// End every process of the adapter's process group (its own group: `process_group(0)` at spawn).
fn kill_group(pid: u32) {
    let _ = Command::new("kill")
        // `--`: procps-ng kill (Debian 12, Ubuntu 24.04) otherwise takes `-PID` as an option, kills nothing and exits 0
        .args(["-KILL", "--", &format!("-{pid}")])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
}

type R<T> = Result<T, FetchError>;

/// What an adapter says it can do for one source.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Caps {
    pub name: String,
    pub kinds: Vec<String>,
    /// `per_channel`: the listing carries `channels` (each channel's newest handled time) and `held` (channels whose mark must not
    /// move); the run keeps a mark per channel
    pub per_channel: bool,
    /// the listing takes `--until`
    pub until: bool,
    /// D47: `"automation": "judge"`: the adapter sends automated items as documents with `meta.automated` when `list` and `fetch`
    /// carry `--automation judge` (the run judges them, [`crate::automation::judge`]); without it the adapter drops them itself
    pub automation_judge: bool,
}

/// An adapter's hello.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hello {
    pub adapter: String,
    pub version: String,
    pub sources: Vec<Caps>,
}

impl Hello {
    /// AP-4: the capabilities of source `name` of kind `kind`: the hello must list the source, and list its kind.
    pub fn caps_for(&self, name: &str, kind: &str) -> R<&Caps> {
        let c = self
            .sources
            .iter()
            .find(|c| c.name == name)
            .ok_or_else(|| protocol(format!("the adapter does not serve {name} (hello)")))?;
        if !c.kinds.iter().any(|k| k == kind) {
            return Err(protocol(format!(
                "the adapter serves {name} as kind(s) [{}], the source is kind {kind}",
                c.kinds.join(", ")
            )));
        }
        Ok(c)
    }
}

/// An external-command adapter.
#[derive(Debug, Clone)]
pub struct Adapter {
    pub argv: Vec<String>,
    pub hello_timeout: Duration,
    pub list_timeout: Duration,
    pub fetch_timeout: Duration,
    /// the most output one request may write (bytes; [`MAX_OUTPUT`])
    pub max_output: usize,
    /// D47: add `--automation judge` to `list` and `fetch` (only for a source whose hello declared it)
    pub judge_automation: bool,
}

fn protocol(m: impl Into<String>) -> FetchError {
    FetchError::Refused(format!("adapter protocol: {}", m.into()))
}

impl Adapter {
    /// The adapter of a source's `adapter` object (`{"type": "command", "argv": [...], "timeout_seconds"?: N}`); `~` in the
    /// program is expanded.
    pub fn from_config(cfg: &Value) -> R<Self> {
        let argv: Vec<String> = cfg
            .get("argv")
            .and_then(Value::as_array)
            .map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect())
            .unwrap_or_default();
        if argv.is_empty() || argv.len() != cfg["argv"].as_array().map_or(0, Vec::len) {
            return Err(FetchError::Refused(
                "a command adapter needs \"argv\": a non-empty list of strings".into(),
            ));
        }
        let mut argv = argv;
        if let Some(rest) = argv[0].strip_prefix("~/")
            && let Some(h) = std::env::var_os("HOME")
        {
            argv[0] = format!("{}/{rest}", h.to_string_lossy());
        }
        // D16: a timeout is absent (or null: the default) or a positive integer of seconds; anything else refuses the source when it
        // is loaded, never a silent default
        let secs = |k: &str| -> R<Option<u64>> {
            match cfg.get(k) {
                None | Some(Value::Null) => Ok(None),
                Some(v) => v.as_u64().filter(|x| *x > 0).map(Some).ok_or_else(|| {
                    FetchError::Refused(format!(
                        "adapter {k} must be a positive integer (seconds), not {}",
                        crate::pyjson::dumps(v)
                    ))
                }),
            }
        };
        let all = secs("timeout_seconds")?;
        let (hello, list, fetch) = (
            secs("hello_timeout_seconds")?,
            secs("list_timeout_seconds")?,
            secs("fetch_timeout_seconds")?,
        );
        Ok(Self {
            argv,
            hello_timeout: Duration::from_secs(hello.unwrap_or(HELLO_TIMEOUT)),
            list_timeout: Duration::from_secs(all.or(list).unwrap_or(LIST_TIMEOUT)),
            fetch_timeout: Duration::from_secs(all.or(fetch).unwrap_or(FETCH_TIMEOUT)),
            max_output: MAX_OUTPUT,
            judge_automation: false,
        })
    }

    /// One request: the messages the adapter printed, and its exit code.
    #[allow(clippy::too_many_lines)] // spawn, read, wait, end the group, then read the messages: one sequence
    fn request(&self, args: &[String], timeout: Duration) -> R<(Vec<Map<String, Value>>, i32)> {
        let (prog, rest) = self.argv.split_first().ok_or_else(|| protocol("empty command"))?;
        let mut child = Command::new(prog)
            .args(rest)
            .args(args)
            .process_group(0)
            .env(PROTOCOL_ENV, "1")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| FetchError::Refused(format!("adapter {prog}: {e}")))?;
        let out = child.stdout.take().ok_or_else(|| protocol("no stdout"))?;
        let mut err = child.stderr.take().ok_or_else(|| protocol("no stderr"))?;
        let pid = child.id();
        // AP-6: the output is read on its own thread and its result sent here, so an output over the cap ends the request at once
        let (tx, rx) = std::sync::mpsc::channel::<Result<Vec<String>, String>>();
        let cap = self.max_output;
        std::thread::spawn(move || {
            let mut lines = Vec::new();
            let mut total = 0usize;
            let r = (|| {
                for line in BufReader::new(out).lines() {
                    let line = line.map_err(|e| e.to_string())?;
                    total += line.len() + 1;
                    if total > cap {
                        return Err(format!("more than {cap} bytes of output"));
                    }
                    lines.push(line);
                }
                Ok(lines)
            })();
            let _ = tx.send(r);
        });
        let err_reader = std::thread::spawn(move || {
            let mut s = String::new();
            let _ = (&mut err).take(MAX_STDERR).read_to_string(&mut s);
            s
        });
        let end = Instant::now() + timeout;
        let what = args.first().map_or("", String::as_str).to_string();
        let mut got: Option<Result<Vec<String>, String>> = None;
        let status = loop {
            if got.is_none()
                && let Ok(r) = rx.try_recv()
            {
                if r.is_err() {
                    kill_group(pid);
                    let _ = child.wait();
                    return Err(protocol(r.err().unwrap_or_default()));
                }
                got = Some(r);
            }
            match child.try_wait() {
                Ok(Some(st)) => break st,
                Ok(None) if Instant::now() >= end => {
                    kill_group(pid);
                    let _ = child.wait();
                    return Err(FetchError::Refused(format!(
                        "adapter {prog} {what}: timed out after {} s",
                        timeout.as_secs()
                    )));
                }
                Ok(None) => std::thread::sleep(Duration::from_millis(20)),
                Err(e) => return Err(FetchError::Refused(format!("adapter {prog}: {e}"))),
            }
        };
        // AP-7: a process the adapter left behind may hold its output open: wait for the end of the output up to the timeout,
        // then end the adapter's whole process group
        let got = if let Some(r) = got {
            r
        } else {
            let wait = end
                .saturating_duration_since(Instant::now())
                .max(Duration::from_millis(500));
            let Ok(r) = rx.recv_timeout(wait) else {
                kill_group(pid);
                return Err(FetchError::Refused(format!(
                    "adapter {prog} {what}: exited but its output stayed open (a process it started holds it)"
                )));
            };
            r
        };
        let lines = got.map_err(protocol)?;
        kill_group(pid);
        let stderr = err_reader.join().unwrap_or_default();
        let mut msgs = Vec::new();
        for (i, l) in lines.iter().enumerate() {
            if l.trim().is_empty() {
                continue;
            }
            let Ok(Value::Object(m)) = tks_core::json::parse_str(l) else {
                return Err(protocol(format!("line {} is not one JSON object", i + 1)));
            };
            match m.get("type").and_then(Value::as_str) {
                Some("log") => eprintln!("adapter: {}", m.get("message").map_or_else(String::new, py_str)),
                Some("hello" | "candidate" | "summary" | "document" | "error") => msgs.push(m),
                t => return Err(protocol(format!("line {}: unknown type {t:?}", i + 1))),
            }
        }
        let code = status.code().unwrap_or(-1);
        if let Some(e) = msgs
            .iter()
            .find(|m| m.get("type").and_then(Value::as_str) == Some("error"))
        {
            return Err(error_of(e));
        }
        match code {
            EXIT_OK => Ok((msgs, code)),
            EXIT_REFUSED => Err(FetchError::Refused(tail(&stderr, "refused"))),
            EXIT_USAGE => Err(protocol(tail(&stderr, "usage error"))),
            EXIT_EXCLUDED => Err(FetchError::Excluded(tail(&stderr, "excluded"))),
            EXIT_NOT_ADDRESSED => Err(FetchError::NotAddressed(tail(&stderr, "not addressed"))),
            EXIT_AUTOMATED => Err(FetchError::Automated(tail(&stderr, "automated"))),
            c => Err(FetchError::Refused(format!(
                "adapter exited {c}: {}",
                tail(&stderr, "failed")
            ))),
        }
    }

    /// `hello`: the adapter's protocol, name and per-source capabilities for the sources of `config_dir`.
    pub fn hello(&self, config_dir: &Path) -> R<Hello> {
        let args = [
            "hello".to_string(),
            "--config".into(),
            config_dir.to_string_lossy().into_owned(),
        ];
        let (msgs, _) = self.request(&args, self.hello_timeout)?;
        read_hello(&msgs)
    }

    #[allow(clippy::too_many_arguments)] // one argument per flag of the request
    /// `list`: the listing in the shape the daily run keeps (`candidates`, `dropped`, `truncated`, and whatever else the summary
    /// carries: `channels`, `held`, ...).
    pub fn list(
        &self,
        source: &str,
        since: &str,
        until: Option<&str>,
        config_dir: &Path,
        known_file: &Path,
        marks_file: Option<&Path>,
        decided_file: Option<&Path>,
    ) -> R<Value> {
        let mut args = vec![
            "list".to_string(),
            "--source".into(),
            source.into(),
            "--since".into(),
            since.into(),
        ];
        if let Some(u) = until {
            args.extend(["--until".into(), u.into()]);
        }
        args.extend([
            "--config".into(),
            config_dir.to_string_lossy().into_owned(),
            "--known".into(),
            known_file.to_string_lossy().into_owned(),
        ]);
        if let Some(d) = decided_file {
            args.extend(["--decided".into(), d.to_string_lossy().into_owned()]);
        }
        if let Some(m) = marks_file {
            args.extend(["--marks".into(), m.to_string_lossy().into_owned()]);
        }
        self.judge_args(&mut args);
        let (msgs, _) = self.request(&args, self.list_timeout)?;
        read_listing(msgs)
    }

    fn judge_args(&self, args: &mut Vec<String>) {
        if self.judge_automation {
            args.extend([
                crate::automation::JUDGE_FLAG.to_string(),
                crate::automation::JUDGE_VALUE.to_string(),
            ]);
        }
    }

    /// `fetch`: one document's metadata and its HTML body, if any.
    pub fn fetch(&self, source: &str, key: &str, config_dir: &Path) -> R<(Value, Option<String>)> {
        let mut args = vec![
            "fetch".to_string(),
            "--source".into(),
            source.into(),
            "--key".into(),
            key.into(),
            "--config".into(),
            config_dir.to_string_lossy().into_owned(),
        ];
        self.judge_args(&mut args);
        let (msgs, _) = self.request(&args, self.fetch_timeout)?;
        let [d] = msgs.as_slice() else {
            return Err(protocol("fetch must print exactly one message"));
        };
        if d.get("type").and_then(Value::as_str) != Some("document") {
            return Err(protocol("fetch must answer a document message"));
        }
        let meta = d
            .get("meta")
            .filter(|m| m.is_object())
            .cloned()
            .ok_or_else(|| protocol("a document needs a \"meta\" object"))?;
        let body = match d.get("body_html") {
            None | Some(Value::Null) => None,
            Some(Value::String(b)) => Some(b.clone()),
            Some(_) => return Err(protocol("body_html must be a string")),
        };
        Ok((meta, body))
    }
}

/// `hello`'s answer: exactly one hello message of this protocol, and per source its capabilities. D16: a mistyped field is a protocol
/// error naming it, never a default: `sources` a list (absent or null: none), `kinds` a list of strings, `marks` `window` or
/// `per_channel`, `until` true or false, `automation` `judge` (each optional field absent or null: its default).
pub fn read_hello(msgs: &[Map<String, Value>]) -> R<Hello> {
    let [h] = msgs else {
        return Err(protocol("hello must print exactly one message"));
    };
    if h.get("type").and_then(Value::as_str) != Some("hello") {
        return Err(protocol("hello must answer a hello message"));
    }
    let p = h.get("protocol").and_then(Value::as_str).unwrap_or("");
    if p != PROTOCOL {
        return Err(protocol(format!(
            "the adapter speaks {p:?}; this build speaks {PROTOCOL:?}"
        )));
    }
    let entries: &[Value] = match h.get("sources") {
        None | Some(Value::Null) => &[],
        Some(Value::Array(a)) => a,
        Some(_) => return Err(protocol("hello: \"sources\" must be a list")),
    };
    let mut sources = Vec::new();
    for s in entries {
        let name = s.get("name").and_then(Value::as_str).unwrap_or("");
        if !crate::sources::valid_name(name) {
            return Err(protocol(format!("hello: bad source name {name:?}")));
        }
        let kinds = match s.get("kinds") {
            None | Some(Value::Null) => Vec::new(),
            Some(Value::Array(a)) if a.iter().all(Value::is_string) => {
                a.iter().filter_map(Value::as_str).map(str::to_string).collect()
            }
            Some(_) => {
                return Err(protocol(format!(
                    "hello: {name}: kinds must be a list of strings"
                )));
            }
        };
        let per_channel = match s.get("marks") {
            None | Some(Value::Null) => false,
            Some(Value::String(m)) if m == "window" => false,
            Some(Value::String(m)) if m == "per_channel" => true,
            Some(_) => {
                return Err(protocol(format!(
                    "hello: {name}: marks must be window or per_channel"
                )));
            }
        };
        let until = match s.get("until") {
            None | Some(Value::Null) => false,
            Some(Value::Bool(b)) => *b,
            Some(_) => {
                return Err(protocol(format!("hello: {name}: until must be true or false")));
            }
        };
        let automation = match s.get("automation") {
            None | Some(Value::Null) => false,
            Some(Value::String(v)) if v == crate::automation::JUDGE_VALUE => true,
            Some(_) => {
                return Err(protocol(format!(
                    "hello: {name}: automation must be \"{}\"",
                    crate::automation::JUDGE_VALUE
                )));
            }
        };
        sources.push(Caps {
            name: name.to_string(),
            kinds,
            per_channel,
            until,
            automation_judge: automation,
        });
    }
    Ok(Hello {
        adapter: h.get("adapter").map_or_else(String::new, py_str),
        version: h.get("version").map_or_else(String::new, py_str),
        sources,
    })
}

/// `list`'s answer in the shape the daily run keeps (`candidates`, `dropped`, `truncated`, and whatever else the summary carries:
/// `channels`, `held`, ...): candidates, then exactly one summary. D15: a candidate's `last` is null or what
/// [`crate::chatkey::to_utc_iso`] reads, the one parser the daily run compares `last` with. D16: a key is listed once; the summary's
/// `truncated` is true or false, `dropped` an object of non-negative integer counts, `channels` an object of chat message times
/// (`<seconds>.<microseconds>`, what the per-channel marks apply), `held` a list of strings (each absent or null: its default). Any
/// other value is a protocol error naming the field, never read leniently.
pub fn read_listing(msgs: Vec<Map<String, Value>>) -> R<Value> {
    let mut cands = Vec::new();
    let mut keys = std::collections::BTreeSet::new();
    let mut summary: Option<Map<String, Value>> = None;
    for m in msgs {
        if summary.is_some() {
            return Err(protocol("output after the summary"));
        }
        match m.get("type").and_then(Value::as_str) {
            Some("candidate") => {
                let Some(key) = m
                    .get("key")
                    .and_then(Value::as_str)
                    .filter(|k| !k.is_empty() && !k.contains('\n'))
                else {
                    return Err(protocol("a candidate needs a one-line \"key\""));
                };
                if !keys.insert(key.to_string()) {
                    return Err(protocol(format!(
                        "candidate {key}: duplicate key (a key is listed once)"
                    )));
                }
                // AP-1: `last` is required: an ISO time, or null for an item without a known last activity
                match m.get("last") {
                    Some(Value::Null) => {}
                    Some(Value::String(l)) if crate::chatkey::to_utc_iso(l).is_some() => {}
                    _ => {
                        return Err(protocol(format!(
                            "candidate {key}: \"last\" must be an ISO time or null"
                        )));
                    }
                }
                let mut c = m;
                c.remove("type");
                cands.push(Value::Object(c));
            }
            Some("summary") => summary = Some(m),
            t => return Err(protocol(format!("list: unexpected {t:?}"))),
        }
    }
    let mut out = summary.ok_or_else(|| protocol("list ended without a summary"))?;
    check_summary(&out)?;
    out.remove("type");
    for k in ["dropped", "truncated", "channels", "held"] {
        if out.get(k) == Some(&Value::Null) {
            out.remove(k);
        }
    }
    out.insert("candidates".into(), Value::Array(cands));
    out.entry("dropped").or_insert_with(|| json!({}));
    out.entry("truncated").or_insert(json!(false));
    Ok(Value::Object(out))
}

/// D16: the summary fields the run reads, each of its one type (null: absent).
fn check_summary(m: &Map<String, Value>) -> R<()> {
    let present = |k: &str| m.get(k).filter(|v| !v.is_null());
    if present("truncated").is_some_and(|v| !v.is_boolean()) {
        return Err(protocol("summary: \"truncated\" must be true or false"));
    }
    if present("dropped").is_some_and(|v| {
        v.as_object()
            .is_none_or(|o| o.values().any(|n| n.as_u64().is_none()))
    }) {
        return Err(protocol(
            "summary: \"dropped\" must be an object of counts (reason -> non-negative integer)",
        ));
    }
    if present("channels").is_some_and(|v| {
        v.as_object().is_none_or(|o| {
            o.values()
                .any(|t| t.as_str().and_then(crate::chatkey::ts_key).is_none())
        })
    }) {
        return Err(protocol(
            "summary: \"channels\" must be an object of chat message times (channel -> \"<seconds>.<microseconds>\")",
        ));
    }
    if present("held").is_some_and(|v| v.as_array().is_none_or(|a| a.iter().any(|c| !c.is_string()))) {
        return Err(protocol(
            "summary: \"held\" must be a list of channel names (strings)",
        ));
    }
    Ok(())
}

fn tail(stderr: &str, default: &str) -> String {
    let t = stderr.trim();
    if t.is_empty() {
        return default.to_string();
    }
    let last: String = t.lines().last().unwrap_or(t).chars().take(300).collect();
    last
}

/// The error codes of the protocol.
pub const ERROR_CODES: [&str; 6] = [
    "refused",
    "excluded",
    "not_addressed",
    "automated",
    "usage",
    "failed",
];

fn error_of(e: &Map<String, Value>) -> FetchError {
    let msg = e.get("message").map_or_else(String::new, py_str);
    match e.get("code").and_then(Value::as_str) {
        Some("excluded") => FetchError::Excluded(msg),
        Some("not_addressed") => FetchError::NotAddressed(msg),
        Some("automated") => FetchError::Automated(msg),
        Some("usage") => protocol(msg),
        Some("refused" | "failed") => FetchError::Refused(msg),
        // AP-2: an unknown code is a protocol error, never silently a refusal
        c => protocol(format!(
            "error code {c:?} is not one of {}: {msg}",
            ERROR_CODES.join(", ")
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    /// D53: a test adapter is a shell script run as `/bin/sh <script>`, never executed itself. A script written and then executed
    /// at once fails with ETXTBSY ("Text file busy") when another test thread forks in between: the forked child holds a copy of
    /// the writing thread's descriptor until it execs, and Linux refuses to execute a file open for writing. Writing to a temporary
    /// name and renaming does not help (the child holds the same inode); `/bin/sh` only reads the file.
    fn sh_script(dir: &Path, name: &str, body: &str) -> String {
        let p = dir.join(name);
        std::fs::write(&p, body).unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o644)).unwrap();
        p.to_string_lossy().into_owned()
    }

    /// The adapter of a script of [`sh_script`], with the given `adapter` object fields.
    fn sh_adapter(dir: &Path, name: &str, body: &str, cfg: &Value) -> Adapter {
        let mut c = json!({"type": "command", "argv": ["/bin/sh", sh_script(dir, name, body)]});
        for (k, v) in cfg.as_object().into_iter().flatten() {
            c[k] = v.clone();
        }
        Adapter::from_config(&c).unwrap()
    }

    /// An adapter script answering `hello`, `list` and `fetch` with the given lines.
    fn script(dir: &Path, name: &str, hello: &str, list: &str, fetch: &str) -> Adapter {
        let body = format!(
            "case \"$1\" in\nhello) cat <<'EOF'\n{hello}\nEOF\n;;\nlist) cat <<'EOF'\n{list}\nEOF\n;;\nfetch) cat <<'EOF'\n{fetch}\nEOF\n;;\nesac\n"
        );
        sh_adapter(dir, name, &body, &json!({"timeout_seconds": 5}))
    }

    const HELLO: &str = r#"{"type":"hello","protocol":"tks-source/1","adapter":"t","version":"1","sources":[{"name":"notes","kinds":["email"],"marks":"window","until":false}]}"#;
    const DOC: &str = r#"{"type":"document","meta":{"kind":"email","external_key":"n-1"},"body_html":null}"#;
    const SUMMARY: &str = r#"{"type":"summary","dropped":{"automated":2},"truncated":false}"#;

    fn list(a: &Adapter, d: &Path) -> R<Value> {
        a.list(
            "notes",
            "2030-01-01",
            None,
            d,
            &d.join("known.json"),
            None,
            Some(&d.join("decided.json")),
        )
    }

    /// D53, class `class_test_adapter_scripts_run_while_other_threads_fork`: a test adapter written and started while other test
    /// threads fork and exec (as `cargo test` runs them) always starts: 4 writer threads x 40 scripts of varying size and name, 2
    /// threads spawning short processes meanwhile; every request answers its script's line. The same load with the scripts
    /// executed themselves (mode 0755, `argv` the script) is counted and printed, not asserted (the race is timing-dependent):
    /// that count is how often the old harness failed with ETXTBSY.
    #[test]
    fn class_test_adapter_scripts_run_while_other_threads_fork() {
        let t = tempfile::tempdir().unwrap();
        let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let forkers: Vec<_> = (0..2)
            .map(|_| {
                let stop = stop.clone();
                std::thread::spawn(move || {
                    while !stop.load(std::sync::atomic::Ordering::Relaxed) {
                        let _ = Command::new("/bin/true").stdin(Stdio::null()).status();
                    }
                })
            })
            .collect();
        let run = |direct: bool| -> (usize, Vec<String>) {
            let (busy, bad) = std::thread::scope(|sc| {
                let hs: Vec<_> = (0..4)
                    .map(|w| {
                        let d = t.path().to_path_buf();
                        sc.spawn(move || {
                            let (mut busy, mut bad) = (0usize, Vec::new());
                            for i in 0..40 {
                                let name = format!("{}-{w}-{i}", if direct { "x" } else { "s" });
                                let pad = "#".repeat(i * 97 % 4000);
                                let body = format!("{pad}\necho '{{\"type\":\"document\",\"meta\":{{\"kind\":\"email\",\"external_key\":\"{name}\"}}}}'\n");
                                let a = if direct {
                                    let p = d.join(&name);
                                    std::fs::write(&p, format!("#!/bin/sh\n{body}")).unwrap();
                                    std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
                                    Adapter::from_config(&json!({"type": "command", "argv": [p], "timeout_seconds": 20})).unwrap()
                                } else {
                                    sh_adapter(&d, &name, &body, &json!({"timeout_seconds": 20}))
                                };
                                match a.fetch("notes", "k", &d) {
                                    Ok((m, _)) if m["external_key"] == name.as_str() => {}
                                    Err(e) if e.to_string().contains("Text file busy") => busy += 1,
                                    r => bad.push(format!("{name}: {r:?}")),
                                }
                            }
                            (busy, bad)
                        })
                    })
                    .collect();
                hs.into_iter()
                    .map(|h| h.join().unwrap())
                    .fold((0, Vec::new()), |(b, mut v), (b2, v2)| {
                        v.extend(v2);
                        (b + b2, v)
                    })
            });
            (busy, bad)
        };
        let (busy_direct, _) = run(true);
        let (busy, bad) = run(false);
        stop.store(true, std::sync::atomic::Ordering::Relaxed);
        for f in forkers {
            f.join().unwrap();
        }
        eprintln!(
            "D53: executed scripts: {busy_direct} of 160 refused with ETXTBSY; scripts run by /bin/sh: {busy} of 160"
        );
        assert_eq!((busy, bad), (0, Vec::<String>::new()));
    }

    /// AP-1..AP-4, class `class_adapter_protocol_refuses_malformed_messages`: a good adapter's hello, listing and document are
    /// read; every malformed answer is a protocol error naming what is wrong, never a silent refusal or an accepted listing.
    #[test]
    fn class_adapter_protocol_refuses_malformed_messages() {
        let t = tempfile::tempdir().unwrap();
        let d = t.path();
        let cand = r#"{"type":"candidate","key":"n-1","last":"2030-01-02T10:00:00Z","title":"Notes"}"#;
        let good = script(
            d,
            "good",
            HELLO,
            &format!("{cand}\n{{\"type\":\"log\",\"message\":\"x\"}}\n{SUMMARY}"),
            DOC,
        );
        let h = good.hello(d).unwrap();
        assert!(h.caps_for("notes", "email").is_ok());
        assert!(
            h.caps_for("notes", "ticket")
                .unwrap_err()
                .to_string()
                .contains("kind"),
            "AP-4 kind mismatch"
        );
        assert!(h.caps_for("other", "email").is_err());
        let l = list(&good, d).unwrap();
        assert_eq!(l["candidates"][0]["key"], "n-1");
        assert_eq!(l["dropped"]["automated"], 2);
        let (meta, body) = good.fetch("notes", "n-1", d).unwrap();
        assert_eq!((meta["external_key"].as_str(), body), (Some("n-1"), None));
        let bad_lists: [(&str, &str); 9] = [
            ("not json", "line 1 is not one JSON object"),
            (r#"{"type":"bogus"}"#, "unknown type"),
            (cand, "without a summary"),
            (&format!("{SUMMARY}\n{cand}"), "after the summary"),
            (r#"{"type":"candidate","last":null}"#, "one-line"),
            (r#"{"type":"candidate","key":"k"}"#, "\"last\""),
            (r#"{"type":"candidate","key":"k","last":"yesterday"}"#, "\"last\""),
            (r#"{"type":"error","code":"oops","message":"m"}"#, "is not one of"),
            ("[1, 2]", "not one JSON object"),
        ];
        for (i, (body, want)) in bad_lists.iter().enumerate() {
            let a = script(d, &format!("bad{i}"), HELLO, body, DOC);
            let e = list(&a, d).unwrap_err().to_string();
            assert!(e.contains(want), "variant {i}: {e}");
        }
        // near misses: a null `last` and every known error code are accepted as such
        let a = script(
            d,
            "nulllast",
            HELLO,
            &format!("{{\"type\":\"candidate\",\"key\":\"k\",\"last\":null}}\n{SUMMARY}"),
            DOC,
        );
        assert!(list(&a, d).is_ok());
        for (code, want) in [
            ("excluded", "Excluded"),
            ("not_addressed", "NotAddressed"),
            ("automated", "Automated"),
            ("refused", "Refused"),
        ] {
            let a = script(
                d,
                &format!("e-{code}"),
                HELLO,
                SUMMARY,
                &format!("{{\"type\":\"error\",\"code\":\"{code}\",\"message\":\"m\"}}"),
            );
            let e = a.fetch("notes", "k", d).unwrap_err();
            assert!(format!("{e:?}").starts_with(want), "{code}: {e:?}");
        }
    }

    /// D16, class `class_adapter_protocol_refuses_mistyped_fields`: every protocol field the run reads has one type, and an answer
    /// with another is a protocol error naming the field, never a lenient reading: a key listed twice (the second take would
    /// answer the first outcome), a summary `truncated` / `dropped` / `channels` / `held` of another type (a `channels` value that
    /// is no message time would never move its channel's mark), a hello `marks` / `until` / `kinds` / `sources` of another type,
    /// and a timeout of the `adapter` object that is not a positive integer (refused when the source is loaded). Near misses:
    /// each field's good values, `null` for an optional field, keys that differ only in case, unknown extra fields.
    #[test]
    #[allow(clippy::too_many_lines)] // one table per message
    fn class_adapter_protocol_refuses_mistyped_fields() {
        let t = tempfile::tempdir().unwrap();
        let d = t.path();
        let c = |k: &str, last: &str| {
            format!(r#"{{"type":"candidate","key":"{k}","last":"{last}","title":"Quarrel ledger"}}"#)
        };
        let (a1, a2) = (
            c("q-301", "2029-05-06T08:10:00Z"),
            c("q-302", "2030-11-21T17:45:00-08:00"),
        );
        let sum = |fields: &str| format!(r#"{{"type":"summary"{fields}}}"#);
        // (name, candidate lines, summary fields, refused with this text or accepted)
        let lists: Vec<(&str, String, String, Option<&str>)> = vec![
            (
                "dup first",
                format!("{a1}\n{a1}\n{a2}"),
                sum(""),
                Some("q-301: duplicate key"),
            ),
            (
                "dup last, other last",
                format!("{a1}\n{a2}\n{}", c("q-301", "2031-01-02T03:04:05Z")),
                sum(""),
                Some("q-301: duplicate key"),
            ),
            (
                "dup chat key",
                format!(
                    "{}\n{}",
                    c("sl-C0TAMSIN01-1900000000.000100", "2030-03-04"),
                    c("sl-C0TAMSIN01-1900000000.000100", "2030-03-05")
                ),
                sum(""),
                Some("duplicate key"),
            ),
            (
                "truncated string",
                a1.clone(),
                sum(r#","truncated":"false""#),
                Some("\"truncated\" must be true or false"),
            ),
            (
                "truncated number",
                a1.clone(),
                sum(r#","truncated":1"#),
                Some("\"truncated\" must be true or false"),
            ),
            (
                "dropped list",
                a1.clone(),
                sum(r#","dropped":["automated"]"#),
                Some("\"dropped\" must be an object of counts"),
            ),
            (
                "dropped negative",
                a1.clone(),
                sum(r#","dropped":{"automated":-2}"#),
                Some("\"dropped\" must be an object of counts"),
            ),
            (
                "dropped string count",
                a1.clone(),
                sum(r#","dropped":{"known_unchanged":"3"}"#),
                Some("\"dropped\" must be an object of counts"),
            ),
            (
                "dropped fraction",
                a1.clone(),
                sum(r#","dropped":{"automated":1.5}"#),
                Some("\"dropped\" must be an object of counts"),
            ),
            (
                "channels iso",
                a1.clone(),
                sum(r#","channels":{"C0TAMSIN01":"2030-02-18T14:02:11Z"}"#),
                Some("\"channels\" must be an object of chat message times"),
            ),
            (
                "channels number",
                a1.clone(),
                sum(r#","channels":{"C0TAMSIN01":1900000000}"#),
                Some("\"channels\" must be an object of chat message times"),
            ),
            (
                "channels list",
                a1.clone(),
                sum(r#","channels":["C0TAMSIN01"]"#),
                Some("\"channels\" must be an object of chat message times"),
            ),
            (
                "held string",
                a1.clone(),
                sum(r#","held":"C0ORRIN002""#),
                Some("\"held\" must be a list of channel names"),
            ),
            (
                "held number",
                a1.clone(),
                sum(r#","held":["C0ORRIN002",7]"#),
                Some("\"held\" must be a list of channel names"),
            ),
            // near misses
            (
                "good",
                format!("{a1}\n{a2}"),
                sum(r#","dropped":{"automated":2,"known_unchanged":0},"truncated":true"#),
                None,
            ),
            (
                "keys differ in case",
                format!("{a1}\n{}", c("Q-301", "2029-05-06T08:10:00Z")),
                sum(""),
                None,
            ),
            (
                "nulls",
                a1.clone(),
                sum(r#","dropped":null,"truncated":null,"channels":null,"held":null"#),
                None,
            ),
            (
                "per channel",
                a1.clone(),
                sum(
                    r#","channels":{"C0TAMSIN01":"1900000531.000100","C0ORRIN002":"1900000600"},"held":["C0ORRIN002"],"scanned_pages":4"#,
                ),
                None,
            ),
            ("no candidates", String::new(), sum(r#","truncated":false"#), None),
        ];
        let mut bad: Vec<String> = Vec::new();
        for (i, (name, cands, summary, want)) in lists.iter().enumerate() {
            let body = if cands.is_empty() {
                summary.clone()
            } else {
                format!("{cands}\n{summary}")
            };
            let a = script(d, &format!("l{i}"), HELLO, &body, DOC);
            match (list(&a, d), want) {
                (Ok(_), None) => {}
                (Err(e), Some(w))
                    if e.to_string().contains("adapter protocol:") && e.to_string().contains(w) => {}
                (r, w) => bad.push(format!("list {name}: got {r:?}, want {w:?}")),
            }
        }
        let good = script(
            d,
            "lgood",
            HELLO,
            &format!("{a1}\n{a2}\n{}", sum(r#","dropped":null,"truncated":null"#)),
            DOC,
        );
        match list(&good, d) {
            Ok(l) if (&l["dropped"], &l["truncated"]) == (&json!({}), &json!(false)) => {}
            r => bad.push(format!("list nulls: not read as the defaults: {r:?}")),
        }
        let src = |extra: &str| {
            format!(
                r#"{{"type":"hello","protocol":"tks-source/1","adapter":"t","version":"1","sources":[{{"name":"notes","kinds":["email"]{extra}}}]}}"#
            )
        };
        let hellos: Vec<(&str, String, Option<&str>)> = vec![
            (
                "marks number",
                src(r#","marks":7"#),
                Some("notes: marks must be window or per_channel"),
            ),
            (
                "marks boolean",
                src(r#","marks":true"#),
                Some("notes: marks must be window or per_channel"),
            ),
            (
                "marks word",
                src(r#","marks":"daily""#),
                Some("notes: marks must be window or per_channel"),
            ),
            (
                "until string",
                src(r#","until":"yes""#),
                Some("notes: until must be true or false"),
            ),
            (
                "until number",
                src(r#","until":1"#),
                Some("notes: until must be true or false"),
            ),
            (
                "kinds string",
                src(r#","kinds":"email""#).replace(r#""kinds":["email"],"#, ""),
                Some("notes: kinds must be a list of strings"),
            ),
            (
                "kinds number",
                src("").replace(r#"["email"]"#, r#"["email",3]"#),
                Some("notes: kinds must be a list of strings"),
            ),
            (
                "sources object",
                r#"{"type":"hello","protocol":"tks-source/1","sources":{"name":"notes"}}"#.to_string(),
                Some("\"sources\" must be a list"),
            ),
            // near misses
            ("window", src(r#","marks":"window","until":true"#), None),
            (
                "per channel",
                src(r#","marks":"per_channel","until":false,"automation":"judge""#),
                None,
            ),
            (
                "nulls",
                src(r#","marks":null,"until":null,"automation":null,"extra":{"x":1}"#),
                None,
            ),
            (
                "no sources",
                r#"{"type":"hello","protocol":"tks-source/1","sources":null}"#.to_string(),
                None,
            ),
        ];
        for (i, (name, hello, want)) in hellos.iter().enumerate() {
            let a = script(d, &format!("h{i}"), hello, SUMMARY, DOC);
            match (a.hello(d), want) {
                (Ok(_), None) => {}
                (Err(e), Some(w))
                    if e.to_string().contains("adapter protocol:") && e.to_string().contains(w) => {}
                (r, w) => bad.push(format!("hello {name}: got {r:?}, want {w:?}")),
            }
        }
        match script(
            d,
            "hpc",
            &src(r#","marks":"per_channel","until":true"#),
            SUMMARY,
            DOC,
        )
        .hello(d)
        {
            Ok(h) if h.sources[0].per_channel && h.sources[0].until => {}
            r => bad.push(format!("hello per_channel until: {r:?}")),
        }
        let timeouts: Vec<(&str, Value, bool)> = vec![
            ("timeout_seconds", json!(0), false),
            ("timeout_seconds", json!(-30), false),
            ("timeout_seconds", json!("30"), false),
            ("timeout_seconds", json!(2.5), false),
            ("hello_timeout_seconds", json!(true), false),
            ("list_timeout_seconds", json!([60]), false),
            ("fetch_timeout_seconds", json!("x"), false),
            ("timeout_seconds", json!(30), true),
            ("hello_timeout_seconds", json!(null), true),
            ("fetch_timeout_seconds", json!(1), true),
        ];
        for (k, v, ok) in &timeouts {
            let mut cfg = json!({"type": "command", "argv": ["/bin/true"]});
            cfg[*k] = v.clone();
            let r = Adapter::from_config(&cfg);
            let named = r
                .as_ref()
                .err()
                .is_some_and(|e| e.to_string().contains(&format!("{k} must be a positive integer")));
            if r.is_ok() != *ok || (!ok && !named) {
                bad.push(format!("from_config {k} = {v}: got {r:?}, want ok {ok}"));
            }
        }
        let a = Adapter::from_config(
            &json!({"type": "command", "argv": ["/bin/true"], "timeout_seconds": 40,
            "hello_timeout_seconds": 5}),
        )
        .unwrap();
        if (a.hello_timeout, a.list_timeout, a.fetch_timeout)
            != (
                Duration::from_secs(5),
                Duration::from_secs(40),
                Duration::from_secs(40),
            )
        {
            bad.push(format!("timeouts {a:?}"));
        }
        // the source loader refuses it too, naming the source
        let e = crate::sources::sources(&json!({"sources": [{"name": "notes", "kind": "email",
            "adapter": {"type": "command", "argv": ["/bin/true"], "timeout_seconds": "30"}}]}))
        .err()
        .map(|e| e.to_string());
        if !e
            .as_deref()
            .is_some_and(|e| e.contains("notes") && e.contains("timeout_seconds must be a positive integer"))
        {
            bad.push(format!("sources: got {e:?}"));
        }
        assert!(
            bad.is_empty(),
            "{} mistyped answers read leniently:\n{}",
            bad.len(),
            bad.join("\n")
        );
    }

    /// AP-5, class `class_adapter_protocol_versions_timeouts_and_exit_codes`: a hello of another protocol major is refused; a
    /// request that outlives its timeout is killed and refused; an exit code without an error line maps to its meaning.
    #[test]
    fn class_adapter_protocol_versions_timeouts_and_exit_codes() {
        let t = tempfile::tempdir().unwrap();
        let d = t.path();
        let v2 = script(
            d,
            "v2",
            &HELLO.replace("tks-source/1", "tks-source/2"),
            SUMMARY,
            DOC,
        );
        assert!(v2.hello(d).unwrap_err().to_string().contains("tks-source/2"));
        let mut slow = sh_adapter(d, "slow", "sleep 30\n", &json!({}));
        slow.hello_timeout = Duration::from_millis(300);
        let t0 = Instant::now();
        assert!(slow.hello(d).unwrap_err().to_string().contains("timed out"));
        assert!(t0.elapsed() < Duration::from_secs(10));
        for (code, want) in [
            (2, "Refused"),
            (4, "Excluded"),
            (6, "NotAddressed"),
            (7, "Automated"),
            (9, "Refused"),
        ] {
            let a = sh_adapter(
                d,
                &format!("exit{code}"),
                &format!("echo reason >&2\nexit {code}\n"),
                &json!({}),
            );
            let e = a.fetch("notes", "k", d).unwrap_err();
            assert!(format!("{e:?}").starts_with(want), "exit {code}: {e:?}");
        }
        // AP-6: output over the cap ends the request at once with that reason, not at the timeout
        let mut flood = sh_adapter(
            d,
            "flood",
            "while :; do echo '{\"type\":\"log\",\"message\":\"xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx\"}'; done\n",
            &json!({"timeout_seconds": 60}),
        );
        flood.max_output = 100_000;
        let t0 = Instant::now();
        let e = flood.fetch("notes", "k", d).unwrap_err().to_string();
        assert!(e.contains("more than 100000 bytes"), "{e}");
        assert!(t0.elapsed() < Duration::from_secs(20), "{:?}", t0.elapsed());
        // AP-7: a process the adapter started keeps its output open after it exits: bounded by the timeout, then the whole group ends
        let mut orphan = sh_adapter(d, "orphan", &format!("(sleep 60) &\necho '{DOC}'\n"), &json!({}));
        orphan.fetch_timeout = Duration::from_secs(2);
        let t0 = Instant::now();
        let e = orphan.fetch("notes", "k", d).unwrap_err().to_string();
        assert!(e.contains("output stayed open"), "{e}");
        assert!(t0.elapsed() < Duration::from_secs(15), "{:?}", t0.elapsed());
        assert!(Adapter::from_config(&json!({"type": "command", "argv": []})).is_err());
        assert!(Adapter::from_config(&json!({"type": "command", "argv": ["x", 1]})).is_err());
    }
}
