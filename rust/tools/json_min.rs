// Shared by the build scripts that compile a JSON data file into the binary (dist-room DS-2): `include!` it from build.rs.
//
// `minify_json` drops the whitespace a JSON parser skips (space, tab, CR, LF outside strings) and keeps every other byte in order, so
// the text parses to the same value: the same keys in the same order (duplicates included), the same strings and the same number text.
// `emit_min` writes the minified copy of `<manifest dir>/<rel>` to `$OUT_DIR/<name>` and asks cargo to rerun when the source changes.

#[allow(dead_code)]
fn minify_json(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut in_string = false;
    let mut escaped = false;
    for c in text.chars() {
        if in_string {
            out.push(c);
            if escaped {
                escaped = false;
            } else if c == '\\' {
                escaped = true;
            } else if c == '"' {
                in_string = false;
            }
        } else if c == '"' {
            in_string = true;
            out.push(c);
        } else if !matches!(c, ' ' | '\t' | '\n' | '\r') {
            out.push(c);
        }
    }
    out
}

#[allow(dead_code)]
fn emit_min(rel: &str, name: &str) {
    // the manifest directory of THIS build, read at run time (see tks-mcp/build.rs)
    let dir = std::env::var("CARGO_MANIFEST_DIR").unwrap_or_default();
    let src = std::path::PathBuf::from(dir).join(rel);
    println!("cargo:rerun-if-changed={}", src.display());
    let text = match std::fs::read_to_string(&src) {
        Ok(t) => t,
        Err(e) => {
            // an empty spec would build and answer nothing: refuse the build instead
            eprintln!("cannot read {}: {e}", src.display());
            std::process::exit(1);
        }
    };
    let out = std::path::PathBuf::from(std::env::var("OUT_DIR").unwrap_or_default()).join(name);
    if let Err(e) = std::fs::write(&out, minify_json(&text)) {
        eprintln!("cannot write {}: {e}", out.display());
        std::process::exit(1);
    }
}
