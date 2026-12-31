//! PE-1 class test: a dictionary root relocates the DEFAULT word files of the alias guard (the rule still records the logical
//! path), never configured `word_files`; without a root the host's files are read as before.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use crate::alias_guard::{DEFAULT_WORD_FILES, Guard};
use serde_json::{Map, Value, json};
use std::path::Path;

fn put(root: &Path, logical: &str, words: &str) {
    let p = root.join(logical.trim_start_matches('/'));
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, words).unwrap();
}

fn cfg(v: &Value) -> Map<String, Value> {
    v.as_object().cloned().unwrap()
}

#[test]
fn class_dict_root_relocates_default_word_files_only() {
    let t = tempfile::tempdir().unwrap();
    let root = t.path().join("dict");
    // a hunspell-style file under the root: count line, affix fields
    put(
        &root,
        DEFAULT_WORD_FILES[0],
        "3\nzephyrine/S\nquillowe\nmarblet/MS\n",
    );

    let g = Guard::from_config_in(&Map::new(), Some(&root));
    assert_eq!(
        g.sources,
        vec![DEFAULT_WORD_FILES[0].to_string()],
        "the logical path, not the relocated one"
    );
    for w in ["zephyrine", "Zephyrines", "QUILLOWE", "marblet"] {
        assert!(g.dictionary_word(w), "{w}");
    }
    assert!(
        g.check("quillowe", Some("Project"), Some("p-2030"), None)
            .is_some()
    );
    // near misses: a word not in the file, a qualified alias of a dictionary word
    assert!(!g.dictionary_word("zephyrq"));
    assert!(g.check("quillowe pump", Some("Project"), None, None).is_none());

    // both defaults present under a root (a fresh one: a file is read once per process): both recorded, in the default order
    let both = t.path().join("both");
    put(&both, DEFAULT_WORD_FILES[0], "zephyrine\n");
    put(&both, DEFAULT_WORD_FILES[1], "glimmerfen\n");
    let g2 = Guard::from_config_in(&Map::new(), Some(&both));
    assert_eq!(g2.sources, DEFAULT_WORD_FILES.map(str::to_string).to_vec());
    assert!(g2.dictionary_word("glimmerfen"));

    // an empty root: no word file exists, only the built-in list
    let empty = t.path().join("empty");
    std::fs::create_dir_all(&empty).unwrap();
    let g3 = Guard::from_config_in(&Map::new(), Some(&empty));
    assert_eq!(g3.sources, Vec::<String>::new());
    assert!(g3.dictionary_word("water"), "BUILTIN_COMMON stays");
    assert!(!g3.dictionary_word("zephyrine"));
}

#[test]
fn class_dict_root_never_relocates_configured_word_files() {
    let t = tempfile::tempdir().unwrap();
    let root = t.path().join("dict");
    put(&root, DEFAULT_WORD_FILES[0], "zephyrine\n");
    let own = t.path().join("team.dic");
    std::fs::write(&own, "lanternix\n").unwrap();
    let own_s = own.to_string_lossy().to_string();

    let g = Guard::from_config_in(&cfg(&json!({"word_files": [own_s]})), Some(&root));
    assert_eq!(g.sources, vec![own_s.clone()]);
    assert!(g.dictionary_word("lanternix"));
    assert!(
        !g.dictionary_word("zephyrine"),
        "the configured list replaces the defaults, root or not"
    );

    // a configured path that names a default file is the host's file, not the root's (near miss)
    let g2 = Guard::from_config_in(&cfg(&json!({"word_files": [DEFAULT_WORD_FILES[0]]})), Some(&root));
    assert!(!g2.dictionary_word("zephyrine"));
    // an empty configured list: no sources at all
    let g3 = Guard::from_config_in(&cfg(&json!({"word_files": []})), Some(&root));
    assert_eq!(g3.sources, Vec::<String>::new());
}

#[test]
fn class_dict_root_none_reads_the_host() {
    let g = Guard::from_config_in(&Map::new(), None);
    let host: Vec<String> = DEFAULT_WORD_FILES
        .iter()
        .filter(|f| Path::new(f).is_file())
        .map(|f| (*f).to_string())
        .collect();
    assert_eq!(g.sources, host);
}
