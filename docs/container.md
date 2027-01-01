# TotalRecall in a container

One image, one writable TotalRecall per host. Files: [`Dockerfile`](../Dockerfile), [`.dockerignore`](../.dockerignore),
[`docker/tks-entrypoint.sh`](../docker/tks-entrypoint.sh), [`compose.yaml`](../compose.yaml). How the locks compose (workspace
`flock`, host `flock`, unit lock): [DECISIONS.md](DECISIONS.md) and [rust/README.md](../rust/README.md) "One writer per host".

## Build

```bash
docker build -t totalrecall:latest .          # from the repository root; needs BuildKit (default since Docker 23)
```

Two stages. The builder (`rust:1.101-bookworm`) runs `cargo build --locked --profile dist --bin tks` (fat LTO, stripped). It needs
Rust 1.101: `rust-version` in `rust/Cargo.toml` says 1.89, but the tree does not build with 1.89. The runtime stage
(`debian:bookworm-slim`) gets only the binary and the entrypoint. The build context is an allow-list (`rust/`, `spec/`, `docker/`).
Workspaces, databases, `target/`, secrets and the conformance scratch never reach the daemon. `python3 docker/check_dockerignore.py`
checks the allow-list against `git ls-files`.

### What is in the image

| | why (code path) |
|---|---|
| `libc6`, `libgcc-s1` (base) | the dist binary links only `libc.so.6`, `libm.so.6`, `libgcc_s.so.1` and `ld-linux-*.so.1` (glibc ≥ 2.34; bookworm has 2.36). SQLite is bundled |
| `procps` | `/usr/bin/kill`: `tks-pull/src/adapter.rs` `kill_group` runs `kill -KILL -- -PGID` to end the process group of a source adapter that timed out |
| `hunspell-en-us` | `/usr/share/hunspell/en_US.dic`, the alias guard's default dictionary (`tks-registry/src/alias_guard.rs` `DEFAULT_WORD_FILES`). The build checks its sha256 and that `/usr/share/dict/words` is absent, which is the dictionary set the conformance goldens assume |
| `curl`, `ca-certificates` | the `http` model transport posts through `curl` (`tks-agent/src/transports.rs`), to https endpoints. The HEALTHCHECK uses curl too |
| `tzdata` | `/usr/share/zoneinfo`: `tks-dates/src/tz.rs` (the user's day, `TZ` or America/Los_Angeles). It is already in the base; it is named so that it stays |
| no `python3` | no runtime code path runs it (only `tks-schema` tests do) |

User `tks` (uid/gid 10001, change with `--build-arg TKS_UID=... TKS_GID=...`). The image has one volume, `/data/ws` (the
workspace), and exposes port 8765. It has a HEALTHCHECK on `GET /healthz` (unauthenticated, `{"ok":true}`). ENTRYPOINT and CMD
are in exec form. No token is in the image.

## One instance per host: three layers

1. **A fixed name.** compose uses the service `tks` with `container_name: tks`. With `docker run`, use `--name tks`. A second
   `docker compose up` reuses the container, and a second container named `tks` fails with "name already in use".
2. **The workspace lock** (`/data/ws/out/.workspace.lock`) is held for its whole life by a writable `tks serve` / `tks mcp`. A
   second writer on the same volume exits 2 with `WORKSPACE_LOCKED`.
3. **The host lock**, the backstop for everything the first two miss: a second compose project, a renamed container, another
   volume, or a native `tks serve` next to the container. The image sets `TKS_HOST_LOCK=/run/tks/host.lock`, and that path must be a
   bind mount of ONE host file. A second writable server that mounts (or natively opens) the same file exits 2 at once with
   `HOST_LOCKED: ... held by another writable TotalRecall on this host (...)`. The file is never created. A missing mount (no
   file, or the directory docker creates for a missing `-v` source) is refused, so the lock is never silently a file private to the
   container.

The order is workspace lock, then host lock, then the database unit lock (`BEGIN IMMEDIATE`). Read-only servers take neither
`flock`. Native processes join layer 3 with `--host-lock /run/lock/totalrecall.lock` (or the same `TKS_HOST_LOCK`).
`-e TKS_HOST_LOCK=` turns the host lock off; only do that on a host that will never run a second instance.

Create the host file once, as root. `/run/lock` is a local tmpfs; never put the lock on NFS:

```bash
printf 'f /run/lock/totalrecall.lock 0666 root root -\n' | sudo tee /etc/tmpfiles.d/totalrecall.conf
sudo systemd-tmpfiles --create /etc/tmpfiles.d/totalrecall.conf      # recreated at every boot
```

## Token

`tks serve` binds `0.0.0.0` inside the container, so it requires a bearer token (`--allow-non-loopback`; there is no
unauthenticated mode). The token is read only from the file `/run/secrets/tks_token`. tks refuses the file unless it is mode 0600, and
the `tks` user must own it:

```bash
install -d -m 0700 secrets
head -c 32 /dev/urandom | od -An -tx1 | tr -d ' \n' > secrets/tks_token
sudo chown 10001:10001 secrets/tks_token && sudo chmod 0600 secrets/tks_token
```

A compose `secrets:` entry with `file:` is a bind mount, so the host file's owner and mode are what tks sees. A missing file, a
file readable by group or others, and an empty file all make tks exit 2 before it listens. Clients send
`Authorization: Bearer <token>`.

## Run

With compose (the recommended way; `compose.yaml` explains each line):

```bash
docker compose up -d --build
docker compose ps                   # STATUS "healthy" after the first /healthz
curl -fsS http://127.0.0.1:8765/healthz
curl -fsS -X POST -H "Authorization: Bearer $(sudo cat secrets/tks_token)" -H 'Content-Type: application/json' \
     -d '{}' http://127.0.0.1:8765/v1/documents.list
```

The same with `docker run`:

```bash
docker volume create tks-ws && docker volume create tks-backup
docker run -d --name tks --restart unless-stopped --init \
  -v tks-ws:/data/ws -v tks-backup:/backup \
  --mount type=bind,source=/run/lock/totalrecall.lock,target=/run/tks/host.lock \
  --mount type=bind,source="$PWD/secrets/tks_token",target=/run/secrets/tks_token,readonly \
  -p 127.0.0.1:8765:8765 --stop-timeout 30 \
  --read-only --tmpfs /tmp --cap-drop ALL --security-opt no-new-privileges:true \
  totalrecall:latest
```

Use `--mount type=bind` for the lock, not `-v`. With a missing source `-v` creates a directory and `--mount` fails. tks refuses
either, but `--mount` fails earlier.

* **First start.** The entrypoint runs `tks init /data/ws` when the volume is empty (set `TKS_INIT_NAME` for `--name`), then
  `exec tks serve ...`. A non-empty volume without `workspace.json` is refused (exit 2; probably the wrong volume).
  `TKS_AUTO_INIT=0` skips the step. To create the workspace with a seed and an owner, run it once yourself:
  `docker compose run --rm --no-deps -v "$PWD/seed.json:/seed.json:ro" tks init /data/ws --seed /seed.json --owner me`.
* **Stop.** `docker stop` sends SIGTERM. tks (PID 1's child under `--init`) stops accepting, finishes the requests in flight within
  `--grace-secs` (default 10 s) and exits 0. The stop grace period (30 s) is longer than that, so docker never needs SIGKILL. The
  kernel releases both `flock`s on exit, even after a SIGKILL or an OOM kill.
* **Port.** The port is published on loopback only. For anything wider, put a TLS proxy in front.
* **Time zone.** "Today" is computed in `TZ` (default America/Los_Angeles): `-e TZ=Europe/Berlin`.
* **Arguments.** Arguments after the image name replace the CMD and go to `tks` (`docker run --rm IMAGE --help`). Only `serve`
  triggers the init step.

### Volumes

| mount | what | notes |
|---|---|---|
| `/data/ws` (declared `VOLUME`) | the workspace: `workspace.json`, `corpus/`, `out/tks.db` (+ `-wal`, `-shm`), the locks | a named volume or a bind mount of a directory owned by 10001. Do not put it on NFS/SMB (`flock`, SQLite WAL) |
| `/backup` (optional) | `tks backup` destinations | a second volume, so a backup never sits in the volume it protects |
| `/run/tks/host.lock` | bind mount of the host lock file | the same host file for every TotalRecall on the host |
| `/run/secrets/tks_token` | the token file | 0600, owned by 10001 |

### Read-only side-car

A `--read-only` server opens the database read-only and takes no lock, so it runs next to the writer on the same volume. It sees
every committed write:

```bash
docker compose --profile readonly up -d        # service tks-ro on 127.0.0.1:8766
```

The workspace volume is mounted writable on purpose: a SQLite reader of a WAL database next to a live writer has to write the
`-shm` file. The process itself never writes the database. The side-car has no host-lock mount and needs none.

## MCP over `docker exec -i`

The MCP server speaks JSON-RPC over stdio, so an MCP client starts it inside the running container:

```json
{"mcpServers": {"tks": {"command": "docker", "args": ["exec", "-i", "tks", "tks", "mcp", "--workspace", "/data/ws", "--read-only"]}}}
```

Use `--read-only` next to the running writer. A writable `tks mcp` there exits 2 with `WORKSPACE_LOCKED`, by design: there is
one writer. A client that needs to write uses the HTTP API of the writer. To make MCP the writer instead of HTTP, run the
container with `command: ["mcp", "--workspace", "/data/ws"]` and `stdin_open: true`, keep the host-lock mount, and turn off the
HEALTHCHECK (`healthcheck: {disable: true}`), because then there is no HTTP server answering `/healthz`. `--init` reaps
the processes that `docker exec` sessions leave behind.

## Daily runs

`tks daily begin` and the in-process `tks agent` write the workspace in their own process. They refuse to start next to a live
writable server instead of waiting for its lock: `begin` prints `{"locked": true, "message": "WORKSPACE_LOCKED: ... held by a
writable tks serve ..."}` and exits 3. So, against a running writer:

* **Agent work through the server.** Point the agent at the writer, which is not refused:
  `tks agent --url http://127.0.0.1:8765 ...`, or in `tks-agent.toml` `[client] mode = "http"`, `url = "http://127.0.0.1:8765"`,
  `token_env = "TKS_HTTP_TOKEN"`. Inside the container, read the token from the secret so that it never appears on a command line:
  `docker exec tks sh -c 'TKS_HTTP_TOKEN=$(cat /run/secrets/tks_token) exec tks agent --config /data/ws/tks-agent.toml run'`.
  An in-process agent next to the writer is refused with `WORKSPACE_LOCKED ... talk to it with [client] mode = "http"`.
* **The daily run (`tks daily begin` ... `finish`).** Run it in a window with the writer stopped. The read-only side-car can stay
  up:

  ```bash
  docker compose stop tks
  D="docker compose run --rm --no-deps tks daily --workspace /data/ws --run-root /data/ws/out/daily-runs --backup-dest /backup"
  $D begin            # ... the procedure of docs/sop/daily.md ...; $D finish
  docker compose start tks
  ```

  `docker compose run` gets the same volumes, secret and host-lock mount. Put `tks-agent.toml` (mode 0600, owned by 10001) and
  `config/pull_sources.json` in the workspace volume. A `command` transport or a source adapter must be a program that exists in
  the image. Anything beyond `curl` and `/bin/sh` needs a derived image (`FROM totalrecall:latest`). The `http` transport needs
  nothing more.

Known gap: an in-process `tks agent` / `tks daily` does not check the host lock yet (rust/README.md), so a daily run on a *second*
workspace of the same host is not stopped by it. The fixed container name and the single workspace volume cover that case.

## Backups

```bash
# consistent: the writer is stopped, the backup takes the workspace lock
docker compose stop tks
docker compose run --rm --no-deps tks backup --workspace /data/ws --dest /backup --verify --keep 14
docker compose start tks

# online, best effort: the database copy (VACUUM INTO from a read-only connection) is consistent, but the corpus files may be a
# moment older or newer than it
docker exec tks tks backup --workspace /data/ws --dest /backup --no-lock --verify --json
```

Without `--no-lock`, a backup next to the writer waits `--lock-timeout` seconds (default 30) and fails with `WORKSPACE_LOCKED`.
Copy backups off the host:

```bash
docker run --rm -v totalrecall_tks-backup:/backup:ro -v "$PWD":/out debian:bookworm-slim tar -C /backup -czf /out/tks-backups.tgz .
```

(`totalrecall_` is the compose project prefix; use `tks-backup` with the `docker run` setup.) `tks backups --dest /backup` lists the backups. To restore,
restore into an EMPTY volume (restore refuses a target that is not empty), then point the writer at it
(in `compose.yaml`: `tks-ws: {external: true, name: tks-ws-restored}`) and start it:
`docker volume create tks-ws-restored && docker run --rm -v tks-ws-restored:/data/ws -v totalrecall_tks-backup:/backup totalrecall:latest restore /backup/<name> --target /data/ws`
(`tks restore -h`).

## Validation status

The image was built and checked without a container runtime (none was available): hadolint, the `.dockerignore` check, `ldd`
against the runtime base, and the dist binary run with the image's ENTRYPOINT and CMD under a clean env inside the extracted
`debian:bookworm-slim` root filesystem with the image's packages. The transcript is in `sprint/evidence/container.md`. A real
`docker build` / `docker run` is still to be done.
