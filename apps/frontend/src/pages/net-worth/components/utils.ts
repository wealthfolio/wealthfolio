import type { CategoryAllocation, NetWorthHistoryPoint, TaxonomyAllocation } from "@/lib/types";
import type { FormattingApi } from "@wealthfolio/ui";

// The net-worth line: the theme's --net-worth colour (Classic's is gold), at 3:1
// or more on the page and cards, and neither gain nor loss (value numbers use
// green/red tones).
export const THEME_COLOR = "var(--net-worth)";
export const THEME_COLOR_LIGHT = "color-mix(in oklab, var(--net-worth) 12%, transparent)";

/** The net-worth colour at the given strength over transparent, for tints. */
export function themeColorTint(percent: number): string {
  return `color-mix(in oklab, ${THEME_COLOR} ${percent}%, transparent)`;
}

/** Text tone for a signed value: gain or loss, muted when flat. */
export function toneClass(value: number): string {
  if (Math.abs(value) < 0.005) return "text-muted-foreground/60";
  return value > 0 ? "text-gain" : "text-loss";
}

/** Fill color for bars/meters: gain for positive/zero, loss for negative. */
export function toneColor(value: number): string {
  return value < -0.005 ? "var(--loss)" : "var(--gain)";
}

/** Softened semantic fill for chart bars/areas (dimmer than the text tone). */
export function toneFill(value: number): string {
  const base = value < -0.005 ? "var(--loss)" : "var(--gain)";
  return `color-mix(in srgb, ${base} 60%, transparent)`;
}

export interface BreakdownEntry {
  category: string;
  name: string;
  value: number;
  assetId?: string;
  /** First day the row carried a balance (YYYY-MM-DD), when the backend knows it. */
  firstValueDate?: string;
  children?: BreakdownEntry[];
}

/** A breakdown row selected for the detail drawer. */
/** History key prefix the backend gives a credit card's balance (`CREDIT_CARD:<accountId>`). */
export const CREDIT_CARD_KEY_PREFIX = "CREDIT_CARD:";
/** Money borrowed in an investment or cash account (margin, line of credit). */
export const BORROWING_KEY_PREFIX = "BORROWING:";

/**
 * The account behind a credit-card or borrowing liability key, or null for a loan or
 * other liability asset. Borrowing keys may end in `:<currency>`.
 */
export function liabilityAccountId(key: string): string | null {
  const prefix = [CREDIT_CARD_KEY_PREFIX, BORROWING_KEY_PREFIX].find((p) => key.startsWith(p));
  if (!prefix) return null;
  return key.slice(prefix.length).split(":")[0] || null;
}
const CASH_ACCOUNT_KEY_PREFIX = "CASH:";
const CASH_CLASS_ID = "CASH";
/** The part of the Cash class the backend counts account cash as. */
const ACCOUNT_CASH_CATEGORY_ID = "CASH_BANK_DEPOSITS";

/**
 * Whether a cash row is an account's whole balance (`CASH:<accountId>`). Without a
 * stored valuation the backend sends a row per currency (`CASH:<accountId>:<currency>`).
 */
export function isWholeAccountCash(assetId?: string): boolean {
  return (
    !!assetId?.startsWith(CASH_ACCOUNT_KEY_PREFIX) &&
    !assetId.slice(CASH_ACCOUNT_KEY_PREFIX.length).includes(":")
  );
}

/** Only Net Worth cash breakdown keys identify accounts instead of assets. */
export function categoryItemDetailPath(category: string, assetId?: string): string | null {
  if (!assetId) return null;
  if (category === "cash" && assetId.startsWith(CASH_ACCOUNT_KEY_PREFIX)) {
    const accountId = assetId.slice(CASH_ACCOUNT_KEY_PREFIX.length).split(":")[0];
    return accountId ? `/accounts/${encodeURIComponent(accountId)}` : null;
  }
  return `/holdings/${encodeURIComponent(assetId)}`;
}

/**
 * Where a liability's own page is: the account for a credit card, the asset
 * page for a loan or other liability.
 */
export function liabilityDetailPath(key: string): string {
  const accountId = liabilityAccountId(key);
  return accountId
    ? `/accounts/${encodeURIComponent(accountId)}`
    : `/holdings/${encodeURIComponent(key)}`;
}

export interface SelectedCategory {
  /** History/breakdown key: the category key for assets, the assetId for liabilities. */
  key: string;
  name: string;
  value: number;
  isLiability: boolean;
  isInvestment: boolean;
  /** One account's share of the investments; `name` is then the account's. */
  accountId?: string;
  firstValueDate?: string;
  children: BreakdownEntry[];
}

export interface ParsedNetWorth {
  netWorth: number;
  assets: { total: number; breakdown: BreakdownEntry[] };
  liabilities: { total: number; breakdown: BreakdownEntry[] };
}

/**
 * The Asset-Classes allocation counts account cash as a "Cash" class, but net
 * worth tracks Cash as its own breakdown row. Drop account cash (and rescale
 * the remaining percentages) so the Investments drawer reflects the investment
 * portfolio and matches the Investments row value. The other parts of the Cash
 * class are securities, such as money market funds, and become rows of their own:
 * localize the allocation first, as some are named after their class.
 */
export function investmentAllocation(
  allocation?: TaxonomyAllocation,
): TaxonomyAllocation | undefined {
  if (!allocation) return undefined;
  const kept = allocation.categories
    .flatMap((category) =>
      // Account cash is always a child, so without one it is all securities.
      category.categoryId === CASH_CLASS_ID && category.children?.length
        ? category.children.filter((child) => child.categoryId !== ACCOUNT_CASH_CATEGORY_ID)
        : category,
    )
    .sort((a, b) => b.value - a.value);
  const total = kept.reduce((sum, category) => sum + category.value, 0);
  const rescale = (categories: CategoryAllocation[]): CategoryAllocation[] =>
    categories.map((category) => ({
      ...category,
      percentage: total > 0 ? (category.value / total) * 100 : 0,
      children: category.children ? rescale(category.children) : category.children,
    }));
  return { ...allocation, categories: rescale(kept) };
}

export interface ParsedHistoryPoint {
  date: string;
  netWorth: number;
  totalAssets: number;
  totalLiabilities: number;
  portfolioValue: number;
  alternativeAssetsValue: number;
  netContribution: number;
  /** Per-category / per-liability value at this date (keys match the breakdown rows). */
  breakdown: Record<string, number>;
}

const num = (value: number | undefined | null): number =>
  value != null && Number.isFinite(value) ? value : 0;

/** Parse the raw history response, treating missing or non-finite values as zero. */
export function parseHistory(history: NetWorthHistoryPoint[] | undefined): ParsedHistoryPoint[] {
  if (!history || history.some((point) => point.valueStatus && point.valueStatus !== "complete"))
    return [];
  return history.map((point) => {
    const breakdown: Record<string, number> = {};
    for (const [key, value] of Object.entries(point.breakdown ?? {})) {
      breakdown[key] = num(value);
    }
    return {
      date: point.date,
      netWorth: num(point.netWorth),
      totalAssets: num(point.totalAssets),
      totalLiabilities: num(point.totalLiabilities),
      portfolioValue: num(point.portfolioValue),
      alternativeAssetsValue: num(point.alternativeAssetsValue),
      netContribution: num(point.netContribution),
      breakdown,
    };
  });
}

/** Series of values for a breakdown key across the history (forward-filled by the backend). */
export function seriesFor(history: ParsedHistoryPoint[], key: string): number[] {
  return history.map((point) => point.breakdown[key] ?? 0);
}

export interface Change {
  amount: number;
  /** Ratio (0.145 = 14.5%), or null when the range starts with no usable baseline. */
  percent: number | null;
  /**
   * The row had no usable baseline but ends holding a real value, so it was added
   * during the range. Derived from the raw series rather than `amount`, because
   * liability amounts are sign-inverted and a new debt yields a negative amount.
   */
  isNew: boolean;
}

/**
 * A starting value below this counts as "no baseline" rather than a divisor. Over
 * long ranges the first point is often zero (the category was added later) or
 * rounding residue forward-filled from years ago, and dividing by either produces
 * percentages in the millions.
 */
const BASELINE_FLOOR = 1;

/** Past this ratio a percentage stops being readable, so it renders as a multiple. */
const MULTIPLE_THRESHOLD = 10;

/**
 * Change over the range from a value series. Liabilities are stored as positive
 * magnitudes, so a reduction is expressed as a positive (good) change.
 * `hadEarlierBalance` marks a row that carried a balance before the range (a
 * card paid off and then used again), which is not new despite starting at zero.
 */
export function deriveChange(
  series: number[],
  isLiability: boolean,
  hadEarlierBalance = false,
): Change {
  if (series.length < 2) return { amount: 0, percent: 0, isNew: false };
  const first = series[0];
  const last = series[series.length - 1];
  const amount = isLiability ? first - last : last - first;
  const base = Math.abs(first);
  const hasBaseline = base >= BASELINE_FLOOR;
  return {
    amount,
    percent: hasBaseline ? amount / base : null,
    isNew: !hasBaseline && !hadEarlierBalance && Math.abs(last) >= BASELINE_FLOOR,
  };
}

/** True when a row's first balance came before the history's first point. */
export function hadBalanceBefore(
  history: ParsedHistoryPoint[],
  firstValueDate: string | undefined,
): boolean {
  return !!firstValueDate && history.length > 0 && firstValueDate < history[0].date;
}

/** True when the ratio is small enough to read as a plain percentage. */
export function isPlainPercent(percent: number | null): percent is number {
  return percent !== null && Math.abs(percent) < MULTIPLE_THRESHOLD;
}

/**
 * Display string for a change: a percentage, a multiple once the ratio outgrows
 * MULTIPLE_THRESHOLD (3,347,531% reads as "33K×"), or `newLabel` for a row that
 * grew from nothing.
 */
export function formatChangePercent(
  change: Change,
  newLabel: string,
  formatting: Pick<FormattingApi, "formatPercent" | "formatDecimal">,
): string {
  if (change.percent === null) return change.isNew ? newLabel : "—";
  const abs = Math.abs(change.percent);
  if (abs >= MULTIPLE_THRESHOLD) {
    const multiple = formatting.formatDecimal(1 + abs, {
      notation: "compact",
      maximumFractionDigits: 1,
    });
    return `${multiple}×`;
  }
  return formatting.formatPercent(abs, { digits: abs >= 1 ? 0 : 1, signDisplay: "never" });
}

const MS_PER_DAY = 86_400_000;
const DAYS_PER_MONTH = 365.25 / 12;

function daysBetween(fromISO: string, toISO: string): number {
  return Math.max(0, (new Date(toISO).getTime() - new Date(fromISO).getTime()) / MS_PER_DAY);
}

/** Net worth as-of a date: last point on/before it, else the earliest point. */
function netWorthAsOf(history: ParsedHistoryPoint[], iso: string): number {
  let result: number | null = null;
  for (const point of history) {
    if (point.date <= iso) result = point.netWorth;
    else break;
  }
  return result ?? history[0]?.netWorth ?? 0;
}

export interface Velocity {
  netChange: number;
  portfolioGains: number;
  otherAssetChanges: number;
  contributions: number;
  equityBuilt: number;
  perMonth: number;
  /** Number of months in the range (for per-month vs total displays). */
  months: number;
  /** First date of the range, as an ISO calendar date. */
  startDate: string;
}

/** Money borrowed in accounts (margin, credit lines) at a history point. */
function borrowingTotal(point: ParsedHistoryPoint): number {
  let total = 0;
  for (const [key, value] of Object.entries(point.breakdown)) {
    if (key.startsWith(BORROWING_KEY_PREFIX)) total += value;
  }
  return total;
}

/**
 * Separate contribution-adjusted portfolio gains from other asset balance
 * changes, contributions, and equity built (liability reduction). Other asset
 * changes include newly recorded assets as well as appreciation/depreciation.
 */
export function computeVelocity(history: ParsedHistoryPoint[]): Velocity | null {
  if (history.length < 2) return null;
  const first = history[0];
  const last = history[history.length - 1];

  const portfolioGain =
    last.portfolioValue - last.netContribution - (first.portfolioValue - first.netContribution);
  const altGain = last.alternativeAssetsValue - first.alternativeAssetsValue;
  const contributions = last.netContribution - first.netContribution;
  // Borrowing (cash below zero) is already inside the portfolio value, so repaying it shows up
  // as portfolio change or contributions; count only the other liabilities as equity built.
  const equityBuilt =
    first.totalLiabilities - borrowingTotal(first) - (last.totalLiabilities - borrowingTotal(last));
  const netChange = last.netWorth - first.netWorth;

  const months = daysBetween(first.date, last.date) / DAYS_PER_MONTH;
  const perMonth = months > 0 ? netChange / months : netChange;

  return {
    netChange,
    portfolioGains: portfolioGain,
    otherAssetChanges: altGain,
    contributions,
    equityBuilt,
    perMonth,
    months,
    startDate: first.date,
  };
}

export interface Momentum {
  currentChange: number;
  priorChange: number | null;
  beatBy: number | null;
  bars: { month: string; value: number; current: boolean }[];
}

/**
 * Compare the current range's net worth change to the equal-length prior window.
 * `longHistory` must extend back at least one range-length before `rangeStartISO`.
 */
export function computeMomentum(
  longHistory: ParsedHistoryPoint[],
  rangeStartISO: string,
  rangeEndISO: string,
  calendarYear?: number | null,
): Momentum | null {
  if (longHistory.length < 2) return null;

  const rangeDays = daysBetween(rangeStartISO, rangeEndISO) || 1;
  const priorStartISO =
    calendarYear != null
      ? `${calendarYear - 1}-01-01`
      : new Date(new Date(rangeStartISO).getTime() - rangeDays * MS_PER_DAY)
          .toISOString()
          .slice(0, 10);

  const nwEnd = netWorthAsOf(longHistory, rangeEndISO);
  const nwStart = netWorthAsOf(longHistory, rangeStartISO);
  const currentChange = nwEnd - nwStart;

  const earliest = longHistory[0].date;
  const hasPrior = earliest <= priorStartISO;
  const nwPriorStart = netWorthAsOf(longHistory, priorStartISO);
  const nwPriorEnd =
    calendarYear != null ? netWorthAsOf(longHistory, `${calendarYear - 1}-12-31`) : nwStart;
  const priorChange = hasPrior ? nwPriorEnd - nwPriorStart : null;
  const beatBy = priorChange != null ? currentChange - priorChange : null;

  // Monthly net worth change bars across the prior + current windows.
  const monthEnd = new Map<string, number>();
  for (const point of longHistory) {
    if (point.date < priorStartISO) continue;
    monthEnd.set(point.date.slice(0, 7), point.netWorth);
  }
  const months = [...monthEnd.keys()].sort();
  const currentMonth = rangeStartISO.slice(0, 7);
  let prev: number | null = null;
  const bars = months.map((month) => {
    const end = monthEnd.get(month)!;
    const value = prev == null ? 0 : end - prev;
    prev = end;
    return { month, value, current: month >= currentMonth };
  });

  return { currentChange, priorChange, beatBy, bars };
}
