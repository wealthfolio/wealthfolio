import { describe, expect, it } from "vitest";
import type { RetirementIncomeStream, RetirementPlan } from "../types";
import {
  deriveRetirementReadiness,
  netAnnualReturn,
  payoutPhaseReturn,
  planAccumulationReturn,
  coverageChartStartAge,
  coverageChartYear,
  coverageIncomeNominalAtPoint,
  coverageTimingLabel,
  isIncomeActiveAtAge,
  projectedAnnualIncomeNominalAtAge,
  resolveCoverageAnnualNominalValues,
  resolveFundedProgress,
  resolvePortfolioDrawRate,
} from "./dashboard-math";
import { DEFAULT_DC_PAYOUT_ESTIMATE_RATE } from "./constants";
import { DEFAULT_RETIREMENT_PLAN } from "./plan-adapter";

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
    expect(projectedAnnualIncomeNominalAtAge(plan, 65, 65)).toBeCloseTo(
      balanceAt65 * DEFAULT_DC_PAYOUT_ESTIMATE_RATE,
      4,
    );
  });

  it("draws fund income at the stream's payout rate, defaulting to 3.5%/yr", () => {
    expect(projectedAnnualIncomeNominalAtAge(planWithFund({}), 65, 65)).toBeCloseTo(4_200, 6);
    expect(
      projectedAnnualIncomeNominalAtAge(planWithFund({ payoutRate: 0.06 }), 65, 65),
    ).toBeCloseTo(7_200, 6);
  });

  it("stops ordinary income at its end age and leaves a fund to its own rules", () => {
    const job = planWithFund({
      streamType: "db",
      startAge: 60,
      endAge: 65,
      monthlyAmount: 1_000,
      currentValue: undefined,
    });
    expect(projectedAnnualIncomeNominalAtAge(job, 64, 60)).toBe(12_000);
    expect(projectedAnnualIncomeNominalAtAge(job, 65, 60)).toBe(0);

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
    expect(coverageChartYear(plan, { ...saving, age: 62 }, 90)).toEqual({
      plannedSpending: 0,
      retirementIncome: 0,
      portfolioWithdrawal: 0,
      shortfall: 0,
      taxes: 0,
    });
    // One that settled a 10,000 bill: 3,000 from a receipt, 6,000 drawn, 1,000 unpaid.
    expect(
      coverageChartYear(
        plan,
        {
          ...saving,
          age: 62,
          annualIncome: 3_000,
          plannedExpenses: 10_000,
          fundedExpenses: 9_000,
          netWithdrawalFromPortfolio: 6_000,
          annualShortfall: 1_000,
          annualTaxes: 400,
        },
        90,
      ),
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
      coverageChartYear(
        plan,
        {
          ...saving,
          age: 66,
          annualIncome: 3_000,
          plannedExpenses: 6_000,
          fundedExpenses: 6_000,
          netWithdrawalFromPortfolio: 3_000,
          annualShortfall: 0,
        },
        90,
      ),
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
      coverageChartYear(
        withPay,
        { ...saving, age: 66, plannedExpenses: 6_000, fundedExpenses: 0, annualShortfall: 6_000 },
        90,
      ),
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
      const year = coverageChartYear(
        { ...plan, incomeStreams: [] },
        {
          ...saving,
          age: 66,
          plannedExpenses: 6_000,
          fundedExpenses: 6_000 - unpaid,
          netWithdrawalFromPortfolio: 6_000 - unpaid,
          annualShortfall: unpaid,
        },
        90,
      );
      expect(year.plannedSpending).toBe(18_000);
      expect(year.portfolioWithdrawal).toBe(6_000 - unpaid);
      expect(year.shortfall).toBeCloseTo(12_000 + unpaid, 6);
    }
    // Retired: the engine's own year.
    expect(
      coverageChartYear(
        plan,
        {
          age: 66,
          phase: "fire",
          annualIncome: 3_000,
          plannedExpenses: 18_000,
          netWithdrawalFromPortfolio: 14_000,
          annualShortfall: 1_000,
          annualTaxes: 2_000,
        },
        66,
      ),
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

  it("counts what a drawdown fund really paid before a delayed retirement", () => {
    const plan = planWithFund({ payoutMode: "drawdown", payoutRate: 0.1 });
    plan.incomeStreams.push({
      id: "db",
      label: "Pension",
      streamType: "db",
      startAge: 65,
      adjustForInflation: false,
      monthlyAmount: 1_000,
    });
    const lastPayout = { age: 74, phase: "accumulation", annualIncome: 4_000 };
    expect(coverageIncomeNominalAtPoint(plan, lastPayout, 65)).toBe(16_000);
    expect(coverageIncomeNominalAtPoint(plan, { ...lastPayout, annualIncome: 0 }, 65)).toBe(12_000);
    expect(coverageIncomeNominalAtPoint(plan, { ...lastPayout, phase: "fire" }, 65)).toBe(4_000);
  });

  it("keeps paying into a fund until a delayed retirement or its start age", () => {
    const plan = planWithFund({
      payoutMode: "annuity",
      startAge: 67,
      currentValue: 0,
      monthlyContribution: 1_000,
      payoutRate: 0.05,
    });
    plan.personal = { ...plan.personal, currentAge: 64, targetRetirementAge: 65 };
    const waiting = { age: 67, phase: "accumulation", annualIncome: 0 };
    // Retiring at 68, not at 65 as hoped: three years of saving before the fund pays.
    expect(coverageIncomeNominalAtPoint(plan, waiting, 68)).toBeCloseTo(1_800, 6);
    expect(coverageIncomeNominalAtPoint(plan, waiting, 65)).toBeCloseTo(600, 6);
  });

  it.each(["annuity", "drawdown"] as const)(
    "grows a %s payout from its start age",
    (payoutMode) => {
      const indexed = planWithFund({
        payoutMode,
        payoutRate: 0.1,
        adjustForInflation: true,
      });
      expect(projectedAnnualIncomeNominalAtAge(indexed, 65, 65)).toBeCloseTo(12_000, 6);
      expect(projectedAnnualIncomeNominalAtAge(indexed, 66, 65)).toBeCloseTo(
        12_000 * (1 + indexed.investment.inflationRate),
        6,
      );

      const customGrowth = planWithFund({
        payoutMode,
        payoutRate: 0.1,
        annualGrowthRate: 0.1,
      });
      expect(projectedAnnualIncomeNominalAtAge(customGrowth, 65, 65)).toBeCloseTo(12_000, 6);
      expect(projectedAnnualIncomeNominalAtAge(customGrowth, 66, 65)).toBeCloseTo(13_200, 6);

      const alreadyStarted = planWithFund({
        startAge: 60,
        payoutMode,
        payoutRate: 0.1,
        adjustForInflation: true,
      });
      alreadyStarted.personal.currentAge = 65;
      expect(projectedAnnualIncomeNominalAtAge(alreadyStarted, 65, 65)).toBeCloseTo(12_000, 6);
    },
  );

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

    expect(projectedAnnualIncomeNominalAtAge(plan, 65, 65)).toBeCloseTo(balance * 0.05, 6);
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
