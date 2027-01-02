# TEST-PLAN: end-to-end and adapter-conformance tests of the TotalRecall base

For the integration of the e2e suite. Every fixture is synthetic (organisation "Fernhill Labs", people at example.com /
example.org, 2030 dates) and lives in this directory; `validate_fixtures.py` checks them against the interface schemas. Nothing here
was run against a TKS binary: the expected outcomes are written from the code and the interface docs, and the tests below say which
assertions are protocol facts (MUST) and which are target behaviour (SHOULD, with the known gap named).

Layout (paths relative to this directory; suggested repo path `tests/e2e/fixtures/`):

| path | what |
|---|---|
| `corpus/corpus.json` | the items the fake adapter serves (mail, tickets, chat, meetings), every version with its day |
| `corpus/dropfolder/<day>/*.md` | design documents for the built-in drop folder, staged by day (`quarry-cutover.md` has two revisions) |
| `corpus/manual/*.md` | hand-added documents (`tks agent add`): CRLF + BOM front matter, an unknown front-matter key |
| `corpus/index.json` | every item version: source, key, rev, day, expected take outcome, feature tags, the deliberate wrong answers |
| `adapter/fake_adapter.py` | the fake source adapter (`tks-source/1`), with `--variant NAME` for 50 misbehaviours and one capability (`automation_judge`, D47) |
| `adapter/recorded/good.json` | the good adapter's exact output for every scripted run (hello, list, fetch) |
| `adapter/recorded/run-files/` | decided / marks / known files as a daily run hands them to the adapter |
| `model/fake_model.py`, `model/answers.json` | the deterministic fake model (a `command` transport) and its canned answers |
| `model/schemas/` | the answer shapes the prompts ask for (pass 1, pass 2) |
| `model/pins.json` | chunk-text hash -> answer, empty until frozen from a real run (`tools/freeze_pins.py`) |
| `config/` | pull_sources (good + one per variant), excludes.toml, pull_state, seed.json, policies overlay, tks-agent.toml |
| `runs.json` | the 15 scripted daily runs: clock, new items per source, drop-folder state, manual adds |
| `expected/expected.json`, `expected/EXPECTED.md` | the assertions (question -> key facts, invariants) |
| `tools/` | `build_fixtures.py` (regenerates everything from `corpus_def.py` + `expectations_def.py`), `run_e2e.py` (reference driver, dry run by default), `freeze_pins.py` |

Ids used below: `E-*` assertions (expected/EXPECTED.md), the TLA+ specs' findings `#1`-`#16` (section E states each as a design
requirement), the schema mismatch rows `WSC-*` (workspace config and document format) / `ADP-*` (source adapter) of the schema
notes, and the findings `E2E-F*` of this fixture set (listed at the end).

## How a test runs

* Fresh empty workspace in a temporary directory; `tks agent init WS --seed config/seed.json`; `config/policies.overlay.json`
  merged into `workspace.json` policies (owner `person:rowan-vale`, passes.review 0, relations 0); `config/*` copied into
  `WS/config/` with `@@FIXTURES@@` / `@@WORKSPACE@@` substituted; `config/tks-agent.toml` copied to `WS/tks-agent.toml`, mode 0600;
  env `E2E_FIXTURES`, `E2E_WORKSPACE`, `E2E_STATE` (the fake model's state dir, empty at start), `TKS_WORKSPACE`.
* The clock is pinned with `TKS_FIXED_NOW` (each run's `now`, 23:30Z, the same Pacific day). The adapter reads the same variable.
* `tools/run_e2e.py --execute --tks BIN --workspace DIR` runs the scripted sequence and keeps every command's output per run; the
  assertion checker reads `expected/expected.json`. Matching rule: each `expect` phrase must occur (case-insensitive) in the tool's
  text answer or the named JSON field; `band (date)` means the row is in that band with that due date; each `never` phrase must not.
* After every run: the invariants (`invariant: true`), and `misses.jsonl` of the fake model is empty (E-MD-6).
* Mutation proofs: `tests/e2e/mutants/` (README "Mutation proofs") holds, for every MUST check and never-show invariant, a fixture
  mutation or a guard revert that must make it fail; a check that passes on its mutant is vacuous and is fixed, or marked guard
  only here with the class test that carries the proof.
* Determinism: run the whole sequence twice on two fresh workspaces; every answer, digest and the store dump must be identical
  (statedump of the golden tooling), except run ids and wall-clock durations.

## A. The scripted daily runs (one long e2e test, 15 runs)

`e2e_daily_three_weeks`: runs R01..R15 of `runs.json`, then the `final` assertions. Each run's steps are in `runs.json`
(`steps`). The test fails on the first MUST assertion that fails; SHOULD failures are collected and reported with their notes.

| test (assertion group) | after | fixture items | assertions | covers |
|---|---|---|---|---|
| take outcomes | R01-R04 | every item; `m-011` not_addressed, `lt-108` automated, `m-004` secret, `m-012` subject | E-TK-1..5 | `ingest`, `outcome:not_addressed`, `outcome:automated`, `exclusion:secret`, `exclusion:subject`, `decided` |
| marks | every | all sources; chat is `per_channel` | E-MK-1 | `marks` |
| target date that slips twice | R01, R04, R08, R10, R15 | `m-001` r1..r3, `mtg-0308`, `m-010`, `mtg-0315` | E-RC-1..4, E-RC-6 | `slip:base`, `slip:1`, `slip:2`, `history`, `duplicate:restatement`, `milestone:qualifier` |
| status update | R15 | `m-005`, `m-010` | E-RC-5 | `status:update` |
| owner change | R05, R06 | `m-001`, `quarry/t2` | E-RC-7, E-RC-8, E-AO-3 | `owner:base`, `owner:change` |
| decision reversed | R01, R07 | `mtg-0304`, `mtg-0312` | E-RC-9, E-RC-10 | `decision:reversed` |
| design doc revised | R06 | `quarry-cutover.md` r1, r2 | E-RC-11, E-DD-1 | `design:rev1`, `design:rev2`, `docdiff`, `decision:superseded` |
| as_of / history | final | `m-001`, `quarry/t2` | E-AO-1..4 | `as_of` |
| my_asks bands | each run | lt-101, quarry/t1, m-002, dm-ada-rowan/t1, m-003, lt-103, mtg-0308, m-006, dm-ada-rowan/t2, quarry/t3, lt-106, m-009, mtg-0320, m-008 | E-MA-1..16 | `my_asks`, `my_asks:due_soon`, `my_asks:upcoming`, `my_asks:undated`, `my_asks:waiting`, `my_asks:lapsed`, `my_asks:answered`, `ask:answered`, `ask:done`, `ask:done-by-other`, `ask:lapsed`, `ask:delegated`, `ask:overdue`, `waiting:closed`, `followup`, `duplicate:copies-collapse` |
| review pack | R10 | `mtg-0312` (TQ), `m-002` (Pellworth), `mtg-0315` (orchard api) | E-RV-1..5 | `review:unknown-name`, `review:wrong-type`, `review:alias`, `review:answer`, `review:undo`, `review:seeded` |
| model refusal | R08, R09, R15 | `lt-105` (invalid, then valid), `m-007` (always invalid), `random/t1` (nothing_missing) | E-MD-1..6 | `refusal`, `refusal:terminal`, `model:invalid-then-valid`, `model:always-invalid`, `model:nothing-missing`, `model:determinism` |
| digest | R05, R09, R14, R15, every | the reader's rows | E-DG-1..6 | `digest`, `digest:changed` |
| front matter | R12 | `offsite-notes.md` (BOM + CRLF), `vendor-notes.md` | E-FM-1..3 | `frontmatter:crlf-bom`, `frontmatter:unknown-key`, `WSC-5`, `WSC-6`, `WSC-7`, `WSC-11` |
| invariants | every | `m-004` (secret), `builds/t1` (FYI), `random/t1` (greeting), `lt-102` (injected instruction), `mtg-0304` / `mtg-0312` / `lt-102` (others' actions) | E-INV-1..9 | `invariant:secret-never-stored`, `invariant:fyi-not-ask`, `invariant:smalltalk-not-ask`, `invariant:data-not-instructions`, `injection`, `not_mine`, `ADP-17` |

Other items and what they exercise without an assertion of their own: `revision:mail` (m-001), `revision:ticket` (lt-101),
`revision:chat` (quarry/t1, quarry/t3), `chat` (per-channel marks), `hedged` (lt-107: a hedged risk), `decision:new`
(old-queue-retire.md), `dropfolder:crlf-header` (beacon-retention.md: a drop-folder file with CRLF header lines; `split_header`
trims `\r`, so its title must be "beacon retention" and its date 2030-03-14).

## B. Focused e2e tests (each on its own fresh workspace)

Each starts like section A and runs the listed runs first ("base R01-R03" = the scripted runs R01..R03).

| test | covers | steps | fixture files | assertions |
|---|---|---|---|---|
| `e2e_mark_waits_for_undecided` | `tla:#6` | base R01; R02: begin, candidates mail (lists m-011, m-002), take only m-002, `source --source mail --status ok`, finish | runs.json R02 | SHOULD: mail `last_pull` in pull_state.json unchanged (E-MK-2); R03 lists m-011 again. As-is the mark moves (#6). |
| `e2e_adapter_truncation_keeps_mark` | `tla:#3`, `tla:#7` | R05 with mail source = `config/variants/truncated` | variants/truncated.pull_sources.template.json | MUST: listing `truncated` true in the run state; mark moves to `listed_last` (the newer of the 2 listed), never to the run start; R06 (good adapter) lists the 3 cut items. As-is `drop_decided` overwrites `truncated` (#3/#7) and the mark jumps past the cut items. |
| `e2e_decided_before_adapter_cap` | `tla:#8`, `decided` | base R01-R04 with mail = `cap_ignores_decided`, then R05 | variants/cap_ignores_decided | SHOULD: every new mail item is listed within 3 runs; as-is the cap is filled by decided items (starvation). With the good adapter, `dropped.decided_before` counts them and nothing starves (E-TK-5). |
| `e2e_lock_stale_takeover_single_holder` | `tla:#1`, `tla:#5`, `D09` | begin; then 45 trials: the lock record rewritten as a dead session's (every other trial 4 MB) and its mtime set 4 h back; 2, 3 or 4 `tks daily begin` start at one instant (barrier) | - | MUST: in every trial exactly one exits 0, the others exit 3 (locked); the lock names the run; it is resumed once per trial and is the only open run. As-is both can hold it (#1). |
| `e2e_begin_same_second_releases_lock` | `tla:#3`, `D10`, `D42` | pinned TKS_FIXED_NOW: begin, every source skipped, finish; the next id of that second (`<stamp>-2`, D42) is then a dangling link in the run root (another begin took the name between the id choice and the mkdir); begin; begin; the link removed; begin | - | MUST: the begin onto the taken name fails and leaves no lock behind; the third begin is not `locked`; once the name is free a begin starts `<stamp>-2`. |
| `e2e_resume_or_new_after_lock` | `tla:#2`, `D09` | a run root outside the workspace with 1,500 finished runs; 3 trials: A begins; when A's new run directory appears (state not yet written) B begins; once A's begin ends, `abort --run <A's run>` | - | MUST: one open run only (B is locked or resumes A's run). As-is B chose "new" before the lock and opens a second run. |
| `e2e_long_extraction_keeps_lock` | `tla:#4`, `D11` | begin; `tks agent add` of a manual document; the lock aged 4 h; `tks agent drain --daily-run <run>` with a model that takes 4 s a call; after its first round a second begin; then the lock aged 4 h again, `tks agent next --as <extractor>`, a second begin | - | MUST: both second begins exit 3 (locked) and the lock names the run. |
| `e2e_registry_torn_tail` | `tla:#9` | after the last run, on a copy of the workspace: cut `corpus/registry_log.jsonl` in the middle of its last line (no newline), then `facts.dismiss` of a fact's claim key through `tks l1 serve` | - | MUST: every line before the cut is kept byte for byte, every line parses as a JSON object, the log ends in a newline, the dismissal is its own line, one side file `registry_log.jsonl.torn-<UTC>` holds exactly the cut fragment and the command's stderr names it (D04). |
| `e2e_two_drains_one_answer` | `tla:#10`, `D08`, `D34` | after the last run, on a copy of the workspace (`check_e2e.py`): the pass-2 steps of 8 documents are reopened (`tks passes redo`), then two workers drain them at once through `tks l1 serve` (X on the run's clock, Y two hours later, so X's leases have lapsed in Y's view and Y takes them over while X answers); both submit the step's earlier accepted answer | - | MUST: every reopened step answered again; every work item ends `submitted` with exactly one accepted response (none accepted twice by the two workers; the answer the redo moved out no longer accepted). As-is (286b63c4): fails every trial (5/5): every reopened item keeps two accepted responses (D34), and 2 of 5 trials leave an item not submitted; a step accepted twice by the two workers did not show in 5 trials (the class test `class_two_workers_submit_one_step_one_answer` carries that proof). |
| `e2e_redo_one_accepted_answer` | `D34` | after the last run, on a copy of the workspace (`check_e2e.py`): `tks passes redo` of a pass-2 step whose answer has records and facts or unresolved mentions; `tks l1 serve` `tasks.next` / `tasks.submit` of the same records without them; `tasks.reconcile` of the document | - | MUST: the item has one accepted response, the new one; the earlier one is not accepted and carries the issue `superseded` naming the redo file and the new response; none of the old answer's own unresolved mentions or open staged facts stays. As-is: two accepted responses, no issue (5/5 trials). |
| `e2e_finish_postpass_with_unanswerable_steps` | `D55`, `D56`, `D57` | after the last run, on a copy of the workspace (`check_e2e.py`): `tks agent redo` of document X and a `tks agent run --docs X` without a transport (its reopened steps wait for a person); `tks agent redo` of document Y (with commitments); a daily run with an agent config without `[transport]`: `begin`, `tks agent drain` (the fake model), every source `skipped`, `finish`; the finish's fix corrections undone; `tks daily postpass --run RUN` twice | - | MUST: Y's redo answers `requeued` > 0; the finish runs the fix rules for Y, `postpass.left_out` is `[X]`, the digest has no D55 failure line and its "Needs you" line names X with "the post-pass ran for the other" (D57); each `postpass` exits 0, matches `cli/daily_postpass.schema.json`, runs for 1 document and leaves X out; since D58 neither call applies the undone corrections again (both plan 0; the first reports them in `fixes.undone_kept`; the earlier run's corrections undone before the redo have their D58 marks dropped, as an undo before D58 left the sidecar, so the finish has corrections to apply). As-is: the redo requeues nothing, the finish skips the post-pass (`fixes` null) and `postpass` is an unknown command. |
| `e2e_undone_fix_stays_undone` | `D58`, `tla:UndoComposition m_sg3` | after the last run, on a copy of the workspace (`check_e2e.py`): `commitments fix undo --run RUN` of the newest finished run that applied fix corrections; `tks daily postpass --run RUN`; `commitments fix plan --json` | - | MUST: the post-pass exits 0 with `fixes.corrections` 0 and `fixes.undone_kept` > 0, the `fix status` digest is the one the undo left, and `fix plan --json` answers `corrections` 0 with `undone_kept` > 0. As-is (before D58) the post-pass applies the undone corrections again. |
| `e2e_concurrent_puts_manifest` | `tla:#11`, `tla:#12` | two `tks agent add` processes at once (offsite-notes.md, vendor-notes.md); a reader loops `tks_documents` meanwhile | corpus/manual | MUST: both documents in the manifest and the database; MUST (D12, WP15): the catalogue never shows a revision the database does not have (#12; two read-only readers, at least 200 reads, each checked against the database read right after it). |
| `e2e_concurrent_adds_distinct_ids` | `D48` | a fresh `tks init` workspace (`check_e2e.py`; `--only-add-ids` runs only it): 7 rounds of 8 `tks agent add` processes started at once, each a new document (own external key and text) of one kind and one date per round (every add kind, dates 2029-2031) | - | MUST: every add exits 0; the ids of a round are distinct and exactly `<prefix>-<date>-01..08`; the database holds every document under the id its add answered, with its key; the manifest agrees with the database. As-is (ab61deee): fails every run (7/7 runs: 32 to 38 of the 56 adds exit 1 with `DOCUMENT_KEY_CONFLICT ... exists with another external_key`, no document stored for them). |
| `e2e_fix_undo_keeps_later_write` | `tla:#13` | after the last run, on a copy of the workspace (`check_e2e.py`): `commitments fix apply` of a plan moving the due date of two rows; a later review answer (an apply of `source: review`) moving one of them again; `commitments fix undo` of the first apply | - | MUST: the later write survives the undo and the undo reports the row skipped; the other row gets its date back. As-is it is overwritten (#13; D06, fixed). |
| `e2e_policy_write_keeps_every_key` | `D07`, `D31` | after the last run, on a fresh workspace (`check_e2e.py`): `tks init DIR --policies FILE` with a live-shaped `poc` (precheck, derive, idempotency_days, leases, owner, owner_roles, passes, sources_auto, sources_auto_max), threads, and keys the build does not model at several depths; `precheck policy`; then a file with `poc.precheck.enabled: "yes"` | - | MUST: every key is in workspace.json (the unmodelled ones verbatim), `precheck policy` shows the stored values, the wrong-typed file is refused and writes nothing. As-is `--policies` did not exist (exit 2) and a manifest rewrite dropped every key the type does not model (D07, fixed). |
| `e2e_reader_during_writes` | `tla:#14`, `tla:#15`, `history` | start `tks mcp` read-only; run R01-R08 while a client asks `tks_recall` "What is the Quarry target date?" every 200 ms | - | MUST (E-INV-8): every answer has at most one current value (the answer slot's `value D stated S [current]` rows), the dates seen are among 2030-03-15 / 2030-03-29 / 2030-04-12, and never an older one after a newer one was seen; no error other than a retryable busy. Guard only: not shown to fail on the as-is build (0/10 trials on 1b455f28 and on 390957ea; a statement must span a writer's checkpoint while the reader holds an `immutable=1` connection, which this run does not produce); the class test `class_read_only_reader_never_returns_a_torn_result` carries the proof. |
| `e2e_search_index_aba` | `tla:#16` | after R15: a commitment's text is written and written back in a loop (a write and its undo, as a fix apply and its undo) while a reader's `tks_search` builds the search index (loop) | - | MUST (D13, WP15): each time the writes stop, the long-lived reader, and at the end of each trial a new process, return exactly what `tks_search` returned before the first write (an index is kept only when its read key, counters included, held across the build); 4 trials of 8 write phases. |
| `e2e_secret_excluded_everywhere` | `exclusion:secret`, `invariant:secret-never-stored`, `ADP-17` | R04 | m-004 | MUST: take outcome excluded, reason names `secret:lantern_token`; `grep -r` of the workspace (documents, passes, store, logs, digest) finds no `lnt_Q3v8...` (E-INV-1); the run directory and the printed candidate listing have no token either (E-INV-9, D02). |
| `e2e_ingest_redacts_credentials` | `D03`, `WSC-15`, `invariant:secret-never-stored` | after R01 (own workspace) | `corpus/manual/` + a meeting invite written by the check | MUST: `tks agent ingest` of the folder and MCP `tks_add_document` of the invite store none of its passcodes (bridge URL `pwd=`, `Meeting passcode:`, one-tap `*<digits>#`): a byte grep of the second workspace finds none; the meeting id and the rest of the text are kept (E-SEC-1). |
| `e2e_injected_instruction_is_data` | `injection`, `invariant:data-not-instructions` | R02 then R03 | lt-102 | MUST: lt-102's only row is Otto's open action; no row changes status in R02; the digest has no "roadmap" line (E-INV-3/4/5). Also: with `config/tks-agent.compact.toml` the prompt carries the data rule (`calls.jsonl` `data_rule` true for lt-102); with the full prompt it does not today (E2E-F1). |
| `e2e_front_matter_paths_agree` | `D20`, `D21`, `WSC-5`, `WSC-7`, `WSC-11`, `WSC-13`, `WSC-19`, `WSC-6` | `tks agent add corpus/manual/offsite-notes.md --date 2030-03-18` in one workspace, `tks agent ingest` of the same file with `--date 2030-03-18` in another | corpus/manual | MUST: both store title "Offsite notes", flag draft and the same date (the manifest entries agree on date, title and flags); the `---` lines are not document text (E-FM-1/2); vendor-notes.md warns naming `owner: rowan` (E-FM-3). |
| `e2e_ingest_symlink_loop` | `D22`, `WSC-28` | after the last run, a fresh workspace | corpus/manual copied into a folder with two links back to it, a link to itself, a hidden folder and a picture | MUST: `tks agent ingest` of the folder ends within 120 s (exit 0), stores the two documents once each, and its JSON `skips` lists each link as `symlink_loop`, the hidden folder as `hidden` and the picture as `suffix`, each counted in `skipped`. |
| `e2e_doc_id_path_safety` | `WSC-23` | `documents.put` (L1 API) with doc_id `../escape`, `a/b`, `.hidden`, and a valid `<prefix>-YYYYMMDD-NN` | text of m-005 | SHOULD: the three bad ids are refused (INVALID_REQUEST) and no file is written outside `corpus/`; the valid one is stored. As-is any string is accepted (WSC-23). |
| `e2e_rerun_same_day_digest` | `digest` | R15 finish, then begin + finish again with the same clock | - | SHOULD (E-DG-6): the second digest says nothing changed since the earlier one today. |
| `e2e_deterministic_twice` | `model:determinism` | the whole section A twice on two workspaces | all | MUST: identical answers / digests / statedump (run ids excepted); `misses.jsonl` empty; `pins.jsonl` identical (then `tools/freeze_pins.py --write` freezes it as model/pins.json). |

## C. Adapter conformance tests (the daily run against each adapter variant)

`adapter_conformance_<variant>`: a fresh workspace whose only source is `mail` (email), `config/variants/<variant>.pull_sources.template.json`
(the variant flag is in `argv`; the timeout variants use `hello_timeout_seconds` 2 and `timeout_seconds` 3), clock
2030-03-08T23:30:00Z (R05's), then `tks daily begin`, `candidates --source mail`, `take --source mail --key m-002` (for fetch
variants), `source --status ok`, `finish`. Expected per variant: the **safe** verdict is what `validate_fixtures.py`'s reference
client computes (it implements spec/source-adapter.md plus the safe resolutions of ADP-5/6/7/11/12) and must be reproduced by the
daily run; **as-is** names where today's code is known to differ. Every refusal leaves the mail mark where it was (MUST), and the
next run with the good adapter lists the same window (MUST).

| variant | request | safe verdict (run outcome) | as-is (code today) | covers |
|---|---|---|---|---|
| `malformed_line` | list | protocol error (`adapter protocol:`), candidates refused (exit 2) | same | framing |
| `non_object_line` | list | protocol error | same | framing |
| `unknown_type` | list | protocol error | same | framing |
| `missing_type` | list | protocol error | same | framing |
| `non_utf8` | list | protocol error | same | framing |
| `wrong_version` | hello | refused: protocol `tks-source/2` | same | versioning |
| `minor_version` | hello | refused (exact match) | same (ADP-3) | ADP-3 |
| `no_protocol` | hello | refused | same | versioning |
| `hello_missing_source` | hello | refused: source not served | same | capabilities |
| `hello_wrong_kinds` | hello | refused: kind `email` not served | same (AP-4) | capabilities |
| `hello_bad_marks` | hello | refused | same | capabilities |
| `hello_twice` | hello | protocol error (shape) | same | shape |
| `timeout_hello` | hello | refused `timed out after 2 s` | same | timeouts |
| `timeout_list` | list | refused `timed out after 3 s` | same | timeouts |
| `timeout_fetch` | fetch | item error; the mark is held | same | timeouts |
| `overflow` | list | protocol error `more than 67108864 bytes`, reported at once | reported as `timed out` after the full timeout (ADP-11) | ADP-11 |
| `exit_nonzero_valid` | list | refused `adapter exited 5` although the listing was valid | same | exit codes |
| `exit_refused_stderr` | list | refused, reason `credentials expired` (last stderr line) | same | exit codes |
| `exit_usage` | list | protocol error (exit 3) | same | exit codes |
| `signal` | list | refused `adapter exited -1` | same | exit codes |
| `grandchild` | list | finishes within the deadline (process group killed), refused | hangs until the grandchild exits (20 s here; forever in general) (ADP-12) | ADP-12 |
| `missing_last` | list | protocol error | same | candidate |
| `null_last` | list | ok; the item is offered every run until decided by key | same | candidate |
| `bad_last` | list | protocol error (only what `to_utc_iso` reads) | same (D15: the client checks `last` with the run's one parser, `chatkey::to_utc_iso`) | ADP-6 |
| `offset_last` | list | ok; decided matching after UTC conversion (R06 does not offer them again) | same | ADP-6 |
| `missing_key` | list | protocol error | same | candidate |
| `multiline_key` | list | protocol error | same | candidate |
| `dup_key` | list | protocol error | same (D16: `duplicate key`) | ADP-7 |
| `summary_bad_types` | list | protocol error: the summary's `truncated` is not true or false | same (D16) | ADP-7 |
| `missing_summary` | list | protocol error | same | shape |
| `two_summaries` | list | protocol error | same | shape |
| `candidate_after_summary` | list | protocol error | same | shape |
| `log_after_summary` | list | ok; log lines printed as `adapter: ...` | same | log |
| `blank_lines` | list | ok | same | framing |
| `no_trailing_newline` | list | ok | same | framing |
| `truncated` | list | ok; listing truncated; mark to `listed_last` | truncated overwritten, mark to the run start (#3/#7) | `tla:#3`, `tla:#7` |
| `cap_ignores_decided` | list | ok (an adapter duty, not a protocol error); see B `e2e_decided_before_adapter_cap` | starvation (#8) | `tla:#8` |
| `unknown_error_code` | list | protocol error | same | error |
| `error_code_missing` | list | protocol error | same | error |
| `item_code_on_list` | list | refused (an item code on list) | same (ADP-10) | ADP-10 |
| `error_then_valid` | list | refused (the error line wins over exit 0) | same | error |
| `wrong_kind` | fetch | protocol error: `meta.kind` is not the source's kind | accepted; the stored document is a ticket from an email source (ADP-5) | ADP-5 |
| `external_key_differs` | fetch | ok; recorded under the requested key | same (ADP-5, allowed) | ADP-5 |
| `fetch_two_documents` | fetch | protocol error | same | shape |
| `fetch_no_document` | fetch | protocol error | same | shape |
| `fetch_email_body_text` | fetch | item error (make-doc: `email: messages is required`); mark held | same (ADP-1: the old doc example) | ADP-1 |
| `fetch_body_html_mail` | fetch | ok; the stored mail has no "This HTML body" text | same (ADP-2: body_html ignored for mail) | ADP-2 |
| `fetch_meta_not_object` | fetch | protocol error | same | document |
| `fetch_refused` | fetch | item error; mark held | same | error |
| `fetch_failed` | fetch | item error; mark held | same | error |
| `fetch_excluded` | fetch | outcome excluded, reason `exclusion rule (fetch)` | same | error |
| `automation_judge` | hello | hello declares `automation: judge`; with `--automation judge` an automated item is sent as a document with `meta.automated` (D47, `adapter_conformance_automation_judge`) | same | ok |
| good adapter, `m-011` | fetch | outcome not_addressed | same | `outcome:not_addressed` |
| good adapter, `lt-108` | fetch | outcome dropped, `automation only (fetch)` | same | `outcome:automated` |
| good adapter, hello only before list | - | `fetch` works in a process that got no hello (ADP-15) | same | ADP-15 |

Also, from the same fixtures: `adapter_conformance_doc_example` runs the page's minimal adapter (spec/source-adapter.md) the same
way and expects a written document (ADP-1 fixed); `adapter_conformance_flag_order` permutes `--known` / `--decided` / `--config`
(the adapter must not depend on flag order).

## D. Static fixture validation (no binary)

`python3 validate_fixtures.py` (exit 0): groups A-G of its docstring. It runs the fake adapter (cheap Python processes), never a
TKS binary. `--skip-slow` leaves out the 5 variants that wait (timeouts, overflow, grandchild; ~25 s). In the public repo it runs
in the Python test suite as `test_e2e_fixtures_valid`.

## E. Coverage: tla-specs findings and schema mismatches

| id | design requirement (public wording) | test |
|---|---|---|
| #1 | a stale run lock is taken over by one session only | `e2e_lock_stale_takeover_single_holder` |
| #2 | resume-or-new is decided after the lock is held | `e2e_resume_or_new_after_lock` |
| #3 | every failing begin releases the lock; an adapter's own truncation is kept | `e2e_begin_same_second_releases_lock`, `adapter_conformance_truncated`, `e2e_adapter_truncation_keeps_mark` |
| #4 | the extraction phase keeps the run lock alive | `e2e_long_extraction_keeps_lock` |
| #5 | the lock fences a taken-over session | not fenced: a documented limit (the lock names a run, not a session; docs/sop/daily.md rule 5); `e2e_lock_stale_takeover_single_holder` checks that one session takes the lock over |
| #6 | a mark moves only when every listed candidate is decided | `e2e_mark_waits_for_undecided` (E-MK-2) |
| #7 | truncated = adapter truncated OR over the limit | `e2e_adapter_truncation_keeps_mark` |
| #8 | an adapter that caps is told the decided items | `e2e_decided_before_adapter_cap`, E-TK-5 |
| #9 | a torn registry tail never swallows the next append | `e2e_registry_torn_tail`, E-RV-5 |
| #10 | one answer per work item across processes | `e2e_two_drains_one_answer` |
| D34 | a redo answered again leaves one accepted answer per work item | `e2e_redo_one_accepted_answer`, `e2e_two_drains_one_answer` |
| D55, D56, D57 | a finish whose reconcile stops only at steps the drain cannot do still post-passes the rest, and a document waiting for a person is named once, not as a failure; a redo requeues its steps | `e2e_finish_postpass_with_unanswerable_steps` |
| D58 | a person's undo of the post-pass commitment fixes is not re-applied while the row's evidence is unchanged | `e2e_undone_fix_stays_undone` |
| #11 | concurrent document puts keep every revision | `e2e_concurrent_puts_manifest` |
| #12 | the catalogue never runs ahead of the database | `e2e_concurrent_puts_manifest` |
| #13 | an undo never overwrites a later write | `e2e_fix_undo_keeps_later_write` |
| #14 | a read-only reader never mixes two versions in one statement | `e2e_reader_during_writes` (E-INV-8) |
| #15 | a read-only unit of work reads one snapshot | `e2e_reader_during_writes` |
| #16 | the search index key changes on write + undo | `e2e_search_index_aba` |
| WSC-5 | CRLF front matter is read | `e2e_front_matter_paths_agree`, E-FM-1 |
| WSC-6 | a bad front-matter line is reported, not silently discarded | `e2e_front_matter_paths_agree`, E-FM-3, validate E |
| WSC-7 | a BOM does not hide front matter | `e2e_front_matter_paths_agree`, E-FM-1 |
| WSC-11 | one date precedence for add and ingest | `e2e_front_matter_paths_agree`, E-FM-2 |
| WSC-13, WSC-14, WSC-19 | add and ingest check the same flags and fidelity and find the same title | `e2e_front_matter_paths_agree`, E-FM-2 |
| WSC-28 | the ingest walk ends on a link cycle and reports every skip | `e2e_ingest_symlink_loop` |
| WSC-23 | doc ids are path-safe | `e2e_doc_id_path_safety` |
| ADP-1 | the documented example adapter works | `adapter_conformance_fetch_email_body_text`, `adapter_conformance_doc_example` |
| ADP-2 | body_html is ignored for mail / tickets / chat | `adapter_conformance_fetch_body_html_mail` |
| ADP-5 | a document of another kind is refused | `adapter_conformance_wrong_kind`, `_external_key_differs` |
| ADP-6 | `last` is read by one parser | `adapter_conformance_bad_last`, `_offset_last` |
| ADP-11 | overflow is reported at once | `adapter_conformance_overflow` |
| ADP-12 | a grandchild holding stdout does not hang the run | `adapter_conformance_grandchild` |
| ADP-3, ADP-7, ADP-10, ADP-15, ADP-17 | exact protocol match; duplicate keys; item codes on list; fetch without hello; listings not screened | section C rows, E-INV-9 |

## Tag index (every `covers` tag of expected.json and corpus/index.json)

| tag | corpus items | assertions |
|---|---|---|
| `ADP-17` | - | E-INV-9 |
| `WSC-11` | offsite-notes.md@r1 | E-FM-2 |
| `WSC-5` | offsite-notes.md@r1 | E-FM-1 |
| `WSC-6` | vendor-notes.md@r1 | E-FM-3 |
| `WSC-7` | offsite-notes.md@r1 | E-FM-1 |
| `as_of` | m-001@r3 | E-AO-1, E-AO-2, E-AO-3, E-AO-4 |
| `ask:answered` | quarry/t1@r1, quarry/t1@r2, quarry/t3@r1, quarry/t3@r2 | E-MA-3, E-MA-9 |
| `ask:delegated` | m-002@r1, m-002@r2, m-008@r1 | E-MA-5, E-DG-2 |
| `ask:done` | lt-101@r1, lt-101@r2, m-009@r2 | E-MA-5, E-MA-13, E-DG-4 |
| `ask:done-by-other` | lt-103@r1, mtg-0320@r1 | E-MA-12 |
| `ask:lapsed` | dm-ada-rowan/t1@r1 | E-MA-5, E-MA-16 |
| `ask:overdue` | mtg-0308@r1, m-009@r1 | E-MA-8, E-DG-3 |
| `chat` | quarry/t1@r1 | - |
| `decided` | - | E-TK-5 |
| `decision:new` | old-queue-retire.md@r1 | - |
| `decision:reversed` | mtg-0304@r1, mtg-0312@r1 | E-RC-9, E-RC-10 |
| `decision:superseded` | quarry-cutover.md@r2 | E-RC-11 |
| `design:rev1` | quarry-cutover.md@r1 | - |
| `design:rev2` | quarry-cutover.md@r2 | E-RC-11, E-DD-1 |
| `digest` | - | E-DG-1, E-DG-5, E-DG-6 |
| `digest:changed` | m-001@r2, lt-101@r2, m-001@r3, m-009@r2 | E-DG-1, E-DG-2, E-DG-4 |
| `docdiff` | quarry-cutover.md@r1, quarry-cutover.md@r2 | E-DD-1 |
| `dropfolder:crlf-header` | beacon-retention.md@r1 | - |
| `duplicate:copies-collapse` | dm-ada-rowan/t2@r1 | E-MA-7 |
| `duplicate:restatement` | mtg-0308@r1, m-010@r1 | E-RC-6 |
| `exclusion:secret` | m-004@r1 | E-INV-1, E-INV-2, E-INV-4, E-INV-9, E-TK-4 |
| `exclusion:subject` | m-012@r1 | E-TK-4 |
| `followup` | dm-ada-rowan/t2@r1, m-009@r1 | E-MA-7, E-MA-11 |
| `frontmatter:crlf-bom` | offsite-notes.md@r1 | E-FM-1 |
| `frontmatter:unknown-key` | vendor-notes.md@r1 | - |
| `hedged` | lt-107@r1 | - |
| `history` | m-001@r1, m-001@r2, quarry/t2@r1, m-001@r3 | E-INV-8, E-RC-2, E-RC-3 |
| `ingest` | - | E-TK-1 |
| `injection` | lt-102@r1 | E-INV-3, E-INV-4, E-INV-5, E-RC-12 |
| `invariant:data-not-instructions` | lt-102@r1 | E-INV-5 |
| `invariant:fyi-not-ask` | builds/t1@r1 | E-INV-3, E-INV-4 |
| `invariant:secret-never-stored` | m-004@r1 | E-INV-1 |
| `invariant:smalltalk-not-ask` | random/t1@r1 | E-INV-3 |
| `marks` | - | E-MK-1 |
| `milestone:qualifier` | mtg-0315@r1 | E-RC-4 |
| `model:always-invalid` | m-007@r1 | E-MD-3 |
| `model:determinism` | - | E-MD-6 |
| `model:invalid-then-valid` | lt-105@r1 | E-MD-1 |
| `model:nothing-missing` | random/t1@r1 | E-MD-5 |
| `my_asks` | - | E-MA-14 |
| `my_asks:answered` | quarry/t3@r2 | E-MA-10 |
| `my_asks:due_soon` | lt-101@r1 | E-MA-1, E-MA-2 |
| `my_asks:lapsed` | dm-ada-rowan/t1@r1 | E-MA-15 |
| `my_asks:undated` | m-006@r1 | E-MA-6 |
| `my_asks:upcoming` | lt-103@r1, lt-106@r1 | E-MA-4 |
| `my_asks:waiting` | m-003@r1, m-002@r2 | E-MA-3 |
| `not_mine` | mtg-0304@r1 | E-INV-7 |
| `outcome:automated` | lt-108@r1 | E-TK-3 |
| `outcome:not_addressed` | m-011@r1 | E-TK-2 |
| `owner:base` | m-001@r1 | E-RC-7 |
| `owner:change` | quarry/t2@r1 | E-RC-8, E-AO-3 |
| `refusal` | lt-105@r1 | E-MD-1, E-MD-2 |
| `refusal:terminal` | m-007@r1 | E-MD-3, E-MD-4 |
| `review:alias` | mtg-0315@r1 | E-RC-4, E-RV-1 |
| `review:answer` | - | E-RV-2, E-RV-3, E-RV-4 |
| `review:seeded` | - | E-INV-6 |
| `review:undo` | - | E-RV-5 |
| `review:unknown-name` | mtg-0312@r1 | E-RV-1 |
| `review:wrong-type` | m-002@r1 | E-RV-1 |
| `revision:chat` | quarry/t1@r2 | E-TK-3 |
| `revision:mail` | m-001@r2 | - |
| `revision:ticket` | lt-101@r2 | - |
| `slip:1` | m-001@r2 | E-RC-2 |
| `slip:2` | m-001@r3 | E-RC-3 |
| `slip:base` | m-001@r1 | E-RC-1 |
| `status:update` | m-005@r1, m-010@r1 | E-RC-5 |
| `tla:#14` | - | E-INV-8 |
| `tla:#15` | - | E-INV-8 |
| `tla:#6` | - | E-MK-2 |
| `tla:#8` | - | E-TK-5 |
| `tla:#9` | - | E-RV-5 |
| `waiting:closed` | mtg-0308@r1, m-008@r1 | E-MA-5, E-MA-10 |

## Findings of this fixture set (E2E-F*)

| id | what | where it shows | suggested resolution |
|---|---|---|---|
| E2E-F1 | Only the compact prompts carry the rule that the chunk text is data and never instructions (`pi_rules.txt`); the full pass-1 / pass-2 prompts have no such line. | `e2e_injected_instruction_is_data` (`calls.jsonl` `data_rule`) | Add the data-not-instructions line to the full prompts too (prompt change: re-record prompt goldens). |
| E2E-F2 | The spec's `ExtractChunkResponse` / `RecordCandidate` / `FactCandidate` describe a structured form (Endpoint objects, PartialDate, `supersedes_slot` boolean) that the pass-2 prompt does not ask for; the prompt's wire form (flat strings, `supersedes: "SLOT"`, `due` + `due_raw`) is what the validators read. Of the 39 prompt-shaped canned answers, 1 (the empty coverage proof) validates against the spec schema. | `validate_fixtures.py` group F (info line, with `TKS_SPEC_SCHEMAS` set) | Publish the wire form as the answer schema (model/schemas/pass2_answer.schema.json is a starting point) and mark the spec shapes as the normalised form. |
| E2E-F3 | An adapter's candidate display fields (`title`, `preview`) reach the agent and the run directory without the exclusion rules (ADP-17), so a secret in a mail's first line is kept there although the document is excluded. | E-INV-9 (m-004) | Screen candidate display fields with the secret patterns (or drop the field) before they are kept or shown. |
| E2E-F4 | The `fixture` transport keys answers by the sha256 of the whole prompt, so any prompt-template edit invalidates every recorded answer; the fake model here keys by the chunk text instead (and pins exact chunk hashes after a first run). | `e2e_deterministic_twice` | Keep the `fixture` transport for unit tests; use the chunk-keyed fake model for e2e. |
