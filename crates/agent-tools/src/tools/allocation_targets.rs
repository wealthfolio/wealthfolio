//! Allocation targets tool: the user's allocation targets as they defined
//! them, without reading holdings, prices or values.

use rust_decimal::prelude::ToPrimitive;
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use wealthfolio_core::portfolio::allocation_targets::{
    is_targetable_category, AllocationTarget, AllocationTargetServiceTrait, BandType,
};
use wealthfolio_core::taxonomies::{Category, TaxonomyServiceTrait};

use crate::constants::MAX_ALLOCATION_TARGETS;
use crate::env::AgentEnvironment;
use crate::scope::AgentScope;
use crate::tool::{AgentTool, AgentToolAccess, AgentToolError, AgentToolResult};
use crate::tools::allocation_drift::FailedTargetDto;

/// Arguments for the get_allocation_targets tool.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GetAllocationTargetsArgs {
    /// Target ID. Omit for every non-archived target.
    #[serde(default)]
    pub target_id: Option<String>,
}

/// One category weight of a target.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TargetCategoryDto {
    pub category_id: String,
    pub category_name: String,
    pub target_pct: f64,
    /// Effective band of this category, hybrid bands included.
    pub band_pct: f64,
    pub is_required: bool,
    pub is_locked: bool,
    /// The weight points at a category the taxonomy no longer has.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub is_unknown_category: bool,
}

/// A targetable category of the taxonomy that the target leaves out.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UntargetedCategoryDto {
    pub category_id: String,
    pub category_name: String,
}

/// One allocation target as the user defined it.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AllocationTargetDto {
    pub target_id: String,
    pub name: String,
    /// "all", "account" or "portfolio".
    pub scope: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scope_id: Option<String>,
    pub taxonomy_id: String,
    pub taxonomy_name: String,
    /// "manual" or "threshold".
    pub trigger_type: String,
    /// "absolute" or "hybrid".
    pub band_type: String,
    pub drift_band_pct: f64,
    /// Share of a category's target used by a hybrid band.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub relative_factor_pct: Option<f64>,
    /// "nearest_band" or "exact_target".
    pub rebalance_goal: String,
    pub allow_sells: bool,
    pub whole_shares_only: bool,
    pub min_trade_amount: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_turnover_pct: Option<f64>,
    pub total_target_pct: f64,
    pub categories: Vec<TargetCategoryDto>,
    pub untargeted_categories: Vec<UntargetedCategoryDto>,
}

/// Output envelope for the allocation targets tool.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GetAllocationTargetsOutput {
    /// Base currency of minTradeAmount.
    pub currency: String,
    pub targets: Vec<AllocationTargetDto>,
    /// Targets that could not be read, when listing every target.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub failed_targets: Vec<FailedTargetDto>,
    /// More non-archived targets exist than were returned.
    pub truncated: bool,
}

/// Tool to read the user's allocation targets.
pub struct GetAllocationTargets;

fn failed(error: impl std::fmt::Display) -> AgentToolError {
    AgentToolError::ExecutionFailed(error.to_string())
}

fn pct_from_bps(bps: i32) -> f64 {
    f64::from(bps) / 100.0
}

/// Taxonomy order, as the app lists categories.
fn sort_categories(categories: &mut [Category]) {
    categories.sort_by(|a, b| {
        a.sort_order
            .cmp(&b.sort_order)
            .then_with(|| a.name.cmp(&b.name))
    });
}

/// The minimum trade amount as the rebalancing worksheet reads it: the
/// decimal grammar target validation accepts, zero when unset or unreadable.
fn min_trade_amount(target: &AllocationTarget) -> f64 {
    target
        .min_trade_amount
        .parse::<Decimal>()
        .ok()
        .and_then(|amount| amount.max(Decimal::ZERO).to_f64())
        .unwrap_or(0.0)
}

/// Reads `target`'s weights and names them from its taxonomy.
fn target_dto(
    target: &AllocationTarget,
    target_service: &dyn AllocationTargetServiceTrait,
    taxonomy_service: &dyn TaxonomyServiceTrait,
) -> Result<AllocationTargetDto, String> {
    let weights = target_service
        .list_weights_for_target(&target.id)
        .map_err(|error| error.to_string())?;
    let taxonomy = taxonomy_service
        .get_taxonomy(&target.taxonomy_id)
        .map_err(|error| error.to_string())?
        .ok_or_else(|| format!("taxonomy '{}' not found", target.taxonomy_id))?;
    let mut categories = taxonomy.categories;
    sort_categories(&mut categories);
    let position: HashMap<&str, usize> = categories
        .iter()
        .enumerate()
        .map(|(index, category)| (category.id.as_str(), index))
        .collect();

    let mut weights = weights;
    // Unknown categories go last.
    weights.sort_by_key(|weight| {
        position
            .get(weight.category_id.as_str())
            .copied()
            .unwrap_or(usize::MAX)
    });
    let targeted: HashSet<&str> = weights
        .iter()
        .map(|weight| weight.category_id.as_str())
        .collect();

    let rows: Vec<TargetCategoryDto> = weights
        .iter()
        .map(|weight| {
            let category = position
                .get(weight.category_id.as_str())
                .map(|&index| &categories[index]);
            TargetCategoryDto {
                category_id: weight.category_id.clone(),
                category_name: category
                    .map(|category| category.name.clone())
                    .unwrap_or_else(|| weight.category_id.clone()),
                target_pct: pct_from_bps(weight.target_bps),
                band_pct: pct_from_bps(target.band_type.effective_band_bps(
                    weight.target_bps,
                    target.drift_band_bps,
                    target.relative_factor_bps,
                )),
                is_required: weight.is_required,
                is_locked: weight.is_locked,
                is_unknown_category: category.is_none(),
            }
        })
        .collect();

    let untargeted_categories = categories
        .iter()
        .filter(|category| {
            is_targetable_category(&target.taxonomy_id, category)
                && !targeted.contains(category.id.as_str())
        })
        .map(|category| UntargetedCategoryDto {
            category_id: category.id.clone(),
            category_name: category.name.clone(),
        })
        .collect();

    let total_bps: i32 = weights.iter().map(|weight| weight.target_bps).sum();

    Ok(AllocationTargetDto {
        target_id: target.id.clone(),
        name: target.name.clone(),
        scope: target.scope_type.as_str().to_string(),
        scope_id: target.scope_id.clone().filter(|id| !id.is_empty()),
        taxonomy_id: target.taxonomy_id.clone(),
        taxonomy_name: taxonomy.taxonomy.name,
        trigger_type: target.trigger_type.as_str().to_string(),
        band_type: target.band_type.as_str().to_string(),
        drift_band_pct: pct_from_bps(target.drift_band_bps),
        relative_factor_pct: (target.band_type == BandType::Hybrid)
            .then(|| pct_from_bps(target.relative_factor_bps)),
        rebalance_goal: target.rebalance_goal.as_str().to_string(),
        allow_sells: target.allow_sells,
        whole_shares_only: target.whole_shares_only,
        min_trade_amount: min_trade_amount(target),
        max_turnover_pct: target.max_turnover_bps.map(pct_from_bps),
        total_target_pct: pct_from_bps(total_bps),
        categories: rows,
        untargeted_categories,
    })
}

#[async_trait::async_trait]
impl AgentTool for GetAllocationTargets {
    fn name(&self) -> &'static str {
        "get_allocation_targets"
    }

    fn description(&self) -> &'static str {
        "Read the user's allocation targets as they defined them, without looking at holdings or prices. A target is a set of percentage weights over one taxonomy (taxonomyName, for example asset classes), applied to all accounts, one account or one portfolio (scope, scopeId). For each weighted category it returns targetPct, bandPct (how far the category may drift before it counts as off target), isRequired and isLocked; totalTargetPct is the sum of the weights. bandType 'absolute' gives every category driftBandPct; 'hybrid' gives each category the larger of driftBandPct and relativeFactorPct of its target. A required category (isRequired true) outside its band counts as off target; an optional one does not count in get_allocation_drift's outOfBandCount. isLocked means the weight keeps its value when the user rebalances the other weights in the target editor. untargetedCategories lists the categories of the taxonomy that could carry a weight but have none (top-level categories only for built-in taxonomies such as asset classes, regions, GICS industries and instrument types; any level for custom taxonomies). triggerType is stored as 'manual' or 'threshold', and rebalanceGoal as 'nearest_band' or 'exact_target'. The user opens the worksheet, which calculates toward the exact target weights. allowSells, wholeSharesOnly, minTradeAmount (in currency) and maxTurnoverPct are the rebalancing worksheet settings. Omit targetId to get every non-archived target (up to 10); a target that cannot be read is listed in failedTargets with the reason, and the others are still returned. An empty targets list without failedTargets means the user has no active (non-archived) targets. To compare the targets with current holdings, use get_allocation_drift."
    }

    fn input_schema(&self) -> serde_json::Value {
        serde_json::json!({
            "type": "object",
            "properties": {
                "targetId": {
                    "type": ["string", "null"],
                    "description": "Allocation target ID from a previous response. Omit for every non-archived target."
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
        let args: GetAllocationTargetsArgs = serde_json::from_value(args)?;
        let target_id = args
            .target_id
            .as_deref()
            .map(str::trim)
            .filter(|id| !id.is_empty());

        let target_service = env
            .allocation_target_service()
            .ok_or_else(|| failed("Allocation targets are not available in this environment"))?;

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

        let taxonomy_service = env.taxonomy_service();
        let mut target_dtos = Vec::with_capacity(targets.len());
        let mut failed_targets = Vec::new();
        for target in &targets {
            match target_dto(target, target_service.as_ref(), taxonomy_service.as_ref()) {
                Ok(dto) => target_dtos.push(dto),
                // A target asked for by id fails the call; in a listing, one
                // unreadable target must not hide the others.
                Err(error) if target_id.is_some() => return Err(failed(error)),
                Err(error) => failed_targets.push(FailedTargetDto {
                    target_id: target.id.clone(),
                    name: target.name.clone(),
                    error,
                }),
            }
        }

        let output = GetAllocationTargetsOutput {
            currency: env.base_currency(),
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
    use wealthfolio_core::portfolio::allocation_targets::{
        AllocationTargetConstraint, AllocationTargetWeight, NewAllocationTarget,
        NewAllocationTargetWeight, RebalanceGoal, SaveAllocationTargetResult, ScopeType,
        TriggerType,
    };
    use wealthfolio_core::taxonomies::{
        AssetTaxonomyAssignment, NewAssetTaxonomyAssignment, NewCategory, NewTaxonomy, Taxonomy,
        TaxonomyWithCategories,
    };

    fn target(id: &str, taxonomy_id: &str) -> AllocationTarget {
        AllocationTarget {
            id: id.to_string(),
            name: format!("Target {id}"),
            scope_type: ScopeType::All,
            scope_id: None,
            taxonomy_id: taxonomy_id.to_string(),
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

    fn weight(target_id: &str, category_id: &str, target_bps: i32) -> AllocationTargetWeight {
        AllocationTargetWeight {
            id: format!("{target_id}-{category_id}"),
            target_id: target_id.to_string(),
            taxonomy_id: String::new(),
            category_id: category_id.to_string(),
            target_bps,
            is_locked: false,
            is_required: true,
            created_at: String::new(),
            updated_at: String::new(),
        }
    }

    fn category(id: &str, name: &str, parent_id: Option<&str>, sort_order: i32) -> Category {
        let time = chrono::DateTime::from_timestamp(0, 0)
            .expect("epoch is a valid timestamp")
            .naive_utc();
        Category {
            id: id.to_string(),
            taxonomy_id: String::new(),
            parent_id: parent_id.map(str::to_string),
            name: name.to_string(),
            key: id.to_lowercase(),
            color: "#000000".to_string(),
            description: None,
            sort_order,
            created_at: time,
            updated_at: time,
            icon: None,
        }
    }

    struct TargetService {
        targets: Vec<AllocationTarget>,
        weights: Vec<AllocationTargetWeight>,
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
            target_id: &str,
        ) -> wealthfolio_core::Result<Vec<AllocationTargetWeight>> {
            Ok(self
                .weights
                .iter()
                .filter(|weight| weight.target_id == target_id)
                .cloned()
                .collect())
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
            unreachable!("constraints are not part of this tool")
        }
        async fn save_target_constraints(
            &self,
            _: &str,
            _: Vec<AllocationTargetConstraint>,
        ) -> wealthfolio_core::Result<Vec<AllocationTargetConstraint>> {
            unreachable!("read-only tool")
        }
    }

    /// Two taxonomies: a built-in one that rolls up to top-level categories,
    /// and a custom one where any category can carry a weight.
    struct TaxonomyService;

    impl TaxonomyService {
        fn taxonomy(id: &str, name: &str, categories: Vec<Category>) -> TaxonomyWithCategories {
            let time = chrono::DateTime::from_timestamp(0, 0)
                .expect("epoch is a valid timestamp")
                .naive_utc();
            TaxonomyWithCategories {
                taxonomy: Taxonomy {
                    id: id.to_string(),
                    name: name.to_string(),
                    color: "#000000".to_string(),
                    description: None,
                    is_system: true,
                    is_single_select: true,
                    sort_order: 0,
                    created_at: time,
                    updated_at: time,
                    scope: "asset".to_string(),
                },
                categories,
            }
        }
    }

    #[async_trait::async_trait]
    impl TaxonomyServiceTrait for TaxonomyService {
        fn get_taxonomy(
            &self,
            id: &str,
        ) -> wealthfolio_core::Result<Option<TaxonomyWithCategories>> {
            Ok(match id {
                "asset_classes" => Some(Self::taxonomy(
                    id,
                    "Asset Classes",
                    vec![
                        category("CASH", "Cash", None, 3),
                        category("EQUITY", "Equity", None, 1),
                        category("US_EQUITY", "US Equity", Some("EQUITY"), 1),
                        category("FIXED_INCOME", "Fixed Income", None, 2),
                    ],
                )),
                "themes" => Some(Self::taxonomy(
                    id,
                    "Themes",
                    vec![
                        category("TECH", "Tech", None, 1),
                        category("TECH_AI", "AI", Some("TECH"), 2),
                    ],
                )),
                _ => None,
            })
        }
        fn get_taxonomies(&self) -> wealthfolio_core::Result<Vec<Taxonomy>> {
            unreachable!("the tool reads one taxonomy per target")
        }
        fn get_taxonomies_with_categories(
            &self,
        ) -> wealthfolio_core::Result<Vec<TaxonomyWithCategories>> {
            unreachable!("the tool reads one taxonomy per target")
        }
        fn get_category_references(
            &self,
            _: &str,
            _: &str,
        ) -> wealthfolio_core::Result<wealthfolio_core::taxonomies::CategoryReferences> {
            unreachable!("not read by this tool")
        }
        async fn create_taxonomy(&self, _: NewTaxonomy) -> wealthfolio_core::Result<Taxonomy> {
            unreachable!("read-only tool")
        }
        async fn update_taxonomy(&self, _: Taxonomy) -> wealthfolio_core::Result<Taxonomy> {
            unreachable!("read-only tool")
        }
        async fn delete_taxonomy(&self, _: &str) -> wealthfolio_core::Result<usize> {
            unreachable!("read-only tool")
        }
        async fn create_category(&self, _: NewCategory) -> wealthfolio_core::Result<Category> {
            unreachable!("read-only tool")
        }
        async fn update_category(&self, _: Category) -> wealthfolio_core::Result<Category> {
            unreachable!("read-only tool")
        }
        async fn update_category_reviewed(
            &self,
            _: Category,
            _: Category,
        ) -> wealthfolio_core::Result<Category> {
            unreachable!("read-only tool")
        }
        async fn delete_category_reviewed(&self, _: Category) -> wealthfolio_core::Result<usize> {
            unreachable!("read-only tool")
        }
        async fn delete_category(&self, _: &str, _: &str) -> wealthfolio_core::Result<usize> {
            unreachable!("read-only tool")
        }
        async fn move_category(
            &self,
            _: &str,
            _: &str,
            _: Option<String>,
            _: i32,
        ) -> wealthfolio_core::Result<Category> {
            unreachable!("read-only tool")
        }
        async fn import_taxonomy_json(&self, _: &str) -> wealthfolio_core::Result<Taxonomy> {
            unreachable!("read-only tool")
        }
        async fn merge_taxonomy_json(
            &self,
            _: &str,
            _: &str,
        ) -> wealthfolio_core::Result<Taxonomy> {
            unreachable!("read-only tool")
        }
        fn export_taxonomy_json(&self, _: &str) -> wealthfolio_core::Result<String> {
            unreachable!("not read by this tool")
        }
        fn get_asset_assignments(
            &self,
            _: &str,
        ) -> wealthfolio_core::Result<Vec<AssetTaxonomyAssignment>> {
            unreachable!("asset assignments describe holdings, not targets")
        }
        fn get_category_assignments(
            &self,
            _: &str,
            _: &str,
        ) -> wealthfolio_core::Result<Vec<AssetTaxonomyAssignment>> {
            unreachable!("asset assignments describe holdings, not targets")
        }
        async fn assign_asset_to_category(
            &self,
            _: NewAssetTaxonomyAssignment,
        ) -> wealthfolio_core::Result<AssetTaxonomyAssignment> {
            unreachable!("read-only tool")
        }
        async fn replace_asset_taxonomy_assignments(
            &self,
            _: &str,
            _: &str,
            _: Vec<NewAssetTaxonomyAssignment>,
        ) -> wealthfolio_core::Result<Vec<AssetTaxonomyAssignment>> {
            unreachable!("read-only tool")
        }
        async fn remove_asset_assignment(&self, _: &str) -> wealthfolio_core::Result<usize> {
            unreachable!("read-only tool")
        }
    }

    struct TestEnv {
        targets: Option<Arc<TargetService>>,
    }

    impl TestEnv {
        fn new(targets: Vec<AllocationTarget>, weights: Vec<AllocationTargetWeight>) -> Self {
            Self {
                targets: Some(Arc::new(TargetService { targets, weights })),
            }
        }
    }

    #[async_trait::async_trait]
    impl AgentEnvironment for TestEnv {
        fn base_currency(&self) -> String {
            "USD".to_string()
        }
        fn taxonomy_service(&self) -> Arc<dyn TaxonomyServiceTrait> {
            Arc::new(TaxonomyService)
        }
        fn allocation_target_service(&self) -> Option<Arc<dyn AllocationTargetServiceTrait>> {
            self.targets
                .clone()
                .map(|service| service as Arc<dyn AllocationTargetServiceTrait>)
        }
        fn drift_service(
            &self,
        ) -> Option<Arc<dyn wealthfolio_core::portfolio::allocation_targets::DriftServiceTrait>>
        {
            unreachable!("drift reads holdings; this tool must not")
        }
        // The tool reads what the user defined: holdings, valuations, quotes,
        // assets and accounts must stay out of reach.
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
            portfolio_service: dyn wealthfolio_core::portfolios::PortfolioServiceTrait,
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
        env: TestEnv,
        args: serde_json::Value,
    ) -> Result<serde_json::Value, AgentToolError> {
        GetAllocationTargets
            .call(Arc::new(env), args)
            .await
            .map(|result| result.content)
    }

    fn target_ids(output: &serde_json::Value) -> Vec<&str> {
        output["targets"]
            .as_array()
            .expect("targets array")
            .iter()
            .filter_map(|target| target["targetId"].as_str())
            .collect()
    }

    #[tokio::test]
    async fn renders_a_target_as_the_user_defined_it() {
        let mut locked = weight("t-1", "FIXED_INCOME", 3500);
        locked.is_locked = true;
        let mut optional = weight("t-1", "EQUITY", 6000);
        optional.is_required = false;
        let env = TestEnv::new(vec![target("t-1", "asset_classes")], vec![locked, optional]);

        let output = call(env, serde_json::json!({}))
            .await
            .expect("targets output");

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
                    "taxonomyName": "Asset Classes",
                    "triggerType": "manual",
                    "bandType": "absolute",
                    "driftBandPct": 5.0,
                    "rebalanceGoal": "nearest_band",
                    "allowSells": false,
                    "wholeSharesOnly": false,
                    "minTradeAmount": 0.0,
                    "totalTargetPct": 95.0,
                    // Taxonomy order, not weight order.
                    "categories": [
                        {
                            "categoryId": "EQUITY",
                            "categoryName": "Equity",
                            "targetPct": 60.0,
                            "bandPct": 5.0,
                            "isRequired": false,
                            "isLocked": false
                        },
                        {
                            "categoryId": "FIXED_INCOME",
                            "categoryName": "Fixed Income",
                            "targetPct": 35.0,
                            "bandPct": 5.0,
                            "isRequired": true,
                            "isLocked": true
                        }
                    ],
                    // US Equity rolls up to Equity, so it cannot carry a weight.
                    "untargetedCategories": [
                        { "categoryId": "CASH", "categoryName": "Cash" }
                    ]
                }]
            })
        );
    }

    #[tokio::test]
    async fn hybrid_bands_and_worksheet_settings_are_rendered() {
        let mut hybrid = target("t-1", "asset_classes");
        hybrid.band_type = BandType::Hybrid;
        hybrid.drift_band_bps = 300;
        hybrid.relative_factor_bps = 2500;
        hybrid.trigger_type = TriggerType::Threshold;
        hybrid.rebalance_goal = RebalanceGoal::ExactTarget;
        hybrid.allow_sells = true;
        hybrid.whole_shares_only = true;
        hybrid.min_trade_amount = "50.5".to_string();
        hybrid.max_turnover_bps = Some(1000);
        let env = TestEnv::new(
            vec![hybrid],
            vec![
                weight("t-1", "EQUITY", 8000),
                weight("t-1", "FIXED_INCOME", 1000),
            ],
        );

        let output = call(env, serde_json::json!({ "targetId": "t-1" }))
            .await
            .expect("targets output");
        let target = &output["targets"][0];

        assert_eq!(target["bandType"], "hybrid");
        assert_eq!(target["relativeFactorPct"], 25.0);
        assert_eq!(target["triggerType"], "threshold");
        assert_eq!(target["rebalanceGoal"], "exact_target");
        assert_eq!(target["allowSells"], true);
        assert_eq!(target["wholeSharesOnly"], true);
        assert_eq!(target["minTradeAmount"], 50.5);
        assert_eq!(target["maxTurnoverPct"], 10.0);
        // 25% of 80% beats the 3% floor; 25% of 10% does not.
        assert_eq!(target["categories"][0]["bandPct"], 20.0);
        assert_eq!(target["categories"][1]["bandPct"], 3.0);
    }

    #[tokio::test]
    async fn min_trade_amount_uses_the_decimal_grammar_of_validation() {
        // Target validation accepts digit separators, and the worksheet
        // reads them; the tool must not report such an amount as zero.
        let mut separated = target("t-1", "asset_classes");
        separated.min_trade_amount = "1_000.50".to_string();
        let env = TestEnv::new(vec![separated], Vec::new());

        let output = call(env, serde_json::json!({ "targetId": "t-1" }))
            .await
            .expect("targets output");

        assert_eq!(output["targets"][0]["minTradeAmount"], 1000.5);
    }

    #[tokio::test]
    async fn custom_taxonomies_list_untargeted_categories_at_any_level() {
        let env = TestEnv::new(
            vec![target("t-1", "themes")],
            vec![weight("t-1", "TECH", 10000)],
        );
        let output = call(env, serde_json::json!({}))
            .await
            .expect("targets output");

        assert_eq!(
            output["targets"][0]["untargetedCategories"],
            serde_json::json!([{ "categoryId": "TECH_AI", "categoryName": "AI" }])
        );
    }

    #[tokio::test]
    async fn a_weight_on_a_removed_category_is_kept_and_flagged() {
        let env = TestEnv::new(
            vec![target("t-1", "asset_classes")],
            vec![weight("t-1", "GONE", 1000), weight("t-1", "EQUITY", 9000)],
        );
        let output = call(env, serde_json::json!({}))
            .await
            .expect("targets output");
        let categories = &output["targets"][0]["categories"];

        assert_eq!(categories[0]["categoryId"], "EQUITY");
        assert!(categories[0].get("isUnknownCategory").is_none());
        assert_eq!(categories[1]["categoryName"], "GONE");
        assert_eq!(categories[1]["isUnknownCategory"], true);
    }

    #[tokio::test]
    async fn archived_targets_are_left_out_and_refused_by_id() {
        let env = TestEnv::new(
            vec![
                archived(target("t-old", "asset_classes")),
                target("t-live", "asset_classes"),
            ],
            Vec::new(),
        );
        let output = call(env, serde_json::json!({}))
            .await
            .expect("targets output");
        assert_eq!(target_ids(&output), vec!["t-live"]);

        let env = TestEnv::new(vec![archived(target("t-old", "asset_classes"))], Vec::new());
        let error = call(env, serde_json::json!({ "targetId": "t-old" }))
            .await
            .expect_err("an archived target is refused");
        assert!(
            matches!(&error, AgentToolError::InvalidInput(message) if message.contains("archived")),
            "unexpected error: {error}"
        );
    }

    #[tokio::test]
    async fn an_unknown_target_is_a_clear_error() {
        let env = TestEnv::new(vec![target("t-1", "asset_classes")], Vec::new());
        let error = call(env, serde_json::json!({ "targetId": "missing" }))
            .await
            .expect_err("an unknown target is refused");
        assert!(
            matches!(&error, AgentToolError::InvalidInput(message)
                if message.contains("'missing' not found")),
            "unexpected error: {error}"
        );
    }

    #[tokio::test]
    async fn an_unreadable_target_does_not_hide_the_others_in_a_listing() {
        let env = TestEnv::new(
            vec![
                target("t-broken", "deleted_taxonomy"),
                target("t-live", "asset_classes"),
            ],
            Vec::new(),
        );
        let output = call(env, serde_json::json!({}))
            .await
            .expect("targets output");

        assert_eq!(target_ids(&output), vec!["t-live"]);
        assert_eq!(
            output["failedTargets"],
            serde_json::json!([{
                "targetId": "t-broken",
                "name": "Target t-broken",
                "error": "taxonomy 'deleted_taxonomy' not found"
            }])
        );
    }

    #[tokio::test]
    async fn an_unreadable_target_asked_for_by_id_fails_the_call() {
        let env = TestEnv::new(vec![target("t-broken", "deleted_taxonomy")], Vec::new());
        let error = call(env, serde_json::json!({ "targetId": "t-broken" }))
            .await
            .expect_err("an unreadable target asked for by id is an error");
        assert!(
            matches!(&error, AgentToolError::ExecutionFailed(message)
                if message.contains("deleted_taxonomy")),
            "unexpected error: {error}"
        );
    }

    #[tokio::test]
    async fn listing_stops_at_the_target_limit() {
        let targets = (0..=MAX_ALLOCATION_TARGETS)
            .map(|index| target(&format!("t-{index}"), "asset_classes"))
            .collect();
        let output = call(TestEnv::new(targets, Vec::new()), serde_json::json!({}))
            .await
            .expect("targets output");

        assert_eq!(output["truncated"], true);
        assert_eq!(
            output["targets"].as_array().map(Vec::len),
            Some(MAX_ALLOCATION_TARGETS)
        );
    }

    #[tokio::test]
    async fn an_environment_without_targets_says_so() {
        let error = call(TestEnv { targets: None }, serde_json::json!({}))
            .await
            .expect_err("no target service");
        assert!(
            matches!(&error, AgentToolError::ExecutionFailed(message)
                if message.contains("not available")),
            "unexpected error: {error}"
        );
    }
}
