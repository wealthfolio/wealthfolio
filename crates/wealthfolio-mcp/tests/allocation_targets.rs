//! `get_allocation_targets` over the real Streamable HTTP transport and the
//! default MCP catalog, on the native target and taxonomy services backed by
//! SQLite: a read-only token with `holdings:read` sees and calls the tool, a
//! token without it neither sees it nor runs it. The environment offers no
//! holdings, valuation or quote service, so a call that reached them would
//! fail.
#![allow(clippy::unwrap_used, clippy::panic, reason = "test code")]

use std::sync::Arc;

use axum::body::Body;
use axum::http::Request;
use axum::middleware::{self, Next};
use axum::response::Response;
use rmcp::transport::streamable_http_server::StreamableHttpServerConfig;
use tokio::sync::Mutex;
use wealthfolio_agent_tools::{AgentEnvironment, AgentScopeSet};
use wealthfolio_core::portfolio::allocation_targets::{
    AllocationTargetService, AllocationTargetServiceTrait, NewAllocationTarget,
    NewAllocationTargetWeight, ScopeType, TriggerType,
};
use wealthfolio_core::taxonomies::{TaxonomyService, TaxonomyServiceTrait};
use wealthfolio_mcp::{
    ActorKind, AuditOutcome, AuditSink, McpAuditEntry, McpAuthContext, McpServerBuilder,
};
use wealthfolio_storage_sqlite::{
    db, portfolio::allocation_targets::AllocationTargetRepository, taxonomies::TaxonomyRepository,
};

const TOOL: &str = "get_allocation_targets";

/// A fresh SQLite database with the native target and taxonomy services.
struct TargetsEnv {
    path: std::path::PathBuf,
    targets: Arc<AllocationTargetService>,
    taxonomies: Arc<TaxonomyService>,
}

impl TargetsEnv {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "wealthfolio-allocation-targets-test-{}",
            rand::random::<u128>()
        ));
        let access = db::DbAccess::plaintext(path.join("app.db").to_str().unwrap());
        access.prepare().unwrap();
        access.run_migrations().unwrap();
        let pool = access.create_pool().unwrap();
        let writer = db::write_actor::spawn_writer((*pool).clone()).unwrap();
        let taxonomies = Arc::new(TaxonomyService::new(Arc::new(TaxonomyRepository::new(
            pool.clone(),
            writer.clone(),
        ))));
        let targets = Arc::new(AllocationTargetService::new(
            Arc::new(AllocationTargetRepository::new(pool, writer)),
            taxonomies.clone(),
        ));
        Self {
            path,
            targets,
            taxonomies,
        }
    }

    /// Saves a target on the built-in asset classes taxonomy.
    async fn save_target(&self, name: &str, weights: &[(&str, i32)]) -> String {
        let saved = self
            .targets
            .save_target_with_weights(
                None,
                NewAllocationTarget {
                    name: name.to_string(),
                    scope_type: ScopeType::All,
                    scope_id: None,
                    taxonomy_id: "asset_classes".to_string(),
                    trigger_type: TriggerType::Manual,
                    drift_band_bps: 500,
                    band_type: None,
                    relative_factor_bps: None,
                    rebalance_goal: None,
                    min_trade_amount: None,
                    whole_shares_only: None,
                    allow_sells: None,
                    max_turnover_bps: None,
                },
                weights
                    .iter()
                    .map(|(category_id, target_bps)| NewAllocationTargetWeight {
                        category_id: category_id.to_string(),
                        target_bps: *target_bps,
                        is_locked: false,
                        is_required: true,
                    })
                    .collect(),
            )
            .await
            .unwrap();
        saved.target.id
    }
}

impl Drop for TargetsEnv {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

#[async_trait::async_trait]
impl AgentEnvironment for TargetsEnv {
    fn base_currency(&self) -> String {
        "USD".to_string()
    }
    fn allocation_target_service(&self) -> Option<Arc<dyn AllocationTargetServiceTrait>> {
        Some(self.targets.clone())
    }
    fn taxonomy_service(&self) -> Arc<dyn TaxonomyServiceTrait> {
        self.taxonomies.clone()
    }
    fn drift_service(
        &self,
    ) -> Option<Arc<dyn wealthfolio_core::portfolio::allocation_targets::DriftServiceTrait>> {
        unimplemented!("drift reads holdings; this tool must not")
    }
    fn portfolio_service(&self) -> Arc<dyn wealthfolio_core::portfolios::PortfolioServiceTrait> {
        unimplemented!("not used")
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
    env: Arc<TargetsEnv>,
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
    let env = Arc::new(TargetsEnv::new());
    env.save_target("Core", &[("EQUITY", 6000), ("FIXED_INCOME", 4000)])
        .await;
    let old = env.save_target("Old", &[("EQUITY", 10000)]).await;
    env.targets.archive_target(&old).await.unwrap();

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
        .expect("get_allocation_targets is listed for holdings:read");
    assert_eq!(tool["annotations"]["readOnlyHint"], true);

    let call = call_tool(&client, &url).await;
    assert_ne!(call["result"]["isError"], serde_json::json!(true), "{call}");
    let content = &call["result"]["structuredContent"];
    let targets = content["targets"].as_array().unwrap();
    assert_eq!(
        targets.len(),
        1,
        "the archived target is left out: {content}"
    );
    let target = &targets[0];
    assert_eq!(target["name"], "Core");
    assert_eq!(target["taxonomyName"], "Asset Classes");
    assert_eq!(target["totalTargetPct"], 100.0);
    // New targets default to a hybrid band: the larger of 5% and 20% of the
    // category's target.
    assert_eq!(target["bandType"], "hybrid");
    assert_eq!(target["relativeFactorPct"], 20.0);
    assert_eq!(
        target["categories"],
        serde_json::json!([
            {
                "categoryId": "EQUITY", "categoryName": "Equity", "targetPct": 60.0,
                "bandPct": 12.0, "isRequired": true, "isLocked": false
            },
            {
                "categoryId": "FIXED_INCOME", "categoryName": "Fixed Income", "targetPct": 40.0,
                "bandPct": 8.0, "isRequired": true, "isLocked": false
            }
        ])
    );
    // Asset classes roll up to their top-level categories, so only those are
    // listed, never their children (bank deposits, treasury bills, ...).
    let untargeted: Vec<&str> = target["untargetedCategories"]
        .as_array()
        .unwrap()
        .iter()
        .map(|category| category["categoryId"].as_str().unwrap())
        .collect();
    assert_eq!(
        untargeted,
        vec![
            "CASH",
            "REAL_ESTATE",
            "COMMODITIES",
            "ALTERNATIVES",
            "DIGITAL_ASSETS"
        ]
    );
    assert!(sink
        .entries
        .lock()
        .await
        .iter()
        .any(|entry| entry.tool == TOOL && entry.outcome == AuditOutcome::Success));
}

#[tokio::test]
async fn a_token_without_holdings_read_neither_sees_nor_runs_the_tool() {
    let env = Arc::new(TargetsEnv::new());
    let sink = Arc::new(CapturingSink::default());
    let url = spawn_server(env.clone(), sink.clone(), &["accounts:read"]).await;
    let client = reqwest::Client::new();
    initialize(&client, &url).await;

    assert!(listed_tool(&client, &url).await.is_none());

    let call = call_tool(&client, &url).await;
    assert_eq!(call["result"]["isError"], true, "{call}");
    assert!(call["result"]["structuredContent"]["targets"].is_null());
    assert!(sink
        .entries
        .lock()
        .await
        .iter()
        .any(|entry| entry.tool == TOOL && entry.outcome == AuditOutcome::Denied));
}
