//! `tks-site`: the site profile, the one place where a deployment names what is particular to its organisation.
//!
//! The generic rules of TKS read documents of any organisation. Some readings need words only one organisation uses: the mail
//! domain its logins live under, the names of its document tools, the word its people write before a ticket number, the shapes of
//! its infrastructure identifiers. Those come from a site profile, a JSON file named by the environment variable `TKS_SITE`
//! (schema: `spec/schemas/config/site.schema.json`, every key: `spec/site-profile.md`). Without `TKS_SITE` the profile is empty and
//! only the generic rules apply.
//!
//! ```json
//! {"version": 1,
//!  "org_mail_domains": ["corp.example.com"],
//!  "doc_tool_sources": ["wikiplus"],
//!  "ticket_sources": ["tracker"],
//!  "ticket_id_words": ["tkt"],
//!  "record_words": ["postmortem"],
//!  "away_words": ["ooo"],
//!  "object_shapes": [{"slot": "zone", "pattern": "\\bzone-[a-z]{2}[0-9]\\b"}]}
//! ```
//!
//! Without `TKS_SITE` a command that names a workspace reads `<workspace>/config/site.json` when it exists. The file is read once
//! per process ([`load`]). A file that cannot be read or does not match the schema stops the command (exit 2): it is never replaced
//! by the empty profile, so a broken profile cannot silently turn an organisation's readings into the generic ones.

use regex::Regex;
use serde_json::Value;
use std::path::Path;
use std::sync::OnceLock;

/// The environment variable naming the site profile file.
pub const ENV: &str = "TKS_SITE";
/// The example profile's text.
pub const EXAMPLE_JSON: &str = include_str!("../example-site.json");
/// The profile format this build reads.
pub const VERSION: i64 = 1;

/// One identifier shape of the site: values matching `pattern` fill the object slot `slot` (two rows naming different values of a
/// slot concern different objects).
#[derive(Debug, Clone)]
pub struct Shape {
    pub slot: String,
    pub pattern: Regex,
    /// `all` (default): a row's object slots and the sibling test; `siblings`: the sibling test of the recall's `later` join only
    pub siblings_only: bool,
}

/// One identity-anchor pattern of the site: the first capture group of `pattern` names an entity of `entity_type`, anchored under
/// `kind`. `name` filters the capture: `camel` keeps a name of 3+ characters with a capital (trailing `.`, `-`, `_` cut), `slug`
/// keeps it as written (trailing `-` cut).
#[derive(Debug, Clone)]
pub struct AnchorPattern {
    pub kind: String,
    pub entity_type: String,
    pub pattern: Regex,
    pub camel: bool,
}

/// The site profile. Every list is lower case.
#[derive(Debug, Clone, Default)]
pub struct Site {
    /// mail domains whose local part is a person's login (`login@domain`)
    pub org_mail_domains: Vec<String>,
    /// `Source:` names of document tools whose `Date:` is the page's last modification
    pub doc_tool_sources: Vec<String>,
    /// `Source:` names that are ticket systems
    pub ticket_sources: Vec<String>,
    /// words written before a ticket id (`<word> A123456789`)
    pub ticket_id_words: Vec<String>,
    /// words naming a tracked record written with its number (`<word> 414514`)
    pub record_words: Vec<String>,
    /// extra words that say a person is away
    pub away_words: Vec<String>,
    /// extra words naming a kind of tracked item (`change`, `postmortem`, ...), singular
    pub artifact_words: Vec<String>,
    /// extra ticket field names a field-change notice names (`assignment team`, ...)
    pub ticket_field_words: Vec<String>,
    /// extra single words naming a part of a service (an infrastructure unit: `nodepool`, `podgroup`), as written
    pub infra_words: Vec<String>,
    /// conferencing hosts whose URLs carry meeting passcodes (redacted before a document is stored)
    pub meeting_bridge_domains: Vec<String>,
    /// identifier shapes beyond the generic ones
    pub object_shapes: Vec<Shape>,
    /// identity-anchor patterns beyond the generic ones, in priority order (after `ticket`)
    pub anchor_patterns: Vec<AnchorPattern>,
    /// the anchor kind of a ticket's `Assignee:` queue (default `queue`)
    pub queue_kind: Option<String>,
    /// a machine author's label: the first capture group of this pattern when it matches the author (a role inside an identity)
    pub author_label_pattern: Option<Regex>,
}

/// Why a profile was refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SiteError(pub String);

impl std::fmt::Display for SiteError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for SiteError {}

/// The entity types an anchor pattern may give.
pub const ENTITY_TYPES: [&str; 5] = ["Person", "Service", "Team", "Project", "Concept"];

const LISTS: [&str; 10] = [
    "infra_words",
    "meeting_bridge_domains",
    "artifact_words",
    "ticket_field_words",
    "org_mail_domains",
    "doc_tool_sources",
    "ticket_sources",
    "ticket_id_words",
    "record_words",
    "away_words",
];

impl Site {
    /// A profile from its JSON value. Unknown keys, a wrong version, a non-string list entry and a pattern that does not compile
    /// are refused.
    #[allow(clippy::too_many_lines)] // one validation pass per key, in key order
    pub fn from_value(v: &Value) -> Result<Self, SiteError> {
        let m = v
            .as_object()
            .ok_or_else(|| SiteError("the site profile must be a JSON object".into()))?;
        for k in m.keys() {
            if !matches!(
                k.as_str(),
                "version" | "object_shapes" | "anchor_patterns" | "queue_kind" | "author_label_pattern"
            ) && !LISTS.contains(&k.as_str())
            {
                return Err(SiteError(format!("unknown key {k:?}")));
            }
        }
        if m.get("version").and_then(Value::as_i64) != Some(VERSION) {
            return Err(SiteError(format!("version must be {VERSION}")));
        }
        let list = |k: &str| -> Result<Vec<String>, SiteError> {
            match m.get(k) {
                None => Ok(Vec::new()),
                Some(Value::Array(a)) => a
                    .iter()
                    .map(|x| {
                        x.as_str()
                            .filter(|s| !s.trim().is_empty())
                            .map(|s| s.trim().to_lowercase())
                            .ok_or_else(|| SiteError(format!("{k}: every entry must be a non-empty string")))
                    })
                    .collect(),
                Some(_) => Err(SiteError(format!("{k} must be a list of strings"))),
            }
        };
        let mut shapes = Vec::new();
        match m.get("object_shapes") {
            None => {}
            Some(Value::Array(a)) => {
                for s in a {
                    let slot = s.get("slot").and_then(Value::as_str).unwrap_or("");
                    let pat = s.get("pattern").and_then(Value::as_str).unwrap_or("");
                    // D19: a `scope` that is not text is refused, not read as `all`
                    let scope = match s.get("scope") {
                        None => "all",
                        Some(Value::String(sc)) => sc.as_str(),
                        Some(_) => {
                            return Err(SiteError("object_shapes: scope must be all or siblings".into()));
                        }
                    };
                    let ok_keys = s.as_object().is_some_and(|o| {
                        o.keys()
                            .all(|k| matches!(k.as_str(), "slot" | "pattern" | "scope"))
                    });
                    if slot.is_empty() || pat.is_empty() || !ok_keys || !matches!(scope, "all" | "siblings") {
                        return Err(SiteError(
                            "object_shapes: every entry is {slot, pattern, scope?: all|siblings}, slot and pattern non-empty".into(),
                        ));
                    }
                    let pattern =
                        Regex::new(pat).map_err(|e| SiteError(format!("object_shapes {slot}: {e}")))?;
                    shapes.push(Shape {
                        slot: slot.to_string(),
                        pattern,
                        siblings_only: scope == "siblings",
                    });
                }
            }
            Some(_) => return Err(SiteError("object_shapes must be a list".into())),
        }
        let mut anchors = Vec::new();
        match m.get("anchor_patterns") {
            None => {}
            Some(Value::Array(a)) => {
                for s in a {
                    let get = |k: &str| s.get(k).and_then(Value::as_str).unwrap_or("");
                    let ok_keys = s.as_object().is_some_and(|o| {
                        o.keys()
                            .all(|k| matches!(k.as_str(), "kind" | "entity_type" | "pattern" | "name"))
                    });
                    // D19: every value is text (a `name` of another type is refused, not read as none)
                    if let Some(k) = ["kind", "entity_type", "pattern", "name"]
                        .into_iter()
                        .find(|k| s.get(*k).is_some_and(|v| !v.is_string()))
                    {
                        return Err(SiteError(format!("anchor_patterns: {k} must be a string")));
                    }
                    let (kind, ty, pat, name) =
                        (get("kind"), get("entity_type"), get("pattern"), get("name"));
                    if !ok_keys
                        || !kind.chars().all(|c| c.is_ascii_lowercase() || c == '_')
                        || kind.is_empty()
                        || !ENTITY_TYPES.contains(&ty)
                        || !matches!(name, "" | "camel" | "slug")
                    {
                        return Err(SiteError(format!(
                            "anchor_patterns: every entry is {{kind (a-z, _), entity_type (one of {}), pattern, name?: camel|slug}}",
                            ENTITY_TYPES.join(", ")
                        )));
                    }
                    let pattern =
                        Regex::new(pat).map_err(|e| SiteError(format!("anchor_patterns {kind}: {e}")))?;
                    if pattern.captures_len() < 2 {
                        return Err(SiteError(format!(
                            "anchor_patterns {kind}: the pattern needs a capture group"
                        )));
                    }
                    anchors.push(AnchorPattern {
                        kind: kind.to_string(),
                        entity_type: ty.to_string(),
                        pattern,
                        camel: name == "camel",
                    });
                }
            }
            Some(_) => return Err(SiteError("anchor_patterns must be a list".into())),
        }
        let queue_kind = match m.get("queue_kind") {
            None => None,
            Some(Value::String(q))
                if !q.is_empty() && q.chars().all(|c| c.is_ascii_lowercase() || c == '_') =>
            {
                Some(q.clone())
            }
            Some(_) => return Err(SiteError("queue_kind must be a word of a-z and _".into())),
        };
        let author_label_pattern = match m.get("author_label_pattern") {
            None => None,
            Some(Value::String(p)) => {
                let r = Regex::new(p).map_err(|e| SiteError(format!("author_label_pattern: {e}")))?;
                if r.captures_len() < 2 {
                    return Err(SiteError("author_label_pattern needs a capture group".into()));
                }
                Some(r)
            }
            Some(_) => return Err(SiteError("author_label_pattern must be a string".into())),
        };
        Ok(Self {
            author_label_pattern,
            anchor_patterns: anchors,
            queue_kind,
            org_mail_domains: list("org_mail_domains")?,
            doc_tool_sources: list("doc_tool_sources")?,
            ticket_sources: list("ticket_sources")?,
            ticket_id_words: list("ticket_id_words")?,
            record_words: list("record_words")?,
            away_words: list("away_words")?,
            artifact_words: list("artifact_words")?,
            ticket_field_words: list("ticket_field_words")?,
            infra_words: list("infra_words")?,
            meeting_bridge_domains: list("meeting_bridge_domains")?,
            object_shapes: shapes,
        })
    }

    /// The example profile (`example-site.json`): invented values of every key, for documentation and tests.
    #[must_use]
    pub fn example() -> Self {
        let v: Value =
            serde_json::from_str(EXAMPLE_JSON).unwrap_or_else(|_| unreachable!("constant profile"));
        Self::from_value(&v).unwrap_or_else(|_| unreachable!("constant profile"))
    }

    /// A profile from a file.
    pub fn load(path: &Path) -> Result<Self, SiteError> {
        let t = std::fs::read_to_string(path).map_err(|e| SiteError(format!("{}: {e}", path.display())))?;
        let v: Value = serde_json::from_str(&t).map_err(|e| SiteError(format!("{}: {e}", path.display())))?;
        Self::from_value(&v).map_err(|e| SiteError(format!("{}: {e}", path.display())))
    }

    /// The organisation's mail domains as one regex alternation (`(?:a\.example\.com|b\.example\.org)`), `None` without any.
    #[must_use]
    pub fn domain_alternation(&self) -> Option<String> {
        (!self.org_mail_domains.is_empty()).then(|| {
            format!(
                "(?:{})",
                self.org_mail_domains
                    .iter()
                    .map(|d| regex::escape(d))
                    .collect::<Vec<_>>()
                    .join("|")
            )
        })
    }

    /// Is `domain` (lower case, without `@`) one of the organisation's mail domains?
    #[must_use]
    pub fn is_org_domain(&self, domain: &str) -> bool {
        self.org_mail_domains
            .iter()
            .any(|d| d.eq_ignore_ascii_case(domain))
    }
}

/// `word` with every character that is not a letter or digit escaped with `\\`, for a regex alternation of site words.
#[must_use]
pub fn escape(word: &str) -> String {
    let mut out = String::with_capacity(word.len());
    for c in word.chars() {
        if !c.is_alphanumeric() {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

static SITE: OnceLock<Site> = OnceLock::new();

thread_local! {
    static OVERRIDE: std::cell::Cell<Option<&'static Site>> = const { std::cell::Cell::new(None) };
}

/// Run `f` with `site` as this thread's profile instead of the process's (tests of site-dependent rules). Code that caches a value
/// derived from the profile must not cache it while [`overridden`] is true.
pub fn with_site<R>(site: Site, f: impl FnOnce() -> R) -> R {
    struct Restore(Option<&'static Site>);
    impl Drop for Restore {
        fn drop(&mut self) {
            OVERRIDE.with(|o| o.set(self.0));
        }
    }
    let leaked: &'static Site = Box::leak(Box::new(site));
    let prev = OVERRIDE.with(|o| o.replace(Some(leaked)));
    let _restore = Restore(prev);
    f()
}

/// This thread's override, to carry into a thread it spawns ([`enter`]).
#[must_use]
pub fn handle() -> Option<&'static Site> {
    OVERRIDE.with(std::cell::Cell::get)
}

/// Make a spawned thread see the override [`handle`] read in its parent.
pub fn enter(h: Option<&'static Site>) {
    OVERRIDE.with(|o| o.set(h));
}

/// Is this thread running under [`with_site`]?
#[must_use]
pub fn overridden() -> bool {
    OVERRIDE.with(std::cell::Cell::get).is_some()
}

/// A value derived from the profile, computed once per process, or afresh (and leaked) under [`with_site`].
pub fn cached<T: Send + Sync>(cell: &'static OnceLock<T>, make: impl Fn() -> T) -> &'static T {
    if overridden() {
        Box::leak(Box::new(make()))
    } else {
        cell.get_or_init(make)
    }
}

/// Where the process's profile came from ([`load`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Origin {
    /// the file `TKS_SITE` names
    Env(std::path::PathBuf),
    /// `<workspace>/config/site.json` (no `TKS_SITE`)
    Workspace(std::path::PathBuf),
    /// no profile: neither `TKS_SITE` nor a workspace `config/site.json`
    None,
}

static ORIGIN: OnceLock<Origin> = OnceLock::new();

/// The file the profile of a process with this environment value and workspace comes from: `TKS_SITE` when set and not
/// empty, else `<workspace>/config/site.json` when it exists, else none.
#[must_use]
pub fn origin_for(env: Option<&std::ffi::OsStr>, workspace: Option<&Path>) -> Origin {
    match env {
        Some(p) if !p.is_empty() => Origin::Env(Path::new(p).to_path_buf()),
        _ => match workspace.map(|w| w.join("config").join("site.json")) {
            Some(f) if f.exists() => Origin::Workspace(f),
            _ => Origin::None,
        },
    }
}

/// Load the process's profile once, before any reading: from `TKS_SITE`, else from `<workspace>/config/site.json`, else none
/// (the empty profile). A profile that cannot be read or does not match the schema is an error: the caller stops (exit 2); it is
/// never replaced by the empty profile. A second call returns the profile the first one loaded.
///
/// # Errors
/// The file named by `TKS_SITE` or the workspace's `config/site.json` cannot be read, is not JSON, or is refused by
/// [`Site::from_value`].
pub fn load(workspace: Option<&Path>) -> Result<(&'static Site, &'static Origin), SiteError> {
    if let (Some(s), Some(o)) = (SITE.get(), ORIGIN.get()) {
        return Ok((s, o));
    }
    let origin = origin_for(std::env::var_os(ENV).as_deref(), workspace);
    let site = match &origin {
        Origin::Env(p) => Site::load(p).map_err(|e| SiteError(format!("{ENV}={}: {e}", p.display())))?,
        Origin::Workspace(p) => Site::load(p).map_err(|e| SiteError(format!("{}: {e}", p.display())))?,
        Origin::None => Site::default(),
    };
    let s = SITE.get_or_init(|| site);
    let o = ORIGIN.get_or_init(|| origin);
    Ok((s, o))
}

/// The process's site profile (see [`load`]), or this thread's under [`with_site`]. A process that never called [`load`] reads
/// `TKS_SITE` here; a profile that does not load then stops the process rather than reading with the empty profile.
#[must_use]
pub fn site() -> &'static Site {
    if let Some(s) = OVERRIDE.with(std::cell::Cell::get) {
        return s;
    }
    if let Some(s) = SITE.get() {
        return s;
    }
    match load(None) {
        Ok((s, _)) => s,
        Err(e) => {
            eprintln!("tks: site profile: {e}");
            std::process::exit(2)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn class_site_profile_is_validated_before_use() {
        let ok = Site::from_value(&json!({"version": 1, "org_mail_domains": ["Corp.Example.COM"],
            "object_shapes": [{"slot": "zone", "pattern": "\\bzone-[a-z]{2}[0-9]\\b"}]}))
        .unwrap();
        assert!(ok.is_org_domain("corp.example.com"));
        assert_eq!(ok.object_shapes[0].slot, "zone");
        assert!(ok.object_shapes[0].pattern.is_match("moved to zone-qx4 today"));
        for bad in [
            json!([]),
            json!({}),
            json!({"version": 2}),
            json!({"version": 1, "colour": []}),
            json!({"version": 1, "away_words": "ooo"}),
            json!({"version": 1, "away_words": [""]}),
            json!({"version": 1, "away_words": [3]}),
            json!({"version": 1, "object_shapes": [{"slot": "x"}]}),
            json!({"version": 1, "object_shapes": [{"slot": "x", "pattern": "("}]}),
            json!({"version": 1, "object_shapes": [{"slot": "x", "pattern": "a", "extra": 1}]}),
            json!({"version": 1, "object_shapes": [{"slot": "x", "pattern": "a", "scope": "rows"}]}),
            json!({"version": 1, "anchor_patterns": [{"kind": "repo", "entity_type": "Service", "pattern": "/repos/x"}]}),
            json!({"version": 1, "anchor_patterns": [{"kind": "Repo", "entity_type": "Service", "pattern": "/repos/(x)"}]}),
            json!({"version": 1, "anchor_patterns": [{"kind": "repo", "entity_type": "Widget", "pattern": "/repos/(x)"}]}),
            json!({"version": 1, "queue_kind": "Queue"}),
        ] {
            assert!(Site::from_value(&bad).is_err(), "{bad}");
        }
        assert_eq!(Site::default().org_mail_domains, Vec::<String>::new());
        let a = Site::from_value(&json!({"version": 1, "queue_kind": "work_queue",
            "anchor_patterns": [{"kind": "repo", "entity_type": "Service", "pattern": "/repos/([A-Za-z]+)", "name": "camel"}]}))
        .unwrap();
        assert_eq!(a.queue_kind.as_deref(), Some("work_queue"));
        assert!(a.anchor_patterns[0].camel);
    }

    #[test]
    fn the_example_profile_is_valid_and_used_by_with_site() {
        let e = Site::example();
        assert!(e.is_org_domain("example.com") && e.queue_kind.as_deref() == Some("team_queue"));
        assert!(!overridden());
        with_site(Site::example(), || {
            assert!(overridden());
            assert_eq!(site().record_words, vec!["pir"]);
        });
        assert!(!overridden());
    }

    #[test]
    fn load_reads_a_file_and_names_it_in_errors() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("site.json");
        std::fs::write(&p, r#"{"version": 1, "record_words": ["Postmortem"]}"#).unwrap();
        assert_eq!(Site::load(&p).unwrap().record_words, vec!["postmortem"]);
        std::fs::write(&p, "{").unwrap();
        assert!(Site::load(&p).unwrap_err().0.contains("site.json"));
    }
}
