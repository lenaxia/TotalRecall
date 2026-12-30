//! `conformance-rs`: run `conformance/cases/*.jsonl` against the Rust crates and write a result file in the shape of
//! `conformance/results/python-reference.json`.
//!
//! ```text
//! conformance-rs [--repo DIR] [--out FILE] [--only FUNCTION] [--gate FAMILIES|all] [--baseline FILE] [--write-baseline FILE] [--run-quarantined] [--list] [--write-golden] [-v]
//! ```
//!
//! * Intended deviations (`conformance/rust-deviations.json`) and Rust-owned areas (`rust/golden/rust-owned.json`) are applied to a
//!   case's `expected` before comparing (module `deviations`, `conformance/README.md` section 11); either file failing its checks
//!   stops the run (exit 2). `--write-golden` rewrites the golden values of the Rust-owned areas from this run's output.
//!
//! * `--repo` repository root (default: the checkout this binary was built from).
//! * `--gate` comma separated function families (the part before the first dot) whose failures decide the exit status;
//!   default `textnorm,numeric,ids` (milestone M0), `all` for the release gate. Failures of other implemented functions
//!   (work in progress, e.g. the `tks-dates` skeleton) are reported and counted in `summary.function_fail` but do not fail the run.
//! * `--baseline FILE` the ratchet: fail when the pass count of any function in the file went down; `--write-baseline FILE`
//!   writes the current per-function pass counts (`{"function": pass}`), to be committed with the milestone that earned them.
//! * `--out` result file (default `<repo>/rust/conformance-results/rust.json`, git-ignored).
//! * Quarantined cases (`conformance/quarantine.json`) are skipped with their reason unless `--run-quarantined` (then they run
//!   and are reported `quarantined-pass` / `quarantined-fail`; neither fails the run).
//! * Functions without an adapter yet are listed under `summary.not_implemented`; their cases are `skipped` with the
//!   milestone that will implement them. A skipped case fails the *release* gate, never a milestone run.
//! * Cases marked `"layer": "level2"` (the pull tooling above the Level-1 contract, `conformance/README.md` section 1) are not
//!   Level 1: without an adapter they are counted in `summary.level2_skipped` (status `skipped`, reason `level2`), never as not
//!   implemented, and they do not fail the release gate. With an adapter they run like any other case.
//! * Cases tagged `legacy` (the passes file loop, DECISIONS CV-9) never run against Rust: counted in `summary.legacy_skipped`.
//!
//! Exit status 0 when no non-quarantined case of an implemented function failed.

mod adapters;
mod adapters_b;
mod adapters_d;
mod adapters_f;
mod adapters_g;
mod adapters_h;
mod adapters_ha;
mod adapters_he;
mod adapters_hn;
mod adapters_ho;
mod adapters_hr;
mod adapters_hs;
mod adapters_hw;
mod adapters_hx;
mod adapters_i;
mod adapters_k;
mod adapters_kr;
mod adapters_kt;
mod adapters_l;
mod adapters_pkg_a; // R-1 port packages (one file each; see adapters::lookup)
mod adapters_pkg_b;
mod adapters_pkg_c;
mod adapters_pkg_d;
mod adapters_pkg_e;
mod adapters_pkg_f;
mod compare;
mod deviations;
mod jsonl;
mod load;
mod scratch; // TL-1: the process's scratch root

use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

const MAX_ACTUAL: usize = 2000;

#[allow(clippy::struct_excessive_bools)] // one bool per command-line switch
struct Args {
    repo: PathBuf,
    out: Option<PathBuf>,
    only: Option<String>,
    gate: Vec<String>,
    baseline: Option<PathBuf>,
    write_baseline: Option<PathBuf>,
    run_quarantined: bool,
    list: bool,
    verbose: bool,
    write_golden: bool,
}

fn parse_args() -> Result<Args, String> {
    let mut a = Args {
        repo: PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../.."),
        out: None,
        only: None,
        gate: vec!["textnorm".into(), "numeric".into(), "ids".into()],
        baseline: None,
        write_baseline: None,
        run_quarantined: false,
        list: false,
        verbose: false,
        write_golden: false,
    };
    let mut it = std::env::args().skip(1);
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "--repo" => a.repo = PathBuf::from(it.next().ok_or("--repo needs a value")?),
            "--out" => a.out = Some(PathBuf::from(it.next().ok_or("--out needs a value")?)),
            "--only" => a.only = Some(it.next().ok_or("--only needs a value")?),
            "--gate" => {
                a.gate = it.next().ok_or("--gate needs a value")?.split(',').map(str::to_string).collect();
            }
            "--baseline" => a.baseline = Some(PathBuf::from(it.next().ok_or("--baseline needs a value")?)),
            "--write-baseline" => a.write_baseline = Some(PathBuf::from(it.next().ok_or("--write-baseline needs a value")?)),
            "--run-quarantined" => a.run_quarantined = true,
            "--list" => a.list = true,
            "--write-golden" => a.write_golden = true,
            "-v" | "--verbose" => a.verbose = true,
            "-h" | "--help" => return Err("usage: conformance-rs [--repo DIR] [--out FILE] [--only FUNCTION] [--gate FAMILIES|all] [--baseline FILE] [--write-baseline FILE] [--run-quarantined] [--list] [--write-golden] [-v]".into()),
            other => return Err(format!("unknown argument {other}")),
        }
    }
    Ok(a)
}

fn cj(v: &Value) -> String {
    tks_core::ids::canonical_json(v)
}

fn sha256_hex(s: &str) -> String {
    use std::fmt::Write;
    Sha256::digest(s.as_bytes())
        .iter()
        .fold(String::with_capacity(64), |mut acc, b| {
            let _ = write!(acc, "{b:02x}");
            acc
        })
}

/// `{"actual": ...}` when small enough (any size with `TKS_CONF_FULL_ACTUAL=1`, to review a changed case), else digest and size.
fn actual_record(actual: &Value) -> Map<String, Value> {
    let s = cj(actual);
    let mut m = Map::new();
    if s.len() <= MAX_ACTUAL || std::env::var_os("TKS_CONF_FULL_ACTUAL").is_some() {
        m.insert("actual".into(), actual.clone());
    } else {
        m.insert("actual_sha256".into(), json!(sha256_hex(&s)));
        m.insert("actual_bytes".into(), json!(s.len()));
    }
    m
}

/// Milestone that implements a function family (for the `skipped` reason).
fn milestone_of(function: &str) -> &'static str {
    match function.split('.').next().unwrap_or("") {
        "dates" => "M1 tks-dates",
        "ontology" | "fold" => "M2 tks-ontology/tks-fold",
        "candidates" | "retrieve" => "M4 tks-matcher",
        "chunker" => "M5 tks-chunker",
        _ => "later milestone",
    }
}

type Stats = Map<String, Value>;

const STAT_KEYS: [&str; 5] = [
    "pass",
    "fail",
    "quarantined_pass",
    "quarantined_fail",
    "quarantined_skipped",
];

fn bump(stats: &mut Stats, key: &str) {
    let n = stats.get(key).and_then(Value::as_u64).unwrap_or(0) + 1;
    stats.insert(key.to_string(), json!(n));
}

/// Everything one run produces.
#[derive(Default)]
struct Outcome {
    per_function: BTreeMap<String, Stats>,
    cases: Map<String, Value>,
    failures: Vec<(String, String, Value)>,
    ahead_failures: Vec<(String, String, Value)>,
    not_implemented: BTreeMap<String, usize>,
    level2_skipped: BTreeMap<String, usize>,
    /// cases tagged `legacy` (DECISIONS CV-9), never run against Rust
    legacy_skipped: BTreeMap<String, usize>,
    pass: usize,
    fail: usize,
    quarantined: usize,
    run: usize,
    /// Rust-owned function -> its case ids seen, and this run's outputs for `--write-golden`
    owned_seen: BTreeMap<String, Vec<String>>,
    rule_hits: BTreeMap<String, usize>,
    golden_cases: Map<String, Value>,
    golden_values: BTreeMap<String, Vec<Value>>,
}

fn case_files(conf: &Path) -> Result<Vec<PathBuf>, String> {
    let mut files: Vec<PathBuf> = std::fs::read_dir(conf.join("cases"))
        .map_err(|e| format!("cases dir: {e}"))?
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "jsonl"))
        .collect();
    files.sort();
    Ok(files)
}

fn run_case(
    out: &mut Outcome,
    case: &Value,
    adapter: adapters::Adapter,
    quarantine: Option<&Value>,
    args: &Args,
    dev: &deviations::Deviations,
) {
    let function = case["function"].as_str().unwrap_or("").to_string();
    let id = case["id"].as_str().unwrap_or("").to_string();
    out.run += 1;
    let counts = out
        .per_function
        .entry(function.clone())
        .or_insert_with(|| STAT_KEYS.iter().map(|k| ((*k).to_string(), json!(0))).collect());
    if let (Some(q), false) = (quarantine, args.run_quarantined) {
        out.quarantined += 1;
        bump(counts, "quarantined_skipped");
        out.cases.insert(
            id,
            json!({"function": function, "status": "skipped",
                   "reason": format!("quarantined ({}): {}", q["kind"].as_str().unwrap_or(""), q["reason"].as_str().unwrap_or(""))}),
        );
        return;
    }
    let actual = match adapter(&case["input"]) {
        Ok(v) => json!({"result": v}),
        Err(f) => json!({"error": {"kind": f.kind.as_str(), "message": f.message}}),
    };
    if dev.owns(&function) {
        out.owned_seen
            .entry(function.clone())
            .or_default()
            .push(id.clone());
        out.golden_cases.insert(id.clone(), actual.clone());
    }
    for r in dev.pointer_rules.iter().filter(|r| r.function == function) {
        *out.rule_hits.entry(r.key.clone()).or_default() +=
            deviations::matches(&case["expected"], &r.glob).len();
        let got = out.golden_values.entry(r.key.clone()).or_default();
        for p in deviations::matches(&actual, &r.glob) {
            got.extend(actual.pointer(&p).cloned());
        }
    }
    let case = &dev.apply(case);
    let verdict = compare::compare_case(case, &actual);
    let is_quarantined = quarantine.is_some();
    let status = format!(
        "{}{}",
        if is_quarantined { "quarantined-" } else { "" },
        if verdict.is_ok() { "pass" } else { "fail" }
    );
    if is_quarantined {
        out.quarantined += 1;
    } else if verdict.is_ok() {
        out.pass += 1;
    } else {
        out.fail += 1;
    }
    bump(counts, &status.replace('-', "_"));
    let mut rec = Map::new();
    rec.insert("function".into(), json!(function));
    rec.insert("status".into(), json!(status));
    match &verdict {
        Err(diff) => {
            rec.extend(actual_record(&actual));
            rec.insert("diff".into(), json!(diff));
            if !is_quarantined {
                let family = function.split('.').next().unwrap_or("");
                if args.gate.iter().any(|g| g == "all" || g == family) {
                    out.failures.push((id.clone(), diff.clone(), case.clone()));
                } else {
                    out.ahead_failures.push((id.clone(), diff.clone(), case.clone()));
                }
            }
        }
        Ok(()) if cj(&actual).len() <= 400 => rec.extend(actual_record(&actual)),
        Ok(()) => {
            rec.insert("actual_sha256".into(), json!(sha256_hex(&cj(&actual))));
        }
    }
    out.cases.insert(id, Value::Object(rec));
}

fn run_all(args: &Args, conf: &Path, dev: &deviations::Deviations) -> Result<Outcome, String> {
    let text =
        std::fs::read_to_string(conf.join("quarantine.json")).map_err(|e| format!("quarantine.json: {e}"))?;
    let quarantine: Value = tks_core::json::parse_str(&text).map_err(|e| format!("quarantine.json: {e}"))?;
    let quarantined = quarantine["quarantined"].as_object().cloned().unwrap_or_default();
    let mut out = Outcome::default();
    for path in case_files(conf)? {
        for case in load::read_cases(&path)? {
            let function = case["function"].as_str().unwrap_or("").to_string();
            if args.only.as_deref().is_some_and(|o| o != function) {
                continue;
            }
            let id = case["id"].as_str().unwrap_or("").to_string();
            if case["tags"]
                .as_array()
                .is_some_and(|t| t.iter().any(|x| x.as_str() == Some("legacy")))
            {
                // DECISIONS CV-9: the legacy passes file loop is not part of the Rust product; its cases gate the reference only
                *out.legacy_skipped.entry(function.clone()).or_default() += 1;
                out.cases.insert(
                    id,
                    json!({"function": function, "status": "skipped", "reason": "legacy: the passes file loop (DECISIONS CV-9)"}),
                );
                continue;
            }
            if let Some(adapter) = adapters::lookup(&function) {
                if let Some(err) = case.get("_unparsed") {
                    out.run += 1;
                    out.fail += 1;
                    let diff = format!("case line does not parse: {}", err.as_str().unwrap_or(""));
                    out.cases.insert(
                        id.clone(),
                        json!({"function": function, "status": "fail", "diff": diff}),
                    );
                    out.failures.push((id, diff, case));
                    continue;
                }
                run_case(&mut out, &case, adapter, quarantined.get(&id), args, dev);
            } else if case["layer"].as_str() == Some("level2") {
                *out.level2_skipped.entry(function.clone()).or_default() += 1;
                out.cases.insert(
                    id,
                    json!({"function": function, "status": "skipped",
                           "reason": "level2: tooling above the Level-1 contract (conformance/README.md section 1)"}),
                );
            } else {
                *out.not_implemented.entry(function.clone()).or_default() += 1;
                out.cases.insert(
                    id,
                    json!({"function": function, "status": "skipped",
                           "reason": format!("not implemented yet ({})", milestone_of(&function))}),
                );
            }
        }
    }
    Ok(out)
}

fn report(out: &Outcome) -> Value {
    let versions: Map<String, Value> = tks_textnorm::unicode_versions()
        .iter()
        .map(|(n, (a, b, c))| ((*n).to_string(), json!(format!("{a}.{b}.{c}"))))
        .collect();
    let skipped_cases: usize = out.not_implemented.values().sum();
    json!({
        "reference": {
            "implementation": "rust",
            "crate_version": env!("CARGO_PKG_VERSION"),
            "unicode_version": "mixed (see unicode_tables); the reference is 13.0.0",
            "unicode_tables": versions,
            "drift_warnings": [],
        },
        "summary": {
            "function_cases": out.run,
            "function_pass": out.pass,
            "function_fail": out.fail,
            "quarantined": out.quarantined,
            "failures": out.failures.len(),
            "failures_outside_gate": out.ahead_failures.len(),
            "functions": out.per_function.len(),
            "not_implemented": out.not_implemented,
            "not_implemented_cases": skipped_cases,
            "level2_skipped": out.level2_skipped,
            "level2_skipped_cases": out.level2_skipped.values().sum::<usize>(),
            "legacy_skipped": out.legacy_skipped,
            "legacy_skipped_cases": out.legacy_skipped.values().sum::<usize>(),
            // the release gate needs every case of every function to pass; a skipped function fails it
            "release_gate": out.failures.is_empty() && out.ahead_failures.is_empty() && skipped_cases == 0,
        },
        "per_function": out.per_function,
        "cases": out.cases,
    })
}

fn print_summary(out: &Outcome, args: &Args) {
    println!(
        "{:<32} {:>5} {:>5} {:>5} {:>12}",
        "function", "pass", "fail", "quar", "quar-skipped"
    );
    for (f, s) in &out.per_function {
        let g = |k: &str| s.get(k).and_then(Value::as_u64).unwrap_or(0);
        println!(
            "{f:<32} {:>5} {:>5} {:>5} {:>12}",
            g("pass"),
            g("fail"),
            g("quarantined_pass") + g("quarantined_fail"),
            g("quarantined_skipped")
        );
    }
    println!(
        "\ncases run: {}  pass: {}  fail: {}  quarantined: {}  not implemented: {} cases in {} functions  level 2 (skipped): {} cases in {} functions",
        out.run,
        out.pass,
        out.fail,
        out.quarantined,
        out.not_implemented.values().sum::<usize>(),
        out.not_implemented.len(),
        out.level2_skipped.values().sum::<usize>(),
        out.level2_skipped.len()
    );
    if !out.ahead_failures.is_empty() {
        // group by function and reason prefix so a skeleton's failures read as a list, not a wall
        let mut by: BTreeMap<(String, String), usize> = BTreeMap::new();
        for (id, diff, _) in &out.ahead_failures {
            let function = id.split('-').next().unwrap_or("").to_string();
            let reason = diff
                .split_once("\"message\":\"")
                .and_then(|(_, rest)| rest.split_once('"'))
                .map_or_else(
                    || diff.chars().take(60).collect::<String>(),
                    |(m, _)| m.to_string(),
                );
            *by.entry((function, reason)).or_default() += 1;
        }
        println!(
            "\nfailures outside the gate (work in progress): {}",
            out.ahead_failures.len()
        );
        for ((f, r), n) in by {
            println!("  {n:>4}  {f}  {r}");
        }
        if args.verbose {
            for (id, diff, _) in &out.ahead_failures {
                println!("  {id}: {diff}");
            }
        }
    }
    for (id, diff, case) in &out.failures {
        println!(
            "\nFAIL {id}\n  input:    {}\n  expected: {}\n  diff:     {diff}",
            short(&case["input"]),
            short(&case["expected"])
        );
    }
    if args.verbose || args.list {
        for (f, n) in &out.not_implemented {
            println!("not implemented: {f} ({n} cases, {})", milestone_of(f));
        }
    }
}

/// The repository root of this run (`--repo`): the adapters read the case files' own tools from it (LG-3).
static REPO: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();

/// `--repo` of this run, else the checkout this binary was built from.
pub fn repo_root() -> PathBuf {
    REPO.get()
        .cloned()
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../.."))
}

fn run() -> Result<ExitCode, String> {
    let args = parse_args()?;
    let _ = REPO.set(args.repo.clone());
    pin_dictionaries();
    let dev = deviations::Deviations::load(&args.repo)?;
    let mut outcome = run_all(&args, &args.repo.join("conformance"), &dev)?;
    if args.write_golden {
        dev.write_golden(&outcome.golden_cases, &outcome.golden_values)?;
        println!(
            "wrote {} (run again to compare against it)",
            dev.owned_path.display()
        );
    }
    if args.only.is_none() {
        for s in dev.stale(&outcome.owned_seen, &outcome.rule_hits) {
            outcome.failures.push(("rust-owned".into(), s, Value::Null));
        }
    }
    let out_path = args
        .out
        .clone()
        .unwrap_or_else(|| args.repo.join("rust/conformance-results/rust.json"));
    if let Some(dir) = out_path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    let pretty = serde_json::to_string_pretty(&report(&outcome)).map_err(|e| e.to_string())?;
    std::fs::write(&out_path, pretty + "\n").map_err(|e| format!("{}: {e}", out_path.display()))?;
    print_summary(&outcome, &args);
    let regressions = ratchet(&outcome, &args)?;
    println!("wrote {}", out_path.display());
    Ok(if outcome.failures.is_empty() && regressions == 0 {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(1)
    })
}

/// Per-function pass counts of this run.
fn pass_counts(out: &Outcome) -> BTreeMap<String, u64> {
    out.per_function
        .iter()
        .map(|(f, s)| (f.clone(), s.get("pass").and_then(Value::as_u64).unwrap_or(0)))
        .collect()
}

/// Write and/or check the ratchet baseline; returns the number of regressions (functions whose pass count went down or that are
/// missing from this run).
fn ratchet(out: &Outcome, args: &Args) -> Result<usize, String> {
    let now = pass_counts(out);
    if let Some(path) = &args.write_baseline {
        let text = serde_json::to_string_pretty(&now).map_err(|e| e.to_string())?;
        std::fs::write(path, text + "\n").map_err(|e| format!("{}: {e}", path.display()))?;
        println!("wrote baseline {}", path.display());
    }
    let Some(path) = &args.baseline else { return Ok(0) };
    let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let base: BTreeMap<String, u64> =
        serde_json::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut regressions = 0;
    for (f, was) in &base {
        let is = now.get(f).copied();
        if is.is_none_or(|n| n < *was) {
            regressions += 1;
            println!(
                "RATCHET {f}: baseline {was} passing, now {}",
                is.map_or("not run".to_string(), |n| n.to_string())
            );
        }
    }
    println!(
        "ratchet: {} functions in the baseline, {regressions} regressions",
        base.len()
    );
    Ok(regressions)
}

fn short(v: &Value) -> String {
    let s = cj(v);
    if s.chars().count() > 400 {
        format!("{}...", s.chars().take(400).collect::<String>())
    } else {
        s
    }
}

/// The dictionary root of every session of this run (PE-1): the default word files of the alias guard are read from the dictionary
/// vendored in `conformance/dict` (hunspell `en_US`, the one dictionary of the host the goldens were made on), never from the host's
/// `/usr/share`, so a case gives the same `word_sources` and the same project matching on every machine. The `tks` subprocesses of
/// `cli.session` get it through env `TKS_DICT_ROOT` ([`dict_root`]).
pub fn dict_root() -> PathBuf {
    repo_root().join("conformance").join("dict")
}

fn pin_dictionaries() {
    tks_registry::alias_guard::pin_dict_root(&dict_root());
}

fn main() -> ExitCode {
    let code = if std::env::args().nth(1).as_deref() == Some("--jsonl") {
        pin_dictionaries();
        match jsonl::serve() {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => {
                eprintln!("conformance-rs --jsonl: {e}");
                ExitCode::from(2)
            }
        }
    } else {
        match run() {
            Ok(c) => c,
            Err(e) => {
                eprintln!("conformance-rs: {e}");
                ExitCode::from(2)
            }
        }
    };
    // TL-1: the scale cases' cached workspaces live in statics, which are never dropped: remove them before exiting
    adapters_pkg_a::release_scratch();
    scratch::release();
    code
}
