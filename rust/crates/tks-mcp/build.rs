//! Compiles in only what the catalogues read from `spec/mcp-tools.json` (name, operation, description, inputSchema, annotations of each
//! tool; about 190 KB of the 1.8 MB file), so the binary stays small and `tools/list` parses a tenth of the bytes.

use std::path::PathBuf;

include!("../../tools/json_min.rs");

fn main() {
    // the manifest directory of THIS build, read at run time: `env!` would bake in the directory the build script was compiled in,
    // and a target directory shared by several worktrees then reads another, possibly deleted, checkout's spec
    let dir = std::env::var("CARGO_MANIFEST_DIR").unwrap_or_default();
    let spec = PathBuf::from(dir).join("../../../spec/mcp-tools.json");
    println!("cargo:rerun-if-changed={}", spec.display());
    let text = match std::fs::read_to_string(&spec) {
        Ok(t) => t,
        Err(e) => {
            // an empty catalogue would build and answer `tools/list` with no tool: refuse the build instead
            eprintln!("cannot read {}: {e}", spec.display());
            std::process::exit(1);
        }
    };
    let doc: serde_json::Value = serde_json::from_str(&text).unwrap_or(serde_json::Value::Null);
    let mut tools = Vec::new();
    for t in doc
        .get("tools")
        .and_then(serde_json::Value::as_array)
        .into_iter()
        .flatten()
    {
        let mut m = serde_json::Map::new();
        for k in ["name", "operation", "description", "inputSchema", "annotations"] {
            if let Some(v) = t.get(k) {
                m.insert(k.to_string(), v.clone());
            }
        }
        tools.push(serde_json::Value::Object(m));
    }
    let out = PathBuf::from(std::env::var("OUT_DIR").unwrap_or_default()).join("mcp-tools-min.json");
    let body = serde_json::json!({"tools": tools}).to_string();
    if std::fs::write(&out, body).is_err() {
        println!("cargo:warning=cannot write {}", out.display());
    }
    // LM-1 (ask-status): `data/legacy-tools.json` compiled in minified like the data files of dist-room DS-2 (the same parsed catalogue)
    emit_min("data/legacy-tools.json", "legacy-tools-min.json");
}
