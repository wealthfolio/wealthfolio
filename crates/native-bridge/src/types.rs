//! Records and enums that cross the FFI boundary.
//!
//! Core enums and small records are exported as UniFFI *remote* types, so a
//! variant added in the core fails this crate's build instead of drifting.
//! Amounts are `rust_decimal::Decimal`, lowered to their exact decimal string
//! and lifted to `Foundation.Decimal` on the Swift side (see `uniffi.toml`).
//! Calendar dates are ISO `YYYY-MM-DD` strings; instants are RFC 3339 strings.

use std::str::FromStr;

use chrono::NaiveDate;
use rust_decimal::Decimal;
use wealthfolio_core::accounts::TrackingMode;
use wealthfolio_core::activities::ActivityStatus;
use wealthfolio_core::holdings::{BaseGainRatios, HoldingType, MonetaryValue};
use wealthfolio_core::performance::{
    DataQualityStatus, PerformanceAmountsPart, PerformanceFlowKnowledge,
    PerformanceUnclassifiedTransfer,
};
use wealthfolio_core::utils::occ_symbol::{parse_occ_symbol, OptionType};
use wealthfolio_core::valuation::ValuationStatus;

uniffi::custom_type!(Decimal, String, {
    remote,
    lower: |value| value.normalize().to_string(),
    try_lift: |text| Ok(Decimal::from_str(&text)?),
});

#[uniffi::remote(Enum)]
pub enum TrackingMode {
    Transactions,
    Holdings,
    NotSet,
}

#[uniffi::remote(Enum)]
pub enum ValuationStatus {
    Complete,
    PartialUnpriced,
    Unavailable,
}

#[uniffi::remote(Enum)]
pub enum HoldingType {
    Cash,
    Security,
    AlternativeAsset,
}

#[uniffi::remote(Enum)]
pub enum ActivityStatus {
    Posted,
    Pending,
    Draft,
    Void,
}

#[uniffi::remote(Enum)]
pub enum DataQualityStatus {
    Ok,
    Partial,
    NoData,
    NotApplicable,
}

/// An amount in the position's own currency and in the base currency.
#[uniffi::remote(Record)]
pub struct MonetaryValue {
    pub local: Option<Decimal>,
    pub base: Option<Decimal>,
}

/// Which accounts a portfolio read covers.
#[derive(Debug, Clone, PartialEq, uniffi::Enum)]
pub enum PortfolioScope {
    /// Every non-archived account.
    All,
    Account {
        account_id: String,
    },
    Accounts {
        account_ids: Vec<String>,
    },
    /// A saved portfolio's accounts.
    Portfolio {
        portfolio_id: String,
    },
}

impl From<PortfolioScope> for wealthfolio_core::portfolios::AccountScope {
    fn from(scope: PortfolioScope) -> Self {
        match scope {
            PortfolioScope::All => Self::All,
            PortfolioScope::Account { account_id } => Self::Account { account_id },
            PortfolioScope::Accounts { account_ids } => Self::Accounts { account_ids },
            PortfolioScope::Portfolio { portfolio_id } => Self::Portfolio { portfolio_id },
        }
    }
}

// ── Settings ────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct AppSettings {
    pub base_currency: String,
    pub timezone: String,
    /// The theme's id, as the web's theme picker saves it ("signature",
    /// "classic"…). May name a theme this app does not have.
    pub theme_id: String,
    /// "green-up", "red-up" or "red-up-blue-down": which colours gains and
    /// losses take.
    pub gain_colors: String,
    /// "light", "dark" or "system".
    pub theme: String,
    /// "font-sans", "font-serif" or "font-mono".
    pub font: String,
    pub language: String,
    /// "system" or a two-letter region (`US`, `DE`…) whose conventions write
    /// numbers and dates, as the web's Region & formats setting.
    pub formatting_region: String,
    pub onboarding_completed: bool,
    /// "twr" or "irr" (legacy "valueReturn" reads as money-weighted).
    pub default_return_metric: String,
}

/// Fields left `None` are unchanged.
#[derive(Debug, Clone, Default, uniffi::Record)]
pub struct SettingsPatch {
    #[uniffi(default = None)]
    pub base_currency: Option<String>,
    #[uniffi(default = None)]
    pub timezone: Option<String>,
    #[uniffi(default = None)]
    pub theme_id: Option<String>,
    #[uniffi(default = None)]
    pub gain_colors: Option<String>,
    #[uniffi(default = None)]
    pub theme: Option<String>,
    #[uniffi(default = None)]
    pub font: Option<String>,
    #[uniffi(default = None)]
    pub language: Option<String>,
    #[uniffi(default = None)]
    pub formatting_region: Option<String>,
    #[uniffi(default = None)]
    pub onboarding_completed: Option<bool>,
    #[uniffi(default = None)]
    pub default_return_metric: Option<String>,
}

// ── Accounts ────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct AccountRecord {
    pub id: String,
    pub name: String,
    /// SECURITIES, CASH, CREDIT_CARD or CRYPTOCURRENCY.
    pub account_type: String,
    pub group: Option<String>,
    pub currency: String,
    pub is_default: bool,
    pub is_active: bool,
    pub is_archived: bool,
    pub tracking_mode: TrackingMode,
    pub account_number: Option<String>,
    /// Linked to a broker connection; such accounts are edited on desktop.
    pub is_connected: bool,
}

impl From<wealthfolio_core::accounts::Account> for AccountRecord {
    fn from(account: wealthfolio_core::accounts::Account) -> Self {
        Self {
            is_connected: account.provider_account_id.is_some(),
            id: account.id,
            name: account.name,
            account_type: account.account_type,
            group: account.group,
            currency: account.currency,
            is_default: account.is_default,
            is_active: account.is_active,
            is_archived: account.is_archived,
            tracking_mode: account.tracking_mode,
            account_number: account.account_number,
        }
    }
}

/// The fields the native account form edits. `currency` is fixed after
/// creation (the desktop update also drops it).
#[derive(Debug, Clone, uniffi::Record)]
pub struct AccountInput {
    pub name: String,
    pub account_type: String,
    pub group: Option<String>,
    pub currency: String,
    pub is_default: bool,
    pub is_active: bool,
    pub is_archived: bool,
    pub tracking_mode: TrackingMode,
    pub account_number: Option<String>,
}

// ── Valuation ───────────────────────────────────────────────────────────────

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct CurrentValuation {
    pub base_currency: String,
    pub total_value: Decimal,
    pub cash_balance: Decimal,
    pub investment_market_value: Decimal,
    pub holdings_count: u32,
    pub account_count: u32,
    /// Amounts are known subtotals unless this is `Complete`.
    pub value_status: ValuationStatus,
    pub source_data_as_of: Option<String>,
    /// What the value is missing, in the core's words.
    pub notices: Vec<String>,
    pub accounts: Vec<CurrentAccountValue>,
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct CurrentAccountValue {
    pub account_id: String,
    pub account_currency: String,
    pub total_value: Decimal,
    pub total_value_base: Decimal,
    pub investment_market_value_base: Decimal,
    pub fx_rate_to_base: Option<Decimal>,
    /// Of the base amounts.
    pub value_status: ValuationStatus,
    /// Of `total_value`, in the account's own currency.
    pub account_value_status: ValuationStatus,
}

/// One day of a scope's stored valuation, in the base currency.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct ValuationPoint {
    pub date: String,
    pub total_value: Decimal,
    pub net_contribution: Decimal,
    pub cost_basis: Decimal,
    pub cash_balance: Decimal,
    pub investment_market_value: Decimal,
    /// Charts draw a gap where this is not `Complete`.
    pub value_status: ValuationStatus,
}

// ── Performance ─────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum ReturnMethod {
    TimeWeighted,
    MoneyWeighted,
    ReturnOnCost,
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct ReturnPoint {
    pub date: String,
    /// Cumulative return as a fraction (0.05 = 5%).
    pub value: Decimal,
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct ReturnView {
    pub period: Option<Decimal>,
    pub annualized: Option<Decimal>,
    pub series: Vec<ReturnPoint>,
    pub unavailable_reason: Option<String>,
    pub unavailable_reason_code: Option<String>,
}

/// The return a screen shows for the chosen method, with the fallback rule of
/// the web app's `presentedReturn`.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct PresentedReturn {
    pub method: ReturnMethod,
    pub value: Decimal,
    /// Present only when the period spans at least a year.
    pub annualized: Option<Decimal>,
    pub is_fallback: bool,
    pub chosen_unavailable_reason: Option<String>,
    pub chosen_unavailable_reason_code: Option<String>,
}

#[uniffi::remote(Enum)]
pub enum PerformanceFlowKnowledge {
    Confirmed,
    Inferred,
    Missing,
}

#[uniffi::remote(Record)]
pub struct PerformanceAmountsPart {
    pub tracking: TrackingMode,
    pub gain: Decimal,
    pub capital: Decimal,
}

#[uniffi::remote(Record)]
pub struct PerformanceUnclassifiedTransfer {
    pub activity_id: String,
    pub account_id: String,
    pub date: NaiveDate,
    pub amount: Option<Decimal>,
    pub currency: String,
    pub outflow: bool,
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct PerformanceReport {
    pub scope_id: String,
    pub currency: String,
    pub start_date: Option<String>,
    pub end_date: Option<String>,
    /// Gain over the period; `None` when the period's amounts are incomplete.
    pub gain: Option<Decimal>,
    pub presented_return: Option<PresentedReturn>,
    pub time_weighted: ReturnView,
    pub money_weighted: ReturnView,
    pub return_on_cost: ReturnView,
    pub start_value: Option<Decimal>,
    pub end_value: Option<Decimal>,
    pub money_in: Option<Decimal>,
    pub money_out: Option<Decimal>,
    /// The day the amounts open on, when later than the period's start.
    pub amounts_start_date: Option<NaiveDate>,
    pub amounts_gain: Option<Decimal>,
    /// What return on cost divides the gain by.
    pub capital: Option<Decimal>,
    pub flows: PerformanceFlowKnowledge,
    /// A mixed scope's transactions accounts and its holdings accounts.
    pub parts: Vec<PerformanceAmountsPart>,
    /// Transfers that withhold the period's returns until classified.
    pub unclassified_transfers: Vec<PerformanceUnclassifiedTransfer>,
    pub volatility: Option<Decimal>,
    pub max_drawdown: Option<Decimal>,
    pub data_quality: DataQualityStatus,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct AccountPerformance {
    pub account_id: String,
    pub report: PerformanceReport,
}

/// One dashboard account group's performance; `account_ids` as asked.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct GroupPerformance {
    pub account_ids: Vec<String>,
    pub report: PerformanceReport,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum ChartPeriod {
    OneDay,
    OneWeek,
    OneMonth,
    ThreeMonths,
    SixMonths,
    YearToDate,
    OneYear,
    FiveYears,
    All,
}

/// Inclusive calendar dates; both `None` means since inception.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct DateRange {
    pub start_date: Option<String>,
    pub end_date: Option<String>,
}

// ── Holdings ────────────────────────────────────────────────────────────────

/// The contract an option's symbol names.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct OptionContract {
    pub underlying: String,
    pub expiration: NaiveDate,
    pub strike: Decimal,
    pub is_call: bool,
}

#[uniffi::remote(Record)]
pub struct BaseGainRatios {
    pub unrealized: Option<Decimal>,
    pub total_gain: Option<Decimal>,
    pub total_return: Option<Decimal>,
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct HoldingRecord {
    pub id: String,
    pub account_id: String,
    pub holding_type: HoldingType,
    pub is_closed: bool,
    pub asset_id: Option<String>,
    pub symbol: Option<String>,
    pub name: Option<String>,
    pub instrument_type: Option<String>,
    pub exchange_mic: Option<String>,
    pub local_currency: String,
    pub base_currency: String,
    pub quantity: Decimal,
    pub price: Option<Decimal>,
    pub fx_rate: Option<Decimal>,
    pub market_value: MonetaryValue,
    pub cost_basis: Option<MonetaryValue>,
    pub unrealized_gain: Option<MonetaryValue>,
    pub unrealized_gain_pct: Option<Decimal>,
    pub realized_gain: Option<MonetaryValue>,
    pub total_gain: Option<MonetaryValue>,
    pub total_gain_pct: Option<Decimal>,
    pub income: Option<MonetaryValue>,
    pub total_return: Option<MonetaryValue>,
    pub total_return_pct: Option<Decimal>,
    pub day_change: Option<MonetaryValue>,
    pub day_change_pct: Option<Decimal>,
    /// Share of the scope's value, as a fraction.
    pub weight: Option<Decimal>,
    pub as_of_date: String,
    pub source_account_ids: Vec<String>,
    /// Match the base amounts; the `_pct` fields match the local ones.
    pub base_ratios: BaseGainRatios,
    pub option: Option<OptionContract>,
    /// A property, vehicle or other asset the investment screens leave out.
    pub is_alternative: bool,
}

impl From<wealthfolio_core::holdings::Holding> for HoldingRecord {
    fn from(holding: wealthfolio_core::holdings::Holding) -> Self {
        let base_ratios = holding.base_gain_ratios();
        let instrument = holding.instrument;
        let option = instrument
            .as_ref()
            .and_then(|i| parse_occ_symbol(&i.symbol).ok())
            .map(|contract| OptionContract {
                is_call: contract.option_type == OptionType::Call,
                underlying: contract.underlying,
                expiration: contract.expiration,
                strike: contract.strike_price,
            });
        Self {
            base_ratios,
            option,
            is_alternative: holding
                .asset_kind
                .as_ref()
                .is_some_and(|kind| kind.is_alternative()),
            id: holding.id,
            account_id: holding.account_id,
            holding_type: holding.holding_type,
            is_closed: holding.is_closed,
            asset_id: instrument.as_ref().map(|i| i.id.clone()),
            symbol: instrument.as_ref().map(|i| i.symbol.clone()),
            name: instrument.as_ref().and_then(|i| i.name.clone()),
            instrument_type: instrument
                .as_ref()
                .and_then(|i| i.instrument_type.as_ref())
                .map(|t| t.as_db_str().to_string()),
            exchange_mic: instrument.as_ref().and_then(|i| i.exchange_mic.clone()),
            local_currency: holding.local_currency,
            base_currency: holding.base_currency,
            quantity: holding.quantity,
            price: holding.price,
            fx_rate: holding.fx_rate,
            market_value: holding.market_value,
            cost_basis: holding.cost_basis,
            unrealized_gain: holding.unrealized_gain,
            unrealized_gain_pct: holding.unrealized_gain_pct,
            realized_gain: holding.realized_gain,
            total_gain: holding.total_gain,
            total_gain_pct: holding.total_gain_pct,
            income: holding.income,
            total_return: holding.total_return,
            total_return_pct: holding.total_return_pct,
            day_change: holding.day_change,
            day_change_pct: holding.day_change_pct,
            weight: holding.weight,
            as_of_date: holding.as_of_date.to_string(),
            source_account_ids: holding.source_account_ids,
        }
    }
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct HoldingsList {
    pub holdings: Vec<HoldingRecord>,
    /// Accounts whose holdings could not be included yet (still calculating
    /// or unavailable); the screen says so instead of showing a partial total.
    pub incomplete_account_ids: Vec<String>,
    /// One of them will not become available by waiting.
    pub has_unavailable_accounts: bool,
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct PricePoint {
    pub date: String,
    pub close: Decimal,
    pub currency: String,
}

// ── Activities ──────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Default, uniffi::Record)]
pub struct ActivityQuery {
    /// Zero-based.
    pub page: i64,
    pub page_size: i64,
    #[uniffi(default = None)]
    pub account_ids: Option<Vec<String>>,
    #[uniffi(default = None)]
    pub activity_types: Option<Vec<String>>,
    #[uniffi(default = None)]
    pub keyword: Option<String>,
    #[uniffi(default = None)]
    pub date_from: Option<String>,
    #[uniffi(default = None)]
    pub date_to: Option<String>,
    /// Column id as the web app sorts it ("date", "activityType", …).
    #[uniffi(default = None)]
    pub sort_by: Option<String>,
    #[uniffi(default = true)]
    pub sort_descending: bool,
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct ActivityRecord {
    pub id: String,
    pub account_id: String,
    pub account_name: String,
    pub account_currency: String,
    pub asset_id: String,
    pub asset_symbol: String,
    pub asset_name: Option<String>,
    pub instrument_type: Option<String>,
    pub activity_type: String,
    pub subtype: Option<String>,
    pub status: ActivityStatus,
    /// RFC 3339 instant as stored.
    pub date: String,
    pub quantity: Option<Decimal>,
    pub unit_price: Option<Decimal>,
    pub amount: Option<Decimal>,
    pub fee: Option<Decimal>,
    pub tax: Option<Decimal>,
    pub currency: String,
    pub fx_rate: Option<Decimal>,
    pub needs_review: bool,
    pub notes: Option<String>,
}

fn parse_decimal(value: Option<String>) -> Option<Decimal> {
    value.and_then(|text| Decimal::from_str(&text).ok())
}

impl From<wealthfolio_core::activities::ActivityDetails> for ActivityRecord {
    fn from(row: wealthfolio_core::activities::ActivityDetails) -> Self {
        Self {
            id: row.id,
            account_id: row.account_id,
            account_name: row.account_name,
            account_currency: row.account_currency,
            asset_id: row.asset_id,
            asset_symbol: row.asset_symbol,
            asset_name: row.asset_name,
            instrument_type: row.instrument_type,
            activity_type: row.activity_type,
            subtype: row.subtype,
            status: row.status,
            date: row.date,
            quantity: parse_decimal(row.quantity),
            unit_price: parse_decimal(row.unit_price),
            amount: parse_decimal(row.amount),
            fee: parse_decimal(row.fee),
            tax: parse_decimal(row.tax),
            currency: row.currency,
            fx_rate: parse_decimal(row.fx_rate),
            needs_review: row.needs_review,
            notes: row.comment,
        }
    }
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct ActivityPage {
    pub activities: Vec<ActivityRecord>,
    pub total_count: i64,
}

/// The asset an activity is about, as chosen in symbol search.
#[derive(Debug, Clone, Default, uniffi::Record)]
pub struct AssetSelection {
    #[uniffi(default = None)]
    pub asset_id: Option<String>,
    #[uniffi(default = None)]
    pub symbol: Option<String>,
    #[uniffi(default = None)]
    pub exchange_mic: Option<String>,
    #[uniffi(default = None)]
    pub name: Option<String>,
    #[uniffi(default = None)]
    pub quote_currency: Option<String>,
    #[uniffi(default = None)]
    pub instrument_type: Option<String>,
    #[uniffi(default = None)]
    pub quote_mode: Option<String>,
    #[uniffi(default = None)]
    pub provider_id: Option<String>,
    #[uniffi(default = None)]
    pub provider_symbol: Option<String>,
}

impl From<AssetSelection> for wealthfolio_core::activities::AssetResolutionInput {
    fn from(asset: AssetSelection) -> Self {
        Self {
            id: asset.asset_id,
            symbol: asset.symbol,
            exchange_mic: asset.exchange_mic,
            kind: None,
            name: asset.name,
            quote_mode: asset.quote_mode,
            quote_ccy: asset.quote_currency,
            instrument_type: asset.instrument_type,
            provider_id: asset.provider_id,
            provider_symbol: asset.provider_symbol,
        }
    }
}

/// An activity as the form edits it. On update, the fields the form shows
/// replace the stored ones: an empty fee or notes clears them, and an empty
/// amount asks the core to calculate a trade's total. An empty subtype, asset,
/// quantity, price, tax or exchange rate keeps the stored value.
#[derive(Debug, Clone, uniffi::Record)]
pub struct ActivityInput {
    pub account_id: String,
    pub activity_type: String,
    #[uniffi(default = None)]
    pub subtype: Option<String>,
    /// `YYYY-MM-DD` (read in the settings timezone) or an RFC 3339 instant. On
    /// update, a day keeps the stored time of day.
    pub activity_date: String,
    #[uniffi(default = None)]
    pub asset: Option<AssetSelection>,
    #[uniffi(default = None)]
    pub quantity: Option<Decimal>,
    #[uniffi(default = None)]
    pub unit_price: Option<Decimal>,
    #[uniffi(default = None)]
    pub amount: Option<Decimal>,
    #[uniffi(default = None)]
    pub fee: Option<Decimal>,
    #[uniffi(default = None)]
    pub tax: Option<Decimal>,
    pub currency: String,
    #[uniffi(default = None)]
    pub fx_rate: Option<Decimal>,
    #[uniffi(default = None)]
    pub notes: Option<String>,
}

/// A trade's total as its edit form shows it.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct TradeTotalRecord {
    /// What the edited numbers add up to; `None` while they are incomplete.
    pub calculated: Option<Decimal>,
    /// The stored total is the user's own, not the calculated one.
    pub stored_is_custom: bool,
}

impl From<wealthfolio_core::activities::TradeTotal> for TradeTotalRecord {
    fn from(total: wealthfolio_core::activities::TradeTotal) -> Self {
        Self {
            calculated: total.calculated,
            stored_is_custom: total.stored_is_custom,
        }
    }
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct SymbolMatch {
    pub symbol: String,
    pub name: String,
    pub exchange: String,
    pub exchange_mic: Option<String>,
    pub quote_type: String,
    pub currency: Option<String>,
    pub provider_id: Option<String>,
    pub provider_symbol: Option<String>,
    pub existing_asset_id: Option<String>,
    pub quote_mode: Option<String>,
}

impl From<wealthfolio_core::quotes::model::SymbolSearchResult> for SymbolMatch {
    fn from(result: wealthfolio_core::quotes::model::SymbolSearchResult) -> Self {
        let name = if result.long_name.trim().is_empty() {
            result.short_name
        } else {
            result.long_name
        };
        Self {
            symbol: result.symbol,
            name,
            exchange: result.exchange,
            exchange_mic: result.exchange_mic,
            quote_type: result.quote_type,
            currency: result.currency,
            provider_id: result.provider_id,
            provider_symbol: result.provider_symbol,
            existing_asset_id: result.existing_asset_id,
            quote_mode: result.quote_mode,
        }
    }
}

impl SymbolMatch {
    pub fn into_selection(self) -> AssetSelection {
        AssetSelection {
            asset_id: self.existing_asset_id,
            symbol: Some(self.symbol),
            exchange_mic: self.exchange_mic,
            name: Some(self.name),
            quote_currency: self.currency,
            instrument_type: None,
            quote_mode: self.quote_mode,
            provider_id: self.provider_id,
            provider_symbol: self.provider_symbol,
        }
    }
}

// ── Market data ─────────────────────────────────────────────────────────────

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct MarketDataProviderStatus {
    pub id: String,
    pub name: String,
    pub enabled: bool,
    pub priority: i32,
    pub requires_api_key: bool,
    pub has_api_key: bool,
    pub asset_count: i64,
    pub error_count: i64,
    pub last_synced_at: Option<String>,
}

impl From<wealthfolio_core::quotes::service::ProviderInfo> for MarketDataProviderStatus {
    fn from(info: wealthfolio_core::quotes::service::ProviderInfo) -> Self {
        Self {
            id: info.id,
            name: info.name,
            enabled: info.enabled,
            priority: info.priority,
            requires_api_key: info.requires_api_key,
            has_api_key: info.has_api_key,
            asset_count: info.asset_count,
            error_count: info.error_count,
            last_synced_at: info.last_synced_at,
        }
    }
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct PortfolioJobSummary {
    pub updated_account_ids: Vec<String>,
    pub failed_account_ids: Vec<String>,
    pub market_sync_failed: bool,
}
