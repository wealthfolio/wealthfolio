use crate::accounts::{account_supports_purpose, Account, AccountPurpose, AccountServiceTrait};
use crate::errors::{Error, Result};
use crate::goals::goals_model::{
    AccountValuationMap, ApplyRetirementProposal, Goal, GoalFundingRule, GoalFundingRuleInput,
    GoalPlan, GoalSummariesUpdated, GoalSummaryUpdate, GoalUpdate, NewGoal,
    PreparedRetirementSimulationInput, RetirementComparison, RetirementProposal,
    RetirementProposalPlans, SaveGoalPlan,
};
use crate::goals::goals_traits::{GoalRepositoryTrait, GoalServiceTrait};
use crate::planning::retirement::{
    normalize_retirement_plan_ages, required_capital_at_goal_age, RetirementPlan,
    RetirementTimingMode, TaxBucketBalances, TaxProfile,
};
use crate::planning::{
    validate_save_up_input, SaveUpInput, SaveUpOverview, DEFAULT_SAVE_UP_ANNUAL_RETURN,
};
use crate::portfolio::fire::{compute_retirement_overview_with_mode, RetirementOverview};
use crate::utils::time_utils::{parse_user_timezone_or_default, user_today};
use async_trait::async_trait;
use chrono::{Datelike, NaiveDate};
use rust_decimal::prelude::ToPrimitive;
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, RwLock};

/// Existing local valuation services shared by summary and detail calculations.
pub struct GoalValuationServices {
    pub snapshots: Arc<dyn crate::portfolio::snapshot::SnapshotServiceTrait>,
    pub assets: Arc<dyn crate::assets::AssetServiceTrait>,
    pub quotes: Arc<dyn crate::quotes::QuoteServiceTrait>,
    pub fx: Arc<dyn crate::fx::FxServiceTrait>,
    pub base_currency: Arc<RwLock<String>>,
}

const GOAL_LIFECYCLE_ACTIVE: &str = "active";
const GOAL_LIFECYCLE_ACHIEVED: &str = "achieved";
const GOAL_LIFECYCLE_ARCHIVED: &str = "archived";
const RETIREMENT_MIN_ANNUAL_RETURN: f64 = -0.20;
const RETIREMENT_MAX_ANNUAL_RETURN: f64 = 0.50;
const RETIREMENT_MAX_ANNUAL_INVESTMENT_FEE: f64 = 0.10;
const RETIREMENT_MAX_DC_PAYOUT_RATE: f64 = 0.25;
const RETIREMENT_MAX_ANNUAL_VOLATILITY: f64 = 1.0;

impl GoalSummariesUpdated {
    pub fn from_goals(goals: &[Goal], inputs_changed: bool) -> Option<Self> {
        let goal_ids: Vec<_> = goals
            .iter()
            .filter(|goal| inputs_changed || goal.status_lifecycle != GOAL_LIFECYCLE_ARCHIVED)
            .map(|goal| goal.id.clone())
            .collect();
        (!goal_ids.is_empty()).then_some(Self {
            goal_ids,
            inputs_changed,
        })
    }
}

/// Diagnostic categories contain no goal settings, amounts, or provider error text.
pub fn summary_refresh_error_kind(error: &crate::errors::Error) -> &'static str {
    use crate::errors::Error;
    match error {
        Error::Database(_) => "database",
        Error::Validation(_) => "validation",
        Error::CurrencyConversionFailed(_)
        | Error::UnsupportedCurrency(_)
        | Error::InvalidExchangeRate(_) => "valuation",
        Error::MarketData(_) => "market_data",
        _ => "service",
    }
}

// ─── Shared helpers ──────────────────────────────────────────────────────────

/// The goal-age target with recurring spending scaled, asked the way the plan's own
/// target is: from the opening the scaled plan saves up to. A one-time bill stays
/// the amount entered, as on the spending map.
fn spending_scenario_target(
    plan: &RetirementPlan,
    current_portfolio: f64,
    mode: RetirementTimingMode,
    as_of: NaiveDate,
    spending_factor: f64,
) -> Option<f64> {
    let mut scenario = plan.clone();
    scenario.expenses.scale_recurring(spending_factor);
    required_capital_at_goal_age(&scenario, current_portfolio, mode, as_of)
}

/// Makes a proposal's changes to a plan. One-time bills stay as entered.
fn apply_proposal(plan: &mut RetirementPlan, proposal: &RetirementProposal) -> Result<()> {
    if let Some(age) = proposal.retirement_age {
        plan.personal.target_retirement_age = age;
    }
    if let Some(monthly) = proposal.monthly_contribution {
        plan.investment.monthly_contribution = monthly;
    }
    if let Some(factor) = proposal.recurring_spending_factor {
        validate_finite_range("recurringSpendingFactor", factor, 0.0, 10.0)?;
        plan.expenses.scale_recurring(factor);
    }
    Ok(())
}

/// The saved plan with a proposal's changes, checked like any plan about to be saved.
fn plan_with_proposal(
    plan: &RetirementPlan,
    proposal: &RetirementProposal,
) -> Result<RetirementPlan> {
    let mut edited = plan.clone();
    apply_proposal(&mut edited, proposal)?;
    validate_retirement_plan(&edited)?;
    Ok(edited)
}

/// The stored settings with a proposal's changes and nothing else touched: fields
/// this version does not know stay as they are. The amounts written are the ones the
/// comparison used, so the saved plan gives the result that was reviewed.
fn settings_with_proposal(settings_json: &str, proposal: &RetirementProposal) -> Result<String> {
    let invalid = |what: &str| {
        crate::errors::ValidationError::InvalidInput(format!(
            "Invalid retirement plan JSON: {what}"
        ))
    };
    let mut settings: serde_json::Value =
        serde_json::from_str(settings_json).map_err(|e| invalid(&e.to_string()))?;
    let mut edited: RetirementPlan =
        serde_json::from_value(settings.clone()).map_err(|e| invalid(&e.to_string()))?;
    apply_proposal(&mut edited, proposal)?;

    if proposal.retirement_age.is_some() {
        *settings
            .pointer_mut("/personal/targetRetirementAge")
            .ok_or_else(|| invalid("no retirement age"))? =
            edited.personal.target_retirement_age.into();
    }
    if proposal.monthly_contribution.is_some() {
        *settings
            .pointer_mut("/investment/monthlyContribution")
            .ok_or_else(|| invalid("no monthly contribution"))? =
            edited.investment.monthly_contribution.into();
    }
    if proposal.recurring_spending_factor.is_some() {
        let items = settings
            .pointer_mut("/expenses/items")
            .and_then(serde_json::Value::as_array_mut)
            .filter(|items| items.len() == edited.expenses.items.len())
            .ok_or_else(|| invalid("no spending items"))?;
        for (stored, item) in items.iter_mut().zip(&edited.expenses.items) {
            stored["monthlyAmount"] = item.monthly_amount.into();
        }
    }
    Ok(serde_json::to_string(&settings)?)
}

fn extract_plan_dc_linked_account_ids(plan: &RetirementPlan) -> HashSet<String> {
    plan.income_streams
        .iter()
        .filter(|s| s.stream_type == crate::planning::retirement::StreamKind::DefinedContribution)
        .filter_map(|s| s.linked_account_id.clone())
        .collect()
}

fn compute_goal_value_from_shares(
    funding_rules: &[GoalFundingRule],
    valuations: &AccountValuationMap,
) -> f64 {
    let value: f64 = funding_rules
        .iter()
        .filter_map(|r| {
            valuations
                .get(&r.account_id)
                .map(|&v| v * r.share_percent / 100.0)
        })
        .sum();
    if value == 0.0 {
        0.0
    } else {
        value
    }
}

fn funding_valuations_available(
    rules: &[GoalFundingRule],
    valuations: &AccountValuationMap,
    account_service: &dyn AccountServiceTrait,
) -> Result<bool> {
    let missing: Vec<String> = rules
        .iter()
        .filter(|rule| rule.share_percent > 0.0 && !valuations.contains_key(&rule.account_id))
        .map(|rule| rule.account_id.clone())
        .collect();
    if missing.is_empty() {
        return Ok(true);
    }
    // An excluded account still contributes zero, as before. Only an eligible
    // account omitted for incomplete valuation must make this goal unavailable.
    let accounts = account_service
        .get_accounts_by_ids(&missing)?
        .into_iter()
        .filter(|account| account.is_active && !account.is_archived)
        .collect();
    Ok(
        crate::portfolio::valuation::filter_current_valuation_accounts(Some(&missing), accounts)
            .is_empty(),
    )
}

fn has_frozen_goal_value(goal: &Goal) -> bool {
    matches!(
        goal.status_lifecycle.as_str(),
        GOAL_LIFECYCLE_ACHIEVED | GOAL_LIFECYCLE_ARCHIVED
    ) && goal.summary_current_value.is_some()
}

fn build_account_share_totals(rules: &[GoalFundingRule]) -> HashMap<String, f64> {
    let mut totals = HashMap::new();
    for rule in rules {
        *totals.entry(rule.account_id.clone()).or_default() += rule.share_percent;
    }
    totals
}

/// A new retirement plan counts every eligible account in full. Money that
/// savings goals set aside is left out when its value is computed.
fn build_retirement_seed_rules(eligible_accounts: &[Account]) -> Vec<GoalFundingRuleInput> {
    eligible_accounts
        .iter()
        .filter(|a| account_supports_purpose(&a.account_type, AccountPurpose::GoalFunding))
        .map(|a| GoalFundingRuleInput {
            account_id: a.id.clone(),
            share_percent: 100.0,
            tax_bucket: None,
        })
        .collect()
}

/// Savings goals set aside their share of an account. The retirement plan's
/// share is an upper limit instead: it counts up to that share of what the
/// savings goals leave free.
fn cap_retirement_shares(
    retirement_rules: Vec<GoalFundingRule>,
    reserved_totals: &HashMap<String, f64>,
) -> Vec<GoalFundingRule> {
    retirement_rules
        .into_iter()
        .map(|mut rule| {
            let reserved = reserved_totals
                .get(&rule.account_id)
                .copied()
                .unwrap_or(0.0);
            rule.share_percent = rule.share_percent.min((100.0 - reserved).clamp(0.0, 100.0));
            rule
        })
        .collect()
}

/// The accounts a goal sets a share of aside.
fn accounts_with_shares(rules: &[GoalFundingRule]) -> HashSet<String> {
    rules
        .iter()
        .filter(|rule| rule.share_percent > 0.0)
        .map(|rule| rule.account_id.clone())
        .collect()
}

/// The accounts whose share differs between a goal's saved rules and new ones.
fn accounts_with_changed_shares(
    saved: &[GoalFundingRule],
    new: &[GoalFundingRuleInput],
) -> HashSet<String> {
    let saved: HashMap<&str, f64> = saved
        .iter()
        .map(|rule| (rule.account_id.as_str(), rule.share_percent))
        .collect();
    let new: HashMap<&str, f64> = new
        .iter()
        .map(|rule| (rule.account_id.as_str(), rule.share_percent))
        .collect();
    saved
        .keys()
        .chain(new.keys())
        .filter(|account| saved.get(*account) != new.get(*account))
        .map(|account| (*account).to_string())
        .collect()
}

/// When the row at `age` starts: today for this year's, 1 January for a later one.
fn date_for_plan_age(plan: &RetirementPlan, age: u32, as_of: NaiveDate) -> Option<String> {
    let rows = age.checked_sub(plan.calendar().first_age)?;
    let date = if rows == 0 {
        as_of
    } else {
        NaiveDate::from_ymd_opt(as_of.year().checked_add(i32::try_from(rows).ok()?)?, 1, 1)?
    };
    Some(date.format("%Y-%m-%d").to_string())
}

fn compute_summary_current_value(
    goal: &Goal,
    funding_rules: &[GoalFundingRule],
    valuations: &AccountValuationMap,
) -> f64 {
    if matches!(
        goal.status_lifecycle.as_str(),
        GOAL_LIFECYCLE_ACHIEVED | GOAL_LIFECYCLE_ARCHIVED
    ) {
        goal.summary_current_value
            .unwrap_or_else(|| compute_goal_value_from_shares(funding_rules, valuations))
    } else {
        compute_goal_value_from_shares(funding_rules, valuations)
    }
}

fn retirement_goal_health_from_overview_status(status: &str) -> String {
    match status {
        "achieved" | "on_track" => "on_track".to_string(),
        "at_risk" => "at_risk".to_string(),
        "off_track" => "off_track".to_string(),
        _ => "not_applicable".to_string(),
    }
}

fn invalid_input(message: impl Into<String>) -> Result<()> {
    Err(crate::errors::ValidationError::InvalidInput(message.into()).into())
}

fn validate_finite_range(label: &str, value: f64, min: f64, max: f64) -> Result<()> {
    if !value.is_finite() || value < min || value > max {
        invalid_input(format!(
            "{label} must be between {:.0}% and {:.0}%",
            min * 100.0,
            max * 100.0
        ))
    } else {
        Ok(())
    }
}

fn validate_non_negative_amount(label: &str, value: f64) -> Result<()> {
    if !value.is_finite() || value < 0.0 {
        invalid_input(format!("{label} cannot be negative"))
    } else {
        Ok(())
    }
}

fn validate_goal_lifecycle(status_lifecycle: &str) -> Result<()> {
    if matches!(
        status_lifecycle,
        GOAL_LIFECYCLE_ACTIVE | GOAL_LIFECYCLE_ACHIEVED | GOAL_LIFECYCLE_ARCHIVED
    ) {
        Ok(())
    } else {
        Err(crate::errors::ValidationError::InvalidInput(format!(
            "Unsupported goal lifecycle '{}'",
            status_lifecycle
        ))
        .into())
    }
}

fn validate_goal_funding_capacity(
    goal_id: &str,
    rules: &[GoalFundingRuleInput],
    participating_rules: &[GoalFundingRule],
) -> Result<()> {
    let mut account_totals: HashMap<String, f64> = HashMap::new();
    for r in participating_rules {
        if r.goal_id != goal_id {
            *account_totals.entry(r.account_id.clone()).or_default() += r.share_percent;
        }
    }

    for rule in rules {
        let total = account_totals.entry(rule.account_id.clone()).or_default();
        let used_elsewhere = *total;
        let combined = used_elsewhere + rule.share_percent;
        if combined > 100.0 {
            let max_available = (100.0 - used_elsewhere).max(0.0);
            return Err(crate::errors::ValidationError::InvalidInput(format!(
                "Account '{}' is overallocated: requested {:.1}%, used elsewhere {:.1}%, max available {:.1}%",
                rule.account_id, rule.share_percent, used_elsewhere, max_available
            ))
            .into());
        }
        *total = combined;
    }

    Ok(())
}

fn funding_rules_as_input(rules: Vec<GoalFundingRule>) -> Vec<GoalFundingRuleInput> {
    rules
        .into_iter()
        .map(|rule| GoalFundingRuleInput {
            account_id: rule.account_id,
            share_percent: rule.share_percent,
            tax_bucket: rule.tax_bucket,
        })
        .collect()
}

fn is_supported_tax_bucket(tax_bucket: Option<&str>) -> bool {
    matches!(
        tax_bucket,
        None | Some("taxable")
            | Some("tax_deferred")
            | Some("tax-deferred")
            | Some("tax_free")
            | Some("tax-free")
    )
}

fn compute_tax_bucket_balances(
    funding_rules: &[GoalFundingRule],
    valuations: &AccountValuationMap,
) -> TaxBucketBalances {
    let mut balances = TaxBucketBalances::default();
    for rule in funding_rules {
        if let Some(&value) = valuations.get(&rule.account_id) {
            let share_value = (value * rule.share_percent / 100.0).max(0.0);
            match rule.tax_bucket.as_deref() {
                Some("tax_deferred") | Some("tax-deferred") => balances.tax_deferred += share_value,
                Some("tax_free") | Some("tax-free") => balances.tax_free += share_value,
                Some("taxable") | None => balances.taxable += share_value,
                Some(unknown) => {
                    log::warn!(
                        "Unknown goal funding tax bucket '{unknown}' for rule {}; treating as taxable",
                        rule.id
                    );
                    balances.taxable += share_value;
                }
            }
        }
    }
    balances
}

pub fn validate_retirement_plan(plan: &RetirementPlan) -> Result<()> {
    let p = &plan.personal;
    if p.current_age >= p.planning_horizon_age {
        return invalid_input("Current age must be less than planning horizon");
    }
    // The plan's first year is the age turned this calendar year, which a birthday
    // still to come puts one above the current age.
    if p.target_retirement_age < plan.calendar().first_age {
        return invalid_input("Target retirement age must not be before current age");
    }
    if p.target_retirement_age > p.planning_horizon_age {
        return invalid_input("Target retirement age must be before planning horizon");
    }
    if let Some(value) = p.current_annual_salary {
        validate_non_negative_amount("Current salary", value)?;
    }
    if let Some(value) = p.salary_growth_rate {
        validate_finite_range("Salary growth", value, -0.50, 0.50)?;
    }
    for (bucket, _) in plan.expenses.all_buckets() {
        validate_non_negative_amount("Retirement spending", bucket.monthly_amount)?;
        if let Some(rate) = bucket.inflation_rate {
            validate_finite_range("Spending inflation override", rate, -0.10, 0.20)?;
        }
        if let (Some(start_age), Some(end_age)) = (bucket.start_age, bucket.end_age) {
            if start_age >= end_age {
                return invalid_input("Spending To age must be after From age");
            }
        }
        if bucket.applies_while_saving == Some(true) && !bucket.is_single_year() {
            return invalid_input("Only a one-time expense can apply before retirement");
        }
    }
    let i = &plan.investment;
    validate_finite_range(
        "Return before retirement",
        i.pre_retirement_annual_return,
        RETIREMENT_MIN_ANNUAL_RETURN,
        RETIREMENT_MAX_ANNUAL_RETURN,
    )?;
    validate_finite_range(
        "Return during retirement",
        i.retirement_annual_return,
        RETIREMENT_MIN_ANNUAL_RETURN,
        RETIREMENT_MAX_ANNUAL_RETURN,
    )?;
    validate_finite_range(
        "Annual investment fee",
        i.annual_investment_fee_rate,
        0.0,
        RETIREMENT_MAX_ANNUAL_INVESTMENT_FEE,
    )?;
    validate_finite_range(
        "Annual volatility",
        i.annual_volatility,
        0.0,
        RETIREMENT_MAX_ANNUAL_VOLATILITY,
    )?;
    validate_finite_range("Inflation", i.inflation_rate, -0.10, 0.20)?;
    validate_non_negative_amount("Monthly contribution", i.monthly_contribution)?;
    validate_finite_range(
        "Contribution growth",
        i.contribution_growth_rate,
        -0.50,
        0.50,
    )?;
    if i.pre_retirement_annual_return - i.annual_investment_fee_rate <= -0.99
        || i.retirement_annual_return - i.annual_investment_fee_rate <= -0.99
    {
        return invalid_input("Return after fees must be greater than -99%");
    }
    for stream in &plan.income_streams {
        if stream.start_age > p.planning_horizon_age {
            return invalid_input("Income start age must be within the planning horizon");
        }
        if stream
            .end_age
            .is_some_and(|end_age| end_age <= stream.start_age)
        {
            return invalid_input("Income Until age must be after its start age");
        }
        // A fund and income that repeats are never one-time.
        if stream.applies_while_saving == Some(true) && !stream.is_single_year() {
            return invalid_input("Only one-time income can apply before retirement");
        }
        if let Some(value) = stream.monthly_amount {
            validate_non_negative_amount("Income amount", value)?;
        }
        if let Some(value) = stream.annual_growth_rate {
            validate_finite_range("Income growth", value, -0.10, 0.20)?;
        }
        if let Some(value) = stream.current_value {
            validate_non_negative_amount("Defined-contribution current value", value)?;
        }
        if let Some(value) = stream.monthly_contribution {
            validate_non_negative_amount("Defined-contribution contribution", value)?;
        }
        if let Some(value) = stream.accumulation_return {
            validate_finite_range(
                "Defined-contribution return",
                value,
                RETIREMENT_MIN_ANNUAL_RETURN,
                RETIREMENT_MAX_ANNUAL_RETURN,
            )?;
        }
        if let Some(value) = stream.payout_rate {
            validate_finite_range(
                "Defined-contribution payout rate",
                value,
                0.0,
                RETIREMENT_MAX_DC_PAYOUT_RATE,
            )?;
        }
        if let Some(value) = stream.post_payout_return {
            validate_finite_range(
                "Defined-contribution return during payout",
                value,
                RETIREMENT_MIN_ANNUAL_RETURN,
                RETIREMENT_MAX_ANNUAL_RETURN,
            )?;
        }
        if stream.is_drawdown()
            && stream.current_value.unwrap_or(0.0) <= 0.0
            && stream.monthly_contribution.unwrap_or(0.0) <= 0.0
        {
            return invalid_input(
                "A drawdown fund needs a balance or contributions to draw against",
            );
        }
    }
    if let Some(ref tax) = plan.tax {
        validate_finite_range(
            "Taxable withdrawal tax rate",
            tax.taxable_withdrawal_rate,
            0.0,
            1.0,
        )?;
        validate_finite_range(
            "Tax-deferred withdrawal tax rate",
            tax.tax_deferred_withdrawal_rate,
            0.0,
            1.0,
        )?;
        validate_finite_range(
            "Tax-free withdrawal tax rate",
            tax.tax_free_withdrawal_rate,
            0.0,
            1.0,
        )?;
        if let Some(rate) = tax.early_withdrawal_penalty_rate {
            validate_finite_range("Early withdrawal penalty", rate, 0.0, 1.0)?;
        }
    }
    // Reject duplicate linkedAccountId values across DC streams
    let dc_linked_ids: Vec<&str> = plan
        .income_streams
        .iter()
        .filter(|s| s.stream_type == crate::planning::retirement::StreamKind::DefinedContribution)
        .filter_map(|s| s.linked_account_id.as_deref())
        .collect();
    let mut seen = HashSet::new();
    for id in &dc_linked_ids {
        if !seen.insert(*id) {
            return Err(crate::errors::ValidationError::InvalidInput(format!(
                "Duplicate linked account '{}' across DC income streams",
                id
            ))
            .into());
        }
    }
    Ok(())
}

pub struct GoalService<T: GoalRepositoryTrait> {
    goal_repo: Arc<T>,
    account_service: Arc<dyn AccountServiceTrait>,
    timezone: Arc<RwLock<String>>,
    valuations: Option<GoalValuationServices>,
    // The SQLite writer orders writes, but not a refresh's read/compute/write sequence.
    // Share this guard between job-end and post-edit refreshes, including valuation reads.
    summary_refresh: tokio::sync::Mutex<()>,
}

impl<T: GoalRepositoryTrait> GoalService<T> {
    pub fn new(goal_repo: Arc<T>, account_service: Arc<dyn AccountServiceTrait>) -> Self {
        GoalService {
            goal_repo,
            account_service,
            timezone: Arc::new(RwLock::new(String::new())),
            valuations: None,
            summary_refresh: tokio::sync::Mutex::new(()),
        }
    }

    pub fn with_timezone(mut self, timezone: Arc<RwLock<String>>) -> Self {
        self.timezone = timezone;
        self
    }

    pub fn with_valuation_services(mut self, services: GoalValuationServices) -> Self {
        self.valuations = Some(services);
        self
    }

    fn today(&self) -> chrono::NaiveDate {
        user_today(parse_user_timezone_or_default(
            &self
                .timezone
                .read()
                .unwrap_or_else(|poisoned| poisoned.into_inner()),
        ))
    }

    fn validate_goal_funding_accounts(&self, account_ids: &HashSet<String>) -> Result<()> {
        if account_ids.is_empty() {
            return Ok(());
        }

        let requested: Vec<String> = account_ids.iter().cloned().collect();
        let accounts = self.account_service.get_accounts_by_ids(&requested)?;
        let accounts_by_id: HashMap<String, Account> = accounts
            .into_iter()
            .map(|account| (account.id.clone(), account))
            .collect();

        for account_id in requested {
            let account = accounts_by_id.get(&account_id).ok_or_else(|| {
                crate::errors::ValidationError::InvalidInput(format!(
                    "Account '{}' does not exist",
                    account_id
                ))
            })?;
            if !account_supports_purpose(&account.account_type, AccountPurpose::GoalFunding) {
                return Err(crate::errors::ValidationError::InvalidInput(format!(
                    "Account '{}' is not eligible for goal funding",
                    account_id
                ))
                .into());
            }
        }

        Ok(())
    }

    /// Shares that active savings goals set aside. The retirement plan's shares
    /// only limit what it counts, so they never take capacity from other goals.
    fn load_reserved_funding_rules(&self) -> Result<Vec<GoalFundingRule>> {
        let retirement_goal_ids: HashSet<String> = self
            .goal_repo
            .load_goals()?
            .into_iter()
            .filter(|goal| goal.goal_type == "retirement")
            .map(|goal| goal.id)
            .collect();
        Ok(self
            .goal_repo
            .load_participating_funding_rules()?
            .into_iter()
            .filter(|rule| !retirement_goal_ids.contains(&rule.goal_id))
            .collect())
    }

    /// What active savings goals plan to add each month, read from their own plans.
    /// A goal past its target date has stopped saving; one without a plan adds nothing.
    fn savings_goals_monthly_contribution(&self, as_of: NaiveDate) -> Result<f64> {
        let mut total = 0.0;
        for goal in self.goal_repo.load_goals()? {
            if goal.goal_type == "retirement" || goal.status_lifecycle != GOAL_LIFECYCLE_ACTIVE {
                continue;
            }
            let target_passed = goal
                .target_date
                .as_deref()
                .and_then(|date| date.get(..10))
                .and_then(|date| NaiveDate::parse_from_str(date, "%Y-%m-%d").ok())
                .is_some_and(|date| date < as_of);
            if target_passed {
                continue;
            }
            let Some(plan) = self.goal_repo.load_goal_plan(&goal.id)? else {
                continue;
            };
            let monthly = serde_json::from_str::<serde_json::Value>(&plan.settings_json)
                .ok()
                .and_then(|settings| settings.get("monthlyContribution").and_then(|v| v.as_f64()))
                .filter(|amount| amount.is_finite() && *amount > 0.0)
                .unwrap_or(0.0);
            total += monthly;
        }
        Ok(total)
    }

    /// The shares a goal's value is computed from.
    fn load_counted_funding_rules(&self, goal: &Goal) -> Result<Vec<GoalFundingRule>> {
        let rules = self.goal_repo.load_funding_rules(&goal.id)?;
        if goal.goal_type != "retirement" {
            return Ok(rules);
        }
        let reserved = build_account_share_totals(&self.load_reserved_funding_rules()?);
        Ok(cap_retirement_shares(rules, &reserved))
    }

    /// A savings goal's shares and lifecycle change what the retirement plan
    /// counts, on the accounts where its reserved share changed. Best effort, like
    /// the refresh after an update: the next summary refresh corrects a failure.
    /// Callers hold the summary refresh guard.
    async fn refresh_retirement_summary(&self, changed_accounts: &HashSet<String>) {
        if changed_accounts.is_empty() {
            return;
        }
        let refreshed: Result<()> = async {
            let Some(goal) = self.goal_repo.load_goals()?.into_iter().find(|goal| {
                goal.goal_type == "retirement" && goal.status_lifecycle == GOAL_LIFECYCLE_ACTIVE
            }) else {
                return Ok(());
            };
            // Recomputing the plan is most of a save's time. A change on accounts the
            // plan has no share in leaves what it counts as it was.
            let counts_a_changed_account = self
                .goal_repo
                .load_funding_rules(&goal.id)?
                .iter()
                .any(|rule| changed_accounts.contains(&rule.account_id));
            if !counts_a_changed_account {
                return Ok(());
            }
            let valuations = self.current_valuation_map().await?;
            self.refresh_summary_with_valuations(&goal.id, &valuations)
                .await?;
            Ok(())
        }
        .await;
        if let Err(error) = refreshed {
            log::warn!(
                "Retirement summary refresh failed after a savings goal change ({})",
                summary_refresh_error_kind(&error)
            );
        }
    }

    async fn refresh_summary_with_valuations(
        &self,
        goal_id: &str,
        valuations: &AccountValuationMap,
    ) -> Result<Goal> {
        let goal = self.goal_repo.load_goal(goal_id)?;
        if goal.status_lifecycle == GOAL_LIFECYCLE_ARCHIVED {
            return Ok(goal);
        }
        let rules = self.load_counted_funding_rules(&goal)?;
        if !has_frozen_goal_value(&goal)
            && !funding_valuations_available(&rules, valuations, self.account_service.as_ref())?
        {
            self.goal_repo
                .update_goal_summary_fields(
                    goal_id,
                    GoalSummaryUpdate {
                        summary_target_amount: goal.target_amount,
                        summary_current_value: None,
                        summary_progress: None,
                        projected_completion_date: None,
                        projected_value_at_target_date: None,
                        status_health: "not_applicable".into(),
                    },
                )
                .await?;
            return self.goal_repo.load_goal(goal_id);
        }
        let current = compute_summary_current_value(&goal, &rules, valuations);
        let mut update = GoalSummaryUpdate {
            summary_target_amount: goal.target_amount,
            summary_current_value: Some(current),
            summary_progress: goal
                .target_amount
                .filter(|t| *t > 0.0)
                .map(|t| (current / t).clamp(0.0, 1.0)),
            projected_completion_date: None,
            projected_value_at_target_date: None,
            status_health: "not_applicable".into(),
        };
        let projection: Result<()> = async {
            if goal.goal_type == "retirement" {
                update.summary_target_amount = None;
                update.summary_progress = None;
                if self.goal_repo.load_goal_plan(goal_id)?.is_some() {
                    let as_of = self.today();
                    let prepared = self.prepare_retirement_input(goal_id, valuations, as_of)?;
                    let overview = compute_retirement_overview_with_mode(
                        &prepared.plan,
                        prepared.current_portfolio,
                        prepared.planner_mode,
                        as_of,
                    );
                    // Today's money, like the current value beside it and the planner's hero.
                    let target = &overview.target_reconciliation;
                    update.summary_target_amount = overview
                        .required_capital_reachable
                        .then_some(target.required_capital_today_value);
                    update.summary_progress = update.summary_target_amount.map(|t| {
                        if t > 0.0 {
                            (current / t).clamp(0.0, 1.0)
                        } else {
                            1.0
                        }
                    });
                    let age = match prepared.planner_mode {
                        RetirementTimingMode::Fire => {
                            overview.fi_age.or(overview.suggested_goal_age_if_unchanged)
                        }
                        RetirementTimingMode::Traditional => {
                            Some(prepared.plan.personal.target_retirement_age)
                        }
                    };
                    update.projected_completion_date =
                        age.and_then(|age| date_for_plan_age(&prepared.plan, age, as_of));
                    update.projected_value_at_target_date =
                        Some(target.portfolio_at_target_today_value);
                    update.status_health =
                        retirement_goal_health_from_overview_status(&overview.status);
                }
            } else {
                let overview = self.compute_save_up_overview(goal_id, valuations).await?;
                update.summary_target_amount = Some(overview.target_amount);
                update.summary_progress = Some(overview.progress);
                update.projected_value_at_target_date = goal
                    .target_date
                    .as_ref()
                    .map(|_| overview.projected_value_at_target_date);
                update.projected_completion_date = overview.projected_completion_date;
                update.status_health = overview.health;
            }
            Ok(())
        }
        .await;
        if let Err(error) = projection {
            if !matches!(error, crate::errors::Error::Validation(_)) {
                return Err(error);
            }
            // Invalid stored projection inputs cannot retain a misleading green forecast.
            log::warn!("Invalid projection inputs for goal {}", goal_id);
            update.projected_completion_date = None;
            update.projected_value_at_target_date = None;
            update.status_health = "not_applicable".into();
        }
        if goal.status_lifecycle == GOAL_LIFECYCLE_ACHIEVED {
            update.status_health = "on_track".into();
        }
        self.goal_repo
            .update_goal_summary_fields(goal_id, update)
            .await?;
        self.goal_repo.load_goal(goal_id)
    }

    fn prepare_retirement_input(
        &self,
        goal_id: &str,
        valuation_map: &AccountValuationMap,
        as_of: NaiveDate,
    ) -> Result<PreparedRetirementSimulationInput> {
        let goal = self.goal_repo.load_goal(goal_id)?;
        if goal.goal_type != "retirement" {
            return Err(crate::errors::ValidationError::InvalidInput(format!(
                "Goal {} is not a retirement goal",
                goal_id
            ))
            .into());
        }

        let stored_plan = self.goal_repo.load_goal_plan(goal_id)?.ok_or_else(|| {
            crate::errors::ValidationError::InvalidInput(format!(
                "No plan found for goal {}",
                goal_id
            ))
        })?;
        let funding_rules = self.load_counted_funding_rules(&goal)?;
        let planner_mode =
            RetirementTimingMode::from_str(stored_plan.planner_mode.as_deref().unwrap_or("fire"));

        let mut retirement_plan: RetirementPlan = serde_json::from_str(&stored_plan.settings_json)?;
        normalize_retirement_plan_ages(&mut retirement_plan, as_of);
        validate_retirement_plan(&retirement_plan)?;

        if !funding_valuations_available(
            &funding_rules,
            valuation_map,
            self.account_service.as_ref(),
        )? {
            return Err(Error::Unexpected(
                "A funding account value is unavailable; check missing exchange rates or prices"
                    .into(),
            ));
        }
        let current_portfolio = compute_goal_value_from_shares(&funding_rules, valuation_map);
        let bucket_balances = compute_tax_bucket_balances(&funding_rules, valuation_map);

        let tax = retirement_plan.tax.get_or_insert(TaxProfile {
            taxable_withdrawal_rate: 0.0,
            tax_deferred_withdrawal_rate: 0.0,
            tax_free_withdrawal_rate: 0.0,
            early_withdrawal_penalty_rate: None,
            early_withdrawal_penalty_age: None,
            country_code: None,
            withdrawal_buckets: TaxBucketBalances::default(),
        });
        tax.withdrawal_buckets = bucket_balances;

        Ok(PreparedRetirementSimulationInput {
            plan: retirement_plan,
            current_portfolio,
            planner_mode,
            plan_version: stored_plan.version,
        })
    }

    /// The overview of a plan already prepared from a goal's saved funding and values.
    fn overview_of(
        &self,
        plan: &RetirementPlan,
        current_portfolio: f64,
        planner_mode: RetirementTimingMode,
        as_of: NaiveDate,
    ) -> Result<RetirementOverview> {
        let mut overview =
            compute_retirement_overview_with_mode(plan, current_portfolio, planner_mode, as_of);

        if matches!(planner_mode, RetirementTimingMode::Fire) {
            let scenario_target = |factor| {
                spending_scenario_target(plan, current_portfolio, planner_mode, as_of, factor)
            };
            overview.lean_required_capital_at_goal_age = scenario_target(0.7);
            overview.fat_required_capital_at_goal_age = scenario_target(1.5);
        }
        overview.savings_goals_monthly_contribution =
            self.savings_goals_monthly_contribution(as_of)?;
        Ok(overview)
    }
}

#[async_trait]
impl<T: GoalRepositoryTrait + Send + Sync> GoalServiceTrait for GoalService<T> {
    fn get_goals(&self) -> Result<Vec<Goal>> {
        self.goal_repo.load_goals()
    }

    fn get_goal(&self, goal_id: &str) -> Result<Goal> {
        self.goal_repo.load_goal(goal_id)
    }

    async fn create_goal(&self, new_goal: NewGoal) -> Result<Goal> {
        let is_retirement = new_goal.goal_type == "retirement";
        if let Some(status_lifecycle) = new_goal.status_lifecycle.as_deref() {
            validate_goal_lifecycle(status_lifecycle)?;
        }

        if is_retirement {
            let goals = self.goal_repo.load_goals()?;
            let existing = goals.iter().any(|g| {
                g.goal_type == "retirement" && g.status_lifecycle != GOAL_LIFECYCLE_ARCHIVED
            });
            if existing {
                return Err(crate::errors::ValidationError::InvalidInput(
                    "Only one active retirement goal is allowed".to_string(),
                )
                .into());
            }
        }

        if is_retirement {
            let eligible = self.account_service.get_active_non_archived_accounts()?;
            let seed_rules = build_retirement_seed_rules(&eligible);
            self.goal_repo
                .insert_goal_with_funding(new_goal, seed_rules)
                .await
        } else {
            self.goal_repo.insert_new_goal(new_goal).await
        }
    }

    async fn update_goal(&self, update: GoalUpdate) -> Result<Goal> {
        let _guard = self.summary_refresh.lock().await;
        let GoalUpdate {
            goal: mut updated_goal_data,
            target_date,
        } = update;
        let existing = self.goal_repo.load_goal(&updated_goal_data.id)?;
        updated_goal_data.target_date = target_date.unwrap_or_else(|| existing.target_date.clone());
        if existing.goal_type != updated_goal_data.goal_type {
            return Err(crate::errors::ValidationError::InvalidInput(
                "Goal type cannot be changed after creation".to_string(),
            )
            .into());
        }
        validate_goal_lifecycle(&updated_goal_data.status_lifecycle)?;
        if updated_goal_data.goal_type == "retirement"
            && updated_goal_data.status_lifecycle != GOAL_LIFECYCLE_ARCHIVED
        {
            let goals = self.goal_repo.load_goals()?;
            let existing_retirement = goals.iter().any(|g| {
                g.id != updated_goal_data.id
                    && g.goal_type == "retirement"
                    && g.status_lifecycle != GOAL_LIFECYCLE_ARCHIVED
            });
            if existing_retirement {
                return Err(crate::errors::ValidationError::InvalidInput(
                    "Only one active retirement goal is allowed".to_string(),
                )
                .into());
            }
        }
        let reserves_shares = updated_goal_data.goal_type != "retirement";
        if reserves_shares
            && existing.status_lifecycle != GOAL_LIFECYCLE_ACTIVE
            && updated_goal_data.status_lifecycle == GOAL_LIFECYCLE_ACTIVE
        {
            let rules =
                funding_rules_as_input(self.goal_repo.load_funding_rules(&updated_goal_data.id)?);
            let reserved_rules = self.load_reserved_funding_rules()?;
            validate_goal_funding_capacity(&updated_goal_data.id, &rules, &reserved_rules)?;
        }
        // Compare under the same guard as the write. A runtime-side comparison
        // could miss an input change when another edit lands between read and save.
        let needs_refresh = existing.target_amount != updated_goal_data.target_amount
            || existing.target_date != updated_goal_data.target_date
            || existing.status_lifecycle != updated_goal_data.status_lifecycle
            || existing.currency != updated_goal_data.currency;
        // Becoming active sets the goal's shares aside; leaving active releases them.
        let lifecycle_accounts =
            if reserves_shares && existing.status_lifecycle != updated_goal_data.status_lifecycle {
                accounts_with_shares(&self.goal_repo.load_funding_rules(&updated_goal_data.id)?)
            } else {
                HashSet::new()
            };
        let saved = self.goal_repo.update_goal(updated_goal_data).await?;
        self.refresh_retirement_summary(&lifecycle_accounts).await;
        if needs_refresh && saved.status_lifecycle != GOAL_LIFECYCLE_ARCHIVED {
            let refreshed = async {
                let valuations = self.current_valuation_map().await?;
                self.refresh_summary_with_valuations(&saved.id, &valuations)
                    .await
            }
            .await;
            match refreshed {
                Ok(goal) => return Ok(goal),
                Err(error) => log::warn!(
                    "Goal summary refresh failed after updating {} ({})",
                    saved.id,
                    summary_refresh_error_kind(&error)
                ),
            }
        }
        Ok(saved)
    }

    async fn delete_goal(&self, goal_id_to_delete: String) -> Result<usize> {
        let _guard = self.summary_refresh.lock().await;
        // Read before the delete removes them: the shares an active savings goal releases.
        let released_accounts = match self.goal_repo.load_goal(&goal_id_to_delete) {
            Ok(goal)
                if goal.goal_type != "retirement"
                    && goal.status_lifecycle == GOAL_LIFECYCLE_ACTIVE =>
            {
                accounts_with_shares(&self.goal_repo.load_funding_rules(&goal.id)?)
            }
            _ => HashSet::new(),
        };
        let deleted = self.goal_repo.delete_goal(goal_id_to_delete).await?;
        if deleted > 0 {
            self.refresh_retirement_summary(&released_accounts).await;
        }
        Ok(deleted)
    }

    fn get_goal_funding(&self, goal_id: &str) -> Result<Vec<GoalFundingRule>> {
        self.goal_repo.load_funding_rules(goal_id)
    }

    async fn save_goal_funding(
        &self,
        goal_id: &str,
        rules: Vec<GoalFundingRuleInput>,
    ) -> Result<Vec<GoalFundingRule>> {
        let _guard = self.summary_refresh.lock().await;
        let goal = self.goal_repo.load_goal(goal_id)?;
        let is_retirement = goal.goal_type == "retirement";

        // Reject duplicate accountId entries
        let mut seen_accounts = HashSet::new();
        for rule in &rules {
            if !seen_accounts.insert(rule.account_id.clone()) {
                return Err(crate::errors::ValidationError::InvalidInput(format!(
                    "Duplicate account '{}' in funding rules",
                    rule.account_id
                ))
                .into());
            }
        }

        // Validate share_percent range
        for rule in &rules {
            if !(0.0..=100.0).contains(&rule.share_percent) {
                return Err(crate::errors::ValidationError::InvalidInput(
                    "share_percent must be between 0 and 100".to_string(),
                )
                .into());
            }
        }
        if is_retirement {
            for rule in &rules {
                if !is_supported_tax_bucket(rule.tax_bucket.as_deref()) {
                    return Err(crate::errors::ValidationError::InvalidInput(format!(
                        "Unsupported tax bucket '{}'",
                        rule.tax_bucket.as_deref().unwrap_or_default()
                    ))
                    .into());
                }
            }
        }

        self.validate_goal_funding_accounts(&seen_accounts)?;

        // Clear tax_bucket for non-retirement goals
        let rules: Vec<GoalFundingRuleInput> = if is_retirement {
            rules
        } else {
            rules
                .into_iter()
                .map(|mut r| {
                    r.tax_bucket = None;
                    r
                })
                .collect()
        };

        // Validate DC-linked accounts not in rules
        if is_retirement {
            if let Ok(Some(plan)) = self.goal_repo.load_goal_plan(goal_id) {
                if let Ok(settings) = serde_json::from_str::<serde_json::Value>(&plan.settings_json)
                {
                    if let Some(streams) = settings.get("incomeStreams").and_then(|s| s.as_array())
                    {
                        for stream in streams {
                            if let Some(linked) =
                                stream.get("linkedAccountId").and_then(|v| v.as_str())
                            {
                                if rules.iter().any(|r| r.account_id == linked) {
                                    return Err(crate::errors::ValidationError::InvalidInput(
                                        format!("Account '{}' is linked to a pension fund and cannot be added to funding rules", linked),
                                    ).into());
                                }
                            }
                        }
                    }
                }
            }
        }

        if !is_retirement {
            let reserved_rules = self.load_reserved_funding_rules()?;
            validate_goal_funding_capacity(goal_id, &rules, &reserved_rules)?;
        }

        let changed_accounts = if !is_retirement && goal.status_lifecycle == GOAL_LIFECYCLE_ACTIVE {
            accounts_with_changed_shares(&self.goal_repo.load_funding_rules(goal_id)?, &rules)
        } else {
            HashSet::new()
        };
        let saved = self.goal_repo.save_goal_funding(goal_id, rules).await?;
        self.refresh_retirement_summary(&changed_accounts).await;
        Ok(saved)
    }

    fn get_goal_plan(&self, goal_id: &str) -> Result<Option<GoalPlan>> {
        self.goal_repo.load_goal_plan(goal_id)
    }

    async fn save_goal_plan(&self, mut plan: SaveGoalPlan) -> Result<GoalPlan> {
        let _guard = self.summary_refresh.lock().await;
        let goal = self.goal_repo.load_goal(&plan.goal_id)?;
        let valid = match goal.goal_type.as_str() {
            "retirement" => plan.plan_kind == "retirement",
            _ => plan.plan_kind == "save_up",
        };
        if !valid {
            return Err(crate::errors::ValidationError::InvalidInput(format!(
                "Plan kind '{}' is not valid for goal type '{}'",
                plan.plan_kind, goal.goal_type
            ))
            .into());
        }
        if plan.planner_mode.is_some() && plan.plan_kind != "retirement" {
            return Err(crate::errors::ValidationError::InvalidInput(
                "planner_mode is only valid for retirement plans".to_string(),
            )
            .into());
        }
        if plan.plan_kind == "retirement" {
            let mut settings_json: serde_json::Value = serde_json::from_str(&plan.settings_json)
                .map_err(|e| {
                    crate::errors::ValidationError::InvalidInput(format!(
                        "Invalid retirement plan JSON: {}",
                        e
                    ))
                })?;
            let mut retirement_plan: RetirementPlan = serde_json::from_value(settings_json.clone())
                .map_err(|e| {
                    crate::errors::ValidationError::InvalidInput(format!(
                        "Invalid retirement plan JSON: {}",
                        e
                    ))
                })?;
            normalize_retirement_plan_ages(&mut retirement_plan, self.today());
            validate_retirement_plan(&retirement_plan)?;

            // Reject linking a DC stream to an account that has participating shares
            let dc_linked = extract_plan_dc_linked_account_ids(&retirement_plan);
            if !dc_linked.is_empty() {
                self.validate_goal_funding_accounts(&dc_linked)?;
                let participating = self.goal_repo.load_participating_funding_rules()?;
                for account_id in &dc_linked {
                    if participating.iter().any(|r| r.account_id == *account_id) {
                        return Err(crate::errors::ValidationError::InvalidInput(format!(
                            "Account '{}' has participating goal shares and cannot be linked as DC",
                            account_id
                        ))
                        .into());
                    }
                }
            }
            if let Some(personal) = settings_json
                .get_mut("personal")
                .and_then(|value| value.as_object_mut())
            {
                personal.insert(
                    "currentAge".to_string(),
                    serde_json::Value::from(retirement_plan.personal.current_age),
                );
            }
            plan.settings_json = serde_json::to_string(&settings_json)?;
        }

        self.goal_repo.save_goal_plan(plan).await
    }

    async fn delete_goal_plan(&self, goal_id: &str) -> Result<usize> {
        let _guard = self.summary_refresh.lock().await;
        self.goal_repo.delete_goal_plan(goal_id).await
    }

    async fn current_valuation_map(&self) -> Result<AccountValuationMap> {
        let services = self.valuations.as_ref().ok_or_else(|| {
            crate::errors::Error::Unexpected("Goal valuation services are not configured".into())
        })?;
        let accounts = self.account_service.get_active_non_archived_accounts()?;
        let ids: Vec<_> = accounts.into_iter().map(|a| a.id).collect();
        let currency = services
            .base_currency
            .read()
            .map_err(|_| crate::errors::Error::Unexpected("Base currency is unavailable".into()))?
            .clone();
        let service = crate::portfolio::valuation::CurrentAccountValuationService::new(
            self.account_service.as_ref(),
            services.snapshots.as_ref(),
            services.assets.as_ref(),
            services.quotes.clone(),
            services.fx.as_ref(),
        );
        let response = service
            .get_current_valuation_for_scope("all", &ids, &currency, self.today(), true)
            .await?;
        response
            .accounts
            .into_iter()
            // Keep only exact values. A missing entry is unavailable, not zero;
            // each goal validates only the accounts its positive shares use.
            .filter(|v| v.value_status.is_complete())
            .map(|v| {
                let total = v
                    .total_value_base
                    .to_f64()
                    .filter(|v| v.is_finite())
                    .ok_or_else(|| {
                        crate::errors::Error::Unexpected("Invalid account valuation total".into())
                    })?;
                Ok((v.account_id, total))
            })
            .collect()
    }

    async fn refresh_goal_summary(&self, goal_id: &str) -> Result<Goal> {
        let _guard = self.summary_refresh.lock().await;
        let goal = self.goal_repo.load_goal(goal_id)?;
        if goal.status_lifecycle == GOAL_LIFECYCLE_ARCHIVED {
            return Ok(goal);
        }
        let valuations = self.current_valuation_map().await?;
        self.refresh_summary_with_valuations(goal_id, &valuations)
            .await
    }

    async fn refresh_all_goal_summaries(&self) -> Result<Vec<Goal>> {
        let _guard = self.summary_refresh.lock().await;
        let goals: Vec<_> = self
            .goal_repo
            .load_goals()?
            .into_iter()
            .filter(|g| g.status_lifecycle == GOAL_LIFECYCLE_ACTIVE)
            .collect();
        if goals.is_empty() {
            return Ok(Vec::new());
        }
        // Incomplete accounts are omitted; each goal validates its own funding scope.
        let valuations = self.current_valuation_map().await?;
        let mut refreshed = Vec::new();
        for goal in goals {
            match self
                .refresh_summary_with_valuations(&goal.id, &valuations)
                .await
            {
                Ok(goal) => refreshed.push(goal),
                Err(error) => log::warn!(
                    "Goal summary refresh failed for {} ({})",
                    goal.id,
                    summary_refresh_error_kind(&error)
                ),
            }
        }
        Ok(refreshed)
    }

    async fn compute_retirement_overview(
        &self,
        goal_id: &str,
        valuation_map: &AccountValuationMap,
    ) -> Result<RetirementOverview> {
        let as_of = self.today();
        let prepared = self.prepare_retirement_input(goal_id, valuation_map, as_of)?;
        self.overview_of(
            &prepared.plan,
            prepared.current_portfolio,
            prepared.planner_mode,
            as_of,
        )
    }

    async fn compare_retirement_proposal(
        &self,
        goal_id: &str,
        proposal: &RetirementProposal,
        valuation_map: &AccountValuationMap,
    ) -> Result<RetirementComparison> {
        let as_of = self.today();
        // Read once, so both sides come from the same plan revision, funding and values.
        let prepared = self.prepare_retirement_input(goal_id, valuation_map, as_of)?;
        let proposed = plan_with_proposal(&prepared.plan, proposal)?;
        let overview = |plan: &RetirementPlan| {
            self.overview_of(
                plan,
                prepared.current_portfolio,
                prepared.planner_mode,
                as_of,
            )
        };
        Ok(RetirementComparison {
            saved: overview(&prepared.plan)?,
            proposal: overview(&proposed)?,
            plan_version: prepared.plan_version,
        })
    }

    async fn prepare_retirement_proposal_plans(
        &self,
        goal_id: &str,
        proposal: &RetirementProposal,
        valuation_map: &AccountValuationMap,
    ) -> Result<RetirementProposalPlans> {
        let prepared = self.prepare_retirement_input(goal_id, valuation_map, self.today())?;
        Ok(RetirementProposalPlans {
            proposal: plan_with_proposal(&prepared.plan, proposal)?,
            saved: prepared.plan,
            current_portfolio: prepared.current_portfolio,
            planner_mode: prepared.planner_mode,
        })
    }

    async fn apply_retirement_proposal(
        &self,
        goal_id: &str,
        request: &ApplyRetirementProposal,
        valuation_map: &AccountValuationMap,
    ) -> Result<GoalPlan> {
        if request.proposal == RetirementProposal::default() {
            return Err(crate::errors::ValidationError::InvalidInput(
                "The proposal changes nothing".to_string(),
            )
            .into());
        }
        // What was reviewed has to be what is stored, funded and valued now.
        let prepared = self.prepare_retirement_input(goal_id, valuation_map, self.today())?;
        let buckets = prepared
            .plan
            .tax
            .as_ref()
            .map(|tax| tax.withdrawal_buckets)
            .unwrap_or_default();
        let reviewed = request.tax_bucket_balances;
        let same = |now: f64, reviewed: f64| (now - reviewed).abs() < 0.005;
        if prepared.plan_version != request.plan_version
            || !same(prepared.current_portfolio, request.portfolio_now)
            || !same(buckets.taxable, reviewed.taxable)
            || !same(buckets.tax_deferred, reviewed.tax_deferred)
            || !same(buckets.tax_free, reviewed.tax_free)
        {
            return Err(crate::errors::ValidationError::GoalPlanChanged.into());
        }
        // Refused here for the reason the comparison would have refused it.
        plan_with_proposal(&prepared.plan, &request.proposal)?;

        let stored = self.goal_repo.load_goal_plan(goal_id)?.ok_or_else(|| {
            crate::errors::ValidationError::InvalidInput(format!(
                "Retirement goal '{goal_id}' does not have a saved plan"
            ))
        })?;
        // The revision is checked once more where the row is written.
        self.save_goal_plan(SaveGoalPlan {
            goal_id: goal_id.to_string(),
            plan_kind: stored.plan_kind,
            planner_mode: stored.planner_mode,
            settings_json: settings_with_proposal(&stored.settings_json, &request.proposal)?,
            summary_json: None,
            expected_version: Some(request.plan_version),
        })
        .await
    }

    async fn prepare_retirement_simulation_input(
        &self,
        goal_id: &str,
        valuation_map: &AccountValuationMap,
    ) -> Result<PreparedRetirementSimulationInput> {
        self.prepare_retirement_input(goal_id, valuation_map, self.today())
    }

    async fn compute_save_up_overview(
        &self,
        goal_id: &str,
        valuation_map: &AccountValuationMap,
    ) -> Result<SaveUpOverview> {
        let goal = self.goal_repo.load_goal(goal_id)?;
        let plan = self.goal_repo.load_goal_plan(goal_id)?;
        let funding_rules = self.goal_repo.load_funding_rules(goal_id)?;

        if !has_frozen_goal_value(&goal)
            && !funding_valuations_available(
                &funding_rules,
                valuation_map,
                self.account_service.as_ref(),
            )?
        {
            return Err(Error::Unexpected(
                "A funding account value is unavailable; check missing exchange rates or prices"
                    .into(),
            ));
        }
        let current_value = compute_summary_current_value(&goal, &funding_rules, valuation_map);

        // Parse settings from plan if it exists
        let (monthly_contribution, expected_return) = if let Some(p) = &plan {
            let settings: serde_json::Value = serde_json::from_str(&p.settings_json)?;
            (
                settings
                    .get("monthlyContribution")
                    .and_then(|v| v.as_f64())
                    .unwrap_or(0.0),
                settings
                    .get("expectedAnnualReturn")
                    .and_then(|v| v.as_f64())
                    .unwrap_or(DEFAULT_SAVE_UP_ANNUAL_RETURN),
            )
        } else {
            (0.0, DEFAULT_SAVE_UP_ANNUAL_RETURN)
        };

        let input = SaveUpInput {
            // Save-up plans do not carry a separate currency. The web and Tauri goal write paths
            // force goal amounts to the configured base currency, matching valuation_map values.
            current_value,
            target_amount: goal.target_amount.unwrap_or(0.0),
            target_date: goal.target_date.clone(),
            monthly_contribution,
            expected_annual_return: expected_return,
        };

        let as_of = self.today();
        validate_save_up_input(&input, as_of)?;
        Ok(crate::planning::compute_save_up_overview(&input, as_of))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::accounts::{AccountUpdate, NewAccount};
    use crate::goals::goals_model::GoalFundingRule;
    use crate::goals::{GoalRepositoryTrait, GoalServiceTrait};
    use crate::planning::retirement::*;
    use async_trait::async_trait;
    use chrono::NaiveDateTime;
    use std::sync::Mutex;

    fn test_account(id: &str, account_type: &str) -> Account {
        Account {
            id: id.into(),
            name: format!("Account {id}"),
            account_type: account_type.into(),
            group: None,
            currency: "USD".into(),
            is_default: false,
            is_active: true,
            created_at: NaiveDateTime::default(),
            updated_at: NaiveDateTime::default(),
            platform_id: None,
            account_number: None,
            meta: None,
            provider: None,
            provider_account_id: None,
            is_archived: false,
            tracking_mode: crate::accounts::TrackingMode::NotSet,
        }
    }

    fn test_goal(status_lifecycle: &str, summary_current_value: Option<f64>) -> Goal {
        Goal {
            id: "goal-1".into(),
            goal_type: "custom_save_up".into(),
            title: "Goal".into(),
            description: None,
            target_amount: Some(100_000.0),
            status_lifecycle: status_lifecycle.into(),
            status_health: "not_applicable".into(),
            priority: 0,
            cover_image_key: None,
            currency: Some("USD".into()),
            start_date: None,
            target_date: None,
            summary_current_value,
            summary_progress: None,
            projected_completion_date: None,
            projected_value_at_target_date: None,
            created_at: String::new(),
            updated_at: String::new(),
            summary_target_amount: None,
        }
    }

    fn share_rule(goal_id: &str, account_id: &str, pct: f64) -> GoalFundingRule {
        GoalFundingRule {
            id: format!("r-{}-{}", goal_id, account_id),
            goal_id: goal_id.into(),
            account_id: account_id.into(),
            share_percent: pct,
            tax_bucket: None,
            created_at: String::new(),
            updated_at: String::new(),
        }
    }

    fn valid_retirement_plan() -> RetirementPlan {
        RetirementPlan {
            version: None,
            personal: PersonalProfile {
                birth_year_month: None,
                current_age: 45,
                target_retirement_age: 55,
                planning_horizon_age: 90,
                current_annual_salary: None,
                salary_growth_rate: None,
                calendar: None,
            },
            expenses: ExpenseBudget {
                items: vec![ExpenseBucket {
                    applies_while_saving: None,
                    id: None,
                    label: None,
                    monthly_amount: 3_000.0,
                    inflation_rate: None,
                    start_age: None,
                    end_age: None,
                    essential: Some(true),
                }],
            },
            income_streams: vec![],
            investment: InvestmentAssumptions {
                pre_retirement_annual_return: 0.0577,
                retirement_annual_return: 0.0337,
                annual_investment_fee_rate: 0.006,
                annual_volatility: 0.12,
                inflation_rate: 0.02,
                monthly_contribution: 1_000.0,
                contribution_growth_rate: 0.0,
                glide_path: None,
            },
            tax: None,
            currency: "USD".into(),
        }
    }

    #[test]
    fn spending_scenario_targets_preserve_income_and_original_plan() {
        let mut plan = valid_retirement_plan();
        plan.investment.inflation_rate = 0.0;
        plan.investment.retirement_annual_return = 0.0;
        plan.investment.annual_investment_fee_rate = 0.0;
        plan.income_streams.push(RetirementIncomeStream {
            applies_while_saving: None,
            id: "pension".into(),
            label: "Pension".into(),
            stream_type: StreamKind::DefinedBenefit,
            start_age: 55,
            end_age: None,
            annual_growth_rate: None,
            adjust_for_inflation: false,
            monthly_amount: Some(1_500.0),
            linked_account_id: None,
            current_value: None,
            monthly_contribution: None,
            accumulation_return: None,
            payout_rate: None,
            payout_mode: None,
            post_payout_return: None,
        });
        let original = plan.clone();
        let as_of = NaiveDate::from_ymd_opt(2026, 1, 1).unwrap();
        let scenario = |factor| {
            spending_scenario_target(&plan, 100_000.0, RetirementTimingMode::Fire, as_of, factor)
                .unwrap()
        };
        let base = try_compute_required_capital(&plan, 55).unwrap();
        // Expenses change; pension income does not. Net spending is 40% / 200%
        // of the base plan here, rather than 70% / 150% of its capital target.
        assert!((scenario(0.7) / base - 0.4).abs() < 0.000_001);
        assert!((scenario(1.5) / base - 2.0).abs() < 0.000_001);
        assert_eq!(plan, original);
    }

    /// 18,000 taxable and 2,000 deferred, deferred money taxed at 40%. A confirmed
    /// 18,000 bill at 64 takes the taxable money, so 65 opens with deferred money
    /// only and 8,000 of spending needs 8,000 / 0.6. The bill is the same at 70% and
    /// at 150% of spending, so those open the same way and need 5,600 / 0.6 and
    /// 12,000 / 0.6. Asked from the plan's own mix instead, 150% would need
    /// 12,000 / 0.96, less than the plan itself.
    #[test]
    fn spending_scenario_targets_are_asked_the_way_the_plan_target_is() {
        let mut plan = valid_retirement_plan();
        plan.personal.current_age = 64;
        plan.personal.target_retirement_age = 65;
        plan.personal.planning_horizon_age = 65;
        plan.investment = InvestmentAssumptions {
            pre_retirement_annual_return: 0.0,
            retirement_annual_return: 0.0,
            annual_investment_fee_rate: 0.0,
            annual_volatility: 0.0,
            inflation_rate: 0.0,
            monthly_contribution: 0.0,
            contribution_growth_rate: 0.0,
            glide_path: None,
        };
        plan.expenses.items[0].monthly_amount = 8_000.0 / 12.0;
        plan.expenses.items.push(ExpenseBucket {
            applies_while_saving: Some(true),
            id: None,
            label: None,
            monthly_amount: 18_000.0 / 12.0,
            inflation_rate: None,
            start_age: Some(64),
            end_age: Some(65),
            essential: None,
        });
        plan.tax = Some(TaxProfile {
            taxable_withdrawal_rate: 0.0,
            tax_deferred_withdrawal_rate: 0.4,
            tax_free_withdrawal_rate: 0.0,
            early_withdrawal_penalty_rate: None,
            early_withdrawal_penalty_age: None,
            country_code: None,
            withdrawal_buckets: TaxBucketBalances {
                taxable: 18_000.0,
                tax_deferred: 2_000.0,
                tax_free: 0.0,
            },
        });
        let as_of = NaiveDate::from_ymd_opt(2026, 1, 1).unwrap();
        let mode = RetirementTimingMode::Fire;
        let scenario = |factor| spending_scenario_target(&plan, 20_000.0, mode, as_of, factor);

        let overview = compute_retirement_overview_with_mode(&plan, 20_000.0, mode, as_of);
        assert!((overview.required_capital_at_goal_age - 8_000.0 / 0.6).abs() < 0.01);
        assert_eq!(scenario(1.0), Some(overview.required_capital_at_goal_age));
        let lean = scenario(0.7).unwrap();
        assert!((lean - 5_600.0 / 0.6).abs() < 0.01, "{lean}");
        let fat = scenario(1.5).unwrap();
        assert!((fat - 12_000.0 / 0.6).abs() < 0.01, "{fat}");
    }

    fn retirement_goal(id: &str, status_lifecycle: &str) -> Goal {
        Goal {
            id: id.into(),
            goal_type: "retirement".into(),
            title: "Retirement".into(),
            description: None,
            target_amount: None,
            status_lifecycle: status_lifecycle.into(),
            status_health: "not_applicable".into(),
            priority: 0,
            cover_image_key: None,
            currency: Some("USD".into()),
            start_date: None,
            target_date: None,
            summary_current_value: None,
            summary_progress: None,
            projected_completion_date: None,
            projected_value_at_target_date: None,
            created_at: String::new(),
            updated_at: String::new(),
            summary_target_amount: None,
        }
    }

    fn not_found(id: &str) -> crate::errors::Error {
        crate::errors::DatabaseError::NotFound(id.to_string()).into()
    }

    #[derive(Default)]
    struct MockGoalRepository {
        goals: Mutex<HashMap<String, Goal>>,
        funding_rules: Mutex<HashMap<String, Vec<GoalFundingRule>>>,
        plans: Mutex<HashMap<String, GoalPlan>>,
        summary_gate: Mutex<Option<(Arc<tokio::sync::Notify>, Arc<tokio::sync::Notify>)>>,
        failed_summary: Mutex<Option<String>>,
    }

    impl MockGoalRepository {
        fn new(goals: Vec<Goal>) -> Self {
            Self {
                goals: Mutex::new(goals.into_iter().map(|g| (g.id.clone(), g)).collect()),
                funding_rules: Mutex::new(HashMap::new()),
                plans: Mutex::new(HashMap::new()),
                summary_gate: Mutex::new(None),
                failed_summary: Mutex::new(None),
            }
        }

        fn set_funding_rules(&self, goal_id: &str, rules: Vec<GoalFundingRule>) {
            self.funding_rules
                .lock()
                .unwrap()
                .insert(goal_id.to_string(), rules);
        }
    }

    #[async_trait]
    impl GoalRepositoryTrait for MockGoalRepository {
        fn load_goals(&self) -> Result<Vec<Goal>> {
            Ok(self.goals.lock().unwrap().values().cloned().collect())
        }

        fn load_goal(&self, goal_id: &str) -> Result<Goal> {
            self.goals
                .lock()
                .unwrap()
                .get(goal_id)
                .cloned()
                .ok_or_else(|| not_found(goal_id))
        }

        async fn insert_new_goal(&self, new_goal: NewGoal) -> Result<Goal> {
            let goal = Goal {
                id: new_goal.id.unwrap_or_else(|| "new-goal".to_string()),
                goal_type: new_goal.goal_type,
                title: new_goal.title,
                description: new_goal.description,
                target_amount: new_goal.target_amount,
                status_lifecycle: new_goal
                    .status_lifecycle
                    .unwrap_or_else(|| GOAL_LIFECYCLE_ACTIVE.to_string()),
                status_health: new_goal
                    .status_health
                    .unwrap_or_else(|| "not_applicable".to_string()),
                priority: new_goal.priority.unwrap_or(0),
                cover_image_key: new_goal.cover_image_key,
                currency: new_goal.currency,
                start_date: new_goal.start_date,
                target_date: new_goal.target_date,
                summary_current_value: None,
                summary_progress: None,
                projected_completion_date: None,
                projected_value_at_target_date: None,
                created_at: new_goal.created_at.unwrap_or_default(),
                updated_at: new_goal.updated_at.unwrap_or_default(),
                summary_target_amount: None,
            };
            self.goals
                .lock()
                .unwrap()
                .insert(goal.id.clone(), goal.clone());
            Ok(goal)
        }

        async fn insert_goal_with_funding(
            &self,
            new_goal: NewGoal,
            funding_rules: Vec<GoalFundingRuleInput>,
        ) -> Result<Goal> {
            let goal = self.insert_new_goal(new_goal).await?;
            self.save_goal_funding(&goal.id, funding_rules).await?;
            Ok(goal)
        }

        async fn update_goal(&self, goal_update: Goal) -> Result<Goal> {
            self.goals
                .lock()
                .unwrap()
                .insert(goal_update.id.clone(), goal_update.clone());
            Ok(goal_update)
        }

        async fn delete_goal(&self, goal_id_to_delete: String) -> Result<usize> {
            Ok(self
                .goals
                .lock()
                .unwrap()
                .remove(&goal_id_to_delete)
                .map(|_| 1)
                .unwrap_or(0))
        }

        fn load_funding_rules(&self, goal_id: &str) -> Result<Vec<GoalFundingRule>> {
            Ok(self
                .funding_rules
                .lock()
                .unwrap()
                .get(goal_id)
                .cloned()
                .unwrap_or_default())
        }

        fn load_participating_funding_rules(&self) -> Result<Vec<GoalFundingRule>> {
            let goals = self.goals.lock().unwrap();
            let funding_rules = self.funding_rules.lock().unwrap();
            Ok(funding_rules
                .iter()
                .filter(|(goal_id, _)| {
                    goals
                        .get(*goal_id)
                        .map(|g| g.status_lifecycle == GOAL_LIFECYCLE_ACTIVE)
                        .unwrap_or(false)
                })
                .flat_map(|(_, rules)| rules.clone())
                .collect())
        }

        async fn save_goal_funding(
            &self,
            goal_id: &str,
            rules: Vec<GoalFundingRuleInput>,
        ) -> Result<Vec<GoalFundingRule>> {
            let saved: Vec<GoalFundingRule> = rules
                .into_iter()
                .enumerate()
                .map(|(idx, rule)| GoalFundingRule {
                    id: format!("{goal_id}-{idx}"),
                    goal_id: goal_id.to_string(),
                    account_id: rule.account_id,
                    share_percent: rule.share_percent,
                    tax_bucket: rule.tax_bucket,
                    created_at: String::new(),
                    updated_at: String::new(),
                })
                .collect();
            self.set_funding_rules(goal_id, saved.clone());
            Ok(saved)
        }

        fn load_goal_plan(&self, goal_id: &str) -> Result<Option<GoalPlan>> {
            Ok(self.plans.lock().unwrap().get(goal_id).cloned())
        }

        async fn save_goal_plan(&self, plan: SaveGoalPlan) -> Result<GoalPlan> {
            let mut plans = self.plans.lock().unwrap();
            let stored = plans.get(&plan.goal_id).map(|stored| stored.version);
            if plan.expected_version.is_some() && plan.expected_version != stored {
                return Err(crate::errors::ValidationError::GoalPlanChanged.into());
            }
            let saved = GoalPlan {
                goal_id: plan.goal_id,
                plan_kind: plan.plan_kind,
                planner_mode: plan.planner_mode,
                settings_json: plan.settings_json,
                summary_json: plan.summary_json.unwrap_or_else(|| "{}".to_string()),
                version: stored.map_or(1, |version| version + 1),
                created_at: String::new(),
                updated_at: String::new(),
            };
            plans.insert(saved.goal_id.clone(), saved.clone());
            Ok(saved)
        }

        async fn delete_goal_plan(&self, goal_id: &str) -> Result<usize> {
            Ok(self
                .plans
                .lock()
                .unwrap()
                .remove(goal_id)
                .map(|_| 1)
                .unwrap_or(0))
        }

        async fn update_goal_summary_fields(
            &self,
            goal_id: &str,
            update: GoalSummaryUpdate,
        ) -> Result<()> {
            let gate = self.summary_gate.lock().unwrap().take();
            if self.failed_summary.lock().unwrap().as_deref() == Some(goal_id) {
                return Err(crate::errors::Error::Unexpected(
                    "injected write failure".into(),
                ));
            }
            if let Some((started, release)) = gate {
                started.notify_one();
                release.notified().await;
            }
            let mut goals = self.goals.lock().unwrap();
            let goal = goals.get_mut(goal_id).ok_or_else(|| not_found(goal_id))?;
            goal.summary_target_amount = update.summary_target_amount;
            goal.summary_current_value = update.summary_current_value;
            goal.summary_progress = update.summary_progress;
            goal.projected_completion_date = update.projected_completion_date;
            goal.projected_value_at_target_date = update.projected_value_at_target_date;
            goal.status_health = update.status_health;
            Ok(())
        }
    }

    #[derive(Default)]
    struct MockAccountService {
        accounts: Mutex<Vec<Account>>,
    }

    #[async_trait]
    impl AccountServiceTrait for MockAccountService {
        async fn create_account(&self, _new_account: NewAccount) -> Result<Account> {
            unimplemented!("not needed in goals service tests")
        }

        async fn update_account(&self, _account_update: AccountUpdate) -> Result<Account> {
            unimplemented!("not needed in goals service tests")
        }

        async fn delete_account(&self, _account_id: &str) -> Result<()> {
            unimplemented!("not needed in goals service tests")
        }

        fn get_account(&self, account_id: &str) -> Result<Account> {
            self.accounts
                .lock()
                .unwrap()
                .iter()
                .find(|account| account.id == account_id)
                .cloned()
                .ok_or_else(|| not_found(account_id))
        }

        fn list_accounts(
            &self,
            _is_active_filter: Option<bool>,
            _is_archived_filter: Option<bool>,
            _account_ids: Option<&[String]>,
        ) -> Result<Vec<Account>> {
            Ok(self.accounts.lock().unwrap().clone())
        }

        fn get_all_accounts(&self) -> Result<Vec<Account>> {
            Ok(self.accounts.lock().unwrap().clone())
        }

        fn get_active_accounts(&self) -> Result<Vec<Account>> {
            Ok(self
                .accounts
                .lock()
                .unwrap()
                .iter()
                .filter(|account| account.is_active)
                .cloned()
                .collect())
        }

        fn get_accounts_by_ids(&self, account_ids: &[String]) -> Result<Vec<Account>> {
            Ok(self
                .accounts
                .lock()
                .unwrap()
                .iter()
                .filter(|account| account_ids.contains(&account.id))
                .cloned()
                .collect())
        }

        fn get_non_archived_accounts(&self) -> Result<Vec<Account>> {
            Ok(self
                .accounts
                .lock()
                .unwrap()
                .iter()
                .filter(|account| !account.is_archived)
                .cloned()
                .collect())
        }

        fn get_active_non_archived_accounts(&self) -> Result<Vec<Account>> {
            Ok(self
                .accounts
                .lock()
                .unwrap()
                .iter()
                .filter(|account| account.is_active && !account.is_archived)
                .cloned()
                .collect())
        }

        fn get_base_currency(&self) -> Option<String> {
            Some("USD".to_string())
        }
    }

    #[test]
    fn share_value_basic() {
        let rules = vec![share_rule("g1", "acct-1", 70.0)];
        let mut vals = HashMap::new();
        vals.insert("acct-1".into(), 100_000.0);
        let v = compute_goal_value_from_shares(&rules, &vals);
        assert!((v - 70_000.0).abs() < 0.01, "70% of 100k = {}", v);
    }

    #[test]
    fn share_value_multiple_accounts() {
        let rules = vec![
            share_rule("g1", "acct-1", 70.0),
            share_rule("g1", "acct-2", 30.0),
        ];
        let mut vals = HashMap::new();
        vals.insert("acct-1".into(), 100_000.0);
        vals.insert("acct-2".into(), 200_000.0);
        let v = compute_goal_value_from_shares(&rules, &vals);
        // 100k*0.70 + 200k*0.30 = 70k + 60k = 130k
        assert!((v - 130_000.0).abs() < 0.01, "multi-account: {}", v);
    }

    #[test]
    fn share_value_empty_rules_is_zero() {
        let rules: Vec<GoalFundingRule> = vec![];
        let mut vals = HashMap::new();
        vals.insert("acct-1".into(), 100_000.0);
        let v = compute_goal_value_from_shares(&rules, &vals);
        assert!((v).abs() < 0.01, "empty rules: {}", v);
    }

    #[test]
    fn share_value_missing_account_ignored() {
        let rules = vec![share_rule("g1", "missing", 100.0)];
        let vals = HashMap::new();
        let v = compute_goal_value_from_shares(&rules, &vals);
        assert!((v).abs() < 0.01, "missing account: {}", v);
    }

    #[test]
    fn share_value_includes_negative_account_values() {
        let rules = vec![
            share_rule("g1", "acct-1", 100.0),
            share_rule("g1", "acct-2", 100.0),
        ];
        let vals = HashMap::from([
            ("acct-1".to_string(), -20_000.0),
            ("acct-2".to_string(), 70_000.0),
        ]);

        let v = compute_goal_value_from_shares(&rules, &vals);

        assert!((v - 50_000.0).abs() < 0.01, "value: {}", v);
    }

    #[test]
    fn tax_bucket_balances_from_shares() {
        let rules = vec![
            GoalFundingRule {
                tax_bucket: Some("tax_deferred".into()),
                ..share_rule("g1", "acct-1", 100.0)
            },
            GoalFundingRule {
                tax_bucket: Some("tax_free".into()),
                ..share_rule("g1", "acct-2", 50.0)
            },
            GoalFundingRule {
                tax_bucket: Some("taxable".into()),
                ..share_rule("g1", "acct-3", 100.0)
            },
        ];
        let mut vals = HashMap::new();
        vals.insert("acct-1".into(), 100_000.0);
        vals.insert("acct-2".into(), 80_000.0);
        vals.insert("acct-3".into(), 60_000.0);

        let b = compute_tax_bucket_balances(&rules, &vals);
        assert!((b.tax_deferred - 100_000.0).abs() < 0.01);
        assert!((b.tax_free - 40_000.0).abs() < 0.01);
        assert!((b.taxable - 60_000.0).abs() < 0.01);
    }

    #[test]
    fn tax_bucket_defaults_to_taxable() {
        let rules = vec![
            share_rule("g1", "acct-1", 50.0),
            GoalFundingRule {
                id: "unknown-bucket".into(),
                tax_bucket: Some("tax_deffered".into()),
                ..share_rule("g1", "acct-1", 50.0)
            },
        ];
        let mut vals = HashMap::new();
        vals.insert("acct-1".into(), 50_000.0);

        let b = compute_tax_bucket_balances(&rules, &vals);
        assert!((b.taxable - 50_000.0).abs() < 0.01);
        assert!((b.tax_deferred).abs() < 0.01);
        assert!((b.tax_free).abs() < 0.01);
    }

    #[test]
    fn tax_bucket_balances_use_non_negative_bucket_weights() {
        let rules = vec![
            GoalFundingRule {
                tax_bucket: Some("taxable".into()),
                ..share_rule("g1", "acct-1", 100.0)
            },
            GoalFundingRule {
                tax_bucket: Some("tax_deferred".into()),
                ..share_rule("g1", "acct-2", 100.0)
            },
        ];
        let vals = HashMap::from([
            ("acct-1".to_string(), -20_000.0),
            ("acct-2".to_string(), 70_000.0),
        ]);

        let b = compute_tax_bucket_balances(&rules, &vals);

        assert!((b.taxable).abs() < 0.01);
        assert!((b.tax_deferred - 70_000.0).abs() < 0.01);
        assert!((b.total() - 70_000.0).abs() < 0.01);
    }

    #[test]
    fn a_retirement_date_is_the_start_of_its_calendar_row() {
        let as_of = NaiveDate::from_ymd_opt(2026, 7, 1).unwrap();
        let mut plan = valid_retirement_plan();
        plan.personal.birth_year_month = Some("1981-09".into());
        normalize_retirement_plan_ages(&mut plan, as_of);

        // 45 is the age turned this year, so retiring at 45 is today and at 48 is
        // the start of 2029.
        assert_eq!(
            date_for_plan_age(&plan, 45, as_of).as_deref(),
            Some("2026-07-01")
        );
        assert_eq!(
            date_for_plan_age(&plan, 48, as_of).as_deref(),
            Some("2029-01-01")
        );
        assert_eq!(date_for_plan_age(&plan, 44, as_of), None);
    }

    #[test]
    fn retirement_plan_validation_rejects_inverted_spending_window() {
        let mut plan = valid_retirement_plan();
        plan.expenses.items[0].start_age = Some(75);
        plan.expenses.items[0].end_age = Some(65);

        let err = validate_retirement_plan(&plan).expect_err("window should be rejected");
        assert!(err.to_string().contains("To age must be after From age"));
    }

    #[test]
    fn retirement_plan_validation_rejects_income_that_ends_before_it_starts() {
        let mut plan = valid_retirement_plan();
        plan.income_streams = serde_json::from_value(serde_json::json!([{
            "id": "job",
            "label": "Job",
            "streamType": "db",
            "startAge": 60,
            "endAge": 61,
            "adjustForInflation": false,
            "monthlyAmount": 1000.0
        }]))
        .unwrap();
        validate_retirement_plan(&plan).expect("a one-year income is valid");

        plan.income_streams[0].end_age = Some(60);
        let err = validate_retirement_plan(&plan).expect_err("end age should be rejected");
        assert!(err
            .to_string()
            .contains("Until age must be after its start age"));
    }

    #[test]
    fn retirement_plan_validation_rejects_bad_numeric_assumptions() {
        let mut plan = valid_retirement_plan();
        plan.investment.monthly_contribution = -1.0;
        assert!(validate_retirement_plan(&plan)
            .expect_err("negative contribution should be rejected")
            .to_string()
            .contains("Monthly contribution"));

        let mut plan = valid_retirement_plan();
        plan.investment.inflation_rate = f64::NAN;
        assert!(validate_retirement_plan(&plan)
            .expect_err("non-finite inflation should be rejected")
            .to_string()
            .contains("Inflation"));

        let mut plan = valid_retirement_plan();
        plan.expenses.items[0].inflation_rate = Some(-0.50);
        assert!(validate_retirement_plan(&plan)
            .expect_err("invalid expense inflation should be rejected")
            .to_string()
            .contains("Spending inflation"));

        let mut plan = valid_retirement_plan();
        plan.income_streams.push(RetirementIncomeStream {
            applies_while_saving: None,
            id: "cpp".into(),
            label: "CPP".into(),
            stream_type: StreamKind::DefinedBenefit,
            start_age: 65,
            end_age: None,
            adjust_for_inflation: true,
            annual_growth_rate: None,
            monthly_amount: Some(-10.0),
            linked_account_id: None,
            current_value: None,
            monthly_contribution: None,
            accumulation_return: None,
            payout_rate: None,
            payout_mode: None,
            post_payout_return: None,
        });
        assert!(validate_retirement_plan(&plan)
            .expect_err("negative income should be rejected")
            .to_string()
            .contains("Income amount"));

        let mut plan = valid_retirement_plan();
        plan.tax = Some(TaxProfile {
            taxable_withdrawal_rate: 0.15,
            tax_deferred_withdrawal_rate: 0.30,
            tax_free_withdrawal_rate: 0.0,
            early_withdrawal_penalty_rate: Some(1.5),
            early_withdrawal_penalty_age: Some(65),
            country_code: Some("CA".into()),
            withdrawal_buckets: TaxBucketBalances::default(),
        });
        assert!(validate_retirement_plan(&plan)
            .expect_err("invalid tax penalty should be rejected")
            .to_string()
            .contains("Early withdrawal penalty"));

        // The planner's default penalty age is 65; a plan may end before it.
        let tax = plan.tax.as_mut().unwrap();
        tax.early_withdrawal_penalty_rate = Some(0.0);
        plan.personal.planning_horizon_age = 62;
        validate_retirement_plan(&plan).expect("a plan may end before the penalty age");

        // Retiring now is a plan; a target already behind you is not.
        let mut plan = valid_retirement_plan();
        plan.personal.target_retirement_age = plan.personal.current_age;
        validate_retirement_plan(&plan).expect("a plan may retire now");
        plan.personal.target_retirement_age -= 1;
        assert!(validate_retirement_plan(&plan).is_err());
    }

    #[test]
    fn retirement_plan_validation_covers_drawdown_funds() {
        let drawdown_fund =
            |current_value: Option<f64>, post_payout_return: Option<f64>| RetirementIncomeStream {
                applies_while_saving: None,
                id: "dc".into(),
                label: "RRSP".into(),
                stream_type: StreamKind::DefinedContribution,
                start_age: 65,
                end_age: None,
                adjust_for_inflation: false,
                annual_growth_rate: None,
                monthly_amount: None,
                linked_account_id: None,
                current_value,
                monthly_contribution: None,
                accumulation_return: None,
                payout_rate: Some(0.08),
                payout_mode: Some(PayoutMode::Drawdown),
                post_payout_return,
            };

        let mut plan = valid_retirement_plan();
        plan.income_streams.push(drawdown_fund(None, None));
        assert!(validate_retirement_plan(&plan)
            .expect_err("a drawdown fund with nothing in it should be rejected")
            .to_string()
            .contains("drawdown fund"));

        let mut plan = valid_retirement_plan();
        plan.income_streams
            .push(drawdown_fund(Some(100_000.0), Some(0.99)));
        assert!(validate_retirement_plan(&plan)
            .expect_err("an out-of-range payout-phase return should be rejected")
            .to_string()
            .contains("return during payout"));

        let mut plan = valid_retirement_plan();
        plan.income_streams
            .push(drawdown_fund(Some(100_000.0), Some(0.04)));
        validate_retirement_plan(&plan).expect("a funded drawdown should validate");
    }

    #[test]
    fn retirement_plan_validation_accepts_frontend_assumption_caps() {
        let mut plan = valid_retirement_plan();
        plan.investment.pre_retirement_annual_return = RETIREMENT_MAX_ANNUAL_RETURN;
        plan.investment.retirement_annual_return = RETIREMENT_MAX_ANNUAL_RETURN;
        plan.investment.annual_investment_fee_rate = RETIREMENT_MAX_ANNUAL_INVESTMENT_FEE;
        plan.investment.annual_volatility = RETIREMENT_MAX_ANNUAL_VOLATILITY;
        plan.income_streams.push(RetirementIncomeStream {
            applies_while_saving: None,
            id: "dc".into(),
            label: "Defined contribution".into(),
            stream_type: StreamKind::DefinedContribution,
            start_age: 45,
            end_age: None,
            adjust_for_inflation: false,
            annual_growth_rate: None,
            monthly_amount: None,
            linked_account_id: None,
            current_value: Some(10_000.0),
            monthly_contribution: Some(100.0),
            accumulation_return: Some(RETIREMENT_MAX_ANNUAL_RETURN),
            payout_rate: None,
            payout_mode: None,
            post_payout_return: None,
        });

        validate_retirement_plan(&plan).expect("frontend caps should validate");
    }

    /// The saving-year marker is the user's confirmation for one item. It is valid on a
    /// one-time expense or receipt and nowhere else.
    #[test]
    fn retirement_plan_validation_keeps_the_saving_year_marker_to_one_time_items() {
        let with_items = |expense: serde_json::Value, income: serde_json::Value| {
            let mut settings = serde_json::to_value(valid_retirement_plan()).unwrap();
            settings["expenses"]["items"] = serde_json::json!([expense]);
            settings["incomeStreams"] = serde_json::json!([income]);
            serde_json::from_value::<RetirementPlan>(settings)
        };
        let expense = |from: Option<u32>, to: Option<u32>, marker: serde_json::Value| {
            let mut item = serde_json::json!({
                "monthlyAmount": 100.0, "inflationRate": null, "startAge": from,
                "endAge": to, "essential": true
            });
            if !marker.is_null() {
                item["appliesWhileSaving"] = marker;
            }
            item
        };
        let income = |kind: &str, to: Option<u32>, marker: serde_json::Value| {
            let mut item = serde_json::json!({
                "id": "one", "label": "One", "streamType": kind, "startAge": 50,
                "endAge": to, "adjustForInflation": false, "monthlyAmount": 100.0
            });
            if !marker.is_null() {
                item["appliesWhileSaving"] = marker;
            }
            item
        };
        let yes = serde_json::json!(true);
        let no = serde_json::json!(false);
        let absent = serde_json::Value::Null;
        let once = expense(Some(50), Some(51), absent.clone());
        let receipt = income("db", Some(51), absent.clone());

        // Rows saved before the marker existed read as they always did, and write
        // back without it.
        let old = with_items(once.clone(), receipt.clone()).unwrap();
        assert_eq!(old.expenses.items[0].applies_while_saving, None);
        assert_eq!(old.income_streams[0].applies_while_saving, None);
        validate_retirement_plan(&old).unwrap();
        let written = serde_json::to_string(&old).unwrap();
        assert!(!written.contains("appliesWhileSaving"), "{written}");

        // Confirmed, or explicitly declined, on a one-time item.
        for marker in [&yes, &no] {
            let plan = with_items(
                expense(Some(50), Some(51), marker.clone()),
                income("db", Some(51), marker.clone()),
            )
            .unwrap();
            validate_retirement_plan(&plan).unwrap();
            let again: RetirementPlan =
                serde_json::from_str(&serde_json::to_string(&plan).unwrap()).unwrap();
            assert_eq!(again, plan);
        }

        // Never on an expense that repeats or has an open range.
        for (from, to) in [
            (Some(50), Some(52)),
            (Some(50), None),
            (None, Some(51)),
            (None, None),
        ] {
            let plan = with_items(expense(from, to, yes.clone()), receipt.clone()).unwrap();
            let refused = validate_retirement_plan(&plan).unwrap_err().to_string();
            assert!(
                refused.contains("Only a one-time expense"),
                "{from:?} {to:?}: {refused}"
            );
            // Declined or absent is fine on any range.
            validate_retirement_plan(
                &with_items(expense(from, to, no.clone()), receipt.clone()).unwrap(),
            )
            .unwrap();
        }
        // Never on income that repeats, or on a fund, whatever its ages.
        for (kind, to) in [
            ("db", Some(52)),
            ("db", None),
            ("dc", Some(51)),
            ("dc", None),
        ] {
            let plan = with_items(once.clone(), income(kind, to, yes.clone())).unwrap();
            let refused = validate_retirement_plan(&plan).unwrap_err().to_string();
            assert!(
                refused.contains("Only one-time income"),
                "{kind} {to:?}: {refused}"
            );
        }
        // Anything but yes or no is not a plan.
        assert!(with_items(
            expense(Some(50), Some(51), serde_json::json!("yes")),
            receipt
        )
        .is_err());
    }

    /// Saving keeps the settings as they were sent, so a marker set on one item is
    /// stored, and an edit elsewhere neither adds one nor removes it.
    #[tokio::test]
    async fn save_goal_plan_keeps_the_saving_year_marker_as_sent() {
        let goal = retirement_goal("goal-1", GOAL_LIFECYCLE_ACTIVE);
        let repo = Arc::new(MockGoalRepository::new(vec![goal]));
        let service = GoalService::new(repo.clone(), Arc::new(MockAccountService::default()));
        let mut plan = valid_retirement_plan();
        plan.personal.birth_year_month = None;
        let mut settings = serde_json::to_value(&plan).unwrap();
        settings["expenses"]["items"] = serde_json::json!([
            { "id": "legacy", "monthlyAmount": 100.0, "inflationRate": null, "startAge": 50,
              "endAge": 51, "essential": true },
            { "id": "confirmed", "monthlyAmount": 100.0, "inflationRate": null, "startAge": 50,
              "endAge": 51, "essential": true, "appliesWhileSaving": true },
        ]);
        let save = |settings: &serde_json::Value| SaveGoalPlan {
            goal_id: "goal-1".into(),
            plan_kind: "retirement".into(),
            planner_mode: Some("fire".into()),
            settings_json: serde_json::to_string(settings).unwrap(),
            summary_json: None,
            expected_version: None,
        };
        let stored = || {
            let saved = repo.load_goal_plan("goal-1").unwrap().unwrap();
            serde_json::from_str::<serde_json::Value>(&saved.settings_json).unwrap()
        };

        service.save_goal_plan(save(&settings)).await.unwrap();
        let items = stored()["expenses"]["items"].clone();
        assert!(items[0].get("appliesWhileSaving").is_none());
        assert_eq!(items[1]["appliesWhileSaving"], true);

        // An unrelated edit, saved again.
        settings["investment"]["monthlyContribution"] = serde_json::json!(1_500.0);
        service.save_goal_plan(save(&settings)).await.unwrap();
        assert_eq!(stored()["expenses"]["items"], items);

        // Making the confirmed item repeat without clearing its marker is refused, and
        // what was stored stays.
        settings["expenses"]["items"][1]["endAge"] = serde_json::json!(60);
        assert!(service.save_goal_plan(save(&settings)).await.is_err());
        assert_eq!(stored()["expenses"]["items"], items);
    }

    #[tokio::test]
    async fn save_goal_plan_preserves_unknown_frontend_fields() {
        let goal = retirement_goal("goal-1", GOAL_LIFECYCLE_ACTIVE);
        let repo = Arc::new(MockGoalRepository::new(vec![goal]));
        let service = GoalService::new(repo.clone(), Arc::new(MockAccountService::default()));
        let mut plan = valid_retirement_plan();
        plan.personal.birth_year_month = None;
        let mut settings = serde_json::to_value(&plan).unwrap();
        let object = settings.as_object_mut().unwrap();
        object.insert(
            "version".to_string(),
            serde_json::Value::String("v3".into()),
        );
        settings["expenses"]["items"][0]["id"] = serde_json::Value::String("expense-1".into());
        settings["expenses"]["items"][0]["label"] = serde_json::Value::String("Core".into());

        service
            .save_goal_plan(SaveGoalPlan {
                goal_id: "goal-1".into(),
                plan_kind: "retirement".into(),
                planner_mode: Some("fire".into()),
                settings_json: serde_json::to_string(&settings).unwrap(),
                summary_json: None,
                expected_version: None,
            })
            .await
            .unwrap();

        let saved = repo.load_goal_plan("goal-1").unwrap().unwrap();
        let saved_settings: serde_json::Value = serde_json::from_str(&saved.settings_json).unwrap();
        assert_eq!(saved_settings["version"], "v3");
        assert_eq!(saved_settings["expenses"]["items"][0]["id"], "expense-1");
        assert_eq!(saved_settings["expenses"]["items"][0]["label"], "Core");
    }

    #[test]
    fn retirement_goal_health_maps_overview_status() {
        assert_eq!(
            retirement_goal_health_from_overview_status("achieved"),
            "on_track"
        );
        assert_eq!(
            retirement_goal_health_from_overview_status("on_track"),
            "on_track"
        );
        assert_eq!(
            retirement_goal_health_from_overview_status("at_risk"),
            "at_risk"
        );
        assert_eq!(
            retirement_goal_health_from_overview_status("off_track"),
            "off_track"
        );
        assert_eq!(
            retirement_goal_health_from_overview_status("unknown"),
            "not_applicable"
        );
    }

    #[test]
    fn retirement_seed_rules_count_every_eligible_account_in_full() {
        let eligible_accounts = vec![
            test_account("acct-1", "SECURITIES"),
            test_account("acct-2", "CASH"),
            test_account("acct-3", "CRYPTOCURRENCY"),
            test_account("acct-4", "OTHER"),
            test_account("acct-card", "CREDIT_CARD"),
        ];

        let seed_rules = build_retirement_seed_rules(&eligible_accounts);
        let shares_by_account: HashMap<String, f64> = seed_rules
            .into_iter()
            .map(|rule| (rule.account_id, rule.share_percent))
            .collect();

        assert_eq!(
            shares_by_account,
            HashMap::from([
                ("acct-1".to_string(), 100.0),
                ("acct-2".to_string(), 100.0),
                ("acct-3".to_string(), 100.0),
            ])
        );
    }

    fn savings_goal(id: &str, status_lifecycle: &str) -> Goal {
        let mut goal = test_goal(status_lifecycle, None);
        goal.id = id.into();
        goal
    }

    fn funding_input(account_id: &str, share_percent: f64) -> GoalFundingRuleInput {
        GoalFundingRuleInput {
            account_id: account_id.into(),
            share_percent,
            tax_bucket: None,
        }
    }

    fn service_with_accounts(
        repo: Arc<MockGoalRepository>,
        account_ids: &[&str],
    ) -> GoalService<MockGoalRepository> {
        let accounts = account_ids
            .iter()
            .map(|id| test_account(id, "SECURITIES"))
            .collect();
        GoalService::new(
            repo,
            Arc::new(MockAccountService {
                accounts: Mutex::new(accounts),
            }),
        )
    }

    #[tokio::test]
    async fn retirement_counts_its_share_of_what_active_savings_goals_leave_free() {
        let repo = Arc::new(MockGoalRepository::new(vec![
            retirement_goal("fire", GOAL_LIFECYCLE_ACTIVE),
            savings_goal("house", GOAL_LIFECYCLE_ACTIVE),
            savings_goal("car", GOAL_LIFECYCLE_ACHIEVED),
            savings_goal("trip", GOAL_LIFECYCLE_ACTIVE),
        ]));
        repo.set_funding_rules(
            "fire",
            vec![
                share_rule("fire", "acct-1", 100.0),
                share_rule("fire", "acct-2", 60.0),
                share_rule("fire", "acct-3", 80.0),
            ],
        );
        // House overlaps FIRE's 100%; an achieved goal sets nothing aside.
        repo.set_funding_rules("house", vec![share_rule("house", "acct-1", 20.0)]);
        repo.set_funding_rules("car", vec![share_rule("car", "acct-2", 50.0)]);
        // Shares saved before this change add up to 100% at most: FIRE keeps its own.
        repo.set_funding_rules("trip", vec![share_rule("trip", "acct-3", 20.0)]);
        let service = GoalService::new(repo, Arc::new(MockAccountService::default()));
        let valuations = HashMap::from([
            ("acct-1".to_string(), 100_000.0),
            ("acct-2".to_string(), 50_000.0),
            ("acct-3".to_string(), 10_000.0),
        ]);

        let refreshed = service
            .refresh_summary_with_valuations("fire", &valuations)
            .await
            .unwrap();

        // 80% of acct-1, its own 60% of acct-2, its own 80% of acct-3.
        assert_eq!(
            refreshed.summary_current_value,
            Some(80_000.0 + 30_000.0 + 8_000.0)
        );
    }

    #[tokio::test]
    async fn retirement_inputs_and_tax_buckets_leave_out_savings_shares() {
        let repo = Arc::new(MockGoalRepository::new(vec![
            retirement_goal("fire", GOAL_LIFECYCLE_ACTIVE),
            savings_goal("house", GOAL_LIFECYCLE_ACTIVE),
        ]));
        let mut fire_rule = share_rule("fire", "acct-1", 100.0);
        fire_rule.tax_bucket = Some("tax_deferred".into());
        repo.set_funding_rules("fire", vec![fire_rule]);
        repo.set_funding_rules("house", vec![share_rule("house", "acct-1", 25.0)]);
        repo.save_goal_plan(SaveGoalPlan {
            goal_id: "fire".into(),
            plan_kind: "retirement".into(),
            planner_mode: Some("fire".into()),
            settings_json: serde_json::to_string(&valid_retirement_plan()).unwrap(),
            summary_json: None,
            expected_version: None,
        })
        .await
        .unwrap();
        let service = GoalService::new(repo, Arc::new(MockAccountService::default()));
        let valuations = HashMap::from([("acct-1".to_string(), 100_000.0)]);

        let prepared = service
            .prepare_retirement_simulation_input("fire", &valuations)
            .await
            .unwrap();

        assert_eq!(prepared.current_portfolio, 75_000.0);
        let buckets = prepared.plan.tax.unwrap().withdrawal_buckets;
        assert_eq!(buckets.tax_deferred, 75_000.0);
        assert_eq!(buckets.taxable, 0.0);
    }

    /// A retirement goal with a saved plan counting all of one account worth 400,000.
    async fn compared_goal(
        plan: &RetirementPlan,
    ) -> (
        Arc<MockGoalRepository>,
        GoalService<MockGoalRepository>,
        AccountValuationMap,
    ) {
        let repo = Arc::new(MockGoalRepository::new(vec![retirement_goal(
            "fire",
            GOAL_LIFECYCLE_ACTIVE,
        )]));
        repo.set_funding_rules("fire", vec![share_rule("fire", "acct-1", 100.0)]);
        repo.save_goal_plan(SaveGoalPlan {
            goal_id: "fire".into(),
            plan_kind: "retirement".into(),
            planner_mode: Some("traditional".into()),
            settings_json: serde_json::to_string(plan).unwrap(),
            summary_json: None,
            expected_version: None,
        })
        .await
        .unwrap();
        let service = service_with_accounts(repo.clone(), &["acct-1"]);
        let valuations = HashMap::from([("acct-1".to_string(), 400_000.0)]);
        (repo, service, valuations)
    }

    fn as_json(overview: &RetirementOverview) -> serde_json::Value {
        serde_json::to_value(overview).unwrap()
    }

    #[tokio::test]
    async fn comparing_without_changes_gives_the_saved_overview_twice() {
        let (_, service, valuations) = compared_goal(&valid_retirement_plan()).await;
        let overview = service
            .compute_retirement_overview("fire", &valuations)
            .await
            .unwrap();
        let comparison = service
            .compare_retirement_proposal("fire", &RetirementProposal::default(), &valuations)
            .await
            .unwrap();

        assert_eq!(as_json(&comparison.saved), as_json(&overview));
        assert_eq!(as_json(&comparison.proposal), as_json(&overview));
        assert_eq!(comparison.plan_version, 1);
        assert_eq!(comparison.saved.portfolio_now, 400_000.0);
    }

    #[tokio::test]
    async fn a_comparison_applies_its_changes_to_the_saved_plan_and_leaves_one_time_bills() {
        let mut plan = valid_retirement_plan();
        plan.investment.inflation_rate = 0.0;
        plan.expenses.items[0].inflation_rate = Some(0.0);
        plan.expenses.items.push(ExpenseBucket {
            applies_while_saving: None,
            id: Some("roof".into()),
            label: None,
            monthly_amount: 1_000.0,
            inflation_rate: Some(0.0),
            start_age: Some(60),
            end_age: Some(61),
            essential: Some(true),
        });
        let (_, service, valuations) = compared_goal(&plan).await;
        let comparison = service
            .compare_retirement_proposal(
                "fire",
                &RetirementProposal {
                    retirement_age: Some(57),
                    monthly_contribution: Some(2_000.0),
                    recurring_spending_factor: Some(0.5),
                },
                &valuations,
            )
            .await
            .unwrap();
        let year = |overview: &RetirementOverview, age: u32| {
            overview
                .trajectory
                .iter()
                .find(|p| p.age == age)
                .cloned()
                .unwrap()
        };

        // The saved side is the saved plan: retired at 55 on 36,000 a year.
        assert_eq!(comparison.saved.retirement_start_age, Some(55));
        assert_eq!(year(&comparison.saved, 56).planned_expenses, Some(36_000.0));
        assert_eq!(year(&comparison.saved, 60).planned_expenses, Some(48_000.0));
        // The proposal works two more years, saving twice as much, then spends half.
        assert_eq!(comparison.proposal.retirement_start_age, Some(57));
        assert_eq!(year(&comparison.proposal, 56).phase, "accumulation");
        assert_eq!(year(&comparison.proposal, 56).annual_contribution, 24_000.0);
        assert_eq!(
            year(&comparison.proposal, 57).planned_expenses,
            Some(18_000.0)
        );
        // The roof is still 12,000 on top of the halved budget.
        assert_eq!(
            year(&comparison.proposal, 60).planned_expenses,
            Some(30_000.0)
        );
    }

    #[tokio::test]
    async fn a_comparison_refuses_what_it_cannot_change_or_value() {
        // Only the three named changes are read.
        assert!(serde_json::from_str::<RetirementProposal>(r#"{"retirementAge":60}"#).is_ok());
        for unknown in [
            r#"{"inflationRate":0.1}"#,
            r#"{"retirementAge":60,"plan":{}}"#,
        ] {
            assert!(
                serde_json::from_str::<RetirementProposal>(unknown).is_err(),
                "{unknown}"
            );
        }

        let (_, service, valuations) = compared_goal(&valid_retirement_plan()).await;
        let refused = [
            RetirementProposal {
                retirement_age: Some(44),
                ..Default::default()
            },
            RetirementProposal {
                retirement_age: Some(91),
                ..Default::default()
            },
            RetirementProposal {
                monthly_contribution: Some(-1.0),
                ..Default::default()
            },
            RetirementProposal {
                monthly_contribution: Some(f64::NAN),
                ..Default::default()
            },
            RetirementProposal {
                recurring_spending_factor: Some(-0.1),
                ..Default::default()
            },
            RetirementProposal {
                recurring_spending_factor: Some(f64::INFINITY),
                ..Default::default()
            },
        ];
        for proposal in refused {
            assert!(
                service
                    .compare_retirement_proposal("fire", &proposal, &valuations)
                    .await
                    .is_err(),
                "{proposal:?}"
            );
        }

        // A counted account with no value: no comparison on a partial portfolio.
        assert!(service
            .compare_retirement_proposal("fire", &RetirementProposal::default(), &HashMap::new())
            .await
            .is_err());
    }

    #[tokio::test]
    async fn a_comparison_leaves_the_saved_plan_funding_and_summary_untouched() {
        let (repo, service, valuations) = compared_goal(&valid_retirement_plan()).await;
        let stored = |repo: &MockGoalRepository| {
            (
                serde_json::to_string(&repo.load_goals().unwrap()).unwrap(),
                serde_json::to_string(&repo.load_goal_plan("fire").unwrap()).unwrap(),
                serde_json::to_string(&repo.load_funding_rules("fire").unwrap()).unwrap(),
            )
        };
        let before = stored(&repo);
        service
            .compare_retirement_proposal(
                "fire",
                &RetirementProposal {
                    retirement_age: Some(60),
                    monthly_contribution: Some(0.0),
                    recurring_spending_factor: Some(1.2),
                },
                &valuations,
            )
            .await
            .unwrap();
        assert_eq!(stored(&repo), before);
    }

    #[tokio::test]
    async fn a_simulation_of_a_proposal_runs_on_the_plans_the_comparison_shows() {
        let (_repo, service, valuations) = compared_goal(&valid_retirement_plan()).await;
        let proposal = two_years_later();
        let comparison = service
            .compare_retirement_proposal("fire", &proposal, &valuations)
            .await
            .unwrap();
        let plans = service
            .prepare_retirement_proposal_plans("fire", &proposal, &valuations)
            .await
            .unwrap();

        assert_eq!(plans.current_portfolio, comparison.saved.portfolio_now);
        assert_eq!(plans.planner_mode, RetirementTimingMode::Traditional);
        assert_eq!(plans.saved.personal.target_retirement_age, 55);
        assert_eq!(plans.proposal.personal.target_retirement_age, 57);
        assert_eq!(plans.proposal.investment.monthly_contribution, 1_500.0);

        // Both sides meet the same markets, path for path.
        let risk = plans.market_risk(50);
        assert_eq!((risk.saved.paths, risk.proposal.paths), (50, 50));
        let path = plans.market_path(3);
        assert_eq!(path.saved.len(), path.proposal.len());
        for (saved, proposal) in path.saved.iter().zip(&path.proposal) {
            assert_eq!(saved.age, proposal.age);
            assert_eq!(saved.annual_inflation, proposal.annual_inflation);
        }

        // Nothing changed: no path differs.
        let unchanged = service
            .prepare_retirement_proposal_plans("fire", &RetirementProposal::default(), &valuations)
            .await
            .unwrap()
            .market_risk(50);
        assert_eq!((unchanged.gained, unchanged.lost), (0, 0));
        assert_eq!(unchanged.saved, unchanged.proposal);
    }

    fn two_years_later() -> RetirementProposal {
        RetirementProposal {
            retirement_age: Some(57),
            monthly_contribution: Some(1_500.0),
            recurring_spending_factor: Some(0.9),
        }
    }

    /// The request the page sends after a review: the proposal with what its
    /// comparison was worked out from.
    fn reviewed(
        comparison: &RetirementComparison,
        proposal: &RetirementProposal,
    ) -> ApplyRetirementProposal {
        ApplyRetirementProposal {
            proposal: proposal.clone(),
            plan_version: comparison.plan_version,
            portfolio_now: comparison.saved.portfolio_now,
            tax_bucket_balances: comparison.saved.tax_bucket_balances,
        }
    }

    fn is_plan_changed(error: &crate::errors::Error) -> bool {
        error.public_error().error_code == "GOAL_PLAN_CHANGED"
    }

    #[tokio::test]
    async fn applying_a_reviewed_proposal_saves_the_plan_that_was_compared() {
        let mut plan = valid_retirement_plan();
        plan.expenses.items.push(ExpenseBucket {
            start_age: Some(70),
            end_age: Some(71),
            monthly_amount: 1_000.0,
            ..plan.expenses.items[0].clone()
        });
        let (repo, service, valuations) = compared_goal(&plan).await;
        // A field this version does not know rides along untouched.
        let mut settings: serde_json::Value =
            serde_json::from_str(&repo.load_goal_plan("fire").unwrap().unwrap().settings_json)
                .unwrap();
        settings["fromALaterVersion"] = serde_json::json!({ "kept": true });
        repo.save_goal_plan(SaveGoalPlan {
            goal_id: "fire".into(),
            plan_kind: "retirement".into(),
            planner_mode: Some("traditional".into()),
            settings_json: settings.to_string(),
            summary_json: None,
            expected_version: None,
        })
        .await
        .unwrap();

        let proposal = two_years_later();
        let comparison = service
            .compare_retirement_proposal("fire", &proposal, &valuations)
            .await
            .unwrap();
        let saved = service
            .apply_retirement_proposal("fire", &reviewed(&comparison, &proposal), &valuations)
            .await
            .unwrap();

        // One write: the revision after the one reviewed.
        assert_eq!(saved.version, comparison.plan_version + 1);
        let stored = repo.load_goal_plan("fire").unwrap().unwrap();
        assert_eq!(stored.version, saved.version);
        assert_eq!(stored.planner_mode.as_deref(), Some("traditional"));
        let settings: serde_json::Value = serde_json::from_str(&stored.settings_json).unwrap();
        assert_eq!(settings["personal"]["targetRetirementAge"], 57);
        assert_eq!(settings["investment"]["monthlyContribution"], 1_500.0);
        assert_eq!(
            settings["expenses"]["items"][0]["monthlyAmount"],
            3_000.0 * 0.9
        );
        assert_eq!(settings["expenses"]["items"][1]["monthlyAmount"], 1_000.0);
        assert_eq!(settings["fromALaterVersion"]["kept"], true);

        // The saved plan now gives what the proposal gave.
        let after = service
            .compute_retirement_overview("fire", &valuations)
            .await
            .unwrap();
        assert_eq!(as_json(&after), as_json(&comparison.proposal));
    }

    #[tokio::test]
    async fn a_proposal_reviewed_on_other_inputs_is_refused_and_nothing_is_written() {
        let proposal = two_years_later();
        let stored = |repo: &MockGoalRepository| {
            serde_json::to_string(&repo.load_goal_plan("fire").unwrap()).unwrap()
        };

        // The plan was saved again after the review.
        let (repo, service, valuations) = compared_goal(&valid_retirement_plan()).await;
        let comparison = service
            .compare_retirement_proposal("fire", &proposal, &valuations)
            .await
            .unwrap();
        let request = reviewed(&comparison, &proposal);
        let mut edited = valid_retirement_plan();
        edited.investment.monthly_contribution = 250.0;
        service
            .save_goal_plan(SaveGoalPlan {
                goal_id: "fire".into(),
                plan_kind: "retirement".into(),
                planner_mode: Some("traditional".into()),
                settings_json: serde_json::to_string(&edited).unwrap(),
                summary_json: None,
                expected_version: None,
            })
            .await
            .unwrap();
        let before = stored(&repo);
        let refused = service
            .apply_retirement_proposal("fire", &request, &valuations)
            .await
            .unwrap_err();
        assert!(is_plan_changed(&refused), "{refused}");
        assert_eq!(stored(&repo), before);

        // The share of the account reserved for the goal changed.
        let (repo, service, valuations) = compared_goal(&valid_retirement_plan()).await;
        let comparison = service
            .compare_retirement_proposal("fire", &proposal, &valuations)
            .await
            .unwrap();
        let request = reviewed(&comparison, &proposal);
        let before = stored(&repo);
        repo.set_funding_rules("fire", vec![share_rule("fire", "acct-1", 60.0)]);
        let refused = service
            .apply_retirement_proposal("fire", &request, &valuations)
            .await
            .unwrap_err();
        assert!(is_plan_changed(&refused), "{refused}");
        assert_eq!(stored(&repo), before);

        // The same money, now counted in another tax bucket.
        repo.set_funding_rules(
            "fire",
            vec![GoalFundingRule {
                tax_bucket: Some("tax_free".into()),
                ..share_rule("fire", "acct-1", 100.0)
            }],
        );
        let refused = service
            .apply_retirement_proposal("fire", &request, &valuations)
            .await
            .unwrap_err();
        assert!(is_plan_changed(&refused), "{refused}");
        assert_eq!(stored(&repo), before);

        // The account is worth something else now.
        repo.set_funding_rules("fire", vec![share_rule("fire", "acct-1", 100.0)]);
        let moved = HashMap::from([("acct-1".to_string(), 400_000.01)]);
        let refused = service
            .apply_retirement_proposal("fire", &request, &moved)
            .await
            .unwrap_err();
        assert!(is_plan_changed(&refused), "{refused}");
        assert_eq!(stored(&repo), before);

        // Back on the inputs it was reviewed on, it saves, once.
        let saved = service
            .apply_retirement_proposal("fire", &request, &valuations)
            .await
            .unwrap();
        assert_eq!(saved.version, comparison.plan_version + 1);
        // The same request again was reviewed on the revision before.
        let refused = service
            .apply_retirement_proposal("fire", &request, &valuations)
            .await
            .unwrap_err();
        assert!(is_plan_changed(&refused), "{refused}");
        assert_eq!(
            repo.load_goal_plan("fire").unwrap().unwrap().version,
            saved.version
        );
    }

    #[tokio::test]
    async fn applying_refuses_what_a_comparison_refuses_and_writes_nothing() {
        let (repo, service, valuations) = compared_goal(&valid_retirement_plan()).await;
        let comparison = service
            .compare_retirement_proposal("fire", &RetirementProposal::default(), &valuations)
            .await
            .unwrap();
        let before = serde_json::to_string(&repo.load_goal_plan("fire").unwrap()).unwrap();
        for proposal in [
            // Nothing to save.
            RetirementProposal::default(),
            // An age past the plan's last.
            RetirementProposal {
                retirement_age: Some(120),
                ..Default::default()
            },
            RetirementProposal {
                recurring_spending_factor: Some(f64::NAN),
                ..Default::default()
            },
        ] {
            let refused = service
                .apply_retirement_proposal("fire", &reviewed(&comparison, &proposal), &valuations)
                .await
                .unwrap_err();
            assert!(!is_plan_changed(&refused), "{refused}");
            assert_eq!(
                serde_json::to_string(&repo.load_goal_plan("fire").unwrap()).unwrap(),
                before
            );
        }
    }

    #[tokio::test]
    async fn refreshed_summary_and_overview_count_the_same_saved_retirement_shares() {
        let repo = Arc::new(MockGoalRepository::new(vec![
            retirement_goal("fire", GOAL_LIFECYCLE_ACTIVE),
            savings_goal("house", GOAL_LIFECYCLE_ACTIVE),
        ]));
        repo.set_funding_rules("house", vec![share_rule("house", "acct-1", 30.0)]);
        repo.save_goal_plan(SaveGoalPlan {
            goal_id: "fire".into(),
            plan_kind: "retirement".into(),
            planner_mode: Some("fire".into()),
            settings_json: serde_json::to_string(&valid_retirement_plan()).unwrap(),
            summary_json: None,
            expected_version: None,
        })
        .await
        .unwrap();
        let service = GoalService::new(repo.clone(), Arc::new(MockAccountService::default()));
        let valuations = HashMap::from([("acct-1".to_string(), 100_000.0)]);
        for (share, expected) in [
            (90.0, 70_000.0),
            (60.0, 60_000.0),
            (42.0, 42_000.0),
            (0.0, 0.0),
        ] {
            repo.set_funding_rules("fire", vec![share_rule("fire", "acct-1", share)]);
            let summary = service
                .refresh_summary_with_valuations("fire", &valuations)
                .await
                .unwrap();
            let overview = service
                .compute_retirement_overview("fire", &valuations)
                .await
                .unwrap();
            assert_eq!(summary.summary_current_value, Some(expected));
            assert_eq!(overview.portfolio_now, expected);
            assert_eq!(summary.summary_progress, Some(overview.progress));
        }
    }

    #[tokio::test]
    async fn retirement_shares_never_block_savings_goals_but_savings_goals_still_share_capacity() {
        let repo = Arc::new(MockGoalRepository::new(vec![
            retirement_goal("fire", GOAL_LIFECYCLE_ACTIVE),
            savings_goal("house", GOAL_LIFECYCLE_ACTIVE),
            savings_goal("car", GOAL_LIFECYCLE_ACTIVE),
        ]));
        repo.set_funding_rules("fire", vec![share_rule("fire", "acct-1", 100.0)]);
        let service = service_with_accounts(repo.clone(), &["acct-1"]);

        service
            .save_goal_funding("house", vec![funding_input("acct-1", 30.0)])
            .await
            .expect("retirement's 100% does not reserve the account");

        let err = service
            .save_goal_funding("car", vec![funding_input("acct-1", 80.0)])
            .await
            .expect_err("savings goals together cannot pass 100%");
        assert!(err.to_string().contains("overallocated"));

        service
            .save_goal_funding("fire", vec![funding_input("acct-1", 100.0)])
            .await
            .expect("retirement can count up to 100% whatever savings goals hold");
        assert_eq!(
            repo.load_funding_rules("fire").unwrap()[0].share_percent,
            100.0
        );
    }

    #[tokio::test]
    async fn reactivating_a_savings_goal_ignores_retirement_shares() {
        let repo = Arc::new(MockGoalRepository::new(vec![
            retirement_goal("fire", GOAL_LIFECYCLE_ACTIVE),
            savings_goal("house", GOAL_LIFECYCLE_ARCHIVED),
        ]));
        repo.set_funding_rules("fire", vec![share_rule("fire", "acct-1", 100.0)]);
        repo.set_funding_rules("house", vec![share_rule("house", "acct-1", 40.0)]);
        let service = GoalService::new(repo, Arc::new(MockAccountService::default()));

        let mut reactivated = savings_goal("house", GOAL_LIFECYCLE_ARCHIVED);
        reactivated.status_lifecycle = GOAL_LIFECYCLE_ACTIVE.to_string();
        service
            .update_goal(reactivated.into())
            .await
            .expect("retirement's share does not block reactivation");
    }

    #[tokio::test]
    async fn savings_goals_monthly_contribution_sums_active_plans_still_saving() {
        let mut past_due = savings_goal("past-due", GOAL_LIFECYCLE_ACTIVE);
        past_due.target_date = Some("2020-01-01".into());
        let mut home = savings_goal("home", GOAL_LIFECYCLE_ACTIVE);
        home.target_date = Some("2029-01-23".into());
        let repo = Arc::new(MockGoalRepository::new(vec![
            retirement_goal("fire", GOAL_LIFECYCLE_ACTIVE),
            home,
            savings_goal("car", GOAL_LIFECYCLE_ACTIVE),
            savings_goal("achieved", GOAL_LIFECYCLE_ACHIEVED),
            past_due,
            savings_goal("no-plan", GOAL_LIFECYCLE_ACTIVE),
        ]));
        for (goal_id, kind, monthly) in [
            ("fire", "retirement", 3_200.0),
            ("home", "save_up", 500.0),
            ("car", "save_up", 300.0),
            ("achieved", "save_up", 200.0),
            ("past-due", "save_up", 400.0),
        ] {
            repo.save_goal_plan(SaveGoalPlan {
                goal_id: goal_id.into(),
                plan_kind: kind.into(),
                planner_mode: None,
                settings_json: serde_json::json!({ "monthlyContribution": monthly }).to_string(),
                summary_json: None,
                expected_version: None,
            })
            .await
            .unwrap();
        }
        let service = GoalService::new(repo, Arc::new(MockAccountService::default()));
        let as_of = NaiveDate::from_ymd_opt(2026, 10, 30).unwrap();

        assert_eq!(
            service.savings_goals_monthly_contribution(as_of).unwrap(),
            800.0
        );
    }

    #[tokio::test]
    async fn savings_goal_changes_refresh_retirement_only_on_accounts_it_counts() {
        let mut fire = retirement_goal("fire", GOAL_LIFECYCLE_ACTIVE);
        fire.summary_current_value = Some(1.0);
        let repo = Arc::new(MockGoalRepository::new(vec![
            fire,
            savings_goal("house", GOAL_LIFECYCLE_ACTIVE),
            savings_goal("car", GOAL_LIFECYCLE_ACTIVE),
            savings_goal("boat", GOAL_LIFECYCLE_ACTIVE),
            savings_goal("trip", GOAL_LIFECYCLE_ACTIVE),
        ]));
        // FIRE counts acct-1 only; the trip saves in acct-2.
        repo.set_funding_rules("fire", vec![share_rule("fire", "acct-1", 100.0)]);
        repo.set_funding_rules("car", vec![share_rule("car", "acct-1", 10.0)]);
        repo.set_funding_rules("boat", vec![share_rule("boat", "acct-1", 15.0)]);
        repo.set_funding_rules("trip", vec![share_rule("trip", "acct-2", 50.0)]);
        let service = local_service_with_accounts(repo.clone(), &["acct-1", "acct-2"]);
        let mark_stale = || {
            repo.goals
                .lock()
                .unwrap()
                .get_mut("fire")
                .unwrap()
                .summary_current_value = Some(1.0);
        };
        // No accounts are valued, so a refresh writes 0.
        let fire_value = || repo.load_goal("fire").unwrap().summary_current_value;

        service
            .save_goal_funding("house", vec![funding_input("acct-1", 30.0)])
            .await
            .unwrap();
        assert_eq!(fire_value(), Some(0.0), "a new share of acct-1");

        mark_stale();
        let mut achieved = repo.load_goal("house").unwrap();
        achieved.status_lifecycle = GOAL_LIFECYCLE_ACHIEVED.to_string();
        service.update_goal(achieved.into()).await.unwrap();
        assert_eq!(
            fire_value(),
            Some(0.0),
            "releasing acct-1 on a lifecycle change"
        );

        mark_stale();
        service.delete_goal("car".into()).await.unwrap();
        assert_eq!(
            fire_value(),
            Some(0.0),
            "deleting a goal with a share of acct-1"
        );

        mark_stale();
        service
            .save_goal_funding("boat", vec![funding_input("acct-1", 15.0)])
            .await
            .unwrap();
        assert_eq!(
            fire_value(),
            Some(1.0),
            "saving the same share leaves it alone"
        );

        service
            .save_goal_funding("trip", vec![funding_input("acct-2", 70.0)])
            .await
            .unwrap();
        assert_eq!(
            fire_value(),
            Some(1.0),
            "a share of an account FIRE doesn't count"
        );

        let mut archived = repo.load_goal("trip").unwrap();
        archived.status_lifecycle = GOAL_LIFECYCLE_ARCHIVED.to_string();
        service.update_goal(archived.into()).await.unwrap();
        service.delete_goal("trip".into()).await.unwrap();
        assert_eq!(
            fire_value(),
            Some(1.0),
            "lifecycle and delete outside acct-1"
        );

        let mut renamed = repo.load_goal("boat").unwrap();
        renamed.title = "Sailboat".into();
        service.update_goal(renamed.into()).await.unwrap();
        assert_eq!(fire_value(), Some(1.0), "a title change leaves it alone");
    }

    #[tokio::test]
    async fn update_goal_rejects_unarchiving_retirement_when_another_exists() {
        let archived_goal = retirement_goal("old-retirement", GOAL_LIFECYCLE_ARCHIVED);
        let active_goal = retirement_goal("new-retirement", GOAL_LIFECYCLE_ACTIVE);
        let repo = Arc::new(MockGoalRepository::new(vec![
            archived_goal.clone(),
            active_goal,
        ]));
        let service = GoalService::new(repo, Arc::new(MockAccountService::default()));

        let mut updated = archived_goal;
        updated.status_lifecycle = GOAL_LIFECYCLE_ACTIVE.to_string();

        let err = service
            .update_goal(updated.into())
            .await
            .expect_err("unarchiving a second retirement goal should fail");

        assert!(err
            .to_string()
            .contains("Only one active retirement goal is allowed"));
    }

    #[tokio::test]
    async fn update_goal_rejects_reactivation_when_funding_would_overallocate_account() {
        let mut inactive_goal = test_goal(GOAL_LIFECYCLE_ARCHIVED, None);
        inactive_goal.id = "inactive-goal".into();
        let mut active_goal = test_goal(GOAL_LIFECYCLE_ACTIVE, None);
        active_goal.id = "active-goal".into();
        let repo = Arc::new(MockGoalRepository::new(vec![
            inactive_goal.clone(),
            active_goal,
        ]));
        repo.set_funding_rules(
            "inactive-goal",
            vec![share_rule("inactive-goal", "acct-1", 50.0)],
        );
        repo.set_funding_rules(
            "active-goal",
            vec![share_rule("active-goal", "acct-1", 60.0)],
        );
        let service = GoalService::new(repo, Arc::new(MockAccountService::default()));

        let mut updated = inactive_goal;
        updated.status_lifecycle = GOAL_LIFECYCLE_ACTIVE.to_string();

        let err = service
            .update_goal(updated.into())
            .await
            .expect_err("reactivating overallocated funding should fail");

        assert!(err.to_string().contains("overallocated"));
    }

    #[tokio::test]
    async fn save_goal_funding_rejects_unknown_tax_bucket() {
        let goal = retirement_goal("goal-1", GOAL_LIFECYCLE_ACTIVE);
        let repo = Arc::new(MockGoalRepository::new(vec![goal]));
        let service = GoalService::new(repo, Arc::new(MockAccountService::default()));

        let err = service
            .save_goal_funding(
                "goal-1",
                vec![GoalFundingRuleInput {
                    account_id: "acct-1".into(),
                    share_percent: 50.0,
                    tax_bucket: Some("tax_deffered".into()),
                }],
            )
            .await
            .expect_err("unknown tax bucket should fail validation");

        assert!(err.to_string().contains("Unsupported tax bucket"));
    }

    #[tokio::test]
    async fn save_goal_funding_rejects_credit_card_accounts() {
        let goal = retirement_goal("goal-1", GOAL_LIFECYCLE_ACTIVE);
        let repo = Arc::new(MockGoalRepository::new(vec![goal]));
        let account_service = MockAccountService {
            accounts: Mutex::new(vec![test_account("acct-card", "CREDIT_CARD")]),
        };
        let service = GoalService::new(repo, Arc::new(account_service));

        let err = service
            .save_goal_funding(
                "goal-1",
                vec![GoalFundingRuleInput {
                    account_id: "acct-card".into(),
                    share_percent: 50.0,
                    tax_bucket: Some("taxable".into()),
                }],
            )
            .await
            .expect_err("credit cards should not be goal funding accounts");

        assert!(err.to_string().contains("not eligible for goal funding"));
    }

    #[tokio::test]
    async fn refresh_retirement_summary_without_plan_updates_current_value_only() {
        let mut goal = retirement_goal("goal-1", GOAL_LIFECYCLE_ACTIVE);
        goal.summary_target_amount = Some(500_000.0);
        goal.summary_progress = Some(0.2);
        goal.projected_completion_date = Some("2045-01-01".to_string());
        goal.projected_value_at_target_date = Some(750_000.0);
        goal.status_health = "on_track".to_string();

        let repo = Arc::new(MockGoalRepository::new(vec![goal]));
        repo.set_funding_rules("goal-1", vec![share_rule("goal-1", "acct-1", 50.0)]);
        let service = GoalService::new(repo, Arc::new(MockAccountService::default()));
        let valuations = HashMap::from([("acct-1".to_string(), 80_000.0)]);

        let refreshed = service
            .refresh_summary_with_valuations("goal-1", &valuations)
            .await
            .expect("refresh should not require a saved retirement plan");

        assert_eq!(refreshed.summary_current_value, Some(40_000.0));
        assert_eq!(refreshed.summary_target_amount, None);
        assert_eq!(refreshed.summary_progress, None);
        assert_eq!(refreshed.projected_completion_date, None);
        assert_eq!(refreshed.projected_value_at_target_date, None);
        assert_eq!(refreshed.status_health, "not_applicable");
    }

    #[test]
    fn achieved_summary_value_uses_persisted_summary_value() {
        let goal = test_goal("achieved", Some(42_000.0));
        let rules = vec![share_rule("goal-1", "acct-1", 100.0)];
        let mut vals = HashMap::new();
        vals.insert("acct-1".into(), 80_000.0);

        let current_value = compute_summary_current_value(&goal, &rules, &vals);
        assert!((current_value - 42_000.0).abs() < 0.01);
    }

    #[test]
    fn active_summary_value_uses_live_share_value() {
        let goal = test_goal("active", Some(42_000.0));
        let rules = vec![share_rule("goal-1", "acct-1", 100.0)];
        let mut vals = HashMap::new();
        vals.insert("acct-1".into(), 80_000.0);

        let current_value = compute_summary_current_value(&goal, &rules, &vals);
        assert!((current_value - 80_000.0).abs() < 0.01);
    }
    #[tokio::test]
    async fn save_up_summary_recalculates_health_and_completion_from_current_inputs() {
        let mut goal = test_goal("active", Some(100_000.0));
        goal.target_date = Some("2035-12-31".into());
        goal.status_health = "on_track".into();
        goal.projected_value_at_target_date = Some(150_000.0);
        goal.projected_completion_date = Some("2030-01-01".into());
        let repo = Arc::new(MockGoalRepository::new(vec![goal]));
        repo.set_funding_rules("goal-1", vec![share_rule("goal-1", "acct-1", 100.0)]);
        let service = GoalService::new(repo.clone(), Arc::new(MockAccountService::default()));
        let valuations = HashMap::from([("acct-1".to_string(), 1_000.0)]);
        let overview = service
            .compute_save_up_overview("goal-1", &valuations)
            .await
            .unwrap();
        let summary = service
            .refresh_summary_with_valuations("goal-1", &valuations)
            .await
            .unwrap();
        assert_eq!(summary.status_health, overview.health);
        assert_eq!(summary.status_health, "off_track");
        assert_eq!(
            summary.projected_value_at_target_date,
            Some(overview.projected_value_at_target_date)
        );
        assert_eq!(
            summary.projected_completion_date,
            overview.projected_completion_date
        );
        assert_eq!(summary.summary_progress, Some(overview.progress));
        service
            .save_goal_plan(SaveGoalPlan {
                goal_id: "goal-1".into(),
                plan_kind: "save_up".into(),
                planner_mode: None,
                settings_json: r#"{"monthlyContribution":100000,"expectedAnnualReturn":0}"#.into(),
                summary_json: None,
                expected_version: None,
            })
            .await
            .unwrap();
        let changed = service
            .refresh_summary_with_valuations("goal-1", &valuations)
            .await
            .unwrap();
        assert_eq!(changed.status_health, "on_track");
        assert_ne!(
            changed.projected_completion_date,
            summary.projected_completion_date
        );
    }

    #[tokio::test]
    async fn archived_refresh_is_frozen_and_invalid_inputs_clear_old_health() {
        let mut goal = test_goal("archived", Some(42_000.0));
        goal.status_health = "on_track".into();
        let repo = Arc::new(MockGoalRepository::new(vec![goal.clone()]));
        let service = GoalService::new(repo.clone(), Arc::new(MockAccountService::default()));
        assert_eq!(service.refresh_goal_summary("goal-1").await.unwrap(), goal);
        goal.status_lifecycle = "active".into();
        goal.target_date = Some("invalid-date".into());
        repo.update_goal(goal).await.unwrap();
        let summary = service
            .refresh_summary_with_valuations("goal-1", &HashMap::new())
            .await
            .unwrap();
        assert_eq!(summary.status_health, "not_applicable");
        assert_eq!(summary.projected_value_at_target_date, None);
        repo.set_funding_rules("goal-1", vec![share_rule("goal-1", "acct-1", 100.0)]);
        repo.save_goal_plan(SaveGoalPlan {
            goal_id: "goal-1".into(),
            plan_kind: "save_up".into(),
            planner_mode: None,
            settings_json: "{".into(),
            summary_json: None,
            expected_version: None,
        })
        .await
        .unwrap();
        let summary = service
            .refresh_summary_with_valuations(
                "goal-1",
                &HashMap::from([("acct-1".into(), 80_000.0)]),
            )
            .await
            .unwrap();
        assert_eq!(summary.summary_current_value, Some(80_000.0));
        assert_eq!(summary.summary_progress, Some(0.8));
        assert_eq!(summary.status_health, "not_applicable");
    }

    #[test]
    fn summary_notifications_share_lifecycle_policy_and_preserve_input_changes() {
        assert!(GoalSummariesUpdated::from_goals(&[], false).is_none());
        let goal = test_goal("archived", None);
        assert!(GoalSummariesUpdated::from_goals(std::slice::from_ref(&goal), false).is_none());
        // Archiving is an input edit that other clients still need to see.
        let payload = GoalSummariesUpdated::from_goals(&[goal], true).unwrap();
        assert_eq!(payload.goal_ids, vec!["goal-1"]);
        assert!(payload.inputs_changed);
    }

    #[tokio::test]
    async fn omitted_deadline_is_preserved_but_explicit_null_clears_it_and_its_health() {
        let mut goal = test_goal("active", None);
        goal.target_date = Some("2030-12-31".into());
        goal.status_health = "on_track".into();
        let repo = Arc::new(MockGoalRepository::new(vec![goal.clone()]));
        let service = local_service(repo.clone());
        let mut wire = serde_json::to_value(&goal).unwrap();
        wire.as_object_mut().unwrap().remove("targetDate");
        let omitted: GoalUpdate = serde_json::from_value(wire.clone()).unwrap();
        assert_eq!(omitted.target_date, None);
        let preserved = service.update_goal(omitted).await.unwrap();
        assert_eq!(preserved.target_date.as_deref(), Some("2030-12-31"));
        wire["targetDate"] = serde_json::Value::Null;
        let clear: GoalUpdate = serde_json::from_value(wire.clone()).unwrap();
        assert_eq!(clear.target_date, Some(None));
        let cleared = service.update_goal(clear).await.unwrap();
        assert_eq!(cleared.target_date, None);
        assert_eq!(cleared.status_health, "not_applicable");
        assert_eq!(cleared.projected_value_at_target_date, None);
        wire["targetDate"] = serde_json::json!("2031-01-01");
        let dated = service
            .update_goal(serde_json::from_value(wire).unwrap())
            .await
            .unwrap();
        assert_eq!(dated.target_date.as_deref(), Some("2031-01-01"));
    }
    fn local_service(repo: Arc<MockGoalRepository>) -> GoalService<MockGoalRepository> {
        local_service_with_accounts(repo, &[])
    }

    fn local_service_with_accounts(
        repo: Arc<MockGoalRepository>,
        account_ids: &[&str],
    ) -> GoalService<MockGoalRepository> {
        use crate::test_support::in_memory::*;
        let accounts = Arc::new(InMemoryAccountRepository::new(vec![]));
        let quotes = Arc::new(InMemoryQuoteService::new(vec![], vec![]));
        let assets = Arc::new(
            crate::assets::AssetService::new(
                Arc::new(InMemoryAssetRepository::new(vec![])),
                quotes.clone(),
            )
            .unwrap(),
        );
        let snapshots = Arc::new(crate::portfolio::snapshot::SnapshotService::new(
            Arc::new(RwLock::new("UTC".into())),
            accounts,
            Arc::new(InMemorySnapshotRepository::new(HashSet::new())),
            Arc::new(InMemoryActivityRepository::new(vec![], HashSet::new())),
        ));
        let goal_accounts = MockAccountService {
            accounts: Mutex::new(
                account_ids
                    .iter()
                    .map(|id| test_account(id, "SECURITIES"))
                    .collect(),
            ),
        };
        GoalService::new(repo, Arc::new(goal_accounts)).with_valuation_services(
            GoalValuationServices {
                snapshots,
                assets,
                quotes,
                fx: Arc::new(crate::fx::FxService::new(Arc::new(
                    InMemoryFxRepository::new(vec![]),
                ))),
                base_currency: Arc::new(RwLock::new("USD".into())),
            },
        )
    }

    #[tokio::test]
    async fn summary_valuations_isolate_unrelated_missing_fx_without_provider_fetches() {
        use crate::portfolio::snapshot::SnapshotRepositoryTrait;
        use crate::test_support::in_memory::*;
        use crate::test_support::scenario::{as_of_instant, load_all_scenarios};
        let mut facts = load_all_scenarios()
            .into_iter()
            .map(|scenario| scenario.facts())
            .find(|facts| {
                facts
                    .observed_snapshots
                    .iter()
                    .any(|snapshot| !snapshot.positions.is_empty())
            })
            .expect("an observed holdings fixture");
        let _clock = crate::utils::clock::freeze(as_of_instant(facts.as_of, &facts.timezone));
        let mut unrelated = facts.accounts[0].clone();
        unrelated.id = "unrelated-cop".into();
        unrelated.currency = "COP".into();
        facts.accounts.push(unrelated);
        let mut unknown_snapshot = facts.observed_snapshots[0].clone();
        unknown_snapshot.id = "unrelated-snapshot".into();
        unknown_snapshot.account_id = "unrelated-cop".into();
        unknown_snapshot.currency = "COP".into();
        unknown_snapshot.positions.clear();
        unknown_snapshot.cash_balances =
            HashMap::from([("COP".into(), rust_decimal_macros::dec!(100000))]);
        facts.observed_snapshots.push(unknown_snapshot);
        let mut incomplete_goal = test_goal("active", Some(12345.0));
        incomplete_goal.summary_progress = Some(0.5);
        incomplete_goal.projected_completion_date = Some("2027-12-31".into());
        incomplete_goal.projected_value_at_target_date = Some(25000.0);
        incomplete_goal.status_health = "on_track".into();
        incomplete_goal.id = "incomplete-goal".into();
        let repo = Arc::new(MockGoalRepository::new(vec![
            test_goal("active", None),
            incomplete_goal,
        ]));
        repo.set_funding_rules(
            "incomplete-goal",
            vec![share_rule("incomplete-goal", "unrelated-cop", 100.0)],
        );
        let account_id = facts.observed_snapshots[0].account_id.clone();
        repo.set_funding_rules("goal-1", vec![share_rule("goal-1", &account_id, 100.0)]);
        // These doubles panic on provider/sync methods. Real services may only use stored data.
        let quotes = Arc::new(InMemoryQuoteService::new(
            facts.quotes,
            facts.assets.clone(),
        ));
        let assets = Arc::new(
            crate::assets::AssetService::new(
                Arc::new(InMemoryAssetRepository::new(facts.assets)),
                quotes.clone(),
            )
            .unwrap(),
        );
        let snapshots = Arc::new(InMemorySnapshotRepository::new(HashSet::new()));
        snapshots
            .save_snapshots(&facts.observed_snapshots)
            .await
            .unwrap();
        let accounts = Arc::new(InMemoryAccountRepository::new(facts.accounts.clone()));
        let snapshot_service = Arc::new(crate::portfolio::snapshot::SnapshotService::new(
            Arc::new(RwLock::new(facts.timezone)),
            accounts,
            snapshots,
            Arc::new(InMemoryActivityRepository::new(vec![], HashSet::new())),
        ));
        let fx = Arc::new(crate::fx::FxService::new(Arc::new(
            InMemoryFxRepository::new(facts.fx_rates),
        )));
        use crate::fx::FxServiceTrait;
        fx.initialize().unwrap();
        let account_service = Arc::new(MockAccountService {
            accounts: Mutex::new(facts.accounts),
        });
        let service = GoalService::new(repo, account_service.clone()).with_valuation_services(
            GoalValuationServices {
                snapshots: snapshot_service,
                assets,
                quotes,
                fx,
                base_currency: Arc::new(RwLock::new(facts.base_currency)),
            },
        );
        let values = service.current_valuation_map().await.unwrap();
        assert!(values.contains_key(&account_id));
        assert!(!values.contains_key("unrelated-cop"));
        let unavailable = service
            .refresh_goal_summary("incomplete-goal")
            .await
            .unwrap();
        assert_eq!(unavailable.summary_current_value, None);
        let stored = service.goal_repo.load_goal("incomplete-goal").unwrap();
        assert_eq!(stored.summary_current_value, None);
        assert_eq!(stored.summary_progress, None);
        assert_eq!(stored.projected_completion_date, None);
        assert_eq!(stored.projected_value_at_target_date, None);
        assert_eq!(stored.status_health, "not_applicable");
        assert!(service
            .compute_save_up_overview("incomplete-goal", &values)
            .await
            .is_err());
        let refreshed = service.refresh_all_goal_summaries().await.unwrap();
        assert_eq!(refreshed.len(), 2);
        assert!(refreshed.iter().any(|goal| goal.id == "goal-1"));
        assert!(refreshed
            .iter()
            .any(|goal| goal.id == "incomplete-goal" && goal.summary_current_value.is_none()));
        let mut recovered = values.clone();
        recovered.insert("unrelated-cop".into(), 250.0);
        service
            .refresh_summary_with_valuations("incomplete-goal", &recovered)
            .await
            .unwrap();
        let stored = service.goal_repo.load_goal("incomplete-goal").unwrap();
        assert_eq!(stored.summary_current_value, Some(250.0));
        let summary = service.refresh_goal_summary("goal-1").await.unwrap();
        assert_eq!(
            summary.summary_current_value,
            values.get(&account_id).copied()
        );
        for (active, archived) in [(true, true), (false, false)] {
            {
                let mut accounts = account_service.accounts.lock().unwrap();
                let excluded = accounts
                    .iter_mut()
                    .find(|account| account.id == "unrelated-cop")
                    .unwrap();
                excluded.is_active = active;
                excluded.is_archived = archived;
            }
            let summary = service
                .refresh_goal_summary("incomplete-goal")
                .await
                .unwrap();
            assert_eq!(
                summary.summary_current_value,
                Some(0.0),
                "intentionally excluded funding accounts contribute zero"
            );
            assert!(service
                .compute_save_up_overview(
                    "incomplete-goal",
                    &service.current_valuation_map().await.unwrap()
                )
                .await
                .is_ok());
        }
    }

    #[tokio::test]
    async fn batch_refresh_isolates_failed_writes_and_cached_reads_need_no_valuation_source() {
        let mut second = test_goal("active", None);
        second.id = "goal-2".into();
        let repo = Arc::new(MockGoalRepository::new(vec![
            test_goal("active", None),
            second,
        ]));
        let cached = GoalService::new(repo.clone(), Arc::new(MockAccountService::default()));
        assert_eq!(cached.get_goals().unwrap().len(), 2);
        *repo.failed_summary.lock().unwrap() = Some("goal-1".into());
        let service = local_service(repo);
        let written = service.refresh_all_goal_summaries().await.unwrap();
        assert_eq!(written.len(), 1);
        assert_eq!(written[0].id, "goal-2");
    }

    #[tokio::test]
    async fn retirement_summary_uses_the_same_health_as_the_detail_overview() {
        let repo = Arc::new(MockGoalRepository::new(vec![retirement_goal(
            "goal-1", "active",
        )]));
        repo.set_funding_rules("goal-1", vec![share_rule("goal-1", "acct-1", 100.0)]);
        let service = GoalService::new(repo, Arc::new(MockAccountService::default()));
        let plan = valid_retirement_plan();
        service
            .save_goal_plan(SaveGoalPlan {
                goal_id: "goal-1".into(),
                plan_kind: "retirement".into(),
                planner_mode: Some("fire".into()),
                settings_json: serde_json::to_string(&plan).unwrap(),
                summary_json: None,
                expected_version: None,
            })
            .await
            .unwrap();
        for value in [0.0, 1_000_000.0, 5_000_000.0] {
            let valuations = HashMap::from([("acct-1".into(), value)]);
            let overview = service
                .compute_retirement_overview("goal-1", &valuations)
                .await
                .unwrap();
            let saved = service
                .refresh_summary_with_valuations("goal-1", &valuations)
                .await
                .unwrap();
            assert_eq!(
                saved.status_health,
                retirement_goal_health_from_overview_status(&overview.status)
            );
            let target = &overview.target_reconciliation;
            assert!(target.required_capital_today_value < target.required_capital_nominal);
            assert_eq!(
                saved.summary_target_amount,
                Some(target.required_capital_today_value)
            );
            assert_eq!(saved.summary_progress, Some(overview.progress));
            assert_eq!(
                saved.projected_value_at_target_date,
                Some(target.portfolio_at_target_today_value)
            );
            assert_eq!(
                overview.progress,
                (value / target.required_capital_today_value).min(1.0)
            );
            assert!(saved.projected_completion_date.is_some());
        }

        // No date to count down to when the plan never reaches independence.
        let mut never = valid_retirement_plan();
        never.investment.monthly_contribution = 0.0;
        service
            .save_goal_plan(SaveGoalPlan {
                goal_id: "goal-1".into(),
                plan_kind: "retirement".into(),
                planner_mode: Some("fire".into()),
                settings_json: serde_json::to_string(&never).unwrap(),
                summary_json: None,
                expected_version: None,
            })
            .await
            .unwrap();
        let saved = service
            .refresh_summary_with_valuations("goal-1", &HashMap::from([("acct-1".into(), 0.0)]))
            .await
            .unwrap();
        assert_eq!(saved.status_health, "off_track");
        assert_eq!(saved.projected_completion_date, None);
    }

    #[tokio::test]
    async fn post_edit_refresh_cannot_be_overwritten_by_an_older_batch() {
        let repo = Arc::new(MockGoalRepository::new(vec![test_goal("active", None)]));
        let started = Arc::new(tokio::sync::Notify::new());
        let release = Arc::new(tokio::sync::Notify::new());
        *repo.summary_gate.lock().unwrap() = Some((started.clone(), release.clone()));
        let service = Arc::new(local_service(repo.clone()));
        let batch_service = service.clone();
        let batch = tokio::spawn(async move { batch_service.refresh_all_goal_summaries().await });
        started.notified().await;
        let mut goal = repo.load_goal("goal-1").unwrap();
        goal.target_amount = Some(200_000.0);
        repo.update_goal(goal).await.unwrap();
        let edited_service = service.clone();
        let edit = tokio::spawn(async move { edited_service.refresh_goal_summary("goal-1").await });
        // The edit's refresh must wait until the old batch's write finishes.
        tokio::task::yield_now().await;
        release.notify_one();
        batch.await.unwrap().unwrap();
        edit.await.unwrap().unwrap();
        assert_eq!(
            repo.load_goal("goal-1").unwrap().summary_target_amount,
            Some(200_000.0)
        );
    }

    #[tokio::test]
    async fn date_advancement_updates_health_without_changing_portfolio() {
        let _clock = crate::utils::clock::freeze("2026-01-01T12:00:00Z".parse().unwrap());
        let mut goal = test_goal("active", None);
        goal.target_amount = Some(10_000.0);
        goal.target_date = Some("2026-12-31".into());
        let repo = Arc::new(MockGoalRepository::new(vec![goal]));
        let service = local_service(repo);
        service
            .save_goal_plan(SaveGoalPlan {
                goal_id: "goal-1".into(),
                plan_kind: "save_up".into(),
                planner_mode: None,
                settings_json: r#"{"monthlyContribution":1000,"expectedAnnualReturn":0}"#.into(),
                summary_json: None,
                expected_version: None,
            })
            .await
            .unwrap();
        assert_eq!(
            service
                .refresh_goal_summary("goal-1")
                .await
                .unwrap()
                .status_health,
            "on_track"
        );
        crate::utils::clock::set_frozen("2026-12-01T12:00:00Z".parse().unwrap());
        assert_eq!(
            service
                .refresh_goal_summary("goal-1")
                .await
                .unwrap()
                .status_health,
            "off_track"
        );
    }
}
