import type { RetirementPlan } from "../types";
import { defaultExpenseItems, normalizeExpenseBudget } from "./expense-items";

function formatYearMonth(year: number, monthIndex: number) {
  return `${year}-${String(monthIndex + 1).padStart(2, "0")}`;
}

export function inferBirthYearMonthFromAge(age: number, asOf = new Date()) {
  return formatYearMonth(asOf.getFullYear() - Math.max(0, Math.round(age)), asOf.getMonth());
}

export function ageFromBirthYearMonth(birthYearMonth: string, asOf = new Date()) {
  const [yearRaw, monthRaw] = birthYearMonth.split("-");
  const year = Number(yearRaw);
  const month = Number(monthRaw);
  if (!Number.isInteger(year) || !Number.isInteger(month) || month < 1 || month > 12) {
    return undefined;
  }
  let age = asOf.getFullYear() - year;
  if (asOf.getMonth() + 1 < month) age -= 1;
  return age >= 0 ? age : undefined;
}

/** Mirror of the engine's `age_turned_in_year`: the age turned during `asOf`'s year. */
export function ageTurnedInYear(birthYearMonth: string, asOf = new Date()) {
  // As strict as the engine: a year and a month, nothing after, so "1981-11-01" is
  // rejected rather than read as November.
  const dash = birthYearMonth.indexOf("-");
  const yearRaw = birthYearMonth.slice(0, dash);
  const monthRaw = birthYearMonth.slice(dash + 1);
  if (dash < 0 || !/^[+-]?\d+$/.test(yearRaw) || !/^\+?\d+$/.test(monthRaw)) {
    return undefined;
  }
  const year = Number(yearRaw);
  const month = Number(monthRaw);
  if (month < 1 || month > 12) return undefined;
  return year <= asOf.getFullYear() ? asOf.getFullYear() - year : undefined;
}

/**
 * Mirror of the engine's `PlanCalendar`. Every projected row is a calendar year at the
 * age turned in it; the first is what is left of the current year, from today.
 */
export interface PlanCalendar {
  firstAge: number;
  /** The share of a year the first row covers, above 0 and at most 1. */
  firstYearFraction: number;
}

/** Mirror of the engine's `rest_of_year_fraction`, counting `asOf` itself. */
export function restOfYearFraction(asOf = new Date()) {
  const year = asOf.getFullYear();
  const day = (y: number, m: number, d: number) => Math.round(Date.UTC(y, m, d) / 86_400_000);
  const next = day(year + 1, 0, 1);
  const daysInYear = next - day(year, 0, 1);
  const daysLeft = next - day(year, asOf.getMonth(), asOf.getDate());
  return Math.min(1, Math.max(Number.MIN_VALUE, daysLeft / daysInYear));
}

/** Mirror of the engine's `normalize_retirement_plan_ages` calendar. */
export function planCalendar(
  personal: Pick<RetirementPlan["personal"], "birthYearMonth" | "currentAge">,
  asOf = new Date(),
): PlanCalendar {
  const age = personal.birthYearMonth
    ? ageFromBirthYearMonth(personal.birthYearMonth, asOf)
    : undefined;
  const firstAge =
    personal.birthYearMonth && age !== undefined
      ? Math.max(age, ageTurnedInYear(personal.birthYearMonth, asOf) ?? age)
      : personal.currentAge;
  return { firstAge, firstYearFraction: restOfYearFraction(asOf) };
}

/** The share of a year the row at `age` covers. */
export function rowYearFraction(calendar: PlanCalendar, age: number) {
  return age <= calendar.firstAge ? calendar.firstYearFraction : 1;
}

/** Years from today to the start of the row at `age`. */
export function yearsUntilRow(calendar: PlanCalendar, age: number) {
  return age <= calendar.firstAge ? 0 : calendar.firstYearFraction + (age - calendar.firstAge - 1);
}

/** The calendar year of the row at `age`: the year that age is turned. */
export function yearOfRow(calendar: PlanCalendar, age: number, asOf = new Date()) {
  return asOf.getFullYear() + (age - calendar.firstAge);
}

/** Years from the start of the row at `from` to the start of the row at `to`. */
export function yearsBetweenRows(calendar: PlanCalendar, from: number, to: number) {
  return Math.max(0, yearsUntilRow(calendar, to) - yearsUntilRow(calendar, from));
}

export function normalizePersonalProfile(
  personal: Partial<RetirementPlan["personal"]> | undefined,
  asOf = new Date(),
): RetirementPlan["personal"] {
  const fallback = DEFAULT_RETIREMENT_PLAN.personal;
  const currentAge = Math.round(personal?.currentAge ?? fallback.currentAge);
  const birthYearMonth = personal?.birthYearMonth ?? inferBirthYearMonthFromAge(currentAge, asOf);
  const derivedAge = ageFromBirthYearMonth(birthYearMonth, asOf) ?? currentAge;
  const { firstAge } = planCalendar({ birthYearMonth, currentAge: derivedAge }, asOf);
  // A target age that falls this year or earlier means retiring now.
  const targetRetirementAge = Math.max(
    firstAge,
    Math.round(personal?.targetRetirementAge ?? fallback.targetRetirementAge),
  );
  const planningHorizonAge = Math.max(
    targetRetirementAge + 1,
    Math.round(personal?.planningHorizonAge ?? fallback.planningHorizonAge),
  );

  return {
    ...fallback,
    ...personal,
    birthYearMonth,
    currentAge: derivedAge,
    targetRetirementAge,
    planningHorizonAge,
  };
}

export function normalizeRetirementPlan(plan: RetirementPlan, asOf = new Date()): RetirementPlan {
  return {
    ...plan,
    personal: normalizePersonalProfile(plan.personal, asOf),
    expenses: normalizeExpenseBudget(plan.expenses),
    incomeStreams: plan.incomeStreams ?? [],
  };
}

export function normalizeDashboardRetirementPlan(
  plan: RetirementPlan,
  asOf = new Date(),
): RetirementPlan {
  return normalizeRetirementPlan(plan, asOf);
}

export const DEFAULT_RETIREMENT_PLAN: RetirementPlan = {
  version: "v3",
  personal: {
    currentAge: 30,
    targetRetirementAge: 50,
    planningHorizonAge: 90,
  },
  expenses: {
    items: defaultExpenseItems(),
  },
  incomeStreams: [],
  investment: {
    preRetirementAnnualReturn: 0.0577,
    retirementAnnualReturn: 0.0337,
    annualInvestmentFeeRate: 0.006,
    annualVolatility: 0.12,
    inflationRate: 0.02,
    monthlyContribution: 1000,
    contributionGrowthRate: 0.02,
  },
  tax: {
    taxableWithdrawalRate: 0.15,
    taxDeferredWithdrawalRate: 0.25,
    taxFreeWithdrawalRate: 0,
    earlyWithdrawalPenaltyRate: 0,
    earlyWithdrawalPenaltyAge: 65,
  },
  currency: "USD",
};

/** DEFAULT_RETIREMENT_PLAN with its currency placeholder set to the account's base currency. */
export function createDefaultRetirementPlan(
  baseCurrency: string,
  asOf = new Date(),
): RetirementPlan {
  return {
    ...DEFAULT_RETIREMENT_PLAN,
    personal: normalizePersonalProfile(DEFAULT_RETIREMENT_PLAN.personal, asOf),
    currency: baseCurrency,
  };
}

export function parseSettingsJson(json: string, asOf = new Date()): RetirementPlan {
  try {
    const raw = JSON.parse(json);
    const { withdrawal: _legacyWithdrawal, ...rawWithoutWithdrawal } = raw ?? {};
    const rawInvestment = raw.investment ?? {};
    const {
      expectedAnnualReturn,
      expectedReturnStdDev,
      targetAllocations,
      ...investmentWithoutLegacy
    } = rawInvestment;
    void targetAllocations;
    return {
      ...DEFAULT_RETIREMENT_PLAN,
      ...rawWithoutWithdrawal,
      version: "v3",
      personal: normalizePersonalProfile(raw.personal, asOf),
      expenses: normalizeExpenseBudget(raw.expenses ?? DEFAULT_RETIREMENT_PLAN.expenses),
      incomeStreams: raw.incomeStreams ?? DEFAULT_RETIREMENT_PLAN.incomeStreams,
      investment: {
        ...DEFAULT_RETIREMENT_PLAN.investment,
        ...investmentWithoutLegacy,
        preRetirementAnnualReturn:
          rawInvestment.preRetirementAnnualReturn ??
          expectedAnnualReturn ??
          DEFAULT_RETIREMENT_PLAN.investment.preRetirementAnnualReturn,
        retirementAnnualReturn:
          rawInvestment.retirementAnnualReturn ??
          DEFAULT_RETIREMENT_PLAN.investment.retirementAnnualReturn,
        annualInvestmentFeeRate:
          rawInvestment.annualInvestmentFeeRate ??
          DEFAULT_RETIREMENT_PLAN.investment.annualInvestmentFeeRate,
        annualVolatility:
          rawInvestment.annualVolatility ??
          expectedReturnStdDev ??
          DEFAULT_RETIREMENT_PLAN.investment.annualVolatility,
      },
      tax: raw.tax ?? DEFAULT_RETIREMENT_PLAN.tax,
    };
  } catch {
    return createDefaultRetirementPlan(DEFAULT_RETIREMENT_PLAN.currency, asOf);
  }
}
