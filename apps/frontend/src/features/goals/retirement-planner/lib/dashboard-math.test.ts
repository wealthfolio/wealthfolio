import { describe, expect, it } from "vitest";
import type { RetirementIncomeStream, RetirementPlan } from "../types";
import {
  annualizeRowFlow,
  deriveRetirementReadiness,
  incomeStreamMonthlyAmount,
  netAnnualReturn,
  payoutPhaseReturn,
  planAccumulationReturn,
  coverageChartStartAge,
  coverageChartYear,
  coverageTimingLabel,
  isIncomeActiveAtAge,
  resolveCoverageAnnualNominalValues,
  resolveFundedProgress,
  resolvePortfolioDrawRate,
  rowAsFullYear,
  streamIncomeAtPoint,
} from "./dashboard-math";
import { DEFAULT_DC_PAYOUT_ESTIMATE_RATE } from "./constants";
import {
  DEFAULT_RETIREMENT_PLAN,
  normalizePersonalProfile,
  planCalendar,
  yearsUntilRow,
  type PlanCalendar,
} from "./plan-adapter";

/** Whole years from the plan's current age, as on 1 January. */
const wholeYears = (plan: RetirementPlan): PlanCalendar => ({
  firstAge: plan.personal.currentAge,
  firstYearFraction: 1,
});

/** One coverage year on whole years from today. */
const chartYear = (plan: RetirementPlan, point: Parameters<typeof coverageChartYear>[1]) =>
  coverageChartYear(plan, point, wholeYears(plan));

/** A year of the first stream's payout, as the editor previews it for a draft. */
const yearlyPayout = (plan: RetirementPlan) =>
  incomeStreamMonthlyAmount(plan, plan.incomeStreams[0], wholeYears(plan)) * 12;

function planWithFund(stream: Partial<RetirementIncomeStream>): RetirementPlan {
  return {
    ...DEFAULT_RETIREMENT_PLAN,
    personal: { ...DEFAULT_RETIREMENT_PLAN.personal, currentAge: 45, targetRetirementAge: 65 },
    incomeStreams: [
      {
        id: "fund",
        label: "Pension fund",
        streamType: "dc",
        startAge: 65,
        adjustForInflation: false,
        currentValue: 120_000,
        accumulationReturn: 0,
        ...stream,
      },
    ],
  };
}

describe("retirement dashboard math", () => {
  it("draws a fund down at the payout-phase return the engine will use, after fees", () => {
    const plan = planWithFund({ payoutMode: "drawdown" });

    expect(payoutPhaseReturn(plan.incomeStreams[0], plan)).toBeCloseTo(
      netAnnualReturn(
        plan.investment.retirementAnnualReturn,
        plan.investment.annualInvestmentFeeRate,
      ),
      12,
    );
    expect(payoutPhaseReturn(plan.incomeStreams[0], plan)).toBeLessThan(
      plan.investment.retirementAnnualReturn,
    );
    expect(payoutPhaseReturn({ postPayoutReturn: 0.04 }, plan)).toBe(0.04);
  });

  it("does not inflate backend nominal budget fallback values again", () => {
    const values = resolveCoverageAnnualNominalValues({
      totalMonthlyBudget: 1_000,
      fallbackMonthlyIncome: 400,
      effectiveTaxRate: 0.25,
    });

    expect(values.annualSpendingNominal).toBe(12_000);
    expect(values.annualIncomeNominal).toBe(4_800);
    expect(values.annualPortfolioGapNominal).toBe(7_200);
    expect(values.annualGrossWithdrawalNominal).toBe(9_600);
    expect(values.annualEstimatedTaxesNominal).toBe(2_400);
  });

  it("uses fire-phase snapshot values directly when available", () => {
    const values = resolveCoverageAnnualNominalValues({
      snapshot: {
        phase: "fire",
        plannedExpenses: 15_000,
        annualIncome: 5_000,
        netWithdrawalFromPortfolio: 10_000,
        grossWithdrawal: 11_000,
        annualTaxes: 1_000,
      },
      totalMonthlyBudget: 99_999,
      fallbackMonthlyIncome: 99_999,
      effectiveTaxRate: 0.25,
    });

    expect(values.annualSpendingNominal).toBe(15_000);
    expect(values.annualIncomeNominal).toBe(5_000);
    expect(values.annualPortfolioGapNominal).toBe(10_000);
    expect(values.annualGrossWithdrawalNominal).toBe(11_000);
    expect(values.annualEstimatedTaxesNominal).toBe(1_000);
  });

  it("keeps funded progress independent from today's-value versus nominal display mode", () => {
    expect(resolveFundedProgress(0.25, 500_000, 1_000_000)).toBe(0.25);
    expect(resolveFundedProgress(0.25, 500_000, 2_000_000)).toBe(0.25);
    expect(resolveFundedProgress(undefined, 500_000, 1_000_000)).toBe(0.5);
    expect(resolveFundedProgress(1.2, 500_000, 1_000_000)).toBe(1);
    expect(resolveFundedProgress(-0.2, 500_000, 1_000_000)).toBe(0);
  });

  it("derives deterministic readiness without conflating spending gaps and depletion", () => {
    expect(
      deriveRetirementReadiness({
        overview: { requiredCapitalReachable: false },
        plannerMode: "traditional",
        isFinanciallyIndependent: false,
        effectiveFiAge: null,
        desiredAge: 65,
        horizonAge: 90,
      }),
    ).toMatchObject({ tone: "bad", problem: "unreachable-target" });

    expect(
      deriveRetirementReadiness({
        overview: { requiredCapitalReachable: true, spendingShortfallAge: 78 },
        plannerMode: "traditional",
        isFinanciallyIndependent: false,
        effectiveFiAge: null,
        desiredAge: 65,
        horizonAge: 90,
      }),
    ).toMatchObject({ tone: "watch", problem: "spending-gap" });

    expect(
      deriveRetirementReadiness({
        overview: { requiredCapitalReachable: true, failureAge: 83 },
        plannerMode: "traditional",
        isFinanciallyIndependent: false,
        effectiveFiAge: null,
        desiredAge: 65,
        horizonAge: 90,
      }),
    ).toMatchObject({ tone: "bad", problem: "portfolio-depletion" });

    expect(
      deriveRetirementReadiness({
        overview: { requiredCapitalReachable: true, spendingShortfallAge: 78, failureAge: 83 },
        plannerMode: "traditional",
        isFinanciallyIndependent: false,
        effectiveFiAge: null,
        desiredAge: 65,
        horizonAge: 90,
      }),
    ).toMatchObject({ tone: "bad", problem: "portfolio-depletion" });
  });

  it("reports a fund that runs out, naming the earliest one", () => {
    const readiness = deriveRetirementReadiness({
      overview: {
        requiredCapitalReachable: true,
        incomeStreamExhaustion: [
          { label: "Company fund", exhaustedAge: 86 },
          { label: "SIPP", exhaustedAge: 79 },
        ],
      },
      plannerMode: "traditional",
      isFinanciallyIndependent: false,
      effectiveFiAge: null,
      desiredAge: 65,
      horizonAge: 90,
    });

    expect(readiness).toMatchObject({ tone: "watch", problem: "fund-exhaustion" });
    expect(readiness.body).toContain("SIPP");
    expect(readiness.body).toContain("79");
  });

  it("puts a portfolio problem ahead of a fund running out", () => {
    expect(
      deriveRetirementReadiness({
        overview: {
          requiredCapitalReachable: true,
          failureAge: 83,
          incomeStreamExhaustion: [{ label: "SIPP", exhaustedAge: 79 }],
        },
        plannerMode: "traditional",
        isFinanciallyIndependent: false,
        effectiveFiAge: null,
        desiredAge: 65,
        horizonAge: 90,
      }),
    ).toMatchObject({ tone: "bad", problem: "portfolio-depletion" });
  });

  it("grows a fund with no return of its own at the plan rate net of fees", () => {
    // The engine's fallback is `plan_accumulation_return`, which is net of the
    // investment fee. The preview used the gross assumption, so the two
    // disagreed by the fee drag for any fund that never set its own return.
    const plan = planWithFund({ accumulationReturn: undefined });
    const net = planAccumulationReturn(plan);

    expect(net).toBeLessThan(plan.investment.preRetirementAnnualReturn);
    expect(net).toBeCloseTo(
      netAnnualReturn(
        plan.investment.preRetirementAnnualReturn,
        plan.investment.annualInvestmentFeeRate,
      ),
      12,
    );

    const balanceAt65 = 120_000 * Math.pow(1 + net, 20);
    expect(yearlyPayout(plan)).toBeCloseTo(balanceAt65 * DEFAULT_DC_PAYOUT_ESTIMATE_RATE, 4);
  });

  it("draws fund income at the stream's payout rate, defaulting to 3.5%/yr", () => {
    expect(yearlyPayout(planWithFund({}))).toBeCloseTo(4_200, 6);
    expect(yearlyPayout(planWithFund({ payoutRate: 0.06 }))).toBeCloseTo(7_200, 6);
  });

  it("stops ordinary income at its end age and leaves a fund to its own rules", () => {
    const job = planWithFund({
      streamType: "db",
      startAge: 60,
      endAge: 65,
      monthlyAmount: 1_000,
      currentValue: undefined,
    });
    expect(isIncomeActiveAtAge(job.incomeStreams[0], 64)).toBe(true);
    expect(isIncomeActiveAtAge(job.incomeStreams[0], 65)).toBe(false);

    const fund = planWithFund({ endAge: 66 }).incomeStreams[0];
    expect(isIncomeActiveAtAge(fund, 70)).toBe(true);
  });

  it("does not count on a portfolio that never starts paying", () => {
    expect(
      resolveCoverageAnnualNominalValues({
        snapshot: { phase: "accumulation", annualExpenses: 0, netWithdrawalFromPortfolio: 0 },
        totalMonthlyBudget: 3_000,
        fallbackMonthlyIncome: 1_000,
        effectiveTaxRate: 0.15,
      }),
    ).toEqual({
      annualSpendingNominal: 36_000,
      annualIncomeNominal: 12_000,
      annualPortfolioGapNominal: 0,
      annualGrossWithdrawalNominal: 0,
      annualEstimatedTaxesNominal: 0,
    });
  });

  it("reads a saving year's settled bill as a one-time amount, not as the budget", () => {
    // A plan that never retires, with a confirmed bill landing at its goal age: the
    // card is still about the budget, and nothing is drawn for that.
    expect(
      resolveCoverageAnnualNominalValues({
        snapshot: {
          phase: "accumulation",
          plannedExpenses: 5_000,
          annualExpenses: 5_000,
          netWithdrawalFromPortfolio: 5_000,
          grossWithdrawal: 6_000,
          annualTaxes: 1_000,
        },
        totalMonthlyBudget: 3_000,
        fallbackMonthlyIncome: 1_000,
        effectiveTaxRate: 0,
      }),
    ).toEqual({
      annualSpendingNominal: 36_000,
      annualIncomeNominal: 12_000,
      annualPortfolioGapNominal: 0,
      annualGrossWithdrawalNominal: 0,
      annualEstimatedTaxesNominal: 0,
    });
  });

  it("starts the chart at the first bill paid while saving, not at a receipt", () => {
    const saving = { phase: "accumulation" };
    const retired = { age: 65, phase: "fire", plannedExpenses: 12_000 };
    // Nothing settled while saving: the goal age.
    expect(coverageChartStartAge([{ ...saving, age: 60 }, retired], 65)).toBe(65);
    // A receipt with no bill settles a year with nothing planned.
    const receipt = { ...saving, age: 61, plannedExpenses: 0 };
    expect(coverageChartStartAge([receipt, retired], 65)).toBe(65);
    // A bill does, and the chart starts there.
    const bill = { ...saving, age: 62, plannedExpenses: 5_000 };
    expect(coverageChartStartAge([receipt, bill, retired], 65)).toBe(62);
    // A plan retiring later than its goal still starts at the goal age.
    expect(
      coverageChartStartAge(
        [
          { ...saving, age: 66 },
          { ...retired, age: 67 },
        ],
        65,
      ),
    ).toBe(65);
  });

  it("charts each kind of year from what it really settled", () => {
    const plan: RetirementPlan = {
      ...DEFAULT_RETIREMENT_PLAN,
      personal: {
        ...DEFAULT_RETIREMENT_PLAN.personal,
        currentAge: 60,
        targetRetirementAge: 65,
        planningHorizonAge: 90,
      },
      investment: { ...DEFAULT_RETIREMENT_PLAN.investment, inflationRate: 0 },
      expenses: {
        items: [
          { id: "living", label: "Living", monthlyAmount: 1_000, inflationRate: 0 },
          {
            id: "roof",
            label: "Roof",
            monthlyAmount: 500,
            inflationRate: 0,
            startAge: 66,
            endAge: 67,
            appliesWhileSaving: true,
          },
        ],
      },
      incomeStreams: [
        {
          id: "sale",
          label: "Sale",
          streamType: "db",
          startAge: 66,
          endAge: 67,
          adjustForInflation: false,
          monthlyAmount: 250,
          appliesWhileSaving: true,
        },
      ],
    };
    const saving = { phase: "accumulation", annualIncome: 0, netWithdrawalFromPortfolio: 0 };

    // A working year before the goal age with nothing confirmed: nothing to show.
    expect(chartYear(plan, { ...saving, age: 62 })).toEqual({
      plannedSpending: 0,
      retirementIncome: 0,
      portfolioWithdrawal: 0,
      shortfall: 0,
      taxes: 0,
    });
    // One that settled a 10,000 bill: 3,000 from a receipt, 6,000 drawn, 1,000 unpaid.
    expect(
      chartYear(plan, {
        ...saving,
        age: 62,
        annualIncome: 3_000,
        plannedExpenses: 10_000,
        fundedExpenses: 9_000,
        netWithdrawalFromPortfolio: 6_000,
        annualShortfall: 1_000,
        annualTaxes: 400,
      }),
    ).toEqual({
      plannedSpending: 10_000,
      retirementIncome: 3_000,
      portfolioWithdrawal: 6_000,
      shortfall: 1_000,
      taxes: 400,
    });
    // Waiting to be funded at 66: the year's budget with the bill in it, against the
    // receipt that arrived and what was drawn for the bill. The receipt counts once.
    expect(
      chartYear(plan, {
        ...saving,
        age: 66,
        annualIncome: 3_000,
        plannedExpenses: 6_000,
        fundedExpenses: 6_000,
        netWithdrawalFromPortfolio: 3_000,
        annualShortfall: 0,
        incomeByStream: [{ streamId: "sale", amount: 3_000 }],
      }),
    ).toEqual({
      plannedSpending: 18_000,
      retirementIncome: 3_000,
      portfolioWithdrawal: 3_000,
      shortfall: 12_000,
      taxes: 0,
    });
    // Waiting at 66 with the bill unpaid: nothing held, and ordinary income that would
    // pay it in retirement is not there while saving. The income covers the living
    // costs of the year's budget and the bill stays unpaid.
    const withPay: RetirementPlan = {
      ...plan,
      incomeStreams: [
        {
          id: "pay",
          label: "Pay",
          streamType: "db",
          startAge: 65,
          endAge: 68,
          adjustForInflation: false,
          monthlyAmount: 2_500,
        },
      ],
    };
    expect(
      chartYear(withPay, {
        ...saving,
        age: 66,
        plannedExpenses: 6_000,
        fundedExpenses: 0,
        annualShortfall: 6_000,
        incomeByStream: [{ streamId: "pay", amount: 30_000 }],
      }),
    ).toEqual({
      plannedSpending: 18_000,
      retirementIncome: 12_000,
      portfolioWithdrawal: 0,
      shortfall: 6_000,
      taxes: 0,
    });
    // The same year with no income, a cent short of the bill and then paying it: the
    // living costs are short as in any waiting year, plus the cent.
    for (const unpaid of [0.01, 0]) {
      const year = chartYear(
        { ...plan, incomeStreams: [] },
        {
          ...saving,
          age: 66,
          plannedExpenses: 6_000,
          fundedExpenses: 6_000 - unpaid,
          netWithdrawalFromPortfolio: 6_000 - unpaid,
          annualShortfall: unpaid,
        },
      );
      expect(year.plannedSpending).toBe(18_000);
      expect(year.portfolioWithdrawal).toBe(6_000 - unpaid);
      expect(year.shortfall).toBeCloseTo(12_000 + unpaid, 6);
    }
    // Retired: the engine's own year.
    expect(
      chartYear(plan, {
        age: 66,
        phase: "fire",
        annualIncome: 3_000,
        plannedExpenses: 18_000,
        netWithdrawalFromPortfolio: 14_000,
        annualShortfall: 1_000,
        annualTaxes: 2_000,
      }),
    ).toEqual({
      plannedSpending: 18_000,
      retirementIncome: 3_000,
      portfolioWithdrawal: 14_000,
      shortfall: 1_000,
      taxes: 2_000,
    });
  });

  it("says whether an amount over before retirement was counted", () => {
    const key = ((k: string) => k) as unknown as Parameters<typeof coverageTimingLabel>[5];
    expect(coverageTimingLabel(true, 60, 61, 60, true, key)).toBeNull();
    expect(coverageTimingLabel(false, 60, 61, 65, false, key)).toBe(
      "goals:sidebar.before_retirement",
    );
    expect(coverageTimingLabel(false, 60, 61, 65, true, key)).toBe(
      "goals:sidebar.before_retirement_counted",
    );
    expect(coverageTimingLabel(false, 70, 71, 65, true, key)).toBe(
      "goals:dashboard.coverage.starts_at",
    );
    // Shown at a later year: over in retirement is not "before retirement".
    expect(coverageTimingLabel(false, 68, 69, 70, false, key, 65)).toBe(
      "goals:dashboard.coverage.not_active",
    );
    expect(coverageTimingLabel(false, 60, 61, 70, true, key, 65)).toBe(
      "goals:sidebar.before_retirement_counted",
    );
  });

  it("names a bill left unpaid before retirement, after a gap in retirement", () => {
    const input = {
      plannerMode: "fire" as const,
      isFinanciallyIndependent: false,
      effectiveFiAge: 60,
      desiredAge: 65,
      horizonAge: 90,
    };
    expect(
      deriveRetirementReadiness({
        ...input,
        overview: { requiredCapitalReachable: true, savingShortfallAge: 61 },
      }),
    ).toMatchObject({ tone: "watch", problem: "bill-unpaid" });
    // A plan already off track for its timing stays so, and still names the bill.
    expect(
      deriveRetirementReadiness({
        ...input,
        effectiveFiAge: 70,
        overview: { requiredCapitalReachable: true, savingShortfallAge: 61, status: "off_track" },
      }),
    ).toMatchObject({ tone: "bad", problem: "bill-unpaid" });
    expect(
      deriveRetirementReadiness({
        ...input,
        overview: {
          requiredCapitalReachable: true,
          savingShortfallAge: 61,
          spendingShortfallAge: 78,
        },
      }),
    ).toMatchObject({ problem: "spending-gap" });
  });

  it("adds up what core lists each stream as paying in a year", () => {
    expect(streamIncomeAtPoint({})).toBe(0);
    expect(
      streamIncomeAtPoint({
        incomeByStream: [
          { streamId: "fund", amount: 4_000 },
          { streamId: "db", amount: 12_000 },
        ],
      }),
    ).toBe(16_000);
  });

  it("compounds contributions when a fund has a negative return", () => {
    const plan = planWithFund({
      currentValue: 0,
      monthlyContribution: 500,
      accumulationReturn: -0.1,
      payoutRate: 0.05,
    });
    const monthlyGrowth = Math.pow(0.9, 1 / 12);
    const monthlyReturn = monthlyGrowth - 1;
    const annualContributionEndValue = (500 * (Math.pow(monthlyGrowth, 12) - 1)) / monthlyReturn;
    let balance = 0;
    for (let year = 0; year < 20; year += 1) {
      balance = balance * 0.9 + annualContributionEndValue;
    }

    expect(yearlyPayout(plan)).toBeCloseTo(balance * 0.05, 6);
  });

  it("shows portfolio draw rate only when meaningful", () => {
    expect(
      resolvePortfolioDrawRate({
        requiredCapitalReachable: true,
        portfolioValueAtAge: 1_000_000,
        grossWithdrawalAtAge: 45_000,
        annualIncomeAtAge: 12_000,
        annualSpendingAtAge: 60_000,
        portfolioEndAtAge: 990_000,
      }),
    ).toBe(0.045);

    expect(
      resolvePortfolioDrawRate({
        requiredCapitalReachable: false,
        portfolioValueAtAge: 1_000_000,
        grossWithdrawalAtAge: 45_000,
        annualIncomeAtAge: 12_000,
        annualSpendingAtAge: 60_000,
        portfolioEndAtAge: 990_000,
      }),
    ).toBeNull();

    expect(
      resolvePortfolioDrawRate({
        requiredCapitalReachable: true,
        portfolioValueAtAge: 1_000_000,
        grossWithdrawalAtAge: 2_000,
        annualIncomeAtAge: 57_000,
        annualSpendingAtAge: 60_000,
        portfolioEndAtAge: 990_000,
      }),
    ).toBeNull();

    expect(
      resolvePortfolioDrawRate({
        requiredCapitalReachable: true,
        portfolioValueAtAge: 1_000_000,
        grossWithdrawalAtAge: 45_000,
        annualIncomeAtAge: 12_000,
        annualSpendingAtAge: 60_000,
        portfolioEndAtAge: 0,
      }),
    ).toBeNull();
  });
  it.each([
    ["on_track", "good"],
    ["achieved", "good"],
    ["at_risk", "watch"],
    ["off_track", "bad"],
  ] as const)("uses backend %s health even when local readiness disagrees", (status, tone) => {
    const result = deriveRetirementReadiness({
      overview: { status, requiredCapitalReachable: true },
      plannerMode: "traditional",
      isFinanciallyIndependent: false,
      effectiveFiAge: null,
      desiredAge: 65,
      horizonAge: 90,
    });
    expect(result.tone).toBe(tone);
    if (tone !== "good") expect(result.body).toBeNull();
  });
  it("does not invent an unavailable target when backend health is positive", () => {
    const readiness = deriveRetirementReadiness({
      overview: { status: "on_track", requiredCapitalReachable: true },
      plannerMode: "fire",
      isFinanciallyIndependent: false,
      effectiveFiAge: 75,
      desiredAge: 65,
      horizonAge: 90,
    });
    expect(readiness).toEqual({ tone: "good", problem: "status-only", body: null });
  });
});

describe("calendar-year rows", () => {
  /** Born November 1981, paid into until 60: 2026's row is at 45. */
  function fundPlanOn(asOf: Date, startAge: number) {
    const plan: RetirementPlan = {
      ...DEFAULT_RETIREMENT_PLAN,
      personal: normalizePersonalProfile(
        {
          birthYearMonth: "1981-11",
          currentAge: 35,
          targetRetirementAge: 60,
          planningHorizonAge: 90,
        },
        asOf,
      ),
      incomeStreams: [
        {
          id: "dc",
          label: "Fund",
          streamType: "dc",
          startAge,
          adjustForInflation: false,
          currentValue: 120_000,
          monthlyContribution: 500,
          accumulationReturn: 0.05,
          payoutRate: 0.04,
        },
      ],
    };
    const calendar = planCalendar(plan.personal, asOf);
    return {
      calendar,
      payout: incomeStreamMonthlyAmount(plan, plan.incomeStreams[0], calendar),
    };
  }
  const close = (actual: number, expected: number) =>
    expect(Math.abs(actual - expected)).toBeLessThan(1e-9 * expected);

  // The engine's `the_planner_preview_shares_these_fund_payouts` checks the same numbers.
  it.each([
    [new Date(2026, 0, 1), 1624.636994394796, 20],
    [new Date(2026, 6, 1), 1573.321085431537, 19 + 184 / 365],
    [new Date(2026, 11, 27), 1523.779107811082, 19 + 5 / 365],
  ])("previews a fund's payout as the engine does on %s", (asOf, expected, yearsTo65) => {
    const { calendar, payout } = fundPlanOn(asOf, 65);
    expect(calendar.firstAge).toBe(45);
    close(payout, expected);
    expect(yearsUntilRow(calendar, 65)).toBeCloseTo(yearsTo65, 12);
  });

  it("pays out of today's balance only for a fund that starts in this year's row or earlier", () => {
    const midYear = new Date(2026, 6, 1);
    close(fundPlanOn(midYear, 44).payout, 400);
    close(fundPlanOn(midYear, 45).payout, 400);
    close(fundPlanOn(midYear, 46).payout, 420.146848170726);
  });

  it("reads a part-year row's flows as a full year's rate", () => {
    expect(annualizeRowFlow(1_000, { yearFraction: 0.25 })).toBe(4_000);
    expect(annualizeRowFlow(1_000, { yearFraction: 1 })).toBe(1_000);
    expect(annualizeRowFlow(1_000, {})).toBe(1_000);
    expect(annualizeRowFlow(undefined, { yearFraction: 0.25 })).toBeUndefined();
  });
});

describe("a part year shown as a full year's rates", () => {
  const partYear = {
    age: 65,
    year: 2026,
    yearFraction: 0.25,
    phase: "fire",
    portfolioStart: 500_000,
    portfolioEnd: 491_000,
    annualContribution: 0,
    annualIncome: 3_000,
    annualExpenses: 12_000,
    netWithdrawalFromPortfolio: 9_000,
    requiredCapital: null,
    pensionAssets: 0,
    plannedExpenses: 12_000,
    incomeByStream: [{ streamId: "pension", amount: 3_000 }],
  };
  const plan: RetirementPlan = {
    ...DEFAULT_RETIREMENT_PLAN,
    expenses: { items: [{ id: "living", label: "Living", monthlyAmount: 4_000 }] },
  };

  it("scales what the row paid and received, and leaves its balances alone", () => {
    const full = rowAsFullYear(plan, partYear);
    expect(full.plannedExpenses).toBe(48_000);
    expect(full.annualIncome).toBe(12_000);
    expect(full.netWithdrawalFromPortfolio).toBe(36_000);
    expect(full.incomeByStream).toEqual([{ streamId: "pension", amount: 12_000 }]);
    expect([full.portfolioStart, full.portfolioEnd]).toEqual([500_000, 491_000]);
  });

  it("leaves a whole year as it is", () => {
    const whole = { ...partYear, yearFraction: 1 };
    expect(rowAsFullYear(plan, whole)).toBe(whole);
  });

  it("leaves a row with a one-time amount dated in it as settled", () => {
    // A one-time bill is paid whole, so dividing the row by its share would multiply it.
    const withBill: RetirementPlan = {
      ...plan,
      expenses: {
        items: [
          ...plan.expenses.items,
          { id: "roof", label: "Roof", monthlyAmount: 2_000, startAge: 65, endAge: 66 },
        ],
      },
    };
    const settled = rowAsFullYear(withBill, partYear);
    expect(settled.plannedExpenses).toBe(partYear.plannedExpenses);
    expect(settled.annualIncome).toBe(partYear.annualIncome);
    // What a repeating stream pays is still listed for a full year.
    expect(settled.incomeByStream).toEqual([{ streamId: "pension", amount: 12_000 }]);
    // The year after is whole, and scaled like any other would be.
    expect(rowAsFullYear(withBill, { ...partYear, age: 66 }).plannedExpenses).toBe(48_000);
  });
});
