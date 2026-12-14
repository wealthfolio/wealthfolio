//! `WealthfolioCore`: the object Swift holds. Each method does what the
//! matching desktop command in `apps/tauri/src/commands/` does (named on each
//! method), against the same core services, and returns typed records.
//!
//! Async methods run on the bridge's own Tokio runtime, whatever executor
//! awaits them; the core's history-sized reads already move to blocking
//! workers inside their services.

use std::collections::HashMap;
use std::future::Future;
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};

use chrono::NaiveDate;
use wealthfolio_core::{
    accounts::{
        account_supports_portfolio_scope, AccountPurpose, AccountServiceTrait, AccountUpdate,
        NewAccount,
    },
    activities::{
        ActivityServiceTrait, ActivityStatus, ActivityUpdate, NewActivity, Sort, ACTIVITY_TYPE_BUY,
        ACTIVITY_TYPE_SELL,
    },
    performance::{
        calculate_performance_summary_batch_for_accounts, empty_performance_metrics,
        performance_account_ids_from_map, performance_account_tracking_modes_from_map,
        performance_account_types_from_map, performance_summary_scope_key,
        sync_performance_summary_quality, unique_account_ids, DataQualityStatus, PerformanceResult,
        PerformanceServiceTrait, PerformanceSummaryBatchScope, PerformanceSummaryProfile,
    },
    portfolio::coordinator::{PortfolioJobRequest, RetryPolicy},
    portfolio::holdings::HoldingsServiceTrait,
    portfolio::net_worth::{BreakdownItem, NetWorthServiceTrait},
    portfolio::valuation::{CurrentAccountValuationService, ValuationServiceTrait},
    portfolios::{AccountScope, PortfolioServiceTrait, ResolvedAccountScope},
    quotes::MarketSyncMode,
    secrets::SecretStore,
    settings::{SettingsServiceTrait, SettingsUpdate},
    utils::time_utils::{
        local_date_range_utc_bounds, move_activity_to_day, parse_user_timezone_or_default,
        user_today,
    },
};
use wealthfolio_storage_sqlite::db::{DatabaseOwner, WriteHandle, WriterTask};

use crate::context::{self, CoreContext};
use crate::error::{BridgeError, BridgeResult};
use crate::events::{self, CoreEventListener, ListenerObserver, ListenerSlot};
use crate::presentation;
use crate::types::*;

#[derive(Debug, Clone, uniffi::Record)]
pub struct CoreConfig {
    /// The app's data folder, laid out as the desktop app's: `profiles.json`,
    /// the pre-profile `app.db` and `profiles/<id>/`.
    pub data_dir: String,
    /// The app's bundle identifier. Picks the keychain namespace as the
    /// desktop app does: only `com.teymz.wealthfolio` uses the shipped names.
    pub app_identifier: String,
    /// The profile to open; `None` opens the only profile when there is one.
    #[uniffi(default = None)]
    pub profile_id: Option<String>,
    /// The password or recovery code of a locked profile.
    #[uniffi(default = None)]
    pub password: Option<String>,
    /// `data_dir` is a copy: the default profile opens `<data_dir>/app.db`,
    /// not the absolute path `profiles.json` stores (debug runs on a copy).
    #[uniffi(default = false)]
    pub folder_database: bool,
    /// When false the core never syncs quotes or enriches assets over the
    /// network and calculates with saved prices only (previews, tests).
    #[uniffi(default = true)]
    pub market_data_enabled: bool,
}

/// How long the app waits for the database to close before it exits anyway,
/// as desktop's `EXIT_WAIT`.
const EXIT_WAIT: Duration = Duration::from_secs(5);
const RELEASE_POLL: Duration = Duration::from_millis(20);

#[derive(uniffi::Object)]
pub struct WealthfolioCore {
    runtime: Mutex<Option<tokio::runtime::Runtime>>,
    pub(crate) handle: tokio::runtime::Handle,
    /// The open services; `None` once the core was released for exit.
    context: RwLock<Option<Arc<CoreContext>>>,
    listener: Arc<ListenerSlot>,
    market_data_enabled: bool,
    writer: WriteHandle,
    writer_task: Mutex<Option<WriterTask>>,
    /// Every pooled connection holds a clone until its SQLite handle closes.
    pub(crate) owner: Arc<DatabaseOwner>,
    /// Holds the installation lock for as long as the core is open.
    _profiles: Arc<wealthfolio_core::profiles::ProfileRegistry>,
}

impl Drop for WealthfolioCore {
    fn drop(&mut self) {
        // Safe from any thread, including one inside another runtime.
        if let Some(runtime) = self.runtime.lock().ok().and_then(|mut slot| slot.take()) {
            runtime.shutdown_background();
        }
    }
}

fn parse_date(value: Option<&str>, label: &str) -> BridgeResult<Option<NaiveDate>> {
    value
        .map(|text| {
            NaiveDate::parse_from_str(text, "%Y-%m-%d")
                .map_err(|_| BridgeError::validation(format!("Invalid {label} '{text}'")))
        })
        .transpose()
}

fn parse_bare_date(text: &str) -> Option<NaiveDate> {
    NaiveDate::parse_from_str(text.trim(), "%Y-%m-%d").ok()
}

/// A trade's total is calculated unless the user gives one.
fn is_trade(activity_type: &str) -> bool {
    matches!(activity_type, ACTIVITY_TYPE_BUY | ACTIVITY_TYPE_SELL)
}

/// The core update an edit form's input stands for (see `ActivityInput`).
fn activity_update(activity_id: String, input: ActivityInput) -> ActivityUpdate {
    let amount = if is_trade(&input.activity_type) {
        Some(input.amount)
    } else {
        input.amount.map(Some)
    };
    ActivityUpdate {
        unlink_transfer_pair_id: None,
        split_review: None,
        id: activity_id,
        account_id: input.account_id,
        asset: input.asset.map(Into::into),
        activity_type: input.activity_type,
        subtype: input.subtype,
        activity_date: input.activity_date,
        quantity: input.quantity.map(Some),
        unit_price: input.unit_price.map(Some),
        currency: input.currency,
        fee: Some(input.fee),
        tax: input.tax.map(Some),
        amount,
        status: None,
        needs_review: None,
        notes: Some(input.notes),
        fx_rate: input.fx_rate.map(Some),
        metadata: None,
    }
}

/// The start the web's interval selector gives the ALL period.
const ALL_TIME_START: NaiveDate = match NaiveDate::from_ymd_opt(1970, 1, 1) {
    Some(date) => date,
    None => NaiveDate::MIN,
};

fn parse_range(range: &DateRange) -> BridgeResult<(Option<NaiveDate>, Option<NaiveDate>)> {
    Ok((
        parse_date(range.start_date.as_deref(), "start date")?,
        parse_date(range.end_date.as_deref(), "end date")?,
    ))
}

fn settings_record(settings: wealthfolio_core::settings::Settings) -> AppSettings {
    AppSettings {
        base_currency: settings.base_currency,
        timezone: settings.timezone,
        theme: settings.theme,
        language: settings.language,
        formatting_region: settings.formatting_region,
        onboarding_completed: settings.onboarding_completed,
        default_return_metric: settings.default_return_metric,
    }
}

/// `resolve_holdings_scope` in the desktop portfolio commands.
fn resolve_holdings_scope(
    context: &CoreContext,
    scope: &AccountScope,
) -> BridgeResult<ResolvedAccountScope> {
    Ok(context
        .portfolio_service
        .resolve_account_scope_for_purpose(
            scope,
            &context.base_currency(),
            AccountPurpose::Holdings,
        )?)
}

/// The performance branch of `calculate_performance_summary` /
/// `calculate_performance_history` for an account scope.
async fn scope_performance(
    context: &CoreContext,
    scope: AccountScope,
    start: Option<NaiveDate>,
    end: Option<NaiveDate>,
    with_series: bool,
) -> BridgeResult<PerformanceResult> {
    let resolved = context
        .portfolio_service
        .resolve_account_scope(&scope, &context.base_currency())?;
    let accounts_by_id: HashMap<_, _> = context
        .account_service
        .get_accounts_by_ids(&resolved.account_ids)?
        .into_iter()
        .map(|account| (account.id.clone(), account))
        .collect();
    let account_ids = performance_account_ids_from_map(&accounts_by_id, &resolved.account_ids);
    if account_ids.is_empty() {
        let mut result = empty_performance_metrics(
            &resolved.scope_id,
            resolved.base_currency.clone(),
            start,
            end,
        );
        if !resolved.account_ids.is_empty() {
            result.data_quality.warnings.push(
                "Requested accounts were excluded because they are archived or not eligible for performance."
                    .to_string(),
            );
            sync_performance_summary_quality(&mut result);
        }
        return Ok(result);
    }
    let tracking_modes = performance_account_tracking_modes_from_map(&accounts_by_id, &account_ids);
    let account_types = performance_account_types_from_map(&accounts_by_id, &account_ids);
    let mut result = if with_series {
        context
            .performance_service
            .calculate_performance_history_for_accounts(
                &resolved.scope_id,
                &account_ids,
                &resolved.base_currency,
                &tracking_modes,
                &account_types,
                start,
                end,
            )
            .await?
    } else {
        context
            .performance_service
            .calculate_performance_summary_for_accounts(
                &resolved.scope_id,
                &account_ids,
                &resolved.base_currency,
                &tracking_modes,
                &account_types,
                start,
                end,
                PerformanceSummaryProfile::Dashboard,
            )
            .await?
    };
    if account_ids.len() != resolved.account_ids.len() {
        result.data_quality.warnings.push(
            "Some requested accounts were excluded because they are archived or not eligible for performance."
                .to_string(),
        );
        result.data_quality.status = DataQualityStatus::Partial;
        sync_performance_summary_quality(&mut result);
    }
    Ok(result)
}

fn chosen_method(context: &CoreContext) -> BridgeResult<ReturnMethod> {
    let settings = context.settings_service.get_settings()?;
    Ok(presentation::chosen_method(&settings.default_return_metric))
}

fn job_summary(
    report: &wealthfolio_core::portfolio::coordinator::PortfolioJobReport,
) -> PortfolioJobSummary {
    PortfolioJobSummary {
        updated_account_ids: report.account_ids.clone(),
        failed_account_ids: report
            .failures
            .iter()
            .filter(|failure| !failure.account_id.is_empty())
            .map(|failure| failure.account_id.clone())
            .collect(),
        market_sync_failed: matches!(report.market_sync, Some(Err(_))),
    }
}

impl WealthfolioCore {
    /// Opens the core with a given secret store. The exported constructor uses
    /// the platform keychain; tests pass an in-memory store.
    pub(crate) fn open_with_secret_store(
        config: CoreConfig,
        secret_store: Arc<dyn SecretStore>,
    ) -> BridgeResult<Arc<Self>> {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .thread_name("wealthfolio-core")
            .build()
            .map_err(BridgeError::setup)?;
        let handle = runtime.handle().clone();
        let profile = crate::profiles::open(
            &config.data_dir,
            secret_store,
            config.profile_id.as_deref(),
            config.password.as_deref(),
            config.folder_database,
        )?;
        let opened = runtime
            .block_on(context::open(&profile.paths, profile.secret_store))
            .map_err(BridgeError::setup)?;
        let listener = Arc::new(ListenerSlot::default());
        runtime.spawn(events::run_event_worker(
            opened.events,
            opened.context.clone(),
            listener.clone(),
            config.market_data_enabled,
        ));
        Ok(Arc::new(Self {
            runtime: Mutex::new(Some(runtime)),
            handle,
            context: RwLock::new(Some(opened.context)),
            listener,
            market_data_enabled: config.market_data_enabled,
            writer: opened.writer,
            writer_task: Mutex::new(Some(opened.writer_task)),
            owner: opened.owner,
            _profiles: profile.registry,
        }))
    }

    /// The open services, or `Cancelled` once the core was released for exit.
    pub(crate) fn context(&self) -> BridgeResult<Arc<CoreContext>> {
        self.context
            .read()
            .ok()
            .and_then(|slot| slot.clone())
            .ok_or(BridgeError::Cancelled)
    }

    /// Runs `job` on the core's runtime and awaits it from any executor.
    async fn run<T, F, Fut>(&self, job: F) -> BridgeResult<T>
    where
        T: Send + 'static,
        F: FnOnce(Arc<CoreContext>) -> Fut,
        Fut: Future<Output = BridgeResult<T>> + Send + 'static,
    {
        let context = self.context()?;
        self.handle.spawn(job(context)).await?
    }

    pub(crate) fn portfolio_jobs(&self, context: Arc<CoreContext>) -> PortfolioJobs {
        PortfolioJobs {
            handle: self.handle.clone(),
            context,
            listener: self.listener.clone(),
            market_data_enabled: self.market_data_enabled,
        }
    }

    /// A base currency or timezone change recalculates everything from the
    /// start, as desktop's `emit_portfolio_trigger_recalculate` does: stored
    /// valuations were computed under the old setting.
    fn spawn_recalculation(&self, market_sync: MarketSyncMode) {
        // A released core has nothing left to recalculate.
        if let Ok(context) = self.context() {
            self.portfolio_jobs(context).spawn(PortfolioJobRequest {
                account_ids: None,
                market_sync,
                force_full: true,
            });
        }
    }
}

/// Starts background portfolio jobs for this core, reporting progress to the
/// Swift listener. The add-on host commands start theirs through it too.
#[derive(Clone)]
pub(crate) struct PortfolioJobs {
    handle: tokio::runtime::Handle,
    context: Arc<CoreContext>,
    listener: Arc<ListenerSlot>,
    pub(crate) market_data_enabled: bool,
}

impl PortfolioJobs {
    /// Runs `request` in the background; with market data disabled it
    /// calculates without syncing quotes.
    pub(crate) fn spawn(&self, mut request: PortfolioJobRequest) {
        if !self.market_data_enabled {
            request.market_sync = MarketSyncMode::None;
        }
        let context = self.context.clone();
        let observer = ListenerObserver::new(self.listener.clone(), &context);
        self.handle.spawn(async move {
            if let Err(error) = context
                .portfolio_coordinator
                .run_job_with_retry(request, &observer, RetryPolicy::default())
                .await
            {
                log::error!("Portfolio recalculation failed: {}", error);
            }
        });
    }
}

#[uniffi::export(async_runtime = "tokio")]
impl WealthfolioCore {
    /// Opens (creating and migrating) the database in `config.data_dir` and
    /// builds the services. Blocking: call it off the main thread.
    #[uniffi::constructor]
    pub fn open(config: CoreConfig) -> BridgeResult<Arc<Self>> {
        let store = crate::secrets::platform_secret_store(&config.app_identifier);
        Self::open_with_secret_store(config, store)
    }

    /// Receives sync and recalculation progress; `None` stops it.
    pub fn set_event_listener(&self, listener: Option<Arc<dyn CoreEventListener>>) {
        self.listener.set(listener);
    }

    /// Closes the database before the app exits, as desktop's
    /// `release_for_exit` does (#1890): a pool still open when the process
    /// exits races SQLCipher's exit-time cleanup and can crash it. Stops the
    /// writer, ends background work and waits until every pooled connection
    /// is closed, for at most `EXIT_WAIT`; later calls fail with `Cancelled`.
    ///
    /// Blocking: call it on the app's termination notification, never from
    /// inside the core's runtime. The waits use plain channels and sleeps so
    /// busy runtime workers cannot stall them.
    pub fn release_for_exit(&self) {
        let deadline = Instant::now() + EXIT_WAIT;
        let remaining = || deadline.saturating_duration_since(Instant::now());
        drop(self.context.write().ok().and_then(|mut slot| slot.take()));
        let Some(runtime) = self.runtime.lock().ok().and_then(|mut slot| slot.take()) else {
            return;
        };

        let task = self
            .writer_task
            .lock()
            .ok()
            .and_then(|mut slot| slot.take());
        let writer = self.writer.clone();
        let (stopped, wait) = std::sync::mpsc::sync_channel(1);
        runtime.spawn(async move {
            writer.shutdown().await;
            if let Some(task) = task {
                task.join().await;
            }
            let _ = stopped.send(());
        });
        if wait.recv_timeout(remaining()).is_err() {
            log::warn!("The database writer did not stop before exit");
        }

        // Drops every task and the services it holds; waits for blocking
        // engine work until the deadline.
        runtime.shutdown_timeout(remaining());
        while Arc::strong_count(&self.owner) > 1 && !remaining().is_zero() {
            std::thread::sleep(RELEASE_POLL);
        }
        if Arc::strong_count(&self.owner) > 1 {
            log::warn!("Exiting before every database connection was closed");
        }
    }

    // ── Settings (`commands/settings.rs`) ───────────────────────────────────

    pub async fn get_settings(&self) -> BridgeResult<AppSettings> {
        self.run(
            |context| async move { Ok(settings_record(context.settings_service.get_settings()?)) },
        )
        .await
    }

    /// `update_settings`: saves, updates the live base currency and timezone,
    /// and recalculates when either changed.
    pub async fn update_settings(&self, patch: SettingsPatch) -> BridgeResult<AppSettings> {
        let (settings, recalculation) = self
            .run(|context| async move {
                let previous_base = context.base_currency();
                let previous_timezone = context.timezone();
                let update = SettingsUpdate {
                    theme_id: None,
                    gain_colors: None,
                    theme: patch.theme,
                    font: None,
                    text_size: None,
                    language: patch.language,
                    formatting_region: patch.formatting_region,
                    currency_formatting_regions: None,
                    base_currency: patch.base_currency,
                    timezone: patch.timezone,
                    onboarding_completed: patch.onboarding_completed,
                    auto_update_check_enabled: None,
                    menu_bar_visible: None,
                    sync_enabled: None,
                    default_return_metric: patch.default_return_metric,
                    insights_overview_layout: None,
                };
                context.settings_service.update_settings(&update).await?;
                let settings = context.settings_service.get_settings()?;
                let base_changed = settings.base_currency != previous_base;
                let timezone_changed = settings.timezone != previous_timezone;
                if base_changed {
                    context.set_base_currency(settings.base_currency.clone());
                }
                if timezone_changed {
                    context.set_timezone(settings.timezone.clone());
                }
                Ok((
                    settings_record(settings),
                    context::recalculation_for_settings_change(base_changed, timezone_changed),
                ))
            })
            .await?;
        if let Some(market_sync) = recalculation {
            self.spawn_recalculation(market_sync);
        }
        Ok(settings)
    }

    /// The dates a chart period covers, ending today in the settings timezone.
    pub fn period_range(&self, period: ChartPeriod) -> DateRange {
        // A released core falls back to the default timezone.
        let timezone = self
            .context()
            .map(|context| context.timezone())
            .unwrap_or_default();
        let today = user_today(parse_user_timezone_or_default(&timezone));
        presentation::period_range(period, today)
    }

    // ── Accounts (`commands/account.rs`) ────────────────────────────────────

    pub async fn list_accounts(&self, include_archived: bool) -> BridgeResult<Vec<AccountRecord>> {
        self.run(move |context| async move {
            let accounts = if include_archived {
                context.account_service.get_all_accounts()?
            } else {
                context.account_service.get_non_archived_accounts()?
            };
            Ok(accounts.into_iter().map(AccountRecord::from).collect())
        })
        .await
    }

    pub async fn get_account(&self, account_id: String) -> BridgeResult<AccountRecord> {
        self.run(move |context| async move {
            Ok(context.account_service.get_account(&account_id)?.into())
        })
        .await
    }

    pub async fn create_account(&self, input: AccountInput) -> BridgeResult<AccountRecord> {
        self.run(move |context| async move {
            let account = NewAccount {
                id: None,
                name: input.name,
                account_type: input.account_type,
                group: input.group.filter(|group| !group.trim().is_empty()),
                currency: input.currency,
                is_default: input.is_default,
                is_active: input.is_active,
                platform_id: None,
                account_number: input.account_number,
                meta: None,
                provider: None,
                provider_account_id: None,
                is_archived: input.is_archived,
                tracking_mode: input.tracking_mode,
            };
            Ok(context
                .account_service
                .create_account(account)
                .await?
                .into())
        })
        .await
    }

    /// Edits the form's fields and keeps everything else (broker link,
    /// metadata) as stored. The currency is not changed.
    pub async fn update_account(
        &self,
        account_id: String,
        input: AccountInput,
    ) -> BridgeResult<AccountRecord> {
        self.run(move |context| async move {
            let existing = context.account_service.get_account(&account_id)?;
            let update = AccountUpdate {
                id: Some(account_id),
                name: input.name,
                account_type: input.account_type,
                group: Some(input.group.filter(|group| !group.trim().is_empty())),
                is_default: input.is_default,
                is_active: input.is_active,
                platform_id: existing.platform_id,
                account_number: input.account_number,
                meta: existing.meta,
                provider: existing.provider,
                provider_account_id: existing.provider_account_id,
                is_archived: Some(input.is_archived),
                tracking_mode: Some(input.tracking_mode),
                clear_pending_review: false,
            };
            Ok(context.account_service.update_account(update).await?.into())
        })
        .await
    }

    pub async fn delete_account(&self, account_id: String) -> BridgeResult<()> {
        self.run(move |context| async move {
            Ok(context.account_service.delete_account(&account_id).await?)
        })
        .await
    }

    // ── Portfolio (`commands/portfolio.rs`) ─────────────────────────────────

    /// `get_current_valuation` with `includeAccounts`.
    pub async fn get_current_valuation(
        &self,
        scope: PortfolioScope,
    ) -> BridgeResult<CurrentValuation> {
        self.run(move |context| async move {
            let base_currency = context.base_currency();
            let cutoff = user_today(parse_user_timezone_or_default(&context.timezone()));
            let filter: AccountScope = scope.into();
            let resolved = context
                .portfolio_service
                .resolve_account_scope(&filter, &base_currency)?;
            let account_ids = match &filter {
                AccountScope::Account { account_id } => vec![account_id.clone()],
                AccountScope::Accounts { account_ids } => unique_account_ids(account_ids.clone()),
                AccountScope::Portfolio { portfolio_id } => {
                    context
                        .portfolio_service
                        .get_portfolio(portfolio_id)?
                        .account_ids
                }
                AccountScope::All => resolved.account_ids.clone(),
            };
            let service = CurrentAccountValuationService::new(
                context.account_service.as_ref(),
                context.snapshot_service.as_ref(),
                context.asset_service.as_ref(),
                context.quote_service.clone(),
                context.fx_service.as_ref(),
            );
            let response = service
                .get_current_valuation_for_scope(
                    &resolved.scope_id,
                    &account_ids,
                    &base_currency,
                    cutoff,
                    true,
                )
                .await?;
            let summary = response.summary;
            Ok(CurrentValuation {
                base_currency: summary.base_currency,
                total_value: summary.total_value_base,
                cash_balance: summary.cash_balance_base,
                investment_market_value: summary.investment_market_value_base,
                holdings_count: u32::try_from(summary.holdings_count).unwrap_or(u32::MAX),
                account_count: u32::try_from(summary.account_count).unwrap_or(u32::MAX),
                value_status: summary.value_status,
                source_data_as_of: summary.source_data_as_of.map(|at| at.to_rfc3339()),
                accounts: response
                    .accounts
                    .into_iter()
                    .map(|account| CurrentAccountValue {
                        account_id: account.account_id,
                        account_currency: account.account_currency,
                        total_value: account.total_value,
                        total_value_base: account.total_value_base,
                        fx_rate_to_base: account.fx_rate_to_base,
                        value_status: account.value_status,
                    })
                    .collect(),
            })
        })
        .await
    }

    /// `get_historical_valuations` with a filter, in the base currency.
    pub async fn get_valuation_history(
        &self,
        scope: PortfolioScope,
        range: DateRange,
    ) -> BridgeResult<Vec<ValuationPoint>> {
        self.run(move |context| async move {
            let (start, end) = parse_range(&range)?;
            let resolved = resolve_holdings_scope(&context, &scope.into())?;
            let rows = match resolved.account_ids.as_slice() {
                [] => Vec::new(),
                [account_id] => context
                    .valuation_service
                    .get_historical_valuations(account_id, start, end)?,
                account_ids => {
                    context
                        .valuation_service
                        .get_historical_valuation_totals_for_accounts(
                            &resolved.scope_id,
                            account_ids,
                            &resolved.base_currency,
                            start,
                            end,
                        )
                        .await?
                }
            };
            Ok(rows
                .into_iter()
                .map(|row| ValuationPoint {
                    date: row.valuation_date.to_string(),
                    total_value: row.total_value_base,
                    net_contribution: row.net_contribution_base,
                    cost_basis: row.cost_basis_base,
                    cash_balance: row.cash_balance_base,
                    investment_market_value: row.investment_market_value_base,
                    value_status: row.value_status,
                })
                .collect())
        })
        .await
    }

    // ── Net worth (`commands/alternative_assets.rs`) ───────────────────────

    /// `get_net_worth` as of today in the settings timezone.
    pub async fn get_net_worth(&self) -> BridgeResult<NetWorthSummary> {
        self.run(move |context| async move {
            let today = user_today(parse_user_timezone_or_default(&context.timezone()));
            let response = context.net_worth_service.get_net_worth(today).await?;
            let lines = |items: Vec<BreakdownItem>| {
                items
                    .into_iter()
                    .map(|item| NetWorthLine {
                        category: item.category,
                        name: item.name,
                        value: item.value,
                    })
                    .collect()
            };
            Ok(NetWorthSummary {
                date: response.date.to_string(),
                currency: response.currency,
                net_worth: response.net_worth,
                total_assets: response.assets.total,
                total_liabilities: response.liabilities.total,
                assets: lines(response.assets.breakdown),
                liabilities: lines(response.liabilities.breakdown),
                value_status: response.value_status,
                stale_asset_count: u32::try_from(response.stale_assets.len()).unwrap_or(u32::MAX),
            })
        })
        .await
    }

    /// `get_net_worth_history` over a range, with the period's change. A range
    /// without a start is all time, which the web asks for from 1970-01-01.
    pub async fn get_net_worth_history(&self, range: DateRange) -> BridgeResult<NetWorthHistory> {
        self.run(move |context| async move {
            let (start, end) = parse_range(&range)?;
            let end = match end {
                Some(end) => end,
                None => user_today(parse_user_timezone_or_default(&context.timezone())),
            };
            let start = start.unwrap_or(ALL_TIME_START);
            let history = context
                .net_worth_service
                .get_net_worth_history(start, end)
                .await?;
            let series: Vec<_> = history.iter().map(|point| point.net_worth).collect();
            let (change, change_percent) = presentation::net_worth_change(&series);
            Ok(NetWorthHistory {
                points: history
                    .into_iter()
                    .map(|point| NetWorthPoint {
                        date: point.date.to_string(),
                        net_worth: point.net_worth,
                        total_assets: point.total_assets,
                        total_liabilities: point.total_liabilities,
                        value_status: point.value_status,
                    })
                    .collect(),
                change,
                change_percent,
            })
        })
        .await
    }

    /// `calculate_performance_summary` (dashboard profile) or, with
    /// `with_series`, `calculate_performance_history` for an account scope.
    pub async fn get_performance(
        &self,
        scope: PortfolioScope,
        range: DateRange,
        with_series: bool,
    ) -> BridgeResult<PerformanceReport> {
        self.run(move |context| async move {
            let (start, end) = parse_range(&range)?;
            let chosen = chosen_method(&context)?;
            let result = scope_performance(&context, scope.into(), start, end, with_series).await?;
            Ok(presentation::performance_report(&result, chosen))
        })
        .await
    }

    /// `get_performance_summaries` with one scope per account (dashboard
    /// accounts list). Accounts whose summary failed are left out.
    pub async fn get_account_performances(
        &self,
        account_ids: Vec<String>,
        range: DateRange,
    ) -> BridgeResult<Vec<AccountPerformance>> {
        let scopes = unique_account_ids(account_ids)
            .into_iter()
            .map(|id| vec![id])
            .collect();
        Ok(self
            .get_group_performances(scopes, range)
            .await?
            .into_iter()
            .filter_map(|group| {
                let [account_id] = <[String; 1]>::try_from(group.account_ids).ok()?;
                Some(AccountPerformance {
                    account_id,
                    report: group.report,
                })
            })
            .collect())
    }

    /// `get_performance_summaries` with one scope per group of accounts, as
    /// the dashboard asks for its account groups. Groups whose summary failed
    /// are left out.
    pub async fn get_group_performances(
        &self,
        groups: Vec<Vec<String>>,
        range: DateRange,
    ) -> BridgeResult<Vec<GroupPerformance>> {
        self.run(move |context| async move {
            let (start, end) = parse_range(&range)?;
            let chosen = chosen_method(&context)?;
            let groups: Vec<Vec<String>> = groups.into_iter().map(unique_account_ids).collect();
            let all_ids = unique_account_ids(groups.iter().flatten().cloned());
            let accounts_by_id: HashMap<_, _> = context
                .account_service
                .get_accounts_by_ids(&all_ids)?
                .into_iter()
                .map(|account| (account.id.clone(), account))
                .collect();
            let scopes = groups
                .iter()
                .map(|account_ids| PerformanceSummaryBatchScope {
                    account_ids: account_ids.clone(),
                })
                .collect();
            let batch = calculate_performance_summary_batch_for_accounts(
                context.performance_service.clone(),
                scopes,
                accounts_by_id,
                context.base_currency(),
                start,
                end,
                PerformanceSummaryProfile::Dashboard,
            )
            .await;
            Ok(groups
                .into_iter()
                .filter_map(|account_ids| {
                    let key = performance_summary_scope_key(&account_ids);
                    batch.results.get(&key).map(|result| GroupPerformance {
                        report: presentation::performance_report(result, chosen),
                        account_ids,
                    })
                })
                .collect())
        })
        .await
    }

    /// `get_holdings_list`.
    pub async fn get_holdings(
        &self,
        scope: PortfolioScope,
        include_closed: bool,
    ) -> BridgeResult<HoldingsList> {
        self.run(move |context| async move {
            let resolved = resolve_holdings_scope(&context, &scope.into())?;
            if resolved.account_ids.is_empty() {
                return Ok(HoldingsList {
                    holdings: Vec::new(),
                    incomplete_account_ids: Vec::new(),
                });
            }
            let scope = context
                .holdings_service
                .get_holdings_scope(
                    &resolved.account_ids,
                    &context.base_currency(),
                    &resolved.scope_id,
                    include_closed,
                )
                .await?;
            Ok(HoldingsList {
                holdings: scope
                    .holdings
                    .into_iter()
                    .map(HoldingRecord::from)
                    .collect(),
                incomplete_account_ids: scope
                    .incomplete_accounts
                    .into_iter()
                    .map(|account| account.account_id)
                    .collect(),
            })
        })
        .await
    }

    /// `get_holding`.
    pub async fn get_holding(
        &self,
        account_id: String,
        asset_id: String,
    ) -> BridgeResult<Option<HoldingRecord>> {
        self.run(move |context| async move {
            Ok(context
                .holdings_service
                .get_holding(&account_id, &asset_id, &context.base_currency())
                .await?
                .map(HoldingRecord::from))
        })
        .await
    }

    /// `get_quote_history`: the asset's saved daily closes, oldest first.
    pub async fn get_price_history(&self, asset_id: String) -> BridgeResult<Vec<PricePoint>> {
        self.run(move |context| async move {
            let mut quotes = context.quote_service.get_historical_quotes(&asset_id)?;
            quotes.sort_by_key(|quote| quote.timestamp);
            Ok(quotes
                .into_iter()
                .map(|quote| PricePoint {
                    date: quote.timestamp.date_naive().to_string(),
                    close: quote.close,
                    currency: quote.currency,
                })
                .collect())
        })
        .await
    }

    /// `update_portfolio` / `recalculate_portfolio`, awaited: syncs quotes
    /// when asked (and enabled), then brings every stale account up to date.
    pub async fn refresh_portfolio(
        &self,
        sync_market_data: bool,
        force_full: bool,
    ) -> BridgeResult<PortfolioJobSummary> {
        let context = self.context()?;
        let observer = ListenerObserver::new(self.listener.clone(), &context);
        let market_sync = if sync_market_data && self.market_data_enabled {
            MarketSyncMode::Incremental { asset_ids: None }
        } else {
            MarketSyncMode::None
        };
        self.run(move |context| async move {
            let report = context
                .portfolio_coordinator
                .run_job_with_retry(
                    PortfolioJobRequest {
                        account_ids: None,
                        market_sync,
                        force_full,
                    },
                    &observer,
                    RetryPolicy::default(),
                )
                .await?;
            Ok(job_summary(&report))
        })
        .await
    }

    // ── Activities (`commands/activity.rs`, `commands/market_data.rs`) ──────

    /// `search_activities`: dates are local calendar days in the settings
    /// timezone, as on desktop.
    pub async fn search_activities(&self, query: ActivityQuery) -> BridgeResult<ActivityPage> {
        self.run(move |context| async move {
            let date_from = parse_date(query.date_from.as_deref(), "start date")?;
            let date_to = parse_date(query.date_to.as_deref(), "end date")?;
            let tz = parse_user_timezone_or_default(&context.timezone());
            let (from_utc, to_utc) = local_date_range_utc_bounds(date_from, date_to, tz)?;
            let sort = Sort {
                id: query.sort_by.unwrap_or_else(|| "date".to_string()),
                desc: query.sort_descending,
            };
            let response = context.activity_service.search_activities_in_utc_range(
                query.page,
                query.page_size,
                query.account_ids,
                query.activity_types,
                query.keyword.filter(|keyword| !keyword.trim().is_empty()),
                Some(sort),
                None,
                from_utc,
                to_utc,
                None,
                None,
            )?;
            Ok(ActivityPage {
                total_count: response.meta.total_row_count,
                activities: response
                    .data
                    .into_iter()
                    .map(ActivityRecord::from)
                    .collect(),
            })
        })
        .await
    }

    /// One activity as the list shows it.
    pub async fn get_activity(&self, activity_id: String) -> BridgeResult<Option<ActivityRecord>> {
        self.run(move |context| async move {
            let response = context.activity_service.search_activities(
                0,
                1,
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                Some(vec![activity_id]),
            )?;
            Ok(response.data.into_iter().next().map(ActivityRecord::from))
        })
        .await
    }

    /// `create_activity`: the core validates and resolves the asset.
    pub async fn create_activity(&self, input: ActivityInput) -> BridgeResult<String> {
        self.run(move |context| async move {
            let activity = NewActivity {
                id: None,
                account_id: input.account_id,
                asset: input.asset.map(Into::into),
                activity_type: input.activity_type,
                subtype: input.subtype,
                activity_date: input.activity_date,
                quantity: input.quantity,
                unit_price: input.unit_price,
                currency: input.currency,
                fee: input.fee,
                tax: input.tax,
                amount: input.amount,
                status: None,
                notes: input.notes,
                fx_rate: input.fx_rate,
                metadata: None,
                needs_review: None,
                source_system: None,
                source_record_id: None,
                source_group_id: None,
                idempotency_key: None,
                import_run_id: None,
            };
            Ok(context.activity_service.create_activity(activity).await?.id)
        })
        .await
    }

    /// `update_activity`, with the web form's rules for what an empty field
    /// means (see `ActivityInput`).
    pub async fn update_activity(
        &self,
        activity_id: String,
        input: ActivityInput,
    ) -> BridgeResult<String> {
        self.run(move |context| async move {
            let existing = context.activity_service.get_activity(&activity_id)?;
            let mut activity = activity_update(activity_id, input);
            if let Some(day) = parse_bare_date(&activity.activity_date) {
                let tz = parse_user_timezone_or_default(&context.timezone());
                activity.activity_date =
                    move_activity_to_day(existing.activity_date, day, tz).to_rfc3339();
            }
            // The form shows a trade's total, so saving it is the review, as
            // on the web. A draft stays in review until it is approved.
            if is_trade(&activity.activity_type) && existing.status != ActivityStatus::Draft {
                activity.needs_review = Some(false);
            }
            Ok(context.activity_service.update_activity(activity).await?.id)
        })
        .await
    }

    /// The total of a trade being edited: what `input` adds up to, and whether
    /// the stored total is the user's own. Writes nothing.
    pub async fn trade_total(
        &self,
        activity_id: String,
        input: ActivityInput,
    ) -> BridgeResult<TradeTotalRecord> {
        self.run(move |context| async move {
            let update = activity_update(activity_id, input);
            Ok(context.activity_service.trade_total(&update)?.into())
        })
        .await
    }

    pub async fn delete_activity(&self, activity_id: String) -> BridgeResult<()> {
        self.run(move |context| async move {
            context
                .activity_service
                .delete_activity(activity_id)
                .await?;
            Ok(())
        })
        .await
    }

    /// `search_symbol`: provider search plus existing assets. Uses the network
    /// unless market data is disabled, in which case only saved assets match.
    pub async fn search_symbols(&self, query: String) -> BridgeResult<Vec<SymbolMatch>> {
        if query.trim().chars().count() < 2 {
            return Ok(Vec::new());
        }
        self.run(move |context| async move {
            Ok(context
                .quote_service
                .search_symbol(query.trim())
                .await?
                .into_iter()
                .map(SymbolMatch::from)
                .collect())
        })
        .await
    }

    // ── Market data (`commands/providers_settings.rs`) ──────────────────────

    pub async fn get_market_data_providers(&self) -> BridgeResult<Vec<MarketDataProviderStatus>> {
        self.run(|context| async move {
            Ok(context
                .quote_service
                .get_providers_info()
                .await?
                .into_iter()
                .map(MarketDataProviderStatus::from)
                .collect())
        })
        .await
    }

    /// Accounts the portfolio screens include (performance-eligible types).
    /// `include_hidden` adds hidden accounts, whose value still counts toward
    /// their dashboard group.
    pub async fn list_portfolio_accounts(
        &self,
        include_hidden: bool,
    ) -> BridgeResult<Vec<AccountRecord>> {
        self.run(move |context| async move {
            let accounts = if include_hidden {
                context.account_service.get_non_archived_accounts()?
            } else {
                context.account_service.get_active_non_archived_accounts()?
            };
            Ok(accounts
                .into_iter()
                .filter(|account| {
                    account_supports_portfolio_scope(account, AccountPurpose::Performance)
                })
                .map(AccountRecord::from)
                .collect())
        })
        .await
    }
}
