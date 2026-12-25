//! Health service implementation.
//!
//! The HealthService orchestrates health checks, manages dismissals,
//! and handles fix actions.

use async_trait::async_trait;
use chrono::{Duration, NaiveDate, Utc};
use log::{debug, info, warn};
use rust_decimal::prelude::ToPrimitive;
use rust_decimal::Decimal;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::Arc;
use wealthfolio_portfolio_engine::{activity_same_instant_rank, is_usable_close};

use crate::portfolio::coordinator::{blocking, ProjectionFreshnessTrait};
use crate::portfolio::projection::{ActivityIssue, ActivityIssueKind};
use tokio::sync::RwLock;

use crate::accounts::{
    account_types, is_liability_account_type, Account, AccountServiceTrait, TrackingMode,
};
use crate::activities::{
    Activity, ActivityServiceTrait, TransferLinkState, TransferPairResolution,
    ACTIVITY_SUBTYPE_POSITION_CLOSE, ACTIVITY_SUBTYPE_POSITION_OPEN, ACTIVITY_TYPE_BUY,
    ACTIVITY_TYPE_TRANSFER_IN,
};
use crate::assets::{Asset, AssetKind, AssetServiceTrait, QuoteMode};
use crate::errors::Result;
use crate::fx::FxServiceTrait;
use crate::lots::{LotDisposal, LotRecord, LotRepositoryTrait};
use crate::portfolio::economic_events::{ActivityEconomicsResolver, BasisStatus};
use crate::portfolio::holdings::{HoldingType, HoldingsServiceTrait, IncompleteHoldingsAccount};
use crate::portfolio::net_worth::{NetWorthServiceTrait, StaleAssetInfo};
use crate::portfolio::snapshot::{
    max_snapshot_read_date, min_supported_snapshot_date, validate_snapshot_read_date,
    AccountStateSnapshot, HoldingsTimeline, SnapshotServiceTrait,
};
use crate::portfolio::valuation::{DailyAccountValuation, ValuationServiceTrait};
use crate::quotes::QuoteServiceTrait;
use crate::taxonomies::TaxonomyServiceTrait;
use crate::utils::time_utils::{activity_date_in_tz, parse_user_timezone_or_default, user_today};

use super::checks::{
    AccountConfigurationCheck, AssetHoldingInfo, ClassificationCheck, ConsistencyIssueInfo,
    ConsistencyIssueType, DataConsistencyCheck, FxConflictInfo, FxIntegrityCheck, FxPairInfo,
    InvalidTransferGroupInfo, LegacyMigrationInfo, OptionExpiryCheck, PriceStalenessCheck,
    QuoteSyncCheck, QuoteSyncErrorInfo, SplitAssetIdentityCheck, SplitAssetPair,
    TransferIntegrityCheck, TransferLegDetail, UnclassifiedAssetInfo, UnconfiguredAccountInfo,
    ValuationIssueReason,
};
use super::errors::HealthError;
use super::fixes::{find_option_expiries_without_contract, OptionExpiryWithoutContractInfo};
use super::model::{FixAction, HealthConfig, HealthIssue, HealthStatus, IssueDismissal};
use super::traits::{HealthContext, HealthDismissalStore, HealthServiceTrait};

/// Cache entry for health status.
struct CachedStatus {
    status: HealthStatus,
    cached_at: chrono::DateTime<chrono::Utc>,
}

#[derive(Default)]
struct HealthCache {
    generation: u64,
    entry: Option<CachedStatus>,
}

/// Service for running health checks and managing health status.
pub struct HealthService {
    /// Storage for dismissals
    dismissal_store: Arc<dyn HealthDismissalStore>,

    /// Current configuration
    config: RwLock<HealthConfig>,

    /// Cached health status
    cache: RwLock<HealthCache>,

    /// Individual check implementations
    price_check: PriceStalenessCheck,
    quote_sync_check: QuoteSyncCheck,
    fx_check: FxIntegrityCheck,
    classification_check: ClassificationCheck,
    consistency_check: DataConsistencyCheck,
    account_config_check: AccountConfigurationCheck,
    transfer_integrity_check: TransferIntegrityCheck,
    split_asset_identity_check: SplitAssetIdentityCheck,
    option_expiry_check: OptionExpiryCheck,
    /// Projection freshness (the coordinator), when wired by the host.
    projection_freshness: Option<Arc<dyn ProjectionFreshnessTrait>>,
    /// Net worth, whose stale valuations are reported when wired by the host.
    net_worth: Option<Arc<dyn NetWorthServiceTrait>>,
    fx: Option<Arc<dyn FxServiceTrait>>,
}

fn is_price_staleness_candidate(
    holding_type: &HoldingType,
    asset_kind: Option<&AssetKind>,
) -> bool {
    !matches!(holding_type, HoldingType::Cash) && !matches!(asset_kind, Some(AssetKind::Fx))
}

fn fx_pair_info(
    fx: &dyn FxServiceTrait,
    from: &str,
    to: &str,
    affected_mv: Option<f64>,
) -> Option<FxPairInfo> {
    let latest_quote_time = match fx.get_latest_exchange_rate_info(from, to) {
        // A conversion without dated dependencies is available, not missing.
        Ok(info) => Some(info.oldest_quote_time?),
        Err(_) => None,
    };
    Some(FxPairInfo {
        pair_id: format!("{from}:{to}"),
        from_currency: from.to_string(),
        to_currency: to.to_string(),
        affected_mv,
        latest_quote_time,
    })
}

impl HealthService {
    /// Creates a new health service.
    pub fn new(dismissal_store: Arc<dyn HealthDismissalStore>) -> Self {
        Self {
            dismissal_store,
            config: RwLock::new(HealthConfig::default()),
            cache: RwLock::default(),
            price_check: PriceStalenessCheck::new(),
            quote_sync_check: QuoteSyncCheck::new(),
            fx_check: FxIntegrityCheck::new(),
            classification_check: ClassificationCheck::new(),
            consistency_check: DataConsistencyCheck::new(),
            account_config_check: AccountConfigurationCheck::new(),
            transfer_integrity_check: TransferIntegrityCheck::new(),
            split_asset_identity_check: SplitAssetIdentityCheck::new(),
            option_expiry_check: OptionExpiryCheck::new(),
            projection_freshness: None,
            net_worth: None,
            fx: None,
        }
    }

    /// Reports accounts whose projected history is behind their facts.
    pub fn with_projection_freshness(
        mut self,
        freshness: Arc<dyn ProjectionFreshnessTrait>,
    ) -> Self {
        self.projection_freshness = Some(freshness);
        self
    }

    /// Reports manually valued assets that Net worth lists as stale.
    pub fn with_net_worth(mut self, net_worth: Arc<dyn NetWorthServiceTrait>) -> Self {
        self.net_worth = Some(net_worth);
        self
    }

    /// Checks conversion availability and freshness using the same routes as valuations.
    pub fn with_fx(mut self, fx: Arc<dyn FxServiceTrait>) -> Self {
        self.fx = Some(fx);
        self
    }

    /// Creates a health service with custom configuration.
    pub fn with_config(
        dismissal_store: Arc<dyn HealthDismissalStore>,
        config: HealthConfig,
    ) -> Self {
        Self {
            dismissal_store,
            config: RwLock::new(config),
            cache: RwLock::default(),
            price_check: PriceStalenessCheck::new(),
            quote_sync_check: QuoteSyncCheck::new(),
            fx_check: FxIntegrityCheck::new(),
            classification_check: ClassificationCheck::new(),
            consistency_check: DataConsistencyCheck::new(),
            account_config_check: AccountConfigurationCheck::new(),
            transfer_integrity_check: TransferIntegrityCheck::new(),
            split_asset_identity_check: SplitAssetIdentityCheck::new(),
            option_expiry_check: OptionExpiryCheck::new(),
            projection_freshness: None,
            net_worth: None,
            fx: None,
        }
    }

    /// Runs all health checks with the provided data.
    ///
    /// This is the main entry point for running checks. The caller is responsible
    /// for gathering the necessary data from the portfolio.
    #[allow(clippy::too_many_arguments)]
    pub async fn run_checks_with_data(
        &self,
        base_currency: &str,
        total_portfolio_value: f64,
        holdings: &[AssetHoldingInfo],
        latest_quote_times: &std::collections::HashMap<String, chrono::DateTime<chrono::Utc>>,
        quote_sync_errors: &[QuoteSyncErrorInfo],
        fx_pairs: &[FxPairInfo],
        fx_conflicts: &[FxConflictInfo],
        unclassified_assets: &[UnclassifiedAssetInfo],
        consistency_issues: &[ConsistencyIssueInfo],
        legacy_migration_info: &Option<LegacyMigrationInfo>,
        unconfigured_accounts: &[UnconfiguredAccountInfo],
        configured_timezone: Option<&str>,
        client_timezone: Option<&str>,
        invalid_transfer_groups: &[InvalidTransferGroupInfo],
        split_asset_pairs: &[SplitAssetPair],
    ) -> Result<HealthStatus> {
        let generation = self.cache.read().await.generation;
        self.run_checks_with_stale_valuations(
            generation,
            base_currency,
            Some(total_portfolio_value),
            holdings,
            latest_quote_times,
            quote_sync_errors,
            fx_pairs,
            fx_conflicts,
            unclassified_assets,
            consistency_issues,
            legacy_migration_info,
            unconfigured_accounts,
            configured_timezone,
            client_timezone,
            invalid_transfer_groups,
            split_asset_pairs,
            &[],
            &[],
        )
        .await
    }

    /// Runs all checks, including stale manual valuations, which only a full
    /// check gathers.
    #[allow(clippy::too_many_arguments)]
    async fn run_checks_with_stale_valuations(
        &self,
        generation: u64,
        base_currency: &str,
        total_portfolio_value: Option<f64>,
        holdings: &[AssetHoldingInfo],
        latest_quote_times: &std::collections::HashMap<String, chrono::DateTime<chrono::Utc>>,
        quote_sync_errors: &[QuoteSyncErrorInfo],
        fx_pairs: &[FxPairInfo],
        fx_conflicts: &[FxConflictInfo],
        unclassified_assets: &[UnclassifiedAssetInfo],
        consistency_issues: &[ConsistencyIssueInfo],
        legacy_migration_info: &Option<LegacyMigrationInfo>,
        unconfigured_accounts: &[UnconfiguredAccountInfo],
        configured_timezone: Option<&str>,
        client_timezone: Option<&str>,
        invalid_transfer_groups: &[InvalidTransferGroupInfo],
        split_asset_pairs: &[SplitAssetPair],
        stale_manual_valuations: &[StaleAssetInfo],
        option_expiries: &[OptionExpiryWithoutContractInfo],
    ) -> Result<HealthStatus> {
        let config = self.config.read().await.clone();
        let ctx = HealthContext::new(config, base_currency, total_portfolio_value);

        info!(
            "Running health checks for portfolio (base currency: {})",
            base_currency
        );

        let mut all_issues = Vec::new();

        // Run price staleness check
        debug!(
            "Running price staleness check on {} holdings",
            holdings.len()
        );
        let price_issues = self.price_check.analyze(holdings, latest_quote_times, &ctx);
        debug!("Price staleness check found {} issues", price_issues.len());
        all_issues.extend(price_issues);
        all_issues.extend(
            self.price_check
                .analyze_stale_manual_valuations(stale_manual_valuations),
        );

        // Run quote sync error check
        debug!(
            "Running quote sync check on {} assets with errors",
            quote_sync_errors.len()
        );
        let sync_issues = self.quote_sync_check.analyze(quote_sync_errors, &ctx);
        debug!("Quote sync check found {} issues", sync_issues.len());
        all_issues.extend(sync_issues);

        // Run FX integrity check
        debug!("Running FX integrity check on {} pairs", fx_pairs.len());
        let fx_issues = self.fx_check.analyze(fx_pairs, &ctx);
        debug!("FX integrity check found {} issues", fx_issues.len());
        all_issues.extend(fx_issues);
        all_issues.extend(self.fx_check.analyze_conflicts(fx_conflicts));

        // Run classification check
        debug!(
            "Running classification check on {} unclassified assets",
            unclassified_assets.len()
        );
        let class_issues = self.classification_check.analyze(unclassified_assets, &ctx);
        debug!("Classification check found {} issues", class_issues.len());
        all_issues.extend(class_issues);

        // Run legacy migration check
        debug!("Running legacy migration check");
        let migration_issues = self
            .classification_check
            .analyze_legacy_migration(legacy_migration_info, &ctx);
        debug!(
            "Legacy migration check found {} issues",
            migration_issues.len()
        );
        all_issues.extend(migration_issues);

        // Run data consistency check
        debug!(
            "Running data consistency check with {} potential issues",
            consistency_issues.len()
        );
        let consistency_health_issues = self.consistency_check.analyze(consistency_issues, &ctx);
        debug!(
            "Data consistency check found {} issues",
            consistency_health_issues.len()
        );
        all_issues.extend(consistency_health_issues);

        // Run account configuration check
        debug!(
            "Running account configuration check on {} unconfigured accounts",
            unconfigured_accounts.len()
        );
        let account_config_issues = self.account_config_check.analyze(
            unconfigured_accounts,
            configured_timezone,
            client_timezone,
            &ctx,
        );
        debug!(
            "Account configuration check found {} issues",
            account_config_issues.len()
        );
        all_issues.extend(account_config_issues);

        // Run transfer integrity check (invalid / incomplete transfer groups)
        debug!(
            "Running transfer integrity check on {} invalid groups",
            invalid_transfer_groups.len()
        );
        let transfer_issues = self
            .transfer_integrity_check
            .analyze(invalid_transfer_groups, &ctx);
        debug!(
            "Transfer integrity check found {} issues",
            transfer_issues.len()
        );
        all_issues.extend(transfer_issues);

        // Run split asset identity check (one instrument under two asset rows)
        debug!(
            "Running split asset identity check on {} pairs",
            split_asset_pairs.len()
        );
        let split_asset_issues = self
            .split_asset_identity_check
            .analyze(split_asset_pairs, &ctx);
        debug!(
            "Split asset identity check found {} issues",
            split_asset_issues.len()
        );
        all_issues.extend(split_asset_issues);

        // Option expiries recorded against a stock instead of the contract
        all_issues.extend(self.option_expiry_check.analyze(
            option_expiries,
            effective_timezone(configured_timezone, client_timezone),
        ));

        // Filter out dismissed issues (unless data has changed)
        let (filtered_issues, dismissed_issues) = self.filter_dismissed_issues(all_issues).await?;

        // Build status
        let mut status = HealthStatus::from_issues(filtered_issues);
        status.dismissed_issues = dismissed_issues;

        {
            let mut cache = self.cache.write().await;
            if cache.generation == generation {
                cache.entry = Some(CachedStatus {
                    status: status.clone(),
                    cached_at: Utc::now(),
                });
            }
        }

        info!(
            "Health check complete: {} issues found (overall severity: {:?})",
            status.total_count(),
            status.overall_severity
        );

        Ok(status)
    }

    /// Runs all health checks by gathering data from the provided services.
    ///
    /// This is the main entry point for health checks that handles all data gathering.
    #[allow(clippy::too_many_arguments)]
    pub async fn run_full_checks(
        &self,
        read_settings: &(dyn Fn() -> (String, Option<String>) + Sync),
        account_service: Arc<dyn AccountServiceTrait>,
        holdings_service: Arc<dyn HoldingsServiceTrait>,
        quote_service: Arc<dyn QuoteServiceTrait>,
        asset_service: Arc<dyn AssetServiceTrait>,
        taxonomy_service: Arc<dyn TaxonomyServiceTrait>,
        valuation_service: Arc<dyn ValuationServiceTrait>,
        snapshot_service: Arc<dyn SnapshotServiceTrait>,
        activity_service: Arc<dyn ActivityServiceTrait>,
        lot_repository: Arc<dyn LotRepositoryTrait>,
        client_timezone: Option<&str>,
    ) -> Result<HealthStatus> {
        // Capture the generation before any reads whose results could be invalidated.
        let generation = self.cache.read().await.generation;
        let (base_currency, configured_timezone) = read_settings();
        let base_currency = base_currency.as_str();
        let configured_timezone = configured_timezone.as_deref();

        // Gather holdings data from all accounts
        let accounts = account_service.get_active_non_archived_accounts()?;

        // Use a map to consolidate holdings by asset_id (same asset in multiple accounts)
        let mut holdings_map: HashMap<String, AssetHoldingInfo> = HashMap::new();
        let mut latest_quote_times: HashMap<String, chrono::DateTime<chrono::Utc>> = HashMap::new();
        // One capture preserves per-account rows and isolates incomplete accounts.
        let account_ids = accounts
            .iter()
            .map(|account| account.id.clone())
            .collect::<Vec<_>>();
        let scope = holdings_service
            .get_holdings_by_account_scope(&account_ids, base_currency)
            .await?;
        // Accounts mid-calculation contribute their last holdings to the total.
        let mut total_portfolio_value = (!scope
            .incomplete_accounts
            .iter()
            .any(IncompleteHoldingsAccount::withholds_holdings))
        .then_some(0.0);
        // Track FX pairs needed: (from_currency, to_currency) → affected market value
        let mut fx_pair_mv: HashMap<(String, String), Option<f64>> = HashMap::new();

        // Existing history checks diagnose incomplete accounts below.
        for holding in scope.holdings {
            let base_value = holding.market_value.base.and_then(|value| value.to_f64());
            if base_value.is_none() {
                total_portfolio_value = None;
            }
            // Collect FX pair info before filtering to instrument-only
            if holding.local_currency != holding.base_currency {
                let mv = holding
                    .market_value
                    .base
                    .and_then(|value| value.to_f64())
                    .map(f64::abs);
                let affected = fx_pair_mv
                    .entry((
                        holding.local_currency.clone(),
                        holding.base_currency.clone(),
                    ))
                    .or_insert(Some(0.0));
                *affected = affected.zip(mv).map(|(total, value)| total + value);
            }

            if !is_price_staleness_candidate(&holding.holding_type, holding.asset_kind.as_ref()) {
                continue;
            }

            if let Some(ref instrument) = holding.instrument {
                let market_value_f64 = base_value.unwrap_or_default();
                total_portfolio_value = total_portfolio_value
                    .zip(base_value)
                    .map(|(total, value)| total + value);

                // Determine if uses market pricing
                let uses_market_pricing = instrument.pricing_mode.to_uppercase() == "MARKET";

                // Consolidate by asset_id - if same asset appears in multiple accounts,
                // combine market values
                holdings_map
                    .entry(instrument.id.clone())
                    .and_modify(|existing| {
                        existing.market_value += market_value_f64;
                    })
                    .or_insert(AssetHoldingInfo {
                        asset_id: instrument.id.clone(),
                        symbol: instrument.symbol.clone(),
                        name: instrument.name.clone(),
                        exchange_mic: instrument.exchange_mic.clone(),
                        market_value: market_value_f64,
                        uses_market_pricing,
                    });
            }
        }

        let all_holdings: Vec<AssetHoldingInfo> = holdings_map.into_values().collect();

        // Get latest quote timestamps for held assets
        let asset_ids: Vec<String> = all_holdings.iter().map(|h| h.asset_id.clone()).collect();
        if !asset_ids.is_empty() {
            if let Ok(quotes) = quote_service.get_latest_quotes(&asset_ids) {
                for (asset_id, quote) in quotes {
                    latest_quote_times.insert(asset_id, quote.timestamp);
                }
            }
        }

        // Gather legacy migration status
        let legacy_migration_info = super::gather_legacy_migration_status(
            asset_service.as_ref(),
            taxonomy_service.as_ref(),
        );

        // Gather quote sync errors
        let holding_mv_map: HashMap<String, f64> = all_holdings
            .iter()
            .map(|h| (h.asset_id.clone(), h.market_value))
            .collect();
        let quote_sync_errors = super::gather_quote_sync_errors(
            quote_service.as_ref(),
            asset_service.as_ref(),
            &holding_mv_map,
            &latest_quote_times,
            self.fx.as_deref(),
        );

        // Gather FX pairs from holdings where local_currency != base_currency
        let fx_pairs: Vec<FxPairInfo> = if let Some(fx) = self.fx.as_deref() {
            fx_pair_mv
                .iter()
                .filter_map(|((from, to), affected_mv)| fx_pair_info(fx, from, to, *affected_mv))
                .collect()
        } else if fx_pair_mv.is_empty() {
            Vec::new()
        } else {
            // Build instrument_key → asset_id map for FX assets only
            let fx_asset_map: HashMap<String, String> = asset_service
                .get_assets()
                .unwrap_or_default()
                .into_iter()
                .filter_map(|a| {
                    a.instrument_key
                        .filter(|k| k.starts_with("FX:"))
                        .map(|k| (k, a.id))
                })
                .collect();
            let fx_pair_asset_ids: HashSet<String> = fx_pair_mv
                .keys()
                .filter_map(|(from_ccy, to_ccy)| {
                    let key_direct = format!("FX:{}/{}", from_ccy, to_ccy);
                    let key_inverse = format!("FX:{}/{}", to_ccy, from_ccy);
                    fx_asset_map
                        .get(&key_direct)
                        .or_else(|| fx_asset_map.get(&key_inverse))
                        .cloned()
                })
                .collect();
            let fx_latest_quote_times: HashMap<String, chrono::DateTime<Utc>> = if fx_pair_asset_ids
                .is_empty()
            {
                HashMap::new()
            } else {
                let fx_pair_asset_id_list: Vec<String> = fx_pair_asset_ids.into_iter().collect();
                quote_service
                    .get_latest_quotes(&fx_pair_asset_id_list)
                    .unwrap_or_default()
                    .into_iter()
                    .map(|(asset_id, quote)| (asset_id, quote.timestamp))
                    .collect()
            };

            fx_pair_mv
                .iter()
                .map(|((from_ccy, to_ccy), affected_mv)| {
                    // Check both directions since FX asset could be stored either way
                    let key_direct = format!("FX:{}/{}", from_ccy, to_ccy);
                    let key_inverse = format!("FX:{}/{}", to_ccy, from_ccy);
                    let latest_quote_time = fx_asset_map
                        .get(&key_direct)
                        .or_else(|| fx_asset_map.get(&key_inverse))
                        .and_then(|asset_id| fx_latest_quote_times.get(asset_id).copied());

                    FxPairInfo {
                        pair_id: format!("{}:{}", from_ccy, to_ccy),
                        from_currency: from_ccy.clone(),
                        to_currency: to_ccy.clone(),
                        affected_mv: *affected_mv,
                        latest_quote_time,
                    }
                })
                .collect()
        };
        let unclassified_assets = super::gather_unclassified_assets(
            asset_service.as_ref(),
            taxonomy_service.as_ref(),
            &holding_mv_map,
        );

        // Detect accounts whose cash or total value went negative in their history.
        let all_account_ids: Vec<String> = accounts.iter().map(|a| a.id.clone()).collect();
        let account_ids = negative_balance_account_ids(&accounts);
        let account_name_map: std::collections::HashMap<String, String> = accounts
            .iter()
            .map(|a| (a.id.clone(), a.name.clone()))
            .collect();
        let account_tracking_map: std::collections::HashMap<String, TrackingMode> = accounts
            .iter()
            .map(|a| (a.id.clone(), a.tracking_mode))
            .collect();
        // Keep history reads and their analysis off the async workers. Holdings
        // are awaited above, so this work does not wait on another blocking job.
        let timezone = effective_timezone(configured_timezone, client_timezone).map(str::to_owned);
        let today = user_today(parse_user_timezone_or_default(
            timezone.as_deref().unwrap_or_default(),
        ));
        let stale_valuations = net_worth_stale_valuations(self.net_worth.as_deref(), today).await;
        let stale_manual_valuations = if stale_valuations.is_empty() {
            Vec::new()
        } else {
            match asset_service.get_assets() {
                Ok(assets) => manually_valued(stale_valuations, &assets),
                Err(error) => {
                    warn!("Failed to load assets for stale valuations: {}", error);
                    Vec::new()
                }
            }
        };
        let projection_freshness = self.projection_freshness.clone();
        let handle = tokio::runtime::Handle::current();
        let gather_history = async move {
            let effective_timezone = timezone.as_deref();
            let negative_balance_accounts = valuation_service
                .get_accounts_with_negative_balance(&account_ids)
                .unwrap_or_else(|e| {
                    warn!("Failed to check for negative account balances: {}", e);
                    Vec::new()
                });
            let mut consistency_issues: Vec<ConsistencyIssueInfo> = negative_balance_accounts
                .into_iter()
                .map(|info| {
                    let name = account_name_map
                        .get(&info.account_id)
                        .cloned()
                        .unwrap_or_else(|| info.account_id.clone());
                    ConsistencyIssueInfo {
                        issue_type: super::checks::ConsistencyIssueType::NegativeAccountBalance,
                        record_id: info.account_id.clone(),
                        description: name,
                        account_id: Some(info.account_id),
                        asset_id: None,
                        first_negative_date: Some(info.first_negative_date),
                        cash_balance: Some(info.cash_balance),
                        total_value_at_date: Some(info.total_value),
                        account_currency: Some(info.account_currency),
                        activity_date: None,
                        asset_symbol: None,
                        asset_name: None,
                        quantity: None,
                        proceeds: None,
                        reason: None,
                        activity_id: None,
                        snapshot_date_raw: None,
                        snapshot_source: None,
                        snapshot_min_date: None,
                        snapshot_max_date: None,
                        end_date: None,
                        engine_issue: None,
                    }
                })
                .collect();

            // Check CASH accounts separately — negative balance may be a normal overdraft (INFO only)
            let cash_account_ids: Vec<String> = accounts
                .iter()
                .filter(|a| a.account_type == account_types::CASH)
                .map(|a| a.id.clone())
                .collect();
            if !cash_account_ids.is_empty() {
                let negative_cash_accounts = valuation_service
                    .get_accounts_with_negative_balance(&cash_account_ids)
                    .unwrap_or_else(|e| {
                        warn!("Failed to check for negative cash balances: {}", e);
                        Vec::new()
                    });
                for info in negative_cash_accounts {
                    let name = account_name_map
                        .get(&info.account_id)
                        .cloned()
                        .unwrap_or_else(|| info.account_id.clone());
                    consistency_issues.push(ConsistencyIssueInfo {
                        issue_type: super::checks::ConsistencyIssueType::NegativeCashBalance,
                        record_id: info.account_id.clone(),
                        description: name,
                        account_id: Some(info.account_id),
                        asset_id: None,
                        first_negative_date: Some(info.first_negative_date),
                        cash_balance: Some(info.cash_balance),
                        total_value_at_date: Some(info.total_value),
                        account_currency: Some(info.account_currency),
                        activity_date: None,
                        asset_symbol: None,
                        asset_name: None,
                        quantity: None,
                        proceeds: None,
                        reason: None,
                        activity_id: None,
                        snapshot_date_raw: None,
                        snapshot_source: None,
                        snapshot_min_date: None,
                        snapshot_max_date: None,
                        end_date: None,
                        engine_issue: None,
                    });
                }
            }

            // Gather accounts without tracking mode set
            let unconfigured_accounts: Vec<UnconfiguredAccountInfo> = accounts
                .iter()
                .filter(|acc| acc.tracking_mode == crate::accounts::TrackingMode::NotSet)
                .map(|acc| UnconfiguredAccountInfo {
                    account_id: acc.id.clone(),
                    account_name: acc.name.clone(),
                })
                .collect();

            // Detect invalid, incomplete, or unreviewed transfer flows across all
            // activities so the Health Center can surface them.
            let snapshot_health_accounts = account_service.get_non_archived_accounts()?;
            // A transfer's other side can sit in an archived account, so pairs are
            // resolved over every account; the checks read non-archived accounts.
            let every_activity = activity_service
                .get_activities_including_archived_accounts()
                .unwrap_or_else(|e| {
                    warn!("Failed to load activities for Health checks: {}", e);
                    Vec::new()
                });
            let invalid_transfer_groups = invalid_transfer_groups_from_activities(
                &every_activity,
                &account_name_map,
                effective_timezone,
            );
            // A merge moves the activities of archived accounts too, so the
            // split pairs, and what their confirmation counts, cover them.
            let split_asset_pairs = gather_split_asset_pairs(
                asset_service.as_ref(),
                quote_service.as_ref(),
                account_service.as_ref(),
                &every_activity,
                effective_timezone,
            );
            let non_archived_account_ids: HashSet<&str> = snapshot_health_accounts
                .iter()
                .map(|account| account.id.as_str())
                .collect();
            let health_activities: Vec<Activity> = every_activity
                .into_iter()
                .filter(|activity| non_archived_account_ids.contains(activity.account_id.as_str()))
                .collect();
            consistency_issues.extend(gather_invalid_snapshot_date_issues(
                snapshot_service.as_ref(),
                &snapshot_health_accounts,
                today,
            ));
            consistency_issues.extend(gather_invalid_activity_date_issues(
                &health_activities,
                &account_name_map,
                effective_timezone,
                today,
            ));
            let valuation_quality_issues = gather_valuation_quality_issues(
                valuation_service.as_ref(),
                snapshot_service.as_ref(),
                asset_service.as_ref(),
                quote_service.as_ref(),
                &all_account_ids,
                &account_name_map,
                &account_tracking_map,
            )
            .await;
            consistency_issues.extend(valuation_quality_issues);
            let missing_lot_disposal_sells = gather_missing_lot_disposal_sells(
                lot_repository.as_ref(),
                asset_service.as_ref(),
                &accounts,
                &health_activities,
                effective_timezone,
            )
            .await;
            consistency_issues.extend(missing_lot_disposal_sells);
            let incomplete_basis_trades = gather_incomplete_basis_trade_activities(
                lot_repository.as_ref(),
                asset_service.as_ref(),
                &accounts,
                &health_activities,
                effective_timezone,
            )
            .await;
            consistency_issues.extend(incomplete_basis_trades);
            consistency_issues.extend(missing_currency_activities_from_data(
                &accounts,
                &health_activities,
                effective_timezone,
            ));
            let option_expiries = match asset_service.get_assets() {
                Ok(assets) => find_option_expiries_without_contract(
                    &health_activities,
                    &snapshot_health_accounts,
                    &assets,
                    snapshot_service.as_ref(),
                    effective_timezone,
                ),
                Err(error) => {
                    warn!(
                        "Failed to load assets for the option expiry check: {}",
                        error
                    );
                    Vec::new()
                }
            };
            if let Some(freshness) = &projection_freshness {
                match freshness.stale_accounts() {
                    Ok(stale) => consistency_issues.extend(stale.into_iter().map(|stale| {
                        ConsistencyIssueInfo {
                            issue_type: ConsistencyIssueType::StaleProjection,
                            record_id: stale.account_id.clone(),
                            description: account_name_map
                                .get(&stale.account_id)
                                .cloned()
                                .unwrap_or_else(|| stale.account_id.clone()),
                            account_id: Some(stale.account_id),
                            asset_id: None,
                            first_negative_date: None,
                            cash_balance: None,
                            total_value_at_date: None,
                            account_currency: None,
                            activity_date: None,
                            asset_symbol: None,
                            asset_name: None,
                            quantity: None,
                            proceeds: None,
                            reason: None,
                            activity_id: None,
                            snapshot_date_raw: None,
                            snapshot_source: None,
                            snapshot_min_date: None,
                            snapshot_max_date: None,
                            end_date: None,
                            engine_issue: None,
                        }
                    })),
                    Err(error) => warn!("Failed to check projection freshness: {}", error),
                }
                match freshness.activity_issues() {
                    Ok(issues) => consistency_issues.extend(engine_activity_issues(
                        issues,
                        &accounts,
                        &health_activities,
                        effective_timezone,
                        &option_expiries
                            .iter()
                            .map(|expiry| expiry.activity_id.as_str())
                            .collect(),
                    )),
                    Err(error) => {
                        warn!("Failed to read the engine's activity issues: {}", error)
                    }
                }
            }
            let fx_conflicts: Vec<FxConflictInfo> = match &projection_freshness {
                Some(freshness) => match freshness.fx_conflicts() {
                    Ok(conflicts) => conflicts
                        .into_iter()
                        .map(|c| FxConflictInfo {
                            pair_id: format!("{}:{}", c.from, c.to),
                            from_currency: c.from.as_str().to_string(),
                            to_currency: c.to.as_str().to_string(),
                            days: c.days,
                            first_day: c.first_day,
                            last_day: c.last_day,
                        })
                        .collect(),
                    Err(error) => {
                        warn!("Failed to check FX rate conflicts: {}", error);
                        Vec::new()
                    }
                },
                None => Vec::new(),
            };

            Ok((
                consistency_issues,
                unconfigured_accounts,
                invalid_transfer_groups,
                fx_conflicts,
                split_asset_pairs,
                option_expiries,
            ))
        };
        let (
            consistency_issues,
            unconfigured_accounts,
            invalid_transfer_groups,
            fx_conflicts,
            split_asset_pairs,
            option_expiries,
        ) = blocking(move || handle.block_on(gather_history)).await?;

        // Run checks with gathered data
        self.run_checks_with_stale_valuations(
            generation,
            base_currency,
            total_portfolio_value,
            &all_holdings,
            &latest_quote_times,
            &quote_sync_errors,
            &fx_pairs,
            &fx_conflicts,
            &unclassified_assets,
            &consistency_issues,
            &legacy_migration_info,
            &unconfigured_accounts,
            configured_timezone,
            client_timezone,
            &invalid_transfer_groups,
            &split_asset_pairs,
            &stale_manual_valuations,
            &option_expiries,
        )
        .await
    }

    /// Splits issues into active and dismissed ones. A dismissed issue whose
    /// data has changed since is active again.
    async fn filter_dismissed_issues(
        &self,
        issues: Vec<HealthIssue>,
    ) -> Result<(Vec<HealthIssue>, Vec<HealthIssue>)> {
        let dismissals = self.dismissal_store.get_dismissals().await?;

        let dismissed_map: std::collections::HashMap<String, &IssueDismissal> =
            dismissals.iter().map(|d| (d.issue_id.clone(), d)).collect();

        let mut filtered = Vec::new();
        let mut dismissed = Vec::new();

        for issue in issues {
            if let Some(dismissal) = dismissed_map.get(&issue.id) {
                // Check if data has changed since dismissal
                if dismissal.data_hash != issue.data_hash {
                    // Data changed, restore the issue
                    debug!("Restoring dismissed issue {} due to data change", issue.id);
                    if let Err(e) = self.dismissal_store.remove_dismissal(&issue.id).await {
                        warn!("Failed to remove stale dismissal: {}", e);
                    }
                    filtered.push(issue);
                } else {
                    dismissed.push(issue);
                }
            } else {
                filtered.push(issue);
            }
        }

        Ok((filtered, dismissed))
    }
}

/// Net worth's stale valuations as of `today`. Without a Net worth service, or
/// when it fails, there are none to report.
async fn net_worth_stale_valuations(
    net_worth: Option<&dyn NetWorthServiceTrait>,
    today: NaiveDate,
) -> Vec<StaleAssetInfo> {
    let Some(net_worth) = net_worth else {
        return Vec::new();
    };
    match net_worth.get_net_worth(today).await {
        Ok(response) => response.stale_assets,
        Err(error) => {
            warn!("Failed to read stale valuations from net worth: {}", error);
            Vec::new()
        }
    }
}

/// Keeps the stale valuations of manually priced assets. Market-priced assets
/// are left to the price staleness check, and rows that are not assets (account
/// cash and investment totals) are dropped.
fn manually_valued(stale: Vec<StaleAssetInfo>, assets: &[Asset]) -> Vec<StaleAssetInfo> {
    let manual_asset_ids: HashSet<&str> = assets
        .iter()
        .filter(|asset| asset.quote_mode == QuoteMode::Manual)
        .map(|asset| asset.id.as_str())
        .collect();
    stale
        .into_iter()
        .filter(|valuation| manual_asset_ids.contains(valuation.asset_id.as_str()))
        .collect()
}

/// Investment accounts checked for a negative cash balance or total value.
/// Cash accounts get their own overdraft check, and card or loan debt is an
/// expected liability. Holdings-mode cash and value come from entered snapshots,
/// so a negative balance there was typed in, not left by a missing deposit.
fn negative_balance_account_ids(accounts: &[Account]) -> Vec<String> {
    accounts
        .iter()
        .filter(|a| {
            a.account_type != account_types::CASH
                && !is_liability_account_type(&a.account_type)
                && a.tracking_mode != TrackingMode::Holdings
        })
        .map(|a| a.id.clone())
        .collect()
}

fn gather_invalid_snapshot_date_issues(
    snapshot_service: &dyn SnapshotServiceTrait,
    accounts: &[Account],
    today: NaiveDate,
) -> Vec<ConsistencyIssueInfo> {
    let min_date = min_supported_snapshot_date();
    let mut issues = Vec::new();

    for account in accounts {
        let snapshots = snapshot_service
            .get_snapshot_metadata(&account.id, None, None)
            .unwrap_or_else(|error| {
                warn!(
                    "Failed to inspect snapshot dates for account {}: {}",
                    account.id, error
                );
                Vec::new()
            });
        for snapshot in snapshots {
            let parsed_date = NaiveDate::parse_from_str(&snapshot.snapshot_date, "%Y-%m-%d").ok();
            if parsed_date.is_some_and(|date| {
                validate_snapshot_read_date(&account.id, date, &snapshot.source, today).is_ok()
            }) {
                continue;
            }
            issues.push(ConsistencyIssueInfo {
                issue_type: super::checks::ConsistencyIssueType::InvalidSnapshotDate,
                record_id: snapshot.id,
                description: account.name.clone(),
                account_id: Some(account.id.clone()),
                asset_id: None,
                first_negative_date: None,
                cash_balance: None,
                total_value_at_date: None,
                account_currency: None,
                activity_date: parsed_date,
                asset_symbol: None,
                asset_name: None,
                quantity: None,
                proceeds: None,
                reason: None,
                activity_id: None,
                snapshot_date_raw: parsed_date.is_none().then_some(snapshot.snapshot_date),
                snapshot_source: Some(snapshot.source),
                snapshot_min_date: Some(min_date),
                snapshot_max_date: Some(max_snapshot_read_date(today)),
                end_date: None,
                engine_issue: None,
            });
        }
    }
    issues
}

fn gather_invalid_activity_date_issues(
    activities: &[Activity],
    account_name_map: &HashMap<String, String>,
    configured_timezone: Option<&str>,
    today: NaiveDate,
) -> Vec<ConsistencyIssueInfo> {
    let timezone = parse_user_timezone_or_default(configured_timezone.unwrap_or_default());
    let min_date = min_supported_snapshot_date();

    activities
        .iter()
        .filter_map(|activity| {
            let date = activity_date_in_tz(activity.activity_date, timezone);
            if date >= min_date {
                return None;
            }

            Some(ConsistencyIssueInfo {
                issue_type: super::checks::ConsistencyIssueType::InvalidSnapshotDate,
                record_id: activity.id.clone(),
                description: account_name_map
                    .get(&activity.account_id)
                    .cloned()
                    .unwrap_or_else(|| activity.account_id.clone()),
                account_id: Some(activity.account_id.clone()),
                asset_id: activity.asset_id.clone(),
                first_negative_date: None,
                cash_balance: None,
                total_value_at_date: None,
                account_currency: None,
                activity_date: Some(date),
                asset_symbol: None,
                asset_name: None,
                quantity: activity.quantity,
                proceeds: activity.amount,
                reason: None,
                activity_id: Some(activity.id.clone()),
                snapshot_date_raw: None,
                snapshot_source: Some("ACCOUNT_ACTIVITY".to_string()),
                snapshot_min_date: Some(min_date),
                snapshot_max_date: Some(today),
                end_date: None,
                engine_issue: None,
            })
        })
        .collect()
}

/// Finds instruments split across a legacy-MIC asset row and its canonical
/// twin, with their price-history ranges and a read-only merge preview.
fn gather_split_asset_pairs(
    asset_service: &dyn AssetServiceTrait,
    quote_service: &dyn QuoteServiceTrait,
    account_service: &dyn AccountServiceTrait,
    activities: &[Activity],
    timezone: Option<&str>,
) -> Vec<SplitAssetPair> {
    let assets = match asset_service.get_assets() {
        Ok(assets) => assets,
        Err(e) => {
            warn!("Failed to load assets for the split asset check: {}", e);
            return Vec::new();
        }
    };
    let account_names: HashMap<String, String> = account_service
        .get_all_accounts()
        .unwrap_or_default()
        .into_iter()
        .map(|account| (account.id, account.name))
        .collect();
    let mut pairs =
        super::checks::find_split_asset_pairs(&assets, activities, &account_names, timezone);
    if pairs.is_empty() {
        return pairs;
    }

    let asset_ids: Vec<String> = pairs
        .iter()
        .flat_map(|pair| {
            [
                pair.survivor.asset_id.clone(),
                pair.duplicate.asset_id.clone(),
            ]
        })
        .collect();
    let bounds = quote_service
        .get_quote_bounds_for_assets(&asset_ids)
        .unwrap_or_else(|e| {
            warn!(
                "Failed to load quote ranges for the split asset check: {}",
                e
            );
            HashMap::new()
        });
    for pair in &mut pairs {
        pair.survivor.quote_range = bounds.get(&pair.survivor.asset_id).copied();
        pair.duplicate.quote_range = bounds.get(&pair.duplicate.asset_id).copied();
        if pair.currency_mismatch {
            continue;
        }
        match asset_service
            .preview_split_asset_merge(&pair.survivor.asset_id, &pair.duplicate.asset_id)
        {
            Ok(preview) => pair.merge_preview = Some(preview),
            Err(e) => warn!(
                "Failed to preview merging {} into {}: {}",
                pair.duplicate.asset_id, pair.survivor.asset_id, e
            ),
        }
    }
    pairs
}

fn effective_timezone<'a>(
    configured_timezone: Option<&'a str>,
    client_timezone: Option<&'a str>,
) -> Option<&'a str> {
    configured_timezone
        .filter(|tz| !tz.trim().is_empty())
        .or_else(|| client_timezone.filter(|tz| !tz.trim().is_empty()))
}

/// Loads all activities and resolves transfer groups, returning the ones that
/// don't form a valid pair, plus posted ungrouped transfers that are not
/// explicitly marked as external.
fn invalid_transfer_groups_from_activities(
    activities: &[Activity],
    account_names: &HashMap<String, String>,
    timezone: Option<&str>,
) -> Vec<InvalidTransferGroupInfo> {
    let tz = parse_user_timezone_or_default(timezone.unwrap_or_default());
    let resolution = TransferPairResolution::from_activities(activities);
    let by_id: HashMap<&str, &Activity> = activities.iter().map(|a| (a.id.as_str(), a)).collect();
    let eligible_account_ids: HashSet<&str> = account_names.keys().map(String::as_str).collect();

    let reported = |activity: &Activity, state: TransferLinkState| {
        activity.is_posted()
            && eligible_account_ids.contains(activity.account_id.as_str())
            && resolution.link_state(activity) == Some(state)
    };

    let mut groups: Vec<InvalidTransferGroupInfo> = resolution
        .invalid_groups()
        .iter()
        .filter_map(|group| {
            let legs: Vec<_> = group
                .activity_ids
                .iter()
                .filter_map(|id| by_id.get(id.as_str()).copied())
                .filter(|act| reported(act, TransferLinkState::BrokenLink))
                .map(|act| transfer_leg_detail(act, account_names, tz))
                .collect();
            (!legs.is_empty()).then(|| InvalidTransferGroupInfo {
                group_id: group.group_id.clone(),
                legs,
                in_transfer_review: true,
            })
        })
        .collect();

    for activity in activities {
        if reported(activity, TransferLinkState::NeedsCounterpart) {
            groups.push(InvalidTransferGroupInfo {
                group_id: format!("ungrouped:{}", activity.id),
                legs: vec![transfer_leg_detail(activity, account_names, tz)],
                in_transfer_review: true,
            });
        }
    }

    for pair in resolution.pairs() {
        for activity in [&pair.transfer_in, &pair.transfer_out] {
            if reported(activity, TransferLinkState::LinkedButMarkedExternal) {
                groups.push(InvalidTransferGroupInfo {
                    group_id: format!("conflicting_external_marker:{}", activity.id),
                    legs: vec![transfer_leg_detail(activity, account_names, tz)],
                    in_transfer_review: false,
                });
            }
        }
    }

    groups
}

/// Loads existing lot/disposal evidence for eligible accounts and reports unmatched sales.
pub(crate) async fn gather_missing_lot_disposal_sells(
    lot_repository: &dyn LotRepositoryTrait,
    asset_service: &dyn AssetServiceTrait,
    accounts: &[Account],
    activities: &[Activity],
    timezone: Option<&str>,
) -> Vec<ConsistencyIssueInfo> {
    let eligible_accounts: HashMap<String, &Account> = accounts
        .iter()
        .filter(|account| {
            account.is_active
                && !account.is_archived
                && account.tracking_mode == TrackingMode::Transactions
                && matches!(
                    account.account_type.as_str(),
                    account_types::SECURITIES | account_types::CRYPTOCURRENCY
                )
        })
        .map(|account| (account.id.clone(), account))
        .collect();
    if eligible_accounts.is_empty() {
        return Vec::new();
    }

    let sell_activities: Vec<&Activity> = activities
        .iter()
        .filter(|activity| {
            activity.is_posted()
                && activity.asset_id.is_some()
                && eligible_accounts.contains_key(&activity.account_id)
                && activity.effective_type().eq_ignore_ascii_case("SELL")
        })
        .collect();
    if sell_activities.is_empty() {
        return Vec::new();
    }

    let sell_account_ids: std::collections::HashSet<String> = sell_activities
        .iter()
        .map(|activity| activity.account_id.clone())
        .collect();
    let mut disposals_by_account = HashMap::new();
    let mut lots_by_account = HashMap::new();
    for account_id in sell_account_ids {
        match lot_repository.get_all_lots_for_account(&account_id).await {
            Ok(lots) => {
                lots_by_account.insert(account_id.clone(), lots);
            }
            Err(e) => {
                warn!(
                    "Failed to load lots for account {} during missing lot disposal health check: {}",
                    account_id, e
                );
                continue;
            }
        }
        match lot_repository
            .get_lot_disposals_for_account(&account_id)
            .await
        {
            Ok(disposals) => {
                disposals_by_account.insert(account_id, disposals);
            }
            Err(e) => {
                warn!(
                    "Failed to load lot disposals for account {} during health check: {}",
                    account_id, e
                );
            }
        }
    }

    let asset_ids: Vec<String> = sell_activities
        .iter()
        .filter_map(|activity| activity.asset_id.clone())
        .collect::<HashSet<_>>()
        .into_iter()
        .collect();
    let assets_by_id: HashMap<String, crate::assets::Asset> = asset_service
        .get_assets_by_asset_ids(&asset_ids)
        .await
        .unwrap_or_else(|e| {
            warn!(
                "Failed to load assets for missing lot disposal health check: {}",
                e
            );
            Vec::new()
        })
        .into_iter()
        .map(|asset| (asset.id.clone(), asset))
        .collect();

    missing_lot_disposal_sells_from_data(
        accounts,
        activities,
        &disposals_by_account,
        &lots_by_account,
        &assets_by_id,
        timezone,
    )
}

/// Reports sales lacking disposal evidence, except witnessed direct or pooled short openings.
fn missing_lot_disposal_sells_from_data(
    accounts: &[Account],
    activities: &[Activity],
    disposals_by_account: &HashMap<String, Vec<LotDisposal>>,
    lots_by_account: &HashMap<String, Vec<LotRecord>>,
    assets_by_id: &HashMap<String, Asset>,
    timezone: Option<&str>,
) -> Vec<ConsistencyIssueInfo> {
    let eligible_accounts: HashMap<String, &Account> = accounts
        .iter()
        .filter(|account| {
            account.is_active
                && !account.is_archived
                && account.tracking_mode == TrackingMode::Transactions
                && matches!(
                    account.account_type.as_str(),
                    account_types::SECURITIES | account_types::CRYPTOCURRENCY
                )
        })
        .map(|account| (account.id.clone(), account))
        .collect();

    let short_openings: HashSet<_> = lots_by_account
        .values()
        .flatten()
        .filter(|lot| {
            lot.original_quantity
                .parse::<Decimal>()
                .is_ok_and(|qty| qty < Decimal::ZERO)
        })
        .filter_map(|lot| {
            Some((
                lot.account_id.as_str(),
                lot.asset_id.as_str(),
                lot.open_activity_id.as_deref()?,
            ))
        })
        .collect();
    let activities_by_id: HashMap<&str, &Activity> = activities
        .iter()
        .map(|activity| (activity.id.as_str(), activity))
        .collect();
    let disposal_activities: HashSet<_> = disposals_by_account
        .values()
        .flatten()
        .map(|disposal| {
            (
                disposal.account_id.as_str(),
                disposal.disposal_activity_id.as_str(),
            )
        })
        .collect();
    let tz = parse_user_timezone_or_default(timezone.unwrap_or_default());
    // WAC pools deliberately discard individual opening links. A real negative
    // pool and its recorded disposal witness openings only up to that activity;
    // later unmatched sales must still be reported.
    let pooled_shorts: Vec<_> = lots_by_account
        .values()
        .flatten()
        .filter(|lot| {
            lot.open_activity_id.is_none()
                && lot
                    .cost_basis_method
                    .eq_ignore_ascii_case(crate::accounts::CostBasisMethod::Wac.as_str())
                && lot
                    .original_quantity
                    .parse::<Decimal>()
                    .is_ok_and(|qty| qty < Decimal::ZERO)
        })
        .filter_map(|lot| {
            let opened = NaiveDate::parse_from_str(&lot.open_date, "%Y-%m-%d").ok()?;
            let last_relief = disposals_by_account
                .get(&lot.account_id)?
                .iter()
                .filter(|disposal| {
                    disposal.lot_id == lot.id
                        && disposal.account_id == lot.account_id
                        && disposal.asset_id == lot.asset_id
                        && disposal
                            .quantity
                            .parse::<Decimal>()
                            .is_ok_and(|qty| qty < Decimal::ZERO)
                })
                .filter_map(|disposal| {
                    activities_by_id
                        .get(disposal.disposal_activity_id.as_str())
                        .copied()
                })
                .filter(|cover| {
                    cover.is_posted()
                        && cover.account_id == lot.account_id
                        && cover.asset_id.as_deref() == Some(lot.asset_id.as_str())
                })
                .max_by_key(|cover| {
                    (
                        cover.activity_date,
                        activity_same_instant_rank(
                            cover.effective_type(),
                            cover.subtype.as_deref(),
                        ),
                        cover.created_at,
                        cover.id.as_str(),
                    )
                })?;
            Some((
                lot.account_id.as_str(),
                lot.asset_id.as_str(),
                opened,
                last_relief,
            ))
        })
        .collect();
    activities
        .iter()
        .filter(|activity| {
            activity.is_posted()
                && activity.asset_id.is_some()
                && eligible_accounts.contains_key(&activity.account_id)
                && activity.effective_type().eq_ignore_ascii_case("SELL")
        })
        .filter(|activity| {
            disposals_by_account.contains_key(&activity.account_id)
                && !disposal_activities
                    .contains(&(activity.account_id.as_str(), activity.id.as_str()))
        })
        // A short-opening sale creates a negative lot instead of a disposal.
        // Closed lots retain this evidence after the short has been covered.
        .filter(|activity| {
            let asset_id = activity.asset_id.as_deref().unwrap_or_default();
            let direct = short_openings.contains(&(
                activity.account_id.as_str(),
                asset_id,
                activity.id.as_str(),
            ));
            let can_open_short = activity.quantity.is_some_and(|qty| !qty.is_zero())
                && (activity_subtype_is(activity, ACTIVITY_SUBTYPE_POSITION_OPEN)
                    || (assets_by_id.get(asset_id).is_some_and(Asset::is_option)
                        && !activity_subtype_is(activity, ACTIVITY_SUBTYPE_POSITION_CLOSE)));
            let pooled = can_open_short
                && pooled_shorts.iter().any(|(account, asset, opened, cover)| {
                    *account == activity.account_id
                        && *asset == asset_id
                        && activity_date_in_tz(activity.activity_date, tz) >= *opened
                        && (
                            activity.activity_date,
                            activity_same_instant_rank(
                                activity.effective_type(),
                                activity.subtype.as_deref(),
                            ),
                            activity.created_at,
                            activity.id.as_str(),
                        ) < (
                            cover.activity_date,
                            activity_same_instant_rank(
                                cover.effective_type(),
                                cover.subtype.as_deref(),
                            ),
                            cover.created_at,
                            cover.id.as_str(),
                        )
                });
            !direct && !pooled
        })
        .filter_map(|activity| {
            let account = eligible_accounts.get(&activity.account_id)?;
            let asset_id = activity.asset_id.as_ref()?;
            let asset = assets_by_id.get(asset_id);
            let asset_symbol = asset
                .and_then(|a| {
                    a.display_code
                        .clone()
                        .or_else(|| a.instrument_symbol.clone())
                })
                .or_else(|| Some(asset_id.clone()));
            let asset_name = asset.and_then(|a| a.name.clone());
            let proceeds = health_sell_net_proceeds(activity, asset);

            Some(ConsistencyIssueInfo {
                issue_type: super::checks::ConsistencyIssueType::MissingLotDisposalForSell,
                record_id: activity.id.clone(),
                description: account.name.clone(),
                account_id: Some(activity.account_id.clone()),
                asset_id: Some(asset_id.clone()),
                first_negative_date: None,
                cash_balance: None,
                total_value_at_date: None,
                account_currency: Some(activity.currency.clone()),
                activity_date: Some(activity_date_in_tz(activity.activity_date, tz)),
                asset_symbol,
                asset_name,
                quantity: activity.quantity.map(|q| q.abs()),
                proceeds: Some(proceeds),
                reason: None,
                activity_id: None,
                snapshot_date_raw: None,
                snapshot_source: None,
                snapshot_min_date: None,
                snapshot_max_date: None,
                end_date: None,
                engine_issue: None,
            })
        })
        .collect()
}

/// Detects incomplete cost basis at the source for TRANSACTIONS-tracked accounts:
/// a lot-creating acquisition with a positive quantity but no price. Matched
/// short closures consume existing basis rather than acquiring a new lot.
/// Reported against the exact activity for a precise deep-link.
pub(crate) async fn gather_incomplete_basis_trade_activities(
    lot_repository: &dyn LotRepositoryTrait,
    asset_service: &dyn AssetServiceTrait,
    accounts: &[Account],
    activities: &[Activity],
    timezone: Option<&str>,
) -> Vec<ConsistencyIssueInfo> {
    let eligible_account_ids: HashSet<&str> = accounts
        .iter()
        .filter(|account| {
            account.is_active
                && !account.is_archived
                && account.tracking_mode == TrackingMode::Transactions
                && matches!(
                    account.account_type.as_str(),
                    account_types::SECURITIES | account_types::CRYPTOCURRENCY
                )
        })
        .map(|account| account.id.as_str())
        .collect();
    if eligible_account_ids.is_empty() {
        return Vec::new();
    }

    let candidates: Vec<&Activity> = activities
        .iter()
        .filter(|activity| {
            activity.is_posted()
                && activity.asset_id.is_some()
                && eligible_account_ids.contains(activity.account_id.as_str())
                && is_lot_creating_basis_source(activity)
                && activity
                    .quantity
                    .is_some_and(|qty| qty.is_sign_positive() && !qty.is_zero())
                && activity.unit_price.is_none_or(|price| price.is_zero())
        })
        .collect();
    if candidates.is_empty() {
        return Vec::new();
    }
    let asset_ids: Vec<String> = candidates
        .iter()
        .filter_map(|activity| activity.asset_id.clone())
        .collect::<HashSet<_>>()
        .into_iter()
        .collect();
    let assets_by_id: HashMap<String, Asset> = asset_service
        .get_assets_by_asset_ids(&asset_ids)
        .await
        .unwrap_or_else(|e| {
            warn!(
                "Failed to load assets for incomplete cost-basis health check: {}",
                e
            );
            Vec::new()
        })
        .into_iter()
        .map(|asset| (asset.id.clone(), asset))
        .collect();

    let mut lots_by_account = HashMap::new();
    let mut disposals_by_account = HashMap::new();
    let close_account_ids: HashSet<&str> = candidates
        .iter()
        .filter(|activity| {
            is_short_cover_candidate(
                activity,
                activity
                    .asset_id
                    .as_ref()
                    .and_then(|id| assets_by_id.get(id)),
            )
        })
        .map(|activity| activity.account_id.as_str())
        .collect();
    for account_id in close_account_ids {
        match lot_repository.get_all_lots_for_account(account_id).await {
            Ok(lots) => {
                lots_by_account.insert(account_id.to_string(), lots);
            }
            Err(e) => warn!(
                "Failed to load lots during incomplete basis health check: {}",
                e
            ),
        }
        match lot_repository
            .get_lot_disposals_for_account(account_id)
            .await
        {
            Ok(disposals) => {
                disposals_by_account.insert(account_id.to_string(), disposals);
            }
            Err(e) => warn!(
                "Failed to load disposals during incomplete basis health check: {}",
                e
            ),
        }
    }

    incomplete_basis_trade_activities_from_data(
        accounts,
        activities,
        &lots_by_account,
        &disposals_by_account,
        &assets_by_id,
        timezone,
    )
}

/// Reports unpriced acquisitions while retaining warnings for unmatched or over-sized covers.
fn incomplete_basis_trade_activities_from_data(
    accounts: &[Account],
    activities: &[Activity],
    lots_by_account: &HashMap<String, Vec<LotRecord>>,
    disposals_by_account: &HashMap<String, Vec<LotDisposal>>,
    assets_by_id: &HashMap<String, Asset>,
    timezone: Option<&str>,
) -> Vec<ConsistencyIssueInfo> {
    let eligible_accounts: HashMap<String, &Account> = accounts
        .iter()
        .filter(|account| {
            account.is_active
                && !account.is_archived
                && account.tracking_mode == TrackingMode::Transactions
                && matches!(
                    account.account_type.as_str(),
                    account_types::SECURITIES | account_types::CRYPTOCURRENCY
                )
        })
        .map(|account| (account.id.clone(), account))
        .collect();

    let tz = parse_user_timezone_or_default(timezone.unwrap_or_default());
    activities
        .iter()
        .filter(|activity| {
            activity.is_posted()
                && activity.asset_id.is_some()
                && eligible_accounts.contains_key(&activity.account_id)
                && is_lot_creating_basis_source(activity)
                // A positive-quantity acquisition with no price yields a zero-cost lot.
                && activity
                    .quantity
                    .is_some_and(|qty| qty.is_sign_positive() && !qty.is_zero())
                && activity.unit_price.is_none_or(|price| price.is_zero())
        })
        .filter(|activity| {
            !is_matched_short_closure(
                activity,
                activity
                    .asset_id
                    .as_ref()
                    .and_then(|id| assets_by_id.get(id)),
                lots_by_account
                    .get(&activity.account_id)
                    .map(Vec::as_slice)
                    .unwrap_or_default(),
                disposals_by_account
                    .get(&activity.account_id)
                    .map(Vec::as_slice)
                    .unwrap_or_default(),
            )
        })
        .filter_map(|activity| {
            let account = eligible_accounts.get(&activity.account_id)?;
            let asset_id = activity.asset_id.as_ref()?;
            let asset = assets_by_id.get(asset_id);
            let asset_symbol = asset
                .and_then(|a| {
                    a.display_code
                        .clone()
                        .or_else(|| a.instrument_symbol.clone())
                })
                .or_else(|| Some(asset_id.clone()));
            let asset_name = asset.and_then(|a| a.name.clone());

            Some(ConsistencyIssueInfo {
                issue_type: super::checks::ConsistencyIssueType::IncompleteValuationBasis,
                record_id: activity.id.clone(),
                description: account.name.clone(),
                account_id: Some(activity.account_id.clone()),
                asset_id: Some(asset_id.clone()),
                first_negative_date: None,
                cash_balance: None,
                total_value_at_date: None,
                account_currency: Some(activity.currency.clone()),
                activity_date: Some(activity_date_in_tz(activity.activity_date, tz)),
                asset_symbol,
                asset_name,
                quantity: activity.quantity.map(|qty| qty.abs()),
                proceeds: None,
                reason: Some(ValuationIssueReason::IncompleteBasisActivity),
                activity_id: Some(activity.id.clone()),
                snapshot_date_raw: None,
                snapshot_source: None,
                snapshot_min_date: None,
                snapshot_max_date: None,
                end_date: None,
                engine_issue: None,
            })
        })
        .collect()
}

/// Matches an activity to a same-account, same-asset short lot, including closed lots.
fn is_activity_short_lot(activity: &Activity, lot: &LotRecord) -> bool {
    lot.account_id == activity.account_id
        && activity.asset_id.as_deref() == Some(lot.asset_id.as_str())
        && lot
            .original_quantity
            .parse::<Decimal>()
            .is_ok_and(|qty| qty < Decimal::ZERO)
}

/// Compares trade intent after applying the existing activity subtype canonicalization.
fn activity_subtype_is(activity: &Activity, subtype: &str) -> bool {
    crate::activities::NewActivity::canonicalize_subtype_for_activity(
        activity.effective_type(),
        activity.subtype.as_deref(),
    )
    .as_deref()
        == Some(subtype)
}

/// Selects explicit covers and option BUYs that the engine may implicitly apply to shorts.
fn is_short_cover_candidate(activity: &Activity, asset: Option<&Asset>) -> bool {
    activity
        .effective_type()
        .eq_ignore_ascii_case(ACTIVITY_TYPE_BUY)
        && (activity_subtype_is(activity, ACTIVITY_SUBTYPE_POSITION_CLOSE)
            || asset.is_some_and(Asset::is_option))
}

/// Requires full signed short-disposal matching and no new lot before exempting a BUY.
fn is_matched_short_closure(
    activity: &Activity,
    asset: Option<&Asset>,
    lots: &[LotRecord],
    disposals: &[LotDisposal],
) -> bool {
    if !is_short_cover_candidate(activity, asset) {
        return false;
    }
    let Some(quantity) = activity.quantity.filter(|qty| *qty > Decimal::ZERO) else {
        return false;
    };
    // A close must not exempt an acquisition that actually opened a long lot.
    if lots
        .iter()
        .any(|lot| lot.open_activity_id.as_deref() == Some(activity.id.as_str()))
    {
        return false;
    }
    let covered = disposals
        .iter()
        .filter(|disposal| {
            disposal.disposal_activity_id == activity.id
                && disposal.account_id == activity.account_id
                && activity.asset_id.as_deref() == Some(disposal.asset_id.as_str())
        })
        .try_fold(Decimal::ZERO, |covered, disposal| {
            let quantity = disposal.quantity.parse::<Decimal>().ok()?;
            if quantity >= Decimal::ZERO
                || !lots
                    .iter()
                    .any(|lot| lot.id == disposal.lot_id && is_activity_short_lot(activity, lot))
            {
                return None;
            }
            covered.checked_add(-quantity)
        });
    covered == Some(quantity)
}

/// Selects BUYs and incoming security transfers whose acquisition price establishes basis.
fn is_lot_creating_basis_source(activity: &Activity) -> bool {
    let activity_type = activity.effective_type();
    if activity_type.eq_ignore_ascii_case(ACTIVITY_TYPE_BUY) {
        return true;
    }

    activity_type.eq_ignore_ascii_case(ACTIVITY_TYPE_TRANSFER_IN)
        && (activity.source_group_id.is_none() || activity.is_external_transfer())
}

/// Flags activities stored without a currency (#1388): FX conversion fails for
/// them, so account values can't be calculated. Covers rows written before the
/// import fix as well as rows arriving later through device sync from an older
/// client, which a one-shot migration could never heal.
fn missing_currency_activities_from_data(
    accounts: &[Account],
    activities: &[Activity],
    timezone: Option<&str>,
) -> Vec<ConsistencyIssueInfo> {
    let eligible_accounts: HashMap<&str, &Account> = accounts
        .iter()
        .filter(|account| account.is_active && !account.is_archived)
        .map(|account| (account.id.as_str(), account))
        .collect();
    if eligible_accounts.is_empty() {
        return Vec::new();
    }

    let tz = parse_user_timezone_or_default(timezone.unwrap_or_default());
    activities
        .iter()
        .filter(|activity| activity.is_posted() && activity.currency.trim().is_empty())
        .filter_map(|activity| {
            let account = eligible_accounts.get(activity.account_id.as_str())?;
            let account_currency =
                Some(account.currency.clone()).filter(|currency| !currency.trim().is_empty());
            Some(ConsistencyIssueInfo {
                issue_type: super::checks::ConsistencyIssueType::MissingActivityCurrency,
                record_id: activity.id.clone(),
                description: account.name.clone(),
                account_id: Some(activity.account_id.clone()),
                asset_id: activity.asset_id.clone(),
                first_negative_date: None,
                cash_balance: None,
                total_value_at_date: None,
                account_currency,
                activity_date: Some(activity_date_in_tz(activity.activity_date, tz)),
                asset_symbol: None,
                asset_name: None,
                quantity: activity.quantity,
                proceeds: None,
                reason: None,
                activity_id: Some(activity.id.clone()),
                snapshot_date_raw: None,
                snapshot_source: None,
                snapshot_min_date: None,
                snapshot_max_date: None,
                end_date: None,
                engine_issue: None,
            })
        })
        .collect()
}

/// What the engine decided about activities (rejected, oversold, posted
/// without an amount), labelled with their account and local date. Issues of
/// activities no longer on record are dropped until the next run replaces
/// them.
fn engine_activity_issues(
    issues: Vec<ActivityIssue>,
    accounts: &[Account],
    activities: &[Activity],
    timezone: Option<&str>,
    reported_elsewhere: &HashSet<&str>,
) -> Vec<ConsistencyIssueInfo> {
    let account_names: HashMap<&str, &str> = accounts
        .iter()
        .map(|account| (account.id.as_str(), account.name.as_str()))
        .collect();
    let by_id: HashMap<&str, &Activity> = activities
        .iter()
        .map(|activity| (activity.id.as_str(), activity))
        .collect();
    let tz = parse_user_timezone_or_default(timezone.unwrap_or_default());
    issues
        .into_iter()
        // Activities another check already reports with its own fix (the
        // option expiry check) are left to it. Those it missed stay here.
        .filter(|issue| !reported_elsewhere.contains(issue.activity_id.as_str()))
        .filter_map(|issue| {
            let activity = by_id.get(issue.activity_id.as_str())?;
            let issue_type = match issue.kind {
                ActivityIssueKind::Rejected => ConsistencyIssueType::RejectedActivity,
                ActivityIssueKind::Oversold => ConsistencyIssueType::OversoldActivity,
                ActivityIssueKind::MissingAmount => ConsistencyIssueType::MissingActivityAmount,
            };
            Some(ConsistencyIssueInfo {
                issue_type,
                record_id: activity.id.clone(),
                description: account_names
                    .get(activity.account_id.as_str())
                    .map(|name| name.to_string())
                    .unwrap_or_else(|| activity.account_id.clone()),
                account_id: Some(activity.account_id.clone()),
                asset_id: activity.asset_id.clone(),
                first_negative_date: None,
                cash_balance: None,
                total_value_at_date: None,
                account_currency: None,
                activity_date: Some(activity_date_in_tz(activity.activity_date, tz)),
                asset_symbol: None,
                asset_name: None,
                quantity: activity.quantity,
                proceeds: None,
                reason: None,
                activity_id: Some(activity.id.clone()),
                snapshot_date_raw: None,
                snapshot_source: None,
                snapshot_min_date: None,
                snapshot_max_date: None,
                end_date: None,
                engine_issue: Some(issue),
            })
        })
        .collect()
}

trait SnapshotHistoryView {
    fn for_each_day(&self, visitor: &mut dyn FnMut(NaiveDate, &AccountStateSnapshot));
    fn for_each_source_snapshot(&self, visitor: &mut dyn FnMut(NaiveDate, &AccountStateSnapshot));
    fn end_date(&self) -> Option<NaiveDate>;
}

impl SnapshotHistoryView for Vec<AccountStateSnapshot> {
    fn for_each_day(&self, visitor: &mut dyn FnMut(NaiveDate, &AccountStateSnapshot)) {
        for snapshot in self {
            visitor(snapshot.snapshot_date, snapshot);
        }
    }

    fn for_each_source_snapshot(&self, visitor: &mut dyn FnMut(NaiveDate, &AccountStateSnapshot)) {
        self.for_each_day(visitor);
    }

    fn end_date(&self) -> Option<NaiveDate> {
        self.iter().map(|snapshot| snapshot.snapshot_date).max()
    }
}

impl SnapshotHistoryView for HoldingsTimeline {
    fn for_each_day(&self, visitor: &mut dyn FnMut(NaiveDate, &AccountStateSnapshot)) {
        for day in self.iter() {
            visitor(day.date, day.snapshot);
        }
    }

    fn for_each_source_snapshot(&self, visitor: &mut dyn FnMut(NaiveDate, &AccountStateSnapshot)) {
        for snapshot in self.keyframes() {
            visitor(snapshot.snapshot_date, snapshot);
        }
    }

    fn end_date(&self) -> Option<NaiveDate> {
        HoldingsTimeline::end_date(self)
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) async fn gather_valuation_quality_issues(
    valuation_service: &dyn ValuationServiceTrait,
    snapshot_service: &dyn SnapshotServiceTrait,
    asset_service: &dyn AssetServiceTrait,
    quote_service: &dyn QuoteServiceTrait,
    account_ids: &[String],
    account_name_map: &HashMap<String, String>,
    account_tracking: &HashMap<String, TrackingMode>,
) -> Vec<ConsistencyIssueInfo> {
    if account_ids.is_empty() {
        return Vec::new();
    }

    let histories = valuation_service
        .get_historical_valuations_by_account(account_ids, None, None)
        .unwrap_or_else(|error| {
            warn!("Failed to check generated valuation quality: {}", error);
            HashMap::new()
        });
    let snapshots_by_account = valuation_timelines_by_account(snapshot_service, account_ids);
    let expected_dates_by_account = expected_valuation_dates_by_account(&snapshots_by_account);
    let mut source_asset_ids = HashSet::new();
    for snapshots in snapshots_by_account.values() {
        snapshots.for_each_source_snapshot(&mut |_, snapshot| {
            source_asset_ids.extend(
                snapshot
                    .positions
                    .values()
                    .filter(|position| !position.is_alternative && !position.quantity.is_zero())
                    .map(|position| position.asset_id.clone()),
            );
        });
    }
    let mut source_asset_ids: Vec<String> = source_asset_ids.into_iter().collect();
    source_asset_ids.sort();
    let quote_bounds = match usable_quote_bounds(quote_service, &source_asset_ids) {
        Ok(bounds) => Some(bounds),
        Err(error) => {
            warn!(
                "Failed to load quote coverage for valuation health check: {}",
                error
            );
            None
        }
    };

    let mut issues = valuation_quality_issues_from_histories(
        &histories,
        Some(&expected_dates_by_account),
        account_name_map,
    );

    issues.extend(
        valuation_value_issues_from_snapshots(
            &snapshots_by_account,
            account_name_map,
            asset_service,
            quote_bounds.as_ref(),
        )
        .await,
    );

    issues.extend(
        valuation_basis_issues_from_snapshots(
            &snapshots_by_account,
            account_name_map,
            account_tracking,
            asset_service,
        )
        .await,
    );

    issues
}

/// Each asset's quote dates, starting at the first close the engine uses: it
/// drops a zero, so an asset without a usable close has none. One sparse read
/// finds the assets whose first close is unusable, and only their histories
/// are read. The stored dates stay as they are for loans, whose value can be
/// zero.
fn usable_quote_bounds(
    quote_service: &dyn QuoteServiceTrait,
    asset_ids: &[String],
) -> Result<HashMap<String, (NaiveDate, NaiveDate)>> {
    let mut bounds = quote_service.get_quote_bounds_for_assets(asset_ids)?;
    let first_days: Vec<(String, NaiveDate)> = bounds
        .iter()
        .map(|(asset_id, (first_day, _))| (asset_id.clone(), *first_day))
        .collect();
    let first_quotes = quote_service
        .get_sparse_asset_market_facts(&first_days)?
        .quotes_by_request;
    for ((asset_id, _), quote) in first_quotes {
        if is_usable_close(quote.close) {
            continue;
        }
        let first_usable = quote_service
            .get_historical_quotes(&asset_id)?
            .iter()
            .filter(|quote| is_usable_close(quote.close))
            .map(|quote| quote.timestamp.date_naive())
            .min();
        match (first_usable, bounds.get_mut(&asset_id)) {
            (Some(day), Some((first_day, _))) => *first_day = day,
            _ => {
                bounds.remove(&asset_id);
            }
        }
    }
    Ok(bounds)
}

/// A held asset that could not be priced across one or more valuation dates.
#[derive(Debug)]
struct ValueAssetIssue {
    account_id: String,
    account_name: String,
    asset_id: String,
    first_date: NaiveDate,
    last_date: NaiveDate,
    valuation_days: usize,
}

/// Attributes incomplete generated values to saved holdings whose quote history
/// starts after the holding became active (or has no usable quotes at all).
async fn valuation_value_issues_from_snapshots<S: SnapshotHistoryView>(
    snapshots_by_account: &HashMap<String, S>,
    account_name_map: &HashMap<String, String>,
    asset_service: &dyn AssetServiceTrait,
    quote_bounds: Option<&HashMap<String, (NaiveDate, NaiveDate)>>,
) -> Vec<ConsistencyIssueInfo> {
    let per_asset =
        value_asset_issues_from_snapshots(snapshots_by_account, account_name_map, quote_bounds);

    let asset_ids: Vec<String> = per_asset
        .iter()
        .map(|issue| issue.asset_id.clone())
        .collect::<HashSet<_>>()
        .into_iter()
        .collect();
    let assets_by_id: HashMap<String, Asset> = if asset_ids.is_empty() {
        HashMap::new()
    } else {
        asset_service
            .get_assets_by_asset_ids(&asset_ids)
            .await
            .unwrap_or_else(|error| {
                warn!(
                    "Failed to load assets for incomplete market-value health check: {}",
                    error
                );
                Vec::new()
            })
            .into_iter()
            .map(|asset| (asset.id.clone(), asset))
            .collect()
    };

    per_asset
        .into_iter()
        .map(|issue| value_asset_consistency_issue(issue, &assets_by_id))
        .collect()
}

/// Derives per-asset quote gaps from saved snapshot intervals only.
fn value_asset_issues_from_snapshots<S: SnapshotHistoryView>(
    snapshots_by_account: &HashMap<String, S>,
    account_name_map: &HashMap<String, String>,
    quote_bounds: Option<&HashMap<String, (NaiveDate, NaiveDate)>>,
) -> Vec<ValueAssetIssue> {
    let Some(quote_bounds) = quote_bounds else {
        return Vec::new();
    };
    let mut per_asset: HashMap<(String, String), ValueAssetIssue> = HashMap::new();

    let mut account_ids: Vec<&String> = snapshots_by_account.keys().collect();
    account_ids.sort();

    for account_id in account_ids {
        let account_name = account_name_map
            .get(account_id)
            .cloned()
            .unwrap_or_else(|| account_id.clone());
        let snapshots = &snapshots_by_account[account_id];
        let Some(timeline_end) = snapshots.end_date() else {
            continue;
        };
        let mut keyframes = Vec::new();
        snapshots.for_each_source_snapshot(&mut |date, snapshot| {
            let asset_ids = snapshot
                .positions
                .values()
                .filter(|position| !position.is_alternative && !position.quantity.is_zero())
                .map(|position| position.asset_id.clone())
                .collect::<HashSet<_>>();
            keyframes.push((date, asset_ids));
        });
        keyframes.sort_by_key(|(date, _)| *date);

        for (index, (interval_start, asset_ids)) in keyframes.iter().enumerate() {
            let interval_end = keyframes
                .get(index + 1)
                .and_then(|(date, _)| date.pred_opt())
                .unwrap_or(timeline_end);

            for asset_id in asset_ids {
                let gap_end = match quote_bounds.get(asset_id) {
                    Some((first_quote, _)) if *first_quote <= *interval_start => continue,
                    Some((first_quote, _)) => first_quote.pred_opt().unwrap_or(*interval_start),
                    None => interval_end,
                }
                .min(interval_end);
                if *interval_start > gap_end {
                    continue;
                }

                let valuation_days = (gap_end - *interval_start).num_days() as usize + 1;
                per_asset
                    .entry((account_id.clone(), asset_id.clone()))
                    .and_modify(|issue| {
                        issue.first_date = issue.first_date.min(*interval_start);
                        issue.last_date = issue.last_date.max(gap_end);
                        issue.valuation_days += valuation_days;
                    })
                    .or_insert_with(|| ValueAssetIssue {
                        account_id: account_id.clone(),
                        account_name: account_name.clone(),
                        asset_id: asset_id.clone(),
                        first_date: *interval_start,
                        last_date: gap_end,
                        valuation_days,
                    });
            }
        }
    }

    let mut per_asset: Vec<ValueAssetIssue> = per_asset.into_values().collect();
    per_asset.sort_by(|a, b| {
        a.account_id
            .cmp(&b.account_id)
            .then_with(|| a.asset_id.cmp(&b.asset_id))
    });
    per_asset
}

/// Labels a derived value-coverage issue with asset display info and classifies
/// it as a missing manual valuation vs a missing market quote.
fn value_asset_consistency_issue(
    issue: ValueAssetIssue,
    assets_by_id: &HashMap<String, Asset>,
) -> ConsistencyIssueInfo {
    let asset = assets_by_id.get(&issue.asset_id);
    let symbol = asset
        .and_then(|asset| asset.display_code.clone())
        .unwrap_or_else(|| issue.asset_id.clone());
    let asset_name = asset.and_then(|asset| asset.name.clone());
    let is_manual = asset.map(asset_is_manual).unwrap_or(false);
    let reason = if is_manual {
        ValuationIssueReason::MissingManualValuation
    } else {
        ValuationIssueReason::MissingMarketQuote
    };
    let description = format!(
        "{} in {} - missing valuation source from {} to {} ({} day(s))",
        symbol, issue.account_name, issue.first_date, issue.last_date, issue.valuation_days
    );

    ConsistencyIssueInfo {
        issue_type: super::checks::ConsistencyIssueType::IncompleteValuationValue,
        record_id: format!(
            "{}:{}:{}:{}",
            issue.account_id, issue.asset_id, issue.first_date, issue.last_date
        ),
        description,
        account_id: Some(issue.account_id),
        asset_id: Some(issue.asset_id),
        first_negative_date: None,
        cash_balance: None,
        total_value_at_date: None,
        account_currency: None,
        activity_date: Some(issue.first_date),
        asset_symbol: Some(symbol),
        asset_name,
        quantity: None,
        proceeds: None,
        reason: Some(reason),
        activity_id: None,
        snapshot_date_raw: None,
        snapshot_source: None,
        snapshot_min_date: None,
        snapshot_max_date: None,
        end_date: Some(issue.last_date),
        engine_issue: None,
    }
}

/// Returns true when an asset is priced manually (no automatic market feed).
fn asset_is_manual(asset: &Asset) -> bool {
    asset.quote_mode == QuoteMode::Manual
}

fn valuation_timelines_by_account(
    snapshot_service: &dyn SnapshotServiceTrait,
    account_ids: &[String],
) -> HashMap<String, HoldingsTimeline> {
    let mut timelines_by_account = HashMap::new();

    for account_id in account_ids {
        match snapshot_service.get_holdings_timeline(account_id, None, None) {
            Ok(timeline) => {
                if !timeline.is_empty() {
                    timelines_by_account.insert(account_id.clone(), timeline);
                }
            }
            Err(error) => {
                warn!(
                    "Failed to check generated valuation coverage for account {}: {}",
                    account_id, error
                );
            }
        }
    }

    timelines_by_account
}

fn expected_valuation_dates_by_account<S: SnapshotHistoryView>(
    snapshots_by_account: &HashMap<String, S>,
) -> HashMap<String, HashSet<NaiveDate>> {
    snapshots_by_account
        .iter()
        .map(|(account_id, snapshots)| {
            let mut dates = HashSet::new();
            snapshots.for_each_day(&mut |date, _| {
                dates.insert(date);
            });
            (account_id.clone(), dates)
        })
        .collect()
}

fn valuation_quality_issues_from_histories(
    histories: &HashMap<String, Vec<DailyAccountValuation>>,
    expected_dates_by_account: Option<&HashMap<String, HashSet<NaiveDate>>>,
    account_name_map: &HashMap<String, String>,
) -> Vec<ConsistencyIssueInfo> {
    let mut issues = Vec::new();

    let mut account_ids: HashSet<String> = histories.keys().cloned().collect();
    if let Some(expected_dates_by_account) = expected_dates_by_account {
        account_ids.extend(expected_dates_by_account.keys().cloned());
    }
    let mut account_ids: Vec<String> = account_ids.into_iter().collect();
    account_ids.sort();

    for account_id in account_ids {
        let account_name = account_name_map
            .get(&account_id)
            .cloned()
            .unwrap_or_else(|| account_id.clone());
        let history = histories
            .get(&account_id)
            .map(Vec::as_slice)
            .unwrap_or_default();

        if let Some(expected_dates_by_account) = expected_dates_by_account {
            if let Some(expected_dates) = expected_dates_by_account.get(&account_id) {
                let valuation_dates: HashSet<NaiveDate> =
                    history.iter().map(|row| row.valuation_date).collect();
                let mut first_missing = None;
                let mut last_missing = None;
                let mut missing_count = 0usize;
                for date in expected_dates
                    .iter()
                    .copied()
                    .filter(|date| !valuation_dates.contains(date))
                {
                    first_missing =
                        Some(first_missing.map_or(date, |first: NaiveDate| first.min(date)));
                    last_missing =
                        Some(last_missing.map_or(date, |last: NaiveDate| last.max(date)));
                    missing_count += 1;
                }
                if let (Some(first), Some(last)) = (first_missing, last_missing) {
                    issues.push(missing_valuation_issue(
                        &account_id,
                        first,
                        last,
                        missing_count,
                        &account_name,
                    ));
                }
            }
        }
    }

    issues
}

/// A source-precise incomplete-cost-basis issue: either a specific acquiring
/// activity (transactions-tracked) or a holdings snapshot position
/// (holdings-tracked) that carries no cost basis.
#[derive(Debug)]
struct BasisSourceIssue {
    account_id: String,
    account_name: String,
    asset_id: String,
    /// The acquiring activity to fix (transactions-tracked only).
    activity_id: Option<String>,
    /// Date the incomplete basis is observed. For a holdings snapshot position,
    /// the first holdings entry of the latest stretch that lacks it.
    observed_date: NaiveDate,
    /// The last holdings entry of that stretch, when it has more than one.
    last_observed_date: Option<NaiveDate>,
    reason: ValuationIssueReason,
}

/// Detects incomplete cost basis at its source. On a HOLDINGS-tracked account
/// the cost lives on each snapshot
/// position; on a TRANSACTIONS-tracked account it comes from the acquiring
/// activity that opened the lot, so each unpriced lot is reported against its
/// `source_activity_id` for a precise deep-link.
async fn valuation_basis_issues_from_snapshots<S: SnapshotHistoryView>(
    snapshots_by_account: &HashMap<String, S>,
    account_name_map: &HashMap<String, String>,
    account_tracking: &HashMap<String, TrackingMode>,
    asset_service: &dyn AssetServiceTrait,
) -> Vec<ConsistencyIssueInfo> {
    let raws = basis_source_issues_from_snapshots(
        snapshots_by_account,
        account_name_map,
        account_tracking,
    );

    let asset_ids: Vec<String> = raws
        .iter()
        .map(|raw| raw.asset_id.clone())
        .collect::<HashSet<_>>()
        .into_iter()
        .collect();
    let assets_by_id: HashMap<String, Asset> = if asset_ids.is_empty() {
        HashMap::new()
    } else {
        asset_service
            .get_assets_by_asset_ids(&asset_ids)
            .await
            .unwrap_or_else(|error| {
                warn!(
                    "Failed to load assets for incomplete cost-basis health check: {}",
                    error
                );
                Vec::new()
            })
            .into_iter()
            .map(|asset| (asset.id.clone(), asset))
            .collect()
    };

    raws.into_iter()
        .map(|raw| basis_source_consistency_issue(raw, &assets_by_id))
        .collect()
}

/// Pure detection (sync, testable) for HOLDINGS-tracked accounts: a snapshot
/// position with no cost basis. Transaction-tracked accounts are handled at the
/// source by [`gather_incomplete_basis_trade_activities`], which points at the
/// exact acquiring activity that lacks a price.
///
/// One issue per holding (account and asset), not one per holdings entry: a
/// holding with no cost in fifty entries is one thing to fix. The issue covers
/// the holding's latest stretch of entries that lack a cost and carries that
/// stretch's first and last entry.
///
/// The first entry of the stretch is the issue's identity. Adding another entry
/// to the same stretch keeps it, so a dismissal holds. Losing the cost again
/// after an entry that had one starts a new stretch, a new identity, and an
/// issue the earlier dismissal does not cover. An old stretch still counts
/// after later entries were given a cost.
fn basis_source_issues_from_snapshots<S: SnapshotHistoryView>(
    snapshots_by_account: &HashMap<String, S>,
    account_name_map: &HashMap<String, String>,
    account_tracking: &HashMap<String, TrackingMode>,
) -> Vec<BasisSourceIssue> {
    let mut raws: Vec<BasisSourceIssue> = Vec::new();
    let mut account_ids: Vec<&String> = snapshots_by_account.keys().collect();
    account_ids.sort();

    for account_id in account_ids {
        // Only holdings-tracked accounts derive cost basis from the snapshot.
        if !matches!(
            account_tracking.get(account_id),
            Some(TrackingMode::Holdings)
        ) {
            continue;
        }
        let account_name = account_name_map
            .get(account_id)
            .cloned()
            .unwrap_or_else(|| account_id.clone());
        // Each holdings entry with the assets whose position lacks a cost in it.
        let mut entries: Vec<(NaiveDate, BTreeSet<String>)> = Vec::new();
        snapshots_by_account[account_id].for_each_source_snapshot(
            &mut |snapshot_date, snapshot| {
                let lacking_cost = snapshot
                    .positions
                    .values()
                    .filter(|position| !position.is_alternative && !position.quantity.is_zero())
                    .filter(|position| {
                        matches!(
                            position.basis_status(),
                            BasisStatus::Unknown | BasisStatus::PartialUnknown
                        )
                    })
                    .map(|position| position.asset_id.clone())
                    .collect();
                entries.push((snapshot_date, lacking_cost));
            },
        );
        entries.sort_by_key(|(snapshot_date, _)| *snapshot_date);

        // Asset -> first and last entry of its latest stretch. A stretch ends at
        // an entry where the holding has a cost or is not held, so the next
        // entry that lacks one starts a new stretch.
        let mut latest_stretches: BTreeMap<String, (NaiveDate, NaiveDate)> = BTreeMap::new();
        let mut previous_lacking_cost: Option<&BTreeSet<String>> = None;
        for (snapshot_date, lacking_cost) in &entries {
            for asset_id in lacking_cost {
                let continues = previous_lacking_cost.is_some_and(|prev| prev.contains(asset_id));
                match latest_stretches.get_mut(asset_id) {
                    Some((_, last)) if continues => *last = *snapshot_date,
                    _ => {
                        latest_stretches.insert(asset_id.clone(), (*snapshot_date, *snapshot_date));
                    }
                }
            }
            previous_lacking_cost = Some(lacking_cost);
        }

        for (asset_id, (first, last)) in latest_stretches {
            raws.push(BasisSourceIssue {
                account_id: account_id.clone(),
                account_name: account_name.clone(),
                asset_id,
                activity_id: None,
                observed_date: first,
                last_observed_date: (last > first).then_some(last),
                reason: ValuationIssueReason::IncompleteBasisSnapshot,
            });
        }
    }

    raws
}

fn basis_source_consistency_issue(
    raw: BasisSourceIssue,
    assets_by_id: &HashMap<String, Asset>,
) -> ConsistencyIssueInfo {
    let asset = assets_by_id.get(&raw.asset_id);
    let symbol = asset
        .and_then(|asset| asset.display_code.clone())
        .unwrap_or_else(|| raw.asset_id.clone());
    let asset_name = asset.and_then(|asset| asset.name.clone());

    let record_id = match &raw.activity_id {
        Some(activity_id) => format!("basis:{}:{}", raw.account_id, activity_id),
        None => format!(
            "basis:{}:{}:{}",
            raw.account_id, raw.asset_id, raw.observed_date
        ),
    };
    let description = format!("{} in {} - missing cost basis", symbol, raw.account_name);

    ConsistencyIssueInfo {
        issue_type: super::checks::ConsistencyIssueType::IncompleteValuationBasis,
        record_id,
        description,
        account_id: Some(raw.account_id),
        asset_id: Some(raw.asset_id),
        first_negative_date: None,
        cash_balance: None,
        total_value_at_date: None,
        account_currency: None,
        activity_date: Some(raw.observed_date),
        asset_symbol: Some(symbol),
        asset_name,
        quantity: None,
        proceeds: None,
        reason: Some(raw.reason),
        activity_id: raw.activity_id,
        snapshot_date_raw: None,
        snapshot_source: None,
        snapshot_min_date: None,
        snapshot_max_date: None,
        end_date: raw.last_observed_date,
        engine_issue: None,
    }
}

fn missing_valuation_issue(
    account_id: &str,
    first_date: NaiveDate,
    last_date: NaiveDate,
    missing_count: usize,
    account_name: &str,
) -> ConsistencyIssueInfo {
    ConsistencyIssueInfo {
        issue_type: super::checks::ConsistencyIssueType::MissingGeneratedValuation,
        record_id: format!("{}:{}:{}", account_id, first_date, last_date),
        description: format!(
            "{} - {} missing generated day(s) from {} to {}",
            account_name, missing_count, first_date, last_date
        ),
        account_id: Some(account_id.to_string()),
        asset_id: None,
        first_negative_date: None,
        cash_balance: None,
        total_value_at_date: None,
        account_currency: None,
        activity_date: Some(first_date),
        asset_symbol: None,
        asset_name: None,
        quantity: None,
        proceeds: None,
        reason: None,
        activity_id: None,
        snapshot_date_raw: None,
        snapshot_source: None,
        snapshot_min_date: None,
        snapshot_max_date: None,
        end_date: None,
        engine_issue: None,
    }
}

fn health_sell_net_proceeds(activity: &Activity, asset: Option<&Asset>) -> Decimal {
    let unit_multiplier = asset
        .map(Asset::contract_multiplier)
        .unwrap_or(Decimal::ONE);

    ActivityEconomicsResolver::resolve_cash(activity, unit_multiplier)
        .signed_cash_effect
        .unwrap_or(Decimal::ZERO)
}

fn transfer_leg_detail(
    activity: &Activity,
    account_names: &HashMap<String, String>,
    timezone: chrono_tz::Tz,
) -> TransferLegDetail {
    TransferLegDetail {
        account_id: activity.account_id.clone(),
        account_name: account_names
            .get(&activity.account_id)
            .cloned()
            .unwrap_or_else(|| "Account".to_string()),
        activity_type: activity.effective_type().to_string(),
        amount: activity.amount,
        currency: activity.currency.clone(),
        date: activity_date_in_tz(activity.activity_date, timezone),
    }
}

#[async_trait]
impl HealthServiceTrait for HealthService {
    async fn run_checks(&self, _base_currency: &str) -> Result<HealthStatus> {
        // This method requires external data gathering
        // In practice, the caller should use run_checks_with_data instead
        // Return cached status or empty status
        if let Some(cached) = self.cache.read().await.entry.as_ref() {
            return Ok(cached.status.clone());
        }
        Ok(HealthStatus::healthy())
    }

    async fn run_checks_with_data(
        &self,
        base_currency: &str,
        total_portfolio_value: f64,
        holdings: &[AssetHoldingInfo],
        latest_quote_times: &std::collections::HashMap<String, chrono::DateTime<chrono::Utc>>,
        quote_sync_errors: &[QuoteSyncErrorInfo],
        fx_pairs: &[FxPairInfo],
        fx_conflicts: &[FxConflictInfo],
        unclassified_assets: &[UnclassifiedAssetInfo],
        consistency_issues: &[ConsistencyIssueInfo],
        legacy_migration_info: &Option<LegacyMigrationInfo>,
        unconfigured_accounts: &[UnconfiguredAccountInfo],
        configured_timezone: Option<&str>,
        client_timezone: Option<&str>,
        invalid_transfer_groups: &[InvalidTransferGroupInfo],
        split_asset_pairs: &[SplitAssetPair],
    ) -> Result<HealthStatus> {
        // Call the inherent method
        HealthService::run_checks_with_data(
            self,
            base_currency,
            total_portfolio_value,
            holdings,
            latest_quote_times,
            quote_sync_errors,
            fx_pairs,
            fx_conflicts,
            unclassified_assets,
            consistency_issues,
            legacy_migration_info,
            unconfigured_accounts,
            configured_timezone,
            client_timezone,
            invalid_transfer_groups,
            split_asset_pairs,
        )
        .await
    }

    async fn get_cached_status(&self) -> Option<HealthStatus> {
        let cache = self.cache.read().await;
        cache.entry.as_ref().map(|c| {
            let mut status = c.status.clone();
            // Mark as stale if older than 5 minutes
            if Utc::now() - c.cached_at > Duration::minutes(5) {
                status.mark_stale();
            }
            status
        })
    }

    async fn dismiss_issue(&self, issue_id: &str, data_hash: &str) -> Result<()> {
        let dismissal = IssueDismissal::new(issue_id, data_hash);
        self.dismissal_store.save_dismissal(&dismissal).await?;
        self.clear_cache().await;
        info!("Dismissed health issue: {}", issue_id);
        Ok(())
    }

    async fn restore_issue(&self, issue_id: &str) -> Result<()> {
        self.dismissal_store.remove_dismissal(issue_id).await?;
        self.clear_cache().await;
        info!("Restored health issue: {}", issue_id);
        Ok(())
    }

    async fn get_dismissed_ids(&self) -> Result<Vec<String>> {
        let dismissals = self.dismissal_store.get_dismissals().await?;
        Ok(dismissals.into_iter().map(|d| d.issue_id).collect())
    }

    async fn execute_fix(&self, action: &FixAction) -> Result<()> {
        info!("Executing fix action: {} ({})", action.label, action.id);

        let result = match action.id.as_str() {
            "sync_prices" | "retry_sync" => {
                // Parse asset IDs from payload
                let _asset_ids: Vec<String> = serde_json::from_value(action.payload.clone())
                    .map_err(|e| HealthError::invalid_payload(&action.id, e.to_string()))?;

                // TODO: Call quote sync service to refresh prices
                // This will be wired up when integrating with the service context
                warn!("{} fix action not yet implemented", action.id);
                Ok(())
            }
            _ => Err(HealthError::UnknownFixAction(action.id.clone()).into()),
        };

        // Clear cache after fix so next check shows updated results
        self.clear_cache().await;
        result
    }

    async fn clear_cache(&self) {
        let mut cache = self.cache.write().await;
        cache.generation = cache.generation.wrapping_add(1);
        cache.entry = None;
        debug!("Health status cache cleared");
    }

    async fn get_config(&self) -> HealthConfig {
        self.config.read().await.clone()
    }

    async fn update_config(&self, config: HealthConfig) -> Result<()> {
        // Validate config
        if config.price_stale_warning_hours == 0 {
            return Err(HealthError::InvalidConfig(
                "price_stale_warning_hours must be > 0".to_string(),
            )
            .into());
        }
        if config.price_stale_warning_hours >= config.price_stale_critical_hours {
            return Err(HealthError::InvalidConfig(
                "price_stale_warning_hours must be < price_stale_critical_hours".to_string(),
            )
            .into());
        }
        if config.fx_stale_warning_hours == 0 {
            return Err(HealthError::InvalidConfig(
                "fx_stale_warning_hours must be > 0".to_string(),
            )
            .into());
        }
        if config.fx_stale_warning_hours >= config.fx_stale_critical_hours {
            return Err(HealthError::InvalidConfig(
                "fx_stale_warning_hours must be < fx_stale_critical_hours".to_string(),
            )
            .into());
        }

        *self.config.write().await = config;
        info!("Health configuration updated");
        Ok(())
    }

    async fn run_full_checks(
        &self,
        read_settings: &(dyn Fn() -> (String, Option<String>) + Sync),
        account_service: Arc<dyn AccountServiceTrait>,
        holdings_service: Arc<dyn HoldingsServiceTrait>,
        quote_service: Arc<dyn QuoteServiceTrait>,
        asset_service: Arc<dyn AssetServiceTrait>,
        taxonomy_service: Arc<dyn TaxonomyServiceTrait>,
        valuation_service: Arc<dyn ValuationServiceTrait>,
        snapshot_service: Arc<dyn SnapshotServiceTrait>,
        activity_service: Arc<dyn ActivityServiceTrait>,
        lot_repository: Arc<dyn LotRepositoryTrait>,
        client_timezone: Option<&str>,
    ) -> Result<HealthStatus> {
        HealthService::run_full_checks(
            self,
            read_settings,
            account_service,
            holdings_service,
            quote_service,
            asset_service,
            taxonomy_service,
            valuation_service,
            snapshot_service,
            activity_service,
            lot_repository,
            client_timezone,
        )
        .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::activities::{
        ActivityStatus, ACTIVITY_TYPE_TRANSFER_IN, ACTIVITY_TYPE_TRANSFER_OUT,
    };
    use crate::assets::{Asset, AssetKind, InstrumentType, QuoteMode};
    use crate::portfolio::snapshot::Position;
    use crate::portfolio::valuation::{ExternalFlowSource, ValuationStatus};
    use chrono::TimeZone;
    use rust_decimal_macros::dec;
    use serde_json::json;
    use std::collections::{HashMap, HashSet};

    #[test]
    fn fx_health_uses_the_selected_route_and_keeps_missing_and_stale_distinct() {
        use crate::fx::{ExchangeRate, FxService};
        use crate::test_support::in_memory::InMemoryFxRepository;
        let now = Utc.with_ymd_and_hms(2026, 11, 17, 18, 0, 0).unwrap();
        let _clock = crate::utils::clock::freeze(now);
        let quote = |from: &str, to: &str, hours| ExchangeRate {
            id: format!("FX:{from}/{to}"),
            from_currency: from.into(),
            to_currency: to.into(),
            rate: Decimal::ONE,
            source: "YAHOO".into(),
            timestamp: now - Duration::hours(hours),
        };
        let ctx = HealthContext::with_timestamp(HealthConfig::default(), "AED", 100.0, now);
        for (rates, expected) in [
            (vec![quote("COP", "USD", 1), quote("USD", "AED", 2)], None),
            (
                vec![
                    quote("EUR", "COP", 1),
                    quote("EUR", "GBP", 240),
                    quote("GBP", "AED", 1),
                ],
                Some("fx_stale_error"),
            ),
            (
                vec![
                    quote("COP", "AED", 240),
                    quote("COP", "USD", 1),
                    quote("USD", "AED", 1),
                ],
                Some("fx_stale_error"),
            ),
            (vec![quote("USD", "AED", 1)], Some("fx_missing")),
        ] {
            let fx = FxService::new(Arc::new(InMemoryFxRepository::new(rates)));
            fx.initialize().unwrap();
            let pair = fx_pair_info(&fx, "COP", "AED", Some(100.0)).unwrap();
            let issues = FxIntegrityCheck::new().analyze(&[pair], &ctx);
            assert_eq!(
                issues.first().and_then(|issue| issue.code.as_deref()),
                expected
            );
            assert!(fx_pair_info(&fx, "GBp", "GBP", Some(100.0)).is_none());
        }
    }

    /// Mock dismissal store for testing.
    struct MockDismissalStore {
        dismissals: RwLock<Vec<IssueDismissal>>,
    }

    impl MockDismissalStore {
        fn new() -> Self {
            Self {
                dismissals: RwLock::new(Vec::new()),
            }
        }
    }

    #[async_trait]
    impl HealthDismissalStore for MockDismissalStore {
        async fn save_dismissal(&self, dismissal: &IssueDismissal) -> Result<()> {
            let mut dismissals = self.dismissals.write().await;
            dismissals.retain(|d| d.issue_id != dismissal.issue_id);
            dismissals.push(dismissal.clone());
            Ok(())
        }

        async fn remove_dismissal(&self, issue_id: &str) -> Result<()> {
            let mut dismissals = self.dismissals.write().await;
            dismissals.retain(|d| d.issue_id != issue_id);
            Ok(())
        }

        async fn get_dismissals(&self) -> Result<Vec<IssueDismissal>> {
            Ok(self.dismissals.read().await.clone())
        }

        async fn get_dismissal(&self, issue_id: &str) -> Result<Option<IssueDismissal>> {
            let dismissals = self.dismissals.read().await;
            Ok(dismissals.iter().find(|d| d.issue_id == issue_id).cloned())
        }

        async fn clear_all(&self) -> Result<()> {
            self.dismissals.write().await.clear();
            Ok(())
        }
    }

    fn transfer_activity(
        id: &str,
        account_id: &str,
        activity_type: &str,
        source_group_id: Option<&str>,
        is_external: bool,
        status: ActivityStatus,
    ) -> Activity {
        let now = Utc.with_ymd_and_hms(2026, 6, 8, 12, 0, 0).unwrap();
        Activity {
            description: None,
            id: id.to_string(),
            account_id: account_id.to_string(),
            asset_id: None,
            activity_type: activity_type.to_string(),
            activity_type_override: None,
            source_type: None,
            subtype: None,
            status,
            activity_date: now,
            settlement_date: None,
            quantity: None,
            unit_price: None,
            amount: Some(dec!(100)),
            fee: None,
            tax: None,
            currency: "CAD".to_string(),
            fx_rate: None,
            notes: None,
            metadata: is_external.then(|| json!({ "flow": { "is_external": true } })),
            source_system: Some("CSV".to_string()),
            source_record_id: None,
            source_group_id: source_group_id.map(str::to_string),
            idempotency_key: None,
            import_run_id: None,
            is_user_modified: false,
            needs_review: false,
            created_at: now,
            updated_at: now,
        }
    }

    fn health_account(id: &str, account_type: &str, tracking_mode: TrackingMode) -> Account {
        let now = Utc.with_ymd_and_hms(2026, 6, 8, 12, 0, 0).unwrap();
        Account {
            id: id.to_string(),
            name: "Business Investment".to_string(),
            account_type: account_type.to_string(),
            group: None,
            currency: "USD".to_string(),
            is_default: false,
            is_active: true,
            created_at: now.naive_utc(),
            updated_at: now.naive_utc(),
            platform_id: None,
            account_number: None,
            meta: None,
            provider: None,
            provider_account_id: None,
            is_archived: false,
            tracking_mode,
        }
    }

    #[test]
    fn negative_balance_check_covers_transaction_investment_accounts_only() {
        let accounts = vec![
            health_account(
                "brokerage",
                account_types::SECURITIES,
                TrackingMode::Transactions,
            ),
            health_account(
                "crypto",
                account_types::CRYPTOCURRENCY,
                TrackingMode::Transactions,
            ),
            health_account("unset", account_types::SECURITIES, TrackingMode::NotSet),
            health_account(
                "snapshots",
                account_types::SECURITIES,
                TrackingMode::Holdings,
            ),
            health_account("bank", account_types::CASH, TrackingMode::Transactions),
            health_account(
                "card",
                account_types::CREDIT_CARD,
                TrackingMode::Transactions,
            ),
        ];

        assert_eq!(
            negative_balance_account_ids(&accounts),
            vec!["brokerage", "crypto", "unset"]
        );
    }

    #[test]
    fn invalid_activity_date_is_reported_as_source_activity_issue() {
        let mut activity = transfer_activity(
            "old-deposit",
            "account-1",
            "DEPOSIT",
            None,
            true,
            ActivityStatus::Posted,
        );
        activity.activity_date = Utc.with_ymd_and_hms(224, 7, 20, 12, 0, 0).unwrap();
        let account_names =
            HashMap::from([("account-1".to_string(), "Long-term account".to_string())]);

        let issues = gather_invalid_activity_date_issues(
            &[activity],
            &account_names,
            Some("UTC"),
            NaiveDate::from_ymd_opt(2026, 8, 5).unwrap(),
        );

        assert_eq!(issues.len(), 1);
        assert_eq!(issues[0].account_id.as_deref(), Some("account-1"));
        assert_eq!(
            issues[0].snapshot_source.as_deref(),
            Some("ACCOUNT_ACTIVITY")
        );
        assert_eq!(issues[0].activity_date, NaiveDate::from_ymd_opt(224, 7, 20));
    }

    fn sell_activity(id: &str, account_id: &str, asset_id: &str) -> Activity {
        let now = Utc.with_ymd_and_hms(2026, 6, 2, 2, 30, 0).unwrap();
        Activity {
            description: None,
            id: id.to_string(),
            account_id: account_id.to_string(),
            asset_id: Some(asset_id.to_string()),
            activity_type: "SELL".to_string(),
            activity_type_override: None,
            source_type: None,
            subtype: None,
            status: ActivityStatus::Posted,
            activity_date: now,
            settlement_date: None,
            quantity: Some(dec!(1)),
            unit_price: Some(dec!(291.10598755)),
            amount: Some(dec!(291.10598755)),
            fee: None,
            tax: None,
            currency: "USD".to_string(),
            fx_rate: None,
            notes: None,
            metadata: None,
            source_system: Some("CSV".to_string()),
            source_record_id: None,
            source_group_id: None,
            idempotency_key: None,
            import_run_id: None,
            is_user_modified: false,
            needs_review: false,
            created_at: now,
            updated_at: now,
        }
    }

    fn buy_activity(
        id: &str,
        account_id: &str,
        asset_id: &str,
        unit_price: Option<Decimal>,
    ) -> Activity {
        let now = Utc.with_ymd_and_hms(2026, 6, 1, 2, 30, 0).unwrap();
        Activity {
            description: None,
            id: id.to_string(),
            account_id: account_id.to_string(),
            asset_id: Some(asset_id.to_string()),
            activity_type: "BUY".to_string(),
            activity_type_override: None,
            source_type: None,
            subtype: None,
            status: ActivityStatus::Posted,
            activity_date: now,
            settlement_date: None,
            quantity: Some(dec!(2)),
            unit_price,
            amount: None,
            fee: None,
            tax: None,
            currency: "USD".to_string(),
            fx_rate: None,
            notes: None,
            metadata: None,
            source_system: Some("CSV".to_string()),
            source_record_id: None,
            source_group_id: None,
            idempotency_key: None,
            import_run_id: None,
            is_user_modified: false,
            needs_review: false,
            created_at: now,
            updated_at: now,
        }
    }

    fn health_asset(id: &str) -> Asset {
        let now = Utc.with_ymd_and_hms(2026, 6, 8, 12, 0, 0).unwrap();
        Asset {
            id: id.to_string(),
            kind: AssetKind::Investment,
            name: Some("Apple Inc.".to_string()),
            display_code: Some("AAPL".to_string()),
            notes: None,
            metadata: None,
            is_active: true,
            quote_mode: QuoteMode::Market,
            quote_ccy: "USD".to_string(),
            instrument_type: Some(InstrumentType::Equity),
            instrument_symbol: Some("AAPL".to_string()),
            instrument_exchange_mic: Some("XNAS".to_string()),
            instrument_key: None,
            provider_config: None,
            exchange_name: None,
            created_at: now.naive_utc(),
            updated_at: now.naive_utc(),
        }
    }

    fn valuation_row(account_id: &str) -> DailyAccountValuation {
        let date = chrono::NaiveDate::from_ymd_opt(2026, 6, 1).unwrap();
        valuation_row_on(account_id, date)
    }

    fn valuation_row_on(account_id: &str, date: NaiveDate) -> DailyAccountValuation {
        DailyAccountValuation {
            account_performance: None,
            id: format!("{}_{}", account_id, date),
            account_id: account_id.to_string(),
            valuation_date: date,
            account_currency: "USD".to_string(),
            base_currency: "USD".to_string(),
            fx_rate_to_base: dec!(1),
            cash_balance: Decimal::ZERO,
            investment_market_value: dec!(100),
            total_value: dec!(100),
            cost_basis: dec!(90),
            book_basis: dec!(90),
            net_contribution: dec!(90),
            cash_balance_base: Decimal::ZERO,
            investment_market_value_base: dec!(100),
            total_value_base: dec!(100),
            cost_basis_base: dec!(90),
            book_basis_base: dec!(90),
            net_contribution_base: dec!(90),
            external_inflow_base: Decimal::ZERO,
            external_outflow_base: Decimal::ZERO,
            external_flow_source: ExternalFlowSource::NoFlow,
            performance_eligible_value_base: dec!(100),
            value_status: ValuationStatus::Complete,
            basis_status: BasisStatus::Complete,
            calculated_at: Utc::now(),
        }
    }

    fn snapshot_with_positions(
        account_id: &str,
        snapshot_date: NaiveDate,
        positions: HashMap<String, Position>,
    ) -> AccountStateSnapshot {
        AccountStateSnapshot {
            id: AccountStateSnapshot::stable_id(account_id, snapshot_date),
            account_id: account_id.to_string(),
            snapshot_date,
            currency: "USD".to_string(),
            positions,
            ..Default::default()
        }
    }

    fn position_with_basis_status(account_id: &str, asset_id: &str, has_basis: bool) -> Position {
        let mut position = Position::new(
            account_id.to_string(),
            asset_id.to_string(),
            "USD".to_string(),
            Utc.with_ymd_and_hms(2026, 6, 1, 12, 0, 0).unwrap(),
        );
        position.quantity = dec!(2);
        position.total_cost_basis = if has_basis { dec!(200) } else { Decimal::ZERO };
        position.average_cost = if has_basis { dec!(100) } else { Decimal::ZERO };
        position
    }

    #[test]
    fn ungrouped_non_external_transfer_is_reported_to_health_center() {
        let account_names = HashMap::from([("acc_tfsa".to_string(), "TFSA".to_string())]);
        let activities = vec![transfer_activity(
            "transfer-in-1",
            "acc_tfsa",
            ACTIVITY_TYPE_TRANSFER_IN,
            None,
            false,
            ActivityStatus::Posted,
        )];

        let groups = invalid_transfer_groups_from_activities(&activities, &account_names, None);

        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].group_id, "ungrouped:transfer-in-1");
        assert_eq!(groups[0].legs.len(), 1);
        assert_eq!(groups[0].legs[0].account_name, "TFSA");
        assert_eq!(groups[0].legs[0].activity_type, ACTIVITY_TYPE_TRANSFER_IN);
    }

    #[test]
    fn transfer_integrity_ignores_accounts_outside_health_scope() {
        let account_names = HashMap::from([("active".to_string(), "Active".to_string())]);
        let activities = vec![transfer_activity(
            "archived-transfer",
            "archived",
            ACTIVITY_TYPE_TRANSFER_IN,
            None,
            false,
            ActivityStatus::Posted,
        )];

        let groups = invalid_transfer_groups_from_activities(&activities, &account_names, None);

        assert!(groups.is_empty());
    }

    #[test]
    fn generated_unknown_flow_does_not_duplicate_source_transfer_issue() {
        let mut row = valuation_row("acc_tfsa");
        row.value_status = ValuationStatus::PartialUnpriced;
        row.basis_status = BasisStatus::PartialUnknown;
        row.external_flow_source = ExternalFlowSource::UnknownBoundaryTransfer;
        let histories = HashMap::from([("acc_tfsa".to_string(), vec![row])]);
        let account_names = HashMap::from([("acc_tfsa".to_string(), "TFSA".to_string())]);

        let consistency_issues =
            valuation_quality_issues_from_histories(&histories, None, &account_names);

        assert!(!consistency_issues.iter().any(|issue| {
            issue.issue_type
                == crate::health::checks::ConsistencyIssueType::UnknownPerformanceFlowSource
        }));
    }

    #[test]
    fn engine_activity_issues_name_the_account_and_drop_activities_no_longer_on_record() {
        let account = health_account(
            "acc-1",
            account_types::SECURITIES,
            TrackingMode::Transactions,
        );
        let sell = transfer_activity(
            "sell-1",
            "acc-1",
            "SELL",
            None,
            false,
            ActivityStatus::Posted,
        );
        let issue = |id: &str, kind| ActivityIssue {
            activity_id: id.to_string(),
            kind,
            message: "reported".to_string(),
            reason: None,
        };
        let infos = engine_activity_issues(
            vec![
                issue("sell-1", ActivityIssueKind::Oversold),
                issue("deleted", ActivityIssueKind::Rejected),
            ],
            std::slice::from_ref(&account),
            &[sell],
            None,
            &HashSet::new(),
        );
        assert_eq!(infos.len(), 1, "the deleted activity's issue is dropped");
        assert_eq!(
            infos[0].issue_type,
            crate::health::checks::ConsistencyIssueType::OversoldActivity
        );
        assert_eq!(infos[0].record_id, "sell-1");
        assert_eq!(infos[0].description, account.name);
        assert_eq!(infos[0].account_id.as_deref(), Some("acc-1"));
        assert_eq!(
            infos[0].engine_issue.as_ref().map(|i| i.message.as_str()),
            Some("reported")
        );
    }

    #[test]
    fn engine_activity_issues_leave_stock_expiries_to_the_option_expiry_check() {
        let account = health_account(
            "acc-1",
            account_types::SECURITIES,
            TrackingMode::Transactions,
        );
        let expiry = transfer_activity(
            "exp-1",
            "acc-1",
            "ADJUSTMENT",
            None,
            false,
            ActivityStatus::Posted,
        );
        let rejected = || {
            vec![ActivityIssue {
                activity_id: "exp-1".to_string(),
                kind: ActivityIssueKind::Rejected,
                message: "names a stock".to_string(),
                reason: Some(
                    wealthfolio_portfolio_engine::ActivityReason::OptionExpiryNotOption {
                        asset: "rgld".to_string(),
                    },
                ),
            }]
        };

        // The option expiry check lists the row, with its fix.
        let infos = engine_activity_issues(
            rejected(),
            std::slice::from_ref(&account),
            std::slice::from_ref(&expiry),
            None,
            &HashSet::from(["exp-1"]),
        );
        assert!(infos.is_empty());

        // The check listed nothing (e.g. its assets failed to load): the
        // rejection still shows, so the row never drops out of Health.
        let infos = engine_activity_issues(
            rejected(),
            std::slice::from_ref(&account),
            &[expiry],
            None,
            &HashSet::new(),
        );
        assert_eq!(infos.len(), 1);
        assert_eq!(
            infos[0].issue_type,
            crate::health::checks::ConsistencyIssueType::RejectedActivity
        );
    }

    // Regression for #1388: activities persisted without a currency (pre-fix CSV
    // imports, or rows synced from an older client) surface as an Error whose
    // affected items deep-link to the rows so the user can fix them in the grid.
    #[test]
    fn missing_currency_activities_deep_link_to_the_grid_for_manual_repair() {
        let account = health_account(
            "acc-1",
            account_types::SECURITIES,
            TrackingMode::Transactions,
        );
        let mut archived = health_account(
            "acc-archived",
            account_types::SECURITIES,
            TrackingMode::Transactions,
        );
        archived.is_archived = true;

        let mut blank = transfer_activity(
            "act-blank",
            "acc-1",
            "BUY",
            None,
            false,
            ActivityStatus::Posted,
        );
        blank.currency = String::new();
        let with_currency = transfer_activity(
            "act-ok",
            "acc-1",
            "DEPOSIT",
            None,
            false,
            ActivityStatus::Posted,
        );
        let mut blank_draft = transfer_activity(
            "act-draft",
            "acc-1",
            "BUY",
            None,
            false,
            ActivityStatus::Draft,
        );
        blank_draft.currency = String::new();
        let mut blank_archived = transfer_activity(
            "act-archived",
            "acc-archived",
            "BUY",
            None,
            false,
            ActivityStatus::Posted,
        );
        blank_archived.currency = String::new();

        let accounts = vec![account, archived];
        let activities = vec![blank, with_currency, blank_draft, blank_archived];
        let issues = missing_currency_activities_from_data(&accounts, &activities, None);

        assert_eq!(
            issues.len(),
            1,
            "only the posted row in an active account is flagged"
        );
        assert_eq!(issues[0].record_id, "act-blank");
        assert_eq!(issues[0].account_currency.as_deref(), Some("USD"));

        let check = DataConsistencyCheck::new();
        let ctx = HealthContext::new(HealthConfig::default(), "USD", 100_000.0);
        let health_issues = check.analyze(&issues, &ctx);
        let issue = health_issues
            .iter()
            .find(|issue| issue.id.starts_with("missing_activity_currency:"))
            .expect("missing-currency issue should be reported");

        assert_eq!(issue.severity, crate::health::Severity::Error);
        // No automated fix: the user edits the rows in the activities grid, so
        // each affected item deep-links to its row.
        assert!(issue.fix_action.is_none());
        let affected = issue
            .affected_items
            .as_ref()
            .expect("issue should list the affected transactions");
        assert_eq!(affected.len(), 1);
        assert_eq!(affected[0].id, "act-blank");
        assert_eq!(
            affected[0].route.as_deref(),
            Some("/activities?activity=act-blank&healthContext=activity")
        );
    }

    #[test]
    fn source_quote_gap_is_classified_per_asset_with_diagnostics() {
        // acc_tfsa holds one asset with prior coverage and one whose quote
        // history starts after the two degraded days.
        let start = NaiveDate::from_ymd_opt(2026, 6, 1).unwrap();
        let end = NaiveDate::from_ymd_opt(2026, 6, 2).unwrap();
        let snapshots_by_account = HashMap::from([(
            "acc_tfsa".to_string(),
            HoldingsTimeline::new(
                Some(start),
                end,
                vec![snapshot_with_positions(
                    "acc_tfsa",
                    start,
                    HashMap::from([
                        (
                            "asset_aapl".to_string(),
                            position_with_basis_status("acc_tfsa", "asset_aapl", false),
                        ),
                        (
                            "asset_xyz".to_string(),
                            position_with_basis_status("acc_tfsa", "asset_xyz", false),
                        ),
                    ]),
                )],
                None,
                false,
            ),
        )]);
        let account_names = HashMap::from([("acc_tfsa".to_string(), "TFSA".to_string())]);
        let quote_bounds = HashMap::from([
            (
                "asset_aapl".to_string(),
                (
                    NaiveDate::from_ymd_opt(2026, 5, 1).unwrap(),
                    NaiveDate::from_ymd_opt(2026, 6, 2).unwrap(),
                ),
            ),
            (
                "asset_xyz".to_string(),
                (
                    NaiveDate::from_ymd_opt(2026, 6, 3).unwrap(),
                    NaiveDate::from_ymd_opt(2026, 6, 3).unwrap(),
                ),
            ),
        ]);

        let per_asset = value_asset_issues_from_snapshots(
            &snapshots_by_account,
            &account_names,
            Some(&quote_bounds),
        );

        assert_eq!(per_asset.len(), 1);
        assert_eq!(per_asset[0].asset_id, "asset_xyz");
        assert_eq!(per_asset[0].valuation_days, 2);

        // A market-priced asset (not manual) → MissingMarketQuote + sync action.
        let assets_by_id = HashMap::from([("asset_xyz".to_string(), health_asset("asset_xyz"))]);
        let consistency_issue =
            value_asset_consistency_issue(per_asset.into_iter().next().unwrap(), &assets_by_id);
        assert_eq!(consistency_issue.asset_id.as_deref(), Some("asset_xyz"));
        assert_eq!(
            consistency_issue.reason,
            Some(crate::health::checks::ValuationIssueReason::MissingMarketQuote)
        );

        let check = DataConsistencyCheck::new();
        let ctx = HealthContext::new(HealthConfig::default(), "USD", 100_000.0);
        let health_issues = check.analyze(&[consistency_issue], &ctx);

        let issue = health_issues
            .iter()
            .find(|i| i.id.starts_with("incomplete_valuation_value:"))
            .expect("incomplete value issue");
        let diagnostics = issue.diagnostics.as_ref().expect("diagnostics present");
        assert_eq!(diagnostics[0].code, "MISSING_MARKET_QUOTE");
        assert_eq!(diagnostics[0].date.as_deref(), Some("2026-06-01"));
        assert_eq!(
            diagnostics[0].date_range,
            Some(crate::health::HealthDateRange::new(
                "2026-06-01",
                "2026-06-02"
            ))
        );
        assert!(diagnostics[0].actions.iter().any(|a| a.primary));
        assert!(issue
            .affected_items
            .as_ref()
            .is_some_and(|items| items.iter().any(|i| i.id == "asset_xyz")));
    }

    /// Keeps missing acquisition prices actionable through their originating activity.
    #[test]
    fn incomplete_basis_buy_without_price_is_flagged_and_deep_links_to_activity() {
        // Transaction-tracked acquisitions with no unit price yield zero-cost lots.
        let accounts = vec![health_account(
            "acc_tfsa",
            account_types::SECURITIES,
            TrackingMode::Transactions,
        )];
        let mut transfer_in_noprice =
            buy_activity("transfer-in-noprice", "acc_tfsa", "asset_aapl", None);
        transfer_in_noprice.activity_type = ACTIVITY_TYPE_TRANSFER_IN.to_string();
        let activities = vec![
            buy_activity("buy-noprice", "acc_tfsa", "asset_aapl", None),
            buy_activity("buy-zero", "acc_tfsa", "asset_aapl", Some(dec!(0))),
            transfer_in_noprice,
            // A priced buy must NOT be flagged.
            buy_activity("buy-priced", "acc_tfsa", "asset_aapl", Some(dec!(100))),
        ];
        let assets_by_id = HashMap::from([("asset_aapl".to_string(), health_asset("asset_aapl"))]);

        let issues = incomplete_basis_trade_activities_from_data(
            &accounts,
            &activities,
            &HashMap::new(),
            &HashMap::new(),
            &assets_by_id,
            None,
        );

        // The null-price buy, 0-price buy, and unpaired transfer-in are flagged;
        // the priced buy is not.
        assert_eq!(issues.len(), 3);
        let ids: Vec<&str> = issues.iter().map(|i| i.record_id.as_str()).collect();
        assert!(ids.contains(&"buy-noprice"));
        assert!(ids.contains(&"buy-zero"));
        assert!(ids.contains(&"transfer-in-noprice"));
        assert!(!ids.contains(&"buy-priced"));

        let issue = issues
            .iter()
            .find(|i| i.record_id == "buy-noprice")
            .unwrap()
            .clone();
        assert_eq!(issue.activity_id.as_deref(), Some("buy-noprice"));
        assert_eq!(
            issue.reason,
            Some(crate::health::checks::ValuationIssueReason::IncompleteBasisActivity)
        );

        let check = DataConsistencyCheck::new();
        let ctx = HealthContext::new(HealthConfig::default(), "USD", 100_000.0);
        let health_issues = check.analyze(&[issue], &ctx);
        let diagnostics = health_issues[0].diagnostics.as_ref().expect("diagnostics");
        assert_eq!(diagnostics[0].code, "INCOMPLETE_BASIS_ACTIVITY");
        // Primary action deep-links to the exact offending activity.
        assert!(diagnostics[0].actions.iter().any(|a| a.primary
            && matches!(&a.action, crate::health::model::ActionRef::Navigate { action }
                if action.route == "/activities"
                    && action.query.as_ref().is_some_and(|q| q["activity"] == "buy-noprice"))));
    }

    #[test]
    fn incomplete_basis_holdings_routes_to_snapshot_editor() {
        // Holdings-tracked account: cost basis lives on the snapshot (no lots).
        let snapshots_by_account = HashMap::from([(
            "acc_hold".to_string(),
            vec![snapshot_with_positions(
                "acc_hold",
                NaiveDate::from_ymd_opt(2026, 6, 1).unwrap(),
                HashMap::from([(
                    "asset_xyz".to_string(),
                    position_with_basis_status("acc_hold", "asset_xyz", false),
                )]),
            )],
        )]);
        let account_names = HashMap::from([("acc_hold".to_string(), "Manual".to_string())]);
        let account_tracking = HashMap::from([("acc_hold".to_string(), TrackingMode::Holdings)]);

        let raws = basis_source_issues_from_snapshots(
            &snapshots_by_account,
            &account_names,
            &account_tracking,
        );
        assert_eq!(raws.len(), 1);
        assert!(raws[0].activity_id.is_none());

        let assets_by_id = HashMap::from([("asset_xyz".to_string(), health_asset("asset_xyz"))]);
        let issue = basis_source_consistency_issue(raws.into_iter().next().unwrap(), &assets_by_id);
        assert_eq!(
            issue.reason,
            Some(crate::health::checks::ValuationIssueReason::IncompleteBasisSnapshot)
        );

        let check = DataConsistencyCheck::new();
        let ctx = HealthContext::new(HealthConfig::default(), "USD", 100_000.0);
        let health_issues = check.analyze(&[issue], &ctx);
        let diagnostics = health_issues[0].diagnostics.as_ref().expect("diagnostics");
        assert_eq!(diagnostics[0].code, "INCOMPLETE_BASIS_SNAPSHOT");
        assert!(diagnostics[0].actions.iter().any(|a| a.primary
            && matches!(&a.action, crate::health::model::ActionRef::Navigate { action }
                if action.route == "/holdings/asset_xyz"
                    && action.query.as_ref().is_some_and(|q| q["tab"] == "snapshots"))));
    }

    #[test]
    fn incomplete_basis_holdings_reports_historical_snapshot_gap() {
        let first_date = NaiveDate::from_ymd_opt(2026, 6, 1).unwrap();
        let second_date = NaiveDate::from_ymd_opt(2026, 6, 2).unwrap();
        let snapshots_by_account = HashMap::from([(
            "acc_hold".to_string(),
            vec![
                snapshot_with_positions(
                    "acc_hold",
                    first_date,
                    HashMap::from([(
                        "asset_xyz".to_string(),
                        position_with_basis_status("acc_hold", "asset_xyz", false),
                    )]),
                ),
                snapshot_with_positions(
                    "acc_hold",
                    second_date,
                    HashMap::from([(
                        "asset_xyz".to_string(),
                        position_with_basis_status("acc_hold", "asset_xyz", true),
                    )]),
                ),
            ],
        )]);
        let account_names = HashMap::from([("acc_hold".to_string(), "Manual".to_string())]);
        let account_tracking = HashMap::from([("acc_hold".to_string(), TrackingMode::Holdings)]);

        let raws = basis_source_issues_from_snapshots(
            &snapshots_by_account,
            &account_names,
            &account_tracking,
        );

        assert_eq!(raws.len(), 1);
        assert_eq!(raws[0].asset_id, "asset_xyz");
        assert_eq!(raws[0].observed_date, first_date);
        assert!(raws[0].last_observed_date.is_none());
        assert!(raws[0].activity_id.is_none());
    }

    #[test]
    fn incomplete_basis_holdings_reports_each_holding_once_with_its_entry_range() {
        let day = |d| NaiveDate::from_ymd_opt(2026, 6, d).unwrap();
        // `asset_abc` lacks a cost in three holdings entries, `asset_xyz` in one.
        let entry = |d, with_xyz: bool| {
            let mut positions = HashMap::from([(
                "asset_abc".to_string(),
                position_with_basis_status("acc_hold", "asset_abc", false),
            )]);
            if with_xyz {
                positions.insert(
                    "asset_xyz".to_string(),
                    position_with_basis_status("acc_hold", "asset_xyz", false),
                );
            }
            snapshot_with_positions("acc_hold", day(d), positions)
        };
        let snapshots_by_account = HashMap::from([(
            "acc_hold".to_string(),
            vec![entry(1, false), entry(8, true), entry(15, false)],
        )]);
        let account_names = HashMap::from([("acc_hold".to_string(), "Manual".to_string())]);
        let account_tracking = HashMap::from([("acc_hold".to_string(), TrackingMode::Holdings)]);

        let raws = basis_source_issues_from_snapshots(
            &snapshots_by_account,
            &account_names,
            &account_tracking,
        );

        assert_eq!(raws.len(), 2);
        assert_eq!(raws[0].asset_id, "asset_abc");
        assert_eq!(raws[0].observed_date, day(1));
        assert_eq!(raws[0].last_observed_date, Some(day(15)));
        assert_eq!(raws[1].asset_id, "asset_xyz");
        assert_eq!(raws[1].observed_date, day(8));
        assert_eq!(raws[1].last_observed_date, None);

        // The range reaches the issue, and so its diagnostic; the record id
        // keeps the stretch's first entry, so it stays put as entries are added.
        let issues: Vec<_> = raws
            .into_iter()
            .map(|raw| basis_source_consistency_issue(raw, &HashMap::new()))
            .collect();
        assert_eq!(issues[0].record_id, "basis:acc_hold:asset_abc:2026-06-01");
        assert_eq!(issues[0].activity_date, Some(day(1)));
        assert_eq!(issues[0].end_date, Some(day(15)));
        assert_eq!(issues[1].end_date, None);
    }

    #[test]
    fn incomplete_basis_holdings_reopens_when_cost_goes_missing_again() {
        let day = |d| NaiveDate::from_ymd_opt(2026, 6, d).unwrap();
        let entry = |d, has_cost: bool| {
            snapshot_with_positions(
                "acc_hold",
                day(d),
                HashMap::from([(
                    "asset_xyz".to_string(),
                    position_with_basis_status("acc_hold", "asset_xyz", has_cost),
                )]),
            )
        };
        // The Health issue a set of holdings entries produces, as dismissals see it.
        let health_issue = |entries: Vec<AccountStateSnapshot>| {
            let raws = basis_source_issues_from_snapshots(
                &HashMap::from([("acc_hold".to_string(), entries)]),
                &HashMap::from([("acc_hold".to_string(), "Manual".to_string())]),
                &HashMap::from([("acc_hold".to_string(), TrackingMode::Holdings)]),
            );
            assert_eq!(raws.len(), 1, "one issue per holding");
            let issue =
                basis_source_consistency_issue(raws.into_iter().next().unwrap(), &HashMap::new());
            let ctx = HealthContext::new(HealthConfig::default(), "USD", 100_000.0);
            DataConsistencyCheck::new()
                .analyze(&[issue], &ctx)
                .remove(0)
        };
        let identity = |issue: &HealthIssue| (issue.id.clone(), issue.data_hash.clone());
        let range = |issue: &HealthIssue| {
            let diagnostic = &issue.diagnostics.as_ref().expect("diagnostics")[0];
            (diagnostic.date.clone(), diagnostic.date_range.clone())
        };

        // An old entry lacks a cost; a later one has it. This is what gets dismissed.
        let dismissed = health_issue(vec![entry(1, false), entry(8, true)]);
        assert_eq!(range(&dismissed), (Some("2026-06-01".to_string()), None));

        // A newer entry lacks a cost again: a new stretch, so the dismissal no
        // longer covers it and the issue points at the entry that started it.
        let recurred = health_issue(vec![entry(1, false), entry(8, true), entry(15, false)]);
        assert_ne!(identity(&recurred), identity(&dismissed));
        assert_eq!(range(&recurred), (Some("2026-06-15".to_string()), None));

        // The same stretch growing by an entry is still the same issue.
        let grown = health_issue(vec![
            entry(1, false),
            entry(8, true),
            entry(15, false),
            entry(22, false),
        ]);
        assert_eq!(identity(&grown), identity(&recurred));
        assert_eq!(
            range(&grown),
            (
                Some("2026-06-15".to_string()),
                Some(crate::health::HealthDateRange::new(
                    "2026-06-15",
                    "2026-06-22"
                ))
            )
        );

        // Once the newer entries are given a cost, the old stretch is what is
        // left, under the identity that was dismissed.
        let old_only = health_issue(vec![entry(1, false), entry(8, true), entry(15, true)]);
        assert_eq!(identity(&old_only), identity(&dismissed));

        // The entries are read in date order whatever order they arrive in.
        let shuffled = health_issue(vec![entry(15, false), entry(1, false), entry(8, true)]);
        assert_eq!(identity(&shuffled), identity(&recurred));
    }

    #[test]
    fn holdings_basis_health_checks_source_keyframes_not_carried_days() {
        let snapshot_date = NaiveDate::from_ymd_opt(1970, 1, 1).unwrap();
        let end_date = NaiveDate::from_ymd_opt(2026, 8, 5).unwrap();
        let snapshot = snapshot_with_positions(
            "acc_hold",
            snapshot_date,
            HashMap::from([(
                "asset_xyz".to_string(),
                position_with_basis_status("acc_hold", "asset_xyz", false),
            )]),
        );
        let timelines_by_account = HashMap::from([(
            "acc_hold".to_string(),
            HoldingsTimeline::new(Some(snapshot_date), end_date, vec![snapshot], None, false),
        )]);
        let account_names = HashMap::from([("acc_hold".to_string(), "Manual".to_string())]);
        let account_tracking = HashMap::from([("acc_hold".to_string(), TrackingMode::Holdings)]);

        let raws = basis_source_issues_from_snapshots(
            &timelines_by_account,
            &account_names,
            &account_tracking,
        );

        assert_eq!(raws.len(), 1);
        assert_eq!(raws[0].observed_date, snapshot_date);
    }

    #[test]
    fn source_value_health_compacts_long_gap_to_one_asset_issue() {
        let start = NaiveDate::from_ymd_opt(1970, 1, 1).unwrap();
        let end = start.checked_add_signed(Duration::days(999)).unwrap();
        let snapshots_by_account = HashMap::from([(
            "acc_hold".to_string(),
            HoldingsTimeline::new(
                Some(start),
                end,
                vec![snapshot_with_positions(
                    "acc_hold",
                    start,
                    HashMap::from([(
                        "asset_xyz".to_string(),
                        position_with_basis_status("acc_hold", "asset_xyz", true),
                    )]),
                )],
                None,
                false,
            ),
        )]);
        let account_names = HashMap::from([("acc_hold".to_string(), "Manual".to_string())]);
        let quote_bounds = HashMap::new();

        let per_asset = value_asset_issues_from_snapshots(
            &snapshots_by_account,
            &account_names,
            Some(&quote_bounds),
        );

        assert_eq!(per_asset.len(), 1);
        assert_eq!(per_asset[0].asset_id, "asset_xyz");
        assert_eq!(per_asset[0].valuation_days, 1_000);
    }

    /// Excludes non-acquisitions and accounts outside transaction-based basis checks.
    #[test]
    fn incomplete_basis_trade_scan_ignores_non_eligible_activities() {
        // Holdings-tracked accounts are covered by the snapshot check, not the
        // trade scan; SELLs and non-security accounts are never trades-without-cost.
        let accounts = vec![
            health_account(
                "acc_hold",
                account_types::SECURITIES,
                TrackingMode::Holdings,
            ),
            health_account(
                "acc_txn",
                account_types::SECURITIES,
                TrackingMode::Transactions,
            ),
        ];
        let activities = vec![
            // Holdings-tracked buy without price: excluded (wrong tracking mode).
            buy_activity("hold-buy", "acc_hold", "asset_aapl", None),
            // A sell is not an acquiring trade.
            sell_activity("txn-sell", "acc_txn", "asset_aapl"),
            {
                let mut transfer_in =
                    buy_activity("paired-transfer-in", "acc_txn", "asset_aapl", None);
                transfer_in.activity_type = ACTIVITY_TYPE_TRANSFER_IN.to_string();
                transfer_in.source_group_id = Some("paired-group".to_string());
                transfer_in
            },
        ];
        let assets_by_id = HashMap::from([("asset_aapl".to_string(), health_asset("asset_aapl"))]);

        let issues = incomplete_basis_trade_activities_from_data(
            &accounts,
            &activities,
            &HashMap::new(),
            &HashMap::new(),
            &assets_by_id,
            None,
        );
        assert!(issues.is_empty());
    }

    #[test]
    fn price_staleness_input_excludes_cash_and_fx_infrastructure_assets() {
        assert!(!is_price_staleness_candidate(&HoldingType::Cash, None));
        assert!(!is_price_staleness_candidate(
            &HoldingType::Security,
            Some(&AssetKind::Fx)
        ));
        assert!(is_price_staleness_candidate(
            &HoldingType::Security,
            Some(&AssetKind::Investment)
        ));
        assert!(is_price_staleness_candidate(
            &HoldingType::AlternativeAsset,
            Some(&AssetKind::Other)
        ));
    }

    #[test]
    fn missing_generated_valuation_dates_are_reported_to_health_center() {
        let row = valuation_row("acc_tfsa");
        let histories = HashMap::from([("acc_tfsa".to_string(), vec![row])]);
        let account_names = HashMap::from([("acc_tfsa".to_string(), "TFSA".to_string())]);
        let expected_dates = HashMap::from([(
            "acc_tfsa".to_string(),
            HashSet::from([
                NaiveDate::from_ymd_opt(2026, 6, 1).unwrap(),
                NaiveDate::from_ymd_opt(2026, 6, 2).unwrap(),
            ]),
        )]);

        let consistency_issues = valuation_quality_issues_from_histories(
            &histories,
            Some(&expected_dates),
            &account_names,
        );

        assert!(consistency_issues.iter().any(|issue| {
            issue.issue_type
                == crate::health::checks::ConsistencyIssueType::MissingGeneratedValuation
                && issue.account_id.as_deref() == Some("acc_tfsa")
                && issue.activity_date == Some(NaiveDate::from_ymd_opt(2026, 6, 2).unwrap())
        }));

        let check = DataConsistencyCheck::new();
        let ctx = HealthContext::new(HealthConfig::default(), "USD", 100_000.0);
        let health_issues = check.analyze(&consistency_issues, &ctx);

        assert!(health_issues.iter().any(|issue| {
            issue.id.starts_with("missing_generated_valuation:")
                && issue.details.as_deref().is_some_and(|details| {
                    details.contains("TFSA") && details.contains("2026-06-02")
                })
        }));
    }

    #[test]
    fn invalid_transfer_group_dates_use_configured_timezone() {
        let account_names = HashMap::from([("acc_tfsa".to_string(), "TFSA".to_string())]);
        let mut activity = transfer_activity(
            "transfer-in-1",
            "acc_tfsa",
            ACTIVITY_TYPE_TRANSFER_IN,
            None,
            false,
            ActivityStatus::Posted,
        );
        activity.activity_date = Utc.with_ymd_and_hms(2024, 1, 4, 2, 13, 0).unwrap();
        let activities = vec![activity];

        let groups = invalid_transfer_groups_from_activities(
            &activities,
            &account_names,
            Some("America/Toronto"),
        );

        assert_eq!(groups.len(), 1);
        assert_eq!(
            groups[0].legs[0].date,
            chrono::NaiveDate::from_ymd_opt(2024, 1, 3).unwrap()
        );
    }

    #[test]
    fn explicit_external_pending_and_valid_grouped_transfers_are_not_reported() {
        let account_names = HashMap::from([
            ("acc_cash".to_string(), "Cash".to_string()),
            ("acc_tfsa".to_string(), "TFSA".to_string()),
        ]);
        let activities = vec![
            transfer_activity(
                "external-transfer",
                "acc_tfsa",
                ACTIVITY_TYPE_TRANSFER_IN,
                None,
                true,
                ActivityStatus::Posted,
            ),
            transfer_activity(
                "pending-transfer",
                "acc_tfsa",
                ACTIVITY_TYPE_TRANSFER_IN,
                None,
                false,
                ActivityStatus::Pending,
            ),
            transfer_activity(
                "external-orphan-transfer",
                "acc_tfsa",
                ACTIVITY_TYPE_TRANSFER_IN,
                Some("orphan-transfer-group"),
                true,
                ActivityStatus::Posted,
            ),
            transfer_activity(
                "pending-orphan-transfer",
                "acc_tfsa",
                ACTIVITY_TYPE_TRANSFER_IN,
                Some("pending-transfer-group"),
                false,
                ActivityStatus::Pending,
            ),
            transfer_activity(
                "paired-out",
                "acc_cash",
                ACTIVITY_TYPE_TRANSFER_OUT,
                Some("transfer-group-1"),
                false,
                ActivityStatus::Posted,
            ),
            transfer_activity(
                "paired-in",
                "acc_tfsa",
                ACTIVITY_TYPE_TRANSFER_IN,
                Some("transfer-group-1"),
                false,
                ActivityStatus::Posted,
            ),
        ];

        let groups = invalid_transfer_groups_from_activities(&activities, &account_names, None);

        assert!(groups.is_empty());
    }

    #[test]
    fn valid_paired_transfer_with_external_marker_is_reported_as_conflicting_metadata() {
        let account_names = HashMap::from([
            ("acc_cash".to_string(), "Cash".to_string()),
            ("acc_tfsa".to_string(), "TFSA".to_string()),
        ]);
        let activities = vec![
            transfer_activity(
                "paired-out",
                "acc_cash",
                ACTIVITY_TYPE_TRANSFER_OUT,
                Some("transfer-group-1"),
                true,
                ActivityStatus::Posted,
            ),
            transfer_activity(
                "paired-in",
                "acc_tfsa",
                ACTIVITY_TYPE_TRANSFER_IN,
                Some("transfer-group-1"),
                false,
                ActivityStatus::Posted,
            ),
        ];

        let groups = invalid_transfer_groups_from_activities(&activities, &account_names, None);

        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].group_id, "conflicting_external_marker:paired-out");
        assert_eq!(groups[0].legs.len(), 1);
        assert_eq!(groups[0].legs[0].account_name, "Cash");

        // The Match transfers review lists no linked pair, so the issue opens
        // the transfers instead of a review with nothing to fix.
        assert!(!groups[0].in_transfer_review);
        let ctx = HealthContext::new(HealthConfig::default(), "USD", 100_000.0);
        let issues = TransferIntegrityCheck::new().analyze(&groups, &ctx);
        let navigate = issues[0].navigate_action.as_ref().expect("navigate action");
        assert_eq!(navigate.route, "/activities");
    }

    /// Builds a synthetic short-lot record with a configurable remaining quantity.
    fn short_lot(remaining: Decimal) -> LotRecord {
        LotRecord {
            id: "short-lot".to_string(),
            account_id: "business".to_string(),
            asset_id: "aapl".to_string(),
            open_date: "2026-10-01".to_string(),
            open_activity_id: Some("short-open".to_string()),
            original_quantity: "-10".to_string(),
            remaining_quantity: remaining.to_string(),
            cost_per_unit: "20".to_string(),
            original_cost_basis: "-200".to_string(),
            remaining_cost_basis: (remaining * dec!(20)).to_string(),
            original_cost_basis_base: "-200".to_string(),
            remaining_cost_basis_base: (remaining * dec!(20)).to_string(),
            fee_allocated: "0".to_string(),
            fee_allocated_base: "0".to_string(),
            tax_allocated: "0".to_string(),
            tax_allocated_base: "0".to_string(),
            currency: "USD".to_string(),
            base_currency: "USD".to_string(),
            fx_rate_to_base: "1".to_string(),
            fx_rate_to_account: Some("1".to_string()),
            account_currency: Some("USD".to_string()),
            cost_basis_method: "FIFO".to_string(),
            split_ratio: "1".to_string(),
            is_closed: remaining.is_zero(),
            close_date: remaining.is_zero().then(|| "2026-10-02".to_string()),
            close_activity_id: remaining.is_zero().then(|| "short-cover".to_string()),
            created_at: "2026-10-01T10:00:00Z".to_string(),
            updated_at: "2026-10-02T10:00:00Z".to_string(),
        }
    }

    /// Builds a synthetic matched disposal with known same-currency base amounts.
    fn short_disposal(quantity: Decimal, price: Decimal, fee: Decimal) -> LotDisposal {
        let proceeds = quantity * price - fee;
        let cost = quantity * dec!(20);
        LotDisposal {
            id: "cover-disposal".to_string(),
            lot_id: "short-lot".to_string(),
            account_id: "business".to_string(),
            asset_id: "aapl".to_string(),
            disposal_activity_id: "short-cover".to_string(),
            disposal_date: "2026-10-02".to_string(),
            quantity: quantity.to_string(),
            proceeds: proceeds.to_string(),
            cost_basis: cost.to_string(),
            realized_pnl: (proceeds - cost).to_string(),
            proceeds_base: proceeds.to_string(),
            cost_basis_base: cost.to_string(),
            realized_pnl_base: (proceeds - cost).to_string(),
            proceeds_base_known: Some(true),
            cost_basis_base_known: Some(true),
            currency: "USD".to_string(),
            base_currency: "USD".to_string(),
            fx_rate_to_base: "1".to_string(),
            cost_basis_method: "FIFO".to_string(),
            created_at: "2026-10-02T10:00:00Z".to_string(),
        }
    }

    /// Keeps valid short openings healthy before, during, and after a cover.
    #[tokio::test]
    async fn short_opening_sell_is_not_reported_before_or_after_cover() {
        use crate::activities::ACTIVITY_SUBTYPE_POSITION_OPEN;
        use crate::assets::AssetService;
        use crate::test_support::in_memory::{
            InMemoryAssetRepository, InMemoryLotRepository, InMemoryQuoteService,
        };

        let accounts = vec![health_account(
            "business",
            account_types::SECURITIES,
            TrackingMode::Transactions,
        )];
        let mut opening = sell_activity("short-open", "business", "aapl");
        opening.subtype = Some(ACTIVITY_SUBTYPE_POSITION_OPEN.to_string());
        opening.quantity = Some(dec!(10));
        opening.unit_price = Some(dec!(20));
        opening.amount = Some(dec!(200));
        let assets = vec![health_asset("aapl")];
        let asset_service = AssetService::new(
            Arc::new(InMemoryAssetRepository::new(assets.clone())),
            Arc::new(InMemoryQuoteService::new(vec![], assets)),
        )
        .unwrap();
        let repository = InMemoryLotRepository::new(
            HashSet::from(["short-open".to_string(), "short-cover".to_string()]),
            HashSet::from(["aapl".to_string()]),
        );

        for remaining in [dec!(-10), dec!(-6), dec!(0)] {
            repository
                .replace_lots_for_account("business", &[short_lot(remaining)])
                .await
                .unwrap();
            let disposals = if remaining == dec!(-10) {
                vec![]
            } else {
                vec![short_disposal(-dec!(10) - remaining, dec!(15), dec!(0))]
            };
            repository
                .sync_lot_disposals_for_account("business", &[], &disposals, true)
                .await
                .unwrap();
            let issues = gather_missing_lot_disposal_sells(
                &repository,
                &asset_service,
                &accounts,
                &[opening.clone()],
                None,
            )
            .await;
            assert!(issues.is_empty(), "short remaining {remaining}");
        }
    }

    /// Skips unreadable lot evidence while retaining genuine warnings from other accounts.
    #[tokio::test]
    async fn lot_read_failure_does_not_create_short_sale_warnings_or_skip_other_accounts() {
        use crate::assets::AssetService;
        use crate::test_support::in_memory::{
            InMemoryAssetRepository, InMemoryLotRepository, InMemoryQuoteService,
        };
        let accounts = vec![
            health_account(
                "business",
                account_types::SECURITIES,
                TrackingMode::Transactions,
            ),
            health_account(
                "other",
                account_types::SECURITIES,
                TrackingMode::Transactions,
            ),
        ];
        let mut opening = sell_activity("short-open", "business", "aapl");
        opening.subtype = Some(ACTIVITY_SUBTYPE_POSITION_OPEN.to_string());
        opening.quantity = Some(dec!(10));
        opening.unit_price = Some(dec!(20));
        opening.amount = Some(dec!(200));
        let activities = vec![opening, sell_activity("unmatched-sale", "other", "aapl")];
        let repository = InMemoryLotRepository::new(
            HashSet::from(["short-open".to_string(), "unmatched-sale".to_string()]),
            HashSet::from(["aapl".to_string()]),
        )
        .with_failed_lot_reads("business");
        repository
            .replace_lots_for_account("business", &[short_lot(dec!(-10))])
            .await
            .unwrap();
        assert!(repository
            .get_lot_disposals_for_account("business")
            .await
            .is_ok());
        let assets = vec![health_asset("aapl")];
        let asset_service = AssetService::new(
            Arc::new(InMemoryAssetRepository::new(assets.clone())),
            Arc::new(InMemoryQuoteService::new(vec![], assets)),
        )
        .unwrap();
        let issues = gather_missing_lot_disposal_sells(
            &repository,
            &asset_service,
            &accounts,
            &activities,
            None,
        )
        .await;
        let ids: Vec<_> = issues
            .iter()
            .map(|issue| issue.record_id.as_str())
            .collect();
        assert_eq!(ids, ["unmatched-sale"]);
    }

    /// Rejects missing, malformed, or unrelated lot evidence for short-opening sales.
    #[test]
    fn short_opening_sell_with_missing_or_unrelated_lot_is_still_reported() {
        use crate::activities::ACTIVITY_SUBTYPE_POSITION_OPEN;

        let accounts = vec![health_account(
            "business",
            account_types::SECURITIES,
            TrackingMode::Transactions,
        )];
        let mut opening = sell_activity("short-open", "business", "aapl");
        opening.subtype = Some(ACTIVITY_SUBTYPE_POSITION_OPEN.to_string());
        let disposals = HashMap::from([("business".to_string(), Vec::new())]);
        for failure in [
            "missing",
            "account",
            "asset",
            "activity",
            "long",
            "invalid quantity",
        ] {
            let mut lot = short_lot(dec!(-10));
            match failure {
                "account" => lot.account_id = "other".to_string(),
                "asset" => lot.asset_id = "other".to_string(),
                "activity" => lot.open_activity_id = Some("other".to_string()),
                "long" => lot.original_quantity = "10".to_string(),
                "invalid quantity" => lot.original_quantity = "invalid".to_string(),
                _ => {}
            }
            let lots = HashMap::from([(
                "business".to_string(),
                if failure == "missing" {
                    vec![]
                } else {
                    vec![lot]
                },
            )]);
            let issues = missing_lot_disposal_sells_from_data(
                &accounts,
                &[opening.clone()],
                &disposals,
                &lots,
                &HashMap::new(),
                None,
            );
            assert_eq!(issues.len(), 1, "{failure}");
        }
    }

    /// Keeps ordinary and explicit long-closing sales visible when their disposals are missing.
    #[test]
    fn short_lot_evidence_does_not_hide_unmatched_long_sales() {
        use crate::activities::ACTIVITY_SUBTYPE_POSITION_OPEN;

        let accounts = vec![health_account(
            "business",
            account_types::SECURITIES,
            TrackingMode::Transactions,
        )];
        let mut opening = sell_activity("short-open", "business", "aapl");
        opening.subtype = Some(ACTIVITY_SUBTYPE_POSITION_OPEN.to_string());
        let ordinary = sell_activity("ordinary", "business", "aapl");
        let mut close = sell_activity("long-close", "business", "aapl");
        close.subtype = Some(ACTIVITY_SUBTYPE_POSITION_CLOSE.to_string());
        let issues = missing_lot_disposal_sells_from_data(
            &accounts,
            &[opening, ordinary, close],
            &HashMap::from([(
                "business".to_string(),
                vec![short_disposal(dec!(-10), dec!(15), dec!(0))],
            )]),
            &HashMap::from([("business".to_string(), vec![short_lot(dec!(0))])]),
            &HashMap::new(),
            None,
        );
        let ids: Vec<_> = issues
            .iter()
            .map(|issue| issue.record_id.as_str())
            .collect();
        assert_eq!(ids, ["ordinary", "long-close"]);
    }

    /// Preserves unknown-cost warnings for long acquisitions despite unrelated short evidence.
    #[test]
    fn matched_short_disposals_do_not_exempt_unknown_long_acquisition_costs() {
        use crate::activities::ACTIVITY_SUBTYPE_POSITION_OPEN;

        let accounts = vec![health_account(
            "business",
            account_types::SECURITIES,
            TrackingMode::Transactions,
        )];
        for price in [None, Some(dec!(0))] {
            for subtype in [None, Some(ACTIVITY_SUBTYPE_POSITION_OPEN)] {
                let mut buy = buy_activity("short-cover", "business", "aapl", price);
                buy.subtype = subtype.map(str::to_string);
                buy.quantity = Some(dec!(10));
                let issues = incomplete_basis_trade_activities_from_data(
                    &accounts,
                    &[buy],
                    &HashMap::from([("business".to_string(), vec![short_lot(dec!(0))])]),
                    &HashMap::from([(
                        "business".to_string(),
                        vec![short_disposal(dec!(-10), dec!(0), dec!(0))],
                    )]),
                    &HashMap::new(),
                    None,
                );
                assert_eq!(issues.len(), 1, "price {price:?}, subtype {subtype:?}");
            }
        }
    }

    /// Accepts a cover whose full quantity is matched across multiple short-lot slices.
    #[test]
    fn short_cover_can_match_multiple_lot_disposals() {
        let accounts = vec![health_account(
            "business",
            account_types::SECURITIES,
            TrackingMode::Transactions,
        )];
        let mut cover = buy_activity("short-cover", "business", "aapl", Some(dec!(0)));
        // Use a supported imported alias as well as canonical subtypes in the other tests.
        cover.subtype = Some("BUY_TO_COVER".to_string());
        cover.quantity = Some(dec!(10));
        let first = short_lot(dec!(0));
        let mut second = first.clone();
        second.id = "short-lot-2".to_string();
        let first_disposal = short_disposal(dec!(-4), dec!(0), dec!(0));
        let mut second_disposal = short_disposal(dec!(-6), dec!(0), dec!(0));
        second_disposal.id = "cover-disposal-2".to_string();
        second_disposal.lot_id = second.id.clone();
        let issues = incomplete_basis_trade_activities_from_data(
            &accounts,
            &[cover],
            &HashMap::from([("business".to_string(), vec![first, second])]),
            &HashMap::from([(
                "business".to_string(),
                vec![first_disposal, second_disposal],
            )]),
            &HashMap::new(),
            None,
        );
        assert!(issues.is_empty());
    }

    /// Accepts matched partial/full zero-price covers with or without closing fees.
    #[tokio::test]
    async fn matched_zero_price_short_closures_are_not_incomplete_acquisitions() {
        use crate::assets::AssetService;
        use crate::test_support::in_memory::{
            InMemoryAssetRepository, InMemoryLotRepository, InMemoryQuoteService,
        };

        let accounts = vec![health_account(
            "business",
            account_types::SECURITIES,
            TrackingMode::Transactions,
        )];
        let mut asset = health_asset("aapl");
        asset.instrument_type = Some(InstrumentType::Option);
        let assets = vec![asset];
        let asset_service = AssetService::new(
            Arc::new(InMemoryAssetRepository::new(assets.clone())),
            Arc::new(InMemoryQuoteService::new(vec![], assets)),
        )
        .unwrap();
        let repository = InMemoryLotRepository::new(
            HashSet::from(["short-open".to_string(), "short-cover".to_string()]),
            HashSet::from(["aapl".to_string()]),
        );
        for fee in [dec!(0), dec!(1.25)] {
            for quantity in [dec!(4), dec!(10)] {
                let mut cover = buy_activity("short-cover", "business", "aapl", Some(dec!(0)));
                cover.subtype = Some(ACTIVITY_SUBTYPE_POSITION_CLOSE.to_string());
                cover.quantity = Some(quantity);
                cover.fee = Some(fee);
                cover.amount = Some(fee);
                repository
                    .replace_lots_for_account("business", &[short_lot(quantity - dec!(10))])
                    .await
                    .unwrap();
                repository
                    .sync_lot_disposals_for_account(
                        "business",
                        &[],
                        &[short_disposal(-quantity, dec!(0), fee)],
                        true,
                    )
                    .await
                    .unwrap();
                // Only the closing BUY is supplied: account selection must not depend on a SELL.
                let issues = gather_incomplete_basis_trade_activities(
                    &repository,
                    &asset_service,
                    &accounts,
                    &[cover],
                    None,
                )
                .await;
                assert!(issues.is_empty(), "cover {quantity}, fee {fee}");
            }
        }
    }

    /// Retains basis warnings for missing, mismatched, partial, or long-opening cover evidence.
    #[test]
    fn zero_price_short_closures_require_matching_lots_and_full_disposals() {
        let accounts = vec![health_account(
            "business",
            account_types::SECURITIES,
            TrackingMode::Transactions,
        )];
        let mut cover = buy_activity("short-cover", "business", "aapl", Some(dec!(0)));
        cover.subtype = Some(ACTIVITY_SUBTYPE_POSITION_CLOSE.to_string());
        cover.quantity = Some(dec!(10));
        for failure in [
            "missing lot",
            "missing disposal",
            "wrong lot",
            "wrong activity",
            "wrong account",
            "wrong asset",
            "long lot",
            "positive disposal",
            "partial disposal",
            "new long lot",
        ] {
            let mut lots = vec![short_lot(dec!(0))];
            let mut disposals = vec![short_disposal(dec!(-10), dec!(0), dec!(0))];
            match failure {
                "missing lot" => lots.clear(),
                "missing disposal" => disposals.clear(),
                "wrong lot" => disposals[0].lot_id = "other".to_string(),
                "wrong activity" => disposals[0].disposal_activity_id = "other".to_string(),
                "wrong account" => disposals[0].account_id = "other".to_string(),
                "wrong asset" => disposals[0].asset_id = "other".to_string(),
                "long lot" => lots[0].original_quantity = "10".to_string(),
                "positive disposal" => disposals[0].quantity = "10".to_string(),
                "partial disposal" => disposals[0].quantity = "-4".to_string(),
                "new long lot" => {
                    let mut long = short_lot(dec!(1));
                    long.id = "new-long".to_string();
                    long.open_activity_id = Some(cover.id.clone());
                    long.original_quantity = "1".to_string();
                    lots.push(long);
                }
                _ => unreachable!(),
            }
            let issues = incomplete_basis_trade_activities_from_data(
                &accounts,
                &[cover.clone()],
                &HashMap::from([("business".to_string(), lots)]),
                &HashMap::from([("business".to_string(), disposals)]),
                &HashMap::new(),
                None,
            );
            assert_eq!(issues.len(), 1, "{failure}");
            assert_eq!(issues[0].activity_id.as_deref(), Some("short-cover"));
        }
    }

    /// Accepts an ordinary sale whose activity has a disposal record.
    #[test]
    fn sell_with_matching_lot_disposal_is_not_reported() {
        let accounts = vec![health_account(
            "business",
            account_types::SECURITIES,
            TrackingMode::Transactions,
        )];
        let activities = vec![sell_activity("sell-aapl", "business", "aapl")];
        let mut disposal = short_disposal(dec!(1), dec!(291.10598755), dec!(0));
        disposal.disposal_activity_id = "sell-aapl".to_string();
        let disposals = HashMap::from([("business".to_string(), vec![disposal])]);
        let assets = HashMap::from([("aapl".to_string(), health_asset("aapl"))]);

        let issues = missing_lot_disposal_sells_from_data(
            &accounts,
            &activities,
            &disposals,
            &HashMap::new(),
            &assets,
            Some("America/Toronto"),
        );

        assert!(issues.is_empty());
    }

    /// Preserves an unmatched sale warning and its user-local activity date.
    #[test]
    fn sell_without_lot_disposal_is_reported_with_local_date() {
        let accounts = vec![health_account(
            "business",
            account_types::SECURITIES,
            TrackingMode::Transactions,
        )];
        let activities = vec![sell_activity("sell-aapl", "business", "aapl")];
        let disposals = HashMap::from([("business".to_string(), Vec::new())]);
        let assets = HashMap::from([("aapl".to_string(), health_asset("aapl"))]);

        let issues = missing_lot_disposal_sells_from_data(
            &accounts,
            &activities,
            &disposals,
            &HashMap::new(),
            &assets,
            Some("America/Toronto"),
        );

        assert_eq!(issues.len(), 1);
        assert_eq!(
            issues[0].issue_type,
            crate::health::checks::ConsistencyIssueType::MissingLotDisposalForSell
        );
        assert_eq!(issues[0].asset_symbol.as_deref(), Some("AAPL"));
        assert_eq!(
            issues[0].activity_date,
            Some(chrono::NaiveDate::from_ymd_opt(2026, 6, 1).unwrap())
        );
        assert_eq!(issues[0].proceeds, Some(dec!(291.10598755)));
    }

    /// A WAC short-opening SELL that shares a timestamp with its BUY_TO_CLOSE
    /// cover folds before the cover (via `activity_same_instant_rank`) even if
    /// the cover was inserted first; health checks must agree and not flag it.
    #[test]
    fn same_instant_pooled_short_open_after_cover_created_at_is_not_flagged() {
        let accounts = vec![health_account(
            "business",
            account_types::SECURITIES,
            TrackingMode::Transactions,
        )];
        let day = chrono::DateTime::parse_from_rfc3339("2026-06-02T04:00:00Z")
            .unwrap()
            .with_timezone(&Utc);

        let mut cover = buy_activity("1000-cover", "business", "aapl", Some(dec!(95)));
        cover.subtype = Some(ACTIVITY_SUBTYPE_POSITION_CLOSE.to_string());
        cover.quantity = Some(dec!(20));
        cover.activity_date = day;
        cover.created_at = chrono::DateTime::parse_from_rfc3339("2026-06-03T00:00:00.001Z")
            .unwrap()
            .with_timezone(&Utc);

        let mut pooled_short_open = sell_activity("2000-short-open", "business", "aapl");
        pooled_short_open.subtype = Some(ACTIVITY_SUBTYPE_POSITION_OPEN.to_string());
        pooled_short_open.quantity = Some(dec!(10));
        pooled_short_open.activity_date = day;
        pooled_short_open.created_at =
            chrono::DateTime::parse_from_rfc3339("2026-06-03T00:00:00.002Z")
                .unwrap()
                .with_timezone(&Utc);

        // WAC pooled short lot (discarded individual opening link) relieved by `1000-cover`.
        let mut lot = short_lot(dec!(0));
        lot.open_activity_id = None;
        lot.cost_basis_method = crate::accounts::CostBasisMethod::Wac.as_str().to_string();
        lot.open_date = "2026-06-01".to_string();
        let mut disposal = short_disposal(dec!(-20), dec!(2000), dec!(100));
        disposal.disposal_activity_id = cover.id.clone();

        let issues = missing_lot_disposal_sells_from_data(
            &accounts,
            &[cover, pooled_short_open],
            &HashMap::from([("business".to_string(), vec![disposal])]),
            &HashMap::from([("business".to_string(), vec![lot])]),
            &HashMap::from([("aapl".to_string(), health_asset("aapl"))]),
            Some("America/Toronto"),
        );

        assert!(
            issues.is_empty(),
            "expected pooled same-instant short open not to be flagged, got: {:?}",
            issues
        );
    }

    #[test]
    fn missing_lot_sell_proceeds_follow_core_trade_amount_rules() {
        let mut option_sell = sell_activity("sell-option", "business", "option");
        option_sell.quantity = Some(dec!(2));
        option_sell.unit_price = Some(dec!(1.5));
        option_sell.amount = Some(dec!(999));
        option_sell.fee = Some(dec!(0.25));

        let mut option_asset = health_asset("option");
        option_asset.instrument_type = Some(InstrumentType::Option);

        assert_eq!(
            health_sell_net_proceeds(&option_sell, Some(&option_asset)),
            dec!(999)
        );

        let mut bond_sell = option_sell.clone();
        bond_sell.id = "sell-bond".to_string();
        bond_sell.amount = Some(dec!(950));

        let mut bond_asset = health_asset("bond");
        bond_asset.instrument_type = Some(InstrumentType::Bond);

        assert_eq!(
            health_sell_net_proceeds(&bond_sell, Some(&bond_asset)),
            dec!(950)
        );

        // Missing final cash is not reconstructed from quantity and price.
        let mut bond_sell_no_amount = bond_sell.clone();
        bond_sell_no_amount.id = "sell-bond-no-amount".to_string();
        bond_sell_no_amount.amount = None;

        assert_eq!(
            health_sell_net_proceeds(&bond_sell_no_amount, Some(&bond_asset)),
            Decimal::ZERO
        );

        let mut taxed_sell = sell_activity("sell-taxed", "business", "aapl");
        taxed_sell.quantity = Some(dec!(10));
        taxed_sell.unit_price = Some(dec!(100));
        taxed_sell.fee = Some(dec!(5));
        taxed_sell.tax = Some(dec!(15));
        taxed_sell.amount = Some(dec!(980));

        assert_eq!(
            health_sell_net_proceeds(&taxed_sell, Some(&health_asset("aapl"))),
            dec!(980)
        );
    }

    #[tokio::test]
    async fn test_health_service_empty_portfolio() {
        let store = Arc::new(MockDismissalStore::new());
        let service = HealthService::new(store);

        let status = service
            .run_checks_with_data(
                "USD",
                0.0,
                &[],
                &HashMap::new(),
                &[],
                &[],
                &[],
                &[],
                &[],
                &None,
                &[],
                Some("UTC"),
                None,
                &[],
                &[],
            )
            .await
            .unwrap();

        assert_eq!(status.total_count(), 0);
        assert_eq!(status.overall_severity, crate::health::Severity::Info);
    }

    #[test]
    fn unknown_portfolio_totals_do_not_escalate_a_priced_subset() {
        for total in [None, Some(100_000.0)] {
            let ctx = HealthContext::new(HealthConfig::default(), "USD", total);
            let mut issues = PriceStalenessCheck::new().analyze(
                &[AssetHoldingInfo {
                    asset_id: "priced".into(),
                    symbol: "PRICED".into(),
                    name: None,
                    exchange_mic: None,
                    market_value: 100_000.0,
                    uses_market_pricing: true,
                }],
                &HashMap::new(),
                &ctx,
            );
            issues.extend(QuoteSyncCheck::new().analyze(
                &[QuoteSyncErrorInfo {
                    asset_id: "priced".into(),
                    symbol: "PRICED".into(),
                    error_count: 6,
                    last_error: None,
                    market_value: 100_000.0,
                    has_synced_before: true,
                    turned_off_provider: None,
                }],
                &ctx,
            ));
            issues.extend(ClassificationCheck::new().analyze(
                &[UnclassifiedAssetInfo {
                    asset_id: "priced".into(),
                    symbol: "PRICED".into(),
                    name: None,
                    market_value: 100_000.0,
                    missing_taxonomy: "asset_class".into(),
                }],
                &ctx,
            ));
            issues.extend(FxIntegrityCheck::new().analyze(
                &[FxPairInfo {
                    pair_id: "CAD:USD".into(),
                    from_currency: "CAD".into(),
                    to_currency: "USD".into(),
                    affected_mv: Some(100_000.0),
                    latest_quote_time: None,
                }],
                &ctx,
            ));
            assert_eq!(issues.len(), 4);
            for issue in issues {
                assert_eq!(issue.affected_mv_pct, total.map(|_| 1.0));
                assert_eq!(
                    issue.severity == crate::health::Severity::Critical,
                    total.is_some(),
                    "{}",
                    issue.title
                );
            }
        }
    }

    #[tokio::test]
    async fn test_dismiss_and_restore() {
        let store = Arc::new(MockDismissalStore::new());
        let service = HealthService::new(store.clone());

        // Dismiss an issue
        service
            .dismiss_issue("test_issue", "hash123")
            .await
            .unwrap();

        let dismissed = service.get_dismissed_ids().await.unwrap();
        assert_eq!(dismissed.len(), 1);
        assert_eq!(dismissed[0], "test_issue");

        // Restore the issue
        service.restore_issue("test_issue").await.unwrap();

        let dismissed = service.get_dismissed_ids().await.unwrap();
        assert!(dismissed.is_empty());
    }

    #[tokio::test]
    async fn test_config_validation() {
        let store = Arc::new(MockDismissalStore::new());
        let service = HealthService::new(store);

        // Invalid: warning >= critical
        let bad_config = HealthConfig {
            price_stale_warning_hours: 72,
            price_stale_critical_hours: 24, // Should be > warning
            ..Default::default()
        };

        let result = service.update_config(bad_config).await;
        assert!(result.is_err());
    }

    #[tokio::test]
    async fn test_health_check_with_issues() {
        let store = Arc::new(MockDismissalStore::new());
        let service = HealthService::new(store);

        let holdings = vec![AssetHoldingInfo {
            asset_id: "SEC:AAPL:XNAS".to_string(),
            symbol: "AAPL".to_string(),
            name: Some("Apple Inc.".to_string()),
            exchange_mic: None,
            market_value: 10_000.0,
            uses_market_pricing: true,
        }];

        // No quotes = stale
        let quote_times = HashMap::new();

        let status = service
            .run_checks_with_data(
                "USD",
                100_000.0,
                &holdings,
                &quote_times,
                &[],
                &[],
                &[],
                &[],
                &[],
                &None,
                &[],
                Some("UTC"),
                None,
                &[],
                &[],
            )
            .await
            .unwrap();

        assert_eq!(status.total_count(), 1);
        assert!(status.overall_severity >= crate::health::Severity::Error);
    }

    #[tokio::test]
    async fn test_dismissed_issues_filtered() {
        let store = Arc::new(MockDismissalStore::new());
        let service = HealthService::new(store);

        // First, run checks to get an issue
        let holdings = vec![AssetHoldingInfo {
            asset_id: "SEC:AAPL:XNAS".to_string(),
            symbol: "AAPL".to_string(),
            name: Some("Apple Inc.".to_string()),
            exchange_mic: None,
            market_value: 10_000.0,
            uses_market_pricing: true,
        }];
        let quote_times = HashMap::new();

        let status = service
            .run_checks_with_data(
                "USD",
                100_000.0,
                &holdings,
                &quote_times,
                &[],
                &[],
                &[],
                &[],
                &[],
                &None,
                &[],
                Some("UTC"),
                None,
                &[],
                &[],
            )
            .await
            .unwrap();

        assert_eq!(status.total_count(), 1);
        assert!(status.dismissed_issues.is_empty());
        let issue = &status.issues[0];
        let dismissed_id = issue.id.clone();

        // Dismiss the issue
        service
            .dismiss_issue(&issue.id, &issue.data_hash)
            .await
            .unwrap();

        // Run checks again - issue should be filtered out
        let status = service
            .run_checks_with_data(
                "USD",
                100_000.0,
                &holdings,
                &quote_times,
                &[],
                &[],
                &[],
                &[],
                &[],
                &None,
                &[],
                Some("UTC"),
                None,
                &[],
                &[],
            )
            .await
            .unwrap();

        assert_eq!(status.total_count(), 0);
        assert!(status.issue_counts.is_empty());
        assert_eq!(status.overall_severity, crate::health::Severity::Info);
        // The dismissed issue is still reported, apart, so it can be restored.
        assert_eq!(status.dismissed_issues.len(), 1);
        assert_eq!(status.dismissed_issues[0].id, dismissed_id);

        service.restore_issue(&dismissed_id).await.unwrap();
        let status = service
            .run_checks_with_data(
                "USD",
                100_000.0,
                &holdings,
                &quote_times,
                &[],
                &[],
                &[],
                &[],
                &[],
                &None,
                &[],
                Some("UTC"),
                None,
                &[],
                &[],
            )
            .await
            .unwrap();

        assert_eq!(status.total_count(), 1);
        assert!(status.dismissed_issues.is_empty());
    }

    fn stale(asset_id: &str, days_stale: i64) -> StaleAssetInfo {
        StaleAssetInfo {
            asset_id: asset_id.to_string(),
            name: Some(format!("{asset_id} name")),
            valuation_date: NaiveDate::from_ymd_opt(2026, 1, 1).unwrap(),
            days_stale,
        }
    }

    fn manual_asset(id: &str, kind: AssetKind) -> Asset {
        Asset {
            kind,
            quote_mode: QuoteMode::Manual,
            instrument_type: None,
            instrument_symbol: None,
            instrument_exchange_mic: None,
            ..health_asset(id)
        }
    }

    /// Net worth that reports the given stale valuations, or fails without any.
    struct StubNetWorth(Option<Vec<StaleAssetInfo>>);

    #[async_trait]
    impl NetWorthServiceTrait for StubNetWorth {
        async fn get_net_worth(
            &self,
            date: NaiveDate,
        ) -> Result<crate::portfolio::net_worth::NetWorthResponse> {
            let stale_assets = self
                .0
                .clone()
                .ok_or_else(|| crate::errors::Error::Asset("net worth unavailable".to_string()))?;
            let mut response =
                crate::portfolio::net_worth::NetWorthResponse::empty(date, "USD".to_string());
            response.stale_assets = stale_assets;
            Ok(response)
        }

        async fn get_net_worth_history(
            &self,
            _start_date: NaiveDate,
            _end_date: NaiveDate,
        ) -> Result<Vec<crate::portfolio::net_worth::NetWorthHistoryPoint>> {
            Ok(Vec::new())
        }
    }

    #[test]
    fn stale_valuations_keep_only_manually_priced_assets() {
        let assets = vec![
            manual_asset("house", AssetKind::Property),
            manual_asset("mortgage", AssetKind::Liability),
            health_asset("aapl"),
        ];
        let kept = manually_valued(
            vec![
                stale("house", 120),
                stale("aapl", 95),
                stale("INVESTMENTS:acc-1", 100),
                stale("mortgage", 200),
                stale("deleted-asset", 300),
            ],
            &assets,
        );

        let ids: Vec<&str> = kept.iter().map(|v| v.asset_id.as_str()).collect();
        assert_eq!(ids, vec!["house", "mortgage"]);
    }

    #[tokio::test]
    async fn stale_valuations_need_a_working_net_worth_service() {
        let today = NaiveDate::from_ymd_opt(2026, 6, 1).unwrap();
        assert!(net_worth_stale_valuations(None, today).await.is_empty());

        let failing = StubNetWorth(None);
        assert!(net_worth_stale_valuations(Some(&failing), today)
            .await
            .is_empty());

        let working = StubNetWorth(Some(vec![stale("house", 120)]));
        let found = net_worth_stale_valuations(Some(&working), today).await;
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].asset_id, "house");
    }

    async fn stale_valuation_issues(
        service: &HealthService,
        stale_valuations: &[StaleAssetInfo],
    ) -> Vec<HealthIssue> {
        let generation = service.cache.read().await.generation;
        service
            .run_checks_with_stale_valuations(
                generation,
                "USD",
                Some(0.0),
                &[],
                &HashMap::new(),
                &[],
                &[],
                &[],
                &[],
                &[],
                &None,
                &[],
                Some("UTC"),
                None,
                &[],
                &[],
                stale_valuations,
                &[],
            )
            .await
            .unwrap()
            .issues
            .into_iter()
            .filter(|issue| issue.code.as_deref() == Some("price_manual_valuation_stale"))
            .collect()
    }

    #[tokio::test]
    async fn stale_valuation_dismissal_holds_until_the_assets_change() {
        let service = HealthService::new(Arc::new(MockDismissalStore::new()));

        let issues = stale_valuation_issues(&service, &[stale("house", 120)]).await;
        assert_eq!(issues.len(), 1);
        let issue = &issues[0];
        assert_eq!(issue.severity, crate::health::Severity::Warning);
        assert_eq!(
            issue.category,
            crate::health::HealthCategory::PriceStaleness
        );
        service
            .dismiss_issue(&issue.id, &issue.data_hash)
            .await
            .unwrap();

        // Another day older is the same set of assets, so it stays dismissed.
        assert!(stale_valuation_issues(&service, &[stale("house", 121)])
            .await
            .is_empty());

        // A newly stale asset brings the issue back.
        let issues =
            stale_valuation_issues(&service, &[stale("house", 122), stale("car", 91)]).await;
        assert_eq!(issues.len(), 1);
        assert_eq!(issues[0].affected_count, 2);
    }

    #[tokio::test]
    async fn stale_valuation_dismissal_ends_with_a_new_value() {
        let service = HealthService::new(Arc::new(MockDismissalStore::new()));
        let issues = stale_valuation_issues(&service, &[stale("house", 120)]).await;
        service
            .dismiss_issue(&issues[0].id, &issues[0].data_hash)
            .await
            .unwrap();

        // The house gets a new value (no issue while it is fresh), and that
        // value goes stale too. The earlier dismissal must not hide it.
        assert!(stale_valuation_issues(&service, &[]).await.is_empty());
        let restaled = StaleAssetInfo {
            valuation_date: NaiveDate::from_ymd_opt(2026, 5, 1).unwrap(),
            ..stale("house", 95)
        };
        let issues = stale_valuation_issues(&service, &[restaled]).await;
        assert_eq!(issues.len(), 1);
        assert_eq!(issues[0].affected_count, 1);
    }
}
