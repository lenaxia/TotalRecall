# TotalRecall in a container: one instance per host

The image runs one writable `tks serve` over one workspace volume. It is the only place that accepts writes on the host.
Everything else (a read-only side-car, MCP sessions, the daily run, backups) runs next to it, or goes through it.
Files: [`Dockerfile`](../Dockerfile), [`.dockerignore`](../.dockerignore), [`compose.yaml`](../compose.yaml),
[`docker/tks-entrypoint.sh`](../docker/tks-entrypoint.sh).

## What is in the image

Two stages:

* **builder** `rust:1.101-bookworm`: `cargo build --locked --profile dist --bin tks`. This is the shipped profile (fat LTO,
  stripped, `rust/Cargo.toml` `[profile.dist]`). The build reads only `rust/` and `spec/` (`spec/errors.json` is `include_str!`'d;
  the `tks-mcp` build script reads `spec/mcp-tools.json`). `.dockerignore` is an allow-list of `rust/`, `spec/` and `docker/`.
  Workspaces, databases, `target/` and secrets never enter the build context. `python3 docker/check_dockerignore.py` checks it
  against `git ls-files`.
* **runtime** `debian:bookworm-slim`, non-root user `tks` (uid/gid 10001). The binary needs only `libc.so.6`, `libm.so.6`,
  `libgcc_s.so.1` and `ld-linux` (glibc ≤ 2.34; bookworm has 2.36). SQLite is bundled. Extra packages, each needed by a code path:

| package | needed by |
|---|---|
| `procps` (`/usr/bin/kill`) | `tks-pull` `adapter.rs` `kill_group`: ends a timed-out source adapter's whole process group with `kill -KILL -- -PGID`. The slim base has no `kill` binary, and the shell builtin cannot be spawned. |
| `hunspell-en-us` | the alias guard's default dictionary `/usr/share/hunspell/en_US.dic` (`tks-registry` `alias_guard.rs`). The build checks its sha256 and that there is **no** `/usr/share/dict/words`, the file set the conformance goldens assume. |
| `curl`, `ca-certificates` | the `http` model transport posts to a non-loopback `https://` endpoint through `curl` (`tks-agent` `transports.rs`). It needs the CA bundle. The HEALTHCHECK uses curl too. |
| `tzdata` | `/usr/share/zoneinfo` for `tks-dates` `tz.rs`: the user's day, `TZ` or America/Los_Angeles. It is already in the base and named so it stays there. |

There is no `python3`: only tests run it. The workspace volume is `/data/ws`, the only `VOLUME`. An optional `/backup` is mounted
as a second volume for backups. Port 8765. `HEALTHCHECK` runs `curl -fsS http://127.0.0.1:8765/healthz`, which answers
`{"ok":true}` without auth. `ENTRYPOINT` and `CMD` are exec form:

```
ENTRYPOINT ["/usr/local/bin/tks-entrypoint"]
CMD ["serve", "--workspace", "/data/ws", "--bind", "0.0.0.0:8765", "--allow-non-loopback", "--token-file", "/run/secrets/tks_token"]
```

The entrypoint runs `tks init /data/ws` on an **empty** volume and does nothing on a volume that already has `workspace.json`. It
refuses (exit 2) a non-empty volume without `workspace.json`, because that is usually the wrong mount. Then it runs `exec tks "$@"`,
so tks gets SIGTERM directly. Optional variables: `TKS_AUTO_INIT=0` (skip init) and `TKS_INIT_NAME`. For a seeded workspace with an
owner, create it once before the first `serve`:
`docker run --rm -v tks-ws:/data/ws -v $PWD/seed.json:/seed.json:ro totalrecall tks init /data/ws --seed /seed.json --owner me`.

## The token

No token is ever baked into the image, set in `ENV` or passed on the command line. `tks serve` refuses a non-loopback bind without a
token. The token file must be mode 0600 (the check is `mode & 077 == 0`); any other mode is refused. Mount it as a docker/compose
secret at `/run/secrets/tks_token`, owned by uid 10001:

```bash
install -d -m 0700 secrets
head -c 32 /dev/urandom | od -An -tx1 | tr -d ' \n' > secrets/tks_token
sudo chown 10001:10001 secrets/tks_token && sudo chmod 0600 secrets/tks_token
```

When the file is missing, `tks serve` exits 2 with `error: /run/secrets/tks_token: entity not found`. When it is 0644, it exits 2
with `... must not be readable by group or others (chmod 600)`. The container restarts and never serves without auth.

## One instance per host: the layered singleton

There are three locks, always taken in this order (docs/DECISIONS.md, "the server locks and the unit lock are layers"):

1. **workspace lock** `out/.workspace.lock` (flock): a writable `serve` / `mcp` holds it for its whole life. It keeps a second
   writer off the **same volume**. Maintenance commands take it per step.
2. **host lock** `TKS_HOST_LOCK` / `--host-lock` (flock, servers only): the image sets `TKS_HOST_LOCK=/run/tks/host.lock`. That path
   must be a bind mount of **one local host file**, so that a second writer on **any** workspace (another volume, a second compose
   project, a native `tks serve`) exits 2 at once with `HOST_LOCKED: ...`.
3. **unit lock** (`BEGIN IMMEDIATE`, D05): orders the writers that may run beside each other.

Orchestration adds a first layer on top: compose `container_name: tks` (and `docker run --name tks`) means that a second `up` or
`run` of the same name reuses the container or fails with "name already in use". The host lock is the backstop for every other path
past that layer. A fixed host port is **not** a singleton, because another port or `--network host` slips past it
(singleton-proposal.md §2).

Create the host file once per host, as root. `/run/lock` is tmpfs, so let tmpfiles recreate it at boot. It must be a local
filesystem, never NFS:

```bash
printf 'f /run/lock/totalrecall.lock 0666 root root -\n' | sudo tee /etc/tmpfiles.d/totalrecall.conf
sudo systemd-tmpfiles --create /etc/tmpfiles.d/totalrecall.conf
```

The file must exist before the container starts. tks never creates it. If the mount is missing, the path does not exist in the
image, and tks exits 2 (`--host-lock / TKS_HOST_LOCK /run/tks/host.lock: entity not found (create it on the host and bind-mount that
file ...)`). If docker made a directory for a missing `-v` source, tks exits 2 with `not a regular file`. Either way a
container-private lock can never be taken silently. A read-only mount (`:ro`) still locks (flock needs only a read fd), but the
holder record is then not written. Mount it writable so that `HOST_LOCKED` names the holder. To opt out on purpose (for example a
second, test instance), pass `-e TKS_HOST_LOCK=` (empty) and no mount.

## Build and run

```bash
docker build -t totalrecall:latest .
docker volume create tks-ws
docker run -d --name tks --init --restart unless-stopped \
  -v tks-ws:/data/ws \
  -v /run/lock/totalrecall.lock:/run/tks/host.lock \
  -v "$PWD/secrets/tks_token:/run/secrets/tks_token:ro" \
  -p 127.0.0.1:8765:8765 --stop-timeout 30 \
  --read-only --tmpfs /tmp --cap-drop ALL --security-opt no-new-privileges:true \
  totalrecall:latest
docker ps --filter name=tks     # STATUS: (healthy) after the first /healthz
```

Or `docker compose up -d --build` with [`compose.yaml`](../compose.yaml), which wires the same things: the named volume, the host
lock bind (`create_host_path: false`), the secret, loopback publishing, `init: true`, `stop_grace_period: 30s`, a read-only root
filesystem, no capabilities. Publish on loopback and put a TLS proxy in front for anything else: tks speaks plain HTTP.

**Stopping.** `docker stop` sends SIGTERM. `tks serve` stops accepting connections, finishes the requests in flight (up to
`--grace-secs`, default 10 s), releases both locks and exits 0. The stop timeout (30 s) is longer than the grace period, so docker
never has to SIGKILL. Even after a SIGKILL or an OOM kill the kernel releases the flocks, and the next start takes them. No stale lock
survives.

## Read-only side-car

`docker compose --profile readonly up -d` starts `tks-ro`: `serve --read-only` on port 8766 over the same volume. It takes neither
lock, so it runs next to the writer and sees the writer's committed writes. Its volume is mounted writable on purpose: SQLite
readers of a WAL database need to write the `-shm` file. The server itself opens the database read-only.

## MCP through `docker exec -i`

An MCP client (an agent platform, a desktop client) starts the server as a stdio command. Point the client at the running container:

```json
{"command": "docker", "args": ["exec", "-i", "tks", "tks", "mcp", "--workspace", "/data/ws", "--read-only"]}
```

`--read-only` is required next to the writer. A writable `tks mcp` is refused with `WORKSPACE_LOCKED` (the writer holds the
workspace lock) and, on another workspace, with `HOST_LOCKED`. To write through MCP with the `owner` tools, make `tks mcp` itself
the single writer instead of `serve`: stop the `tks` service and run
`docker run -i --rm -v tks-ws:/data/ws -v /run/lock/totalrecall.lock:/run/tks/host.lock totalrecall tks mcp --workspace /data/ws --tools owner`.
The host lock still guarantees only one of them runs.

## Daily runs against a running writer

What runs next to the writer, and what does not (all checked in the rehearsal):

* **reads** (`docker exec tks tks --workspace /data/ws recall "..."`, `asks`, `search`): these are read-only and always work.
* **`tks agent` over HTTP**: `[client] mode = "http"`, `url = "http://127.0.0.1:8765"`, `token_env = "TKS_HTTP_TOKEN"` (see
  [docs/examples/tks-agent.http-client.toml](examples/tks-agent.http-client.toml)), run inside the container so the token stays in
  the secret:
  `docker exec tks sh -c 'TKS_HTTP_TOKEN=$(cat /run/secrets/tks_token) exec tks agent --config /data/ws/tks-agent.toml run'`.
  Writes go through the server. An in-process `tks agent` is refused with `WORKSPACE_LOCKED ... talk to it with [client] mode =
  "http"`.
* **`tks daily`** writes in-process (its backup, post-passes and fixes), so `tks daily begin` refuses next to a writable server
  (`{"locked": true, ...}`, exit 3) instead of timing out later. Run it in a **maintenance window** where the writer is swapped for
  the read-only server:

  ```bash
  docker stop tks                                              # releases both locks (exit 0)
  docker compose --profile readonly up -d tks-ro               # optional: keep serving reads
  docker run --rm -v tks-ws:/data/ws -v tks-backup:/backup -v /run/lock/totalrecall.lock:/run/tks/host.lock \
    totalrecall tks daily --workspace /data/ws --backup-dest /backup begin
  # ... the daily procedure (docs/sop/daily.md): candidates, take, the agent's extraction (mode inprocess), finish ...
  docker start tks
  ```

  A scheduler (a systemd timer) wraps these steps. `tks daily`'s own recall check starts `tks mcp --read-only`, which takes no lock.
  In-process `tks agent` / `tks daily` do not check the host lock yet (rust/README.md, singleton-proposal.md §6), so run them only
  against the one workspace volume.

## Backups

`tks backup` takes the workspace lock for a consistent `VACUUM INTO` snapshot, so next to a running writer it fails after
`--lock-timeout` (default 30 s) with `WORKSPACE_LOCKED`. You have two options:

* **consistent** (recommended): in the maintenance window above, or by stopping the writer for the few seconds it takes:
  `docker stop tks && docker run --rm -v tks-ws:/data/ws -v tks-backup:/backup totalrecall tks backup --workspace /data/ws --dest /backup --keep 14 --verify; docker start tks`.
  `tks daily begin` also takes one backup per run.
* **live, best effort**: `docker exec tks tks backup --workspace /data/ws --dest /backup --no-lock --verify` copies without the
  lock, so it needs the `/backup` volume mounted on `tks`, as compose does. `--verify` checks the integrity, the row counts and the
  state dump of the copy.

`tks backups --dest /backup` lists the backups. To restore into a new, empty volume:
`docker run --rm -v tks-ws-restored:/data/ws -v tks-backup:/backup totalrecall tks restore /backup/<name> --target /data/ws`
(it refuses a non-empty target). Then point the service at that volume. Never copy `out/tks.db` of a running writer with `docker cp`
or a volume tarball: that copy misses the WAL.
