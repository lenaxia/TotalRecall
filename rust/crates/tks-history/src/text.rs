//! The text views of the entity page, the surface page, entity search and the timeline (`entity_view.format_*`).

use serde_json::Value;
use std::collections::BTreeSet;
use tks_engine::quotes::view_quote_max;
use tks_search::tokens::stems;

pub const MAX_LINES: usize = 80;
pub const TEXT_QUOTE: usize = 90;
pub const TEXT_LINE: usize = 200;

fn py(v: &Value) -> String {
    tks_core::pyval::py_str(v)
}

fn get<'v>(v: &'v Value, k: &str) -> &'v Value {
    v.get(k).unwrap_or(&Value::Null)
}

fn truthy(v: &Value) -> bool {
    tks_core::pyval::truthy(v)
}

fn or<'v>(a: &'v Value, b: &'v Value) -> &'v Value {
    if truthy(a) { a } else { b }
}

fn arr(v: &Value) -> Vec<Value> {
    v.as_array().cloned().unwrap_or_default()
}

fn cl(x: &str) -> usize {
    x.chars().count()
}

/// `_q(quote, n, text)`: ` -- "quote"` cut to `n`, empty when the summary already holds 80% of the quote's stems.
fn q(quote: &Value, n: usize, text: &Value) -> String {
    let qs = quote.as_str();
    let (vt, _, _) = view_quote_max(qs, n);
    let Some(vt) = vt.filter(|x| !x.is_empty()) else {
        return String::new();
    };
    if let Some(tx) = text.as_str().filter(|x| !x.is_empty()) {
        let a: BTreeSet<String> = stems(qs.unwrap_or("")).into_iter().collect();
        let b: BTreeSet<String> = stems(tx).into_iter().collect();
        #[allow(clippy::cast_precision_loss)]
        if !a.is_empty() && a.intersection(&b).count() as f64 >= 0.8 * a.len() as f64 {
            return String::new();
        }
    }
    format!(" -- \"{vt}\"")
}

/// `_line(s)`: whitespace collapsed after the leading spaces, at most `TEXT_LINE` characters.
fn line(x: &str) -> String {
    let lead = x.len() - x.trim_start_matches(' ').len();
    let body = tks_dates::items::py::join_ws(x);
    let out = format!("{}{body}", " ".repeat(lead));
    if cl(&out) <= TEXT_LINE {
        out
    } else {
        let cut: String = out.chars().take(TEXT_LINE - 4).collect();
        format!("{} ...", cut.trim_end_matches(tks_textnorm::is_py_space))
    }
}

/// `_cut(t, n)`.
fn cut(t: &Value, n: usize) -> String {
    let x = tks_dates::items::py::join_ws(
        t.as_str()
            .map_or_else(|| if t.is_null() { String::new() } else { py(t) }, str::to_string)
            .as_str(),
    );
    if cl(&x) <= n {
        x
    } else {
        let c: String = x.chars().take(n - 3).collect();
        format!("{}...", c.trim_end_matches(tks_textnorm::is_py_space))
    }
}

fn pad10(x: &str) -> String {
    format!("{x:<10}")
}

fn rec_line(x: &Value, with_doc: bool) -> String {
    let kind = py(get(x, "kind"));
    let when = if kind == "action" {
        get(x, "due")
    } else {
        or(get(x, "doc_date"), get(x, "due"))
    };
    let w = if truthy(when) { py(when) } else { "-".into() };
    let who = if truthy(get(x, "owner")) {
        format!(
            " [{}{}]",
            cut(get(x, "owner"), 30),
            if get(x, "owner_confirmed") == &Value::Bool(false) {
                "?"
            } else {
                ""
            }
        )
    } else {
        String::new()
    };
    let adr = if arr(get(x, "roles"))
        .iter()
        .any(|r| r.as_str() == Some("addressee"))
    {
        " (asks you)"
    } else {
        ""
    };
    let doc = if with_doc {
        format!(" {}", py(get(x, "doc_id")))
    } else {
        String::new()
    };
    line(&format!(
        "  {} {kind}/{}{who}{adr} {}{}{doc}",
        pad10(&w),
        py(get(x, "status")),
        cut(get(x, "text"), 120),
        q(get(x, "quote"), 40, get(x, "text"))
    ))
}

fn gist_line(x: &Value) -> String {
    line(&format!(
        "      {}: {}{}",
        py(get(x, "kind")),
        cut(get(x, "text"), 130),
        q(get(x, "quote"), 50, get(x, "text"))
    ))
}

/// `format_surface(page)`.
#[must_use]
pub fn format_surface(page: &Value, max_lines: usize) -> String {
    let c = get(page, "counts");
    let mut out: Vec<String> = Vec::new();
    let tr = arr(get(page, "truncated"));
    let cutnote = if tr.is_empty() {
        String::new()
    } else {
        format!(
            "  [cut: {}; --json for all]",
            tr.iter().map(py).collect::<Vec<_>>().join(", ")
        )
    };
    out.push(line(&format!(
        "{}: no entity of this name; {} row(s) whose quote names it, {} document(s){cutnote}",
        tks_core::pyval::py_repr(get(page, "surface")),
        py(get(c, "rows")),
        py(get(c, "documents"))
    )));
    for v in arr(get(page, "variants")) {
        let rs: Vec<String> = arr(get(&v, "reasons")).iter().map(py).collect();
        out.push(line(&format!(
            "likely variant: {} ({})  {}",
            py(get(&v, "form")),
            py(get(&v, "entity_id")),
            rs.join("; ")
        )));
    }
    for x in arr(get(page, "candidates")) {
        out.push(line(&format!(
            "candidate: {} {} ({})",
            py(get(&x, "entity_id")),
            tks_core::pyval::py_repr(get(&x, "name")),
            py(get(&x, "how"))
        )));
    }
    if truthy(get(page, "suggest")) {
        let s = get(page, "suggest");
        out.push(line(&format!(
            "suggest: {}  ({})",
            py(get(s, "cli")),
            py(get(s, "why"))
        )));
    }
    for d in arr(get(page, "documents")) {
        let date = if truthy(get(&d, "date")) {
            py(get(&d, "date"))
        } else {
            "-".into()
        };
        out.push(line(&format!(
            "{} {} \"{}\" ({} row(s))",
            pad10(&date),
            py(get(&d, "doc_id")),
            cut(get(&d, "title"), 60),
            py(get(&d, "matches"))
        )));
        for t in arr(get(&d, "passages")) {
            out.push(line(&format!("    text: \"{}\"", cut(&t, 170))));
        }
        for r in arr(get(&d, "rows")) {
            let what = if get(&r, "kind").as_str() == Some("commitment") {
                format!("{}/{}", py(get(&r, "record_kind")), py(get(&r, "status")))
            } else {
                format!(
                    "{} {} {}",
                    py(get(&r, "subject")),
                    py(get(&r, "predicate")),
                    py(get(&r, "object"))
                )
            };
            let via = if truthy(get(&r, "variant")) {
                format!(" [via {}]", py(get(&r, "variant")))
            } else {
                String::new()
            };
            out.push(line(&format!(
                "    {}: \"{}\"{via}",
                cut(&Value::String(what), 60),
                cut(or(get(&r, "quote"), get(&r, "text")), 120)
            )));
        }
    }
    out.truncate(max_lines);
    out.join("\n")
}

/// `format_entity(page)`: at most `max_lines` text lines.
#[must_use]
#[allow(clippy::too_many_lines)] // one function in the reference
pub fn format_entity(page: &Value, max_lines: usize) -> String {
    if get(page, "page").as_str() == Some("surface") {
        return format_surface(page, max_lines);
    }
    let (e, c) = (get(page, "entity"), get(page, "counts"));
    let tr = arr(get(page, "truncated"));
    let cutnote = if tr.is_empty() {
        String::new()
    } else {
        format!(
            "  [cut: {}; --json for all]",
            tr.iter().map(py).collect::<Vec<_>>().join(", ")
        )
    };
    let aliases: Vec<String> = arr(get(e, "aliases")).iter().map(py).collect();
    let mut head = vec![
        line(&format!(
            "{}  {}  ({}){}",
            py(get(e, "entity_id")),
            py(get(e, "name")),
            py(get(e, "type")),
            if truthy(get(e, "definition")) {
                format!("  - {}", py(get(e, "definition")))
            } else {
                String::new()
            }
        )),
        line(&format!(
            "aliases: {}",
            if aliases.is_empty() {
                "-".to_string()
            } else {
                aliases.join(", ")
            }
        )),
    ];
    head.push(line(&format!(
        "records {} in {} documents; relations {} ({} confirmed); open actions {} (+{} possibly stale); decisions {}; risks/blockers {}{cutnote}",
        py(get(c, "records")),
        py(get(c, "documents")),
        py(get(c, "relations")),
        py(get(c, "relations_confirmed")),
        py(get(c, "actions")),
        py(c.get("actions_possibly_stale").unwrap_or(&Value::from(0))),
        py(get(c, "decisions")),
        py(get(c, "risks"))
    )));
    let mut body: Vec<String> = Vec::new();
    let rel = arr(get(page, "relations"));
    if !rel.is_empty() {
        body.push("relations (? unconfirmed, ~ superseded):".into());
        let mut groups: Vec<(String, Vec<String>)> = Vec::new();
        for r in &rel {
            let mark = format!(
                "{}{}",
                if get(r, "confirmed").as_bool() == Some(true) {
                    ""
                } else {
                    "?"
                },
                if matches!(get(r, "role").as_str(), Some("superseded" | "retraction")) {
                    "~"
                } else {
                    ""
                }
            );
            // QF-7: a row without `relation` / `other_name` is rendered (its predicate, its other end or value); the reference raised
            // KeyError
            let label = r.get("relation").map_or_else(|| py(get(r, "predicate")), py);
            let item = format!(
                "{mark}{}",
                cut(or(or(get(r, "other_name"), get(r, "other")), get(r, "value")), 40)
            );
            match groups.iter_mut().find(|(l, _)| *l == label) {
                Some(g) => g.1.push(item),
                None => groups.push((label, vec![item])),
            }
        }
        for (label, items) in groups {
            let more = if items.len() > 5 {
                format!(" (+{})", items.len() - 5)
            } else {
                String::new()
            };
            body.push(line(&format!(
                "  {label}: {}{more}",
                items.iter().take(5).cloned().collect::<Vec<_>>().join("; ")
            )));
        }
    }
    let related = arr(get(page, "related"));
    if !related.is_empty() {
        let items: Vec<String> = related
            .iter()
            .take(6)
            .map(|r| {
                format!(
                    "{} ({} docs)",
                    cut(or(get(r, "name"), get(r, "entity_id")), 32),
                    py(get(r, "docs"))
                )
            })
            .collect();
        body.push(line(&format!(
            "related (named in the same documents; suggestions, not facts): {}",
            items.join("; ")
        )));
    }
    let stale = get(page, "actions_possibly_stale");
    let actions = arr(get(page, "actions"));
    if !actions.is_empty() {
        let asof = get(page, "actions_as_of");
        body.push(format!(
            "open actions ({} as of {}, overdue and upcoming first):",
            py(get(c, "actions")),
            if truthy(asof) { py(asof) } else { "-".into() }
        ));
        body.extend(actions.iter().take(6).map(|x| rec_line(x, true)));
    }
    if truthy(get(stale, "count")) {
        body.push(format!(
            "possibly stale ({}): open, but due or stated before the last weeks; newest:",
            py(get(stale, "count"))
        ));
        body.extend(arr(get(stale, "rows")).iter().take(1).map(|x| rec_line(x, true)));
    }
    let av = get(page, "availability");
    if truthy(get(av, "count")) {
        body.push(format!(
            "away / availability ({}, newest first):",
            py(get(av, "count"))
        ));
        body.extend(arr(get(av, "rows")).iter().map(|x| rec_line(x, true)));
    }
    let decs = arr(get(page, "decision_records"));
    if !decs.is_empty() {
        body.push(format!("decisions ({}, newest first):", py(get(c, "decisions"))));
        body.extend(decs.iter().take(4).map(|x| rec_line(x, true)));
    }
    let risks = arr(get(page, "risks"));
    if !risks.is_empty() {
        body.push(format!("risks / blockers ({}):", py(get(c, "risks"))));
        body.extend(risks.iter().take(4).map(|x| rec_line(x, true)));
    }
    let tl = arr(get(page, "timeline"));
    if !tl.is_empty() {
        body.push(format!(
            "timeline (status / target_date, {}, newest first):",
            py(get(c, "timeline"))
        ));
        for v in tl.iter().take(6) {
            let vf = if truthy(get(v, "valid_from")) {
                py(get(v, "valid_from"))
            } else {
                "undated".into()
            };
            body.push(line(&format!(
                "  {} {}={} [{}{}]{} {}",
                pad10(&vf),
                py(get(v, "predicate")),
                cut(&Value::String(py(get(v, "value"))), 40),
                py(or(get(v, "label"), get(v, "role"))),
                if get(v, "confirmed").as_bool() == Some(true) {
                    ""
                } else {
                    ", unconfirmed"
                },
                q(get(v, "quote"), 60, get(v, "text")),
                py(get(v, "doc_id"))
            )));
        }
    }
    let docs = arr(get(page, "documents"));
    let used = head.len() + body.len() + 1;
    if !docs.is_empty() && max_lines > used {
        let room = max_lines - used;
        body.push(format!(
            "documents ({}, strongest link first): date id \"title\" [roles] what it says -- \"quote\"",
            py(get(c, "documents"))
        ));
        let k = docs.len().min(room);
        let mut lines: Vec<(String, Vec<String>, Vec<String>)> = Vec::new();
        for d in docs.iter().take(k) {
            let roles: Vec<String> = get(d, "roles")
                .as_object()
                .map(|m| {
                    m.iter()
                        .map(|(r, v)| {
                            if v.as_i64() == Some(1) {
                                r.clone()
                            } else {
                                format!("{r}{}", py(v))
                            }
                        })
                        .collect()
                })
                .unwrap_or_default();
            let g = arr(get(d, "gist"));
            let say = if let Some(g0) = g.first() {
                format!(
                    "{}: {}{}",
                    py(get(g0, "kind")),
                    cut(get(g0, "text"), 140),
                    q(get(g0, "quote"), 30, get(g0, "text"))
                )
            } else if let Some(f0) = arr(get(d, "gist_facts")).first() {
                let what = or(get(f0, "relation"), get(f0, "predicate"));
                let val = or(or(get(f0, "value"), get(f0, "other_name")), get(f0, "other"));
                format!(
                    "{} {}{}",
                    py(what),
                    cut(&Value::String(py(val)), 60),
                    q(get(f0, "quote"), 40, get(f0, "text"))
                )
            } else {
                String::new()
            };
            let tail = format!(" [{}] {say}", roles.join(" "));
            let date = if truthy(get(d, "date")) {
                py(get(d, "date"))
            } else {
                "-".into()
            };
            let mut title = if truthy(get(d, "title")) {
                format!(" \"{}\"", cut(get(d, "title"), 28))
            } else {
                String::new()
            };
            if cl(&format!(
                "  {} {}{title}{tail}",
                pad10(&date),
                py(get(d, "doc_id"))
            )) > TEXT_LINE
            {
                title = String::new();
            }
            let first = line(&format!(
                "  {} {}{title}{tail}",
                pad10(&date),
                py(get(d, "doc_id"))
            ));
            lines.push((first, g.iter().skip(1).map(gist_line).collect(), Vec::new()));
        }
        let mut spare = room - k;
        let scores: Vec<f64> = docs
            .iter()
            .take(k)
            .map(|d| get(d, "score").as_f64().unwrap_or(0.0).max(1e-6))
            .collect();
        let mut given = vec![0usize; k];
        while spare > 0 {
            let mut best: Option<usize> = None;
            for i in 0..k {
                if given[i] >= lines[i].1.len() {
                    continue;
                }
                #[allow(clippy::cast_precision_loss)]
                let key = scores[i] / (given[i] + 2) as f64;
                let better = best.is_none_or(|b| {
                    #[allow(clippy::cast_precision_loss)]
                    let bk = scores[b] / (given[b] + 2) as f64;
                    key > bk
                });
                if better {
                    best = Some(i);
                }
            }
            let Some(b) = best else { break };
            let extra = lines[b].1[given[b]].clone();
            lines[b].2.push(extra);
            given[b] += 1;
            spare -= 1;
        }
        for (first, _, extra) in lines {
            body.push(first);
            body.extend(extra);
        }
        if k < docs.len()
            && let Some(last) = body.last_mut()
        {
            *last = format!("  ... {} more documents (--json for all)", docs.len() - k + 1);
        }
    }
    let mut all = head;
    all.extend(body);
    all.truncate(max_lines);
    all.join("\n")
}

/// `format_entity_search(res)`.
#[must_use]
pub fn format_entity_search(res: &Value) -> String {
    let m = arr(get(res, "matches"));
    let mut out = vec![format!(
        "{} entit{} for {}",
        m.len(),
        if m.len() == 1 { "y" } else { "ies" },
        tks_core::pyval::py_repr(get(res, "query"))
    )];
    for x in &m {
        let e = get(x, "entity");
        out.push(format!(
            "  {:<32} {:<8} {}  ({} {:.2}, {} docs){}",
            py(get(e, "entity_id")),
            py(get(e, "type")),
            py(get(e, "name")),
            py(get(x, "how")),
            get(x, "score").as_f64().unwrap_or(0.0),
            py(get(x, "docs")),
            if truthy(get(e, "definition")) {
                format!("  - {}", py(get(e, "definition")))
            } else {
                String::new()
            }
        ));
    }
    out.join("\n")
}

/// `format_timeline(res)`.
#[must_use]
#[allow(clippy::too_many_lines)]
pub fn format_timeline(res: &Value) -> String {
    let ent = get(res, "entity");
    let c = get(res, "counts");
    let mut out = vec![
        format!(
            "timeline for {}{}: {} documents, {} values{}",
            tks_core::pyval::py_repr(get(res, "query")),
            if truthy(ent) {
                format!(" ({}: {})", py(get(ent, "entity_id")), py(get(ent, "name")))
            } else {
                String::new()
            },
            py(get(c, "documents")),
            py(get(c, "values")),
            if truthy(get(res, "truncated")) {
                "  [most relevant shown]"
            } else {
                ""
            }
        ),
        format!(
            "headline: {}",
            if truthy(get(res, "headline")) {
                py(get(res, "headline"))
            } else {
                "no status / target_date value".into()
            }
        ),
    ];
    for d in arr(get(res, "documents")) {
        let title: String = get(&d, "title").as_str().unwrap_or("").chars().take(70).collect();
        out.push(line(&format!(
            "{}  {}  \"{title}\"  ({})",
            if truthy(get(&d, "date")) {
                py(get(&d, "date"))
            } else {
                "undated".into()
            },
            py(get(&d, "doc_id")),
            if truthy(get(&d, "kind")) {
                py(get(&d, "kind"))
            } else {
                "-".into()
            }
        )));
        for v in arr(get(&d, "values")) {
            let role = py(get(&v, "role"));
            let rl = if get(&v, "confirmed").as_bool() == Some(true) || role == "unconfirmed" {
                role
            } else {
                format!("{role}, unconfirmed")
            };
            out.push(line(&format!(
                "    {}={}  [{rl}]  subject={}{}",
                py(get(&v, "predicate")),
                py(get(&v, "value")),
                py(get(&v, "subject")),
                q(get(&v, "quote"), 80, get(&v, "text"))
            )));
        }
        let recs = arr(get(&d, "records"));
        for r in &recs {
            let sup = if truthy(get(r, "superseded_by")) {
                format!("  [superseded by {}]", py(get(r, "superseded_by")))
            } else {
                String::new()
            };
            let due = if truthy(get(r, "due")) {
                py(get(r, "due"))
            } else {
                "-".into()
            };
            let text: String = py(get(r, "text")).chars().take(130).collect();
            out.push(line(&format!(
                "    {} {}/{} {text}{sup}{}",
                pad10(&due),
                py(get(r, "kind")),
                py(get(r, "status")),
                q(get(r, "quote"), 70, get(r, "text"))
            )));
        }
        let total = get(&d, "records_total").as_u64().unwrap_or(0);
        if total > recs.len() as u64 {
            out.push(format!(
                "    ... {} more matching records in this document",
                total - recs.len() as u64
            ));
        }
    }
    if let Some(h) = get(res, "history").as_object() {
        for (pred, v) in h {
            if pred == "decisions" {
                out.push(format!(
                    "decisions: {} record(s), {} superseded",
                    py(get(v, "total")),
                    py(get(v, "superseded"))
                ));
                for r in arr(get(v, "rows")) {
                    let sb = get(&r, "superseded_by");
                    if truthy(sb) {
                        out.push(line(&format!(
                            "    {} {}  -> {}: {} ({})",
                            py(get(&r, "stated_on")),
                            py(get(&r, "text")),
                            py(get(sb, "on")),
                            py(get(sb, "text")),
                            py(get(sb, "basis"))
                        )));
                    }
                }
                continue;
            }
            let cur = get(v, "current");
            out.push(format!(
                "{pred} history: now {} since {} ({}; {} change(s))",
                py(or(get(cur, "name"), get(cur, "value"))),
                py(get(cur, "since")),
                py(get(cur, "state")),
                py(get(v, "changes"))
            ));
            for e in arr(get(v, "episodes")) {
                out.push(line(&format!(
                    "    {}  {} .. {}  [{}] restated {}x{}",
                    py(or(get(&e, "name"), get(&e, "value"))),
                    py(get(&e, "since")),
                    if truthy(get(&e, "until")) {
                        py(get(&e, "until"))
                    } else {
                        "now".into()
                    },
                    py(get(&e, "doc_id")),
                    py(get(&e, "restated")),
                    if truthy(get(&e, "contested")) {
                        "  CONTESTED"
                    } else {
                        ""
                    }
                )));
            }
        }
    }
    out.join("\n")
}
