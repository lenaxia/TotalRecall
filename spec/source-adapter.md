# Source-adapter protocol `tks-source/1`

A **source** of the daily run (`tks daily`) is a place documents come from: a mailbox, a ticket queue, a chat workspace, a folder of
exported design documents. TKS reads one source type itself, the **drop folder**. Every other source is an **adapter**: an external
program the daily run starts once per request. The adapter talks to the real system and answers in JSON lines on its standard
output, so TKS never needs to know how the source is reached.

This page is the contract between the daily run (client: `rust/crates/tks-pull/src/adapter.rs`, run logic:
`rust/crates/tks-agent/src/daily.rs`) and an adapter. Schemas: `spec/schemas/adapter/*.schema.json`. The configuration that names
sources is described in [pull-config.md](pull-config.md) (`config/pull_sources.json`, `config/excludes.toml`,
`config/pull_state.json`).

## Configuring an adapter source

A source with `"adapter": {"type": "command", ...}` in `config/pull_sources.json` is an adapter source:

```json
{"sources": [
  {"name": "design", "kind": "design_doc", "adapter": {"type": "drop_folder"}, "folder": "~/tks-inbox/design"},
  {"name": "mail", "kind": "email",
   "adapter": {"type": "command", "argv": ["/usr/local/bin/lantern-mail", "--profile", "work"],
               "list_timeout_seconds": 900, "fetch_timeout_seconds": 300}},
  {"name": "chat", "kind": "slack", "label": "chat thread", "window": "time",
   "adapter": {"type": "command", "argv": ["orchard-chat"], "timeout_seconds": 1800}}
]}
```

| key of `adapter` | type | default | meaning |
|---|---|---|---|
| `type` | `"command"` | required | an external command (`"drop_folder"` is the built-in folder, `kind` must be `design_doc`) |
| `argv` | non-empty list of strings | required | the program and its leading arguments; a leading `~/` in the program is replaced by `$HOME` |
| `hello_timeout_seconds` | integer >= 1 | 30 | timeout of `hello` |
| `list_timeout_seconds` | integer >= 1 | 900 | timeout of `list` |
| `fetch_timeout_seconds` | integer >= 1 | 300 | timeout of `fetch` |
| `timeout_seconds` | integer >= 1 | none | when set, the timeout of both `list` and `fetch` (it wins over the two keys above); it never applies to `hello` |

A timeout that is 0, negative, fractional or not a number is ignored and the default applies. Other keys of the `adapter` object
are ignored by TKS.

The source's `kind` (`email`, `meeting_summary`, `ticket`, `slack`, `design_doc`) is the document kind of its items. How a kind maps
to the document's `Source:` line, file prefix, read-side kind and fidelity:

| source kind | `Source:` line by default | file / doc-id prefix | read-side kind | fidelity |
|---|---|---|---|---|
| `email` | `email` | `em` | mail | `RAW_TRANSCRIPT` |
| `meeting_summary` | `meeting-summary` | `ms` | meeting | `STT_SUMMARY` |
| `ticket` | `ticket` | `tk` | ticket | `RAW_TRANSCRIPT` |
| `slack` (a chat conversation) | `slack` | `sl` | chat | `RAW_TRANSCRIPT` |
| `design_doc` | `design` | `dd` | design | `DESIGN_DOC` |

An adapter changes the `Source:` line and the prefix per document with `meta.header_source` / `meta.name_prefix` (see
[document](#document)). The source-level keys `header_source` and `name_prefix` of `pull_sources.json` reach the documents of a
drop folder only; for an adapter source `name_prefix` only tells the digest which documents belong to the source.

## Requests

The daily run appends a subcommand and flags to `argv` and runs the program with:

* standard input: empty (`/dev/null`);
* environment: the daily run's own environment plus `TKS_SOURCE_PROTOCOL=1` (the protocol major);
* working directory: the daily run's.

| request | when | flags (in this order) | answer |
|---|---|---|---|
| `hello` | at the start of every `tks daily candidates --source S` | `--config DIR` | exactly one `hello` |
| `list` | right after a good `hello` | `--source S --since T [--until U] --config DIR --known FILE --decided FILE [--marks FILE] [--automation judge]` | zero or more `candidate`, then exactly one `summary` |
| `fetch` | once per key at `tks daily take --source S --key K...` | `--source S --key K --config DIR [--automation judge]` | exactly one `document` |

Each flag is one argument and its value the next (`--since 2030-03-03`). `hello` is not repeated before `fetch`: an adapter must
answer `fetch` without a preceding `hello` in the same process. `take` only fetches keys this run's `list` offered for that source.

* `--config DIR`: the workspace's `config/` directory. It holds `pull_sources.json` (where the adapter keeps its own settings, under
  top-level keys of its own), `excludes.toml` and `pull_state.json`. Read them; never write them.
* `--source S`: the source name (`[a-z][a-z0-9_-]{0,31}`). One adapter may serve several sources.
* `--since T`: the start of the listing window. Without an explicit `tks daily candidates --since`, it is the source's last mark
  (`pull_state.json` `last_pull`) **minus one day**, so consecutive windows overlap by a day. For a source with `window: day` (the
  default for `email` and `meeting_summary`) `T` is a date `YYYY-MM-DD`; otherwise it is `YYYY-MM-DDTHH:MM:SSZ`. An owner's
  explicit `--since` must be a date `YYYY-MM-DD` or an ISO time (`YYYY-MM-DDTHH:MM:SS...`) that names a real day and time (no
  month 00 or 13, no 02-30, no hour 24 or minute/second 60); anything else is refused before the adapter runs. It is passed as written (cut to its first ten characters for a day-window source).
* `--until U`: only to a source whose hello says `until: true`, and only when the owner passed `tks daily candidates --until`; `U`
  is an ISO time. The listing should end at `U`.
* `--known FILE`: [`known`](#the-known-file): the items already stored as documents.
* `--decided FILE`: [`decided`](#the-decided-file): the items earlier runs decided and the `last` they were decided with.
* `--marks FILE`: only for a `per_channel` source: [`marks`](#the-marks-file).
* `--automation judge`: only to a source whose hello says `automation: "judge"` ([Automated items](#automated-items)).

The files are written into the run directory before the request and are private to the owner (mode 0600).

## Framing

* The adapter writes **one JSON object per line** on standard output, UTF-8, each line ending with `\n` (a final line without one is
  read too). A line that holds only whitespace is skipped.
* Every non-blank line must be one JSON **object** with a string `type` of `hello`, `candidate`, `summary`, `document`, `error` or
  `log`. Anything else (invalid JSON, an array, an unknown or missing `type`, a non-UTF-8 byte) is a protocol error.
* Output is collected until the program exits; nothing is acted on before that. At most 64 MiB (67 108 864 bytes, counting one byte
  per line feed) may be written per request; more is a protocol error, reported at once (the program is stopped then).
* Standard error is collected too. It is not shown, except that its last line (up to 300 characters) is the reason given for an
  exit code without an error line.

Messages are validated per line by `spec/schemas/adapter/message.schema.json` (a `oneOf` by `type`).

## Messages

### hello

```json
{"type":"hello","protocol":"tks-source/1","adapter":"lantern-mail","version":"1.2.0",
 "sources":[{"name":"mail","kinds":["email"],"marks":"window","until":false}]}
```

| field | required | rule |
|---|---|---|
| `protocol` | yes | exactly `tks-source/1`; any other string (`tks-source/2`, `tks-source/1.1`) or none is refused |
| `adapter`, `version` | no | free text, shown in messages only |
| `sources` | no | a list with one entry per source the adapter serves (absent or null: none); any other value refuses the hello |
| `sources[].name` | yes | a source name; one bad name refuses the whole hello |
| `sources[].kinds` | no | a list of strings: the source kinds it serves the source as; the run refuses the source when its configured `kind` is not in the list (an empty or missing list serves nothing); any other value refuses the hello |
| `sources[].marks` | no | `window` (default) or `per_channel`; any other value, of any type, refuses the hello |
| `sources[].until` | no | `true` when `list` takes `--until`; default `false`; any other value (`"yes"`, `1`) refuses the hello |
| `sources[].automation` | no | `"judge"`: the adapter can send automated items as documents for the run to judge ([Automated items](#automated-items)); the run then adds `--automation judge` to `list` and `fetch` of the source. Absent: no flag is sent. Any other value refuses the hello |

The run uses the entry whose `name` is the source being listed; a source not in `sources` is refused. Unknown fields are ignored;
an optional field that is `null` counts as absent.

`marks` selects how the source's position is kept:

* `window`: one mark per source (`last_pull`), moved at `finish` as described in [What the run does](#what-the-run-does-with-the-answers).
* `per_channel`: the source is a set of channels; the summary reports each channel's newest message time (`channels`) and the
  channels whose mark must not move (`held`); the run keeps a mark per channel and passes them back with `--marks`.

### candidate

```json
{"type":"candidate","key":"thread-81","last":"2030-03-04T09:15:00Z","title":"Q2 plan","senders":["Brook, Ada <ada@example.com>"]}
```

| field | required | rule |
|---|---|---|
| `key` | yes | a non-empty string without a line feed; the item's id, passed back as `fetch --key` |
| `last` | yes | the item's last activity: an ISO date-time (`2030-03-04T09:15:00Z`, `2030-02-18T14:02:11-08:00`) or date, or `null` when unknown; any other value is a protocol error (see below) |
| `channel` | per_channel | the channel the item belongs to (a key of the summary's `channels`) |
| anything else | no | shown to the person or agent deciding which candidates to take: `title`, `senders`, `status`, `preview`, ... |

A key is listed once: a listing that repeats a key is a protocol error. `handled` is set by the run (an adapter's value is
overwritten). `last` is read by one parser, the one the run compares it with earlier decisions by after converting it to UTC: the
whole value is a date `YYYY-MM-DD`, optionally followed by `T` or a space and `HH:MM[:SS[.fraction]]`, then nothing, `Z` or an
offset `+HH:MM` / `+HHMM` (hours below 24), with the month, day and time in range. Anything else (`2030/03/04 09:00`, a space before
the offset, trailing text, a leading space, `2030-02-30`) is a protocol error, so every listed item can be recognised as already
decided and every cut listing can move its mark. Write RFC 3339 with `Z` or an offset.

### summary

```json
{"type":"summary","dropped":{"automated_sender":3,"known_unchanged":1},"truncated":false}
```

The last message of a listing; exactly one, and nothing but `log` lines may follow it.

| field | default | rule |
|---|---|---|
| `dropped` | `{}` | an object: reason -> count (a non-negative integer) of items the adapter left out before anyone saw them; reasons are free words (`automated_sender`, `known_unchanged`, `decided_before`, ...) |
| `truncated` | false | `true` when the adapter stopped early (a page cap, a search limit); the mark then never passes an item it did not list; `true` or `false` only |
| `channels` | | per_channel: an object, channel -> newest message time listed, as a chat time string `<seconds>.<microseconds>` (`1897546531.000100`) |
| `held` | | per_channel: a list of strings, the channels whose mark must not move this run |
| anything else | | kept with the listing and shown to the agent (`folder`, `scanned_pages`, ...) |

A field of the table with a value of another type is a protocol error; `null` counts as absent. `candidates` and `listed_last` are
set by the run; an adapter's values for them are replaced. The run adds `decided_before`,
`over_limit` and `secret_key` to `dropped`, and sets `redacted` (see below).

### document

```json
{"type":"document","meta":{"kind":"email","external_key":"thread-81","subject":"Q2 plan","received_at":"2030-03-04T17:15:00Z",
 "from":"Brook, Ada <ada@example.com>","messages":[{"sender":"Brook, Ada <ada@example.com>","at":"2030-03-04T17:15:00Z",
 "text":"Ivo will draft the plan by Friday."}]},"body_html":null}
```

`meta` (required, an object) is the metadata `tks pull make-doc` turns into a document
(`spec/schemas/adapter/document_meta.schema.json`). `body_html` (string or null, optional) replaces `meta.body_html`.

| field of `meta` | kinds | rule |
|---|---|---|
| `kind` | all | required, the source's `kind`; another kind (or none) records the item as an error |
| `external_key` | all | required, one line, trimmed; the stored document's key (normally the candidate's `key`) |
| `date` or `received_at` | all | one is required. `date` is `YYYY-MM-DD` (a calendar day) and wins; `received_at` is an ISO date-time (no zone = UTC) whose local day in `tz` (default `America/Los_Angeles`) is the date |
| `subject` (else `title`) | all | the `Subject:` line |
| `from` | all | the `From:` line; default `unknown` (`Meeting Summary` for a meeting summary) or `default_from` |
| `messages` | email, slack | required, non-empty: `{sender, at, text}`; email also `html` (wins over `text`); slack also `label` (shown after the time, e.g. `bot`). Mail is shown newest first, chat oldest first, both ordered by the `at` text |
| `description` / `description_html`, `entries` | ticket | the description, and `{author, at, type: correspondence|worklog, text, html}` entries in time order; one of them must give text |
| `requester`, `assignee` | ticket | `Requester:` / `Assignee:` lines; the requester is also appended to `From:` |
| `channel`, `url` | slack | `Channel:` / `Url:` lines |
| `body_text`, `body_html` | design_doc, meeting_summary | the body; a non-empty `body_html` wins (even when it converts to no text) |
| `id` | all | the `Id:` line (default `external_key`); also checked against exclusions and stored ids |
| `aliases` | all | more keys checked against the exclusion `ids` |
| `updated` | all | the item's last update; a stored document whose `modified` is a later day makes the item `skipped` (`unchanged_since`) |
| `fidelity` | all | `DESIGN_DOC`, `RAW_TRANSCRIPT`, `STT_SUMMARY` or `DERIVED` (default per kind) |
| `flags` | all | of `sensitive`, `draft`, `generated` (`possible_hr` is accepted and dropped) |
| `header_source` | all | the `Source:` line: 1-40 of `a-z 0-9 - _` |
| `source` | all | also the `Source:` line, and it wins over `header_source`; the same word rule (D18) |
| `add_kind` | all | the add kind the document is filed as (`meeting`, `transcript`, `mail`, `ticket`, `design`, `note`, `slack`); written into its front matter as `kind`. Default: the source's `add_kind`, else the add kind of `kind` (D18) |
| `name_prefix` | all | the file and doc-id prefix: 1-4 of `a-z 0-9` |
| `default_from` | all | the sender shown when `from` is empty: one non-empty line |
| `tz` | all | IANA zone of `received_at` |
| `automated` | all | `true` when every message, comment or entry of the item was written by an automated system (a bot, a notification address, a ticket system); see [Automated items](#automated-items) |
| `addressed_to_owner` | all | `true` when the adapter knows the item is addressed to the owner (a direct message to them, assigned to them) |
| `to` | all | the direct recipients as written (`Last, First <address>`) |
| `created_at` | all | the item's creation time (ISO with zone), written as the `Created:` line: the day a relative deadline (`within 7 days`) counts from |
| `status` | all | the item's current status as the source shows it (`Resolved`, `Closed`, `Pending`, ...), the `Status:` line. A closed status (`Resolved`, `Closed`, `Done`, `Completed`, `Fixed`) closes the item's asks in the asks view (D51); an open one (`Open`, `Reopened`, `Assigned`, `Pending`, `Investigating`, ...) keeps them open |
| `resolved_by`, `resolved_at` | all | who set the closed status and when (ISO with zone): the `Resolved by:` / `Resolved at:` lines. Resolved by the owner, every ask of the item closes; by someone else (or nobody named), only an ask about the item. The close time is `resolved_at`, else the item's newest message |
| `group` | ticket | the ticket's assigned group or queue, the `Group:` line; shown as who asked when the requester and `From:` are machine identities (D49) |

`body_html` of the message is the body of a `design_doc` or `meeting_summary`. For `email`, `ticket` and `slack` it is ignored:
their text comes from `messages`, `description` and `entries`. A `meta` that make-doc refuses (no text, no date, a bad field)
records the item as an error; the client itself only checks that `meta` is an object and `body_html` a string or null.

### error

```json
{"type":"error","code":"excluded","message":"the key matches an exclusion"}
```

`code` is required and must be one of the codes below; a missing or unknown code is a protocol error. The first error line ends the
request whatever else was printed and whatever the exit code.

| `code` | exit code | meaning | what the run records |
|---|---|---|---|
| `refused` | 2 | the source cannot be read now (credentials, a server error) | list: the source is refused; fetch: the item is an `error` |
| `failed` | other | any other failure | same as `refused` |
| `usage` | 3 | the adapter did not understand the request | protocol error (as `refused`, message prefixed `adapter protocol:`) |
| `excluded` | 4 | the item matches an exclusion | fetch: outcome `excluded`, reason `exclusion rule (fetch)` |
| `not_addressed` | 6 | the item is not addressed to the owner | fetch: outcome `not_addressed` |
| `automated` | 7 | the item holds only automated activity | fetch: outcome `dropped`, reason `automation only (fetch)` |

`excluded`, `not_addressed` and `automated` are item outcomes and are meant for `fetch`; on `hello` or `list` they also end the
request and the source is refused. An `automated` answer is recorded with the run's automation rule version (`rule`); an adapter
that receives `--automation judge` should send the document with `meta.automated` instead, so the run can keep an automated item
addressed to the owner.

### Automated items

An item whose every message, comment or entry an automated system wrote is not dropped for that alone. The run decides with one rule
(`rust/crates/tks-pull/src/automation.rs`, used for every source: adapters, the drop folder, and the agent's own
`tks daily drop --reason <an automation reason>`): such an item is **taken** when it is addressed to the owner AND carries an
instruction to act; otherwise it is dropped (outcome `dropped`, reason `automated, not addressed to the owner` or
`automated notice without an instruction to the owner`, `rule` the rule version).

* **Addressed to the owner**: `meta.addressed_to_owner` is true; or the owner is `meta.assignee`, or the only entry of `meta.to`;
  or the text names the owner. The owner is named by `pull_sources.json`: `owner_names` (display names; `First Last` also matches
  `Last, First`), `owner_login`, `owner_addresses`, `owner_user_id`.
* **An instruction**: acknowledge, action required, a response or approval required, "you have been identified as ...", please
  respond / approve / confirm / complete, must or needs to act, a deadline with a consequence ("... or it will be escalated /
  referred / reassigned to ...", "unanswered reviews are passed to ..."), or a report that the owner's item has been escalated.

An adapter reports facts, never the decision: an automated item it would have dropped itself (a notification sender, a bot's
message) it lists and sends as a document with `meta.automated: true` when the request carries `--automation judge`. Without the
flag (a run that does not judge, or an adapter that did not declare `automation`) it keeps dropping them itself (`automated`
error at fetch, or leaving them out of the listing, counted in `dropped`).

A drop the rule made under an older rule version, and an agent's drop for an automation reason before the rule existed, is not
"decided before": the next listing offers the item again (the window opens back to it, at most 30 days), and it is judged by the
current rule.

### log

```json
{"type":"log","message":"read 2 pages"}
```

Free text. After the request ends each log line is printed on the daily run's standard error as `adapter: <message>`; it is never an
answer and may appear anywhere, also after the summary.

## Exit codes and errors

The answer is decided in this order:

1. The request ran longer than its timeout: the program is killed and the request is refused (`timed out after N s`).
2. A line is not one JSON object with a known `type`, or the output is over 64 MiB: protocol error.
3. There is an `error` line: the first one decides (table above).
4. The exit code: 0 is done; 2 refused, 3 protocol error, 4 excluded, 6 not addressed, 7 automated, each with the last line of
   standard error as the reason; any other code, and death by a signal (reported as exit -1), is a refusal
   (`adapter exited N: ...`). A non-zero exit refuses the request even when the output held a complete, valid answer.
5. The answer's shape: `hello` must be exactly one hello message; `list` must be candidates followed by exactly one summary (a
   missing summary, a second summary or a candidate after it is an error); `fetch` must be exactly one document. Log lines do not
   count.
6. The answer's fields: each field the run reads has its one type and form (the tables above; the list below).

### Protocol errors

Every protocol error is reported as a refusal whose message starts `adapter protocol:`, followed by one of:

| cause | message (after `adapter protocol: `) |
|---|---|
| framing | `line N is not one JSON object`, `line N: unknown type ...`, `stream did not contain valid UTF-8`, `more than 67108864 bytes of output` |
| hello of another protocol | `the adapter speaks "..."; this build speaks "tks-source/1"` |
| hello shape | `hello must print exactly one message`, `hello must answer a hello message` |
| a source name that is not `[a-z][a-z0-9_-]{0,31}` | `hello: bad source name "..."` |
| `sources` of another type | `hello: "sources" must be a list` |
| `kinds` of another type | `hello: S: kinds must be a list of strings` |
| any other `marks` value | `hello: S: marks must be window or per_channel` |
| `until` of another type | `hello: S: until must be true or false` |
| any other `automation` value | `hello: S: automation must be "judge"` |
| capabilities | `the adapter does not serve S (hello)`, `the adapter serves S as kind(s) [...], the source is kind K` |
| missing, empty or multi-line key | `a candidate needs a one-line "key"` |
| a key listed twice | `candidate K: duplicate key (a key is listed once)` |
| a missing `last`, or one the run's parser does not read | `candidate K: "last" must be an ISO time or null` |
| `truncated` of another type | `summary: "truncated" must be true or false` |
| `dropped` not an object, or a count that is not a non-negative integer | `summary: "dropped" must be an object of counts (reason -> non-negative integer)` |
| `channels` not an object, or a value that is not a chat time | `summary: "channels" must be an object of chat message times (channel -> "<seconds>.<microseconds>")` |
| `held` of another type | `summary: "held" must be a list of channel names (strings)` |
| listing shape | `output after the summary`, `list ended without a summary`, `list: unexpected ...` |
| document shape | `fetch must print exactly one message`, `fetch must answer a document message`, `a document needs a "meta" object`, `body_html must be a string` |
| error lines and exit 3 | `error code "..." is not one of ...`; the message of a `usage` error; the last standard error line of exit 3 |

A refused `hello` or `list` refuses
`tks daily candidates` for the source (exit 2) and leaves its mark where it was; a refused `fetch` records the item as an `error`,
which keeps the source's mark from moving this run, so the next run lists the same window again.

## Timeouts

| request | config key | default |
|---|---|---|
| `hello` | `hello_timeout_seconds` | 30 s |
| `list` | `timeout_seconds`, else `list_timeout_seconds` | 900 s |
| `fetch` | `timeout_seconds`, else `fetch_timeout_seconds` | 300 s |

Each key is a positive integer of seconds (absent or null: the default). Any other value (`0`, `-5`, `"30"`, `2.5`) refuses the source
when `pull_sources.json` is loaded (`pull_sources.json sources: mail: adapter timeout_seconds must be a positive integer (seconds), not "30"`), never a
silent default.

The run starts the program in its own process group, polls it every 20 ms and kills the whole group at the deadline. When the program
has exited but a process it started still holds its standard output open, the run waits for the end of the output until the
deadline (at least 0.5 s), then kills the group and refuses the request (`exited but its output stayed open`). The group is also
ended after every request, so an adapter must not rely on background processes outliving it.

## The files the run hands the adapter

### The known file

`--known` names `known.json` of the run directory, written at `tks daily begin` from the store
(`spec/schemas/adapter/known.schema.json`): source id (the `Id:` line of a stored document, the `external_key` by default) ->
`{doc_id, external_key, date, modified, source}`. It covers every source, not only the one being listed. An adapter may leave out an
item whose last activity is a day before `modified` (count it as `dropped.known_unchanged`).

### The decided file

`--decided` names `decided-<source>.json` (`decided.schema.json`): key -> the `last` (UTC, `YYYY-MM-DDTHH:MM:SSZ`) of candidates one
of the 60 newest earlier runs listed and decided (written and added, dropped, excluded, not addressed or skipped; not a drop the
automation rule made under an older rule version, see [Automated items](#automated-items)). An adapter that
caps its listing should leave these out before applying its cap and count them as `dropped.decided_before`; the run removes them
anyway, so ignoring the file is safe but can fill the adapter's cap with items nobody needs to see.

### The marks file

`--marks` names `marks-<source>.json` (`marks.schema.json`), only for a `per_channel` source: channel -> newest handled message time
(`<seconds>.<microseconds>`) from `pull_state.json`. It is `{}` when the owner passed an explicit `--since`, which lists every channel
from there.

## What the run does with the answers

At `candidates`:

1. `hello`, then the capabilities of the source (name and kind must match). `--until` without `until: true` is refused.
2. `list`. Every candidate is screened before anything is kept or shown: each display field (`title`, `preview`, `senders`,
   `status` and any other field an adapter adds, nested lists and objects included; not `key`, `last`, `channel`) has its
   meeting-bridge credentials and every match of an `excludes.toml` `[secrets]` pattern replaced by `[REDACTED]`, and the listing's
   `redacted` is the number of values replaced. A candidate whose `key` or `channel` holds a secret cannot be shown or taken and is
   removed, counted as `dropped.secret_key`. Then candidates whose key and `last` (in UTC) equal an entry of the decided file are
   removed and counted as `dropped.decided_before`.
3. The per-run limit (`tks daily begin --max-items`, default 15, or `candidates --max-items`) keeps the first N remaining candidates
   in the adapter's order; the rest are counted as `dropped.over_limit` and the listing becomes truncated. For a per_channel source
   the channel of every cut candidate is added to `held`.
4. `listed_last` is computed: the newest listed `last` (decided items included) that is older than every candidate the limit cut.
5. The run state keeps `key`, `last` and `channel` of each kept candidate, `truncated`, `listed_last`, `dropped`, `redacted`, and for a
   per_channel source `channels` and `held` (`spec/schemas/adapter/listing.schema.json`). The agent sees the full listing, including
   the summary's extra fields.

At `take`, each key is fetched and its document made (screened by `excludes.toml`, compared with the stored documents, written to the
run's temporary directory) with one outcome: written, skipped, excluded, not_addressed, dropped or error. Before the document is
made, its `meta.kind` must be the source's `kind` (else the item is an error and the source's mark is held), and a source's
`header_source` / `name_prefix` from `pull_sources.json` fill the metadata when it names none. Listings are screened for secrets
only (step 2); the other exclusion rules apply to the made document.

At `finish`, a source's mark moves only when the owner marked the source `ok` (`tks daily source --status ok`), it was listed in this
run, every item of it has a final outcome and was added without error, and every kept candidate was decided. It moves to the run's
start time; when the listing was truncated, to `listed_last` instead (and not at all when there is none). A mark never moves back.
For a per_channel source each channel's mark moves to the time the summary's `channels` gave, except held channels and channels with
a candidate nobody decided.

## Versioning

The protocol name carries its major version, and a build speaks exactly one name: `tks-source/1`. A change an existing adapter can
ignore keeps the name: a new optional message field, a new summary or candidate field, a new flag sent only to an adapter that
declared support for it in its hello (as `--until` is). Anything else (a new required field, a new request, a changed meaning) is
`tks-source/2`. An adapter must ignore fields it does not know in the messages' context files (`known`, `decided`, `marks`,
`pull_sources.json`) and should not depend on the order of flags.

## Conformance checklist for adapter authors

* [ ] `hello` prints one hello with `protocol` exactly `tks-source/1` and an entry per served source, `kinds` listing the source's
      configured kind.
* [ ] Every line is one JSON object, UTF-8, with a known `type`; debug output goes to standard error or `log` lines.
* [ ] `list` prints candidates (each with a one-line `key` and `last`, ISO with zone or null) and then exactly one summary; nothing
      but logs after it.
* [ ] Keys are unique in a listing (a repeated key refuses the listing) and `fetch --key` accepts every listed key.
* [ ] Every field has its type: `truncated` and `until` are booleans, `dropped` counts are non-negative integers, `channels`
      values are chat time strings, `held` and `kinds` are lists of strings.
* [ ] `truncated: true` whenever the listing stopped before the window's end.
* [ ] The decided file's items are left out before any cap.
* [ ] `fetch` prints one document whose `meta.kind` is the source's kind and whose `meta` make-doc accepts (validate it against
      `document_meta.schema.json`); a mail thread uses `messages`, not `body_html`.
* [ ] With `--automation judge` (only after declaring `automation: "judge"`), automated items are listed and sent as documents with
      `meta.automated: true` (and `to` / `assignee` / `addressed_to_owner` when known), never dropped by the adapter.
* [ ] Errors are `error` lines with one of the six codes, or the exit codes 2/3/4/6/7 with a reason on the last line of standard
      error; exit 0 only on success.
* [ ] Every request finishes within its timeout and leaves no process holding standard output.
* [ ] The adapter never writes into `--config DIR`.
* [ ] Unknown fields in the files it reads are ignored.

A minimal adapter:

```python
#!/usr/bin/env python3
import json, sys
def out(m): print(json.dumps(m), flush=True)
cmd, args = sys.argv[1], dict(zip(sys.argv[2::2], sys.argv[3::2]))
if cmd == "hello":
    out({"type": "hello", "protocol": "tks-source/1", "adapter": "notes", "version": "1",
         "sources": [{"name": "notes", "kinds": ["email"], "marks": "window", "until": False}]})
elif cmd == "list":
    decided = json.load(open(args["--decided"]))
    if decided.get("n-1") != "2030-03-04T09:15:00Z":
        out({"type": "candidate", "key": "n-1", "last": "2030-03-04T09:15:00Z", "title": "Weekly notes"})
    out({"type": "summary", "dropped": {}, "truncated": False})
elif cmd == "fetch":
    out({"type": "document", "meta": {"kind": "email", "external_key": args["--key"], "subject": "Weekly notes",
         "from": "Brook, Ada <ada@example.com>", "received_at": "2030-03-04T09:15:00Z",
         "messages": [{"sender": "Brook, Ada <ada@example.com>", "at": "2030-03-04T09:15:00Z",
                       "text": "Ada will ship the beta."}]}})
else:
    out({"type": "error", "code": "usage", "message": f"unknown request {cmd}"})
    sys.exit(3)
```
