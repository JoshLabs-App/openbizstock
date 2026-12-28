#!/usr/bin/env bash
# OpenBizStock restore: verify a backup, then put it in place.
# Runs outside the service container (which contains only the binary):
# needs python3 with its standard sqlite3 module.
#
# Usage:
#   scripts/restore.sh BACKUP_FILE [DB_PATH]
# Defaults: DB_PATH=${OBS_DB:-./openbizstock.db}
#
# IMPORTANT: stop the OpenBizStock server (and any MCP process using the
# same database) before restoring. The current database, if any, is kept
# as <DB_PATH>.pre-restore-<timestamp> — nothing is deleted.
set -euo pipefail

BACKUP_FILE="${1:?usage: scripts/restore.sh BACKUP_FILE [DB_PATH]}"
DB_PATH="${2:-${OBS_DB:-./openbizstock.db}}"

if [ ! -f "$BACKUP_FILE" ]; then
  echo "error: backup not found: $BACKUP_FILE" >&2
  exit 1
fi

# Verify before touching anything.
OBS_RESTORE_SRC="$BACKUP_FILE" python3 <<'EOF'
import os
import sqlite3
import sys
import urllib.parse

src = os.path.abspath(os.environ["OBS_RESTORE_SRC"])
db = sqlite3.connect("file:" + urllib.parse.quote(src) + "?mode=ro", uri=True)
rows = [row[0] for row in db.execute("PRAGMA integrity_check")]
if rows != ["ok"]:
    db.close()
    print(f"integrity_check failed for {src}: {rows} — restore aborted", file=sys.stderr)
    sys.exit(1)
tenants = db.execute("SELECT COUNT(*) FROM tenants").fetchone()[0]
db.close()
print(f"backup verified: integrity_check ok, tenants: {tenants}")
EOF

mkdir -p "$(dirname "$DB_PATH")"

if [ -f "$DB_PATH" ]; then
  KEEP="$DB_PATH.pre-restore-$(date +%Y%m%d-%H%M%S)"
  mv "$DB_PATH" "$KEEP"
  echo "previous database kept at: $KEEP"
fi
# Stale WAL sidecars belong to the old database; move them aside too.
for side in "$DB_PATH-wal" "$DB_PATH-shm"; do
  if [ -f "$side" ]; then
    mv "$side" "$side.pre-restore-$(date +%Y%m%d-%H%M%S)"
  fi
done

cp "$BACKUP_FILE" "$DB_PATH"
echo "restored: $BACKUP_FILE -> $DB_PATH"
echo "start the server and check: curl http://localhost:8787/health"
