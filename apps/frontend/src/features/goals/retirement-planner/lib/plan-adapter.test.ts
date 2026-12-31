import { describe, expect, it } from "vitest";
import { isIncomeActiveAtAge } from "./dashboard-math";
import { isExpenseActiveAtAge } from "./expense-items";
import {
  DEFAULT_RETIREMENT_PLAN,
  createDefaultRetirementPlan,
  normalizeDashboardRetirementPlan,
  parseSettingsJson,
} from "./plan-adapter";

describe("retirement plan adapter", () => {
  it("default plans do not include legacy withdrawal-rule fields", () => {
    const plan = parseSettingsJson("{}");

    expect(plan).not.toHaveProperty("withdrawal");
  });

  it("parses old withdrawal-rule JSON and strips it from the normalized plan", () => {
    const plan = parseSettingsJson(
      JSON.stringify({
        withdrawal: {
          safeWithdrawalRate: 0.04,
          strategy: "guardrails",
          guardrails: {
            ceilingRate: 0.06,
          },
        },
      }),
    );

    expect(plan).not.toHaveProperty("withdrawal");
  });

  it("preserves legacy payment windows, pension overrides and explicit zeroes after an unrelated edit", () => {
    const today = new Date(2026, 5, 15);
    const legacy = {
      personal: { birthYearMonth: "1981-03", targetRetirementAge: 60, planningHorizonAge: 90 },
      expenses: {
        items: [
          {
            id: "roof",
            label: "Roof",
            monthlyAmount: 10000,
            startAge: 66,
            endAge: 67,
            inflationRate: 0,
          },
        ],
      },
      incomeStreams: [
        {
          id: "job",
          label: "Work",
          streamType: "db",
          startAge: 60,
          endAge: 65,
          monthlyAmount: 1000,
          adjustForInflation: false,
        },
        {
          id: "fund",
          label: "Fund",
          streamType: "dc",
          startAge: 65,
          currentValue: 50000,
          monthlyAmount: 450,
          accumulationReturn: 0,
          postPayoutReturn: 0,
          adjustForInflation: false,
        },
      ],
      investment: { expectedAnnualReturn: 0, monthlyContribution: 0, contributionGrowthRate: 0 },
    };
    const plan = parseSettingsJson(JSON.stringify(legacy), today);
    plan.personal.planningHorizonAge = 95;
    const saved = normalizeDashboardRetirementPlan(plan, today);
    const reopened = parseSettingsJson(JSON.stringify(saved), today);
    expect(reopened.personal.planningHorizonAge).toBe(95);
    expect(reopened.incomeStreams).toEqual(legacy.incomeStreams);
    expect(reopened.expenses.items).toMatchObject(legacy.expenses.items);
    const ages = [59, 60, 61, 62, 63, 64, 65, 66, 67];
    expect(ages.filter((age) => isIncomeActiveAtAge(reopened.incomeStreams[0], age))).toEqual([
      60, 61, 62, 63, 64,
    ]);
    expect(ages.filter((age) => isExpenseActiveAtAge(reopened.expenses.items[0], age))).toEqual([
      66,
    ]);
    expect(reopened.investment).toMatchObject({
      preRetirementAnnualReturn: 0,
      monthlyContribution: 0,
      contributionGrowthRate: 0,
    });
  });

  it("keeps each item's saving-year marker as saved through an unrelated edit", () => {
    const today = new Date(2026, 5, 15);
    const once = { monthlyAmount: 500, startAge: 50, endAge: 51 };
    const receipt = { streamType: "db", startAge: 50, endAge: 51, adjustForInflation: false };
    const saved = {
      personal: { birthYearMonth: "1981-03", targetRetirementAge: 60, planningHorizonAge: 90 },
      expenses: {
        items: [
          { id: "legacy", label: "Legacy", ...once },
          { id: "confirmed", label: "Confirmed", ...once, appliesWhileSaving: true },
          { id: "declined", label: "Declined", ...once, appliesWhileSaving: false },
        ],
      },
      incomeStreams: [
        { id: "legacy", label: "Legacy", ...receipt, monthlyAmount: 100 },
        {
          id: "confirmed",
          label: "Confirmed",
          ...receipt,
          monthlyAmount: 100,
          appliesWhileSaving: true,
        },
      ],
    };
    const plan = parseSettingsJson(JSON.stringify(saved), today);
    plan.investment.monthlyContribution = 1_234;
    const written = JSON.parse(JSON.stringify(normalizeDashboardRetirementPlan(plan, today)));

    // A row saved before the marker existed is written back without one.
    expect(written.expenses.items[0]).not.toHaveProperty("appliesWhileSaving");
    expect(written.expenses.items[1].appliesWhileSaving).toBe(true);
    expect(written.expenses.items[2].appliesWhileSaving).toBe(false);
    expect(written.incomeStreams[0]).not.toHaveProperty("appliesWhileSaving");
    expect(written.incomeStreams[1].appliesWhileSaving).toBe(true);
    // Anything that is not yes or no is not a decision.
    const odd = parseSettingsJson(
      JSON.stringify({ expenses: { items: [{ id: "odd", ...once, appliesWhileSaving: "yes" }] } }),
      today,
    );
    expect(odd.expenses.items[0].appliesWhileSaving).toBeUndefined();
  });

  it("saving a plan strips any legacy withdrawal-rule fields", () => {
    const plan = parseSettingsJson(
      JSON.stringify({
        withdrawal: {
          safeWithdrawalRate: 0.041,
          strategy: "constant-percentage",
        },
      }),
    );

    const normalized = normalizeDashboardRetirementPlan(plan);

    expect(normalized).not.toHaveProperty("withdrawal");
  });
});

describe("normalizeRetirementPlan ages", () => {
  it("retires from today once a birthday reaches or passes the target age", () => {
    const asOf = new Date(2026, 5, 15);
    for (const targetRetirementAge of [65, 63]) {
      const plan = parseSettingsJson(
        JSON.stringify({
          personal: { birthYearMonth: "1961-01", targetRetirementAge, planningHorizonAge: 90 },
        }),
        asOf,
      );
      expect(plan.personal.currentAge).toBe(65);
      expect(plan.personal.targetRetirementAge).toBe(65);
      expect(plan.personal.planningHorizonAge).toBe(90);
    }
  });
});

describe("createDefaultRetirementPlan", () => {
  it("sets the currency to the given base currency without altering amounts", () => {
    const plan = createDefaultRetirementPlan("IDR");

    expect(plan.currency).toBe("IDR");
    expect(plan.investment.monthlyContribution).toBe(
      DEFAULT_RETIREMENT_PLAN.investment.monthlyContribution,
    );
    expect(plan.expenses.items).toEqual(DEFAULT_RETIREMENT_PLAN.expenses.items);
  });
});

describe("retirement calendar date", () => {
  it("uses the supplied month for age and newly inferred birth dates", () => {
    const json = JSON.stringify({ personal: { birthYearMonth: "1990-01", currentAge: 35 } });
    expect(parseSettingsJson(json, new Date(2025, 11, 31)).personal.currentAge).toBe(35);
    expect(parseSettingsJson(json, new Date(2026, 0, 1)).personal.currentAge).toBe(36);
    expect(createDefaultRetirementPlan("USD", new Date(2026, 0, 1)).personal.birthYearMonth).toBe(
      "1996-01",
    );
    expect(createDefaultRetirementPlan("USD", new Date(2025, 11, 31)).personal.birthYearMonth).toBe(
      "1995-12",
    );
  });
});
