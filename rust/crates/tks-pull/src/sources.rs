//! The sources of a daily run: the `sources` list of `pull_sources.json` (`spec/schemas/config/pull_sources.schema.json`), in the
//! order the run reports them. Each source names its document kind and its adapter:
//!
//! ```json
//! {"sources": [
//!   {"name": "design", "kind": "design_doc", "adapter": {"type": "drop_folder"}, "folder": "~/tks-inbox/design"},
//!   {"name": "email", "kind": "email", "adapter": {"type": "command", "argv": ["my-mail-adapter"], "timeout_seconds": 600}},
//!   {"name": "chat", "kind": "slack", "adapter": {"type": "command", "argv": ["my-chat-adapter"]}, "label": "chat thread"}
//! ]}
//! ```
//!
//! Without a `sources` list the run has one source, the drop folder `design`. Optional keys: `window` (`day`: the listing window
//! is a date, the default for mail and meeting summaries; `time`: an ISO time), `label` (what one document of it is, in the
//! digest), `pulled` (whether a silent source is named in the digest; default true for a command adapter), `add_kind` (the `tks add
//! --kind` of its documents; default `design` for a drop folder), `header_source` / `name_prefix` (a drop folder's `Source:` line
//! and file prefix), `folder` (a drop folder's directory).

use serde_json::{Value, json};

use crate::fetch::FetchError;
use crate::make_doc::{ADD_KINDS, KINDS, prefix_word, short_word};
use crate::pyjson::{py_str, truthy};
use crate::pyrx::{I, Regex};

type R<T> = Result<T, FetchError>;

/// How a source is read.
#[derive(Debug, Clone)]
pub enum AdapterKind {
    /// the built-in drop folder ([`crate::inbox`])
    DropFolder,
    /// an external command speaking the source-adapter protocol ([`crate::adapter`])
    Command(crate::adapter::Adapter),
}

/// One source of the daily run.
#[derive(Debug, Clone)]
pub struct Source {
    pub name: String,
    /// the document kind of its items (`make_doc::KINDS`)
    pub kind: String,
    pub adapter: AdapterKind,
    /// the listing window is a date (`YYYY-MM-DD`), not an ISO time
    pub day_window: bool,
    pub label: String,
    pub pulled: bool,
    pub add_kind: Option<String>,
    /// the source's configuration object as written
    pub spec: Value,
}

impl Source {
    /// The doc-id prefix of its documents (the kind's prefix, or the source's `name_prefix`).
    #[must_use]
    pub fn prefix(&self) -> String {
        self.spec.get("name_prefix").filter(|v| truthy(v)).map_or_else(
            || {
                KINDS
                    .iter()
                    .find(|k| k.0 == self.kind)
                    .map_or("", |k| k.3)
                    .to_string()
            },
            py_str,
        )
    }

    /// Is it read by the built-in drop folder?
    #[must_use]
    pub fn is_drop_folder(&self) -> bool {
        matches!(self.adapter, AdapterKind::DropFolder)
    }
}

/// A source name: `[a-z][a-z0-9_-]{0,31}`.
#[must_use]
pub fn valid_name(n: &str) -> bool {
    n.len() <= 32
        && n.chars().next().is_some_and(|c| c.is_ascii_lowercase())
        && n.chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_')
}

fn default_label(kind: &str) -> &'static str {
    match kind {
        "meeting_summary" => "summary mail",
        "email" => "mail",
        "ticket" => "ticket",
        "slack" => "chat thread",
        _ => "design document",
    }
}

const KEYS: [&str; 10] = [
    "name",
    "kind",
    "adapter",
    "window",
    "label",
    "pulled",
    "add_kind",
    "header_source",
    "name_prefix",
    "folder",
];

/// D19: the top-level keys of `pull_sources.json` the base reads, checked when the file is loaded: each has its type, and every
/// pattern (`skip_sender_patterns`, the `sender` / `subject` / `title` of `skip_mail_rules` / `skip_ticket_rules`) compiles. A
/// refusal names the key (`skip_mail_rules[0].subject`), never the value. Every other top-level key belongs to the adapters.
fn check_top(src: &Value) -> R<()> {
    let bad = |m: String| FetchError::Refused(format!("pull_sources.json {m}"));
    let Some(m) = src.as_object() else {
        return Err(bad("must hold an object".into()));
    };
    let compiles = |key: &str, v: &Value, flags: u8| -> R<()> {
        let p = v.as_str().ok_or_else(|| bad(format!("{key} must be a string")))?;
        Regex::new(p, flags)
            .map(|_| ())
            .map_err(|_| bad(format!("{key} is not a valid regular expression")))
    };
    for k in ["design_inbox", "owner_login"] {
        if m.get(k).is_some_and(|v| !v.is_string()) {
            return Err(bad(format!("{k} must be a string")));
        }
    }
    let strings = |k: &str, one_allowed: bool| -> R<()> {
        match m.get(k) {
            None => Ok(()),
            Some(Value::String(_)) if one_allowed => Ok(()),
            Some(Value::Array(a)) => match a.iter().position(|x| !x.is_string()) {
                Some(i) => Err(bad(format!("{k}[{i}] must be a string"))),
                None => Ok(()),
            },
            Some(_) => Err(bad(format!(
                "{k} must be a list of strings{}",
                if one_allowed { " or a string" } else { "" }
            ))),
        }
    };
    strings("owner_addresses", false)?;
    strings("owner_names", false)?;
    strings("owner_user_id", true)?;
    strings("skip_sender_patterns", false)?;
    for (i, p) in m
        .get("skip_sender_patterns")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .enumerate()
    {
        compiles(&format!("skip_sender_patterns[{i}]"), p, I)?;
    }
    for (key, text_key) in [("skip_mail_rules", "subject"), ("skip_ticket_rules", "title")] {
        let rules = match m.get(key) {
            None => continue,
            Some(Value::Array(a)) => a,
            Some(_) => return Err(bad(format!("{key} must be a list of rules"))),
        };
        for (i, r) in rules.iter().enumerate() {
            let Some(o) = r.as_object() else {
                return Err(bad(format!("{key}[{i}] must be an object")));
            };
            let Some(t) = o.get(text_key) else {
                return Err(bad(format!("{key}[{i}] needs \"{text_key}\"")));
            };
            compiles(&format!("{key}[{i}].{text_key}"), t, 0)?;
            if let Some(sn) = o.get("sender") {
                compiles(&format!("{key}[{i}].sender"), sn, 0)?;
            }
        }
    }
    Ok(())
}

/// The sources of a `pull_sources.json` value ([`crate::fetch::load_sources`]). D19: every value is checked here, when the file is
/// loaded, not when a document first uses it: the shared keys of [`check_top`]; per source an unknown key, a wrong type (`window`,
/// `label`, `pulled`, `folder`, `add_kind`, `header_source`, `name_prefix` are each of one type, and `null` is none of them), an
/// `add_kind` that `tks add --kind` refuses, a `header_source` or `name_prefix` that breaks make-doc's word rule.
pub fn sources(src: &Value) -> R<Vec<Source>> {
    check_top(src)?;
    let bad = |m: String| FetchError::Refused(format!("pull_sources.json sources: {m}"));
    let list = match src.get("sources") {
        None | Some(Value::Null) => {
            vec![json!({"name": "design", "kind": "design_doc", "adapter": {"type": "drop_folder"}})]
        }
        Some(Value::Array(a)) => a.clone(),
        Some(_) => return Err(bad("must be a list".into())),
    };
    let mut out: Vec<Source> = Vec::new();
    for s in &list {
        let o = s
            .as_object()
            .ok_or_else(|| bad("every source is an object".into()))?;
        if let Some(k) = o.keys().find(|k| !KEYS.contains(&k.as_str())) {
            return Err(bad(format!("unknown key {k:?}")));
        }
        let name = match o.get("name") {
            Some(Value::String(n)) => n.as_str(),
            Some(_) => return Err(bad("name must be a string".into())),
            None => "",
        };
        if !valid_name(name) {
            return Err(bad(format!("bad name {name:?} ([a-z][a-z0-9_-]{{0,31}})")));
        }
        if out.iter().any(|x| x.name == name) {
            return Err(bad(format!("{name} is named twice")));
        }
        let kind = o.get("kind").and_then(Value::as_str).unwrap_or("");
        if !KINDS.iter().any(|k| k.0 == kind) {
            return Err(bad(format!(
                "{name}: kind must be one of {}",
                KINDS.iter().map(|k| k.0).collect::<Vec<_>>().join(", ")
            )));
        }
        let text = |k: &str, rule: &dyn Fn(&str) -> bool, what: &str| -> R<Option<String>> {
            match o.get(k) {
                None => Ok(None),
                Some(Value::String(v)) if rule(v) => Ok(Some(v.clone())),
                Some(_) => Err(bad(format!("{name}: {k} must be {what}"))),
            }
        };
        let window = text("window", &|v| matches!(v, "day" | "time"), "day or time")?;
        let label = text(
            "label",
            &|v| !v.trim().is_empty() && !v.contains('\n'),
            "one line of text",
        )?;
        text("folder", &|v| !v.trim().is_empty(), "a directory")?;
        text("header_source", &short_word, "1-40 of a-z, 0-9, -, _")?;
        text("name_prefix", &prefix_word, "1-4 of a-z, 0-9")?;
        let add_kind = text(
            "add_kind",
            &|v| ADD_KINDS.contains(&v),
            &format!("one of {}", ADD_KINDS.join(", ")),
        )?;
        let pulled = match o.get("pulled") {
            None => None,
            Some(Value::Bool(b)) => Some(*b),
            Some(_) => return Err(bad(format!("{name}: pulled must be true or false"))),
        };
        let ad = o.get("adapter").cloned().unwrap_or(Value::Null);
        let adapter = match ad.get("type").and_then(Value::as_str) {
            Some("drop_folder") if kind == "design_doc" => AdapterKind::DropFolder,
            Some("drop_folder") => return Err(bad(format!("{name}: a drop folder holds design_doc items"))),
            Some("command") => AdapterKind::Command(
                crate::adapter::Adapter::from_config(&ad).map_err(|e| bad(format!("{name}: {e}")))?,
            ),
            _ => {
                return Err(bad(format!(
                    "{name}: adapter.type must be drop_folder or command"
                )));
            }
        };
        let day_window = window.map_or_else(|| matches!(kind, "email" | "meeting_summary"), |w| w == "day");
        let drop = matches!(adapter, AdapterKind::DropFolder);
        out.push(Source {
            name: name.to_string(),
            kind: kind.to_string(),
            day_window,
            label: label.unwrap_or_else(|| default_label(kind).to_string()),
            pulled: pulled.unwrap_or(!drop),
            add_kind: add_kind.or_else(|| drop.then(|| "design".to_string())),
            adapter,
            spec: s.clone(),
        });
    }
    Ok(out)
}

/// The source named `name`.
pub fn find<'a>(all: &'a [Source], name: &str) -> R<&'a Source> {
    all.iter().find(|s| s.name == name).ok_or_else(|| {
        FetchError::Refused(format!(
            "unknown source {name:?} (allowed: {})",
            all.iter().map(|s| s.name.as_str()).collect::<Vec<_>>().join(", ")
        ))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn class_sources_are_validated_and_defaulted() {
        let d = sources(&json!({})).unwrap();
        assert_eq!(d.len(), 1);
        assert!(d[0].is_drop_folder() && d[0].name == "design" && !d[0].pulled);
        assert_eq!(d[0].add_kind.as_deref(), Some("design"));
        let s = sources(&json!({"sources": [
            {"name": "mail", "kind": "email", "adapter": {"type": "command", "argv": ["x"]}},
            {"name": "notes", "kind": "design_doc", "adapter": {"type": "drop_folder"}, "name_prefix": "nt", "pulled": true},
            {"name": "desk", "kind": "ticket", "adapter": {"type": "command", "argv": ["y", "--z"], "timeout_seconds": 5}, "window": "day"}
        ]}))
        .unwrap();
        assert!(s[0].day_window && s[0].pulled && s[0].label == "mail" && s[0].prefix() == "em");
        assert!(!s[1].day_window && s[1].pulled && s[1].prefix() == "nt");
        assert!(s[2].day_window);
        for bad in [
            json!({"sources": {}}),
            json!({"sources": [{"name": "Mail", "kind": "email", "adapter": {"type": "command", "argv": ["x"]}}]}),
            json!({"sources": [{"name": "m", "kind": "fax", "adapter": {"type": "command", "argv": ["x"]}}]}),
            json!({"sources": [{"name": "m", "kind": "email", "adapter": {"type": "drop_folder"}}]}),
            json!({"sources": [{"name": "m", "kind": "email", "adapter": {"type": "command", "argv": []}}]}),
            json!({"sources": [{"name": "m", "kind": "email", "adapter": {"type": "command", "argv": [1]}}]}),
            json!({"sources": [{"name": "m", "kind": "email", "adapter": {"type": "socket"}}]}),
            json!({"sources": [{"name": "m", "kind": "email", "adapter": {"type": "command", "argv": ["x"]}, "colour": 1}]}),
            json!({"sources": [{"name": "m", "kind": "email", "adapter": {"type": "command", "argv": ["x"]}, "window": "week"}]}),
            json!({"sources": [{"name": "m", "kind": "email", "adapter": {"type": "command", "argv": ["x"]}},
                               {"name": "m", "kind": "ticket", "adapter": {"type": "command", "argv": ["x"]}}]}),
        ] {
            assert!(sources(&bad).is_err(), "{bad}");
        }
        assert!(
            find(&s, "nope")
                .unwrap_err()
                .to_string()
                .contains("allowed: mail, notes, desk")
        );
    }
}
