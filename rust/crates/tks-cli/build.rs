//! Compiles the JSON data files in minified (dist-room DS-2: whitespace outside strings dropped; the same parsed values).

include!("../../tools/json_min.rs");

fn main() {
    emit_min("data/api_cli.json", "api_cli.json");
    emit_min("data/clarify.json", "clarify.json");
    emit_min("data/commitments.json", "commitments.json");
    emit_min("data/extract.json", "extract.json");
    emit_min("data/passes_links.json", "passes_links.json");
    emit_min("data/registry_events.json", "registry_events.json");
    emit_min("data/split.json", "split.json");
    emit_min("data/alias_guard.json", "alias_guard.json");
    emit_min("data/merge.json", "merge.json");
    emit_min("data/http_server.json", "http_server.json");
}
