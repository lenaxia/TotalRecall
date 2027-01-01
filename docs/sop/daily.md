# Procedure: the daily unattended ingest (template)

**Trigger**: a scheduler (cron, a systemd timer, an agent platform's trigger), for example weekdays at 07:00 and 13:00, or a person
saying "run the daily ingest".

**Goal**: everything new since the last run of every configured source is a document of the workspace, extracted and reconciled; the
owner gets ONE short digest when something came in, failed, or needs them, and nothing otherwise. Read-only on every source.

The deterministic half is `tks daily`: the lock, the backups, listing and fetching through the sources' adapters, the bookkeeping,
the closing run, the digest. The agent running this procedure does the judgement (which candidate is worth a document) and answers
the model prompts (or a configured model transport does: `tks agent run`).

## Parameters

A deployment's wrapper of this procedure sets them.

- **WS**: the workspace. **RUN_ROOT**: where run directories go (default `<WS>/out/daily-runs`). **BACKUPS**: the backup directory.
- **guard** (optional): a command that exits 0 when the sources' credentials are valid (a pre-run auth check). Absent: no gate.
- **digest target**: where the digest goes (a chat thread, a mail, a file). **max_items** (default 15): most candidates per source
  per run; the next run continues where this one stopped (`candidates --source S --max-items M` overrides it for S).
- **environment**: whatever the source adapters need. The site profile is `TKS_SITE`, else `<WS>/config/site.json`
  ([spec/site-profile.md](../../spec/site-profile.md)); a profile that does not load stops every command (exit 2), and `begin`
  refuses adapter sources when no profile is configured (write `{"version": 1}` for none).
- RUN_ROOT, BACKUPS, the review directory and the number of backups kept may instead be set once in the `[daily]` table of
  `<WS>/tks-agent.toml` (`run_root`, `backup_dest`, `review_dir`, `keep`); a flag wins over the table.

Related procedures: [drain.md](drain.md) (answering the model prompts as an agent) and [precheck-judge.md](precheck-judge.md) (one of
the two judges of the review-pack pre-check).

`D="tks daily --workspace $WS --run-root $RUN_ROOT --backup-dest $BACKUPS"`, `A="tks agent"`. Every `$D` command prints one JSON
object.

## Hard rules

1. **Gate quietly.** If the guard exits non-zero, stop: no digest, no files.
2. **One run at a time.** `$D begin` exits 3 (`locked`) when another run holds the lock: stop. Never delete `out/.daily.lock` by hand;
   a lock nobody touched for 3 hours is taken over by the next `begin` (exactly one, when several start at once), which RESUMES that
   run. A `begin` that fails (exit 2) leaves no lock behind: fix the cause it names and run `begin` again.
3. **Fetch through the tool.** Items are fetched with `$D take` (the source's adapter or the drop folder writes the files); never
   retype or summarise a document body, and never call anything that sends, replies, moves, flags or edits in a source.
4. **Two identities when the review step is on** (`[passes] review = 1` in `tks-agent.toml`, off by default): review prompts are
   answered by a second answerer, never by the extractor.
5. **Touch the lock while you work.** Every `$D` step touches it, and so do `$A next` / `$A answer` under the run's `answerers`
   ids (or one of them with a helper number: `<extractor id>-2`) and every round of `$A run` / `$A drain` given `--daily-run <run_id>`; between them, run `$D pending` (it also tells you what
   is left). Limit: the lock names a run, not a session. A session presumed dead (3 hours without a touch) whose run was taken over
   and resumed passes the lock check beside the new session, and nothing can stop it; so never leave a live session 3 hours without
   a touch, and stop a session whose run was taken over.
6. **The digest is the only output.**

## Procedure

### 0. Begin
```
$D begin --max-items <max_items>
```
Exit 3: stop (rule 2). Exit 2: report the message as the only failure in the digest. The output names `run_id`, `windows` (since when,
per source; `null` = never pulled: `$D source --source S --status skipped --reason "never pulled"`, the owner sets a start date with
`candidates --since`), the `answerers`, and `resumed` (a crashed run is continued; items already handled are not fetched again).

### 1. Candidates and judgement, per source in the configured order
```
$D candidates --source S [--max-items M]
```
Each candidate has `key`, `last`, `handled`, and what its adapter shows (`title`, `senders`, `status`, `channel`, `preview`, ...).
Excluded, automated and unchanged known items are already gone (`dropped` counts them). Take items a person wrote to the owner or the
owner took part in; drop newsletters and calendar traffic. Take an automated item when it may be addressed to the owner (it names
them, is assigned to them, is a direct message to them) or asks for an action or an acknowledgement; TKS judges every automated item
when it is fetched and drops the notifications itself, and a `drop` with an automation reason is judged the same way (the item may
be written). Take every drop-folder candidate: the owner put it there.
```
$D take --source S --key K1 --key K2 ...        # written / skipped / excluded / not_addressed / error per item
$D drop --source S --key K1 ... --reason "<why>"
$D source --source S --status ok                # or --status error --reason "<one line, no document text>"
```
Every `take` of a source failing with the same error: mark the source `error` and continue with the next one; its mark stays, so
the next run lists the same window again.

### 2. Add
```
$D add
```
`added` lists every document with `change` created / revised / unchanged; `next.to_answer` are the documents with model steps.

### 3. Answer the prompts
With a configured transport: `$A --config $WS/tks-agent.toml run --daily-run <run_id> --docs <docs>`. As an agent: loop
`$A --config $WS/tks-agent.toml next --as <extractor id> --role extract --docs <docs>`, write each answer file, then
`$A --config $WS/tks-agent.toml answer --as <extractor id> <files>`, until nothing is left. Stop at a clock time you set when you
start; `finish` reports the rest as incomplete and the next run continues them.

### 4. Finish
```
$D finish
```
It runs the post-passes on the complete documents, reconciles and applies them, applies the commitment fix rules (each pass with its
own undo file; undo a run's corrections with `tks --workspace $WS commitments fix undo --run <run dir>`, all files newest first),
writes the review pack, takes the closing backup, moves the pull marks of the sources handled completely, builds the digest, checks
recall through the MCP server, deletes the fetched files and releases the lock. `digest.post` says whether to post.
When the reconcile exits 3 only because of model steps the drain cannot do (no transport: steps released `cannot_do`, or waiting
for a person), the post-pass still runs for every document the reconcile completed; the documents with those steps are left out
(`postpass.left_out`) and named in a failure line. When every one of them is already on the digest's "Needs you" line, there is no
failure line: that line ends with "the post-pass ran for the other M, the next run continues them" (D57). Any other exit 3 skips the
post-pass and adds a failure line (D55).

### 5. Post the digest (only when `digest.post` is true)
Send `digest.title` and `digest.text` unchanged to the digest target.

## What can go wrong

| symptom | cause | what to do |
|---|---|---|
| `begin` exit 3 | another run is going (or one died less than 3 h ago) | stop |
| `begin` prints `resumed: true` | the last run crashed | continue from the first step without recorded work |
| `candidates` exit 2, "never pulled" | the source has no mark in `config/pull_state.json` | mark it skipped; the owner sets a start date |
| `candidates` exit 2, `adapter protocol: ...` | the adapter printed something the protocol does not allow | fix the adapter ([spec/source-adapter.md](../../spec/source-adapter.md)) |
| every `take` of a source is `error` | the source is down or credentials expired mid-run | mark the source `error`; the next run repeats its window |
| `dropped.decided_before` in `candidates` | candidates an earlier run decided, unchanged since | normal: they are not offered again |
| `finish`: `incomplete` documents | answering stopped early | normal; the next run continues |
| `finish` failure line `run --docs exit 3: N doc(s) with model steps the drain cannot do` (or "Needs you" ending "the post-pass ran for the other M") | those documents' steps wait for a person or a transport | normal; answer them (or `$A redo --docs ...` again to put them back in the queue); the next run continues them |
| a finished run whose `finish` skipped its post-pass (`run --docs exit 3: partial ...`, or a build before D55) | the reconcile stopped early | once the cause is fixed and no run is going: `$D postpass [--run <run_id>]` runs the fix rules and the anchors for the run's documents that have no open step; a second call plans 0 |
