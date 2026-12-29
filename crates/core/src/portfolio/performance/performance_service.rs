//! Performance served from stored rows through the kernel's `measure`
//! stage: load valuations, lots and disposals, recompile the facts, measure.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, RwLock};
use std::time::Instant;

use async_trait::async_trait;
use chrono::{Duration, NaiveDate};
use futures::stream::{self, StreamExt};
use log::{debug, warn};
use rust_decimal::Decimal;
use wealthfolio_portfolio_engine as engine;
use wealthfolio_portfolio_engine::model::{AccountId, Currency};

use super::performance_model::*;
use crate::accounts::{Account, TrackingMode};
use crate::constants::DECIMAL_PRECISION;
use crate::errors::{Error, Result, ValidationError, ACCOUNT_PERFORMANCE_PENDING};
use crate::fx::currency::normalize_currency_code;
use crate::lots::LotRepositoryTrait;
use crate::portfolio::coordinator::{account_history_pending, blocking, rows, FactSources};
use crate::portfolio::economic_events::BasisStatus;
use crate::portfolio::projection::MarkerScope;
use crate::portfolio::valuation::{DailyAccountValuation, ValuationRepositoryTrait};
use crate::quotes::{Quote, QuoteServiceTrait};
use crate::settings::{
    risk_free_rate_from_percent, SettingsServiceTrait, RISK_FREE_RATE_PERCENT_KEY,
};
use crate::utils::time_utils::{parse_user_timezone_or_default, user_today};

#[allow(clippy::too_many_arguments)]
#[async_trait]
pub trait PerformanceServiceTrait: Send + Sync {
    /// Account page only. A summary profile omits the history curves.
    async fn account_performance(
        &self,
        _account: &Account,
        _start: Option<NaiveDate>,
        _end: Option<NaiveDate>,
        _summary: Option<PerformanceSummaryProfile>,
    ) -> Result<PerformanceResult> {
        Err(Error::Unexpected(
            "Account currency reporting unavailable".into(),
        ))
    }

    async fn calculate_performance_history(
        &self,
        item_type: &str,
        item_id: &str,
        start_date: Option<NaiveDate>,
        end_date: Option<NaiveDate>,
        tracking_mode: Option<TrackingMode>,
        account_type: Option<&str>,
    ) -> Result<PerformanceResult>;

    async fn calculate_performance_history_for_accounts(
        &self,
        scope_id: &str,
        account_ids: &[String],
        base_currency: &str,
        account_tracking_modes: &HashMap<String, TrackingMode>,
        account_types: &HashMap<String, String>,
        start_date: Option<NaiveDate>,
        end_date: Option<NaiveDate>,
    ) -> Result<PerformanceResult>;

    /// A benchmark symbol measured with a scope's own money: its
    /// money-weighted view replays the accounts' deposits and withdrawals
    /// into the symbol; its time-weighted view stays the price return.
    async fn calculate_symbol_performance_replayed(
        &self,
        symbol: &str,
        start_date: Option<NaiveDate>,
        end_date: Option<NaiveDate>,
        _account_ids: &[String],
    ) -> Result<PerformanceResult> {
        self.calculate_performance_history("symbol", symbol, start_date, end_date, None, None)
            .await
    }

    async fn calculate_performance_summary(
        &self,
        item_type: &str,
        item_id: &str,
        start_date: Option<NaiveDate>,
        end_date: Option<NaiveDate>,
        tracking_mode: Option<TrackingMode>,
        account_type: Option<&str>,
        profile: PerformanceSummaryProfile,
    ) -> Result<PerformanceResult>;

    #[allow(clippy::too_many_arguments)]
    async fn calculate_performance_summary_for_accounts(
        &self,
        scope_id: &str,
        account_ids: &[String],
        base_currency: &str,
        account_tracking_modes: &HashMap<String, TrackingMode>,
        account_types: &HashMap<String, String>,
        start_date: Option<NaiveDate>,
        end_date: Option<NaiveDate>,
        profile: PerformanceSummaryProfile,
    ) -> Result<PerformanceResult>;

    /// Measures multiple base-currency scopes from one shared history read.
    /// Returns `Ok(None)` when the implementation does not batch or falls back
    /// to per-scope execution so individual scope errors stay isolated.
    async fn calculate_performance_summaries_for_base_scopes(
        &self,
        _scopes: &[(String, Vec<String>)],
        _start_date: Option<NaiveDate>,
        _end_date: Option<NaiveDate>,
        _profile: PerformanceSummaryProfile,
    ) -> Result<Option<HashMap<String, Result<PerformanceResult>>>> {
        Ok(None)
    }

    /// Calculates lightweight account performance metrics (cumulative returns and portfolio weights) for multiple accounts.
    /// This method efficiently fetches the latest and previous day's valuations in bulk to minimize database queries.
    /// Can be used for a single account by passing a slice with one ID.
    fn calculate_accounts_simple_performance(
        &self,
        account_ids: &[String],
    ) -> Result<Vec<SimplePerformanceMetrics>>;
}

pub const PERFORMANCE_SUMMARY_BATCH_PARALLELISM: usize = 4;

/// How far before the asked window a symbol's prices are read, to find the
/// last close before it across weekends and holidays.
const PRICE_LOOKBACK_DAYS: i64 = 10;

/// A symbol's closes over a window, and the last positive close before it.
struct SymbolWindow {
    currency: Currency,
    earlier: Option<(NaiveDate, Decimal)>,
    points: Vec<(NaiveDate, Decimal)>,
}

struct PerformanceSummaryBatchScopeResult {
    key: String,
    result: PerformanceResult,
    timing: PerformanceSummaryScopeTiming,
}

pub async fn calculate_performance_summary_batch_for_accounts<T>(
    performance_service: Arc<T>,
    scopes: Vec<PerformanceSummaryBatchScope>,
    accounts_by_id: HashMap<String, Account>,
    base_currency: String,
    start_date: Option<NaiveDate>,
    end_date: Option<NaiveDate>,
    profile: PerformanceSummaryProfile,
) -> PerformanceSummaryBatchResult
where
    T: PerformanceServiceTrait + ?Sized + 'static,
{
    let total_scope_count = scopes.len();
    let batch_start = Instant::now();
    // Pre-compute eligible base-currency scopes from a single shared history
    // read when the batch contains multiple scopes; single-account native
    // currency scopes and any shared-load failure fall back per scope below.
    let base_scopes_to_batch: Vec<(String, Vec<String>)> = scopes
        .iter()
        .filter(|scope| scope.reporting_currency != Some(ReportingCurrency::Account))
        .filter_map(|scope| {
            let ids = performance_account_ids_from_map(&accounts_by_id, &scope.account_ids);
            (!ids.is_empty()).then(|| (scope.key(), ids))
        })
        .collect();
    let shared_base_results: Option<Arc<HashMap<String, Result<PerformanceResult>>>> =
        if base_scopes_to_batch.len() > 1 {
            performance_service
                .calculate_performance_summaries_for_base_scopes(
                    &base_scopes_to_batch,
                    start_date,
                    end_date,
                    profile,
                )
                .await
                .ok()
                .flatten()
                .map(Arc::new)
        } else {
            None
        };
    let mut results = HashMap::new();
    let mut scope_results = stream::iter(scopes.into_iter().enumerate())
        .map(|(scope_index, scope)| {
            let performance_service = Arc::clone(&performance_service);
            let accounts_by_id = accounts_by_id.clone();
            let base_currency = base_currency.clone();
            let shared_base_results = shared_base_results.clone();
            async move {
                let key = scope.key();
                let account_ids =
                    performance_account_ids_from_map(&accounts_by_id, &scope.account_ids);
                let scope_start = Instant::now();

                if account_ids.is_empty() {
                    let mut result = empty_performance_metrics(
                        &key,
                        base_currency.clone(),
                        start_date,
                        end_date,
                    );
                    if !scope.account_ids.is_empty() {
                        result.data_quality.warnings.push(
                            "Requested accounts were excluded because they are archived or not eligible for performance."
                                .to_string(),
                        );
                        sync_performance_summary_quality(&mut result);
                    }
                    let timing = PerformanceSummaryScopeTiming {
                        index: scope_index + 1,
                        total: total_scope_count,
                        key: key.clone(),
                        requested_accounts: scope.account_ids.len(),
                        eligible_accounts: 0,
                        tracking_composition: "none".to_string(),
                        warnings: result.data_quality.warnings.len(),
                        skipped: true,
                        failed: false,
                        elapsed_ms: scope_start.elapsed().as_secs_f64() * 1000.0,
                    };
                    return PerformanceSummaryBatchScopeResult {
                        key,
                        result,
                        timing,
                    };
                }

                let tracking_modes =
                    performance_account_tracking_modes_from_map(&accounts_by_id, &account_ids);
                let account_types =
                    performance_account_types_from_map(&accounts_by_id, &account_ids);
                let tracking_composition =
                    performance_tracking_composition(&tracking_modes, &account_ids);
                // Counted as the key counts them, so a repeated id is one account.
                let requested_account_count =
                    unique_account_ids(scope.account_ids.iter().cloned()).len();
                let in_account_currency =
                    scope.reporting_currency == Some(ReportingCurrency::Account);
                let own_account = match account_ids.as_slice() {
                    [account_id] if in_account_currency && requested_account_count == 1 => {
                        accounts_by_id.get(account_id)
                    }
                    _ => None,
                };
                let calculation = if in_account_currency {
                    // The account page's own measure, so the two agree.
                    match own_account {
                        Some(account) => {
                            performance_service
                                .account_performance(account, start_date, end_date, Some(profile))
                                .await
                        }
                        None => Err(Error::Validation(ValidationError::InvalidInput(
                            "Account currency reporting covers a single account.".to_string(),
                        ))),
                    }
                } else if let Some(precomputed) = shared_base_results
                    .as_deref()
                    .and_then(|map| map.get(&key))
                {
                    match precomputed {
                        Ok(result) => Ok(result.clone()),
                        Err(error) => Err(Error::Unexpected(error.to_string())),
                    }
                } else {
                    performance_service
                        .calculate_performance_summary_for_accounts(
                            &key,
                            &account_ids,
                            &base_currency,
                            &tracking_modes,
                            &account_types,
                            start_date,
                            end_date,
                            profile,
                        )
                        .await
                };

                let mut result = match calculation {
                    Ok(result) => result,
                    Err(error) => {
                        let pending = matches!(error, Error::AccountPerformancePending);
                        // Described as the account's own result would be.
                        let (id, currency) = match own_account {
                            Some(account) => (account.id.as_str(), account.currency.clone()),
                            None => (key.as_str(), base_currency.clone()),
                        };
                        let mut result = unavailable_performance_metrics(
                            id,
                            currency,
                            start_date,
                            end_date,
                            format!(
                                "Performance unavailable for this scope: Failed to calculate performance summary: {error}"
                            ),
                        );
                        if pending {
                            // As the account page is told, so the host can keep the last figure.
                            for view in [
                                &mut result.returns.twr,
                                &mut result.returns.money_weighted,
                                &mut result.returns.return_on_cost,
                            ] {
                                view.unavailable_reason_code =
                                    Some(ACCOUNT_PERFORMANCE_PENDING.to_string());
                            }
                        }
                        result.data_quality.status = DataQualityStatus::Partial;
                        sync_performance_summary_quality(&mut result);
                        let timing = PerformanceSummaryScopeTiming {
                            index: scope_index + 1,
                            total: total_scope_count,
                            key: key.clone(),
                            requested_accounts: requested_account_count,
                            eligible_accounts: account_ids.len(),
                            tracking_composition,
                            warnings: result.data_quality.warnings.len(),
                            skipped: false,
                            failed: true,
                            elapsed_ms: scope_start.elapsed().as_secs_f64() * 1000.0,
                        };
                        return PerformanceSummaryBatchScopeResult {
                            key,
                            result,
                            timing,
                        };
                    }
                };

                if account_ids.len() != requested_account_count {
                    result.data_quality.warnings.push(
                        "Some requested accounts were excluded because they are archived or not eligible for performance."
                            .to_string(),
                    );
                    result.data_quality.status = DataQualityStatus::Partial;
                    sync_performance_summary_quality(&mut result);
                }

                let timing = PerformanceSummaryScopeTiming {
                    index: scope_index + 1,
                    total: total_scope_count,
                    key: key.clone(),
                    requested_accounts: requested_account_count,
                    eligible_accounts: account_ids.len(),
                    tracking_composition,
                    warnings: result.data_quality.warnings.len(),
                    skipped: false,
                    failed: false,
                    elapsed_ms: scope_start.elapsed().as_secs_f64() * 1000.0,
                };
                PerformanceSummaryBatchScopeResult {
                    key,
                    result,
                    timing,
                }
            }
        })
        .buffer_unordered(PERFORMANCE_SUMMARY_BATCH_PARALLELISM);

    let mut failed_scope_count = 0usize;
    let mut scope_timings = Vec::new();
    while let Some(scope_result) = scope_results.next().await {
        if scope_result.timing.failed {
            failed_scope_count += 1;
        }
        scope_timings.push(scope_result.timing);
        results.insert(scope_result.key, scope_result.result);
    }

    PerformanceSummaryBatchResult {
        results,
        failed_scope_count,
        scope_timings,
        elapsed_ms: batch_start.elapsed().as_secs_f64() * 1000.0,
    }
}

/// What `measure` evaluates: one account's own history, or a scope.
enum MeasureTarget {
    Account {
        id: String,
        currency: Option<String>,
    },
    Scope {
        id: String,
        accounts: Vec<String>,
    },
}

/// The settings one `measure` uses, read together before it leaves the
/// caller's thread; the risk-free rate, a stored setting, is read with the
/// rows off the async workers.
struct ReadSettings {
    account_currency: Option<String>,
    base_currency: String,
    timezone: String,
    as_of: NaiveDate,
    /// The base currency's yearly risk-free rate, when one is set.
    risk_free_rate: Option<Decimal>,
}

#[derive(Clone)]
pub struct PerformanceService {
    base_currency: Arc<RwLock<String>>,
    timezone: Arc<RwLock<String>>,
    sources: FactSources,
    quotes: Arc<dyn QuoteServiceTrait>,
    valuations: Arc<dyn ValuationRepositoryTrait>,
    lots: Arc<dyn LotRepositoryTrait>,
    settings: Arc<dyn SettingsServiceTrait>,
}

impl PerformanceService {
    pub fn new(
        base_currency: Arc<RwLock<String>>,
        timezone: Arc<RwLock<String>>,
        sources: FactSources,
        valuations: Arc<dyn ValuationRepositoryTrait>,
        lots: Arc<dyn LotRepositoryTrait>,
        settings: Arc<dyn SettingsServiceTrait>,
    ) -> Self {
        let quotes = sources.quotes.clone();
        Self {
            base_currency,
            timezone,
            sources,
            quotes,
            valuations,
            lots,
            settings,
        }
    }

    fn base_currency(&self) -> String {
        self.base_currency
            .read()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
    }

    fn timezone(&self) -> String {
        self.timezone
            .read()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
    }

    fn today(&self) -> NaiveDate {
        user_today(parse_user_timezone_or_default(&self.timezone()))
    }

    /// The yearly risk-free rate set for the base currency, read for each
    /// measurement so a change applies to the next one. A saved value that
    /// is not a valid rate reads as none, as the settings show it. A storage
    /// read: callers make it off the async workers.
    fn risk_free_rate(&self) -> Result<Option<Decimal>> {
        Ok(self
            .settings
            .get_setting_value(RISK_FREE_RATE_PERCENT_KEY)?
            .as_deref()
            .and_then(risk_free_rate_from_percent))
    }

    /// The rate a price series quoted in `currency` measures its Sharpe and
    /// Sortino against: the base currency's says nothing about cash in
    /// another, so there the ratios are withheld. Off the async workers, as
    /// `risk_free_rate`.
    fn price_series_risk_free(&self, currency: &Currency) -> Result<engine::RiskFreeRate> {
        Ok(match self.risk_free_rate()? {
            None => engine::RiskFreeRate::Zero,
            Some(rate) if same_currency(currency.as_str(), &self.base_currency()) => {
                engine::RiskFreeRate::Yearly(rate)
            }
            Some(rate) => engine::RiskFreeRate::OtherCurrency(rate),
        })
    }

    fn validate_window(start: Option<NaiveDate>, end: Option<NaiveDate>) -> Result<()> {
        if let (Some(start), Some(end)) = (start, end) {
            if start > end {
                return Err(Error::Validation(ValidationError::InvalidInput(
                    "Start date must be before end date".to_string(),
                )));
            }
        }
        Ok(())
    }

    /// Measures the stored rows: `Account` is the single-account view,
    /// `Scope` the scoped aggregation (legacy always routed `_for_accounts`
    /// through the scoped path, even for one account, so same-account FX
    /// transfer pairs keep their attribution).
    ///
    /// The read loads the accounts' whole history, so it runs off the async
    /// workers. The base currency, the timezone and "today" are read here,
    /// together, on the caller's thread, where tests pin the clock; the
    /// risk-free rate is a settings-table read, so it is read in the dispatch.
    async fn measure(
        &self,
        target: MeasureTarget,
        start: Option<NaiveDate>,
        end: Option<NaiveDate>,
        profile: PerformanceSummaryProfile,
        include_series: bool,
    ) -> Result<PerformanceResult> {
        Self::validate_window(start, end)?;
        let timezone = self.timezone();
        let settings = ReadSettings {
            account_currency: match &target {
                MeasureTarget::Account { currency, .. } => currency.clone(),
                MeasureTarget::Scope { .. } => None,
            },
            base_currency: self.base_currency(),
            as_of: user_today(parse_user_timezone_or_default(&timezone)),
            timezone,
            risk_free_rate: None,
        };
        let service = self.clone();
        let handle = tokio::runtime::Handle::current();
        blocking(move || {
            let mut settings = settings;
            // A settings read, so off the async workers too. Only the full
            // profile has ratios to measure against a rate.
            if profile == PerformanceSummaryProfile::Full {
                settings.risk_free_rate = service.risk_free_rate()?;
            }
            handle.block_on(service.measure_rows(
                &target,
                start,
                end,
                profile,
                include_series,
                &settings,
            ))
        })
        .await
    }

    async fn measure_rows(
        &self,
        target: &MeasureTarget,
        start: Option<NaiveDate>,
        end: Option<NaiveDate>,
        profile: PerformanceSummaryProfile,
        include_series: bool,
        settings: &ReadSettings,
    ) -> Result<PerformanceResult> {
        let account_ids: &[String] = match target {
            MeasureTarget::Account { id, .. } => std::slice::from_ref(id),
            MeasureTarget::Scope { accounts, .. } => accounts,
        };
        let window = engine::Window { start, end };
        let kernel_profile = match profile {
            PerformanceSummaryProfile::Full => engine::MeasureProfile::Full,
            PerformanceSummaryProfile::Summary => engine::MeasureProfile::Summary,
            PerformanceSummaryProfile::Dashboard => engine::MeasureProfile::Dashboard,
        };
        let result = self
            .with_measure_inputs(account_ids, settings, kernel_profile, |inputs| {
                Ok(match target {
                    MeasureTarget::Account { id, .. } => engine::measure_account(
                        inputs,
                        &AccountId::new(id),
                        window,
                        kernel_profile,
                        include_series,
                    )?,
                    MeasureTarget::Scope { id, accounts } => {
                        let scope: Vec<AccountId> = accounts.iter().map(AccountId::new).collect();
                        engine::measure_scope(
                            inputs,
                            id,
                            &scope,
                            window,
                            kernel_profile,
                            include_series,
                        )?
                    }
                })
            })
            .await?;
        Ok(from_kernel(result))
    }

    /// Loads the stored rows of `account_ids` and runs `read` over the
    /// measure inputs built from them. Lots and disposals are loaded for every
    /// read because security transfer pairs also need disposals to determine
    /// transferred-out units.
    async fn with_measure_inputs<T>(
        &self,
        account_ids: &[String],
        settings: &ReadSettings,
        profile: engine::MeasureProfile,
        read: impl FnOnce(&engine::MeasureInputs<'_>) -> Result<T>,
    ) -> Result<T> {
        let currency = settings
            .account_currency
            .as_deref()
            .unwrap_or(&settings.base_currency);
        let native = !same_currency(currency, &settings.base_currency);
        let measured = rows::measure_engine(
            &self.sources,
            account_ids,
            currency,
            &settings.timezone,
            settings.as_of,
        )?;

        // A pending sale would combine its new realized gain with the old
        // unrealized gain. Check the measured transfer partners as well.
        if native {
            let accounts = measured.facts().accounts();
            for marker in self.sources.projections.pending_markers()? {
                if let MarkerScope::Account(id) = marker.scope {
                    if accounts
                        .get(&AccountId::new(id))
                        .is_some_and(|a| !a.archived)
                    {
                        return Err(Error::AccountPerformancePending);
                    }
                }
            }
        }

        let valuation_rows = if account_ids.len() == 1 {
            self.valuations
                .get_historical_valuations(&account_ids[0], None, None)?
        } else {
            self.valuations
                .get_historical_valuations_for_accounts(account_ids, None, None)?
        };
        let (lot_rows, disposal_rows) = if native {
            (Vec::new(), Vec::new())
        } else if account_ids.len() == 1 {
            (
                self.lots.get_all_lots_for_account(&account_ids[0]).await?,
                self.lots
                    .get_lot_disposals_for_account(&account_ids[0])
                    .await?,
            )
        } else {
            (
                self.lots.get_all_lots_for_accounts(account_ids).await?,
                self.lots
                    .get_lot_disposals_for_accounts(account_ids)
                    .await?,
            )
        };
        // The setting can change before the coordinator replaces the rows.
        if settings.account_currency.is_some()
            && valuation_rows.iter().any(|row| {
                !same_currency(&row.account_currency, currency)
                    || (!native && !same_currency(&row.base_currency, currency))
            })
        {
            return Err(account_history_pending());
        }
        let series = if native {
            rows::account_series(&valuation_rows)?
        } else {
            rows::stored_series(&valuation_rows)
        };
        // Cash transfers can link a cash-only account to a large investment
        // history. Only a position action in the requested account needs lots.
        let (lots, disposals, rejected) = if native
            && measured.ledger().events.iter().any(|event| {
                !matches!(event.action, engine::model::Action::None)
                    && series.contains_key(&event.account)
            }) {
            // The existing measurement facts include transfer partners and FX.
            // Fold the ledger in account currency without pricing daily holdings.
            let bundle = measured.project()?;
            let rejected = bundle.rejected_activities();
            let mut lots = measured.lots(&bundle);
            let mut disposals = bundle.disposals;
            lots.retain(|l| series.contains_key(&l.account));
            disposals.retain(|d| series.contains_key(&d.account));
            (lots, disposals, rejected)
        } else {
            (
                rows::stored_lots(&lot_rows),
                rows::stored_disposals(&disposal_rows),
                rows::stored_rejections(&self.sources, &measured)?,
            )
        };
        let mut inputs = measured.measure_inputs(&series, &lots, &disposals, &rejected, profile);
        inputs.risk_free = match settings.risk_free_rate {
            None => engine::RiskFreeRate::Zero,
            Some(rate) if native => engine::RiskFreeRate::OtherCurrency(rate),
            Some(rate) => engine::RiskFreeRate::Yearly(rate),
        };
        read(&inputs)
    }

    /// The scope's opening capital and dated deposits and withdrawals over
    /// the window, to replay into a benchmark. Loads the accounts' whole
    /// history, so it runs off the async workers.
    async fn scope_cash_flows(
        &self,
        account_ids: Vec<String>,
        start: Option<NaiveDate>,
        end: Option<NaiveDate>,
    ) -> Result<Option<engine::ScopeCashFlows>> {
        Self::validate_window(start, end)?;
        let timezone = self.timezone();
        let settings = ReadSettings {
            account_currency: None,
            base_currency: self.base_currency(),
            as_of: user_today(parse_user_timezone_or_default(&timezone)),
            timezone,
            // The flows carry no ratio to measure against a rate.
            risk_free_rate: None,
        };
        let service = self.clone();
        let handle = tokio::runtime::Handle::current();
        blocking(move || {
            handle.block_on(async {
                let scope: Vec<AccountId> = account_ids.iter().map(AccountId::new).collect();
                service
                    .with_measure_inputs(
                        &account_ids,
                        &settings,
                        engine::MeasureProfile::Full,
                        |inputs| {
                            Ok(engine::scope_cash_flows(
                                inputs,
                                &scope,
                                engine::Window { start, end },
                            )?)
                        },
                    )
                    .await
            })
        })
        .await
    }

    /// The symbol's daily closes over the window, or the result explaining
    /// why there are none. They open on the asked start: when the market was
    /// closed that day, the last positive close before it is carried onto the
    /// start, as an account's calendar-daily history carries its own. Without
    /// one they open on the first trading day.
    async fn symbol_window(
        &self,
        asset_id: &str,
        start: Option<NaiveDate>,
        end: Option<NaiveDate>,
    ) -> Result<std::result::Result<SymbolWindow, PerformanceResult>> {
        let end_date = end.unwrap_or_else(|| self.today());
        let start_date = start.unwrap_or_else(|| end_date - Duration::days(365));
        if start_date > end_date {
            return Err(Error::Validation(ValidationError::InvalidInput(format!(
                "Effective start date {} must be before effective end date {}",
                start_date, end_date
            ))));
        }
        // The default window is a length, not a day the user asked for: it
        // needs no close to open on.
        let read_start = match start {
            Some(start) => start - Duration::days(PRICE_LOOKBACK_DAYS),
            None => start_date,
        };
        let quotes = self
            .quotes
            .fetch_quotes_for_symbol(asset_id, "USD", read_start, end_date)
            .await?;
        let (mut before, within): (Vec<_>, Vec<_>) = quotes
            .into_iter()
            .partition(|quote| quote.timestamp.date_naive() < start_date);
        // The window's own quotes name the currency. A close before it in
        // another one (pounds, then pence) is no base for them.
        let currency = within
            .first()
            .and_then(|quote| Currency::parse(&quote.currency))
            .unwrap_or_else(|| Currency::parse("USD").expect("valid currency"));
        if let Some(opening) = within.first() {
            before.retain(|quote| quote.currency == opening.currency);
        }
        let closes = |quotes: Vec<Quote>| {
            let mut closes: Vec<(NaiveDate, Decimal)> = quotes
                .into_iter()
                .map(|quote| {
                    (
                        quote.timestamp.date_naive(),
                        quote.close.round_dp(DECIMAL_PRECISION),
                    )
                })
                .collect();
            closes.sort_by_key(|(date, _)| *date);
            closes.dedup_by_key(|(date, _)| *date);
            closes
        };
        let (before, mut points) = (closes(before), closes(within));
        let Some(&(first, _)) = points.first() else {
            warn!(
                "Asset '{}': No quote data found between {} and {}.",
                asset_id, start_date, end_date
            );
            return Ok(Err(unavailable_performance_metrics(
                asset_id,
                "USD".to_string(),
                Some(start_date),
                Some(end_date),
                "Performance unavailable: no quote data found for the selected period.",
            )));
        };
        // Skip non-positive pre-window quotes so a zero quote never shadows an
        // earlier positive close.
        let earlier = before
            .into_iter()
            .rfind(|(_, price)| *price > Decimal::ZERO);
        if let Some((_, close)) = earlier.filter(|_| first > start_date) {
            points.insert(0, (start_date, close));
        }
        Ok(Ok(SymbolWindow {
            currency,
            earlier,
            points,
        }))
    }

    async fn symbol_performance(
        &self,
        asset_id: &str,
        start: Option<NaiveDate>,
        end: Option<NaiveDate>,
    ) -> Result<PerformanceResult> {
        Ok(match self.symbol_window(asset_id, start, end).await? {
            // The rate is a settings read: off the async workers, with
            // the measure.
            Ok(SymbolWindow {
                currency, points, ..
            }) => {
                let service = self.clone();
                let asset_id = asset_id.to_string();
                blocking(move || {
                    let risk_free = service.price_series_risk_free(&currency)?;
                    Ok(from_kernel(engine::measure_price_series(
                        &asset_id, &currency, &points, risk_free,
                    )))
                })
                .await?
            }
            Err(unavailable) => unavailable,
        })
    }

    /// Legacy `calculate_simple_performance`: latest-row gain and weight.
    pub fn calculate_simple_performance(
        current: &DailyAccountValuation,
        _previous: Option<&DailyAccountValuation>,
        total_portfolio_value_base: Option<Decimal>,
    ) -> SimplePerformanceMetrics {
        let total_gain_loss_amount = current.total_value - current.net_contribution;
        let denominator = current.net_contribution;
        let cumulative_return_percent = if !denominator.is_zero() {
            Some((total_gain_loss_amount / denominator).round_dp(4))
        } else if total_gain_loss_amount.is_zero() {
            Some(Decimal::ZERO)
        } else {
            None
        };
        let total_value_base = current.total_value_base;
        let portfolio_weight = match total_portfolio_value_base {
            Some(total) if !total.is_zero() => Some(
                (total_value_base / total)
                    .max(Decimal::ZERO)
                    .min(Decimal::ONE)
                    .round_dp(4),
            ),
            Some(_) if total_value_base.is_zero() => Some(Decimal::ZERO),
            _ => None,
        };
        SimplePerformanceMetrics {
            account_id: current.account_id.clone(),
            total_value: Some(current.total_value),
            account_currency: Some(current.account_currency.clone()),
            base_currency: Some(current.base_currency.clone()),
            fx_rate_to_base: Some(current.fx_rate_to_base),
            total_gain_loss_amount: Some(total_gain_loss_amount.round_dp(2)),
            cumulative_return_percent,
            portfolio_weight,
        }
    }
}

fn return_view(view: engine::model::ReturnView) -> PerformanceReturnView {
    PerformanceReturnView {
        period: view.period,
        annualized: view.annualized,
        series: view
            .series
            .into_iter()
            .map(|p| ReturnData {
                date: p.date,
                value: p.value,
            })
            .collect(),
        unavailable_reason_code: view
            .unavailable_reason
            .as_ref()
            .map(|note| note.code().to_string()),
        unavailable_reason: view.unavailable_reason.map(|note| note.to_string()),
    }
}

fn quality(status: engine::model::QualityStatus) -> DataQualityStatus {
    match status {
        engine::model::QualityStatus::Ok => DataQualityStatus::Ok,
        engine::model::QualityStatus::Partial => DataQualityStatus::Partial,
        engine::model::QualityStatus::NoData => DataQualityStatus::NoData,
        engine::model::QualityStatus::NotApplicable => DataQualityStatus::NotApplicable,
    }
}

/// The kernel's typed notes as the text the frontend shows.
fn notes(notes: Vec<engine::model::QualityNote>) -> Vec<String> {
    notes.iter().map(ToString::to_string).collect()
}

/// Whether a quote currency is the base currency: a minor unit such as GBp
/// counts as its major one, and a base saved in lowercase by older versions
/// still matches.
fn same_currency(quote: &str, base: &str) -> bool {
    normalize_currency_code(quote.trim()).eq_ignore_ascii_case(normalize_currency_code(base.trim()))
}

fn ratio_note(note: engine::model::RatioNote) -> RiskRatioNote {
    match note {
        engine::model::RatioNote::UnderAYear => RiskRatioNote::UnderAYear,
        engine::model::RatioNote::IncompleteHistory => RiskRatioNote::IncompleteHistory,
        engine::model::RatioNote::NoDrawdown => RiskRatioNote::NoDrawdown,
        engine::model::RatioNote::NoVolatility => RiskRatioNote::NoVolatility,
        engine::model::RatioNote::NoLosses => RiskRatioNote::NoLosses,
        engine::model::RatioNote::TotalLoss => RiskRatioNote::TotalLoss,
        engine::model::RatioNote::OtherCurrency => RiskRatioNote::OtherCurrency,
        engine::model::RatioNote::NoneBelowRiskFree => RiskRatioNote::NoneBelowRiskFree,
    }
}

fn basis(status: engine::model::BasisStatus) -> BasisStatus {
    match status {
        engine::model::BasisStatus::Complete => BasisStatus::Complete,
        engine::model::BasisStatus::PartialUnknown => BasisStatus::PartialUnknown,
        engine::model::BasisStatus::Unknown => BasisStatus::Unknown,
        engine::model::BasisStatus::NotApplicable => BasisStatus::NotApplicable,
    }
}

fn summary_basis(basis: engine::model::SummaryBasis) -> PerformanceSummaryBasis {
    match basis {
        engine::model::SummaryBasis::MarketValue => PerformanceSummaryBasis::MarketValue,
        engine::model::SummaryBasis::BookBasis => PerformanceSummaryBasis::BookBasis,
        engine::model::SummaryBasis::Mixed => PerformanceSummaryBasis::Mixed,
        engine::model::SummaryBasis::NotApplicable => PerformanceSummaryBasis::NotApplicable,
    }
}

fn summary_status(status: engine::model::SummaryStatus) -> PerformanceSummaryStatus {
    match status {
        engine::model::SummaryStatus::Complete => PerformanceSummaryStatus::Complete,
        engine::model::SummaryStatus::Unavailable => PerformanceSummaryStatus::Unavailable,
    }
}

fn amounts(amounts: engine::model::Amounts) -> PerformanceAmounts {
    PerformanceAmounts {
        start_date: amounts.start_date,
        start_value: amounts.start_value,
        money_in: amounts.money_in,
        money_out: amounts.money_out,
        gain: amounts.gain,
        end_value: amounts.end_value,
        capital: amounts.capital,
        flows: match amounts.flows {
            engine::model::FlowKnowledge::Confirmed => PerformanceFlowKnowledge::Confirmed,
            engine::model::FlowKnowledge::Inferred => PerformanceFlowKnowledge::Inferred,
            engine::model::FlowKnowledge::Missing => PerformanceFlowKnowledge::Missing,
        },
        parts: amounts
            .parts
            .into_iter()
            .map(|part| PerformanceAmountsPart {
                tracking: match part.tracking {
                    engine::model::TrackingMode::Holdings => TrackingMode::Holdings,
                    _ => TrackingMode::Transactions,
                },
                gain: part.gain,
                capital: part.capital,
            })
            .collect(),
    }
}

/// The kernel result in the API contract shape.
pub fn from_kernel(result: engine::model::PerformanceResult) -> PerformanceResult {
    PerformanceResult {
        scope: PerformanceScopeDescriptor {
            id: result.scope,
            currency: result.currency.as_str().to_string(),
        },
        period: PerformancePeriod {
            start_date: result.period_start,
            end_date: result.period_end,
        },
        returns: PerformanceReturns {
            twr: return_view(result.returns.twr),
            money_weighted: return_view(result.returns.money_weighted),
            return_on_cost: return_view(result.returns.return_on_cost),
        },
        attribution: PerformanceAttribution {
            contributions: result.attribution.contributions,
            distributions: result.attribution.distributions,
            income: result.attribution.income,
            realized_pnl: result.attribution.realized_pnl,
            unrealized_pnl_change: result.attribution.unrealized_pnl_change,
            fx_effect: result.attribution.fx_effect,
            fees: result.attribution.fees,
            taxes: result.attribution.taxes,
            residual: result.attribution.residual,
        },
        risk: PerformanceRisk {
            volatility: result.risk.volatility,
            max_drawdown: result.risk.max_drawdown,
            peak_date: result.risk.peak_date,
            trough_date: result.risk.trough_date,
            recovery_date: result.risk.recovery_date,
            drawdown_duration_days: result.risk.drawdown_duration_days,
            calmar_ratio: result.risk.calmar_ratio,
            sharpe_ratio: result.risk.sharpe_ratio,
            sortino_ratio: result.risk.sortino_ratio,
            risk_free_rate: result.risk.risk_free_rate,
            calmar_unavailable_reason: result.risk.calmar_unavailable_reason.map(ratio_note),
            sharpe_unavailable_reason: result.risk.sharpe_unavailable_reason.map(ratio_note),
            sortino_unavailable_reason: result.risk.sortino_unavailable_reason.map(ratio_note),
            period_count: result.risk.period_count,
        },
        data_quality: PerformanceDataQuality {
            status: quality(result.data_quality.status),
            warnings: notes(result.data_quality.warnings),
            not_applicable_reasons: notes(result.data_quality.not_applicable_reasons),
        },
        basis_status: basis(result.basis_status),
        summary: PerformanceSummary {
            amount: result.summary.amount,
            basis: summary_basis(result.summary.basis),
            quality: quality(result.summary.quality),
            amount_status: summary_status(result.summary.amount_status),
            basis_status: basis(result.summary.basis_status),
            reasons: notes(result.summary.reasons),
        },
        is_holdings_mode: result.is_holdings_mode,
        is_mixed_tracking_mode: result.is_mixed_tracking_mode,
        amounts: amounts(result.amounts),
        unclassified_transfers: result
            .unclassified_transfers
            .into_iter()
            .map(|transfer| PerformanceUnclassifiedTransfer {
                activity_id: transfer.activity.as_str().to_string(),
                account_id: transfer.account.as_str().to_string(),
                date: transfer.date,
                amount: transfer.amount,
                currency: transfer.currency.as_str().to_string(),
                outflow: transfer.outflow,
            })
            .collect(),
    }
}

#[async_trait]
impl PerformanceServiceTrait for PerformanceService {
    async fn calculate_symbol_performance_replayed(
        &self,
        symbol: &str,
        start_date: Option<NaiveDate>,
        end_date: Option<NaiveDate>,
        account_ids: &[String],
    ) -> Result<PerformanceResult> {
        // The prices and the scope's flows are independent reads.
        let cash_flows = async {
            if account_ids.is_empty() {
                return None;
            }
            // A scope that cannot be read has nothing to replay: the benchmark
            // keeps its price return and withholds its money-weighted view.
            match self
                .scope_cash_flows(account_ids.to_vec(), start_date, end_date)
                .await
            {
                Ok(cash) => cash,
                // The error text can carry account data: it stays out of the log.
                Err(_) => {
                    warn!("Benchmark '{}': deposits not replayed", symbol);
                    None
                }
            }
        };
        // Money put in on the scope's first day is invested from the close
        // before, so the replay takes that close too.
        let (window, cash) =
            futures::join!(self.symbol_window(symbol, start_date, end_date), cash_flows);
        let SymbolWindow {
            currency,
            earlier,
            points,
        } = match window? {
            Ok(window) => window,
            Err(unavailable) => return Ok(unavailable),
        };
        // The rate is a settings read, and the replay solves a rate at every
        // close, so it grows with the history: both run off the async
        // workers, like the scope's own measure.
        let service = self.clone();
        let symbol = symbol.to_string();
        blocking(move || {
            let risk_free = service.price_series_risk_free(&currency)?;
            Ok(from_kernel(match cash {
                Some(cash) => engine::measure_price_series_replayed(
                    &symbol, &currency, &points, earlier, &cash, risk_free,
                ),
                // Asked for a replay that cannot be made, including for a
                // scope that could not be resolved or holds no performance
                // account: say so, rather than show the price return as what
                // the scope's money would earn.
                None => {
                    engine::measure_price_series_unreplayed(&symbol, &currency, &points, risk_free)
                }
            }))
        })
        .await
    }

    async fn account_performance(
        &self,
        account: &Account,
        start: Option<NaiveDate>,
        end: Option<NaiveDate>,
        summary: Option<PerformanceSummaryProfile>,
    ) -> Result<PerformanceResult> {
        self.measure(
            MeasureTarget::Account {
                id: account.id.clone(),
                currency: Some(account.currency.clone()),
            },
            start,
            end,
            summary.unwrap_or_default(),
            summary.is_none(),
        )
        .await
    }

    async fn calculate_performance_history(
        &self,
        item_type: &str,
        item_id: &str,
        start_date: Option<NaiveDate>,
        end_date: Option<NaiveDate>,
        _tracking_mode: Option<TrackingMode>,
        _account_type: Option<&str>,
    ) -> Result<PerformanceResult> {
        match item_type {
            "account" => {
                self.measure(
                    MeasureTarget::Account {
                        id: item_id.to_string(),
                        currency: None,
                    },
                    start_date,
                    end_date,
                    PerformanceSummaryProfile::Full,
                    true,
                )
                .await
            }
            "symbol" => self.symbol_performance(item_id, start_date, end_date).await,
            _ => Err(Error::Validation(ValidationError::InvalidInput(
                "Invalid item type".to_string(),
            ))),
        }
    }

    async fn calculate_performance_history_for_accounts(
        &self,
        scope_id: &str,
        account_ids: &[String],
        _base_currency: &str,
        _account_tracking_modes: &HashMap<String, TrackingMode>,
        _account_types: &HashMap<String, String>,
        start_date: Option<NaiveDate>,
        end_date: Option<NaiveDate>,
    ) -> Result<PerformanceResult> {
        if account_ids.is_empty() {
            return Ok(unavailable_performance_metrics(
                scope_id,
                self.base_currency(),
                start_date,
                end_date,
                "Performance unavailable: no accounts selected.",
            ));
        }
        self.measure(
            MeasureTarget::Scope {
                id: scope_id.to_string(),
                accounts: account_ids.to_vec(),
            },
            start_date,
            end_date,
            PerformanceSummaryProfile::Full,
            true,
        )
        .await
    }

    async fn calculate_performance_summary(
        &self,
        item_type: &str,
        item_id: &str,
        start_date: Option<NaiveDate>,
        end_date: Option<NaiveDate>,
        tracking_mode: Option<TrackingMode>,
        account_type: Option<&str>,
        profile: PerformanceSummaryProfile,
    ) -> Result<PerformanceResult> {
        match item_type {
            "account" => {
                self.measure(
                    MeasureTarget::Account {
                        id: item_id.to_string(),
                        currency: None,
                    },
                    start_date,
                    end_date,
                    profile,
                    false,
                )
                .await
            }
            _ => {
                self.calculate_performance_history(
                    item_type,
                    item_id,
                    start_date,
                    end_date,
                    tracking_mode,
                    account_type,
                )
                .await
            }
        }
    }

    async fn calculate_performance_summary_for_accounts(
        &self,
        scope_id: &str,
        account_ids: &[String],
        _base_currency: &str,
        _account_tracking_modes: &HashMap<String, TrackingMode>,
        _account_types: &HashMap<String, String>,
        start_date: Option<NaiveDate>,
        end_date: Option<NaiveDate>,
        profile: PerformanceSummaryProfile,
    ) -> Result<PerformanceResult> {
        if account_ids.is_empty() {
            return Ok(unavailable_performance_metrics(
                scope_id,
                self.base_currency(),
                start_date,
                end_date,
                "Performance unavailable: no accounts selected.",
            ));
        }
        self.measure(
            MeasureTarget::Scope {
                id: scope_id.to_string(),
                accounts: account_ids.to_vec(),
            },
            start_date,
            end_date,
            profile,
            false,
        )
        .await
    }

    async fn calculate_performance_summaries_for_base_scopes(
        &self,
        scopes: &[(String, Vec<String>)],
        start_date: Option<NaiveDate>,
        end_date: Option<NaiveDate>,
        profile: PerformanceSummaryProfile,
    ) -> Result<Option<HashMap<String, Result<PerformanceResult>>>> {
        if scopes.len() <= 1 {
            return Ok(None);
        }
        Self::validate_window(start_date, end_date)?;
        let union_accounts = unique_account_ids(
            scopes
                .iter()
                .flat_map(|(_, account_ids)| account_ids.iter().cloned()),
        );
        if union_accounts.is_empty() {
            return Ok(None);
        }

        let timezone = self.timezone();
        let settings = ReadSettings {
            account_currency: None,
            base_currency: self.base_currency(),
            as_of: user_today(parse_user_timezone_or_default(&timezone)),
            timezone,
            risk_free_rate: None,
        };
        let kernel_profile = match profile {
            PerformanceSummaryProfile::Full => engine::MeasureProfile::Full,
            PerformanceSummaryProfile::Summary => engine::MeasureProfile::Summary,
            PerformanceSummaryProfile::Dashboard => engine::MeasureProfile::Dashboard,
        };
        let window = engine::Window {
            start: start_date,
            end: end_date,
        };
        let scopes = scopes.to_vec();
        let service = self.clone();
        let handle = tokio::runtime::Handle::current();
        blocking(move || {
            let mut settings = settings;
            if profile == PerformanceSummaryProfile::Full {
                settings.risk_free_rate = service.risk_free_rate()?;
            }
            handle.block_on(async {
                let Ok(measured) = service
                    .with_measure_inputs(&union_accounts, &settings, kernel_profile, |inputs| {
                        let scope_inputs: Vec<(String, Vec<AccountId>)> = scopes
                            .iter()
                            .map(|(key, account_ids)| {
                                (
                                    key.clone(),
                                    account_ids.iter().map(AccountId::new).collect(),
                                )
                            })
                            .collect();
                        let out = engine::measure_scopes(
                            inputs,
                            &scope_inputs,
                            window,
                            kernel_profile,
                            false,
                        )
                        .into_iter()
                        .map(|(key, result)| (key, result.map(from_kernel).map_err(Error::from)))
                        .collect();
                        Ok(out)
                    })
                    .await
                else {
                    // Fall back to per-scope loading so a failing account does
                    // not take down unrelated scopes in the same batch.
                    return Ok(None);
                };
                Ok(Some(measured))
            })
        })
        .await
    }

    fn calculate_accounts_simple_performance(
        &self,
        account_ids: &[String],
    ) -> Result<Vec<SimplePerformanceMetrics>> {
        if account_ids.is_empty() {
            return Ok(Vec::new());
        }
        let latest: HashMap<String, DailyAccountValuation> = self
            .valuations
            .get_latest_valuations(account_ids)?
            .into_iter()
            .map(|row| (row.account_id.clone(), row))
            .collect();
        let mut previous_dates: HashMap<NaiveDate, Vec<String>> = HashMap::new();
        for account_id in account_ids {
            if let Some(row) = latest.get(account_id) {
                previous_dates
                    .entry(row.valuation_date - Duration::days(1))
                    .or_default()
                    .push(account_id.clone());
            }
        }
        let mut previous: HashMap<String, DailyAccountValuation> = HashMap::new();
        for (date, ids) in previous_dates {
            match self.valuations.get_valuations_on_date(&ids, date) {
                Ok(rows) => previous.extend(rows.into_iter().map(|r| (r.account_id.clone(), r))),
                Err(error) => warn!(
                    "Failed to fetch valuation data for date {}: {}",
                    date, error
                ),
            }
        }
        let total_base: Decimal = account_ids
            .iter()
            .filter_map(|id| latest.get(id))
            .map(|row| row.total_value_base)
            .sum();
        let requested: HashSet<&str> = account_ids.iter().map(String::as_str).collect();
        let mut results = Vec::with_capacity(requested.len());
        for account_id in account_ids {
            match latest.get(account_id) {
                Some(current) => results.push(Self::calculate_simple_performance(
                    current,
                    previous.get(account_id),
                    Some(total_base),
                )),
                None => debug!(
                    "No DailyAccountValuation found for account '{}' when fetching latest",
                    account_id
                ),
            }
        }
        Ok(results)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_return_view_keeps_its_reason_as_text_and_code() {
        let view = return_view(engine::model::ReturnView {
            unavailable_reason: Some(engine::model::QualityNote::MixedTwrNotApplicable),
            ..engine::model::ReturnView::default()
        });
        assert_eq!(
            view.unavailable_reason_code.as_deref(),
            Some("MIXED_TWR_NOT_APPLICABLE")
        );
        assert_eq!(
            view.unavailable_reason.as_deref(),
            Some("TWR unavailable for mixed transaction and holdings scopes.")
        );
    }

    #[test]
    fn a_benchmark_in_the_base_currency_or_its_minor_unit_uses_the_rate() {
        for (quote, base) in [
            ("USD", "USD"),
            // A base saved in lowercase by an older version.
            ("USD", "usd"),
            ("GBp", "GBP"),
            ("GBX", "GBP"),
            ("ZAc", "ZAR"),
        ] {
            assert!(same_currency(quote, base), "{quote} in {base}");
        }
        for (quote, base) in [("USD", "CAD"), ("GBp", "USD"), ("EUR", "GBP")] {
            assert!(!same_currency(quote, base), "{quote} in {base}");
        }
    }
}
