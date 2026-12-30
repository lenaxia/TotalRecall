//! `tks.passes_terms.definitions_report`: the markdown report of the evidence collected for unresolved surfaces (`passes definitions`).
//! It proposes nothing.

use crate::terms::term_norm;
use std::collections::{BTreeMap, BTreeSet};
use tks_candidates::{is_generic, normalize};
use tks_core::Error;
use tks_core::SortDyn;
use tks_ontology::py_repr;
use tks_store::{Row, Store, row_str};

type Result<T> = std::result::Result<T, Error>;

#[derive(Default)]
struct Group {
    /// surface -> count, in first-seen order (the reference's dict)
    surfaces: Vec<(String, i64)>,
    docs: BTreeSet<String>,
    /// kind guess -> count, first-seen order
    kinds: Vec<(String, i64)>,
    defs: Vec<Row>,
    /// (what, doc, type guess)
    staged: Vec<(&'static str, String, Option<String>)>,
    quotes: Vec<String>,
}

fn bump(v: &mut Vec<(String, i64)>, k: &str) {
    if let Some(e) = v.iter_mut().find(|(s, _)| s == k) {
        e.1 += 1;
    } else {
        v.push((k.to_string(), 1));
    }
}

fn txt(r: &Row, k: &str) -> Option<String> {
    row_str(r, k).map(str::to_string)
}

fn cut(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

/// The entity forms: `(entity id, forms of at least 2 characters after normalisation)`.
fn entity_forms(store: &dyn Store) -> Result<Vec<(String, BTreeSet<String>)>> {
    let mut aliases: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for r in store.query(
        "SELECT entity_id, alias FROM entity_aliases ORDER BY entity_id, alias",
        &[],
    )? {
        aliases
            .entry(txt(&r, "entity_id").unwrap_or_default())
            .or_default()
            .push(txt(&r, "alias").unwrap_or_default());
    }
    let mut out = Vec::new();
    for e in store.query("SELECT entity_id, name FROM entities ORDER BY entity_id", &[])? {
        let id = txt(&e, "entity_id").unwrap_or_default();
        let mut raw = vec![id.clone(), txt(&e, "name").unwrap_or_default()];
        raw.extend(aliases.get(&id).cloned().unwrap_or_default());
        let fs: BTreeSet<String> = raw
            .iter()
            .map(|x| normalize(x))
            .filter(|f| f.chars().count() >= 2)
            .collect();
        out.push((id, fs));
    }
    Ok(out)
}

/// `definitions_report(store, min_docs, include_generic, limit)`.
#[allow(clippy::too_many_lines)] // one report, in the reference's order
pub fn definitions_report(
    store: &dyn Store,
    min_docs: i64,
    include_generic: bool,
    limit: Option<usize>,
) -> Result<String> {
    // key (term_norm) -> group, plus the dict's insertion order is irrelevant: groups are sorted below
    let mut groups: BTreeMap<String, Group> = BTreeMap::new();
    let d = store.dialect();
    if store.has_table("term_evidence")? {
        let sql = format!(
            "SELECT * FROM term_evidence ORDER BY doc, chunk, term_norm, {}, {}",
            d.nulls_first("quote"),
            d.nulls_first("definition")
        );
        for r in store.query(&sql, &[])? {
            let surface = txt(&r, "term_surface").unwrap_or_default();
            let g = groups.entry(term_norm(&surface)).or_default();
            bump(&mut g.surfaces, &surface);
            g.docs.insert(txt(&r, "doc").unwrap_or_default());
            bump(
                &mut g.kinds,
                &txt(&r, "kind_guess").unwrap_or_else(|| "unknown".into()),
            );
            let kind_blank = row_str(&r, "kind_guess").is_some_and(str::is_empty);
            if kind_blank {
                // `r["kind_guess"] or "unknown"`: an empty guess counts as unknown too
                if let Some(e) = g.kinds.iter_mut().find(|(s, _)| s.is_empty()) {
                    e.0 = "unknown".into();
                }
            }
            if let Some(q) = txt(&r, "quote").filter(|q| !q.is_empty()) {
                g.quotes.push(q);
            }
            if row_str(&r, "definition").is_some_and(|x| !x.is_empty())
                || row_str(&r, "expansion").is_some_and(|x| !x.is_empty())
            {
                g.defs.push(r);
            }
        }
    }
    if store.has_table("staged_entities")? {
        for r in store.query(
            "SELECT surface, doc, type_guess, quote FROM staged_entities ORDER BY surface, doc",
            &[],
        )? {
            let surface = txt(&r, "surface").unwrap_or_default();
            let g = groups.entry(term_norm(&surface)).or_default();
            bump(&mut g.surfaces, &surface);
            let doc = txt(&r, "doc").unwrap_or_default();
            g.docs.insert(doc.clone());
            g.staged.push(("commitment", doc, txt(&r, "type_guess")));
            if let Some(q) = txt(&r, "quote").filter(|q| !q.is_empty()) {
                g.quotes.push(q);
            }
        }
    }
    // an older store without the helper, or no staged_facts table: no rows
    let rows = store.staged_surface_rows("open").unwrap_or_default();
    for r in rows {
        let surface = txt(&r, "surface").unwrap_or_default();
        let g = groups.entry(term_norm(&surface)).or_default();
        bump(&mut g.surfaces, &surface);
        let doc = txt(&r, "doc").unwrap_or_default();
        g.docs.insert(doc.clone());
        g.staged.push(("fact", doc, txt(&r, "type_guess")));
        if let Some(q) = txt(&r, "quote").filter(|q| !q.is_empty()) {
            g.quotes.push(q);
        }
    }

    let forms = entity_forms(store)?;
    let mut ordered: Vec<(&String, &Group)> = groups.iter().collect();
    ordered.sort_by_dyn(|a, b| b.1.docs.len().cmp(&a.1.docs.len()).then_with(|| a.0.cmp(b.0)));
    let mut out: Vec<String> = Vec::new();
    for (key, g) in ordered {
        // `max(surfaces, key=count)`: the first of the most frequent
        let mut surface = g.surfaces.first().map(|(s, _)| s.clone()).unwrap_or_default();
        let mut best = i64::MIN;
        for (s, n) in &g.surfaces {
            if *n > best {
                best = *n;
                surface.clone_from(s);
            }
        }
        if i64::try_from(g.docs.len()).unwrap_or(i64::MAX) < min_docs {
            continue;
        }
        if store.resolve_entity(&surface)?.is_some_and(|e| !e.is_empty()) {
            continue;
        }
        let mut known = false;
        for (s, _) in &g.surfaces {
            if store.resolve_entity(s)?.is_some_and(|e| !e.is_empty()) {
                known = true;
                break;
            }
        }
        if known {
            continue;
        }
        if !include_generic && is_generic(&surface) {
            continue;
        }
        let mut neigh: BTreeMap<&str, i64> = BTreeMap::new();
        for q in &g.quotes {
            let nq = format!(" {} ", normalize(q));
            for (eid, fs) in &forms {
                if fs.iter().any(|f| nq.contains(&format!(" {f} "))) && !fs.contains(key) {
                    *neigh.entry(eid).or_insert(0) += 1;
                }
            }
        }
        let nd = g.docs.len();
        let mut lines = vec![format!(
            "## {surface}  ({nd} doc{})",
            if nd == 1 { "" } else { "s" }
        )];
        if g.surfaces.len() > 1 {
            let mut ss: Vec<&(String, i64)> = g.surfaces.iter().collect();
            ss.sort_dyn();
            lines.push(format!(
                "- written as: {}",
                ss.iter()
                    .map(|(s, n)| format!("{} x{n}", py_repr(s)))
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
        }
        if !g.kinds.is_empty() {
            let mut ks: Vec<&(String, i64)> = g.kinds.iter().collect();
            ks.sort_by_key_dyn(|(_, n)| -n); // stable: ties keep the first-seen order
            lines.push(format!(
                "- kind guesses: {}",
                ks.iter()
                    .map(|(k, n)| format!("{k} x{n}"))
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
        }
        if !g.staged.is_empty() {
            let tg: BTreeSet<String> = g
                .staged
                .iter()
                .map(|(_, _, t)| {
                    t.clone()
                        .filter(|x| !x.is_empty())
                        .unwrap_or_else(|| "unknown".into())
                })
                .collect();
            let sd: BTreeSet<&String> = g.staged.iter().map(|(_, d, _)| d).collect();
            lines.push(format!(
                "- staged (unresolved) in {} doc(s); type guesses: {}",
                sd.len(),
                tg.into_iter().collect::<Vec<_>>().join(", ")
            ));
        }
        if g.defs.is_empty() {
            lines.push("- no definition collected".into());
        } else {
            lines.push("- definitions collected:".into());
            for r in g.defs.iter().take(6) {
                let form = txt(r, "definition_form")
                    .filter(|x| !x.is_empty())
                    .unwrap_or_else(|| "unspecified".into());
                let mut bits = vec![format!("[{form}]")];
                if let Some(x) = txt(r, "definition").filter(|x| !x.is_empty()) {
                    bits.push(x);
                }
                if let Some(x) = txt(r, "expansion").filter(|x| !x.is_empty()) {
                    bits.push(format!("(expansion: {x})"));
                }
                let q = txt(r, "quote")
                    .filter(|x| !x.is_empty())
                    .map(|x| format!(" -- \"{}\"", cut(&x, 140)))
                    .unwrap_or_default();
                lines.push(format!(
                    "  - {} -- {}/{}{q}",
                    bits.join(" "),
                    txt(r, "doc").unwrap_or_default(),
                    txt(r, "chunk").unwrap_or_default()
                ));
            }
        }
        if !neigh.is_empty() {
            let mut ns: Vec<(&str, i64)> = neigh.into_iter().collect();
            ns.sort_by_dyn(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(b.0)));
            lines.push(format!(
                "- neighbouring known entities: {}",
                ns.iter()
                    .take(8)
                    .map(|(e, n)| format!("{e} x{n}"))
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
        }
        let docs: Vec<&str> = g.docs.iter().take(8).map(String::as_str).collect();
        lines.push(format!(
            "- documents: {}{}",
            docs.join(", "),
            if nd > 8 { " ..." } else { "" }
        ));
        out.push(lines.join("\n"));
        if limit.is_some_and(|l| l > 0 && out.len() >= l) {
            break;
        }
    }
    let shown = out.len();
    let head = format!(
        "# Term definition evidence\n\n{shown} unresolved term(s) with evidence in >= {min_docs} document(s). Nothing here is applied automatically; resolve with `tks clarify ...`.\n"
    );
    let body = if out.is_empty() {
        "\n_Nothing to review._".to_string()
    } else {
        format!("\n\n{}", out.join("\n\n"))
    };
    Ok(format!("{head}{body}\n"))
}
