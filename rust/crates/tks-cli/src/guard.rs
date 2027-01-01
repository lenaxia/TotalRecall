//! CH-1 (tokfold2): every subcommand reads `-h` / `--help` as a request for its help and does nothing else, and a flag a
//! subcommand does not take is refused, naming the flags it takes (UA-1's rule for the CLI). Found on live: `tks backup --workspace X
//! --dest Y -h` made a real backup, because the backup parser looks up the flags it knows and ignores every other argument.
//!
//! [`guard`] runs before the dispatch of `main`. A subcommand whose own parser already answers `-h` with its help (the `api_cli`
//! commands, `serve`, `passes`, `restate`, ...) gets `-h` alone after its leading words, so that help wins over the other
//! arguments; one without (backup, check, mcp, clarify, ...) gets its usage line here. [`TABLE`] lists every subcommand the
//! dispatch of `main` knows (a class test reads `main.rs` and fails on a name missing from it).

/// The subcommands whose own parser prints their help for `-h` alone and refuses an unknown flag (the `api_cli` commands and the
/// launcher forms), and the `tks --workspace DIR NAME` ones.
const OWN: &str = "query search documents commitments asks entity entities timeline neighbours neighbors path export-graph history diff reindex api_cli serve passes passes_links alias_guard";
const WS_OWN: &str = "recall extract";
/// The Level-2 agent's commands (its parser refuses an unknown flag; its `--help` exits 2, so the help is shown here).
const AGENT: &str = "add review run next answer drain status agent";

/// The other subcommands of `main`'s dispatch, one per line: `name ws help flags subs`, `-` for none. `ws` is `w` for the
/// `tks --workspace DIR NAME` form; `help` is `own` (its parser's own help), `gen` (a usage line made of `flags`) or the key of a
/// [`usage`] text; `flags` (when the parser ignores the flags it does not know) and `subs` (the subcommands of its own parser:
/// `split apply -h` is that subcommand's help) are comma lists. Kept as text: a table of string slices costs a relocation per slice
/// in the shipped binary (R-2). A class test checks it names every subcommand of the dispatch.
const TABLE: &str = "\
ask - own as-of,object,doc,revision,clean-only,weak,history,json,compact,workspace,db,corpus -
registry_events - own - migrate,list
split - own - apply,undo,list
merge - own - apply,undo,list
clarify - clarify - -
statedump - statedump - -
retrieve - retrieve - -
mcp - mcp workspace,passes-config,clock-file,host-lock,tools,read-only,readonly,no-require-keys -
init - init - -
init w init - -
l1 - l1 - -
rebuild - gen workspace,built-at,again,corpus,out,replace,auto,strip-auto,responses-from,target,now -
daily - daily - -
pull - pull - -
check - gen workspace -
backup - gen workspace,dest,keep,verify,exclude,lock-timeout,no-lock,json -
verify - verify against-live,strict-live,json -
restore - restore target,json -
backups - gen dest,json -
commitments w own - prompts,apply,report,eval,check,fix,prune
restate w own docs,out,json,plan,undo-file plan,apply,undo
anchors w own - plan,apply,evidence,undo,list
precheck w own - prepare,apply,undo,runs,policy
rebind-facts w own - undo
staged w own - recheck
clarify w clarify - -
sections w sections - -
redact-secrets w redact dry-run -
prune w gen dry-run,json -
sources - removed - -
sources w removed - -
";

/// The usage lines of the [`TABLE`] keys: `key text`, one per line.
const USAGE: &str = "\
verify usage: tks verify BACKUP [--against-live DIR] [--strict-live] [--json]
restore usage: tks restore BACKUP --target DIR [--json]
statedump usage: tks statedump DB
retrieve usage: tks retrieve ask|query|documents|search|commitments|describe|serve ...
init usage: tks --workspace DIR init [--name NAME] [--seed seed.json] [--policies policies.json] [--owner ENTITY_ID]   (or: tks init DIR ...)
l1 usage: tks l1 serve (--root DIR [--create] | --db DB --corpus DIR) ...
daily usage: tks daily begin|candidates|take|drop|make|source|add|pending|finish|digest|abort|postpass ...
agent usage: tks agent [--config FILE] [--workspace DIR] add|review|run|next|answer|drain|status ...
pull usage: tks pull make-doc|state|known-ids|html-to-text|mcp-read|fetch ...
clarify usage: tks [--workspace DIR] clarify list [--all] | export FILE | apply FILE | queue|review|stats|auto|backlog ... -h
redact usage: tks --workspace DIR redact-secrets [--dry-run]
removed usage: tks [--workspace DIR] sources ... is removed (the lookup sources were removed, DECISIONS SP-2)";

/// The usage text of a [`TABLE`] key.
fn usage(key: &str) -> &'static str {
    match key {
        "mcp" => crate::mcp::USAGE,
        "sections" => crate::sections::USAGE,
        _ => USAGE
            .lines()
            .find_map(|l| l.strip_prefix(key)?.strip_prefix(' '))
            .unwrap_or_default(),
    }
}

/// The [`TABLE`] line of a subcommand: `[name, ws, help, flags, subs]`.
fn line(name: &str, ws: bool) -> Option<[&'static str; 5]> {
    let w = if ws { "w" } else { "-" };
    for (list, help) in [
        (if ws { WS_OWN } else { OWN }, "own"),
        (if ws { "" } else { AGENT }, "agent"),
    ] {
        if let Some(n) = list.split(' ').find(|x| *x == name) {
            return Some([n, w, help, "-", "-"]);
        }
    }
    TABLE.lines().find_map(|l| {
        let mut f = l.split(' ');
        let x = [f.next()?, f.next()?, f.next()?, f.next()?, f.next()?];
        (x[0] == name && x[1] == w).then_some(x)
    })
}

/// One [`TABLE`] entry (the class tests walk them).
#[cfg(test)]
#[derive(Debug)]
pub struct Sub {
    pub name: &'static str,
    pub ws: bool,
    pub help: &'static str,
}

/// Every subcommand of [`OWN`], [`WS_OWN`], [`AGENT`] and [`TABLE`].
#[cfg(test)]
#[must_use]
pub fn subcommands() -> Vec<Sub> {
    let mut out: Vec<Sub> = Vec::new();
    for (list, ws, help) in [
        (OWN, false, "own"),
        (WS_OWN, true, "own"),
        (AGENT, false, "agent"),
    ] {
        out.extend(list.split(' ').map(|name| Sub { name, ws, help }));
    }
    out.extend(TABLE.lines().filter_map(|l| {
        let f: Vec<&'static str> = l.split(' ').collect();
        (f.len() == 5).then(|| Sub {
            name: f[0],
            ws: f[1] == "w",
            help: f[2],
        })
    }));
    out
}

/// What `main` does after [`guard`].
#[derive(Debug, PartialEq, Eq)]
pub enum Action {
    /// dispatch the arguments as they are
    Go,
    /// dispatch the arguments before this position, the one at the second position if any (the subcommand's own subcommand word),
    /// and `-h`
    Help(usize, Option<usize>),
    /// done: help printed (0) or a flag refused (2)
    Exit(u8),
}

/// The clarify commands whose parser takes `-h` and refuses an unknown flag (the reference's argparse).
const CLARIFY_PARSED: &str = "queue review undo stats auto auto-review auto-log backlog rerun rerun-undo";
/// The flags of clarify's legacy commands.
const CLARIFY_LEGACY: &str = "db,sources,sources-workdir,all";
/// `tks retrieve SUB`: its commands.
const RETRIEVE_SUBS: &str = "ask query documents search commitments describe serve";

/// `a,b` as `--a --b`.
fn dashed(flags: &str) -> String {
    format!("--{}", flags.replace(',', " --"))
}

fn has(list: &str, sep: char, w: &str) -> bool {
    list.split(sep).any(|x| x == w)
}

/// Is this a clarify command of the legacy parser (`list`, `resolve`, `requeue`, `retype`, `export FILE`, `apply FILE.json`), which
/// ignores the flags it does not know? An unknown command prints the queue's help and does nothing, as the reference does.
#[inline(never)]
fn clarify_legacy(rest: &[String]) -> bool {
    // clarify reads its command after taking out the global flags and their values (`--db DB`)
    let (mut cmd, mut file): (Option<&str>, Option<&str>) = (None, None);
    let mut i = 0;
    while i < rest.len() {
        let a = rest[i].as_str();
        if has("--db --sources --sources-workdir", ' ', a) {
            i += 2;
            continue;
        }
        i += 1;
        if cmd.is_none() {
            cmd = Some(a);
        } else {
            file = Some(a).filter(|f| !f.starts_with('-'));
            break;
        }
    }
    match cmd {
        Some("list" | "resolve" | "requeue" | "retype") | None => true,
        // a flag where the command stands: the reference prints the help after opening the store; refused here instead
        Some(c) if c.starts_with('-') => true,
        Some("export") => file.is_some(),
        Some("apply") => file.is_some_and(|f| f.as_bytes().ends_with(b".json")),
        _ => false,
    }
}

/// CH-1: help for `-h` / `--help` anywhere among a subcommand's arguments, a refusal for a flag it does not take.
#[must_use]
#[inline(never)]
pub fn guard(args: &[String]) -> Action {
    let ws = args.first().map(String::as_str) == Some("--workspace");
    let from = if ws { 3 } else { 1 };
    let Some(name) = args.get(from - 1) else {
        return Action::Go;
    };
    // `tks --workspace DIR search ...`: the api_cli commands
    let Some([_, _, help, flags, subs]) =
        line(name, ws).or_else(|| line(name, false).filter(|x| ws && x[2] == "own"))
    else {
        return Action::Go;
    };
    let rest = &args[from..];
    if rest.iter().any(|a| a == "-h" || a == "--help") {
        let first = rest.iter().position(|a| !a.starts_with('-'));
        let keep = if help == "own" {
            rest.first().is_some_and(|w| has(subs, ',', w)).then_some(from)
        } else if help == "clarify" && first.is_some_and(|i| has(CLARIFY_PARSED, ' ', &rest[i])) {
            // clarify's argparse commands keep their own help
            first.map(|i| from + i)
        } else {
            if help == "gen" {
                println!("usage: tks {name} {}", dashed(flags));
            } else {
                println!("{}", usage(help));
            }
            return Action::Exit(0);
        };
        return Action::Help(from, keep);
    }
    // `tks retrieve SUB`: an unknown SUB is refused before the store is opened
    if help == "retrieve" && !rest.first().is_some_and(|c| has(RETRIEVE_SUBS, ' ', c)) {
        eprintln!("{}", usage("retrieve"));
        return Action::Exit(2);
    }
    let flags = if help == "clarify" {
        if clarify_legacy(rest) { CLARIFY_LEGACY } else { "-" }
    } else {
        flags
    };
    if flags != "-" {
        for a in rest {
            let Some(body) = a.strip_prefix("--") else {
                continue;
            };
            let f = body.split_once('=').map_or(body, |(k, _)| k);
            if !f.is_empty() && !has(flags, ',', f) {
                eprintln!("tks {name}: unknown flag --{f}; it takes {}", dashed(flags));
                return Action::Exit(2);
            }
        }
    }
    Action::Go
}

/// [`Action::Help`] applied: the arguments before `from`, the word at `keep`, `-h`.
fn help_args(args: &mut Vec<String>, from: usize, keep: Option<usize>) {
    let word = keep.map(|i| std::mem::take(&mut args[i]));
    args.truncate(from);
    args.extend(word);
    args.push("-h".into());
}

/// The arguments of the process after [`guard`]: the help printed or a flag refused ends the process here (stdout is flushed).
#[must_use]
#[inline(never)]
pub fn args() -> Vec<String> {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    match guard(&args) {
        Action::Go => args,
        Action::Help(from, keep) => {
            help_args(&mut args, from, keep);
            args
        }
        Action::Exit(c) => {
            let _ = std::io::Write::flush(&mut std::io::stdout());
            std::process::exit(i32::from(c))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn a(s: &[&str]) -> Vec<String> {
        s.iter().map(|x| (*x).to_string()).collect()
    }

    /// The arguments a help request is dispatched with.
    fn rewritten(s: &[&str]) -> Vec<String> {
        let mut v = a(s);
        let Action::Help(from, keep) = guard(&v) else {
            panic!("{s:?}: no help")
        };
        help_args(&mut v, from, keep);
        v
    }

    #[test]
    fn every_table_entry_has_a_help() {
        let all = subcommands();
        assert_eq!(
            all.len(),
            TABLE.lines().count()
                + OWN.split(' ').count()
                + WS_OWN.split(' ').count()
                + AGENT.split(' ').count()
        );
        for sub in &all {
            assert!(
                matches!(sub.help, "own" | "gen") || usage(sub.help).starts_with("usage: tks"),
                "{sub:?}"
            );
            assert!(line(sub.name, sub.ws).is_some(), "{sub:?}");
        }
    }

    #[test]
    fn help_wins_over_every_other_argument() {
        assert_eq!(
            guard(&a(&["backup", "--workspace", "w", "--dest", "d", "-h"])),
            Action::Exit(0)
        );
        assert_eq!(guard(&a(&["check", "--help"])), Action::Exit(0));
        assert_eq!(
            rewritten(&["search", "--workspace", "w", "foo", "-h"]),
            a(&["search", "-h"])
        );
        assert_eq!(
            rewritten(&["--workspace", "w", "recall", "why", "--limit", "3", "--help"]),
            a(&["--workspace", "w", "recall", "-h"])
        );
        assert_eq!(
            rewritten(&["split", "apply", "--workspace", "w", "-h"]),
            a(&["split", "apply", "-h"])
        );
        assert_eq!(
            rewritten(&["--workspace", "w", "clarify", "queue", "--x", "-h"]),
            a(&["--workspace", "w", "clarify", "queue", "-h"])
        );
    }

    #[test]
    fn unknown_flags_are_refused_known_ones_pass() {
        assert_eq!(
            guard(&a(&["backup", "--workspace", "w", "--dest", "d", "--keeep", "3"])),
            Action::Exit(2)
        );
        assert_eq!(
            guard(&a(&["backup", "--workspace", "w", "--dest", "d", "--keep", "3"])),
            Action::Go
        );
        assert_eq!(
            guard(&a(&["mcp", "--workspace", "w", "--read-only", "--tools=full"])),
            Action::Go
        );
        assert_eq!(
            guard(&a(&["mcp", "--workspace", "w", "--debug"])),
            Action::Exit(2)
        );
        assert_eq!(guard(&a(&["clarify", "list", "--all"])), Action::Go);
        assert_eq!(guard(&a(&["clarify", "list", "--bogus"])), Action::Exit(2));
        assert_eq!(guard(&a(&["clarify", "queue", "--bogus"])), Action::Go);
        assert_eq!(guard(&a(&["clarify", "pack", "--n", "3"])), Action::Go);
        assert_eq!(guard(&a(&["clarify", "export", "--bogus"])), Action::Go);
        assert_eq!(
            guard(&a(&["clarify", "export", "f.json", "--bogus"])),
            Action::Exit(2)
        );
        assert_eq!(guard(&a(&["statedump", "x.db"])), Action::Go);
    }
}
