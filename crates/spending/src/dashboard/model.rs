use chrono::NaiveDate;
use wealthfolio_core::portfolio::dashboard_period::CalendarMonth;

/// One bar of the spending chart.
#[derive(Debug, Clone, PartialEq)]
pub struct SpendingBar {
    /// First day of the bar's day, week or month; it names the bar.
    pub start: NaiveDate,
    /// The days it covers within the period shown.
    pub from: NaiveDate,
    pub to: NaiveDate,
    pub amount: f64,
    /// Starts after today, so it has no spending to show yet.
    pub is_future: bool,
}

/// Bars at the same position in the period and in the one before.
#[derive(Debug, Clone, PartialEq)]
pub struct ComparedBars {
    pub current: Option<SpendingBar>,
    pub prior: Option<SpendingBar>,
}

impl ComparedBars {
    /// Spent more (or less) than at this point of the period before. `None`
    /// where either has no bar, or the day has not come yet.
    pub fn difference(&self) -> Option<f64> {
        let current = self.current.as_ref().filter(|bar| !bar.is_future)?;
        Some(current.amount - self.prior.as_ref()?.amount)
    }
}

/// Spending against the period before.
#[derive(Debug, Clone, PartialEq)]
pub struct SpendingChange {
    /// Spent in the period before.
    pub prior: f64,
    pub amount: f64,
    /// Change over the prior spending (0.2 = 20%). Left out when the prior
    /// period is too small for a percentage to mean anything.
    pub ratio: Option<f64>,
    pub is_about_the_same: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CashFlow {
    pub income: f64,
    pub spending: f64,
    /// Moved to savings less brought back; `None` when neither happened.
    pub net_saved: Option<f64>,
    /// Income less spending and net saved.
    pub net: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpendingCategoryKind {
    Category,
    Uncategorized,
    /// Money set aside, listed next to where money was spent.
    Savings,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CategoryAmount {
    pub kind: SpendingCategoryKind,
    pub category_id: String,
    /// Empty for the kinds a client names.
    pub name: String,
    pub color: Option<String>,
    pub icon: Option<String>,
    pub amount: f64,
    /// Fraction of everything spent and saved.
    pub share: f64,
    pub transaction_count: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpendingGroupKind {
    Budget,
    Savings,
    /// Holds what belongs to no budget group.
    Other,
}

/// Categories listed under their budget group.
#[derive(Debug, Clone, PartialEq)]
pub struct CategoryGroup {
    pub kind: SpendingGroupKind,
    pub id: String,
    /// Empty for the kinds a client names.
    pub name: String,
    pub color: Option<String>,
    pub amount: f64,
    pub share: f64,
    /// Largest first, uncategorized last.
    pub categories: Vec<CategoryAmount>,
}

/// Where the money went, by top-level category.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SpendingDistribution {
    pub total: f64,
    /// Largest first.
    pub categories: Vec<CategoryAmount>,
    /// Empty when no category here belongs to a budget group.
    pub groups: Vec<CategoryGroup>,
}

/// What the "Worth a look" card points out.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SpendingSignals {
    /// Set when spending is well above the period before, as a ratio.
    pub above_prior: Option<f64>,
    pub uncategorized_count: usize,
    pub uncategorized_amount: f64,
    pub has_no_rules: bool,
}

/// The headline, chart and breakdown of a period.
#[derive(Debug, Clone, PartialEq)]
pub struct SpendingOverview {
    pub currency: String,
    /// Accounts included in Spending. Without any, every figure is zero.
    pub account_count: usize,
    pub excluded_category_count: usize,
    pub total: f64,
    pub prior_total: f64,
    /// `None` when nothing was spent in the period before.
    pub change: Option<SpendingChange>,
    /// The period before could not be read; there is nothing to compare with.
    pub prior_failed: bool,
    pub cash_flow: CashFlow,
    pub bars: Vec<SpendingBar>,
    /// Average of the bars with spending.
    pub average: Option<f64>,
    pub comparison: Vec<ComparedBars>,
    pub distribution: SpendingDistribution,
    pub signals: SpendingSignals,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BudgetStatus {
    OnTrack,
    /// Spending runs ahead of the month's usual pace.
    TrendingHigh,
    Over,
}

#[derive(Debug, Clone, PartialEq)]
pub struct BudgetForecast {
    pub amount: f64,
    /// Positive when the month is heading over budget.
    pub over_by: f64,
    /// Based on the last three months rather than on this month's pace.
    pub uses_history: bool,
    /// Far enough over budget to lead the card.
    pub is_headline: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CategoryBudgetStatus {
    Ok,
    NearLimit,
    Over,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CategoryBudget {
    pub category_id: String,
    pub name: String,
    pub color: Option<String>,
    pub icon: Option<String>,
    pub target: f64,
    pub spent: f64,
    /// Spent over target.
    pub ratio: f64,
    /// Left of the target, or over it when `status` is `Over`.
    pub difference: f64,
    pub status: CategoryBudgetStatus,
}

/// A month's spending against its budget.
#[derive(Debug, Clone, PartialEq)]
pub struct BudgetCard {
    pub month: CalendarMonth,
    pub is_current_month: bool,
    /// Days covered so far; the whole month once it is over.
    pub day: u32,
    pub days_in_month: u32,
    pub currency: String,
    /// Zero when the month has no budget.
    pub target: f64,
    pub spent: f64,
    pub status: BudgetStatus,
    /// Left of the target, never negative.
    pub remaining: f64,
    /// Over the target, never negative.
    pub over_by: f64,
    /// Spent beyond the usual pace by this day; negative when under it.
    pub pace_gap: f64,
    /// `None` for a past month, or too early in the month to tell.
    pub forecast: Option<BudgetForecast>,
    /// Spent by the end of each day so far, from day 1.
    pub spent_by_day: Vec<f64>,
    /// The budget's usual pace on each day of the month, from day 1.
    pub pace_by_day: Vec<f64>,
    /// Categories with a budget, the most used first.
    pub categories: Vec<CategoryBudget>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct RecentActivity {
    pub activity_id: String,
    pub day: NaiveDate,
    pub payee: Option<String>,
    /// Never negative; `is_outflow` gives the direction.
    pub amount: f64,
    pub currency: String,
    pub is_outflow: bool,
    /// Top-level category, with the icon of the one assigned.
    pub category: Option<RecentCategory>,
    pub needs_review: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct RecentCategory {
    pub id: String,
    pub name: String,
    pub color: Option<String>,
    pub icon: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct RecentSpending {
    /// Newest first.
    pub activities: Vec<RecentActivity>,
    pub uncategorized_count: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EventPhase {
    Active {
        day: i64,
        days_left: i64,
    },
    Upcoming {
        days_until: i64,
    },
    Recent {
        days_since: i64,
    },
    /// Ended a while ago, within the period shown.
    Past,
}

#[derive(Debug, Clone, PartialEq)]
pub struct EventCategory {
    /// `None` for uncategorized spending.
    pub category_id: Option<String>,
    pub name: String,
    pub color: Option<String>,
    pub icon: Option<String>,
    pub amount: f64,
}

/// The event that matters most in a period.
#[derive(Debug, Clone, PartialEq)]
pub struct EventCard {
    pub event_id: String,
    pub name: String,
    pub start: NaiveDate,
    pub end: NaiveDate,
    pub total_days: i64,
    pub phase: EventPhase,
    pub currency: String,
    pub spent: f64,
    pub transaction_count: usize,
    pub per_day: f64,
    /// Spending over what the same number of days usually costs.
    pub typical_multiple: Option<f64>,
    /// The two largest.
    pub top_categories: Vec<EventCategory>,
}
