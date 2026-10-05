use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use anyhow::{anyhow, Result};
use chrono::{DateTime, Datelike, Duration, NaiveDate, TimeZone, Timelike, Utc};
use rust_decimal::Decimal;
use wealthfolio_core::accounts::{
    account_supports_purpose, AccountPurpose, AccountRepositoryTrait,
};
use wealthfolio_core::activities::{Activity, ActivityRepositoryTrait};
use wealthfolio_core::fx::FxServiceTrait;
use wealthfolio_core::taxonomies::TaxonomyServiceTrait;

use super::model::{
    AmountBlock, AmountSource, CategoryBreakdownRow, CategoryInsight, CompareMode, DayBucket,
    DayCategoryBucket, GroupInsight, Headline, HealthStatus, MonthBucket, MonthlyAmount, PaceState,
    PayeeInsight, PayeeTotal, PeriodMeta, SpendingInsight, SpendingInsightRequest, TopPayees,
    UncategorizedBucket,
};
use crate::activity_allocations::{
    allocations_for_taxonomy, group_assignments as group_activity_assignments, group_splits,
    AssignmentsByActivity, SplitsByActivity,
};
use crate::activity_assignments::ActivityTaxonomyAssignmentRepositoryTrait;
use crate::activity_classification::{
    activity_abs_amount, classify_activity, classify_activity_for_aggregation, decimal_to_f64,
    neutral_transfer_groups, posted_only,
};
use crate::activity_splits::ActivitySplitRepositoryTrait;
use crate::budget::pacing::{
    days_in_month, historical_curve, history_from_daily, history_months, window_pace, FixedLine,
    PaceClock, PaceCurve, PaceStatus, PacingRule, WindowPaceInput,
};
use crate::budget::service::{
    category_meta, group_assignment_map, resolve_group_for_category, top_category_id,
    top_level_categories, TargetIndex,
};
use crate::budget::BudgetRepositoryTrait;
use crate::category_exclusions::{
    excluded_spending_native, split_spending_allocations, ExclusionIndex,
};
use crate::error::SpendingError;
use crate::payees::{ActivityPayees, PayeeRepositoryTrait};
use crate::settings::SpendingSettingsService;

const SPENDING_TAXONOMY: &str = "spending_categories";
const INCOME_TAXONOMY: &str = "income_sources";
const SAVINGS_TAXONOMY: &str = "savings_categories";
const UNCATEGORIZED_CATEGORY_ID: &str = "__uncategorized__";
const OTHER_GROUP_KEY: &str = "other";
/// Payees listed per direction; the others are added up.
const TOP_PAYEES: usize = 10;
/// Spending (FX-converted) on one user-local day for one top-level spending
/// category; `None` is uncategorized spend.
type DailySpend = (NaiveDate, Option<String>, f64);

/// Builds reconciled spending-insight payloads for the dashboard.
pub struct InsightService {
    budget_repo: Arc<dyn BudgetRepositoryTrait>,
    activity_repo: Arc<dyn ActivityRepositoryTrait>,
    account_repo: Arc<dyn AccountRepositoryTrait>,
    assignment_repo: Arc<dyn ActivityTaxonomyAssignmentRepositoryTrait>,
    split_repo: Arc<dyn ActivitySplitRepositoryTrait>,
    settings: Arc<SpendingSettingsService>,
    taxonomy_service: Arc<dyn TaxonomyServiceTrait>,
    fx_service: Arc<dyn FxServiceTrait>,
    payees: Arc<dyn PayeeRepositoryTrait>,
}

impl InsightService {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        budget_repo: Arc<dyn BudgetRepositoryTrait>,
        activity_repo: Arc<dyn ActivityRepositoryTrait>,
        account_repo: Arc<dyn AccountRepositoryTrait>,
        assignment_repo: Arc<dyn ActivityTaxonomyAssignmentRepositoryTrait>,
        split_repo: Arc<dyn ActivitySplitRepositoryTrait>,
        settings: Arc<SpendingSettingsService>,
        taxonomy_service: Arc<dyn TaxonomyServiceTrait>,
        fx_service: Arc<dyn FxServiceTrait>,
        payees: Arc<dyn PayeeRepositoryTrait>,
    ) -> Self {
        Self {
            budget_repo,
            activity_repo,
            account_repo,
            assignment_repo,
            split_repo,
            settings,
            taxonomy_service,
            fx_service,
            payees,
        }
    }

    pub async fn compute(
        &self,
        req: SpendingInsightRequest,
        currency: &str,
        timezone: &str,
    ) -> Result<SpendingInsight> {
        let start = parse_rfc3339(&req.start_date)?;
        let end = parse_rfc3339(&req.end_date)?;
        if end < start {
            return Err(SpendingError::InvalidInput {
                message: "end_date must be >= start_date".to_string(),
            }
            .into());
        }
        let compare = req.compare.unwrap_or_default();
        let prior_window = explicit_compare_window(&req)?
            .unwrap_or_else(|| compute_prior_window(start, end, compare));

        let period = PeriodMeta::from_window(start, end, timezone);
        let prior = PeriodMeta::from_window(prior_window.0, prior_window.1, timezone);

        // ── 1. Settings gate ──────────────────────────────────────────────────
        let settings = self.settings.get().await?;
        if !settings.enabled || settings.account_ids.is_empty() {
            return Ok(empty_insight(period, prior, currency));
        }

        // ── 2. Resolve target accounts ────────────────────────────────────────
        let configured: HashSet<String> = settings.account_ids.iter().cloned().collect();
        let requested: Vec<String> = match req.account_ids.clone() {
            Some(ids) => ids
                .into_iter()
                .filter(|id| configured.contains(id))
                .collect(),
            None => settings.account_ids.clone(),
        };
        if requested.is_empty() {
            return Ok(empty_insight(period, prior, currency));
        }
        let accounts = self
            .account_repo
            .list(None, Some(false), Some(&settings.account_ids))
            .map_err(|e| anyhow!(e.to_string()))?;
        let account_types: HashMap<String, String> = accounts
            .into_iter()
            .filter(|a| account_supports_purpose(&a.account_type, AccountPurpose::Spending))
            .map(|a| (a.id, a.account_type))
            .collect();
        if account_types.is_empty() {
            return Ok(empty_insight(period, prior, currency));
        }
        let all_spending_account_ids: Vec<String> = account_types.keys().cloned().collect();
        let account_ids: Vec<String> = requested
            .into_iter()
            .filter(|id| account_types.contains_key(id))
            .collect();
        if account_ids.is_empty() {
            return Ok(empty_insight(period, prior, currency));
        }
        let target_account_ids: HashSet<String> = account_ids.iter().cloned().collect();

        // ── 3. Load reference data ────────────────────────────────────────────
        let groups =
            crate::budget::service::effective_groups(self.budget_repo.list_groups().await?);
        let group_assignments = self.budget_repo.list_group_assignments().await?;
        let targets = self.budget_repo.list_targets().await?;
        let taxonomy = self.taxonomy_service.get_taxonomy(SPENDING_TAXONOMY)?;
        let spending_categories = taxonomy.map(|t| t.categories).unwrap_or_default();
        let spending_meta = category_meta(&spending_categories);
        // Excluded categories (and their descendants) vanish from every surface:
        // dropping them from `top_categories` removes their rows and budget
        // fanout, and `exclusions` filters their spend out of the aggregates
        // below so the reconciliation invariants keep holding.
        let exclusions = ExclusionIndex::new(&settings.excluded_category_ids, &spending_meta);
        let top_categories: Vec<_> = top_level_categories(&spending_categories)
            .into_iter()
            .filter(|c| !exclusions.is_excluded(&c.id))
            .collect();

        // "Other" is the catch-all bucket for categories that aren't assigned
        // to any explicit group. It's seeded by the migration + ensured by
        // BudgetService::ensure_system_groups, so it normally exists. If the
        // user has deleted/renamed it, degrade gracefully: fall back to the
        // last group (typically the lowest-priority one) and log a warning
        // rather than blanking the whole dashboard. If no groups exist at all
        // we return an empty insight — the user hasn't set anything up yet.
        let other_group_id = match groups.iter().find(|g| g.key == OTHER_GROUP_KEY) {
            Some(g) => g.id.clone(),
            None => match groups.last() {
                Some(fallback) => {
                    log::warn!(
                        "spending insight: 'Other' budget group missing; falling back to '{}' as catch-all. \
                         Run BudgetService::reset_groups() or restore the seed to fix.",
                        fallback.name,
                    );
                    fallback.id.clone()
                }
                None => return Ok(empty_insight(period, prior, currency)),
            },
        };
        let assignment_by_category = group_assignment_map(&group_assignments, SPENDING_TAXONOMY);
        // Groups that list savings categories. Savings is its own headline
        // figure, so a group holding nothing else has no consumption to show.
        let savings_categories = self
            .taxonomy_service
            .get_taxonomy(SAVINGS_TAXONOMY)?
            .map(|t| t.categories)
            .unwrap_or_default();
        let savings_meta = category_meta(&savings_categories);
        let savings_group_of = group_assignment_map(&group_assignments, SAVINGS_TAXONOMY);
        let groups_with_savings: HashSet<String> = top_level_categories(&savings_categories)
            .iter()
            .map(|c| {
                resolve_group_for_category(&c.id, &savings_group_of, &savings_meta, &other_group_id)
            })
            .collect();

        // ── 4. Fetch activities and partition into current + prior windows ────
        let activities = self
            .activity_repo
            .get_activities_by_account_ids(&all_spending_account_ids)
            .map(posted_only)
            .map_err(|e| anyhow!(e.to_string()))?;
        let transfer_context_acts: Vec<&Activity> = activities.iter().collect();
        let transfer_groups = neutral_transfer_groups(
            &transfer_context_acts,
            &account_types,
            self.activity_repo.as_ref(),
            self.account_repo.as_ref(),
        )?;
        let in_window = |a: &Activity, lo: DateTime<Utc>, hi: DateTime<Utc>| {
            a.activity_date >= lo && a.activity_date <= hi
        };
        let mut current_acts: Vec<&Activity> = activities
            .iter()
            .filter(|a| target_account_ids.contains(&a.account_id) && in_window(a, start, end))
            .collect();
        let mut prior_acts: Vec<&Activity> = activities
            .iter()
            .filter(|a| {
                target_account_ids.contains(&a.account_id)
                    && in_window(a, prior_window.0, prior_window.1)
            })
            .collect();
        // A window that is exactly one local calendar month paces its flexible
        // budget along the same historical curve as that month's budget card,
        // built from the months before it.
        let local_date = |date: DateTime<Utc>| {
            wealthfolio_core::utils::time_utils::activity_date_in_user_timezone(date, timezone)
        };
        let (start_local, end_local) = (local_date(start), local_date(end));
        let calendar_month = (start_local.day() == 1
            && end_local.year() == start_local.year()
            && end_local.month() == start_local.month()
            && end_local.day() == days_in_month(start_local.year(), start_local.month()))
        .then(|| history_months(start_local.year(), start_local.month()));
        let history_acts: Vec<&Activity> = match calendar_month.as_ref().and_then(|m| m.first()) {
            Some(&(year, month)) => {
                let history_start = NaiveDate::from_ymd_opt(year, month, 1).unwrap_or(start_local);
                activities
                    .iter()
                    .filter(|a| {
                        let date = local_date(a.activity_date);
                        target_account_ids.contains(&a.account_id)
                            && date >= history_start
                            && date < start_local
                    })
                    .collect()
            }
            None => Vec::new(),
        };

        let activity_ids = unique_activity_ids(
            current_acts
                .iter()
                .chain(prior_acts.iter())
                .chain(history_acts.iter())
                .map(|a| a.id.as_str()),
        );
        let payees = ActivityPayees::load(self.payees.as_ref(), &activity_ids).await?;
        let mut history_acts = history_acts;
        if let Some(filter) = req.payee_ids.as_deref().filter(|ids| !ids.is_empty()) {
            current_acts.retain(|a| payees.matches(&a.id, filter));
            prior_acts.retain(|a| payees.matches(&a.id, filter));
            // The pace curve is built from the same payee's past months.
            history_acts.retain(|a| payees.matches(&a.id, filter));
        }
        let assignments = self
            .assignment_repo
            .list_for_activities(&activity_ids)
            .await?;
        let assignments_by_activity = group_activity_assignments(assignments);
        let splits_by_activity =
            group_splits(self.split_repo.list_for_activities(&activity_ids).await?);

        // ── 5. Aggregate spend (current + prior) ──────────────────────────────
        // FX is applied inline: each activity's spending/income amount is
        // converted from its native currency to `currency` (the report target,
        // typically base) using FxService at `period.end`. Matches the
        // net_worth snapshot-date convention — one rate per report.
        let fx_as_of = end.date_naive();
        let current_agg = aggregate_spend_with_splits(
            &current_acts,
            &account_types,
            &transfer_groups,
            &assignments_by_activity,
            &splits_by_activity,
            &spending_meta,
            &exclusions,
            self.fx_service.as_ref(),
            currency,
            fx_as_of,
        );
        let prior_agg = aggregate_spend_with_splits(
            &prior_acts,
            &account_types,
            &transfer_groups,
            &assignments_by_activity,
            &splits_by_activity,
            &spending_meta,
            &exclusions,
            self.fx_service.as_ref(),
            currency,
            // Prior window converts at its own end date so the prior period's
            // numbers reflect what the user would have seen at the time.
            prior_window.1.date_naive(),
        );

        // ── 6. Fan out budgets per month with proration ───────────────────────
        let target_index = TargetIndex::new(&targets);
        let month_prorations = build_month_prorations(start, end, timezone, &period.months);

        let mut category_budgets: HashMap<String, AmountBlock> = HashMap::new();
        for cat in &top_categories {
            let block =
                fanout_category_amount(&month_prorations, start_local, end_local, |month| {
                    let amount =
                        target_index.effective_category_decimal(month, SPENDING_TAXONOMY, &cat.id);
                    let has_override =
                        target_index.has_month_category(month, SPENDING_TAXONOMY, &cat.id);
                    let rule =
                        target_index.effective_category_rule(month, SPENDING_TAXONOMY, &cat.id);
                    (amount, has_override, rule)
                });
            category_budgets.insert(cat.id.clone(), block);
        }

        let has_plan = window_has_plan(
            &target_index,
            &period.months,
            top_categories.iter().map(|cat| cat.id.as_str()),
            groups.iter().map(|g| g.id.as_str()),
        );

        let mut group_buffers: HashMap<String, AmountBlock> = HashMap::new();
        for g in &groups {
            let block = fanout_amount(&month_prorations, |month| {
                let amount = target_index.effective_group_buffer_decimal(month, &g.id);
                let has_override = target_index.has_month_group_buffer(month, &g.id);
                (amount, has_override)
            });
            group_buffers.insert(g.id.clone(), block);
        }

        // ── 7. Build the group/category tree ──────────────────────────────────
        let mut rows_by_group: HashMap<String, Vec<CategoryInsight>> = HashMap::new();
        for cat in &top_categories {
            let group_id = resolve_group_for_category(
                &cat.id,
                &assignment_by_category,
                &spending_meta,
                &other_group_id,
            );
            let (spent_decimal, txn_count) = current_agg
                .spending_by_top
                .get(&cat.id)
                .copied()
                .unwrap_or((Decimal::ZERO, 0));
            let spent = decimal_to_f64(spent_decimal);
            let prior_spent = decimal_to_f64(
                prior_agg
                    .spending_by_top
                    .get(&cat.id)
                    .map(|(amount, _)| *amount)
                    .unwrap_or(Decimal::ZERO),
            );
            let budget = category_budgets.remove(&cat.id).unwrap_or_default();
            let remaining = budget.total - spent;
            rows_by_group
                .entry(group_id)
                .or_default()
                .push(CategoryInsight {
                    taxonomy_id: SPENDING_TAXONOMY.to_string(),
                    category_id: cat.id.clone(),
                    name: cat.name.clone(),
                    color: Some(cat.color.clone()),
                    icon: cat.icon.clone(),
                    parent_id: cat.parent_id.clone(),
                    budget,
                    spent,
                    prior_spent,
                    delta_vs_prior_pct: pct_change(spent, prior_spent),
                    remaining,
                    overspent: remaining < 0.0,
                    // Filled in after total_spent is known.
                    pct_of_total_spent: None,
                    txn_count,
                });
        }

        let mut group_insights: Vec<GroupInsight> = Vec::with_capacity(groups.len());
        for g in &groups {
            let mut categories = rows_by_group.remove(&g.id).unwrap_or_default();
            let buffer = group_buffers.remove(&g.id).unwrap_or_default();
            // Which group a category is listed in never changes how its money
            // counts: leave out only a group of savings categories alone.
            if categories.is_empty() && buffer.total == 0.0 && groups_with_savings.contains(&g.id) {
                continue;
            }
            categories.sort_by(|a, b| {
                b.spent
                    .partial_cmp(&a.spent)
                    .unwrap_or(std::cmp::Ordering::Equal)
            });
            let category_budget_total: f64 = categories.iter().map(|c| c.budget.total).sum();
            let group_spent: f64 = categories.iter().map(|c| c.spent).sum();
            let group_prior_spent: f64 = categories.iter().map(|c| c.prior_spent).sum();
            let category_block = AmountBlock {
                total: category_budget_total,
                monthly_breakdown: combine_monthly(categories.iter().map(|c| &c.budget)),
            };
            let remaining = category_block.total + buffer.total - group_spent;
            group_insights.push(GroupInsight {
                group: g.clone(),
                budget: category_block,
                buffer,
                spent: group_spent,
                prior_spent: group_prior_spent,
                delta_vs_prior_pct: pct_change(group_spent, group_prior_spent),
                remaining,
                overspent: remaining < 0.0,
                pct_of_total_spent: None,
                categories,
            });
        }
        group_insights.sort_by(|a, b| {
            a.group
                .sort_order
                .cmp(&b.group.sort_order)
                .then(a.group.name.cmp(&b.group.name))
        });

        // ── 8. Uncategorized ──────────────────────────────────────────────────
        let uncategorized_spend = decimal_to_f64(current_agg.uncategorized_spend);
        let prior_uncategorized_spend = decimal_to_f64(prior_agg.uncategorized_spend);
        let mut uncategorized = UncategorizedBucket {
            spent: uncategorized_spend,
            prior_spent: prior_uncategorized_spend,
            delta_vs_prior_pct: pct_change(uncategorized_spend, prior_uncategorized_spend),
            // Filled in after total_spent is known.
            pct_of_total_spent: None,
            txn_count: current_agg.uncategorized_count,
        };

        // ── 9. Headline + pace + status ───────────────────────────────────────
        let total_spent = decimal_to_f64(current_agg.total_outflow);
        let total_income = decimal_to_f64(current_agg.total_income);
        let total_saved = decimal_to_f64(current_agg.total_saved);
        let total_from_savings = decimal_to_f64(current_agg.total_from_savings);
        let prior_total_spent = decimal_to_f64(prior_agg.total_outflow);
        let total_budget: f64 = group_insights
            .iter()
            .map(|g| g.budget.total + g.buffer.total)
            .sum();
        let daily_spend = |acts: &[&Activity]| {
            daily_spend_by_top(
                acts,
                &account_types,
                &transfer_groups,
                &assignments_by_activity,
                &splits_by_activity,
                &spending_meta,
                &exclusions,
                self.fx_service.as_ref(),
                currency,
                fx_as_of,
                timezone,
            )
        };
        let current_daily = daily_spend(&current_acts);
        let (fixed_lines, fixed_ids) = fixed_lines_for_window(
            &group_insights,
            &target_index,
            start_local,
            end_local,
            &current_daily,
        );
        // Spend is a bill only in the months its category is once-a-month.
        let is_flexible = |date: NaiveDate, category: &Option<String>| {
            !(category.as_ref().is_some_and(|id| fixed_ids.contains(id))
                && is_bill_on(&target_index, date, category))
        };
        let curve = calendar_month.as_ref().and_then(|months| {
            let history = history_from_daily(
                months,
                daily_spend(&history_acts)
                    .into_iter()
                    .filter(|(date, category, _)| !is_bill_on(&target_index, *date, category))
                    .map(|(date, _, amount)| (date, amount)),
            );
            historical_curve(
                &history,
                days_in_month(start_local.year(), start_local.month()),
            )
        });
        // Any other window spreads each month's flexible budget over that
        // month's own days in the window.
        let curve = if calendar_month.is_some() {
            curve
        } else {
            flexible_window_curve(&group_insights, &target_index, start_local, end_local)
        };
        let pace = compute_pace(
            PaceClock::for_window(start_local, end_local, local_date(Utc::now())),
            start_local,
            total_spent,
            total_budget,
            &fixed_lines,
            &is_flexible,
            &current_daily,
            curve.as_ref(),
        );
        let status = compute_health_status(pace.status, total_budget, total_income, total_spent);

        // ── 10. Backfill pct_of_total_spent now that we know the total ────────
        for g in &mut group_insights {
            g.pct_of_total_spent = pct_share(g.spent, total_spent);
            for c in &mut g.categories {
                c.pct_of_total_spent = pct_share(c.spent, total_spent);
            }
        }
        uncategorized.pct_of_total_spent = pct_share(uncategorized.spent, total_spent);

        // ── 11. Daily + monthly time series ───────────────────────────────────
        // Bucket by user-local calendar day so a midnight-local activity lands
        // on the date the user perceives. Falls back to UTC for empty/invalid tz.
        // Amounts FX-converted to `currency` at period.end (same rate the
        // aggregate headline used) so totals reconcile across surfaces.
        let by_day = compute_by_day(
            &current_acts,
            &account_types,
            &assignments_by_activity,
            &splits_by_activity,
            &exclusions,
            timezone,
            self.fx_service.as_ref(),
            currency,
            fx_as_of,
        );
        let by_day_by_category = compute_by_day_by_category_with_splits(
            &current_acts,
            &account_types,
            &assignments_by_activity,
            &splits_by_activity,
            &exclusions,
            timezone,
            self.fx_service.as_ref(),
            currency,
            fx_as_of,
        );
        let by_month = compute_by_month(
            &current_acts,
            &account_types,
            &transfer_groups,
            &assignments_by_activity,
            &splits_by_activity,
            &exclusions,
            &period.months,
            timezone,
            self.fx_service.as_ref(),
            currency,
            fx_as_of,
        );

        let headline = Headline {
            spent: total_spent,
            income: total_income,
            saved: total_saved,
            from_savings: total_from_savings,
            net_cashflow: total_income - total_spent - total_saved + total_from_savings,
            budget: total_budget,
            has_plan,
            remaining: total_budget - total_spent,
            prior_spent: prior_total_spent,
            delta_vs_prior_pct: pct_change(total_spent, prior_total_spent),
            pace,
            status,
        };

        // Build the foreign-currency summary from the aggregator's native
        // totals: which non-target currencies contributed and how much in
        // their native units. UI can surface a "source: €1,200 EUR" hint
        // (single-foreign-currency reports) or a generic FX-converted notice.
        let foreign_currencies: Vec<String> = {
            let mut keys: Vec<String> = current_agg
                .native_outflow_by_currency
                .keys()
                .filter(|c| c.as_str() != currency && !c.is_empty())
                .cloned()
                .collect();
            keys.sort();
            keys
        };
        let native_outflow_by_currency: HashMap<String, f64> = current_agg
            .native_outflow_by_currency
            .iter()
            .filter(|(c, _)| c.as_str() != currency && !c.is_empty())
            .map(|(c, v)| (c.clone(), decimal_to_f64(*v)))
            .collect();
        let income_breakdown =
            category_breakdown_rows(INCOME_TAXONOMY, &current_agg.income_by_category);
        let savings_breakdown =
            category_breakdown_rows(SAVINGS_TAXONOMY, &current_agg.savings_by_category);

        let insight = SpendingInsight {
            calculation_quality: current_agg.calculation_quality,
            prior_calculation_quality: prior_agg.calculation_quality,
            period,
            prior,
            currency: currency.to_string(),
            foreign_currencies,
            native_outflow_by_currency,
            headline,
            groups: group_insights,
            uncategorized,
            income_breakdown,
            savings_breakdown,
            spending_payees: top_payees(&current_agg.spending_by_activity, &payees),
            income_payees: top_payees(&current_agg.income_by_activity, &payees),
            by_day,
            by_day_by_category,
            by_month,
        };

        debug_assert_reconciliation(&insight);
        Ok(insight)
    }
}

// ──────────────────────────────────────────────────────────────────────────────
// Aggregation helpers
// ──────────────────────────────────────────────────────────────────────────────

/// Aggregated outputs for a single window. All monetary fields are in the
/// report's target currency; per-activity values are FX-converted inline
/// during aggregation.
#[derive(Default)]
struct SpendAggregate {
    calculation_quality: crate::CalculationQuality,
    /// Consumption outflow (sum of spending_amount for non-saving outflows,
    /// converted to target currency). Excludes money routed to the Savings
    /// taxonomy — that lives in `total_saved`.
    total_outflow: Decimal,
    total_income: Decimal,
    /// Money classified as Saving — `Σ saving_amount` (cross-boundary cash
    /// transfer-outs). Its own headline bucket, never part of `total_outflow`,
    /// so "Spending" stays consumption.
    total_saved: Decimal,
    /// Money brought back from savings — `Σ savings_withdrawal_amount`
    /// (cross-boundary transfer-ins). Offsets `total_saved` in the headline;
    /// never categorized, so it has no breakdown.
    total_from_savings: Decimal,
    /// Top-level spending category id → (spend, txn_count).
    spending_by_top: HashMap<String, (Decimal, u32)>,
    /// Income source category id → (income, txn_count). Includes a synthetic
    /// uncategorized row when income has no `income_sources` assignment.
    income_by_category: HashMap<String, (Decimal, u32)>,
    /// Savings category id → (saved, txn_count). Includes a synthetic
    /// uncategorized row when saving has no `savings_categories` assignment.
    savings_by_category: HashMap<String, (Decimal, u32)>,
    /// Spend on activities that have no `spending_categories` assignment.
    uncategorized_spend: Decimal,
    uncategorized_count: u32,
    /// What each activity adds to `total_outflow` and to `total_income`.
    spending_by_activity: Vec<(String, Decimal)>,
    income_by_activity: Vec<(String, Decimal)>,
    /// Native-currency outflow totals before FX, indexed by source currency.
    /// Empty (or single-entry equal to target) when no conversion happened.
    /// Lets the UI surface "source: €1,200" hints for single-foreign-currency
    /// reports and the list of contributing currencies for mixed reports.
    native_outflow_by_currency: HashMap<String, Decimal>,
}

#[allow(clippy::too_many_arguments)]
#[cfg(test)]
fn aggregate_spend(
    acts: &[&Activity],
    account_types: &HashMap<String, String>,
    transfer_groups: &HashSet<String>,
    assignments_by_activity: &HashMap<
        String,
        Vec<crate::activity_assignments::ActivityTaxonomyAssignment>,
    >,
    spending_meta: &HashMap<String, wealthfolio_core::taxonomies::Category>,
    exclusions: &ExclusionIndex,
    fx: &dyn FxServiceTrait,
    target_currency: &str,
    fx_as_of: NaiveDate,
) -> SpendAggregate {
    let splits_by_activity = SplitsByActivity::new();
    aggregate_spend_with_splits(
        acts,
        account_types,
        transfer_groups,
        assignments_by_activity,
        &splits_by_activity,
        spending_meta,
        exclusions,
        fx,
        target_currency,
        fx_as_of,
    )
}

#[allow(clippy::too_many_arguments)]
fn aggregate_spend_with_splits(
    acts: &[&Activity],
    account_types: &HashMap<String, String>,
    transfer_groups: &HashSet<String>,
    assignments_by_activity: &AssignmentsByActivity,
    splits_by_activity: &SplitsByActivity,
    spending_meta: &HashMap<String, wealthfolio_core::taxonomies::Category>,
    exclusions: &ExclusionIndex,
    fx: &dyn FxServiceTrait,
    target_currency: &str,
    fx_as_of: NaiveDate,
) -> SpendAggregate {
    let mut agg = SpendAggregate::default();
    for a in acts {
        let Some(account_type) = account_types.get(&a.account_id) else {
            continue;
        };
        // Income-pattern buckets: classification alone decides spend vs income
        // vs saving (a cross-boundary transfer-out → Saving, a cross-boundary
        // transfer-in → FromSavings). The amounts never overlap, so "spent"
        // excludes saving automatically.
        let classification = classify_activity_for_aggregation(a, account_type, transfer_groups);
        let amount = activity_abs_amount(a);
        let spending_native = classification.spending_amount(amount);
        let income_native = classification.income_amount(amount);
        let saving_native = classification.saving_amount(amount);
        let from_savings_native = classification.savings_withdrawal_amount(amount);
        if spending_native == Decimal::ZERO
            && income_native == Decimal::ZERO
            && saving_native == Decimal::ZERO
            && from_savings_native == Decimal::ZERO
        {
            continue;
        }
        let income_converted =
            crate::fx::convert(fx, income_native, &a.currency, target_currency, fx_as_of);
        let saving_converted =
            crate::fx::convert(fx, saving_native, &a.currency, target_currency, fx_as_of);
        let from_savings_converted = crate::fx::convert(
            fx,
            from_savings_native,
            &a.currency,
            target_currency,
            fx_as_of,
        );
        let income = income_converted.unwrap_or(Decimal::ZERO);
        let saved = saving_converted.unwrap_or(Decimal::ZERO);
        agg.total_income += income;
        agg.total_saved += saved;
        agg.total_from_savings += from_savings_converted.unwrap_or(Decimal::ZERO);

        if income != Decimal::ZERO {
            agg.income_by_activity.push((a.id.clone(), income));
            add_taxonomy_breakdown(
                &mut agg.income_by_category,
                assignments_by_activity,
                splits_by_activity,
                &a.id,
                INCOME_TAXONOMY,
                income_native,
                fx,
                &a.currency,
                target_currency,
                fx_as_of,
            );
        }
        if saved != Decimal::ZERO {
            add_taxonomy_breakdown(
                &mut agg.savings_by_category,
                assignments_by_activity,
                splits_by_activity,
                &a.id,
                SAVINGS_TAXONOMY,
                saving_native,
                fx,
                &a.currency,
                target_currency,
                fx_as_of,
            );
        }

        // Excluded-category portions come out of the headline before the
        // native/converted totals accumulate, so `total_outflow`,
        // `spending_by_top`, and `uncategorized` all describe the same
        // (included-only) money and the reconciliation invariants keep holding.
        let (allocations, excluded_native) = split_spending_allocations(
            &a.id,
            SPENDING_TAXONOMY,
            spending_native,
            assignments_by_activity,
            splits_by_activity,
            exclusions,
        );
        let included_native = spending_native - excluded_native;
        let spending_converted =
            crate::fx::convert(fx, included_native, &a.currency, target_currency, fx_as_of);
        if income_converted.is_none()
            || saving_converted.is_none()
            || from_savings_converted.is_none()
            || spending_converted.is_none()
        {
            agg.calculation_quality.record_missing(&a.currency);
        }
        let spending = spending_converted.unwrap_or(Decimal::ZERO);
        if spending == Decimal::ZERO {
            continue;
        }

        agg.total_outflow += spending;
        agg.spending_by_activity.push((a.id.clone(), spending));
        if included_native != Decimal::ZERO && spending_converted.is_some() {
            *agg.native_outflow_by_currency
                .entry(a.currency.clone())
                .or_insert(Decimal::ZERO) += included_native;
        }

        if allocations.is_empty() {
            // No allocations at all means uncategorized (never excluded); an
            // activity whose every allocation was excluded lands here too but
            // contributes nothing.
            if excluded_native == Decimal::ZERO {
                agg.uncategorized_spend += spending;
                agg.uncategorized_count += 1;
            }
            continue;
        }

        for allocation in allocations {
            let Some(amount) = crate::fx::convert(
                fx,
                allocation.amount,
                &a.currency,
                target_currency,
                fx_as_of,
            ) else {
                continue;
            };
            if amount == Decimal::ZERO {
                continue;
            }
            let top_id = top_category_id(&allocation.category_id, spending_meta);
            let entry = agg
                .spending_by_top
                .entry(top_id)
                .or_insert((Decimal::ZERO, 0));
            entry.0 += amount;
            entry.1 += 1;
        }
    }
    // outflow may go slightly negative due to refunds — keep it as-is so totals stay reconciled.
    agg
}

#[allow(clippy::too_many_arguments)]
fn add_taxonomy_breakdown(
    bucket: &mut HashMap<String, (Decimal, u32)>,
    assignments_by_activity: &AssignmentsByActivity,
    splits_by_activity: &SplitsByActivity,
    activity_id: &str,
    taxonomy_id: &str,
    native_amount: Decimal,
    fx: &dyn FxServiceTrait,
    from_currency: &str,
    target_currency: &str,
    fx_as_of: NaiveDate,
) {
    let allocations = allocations_for_taxonomy(
        activity_id,
        taxonomy_id,
        native_amount,
        assignments_by_activity,
        splits_by_activity,
    );
    if allocations.is_empty() {
        let amount =
            crate::fx::convert(fx, native_amount, from_currency, target_currency, fx_as_of)
                .unwrap_or(Decimal::ZERO);
        if amount == Decimal::ZERO {
            return;
        }
        let entry = bucket
            .entry(UNCATEGORIZED_CATEGORY_ID.to_string())
            .or_insert((Decimal::ZERO, 0));
        entry.0 += amount;
        entry.1 += 1;
        return;
    }

    for allocation in allocations {
        let amount = crate::fx::convert(
            fx,
            allocation.amount,
            from_currency,
            target_currency,
            fx_as_of,
        )
        .unwrap_or(Decimal::ZERO);
        if amount == Decimal::ZERO {
            continue;
        }
        let entry = bucket
            .entry(allocation.category_id)
            .or_insert((Decimal::ZERO, 0));
        entry.0 += amount;
        entry.1 += 1;
    }
}

fn top_payees(amounts: &[(String, Decimal)], payees: &ActivityPayees) -> TopPayees {
    let mut by_payee: HashMap<Option<&str>, (Decimal, u32)> = HashMap::new();
    for (activity_id, amount) in amounts {
        let payee = payees.payee(activity_id).map(|payee| payee.id.as_str());
        let total = by_payee.entry(payee).or_default();
        total.0 += amount;
        total.1 += 1;
    }
    let total = |(amount, count): (Decimal, u32)| PayeeTotal {
        amount: decimal_to_f64(amount),
        count,
    };
    let unassigned = total(by_payee.remove(&None).unwrap_or_default());
    let mut named: Vec<(&str, (Decimal, u32))> = by_payee
        .into_iter()
        .filter_map(|(payee, total)| Some((payee?, total)))
        .collect();
    named.sort_by(|a, b| (b.1 .0, a.0).cmp(&(a.1 .0, b.0)));
    let other = named.split_off(named.len().min(TOP_PAYEES));
    TopPayees {
        other_payees: other.len(),
        other: total(
            other
                .iter()
                .fold(Default::default(), |sum: (Decimal, u32), (_, total)| {
                    (sum.0 + total.0, sum.1 + total.1)
                }),
        ),
        top: named
            .into_iter()
            .filter_map(|(id, amounts)| {
                Some(PayeeInsight {
                    payee: payees.directory.get(id)?.into(),
                    total: total(amounts),
                })
            })
            .collect(),
        unassigned,
    }
}

fn category_breakdown_rows(
    taxonomy_id: &str,
    bucket: &HashMap<String, (Decimal, u32)>,
) -> Vec<CategoryBreakdownRow> {
    let mut rows: Vec<CategoryBreakdownRow> = bucket
        .iter()
        .filter(|(_, (amount, _))| *amount != Decimal::ZERO)
        .map(|(category_id, (amount, count))| CategoryBreakdownRow {
            taxonomy_id: taxonomy_id.to_string(),
            category_id: category_id.clone(),
            amount: decimal_to_f64(*amount),
            count: *count,
        })
        .collect();
    rows.sort_by(|a, b| {
        b.amount
            .partial_cmp(&a.amount)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    rows
}

#[allow(clippy::too_many_arguments)]
fn compute_by_day(
    acts: &[&Activity],
    account_types: &HashMap<String, String>,
    assignments_by_activity: &AssignmentsByActivity,
    splits_by_activity: &SplitsByActivity,
    exclusions: &ExclusionIndex,
    timezone: &str,
    fx: &dyn FxServiceTrait,
    target_currency: &str,
    fx_as_of: NaiveDate,
) -> Vec<DayBucket> {
    let mut map: HashMap<NaiveDate, (Decimal, Decimal)> = HashMap::new();
    for a in acts {
        let Some(account_type) = account_types.get(&a.account_id) else {
            continue;
        };
        // Transfers classify as Saving/InternalTransfer → spending_amount is 0,
        // so they're naturally excluded from the spend series (matches headline).
        let classification = classify_activity(a, account_type);
        let amount = activity_abs_amount(a);
        let spending_native = classification.spending_amount(amount);
        let income_native = classification.income_amount(amount);
        if spending_native == Decimal::ZERO && income_native == Decimal::ZERO {
            continue;
        }
        // Excluded-category portions come out here too so the daily series
        // stays reconciled with the headline (Σ by_day.spent == headline.spent).
        let spending_native = spending_native
            - excluded_spending_native(
                &a.id,
                SPENDING_TAXONOMY,
                spending_native,
                assignments_by_activity,
                splits_by_activity,
                exclusions,
            );
        if spending_native == Decimal::ZERO && income_native == Decimal::ZERO {
            continue;
        }
        // FX-convert per activity using the same as-of date as the headline
        // aggregate so day-buckets sum to total_outflow within rounding.
        let spending =
            crate::fx::convert(fx, spending_native, &a.currency, target_currency, fx_as_of)
                .unwrap_or(Decimal::ZERO);
        let income = crate::fx::convert(fx, income_native, &a.currency, target_currency, fx_as_of)
            .unwrap_or(Decimal::ZERO);
        let date = wealthfolio_core::utils::time_utils::activity_date_in_user_timezone(
            a.activity_date,
            timezone,
        );
        let entry = map.entry(date).or_insert((Decimal::ZERO, Decimal::ZERO));
        entry.0 += spending;
        entry.1 += income;
    }
    // Emit signed per-day spent + income so that
    // `Σ by_day.spent == headline.spent` (signed) — required by the
    // reconciliation invariant. A previous version of this function clamped
    // each day at zero, which broke the invariant on refund-heavy days. Chart
    // consumers that want non-negative bars should clamp at render time
    // rather than at emit time.
    let mut out: Vec<DayBucket> = map
        .into_iter()
        .map(|(d, (spent, income))| DayBucket {
            date: format_date(d),
            spent: decimal_to_f64(spent),
            income: decimal_to_f64(income),
        })
        .collect();
    out.sort_by(|a, b| a.date.cmp(&b.date));
    out
}

#[cfg(test)]
#[allow(clippy::too_many_arguments)]
fn compute_by_day_by_category(
    acts: &[&Activity],
    account_types: &HashMap<String, String>,
    assignments_by_activity: &HashMap<
        String,
        Vec<crate::activity_assignments::ActivityTaxonomyAssignment>,
    >,
    exclusions: &ExclusionIndex,
    timezone: &str,
    fx: &dyn FxServiceTrait,
    target_currency: &str,
    fx_as_of: NaiveDate,
) -> Vec<DayCategoryBucket> {
    let splits_by_activity = SplitsByActivity::new();
    compute_by_day_by_category_with_splits(
        acts,
        account_types,
        assignments_by_activity,
        &splits_by_activity,
        exclusions,
        timezone,
        fx,
        target_currency,
        fx_as_of,
    )
}

#[allow(clippy::too_many_arguments)]
fn compute_by_day_by_category_with_splits(
    acts: &[&Activity],
    account_types: &HashMap<String, String>,
    assignments_by_activity: &AssignmentsByActivity,
    splits_by_activity: &SplitsByActivity,
    exclusions: &ExclusionIndex,
    timezone: &str,
    fx: &dyn FxServiceTrait,
    target_currency: &str,
    fx_as_of: NaiveDate,
) -> Vec<DayCategoryBucket> {
    let mut map: HashMap<(String, String, String), (Decimal, u32)> = HashMap::new();
    for a in acts {
        let Some(account_type) = account_types.get(&a.account_id) else {
            continue;
        };
        let classification = classify_activity(a, account_type);
        let spending_native = classification.spending_amount(activity_abs_amount(a));
        if spending_native == Decimal::ZERO {
            continue;
        }
        let Some(amount) =
            crate::fx::convert(fx, spending_native, &a.currency, target_currency, fx_as_of)
        else {
            continue;
        };
        if amount == Decimal::ZERO {
            continue;
        }

        let date = wealthfolio_core::utils::time_utils::activity_date_in_user_timezone(
            a.activity_date,
            timezone,
        );
        let date = format_date(date);
        let (allocations, excluded_native) = split_spending_allocations(
            &a.id,
            SPENDING_TAXONOMY,
            spending_native,
            assignments_by_activity,
            splits_by_activity,
            exclusions,
        );
        if allocations.is_empty() {
            // Uncategorized only when the activity truly has no allocations —
            // a fully-excluded activity lands here too but must emit nothing.
            if excluded_native == Decimal::ZERO {
                let entry = map
                    .entry((
                        date,
                        SPENDING_TAXONOMY.to_string(),
                        UNCATEGORIZED_CATEGORY_ID.to_string(),
                    ))
                    .or_insert((Decimal::ZERO, 0));
                entry.0 += amount;
                entry.1 += 1;
            }
            continue;
        }

        for allocation in allocations {
            let Some(line_amount) = crate::fx::convert(
                fx,
                allocation.amount,
                &a.currency,
                target_currency,
                fx_as_of,
            ) else {
                continue;
            };
            if line_amount == Decimal::ZERO {
                continue;
            }
            let entry = map
                .entry((
                    date.clone(),
                    SPENDING_TAXONOMY.to_string(),
                    allocation.category_id,
                ))
                .or_insert((Decimal::ZERO, 0));
            entry.0 += line_amount;
            entry.1 += 1;
        }
    }

    let mut out: Vec<DayCategoryBucket> = map
        .into_iter()
        .map(
            |((date, taxonomy_id, category_id), (amount, count))| DayCategoryBucket {
                date,
                taxonomy_id,
                category_id,
                amount: decimal_to_f64(amount),
                count,
            },
        )
        .collect();
    out.sort_by(|a, b| {
        a.date
            .cmp(&b.date)
            .then(a.taxonomy_id.cmp(&b.taxonomy_id))
            .then(a.category_id.cmp(&b.category_id))
    });
    out
}

#[allow(clippy::too_many_arguments)]
fn compute_by_month(
    acts: &[&Activity],
    account_types: &HashMap<String, String>,
    transfer_groups: &HashSet<String>,
    assignments_by_activity: &AssignmentsByActivity,
    splits_by_activity: &SplitsByActivity,
    exclusions: &ExclusionIndex,
    months: &[String],
    timezone: &str,
    fx: &dyn FxServiceTrait,
    target_currency: &str,
    fx_as_of: NaiveDate,
) -> Vec<MonthBucket> {
    let mut map: HashMap<String, (Decimal, Decimal, Decimal, Decimal)> = HashMap::new();
    for m in months {
        map.insert(
            m.clone(),
            (Decimal::ZERO, Decimal::ZERO, Decimal::ZERO, Decimal::ZERO),
        );
    }
    for a in acts {
        let Some(account_type) = account_types.get(&a.account_id) else {
            continue;
        };
        let classification = classify_activity_for_aggregation(a, account_type, transfer_groups);
        let amount = activity_abs_amount(a);
        let spending_native = classification.spending_amount(amount);
        let income_native = classification.income_amount(amount);
        let saving_native = classification.saving_amount(amount);
        let from_savings_native = classification.savings_withdrawal_amount(amount);
        if spending_native == Decimal::ZERO
            && income_native == Decimal::ZERO
            && saving_native == Decimal::ZERO
            && from_savings_native == Decimal::ZERO
        {
            continue;
        }
        // Match the headline: excluded-category portions leave the monthly
        // spend series so `Σ by_month.spent == headline.spent` keeps holding.
        let spending_native = spending_native
            - excluded_spending_native(
                &a.id,
                SPENDING_TAXONOMY,
                spending_native,
                assignments_by_activity,
                splits_by_activity,
                exclusions,
            );
        let spending =
            crate::fx::convert(fx, spending_native, &a.currency, target_currency, fx_as_of)
                .unwrap_or(Decimal::ZERO);
        let income = crate::fx::convert(fx, income_native, &a.currency, target_currency, fx_as_of)
            .unwrap_or(Decimal::ZERO);
        let saved = crate::fx::convert(fx, saving_native, &a.currency, target_currency, fx_as_of)
            .unwrap_or(Decimal::ZERO);
        let from_savings = crate::fx::convert(
            fx,
            from_savings_native,
            &a.currency,
            target_currency,
            fx_as_of,
        )
        .unwrap_or(Decimal::ZERO);
        let key = period_key_for_date_in_tz(a.activity_date, timezone);
        let entry =
            map.entry(key)
                .or_insert((Decimal::ZERO, Decimal::ZERO, Decimal::ZERO, Decimal::ZERO));
        entry.0 += spending;
        entry.1 += income;
        entry.2 += saved;
        entry.3 += from_savings;
    }
    // Signed values (see compute_by_day comment): reconciliation invariant
    // `Σ by_month.spent == headline.spent` requires no per-bucket clamping.
    let mut out: Vec<MonthBucket> = map
        .into_iter()
        .map(
            |(month, (spent, income, saved, from_savings))| MonthBucket {
                month,
                spent: decimal_to_f64(spent),
                income: decimal_to_f64(income),
                saved: decimal_to_f64(saved),
                from_savings: decimal_to_f64(from_savings),
            },
        )
        .collect();
    out.sort_by(|a, b| a.month.cmp(&b.month));
    out
}

// ──────────────────────────────────────────────────────────────────────────────
// Period meta + proration
// ──────────────────────────────────────────────────────────────────────────────

/// The first and last calendar day of a window in the user's timezone. The
/// app sends local-day bounds, so UTC dates would shift a day and pull in a
/// neighbouring month.
fn local_days(start: DateTime<Utc>, end: DateTime<Utc>, timezone: &str) -> (NaiveDate, NaiveDate) {
    (
        wealthfolio_core::utils::time_utils::activity_date_in_user_timezone(start, timezone),
        wealthfolio_core::utils::time_utils::activity_date_in_user_timezone(end, timezone),
    )
}

impl PeriodMeta {
    fn from_window(start: DateTime<Utc>, end: DateTime<Utc>, timezone: &str) -> Self {
        let (start_d, end_d) = local_days(start, end, timezone);
        let day_count = (end_d - start_d).num_days() + 1;
        let months = months_in_window(start_d, end_d);
        Self {
            start: start.to_rfc3339(),
            end: end.to_rfc3339(),
            months,
            day_count,
        }
    }
}

#[derive(Clone)]
struct MonthProration {
    month: String,
    /// `days_in_window_for_this_month / days_in_this_month` — 1.0 for fully-covered months.
    factor: Decimal,
    /// True when the window does not fully cover the month.
    prorated: bool,
}

fn build_month_prorations(
    start: DateTime<Utc>,
    end: DateTime<Utc>,
    timezone: &str,
    months: &[String],
) -> Vec<MonthProration> {
    let (start_d, end_d) = local_days(start, end, timezone);
    months
        .iter()
        .map(|month| {
            let (m_start, m_end) = month_bounds(month);
            let win_start = start_d.max(m_start);
            let win_end = end_d.min(m_end);
            let days_in_window = (win_end - win_start).num_days() + 1;
            let days_in_month = (m_end - m_start).num_days() + 1;
            let factor = if days_in_month > 0 {
                Decimal::from(days_in_window) / Decimal::from(days_in_month)
            } else {
                Decimal::ZERO
            };
            MonthProration {
                month: month.clone(),
                factor: factor.clamp(Decimal::ZERO, Decimal::ONE),
                prorated: days_in_window != days_in_month,
            }
        })
        .collect()
}

fn fanout_amount<F>(prorations: &[MonthProration], lookup: F) -> AmountBlock
where
    F: Fn(&str) -> (Decimal, bool),
{
    let mut breakdown = Vec::with_capacity(prorations.len());
    let mut total = Decimal::ZERO;
    for p in prorations {
        let (full_amount, has_override) = lookup(&p.month);
        let prorated_amount = full_amount * p.factor;
        total += prorated_amount;
        let source = match (has_override, p.prorated) {
            (true, true) => AmountSource::ProratedOverride,
            (true, false) => AmountSource::Override,
            (false, true) => AmountSource::Prorated,
            (false, false) => AmountSource::Default,
        };
        breakdown.push(MonthlyAmount {
            month: p.month.clone(),
            amount: decimal_to_f64(prorated_amount),
            full_monthly_amount: decimal_to_f64(full_amount),
            source,
        });
    }
    AmountBlock {
        total: decimal_to_f64(total),
        monthly_breakdown: breakdown,
    }
}

/// Whether any month of the window has a spending target or group buffer. A
/// window can budget nothing while a plan exists: a once-a-month target whose
/// due date falls outside it counts zero there.
fn window_has_plan<'a>(
    targets: &TargetIndex,
    months: &[String],
    category_ids: impl Iterator<Item = &'a str> + Clone,
    group_ids: impl Iterator<Item = &'a str> + Clone,
) -> bool {
    months.iter().any(|month| {
        category_ids.clone().any(|category_id| {
            targets.effective_category_decimal(month, SPENDING_TAXONOMY, category_id)
                > Decimal::ZERO
        }) || group_ids
            .clone()
            .any(|group_id| targets.effective_group_buffer_decimal(month, group_id) > Decimal::ZERO)
    })
}

/// `fanout_amount` for a category: a linear target is prorated by days, a
/// once-a-month target counts in full when its due date (user-local) falls
/// inside the window and not at all otherwise — a week holding the rent's due
/// day budgets the whole rent.
fn fanout_category_amount<F>(
    prorations: &[MonthProration],
    window_start: NaiveDate,
    window_end: NaiveDate,
    lookup: F,
) -> AmountBlock
where
    F: Fn(&str) -> (Decimal, bool, PacingRule),
{
    let mut block = fanout_amount(prorations, |month| {
        let (amount, has_override, _) = lookup(month);
        (amount, has_override)
    });
    for entry in &mut block.monthly_breakdown {
        let (amount, has_override, rule) = lookup(&entry.month);
        let (year, month) = month_parts(&entry.month);
        if let Some(due) = rule.due_date_in_month(year, month) {
            let in_window = due >= window_start && due <= window_end;
            entry.amount = if in_window {
                decimal_to_f64(amount)
            } else {
                0.0
            };
            // A due-date step is never a day proration.
            entry.source = if has_override {
                AmountSource::Override
            } else {
                AmountSource::Default
            };
        }
    }
    block.total = block.monthly_breakdown.iter().map(|m| m.amount).sum();
    block
}

/// Each id once, in first-seen order. Windows can overlap (the preceding month
/// is both the comparison window and pace history), and the split and
/// assignment reads batch their ids, so a repeated id can come back twice.
fn unique_activity_ids<'a>(ids: impl Iterator<Item = &'a str>) -> Vec<String> {
    let mut seen = HashSet::new();
    ids.filter(|id| seen.insert(*id))
        .map(str::to_string)
        .collect()
}

fn month_parts(month_key: &str) -> (i32, u32) {
    let (start, _) = month_bounds(month_key);
    (start.year(), start.month())
}

fn combine_monthly<'a, I>(blocks: I) -> Vec<MonthlyAmount>
where
    I: IntoIterator<Item = &'a AmountBlock>,
{
    let mut by_month: HashMap<String, (f64, f64, AmountSource)> = HashMap::new();
    let mut order: Vec<String> = Vec::new();
    for block in blocks {
        for entry in &block.monthly_breakdown {
            let slot = by_month.entry(entry.month.clone()).or_insert_with(|| {
                order.push(entry.month.clone());
                (0.0, 0.0, entry.source)
            });
            slot.0 += entry.amount;
            slot.1 += entry.full_monthly_amount;
            slot.2 = merge_source(slot.2, entry.source);
        }
    }
    // `order` holds each key of `by_month` exactly once.
    let mut out: Vec<MonthlyAmount> = order
        .into_iter()
        .filter_map(|month| {
            let (amount, full, source) = by_month.remove(&month)?;
            Some(MonthlyAmount {
                month,
                amount,
                full_monthly_amount: full,
                source,
            })
        })
        .collect();
    out.sort_by(|a, b| a.month.cmp(&b.month));
    out
}

fn merge_source(a: AmountSource, b: AmountSource) -> AmountSource {
    use AmountSource::*;
    // Promote to the "most informative" source — any override wins; any proration wins.
    let prorated =
        matches!(a, Prorated | ProratedOverride) || matches!(b, Prorated | ProratedOverride);
    let overridden =
        matches!(a, Override | ProratedOverride) || matches!(b, Override | ProratedOverride);
    match (overridden, prorated) {
        (true, true) => ProratedOverride,
        (true, false) => Override,
        (false, true) => Prorated,
        (false, false) => Default,
    }
}

fn months_in_window(start: NaiveDate, end: NaiveDate) -> Vec<String> {
    let (mut year, mut month) = (start.year(), start.month());
    let (end_year, end_month) = (end.year(), end.month());
    let mut out = Vec::new();
    while year < end_year || (year == end_year && month <= end_month) {
        out.push(format!("{:04}-{:02}", year, month));
        if month == 12 {
            year += 1;
            month = 1;
        } else {
            month += 1;
        }
    }
    out
}

fn month_bounds(month_key: &str) -> (NaiveDate, NaiveDate) {
    let year: i32 = month_key[0..4].parse().unwrap_or(1970);
    let month: u32 = month_key[5..7].parse().unwrap_or(1);
    let start =
        NaiveDate::from_ymd_opt(year, month, 1).expect("month keys are formatted from real dates");
    let (next_year, next_month) = if month == 12 {
        (year + 1, 1)
    } else {
        (year, month + 1)
    };
    let end = NaiveDate::from_ymd_opt(next_year, next_month, 1)
        .expect("the month after a valid month is valid")
        - Duration::days(1);
    (start, end)
}

fn period_key_for_date_in_tz(date: DateTime<Utc>, timezone: &str) -> String {
    let d = wealthfolio_core::utils::time_utils::activity_date_in_user_timezone(date, timezone);
    format!("{:04}-{:02}", d.year(), d.month())
}

fn format_date(date: NaiveDate) -> String {
    format!("{:04}-{:02}-{:02}", date.year(), date.month(), date.day())
}

// ──────────────────────────────────────────────────────────────────────────────
// Prior window
// ──────────────────────────────────────────────────────────────────────────────

fn explicit_compare_window(
    req: &SpendingInsightRequest,
) -> Result<Option<(DateTime<Utc>, DateTime<Utc>)>> {
    match (&req.compare_start_date, &req.compare_end_date) {
        (None, None) => Ok(None),
        (Some(start), Some(end)) => {
            let start = parse_rfc3339(start)?;
            let end = parse_rfc3339(end)?;
            if end < start {
                return Err(SpendingError::InvalidInput {
                    message: "compare_end_date must be >= compare_start_date".to_string(),
                }
                .into());
            }
            Ok(Some((start, end)))
        }
        _ => Err(SpendingError::InvalidInput {
            message: "compare_start_date and compare_end_date must be provided together"
                .to_string(),
        }
        .into()),
    }
}

fn compute_prior_window(
    start: DateTime<Utc>,
    end: DateTime<Utc>,
    compare: CompareMode,
) -> (DateTime<Utc>, DateTime<Utc>) {
    match compare {
        CompareMode::Prior => {
            let span = (end - start).num_seconds().max(0) + 1;
            let prior_end = start - Duration::seconds(1);
            let prior_start = prior_end - Duration::seconds(span - 1);
            (prior_start, prior_end)
        }
        CompareMode::YearOverYear => {
            let prior_start = subtract_year(start);
            let prior_end = subtract_year(end);
            (prior_start, prior_end)
        }
    }
}

fn subtract_year(dt: DateTime<Utc>) -> DateTime<Utc> {
    let year = dt.year() - 1;
    // Handle Feb 29 → Feb 28 in non-leap years.
    let day = if dt.month() == 2 && dt.day() == 29 && !is_leap(year) {
        28
    } else {
        dt.day()
    };
    Utc.with_ymd_and_hms(year, dt.month(), day, dt.hour(), dt.minute(), dt.second())
        .single()
        .unwrap_or(dt)
}

fn is_leap(year: i32) -> bool {
    (year % 4 == 0 && year % 100 != 0) || year % 400 == 0
}

// ──────────────────────────────────────────────────────────────────────────────
// Pace + status
// ──────────────────────────────────────────────────────────────────────────────

/// Per-day spending of `acts` by user-local day and top-level spending
/// category, FX-converted like the headline aggregate. Feeds the run rate
/// (current window) and the historical curve (the months before it).
#[allow(clippy::too_many_arguments)]
fn daily_spend_by_top(
    acts: &[&Activity],
    account_types: &HashMap<String, String>,
    transfer_groups: &HashSet<String>,
    assignments_by_activity: &AssignmentsByActivity,
    splits_by_activity: &SplitsByActivity,
    spending_meta: &HashMap<String, wealthfolio_core::taxonomies::Category>,
    exclusions: &ExclusionIndex,
    fx: &dyn FxServiceTrait,
    target_currency: &str,
    fx_as_of: NaiveDate,
    timezone: &str,
) -> Vec<DailySpend> {
    let mut out = Vec::new();
    for a in acts {
        let Some(account_type) = account_types.get(&a.account_id) else {
            continue;
        };
        // The one classifier call for the pace: the same classification as
        // the headline it projects, for the run rate and the historical curve.
        let classification = classify_activity_for_aggregation(a, account_type, transfer_groups);
        let spending_native = classification.spending_amount(activity_abs_amount(a));
        if spending_native == Decimal::ZERO {
            continue;
        }
        let date = wealthfolio_core::utils::time_utils::activity_date_in_user_timezone(
            a.activity_date,
            timezone,
        );
        let convert = |native: Decimal| {
            crate::fx::convert(fx, native, &a.currency, target_currency, fx_as_of)
                .map(decimal_to_f64)
                .unwrap_or(0.0)
        };
        // Excluded categories don't count toward the pace, matching the
        // headline it projects.
        let (allocations, excluded_native) = split_spending_allocations(
            &a.id,
            SPENDING_TAXONOMY,
            spending_native,
            assignments_by_activity,
            splits_by_activity,
            exclusions,
        );
        if allocations.is_empty() {
            if excluded_native == Decimal::ZERO {
                out.push((date, None, convert(spending_native)));
            }
            continue;
        }
        for allocation in allocations {
            let top_id = top_category_id(&allocation.category_id, spending_meta);
            out.push((date, Some(top_id), convert(allocation.amount)));
        }
    }
    out
}

/// Whether a category's spend on `date` is a once-a-month bill. Each month's
/// own pacing decides, since a month can override its category's default.
fn is_bill_on(target_index: &TargetIndex<'_>, date: NaiveDate, category: &Option<String>) -> bool {
    category.as_ref().is_some_and(|id| {
        let month = format!("{:04}-{:02}", date.year(), date.month());
        target_index
            .effective_category_rule(&month, SPENDING_TAXONOMY, id)
            .is_fixed()
    })
}

/// Fixed (once-a-month) categories counted in the window's budget, with a step
/// on the day index of each due date inside the window. A category is fixed
/// when its pacing is once-a-month in any month of the window, even if no due
/// date falls inside (then it has no budget here and only its spend counts).
/// The flexible budget's curve over a window: each month's flexible amount in
/// the window (linear category targets and group buffers, already prorated to
/// the window) spread over that month's own days in it. `None` when the window
/// has no flexible budget, so the pace falls back to an even spread.
fn flexible_window_curve(
    groups: &[GroupInsight],
    target_index: &TargetIndex<'_>,
    window_start: NaiveDate,
    window_end: NaiveDate,
) -> Option<PaceCurve> {
    let mut by_month: HashMap<String, f64> = HashMap::new();
    for group in groups {
        for entry in &group.buffer.monthly_breakdown {
            *by_month.entry(entry.month.clone()).or_default() += entry.amount;
        }
        for category in &group.categories {
            for entry in &category.budget.monthly_breakdown {
                let rule = target_index.effective_category_rule(
                    &entry.month,
                    SPENDING_TAXONOMY,
                    &category.category_id,
                );
                if !rule.is_fixed() {
                    *by_month.entry(entry.month.clone()).or_default() += entry.amount;
                }
            }
        }
    }
    let days: Vec<NaiveDate> = window_start
        .iter_days()
        .take_while(|day| *day <= window_end)
        .collect();
    let month_key = |day: &NaiveDate| format!("{:04}-{:02}", day.year(), day.month());
    let mut days_in_window: HashMap<String, f64> = HashMap::new();
    for day in &days {
        *days_in_window.entry(month_key(day)).or_default() += 1.0;
    }
    let weights: Vec<f64> = days
        .iter()
        .map(|day| {
            let key = month_key(day);
            by_month.get(&key).copied().unwrap_or(0.0) / days_in_window[&key]
        })
        .collect();
    PaceCurve::from_daily_weights(&weights)
}

/// Each once-a-month month of a category is its own line, holding that local
/// month's spend against that month's bill, so overpaying one month's bill
/// can't cover a later month's unpaid one. Spend in a month where the category
/// is linear stays flexible.
fn fixed_lines_for_window(
    groups: &[GroupInsight],
    target_index: &TargetIndex<'_>,
    window_start: NaiveDate,
    window_end: NaiveDate,
    daily: &[DailySpend],
) -> (Vec<FixedLine>, HashSet<String>) {
    // Spend per category and local month, in one pass over the window.
    let mut by_month: HashMap<&str, HashMap<(i32, u32), f64>> = HashMap::new();
    for (date, category, amount) in daily {
        if let Some(category) = category {
            *by_month
                .entry(category.as_str())
                .or_default()
                .entry((date.year(), date.month()))
                .or_default() += amount;
        }
    }
    let empty = HashMap::new();
    let mut lines = Vec::new();
    let mut ids = HashSet::new();
    for category in groups.iter().flat_map(|g| &g.categories) {
        let months = by_month
            .get(category.category_id.as_str())
            .unwrap_or(&empty);
        let month_spend =
            |year: i32, month: u32| -> f64 { months.get(&(year, month)).copied().unwrap_or(0.0) };
        let mut category_lines = Vec::new();
        for entry in &category.budget.monthly_breakdown {
            let rule = target_index.effective_category_rule(
                &entry.month,
                SPENDING_TAXONOMY,
                &category.category_id,
            );
            let (year, month) = month_parts(&entry.month);
            let Some(due) = rule.due_date_in_month(year, month) else {
                continue;
            };
            let steps = if due >= window_start && due <= window_end {
                vec![((due - window_start).num_days() as u32 + 1, entry.amount)]
            } else {
                Vec::new()
            };
            category_lines.push(FixedLine {
                spent: month_spend(year, month),
                steps,
            });
        }
        if category_lines.is_empty() {
            continue;
        }
        // The lines must add up to the category's own spent figure, less its
        // linear months, so fixed and flexible spend still sum to the total.
        let linear_month_spend: f64 = months
            .iter()
            .filter(|((year, month), _)| {
                !target_index
                    .effective_category_rule(
                        &format!("{year:04}-{month:02}"),
                        SPENDING_TAXONOMY,
                        &category.category_id,
                    )
                    .is_fixed()
            })
            .map(|(_, amount)| amount)
            .sum();
        let counted: f64 = category_lines.iter().map(|line| line.spent).sum();
        category_lines[0].spent += category.spent - linear_month_spend - counted;
        ids.insert(category.category_id.clone());
        lines.extend(category_lines);
    }
    (lines, ids)
}

/// The window's pace and status through the shared budget pacing rule, so a
/// month on the Insights page reads exactly like that month's budget card.
#[allow(clippy::too_many_arguments)]
fn compute_pace(
    clock: PaceClock,
    window_start: NaiveDate,
    spent: f64,
    budget: f64,
    fixed_lines: &[FixedLine],
    is_flexible: &dyn Fn(NaiveDate, &Option<String>) -> bool,
    daily: &[DailySpend],
    curve: Option<&PaceCurve>,
) -> PaceState {
    let elapsed = clock.elapsed_days as usize;
    let mut flexible_daily = vec![0.0; elapsed];
    let mut spent_daily = vec![0.0; elapsed];
    for (date, category, amount) in daily {
        let index = (*date - window_start).num_days();
        if index < 0 || index as usize >= elapsed {
            continue;
        }
        spent_daily[index as usize] += amount;
        if is_flexible(*date, category) {
            flexible_daily[index as usize] += amount;
        }
    }
    let pace = window_pace(WindowPaceInput {
        clock,
        available: budget,
        spent,
        fixed: fixed_lines,
        flexible_daily: &flexible_daily,
        spent_daily: &spent_daily,
        curve,
    });
    PaceState {
        daily_avg: pace.flexible_daily_rate,
        days_elapsed: i64::from(pace.elapsed_days),
        days_remaining: i64::from(clock.total_days - clock.elapsed_days),
        projected_spend: pace.projected,
        expected_spend_to_date: pace.expected_to_date,
        fixed_expected_to_date: pace.fixed_expected_to_date,
        flexible_expected_to_date: pace.flexible_expected_to_date,
        projection_reliable: pace.projection_reliable,
        status: pace.status,
    }
}

/// Health = the pace status, except that observed income below spend
/// (`CashflowNegative`) outranks pace unless a set budget is already blown.
fn compute_health_status(
    pace_status: PaceStatus,
    budget: f64,
    income: f64,
    spent: f64,
) -> HealthStatus {
    if budget > 0.0 && pace_status == PaceStatus::Over {
        return HealthStatus::Over;
    }
    // Only fire CashflowNegative when *some* income was observed and it failed
    // to cover spend. Credit-card-only spending accounts (paycheck tracked
    // elsewhere) routinely show zero income — flagging that every time would
    // be noise, not signal.
    if income > 0.0 && income < spent {
        return HealthStatus::CashflowNegative;
    }
    match pace_status {
        PaceStatus::Over => HealthStatus::Over,
        PaceStatus::Approaching => HealthStatus::Approaching,
        PaceStatus::OnTrack => HealthStatus::OnTrack,
    }
}

// ──────────────────────────────────────────────────────────────────────────────
// Small math helpers
// ──────────────────────────────────────────────────────────────────────────────

fn pct_change(current: f64, prior: f64) -> Option<f64> {
    if prior.abs() < f64::EPSILON {
        None
    } else {
        Some((current - prior) / prior)
    }
}

fn pct_share(part: f64, total: f64) -> Option<f64> {
    if total.abs() < f64::EPSILON {
        None
    } else {
        Some(part / total)
    }
}

fn parse_rfc3339(value: &str) -> Result<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(value)
        .map(|dt| dt.with_timezone(&Utc))
        .map_err(|e| {
            SpendingError::InvalidInput {
                message: format!("Invalid RFC3339 timestamp `{value}`: {e}"),
            }
            .into()
        })
}

// ──────────────────────────────────────────────────────────────────────────────
// Reconciliation invariants (asserted in debug builds; tested in #[cfg(test)])
// ──────────────────────────────────────────────────────────────────────────────

#[cfg(debug_assertions)]
fn debug_assert_reconciliation(insight: &SpendingInsight) {
    use float_eq::assert_within;
    // 1) headline.spent == Σ groups.spent + uncategorized.spent
    let group_spent: f64 = insight.groups.iter().map(|g| g.spent).sum();
    assert_within(
        insight.headline.spent,
        group_spent + insight.uncategorized.spent,
    );

    // 2) headline.budget == Σ (group.budget + group.buffer)
    let total_budget: f64 = insight
        .groups
        .iter()
        .map(|g| g.budget.total + g.buffer.total)
        .sum();
    assert_within(insight.headline.budget, total_budget);

    // 3) per group: spent == Σ categories.spent
    for g in &insight.groups {
        let sum: f64 = g.categories.iter().map(|c| c.spent).sum();
        assert_within(g.spent, sum);
    }

    for (headline, payees) in [
        (insight.headline.spent, &insight.spending_payees),
        (insight.headline.income, &insight.income_payees),
    ] {
        let top: f64 = payees.top.iter().map(|payee| payee.total.amount).sum();
        assert_within(
            headline,
            top + payees.other.amount + payees.unassigned.amount,
        );
    }

    let by_day_category_spent: f64 = insight
        .by_day_by_category
        .iter()
        .filter(|b| b.taxonomy_id == SPENDING_TAXONOMY)
        .map(|b| b.amount)
        .sum();
    assert_within(insight.headline.spent, by_day_category_spent);

    // 4) per group: budget == Σ categories.budget
    for g in &insight.groups {
        let sum: f64 = g.categories.iter().map(|c| c.budget.total).sum();
        assert_within(g.budget.total, sum);
    }

    // 5) every AmountBlock: total == Σ monthly_breakdown.amount (catches
    //    drift between fanout_amount and combine_monthly).
    for g in &insight.groups {
        assert_within(
            g.budget.total,
            g.budget.monthly_breakdown.iter().map(|m| m.amount).sum(),
        );
        assert_within(
            g.buffer.total,
            g.buffer.monthly_breakdown.iter().map(|m| m.amount).sum(),
        );
        for c in &g.categories {
            assert_within(
                c.budget.total,
                c.budget.monthly_breakdown.iter().map(|m| m.amount).sum(),
            );
        }
    }
}

#[cfg(not(debug_assertions))]
fn debug_assert_reconciliation(_insight: &SpendingInsight) {}

#[cfg(debug_assertions)]
mod float_eq {
    pub fn assert_within(a: f64, b: f64) {
        let diff = (a - b).abs();
        let tol = (a.abs().max(b.abs()) * 1e-6).max(0.005);
        debug_assert!(
            diff <= tol,
            "reconciliation drift: {a} vs {b} (diff {diff}, tol {tol})"
        );
    }
}

// ──────────────────────────────────────────────────────────────────────────────
// Empty-insight constructor for the gated path
// ──────────────────────────────────────────────────────────────────────────────

fn empty_insight(period: PeriodMeta, prior: PeriodMeta, currency: &str) -> SpendingInsight {
    let pace = PaceState {
        daily_avg: 0.0,
        days_elapsed: 0,
        days_remaining: 0,
        projected_spend: 0.0,
        expected_spend_to_date: 0.0,
        fixed_expected_to_date: 0.0,
        flexible_expected_to_date: 0.0,
        projection_reliable: false,
        status: PaceStatus::OnTrack,
    };
    SpendingInsight {
        calculation_quality: Default::default(),
        prior_calculation_quality: Default::default(),
        period,
        prior,
        currency: currency.to_string(),
        foreign_currencies: vec![],
        native_outflow_by_currency: HashMap::new(),
        headline: Headline {
            spent: 0.0,
            income: 0.0,
            saved: 0.0,
            from_savings: 0.0,
            net_cashflow: 0.0,
            budget: 0.0,
            has_plan: false,
            remaining: 0.0,
            prior_spent: 0.0,
            delta_vs_prior_pct: None,
            pace,
            status: HealthStatus::OnTrack,
        },
        groups: vec![],
        uncategorized: UncategorizedBucket::default(),
        income_breakdown: vec![],
        savings_breakdown: vec![],
        spending_payees: TopPayees::default(),
        income_payees: TopPayees::default(),
        by_day: vec![],
        by_day_by_category: vec![],
        by_month: vec![],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::activity_classification::within_spending_transfer_groups;
    use async_trait::async_trait;
    use chrono::TimeZone;
    use wealthfolio_core::fx::{ExchangeRate, NewExchangeRate};

    fn dt(y: i32, m: u32, d: u32) -> DateTime<Utc> {
        Utc.with_ymd_and_hms(y, m, d, 0, 0, 0).unwrap()
    }

    /// No-op FX stub: pass-through (rate = 1, regardless of pair). Lets unit
    /// tests cover the same-currency happy path without standing up the real
    /// FxService + DB. Cross-currency conversion is exercised by integration
    /// tests at the repository layer.
    struct PassthroughFx {
        fail_cross_currency: bool,
    }

    type CoreResult<T> = std::result::Result<T, wealthfolio_core::Error>;

    #[async_trait]
    impl FxServiceTrait for PassthroughFx {
        fn initialize(&self) -> CoreResult<()> {
            Ok(())
        }
        fn get_historical_rates(&self, _: &str, _: &str, _: i64) -> CoreResult<Vec<ExchangeRate>> {
            Ok(vec![])
        }
        fn get_latest_exchange_rate(&self, _: &str, _: &str) -> CoreResult<Decimal> {
            Ok(Decimal::ONE)
        }
        fn get_exchange_rate_for_date(
            &self,
            _: &str,
            _: &str,
            _: NaiveDate,
        ) -> CoreResult<Decimal> {
            Ok(Decimal::ONE)
        }
        fn convert_currency(&self, amount: Decimal, _: &str, _: &str) -> CoreResult<Decimal> {
            Ok(amount)
        }
        fn convert_currency_for_date(
            &self,
            amount: Decimal,
            from: &str,
            to: &str,
            _: NaiveDate,
        ) -> CoreResult<Decimal> {
            if self.fail_cross_currency && from != to {
                return Err(wealthfolio_core::Error::CurrencyConversionFailed(
                    "missing test rate".to_string(),
                ));
            }
            Ok(amount)
        }
        fn get_latest_exchange_rates(&self) -> CoreResult<Vec<ExchangeRate>> {
            Ok(vec![])
        }
        async fn add_exchange_rate(&self, _: NewExchangeRate) -> CoreResult<ExchangeRate> {
            unimplemented!("PassthroughFx is read-only")
        }
        async fn update_exchange_rate(
            &self,
            _: &str,
            _: &str,
            _: Decimal,
        ) -> CoreResult<ExchangeRate> {
            unimplemented!("PassthroughFx is read-only")
        }
        async fn delete_exchange_rate(&self, _: &str) -> CoreResult<()> {
            Ok(())
        }
        async fn register_currency_pair(&self, _: &str, _: &str) -> CoreResult<()> {
            Ok(())
        }
        async fn register_currency_pair_manual(&self, _: &str, _: &str) -> CoreResult<()> {
            Ok(())
        }
        async fn ensure_fx_pairs(&self, _: Vec<(String, String)>) -> CoreResult<()> {
            Ok(())
        }
    }

    fn fx() -> PassthroughFx {
        PassthroughFx {
            fail_cross_currency: false,
        }
    }

    fn failing_cross_currency_fx() -> PassthroughFx {
        PassthroughFx {
            fail_cross_currency: true,
        }
    }

    // ── PeriodMeta + months_in_window ─────────────────────────────────────────

    #[test]
    fn months_cover_inclusive_range() {
        let p = PeriodMeta::from_window(dt(2026, 3, 1), dt(2026, 5, 19), "UTC");
        assert_eq!(p.months, vec!["2026-03", "2026-04", "2026-05"]);
        assert_eq!(p.day_count, 31 + 30 + 19);
    }

    #[test]
    fn months_wrap_across_year_boundary() {
        let p = PeriodMeta::from_window(dt(2025, 11, 15), dt(2026, 2, 5), "UTC");
        assert_eq!(p.months, vec!["2025-11", "2025-12", "2026-01", "2026-02"]);
    }

    #[test]
    fn months_for_single_day_window() {
        let p = PeriodMeta::from_window(dt(2026, 5, 19), dt(2026, 5, 19), "UTC");
        assert_eq!(p.months, vec!["2026-05"]);
        assert_eq!(p.day_count, 1);
    }

    /// A calendar month sent as local-day bounds (as the Spending screens do)
    /// covers that month alone in the user's timezone: no extra day, no slice
    /// of a neighbouring month's budget.
    #[test]
    fn local_month_bounds_stay_in_their_month() {
        let instant = |s: &str| parse_rfc3339(s).unwrap();
        let cases = [
            // West of UTC: the month ends after UTC midnight.
            (
                "America/Toronto",
                "2026-10-01T04:00:00Z",
                "2026-11-01T03:59:59.999Z",
                "2026-10",
                31,
            ),
            // East of UTC: the month starts before UTC midnight.
            (
                "Europe/Madrid",
                "2026-09-30T22:00:00Z",
                "2026-10-31T22:59:59.999Z",
                "2026-10",
                31,
            ),
            // DST ends on Nov 1 in Toronto, so the bounds have different offsets.
            (
                "America/Toronto",
                "2026-11-01T04:00:00Z",
                "2026-12-01T04:59:59.999Z",
                "2026-11",
                30,
            ),
            (
                "UTC",
                "2026-10-01T00:00:00Z",
                "2026-10-31T23:59:59.999Z",
                "2026-10",
                31,
            ),
        ];
        for (timezone, start, end, month, days) in cases {
            let (start, end) = (instant(start), instant(end));
            let period = PeriodMeta::from_window(start, end, timezone);
            assert_eq!(period.months, vec![month], "{timezone} {month}");
            assert_eq!(period.day_count, days, "{timezone} {month}");

            let prorations = build_month_prorations(start, end, timezone, &period.months);
            assert_eq!(prorations.len(), 1, "{timezone} {month}");
            assert_eq!(prorations[0].factor, Decimal::ONE, "{timezone} {month}");
            assert!(!prorations[0].prorated, "{timezone} {month}");
        }
    }

    // ── build_month_prorations ────────────────────────────────────────────────

    #[test]
    fn proration_is_one_for_fully_covered_months() {
        let p = build_month_prorations(
            dt(2026, 3, 1),
            dt(2026, 5, 19),
            "UTC",
            &[
                "2026-03".to_string(),
                "2026-04".to_string(),
                "2026-05".to_string(),
            ],
        );
        assert_eq!(p[0].factor, Decimal::ONE);
        assert!(!p[0].prorated);
        assert_eq!(p[1].factor, Decimal::ONE);
        assert!(!p[1].prorated);
        // May only partially covered: 19 / 31
        assert_eq!(p[2].factor, Decimal::from(19) / Decimal::from(31));
        assert!(p[2].prorated);
    }

    #[test]
    fn proration_handles_partial_start_month() {
        let p = build_month_prorations(
            dt(2026, 3, 15),
            dt(2026, 4, 30),
            "UTC",
            &["2026-03".to_string(), "2026-04".to_string()],
        );
        // March: days 15..=31 = 17 days out of 31.
        assert_eq!(p[0].factor, Decimal::from(17) / Decimal::from(31));
        assert!(p[0].prorated);
        // April: fully covered.
        assert_eq!(p[1].factor, Decimal::ONE);
    }

    // ── fanout_amount + source labelling ──────────────────────────────────────

    #[test]
    fn fanout_sums_prorated_amounts_and_tags_source() {
        let prorations = build_month_prorations(
            dt(2026, 3, 1),
            dt(2026, 5, 19),
            "UTC",
            &[
                "2026-03".to_string(),
                "2026-04".to_string(),
                "2026-05".to_string(),
            ],
        );
        // Education: default 50/mo, May override 150.
        let block = fanout_amount(&prorations, |month| match month {
            "2026-05" => (Decimal::new(150, 0), true),
            _ => (Decimal::new(50, 0), false),
        });
        let expected = 50.0 + 50.0 + 150.0 * (19.0 / 31.0);
        assert!((block.total - expected).abs() < 1e-9);
        assert_eq!(block.monthly_breakdown[0].source, AmountSource::Default);
        assert_eq!(block.monthly_breakdown[1].source, AmountSource::Default);
        assert_eq!(
            block.monthly_breakdown[2].source,
            AmountSource::ProratedOverride
        );
        assert_eq!(block.monthly_breakdown[2].full_monthly_amount, 150.0);
    }

    #[test]
    fn merge_source_prefers_most_informative() {
        use AmountSource::*;
        assert_eq!(merge_source(Default, Default), Default);
        assert_eq!(merge_source(Default, Override), Override);
        assert_eq!(merge_source(Default, Prorated), Prorated);
        assert_eq!(merge_source(Override, Prorated), ProratedOverride);
        assert_eq!(merge_source(ProratedOverride, Default), ProratedOverride);
    }

    #[test]
    fn combine_monthly_sums_category_blocks_into_group_block() {
        let prorations = build_month_prorations(
            dt(2026, 3, 1),
            dt(2026, 4, 30),
            "UTC",
            &["2026-03".to_string(), "2026-04".to_string()],
        );
        let a = fanout_amount(&prorations, |_| (Decimal::new(100, 0), false));
        let b = fanout_amount(&prorations, |month| match month {
            "2026-04" => (Decimal::new(50, 0), true),
            _ => (Decimal::new(50, 0), false),
        });
        let combined = combine_monthly([&a, &b]);
        assert_eq!(combined.len(), 2);
        assert!((combined[0].amount - 150.0).abs() < 1e-9);
        assert!((combined[1].amount - 150.0).abs() < 1e-9);
        assert_eq!(combined[1].source, AmountSource::Override);
    }

    // ── Prior window ──────────────────────────────────────────────────────────

    #[test]
    fn prior_window_matches_size_of_current() {
        let (s, e) = compute_prior_window(dt(2026, 3, 1), dt(2026, 5, 19), CompareMode::Prior);
        let span = (dt(2026, 5, 19) - dt(2026, 3, 1)).num_seconds() + 1;
        assert_eq!((e - s).num_seconds() + 1, span);
        assert!(e < dt(2026, 3, 1));
    }

    #[test]
    fn explicit_compare_window_uses_request_dates() {
        let req = SpendingInsightRequest {
            payee_ids: None,
            start_date: dt(2026, 6, 1).to_rfc3339(),
            end_date: dt(2026, 6, 4).to_rfc3339(),
            compare_start_date: Some(dt(2026, 5, 1).to_rfc3339()),
            compare_end_date: Some(dt(2026, 5, 4).to_rfc3339()),
            account_ids: None,
            compare: Some(CompareMode::Prior),
        };

        let (s, e) = explicit_compare_window(&req).unwrap().unwrap();

        assert_eq!(s, dt(2026, 5, 1));
        assert_eq!(e, dt(2026, 5, 4));
    }

    #[test]
    fn explicit_compare_window_requires_both_dates() {
        let req = SpendingInsightRequest {
            payee_ids: None,
            start_date: dt(2026, 6, 1).to_rfc3339(),
            end_date: dt(2026, 6, 4).to_rfc3339(),
            compare_start_date: Some(dt(2026, 5, 1).to_rfc3339()),
            compare_end_date: None,
            account_ids: None,
            compare: Some(CompareMode::Prior),
        };

        assert!(explicit_compare_window(&req).is_err());
    }

    #[test]
    fn yoy_window_offsets_by_one_year() {
        let (s, e) =
            compute_prior_window(dt(2026, 3, 1), dt(2026, 5, 19), CompareMode::YearOverYear);
        assert_eq!(s, dt(2025, 3, 1));
        assert_eq!(e, dt(2025, 5, 19));
    }

    #[test]
    fn yoy_handles_leap_day() {
        let (s, _) =
            compute_prior_window(dt(2024, 2, 29), dt(2024, 3, 5), CompareMode::YearOverYear);
        // 2023 is not a leap year — should fall back to Feb 28.
        assert_eq!(s, dt(2023, 2, 28));
    }

    // ── Pct helpers ───────────────────────────────────────────────────────────

    #[test]
    fn pct_change_returns_none_when_prior_is_zero() {
        assert!(pct_change(100.0, 0.0).is_none());
        assert_eq!(pct_change(150.0, 100.0), Some(0.5));
        assert_eq!(pct_change(50.0, 100.0), Some(-0.5));
    }

    #[test]
    fn pct_share_returns_none_when_total_is_zero() {
        assert!(pct_share(0.0, 0.0).is_none());
        assert_eq!(pct_share(25.0, 100.0), Some(0.25));
    }

    // ── Health status ─────────────────────────────────────────────────────────

    #[test]
    fn health_status_follows_the_pace_status() {
        // (pace status, budget, income, spent, health)
        let cases = [
            (PaceStatus::Over, 100.0, 200.0, 150.0, HealthStatus::Over),
            // Some income observed, but it didn't cover spend.
            (
                PaceStatus::OnTrack,
                1000.0,
                50.0,
                80.0,
                HealthStatus::CashflowNegative,
            ),
            (
                PaceStatus::Approaching,
                1000.0,
                50.0,
                80.0,
                HealthStatus::CashflowNegative,
            ),
            // Zero income should NOT trigger CashflowNegative — that's the
            // normal state for credit-card-only spending accounts.
            (PaceStatus::OnTrack, 100.0, 0.0, 50.0, HealthStatus::OnTrack),
            // Spending without any budget is over.
            (PaceStatus::Over, 0.0, 0.0, 50.0, HealthStatus::Over),
            (
                PaceStatus::Approaching,
                100.0,
                100.0,
                60.0,
                HealthStatus::Approaching,
            ),
            (
                PaceStatus::OnTrack,
                100.0,
                100.0,
                40.0,
                HealthStatus::OnTrack,
            ),
        ];
        for (pace, budget, income, spent, health) in cases {
            assert_eq!(
                compute_health_status(pace, budget, income, spent),
                health,
                "{pace:?} budget {budget} income {income} spent {spent}"
            );
        }
    }

    // ── Trailing-7 pace ───────────────────────────────────────────────────────

    fn day(m: u32, d: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, m, d).unwrap()
    }

    #[test]
    fn pace_projects_zero_remaining_for_closed_window() {
        // The day after the end: the end day itself is still live.
        let clock = PaceClock::for_window(day(3, 1), day(5, 19), day(5, 20));
        let pace = compute_pace(
            clock,
            day(3, 1),
            1000.0,
            500.0,
            &[],
            &|_, _| true,
            &[],
            None,
        );
        assert_eq!(pace.days_remaining, 0);
        assert_eq!(pace.projected_spend, 1000.0);
        assert!(!pace.projection_reliable);
        assert_eq!(pace.status, PaceStatus::Over);
    }

    #[test]
    fn pace_uses_trailing_window_for_open_periods() {
        // Window: May 1 → May 31; today = May 19. days_elapsed=19, days_remaining=12.
        // Trailing 7 = May 13..=19; put $100 on each of those days → $100/day average.
        let daily: Vec<DailySpend> = (13..=19)
            .map(|d| (day(5, d), Some("cat_food".to_string()), 100.0))
            .chain(std::iter::once((day(5, 2), None, 100.0)))
            .collect();
        let clock = PaceClock::for_window(day(5, 1), day(5, 31), day(5, 19));
        let spent_to_date = 800.0;
        let pace = compute_pace(
            clock,
            day(5, 1),
            spent_to_date,
            2000.0,
            &[],
            &|_, _| true,
            &daily,
            None,
        );
        assert_eq!(pace.days_elapsed, 19);
        assert_eq!(pace.days_remaining, 12);
        assert!((pace.daily_avg - 100.0).abs() < 1e-9);
        // projection = 800 + 100 * 12 = 2000
        assert!((pace.projected_spend - 2000.0).abs() < 1e-9);
        // expected = 2000 * (19/31)
        assert!((pace.expected_spend_to_date - 2000.0 * 19.0 / 31.0).abs() < 1e-9);
        assert_eq!(pace.status, PaceStatus::OnTrack);
    }

    #[test]
    fn rent_paid_on_due_day_is_on_track_and_not_in_the_run_rate() {
        // October: rent 1200 due on the 1st and paid; 600 flexible budget.
        // Day 8: groceries 20/day for the last week.
        let mut daily: Vec<DailySpend> =
            vec![(day(10, 1), Some("cat_housing".to_string()), 1200.0)];
        daily.extend((2..=8).map(|d| (day(10, d), Some("cat_groceries".to_string()), 20.0)));
        let is_flexible =
            |_: NaiveDate, category: &Option<String>| category.as_deref() != Some("cat_housing");
        let fixed_lines = vec![FixedLine {
            spent: 1200.0,
            steps: vec![(1, 1200.0)],
        }];
        let clock = PaceClock::for_window(day(10, 1), day(10, 31), day(10, 8));
        let pace = compute_pace(
            clock,
            day(10, 1),
            1340.0,
            1800.0,
            &fixed_lines,
            &is_flexible,
            &daily,
            None,
        );
        assert!((pace.daily_avg - 20.0).abs() < 1e-9);
        assert!((pace.fixed_expected_to_date - 1200.0).abs() < 1e-9);
        assert!((pace.flexible_expected_to_date - 600.0 * 8.0 / 31.0).abs() < 1e-9);
        // 1200 + 140 + 20 × 23 = 1800: exactly on budget, not over.
        assert!((pace.projected_spend - 1800.0).abs() < 1e-9);
        assert!(pace.projection_reliable);
        assert_eq!(pace.status, PaceStatus::OnTrack);
    }

    #[test]
    fn fanout_budgets_a_fixed_target_in_full_when_its_due_day_is_in_the_window() {
        let rent = PacingRule::new(crate::budget::BudgetPacing::MonthlyOnDay, Some(31));
        // Sep 24 → Oct 7 holds Sep 30 (due 31 clamped) but not Oct 31.
        let months = ["2026-09".to_string(), "2026-10".to_string()];
        let prorations = build_month_prorations(dt(2026, 9, 24), dt(2026, 10, 7), "UTC", &months);
        let block = fanout_category_amount(&prorations, day(9, 24), day(10, 7), |_| {
            (Decimal::new(1200, 0), false, rent)
        });
        assert_eq!(block.monthly_breakdown[0].amount, 1200.0);
        assert_eq!(block.monthly_breakdown[1].amount, 0.0);
        assert_eq!(block.total, 1200.0);
        // A due-date step is labelled as its target's source, not as prorated.
        assert!(block
            .monthly_breakdown
            .iter()
            .all(|m| m.source == AmountSource::Default));
        let block = fanout_category_amount(&prorations, day(9, 24), day(10, 7), |month| {
            (Decimal::new(1200, 0), month == "2026-10", rent)
        });
        assert_eq!(block.monthly_breakdown[0].source, AmountSource::Default);
        assert_eq!(block.monthly_breakdown[1].source, AmountSource::Override);
        // Linear targets keep the day proration.
        let block = fanout_category_amount(&prorations, day(9, 24), day(10, 7), |_| {
            (Decimal::new(300, 0), false, PacingRule::LINEAR)
        });
        assert!((block.total - (300.0 * 7.0 / 30.0 + 300.0 * 7.0 / 31.0)).abs() < 1e-9);
        assert!(block
            .monthly_breakdown
            .iter()
            .all(|m| m.source == AmountSource::Prorated));
    }

    fn housing_due_on_the_first_with_a_linear_october() -> Vec<crate::budget::BudgetTarget> {
        use crate::budget::{BudgetPacing, BudgetTarget, BudgetTargetType};
        let target = |period: &str, pacing, due_day| BudgetTarget {
            id: format!("housing-{period}"),
            period_key: period.to_string(),
            target_type: BudgetTargetType::Category,
            taxonomy_id: Some(SPENDING_TAXONOMY.to_string()),
            category_id: Some("cat_housing".to_string()),
            group_id: None,
            amount: "1200".to_string(),
            pacing,
            due_day,
            created_at: Default::default(),
            updated_at: Default::default(),
        };
        vec![
            target("default", BudgetPacing::MonthlyOnDay, Some(1)),
            target("2026-10", BudgetPacing::Linear, None),
        ]
    }

    #[test]
    fn a_window_without_a_due_date_still_has_a_plan() {
        let targets = housing_due_on_the_first_with_a_linear_october();
        let index = TargetIndex::new(&targets);
        let september = ["2026-09".to_string()];
        // Sep 8–14 budgets nothing for rent due on the 1st, yet rent is planned.
        let prorations = build_month_prorations(dt(2026, 9, 8), dt(2026, 9, 14), "UTC", &september);
        let block = fanout_category_amount(&prorations, day(9, 8), day(9, 14), |month| {
            (
                index.effective_category_decimal(month, SPENDING_TAXONOMY, "cat_housing"),
                false,
                index.effective_category_rule(month, SPENDING_TAXONOMY, "cat_housing"),
            )
        });
        assert_eq!(block.total, 0.0);
        assert!(window_has_plan(
            &index,
            &september,
            ["cat_housing"].into_iter(),
            std::iter::empty()
        ));
        assert!(!window_has_plan(
            &index,
            &september,
            ["cat_groceries"].into_iter(),
            std::iter::empty()
        ));
    }

    #[test]
    fn spend_is_a_bill_only_in_the_months_its_category_is_once_a_month() {
        let targets = housing_due_on_the_first_with_a_linear_october();
        let index = TargetIndex::new(&targets);
        let housing = Some("cat_housing".to_string());
        assert!(is_bill_on(&index, day(9, 1), &housing));
        assert!(!is_bill_on(&index, day(10, 25), &housing));
        assert!(is_bill_on(&index, day(11, 1), &housing));
        assert!(!is_bill_on(&index, day(11, 1), &None));
    }

    #[test]
    fn a_linear_month_keeps_its_spend_in_the_run_rate_of_a_mixed_window() {
        // Oct 25 → Nov 7: housing is linear in October and due on Nov 1.
        let targets = housing_due_on_the_first_with_a_linear_october();
        let index = TargetIndex::new(&targets);
        let daily: Vec<DailySpend> = vec![
            (day(10, 30), Some("cat_housing".to_string()), 70.0),
            (day(11, 1), Some("cat_housing".to_string()), 1200.0),
        ];
        let is_flexible =
            |date: NaiveDate, category: &Option<String>| !is_bill_on(&index, date, category);
        let fixed_lines = vec![FixedLine {
            // The category's 1270 minus its October (linear) 70.
            spent: 1200.0,
            steps: vec![(8, 1200.0)],
        }];
        // Day 10 of the window: the last seven days hold the October charge.
        let clock = PaceClock::for_window(day(10, 25), day(11, 7), day(11, 3));
        let pace = compute_pace(
            clock,
            day(10, 25),
            1270.0,
            1500.0,
            &fixed_lines,
            &is_flexible,
            &daily,
            None,
        );
        assert!((pace.daily_avg - 10.0).abs() < 1e-9);
        assert!((pace.fixed_expected_to_date - 1200.0).abs() < 1e-9);
    }

    #[test]
    fn each_due_date_in_a_window_counts_its_own_spend() {
        // Housing due on the 1st; October's 1200 rent was paid 1500, November's
        // is still unpaid on November 15.
        let targets = vec![housing_due_on_the_first_with_a_linear_october()[0].clone()];
        let index = TargetIndex::new(&targets);
        let month = |key: &str| MonthlyAmount {
            month: key.to_string(),
            amount: 1200.0,
            full_monthly_amount: 1200.0,
            source: AmountSource::Default,
        };
        let housing = CategoryInsight {
            taxonomy_id: SPENDING_TAXONOMY.to_string(),
            category_id: "cat_housing".to_string(),
            name: "Housing".to_string(),
            color: None,
            icon: None,
            parent_id: None,
            budget: AmountBlock {
                total: 2400.0,
                monthly_breakdown: vec![month("2026-10"), month("2026-11")],
            },
            spent: 1500.0,
            prior_spent: 0.0,
            delta_vs_prior_pct: None,
            remaining: 900.0,
            overspent: false,
            pct_of_total_spent: None,
            txn_count: 1,
        };
        let group = GroupInsight {
            group: crate::budget::BudgetGroup {
                id: "group-needs".to_string(),
                name: "Needs".to_string(),
                key: "needs".to_string(),
                color: None,
                icon: None,
                sort_order: 0,
                is_system: false,
                created_at: Default::default(),
                updated_at: Default::default(),
            },
            budget: AmountBlock {
                total: 2400.0,
                monthly_breakdown: Vec::new(),
            },
            buffer: AmountBlock {
                total: 0.0,
                monthly_breakdown: Vec::new(),
            },
            spent: 1500.0,
            prior_spent: 0.0,
            delta_vs_prior_pct: None,
            remaining: 900.0,
            overspent: false,
            pct_of_total_spent: None,
            categories: vec![housing],
        };
        let daily: Vec<DailySpend> = vec![(day(10, 1), Some("cat_housing".to_string()), 1500.0)];

        let (lines, ids) =
            fixed_lines_for_window(&[group], &index, day(10, 1), day(11, 30), &daily);
        assert!(ids.contains("cat_housing"));
        assert_eq!(lines.len(), 2);
        assert_eq!((lines[0].spent, lines[0].target()), (1500.0, 1200.0));
        assert_eq!((lines[1].spent, lines[1].target()), (0.0, 1200.0));

        let pace = compute_pace(
            PaceClock::for_window(day(10, 1), day(11, 30), day(11, 15)),
            day(10, 1),
            1500.0,
            2400.0,
            &lines,
            &|_, _| false,
            &daily,
            None,
        );
        // 1500 paid for October plus November's 1200 still to come.
        assert!((pace.projected_spend - 2700.0).abs() < 1e-9);
    }

    #[test]
    fn a_window_across_months_paces_each_month_on_its_own_days() {
        // Oct 22 → Nov 7: housing is linear in October (100 prorated to the
        // window's 10 October days) and a bill on November 1.
        let targets = housing_due_on_the_first_with_a_linear_october();
        let index = TargetIndex::new(&targets);
        let entry = |key: &str, amount: f64| MonthlyAmount {
            month: key.to_string(),
            amount,
            full_monthly_amount: amount,
            source: AmountSource::Default,
        };
        let block = |entries: Vec<MonthlyAmount>| AmountBlock {
            total: entries.iter().map(|e| e.amount).sum(),
            monthly_breakdown: entries,
        };
        let group = GroupInsight {
            group: crate::budget::BudgetGroup {
                id: "group-needs".to_string(),
                name: "Needs".to_string(),
                key: "needs".to_string(),
                color: None,
                icon: None,
                sort_order: 0,
                is_system: false,
                created_at: Default::default(),
                updated_at: Default::default(),
            },
            budget: block(Vec::new()),
            buffer: block(Vec::new()),
            spent: 0.0,
            prior_spent: 0.0,
            delta_vs_prior_pct: None,
            remaining: 0.0,
            overspent: false,
            pct_of_total_spent: None,
            categories: vec![CategoryInsight {
                taxonomy_id: SPENDING_TAXONOMY.to_string(),
                category_id: "cat_housing".to_string(),
                name: "Housing".to_string(),
                color: None,
                icon: None,
                parent_id: None,
                budget: block(vec![entry("2026-10", 100.0), entry("2026-11", 1200.0)]),
                spent: 0.0,
                prior_spent: 0.0,
                delta_vs_prior_pct: None,
                remaining: 0.0,
                overspent: false,
                pct_of_total_spent: None,
                txn_count: 0,
            }],
        };

        let curve = flexible_window_curve(&[group], &index, day(10, 22), day(11, 7)).unwrap();
        assert_eq!(curve.total_days(), 17);
        // All of the flexible budget is expected by October 31, half by the 26th.
        assert!((curve.fraction(5) - 0.5).abs() < 1e-9);
        assert!((curve.fraction(10) - 1.0).abs() < 1e-9);
        assert!((curve.fraction(17) - 1.0).abs() < 1e-9);
    }

    #[test]
    fn activity_ids_are_read_once_when_comparison_windows_overlap() {
        // The preceding month is both the comparison window and pace history.
        let ids = unique_activity_ids(["a1", "a2", "a2", "a1"].into_iter());
        assert_eq!(ids, vec!["a1".to_string(), "a2".to_string()]);
    }

    #[test]
    fn daily_spend_buckets_uncategorized_spend_by_local_day() {
        use rust_decimal::Decimal;
        use serde_json::Value;
        use wealthfolio_core::accounts::account_types;
        use wealthfolio_core::activities::{Activity, ActivityStatus};

        let act = activity_on(dt(2026, 5, 13), Decimal::new(10000, 2));
        let mut types = HashMap::new();
        types.insert(
            "account-1".to_string(),
            account_types::CREDIT_CARD.to_string(),
        );
        let daily = daily_spend_by_top(
            &[&act],
            &types,
            &HashSet::new(),
            &AssignmentsByActivity::new(),
            &SplitsByActivity::new(),
            &HashMap::new(),
            &ExclusionIndex::empty(),
            &fx(),
            "USD",
            day(5, 31),
            "",
        );
        assert_eq!(daily, vec![(day(5, 13), None, 100.0)]);

        fn activity_on(
            date: DateTime<Utc>,
            amount: rust_decimal::Decimal,
        ) -> wealthfolio_core::activities::Activity {
            Activity {
                description: None,
                id: format!("act-{}", date.timestamp()),
                account_id: "account-1".to_string(),
                asset_id: None,
                activity_type: "WITHDRAWAL".to_string(),
                activity_type_override: None,
                source_type: None,
                subtype: None,
                status: ActivityStatus::Posted,
                activity_date: date,
                settlement_date: None,
                quantity: None,
                unit_price: None,
                amount: Some(amount),
                fee: None,
                tax: None,
                currency: "USD".to_string(),
                fx_rate: None,
                notes: None,
                metadata: None::<Value>,
                source_system: None,
                source_record_id: None,
                source_group_id: None,
                idempotency_key: None,
                import_run_id: None,
                is_user_modified: false,
                needs_review: false,
                created_at: date,
                updated_at: date,
            }
        }
    }

    // ── aggregate_spend: single-select attribution + uncategorized ────────────

    #[test]
    fn aggregate_attributes_full_amount_to_single_assignment_and_buckets_unassigned_separately() {
        use rust_decimal::Decimal;
        use serde_json::Value;
        use wealthfolio_core::accounts::account_types;
        use wealthfolio_core::activities::{Activity, ActivityStatus};
        use wealthfolio_core::taxonomies::Category;

        let categorized = Activity {
            description: None,
            id: "a1".to_string(),
            account_id: "acct".to_string(),
            asset_id: None,
            activity_type: "WITHDRAWAL".to_string(),
            activity_type_override: None,
            source_type: None,
            subtype: None,
            status: ActivityStatus::Posted,
            activity_date: dt(2026, 5, 10),
            settlement_date: None,
            quantity: None,
            unit_price: None,
            amount: Some(Decimal::new(10000, 2)), // 100.00
            fee: None,
            tax: None,
            currency: "USD".to_string(),
            fx_rate: None,
            notes: None,
            metadata: None::<Value>,
            source_system: None,
            source_record_id: None,
            source_group_id: None,
            idempotency_key: None,
            import_run_id: None,
            is_user_modified: false,
            needs_review: false,
            created_at: dt(2026, 5, 10),
            updated_at: dt(2026, 5, 10),
        };
        let uncategorized = Activity {
            id: "a2".to_string(),
            amount: Some(Decimal::new(5000, 2)), // 50.00
            ..categorized.clone()
        };

        let acts: Vec<&Activity> = vec![&categorized, &uncategorized];
        let mut account_types = HashMap::new();
        account_types.insert("acct".to_string(), account_types::CREDIT_CARD.to_string());

        let mut assignments = HashMap::new();
        assignments.insert(
            "a1".to_string(),
            vec![crate::activity_assignments::ActivityTaxonomyAssignment {
                id: "asg-1".to_string(),
                activity_id: "a1".to_string(),
                taxonomy_id: SPENDING_TAXONOMY.to_string(),
                category_id: "cat_food".to_string(),
                weight: 10_000,
                source: "manual".to_string(),
                created_at: chrono::Utc::now().naive_utc(),
                updated_at: chrono::Utc::now().naive_utc(),
            }],
        );

        let mut meta = HashMap::new();
        meta.insert(
            "cat_food".to_string(),
            Category {
                id: "cat_food".to_string(),
                taxonomy_id: SPENDING_TAXONOMY.to_string(),
                parent_id: None,
                name: "Food".to_string(),
                key: "cat_food".to_string(),
                color: "#000".to_string(),
                icon: None,
                description: None,
                sort_order: 0,
                created_at: chrono::Utc::now().naive_utc(),
                updated_at: chrono::Utc::now().naive_utc(),
            },
        );

        let agg = aggregate_spend(
            &acts,
            &account_types,
            &within_spending_transfer_groups(&acts),
            &assignments,
            &meta,
            &ExclusionIndex::empty(),
            &fx(),
            "USD",
            NaiveDate::from_ymd_opt(2026, 5, 31).unwrap(),
        );
        assert_eq!(agg.total_outflow, Decimal::new(150, 0));
        assert_eq!(agg.uncategorized_spend, Decimal::new(50, 0));
        assert_eq!(agg.uncategorized_count, 1);
        assert_eq!(
            agg.spending_by_top.get("cat_food").unwrap().0,
            Decimal::new(100, 0)
        );
        assert_eq!(agg.spending_by_top.get("cat_food").unwrap().1, 1);

        let day_categories = compute_by_day_by_category(
            &acts,
            &account_types,
            &assignments,
            &ExclusionIndex::empty(),
            "UTC",
            &fx(),
            "USD",
            NaiveDate::from_ymd_opt(2026, 5, 31).unwrap(),
        );
        let by_category: HashMap<String, f64> = day_categories
            .iter()
            .map(|bucket| (bucket.category_id.clone(), bucket.amount))
            .collect();
        assert_eq!(day_categories.len(), 2);
        assert_eq!(by_category.get("cat_food"), Some(&100.0));
        assert_eq!(by_category.get(UNCATEGORIZED_CATEGORY_ID), Some(&50.0));
    }

    // ── by_day_by_category ⟷ spending_by_top reconciliation ───────────────────

    /// The category drill-down drawer reads `by_day_by_category` while the
    /// breakdown table reads `spending_by_top`. They are produced by two
    /// separate loops over the same activities — one keyed by leaf category,
    /// one by root — so nothing but this test stops them drifting apart when
    /// only one loop's classifier, FX date or split handling is changed.
    #[test]
    fn by_day_by_category_rolls_up_to_spending_by_top() {
        use rust_decimal::Decimal;
        use serde_json::Value;
        use wealthfolio_core::accounts::account_types;
        use wealthfolio_core::activities::{Activity, ActivityStatus};
        use wealthfolio_core::taxonomies::Category;

        use crate::activity_assignments::ActivityTaxonomyAssignment;
        use crate::activity_splits::ActivitySplit;
        use crate::budget::service::top_category_id;

        fn activity(id: &str, activity_type: &str, amount: i64, currency: &str) -> Activity {
            Activity {
                description: None,
                id: id.to_string(),
                account_id: "acct".to_string(),
                asset_id: None,
                activity_type: activity_type.to_string(),
                activity_type_override: None,
                source_type: None,
                subtype: None,
                status: ActivityStatus::Posted,
                activity_date: dt(2026, 5, 10),
                settlement_date: None,
                quantity: None,
                unit_price: None,
                amount: Some(Decimal::new(amount, 0)),
                fee: None,
                tax: None,
                currency: currency.to_string(),
                fx_rate: None,
                notes: None,
                metadata: None::<Value>,
                source_system: None,
                source_record_id: None,
                source_group_id: None,
                idempotency_key: None,
                import_run_id: None,
                is_user_modified: false,
                needs_review: false,
                created_at: dt(2026, 5, 10),
                updated_at: dt(2026, 5, 10),
            }
        }

        fn category(id: &str, parent: Option<&str>) -> Category {
            Category {
                id: id.to_string(),
                taxonomy_id: SPENDING_TAXONOMY.to_string(),
                parent_id: parent.map(str::to_string),
                name: id.to_string(),
                key: id.to_string(),
                color: "#000".to_string(),
                icon: None,
                description: None,
                sort_order: 0,
                created_at: chrono::Utc::now().naive_utc(),
                updated_at: chrono::Utc::now().naive_utc(),
            }
        }

        fn assignment(activity_id: &str, category_id: &str) -> ActivityTaxonomyAssignment {
            ActivityTaxonomyAssignment {
                id: format!("asg-{activity_id}"),
                activity_id: activity_id.to_string(),
                taxonomy_id: SPENDING_TAXONOMY.to_string(),
                category_id: category_id.to_string(),
                weight: 10_000,
                source: "manual".to_string(),
                created_at: chrono::Utc::now().naive_utc(),
                updated_at: chrono::Utc::now().naive_utc(),
            }
        }

        fn split(activity_id: &str, category_id: &str, amount: i64, order: i32) -> ActivitySplit {
            ActivitySplit {
                id: format!("split-{activity_id}-{category_id}"),
                activity_id: activity_id.to_string(),
                taxonomy_id: SPENDING_TAXONOMY.to_string(),
                category_id: category_id.to_string(),
                amount: Decimal::new(amount, 0),
                note: None,
                sort_order: order,
                created_at: chrono::Utc::now().naive_utc(),
                updated_at: chrono::Utc::now().naive_utc(),
            }
        }

        // housing → rent → deposit, and food → dining. Three levels, so a
        // direct-children-only rollup would drop `cat_deposit`.
        let meta: HashMap<String, Category> = [
            category("cat_housing", None),
            category("cat_rent", Some("cat_housing")),
            category("cat_deposit", Some("cat_rent")),
            category("cat_food", None),
            category("cat_dining", Some("cat_food")),
        ]
        .into_iter()
        .map(|c| (c.id.clone(), c))
        .collect();

        let on_subcategory = activity("a1", "WITHDRAWAL", 100, "USD");
        let on_parent = activity("a2", "WITHDRAWAL", 40, "USD");
        let split_within_one_parent = activity("a3", "WITHDRAWAL", 90, "USD");
        let split_across_parents = activity("a4", "WITHDRAWAL", 50, "USD");
        let refund = Activity {
            subtype: Some("REFUND".to_string()),
            ..activity("a5", "CREDIT", 25, "USD")
        };
        let foreign = activity("a6", "WITHDRAWAL", 70, "EUR");
        let linked_transfer = Activity {
            source_group_id: Some("grp-1".to_string()),
            ..activity("a7", "TRANSFER_OUT", 500, "USD")
        };
        let unassigned = activity("a8", "WITHDRAWAL", 15, "USD");

        let acts: Vec<&Activity> = vec![
            &on_subcategory,
            &on_parent,
            &split_within_one_parent,
            &split_across_parents,
            &refund,
            &foreign,
            &linked_transfer,
            &unassigned,
        ];

        let mut account_types = HashMap::new();
        account_types.insert("acct".to_string(), account_types::CASH.to_string());

        let assignments: AssignmentsByActivity = [
            ("a1", "cat_rent"),
            ("a2", "cat_housing"),
            ("a5", "cat_rent"),
            ("a6", "cat_dining"),
            ("a7", "cat_rent"),
        ]
        .into_iter()
        .map(|(a, c)| (a.to_string(), vec![assignment(a, c)]))
        .collect();

        let splits: SplitsByActivity = [
            (
                "a3".to_string(),
                vec![
                    split("a3", "cat_rent", 60, 0),
                    split("a3", "cat_deposit", 30, 1),
                ],
            ),
            (
                "a4".to_string(),
                vec![
                    split("a4", "cat_rent", 20, 0),
                    split("a4", "cat_dining", 30, 1),
                ],
            ),
        ]
        .into_iter()
        .collect();

        let fx_as_of = NaiveDate::from_ymd_opt(2026, 5, 31).unwrap();
        let transfer_groups = within_spending_transfer_groups(&acts);

        let agg = aggregate_spend_with_splits(
            &acts,
            &account_types,
            &transfer_groups,
            &assignments,
            &splits,
            &meta,
            &ExclusionIndex::empty(),
            &fx(),
            "USD",
            fx_as_of,
        );
        let buckets = compute_by_day_by_category_with_splits(
            &acts,
            &account_types,
            &assignments,
            &splits,
            &ExclusionIndex::empty(),
            "UTC",
            &fx(),
            "USD",
            fx_as_of,
        );

        // Pin the fixture so a change in classification shows up as more than
        // "both sides moved together".
        //   housing: 100 + 40 + (60 + 30) + 20 − 25 = 225 over 6 allocations
        //   food:    30 + 70 = 100 over 2 allocations
        //   the linked transfer contributes nothing to either
        assert_eq!(
            agg.spending_by_top.get("cat_housing"),
            Some(&(Decimal::new(225, 0), 6))
        );
        assert_eq!(
            agg.spending_by_top.get("cat_food"),
            Some(&(Decimal::new(100, 0), 2))
        );
        assert_eq!(agg.uncategorized_spend, Decimal::new(15, 0));

        // The invariant the drill-down drawer depends on: rolling the leaf
        // buckets up by `top_category_id` reproduces the table's figure.
        let mut rolled: HashMap<String, (f64, u32)> = HashMap::new();
        let mut uncategorized = (0.0_f64, 0_u32);
        for bucket in &buckets {
            assert_eq!(bucket.taxonomy_id, SPENDING_TAXONOMY);
            if bucket.category_id == UNCATEGORIZED_CATEGORY_ID {
                uncategorized.0 += bucket.amount;
                uncategorized.1 += bucket.count;
                continue;
            }
            let entry = rolled
                .entry(top_category_id(&bucket.category_id, &meta))
                .or_insert((0.0, 0));
            entry.0 += bucket.amount;
            entry.1 += bucket.count;
        }

        // Per-key, not set equality: a leaf rooted at a category that no
        // longer exists is legitimately absent from the table.
        for (top_id, (expected_amount, expected_count)) in &agg.spending_by_top {
            let (amount, count) = rolled
                .get(top_id)
                .unwrap_or_else(|| panic!("no buckets rolled up to {top_id}"));
            assert!(
                (amount - decimal_to_f64(*expected_amount)).abs() < 1e-6,
                "{top_id}: buckets summed to {amount}, table shows {expected_amount}",
            );
            assert_eq!(count, expected_count, "{top_id}: allocation count");
        }
        assert!(
            (uncategorized.0 - decimal_to_f64(agg.uncategorized_spend)).abs() < 1e-6,
            "uncategorized: buckets summed to {}, aggregate shows {}",
            uncategorized.0,
            agg.uncategorized_spend,
        );
        assert_eq!(uncategorized.1, agg.uncategorized_count);
    }

    #[test]
    fn aggregate_excludes_category_spend_from_headline_and_series() {
        use rust_decimal::Decimal;
        use serde_json::Value;
        use wealthfolio_core::accounts::account_types;
        use wealthfolio_core::activities::{Activity, ActivityStatus};
        use wealthfolio_core::taxonomies::Category;

        let excluded_spend = Activity {
            description: None,
            id: "a-travel".to_string(),
            account_id: "acct".to_string(),
            asset_id: None,
            activity_type: "WITHDRAWAL".to_string(),
            activity_type_override: None,
            source_type: None,
            subtype: None,
            status: ActivityStatus::Posted,
            activity_date: dt(2026, 5, 10),
            settlement_date: None,
            quantity: None,
            unit_price: None,
            amount: Some(Decimal::new(10000, 2)), // 100.00
            fee: None,
            tax: None,
            currency: "USD".to_string(),
            fx_rate: None,
            notes: None,
            metadata: None::<Value>,
            source_system: None,
            source_record_id: None,
            source_group_id: None,
            idempotency_key: None,
            import_run_id: None,
            is_user_modified: false,
            needs_review: false,
            created_at: dt(2026, 5, 10),
            updated_at: dt(2026, 5, 10),
        };
        let included_spend = Activity {
            id: "a-food".to_string(),
            amount: Some(Decimal::new(5000, 2)), // 50.00
            ..excluded_spend.clone()
        };
        let split_spend = Activity {
            id: "a-split".to_string(),
            amount: Some(Decimal::new(12000, 2)), // 120.00 = 80 food + 40 travel
            ..excluded_spend.clone()
        };
        let uncategorized = Activity {
            id: "a-unc".to_string(),
            amount: Some(Decimal::new(2500, 2)), // 25.00
            ..excluded_spend.clone()
        };

        let acts: Vec<&Activity> = vec![
            &excluded_spend,
            &included_spend,
            &split_spend,
            &uncategorized,
        ];
        let mut account_types = HashMap::new();
        account_types.insert("acct".to_string(), account_types::CREDIT_CARD.to_string());

        let now = chrono::Utc::now().naive_utc();
        let make_assignment = |activity_id: &str, category_id: &str| {
            crate::activity_assignments::ActivityTaxonomyAssignment {
                id: format!("asg-{activity_id}"),
                activity_id: activity_id.to_string(),
                taxonomy_id: SPENDING_TAXONOMY.to_string(),
                category_id: category_id.to_string(),
                weight: 10_000,
                source: "manual".to_string(),
                created_at: now,
                updated_at: now,
            }
        };
        let mut assignments = HashMap::new();
        assignments.insert(
            "a-travel".to_string(),
            vec![make_assignment("a-travel", "cat_travel")],
        );
        assignments.insert(
            "a-food".to_string(),
            vec![make_assignment("a-food", "cat_food")],
        );
        let make_split =
            |category_id: &str, amount: Decimal| crate::activity_splits::ActivitySplit {
                id: format!("split-{category_id}"),
                activity_id: "a-split".to_string(),
                taxonomy_id: SPENDING_TAXONOMY.to_string(),
                category_id: category_id.to_string(),
                amount,
                note: None,
                sort_order: 0,
                created_at: now,
                updated_at: now,
            };
        let mut splits = SplitsByActivity::new();
        splits.insert(
            "a-split".to_string(),
            vec![
                make_split("cat_food", Decimal::new(8000, 2)),
                make_split("cat_travel", Decimal::new(4000, 2)),
            ],
        );

        let make_category = |id: &str| Category {
            id: id.to_string(),
            taxonomy_id: SPENDING_TAXONOMY.to_string(),
            parent_id: None,
            name: id.to_string(),
            key: id.to_string(),
            color: "#000".to_string(),
            icon: None,
            description: None,
            sort_order: 0,
            created_at: now,
            updated_at: now,
        };
        let mut meta = HashMap::new();
        meta.insert("cat_food".to_string(), make_category("cat_food"));
        meta.insert("cat_travel".to_string(), make_category("cat_travel"));
        let exclusions = ExclusionIndex::new(&["cat_travel".to_string()], &meta);

        let fx_as_of = NaiveDate::from_ymd_opt(2026, 5, 31).unwrap();
        let agg = aggregate_spend_with_splits(
            &acts,
            &account_types,
            &within_spending_transfer_groups(&acts),
            &assignments,
            &splits,
            &meta,
            &exclusions,
            &fx(),
            "USD",
            fx_as_of,
        );

        // 50 (food) + 80 (included split lines) + 25 (uncategorized) = 155.
        assert_eq!(agg.total_outflow, Decimal::new(155, 0));
        assert!(!agg.spending_by_top.contains_key("cat_travel"));
        assert_eq!(
            agg.spending_by_top.get("cat_food").unwrap().0,
            Decimal::new(130, 0)
        );
        assert_eq!(agg.uncategorized_spend, Decimal::new(25, 0));
        assert_eq!(agg.uncategorized_count, 1);
        // Headline == Σ by-top + uncategorized (reconciliation invariant 1).
        let by_top_total: Decimal = agg.spending_by_top.values().map(|(v, _)| *v).sum();
        assert_eq!(agg.total_outflow, by_top_total + agg.uncategorized_spend);
        // Only included native outflow is attributed to the source currency.
        assert_eq!(
            agg.native_outflow_by_currency.get("USD").copied(),
            Some(Decimal::new(155, 0))
        );

        // Daily series filters identically, so Σ by_day.spent == headline.
        let by_day = compute_by_day(
            &acts,
            &account_types,
            &assignments,
            &splits,
            &exclusions,
            "UTC",
            &fx(),
            "USD",
            fx_as_of,
        );
        let day_total: f64 = by_day.iter().map(|b| b.spent).sum();
        assert!((day_total - 155.0).abs() < 1e-9);

        // Per-category daily series drops excluded lines and keeps the rest.
        let day_categories = compute_by_day_by_category_with_splits(
            &acts,
            &account_types,
            &assignments,
            &splits,
            &exclusions,
            "UTC",
            &fx(),
            "USD",
            fx_as_of,
        );
        let by_category: HashMap<String, f64> = day_categories
            .iter()
            .map(|bucket| (bucket.category_id.clone(), bucket.amount))
            .collect();
        assert_eq!(by_category.get("cat_food"), Some(&130.0));
        assert_eq!(by_category.get(UNCATEGORIZED_CATEGORY_ID), Some(&25.0));
        assert!(!by_category.contains_key("cat_travel"));
        let day_cat_total: f64 = day_categories.iter().map(|b| b.amount).sum();
        assert!((day_cat_total - 155.0).abs() < 1e-9);
    }

    #[test]
    fn aggregate_emits_income_and_savings_breakdown_rows() {
        use rust_decimal::Decimal;
        use serde_json::Value;
        use wealthfolio_core::accounts::account_types;
        use wealthfolio_core::activities::{Activity, ActivityStatus};

        let income = Activity {
            description: None,
            id: "income".to_string(),
            account_id: "acct".to_string(),
            asset_id: None,
            activity_type: "DEPOSIT".to_string(),
            activity_type_override: None,
            source_type: None,
            subtype: None,
            status: ActivityStatus::Posted,
            activity_date: dt(2026, 5, 10),
            settlement_date: None,
            quantity: None,
            unit_price: None,
            amount: Some(Decimal::new(900000, 2)),
            fee: None,
            tax: None,
            currency: "USD".to_string(),
            fx_rate: None,
            notes: None,
            metadata: None::<Value>,
            source_system: None,
            source_record_id: None,
            source_group_id: None,
            idempotency_key: None,
            import_run_id: None,
            is_user_modified: false,
            needs_review: false,
            created_at: dt(2026, 5, 10),
            updated_at: dt(2026, 5, 10),
        };
        let saving = Activity {
            id: "saving".to_string(),
            activity_type: "TRANSFER_OUT".to_string(),
            amount: Some(Decimal::new(100000, 2)),
            source_group_id: Some("linked-saving-transfer".to_string()),
            ..income.clone()
        };
        let acts: Vec<&Activity> = vec![&income, &saving];
        let mut account_types = HashMap::new();
        account_types.insert("acct".to_string(), account_types::CASH.to_string());

        let now = chrono::Utc::now().naive_utc();
        let mut assignments = HashMap::new();
        assignments.insert(
            "income".to_string(),
            vec![crate::activity_assignments::ActivityTaxonomyAssignment {
                id: "asg-income".to_string(),
                activity_id: "income".to_string(),
                taxonomy_id: INCOME_TAXONOMY.to_string(),
                category_id: "cat_salary".to_string(),
                weight: 10_000,
                source: "manual".to_string(),
                created_at: now,
                updated_at: now,
            }],
        );
        assignments.insert(
            "saving".to_string(),
            vec![crate::activity_assignments::ActivityTaxonomyAssignment {
                id: "asg-saving".to_string(),
                activity_id: "saving".to_string(),
                taxonomy_id: SAVINGS_TAXONOMY.to_string(),
                category_id: "cat_investments".to_string(),
                weight: 10_000,
                source: "manual".to_string(),
                created_at: now,
                updated_at: now,
            }],
        );

        let transfer_groups = within_spending_transfer_groups(&acts);
        let agg = aggregate_spend(
            &acts,
            &account_types,
            &transfer_groups,
            &assignments,
            &HashMap::new(),
            &ExclusionIndex::empty(),
            &fx(),
            "USD",
            NaiveDate::from_ymd_opt(2026, 5, 31).unwrap(),
        );

        assert_eq!(agg.total_income, Decimal::new(9000, 0));
        assert_eq!(agg.total_saved, Decimal::new(1000, 0));
        assert_eq!(
            agg.income_by_category.get("cat_salary").unwrap().0,
            Decimal::new(9000, 0)
        );
        assert_eq!(
            agg.savings_by_category.get("cat_investments").unwrap().0,
            Decimal::new(1000, 0)
        );

        let monthly = compute_by_month(
            &acts,
            &account_types,
            &transfer_groups,
            &assignments,
            &SplitsByActivity::new(),
            &ExclusionIndex::empty(),
            &["2026-05".to_string()],
            "UTC",
            &fx(),
            "USD",
            NaiveDate::from_ymd_opt(2026, 5, 31).unwrap(),
        );
        assert_eq!(monthly[0].income, 9000.0);
        assert_eq!(monthly[0].saved, 1000.0);
    }

    fn flow_activity(
        id: &str,
        activity_type: &str,
        amount: i64,
        currency: &str,
        date: DateTime<Utc>,
    ) -> wealthfolio_core::activities::Activity {
        wealthfolio_core::activities::Activity {
            description: None,
            id: id.to_string(),
            account_id: "acct".to_string(),
            asset_id: None,
            activity_type: activity_type.to_string(),
            activity_type_override: None,
            source_type: None,
            subtype: None,
            status: wealthfolio_core::activities::ActivityStatus::Posted,
            activity_date: date,
            settlement_date: None,
            quantity: None,
            unit_price: None,
            amount: Some(rust_decimal::Decimal::new(amount, 0)),
            fee: None,
            tax: None,
            currency: currency.to_string(),
            fx_rate: None,
            notes: None,
            metadata: None,
            source_system: None,
            source_record_id: None,
            source_group_id: None,
            idempotency_key: None,
            import_run_id: None,
            is_user_modified: false,
            needs_review: false,
            created_at: date,
            updated_at: date,
        }
    }

    /// Same figures as the report's `summarize_adds_back_money_brought_back_from_savings`
    /// test, so the insight headline and the report agree on them.
    #[test]
    fn aggregate_and_months_track_money_brought_back_from_savings() {
        use rust_decimal::Decimal;
        use wealthfolio_core::accounts::account_types;
        use wealthfolio_core::activities::Activity;

        let salary = flow_activity("salary", "DEPOSIT", 1000, "USD", dt(2026, 4, 10));
        let rent = flow_activity("rent", "WITHDRAWAL", 1500, "USD", dt(2026, 4, 12));
        let to_savings = Activity {
            source_group_id: Some("g-out".to_string()),
            ..flow_activity("to-savings", "TRANSFER_OUT", 200, "USD", dt(2026, 4, 20))
        };
        let back = Activity {
            source_group_id: Some("g-in".to_string()),
            ..flow_activity("back", "TRANSFER_IN", 900, "USD", dt(2026, 5, 3))
        };
        let acts: Vec<&Activity> = vec![&salary, &rent, &to_savings, &back];
        let account_types: HashMap<String, String> = acts
            .iter()
            .map(|a| (a.account_id.clone(), account_types::CASH.to_string()))
            .collect();
        let transfer_groups = within_spending_transfer_groups(&acts);

        let agg = aggregate_spend(
            &acts,
            &account_types,
            &transfer_groups,
            &HashMap::new(),
            &HashMap::new(),
            &ExclusionIndex::empty(),
            &fx(),
            "USD",
            NaiveDate::from_ymd_opt(2026, 5, 31).unwrap(),
        );
        assert_eq!(agg.total_income, Decimal::new(1000, 0));
        assert_eq!(agg.total_outflow, Decimal::new(1500, 0));
        assert_eq!(agg.total_saved, Decimal::new(200, 0));
        assert_eq!(agg.total_from_savings, Decimal::new(900, 0));
        // Never categorized, so it has no breakdown of its own and the savings
        // breakdown still sums to `total_saved`.
        let savings_rows: Decimal = agg.savings_by_category.values().map(|(v, _)| *v).sum();
        assert_eq!(savings_rows, agg.total_saved);

        let monthly = compute_by_month(
            &acts,
            &account_types,
            &transfer_groups,
            &HashMap::new(),
            &SplitsByActivity::new(),
            &ExclusionIndex::empty(),
            &["2026-04".to_string(), "2026-05".to_string()],
            "UTC",
            &fx(),
            "USD",
            NaiveDate::from_ymd_opt(2026, 5, 31).unwrap(),
        );
        assert_eq!(monthly[0].saved, 200.0);
        assert_eq!(monthly[0].from_savings, 0.0);
        assert_eq!(monthly[1].saved, 0.0);
        assert_eq!(monthly[1].from_savings, 900.0);
    }

    #[test]
    fn aggregate_flags_money_brought_back_without_a_rate() {
        use wealthfolio_core::accounts::account_types;
        use wealthfolio_core::activities::Activity;

        let back = Activity {
            source_group_id: Some("g-in".to_string()),
            ..flow_activity("back", "TRANSFER_IN", 100, "EUR", dt(2026, 5, 3))
        };
        let acts: Vec<&Activity> = vec![&back];
        let account_types =
            HashMap::from([(back.account_id.clone(), account_types::CASH.to_string())]);

        let agg = aggregate_spend(
            &acts,
            &account_types,
            &within_spending_transfer_groups(&acts),
            &HashMap::new(),
            &HashMap::new(),
            &ExclusionIndex::empty(),
            &failing_cross_currency_fx(),
            "USD",
            NaiveDate::from_ymd_opt(2026, 5, 31).unwrap(),
        );
        assert_eq!(agg.total_from_savings, rust_decimal::Decimal::ZERO);
        assert_eq!(agg.calculation_quality.missing_fx_transactions, 1);
    }

    #[test]
    fn aggregate_excludes_native_outflow_when_fx_conversion_fails() {
        use rust_decimal::Decimal;
        use serde_json::Value;
        use wealthfolio_core::accounts::account_types;
        use wealthfolio_core::activities::{Activity, ActivityStatus};

        let activity = Activity {
            description: None,
            id: "foreign-spend".to_string(),
            account_id: "acct".to_string(),
            asset_id: None,
            activity_type: "WITHDRAWAL".to_string(),
            activity_type_override: None,
            source_type: None,
            subtype: None,
            status: ActivityStatus::Posted,
            activity_date: dt(2026, 5, 10),
            settlement_date: None,
            quantity: None,
            unit_price: None,
            amount: Some(Decimal::new(10000, 2)),
            fee: None,
            tax: None,
            currency: "EUR".to_string(),
            fx_rate: None,
            notes: None,
            metadata: None::<Value>,
            source_system: None,
            source_record_id: None,
            source_group_id: None,
            idempotency_key: None,
            import_run_id: None,
            is_user_modified: false,
            needs_review: false,
            created_at: dt(2026, 5, 10),
            updated_at: dt(2026, 5, 10),
        };
        let acts = vec![&activity];
        let mut account_types = HashMap::new();
        account_types.insert("acct".to_string(), account_types::CREDIT_CARD.to_string());

        let agg = aggregate_spend(
            &acts,
            &account_types,
            &within_spending_transfer_groups(&acts),
            &HashMap::new(),
            &HashMap::new(),
            &ExclusionIndex::empty(),
            &failing_cross_currency_fx(),
            "USD",
            NaiveDate::from_ymd_opt(2026, 5, 31).unwrap(),
        );

        assert_eq!(agg.total_outflow, Decimal::ZERO);
        assert!(agg.native_outflow_by_currency.is_empty());
        assert_eq!(agg.calculation_quality.missing_fx_transactions, 1);
        assert_eq!(
            agg.calculation_quality
                .missing_fx_currencies
                .into_iter()
                .collect::<Vec<_>>(),
            vec!["EUR"]
        );
    }
}
