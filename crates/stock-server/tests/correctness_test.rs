#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Grok v0.1 correctness minimum (13 items): the cases not already in
//! core_test.rs. Ledger rebuild property, atomicity, idempotency
//! conflict, concurrency, state machine, reservation lifecycle incl.
//! partial ship, money/qty overflow, proposal expiry/hash/version,
//! permission scopes, backup/restore.
use serde_json::json;
use stock_app::core::{Auth, Core, Store};
use stock_domain::types::{Money, Qty};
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

fn on_hand(core: &Core<SqliteStore>, auth: &Auth, wh: &str, sku: &str) -> f64 {
    core.stock(auth, Some(sku), Some(wh)).unwrap()[0]["on_hand"]
        .as_f64()
        .unwrap()
}
fn reserved(core: &Core<SqliteStore>, auth: &Auth, wh: &str, sku: &str) -> f64 {
    core.stock(auth, Some(sku), Some(wh)).unwrap()[0]["reserved"]
        .as_f64()
        .unwrap()
}

// (1) ledger rebuild property: deterministic pseudo-random adjustments,
// projection always equals ledger sum.
#[test]
fn ledger_rebuild_property() {
    let (core, auth, wh, sku) = setup();
    let mut state: u64 = 0x2545F491;
    let mut expected_milli: i64 = 100_000;
    for _ in 0..200 {
        state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
        let delta = ((state >> 33) % 41) as i64 - 20; // -20..=20 units
        core.adjust_stock(&auth, &sku, &wh, Qty(delta * 1000), "prop")
            .unwrap();
        expected_milli += delta * 1000;
    }
    let ledger_sum = core
        .store
        .read(|db| {
            let s: i64 = db.query_row(
                "SELECT COALESCE(SUM(qty_milli),0) FROM movements WHERE bucket='on_hand'",
                [],
                |r| r.get(0),
            )?;
            Ok(s)
        })
        .unwrap();
    assert_eq!(ledger_sum, expected_milli);
    assert_eq!(
        on_hand(&core, &auth, &wh, &sku),
        expected_milli as f64 / 1000.0
    );
}

// (2) double reversal rejected.
#[test]
fn double_reversal_rejected() {
    let (core, auth, wh, sku) = setup();
    let adj = core
        .adjust_stock(&auth, &sku, &wh, Qty::from_units(-5.0), "damage")
        .unwrap();
    let mid = adj["movementId"].as_str().unwrap();
    core.reverse_movement(&auth, mid, "undo").unwrap();
    assert!(core.reverse_movement(&auth, mid, "undo again").is_err());
    assert_eq!(on_hand(&core, &auth, &wh, &sku), 100.0);
}

// (3) atomicity: confirming an order whose second line exceeds stock
// rolls back the first line's reservation too.
#[test]
fn atomicity_rollback_on_failure() {
    let (core, auth, wh, sku) = setup();
    let product = core.create_product(&auth, "Screw", None).unwrap();
    let sku2 = core
        .create_sku(
            &auth,
            product["id"].as_str().unwrap(),
            "SCREW-1",
            &json!({}),
        )
        .unwrap();
    core.adjust_stock(
        &auth,
        sku2["id"].as_str().unwrap(),
        &wh,
        Qty::from_units(3.0),
        "opening",
    )
    .unwrap();
    let order = core
        .create_order(
            &auth,
            &json!({"type": "sales", "warehouseId": wh,
        "lines": [{"skuCode": "HINGE-1", "qty": 10}, {"skuCode": "SCREW-1", "qty": 50}]}),
        )
        .unwrap();
    assert!(core
        .confirm_order(&auth, order["id"].as_str().unwrap())
        .is_err());
    assert_eq!(reserved(&core, &auth, &wh, &sku), 0.0);
    assert_eq!(
        core.get_order(&auth, order["id"].as_str().unwrap())
            .unwrap()["status"],
        "draft"
    );
}

// (4) idempotency: same key, different content conflicts.
#[test]
fn idempotency_conflict() {
    let (core, auth, wh, _sku) = setup();
    core.create_order(
        &auth,
        &json!({"type": "sales", "warehouseId": wh,
        "idempotencyKey": "dup-1", "lines": [{"skuCode": "HINGE-1", "qty": 1}]}),
    )
    .unwrap();
    let conflict = core.create_order(
        &auth,
        &json!({"type": "purchase", "warehouseId": wh,
        "idempotencyKey": "dup-1", "lines": [{"skuCode": "HINGE-1", "qty": 1}]}),
    );
    assert_eq!(conflict.unwrap_err().0, 409);
    core.create_proposal(
        &auth,
        "adjust_stock",
        &json!({"skuId": "x", "warehouseId": wh, "delta": 1, "reason": "r"}),
        Some("dup-2"),
    )
    .unwrap();
    let conflict = core.create_proposal(
        &auth,
        "adjust_stock",
        &json!({"skuId": "x", "warehouseId": wh, "delta": 2, "reason": "r"}),
        Some("dup-2"),
    );
    assert_eq!(conflict.unwrap_err().0, 409);
}

// (5) concurrency: parallel confirms never reserve more than available.
#[test]
fn concurrency_never_over_reserves() {
    let (core, auth, wh, sku) = setup();
    let mut order_ids = Vec::new();
    for _ in 0..10 {
        let o = core
            .create_order(
                &auth,
                &json!({"type": "sales", "warehouseId": wh,
            "lines": [{"skuCode": "HINGE-1", "qty": 20}]}),
            )
            .unwrap();
        order_ids.push(o["id"].as_str().unwrap().to_string());
    }
    let handles: Vec<_> = order_ids
        .into_iter()
        .map(|oid| {
            let core = core.clone();
            let auth = auth.clone();
            std::thread::spawn(move || core.confirm_order(&auth, &oid).is_ok())
        })
        .collect();
    let ok_count = handles
        .into_iter()
        .map(|h| h.join().unwrap())
        .filter(|b| *b)
        .count();
    assert_eq!(ok_count, 5); // 100 on hand / 20 each
    assert_eq!(reserved(&core, &auth, &wh, &sku), 100.0);
}

// (6) state machine: illegal transitions rejected.
#[test]
fn state_machine_illegal_transitions() {
    let (core, auth, wh, _sku) = setup();
    let order = core
        .create_order(
            &auth,
            &json!({"type": "sales", "warehouseId": wh,
        "lines": [{"skuCode": "HINGE-1", "qty": 5}]}),
        )
        .unwrap();
    let oid = order["id"].as_str().unwrap();
    assert!(core.ship_order(&auth, oid, None).is_err(), "ship draft");
    assert!(
        core.receive_order(&auth, oid, None).is_err(),
        "receive sales draft"
    );
    core.confirm_order(&auth, oid).unwrap();
    assert!(core.confirm_order(&auth, oid).is_err(), "confirm twice");
    assert!(
        core.receive_order(&auth, oid, None).is_err(),
        "receive sales"
    );
    core.ship_order(&auth, oid, None).unwrap();
    assert!(core.ship_order(&auth, oid, None).is_err(), "ship twice");
    assert!(
        core.cancel_order(&auth, oid, "too late").is_err(),
        "cancel shipped"
    );
    let cancelled = core
        .create_order(
            &auth,
            &json!({"type": "sales", "warehouseId": wh,
        "lines": [{"skuCode": "HINGE-1", "qty": 1}]}),
        )
        .unwrap();
    let cid = cancelled["id"].as_str().unwrap();
    core.cancel_order(&auth, cid, "no").unwrap();
    assert!(core.confirm_order(&auth, cid).is_err(), "confirm cancelled");
    assert!(
        core.cancel_order(&auth, cid, "again").is_err(),
        "cancel twice"
    );
}

// (7) reservation lifecycle with partial ship conserves quantity.
#[test]
fn reservation_lifecycle_partial_ship() {
    let (core, auth, wh, sku) = setup();
    let order = core
        .create_order(
            &auth,
            &json!({"type": "sales", "warehouseId": wh,
        "lines": [{"skuCode": "HINGE-1", "qty": 40}]}),
        )
        .unwrap();
    let oid = order["id"].as_str().unwrap();
    core.confirm_order(&auth, oid).unwrap();
    assert_eq!(reserved(&core, &auth, &wh, &sku), 40.0);
    let line_id = order["lines"][0]["id"].as_str().unwrap().to_string();
    core.ship_order(&auth, oid, Some(&json!({line_id.clone(): 15})))
        .unwrap();
    assert_eq!(on_hand(&core, &auth, &wh, &sku), 85.0);
    assert_eq!(reserved(&core, &auth, &wh, &sku), 25.0);
    core.ship_order(&auth, oid, Some(&json!({line_id: 25})))
        .unwrap();
    assert_eq!(on_hand(&core, &auth, &wh, &sku), 60.0);
    assert_eq!(reserved(&core, &auth, &wh, &sku), 0.0);
    assert_eq!(core.get_order(&auth, oid).unwrap()["status"], "shipped");
}

// (8) money/qty checked arithmetic: overflow errors, rounding fixed.
#[test]
fn money_qty_checked_arithmetic() {
    assert_eq!(Money::from_dollars(1.01).0, 101);
    assert_eq!(Money(100).checked_add(Money(250)), Some(Money(350)));
    assert_eq!(Money(i64::MAX).checked_add(Money(1)), None);
    assert_eq!(Money(i64::MIN).checked_sub(Money(1)), None);
    assert_eq!(Qty(i64::MAX).checked_add(Qty(1)), None);
    assert_eq!(Qty::from_units(1.5).0, 1500);
    assert_eq!(
        Money(1000).checked_mul_qty(Qty::from_units(2.5)),
        Some(Money(2500))
    );
    assert_eq!(Money(i64::MAX).checked_mul_qty(Qty::from_units(2.0)), None);
}

// (10) proposal expiry / tampered content / stale data version rejected.
#[test]
fn proposal_expiry_hash_and_version() {
    let (core, auth, wh, sku) = setup();
    // stale version: stock moves after proposal
    let p = core
        .create_proposal(
            &auth,
            "adjust_stock",
            &json!({"skuId": sku, "warehouseId": wh, "delta": -1, "reason": "ai"}),
            None,
        )
        .unwrap();
    core.adjust_stock(&auth, &sku, &wh, Qty::from_units(1.0), "meanwhile")
        .unwrap();
    assert_eq!(
        core.decide_proposal(&auth, p["id"].as_str().unwrap(), true)
            .unwrap_err()
            .0,
        409
    );
    // tampered payload (simulate direct DB edit bypassing API)
    let p2 = core
        .create_proposal(
            &auth,
            "adjust_stock",
            &json!({"skuId": sku, "warehouseId": wh, "delta": -1, "reason": "ai"}),
            None,
        )
        .unwrap();
    core.store
        .write(|db| {
            db.execute(
                "UPDATE proposals SET payload=? WHERE id=?",
                rusqlite::params![
                    json!({"skuId": sku, "warehouseId": wh, "delta": -99, "reason": "x"})
                        .to_string(),
                    p2["id"].as_str().unwrap()
                ],
            )?;
            Ok(())
        })
        .unwrap();
    assert_eq!(
        core.decide_proposal(&auth, p2["id"].as_str().unwrap(), true)
            .unwrap_err()
            .0,
        409
    );
    // expired
    let p3 = core
        .create_proposal(
            &auth,
            "adjust_stock",
            &json!({"skuId": sku, "warehouseId": wh, "delta": -1, "reason": "ai"}),
            None,
        )
        .unwrap();
    core.store
        .write(|db| {
            db.execute(
                "UPDATE proposals SET expires_at='2000-01-01T00:00:00Z' WHERE id=?",
                rusqlite::params![p3["id"].as_str().unwrap()],
            )?;
            Ok(())
        })
        .unwrap();
    assert_eq!(
        core.decide_proposal(&auth, p3["id"].as_str().unwrap(), true)
            .unwrap_err()
            .0,
        409
    );
    assert_eq!(on_hand(&core, &auth, &wh, &sku), 101.0);
}

// (11) permission scopes: read/propose keys cannot book directly.
#[test]
fn permission_scopes_enforced() {
    use stock_domain::types::Scope;
    let (core, auth, wh, sku) = setup();
    let ai_key = core
        .create_api_key(&auth, "ai", &[Scope::Read, Scope::Propose])
        .unwrap();
    let ai = core
        .authenticate(ai_key["apiKey"].as_str().unwrap())
        .unwrap();
    assert!(ai.can_propose());
    assert!(!ai.can_confirm());
    // server layer enforces scope on REST; core exposes the check used there
    let p = core
        .create_proposal(
            &ai,
            "adjust_stock",
            &json!({"skuId": sku, "warehouseId": wh, "delta": -1, "reason": "ai"}),
            None,
        )
        .unwrap();
    assert_eq!(on_hand(&core, &auth, &wh, &sku), 100.0);
    core.decide_proposal(&auth, p["id"].as_str().unwrap(), true)
        .unwrap();
    assert_eq!(on_hand(&core, &auth, &wh, &sku), 99.0);
    // revoked key stops working
    let keys = core.list_api_keys(&auth).unwrap();
    let ai_id = keys.iter().find(|k| k["name"] == "ai").unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    core.revoke_api_key(&auth, &ai_id).unwrap();
    assert!(core
        .authenticate(ai_key["apiKey"].as_str().unwrap())
        .is_err());
}

// (13) backup + restore integrity via VACUUM INTO.
#[test]
fn backup_restore_integrity() {
    let dir = std::env::temp_dir().join(format!("obs-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let db_path = dir.join("live.db");
    let backup_path = dir.join("backup.db");
    let _ = std::fs::remove_file(&db_path);
    let _ = std::fs::remove_file(&backup_path);
    let (tenant_key, wh_id, sku_id) = {
        let core = Core::new(SqliteStore::open(db_path.to_str().unwrap()).unwrap());
        let t = core.create_tenant("Brand A", "Admin A", None).unwrap();
        let auth = core.authenticate(t["apiKey"].as_str().unwrap()).unwrap();
        let wh = core.create_warehouse(&auth, "Main").unwrap();
        let product = core.create_product(&auth, "Hinge", None).unwrap();
        let sku = core
            .create_sku(
                &auth,
                product["id"].as_str().unwrap(),
                "HINGE-1",
                &json!({}),
            )
            .unwrap();
        core.adjust_stock(
            &auth,
            sku["id"].as_str().unwrap(),
            wh["id"].as_str().unwrap(),
            Qty::from_units(42.0),
            "opening",
        )
        .unwrap();
        core.store.backup_to(backup_path.to_str().unwrap()).unwrap();
        (
            t["apiKey"].as_str().unwrap().to_string(),
            wh["id"].as_str().unwrap().to_string(),
            sku["id"].as_str().unwrap().to_string(),
        )
    };
    let restored = Core::new(SqliteStore::open(backup_path.to_str().unwrap()).unwrap());
    let auth = restored.authenticate(&tenant_key).unwrap();
    assert_eq!(on_hand(&restored, &auth, &wh_id, &sku_id), 42.0);
    let integrity = restored
        .store
        .read(|db| {
            let s: String = db.query_row("PRAGMA integrity_check", [], |r| r.get(0))?;
            Ok(s)
        })
        .unwrap();
    assert_eq!(integrity, "ok");
    let _ = std::fs::remove_dir_all(&dir);
}

// Payments, receivables, reminders, books-sync proposal, AI proposal types.
#[test]
fn payments_receivables_reminders_books() {
    let (core, auth, wh, sku) = setup();
    let partner = core
        .create_partner(&auth, "客户甲", &["customer".into()], &json!({}))
        .unwrap();
    let order = core
        .create_order(
            &auth,
            &json!({"type":"sales","partnerId":partner["id"],
        "warehouseId":wh,"lines":[{"skuId":sku,"qty":4,"unitPrice":50}]}),
        )
        .unwrap();
    assert_eq!(order["total"], json!(200.0));
    core.confirm_order(&auth, order["id"].as_str().unwrap())
        .unwrap();
    // reminder: ship first
    let rem = core.reminders(&auth).unwrap();
    assert_eq!(rem[0]["kind"], json!("ship"));
    core.ship_order(&auth, order["id"].as_str().unwrap(), None)
        .unwrap();
    // partial payment, overpay rejected
    let pay = core
        .record_payment(
            &auth,
            &json!({"orderId":order["id"],"amount":120,"method":"现金"}),
        )
        .unwrap();
    assert_eq!(pay["order"]["due"], json!(80.0));
    assert!(core
        .record_payment(&auth, &json!({"orderId":order["id"],"amount":100}))
        .is_err());
    let rec = core.receivables(&auth).unwrap();
    assert_eq!(rec[0]["partner_name"], json!("客户甲"));
    assert_eq!(rec[0]["due"], json!(80.0));
    let rem = core.reminders(&auth).unwrap();
    assert!(rem.iter().any(|r| r["kind"] == json!("collect")));
    // books link: payment creates sync proposal, approve marks synced
    core.set_books_link(&auth, true, None).unwrap();
    let pay2 = core
        .record_payment(
            &auth,
            &json!({"orderId":order["id"],"amount":80,"method":"转账"}),
        )
        .unwrap();
    assert_eq!(pay2["syncStatus"], json!("pending_sync"));
    let pid = pay2["syncProposalId"].as_str().unwrap().to_string();
    core.decide_proposal(&auth, &pid, true).unwrap();
    assert_eq!(core.books_status(&auth).unwrap()["synced"], json!(1));
    assert_eq!(core.receivables(&auth).unwrap().len(), 0);
    // AI proposal types: create partner + item only after approval
    let p1 = core
        .create_proposal(
            &auth,
            "create_partner",
            &json!({"name":"供应商乙","roles":["supplier"]}),
            None,
        )
        .unwrap();
    assert_eq!(
        core.list_partners(&auth, Some("supplier")).unwrap().len(),
        0
    );
    core.decide_proposal(&auth, p1["id"].as_str().unwrap(), true)
        .unwrap();
    assert_eq!(
        core.list_partners(&auth, Some("supplier")).unwrap().len(),
        1
    );
    let p2 = core
        .create_proposal(
            &auth,
            "create_item",
            &json!({"name":"新货品","code":"NEW-1","price":9.5,"openingQty":30}),
            None,
        )
        .unwrap();
    core.decide_proposal(&auth, p2["id"].as_str().unwrap(), true)
        .unwrap();
    let s = core.stock(&auth, None, None).unwrap();
    assert!(s
        .iter()
        .any(|r| r["code"] == json!("NEW-1") && r["on_hand"] == json!(30.0)));
}

// Config profile: any country configurable, unknown pack stored as
// user-confirmed unverified draft, edits never rewrite history, export carries it.
#[test]
fn config_profile_any_country_and_snapshot() {
    let (core, auth, wh, sku) = setup();
    // setup() seeds a minimal onboarded profile; a brand-new tenant has {}.
    assert_eq!(
        core.config_profile(&auth).unwrap()["region"],
        json!("加拿大")
    );
    // list-external country with unverified draft rules
    let saved = core
        .set_config_profile(
            &auth,
            &json!({"region":"越南","currency":"VND","taxName":"增值税","taxRate":null,
                    "taxVerified":false,"packSource":"draft-unverified","language":"中文"}),
        )
        .unwrap();
    assert_eq!(saved["region"], json!("越南"));
    assert_eq!(
        core.config_profile(&auth).unwrap()["currency"],
        json!("VND")
    );
    // historical order snapshot survives a later profile change
    let order = core
        .create_order(
            &auth,
            &json!({"type":"sales","warehouseId":wh,
                    "lines":[{"skuId":sku,"qty":2,"unitPrice":50}]}),
        )
        .unwrap();
    core.set_config_profile(
        &auth,
        &json!({"region":"新加坡","currency":"SGD","taxRate":9}),
    )
    .unwrap();
    let orders = core.list_orders(&auth, None, None).unwrap();
    let o = orders.iter().find(|o| o["id"] == order["id"]).unwrap();
    assert_eq!(o["total"], json!(100.0));
    // merge keeps other fields; export carries profile
    assert_eq!(
        core.config_profile(&auth).unwrap()["language"],
        json!("中文")
    );
    assert_eq!(
        core.export_all(&auth).unwrap()["configProfile"]["region"],
        json!("新加坡")
    );
    assert!(core.set_config_profile(&auth, &json!("nope")).is_err());
}

// Rule-pack live policy loop: evidence-gated proposal -> diff card ->
// human confirm promotes version+1; unconfirmed stays draft; orders keep
// their creation-time rule snapshot across an upgrade.
#[test]
fn rule_pack_policy_loop_singapore_invoicenow() {
    let (core, auth, wh, sku) = setup();
    core.set_config_profile(
        &auth,
        &json!({"region":"新加坡","countryCode":"SG","rulePackCountry":"SG",
                "currency":"SGD","taxName":"消费税（GST）","taxRate":9}),
    )
    .unwrap();
    let active = core.active_rule_pack(&auth).unwrap();
    assert_eq!(active["version"], json!(1));
    assert_eq!(active["taxRate"], json!(9));
    assert!(!active["sources"].as_array().unwrap().is_empty());

    // Order created under v1 keeps the v1 snapshot forever.
    let order = core
        .create_order(
            &auth,
            &json!({"type":"sales","warehouseId":wh,
                    "lines":[{"skuId":sku,"qty":1,"unitPrice":50}]}),
        )
        .unwrap();
    assert_eq!(order["ruleSnapshot"]["version"], json!(1));

    let evidence = json!({
        "countryCode":"SG","query":"查一下新加坡最新税率政策",
        "summary":"GST 税率维持 9%；新政策为电子发票要求分阶段强制：2026-04-01 起所有新自愿登记者须经 InvoiceNow 向 IRAS 传送发票数据，2028-04-01 起扩展至新强制登记者，2031-04-01 前覆盖全部登记者。",
        "publishedDate":"2026-02-26","effectiveDate":"2026-04-01",
        "sources":[
            {"publisher":"新加坡税务局（IRAS）：GST InvoiceNow Requirement","url":"https://www.iras.gov.sg/taxes/goods-services-tax-(gst)/gst-invoicenow-requirement","publishedDate":"2026-12-07"},
            {"publisher":"新加坡税务局（IRAS）2026 年供应委员会公告：2031 年 4 月前扩展至全部 GST 登记企业","url":"https://www.iras.gov.sg/news-events/newsroom/committee-of-supply-2026--extension-of-gst-invoicenow-requirement-to-all-gst-registered-businesses-by-april-2031","publishedDate":"2026-02-26"}],
        "changes":[
            {"field":"invoiceNowRequirement","fact":"2026-04-01 起所有新自愿登记者均须经 InvoiceNow 向 IRAS 传送发票数据；其后分阶段扩展，2031-04-01 前覆盖全部 GST 登记企业",
             "newValue":"2026-04-01 起所有新自愿登记者须经 InvoiceNow 向 IRAS 传送发票数据；2028-04-01 起扩展至新强制登记者；2031-04-01 前覆盖全部 GST 登记企业",
             "sourceUrl":"https://www.iras.gov.sg/taxes/goods-services-tax-(gst)/gst-invoicenow-requirement"},
            {"field":"taxRate","fact":"GST 税率维持 9%（与现行一致，应被过滤）","newValue":9,
             "sourceUrl":"https://www.iras.gov.sg/taxes/goods-services-tax-(gst)/gst-invoicenow-requirement"}]});

    // Guard: a rate change without a listed source is rejected.
    let mut bad = evidence.clone();
    bad["changes"] = json!([{"field":"taxRate","newValue":10,"fact":"无来源",
        "sourceUrl":"https://example.com/not-in-sources"}]);
    assert!(core.policy_check(&auth, &bad).is_err());
    // Guard: no sources at all is rejected.
    let mut no_src = evidence.clone();
    no_src["sources"] = json!([]);
    assert!(core.policy_check(&auth, &no_src).is_err());

    let proposal = core.policy_check(&auth, &evidence).unwrap();
    assert_eq!(proposal["status"], json!("pending_confirmation"));
    assert_eq!(proposal["baseVersion"], json!(1));
    // identical taxRate filtered out of the diff; only the real change stays
    assert_eq!(proposal["diff"].as_array().unwrap().len(), 1);
    assert_eq!(proposal["diff"][0]["field"], json!("invoiceNowRequirement"));
    // Not confirmed yet: active pack unchanged.
    assert_eq!(core.active_rule_pack(&auth).unwrap()["version"], json!(1));

    // Keep-as-draft path: still no promotion.
    let pid = proposal["id"].as_str().unwrap().to_string();
    let kept = core.keep_rule_pack_draft(&auth, &pid).unwrap();
    assert_eq!(kept["status"], json!("draft_unverified"));
    assert_eq!(core.active_rule_pack(&auth).unwrap()["version"], json!(1));

    // Fresh check supersedes the draft; confirmation promotes to v2.
    let proposal2 = core.policy_check(&auth, &evidence).unwrap();
    let pid2 = proposal2["id"].as_str().unwrap().to_string();
    let done = core.confirm_rule_pack(&auth, &pid2).unwrap();
    assert_eq!(done["pack"]["version"], json!(2));
    assert_eq!(done["pack"]["effectiveDate"], json!("2026-04-01"));
    assert!(done["pack"]["confirmedAt"].as_str().is_some());
    assert_eq!(done["profile"]["rulePackVersion"], json!(2));
    assert_eq!(done["profile"]["taxRate"], json!(9));
    // Double confirmation is refused.
    assert!(core.confirm_rule_pack(&auth, &pid2).is_err());
    // History has exactly the confirmed v2; old order still shows v1.
    let state = core.rule_pack_proposal(&auth).unwrap();
    assert_eq!(state["history"].as_array().unwrap().len(), 1);
    let orders = core.list_orders(&auth, None, None).unwrap();
    let o = orders.iter().find(|o| o["id"] == order["id"]).unwrap();
    assert_eq!(o["ruleSnapshot"]["version"], json!(1));
    // A new order snapshots v2.
    let order2 = core
        .create_order(
            &auth,
            &json!({"type":"sales","warehouseId":wh,
                    "lines":[{"skuId":sku,"qty":1,"unitPrice":50}]}),
        )
        .unwrap();
    assert_eq!(order2["ruleSnapshot"]["version"], json!(2));
    // Export carries the pack + history for support reproduction.
    let ex = core.export_all(&auth).unwrap();
    assert_eq!(ex["rulePack"]["version"], json!(2));
}
