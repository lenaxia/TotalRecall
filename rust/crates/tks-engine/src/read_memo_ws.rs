//! MW-1 (memo-ws): the read memos a thread keeps (forms, document heads) belong to one workspace. A process that opens several
//! workspaces writes each workspace's memo into that workspace's cache directory only, and never into (or re-creates) another's.
//!
//! Class `class_read_memo_stays_in_its_workspace`: two and three workspaces in one thread, sequential and interleaved retrievers,
//! drop order both ways, a removed workspace, shared and distinct names, every document kind, and a corpus that grows.

use super::*;
use tks_store::{OpenMode, SqliteStore};

/// The memo families held to their workspace (`forms`: the entity forms, `heads`: the document heads).
const FAMILIES: [&str; 2] = ["forms", "heads"];

/// One workspace on disk: its corpus (manifest, documents), its out directory (database, read caches).
struct Ws {
    _dir: tempfile::TempDir,
    corpus: PathBuf,
    out: PathBuf,
    store: SqliteStore,
}

/// A document of `kind` (mail, ticket, meeting, design): its head names `title`.
fn doc_text(kind: &str, title: &str) -> String {
    match kind {
        "mail" => format!("Subject: {title}\nFrom: someone\n\nbody\n"),
        "ticket" => format!("Title: {title}\nSource: ticket\n\nbody\n"),
        "meeting" => format!("Subject: {title}\nSource: meeting-summary\n\nnotes\n"),
        _ => format!("# {title}\n\ndesign text\n"),
    }
}

/// A workspace whose registry holds `entities` (id, name, alias) and whose corpus holds `docs` (key, kind, title, date).
fn workspace(entities: &[(&str, &str, &str)], docs: &[(&str, &str, &str, &str)]) -> Ws {
    let dir = tempfile::tempdir().unwrap();
    let corpus = dir.path().join("corpus");
    let out = dir.path().join("out");
    std::fs::create_dir_all(corpus.join("docs")).unwrap();
    std::fs::create_dir_all(&out).unwrap();
    let mut manifest = Map::new();
    for (key, kind, title, date) in docs {
        std::fs::write(
            corpus.join("docs").join(format!("{key}.md")),
            doc_text(kind, title),
        )
        .unwrap();
        manifest.insert(
            (*key).to_string(),
            json!({"file": format!("{key}.md"), "type": "STT_SUMMARY", "date": date}),
        );
    }
    std::fs::write(corpus.join("manifest.json"), Value::Object(manifest).to_string()).unwrap();
    let db = out.join("t.db");
    let store = SqliteStore::open(&db, OpenMode::ReadWrite, "2030-03-01T00:00:00Z").unwrap();
    for (id, name, alias) in entities {
        store
            .add_entity(id, "Person", name, &[(*alias).to_string()])
            .unwrap();
    }
    register_workspace(&db, &corpus, &out);
    Ws {
        _dir: dir,
        corpus,
        out,
        store,
    }
}

impl Ws {
    fn cache(&self) -> PathBuf {
        self.out.join("cache")
    }

    fn memo_file(&self, name: &str) -> PathBuf {
        self.cache()
            .join(tks_search::bin::version_tag())
            .join(format!("{name}.rs.bin"))
    }

    fn memo_bytes(&self, name: &str) -> Vec<u8> {
        std::fs::read(self.memo_file(name)).unwrap_or_default()
    }

    fn retriever<'a>(&'a self, prov: &'a Provenance) -> Retriever<'a> {
        Retriever::new(&self.store, Some(&self.corpus), prov).unwrap()
    }
}

/// A read that needs forms (`resolve`) and heads (every catalogue item's title).
fn read(rt: &Retriever<'_>, name: &str, docs: &[&str]) {
    let _ = rt.resolve(name, true, false);
    for d in docs {
        let _ = rt.catalog.item(d, false);
    }
}

fn has(hay: &[u8], needle: &str) -> bool {
    !needle.is_empty() && hay.windows(needle.len()).any(|w| w == needle.as_bytes())
}

/// The memo files of `w` hold its own words and none of `foreign`.
fn assert_own(w: &Ws, own_name: &str, own_title: &str, foreign: &[&str], case: &str) {
    for fam in FAMILIES {
        let bytes = w.memo_bytes(fam);
        let own = if fam == "forms" { own_name } else { own_title };
        assert!(
            has(&bytes, own),
            "{case}: the {fam} memo of the workspace holds its own {own}"
        );
        for f in foreign {
            assert!(
                !has(&bytes, f),
                "{case}: the {fam} memo holds {f} of another workspace"
            );
        }
    }
}

/// The reported instance: open A, read, drop; remove A; open B, read, drop. A's cache directory is not re-created and B's memos are
/// in B.
#[test]
fn class_read_memo_stays_in_its_workspace_sequential_after_removal() {
    let prov = Provenance::default();
    let a = workspace(
        &[("orla-vane", "Orla Vane", "Orla")],
        &[("a1", "mail", "Quarzite Rollout", "2030-01-04")],
    );
    {
        let rt = a.retriever(&prov);
        read(&rt, "Orla Vane", &["a1"]);
    }
    assert!(a.memo_file("forms").is_file(), "A's forms memo is written into A");
    std::fs::remove_dir_all(a.cache()).unwrap();
    let b = workspace(
        &[("bram-tolley", "Bram Tolley", "Bram")],
        &[("b1", "ticket", "Fennick Migration", "2030-02-09")],
    );
    {
        let rt = b.retriever(&prov);
        read(&rt, "Bram Tolley", &["b1"]);
    }
    assert!(
        !a.cache().exists(),
        "reading B re-created A's removed cache directory"
    );
    assert_own(
        &b,
        "Bram Tolley",
        "Fennick Migration",
        &["Orla Vane", "Quarzite Rollout"],
        "sequential",
    );
}

/// Interleaved retrievers of two and three workspaces, every drop order: each workspace's memo files hold only its own forms and
/// heads, whatever was read before and whichever retriever went last.
#[test]
fn class_read_memo_stays_in_its_workspace_interleaved() {
    // (workspace count, the order the retrievers are dropped in, document kinds)
    let cases: [(usize, &[usize], [&str; 3]); 8] = [
        (2, &[0, 1], ["mail", "ticket", "meeting"]),
        (2, &[1, 0], ["design", "meeting", "mail"]),
        (3, &[0, 1, 2], ["ticket", "design", "mail"]),
        (3, &[2, 1, 0], ["meeting", "mail", "design"]),
        (3, &[1, 2, 0], ["mail", "mail", "ticket"]),
        (3, &[2, 0, 1], ["design", "ticket", "meeting"]),
        (2, &[0, 1], ["design", "design", "design"]),
        (3, &[0, 2, 1], ["meeting", "ticket", "mail"]),
    ];
    let names = [
        ("ysolde-marr", "Ysolde Marr", "Ysolde"),
        ("tamsin-okoro", "Tamsin Okoro", "Tamsin"),
        ("kael-brightwater", "Kael Brightwater", "Kael"),
    ];
    let titles = [
        "Wrenfield Cutover",
        "Glimmer Ledger Review",
        "Pellucid Launch Plan",
    ];
    for (case_no, (n, drop_order, kinds)) in cases.iter().enumerate() {
        let prov = Provenance::default();
        let ws: Vec<Ws> = (0..*n)
            .map(|i| {
                let date = format!("{}-0{}-1{}", 2029 + i, i + 1, case_no % 10);
                workspace(&[names[i]], &[(&format!("d{i}"), kinds[i], titles[i], &date)])
            })
            .collect();
        let rts: Vec<Retriever<'_>> = ws.iter().map(|w| w.retriever(&prov)).collect();
        // interleaved reads: every retriever reads twice, round robin, its own words
        for _ in 0..2 {
            for (i, rt) in rts.iter().enumerate() {
                read(rt, names[i].1, &[&format!("d{i}")]);
            }
        }
        let mut rts: Vec<Option<Retriever<'_>>> = rts.into_iter().map(Some).collect();
        for &i in *drop_order {
            drop(rts[i].take());
        }
        for (i, w) in ws.iter().enumerate() {
            let foreign: Vec<&str> = (0..*n)
                .filter(|j| *j != i)
                .flat_map(|j| [names[j].1, titles[j]])
                .collect();
            assert_own(
                w,
                names[i].1,
                titles[i],
                &foreign,
                &format!("case {case_no} ({n} workspaces, drop {drop_order:?})"),
            );
        }
    }
}

/// A name both workspaces hold is written into both (the memo of one does not stand in for the other's), and a workspace's memo
/// file does not move when another workspace grows (unrelated entities and documents added and read).
#[test]
fn class_read_memo_stays_in_its_workspace_shared_name_and_growth() {
    let prov = Provenance::default();
    let a = workspace(
        &[("noor-felt", "Noor Felt", "Noor")],
        &[("a1", "design", "Harrowgate Spec", "2031-05-02")],
    );
    let b = workspace(
        &[("noor-felt", "Noor Felt", "Noor")],
        &[("b1", "meeting", "Ostrava Sync", "2031-06-07")],
    );
    for w in [&a, &b] {
        let rt = w.retriever(&prov);
        read(&rt, "Noor Felt", &["a1", "b1"]);
    }
    assert_own(
        &a,
        "Noor Felt",
        "Harrowgate Spec",
        &["Ostrava Sync"],
        "shared name, A",
    );
    assert_own(
        &b,
        "Noor Felt",
        "Ostrava Sync",
        &["Harrowgate Spec"],
        "shared name, B",
    );
    let before: Vec<Vec<u8>> = FAMILIES.iter().map(|f| a.memo_bytes(f)).collect();
    // corpus growth in B: more entities and documents, read again
    for k in 0..6 {
        b.store
            .add_entity(&format!("extra-{k}"), "Person", &format!("Extra Person {k}"), &[])
            .unwrap();
        std::fs::write(
            b.corpus.join("docs").join(format!("g{k}.md")),
            doc_text("mail", &format!("Growth Note {k}")),
        )
        .unwrap();
    }
    {
        let rt = b.retriever(&prov);
        read(&rt, "Extra Person 3", &["g0", "g1", "g2", "g3", "g4", "g5"]);
    }
    for (fam, b0) in FAMILIES.iter().zip(&before) {
        assert_eq!(&a.memo_bytes(fam), b0, "A's {fam} memo moved when B grew");
    }
    assert!(
        has(&b.memo_bytes("forms"), "Extra Person 3"),
        "B's forms memo holds B's new entity"
    );
}

/// Near-misses: one workspace read by several retrievers in turn keeps one memo (its file is written once, not rewritten by a read
/// that computed nothing new), and a second process-like start (a new thread) primes it from the file.
#[test]
fn class_read_memo_stays_in_its_workspace_negative_same_workspace() {
    let prov = Provenance::default();
    let a = workspace(
        &[("ivo-quill", "Ivo Quill", "Ivo")],
        &[("a1", "ticket", "Saltmarsh Fix", "2029-09-19")],
    );
    {
        let rt = a.retriever(&prov);
        read(&rt, "Ivo Quill", &["a1"]);
    }
    let first = (a.memo_bytes("forms"), a.memo_bytes("heads"));
    assert!(!first.0.is_empty() && !first.1.is_empty());
    let sig = |p: &Path| tks_core::fsio::stat_sig(p);
    let (sf, sh) = (sig(&a.memo_file("forms")), sig(&a.memo_file("heads")));
    for _ in 0..3 {
        let rt = a.retriever(&prov);
        read(&rt, "Ivo Quill", &["a1"]);
    }
    assert_eq!(
        sig(&a.memo_file("forms")),
        sf,
        "a read that computed nothing new rewrote the forms memo"
    );
    assert_eq!(
        sig(&a.memo_file("heads")),
        sh,
        "a read that computed nothing new rewrote the heads memo"
    );
    // a new thread (as a new process) primes from the files and writes nothing new
    let db = a.out.join("t.db");
    let corpus = a.corpus.clone();
    std::thread::spawn(move || {
        let store = SqliteStore::open(&db, OpenMode::ReadOnly, "2030-03-01T00:00:00Z").unwrap();
        let prov = Provenance::default();
        let rt = Retriever::new(&store, Some(&corpus), &prov).unwrap();
        read(&rt, "Ivo Quill", &["a1"]);
    })
    .join()
    .unwrap();
    assert_eq!(
        (a.memo_bytes("forms"), a.memo_bytes("heads")),
        first,
        "the primed memo is the file's"
    );
}
