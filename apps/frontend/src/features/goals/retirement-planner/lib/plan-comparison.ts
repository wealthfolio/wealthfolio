import type {
  RetirementOverview,
  RetirementProposal,
  RetirementTrajectoryPoint,
} from "@/lib/types";
import type { RetirementPlan } from "../types";
import { incomeEndAge } from "./dashboard-math";
import { countsWhileSaving, expenseItems, isOneTime } from "./expense-items";
import { planCalendar } from "./plan-adapter";

export type ComparedYearState = "working" | "covered" | "gap";

type ComparedYear = Pick<
  RetirementTrajectoryPoint,
  | "age"
  | "phase"
  | "annualIncome"
  | "netWithdrawalFromPortfolio"
  | "plannedExpenses"
  | "fundedExpenses"
  | "annualShortfall"
>;

/** How a projected year turned out: still working, paid in full, or left with spending unpaid. */
export function comparedYearState(point: ComparedYear): ComparedYearState {
  if ((point.annualShortfall ?? 0) > 0) return "gap";
  return point.phase === "fire" ? "covered" : "working";
}

/**
 * The year a comparison opens on: the earliest gap in either plan, else the first year
 * either of them is retired, else the first projected year.
 */
export function comparisonStartAge(saved: ComparedYear[], proposal: ComparedYear[]) {
  const first = (state: ComparedYearState) => {
    const ages = [saved, proposal].flatMap(
      (rows) => rows.find((row) => comparedYearState(row) === state)?.age ?? [],
    );
    return ages.length > 0 ? Math.min(...ages) : undefined;
  };
  return first("gap") ?? first("covered") ?? saved[0]?.age ?? proposal[0]?.age;
}

/**
 * One year as the engine settled it, in that year's money. A working year shows only a
 * confirmed one-time bill, if it had one.
 */
export function comparedYearFigures(point: ComparedYear) {
  const budget = Math.max(0, point.plannedExpenses ?? 0);
  const drawn = Math.max(0, point.netWithdrawalFromPortfolio);
  const income = point.phase === "fire" ? point.annualIncome : (point.fundedExpenses ?? 0) - drawn;
  const incomeApplied = Math.min(budget, Math.max(0, income));
  const netWithdrawal = Math.min(budget - incomeApplied, drawn);
  return {
    budget,
    incomeApplied,
    netWithdrawal,
    unpaid: Math.max(0, point.annualShortfall ?? budget - incomeApplied - netWithdrawal),
  };
}

/** The years a plan leaves spending unpaid, and their total in today's money. */
export function gapSummary(
  trajectory: ComparedYear[],
  toTodayValue: (value: number, age: number) => number,
) {
  const gaps = trajectory.filter((point) => comparedYearState(point) === "gap");
  return {
    firstAge: gaps[0]?.age ?? null,
    years: gaps.length,
    unpaidToday: gaps.reduce(
      (sum, point) => sum + toTodayValue(point.annualShortfall ?? 0, point.age),
      0,
    ),
  };
}

interface ComparedSide {
  retirementStartAge: number | null | undefined;
  firstGapAge: number | null;
}

/** What the proposal does to the first gap, as a translation key and its values. */
export function comparisonHeadline(saved: ComparedSide, proposal: ComparedSide) {
  if (proposal.retirementStartAge == null) return { key: "never_starts", values: {} };
  if (saved.retirementStartAge == null)
    return { key: "now_starts", values: { age: proposal.retirementStartAge } };
  const from = saved.firstGapAge;
  const to = proposal.firstGapAge;
  if (from === null && to === null) return { key: "both_covered", values: {} };
  if (to === null) return { key: "gap_closed", values: { from } };
  if (from === null) return { key: "gap_opened", values: { to } };
  if (from === to) return { key: "gap_stays", values: { age: from } };
  return { key: "gap_moves", values: { from, to } };
}

/** Recurring spending a month, as entered. One-time bills are not part of it. */
export function recurringMonthlySpending(plan: RetirementPlan) {
  return expenseItems(plan.expenses)
    .filter((item) => !isOneTime(item))
    .reduce((sum, item) => sum + item.monthlyAmount, 0);
}

export interface ComparisonLevers {
  retirementAge: number;
  monthlyContribution: number;
  monthlySpending: number;
}

export function savedLevers(plan: RetirementPlan): ComparisonLevers {
  return {
    retirementAge: plan.personal.targetRetirementAge,
    monthlyContribution: plan.investment.monthlyContribution,
    monthlySpending: recurringMonthlySpending(plan),
  };
}

/** The most core takes as a recurring spending factor. */
export const MAX_SPENDING_FACTOR = 10;

/** The changes to send: only what differs from the saved plan. */
export function proposalFromLevers(plan: RetirementPlan, levers: ComparisonLevers) {
  const saved = savedLevers(plan);
  const proposal: RetirementProposal = {};
  if (levers.retirementAge !== saved.retirementAge) proposal.retirementAge = levers.retirementAge;
  if (levers.monthlyContribution !== saved.monthlyContribution)
    proposal.monthlyContribution = levers.monthlyContribution;
  if (saved.monthlySpending > 0 && levers.monthlySpending !== saved.monthlySpending)
    // Dividing the largest amount the input takes can land a hair over the limit.
    proposal.recurringSpendingFactor = Math.min(
      MAX_SPENDING_FACTOR,
      levers.monthlySpending / saved.monthlySpending,
    );
  return proposal;
}

type QuoteSource = Pick<
  RetirementOverview,
  | "retirementStartAge"
  | "requiredCapitalReachable"
  | "suggestedGoalAgeIfUnchanged"
  | "requiredAdditionalMonthlyContribution"
  | "sustainableMonthlySpending"
>;

export interface ComparisonQuote {
  kind: "retire_at" | "save_more" | "spend";
  /** The age, the extra saving a month or the spending a month the quote names. */
  value: number;
  levers: ComparisonLevers;
}

/**
 * The changes core worked out that each, alone, get the saved plan to a funded
 * retirement: a later age, more saving or less recurring spending.
 */
export function comparisonQuotes(plan: RetirementPlan, overview: QuoteSource | undefined) {
  if (!overview) return [];
  const saved = savedLevers(plan);
  const quotes: ComparisonQuote[] = [];
  const age = overview.suggestedGoalAgeIfUnchanged;
  // The editor keeps the retirement age under the plan's last age.
  if (
    age != null &&
    age !== overview.retirementStartAge &&
    age < plan.personal.planningHorizonAge
  ) {
    quotes.push({ kind: "retire_at", value: age, levers: { ...saved, retirementAge: age } });
  }
  // Without a reachable target the extra saving is only where the search stopped.
  if (overview.requiredCapitalReachable && overview.requiredAdditionalMonthlyContribution > 0) {
    // Whole amounts, as the inputs take them: rounded up, so it is still enough.
    const extra = Math.ceil(overview.requiredAdditionalMonthlyContribution);
    quotes.push({
      kind: "save_more",
      value: extra,
      levers: {
        ...saved,
        monthlyContribution: saved.monthlyContribution + extra,
      },
    });
  }
  // Rounded down, so it is still paid for.
  const spending = Math.floor(overview.sustainableMonthlySpending ?? 0);
  if (spending > 0) {
    quotes.push({
      kind: "spend",
      value: spending,
      levers: { ...saved, monthlySpending: spending },
    });
  }
  return quotes;
}

/**
 * One-time amounts a plan leaves out: dated before its retirement starts and never
 * confirmed as counted while saving.
 */
export function uncountedOneTimeLabels(
  plan: RetirementPlan,
  retirementStartAge: number | null,
  /** Only those dated from this age on. */
  fromAge?: number,
  today?: Date,
) {
  // The plan's first year is the age turned this calendar year: nothing dated before
  // it is ever settled.
  const currentAge = planCalendar(plan.personal, today).firstAge;
  fromAge ??= currentAge;
  const items = [
    ...expenseItems(plan.expenses),
    ...plan.incomeStreams.map((stream) => ({ ...stream, endAge: incomeEndAge(stream) })),
  ];
  return items
    .filter(
      (item) =>
        isOneTime(item) &&
        item.startAge !== undefined &&
        item.startAge >= Math.max(currentAge, fromAge) &&
        item.startAge < (retirementStartAge ?? Infinity) &&
        !countsWhileSaving(item, currentAge),
    )
    .map((item) => item.label);
}
