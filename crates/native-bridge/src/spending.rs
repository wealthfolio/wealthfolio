//! The Spending dashboard page. The figures are `wealthfolio_spending`'s
//! dashboard service; this module reads them in the settings' currency and
//! timezone and turns its `f64` amounts into decimals.

use chrono::NaiveDate;
use rust_decimal::Decimal;
use wealthfolio_core::portfolio::dashboard_period::{CalendarMonth, DayRange, SpendingPeriod};
use wealthfolio_spending::dashboard::{
    self as spending, BudgetStatus, CategoryBudgetStatus, EventPhase, SpendingCategoryKind,
    SpendingGroupKind,
};

use crate::api::WealthfolioCore;
use crate::dashboard::amount;
use crate::error::{BridgeError, BridgeResult};

impl From<anyhow::Error> for BridgeError {
    fn from(error: anyhow::Error) -> Self {
        Self::Core {
            code: "SPENDING_UNAVAILABLE".to_string(),
            message: error.to_string(),
        }
    }
}

fn count(value: usize) -> u32 {
    u32::try_from(value).unwrap_or(u32::MAX)
}

// ── Overview ────────────────────────────────────────────────────────────────

/// One bar of the chart: a day, a week or a month.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct SpendingBar {
    /// First day of the day, week or month; it names the bar.
    pub start: NaiveDate,
    /// The days it covers within the period.
    pub from: NaiveDate,
    pub to: NaiveDate,
    pub amount: Decimal,
    pub is_future: bool,
}

impl From<spending::SpendingBar> for SpendingBar {
    fn from(bar: spending::SpendingBar) -> Self {
        Self {
            start: bar.start,
            from: bar.from,
            to: bar.to,
            amount: amount(bar.amount),
            is_future: bar.is_future,
        }
    }
}

/// Bars at the same position in the period and in the one before.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct ComparedSpendingBars {
    pub current: Option<SpendingBar>,
    pub prior: Option<SpendingBar>,
    /// `None` where either has no bar, or the day has not come yet.
    pub difference: Option<Decimal>,
}

/// Spending against the period before.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct SpendingChange {
    /// Spent in the period before.
    pub prior: Decimal,
    pub amount: Decimal,
    /// `None` when the period before is too small to divide by.
    pub ratio: Option<Decimal>,
    pub is_about_the_same: bool,
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct CashFlow {
    pub income: Decimal,
    pub spending: Decimal,
    /// Moved to savings less brought back; `None` when neither happened.
    pub net_saved: Option<Decimal>,
    pub net: Decimal,
}

#[uniffi::remote(Enum)]
pub enum SpendingCategoryKind {
    Category,
    Uncategorized,
    Savings,
}

#[uniffi::remote(Enum)]
pub enum SpendingGroupKind {
    Budget,
    Savings,
    Other,
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct SpendingCategoryAmount {
    pub kind: SpendingCategoryKind,
    pub category_id: String,
    /// Empty for the kinds a client names.
    pub name: String,
    pub color: Option<String>,
    pub icon: Option<String>,
    pub amount: Decimal,
    /// Fraction of everything spent and saved.
    pub share: Decimal,
    pub transaction_count: u32,
}

impl From<spending::CategoryAmount> for SpendingCategoryAmount {
    fn from(row: spending::CategoryAmount) -> Self {
        Self {
            kind: row.kind,
            category_id: row.category_id,
            name: row.name,
            color: row.color,
            icon: row.icon,
            amount: amount(row.amount),
            share: amount(row.share),
            transaction_count: count(row.transaction_count),
        }
    }
}

/// Categories listed under their budget group.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct SpendingCategoryGroup {
    pub kind: SpendingGroupKind,
    pub id: String,
    /// Empty for the kinds a client names.
    pub name: String,
    pub color: Option<String>,
    pub amount: Decimal,
    pub share: Decimal,
    pub categories: Vec<SpendingCategoryAmount>,
}

/// The headline, chart and breakdown of a period.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct SpendingOverview {
    pub currency: String,
    /// Accounts included in Spending. Without any, every figure is zero.
    pub account_count: u32,
    pub excluded_category_count: u32,
    pub total: Decimal,
    /// `None` when nothing was spent in the period before.
    pub change: Option<SpendingChange>,
    /// The period before could not be read; there is nothing to compare with.
    pub prior_failed: bool,
    pub cash_flow: CashFlow,
    pub bars: Vec<SpendingBar>,
    /// Average of the bars with spending.
    pub average: Option<Decimal>,
    pub comparison: Vec<ComparedSpendingBars>,
    /// Everything spent and saved.
    pub distribution_total: Decimal,
    /// Largest first.
    pub categories: Vec<SpendingCategoryAmount>,
    /// Empty when no category here belongs to a budget group.
    pub groups: Vec<SpendingCategoryGroup>,
    /// Set when spending is well above the period before, as a ratio.
    pub above_prior: Option<Decimal>,
    pub uncategorized_count: u32,
    pub uncategorized_amount: Decimal,
    pub has_no_rules: bool,
}

impl From<spending::SpendingOverview> for SpendingOverview {
    fn from(overview: spending::SpendingOverview) -> Self {
        let (flow, signals) = (overview.cash_flow, overview.signals);
        Self {
            currency: overview.currency,
            account_count: count(overview.account_count),
            excluded_category_count: count(overview.excluded_category_count),
            total: amount(overview.total),
            change: overview.change.map(|change| SpendingChange {
                prior: amount(change.prior),
                amount: amount(change.amount),
                ratio: change.ratio.map(amount),
                is_about_the_same: change.is_about_the_same,
            }),
            prior_failed: overview.prior_failed,
            cash_flow: CashFlow {
                income: amount(flow.income),
                spending: amount(flow.spending),
                net_saved: flow.net_saved.map(amount),
                net: amount(flow.net),
            },
            bars: overview.bars.into_iter().map(Into::into).collect(),
            average: overview.average.map(amount),
            comparison: overview
                .comparison
                .into_iter()
                .map(|bars| ComparedSpendingBars {
                    difference: bars.difference().map(amount),
                    current: bars.current.map(Into::into),
                    prior: bars.prior.map(Into::into),
                })
                .collect(),
            distribution_total: amount(overview.distribution.total),
            categories: overview
                .distribution
                .categories
                .into_iter()
                .map(Into::into)
                .collect(),
            groups: overview
                .distribution
                .groups
                .into_iter()
                .map(|group| SpendingCategoryGroup {
                    kind: group.kind,
                    id: group.id,
                    name: group.name,
                    color: group.color,
                    amount: amount(group.amount),
                    share: amount(group.share),
                    categories: group.categories.into_iter().map(Into::into).collect(),
                })
                .collect(),
            above_prior: signals.above_prior.map(amount),
            uncategorized_count: count(signals.uncategorized_count),
            uncategorized_amount: amount(signals.uncategorized_amount),
            has_no_rules: signals.has_no_rules,
        }
    }
}

// ── Budget ──────────────────────────────────────────────────────────────────

#[uniffi::remote(Enum)]
pub enum BudgetStatus {
    OnTrack,
    TrendingHigh,
    Over,
}

#[uniffi::remote(Enum)]
pub enum CategoryBudgetStatus {
    Ok,
    NearLimit,
    Over,
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct BudgetForecast {
    pub amount: Decimal,
    /// Positive when the month is heading over budget.
    pub over_by: Decimal,
    /// Based on the last three months rather than on this month's pace.
    pub uses_history: bool,
    /// Far enough over budget to lead the card.
    pub is_headline: bool,
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct CategoryBudget {
    pub category_id: String,
    pub name: String,
    pub color: Option<String>,
    pub icon: Option<String>,
    pub target: Decimal,
    pub spent: Decimal,
    /// Spent over target.
    pub ratio: Decimal,
    /// Left of the target, or over it when `status` is `Over`.
    pub difference: Decimal,
    pub status: CategoryBudgetStatus,
}

/// A month's spending against its budget.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct BudgetCard {
    pub month: CalendarMonth,
    /// The months either side, for stepping; no budget page goes past this one.
    pub previous_month: Option<CalendarMonth>,
    pub next_month: Option<CalendarMonth>,
    pub is_current_month: bool,
    /// Days covered so far; the whole month once it is over.
    pub day: u32,
    pub days_in_month: u32,
    pub currency: String,
    /// Zero when the month has no budget.
    pub target: Decimal,
    pub spent: Decimal,
    pub status: BudgetStatus,
    pub remaining: Decimal,
    pub over_by: Decimal,
    /// Spent beyond the usual pace by this day; negative when under it.
    pub pace_gap: Decimal,
    /// `None` for a past month, or too early in the month to tell.
    pub forecast: Option<BudgetForecast>,
    /// Spent by the end of each day so far, from day 1.
    pub spent_by_day: Vec<Decimal>,
    /// The budget's usual pace on each day of the month, from day 1.
    pub pace_by_day: Vec<Decimal>,
    /// Categories with a budget, the most used first.
    pub categories: Vec<CategoryBudget>,
}

fn budget_card(card: spending::BudgetCard) -> BudgetCard {
    BudgetCard {
        month: card.month,
        previous_month: card.month.plus(-1),
        next_month: card.month.plus(1).filter(|_| !card.is_current_month),
        is_current_month: card.is_current_month,
        day: card.day,
        days_in_month: card.days_in_month,
        currency: card.currency,
        target: amount(card.target),
        spent: amount(card.spent),
        status: card.status,
        remaining: amount(card.remaining),
        over_by: amount(card.over_by),
        pace_gap: amount(card.pace_gap),
        forecast: card.forecast.map(|forecast| BudgetForecast {
            amount: amount(forecast.amount),
            over_by: amount(forecast.over_by),
            uses_history: forecast.uses_history,
            is_headline: forecast.is_headline,
        }),
        spent_by_day: card.spent_by_day.into_iter().map(amount).collect(),
        pace_by_day: card.pace_by_day.into_iter().map(amount).collect(),
        categories: card
            .categories
            .into_iter()
            .map(|category| CategoryBudget {
                category_id: category.category_id,
                name: category.name,
                color: category.color,
                icon: category.icon,
                target: amount(category.target),
                spent: amount(category.spent),
                ratio: amount(category.ratio),
                difference: amount(category.difference),
                status: category.status,
            })
            .collect(),
    }
}

// ── Recent activity ─────────────────────────────────────────────────────────

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct SpendingActivityCategory {
    pub id: String,
    pub name: String,
    pub color: Option<String>,
    pub icon: Option<String>,
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct SpendingActivity {
    pub activity_id: String,
    pub day: NaiveDate,
    pub payee: Option<String>,
    /// Never negative; `is_outflow` gives the direction.
    pub amount: Decimal,
    pub currency: String,
    pub is_outflow: bool,
    pub category: Option<SpendingActivityCategory>,
    pub needs_review: bool,
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct RecentSpending {
    /// Newest first.
    pub activities: Vec<SpendingActivity>,
    pub uncategorized_count: u32,
}

// ── Event ───────────────────────────────────────────────────────────────────

#[uniffi::remote(Enum)]
pub enum EventPhase {
    Active { day: i64, days_left: i64 },
    Upcoming { days_until: i64 },
    Recent { days_since: i64 },
    Past,
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct SpendingEventCategory {
    /// `None` for uncategorized spending.
    pub category_id: Option<String>,
    pub name: String,
    pub color: Option<String>,
    pub icon: Option<String>,
    pub amount: Decimal,
}

/// The event that matters most in a period.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct SpendingEvent {
    pub event_id: String,
    pub name: String,
    pub start: NaiveDate,
    pub end: NaiveDate,
    pub total_days: i64,
    pub phase: EventPhase,
    pub currency: String,
    pub spent: Decimal,
    pub transaction_count: u32,
    pub per_day: Decimal,
    /// Spending over what the same number of days usually costs.
    pub typical_multiple: Option<Decimal>,
    /// The two largest.
    pub top_categories: Vec<SpendingEventCategory>,
}

fn event(card: spending::EventCard) -> SpendingEvent {
    SpendingEvent {
        event_id: card.event_id,
        name: card.name,
        start: card.start,
        end: card.end,
        total_days: card.total_days,
        phase: card.phase,
        currency: card.currency,
        spent: amount(card.spent),
        transaction_count: count(card.transaction_count),
        per_day: amount(card.per_day),
        typical_multiple: card.typical_multiple.map(amount),
        top_categories: card
            .top_categories
            .into_iter()
            .map(|category| SpendingEventCategory {
                category_id: category.category_id,
                name: category.name,
                color: category.color,
                icon: category.icon,
                amount: amount(category.amount),
            })
            .collect(),
    }
}

#[uniffi::export(async_runtime = "tokio")]
impl WealthfolioCore {
    /// Whether Spending is turned on; its page and actions show only then.
    pub async fn is_spending_enabled(&self) -> BridgeResult<bool> {
        self.run(
            |context| async move { Ok(context.spending_dashboard.settings.get().await?.enabled) },
        )
        .await
    }

    pub async fn get_spending_overview(
        &self,
        period: SpendingPeriod,
    ) -> BridgeResult<SpendingOverview> {
        self.run(move |context| async move {
            let overview = context
                .spending_dashboard
                .overview(
                    &period,
                    context.today(),
                    &context.timezone(),
                    &context.base_currency(),
                )
                .await?;
            Ok(overview.into())
        })
        .await
    }

    pub async fn get_budget_card(&self, month: CalendarMonth) -> BridgeResult<BudgetCard> {
        self.run(move |context| async move {
            let card = context
                .spending_dashboard
                .budget_card(
                    month,
                    context.today(),
                    &context.timezone(),
                    &context.base_currency(),
                )
                .await?;
            Ok(budget_card(card))
        })
        .await
    }

    pub async fn get_recent_spending(&self, range: DayRange) -> BridgeResult<RecentSpending> {
        self.run(move |context| async move {
            let recent = context
                .spending_dashboard
                .recent(range, &context.timezone())
                .await?;
            Ok(RecentSpending {
                activities: recent
                    .activities
                    .into_iter()
                    .map(|row| SpendingActivity {
                        activity_id: row.activity_id,
                        day: row.day,
                        payee: row.payee,
                        amount: amount(row.amount),
                        currency: row.currency,
                        is_outflow: row.is_outflow,
                        category: row.category.map(|category| SpendingActivityCategory {
                            id: category.id,
                            name: category.name,
                            color: category.color,
                            icon: category.icon,
                        }),
                        needs_review: row.needs_review,
                    })
                    .collect(),
                uncategorized_count: count(recent.uncategorized_count),
            })
        })
        .await
    }

    /// `None` when the period has no event.
    pub async fn get_spending_event(&self, range: DayRange) -> BridgeResult<Option<SpendingEvent>> {
        self.run(move |context| async move {
            let card = context
                .spending_dashboard
                .event(
                    range,
                    context.today(),
                    &context.timezone(),
                    &context.base_currency(),
                )
                .await?;
            Ok(card.map(event))
        })
        .await
    }
}
