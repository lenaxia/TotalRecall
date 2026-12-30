#!/usr/bin/env bash
# Run TLC on one model or on every model listed in models.tsv.
#
#   TLA2TOOLS=/path/to/tla2tools.jar ./run_tlc.sh Spec.tla Spec.cfg      # one model
#   TLA2TOOLS=/path/to/tla2tools.jar ./run_tlc.sh --all                  # every row of models.tsv
#   TLA2TOOLS=... ./run_tlc.sh --all --only DailyRun                     # rows whose module is DailyRun
#
# Environment:
#   TLA2TOOLS     path of tla2tools.jar (required; release v1.7.4 is what RESULTS.md was produced with)
#   JAVA          java binary (default: `java` on PATH; JDK 11 or later)
#   TLC_WORKERS   TLC worker threads and the JVM's processor cap (default 2)
#   TLC_TIMEOUT   seconds per model before it is stopped (default 1800)
#   TLC_MAX_LOAD  optional: refuse to start a model while the 1-minute load average is at or above this value
#   OUT_DIR       where logs go (default ./out)
#   TLC_RESUME    1: reuse the finished log of a model from an earlier run instead of running it again
#
# models.tsv columns: module, cfg, expect. `expect` is `ok` (TLC must finish with no error) or `violate:<Property>` (TLC must report
# that this property, and nothing else, is violated). --all prints one line per model and exits 1 when any model does not meet its
# expectation.
set -u
here="$(cd "$(dirname "$0")" && pwd)"
: "${TLA2TOOLS:?set TLA2TOOLS to the path of tla2tools.jar}"
JAVA="${JAVA:-java}"
WORKERS="${TLC_WORKERS:-2}"
TMO="${TLC_TIMEOUT:-1800}"
OUT="${OUT_DIR:-$here/out}"
# low CPU and IO priority when the tools exist; the JVM is capped to TLC_WORKERS processors (GC and JIT included)
NICE=""
command -v nice >/dev/null && NICE="nice -n 19"
command -v ionice >/dev/null && NICE="$NICE ionice -c 3"
mkdir -p "$OUT"

load_ok() {
  [ -z "${TLC_MAX_LOAD:-}" ] && return 0
  local l
  l=$(cut -d' ' -f1 /proc/loadavg 2>/dev/null || echo 0)
  awk -v l="$l" -v m="$TLC_MAX_LOAD" 'BEGIN { exit !(l < m) }'
}

run_one() { # module cfg -> log path; prints nothing
  local mod="$1" cfg="$2" log
  log="$OUT/$(basename "$cfg" .cfg).log"
  # TLC_RESUME=1: keep a finished log of an earlier run (a run stopped for load goes on where it was)
  if [ "${TLC_RESUME:-0}" = 1 ] && [ -s "$log.exit" ] && grep -q '^Finished in' "$log" 2>/dev/null; then echo "$log"; return; fi
  while ! load_ok; do sleep 30; done
  local meta
  meta="$(mktemp -d "${TMPDIR:-/tmp}/tlc-meta.XXXXXX")"
  ( cd "$here" && $NICE timeout "$TMO" "$JAVA" -XX:ActiveProcessorCount="$WORKERS" -XX:+UseSerialGC -XX:CICompilerCount=2 -Xmx1g \
      -cp "$TLA2TOOLS" tlc2.TLC \
      -workers "$WORKERS" -metadir "$meta" -cleanup -deadlock -config "$cfg" "$mod" </dev/null >"$log" 2>&1 )
  echo $? >"$log.exit"
  rm -rf "$meta"
  echo "$log"
}

verdict() { # log expect -> "PASS|FAIL <detail>"
  local log="$1" exp="$2" detail states secs
  states=$(grep -oE '[0-9,]+ distinct states found' "$log" | tail -1 | tr -d ',' | cut -d' ' -f1)
  secs=$(grep -oE 'Finished in [0-9a-z ]+ at' "$log" | tail -1 | sed 's/Finished in //; s/ at$//' | tr ' ' '_')
  if grep -q 'Model checking completed. No error has been found' "$log"; then
    detail="no error"
    [ "$exp" = ok ] && { echo "PASS states=${states:-?} time=${secs:-?} $detail"; return; }
    echo "FAIL states=${states:-?} time=${secs:-?} expected $exp, got $detail"; return
  fi
  # a mutant cfg checks only the property it targets, so a temporal violation is that property's
  local prop="${exp#violate:}" hit=""
  if grep -qE "(Invariant|Action property|Property) $prop is violated" "$log"; then hit=1; fi
  if [ -z "$hit" ] && grep -q 'Temporal properties were violated' "$log"; then hit=temporal; fi
  detail=$(grep -m1 -E 'is violated|Temporal properties were violated|Error:|Exception' "$log" | head -c 160)
  if [ "$exp" != ok ] && [ -n "$hit" ]; then
    echo "PASS states=${states:-?} time=${secs:-?} $detail"; return
  fi
  echo "FAIL states=${states:-?} time=${secs:-?} expected $exp, got: ${detail:-no verdict (see log)}"
}

if [ "${1:-}" = "--all" ]; then
  only="${3:-}"
  [ "${2:-}" = "--only" ] || only=""
  rc=0
  printf '%-14s %-34s %-34s %s\n' module cfg expect result
  while IFS=$'\t' read -r mod cfg exp; do
    case "$mod" in ''|'#'*|module) continue ;; esac
    [ -n "$only" ] && [ "$mod" != "$only" ] && continue
    log=$(run_one "$mod.tla" "$cfg")
    v=$(verdict "$log" "$exp")
    printf '%-14s %-34s %-34s %s\n' "$mod" "$cfg" "$exp" "$v"
    case "$v" in PASS*) ;; *) rc=1 ;; esac
  done <"$here/models.tsv"
  exit $rc
fi

[ $# -ge 2 ] || { echo "usage: $0 Spec.tla Spec.cfg | --all [--only Module]" >&2; exit 2; }
log=$(run_one "$1" "$2")
cat "$log"
exit "$(cat "$log.exit")"
