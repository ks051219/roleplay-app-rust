#!/usr/bin/env bash
set -euo pipefail
DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$DIR"
BIN="${BIN:-$DIR/target/release/roleplay-server-rust}"
TMP="$(mktemp -d)"
cleanup(){ [ -n "${MOCK_PID:-}" ] && kill "$MOCK_PID" 2>/dev/null || true; [ -n "${SRV_PID:-}" ] && kill "$SRV_PID" 2>/dev/null || true; rm -rf "$TMP"; }
trap cleanup EXIT
free_port(){ python3 - <<'PY'
import socket
s=socket.socket(); s.bind(("127.0.0.1",0)); print(s.getsockname()[1]); s.close()
PY
}
INSTANCE_ID="${SMOKE_INSTANCE_ID:-$(python3 - <<'PY'
import uuid
print("smoke-" + uuid.uuid4().hex[:16])
PY
)}"
MOCK_READY="mock-ready-$(python3 - <<'PY'
import uuid
print(uuid.uuid4().hex[:16])
PY
)"
SRV_READY="srv-ready-$(python3 - <<'PY'
import uuid
print(uuid.uuid4().hex[:16])
PY
)"
MOCK_PORT="${MOCK_PORT:-$(free_port)}"
SRV_PORT="${SRV_PORT:-$(free_port)}"
while [ "$SRV_PORT" = "$MOCK_PORT" ]; do SRV_PORT="$(free_port)"; done
write_providers(){
cat > "$TMP/providers.json" <<JSON
{"main":{"type":"openai","base_url":"http://127.0.0.1:$MOCK_PORT/v1","api_key_env":"MAIN_API_KEY","default_model":"mock-main","timeout_s":15,"stream":true},"extractor":{"type":"openai","base_url":"http://127.0.0.1:$MOCK_PORT/v1","api_key_env":"EXTRACTOR_API_KEY","default_model":"mock-ext","timeout_s":15,"stream":false}}
JSON
}
mock_started=0
for attempt in 1 2 3; do
  write_providers
  MOCK_PORT="$MOCK_PORT" INSTANCE_ID="$INSTANCE_ID" READY_NONCE="$MOCK_READY" python3 "$DIR/scripts/mock_upstream.py" >"$TMP/mock.log" 2>&1 & MOCK_PID=$!
  mock_ok=0
  for i in $(seq 1 40); do
    if kill -0 "$MOCK_PID" 2>/dev/null && grep -q "^READY $MOCK_READY$" "$TMP/mock.log" 2>/dev/null && curl -fsS -m 1 "http://127.0.0.1:$MOCK_PORT/models" 2>/dev/null | grep -Eq "\"instance_id\"[[:space:]]*:[[:space:]]*\"$INSTANCE_ID\""; then mock_ok=1; break; fi
    kill -0 "$MOCK_PID" 2>/dev/null || break
    sleep 0.1
  done
  if [ "$mock_ok" = "1" ]; then
    sleep 0.2
    if kill -0 "$MOCK_PID" 2>/dev/null && grep -q "^READY $MOCK_READY$" "$TMP/mock.log" 2>/dev/null; then mock_started=1; break; fi
  fi
  echo "mock start attempt $attempt failed on port $MOCK_PORT"; cat "$TMP/mock.log" 2>/dev/null || true
  kill "$MOCK_PID" 2>/dev/null || true
  wait "$MOCK_PID" 2>/dev/null || true
  MOCK_PID=""
  MOCK_PORT="$(free_port)"
  while [ "$MOCK_PORT" = "$SRV_PORT" ]; do MOCK_PORT="$(free_port)"; done
done
if [ "$mock_started" != "1" ]; then echo "mock upstream health check failed"; exit 1; fi
server_started=0
for attempt in 1 2 3; do
  : > "$TMP/server.log"
  env DB_PATH="$TMP/app.db" AUTH_USERNAME=admin AUTH_PASSWORD=testpass AUTH_TOKEN_SECRET=smoke-secret-012345678901234567890123 PORT="$SRV_PORT" INSTANCE_ID="$INSTANCE_ID" READY_NONCE="$SRV_READY" PROVIDERS_CONFIG="$TMP/providers.json" MAIN_API_KEY=test EXTRACTOR_API_KEY=test UPSTREAM_ALLOW_PRIVATE=true BUDGET_L2=20 EXTRACT_EVERY_N_TURNS=1 EXTRACT_WORKER_POLL_S=0.2 "$BIN" >"$TMP/server.log" 2>&1 & SRV_PID=$!
  ok=0
  for i in $(seq 1 50); do
    if kill -0 "$SRV_PID" 2>/dev/null && grep -q "^READY $SRV_READY$" "$TMP/server.log" 2>/dev/null && curl -fsS -m 1 "http://127.0.0.1:$SRV_PORT/health" 2>/dev/null | grep -Eq "\"instance_id\"[[:space:]]*:[[:space:]]*\"$INSTANCE_ID\""; then
      sleep 0.3
      if kill -0 "$SRV_PID" 2>/dev/null && grep -q "^READY $SRV_READY$" "$TMP/server.log" 2>/dev/null && curl -fsS -m 1 "http://127.0.0.1:$SRV_PORT/health" 2>/dev/null | grep -Eq "\"instance_id\"[[:space:]]*:[[:space:]]*\"$INSTANCE_ID\""; then ok=1; break; fi
    fi
    kill -0 "$SRV_PID" 2>/dev/null || break
    sleep 0.2
  done
  if [ "$ok" = "1" ]; then server_started=1; break; fi
  echo "server start attempt $attempt failed on port $SRV_PORT"; cat "$TMP/server.log" 2>/dev/null || true
  kill "$SRV_PID" 2>/dev/null || true
  wait "$SRV_PID" 2>/dev/null || true
  SRV_PID=""
  SRV_PORT="$(free_port)"
  while [ "$SRV_PORT" = "$MOCK_PORT" ]; do SRV_PORT="$(free_port)"; done
done
if [ "$server_started" != "1" ]; then echo "server health check failed"; exit 1; fi
SMOKE_BASE="http://127.0.0.1:$SRV_PORT" MOCK_BASE="http://127.0.0.1:$MOCK_PORT" python3 "$DIR/scripts/smoke_test.py"
