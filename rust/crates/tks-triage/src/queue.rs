//! The queue as text: `format_group`, `queue_report`, stats and payoff.

use crate::error::Result;
use crate::evidence::{evidence_label, pick_evidence, suggest};
use crate::state::{AnalyzeOpts, Group, KINDS, State, analyze, filter_groups, kind_of};
use crate::text::title_of;
use std::io::Write;
use tks_core::SortDyn;
use tks_store::Store;

/// Write failure of an output stream as a store-level error.
pub(crate) fn io(e: &std::io::Error) -> tks_core::Error {
    tks_core::Error::new(tks_core::ErrorCode::Internal, format!("output: {}", e.kind()))
}

pub(crate) fn fmt2(x: f64) -> String {
    tks_core::numeric::fmt(x, 2).unwrap_or_else(|_| format!("{x:.2}"))
}

/// `unblocks_text(g)`.
#[must_use]
pub fn unblocks_text(g: &Group) -> String {
    format!(
        "{} fact(s){}, {} owner(s), {} subject(s), {} doc(s)",
        g.facts.len(),
        if g.facts.is_empty() {
            String::new()
        } else {
            format!(" ({} promote on this answer alone)", g.facts_alone)
        },
        g.owners.len(),
        g.subjects.len(),
        g.docs.len()
    )
}

/// First `n` characters.
pub(crate) fn head_chars(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

#[allow(clippy::too_many_lines)]
/// One group as the review shows it (`number` defaults to the group's rank).
pub fn format_group(
    store: &dyn Store,
    st: &State,
    g: &Group,
    ev_n: usize,
    number: Option<usize>,
) -> Result<String> {
    let n = number.unwrap_or(g.rank);
    let mut tg = if g.type_guess == "unknown" {
        "?".to_string()
    } else {
        g.type_guess.clone()
    };
    if g.person.like {
        tg = if g.type_guess.to_lowercase() == "person" {
            "person".into()
        } else {
            "person?".into()
        };
    }
    let mut lines = vec![
        format!(
            "{n:>3}. {}   [{tg}]   impact {}   {} doc(s)",
            title_of(&g.members),
            g.impact,
            g.docs.len()
        ),
        format!("       answering unblocks: {}", unblocks_text(g)),
    ];
    if g.person.like {
        lines.push(format!("       person-like: {}", g.person.reasons.join("; ")));
    }
    let sg = suggest(store, st, g, 3)?;
    for (i, s) in sg.iter().enumerate() {
        let i = i + 1;
        let d = s
            .definition
            .as_deref()
            .filter(|d| !d.is_empty())
            .map_or_else(String::new, |d| format!(" - {d}"));
        if s.kind.as_deref() == Some("new_from_source") {
            lines.push(format!(
                "       new entity from source {i}: {} ({}, {}) {} {} because {}",
                s.ext_id.clone().unwrap_or_default(),
                s.ty.clone().unwrap_or_default(),
                s.name.clone().unwrap_or_default(),
                fmt2(s.score),
                s.band,
                s.reasons.iter().take(2).cloned().collect::<Vec<_>>().join("; ")
            ));
            continue;
        }
        lines.push(format!(
            "       {} {i}: {} ({}) {} {} because {}{d}",
            if s.source.as_deref() == Some("glossary person") {
                "candidate"
            } else {
                "suggest"
            },
            s.entity_id.clone().unwrap_or_default(),
            s.ty.clone().unwrap_or_default(),
            fmt2(s.score),
            s.band,
            s.reasons.iter().take(2).cloned().collect::<Vec<_>>().join("; ")
        ));
    }
    if sg.is_empty() {
        lines.push("       suggest: none (new concept?)".into());
    }
    for k in &g.keys {
        for f in st.flags.get(k).into_iter().flatten() {
            let state = tks_store::row_str(f, "state").unwrap_or_default();
            let detail = f
                .get("detail")
                .map_or_else(|| "None".to_string(), tks_core::pyval::py_str);
            if state == "held" {
                let ev: serde_json::Value = tks_store::row_str(f, "evidence_json")
                    .filter(|t| !t.is_empty())
                    .and_then(|t| tks_core::json::parse_str(t).ok())
                    .unwrap_or_else(|| serde_json::json!([]));
                let src_ev: Vec<&serde_json::Value> = ev
                    .as_array()
                    .map(|a| {
                        a.iter()
                            .filter(|e| e.get("origin").and_then(serde_json::Value::as_str) == Some("source"))
                            .collect()
                    })
                    .unwrap_or_default();
                let srcs: std::collections::BTreeSet<String> = src_ev
                    .iter()
                    .map(|e| {
                        e.get("source")
                            .map_or_else(|| "None".to_string(), tks_core::pyval::py_str)
                    })
                    .collect();
                let trusts: std::collections::BTreeSet<String> = src_ev
                    .iter()
                    .map(|e| {
                        e.get("trust")
                            .filter(|t| tks_core::pyval::truthy(t))
                            .map_or_else(|| "advisory".to_string(), tks_core::pyval::py_str)
                    })
                    .collect();
                let src = if srcs.is_empty() {
                    "a source".to_string()
                } else {
                    srcs.into_iter().collect::<Vec<_>>().join(", ")
                };
                let trust = if trusts.is_empty() {
                    "advisory".to_string()
                } else {
                    trusts.into_iter().collect::<Vec<_>>().join("/")
                };
                lines.push(format!(
                    "       suggested creation from {src} ({trust}) - held, not created automatically ({detail})"
                ));
            } else {
                lines.push(format!("       FLAG {state}: {detail}"));
            }
        }
    }
    for q in pick_evidence(g, ev_n) {
        lines.push(format!(
            "       \"{}\"{}",
            head_chars(&q.quote, 200),
            evidence_label(&q)
        ));
    }
    Ok(lines.join("\n"))
}

/// Print the ranked queue page; returns the number of groups listed.
#[allow(clippy::too_many_arguments)]
pub fn queue_report(
    store: &dyn Store,
    st: Option<&State>,
    n: usize,
    offset: usize,
    min_docs: usize,
    kind: &str,
    show_all: bool,
    include_mentions: bool,
    out: &mut dyn Write,
) -> Result<usize> {
    let owned;
    let st = if let Some(s) = st {
        s
    } else {
        owned = analyze(
            store,
            &AnalyzeOpts {
                include_generic: show_all,
                include_mentions,
                ..AnalyzeOpts::default()
            },
        )?;
        &owned
    };
    let groups = filter_groups(st, min_docs, kind);
    let page: Vec<&Group> = groups.iter().skip(offset).take(n).copied().collect();
    let hid = if st.hidden_generic > 0 {
        format!(
            "; {} generic surface(s) hidden (--all shows them)",
            st.hidden_generic
        )
    } else {
        String::new()
    };
    let surfaces: usize = groups.iter().map(|g| g.members.len()).sum();
    let dorm = groups.iter().filter(|g| g.dormant).count();
    let dtxt = if dorm > 0 {
        format!(" ({dorm} dormant: they block no record, listed last)")
    } else {
        String::new()
    };
    writeln!(
        out,
        "{} group(s) of {surfaces} surface(s) open{dtxt}{hid}; showing {}-{}, highest payoff first",
        groups.len(),
        if page.is_empty() { 0 } else { offset + 1 },
        offset + page.len()
    )
    .map_err(|e| io(&e))?;
    for (i, g) in page.iter().enumerate() {
        writeln!(out, "{}", format_group(store, st, g, 2, Some(offset + i + 1))?).map_err(|e| io(&e))?;
    }
    if !page.is_empty() {
        writeln!(
            out,
            "\nrespond: tks clarify review | export > review.md | pack > pack.json"
        )
        .map_err(|e| io(&e))?;
    }
    Ok(page.len())
}

/// One decile row of the impact distribution.
#[derive(Debug, Clone, PartialEq)]
pub struct DecileRow {
    pub decile: usize,
    pub groups: usize,
    pub impact: usize,
    pub share: f64,
}

#[must_use]
pub fn decile_rows(groups: &[Group]) -> Vec<DecileRow> {
    let tot = groups.iter().map(|g| g.impact).sum::<usize>().max(1);
    let n = groups.len();
    (0..10)
        .map(|d| {
            let seg = &groups[d * n / 10..(d + 1) * n / 10];
            let impact: usize = seg.iter().map(|g| g.impact).sum();
            #[allow(clippy::cast_precision_loss)]
            DecileRow {
                decile: d + 1,
                groups: seg.len(),
                impact,
                share: impact as f64 / tot as f64,
            }
        })
        .collect()
}

/// What answering the first groups would unblock.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Payoff {
    pub top: usize,
    pub facts: usize,
    pub facts_total: usize,
    pub commitments: usize,
    pub commitments_total: usize,
    pub slots: usize,
    pub slots_total: usize,
}

/// Staged facts / commitments that answering the top `top` groups would unblock (exact).
#[must_use]
pub fn payoff(st: &State, top: usize) -> Payoff {
    let keys: std::collections::BTreeSet<&str> = st
        .groups
        .iter()
        .take(top)
        .flat_map(|g| g.keys.iter().map(String::as_str))
        .collect();
    Payoff {
        top,
        facts: st
            .fact_u
            .values()
            .filter(|u| u.iter().all(|k| keys.contains(k.as_str())))
            .count(),
        facts_total: st.fact_u.len(),
        commitments: st
            .commit_u
            .values()
            .filter(|s| s.values().all(|k| keys.contains(k.as_str())))
            .count(),
        commitments_total: st.commit_u.len(),
        slots: st
            .commit_u
            .values()
            .flat_map(BTreeMap::values)
            .filter(|k| keys.contains(k.as_str()))
            .count(),
        slots_total: st.commit_u.values().map(BTreeMap::len).sum(),
    }
}

use std::collections::BTreeMap;

/// What answering every surface in `keys` unblocks (exact), plus how many facts/commitments they touch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PayoffKeys {
    pub facts: usize,
    pub facts_touched: usize,
    pub commitments: usize,
    pub slots: usize,
}

#[must_use]
pub fn payoff_keys(st: &State, keys: &std::collections::BTreeSet<&str>) -> PayoffKeys {
    PayoffKeys {
        facts: st
            .fact_u
            .values()
            .filter(|u| u.iter().all(|k| keys.contains(k.as_str())))
            .count(),
        facts_touched: st
            .fact_u
            .values()
            .filter(|u| u.iter().any(|k| keys.contains(k.as_str())))
            .count(),
        commitments: st
            .commit_u
            .values()
            .filter(|s| s.values().all(|k| keys.contains(k.as_str())))
            .count(),
        slots: st
            .commit_u
            .values()
            .flat_map(BTreeMap::values)
            .filter(|k| keys.contains(k.as_str()))
            .count(),
    }
}

/// `{kind: {groups, all, top20}}` of [`stats_by_kind`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KindStats {
    pub kind: &'static str,
    pub groups: usize,
    pub all: PayoffKeys,
    pub top20: PayoffKeys,
}

fn pct(x: f64, places: usize) -> String {
    format!("{:.places$}%", x * 100.0)
}

/// Unblock payoff split by kind (person / service / project / team / concept / unknown).
pub fn stats_by_kind(st: &State, out: &mut dyn Write) -> Result<Vec<KindStats>> {
    let (tot_f, tot_c) = (st.fact_u.len(), st.commit_u.len());
    let tot_i = st.groups.iter().map(|g| g.impact).sum::<usize>().max(1);
    writeln!(
        out,
        "payoff by kind (a fact needs ALL its unresolved endpoints answered, so per-kind numbers are what that kind alone unblocks):"
    )
    .map_err(|e| io(&e))?;
    writeln!(
        out,
        "  {:<8} {:>6} {:>7}  answer ALL of the kind                              answer its top 20",
        "kind", "groups", "impact"
    )
    .map_err(|e| io(&e))?;
    let mut res = Vec::new();
    for kind in KINDS {
        let gs: Vec<&Group> = st.groups.iter().filter(|g| kind_of(g) == kind).collect();
        if gs.is_empty() {
            continue;
        }
        let all_keys: std::collections::BTreeSet<&str> = gs
            .iter()
            .flat_map(|g| g.keys.iter().map(String::as_str))
            .collect();
        let t20_keys: std::collections::BTreeSet<&str> = gs
            .iter()
            .take(20)
            .flat_map(|g| g.keys.iter().map(String::as_str))
            .collect();
        let al = payoff_keys(st, &all_keys);
        let t20 = payoff_keys(st, &t20_keys);
        #[allow(clippy::cast_precision_loss)]
        let share = gs.iter().map(|g| g.impact).sum::<usize>() as f64 / tot_i as f64;
        writeln!(
            out,
            "  {kind:<8} {:>6} {:>6}  facts {}/{tot_f} (touches {}), commitments {}/{tot_c}, slots {}   |  facts {}, commitments {}, slots {}",
            gs.len(),
            pct(share, 0),
            al.facts,
            al.facts_touched,
            al.commitments,
            al.slots,
            t20.facts,
            t20.commitments,
            t20.slots
        )
        .map_err(|e| io(&e))?;
        res.push(KindStats {
            kind,
            groups: gs.len(),
            all: al,
            top20: t20,
        });
    }
    Ok(res)
}

/// The numbers of [`stats_report`].
#[derive(Debug, Clone)]
pub struct StatsReport {
    pub groups: usize,
    pub deciles: Vec<DecileRow>,
    pub payoff: Vec<Payoff>,
    pub by_kind: Option<Vec<KindStats>>,
}

fn ratio(a: usize, b: usize) -> f64 {
    #[allow(clippy::cast_precision_loss)]
    if b == 0 { 0.0 } else { a as f64 / b as f64 }
}

/// `backlog.top_report(st, n, out)`: the first `n` live groups by payoff with what answering each unblocks.
pub fn top_report(st: &State, n: usize, out: &mut dyn Write) -> Result<()> {
    let live: Vec<&Group> = st.groups.iter().filter(|g| !g.dormant).collect();
    writeln!(
        out,
        "top {} by payoff (what answering it unblocks; weights in policies.poc.backlog.weights):",
        n.min(live.len())
    )
    .map_err(|e| io(&e))?;
    writeln!(
        out,
        "  {:>3} {:>7}  {:<8} {:>4} {:>5} {:>5} {:>6} {:>4} {:>5}  head",
        "#", "payoff", "kind", "docs", "facts", "alone", "owners", "subj", "query"
    )
    .map_err(|e| io(&e))?;
    for g in live.iter().take(n) {
        writeln!(
            out,
            "  {:>3} {:>7.1}  {:<8} {:>4} {:>5} {:>5} {:>6} {:>4} {:>5}  {}",
            g.rank,
            g.payoff,
            kind_of(g),
            g.docs.len(),
            g.facts.len(),
            g.facts_alone,
            g.owners.len(),
            g.subjects.len(),
            g.payoff_parts.query,
            g.head.chars().take(60).collect::<String>()
        )
        .map_err(|e| io(&e))?;
    }
    Ok(())
}

#[allow(clippy::too_many_lines)]
/// Print the queue statistics (and return them).
pub fn stats_report(
    store: &dyn Store,
    st: Option<&State>,
    show_all: bool,
    by_kind: bool,
    out: &mut dyn Write,
) -> Result<StatsReport> {
    let owned;
    let st = if let Some(s) = st {
        s
    } else {
        owned = analyze(
            store,
            &AnalyzeOpts {
                include_generic: show_all,
                ..AnalyzeOpts::default()
            },
        )?;
        &owned
    };
    let groups = &st.groups;
    let dorm = groups.iter().filter(|g| g.dormant).count();
    writeln!(
        out,
        "open groups: {} ({} surfaces, {} generic hidden; {} block a record, {dorm} dormant)",
        groups.len(),
        groups.iter().map(|g| g.members.len()).sum::<usize>(),
        st.hidden_generic,
        groups.len() - dorm
    )
    .map_err(|e| io(&e))?;
    writeln!(
        out,
        "blocked staged facts: {}   commitments with an unresolved owner/subject: {}",
        st.fact_u.len(),
        st.commit_u.len()
    )
    .map_err(|e| io(&e))?;
    writeln!(out, "groups by impact decile (1 = highest impact):").map_err(|e| io(&e))?;
    let rows = decile_rows(groups);
    for r in &rows {
        writeln!(
            out,
            "  decile {:>2}: {:>4} groups  impact {:>5}  {:>6} of total",
            r.decile,
            r.groups,
            r.impact,
            pct(r.share, 1)
        )
        .map_err(|e| io(&e))?;
    }
    let mut pay = Vec::new();
    writeln!(
        out,
        "payoff of answering the first N groups (exact: a fact needs ALL its unresolved endpoints answered):"
    )
    .map_err(|e| io(&e))?;
    for top in [20, 50, 100] {
        let p = payoff(st, top);
        writeln!(
            out,
            "  top {top:>3}: {}/{} staged facts ({}), {}/{} commitments fully resolved ({}), {}/{} owner/subject slots ({})",
            p.facts,
            p.facts_total,
            pct(ratio(p.facts, p.facts_total), 0),
            p.commitments,
            p.commitments_total,
            pct(ratio(p.commitments, p.commitments_total), 0),
            p.slots,
            p.slots_total,
            pct(ratio(p.slots, p.slots_total), 0)
        )
        .map_err(|e| io(&e))?;
        pay.push(p);
    }
    if store.has_table("auto_decisions")? {
        let cnt = store.query("SELECT state, COUNT(*) n FROM auto_decisions GROUP BY state", &[])?;
        let mut kv: Vec<(String, i64)> = cnt
            .iter()
            .map(|r| {
                (
                    tks_store::row_str(r, "state").unwrap_or_default().to_string(),
                    r.get("n").and_then(serde_json::Value::as_i64).unwrap_or(0),
                )
            })
            .collect();
        kv.sort_dyn();
        if !kv.is_empty() {
            let body = kv
                .iter()
                .map(|(k, v)| format!("{k}={v}"))
                .collect::<Vec<_>>()
                .join(", ");
            writeln!(
                out,
                "auto decisions: {body}  (provenance: auto; see `clarify auto-log`)"
            )
            .map_err(|e| io(&e))?;
        }
    }
    let kinds = if by_kind {
        Some(stats_by_kind(st, out)?)
    } else {
        None
    };
    top_report(st, 20, out)?;
    Ok(StatsReport {
        groups: groups.len(),
        deciles: rows,
        payoff: pay,
        by_kind: kinds,
    })
}
