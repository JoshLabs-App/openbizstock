#!/usr/bin/env bash
# OpenBizStock backup: consistent SQLite snapshot via VACUUM INTO.
# Safe to run while the server is up (WAL mode). Runs outside the service
# container (which contains only the binary): needs python3 with its
# standard sqlite3 module — no sqlite3 CLI required.
#
# Usage:
#   scripts/backup.sh [DB_PATH] [BACKUP_DIR]
# Defaults: DB_PATH=${OBS_DB:-./openbizstock.db}  BACKUP_DIR=./backups
set -euo pipefail

DB_PATH="${1:-${OBS_DB:-./openbizstock.db}}"
BACKUP_DIR="${2:-./backups}"

if [ ! -f "$DB_PATH" ]; then
  echo "error: database not found: $DB_PATH" >&2
  exit 1
fi
mkdir -p "$BACKUP_DIR"

STAMP="$(date +%Y%m%d-%H%M%S)"
OUT="$BACKUP_DIR/openbizstock-$STAMP.db"
if [ -e "$OUT" ]; then
  echo "error: backup already exists: $OUT" >&2
  exit 1
fi

# VACUUM INTO writes a clean, standalone copy (no -wal/-shm sidecars needed).
# Paths pass through the environment so quoting can never break the SQL.
OBS_BACKUP_SRC="$DB_PATH" OBS_BACKUP_OUT="$OUT" python3 <<'EOF'
import os
import sqlite3
import sys
import urllib.parse

src = os.path.abspath(os.environ["OBS_BACKUP_SRC"])
out = os.path.abspath(os.environ["OBS_BACKUP_OUT"])

db = sqlite3.connect("file:" + urllib.parse.quote(src) + "?mode=ro", uri=True)
db.execute("VACUUM INTO ?", (out,))
db.close()

# Verify the copy before calling it a backup.
check = sqlite3.connect("file:" + urllib.parse.quote(out) + "?mode=ro", uri=True)
rows = [row[0] for row in check.execute("PRAGMA integrity_check")]
check.close()
if rows != ["ok"]:
    print(f"integrity_check failed for {out}: {rows}", file=sys.stderr)
    sys.exit(1)
print(f"backup ok: {out} (integrity_check: ok)")
EOF

ls -lh "$OUT"
