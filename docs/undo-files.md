# Undo files of the maintenance commands

The commands that rewrite stored rows in place take a mode: `--dry-run` (print what would change, write nothing) or
`--undo-file FILE` (apply, and write what it takes to put every row back). Exactly one of the two; both or neither is a usage
error (exit 2). Code: `rust/crates/tks-cli/src/undo_file.rs`.

| apply | undo |
|---|---|
| `tks --workspace DIR rebind-facts (--split ID \| --removal ID) --undo-file FILE` | `tks --workspace DIR rebind-facts undo FILE` |
| `tks --workspace DIR staged recheck (--id FACT_ID ... \| --all) --undo-file FILE` | `tks --workspace DIR staged recheck undo FILE` |
| `tks --workspace DIR restate apply (--plan FILE \| --docs ID,...) --undo-file FILE` | `tks --workspace DIR restate undo FILE` |
| `tks --workspace DIR commitments prune [--docs DOC ...] [--vanished] --undo-file FILE` | `tks --workspace DIR commitments prune --restore FILE` |
| `tks --workspace DIR precheck apply ...` (the run directory is the record) | `tks --workspace DIR precheck undo RUN [--restore]` |
| a daily post-pass run of commitment corrections (`<run dir>`) | `tks --workspace DIR commitments fix undo --run RUN` |

Rules:

* An existing `--undo-file` path is refused before anything is written; the file is written atomically (a temporary file in the
  same directory, then a rename), so re-running an apply line never replaces a real undo file. Use a new path per apply.
* The file starts with `kind`, `version`, `workspace` and `at`. `undo FILE` refuses a file of another kind, the saved output of a
  `--dry-run`, and a file written for another workspace (the ids are the same on a copy and on live). A file without `kind`
  (written before the header existed) is accepted.
* After an apply, one stderr line names the undo command.
* Several applies are undone newest first.
* A person's undo of commitment corrections sticks (D58): `commitments fix undo` marks each undone rule correction in the
  corrections sidecar with the evidence it was planned on, and no plan (`fix plan`, the daily's post-pass) plans it again until
  that evidence changes (the document is edited or revised, the row is re-extracted). `fix plan` counts what it left out;
  `fix apply --include-undone` (or `--plan FILE`) re-applies by hand and drops the marks.
* A commitment fix's hide survives a reconcile (D43): each corrected row's sidecar entry records the evidence it was applied on
  (`applied_on`), and `commitments apply` (the store write of every reconcile) puts the hide back while that evidence is
  unchanged, whatever other column the reconcile wrote; once the evidence changed, the hide comes off and the next fix plan
  weighs the row again. An undo of the apply restores the sidecar entry as before.
* Exit codes: 0 ok, 1 a refusal or a runtime error, 2 a usage error (an unknown flag is one).

`precheck undo RUN` drops the run's pre-fills and the judged marks of its items; with `--restore` each item's judged mark goes back
to what it was before the run. Registry decisions (`tks merge`, `tks split`, `tks alias_guard`) have their own `undo` subcommands.
