//! OpenBizStock server library: REST API + admin UI + MCP adapter,
//! shared by the CLI binary and the embedded mobile shells (iOS static
//! library; Android ships the binary itself as a child process).
pub mod mcp;
pub mod server;

use serde_json::json;
use stock_app::core::Core;
use stock_pack_cabinet as cabinet;
use stock_store_sqlite::SqliteStore;

#[allow(clippy::panic)]
fn must<T, E: std::fmt::Debug>(r: Result<T, E>, what: &str) -> T {
    match r {
        Ok(v) => v,
        Err(e) => panic!("{what}: {e:?}"),
    }
}
#[allow(clippy::panic)]
fn must_str<'a>(v: Option<&'a str>, what: &str) -> &'a str {
    match v {
        Some(s) => s,
        None => panic!("missing {what}"),
    }
}

#[allow(clippy::unwrap_used)] // demo seed: fail fast on fictional data
pub fn seed_into(core: &Core<SqliteStore>) -> Option<serde_json::Value> {
    if core.tenant_count().unwrap_or(0) > 0 {
        eprintln!("database already has a tenant; seed skipped");
        return None;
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
    cabinet::sync_catalog(core, &auth, &[
        json!({"productName": "Base Cabinet Box", "category": "cabinet", "skuCode": "BOX-BASE-30", "reorderPoint": 10}),
        json!({"productName": "Shaker Door", "category": "door", "skuCode": "DOOR-SHAKER-WHITE", "reorderPoint": 20}),
        json!({"productName": "Soft-Close Hinge", "category": "hardware", "skuCode": "HINGE-SC-110", "reorderPoint": 100}),
        json!({"productName": "Drawer Slide 21in", "category": "hardware", "skuCode": "SLIDE-21", "reorderPoint": 50}),
    ]).unwrap();
    cabinet::sync_dealers(
        core,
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
        core,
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
    // One pending AI proposal so the trial shows propose -> human confirm.
    let ai_key = core
        .create_api_key(
            &auth,
            "ai-assistant",
            &[
                stock_domain::types::Scope::Read,
                stock_domain::types::Scope::Propose,
            ],
        )
        .unwrap();
    // The demo tenant stands for a business that finished onboarding:
    // set its config profile first, because business proposals are
    // refused while onboarding is incomplete (onboarding mutex).
    core.set_config_profile(
        &auth,
        &json!({"region": "加拿大", "currency": "CAD", "currencyName": "加元",
                "taxName": "GST/HST", "taxRate": null, "packSource": "demo",
                "bizType": "经销商", "industry": "橱柜", "warehouseCount": 1,
                "pricing": "经销商倍率", "goal": "查货准"}),
    )
    .unwrap();
    let box_sku = core.sku_by_code(&auth, "BOX-BASE-30").unwrap();
    let proposal = core
        .create_proposal(
            &auth,
            "adjust_stock",
            &json!({
                "skuId": box_sku["id"], "warehouseId": wh["id"],
                "delta": -5, "reason": "demo: damaged in warehouse, AI proposes write-off",
            }),
            Some("demo-proposal-001"),
        )
        .unwrap();
    Some(json!({
        "tenantId": t["tenantId"], "apiKey": t["apiKey"],
        "aiApiKey": ai_key["apiKey"],
        "warehouseId": wh["id"], "dealerId": dealer["id"],
        "priceListId": list["id"], "demoOrderId": order["id"],
        "demoOrderStatus": order["status"], "demoProposalId": proposal["id"],
    }))
}

/// Embedded entry for the iOS shell: open (or create) the database at
/// `db_path`, seed the fictional demo tenant on first run — the same
/// first-run experience as the Android shell — then serve the admin UI
/// and API on 127.0.0.1:`port`. Blocks forever; call from a worker thread.
pub fn run_embedded(db_path: &str, port: u16) -> Result<(), String> {
    std::env::set_var("OBS_BIND", "127.0.0.1");
    let core = Core::new(
        SqliteStore::open(db_path).map_err(|e| format!("open database: {e:?}"))?,
    );
    if core.tenant_count().unwrap_or(0) == 0 {
        seed_into(&core);
    }
    let rt = tokio::runtime::Runtime::new().map_err(|e| format!("tokio runtime: {e}"))?;
    rt.block_on(server::serve(core, port))
        .map_err(|e| format!("http server: {e}"))
}
