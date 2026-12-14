use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use anyhow::Result;
use chrono::{Duration, NaiveDate, SecondsFormat};
use wealthfolio_core::accounts::AccountRepositoryTrait;
use wealthfolio_core::portfolio::dashboard_period::{CalendarMonth, DayRange, SpendingPeriod};
use wealthfolio_core::taxonomies::{Category, TaxonomyServiceTrait};
use wealthfolio_core::utils::time_utils::{
    local_date_range_utc_bounds, parse_user_timezone_or_default,
};

use super::bars::{average_bar, compared_bars, spending_bars};
use super::budget_card::{budget_card, history_range, month_range};
use super::categories::{distribution, SPENDING_TAXONOMY};
use super::event_card::event_card;
use super::model::{
    BudgetCard, CashFlow, EventCard, RecentSpending, SpendingCategoryKind, SpendingChange,
    SpendingOverview, SpendingSignals,
};
use super::recent::recent_activities;
use crate::analytics::{
    AnalyticsService, EventSummariesRequest, MonthlyReport, PeriodSummary, ReportRequest,
};
use crate::budget::service::{category_meta, DEFAULT_PERIOD_KEY};
use crate::budget::BudgetService;
use crate::cash_activities::{
    CashActivityFilter, CashActivitySearchRequest, CashActivityService, CashActivityStatusFilter,
};
use crate::categorization_rules::CategorizationRulesService;
use crate::settings::SpendingSettingsService;

/// Prior spending below this makes any change a huge percentage.
const MIN_PRIOR_FOR_RATIO: f64 = 100.0;
const MIN_PRIOR_SHARE: f64 = 0.02;
const MAX_RATIO: f64 = 5.0;
/// Increases worth pointing out.
const ABOVE_PRIOR_RATIO: f64 = 0.2;

/// Reads the parts of the Spending page. Amounts are in the base currency the
/// caller passes; `today` and the timezone are the user's.
pub struct SpendingDashboardService {
    pub analytics: Arc<AnalyticsService>,
    pub budget: Arc<BudgetService>,
    pub cash_activities: Arc<CashActivityService>,
    pub rules: Arc<CategorizationRulesService>,
    pub settings: Arc<SpendingSettingsService>,
    pub taxonomies: Arc<dyn TaxonomyServiceTrait>,
    pub accounts: Arc<dyn AccountRepositoryTrait>,
}

impl SpendingDashboardService {
    pub async fn overview(
        &self,
        period: &SpendingPeriod,
        today: NaiveDate,
        timezone: &str,
        currency: &str,
    ) -> Result<SpendingOverview> {
        let settings = self.settings.get().await?;
        let categories = self.categories()?;
        let (report, prior, budget, rules) = tokio::join!(
            self.report(period.range, timezone, currency),
            self.report(period.prior, timezone, currency),
            // Only the grouping is needed, which the default plan has without
            // adding up any month.
            self.budget
                .get_readonly(Some(DEFAULT_PERIOD_KEY.to_string()), currency, timezone),
            self.rules.list(),
        );
        let report = report?;
        let prior = prior
            .inspect_err(|error| log::warn!("Prior spending report failed: {error}"))
            .ok();
        let group_rows = match &budget {
            Ok(budget) => budget.computed.group_rows.as_slice(),
            Err(error) => {
                log::warn!("Budget groups failed to load: {error}");
                &[]
            }
        };

        let current = &report.current;
        let prior_total = prior.as_ref().map_or(0.0, |prior| prior.current.outflow);
        let bars = spending_bars(&report.by_day, period.range, period.bucket, today);
        let distribution = distribution(
            &report.spending_breakdown,
            current.outflow,
            current.saved,
            &categories,
            group_rows,
        );
        let uncategorized = distribution
            .categories
            .iter()
            .find(|row| row.kind == SpendingCategoryKind::Uncategorized)
            .filter(|row| row.transaction_count > 0);
        let excluded: HashSet<&String> = settings.excluded_category_ids.iter().collect();
        Ok(SpendingOverview {
            currency: report.base_currency.clone(),
            account_count: settings.account_ids.len(),
            excluded_category_count: excluded
                .into_iter()
                .filter(|id| categories.contains_key(*id))
                .count(),
            total: current.outflow,
            prior_total,
            change: spending_change(current.outflow, prior_total),
            prior_failed: prior.is_none(),
            cash_flow: cash_flow(current),
            average: average_bar(&bars),
            bars,
            comparison: prior.as_ref().map_or_else(Vec::new, |prior| {
                compared_bars(
                    (&report.by_day, period.range),
                    (&prior.by_day, period.prior),
                    period.bucket,
                    today,
                )
            }),
            signals: SpendingSignals {
                above_prior: (prior_total > 0.0)
                    .then(|| (current.outflow - prior_total) / prior_total)
                    .filter(|ratio| *ratio > ABOVE_PRIOR_RATIO),
                uncategorized_count: uncategorized.map_or(0, |row| row.transaction_count),
                uncategorized_amount: uncategorized.map_or(0.0, |row| row.amount),
                // A failed read is no sign that there are no rules.
                has_no_rules: rules.is_ok_and(|rules| rules.is_empty()),
            },
            distribution,
        })
    }

    pub async fn budget_card(
        &self,
        month: CalendarMonth,
        today: NaiveDate,
        timezone: &str,
        currency: &str,
    ) -> Result<BudgetCard> {
        let categories = self.categories()?;
        let history_range = history_range(month);
        let (budget, report, history) = tokio::join!(
            self.budget
                .get_readonly(Some(month.to_string()), currency, timezone),
            self.report(month_range(month, today), timezone, currency),
            async {
                match history_range {
                    Some(range) => self
                        .report(range, timezone, currency)
                        .await
                        .inspect_err(|error| log::warn!("Spending history failed: {error}"))
                        .ok()
                        .map(|report| (range, report)),
                    None => None,
                }
            },
        );
        Ok(budget_card(
            month,
            today,
            &budget?.computed,
            &report?,
            history.as_ref().map(|(range, report)| (*range, report)),
            &categories,
        ))
    }

    pub async fn recent(&self, range: DayRange, timezone: &str) -> Result<RecentSpending> {
        let (start_date, end_date) = instants(range, timezone)?;
        let account_ids = self.settings.get().await?.account_ids;
        let account_types: HashMap<String, String> = self
            .accounts
            .list(None, Some(false), Some(&account_ids))?
            .into_iter()
            .map(|account| (account.id, account.account_type))
            .collect();
        let uncategorized = CashActivitySearchRequest {
            status: CashActivityStatusFilter::Uncategorized,
            start_date: Some(start_date.clone()),
            end_date: Some(end_date.clone()),
            limit: 1,
            ..Default::default()
        };
        let (activities, uncategorized) = tokio::join!(
            self.cash_activities.list(CashActivityFilter {
                start_date: Some(start_date),
                end_date: Some(end_date),
                ..Default::default()
            }),
            self.cash_activities.search(uncategorized, None, timezone),
        );
        Ok(RecentSpending {
            activities: recent_activities(
                &activities?,
                &account_types,
                &self.categories()?,
                timezone,
            ),
            uncategorized_count: uncategorized?.total_count,
        })
    }

    /// The event to show for a period, or `None` when it has none.
    pub async fn event(
        &self,
        range: DayRange,
        today: NaiveDate,
        timezone: &str,
        currency: &str,
    ) -> Result<Option<EventCard>> {
        let (start_date, end_date) = instants(range, timezone)?;
        let events = self
            .analytics
            .event_spending_summaries(
                EventSummariesRequest {
                    start_date: Some(start_date),
                    end_date: Some(end_date),
                    currency: Some(currency.to_string()),
                },
                timezone,
            )
            .await?;
        if events.is_empty() {
            return Ok(None);
        }
        let report = self.report(range, timezone, currency).await?;
        Ok(event_card(
            &events,
            &report.by_day,
            range,
            today,
            &self.categories()?,
        ))
    }

    async fn report(
        &self,
        range: DayRange,
        timezone: &str,
        currency: &str,
    ) -> Result<MonthlyReport> {
        let (start_date, end_date) = instants(range, timezone)?;
        let request = ReportRequest {
            start_date,
            end_date,
            account_ids: None,
        };
        self.analytics
            .monthly_report(request, timezone, currency)
            .await
    }

    fn categories(&self) -> Result<HashMap<String, Category>> {
        let taxonomy = self.taxonomies.get_taxonomy(SPENDING_TAXONOMY)?;
        Ok(taxonomy
            .map(|taxonomy| category_meta(&taxonomy.categories))
            .unwrap_or_default())
    }
}

/// The first and last instant of a range of the user's days.
fn instants(range: DayRange, timezone: &str) -> Result<(String, String)> {
    let timezone = parse_user_timezone_or_default(timezone);
    let (start, after_end) =
        local_date_range_utc_bounds(Some(range.from), Some(range.to), timezone)?;
    let start = start.ok_or_else(|| anyhow::anyhow!("Period has no start"))?;
    let after_end = after_end.ok_or_else(|| anyhow::anyhow!("Period has no end"))?;
    Ok((
        start.to_rfc3339_opts(SecondsFormat::Millis, true),
        (after_end - Duration::milliseconds(1)).to_rfc3339_opts(SecondsFormat::Millis, true),
    ))
}

fn spending_change(total: f64, prior: f64) -> Option<SpendingChange> {
    if prior <= 0.0 {
        return None;
    }
    let amount = total - prior;
    Some(SpendingChange {
        prior,
        amount,
        ratio: (prior >= MIN_PRIOR_FOR_RATIO.max(total * MIN_PRIOR_SHARE))
            .then(|| amount / prior)
            .filter(|ratio| ratio.abs() <= MAX_RATIO),
        is_about_the_same: amount.abs() < 1.0,
    })
}

fn cash_flow(summary: &PeriodSummary) -> CashFlow {
    let net_saved = summary.saved - summary.from_savings;
    CashFlow {
        income: summary.income,
        spending: summary.outflow,
        net_saved: (summary.saved > 0.0 || summary.from_savings > 0.0).then_some(net_saved),
        net: summary.income - summary.outflow - net_saved,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_change_needs_prior_spending_and_a_ratio_needs_enough_of_it() {
        assert_eq!(spending_change(500.0, 0.0), None);
        let change = |total, prior| spending_change(total, prior).unwrap();
        assert_eq!(change(120.0, 100.0).ratio, Some(0.2));
        assert_eq!(change(120.0, 100.0).amount, 20.0);
        assert_eq!(change(200.0, 50.0).ratio, None);
        // Two percent of this period's spending is the floor for larger sums.
        assert_eq!(change(10_000.0, 150.0).ratio, None);
        assert_eq!(change(700.0, 100.0).ratio, None);
        assert!(change(100.5, 100.0).is_about_the_same);
        assert!(!change(99.0, 100.0).is_about_the_same);
    }

    #[test]
    fn net_saved_shows_only_when_money_moved_to_or_from_savings() {
        let flow = |saved, from_savings| {
            cash_flow(&PeriodSummary {
                income: 1000.0,
                outflow: 400.0,
                saved,
                from_savings,
                ..Default::default()
            })
        };
        assert_eq!(
            (flow(0.0, 0.0).net_saved, flow(0.0, 0.0).net),
            (None, 600.0)
        );
        assert_eq!(flow(300.0, 100.0).net_saved, Some(200.0));
        assert_eq!(flow(300.0, 100.0).net, 400.0);
        assert_eq!(flow(100.0, 100.0).net_saved, Some(0.0));
        assert_eq!(flow(0.0, 50.0).net_saved, Some(-50.0));
    }

    #[test]
    fn a_period_runs_from_the_first_to_the_last_instant_of_its_days() {
        let march = DayRange {
            from: "2026-03-01".parse().unwrap(),
            to: "2026-03-31".parse().unwrap(),
        };
        // Toronto changes its clocks within the month.
        assert_eq!(
            instants(march, "America/Toronto").unwrap(),
            (
                "2026-03-01T05:00:00.000Z".to_string(),
                "2026-04-01T03:59:59.999Z".to_string()
            )
        );
    }
}
