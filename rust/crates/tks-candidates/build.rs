//! SG-0 (sg-fix): the digest `memo::score_code_version` keys the pair-score cache with, computed here from the same sources and the
//! package version, so the shipped binary no longer carries 76 KB of source text only to hash it at run time.
use sha2::{Digest, Sha256};
use std::fmt::Write as _;

const SOURCES: [&str; 6] = [
    "src/lib.rs",
    "src/pychars.rs",
    "src/difflib.rs",
    "src/memo.rs",
    "../tks-textnorm/src/lib.rs",
    "../tks-textnorm/src/lone.rs",
];

fn main() {
    let mut h = Sha256::new();
    for p in SOURCES {
        println!("cargo:rerun-if-changed={p}");
        match std::fs::read(p) {
            Ok(b) => h.update(&b),
            Err(e) => {
                eprintln!("{p}: {e}");
                std::process::exit(1);
            }
        }
    }
    h.update(std::env::var("CARGO_PKG_VERSION").unwrap_or_default().as_bytes());
    let d = h.finalize();
    let mut s = String::with_capacity(16);
    for b in d.iter().take(8) {
        let _ = write!(s, "{b:02x}");
    }
    println!("cargo:rustc-env=TKS_SCORE_CODE_VERSION={s}");
}
