//! WP12 class tests of the daily run lock (D09, D10, D11). Every `begin`, `next`, `answer` and `drain` here is a real process: the
//! test binary runs itself again with [`CHILD`] set, and that child calls `tks daily` / `tks agent` (`daily::main`, `cli::main`) and
//! exits with its code, so the races are between processes, as between two agent sessions, not threads of one process.

use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const CHILD: &str = "TKS_RUN_LOCK_CHILD";
const HOUR: f64 = 3600.0;

/// What a failing-begin case undoes before the next `begin`.
type Undo = Box<dyn Fn(&World)>;

/// The child entry point: a no-op unless [`CHILD`] holds `{"tool": "daily"|"agent", "argv": [...], "start_ms": T?}`; then it waits
/// for the wall clock to reach `start_ms` (the start barrier of a race), runs the command and exits with its code.
#[test]
fn run_lock_child_process() {
    let Ok(spec) = std::env::var(CHILD) else {
        return;
    };
    let v: Value = serde_json::from_str(&spec).unwrap_or_else(|_| json!({}));
    let argv: Vec<String> = v["argv"]
        .as_array()
        .map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect())
        .unwrap_or_default();
    if let Some(t) = v["start_ms"].as_u64() {
        while now_ms() < t {
            std::hint::spin_loop();
        }
    }
    let code = if v["tool"] == "agent" {
        crate::cli::main(&argv)
    } else {
        crate::daily::main(&argv)
    };
    std::process::exit(i32::from(code));
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(0))
}

fn spawn(tool: &str, argv: &[String], start_ms: Option<u64>, env: &[(&str, &str)]) -> std::process::Child {
    let exe = std::env::current_exe().unwrap();
    let mut c = Command::new(exe);
    c.args([
        "--exact",
        "class_run_lock::run_lock_child_process",
        "--nocapture",
        "--test-threads",
        "1",
        "-q",
    ])
    .env(
        CHILD,
        json!({"tool": tool, "argv": argv, "start_ms": start_ms}).to_string(),
    )
    .env_remove("TKS_FIXED_NOW")
    .stdin(Stdio::null())
    .stdout(Stdio::piped())
    .stderr(Stdio::piped());
    for (k, v) in env {
        c.env(k, v);
    }
    c.spawn().unwrap()
}

/// (exit code, stdout, stderr) of a finished child.
fn wait(c: std::process::Child) -> (i32, String, String) {
    let o = c.wait_with_output().unwrap();
    (
        o.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&o.stdout).into_owned(),
        String::from_utf8_lossy(&o.stderr).into_owned(),
    )
}

fn run(tool: &str, argv: &[String], env: &[(&str, &str)]) -> (i32, String, String) {
    wait(spawn(tool, argv, None, env))
}

/// The JSON object `tks daily` printed (the child's stdout also carries the test harness's lines).
fn printed(out: &str) -> Value {
    let lines: Vec<&str> = out.lines().collect();
    for start in 0..lines.len() {
        if lines[start].starts_with('{') {
            if let Ok(v) = serde_json::from_str::<Value>(&lines[start..].join("\n")) {
                return v;
            }
            for end in (start + 1..=lines.len()).rev() {
                if let Ok(v) = serde_json::from_str::<Value>(&lines[start..end].join("\n")) {
                    return v;
                }
            }
        }
    }
    json!({})
}

struct World {
    _t: tempfile::TempDir,
    ws: PathBuf,
    bk: PathBuf,
    cfg: PathBuf,
}

impl World {
    fn new() -> Self {
        let t = tempfile::tempdir().unwrap();
        let ws = t.path().join("ws");
        let mut pol = tks_workspace::WorkspacePolicies::default();
        pol.auto_promotion.enabled = false;
        let w = tks_workspace::Workspace::create(&ws, Some("t"), Some(pol), None, false, None).unwrap();
        drop(w.open_store_raw(false).unwrap());
        std::fs::create_dir_all(ws.join("inbox").join("design")).unwrap();
        let cfg = ws.join("tks-agent.toml");
        std::fs::write(
            &cfg,
            format!(
                "workspace = \"{}\"\n\n[transport]\ntype = \"command\"\nargv = [\"false\"]\nprompt_via = \"stdin\"\ntimeout_seconds = 5\nlocal = true\n\n[drain]\nworkers = 1\nbackoff_base_seconds = 0\nbackoff_max_seconds = 0\npoll_seconds = 0\n",
                ws.display()
            ),
        )
        .unwrap();
        set_mode(&cfg, 0o600);
        let bk = t.path().join("bk");
        Self { _t: t, ws, bk, cfg }
    }

    fn lock(&self) -> PathBuf {
        self.ws.join("out").join(".daily.lock")
    }

    fn runs(&self) -> PathBuf {
        self.ws.join("out").join("daily-runs")
    }

    fn daily(&self, cmd: &[&str]) -> Vec<String> {
        let mut v: Vec<String> = [
            "--workspace",
            &self.ws.to_string_lossy(),
            "--config",
            &self.cfg.to_string_lossy(),
            "--backup-dest",
            &self.bk.to_string_lossy(),
            "--keep",
            "2",
            "--pull-lock-wait",
            "5",
        ]
        .iter()
        .map(|s| (*s).to_string())
        .collect();
        v.extend(cmd.iter().map(|s| (*s).to_string()));
        v
    }

    fn begin(&self) -> Vec<String> {
        self.daily(&["begin", "--lock-max-age-hours", "3"])
    }

    fn agent(&self, cmd: &[&str]) -> Vec<String> {
        let mut v = vec!["--config".to_string(), self.cfg.to_string_lossy().into_owned()];
        v.extend(cmd.iter().map(|s| (*s).to_string()));
        v
    }

    /// A run directory holding an open run `id` (as `begin` leaves it), with its answerer ids.
    fn open_run(&self, id: &str) {
        let d = self.runs().join(id);
        std::fs::create_dir_all(&d).unwrap();
        let st = json!({"run_id": id, "status": "open", "started": "2030-03-22T23:30:00Z", "workspace": self.ws.to_string_lossy(),
                        "items": {}, "docs": [], "sources": {}, "windows": {"design": null}, "max_items": 15, "resumed": 0,
                        "answerers": {"extractor": format!("daily-{id}-x"), "reviewer": format!("daily-{id}-r")},
                        "source_names": ["design"], "source_meta": []});
        std::fs::write(d.join("state.json"), st.to_string()).unwrap();
    }

    fn finished_run(&self, id: &str) {
        let d = self.runs().join(id);
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(
            d.join("state.json"),
            json!({"run_id": id, "status": "finished"}).to_string(),
        )
        .unwrap();
    }

    /// The run lock of `id` as a dead session left it, `age_h` hours old; `pad` bytes of extra fields (a bigger lock record, which
    /// widens the window between a `begin` reading the stale lock and removing it, as a slow disk does).
    fn put_lock(&self, id: &str, age_h: f64, pad: usize) {
        std::fs::create_dir_all(self.lock().parent().unwrap()).unwrap();
        let body = json!({"run_id": id, "pid": 999_999_999u64, "host": "tamsin-01", "at": "2030-03-22T20:30:00Z", "note": "x".repeat(pad)});
        std::fs::write(self.lock(), body.to_string()).unwrap();
        age(&self.lock(), age_h);
    }

    fn lock_run(&self) -> Option<String> {
        let t = std::fs::read_to_string(self.lock()).ok()?;
        serde_json::from_str::<Value>(&t).ok()?["run_id"]
            .as_str()
            .map(str::to_string)
    }

    fn lock_age_h(&self) -> Option<f64> {
        let m = std::fs::metadata(self.lock()).ok()?.modified().ok()?;
        #[allow(clippy::cast_precision_loss)]
        Some(
            SystemTime::now()
                .duration_since(m)
                .map_or(0.0, |d| d.as_secs_f64())
                / 3600.0,
        )
    }

    /// The runs whose `state.json` says `open`, with their `resumed` counts.
    fn open_runs(&self) -> Vec<(String, i64)> {
        let mut v: Vec<(String, i64)> = std::fs::read_dir(self.runs())
            .map(|rd| {
                rd.flatten()
                    .filter_map(|e| {
                        let t = std::fs::read_to_string(e.path().join("state.json")).ok()?;
                        let s: Value = serde_json::from_str(&t).ok()?;
                        (s["status"] == "open").then(|| {
                            (
                                s["run_id"].as_str().unwrap_or("").to_string(),
                                s["resumed"].as_i64().unwrap_or(0),
                            )
                        })
                    })
                    .collect()
            })
            .unwrap_or_default();
        v.sort();
        v
    }
}

fn age(p: &Path, hours: f64) {
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let back = Duration::from_secs((hours * HOUR) as u64);
    let f = std::fs::OpenOptions::new().append(true).open(p).unwrap();
    f.set_modified(SystemTime::now() - back).unwrap();
}

fn set_mode(p: &Path, mode: u32) {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(p, std::fs::Permissions::from_mode(mode)).unwrap();
}

/// D09 (#1, #2), class `class_stale_lock_is_taken_over_by_one_begin`: N = 2..4 `begin` processes start at one instant on a run
/// lock untouched for 4 h (older than `--lock-max-age-hours 3`); exactly one takes it over (exit 0) and every other one is `locked`
/// (exit 3); afterwards the lock names the winner's run and exactly one run is open. The worlds: the dead run is open (every begin
/// chooses to resume it: it is resumed once), finished, or gone (every begin chooses a new run of the same second), the lock record
/// small or large, run ids of 2029-2031. Each world is raced several times. Near misses: a lock 2 h old (every begin is `locked`,
/// the lock is unchanged) and no lock at all (one begin starts the run, the rest are `locked`).
#[test]
fn class_stale_lock_is_taken_over_by_one_begin() {
    let ids = ["20291107T081502Z", "20300322T233000Z-2", "20311231T235959Z"];
    let mut failures = Vec::new();
    let mut variants = 0;
    for (v, dead) in ids.iter().enumerate() {
        for world in ["open", "finished", "gone"] {
            for n in 2..=4usize {
                for trial in 0..3usize {
                    variants += 1;
                    let w = World::new();
                    match world {
                        "open" => w.open_run(dead),
                        "finished" => w.finished_run(dead),
                        _ => {}
                    }
                    let pad = if (v + trial) % 2 == 0 { 64 } else { 8_000_000 };
                    w.put_lock(dead, 4.0, pad);
                    let start = now_ms() + 1500;
                    let kids: Vec<_> = (0..n)
                        .map(|_| spawn("daily", &w.begin(), Some(start), &[]))
                        .collect();
                    let res: Vec<(i32, String, String)> = kids.into_iter().map(wait).collect();
                    let codes: Vec<i32> = res.iter().map(|r| r.0).collect();
                    let won: Vec<&(i32, String, String)> = res.iter().filter(|r| r.0 == 0).collect();
                    let tag = format!("{dead}/{world}/n{n}/t{trial}/pad{pad}");
                    if won.len() != 1 || codes.iter().filter(|c| **c == 3).count() != n - 1 {
                        failures.push(format!("{tag}: exit codes {codes:?} (want one 0, the rest 3)"));
                        continue;
                    }
                    let got = printed(&won[0].1);
                    let rid = got["run_id"].as_str().unwrap_or("").to_string();
                    if w.lock_run().as_deref() != Some(rid.as_str()) {
                        failures.push(format!(
                            "{tag}: the lock names {:?}, the winner ran {rid}",
                            w.lock_run()
                        ));
                    }
                    let open = w.open_runs();
                    let want_resume = world == "open";
                    if open.len() != 1
                        || open[0].0 != rid
                        || (want_resume && (rid != *dead || open[0].1 != 1))
                    {
                        failures.push(format!(
                            "{tag}: open runs {open:?}, winner {rid} (resume of {dead}: {want_resume})"
                        ));
                    }
                }
            }
        }
    }
    // near miss: a live lock (2 h < 3 h) is never taken over, by any number of begins
    for (v, live) in ids.iter().enumerate() {
        let w = World::new();
        w.open_run(live);
        w.put_lock(live, 2.0, 64 + v);
        let before = std::fs::read(w.lock()).unwrap();
        let start = now_ms() + 300;
        let kids: Vec<_> = (0..3)
            .map(|_| spawn("daily", &w.begin(), Some(start), &[]))
            .collect();
        let codes: Vec<i32> = kids.into_iter().map(|k| wait(k).0).collect();
        assert_eq!(codes, vec![3, 3, 3], "{live}: a live lock");
        assert_eq!(
            std::fs::read(w.lock()).unwrap(),
            before,
            "{live}: the live lock changed"
        );
        assert_eq!(w.open_runs(), vec![((*live).to_string(), 0)], "{live}");
    }
    // near miss: no lock and no run: one begin starts a run, the others are locked
    for n in 2..=3usize {
        let w = World::new();
        let start = now_ms() + 300;
        let kids: Vec<_> = (0..n)
            .map(|_| spawn("daily", &w.begin(), Some(start), &[]))
            .collect();
        let codes: Vec<i32> = kids.into_iter().map(|k| wait(k).0).collect();
        assert_eq!(
            codes.iter().filter(|c| **c == 0).count(),
            1,
            "no lock, n{n}: {codes:?}"
        );
        assert_eq!(w.open_runs().len(), 1, "no lock, n{n}");
    }
    assert!(variants >= 6);
    assert!(
        failures.is_empty(),
        "{} of {variants} races broke the single holder:\n{}",
        failures.len(),
        failures.join("\n")
    );
}

/// D10 (#3), class `class_every_failing_begin_releases_the_lock`: every way `begin` refuses or fails leaves no run lock of its own
/// behind (a lock that was there before it is left as it was), so the next `begin` is not `locked` for the takeover age. The paths:
/// a site profile missing for an adapter source, an unreadable source config, a workspace check that fails, a backup that fails,
/// the new run's directory name already taken (a same-second run id, D42's case, as a dangling link that D42's id choice does not
/// see), a run root it cannot write, the resumed run's state it cannot save, and a writable server holding the workspace lock (the
/// lock-fix refusal). Each with and without a stale lock of an earlier dead run. After each, the obstacle is removed and `begin`
/// succeeds. Near miss: a `begin` that succeeds holds the lock (exit 0, the lock names its run).
#[test]
#[allow(clippy::too_many_lines)]
fn class_every_failing_begin_releases_the_lock() {
    let paths = [
        "site_profile",
        "source_config",
        "check",
        "backup",
        "same_second",
        "run_root",
        "resume_save",
        "server",
    ];
    let mut failures = Vec::new();
    for (v, path) in paths.iter().enumerate() {
        for with_stale in [false, true] {
            let w = World::new();
            let dead = ["20290412T233000Z", "20300322T233000Z", "20311107T081502Z"][v % 3];
            let mut fixed_now: Vec<(&str, String)> = Vec::new();
            let mut holder = None;
            let mut undo: Vec<Undo> = Vec::new();
            match *path {
                "site_profile" => {
                    std::fs::create_dir_all(w.ws.join("config")).unwrap();
                    std::fs::write(
                        w.ws.join("config").join("pull_sources.json"),
                        json!({"sources": [{"name": "mail", "kind": "email", "adapter": {"type": "command", "argv": ["false"]}}]})
                            .to_string(),
                    )
                    .unwrap();
                    undo.push(Box::new(|w: &World| {
                        std::fs::remove_file(w.ws.join("config").join("pull_sources.json")).unwrap();
                    }));
                }
                "source_config" => {
                    std::fs::create_dir_all(w.ws.join("config")).unwrap();
                    std::fs::write(w.ws.join("config").join("pull_sources.json"), "{\"sources\": [").unwrap();
                    undo.push(Box::new(|w: &World| {
                        std::fs::remove_file(w.ws.join("config").join("pull_sources.json")).unwrap();
                    }));
                }
                "check" => {
                    let db = tks_workspace::Workspace::open(&w.ws, true, None).unwrap().db_path;
                    let keep = std::fs::read(&db).unwrap();
                    std::fs::write(&db, b"this is not a database at all, the Quarrel ledger 2030").unwrap();
                    undo.push(Box::new(move |_w: &World| std::fs::write(&db, &keep).unwrap()));
                }
                "backup" => {
                    std::fs::write(&w.bk, b"a file where the backup folder goes").unwrap();
                    undo.push(Box::new(|w: &World| std::fs::remove_file(&w.bk).unwrap()));
                }
                "same_second" => {
                    // a finished run of this second (as `finish` leaves it), then the name `<stamp>-2` that the next begin of that
                    // second picks (D42) is taken before its directory is made
                    let stamp = [
                        "2029-04-12T23:30:00Z",
                        "2030-03-22T23:30:00Z",
                        "2031-11-07T08:15:02Z",
                    ][v % 3];
                    fixed_now.push(("TKS_FIXED_NOW", stamp.to_string()));
                    let first = stamp.replace(['-', ':'], "");
                    w.finished_run(&first);
                    std::os::unix::fs::symlink(w.ws.join("gone-2030"), w.runs().join(format!("{first}-2")))
                        .unwrap();
                    undo.push(Box::new(move |w: &World| {
                        std::fs::remove_file(w.runs().join(format!("{first}-2"))).unwrap();
                    }));
                }
                "run_root" => {
                    std::fs::create_dir_all(w.runs()).unwrap();
                    set_mode(&w.runs(), 0o500);
                    undo.push(Box::new(|w: &World| set_mode(&w.runs(), 0o700)));
                }
                "resume_save" => {
                    w.open_run(dead);
                    let d = w.runs().join(dead);
                    set_mode(&d.join("state.json"), 0o400);
                    set_mode(&d, 0o500);
                    undo.push(Box::new(move |w: &World| {
                        let d = w.runs().join(dead);
                        set_mode(&d, 0o700);
                        set_mode(&d.join("state.json"), 0o600);
                    }));
                }
                "server" => {
                    let ws = tks_workspace::Workspace::open(&w.ws, false, None).unwrap();
                    let mut g = ws.lock(5.0, 0.05).unwrap();
                    g.record_holder(&json!({"kind": "serve", "pid": std::process::id()}));
                    holder = Some(g);
                }
                _ => unreachable!(),
            }
            // the resumed run's save fails only when there is a stale lock of that run to take over
            if *path == "resume_save" && !with_stale {
                w.put_lock(dead, 4.0, 0);
            } else if with_stale {
                w.put_lock(dead, 4.0, 32);
            }
            let before = std::fs::read(w.lock()).ok();
            let env: Vec<(&str, &str)> = fixed_now.iter().map(|(k, x)| (*k, x.as_str())).collect();
            let (c, o, e) = run("daily", &w.begin(), &env);
            let tag = format!("{path}/stale={with_stale}");
            if c == 0 {
                failures.push(format!("{tag}: begin succeeded: {o}"));
            }
            let after = std::fs::read(w.lock()).ok();
            let foreign = before.is_some() && after == before;
            if after.is_some() && !foreign {
                failures.push(format!(
                    "{tag}: exit {c}, the failing begin left a run lock naming {:?} ({})",
                    w.lock_run(),
                    printed(&o)
                ));
            }
            let _ = e;
            drop(holder);
            for u in &undo {
                u(&w);
            }
            // the next begin (obstacle gone) is not locked by the failed one
            let (c2, o2, e2) = run("daily", &w.begin(), &env);
            if c2 != 0 {
                failures.push(format!(
                    "{tag}: the next begin exits {c2}: {} {}",
                    printed(&o2),
                    e2.lines().last().unwrap_or("")
                ));
            } else {
                let rid = printed(&o2)["run_id"].as_str().unwrap_or("").to_string();
                if w.lock_run().as_deref() != Some(rid.as_str()) {
                    failures.push(format!(
                        "{tag}: the next begin ran {rid} but the lock names {:?}",
                        w.lock_run()
                    ));
                }
            }
        }
    }
    assert!(
        failures.is_empty(),
        "{} failing begins:\n{}",
        failures.len(),
        failures.join("\n")
    );
}

/// D11 (#4), class `class_extraction_commands_keep_the_run_lock_fresh`: `tks agent next` and `answer` under one of the run's answerer
/// ids (`daily-<run>-x` / `-r`, the ids `begin` writes into `answerers`, or one of them with a helper number, `daily-<run>-x-2`),
/// and `tks agent drain --daily-run <run>`, touch the run
/// lock when it names that run, so a lock last touched by a daily step 4 h ago is fresh again and a second session's `begin` is
/// `locked` instead of taking the live run over. Run ids of 2029-2031 with and without D42's `-N` suffix. Near misses: another
/// worker id (`tks-agent-x0`, `daily-<run>-w`, `daily-<run>-w-2`, `daily-<run>`, `daily-<run>-x-`), the answerer ids of another
/// run (with a helper number too), a drain without `--daily-run` or
/// for another run, and no lock at all (nothing creates one): the lock keeps its age, and a stale one is taken over.
#[test]
fn class_extraction_commands_keep_the_run_lock_fresh() {
    let ids = ["20291107T081502Z", "20300322T233000Z-2", "20311231T235959Z-11"];
    let mut failures = Vec::new();
    for (v, id) in ids.iter().enumerate() {
        let other = ["20300101T000000Z", "20291231T120000Z-3", "20310615T090909Z"][v];
        let qdir = format!("q-{v}");
        let x = format!("daily-{id}-x");
        let r = format!("daily-{id}-r");
        let ox = format!("daily-{other}-x");
        let cases: Vec<(String, Vec<String>, bool)> = vec![
            (
                "next extractor".into(),
                vec![
                    "next".into(),
                    "--as".into(),
                    x.clone(),
                    "--role".into(),
                    "extract".into(),
                    "--dir".into(),
                    qdir.clone(),
                ],
                true,
            ),
            (
                "next reviewer".into(),
                vec![
                    "next".into(),
                    "--as".into(),
                    r.clone(),
                    "--role".into(),
                    "review".into(),
                    "--dir".into(),
                    qdir.clone(),
                ],
                true,
            ),
            (
                "answer extractor".into(),
                vec![
                    "answer".into(),
                    "--as".into(),
                    x.clone(),
                    "--dir".into(),
                    qdir.clone(),
                    "missing-answer.json".into(),
                ],
                true,
            ),
            (
                "drain for the run".into(),
                vec!["drain".into(), "--daily-run".into(), (*id).to_string()],
                true,
            ),
            (
                "next other worker".into(),
                vec![
                    "next".into(),
                    "--as".into(),
                    "tks-agent-x0".into(),
                    "--dir".into(),
                    qdir.clone(),
                ],
                false,
            ),
            (
                "next daily-run-w".into(),
                vec![
                    "next".into(),
                    "--as".into(),
                    format!("daily-{id}-w"),
                    "--dir".into(),
                    qdir.clone(),
                ],
                false,
            ),
            (
                "next daily-run".into(),
                vec![
                    "next".into(),
                    "--as".into(),
                    format!("daily-{id}"),
                    "--dir".into(),
                    qdir.clone(),
                ],
                false,
            ),
            (
                "next other run".into(),
                vec![
                    "next".into(),
                    "--as".into(),
                    ox.clone(),
                    "--dir".into(),
                    qdir.clone(),
                ],
                false,
            ),
            ("drain no run".into(), vec!["drain".into()], false),
            (
                "drain other run".into(),
                vec!["drain".into(), "--daily-run".into(), other.to_string()],
                false,
            ),
        ];
        let mut cases = cases;
        let sv = |v: &[&str]| v.iter().map(|x| (*x).to_string()).collect::<Vec<String>>();
        for (name, who, fresh) in [
            ("next helper 2", format!("{x}-2"), true),
            ("next helper 3", format!("{x}-3"), true),
            ("next reviewer helper 2", format!("{r}-2"), true),
            ("next daily-run-w-2", format!("daily-{id}-w-2"), false),
            ("next daily-run-x-", format!("{x}-"), false),
            ("next other run helper", format!("{ox}-2"), false),
        ] {
            cases.push((name.into(), sv(&["next", "--as", &who, "--dir", &qdir]), fresh));
        }
        cases.push((
            "answer helper 2".into(),
            sv(&[
                "answer",
                "--as",
                &format!("{x}-2"),
                "--dir",
                &qdir,
                "missing-answer.json",
            ]),
            true,
        ));
        for (name, args, fresh) in cases {
            let w = World::new();
            w.open_run(id);
            w.put_lock(id, 4.0, 16);
            let argv = w.agent(&args.iter().map(String::as_str).collect::<Vec<_>>());
            let (c, o, e) = run("agent", &argv, &[]);
            let tag = format!("{id}/{name}");
            let a = w.lock_age_h().unwrap_or(-1.0);
            let ok = if fresh { (0.0..0.1).contains(&a) } else { a > 3.9 };
            if !ok {
                failures.push(format!(
                    "{tag}: exit {c}, lock age {a:.2} h, want {}: {} {}",
                    if fresh { "fresh" } else { "4 h" },
                    o.lines().last().unwrap_or(""),
                    e.lines().last().unwrap_or("")
                ));
                continue;
            }
            // a second session's begin: locked while the extraction keeps the lock fresh, a takeover otherwise
            let (c2, o2, _) = run("daily", &w.begin(), &[]);
            let want = if fresh { 3 } else { 0 };
            if c2 != want {
                failures.push(format!(
                    "{tag}: the second begin exits {c2}, want {want}: {}",
                    printed(&o2)
                ));
            }
            if w.lock_run().as_deref() != Some(*id) {
                failures.push(format!(
                    "{tag}: the lock names {:?} after the second begin",
                    w.lock_run()
                ));
            }
        }
        // near miss: no lock at all; the extraction commands create none
        let w = World::new();
        w.open_run(id);
        for args in [
            vec!["next", "--as", x.as_str(), "--dir", qdir.as_str()],
            vec!["drain", "--daily-run", id],
        ] {
            let (c, _, e) = run("agent", &w.agent(&args), &[]);
            if w.lock().exists() {
                failures.push(format!("{id}/no lock/{args:?}: exit {c} created a lock: {e}"));
            }
        }
    }
    assert!(
        failures.is_empty(),
        "{} cases:\n{}",
        failures.len(),
        failures.join("\n")
    );
}

/// D11: which answerer ids name which daily run (the table behind the touches above), D42 run ids with their `-N` included.
#[test]
fn class_extraction_commands_keep_the_run_lock_fresh_ids() {
    let r = crate::daily::run_of_answerer;
    for (id, want) in [
        ("daily-20300322T233000Z-x", Some("20300322T233000Z")),
        ("daily-20300322T233000Z-r", Some("20300322T233000Z")),
        ("daily-20300322T233000Z-x-2", Some("20300322T233000Z")),
        ("daily-20300322T233000Z-r-13", Some("20300322T233000Z")),
        ("daily-20300322T233000Z-2-x", Some("20300322T233000Z-2")),
        ("daily-20300322T233000Z-2-x-3", Some("20300322T233000Z-2")),
        ("daily-20311231T235959Z-11-r", Some("20311231T235959Z-11")),
        ("daily-R-x", Some("R")),
        ("daily-20300322T233000Z", None),
        ("daily-20300322T233000Z-2", None),
        ("daily-20300322T233000Z-w", None),
        ("daily-20300322T233000Z-w-2", None),
        ("daily-20300322T233000Z-x-", None),
        ("daily-20300322T233000Z-x-b", None),
        ("daily--x", None),
        ("tks-agent-x0", None),
        ("nightly-20300322T233000Z-x", None),
    ] {
        assert_eq!(r(id), want, "{id}");
    }
}
