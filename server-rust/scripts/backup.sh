#!/usr/bin/env bash
set -euo pipefail
DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
DB_PATH="${DB_PATH:-$DIR/data/app.db}"
OUT_DIR="${OUT_DIR:-$DIR/data/backups}"
mkdir -p "$OUT_DIR"
TS="$(date +%Y%m%d-%H%M%S)"
OUT="$OUT_DIR/app-$TS.db"
python3 - "$DB_PATH" "$OUT" <<'PY'
import sqlite3,sys
src,dst=sys.argv[1],sys.argv[2]
a=sqlite3.connect(src); b=sqlite3.connect(dst)
a.backup(b); b.close(); a.close()
PY
# keep latest 14
ls -1t "$OUT_DIR"/app-*.db 2>/dev/null | tail -n +15 | xargs -r rm -f
echo "backup: $OUT"
