//! Tauri-side implementation of AiEnvironment.
//!
//! Provides the wealthfolio-ai crate with access to Tauri services
//! for tool execution and settings management.

use std::sync::{Arc, OnceLock, RwLock, Weak};

use tauri::AppHandle;

use wealthfolio_ai::on_device::OnDeviceModel;
use wealthfolio_ai::{AgentEnvironment, AiEnvironment, ChatRepositoryTrait};
use wealthfolio_core::{
    accounts::AccountServiceTrait,
    activities::ActivityServiceTrait,
    allocation::AllocationServiceTrait,
    assets::{AlternativeAssetServiceTrait, AssetServiceTrait},
    custom_provider::{CustomProviderService, CustomProviderWithSources},
    fx::FxServiceTrait,
    goals::GoalServiceTrait,
    health::{HealthServiceTrait, HealthStatus},
    holdings::HoldingsServiceTrait,
    income::IncomeServiceTrait,
    limits::ContributionLimitServiceTrait,
    lots::LotRepositoryTrait,
    performance::PerformanceServiceTrait,
    portfolio::{
        allocation_targets::{AllocationTargetServiceTrait, DriftServiceTrait},
        net_worth::NetWorthServiceTrait,
        snapshot::SnapshotServiceTrait,
    },
    portfolios::PortfolioServiceTrait,
    quotes::{MarketSyncMode, QuoteServiceTrait},
    secrets::SecretStore,
    settings::SettingsServiceTrait,
    taxonomies::TaxonomyServiceTrait,
    valuation::ValuationServiceTrait,
};
use wealthfolio_spending::activity_assignments::ActivityTaxonomyAssignmentService;
use wealthfolio_spending::cash_activities::{CashActivityService, CashActivityServiceTrait};
use wealthfolio_spending::categorization_rules::{
    CategorizationRulesService, CategorizationRulesServiceTrait,
};

/// The app handle and profile context portfolio jobs run with. The context
/// owns this environment, so the environment is built first and the binding
/// is set once the context is installed; it holds the context weakly so the
/// profile can still close.
pub type PortfolioJobBinding = Arc<OnceLock<(AppHandle, Weak<super::ServiceContext>)>>;

/// Tauri-side implementation of AiEnvironment.
///
/// Wraps existing services from ServiceContext to provide access
/// to the AI crate for tool execution.
pub struct TauriAiEnvironment {
    base_currency: Arc<RwLock<String>>,
    timezone: Arc<RwLock<String>>,
    account_service: Arc<dyn AccountServiceTrait + Send + Sync>,
    activity_service: Arc<dyn ActivityServiceTrait + Send + Sync>,
    holdings_service: Arc<dyn HoldingsServiceTrait + Send + Sync>,
    valuation_service: Arc<dyn ValuationServiceTrait + Send + Sync>,
    goal_service: Arc<dyn GoalServiceTrait + Send + Sync>,
    settings_service: Arc<dyn SettingsServiceTrait + Send + Sync>,
    secret_store: Arc<dyn SecretStore>,
    chat_repository: Arc<dyn ChatRepositoryTrait + Send + Sync>,
    quote_service: Arc<dyn QuoteServiceTrait + Send + Sync>,
    asset_service: Arc<dyn AssetServiceTrait + Send + Sync>,
    allocation_service: Arc<dyn AllocationServiceTrait + Send + Sync>,
    performance_service: Arc<dyn PerformanceServiceTrait + Send + Sync>,
    income_service: Arc<dyn IncomeServiceTrait + Send + Sync>,
    health_service: Arc<dyn HealthServiceTrait + Send + Sync>,
    taxonomy_service: Arc<dyn TaxonomyServiceTrait + Send + Sync>,
    portfolio_service: Arc<dyn PortfolioServiceTrait + Send + Sync>,
    net_worth_service: Arc<dyn NetWorthServiceTrait + Send + Sync>,
    contribution_limit_service: Arc<dyn ContributionLimitServiceTrait + Send + Sync>,
    cash_activity_service: Arc<CashActivityService>,
    activity_taxonomy_assignment_service: Arc<ActivityTaxonomyAssignmentService>,
    categorization_rules_service: Arc<CategorizationRulesService>,
    budget_service: Arc<dyn wealthfolio_spending::budget::BudgetServiceTrait>,
    spending_events_service: Arc<dyn wealthfolio_spending::events::EventsServiceTrait>,
    spending_analytics_service: Arc<dyn wealthfolio_spending::analytics::AnalyticsServiceTrait>,
    spending_insight_service: Arc<dyn wealthfolio_spending::insight::InsightServiceTrait>,
    // Read by the health checks and the holdings snapshot tools.
    snapshot_service: Arc<dyn SnapshotServiceTrait + Send + Sync>,
    lot_repository: Arc<dyn LotRepositoryTrait + Send + Sync>,
    custom_provider_service: Arc<CustomProviderService>,
    portfolio_jobs: PortfolioJobBinding,
    fx_service: Arc<dyn FxServiceTrait + Send + Sync>,
    alternative_asset_service: Arc<dyn AlternativeAssetServiceTrait + Send + Sync>,
    allocation_target_service: Arc<dyn AllocationTargetServiceTrait>,
    drift_service: Arc<dyn DriftServiceTrait>,
    payee_service: Arc<wealthfolio_spending::payees::PayeeService>,
    subscription_service: Arc<wealthfolio_spending::recurring::SubscriptionService>,
}

impl TauriAiEnvironment {
    /// Create a new Tauri AI environment.
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        base_currency: Arc<RwLock<String>>,
        timezone: Arc<RwLock<String>>,
        account_service: Arc<dyn AccountServiceTrait + Send + Sync>,
        activity_service: Arc<dyn ActivityServiceTrait + Send + Sync>,
        holdings_service: Arc<dyn HoldingsServiceTrait + Send + Sync>,
        valuation_service: Arc<dyn ValuationServiceTrait + Send + Sync>,
        goal_service: Arc<dyn GoalServiceTrait + Send + Sync>,
        settings_service: Arc<dyn SettingsServiceTrait + Send + Sync>,
        secret_store: Arc<dyn SecretStore>,
        chat_repository: Arc<dyn ChatRepositoryTrait + Send + Sync>,
        quote_service: Arc<dyn QuoteServiceTrait + Send + Sync>,
        asset_service: Arc<dyn AssetServiceTrait + Send + Sync>,
        allocation_service: Arc<dyn AllocationServiceTrait + Send + Sync>,
        performance_service: Arc<dyn PerformanceServiceTrait + Send + Sync>,
        income_service: Arc<dyn IncomeServiceTrait + Send + Sync>,
        health_service: Arc<dyn HealthServiceTrait + Send + Sync>,
        taxonomy_service: Arc<dyn TaxonomyServiceTrait + Send + Sync>,
        portfolio_service: Arc<dyn PortfolioServiceTrait + Send + Sync>,
        net_worth_service: Arc<dyn NetWorthServiceTrait + Send + Sync>,
        contribution_limit_service: Arc<dyn ContributionLimitServiceTrait + Send + Sync>,
        cash_activity_service: Arc<CashActivityService>,
        activity_taxonomy_assignment_service: Arc<ActivityTaxonomyAssignmentService>,
        categorization_rules_service: Arc<CategorizationRulesService>,
        budget_service: Arc<dyn wealthfolio_spending::budget::BudgetServiceTrait>,
        spending_events_service: Arc<dyn wealthfolio_spending::events::EventsServiceTrait>,
        spending_analytics_service: Arc<dyn wealthfolio_spending::analytics::AnalyticsServiceTrait>,
        spending_insight_service: Arc<dyn wealthfolio_spending::insight::InsightServiceTrait>,
        snapshot_service: Arc<dyn SnapshotServiceTrait + Send + Sync>,
        lot_repository: Arc<dyn LotRepositoryTrait + Send + Sync>,
        custom_provider_service: Arc<CustomProviderService>,
        portfolio_jobs: PortfolioJobBinding,
        fx_service: Arc<dyn FxServiceTrait + Send + Sync>,
        alternative_asset_service: Arc<dyn AlternativeAssetServiceTrait + Send + Sync>,
        allocation_target_service: Arc<dyn AllocationTargetServiceTrait>,
        drift_service: Arc<dyn DriftServiceTrait>,
        payee_service: Arc<wealthfolio_spending::payees::PayeeService>,
        subscription_service: Arc<wealthfolio_spending::recurring::SubscriptionService>,
    ) -> Self {
        Self {
            base_currency,
            timezone,
            account_service,
            activity_service,
            holdings_service,
            valuation_service,
            goal_service,
            settings_service,
            secret_store,
            chat_repository,
            quote_service,
            asset_service,
            allocation_service,
            performance_service,
            income_service,
            health_service,
            taxonomy_service,
            portfolio_service,
            net_worth_service,
            contribution_limit_service,
            cash_activity_service,
            activity_taxonomy_assignment_service,
            categorization_rules_service,
            budget_service,
            spending_events_service,
            spending_analytics_service,
            spending_insight_service,
            snapshot_service,
            lot_repository,
            custom_provider_service,
            portfolio_jobs,
            fx_service,
            alternative_asset_service,
            allocation_target_service,
            drift_service,
            payee_service,
            subscription_service,
        }
    }
}

#[async_trait::async_trait]
impl AgentEnvironment for TauriAiEnvironment {
    fn budget_service(&self) -> Arc<dyn wealthfolio_spending::budget::BudgetServiceTrait> {
        self.budget_service.clone()
    }
    fn spending_events_service(&self) -> Arc<dyn wealthfolio_spending::events::EventsServiceTrait> {
        self.spending_events_service.clone()
    }
    fn spending_analytics_service(
        &self,
    ) -> Arc<dyn wealthfolio_spending::analytics::AnalyticsServiceTrait> {
        self.spending_analytics_service.clone()
    }
    fn spending_insight_service(
        &self,
    ) -> Arc<dyn wealthfolio_spending::insight::InsightServiceTrait> {
        self.spending_insight_service.clone()
    }
    fn base_currency(&self) -> String {
        self.base_currency
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }

    fn account_service(&self) -> Arc<dyn AccountServiceTrait> {
        self.account_service.clone()
    }

    fn activity_service(&self) -> Arc<dyn ActivityServiceTrait> {
        self.activity_service.clone()
    }

    fn holdings_service(&self) -> Arc<dyn HoldingsServiceTrait> {
        self.holdings_service.clone()
    }

    fn valuation_service(&self) -> Arc<dyn ValuationServiceTrait> {
        self.valuation_service.clone()
    }

    fn goal_service(&self) -> Arc<dyn GoalServiceTrait> {
        self.goal_service.clone()
    }

    fn settings_service(&self) -> Arc<dyn SettingsServiceTrait> {
        self.settings_service.clone()
    }

    fn quote_service(&self) -> Arc<dyn QuoteServiceTrait> {
        self.quote_service.clone()
    }

    fn asset_service(&self) -> Arc<dyn AssetServiceTrait> {
        self.asset_service.clone()
    }

    fn allocation_service(&self) -> Arc<dyn AllocationServiceTrait> {
        self.allocation_service.clone()
    }

    fn performance_service(&self) -> Arc<dyn PerformanceServiceTrait> {
        self.performance_service.clone()
    }

    fn income_service(&self) -> Arc<dyn IncomeServiceTrait> {
        self.income_service.clone()
    }

    fn health_service(&self) -> Arc<dyn HealthServiceTrait> {
        self.health_service.clone()
    }

    fn taxonomy_service(&self) -> Arc<dyn TaxonomyServiceTrait> {
        self.taxonomy_service.clone()
    }

    fn portfolio_service(&self) -> Arc<dyn PortfolioServiceTrait> {
        self.portfolio_service.clone()
    }

    fn net_worth_service(&self) -> Arc<dyn NetWorthServiceTrait> {
        self.net_worth_service.clone()
    }

    fn contribution_limit_service(&self) -> Arc<dyn ContributionLimitServiceTrait> {
        self.contribution_limit_service.clone()
    }

    fn cash_activity_service(&self) -> Arc<dyn CashActivityServiceTrait> {
        self.cash_activity_service.clone()
    }

    fn categorization_rules_service(&self) -> Arc<dyn CategorizationRulesServiceTrait> {
        self.categorization_rules_service.clone()
    }

    fn custom_providers(&self) -> wealthfolio_core::Result<Vec<CustomProviderWithSources>> {
        self.custom_provider_service.get_all()
    }

    fn custom_provider_service(&self) -> Option<Arc<CustomProviderService>> {
        Some(self.custom_provider_service.clone())
    }

    fn payee_service(&self) -> Option<Arc<wealthfolio_spending::payees::PayeeService>> {
        Some(self.payee_service.clone())
    }

    fn subscription_service(
        &self,
    ) -> Option<Arc<wealthfolio_spending::recurring::SubscriptionService>> {
        Some(self.subscription_service.clone())
    }

    async fn request_portfolio_job(&self, mode: MarketSyncMode) -> wealthfolio_core::Result<()> {
        let unavailable = || {
            wealthfolio_core::Error::Unexpected(
                "The profile is not ready to refresh market data".to_string(),
            )
        };
        let (handle, context) = self.portfolio_jobs.get().ok_or_else(unavailable)?;
        let context = context.upgrade().ok_or_else(unavailable)?;
        let payload = crate::events::PortfolioRequestPayload::builder()
            .account_ids(None)
            .market_sync_mode(mode)
            .build();
        crate::listeners::handle_portfolio_request(handle.clone(), context, payload, false);
        Ok(())
    }

    fn snapshot_service(&self) -> Option<Arc<dyn SnapshotServiceTrait>> {
        Some(self.snapshot_service.clone())
    }

    fn fx_service(&self) -> Option<Arc<dyn FxServiceTrait>> {
        Some(self.fx_service.clone())
    }

    fn alternative_asset_service(&self) -> Option<Arc<dyn AlternativeAssetServiceTrait>> {
        Some(self.alternative_asset_service.clone())
    }

    fn allocation_target_service(&self) -> Option<Arc<dyn AllocationTargetServiceTrait>> {
        Some(self.allocation_target_service.clone())
    }

    fn drift_service(&self) -> Option<Arc<dyn DriftServiceTrait>> {
        Some(self.drift_service.clone())
    }

    async fn run_health_checks(&self) -> wealthfolio_core::Result<HealthStatus> {
        let read_settings = || {
            let timezone = self
                .timezone
                .read()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .clone();
            (self.base_currency(), Some(timezone))
        };
        self.health_service
            .run_full_checks(
                &read_settings,
                self.account_service.clone(),
                self.holdings_service.clone(),
                self.quote_service.clone(),
                self.asset_service.clone(),
                self.taxonomy_service.clone(),
                self.valuation_service.clone(),
                self.snapshot_service.clone(),
                self.activity_service.clone(),
                self.lot_repository.clone(),
                None,
            )
            .await
    }
}

impl AiEnvironment for TauriAiEnvironment {
    fn secret_store(&self) -> Arc<dyn SecretStore> {
        self.secret_store.clone()
    }

    fn chat_repository(&self) -> Arc<dyn ChatRepositoryTrait> {
        self.chat_repository.clone()
    }

    fn activity_taxonomy_assignment_service(&self) -> Arc<ActivityTaxonomyAssignmentService> {
        self.activity_taxonomy_assignment_service.clone()
    }

    fn on_device_model(&self) -> Option<Arc<dyn OnDeviceModel>> {
        on_device_model()
    }
}

/// The model built into this device: Apple Intelligence on Apple silicon
/// Macs, none elsewhere.
pub fn on_device_model() -> Option<Arc<dyn OnDeviceModel>> {
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    {
        wealthfolio_apple_intelligence::model()
    }
    #[cfg(not(all(target_os = "macos", target_arch = "aarch64")))]
    {
        None
    }
}
