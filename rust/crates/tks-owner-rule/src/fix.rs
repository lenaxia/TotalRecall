//! The pure helpers of `tks/owner_fix.py`: record identity, name overlap, the day of `today` / `tomorrow`, the patch step of the
//! sidecar and the audit report. (The layout walk, `analyse_doc`, and the sidecar file are the engine's.)

use crate::{sha1_hex, tokens};
use serde_json::{Map, Value, json};
use std::collections::BTreeSet;
use tks_core::Fault;
use tks_ontology::EntityRegistry;

use tks_core::pyval::py_type_name as type_name;

use tks_core::SortDyn;
use tks_core::pyval::py_str;

/// `tokens(rec.get(key))`: a missing / null / empty value has no tokens; a truthy non-string is the reference's `TypeError`.
fn tokens_of(v: Option<&Value>) -> Result<Vec<String>, Fault> {
    match v {
        None | Some(Value::Null | Value::Bool(false)) => Ok(Vec::new()),
        Some(Value::String(s)) => Ok(tokens(s)),
        Some(Value::Number(n)) if n.as_f64() == Some(0.0) => Ok(Vec::new()),
        Some(Value::Array(a)) if a.is_empty() => Ok(Vec::new()),
        Some(Value::Object(o)) if o.is_empty() => Ok(Vec::new()),
        Some(other) => Err(Fault::invalid_type(format!(
            "expected string or bytes-like object, got {}",
            type_name(other)
        ))),
    }
}

/// `shapes.problem(item, "record")` is not `None`: the item cannot be read as a record (not an object, a text field that is not a
/// string, a lone surrogate, `sources` that is not a list of strings). Such an item is left alone by every record step.
#[must_use]
pub fn unreadable_record(item: &Value) -> bool {
    crate::shapes::problem(item, "record").is_some()
}

/// Identity of a reconciled record (kind + text + quote), stable while the step answers do not change: the first 12 hex
/// characters of the SHA-1 of `kind|text tokens|quote tokens`.
pub fn fix_key(rec: &Value) -> Result<String, Fault> {
    let kind = rec.get("kind").map_or_else(|| "None".to_string(), py_str);
    let text = tokens_of(rec.get("text"))?.join(" ");
    let quote = tokens_of(rec.get("quote"))?.join(" ");
    let raw = [kind, text, quote].join("|");
    Ok(sha1_hex(raw.as_bytes())[..12].to_string())
}

/// `|A & B| / max(|A|, |B|)` over the distinct tokens; 0 when either side is empty.
#[must_use]
pub fn overlap(a: &[String], b: &[String]) -> f64 {
    let sa: BTreeSet<&String> = a.iter().collect();
    let sb: BTreeSet<&String> = b.iter().collect();
    if sa.is_empty() || sb.is_empty() {
        return 0.0;
    }
    let inter = sa.intersection(&sb).count();
    #[allow(clippy::cast_precision_loss)] // token counts
    {
        inter as f64 / sa.len().max(sb.len()) as f64
    }
}

/// Do two owner surfaces name the same person? One token set contains the other, or the first tokens agree, or (with a registry)
/// both resolve to the same entity.
#[must_use]
pub fn same_person(a: &str, b: &str, reg: Option<&dyn EntityRegistry>) -> bool {
    let (ta, tb) = (tokens(a), tokens(b));
    if ta.is_empty() || tb.is_empty() {
        return false;
    }
    let (sa, sb): (BTreeSet<&String>, BTreeSet<&String>) = (ta.iter().collect(), tb.iter().collect());
    if sa.is_subset(&sb) || sb.is_subset(&sa) || ta[0] == tb[0] {
        return true;
    }
    if let Some(reg) = reg {
        let (ea, eb) = (reg.resolve_entity(a), reg.resolve_entity(b));
        return ea.is_some() && ea == eb;
    }
    false
}

/// The ISO day of a due word relative to the document date: `today` and `tomorrow` only, else `None`. No exception leaves it
/// (decision D53, `docs/archive/RUST_PLAN.md` section 11 row 20): an empty or unreadable input, a date that is not `YYYY-MM-DD`, and `tomorrow` of
/// 9999-12-31 (the day does not exist) are unresolved. `today` of 9999-12-31 is 9999-12-31.
#[must_use]
pub fn due_iso(due: &str, doc_date: &str) -> Option<String> {
    if due.is_empty() || doc_date.is_empty() {
        return None;
    }
    let d = due.trim_matches(tks_textnorm::is_py_space).to_lowercase();
    // `date.fromisoformat` takes exactly YYYY-MM-DD here (the reference's input is a manifest date)
    let base = tks_dates::parse_date_value(&Value::String(doc_date.to_string()))
        .filter(|_| tks_dates::is_iso_date_str(doc_date))?;
    match d.as_str() {
        "today" => Some(base.to_string()),
        "tomorrow" => tks_dates::shift_days(base, 1).ok().map(|t| t.to_string()),
        _ => None,
    }
}

/// Counts of the patches `apply_sidecar` applied (`unmatched`: patches that found no record).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct FixCounts {
    pub layout: usize,
    pub unverified: usize,
    pub owner_not_in_chunk: usize,
    pub unmatched: usize,
}

/// Apply stored patches (`fixes` of `owner_fixes.json`) to freshly reconciled records, in place. Only readable records can be
/// targets; an entry that cannot be applied (a hand-edited file) is counted `unmatched`, never an error.
pub fn apply_sidecar(records: &mut [Value], fixes: &[Value]) -> Result<FixCounts, Fault> {
    let mut counts = FixCounts::default();
    let mut by_key: std::collections::HashMap<String, Vec<usize>> = std::collections::HashMap::new();
    for (n, r) in records.iter().enumerate() {
        if !unreadable_record(r) {
            by_key.entry(fix_key(r)?).or_default().push(n);
        }
    }
    for f in fixes {
        let kind = f.get("kind").and_then(Value::as_str);
        let key = f.get("key").and_then(Value::as_str);
        let layout_ok = kind != Some("layout")
            || (f.get("patch").is_some_and(Value::is_object) && f.get("old").is_some_and(Value::is_object));
        let (Some(key), Some(kind), true) = (
            key,
            kind.filter(|k| matches!(*k, "layout" | "unverified" | "owner_not_in_chunk" | "unmatched")),
            layout_ok,
        ) else {
            counts.unmatched += 1; // an entry that cannot be applied: counted, never an error
            continue;
        };
        let targets = by_key.get(key).cloned().unwrap_or_default();
        if targets.is_empty() {
            counts.unmatched += 1;
            continue;
        }
        for i in targets {
            let Some(r) = records[i].as_object_mut() else {
                continue;
            };
            match kind {
                "layout" => apply_layout(r, f),
                "unverified" => {
                    r.insert("owner_unverified".into(), json!(true));
                    let mut prov = provenance(r);
                    prov.insert(
                        "owner_unverified_reason".into(),
                        f.get("reason").cloned().unwrap_or(Value::Null),
                    );
                    prov.insert("item".into(), f.get("item").cloned().unwrap_or(Value::Null));
                    r.insert("provenance".into(), Value::Object(prov));
                }
                "owner_not_in_chunk" => {
                    let owner = r.get("owner").cloned().unwrap_or(Value::Null);
                    r.insert("owner_dropped".into(), owner);
                    r.insert("owner".into(), Value::Null);
                    r.insert("owner_unverified".into(), json!(true));
                }
                _ => {}
            }
            match kind {
                "layout" => counts.layout += 1,
                "unverified" => counts.unverified += 1,
                "owner_not_in_chunk" => counts.owner_not_in_chunk += 1,
                _ => counts.unmatched += 1,
            }
        }
    }
    Ok(counts)
}

fn provenance(r: &Map<String, Value>) -> Map<String, Value> {
    match r.get("provenance") {
        Some(Value::Object(o)) => o.clone(),
        _ => Map::new(),
    }
}

fn apply_layout(r: &mut Map<String, Value>, f: &Value) {
    let old = f.get("old").cloned().unwrap_or(Value::Null);
    let mut prov = provenance(r);
    prov.insert("owner_fixed_by".into(), json!("layout"));
    prov.insert(
        "old_owner".into(),
        old.get("owner").cloned().unwrap_or(Value::Null),
    );
    prov.insert("old_due".into(), old.get("due").cloned().unwrap_or(Value::Null));
    prov.insert(
        "old_due_raw".into(),
        old.get("due_raw").cloned().unwrap_or(Value::Null),
    );
    prov.insert("rule".into(), f.get("rule").cloned().unwrap_or(Value::Null));
    prov.insert("item".into(), f.get("item").cloned().unwrap_or(Value::Null));
    if let Some(Value::Object(p)) = f.get("patch") {
        for (k, v) in p {
            r.insert(k.clone(), v.clone());
        }
    }
    r.insert("owner_fixed_by".into(), json!("layout"));
    r.insert("provenance".into(), Value::Object(prov));
}

/// The report of `passes fixowners` (`<corpus>/owner_audit.md`). `rows` carry `doc`, `sections`, `items`, `mapped`, `corrected`,
/// `unverified` and `samples`.
#[must_use]
pub fn audit_markdown(rows: &[Value], dry: bool) -> String {
    let num = |r: &Value, k: &str| r.get(k).and_then(Value::as_i64).unwrap_or(0);
    let tot = |k: &str| rows.iter().map(|r| num(r, k)).sum::<i64>();
    let mut lines = vec![
        format!(
            "# Owner audit (tks.passes fixowners){}",
            if dry { " - DRY RUN" } else { "" }
        ),
        String::new(),
        format!(
            "Rule: {RULE}. Documents with a trailing_metadata section (confidence >= {}): {}.",
            "0.8",
            rows.len()
        ),
        format!(
            "Totals: {} item lines, {} records mapped, {} corrected, {} unverified.",
            tot("items"),
            tot("mapped"),
            tot("corrected"),
            tot("unverified")
        ),
        String::new(),
        "| document | sections | item lines | records mapped | corrected | unverified |".into(),
        "|---|---|---|---|---|---|".into(),
    ];
    let doc = |r: &Value| r.get("doc").map_or_else(String::new, py_str);
    for r in rows {
        lines.push(format!(
            "| {} | {} | {} | {} | {} | {} |",
            doc(r),
            num(r, "sections"),
            num(r, "items"),
            num(r, "mapped"),
            num(r, "corrected"),
            num(r, "unverified")
        ));
    }
    let ratio = |r: &Value| {
        let (c, m) = (num(r, "corrected"), num(r, "mapped"));
        #[allow(clippy::cast_precision_loss)]
        if m == 0 { 0.0 } else { c as f64 / m as f64 }
    };
    let mut worst: Vec<&Value> = rows.iter().collect();
    worst.sort_by_dyn(|a, b| {
        ratio(b)
            .total_cmp(&ratio(a))
            .then_with(|| num(b, "corrected").cmp(&num(a, "corrected")))
            .then_with(|| doc(a).cmp(&doc(b)))
    });
    lines.push(String::new());
    lines.push("## Five worst documents (corrected / mapped)".into());
    lines.push(String::new());
    for r in worst.into_iter().take(5) {
        let samples: Vec<String> = r
            .get("samples")
            .and_then(Value::as_array)
            .map(|a| a.iter().map(py_str).collect())
            .unwrap_or_default();
        lines.push(format!(
            "- {}: {}/{} corrected; {}",
            doc(r),
            num(r, "corrected"),
            num(r, "mapped"),
            if samples.is_empty() {
                "no sample".to_string()
            } else {
                samples.join("; ")
            }
        ));
    }
    lines.join("\n") + "\n"
}

/// The rule written into every layout fix (`RULE`).
pub const RULE: &str = "trailing_metadata:tail-at-end-of-line-N-belongs-to-item-N+1";
