#!/usr/bin/env bash
set -euo pipefail
DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
PIDFILE="${PIDFILE:-$DIR/data/server.pid}"
if [ ! -f "$PIDFILE" ]; then echo "not running (no pidfile)"; exit 0; fi
PID="$(cat "$PIDFILE")"
if kill -0 "$PID" 2>/dev/null; then kill "$PID"; sleep 1; kill -9 "$PID" 2>/dev/null || true; echo "stopped pid $PID"; else echo "stale pidfile"; fi
rm -f "$PIDFILE"
