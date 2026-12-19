//! Allocation drift tool: the user's allocation targets against their current
//! holdings, as the drift service computes them for the app's targets page.

use rust_decimal::prelude::ToPrimitive;
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use wealthfolio_core::accounts::AccountPurpose;
use wealthfolio_core::portfolio::allocation_targets::{
    AllocationTarget, DriftHoldingRow, DriftReport, DriftRow, DriftServiceTrait, DriftStatus,
};
use wealthfolio_core::portfolios::PortfolioServiceTrait;

use crate::constants::{MAX_ALLOCATION_TARGETS, MAX_HOLDINGS};
use crate::env::AgentEnvironment;
use crate::scope::AgentScope;
use crate::tool::{AgentTool, AgentToolAccess, AgentToolError, AgentToolResult};

/// Arguments for the get_allocation_drift tool.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GetAllocationDriftArgs {
    /// Target ID. Omit for every non-archived target.
    #[serde(default)]
    pub target_id: Option<String>,

    /// Add holding-level drift. Requires `target_id`.
    #[serde(default)]
    pub include_holdings: Option<bool>,
}

/// Drift of one category of a target.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DriftCategoryDto {
    pub category_id: String,
    pub category_name: String,
    pub current_pct: f64,
    pub target_pct: f64,
    pub drift_pct: f64,
    pub band_pct: f64,
    pub status: DriftStatus,
    pub value_delta: f64,
    pub is_required: bool,
    pub is_cash: bool,
}

/// Drift of one holding within a target.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DriftHoldingDto {
    pub symbol: String,
    pub name: String,
    pub category_name: String,
    pub value: f64,
    pub current_pct: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target_pct: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub drift_pct: Option<f64>,
}

/// One target and its drift.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TargetDriftDto {
    pub target_id: String,
    pub name: String,
    /// "all", "account" or "portfolio".
    pub scope: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scope_id: Option<String>,
    pub taxonomy_id: String,
    /// "absolute" or "hybrid".
    pub band_type: String,
    pub drift_band_pct: f64,
    pub total_value: f64,
    pub deployable_cash: f64,
    pub max_drift_pct: f64,
    pub out_of_band_count: usize,
    pub rows: Vec<DriftCategoryDto>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub holdings: Option<Vec<DriftHoldingDto>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub holdings_truncated: Option<bool>,
}

/// Output envelope for the allocation drift tool.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GetAllocationDriftOutput {
    /// Base currency of every value.
    pub currency: String,
    pub targets: Vec<TargetDriftDto>,
    /// Targets whose drift could not be computed, when listing every target.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub failed_targets: Vec<FailedTargetDto>,
    /// More non-archived targets exist than were returned.
    pub truncated: bool,
}

/// A target left out of a listing because its drift could not be computed.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FailedTargetDto {
    pub target_id: String,
    pub name: String,
    pub error: String,
}

/// Tool to compare allocation targets with current holdings.
pub struct GetAllocationDrift;

fn failed(error: impl std::fmt::Display) -> AgentToolError {
    AgentToolError::ExecutionFailed(error.to_string())
}

fn unavailable() -> AgentToolError {
    failed("Allocation targets are not available in this environment")
}

fn pct_from_bps(bps: i32) -> f64 {
    f64::from(bps) / 100.0
}

fn to_f64(value: Decimal) -> f64 {
    value.to_f64().unwrap_or(0.0)
}

fn category_dto(row: DriftRow) -> DriftCategoryDto {
    DriftCategoryDto {
        category_id: row.category_id,
        category_name: row.category_name,
        current_pct: pct_from_bps(row.current_bps),
        target_pct: pct_from_bps(row.target_bps),
        drift_pct: pct_from_bps(row.drift_bps),
        band_pct: pct_from_bps(row.effective_band_bps),
        status: row.status,
        value_delta: to_f64(row.value_delta),
        is_required: row.is_required,
        is_cash: row.is_cash,
    }
}

fn holding_dto(row: DriftHoldingRow) -> DriftHoldingDto {
    DriftHoldingDto {
        symbol: row.symbol,
        name: row.name,
        category_name: row.category_name,
        value: to_f64(row.value),
        current_pct: to_f64(row.current_pct.round_dp(2)),
        target_pct: row.target_pct.map(|pct| to_f64(pct.round_dp(2))),
        drift_pct: row.drift_bps.map(pct_from_bps),
    }
}

fn target_dto(target: &AllocationTarget, report: DriftReport) -> TargetDriftDto {
    // The drift service sorts holdings by largest drift first, so the cut
    // keeps the holdings furthest from their target.
    let (holdings, holdings_truncated) = match report.holdings {
        Some(holdings) => {
            let truncated = holdings.rows.len() > MAX_HOLDINGS;
            let rows = holdings
                .rows
                .into_iter()
                .take(MAX_HOLDINGS)
                .map(holding_dto)
                .collect();
            (Some(rows), Some(truncated))
        }
        None => (None, None),
    };

    TargetDriftDto {
        target_id: target.id.clone(),
        name: target.name.clone(),
        scope: target.scope_type.as_str().to_string(),
        scope_id: target.scope_id.clone().filter(|id| !id.is_empty()),
        taxonomy_id: target.taxonomy_id.clone(),
        band_type: target.band_type.as_str().to_string(),
        drift_band_pct: pct_from_bps(target.drift_band_bps),
        total_value: to_f64(report.total_value),
        deployable_cash: to_f64(report.deployable_cash),
        max_drift_pct: pct_from_bps(report.max_drift_bps),
        out_of_band_count: report.out_of_band_count,
        rows: report.rows.into_iter().map(category_dto).collect(),
        holdings,
        holdings_truncated,
    }
}

/// Drift of `target` on the accounts it covers: the same accounts the app's
/// targets page computes drift on.
async fn drift_report(
    target: &AllocationTarget,
    portfolio_service: &dyn PortfolioServiceTrait,
    drift_service: &dyn DriftServiceTrait,
    base_currency: &str,
    include_holdings: bool,
) -> wealthfolio_core::Result<DriftReport> {
    let scope = target.account_scope()?;
    let resolved = portfolio_service.resolve_account_scope_for_purpose(
        &scope,
        base_currency,
        AccountPurpose::Holdings,
    )?;
    if include_holdings {
        drift_service
            .get_drift_report_with_holdings_for_target(
                &target.id,
                &resolved.account_ids,
                base_currency,
                &resolved.scope_id,
            )
            .await
    } else {
        drift_service
            .get_drift_report_for_target(
                &target.id,
                &resolved.account_ids,
                base_currency,
                &resolved.scope_id,
            )
            .await
    }
}

#[async_trait::async_trait]
impl AgentTool for GetAllocationDrift {
    fn name(&self) -> &'static str {
        "get_allocation_drift"
    }

    fn description(&self) -> &'static str {
        "Compare the user's allocation targets with their current holdings. A target is a set of percentage weights over one taxonomy (for example asset classes), applied to all accounts, one account or one portfolio. For each category it returns targetPct, currentPct, driftPct (currentPct minus targetPct, positive means overweight), bandPct (how far the category may drift before it counts as off target; a 'hybrid' band is the larger of driftBandPct and a share of the category's target), status ('in_band', 'underweight', 'overweight', or 'not_targeted' for a held category without a target) and valueDelta (current value minus target value, positive means above target). outOfBandCount and maxDriftPct cover required categories outside their band and held categories without a target; an optional category (isRequired false) outside its band does not count. Values are a snapshot of current holdings at the latest prices, in the base currency. Omit targetId to get every non-archived target (up to 10); a target whose drift cannot be computed is listed in failedTargets with the reason, and the others are still returned. Pass targetId with includeHoldings true to also get holding-level drift (up to 100 holdings, largest drift first). An empty targets list without failedTargets means the user has no active (non-archived) targets; when failedTargets is present, those targets exist but their drift could not be computed. For the targets themselves (weights, bands and settings, without holdings), use get_allocation_targets; for the allocation without targets, use get_asset_allocation."
    }

    fn input_schema(&self) -> serde_json::Value {
        serde_json::json!({
            "type": "object",
            "properties": {
                "targetId": {
                    "type": ["string", "null"],
                    "description": "Allocation target ID from a previous response. Omit for every non-archived target."
                },
                "includeHoldings": {
                    "type": "boolean",
                    "description": "Also return holding-level drift. Requires targetId.",
                    "default": false
                }
            },
            "required": []
        })
    }

    fn required_scopes(&self) -> &'static [AgentScope] {
        &[AgentScope::HoldingsRead]
    }

    fn access_level(&self) -> AgentToolAccess {
        AgentToolAccess::Read
    }

    async fn call(
        &self,
        env: Arc<dyn AgentEnvironment>,
        args: serde_json::Value,
    ) -> Result<AgentToolResult, AgentToolError> {
        let args: GetAllocationDriftArgs = serde_json::from_value(args)?;
        let target_id = args
            .target_id
            .as_deref()
            .map(str::trim)
            .filter(|id| !id.is_empty());
        let include_holdings = args.include_holdings.unwrap_or(false);
        if include_holdings && target_id.is_none() {
            return Err(AgentToolError::InvalidInput(
                "includeHoldings needs a targetId; call without arguments first to list targets"
                    .to_string(),
            ));
        }

        let target_service = env.allocation_target_service().ok_or_else(unavailable)?;
        let drift_service = env.drift_service().ok_or_else(unavailable)?;

        let (targets, truncated) = match target_id {
            Some(id) => {
                let target = target_service
                    .get_target(id)
                    .map_err(failed)?
                    .ok_or_else(|| {
                        AgentToolError::InvalidInput(format!(
                        "allocation target '{id}' not found; call without targetId to list targets"
                    ))
                    })?;
                if target.archived_at.is_some() {
                    return Err(AgentToolError::InvalidInput(format!(
                        "allocation target '{id}' is archived; call without targetId to list active targets"
                    )));
                }
                (vec![target], false)
            }
            None => {
                let mut live: Vec<AllocationTarget> = target_service
                    .list_targets()
                    .map_err(failed)?
                    .into_iter()
                    .filter(|target| target.archived_at.is_none())
                    .collect();
                let truncated = live.len() > MAX_ALLOCATION_TARGETS;
                live.truncate(MAX_ALLOCATION_TARGETS);
                (live, truncated)
            }
        };

        let base_currency = env.base_currency();
        let portfolio_service = env.portfolio_service();
        let mut target_dtos = Vec::with_capacity(targets.len());
        let mut failed_targets = Vec::new();
        for target in &targets {
            let report = drift_report(
                target,
                portfolio_service.as_ref(),
                drift_service.as_ref(),
                &base_currency,
                include_holdings,
            )
            .await;
            match report {
                Ok(report) => target_dtos.push(target_dto(target, report)),
                // A target asked for by id fails the call; in a listing, one
                // broken target must not hide the others.
                Err(error) if target_id.is_some() => return Err(failed(error)),
                Err(error) => failed_targets.push(FailedTargetDto {
                    target_id: target.id.clone(),
                    name: target.name.clone(),
                    error: error.to_string(),
                }),
            }
        }

        let output = GetAllocationDriftOutput {
            currency: base_currency,
            targets: target_dtos,
            failed_targets,
            truncated,
        };
        Ok(AgentToolResult {
            content: serde_json::to_value(output)?,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;
    use wealthfolio_core::portfolio::allocation_targets::{
        AllocationTargetConstraint, AllocationTargetServiceTrait, AllocationTargetWeight, BandType,
        DriftHoldingsReport, DriftServiceTrait, NewAllocationTarget, NewAllocationTargetWeight,
        RebalanceGoal, SaveAllocationTargetResult, ScopeType, TriggerType,
    };
    use wealthfolio_core::portfolios::{
        AccountScope, NewPortfolio, PortfolioServiceTrait, PortfolioUpdate, PortfolioWithAccounts,
        ResolvedAccountScope,
    };

    fn target(id: &str, scope_type: ScopeType, scope_id: Option<&str>) -> AllocationTarget {
        AllocationTarget {
            id: id.to_string(),
            name: format!("Target {id}"),
            scope_type,
            scope_id: scope_id.map(str::to_string),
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

    fn archived(mut target: AllocationTarget) -> AllocationTarget {
        target.archived_at = Some("2026-01-01T00:00:00Z".to_string());
        target
    }

    fn holding_row(index: usize) -> DriftHoldingRow {
        DriftHoldingRow {
            id: format!("row-{index}"),
            holding_id: format!("holding-{index}"),
            asset_id: format!("asset-{index}"),
            account_id: "acc-1".to_string(),
            source_account_ids: Vec::new(),
            symbol: format!("SYM{index}"),
            name: format!("Security {index}"),
            exchange_mic: None,
            instrument_type: None,
            category_id: "EQUITY".to_string(),
            category_name: "Equity".to_string(),
            category_color: None,
            value: Decimal::from(1000),
            current_pct: Decimal::new(123456, 4),
            target_pct: Some(Decimal::from(10)),
            drift_bps: Some(235),
            is_unknown_category: false,
            is_cash: false,
        }
    }

    struct TargetService {
        targets: Vec<AllocationTarget>,
    }

    #[async_trait::async_trait]
    impl AllocationTargetServiceTrait for TargetService {
        fn get_target(&self, id: &str) -> wealthfolio_core::Result<Option<AllocationTarget>> {
            Ok(self.targets.iter().find(|target| target.id == id).cloned())
        }
        fn list_targets(&self) -> wealthfolio_core::Result<Vec<AllocationTarget>> {
            Ok(self.targets.clone())
        }
        fn list_weights_for_target(
            &self,
            _: &str,
        ) -> wealthfolio_core::Result<Vec<AllocationTargetWeight>> {
            unreachable!("weights are read by the drift service")
        }
        async fn create_target(
            &self,
            _: NewAllocationTarget,
        ) -> wealthfolio_core::Result<AllocationTarget> {
            unreachable!("read-only tool")
        }
        async fn update_target(
            &self,
            _: &str,
            _: NewAllocationTarget,
        ) -> wealthfolio_core::Result<AllocationTarget> {
            unreachable!("read-only tool")
        }
        async fn archive_target(&self, _: &str) -> wealthfolio_core::Result<AllocationTarget> {
            unreachable!("read-only tool")
        }
        async fn delete_target(&self, _: &str) -> wealthfolio_core::Result<()> {
            unreachable!("read-only tool")
        }
        async fn save_weights(
            &self,
            _: &str,
            _: Vec<NewAllocationTargetWeight>,
        ) -> wealthfolio_core::Result<Vec<AllocationTargetWeight>> {
            unreachable!("read-only tool")
        }
        async fn save_target_with_weights(
            &self,
            _: Option<String>,
            _: NewAllocationTarget,
            _: Vec<NewAllocationTargetWeight>,
        ) -> wealthfolio_core::Result<SaveAllocationTargetResult> {
            unreachable!("read-only tool")
        }
        fn list_target_constraints(
            &self,
            _: &str,
        ) -> wealthfolio_core::Result<Vec<AllocationTargetConstraint>> {
            unreachable!("constraints are not part of drift")
        }
        async fn save_target_constraints(
            &self,
            _: &str,
            _: Vec<AllocationTargetConstraint>,
        ) -> wealthfolio_core::Result<Vec<AllocationTargetConstraint>> {
            unreachable!("read-only tool")
        }
    }

    /// A drift call as the service received it.
    #[derive(Debug, Clone, PartialEq)]
    struct DriftCall {
        target_id: String,
        account_ids: Vec<String>,
        aggregated_account_id: String,
        include_holdings: bool,
    }

    #[derive(Default)]
    struct DriftService {
        holdings: usize,
        calls: Mutex<Vec<DriftCall>>,
    }

    impl DriftService {
        fn report(&self, call: DriftCall) -> DriftReport {
            let holdings = call.include_holdings.then(|| DriftHoldingsReport {
                target_id: call.target_id.clone(),
                total_value: Decimal::from(100000),
                base_currency: "USD".to_string(),
                rows: (0..self.holdings).map(holding_row).collect(),
            });
            let report = DriftReport {
                target_id: call.target_id.clone(),
                scope_type: ScopeType::All,
                scope_id: None,
                total_value: Decimal::from(100000),
                base_currency: "USD".to_string(),
                max_drift_bps: 650,
                out_of_band_count: 1,
                rows: vec![DriftRow {
                    category_id: "EQUITY".to_string(),
                    category_name: "Equity".to_string(),
                    color: "#000000".to_string(),
                    current_bps: 6650,
                    target_bps: 6000,
                    drift_bps: 650,
                    current_value: Decimal::from(66500),
                    target_value: Decimal::from(60000),
                    value_delta: Decimal::from(6500),
                    effective_band_bps: 500,
                    status: DriftStatus::Overweight,
                    is_required: true,
                    is_zero_current: false,
                    is_cash: false,
                }],
                holdings,
                deployable_cash: Decimal::from(2000),
            };
            self.calls.lock().expect("drift calls lock").push(call);
            report
        }

        fn calls(&self) -> Vec<DriftCall> {
            self.calls.lock().expect("drift calls lock").clone()
        }
    }

    #[async_trait::async_trait]
    impl DriftServiceTrait for DriftService {
        async fn get_drift_report_for_target(
            &self,
            target_id: &str,
            account_ids: &[String],
            _: &str,
            aggregated_account_id: &str,
        ) -> wealthfolio_core::Result<DriftReport> {
            Ok(self.report(DriftCall {
                target_id: target_id.to_string(),
                account_ids: account_ids.to_vec(),
                aggregated_account_id: aggregated_account_id.to_string(),
                include_holdings: false,
            }))
        }

        async fn get_drift_report_with_holdings_for_target(
            &self,
            target_id: &str,
            account_ids: &[String],
            _: &str,
            aggregated_account_id: &str,
        ) -> wealthfolio_core::Result<DriftReport> {
            Ok(self.report(DriftCall {
                target_id: target_id.to_string(),
                account_ids: account_ids.to_vec(),
                aggregated_account_id: aggregated_account_id.to_string(),
                include_holdings: true,
            }))
        }
    }

    /// Resolves the whole portfolio to two accounts, as the app would.
    #[derive(Default)]
    struct PortfolioService {
        purposes: Mutex<Vec<AccountPurpose>>,
    }

    #[async_trait::async_trait]
    impl PortfolioServiceTrait for PortfolioService {
        async fn create_portfolio(
            &self,
            _: NewPortfolio,
        ) -> wealthfolio_core::Result<PortfolioWithAccounts> {
            unreachable!("read-only tool")
        }
        async fn update_portfolio(
            &self,
            _: PortfolioUpdate,
        ) -> wealthfolio_core::Result<PortfolioWithAccounts> {
            unreachable!("read-only tool")
        }
        async fn delete_portfolio(&self, _: &str) -> wealthfolio_core::Result<()> {
            unreachable!("read-only tool")
        }
        fn get_portfolio(&self, _: &str) -> wealthfolio_core::Result<PortfolioWithAccounts> {
            unreachable!("scopes resolve through resolve_account_scope_for_purpose")
        }
        fn list_portfolios(&self) -> wealthfolio_core::Result<Vec<PortfolioWithAccounts>> {
            unreachable!("scopes resolve through resolve_account_scope_for_purpose")
        }
        fn resolve_account_filter(
            &self,
            _: &AccountScope,
        ) -> wealthfolio_core::Result<Vec<String>> {
            unreachable!("scopes resolve through resolve_account_scope_for_purpose")
        }
        fn resolve_account_scope_for_purpose(
            &self,
            filter: &AccountScope,
            base_currency: &str,
            purpose: AccountPurpose,
        ) -> wealthfolio_core::Result<ResolvedAccountScope> {
            self.purposes.lock().expect("purposes lock").push(purpose);
            let (scope_id, account_ids) = match filter {
                AccountScope::All => ("all".to_string(), vec!["acc-1", "acc-2"]),
                AccountScope::Account { account_id } => {
                    (format!("account:{account_id}"), vec![account_id.as_str()])
                }
                AccountScope::Portfolio { portfolio_id } => {
                    (format!("portfolio:{portfolio_id}"), vec!["acc-2"])
                }
                AccountScope::Accounts { .. } => unreachable!("targets never use ad-hoc lists"),
            };
            Ok(ResolvedAccountScope {
                scope_id,
                account_ids: account_ids.into_iter().map(str::to_string).collect(),
                base_currency: base_currency.to_string(),
            })
        }
    }

    struct TestEnv {
        targets: Option<Arc<TargetService>>,
        drift: Option<Arc<DriftService>>,
        portfolios: Arc<PortfolioService>,
    }

    impl TestEnv {
        fn new(targets: Vec<AllocationTarget>) -> Self {
            Self::with_holdings(targets, 0)
        }

        fn with_holdings(targets: Vec<AllocationTarget>, holdings: usize) -> Self {
            Self {
                targets: Some(Arc::new(TargetService { targets })),
                drift: Some(Arc::new(DriftService {
                    holdings,
                    ..DriftService::default()
                })),
                portfolios: Arc::new(PortfolioService::default()),
            }
        }

        fn drift_calls(&self) -> Vec<DriftCall> {
            self.drift
                .as_ref()
                .map(|drift| drift.calls())
                .unwrap_or_default()
        }
    }

    #[async_trait::async_trait]
    impl AgentEnvironment for TestEnv {
        fn base_currency(&self) -> String {
            "USD".to_string()
        }
        fn portfolio_service(&self) -> Arc<dyn PortfolioServiceTrait> {
            self.portfolios.clone()
        }
        fn allocation_target_service(&self) -> Option<Arc<dyn AllocationTargetServiceTrait>> {
            self.targets
                .clone()
                .map(|service| service as Arc<dyn AllocationTargetServiceTrait>)
        }
        fn drift_service(&self) -> Option<Arc<dyn DriftServiceTrait>> {
            self.drift
                .clone()
                .map(|service| service as Arc<dyn DriftServiceTrait>)
        }
        // Holdings, valuations and quotes are the drift service's business:
        // the tool itself must never reach them.
        crate::tools::test_support::unreachable_services!(@each
            account_service: dyn wealthfolio_core::accounts::AccountServiceTrait,
            activity_service: dyn wealthfolio_core::activities::ActivityServiceTrait,
            holdings_service: dyn wealthfolio_core::portfolio::holdings::HoldingsServiceTrait,
            valuation_service: dyn wealthfolio_core::portfolio::valuation::ValuationServiceTrait,
            goal_service: dyn wealthfolio_core::goals::GoalServiceTrait,
            settings_service: dyn wealthfolio_core::settings::SettingsServiceTrait,
            quote_service: dyn wealthfolio_core::quotes::QuoteServiceTrait,
            asset_service: dyn wealthfolio_core::assets::AssetServiceTrait,
            allocation_service: dyn wealthfolio_core::portfolio::allocation::AllocationServiceTrait,
            performance_service: dyn wealthfolio_core::portfolio::performance::PerformanceServiceTrait,
            income_service: dyn wealthfolio_core::portfolio::income::IncomeServiceTrait,
            health_service: dyn wealthfolio_core::health::HealthServiceTrait,
            taxonomy_service: dyn wealthfolio_core::taxonomies::TaxonomyServiceTrait,
            net_worth_service: dyn wealthfolio_core::portfolio::net_worth::NetWorthServiceTrait,
            contribution_limit_service: dyn wealthfolio_core::limits::ContributionLimitServiceTrait,
            cash_activity_service: dyn wealthfolio_spending::cash_activities::CashActivityServiceTrait,
            categorization_rules_service: dyn wealthfolio_spending::categorization_rules::CategorizationRulesServiceTrait,
            budget_service: dyn wealthfolio_spending::budget::BudgetServiceTrait,
            spending_events_service: dyn wealthfolio_spending::events::EventsServiceTrait,
            spending_analytics_service: dyn wealthfolio_spending::analytics::AnalyticsServiceTrait,
            spending_insight_service: dyn wealthfolio_spending::insight::InsightServiceTrait,
        );
    }

    async fn call(
        env: &Arc<TestEnv>,
        args: serde_json::Value,
    ) -> Result<serde_json::Value, AgentToolError> {
        GetAllocationDrift
            .call(env.clone(), args)
            .await
            .map(|result| result.content)
    }

    #[tokio::test]
    async fn renders_the_drift_report_in_percent() {
        let env = Arc::new(TestEnv::new(vec![target("t-1", ScopeType::All, None)]));
        let output = call(&env, serde_json::json!({}))
            .await
            .expect("drift output");

        assert_eq!(
            output,
            serde_json::json!({
                "currency": "USD",
                "truncated": false,
                "targets": [{
                    "targetId": "t-1",
                    "name": "Target t-1",
                    "scope": "all",
                    "taxonomyId": "asset_classes",
                    "bandType": "absolute",
                    "driftBandPct": 5.0,
                    "totalValue": 100000.0,
                    "deployableCash": 2000.0,
                    "maxDriftPct": 6.5,
                    "outOfBandCount": 1,
                    "rows": [{
                        "categoryId": "EQUITY",
                        "categoryName": "Equity",
                        "currentPct": 66.5,
                        "targetPct": 60.0,
                        "driftPct": 6.5,
                        "bandPct": 5.0,
                        "status": "overweight",
                        "valueDelta": 6500.0,
                        "isRequired": true,
                        "isCash": false
                    }]
                }]
            })
        );
        assert_eq!(
            env.drift_calls(),
            vec![DriftCall {
                target_id: "t-1".to_string(),
                account_ids: vec!["acc-1".to_string(), "acc-2".to_string()],
                aggregated_account_id: "all".to_string(),
                include_holdings: false,
            }]
        );
    }

    #[tokio::test]
    async fn computes_drift_on_the_accounts_the_target_covers() {
        let env = Arc::new(TestEnv::new(vec![
            target("t-account", ScopeType::Account, Some("acc-1")),
            target("t-portfolio", ScopeType::Portfolio, Some("pf-1")),
        ]));
        call(&env, serde_json::json!({}))
            .await
            .expect("drift output");

        let calls = env.drift_calls();
        assert_eq!(calls.len(), 2);
        assert_eq!(calls[0].account_ids, vec!["acc-1".to_string()]);
        assert_eq!(calls[0].aggregated_account_id, "account:acc-1");
        assert_eq!(calls[1].account_ids, vec!["acc-2".to_string()]);
        assert_eq!(calls[1].aggregated_account_id, "portfolio:pf-1");
        assert!(env
            .portfolios
            .purposes
            .lock()
            .expect("purposes lock")
            .iter()
            .all(|purpose| *purpose == AccountPurpose::Holdings));
    }

    #[tokio::test]
    async fn archived_targets_are_left_out_and_refused_by_id() {
        let env = Arc::new(TestEnv::new(vec![
            archived(target("t-old", ScopeType::All, None)),
            target("t-live", ScopeType::All, None),
        ]));
        let output = call(&env, serde_json::json!({}))
            .await
            .expect("drift output");
        let ids: Vec<&str> = output["targets"]
            .as_array()
            .expect("targets array")
            .iter()
            .filter_map(|target| target["targetId"].as_str())
            .collect();
        assert_eq!(ids, vec!["t-live"]);

        let error = call(&env, serde_json::json!({ "targetId": "t-old" }))
            .await
            .expect_err("an archived target is refused");
        assert!(
            matches!(&error, AgentToolError::InvalidInput(message) if message.contains("archived")),
            "unexpected error: {error}"
        );
    }

    #[tokio::test]
    async fn a_broken_target_does_not_hide_the_others_in_a_listing() {
        // A scoped target without a scope_id cannot be resolved to accounts.
        let env = Arc::new(TestEnv::new(vec![
            target("t-broken", ScopeType::Account, None),
            target("t-live", ScopeType::All, None),
        ]));
        let output = call(&env, serde_json::json!({}))
            .await
            .expect("drift output");

        assert_eq!(output["targets"][0]["targetId"], "t-live");
        assert_eq!(output["targets"].as_array().map(Vec::len), Some(1));
        assert_eq!(
            output["failedTargets"],
            serde_json::json!([{
                "targetId": "t-broken",
                "name": "Target t-broken",
                "error": "Invalid input: Allocation target t-broken is missing scope_id for scoped drift"
            }])
        );
        let calls = env.drift_calls();
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].target_id, "t-live");
    }

    #[tokio::test]
    async fn a_broken_target_asked_for_by_id_fails_the_call() {
        let env = Arc::new(TestEnv::new(vec![target(
            "t-broken",
            ScopeType::Account,
            None,
        )]));
        let error = call(&env, serde_json::json!({ "targetId": "t-broken" }))
            .await
            .expect_err("a broken target asked for by id is an error");
        assert!(
            matches!(&error, AgentToolError::ExecutionFailed(message)
                if message.contains("missing scope_id")),
            "unexpected error: {error}"
        );
    }

    #[tokio::test]
    async fn an_unknown_target_is_a_clear_error() {
        let env = Arc::new(TestEnv::new(vec![target("t-1", ScopeType::All, None)]));
        let error = call(&env, serde_json::json!({ "targetId": "missing" }))
            .await
            .expect_err("an unknown target is refused");
        assert!(
            matches!(&error, AgentToolError::InvalidInput(message)
                if message.contains("'missing' not found")),
            "unexpected error: {error}"
        );
        assert!(env.drift_calls().is_empty());
    }

    #[tokio::test]
    async fn holdings_need_a_target_id() {
        let env = Arc::new(TestEnv::new(vec![target("t-1", ScopeType::All, None)]));
        let error = call(&env, serde_json::json!({ "includeHoldings": true }))
            .await
            .expect_err("holdings without a target are refused");
        assert!(matches!(error, AgentToolError::InvalidInput(_)));
        assert!(env.drift_calls().is_empty());
    }

    #[tokio::test]
    async fn listing_stops_at_the_target_limit() {
        let targets = (0..=MAX_ALLOCATION_TARGETS)
            .map(|index| target(&format!("t-{index}"), ScopeType::All, None))
            .collect();
        let env = Arc::new(TestEnv::new(targets));
        let output = call(&env, serde_json::json!({}))
            .await
            .expect("drift output");

        assert_eq!(output["truncated"], true);
        assert_eq!(
            output["targets"].as_array().map(Vec::len),
            Some(MAX_ALLOCATION_TARGETS)
        );
        assert_eq!(env.drift_calls().len(), MAX_ALLOCATION_TARGETS);
    }

    #[tokio::test]
    async fn holdings_are_bounded_and_flagged() {
        let env = Arc::new(TestEnv::with_holdings(
            vec![target("t-1", ScopeType::All, None)],
            MAX_HOLDINGS + 1,
        ));
        let output = call(
            &env,
            serde_json::json!({ "targetId": "t-1", "includeHoldings": true }),
        )
        .await
        .expect("drift output");

        let target = &output["targets"][0];
        assert_eq!(target["holdingsTruncated"], true);
        assert_eq!(
            target["holdings"].as_array().map(Vec::len),
            Some(MAX_HOLDINGS)
        );
        assert_eq!(
            target["holdings"][0],
            serde_json::json!({
                "symbol": "SYM0",
                "name": "Security 0",
                "categoryName": "Equity",
                "value": 1000.0,
                "currentPct": 12.35,
                "targetPct": 10.0,
                "driftPct": 2.35
            })
        );
        assert!(env.drift_calls()[0].include_holdings);
    }

    #[tokio::test]
    async fn an_environment_without_targets_says_so() {
        let env = Arc::new(TestEnv {
            targets: None,
            drift: None,
            portfolios: Arc::new(PortfolioService::default()),
        });
        let error = call(&env, serde_json::json!({}))
            .await
            .expect_err("no target service");
        assert!(
            matches!(&error, AgentToolError::ExecutionFailed(message)
                if message.contains("not available")),
            "unexpected error: {error}"
        );
    }
}
