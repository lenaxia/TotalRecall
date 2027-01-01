//! The JSON Schema subset of the TKS spec, and the published schema files.
//!
//! [`minischema::validate`] is the port of `spec/tools/minischema.py` (only local references). [`load`] reads a schema file of
//! `spec/schemas/` and rewrites every relative reference (`common.schema.json#/$defs/x`, `../adapter/common.schema.json#/...`)
//! into a local one, by copying each referenced file under the root's `$defs`, so one [`validate_file`] call checks an instance
//! against a published schema exactly as `spec/validate_files.py` does.

pub mod minischema;

pub use minischema::{Issues, validate};

use serde_json::{Map, Value};
use std::collections::BTreeMap;
use std::path::{Component, Path, PathBuf};
use tks_core::SortDyn;

/// The `spec/schemas/` directory of this checkout.
#[must_use]
pub fn schemas_dir() -> PathBuf {
    spec_dir().join("schemas")
}

/// The `spec/` directory of this checkout.
#[must_use]
pub fn spec_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../spec")
}

/// The key a bundled file gets under the root's `$defs` (no `/`, so a JSON pointer needs no escape).
fn bundle_key(rel: &str) -> String {
    format!("@{}", rel.replace('/', "|"))
}

fn normalize(p: &Path) -> String {
    let mut out: Vec<String> = Vec::new();
    for c in p.components() {
        match c {
            Component::ParentDir => {
                out.pop();
            }
            Component::Normal(s) => out.push(s.to_string_lossy().into_owned()),
            _ => {}
        }
    }
    out.join("/")
}

fn read(rel: &str) -> Result<Value, String> {
    let path = schemas_dir().join(rel);
    let text = std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    serde_json::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))
}

/// Rewrite the references of `node` (a part of file `rel`): local ones point into the file's copy (`prefix`), relative ones into
/// the copy of the file they name, which is queued in `todo`.
fn rewrite(node: &mut Value, rel: &str, prefix: &str, todo: &mut Vec<String>) {
    match node {
        Value::Object(m) => {
            if let Some(Value::String(r)) = m.get_mut("$ref") {
                let (file, frag) = r.split_once('#').map_or((r.as_str(), ""), |(f, g)| (f, g));
                let target = if file.is_empty() {
                    prefix.to_string()
                } else {
                    let dir = Path::new(rel).parent().unwrap_or_else(|| Path::new(""));
                    let other = normalize(&dir.join(file));
                    todo.push(other.clone());
                    format!("#/$defs/{}", bundle_key(&other))
                };
                *r = format!("{target}{frag}");
            }
            for (k, v) in m.iter_mut() {
                if k != "$ref" {
                    rewrite(v, rel, prefix, todo);
                }
            }
        }
        Value::Array(a) => {
            for v in a {
                rewrite(v, rel, prefix, todo);
            }
        }
        _ => {}
    }
}

/// The schema `rel` (relative to `spec/schemas/`, e.g. `adapter/message.schema.json`) with every file it references, directly
/// or through another file, copied under its `$defs`.
///
/// # Errors
/// A file that cannot be read or is not JSON.
pub fn load(rel: &str) -> Result<Value, String> {
    let mut root = read(rel)?;
    let mut todo = Vec::new();
    rewrite(&mut root, rel, "#", &mut todo);
    let mut done: BTreeMap<String, Value> = BTreeMap::new();
    done.insert(rel.to_string(), Value::Null);
    while let Some(other) = todo.pop() {
        if done.contains_key(&other) {
            continue;
        }
        let mut doc = read(&other)?;
        let prefix = format!("#/$defs/{}", bundle_key(&other));
        rewrite(&mut doc, &other, &prefix, &mut todo);
        done.insert(other, doc);
    }
    let Value::Object(m) = &mut root else {
        return Err(format!("{rel}: not an object"));
    };
    let defs = m.entry("$defs").or_insert_with(|| Value::Object(Map::new()));
    let Value::Object(defs) = defs else {
        return Err(format!("{rel}: $defs is not an object"));
    };
    for (k, v) in done {
        if !v.is_null() {
            defs.insert(bundle_key(&k), v);
        }
    }
    Ok(root)
}

/// Validate `instance` against the published schema `rel`; the issues as [`validate`] gives them.
///
/// # Panics
/// When the schema file cannot be read (a test names a file that does not exist).
#[must_use]
#[allow(clippy::panic)] // a test helper: a missing schema file is a broken test
pub fn validate_file(rel: &str, instance: &Value) -> Issues {
    let schema = load(rel).unwrap_or_else(|e| panic!("schema {rel}: {e}"));
    validate(instance, &schema)
}

/// The example files of a schema: `spec/examples/<area>/<name>/<valid|invalid>/*`, sorted, with their file names.
#[must_use]
pub fn examples(name: &str, which: &str) -> Vec<(String, PathBuf)> {
    let dir = spec_dir().join("examples").join(name).join(which);
    let mut out: Vec<(String, PathBuf)> = std::fs::read_dir(&dir)
        .map(|rd| {
            rd.filter_map(Result::ok)
                .map(|e| (e.file_name().to_string_lossy().into_owned(), e.path()))
                .collect()
        })
        .unwrap_or_default();
    out.sort_dyn();
    out
}

/// The JSON examples of a schema (`*.json` only; one value per file).
#[must_use]
#[allow(clippy::panic)] // a test helper: an example that is not JSON is a broken fixture
pub fn json_examples(name: &str, which: &str) -> Vec<(String, Value)> {
    examples(name, which)
        .into_iter()
        .filter(|(n, _)| Path::new(n).extension().is_some_and(|e| e == "json"))
        .map(|(n, p)| {
            let v = std::fs::read_to_string(&p)
                .ok()
                .and_then(|t| serde_json::from_str(&t).ok())
                .unwrap_or_else(|| panic!("example {} is not JSON", p.display()));
            (n, v)
        })
        .collect()
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)] // a test fails by panicking
mod tests {
    use super::*;

    #[test]
    fn every_published_schema_loads_and_accepts_its_valid_examples() {
        let root = schemas_dir();
        let mut stack = vec![root.clone()];
        let mut n = 0;
        while let Some(d) = stack.pop() {
            for e in std::fs::read_dir(&d).unwrap().filter_map(Result::ok) {
                let p = e.path();
                if p.is_dir() {
                    stack.push(p);
                    continue;
                }
                let name = p.file_name().unwrap().to_string_lossy().into_owned();
                let Some(stem) = name.strip_suffix(".schema.json") else {
                    continue;
                };
                let rel = normalize(p.strip_prefix(&root).unwrap());
                let schema = load(&rel).unwrap();
                let ex = normalize(&p.parent().unwrap().strip_prefix(&root).unwrap().join(stem));
                for (f, v) in json_examples(&ex, "valid") {
                    let errs = validate(&v, &schema);
                    assert!(errs.is_empty(), "{rel}: valid example {f} refused: {errs:?}");
                }
                for (f, v) in json_examples(&ex, "invalid") {
                    assert!(
                        !validate(&v, &schema).is_empty(),
                        "{rel}: invalid example {f} accepted"
                    );
                }
                n += 1;
            }
        }
        assert!(n >= 190, "only {n} schemas found under {}", root.display());
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)] // a test fails by panicking
mod registry_tests {
    use super::*;
    use tks_core::ErrorCode;

    #[test]
    fn spec_the_error_code_enum_equals_the_registry() {
        let s = load("api/common.schema.json").unwrap();
        let e: Vec<&str> = s["$defs"]["error_code"]["enum"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(Value::as_str)
            .collect();
        let code: Vec<&str> = ErrorCode::ALL.iter().map(|c| c.as_str()).collect();
        assert_eq!(e, code);
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)] // a test fails by panicking
mod python_checks {
    /// `python3 spec/validate.py`: the flat spec, the area schemas and their examples (`validate_files.py`), the doc pages
    /// against the schemas (`check_docs.py`). Skipped when no `python3` is on PATH.
    #[test]
    fn spec_python_checks_pass() {
        let script = super::spec_dir().join("validate.py");
        let out = match std::process::Command::new("python3")
            .arg(&script)
            .stdin(std::process::Stdio::null())
            .output()
        {
            Ok(o) => o,
            Err(e) => {
                eprintln!("python3 not runnable ({e}); spec/validate.py skipped");
                return;
            }
        };
        let text = String::from_utf8_lossy(&out.stdout);
        assert!(
            out.status.success(),
            "spec/validate.py failed:\n{}",
            text.lines()
                .filter(|l| !l.contains(" ok"))
                .collect::<Vec<_>>()
                .join("\n")
        );
    }
}

#[cfg(test)]
mod e2e_fixtures {
    /// `python3 tests/e2e/fixtures/validate_fixtures.py --skip-slow`: every e2e fixture (the fake adapter's lines in every variant,
    /// run files, configs, documents, the fake model's answers, the expected outcomes) against the published schemas.
    #[test]
    fn spec_e2e_fixtures_validate() {
        let script = super::spec_dir().join("../tests/e2e/fixtures/validate_fixtures.py");
        let out = match std::process::Command::new("python3")
            .arg(&script)
            .arg("--skip-slow")
            .stdin(std::process::Stdio::null())
            .output()
        {
            Ok(o) => o,
            Err(e) => {
                eprintln!("python3 not runnable ({e}); validate_fixtures.py skipped");
                return;
            }
        };
        assert!(
            out.status.success(),
            "validate_fixtures.py failed:\n{}",
            String::from_utf8_lossy(&out.stdout)
        );
    }
}
