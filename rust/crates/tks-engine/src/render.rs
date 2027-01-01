//! The text views of the retrieval commands (`tks/retrieve.py::format_fact / format_commitment / format_result / format_ask`,
//! `tks/api_cli.py::format_documents / format_search / format_commitments`). Pure functions of a result value; the CLI prints them and
//! the conformance adapters (`render.*`) compare them byte for byte.

use crate::quotes::quote_line;
use serde_json::{Map, Value, json};
use std::fmt::Write as _;
use tks_core::SortDyn;

/// `numeric.fmt(x, 2)`.
fn fmt2(x: f64) -> String {
    tks_core::numeric::fmt(x, 2).unwrap_or_default()
}

pub fn s(v: &Value, k: &str) -> String {
    v.get(k).and_then(Value::as_str).unwrap_or("").to_string()
}

pub fn dash(v: &Value, k: &str) -> String {
    v.get(k)
        .and_then(Value::as_str)
        .filter(|x| !x.is_empty())
        .unwrap_or("-")
        .to_string()
}

pub fn clip(t: &str, n: usize) -> String {
    t.chars().take(n).collect()
}

pub fn repr(t: &str) -> String {
    tks_core::pyval::py_repr_str(t)
}

/// `retrieve._title`: ` <doc_date>` and ` "<doc_title>"` of a row, each when present.
pub fn title_suffix(row: &Value) -> String {
    let get = |k: &str| row.get(k).and_then(Value::as_str).filter(|t| !t.is_empty());
    get("doc_date").map_or_else(String::new, |d| format!(" {d}"))
        + &get("doc_title").map_or_else(String::new, |t| format!(" \"{t}\""))
}

pub fn format_documents(res: &Value) -> String {
    let items = res["items"].as_array().map_or(&[][..], Vec::as_slice);
    let mut out = vec![format!(
        "{} document(s){}",
        res["total"],
        if res["truncated"] == json!(true) {
            format!(
                "  [truncated; next --offset {}]",
                res["offset"].as_u64().unwrap_or(0) + items.len() as u64
            )
        } else {
            String::new()
        }
    )];
    for it in items {
        let c = &it["counts"];
        let stated = it
            .get("commitments_stated_by")
            .filter(|v| v.as_i64().is_some_and(|n| n != 0))
            .map_or_else(String::new, |v| format!(" stated_by={v}"));
        out.push(format!(
            "  {}  {:10}  {:14} f={} s={} c={}{}  {}",
            s(it, "doc_id"),
            dash(it, "date"),
            dash(it, "kind"),
            c["facts"],
            c["staged"],
            c["commitments"],
            stated,
            s(it, "title")
        ));
    }
    out.join("\n")
}

pub fn format_search(res: &Value) -> String {
    let mut head = format!(
        "{} row(s) ({} with every word) for {} (match={}{})",
        res["total"],
        res["total_complete"],
        repr(&s(res, "query")),
        s(res, "match"),
        if res["relaxed"] == json!(true) {
            ", relaxed"
        } else {
            ""
        }
    );
    if res["truncated"] == json!(true) {
        head.push_str("  [truncated]");
    }
    if let Some(n) = res.get("note").and_then(Value::as_str) {
        head.push_str("  note: ");
        head.push_str(n);
    }
    let mut out = vec![head];
    for r in res["rows"].as_array().map_or(&[][..], Vec::as_slice) {
        let flags: Vec<&str> = r["flags"]
            .as_array()
            .map_or_else(Vec::new, |f| f.iter().filter_map(Value::as_str).collect());
        out.push(format!(
            "  {:8.4}{} {:10} {}  doc={} {} {}{}",
            r["score"].as_f64().unwrap_or(0.0),
            if r.get("complete") == Some(&json!(false)) {
                "~"
            } else {
                ""
            },
            s(r, "kind"),
            s(r, "id"),
            r.get("doc_id")
                .map_or_else(|| "None".to_string(), tks_core::pyval::py_str),
            dash(r, "doc_date"),
            r.get("doc_title").and_then(Value::as_str).unwrap_or_default(),
            if flags.is_empty() {
                String::new()
            } else {
                format!("  [{}]", flags.join(","))
            }
        ));
        let summary = ["summary", "text"]
            .iter()
            .find_map(|k| r.get(*k).filter(|v| tks_core::pyval::truthy(v)))
            .map(tks_core::pyval::py_str)
            .unwrap_or_default();
        let stated = r
            .get("stated_by")
            .and_then(Value::as_str)
            .filter(|x| !x.is_empty())
            .map_or_else(String::new, |sb| {
                format!("  (stated by {sb} on {})", dash(r, "stated_at"))
            });
        out.push(format!("      {}{stated}", clip(&summary, 200)));
        if let Some(ql) = quote_line(r.get("quote").and_then(Value::as_str), "      ") {
            out.push(ql);
        }
    }
    out.join("\n")
}

pub fn format_commitment(row: &Value) -> String {
    let tag = if row["confirmed"] == json!(true) {
        ""
    } else {
        "[unconfirmed] "
    };
    let mut parts: Vec<String> = Vec::new();
    for side in ["owner", "subject"] {
        if row[format!("{side}_surface")]
            .as_str()
            .is_some_and(|x| !x.is_empty())
        {
            if row[format!("{side}_confirmed")] == json!(true) {
                parts.push(format!("{side}={}", s(row, &format!("{side}_entity_id"))));
            } else {
                let sg = &row[format!("{side}_suggestion")];
                let hint = if sg.is_object() {
                    format!(
                        " (maybe {} {} {})",
                        s(sg, "entity_id"),
                        fmt2(sg["score"].as_f64().unwrap_or(0.0)),
                        s(sg, "band")
                    )
                } else {
                    String::new()
                };
                parts.push(format!(
                    "{side}={}?{hint}",
                    repr(&s(row, &format!("{side}_surface")))
                ));
            }
        }
    }
    // an ask addressed to the workspace owner as its reader (tks.addressee)
    if let Some(a) = row.get("addressee").filter(|a| tks_core::pyval::truthy(a)) {
        parts.push(format!(
            "asks {}",
            a.as_str().map_or_else(|| a.to_string(), str::to_string)
        ));
    }
    if let Some(sb) = row
        .get("stated_by")
        .and_then(Value::as_str)
        .filter(|x| !x.is_empty())
    {
        let at = row
            .get("stated_at")
            .and_then(Value::as_str)
            .filter(|x| !x.is_empty());
        parts.push(format!(
            "stated by {}{}",
            repr(sb),
            at.map_or_else(String::new, |a| format!(" on {a}"))
        ));
    }
    let prov = row
        .get("provenance")
        .and_then(Value::as_str)
        .filter(|p| !p.is_empty())
        .map_or_else(String::new, |p| format!("  provenance: {p}"));
    let line = format!(
        "{tag}{}/{} {}  [{} due={} {}{}]{prov}",
        s(row, "kind"),
        s(row, "status"),
        clip(&s(row, "text"), 120),
        parts.join(" "),
        dash(row, "due"),
        s(row, "source_doc"),
        title_suffix(row)
    );
    match quote_line(row.get("quote").and_then(Value::as_str), "      ") {
        Some(ql) => format!("{line}\n{ql}"),
        None => line,
    }
}

pub fn format_commitments(res: &Value) -> String {
    let c = &res["counts"];
    let mut out = vec![format!(
        "{} commitment(s) (confirmed {}, unconfirmed {}){}",
        res["total"],
        c["confirmed"],
        c["unconfirmed"],
        if res["truncated"] == json!(true) {
            "  [truncated]"
        } else {
            ""
        }
    )];
    for g in res["groups"].as_array().map_or(&[][..], Vec::as_slice) {
        let by_status = g["by_status"].as_object().map_or_else(String::new, |m| {
            m.iter()
                .map(|(k, v)| format!("{}: {v}", repr(k)))
                .collect::<Vec<_>>()
                .join(", ")
        });
        out.push(format!(
            "  {:5}  {}  ({})  {{{by_status}}}",
            g["count"].as_i64().unwrap_or(0),
            s(g, "label"),
            s(g, "key"),
        ));
    }
    for row in res["commitments"].as_array().map_or(&[][..], Vec::as_slice) {
        out.push(format!("  {}", format_commitment(row).replace('\n', "\n  ")));
    }
    out.join("\n")
}

fn fmt2v(x: &Value) -> String {
    tks_core::numeric::fmt(x.as_f64().unwrap_or(0.0), 2).unwrap_or_default()
}

/// `_who(row, side)`.
fn who(row: &Value, side: &str) -> String {
    let nonempty = |k: &str| row.get(k).and_then(Value::as_str).filter(|x| !x.is_empty());
    if let Some(ent) = nonempty(&format!("{side}_entity_id")) {
        return ent.to_string();
    }
    match nonempty(&format!("{side}_surface")) {
        Some(surf) => format!("{}?", repr(surf)),
        None => row
            .get(side)
            .map_or_else(|| "None".to_string(), tks_core::pyval::py_str),
    }
}

/// `retrieve.format_fact`.
pub fn format_fact(row: &Value) -> String {
    let confirmed = row["confirmed"] == json!(true);
    let tag = if confirmed { "" } else { "[unconfirmed] " };
    let truthy = |k: &str| row.get(k).is_some_and(tks_core::pyval::truthy);
    let obj = if truthy("object_entity_id") || truthy("object_surface") {
        who(row, "object")
    } else {
        row.get("object")
            .map_or_else(|| "None".to_string(), tks_core::pyval::py_str)
    };
    let q: Vec<String> = row["qualifiers"]
        .as_array()
        .map_or_else(Vec::new, |a| a.iter().map(tks_core::pyval::py_str).collect());
    let q = q.join(",");
    let valid_from = row
        .get("valid_from")
        .and_then(Value::as_str)
        .filter(|x| !x.is_empty())
        .unwrap_or("undated");
    let mut line = format!(
        "{tag}{} {}{} {obj}  [{} {valid_from} {}{}]",
        who(row, "subject"),
        s(row, "predicate"),
        if q.is_empty() {
            String::new()
        } else {
            format!("{{{q}}}")
        },
        s(row, "assertion_mode"),
        row.get("source_doc")
            .map_or_else(|| "None".to_string(), tks_core::pyval::py_str),
        title_suffix(row)
    );
    if !confirmed {
        let mut extra: Vec<String> = vec![
            row.get("staged_status")
                .map_or_else(|| "None".to_string(), tks_core::pyval::py_str),
            row.get("reason")
                .map_or_else(|| "None".to_string(), tks_core::pyval::py_str),
        ];
        extra.extend(
            row["flags"]
                .as_array()
                .map_or_else(Vec::new, |a| a.iter().map(tks_core::pyval::py_str).collect()),
        );
        if let Some(dc) = row.get("date_confidence").filter(|v| tks_core::pyval::truthy(v)) {
            extra.push(format!("date:{}", tks_core::pyval::py_str(dc)));
        }
        let _ = write!(
            line,
            "\n    ({}) match={} {}",
            extra.join("; "),
            s(row, "match"),
            fmt2v(&row["match_score"])
        );
        let ms = row
            .get("matched_surface")
            .and_then(Value::as_str)
            .filter(|x| !x.is_empty());
        if let (Some(ms), true) = (
            ms,
            matches!(
                s(row, "match").as_str(),
                "alias" | "likely_variant" | "possible_variant"
            ),
        ) {
            let _ = write!(
                line,
                " via {}->{}",
                repr(ms),
                row.get("matched_entity")
                    .map_or_else(|| "None".to_string(), tks_core::pyval::py_str)
            );
        }
    }
    if let Some(p) = row.get("provenance").filter(|v| tks_core::pyval::truthy(v)) {
        let _ = write!(line, "\n    provenance: {}", tks_core::pyval::py_str(p));
    }
    if let Some(ql) = quote_line(row.get("quote").and_then(Value::as_str), "    ") {
        line.push('\n');
        line.push_str(&ql);
    }
    line
}

/// `retrieve.format_ask`: the text view of an `ask` result.
#[allow(clippy::too_many_lines)] // one function in the reference
pub fn format_ask(res: &Value) -> String {
    let short: Map<String, Value> = res
        .as_object()
        .map(|m| {
            m.iter()
                .filter(|(k, _)| {
                    !["values", "unconfirmed", "related_rows", "candidates", "headline"].contains(&k.as_str())
                })
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect()
        })
        .unwrap_or_default();
    let mut out = Vec::new();
    // `[f"headline: {res['headline']}"] if res.get("headline")`: the one-line answer first, out of the JSON block
    if let Some(h) = res.get("headline").filter(|h| tks_core::pyval::truthy(h)) {
        out.push(format!("headline: {}", tks_core::pyval::py_str(h)));
    }
    out.push(
        tks_core::pyjson::Dumps::default()
            .indent(2)
            .sorted(true)
            .dumps(&Value::Object(short)),
    );
    let py = |v: &Value| tks_core::pyval::py_str(v);
    let get = |v: &Value, k: &str| v.get(k).map_or_else(|| "None".to_string(), py);
    if res["status"] == json!("AMBIGUOUS_SUBJECT") {
        let cands = res["candidates"].as_array().map_or(&[][..], Vec::as_slice);
        out.push(format!(
            "candidates for {} ({}):",
            res["subject_resolution"]
                .get("surface")
                .map_or_else(|| "None".to_string(), tks_core::pyval::py_repr),
            cands.len()
        ));
        for c in cands {
            out.push(format!(
                "  {}  {}  {}  {}  in {} document(s)",
                s(c, "entity_id"),
                c.get("name")
                    .map_or_else(|| "None".to_string(), tks_core::pyval::py_repr),
                get(c, "type"),
                s(c, "how"),
                get(c, "docs")
            ));
        }
    }
    let vals = res["values"].as_array().map_or(&[][..], Vec::as_slice);
    if !vals.is_empty() {
        out.push(format!("values ({}, newest first):", vals.len()));
        for v in vals {
            let flags: Vec<&str> = v["flags"]
                .as_array()
                .map_or_else(Vec::new, |f| f.iter().filter_map(Value::as_str).collect());
            let flags = if flags.is_empty() {
                String::new()
            } else {
                format!(" [{}]", flags.join(","))
            };
            let q = v
                .get("qualifiers")
                .and_then(Value::as_object)
                .filter(|m| !m.is_empty())
                .map_or_else(String::new, |m| {
                    let mut kv: Vec<(&String, String)> = m.iter().map(|(k, x)| (k, py(x))).collect();
                    kv.sort_dyn();
                    format!(
                        " {{{}}}",
                        kv.iter()
                            .map(|(k, x)| format!("{k}={x}"))
                            .collect::<Vec<_>>()
                            .join(",")
                    )
                });
            let valid_from = v
                .get("valid_from")
                .and_then(Value::as_str)
                .filter(|x| !x.is_empty())
                .unwrap_or("undated");
            out.push(format!(
                "  {:11} {}{q}  {valid_from}  doc={} {} {}  {} {}{flags}",
                s(v, "role"),
                get(v, "value"),
                get(v, "source_doc"),
                dash(v, "doc_date"),
                v.get("doc_title").and_then(Value::as_str).unwrap_or_default(),
                get(v, "fidelity"),
                get(v, "mode"),
            ));
            if let Some(so) = v.get("stated_on").filter(|x| x.is_object()) {
                // RX-10: the value is dated by the date its text gives it, not by its document
                out.push(format!(
                    "      stated on {} ({}, {}; reported {})",
                    so["raw"].as_str().unwrap_or("-"),
                    so["basis"].as_str().unwrap_or("-"),
                    so["confidence"].as_str().unwrap_or("-"),
                    so["reported_on"].as_str().unwrap_or("-")
                ));
            }
            if let Some(ql) = quote_line(v.get("quote").and_then(Value::as_str), "      ") {
                out.push(ql);
            }
        }
    }
    let unconf = res["unconfirmed"].as_array().map_or(&[][..], Vec::as_slice);
    if !unconf.is_empty() {
        out.push(unconfirmed_text(unconf));
    }
    let rel = res["related_rows"].as_array().map_or(&[][..], Vec::as_slice);
    if !rel.is_empty() {
        out.push(format!(
            "related rows ({}; {}):",
            rel.len(),
            get(res, "related_rows_note")
        ));
        for r in rel {
            let flags: Vec<&str> = r["flags"]
                .as_array()
                .map_or_else(Vec::new, |f| f.iter().filter_map(Value::as_str).collect());
            out.push(format!(
                "  {:10} {}  doc={} {} {}{}",
                s(r, "kind"),
                s(r, "id"),
                get(r, "doc_id"),
                dash(r, "doc_date"),
                r.get("doc_title").and_then(Value::as_str).unwrap_or_default(),
                if flags.is_empty() {
                    String::new()
                } else {
                    format!("  [{}]", flags.join(","))
                }
            ));
            let summary = r
                .get("summary")
                .map(py)
                .filter(|x| !x.is_empty() && x != "None")
                .unwrap_or_default();
            out.push(format!("      {}", clip(&summary, 200)));
            if let Some(ql) = quote_line(r.get("quote").and_then(Value::as_str), "      ") {
                out.push(ql);
            }
        }
    }
    out.join("\n")
}

/// `retrieve.format_result`.
pub fn format_result(res: &Value) -> String {
    let ents: Vec<String> = res["entities"].as_array().map_or_else(Vec::new, |a| {
        a.iter()
            .map(|x| {
                let mut t = format!("{} ({} {})", s(x, "entity_id"), s(x, "how"), fmt2v(&x["score"]));
                if let Some(d) = x.get("definition").filter(|v| tks_core::pyval::truthy(v)) {
                    let _ = write!(t, " - {}", tks_core::pyval::py_str(d));
                }
                if let Some(p) = x.get("provenance").filter(|v| tks_core::pyval::truthy(v)) {
                    let _ = write!(t, " [provenance: {}]", tks_core::pyval::py_str(p));
                }
                t
            })
            .collect()
    });
    let ents = if ents.is_empty() {
        "none".to_string()
    } else {
        ents.join(", ")
    };
    let c = &res["counts"];
    let mut out = vec![
        format!("query {}  entities: {ents}", repr(&s(res, "query"))),
        format!(
            "facts: {} confirmed, {} unconfirmed; commitments: {} ({} unconfirmed){}",
            c["facts_confirmed"],
            c["facts_unconfirmed"],
            c["commitments"],
            c["commitments_unconfirmed"],
            if res["truncated"] == json!(true) {
                "  [truncated]"
            } else {
                ""
            }
        ),
    ];
    for row in res["facts"].as_array().map_or(&[][..], Vec::as_slice) {
        out.push(format!("  {}", format_fact(row).replace('\n', "\n  ")));
    }
    for row in res["commitments"].as_array().map_or(&[][..], Vec::as_slice) {
        out.push(format!("  {}", format_commitment(row)));
    }
    out.join("\n")
}

fn unconfirmed_text(unconf: &[Value]) -> String {
    let mut out = format!("unconfirmed ({}):", unconf.len());
    for row in unconf {
        out.push_str("\n  ");
        out.push_str(&format_fact(row).replace('\n', "\n  "));
    }
    out
}
