//! MCP thin adapter over the core (official Rust SDK, rmcp).
//! v0.1 six tools: search_items / get_availability / get_order /
//! list_proposals (read), propose_order / propose_stock_adjustment
//! (propose). Confirmation is NOT in MCP: a human confirms in the admin
//! UI. The token binds tenant + user; tenant is never a tool parameter.
//! Every call is audited.
use rmcp::{
    handler::server::{router::tool::ToolRouter, wrapper::Parameters},
    model::{CallToolResult, ContentBlock, ErrorData, ServerCapabilities, ServerConfig},
    schemars, tool, tool_handler, tool_router, ServerHandler, ServiceExt,
};
use serde::Deserialize;
use serde_json::{json, Value};
use stock_app::core::{Auth, Core};
use stock_pack_cabinet as cabinet;
use stock_store_sqlite::SqliteStore;

#[derive(Clone)]
pub struct StockMcp {
    core: Core<SqliteStore>,
    auth: Auth,
    #[allow(dead_code)]
    tool_router: ToolRouter<Self>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct SearchItemsParams {
    #[schemars(
        description = "Search text matched against SKU code and product name; empty lists all"
    )]
    pub query: Option<String>,
}
#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct GetAvailabilityParams {
    #[schemars(description = "Optional SKU codes to filter")]
    pub sku_codes: Option<Vec<String>>,
}
#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct GetOrderParams {
    pub order_id: String,
}
#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct ListProposalsParams {
    #[schemars(description = "Optional status filter: pending|approved|rejected")]
    pub status: Option<String>,
}
#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct ProposeOrderParams {
    #[schemars(description = "Order payload, same shape as REST POST /api/orders")]
    pub order: Value,
    #[schemars(description = "Required idempotency key; retry with the same key")]
    pub idempotency_key: String,
}
#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct PolicyCheckParams {
    #[schemars(
        description = "Evidence payload from a fresh web search: {countryCode, query, summary, publishedDate, effectiveDate, sources:[{publisher,url,publishedDate}], changes:[{field,newValue,fact,sourceUrl}]}. Every change must cite a source URL from sources; tax rates from model memory are rejected."
    )]
    pub evidence: Value,
}
#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct ProposeAdjustmentParams {
    pub sku_id: String,
    pub warehouse_id: String,
    #[schemars(description = "Signed quantity delta in units")]
    pub delta: f64,
    pub reason: String,
    pub idempotency_key: String,
}

impl StockMcp {
    pub fn new(core: Core<SqliteStore>, auth: Auth) -> Self {
        Self {
            core,
            auth,
            tool_router: Self::tool_router(),
        }
    }
    fn text(v: Value) -> Result<CallToolResult, ErrorData> {
        Ok(CallToolResult::success(vec![ContentBlock::text(
            serde_json::to_string_pretty(&v).unwrap_or_default(),
        )]))
    }
    fn fail(e: stock_app::core::CoreError) -> ErrorData {
        ErrorData::internal_error(e.1, None)
    }
    fn audit(&self, tool: &str) {
        self.core
            .audit_pub(&self.auth, &format!("mcp.{tool}"), "mcp", tool, None);
    }
    fn require_propose(&self) -> Result<(), ErrorData> {
        if self.auth.can_propose() {
            Ok(())
        } else {
            Err(ErrorData::invalid_request(
                "api key lacks propose scope",
                None,
            ))
        }
    }
}

#[tool_router]
impl StockMcp {
    #[tool(description = "Search items (SKUs) by code or product name.")]
    async fn search_items(
        &self,
        Parameters(p): Parameters<SearchItemsParams>,
    ) -> Result<CallToolResult, ErrorData> {
        self.audit("search_items");
        let q = p.query.unwrap_or_default().to_lowercase();
        let rows = self.core.list_skus(&self.auth).map_err(Self::fail)?;
        let filtered: Vec<Value> = rows
            .into_iter()
            .filter(|r| {
                q.is_empty()
                    || r["code"]
                        .as_str()
                        .unwrap_or_default()
                        .to_lowercase()
                        .contains(&q)
                    || r["product_name"]
                        .as_str()
                        .unwrap_or_default()
                        .to_lowercase()
                        .contains(&q)
            })
            .take(100)
            .collect();
        Self::text(json!(filtered))
    }

    #[tool(
        description = "Get availability per SKU and warehouse: on hand, reserved, in transit, available, committable. Check this before promising an order."
    )]
    async fn get_availability(
        &self,
        Parameters(p): Parameters<GetAvailabilityParams>,
    ) -> Result<CallToolResult, ErrorData> {
        self.audit("get_availability");
        let rows = cabinet::committable_for(&self.core, &self.auth, p.sku_codes.as_deref())
            .map_err(Self::fail)?;
        Self::text(json!(rows))
    }

    #[tool(description = "Get one order with its lines and price snapshots.")]
    async fn get_order(
        &self,
        Parameters(p): Parameters<GetOrderParams>,
    ) -> Result<CallToolResult, ErrorData> {
        self.audit("get_order");
        Self::text(
            self.core
                .get_order(&self.auth, &p.order_id)
                .map_err(Self::fail)?,
        )
    }

    #[tool(
        description = "List proposals and their status. Pending proposals wait for human confirmation in the admin UI."
    )]
    async fn list_proposals(
        &self,
        Parameters(p): Parameters<ListProposalsParams>,
    ) -> Result<CallToolResult, ErrorData> {
        self.audit("list_proposals");
        let rows = self
            .core
            .list_proposals(&self.auth, p.status.as_deref())
            .map_err(Self::fail)?;
        Self::text(json!(rows.into_iter().take(100).collect::<Vec<_>>()))
    }

    #[tool(
        description = "Propose an order for human confirmation. Nothing is booked until a human confirms in the admin UI."
    )]
    async fn propose_order(
        &self,
        Parameters(p): Parameters<ProposeOrderParams>,
    ) -> Result<CallToolResult, ErrorData> {
        self.audit("propose_order");
        self.require_propose()?;
        let r = self
            .core
            .create_proposal(
                &self.auth,
                "create_order",
                &p.order,
                Some(&p.idempotency_key),
            )
            .map_err(Self::fail)?;
        Self::text(r)
    }

    #[tool(
        description = "Read the tenant's active country rule pack (version, effective date, sources) and any pending policy-update proposal. Use before answering policy questions."
    )]
    async fn get_rule_pack(&self) -> Result<CallToolResult, ErrorData> {
        self.audit("get_rule_pack");
        Self::text(
            self.core
                .rule_pack_proposal(&self.auth)
                .map_err(Self::fail)?,
        )
    }

    #[tool(
        description = "Propose a country rule-pack update from freshly searched policy evidence (official tax authority / government sources first). This only creates a pending proposal card with the diff; a human must confirm in the admin UI before any new pack version takes effect. Never invent tax rates: every change needs a source URL."
    )]
    async fn propose_policy_update(
        &self,
        Parameters(p): Parameters<PolicyCheckParams>,
    ) -> Result<CallToolResult, ErrorData> {
        self.audit("propose_policy_update");
        self.require_propose()?;
        let r = self
            .core
            .policy_check(&self.auth, &p.evidence)
            .map_err(Self::fail)?;
        Self::text(r)
    }

    #[tool(
        description = "Propose a stock adjustment (count difference, damage) for human confirmation."
    )]
    async fn propose_stock_adjustment(
        &self,
        Parameters(p): Parameters<ProposeAdjustmentParams>,
    ) -> Result<CallToolResult, ErrorData> {
        self.audit("propose_stock_adjustment");
        self.require_propose()?;
        let payload = json!({"skuId": p.sku_id, "warehouseId": p.warehouse_id,
                             "delta": p.delta, "reason": p.reason});
        let r = self
            .core
            .create_proposal(
                &self.auth,
                "adjust_stock",
                &payload,
                Some(&p.idempotency_key),
            )
            .map_err(Self::fail)?;
        Self::text(r)
    }
}

#[tool_handler]
impl ServerHandler for StockMcp {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build()).with_instructions(
            "OpenBizStock: AI-native inventory & order management. \
                 Check availability before promising an order. \
                 All writes are proposals; a human confirms in the admin UI.",
        )
    }
}

pub async fn serve_stdio(
    core: Core<SqliteStore>,
    auth: Auth,
) -> Result<(), Box<dyn std::error::Error>> {
    let service = StockMcp::new(core, auth)
        .serve(rmcp::transport::stdio())
        .await?;
    service.waiting().await?;
    Ok(())
}
