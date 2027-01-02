#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
use serde_json::json;
use stock_app::core::{Auth, Core};
use stock_domain::types::{Money, Qty};
use stock_pack_cabinet as cabinet;
use stock_store_sqlite::SqliteStore;

fn setup() -> (Core<SqliteStore>, Auth, String, String) {
    let core = Core::new(SqliteStore::open(":memory:").unwrap());
    let t = core.create_tenant("Brand A", "Admin A", None).unwrap();
    let auth = core.authenticate(t["apiKey"].as_str().unwrap()).unwrap();
    let wh = core.create_warehouse(&auth, "Main").unwrap();
    let product = core.create_product(&auth, "Hinge", None).unwrap();
    let sku = core
        .create_sku(
            &auth,
            product["id"].as_str().unwrap(),
            "HINGE-1",
            &json!({"reorderPoint": 10}),
        )
        .unwrap();
    core.adjust_stock(
        &auth,
        sku["id"].as_str().unwrap(),
        wh["id"].as_str().unwrap(),
        Qty::from_units(100.0),
        "opening",
    )
    .unwrap();
    // setup() stands for an onboarded tenant: business proposals are
    // refused until a config profile exists (onboarding mutex).
    core.set_config_profile(&auth, &json!({"region": "加拿大"}))
        .unwrap();
    (
        core,
        auth,
        wh["id"].as_str().unwrap().into(),
        sku["id"].as_str().unwrap().into(),
    )
}

#[test]
fn ledger_append_only_and_rebuildable() {
    let (core, auth, wh, sku) = setup();
    assert_eq!(
        core.stock(&auth, Some(&sku), Some(&wh)).unwrap()[0]["on_hand"],
        100.0
    );
    use stock_app::core::Store;
    let sum = core
        .store
        .read(|db| {
            assert!(db
                .execute("UPDATE movements SET qty_milli=999000", [])
                .is_err());
            assert!(db.execute("DELETE FROM movements", []).is_err());
            let sum: i64 = db
                .query_row(
                    "SELECT COALESCE(SUM(qty_milli),0) FROM movements WHERE bucket='on_hand'",
                    [],
                    |r| r.get(0),
                )
                .unwrap();
            Ok(sum)
        })
        .unwrap();
    assert_eq!(sum, 100_000);
}

#[test]
fn reversal_corrects_by_appending() {
    let (core, auth, wh, sku) = setup();
    let adj = core
        .adjust_stock(&auth, &sku, &wh, Qty::from_units(-30.0), "damage")
        .unwrap();
    assert_eq!(
        core.stock(&auth, Some(&sku), Some(&wh)).unwrap()[0]["on_hand"],
        70.0
    );
    core.reverse_movement(&auth, adj["movementId"].as_str().unwrap(), "counted wrong")
        .unwrap();
    assert_eq!(
        core.stock(&auth, Some(&sku), Some(&wh)).unwrap()[0]["on_hand"],
        100.0
    );
}

#[test]
fn committable_formula() {
    let (core, auth, wh, sku) = setup();
    let partner = core
        .create_partner(&auth, "Dealer", &["dealer".into()], &json!({}))
        .unwrap();
    let sales = core
        .create_order(
            &auth,
            &json!({"type": "sales", "partnerId": partner["id"],
        "warehouseId": wh, "lines": [{"skuCode": "HINGE-1", "qty": 30}]}),
        )
        .unwrap();
    core.confirm_order(&auth, sales["id"].as_str().unwrap())
        .unwrap();
    let purchase = core
        .create_order(
            &auth,
            &json!({"type": "purchase", "warehouseId": wh,
        "lines": [{"skuCode": "HINGE-1", "qty": 50}]}),
        )
        .unwrap();
    core.confirm_order(&auth, purchase["id"].as_str().unwrap())
        .unwrap();
    let row = &core.stock(&auth, Some(&sku), Some(&wh)).unwrap()[0];
    assert_eq!(row["on_hand"], 100.0);
    assert_eq!(row["reserved"], 30.0);
    assert_eq!(row["in_transit"], 50.0);
    assert_eq!(row["available"], 70.0);
    assert_eq!(row["committable"], 120.0);
}

#[test]
fn idempotent_replay() {
    let (core, auth, wh, _sku) = setup();
    let input = json!({"type": "sales", "warehouseId": wh, "idempotencyKey": "k-1",
        "lines": [{"skuCode": "HINGE-1", "qty": 5}]});
    let a = core.create_order(&auth, &input).unwrap();
    let b = core.create_order(&auth, &input).unwrap();
    assert_eq!(a["id"], b["id"]);
    assert_eq!(core.list_orders(&auth, None, None).unwrap().len(), 1);
    let p1 = core
        .create_proposal(
            &auth,
            "adjust_stock",
            &json!({"skuId": "x", "warehouseId": wh, "delta": 1, "reason": "r"}),
            Some("p-1"),
        )
        .unwrap();
    let p2 = core
        .create_proposal(
            &auth,
            "adjust_stock",
            &json!({"skuId": "x", "warehouseId": wh, "delta": 1, "reason": "r"}),
            Some("p-1"),
        )
        .unwrap();
    assert_eq!(p1["id"], p2["id"]);
    assert_eq!(core.list_proposals(&auth, None).unwrap().len(), 1);
}

#[test]
fn proposal_books_only_after_confirm() {
    let (core, auth, wh, sku) = setup();
    let p = core
        .create_proposal(
            &auth,
            "adjust_stock",
            &json!({"skuId": sku, "warehouseId": wh, "delta": -40, "reason": "ai"}),
            None,
        )
        .unwrap();
    assert_eq!(
        core.stock(&auth, Some(&sku), Some(&wh)).unwrap()[0]["on_hand"],
        100.0
    );
    core.decide_proposal(&auth, p["id"].as_str().unwrap(), true)
        .unwrap();
    assert_eq!(
        core.stock(&auth, Some(&sku), Some(&wh)).unwrap()[0]["on_hand"],
        60.0
    );
    assert!(core
        .decide_proposal(&auth, p["id"].as_str().unwrap(), true)
        .is_err());
}

#[test]
fn update_sku_proposal_sets_reorder_point_only_after_confirm() {
    // Regression (2026-12-30 supermarket acceptance): "set my safety stock"
    // had no path at all — reorder point was creation-time only, so the chat
    // AI filed the request as a memo and nothing ever alerted. The update_sku
    // proposal books nothing until a human confirms, then alerts use it.
    let (core, auth, _wh, sku) = setup();
    assert_eq!(core.get_sku(&auth, &sku).unwrap()["reorder_milli"], 10000);
    let p = core
        .create_proposal(
            &auth,
            "update_sku",
            &json!({"skuId": sku, "reorderPoint": 130}),
            None,
        )
        .unwrap();
    assert_eq!(
        core.get_sku(&auth, &sku).unwrap()["reorder_milli"],
        10000,
        "unconfirmed proposal must not change the sku"
    );
    core.decide_proposal(&auth, p["id"].as_str().unwrap(), true)
        .unwrap();
    assert_eq!(core.get_sku(&auth, &sku).unwrap()["reorder_milli"], 130000);
    // Stock is 100, reorder point now 130 -> low_stock alert fires.
    let alerts = core.alerts(&auth, 90).unwrap();
    assert!(alerts
        .iter()
        .any(|a| a["type"] == "low_stock" && a["code"] == "HINGE-1"));
    // Direct REST-side update path shares the same inner function.
    let u = core
        .update_sku(&auth, &sku, &json!({"reorderPoint": 5}))
        .unwrap();
    assert_eq!(u["reorder_milli"], 5000);
}

#[test]
fn price_snapshot_pinned() {
    let (core, auth, wh, sku) = setup();
    let list = core.create_price_list(&auth, "List", "USD").unwrap();
    core.set_price(
        &auth,
        list["id"].as_str().unwrap(),
        &sku,
        Some(Money::from_dollars(10.0)),
        None,
        None,
    )
    .unwrap();
    let order = core
        .create_order(
            &auth,
            &json!({"type": "sales", "warehouseId": wh,
        "priceListId": list["id"], "lines": [{"skuCode": "HINGE-1", "qty": 2}]}),
        )
        .unwrap();
    core.set_price(
        &auth,
        list["id"].as_str().unwrap(),
        &sku,
        Some(Money::from_dollars(99.0)),
        None,
        None,
    )
    .unwrap();
    let after = core
        .get_order(&auth, order["id"].as_str().unwrap())
        .unwrap();
    assert_eq!(after["lines"][0]["unit_price"], 10.0);
    assert_eq!(after["lines"][0]["unit_price_cents"], 1000);
}

#[test]
fn cross_tenant_refused() {
    let (core, auth, wh, sku) = setup();
    let other = core.create_tenant("Brand B", "Admin B", None).unwrap();
    let auth_b = core
        .authenticate(other["apiKey"].as_str().unwrap())
        .unwrap();
    assert!(core.get_sku(&auth_b, &sku).is_err());
    assert!(core.get_warehouse(&auth_b, &wh).is_err());
    assert_eq!(core.stock(&auth_b, None, None).unwrap().len(), 0);
    let order = core
        .create_order(
            &auth,
            &json!({"type": "sales", "warehouseId": wh,
        "lines": [{"skuCode": "HINGE-1", "qty": 1}]}),
        )
        .unwrap();
    assert!(core
        .get_order(&auth_b, order["id"].as_str().unwrap())
        .is_err());
    assert!(core
        .confirm_order(&auth_b, order["id"].as_str().unwrap())
        .is_err());
}

#[test]
fn double_confirm_rejected_reservation_once() {
    let (core, auth, wh, sku) = setup();
    let order = core
        .create_order(
            &auth,
            &json!({"type": "sales", "warehouseId": wh,
        "lines": [{"skuCode": "HINGE-1", "qty": 10}]}),
        )
        .unwrap();
    core.confirm_order(&auth, order["id"].as_str().unwrap())
        .unwrap();
    assert!(core
        .confirm_order(&auth, order["id"].as_str().unwrap())
        .is_err());
    assert_eq!(
        core.stock(&auth, Some(&sku), Some(&wh)).unwrap()[0]["reserved"],
        10.0
    );
}

#[test]
fn cancel_reverses_reservation() {
    let (core, auth, wh, sku) = setup();
    let order = core
        .create_order(
            &auth,
            &json!({"type": "sales", "warehouseId": wh,
        "lines": [{"skuCode": "HINGE-1", "qty": 25}]}),
        )
        .unwrap();
    core.confirm_order(&auth, order["id"].as_str().unwrap())
        .unwrap();
    core.cancel_order(&auth, order["id"].as_str().unwrap(), "changed mind")
        .unwrap();
    let row = &core.stock(&auth, Some(&sku), Some(&wh)).unwrap()[0];
    assert_eq!(row["reserved"], 0.0);
    assert_eq!(row["on_hand"], 100.0);
}

#[test]
fn unit_conversion() {
    let (core, auth, wh, _sku) = setup();
    core.set_unit_conversion(&auth, "box", "pcs", 20.0, None)
        .unwrap();
    let order = core
        .create_order(
            &auth,
            &json!({"type": "sales", "warehouseId": wh,
        "lines": [{"skuCode": "HINGE-1", "qty": 2, "unit": "box"}]}),
        )
        .unwrap();
    assert_eq!(order["lines"][0]["qty"], 40.0);
}

#[test]
fn cabinet_loop() {
    let core = Core::new(SqliteStore::open(":memory:").unwrap());
    let t = core.create_tenant("Cabinet Brand", "Admin", None).unwrap();
    let auth = core.authenticate(t["apiKey"].as_str().unwrap()).unwrap();
    let wh = core.create_warehouse(&auth, "Main").unwrap();
    for (pname, code, qty) in [("Base Box", "BOX-30", 10.0), ("Hinge", "HINGE-SC", 100.0)] {
        let p = core.create_product(&auth, pname, None).unwrap();
        core.create_sku(&auth, p["id"].as_str().unwrap(), code, &json!({}))
            .unwrap();
        let sku = core.sku_by_code(&auth, code).unwrap();
        core.adjust_stock(
            &auth,
            sku["id"].as_str().unwrap(),
            wh["id"].as_str().unwrap(),
            Qty::from_units(qty),
            "opening",
        )
        .unwrap();
    }
    let dealer = core
        .create_partner(
            &auth,
            "Dealer Co",
            &["dealer".into(), "customer".into()],
            &json!({}),
        )
        .unwrap();
    let list = core.create_price_list(&auth, "Dealer List", "USD").unwrap();
    let box_sku = core.sku_by_code(&auth, "BOX-30").unwrap();
    core.set_price(
        &auth,
        list["id"].as_str().unwrap(),
        box_sku["id"].as_str().unwrap(),
        Some(Money::from_dollars(200.0)),
        None,
        None,
    )
    .unwrap();
    core.set_price(
        &auth,
        list["id"].as_str().unwrap(),
        box_sku["id"].as_str().unwrap(),
        None,
        dealer["id"].as_str(),
        Some(0.6),
    )
    .unwrap();

    let order = cabinet::cabinet_order_draft(
        &core,
        &auth,
        &json!({
            "partnerId": dealer["id"], "warehouseId": wh["id"], "priceListId": list["id"],
            "externalRef": "design-1", "idempotencyKey": "cab-1",
            "cabinets": [{"attrs": {"doorStyle": "shaker", "finish": "white",
                                    "widthMm": 762, "heightMm": 876, "depthMm": 610},
                          "qty": 2, "unitPrice": 450,
                          "breakdown": [{"skuCode": "BOX-30", "qty": 1},
                                        {"skuCode": "HINGE-SC", "qty": 4}]}],
        }),
    )
    .unwrap();
    let lines = order["lines"].as_array().unwrap();
    assert_eq!(lines.len(), 3);
    let box_line = lines.iter().find(|l| l["sku_code"] == "BOX-30").unwrap();
    assert_eq!(box_line["qty"], 2.0);
    assert_eq!(box_line["unit_price"], 120.0);

    core.confirm_order(&auth, order["id"].as_str().unwrap())
        .unwrap();
    let rows = cabinet::committable_for(&core, &auth, Some(&["BOX-30".into(), "HINGE-SC".into()]))
        .unwrap();
    assert_eq!(
        rows.iter().find(|r| r["skuCode"] == "BOX-30").unwrap()["committable"],
        8.0
    );
    assert_eq!(
        rows.iter().find(|r| r["skuCode"] == "HINGE-SC").unwrap()["committable"],
        92.0
    );

    core.ship_order(&auth, order["id"].as_str().unwrap(), None)
        .unwrap();
    let rows = cabinet::committable_for(&core, &auth, Some(&["BOX-30".into()])).unwrap();
    assert_eq!(rows[0]["onHand"], 8.0);
    assert_eq!(rows[0]["reserved"], 0.0);
    assert_eq!(rows[0]["committable"], 8.0);
    assert!(rows[0]["updatedAt"].is_string());
}

#[test]
fn cabinet_pack_validation() {
    let (core, auth, wh, _sku) = setup();
    let dealer = core
        .create_partner(&auth, "D", &["dealer".into()], &json!({}))
        .unwrap();
    let bad_style = cabinet::cabinet_order_draft(
        &core,
        &auth,
        &json!({
        "partnerId": dealer["id"], "warehouseId": wh,
        "cabinets": [{"attrs": {"doorStyle": "nope", "finish": "white",
                                "widthMm": 700, "heightMm": 800, "depthMm": 600},
                      "qty": 1, "breakdown": [{"skuCode": "HINGE-1", "qty": 2}]}]}),
    );
    assert!(bad_style.unwrap_err().1.contains("doorStyle"));
    let bad_dim = cabinet::cabinet_order_draft(
        &core,
        &auth,
        &json!({
        "partnerId": dealer["id"], "warehouseId": wh,
        "cabinets": [{"attrs": {"doorStyle": "shaker", "finish": "white",
                                "widthMm": 50, "heightMm": 800, "depthMm": 600},
                      "qty": 1, "breakdown": [{"skuCode": "HINGE-1", "qty": 2}]}]}),
    );
    assert!(bad_dim.unwrap_err().1.contains("widthMm"));
}

#[test]
fn ai_memory_lives_in_tenant_archive_and_exports() {
    let (core, auth, _wh, _sku) = setup();
    core.upsert_ai_memory(&auth, "preference", "提醒方式", "低库存提前提醒", "user")
        .unwrap();
    // upsert same subject updates, never duplicates
    core.upsert_ai_memory(&auth, "preference", "提醒方式", "每日汇总提醒", "user")
        .unwrap();
    core.upsert_ai_memory(
        &auth,
        "context",
        "last_topic",
        "上次处理：新建客户老王",
        "ai",
    )
    .unwrap();
    let mems = core.ai_memories(&auth).unwrap();
    assert_eq!(mems.len(), 2);
    assert!(mems.iter().any(|m| m["content"] == "每日汇总提醒"));
    // briefing reads real data + last context, invents nothing
    let b = core.ai_briefing(&auth).unwrap();
    assert_eq!(b["memoryCount"], 2);
    assert_eq!(b["lastContext"], "上次处理：新建客户老王");
    assert!(b["greeting"].as_str().unwrap().contains("今日"));
    // export/sync package carries the archive memory
    let exp = core.export_all(&auth).unwrap();
    assert_eq!(exp["aiMemories"].as_array().unwrap().len(), 2);
    // another tenant sees none of it
    let t2 = core.create_tenant("Brand B", "Admin B", None).unwrap();
    let auth2 = core.authenticate(t2["apiKey"].as_str().unwrap()).unwrap();
    assert_eq!(core.ai_memories(&auth2).unwrap().len(), 0);
    // import restores into the other archive; delete works and is scoped
    let items = exp["aiMemories"].as_array().unwrap().clone();
    assert_eq!(
        core.import_ai_memories(&auth2, &items).unwrap()["imported"],
        2
    );
    let id = core.ai_memories(&auth).unwrap()[0]["id"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(core.delete_ai_memory(&auth2, &id).is_err());
    core.delete_ai_memory(&auth, &id).unwrap();
    assert_eq!(core.ai_memories(&auth).unwrap().len(), 1);
}

// Onboarding mutex (regression for the class of bug where an onboarding
// answer is captured by the AI command channel and turned into a business
// posting): while a tenant has no config profile, every business proposal
// type must be refused at the core — for the UI, the built-in AI and MCP
// alike, since all go through create_proposal. After onboarding completes
// (profile confirmed), proposals work again.
#[test]
fn business_proposals_closed_until_onboarding_done() {
    let core = Core::new(SqliteStore::open(":memory:").unwrap());
    let t = core.create_tenant("New Co", "Boss", None).unwrap();
    let auth = core.authenticate(t["apiKey"].as_str().unwrap()).unwrap();
    for ptype in [
        "create_order",
        "adjust_stock",
        "update_sku",
        "create_partner",
        "create_item",
        "record_payment",
        "sync_books",
    ] {
        let r = core.create_proposal(&auth, ptype, &json!({"note": "2个"}), None);
        assert!(r.is_err(), "{ptype} must be refused before onboarding");
    }
    assert_eq!(
        core.list_proposals(&auth, Some("pending")).unwrap().len(),
        0
    );
    // Onboarding completes: config profile confirmed.
    core.set_config_profile(&auth, &json!({"region": "新加坡"}))
        .unwrap();
    let p = core
        .create_proposal(&auth, "create_partner", &json!({"name": "老王"}), None)
        .unwrap();
    assert_eq!(p["status"], json!("pending"));
}

// HR sync import (Books -> Stock): first import creates every active row,
// a repeat import is a no-op (tenant + name idempotency), inactive rows are
// skipped separately, and the stored role is stockRole, then role, then
// the "member" default.
#[test]
fn hr_sync_import_users_idempotent() {
    let (core, auth, ..) = setup();
    let export = vec![
        json!({"name": "陈小妹", "role": "收银员", "stockRole": "cashier",
               "email": null, "phone": "416-555-0101", "active": true}),
        json!({"name": "李大强", "role": "店长", "stockRole": "manager",
               "email": "manager@example.com", "phone": null, "active": true}),
        json!({"name": "王小仓", "role": "仓库管理员", "active": true}),
        json!({"name": "赵离职", "role": "收银员", "stockRole": "cashier", "active": false}),
    ];
    let first = core.import_users(&auth, export.clone()).unwrap();
    assert_eq!(first["created"], json!(3));
    assert_eq!(first["skipped"], json!(0));
    assert_eq!(first["skippedInactive"], json!(1));
    let users = first["users"].as_array().unwrap();
    // Tenant admin (from setup) plus the three imported accounts.
    assert_eq!(users.len(), 4);
    let role_of = |name: &str| {
        users
            .iter()
            .find(|u| u["name"] == json!(name))
            .map(|u| u["role"].as_str().unwrap().to_string())
    };
    assert_eq!(role_of("陈小妹").as_deref(), Some("cashier"));
    assert_eq!(role_of("李大强").as_deref(), Some("manager"));
    // No stockRole: the Books job title in `role` is stored as-is.
    assert_eq!(role_of("王小仓").as_deref(), Some("仓库管理员"));
    assert_eq!(role_of("赵离职"), None);
    let chen = users.iter().find(|u| u["name"] == json!("陈小妹")).unwrap();
    assert_eq!(chen["email"], json!(null));

    // Repeat import: everything already exists or is inactive, nothing new.
    let second = core.import_users(&auth, export).unwrap();
    assert_eq!(second["created"], json!(0));
    assert_eq!(second["skipped"], json!(3));
    assert_eq!(second["skippedInactive"], json!(1));
    assert_eq!(core.list_users(&auth).unwrap().len(), 4);

    // The import itself is audited.
    let log = core.audit_log(&auth, 50).unwrap();
    assert!(log.iter().any(|a| a["action"] == json!("user.import")));
}

#[test]
fn hr_sync_import_role_defaults_to_member() {
    let (core, auth, ..) = setup();
    let r = core
        .import_users(&auth, vec![json!({"name": "无岗员工"})])
        .unwrap();
    assert_eq!(r["created"], json!(1));
    let u = r["users"]
        .as_array()
        .unwrap()
        .iter()
        .find(|u| u["name"] == json!("无岗员工"))
        .unwrap()
        .clone();
    assert_eq!(u["role"], json!("member"));
}
