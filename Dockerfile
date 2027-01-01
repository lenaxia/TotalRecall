# syntax=docker/dockerfile:1
# TotalRecall (tks) container image. Build from the repository root:
#   docker build -t totalrecall:latest .
# Run, volumes, token, host lock, daily runs, backups: docs/container.md.

# ---------------------------------------------------------------- builder
# rust-version in rust/Cargo.toml says 1.89, but the tree does not compile with 1.89 (E0308 in tks-anchors/src/scan.rs, checked
# 2026-12-31); the sprint builds and tests with 1.101. Same Debian release as the runtime stage, so the glibc the binary links
# against (it needs GLIBC_2.34 at most) is the runtime's 2.36.
FROM rust:1.101-bookworm AS builder
WORKDIR /src
# Only what the build reads: the Cargo workspace and spec/ (include_str! of spec/errors.json, build.rs of tks-mcp reads
# spec/mcp-tools.json). .dockerignore keeps everything else (workspaces, databases, target/) out of the context.
COPY rust/ rust/
COPY spec/ spec/
WORKDIR /src/rust
# The shipped build is the dist profile (rust/README.md, Cargo.toml [profile.dist]: fat LTO, stripped).
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/src/rust/target \
    cargo build --locked --profile dist --bin tks \
    && install -m 0755 target/dist/tks /usr/local/bin/tks

# ---------------------------------------------------------------- runtime
FROM debian:bookworm-slim AS runtime
ARG TKS_UID=10001
ARG TKS_GID=10001
# Runtime packages (justification and code paths: docs/container.md "What is in the image"):
#   procps          /usr/bin/kill: tks-pull adapter.rs kill_group runs `kill -KILL -- -PGID` to end a timed-out source adapter's group
#   hunspell-en-us  /usr/share/hunspell/en_US.dic: the alias guard's default dictionary (tks-registry alias_guard.rs); the
#                   conformance goldens assume exactly this file and NO /usr/share/dict/words (checked below)
#   curl, ca-certificates  the `http` model transport posts to a non-loopback https:// endpoint through `curl`
#                   (tks-agent transports.rs); the healthcheck uses curl too
#   tzdata          /usr/share/zoneinfo: tks-dates tz.rs (the user's day, America/Los_Angeles by default); already in the base,
#                   named so that it stays
# libc6 / libgcc-s1 (the binary's only shared libraries) are part of the base. No python3: no runtime path runs it.
# Versions are not pinned (hadolint DL3008): bookworm point releases replace the security-fixed packages (curl deb12uN), so a pin
# would break the build at the next update; the base tag pins the release. pipefail: the sha256sum check below reads a pipe.
SHELL ["/bin/bash", "-o", "pipefail", "-c"]
# hadolint ignore=DL3008
RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates curl hunspell-en-us procps tzdata \
    && rm -rf /var/lib/apt/lists/* \
    && echo "829a043cf078d1e80e886289a13823454977f442a239a859d2133ea61944aa60  /usr/share/hunspell/en_US.dic" | sha256sum -c - \
    && test ! -e /usr/share/dict/words \
    && test -x /usr/bin/kill \
    && groupadd --gid "${TKS_GID}" tks \
    && useradd --uid "${TKS_UID}" --gid tks --home-dir /home/tks --create-home --shell /usr/sbin/nologin tks \
    && install -d -o tks -g tks -m 0700 /data/ws /backup \
    && install -d -o root -g root -m 0755 /run/tks

COPY --from=builder /usr/local/bin/tks /usr/local/bin/tks
COPY --chmod=0755 docker/tks-entrypoint.sh /usr/local/bin/tks-entrypoint

# The host-wide single-writer lock (story singleton): a writable `tks serve` / `tks mcp` flocks this file for its life. It must be a
# bind mount of ONE host file (e.g. /run/lock/totalrecall.lock); it is never created, so a run without the mount fails loudly
# instead of locking a container-private file. Opt out explicitly with -e TKS_HOST_LOCK= (docs/container.md).
ENV TKS_HOST_LOCK=/run/tks/host.lock \
    TKS_WORKSPACE=/data/ws \
    HOME=/home/tks

USER tks
WORKDIR /data/ws
# The workspace (workspace.json, corpus/, out/tks.db). Backups go to a second volume mounted at /backup (not declared, optional).
VOLUME ["/data/ws"]
EXPOSE 8765
STOPSIGNAL SIGTERM
# GET /healthz answers {"ok":true} without authentication (tks-http server.rs). Matches the default --bind port.
HEALTHCHECK --interval=30s --timeout=5s --start-period=20s --retries=3 \
    CMD ["curl", "-fsS", "-o", "/dev/null", "http://127.0.0.1:8765/healthz"]
# The entrypoint runs `tks init` on an EMPTY workspace volume before `serve` (idempotent), then execs tks as PID 1, so SIGTERM from
# `docker stop` reaches tks serve (it stops accepting and finishes requests in flight, up to --grace-secs, default 10 s).
ENTRYPOINT ["/usr/local/bin/tks-entrypoint"]
# The token is NEVER in the image: mount it (0600, owned by the tks user) at /run/secrets/tks_token (docker/compose secret).
CMD ["serve", "--workspace", "/data/ws", "--bind", "0.0.0.0:8765", "--allow-non-loopback", "--token-file", "/run/secrets/tks_token"]
