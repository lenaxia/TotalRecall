//! The project a commitment record is about, from where it stands in its document (port of `tks/record_project.py`, decision
//! XF-1). Rules, in order; the first level that names exactly ONE registered Project decides, a level naming two or more stops:
//! `subject`, `own`, `lead_in`, `section`, `document`, `body` (not in a meeting summary). The row keeps the project in
//! `commitments.project_entity_id` with the rule in `project_basis` (migration 6).

use std::collections::{BTreeMap, BTreeSet};
use tks_core::CollectBTree;

use serde_json::{Value, json};
use tks_core::Error;
use tks_dates::pyre::Regex;
use tks_store::{Row, Store, row_str};
use tks_textnorm::is_py_space;

type Result<T> = std::result::Result<T, Error>;

pub const BASES: [&str; 6] = ["subject", "own", "lead_in", "section", "document", "body"];
pub const PLAIN_HEADING_MAX_WORDS: usize = 8;
pub const PLAIN_HEADING_MAX_CHARS: usize = 70;
/// The level of a plain-text heading line.
pub const PLAIN_HEADING: usize = 9;
/// Document types that record a conversation (a plain-text heading is a topic, the body rule does not apply).
pub const CONVERSATION_TYPES: [&str; 1] = ["STT_SUMMARY"];

struct Pats {
    md_heading: Regex,
    bold_line: Regex,
    list_or_table: Regex,
    key_value: Regex,
    title_keys: Regex,
    acronym: Regex,
    word: Regex,
    insens_shape: Regex,
    letter: Regex,
}

fn pats() -> &'static Pats {
    static P: std::sync::OnceLock<Pats> = std::sync::OnceLock::new();
    P.get_or_init(|| {
        let c = |p: &str, i: bool| Regex::new_py(p, i).unwrap_or_else(|_| Regex::never());
        Pats {
            md_heading: c(r"^\s{0,3}(#{1,6})\s+(.+?)\s*#*\s*$", false),
            bold_line: c(r"^\s*(?:\*\*|__)(.+?)(?:\*\*|__)\s*:?\s*$", false),
            list_or_table: c("^\\s*(?:[-*\u{2022}+>|]|\\d{1,3}[.)]\\s|[A-Za-z][.)]\\s)", false),
            key_value: c(r"^\s*[A-Za-z][\w /-]{0,30}:\s+\S", false),
            title_keys: c(r"^\s*(?:subject|title)\s*:\s*(.+)$", true),
            acronym: c(r"^[A-Z][A-Z0-9&]{1,7}$", false),
            word: c(r"\w", false),
            insens_shape: c(r"[0-9]|[a-z][A-Z]|[-_@.]", false),
            letter: c(r"[A-Za-z]", false),
        }
    })
}

fn ch(s: &str) -> Vec<char> {
    s.chars().collect()
}

use tks_core::SortDyn;
use tks_textnorm::py_strip as strip;

/// `re.escape(f).replace(r"\ ", r"[\s-]+")` for one form.
fn form_rx(f: &str) -> String {
    let mut out = String::new();
    for c in f.chars() {
        if c == ' ' {
            out.push_str(r"[\s-]+");
            continue;
        }
        if "()[]{}?*+-|^$\\.&~#\t\n\r\u{b}\u{c}".contains(c) {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

fn alt(forms: &[String], icase: bool) -> Option<Regex> {
    if forms.is_empty() {
        return None;
    }
    let body: Vec<String> = forms.iter().map(|f| form_rx(f)).collect();
    Regex::new_py(&format!(r"(?<![\w-])(?:{})(?![\w-])", body.join("|")), icase).ok()
}

/// The registered names and aliases of the Project entities of a store, compiled for matching in text.
pub struct ProjectForms {
    pub ids: BTreeSet<String>,
    sens: BTreeMap<String, BTreeSet<String>>,
    insens: BTreeMap<String, BTreeSet<String>>,
    rx_s: Option<Regex>,
    rx_i: Option<Regex>,
}

impl std::fmt::Debug for ProjectForms {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ProjectForms")
            .field("ids", &self.ids)
            .finish_non_exhaustive()
    }
}

impl ProjectForms {
    /// `ProjectForms(store)`; `dictionary_word`: the alias guard's dictionary test (`guard._dictionary_word`).
    pub fn new(store: &dyn Store, dictionary_word: &dyn Fn(&str) -> bool) -> Result<Self> {
        let rows = store.query(
            "SELECT e.entity_id AS eid, e.name AS name, a.alias AS alias FROM entities e LEFT JOIN entity_aliases a \
             ON a.entity_id = e.entity_id WHERE e.type_id='Project' ORDER BY e.entity_id, a.alias",
            &[],
        )?;
        let p = pats();
        let mut ids = BTreeSet::new();
        let mut sens: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        let mut insens: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        for r in &rows {
            let eid = row_str(r, "eid").unwrap_or("").to_string();
            ids.insert(eid.clone());
            for f in [row_str(r, "eid"), row_str(r, "name"), row_str(r, "alias")] {
                let f = f.map(tks_chunker::norm_ws).unwrap_or_default();
                if f.chars().count() < 2 || p.word.search(&ch(&f)).is_none() {
                    continue;
                }
                let fc = ch(&f);
                if f.split(is_py_space).filter(|w| !w.is_empty()).count() >= 2
                    || p.insens_shape.search(&fc).is_some()
                {
                    insens
                        .entry(tks_textnorm::casefold(&f))
                        .or_default()
                        .insert(eid.clone());
                } else if p.acronym.match_start(&fc).is_some() || dictionary_word(&f) || f.chars().count() < 3
                {
                    sens.entry(f.clone()).or_default().insert(eid.clone());
                } else {
                    insens
                        .entry(tks_textnorm::casefold(&f))
                        .or_default()
                        .insert(eid.clone());
                }
            }
        }
        let order = |m: &BTreeMap<String, BTreeSet<String>>| {
            let mut v: Vec<String> = m.keys().cloned().collect();
            v.sort_by_dyn(|a, b| b.chars().count().cmp(&a.chars().count()).then_with(|| a.cmp(b)));
            v
        };
        let (rx_s, rx_i) = (alt(&order(&sens), false), alt(&order(&insens), true));
        Ok(Self {
            ids,
            sens,
            insens,
            rx_s,
            rx_i,
        })
    }

    /// The Project ids the text names.
    #[must_use]
    pub fn named(&self, text: Option<&str>) -> BTreeSet<String> {
        let mut out = BTreeSet::new();
        let Some(text) = text.filter(|t| !t.is_empty()) else {
            return out;
        };
        if self.rx_s.is_none() && self.rx_i.is_none() {
            return out;
        }
        let t = ch(text);
        let mut spans: Vec<(usize, usize)> = Vec::new();
        for (rx, table, fold) in [(&self.rx_i, &self.insens, true), (&self.rx_s, &self.sens, false)] {
            let Some(rx) = rx else { continue };
            for m in rx.find_all(&t) {
                if spans.iter().any(|(a, b)| *a < m.end() && m.start() < *b) {
                    continue;
                }
                spans.push((m.start(), m.end()));
                let s: String = t[m.start()..m.end()].iter().collect();
                let key = if fold { tks_textnorm::casefold(&s) } else { s };
                if let Some(ids) = table.get(&key) {
                    out.extend(ids.iter().cloned());
                }
            }
        }
        out
    }
}

/// The structure of one document text that the rules read: body start, title, headings, lines (code point offsets).
#[derive(Debug)]
pub struct DocContext {
    text: String,
    kind: Option<String>,
    body: usize,
    lines: Vec<(usize, String)>,
    title: Option<String>,
    headings: Vec<(usize, usize, String)>,
}

impl DocContext {
    #[must_use]
    pub fn new(text: &str, meta: &Value) -> Self {
        let kind = meta.get("type").and_then(Value::as_str).map(str::to_string);
        let me = meta
            .get("metadata_end")
            .filter(|v| v.is_u64())
            .and_then(Value::as_u64);
        let body = if text.is_empty() {
            0
        } else {
            tks_dates::leading_header_end(text, me)
        };
        let mut lines = Vec::new();
        let mut pos = 0usize;
        for ln in text.split('\n') {
            lines.push((pos, ln.to_string()));
            pos += ln.chars().count() + 1;
        }
        let mut ctx = Self {
            text: text.to_string(),
            kind,
            body,
            lines,
            title: None,
            headings: Vec::new(),
        };
        let p = pats();
        for (start, ln) in &ctx.lines {
            if *start >= ctx.body {
                break;
            }
            let c = ch(ln);
            if let Some(m) = p.title_keys.match_start(&c) {
                ctx.title = Some(strip(&m.text(&c, 1).unwrap_or_default()).to_string());
                break;
            }
        }
        for i in 0..ctx.lines.len() {
            if ctx.lines[i].0 < ctx.body {
                continue;
            }
            if let Some((lvl, txt)) = ctx.heading(i) {
                ctx.headings.push((i, lvl, txt));
            }
        }
        if ctx.title.is_none() {
            ctx.title = ctx.headings.first().map(|h| h.2.clone());
        }
        ctx
    }

    fn heading(&self, idx: usize) -> Option<(usize, String)> {
        let pt = pats();
        let ln = &self.lines[idx].1;
        let cs = ch(ln);
        if let Some(m) = pt.md_heading.match_start(&cs) {
            let lvl = m.span(1).map_or(0, |(a, b)| b - a);
            return Some((lvl, m.text(&cs, 2).unwrap_or_default()));
        }
        let bold = pt.bold_line.match_start(&cs);
        let s0 = bold
            .as_ref()
            .map_or_else(|| ln.clone(), |m| m.text(&cs, 1).unwrap_or_default());
        let s = strip(&s0).to_string();
        if s.is_empty()
            || s.chars().count() > PLAIN_HEADING_MAX_CHARS
            || s.split(is_py_space).filter(|w| !w.is_empty()).count() > PLAIN_HEADING_MAX_WORDS
        {
            return None;
        }
        let last = s.chars().last().unwrap_or(' ');
        if (".!?;:,".contains(last) && bold.is_none())
            || pt.list_or_table.match_start(&cs).is_some()
            || pt.key_value.match_start(&cs).is_some()
            || s.contains('|')
            || pt.letter.search(&ch(&s)).is_none()
        {
            return None;
        }
        let prev_blank =
            idx == 0 || strip(&self.lines[idx - 1].1).is_empty() || self.lines[idx - 1].0 < self.body;
        let nxt = self.lines.get(idx + 1).map_or("", |l| strip(&l.1));
        if !prev_blank || nxt.is_empty() {
            return None;
        }
        Some((PLAIN_HEADING, s))
    }

    fn line_of(&self, pos: usize) -> usize {
        let (mut lo, mut hi) = (0usize, self.lines.len().saturating_sub(1));
        while lo < hi {
            let mid = (lo + hi).div_ceil(2);
            if self.lines[mid].0 <= pos {
                lo = mid;
            } else {
                hi = mid - 1;
            }
        }
        lo
    }

    fn position(&self, quote: Option<&str>) -> Option<usize> {
        let q = quote.map(tks_chunker::norm_ws).unwrap_or_default();
        if q.is_empty() {
            return None;
        }
        let body = i64::try_from(self.body).unwrap_or(0);
        tks_chunker::locate(&self.text, &q, body)
            .or_else(|| tks_chunker::locate(&self.text, &q, 0))
            .map(|s| s.0)
    }

    /// The lead-in line of the list / table that line `li` stands in, or `None`.
    fn lead_in(&self, li: usize) -> Option<String> {
        let p = pats();
        let cur = &self.lines[li].1;
        let mut in_block = p.list_or_table.match_start(&ch(cur)).is_some();
        let heading_lines: BTreeSet<usize> = self.headings.iter().map(|h| h.0).collect();
        let mut j = li;
        while j > 0 {
            j -= 1;
            if self.lines[j].0 < self.body {
                break;
            }
            let ln = &self.lines[j].1;
            if heading_lines.contains(&j) {
                return None;
            }
            if strip(ln).is_empty() {
                if !in_block {
                    return None;
                }
                continue;
            }
            if p.list_or_table.match_start(&ch(ln)).is_some() {
                in_block = true;
                continue;
            }
            if !in_block {
                return None;
            }
            let s = strip(ln);
            if s.ends_with(':') || cur.trim_start_matches(is_py_space).starts_with('|') {
                return Some(s.to_string());
            }
            return None;
        }
        None
    }

    /// Heading texts that enclose line `li`, nearest first.
    fn sections(&self, li: usize) -> Vec<String> {
        let mut out = Vec::new();
        let mut level: Option<usize> = None;
        let topics = self
            .kind
            .as_deref()
            .is_some_and(|k| CONVERSATION_TYPES.contains(&k));
        for (hi, lvl, txt) in self.headings.iter().rev() {
            if *hi > li {
                continue;
            }
            if level.is_none_or(|l| *lvl < l) {
                level = Some(*lvl);
                if !(topics && *lvl == PLAIN_HEADING) {
                    out.push(txt.clone());
                }
                if *lvl <= 1 {
                    break;
                }
            }
        }
        out
    }
}

/// `project_of(forms, ctx, rec, subject_id)` -> `(project entity id, basis)`.
#[must_use]
pub fn project_of(
    forms: &ProjectForms,
    ctx: &DocContext,
    rec: &Row,
    subject_id: Option<&str>,
) -> (Option<String>, Option<&'static str>) {
    if let Some(s) = subject_id.filter(|s| forms.ids.contains(*s)) {
        return (Some(s.to_string()), Some("subject"));
    }
    let mut levels: Vec<(&'static str, BTreeSet<String>)> = Vec::new();
    let mut own = BTreeSet::new();
    for k in ["subject", "subject_surface", "text", "quote"] {
        own.extend(forms.named(row_str(rec, k)));
    }
    levels.push(("own", own));
    if let Some(pos) = ctx.position(row_str(rec, "quote")) {
        let li = ctx.line_of(pos);
        levels.push(("lead_in", forms.named(ctx.lead_in(li).as_deref())));
        for h in ctx.sections(li) {
            levels.push(("section", forms.named(Some(&h))));
        }
    }
    levels.push(("document", forms.named(ctx.title.as_deref())));
    for (basis, ids) in levels {
        if ids.len() == 1 {
            return (ids.into_iter().next(), Some(basis));
        }
        if ids.len() > 1 {
            return (None, None);
        }
    }
    if ctx
        .kind
        .as_deref()
        .is_some_and(|k| CONVERSATION_TYPES.contains(&k))
    {
        return (None, None);
    }
    let body: String = ctx.text.chars().skip(ctx.body).collect();
    let b = forms.named(Some(&body));
    if b.len() == 1 {
        return (b.into_iter().next(), Some("body"));
    }
    (None, None)
}

/// `assign(store, doc_id, text, meta, rec_ids, only_null)`: set `project_entity_id` / `project_basis` on the given rows of one
/// document text. -> rows changed.
pub fn assign(
    store: &dyn Store,
    forms: &ProjectForms,
    text: &str,
    meta: &Value,
    rec_ids: &[String],
    only_null: bool,
) -> Result<usize> {
    if rec_ids.is_empty() || !store.has_column("commitments", "project_entity_id")? || forms.ids.is_empty() {
        return Ok(0);
    }
    let ctx = DocContext::new(text, meta);
    let mut n = 0;
    for part in rec_ids.chunks(400) {
        let marks = vec!["?"; part.len()].join(",");
        let params: Vec<Value> = part.iter().map(|x| json!(x)).collect();
        let rows = store.query(
            &format!(
                "SELECT rec_id, text, quote, subject_surface, subject_entity_id, project_entity_id, project_basis FROM commitments \
                 WHERE rec_id IN ({marks}) ORDER BY rec_id"
            ),
            &params,
        )?;
        for r in rows {
            if only_null && row_str(&r, "project_entity_id").is_some_and(|x| !x.is_empty()) {
                continue;
            }
            let (pid, basis) = project_of(
                forms,
                &ctx,
                &r,
                row_str(&r, "subject_entity_id").filter(|x| !x.is_empty()),
            );
            let cur = (
                row_str(&r, "project_entity_id").map(str::to_string),
                row_str(&r, "project_basis"),
            );
            if (pid.clone(), basis) != (cur.0, cur.1) {
                store.execute(
                    "UPDATE commitments SET project_entity_id=?, project_basis=? WHERE rec_id=?",
                    &[json!(pid), json!(basis), json!(row_str(&r, "rec_id"))],
                )?;
                n += 1;
            }
        }
    }
    Ok(n)
}

/// `registry_signature(store)`: digest of every registered name and alias of every Project entity.
pub fn registry_signature(store: &dyn Store) -> Result<String> {
    use sha2::Digest as _;
    use std::fmt::Write as _;
    let rows = store.query(
        "SELECT e.entity_id AS eid, e.name AS name, a.alias AS alias FROM entities e LEFT JOIN entity_aliases a \
         ON a.entity_id = e.entity_id WHERE e.type_id='Project' ORDER BY e.entity_id, a.alias",
        &[],
    )?;
    // `json.dumps([[eid, name, alias], ...])`: `", "` separators, ASCII escapes
    let esc = |v: Option<&Value>| match v.and_then(Value::as_str) {
        None => "null".to_string(),
        Some(s) => {
            let mut o = String::from("\"");
            for c in s.chars() {
                match c {
                    '"' => o.push_str("\\\""),
                    '\\' => o.push_str("\\\\"),
                    '\n' => o.push_str("\\n"),
                    '\r' => o.push_str("\\r"),
                    '\t' => o.push_str("\\t"),
                    '\u{8}' => o.push_str("\\b"),
                    '\u{c}' => o.push_str("\\f"),
                    c if (c as u32) < 0x20 || (c as u32) > 0x7e => {
                        let mut buf = [0u16; 2];
                        for u in c.encode_utf16(&mut buf) {
                            let _ = write!(o, "\\u{u:04x}");
                        }
                    }
                    c => o.push(c),
                }
            }
            o.push('"');
            o
        }
    };
    let items: Vec<String> = rows
        .iter()
        .map(|r| {
            format!(
                "[{}, {}, {}]",
                esc(r.get("eid")),
                esc(r.get("name")),
                esc(r.get("alias"))
            )
        })
        .collect();
    let text = format!("[{}]", items.join(", "));
    let h = sha2::Sha256::digest(text.as_bytes());
    let hex = h.iter().fold(String::new(), |mut s, b| {
        let _ = write!(s, "{b:02x}");
        s
    });
    Ok(hex[..24].to_string())
}

/// The alias guard's dictionary test of a workspace (`guard_for(store)._dictionary_word`).
pub fn dictionary_word_of(ws: &tks_workspace::Workspace) -> impl Fn(&str) -> bool + use<> {
    let guard = tks_registry::alias_guard::guard_for(ws.root.as_deref(), Some(&ws.corpus_dir));
    move |w: &str| guard.dictionary_word(w)
}

/// `forms_for(store)`: the Project forms of a workspace's store.
pub fn forms_for(store: &dyn Store, ws: &tks_workspace::Workspace) -> Result<ProjectForms> {
    let dict = dictionary_word_of(ws);
    ProjectForms::new(store, &dict)
}

/// `refresh(store, ws, doc_ids, only_null)`: recompute the project of stored rows (all rows of the given documents, else every
/// document) from the newest revision text that holds each row's quote. A whole-store refresh is skipped while the Project names
/// and aliases are those of its last run (`<corpus_out>/cache/record_project.json`). -> `{documents, changed}` (+ `skipped`).
#[allow(clippy::too_many_lines)] // `refresh` of the reference, statement for statement
pub fn refresh(
    store: &dyn Store,
    ws: &tks_workspace::Workspace,
    doc_ids: Option<&[String]>,
    only_null: bool,
) -> Result<Value> {
    if !store.has_column("commitments", "project_entity_id")? {
        return Ok(json!({"documents": 0, "changed": 0}));
    }
    let sig = registry_signature(store)?;
    let sig_path = ws.corpus_out().join("cache").join("record_project.json");
    if doc_ids.is_none()
        && std::fs::read_to_string(&sig_path)
            .ok()
            .and_then(|t| tks_core::json::parse_str(&t).ok())
            .is_some_and(|v| v.get("sig").and_then(Value::as_str) == Some(sig.as_str()))
    {
        return Ok(json!({"documents": 0, "changed": 0, "skipped": true}));
    }
    let man = crate::extract::load_manifest(ws).unwrap_or_default();
    let mut by_doc: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for r in store.query("SELECT rec_id, source_doc FROM commitments ORDER BY rec_id", &[])? {
        by_doc
            .entry(row_str(&r, "source_doc").unwrap_or("").to_string())
            .or_default()
            .push(row_str(&r, "rec_id").unwrap_or("").to_string());
    }
    let forms = forms_for(store, ws)?;
    let has_rev = store.has_table("document_revisions")?;
    let (mut changed, mut docs) = (0usize, 0usize);
    for (sd, ids) in &by_doc {
        let key = sd.strip_suffix(".md").unwrap_or(sd).to_string();
        if let Some(only) = doc_ids
            && !only.iter().any(|d| *d == key || d == sd)
        {
            continue;
        }
        let meta = man.get(&key).or_else(|| man.get(sd)).cloned();
        let mut texts: Vec<(String, Value)> = Vec::new();
        if has_rev {
            for r in store.query(
                "SELECT text, anchor_date FROM document_revisions WHERE doc_id=? ORDER BY revision DESC",
                &[json!(key)],
            )? {
                texts.push((
                    row_str(&r, "text").unwrap_or("").to_string(),
                    r.get("anchor_date").cloned().unwrap_or(Value::Null),
                ));
            }
        }
        if texts.is_empty()
            && let Some(m) = &meta
            && let Ok(t) = crate::extract::doc_text(ws, m)
        {
            texts.push((t, m.get("date").cloned().unwrap_or(Value::Null)));
        }
        if texts.is_empty() {
            continue;
        }
        docs += 1;
        let meta_with = |d: &Value| -> Value {
            let mut m = meta
                .clone()
                .and_then(|m| m.as_object().cloned())
                .unwrap_or_default();
            let date = if tks_core::pyval::truthy(d) {
                d.clone()
            } else {
                m.get("date").cloned().unwrap_or(Value::Null)
            };
            m.insert("date".into(), date);
            Value::Object(m)
        };
        if texts.len() == 1 {
            changed += tks_store::in_transaction(store, || {
                assign(
                    store,
                    &forms,
                    &texts[0].0,
                    &meta_with(&texts[0].1),
                    ids,
                    only_null,
                )
            })?;
            continue;
        }
        let quotes: BTreeMap<String, String> = store
            .query(
                "SELECT rec_id, quote FROM commitments WHERE source_doc=? ORDER BY rec_id",
                &[json!(sd)],
            )?
            .into_iter()
            .map(|r| {
                (
                    row_str(&r, "rec_id").unwrap_or("").to_string(),
                    row_str(&r, "quote").unwrap_or("").to_string(),
                )
            })
            .collect_btree();
        let mut groups: BTreeMap<usize, Vec<String>> = BTreeMap::new();
        for rid in ids {
            let q = tks_chunker::norm_ws(quotes.get(rid).map_or("", String::as_str));
            let k = texts
                .iter()
                .position(|(t, _)| !q.is_empty() && tks_chunker::locate(t, &q, 0).is_some())
                .unwrap_or(0);
            groups.entry(k).or_default().push(rid.clone());
        }
        for (k, gids) in &groups {
            let (t, d) = &texts[*k];
            changed += tks_store::in_transaction(store, || {
                assign(store, &forms, t, &meta_with(d), gids, only_null)
            })?;
        }
    }
    if doc_ids.is_none() && !store.is_read_only() {
        if let Some(p) = sig_path.parent() {
            let _ = std::fs::create_dir_all(p);
        }
        let _ = std::fs::write(&sig_path, format!("{{\"sig\": \"{sig}\"}}"));
    }
    Ok(json!({"documents": docs, "changed": changed}))
}
