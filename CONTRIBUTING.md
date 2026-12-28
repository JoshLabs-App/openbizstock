# Contributing to OpenBizStock

Thanks for helping build inventory software designed for AI. This project is
young (v0.1); small, well-tested changes land fastest.

## Local setup

Requires a stable Rust toolchain (<https://rustup.rs>). OpenBizStock is a
single Rust binary (Axum + rusqlite/SQLite + the official `rmcp` MCP SDK);
there is no other runtime to install.

```bash
git clone https://github.com/JoshLabs-App/openbizstock.git
cd openbizstock
cargo run --release -- seed   # optional: fictional demo data, prints an admin API key once
cargo run --release           # serve (default): REST API + admin UI on http://localhost:8787
cargo test                    # test suite
cargo clippy --all-targets    # lints (CI runs this too)
cargo run --release -- mcp    # MCP server over stdio (needs OBS_API_KEY)
```

Environment: `PORT` (default 8787), `OBS_DB` (default `./openbizstock.db`),
`OBS_BOOTSTRAP_TOKEN`, `OBS_API_KEY`. See the README for details.

## The core-boundary red line

OpenBizStock is a generic core plus industry packs. The boundary is the
project's most important design rule:

> **Industry fields never enter the core.** If a rule would not hold in
> another industry, it does not belong in the core modules under `src/`.

- Door styles, dimensions, catalog rules, industry pricing formulas → an
  industry pack module, kept separate from the core.
- The core stores tenants, partners, SKUs, warehouses, the append-only stock
  ledger, orders (with extension attributes), price snapshots, proposals and
  audit records. A pack may read the core and submit order drafts with
  extension attributes; it must not change ledger semantics or bypass the
  proposal → confirm channel.
- New industry? Start on the generic core. Open an issue with the
  "Industry pack request" template describing your industry and a real
  workflow before writing a pack — packs are built for real users, not
  hypothetical ones.

Other invariants reviewers will check:

- **Ledger is append-only.** Stock changes are new movement records;
  corrections are reversals with a reason. Never UPDATE or DELETE a movement.
- **Unconfirmed proposals book nothing.** AI/import/portal writes go through
  proposal → human confirm. AI API keys get read + propose scopes only.
- **Price snapshots are pinned** at order confirmation; price-list edits never
  rewrite existing orders.
- **Tenant isolation everywhere.** Every query is tenant-scoped; cross-tenant
  access must be refused and tested.
- **One business logic.** REST, MCP, CSV and the admin UI share the core; do
  not fork logic into an access layer.

## Pull requests

- **Tests required.** Every PR that changes behaviour includes tests
  (run with `cargo test`) and they must pass. Ledger, idempotency,
  proposal and tenant-isolation behaviour especially: wrong books are worse
  than missing features.
- Keep PRs focused; describe what changed, why, and whether the core boundary
  is touched (and if so, why it belongs in the core).
- No real customer, brand or pricing data in code, tests, fixtures or docs —
  demo/test data is fictional.
- No secrets in the repo: no API keys, tokens or `.env` files.
- By contributing you agree your contribution is licensed under AGPL-3.0.
  The OpenBizStock name/trademark is not licensed; forks must rename.

## Issues

- Bugs: use the bug template (version, reproduction steps, expected vs actual).
- Features: use the feature template; for a new industry, use the industry
  pack request and describe the real scenario.
- Security vulnerabilities: do **not** open a public issue — see
  [SECURITY.md](SECURITY.md).
