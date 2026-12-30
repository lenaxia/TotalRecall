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
use crate::make_doc::KINDS;
use crate::pyjson::{py_str, truthy};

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

/// The sources of a `pull_sources.json` value ([`crate::fetch::load_sources`]).
pub fn sources(src: &Value) -> R<Vec<Source>> {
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
        let name = o.get("name").and_then(Value::as_str).unwrap_or("");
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
        let day_window = match o.get("window").and_then(Value::as_str) {
            None => matches!(kind, "email" | "meeting_summary"),
            Some("day") => true,
            Some("time") => false,
            Some(w) => return Err(bad(format!("{name}: window {w:?} (day or time)"))),
        };
        let drop = matches!(adapter, AdapterKind::DropFolder);
        out.push(Source {
            name: name.to_string(),
            kind: kind.to_string(),
            day_window,
            label: o
                .get("label")
                .and_then(Value::as_str)
                .map_or_else(|| default_label(kind).to_string(), str::to_string),
            pulled: o.get("pulled").map_or(!drop, truthy),
            add_kind: o
                .get("add_kind")
                .and_then(Value::as_str)
                .map(str::to_string)
                .or_else(|| drop.then(|| "design".to_string())),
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
