//! REST API (truth interface) + minimal admin UI. Axum, single binary.
use axum::{
    extract::{Path, Query, State},
    http::{HeaderMap, StatusCode},
    response::{Html, IntoResponse, Response},
    routing::{delete, get, post, put},
    Json, Router,
};
use serde_json::{json, Value};
use std::collections::HashMap;
use stock_app::core::{Auth, Core, CoreError, R};
use stock_app::csv_util::{parse_csv, to_csv};
use stock_domain::types::{Money, Qty, Scope};
use stock_pack_cabinet as cabinet;
use stock_store_sqlite::SqliteStore;

const ADMIN_HTML: &str = include_str!("../assets/admin.html");

#[derive(Clone)]
pub struct AppState {
    pub core: Core<SqliteStore>,
}

pub struct ApiErr(pub CoreError);
impl From<CoreError> for ApiErr {
    fn from(e: CoreError) -> Self {
        ApiErr(e)
    }
}
impl IntoResponse for ApiErr {
    fn into_response(self) -> Response {
        (
            StatusCode::from_u16(self.0 .0).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR),
            Json(json!({"error": self.0.1})),
        )
            .into_response()
    }
}
type Api<T> = Result<T, ApiErr>;
fn ok(v: Value) -> Api<Json<Value>> {
    Ok(Json(v))
}
fn created(v: Value) -> Api<(StatusCode, Json<Value>)> {
    Ok((StatusCode::CREATED, Json(v)))
}

fn auth(state: &AppState, headers: &HeaderMap) -> Api<Auth> {
    let h = headers
        .get("authorization")
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default();
    let key = h
        .strip_prefix("Bearer ")
        .ok_or_else(|| ApiErr(CoreError(401, "missing Bearer api key".into())))?;
    Ok(state.core.authenticate(key)?)
}
fn guard(auth: &Auth, scope: Scope) -> Api<()> {
    let allowed = match scope {
        Scope::Read => true,
        Scope::Propose => auth.can_propose(),
        Scope::Confirm => auth.can_confirm(),
        Scope::Write | Scope::Admin => auth.has(Scope::Write),
    };
    if allowed {
        Ok(())
    } else {
        Err(ApiErr(CoreError(
            403,
            format!(
                "api key lacks {} scope; use a proposal instead",
                scope.as_str()
            ),
        )))
    }
}
fn s(v: &Value) -> &str {
    v.as_str().unwrap_or_default()
}

pub fn router(core: Core<SqliteStore>) -> Router {
    let state = AppState { core };
    Router::new()
        .route("/", get(|| async { Html(ADMIN_HTML) }))
        .route("/admin", get(|| async { Html(ADMIN_HTML) }))
        .route(
            "/health",
            get(|| async { Json(json!({"ok": true, "service": "openbizstock"})) }),
        )
        // OpenBizMart 对接面：路径与 Mart 侧出单契约一致（不带 /api 前缀），
        // 鉴权走 x-store-credential 头（每店一把密钥，密钥即定位租户）。
        .route("/inbound/orders", post(inbound_orders))
        .route("/stock", get(inbound_stock))
        .route("/api/tenants", post(create_tenant))
        .route("/api/users", get(list_users).post(create_user))
        .route("/api/users/import", post(import_users))
        .route("/api/api-keys", get(list_keys).post(create_key))
        .route("/api/api-keys/{id}", delete(revoke_key))
        .route("/api/partners", get(list_partners).post(create_partner))
        .route("/api/partners/{id}", get(get_partner))
        .route("/api/products", post(create_product))
        .route("/api/skus", get(list_skus).post(create_sku))
        .route("/api/skus/{id}", get(get_sku).put(update_sku))
        .route(
            "/api/warehouses",
            get(list_warehouses).post(create_warehouse),
        )
        .route(
            "/api/warehouses/{id}/locations",
            get(list_locations).post(create_location),
        )
        .route("/api/price-lists", post(create_price_list))
        .route("/api/price-lists/{id}", get(list_price_items))
        .route("/api/price-lists/{id}/items", post(set_price))
        .route("/api/stock", get(get_stock))
        .route("/api/stock/adjust", post(adjust_stock))
        .route("/api/stock/reverse", post(reverse_movement))
        .route("/api/movements", get(list_movements))
        .route("/api/alerts", get(list_alerts))
        .route("/api/orders", get(list_orders).post(create_order))
        .route("/api/orders/{id}", get(get_order))
        .route("/api/orders/{id}/lines", put(update_lines))
        .route("/api/orders/{id}/confirm", post(confirm_order))
        .route("/api/orders/{id}/ship", post(ship_order))
        .route("/api/orders/{id}/receive", post(receive_order))
        .route("/api/orders/{id}/cancel", post(cancel_order))
        .route("/api/proposals", get(list_proposals).post(create_proposal))
        .route("/api/proposals/{id}/approve", post(approve_proposal))
        .route("/api/proposals/{id}/reject", post(reject_proposal))
        .route("/api/unit-conversions", post(set_conversion))
        .route("/api/cabinet/committable", get(cabinet_committable))
        .route("/api/cabinet/dealer-price", get(cabinet_dealer_price))
        .route("/api/cabinet/sync-catalog", post(cabinet_sync_catalog))
        .route("/api/cabinet/sync-dealers", post(cabinet_sync_dealers))
        .route("/api/cabinet/orders", post(cabinet_create_order))
        .route("/api/payments", get(list_payments).post(record_payment))
        .route("/api/receivables", get(get_receivables))
        .route("/api/reminders", get(get_reminders))
        .route("/api/books/status", get(books_status).post(set_books_link))
        .route(
            "/api/integrations/books",
            get(get_books_config).post(set_books_config),
        )
        .route(
            "/api/daily-closes",
            get(list_daily_closes).post(build_daily_close),
        )
        .route("/api/daily-closes/{close_no}", get(get_daily_close))
        .route("/api/daily-closes/{close_no}/send", post(send_daily_close))
        .route(
            "/api/config-profile",
            get(get_config_profile).post(set_config_profile),
        )
        // Production module v1: reads are direct; every action creates a
        // proposal (guard Propose) and only takes effect when a human
        // approves it via /api/proposals/{id}/approve.
        .route("/api/boms", get(list_boms).post(propose_set_bom))
        .route("/api/boms/{sku_id}", get(get_bom))
        .route(
            "/api/work-orders",
            get(list_work_orders).post(propose_create_work_order),
        )
        .route("/api/work-orders/{id}", get(get_work_order))
        .route(
            "/api/work-orders/{id}/issue",
            post(propose_issue_work_order),
        )
        .route(
            "/api/work-orders/{id}/costs",
            post(propose_work_order_costs),
        )
        .route(
            "/api/work-orders/{id}/complete",
            post(propose_complete_work_order),
        )
        .route(
            "/api/work-orders/{id}/cancel",
            post(propose_cancel_work_order),
        )
        .route("/api/production/wip", get(get_wip))
        .route(
            "/api/scrap-records",
            get(list_scrap_records).post(propose_record_scrap),
        )
        .route("/api/sku-costs/{sku_id}", get(get_sku_cost))
        .route("/api/rule-packs", get(list_rule_packs))
        .route(
            "/api/rule-packs/policy-check",
            get(get_rule_pack_state).post(policy_check),
        )
        .route(
            "/api/rule-packs/policy-check/{id}/confirm",
            post(confirm_rule_pack),
        )
        .route(
            "/api/rule-packs/policy-check/{id}/keep-draft",
            post(keep_rule_pack_draft),
        )
        .route("/api/audit", get(list_audit))
        .route("/api/ai/briefing", get(ai_briefing))
        .route(
            "/api/ai/memories",
            get(list_ai_memories).post(upsert_ai_memory),
        )
        .route("/api/ai/memories/import", post(import_ai_memories))
        .route("/api/ai/memories/{id}", delete(delete_ai_memory))
        .route("/api/export", get(export_all))
        .route("/api/import/{kind}", post(import_csv))
        .route("/api/export-csv/{kind}", get(export_csv))
        .with_state(state)
}

async fn create_tenant(
    State(st): State<AppState>,
    headers: HeaderMap,
    Json(b): Json<Value>,
) -> Api<impl IntoResponse> {
    let token = std::env::var("OBS_BOOTSTRAP_TOKEN").ok();
    if let Some(t) = &token {
        if headers
            .get("x-bootstrap-token")
            .and_then(|v| v.to_str().ok())
            != Some(t.as_str())
        {
            return Err(ApiErr(CoreError(
                403,
                "tenant creation requires OBS_BOOTSTRAP_TOKEN".into(),
            )));
        }
    } else if st.core.tenant_count()? > 0 {
        return Err(ApiErr(CoreError(
            403,
            "tenant creation requires OBS_BOOTSTRAP_TOKEN".into(),
        )));
    }
    created(st.core.create_tenant(
        s(&b["name"]),
        b["adminName"].as_str().unwrap_or("admin"),
        b["adminEmail"].as_str(),
    )?)
}
async fn list_users(State(st): State<AppState>, h: HeaderMap) -> Api<Json<Value>> {
    ok(json!(st.core.list_users(&auth(&st, &h)?)?))
}
async fn create_user(
    State(st): State<AppState>,
    h: HeaderMap,
    Json(b): Json<Value>,
) -> Api<impl IntoResponse> {
    let a = auth(&st, &h)?;
    guard(&a, Scope::Write)?;
    created(st.core.create_user(
        &a,
        s(&b["name"]),
        b["email"].as_str(),
        b["role"].as_str().unwrap_or("member"),
    )?)
}
/// HR sync import: body is {"users": [...]} (a bare JSON array is also
/// accepted). Rows come from the OpenBizBooks HR export; see docs/hr-sync.md.
async fn import_users(
    State(st): State<AppState>,
    h: HeaderMap,
    Json(b): Json<Value>,
) -> Api<Json<Value>> {
    let a = auth(&st, &h)?;
    guard(&a, Scope::Write)?;
    let users: Vec<Value> = if b.is_array() {
        b.as_array().cloned().unwrap_or_default()
    } else {
        b["users"].as_array().cloned().unwrap_or_default()
    };
    ok(st.core.import_users(&a, users)?)
}
async fn list_keys(State(st): State<AppState>, h: HeaderMap) -> Api<Json<Value>> {
    ok(json!(st.core.list_api_keys(&auth(&st, &h)?)?))
}
async fn create_key(
    State(st): State<AppState>,
    h: HeaderMap,
    Json(b): Json<Value>,
) -> Api<impl IntoResponse> {
    let a = auth(&st, &h)?;
    guard(&a, Scope::Write)?;
    let scopes: Vec<Scope> = b["scopes"]
        .as_array()
        .map(|arr| {
            arr.iter()
                .filter_map(|x| x.as_str().and_then(Scope::parse))
                .collect()
        })
        .unwrap_or_else(|| vec![Scope::Read]);
    created(st.core.create_api_key(&a, s(&b["name"]), &scopes)?)
}
async fn revoke_key(
    State(st): State<AppState>,
    h: HeaderMap,
    Path(id): Path<String>,
) -> Api<Json<Value>> {
    let a = auth(&st, &h)?;
    guard(&a, Scope::Write)?;
    ok(st.core.revoke_api_key(&a, &id)?)
}
async fn list_partners(
    State(st): State<AppState>,
    h: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
) -> Api<Json<Value>> {
    ok(json!(st.core.list_partners(
        &auth(&st, &h)?,
        q.get("role").map(|x| x.as_str())
    )?))
}
async fn get_partner(
    State(st): State<AppState>,
    h: HeaderMap,
    Path(id): Path<String>,
) -> Api<Json<Value>> {
    ok(st.core.get_partner(&auth(&st, &h)?, &id)?)
}
async fn create_partner(
    State(st): State<AppState>,
    h: HeaderMap,
    Json(b): Json<Value>,
) -> Api<impl IntoResponse> {
    let a = auth(&st, &h)?;
    guard(&a, Scope::Write)?;
    let roles: Vec<String> = b["roles"]
        .as_array()
        .map(|arr| {
            arr.iter()
                .filter_map(|x| x.as_str().map(|s| s.to_string()))
                .collect()
        })
        .unwrap_or_default();
    created(st.core.create_partner(&a, s(&b["name"]), &roles, &b)?)
}
async fn create_product(
    State(st): State<AppState>,
    h: HeaderMap,
    Json(b): Json<Value>,
) -> Api<impl IntoResponse> {
    let a = auth(&st, &h)?;
    guard(&a, Scope::Write)?;
    created(
        st.core
            .create_product(&a, s(&b["name"]), b["category"].as_str())?,
    )
}
async fn list_skus(State(st): State<AppState>, h: HeaderMap) -> Api<Json<Value>> {
    ok(json!(st.core.list_skus(&auth(&st, &h)?)?))
}
async fn get_sku(
    State(st): State<AppState>,
    h: HeaderMap,
    Path(id): Path<String>,
) -> Api<Json<Value>> {
    ok(st.core.get_sku(&auth(&st, &h)?, &id)?)
}
async fn update_sku(
    State(st): State<AppState>,
    h: HeaderMap,
    Path(id): Path<String>,
    Json(b): Json<Value>,
) -> Api<Json<Value>> {
    let a = auth(&st, &h)?;
    guard(&a, Scope::Write)?;
    ok(st.core.update_sku(&a, &id, &b)?)
}
async fn create_sku(
    State(st): State<AppState>,
    h: HeaderMap,
    Json(b): Json<Value>,
) -> Api<impl IntoResponse> {
    let a = auth(&st, &h)?;
    guard(&a, Scope::Write)?;
    created(
        st.core
            .create_sku(&a, s(&b["productId"]), s(&b["code"]), &b)?,
    )
}
async fn list_warehouses(State(st): State<AppState>, h: HeaderMap) -> Api<Json<Value>> {
    ok(json!(st.core.list_warehouses(&auth(&st, &h)?)?))
}
async fn create_warehouse(
    State(st): State<AppState>,
    h: HeaderMap,
    Json(b): Json<Value>,
) -> Api<impl IntoResponse> {
    let a = auth(&st, &h)?;
    guard(&a, Scope::Write)?;
    created(st.core.create_warehouse(&a, s(&b["name"]))?)
}
async fn list_locations(
    State(st): State<AppState>,
    h: HeaderMap,
    Path(id): Path<String>,
) -> Api<Json<Value>> {
    ok(json!(st.core.list_locations(&auth(&st, &h)?, &id)?))
}
async fn create_location(
    State(st): State<AppState>,
    h: HeaderMap,
    Path(id): Path<String>,
    Json(b): Json<Value>,
) -> Api<impl IntoResponse> {
    let a = auth(&st, &h)?;
    guard(&a, Scope::Write)?;
    created(st.core.create_location(&a, &id, s(&b["code"]))?)
}
async fn create_price_list(
    State(st): State<AppState>,
    h: HeaderMap,
    Json(b): Json<Value>,
) -> Api<impl IntoResponse> {
    let a = auth(&st, &h)?;
    guard(&a, Scope::Write)?;
    created(st.core.create_price_list(
        &a,
        s(&b["name"]),
        b["currency"].as_str().unwrap_or("USD"),
    )?)
}
async fn list_price_items(
    State(st): State<AppState>,
    h: HeaderMap,
    Path(id): Path<String>,
) -> Api<Json<Value>> {
    ok(json!(st.core.list_price_items(&auth(&st, &h)?, &id)?))
}
async fn set_price(
    State(st): State<AppState>,
    h: HeaderMap,
    Path(id): Path<String>,
    Json(b): Json<Value>,
) -> Api<Json<Value>> {
    let a = auth(&st, &h)?;
    guard(&a, Scope::Write)?;
    ok(st.core.set_price(
        &a,
        &id,
        s(&b["skuId"]),
        b["price"].as_f64().map(Money::from_dollars),
        b["partnerId"].as_str(),
        b["multiplier"].as_f64(),
    )?)
}
async fn get_stock(
    State(st): State<AppState>,
    h: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
) -> Api<Json<Value>> {
    ok(json!(st.core.stock(
        &auth(&st, &h)?,
        q.get("skuId").map(|x| x.as_str()),
        q.get("warehouseId").map(|x| x.as_str())
    )?))
}
async fn adjust_stock(
    State(st): State<AppState>,
    h: HeaderMap,
    Json(b): Json<Value>,
) -> Api<Json<Value>> {
    let a = auth(&st, &h)?;
    guard(&a, Scope::Write)?;
    ok(st.core.adjust_stock(
        &a,
        s(&b["skuId"]),
        s(&b["warehouseId"]),
        Qty::from_units(b["delta"].as_f64().unwrap_or(0.0)),
        b["reason"].as_str().unwrap_or_default(),
    )?)
}
async fn reverse_movement(
    State(st): State<AppState>,
    h: HeaderMap,
    Json(b): Json<Value>,
) -> Api<Json<Value>> {
    let a = auth(&st, &h)?;
    guard(&a, Scope::Write)?;
    ok(st.core.reverse_movement(
        &a,
        s(&b["movementId"]),
        b["reason"].as_str().unwrap_or_default(),
    )?)
}
async fn list_movements(
    State(st): State<AppState>,
    h: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
) -> Api<Json<Value>> {
    ok(json!(st.core.movements(
        &auth(&st, &h)?,
        q.get("skuId").map(|x| x.as_str()),
        200
    )?))
}
async fn list_alerts(
    State(st): State<AppState>,
    h: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
) -> Api<Json<Value>> {
    let slow: i64 = q.get("slowDays").and_then(|x| x.parse().ok()).unwrap_or(90);
    ok(json!(st.core.alerts(&auth(&st, &h)?, slow)?))
}
async fn list_orders(
    State(st): State<AppState>,
    h: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
) -> Api<Json<Value>> {
    ok(json!(st.core.list_orders(
        &auth(&st, &h)?,
        q.get("type").map(|x| x.as_str()),
        q.get("status").map(|x| x.as_str())
    )?))
}
async fn get_order(
    State(st): State<AppState>,
    h: HeaderMap,
    Path(id): Path<String>,
) -> Api<Json<Value>> {
    ok(st.core.get_order(&auth(&st, &h)?, &id)?)
}
async fn create_order(
    State(st): State<AppState>,
    h: HeaderMap,
    Json(mut b): Json<Value>,
) -> Api<impl IntoResponse> {
    let a = auth(&st, &h)?;
    guard(&a, Scope::Write)?;
    if b["idempotencyKey"].is_null() {
        if let Some(k) = h.get("idempotency-key").and_then(|v| v.to_str().ok()) {
            b["idempotencyKey"] = json!(k);
        }
    }
    created(st.core.create_order(&a, &b)?)
}
async fn update_lines(
    State(st): State<AppState>,
    h: HeaderMap,
    Path(id): Path<String>,
    Json(b): Json<Value>,
) -> Api<Json<Value>> {
    let a = auth(&st, &h)?;
    guard(&a, Scope::Write)?;
    ok(st.core.update_order_lines(
        &a,
        &id,
        b["lines"].as_array().map(|v| v.as_slice()).unwrap_or(&[]),
    )?)
}
async fn confirm_order(
    State(st): State<AppState>,
    h: HeaderMap,
    Path(id): Path<String>,
) -> Api<Json<Value>> {
    let a = auth(&st, &h)?;
    guard(&a, Scope::Write)?;
    ok(st.core.confirm_order(&a, &id)?)
}
async fn ship_order(
    State(st): State<AppState>,
    h: HeaderMap,
    Path(id): Path<String>,
    body: Option<Json<Value>>,
) -> Api<Json<Value>> {
    let a = auth(&st, &h)?;
    guard(&a, Scope::Write)?;
    ok(st
        .core
        .ship_order(&a, &id, body.as_ref().map(|Json(b)| &b["shipped"]))?)
}
async fn receive_order(
    State(st): State<AppState>,
    h: HeaderMap,
    Path(id): Path<String>,
    body: Option<Json<Value>>,
) -> Api<Json<Value>> {
    let a = auth(&st, &h)?;
    guard(&a, Scope::Write)?;
    ok(st
        .core
        .receive_order(&a, &id, body.as_ref().map(|Json(b)| &b["received"]))?)
}
async fn cancel_order(
    State(st): State<AppState>,
    h: HeaderMap,
    Path(id): Path<String>,
    body: Option<Json<Value>>,
) -> Api<Json<Value>> {
    let a = auth(&st, &h)?;
    guard(&a, Scope::Write)?;
    let reason = body
        .as_ref()
        .and_then(|Json(b)| b["reason"].as_str())
        .unwrap_or_default();
    ok(st.core.cancel_order(&a, &id, reason)?)
}
async fn list_proposals(
    State(st): State<AppState>,
    h: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
) -> Api<Json<Value>> {
    ok(json!(st.core.list_proposals(
        &auth(&st, &h)?,
        q.get("status").map(|x| x.as_str())
    )?))
}
async fn create_proposal(
    State(st): State<AppState>,
    h: HeaderMap,
    Json(b): Json<Value>,
) -> Api<impl IntoResponse> {
    let a = auth(&st, &h)?;
    guard(&a, Scope::Propose)?;
    let key = b["idempotencyKey"]
        .as_str()
        .map(|x| x.to_string())
        .or_else(|| {
            h.get("idempotency-key")
                .and_then(|v| v.to_str().ok())
                .map(|x| x.to_string())
        });
    created(
        st.core
            .create_proposal(&a, s(&b["type"]), &b["payload"], key.as_deref())?,
    )
}
async fn approve_proposal(
    State(st): State<AppState>,
    h: HeaderMap,
    Path(id): Path<String>,
) -> Api<Json<Value>> {
    let a = auth(&st, &h)?;
    guard(&a, Scope::Confirm)?;
    // send_daily_close: approval authorizes the push, but the HTTP call
    // to OpenBizBooks runs here (blocking thread), never inside the core
    // write transaction. The outcome is recorded on the close row and
    // merged into this response so the chat can read it back.
    let proposal = st.core.get_proposal(&a, &id)?;
    let mut result = st.core.decide_proposal(&a, &id, true)?;
    if proposal["type"].as_str() == Some("send_daily_close") {
        let close_no = proposal["payload"]["closeNo"]
            .as_str()
            .unwrap_or_default()
            .to_string();
        let core = st.core.clone();
        let auth2 = a.clone();
        let push =
            tokio::task::spawn_blocking(move || core.send_daily_close(&auth2, &close_no)).await;
        match push {
            Ok(Ok(sent)) => {
                result["push"] = sent;
            }
            Ok(Err(e)) => {
                result["push"] = json!({"ok": false, "error": e.1});
            }
            Err(e) => {
                result["push"] = json!({"ok": false, "error": format!("push task failed: {e}")});
            }
        }
    }
    ok(result)
}
async fn reject_proposal(
    State(st): State<AppState>,
    h: HeaderMap,
    Path(id): Path<String>,
) -> Api<Json<Value>> {
    let a = auth(&st, &h)?;
    guard(&a, Scope::Confirm)?;
    ok(st.core.decide_proposal(&a, &id, false)?)
}
async fn set_conversion(
    State(st): State<AppState>,
    h: HeaderMap,
    Json(b): Json<Value>,
) -> Api<impl IntoResponse> {
    let a = auth(&st, &h)?;
    guard(&a, Scope::Write)?;
    created(st.core.set_unit_conversion(
        &a,
        s(&b["fromUnit"]),
        s(&b["toUnit"]),
        b["factor"].as_f64().unwrap_or(1.0),
        b["skuId"].as_str(),
    )?)
}
async fn cabinet_committable(
    State(st): State<AppState>,
    h: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
) -> Api<Json<Value>> {
    let codes: Option<Vec<String>> = q.get("skuCodes").map(|x| {
        x.split(',')
            .filter(|c| !c.is_empty())
            .map(|c| c.to_string())
            .collect()
    });
    ok(json!(cabinet::committable_for(
        &st.core,
        &auth(&st, &h)?,
        codes.as_deref()
    )?))
}
async fn cabinet_dealer_price(
    State(st): State<AppState>,
    h: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
) -> Api<Json<Value>> {
    let price = cabinet::dealer_price(
        &st.core,
        &auth(&st, &h)?,
        q.get("priceListId").map(|x| x.as_str()).unwrap_or_default(),
        q.get("skuCode").map(|x| x.as_str()).unwrap_or_default(),
        q.get("dealerId").map(|x| x.as_str()).unwrap_or_default(),
    )?;
    ok(json!({"price": price}))
}
async fn cabinet_sync_catalog(
    State(st): State<AppState>,
    h: HeaderMap,
    Json(b): Json<Value>,
) -> Api<Json<Value>> {
    let a = auth(&st, &h)?;
    guard(&a, Scope::Write)?;
    ok(cabinet::sync_catalog(
        &st.core,
        &a,
        b["items"].as_array().map(|v| v.as_slice()).unwrap_or(&[]),
    )?)
}
async fn cabinet_sync_dealers(
    State(st): State<AppState>,
    h: HeaderMap,
    Json(b): Json<Value>,
) -> Api<Json<Value>> {
    let a = auth(&st, &h)?;
    guard(&a, Scope::Write)?;
    ok(cabinet::sync_dealers(
        &st.core,
        &a,
        b["dealers"].as_array().map(|v| v.as_slice()).unwrap_or(&[]),
    )?)
}
async fn cabinet_create_order(
    State(st): State<AppState>,
    h: HeaderMap,
    Json(b): Json<Value>,
) -> Api<impl IntoResponse> {
    let a = auth(&st, &h)?;
    guard(&a, Scope::Write)?;
    created(cabinet::cabinet_order_draft(&st.core, &a, &b)?)
}

/// 对接面鉴权：密钥从 x-store-credential 头取，复用现有 api_keys 体系
/// （哈希存库、可吊销、带 scope）。密钥定位租户 = 每店一个租户一把密钥；
/// 无头/错密钥 401，权限不足由 guard 返回 403。
fn store_auth(state: &AppState, headers: &HeaderMap) -> Api<Auth> {
    let key = headers
        .get("x-store-credential")
        .and_then(|v| v.to_str().ok())
        .filter(|k| !k.is_empty())
        .ok_or_else(|| ApiErr(CoreError(401, "missing x-store-credential".into())))?;
    Ok(state.core.authenticate(key)?)
}
async fn inbound_orders(
    State(st): State<AppState>,
    headers: HeaderMap,
    Json(b): Json<Value>,
) -> Api<Json<Value>> {
    let a = store_auth(&st, &headers)?;
    guard(&a, Scope::Write)?;
    let order = st.core.receive_inbound_order(&a, &b)?;
    ok(json!({
        "ok": true,
        "dedup": order["duplicate"],
        "orderId": order["id"],
        "orderNo": order["external_ref"],
        "status": order["status"],
    }))
}
async fn inbound_stock(State(st): State<AppState>, headers: HeaderMap) -> Api<Json<Value>> {
    let a = store_auth(&st, &headers)?;
    ok(json!(st.core.inbound_stock_levels(&a)?))
}

async fn ai_briefing(State(st): State<AppState>, h: HeaderMap) -> Api<Json<Value>> {
    ok(st.core.ai_briefing(&auth(&st, &h)?)?)
}
async fn list_ai_memories(State(st): State<AppState>, h: HeaderMap) -> Api<Json<Value>> {
    ok(json!(st.core.ai_memories(&auth(&st, &h)?)?))
}
async fn upsert_ai_memory(
    State(st): State<AppState>,
    h: HeaderMap,
    Json(b): Json<Value>,
) -> Api<Json<Value>> {
    let a = auth(&st, &h)?;
    guard(&a, Scope::Write)?;
    ok(st.core.upsert_ai_memory(
        &a,
        s(&b["kind"]),
        s(&b["subject"]),
        s(&b["content"]),
        if s(&b["source"]).is_empty() {
            "user"
        } else {
            s(&b["source"])
        },
    )?)
}
async fn delete_ai_memory(
    State(st): State<AppState>,
    h: HeaderMap,
    axum::extract::Path(id): axum::extract::Path<String>,
) -> Api<Json<Value>> {
    let a = auth(&st, &h)?;
    guard(&a, Scope::Write)?;
    ok(st.core.delete_ai_memory(&a, &id)?)
}
async fn import_ai_memories(
    State(st): State<AppState>,
    h: HeaderMap,
    Json(b): Json<Value>,
) -> Api<Json<Value>> {
    let a = auth(&st, &h)?;
    guard(&a, Scope::Write)?;
    let items = b["memories"].as_array().cloned().unwrap_or_default();
    ok(st.core.import_ai_memories(&a, &items)?)
}
async fn list_audit(State(st): State<AppState>, h: HeaderMap) -> Api<Json<Value>> {
    ok(json!(st.core.audit_log(&auth(&st, &h)?, 200)?))
}
async fn export_all(State(st): State<AppState>, h: HeaderMap) -> Api<Json<Value>> {
    ok(st.core.export_all(&auth(&st, &h)?)?)
}

fn import_csv_rows(
    core: &Core<SqliteStore>,
    a: &Auth,
    kind: &str,
    rows: Vec<HashMap<String, String>>,
) -> R<Value> {
    let (mut imported, mut errors) = (0, Vec::new());
    for (i, r) in rows.iter().enumerate() {
        let get = |k: &str| r.get(k).map(|x| x.as_str()).unwrap_or_default();
        let res: R<()> = (|| {
            match kind {
                "products" => {
                    let products = core.export_all(a)?["products"]
                        .as_array()
                        .cloned()
                        .unwrap_or_default();
                    let product = match products
                        .iter()
                        .find(|p| p["name"].as_str() == Some(get("product_name")))
                    {
                        Some(p) => p.clone(),
                        None => core.create_product(
                            a,
                            get("product_name"),
                            if get("category").is_empty() {
                                None
                            } else {
                                Some(get("category"))
                            },
                        )?,
                    };
                    core.create_sku(a, product["id"].as_str().unwrap_or_default(), get("sku_code"), &json!({
                        "variant": get("variant"), "unit": get("unit"), "barcode": get("barcode"),
                        "reorderPoint": get("reorder_point").parse::<f64>().unwrap_or(0.0),
                        "maxLevel": get("max_level").parse::<f64>().ok(),
                    }))?;
                }
                "opening-stock" => {
                    let sku = core.sku_by_code(a, get("sku_code"))?;
                    let wh = match core
                        .list_warehouses(a)?
                        .iter()
                        .find(|w| w["name"].as_str() == Some(get("warehouse_name")))
                    {
                        Some(w) => w.clone(),
                        None => core.create_warehouse(a, get("warehouse_name"))?,
                    };
                    core.adjust_stock(
                        a,
                        sku["id"].as_str().unwrap_or_default(),
                        wh["id"].as_str().unwrap_or_default(),
                        Qty::from_units(get("qty").parse().unwrap_or(0.0)),
                        "opening stock import",
                    )?;
                }
                "orders" => {
                    let wh = match core
                        .list_warehouses(a)?
                        .iter()
                        .find(|w| w["name"].as_str() == Some(get("warehouse_name")))
                    {
                        Some(w) => w.clone(),
                        None => core.create_warehouse(a, get("warehouse_name"))?,
                    };
                    core.create_order(
                        a,
                        &json!({"type": get("type"), "warehouseId": wh["id"],
                        "lines": [{"skuCode": get("sku_code"),
                                   "qty": get("qty").parse::<f64>().unwrap_or(0.0),
                                   "unitPrice": get("unit_price").parse::<f64>().ok()}]}),
                    )?;
                }
                other => return Err(CoreError(400, format!("unknown import kind: {other}"))),
            }
            Ok(())
        })();
        match res {
            Ok(()) => imported += 1,
            Err(e) => errors.push(format!("row {}: {}", i + 2, e.1)),
        }
    }
    Ok(json!({"imported": imported, "errors": errors}))
}

async fn import_csv(
    State(st): State<AppState>,
    h: HeaderMap,
    Path(kind): Path<String>,
    body: String,
) -> Api<Json<Value>> {
    let a = auth(&st, &h)?;
    guard(&a, Scope::Write)?;
    ok(import_csv_rows(&st.core, &a, &kind, parse_csv(&body))?)
}
async fn export_csv(
    State(st): State<AppState>,
    h: HeaderMap,
    Path(kind): Path<String>,
) -> Api<impl IntoResponse> {
    let a = auth(&st, &h)?;
    let text = match kind.as_str() {
        "stock" => to_csv(
            &st.core.stock(&a, None, None)?,
            &[
                "code",
                "warehouse_name",
                "unit",
                "on_hand",
                "reserved",
                "in_transit",
                "available",
                "committable",
                "updated_at",
            ],
        ),
        "skus" => to_csv(
            &st.core.list_skus(&a)?,
            &[
                "code",
                "product_name",
                "variant",
                "unit",
                "barcode",
                "reorder_milli",
                "max_milli",
            ],
        ),
        "orders" => to_csv(
            &st.core.list_orders(&a, None, None)?,
            &[
                "id",
                "type",
                "status",
                "partner_id",
                "warehouse_id",
                "shortage_note",
                "created_at",
            ],
        ),
        other => {
            return Err(ApiErr(CoreError(
                400,
                format!("unknown export kind: {other}"),
            )))
        }
    };
    Ok((
        [(axum::http::header::CONTENT_TYPE, "text/csv; charset=utf-8")],
        text,
    ))
}

pub async fn serve(core: Core<SqliteStore>, port: u16) -> std::io::Result<()> {
    // OBS_BIND=127.0.0.1 for on-device (Android) use; default all interfaces.
    let host = std::env::var("OBS_BIND").unwrap_or_else(|_| "0.0.0.0".into());
    let listener = tokio::net::TcpListener::bind((host.as_str(), port)).await?;
    println!("LISTENING {}:{}", host, listener.local_addr()?.port());
    axum::serve(listener, router(core)).await
}

// ---------- production module v1 ----------
async fn list_boms(State(st): State<AppState>, h: HeaderMap) -> Api<Json<Value>> {
    ok(json!(st.core.list_boms(&auth(&st, &h)?)?))
}
async fn get_bom(
    State(st): State<AppState>,
    h: HeaderMap,
    Path(sku_id): Path<String>,
) -> Api<Json<Value>> {
    ok(st.core.get_bom(&auth(&st, &h)?, &sku_id)?)
}
async fn propose_set_bom(
    State(st): State<AppState>,
    h: HeaderMap,
    Json(b): Json<Value>,
) -> Api<impl IntoResponse> {
    let a = auth(&st, &h)?;
    guard(&a, Scope::Propose)?;
    created(st.core.create_proposal(&a, "set_bom", &b, None)?)
}
async fn list_work_orders(
    State(st): State<AppState>,
    h: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
) -> Api<Json<Value>> {
    ok(json!(st.core.list_work_orders(
        &auth(&st, &h)?,
        q.get("status").map(|x| x.as_str())
    )?))
}
async fn get_work_order(
    State(st): State<AppState>,
    h: HeaderMap,
    Path(id): Path<String>,
) -> Api<Json<Value>> {
    ok(st.core.get_work_order(&auth(&st, &h)?, &id)?)
}
/// Shared helper for the work-order action endpoints: the body is merged
/// over the path id and filed as a proposal of the given type.
async fn propose_work_order_action(
    st: &AppState,
    h: &HeaderMap,
    id: &str,
    ptype: &str,
    mut b: Value,
) -> Api<impl IntoResponse> {
    let a = auth(st, h)?;
    guard(&a, Scope::Propose)?;
    if !b.is_object() {
        b = json!({});
    }
    b["workOrderId"] = json!(id);
    Ok(created(st.core.create_proposal(&a, ptype, &b, None)?))
}
async fn propose_create_work_order(
    State(st): State<AppState>,
    h: HeaderMap,
    Json(b): Json<Value>,
) -> Api<impl IntoResponse> {
    let a = auth(&st, &h)?;
    guard(&a, Scope::Propose)?;
    created(st.core.create_proposal(&a, "create_work_order", &b, None)?)
}
async fn propose_issue_work_order(
    State(st): State<AppState>,
    h: HeaderMap,
    Path(id): Path<String>,
    body: Option<Json<Value>>,
) -> Api<impl IntoResponse> {
    propose_work_order_action(
        &st,
        &h,
        &id,
        "issue_work_order",
        body.map(|Json(b)| b).unwrap_or_else(|| json!({})),
    )
    .await
}
async fn propose_work_order_costs(
    State(st): State<AppState>,
    h: HeaderMap,
    Path(id): Path<String>,
    Json(b): Json<Value>,
) -> Api<impl IntoResponse> {
    propose_work_order_action(&st, &h, &id, "set_work_order_costs", b).await
}
async fn propose_complete_work_order(
    State(st): State<AppState>,
    h: HeaderMap,
    Path(id): Path<String>,
    body: Option<Json<Value>>,
) -> Api<impl IntoResponse> {
    propose_work_order_action(
        &st,
        &h,
        &id,
        "complete_work_order",
        body.map(|Json(b)| b).unwrap_or_else(|| json!({})),
    )
    .await
}
async fn propose_cancel_work_order(
    State(st): State<AppState>,
    h: HeaderMap,
    Path(id): Path<String>,
) -> Api<impl IntoResponse> {
    propose_work_order_action(&st, &h, &id, "cancel_work_order", json!({})).await
}
async fn get_wip(State(st): State<AppState>, h: HeaderMap) -> Api<Json<Value>> {
    ok(st.core.work_in_progress(&auth(&st, &h)?)?)
}
async fn list_scrap_records(State(st): State<AppState>, h: HeaderMap) -> Api<Json<Value>> {
    ok(json!(st.core.list_scrap_records(&auth(&st, &h)?)?))
}
async fn propose_record_scrap(
    State(st): State<AppState>,
    h: HeaderMap,
    Json(b): Json<Value>,
) -> Api<impl IntoResponse> {
    let a = auth(&st, &h)?;
    guard(&a, Scope::Propose)?;
    created(st.core.create_proposal(&a, "record_scrap", &b, None)?)
}
async fn get_sku_cost(
    State(st): State<AppState>,
    h: HeaderMap,
    Path(sku_id): Path<String>,
) -> Api<Json<Value>> {
    ok(st.core.sku_cost(&auth(&st, &h)?, &sku_id)?)
}

async fn list_payments(
    State(st): State<AppState>,
    h: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
) -> Api<Json<Value>> {
    ok(json!(st.core.list_payments(
        &auth(&st, &h)?,
        q.get("orderId").map(|s| s.as_str())
    )?))
}
async fn record_payment(
    State(st): State<AppState>,
    h: HeaderMap,
    Json(b): Json<Value>,
) -> Api<impl IntoResponse> {
    let a = auth(&st, &h)?;
    guard(&a, Scope::Write)?;
    created(st.core.record_payment(&a, &b)?)
}
async fn get_receivables(State(st): State<AppState>, h: HeaderMap) -> Api<Json<Value>> {
    ok(json!(st.core.receivables(&auth(&st, &h)?)?))
}
async fn get_reminders(State(st): State<AppState>, h: HeaderMap) -> Api<Json<Value>> {
    ok(json!(st.core.reminders(&auth(&st, &h)?)?))
}
async fn books_status(State(st): State<AppState>, h: HeaderMap) -> Api<Json<Value>> {
    ok(st.core.books_status(&auth(&st, &h)?)?)
}
async fn get_config_profile(State(st): State<AppState>, h: HeaderMap) -> Api<Json<Value>> {
    ok(st.core.config_profile(&auth(&st, &h)?)?)
}
async fn set_config_profile(
    State(st): State<AppState>,
    h: HeaderMap,
    Json(b): Json<Value>,
) -> Api<Json<Value>> {
    let a = auth(&st, &h)?;
    guard(&a, Scope::Write)?;
    ok(st.core.set_config_profile(&a, &b)?)
}
async fn list_rule_packs(State(st): State<AppState>, h: HeaderMap) -> Api<Json<Value>> {
    let a = auth(&st, &h)?;
    ok(json!({"packs": Core::<SqliteStore>::rule_packs(),
        "active": st.core.active_rule_pack(&a)?}))
}
async fn get_rule_pack_state(State(st): State<AppState>, h: HeaderMap) -> Api<Json<Value>> {
    ok(st.core.rule_pack_proposal(&auth(&st, &h)?)?)
}
async fn policy_check(
    State(st): State<AppState>,
    h: HeaderMap,
    Json(b): Json<Value>,
) -> Api<Json<Value>> {
    let a = auth(&st, &h)?;
    guard(&a, Scope::Write)?;
    ok(st.core.policy_check(&a, &b)?)
}
async fn confirm_rule_pack(
    State(st): State<AppState>,
    h: HeaderMap,
    Path(pid): Path<String>,
) -> Api<Json<Value>> {
    let a = auth(&st, &h)?;
    guard(&a, Scope::Write)?;
    ok(st.core.confirm_rule_pack(&a, &pid)?)
}
async fn keep_rule_pack_draft(
    State(st): State<AppState>,
    h: HeaderMap,
    Path(pid): Path<String>,
) -> Api<Json<Value>> {
    let a = auth(&st, &h)?;
    guard(&a, Scope::Write)?;
    ok(st.core.keep_rule_pack_draft(&a, &pid)?)
}
async fn set_books_link(
    State(st): State<AppState>,
    h: HeaderMap,
    Json(b): Json<Value>,
) -> Api<Json<Value>> {
    let a = auth(&st, &h)?;
    guard(&a, Scope::Write)?;
    ok(st.core.set_books_link(
        &a,
        b["connected"].as_bool().unwrap_or(false),
        b["name"].as_str(),
    )?)
}

// ---------- OpenBizBooks integration + daily closes （日结单） ----------
async fn get_books_config(State(st): State<AppState>, h: HeaderMap) -> Api<Json<Value>> {
    // Status only: the stored API key is write-only and never returned.
    ok(st.core.books_config(&auth(&st, &h)?)?)
}
async fn set_books_config(
    State(st): State<AppState>,
    h: HeaderMap,
    Json(b): Json<Value>,
) -> Api<Json<Value>> {
    let a = auth(&st, &h)?;
    guard(&a, Scope::Write)?;
    ok(st
        .core
        .set_books_config(&a, s(&b["endpoint"]), b["apiKey"].as_str())?)
}
async fn build_daily_close(
    State(st): State<AppState>,
    h: HeaderMap,
    body: Option<Json<Value>>,
) -> Api<Json<Value>> {
    let a = auth(&st, &h)?;
    guard(&a, Scope::Write)?;
    let date = body
        .as_ref()
        .and_then(|Json(b)| b["date"].as_str())
        .filter(|d| !d.is_empty());
    ok(st.core.build_daily_close(&a, date)?)
}
async fn list_daily_closes(State(st): State<AppState>, h: HeaderMap) -> Api<Json<Value>> {
    ok(json!(st.core.list_daily_closes(&auth(&st, &h)?)?))
}
async fn get_daily_close(
    State(st): State<AppState>,
    h: HeaderMap,
    Path(close_no): Path<String>,
) -> Api<Json<Value>> {
    ok(st.core.get_daily_close(&auth(&st, &h)?, &close_no)?)
}
async fn send_daily_close(
    State(st): State<AppState>,
    h: HeaderMap,
    Path(close_no): Path<String>,
) -> Api<Json<Value>> {
    let a = auth(&st, &h)?;
    guard(&a, Scope::Write)?;
    // Blocking HTTP push: keep it off the async runtime threads.
    let core = st.core.clone();
    match tokio::task::spawn_blocking(move || core.send_daily_close(&a, &close_no)).await {
        Ok(res) => ok(res?),
        Err(e) => Err(ApiErr(CoreError(500, format!("push task failed: {e}")))),
    }
}
