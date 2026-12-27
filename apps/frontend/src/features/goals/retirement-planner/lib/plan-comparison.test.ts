import { describe, expect, it } from "vitest";
import type { RetirementTrajectoryPoint } from "@/lib/types";
import type { RetirementPlan } from "../types";
import { coverageChartYear } from "./dashboard-math";
import { DEFAULT_RETIREMENT_PLAN, planCalendar } from "./plan-adapter";
import {
  comparedYearFigures,
  comparedYearState,
  comparisonHeadline,
  comparisonQuotes,
  comparisonStartAge,
  gapSummary,
  MAX_SPENDING_FACTOR,
  proposalFromLevers,
  recurringMonthlySpending,
  savedLevers,
  uncountedOneTimeLabels,
} from "./plan-comparison";

const year = (
  age: number,
  overrides: Partial<RetirementTrajectoryPoint> = {},
): RetirementTrajectoryPoint => ({
  age,
  year: 2_000 + age,
  yearFraction: 1,
  phase: "fire",
  portfolioStart: 0,
  annualContribution: 0,
  annualIncome: 0,
  annualExpenses: 36_000,
  plannedExpenses: 36_000,
  fundedExpenses: 36_000,
  annualShortfall: 0,
  netWithdrawalFromPortfolio: 36_000,
  portfolioEnd: 0,
  requiredCapital: null,
  pensionAssets: 0,
  ...overrides,
});
const working = (age: number, overrides: Partial<RetirementTrajectoryPoint> = {}) =>
  year(age, {
    phase: "accumulation",
    annualExpenses: 0,
    plannedExpenses: undefined,
    fundedExpenses: undefined,
    annualShortfall: undefined,
    netWithdrawalFromPortfolio: 0,
    annualContribution: 12_000,
    ...overrides,
  });
const short = (age: number, paid: number) =>
  year(age, {
    fundedExpenses: paid,
    netWithdrawalFromPortfolio: paid,
    annualShortfall: 36_000 - paid,
  });

describe("comparing a saved plan with a proposal", () => {
  // The audit case: the saved plan runs short at 75, two more working years move it to 78.
  const saved = [working(64), year(65), year(74), short(75, 1_419), short(76, 0)];
  const proposal = [working(64), working(65), year(74), year(75), year(76)];
  const later = [...proposal.slice(0, 5), year(77), short(78, 10_000)];

  it("reads each year as working, covered or short", () => {
    expect(saved.map(comparedYearState)).toEqual(["working", "covered", "covered", "gap", "gap"]);
    // A bill left unpaid while still saving is a gap too.
    expect(comparedYearState(working(62, { plannedExpenses: 5_000, annualShortfall: 5_000 }))).toBe(
      "gap",
    );
  });

  it("opens on the earliest gap in either plan, else the first retirement year", () => {
    expect(comparisonStartAge(saved, later)).toBe(75);
    expect(comparisonStartAge(proposal, later)).toBe(78);
    // Both covered: the first year either of them is retired.
    expect(comparisonStartAge(proposal, [working(64), year(65), year(74)])).toBe(65);
    // Neither ever retires: the first projected year.
    expect(comparisonStartAge([working(64), working(65)], [working(64), working(65)])).toBe(64);
    expect(comparisonStartAge([], [])).toBeUndefined();
  });

  it("gives a year's figures as the engine settled them, like the coverage chart", () => {
    expect(comparedYearFigures(short(75, 1_419))).toEqual({
      budget: 36_000,
      incomeApplied: 0,
      netWithdrawal: 1_419,
      unpaid: 34_581,
    });
    const rows = [
      // Income at the year's spending, a cent under and a cent over.
      year(70, { annualIncome: 36_000, netWithdrawalFromPortfolio: 0 }),
      year(70, { annualIncome: 35_999.99, netWithdrawalFromPortfolio: 0.01 }),
      year(70, { annualIncome: 36_000.01, netWithdrawalFromPortfolio: 0 }),
      year(70, { annualIncome: 50_000, netWithdrawalFromPortfolio: 0 }),
      year(70, { annualIncome: 10_000, netWithdrawalFromPortfolio: 26_000 }),
      short(75, 1_419),
      working(62, {
        plannedExpenses: 5_000,
        fundedExpenses: 4_000,
        netWithdrawalFromPortfolio: 3_000,
        annualShortfall: 1_000,
      }),
      working(62),
    ];
    // The chart estimates a waiting year from the goal age on; these come before it.
    const goalAt65 = {
      ...DEFAULT_RETIREMENT_PLAN,
      personal: { ...DEFAULT_RETIREMENT_PLAN.personal, targetRetirementAge: 65 },
    };
    for (const row of rows) {
      const chart = coverageChartYear(goalAt65, row, planCalendar(goalAt65.personal));
      expect(comparedYearFigures(row)).toEqual({
        budget: chart.plannedSpending,
        incomeApplied: chart.retirementIncome,
        netWithdrawal: chart.portfolioWithdrawal,
        unpaid: chart.shortfall,
      });
    }
  });

  it("counts the unpaid years and adds up what they leave unpaid in today's money", () => {
    const halve = (value: number) => value / 2;
    expect(gapSummary(saved, halve)).toEqual({
      firstAge: 75,
      years: 2,
      unpaidToday: (34_581 + 36_000) / 2,
    });
    expect(gapSummary(proposal, halve)).toEqual({ firstAge: null, years: 0, unpaidToday: 0 });
  });

  it("says what the proposal does to the first gap", () => {
    const side = (trajectory: RetirementTrajectoryPoint[], retirementStartAge: number | null) => ({
      retirementStartAge,
      firstGapAge: gapSummary(trajectory, (value) => value).firstAge,
    });
    expect(comparisonHeadline(side(saved, 65), side(later, 67))).toEqual({
      key: "gap_moves",
      values: { from: 75, to: 78 },
    });
    expect(comparisonHeadline(side(saved, 65), side(proposal, 67))).toEqual({
      key: "gap_closed",
      values: { from: 75 },
    });
    expect(comparisonHeadline(side(proposal, 67), side(saved, 65))).toEqual({
      key: "gap_opened",
      values: { to: 75 },
    });
    expect(comparisonHeadline(side(saved, 65), side(saved, 65))).toEqual({
      key: "gap_stays",
      values: { age: 75 },
    });
    expect(comparisonHeadline(side(proposal, 67), side(proposal, 66))).toEqual({
      key: "both_covered",
      values: {},
    });
    // Whether retirement happens at all comes before where a gap falls.
    expect(comparisonHeadline(side(saved, 65), side([working(64)], null))).toEqual({
      key: "never_starts",
      values: {},
    });
    expect(comparisonHeadline(side([working(64)], null), side(proposal, 67))).toEqual({
      key: "now_starts",
      values: { age: 67 },
    });
  });
});

describe("the changes a comparison sends", () => {
  const plan: RetirementPlan = {
    ...DEFAULT_RETIREMENT_PLAN,
    personal: { ...DEFAULT_RETIREMENT_PLAN.personal, currentAge: 60, targetRetirementAge: 65 },
    investment: { ...DEFAULT_RETIREMENT_PLAN.investment, monthlyContribution: 1_000 },
    expenses: {
      items: [
        { id: "living", label: "Living", monthlyAmount: 2_500 },
        { id: "travel", label: "Travel", monthlyAmount: 500, startAge: 65, endAge: 75 },
        { id: "roof", label: "Roof", monthlyAmount: 1_000, startAge: 66, endAge: 67 },
      ],
    },
    incomeStreams: [
      {
        id: "sale",
        label: "Car sale",
        streamType: "db",
        startAge: 62,
        endAge: 63,
        adjustForInflation: false,
        monthlyAmount: 500,
        appliesWhileSaving: true,
      },
      {
        id: "gift",
        label: "Gift",
        streamType: "db",
        startAge: 64,
        endAge: 65,
        adjustForInflation: false,
        monthlyAmount: 500,
      },
    ],
  };

  it("adds up recurring spending as entered, leaving one-time bills out", () => {
    expect(recurringMonthlySpending(plan)).toBe(3_000);
  });

  it("sends only what differs from the saved plan", () => {
    const savedLevers = { retirementAge: 65, monthlyContribution: 1_000, monthlySpending: 3_000 };
    expect(proposalFromLevers(plan, savedLevers)).toEqual({});
    expect(
      proposalFromLevers(plan, {
        retirementAge: 67,
        monthlyContribution: 1_500,
        monthlySpending: 2_700,
      }),
    ).toEqual({ retirementAge: 67, monthlyContribution: 1_500, recurringSpendingFactor: 0.9 });
    expect(proposalFromLevers(plan, { ...savedLevers, monthlySpending: 0 })).toEqual({
      recurringSpendingFactor: 0,
    });
    // The most the input takes is ten times what is saved, which core accepts: at
    // that amount, a cent under and above it. 1,638.54 is an amount whose tenfold,
    // divided back, comes out a hair over ten.
    const odd = {
      ...plan,
      expenses: { items: [{ id: "living", label: "Living", monthlyAmount: 1_638.54 }] },
    };
    const most = 1_638.54 * MAX_SPENDING_FACTOR;
    expect(most / 1_638.54).toBeGreaterThan(MAX_SPENDING_FACTOR);
    const factorAt = (monthlySpending: number) =>
      proposalFromLevers(odd, { ...savedLevers, monthlySpending }).recurringSpendingFactor;
    expect(factorAt(most)).toBe(10);
    expect(factorAt(most - 0.01)).toBeLessThan(10);
    expect(factorAt(most + 1_000)).toBe(10);

    // Nothing recurring to scale.
    const bare = { ...plan, expenses: { items: [] } };
    expect(proposalFromLevers(bare, { ...savedLevers, monthlySpending: 500 })).toEqual({});
  });

  it("turns the saved plan's quotes into one change each", () => {
    const overview = {
      retirementStartAge: 65,
      requiredCapitalReachable: true,
      suggestedGoalAgeIfUnchanged: 68,
      requiredAdditionalMonthlyContribution: 412.3449,
      sustainableMonthlySpending: 2_450.5,
    };
    const saved = savedLevers(plan);
    expect(comparisonQuotes(plan, overview)).toEqual([
      { kind: "retire_at", value: 68, levers: { ...saved, retirementAge: 68 } },
      // Whole amounts, as the inputs show them: a little more saving is still enough,
      // and a little less spending is still paid for.
      { kind: "save_more", value: 413, levers: { ...saved, monthlyContribution: 1_413 } },
      { kind: "spend", value: 2_450, levers: { ...saved, monthlySpending: 2_450 } },
    ]);
    // Under one whole unit of spending there is nothing to offer.
    expect(
      comparisonQuotes(plan, { ...overview, sustainableMonthlySpending: 0.4 }).map((q) => q.kind),
    ).toEqual(["retire_at", "save_more"]);

    // A plan that pays for itself has nothing to quote.
    expect(
      comparisonQuotes(plan, {
        retirementStartAge: 65,
        requiredCapitalReachable: true,
        suggestedGoalAgeIfUnchanged: null,
        requiredAdditionalMonthlyContribution: 0,
      }),
    ).toEqual([]);
    // A FIRE plan already waits for the age it can retire at.
    expect(
      comparisonQuotes(plan, { ...overview, retirementStartAge: 68 }).map((quote) => quote.kind),
    ).toEqual(["save_more", "spend"]);
    // No amount of saving gets there: the figure core sends is not a quote.
    expect(
      comparisonQuotes(plan, {
        ...overview,
        requiredCapitalReachable: false,
        requiredAdditionalMonthlyContribution: 1.8e19,
      }).map((quote) => quote.kind),
    ).toEqual(["retire_at", "spend"]);
    // An age the editor would not take is not offered.
    expect(
      comparisonQuotes(plan, {
        ...overview,
        suggestedGoalAgeIfUnchanged: plan.personal.planningHorizonAge,
      }).map((quote) => quote.kind),
    ).toEqual(["save_more", "spend"]);
    expect(comparisonQuotes(plan, undefined)).toEqual([]);
  });

  it("names the one-time amounts a later retirement leaves uncounted", () => {
    // Retiring at 65: the gift at 64 was never confirmed, the sale at 62 was.
    expect(uncountedOneTimeLabels(plan, 65)).toEqual(["Gift"]);
    // Retiring at 67 also leaves the roof at 66 behind.
    expect(uncountedOneTimeLabels(plan, 67)).toEqual(["Roof", "Gift"]);
    // Never retiring leaves every unconfirmed one behind.
    expect(uncountedOneTimeLabels(plan, null)).toEqual(["Roof", "Gift"]);

    // What moving retirement from 65 to 67 newly leaves out is found by age, so a
    // second amount of the same name is not taken for the first.
    const twoCars = {
      ...plan,
      incomeStreams: [],
      expenses: {
        items: [
          { id: "car-1", label: "Car", monthlyAmount: 1_000, startAge: 64, endAge: 65 },
          { id: "car-2", label: "Car", monthlyAmount: 1_000, startAge: 66, endAge: 67 },
        ],
      },
    };
    expect(uncountedOneTimeLabels(twoCars, 65)).toEqual(["Car"]);
    expect(uncountedOneTimeLabels(twoCars, 67, 65)).toEqual(["Car"]);
    expect(uncountedOneTimeLabels(twoCars, 65, 65)).toEqual([]);
  });
});
