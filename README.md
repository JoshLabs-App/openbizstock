# OpenBizStock

[English](README.md) · [简体中文](README.zh-CN.md)

## Inventory software designed for AI, ready for robots

Legacy systems were built for people to operate, with no AI at all. OpenBizStock is built for AI to run — AI enters orders, reconciles, checks stock and plans replenishment; your team just confirms. Cut labour costs starting at 10% today, and be ready for the robot era. Open the software and AI asks what type of business you are and what problem you want solved first — then it configures the system for you.

**Open software, private stock.** The code is fully open; your inventory ledger stays on your own server. Your AI can check inventory and propose orders — a human confirms before anything is booked.

> Status: v0.1 in development. The core described below runs today; forecasting is a skeleton on the roadmap, not a shipped feature.

## Why OpenBizStock

1. **MCP-first, built for AI agents.** A Model Context Protocol server ships in the box, so an AI assistant (Claude, ChatGPT, or any MCP client) can check stock, look up orders, raise alerts and *propose* orders. AI keys are issued with read + propose scopes only: an AI can never book stock movements by itself. Every write intent becomes a proposal a person approves or rejects.
2. **Append-only stock ledger.** Inventory is never edited in place. Every change is a movement record — on hand, reserved, in transit — and corrections are reversal entries with a reason. Current stock, available-to-promise and committable quantities are projections of the ledger, so the books can always be rebuilt and audited: the ledger answers "how did the stock change", the audit log answers "who approved what".
3. **Self-hosted, data stays home.** One single Rust binary, one SQLite file — copy one file to your server and run it, or use one Docker command. No language runtime to install, no cloud account required, no data leaving your building. Export everything at any time.

Legacy inventory suites bolted a chat box onto software designed for clerks. OpenBizStock starts from the other end: the ledger, the proposal/confirm channel and the MCP interface are the product; screens are one client among several. That is also what a warehouse robot will need — a trustworthy ledger, locations, available-to-promise answers and a confirm-before-booking protocol. Build the books right today, and the robot era does not require a system replacement. (The long-term vision: as robots take over the physical layer, labour savings can reach 90%. That is a vision, not a promise — today we start at 10%.)

## What's in v0.1

- **Multi-tenancy** — tenants, users, roles and scoped API keys (hashed at rest, revocable). Cross-tenant access is refused.
- **Append-only stock ledger** — on hand / reserved / in transit buckets, available and committable quantities, reversal-based corrections, full movement history.
- **Order flow** — purchase, sales, return, transfer and stock-count orders through draft → confirm → partial ship/receive → complete / cancel, with idempotency keys and price snapshots pinned when the order is created (later price-list changes never rewrite old orders).
- **Proposal → confirm** — AI agents, imports and partner portals all write through the same channel: create a proposal, a human decides, only then does anything hit the ledger. Unconfirmed proposals book nothing.
- **Cabinet industry pack (demo loop)** — the first industry pack: catalog/dealer sync and configured order drafts (door styles, dimensions and other cabinet fields live in the pack, never in the core), ending in a confirmed order against real stock.
- **MCP server** — six stdio tools: `search_items`, `get_availability`, `get_order`, `list_proposals` (read) and `propose_order`, `propose_stock_adjustment` (propose). Confirmation is never in MCP; a human confirms in the admin UI.
- **CSV import/export** — products, stock and partners in and out as CSV; full data export for exit or backup.
- **Alerts** — out-of-stock, low-stock (reorder point), overstock and slow-moving detection.
- **Price lists** — per-partner pricing resolved at order time and snapshotted onto the order.
- **REST API + minimal admin UI**, audit log, SQLite storage with backup/restore tooling (see [docs/backup-restore.md](docs/backup-restore.md)).

Not yet: demand forecasting and replenishment planning are a skeleton on the roadmap (v0.3) — statistical baselines with backtest reports, suggestions only, never automatic purchasing. We will not claim accuracy we have not measured.

## Quick start

OpenBizStock is a single Rust binary (Axum HTTP server, rusqlite/SQLite storage, MCP server built on the official `rmcp` SDK). The REST API, admin UI, MCP server and demo seeding are subcommands of the same executable — there is no runtime or dependency folder to install alongside it:

```bash
openbizstock serve   # default subcommand: REST API + admin UI on :8787
openbizstock mcp     # MCP server over stdio (needs OBS_API_KEY)
openbizstock seed    # fictional demo data; prints the admin API key once
```

### Single binary

> Prebuilt binaries for Linux (x86_64/arm64) and Windows are on the [GitHub Releases](https://github.com/JoshLabs-App/openbizstock/releases) page with SHA256SUMS. macOS builds join when a GitHub macOS runner is available; until then use Docker or build from source.

Download from https://openbizstock.com — Windows / Mac / Android / Linux buttons download directly (plain names: OpenBizStock-Windows.zip, OpenBizStock-Mac.zip, OpenBizStock-Android.apk, OpenBizStock-Linux.tar.gz). Unzip, then:

```bash
chmod +x openbizstock
./openbizstock serve   # database ./openbizstock.db, http://localhost:8787
```

### Docker

```bash
docker run -d --name openbizstock \
  -p 8787:8787 \
  -v openbizstock-data:/data \
  -e OBS_BOOTSTRAP_TOKEN=change-me \
  ghcr.io/joshlabs-app/openbizstock:latest
```
> The GHCR image is published by the release workflow. One-command trial: `./openbizstock demo` seeds fictional demo data and prints a ready-to-open admin link plus MCP config.


Or build from source (the image contains only the binary):

```bash
git clone https://github.com/JoshLabs-App/openbizstock.git
cd openbizstock
docker compose up -d --build
```

Then open <http://localhost:8787> for the admin UI, or check `curl http://localhost:8787/health`.

### Build from source (Rust)

Requires a stable Rust toolchain (<https://rustup.rs>):

```bash
git clone https://github.com/JoshLabs-App/openbizstock.git
cd openbizstock
cargo run --release            # same as `openbizstock serve`
cargo run --release -- seed    # demo data
cargo run --release -- mcp     # MCP server over stdio
```

Environment variables:

| Variable | Default | Meaning |
|---|---|---|
| `PORT` | `8787` | HTTP port |
| `OBS_DB` | `./openbizstock.db` (`/data/openbizstock.db` in Docker) | SQLite database path |
| `OBS_BOOTSTRAP_TOKEN` | — | Required header (`x-bootstrap-token`) to create tenants once one exists; set it before first run in production |
| `OBS_API_KEY` | — | API key used by the MCP server |

### Demo data

Seed a fictional cabinet brand + dealer, opening stock and one order, so you can click around immediately:

```bash
OBS_DB=./demo.db ./openbizstock seed    # prints the demo admin API key once — save it
OBS_DB=./demo.db ./openbizstock serve
```

All demo names, products and prices are fictional. Seeding is skipped if the database already has a tenant, so it is safe to run once against a fresh file. Delete `demo.db` to start over.

## Connect your AI (MCP)

Create an API key with `read` + `propose` scopes for your AI assistant, then add OpenBizStock to your MCP client. Example for Claude Desktop (`claude_desktop_config.json`):

```json
{
  "mcpServers": {
    "openbizstock": {
      "command": "openbizstock",
      "args": ["mcp"],
      "env": {
        "OBS_API_KEY": "obs_your_read_propose_key",
        "OBS_DB": "/absolute/path/to/openbizstock.db"
      }
    }
  }
}
```

(If the binary is not on your `PATH`, use its absolute path as `command`.) Then ask things like *"Which SKUs are below reorder point?"*, *"Can we promise 40 units of BOX-BASE-30 this week?"* or *"Draft a purchase order for the low-stock items"* — the draft lands in the proposal queue for a human to confirm. The same server works with any MCP-capable client.

## Architecture: core, industry packs, access layers

```
[Industry front-ends]   CabinetX (cabinet design & dealer ordering) · future front-ends
        │ REST / webhooks / MCP
[Industry packs]        Cabinet pack first: door styles, dimensions, catalog rules,
                        configured-order drafts. Pack fields never enter the core.
        │ order drafts with extension attributes, price results
[Domain core]           Tenants/users/roles · partners · SKUs & units · warehouses
                        Append-only stock ledger · order state machine · price snapshots
                        Proposal → confirm · audit log · alerts
        │
[Access layers]         REST API (source of truth) · MCP server · CSV · admin UI
                        — all share the same business logic, no forks
[Storage]               SQLite (single file) behind one access layer; Postgres later if needed
```

The boundary rule: *if the rule would not hold in another industry, it does not belong in the core.* Cabinet dimensions, door styles and catalog rules live in the cabinet pack; the core only stores the resulting order lines, extension attributes and final price snapshots. Other industries start on the generic core; when an industry needs depth, it gets its own pack — each pack makes the core more proven, not more bloated.

### The family

- **OpenBizBooks** — the money ledger (invoicing, receivables/payables, cash).
- **OpenBizStock** — the goods ledger (stock, orders, available-to-promise). This repo.
- **CabinetX** — the cabinet-industry front-end (catalog, design, dealer ordering), the first industry client of OpenBizStock.

The goal: a business owner asks their AI assistant one question — *"How much does this dealer owe us, what is still unshipped, and can we promise this order?"* — and the assistant answers across all three systems, with every write going through proposal + human confirmation.

## Roadmap

- **v0.1 — Generic core** *(in progress)*: multi-tenancy, append-only ledger, order flow, proposal/confirm, price lists, alerts, CSV, REST + MCP, admin UI, Docker self-hosting, cabinet pack demo loop.
- **v0.2 — CabinetX integration** *(planned)*: catalog/dealer/order sync with CabinetX, stock status reflected back with timestamps, design-to-order breakdown into the ledger.
- **v0.3 — Forecasting & replenishment** *(planned, skeleton only today)*: import order/shipment history, statistical forecasting with backtest reports, replenishment suggestions as proposals — standard parts first, custom items clearly marked unpredictable.

Explicitly out of scope: production scheduling/MRP, payments and general-ledger accounting (that's OpenBizBooks), logistics, POS.

## License & trademark

Code is licensed under [AGPL-3.0](LICENSE), the same license as OpenBizBooks: self-hosting for your own business is unrestricted; if you run a modified version as a network service, you must offer its source to your users.

The **OpenBizStock name and logo are trademarks of the project** and are not covered by the AGPL. Forks are welcome — please rename your fork and do not present it as OpenBizStock.

## Contributing

Issues, industry-pack proposals and pull requests are welcome. Start with [CONTRIBUTING.md](CONTRIBUTING.md) — note the core-boundary red line (industry fields never enter the core) and that PRs need tests. Security reports: see [SECURITY.md](SECURITY.md).
