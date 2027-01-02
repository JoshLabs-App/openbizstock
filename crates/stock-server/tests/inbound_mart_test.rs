#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! OpenBizMart inbound: receive the standard outbound slip （标准出单表）
//! as a completed sales order with direct on-hand deduction.
//! The fixture is a real slip produced by OpenBizMart's own
//! `toOutboundSlip` for its sample-store e2e order (maple-bridge:
//! FB-3005 x2, FB-3002 x1, FB-3001 x1, total 5054 CAD cents).
use serde_json::{json, Value};
use stock_app::core::{Auth, Core};
use stock_domain::types::Qty;
use stock_store_sqlite::SqliteStore;

const SLIP: &str = include_str!("fixtures/mart-slip-maple-bridge.json");

fn slip() -> Value {
    serde_json::from_str(SLIP).unwrap()
}

/// Tenant + warehouse + the three Mart SKUs with known opening stock:
/// FB-3005: 80 (mirrors the Mart seed), FB-3002: 10, FB-3001: 10.
fn setup() -> (Core<SqliteStore>, Auth, String) {
    let core = Core::new(SqliteStore::open(":memory:").unwrap());
    let t = core
        .create_tenant("Maple Bridge Market", "Admin", None)
        .unwrap();
    let auth = core.authenticate(t["apiKey"].as_str().unwrap()).unwrap();
    let wh = core.create_warehouse(&auth, "Main Warehouse").unwrap();
    let wh_id = wh["id"].as_str().unwrap().to_string();
    for (code, name, qty) in [
        ("FB-3005", "老干妈香辣脆油辣椒", 80.0),
        ("FB-3002", "五常大米 稻花香2号", 10.0),
        ("FB-3001", "金龙鱼黄金比例调和油", 10.0),
    ] {
        let product = core.create_product(&auth, name, None).unwrap();
        let sku = core
            .create_sku(&auth, product["id"].as_str().unwrap(), code, &json!({}))
            .unwrap();
        core.adjust_stock(
            &auth,
            sku["id"].as_str().unwrap(),
            &wh_id,
            Qty::from_units(qty),
            "opening stock",
        )
        .unwrap();
    }
    (core, auth, wh_id)
}

fn on_hand(core: &Core<SqliteStore>, auth: &Auth, code: &str) -> (f64, f64) {
    let sku = core.sku_by_code(auth, code).unwrap();
    let row = core
        .stock(auth, Some(sku["id"].as_str().unwrap()), None)
        .unwrap()
        .into_iter()
        .next()
        .unwrap();
    (
        row["on_hand"].as_f64().unwrap(),
        row["reserved"].as_f64().unwrap(),
    )
}

#[test]
fn receive_deducts_on_hand_and_completes_without_reservation() {
    let (core, auth, _wh) = setup();
    let order = core.receive_inbound_order(&auth, &slip()).unwrap();
    assert_eq!(order["duplicate"], json!(false));
    assert_eq!(order["type"], json!("sales"));
    assert_eq!(order["status"], json!("completed"));
    assert_eq!(order["external_ref"], json!("OBM-20261229-E2EMB1"));
    assert_eq!(order["lines"].as_array().unwrap().len(), 3);
    // 80 - 2 sold; no reservation is ever held for an inbound slip.
    assert_eq!(on_hand(&core, &auth, "FB-3005"), (78.0, 0.0));
    assert_eq!(on_hand(&core, &auth, "FB-3002"), (9.0, 0.0));
    assert_eq!(on_hand(&core, &auth, "FB-3001"), (9.0, 0.0));
    // Line prices come from the slip, in cents.
    let line = order["lines"]
        .as_array()
        .unwrap()
        .iter()
        .find(|l| l["sku_code"] == json!("FB-3005"))
        .unwrap()
        .clone();
    assert_eq!(line["unit_price"], json!(3.79));
    assert_eq!(line["qty"], json!(2.0));
}

#[test]
fn replay_is_idempotent_no_double_deduction() {
    let (core, auth, _wh) = setup();
    let first = core.receive_inbound_order(&auth, &slip()).unwrap();
    let second = core.receive_inbound_order(&auth, &slip()).unwrap();
    assert_eq!(second["duplicate"], json!(true));
    assert_eq!(second["id"], first["id"]);
    assert_eq!(on_hand(&core, &auth, "FB-3005"), (78.0, 0.0));
    let orders = core.list_orders(&auth, Some("sales"), None).unwrap();
    assert_eq!(orders.len(), 1);
}

#[test]
fn unknown_sku_rejects_whole_slip() {
    let (core, auth, _wh) = setup();
    let mut bad = slip();
    bad["items"][0]["sku"] = json!("FB-9999");
    let e = core.receive_inbound_order(&auth, &bad).unwrap_err();
    assert_eq!(e.0, 400);
    assert!(e.1.contains("FB-9999"), "{}", e.1);
    assert_eq!(on_hand(&core, &auth, "FB-3005"), (80.0, 0.0));
    assert!(core
        .list_orders(&auth, Some("sales"), None)
        .unwrap()
        .is_empty());
}

#[test]
fn tampered_amounts_and_unpaid_slips_are_rejected() {
    let (core, auth, _wh) = setup();
    let mut bad_total = slip();
    bad_total["amounts"]["total_cents"] = json!(5055);
    assert_eq!(
        core.receive_inbound_order(&auth, &bad_total).unwrap_err().0,
        400
    );
    let mut unpaid = slip();
    unpaid["payment"]["status"] = json!("pending");
    assert_eq!(
        core.receive_inbound_order(&auth, &unpaid).unwrap_err().0,
        400
    );
    assert_eq!(on_hand(&core, &auth, "FB-3005"), (80.0, 0.0));
}

#[test]
fn stock_levels_match_mart_pull_shape() {
    let (core, auth, _wh) = setup();
    core.receive_inbound_order(&auth, &slip()).unwrap();
    let levels = core.inbound_stock_levels(&auth).unwrap();
    let get = |code: &str| {
        levels
            .iter()
            .find(|r| r["sku"] == json!(code))
            .map(|r| r["qty"].as_f64().unwrap())
    };
    assert_eq!(get("FB-3005"), Some(78.0));
    assert_eq!(get("FB-3002"), Some(9.0));
    assert_eq!(get("FB-3001"), Some(9.0));
}
