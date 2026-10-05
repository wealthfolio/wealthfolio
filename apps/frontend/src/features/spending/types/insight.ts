import type { BudgetGroup, PaceStatus } from "./budget";
import type { CategoryBreakdownRow } from "./report";
import type { PayeeSummary } from "./payee";

export type CompareMode = "prior" | "year_over_year";

export interface SpendingInsightRequest {
  startDate: string; // RFC3339, inclusive
  endDate: string; // RFC3339, inclusive
  compareStartDate?: string; // RFC3339, inclusive
  compareEndDate?: string; // RFC3339, inclusive
  accountIds?: string[];
  /** Filters what was spent and received, not the budgets. */
  payeeIds?: string[];
  compare?: CompareMode;
}

export interface PeriodMeta {
  start: string; // RFC3339
  end: string; // RFC3339
  /** `YYYY-MM` keys covering [start, end], inclusive on both bounds. */
  months: string[];
  dayCount: number;
}

export type AmountSource = "default" | "override" | "prorated" | "prorated_override";

export interface MonthlyAmount {
  month: string; // YYYY-MM
  /** Effective amount contributed to the period total (post-proration). */
  amount: number;
  /** Full monthly budget for that month (un-prorated). */
  fullMonthlyAmount: number;
  source: AmountSource;
}

export interface AmountBlock {
  total: number;
  monthlyBreakdown: MonthlyAmount[];
}

export type HealthStatus = "on_track" | "approaching" | "over" | "cashflow_negative";

export interface PaceState {
  /** Trailing-7-day average of flexible daily spend (once-a-month bills excluded). */
  dailyAvg: number;
  daysElapsed: number;
  daysRemaining: number;
  /** Σ fixed max(spent, budget) + flexible spent + dailyAvg × daysRemaining. */
  projectedSpend: number;
  /** Fixed budgets past their due day + flexible budget along the pace curve. */
  expectedSpendToDate: number;
  fixedExpectedToDate: number;
  flexibleExpectedToDate: number;
  projectionReliable: boolean;
  /** The window's on-track status — the same rule as the budget card. */
  status: PaceStatus;
}

export interface Headline {
  spent: number;
  income: number;
  /** Outflow set aside into the Savings taxonomy; excluded from `spent`. */
  saved: number;
  /** Money brought back from savings; `netCashflow = income - spent - saved + fromSavings`. */
  fromSavings?: number;
  netCashflow: number;
  /** Σ groups.budget + Σ groups.buffer. */
  budget: number;
  /**
   * Any month of the window has a spending target or buffer. `budget` can be
   * zero with a plan: a bill due outside the window counts nothing in it.
   */
  hasPlan?: boolean;
  remaining: number;
  priorSpent: number;
  /** `null` when prior_spent is zero — UI renders "—". */
  deltaVsPriorPct: number | null;
  pace: PaceState;
  status: HealthStatus;
}

export interface CategoryInsight {
  taxonomyId: string;
  categoryId: string;
  name: string;
  color: string | null;
  icon: string | null;
  parentId: string | null;
  budget: AmountBlock;
  spent: number;
  priorSpent: number;
  deltaVsPriorPct: number | null;
  remaining: number;
  overspent: boolean;
  pctOfTotalSpent: number | null;
  txnCount: number;
}

export interface GroupInsight {
  group: BudgetGroup;
  budget: AmountBlock;
  buffer: AmountBlock;
  spent: number;
  priorSpent: number;
  deltaVsPriorPct: number | null;
  remaining: number;
  overspent: boolean;
  pctOfTotalSpent: number | null;
  categories: CategoryInsight[];
}

export interface UncategorizedBucket {
  spent: number;
  priorSpent: number;
  deltaVsPriorPct: number | null;
  pctOfTotalSpent: number | null;
  txnCount: number;
}

export interface DayBucket {
  date: string; // YYYY-MM-DD
  spent: number;
  income: number;
}

export interface DayCategoryBucket {
  date: string; // YYYY-MM-DD
  taxonomyId: string;
  categoryId: string;
  amount: number;
  count: number;
}

export interface MonthBucket {
  month: string; // YYYY-MM
  spent: number;
  income: number;
  saved: number;
  fromSavings?: number;
}

export interface PayeeTotal {
  amount: number;
  count: number;
}

export interface PayeeInsight extends PayeeTotal {
  payee: PayeeSummary;
}

/** The three parts add up to the headline of their direction. */
export interface TopPayees {
  top: PayeeInsight[];
  other: PayeeTotal;
  otherPayees: number;
  unassigned: PayeeTotal;
}

export interface SpendingInsight {
  period: PeriodMeta;
  prior: PeriodMeta;
  /**
   * Report/target currency. All monetary fields below are denominated in
   * this currency: per-activity native amounts are FX-converted at
   * `period.end` (snapshot-date convention, matches net_worth + holdings).
   */
  currency: string;
  /**
   * Currencies (other than `currency`) observed on contributing activities,
   * sorted alphabetically. Empty when every counted activity was already
   * in `currency`. UI can show a "totals FX-converted using rates from
   * <period.end>" notice when this is non-empty.
   */
  foreignCurrencies?: string[];
  /**
   * Per-currency outflow totals in activities' *native* units, before FX.
   * Lets the UI render "source: €1,200 EUR" hints for single-foreign-
   * currency reports, or a per-currency breakdown for multi-currency
   * ones. Excludes `currency`.
   */
  nativeOutflowByCurrency?: Record<string, number>;
  headline: Headline;
  groups: GroupInsight[];
  uncategorized: UncategorizedBucket;
  incomeBreakdown: CategoryBreakdownRow[];
  savingsBreakdown: CategoryBreakdownRow[];
  /** Adds up to `headline.spent`. */
  spendingPayees?: TopPayees;
  /** Adds up to `headline.income`. */
  incomePayees?: TopPayees;
  byDay: DayBucket[];
  byDayByCategory: DayCategoryBucket[];
  byMonth: MonthBucket[];
}
