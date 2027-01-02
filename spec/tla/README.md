# TLA+ specifications of the TotalRecall write and read protocols

These specs model the concurrency and ordering protocols of the daily ingest, the registry, document revisions, the work queue,
the read caches and the read-only database reader. Each module is small and is checked exhaustively by TLC on a bounded model.

Every spec puts its failures inside `Next` as nondeterministic actions: crashes at every step followed by restart or resume, lost,
duplicated and retried messages, timeouts and expired leases, concurrent and out-of-order actors, torn writes where the real system
can produce them, stale inputs, malformed or refused input, disk-full and IO errors, and people stepping in (manual undo, a
manual answer, a stopped worker, a restored backup). A spec with only a happy path proves little, so each property also has a
**mutant**: a config that turns off one guard of the protocol, and TLC shows the property failing (the property is not vacuous).

## Running

Requirements: a JDK 11 or later and `tla2tools.jar` from the TLA+ project's releases
(`https://github.com/tlaplus/tlaplus/releases`; RESULTS.md was produced with release v1.7.4, TLC 2.19,
sha256 `936a262061c914694dfd669a543be24573c45d5aa0ff20a8b96b23d01e050e88`).

```sh
export TLA2TOOLS=/path/to/tla2tools.jar      # required
export JAVA=/path/to/java                    # optional, default: java on PATH
./run_tlc.sh DailyRun.tla DailyRun.cfg       # one model, full TLC output
./run_tlc.sh --all                           # every model in models.tsv, one line each; exit 1 if any misses its expectation
./run_tlc.sh --all --only WalOpen            # the models of one module
```

`run_tlc.sh` runs TLC with `-workers 2` (`TLC_WORKERS`), caps the JVM at the same number of processors (garbage collector and
compiler threads included), runs it at the lowest CPU and IO priority when `nice` / `ionice` exist, stops a model after
`TLC_TIMEOUT` seconds (default 1800) and, with `TLC_MAX_LOAD` set, waits until the 1-minute load average is below it before it
starts a model. Logs go to `out/`. Deadlock checking is off (`-deadlock`): the models stop in terminal states on purpose.

### In CI

A CI job that has Java 11+ and the jar can run the base models (each guard on, all must pass; under 2 minutes in total) on every
change to `spec/tla/`, and the whole table nightly (every mutant must fail on its named property):

```sh
export TLA2TOOLS=/path/to/tla2tools.jar TLC_MAX_LOAD=16
for m in *.tla; do ./run_tlc.sh "$m" "${m%.tla}.cfg" || exit 1; done   # base models
./run_tlc.sh --all                                                     # nightly: every row of models.tsv
python3 tools/gen_cfgs.py && git diff --exit-code cfg models.tsv       # the generated configs are up to date
```

The mutant configs in `cfg/` and `models.tsv` are generated from `mutants.tsv` and the base config of each module:

```sh
python3 tools/gen_cfgs.py
```

`models.tsv` lists every model with its expectation: `ok` (TLC finds no error) or `violate:<Property>` (the config checks only
that property, and TLC must report it violated). Every module has a `v_deep` variant, a larger bound that must still pass: one
more disruption (DailyRun, WorkQueue, IncrementalIngest, PullWatermarks, UndoComposition), one more log line (Registry), one more
crash and scratch stem (RunStateFile: a claimed stem is never reused, so the model needs at least writers + crashes stems), one more
write (CacheCoherence), one more version and restore (WalOpen). For DailyRun and WorkQueue they check the safety properties only,
since TLC's liveness check of those state spaces is slow in a 1 GB heap.

## Files

| file | what |
|---|---|
| `<Module>.tla`, `<Module>.cfg` | the spec and its base model: every guard on, every property checked |
| `mutants.tsv` | one row per mutant or variant: the constants it changes, the one property it checks, the expectation |
| `cfg/<Module>_<name>.cfg` | the generated configs (`m_*` one guard off, `asis_*` a guard the current build still lacks (an open gap), `assume_*` an environment assumption dropped, `v_*` a variant that must still pass) |
| `models.tsv` | generated: every model and its expectation |
| `run_tlc.sh` | the runner |
| `tools/gen_cfgs.py` | the config generator |
| `RESULTS.md` | TLC's verdict, state counts and run times of every model (`python3 tools/results_md.py <run_tlc.sh --all output>`) |

## Naming of the constants

Each guard of a protocol is a `BOOLEAN` constant that is `TRUE` in the base config. Names say what the guard does
(`AtomicTakeover`, `CheckToken`, `PostValidate`, ...). An `asis_*` config sets a guard the way the current build behaves where
reading the code showed it differs from the safe design; its expected verdict is a violation. `asis_*` rows exist only while
that gap is open in the code: the base config (every guard `TRUE`) describes the build everywhere else. The change that closes
the gap also flips the row to `m_*` (same overrides, property and expectation; a name no other row of the module uses): rename it
in `mutants.tsv`, delete the old `cfg/` file, run `python3 tools/gen_cfgs.py`, and update every reference to the old name (this
README, `RESULTS.md`, the docs and the code comments that cite it). An `m_*` row then keeps the guard from being removed
unnoticed. A fixed defect's old `asis_*` name is mentioned only as history ("`asis_x` until WPnn").
An `assume_*` config drops an environment assumption the protocol relies on (a lock is
only stale when its holder is dead; a source lists an item within the overlap of its last activity; the fix rules are a fixed
point): it shows what the assumption buys.

Fairness: liveness properties are checked under the weak fairness (WF) of the protocol's own steps and, where noted, strong
fairness (SF) of time passing; disruptions (crashes, timeouts, people) are bounded by `MaxDisrupt` and are never fair, so a
liveness property means "once the disruptions stop, the protocol finishes".

---

## 1. DailyRun: the run lock, begin / steps / extract / finish, crash resume

Sessions (agent sessions) run the daily commands. `begin` picks the run (the open one is resumed, else a new id) and creates the
run lock file exclusively; a lock nobody touched for the takeover age is stale and the next `begin` removes it and resumes the
open run. Every step command checks the lock names its run and touches it; step writes hold the pull writer lock (released by
the kernel when the process dies). The extraction step leases a work item under the run's extractor id; a resumed session gets
that lease back at once (`reclaim_own`). `finish` closes the run and releases the lock.

Properties: `SingleSession` (at most one live session works on the run the lock names), `OneOpenRun`, `NoOrphanLock` (a begin
that failed leaves no lock), `NoWaitOnOwnLease`, `PullExclusive` (a manual pull and a daily step never write at once),
`PhaseMonotone` (a resume continues, never redoes), `EveryRunFinishes` (liveness; WF of every session's steps, of the aging of
a dead holder's lock, of the end of a manual pull and of the lapse of an orphaned lease).

Model: 2 sessions, 2 run ids, 3 steps (a write step, the extraction, finish), 2 disruptions.

| failure mode | action | property |
|---|---|---|
| crash at every step (begin, prep, step, extraction, submit) | `Crash`, then `Restart` and `Begin` (resume) | `EveryRunFinishes`, `PhaseMonotone`, `SingleSession` |
| two begins at once, one on a stale lock | `Begin`, `Try`, `Remove` interleaved | `SingleSession` (mutant `m_atomictakeover`, `asis_takeover` until WP12/D09: remove-then-create lets both take it; the build judges, removes and creates the lock under the guard `out/.daily.lock.guard`) |
| a begin that chose "new run" before another run opened | `Begin` before `PrepOk` of the other | `OneOpenRun` (mutant `m_choose`, `asis_choose` until WP12/D09: the choice must be made under the lock; the build scans the open runs and chooses under the guard) |
| backup / check fails (disk full), run id taken in the same second | `PrepFail` | `NoOrphanLock` (mutant `m_release`) |
| the run that was to be resumed finished meanwhile | `Try` with a finished run, `Refused` | `EveryRunFinishes` |
| the lock is not created exclusively | `Try` with `ExclusiveCreate` off | `SingleSession` (mutant `m_exclusive`) |
| a stale lock is never taken over | `Try` with `Takeover` off | `EveryRunFinishes` (mutant `m_takeover`) |
| a second run starts instead of resuming | `Begin` with `ResumeOpenRun` off | `OneOpenRun` (mutant `m_resume`) |
| a resume restarts the run's steps | `Try` with `ResumeKeepsPhase` off | `PhaseMonotone` (mutant `m_keepphase`) |
| lease of a crashed session still live | `Extract` after resume | `NoWaitOnOwnLease` (mutant `m_reclaimown`) |
| lease times out while the session works | `LeaseTimeout`, `Submit` refused, `Extract` again | `EveryRunFinishes` |
| a person aborts the run | `Abort` (lock released, run stays open) | `OneOpenRun`, `EveryRunFinishes` |
| a manual pull writes at the same time | `PullStart` / `PullEnd` | `PullExclusive` (mutant `m_pulllock`) |
| a live holder runs no command for the takeover age | `AgeLive` | `SingleSession` (`assume_longphase`: the takeover age must exceed the longest silent phase; since WP12/D11 the extraction commands touch the lock, so no phase of a live run is silent) |

`m_checklock` (no lock check in the step commands) is expected to pass: a takeover resumes the same run id, so a check that
compares run ids cannot fence a session whose lock was taken over; with the lock taken over only from a dead holder, the check is
defence in depth. A fencing token in the lock file (a per-begin nonce checked by every command) is what would make it decisive.

## 2. Registry: append-only log, undo by id, replay equals live

A decision is one unit of work: database writes, then its log line, then commit; an error restores the log's bytes and rolls the
database back; every open replays the log. Undo appends a `revert` line; replay skips reverted events. An undo is refused
(`UNDO_BLOCKED`) while a later live event reads or writes what the undone event wrote; a revert is never undone live. Events:
`set k v` (an alias or an answer), `copy k k2` (a merge or split: reads `k`, writes `k2`), `revert ids`.

Properties: `ReplayEqualsLive` (between units, after the open, the database equals a rebuild from the log), `CommittedLinesKept`
(every committed unit's line stays in the log, well formed).

Model: 2 keys, 2 values, up to 4 log lines, 2 disruptions.

| failure mode | action | property |
|---|---|---|
| crash after the database writes, before the log line | `Crash` with the unit at stage "db", `Open` | `ReplayEqualsLive` |
| crash after the log line, before commit | `Crash` at stage "logged", `Open` replays | `ReplayEqualsLive` (mutant `m_seed`: no replay on open) |
| crash in the middle of writing the line (torn last line) | `CrashTorn` | `CommittedLinesKept` (mutant `m_torntail`, `asis_torntail` until WP08/D04: the next append joins the fragment and its line is lost to replay; the build moves the fragment to a side file and truncates it off before appending) |
| disk full / IO error during the append | `IOError` | `ReplayEqualsLive` (mutant `m_rollback`: the log is not restored) |
| undo of an event a later one depends on | `Undo` | `ReplayEqualsLive` (mutants `m_orderguard`, `m_readsets`: the check must include what later events read) |
| a person undoes a revert (redo) | `Undo` of a revert line | `ReplayEqualsLive` (mutant `m_undorevert`) |
| decisions out of order with undo in between | any interleaving of `DecideSet`, `DecideCopy`, `Undo` | both |

One writer at a time is assumed (registry writers append inside a unit of work, which holds the database write lock; the shared
JSON-lines append also holds a file lock on the log for its repair and write).

## 3. IncrementalIngest: document revisions and the incremental apply

A put of a changed text makes revision N+1: read the manifest and the document row, write the revision archive, the manifest (the
commit point of the file side), the current-text file, then commit. Any error restores the files it wrote and rolls back; a crash
leaves files as they are and the next writable open heals a manifest ahead of the database from the archive. The same text is a
no-op. A document's extracted rows are replaced for the current revision in one transaction. A database reader sees one snapshot;
a catalogue reader shows a revision per document.

Properties: `OneRevisionRows` (a reader never sees half an apply), `CatalogConsistent` (the catalogue never shows a revision the
database has not committed), `FilesAgree` (with no put running and after the open: manifest, current file, archive and database
agree), `NoGhostRevision` (a put that answered "failed", and was not sent again, never becomes current later), `NoDuplicateRevision`.

Model: 2 documents, 2 writer processes, 3 put attempts, 2 disruptions.

| failure mode | action | property |
|---|---|---|
| crash at every step of a put | `Crash`, then `Open` (heal) | `FilesAgree` (mutants `m_heal`, `m_archorder`: the archive must exist before the manifest names it) |
| disk full on any file write | `IOError` (undo of the files) | `FilesAgree`, `NoGhostRevision` (mutants `m_fileundo`, `m_fileundo_ghost`) |
| two puts at once (same or different documents) | interleaved `Start`, `WriteMan`, `Commit` | `FilesAgree` (mutant `m_putlock`, `asis_putlock` until WP06/D05: the manifest is read-modify-written by each put; without a writer lock one put's entry is lost) |
| a revision row that exists already | `Commit` conflict, files restored | `FilesAgree` |
| a put sent again after its answer was lost | `Resend` | `NoDuplicateRevision` (mutant `m_sametext`) |
| a reader during a put | `CatRead` between `WriteMan` and `Commit` | `CatalogConsistent` (mutant `m_catalog`, `asis_catalog` until WP15/D12: a catalogue read from the manifest file shows the revision early; the build takes each document's revision from the database) |
| a reader during an apply | committed state between row updates | `OneRevisionRows` (mutant `m_onetx`) |

## 4. PullWatermarks: every item is taken, dropped or excluded; the mark moves

A run lists one source through its adapter (`tks-source/1`): the window starts `Overlap` before the mark; the adapter leaves out
excluded items and documents known unchanged, may cut its listing (`summary.truncated`) or fail (timeout, malformed output, a
refusal, another protocol version). The run takes out what an earlier run already decided with the same `last` (LV-3: decided
items filled the per-run limit, so the mark never moved), keeps the `Limit` oldest, and the agent takes or drops each. At finish
the mark moves when every candidate was decided: to the newest kept `last` when the run's limit cut the listing, to the newest
listed `last` when only the adapter cut it, else to the run's start; never backwards. Items get new activity.

Properties: `NoItemBehindMark` (an item the source shows and nobody handled is still inside the next window), `MarkMonotone`,
`AllHandled` (liveness: every item eventually handled for good; WF of the run's steps, SF of time passing), `OwnerWarned` (D47,
liveness: every automated item addressed to the owner with an instruction is eventually written, also one an older automation rule
dropped; the rule changes once, `RuleChange` under SF).

Model: 3 items (last 1, 1, 2), times 1..4, overlap 1, limit 2, adapter cap 1, 2 disruptions, item 1 an owner item;
`v_limit1` runs limit 1 with cap 2.

| failure mode | action | property |
|---|---|---|
| decided items fill the run's limit | `List` with `LV3` off (and the adapter not told what was decided) | `AllHandled` (mutant `m_lv3`: LV-3) |
| decided items fill the adapter's own cap | `List` with `AdapterSkipsDecided` off | `AllHandled` (mutant `m_adapterskip`, `asis_adapterskip` until PW-2: the adapter was given the written documents but not the dropped ones, so ties at the mark starved the rest; the run now writes every decided `<<key, last>>` to `decided-<source>.json` and passes it as `--decided`, which an adapter that caps its listing must honour before its cap (`spec/source-adapter.md`, the decided file)) |
| the adapter cuts its listing | `List`, `Finish` with `KeepAdapterTruncated` off | `NoItemBehindMark` (mutant `m_adaptertrunc`, `asis_adaptertrunc` until PW-1: a cut listing must not move the mark to the run start; the build keeps the adapter's `truncated` and bounds the mark by `listed_last`) |
| the agent stops with candidates undecided | `FinishEarly` | `NoItemBehindMark` (mutant `m_alllisted`, `asis_alllisted` until PW-3: the mark may move only when every listed candidate was decided) |
| adapter timeout, malformed line, refusal, version mismatch | `ListFails`, `FinishError` | `NoItemBehindMark` (mutant `m_errorkeeps`) |
| the run dies before finish | `Crash` | `AllHandled` |
| new activity on an item | `Activity` | `AllHandled`, `NoItemBehindMark` |
| a source shows items late | `ItemVisible <- LagVisible` | `NoItemBehindMark` (`assume_lag`: the overlap must cover the source's lag) |
| out-of-order visibility under the limit | `v_back`, `m_neverback` | `MarkMonotone` (mutant `m_neverback`) |
| an older rule dropped an owner item as automation, then the rule changed (D47) | `Decide` (`auto1`), `RuleChange`, `List` | `OwnerWarned` (mutant `m_reoffer`, `asis_reoffer` until D47: the old drop stays decided; mutant `m_reofferwindow`, `asis_reofferwindow` until D47: it is no longer decided but the mark passed it, so the window must open back to it; `v_noowner`: no owner item) |

`m_lv3_only` (LV-3 off while the adapter skips decided items) and `m_pastdecided` pass: once the adapter leaves decided items
out before its cap, the run-level filter and the "newest listed" mark are redundant in this model.

## 5. WorkQueue: leases and submissions; and RunStateFile: the run's state file

**WorkQueue.** One document has steps answered in order; the passes files are the truth. A worker leases the current step's item,
answers, and submits: check (the lease is live and the caller's, the item is leased, the step is current, the step token is
current), write the answer into the passes files, commit the accepted row. A lapsed lease returns its item to the pool
(attempts + 1, needs attention at the cap; a person requeues). A restarted worker gets its own live lease back. A person may
reopen a step (redo): its token changes, and the same work item goes back into the pool (`RedoRequeues`, D56) and is served
again (the item id has no redo generation); its earlier accepted row stays accepted until a new answer is accepted, which
supersedes it (`Supersede`, D34). A crash between write and commit is found again by the same lease's retry.

Properties: `AtMostOneAnswer` and `AtMostOneAccepted` (per step and token), `SingleAccepted` (at most one accepted row per step
that is not superseded, across redos), `KeepsOneAccepted` (a step once accepted keeps one such row: a redo without a new accepted
answer keeps the old one), `AcceptedFromLiveLease` (stale and cross-lease
submissions are refused), `NoStaleAnswer` (a reopened step is not answered under its old token), `AllAnswered` (liveness, WF of
the workers' steps, of the lapse of a dead worker's lease and of a person's requeue; or the bounded lease ids run out).

Model: 2 workers, 2 steps, 5 lease ids, 3 attempts, 2 disruptions, 1 redo.

| failure mode | action | property |
|---|---|---|
| a lease lapses while its worker is between check and write, another worker takes the step | `ExpireLive`, `NextItem`, `Check`, `Write` | `AtMostOneAnswer` (`m_nolock`, as-is before WP07: check..commit must hold one writer lock across processes; DY-1's class of lost update at the queue level; `m_nolock_accepted`: the same guard off breaks `AtMostOneAccepted` too, two rows accepted for one step and token) |
| a step is redone and answered again: the earlier accepted row of the same item stays accepted | `Redo`, `NextItem`, `Check`, `Write`, `Commit` | `SingleAccepted` (`m_supersede`, as-is before WP07: the new acceptance must supersede the item's earlier rows), `KeepsOneAccepted` |
| crash between write and commit, retry | `Crash`, `Restart`, `NextItem` (reclaim), `Check` (recovery) | `AtMostOneAccepted`, `AllAnswered` |
| a submission sent twice (lost answer) | `Resend` | `AtMostOneAccepted` |
| a submission with another worker's lease | `CrossLease` | `AcceptedFromLiveLease` (mutant `m_checklease`) |
| a submission after its lease lapsed | `ExpireLive`, `Check` | `AcceptedFromLiveLease` |
| a person reopens a step under a worker that holds the old token | `Redo` | `NoStaleAnswer` (mutant `m_checktoken`) |
| a malformed answer | `Check` (rejected in band, attempts + 1), needs attention, `Requeue` | `AllAnswered` |
| disk full writing the answer | `Write` (error branch) | `AtMostOneAnswer`, `AllAnswered` |
| a lapsed lease keeps its item | `Lapse` with `ExpireReturnsItem` off | `AllAnswered` (mutant `m_expirereturns`) |
| a redo reopens a step but leaves its work item `submitted` (the daily counts nothing pending and never offers the document) | `Redo` with `RedoRequeues` off | `AllAnswered` (mutant `m_redorequeues`, as-is before wp-d55/D56: `tks agent redo` must put the reopened steps' items back to pending; a second redo requeues an item a drain without a transport released to needs attention, as `Requeue`) |

`m_unique` (two live leases per item allowed) passes: under the writer lock the step check refuses the second submission; the
unique-lease rule saves duplicate work, it is not what keeps the answers single. `CheckLease`, `CheckToken` and `UniqueActiveLease`
off each keep `AtMostOneAccepted` (the QF-6 recovery accepts only when no row of the step and token exists); `SubmitUnderLock` is
its guard. `KeepsOneAccepted` has no guard constant: a row is superseded only inside the acceptance of a newer one (`Accept`), so no
one-guard mutant can break it (`Supersede` off supersedes nothing).

**RunStateFile.** Several commands of one run save the run's state file side by side (DY-1: parallel takes lost an update). A save
takes an exclusive lock, re-reads the file, merges its own changes since its base (three-way) and replaces the file by rename; a
take claims its scratch stem with an exclusive create.

Properties: `NoLostItem`, `NeverTorn`, `DistinctStems`, `AllSaved` (liveness, WF). Model: 2 writers, 4 stems, 2 crashes; `v_deep` 5 stems, 3 crashes.

| failure mode | action | property |
|---|---|---|
| two writers save at once | `ReadForSave` / `WriteSave` interleaved | `NoLostItem` (mutants `m_merge`, `m_lock`: DY-1) |
| crash while writing the file | `Crash` at "write" | `NeverTorn`, `AllSaved` (mutants `m_atomic`, `m_atomic_live`) |
| two takes pick the same scratch number | `Work` | `DistinctStems` (mutant `m_claim`) |
| a command run again after a crash | `Rerun` | `NoLostItem`, `AllSaved` |

## 6. CacheCoherence: derived caches after writes

A reader computes the validity key of a cache (the workspace, the content the cache reads, the change counters), answers from the
cache on a hit, else computes from the data and stores the value under the key it read first, only if the key still holds after
the computation. A no-op write (a seed that changes nothing) must not move the key.

Properties: `FreshAnswers` (an answer comes from the reader's own workspace and equals the data when the read started, or newer
data; never older, different data), `NoOpKeepsKey`.

Model: 2 workspaces, 2 contents, 3 writes, one reader process per workspace sharing one cache.

| failure mode | action | property |
|---|---|---|
| an in-place edit that keeps the row ids | `Write` with `KeyHasContent` and `KeyHasCounters` off | `FreshAnswers` (mutant `m_st1`, `asis_st1` until ST-1: a stale index after in-place edits; the index key now holds a digest of every indexed column and the change counters) |
| a memo shared by two workspaces in one process | `KeyHasWorkspace` off | `FreshAnswers` (mutant `m_mw1`, `asis_mw1` until MW-1: the read memos are now kept per workspace) |
| a write between the key read and the computation | `Compute` after `Write` | `FreshAnswers` (mutant `m_postcheck`; with counters in the key the post-check is redundant: `m_postcheck_only` passes) |
| a write and its undo during one computation (content back to the old value) | `Write`, `Write` around `Compute` | `FreshAnswers` (mutant `m_counters`: a content-only key needs the key and the data read in one snapshot, or a counter; until WP15/D13 the search index was kept under its content stamp, read in another snapshot than its rows, with no post-check: the constants of `m_postcheck`; the build now keeps an index only when its read key, change counters included, held from before its state was read to after the build) |
| a seed that changes nothing | `NoOpWrite` | `NoOpKeepsKey` (mutant `m_lv1`, `asis_lv1` until LV-1: a no-op seed invalidated every cache; the open now skips a seed when nothing it reads changed) |
| a reader dies before it stores; a person deletes the cache | `ReaderCrash`, `Clear` | `FreshAnswers` |

## 7. WalOpen: a long-lived read-only reader during a writer's run

The database has two pages; a writer creates the side files, commits into the WAL and checkpoints page by page, and removes the
side files when it closes; a person may restore a backup (a new file, possibly with the same size and time). The reader opens
`immutable` when no side file exists (no lock, no WAL, pages cached for good), else plain read-only (a consistent snapshot). Before
each statement outside a unit of work it reopens when its view is stale (RC3-8: an immutable reader mixed old and new pages
during a writer's run and reported a malformed database). `PostValidate`: an immutable statement is checked again after it ran
and a stale result is thrown away. `UnitOnRo`: a unit of work never runs on an immutable connection.

Properties: `NoTornRead`, `FreshRead` (a statement outside a unit sees what was committed when it started, in the file now at the
path), `UnitConsistent`.

Model: 2 pages, versions up to 3, one restore.

| failure mode | action | property |
|---|---|---|
| a writer starts after an immutable open | `WStart`, `WCheckpoint` during a statement | `NoTornRead` (mutant `m_rc38`, `asis_rc38` until RC3-8: no check at all; `m_postvalidate`, `asis_postvalidate` until WP06/D14: the check before the statement alone leaves the window in which a writer starts and checkpoints during the statement) |
| the same, freshness | as above | `FreshRead` (`m_postvalidate_fresh`, `asis_postvalidate_fresh` until WP06/D14) |
| a restore with the same size and time | `Restore` | `FreshRead` (mutant `m_inode`; `m_reopen`: a plain read-only connection keeps reading the replaced file without the check) |
| a unit of work across a writer's checkpoint | `UnitBegin`, statements, `WCheckpoint` | `UnitConsistent` (`m_unit`, `asis_unit` until WP06/D14) |

## 8. UndoComposition: multi-file undo of the daily's fixes

A run plans corrections from the rows' evidence, writes an undo file (the rows before) and applies; it repeats until the plan is
empty, at most `FixPasses` times. A plan drops corrections that change nothing (FR-2). A person undoes the run's files newest first;
the undone change is remembered with its evidence and later passes leave the row alone until the evidence changes (SG3-UNDO:
the next automatic pass re-closed what a person had undone). Other writers and new evidence come at any time.

Properties: `UndoRestores` (apply then undo gives back the rows before the run, when nobody else wrote them), `LaterWriteKept`
(an undo never throws away a later write by someone else), `PersonUndoSticks`, `Converges` (liveness: re-planning reaches an
empty plan; WF of the automatic steps), and (D43) `HideSurvivesReconcile` (after a reconcile, a hide the sidecar holds on the row's
current evidence is on the row) and `StaleHideDropped` (after a reconcile on new evidence, no hide decided on the old evidence).

Model: 2 rows, 2 evidence states, 3 passes per run, 3 disruptions.

| failure mode | action | property |
|---|---|---|
| two rules that cancel within one plan | `CancelRows`, `DropNoOp` off | `Converges` (mutant `m_fr2`, `asis_fr2` until FR-2: a plan now drops a correction that changes no stored value) |
| a rule that is not a fixed point | `Toggle` | `Converges` (`assume_fixpoint`) |
| undo files undone oldest first | `UndoStep` | `UndoRestores` (mutant `m_newestfirst`; needs two passes on one row: new evidence between passes) |
| crash between the undo file and the rows (or disk full writing the file) | `PassCrash` | `UndoRestores` (mutant `m_undofilefirst`) |
| the next automatic pass after a person's undo | `PassStart` after `PersonUndo` | `PersonUndoSticks` (mutant `m_sg3`, `asis_sg3` until D58: SG3-1 kept a person's undo only for the review rows `finish` closes, and `commitments fix undo` recorded nothing, so the next plan of the same documents (`tks daily postpass --run RUN`, or a later run's DP-5 plan) applied the same corrections again; an undo now marks each undone rule correction in the sidecar with the evidence it was planned on (the undo file's `planned_on`), and every plan (`ops::plan_opts`, used by `plan_scoped`, `fix plan` and the post-pass) leaves a marked correction out while the row's evidence is unchanged; an apply of it drops the mark) |
| a reconcile or a person writes a row between apply and undo | `OtherWrite` | `LaterWriteKept` (`m_undocheck`: an undo that restores blindly, the code before D06) |
| new evidence after an undo | `NewEvidence` | `PersonUndoSticks` (a new decision is allowed), `Converges` |
| a reconcile rewrites a hidden row (D43) | `Reconcile` after `HideApply` | `HideSurvivesReconcile` (mutant `m_reconcilehide`: `commitments apply` derives the flags again and the reapply put a fix's hide back only when no other column of the correction had moved; now the hide is kept while the evidence it was applied on, the sidecar's `applied_on`, is the row's evidence) |
| a reconcile after new evidence (D43) | `NewEvidence`, then `Reconcile` | `StaleHideDropped` (mutant `m_reconcilestale`: the reapply put the hide back on changed evidence too; now it comes off, so the plan weighs the row again) |

DP-5 (the fix step missing earlier restatements) is a question of which rows a plan covers, not of ordering; it is not modelled.

---

## Candidates considered and not specified

| candidate | why not |
|---|---|
| backup under the workspace lock | the database copy is a consistent snapshot; the file copies taken beside it can disagree with it exactly as a crash in the middle of a put does, which IncrementalIngest covers (`FilesAgree` after the heal on open) |
| per-channel marks of a chat source | the same mechanism as PullWatermarks, once per channel |
| idempotency-key replay | one transaction in one process; a retry after a rebuild executes again by design |
| the drain lock and `reclaim_own` | covered by DailyRun (`NoWaitOnOwnLease`) and WorkQueue (reclaim after restart) |
| automatic decisions and their replay | the same append-only log and order guard as Registry |
| DP-5 (rows a fix plan covers) | a selection rule, not a concurrency or ordering protocol |
