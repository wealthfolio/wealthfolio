import i18next, { type TFunction } from "i18next";
import { DEFAULT_DC_PAYOUT_ESTIMATE_RATE } from "./constants";
import { activeExpenseItems, isOneTime, overBeforeRetirementLabel } from "./expense-items";
import { rowYearFraction, yearsUntilRow, type PlanCalendar } from "./plan-adapter";
import type { RetirementStreamPayment, RetirementTrajectoryPoint } from "@/lib/types";
import type { RetirementIncomeStream, RetirementPlan } from "../types";

export type PlannerMode = "fire" | "traditional";

export function modeLabel(mode: PlannerMode, t: TFunction = i18next.t) {
  return {
    coast: t("goals:dashboard.milestone.coast_fire"),
    budgetAt: t("goals:guide.overview.coverage_title"),
    prefix: mode === "fire" ? "FIRE" : t("goals:type.retirement"),
  };
}

export function boundedInflationFactor(rate: number, years: number) {
  return Math.max(0.01, Math.pow(1 + rate, Math.max(0, years)));
}

/** Mirror of the engine's `net_annual_return`: the fee comes off the assumption. */
export function netAnnualReturn(grossReturn: number, annualFeeRate: number) {
  return Math.max(-0.99, grossReturn - annualFeeRate);
}

/**
 * Mirror of the engine's `plan_accumulation_return`, and the rate a fund with no
 * `accumulationReturn` of its own grows at. The plan's stated return is gross of
 * the investment fee everywhere the engine consumes it.
 */
export function planAccumulationReturn(plan: RetirementPlan) {
  return netAnnualReturn(
    plan.investment.preRetirementAnnualReturn,
    plan.investment.annualInvestmentFeeRate,
  );
}

/** Mirror of the engine's `plan_retirement_return`. */
export function planRetirementReturn(plan: RetirementPlan) {
  return netAnnualReturn(
    plan.investment.retirementAnnualReturn,
    plan.investment.annualInvestmentFeeRate,
  );
}

/**
 * The return a drawdown fund's remaining balance earns during its payout phase, and
 * the rate a fund with no `postPayoutReturn` of its own draws against. Showing the
 * gross assumption instead would make touching the control save a higher number than
 * the projection had been using.
 */
export function payoutPhaseReturn(
  stream: Pick<RetirementIncomeStream, "postPayoutReturn">,
  plan: RetirementPlan,
) {
  return stream.postPayoutReturn ?? planRetirementReturn(plan);
}

export function projectedAnnualExpenseNominalAtAge(
  plan: RetirementPlan,
  age: number,
  calendar: PlanCalendar,
) {
  const yearsFromNow = yearsUntilRow(calendar, age);
  return activeExpenseItems(plan.expenses, age).reduce((sum, item) => {
    const rate = item.inflationRate ?? plan.investment.inflationRate;
    return sum + item.monthlyAmount * 12 * Math.pow(1 + rate, yearsFromNow);
  }, 0);
}

/** Mirror of the engine's `return_for_fraction`. */
function returnForFraction(annualReturn: number, yearFraction: number) {
  if (yearFraction >= 1 || !Number.isFinite(annualReturn)) return annualReturn;
  return Math.pow(Math.max(0, 1 + annualReturn), yearFraction) - 1;
}

/** Mirror of the engine's `end_of_year_value_of_monthly_contributions`. */
function endOfYearValueOfMonthlyContributions(
  monthlyAmount: number,
  annualReturn: number,
  yearFraction: number,
) {
  if (monthlyAmount <= 0 || !Number.isFinite(monthlyAmount)) return 0;
  const monthlyGrowth = Math.pow(Math.max(0.01, 1 + annualReturn), 1 / 12);
  const monthlyReturn = monthlyGrowth - 1;
  const valueOfWholeMonths = (wholeMonths: number) =>
    Math.abs(monthlyReturn) <= 1e-9
      ? monthlyAmount * wholeMonths
      : (monthlyAmount * (Math.pow(monthlyGrowth, wholeMonths) - 1)) / monthlyReturn;
  if (yearFraction >= 1) return valueOfWholeMonths(12);
  // What is left of a month after the last whole one is paid at the end of the row.
  const months = 12 * Math.max(0, yearFraction);
  const wholeMonths = Math.floor(months);
  const partMonth = months - wholeMonths;
  return (
    valueOfWholeMonths(wholeMonths) * Math.pow(monthlyGrowth, partMonth) + monthlyAmount * partMonth
  );
}

/** Mirror of the engine's `resolve_plan_dc_payouts`, row by row like the projection. */
function projectedDcMonthlyPayout(
  stream: RetirementIncomeStream,
  calendar: PlanCalendar,
  retirementAge: number,
  defaultAccumulationReturn: number,
) {
  const payoutRate = Math.max(0, stream.payoutRate ?? DEFAULT_DC_PAYOUT_ESTIMATE_RATE);
  if (stream.startAge <= calendar.firstAge) {
    const fallback = (Math.max(0, stream.currentValue ?? 0) * payoutRate) / 12;
    return Math.max(0, stream.monthlyAmount ?? fallback);
  }
  const r = Math.max(-0.99, stream.accumulationReturn ?? defaultAccumulationReturn);
  const monthly = stream.monthlyContribution ?? 0;
  let balance = stream.currentValue ?? 0;
  for (let age = calendar.firstAge; age < stream.startAge; age += 1) {
    const yearFraction = rowYearFraction(calendar, age);
    const contributions =
      age < retirementAge ? endOfYearValueOfMonthlyContributions(monthly, r, yearFraction) : 0;
    balance = balance * (1 + returnForFraction(r, yearFraction)) + contributions;
  }
  return (balance * payoutRate) / 12;
}

/** What the streams paying in a projected year pay between them, as core lists them. */
export function streamIncomeAtPoint(point: { incomeByStream?: RetirementStreamPayment[] }) {
  return (point.incomeByStream ?? []).reduce((sum, payment) => sum + payment.amount, 0);
}

/**
 * A projected row's flow as a full year's rate. The first row covers only what is left
 * of the current year, so its contributions, income and spending are that part.
 */
export function annualizeRowFlow(value: number, row: { yearFraction?: number }): number;
export function annualizeRowFlow(
  value: number | undefined,
  row: { yearFraction?: number },
): number | undefined;
export function annualizeRowFlow(value: number | undefined, row: { yearFraction?: number }) {
  if (value === undefined) return undefined;
  const fraction = row.yearFraction ?? 1;
  return fraction > 0 && fraction < 1 ? value / fraction : value;
}

/**
 * A projected row with its flows as a full year's rates, for what shows a year's
 * amounts. Only the first row can cover less than a year. A row with a one-time amount
 * dated in it keeps its totals as settled: that amount is paid whole, so they cannot be
 * scaled up. What each repeating stream pays is still listed for a full year.
 */
export function rowAsFullYear(
  plan: RetirementPlan,
  row: RetirementTrajectoryPoint,
): RetirementTrajectoryPoint {
  const fraction = row.yearFraction ?? 1;
  if (!(fraction > 0 && fraction < 1)) return row;
  const oneTimeStreamIds = new Set(
    plan.incomeStreams
      .filter(
        (stream) =>
          stream.startAge === row.age &&
          isOneTime({ startAge: stream.startAge, endAge: incomeEndAge(stream) }),
      )
      .map((stream) => stream.id),
  );
  const incomeByStream = row.incomeByStream?.map((payment) =>
    oneTimeStreamIds.has(payment.streamId)
      ? payment
      : { ...payment, amount: annualizeRowFlow(payment.amount, row) },
  );
  const oneTimeDated =
    oneTimeStreamIds.size > 0 || activeExpenseItems(plan.expenses, row.age).some(isOneTime);
  if (oneTimeDated) return { ...row, incomeByStream };
  return {
    ...row,
    annualExpenses: annualizeRowFlow(row.annualExpenses, row),
    annualIncome: annualizeRowFlow(row.annualIncome, row),
    netWithdrawalFromPortfolio: annualizeRowFlow(row.netWithdrawalFromPortfolio, row),
    plannedExpenses: annualizeRowFlow(row.plannedExpenses, row),
    fundedExpenses: annualizeRowFlow(row.fundedExpenses, row),
    grossWithdrawal: annualizeRowFlow(row.grossWithdrawal, row),
    annualTaxes: annualizeRowFlow(row.annualTaxes, row),
    annualShortfall: annualizeRowFlow(row.annualShortfall, row),
    incomeByStream,
  };
}

export function incomeStreamMonthlyAmount(
  plan: RetirementPlan,
  stream: RetirementIncomeStream,
  calendar: PlanCalendar,
) {
  if (stream.streamType === "dc") {
    return projectedDcMonthlyPayout(
      stream,
      calendar,
      plan.personal.targetRetirementAge,
      planAccumulationReturn(plan),
    );
  }
  return stream.monthlyAmount ?? 0;
}

export function incomeAgeRangeLabel(
  stream: RetirementIncomeStream,
  horizonAge: number,
  t: TFunction = i18next.t,
) {
  const endAge = incomeEndAge(stream);
  if (isOneTime({ startAge: stream.startAge, endAge })) {
    return t("goals:sidebar.once_at_age", { age: stream.startAge });
  }
  return t("goals:dashboard.coverage.age_range", {
    start: stream.startAge,
    end: endAge ?? horizonAge,
  });
}

/** Ordinary income stops at its end age. A fund stops by its own payout rules. */
export function incomeEndAge(stream: RetirementIncomeStream) {
  return stream.streamType === "dc" ? undefined : stream.endAge;
}

export function isIncomeActiveAtAge(stream: RetirementIncomeStream, age: number) {
  const endAge = incomeEndAge(stream);
  return age >= stream.startAge && (endAge === undefined || age < endAge);
}

export function coverageTimingLabel(
  isActive: boolean,
  startAge: number | undefined,
  endAge: number | undefined,
  age: number,
  countedWhileSaving = false,
  t: TFunction = i18next.t,
  retirementAge = age,
) {
  if (isActive) return null;
  if (startAge !== undefined && age < startAge)
    return t("goals:dashboard.coverage.starts_at", { age: startAge });
  // An item over before retirement started is read only if it is a one-time amount
  // the plan counts at its own age. One that ended later is simply over.
  if (endAge !== undefined && endAge <= retirementAge)
    return overBeforeRetirementLabel(countedWhileSaving, t);
  return t("goals:dashboard.coverage.not_active");
}

interface CoverageChartSource {
  age: number;
  phase: string;
  annualIncome: number;
  netWithdrawalFromPortfolio: number;
  plannedExpenses?: number;
  fundedExpenses?: number;
  annualShortfall?: number;
  annualTaxes?: number;
  incomeByStream?: RetirementStreamPayment[];
}

/**
 * The first age on the coverage chart: the goal age, or the first working year that
 * settled a confirmed one-time bill when that comes sooner. A receipt alone is not
 * spending to cover.
 */
export function coverageChartStartAge(
  trajectory: Pick<CoverageChartSource, "age" | "phase" | "plannedExpenses">[],
  goalAge: number,
) {
  const firstBillAge = trajectory.find(
    (point) => point.phase !== "fire" && (point.plannedExpenses ?? 0) > 0,
  )?.age;
  return Math.min(goalAge, firstBillAge ?? goalAge);
}

/**
 * One year of the coverage chart, in that year's money.
 *
 * A retirement year is the engine's own. A year still waiting to be funded, at or after
 * the goal age, shows what retiring would cost against what is there to pay it. A
 * working year before the goal age shows only what it really settled: a confirmed
 * one-time bill, the receipts that paid it and what was drawn for the rest. A bill a
 * waiting year left unpaid stays unpaid in its budget.
 */
export function coverageChartYear(
  plan: RetirementPlan,
  point: CoverageChartSource,
  calendar: PlanCalendar,
) {
  const drawn = Math.max(0, point.netWithdrawalFromPortfolio);
  let planned: number;
  let incomeAvailable: number;
  let unpaid: number | undefined;
  if (point.phase === "fire") {
    planned =
      point.plannedExpenses ?? projectedAnnualExpenseNominalAtAge(plan, point.age, calendar);
    incomeAvailable = point.annualIncome;
    unpaid = point.annualShortfall;
  } else if (point.age >= plan.personal.targetRetirementAge) {
    planned = projectedAnnualExpenseNominalAtAge(plan, point.age, calendar);
    // Income that retiring would bring did not pay a bill this year left unpaid.
    incomeAvailable = Math.min(
      streamIncomeAtPoint(point),
      planned - drawn - (point.annualShortfall ?? 0),
    );
  } else {
    planned = point.plannedExpenses ?? 0;
    incomeAvailable = (point.fundedExpenses ?? 0) - drawn;
    unpaid = point.annualShortfall;
  }
  const plannedSpending = Math.max(0, planned);
  const retirementIncome = Math.min(plannedSpending, Math.max(0, incomeAvailable));
  const portfolioWithdrawal = Math.min(plannedSpending - retirementIncome, drawn);
  return {
    plannedSpending,
    retirementIncome,
    portfolioWithdrawal,
    shortfall: Math.max(0, unpaid ?? plannedSpending - retirementIncome - portfolioWithdrawal),
    taxes: Math.max(0, point.annualTaxes ?? 0),
  };
}

interface CoverageSnapshotLike {
  phase?: string;
  plannedExpenses?: number;
  annualExpenses?: number;
  annualIncome?: number;
  netWithdrawalFromPortfolio?: number;
  grossWithdrawal?: number;
  annualTaxes?: number;
}

interface CoverageAnnualNominalValuesInput {
  snapshot?: CoverageSnapshotLike;
  totalMonthlyBudget: number;
  fallbackMonthlyIncome: number;
  effectiveTaxRate: number;
}

export interface CoverageAnnualNominalValues {
  annualSpendingNominal: number;
  annualIncomeNominal: number;
  annualPortfolioGapNominal: number;
  annualGrossWithdrawalNominal: number;
  annualEstimatedTaxesNominal: number;
}

export function resolveCoverageAnnualNominalValues({
  snapshot,
  totalMonthlyBudget,
  fallbackMonthlyIncome,
  effectiveTaxRate,
}: CoverageAnnualNominalValuesInput): CoverageAnnualNominalValues {
  // A saving year's own figures are a confirmed one-time amount it settled, not the
  // budget this card is about.
  const snapshotSpending =
    snapshot?.phase === "fire" ? (snapshot.plannedExpenses ?? snapshot.annualExpenses) : undefined;
  const snapshotIncome = snapshot?.phase === "fire" ? snapshot.annualIncome : undefined;
  // Zero while still accumulating: a plan that never retires draws nothing for it.
  const snapshotPortfolioGap =
    snapshot && snapshot.phase !== "fire" ? 0 : snapshot?.netWithdrawalFromPortfolio;
  const snapshotGrossWithdrawal = snapshot?.phase === "fire" ? snapshot.grossWithdrawal : undefined;
  const snapshotTaxes = snapshot?.phase === "fire" ? snapshot.annualTaxes : undefined;

  const annualSpendingNominal = snapshotSpending ?? totalMonthlyBudget * 12;
  const annualIncomeNominal = snapshotIncome ?? fallbackMonthlyIncome * 12;
  const annualPortfolioGapNominal =
    snapshotPortfolioGap ?? Math.max(0, annualSpendingNominal - annualIncomeNominal);
  const annualGrossWithdrawalNominal =
    snapshotGrossWithdrawal ??
    (effectiveTaxRate > 0
      ? annualPortfolioGapNominal / Math.max(0.01, 1 - effectiveTaxRate)
      : annualPortfolioGapNominal);
  const annualEstimatedTaxesNominal =
    snapshotTaxes ?? Math.max(0, annualGrossWithdrawalNominal - annualPortfolioGapNominal);

  return {
    annualSpendingNominal,
    annualIncomeNominal,
    annualPortfolioGapNominal,
    annualGrossWithdrawalNominal,
    annualEstimatedTaxesNominal,
  };
}

export function resolveFundedProgress(
  backendProgress: number | null | undefined,
  portfolioNow: number,
  targetTodayAtGoal: number,
) {
  const progress =
    backendProgress ?? (targetTodayAtGoal > 0 ? portfolioNow / targetTodayAtGoal : 0);
  return Math.min(Math.max(progress, 0), 1);
}

interface PortfolioDrawRateInput {
  requiredCapitalReachable: boolean;
  portfolioValueAtAge: number | null | undefined;
  grossWithdrawalAtAge: number | null | undefined;
  annualIncomeAtAge: number;
  annualSpendingAtAge: number;
  portfolioEndAtAge: number | null | undefined;
}

export function resolvePortfolioDrawRate({
  requiredCapitalReachable,
  portfolioValueAtAge,
  grossWithdrawalAtAge,
  annualIncomeAtAge,
  annualSpendingAtAge,
  portfolioEndAtAge,
}: PortfolioDrawRateInput) {
  const portfolioValue = portfolioValueAtAge ?? 0;
  const grossWithdrawal = grossWithdrawalAtAge ?? 0;
  const portfolioEnd = portfolioEndAtAge ?? portfolioValue;

  if (!requiredCapitalReachable) return null;
  if (portfolioValue <= 0 || grossWithdrawal <= 0) return null;
  if (annualSpendingAtAge > 0 && annualIncomeAtAge >= annualSpendingAtAge * 0.95) return null;
  if (portfolioEnd <= 0) return null;

  return grossWithdrawal / portfolioValue;
}

export type ReadinessTone = "good" | "watch" | "bad";

interface RetirementOverviewLike {
  status?: string;
  requiredCapitalReachable?: boolean;
  successStatus?: string;
  failureAge?: number | null;
  spendingShortfallAge?: number | null;
  savingShortfallAge?: number | null;
  incomeStreamExhaustion?: { label: string; exhaustedAge: number }[] | null;
}

interface DeriveRetirementReadinessInput {
  overview?: RetirementOverviewLike | null;
  plannerMode: "fire" | "traditional";
  isFinanciallyIndependent: boolean;
  effectiveFiAge: number | null;
  desiredAge: number;
  horizonAge: number;
}

export interface RetirementReadiness {
  tone: ReadinessTone;
  problem:
    | "loading"
    | "status-only"
    | "unreachable-target"
    | "spending-gap"
    | "bill-unpaid"
    | "portfolio-depletion"
    | "fund-exhaustion"
    | "on-track"
    | "late"
    | "not-reachable";
  body: string | null;
}

/** The first drawdown fund to run out, which is the one worth naming. */
function earliestFundExhaustion(overview: RetirementOverviewLike) {
  return (overview.incomeStreamExhaustion ?? []).reduce<{
    label: string;
    exhaustedAge: number;
  } | null>(
    (earliest, entry) =>
      earliest && earliest.exhaustedAge <= entry.exhaustedAge ? earliest : entry,
    null,
  );
}

function deriveRetirementGuidance(
  {
    overview,
    plannerMode,
    isFinanciallyIndependent,
    effectiveFiAge,
    desiredAge,
    horizonAge,
  }: DeriveRetirementReadinessInput,
  t: TFunction = i18next.t,
): RetirementReadiness {
  if (!overview) {
    return { tone: "watch", problem: "loading", body: null };
  }

  if (overview.requiredCapitalReachable === false) {
    return {
      tone: "bad",
      problem: "unreachable-target",
      body: t("goals:dashboard.guidance.unavailable"),
    };
  }

  if (overview.failureAge != null || overview.successStatus === "depleted") {
    return {
      tone: "bad",
      problem: "portfolio-depletion",
      body: t("goals:dashboard.guidance.depleted", { age: overview.failureAge ?? horizonAge }),
    };
  }

  if (overview.spendingShortfallAge != null) {
    return {
      tone: "watch",
      problem: "spending-gap",
      body: t("goals:dashboard.guidance.gap", { age: overview.spendingShortfallAge }),
    };
  }

  if (overview.savingShortfallAge != null) {
    return {
      // The bill is still the thing to name on a plan that is off track for its timing.
      tone: overview.status === "off_track" ? "bad" : "watch",
      problem: "bill-unpaid",
      body: t("goals:dashboard.guidance.bill", { age: overview.savingShortfallAge }),
    };
  }

  const exhaustion = earliestFundExhaustion(overview);
  if (exhaustion) {
    return {
      tone: "watch",
      problem: "fund-exhaustion",
      body: t("goals:dashboard.guidance.fund", {
        label: exhaustion.label,
        age: exhaustion.exhaustedAge,
      }),
    };
  }

  if (plannerMode === "traditional") {
    if (overview.successStatus === "shortfall") {
      return {
        tone: "watch",
        problem: "spending-gap",
        body: t("goals:dashboard.guidance.shortfall"),
      };
    }
    return { tone: "good", problem: "on-track", body: null };
  }

  if (isFinanciallyIndependent) {
    return {
      tone: "good",
      problem: "on-track",
      body: t("goals:dashboard.guidance.reached"),
    };
  }

  if (effectiveFiAge == null) {
    return {
      tone: "bad",
      problem: "not-reachable",
      body: t("goals:dashboard.guidance.not_reached", { age: horizonAge }),
    };
  }

  if (effectiveFiAge <= desiredAge) {
    return { tone: "good", problem: "on-track", body: null };
  }

  const yearsLate = effectiveFiAge - desiredAge;
  return {
    tone: yearsLate <= 3 ? "watch" : "bad",
    problem: "late",
    body: t("goals:dashboard.guidance.late", { count: yearsLate }),
  };
}

/** Overall health belongs to the backend; this module only formats its explanation. */
export function deriveRetirementReadiness(
  input: DeriveRetirementReadinessInput,
  t: TFunction = i18next.t,
): RetirementReadiness {
  const guidance = deriveRetirementGuidance(input, t);
  const status = input.overview?.status;
  if (!status) return guidance;
  const tone: ReadinessTone =
    status === "achieved" || status === "on_track"
      ? "good"
      : status === "at_risk"
        ? "watch"
        : "bad";
  if (tone !== guidance.tone) {
    // An incompatible local explanation isn't evidence of an unavailable target.
    return { tone, problem: "status-only", body: null };
  }
  return { ...guidance, tone };
}
