//! The portfolio and settings commands of the add-on host page; see
//! `host_commands.rs`. Each function mirrors the same-named desktop command
//! in `apps/tauri/src/commands/` (file named on each group), minus the
//! desktop-only plumbing: profile access, window events and the Health
//! Center cache, which this app does not build. Portfolio jobs the desktop
//! starts with a window event start here through `PortfolioJobs`, which
//! drops market sync when market data is disabled.

use std::collections::HashMap;
use std::sync::Arc;

use chrono::NaiveDate;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use wealthfolio_core::{
    accounts::{
        account_supports_portfolio_scope, account_supports_purpose, Account, AccountPurpose,
        AccountServiceTrait, AccountUpdate, NewAccount, TrackingMode,
    },
    activities::{
        ActivityBulkMutationRequest, ActivityServiceTrait, ActivityUpdate, NewActivity, Sort,
    },
    assets::{
        loan::LoanSummary, AlternativeAssetServiceTrait, AssetKind, AssetServiceTrait,
        InstrumentType, UpdateAssetProfile,
    },
    events::DomainEvent,
    fx::{ExchangeRate, ExchangeRateDateBatchRequest, FxServiceTrait, NewExchangeRate},
    goals::{GoalFundingRuleInput, GoalUpdate, NewGoal},
    portfolio::coordinator::PortfolioJobRequest,
    portfolio::holdings::{HoldingsScope, HoldingsServiceTrait},
    portfolio::income::IncomeServiceTrait,
    portfolio::performance::{
        empty_performance_metrics, performance_account_ids_from_map,
        performance_account_tracking_modes_from_map, performance_account_types_from_map,
        sync_performance_summary_quality, DataQualityStatus, PerformanceServiceTrait,
        PerformanceSummaryProfile,
    },
    portfolio::snapshot::{
        snapshot_date_requires_remediation, ManualHoldingEntry, ManualHoldingsEntry,
        ManualSnapshotService, SnapshotServiceTrait, SnapshotSource,
    },
    portfolio::valuation::ValuationServiceTrait,
    portfolios::{AccountScope, PortfolioServiceTrait, ResolvedAccountScope},
    quotes::{FetchDividendsParams, MarketSyncMode, Quote, DATA_SOURCE_MANUAL},
    settings::{SettingsServiceTrait, SettingsUpdate},
    taxonomies::TaxonomyServiceTrait,
    utils::time_utils::{local_date_range_utc_bounds, parse_user_timezone_or_default, user_today},
};

use crate::api::PortfolioJobs;
use crate::context::{recalculation_for_settings_change, CoreContext};
use crate::host_commands::{ok, text_error, Args, HostResult};

/// A plain-text error from anything displayable, as `e.to_string()` sends it.
fn text<E: std::fmt::Display>(error: E) -> Value {
    text_error(error.to_string())
}

/// A core error as the desktop's `String::from(Error)` sends it: its code.
fn code(error: wealthfolio_core::Error) -> Value {
    text_error(String::from(error))
}

/// A `YYYY-MM-DD` argument, with the desktop command's own error text.
fn parse_date(value: Option<String>, label: &str) -> Result<Option<NaiveDate>, Value> {
    value
        .map(|text| {
            NaiveDate::parse_from_str(&text, "%Y-%m-%d")
                .map_err(|e| text_error(format!("{label}: {e}")))
        })
        .transpose()
}

/// The `start_date`/`end_date` parsing the performance commands share.
fn parse_performance_date(value: Option<String>, label: &str) -> Result<Option<NaiveDate>, Value> {
    value
        .map(|date_str| {
            NaiveDate::parse_from_str(&date_str, "%Y-%m-%d")
                .map_err(|e| text_error(format!("Invalid {label} format '{date_str}': {e}")))
        })
        .transpose()
}

/// A portfolio job the desktop starts with `emit_portfolio_trigger_update`
/// (`force_full: false`) or `emit_portfolio_trigger_recalculate` (`true`).
fn start_job(
    jobs: &PortfolioJobs,
    account_ids: Option<Vec<String>>,
    market_sync: MarketSyncMode,
    force_full: bool,
) {
    jobs.spawn(PortfolioJobRequest {
        account_ids,
        market_sync,
        force_full,
    });
}

pub(crate) async fn dispatch(
    context: &Arc<CoreContext>,
    jobs: &PortfolioJobs,
    command: &str,
    args: &Args,
) -> Option<HostResult> {
    let result = match command {
        // commands/account.rs
        "get_accounts" => get_accounts(context, args),
        "create_account" => create_account(context, args).await,
        "update_account" => update_account(context, args).await,
        // commands/portfolio.rs
        "recalculate_portfolio" => recalculate_portfolio(jobs),
        "update_portfolio" => update_portfolio(jobs),
        "get_holdings" => get_holdings(context, args).await,
        "get_holding" => get_holding(context, args).await,
        "get_historical_valuations" => get_historical_valuations(context, args).await,
        "get_latest_valuations" => get_latest_valuations(context, args),
        "get_income_summary" => get_income_summary(context, args),
        "calculate_accounts_simple_performance" => {
            calculate_accounts_simple_performance(context, args)
        }
        "calculate_performance_history" => calculate_performance_history(context, args).await,
        "calculate_performance_summary" => calculate_performance_summary(context, args).await,
        "save_manual_holdings" => save_manual_holdings(context, args).await,
        "get_snapshots" => get_snapshots(context, args),
        "get_snapshot_by_date" => get_snapshot_by_date(context, args).await,
        "delete_snapshot" => delete_snapshot(context, jobs, args).await,
        // commands/settings.rs
        "get_settings" => get_settings(context),
        "update_settings" => update_settings(context, jobs, args).await,
        "get_latest_exchange_rates" => get_latest_exchange_rates(context),
        "get_exchange_rates_for_dates" => get_exchange_rates_for_dates(context, args),
        "add_exchange_rate" => add_exchange_rate(context, jobs, args).await,
        "update_exchange_rate" => update_exchange_rate(context, jobs, args).await,
        // commands/market_data.rs
        "get_quote_history" => get_quote_history(context, args),
        "update_quote" => update_quote(context, jobs, args).await,
        "search_symbol" => search_symbol(context, args).await,
        "sync_market_data" => sync_market_data(jobs, args),
        "synch_quotes" => synch_quotes(context, jobs).await,
        "fetch_dividends" => fetch_dividends(context, args).await,
        "get_market_data_providers" => get_market_data_providers(context).await,
        // commands/asset.rs
        "get_asset_profile" => get_asset_profile(context, args),
        "update_asset_profile" => update_asset_profile(context, args).await,
        "update_quote_mode" => update_quote_mode(context, args).await,
        // commands/taxonomy.rs
        "get_taxonomy" => get_taxonomy(context, args),
        // commands/goal.rs
        "get_goals" => get_goals(context),
        "create_goal" => create_goal(context, args).await,
        "update_goal" => update_goal(context, args).await,
        "get_goal_funding" => get_goal_funding(context, args),
        "save_goal_funding" => save_goal_funding(context, args).await,
        // commands/activity.rs
        "search_activities" => search_activities(context, args).await,
        "create_activity" => create_activity(context, args).await,
        "update_activity" => update_activity(context, args).await,
        "save_activities" => save_activities(context, args).await,
        // commands/alternative_assets.rs
        "get_alternative_holdings" => get_alternative_holdings(context),
        _ => return None,
    };
    Some(result)
}

// ── commands/account.rs ─────────────────────────────────────────────────────

fn get_accounts(context: &CoreContext, args: &Args) -> HostResult {
    let include_archived: Option<bool> = args.opt("includeArchived")?;
    let accounts = if include_archived.unwrap_or(false) {
        context.account_service.get_all_accounts()
    } else {
        context.account_service.get_non_archived_accounts()
    };
    accounts
        .map_err(|e| text_error(format!("Failed to load accounts: {}", e)))
        .and_then(ok)
}

async fn create_account(context: &CoreContext, args: &Args) -> HostResult {
    let account: NewAccount = args.get("account")?;
    context
        .account_service
        .create_account(account)
        .await
        .map_err(|e| text_error(format!("Failed to add new account: {}", e)))
        .and_then(ok)
}

async fn update_account(context: &CoreContext, args: &Args) -> HostResult {
    let account_update: AccountUpdate = args.get("accountUpdate")?;
    let id = account_update.id.clone();
    context
        .account_service
        .update_account(account_update)
        .await
        .map_err(|e| text_error(format!("Failed to update account {:?}: {}", id, e)))
        .and_then(ok)
}

// ── commands/portfolio.rs ───────────────────────────────────────────────────

/// `AccountScopeInput` in the desktop portfolio commands: the flat shape of
/// the TypeScript `AccountScope` union.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct AccountScopeInput {
    #[serde(rename = "type")]
    kind: String,
    account_id: Option<String>,
    portfolio_id: Option<String>,
    account_ids: Option<Vec<String>>,
}

impl AccountScopeInput {
    fn into_account_filter(self) -> Result<AccountScope, Value> {
        match self.kind.as_str() {
            "all" => Ok(AccountScope::All),
            "account" => {
                let id = self
                    .account_id
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| text_error("accountId required for filter type 'account'"))?;
                Ok(AccountScope::Account { account_id: id })
            }
            "portfolio" => {
                let id = self.portfolio_id.filter(|s| !s.is_empty()).ok_or_else(|| {
                    text_error("portfolioId required for filter type 'portfolio'")
                })?;
                Ok(AccountScope::Portfolio { portfolio_id: id })
            }
            "adHoc" | "accounts" => {
                let ids = self.account_ids.filter(|v| !v.is_empty()).ok_or_else(|| {
                    text_error(
                        "accountIds required and must be non-empty for filter type 'accounts'",
                    )
                })?;
                Ok(AccountScope::Accounts { account_ids: ids })
            }
            other => Err(text_error(format!("unknown filter type: '{other}'"))),
        }
    }
}

/// `SnapshotInfo` in the desktop portfolio commands.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct SnapshotInfo {
    id: String,
    snapshot_date: String,
    is_date_valid: bool,
    source: String,
    position_count: usize,
    cash_currency_count: usize,
    cash_total_account_currency: String,
}

fn holdings_account_ids(
    context: &CoreContext,
    account_ids: &[String],
) -> Result<Vec<String>, Value> {
    Ok(context
        .account_service
        .get_accounts_by_ids(account_ids)
        .map_err(text)?
        .into_iter()
        .filter(|account| account_supports_portfolio_scope(account, AccountPurpose::Holdings))
        .map(|account| account.id)
        .collect())
}

fn performance_accounts_by_id(
    context: &CoreContext,
    account_ids: &[String],
) -> Result<HashMap<String, Account>, Value> {
    Ok(context
        .account_service
        .get_accounts_by_ids(account_ids)
        .map_err(text)?
        .into_iter()
        .map(|account| (account.id.clone(), account))
        .collect())
}

struct ResolvedPerformanceScope {
    resolved: ResolvedAccountScope,
    accounts_by_id: HashMap<String, Account>,
    account_ids: Vec<String>,
}

fn resolve_performance_scope_accounts(
    context: &CoreContext,
    filter: AccountScopeInput,
) -> Result<ResolvedPerformanceScope, Value> {
    let base_currency = context.base_currency();
    let account_filter = filter.into_account_filter()?;
    let resolved = context
        .portfolio_service
        .resolve_account_scope(&account_filter, &base_currency)
        .map_err(text)?;
    let accounts_by_id = performance_accounts_by_id(context, &resolved.account_ids)?;
    let account_ids = performance_account_ids_from_map(&accounts_by_id, &resolved.account_ids);
    Ok(ResolvedPerformanceScope {
        resolved,
        accounts_by_id,
        account_ids,
    })
}

fn income_account_ids(context: &CoreContext, account_ids: &[String]) -> Result<Vec<String>, Value> {
    Ok(context
        .account_service
        .get_accounts_by_ids(account_ids)
        .map_err(text)?
        .into_iter()
        .filter(|account| account_supports_purpose(&account.account_type, AccountPurpose::Income))
        .map(|account| account.id)
        .collect())
}

fn resolve_scope(
    context: &CoreContext,
    filter: &AccountScope,
) -> Result<ResolvedAccountScope, Value> {
    context
        .portfolio_service
        .resolve_account_scope(filter, &context.base_currency())
        .map_err(text)
}

fn resolve_holdings_scope(
    context: &CoreContext,
    filter: &AccountScope,
) -> Result<ResolvedAccountScope, Value> {
    context
        .portfolio_service
        .resolve_account_scope_for_purpose(
            filter,
            &context.base_currency(),
            AccountPurpose::Holdings,
        )
        .map_err(text)
}

fn recalculate_portfolio(jobs: &PortfolioJobs) -> HostResult {
    // Full recalculation backfills quote history from the first activity.
    start_job(
        jobs,
        None,
        MarketSyncMode::BackfillHistory {
            asset_ids: None,
            days: 365 * 5,
        },
        true,
    );
    ok(())
}

fn update_portfolio(jobs: &PortfolioJobs) -> HostResult {
    start_job(
        jobs,
        None,
        MarketSyncMode::Incremental { asset_ids: None },
        false,
    );
    ok(())
}

async fn get_holdings(context: &CoreContext, args: &Args) -> HostResult {
    let filter = args
        .get::<AccountScopeInput>("filter")?
        .into_account_filter()?;
    let base_currency = context.base_currency();
    let resolved = resolve_holdings_scope(context, &filter)?;
    let scope = if resolved.account_ids.is_empty() {
        HoldingsScope::default()
    } else {
        context
            .holdings_service
            .get_holdings_scope(
                &resolved.account_ids,
                &base_currency,
                &resolved.scope_id,
                false,
            )
            .await
            .map_err(text)?
    };
    scope.require_complete().map_err(text).and_then(ok)
}

async fn get_holding(context: &CoreContext, args: &Args) -> HostResult {
    let account_id: String = args.get("accountId")?;
    let asset_id: String = args.get("assetId")?;
    context
        .holdings_service
        .get_holding(&account_id, &asset_id, &context.base_currency())
        .await
        .map_err(text)
        .and_then(ok)
}

async fn get_historical_valuations(context: &CoreContext, args: &Args) -> HostResult {
    let account_id: Option<String> = args.opt("accountId")?;
    let filter: Option<AccountScopeInput> = args.opt("filter")?;
    let from_date = parse_date(args.opt("startDate")?, "Invalid start date")?;
    let to_date = parse_date(args.opt("endDate")?, "Invalid end date")?;
    let valuations = &context.valuation_service;

    if let Some(input) = filter {
        let resolved = resolve_holdings_scope(context, &input.into_account_filter()?)?;
        let account_ids = &resolved.account_ids;
        if account_ids.is_empty() {
            ok(Vec::<Value>::new())
        } else if account_ids.len() == 1 {
            valuations
                .get_historical_valuations(&account_ids[0], from_date, to_date)
                .map_err(text)
                .and_then(ok)
        } else {
            valuations
                .get_historical_valuation_totals_for_accounts(
                    &resolved.scope_id,
                    account_ids,
                    &resolved.base_currency,
                    from_date,
                    to_date,
                )
                .await
                .map_err(text)
                .and_then(ok)
        }
    } else if let Some(account_id) = account_id {
        if holdings_account_ids(context, std::slice::from_ref(&account_id))?.is_empty() {
            return ok(Vec::<Value>::new());
        }
        valuations
            .get_historical_valuations(&account_id, from_date, to_date)
            .map_err(text)
            .and_then(ok)
    } else {
        let resolved = resolve_holdings_scope(context, &AccountScope::All)?;
        if resolved.account_ids.is_empty() {
            return ok(Vec::<Value>::new());
        }
        valuations
            .get_historical_valuation_totals_for_accounts(
                &resolved.scope_id,
                &resolved.account_ids,
                &resolved.base_currency,
                from_date,
                to_date,
            )
            .await
            .map_err(text)
            .and_then(ok)
    }
}

fn get_latest_valuations(context: &CoreContext, args: &Args) -> HostResult {
    let account_ids: Vec<String> = args.get("accountIds")?;
    let ids_to_process = if account_ids.is_empty() {
        let active_ids: Vec<String> = context
            .account_service
            .get_active_accounts()
            .map_err(|e| text_error(format!("Failed to fetch active accounts: {}", e)))?
            .into_iter()
            .map(|account| account.id)
            .collect();
        holdings_account_ids(context, &active_ids)?
    } else {
        holdings_account_ids(context, &account_ids)?
    };
    if ids_to_process.is_empty() {
        return ok(Vec::<Value>::new());
    }
    context
        .valuation_service
        .get_latest_valuations(&ids_to_process)
        .map_err(text)
        .and_then(ok)
}

fn get_income_summary(context: &CoreContext, args: &Args) -> HostResult {
    let filter: Option<AccountScopeInput> = args.opt("filter")?;
    let account_ids: Vec<String> = if let Some(input) = filter {
        let resolved = resolve_scope(context, &input.into_account_filter()?)?;
        income_account_ids(context, &resolved.account_ids)?
    } else {
        context
            .account_service
            .get_active_accounts()
            .map_err(|e| text_error(format!("Failed to fetch active accounts: {}", e)))?
            .into_iter()
            .filter(|account| {
                account_supports_purpose(&account.account_type, AccountPurpose::Income)
            })
            .map(|account| account.id)
            .collect()
    };
    if account_ids.is_empty() {
        return ok(Vec::<Value>::new());
    }
    context
        .income_service
        .get_income_summary(Some(&account_ids))
        .map_err(text)
        .and_then(ok)
}

fn calculate_accounts_simple_performance(context: &CoreContext, args: &Args) -> HostResult {
    let account_ids: Vec<String> = args.get("accountIds")?;
    let ids_to_process: Vec<String> = if account_ids.is_empty() {
        Vec::new()
    } else {
        context
            .account_service
            .get_accounts_by_ids(&account_ids)
            .map_err(|e| text_error(format!("Failed to fetch accounts: {}", e)))?
            .into_iter()
            .filter(|account| {
                account_supports_portfolio_scope(account, AccountPurpose::Performance)
            })
            .map(|account| account.id)
            .collect()
    };
    if ids_to_process.is_empty() {
        return ok(Vec::<Value>::new());
    }
    context
        .performance_service
        .calculate_accounts_simple_performance(&ids_to_process)
        .map_err(text)
        .and_then(ok)
}

/// The arguments `calculate_performance_history` and
/// `calculate_performance_summary` share.
struct PerformanceArgs {
    item_type: String,
    item_id: String,
    start: Option<NaiveDate>,
    end: Option<NaiveDate>,
    tracking_mode: Option<TrackingMode>,
    filter: Option<AccountScopeInput>,
}

impl PerformanceArgs {
    fn read(args: &Args) -> Result<Self, Value> {
        let item_type: String = args.get("itemType")?;
        let item_id: String = args.get("itemId")?;
        let start = parse_performance_date(args.opt("startDate")?, "start date")?;
        let end = parse_performance_date(args.opt("endDate")?, "end date")?;
        let tracking_mode: Option<String> = args.opt("trackingMode")?;
        let tracking_mode = tracking_mode.and_then(|mode| match mode.as_str() {
            "HOLDINGS" => Some(TrackingMode::Holdings),
            "TRANSACTIONS" => Some(TrackingMode::Transactions),
            _ => None,
        });
        Ok(Self {
            item_type,
            item_id,
            start,
            end,
            tracking_mode,
            filter: args.opt("filter")?,
        })
    }

    /// The tracking mode and account type the single-item branch passes: an
    /// account's own. An account not eligible for performance ends the
    /// command early with empty metrics, as does an error.
    fn authoritative(
        &self,
        context: &CoreContext,
    ) -> Result<(Option<TrackingMode>, Option<String>), HostResult> {
        if self.item_type != "account" {
            return Ok((self.tracking_mode, None));
        }
        let account = context
            .account_service
            .get_account(&self.item_id)
            .map_err(|e| Err(text_error(format!("Failed to fetch account: {}", e))))?;
        if !account_supports_portfolio_scope(&account, AccountPurpose::Performance) {
            return Err(ok(empty_performance_metrics(
                &self.item_id,
                account.currency,
                self.start,
                self.end,
            )));
        }
        Ok((Some(account.tracking_mode), Some(account.account_type)))
    }
}

const EXCLUDED_ALL: &str =
    "Requested accounts were excluded because they are archived or not eligible for performance.";
const EXCLUDED_SOME: &str =
    "Some requested accounts were excluded because they are archived or not eligible for performance.";

fn performance_error(error: impl std::fmt::Display) -> Value {
    text_error(format!("Failed to calculate performance: {}", error))
}

/// The account-scope branch of both performance commands; `profile` is
/// `None` for the history.
async fn scope_performance(
    context: &CoreContext,
    filter: AccountScopeInput,
    start: Option<NaiveDate>,
    end: Option<NaiveDate>,
    profile: Option<PerformanceSummaryProfile>,
) -> HostResult {
    let ResolvedPerformanceScope {
        resolved,
        accounts_by_id,
        account_ids,
    } = resolve_performance_scope_accounts(context, filter)?;
    if account_ids.is_empty() {
        let mut result = empty_performance_metrics(
            &resolved.scope_id,
            resolved.base_currency.clone(),
            start,
            end,
        );
        if !resolved.account_ids.is_empty() {
            result.data_quality.warnings.push(EXCLUDED_ALL.to_string());
            sync_performance_summary_quality(&mut result);
        }
        return ok(result);
    }
    let tracking_modes = performance_account_tracking_modes_from_map(&accounts_by_id, &account_ids);
    let account_types = performance_account_types_from_map(&accounts_by_id, &account_ids);
    let service = &context.performance_service;
    let mut result = match profile {
        None => {
            service
                .calculate_performance_history_for_accounts(
                    &resolved.scope_id,
                    &account_ids,
                    &resolved.base_currency,
                    &tracking_modes,
                    &account_types,
                    start,
                    end,
                )
                .await
        }
        Some(profile) => {
            service
                .calculate_performance_summary_for_accounts(
                    &resolved.scope_id,
                    &account_ids,
                    &resolved.base_currency,
                    &tracking_modes,
                    &account_types,
                    start,
                    end,
                    profile,
                )
                .await
        }
    }
    .map_err(performance_error)?;
    if account_ids.len() != resolved.account_ids.len() {
        result.data_quality.warnings.push(EXCLUDED_SOME.to_string());
        result.data_quality.status = DataQualityStatus::Partial;
        sync_performance_summary_quality(&mut result);
    }
    ok(result)
}

async fn calculate_performance_history(context: &CoreContext, args: &Args) -> HostResult {
    let mut input = PerformanceArgs::read(args)?;
    // A benchmark with a scope replays that scope's deposits and withdrawals.
    if input.item_type == "symbol" {
        if let Some(filter) = input.filter.take() {
            // An unresolved scope has nothing to replay; its error text can
            // carry account data, so it is not logged.
            let account_ids = resolve_performance_scope_accounts(context, filter)
                .map(|scope| scope.account_ids)
                .unwrap_or_else(|_| {
                    log::warn!("Benchmark scope not resolved; deposits not replayed");
                    Vec::new()
                });
            return context
                .performance_service
                .calculate_symbol_performance_replayed(
                    &input.item_id,
                    input.start,
                    input.end,
                    &account_ids,
                )
                .await
                .map_err(performance_error)
                .and_then(ok);
        }
    }
    if input.item_type == "account" {
        if let Some(filter) = input.filter.take() {
            return scope_performance(context, filter, input.start, input.end, None).await;
        }
    }
    let (tracking_mode, account_type) = match input.authoritative(context) {
        Ok(authoritative) => authoritative,
        Err(early) => return early,
    };
    context
        .performance_service
        .calculate_performance_history(
            &input.item_type,
            &input.item_id,
            input.start,
            input.end,
            tracking_mode,
            account_type.as_deref(),
        )
        .await
        .map_err(performance_error)
        .and_then(ok)
}

async fn calculate_performance_summary(context: &CoreContext, args: &Args) -> HostResult {
    let mut input = PerformanceArgs::read(args)?;
    let profile: PerformanceSummaryProfile = args.opt("profile")?.unwrap_or_default();
    if input.item_type == "account" {
        if let Some(filter) = input.filter.take() {
            return scope_performance(context, filter, input.start, input.end, Some(profile)).await;
        }
    }
    let (tracking_mode, account_type) = match input.authoritative(context) {
        Ok(authoritative) => authoritative,
        Err(early) => return early,
    };
    context
        .performance_service
        .calculate_performance_summary(
            &input.item_type,
            &input.item_id,
            input.start,
            input.end,
            tracking_mode,
            account_type.as_deref(),
            profile,
        )
        .await
        .map_err(performance_error)
        .and_then(ok)
}

async fn save_manual_holdings(context: &CoreContext, args: &Args) -> HostResult {
    let account_id: String = args.get("accountId")?;
    let holdings: Vec<ManualHoldingEntry> = args.get("holdings")?;
    let cash_balances: HashMap<String, String> = args.get("cashBalances")?;
    let snapshot_date: Option<String> = args.opt("snapshotDate")?;
    let account = context
        .account_service
        .get_account(&account_id)
        .map_err(|e| text_error(format!("Failed to get account: {}", e)))?;
    ManualSnapshotService::new(
        context.asset_service.clone(),
        context.fx_service.clone(),
        context.snapshot_service.clone(),
        context.quote_service.clone(),
    )
    .with_timezone(context.timezone())
    .save_manual_holdings(
        &account,
        &context.base_currency(),
        ManualHoldingsEntry {
            holdings,
            cash_balances,
            snapshot_date,
        },
    )
    .await
    .map_err(text)?;
    ok(())
}

fn get_snapshots(context: &CoreContext, args: &Args) -> HostResult {
    let account_id: String = args.get("accountId")?;
    let start_date = parse_date(args.opt("dateFrom")?, "Invalid date_from format")?;
    let end_date = parse_date(args.opt("dateTo")?, "Invalid date_to format")?;
    let snapshots = context
        .snapshot_service
        .get_snapshot_metadata(&account_id, start_date, end_date)
        .map_err(|e| text_error(format!("Failed to get snapshots: {}", e)))?;
    ok(snapshots
        .into_iter()
        .map(|s| SnapshotInfo {
            id: s.id,
            is_date_valid: NaiveDate::parse_from_str(&s.snapshot_date, "%Y-%m-%d").is_ok(),
            snapshot_date: s.snapshot_date,
            source: s.source,
            position_count: s.position_count,
            cash_currency_count: s.cash_currency_count,
            cash_total_account_currency: s.cash_total_account_currency,
        })
        .collect::<Vec<_>>())
}

async fn get_snapshot_by_date(context: &CoreContext, args: &Args) -> HostResult {
    let account_id: String = args.get("accountId")?;
    let date: String = args.get("date")?;
    let target_date = NaiveDate::parse_from_str(&date, "%Y-%m-%d")
        .map_err(|e| text_error(format!("Invalid date format: {}", e)))?;
    let snapshot = context
        .snapshot_service
        .get_holdings_keyframes(&account_id, Some(target_date), Some(target_date))
        .map_err(|e| text_error(format!("Failed to get snapshot: {}", e)))?
        .into_iter()
        .find(|s| s.snapshot_date == target_date)
        .ok_or_else(|| text_error(format!("No snapshot found for date {}", date)))?;
    context
        .holdings_service
        .holdings_from_snapshot(&snapshot, &context.base_currency())
        .await
        .map_err(text)
        .and_then(ok)
}

async fn delete_snapshot(context: &CoreContext, jobs: &PortfolioJobs, args: &Args) -> HostResult {
    let account_id: String = args.get("accountId")?;
    let date: String = args.get("date")?;
    let snapshot_id: Option<String> = args.opt("snapshotId")?;

    // Raw metadata, so a malformed stored date stays deletable by id.
    let snapshot = context
        .snapshot_service
        .get_snapshot_metadata(&account_id, None, None)
        .map_err(|e| text_error(format!("Failed to get snapshot: {}", e)))?
        .into_iter()
        .find(|snapshot| {
            snapshot_id
                .as_deref()
                .map(|id| snapshot.id == id)
                .unwrap_or(
                    snapshot.snapshot_date == date
                        && snapshot.source != SnapshotSource::Calculated.as_str(),
                )
        })
        .ok_or_else(|| text_error(format!("No snapshot found for date {}", date)))?;

    let target_date = NaiveDate::parse_from_str(&snapshot.snapshot_date, "%Y-%m-%d").ok();
    let account = context
        .account_service
        .get_account(&account_id)
        .map_err(|e| text_error(format!("Failed to get account: {}", e)))?;
    let today = user_today(parse_user_timezone_or_default(&context.timezone()));
    let requires_remediation = target_date
        .map(|date| snapshot_date_requires_remediation(date, today))
        .unwrap_or(true);
    if snapshot.source == SnapshotSource::Calculated.as_str() && !requires_remediation {
        return Err(text_error("This entry comes from account activity and can't be deleted here. Update or delete the related activity instead."));
    }
    let standard_delete_allowed =
        account.tracking_mode == TrackingMode::Holdings && account.provider_account_id.is_none();
    if !standard_delete_allowed && !requires_remediation {
        return Err(text_error(
            "This entry can only be deleted here when Health Center identifies its date as invalid.",
        ));
    }

    context
        .snapshot_service
        .delete_snapshot_for_account_by_id(&account_id, &snapshot.id)
        .await
        .map_err(|e| text_error(format!("Failed to delete snapshot: {}", e)))?;

    start_job(
        jobs,
        Some(vec![account_id]),
        MarketSyncMode::Incremental { asset_ids: None },
        true,
    );
    ok(())
}

// ── commands/settings.rs ────────────────────────────────────────────────────

fn error_code(error: wealthfolio_core::Error) -> Value {
    text_error(error.public_error().error_code)
}

fn get_settings(context: &CoreContext) -> HostResult {
    context
        .settings_service
        .get_settings()
        .map_err(error_code)
        .and_then(ok)
}

async fn update_settings(context: &CoreContext, jobs: &PortfolioJobs, args: &Args) -> HostResult {
    let settings_update: SettingsUpdate = args.get("settingsUpdate")?;
    let service = &context.settings_service;
    let previous_base_currency = context.base_currency();
    let previous_timezone = context.timezone();

    service
        .update_settings(&settings_update)
        .await
        .map_err(error_code)?;
    let updated_settings = service.get_settings().map_err(error_code)?;

    let base_currency_changed = updated_settings.base_currency != previous_base_currency;
    let timezone_changed = updated_settings.timezone != previous_timezone;
    if base_currency_changed {
        context.set_base_currency(updated_settings.base_currency.clone());
    }
    if timezone_changed {
        context.set_timezone(updated_settings.timezone.clone());
    }
    if let Some(market_sync) =
        recalculation_for_settings_change(base_currency_changed, timezone_changed)
    {
        start_job(jobs, None, market_sync, true);
    }
    ok(updated_settings)
}

async fn update_exchange_rate(
    context: &CoreContext,
    jobs: &PortfolioJobs,
    args: &Args,
) -> HostResult {
    let rate: ExchangeRate = args.get("rate")?;
    let result = context
        .fx_service
        .update_exchange_rate(&rate.from_currency, &rate.to_currency, rate.rate)
        .await
        .map_err(error_code)?;
    // A manual rate needs a recalculation only.
    start_job(jobs, None, MarketSyncMode::None, true);
    ok(result)
}

fn get_latest_exchange_rates(context: &CoreContext) -> HostResult {
    context
        .fx_service
        .get_latest_exchange_rates()
        .map_err(error_code)
        .and_then(ok)
}

fn get_exchange_rates_for_dates(context: &CoreContext, args: &Args) -> HostResult {
    let request: ExchangeRateDateBatchRequest = args.get("request")?;
    ok(context
        .fx_service
        .get_exchange_rates_for_dates(request.pairs))
}

async fn add_exchange_rate(context: &CoreContext, jobs: &PortfolioJobs, args: &Args) -> HostResult {
    let new_rate: NewExchangeRate = args.get("newRate")?;
    let result = context
        .fx_service
        .add_exchange_rate(new_rate)
        .await
        .map_err(error_code)?;
    // Manual rates are saved as-is; a provider-backed pair syncs its rate now.
    let market_sync = if result.source == DATA_SOURCE_MANUAL {
        MarketSyncMode::None
    } else {
        MarketSyncMode::Incremental {
            asset_ids: Some(vec![result.id.clone()]),
        }
    };
    start_job(jobs, None, market_sync, true);
    ok(result)
}

// ── commands/market_data.rs ─────────────────────────────────────────────────

fn get_quote_history(context: &CoreContext, args: &Args) -> HostResult {
    let symbol: String = args.get("symbol")?;
    context
        .quote_service
        .get_historical_quotes(&symbol)
        .map_err(text)
        .and_then(ok)
}

async fn update_quote(context: &CoreContext, jobs: &PortfolioJobs, args: &Args) -> HostResult {
    let quote: Quote = args.get("quote")?;
    context
        .quote_service
        .update_quote(quote)
        .await
        .map_err(text)?;
    // A manual quote needs no sync, but history is recomputed with it.
    start_job(jobs, None, MarketSyncMode::None, true);
    ok(())
}

async fn search_symbol(context: &CoreContext, args: &Args) -> HostResult {
    let query: String = args.get("query")?;
    context
        .quote_service
        .search_symbol(&query)
        .await
        .map_err(|e| text_error(format!("Failed to search ticker: {}", e)))
        .and_then(ok)
}

fn sync_market_data(jobs: &PortfolioJobs, args: &Args) -> HostResult {
    let asset_ids: Option<Vec<String>> = args.opt("assetIds")?;
    let refetch_all: bool = args.get("refetchAll")?;
    let refetch_recent_days: Option<i64> = args.opt("refetchRecentDays")?;
    let market_sync = if let Some(days) = refetch_recent_days {
        MarketSyncMode::RefetchRecent { asset_ids, days }
    } else if refetch_all {
        MarketSyncMode::BackfillHistory {
            asset_ids,
            days: 365 * 5,
        }
    } else {
        MarketSyncMode::Incremental { asset_ids }
    };
    start_job(jobs, None, market_sync, false);
    ok(())
}

/// With market data disabled nothing is fetched and the call succeeds, as a
/// refresh does through `PortfolioJobs`.
async fn synch_quotes(context: &Arc<CoreContext>, jobs: &PortfolioJobs) -> HostResult {
    if !jobs.market_data_enabled {
        return ok(());
    }
    let context = context.clone();
    // An owned task, so the refresh and its event finish if the caller goes away.
    let result = tokio::spawn(async move {
        let result = context.quote_service.resync(None).await;
        if result.as_ref().is_ok_and(|result| result.synced > 0) {
            context
                .domain_event_sink
                .emit(DomainEvent::PriceHistoryChanged);
        }
        result.map_err(|error| error.to_string())
    })
    .await
    .map_err(|_| text_error("Refresh completion could not be confirmed."))?
    .map_err(text_error)?;
    if result.failed > 0 {
        log::warn!("resync reported {} failures", result.failed);
    }
    ok(())
}

async fn fetch_dividends(context: &CoreContext, args: &Args) -> HostResult {
    let symbol: String = args.get("symbol")?;
    let exchange_mic: Option<String> = args.opt("exchangeMic")?;
    let instrument_type: Option<String> = args.opt("instrumentType")?;
    let quote_ccy: Option<String> = args.opt("quoteCcy")?;
    let provider_id: Option<String> = args.opt("providerId")?;
    let start = parse_date(args.opt("startDate")?, "Invalid startDate")?;
    let end = parse_date(args.opt("endDate")?, "Invalid endDate")?;
    let instrument_type = instrument_type
        .as_deref()
        .and_then(InstrumentType::from_external_str);
    context
        .quote_service
        .fetch_dividends(FetchDividendsParams {
            symbol,
            exchange_mic,
            instrument_type,
            quote_ccy,
            preferred_provider: provider_id,
            start,
            end,
        })
        .await
        .map_err(text)
        .and_then(ok)
}

async fn get_market_data_providers(context: &CoreContext) -> HostResult {
    context
        .quote_service
        .get_providers_info()
        .await
        .map_err(text)
        .and_then(ok)
}

// ── commands/asset.rs ───────────────────────────────────────────────────────

fn get_asset_profile(context: &CoreContext, args: &Args) -> HostResult {
    let asset_id: String = args.get("assetId")?;
    context
        .asset_service
        .get_asset_profile(&asset_id)
        .map_err(text)
        .and_then(ok)
}

async fn update_asset_profile(context: &CoreContext, args: &Args) -> HostResult {
    let id: String = args.get("id")?;
    let payload: UpdateAssetProfile = args.get("payload")?;
    context
        .asset_service
        .update_asset_profile(&id, payload)
        .await
        .map_err(text)
        .and_then(ok)
}

async fn update_quote_mode(context: &CoreContext, args: &Args) -> HostResult {
    let id: String = args.get("id")?;
    let quote_mode: String = args.get("quoteMode")?;
    context
        .asset_service
        .update_quote_mode(&id, &quote_mode)
        .await
        .map_err(text)
        .and_then(ok)
}

// ── commands/taxonomy.rs ────────────────────────────────────────────────────

fn get_taxonomy(context: &CoreContext, args: &Args) -> HostResult {
    let id: String = args.get("id")?;
    context
        .taxonomy_service
        .get_taxonomy(&id)
        .map_err(|e| text_error(format!("Failed to load taxonomy: {}", e)))
        .and_then(ok)
}

// ── commands/goal.rs ────────────────────────────────────────────────────────
// The desktop's goal-summaries window event only refreshes other windows'
// caches; this app has no other window, so it is not sent.

fn get_goals(context: &CoreContext) -> HostResult {
    context.goal_service.get_goals().map_err(text).and_then(ok)
}

async fn create_goal(context: &CoreContext, args: &Args) -> HostResult {
    let mut goal: NewGoal = args.get("goal")?;
    goal.currency = Some(context.base_currency());
    context
        .goal_service
        .create_goal(goal)
        .await
        .map_err(text)
        .and_then(ok)
}

async fn update_goal(context: &CoreContext, args: &Args) -> HostResult {
    let mut goal: GoalUpdate = args.get("goal")?;
    goal.goal.currency = Some(context.base_currency());
    context
        .goal_service
        .update_goal(goal)
        .await
        .map_err(text)
        .and_then(ok)
}

fn get_goal_funding(context: &CoreContext, args: &Args) -> HostResult {
    let goal_id: String = args.get("goalId")?;
    context
        .goal_service
        .get_goal_funding(&goal_id)
        .map_err(text)
        .and_then(ok)
}

async fn save_goal_funding(context: &CoreContext, args: &Args) -> HostResult {
    let goal_id: String = args.get("goalId")?;
    let rules: Vec<GoalFundingRuleInput> = args.get("rules")?;
    let result = context
        .goal_service
        .save_goal_funding(&goal_id, rules)
        .await
        .map_err(text)?;
    // As the desktop does, refresh the stored summary and only log a failure.
    if let Err(error) = context.goal_service.refresh_goal_summary(&goal_id).await {
        log::warn!(
            "Failed to refresh goal summary after save for {goal_id} ({})",
            wealthfolio_core::goals::summary_refresh_error_kind(&error)
        );
    }
    ok(result)
}

// ── commands/activity.rs ────────────────────────────────────────────────────

async fn search_activities(context: &CoreContext, args: &Args) -> HostResult {
    let page: i64 = args.get("page")?;
    let page_size: i64 = args.get("pageSize")?;
    let account_id_filter: Option<Vec<String>> = args.opt("accountIdFilter")?;
    let activity_type_filter: Option<Vec<String>> = args.opt("activityTypeFilter")?;
    let asset_id_keyword: Option<String> = args.opt("assetIdKeyword")?;
    let sort: Option<Sort> = args.opt("sort")?;
    let needs_review_filter: Option<bool> = args.opt("needsReviewFilter")?;
    let date_from = parse_date(args.opt("dateFrom")?, "Invalid date_from format")?;
    let date_to = parse_date(args.opt("dateTo")?, "Invalid date_to format")?;
    let instrument_type_filter: Option<Vec<String>> = args.opt("instrumentTypeFilter")?;
    let activity_id_filter: Option<Vec<String>> = args.opt("activityIdFilter")?;
    let include_cash_balances: Option<bool> = args.opt("includeCashBalances")?;

    let tz = parse_user_timezone_or_default(&context.timezone());
    let (date_from_utc, date_to_utc_exclusive) =
        local_date_range_utc_bounds(date_from, date_to, tz).map_err(text)?;
    let service = &context.activity_service;
    let mut response = service
        .search_activities_in_utc_range(
            page,
            page_size,
            account_id_filter,
            activity_type_filter,
            asset_id_keyword,
            sort,
            needs_review_filter,
            date_from_utc,
            date_to_utc_exclusive,
            instrument_type_filter,
            activity_id_filter,
        )
        .map_err(code)?;
    if include_cash_balances.unwrap_or(false) {
        service
            .attach_cash_balances(&mut response)
            .await
            .map_err(code)?;
    }
    ok(response)
}

async fn create_activity(context: &CoreContext, args: &Args) -> HostResult {
    let activity: NewActivity = args.get("activity")?;
    context
        .activity_service
        .create_activity(activity)
        .await
        .map_err(code)
        .and_then(ok)
}

async fn update_activity(context: &CoreContext, args: &Args) -> HostResult {
    let activity: ActivityUpdate = args.get("activity")?;
    context
        .activity_service
        .update_activity(activity)
        .await
        .map_err(code)
        .and_then(ok)
}

async fn save_activities(context: &CoreContext, args: &Args) -> HostResult {
    let request: ActivityBulkMutationRequest = args.get("request")?;
    context
        .activity_service
        .bulk_mutate_activities(request)
        .await
        .map_err(code)
        .and_then(ok)
}

// ── commands/alternative_assets.rs ──────────────────────────────────────────

/// `AlternativeHoldingResponse` in the desktop alternative-asset commands.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct AlternativeHoldingResponse {
    id: String,
    kind: String,
    name: String,
    symbol: String,
    currency: String,
    market_value: String,
    purchase_price: Option<String>,
    purchase_date: Option<String>,
    unrealized_gain: Option<String>,
    unrealized_gain_pct: Option<String>,
    valuation_date: String,
    metadata: Option<Value>,
    linked_asset_id: Option<String>,
    notes: Option<String>,
    loan: Option<LoanSummary>,
}

fn get_alternative_holdings(context: &CoreContext) -> HostResult {
    let holdings = context
        .alternative_asset_service
        .get_alternative_holdings()
        .map_err(|e| text_error(format!("Failed to get holdings: {}", e)))?;
    ok(holdings
        .into_iter()
        .map(|h| AlternativeHoldingResponse {
            id: h.id,
            kind: match h.kind {
                AssetKind::Property => "property",
                AssetKind::Vehicle => "vehicle",
                AssetKind::Collectible => "collectible",
                AssetKind::PreciousMetal => "precious",
                AssetKind::Liability => "liability",
                _ => "other",
            }
            .to_string(),
            name: h.name,
            symbol: h.symbol,
            currency: h.currency,
            market_value: h.market_value.to_string(),
            purchase_price: h.purchase_price.map(|p| p.to_string()),
            purchase_date: h.purchase_date.map(|d| d.to_string()),
            unrealized_gain: h.unrealized_gain.map(|g| g.to_string()),
            unrealized_gain_pct: h.unrealized_gain_pct.map(|p| p.to_string()),
            valuation_date: h.valuation_date.to_rfc3339(),
            metadata: h.metadata,
            linked_asset_id: h.linked_asset_id,
            notes: h.notes,
            loan: h.loan,
        })
        .collect::<Vec<_>>())
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use serde_json::{json, Value};
    use wealthfolio_core::accounts::AccountServiceTrait;

    use crate::api::{CoreConfig, WealthfolioCore};
    use crate::secrets::memory::MemorySecretStore;

    struct Host {
        core: Arc<WealthfolioCore>,
        _dir: tempfile::TempDir,
    }

    impl Host {
        fn new() -> Self {
            let dir = tempfile::tempdir().expect("temp dir");
            let core = WealthfolioCore::open_with_secret_store(
                CoreConfig {
                    data_dir: dir.path().to_string_lossy().into_owned(),
                    app_identifier: "com.teymz.wealthfolio.test".into(),
                    profile_id: None,
                    password: None,
                    folder_database: false,
                    market_data_enabled: false,
                },
                Arc::new(MemorySecretStore::default()),
            )
            .expect("core opens on a fresh database");
            Self { core, _dir: dir }
        }

        fn invoke(&self, command: &str, args: Value) -> Value {
            let answer = self.core.handle.block_on(
                self.core
                    .invoke_host_command(command.to_string(), args.to_string()),
            );
            serde_json::from_str(&answer).expect("answer is JSON")
        }

        fn create_account(&self, name: &str) -> Value {
            let answer = self.invoke(
                "create_account",
                json!({ "account": {
                    "name": name,
                    "accountType": "SECURITIES",
                    "group": null,
                    "currency": "USD",
                    "isDefault": false,
                    "isActive": true,
                    "platformId": null,
                    "accountNumber": null,
                    "meta": null,
                    "provider": null,
                    "providerAccountId": null,
                    "trackingMode": "TRANSACTIONS"
                }}),
            );
            answer["ok"].clone()
        }
    }

    #[test]
    fn get_accounts_answers_what_the_desktop_command_serializes() {
        let host = Host::new();
        assert_eq!(host.invoke("get_accounts", json!({})), json!({ "ok": [] }));

        host.create_account("Synthetic brokerage");
        let answer = host.invoke("get_accounts", Value::Null);
        let expected = serde_json::to_value(
            host.core
                .context()
                .expect("core is open")
                .account_service
                .get_non_archived_accounts()
                .expect("accounts load"),
        )
        .expect("accounts serialize");
        assert_eq!(answer, json!({ "ok": expected }));
        let account = &answer["ok"][0];
        for key in [
            "accountType",
            "isActive",
            "isArchived",
            "trackingMode",
            "createdAt",
        ] {
            assert!(account.get(key).is_some(), "missing camelCase key {key}");
        }
        assert!(account.get("account_type").is_none());
    }

    #[test]
    fn create_account_is_seen_by_get_accounts() {
        let host = Host::new();
        let created = host.create_account("Synthetic savings");
        let id = created["id"].as_str().expect("created account has an id");

        let answer = host.invoke("get_accounts", json!({ "includeArchived": true }));
        let accounts = answer["ok"].as_array().expect("an array of accounts");
        assert_eq!(accounts.len(), 1);
        assert_eq!(accounts[0]["id"], id);
        assert_eq!(accounts[0]["name"], "Synthetic savings");
        assert_eq!(accounts[0]["currency"], "USD");
    }

    #[test]
    fn unknown_command_is_not_implemented() {
        let host = Host::new();
        assert_eq!(
            host.invoke("no_such_command", json!({})),
            json!({ "error": "not_implemented" })
        );
    }

    #[test]
    fn missing_required_argument_is_an_error() {
        let host = Host::new();
        let answer = host.invoke("get_holding", json!({ "assetId": "SYNTH" }));
        let error = answer["error"].as_str().expect("a text error");
        assert!(error.starts_with("invalid args `accountId`"), "{error}");
        assert!(answer.get("ok").is_none());

        let answer = host.invoke("get_holdings", json!({ "filter": { "type": "account" } }));
        assert_eq!(
            answer,
            json!({ "error": "accountId required for filter type 'account'" })
        );
    }
}
