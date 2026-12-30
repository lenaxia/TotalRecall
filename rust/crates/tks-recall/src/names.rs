//! The person-name parsing that PR-1 (`person`: senders, `name_matches`) and NM-1 (`namesake`) share (debt-pass4 P-1, debt4-fix
//! D4F-8): a surface's parts, its `first last` key, the short form of a first name and the machine-surface test. One copy of each;
//! the policies that use them stay apart on purpose (below).
//!
//! The places that match a person by one name token (DECISIONS NM-0, P-2), and why each keeps its own policy:
//!
//! | path | where | what a first name alone does | cited |
//! |---|---|---|---|
//! | (1) recall person scope | `person::docs_naming` / `row_names`, `namesake` | names the person only when it is theirs in the document | NM-1, NM-5 |
//! | (2) PR-2 lists | `person::mentioned` | searched alone only for a bare first-name question | PR-2, NM-0 (2) |
//! | (3) PR-1 senders | `person::senders_of`, `name_matches` | a first name two senders share names nobody | PR-1 |
//! | (4) `my_asks` addressee | `tks-asks` `Owner::firsts` | the owner is always the reader | NM-3 |
//! | (5) owner binding | `tks-engine` `match_endpoint` | a one-word alias binds only a row without an entity id | NM-0 (5), NM-3 |
//! | (6) G1 relational block (off) | `relational.rs` | short forms only when the registry's first-name count is 1 | G1P-5, NM-4 |
//!
//! [`key`] keeps `namesake::key_of`'s answers. PR-1's `name_key` differed only on a `Last, First` surface with an empty side
//! (`Smith,`: `smith` here, `""` there); no `stated_by` surface on the copies has that shape (measured on audits #4-#9, the holdout,
//! G1 and the live copies: 0 of 228-253 per copy), so the switch is behaviour-neutral.

/// The words of `t`: split on every non-alphanumeric character, lower case.
fn alpha(t: &str) -> Vec<String> {
    t.split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_lowercase)
        .collect()
}

/// The surface before an address in `<...>`, trimmed.
fn bare(surface: &str) -> &str {
    surface.split('<').next().unwrap_or("").trim()
}

/// The parts of a sender surface: (first name, surname, every word), lower case. `Last, First` is read as written by mail and chat
/// headers; an address in `<...>` is dropped; a one-word surface (a login) is its own first name and surname.
pub(crate) fn parts(surface: &str) -> (String, String, Vec<String>) {
    let b = bare(surface);
    if let Some((last, first)) = b.split_once(',') {
        let f = alpha(first);
        let l = alpha(last);
        let all: Vec<String> = f.iter().chain(l.iter()).cloned().collect();
        return (
            f.first().cloned().unwrap_or_default(),
            l.last().cloned().unwrap_or_default(),
            all,
        );
    }
    let all = alpha(b);
    (
        all.first().cloned().unwrap_or_default(),
        all.last().cloned().unwrap_or_default(),
        all,
    )
}

/// A name's `first last` key (lower case): `Last, First` and `First Last` are one key; a one-word surface is itself; a `Last,
/// First` with one side empty is the other side's word.
pub(crate) fn key(surface: &str) -> String {
    let b = bare(surface);
    let (f, l) = if let Some((last, first)) = b.split_once(',') {
        (alpha(first), alpha(last))
    } else {
        let a = alpha(b);
        if a.len() <= 1 {
            return a.join(" ");
        }
        (a[..1].to_vec(), a[a.len() - 1..].to_vec())
    };
    match (f.first(), l.last()) {
        (Some(f), Some(l)) => format!("{f} {l}"),
        (Some(x), None) | (None, Some(x)) => x.clone(),
        (None, None) => String::new(),
    }
}

/// Whether `a` (lower case) is the first name `b` or its short form: equal, or a prefix of 3 or more letters (`doug` of `douglas`).
pub(crate) fn short_form(a: &str, b: &str) -> bool {
    a == b || (a.chars().count() >= 3 && b.starts_with(a))
}

/// Whether a surface is a machine's: a digit, `-` or `_` before any `<...>` address. A sender-surface screen for name matching; the
/// block-author test of a linked document's automation lines is `xlink::machine_account`, which differs on purpose (one word, also
/// `:` / `/`; XP-M, debt5-fix D6F-8): `Jane Doe-Smith` is a machine here and a person there, `svc:pager` the other way round.
/// Measured on DEV (debt-pass6 XPM-2, the live copy's 1,184 documents): of 311 block authors both say machine for 33, only this one
/// for 6 (183 lines; among them 2 people with hyphenated surnames, who are screened out of name matching here), only
/// `machine_account` for 0; of 195 `From:` surfaces both for 3, only this one for 32, only `machine_account` for 0. So on DEV
/// `machine_account` is a subset of this test, and a merge either way changes answers.
pub(crate) fn is_machine(surface: &str) -> bool {
    surface
        .split('<')
        .next()
        .unwrap_or("")
        .chars()
        .any(|c| c.is_ascii_digit() || c == '_' || c == '-')
}
