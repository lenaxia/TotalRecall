//! The two files that say where Rust does not compare against the reference's `expected` (`conformance/README.md` section 11):
//!
//! * `conformance/rust-deviations.json` `cases[]` (WP4-2): one entry per case id, `{case, set: [{pointer, value, decision}], notes?}`;
//!   the items apply in file order. Refused at load: an unreadable file, a second entry for a case, an unknown key, an item without a
//!   decision, and an item a later item of the same case shadows (same pointer or an ancestor of it), so no dead value can hide.
//! * `rust/golden/rust-owned.json` (WP4-3): areas whose expected value is Rust's own, not the reference's (DECISIONS R-1, WP4-3).
//!   `functions`: every case of the function compares against `golden.cases[<id>]`; `pointers`: every value of a case of `function`
//!   at a pointer matching the glob (`*` = one segment) compares against `golden.values[<key>]`. `conformance-rs --write-golden`
//!   rewrites `golden` from this build's output, so a text change shows as a diff of that file in review.

use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

const CASE_KEYS: [&str; 3] = ["case", "set", "notes"];
const ITEM_KEYS: [&str; 3] = ["pointer", "value", "decision"];

/// A pointer rule of `rust-owned.json`.
pub struct PointerRule {
    pub key: String,
    pub function: String,
    pub glob: Vec<String>,
    pub decision: String,
}

#[derive(Default)]
pub struct Deviations {
    by_case: HashMap<String, Vec<(String, Value)>>,
    /// function -> decision
    pub owned_functions: BTreeMap<String, String>,
    pub pointer_rules: Vec<PointerRule>,
    golden_cases: Map<String, Value>,
    golden_values: Map<String, Value>,
    pub owned_path: PathBuf,
    owned_doc: Value,
}

/// True when setting `later` overwrites what `earlier` set.
fn covers(later: &str, earlier: &str) -> bool {
    earlier == later || earlier.strip_prefix(later).is_some_and(|r| r.starts_with('/'))
}

fn read_json(path: &Path) -> Result<Value, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    tks_core::json::parse_str(&text).map_err(|e| format!("{}: {e}", path.display()))
}

fn unescape(seg: &str) -> String {
    seg.replace("~1", "/").replace("~0", "~")
}

fn escape(seg: &str) -> String {
    seg.replace('~', "~0").replace('/', "~1")
}

/// Every concrete pointer under `v` matching `glob` (segments, `*` = any one segment).
pub fn matches(v: &Value, glob: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    walk(v, glob, String::new(), &mut out);
    out
}

fn walk(v: &Value, glob: &[String], at: String, out: &mut Vec<String>) {
    let Some((head, rest)) = glob.split_first() else {
        out.push(at);
        return;
    };
    match v {
        Value::Object(m) => {
            for (k, x) in m {
                if head == "*" || unescape(head) == *k {
                    walk(x, rest, format!("{at}/{}", escape(k)), out);
                }
            }
        }
        Value::Array(a) => {
            for (i, x) in a.iter().enumerate() {
                if head == "*" || head.parse::<usize>().ok() == Some(i) {
                    walk(x, rest, format!("{at}/{i}"), out);
                }
            }
        }
        _ => {}
    }
}

impl Deviations {
    /// Loads and checks both files under `repo`.
    pub fn load(repo: &Path) -> Result<Self, String> {
        let mut d = Self::default();
        let path = repo.join("conformance").join("rust-deviations.json");
        let v = read_json(&path)?;
        let cases = v["cases"]
            .as_array()
            .ok_or_else(|| format!("{}: no cases[]", path.display()))?;
        let mut problems = Vec::new();
        for (n, e) in cases.iter().enumerate() {
            let id = e["case"].as_str().unwrap_or_default().to_string();
            if let Some(k) = e
                .as_object()
                .and_then(|m| m.keys().find(|k| !CASE_KEYS.contains(&k.as_str())))
            {
                problems.push(format!("cases[{n}] {id}: unknown key {k}"));
            }
            if d.by_case.contains_key(&id) {
                problems.push(format!("cases[{n}] {id}: a second entry for the case"));
            }
            let items = e["set"].as_array().cloned().unwrap_or_default();
            let mut list = Vec::new();
            for (i, s) in items.iter().enumerate() {
                let keys: Vec<&str> = s
                    .as_object()
                    .map(|m| m.keys().map(String::as_str).collect())
                    .unwrap_or_default();
                if keys.len() != ITEM_KEYS.len() || !ITEM_KEYS.iter().all(|k| keys.contains(k)) {
                    problems.push(format!(
                        "cases[{n}] {id} set[{i}]: keys must be pointer, value, decision"
                    ));
                }
                let p = s["pointer"].as_str().unwrap_or_default();
                if let Some(j) = items[i + 1..]
                    .iter()
                    .position(|t| covers(t["pointer"].as_str().unwrap_or_default(), p))
                {
                    problems.push(format!(
                        "cases[{n}] {id} set[{i}] {p} is shadowed by set[{}]",
                        i + 1 + j
                    ));
                }
                list.push((p.to_string(), s["value"].clone()));
            }
            d.by_case.insert(id, list);
        }
        if !problems.is_empty() {
            return Err(format!("{}: {}", path.display(), problems.join("; ")));
        }
        d.owned_path = repo.join("rust").join("golden").join("rust-owned.json");
        let o = read_json(&d.owned_path)?;
        for (f, r) in o["functions"].as_object().cloned().unwrap_or_default() {
            d.owned_functions
                .insert(f, r["decision"].as_str().unwrap_or_default().to_string());
        }
        for r in o["pointers"].as_array().cloned().unwrap_or_default() {
            let ptr = r["pointer"].as_str().unwrap_or_default();
            d.pointer_rules.push(PointerRule {
                key: r["key"].as_str().unwrap_or_default().to_string(),
                function: r["function"].as_str().unwrap_or_default().to_string(),
                glob: ptr.split('/').skip(1).map(str::to_string).collect(),
                decision: r["decision"].as_str().unwrap_or_default().to_string(),
            });
        }
        if d.owned_functions
            .values()
            .chain(d.pointer_rules.iter().map(|r| &r.decision))
            .any(String::is_empty)
        {
            return Err(format!("{}: a rule without a decision", d.owned_path.display()));
        }
        d.golden_cases = o["golden"]["cases"].as_object().cloned().unwrap_or_default();
        d.golden_values = o["golden"]["values"].as_object().cloned().unwrap_or_default();
        d.owned_doc = o;
        Ok(d)
    }

    pub fn owns(&self, function: &str) -> bool {
        self.owned_functions.contains_key(function)
    }

    /// The case with its deviations and Rust-owned expectations applied (a deviation pointer that does not exist leaves the case
    /// alone, so it fails rather than passes; a Rust-owned case without a golden value fails).
    pub fn apply(&self, case: &Value) -> Value {
        let id = case["id"].as_str().unwrap_or("");
        let function = case["function"].as_str().unwrap_or("");
        let mut c = case.clone();
        if self.owns(function) {
            c["expected"] =
                self.golden_cases.get(id).cloned().unwrap_or_else(
                    || json!({"result": "<no golden value: run conformance-rs --write-golden>"}),
                );
            return c;
        }
        for (ptr, val) in self.by_case.get(id).map_or(&[][..], Vec::as_slice) {
            if let Some(x) = c.get_mut("expected").and_then(|e| e.pointer_mut(ptr)) {
                *x = val.clone();
            }
        }
        for r in self.pointer_rules.iter().filter(|r| r.function == function) {
            let want = self.golden_values.get(&r.key).cloned().unwrap_or_else(|| {
                json!(format!(
                    "<no golden value {}: run conformance-rs --write-golden>",
                    r.key
                ))
            });
            for p in matches(&c["expected"], &r.glob) {
                if let Some(x) = c["expected"].pointer_mut(&p) {
                    *x = want.clone();
                }
            }
        }
        c
    }

    /// Writes `golden` from this run's outputs: `cases` (Rust-owned function cases, actual as expected) and `values` (pointer rules;
    /// every matching actual value of the rule must agree).
    pub fn write_golden(
        &self,
        cases: &Map<String, Value>,
        values: &BTreeMap<String, Vec<Value>>,
    ) -> Result<(), String> {
        let mut vals = Map::new();
        for r in &self.pointer_rules {
            let seen = values.get(&r.key).cloned().unwrap_or_default();
            let Some(first) = seen.first() else {
                return Err(format!("pointer rule {} matched no value", r.key));
            };
            if seen.iter().any(|v| v != first) {
                return Err(format!("pointer rule {}: {} different values", r.key, seen.len()));
            }
            vals.insert(r.key.clone(), first.clone());
        }
        let mut doc = self.owned_doc.clone();
        doc["golden"] = json!({"cases": cases, "values": vals});
        // one-space indent, as rust-deviations.json: a changed text is one changed line in review
        let mut buf = Vec::new();
        let fmt = serde_json::ser::PrettyFormatter::with_indent(b" ");
        serde::Serialize::serialize(&doc, &mut serde_json::Serializer::with_formatter(&mut buf, fmt))
            .map_err(|e| e.to_string())?;
        buf.push(b'\n');
        std::fs::write(&self.owned_path, buf).map_err(|e| format!("{}: {e}", self.owned_path.display()))
    }

    /// Rules that no longer select anything (checked after a full run): an owned function with no case or a case without a golden
    /// value, a golden case that no longer exists, a pointer rule that matched no case.
    pub fn stale(
        &self,
        seen_cases: &BTreeMap<String, Vec<String>>,
        rule_hits: &BTreeMap<String, usize>,
    ) -> Vec<String> {
        let mut out = Vec::new();
        for f in self.owned_functions.keys() {
            let ids = seen_cases.get(f).cloned().unwrap_or_default();
            if ids.is_empty() {
                out.push(format!("rust-owned function {f} has no case"));
            }
            for id in &ids {
                if !self.golden_cases.contains_key(id) {
                    out.push(format!("rust-owned case {id} has no golden value"));
                }
            }
        }
        let all: Vec<&String> = seen_cases.values().flatten().collect();
        for id in self.golden_cases.keys() {
            if !all.contains(&id) {
                out.push(format!("golden case {id} is not a case of a rust-owned function"));
            }
        }
        for r in &self.pointer_rules {
            if rule_hits.get(&r.key).copied().unwrap_or(0) == 0 {
                out.push(format!("pointer rule {} matched no case", r.key));
            }
        }
        out
    }
}

#[cfg(test)]
mod class_tests {
    use super::*;

    fn repo_with(dev: &Value, owned: &Value) -> tempfile::TempDir {
        let t = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(t.path().join("conformance")).unwrap();
        std::fs::create_dir_all(t.path().join("rust/golden")).unwrap();
        std::fs::write(t.path().join("conformance/rust-deviations.json"), dev.to_string()).unwrap();
        std::fs::write(t.path().join("rust/golden/rust-owned.json"), owned.to_string()).unwrap();
        t
    }

    fn item(p: &str, v: i64) -> Value {
        json!({"pointer": p, "value": v, "decision": "QX-9"})
    }

    /// WP4-2, class `class_a_deviation_file_with_a_dead_or_unlabelled_value_is_refused`: a set item shadowed by a later one (same
    /// pointer, a parent, the root of an array), a second entry for a case, an item without a decision, the retired `python` field, an
    /// unknown key and an unreadable file are refused; near misses (a later item INSIDE an earlier one, siblings, a pointer that only
    /// shares a prefix of characters) load, and apply in file order.
    #[test]
    fn class_a_deviation_file_with_a_dead_or_unlabelled_value_is_refused() {
        let owned = json!({"functions": {}, "pointers": []});
        let refused = [
            json!({"cases": [{"case": "f-1", "set": [item("/result/a", 1), item("/result/a", 2)]}]}),
            json!({"cases": [{"case": "f-1", "set": [item("/result/a/b", 1), item("/result/a", 2)]}]}),
            json!({"cases": [{"case": "f-1", "set": [item("/result/rows/3/x", 1), item("/result/rows", 2)]}]}),
            json!({"cases": [{"case": "f-1", "set": [item("/r", 1)]}, {"case": "f-1", "set": [item("/s", 1)]}]}),
            json!({"cases": [{"case": "f-1", "set": [{"pointer": "/r", "value": 1}]}]}),
            json!({"cases": [{"case": "f-1", "set": [{"pointer": "/r", "value": 1, "decision": "QX-9", "python": 0}]}]}),
            json!({"cases": [{"case": "f-1", "decision": "QX-9", "set": [item("/r", 1)]}]}),
            json!({"nothing": []}),
        ];
        for dev in &refused {
            let t = repo_with(dev, &owned);
            assert!(Deviations::load(t.path()).is_err(), "accepted {dev}");
        }
        let t = tempfile::tempdir().unwrap();
        assert!(Deviations::load(t.path()).is_err(), "a missing file was accepted");
        let ok = json!({"cases": [
            {"case": "f-1", "set": [item("/result/a", 1), item("/result/ab", 2), item("/result/b", 3)], "notes": {"QX-9": "why"}},
            {"case": "f-2", "set": [json!({"pointer": "/result/a", "value": {"x": 0, "y": 0}, "decision": "QX-8"}),
                                    item("/result/a/x", 5)]},
        ]});
        let t = repo_with(&ok, &owned);
        let d = Deviations::load(t.path()).unwrap();
        let case = json!({"id": "f-2", "function": "f", "expected": {"result": {"a": 1}}});
        assert_eq!(
            d.apply(&case)["expected"],
            json!({"result": {"a": {"x": 5, "y": 0}}})
        );
        let case = json!({"id": "f-1", "function": "f", "expected": {"result": {"a": 0, "ab": 0, "c": 0}}});
        assert_eq!(
            d.apply(&case)["expected"],
            json!({"result": {"a": 1, "ab": 2, "c": 0}})
        );
    }

    /// WP4-3, class `class_a_rust_owned_text_compares_against_the_golden_not_the_reference`: a Rust-owned function's every case and
    /// every value at a pointer rule's glob compare against the golden value whatever the reference expected; other functions, other
    /// keys at the same depth and a function sharing the prefix keep the reference's value; a case without a golden value fails;
    /// an unused rule is reported stale.
    #[test]
    fn class_a_rust_owned_text_compares_against_the_golden_not_the_reference() {
        let owned = json!({
            "functions": {"mcp.catalogue": {"decision": "WP4-3"}},
            "pointers": [{"key": "init", "function": "mcp.session", "pointer": "/result/responses/*/result/instructions",
                          "decision": "WP4-3"}],
            "golden": {"cases": {"mcp.catalogue-1": {"result": {"count": 22}}}, "values": {"init": "Start with tks_recall."}}});
        let t = repo_with(&json!({"cases": []}), &owned);
        let d = Deviations::load(t.path()).unwrap();
        let cat = json!({"id": "mcp.catalogue-1", "function": "mcp.catalogue", "expected": {"result": {"count": 21}}});
        assert_eq!(d.apply(&cat)["expected"], json!({"result": {"count": 22}}));
        let cat2 = json!({"id": "mcp.catalogue-2", "function": "mcp.catalogue", "expected": {"result": {"count": 21}}});
        assert!(
            d.apply(&cat2)["expected"]["result"]
                .as_str()
                .unwrap()
                .contains("no golden")
        );
        let near = json!({"id": "mcp.catalogue_x-1", "function": "mcp.catalogue_x", "expected": {"result": {"count": 21}}});
        assert_eq!(d.apply(&near)["expected"], json!({"result": {"count": 21}}));
        for n in 1..=4 {
            let mut responses: Vec<Value> = (0..n)
                .map(|i| json!({"result": {"instructions": format!("old {i}"), "serverInfo": {"name": "tks"}}}))
                .collect();
            responses
                .push(json!({"result": {"tools": [{"name": "tks_ask", "instructions": "a tool field"}]}}));
            let s = json!({"id": "mcp.session-1", "function": "mcp.session", "expected": {"result": {"responses": responses}}});
            let got = d.apply(&s)["expected"]["result"]["responses"].clone();
            for i in 0..n {
                assert_eq!(got[i]["result"]["instructions"], json!("Start with tks_recall."));
                assert_eq!(got[i]["result"]["serverInfo"], json!({"name": "tks"}));
            }
            assert_eq!(
                got[n]["result"]["tools"][0]["instructions"],
                json!("a tool field")
            );
            let other = json!({"id": "l1.session-1", "function": "l1.session", "expected": {"result": {"responses": [
                {"result": {"instructions": "old"}}]}}});
            assert_eq!(
                d.apply(&other)["expected"]["result"]["responses"][0]["result"]["instructions"],
                json!("old")
            );
        }
        let seen: BTreeMap<String, Vec<String>> =
            [("mcp.catalogue".into(), vec!["mcp.catalogue-1".into()])].into();
        assert_eq!(d.stale(&seen, &[("init".into(), 3)].into()), Vec::<String>::new());
        assert_eq!(d.stale(&seen, &BTreeMap::new()).len(), 1);
        let seen2: BTreeMap<String, Vec<String>> = [(
            "mcp.catalogue".into(),
            vec!["mcp.catalogue-1".into(), "mcp.catalogue-9".into()],
        )]
        .into();
        assert_eq!(d.stale(&seen2, &[("init".into(), 1)].into()).len(), 1);
    }
}
