//! The document loader of the review: source-document text by id through the corpus manifest.

use crate::state::DocLoader;
use serde_json::Value;
use std::collections::BTreeMap;
use std::sync::Mutex;
use tks_engine::extract::{doc_text, load_manifest};
use tks_workspace::Workspace;

/// Loader of the source-document text of `ws` (`None` when the workspace has no readable manifest). Accepts manifest ids and
/// file names (`em-1`, `em-1.md`); a missing file is `None`; results are cached.
#[must_use]
pub fn manifest_loader(ws: &Workspace) -> Option<DocLoader> {
    let man = load_manifest(ws).ok()?;
    let mut by_file: BTreeMap<String, String> = BTreeMap::new();
    for (k, m) in &man {
        if let Some(f) = m.get("file").and_then(Value::as_str) {
            by_file.insert(f.to_string(), k.clone());
        }
    }
    let ws = ws.clone();
    let cache: Mutex<BTreeMap<String, Option<String>>> = Mutex::new(BTreeMap::new());
    Some(DocLoader::new(move |doc: &str| {
        if let Ok(c) = cache.lock()
            && let Some(hit) = c.get(doc)
        {
            return hit.clone();
        }
        let key = if man.contains_key(doc) {
            Some(doc.to_string())
        } else if let Some(k) = by_file.get(doc) {
            Some(k.clone())
        } else {
            doc.strip_suffix(".md")
                .filter(|d| man.contains_key(*d))
                .map(str::to_string)
        };
        let text = key.and_then(|k| man.get(&k).and_then(|m| doc_text(&ws, m).ok()));
        if let Ok(mut c) = cache.lock() {
            c.insert(doc.to_string(), text.clone());
        }
        text
    }))
}
