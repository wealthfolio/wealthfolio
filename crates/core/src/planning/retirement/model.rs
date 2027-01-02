use chrono::{Datelike, NaiveDate};
use serde::{Deserialize, Serialize};

use crate::portfolio::fire::GlidepathSettings;

/// Default annual draw estimate for defined-contribution income streams that
/// have fund details but no explicit monthly payout.
pub const DEFAULT_DC_PAYOUT_ESTIMATE_RATE: f64 = 0.035;

fn default_pre_retirement_annual_return() -> f64 {
    0.0577
}

fn default_retirement_annual_return() -> f64 {
    0.0337
}

fn default_annual_investment_fee_rate() -> f64 {
    0.006
}

fn default_annual_volatility() -> f64 {
    0.12
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct RetirementPlan {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    pub personal: PersonalProfile,
    pub expenses: ExpenseBudget,
    pub income_streams: Vec<RetirementIncomeStream>,
    pub investment: InvestmentAssumptions,
    pub tax: Option<TaxProfile>,
    pub currency: String,
}

impl RetirementPlan {
    /// The plan without its one-time amounts, for figures that describe the
    /// recurring budget. The projection itself always uses the whole plan.
    pub fn recurring_only(&self) -> RetirementPlan {
        let mut plan = self.clone();
        plan.expenses.items.retain(|item| !item.is_single_year());
        plan.income_streams
            .retain(|stream| !stream.is_single_year());
        plan
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PersonalProfile {
    #[serde(default)]
    pub birth_year_month: Option<String>,
    pub current_age: u32,
    pub target_retirement_age: u32,
    pub planning_horizon_age: u32,
    pub current_annual_salary: Option<f64>,
    pub salary_growth_rate: Option<f64>,
    /// Where the plan's yearly rows fall in the calendar, set by
    /// `normalize_retirement_plan_ages`. Derived from the date, never stored.
    #[serde(skip)]
    pub calendar: Option<PlanCalendar>,
}

/// How the plan's yearly rows line up with the calendar.
///
/// Every row is a calendar year. The first is what is left of the current year, from
/// today to 31 December, and each row's age is the age turned during that year. Money
/// grows, is paid in and is spent only for the part of a year a row covers, and a
/// rate that grows over time grows from today to the start of the row.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PlanCalendar {
    /// The age turned this calendar year: the first row's age.
    pub first_age: u32,
    /// The share of a year the first row covers, above 0 and at most 1.
    pub first_year_fraction: f64,
}

impl PlanCalendar {
    /// Whole years from today, for a plan that was given no date.
    pub fn whole_years(first_age: u32) -> Self {
        Self {
            first_age,
            first_year_fraction: 1.0,
        }
    }

    /// The rest of `as_of`'s calendar year, counting `as_of` itself.
    pub fn from_calendar(first_age: u32, as_of: NaiveDate) -> Self {
        Self {
            first_age,
            first_year_fraction: rest_of_year_fraction(as_of),
        }
    }

    /// The share of a year the row at `age` covers.
    pub fn year_fraction(&self, age: u32) -> f64 {
        if age <= self.first_age {
            self.first_year_fraction
        } else {
            1.0
        }
    }

    /// Years from today to the start of the row at `age`.
    pub fn years_until(&self, age: u32) -> f64 {
        if age <= self.first_age {
            0.0
        } else {
            self.first_year_fraction + (age - self.first_age - 1) as f64
        }
    }

    /// Years from the start of the row at `from` to the start of the row at `to`.
    pub fn years_between(&self, from: u32, to: u32) -> f64 {
        (self.years_until(to) - self.years_until(from)).max(0.0)
    }
}

/// The share of `as_of`'s calendar year still ahead, counting `as_of` itself: 1 on
/// 1 January, 1/365 on 31 December.
pub fn rest_of_year_fraction(as_of: NaiveDate) -> f64 {
    let (Some(start), Some(next)) = (
        NaiveDate::from_ymd_opt(as_of.year(), 1, 1),
        NaiveDate::from_ymd_opt(as_of.year() + 1, 1, 1),
    ) else {
        return 1.0;
    };
    let days_in_year = (next - start).num_days() as f64;
    let days_left = (next - as_of).num_days() as f64;
    (days_left / days_in_year).clamp(f64::MIN_POSITIVE, 1.0)
}

impl RetirementPlan {
    /// The plan's calendar rows: as normalised, or whole years from the current age.
    pub fn calendar(&self) -> PlanCalendar {
        self.personal
            .calendar
            .unwrap_or_else(|| PlanCalendar::whole_years(self.personal.current_age))
    }
}

/// The age turned during `as_of`'s calendar year.
pub fn age_turned_in_year(birth_year_month: &str, as_of: NaiveDate) -> Option<u32> {
    let (year, month) = birth_year_month.split_once('-')?;
    let birth_year = year.parse::<i32>().ok()?;
    let birth_month = month.parse::<u32>().ok()?;
    if !(1..=12).contains(&birth_month) || birth_year > as_of.year() {
        return None;
    }
    u32::try_from(as_of.year() - birth_year).ok()
}

pub fn age_from_birth_year_month(birth_year_month: &str, as_of: NaiveDate) -> Option<u32> {
    let (year, month) = birth_year_month.split_once('-')?;
    let birth_year = year.parse::<i32>().ok()?;
    let birth_month = month.parse::<u32>().ok()?;
    if !(1..=12).contains(&birth_month) || birth_year > as_of.year() {
        return None;
    }

    let mut age = as_of.year() - birth_year;
    if as_of.month() < birth_month {
        age -= 1;
    }
    u32::try_from(age).ok()
}

pub fn normalize_retirement_plan_ages(plan: &mut RetirementPlan, as_of: chrono::NaiveDate) {
    let birth_year_month = plan.personal.birth_year_month.clone();
    let mut first_age = plan.personal.current_age;
    if let Some(birth_year_month) = birth_year_month.as_deref() {
        if let Some(age) = age_from_birth_year_month(birth_year_month, as_of) {
            plan.personal.current_age = age;
            // The first row is this calendar year, at the age turned in it.
            first_age = age_turned_in_year(birth_year_month, as_of)
                .unwrap_or(age)
                .max(age);
            // A target age that falls this year or earlier means retiring now, not
            // another working year.
            if plan.personal.target_retirement_age < first_age {
                plan.personal.target_retirement_age = first_age;
            }
            plan.personal.planning_horizon_age =
                plan.personal.planning_horizon_age.max(first_age + 1);
        }
    }
    // A plan with no birth month counts its current age as this year's.
    plan.personal.calendar = Some(PlanCalendar::from_calendar(first_age, as_of));
}

#[cfg(test)]
mod tests {
    const AS_OF: chrono::NaiveDate = chrono::NaiveDate::from_ymd_opt(2026, 1, 1).unwrap();
    use super::{
        age_from_birth_year_month, age_turned_in_year, normalize_retirement_plan_ages,
        rest_of_year_fraction, PayoutMode, PlanCalendar, RetirementIncomeStream, RetirementPlan,
        StreamKind,
    };
    use chrono::{Datelike, NaiveDate};

    #[test]
    fn the_first_row_is_the_rest_of_the_calendar_year() {
        let day = |m, d| NaiveDate::from_ymd_opt(2026, m, d).unwrap();
        assert_eq!(rest_of_year_fraction(day(1, 1)), 1.0);
        assert!((rest_of_year_fraction(day(12, 31)) - 1.0 / 365.0).abs() < 1e-15);
        assert!((rest_of_year_fraction(day(12, 27)) - 5.0 / 365.0).abs() < 1e-15);
        let leap_day = NaiveDate::from_ymd_opt(2028, 7, 1).unwrap();
        assert!((rest_of_year_fraction(leap_day) - 184.0 / 366.0).abs() < 1e-15);

        let calendar = PlanCalendar::from_calendar(45, day(7, 1));
        let f = rest_of_year_fraction(day(7, 1));
        assert_eq!(calendar.year_fraction(45), f);
        assert_eq!(calendar.year_fraction(46), 1.0);
        assert_eq!(calendar.years_until(45), 0.0);
        assert!((calendar.years_until(47) - (f + 1.0)).abs() < 1e-15);
        assert!((calendar.years_between(46, 48) - 2.0).abs() < 1e-12);
    }

    #[test]
    fn a_row_is_at_the_age_turned_that_year() {
        let as_of = NaiveDate::from_ymd_opt(2026, 6, 15).unwrap();
        let mut plan: RetirementPlan = serde_json::from_str(
            r#"{
                "personal": {
                    "birthYearMonth": "1981-11",
                    "currentAge": 1,
                    "targetRetirementAge": 40,
                    "planningHorizonAge": 90
                },
                "expenses": { "items": [] },
                "incomeStreams": [],
                "investment": {
                    "inflationRate": 0.02,
                    "monthlyContribution": 0.0,
                    "contributionGrowthRate": 0.0,
                    "glidePath": null
                },
                "tax": null,
                "currency": "CAD"
            }"#,
        )
        .expect("plan should parse");

        normalize_retirement_plan_ages(&mut plan, as_of);

        // 44 today, 45 in November: the 2026 row is at 45, and a target already
        // reached means retiring this year.
        assert_eq!(plan.personal.current_age, 44);
        assert_eq!(plan.calendar().first_age, 45);
        assert_eq!(plan.personal.target_retirement_age, 45);
        assert_eq!(age_turned_in_year("1981-11", as_of), Some(45));
        // `plan-adapter.test.ts` rejects the same malformed values.
        assert_eq!(age_turned_in_year("1981-11-01", as_of), None);
        assert_eq!(age_turned_in_year("1981", as_of), None);
        assert_eq!(age_turned_in_year("1981-13", as_of), None);
        // Derived from the date, so it never reaches the saved plan.
        assert!(!serde_json::to_string(&plan).unwrap().contains("calendar"));
    }

    #[test]
    fn derives_age_from_birth_year_month() {
        let as_of = NaiveDate::from_ymd_opt(2026, 4, 21).unwrap();

        assert_eq!(age_from_birth_year_month("1981-04", as_of), Some(45));
        assert_eq!(age_from_birth_year_month("1981-05", as_of), Some(44));
        assert_eq!(age_from_birth_year_month("1981-13", as_of), None);
    }

    #[test]
    fn old_withdrawal_rule_json_is_ignored() {
        let raw = r#"{
            "personal": {
                "currentAge": 45,
                "targetRetirementAge": 55,
                "planningHorizonAge": 90
            },
            "expenses": { "items": [{ "monthlyAmount": 6000.0 }] },
            "incomeStreams": [],
            "investment": {
                "preRetirementAnnualReturn": 0.057,
                "retirementAnnualReturn": 0.034,
                "annualInvestmentFeeRate": 0.006,
                "annualVolatility": 0.12,
                "inflationRate": 0.02,
                "monthlyContribution": 3000.0,
                "contributionGrowthRate": 0.02,
                "glidePath": null
            },
            "withdrawal": {
                "safeWithdrawalRate": 0.04,
                "strategy": "guardrails",
                "guardrails": { "ceilingRate": 0.06 }
            },
            "tax": null,
            "currency": "CAD"
        }"#;

        let plan: RetirementPlan = serde_json::from_str(raw).expect("old JSON should parse");
        let serialized = serde_json::to_string(&plan).expect("plan should serialize");

        assert_eq!(plan.currency, "CAD");
        assert!(!serialized.contains("withdrawal"));
        assert!(!serialized.contains("safeWithdrawalRate"));
    }

    #[test]
    fn a_fund_saved_without_a_payout_mode_is_an_annuity() {
        let raw = r#"{
            "id": "dc",
            "label": "RRSP",
            "streamType": "dc",
            "startAge": 65,
            "adjustForInflation": false,
            "annualGrowthRate": null,
            "monthlyAmount": null,
            "linkedAccountId": null,
            "currentValue": 100000.0,
            "monthlyContribution": 500.0,
            "accumulationReturn": 0.04
        }"#;

        let stream: RetirementIncomeStream =
            serde_json::from_str(raw).expect("a plan saved before drawdown existed should parse");

        assert_eq!(stream.payout_mode, None);
        assert_eq!(stream.post_payout_return, None);
        assert_eq!(stream.payout_mode.unwrap_or_default(), PayoutMode::Annuity);
        assert!(
            !stream.is_drawdown(),
            "an absent payout mode must not turn a shipped plan into a drawdown"
        );
    }

    #[test]
    fn payout_mode_round_trips_through_json() {
        let raw = r#"{
            "id": "dc",
            "label": "RRSP",
            "streamType": "dc",
            "startAge": 65,
            "adjustForInflation": false,
            "monthlyAmount": null,
            "currentValue": 100000.0,
            "monthlyContribution": null,
            "accumulationReturn": 0.04,
            "payoutMode": "drawdown",
            "postPayoutReturn": 0.03
        }"#;

        let stream: RetirementIncomeStream = serde_json::from_str(raw).expect("should parse");

        assert_eq!(stream.payout_mode, Some(PayoutMode::Drawdown));
        assert_eq!(stream.post_payout_return, Some(0.03));
        assert!(stream.is_drawdown());

        let serialized = serde_json::to_string(&stream).expect("should serialize");
        assert!(serialized.contains("\"payoutMode\":\"drawdown\""));
    }

    #[test]
    fn a_defined_benefit_stream_is_never_a_drawdown() {
        let stream = RetirementIncomeStream {
            applies_while_saving: None,
            id: "db".into(),
            label: "State pension".into(),
            stream_type: StreamKind::DefinedBenefit,
            start_age: 67,
            end_age: None,
            adjust_for_inflation: true,
            annual_growth_rate: None,
            monthly_amount: Some(1_200.0),
            linked_account_id: None,
            current_value: None,
            monthly_contribution: None,
            accumulation_return: None,
            payout_rate: None,
            payout_mode: Some(PayoutMode::Drawdown),
            post_payout_return: None,
        };

        assert!(
            !stream.is_drawdown(),
            "a defined-benefit stream has no balance to draw against"
        );
    }

    #[test]
    fn age_normalization_only_updates_current_age() {
        let today = AS_OF;
        let birth_year_month = format!("{}-{:02}", today.year() - 40, today.month());
        let raw = format!(
            r#"{{
                "personal": {{
                    "birthYearMonth": "{birth_year_month}",
                    "currentAge": 1,
                    "targetRetirementAge": 55,
                    "planningHorizonAge": 90
                }},
                "expenses": {{ "items": [{{ "id": "living", "label": "Living", "monthlyAmount": 6000.0 }}] }},
                "incomeStreams": [],
                "investment": {{
                    "preRetirementAnnualReturn": 0.057,
                    "retirementAnnualReturn": 0.034,
                    "annualInvestmentFeeRate": 0.006,
                    "annualVolatility": 0.12,
                    "inflationRate": 0.02,
                    "monthlyContribution": 3000.0,
                    "contributionGrowthRate": 0.02,
                    "glidePath": null
                }},
                "tax": null,
                "currency": "CAD"
            }}"#
        );
        let mut plan: RetirementPlan = serde_json::from_str(&raw).expect("plan should parse");
        let mut expected = serde_json::to_value(&plan).expect("plan should serialize");
        expected["personal"]["currentAge"] = serde_json::Value::from(40);

        normalize_retirement_plan_ages(&mut plan, AS_OF);
        let prior_day = AS_OF.pred_opt().unwrap();
        let mut prior_plan = plan.clone();
        normalize_retirement_plan_ages(&mut prior_plan, prior_day);
        assert_eq!(
            prior_plan.personal.current_age + 1,
            plan.personal.current_age
        );

        let actual = serde_json::to_value(&plan).expect("plan should serialize");
        assert_eq!(actual, expected);

        // A target age that is due or past means retiring now, not another working year.
        for target in [40, 37] {
            plan.personal.target_retirement_age = target;
            normalize_retirement_plan_ages(&mut plan, AS_OF);
            assert_eq!(plan.personal.target_retirement_age, 40);
            assert_eq!(plan.personal.planning_horizon_age, 90);
        }

        plan.personal.planning_horizon_age = 40;
        normalize_retirement_plan_ages(&mut plan, AS_OF);
        assert_eq!(plan.personal.planning_horizon_age, 41);
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ExpenseBudget {
    #[serde(default)]
    pub items: Vec<ExpenseBucket>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ExpenseBucket {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    pub monthly_amount: f64,
    pub inflation_rate: Option<f64>,
    pub start_age: Option<u32>,
    pub end_age: Option<u32>,
    pub essential: Option<bool>,
    /// Set once the user has confirmed that a one-time amount is paid at its own age,
    /// retired or not. Absent on plans saved before this existed, and absent or false
    /// means what it always did: the amount counts in retirement only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub applies_while_saving: Option<bool>,
}

impl ExpenseBucket {
    /// Paid in a single year: a one-time amount, not part of the recurring budget.
    pub fn is_single_year(&self) -> bool {
        matches!((self.start_age, self.end_age), (Some(start), Some(end)) if end == start + 1)
    }

    /// A one-time bill the user has confirmed is paid at its own age, retired or not.
    pub fn settles_while_saving(&self) -> bool {
        self.applies_while_saving == Some(true) && self.is_single_year()
    }
}

impl ExpenseBudget {
    /// Scales the spending that repeats. A one-time bill stays the amount entered.
    pub fn scale_recurring(&mut self, factor: f64) {
        for item in self.items.iter_mut().filter(|item| !item.is_single_year()) {
            item.monthly_amount *= factor;
        }
    }

    pub fn all_buckets(&self) -> Vec<(&ExpenseBucket, bool)> {
        self.items
            .iter()
            .map(|bucket| (bucket, bucket.essential.unwrap_or(true)))
            .collect()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct RetirementIncomeStream {
    pub id: String,
    pub label: String,
    pub stream_type: StreamKind,
    pub start_age: u32,
    /// The first age ordinary income no longer pays. Absent means it pays through
    /// the plan's last age. A fund stops by its own payout rules instead.
    pub end_age: Option<u32>,
    pub adjust_for_inflation: bool,
    pub annual_growth_rate: Option<f64>,
    /// Net monthly payout in today's money. Tax on portfolio withdrawals is modeled separately.
    pub monthly_amount: Option<f64>,
    pub linked_account_id: Option<String>,
    pub current_value: Option<f64>,
    pub monthly_contribution: Option<f64>,
    pub accumulation_return: Option<f64>,
    /// Annual draw rate applied to the projected fund balance once payouts start.
    /// Falls back to `DEFAULT_DC_PAYOUT_ESTIMATE_RATE` when unset.
    pub payout_rate: Option<f64>,
    /// What happens to the fund at `start_age`. Absent means `Annuity`, so plans
    /// saved before this field existed keep projecting exactly as they did.
    pub payout_mode: Option<PayoutMode>,
    /// Annual return the balance still invested earns during a `Drawdown` payout
    /// phase. Falls back to the plan's retirement return.
    pub post_payout_return: Option<f64>,
    /// Set once the user has confirmed that a one-time receipt is paid at its own age,
    /// retired or not. Absent or false means retirement only, as before. Never set on
    /// a fund or on income that repeats.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub applies_while_saving: Option<bool>,
}

impl RetirementIncomeStream {
    /// Whether the stream pays at `age`.
    pub fn pays_at(&self, age: u32) -> bool {
        age >= self.start_age
            && (self.stream_type == StreamKind::DefinedContribution
                || self.end_age.is_none_or(|end| age < end))
    }

    /// Paid in a single year: a one-time receipt, not part of the recurring income.
    pub fn is_single_year(&self) -> bool {
        self.stream_type != StreamKind::DefinedContribution
            && self.end_age == Some(self.start_age + 1)
    }

    /// A one-time receipt the user has confirmed is paid at its own age, retired or not.
    pub fn settles_while_saving(&self) -> bool {
        self.applies_while_saving == Some(true) && self.is_single_year()
    }

    /// A fund that keeps its balance through the payout phase, and can therefore
    /// run out. Only a defined-contribution stream has a balance to draw against.
    pub fn is_drawdown(&self) -> bool {
        self.stream_type == StreamKind::DefinedContribution
            && self.payout_mode.unwrap_or_default() == PayoutMode::Drawdown
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub enum StreamKind {
    #[serde(rename = "db")]
    DefinedBenefit,
    #[serde(rename = "dc")]
    DefinedContribution,
}

/// What a defined-contribution fund does with its balance at `start_age`.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
pub enum PayoutMode {
    /// The pot buys an income. It leaves the projection at `start_age` and the
    /// income runs to the horizon, funded by capital consumption and mortality
    /// credits rather than by the fund's own return.
    #[default]
    #[serde(rename = "annuity")]
    Annuity,
    /// The pot stays invested and is drawn against. The income stops when the
    /// balance is gone.
    #[serde(rename = "drawdown")]
    Drawdown,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct InvestmentAssumptions {
    #[serde(
        alias = "expectedAnnualReturn",
        default = "default_pre_retirement_annual_return"
    )]
    pub pre_retirement_annual_return: f64,
    #[serde(default = "default_retirement_annual_return")]
    pub retirement_annual_return: f64,
    #[serde(default = "default_annual_investment_fee_rate")]
    pub annual_investment_fee_rate: f64,
    #[serde(alias = "expectedReturnStdDev", default = "default_annual_volatility")]
    pub annual_volatility: f64,
    pub inflation_rate: f64,
    pub monthly_contribution: f64,
    pub contribution_growth_rate: f64,
    pub glide_path: Option<GlidepathSettings>,
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
pub enum RetirementTimingMode {
    #[default]
    #[serde(rename = "fire")]
    Fire,
    #[serde(rename = "traditional")]
    Traditional,
}

impl RetirementTimingMode {
    #[allow(clippy::should_implement_trait)]
    pub fn from_str(value: &str) -> Self {
        match value {
            "traditional" => Self::Traditional,
            _ => Self::Fire,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Fire => "fire",
            Self::Traditional => "traditional",
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub enum RetirementStartReason {
    #[serde(rename = "funded")]
    Funded,
    #[serde(rename = "target_age_forced")]
    TargetAgeForced,
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct TaxBucketBalances {
    pub taxable: f64,
    pub tax_deferred: f64,
    pub tax_free: f64,
}

impl TaxBucketBalances {
    pub fn total(&self) -> f64 {
        self.taxable + self.tax_deferred + self.tax_free
    }

    pub fn scale_to_total(&self, total: f64) -> Self {
        let source_total = self.total();
        if total <= 0.0 {
            return Self::default();
        }
        if source_total <= 0.0 {
            return Self {
                taxable: total,
                tax_deferred: 0.0,
                tax_free: 0.0,
            };
        }
        let scale = total / source_total;
        Self {
            taxable: self.taxable * scale,
            tax_deferred: self.tax_deferred * scale,
            tax_free: self.tax_free * scale,
        }
    }
}

/// Simple effective-tax model with optional bucket balances for retirement-only
/// withdrawal ordering. Missing balances fall back to "all taxable".
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct TaxProfile {
    /// Effective rate applied to taxable-account withdrawals (0.0–1.0).
    pub taxable_withdrawal_rate: f64,
    /// Effective rate applied to tax-deferred-account withdrawals (0.0–1.0).
    pub tax_deferred_withdrawal_rate: f64,
    /// Effective rate applied to tax-free-account withdrawals (typically 0.0).
    pub tax_free_withdrawal_rate: f64,
    /// Penalty rate on withdrawals before `early_withdrawal_penalty_age`.
    pub early_withdrawal_penalty_rate: Option<f64>,
    /// Age at which early-withdrawal penalty no longer applies.
    pub early_withdrawal_penalty_age: Option<u32>,
    /// Country code for future locale-specific presets.
    pub country_code: Option<String>,
    /// Retirement-only spendable balances by tax bucket.
    /// Until contribution routing exists, these balances also define the tax-bucket mix for
    /// future contributions.
    #[serde(default)]
    pub withdrawal_buckets: TaxBucketBalances,
}
