#!/bin/sh
# tks-entrypoint: the ENTRYPOINT of the TotalRecall image (docs/container.md).
#
# Before `tks serve`, create the workspace when the volume is EMPTY (first start): `tks init "$TKS_WORKSPACE"`. Idempotent: a
# volume that already holds workspace.json is left alone. A NON-empty directory without workspace.json is refused (exit 2)
# instead of initialised: it is usually the wrong volume, and a fresh empty workspace would hide that. TKS_AUTO_INIT=0 turns
# the step off. TKS_INIT_NAME sets `--name`.
#
# Then `exec tks "$@"`: tks replaces this shell and is PID 1 (or the child of --init / tini), so `docker stop`'s SIGTERM reaches it.
set -eu

ws="${TKS_WORKSPACE:-/data/ws}"

if [ "${1:-}" = "serve" ] && [ "${TKS_AUTO_INIT:-1}" = "1" ] && [ ! -e "$ws/workspace.json" ]; then
    if [ -d "$ws" ] && [ -n "$(ls -A "$ws" 2>/dev/null)" ]; then
        echo "tks-entrypoint: $ws is not empty but holds no workspace.json; not initialising it (wrong volume?)." >&2
        echo "tks-entrypoint: mount the workspace volume at $ws, or set TKS_AUTO_INIT=0 and create it yourself." >&2
        exit 2
    fi
    if [ -n "${TKS_INIT_NAME:-}" ]; then
        tks init "$ws" --name "$TKS_INIT_NAME"
    else
        tks init "$ws"
    fi
fi

exec tks "$@"
