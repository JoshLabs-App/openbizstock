#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Production module v1 (docs/production-v1-contract.md): BOM -> work
//! order -> issue with actual-vs-planned differences -> costs ->
//! completion costing -> scrap -> WIP -> daily-close production segment.
//! Plus the distribution-tenant gate: production proposals are refused
//! with an explicit message and the daily close keeps its old shape.
//! All data is fictional; databases are in-memory.
use serde_json::{json, Value};
use stock_app::core::{now, Auth, Core};
use stock_domain::types::Qty;
use stock_store_sqlite::SqliteStore;

fn today() -> String {
    now()[..10].to_string()
}

fn propose(core: &Core<SqliteStore>, auth: &Auth, ptype: &str, payload: Value) -> Value {
    let p = core.create_proposal(auth, ptype, &payload, None).unwrap();
    core.decide_proposal(auth, p["id"].as_str().unwrap(), true)
        .unwrap()["result"]
        .clone()
}

fn stock_of(core: &Core<SqliteStore>, auth: &Auth, sku_id: &str, wh_id: &str) -> f64 {
    core.stock(auth, Some(sku_id), Some(wh_id)).unwrap()[0]["on_hand"]
        .as_f64()
        .unwrap()
}

/// Production tenant: 原料仓 + 成品仓，柜体 (finished) and three materials.
/// 夹板/封边条 get purchase line prices; 铰链 only a manual cost basis.
fn setup() -> (Core<SqliteStore>, Auth, String, String, Value) {
    let core = Core::new(SqliteStore::open(":memory:").unwrap());
    let t = core.create_tenant("柜体厂", "Admin", None).unwrap();
    let auth = core.authenticate(t["apiKey"].as_str().unwrap()).unwrap();
    let raw_wh = core.create_warehouse(&auth, "原料仓").unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    let fin_wh = core.create_warehouse(&auth, "成品仓").unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    let mk = |core: &Core<SqliteStore>, name: &str, code: &str, unit: &str| {
        let p = core.create_product(&auth, name, None).unwrap();
        core.create_sku(
            &auth,
            p["id"].as_str().unwrap(),
            code,
            &json!({"unit": unit}),
        )
        .unwrap()
    };
    let cab = mk(&core, "柜体", "CAB-01", "个");
    let ply = mk(&core, "夹板", "PLY-18", "张");
    let edge = mk(&core, "封边条", "EDGE-1", "米");
    let hinge = mk(&core, "铰链", "HINGE-2", "个");
    // Purchase prices: 夹板 50.00/张， 封边条 2.00/米.
    let po = core
        .create_order(
            &auth,
            &json!({"type": "purchase", "warehouseId": raw_wh,
                "lines": [{"skuId": ply["id"], "qty": 100, "unitPriceCents": 5000},
                          {"skuId": edge["id"], "qty": 500, "unitPriceCents": 200}]}),
        )
        .unwrap();
    let po_id = po["id"].as_str().unwrap();
    core.confirm_order(&auth, po_id).unwrap();
    core.receive_order(&auth, po_id, None).unwrap();
    // 铰链： no purchase price -> manual fallback cost 1.50, opening stock.
    core.update_sku(
        &auth,
        hinge["id"].as_str().unwrap(),
        &json!({"costCents": 150}),
    )
    .unwrap();
    core.adjust_stock(
        &auth,
        hinge["id"].as_str().unwrap(),
        &raw_wh,
        Qty::from_units(200.0),
        "opening stock",
    )
    .unwrap();
    core.set_config_profile(
        &auth,
        &json!({"region": "加拿大", "currency": "CAD", "business_type": "production"}),
    )
    .unwrap();
    let ids = json!({"cab": cab["id"], "ply": ply["id"], "edge": edge["id"],
        "hinge": hinge["id"]});
    (core, auth, raw_wh, fin_wh, ids)
}

#[test]
fn production_end_to_end_bom_work_order_costs_scrap_daily_close() {
    let (core, auth, raw_wh, fin_wh, ids) = setup();
    let (cab, ply, edge, hinge) = (
        ids["cab"].as_str().unwrap(),
        ids["ply"].as_str().unwrap(),
        ids["edge"].as_str().unwrap(),
        ids["hinge"].as_str().unwrap(),
    );

    // 1) BOM: 一只柜体用夹板 0.8 张、封边条 12 米、铰链 2 个.
    let bom = propose(
        &core,
        &auth,
        "set_bom",
        json!({"finishedSkuCode": "CAB-01", "lines": [
            {"materialSkuCode": "PLY-18", "qtyPerUnit": 0.8},
            {"materialSkuCode": "EDGE-1", "qtyPerUnit": 12},
            {"materialSkuCode": "HINGE-2", "qtyPerUnit": 2}]}),
    );
    assert_eq!(bom["lines"].as_array().unwrap().len(), 3);

    // 2) Work order for 20 cabinets: the proposal payload itself carries
    //    the BOM required list （夹板 16 张 / 封边条 240 米 / 铰链 40 个）.
    let p = core
        .create_proposal(
            &auth,
            "create_work_order",
            &json!({"finishedSkuCode": "CAB-01", "qty": 20,
                    "materialWarehouseId": raw_wh, "finishedWarehouseId": fin_wh}),
            None,
        )
        .unwrap();
    let req = p["payload"]["requiredLines"].as_array().unwrap().clone();
    let req_of = |code: &str| {
        req.iter().find(|l| l["materialSkuCode"] == code).unwrap()["requiredQty"]
            .as_f64()
            .unwrap()
    };
    assert_eq!(req_of("PLY-18"), 16.0);
    assert_eq!(req_of("EDGE-1"), 240.0);
    assert_eq!(req_of("HINGE-2"), 40.0);
    // Not confirmed yet: no work order, no stock movement.
    assert!(core.list_work_orders(&auth, None).unwrap().is_empty());
    let wo = core
        .decide_proposal(&auth, p["id"].as_str().unwrap(), true)
        .unwrap()["result"]
        .clone();
    let wo_id = wo["id"].as_str().unwrap().to_string();
    assert!(wo["workOrderNo"].as_str().unwrap().starts_with("WO-"));
    assert_eq!(wo["status"], "draft");
    assert_eq!(stock_of(&core, &auth, ply, &raw_wh), 100.0);

    // 3) Costs: 人工 800 块，电费杂费 200 块 (draft -> open).
    let wo = propose(
        &core,
        &auth,
        "set_work_order_costs",
        json!({"workOrderId": wo_id, "laborCents": 80000, "overheadCents": 20000}),
    );
    assert_eq!(wo["status"], "open");
    assert_eq!(wo["laborCents"], 80000);

    // 4) Issue: 夹板 actually 17 sheets (1 over plan), the rest at plan.
    let issued = propose(
        &core,
        &auth,
        "issue_work_order",
        json!({"workOrderId": wo_id, "lines": [{"materialSkuCode": "PLY-18", "qty": 17}]}),
    );
    assert_eq!(issued["hasDifferences"], true);
    let diffs = issued["differences"].as_array().unwrap();
    assert_eq!(diffs.len(), 1);
    assert_eq!(diffs[0]["materialSkuCode"], "PLY-18");
    assert_eq!(diffs[0]["diffQty"], 1.0);
    assert_eq!(stock_of(&core, &auth, ply, &raw_wh), 83.0);
    assert_eq!(stock_of(&core, &auth, edge, &raw_wh), 260.0);
    assert_eq!(stock_of(&core, &auth, hinge, &raw_wh), 160.0);

    // 5) WIP: issued materials 17*5000 + 240*200 + 40*150 = 139000,
    //    plus labor 80000 + overhead 20000 = 239000.
    let wip = core.work_in_progress(&auth).unwrap();
    assert_eq!(wip["totalWipCents"], 239000);
    assert_eq!(wip["workOrders"][0]["issuedMaterialsCostCents"], 139000);

    // 6) Scrap: 这单废了两张板 -> 2 * 5000 = 10000 cents, stock deducted.
    let scrap = propose(
        &core,
        &auth,
        "record_scrap",
        json!({"skuCode": "PLY-18", "qty": 2, "reason": "生产破损",
                "workOrderId": wo_id}),
    );
    assert_eq!(scrap["costCents"], 10000);
    assert_eq!(stock_of(&core, &auth, ply, &raw_wh), 81.0);

    // 7) Complete 20: materials by ACTUAL issue = 139000, total 239000,
    //    unit cost 11950 written back as the finished SKU's cost basis.
    let done = propose(
        &core,
        &auth,
        "complete_work_order",
        json!({"workOrderId": wo_id, "completedQty": 20}),
    );
    assert_eq!(done["status"], "completed");
    assert_eq!(done["materialsCostCents"], 139000);
    assert_eq!(done["totalCostCents"], 239000);
    assert_eq!(done["unitCostCents"], 11950);
    assert_eq!(stock_of(&core, &auth, cab, &fin_wh), 20.0);
    let cost = core.sku_cost(&auth, cab).unwrap();
    assert_eq!(cost["unitCostCents"], 11950);
    assert!(cost["source"]
        .as_str()
        .unwrap()
        .starts_with("work_order:WO-"));
    assert_eq!(core.work_in_progress(&auth).unwrap()["totalWipCents"], 0);

    // 8) Sell 2 cabinets today; the daily close must carry the
    //    production segment (reconciled) and line_cost_cents on the sale.
    let so = core
        .create_order(
            &auth,
            &json!({"type": "sales", "warehouseId": fin_wh,
                    "lines": [{"skuId": cab, "qty": 2, "unitPriceCents": 30000}]}),
        )
        .unwrap();
    let so_id = so["id"].as_str().unwrap();
    core.confirm_order(&auth, so_id).unwrap();
    core.ship_order(&auth, so_id, None).unwrap();
    core.receive_order(&auth, so_id, None).unwrap();

    let close = core.build_daily_close(&auth, Some(&today())).unwrap();
    let payload = &close["payload"];
    let prod = &payload["production"];
    let comp = &prod["completed"][0];
    assert_eq!(comp["finished_sku_code"], "CAB-01");
    assert_eq!(comp["qty"], 20.0);
    assert_eq!(comp["materials_cost_cents"], 139000);
    assert_eq!(comp["labor_cents"], 80000);
    assert_eq!(comp["overhead_cents"], 20000);
    assert_eq!(comp["total_cost_cents"], 239000);
    assert_eq!(
        comp["materials_cost_cents"].as_i64().unwrap()
            + comp["labor_cents"].as_i64().unwrap()
            + comp["overhead_cents"].as_i64().unwrap(),
        comp["total_cost_cents"].as_i64().unwrap()
    );
    assert_eq!(prod["scrap"][0]["sku_code"], "PLY-18");
    assert_eq!(prod["scrap"][0]["cost_cents"], 10000);
    let lines = payload["orders"][0]["lines"].as_array().unwrap();
    let cab_line = lines.iter().find(|l| l["sku_code"] == "CAB-01").unwrap();
    assert_eq!(cab_line["line_cost_cents"], 23900); // 2 x 11950
}

#[test]
fn distribution_tenant_production_is_refused_and_close_shape_unchanged() {
    let core = Core::new(SqliteStore::open(":memory:").unwrap());
    let t = core.create_tenant("经销店", "Admin", None).unwrap();
    let auth = core.authenticate(t["apiKey"].as_str().unwrap()).unwrap();
    core.create_warehouse(&auth, "Main").unwrap();
    core.set_config_profile(&auth, &json!({"region": "加拿大", "currency": "CAD"}))
        .unwrap();
    assert_eq!(core.business_type(&auth).unwrap(), "distribution");

    // Explicit refusal, never a silent failure.
    let e = core
        .create_proposal(
            &auth,
            "set_bom",
            &json!({"finishedSkuCode": "X", "lines": []}),
            None,
        )
        .unwrap_err();
    assert_eq!(e.0, 403);
    assert!(e.1.contains("本店是经销型，未开通生产"), "got: {}", e.1);
    let e = core
        .create_proposal(
            &auth,
            "create_work_order",
            &json!({"finishedSkuCode": "X", "qty": 1}),
            None,
        )
        .unwrap_err();
    assert!(e.1.contains("本店是经销型，未开通生产"), "got: {}", e.1);

    // Daily close: no production key at all (pre-production shape).
    let close = core.build_daily_close(&auth, Some(&today())).unwrap();
    assert!(close["payload"].get("production").is_none());

    // business_type itself is validated on the profile.
    let e = core
        .set_config_profile(&auth, &json!({"business_type": "factory"}))
        .unwrap_err();
    assert_eq!(e.0, 400);
    // Switching to mixed opens production (empty-BOM error proves the
    // gate passed and domain validation ran instead).
    core.set_config_profile(&auth, &json!({"business_type": "mixed"}))
        .unwrap();
    let p = core.create_product(&auth, "柜体", None).unwrap();
    core.create_sku(&auth, p["id"].as_str().unwrap(), "CAB-01", &json!({}))
        .unwrap();
    let e = core
        .create_proposal(
            &auth,
            "create_work_order",
            &json!({"finishedSkuCode": "CAB-01", "qty": 1}),
            None,
        )
        .unwrap_err();
    assert!(e.1.contains("还没有配方"), "got: {}", e.1);
}

#[test]
fn work_order_cannot_complete_before_issue() {
    let (core, auth, raw_wh, fin_wh, _ids) = setup();
    propose(
        &core,
        &auth,
        "set_bom",
        json!({"finishedSkuCode": "CAB-01", "lines": [
            {"materialSkuCode": "PLY-18", "qtyPerUnit": 0.8}]}),
    );
    let wo = propose(
        &core,
        &auth,
        "create_work_order",
        json!({"finishedSkuCode": "CAB-01", "qty": 5,
                "materialWarehouseId": raw_wh, "finishedWarehouseId": fin_wh}),
    );
    let wo_id = wo["id"].as_str().unwrap();
    let e = core
        .create_proposal(
            &auth,
            "complete_work_order",
            &json!({"workOrderId": wo_id, "completedQty": 5}),
            None,
        )
        .unwrap_err();
    assert!(e.1.contains("先领料再完工"), "got: {}", e.1);
}
