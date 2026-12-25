use chrono::{DateTime, NaiveDate, Utc};
use log::warn;
use rust_decimal::Decimal;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use crate::{
    accounts::{account_supports_portfolio_scope, Account, AccountPurpose, AccountServiceTrait},
    assets::{Asset, AssetServiceTrait, InstrumentType},
    errors::Result,
    fx::{currency::normalize_amount, FxConversionIssue, FxServiceTrait},
    portfolio::{
        coordinator::replace_unusable_quotes,
        snapshot::{AccountStateSnapshot, SnapshotServiceTrait},
        valuation::{
            CurrentAccountValuation, CurrentValuationResponse, CurrentValuationSplit,
            CurrentValuationSummary, ValuationStatus,
        },
    },
    quotes::{sync::market_fetch_end_date, LatestQuotePair, QuoteServiceTrait},
    utils::occ_symbol::parse_occ_symbol,
};

const MISSING_ASSET_WARNING: &str =
    "Some asset details are missing, so this value may be incomplete.";
const MISSING_QUOTE_WARNING: &str =
    "Some market prices are missing, so this value may be incomplete.";
const VALUED_AT_COST_WARNING: &str =
    "Some holdings have no market price yet and are valued at their cost.";
const MISSING_FX_WARNING: &str = "Some exchange rates are missing, so the total is unavailable.";

pub struct CurrentAccountValuationService<'a> {
    account_service: &'a dyn AccountServiceTrait,
    snapshot_service: &'a dyn SnapshotServiceTrait,
    asset_service: &'a dyn AssetServiceTrait,
    quote_service: Arc<dyn QuoteServiceTrait>,
    fx_service: &'a dyn FxServiceTrait,
}

impl<'a> CurrentAccountValuationService<'a> {
    pub fn new(
        account_service: &'a dyn AccountServiceTrait,
        snapshot_service: &'a dyn SnapshotServiceTrait,
        asset_service: &'a dyn AssetServiceTrait,
        quote_service: Arc<dyn QuoteServiceTrait>,
        fx_service: &'a dyn FxServiceTrait,
    ) -> Self {
        Self {
            account_service,
            snapshot_service,
            asset_service,
            quote_service,
            fx_service,
        }
    }

    pub async fn get_current_valuation_for_scope(
        &self,
        scope_id: &str,
        account_ids: &[String],
        base_currency: &str,
        latest_snapshot_cutoff: NaiveDate,
        include_accounts: bool,
    ) -> Result<CurrentValuationResponse> {
        self.get_current_valuation_for_scope_at(
            scope_id,
            account_ids,
            base_currency,
            latest_snapshot_cutoff,
            include_accounts,
            crate::utils::clock::now(),
        )
        .await
    }

    pub async fn get_current_valuation_for_scope_at(
        &self,
        scope_id: &str,
        account_ids: &[String],
        base_currency: &str,
        latest_snapshot_cutoff: NaiveDate,
        include_accounts: bool,
        calculated_at: DateTime<Utc>,
    ) -> Result<CurrentValuationResponse> {
        let accounts = self.resolve_requested_accounts(account_ids)?;
        if accounts.is_empty() {
            return Ok(empty_current_valuation_response(
                scope_id,
                base_currency,
                calculated_at,
            ));
        }

        let account_ids: Vec<String> = accounts.iter().map(|account| account.id.clone()).collect();
        let snapshots =
            self.latest_snapshots_with_positions(&account_ids, latest_snapshot_cutoff)?;
        let assets_by_id = self.load_assets_by_id(&snapshots).await?;
        let latest_quote_pairs = self
            .load_latest_quotes(
                &snapshots,
                &assets_by_id,
                latest_snapshot_cutoff,
                calculated_at,
            )
            .await?;
        let mut fx_cache = FxRateCache::new(self.fx_service);

        Ok(calculate_current_valuation_response_from_snapshots(
            scope_id,
            &accounts,
            &snapshots,
            &assets_by_id,
            &latest_quote_pairs,
            base_currency,
            calculated_at,
            include_accounts,
            |from, to| fx_cache.get(from, to),
        ))
    }

    fn resolve_requested_accounts(&self, account_ids: &[String]) -> Result<Vec<Account>> {
        if account_ids.is_empty() {
            return Ok(Vec::new());
        }

        let requested_ids = unique_account_ids(account_ids.iter().cloned());
        let accounts = self.account_service.get_accounts_by_ids(&requested_ids)?;
        Ok(filter_current_valuation_accounts(
            Some(&requested_ids),
            accounts,
        ))
    }

    fn latest_snapshots_with_positions(
        &self,
        account_ids: &[String],
        latest_snapshot_cutoff: NaiveDate,
    ) -> Result<HashMap<String, AccountStateSnapshot>> {
        self.snapshot_service
            .get_latest_snapshots_as_of(account_ids, latest_snapshot_cutoff)
    }

    async fn load_assets_by_id(
        &self,
        snapshots: &HashMap<String, AccountStateSnapshot>,
    ) -> Result<HashMap<String, Asset>> {
        let asset_ids = snapshot_asset_ids(snapshots);
        if asset_ids.is_empty() {
            return Ok(HashMap::new());
        }

        Ok(self
            .asset_service
            .get_assets_by_asset_ids(&asset_ids)
            .await?
            .into_iter()
            .map(|asset| (asset.id.clone(), asset))
            .collect())
    }

    /// Latest usable quote of each held asset. A quote carries its market's day,
    /// which can start before the user's, so the limit is the later of the two.
    async fn load_latest_quotes(
        &self,
        snapshots: &HashMap<String, AccountStateSnapshot>,
        assets_by_id: &HashMap<String, Asset>,
        user_day: NaiveDate,
        now: DateTime<Utc>,
    ) -> Result<HashMap<String, LatestQuotePair>> {
        let mut ids_by_last_day: HashMap<NaiveDate, Vec<String>> = HashMap::new();
        for asset_id in quoted_asset_ids(snapshots, assets_by_id) {
            let last_day = assets_by_id.get(&asset_id).map_or(user_day, |asset| {
                user_day.max(market_fetch_end_date(
                    now,
                    asset.instrument_exchange_mic.as_deref(),
                    asset.instrument_type.as_ref(),
                ))
            });
            ids_by_last_day.entry(last_day).or_default().push(asset_id);
        }

        let mut latest_quotes = HashMap::new();
        for (last_day, asset_ids) in ids_by_last_day {
            let mut quotes = self
                .quote_service
                .get_latest_quotes_as_of(&asset_ids, last_day)?
                .into_iter()
                .map(|(asset_id, latest)| {
                    (
                        asset_id,
                        LatestQuotePair {
                            latest,
                            previous: None,
                        },
                    )
                })
                .collect();
            replace_unusable_quotes(&self.quote_service, &asset_ids, Some(last_day), &mut quotes)
                .await?;
            latest_quotes.extend(quotes);
        }
        Ok(latest_quotes)
    }
}

#[derive(Debug, Clone)]
pub struct CurrentValuationRate {
    pub rate: Decimal,
    pub warning: Option<String>,
}

impl From<Decimal> for CurrentValuationRate {
    fn from(rate: Decimal) -> Self {
        Self {
            rate,
            warning: None,
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub fn calculate_current_valuation_response_from_snapshots<F, R>(
    scope_id: &str,
    accounts: &[Account],
    snapshots: &HashMap<String, AccountStateSnapshot>,
    assets_by_id: &HashMap<String, Asset>,
    latest_quote_pairs: &HashMap<String, LatestQuotePair>,
    base_currency: &str,
    calculated_at: DateTime<Utc>,
    include_accounts: bool,
    mut latest_rate: F,
) -> CurrentValuationResponse
where
    F: FnMut(&str, &str) -> R,
    R: Into<CurrentValuationRate>,
{
    let mut summary = CurrentValuationSummary {
        value_status: ValuationStatus::Complete,
        missing_fx: Vec::new(),
        scope_id: scope_id.to_string(),
        base_currency: base_currency.to_string(),
        cash_balance_base: Decimal::ZERO,
        investment_market_value_base: Decimal::ZERO,
        total_value_base: Decimal::ZERO,
        holdings_count: 0,
        account_count: accounts.len(),
        currency_split: Vec::new(),
        cash_currency_split: Vec::new(),
        source_data_as_of: None,
        calculated_at,
        warnings: Vec::new(),
    };
    let mut currency_base_totals: HashMap<String, Decimal> = HashMap::new();
    let mut cash_base_totals: HashMap<String, Decimal> = HashMap::new();
    let mut cash_local_totals: HashMap<String, Decimal> = HashMap::new();
    let mut account_valuations = Vec::new();

    for account in accounts {
        let computation = match snapshots.get(&account.id) {
            Some(snapshot) => calculate_account_snapshot_valuation_with_contributions(
                account,
                snapshot,
                assets_by_id,
                latest_quote_pairs,
                base_currency,
                calculated_at,
                &mut latest_rate,
            ),
            None => AccountValuationComputation {
                valuation: zero_current_account_valuation(account, base_currency, calculated_at),
                holdings_count: 0,
                currency_base_totals: HashMap::new(),
                cash_base_totals: HashMap::new(),
                cash_local_totals: HashMap::new(),
                summary_warnings: Vec::new(),
            },
        };

        summary.value_status = summary
            .value_status
            .combine(computation.valuation.value_status);
        summary.missing_fx.extend(
            computation
                .valuation
                .missing_fx
                .iter()
                .filter(|issue| issue.to_currency == base_currency)
                .cloned(),
        );
        summary.cash_balance_base += computation.valuation.cash_balance_base;
        summary.investment_market_value_base += computation.valuation.investment_market_value_base;
        summary.total_value_base += computation.valuation.total_value_base;
        summary.holdings_count += computation.holdings_count;
        summary.source_data_as_of = latest_datetime(
            summary.source_data_as_of,
            computation.valuation.source_data_as_of,
        );
        merge_totals(&mut currency_base_totals, computation.currency_base_totals);
        merge_totals(&mut cash_base_totals, computation.cash_base_totals);
        merge_totals(&mut cash_local_totals, computation.cash_local_totals);
        summary.warnings.extend(computation.summary_warnings);

        if include_accounts {
            account_valuations.push(computation.valuation);
        }
    }

    summary.currency_split = build_currency_split(currency_base_totals, summary.total_value_base);
    summary.cash_currency_split = build_cash_currency_split(
        cash_local_totals,
        cash_base_totals,
        summary.cash_balance_base,
    );
    summary.missing_fx.sort();
    summary.missing_fx.dedup();
    summary.warnings.sort();
    summary.warnings.dedup();

    CurrentValuationResponse {
        summary,
        accounts: account_valuations,
    }
}

pub fn filter_current_valuation_accounts(
    requested_ids: Option<&[String]>,
    accounts: Vec<Account>,
) -> Vec<Account> {
    match requested_ids {
        None => accounts
            .into_iter()
            .filter(|account| {
                account_supports_portfolio_scope(account, AccountPurpose::Performance)
                    && account_supports_portfolio_scope(account, AccountPurpose::Holdings)
            })
            .collect(),
        Some(ids) => {
            let accounts_by_id: HashMap<String, Account> = accounts
                .into_iter()
                .map(|account| (account.id.clone(), account))
                .collect();

            ids.iter()
                .filter_map(|account_id| accounts_by_id.get(account_id).cloned())
                .filter(|account| {
                    account_supports_portfolio_scope(account, AccountPurpose::Performance)
                        && account_supports_portfolio_scope(account, AccountPurpose::Holdings)
                })
                .collect()
        }
    }
}

pub fn unique_account_ids(account_ids: impl IntoIterator<Item = String>) -> Vec<String> {
    let mut seen = HashSet::new();
    account_ids
        .into_iter()
        .filter(|account_id| seen.insert(account_id.clone()))
        .collect()
}

struct AccountValuationComputation {
    valuation: CurrentAccountValuation,
    holdings_count: usize,
    currency_base_totals: HashMap<String, Decimal>,
    cash_base_totals: HashMap<String, Decimal>,
    cash_local_totals: HashMap<String, Decimal>,
    summary_warnings: Vec<String>,
}

fn calculate_account_snapshot_valuation_with_contributions<F, R>(
    account: &Account,
    snapshot: &AccountStateSnapshot,
    assets_by_id: &HashMap<String, Asset>,
    latest_quote_pairs: &HashMap<String, LatestQuotePair>,
    base_currency: &str,
    calculated_at: DateTime<Utc>,
    latest_rate: &mut F,
) -> AccountValuationComputation
where
    F: FnMut(&str, &str) -> R,
    R: Into<CurrentValuationRate>,
{
    let mut valuation = zero_current_account_valuation(account, base_currency, calculated_at);
    valuation.source_data_as_of = Some(snapshot_source_data_as_of(snapshot));
    let mut holdings_count = 0;
    let mut currency_base_totals: HashMap<String, Decimal> = HashMap::new();
    let mut cash_base_totals: HashMap<String, Decimal> = HashMap::new();
    let mut cash_local_totals: HashMap<String, Decimal> = HashMap::new();
    let mut summary_warnings = Vec::new();
    let mut account_warnings = Vec::new();
    let mut has_known_base_value = false;
    let mut has_known_account_value = false;

    let account_fx_rate = latest_rate(&account.currency, base_currency).into();
    valuation.fx_rate_to_base = account_fx_rate
        .warning
        .is_none()
        .then_some(account_fx_rate.rate)
        .filter(|rate| *rate > Decimal::ZERO);
    if let Some(warning) = account_fx_rate.warning {
        account_warnings.push(warning);
    }

    for (cash_currency, amount) in &snapshot.cash_balances {
        let (normalized_amount, normalized_cash_currency) =
            normalize_amount(*amount, cash_currency);
        let account_value = converted_amount(
            normalized_amount,
            &mut account_warnings,
            &mut valuation.account_value_status,
            &mut valuation.missing_fx,
            &format!("CASH:{}:{}", account.id, normalized_cash_currency),
            latest_rate,
            normalized_cash_currency,
            &account.currency,
        );
        let base_value = converted_amount(
            normalized_amount,
            &mut summary_warnings,
            &mut valuation.value_status,
            &mut valuation.missing_fx,
            &format!("CASH:{}:{}", account.id, normalized_cash_currency),
            latest_rate,
            normalized_cash_currency,
            base_currency,
        );
        has_known_account_value |= !normalized_amount.is_zero() && account_value.is_some();
        has_known_base_value |= !normalized_amount.is_zero() && base_value.is_some();
        valuation.cash_balance += account_value.unwrap_or_default();
        valuation.cash_balance_base += base_value.unwrap_or_default();

        if !normalized_amount.is_zero() {
            holdings_count += 1;
            add_total(
                &mut currency_base_totals,
                normalized_cash_currency,
                base_value.unwrap_or_default(),
            );
            add_total(
                &mut cash_base_totals,
                normalized_cash_currency,
                base_value.unwrap_or_default(),
            );
            add_total(
                &mut cash_local_totals,
                normalized_cash_currency,
                normalized_amount,
            );
        }
    }

    for (asset_id, position) in &snapshot.positions {
        if position.quantity == Decimal::ZERO || position.is_alternative {
            continue;
        }

        let Some(asset) = assets_by_id.get(asset_id) else {
            warn!(
                "Skipping current valuation for position {} in account {} because asset metadata is missing",
                asset_id, account.id
            );
            valuation.value_status = valuation
                .value_status
                .combine(ValuationStatus::PartialUnpriced);
            valuation.account_value_status = valuation
                .account_value_status
                .combine(ValuationStatus::PartialUnpriced);
            summary_warnings.push(MISSING_ASSET_WARNING.to_string());
            account_warnings.push(MISSING_ASSET_WARNING.to_string());
            continue;
        };
        if asset.is_alternative() {
            continue;
        }
        if is_expired_option_asset(asset, calculated_at.date_naive()) {
            continue;
        }

        let Some(quote_pair) = latest_quote_pairs.get(asset_id) else {
            // No quote yet: the position is worth its book cost in the
            // account currency, as the engine values the day (architecture
            // §4.5). Without a cost, or a rate for it, it stays unpriced, and
            // so does an option contract.
            let (cost, cost_currency) =
                normalize_amount(position.total_cost_basis, &position.currency);
            let book_cost = if asset.instrument_type == Some(InstrumentType::Option) {
                None
            } else {
                // The stored book cost is in the snapshot's currency, which
                // trails a change to the account's until it is recalculated.
                position
                    .cost_basis_account
                    .filter(|_| snapshot.currency == account.currency)
                    .or_else(|| {
                        cost_at_latest_rate(cost, cost_currency, &account.currency, latest_rate)
                    })
            };
            let Some(book_cost) = book_cost.filter(|cost| !cost.is_zero()) else {
                warn!(
                    "Missing latest quote for asset {} in account {}. Current market value treated as zero.",
                    asset_id, account.id
                );
                valuation.value_status = valuation
                    .value_status
                    .combine(ValuationStatus::PartialUnpriced);
                valuation.account_value_status = valuation
                    .account_value_status
                    .combine(ValuationStatus::PartialUnpriced);
                summary_warnings.push(MISSING_QUOTE_WARNING.to_string());
                account_warnings.push(MISSING_QUOTE_WARNING.to_string());
                continue;
            };
            holdings_count += 1;
            // The account's own rate takes it to base, as it does the day's row.
            let book_cost_base = converted_amount(
                book_cost,
                &mut summary_warnings,
                &mut valuation.value_status,
                &mut valuation.missing_fx,
                asset_id,
                latest_rate,
                &account.currency,
                base_currency,
            );
            has_known_account_value = true;
            has_known_base_value |= book_cost_base.is_some();
            valuation.investment_market_value += book_cost;
            valuation.investment_market_value_base += book_cost_base.unwrap_or_default();
            if let Some(value) = book_cost_base {
                add_total(&mut currency_base_totals, cost_currency, value);
            }
            summary_warnings.push(VALUED_AT_COST_WARNING.to_string());
            account_warnings.push(VALUED_AT_COST_WARNING.to_string());
            continue;
        };
        holdings_count += 1;
        // Daily quotes are often stamped at noon UTC of their day, which can be
        // later than now.
        valuation.source_data_as_of = latest_datetime(
            valuation.source_data_as_of,
            Some(quote_pair.latest.timestamp.min(calculated_at)),
        );

        let (normalized_price, normalized_quote_currency) =
            normalize_amount(quote_pair.latest.close, &quote_pair.latest.currency);
        let market_value_quote =
            normalized_price * position.quantity * position.contract_multiplier;
        let market_value_base = converted_amount(
            market_value_quote,
            &mut summary_warnings,
            &mut valuation.value_status,
            &mut valuation.missing_fx,
            asset_id,
            latest_rate,
            normalized_quote_currency,
            base_currency,
        );
        let market_value_account = converted_amount(
            market_value_quote,
            &mut account_warnings,
            &mut valuation.account_value_status,
            &mut valuation.missing_fx,
            asset_id,
            latest_rate,
            normalized_quote_currency,
            &account.currency,
        );
        has_known_account_value |= market_value_account.is_some();
        has_known_base_value |= market_value_base.is_some();
        valuation.investment_market_value += market_value_account.unwrap_or_default();
        valuation.investment_market_value_base += market_value_base.unwrap_or_default();
        if let Some(value) = market_value_base {
            add_total(&mut currency_base_totals, normalized_quote_currency, value);
        }
    }

    if valuation.value_status == ValuationStatus::PartialUnpriced && !has_known_base_value {
        valuation.value_status = ValuationStatus::Unavailable;
    }
    if valuation.account_value_status == ValuationStatus::PartialUnpriced
        && !has_known_account_value
    {
        valuation.account_value_status = ValuationStatus::Unavailable;
    }
    valuation.total_value = valuation.cash_balance + valuation.investment_market_value;
    valuation.total_value_base =
        valuation.cash_balance_base + valuation.investment_market_value_base;
    summary_warnings.sort();
    summary_warnings.dedup();
    account_warnings.sort();
    account_warnings.dedup();
    valuation.missing_fx.sort();
    valuation.missing_fx.dedup();
    valuation.warnings = account_warnings;

    AccountValuationComputation {
        valuation,
        holdings_count,
        currency_base_totals,
        cash_base_totals,
        cash_local_totals,
        summary_warnings,
    }
}

/// A cost in `to` at the latest rate, for a position that stores no book cost
/// in the account currency: `None` without a cost or a usable rate.
fn cost_at_latest_rate<F, R>(
    cost: Decimal,
    from: &str,
    to: &str,
    latest_rate: &mut F,
) -> Option<Decimal>
where
    F: FnMut(&str, &str) -> R,
    R: Into<CurrentValuationRate>,
{
    if cost.is_zero() {
        return None;
    }
    if from == to {
        return Some(cost);
    }
    let lookup = latest_rate(from, to).into();
    (lookup.warning.is_none() && lookup.rate > Decimal::ZERO).then(|| cost * lookup.rate)
}

#[allow(clippy::too_many_arguments)]
fn converted_amount<F, R>(
    amount: Decimal,
    warnings: &mut Vec<String>,
    status: &mut ValuationStatus,
    issues: &mut Vec<FxConversionIssue>,
    item_id: &str,
    latest_rate: &mut F,
    from: &str,
    to: &str,
) -> Option<Decimal>
where
    F: FnMut(&str, &str) -> R,
    R: Into<CurrentValuationRate>,
{
    if amount.is_zero() || from == to {
        return Some(amount);
    }
    let lookup = latest_rate(from, to).into();
    if lookup.warning.is_some() || lookup.rate <= Decimal::ZERO {
        warnings.push(
            lookup
                .warning
                .unwrap_or_else(|| MISSING_FX_WARNING.to_string()),
        );
        *status = ValuationStatus::Unavailable;
        issues.push(FxConversionIssue {
            item_id: item_id.to_string(),
            from_currency: from.to_string(),
            to_currency: to.to_string(),
        });
        None
    } else {
        Some(amount * lookup.rate)
    }
}

fn zero_current_account_valuation(
    account: &Account,
    base_currency: &str,
    calculated_at: DateTime<Utc>,
) -> CurrentAccountValuation {
    CurrentAccountValuation {
        value_status: ValuationStatus::Complete,
        account_value_status: ValuationStatus::Complete,
        missing_fx: Vec::new(),
        account_id: account.id.clone(),
        account_currency: account.currency.clone(),
        base_currency: base_currency.to_string(),
        fx_rate_to_base: (account.currency == base_currency).then_some(Decimal::ONE),
        cash_balance: Decimal::ZERO,
        investment_market_value: Decimal::ZERO,
        total_value: Decimal::ZERO,
        cash_balance_base: Decimal::ZERO,
        investment_market_value_base: Decimal::ZERO,
        total_value_base: Decimal::ZERO,
        source_data_as_of: None,
        calculated_at,
        warnings: Vec::new(),
    }
}

fn snapshot_asset_ids(snapshots: &HashMap<String, AccountStateSnapshot>) -> Vec<String> {
    unique_asset_ids(
        snapshots
            .values()
            .flat_map(|snapshot| snapshot.positions.keys().cloned()),
    )
}

fn quoted_asset_ids(
    snapshots: &HashMap<String, AccountStateSnapshot>,
    assets_by_id: &HashMap<String, Asset>,
) -> Vec<String> {
    unique_asset_ids(snapshots.values().flat_map(|snapshot| {
        snapshot
            .positions
            .iter()
            .filter_map(|(asset_id, position)| {
                if position.quantity == Decimal::ZERO || position.is_alternative {
                    return None;
                }
                let asset = assets_by_id.get(asset_id)?;
                (!asset.is_alternative()).then(|| asset_id.clone())
            })
    }))
}

fn unique_asset_ids(asset_ids: impl IntoIterator<Item = String>) -> Vec<String> {
    let mut seen = HashSet::new();
    asset_ids
        .into_iter()
        .filter(|asset_id| seen.insert(asset_id.clone()))
        .collect()
}

fn empty_current_valuation_response(
    scope_id: &str,
    base_currency: &str,
    calculated_at: DateTime<Utc>,
) -> CurrentValuationResponse {
    CurrentValuationResponse {
        summary: CurrentValuationSummary {
            value_status: ValuationStatus::Complete,
            missing_fx: Vec::new(),
            scope_id: scope_id.to_string(),
            base_currency: base_currency.to_string(),
            cash_balance_base: Decimal::ZERO,
            investment_market_value_base: Decimal::ZERO,
            total_value_base: Decimal::ZERO,
            holdings_count: 0,
            account_count: 0,
            currency_split: Vec::new(),
            cash_currency_split: Vec::new(),
            source_data_as_of: None,
            calculated_at,
            warnings: Vec::new(),
        },
        accounts: Vec::new(),
    }
}

fn add_total(totals: &mut HashMap<String, Decimal>, currency: &str, value: Decimal) {
    totals
        .entry(currency.to_string())
        .and_modify(|total| *total += value)
        .or_insert(value);
}

fn merge_totals(target: &mut HashMap<String, Decimal>, source: HashMap<String, Decimal>) {
    for (currency, value) in source {
        add_total(target, &currency, value);
    }
}

fn build_currency_split(
    totals: HashMap<String, Decimal>,
    total_value_base: Decimal,
) -> Vec<CurrentValuationSplit> {
    let mut rows: Vec<CurrentValuationSplit> = totals
        .into_iter()
        .filter(|(_, value)| !value.is_zero())
        .map(|(currency, value)| CurrentValuationSplit {
            currency,
            value_base: value,
            value_local: None,
            percentage: percentage(value, total_value_base),
        })
        .collect();
    rows.sort_by(|a, b| {
        b.value_base
            .cmp(&a.value_base)
            .then_with(|| a.currency.cmp(&b.currency))
    });
    rows
}

fn build_cash_currency_split(
    cash_local_totals: HashMap<String, Decimal>,
    cash_base_totals: HashMap<String, Decimal>,
    cash_balance_base: Decimal,
) -> Vec<CurrentValuationSplit> {
    let mut rows: Vec<CurrentValuationSplit> = cash_local_totals
        .into_iter()
        .filter(|(_, value)| !value.is_zero())
        .map(|(currency, value)| {
            let base_value = cash_base_totals
                .get(&currency)
                .copied()
                .unwrap_or(Decimal::ZERO);
            CurrentValuationSplit {
                currency,
                value_base: base_value,
                value_local: Some(value),
                percentage: percentage(base_value, cash_balance_base),
            }
        })
        .collect();
    rows.sort_by(|a, b| {
        b.percentage
            .cmp(&a.percentage)
            .then_with(|| a.currency.cmp(&b.currency))
    });
    rows
}

fn percentage(value: Decimal, total: Decimal) -> Decimal {
    if total > Decimal::ZERO {
        ((value / total) * Decimal::from(100)).round_dp(4)
    } else {
        Decimal::ZERO
    }
}

fn latest_datetime(
    current: Option<DateTime<Utc>>,
    candidate: Option<DateTime<Utc>>,
) -> Option<DateTime<Utc>> {
    match (current, candidate) {
        (Some(current), Some(candidate)) => Some(current.max(candidate)),
        (Some(current), None) => Some(current),
        (None, Some(candidate)) => Some(candidate),
        (None, None) => None,
    }
}

fn snapshot_source_data_as_of(snapshot: &AccountStateSnapshot) -> DateTime<Utc> {
    DateTime::<Utc>::from_naive_utc_and_offset(snapshot.calculated_at, Utc)
}

fn is_expired_option_asset(asset: &Asset, today: NaiveDate) -> bool {
    if asset.instrument_type.as_ref() != Some(&InstrumentType::Option) {
        return false;
    }

    let expiration = asset
        .metadata
        .as_ref()
        .and_then(|m| m.get("option"))
        .and_then(|o| o.get("expiration"))
        .and_then(|v| v.as_str())
        .and_then(|s| NaiveDate::parse_from_str(s, "%Y-%m-%d").ok())
        .or_else(|| {
            [
                asset.instrument_symbol.as_deref().unwrap_or_default(),
                asset.display_code.as_deref().unwrap_or_default(),
            ]
            .iter()
            .find_map(|symbol| {
                parse_occ_symbol(symbol)
                    .ok()
                    .map(|parsed| parsed.expiration)
            })
        });

    matches!(expiration, Some(expiration) if expiration < today)
}

struct FxRateCache<'a> {
    fx_service: &'a dyn FxServiceTrait,
    rates: HashMap<(String, String), CurrentValuationRate>,
}

impl<'a> FxRateCache<'a> {
    fn new(fx_service: &'a dyn FxServiceTrait) -> Self {
        Self {
            fx_service,
            rates: HashMap::new(),
        }
    }

    fn get(&mut self, from: &str, to: &str) -> CurrentValuationRate {
        if from == to {
            return Decimal::ONE.into();
        }

        let key = (from.to_string(), to.to_string());
        if let Some(rate) = self.rates.get(&key) {
            return rate.clone();
        }

        let (rate, warning) = match self.fx_service.get_latest_exchange_rate(from, to) {
            Ok(rate) => (rate, None),
            Err(error) => {
                warn!(
                    "Exchange rate unavailable while calculating current valuation from {} to {}: {}",
                    from, to, error
                );
                (Decimal::ZERO, Some(MISSING_FX_WARNING.to_string()))
            }
        };
        let latest_rate = CurrentValuationRate { rate, warning };
        self.rates.insert(key, latest_rate.clone());
        latest_rate
    }
}
