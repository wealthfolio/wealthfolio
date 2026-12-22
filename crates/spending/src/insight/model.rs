use serde::{Deserialize, Serialize};

use crate::budget::{BudgetGroup, PaceStatus};
use crate::payees::PayeeSummary;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SpendingInsightRequest {
    /// RFC3339, inclusive.
    pub start_date: String,
    /// RFC3339, inclusive.
    pub end_date: String,
    /// Optional explicit comparison window. When provided, both start and end
    /// must be present and they override `compare`.
    pub compare_start_date: Option<String>,
    /// RFC3339, inclusive.
    pub compare_end_date: Option<String>,
    /// Defaults to the user's opted-in spending accounts.
    pub account_ids: Option<Vec<String>>,
    /// Only transactions with any of these payees; `__none__` is those
    /// without one. Budgets are not filtered, so they no longer compare with
    /// what was spent.
    #[serde(default)]
    pub payee_ids: Option<Vec<String>>,
    /// Defaults to `Prior` (matched-size window immediately preceding).
    pub compare: Option<CompareMode>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[derive(Default)]
pub enum CompareMode {
    #[default]
    Prior,
    YearOverYear,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PeriodMeta {
    /// RFC3339
    pub start: String,
    /// RFC3339
    pub end: String,
    /// `YYYY-MM` keys covering [start, end], inclusive on both bounds.
    pub months: Vec<String>,
    pub day_count: i64,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum AmountSource {
    Default,
    Override,
    Prorated,
    ProratedOverride,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MonthlyAmount {
    /// `YYYY-MM`
    pub month: String,
    /// Effective amount contributed by this month to the period total
    /// (already prorated if the window only covers part of the month).
    pub amount: f64,
    /// Full monthly budget for that month (un-prorated). Lets the UI show
    /// "$1000 monthly budget" alongside the prorated contribution.
    pub full_monthly_amount: f64,
    pub source: AmountSource,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AmountBlock {
    /// Sum of `monthly_breakdown[].amount`.
    pub total: f64,
    pub monthly_breakdown: Vec<MonthlyAmount>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum HealthStatus {
    OnTrack,
    Approaching,
    Over,
    CashflowNegative,
}

/// The window's pace, computed by the shared budget pacing rule
/// (`budget::pacing`), so it agrees with the budget card for the same month.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PaceState {
    /// Trailing-7-day average of flexible spend per day (fixed, once-a-month
    /// categories excluded so a rent payment doesn't inflate it).
    pub daily_avg: f64,
    /// Number of days elapsed within the window (clamped to window length).
    pub days_elapsed: i64,
    /// Number of days remaining in the window (0 if `end <= now`).
    pub days_remaining: i64,
    /// Projection for the full window: Σ fixed max(spent, budget) + flexible
    /// spent + `daily_avg × days_remaining`. For closed windows, equals spent.
    pub projected_spend: f64,
    /// Expected spend by today: fixed budgets whose due day has passed +
    /// flexible budget along the pace curve.
    pub expected_spend_to_date: f64,
    #[serde(default)]
    pub fixed_expected_to_date: f64,
    #[serde(default)]
    pub flexible_expected_to_date: f64,
    /// Whether the projection may flag `Approaching` (live, ≥ 7 days in).
    #[serde(default)]
    pub projection_reliable: bool,
    pub status: PaceStatus,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Headline {
    pub spent: f64,
    pub income: f64,
    /// Money classified as Saving (transfers from cash accounts into investing
    /// accounts). Its own bucket, parallel to `income` — excluded from `spent`.
    /// `net_cashflow = income - spent - saved + from_savings`.
    #[serde(default)]
    pub saved: f64,
    /// Money brought back from investing accounts into cash or card accounts.
    /// Gross, like `saved`: net saving is `saved - from_savings`.
    #[serde(default)]
    pub from_savings: f64,
    pub net_cashflow: f64,
    /// Total budget for the window: Σ groups[i].budget.total + Σ groups[i].buffer.total.
    pub budget: f64,
    /// Whether any month of the window has a spending target or buffer, so a
    /// zero `budget` (a bill due outside the window) is told apart from no plan.
    #[serde(default)]
    pub has_plan: bool,
    pub remaining: f64,
    pub prior_spent: f64,
    /// `None` when prior_spent is zero (UI renders em-dash).
    pub delta_vs_prior_pct: Option<f64>,
    pub pace: PaceState,
    pub status: HealthStatus,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CategoryInsight {
    pub taxonomy_id: String,
    pub category_id: String,
    pub name: String,
    pub color: Option<String>,
    pub icon: Option<String>,
    pub parent_id: Option<String>,
    /// Category-level budget over the window. Does not include any group buffer.
    pub budget: AmountBlock,
    pub spent: f64,
    pub prior_spent: f64,
    pub delta_vs_prior_pct: Option<f64>,
    pub remaining: f64,
    pub overspent: bool,
    /// Share of headline.spent (None when total is zero).
    pub pct_of_total_spent: Option<f64>,
    pub txn_count: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GroupInsight {
    pub group: BudgetGroup,
    /// Sum of category-level budgets within the group.
    pub budget: AmountBlock,
    /// Group buffer target fanned out per month.
    pub buffer: AmountBlock,
    pub spent: f64,
    pub prior_spent: f64,
    pub delta_vs_prior_pct: Option<f64>,
    /// `budget.total + buffer.total - spent`.
    pub remaining: f64,
    pub overspent: bool,
    pub pct_of_total_spent: Option<f64>,
    pub categories: Vec<CategoryInsight>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UncategorizedBucket {
    pub spent: f64,
    pub prior_spent: f64,
    pub delta_vs_prior_pct: Option<f64>,
    pub pct_of_total_spent: Option<f64>,
    pub txn_count: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CategoryBreakdownRow {
    pub taxonomy_id: String,
    pub category_id: String,
    pub amount: f64,
    pub count: u32,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PayeeTotal {
    pub amount: f64,
    pub count: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PayeeInsight {
    pub payee: PayeeSummary,
    #[serde(flatten)]
    pub total: PayeeTotal,
}

/// The payees of one direction. The top payees, the rest of them and the
/// transactions without a payee add up to the headline.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TopPayees {
    /// Highest amount first.
    pub top: Vec<PayeeInsight>,
    pub other: PayeeTotal,
    /// How many payees `other` has.
    pub other_payees: usize,
    pub unassigned: PayeeTotal,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DayBucket {
    /// `YYYY-MM-DD`
    pub date: String,
    pub spent: f64,
    pub income: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DayCategoryBucket {
    /// `YYYY-MM-DD`
    pub date: String,
    pub taxonomy_id: String,
    pub category_id: String,
    pub amount: f64,
    pub count: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MonthBucket {
    /// `YYYY-MM`
    pub month: String,
    pub spent: f64,
    pub income: f64,
    #[serde(default)]
    pub saved: f64,
    #[serde(default)]
    pub from_savings: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SpendingInsight {
    #[serde(default)]
    pub prior_calculation_quality: crate::CalculationQuality,
    #[serde(default)]
    pub calculation_quality: crate::CalculationQuality,
    pub period: PeriodMeta,
    pub prior: PeriodMeta,
    /// Target/report currency. All monetary fields below are denominated in
    /// this currency (FX-converted from native at `period.end`, matching
    /// net_worth's snapshot-date convention).
    pub currency: String,
    /// Currencies (other than `currency`) observed on contributing activities
    /// in the current window. Sorted alphabetically. Empty when every counted
    /// activity was already in `currency`.
    #[serde(default)]
    pub foreign_currencies: Vec<String>,
    /// Per-currency outflow totals in activities' *native* units, before FX.
    /// Lets the UI surface a "source: €1,200 EUR" hint for single-foreign-
    /// currency reports and a breakdown for multi-currency ones. Excludes
    /// `currency` itself.
    #[serde(default)]
    pub native_outflow_by_currency: std::collections::HashMap<String, f64>,
    pub headline: Headline,
    pub groups: Vec<GroupInsight>,
    pub uncategorized: UncategorizedBucket,
    #[serde(default)]
    pub income_breakdown: Vec<CategoryBreakdownRow>,
    #[serde(default)]
    pub savings_breakdown: Vec<CategoryBreakdownRow>,
    /// Adds up to `headline.spent`.
    #[serde(default)]
    pub spending_payees: TopPayees,
    /// Adds up to `headline.income`.
    #[serde(default)]
    pub income_payees: TopPayees,
    pub by_day: Vec<DayBucket>,
    pub by_day_by_category: Vec<DayCategoryBucket>,
    pub by_month: Vec<MonthBucket>,
}
