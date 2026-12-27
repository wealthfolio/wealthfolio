//! One year of a retirement plan.
//!
//! The projection, the search for the capital a retirement needs, each simulated path
//! and each crash scenario all walk a plan a year at a time. They differ in when they
//! decide to retire and in where a year's return comes from. What a year then does to
//! the money is the same for all of them, and is here.

use std::collections::HashMap;

use super::dto::unpaid_spending;
use super::engine::{
    compound, drawdown_income_at_age, drawdown_ledger_entering_retirement,
    end_of_year_value_of_monthly_contributions, one_time_income_at_age, open_due_drawdown_funds,
    plan_accumulation_return, plan_income_at_age_with_drawdown, plan_retirement_return,
    return_for_fraction, row_expenses, saving_year_bills, saving_year_receipts, DrawdownLedger,
};
use super::model::{PlanCalendar, RetirementPlan, TaxBucketBalances};
use super::withdrawal::{
    add_contribution, apply_growth, apply_planned_spending_withdrawal, initial_withdrawal_buckets,
};

/// What a year is given from outside.
#[derive(Debug, Clone, Copy)]
pub(crate) struct YearDraw {
    /// A whole year's return. A row that covers part of a year earns that part of it.
    pub annual_return: f64,
    /// An event, such as a crash: a year that covers only part of one still takes the
    /// return whole.
    pub taken_whole: bool,
    /// Inflation compounded from today to the start of this year, on a sampled path.
    /// `None` uses the plan's own rates.
    pub cumulative_inflation: Option<f64>,
}

impl YearDraw {
    /// What a year covering `year_fraction` of one earns.
    fn row_return(&self, year_fraction: f64) -> f64 {
        if self.taken_whole {
            self.annual_return
        } else {
            return_for_fraction(self.annual_return, year_fraction)
        }
    }
}

/// What one year did to the money.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct YearRow {
    /// Paid in during a saving year, before any return on it.
    pub deposits: f64,
    /// A retirement year's planned spending. In a saving year, the confirmed one-time
    /// bills dated that year.
    pub planned_spending: f64,
    /// A retirement year's income. In a saving year, what the funds already paying
    /// paid out, which nothing spends.
    pub income: f64,
    /// A saving year's confirmed one-time receipts, which pay that year's bills first.
    pub receipts: f64,
    /// One-time income the year's spending left, kept in the portfolio.
    pub one_time_income_kept: f64,
    /// Spending the portfolio paid, after tax.
    pub paid_from_portfolio: f64,
    pub gross_withdrawal: f64,
    pub taxes: f64,
    /// Spending that neither income nor the portfolio paid, unrounded.
    /// `is_material_shortfall` says whether it counts.
    pub unpaid: f64,
    /// The portfolio after the year.
    pub close: f64,
}

/// A plan's money as one path carries it from year to year: the portfolio by tax bucket
/// and the funds being drawn down.
///
/// Between two years it is an opening: the balances a year starts with, before funds
/// due that year are handed over and before any return, deposit or bill. A copy of an
/// opening is another future from the same point.
///
/// Each year is a calendar year at the age turned in it. The first can be what is left
/// of the current one: it then earns, saves, spends and is paid only that part of a
/// year. A one-time amount is paid whole in the year it is dated.
#[derive(Clone)]
pub(crate) struct Timeline<'a> {
    plan: &'a RetirementPlan,
    calendar: PlanCalendar,
    age: u32,
    retired_at: Option<u32>,
    buckets: TaxBucketBalances,
    funds: DrawdownLedger,
    accumulation_return: f64,
    post_payout_return: f64,
    contribution_growth: f64,
}

impl<'a> Timeline<'a> {
    /// Today's balance, with every year of the plan still to come.
    pub(crate) fn from_today(plan: &'a RetirementPlan, portfolio: f64) -> Self {
        Self::starting(
            plan,
            plan.calendar().first_age,
            None,
            portfolio,
            DrawdownLedger::default(),
        )
    }

    /// A retirement that begins at `retirement_age` with `capital`, to ask how such a
    /// retirement would go. A fund that started paying earlier arrives part-drawn.
    pub(crate) fn from_hypothetical_capital(
        plan: &'a RetirementPlan,
        retirement_age: u32,
        capital: f64,
        payouts: &HashMap<String, f64>,
    ) -> Self {
        let funds = drawdown_ledger_entering_retirement(
            &plan.income_streams,
            payouts,
            plan.calendar(),
            retirement_age,
            plan_accumulation_return(plan),
            plan.investment.inflation_rate,
            plan_retirement_return(plan),
        );
        Self::starting(plan, retirement_age, Some(retirement_age), capital, funds)
    }

    fn starting(
        plan: &'a RetirementPlan,
        age: u32,
        retired_at: Option<u32>,
        portfolio: f64,
        funds: DrawdownLedger,
    ) -> Self {
        Self {
            plan,
            calendar: plan.calendar(),
            age,
            retired_at,
            buckets: initial_withdrawal_buckets(&plan.tax, portfolio),
            funds,
            accumulation_return: plan_accumulation_return(plan),
            post_payout_return: plan_retirement_return(plan),
            contribution_growth: plan
                .personal
                .salary_growth_rate
                .unwrap_or(plan.investment.contribution_growth_rate),
        }
    }

    /// The age of the year about to be settled.
    pub(crate) fn age(&self) -> u32 {
        self.age
    }

    /// Years from today to the start of the year about to be settled.
    pub(crate) fn years_from_now(&self) -> f64 {
        self.calendar.years_until(self.age)
    }

    /// How many years have been settled since today's: the year's place in the plan.
    pub(crate) fn year_index(&self) -> u32 {
        self.age.saturating_sub(self.calendar.first_age)
    }

    /// The share of a year the one about to be settled covers: 1, or less for what is
    /// left of the current year.
    pub(crate) fn year_fraction(&self) -> f64 {
        self.calendar.year_fraction(self.age)
    }

    pub(crate) fn retired_at(&self) -> Option<u32> {
        self.retired_at
    }

    /// The portfolio as the year opens.
    pub(crate) fn total(&self) -> f64 {
        self.buckets.total()
    }

    /// The return a fund in drawdown earns on what it has left, unless it sets its own.
    pub(crate) fn post_payout_return(&self) -> f64 {
        self.post_payout_return
    }

    pub(crate) fn funds(&self) -> &DrawdownLedger {
        &self.funds
    }

    /// Retirement begins with the year about to be settled. The caller decides when.
    /// The balances and the funds carry over as they are.
    pub(crate) fn retire(&mut self) {
        self.retired_at = Some(self.age);
    }

    /// This opening holding `total` instead, in the same proportions, to ask what it
    /// would need. With nothing in it there are no proportions to keep, so the plan's
    /// mix stands in.
    pub(crate) fn with_total(&self, total: f64) -> Self {
        let buckets = if self.buckets.total() > 0.0 {
            self.buckets.scale_to_total(total)
        } else {
            initial_withdrawal_buckets(&self.plan.tax, total)
        };
        Self {
            buckets,
            ..self.clone()
        }
    }

    /// Hand over every fund whose payouts are due by this year, at the balance saving
    /// left it. Called once a year, before `step`: a fund can start paying years
    /// before retirement, and what it holds here is its balance before this year's
    /// payment. Returns whether a fund was handed over this year.
    pub(crate) fn open_due_funds(&mut self) -> bool {
        open_due_drawdown_funds(
            &mut self.funds,
            &self.plan.income_streams,
            self.age,
            self.calendar,
            // Contributions stop at the earlier of the fund's start and retirement.
            self.retired_at.unwrap_or(self.age),
            self.accumulation_return,
        )
    }

    /// Settle this year and move to the next.
    ///
    /// `payouts` is what each fund pays, as resolved for the retirement age. A saving
    /// year before any fund is due has none to give.
    // Inlined into each calculation, as the loops it replaced were written out in
    // each. Sizing and the projection sample no inflation, and the compiler drops the
    // branches a caller never takes. Without it a target search measured 10% slower.
    #[inline(always)]
    pub(crate) fn step(
        &mut self,
        draw: YearDraw,
        payouts: Option<&HashMap<String, f64>>,
    ) -> YearRow {
        let row = if self.retired_at.is_some() {
            self.retirement_year(
                draw,
                payouts.expect("payouts are resolved when retirement starts"),
            )
        } else {
            self.saving_year(draw, payouts)
        };
        // Wrapping, as the loops this replaced never counted past their last age:
        // after the highest possible age there is no next year to read this for.
        self.age = self.age.wrapping_add(1);
        row
    }

    #[inline(always)]
    fn saving_year(&mut self, draw: YearDraw, payouts: Option<&HashMap<String, f64>>) -> YearRow {
        let plan = self.plan;
        // No modelled spending uses this income yet, but a fund paying since 65 still
        // has to be smaller, and its payout indexed, when retirement begins at 70.
        let income = match payouts {
            Some(payouts) => drawdown_income_at_age(
                &plan.income_streams,
                payouts,
                &mut self.funds,
                self.age,
                self.calendar,
                plan.investment.inflation_rate,
                draw.cumulative_inflation,
                self.post_payout_return,
            ),
            None => 0.0,
        };
        let year_fraction = self.year_fraction();
        let years_from_now = self.years_from_now();
        let monthly_contribution = plan.investment.monthly_contribution
            * compound(self.contribution_growth, years_from_now);
        let contribution_end_value = end_of_year_value_of_monthly_contributions(
            monthly_contribution,
            draw.annual_return,
            year_fraction,
        );
        let grown_buckets = apply_growth(self.buckets, draw.row_return(year_fraction));
        self.buckets = add_contribution(grown_buckets, contribution_end_value, &plan.tax);

        // A confirmed one-time amount is paid at its own age, here as in retirement.
        // The year's receipts pay its bills first. What is left of the receipts is
        // kept as taxable money, after the year's growth. What is left of the bills
        // is withdrawn in the usual order, with its tax.
        let inflation = plan.investment.inflation_rate;
        let bills = saving_year_bills(
            &plan.expenses,
            self.age,
            years_from_now,
            inflation,
            draw.cumulative_inflation,
        );
        let receipts = saving_year_receipts(
            &plan.income_streams,
            self.age,
            years_from_now,
            inflation,
            draw.cumulative_inflation,
        );
        let mut row = YearRow {
            deposits: monthly_contribution * 12.0 * year_fraction,
            planned_spending: 0.0,
            income,
            receipts: 0.0,
            one_time_income_kept: 0.0,
            paid_from_portfolio: 0.0,
            gross_withdrawal: 0.0,
            taxes: 0.0,
            unpaid: 0.0,
            close: self.buckets.total(),
        };
        if bills > 0.0 || receipts > 0.0 {
            let outcome = apply_planned_spending_withdrawal(
                &self.buckets,
                bills,
                receipts,
                receipts,
                &plan.tax,
                self.age,
            );
            self.buckets = outcome.remaining_buckets;
            // No bill is a plain zero, never the negative zero an empty sum gives.
            row.planned_spending = if bills > 0.0 { bills } else { 0.0 };
            row.receipts = receipts;
            row.one_time_income_kept = outcome.one_time_income_kept;
            row.paid_from_portfolio = outcome.spending_funded;
            row.gross_withdrawal = outcome.gross_withdrawal;
            row.taxes = outcome.tax_amount;
            row.unpaid = unpaid_spending(bills, receipts, outcome.spending_funded);
            row.close = self.buckets.total();
        }
        row
    }

    #[inline(always)]
    fn retirement_year(&mut self, draw: YearDraw, payouts: &HashMap<String, f64>) -> YearRow {
        let plan = self.plan;
        let inflation = plan.investment.inflation_rate;
        let year_fraction = self.year_fraction();
        let years_from_now = self.years_from_now();
        let planned_spending = row_expenses(
            &plan.expenses,
            self.age,
            years_from_now,
            inflation,
            draw.cumulative_inflation,
            year_fraction,
        );
        let income = plan_income_at_age_with_drawdown(
            &plan.income_streams,
            payouts,
            &mut self.funds,
            self.age,
            self.calendar,
            inflation,
            draw.cumulative_inflation,
            self.post_payout_return,
        );
        let one_time_income = one_time_income_at_age(
            &plan.income_streams,
            payouts,
            self.age,
            years_from_now,
            inflation,
            draw.cumulative_inflation,
        );
        let grown_buckets = apply_growth(self.buckets, draw.row_return(year_fraction));
        let outcome = apply_planned_spending_withdrawal(
            &grown_buckets,
            planned_spending,
            income,
            one_time_income,
            &plan.tax,
            self.age,
        );
        self.buckets = outcome.remaining_buckets;
        YearRow {
            deposits: 0.0,
            planned_spending,
            income,
            receipts: 0.0,
            one_time_income_kept: outcome.one_time_income_kept,
            paid_from_portfolio: outcome.spending_funded,
            gross_withdrawal: outcome.gross_withdrawal,
            taxes: outcome.tax_amount,
            unpaid: unpaid_spending(planned_spending, income, outcome.spending_funded),
            close: self.buckets.total(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::planning::retirement::engine::{
        opening_funds_retirement, required_capital_at_opening,
    };
    use crate::planning::retirement::*;

    const STEADY: YearDraw = YearDraw {
        annual_return: 0.0,
        cumulative_inflation: None,
        taken_whole: false,
    };

    /// 12,000 a year of spending from `retirement_age`, and nothing else: no growth,
    /// inflation, fees, taxes or saving.
    fn plan(current_age: u32, retirement_age: u32, last_age: u32) -> RetirementPlan {
        RetirementPlan {
            version: None,
            personal: PersonalProfile {
                birth_year_month: None,
                current_age,
                target_retirement_age: retirement_age,
                planning_horizon_age: last_age,
                current_annual_salary: None,
                salary_growth_rate: None,
                calendar: None,
            },
            expenses: ExpenseBudget {
                items: vec![ExpenseBucket {
                    applies_while_saving: None,
                    id: None,
                    label: None,
                    monthly_amount: 1_000.0,
                    inflation_rate: None,
                    start_age: None,
                    end_age: None,
                    essential: None,
                }],
            },
            income_streams: vec![],
            investment: InvestmentAssumptions {
                pre_retirement_annual_return: 0.0,
                retirement_annual_return: 0.0,
                annual_investment_fee_rate: 0.0,
                annual_volatility: 0.0,
                inflation_rate: 0.0,
                monthly_contribution: 0.0,
                contribution_growth_rate: 0.0,
                glide_path: None,
            },
            tax: None,
            currency: "USD".to_string(),
        }
    }

    fn stream(json: serde_json::Value) -> RetirementIncomeStream {
        serde_json::from_value(json).unwrap()
    }

    fn mix(taxable: f64, deferred: f64, deferred_rate: f64) -> Option<TaxProfile> {
        Some(TaxProfile {
            taxable_withdrawal_rate: 0.0,
            tax_deferred_withdrawal_rate: deferred_rate,
            tax_free_withdrawal_rate: 0.0,
            early_withdrawal_penalty_rate: None,
            early_withdrawal_penalty_age: None,
            country_code: None,
            withdrawal_buckets: TaxBucketBalances {
                taxable,
                tax_deferred: deferred,
                tax_free: 0.0,
            },
        })
    }

    fn no_payouts() -> HashMap<String, f64> {
        HashMap::new()
    }

    fn assert_money(actual: f64, expected: f64, what: &str) {
        assert!(
            (actual - expected).abs() < 0.005,
            "{what}: expected {expected}, got {actual}"
        );
    }

    #[test]
    fn a_saving_year_grows_the_balance_then_adds_the_deposits() {
        let mut p = plan(40, 65, 90);
        p.investment.monthly_contribution = 100.0;
        p.investment.contribution_growth_rate = 0.02;
        let mut timeline = Timeline::from_today(&p, 10_000.0);

        // 10,000 and twelve deposits of 100.
        let row = timeline.step(STEADY, None);
        assert_eq!(row.deposits, 1_200.0);
        assert_eq!(row.close, 11_200.0);
        assert_eq!(
            (row.planned_spending, row.income, row.unpaid),
            (0.0, 0.0, 0.0)
        );
        assert_eq!((timeline.age(), timeline.years_from_now()), (41, 1.0));
        assert_eq!(timeline.total(), 11_200.0);

        // The next year's deposits are 2% larger: 1,224. At 10% the balance grows to
        // 12,320, and deposits made through the year earn part of it:
        // 102 x 0.10 / (1.10^(1/12) - 1) = 1,279.13.
        let row = timeline.step(
            YearDraw {
                annual_return: 0.10,
                cumulative_inflation: None,
                taken_whole: false,
            },
            None,
        );
        assert_money(row.deposits, 1_224.0, "deposits");
        assert_money(row.close, 12_320.0 + 1_279.13, "close");
    }

    #[test]
    fn deposits_follow_the_plans_tax_mix() {
        let mut p = plan(40, 65, 90);
        p.investment.monthly_contribution = 100.0;
        p.tax = mix(75_000.0, 25_000.0, 0.4);
        let mut timeline = Timeline::from_today(&p, 10_000.0);
        assert_eq!(timeline.buckets.taxable, 7_500.0);

        timeline.step(STEADY, None);
        // 1,200 of deposits, three quarters of it taxable.
        assert_eq!(timeline.buckets.taxable, 8_400.0);
        assert_eq!(timeline.buckets.tax_deferred, 2_800.0);
    }

    #[test]
    fn a_retirement_year_pays_spending_from_income_then_the_portfolio() {
        let mut p = plan(65, 65, 90);
        p.income_streams = vec![stream(serde_json::json!({
            "id": "pension", "label": "Pension", "streamType": "db", "startAge": 65,
            "adjustForInflation": false, "monthlyAmount": 400.0
        }))];
        let payouts = no_payouts();
        let mut timeline = Timeline::from_hypothetical_capital(&p, 65, 50_000.0, &payouts);
        assert_eq!(timeline.retired_at(), Some(65));

        // 12,000 of spending less 4,800 of pension leaves 7,200 for the portfolio.
        let row = timeline.step(STEADY, Some(&payouts));
        assert_eq!(row.planned_spending, 12_000.0);
        assert_eq!(row.income, 4_800.0);
        assert_eq!(row.paid_from_portfolio, 7_200.0);
        assert_eq!((row.gross_withdrawal, row.taxes), (7_200.0, 0.0));
        assert_eq!(row.unpaid, 0.0);
        assert_eq!(row.close, 42_800.0);
        assert_eq!(timeline.age(), 66);

        // The balance grows before the year's spending comes out: 42,800 at 5% is
        // 44,940, less 7,200.
        let row = timeline.step(
            YearDraw {
                annual_return: 0.05,
                cumulative_inflation: None,
                taken_whole: false,
            },
            Some(&payouts),
        );
        assert_money(row.close, 37_740.0, "close");
    }

    #[test]
    fn a_year_the_money_cannot_pay_reports_what_is_missing() {
        let p = plan(65, 65, 90);
        let payouts = no_payouts();
        let mut timeline = Timeline::from_hypothetical_capital(&p, 65, 5_000.0, &payouts);

        let row = timeline.step(STEADY, Some(&payouts));
        assert_eq!(row.paid_from_portfolio, 5_000.0);
        assert_eq!(row.unpaid, 7_000.0);
        assert_eq!(row.close, 0.0);
    }

    #[test]
    fn a_withdrawal_pays_its_tax_out_of_the_bucket_it_comes_from() {
        let mut p = plan(65, 65, 90);
        p.tax = mix(0.0, 40_000.0, 0.4);
        let payouts = no_payouts();
        let mut timeline = Timeline::from_hypothetical_capital(&p, 65, 40_000.0, &payouts);

        // 60 cents of each deferred dollar is spendable: 12,000 takes 20,000.
        let row = timeline.step(STEADY, Some(&payouts));
        assert_money(row.gross_withdrawal, 20_000.0, "gross");
        assert_money(row.taxes, 8_000.0, "tax");
        assert_money(row.paid_from_portfolio, 12_000.0, "paid");
        assert_money(row.close, 20_000.0, "close");
    }

    #[test]
    fn one_time_income_left_over_stays_in_the_portfolio() {
        let mut p = plan(65, 65, 90);
        p.income_streams = vec![stream(serde_json::json!({
            "id": "sale", "label": "Sale", "streamType": "db", "startAge": 65, "endAge": 66,
            "adjustForInflation": false, "monthlyAmount": 2_500.0
        }))];
        let payouts = no_payouts();
        let mut timeline = Timeline::from_hypothetical_capital(&p, 65, 10_000.0, &payouts);

        // 30,000 arrives once. 12,000 of it pays the year, 18,000 is kept.
        let row = timeline.step(STEADY, Some(&payouts));
        assert_eq!(row.income, 30_000.0);
        assert_eq!(row.one_time_income_kept, 18_000.0);
        assert_eq!(row.paid_from_portfolio, 0.0);
        assert_eq!(row.close, 28_000.0);
    }

    #[test]
    fn a_sampled_path_prices_spending_at_its_own_inflation() {
        let mut p = plan(65, 65, 90);
        p.expenses.items.push(ExpenseBucket {
            monthly_amount: 100.0,
            inflation_rate: Some(0.0),
            ..p.expenses.items[0].clone()
        });
        let payouts = no_payouts();
        let mut timeline = Timeline::from_hypothetical_capital(&p, 65, 100_000.0, &payouts);

        // Prices are up by half on this path. 12,000 becomes 18,000; the item with a
        // rate of its own stays 1,200.
        let row = timeline.step(
            YearDraw {
                annual_return: 0.0,
                cumulative_inflation: Some(1.5),
                taken_whole: false,
            },
            Some(&payouts),
        );
        assert_eq!(row.planned_spending, 19_200.0);
        assert_eq!(row.close, 80_800.0);
    }

    #[test]
    fn an_annuity_counts_price_rises_from_its_first_payment() {
        // 500 a month from a fund already paying, a year before retirement.
        let mut p = plan(65, 66, 90);
        p.income_streams = vec![stream(serde_json::json!({
            "id": "annuity", "label": "Annuity", "streamType": "dc", "startAge": 65,
            "adjustForInflation": true, "monthlyAmount": 500.0, "payoutMode": "annuity"
        }))];
        let payouts = payouts_at(&p, 66);
        assert_eq!(payouts["annuity"], 500.0);
        let mut timeline = Timeline::from_today(&p, 100_000.0);

        // Prices have doubled by the saving year. It pays towards no spending, but it
        // is where the annuity starts counting.
        let saving = timeline.step(
            YearDraw {
                annual_return: 0.0,
                cumulative_inflation: Some(2.0),
                taken_whole: false,
            },
            Some(&payouts),
        );
        assert_eq!(saving.income, 0.0);

        // A quarter more by the first retirement year: 6,000 becomes 7,500, not the
        // 6,000 of an annuity that only started counting now.
        timeline.retire();
        let retired = timeline.step(
            YearDraw {
                annual_return: 0.0,
                cumulative_inflation: Some(2.5),
                taken_whole: false,
            },
            Some(&payouts),
        );
        assert_eq!(retired.income, 7_500.0);
    }

    #[test]
    fn the_highest_age_can_be_the_last_year() {
        let p = plan(u32::MAX - 1, u32::MAX, u32::MAX);
        let payouts = no_payouts();
        let mut timeline = Timeline::from_hypothetical_capital(&p, u32::MAX, 12_000.0, &payouts);
        assert_eq!(timeline.step(STEADY, Some(&payouts)).close, 0.0);
        assert!(compute_required_capital(&p, u32::MAX).is_some());
    }

    #[test]
    fn retiring_carries_the_balances_as_they_are() {
        let mut p = plan(64, 65, 90);
        p.tax = mix(75_000.0, 25_000.0, 0.4);
        let mut timeline = Timeline::from_today(&p, 40_000.0);
        timeline.step(STEADY, None);
        assert_eq!(timeline.retired_at(), None);
        // Not the plan's three to one.
        timeline.buckets.taxable = 40_000.0;
        timeline.buckets.tax_deferred = 0.0;

        timeline.retire();
        assert_eq!(timeline.retired_at(), Some(65));
        assert_eq!(timeline.buckets.taxable, 40_000.0);
        assert_eq!(timeline.buckets.tax_deferred, 0.0);
    }

    #[test]
    fn another_total_keeps_an_openings_proportions() {
        let mut p = plan(65, 65, 90);
        p.tax = mix(75_000.0, 25_000.0, 0.4);
        let mut opening = Timeline::from_today(&p, 40_000.0);
        opening.buckets.taxable = 10_000.0;
        opening.buckets.tax_deferred = 30_000.0;

        let doubled = opening.with_total(80_000.0);
        assert_eq!(doubled.buckets.taxable, 20_000.0);
        assert_eq!(doubled.buckets.tax_deferred, 60_000.0);
        assert_eq!((doubled.age(), doubled.retired_at()), (65, None));

        // With nothing in it there are no proportions, so the plan's mix stands in.
        let empty = Timeline::from_today(&p, 0.0);
        let filled = empty.with_total(40_000.0);
        assert_eq!(filled.buckets.taxable, 30_000.0);
        assert_eq!(filled.buckets.tax_deferred, 10_000.0);
    }

    /// One 12,000 bill at 65, with deferred money taxed at 40%.
    fn one_bill_plan() -> RetirementPlan {
        let mut p = plan(65, 65, 65);
        p.tax = mix(7_500.0, 7_500.0, 0.4);
        p
    }

    fn pays(p: &RetirementPlan, opening: &Timeline) -> bool {
        opening_funds_retirement(p, opening, &payouts_at(p, opening.age()), None)
    }

    #[test]
    fn an_opening_is_judged_on_the_buckets_it_holds() {
        let p = one_bill_plan();

        // Half taxable: 7,500, and 7,500 deferred that is 4,500 after tax.
        let halves = Timeline::from_today(&p, 15_000.0);
        assert!(pays(&p, &halves));
        assert_money(
            required_capital_at_opening(&p, &halves).unwrap(),
            15_000.0,
            "halves",
        );

        // The same 15,000, all deferred, is 9,000 after tax. It needs 20,000.
        let mut deferred = Timeline::from_today(&p, 15_000.0);
        deferred.buckets.taxable = 0.0;
        deferred.buckets.tax_deferred = 15_000.0;
        assert!(!pays(&p, &deferred));
        assert_money(
            required_capital_at_opening(&p, &deferred).unwrap(),
            20_000.0,
            "deferred",
        );
        // Asking leaves the opening alone, and retiring on it anyway is 3,000 short.
        assert_eq!(deferred.buckets.tax_deferred, 15_000.0);
        assert_eq!(deferred.retired_at(), None);
        deferred.retire();
        let row = deferred.step(STEADY, Some(&no_payouts()));
        assert_eq!(row.unpaid, 3_000.0);
    }

    #[test]
    fn past_the_last_age_there_is_nothing_left_to_pay() {
        // A plan whose only age is 70 is still projected through 71.
        let p = plan(70, 70, 70);
        let mut opening = Timeline::from_today(&p, 0.0);
        opening.step(STEADY, None);
        assert_eq!(opening.age(), 71);
        assert!(pays(&p, &opening));
        assert_eq!(required_capital_at_opening(&p, &opening), Some(0.0));
    }

    /// The amount an opening needs is the least that pays, and holding it is the same
    /// verdict as paying every year, however the money is spread.
    #[test]
    fn what_an_opening_needs_is_the_least_that_pays() {
        let mut p = plan(60, 60, 90);
        p.investment.retirement_annual_return = 0.03;
        p.tax = Some(TaxProfile {
            taxable_withdrawal_rate: 0.15,
            tax_free_withdrawal_rate: 0.0,
            early_withdrawal_penalty_rate: Some(0.1),
            early_withdrawal_penalty_age: Some(65),
            ..mix(50_000.0, 30_000.0, 0.3).unwrap()
        });

        let mut checked = 0;
        for (taxable, deferred, free) in [
            (1.0, 0.0, 0.0),
            (0.0, 1.0, 0.0),
            (0.0, 0.0, 1.0),
            (0.5, 0.3, 0.2),
            (0.07, 0.9, 0.03),
        ] {
            for held in [1_000.0, 150_000.0, 260_000.0, 400_000.0, 5_000_000.0] {
                let mut opening = Timeline::from_today(&p, held);
                opening.buckets = TaxBucketBalances {
                    taxable: held * taxable,
                    tax_deferred: held * deferred,
                    tax_free: held * free,
                };
                let needed = required_capital_at_opening(&p, &opening).unwrap();
                let case = format!("{taxable}/{deferred}/{free} holding {held}, needs {needed}");

                assert_eq!(opening.total() >= needed, pays(&p, &opening), "{case}");
                assert!(needed > 100_000.0 && needed < 1_000_000.0, "{case}");
                assert!(pays(&p, &opening.with_total(needed)), "{case}");
                assert!(!pays(&p, &opening.with_total(needed.next_down())), "{case}");
                checked += 1;
            }
        }
        assert_eq!(checked, 25);
    }

    /// Two years of 4,800, taxable and tax-free money taxed at 5%, and deferred money
    /// free of tax but charged 10% before 66. All taxable needs 4,800 / 0.95 twice.
    /// All deferred needs 4,800 / 0.9 and then 4,800. Half of each needs less than
    /// either: the taxable half pays most of the first year, the deferred half covers
    /// the rest of it at the penalty and all of the second year at none.
    #[test]
    fn a_mix_can_need_less_than_any_single_bucket() {
        let mut p = plan(65, 65, 66);
        p.expenses.items[0].monthly_amount = 400.0;
        p.tax = Some(TaxProfile {
            taxable_withdrawal_rate: 0.05,
            tax_free_withdrawal_rate: 0.05,
            early_withdrawal_penalty_rate: Some(0.1),
            early_withdrawal_penalty_age: Some(66),
            ..mix(1.0, 1.0, 0.0).unwrap()
        });
        let needs = |taxable: f64, deferred: f64, free: f64| {
            let mut opening = Timeline::from_today(&p, 10_000.0);
            opening.buckets = TaxBucketBalances {
                taxable: 10_000.0 * taxable,
                tax_deferred: 10_000.0 * deferred,
                tax_free: 10_000.0 * free,
            };
            required_capital_at_opening(&p, &opening).unwrap()
        };

        assert_money(needs(1.0, 0.0, 0.0), 10_105.26, "taxable");
        assert_money(needs(0.0, 0.0, 1.0), 10_105.26, "tax-free");
        assert_money(needs(0.0, 1.0, 0.0), 10_133.33, "deferred");
        assert_money(needs(0.5, 0.5, 0.0), 9_859.46, "half and half");
    }

    /// A 100,000 fund paying 12,000 a year from 65, in a plan that retires at 70.
    fn plan_with_early_fund() -> RetirementPlan {
        let mut p = plan(60, 70, 80);
        p.income_streams = vec![stream(serde_json::json!({
            "id": "fund", "label": "Fund", "streamType": "dc", "startAge": 65,
            "adjustForInflation": false, "currentValue": 100_000.0,
            "accumulationReturn": 0.0, "payoutRate": 0.12, "payoutMode": "drawdown",
            "postPayoutReturn": 0.0
        }))];
        p
    }

    fn payouts_at(p: &RetirementPlan, retirement_age: u32) -> HashMap<String, f64> {
        resolve_plan_dc_payouts(
            &p.income_streams,
            p.calendar(),
            retirement_age,
            plan_accumulation_return(p),
        )
    }

    #[test]
    fn a_fund_is_handed_over_once_and_drawn_from_its_own_start_age() {
        let p = plan_with_early_fund();
        let mut timeline = Timeline::from_today(&p, 500_000.0);
        let mut payouts = None;
        let mut handed_over = Vec::new();
        let mut before_the_draw = HashMap::new();
        let mut paid = HashMap::new();

        for age in 60..=80 {
            if age == 70 {
                timeline.retire();
                payouts = Some(payouts_at(&p, 70));
            }
            if timeline.open_due_funds() {
                handed_over.push(age);
                if timeline.retired_at().is_none() {
                    payouts = Some(payouts_at(&p, age));
                }
            }
            before_the_draw.insert(age, timeline.funds().balance("fund"));
            let row = timeline.step(STEADY, payouts.as_ref());
            // In retirement the fund's payment is the year's whole income.
            paid.insert(age, row.income);
        }

        assert_eq!(handed_over, vec![65]);
        assert_eq!(before_the_draw[&64], 0.0);
        assert_eq!(before_the_draw[&65], 100_000.0);
        // Five payments of 12,000 before retirement.
        assert_eq!(before_the_draw[&70], 40_000.0);
        assert_eq!(paid[&64], 0.0);
        assert_eq!(paid[&65], 12_000.0);
        assert_eq!(paid[&72], 12_000.0);
        // 100,000 less eight payments leaves 4,000 for the ninth, and none after.
        assert_eq!(before_the_draw[&73], 4_000.0);
        assert_eq!(paid[&73], 4_000.0);
        assert_eq!(before_the_draw[&74], 0.0);
        assert_eq!(paid[&74], 0.0);
        assert_eq!(timeline.funds().exhausted_ages().get("fund"), Some(&73));
    }

    #[test]
    fn a_trial_retirement_arrives_with_its_funds_already_drawn() {
        let p = plan_with_early_fund();
        let mut live = Timeline::from_today(&p, 500_000.0);
        let mut payouts = None;
        for age in 60..70 {
            if live.open_due_funds() {
                payouts = Some(payouts_at(&p, age));
            }
            live.step(STEADY, payouts.as_ref());
        }
        live.open_due_funds();
        assert_eq!(live.funds().balance("fund"), 40_000.0);

        // A trial of retiring at 70 arrives with the fund drawn down the same way.
        let trial_payouts = payouts_at(&p, 70);
        let mut trial = Timeline::from_hypothetical_capital(&p, 70, 0.0, &trial_payouts);
        assert_eq!((trial.age(), trial.years_from_now()), (70, 10.0));
        trial.open_due_funds();
        assert_eq!(trial.funds().balance("fund"), 40_000.0);
        for _ in 70..=80 {
            trial.open_due_funds();
            trial.step(STEADY, Some(&trial_payouts));
        }
        assert_eq!(trial.funds().balance("fund"), 0.0);
        assert_eq!(trial.funds().exhausted_ages().get("fund"), Some(&73));
    }
}
