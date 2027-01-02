# Design notes

Code comments and test names cite rule ids such as `SL-6`, `BR-1` or `CF-3` (a short family code and a number). Each names one design
decision taken during development: a rule, a fix of a class of defects, or a measured trade-off. The development log behind them is
not part of this repository; the rule an id names is described where it is implemented, and every rule that fixed a defect has a
class-level regression test named `class_<what it guarantees>` next to it.

A few rules shape the public interfaces and are worth knowing before changing them:

- **Sources are configuration.** The daily run knows one built-in source kind, the drop folder. Every other source is an adapter
  named in `config/pull_sources.json` and spoken to through `tks-source/1` ([spec/source-adapter.md](../spec/source-adapter.md)). A
  run fixes its source list at `begin`, so every step of one run sees the same sources.
- **Marks move only for sources handled completely.** A source's pull mark moves at `finish`, and only when every listed candidate of
  the source was decided (taken, dropped, excluded or not addressed) and added without error; a per-channel source moves each
  channel's mark separately and never moves a held channel. Candidates an earlier run decided are taken out before the per-run limit
  applies, so a window of already-decided items cannot pin a mark.
- **Organisation-specific words are data.** Mail domains, document-tool and ticket-system names, the words written before ticket
  ids and record numbers, away words, identifier shapes and anchor patterns come from the site profile (`TKS_SITE`,
  `rust/crates/tks-site`). The generic rules hold no organisation's names.
- **Reads never see half a write.** A write commits under the workspace lock in one transaction; caches are keyed by the workspace
  and a read token that changes with every committed write.
- **Everything automatic is undoable.** Registry decisions are events with an undo that appends a revert; commitment corrections
  live in a sidecar with undo files, newest first; a person's undo is never re-done by a later automatic pass.
- **Secrets stay out of what a run keeps and shows.** Candidate listings are screened with the credential redaction and the
  `excludes.toml` `[secrets]` patterns before the run state is saved or the listing printed (`redacted`, `dropped.secret_key`); a
  fetched document must be of its source's kind. Class tests `class_candidate_listing_never_holds_a_secret`,
  `class_fetched_document_matches_its_source`.
- **An undo never overwrites a later write.** A commitment-fix undo file records what the apply set (`after`, undo file version
  2); `commitments fix undo` restores a row only when it still holds those values, and only those columns, and reports a row changed
  since (a reconcile, a review answer, a person's edit) as `skipped` with its sidecar entry kept; the sidecar loses only the restored
  rows' corrections. An undo file written before this rule (version 1) cannot be checked: nothing is written and its rows are
  reported `unchecked`. The prune restore checks a released duplicate hide the same way. Schema
  `spec/schemas/state/commitment_fix_undo.schema.json`; class test `class_undo_never_overwrites_a_later_write`; TLA+
  `UndoComposition` `LaterWriteKept` (`m_undocheck`).
- **A key belongs to one operation.** Every mutating operation records its `idempotency_key` under its own name and checks it
  against the request as sent without `idempotency_key` and `actor`; a result carries a receipt only when that call was keyed
  (`class_idempotency_keys_are_per_operation_and_receipts_are_own`). Every document writer stores the text without meeting-bridge
  credentials (`class_every_document_write_path_redacts_credentials`), and a document date is an ASCII calendar day
  (`class_document_dates_are_real_calendar_days`).
- **A time that names no instant is refused, never a panic.** Every reader that turns a date or time string into seconds
  (`tks_dates::tz::days_from_civil`, `civil_secs`, `iso_secs` = `chatkey::secs_of_iso`, the daily `to_utc_iso` / run-id stamps,
  the store's `TKS_FIXED_NOW`, the ask evidence's message times, a zone file's `Mm.w.d` rule) refuses a month 00 or 13+, a day 00 or
  past the month's last day (leap years counted), hour 24+, minute or second 60+, and each caller answers with its own refusal:
  `tks daily candidates --since 2026-13-45` exits 2 `--since "2026-13-45" is not a date or an ISO time` (D44). Class test
  `class_iso_times_out_of_range_are_refused_never_panic` (tks-dates, tks-agent, tks-store, tks-asks, tks-cli); e2e
  `e2e_daily_since_out_of_range_refused`.
- **A policy round trip keeps every key; one reader decides what a policy value means.** `WorkspacePolicies` keeps the object
  it read: a key it does not model (at the top level and in `privacy`, `retention`, `poc`, `recall`, `threads`) is written back
  verbatim, a modelled key that was present with its current value; `poc.precheck` and `poc.entities` are typed, checked and kept;
  the fingerprint sees all of them (D07). The precheck, the anchors and the query log read their keys through it, and a value of
  the wrong type or outside its spec range is refused (INVALID_REQUEST `workspace.json: ...`) instead of taking a default: switches
  are booleans, a section is an object (`null` or `{}` is empty), text is text, the lease / retention / confidence ranges of
  `WorkspacePolicies.json` hold; the layout keys `poc.corpus_dir` / `out_dir` / `passes_out` are text and `read_only` a boolean
  (D31). `tks init DIR --policies FILE` creates a workspace with these policies, read the same way. A `precheck undo` whose
  commitment undo keeps a row (`skipped` / `unchecked`) lists it in `kept` and leaves the run not undone. Class tests
  `class_policies_round_trip_keeps_every_key`, `class_policy_values_of_the_wrong_type_are_refused`,
  `class_policy_values_of_the_wrong_type_are_refused_by_every_reader`, `class_init_policies_keeps_every_key_and_refuses_a_wrong_type`,
  `class_precheck_undo_reports_kept_rows`; e2e `e2e_policy_write_keeps_every_key`; schema `spec/schemas/config/policies.schema.json`.
- **A writer holds the database write lock for its whole unit; a read-only reader answers from one version.** On a read-write
  connection the outermost unit of work is `BEGIN IMMEDIATE`, so the files a unit reads, changes and writes (the corpus manifest, the
  passes files) are read and written under the database write lock; `put_document`, `documents.put`, `documents.flag` and
  `poc.ingest_doc` are each one unit from their first read to their stored key, and a second writer waits at its `begin` (the busy
  timeout) instead of writing back a manifest it read before; a backfill (`documents.get`, a seed) that finds an unrecorded manifest
  entry reads the manifest and the database again under the lock before it records anything (D05). A read-only store checks an `immutable=1` statement again
  after it ran and runs it again on a fresh connection when the files changed under it (at most 3 times, then a retryable
  `WORKSPACE_LOCKED`); its units of work run on a `mode=ro` connection (one snapshot), or, where that cannot be opened, validate at
  commit (D14). Class tests `class_two_processes_put_documents_and_both_entries_survive`,
  `class_read_only_reader_never_returns_a_torn_result`, `class_read_only_store_unit_runs_on_a_mode_ro_connection`; TLA+
  `IncrementalIngest` `m_putlock`, `WalOpen` `m_postvalidate`, `m_postvalidate_fresh`, `m_unit`; e2e
  `e2e_concurrent_puts_manifest`, `e2e_reader_during_writes`.
- **One redaction for every store path; the server locks and the unit lock are layers (the sprint/next merge).** (a) Every
  document write stores `tks_pull::redact::redact_for_store` of its text and title: the meeting-bridge credentials
  (`redact_secrets`), then the known secret shapes (`BUILTIN_SECRETS`) and the workspace's `config/excludes.toml` `[secrets]`
  (SEC-2). It runs at the two Level 1 store entries, `documents.put` and `poc.ingest_doc` (`tks-l1` `ops.rs`), which every writer
  reaches: `tks agent add` and `ingest` (through `documents.put`), MCP `tks_add_document`, HTTP and the SDK. The separate
  `redact_secrets` calls of D03 are gone, since `redact_for_store` runs it first. `add` and the ingest pipeline call the same function
  earlier, because they derive the title and the keys from the text, so this is not a second implementation. Both operations hash
  the request as sent (D24 API-I4), so a retry with the same key and text replays. It is not lower (`put_document` in
  `tks-engine`), because that would make the engine depend on `tks-pull` and read the workspace config. `tks-l1` therefore keeps its
  dependency on `tks-pull` (debt: move `redact.rs` with the pattern and TOML readers into a lower crate). Class tests
  `class_every_document_write_path_redacts_credentials`, `class_every_store_path_stores_redacted_for_a_known_secret_shape`,
  `class_known_secret_shapes_are_redacted_wherever_they_stand`; e2e E-SEC-1. (b) There are three locks, always taken in this order:
  the workspace `flock` (`out/.workspace.lock`, held for its life by a writable `tks serve` / `tks mcp`, per step by a maintenance
  command), then the opt-in host `flock` (`--host-lock`, servers only), then the database write lock of one unit of work
  (`BEGIN IMMEDIATE`, D05). No holder of a database unit waits for a `flock`, so they cannot deadlock. The workspace lock keeps a
  second writable server out. The unit lock orders the writers that may run beside each other (concurrent `tks agent add`
  processes, a maintenance command, the server's own requests) and keeps the corpus manifest and the database in step. Read-only
  sessions take neither `flock` and follow D14. Tests: `class_one_writable_server_per_workspace`,
  `class_one_writable_server_per_host_lock`, `class_two_processes_put_documents_and_both_entries_survive`; e2e
  `e2e_concurrent_puts_manifest`, `e2e_reader_during_writes`. (c) Unique backup names (D41) have one implementation,
  `tks-backup`'s. (d) `tests/e2e/known_failures.json` follows sprint/next: H-BACKUP, E-FM-1 and E-FM-3 pass and are removed, and
  E-MA-5, E-MA-11 and E-MA-13 stay known with the corrected diagnosis.
- **An automated item addressed to the owner is never dropped for being automated.** One rule (`tks-pull/src/automation.rs`)
  decides every item whose every message, comment or entry an automated system wrote, for every source: an adapter's document
  (`meta.automated`), a drop-folder file (`Automated: yes`), and the agent's own `drop` with an automation reason (the item is
  fetched and judged instead). It is taken when it is addressed to the owner (named by `owner_names`, `owner_login`,
  `owner_addresses` or `owner_user_id` of `pull_sources.json`, assigned to the owner, the owner its only direct recipient, or
  `addressed_to_owner`) and carries an instruction (acknowledge, action required, "you have been identified as", a response or
  approval required, a deadline with a consequence, a report that it was escalated); otherwise it is dropped as a notification,
  with the rule version (`rule`). Adapters report facts, not decisions: an adapter whose hello declares `automation: "judge"`
  receives `--automation judge` on `list` and `fetch` and sends automated items as documents (`tks-source/1`, an optional
  capability; an adapter without it keeps dropping them itself). A drop made under an older rule version is not decided before:
  the next listing offers it again, the window opening back to it (at most 30 days), and the current rule judges it (D47). Class
  tests `class_automated_item_addressed_to_owner_is_kept`, `class_dropped_automation_is_reoffered_after_rule_change`; e2e
  `tests/e2e/check_escalation.py`; TLA `PullWatermarks` `OwnerWarned` (`m_reoffer`, `m_reofferwindow`). A drop-folder file saved
  with a BOM and CRLF line ends gives the same header facts, and its document keeps the `Created:` line and front matter that D20's
  reader reads without a warning (variant of `class_automated_item_addressed_to_owner_is_kept`).
- **A deadline with a consequence is the ask's due day and its escalation.** "Confirm within 7 days (5 business days, two
  weeks; by DATE; no later than DATE) or it will be escalated / referred / reassigned to X" makes the ask due on the deadline, a
  relative one counted from the item's creation (its `Created:` line, from `meta.created_at`; else the message that states it;
  else the document date), never from the day it was read, in the owner's zone; the ask carries `escalates {to (as written), at,
  doc_id}`. A later message of the same item, or a later document that names the item's id, that reports the escalation ("has
  been referred", "was escalated") adds `escalated {at, doc_id, docs}`; the ask stays open. The rule is read at query time from
  the stored documents (`tks-asks` `escalation`, the clause reader in `tks-pull/src/automation.rs`); the extraction prompts say
  the same, so a model gives the action and its deadline. The digest's "Act on" leads with an escalated ask, then an ask whose
  escalation day is at most `poc.asks.escalation_lead_days` (3) away, as `[escalates DATE to X] text (doc, from sender)` (D47).
  `tks init --policies FILE --owner ID` keeps `poc.asks` as written and refuses a wrong type with or without `--owner` (class test
  `class_init_owner_keeps_the_asks_escalation_lead`). Class tests `class_escalation_deadline_becomes_a_due_ask`,
  `class_digest_warns_before_escalation`; schema
  `CommitmentsAsksResult.json` (`escalates`, `escalated`).
- **Who asked is the sender when the extraction names nobody.** An ask with no `stated_by` names the author of the chat message
  that holds it, a ticket's requester or else its `From:` (an automated system or queue, as written), a mail's sender; the reader's
  own message and a meeting summary name nobody (D46). Class test `class_asked_by_defaults_to_sender`.
- **A record a revision re-extracts is not hidden under the record that revision withdrew.** The duplicate rules of the commitment
  fix skip rows withdrawn by a later revision of their document: before, a ticket that got a comment re-extracted its ask, the old
  row was withdrawn and the new one hidden as its duplicate, so the ask left every view (D47-b; found by the e2e escalation world,
  day 8).
- **The consequence of a deadline is also read in the present tense or as a move after a condition.** Besides "... will be
  escalated / referred / reassigned (passed, handed over, routed) to X", the clause reader takes "is / are reassigned (passed,
  routed, ...) to X", "goes / moves to X" and "will move up to X" when a condition opens the same clause (`or`, `otherwise`,
  `failing that`, `after which`, `after that`, `if not`, or an `un-...ed` item: "unanswered reviews are passed to the skip-level
  manager", "after which this request is reassigned to Dana Pike", "or the item goes to your director"); without a condition
  ("signed forms are passed to payroll") or a deadline it is no clause, and `or go to the portal` is none. A report "has been /
  was handed over (passed, routed) to" marks it escalated. The D47 fixtures, examples and the e2e escalation world use invented
  wording of several shapes (D47-w). Class test `class_escalation_deadline_becomes_a_due_ask` (2 new forms, 3 new near misses).
- **A resolved item closes its asks.** An item's current status is part of its document: an adapter's `meta.status`,
  `resolved_by` and `resolved_at` (any kind) are the header's `Status:`, `Resolved by:` and `Resolved at:` lines. In the asks view
  (the derive chain's AP-3 step, the one place a later closure of an ask is read; nothing is written), an ask extracted from an
  item whose status is closed (`Resolved`, `Closed`, `Done`, `Completed`, `Fixed`), set after the ask and by `as_of`, is `done`
  with closure basis `item_resolved`, `at` the resolution time (the ask's `done_at`: `resolved_at`, else the item's newest
  message), `status` the status as written and `by` who resolved it. A ticket with no closed status is resolved the same way by the
  owner's own later comment that resolves it (`..., resolving it.`, `closing this ticket`, `marking it as resolved`; a future, a
  condition, a negation or a request resolves nothing) unless a later message reopens it. Resolved by the owner (or by the owner's
  comment): every ask of the item closes, an escalated one too. Resolved by another person or by nobody named: only an ask about
  the item (it names one of the item's identifiers, refers to it as `this ticket` / `the review`, or shares two of its subject's
  item words). An open current status (`Open`, `Reopened`, `Assigned`, `Pending`, `Investigating`, `Work in progress`) closes
  nothing and also keeps AP-3's ticket-message and AC-1's ticket-closed rules from closing it on an earlier message (D51). Class
  test `class_resolved_item_closes_its_asks` (when the ask was made: its message, else the item's `Created:` line, else its first message, never the document date, which is the last update); e2e escalation world day 9 (`e2e_resolved_ticket_closes_its_asks`).
- **Who asked is never a machine identity.** `asked_by` (a stored `stated_by` or D46's fallback) never shows a cloud resource name
  (`arn:...`), a bare UUID or long hex token, a cloud principal's or chat platform's id, a service account, or an address whose
  local part is one of those. It shows the first readable name the item gives: the requester, the `From:` line (a display name is
  kept from `Name <machine id>`), a ticket's group or queue (`meta.group`, the `Group:` line; never its assignee, the person it
  was routed to), a chat message's author, else "an automated system". One rule (`tks-asks` `requester`), used by both paths (D49). Class
  test `class_asked_by_is_never_a_machine_identity`.
- **A submission is one unit under the write lock; a redo answered again supersedes the earlier answer.** `tasks.submit`
  (`Tasks::submit_as`) runs the settlement of lapsed leases, the lease check, the step check, the answer files and the response,
  lease and item rows in ONE unit of work, under the database write lock (`BEGIN IMMEDIATE`, D05), so a worker whose lease lapsed
  cannot have its answer written next to the answer of the worker that took the step over: the second one waits at its `begin` and
  then finds the lease released or the step answered. A refusal before anything was written commits what the unit settled (lapsed
  leases, the recovery of a crashed submission) and then answers its error; a failure after the files were written rolls the rows
  back and the same lease's retry records the answer (QF-6). `reclaim` reads the lapsed leases again inside its unit and expires
  only a lease that is still unreleased. `passes submit` under `leases: on` runs its lease check, files and rows as one unit too (D08).
  A same-revision redo (`tks passes redo`, `tks agent redo`) reopens the same work item (its id has no redo generation). `next` and
  the CLI's `cli_acquire` put a submitted item back into the pool only under the write lock and only while the passes state still
  asks for its step. The item's earlier accepted response stays accepted until a new answer of the item is accepted; that acceptance,
  in the same unit, marks every earlier accepted response `accepted = 0` with an issue `{"code": "superseded", "redo_file",
  "superseded_by", "superseded_at", "message"}` naming the redo file of the step (`stale.json` history) and the new response, so an
  item has at most one accepted response and it is the answer the passes state holds. The QF-6 recovery counts only an accepted row
  of THIS lease (submitted since the lease was taken and since the step's last redo), so after a redo a crashed answer is recorded and
  supersedes the old row. The apply after the redo leaves nothing of the superseded answer applied: an answer's
  `unresolved_mentions` list (also an empty one) replaces the document's set, and a document a redo reopened is treated as
  reconciled again when it has a reconcile output, even when `tks agent redo` removed its stamp, so its open staged facts the new answers no longer state are closed
  (`replaced_by_reextraction`, SJ-4). Commitment rows only the superseded answer stated are pruned by `tks agent redo`'s RP-1 prune as
  before; a staged entity's type guess is still the first one (INSERT OR IGNORE) (D34). Class tests
  `class_two_workers_submit_one_step_one_answer`, `class_redo_supersedes_the_earlier_answer`; TLA+ `WorkQueue` `m_nolock`,
  `m_supersede` (`Supersede`, `SingleAccepted`, `KeepsOneAccepted`); e2e `e2e_two_drains_one_answer`, `e2e_redo_one_accepted_answer`.
- **An append after a torn log tail keeps every committed line.** A crash in the middle of an append can leave a JSON-lines log's
  last line without its newline; a plain append then glued its first line onto the fragment, so a strict read (the replay, undo)
  failed on it and a non-strict read skipped it. Every JSON-lines log now appends through one function, `tks_core::jsonl`
  (`Appender::open` / `append`): it takes an exclusive file lock on the log, and when the file does not end in `\n` it copies the
  bytes after the last `\n` to a new side file `<log>.torn-<UTC>` (same permissions as the log; kept for a person, never
  deleted), truncates the log to that `\n`, warns once on stderr with the byte count and the side file, then writes. The fragment
  is moved, not kept, because it belongs to a write that never finished: for the registry log the unit of work that wrote it never
  committed, so keeping it would make the replay differ from the database. Served logs: the registry log (`tks_registry::append`,
  synced, moved before the unit remembers the file, so a rollback restores the log without the fragment), `anchors/log.jsonl`
  (synced), the exclusion log and the daily and drain run logs (`make_doc::append_private`) and the query log. The registry log's
  `next_seq` does not count a torn last line, so a sequence number is the same before and after the repair. A non-strict read of the
  registry log (`log::read`, `log::parse`) that skips a line warns once per process on stderr: how many, their numbers, whether the
  last one is a torn tail, and the side files of earlier tails (D04). A torn last line is not an event for any read, the strict
  replay on open included (`log::read`, `tks-workspace` `read_registry`): it is ignored with that warning, so a workspace opens
  after such a crash and the replay sees the same events before and after the append that moves the fragment; a bad line before
  the last newline still fails a strict read. Class test `class_append_after_a_torn_tail_keeps_every_committed_line` (tks-registry, tks-pull,
  tks-anchors, tks-cli); TLA+ `Registry` `m_torntail` (`RepairTornTail`, `CommittedLinesKept`); e2e `e2e_registry_torn_tail`.
- **Front matter is read the same whatever its line ends and quoting.** After 146111ec (BOM, CRLF, an unknown key reported) the
  reader still missed an empty block (`---` on the line after the opening one: it then took body lines up to the next rule as
  keys), a closing `---` at the very end of the text, and a block written with lone CR line ends; it removed every quote at either
  end of a value and kept the quotes of list items. Now (`read_front_matter`): a text opened by `---` and any line end is read with
  every CRLF and lone CR as LF; the block ends at the first line that is exactly `---`, the very next one (an empty block) or the
  last line without a line end included; a value in one matching pair of quotes loses that pair, YAML style (`''` in single quotes,
  `\"` and `\\` in double quotes; `unquote`), any other value is kept as written; each flags item is unquoted the same way, inline
  or as a YAML block list after an empty `flags:`. make-doc writes an `external_key` or `title` that starts or ends with a quote in
  single quotes (`fm_value`), so every value round-trips. The duplicate `""` of `TEXT_SUFFIXES` goes (D20, WSC-2/4/5/8/9/10). Class
  test `class_front_matter_reads_every_line_ending_and_quote_form`; e2e `e2e_front_matter_paths_agree` (E-FM-1, E-FM-3).
- **`add` and `ingest` store the same document from the same file; the ingest walk ends and reports every skip.** The two
  commands took the date, title, flags, fidelity and key by different rules (D21). One module, `tks-agent/src/doc_args.rs`, now
  serves both: date `--date` > front matter > the header block's `Date:`/`Sent:`/`Created:`/`Meeting date:` > the file name
  (`YYYY-MM-DD`, else `YYYYMMDD`, digit-bounded) > the file's mtime > today, labels `argument`, `front_matter`, `header`,
  `file_name`, `file_mtime`, `today`; title `--title` (add) > front matter > the header block's `Subject:` > a leading `#` heading.
  Only the header block gives hints: add used to take a `Subject:` or `Date:` line anywhere in the first 15 / 40 lines and an ISO
  date in the first 10 lines, which made a quoted mail's subject the title or a date in prose the document's date; that scan is
  gone (a document dated that way before now falls back to its file name or time). The argument stays first for the title as for
  the date (the plan named the front matter first; add's `--title` already won, and ingest has no `--title`, so the two agree
  either way). The merged flag set is checked in both and `possible_hr` accepted and dropped in both (HR-0); a front-matter
  fidelity is checked in both. A value one of these rules refuses ends `add` with a message naming it and makes `ingest` skip
  that file (`skipped.bad_front_matter`) and go on, where ingest used to end the whole run on a bad fidelity or date and let a bad
  flag fail `documents.put` (`skipped.other`). A key from a path over 512 characters becomes `sha256:<hex>` of it; one given in the
  front matter or as an argument over 512 characters is refused (WSC-27). The walk (D22, WSC-28) enters each directory once by
  device and inode, so a link cycle ends (`symlink_loop`; a second path to a walked directory is `duplicate_dir`), does not
  descend into hidden directories, and every entry it or ingest does not store is counted under `skipped.<reason>` and listed in
  `skips` with its path and why (`hidden`, `suffix`, `missing`, `unreadable`, `not_a_file`, `too_large`, `not_text`,
  `bad_front_matter`, `other`); the five old counters stay, a new one appears only when it counts something, and the text output
  prints one line per skip. Class tests `class_add_and_ingest_store_the_same_document`,
  `class_ingest_walk_terminates_and_reports_every_skip`; e2e `e2e_front_matter_paths_agree` (E-FM-2), `e2e_ingest_symlink_loop`.
- **A lean search's pages show every search row once.** For a search text that names an identifier no row holds, the MCP
  `tks_search` puts lines of document text that hold it (`passage` rows, `text_fallback` of them) ahead of the search's own rows,
  on the page at offset 0 only. `next_offset` counted them, though they are not in the search's offset space, so the next page
  skipped that many search rows. `next_offset` is now `offset` + the page's rows - `text_fallback` (`tks-recall` `lean_search`);
  every search row is on exactly one page, in the search's ranked order (ties broken by kind, then id), and the documented paging
  rule is: pass `next_offset` as `offset` until a page has none (docs/mcp-tools.md, the `tks_search.output` schema). The lean row
  no longer copies `closure` and the recall index no longer copies a group's `flags`: neither source ever has them (D27). Class
  test `class_lean_search_pages_cover_every_row_once`; conformance `mcp.session` case paging a search with two fallback rows.
- **One session holds a daily run; a failing `begin` leaves no lock; the extraction keeps the lock fresh.** Two `begin`s that both
  judged the run lock stale could both hold it (each removed the lock and created its own; the second removed the first one's new
  lock), and `begin` chose "resume the open run or start a new one" before it held the lock, so it could start a second open run
  beside one that opened meanwhile (D09). Now an exclusive kernel `flock` on `out/.daily.lock.guard` (released by the kernel on
  exit) is held across scanning the open runs, choosing resume or new, judging the lock stale, removing it, creating the new lock
  and making the new run's directory (`daily.rs` `begin_lock`), and across `release_lock`'s check and removal; a guard held
  past 30 s answers `locked`. A guard rather than a fencing token: the daily procedure is separate commands with no channel to
  carry a token. A `begin` whose new run directory cannot be made (the name is taken: two begins in one second, D42's case, or a
  run root it cannot write), or whose resumed run's state it cannot save, or whose new run's first save fails, now releases the
  lock it took and refuses (`run <id> exists (two begins in one second); run begin again`), where it kept the lock for the
  takeover age (D10). `tks agent next` / `answer` under one of the run's answerer ids (`daily-<run>-x` / `-r`, or one of them
  with a helper number, `daily-<run>-x-2`, as a session's extractor sub-agents use) and each worker
  round of `tks agent run` / `drain --daily-run <run>` touch the run lock when it names that run (`daily::touch_run_lock`; nothing
  creates a lock); `finish` passes `--daily-run` to its reconcile run (D11). A drain names its run by a flag because its worker ids
  (`tks-agent-x<n>`) name none. The guard is innermost: no other lock is taken while it is held, and `begin` still refuses beside a
  writable server holding `out/.workspace.lock` before it touches the run lock (lock-fix), so it composes with the workspace and
  pull locks. Documented limit (#5, docs/sop/daily.md rule 5): the lock names a run, not a session, so a session presumed dead whose
  run was taken over and resumed still passes `check_lock`. Class tests `class_stale_lock_is_taken_over_by_one_begin`,
  `class_every_failing_begin_releases_the_lock`, `class_extraction_commands_keep_the_run_lock_fresh` (tks-agent); TLA+ `DailyRun`
  `m_atomictakeover` (`AtomicTakeover`, `SingleSession`) and `m_choose` (`ChooseUnderLock`, `OneOpenRun`), `asis_*` until now
  (`m_takeover` was taken); e2e `e2e_lock_stale_takeover_single_holder`, `e2e_begin_same_second_releases_lock`,
  `e2e_resume_or_new_after_lock`, `e2e_long_extraction_keeps_lock`.
- **One request rule for every operation, every refusal names its key, and the SDK's actor is recorded (D25, D26).** The
  dispatcher applies the shared rules before any handler (`tks-l1/src/rules.rs`): a null value is the same as leaving the key out,
  for every key (it used to be refused for `documents.get` `revision` and `registry.events` `limit` / `offset`); `limit` is an
  integer from 1 to the operation's maximum (50 `entities.search`, 500 `facts.history`, 200 the others) and anything else, a value
  above the maximum included, is `INVALID_REQUEST` naming `limit`. There were four rules: most read views lowered a larger value to
  200 without saying so, `entities.search` to 50, the clarification views took 0 as the default and refused 201, and
  `registry.events` refused 201 and took a boolean as 0/1. Refusing beats lowering: the MCP tool schemas already advertised these
  maxima, and a lowered limit gives a page that holds fewer rows than asked with nothing in most answers to say so (only three
  operations report `limit_applied`). The daily procedure's two `facts.history` reads asked for 1,000 (lowered to 500) and now ask
  for 500. Every refusal carries `details.path`: a `field` detail becomes `path`, and a refusal whose message starts with one of the
  operation's keys gets that key (the read views set none); the MCP tools name the argument of a schema refusal the same way and
  drop null arguments first; `registry.events` names `offset` for a bad offset. Facade messages no longer start with the
  reference's Python class names, and an issue-only code (HTTP 200 in the registry) can never be sent as a successful envelope
  (`ErrorCode::envelope_status`, 422). `actor` is an `ActorRef` (`{id, kind?, on_behalf_of?}`; a string is `{id}`) on every write,
  in the SDK too (it was a string the only reader refused). It is recorded, not hashed: it is stored with the idempotency key and
  named in the receipt of the call and of every replay (a retry with another actor replays and names the first), the registry events
  the call writes carry its id, `clarifications.apply_pack` / `poc.answer_group` record it as the decision's actor, and
  `tasks.submit` reads it as before. Class tests `class_every_refusal_names_its_key_the_same_way` (through `tks l1 serve`, MCP,
  HTTP and the SDK) and `class_sdk_actor_reaches_the_submission`.
- **A test adapter script is run by `/bin/sh`, never executed itself (D53).** `adapter::tests` wrote each fake adapter as an
  executable script and started it at once. When another test thread of the same binary forked between the write and the start,
  the child held a copy of the writing thread's descriptor until its own exec, and Linux refuses to execute a file that is open
  for writing (`ETXTBSY`, "Text file busy"): the spawn failed and the test saw that error instead of the answer it asserted (three
  full-workspace runs failed `class_adapter_protocol_versions_timeouts_and_exit_codes` at the "timed out" check this way; a
  sibling test showed the message itself). Writing to a temporary name and renaming does not help, since the child holds the same
  file; a longer timeout does not either. The harness now writes each script with mode 0644 and runs it as `/bin/sh <script>`,
  which only reads it. Class test `class_test_adapter_scripts_run_while_other_threads_fork` starts 160 scripts while two threads
  fork and exec meanwhile and requires every one to answer; it also counts, without asserting, how many of 160 executed scripts
  fail under the same load.
- **One parser reads a candidate's `last`, and the adapter protocol refuses a field of the wrong type (D15, D16).** The adapter
  client checked `last` with `chatkey::secs_of_iso`, which reads ten leading characters as a date and ignores what follows the
  seconds, while the daily run compares `last` with earlier decisions through `to_utc_iso`. A value only the first read (a space or
  text after the time, a partial offset, `-` in place of `:`) was listed, never recognised as decided (offered again every run) and
  ignored by `listed_last`, so a cut listing of such items never moved the mark. `to_utc_iso` now lives in `tks-pull`
  (`chatkey::to_utc_iso`, re-exported by the daily run), reads the whole value (nothing after the offset, offset hours below 24, a
  fraction has digits, only digits in the number fields), and the client refuses any other `last` as a protocol error. The client
  also refuses, each with a protocol error naming the field, a key listed twice (the second take answered the first outcome), a
  summary `truncated` that is not a boolean, `dropped` that is not an object of non-negative integers, `channels` that is not an
  object of chat message times (a value the marks could not apply was silently never applied), `held` that is not a list of
  strings, and a hello `sources` that is not a list, `kinds` that is not a list of strings, `marks` of another type and `until`
  that is not a boolean; `null` counts as absent everywhere. A timeout of a command adapter that is not a positive integer refuses
  the source when `pull_sources.json` is loaded (it fell back to the default). Reading leniently hid a broken adapter behind a
  default; refusing reports it at the first run and leaves the mark where it was. `spec/source-adapter.md` lists every protocol
  error; `adapter_conformance` `dup_key` (the last as-is row) and the new `summary_bad_types` variant are protocol errors. Class
  tests `class_one_parser_reads_candidate_last` and `class_adapter_protocol_refuses_mistyped_fields`; the spec test
  `spec_adapter_message_examples_agree_with_the_client` holds the hello, candidate and summary examples to the client.
- **A pulled document's kind is its front-matter `kind`, never its `Source:` word; the pull configuration is checked when it is
  loaded (D18, D19).** D18: make-doc wrote no `kind` into the front matter, so `tks add` took a pulled document's kind from the
  `Source:` header word. An adapter's `header_source` (or a `meta.source`) that is not a kind word filed the document wrongly: a
  ticket source with `header_source: notes-tool` became a `note`, a summary with `bug-desk` a `ticket`, unless the daily passed an
  `add_kind`; `meta.source` replaced the header without the word check. make-doc now writes `kind: <add kind>` (the meta's
  `add_kind`, which the run copies from the source's `add_kind` as it copies `header_source` and `name_prefix`; else the add kind of
  `meta.kind`: `design_doc` = design, `email` = mail, `meeting_summary` = meeting, `ticket`, `slack`), `tks add` reads it before any
  header word, and `meta.source` follows the `header_source` rule (1-40 of `a-z 0-9 - _`; a drop-folder file's `Source:` header is
  `meta.source`, so a file whose `Source:` is not such a word is refused at make-doc rather than filed by a guess). `meta.add_kind`
  takes the seven add kinds only, as `pull_sources.json` does (a source-kind name such as `meeting_summary` is refused). D19: the
  sources were read leniently: a bad `add_kind` failed every `tks add` of the source (its mark held every run), a bad
  `header_source` / `name_prefix` refused every document, a `window`, `label`, `pulled` or `folder` of the wrong type became the
  default (`pulled: null` became false), the `skip_sender_patterns` / `skip_mail_rules` / `skip_ticket_rules` patterns were never
  compiled, an `excludes.toml` entry that is a number or a boolean became its Python text, and a site profile `scope` / anchor
  `name` of the wrong type became the default. `sources::sources` now checks every source key (type, `null` included, the word
  rules, the add kinds) and the shared keys the base reads (`design_inbox`, `owner_login`, `owner_addresses`, `owner_names`,
  `owner_user_id`, `skip_sender_patterns`, `skip_mail_rules`, `skip_ticket_rules`: types, and every pattern compiles);
  `parse_excludes` refuses a non-string entry; `Site::from_value` refuses a non-string `scope` / `name`. Every refusal names the key
  (`skip_mail_rules[0].sender`, `subjects[1]`, `secrets.api_key`), never the value. The store-path secret shapes (SEC-2,
  `SecretRules::for_config_dir`) stay lenient on purpose: a store path never refuses for a config problem, and `tks daily` refuses
  the same file at load. Spec: `pull-config.md`, `source-adapter.md`, `site-profile.md`, `document-format.md`, the
  `document_meta` / `pull_sources` / `excludes` schemas (excludes entries are strings; `number-coerced.toml` moved to `invalid/` as
  `number-entries.toml`) and their examples. Conformance: new function `pull.sources` (53 cases: every `pull_sources` example,
  one per refusal, near misses), 6 new `pull.build_document` and 6 new `pull.match_excludes` cases; the 10 recorded
  `pull.build_document` results that write a document now hold `front.kind` (regenerated; the two HR-0 deviation cases get only the
  `kind`). Class tests `class_pulled_document_kind_does_not_depend_on_the_header_word` (tks-agent: build, write and `add` without
  `--kind`, 17 kinds and words, 7 refusals) and `class_source_config_is_refused_at_load` (tks-pull: every key of `pull_sources.json`,
  `excludes.toml` and `site.json`, wrong type, unknown key and pattern that does not compile, with near misses); spec test
  `class_every_example_config_pattern_compiles` (every shipped example configuration loads and every pattern in it compiles).
- **The `tks-cli` integration tests run their stub adapter through `/bin/sh` too (D53).** `class_candidate_listing`,
  `class_automated_items` and `class_daily_cli` wrote the Python stub adapter with mode 0755 and named it as the adapter's `argv`, so
  the daily run executed a file the test had just written: the same ETXTBSY window as `adapter::tests` (a child another test thread
  forked in between holds the writing descriptor until its own exec). The stub is now written with the default mode and the
  adapter is `["/bin/sh", "-c", "exec python3 \"$0\" \"$@\"", <stub>]`, so `python3` only reads it. The other sites of the pattern
  stay: `tks-pull` `adapter.rs` `class_test_adapter_scripts_run_while_other_threads_fork` executes scripts on purpose to count the
  failures it avoids, and `conformance-rs` `class_corpus_python_resolved_before_env_clear` writes 0755 files it only resolves, never
  runs; `daily.rs` `class_one_parser_reads_candidate_last` already runs `/bin/sh <script>`.
- **The document views never run ahead of the database, the search index is kept only under its own snapshot's key, and
  `documents.get` and `documents.list` agree (D12, D13, D30).** D12: the catalogue (`documents.list`, every row's `doc_title` /
  `doc_date`, `doc=` selectors) read the manifest file, which a put writes inside its unit of work before it commits its rows; a
  reader in that window, or after a crash there until the next writable open records or heals it, showed revision N+1 (its date,
  and the head of the document file, which already holds the new text) beside revision N's rows. `CatalogData::hold_to_db` now
  takes each document's revision from the `documents` table: an entry ahead of it is shown as it was at that revision (its listed
  revisions up to it, that revision's listed date or the stored revision's anchor date, the head of that revision's stored text).
  An entry without a row is still shown: `poc.ingest_doc` writes a new document's entry and file and leaves its row to the next
  backfill, so a row-less entry is a committed state too, and the create of a new document (no earlier revision to show) is left
  as it was. `documents.get` reads the same entry (`read::document_entry`). TLA+: `IncrementalIngest_asis_catalog` is now
  `m_catalog`. D13: the read path runs no unit of work, so the index stamp (`stamp`: the revision stamp and the content digests)
  and the rows the build reads are separate reads of the database, and a write and its undo between them (a fix applied, then
  undone) leave a stamp equal to the first one while the rows are the middle state's; that index was kept in memory and on disk
  under the first stamp and answered every later read. An index is now kept (in memory and on disk) only when the read key
  (`retriever_key`: the change counters, else the change token, and the manifest) held from before the retriever's state was read
  to after the build; the counters only grow, so a write and its undo move them although the content is the same again. Otherwise
  the index answers that one read and is not kept. A retriever state read across a commit is not kept either, and `stamp` keeps
  its per-table digests only when the counters did not move while it read them. TLA+: the as-is build had `m_postcheck`'s
  constants (`PostCheck` and `KeyHasCounters` off), so no row changes; the base model describes the build now. D30:
  `documents.list` showed the title of the document file's head and `documents.get` the manifest `title`; both now use one rule
  (`read::view_title`: the manifest `title`, else the head's title). `possible_hr` is a plain flag: it is accepted and dropped by
  `documents.put` as before, and the `possible_hr` argument of `documents.list` (a boolean, as before) and `facts.search` is
  accepted and ignored (it filtered on a flag no document carries, so `true` answered nothing); the `flags` description of
  `tks_add_document` no longer names any content for it. The output key `possible_hr` (always false) stays, as
  `common.schema.json#/$defs/document` requires it. `commitments.query` on a database without the table answers the default order
  of the answer with rows (`relevance` for a text query). Class tests `class_catalogue_never_shows_an_uncommitted_revision` and
  `class_document_get_and_list_agree` (tks-l1) and `class_index_built_across_a_write_and_its_undo_is_not_kept` with its near
  misses (tks-engine, a test hook between the stamp and the build); e2e `e2e_concurrent_puts_manifest` checks the catalogue
  against the database during the puts (MUST) and the new `e2e_search_index_aba` (MUST).
  `class_add_and_ingest_store_the_same_document` (tks-agent, D21) read the stored title through `documents.get`; it now expects
  the view's title (the file's first line for a file without a stored title) and checks the title `add` stored separately (still
  none for such a file).
- **`tks daily finish` runs the post-pass for every document its reconcile completed; `tks daily postpass` catches a finished run up
  (D55).** `cmd_finish` ran the redo prune, the commitment fix rules and the anchors only when the reconcile `run --docs` exited 0,
  and an exit 3 added no failure line. Without a transport, the finish drain releases a reopened or new model step as `cannot_do`
  (needs attention); the reconcile takes only complete documents with no step needing attention, so it reconciled the others
  and exited 3, and none of them got the fix rules. `postpass_rule` now decides: exit 0 runs it for every complete document, as
  before (the output is unchanged; `postpass.left_out` appears only when something was left out). An exit 3 that
  `only_unanswerable` explains (outcome `partial`; the stop is not a budget, `stop_requested`, `worker_error` or `client_error`;
  every release is `cannot_do`; no client error or worker crash; the reconcile is present and complete; nothing withheld) runs it
  for every complete document that has no pending, leased or needs_attention work item in a status read after the run, and the
  digest names the others (`run --docs exit 3: N doc(s) with model steps the drain cannot do (...); the post-pass ran for the other
  M, the next run continues them`). Any other exit 3 (no report, no status, an exit 3 no open step explains) skips it with the line
  `run --docs exit 3: partial (stopped: X); the post-pass did not run`; other exits keep finish's own line. For runs that finished
  before, `tks daily postpass [--run RUN]` runs the fix rules (until a plan is empty) and the anchors of a FINISHED run exactly as
  `finish` runs them, for its complete documents without an open step and not pending a redo prune; it is refused while
  `out/.daily.lock` exists or a writable server holds the workspace lock (lock-fix, as `begin`), and a second call plans 0. The
  CLI's `commitments fix plan` is not a substitute: it uses every rule (`stale` included) and no DP-5 cross-document scope.
  `tks daily --help` lists `postpass`. Spec: `spec/schemas/cli/daily_postpass.schema.json` (new `cli` area), `docs/sop/daily.md`.
  Class test `class_finish_applies_fixes_when_only_unanswerable_items_remain` (tks-agent, 6 worlds x 0 / 5 unrelated documents,
  near misses: each budget / stop / crash / client stop, a release for another reason, a client error, a worker crash, an
  incomplete or absent reconcile, a withheld document, no report, no status, an exit 3 no open step explains, exit 2, exit 0);
  e2e `e2e_finish_postpass_with_unanswerable_steps` (MUST). When every left-out document already waits for a person, D57 folds the
  line into the digest's "Needs you" line.
- **`tks agent redo` puts the work items of the steps it reopened back into the queue (D56).** A redo reopened the steps in the
  passes files and removed the stamps, but the steps' work items stayed `submitted`. `tasks.status` counts items by state, so the
  daily's `pending` showed the document `left 0` and never offered it to its extractors; only a `tasks.next` naming the document
  reopened a submitted item lazily, and the first such caller was often the finish drain without a transport, which released it as
  `cannot_do`. `Tasks::requeue_reopened(doc)` (one transaction) sets every item of the document's current revision (its
  `state_digest`) in state `submitted` or `needs_attention` whose step the passes state asks for again to `pending` with 0 attempts;
  answered steps, other revisions' items and pending or leased items are left alone. `redo` calls it for every redone document; its
  answer gains `requeued` (ids per document, the total at the top) and its text line `N work item(s) back in the queue`. A second
  redo of the same documents requeues the items a drain without a transport released to needs attention. A document redone by hand
  with `tks passes redo DOC --step ...` still waits for a `tasks.next`. Spec: `spec/schemas/cli/agent_redo.schema.json`; TLA
  WorkQueue: guard `RedoRequeues` (the base config has it on), mutant `m_redorequeues` violates `AllAnswered` (as-is before D56).
  Class test `class_redone_document_is_offered_to_the_next_daily` (tks-agent, 6 worlds x 0 / 5 unrelated documents, 3 of them with
  a transport-less drain and a second redo; near misses: nothing offered before the redo, a document not redone is never offered,
  nothing offered after the extraction).
- **A document that waits for a person is named once in the digest, and is not a failure (D57).** After D55, a finish whose
  reconcile left out only documents whose steps wait for a person printed the D55 line `run --docs exit 3: N doc(s) with model steps
  the drain cannot do (...)` and counted it in "N failure(s)", although the same digest's "Needs you: N doc(s) need attention (...)"
  line already names those documents (the fixtures' R09 document, which the fake model always refuses, got "1 failure(s)").
  `fold_into_attention` now decides: when every document the rule left out is one the "Needs you" line counts (the
  `pending_summary` rows with `needs_attention`, read before the reconcile), the D55 line is neither printed nor counted and the
  "Needs you" line ends `; the post-pass ran for the other M, the next run continues them`. A left-out document that line does
  not count (for example one whose step first waited during the reconcile) keeps the D55 line, and it counts as a failure; the
  other exit-3 lines (`partial (stopped: X)`, no report) are unchanged. `postpass.left_out` still names every left-out document.
  The harness check H-BACKUP is back to "finish reports no failure" (the relaxation D55 added is removed: R09's digest has no
  failure again). Class test `class_digest_does_not_count_a_wait_for_a_person_twice` (tks-agent, 6 worlds x 0 / 5 unrelated
  documents, 1 or 2 documents waiting, with or without another failure beside them; near misses: one left-out document the "Needs
  you" line does not count, no "Needs you" line, a real reconcile failure, exit 0); e2e `e2e_finish_postpass_with_unanswerable_steps`
  now expects no D55 line and the note on the "Needs you" line naming X.
- **The remaining standard stable sorts go through one shared sort body too (SZ-1).** `slice::sort`, `sort_by`, `sort_by_key` and
  `sort_by_cached_key` compile a whole merge sort per element type and closure; the read crates (engine, dates, asks, search,
  ontology, matcher, owner-rule, candidates, store, core) and a few later call sites (agent, l1, schema, workspace, pull) still
  called them directly, 842 KB of the shipped binary was sort code. Their product call sites (97, test code unchanged) now use
  `tks_core::SortDyn` (`sort_dyn` / `sort_by_dyn` / `sort_by_key_dyn` / `sort_by_cached_key_dyn`), which runs the standard stable
  sort once on a permutation of indices with the same comparator: the same order, equal elements kept in place
  (`every_sort_equals_the_std_stable_sort`). Unstable sorts are unchanged. `cargo build --profile dist --bin tks`: 19,897,256 ->
  19,414,120 B (-483,136 B). Cold CLI reads on a 3,000-document synthetic workspace, 7 interleaved rounds, medians: every command
  within 1.5% and byte-identical output (total of medians 1.038 -> 1.032 s).
- **SQLite without the C APIs nothing calls (SZ-2).** `rust/.cargo/config.toml` adds `SQLITE_OMIT_DEPRECATED`,
  `SQLITE_OMIT_SHARED_CACHE`, `SQLITE_OMIT_PROGRESS_CALLBACK`, `SQLITE_OMIT_DECLTYPE` and drops `SQLITE_ENABLE_COLUMN_METADATA`
  (the bundled build's default). No crate opens a shared cache or sets a progress handler, and rusqlite's `hooks`, `trace`,
  `column_decltype` and `column_metadata` features, the only callers of those functions, are off; a reference to a removed
  function would fail the link. SQL, the planner (STAT4 stays) and the settings TKS uses are unchanged. Dist: -13,344 B.
- **The MCP server answers every request line (D28).** `tks mcp` used to skip a line that was not a JSON object (the client then
  waited for ever), answered an object without `method` with `unknown method None`, read a line of any size into memory and stopped
  at the first line that was not UTF-8. Now (`tks-mcp` `serve`, `handle_line`, `handle`): a line that is not UTF-8 or does not parse
  is -32700, a JSON value that is not an object is -32600 with id null, and so is a batch array (batches are not supported: MCP
  2025-06-18 has none, and one object per line keeps one answer per line), an object without a string `method` is -32600 with its
  id; a notification and a blank line still get no answer. A line over 2 MiB (`MAX_LINE_BYTES`, the L1 `limits.request_bytes` and
  the HTTP body limit) is -32000 `TOO_LARGE`: the reader keeps at most 2 MiB of a line, reads the rest through to its newline
  without keeping it, and serves the next line. The recall text block is cut by bytes against `tks_recall::PAGE_BYTES` (a byte
  budget: the page is built by bytes) at a character boundary, the `…` inside the budget; before it was cut at 12,000 characters, up
  to 48,000 bytes. docs/mcp-tools.md "Request lines", `mcp/jsonrpc/error.schema.json`. Class test
  `class_mcp_answers_every_request_line`; conformance `mcp.session` cases fed as raw lines (`lines`); e2e
  `e2e_mcp_answers_every_request_line`.
- **Workspace configuration files are read from one directory, and a present file that cannot be used is refused (D32, D33).**
  D33: the alias guard and the entity anchors read `<corpus>/config/`, the holiday calendar and the pull files `<root>/config/`; the
  two differ whenever `corpus_dir` is not `.` (the default is `corpus`), so a file put in the documented place could be silently
  unused. Now one locator (`tks-core` `config_dir::locate`) reads `alias_guard.json`, `entity_anchors.json` and `holidays.json` from
  `<root>/config/` first and from `<corpus>/config/` as a fallback, so a workspace whose files are only in the corpus keeps working;
  when both directories hold the file the root's is read and a warning on stderr names both (once per process). A relative word file
  is relative to the directory that holds `alias_guard.json`. An environment workspace (no root) reads its corpus only. The pull
  files stay `<root>/config/` only: they were never read from the corpus. D32: a present file that did not parse, or held a value of
  the wrong type, was ignored (alias guard, anchors: all defaults), dropped item by item (anchor names, seed aliases) or read three
  ways (holidays: a non-string alias an error, a non-string `through` ignored, a non-boolean `major` false); an agent section that
  was not a table was ignored and `[passes]` keys were never checked. Every reader now refuses such a file in the wording of the pull
  configuration (D19), naming the file and the key, never the value: `alias_guard.json` (`word_files`, `extra_words`, `allow` lists
  of strings, `min_chars` a positive integer), `entity_anchors.json` (names trimmed once; a name under 2 characters after trimming
  refused), `holidays.json` (every entry key typed), `seed.json` (a non-string alias refused; an entity id in two groups is a named
  warning, the later one still applied last), `tks-agent.toml` (a non-table section refused; `[passes]` keys are the PassConfig field
  names of `poc.passes`, values integers). Where a refusal would stop reads it is a warning: the alias guard refuses in the commands
  whose job it is (`alias_guard check` / `remove`, `split`) and warns once in the reads that only use it (project matching, the
  backlog, `tks check`), which keep the default guard. Word files: an entry is cut at the first `/`, TAB or space (hunspell
  morphological fields after a TAB were part of the entry) and a `#` line is a comment. docs/workspace-config.md §1.1, §1.2, §5-§9,
  docs/word-lists.md, the `config/alias_guard`, `entity_anchors`, `holidays`, `seed` and `agent` schemas (`[passes]` names its
  keys) and their examples (`entity_anchors/invalid/name-with-spaces-around.json` moved to `valid/`: it is trimmed). Conformance:
  new functions `config.load` (every `config/{alias_guard,entity_anchors,holidays,seed,agent}` example, one refusal per key type,
  near misses) and `config.word_line`. Class tests `class_present_config_files_are_read_or_refused` and
  `class_workspace_config_has_one_directory` (tks-cli); e2e `e2e_config_dir_with_corpus_subdir`.
- **TLA+ `asis_*` rows exist only while a gap is open (WP19).** The rows whose guard the build now has were flipped to `m_*`
  (PullWatermarks `m_adapterskip`, `m_adaptertrunc`, `m_alllisted`, `m_reoffer`, `m_reofferwindow`; CacheCoherence `m_st1`,
  `m_mw1`, `m_lv1`; WalOpen `m_rc38`; UndoComposition `m_fr2`); `spec/tla/README.md` says to flip a row in the change that closes
  its gap. `UndoComposition_asis_sg3` stays: SG3-1 keeps a person's undo of a review-row close (`tks_triage::autoclose`), but
  `commitments fix undo` records nothing, so the next plan of the same documents (`tks daily postpass --run RUN`, a later run's
  DP-5 plan that touches the rows) applies the undone corrections again on unchanged evidence. Coverage: every guard constant has
  a mutant; `WorkQueue_m_nolock_accepted` now breaks `AtMostOneAccepted`; `KeepsOneAccepted` has no guard constant to turn off;
  every module has a `v_deep` variant.
- **MCP texts and hints say what the tools do (D29).** Every tool of every catalogue (`daily`, `owner`, `full`, `spec`, `legacy`,
  `all`) now states all 4 annotation hints, false ones included (`tks_mcp::hints`): the daily family kept only the true hints of the
  spec entry, `tks_poc_*` had `readOnlyHint` alone, `tks_recall` two hints and the legacy tools none, so a client applying the MCP
  defaults read `tks_add_document` and `tks_review_answer` as destructive and every tool as open-world. A tool of an operation of
  `spec/mcp-tools.json` states that entry's hints; `facts.recall` and `poc.*` (not in the spec) take them from the dispatcher's
  table: read-only when not mutating, destructive only for `poc.prune_idempotency` (it deletes stored rows), idempotent (reads, and
  writes that take an idempotency key), never open-world. `tks_events` says "newest first" (`registry_events.listing` walks the
  log from its end); `tks_review_next`'s `kind` names all 9 kinds its enum allows. `tks mcp --tools <unknown>` and the conformance
  adapter give one message, `unknown catalogue "<name>": one of daily, owner, full, spec, legacy, all`
  (`tks_mcp::unknown_catalogue`). The crate doc and Cargo description name the 6 catalogues (the doc said `daily` was the
  21-tool catalogue). A subject-directed `facts.ask` whose slot a cross-slot edge closed answers `DECOMPOSED` with `members` and
  `decomposed_into` (the shape `tks_ask.output` requires now, as `answer_via_object` already answered) instead of an empty
  `evidence`. `facts.history` answers the view it was asked for: `view: "slot"` on the slot view (it had none), `view: "owners"`
  on the owners view (it said `owner_history`). Spec: `tools-list.result` (annotations required, all 4), `FactsHistoryResult`,
  the `facts.history` output in `mcp-tools.json`, `tks_history.output`, `tks_ask.output`, examples. Class tests
  `class_every_listed_tool_states_all_four_hints`, `class_enum_parameter_texts_list_every_value`,
  `class_order_words_match_the_listing_order`, `class_crate_texts_name_every_catalogue` (tks-mcp),
  `class_unknown_catalogue_message_lists_every_catalogue` (tks-cli), `class_a_decomposed_ask_names_its_members_and_slots`
  (tks-engine), `class_history_answers_the_requested_view` (tks-history); re-recorded `mcp.catalogue` goldens and `mcp.session`
  deviations (`d29`).
- **The e2e my_asks expectations follow the fixture's words and the lapse grace (D36, D40).** E-MA-5 (R05, 2030-03-08) asked
  for the 3pm-sync chat promise as `lapsed`, but its window ended 2030-03-05 and a short-horizon promise lapses only once the
  window is more than `LAPSE_GRACE_DAYS` (3) days past (`tks-asks` `chat.rs`, pinned by the class tests of `class_chat.rs`): on
  03-08 it is 3 days past, so the reader still sees it `overdue`. E-MA-5 now expects `3pm sync: overdue (2030-03-05)`, and the new
  E-MA-16 (R06, 2030-03-11, the first run after the grace) expects `3pm sync: lapsed (2030-03-05)`; E-MA-14 keeps it lapsed at the
  end. E-MA-11 (R12, SHOULD) and E-MA-13 (R14) named the row `rollback runbook draft`, a phrase the fixture never says: m-009 asks
  "can you send a draft by Thursday 2030-03-21?" and its canned row is `Rowan Vale sends a draft of the Quarry rollback runbook by
  2030-03-21.`. E-MA-11 now expects `rollback runbook by 2030-03-21: due_soon (2030-03-21)` (that row, in the due-soon band; the
  harness reads a phrase of more than 7 words as prose) and E-MA-13 `draft of the Quarry rollback runbook: done`. No code changed;
  `tests/e2e/known_failures.json` is empty.
- **Concurrent adds of one kind and date get distinct ids; every one is stored (D48).** `tks agent add` (and the daily's add) reads
  the first free `<prefix>-<date>-NN` with `documents.get`, then puts the document under it. Another add of the same kind and date
  that stored its document in between took that id; the put refuses an id that holds another external key (checked under the
  database write lock of its unit, D05), but `add` read every `DOCUMENT_KEY_CONFLICT` as a re-add of its own key, put again under
  the same id and failed: the document was not stored (on the as-is build 32 to 38 of the 56 adds failed in each of 7 runs of the
  e2e). Now a conflict that names the id the add tried takes the next free number and puts again; a conflict naming another id is
  still a re-add (the key's own document gets the revision). The id is still chosen outside the put's unit, because a Level-1 client
  cannot hold the database lock across calls and the lock order (the workspace `flock`, then the unit) has no layer for it; the
  put's own check is the single point where an id is taken, and each retry moves past a number another document now holds, so the
  loop ends. No TLA+ model covers it: IncrementalIngest's documents are a fixed set (a put names its document), and its `PutLock`
  guard already models the check under the lock. Class test `class_concurrent_adds_of_one_kind_and_date_get_distinct_ids`
  (tks-agent); e2e `e2e_concurrent_adds_distinct_ids`.
- **A person's undo of the commitment fixes sticks until the row's evidence changes (D58).** `commitments fix undo` (one file or
  `--run RUN`) restored the rows and took the corrections out of the sidecar, but recorded nothing, so the next `finish` post-pass
  or `tks daily postpass` planned and applied the same corrections again (WP19 finding F1; TLA+ UndoComposition `StickyUndo`).
  `ops::apply` now writes, in the undo file, `planned_on`: per corrected row the planner rules of its correction and the evidence
  they were planned on (the row before the apply: each document its rules read, the row's own and a copy's canonical's, as
  `[doc, current revision, sha256 of the document file]`, and the row's `kind`, `text`, `quote`, `source_doc`; the same role as
  SG3-1's `before_json.evidence`). `ops::undo` records each rule correction of a row it restored in the corrections sidecar
  (`commitment_fixes.json`, new key `undone`: `{rec_id: [{rule, canonical?, evidence, at, undo_file}]}`; an undo file written
  before D58 gives the rules `sidecar_after` added and the restored row's evidence now). Every plan (`ops::plan_opts`; `plan`,
  `plan_scoped`, `fix plan` / `fix apply`, the post-pass's DP-5 plan) leaves out a correction of a marked rule (for `duplicate`, of
  the same canonical) while the row's evidence equals the mark's, and lists it in `undone_kept`; another correction of the same row
  is planned. A changed document, a new revision or a re-extracted row makes it plannable again, and an apply of the correction
  (the post-pass after the change, or a person re-applying by hand: `fix apply --plan FILE`, or `fix plan` / `fix apply
  --include-undone`) drops its mark. `fix plan` prints how many rows it left out (`--json`: `undone_kept`, `undone_kept_ids`,
  `undone_kept_by_rule`); `tks daily postpass` / `finish` report `fixes.undone_kept`. Storage: no table and no migration (the
  numbered, forward-only migrations of `tks-store/sql/poc_migrations.{json,sql}` are unchanged); the sidecar keeps `version` 1
  and gains an optional key, which an older binary ignores when it reads the sidecar (`load_sidecar` reads `corrections`) and
  keeps when it rewrites it (every writer loads the whole object and changes `corrections` only); the undo file keeps version 2
  with an optional key (`spec/schemas/state/commitment_fix_undo.schema.json`), which an older binary's undo ignores. TLA+:
  `UndoComposition_asis_sg3` is now `m_sg3`. Class test `class_undone_fix_is_not_reapplied_until_its_evidence_changes`
  (tks-agent: 6 worlds x 0 / 5 / 20 unrelated documents, two runs undone newest first, the evidence changed by an edited document
  file and by a new revision, the near miss of a later restatement hidden by rule `duplicate`, the undo of the undo); e2e
  `e2e_undone_fix_stays_undone` (MUST).
- **A reconcile keeps a commitment fix's hide while the row's evidence is unchanged (D43).** `commitments apply` (the store write
  of `passes reconcile`, `tasks.reconcile` and the daily finish) derives a row's flags again from its record
  (`set_commitment_flags` replaces them whenever the record yields a flag such as `owner_unverified`), which drops a fix's hide
  (`duplicate`, `template,noise`, `stale`); `reapply_corrections` then put the hide back only when no other column of the same
  sidecar correction had moved to a third value. A correction that also set the writer (`stated_by` + `duplicate`, the common
  case) lost its hide whenever a reconcile wrote another writer or day; before DP-4 (12-26) even the correction's own values
  counted as moved, which is what live showed on 4 rows (12-19 to 12-25, re-hidden by the next daily). The reapply also put a hide
  back on a row whose document had changed. Now `ops::apply` records in each applied row's sidecar entry the evidence it was
  applied on (new optional key `applied_on`: D58's evidence, `[doc, revision, sha256-16]` of the row's document and, for a copy,
  its canonical's, and the row's `kind`, `text`, `quote`, `source_doc`, as the apply leaves the row; `RowEvidence` moved from
  `tks-commitment-fix` to `tks_engine::commitments` so the reapply reads the same definition). `reapply_corrections(store, ws)`:
  while the row's evidence equals `applied_on` (or the entry has none: written before D43), the correction's hide marks
  (`HIDE_MARKS`: those `set` adds over `old`) go back on the row even when another column moved (that column keeps the
  reconcile's value and the correction is counted `changed`, as before); when the evidence changed, the correction is not applied
  again and its hide marks are taken off the row, so the next fix plan weighs it again (the rule of D58's undo marks). The read
  side is unchanged (a row is hidden by its flags; `also_in` still reads the sidecar). Storage: no table, no migration; the sidecar
  keeps `version` 1 and gains an optional per-entry key that older binaries ignore and keep (their apply merges a new correction
  into the stored entry, so an entry an older binary re-applied after its evidence changed keeps the older `applied_on`: the next
  reconcile then takes that hide off and the next plan hides the row again). TLA+: UndoComposition gains `HideApply` / `Reconcile`, the
  guard `HideOnEvidence`, invariants `HideSurvivesReconcile` and `StaleHideDropped`, and the as-is mutants `m_reconcilehide` /
  `m_reconcilestale`. Class test `class_reconcile_keeps_fix_hides` (tks-commitment-fix: duplicate through the real rule, template
  and stale corrections x same answers, another `stated_at`, another writer, the row's document edited, the canonical's document
  edited, near misses: another row of the document rewritten, an unrelated document edited x mail / ticket / chat x 0 / 20
  unrelated documents; 126 worlds, 60 fail on aea46ac9).
- **An ask in a group direct message is the reader's when it is spoken to them (D45).** A group DM (`Channel: Group DM with ...`,
  several people, no channel name) was read as a conversation of many: `direct::direct_to_reader` took a message as spoken to the
  reader only in a direct message, a conversation the reader and the author alone speak in, or an answer to the reader's message.
  Measured on a synthetic group-DM world (class test below) and on the DEV sets: an ask by name or by @-mention is read as the
  reader's (the addressee rules' vocative and mention), and so is `you` in an answer to the reader's message or post (OA-1); two
  forms were wrong. (1) A group DM whose header names one other person (`Group DM with <Name>`: the reader and that person are the
  only people it names; 64 of 173 group DMs of a DEV copy, each with one speaker besides the reader) is a conversation of two, as a
  direct message is (`direct::two_named`), unless the message itself speaks to more people (a group word such as `Hey team`, or an
  @-mention: the header does not list every member then). (2) A message that opens with the name of another participant
  (`Caspian, could you ...`; a speaker of the conversation or a person its header names) is spoken to that person, even right after
  the reader's message (`direct::names_other_participant`); OA-1 bound such an ask to the reader. A question worded for everyone
  (`can you all ...`) stays no one person's to do, as `request_to_you` reads it. DEV (a4-a9, holdout; audit #10's copy no longer
  exists): 2 new default-view items on every set (a one-name group DM ask to add a department to an access rule, a review request),
  both judged asks and open by 2 blind judges, the first the gold-open ask W6-A18 of audit #6 (a6 R .707 -> .724); no item left the
  default view, P and P_status unchanged on every set (both items lie outside the audits' scope documents); rule (2) moves no
  stored row on any DEV copy or the live copy. Class test `class_group_dm_ask_spoken_to_the_reader` (tks-commitment-fix: by name,
  `you` after the reader's message, @-mention, a reply to the reader's post, one other person named x2; near misses: a question to
  everyone, an ask of another member by name or by @ after the reader's message, a one-name group DM message that greets a team and
  copies others, worded for a group, the reader's own message, an unnamed ask in a three-person conversation; x 0 / 20 unrelated
  documents; through the real fix plan and `commitments.asks`).
