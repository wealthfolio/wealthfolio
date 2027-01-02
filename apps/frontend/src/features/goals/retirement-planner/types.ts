// All monetary values in the user's base currency (from Wealthfolio settings)
// All rates as decimals (0.065 = 6.5%)

export interface GlidepathSettings {
  enabled: boolean;
  /** Expected annual return for the bond portion (e.g. 0.03 = 3%). */
  bondReturnRate: number;
  /** Fraction held in bonds at the FIRE date (e.g. 0.2 = 20%). */
  bondAllocationAtFire: number;
  /** Fraction held in bonds at the planning horizon (e.g. 0.5 = 50%). */
  bondAllocationAtHorizon: number;
}

export interface FireProjection {
  /** Age when portfolio first reached the FIRE target. null if target was never reached. */
  fireAge: number | null;
  fireYear: number | null;
  retirementStartAge: number | null;
  retirementStartReason?: RetirementStartReason | null;
  portfolioAtFire: number;
  /** True when withdrawal phase started with portfolio >= required capital. */
  fundedAtRetirement: boolean;
  yearByYear: YearlySnapshot[];
}

export type RetirementStartReason = "funded" | "target_age_forced";

export interface YearlySnapshot {
  age: number;
  year: number;
  /** The share of the calendar year the row covers; under 1 only for the current year. */
  yearFraction: number;
  phase: "accumulation" | "fire";
  portfolioValue: number;
  portfolioEndValue: number;
  annualContribution: number;
  annualWithdrawal: number;
  annualIncome: number;
  netWithdrawalFromPortfolio: number;
  pensionAssets: number;
  annualTaxes?: number;
  grossWithdrawal?: number;
  plannedExpenses?: number;
  fundedExpenses?: number;
  annualShortfall?: number;
}

export interface MonteCarloResult {
  successRate: number;
  /** Median age at which the FI target was genuinely reached. null for underfunded plans
   *  where fewer than 50% of simulations hit the target before the horizon. */
  medianFireAge: number | null;
  percentiles: {
    p10: number[];
    p25: number[];
    p50: number[];
    p75: number[];
    p90: number[];
  };
  ageAxis: number[];
  finalPortfolioAtHorizon: {
    p10: number;
    p25: number;
    p50: number;
    p75: number;
    p90: number;
  };
  nSimulations: number;
}

export interface AllocationHealth {
  symbol: string;
  name: string;
  currentWeight: number;
  targetWeight: number;
  drift: number;
  status: "underweight" | "overweight" | "ok";
  currentValue: number;
  daysSinceLastBuy: number | null;
}

export interface ScenarioResult {
  label: string;
  annualReturn: number;
  fireAge: number | null;
  portfolioAtHorizon: number;
  fundedAtGoalAge: boolean;
  success: boolean;
  failureAge?: number | null;
  spendingShortfallAge?: number | null;
  savingShortfallAge?: number | null;
  yearByYear: YearlySnapshot[];
}

export interface SorrScenario {
  label: string;
  returns: number[];
  portfolioPath: number[];
  finalValue: number;
  survived: boolean;
  failureAge?: number | null;
  spendingShortfallAge?: number | null;
}

export type DecisionSensitivityMap = "contribution-return" | "retirement-age-spending";

export interface DecisionSensitivityMatrix {
  rowLabel: string;
  columnLabel: string;
  rowValues: number[];
  columnValues: number[];
  rowLabels: string[];
  columnLabels: string[];
  cells: DecisionSensitivityCell[][];
  baselineRow?: number | null;
  baselineColumn?: number | null;
}

export interface DecisionSensitivityCell {
  fiAge: number | null;
  retirementStartAge: number | null;
  fundedAtGoalAge: boolean;
  shortfallAtGoalAge: number;
  portfolioAtHorizon: number;
  /** The first saving year that left a confirmed one-time bill unpaid. */
  savingShortfallAge?: number;
}

export type StressTestId =
  | "return-drag"
  | "inflation-shock"
  | "spending-shock"
  | "retire-earlier"
  | "save-less"
  | "early-crash";

export type StressCategory = "market" | "inflation" | "spending" | "timing" | "saving";

export type StressSeverity = "low" | "medium" | "high";

export interface StressOutcome {
  fiAge: number | null;
  retirementStartAge: number | null;
  fundedAtGoalAge: boolean;
  shortfallAtGoalAge: number;
  portfolioAtHorizon: number;
  failureAge?: number | null;
  spendingShortfallAge?: number | null;
  /** The first saving year that left a confirmed one-time bill unpaid. */
  savingShortfallAge?: number | null;
}

export interface StressDelta {
  fiAgeYears: number | null;
  shortfallAtGoalAge: number;
  portfolioAtHorizon: number;
}

export interface StressTestResult {
  id: StressTestId;
  label: string;
  description: string;
  category: StressCategory;
  baseline: StressOutcome;
  stressed: StressOutcome;
  delta: StressDelta;
  severity: StressSeverity;
}

// ─── Retirement Plan Types ──────────────────────────────────────────────────

export interface RetirementPlan {
  version: "v3";
  personal: PersonalProfile;
  expenses: ExpenseBudget;
  incomeStreams: RetirementIncomeStream[];
  investment: InvestmentAssumptions;
  tax?: TaxProfile;
  currency: string;
}

export interface PersonalProfile {
  birthYearMonth?: string;
  currentAge: number;
  targetRetirementAge: number;
  planningHorizonAge: number;
  currentAnnualSalary?: number;
  salaryGrowthRate?: number;
}

export interface ExpenseBudget {
  items: ExpenseItem[];
}

export interface ExpenseItem {
  id: string;
  label: string;
  monthlyAmount: number;
  inflationRate?: number;
  startAge?: number;
  endAge?: number;
  essential?: boolean;
  /**
   * Set once the user has confirmed a one-time amount is paid at its own age, retired
   * or not. Absent or false: it counts in retirement only, as before.
   */
  appliesWhileSaving?: boolean;
}

export interface RetirementIncomeStream {
  id: string;
  label: string;
  streamType: "db" | "dc";
  startAge: number;
  /** The first age ordinary income no longer pays. A fund stops by its own payout rules. */
  endAge?: number;
  adjustForInflation: boolean;
  annualGrowthRate?: number;
  monthlyAmount?: number;
  linkedAccountId?: string;
  currentValue?: number;
  monthlyContribution?: number;
  accumulationReturn?: number;
  /** Annual draw rate applied to the projected fund balance once payouts start. */
  payoutRate?: number;
  /** What happens to the fund at startAge. Absent means "annuity". */
  payoutMode?: PayoutMode;
  /** Annual return the balance still invested earns during a drawdown payout phase. */
  postPayoutReturn?: number;
  /** As on an expense item. Never set on a fund or on income that repeats. */
  appliesWhileSaving?: boolean;
}

export type PayoutMode = "annuity" | "drawdown";

export interface InvestmentAssumptions {
  preRetirementAnnualReturn: number;
  retirementAnnualReturn: number;
  annualInvestmentFeeRate: number;
  annualVolatility: number;
  inflationRate: number;
  monthlyContribution: number;
  contributionGrowthRate: number;
  glidePath?: GlidepathSettings;
}

export interface TaxProfile {
  taxableWithdrawalRate: number;
  taxDeferredWithdrawalRate: number;
  taxFreeWithdrawalRate: number;
  earlyWithdrawalPenaltyRate?: number;
  earlyWithdrawalPenaltyAge?: number;
  countryCode?: string;
  withdrawalBuckets?: TaxBucketBalances;
}

export interface TaxBucketBalances {
  taxable: number;
  taxDeferred: number;
  taxFree: number;
}
