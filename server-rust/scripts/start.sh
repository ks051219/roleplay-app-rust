#!/usr/bin/env bash
set -euo pipefail
DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$DIR"
if [ -f "$DIR/.env" ]; then set -a; . "$DIR/.env"; set +a; fi
BIN="${BIN:-$DIR/target/release/roleplay-server-rust}"
DB_PATH="${DB_PATH:-$DIR/data/app.db}"
HOST="${HOST:-127.0.0.1}"
PORT="${PORT:-18788}"
PIDFILE="${PIDFILE:-$DIR/data/server.pid}"
LOGFILE="${LOGFILE:-$DIR/data/server.log}"
PROVIDERS_CONFIG="${PROVIDERS_CONFIG:-$DIR/config/providers.json}"
PROVIDER_KEYS_FILE="${PROVIDER_KEYS_FILE:-$DIR/data/provider_keys.json}"
if [ ! -x "$BIN" ]; then echo "missing binary: $BIN (run cargo build --release)" >&2; exit 1; fi
if [ -f "$PIDFILE" ] && kill -0 "$(cat "$PIDFILE")" 2>/dev/null; then echo "already running pid $(cat "$PIDFILE")"; exit 0; fi
mkdir -p "$(dirname "$DB_PATH")" "$(dirname "$PIDFILE")" "$(dirname "$LOGFILE")"
nohup env DB_PATH="$DB_PATH" HOST="$HOST" PORT="$PORT" \
  PROVIDERS_CONFIG="$PROVIDERS_CONFIG" PROVIDER_KEYS_FILE="$PROVIDER_KEYS_FILE" \
  "${BIN}" >>"$LOGFILE" 2>&1 < /dev/null &
echo $! > "$PIDFILE"
sleep 1
if ! kill -0 "$(cat "$PIDFILE")" 2>/dev/null; then echo "start failed; see $LOGFILE" >&2; exit 1; fi
echo "started pid $(cat "$PIDFILE") on http://$HOST:$PORT"
