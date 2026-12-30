//! The process-wide registrations of the engine hooks: see `tks_l1::install_hooks` (ingest hook, provenance, commitment hooks).

/// Register the hooks once per process (the first registration stays; calling again is harmless).
pub fn install() {
    tks_l1::install_hooks();
}
