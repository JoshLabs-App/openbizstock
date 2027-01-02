//! SQLite storage behind one access layer (rusqlite, bundled SQLite).
//! Single-writer, local disk, WAL. Backup = VACUUM INTO + integrity_check
//! (see docs/backup-restore.md). A Postgres driver can replace this layer
//! later; no SQL leaks outside core/db.
use rusqlite::Connection;

#[allow(dead_code)]
pub fn open_db(path: &str) -> rusqlite::Result<Connection> {
    let conn = Connection::open(path)?;
    conn.execute_batch("PRAGMA journal_mode=WAL; PRAGMA foreign_keys=ON; PRAGMA busy_timeout=5000; PRAGMA synchronous=FULL;")?;
    migrate(&conn)?;
    Ok(conn)
}

pub fn migrate(db: &Connection) -> rusqlite::Result<()> {
    db.execute_batch(
        r#"
  CREATE TABLE IF NOT EXISTS tenants (
    id TEXT PRIMARY KEY, name TEXT NOT NULL, created_at TEXT NOT NULL);
  CREATE TABLE IF NOT EXISTS users (
    id TEXT PRIMARY KEY, tenant_id TEXT NOT NULL REFERENCES tenants(id),
    name TEXT NOT NULL, email TEXT, role TEXT NOT NULL DEFAULT 'member',
    created_at TEXT NOT NULL);
  CREATE TABLE IF NOT EXISTS api_keys (
    id TEXT PRIMARY KEY, tenant_id TEXT NOT NULL REFERENCES tenants(id),
    user_id TEXT REFERENCES users(id), name TEXT NOT NULL,
    key_hash TEXT NOT NULL UNIQUE, scopes TEXT NOT NULL,
    created_at TEXT NOT NULL, revoked_at TEXT);
  CREATE TABLE IF NOT EXISTS partners (
    id TEXT PRIMARY KEY, tenant_id TEXT NOT NULL, name TEXT NOT NULL,
    email TEXT, phone TEXT, note TEXT, parent_id TEXT, external_ref TEXT,
    attrs TEXT, created_at TEXT NOT NULL);
  CREATE TABLE IF NOT EXISTS partner_roles (
    tenant_id TEXT NOT NULL, partner_id TEXT NOT NULL, role TEXT NOT NULL,
    PRIMARY KEY (partner_id, role));
  CREATE TABLE IF NOT EXISTS products (
    id TEXT PRIMARY KEY, tenant_id TEXT NOT NULL, name TEXT NOT NULL,
    category TEXT, created_at TEXT NOT NULL);
  CREATE TABLE IF NOT EXISTS skus (
    id TEXT PRIMARY KEY, tenant_id TEXT NOT NULL, product_id TEXT NOT NULL,
    code TEXT NOT NULL, variant TEXT, unit TEXT NOT NULL DEFAULT 'pcs',
    barcode TEXT, kind TEXT NOT NULL DEFAULT 'stock', attrs TEXT,
    reorder_milli INTEGER NOT NULL DEFAULT 0, max_milli INTEGER,
    created_at TEXT NOT NULL, UNIQUE (tenant_id, code));
  CREATE TABLE IF NOT EXISTS warehouses (
    id TEXT PRIMARY KEY, tenant_id TEXT NOT NULL, name TEXT NOT NULL,
    created_at TEXT NOT NULL);
  CREATE TABLE IF NOT EXISTS locations (
    id TEXT PRIMARY KEY, tenant_id TEXT NOT NULL, warehouse_id TEXT NOT NULL,
    code TEXT NOT NULL, UNIQUE (tenant_id, warehouse_id, code));
  CREATE TABLE IF NOT EXISTS price_lists (
    id TEXT PRIMARY KEY, tenant_id TEXT NOT NULL, name TEXT NOT NULL,
    currency TEXT NOT NULL DEFAULT 'USD', created_at TEXT NOT NULL);
  CREATE TABLE IF NOT EXISTS price_items (
    id TEXT PRIMARY KEY, tenant_id TEXT NOT NULL, price_list_id TEXT NOT NULL,
    sku_id TEXT NOT NULL, partner_id TEXT,
    price_cents INTEGER, multiplier REAL,
    UNIQUE (price_list_id, sku_id, partner_id));
  CREATE TABLE IF NOT EXISTS orders (
    id TEXT PRIMARY KEY, tenant_id TEXT NOT NULL,
    type TEXT NOT NULL, status TEXT NOT NULL,
    partner_id TEXT, warehouse_id TEXT, to_warehouse_id TEXT,
    external_ref TEXT, idempotency_key TEXT,
    shortage_note TEXT, note TEXT,
    created_by TEXT, created_at TEXT NOT NULL, updated_at TEXT NOT NULL);
  CREATE TABLE IF NOT EXISTS order_lines (
    id TEXT PRIMARY KEY, tenant_id TEXT NOT NULL, order_id TEXT NOT NULL,
    sku_id TEXT, qty_milli INTEGER NOT NULL, unit TEXT, unit_price_cents INTEGER,
    attrs TEXT, bom_ref TEXT,
    shipped_milli INTEGER NOT NULL DEFAULT 0,
    received_milli INTEGER NOT NULL DEFAULT 0, counted_milli INTEGER);
  -- Append-only stock ledger. Current stock is ALWAYS derived from here.
  -- There is no update/delete path in the API, and triggers reject both.
  CREATE TABLE IF NOT EXISTS movements (
    id TEXT PRIMARY KEY, tenant_id TEXT NOT NULL, sku_id TEXT NOT NULL,
    warehouse_id TEXT NOT NULL, location_id TEXT,
    bucket TEXT NOT NULL, qty_milli INTEGER NOT NULL,
    kind TEXT NOT NULL, order_id TEXT, reversal_of TEXT, reason TEXT,
    actor TEXT, created_at TEXT NOT NULL);
  CREATE TRIGGER IF NOT EXISTS movements_no_update
    BEFORE UPDATE ON movements
    BEGIN SELECT RAISE(ABORT, 'movements are append-only'); END;
  CREATE TRIGGER IF NOT EXISTS movements_no_delete
    BEFORE DELETE ON movements
    BEGIN SELECT RAISE(ABORT, 'movements are append-only'); END;
  CREATE TABLE IF NOT EXISTS proposals (
    id TEXT PRIMARY KEY, tenant_id TEXT NOT NULL,
    type TEXT NOT NULL, payload TEXT NOT NULL,
    status TEXT NOT NULL DEFAULT 'pending',
    requested_by TEXT, decided_by TEXT, result TEXT, idempotency_key TEXT,
    content_hash TEXT, expires_at TEXT, data_version INTEGER,
    created_at TEXT NOT NULL, decided_at TEXT);
  CREATE TABLE IF NOT EXISTS audit_log (
    id TEXT PRIMARY KEY, tenant_id TEXT NOT NULL, actor TEXT,
    action TEXT NOT NULL, entity TEXT, entity_id TEXT, detail TEXT,
    created_at TEXT NOT NULL);
  CREATE TRIGGER IF NOT EXISTS audit_no_update
    BEFORE UPDATE ON audit_log
    BEGIN SELECT RAISE(ABORT, 'audit_log is append-only'); END;
  CREATE TRIGGER IF NOT EXISTS audit_no_delete
    BEFORE DELETE ON audit_log
    BEGIN SELECT RAISE(ABORT, 'audit_log is append-only'); END;
  CREATE TABLE IF NOT EXISTS unit_conversions (
    id TEXT PRIMARY KEY, tenant_id TEXT NOT NULL, sku_id TEXT,
    from_unit TEXT NOT NULL, to_unit TEXT NOT NULL, factor REAL NOT NULL,
    UNIQUE (tenant_id, sku_id, from_unit, to_unit));
  CREATE UNIQUE INDEX IF NOT EXISTS idx_orders_idem
    ON orders(tenant_id, idempotency_key) WHERE idempotency_key IS NOT NULL;
  CREATE UNIQUE INDEX IF NOT EXISTS idx_proposals_idem
    ON proposals(tenant_id, idempotency_key) WHERE idempotency_key IS NOT NULL;
  CREATE INDEX IF NOT EXISTS idx_mov_tenant_sku ON movements(tenant_id, sku_id, warehouse_id);
  CREATE INDEX IF NOT EXISTS idx_orders_tenant ON orders(tenant_id, status);
  -- Business fact: money received against an order (accounting stays in the books).
  CREATE TABLE IF NOT EXISTS payments (
    id TEXT PRIMARY KEY, tenant_id TEXT NOT NULL, order_id TEXT NOT NULL,
    partner_id TEXT, amount_cents INTEGER NOT NULL, method TEXT, note TEXT,
    external_ref TEXT, sync_status TEXT NOT NULL DEFAULT 'not_connected',
    actor TEXT, created_at TEXT NOT NULL);
  CREATE UNIQUE INDEX IF NOT EXISTS idx_payments_ext
    ON payments(tenant_id, external_ref) WHERE external_ref IS NOT NULL;
  -- AI memory lives in the customer's own tenant archive and travels
  -- with export/sync. It is never stored on our servers.
  CREATE TABLE IF NOT EXISTS ai_memories (
    id TEXT PRIMARY KEY, tenant_id TEXT NOT NULL,
    kind TEXT NOT NULL, subject TEXT NOT NULL, content TEXT NOT NULL,
    source TEXT NOT NULL DEFAULT 'user',
    created_at TEXT NOT NULL, updated_at TEXT NOT NULL,
    UNIQUE (tenant_id, kind, subject));
  CREATE TABLE IF NOT EXISTS tenant_settings (
    tenant_id TEXT NOT NULL, key TEXT NOT NULL, value TEXT,
    PRIMARY KEY (tenant_id, key));
  -- Per-order money segments exactly as charged (Mart inbound slips).
  -- Sales orders without a row here predate amount retention or were
  -- created offline; daily closes then use line sums and zero segments.
  CREATE TABLE IF NOT EXISTS order_amounts (
    order_id TEXT PRIMARY KEY, tenant_id TEXT NOT NULL,
    subtotal_cents INTEGER NOT NULL, discount_cents INTEGER NOT NULL DEFAULT 0,
    delivery_fee_cents INTEGER NOT NULL DEFAULT 0,
    tax_cents INTEGER NOT NULL DEFAULT 0, tip_cents INTEGER NOT NULL DEFAULT 0,
    total_cents INTEGER NOT NULL, currency TEXT NOT NULL,
    source TEXT NOT NULL DEFAULT 'mart', created_at TEXT NOT NULL);
  -- Daily close sheets pushed to OpenBizBooks. One close_no per tenant
  -- is final once sent; later orders for the same date go into revision
  -- closes (DC-yyyymmdd-R1, -R2, ...) holding only the incremental orders.
  CREATE TABLE IF NOT EXISTS daily_closes (
    id TEXT PRIMARY KEY, tenant_id TEXT NOT NULL, close_no TEXT NOT NULL,
    date TEXT NOT NULL, status TEXT NOT NULL DEFAULT 'draft',
    payload TEXT NOT NULL, order_ids TEXT NOT NULL DEFAULT '[]',
    books_receipt_id TEXT, last_error TEXT, idempotency_key TEXT NOT NULL,
    created_at TEXT NOT NULL, updated_at TEXT NOT NULL, sent_at TEXT,
    UNIQUE (tenant_id, close_no));
  CREATE UNIQUE INDEX IF NOT EXISTS idx_daily_closes_idem
    ON daily_closes(tenant_id, idempotency_key);
  -- Production module v1 (docs/production-v1-contract.md). Only tenants
  -- whose config_profile.business_type is production/mixed ever write
  -- here; distribution tenants keep behaving exactly as before.
  CREATE TABLE IF NOT EXISTS boms (
    id TEXT PRIMARY KEY, tenant_id TEXT NOT NULL, finished_sku_id TEXT NOT NULL,
    created_at TEXT NOT NULL, updated_at TEXT NOT NULL,
    UNIQUE (tenant_id, finished_sku_id));
  CREATE TABLE IF NOT EXISTS bom_lines (
    id TEXT PRIMARY KEY, tenant_id TEXT NOT NULL, bom_id TEXT NOT NULL,
    material_sku_id TEXT NOT NULL, qty_per_unit_milli INTEGER NOT NULL,
    UNIQUE (bom_id, material_sku_id));
  -- Unit-cost basis per SKU: latest purchase line price wins at read
  -- time; this table is the fallback (manual via update_sku) and the
  -- finished-goods basis written by work-order completion.
  CREATE TABLE IF NOT EXISTS sku_costs (
    tenant_id TEXT NOT NULL, sku_id TEXT NOT NULL,
    unit_cost_cents INTEGER NOT NULL, basis TEXT NOT NULL,
    updated_at TEXT NOT NULL, PRIMARY KEY (tenant_id, sku_id));
  CREATE TABLE IF NOT EXISTS work_orders (
    id TEXT PRIMARY KEY, tenant_id TEXT NOT NULL, work_order_no TEXT NOT NULL,
    finished_sku_id TEXT NOT NULL, planned_milli INTEGER NOT NULL,
    completed_milli INTEGER NOT NULL DEFAULT 0, status TEXT NOT NULL,
    material_warehouse_id TEXT, finished_warehouse_id TEXT,
    labor_cents INTEGER NOT NULL DEFAULT 0, overhead_cents INTEGER NOT NULL DEFAULT 0,
    materials_cost_cents INTEGER, total_cost_cents INTEGER, unit_cost_cents INTEGER,
    required_lines TEXT NOT NULL DEFAULT '[]',
    created_at TEXT NOT NULL, updated_at TEXT NOT NULL, completed_at TEXT,
    UNIQUE (tenant_id, work_order_no));
  -- One row per material per issue event: planned (BOM) vs actually
  -- issued, with the unit cost snapshot used for WIP / completion costing.
  CREATE TABLE IF NOT EXISTS work_order_issues (
    id TEXT PRIMARY KEY, tenant_id TEXT NOT NULL, work_order_id TEXT NOT NULL,
    material_sku_id TEXT NOT NULL, warehouse_id TEXT NOT NULL,
    planned_milli INTEGER NOT NULL, issued_milli INTEGER NOT NULL,
    unit_cost_cents INTEGER NOT NULL, created_at TEXT NOT NULL);
  CREATE TABLE IF NOT EXISTS scrap_records (
    id TEXT PRIMARY KEY, tenant_id TEXT NOT NULL, sku_id TEXT NOT NULL,
    warehouse_id TEXT, work_order_id TEXT, qty_milli INTEGER NOT NULL,
    cost_cents INTEGER NOT NULL, reason TEXT, created_at TEXT NOT NULL);
  CREATE INDEX IF NOT EXISTS idx_wo_tenant_status ON work_orders(tenant_id, status);
  CREATE INDEX IF NOT EXISTS idx_woi_wo ON work_order_issues(tenant_id, work_order_id);
"#,
    )
}
