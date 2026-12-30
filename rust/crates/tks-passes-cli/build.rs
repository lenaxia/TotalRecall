//! Compiles the JSON data files in minified (dist-room DS-2: whitespace outside strings dropped; the same parsed values).

include!("../../tools/json_min.rs");

fn main() {
    emit_min("../tks-cli/data/passes.json", "passes.json");
}
