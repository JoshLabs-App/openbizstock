//! OpenBizStock single binary.
//!   openbizstock [serve]   REST API + admin UI (PORT, OBS_DB env)
//!   openbizstock mcp       MCP server over stdio (OBS_API_KEY, OBS_DB env)
//!   openbizstock seed      fictional demo data, prints admin API key once
mod mcp;
mod server;
use serde_json::json;
use stock_app::core::Core;
use stock_pack_cabinet as cabinet;
use stock_store_sqlite::SqliteStore;

fn must<T, E: std::fmt::Debug>(r: Result<T, E>, what: &str) -> T {
    match r {
        Ok(v) => v,
        Err(e) => {
            eprintln!("{what}: {e:?}");
            std::process::exit(1);
        }
    }
}
fn must_str<'a>(v: Option<&'a str>, what: &str) -> &'a str {
    match v {
        Some(s) => s,
        None => {
            eprintln!("missing {what}");
            std::process::exit(1);
        }
    }
}
fn db_path() -> String {
    std::env::var("OBS_DB").unwrap_or_else(|_| "./openbizstock.db".into())
}
fn open_core() -> Core<SqliteStore> {
    Core::new(must(SqliteStore::open(&db_path()), "open database"))
}

#[allow(clippy::unwrap_used)] // demo seed: fail fast on fictional data
fn seed() {
    let core = open_core();
    if core.tenant_count().unwrap_or(0) > 0 {
        eprintln!("database already has a tenant; seed skipped");
        return;
    }
    let t = must(
        core.create_tenant("Demo Cabinet Brand", "Demo Admin", None),
        "tenant",
    );
    let auth = must(
        core.authenticate(must_str(t["apiKey"].as_str(), "apiKey")),
        "auth",
    );
    let wh = core.create_warehouse(&auth, "Main Warehouse").unwrap();
    core.create_location(&auth, wh["id"].as_str().unwrap(), "A-01")
        .unwrap();
    cabinet::sync_catalog(&core, &auth, &[
        json!({"productName": "Base Cabinet Box", "category": "cabinet", "skuCode": "BOX-BASE-30", "reorderPoint": 10}),
        json!({"productName": "Shaker Door", "category": "door", "skuCode": "DOOR-SHAKER-WHITE", "reorderPoint": 20}),
        json!({"productName": "Soft-Close Hinge", "category": "hardware", "skuCode": "HINGE-SC-110", "reorderPoint": 100}),
        json!({"productName": "Drawer Slide 21in", "category": "hardware", "skuCode": "SLIDE-21", "reorderPoint": 50}),
    ]).unwrap();
    cabinet::sync_dealers(
        &core,
        &auth,
        &[json!({"name": "Demo Dealer Kitchen Co", "externalRef": "demo-dealer-1"})],
    )
    .unwrap();
    let dealer = core.list_partners(&auth, Some("dealer")).unwrap()[0].clone();
    let list = core
        .create_price_list(&auth, "Dealer List 2026", "USD")
        .unwrap();
    for (code, price) in [
        ("BOX-BASE-30", 180.0),
        ("DOOR-SHAKER-WHITE", 65.0),
        ("HINGE-SC-110", 4.5),
        ("SLIDE-21", 12.0),
    ] {
        let sku = core.sku_by_code(&auth, code).unwrap();
        core.set_price(
            &auth,
            list["id"].as_str().unwrap(),
            sku["id"].as_str().unwrap(),
            Some(stock_domain::types::Money::from_dollars(price)),
            None,
            None,
        )
        .unwrap();
        core.set_price(
            &auth,
            list["id"].as_str().unwrap(),
            sku["id"].as_str().unwrap(),
            None,
            dealer["id"].as_str(),
            Some(0.62),
        )
        .unwrap();
    }
    for (code, qty) in [
        ("BOX-BASE-30", 60.0),
        ("DOOR-SHAKER-WHITE", 120.0),
        ("HINGE-SC-110", 800.0),
        ("SLIDE-21", 200.0),
    ] {
        let sku = core.sku_by_code(&auth, code).unwrap();
        core.adjust_stock(
            &auth,
            sku["id"].as_str().unwrap(),
            wh["id"].as_str().unwrap(),
            stock_domain::types::Qty::from_units(qty),
            "demo opening stock",
        )
        .unwrap();
    }
    let order = cabinet::cabinet_order_draft(
        &core,
        &auth,
        &json!({
            "partnerId": dealer["id"], "warehouseId": wh["id"], "priceListId": list["id"],
            "externalRef": "demo-design-001", "idempotencyKey": "demo-order-001",
            "cabinets": [{
                "attrs": {"doorStyle": "shaker", "finish": "white", "widthMm": 762,
                          "heightMm": 876, "depthMm": 610, "designRef": "demo-design-001"},
                "qty": 4, "unitPrice": 420,
                "breakdown": [
                    {"skuCode": "BOX-BASE-30", "qty": 1},
                    {"skuCode": "DOOR-SHAKER-WHITE", "qty": 2},
                    {"skuCode": "HINGE-SC-110", "qty": 4},
                    {"skuCode": "SLIDE-21", "qty": 2},
                ],
            }],
        }),
    )
    .unwrap();
    println!(
        "{}",
        serde_json::to_string_pretty(&json!({
            "tenantId": t["tenantId"], "apiKey": t["apiKey"],
            "warehouseId": wh["id"], "dealerId": dealer["id"],
            "priceListId": list["id"], "demoOrderId": order["id"],
            "demoOrderStatus": order["status"],
        }))
        .unwrap()
    );
    eprintln!(
        "Demo seeded. Start: OBS_DB={} openbizstock serve",
        db_path()
    );
}

#[tokio::main]
async fn main() {
    let cmd = std::env::args().nth(1).unwrap_or_else(|| "serve".into());
    match cmd.as_str() {
        "seed" => seed(),
        "mcp" => {
            let core = open_core();
            let key = must(
                std::env::var("OBS_API_KEY"),
                "OBS_API_KEY env is required for mcp",
            );
            let auth = must(core.authenticate(&key), "invalid OBS_API_KEY");
            must(mcp::serve_stdio(core, auth).await, "mcp server");
        }
        "serve" => {
            let port: u16 = std::env::var("PORT")
                .ok()
                .and_then(|p| p.parse().ok())
                .unwrap_or(8787);
            must(server::serve(open_core(), port).await, "http server");
        }
        other => {
            eprintln!("unknown command: {other}\nusage: openbizstock [serve|mcp|seed]");
            std::process::exit(2);
        }
    }
}
