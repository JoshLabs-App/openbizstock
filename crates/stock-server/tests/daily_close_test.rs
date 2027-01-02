#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Daily close （日结单）: per-order amount retention, daily aggregation
//! into the openbizstock.daily-close/v1 payload, revision closes, and
//! the push to a mock OpenBizBooks endpoint (success / duplicate /
//! failure). All data is fictional; databases are in-memory or temp.
use serde_json::{json, Value};
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use stock_app::core::{now, Auth, Core};
use stock_domain::types::Qty;
use stock_store_sqlite::SqliteStore;

const SLIP: &str = include_str!("fixtures/mart-slip-maple-bridge.json");
const BOOKS_KEY: &str = "test-books-key-not-a-real-secret";

fn slip() -> Value {
    serde_json::from_str(SLIP).unwrap()
}

fn today() -> String {
    now()[..10].to_string()
}

fn close_no_for(date: &str) -> String {
    format!("DC-{}", date.replace('-', ""))
}

/// Tenant + warehouse + the three Mart SKUs with opening stock, plus a
/// confirmed config profile (business proposals need onboarding done).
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
    core.set_config_profile(
        &auth,
        &json!({"region": "加拿大", "currency": "CAD", "taxName": "GST/HST"}),
    )
    .unwrap();
    (core, auth, wh_id)
}

fn complete_offline_order(core: &Core<SqliteStore>, auth: &Auth, wh: &str) -> Value {
    let sku = core.sku_by_code(auth, "FB-3005").unwrap();
    let order = core
        .create_order(
            auth,
            &json!({"type": "sales", "warehouseId": wh,
                    "lines": [{"skuId": sku["id"], "qty": 1, "unitPriceCents": 379}]}),
        )
        .unwrap();
    let oid = order["id"].as_str().unwrap();
    core.confirm_order(auth, oid).unwrap();
    core.ship_order(auth, oid, None).unwrap();
    core.receive_order(auth, oid, None).unwrap()
}

// ---------- mock OpenBizBooks endpoint ----------
struct MockBooks {
    url: String,
    requests: Arc<Mutex<Vec<String>>>,
}

fn mock_books(status: u16, body: &'static str) -> MockBooks {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let requests = Arc::new(Mutex::new(Vec::new()));
    let seen = Arc::clone(&requests);
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut s) = stream else { break };
            let mut buf = Vec::new();
            let mut chunk = [0u8; 4096];
            let mut content_len = 0usize;
            loop {
                let n = s.read(&mut chunk).unwrap_or(0);
                if n == 0 {
                    break;
                }
                buf.extend_from_slice(&chunk[..n]);
                let text = String::from_utf8_lossy(&buf);
                if let Some(pos) = text.find("\r\n\r\n") {
                    for line in text[..pos].lines() {
                        if let Some(v) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                            content_len = v.trim().parse().unwrap_or(0);
                        }
                    }
                    if text.len() >= pos + 4 + content_len {
                        break;
                    }
                }
            }
            seen.lock()
                .unwrap()
                .push(String::from_utf8_lossy(&buf).to_string());
            let reason = if status == 200 {
                "OK"
            } else {
                "Internal Server Error"
            };
            let resp = format!(
                "HTTP/1.1 {status} {reason}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = s.write_all(resp.as_bytes());
        }
    });
    MockBooks {
        url: format!("http://{addr}"),
        requests,
    }
}

fn configure_books(core: &Core<SqliteStore>, auth: &Auth, endpoint: &str) {
    let out = core
        .set_books_config(auth, endpoint, Some(BOOKS_KEY))
        .unwrap();
    assert_eq!(out["apiKeyConfigured"], json!(true));
    // The key must never come back out of any read surface.
    assert!(!out.to_string().contains(BOOKS_KEY));
    let status = core.books_config(auth).unwrap();
    assert_eq!(status["apiKeyConfigured"], json!(true));
    assert!(!status.to_string().contains(BOOKS_KEY));
}

#[test]
fn mart_amounts_are_retained_and_closed_in_full() {
    let (core, auth, _wh) = setup();
    core.receive_inbound_order(&auth, &slip()).unwrap();
    let close = core.build_daily_close(&auth, Some(&today())).unwrap();
    assert_eq!(close["status"], json!("draft"));
    assert_eq!(close["close_no"], json!(close_no_for(&today())));
    let p = &close["payload"];
    assert_eq!(p["schema"], json!("openbizstock.daily-close/v1"));
    assert_eq!(
        p["idempotency_key"],
        json!(format!(
            "stock:{}:{}",
            auth.tenant_id,
            close_no_for(&today())
        ))
    );
    assert_eq!(p["store"]["name"], json!("Maple Bridge Market"));
    assert_eq!(p["period"]["date"], json!(today()));
    assert_eq!(p["currency"], json!("CAD"));
    // The linked-run order: goods 4356, delivery 599, tax 99, total 5054.
    // Before this feature the stock order only remembered 4356.
    assert_eq!(p["amounts"]["goods_subtotal_cents"], json!(4356));
    assert_eq!(p["amounts"]["discount_cents"], json!(0));
    assert_eq!(p["amounts"]["delivery_fee_cents"], json!(599));
    assert_eq!(p["amounts"]["tax_cents"], json!(99));
    assert_eq!(p["amounts"]["tip_cents"], json!(0));
    assert_eq!(p["amounts"]["total_cents"], json!(5054));
    assert_eq!(p["order_count"], json!(1));
    assert_eq!(p["mart_order_count"], json!(1));
    assert_eq!(p["other_order_count"], json!(0));
    assert_eq!(p["orders"][0]["order_no"], json!("OBM-20261229-E2EMB1"));
    assert_eq!(p["orders"][0]["total_cents"], json!(5054));
    // UTC calibre is stated honestly in the notes (no timezone configured).
    let notes = p["notes"].to_string();
    assert!(notes.contains("UTC"), "{notes}");
}

#[test]
fn offline_order_counts_goods_only_with_note() {
    let (core, auth, wh) = setup();
    core.receive_inbound_order(&auth, &slip()).unwrap();
    complete_offline_order(&core, &auth, &wh);
    let close = core.build_daily_close(&auth, Some(&today())).unwrap();
    let p = &close["payload"];
    assert_eq!(p["order_count"], json!(2));
    assert_eq!(p["mart_order_count"], json!(1));
    assert_eq!(p["other_order_count"], json!(1));
    // Offline order adds goods only: 4356 + 379; delivery/tax unchanged.
    assert_eq!(p["amounts"]["goods_subtotal_cents"], json!(4735));
    assert_eq!(p["amounts"]["delivery_fee_cents"], json!(599));
    assert_eq!(p["amounts"]["tax_cents"], json!(99));
    assert_eq!(p["amounts"]["total_cents"], json!(5433));
    let notes = p["notes"].to_string();
    assert!(
        notes.contains("其中 1 单为非线上订单，无配送费与税额拆分"),
        "{notes}"
    );
}

#[test]
fn draft_rebuild_is_idempotent() {
    let (core, auth, _wh) = setup();
    core.receive_inbound_order(&auth, &slip()).unwrap();
    let first = core.build_daily_close(&auth, Some(&today())).unwrap();
    let second = core.build_daily_close(&auth, Some(&today())).unwrap();
    assert_eq!(first["close_no"], second["close_no"]);
    assert_eq!(first["payload"]["amounts"], second["payload"]["amounts"]);
    assert_eq!(core.list_daily_closes(&auth).unwrap().len(), 1);
}

#[test]
fn send_success_marks_sent_and_resend_is_local_duplicate() {
    let (core, auth, _wh) = setup();
    let mock = mock_books(
        200,
        r#"{"ok":true,"receipt_id":"books-rcpt-1","duplicate":false}"#,
    );
    configure_books(&core, &auth, &mock.url);
    core.receive_inbound_order(&auth, &slip()).unwrap();
    let close = core.build_daily_close(&auth, Some(&today())).unwrap();
    let close_no = close["close_no"].as_str().unwrap().to_string();
    let sent = core.send_daily_close(&auth, &close_no).unwrap();
    assert_eq!(sent["ok"], json!(true));
    assert_eq!(sent["duplicate"], json!(false));
    assert_eq!(sent["receipt_id"], json!("books-rcpt-1"));
    let stored = core.get_daily_close(&auth, &close_no).unwrap();
    assert_eq!(stored["status"], json!("sent"));
    assert_eq!(stored["books_receipt_id"], json!("books-rcpt-1"));
    assert!(stored["sent_at"].is_string());
    // The pushed request carried the contract: path, bearer auth, payload.
    let reqs = mock.requests.lock().unwrap();
    assert_eq!(reqs.len(), 1);
    assert!(
        reqs[0].starts_with("POST /api/inbound/daily-close"),
        "{}",
        reqs[0]
    );
    assert!(reqs[0].contains(&format!("authorization: Bearer {BOOKS_KEY}")));
    assert!(
        reqs[0].contains("\"goods_subtotal_cents\":4356"),
        "{}",
        reqs[0]
    );
    drop(reqs);
    // Re-send of an already-sent close: no second HTTP call, reported as
    // a duplicate delivery with the stored receipt.
    let again = core.send_daily_close(&auth, &close_no).unwrap();
    assert_eq!(again["duplicate"], json!(true));
    assert_eq!(again["receipt_id"], json!("books-rcpt-1"));
    assert_eq!(mock.requests.lock().unwrap().len(), 1);
}

#[test]
fn books_duplicate_response_counts_as_delivered() {
    let (core, auth, _wh) = setup();
    let mock = mock_books(
        200,
        r#"{"ok":true,"receipt_id":"books-rcpt-9","duplicate":true}"#,
    );
    configure_books(&core, &auth, &mock.url);
    core.receive_inbound_order(&auth, &slip()).unwrap();
    let close = core.build_daily_close(&auth, Some(&today())).unwrap();
    let close_no = close["close_no"].as_str().unwrap().to_string();
    let sent = core.send_daily_close(&auth, &close_no).unwrap();
    assert_eq!(sent["ok"], json!(true));
    assert_eq!(sent["duplicate"], json!(true));
    assert_eq!(
        core.get_daily_close(&auth, &close_no).unwrap()["status"],
        json!("sent")
    );
}

#[test]
fn revision_close_holds_only_incremental_orders() {
    let (core, auth, _wh) = setup();
    let mock = mock_books(
        200,
        r#"{"ok":true,"receipt_id":"books-rcpt-1","duplicate":false}"#,
    );
    configure_books(&core, &auth, &mock.url);
    core.receive_inbound_order(&auth, &slip()).unwrap();
    let base = core.build_daily_close(&auth, Some(&today())).unwrap();
    let base_no = base["close_no"].as_str().unwrap().to_string();
    core.send_daily_close(&auth, &base_no).unwrap();
    // A second Mart order lands after the base close was sent.
    let mut slip2 = slip();
    slip2["order_no"] = json!("OBM-20261230-SECOND");
    slip2["payment"]["txn_id"] = json!("mockpay_e2e_txn_002");
    core.receive_inbound_order(&auth, &slip2).unwrap();
    let rev = core.build_daily_close(&auth, Some(&today())).unwrap();
    assert_eq!(rev["close_no"], json!(format!("{base_no}-R1")));
    let p = &rev["payload"];
    assert_eq!(p["order_count"], json!(1));
    assert_eq!(p["orders"][0]["order_no"], json!("OBM-20261230-SECOND"));
    assert_eq!(p["amounts"]["total_cents"], json!(5054));
    assert!(p["notes"].to_string().contains("修订单"), "{}", p["notes"]);
    // The sent base close is untouched.
    let base_after = core.get_daily_close(&auth, &base_no).unwrap();
    assert_eq!(base_after["status"], json!("sent"));
    assert_eq!(base_after["payload"]["order_count"], json!(1));
    assert_eq!(core.list_daily_closes(&auth).unwrap().len(), 2);
}

#[test]
fn books_failure_marks_failed_and_rebuild_resets_to_draft() {
    let (core, auth, _wh) = setup();
    let mock = mock_books(500, r#"{"error":"ledger locked"}"#);
    configure_books(&core, &auth, &mock.url);
    core.receive_inbound_order(&auth, &slip()).unwrap();
    let close = core.build_daily_close(&auth, Some(&today())).unwrap();
    let close_no = close["close_no"].as_str().unwrap().to_string();
    let e = core.send_daily_close(&auth, &close_no).unwrap_err();
    assert_eq!(e.0, 502);
    assert!(e.1.contains("500"), "{}", e.1);
    let stored = core.get_daily_close(&auth, &close_no).unwrap();
    assert_eq!(stored["status"], json!("failed"));
    assert!(stored["last_error"].as_str().unwrap().contains("500"));
    // A failed close may be rebuilt; it returns to draft under the same no.
    let rebuilt = core.build_daily_close(&auth, Some(&today())).unwrap();
    assert_eq!(rebuilt["close_no"], json!(close_no));
    assert_eq!(rebuilt["status"], json!("draft"));
}

#[test]
fn send_without_books_config_is_refused() {
    let (core, auth, _wh) = setup();
    core.receive_inbound_order(&auth, &slip()).unwrap();
    let close = core.build_daily_close(&auth, Some(&today())).unwrap();
    let close_no = close["close_no"].as_str().unwrap().to_string();
    let e = core.send_daily_close(&auth, &close_no).unwrap_err();
    assert_eq!(e.0, 409);
    assert_eq!(
        core.get_daily_close(&auth, &close_no).unwrap()["status"],
        json!("draft")
    );
}

#[test]
fn proposal_approval_authorizes_but_does_not_push_inside_core() {
    let (core, auth, _wh) = setup();
    let mock = mock_books(
        200,
        r#"{"ok":true,"receipt_id":"books-rcpt-1","duplicate":false}"#,
    );
    core.receive_inbound_order(&auth, &slip()).unwrap();
    let close = core.build_daily_close(&auth, Some(&today())).unwrap();
    let close_no = close["close_no"].as_str().unwrap().to_string();
    // Without a Books connection the proposal cannot even be approved.
    let prop = core
        .create_proposal(
            &auth,
            "send_daily_close",
            &json!({"closeNo": close_no, "date": today()}),
            None,
        )
        .unwrap();
    let e = core
        .decide_proposal(&auth, prop["id"].as_str().unwrap(), true)
        .unwrap_err();
    assert_eq!(e.0, 409);
    // With the connection saved, approval succeeds and flags that the
    // server must perform the push (pushRequired) — core itself does no
    // HTTP inside the proposal transaction.
    configure_books(&core, &auth, &mock.url);
    let prop2 = core
        .create_proposal(
            &auth,
            "send_daily_close",
            &json!({"closeNo": close_no, "date": today()}),
            None,
        )
        .unwrap();
    let decided = core
        .decide_proposal(&auth, prop2["id"].as_str().unwrap(), true)
        .unwrap();
    assert_eq!(decided["result"]["pushRequired"], json!(true));
    assert_eq!(mock.requests.lock().unwrap().len(), 0);
    // The server-side push then delivers it.
    let sent = core.send_daily_close(&auth, &close_no).unwrap();
    assert_eq!(sent["ok"], json!(true));
    assert_eq!(mock.requests.lock().unwrap().len(), 1);
}

#[test]
fn tampered_order_amounts_fail_the_build() {
    // File-backed temp DB so the test can corrupt order_amounts directly,
    // simulating a segment row that no longer reconciles with its total.
    static SEQ: AtomicUsize = AtomicUsize::new(0);
    let path = std::env::temp_dir().join(format!(
        "obs-daily-close-tamper-{}-{}.db",
        std::process::id(),
        SEQ.fetch_add(1, Ordering::Relaxed)
    ));
    let path_str = path.to_str().unwrap().to_string();
    let (core, auth, _wh) = {
        let core = Core::new(SqliteStore::open(&path_str).unwrap());
        let t = core
            .create_tenant("Maple Bridge Market", "Admin", None)
            .unwrap();
        let auth = core.authenticate(t["apiKey"].as_str().unwrap()).unwrap();
        let wh = core.create_warehouse(&auth, "Main Warehouse").unwrap();
        let wh_id = wh["id"].as_str().unwrap().to_string();
        for (code, qty) in [("FB-3005", 80.0), ("FB-3002", 10.0), ("FB-3001", 10.0)] {
            let product = core.create_product(&auth, code, None).unwrap();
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
    };
    core.receive_inbound_order(&auth, &slip()).unwrap();
    {
        let conn = rusqlite::Connection::open(&path_str).unwrap();
        conn.execute("UPDATE order_amounts SET total_cents = total_cents + 1", [])
            .unwrap();
    }
    let e = core.build_daily_close(&auth, Some(&today())).unwrap_err();
    assert_eq!(e.0, 422);
    assert!(e.1.contains("do not add up"), "{}", e.1);
    drop(core);
    let _ = std::fs::remove_file(&path);
}

#[test]
fn books_key_never_appears_in_payloads_or_audit() {
    let (core, auth, _wh) = setup();
    let mock = mock_books(
        200,
        r#"{"ok":true,"receipt_id":"books-rcpt-1","duplicate":false}"#,
    );
    configure_books(&core, &auth, &mock.url);
    core.receive_inbound_order(&auth, &slip()).unwrap();
    let close = core.build_daily_close(&auth, Some(&today())).unwrap();
    let close_no = close["close_no"].as_str().unwrap().to_string();
    core.send_daily_close(&auth, &close_no).unwrap();
    assert!(!close.to_string().contains(BOOKS_KEY));
    let audit = core.audit_log(&auth, 200).unwrap();
    assert!(!json!(audit).to_string().contains(BOOKS_KEY));
    let closes = core.list_daily_closes(&auth).unwrap();
    assert!(!json!(closes).to_string().contains(BOOKS_KEY));
}
