# Security Policy

## Reporting a vulnerability

Please report security issues privately — do not open a public GitHub issue
for a vulnerability.

- Use GitHub private vulnerability reporting on this repository:
  Security tab → "Report a vulnerability". Include a description, the
  affected version/commit, and reproduction steps if you have them.

Please give us a reasonable chance to fix the issue before public disclosure.

## Response expectations

OpenBizStock is maintained by a small team. We will make a **best effort** to
acknowledge reports, assess impact and ship fixes, but we do **not** promise
an SLA, a fixed response time, or a bounty. Critical issues affecting the
stock ledger, tenant isolation or authentication get priority.

## Supported versions

Only the latest release line (currently v0.1.x) receives security fixes.
Self-hosters should track releases and upgrade; back up your database before
upgrading (see [docs/backup-restore.md](docs/backup-restore.md)).

## Hardening notes for self-hosters

- Set `OBS_BOOTSTRAP_TOKEN` to a long random value before first run; tenant
  creation requires it once a tenant exists.
- Issue AI/MCP API keys with `read` + `propose` scopes only, never `write`
  or `admin`. Revoke keys you no longer use.
- Put the service behind HTTPS (reverse proxy) before exposing it beyond
  localhost; API keys travel as bearer tokens.
- The database is a single SQLite file: protect it like the books it is —
  filesystem permissions, encrypted backups, tested restores.
