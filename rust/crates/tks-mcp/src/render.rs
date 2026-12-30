//! `tks/mcp_daily.py` `render`: the short text block of a read result (the full result travels as `structuredContent`). Python
//! f-string semantics are kept: `str()` of a value (`None`, `True`, a dict's repr), `x or y` truthiness, `.get(k, default)` (a key that
//! is present but null is `None`, not the default). A rendering that would raise in the reference (a row that is not an object) gives the
//! compact JSON instead, as the reference's `except Exception` does.

use serde_json::{Map, Value};
use std::fmt::Write as _;
use tks_core::pyval::{py_repr, py_str, truthy};

/// `mcp_daily.TEXT_CAP`
pub const TEXT_CAP: usize = 2000;
const MAX_ROWS: usize = 5;

/// The renderers another port package owns (history, entity pages, graph, my asks). `None` = not landed: the compact JSON is the text.
pub type External = fn(&Value) -> Option<String>;

/// Hooks for the renderers of other packages; empty until they land (registered by the binaries).
#[derive(Debug, Clone, Copy, Default)]
pub struct Renderers {
    pub history: Option<External>,
    pub revision_page: Option<External>,
    pub asks: Option<External>,
}

type M = Map<String, Value>;
type R = Option<String>;

/// `str(m.get(k))`
fn s(m: &M, k: &str) -> String {
    m.get(k).map_or_else(|| "None".into(), py_str)
}

/// `str(m.get(k, default))`
fn sd(m: &M, k: &str, default: &str) -> String {
    m.get(k).map_or_else(|| default.to_string(), py_str)
}

/// `a or b or ...` over keys: the first truthy value, else the last one (`None` when absent)
fn or_keys<'a>(m: &'a M, keys: &[&str]) -> Option<&'a Value> {
    let mut last = None;
    for k in keys {
        last = m.get(*k);
        if last.is_some_and(truthy) {
            return last;
        }
    }
    last
}

/// `str(a or b or ... or default)`
fn or_str(m: &M, keys: &[&str], default: &str) -> String {
    match or_keys(m, keys) {
        Some(v) if truthy(v) => py_str(v),
        _ => default.to_string(),
    }
}

/// `str(a or b ...)` with no default: the last value's `str` (`None` when absent)
fn or_none(m: &M, keys: &[&str]) -> String {
    or_keys(m, keys).map_or_else(|| "None".into(), py_str)
}

fn list<'a>(m: &'a M, k: &str) -> &'a [Value] {
    match m.get(k) {
        Some(Value::Array(a)) => a,
        _ => &[],
    }
}

fn obj<'a>(m: &'a M, k: &str) -> Option<&'a M> {
    match m.get(k) {
        Some(Value::Object(o)) => Some(o),
        _ => None,
    }
}

fn empty() -> &'static M {
    static E: std::sync::OnceLock<M> = std::sync::OnceLock::new();
    E.get_or_init(M::new)
}

/// `(m.get(k) or {})`
fn obj_or_empty<'a>(m: &'a M, k: &str) -> &'a M {
    obj(m, k).unwrap_or_else(|| empty())
}

fn clip(t: &str, n: usize) -> String {
    t.chars().take(n).collect()
}

/// `_q(x, n)`: whitespace collapsed, at most n characters (the last one an ellipsis)
fn q(x: Option<&Value>, n: usize) -> String {
    let raw = match x {
        Some(v) if truthy(v) => py_str(v),
        _ => String::new(),
    };
    let t: Vec<&str> = raw.split_whitespace().collect();
    tks_textnorm::clip_ellipsis(&t.join(" "), n)
}

fn src(r: &M) -> String {
    let doc = or_str(r, &["doc_id", "source_doc", "source"], "");
    let date = clip(
        &or_str(r, &["doc_date", "date", "valid_from", "observed_at"], ""),
        10,
    );
    [doc, date]
        .into_iter()
        .filter(|x| !x.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

fn confirmed(m: &M) -> bool {
    m.get("confirmed").is_none_or(truthy)
}

fn fact_line(r: &M) -> String {
    let sub = or_str(r, &["subject_name", "subject_surface", "subject"], "");
    let o = or_str(r, &["object_name", "object_surface", "object"], "");
    let mark = if confirmed(r) { "" } else { " [unconfirmed]" };
    format!(
        "- {sub} {} {o}{mark} ({}): \"{}\"",
        sd(r, "predicate", ""),
        src(r),
        q(r.get("quote"), 120)
    )
}

fn rec_line(r: &M) -> String {
    let who = or_str(r, &["owner_name", "owner_surface", "owner", "addressee"], "?");
    let due = or_str(r, &["due_display", "due"], "");
    let due = if due.is_empty() {
        String::new()
    } else {
        format!(" due {due}")
    };
    format!(
        "- [{}/{}] {who}{due}: {} ({})",
        sd(r, "kind", ""),
        sd(r, "status", ""),
        q(r.get("text"), 120),
        src(r)
    )
}

/// `isinstance(total, int)` (a bool is an int in Python)
fn as_int(v: Option<&Value>) -> Option<i64> {
    match v {
        Some(Value::Number(n)) if !n.is_f64() => n.as_i64(),
        Some(Value::Bool(b)) => Some(i64::from(*b)),
        _ => None,
    }
}

fn more(rows: &[Value], total: Option<&Value>) -> String {
    let n = as_int(total).unwrap_or_else(|| i64::try_from(rows.len()).unwrap_or(0));
    if n > 5 {
        format!("\n  ... {} more", n - 5)
    } else {
        String::new()
    }
}

fn rows_of(a: &[Value], n: usize) -> Option<Vec<&M>> {
    a.iter().take(n).map(Value::as_object).collect()
}

/// `len(x)` of a value `or []` (a non-list value of a key that should be a list: the reference would fail on most uses)
fn len_of(m: &M, k: &str) -> Option<usize> {
    match m.get(k) {
        None | Some(Value::Null) => Some(0),
        Some(Value::Array(a)) => Some(a.len()),
        Some(Value::Object(o)) => Some(o.len()),
        Some(Value::String(s)) => Some(s.chars().count()),
        Some(v) if !truthy(v) => Some(0),
        _ => None,
    }
}

fn ask(r: &M) -> R {
    let res = obj_or_empty(r, "subject_resolution");
    let mut head = format!("{} {}", s(r, "status"), sd(r, "slot", ""));
    if res.get("name").is_some_and(truthy) {
        let _ = write!(
            head,
            " (subject: {} [{}], {})",
            s(res, "name"),
            s(res, "entity_id"),
            s(res, "how")
        );
    }
    let mut lines = vec![head];
    if r.get("answer").is_some_and(|v| !v.is_null()) {
        lines.push(format!("answer: {}", s(r, "answer")));
    }
    for m in rows_of(list(r, "members"), 10)? {
        lines.push(format!(
            "- {} since {} ({})",
            or_none(m, &["who", "value", "object"]),
            sd(m, "since", ""),
            sd(m, "source", "")
        ));
    }
    for c in rows_of(list(r, "candidates"), MAX_ROWS)? {
        lines.push(format!("- candidate {} {}", s(c, "entity_id"), sd(c, "name", "")));
    }
    let vals = list(r, "values");
    for v in rows_of(vals, MAX_ROWS)? {
        lines.push(format!(
            "- {} [{}] ({}): \"{}\"",
            or_none(v, &["value", "object"]),
            sd(v, "role", ""),
            src(v),
            q(v.get("quote"), 120)
        ));
    }
    if let Some(last) = lines.last_mut() {
        last.push_str(&more(vals, None));
    }
    if r.get("unconfirmed").is_some_and(truthy) {
        lines.push(format!("{} unconfirmed row(s)", len_of(r, "unconfirmed")?));
    }
    Some(lines.join("\n"))
}

fn query(r: &M) -> R {
    let ents: Vec<String> = rows_of(list(r, "entities"), 3)?
        .into_iter()
        .map(|e| format!("{} [{}]", s(e, "name"), s(e, "entity_id")))
        .collect();
    let ents = if ents.is_empty() {
        "no entity".to_string()
    } else {
        ents.join(", ")
    };
    let (facts, recs) = (list(r, "facts"), list(r, "commitments"));
    let mut lines = vec![format!(
        "{} -> {ents}: {} fact(s), {} commitment(s)",
        r.get("query").map_or_else(|| "None".into(), py_repr),
        len_of(r, "facts")?,
        len_of(r, "commitments")?
    )];
    lines.extend(rows_of(facts, MAX_ROWS)?.into_iter().map(fact_line));
    lines.extend(rows_of(recs, MAX_ROWS)?.into_iter().map(rec_line));
    Some(lines.join("\n"))
}

fn search(r: &M) -> R {
    let rows = list(r, "rows");
    let total = r.get("total").map_or_else(|| rows.len().to_string(), py_str);
    let relaxed = if r.get("relaxed").is_some_and(truthy) {
        " (relaxed: not every word)"
    } else {
        ""
    };
    let mut lines = vec![format!(
        "{total} hit(s) for {}{relaxed}",
        r.get("query").map_or_else(|| "None".into(), py_repr)
    )];
    for x in rows_of(rows, MAX_ROWS)? {
        let also = if x.get("also_count").is_some_and(truthy) {
            format!(" (+{} more with the same text)", s(x, "also_count"))
        } else {
            String::new()
        };
        lines.push(format!(
            "- [{}] {} {}: {}{also}",
            s(x, "kind"),
            sd(x, "doc_date", ""),
            q(x.get("doc_title"), 50),
            q(or_keys(x, &["text", "summary"]), 120)
        ));
    }
    Some(lines.join("\n") + &more(rows, r.get("total")))
}

fn commitments(r: &M) -> R {
    if r.get("groups").is_some_and(truthy) {
        let groups = list(r, "groups");
        let mut lines = vec![format!("{} group(s)", len_of(r, "groups")?)];
        for g in rows_of(groups, 10)? {
            let n = match g.get("count") {
                Some(v) => py_str(v),
                None => sd(g, "n", ""),
            };
            lines.push(format!(
                "- {}: {n}",
                or_none(g, &["key", "label", "doc_id", "owner"])
            ));
        }
        return Some(lines.join("\n"));
    }
    let rows = list(r, "commitments");
    let total = r.get("total").map_or_else(|| rows.len().to_string(), py_str);
    let mut lines = vec![format!("{total} record(s)")];
    lines.extend(rows_of(rows, MAX_ROWS)?.into_iter().map(rec_line));
    Some(lines.join("\n") + &more(rows, r.get("total")))
}

fn count_or(c: &M, k: &str, n: usize) -> String {
    c.get(k).map_or_else(|| n.to_string(), py_str)
}

#[allow(clippy::too_many_lines)] // one section after the other, as `_entity`
fn entity(r: &M, ext: &Renderers) -> R {
    match r.get("page").and_then(Value::as_str) {
        Some("surface") if r.contains_key("provisional") => return Some(provisional_page(r)),
        Some("surface") => return surface(r),
        Some("revision") => return ext.revision_page.and_then(|f| f(&Value::Object(r.clone()))),
        _ => {}
    }
    let (e, c) = (obj_or_empty(r, "entity"), obj_or_empty(r, "counts"));
    let stale = obj_or_empty(r, "actions_possibly_stale")
        .get("count")
        .filter(|v| truthy(v))
        .cloned()
        .unwrap_or(Value::from(0));
    let aliases: Vec<String> = list(e, "aliases").iter().map(py_str).collect();
    let mut second = format!(
        "records {} in {} documents; open actions {} (+{} possibly stale) as of {}",
        sd(c, "records", "0"),
        sd(c, "documents", "0"),
        sd(c, "actions", "0"),
        py_str(&stale),
        or_str(r, &["actions_as_of"], "-")
    );
    if r.get("truncated").is_some_and(truthy) {
        let t: Vec<String> = list(r, "truncated").iter().map(py_str).collect();
        let _ = write!(second, "; shown shorter: {} (pass limits for more)", t.join(", "));
    }
    let mut lines = vec![
        format!(
            "{} ({}, {}); aliases: {}",
            s(e, "name"),
            s(e, "type"),
            s(e, "entity_id"),
            q(Some(&Value::String(aliases.join(", "))), 90)
        ),
        second,
    ];
    let rel = list(r, "relations");
    if !rel.is_empty() {
        let parts: Vec<String> = rows_of(rel, 8)?
            .into_iter()
            .map(|x| {
                format!(
                    "{} {}{}",
                    s(x, "relation"),
                    or_none(x, &["other_name", "other", "value"]),
                    if confirmed(x) { "" } else { "?" }
                )
            })
            .collect();
        lines.push(format!(
            "relations ({}): {}",
            count_or(c, "relations", rel.len()),
            q(Some(&Value::String(parts.join("; "))), 220)
        ));
    }
    let acts = list(r, "actions");
    if !acts.is_empty() || truthy(&stale) {
        lines.push(format!(
            "open actions ({}, overdue and upcoming first):",
            count_or(c, "actions", acts.len())
        ));
        for x in rows_of(acts, 4)? {
            lines.push(format!("  {}", &rec_line(x)[2..]));
        }
        if truthy(&stale) {
            lines.push(format!(
                "  possibly stale ({}): due or stated before the last weeks; in actions_possibly_stale",
                py_str(&stale)
            ));
        }
    }
    if let Some(av) = r
        .get("availability")
        .and_then(Value::as_object)
        .filter(|a| a.get("count").is_some_and(truthy))
    {
        lines.push(format!(
            "away / availability ({}, newest first):",
            py_str(av.get("count").unwrap_or(&Value::Null))
        ));
        for x in rows_of(list(av, "rows"), 4)? {
            lines.push(format!("  {}", &rec_line(x)[2..]));
        }
    }
    for (key, label, ckey) in [
        ("decision_records", "decisions", "decisions"),
        ("risks", "risks / blockers", "risks"),
    ] {
        let rows = list(r, key);
        if !rows.is_empty() {
            lines.push(format!("{label} ({}):", count_or(c, ckey, rows.len())));
            for x in rows_of(rows, 2)? {
                lines.push(format!("  {}", &rec_line(x)[2..]));
            }
        }
    }
    let tl = list(r, "timeline");
    if !tl.is_empty() {
        let parts: Vec<String> = rows_of(tl, 3)?
            .into_iter()
            .map(|x| {
                format!(
                    "{}={} {} [{}]",
                    s(x, "predicate"),
                    s(x, "value"),
                    or_str(x, &["valid_from"], ""),
                    or_str(x, &["label", "role"], "")
                )
            })
            .collect();
        lines.push(format!(
            "timeline ({}): {}",
            count_or(c, "timeline", tl.len()),
            q(Some(&Value::String(parts.join("; "))), 200)
        ));
    }
    let relt = list(r, "related");
    if !relt.is_empty() {
        let parts: Vec<String> = rows_of(relt, 6)?
            .into_iter()
            .map(|x| format!("{} ({})", or_none(x, &["name", "entity_id"]), s(x, "docs")))
            .collect();
        lines.push(format!(
            "related (same documents; suggestions, not facts): {}",
            q(Some(&Value::String(parts.join("; "))), 200)
        ));
    }
    let docs = list(r, "documents");
    if !docs.is_empty() {
        lines.push(format!(
            "documents ({}, strongest link first):",
            count_or(c, "documents", docs.len())
        ));
        for d in rows_of(docs, 3)? {
            lines.push(format!(
                "  {} {} {}",
                or_str(d, &["date"], "-"),
                s(d, "doc_id"),
                q(d.get("title"), 60)
            ));
        }
    }
    Some(lines.join("\n"))
}

fn surface(r: &M) -> R {
    let c = obj_or_empty(r, "counts");
    let mut lines = vec![format!(
        "{} is not an entity: {} row(s) whose quote names it in {} document(s)",
        r.get("surface").map_or_else(|| "None".into(), py_repr),
        sd(c, "rows", "0"),
        sd(c, "documents", "0")
    )];
    for v in rows_of(list(r, "variants"), 3)? {
        let reasons: Vec<String> = list(v, "reasons").iter().map(py_str).collect();
        lines.push(format!(
            "likely variant: {} [{}] {}",
            s(v, "form"),
            s(v, "entity_id"),
            q(Some(&Value::String(reasons.join("; "))), 90)
        ));
    }
    if r.get("candidates").is_some_and(truthy) {
        let parts: Vec<String> = rows_of(list(r, "candidates"), 4)?
            .into_iter()
            .map(|x| format!("{} [{}] {}", s(x, "name"), s(x, "entity_id"), s(x, "how")))
            .collect();
        lines.push(format!("candidates: {}", parts.join("; ")));
    }
    if r.get("suggest").is_some_and(truthy) {
        let sg = obj(r, "suggest")?;
        lines.push(format!(
            "suggest: {} {} ({})",
            s(sg, "operation"),
            tks_core::pyjson::dumps(sg.get("args").unwrap_or(&Value::Null)),
            s(sg, "why")
        ));
    }
    let docs = rows_of(list(r, "documents"), 8)?;
    let per = (10 / docs.len().max(1)).max(1);
    for d in docs {
        lines.push(format!(
            "- {} {} {} ({} row(s))",
            or_str(d, &["date"], "-"),
            s(d, "doc_id"),
            q(d.get("title"), 50),
            s(d, "matches")
        ));
        for x in list(d, "passages").iter().take(1) {
            lines.push(format!("    text: \"{}\"", q(Some(x), 150)));
        }
        for x in rows_of(list(d, "rows"), per)? {
            lines.push(format!("    \"{}\"", q(or_keys(x, &["quote", "text"]), 140)));
        }
    }
    Some(lines.join("\n"))
}

/// EA-4: a provisional entity's page: its identity first, then the surface page of its name.
fn provisional_page(r: &M) -> String {
    let p = obj_or_empty(r, "provisional");
    let al: Vec<String> = list(p, "aliases").iter().map(py_str).collect();
    let head = format!(
        "PROVISIONAL {} ({}, {}; {}) in {} document(s); forms: {}. Retrieval and grouping only: never a fact subject.",
        s(p, "name"),
        s(p, "type"),
        s(p, "entity_id"),
        list(p, "kinds").iter().map(py_str).collect::<Vec<_>>().join("/"),
        s(p, "docs"),
        q(Some(&Value::String(al.join(", "))), 90)
    );
    let mut rest = r.clone();
    rest.remove("provisional");
    let promote = rest.remove("suggest");
    // R5-3: the surface page's own first line ("... is not an entity") and its suggestion contradict the header: the rows line
    // without that claim, then the promote path with the anchor's type
    let mut body: Vec<String> = if obj_or_empty(&rest, "counts").get("rows").is_some() {
        let page = surface(&rest).unwrap_or_default();
        let mut lines: Vec<String> = page.lines().map(str::to_string).collect();
        if !lines.is_empty() {
            let c = obj_or_empty(&rest, "counts");
            lines[0] = format!(
                "{} row(s) whose quote names it in {} document(s)",
                sd(c, "rows", "0"),
                sd(c, "documents", "0")
            );
        }
        lines
    } else {
        let ids: Vec<String> = list(p, "doc_ids").iter().rev().take(10).map(py_str).collect();
        vec![format!("documents (newest first): {}", ids.join(", "))]
    };
    if let Some(Value::Object(sg)) = &promote {
        body.insert(
            1.min(body.len()),
            format!("promote: {} ({})", s(sg, "cli"), s(sg, "why")),
        );
    }
    let body = body.join("\n");
    format!("{head}\n{body}")
}

fn entities(r: &M) -> R {
    let ms = list(r, "matches");
    let mut lines = vec![format!(
        "{} match(es) for {}",
        ms.len(),
        r.get("query").map_or_else(|| "None".into(), py_repr)
    )];
    for m in rows_of(ms, 10)? {
        let e = obj(m, "entity")?;
        lines.push(format!(
            "- {} {} ({}) {} {}",
            s(e, "entity_id"),
            s(e, "name"),
            s(e, "type"),
            s(m, "how"),
            s(m, "score")
        ));
    }
    // EA-4: provisional matches (identity anchors), listed after the registry's
    for m in list(r, "provisional").iter().take(5) {
        let Some(m) = m.as_object() else { continue };
        let e = obj_or_empty(m, "entity");
        lines.push(format!(
            "- PROVISIONAL {} {} ({}) {} {} [{}; {} doc(s)]",
            s(e, "entity_id"),
            s(e, "name"),
            s(e, "type"),
            s(m, "how"),
            s(m, "score"),
            s(m, "kind"),
            s(m, "docs")
        ));
    }
    Some(lines.join("\n"))
}

fn timeline(r: &M) -> R {
    let head = match r.get("headline") {
        Some(v) if truthy(v) => py_str(v),
        _ => format!(
            "timeline of {}",
            r.get("query").map_or_else(|| "None".into(), py_repr)
        ),
    };
    let mut lines = vec![head];
    for d in rows_of(list(r, "documents"), MAX_ROWS)? {
        let rt = match d.get("records_total") {
            Some(v) => py_str(v),
            None => len_of(d, "records")?.to_string(),
        };
        lines.push(format!(
            "- {} {} {}: {} value(s), {rt} record(s)",
            s(d, "date"),
            s(d, "doc_id"),
            q(d.get("title"), 60),
            len_of(d, "values")?
        ));
    }
    if let Some(Value::Object(h)) = r.get("history") {
        for (pred, h) in h {
            let h = h.as_object()?;
            if pred == "decisions" {
                lines.push(format!(
                    "decisions: {} ({} superseded)",
                    s(h, "total"),
                    s(h, "superseded")
                ));
                continue;
            }
            let cur = obj_or_empty(h, "current");
            lines.push(format!(
                "{pred}: {} since {} ({}, {} change(s))",
                or_none(cur, &["name", "value"]),
                s(cur, "since"),
                s(cur, "state"),
                s(h, "changes")
            ));
            for e in rows_of(list(h, "episodes"), MAX_ROWS)? {
                lines.push(format!(
                    "  {} {}..{} [{}]{}",
                    or_none(e, &["name", "value"]),
                    s(e, "since"),
                    or_str(e, &["until"], "now"),
                    s(e, "doc_id"),
                    if e.get("contested").is_some_and(truthy) {
                        " contested"
                    } else {
                        ""
                    }
                ));
            }
        }
    } else if r.get("history").is_some_and(truthy) {
        return None;
    }
    Some(lines.join("\n"))
}

/// A word of a line that is a date, a time or a part of one (RC-22): `2030-02-03`, `2030-02-03T10:00Z`, `3/4`, `3/4/2030`, `10:30`,
/// `10:30am`, `am` / `pm` / `utc` / `z`, a month or weekday name. `strong` without a bare number (a bare day or year is a date part
/// only on a line that has a strong one).
fn date_word(w: &str, strong: bool) -> bool {
    let t = w.trim_matches(|c: char| !c.is_alphanumeric()).to_lowercase();
    if t.is_empty() {
        return false;
    }
    let b = t.as_bytes();
    let digits_and = |extra: &[u8]| b.iter().all(|c| c.is_ascii_digit() || extra.contains(c));
    let iso = b.len() >= 10
        && b[..10].iter().enumerate().all(|(i, c)| {
            if i == 4 || i == 7 {
                *c == b'-'
            } else {
                c.is_ascii_digit()
            }
        });
    let slash = digits_and(b"/") && (1..=2).contains(&t.matches('/').count()) && !t.starts_with('/');
    let clock = {
        let core = t
            .trim_end_matches("am")
            .trim_end_matches("pm")
            .trim_end_matches('z');
        core.contains(':') && core.bytes().all(|c| c.is_ascii_digit() || c == b':' || c == b'.')
    };
    let word = ["am", "pm", "utc", "z", "pt", "pst", "pdt", "gmt"].contains(&t.as_str())
        || tks_dates::is_month_prefix(&t)
        || tks_dates::is_weekday_prefix(&t);
    let number = digits_and(b"") && (t.len() <= 2 || t.len() == 4)
        || ["st", "nd", "rd", "th"].iter().any(|x| {
            t.strip_suffix(x)
                .is_some_and(|d| !d.is_empty() && d.len() <= 2 && d.bytes().all(|c| c.is_ascii_digit()))
        });
    iso || slash || clock || word || (!strong && number)
}

/// The words in which a changed line differs, when they are all dates or times (RC-22): `(old words, new words)`.
fn date_change(old: &str, new: &str) -> Option<(String, String)> {
    let (a, b): (Vec<&str>, Vec<&str>) = (old.split_whitespace().collect(), new.split_whitespace().collect());
    if a.len() != b.len() || a == b {
        return None;
    }
    let strong = a.iter().chain(&b).any(|w| date_word(w, true));
    let diff: Vec<usize> = (0..a.len()).filter(|i| a[*i] != b[*i]).collect();
    let ok = strong
        && diff
            .iter()
            .all(|i| date_word(a[*i], false) && date_word(b[*i], false));
    ok.then(|| {
        let pick = |x: &[&str]| {
            diff.iter()
                .map(|i| x[*i].trim_end_matches([',', ';', '.']))
                .collect::<Vec<_>>()
                .join(" ")
        };
        (pick(&a), pick(&b))
    })
}

/// RC-22: what the header says about the dates of a diff: `only the date changed (<old> -> <new>)` when every changed line differs
/// only in dates or times and nothing was added or removed (the whole diff, not a cut page), else `date changed (...)` beside the
/// other changes when some line did.
fn date_note(t: &M) -> Option<String> {
    let sections = list(t, "sections");
    let mut pairs: Vec<(String, String)> = Vec::new();
    let mut other = false;
    for sec in sections.iter().filter_map(Value::as_object) {
        if !list(sec, "added").is_empty()
            || !list(sec, "removed").is_empty()
            || sec.get("status").and_then(Value::as_str) != Some("changed")
        {
            other = true;
        }
        for c in list(sec, "changed").iter().filter_map(Value::as_object) {
            let get = |k: &str| c.get(k).and_then(Value::as_str).unwrap_or("");
            match date_change(get("old"), get("new")) {
                Some(p) => pairs.push(p),
                None => other = true,
            }
        }
    }
    let (o, n) = pairs.first()?;
    let cut =
        t.get("truncated").is_some_and(truthy) || t.get("offset").and_then(Value::as_u64).unwrap_or(0) > 0;
    Some(if other || cut {
        format!("date changed ({o} -> {n}) beside other changes")
    } else {
        format!("only the date changed ({o} -> {n})")
    })
}

fn diff(r: &M) -> R {
    let t = obj_or_empty(r, "text");
    let (older, newer) = (obj_or_empty(r, "older"), obj_or_empty(r, "newer"));
    let mut lines = vec![format!(
        "{} r{} ({}) -> r{} ({}): {}",
        s(r, "doc_id"),
        s(older, "revision"),
        s(older, "date"),
        s(newer, "revision"),
        s(newer, "date"),
        s(t, "counts")
    )];
    if let Some(n) = date_note(t) {
        lines[0].push_str("; ");
        lines[0].push_str(&n);
    }
    for sec in rows_of(list(t, "sections"), MAX_ROWS)? {
        lines.push(format!("## {} ({})", s(sec, "heading"), s(sec, "status")));
        for c in rows_of(list(sec, "changed"), usize::MAX)? {
            lines.push(format!(
                "  - {}\n  + {}",
                q(c.get("old"), 200),
                q(c.get("new"), 200)
            ));
        }
        lines.extend(
            list(sec, "removed")
                .iter()
                .map(|x| format!("  - {}", q(Some(x), 200))),
        );
        lines.extend(
            list(sec, "added")
                .iter()
                .map(|x| format!("  + {}", q(Some(x), 200))),
        );
    }
    let rows = obj_or_empty(r, "rows");
    if !rows.is_empty() {
        lines.push(format!("rows: {}", s(rows, "counts")));
    }
    Some(lines.join("\n"))
}

fn neighbours(r: &M) -> R {
    let (e, edges) = (obj_or_empty(r, "entity"), list(r, "edges"));
    let mut lines = vec![format!(
        "{} [{}]: {} node(s), {} edge(s) within depth {}",
        s(e, "name"),
        s(e, "entity_id"),
        len_of(r, "nodes")?,
        edges.len(),
        s(r, "depth")
    )];
    for x in rows_of(edges, 8)? {
        lines.push(format!(
            "- {} -{}-> {}{}",
            or_none(x, &["source_name", "source"]),
            s(x, "predicate"),
            or_none(x, &["target_name", "target"]),
            if confirmed(x) { "" } else { " [staged]" }
        ));
    }
    Some(lines.join("\n") + if edges.len() > 8 { "\n  ..." } else { "" })
}

fn path(r: &M) -> R {
    let (sv, tv) = (obj_or_empty(r, "source"), obj_or_empty(r, "target"));
    let tier = if r.get("tier").is_some_and(truthy) {
        format!(" (tier {})", s(r, "tier"))
    } else {
        String::new()
    };
    let mut lines = vec![format!(
        "{} {} -> {}{tier}",
        s(r, "status"),
        s(sv, "name"),
        s(tv, "name")
    )];
    for p in rows_of(list(r, "paths"), 3)? {
        let hops: Vec<String> = rows_of(list(p, "hops"), usize::MAX)?
            .into_iter()
            .map(|h| {
                format!(
                    "{} -{}-> {}",
                    or_none(h, &["source_name", "source"]),
                    s(h, "predicate"),
                    or_none(h, &["target_name", "target"])
                )
            })
            .collect();
        lines.push(format!("- {}", hops.join(" ; ")));
    }
    Some(lines.join("\n"))
}

fn documents(r: &M) -> R {
    let items = list(r, "items");
    let total = r.get("total").map_or_else(|| items.len().to_string(), py_str);
    let mut lines = vec![format!("{total} document(s)")];
    for d in rows_of(items, 10)? {
        lines.push(format!(
            "- {} {} {} {}",
            s(d, "doc_id"),
            s(d, "date"),
            or_none(d, &["kind", "fidelity"]),
            q(d.get("title"), 70),
        ));
    }
    Some(lines.join("\n") + if items.len() > 10 { "\n  ..." } else { "" })
}

fn document(r: &M) -> String {
    let d = obj_or_empty(r, "document");
    let rev = match r.get("revision") {
        Some(v) => py_str(v),
        None => s(d, "revision"),
    };
    let mut out = format!(
        "{} r{rev} {} {} {}",
        s(d, "doc_id"),
        s(d, "date"),
        s(d, "fidelity"),
        or_str(d, &["title"], "")
    );
    if let Some(Value::String(t)) = r.get("text") {
        let _ = write!(out, "\ntext: {} chars", t.chars().count());
    }
    out
}

/// `str.splitlines()[0]`
fn first_line(t: &str) -> &str {
    let end = t
        .char_indices()
        .find(|(_, c)| {
            matches!(
                c,
                '\n' | '\r'
                    | '\u{b}'
                    | '\u{c}'
                    | '\u{1c}'
                    | '\u{1d}'
                    | '\u{1e}'
                    | '\u{85}'
                    | '\u{2028}'
                    | '\u{2029}'
            )
        })
        .map_or(t.len(), |(i, _)| i);
    &t[..end]
}

fn pack(r: &M) -> R {
    let qs = list(r, "questions");
    let mut lines = vec![format!("{} question(s); answer with tks_review_answer", qs.len())];
    for x in rows_of(qs, 10)? {
        let text = match x.get("text") {
            Some(Value::String(t)) if !t.is_empty() => first_line(t).to_string(),
            Some(v) if truthy(v) => return None,
            _ => String::new(),
        };
        let choices: Vec<String> = list(x, "choices").iter().map(py_str).collect();
        lines.push(format!(
            "- {}: {} | choices: {}",
            s(x, "id"),
            q(Some(&Value::String(text)), 100),
            choices.join(", ")
        ));
    }
    Some(lines.join("\n"))
}

fn events(r: &M) -> R {
    let ev = list(r, "events");
    let total = r.get("total").map_or_else(|| ev.len().to_string(), py_str);
    let mut lines = vec![format!("{total} event(s)")];
    for e in rows_of(ev, 10)? {
        lines.push(format!(
            "- {} {} {} -> {} {} {}{}",
            s(e, "event_id"),
            s(e, "status"),
            or_str(e, &["surface"], ""),
            or_str(e, &["entity_id"], ""),
            sd(e, "actor", ""),
            clip(&or_str(e, &["decided_at"], ""), 10),
            if e.get("reverted").is_some_and(truthy) {
                " [reverted]"
            } else {
                ""
            }
        ));
    }
    Some(lines.join("\n"))
}

fn flat(r: &M) -> String {
    r.iter()
        .filter(|(_, v)| !v.is_array() && !v.is_object())
        .map(|(k, v)| format!("{k} {}", py_str(v)))
        .collect::<Vec<_>>()
        .join(", ")
}

/// `mcp_daily.render(op, result)`: the operation's rendering, or the compact JSON when it has none or the rendering fails; at most
/// [`TEXT_CAP`] characters.
#[must_use]
pub fn render(op: &str, result: &Value, ext: &Renderers) -> String {
    let text = result.as_object().and_then(|r| match op {
        "facts.history" => ext.history.and_then(|f| f(result)),
        "documents.diff" => diff(r),
        "commitments.asks" => ext.asks.and_then(|f| f(result)),
        "facts.ask" => ask(r),
        "facts.query" => query(r),
        "facts.search" => search(r),
        "commitments.query" => commitments(r),
        "entities.get" => entity(r, ext),
        "entities.search" => entities(r),
        "facts.timeline" => timeline(r),
        "graph.neighbourhood" => neighbours(r),
        "graph.path" => path(r),
        "documents.list" => documents(r),
        "documents.get" => Some(document(r)),
        "clarifications.pack" => pack(r),
        "registry.events" => events(r),
        "workspace.stats" => Some(flat(r)),
        _ => None,
    });
    cap(&text.unwrap_or_else(|| tks_core::pyjson::dumps_compact(result, false)))
}

/// At most [`TEXT_CAP`] characters, the last one an ellipsis.
#[must_use]
pub fn cap(text: &str) -> String {
    tks_textnorm::clip_ellipsis(text, TEXT_CAP)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn stats_and_fallback() {
        let r = Renderers::default();
        assert_eq!(
            render(
                "workspace.stats",
                &json!({"facts": 1, "x": null, "y": true, "l": [1]}),
                &r
            ),
            "facts 1, x None, y True"
        );
        assert_eq!(render("tasks.status", &json!({"a": "é"}), &r), "{\"a\":\"é\"}");
        assert_eq!(
            render(
                "facts.search",
                &json!({"query": "it's", "total": 0, "rows": []}),
                &r
            ),
            "0 hit(s) for \"it's\""
        );
    }

    #[allow(clippy::needless_pass_by_value)] // test helper
    fn diff_of(sections: Value, truncated: bool) -> String {
        let r = json!({"doc_id": "tk-2030", "older": {"revision": 1, "date": "2030-02-03"}, "newer": {"revision": 2, "date": "2030-02-05"},
                       "text": {"sections": sections, "counts": {"changed": 1}, "truncated": truncated, "offset": 0}});
        render("documents.diff", &r, &Renderers::default())
    }

    fn changed(pairs: &[(&str, &str)]) -> Value {
        json!([{"status": "changed", "heading": "(top)", "removed": [], "added": [],
                "changed": pairs.iter().map(|(o, n)| json!({"old": o, "new": n})).collect::<Vec<_>>()}])
    }

    /// RC-22 `class_doc_diff_says_only_the_date_changed`: a diff whose every changed line differs only in dates or times (ISO days,
    /// timestamps, `3/4/2030`, month names, weekdays, clock times, `last updated on 17 Dec ...`) says `only the date changed (<old> ->
    /// <new>)` in its header; with other changes too it says `date changed (...) beside other changes`. Near-misses: a count, a version
    /// number or a priority that changed is no date; a line added; a cut page.
    #[test]
    fn class_doc_diff_says_only_the_date_changed() {
        let only: [(&str, &str, &str); 7] = [
            (
                "Date: 2030-02-03",
                "Date: 2030-02-05",
                "(2030-02-03 -> 2030-02-05)",
            ),
            (
                "Updated: 2030-02-03T10:04:38Z",
                "Updated: 2030-02-05T09:12:00Z",
                "(2030-02-03T10:04:38Z -> 2030-02-05T09:12:00Z)",
            ),
            (
                "Last updated 3/4/2030 10:30 AM",
                "Last updated 3/6/2030 9:15 AM",
                "(3/4/2030 10:30 -> 3/6/2030 9:15)",
            ),
            (
                "As of Monday, March 4",
                "As of Wednesday, March 6",
                "(Monday 4 -> Wednesday 6)",
            ),
            (
                "This ticket was last updated on 17 Dec 2030 10:09Z.",
                "This ticket was last updated on 19 Dec 2030 10:14Z.",
                "(17 10:09Z -> 19 10:14Z)",
            ),
            ("Reviewed Feb 3, 2031", "Reviewed Feb 10, 2031", "(3 -> 10)"),
            (
                "Next sync: Tue 14:00 PT",
                "Next sync: Thu 16:30 PT",
                "(Tue 14:00 -> Thu 16:30)",
            ),
        ];
        for (o, n, want) in only {
            let t = diff_of(changed(&[(o, n)]), false);
            let head = t.lines().next().unwrap();
            assert!(
                head.ends_with(&format!("only the date changed {want}")),
                "{o} -> {n}: {head}"
            );
            // with another change beside it
            let t = diff_of(
                changed(&[(o, n), ("Owner: Ivo Brandt", "Owner: Ansa Pell")]),
                false,
            );
            assert!(
                t.lines().next().unwrap().contains("beside other changes"),
                "{o}: {t}"
            );
            // a cut page cannot say `only`
            let t = diff_of(changed(&[(o, n)]), true);
            assert!(
                t.lines().next().unwrap().contains("beside other changes"),
                "{o} cut: {t}"
            );
        }
        let not_dates: [(&str, &str); 5] = [
            ("3 open findings", "4 open findings"),
            ("Version 2.1 deployed", "Version 2.2 deployed"),
            ("Priority: 2", "Priority: 3"),
            ("Owner: Ivo Brandt", "Owner: Ansa Pell"),
            ("Retries 12 of 40", "Retries 13 of 40"),
        ];
        for (o, n) in not_dates {
            let t = diff_of(changed(&[(o, n)]), false);
            assert!(
                !t.lines().next().unwrap().contains("date changed"),
                "{o} -> {n}: {t}"
            );
        }
        // a line added beside a date change: not `only`
        let sec = json!([{"status": "changed", "heading": "(top)", "removed": [], "added": ["A new comment."],
                          "changed": [{"old": "Date: 2030-02-03", "new": "Date: 2030-02-05"}]}]);
        assert!(
            diff_of(sec, false)
                .lines()
                .next()
                .unwrap()
                .contains("beside other changes")
        );
    }

    /// R5-3 `class_provisional_page_offers_promotion` (text): a provisional entity's page never says the phrase "is not an entity"
    /// and never suggests `new:Concept` for another type; it shows the promote command with the anchor's type, with rows or with
    /// documents only. Near miss: a plain surface page keeps its own first line and suggestion.
    #[test]
    fn class_provisional_page_text_promotes() {
        let r = Renderers::default();
        for (name, ty, rows) in [
            ("T583920174", "Concept", true),
            ("QRX-410001", "Concept", false),
            ("Tamsin Velbrook", "Person", true),
            ("OrchardFeedService", "Service", false),
            ("orchard-ops-primary", "Team", true),
            ("Harbor Migration Program", "Project", true),
        ] {
            let sl = name.to_lowercase().replace(' ', "-");
            let mut page = json!({"page": "surface", "surface": name,
                "provisional": {"entity_id": format!("anchor:x:{sl}"), "type": ty, "name": name, "kinds": ["x"], "aliases": [name], "docs": 2,
                                "doc_ids": ["d-2030", "d-2031"]},
                "suggest": {"operation": "poc.resolve_clarification", "args": {"surface": name, "action": format!("new:{ty}:{sl}")},
                            "cli": format!("tks clarify resolve '{name}' new {ty} {sl}"), "why": format!("a person's answer makes this provisional {ty} a registry entity")},
                "documents": [{"doc_id": "d-2031", "date": "2031-01-02", "title": "t", "matches": 1, "rows": [{"quote": format!("{name} again")}]}]});
            if rows {
                page["counts"] = json!({"rows": 1, "documents": 1});
            }
            let text = render("entities.get", &page, &r);
            assert!(text.starts_with("PROVISIONAL "), "{text}");
            assert!(!text.contains("is not an entity"), "{name}: {text}");
            assert!(
                text.contains(&format!("promote: tks clarify resolve '{name}' new {ty} {sl}")),
                "{name}: {text}"
            );
            assert!(!text.contains("suggest:"), "{name}: {text}");
            if ty != "Concept" {
                assert!(!text.contains("new:Concept"), "{name}: {text}");
            }
        }
        let plain = json!({"page": "surface", "surface": "heater coil", "counts": {"rows": 2, "documents": 3},
            "suggest": {"operation": "poc.resolve_clarification", "args": {"surface": "heater coil", "action": "new:Concept:heater-coil"}, "why": "w"},
            "documents": []});
        let text = render("entities.get", &plain, &r);
        assert!(text.starts_with("'heater coil' is not an entity"), "{text}");
        assert!(text.contains("suggest: poc.resolve_clarification"), "{text}");
        assert!(!text.contains("promote:"), "{text}");
    }
}
