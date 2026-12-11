//! `get_allocation_drift` over the real Streamable HTTP transport and the
//! default MCP catalog: a read-only token with `holdings:read` sees and calls
//! the tool, a token without it neither sees it nor runs it.
#![allow(clippy::unwrap_used, clippy::panic, reason = "test code")]

use std::sync::Arc;

use axum::body::Body;
use axum::http::Request;
use axum::middleware::{self, Next};
use axum::response::Response;
use rmcp::transport::streamable_http_server::StreamableHttpServerConfig;
use tokio::sync::Mutex;
use wealthfolio_agent_tools::{AgentEnvironment, AgentScopeSet};
use wealthfolio_core::accounts::AccountPurpose;
use wealthfolio_core::portfolio::allocation_targets::{
    AllocationTarget, AllocationTargetConstraint, AllocationTargetServiceTrait,
    AllocationTargetWeight, BandType, DriftReport, DriftServiceTrait, NewAllocationTarget,
    NewAllocationTargetWeight, RebalanceGoal, SaveAllocationTargetResult, ScopeType, TriggerType,
};
use wealthfolio_core::portfolios::{
    AccountScope, NewPortfolio, PortfolioServiceTrait, PortfolioUpdate, PortfolioWithAccounts,
    ResolvedAccountScope,
};
use wealthfolio_mcp::{
    ActorKind, AuditOutcome, AuditSink, McpAuditEntry, McpAuthContext, McpServerBuilder,
};

const TOOL: &str = "get_allocation_drift";

fn target() -> AllocationTarget {
    AllocationTarget {
        id: "t-1".to_string(),
        name: "Core".to_string(),
        scope_type: ScopeType::All,
        scope_id: None,
        taxonomy_id: "asset_classes".to_string(),
        trigger_type: TriggerType::Manual,
        drift_band_bps: 500,
        band_type: BandType::Absolute,
        relative_factor_bps: 2000,
        rebalance_goal: RebalanceGoal::NearestBand,
        min_trade_amount: "0".to_string(),
        whole_shares_only: false,
        allow_sells: false,
        max_turnover_bps: None,
        created_at: String::new(),
        updated_at: String::new(),
        archived_at: None,
    }
}

struct TargetService;

#[async_trait::async_trait]
impl AllocationTargetServiceTrait for TargetService {
    fn get_target(&self, id: &str) -> wealthfolio_core::Result<Option<AllocationTarget>> {
        Ok((id == "t-1").then(target))
    }
    fn list_targets(&self) -> wealthfolio_core::Result<Vec<AllocationTarget>> {
        Ok(vec![target()])
    }
    fn list_weights_for_target(
        &self,
        _: &str,
    ) -> wealthfolio_core::Result<Vec<AllocationTargetWeight>> {
        unimplemented!("read by the drift service")
    }
    async fn create_target(
        &self,
        _: NewAllocationTarget,
    ) -> wealthfolio_core::Result<AllocationTarget> {
        unimplemented!("read-only tool")
    }
    async fn update_target(
        &self,
        _: &str,
        _: NewAllocationTarget,
    ) -> wealthfolio_core::Result<AllocationTarget> {
        unimplemented!("read-only tool")
    }
    async fn archive_target(&self, _: &str) -> wealthfolio_core::Result<AllocationTarget> {
        unimplemented!("read-only tool")
    }
    async fn delete_target(&self, _: &str) -> wealthfolio_core::Result<()> {
        unimplemented!("read-only tool")
    }
    async fn save_weights(
        &self,
        _: &str,
        _: Vec<NewAllocationTargetWeight>,
    ) -> wealthfolio_core::Result<Vec<AllocationTargetWeight>> {
        unimplemented!("read-only tool")
    }
    async fn save_target_with_weights(
        &self,
        _: Option<String>,
        _: NewAllocationTarget,
        _: Vec<NewAllocationTargetWeight>,
    ) -> wealthfolio_core::Result<SaveAllocationTargetResult> {
        unimplemented!("read-only tool")
    }
    fn list_target_constraints(
        &self,
        _: &str,
    ) -> wealthfolio_core::Result<Vec<AllocationTargetConstraint>> {
        unimplemented!("not part of drift")
    }
    async fn save_target_constraints(
        &self,
        _: &str,
        _: Vec<AllocationTargetConstraint>,
    ) -> wealthfolio_core::Result<Vec<AllocationTargetConstraint>> {
        unimplemented!("read-only tool")
    }
}

/// Counts the reports it computes, so a denied call can prove it never ran.
#[derive(Default)]
struct DriftService {
    calls: std::sync::atomic::AtomicUsize,
}

fn empty_report(target_id: &str) -> DriftReport {
    DriftReport {
        target_id: target_id.to_string(),
        scope_type: ScopeType::All,
        scope_id: None,
        total_value: Default::default(),
        base_currency: "USD".to_string(),
        max_drift_bps: 0,
        out_of_band_count: 0,
        rows: Vec::new(),
        holdings: None,
        deployable_cash: Default::default(),
    }
}

#[async_trait::async_trait]
impl DriftServiceTrait for DriftService {
    async fn get_drift_report_for_target(
        &self,
        target_id: &str,
        _: &[String],
        _: &str,
        _: &str,
    ) -> wealthfolio_core::Result<DriftReport> {
        self.calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Ok(empty_report(target_id))
    }

    async fn get_drift_report_with_holdings_for_target(
        &self,
        target_id: &str,
        _: &[String],
        _: &str,
        _: &str,
    ) -> wealthfolio_core::Result<DriftReport> {
        self.calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Ok(empty_report(target_id))
    }
}

struct PortfolioService;

#[async_trait::async_trait]
impl PortfolioServiceTrait for PortfolioService {
    async fn create_portfolio(
        &self,
        _: NewPortfolio,
    ) -> wealthfolio_core::Result<PortfolioWithAccounts> {
        unimplemented!("read-only tool")
    }
    async fn update_portfolio(
        &self,
        _: PortfolioUpdate,
    ) -> wealthfolio_core::Result<PortfolioWithAccounts> {
        unimplemented!("read-only tool")
    }
    async fn delete_portfolio(&self, _: &str) -> wealthfolio_core::Result<()> {
        unimplemented!("read-only tool")
    }
    fn get_portfolio(&self, _: &str) -> wealthfolio_core::Result<PortfolioWithAccounts> {
        unimplemented!("not used")
    }
    fn list_portfolios(&self) -> wealthfolio_core::Result<Vec<PortfolioWithAccounts>> {
        unimplemented!("not used")
    }
    fn resolve_account_filter(&self, _: &AccountScope) -> wealthfolio_core::Result<Vec<String>> {
        unimplemented!("not used")
    }
    fn resolve_account_scope_for_purpose(
        &self,
        _: &AccountScope,
        base_currency: &str,
        _: AccountPurpose,
    ) -> wealthfolio_core::Result<ResolvedAccountScope> {
        Ok(ResolvedAccountScope {
            scope_id: "all".to_string(),
            account_ids: vec!["acc-1".to_string()],
            base_currency: base_currency.to_string(),
        })
    }
}

#[derive(Default)]
struct DriftEnv {
    drift: Arc<DriftService>,
}

#[async_trait::async_trait]
impl AgentEnvironment for DriftEnv {
    fn base_currency(&self) -> String {
        "USD".to_string()
    }
    fn portfolio_service(&self) -> Arc<dyn PortfolioServiceTrait> {
        Arc::new(PortfolioService)
    }
    fn allocation_target_service(&self) -> Option<Arc<dyn AllocationTargetServiceTrait>> {
        Some(Arc::new(TargetService))
    }
    fn drift_service(&self) -> Option<Arc<dyn DriftServiceTrait>> {
        Some(self.drift.clone())
    }
    fn account_service(&self) -> Arc<dyn wealthfolio_core::accounts::AccountServiceTrait> {
        unimplemented!("not used")
    }
    fn activity_service(&self) -> Arc<dyn wealthfolio_core::activities::ActivityServiceTrait> {
        unimplemented!("not used")
    }
    fn holdings_service(
        &self,
    ) -> Arc<dyn wealthfolio_core::portfolio::holdings::HoldingsServiceTrait> {
        unimplemented!("not used")
    }
    fn valuation_service(
        &self,
    ) -> Arc<dyn wealthfolio_core::portfolio::valuation::ValuationServiceTrait> {
        unimplemented!("not used")
    }
    fn goal_service(&self) -> Arc<dyn wealthfolio_core::goals::GoalServiceTrait> {
        unimplemented!("not used")
    }
    fn settings_service(&self) -> Arc<dyn wealthfolio_core::settings::SettingsServiceTrait> {
        unimplemented!("not used")
    }
    fn quote_service(&self) -> Arc<dyn wealthfolio_core::quotes::QuoteServiceTrait> {
        unimplemented!("not used")
    }
    fn asset_service(&self) -> Arc<dyn wealthfolio_core::assets::AssetServiceTrait> {
        unimplemented!("not used")
    }
    fn allocation_service(
        &self,
    ) -> Arc<dyn wealthfolio_core::portfolio::allocation::AllocationServiceTrait> {
        unimplemented!("not used")
    }
    fn performance_service(
        &self,
    ) -> Arc<dyn wealthfolio_core::portfolio::performance::PerformanceServiceTrait> {
        unimplemented!("not used")
    }
    fn income_service(&self) -> Arc<dyn wealthfolio_core::portfolio::income::IncomeServiceTrait> {
        unimplemented!("not used")
    }
    fn health_service(&self) -> Arc<dyn wealthfolio_core::health::HealthServiceTrait> {
        unimplemented!("not used")
    }
    fn taxonomy_service(&self) -> Arc<dyn wealthfolio_core::taxonomies::TaxonomyServiceTrait> {
        unimplemented!("not used")
    }
    fn net_worth_service(
        &self,
    ) -> Arc<dyn wealthfolio_core::portfolio::net_worth::NetWorthServiceTrait> {
        unimplemented!("not used")
    }
    fn contribution_limit_service(
        &self,
    ) -> Arc<dyn wealthfolio_core::limits::ContributionLimitServiceTrait> {
        unimplemented!("not used")
    }
    fn cash_activity_service(
        &self,
    ) -> Arc<dyn wealthfolio_spending::cash_activities::CashActivityServiceTrait> {
        unimplemented!("not used")
    }
    fn categorization_rules_service(
        &self,
    ) -> Arc<dyn wealthfolio_spending::categorization_rules::CategorizationRulesServiceTrait> {
        unimplemented!("not used")
    }
    fn budget_service(&self) -> Arc<dyn wealthfolio_spending::budget::BudgetServiceTrait> {
        unimplemented!("not used")
    }
    fn spending_events_service(&self) -> Arc<dyn wealthfolio_spending::events::EventsServiceTrait> {
        unimplemented!("not used")
    }
    fn spending_analytics_service(
        &self,
    ) -> Arc<dyn wealthfolio_spending::analytics::AnalyticsServiceTrait> {
        unimplemented!("not used")
    }
    fn spending_insight_service(
        &self,
    ) -> Arc<dyn wealthfolio_spending::insight::InsightServiceTrait> {
        unimplemented!("not used")
    }
}

#[derive(Default)]
struct CapturingSink {
    entries: Mutex<Vec<McpAuditEntry>>,
}

#[async_trait::async_trait]
impl AuditSink for CapturingSink {
    async fn record(&self, entry: McpAuditEntry) {
        self.entries.lock().await.push(entry);
    }
}

/// Serves the default MCP catalog to a token holding `scopes`.
async fn spawn_server(
    env: Arc<DriftEnv>,
    sink: Arc<CapturingSink>,
    scopes: &'static [&'static str],
) -> String {
    let service = McpServerBuilder::new(env).audit(sink).build_http_service(
        StreamableHttpServerConfig::default()
            .with_legacy_session_mode(false)
            .with_json_response(true)
            .with_sse_keep_alive(None),
    );
    let router = axum::Router::new()
        .nest_service("/mcp", service)
        .layer(middleware::from_fn(
            move |mut req: Request<Body>, next: Next| async move {
                req.extensions_mut().insert(McpAuthContext {
                    actor_kind: ActorKind::Pat,
                    actor_fingerprint: "sha256:test".to_string(),
                    granted_scopes: AgentScopeSet::from_strs(scopes.iter().copied()),
                });
                let response: Response = next.run(req).await;
                response
            },
        ));

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = axum::serve(listener, router).await;
    });
    format!("http://{addr}/mcp")
}

async fn rpc(client: &reqwest::Client, url: &str, body: serde_json::Value) -> serde_json::Value {
    let text = client
        .post(url)
        .header("Content-Type", "application/json")
        .header("Accept", "application/json, text/event-stream")
        .body(body.to_string())
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    serde_json::from_str(&text).unwrap_or_else(|_| panic!("non-JSON response: {text}"))
}

async fn initialize(client: &reqwest::Client, url: &str) {
    rpc(
        client,
        url,
        serde_json::json!({
            "jsonrpc": "2.0", "id": 1, "method": "initialize",
            "params": {
                "protocolVersion": "2025-03-26",
                "capabilities": {},
                "clientInfo": { "name": "test", "version": "1.0" }
            }
        }),
    )
    .await;
}

async fn listed_tool(client: &reqwest::Client, url: &str) -> Option<serde_json::Value> {
    let list = rpc(
        client,
        url,
        serde_json::json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" }),
    )
    .await;
    list["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .find(|tool| tool["name"] == TOOL)
        .cloned()
}

async fn call_tool(client: &reqwest::Client, url: &str) -> serde_json::Value {
    rpc(
        client,
        url,
        serde_json::json!({
            "jsonrpc": "2.0", "id": 3, "method": "tools/call",
            "params": { "name": TOOL, "arguments": {} }
        }),
    )
    .await
}

#[tokio::test]
async fn a_read_only_token_with_holdings_read_lists_and_calls_the_tool() {
    let env = Arc::new(DriftEnv::default());
    let sink = Arc::new(CapturingSink::default());
    let url = spawn_server(
        env.clone(),
        sink.clone(),
        &["accounts:read", "holdings:read", "performance:read"],
    )
    .await;
    let client = reqwest::Client::new();
    initialize(&client, &url).await;

    let tool = listed_tool(&client, &url)
        .await
        .expect("get_allocation_drift is listed for holdings:read");
    assert_eq!(tool["annotations"]["readOnlyHint"], true);

    let call = call_tool(&client, &url).await;
    assert_ne!(call["result"]["isError"], serde_json::json!(true), "{call}");
    assert_eq!(call["result"]["structuredContent"]["currency"], "USD");
    assert_eq!(
        call["result"]["structuredContent"]["targets"][0]["targetId"],
        "t-1"
    );
    assert_eq!(env.drift.calls.load(std::sync::atomic::Ordering::SeqCst), 1);
    assert!(sink
        .entries
        .lock()
        .await
        .iter()
        .any(|entry| entry.tool == TOOL && entry.outcome == AuditOutcome::Success));
}

#[tokio::test]
async fn a_token_without_holdings_read_neither_sees_nor_runs_the_tool() {
    let env = Arc::new(DriftEnv::default());
    let sink = Arc::new(CapturingSink::default());
    let url = spawn_server(env.clone(), sink.clone(), &["accounts:read"]).await;
    let client = reqwest::Client::new();
    initialize(&client, &url).await;

    assert!(listed_tool(&client, &url).await.is_none());

    let call = call_tool(&client, &url).await;
    assert_eq!(call["result"]["isError"], true, "{call}");
    assert_eq!(env.drift.calls.load(std::sync::atomic::Ordering::SeqCst), 0);
    assert!(sink
        .entries
        .lock()
        .await
        .iter()
        .any(|entry| entry.tool == TOOL && entry.outcome == AuditOutcome::Denied));
}
