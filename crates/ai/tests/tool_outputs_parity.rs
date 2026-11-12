//! Output parity snapshots for the read-tool catalog.
//!
//! These snapshots pin the exact JSON each read tool returns for fixed
//! fixture inputs. They exist to prove the agent-tools extraction
//! (`crates/agent-tools`) is behavior-preserving: captured BEFORE the
//! migration against the rig `Tool` impls, they must pass UNCHANGED
//! afterwards when the same tools run through the `AgentTool` adapter.
//!
//! Companion to `tool_schemas.rs` (which pins the input schemas). If one
//! of these fails during the migration, the migration changed observable
//! tool behavior — fix the migration, do not accept the snapshot.

#![cfg(feature = "test-utils")]
#![allow(clippy::unwrap_used, clippy::panic, reason = "test code")]

use chrono::{DateTime, NaiveDate, Utc};

use rust_decimal::Decimal;
use std::sync::Arc;
use wealthfolio_agent_tools::AgentTool;
use wealthfolio_ai::env::test_env::{
    MockAccountService, MockAssetService, MockCashActivityService, MockCategorizationRulesService,
    MockEnvironment, MockHealthService, MockTaxonomyService,
};
use wealthfolio_ai::tools::{
    GetAccounts, GetAssetAllocation, GetAssetTaxonomyAssignments, GetCashBalances, GetGoals,
    GetHealthStatus, GetHoldings, GetIncome, GetPerformance, GetValuationHistory,
    ListAssetTaxonomies, ListCategorizationContext, PrepareAssetClassification, ProposeCategories,
    RecordActivities, RecordActivity, RigAgentTool, SearchActivities,
};
use wealthfolio_core::accounts::{Account, TrackingMode};
use wealthfolio_core::activities::{Activity, ActivityStatus};
use wealthfolio_core::assets::{Asset, AssetKind, InstrumentType, QuoteMode};
use wealthfolio_core::settings::{Settings, SettingsServiceTrait, SettingsUpdate};
use wealthfolio_core::taxonomies::{
    AssetTaxonomyAssignment, Category, Taxonomy, TaxonomyWithCategories,
};
use wealthfolio_spending::activity_splits::ActivitySplit;
use wealthfolio_spending::cash_activities::model::CashFlowBucket;
use wealthfolio_spending::cash_activities::{CashActivity, SpendingContext};
use wealthfolio_spending::payees::{Payee, PayeeDirectory, PayeeSummary};

/// A JSON snapshot with sorted keys. wealthfolio-ai enables serde_json's
/// `preserve_order`, so keys would otherwise follow insertion order.
macro_rules! assert_sorted_json_snapshot {
    ($value:expr) => {
        insta::with_settings!({ sort_maps => true }, {
            insta::assert_json_snapshot!($value);
        })
    };
}

fn fixture_account(id: &str, name: &str, account_type: &str, currency: &str) -> Account {
    let ts = NaiveDate::from_ymd_opt(2024, 1, 1)
        .unwrap()
        .and_hms_opt(0, 0, 0)
        .unwrap();
    Account {
        id: id.to_string(),
        name: name.to_string(),
        account_type: account_type.to_string(),
        group: None,
        currency: currency.to_string(),
        is_default: false,
        is_active: true,
        created_at: ts,
        updated_at: ts,
        platform_id: None,
        account_number: None,
        meta: None,
        provider: None,
        provider_account_id: None,
        is_archived: false,
        tracking_mode: TrackingMode::Transactions,
    }
}

/// Mock environment with two seeded accounts; everything else default.
fn env() -> Arc<MockEnvironment> {
    let mut env = MockEnvironment::new();
    env.account_service = Arc::new(MockAccountService {
        accounts: vec![
            fixture_account("acc-1", "Brokerage", "SECURITIES", "USD"),
            fixture_account("acc-2", "Savings", "CASH", "EUR"),
        ],
    });
    Arc::new(env)
}

/// Call a migrated tool exactly as a rig agent would — through the
/// `RigAgentTool` adapter, with parsed JSON arguments —
/// normalized to the same `{"ok"|"err"}` shape as `call_json`.
async fn call_json_dyn(
    tool: impl AgentTool + 'static,
    env: Arc<MockEnvironment>,
    args: serde_json::Value,
) -> serde_json::Value {
    let direct = tool
        .call(env.clone(), args.clone())
        .await
        .map(|result| result.content)
        .map_err(|error| error.to_string());
    let adapter = RigAgentTool::new(Arc::new(tool), env);
    let adapted = adapter.call(args).await;
    assert_eq!(
        adapted.as_ref().map_err(ToString::to_string),
        direct.as_ref().map_err(Clone::clone),
        "Rig adapter must preserve the catalog result"
    );
    match adapted {
        Ok(output) => serde_json::json!({
            "ok": output
        }),
        Err(e) => {
            let msg = e.to_string();
            serde_json::json!({ "err": msg })
        }
    }
}

macro_rules! output_test_dyn {
    ($test_name:ident, $tool:expr, $args:tt) => {
        #[tokio::test]
        async fn $test_name() {
            let result = call_json_dyn($tool, env(), serde_json::json!($args)).await;
            assert_sorted_json_snapshot!(result);
        }
    };
}

/// Like `output_test_dyn!` but with an explicit (seeded) environment.
macro_rules! output_test_dyn_env {
    ($test_name:ident, $tool:expr, $env:expr, $args:tt) => {
        #[tokio::test]
        async fn $test_name() {
            let result = call_json_dyn($tool, $env, serde_json::json!($args)).await;
            assert_sorted_json_snapshot!(result);
        }
    };
}

output_test_dyn!(output_get_accounts, GetAccounts, {});
output_test_dyn!(
    output_get_accounts_compact,
    GetAccounts,
    { "displayMode": "compact" }
);
output_test_dyn!(output_get_cash_balances, GetCashBalances, {});
output_test_dyn!(output_get_holdings, GetHoldings, {});
output_test_dyn!(
    output_get_holdings_scoped,
    GetHoldings,
    { "accountId": "acc-1", "viewMode": "table" }
);
output_test_dyn!(output_get_asset_allocation, GetAssetAllocation, {});
output_test_dyn!(
    output_get_asset_allocation_by_sector,
    GetAssetAllocation,
    { "groupBy": "sector" }
);
output_test_dyn!(
    output_get_asset_allocation_by_region,
    GetAssetAllocation,
    { "groupBy": "region" }
);
output_test_dyn!(
    output_get_asset_allocation_by_risk,
    GetAssetAllocation,
    { "groupBy": "risk" }
);
output_test_dyn!(
    output_get_asset_allocation_invalid_group_by,
    GetAssetAllocation,
    { "groupBy": "invalid" }
);
output_test_dyn!(
    output_get_asset_allocation_drill_down,
    GetAssetAllocation,
    { "groupBy": "sector", "taxonomyId": "industries_gics", "categoryId": "TECHNOLOGY" }
);
output_test_dyn!(
    output_get_performance,
    GetPerformance,
    { "period": "1Y" }
);
output_test_dyn!(
    output_get_performance_scoped,
    GetPerformance,
    { "accountId": "acc-1", "period": "1M" }
);
output_test_dyn!(
    output_get_valuation_history,
    GetValuationHistory,
    { "startDate": "2024-01-01", "endDate": "2024-03-01" }
);
output_test_dyn!(
    output_get_valuation_history_scoped,
    GetValuationHistory,
    { "accountId": "acc-1", "startDate": "2024-01-01", "endDate": "2024-12-31" }
);
output_test_dyn!(
    output_search_activities,
    SearchActivities,
    { "dateFrom": "2024-01-01", "dateTo": "2024-12-31" }
);
output_test_dyn!(
    output_search_activities_filtered,
    SearchActivities,
    { "activityType": "DIVIDEND", "dateFrom": "2024-01-01", "pageSize": 25 }
);
output_test_dyn!(
    output_search_activities_invalid_date,
    SearchActivities,
    { "dateFrom": "2024-13-01" }
);
output_test_dyn!(output_get_income, GetIncome, { "period": "ALL" });
output_test_dyn!(output_get_income_default, GetIncome, {});
output_test_dyn!(output_get_goals, GetGoals, {});
output_test_dyn!(output_get_health_status, GetHealthStatus, {});
output_test_dyn!(
    output_get_health_status_refresh,
    GetHealthStatus,
    { "refresh": true }
);

/// A currency override must be a three-letter code, and a rate only applies
/// between two currencies.
#[tokio::test]
async fn record_activity_rejects_a_bad_currency_and_a_same_currency_rate() {
    let errors = |result: &serde_json::Value| -> Vec<String> {
        result["ok"]["validation"]["errors"]
            .as_array()
            .unwrap()
            .iter()
            .map(|error| error["field"].as_str().unwrap().to_string())
            .collect()
    };
    let deposit = |extra: serde_json::Value| {
        let mut args = serde_json::json!({
            "activityType": "DEPOSIT", "activityDate": "2026-01-17", "amount": 100.0
        });
        args.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        args
    };

    let named = call_json_dyn(
        RecordActivity,
        single_account_env(),
        deposit(serde_json::json!({ "currency": "us dollars" })),
    )
    .await;
    assert_eq!(errors(&named), vec!["currency"], "{named}");
    assert_eq!(named["ok"]["validation"]["isValid"], false);
    assert_eq!(named["ok"]["draft"]["currency"], "USD", "{named}");

    let same = call_json_dyn(
        RecordActivity,
        single_account_env(),
        deposit(serde_json::json!({ "fxRate": 1.08 })),
    )
    .await;
    assert_eq!(errors(&same), vec!["fx_rate"], "{same}");
    assert_eq!(same["ok"]["validation"]["isValid"], false);
}

/// A refresh within a minute of the last run returns that run; an older one
/// runs the checks again (the mock run reports INFO).
#[tokio::test]
async fn health_refresh_reuses_a_run_from_the_last_minute() {
    let env_with_run_at = |checked_at: DateTime<Utc>| {
        let mut status = wealthfolio_core::health::HealthStatus::healthy();
        status.overall_severity = wealthfolio_core::health::Severity::Warning;
        status.checked_at = checked_at;
        let mut env = MockEnvironment::new();
        env.health_service = Arc::new(MockHealthService {
            cached_status: Some(status),
            ..Default::default()
        });
        Arc::new(env)
    };
    let refresh = serde_json::json!({ "refresh": true });

    let recent = call_json_dyn(
        GetHealthStatus,
        env_with_run_at(Utc::now()),
        refresh.clone(),
    )
    .await;
    assert_eq!(recent["ok"]["overallSeverity"], "WARNING", "{recent}");

    let old = Utc::now() - chrono::Duration::minutes(2);
    let rerun = call_json_dyn(GetHealthStatus, env_with_run_at(old), refresh).await;
    assert_eq!(rerun["ok"]["overallSeverity"], "INFO", "{rerun}");
}

/// Two refreshes at once run the checks once: the second waits for the first
/// and returns its run.
#[tokio::test]
async fn concurrent_health_refreshes_run_the_checks_once() {
    let health = Arc::new(MockHealthService::default());
    let mut env = MockEnvironment::new();
    env.health_service = health.clone();
    let env = Arc::new(env);
    let refresh = serde_json::json!({ "refresh": true });

    let (first, second) = tokio::join!(
        call_json_dyn(GetHealthStatus, env.clone(), refresh.clone()),
        call_json_dyn(GetHealthStatus, env, refresh),
    );
    assert_eq!(first["ok"]["overallSeverity"], "INFO", "{first}");
    assert_eq!(second["ok"]["overallSeverity"], "INFO", "{second}");
    assert_eq!(health.runs.load(std::sync::atomic::Ordering::SeqCst), 1);
}
output_test_dyn!(output_list_asset_taxonomies, ListAssetTaxonomies, {});
output_test_dyn!(
    output_get_asset_taxonomy_assignments,
    GetAssetTaxonomyAssignments,
    { "assetQuery": "AAPL" }
);
output_test_dyn!(
    output_list_categorization_context,
    ListCategorizationContext,
    {}
);

// ---------------------------------------------------------------------------
// Classification fixtures (seeded envs) — pin the asset-resolution and
// taxonomy-filtering behaviors that used to be covered by inline unit tests
// in `crates/ai/src/tools/asset_classification.rs`.
// ---------------------------------------------------------------------------

fn fixture_ts() -> chrono::NaiveDateTime {
    NaiveDate::from_ymd_opt(2024, 1, 1)
        .unwrap()
        .and_hms_opt(0, 0, 0)
        .unwrap()
}

fn fixture_asset(
    id: &str,
    display_code: &str,
    symbol: &str,
    exchange_mic: Option<&str>,
    name: &str,
    is_active: bool,
) -> Asset {
    Asset {
        id: id.to_string(),
        kind: AssetKind::Investment,
        name: Some(name.to_string()),
        display_code: Some(display_code.to_string()),
        is_active,
        quote_mode: QuoteMode::Market,
        quote_ccy: "USD".to_string(),
        instrument_type: Some(InstrumentType::Equity),
        instrument_symbol: Some(symbol.to_string()),
        instrument_exchange_mic: exchange_mic.map(str::to_string),
        created_at: fixture_ts(),
        updated_at: fixture_ts(),
        ..Default::default()
    }
}

fn fixture_taxonomy(
    id: &str,
    name: &str,
    scope: &str,
    categories: Vec<Category>,
) -> TaxonomyWithCategories {
    TaxonomyWithCategories {
        taxonomy: Taxonomy {
            id: id.to_string(),
            name: name.to_string(),
            color: "#2563eb".to_string(),
            description: None,
            is_system: false,
            is_single_select: false,
            sort_order: 1,
            created_at: fixture_ts(),
            updated_at: fixture_ts(),
            scope: scope.to_string(),
        },
        categories,
    }
}

fn fixture_category(taxonomy_id: &str, id: &str, name: &str) -> Category {
    Category {
        id: id.to_string(),
        taxonomy_id: taxonomy_id.to_string(),
        parent_id: None,
        name: name.to_string(),
        key: name.to_lowercase().replace(' ', "_"),
        color: "#64748b".to_string(),
        description: None,
        sort_order: 1,
        created_at: fixture_ts(),
        updated_at: fixture_ts(),
        icon: None,
    }
}

fn fixture_child_category(taxonomy_id: &str, id: &str, parent_id: &str, name: &str) -> Category {
    Category {
        parent_id: Some(parent_id.to_string()),
        ..fixture_category(taxonomy_id, id, name)
    }
}

fn fixture_assignment(
    id: &str,
    asset_id: &str,
    taxonomy_id: &str,
    category_id: &str,
    weight: i32,
    source: &str,
) -> AssetTaxonomyAssignment {
    AssetTaxonomyAssignment {
        id: id.to_string(),
        asset_id: asset_id.to_string(),
        taxonomy_id: taxonomy_id.to_string(),
        category_id: category_id.to_string(),
        weight,
        source: source.to_string(),
        created_at: fixture_ts(),
        updated_at: fixture_ts(),
    }
}

/// Env seeded with active/inactive assets (including ambiguous tickers and
/// names), two asset-scoped taxonomies that share a category ID, one
/// activity-scoped taxonomy, and assignments for AAPL in both asset
/// taxonomies.
fn classification_env() -> Arc<MockEnvironment> {
    let mut env = MockEnvironment::new();
    env.asset_service = Arc::new(MockAssetService {
        assets: vec![
            fixture_asset(
                "asset-aapl",
                "AAPL",
                "AAPL",
                Some("XNAS"),
                "Apple Inc.",
                true,
            ),
            fixture_asset(
                "asset-aple",
                "APLE",
                "APLE",
                Some("XNYS"),
                "Apple Hospitality REIT",
                true,
            ),
            fixture_asset(
                "asset-shop",
                "SHOP",
                "SHOP",
                Some("XTSE"),
                "Shopify Inc.",
                true,
            ),
            fixture_asset(
                "asset-vt-xnas",
                "VT",
                "VT",
                Some("XNAS"),
                "Vanguard Total World Stock Index Fund ETF Shares",
                true,
            ),
            fixture_asset(
                "asset-vt-arcx",
                "VT",
                "VT",
                Some("ARCX"),
                "Vanguard Total World Stock Index Fund ETF Shares",
                true,
            ),
            fixture_asset(
                "asset-msft",
                "MSFT",
                "MSFT",
                Some("XNAS"),
                "Microsoft Corp.",
                false,
            ),
        ],
        ..Default::default()
    });
    env.taxonomy_service = Arc::new(MockTaxonomyService {
        taxonomies: vec![
            fixture_taxonomy(
                "asset-tax",
                "Asset Class",
                "asset",
                vec![
                    fixture_category("asset-tax", "equity", "Equity"),
                    fixture_child_category("asset-tax", "equity-us", "equity", "US Equity"),
                    fixture_category("asset-tax", "cash", "Cash"),
                ],
            ),
            fixture_taxonomy(
                "factor-tax",
                "Factors",
                "asset",
                // Same category ID as asset-tax's "equity" on purpose:
                // assignment enrichment must resolve by (taxonomy, category).
                vec![fixture_category("factor-tax", "equity", "Value")],
            ),
            fixture_taxonomy(
                "activity-tax",
                "Spending",
                "activity",
                vec![fixture_category("activity-tax", "food", "Food")],
            ),
        ],
        assignments: vec![
            fixture_assignment(
                "assignment-1",
                "asset-aapl",
                "asset-tax",
                "equity",
                10000,
                "manual",
            ),
            fixture_assignment(
                "assignment-2",
                "asset-aapl",
                "factor-tax",
                "equity",
                10000,
                "ai",
            ),
        ],
    });
    Arc::new(env)
}

output_test_dyn_env!(
    output_list_asset_taxonomies_seeded_summaries,
    ListAssetTaxonomies,
    classification_env(),
    {}
);
output_test_dyn_env!(
    output_list_asset_taxonomies_seeded_root_categories,
    ListAssetTaxonomies,
    classification_env(),
    { "taxonomyId": "asset-tax", "includeCategories": true }
);
output_test_dyn_env!(
    output_list_asset_taxonomies_seeded_all_categories,
    ListAssetTaxonomies,
    classification_env(),
    { "taxonomyName": "Asset Class", "includeCategories": true, "categoryDepth": "all" }
);
output_test_dyn_env!(
    output_list_asset_taxonomies_invalid_depth,
    ListAssetTaxonomies,
    classification_env(),
    { "taxonomyId": "asset-tax", "includeCategories": true, "categoryDepth": "bogus" }
);
output_test_dyn_env!(
    output_list_asset_taxonomies_unknown_taxonomy,
    ListAssetTaxonomies,
    classification_env(),
    { "taxonomyId": "missing-tax" }
);
output_test_dyn_env!(
    output_get_asset_taxonomy_assignments_filtered,
    GetAssetTaxonomyAssignments,
    classification_env(),
    { "assetQuery": "AAPL", "taxonomyId": "asset-tax" }
);
output_test_dyn_env!(
    output_get_asset_taxonomy_assignments_all_taxonomies,
    GetAssetTaxonomyAssignments,
    classification_env(),
    { "assetQuery": "asset-aapl" }
);
output_test_dyn_env!(
    output_get_asset_taxonomy_assignments_name_match,
    GetAssetTaxonomyAssignments,
    classification_env(),
    { "assetQuery": "Apple Inc." }
);
output_test_dyn_env!(
    output_get_asset_taxonomy_assignments_fuzzy_name,
    GetAssetTaxonomyAssignments,
    classification_env(),
    { "assetQuery": "Hospitality" }
);
output_test_dyn_env!(
    output_get_asset_taxonomy_assignments_provider_suffix,
    GetAssetTaxonomyAssignments,
    classification_env(),
    { "assetQuery": "SHOP.TO" }
);
output_test_dyn_env!(
    output_get_asset_taxonomy_assignments_symbol_mic,
    GetAssetTaxonomyAssignments,
    classification_env(),
    { "assetQuery": "VT XNAS" }
);
output_test_dyn_env!(
    output_get_asset_taxonomy_assignments_candidate_label,
    GetAssetTaxonomyAssignments,
    classification_env(),
    { "assetQuery": "VT - Vanguard Total World Stock Index Fund ETF Shares (mic: ARCX, currency: USD, id: asset-vt-arcx)" }
);
output_test_dyn_env!(
    output_get_asset_taxonomy_assignments_ambiguous_symbol,
    GetAssetTaxonomyAssignments,
    classification_env(),
    { "assetQuery": "VT" }
);
output_test_dyn_env!(
    output_get_asset_taxonomy_assignments_ambiguous_name,
    GetAssetTaxonomyAssignments,
    classification_env(),
    { "assetQuery": "Apple" }
);
output_test_dyn_env!(
    output_get_asset_taxonomy_assignments_inactive_asset,
    GetAssetTaxonomyAssignments,
    classification_env(),
    { "assetQuery": "MSFT" }
);
output_test_dyn_env!(
    output_get_asset_taxonomy_assignments_unknown_taxonomy,
    GetAssetTaxonomyAssignments,
    classification_env(),
    { "assetQuery": "AAPL", "taxonomyId": "missing-tax" }
);
output_test_dyn_env!(
    output_get_asset_taxonomy_assignments_empty_query,
    GetAssetTaxonomyAssignments,
    classification_env(),
    { "assetQuery": "  " }
);

// ---------------------------------------------------------------------------
// Categorization-context fixtures (seeded env) — pin the deterministic
// rules/history pass through `list_categorization_context`.
// ---------------------------------------------------------------------------

fn fixture_cash_activity(
    id: &str,
    account_id: &str,
    activity_date: &str,
    notes: &str,
    assigned_category: Option<(&str, &str)>,
) -> CashActivity {
    let now = DateTime::parse_from_rfc3339("2024-01-01T00:00:00Z")
        .unwrap()
        .with_timezone(&Utc);
    let activity_date = DateTime::parse_from_rfc3339(activity_date)
        .unwrap()
        .with_timezone(&Utc);
    let assignments = assigned_category
        .map(|(taxonomy_id, category_id)| {
            vec![
                wealthfolio_spending::activity_assignments::ActivityTaxonomyAssignment {
                    id: format!("{id}-asg"),
                    activity_id: id.to_string(),
                    taxonomy_id: taxonomy_id.to_string(),
                    category_id: category_id.to_string(),
                    weight: 10_000,
                    source: "manual".to_string(),
                    created_at: now.naive_utc(),
                    updated_at: now.naive_utc(),
                },
            ]
        })
        .unwrap_or_default();
    CashActivity {
        activity: Activity {
            description: None,
            id: id.to_string(),
            account_id: account_id.to_string(),
            asset_id: None,
            activity_type: "WITHDRAWAL".to_string(),
            activity_type_override: None,
            source_type: None,
            subtype: None,
            status: ActivityStatus::Posted,
            activity_date,
            settlement_date: None,
            quantity: None,
            unit_price: None,
            amount: Some(Decimal::new(-1250, 2)),
            fee: None,
            tax: None,
            currency: "USD".to_string(),
            fx_rate: None,
            notes: Some(notes.to_string()),
            metadata: None,
            source_system: None,
            source_record_id: None,
            source_group_id: None,
            idempotency_key: None,
            import_run_id: None,
            is_user_modified: false,
            needs_review: false,
            created_at: now,
            updated_at: now,
        },
        cash_flow_bucket: CashFlowBucket::Spending,
        assignments,
        splits: Vec::new(),
        event_id: None,
        payee: None,
        imported_payee: None,
        payee_by_hand: false,
        payee_link: None,
        suggested_payee_name: None,
        transfer_link_status: None,
        // Matches the -12.50 posted withdrawal above. Unused by the parity
        // assertions, but the fixture should not claim a movement the activity
        // does not describe.
        net_amount: -12.5,
        net_amount_base: None,
        visible_spending_amount: 0.0,
        cash_balance: None,
        cash_balance_currency: None,
    }
}

/// Env seeded with one activity-scope taxonomy, one uncategorized cash row,
/// and one categorized row with the same normalized payee (history signal).
fn categorization_env() -> Arc<MockEnvironment> {
    let mut env = MockEnvironment::new();
    env.account_service = Arc::new(MockAccountService {
        accounts: vec![fixture_account("acc-1", "Brokerage", "SECURITIES", "USD")],
    });
    env.taxonomy_service = Arc::new(MockTaxonomyService {
        taxonomies: vec![fixture_taxonomy(
            "spending_categories",
            "Spending",
            "activity",
            vec![
                fixture_category("spending_categories", "cat-food", "Food"),
                fixture_child_category("spending_categories", "cat-coffee", "cat-food", "Coffee"),
            ],
        )],
        assignments: vec![],
    });
    env.cash_activity_service = Arc::new(MockCashActivityService {
        payees: Default::default(),
        context: Default::default(),
        usage: Vec::new(),
        items: vec![
            fixture_cash_activity(
                "cash-a",
                "acc-1",
                "2024-06-15T00:00:00Z",
                "SQ *COFFEE SHOP TORONTO",
                None,
            ),
            fixture_cash_activity(
                "cash-b",
                "acc-1",
                "2024-05-10T00:00:00Z",
                "SQ *COFFEE SHOP OTTAWA",
                Some(("spending_categories", "cat-coffee")),
            ),
        ],
        ..Default::default()
    });
    Arc::new(env)
}

#[tokio::test]
async fn incompatible_savings_rule_does_not_hide_compatible_rule_proposals() {
    use wealthfolio_agent_tools::tools::categorization_context::{
        compute_categorization_state, CategorizationFilters,
    };
    use wealthfolio_spending::categorization_rules::{CategorizationRule, RuleMatchType};

    let mut env = Arc::into_inner(categorization_env()).expect("only fixture owner");
    let now = Utc::now().naive_utc();
    env.categorization_rules_service = Arc::new(MockCategorizationRulesService {
        rules: [
            ("savings_categories", "cat-savings", 10),
            ("spending_categories", "cat-coffee", 1),
        ]
        .into_iter()
        .map(|(taxonomy, category, priority)| CategorizationRule {
            id: category.to_string(),
            name: category.to_string(),
            pattern: "COFFEE".to_string(),
            match_type: RuleMatchType::Contains,
            taxonomy_id: Some(taxonomy.to_string()),
            category_id: Some(category.to_string()),
            activity_type: None,
            amount_op: None,
            amount_value: None,
            amount_value2: None,
            priority,
            is_global: true,
            account_id: None,
            payee_id: None,
            match_payee_id: None,
            preset_id: None,
            preset_rule_key: None,
            preset_version: None,
            preset_modified: false,
            created_at: now,
            updated_at: now,
        })
        .collect(),
    });

    let state = compute_categorization_state(
        &env,
        CategorizationFilters {
            activity_ids: Some(vec!["cash-a".to_string()]),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(state.proposals.len(), 1);
    assert_eq!(state.proposals[0].activity_id, "cash-a");
    assert_eq!(state.proposals[0].category_id, "cat-coffee");
    assert_eq!(state.proposals[0].source, "rule");
    assert!(state.unproposed.is_empty());
}

/// The assistant picks rules as a run does: one that only sets a payee hides
/// no category rule, and one that matches a payee compares the payees shown,
/// so a merged one matches and one that is gone matches nothing.
#[tokio::test]
async fn rule_proposals_follow_the_payees_shown() {
    use wealthfolio_agent_tools::tools::categorization_context::{
        compute_categorization_state, CategorizationFilters,
    };
    use wealthfolio_spending::categorization_rules::{CategorizationRule, RuleMatchType};
    use wealthfolio_spending::payees::{Payee, PayeeDirectory, PayeeMerge, PayeeSummary};

    let payee = |id: &str| Payee {
        id: id.to_string(),
        name: id.to_string(),
        normalized_name: id.to_string(),
        brand_key: None,
        icon: None,
        color: None,
        created_at: Default::default(),
        updated_at: Default::default(),
    };
    let directory = PayeeDirectory::new(
        vec![payee("cafe"), payee("old-cafe")],
        &[PayeeMerge {
            source_id: "old-cafe".to_string(),
            target_id: "cafe".to_string(),
        }],
    );
    let rule = |id: &str, priority: i32| -> CategorizationRule {
        serde_json::from_value(serde_json::json!({
            "id": id, "name": id, "pattern": "COFFEE", "matchType": "contains",
            "taxonomyId": "spending_categories", "categoryId": "cat-coffee",
            "priority": priority, "isGlobal": true, "presetModified": false,
            "createdAt": "2026-01-01T00:00:00", "updatedAt": "2026-01-01T00:00:00"
        }))
        .expect("rule fixture")
    };

    for tested in ["cafe", "old-cafe", "gone"] {
        for only_sets in ["cafe", "old-cafe", "gone"] {
            let mut env = Arc::into_inner(categorization_env()).expect("only fixture owner");
            let mut row =
                fixture_cash_activity("cash-a", "acc-1", "2024-06-15T00:00:00Z", "COFFEE", None);
            row.payee = Some(PayeeSummary::from(&payee("cafe")));
            env.cash_activity_service = Arc::new(MockCashActivityService {
                context: Default::default(),
                items: vec![row],
                payees: directory.clone(),
                usage: Vec::new(),
            });
            let mut sets = rule("sets", 50);
            sets.taxonomy_id = None;
            sets.category_id = None;
            sets.payee_id = Some(only_sets.to_string());
            let mut matches = rule("matches", 10);
            matches.match_type = RuleMatchType::Payee;
            matches.match_payee_id = Some(tested.to_string());
            env.categorization_rules_service = Arc::new(MockCategorizationRulesService {
                rules: vec![sets, matches, rule("text", 1)],
            });

            let filters = CategorizationFilters {
                activity_ids: Some(vec!["cash-a".to_string()]),
                ..Default::default()
            };
            let state = compute_categorization_state(&env, filters).await.unwrap();
            let winner = if tested == "gone" { "text" } else { "matches" };
            assert_eq!(state.proposals.len(), 1);
            assert_eq!(
                state.proposals[0].explanation,
                format!("Matched rule \"{winner}\"."),
                "matches {tested}, sets {only_sets}"
            );
        }
    }
}

/// While Spending is off, the rule list names no payees.
#[tokio::test]
async fn rule_list_names_payees_only_while_spending_is_on() {
    use wealthfolio_agent_tools::tools::categorization_rules::ListCategorizationRules;
    use wealthfolio_spending::categorization_rules::CategorizationRule;

    let cafe = Payee {
        id: "cafe".to_string(),
        name: "Corner Cafe".to_string(),
        normalized_name: "corner cafe".to_string(),
        brand_key: None,
        icon: None,
        color: None,
        created_at: Default::default(),
        updated_at: Default::default(),
    };
    let rule: CategorizationRule = serde_json::from_value(serde_json::json!({
        "id": "r-1", "name": "Coffee", "pattern": "COFFEE", "matchType": "contains",
        "payeeId": "cafe", "priority": 10, "isGlobal": true, "presetModified": false,
        "createdAt": "2026-01-01T00:00:00", "updatedAt": "2026-01-01T00:00:00"
    }))
    .expect("rule fixture");

    for enabled in [true, false] {
        let mut env = Arc::into_inner(categorization_env()).expect("only fixture owner");
        env.cash_activity_service = Arc::new(MockCashActivityService {
            context: SpendingContext {
                enabled,
                ..Default::default()
            },
            items: vec![],
            usage: Vec::new(),
            payees: PayeeDirectory::new(vec![cafe.clone()], &[]),
        });
        env.categorization_rules_service = Arc::new(MockCategorizationRulesService {
            rules: vec![rule.clone()],
        });
        let listed = call_json_dyn(
            ListCategorizationRules,
            Arc::new(env),
            serde_json::json!({}),
        )
        .await;
        let name = &listed["ok"]["rules"][0]["payeeName"];
        if enabled {
            assert_eq!(name, "Corner Cafe");
        } else {
            assert!(name.is_null(), "payee name while Spending is off: {name}");
        }
    }
}

output_test_dyn_env!(
    output_list_categorization_context_seeded,
    ListCategorizationContext,
    categorization_env(),
    {}
);
output_test_dyn_env!(
    output_list_categorization_context_explicit_ids,
    ListCategorizationContext,
    categorization_env(),
    { "activityIds": ["cash-a"] }
);

/// Kind of a fixture row in [`categorization_env_with`].
#[derive(Clone, Copy, PartialEq)]
enum Row {
    /// Takes a category.
    Spending,
    /// Neutral transfer: takes no category.
    Transfer,
    /// Already split across categories: left as it is.
    Split,
}

/// Env whose search returns the given rows.
fn categorization_env_with(rows: &[(&str, Row)]) -> Arc<MockEnvironment> {
    let mut env = Arc::into_inner(categorization_env()).expect("only fixture owner");
    env.cash_activity_service = Arc::new(MockCashActivityService {
        payees: Default::default(),
        context: Default::default(),
        usage: Vec::new(),
        items: rows
            .iter()
            .map(|(id, kind)| {
                let mut row = fixture_cash_activity(
                    id,
                    "acc-1",
                    "2024-06-15T00:00:00Z",
                    &format!("PAYEE {id}"),
                    None,
                );
                match kind {
                    Row::Spending => {}
                    Row::Transfer => row.cash_flow_bucket = CashFlowBucket::Neutral,
                    Row::Split => {
                        let created = DateTime::<Utc>::from_timestamp(0, 0)
                            .expect("epoch is a valid timestamp")
                            .naive_utc();
                        row.splits.push(ActivitySplit {
                            id: format!("split-{id}"),
                            activity_id: id.to_string(),
                            taxonomy_id: "spending_categories".to_string(),
                            category_id: "dining".to_string(),
                            amount: Decimal::new(-1250, 2),
                            note: None,
                            sort_order: 0,
                            created_at: created,
                            updated_at: created,
                        });
                    }
                }
                row
            })
            .collect(),
        ..Default::default()
    });
    Arc::new(env)
}

/// Rows that take no category (neutral transfers) count toward `total` but
/// appear in neither list, so they never become "rows needing a choice" and a
/// batch made only of them renders no review widget.
#[tokio::test]
async fn neutral_rows_are_not_rows_needing_a_choice() {
    let only_neutral = categorization_env_with(&[("transfer", Row::Transfer)]);
    let context = call_json_dyn(
        ListCategorizationContext,
        only_neutral.clone(),
        serde_json::json!({ "status": "all" }),
    )
    .await;
    assert_eq!(context["ok"]["summary"]["total"], 1, "{context}");
    assert!(
        context["ok"]["nextStep"]
            .as_str()
            .is_some_and(|step| step.contains("no categorization widget")),
        "{context}"
    );
    let proposals = call_json_dyn(
        ProposeCategories,
        only_neutral,
        serde_json::json!({ "status": "all", "aiProposals": [] }),
    )
    .await;
    assert_eq!(proposals["ok"]["summary"]["total"], 1, "{proposals}");
    assert_eq!(proposals["ok"]["summary"]["unproposed"], 0, "{proposals}");

    let mixed = categorization_env_with(&[("transfer", Row::Transfer), ("unknown", Row::Spending)]);
    let proposals = call_json_dyn(
        ProposeCategories,
        mixed,
        serde_json::json!({ "status": "all", "aiProposals": [] }),
    )
    .await;
    assert_eq!(proposals["ok"]["summary"]["total"], 2, "{proposals}");
    assert_eq!(proposals["ok"]["summary"]["unproposed"], 1, "{proposals}");
    assert_eq!(
        proposals["ok"]["unproposed"].as_array().map(Vec::len),
        Some(1),
        "{proposals}"
    );
}

fn next_step_of(context: &serde_json::Value) -> String {
    context["ok"]["nextStep"]
        .as_str()
        .unwrap_or_default()
        .to_string()
}

/// A call that fills its limit with rows needing no category read only the
/// first matches, so the next step says later matches were not checked instead
/// of "none take a category". This holds for a search and for an id list longer
/// than the limit; an id list within the limit is read whole.
#[tokio::test]
async fn full_batch_of_neutral_rows_is_not_called_complete() {
    let env = categorization_env_with(&[
        ("transfer-1", Row::Transfer),
        ("transfer-2", Row::Transfer),
        ("transfer-3", Row::Transfer),
    ]);
    let next_step = |args: serde_json::Value| {
        let env = env.clone();
        async move { next_step_of(&call_json_dyn(ListCategorizationContext, env, args).await) }
    };

    let full = next_step(serde_json::json!({ "status": "all", "limit": 2 })).await;
    assert!(
        full.contains("None of the first 2 matching transactions"),
        "{full}"
    );
    assert!(full.contains("Later matches were not checked"), "{full}");

    let partial = next_step(serde_json::json!({ "status": "all", "limit": 4 })).await;
    assert!(partial.starts_with("None of the matching"), "{partial}");

    let cut_short = next_step(serde_json::json!({
        "status": "all",
        "limit": 2,
        "activityIds": ["transfer-1", "transfer-2", "transfer-3"]
    }))
    .await;
    assert!(
        cut_short.contains("None of the first 2 matching transactions"),
        "{cut_short}"
    );

    let read_whole = next_step(serde_json::json!({
        "status": "all",
        "limit": 2,
        "activityIds": ["transfer-1", "transfer-2"]
    }))
    .await;
    assert!(
        read_whole.starts_with("None of the matching"),
        "{read_whole}"
    );
}

/// Split rows are left as they are, so a full batch of them has a total of 0.
/// The next step still says later matches were not checked rather than "no
/// matching transactions were found".
#[tokio::test]
async fn full_batch_of_split_rows_is_not_called_empty() {
    let env = categorization_env_with(&[("split-1", Row::Split), ("split-2", Row::Split)]);

    let full = next_step_of(
        &call_json_dyn(
            ListCategorizationContext,
            env.clone(),
            serde_json::json!({ "status": "all", "limit": 2 }),
        )
        .await,
    );
    assert!(full.contains("2 are split transactions"), "{full}");
    assert!(full.contains("Later matches were not checked"), "{full}");

    let partial = next_step_of(
        &call_json_dyn(
            ListCategorizationContext,
            env,
            serde_json::json!({ "status": "all", "limit": 3 }),
        )
        .await,
    );
    assert!(partial.starts_with("No matching transactions"), "{partial}");
}

/// A call whose filters match no rows still returns the configured
/// categories, so the review card says "no transactions matched" rather than
/// "no spending taxonomies are configured".
#[tokio::test]
async fn no_matching_rows_still_return_the_configured_categories() {
    let mut env = Arc::into_inner(categorization_env()).expect("only fixture owner");
    env.cash_activity_service = Arc::new(MockCashActivityService::default());
    let env = Arc::new(env);
    for result in [
        call_json_dyn(
            ProposeCategories,
            env.clone(),
            serde_json::json!({ "aiProposals": [] }),
        )
        .await,
        call_json_dyn(ListCategorizationContext, env, serde_json::json!({})).await,
    ] {
        assert_eq!(result["ok"]["summary"]["total"], 0, "{result}");
        assert_eq!(
            result["ok"]["taxonomies"][0]["taxonomyId"], "spending_categories",
            "{result}"
        );
    }
}

fn corner_cafe() -> Payee {
    Payee {
        id: "p-cafe".into(),
        name: "Corner Cafe".into(),
        normalized_name: "corner cafe".into(),
        brand_key: None,
        icon: None,
        color: None,
        created_at: Default::default(),
        updated_at: Default::default(),
    }
}

/// A name its source gave is not the payee: the user may have cleared it, or
/// deleted the payee. The model still gets the name, as what it is.
#[tokio::test]
async fn an_imported_name_is_not_given_as_the_payee() {
    for (payee, shown) in [
        (
            Some(PayeeSummary::from(&corner_cafe())),
            Some("Corner Cafe"),
        ),
        (None, None),
    ] {
        let mut env = Arc::into_inner(categorization_env()).expect("only fixture owner");
        // The names differ, so the second row does not categorize the first.
        let items = [
            ("ALPHA SHOP", None),
            ("BETA STORE", Some(("spending_categories", "cat-food"))),
        ]
        .map(|(name, category)| {
            let day = "2024-06-15T00:00:00Z";
            let mut row = fixture_cash_activity(name, "acc-1", day, "", category);
            row.payee = payee.clone();
            row.imported_payee = Some(name.to_string());
            row
        });
        env.cash_activity_service = Arc::new(MockCashActivityService {
            items: items.to_vec(),
            ..Default::default()
        });
        let args = serde_json::json!({});
        let result = call_json_dyn(ListCategorizationContext, Arc::new(env), args).await;
        for (row, name) in [
            (&result["ok"]["unproposed"][0], "ALPHA SHOP"),
            (&result["ok"]["examples"][0], "BETA STORE"),
        ] {
            let imported = shown.is_none().then_some(name);
            assert_eq!(
                (row["payee"].as_str(), row["importedPayee"].as_str()),
                (shown, imported),
                "{result}"
            );
        }
    }
}

/// The payees are part of Spending, so none is listed while it is off.
#[tokio::test]
async fn payees_are_listed_only_while_spending_is_on() {
    for enabled in [true, false] {
        let mut env = Arc::into_inner(categorization_env()).expect("only fixture owner");
        env.cash_activity_service = Arc::new(MockCashActivityService {
            payees: PayeeDirectory::new(vec![corner_cafe()], &[]),
            context: SpendingContext {
                enabled,
                ..Default::default()
            },
            ..Default::default()
        });
        let args = serde_json::json!({});
        let result = call_json_dyn(ListCategorizationContext, Arc::new(env), args).await;
        let expected = match enabled {
            true => serde_json::json!([{ "id": "p-cafe", "name": "Corner Cafe" }]),
            false => serde_json::json!([]),
        };
        assert_eq!(result["ok"]["payees"], expected, "{result}");
        assert_eq!(result["ok"]["payeeCount"], usize::from(enabled));
    }
}

/// Settings that only answer the timezone.
struct TimezoneSettings(&'static str);

#[async_trait::async_trait]
impl SettingsServiceTrait for TimezoneSettings {
    fn get_settings(&self) -> wealthfolio_core::errors::Result<Settings> {
        Ok(Settings {
            timezone: self.0.to_string(),
            ..Settings::default()
        })
    }
    async fn update_settings(&self, _: &SettingsUpdate) -> wealthfolio_core::errors::Result<()> {
        unreachable!()
    }
    fn get_base_currency(&self) -> wealthfolio_core::errors::Result<Option<String>> {
        unreachable!()
    }
    fn is_auto_update_check_enabled(&self) -> wealthfolio_core::errors::Result<bool> {
        unreachable!()
    }
    fn is_sync_enabled(&self) -> wealthfolio_core::errors::Result<bool> {
        unreachable!()
    }
    fn get_setting_value(&self, _: &str) -> wealthfolio_core::errors::Result<Option<String>> {
        unreachable!()
    }
    async fn set_setting_value(&self, _: &str, _: &str) -> wealthfolio_core::errors::Result<()> {
        unreachable!()
    }
}

/// Plain YYYY-MM-DD bounds cover that day in the settings timezone. They
/// failed with "premature end of input" before. `cash-a` posted at
/// 2024-06-15T00:00Z: June 15 in UTC, June 14 in Toronto. Explicit IDs take
/// the path that filters dates in code (the mock search ignores them).
#[tokio::test]
async fn categorization_reads_plain_dates_as_local_days() {
    let env_in = |timezone: &'static str| {
        let mut env = Arc::into_inner(categorization_env()).expect("only fixture owner");
        env.settings_service = Arc::new(TimezoneSettings(timezone));
        Arc::new(env)
    };
    let filters = serde_json::json!({
        "activityIds": ["cash-a"],
        "status": "all",
        "startDate": "2024-06-15",
        "endDate": "2024-06-15",
    });
    let mut propose = filters.clone();
    propose["aiProposals"] = serde_json::json!([]);
    for (timezone, expected) in [("UTC", 1), ("America/Toronto", 0)] {
        for result in [
            call_json_dyn(ListCategorizationContext, env_in(timezone), filters.clone()).await,
            call_json_dyn(ProposeCategories, env_in(timezone), propose.clone()).await,
        ] {
            assert_eq!(
                result["ok"]["summary"]["total"], expected,
                "{timezone}: {result}"
            );
        }
    }
    let bad = call_json_dyn(
        ListCategorizationContext,
        categorization_env(),
        serde_json::json!({ "startDate": "Jan 1" }),
    )
    .await;
    assert!(
        bad["err"]
            .as_str()
            .is_some_and(|e| e.contains("startDate must be")),
        "{bad}"
    );
}

// ---------------------------------------------------------------------------
// Draft/suggest tool outputs (migrated from `crates/ai/src/tools/*.rs` inline
// tests). These pin the editable-draft behavior the assistant relies on.
// ---------------------------------------------------------------------------

/// Env with a single account so account auto-selection applies (the common
/// record_activity flow). No quote results, so symbols fall back to custom.
fn single_account_env() -> Arc<MockEnvironment> {
    let mut env = MockEnvironment::new();
    env.account_service = Arc::new(MockAccountService {
        accounts: vec![fixture_account("acc-1", "Main Broker", "SECURITIES", "USD")],
    });
    Arc::new(env)
}

output_test_dyn_env!(
    output_record_activity_buy,
    RecordActivity,
    single_account_env(),
    {
        "activityType": "BUY",
        "symbol": "AAPL",
        "activityDate": "2026-01-17",
        "quantity": 20.0,
        "unitPrice": 240.0
    }
);
output_test_dyn_env!(
    output_record_activity_deposit,
    RecordActivity,
    single_account_env(),
    { "activityType": "DEPOSIT", "activityDate": "2026-01-17", "amount": 5000.0 }
);
output_test_dyn_env!(
    output_record_activity_foreign_currency,
    RecordActivity,
    single_account_env(),
    {
        "activityType": "DEPOSIT",
        "activityDate": "2026-01-17",
        "amount": 1000.0,
        "currency": " eur ",
        "fxRate": 1.08
    }
);
output_test_dyn_env!(
    output_record_activity_dividend_drip,
    RecordActivity,
    single_account_env(),
    {
        "activityType": "DIVIDEND",
        "symbol": "VTI",
        "activityDate": "2026-01-17",
        "quantity": 2.0,
        "subtype": "DRIP"
    }
);
output_test_dyn_env!(
    output_record_activities_mixed,
    RecordActivities,
    single_account_env(),
    {
        "activities": [
            { "activityType": "DEPOSIT", "activityDate": "2026-01-17", "amount": 1000.0 },
            { "activityType": "DEPOSIT", "activityDate": "2026-01-17" }
        ]
    }
);

// prepare_asset_classification — reuse the seeded classification env.
output_test_dyn_env!(
    output_prepare_asset_classification_draft,
    PrepareAssetClassification,
    classification_env(),
    {
        "assetQuery": "AAPL",
        "taxonomyId": "asset-tax",
        "assignments": [
            { "categoryId": "equity", "weightBasisPoints": 6000, "sourceLabel": "Equity" },
            { "categoryId": "cash", "weightBasisPoints": 3000, "sourceLabel": "Cash" }
        ]
    }
);
output_test_dyn_env!(
    output_prepare_asset_classification_ambiguous,
    PrepareAssetClassification,
    classification_env(),
    {
        "assetQuery": "VT",
        "taxonomyId": "asset-tax",
        "assignments": [
            { "categoryId": "equity", "weightBasisPoints": 9000, "sourceLabel": "Equity" }
        ]
    }
);
output_test_dyn_env!(
    output_prepare_asset_classification_duplicate_error,
    PrepareAssetClassification,
    classification_env(),
    {
        "assetQuery": "AAPL",
        "taxonomyId": "asset-tax",
        "assignments": [
            { "categoryId": "equity", "weightBasisPoints": 5000, "sourceLabel": "Equity" },
            { "categoryId": "equity", "weightBasisPoints": 5000, "sourceLabel": "Equity" }
        ]
    }
);

/// Live model regression using only in-memory fixture services. No user data.
#[tokio::test]
#[ignore = "requires Ollama and WF_TEST_OLLAMA_MODEL"]
async fn live_ollama_each_assistant_tool() {
    use futures::StreamExt;
    use rig::{
        agent::MultiTurnStreamItem,
        http_client::ReqwestClient,
        message::ToolName,
        providers::ollama::wire::OllamaConfig,
        streaming::{Item, StreamEvent},
        tool::{DynamicTool, Tool, ToolContext, ToolOutput},
        AgentBuilder,
    };
    use std::sync::Mutex;
    use wealthfolio_ai::tools::{agent_catalog, ImportCsvTool};
    use wealthfolio_ai::types::MessageAttachment;
    let thinking = std::env::var("WF_TEST_OLLAMA_THINKING").as_deref() == Ok("true");
    let model = std::env::var("WF_TEST_OLLAMA_MODEL").expect("set model");
    let mut names: Vec<_> = agent_catalog()
        .iter()
        .map(|t| t.name().to_string())
        .collect();
    names.push("import_csv".into());
    let mut report = Vec::new();
    for name in names {
        let test_env = match name.as_str() {
            "create_categorization_rule"
            | "propose_transaction_categories"
            | "list_categorization_context" => categorization_env(),
            "prepare_asset_classification"
            | "get_asset_taxonomy_assignments"
            | "list_asset_taxonomies" => classification_env(),
            _ => env(),
        };
        let args = match name.as_str() {
            "record_activity" => {
                serde_json::json!({"activityType":"DEPOSIT","activityDate":"2024-06-15","amount":100,"account":"acc-1"})
            }
            "record_activities" => {
                serde_json::json!({"activities":[{"activityType":"DEPOSIT","activityDate":"2024-06-15","amount":100,"account":"acc-1"}]})
            }
            "create_categorization_rule" => {
                serde_json::json!({"pattern":"COFFEE","matchType":"contains","categoryKey":"coffee","taxonomyId":"spending_categories"})
            }
            "propose_transaction_categories" => {
                serde_json::json!({"activityIds":["cash-a"],"aiProposals":[{"activityId":"cash-a","taxonomyId":"spending_categories","categoryKey":"coffee","confidence":0.95}]})
            }
            "get_asset_taxonomy_assignments" => serde_json::json!({"assetQuery":"AAPL"}),
            "prepare_asset_classification" => {
                serde_json::json!({"assetQuery":"AAPL","taxonomyId":"asset-tax","assignments":[{"categoryId":"equity","weightBasisPoints":10000,"sourceLabel":"test"}]})
            }
            "get_performance" => serde_json::json!({"period":"ALL"}),
            "import_csv" => {
                serde_json::json!({"attachmentName":"deposits.csv","accountId":"acc-1"})
            }
            _ => serde_json::json!({}),
        };
        let observations = Arc::new(Mutex::new(Vec::<serde_json::Value>::new()));
        let mut tools = Vec::new();
        for tool in agent_catalog().iter() {
            let adapter = Arc::new(RigAgentTool::new(tool.clone(), test_env.clone()));
            let definition = adapter.definition();
            let tool_name = definition.name.clone();
            let observed = observations.clone();
            tools.push(DynamicTool::new(definition.name, definition.description, definition.parameters, move |args| {
                let adapter=adapter.clone(); let observed=observed.clone(); let tool_name=tool_name.clone();
                Box::pin(async move {
                    let result=adapter.call(args).await;
                    observed.lock().unwrap().push(serde_json::json!({"tool":tool_name,"ok":result.is_ok(),"result":result.as_ref().ok(),"error":result.as_ref().err().map(ToString::to_string)}));
                    result.map(ToolOutput::json)
                })
            }));
        }
        let csv = Arc::new(ImportCsvTool::new(
            test_env.clone(),
            "USD".into(),
            vec![MessageAttachment {
                name: "deposits.csv".into(),
                content_type: "text/csv".into(),
                data: "Date,Type,Amount\n2024-06-15,DEPOSIT,100\n".into(),
            }],
        ));
        let def = rig::completion::ToolDefinition::new(
            ToolName::new("import_csv").unwrap(),
            csv.description(),
            csv.parameters(),
        );
        let observed = observations.clone();
        tools.push(DynamicTool::new(def.name,def.description,def.parameters,move |args| {
            let csv=csv.clone();let observed=observed.clone();
            Box::pin(async move {
                let parsed=serde_json::from_value(args).map_err(rig::tool::ToolExecutionError::from_error)?;
                let result=csv.call(&mut ToolContext::new(), parsed).await.map_err(rig::tool::ToolExecutionError::from_error);
                observed.lock().unwrap().push(serde_json::json!({"tool":"import_csv","ok":result.is_ok(),"result":result.as_ref().ok(),"error":result.as_ref().err().map(ToString::to_string)}));
                result.map(|r| ToolOutput::json(serde_json::to_value(r).unwrap()))
            })
        }));
        let client = OllamaConfig::new().connect(ReqwestClient::from(wealthfolio_http::client()));
        let agent=AgentBuilder::new(client.native_completion(&model)).temperature(0.0)
            .preamble("You are testing tool integration against synthetic fixtures. Call the specifically requested tool once with the supplied arguments. Do not call other tools. After its response, briefly report the result and stop.")
            .additional_params(serde_json::json!({"think":thinking,"options":{"num_ctx":32768,"num_predict":1024}}))
            .dynamic_tools(tools).build();
        let prompt =
            format!("Call {name} with these arguments: {args}. Then briefly report its result.");
        let mut stream = agent.prompt(prompt).max_turns(2).stream();
        let mut text = String::new();
        let mut stream_error = None;
        let finished = tokio::time::timeout(std::time::Duration::from_secs(120), async {
            while let Some(item) = stream.next().await {
                match item {
                    Ok(MultiTurnStreamItem::StreamAssistantItem(Item::Event(
                        StreamEvent::Text { text: t, .. },
                    ))) => text.push_str(&t),
                    Err(e) => {
                        stream_error = Some(e.to_string());
                        break;
                    }
                    _ => {}
                }
            }
        })
        .await
        .is_ok();
        let calls = observations.lock().unwrap().clone();
        let target = calls.iter().find(|c| c["tool"] == name);
        let valid_result = target.is_some_and(|c| {
            let r = &c["result"];
            match name.as_str() {
                "record_activity" => r["validation"]["isValid"] == true,
                "record_activities" => r["validation"]["validRows"] == 1,
                "propose_transaction_categories" => {
                    r["summary"]["proposed"].as_u64().unwrap_or(0) > 0
                }
                "create_categorization_rule" | "prepare_asset_classification" => {
                    r["draftStatus"] == "draft"
                }
                _ => true,
            }
        });
        let passed = valid_result
            && calls.len() == 1
            && finished
            && stream_error.is_none()
            && !text.trim().is_empty()
            && target.is_some_and(|c| c["ok"] == true);
        println!(
            "{name}: {} (calls={}, final_text={}, timeout={})",
            if passed { "PASS" } else { "FAIL" },
            calls.len(),
            !text.trim().is_empty(),
            !finished
        );
        report.push(serde_json::json!({"tool":name,"passed":passed,"calls":calls,"streamError":stream_error,"timedOut":!finished,"hasFinalText":!text.trim().is_empty()}));
        std::fs::write(
            format!("/tmp/wealthfolio-ollama-all-tools-thinking-{thinking}.json"),
            serde_json::to_vec_pretty(&report).unwrap(),
        )
        .unwrap();
    }
    assert!(
        report.iter().all(|r| r["passed"] == true),
        "See /tmp/wealthfolio-ollama-all-tools.json for per-tool results"
    );
}
