# Backup & restore

OpenBizStock stores everything in one SQLite file (`OBS_DB`, default
`./openbizstock.db`; `/data/openbizstock.db` in Docker). That file is your
stock ledger — back it up like the books it is.

## How backup works

Do **not** just copy the `.db` file while the server is running: in WAL mode
recent commits may live in the `-wal` sidecar, and a plain copy can be torn
or stale. Use SQLite's `VACUUM INTO`, which writes a clean, standalone,
consistent snapshot while the server keeps running. The provided script does
exactly that via python3's standard `sqlite3` module (no `sqlite3` CLI
needed) and runs `PRAGMA integrity_check` on the copy before calling it a
backup. It runs on the host, outside the service container — the Docker
image contains only the OpenBizStock binary, no python3 or other runtime:

```bash
scripts/backup.sh                      # ./openbizstock.db -> ./backups/openbizstock-<timestamp>.db
scripts/backup.sh /data/openbizstock.db /srv/backups
OBS_DB=/data/openbizstock.db scripts/backup.sh
```

Docker example (database inside the volume): the service image has no
python3, so run a throwaway python container against the same volume and
write the snapshot straight to a host folder:

```bash
mkdir -p ./backups
docker run --rm \
  -v openbizstock-data:/data:ro \
  -v "$PWD/backups:/backups" \
  python:3-slim python3 -c '
import sqlite3, time
db = sqlite3.connect("file:/data/openbizstock.db?mode=ro", uri=True)
out = "/backups/openbizstock-%d.db" % int(time.time())
db.execute("VACUUM INTO ?", (out,))
db.close()
check = sqlite3.connect("file:" + out + "?mode=ro", uri=True)
assert [r[0] for r in check.execute("PRAGMA integrity_check")] == ["ok"]
print("backup ok:", out)
'
```

(Adjust the volume name if your compose project prefixes it differently —
`docker volume ls` shows it. If you bind-mount the database file to the host
instead of using a volume, just run `scripts/backup.sh <host-path>`.)

## Schedule & retention

- Run `scripts/backup.sh` from cron/systemd-timer at least daily; hourly if
  order volume is high. Backups are small and fast.
- Keep snapshots **off the same disk/volume** (another machine, object
  storage, encrypted external drive). A backup on the volume it protects is
  not a backup.
- Keep a rotation, e.g. 7 daily + 4 weekly + 3 monthly. The database
  contains your full ledger and API-key hashes — encrypt backups at rest and
  treat them as confidential.

## Restore

1. **Stop the server** (and any MCP process using the same database):
   `docker compose down` or stop the `openbizstock serve` process.
2. Restore:

   ```bash
   scripts/restore.sh backups/openbizstock-20261228-040000.db
   # or: scripts/restore.sh <backup> /data/openbizstock.db
   ```

   The script verifies the backup with `integrity_check` first, keeps the
   current database as `<db>.pre-restore-<timestamp>` (nothing is deleted),
   moves stale `-wal`/`-shm` sidecars aside, then copies the backup into
   place.
3. Start the server and verify:

   ```bash
   curl http://localhost:8787/health
   # then log in to the admin UI and spot-check stock for a known SKU,
   # and the latest orders/proposals you expect to see.
   ```

## Restore drill (do this before you need it)

An untested backup is a hope, not a backup. Quarterly, or after any upgrade:

```bash
scripts/backup.sh ./openbizstock.db ./backups
OBS_DB=/tmp/restore-drill.db scripts/restore.sh backups/openbizstock-<timestamp>.db /tmp/restore-drill.db
OBS_DB=/tmp/restore-drill.db PORT=8799 ./openbizstock serve &
curl http://localhost:8799/health
# log in with an existing API key, check stock + recent orders, then stop it
rm /tmp/restore-drill.db
```

Record the date of the last successful drill wherever you keep ops notes.

## Notes

- `VACUUM INTO` snapshots are standalone files: no `-wal`/`-shm` companions
  needed, safe to copy anywhere.
- Full data export (CSV/JSON via the API) is for migration and analysis, not
  a substitute for database backup — it does not preserve API keys, audit
  history or ledger internals.
- Before upgrading OpenBizStock: take a backup first, upgrade, verify
  `/health` and a stock spot-check, keep the pre-upgrade snapshot until you
  are confident.
