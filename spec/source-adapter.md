# Source-adapter protocol `tks-source/1`

A **source** of the daily run (`tks daily`) is a place documents come from: a mailbox, a ticket queue, a chat workspace, a folder of
exported design documents. TKS reads one built-in source kind itself, the **drop folder**; every other source is an **adapter**: an
external program the daily run starts once per request. The adapter talks to the real system (an IMAP server, a ticket API, an MCP
server, a database) and answers in JSON lines on its standard output. TKS never needs to know how the source is reached.

Sources are named in the workspace's `config/pull_sources.json` (`sources`, see `rust/crates/tks-pull/src/sources.rs`):

```json
{"sources": [
  {"name": "design", "kind": "design_doc", "adapter": {"type": "drop_folder"}, "folder": "~/tks-inbox/design"},
  {"name": "mail", "kind": "email", "adapter": {"type": "command", "argv": ["/usr/local/bin/my-mail-adapter", "--profile", "work"],
                                                 "list_timeout_seconds": 900, "fetch_timeout_seconds": 300}},
  {"name": "chat", "kind": "slack", "label": "chat thread",
   "adapter": {"type": "command", "argv": ["my-chat-adapter"], "timeout_seconds": 1800}}
]}
```

`kind` is the document kind of the source's items (`email`, `meeting_summary`, `ticket`, `slack` for a chat conversation,
`design_doc`). Without a `sources` list the run has one source, the drop folder `design`.

### Kinds

One vocabulary, the source kinds above, names what an item is on the pull side; the other two places a kind appears are mapped from
it and never configured separately:

| source kind (`pull_sources.json`, hello `kinds`, document `meta.kind`) | `Source:` line written by default | doc-id prefix (`tks add`, the file name) | document kind of the read side (`mail`, `ticket`, `chat`, `meeting`, `design`) | fidelity (front matter) |
|---|---|---|---|---|
| `email` | `email` | `em` | mail | `RAW_TRANSCRIPT` |
| `meeting_summary` | `meeting-summary` | `ms` | meeting | `STT_SUMMARY` |
| `ticket` | `ticket` | `tk` | ticket | `RAW_TRANSCRIPT` |
| `slack` (a chat conversation) | `slack` | `sl` | chat | `RAW_TRANSCRIPT` |
| `design_doc` | `design` | `dd` | design | `DESIGN_DOC` |

`header_source` and `name_prefix` override the second and third columns for one source; the read side derives its kind from the
`Source:` line (the site profile's `ticket_sources` and `doc_tool_sources` extend that test).

## Requests

The daily run appends a subcommand and flags to `argv`. Standard input is empty; the environment carries `TKS_SOURCE_PROTOCOL=1`.

| request | flags | answer |
|---|---|---|
| `hello` | `--config DIR` | exactly one `hello` message |
| `list` | `--source S --since ISO [--until ISO] --config DIR --known FILE --decided FILE [--marks FILE]` | zero or more `candidate` messages, then exactly one `summary` |
| `fetch` | `--source S --key K --config DIR` | exactly one `document` message |

* `--config DIR` is the workspace's `config/` directory: `pull_sources.json` (the adapter's own keys live there too), `excludes.toml`,
  `pull_state.json`.
* `--since` is the start of the source's window: a date (`YYYY-MM-DD`) for a source with `window: day` (the default for mail and
  meeting summaries), else an ISO time. `--until` is passed only to a source whose hello says `until: true`.
* `--known FILE` is a JSON object `{external_key: {doc_id, modified, ...}}` of the items that are already documents, so the adapter can
  leave out an item that has not changed since.
* `--decided FILE` is a JSON object `{key: last}` of the items earlier runs decided (taken, dropped, excluded, not addressed) and that
  have not changed since. An adapter that caps its own listing should leave these out before it applies its cap (count them as
  `dropped.decided_before`), so a window full of decided items cannot fill the cap; the daily run removes them anyway.
* `--marks FILE` (a `per_channel` source only) is a JSON object `{channel: newest handled message time}`; it is `{}` when the owner
  passed an explicit `--since`.

## Messages

One JSON object per line, each with a `type`. Schemas: `spec/schemas/adapter/*.schema.json`.

```text
{"type":"hello","protocol":"tks-source/1","adapter":"my-mail-adapter","version":"1.2.0",
 "sources":[{"name":"mail","kinds":["email"],"marks":"window","until":false}]}
{"type":"candidate","key":"thread-81","last":"2030-03-04T09:15:00Z","title":"Q2 plan","senders":["Ada Brook"]}
{"type":"summary","dropped":{"automated_sender":3,"known_unchanged":1},"truncated":false}
{"type":"document","meta":{"kind":"email","external_key":"thread-81","subject":"Q2 plan","received_at":"2030-03-04T09:15:00Z","messages":[...]},"body_html":null}
{"type":"error","code":"excluded","message":"the key matches an exclusion"}
{"type":"log","message":"read 2 pages"}
```

* **hello**: `protocol` must be `tks-source/1` (a different major is refused). `sources` lists the sources of the configuration the
  adapter serves, each with `marks` (`window`: one mark per source, moved to the run's start when every item of the source is decided;
  `per_channel`: the listing's summary carries `channels` `{channel: newest message time}` and `held` (channels whose mark must not
  move), and the run keeps a mark per channel) and `until` (the listing takes `--until`).
* **candidate**: `key` (one line, unique in the listing) and `last` (the item's last activity, ISO, or null) are required; every other
  field is shown to the person or agent deciding which candidates to take (`title`, `senders`, `status`, `channel`, `preview`, ...).
* **summary**: `dropped` (reason -> count of items left out before anyone read them), `truncated` (the listing stopped early: the
  run then moves the source's mark only to the newest listed `last`, never past an item it did not list);
  any other field is kept with the listing (`channels`, `held`, `folder`, ...).
* **document**: `meta` is the metadata object `tks pull make-doc` takes: `kind`, `external_key`, `subject`, `date` or `received_at`,
  `from`, and the body by kind: `email` needs `messages` (`[{sender, at, text}]`, newest first or in any order), `slack` needs
  `messages` too, `ticket` takes `description` and `entries`, `meeting_summary` and `design_doc` take `body_text` or `body_html`.
  Optional overrides: `header_source` (the document's `Source:` line), `name_prefix` (its file prefix), `default_from` (the sender a
  summary without one shows). The message's `body_html`, when not null, is the HTML body of a `meeting_summary` or `design_doc`
  (it becomes `meta.body_html`); other kinds ignore it.
* **error**: `code` is `refused`, `excluded`, `not_addressed`, `automated`, `usage` or `failed`; it ends the request.
* **log**: free text, shown on the daily run's standard error and otherwise ignored.

## Exit codes, timeouts, streaming

| exit | meaning |
|---|---|
| 0 | done |
| 2 | refused (the source cannot be read now: credentials, a server error) |
| 3 | usage or protocol error |
| 4 | the item is excluded |
| 6 | the item is not addressed to the owner |
| 7 | the item holds only automated activity |

An `error` message wins over the exit code. Any other exit code is a failure. A request that runs longer than its timeout
(`hello_timeout_seconds` default 30, `list_timeout_seconds` default 900, `fetch_timeout_seconds` default 300, or `timeout_seconds` for
both list and fetch) is killed and refused. Output is read as it arrives; at most 64 MiB per request. Protocol errors: a line that is
not one JSON object, an unknown `type`, a missing or second summary, output after the summary, a candidate without a key, a hello of
another protocol, a fetch that answers anything but one document. A refused list or fetch leaves the source's mark where it was, so
the next run lists the same window again.

## Marks

A source's mark moves at `finish`, only when the source is marked `ok`, was listed in this run, and every candidate the run kept
was decided (an item with outcome written, skipped, excluded, not addressed or dropped, added without error). It moves to the run's
start; when the listing was truncated (by the adapter or by the per-run limit), to the newest listed `last` older than every
candidate the limit cut. A `per_channel` source also moves each channel's mark to the newest message time its listing reported,
except a held channel and a channel with a candidate no item decided.

## Versioning

The protocol name carries its major version. A change that an existing adapter can ignore (a new optional field, a new optional
flag the adapter may receive only after it declared support in its hello) keeps `tks-source/1`; anything else is `tks-source/2`, and a
build speaks one major. Adapters must ignore fields they do not know in the files they are given.

## An adapter in a few lines

```python
#!/usr/bin/env python3
import json, sys
def out(m): print(json.dumps(m), flush=True)
cmd, args = sys.argv[1], dict(zip(sys.argv[2::2], sys.argv[3::2]))
if cmd == "hello":
    out({"type": "hello", "protocol": "tks-source/1", "adapter": "notes", "version": "1",
         "sources": [{"name": "notes", "kinds": ["email"], "marks": "window", "until": False}]})
elif cmd == "list":
    out({"type": "candidate", "key": "n-1", "last": "2030-03-04T09:15:00Z", "title": "Weekly notes"})
    out({"type": "summary", "dropped": {}, "truncated": False})
elif cmd == "fetch":
    out({"type": "document", "meta": {"kind": "email", "external_key": args["--key"], "subject": "Weekly notes",
         "from": "Ada Brook <ada@example.com>", "received_at": "2030-03-04T09:15:00Z",
         "messages": [{"sender": "Ada Brook <ada@example.com>", "at": "2030-03-04T09:15:00Z", "text": "Ada will ship the beta."}]}})
```
