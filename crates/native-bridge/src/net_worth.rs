//! The Net Worth page: the balance sheet, what a period changed in it, how it
//! adds up, and what needs attention. The rules are the core's
//! (`net_worth_analysis`); this module reads the data and converts it.

use std::collections::BTreeSet;

use chrono::NaiveDate;
use rust_decimal::Decimal;
use wealthfolio_core::accounts::AccountServiceTrait;
use wealthfolio_core::assets::{
    AlternativeAssetServiceTrait, AlternativeHolding, AssetKind, LinkLiabilityRequest,
};
use wealthfolio_core::fx::FxConversionIssue;
use wealthfolio_core::holdings::HoldingType;
use wealthfolio_core::portfolio::allocation::{AllocationServiceTrait, CategoryAllocation};
use wealthfolio_core::portfolio::dashboard_period::{DayRange, PeriodLabel, PortfolioPeriod};
use wealthfolio_core::portfolio::net_worth::net_worth_analysis::{
    self as analysis, FlowNodeKind, MonthlyChange, NetWorthMomentum, NetWorthPace, PaceDriver,
    PaceDriverKind, ValueChange,
};
use wealthfolio_core::portfolio::net_worth::{
    BreakdownItem, NetWorthHistoryPoint, NetWorthResponse, NetWorthServiceTrait,
};
use wealthfolio_core::portfolios::AccountScope;
use wealthfolio_core::valuation::ValuationStatus;

use crate::api::{current_valuation, resolve_holdings_scope, WealthfolioCore, ALL_TIME_START};
use crate::context::CoreContext;
use crate::error::BridgeResult;
use crate::types::PortfolioScope;

// ── Balance sheet ───────────────────────────────────────────────────────────

/// What an item of a category opens.
#[derive(Debug, Clone, PartialEq, uniffi::Enum)]
pub enum NetWorthItemTarget {
    Account { account_id: String },
    Asset { asset_id: String },
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct NetWorthItem {
    pub name: String,
    pub value: Decimal,
    /// Fraction of its category.
    pub share: Decimal,
    pub target: Option<NetWorthItemTarget>,
}

/// One row of the breakdown: a category of assets, or one liability.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct NetWorthRow {
    /// Names the row in a period's changes and trends; `None` for a liability
    /// without history.
    pub key: Option<String>,
    /// The core's category key (`investments`, `cash`, `properties`, …).
    pub category: String,
    /// The category's fallback label, or the liability's own name.
    pub name: String,
    pub value: Decimal,
    /// Fraction of all assets, or of all liabilities.
    pub share: Decimal,
    pub items: Vec<NetWorthItem>,
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct StaleValuation {
    pub asset_id: String,
    pub name: Option<String>,
    pub days: i64,
}

/// `get_net_worth` as of today, in the base currency.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct NetWorthSummary {
    pub date: NaiveDate,
    pub currency: String,
    pub net_worth: Decimal,
    pub total_assets: Decimal,
    pub total_liabilities: Decimal,
    pub assets: Vec<NetWorthRow>,
    pub liabilities: Vec<NetWorthRow>,
    /// Totals are known subtotals unless this is `Complete`.
    pub value_status: ValuationStatus,
    /// Values older than 90 days.
    pub stale_assets: Vec<StaleValuation>,
    pub missing_rates: Vec<CurrencyPair>,
}

/// A conversion no exchange rate was found for.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, uniffi::Record)]
pub struct CurrencyPair {
    pub from: String,
    pub to: String,
}

fn missing_rates<'a>(issues: impl IntoIterator<Item = &'a FxConversionIssue>) -> Vec<CurrencyPair> {
    let pairs: BTreeSet<_> = issues
        .into_iter()
        .map(|issue| CurrencyPair {
            from: issue.from_currency.clone(),
            to: issue.to_currency.clone(),
        })
        .collect();
    pairs.into_iter().collect()
}

/// Cash and credit card items are accounts, `CASH:<account>`; others are assets.
fn item_target(id: &str) -> NetWorthItemTarget {
    match id
        .strip_prefix("CASH:")
        .or_else(|| id.strip_prefix("CREDIT_CARD:"))
    {
        Some(account_id) => NetWorthItemTarget::Account {
            account_id: account_id.to_string(),
        },
        None => NetWorthItemTarget::Asset {
            asset_id: id.to_string(),
        },
    }
}

fn items(children: Vec<BreakdownItem>, total: Decimal) -> Vec<NetWorthItem> {
    children
        .into_iter()
        .map(|item| NetWorthItem {
            share: analysis::share_of(item.value, total),
            target: item.asset_id.as_deref().map(item_target),
            name: item.name,
            value: item.value,
        })
        .collect()
}

fn summary(response: NetWorthResponse) -> NetWorthSummary {
    let (assets, liabilities) = (response.assets, response.liabilities);
    NetWorthSummary {
        date: response.date,
        currency: response.currency,
        net_worth: response.net_worth,
        total_assets: assets.total,
        total_liabilities: liabilities.total,
        assets: assets
            .breakdown
            .into_iter()
            .map(|row| NetWorthRow {
                key: Some(row.category.clone()),
                share: analysis::share_of(row.value, assets.total),
                items: items(row.children, row.value),
                category: row.category,
                name: row.name,
                value: row.value,
            })
            .collect(),
        liabilities: liabilities
            .breakdown
            .into_iter()
            .map(|row| NetWorthRow {
                share: analysis::share_of(row.value, liabilities.total),
                // A liability is one item, with a page of its own.
                items: row
                    .asset_id
                    .as_deref()
                    .map(|id| NetWorthItem {
                        name: row.name.clone(),
                        value: row.value,
                        share: Decimal::ONE,
                        target: Some(item_target(id)),
                    })
                    .into_iter()
                    .collect(),
                key: row.asset_id,
                category: row.category,
                name: row.name,
                value: row.value,
            })
            .collect(),
        value_status: response.value_status,
        stale_assets: response
            .stale_assets
            .into_iter()
            .map(|asset| StaleValuation {
                asset_id: asset.asset_id,
                name: asset.name,
                days: asset.days_stale,
            })
            .collect(),
        missing_rates: missing_rates(&response.missing_fx),
    }
}

// ── A period ────────────────────────────────────────────────────────────────

/// One day of net worth history, in the base currency.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct NetWorthPoint {
    pub date: NaiveDate,
    pub net_worth: Decimal,
    pub total_assets: Decimal,
    pub total_liabilities: Decimal,
    /// Charts draw a gap where this is not `Complete`.
    pub value_status: ValuationStatus,
}

#[uniffi::remote(Record)]
pub struct ValueChange {
    pub amount: Decimal,
    pub ratio: Option<Decimal>,
    pub is_new: bool,
}

#[uniffi::remote(Enum)]
pub enum PaceDriverKind {
    Investments,
    OtherAssets,
    Contributions,
    Debt,
}

#[uniffi::remote(Record)]
pub struct PaceDriver {
    pub kind: PaceDriverKind,
    pub amount: Decimal,
    pub per_month: Decimal,
}

#[uniffi::remote(Record)]
pub struct NetWorthPace {
    pub start_date: NaiveDate,
    pub change: Decimal,
    pub per_month: Decimal,
    pub drivers: Vec<PaceDriver>,
    pub trailing_year_multiple: Option<Decimal>,
}

#[uniffi::remote(Record)]
pub struct MonthlyChange {
    pub month: String,
    pub amount: Decimal,
    pub is_current: bool,
}

#[uniffi::remote(Record)]
pub struct NetWorthMomentum {
    pub change: Decimal,
    pub prior_change: Option<Decimal>,
    pub ahead_by: Option<Decimal>,
    pub months: Vec<MonthlyChange>,
}

/// Change of one breakdown row over the period.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct NetWorthRowChange {
    pub key: String,
    pub change: ValueChange,
}

/// Net worth over a period. Changes, pace and momentum are missing when a day
/// of the history is incomplete: bridging a gap would read as growth.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct NetWorthHistory {
    pub points: Vec<NetWorthPoint>,
    pub change: Option<ValueChange>,
    pub rows: Vec<NetWorthRowChange>,
    pub pace: Option<NetWorthPace>,
    /// `None` for the whole history, which has no period before it.
    pub momentum: Option<NetWorthMomentum>,
    pub is_complete: bool,
    pub missing_rates: Vec<CurrencyPair>,
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct NetWorthTrendPoint {
    pub date: NaiveDate,
    pub value: Decimal,
}

async fn history(
    context: &CoreContext,
    start: NaiveDate,
    end: NaiveDate,
) -> BridgeResult<Vec<NetWorthHistoryPoint>> {
    Ok(context
        .net_worth_service
        .get_net_worth_history(start, end)
        .await?)
}

/// The days of `history`, which is sorted, that `range` covers.
fn within(history: &[NetWorthHistoryPoint], range: DayRange) -> &[NetWorthHistoryPoint] {
    let start = history.partition_point(|point| point.date < range.from);
    let end = history.partition_point(|point| point.date <= range.to);
    &history[start..end.max(start)]
}

fn row_changes(
    history: &[NetWorthHistoryPoint],
    sheet: &NetWorthResponse,
) -> Vec<NetWorthRowChange> {
    let assets = sheet
        .assets
        .breakdown
        .iter()
        .map(|row| (Some(&row.category), false, None));
    let liabilities = sheet
        .liabilities
        .breakdown
        .iter()
        .map(|row| (row.asset_id.as_ref(), true, row.first_value_date));
    assets
        .chain(liabilities)
        .filter_map(|(key, is_liability, first_value_date)| {
            let key = key?;
            Some(NetWorthRowChange {
                change: analysis::row_change(history, key, is_liability, first_value_date)?,
                key: key.clone(),
            })
        })
        .collect()
}

// ── Flow ────────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum NetWorthFlowNodeKind {
    /// One holding or account.
    Item,
    /// The smaller items of a category folded together.
    SmallerItems {
        count: u32,
    },
    /// What a category holds beyond its listed items.
    Unattributed,
    Category,
    Assets,
    NetWorth,
    Debts,
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct NetWorthFlowNode {
    pub kind: NetWorthFlowNodeKind,
    /// Empty for the kinds a client names.
    pub name: String,
    pub amount: Decimal,
    /// Category the node belongs to; `None` for the totals.
    pub category: Option<String>,
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct NetWorthFlowLink {
    /// Indexes into the diagram's nodes.
    pub source: u32,
    pub target: u32,
    pub amount: Decimal,
    pub category: Option<String>,
}

/// Holdings → categories → assets → net worth and debts.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct NetWorthFlowDiagram {
    pub nodes: Vec<NetWorthFlowNode>,
    pub links: Vec<NetWorthFlowLink>,
}

fn index(value: usize) -> u32 {
    u32::try_from(value).unwrap_or(u32::MAX)
}

fn flow_diagram(flow: analysis::NetWorthFlow) -> NetWorthFlowDiagram {
    NetWorthFlowDiagram {
        nodes: flow
            .nodes
            .into_iter()
            .map(|node| NetWorthFlowNode {
                kind: match node.kind {
                    FlowNodeKind::Item => NetWorthFlowNodeKind::Item,
                    FlowNodeKind::SmallerItems { count } => NetWorthFlowNodeKind::SmallerItems {
                        count: index(count),
                    },
                    FlowNodeKind::Unattributed => NetWorthFlowNodeKind::Unattributed,
                    FlowNodeKind::Category => NetWorthFlowNodeKind::Category,
                    FlowNodeKind::Assets => NetWorthFlowNodeKind::Assets,
                    FlowNodeKind::NetWorth => NetWorthFlowNodeKind::NetWorth,
                    FlowNodeKind::Debts => NetWorthFlowNodeKind::Debts,
                },
                name: node.name,
                amount: node.amount,
                category: node.category,
            })
            .collect(),
        links: flow
            .links
            .into_iter()
            .map(|link| NetWorthFlowLink {
                source: index(link.source),
                target: index(link.target),
                amount: link.amount,
                category: link.category,
            })
            .collect(),
    }
}

// ── Investments by class ────────────────────────────────────────────────────

const ASSET_CLASSES: &str = "asset_classes";

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct InvestmentSubclass {
    pub category_id: String,
    pub name: String,
    pub value: Decimal,
    /// Fraction of all investments.
    pub share: Decimal,
    /// Holds what its class has in no sub-category; named after the class.
    pub is_residual: bool,
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct InvestmentClass {
    pub category_id: String,
    pub name: String,
    pub value: Decimal,
    pub share: Decimal,
    pub subclasses: Vec<InvestmentSubclass>,
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct ClassHolding {
    /// The asset's id, for its page.
    pub asset_id: String,
    pub symbol: String,
    pub name: Option<String>,
    pub exchange_mic: Option<String>,
    pub instrument_type: Option<String>,
    pub is_cash: bool,
    pub quantity: Decimal,
    /// The part of the holding in the class, in the base currency.
    pub value: Decimal,
    pub share: Decimal,
}

fn fraction(percentage: Decimal) -> Decimal {
    percentage / Decimal::ONE_HUNDRED
}

fn investment_class(category: CategoryAllocation) -> InvestmentClass {
    InvestmentClass {
        category_id: category.category_id,
        name: category.category_name,
        value: category.value,
        share: fraction(category.percentage),
        subclasses: category
            .children
            .into_iter()
            .map(|child| InvestmentSubclass {
                category_id: child.category_id,
                name: child.category_name,
                value: child.value,
                share: fraction(child.percentage),
                is_residual: child.is_residual,
            })
            .collect(),
    }
}

// ── Attention ───────────────────────────────────────────────────────────────

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct NamedAsset {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct MortgageLinks {
    /// Mortgages not linked to a property.
    pub unlinked: Vec<NamedAsset>,
    pub properties: Vec<NamedAsset>,
    /// Every liability, to tell a balance from a value.
    pub liability_ids: Vec<String>,
}

fn mortgage_links(holdings: &[AlternativeHolding]) -> MortgageLinks {
    let named = |keep: fn(&AlternativeHolding) -> bool| {
        holdings
            .iter()
            .filter(|holding| keep(holding))
            .map(|holding| NamedAsset {
                id: holding.id.clone(),
                name: holding.name.clone(),
            })
            .collect()
    };
    MortgageLinks {
        unlinked: named(AlternativeHolding::lacks_linked_property),
        properties: named(|holding| holding.kind == AssetKind::Property),
        liability_ids: holdings
            .iter()
            .filter(|holding| holding.kind == AssetKind::Liability)
            .map(|holding| holding.id.clone())
            .collect(),
    }
}

#[uniffi::export(async_runtime = "tokio")]
impl WealthfolioCore {
    /// `get_net_worth` as of today in the settings timezone.
    pub async fn get_net_worth(&self) -> BridgeResult<NetWorthSummary> {
        self.run(|context| async move {
            let response = context
                .net_worth_service
                .get_net_worth(context.today())
                .await?;
            Ok(summary(response))
        })
        .await
    }

    /// `get_net_worth_history` over a period, with the page's readings of it.
    pub async fn get_net_worth_history(
        &self,
        period: PortfolioPeriod,
    ) -> BridgeResult<NetWorthHistory> {
        self.run(move |context| async move {
            let today = context.today();
            let calendar_year = match period.label {
                PeriodLabel::Year(year) => Some(year),
                _ => None,
            };
            // One read covers the period, the one before it and the trailing
            // year. The whole history has no period before.
            let start = period.range.map_or(ALL_TIME_START, |range| {
                analysis::history_start(range, calendar_year)
            });
            let end = period.range.map_or(today, |range| range.to);
            let (long, sheet) = tokio::join!(
                history(&context, start, end),
                context.net_worth_service.get_net_worth(today),
            );
            let long = long?;
            let shown = period.range.map_or(&long[..], |range| within(&long, range));
            Ok(NetWorthHistory {
                points: shown
                    .iter()
                    .map(|point| NetWorthPoint {
                        date: point.date,
                        net_worth: point.net_worth,
                        total_assets: point.total_assets,
                        total_liabilities: point.total_liabilities,
                        value_status: point.value_status,
                    })
                    .collect(),
                change: analysis::net_worth_change(shown),
                // The page shows the balance sheet's own failure.
                rows: sheet.map_or_else(|_| Vec::new(), |sheet| row_changes(shown, &sheet)),
                pace: analysis::net_worth_pace(
                    shown,
                    period.range.is_some().then_some(&long[..]),
                    today,
                ),
                momentum: period
                    .range
                    .and_then(|range| analysis::net_worth_momentum(&long, range, calendar_year)),
                is_complete: shown
                    .iter()
                    .all(|point| point.value_status == ValuationStatus::Complete),
                missing_rates: missing_rates(shown.iter().flat_map(|point| &point.missing_fx)),
            })
        })
        .await
    }

    /// One breakdown row's value on each day of a period, for its detail.
    /// Empty when a day of the period is incomplete.
    pub async fn get_net_worth_trend(
        &self,
        period: PortfolioPeriod,
        key: String,
    ) -> BridgeResult<Vec<NetWorthTrendPoint>> {
        self.run(move |context| async move {
            let (start, end) = period
                .range
                .map_or((ALL_TIME_START, context.today()), |range| {
                    (range.from, range.to)
                });
            let history = history(&context, start, end).await?;
            Ok(analysis::comparable(&history)
                .iter()
                .map(|point| NetWorthTrendPoint {
                    date: point.date,
                    value: analysis::row_value(point, &key),
                })
                .collect())
        })
        .await
    }

    /// The flow diagram; `None` when there are no assets to draw. Investments
    /// fan out by account; without account values they stay one block.
    pub async fn get_net_worth_flow(&self) -> BridgeResult<Option<NetWorthFlowDiagram>> {
        self.run(|context| async move {
            let (sheet, valuation) = tokio::join!(
                context.net_worth_service.get_net_worth(context.today()),
                current_valuation(&context, PortfolioScope::All),
            );
            let investments: Vec<(String, Decimal)> = valuation
                .map(|valuation| valuation.accounts)
                .unwrap_or_default()
                .into_iter()
                .filter(|account| account.investment_market_value_base > Decimal::ZERO)
                .map(|account| (account.account_id, account.investment_market_value_base))
                .collect();
            let ids: Vec<_> = investments.iter().map(|(id, _)| id.clone()).collect();
            let names: std::collections::HashMap<_, _> = context
                .account_service
                .get_accounts_by_ids(&ids)?
                .into_iter()
                .map(|account| (account.id, account.name))
                .collect();
            let investments: Vec<_> = investments
                .into_iter()
                .filter_map(|(id, value)| Some((names.get(&id)?.clone(), value)))
                .collect();
            Ok(analysis::net_worth_flow(&sheet?, &investments).map(flow_diagram))
        })
        .await
    }

    /// `get_portfolio_allocations` of all accounts, as the net worth breakdown
    /// shows its investments: by asset class, without cash.
    pub async fn get_investment_classes(&self) -> BridgeResult<Vec<InvestmentClass>> {
        self.run(|context| async move {
            let resolved = resolve_holdings_scope(&context, &AccountScope::All)?;
            let allocations = context
                .allocation_service
                .get_portfolio_allocations_for_accounts(
                    &resolved.account_ids,
                    &context.base_currency(),
                    &resolved.scope_id,
                )
                .await?;
            Ok(allocations
                .asset_classes
                .without_cash()
                .categories
                .into_iter()
                .map(investment_class)
                .collect())
        })
        .await
    }

    /// `get_holdings_by_allocation` of all accounts, for one asset class or
    /// sub-category.
    pub async fn get_class_holdings(&self, category_id: String) -> BridgeResult<Vec<ClassHolding>> {
        self.run(move |context| async move {
            let resolved = resolve_holdings_scope(&context, &AccountScope::All)?;
            let class = context
                .allocation_service
                .get_holdings_by_allocation_for_accounts(
                    &resolved.account_ids,
                    &context.base_currency(),
                    ASSET_CLASSES,
                    &category_id,
                    &resolved.scope_id,
                )
                .await?;
            Ok(class
                .holdings
                .into_iter()
                .map(|holding| ClassHolding {
                    asset_id: holding.id,
                    symbol: holding.symbol,
                    name: holding.name,
                    exchange_mic: holding.exchange_mic,
                    instrument_type: holding
                        .instrument_type
                        .map(|kind| kind.as_db_str().to_string()),
                    is_cash: holding.holding_type == HoldingType::Cash,
                    quantity: holding.quantity,
                    value: holding.market_value,
                    share: fraction(holding.weight_in_category),
                })
                .collect())
        })
        .await
    }

    /// From `get_alternative_holdings`: the mortgages without a property, and
    /// the properties they could be linked to.
    pub async fn get_mortgage_links(&self) -> BridgeResult<MortgageLinks> {
        self.run(|context| async move {
            Ok(mortgage_links(
                &context
                    .alternative_asset_service
                    .get_alternative_holdings()?,
            ))
        })
        .await
    }

    /// `link_liability`.
    pub async fn link_mortgage(
        &self,
        liability_id: String,
        property_id: String,
    ) -> BridgeResult<()> {
        self.run(move |context| async move {
            context
                .alternative_asset_service
                .link_liability(LinkLiabilityRequest {
                    liability_id,
                    target_asset_id: property_id,
                })
                .await?;
            Ok(())
        })
        .await
    }
}
