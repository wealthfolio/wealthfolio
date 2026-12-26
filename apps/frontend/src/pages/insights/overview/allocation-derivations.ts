import type {
  Account,
  AccountValueSource,
  CategoryAllocation,
  CurrentValuationSummary,
  Holding,
  ValuationStatus,
} from "@/lib/types";
import { accountGroupOf, type AccountGroup } from "@/lib/account-grouping";
import { namedChildren } from "@/lib/allocation-children";
import { isValuationComplete } from "@/lib/valuation";
import { chartSliceColor, type FormattingApi } from "@wealthfolio/ui";

export const OTHER_COLOR = "var(--chart-stone)";

/** The donut's colour for the item at `index`, so a row matches its slice. */
export function paletteColor(index: number): string {
  return chartSliceColor(index);
}

/** A single row in a Portfolio Explorer lens (bar segment + list row). */
export interface LensItem {
  id: string;
  name: string;
  value: number;
  /** 0–100 */
  percentage: number;
  color: string;
  /** Marks the aggregated "Other …" row. */
  isOther?: boolean;
}

export interface ValueStripData {
  total: number;
  cash: number;
  invested: number;
  investedPercent: number;
  bookCost: number;
  unrealizedPnl: number | null;
  holdingsCount: number;
  accountsCount: number;
  currencySplit: { currency: string; value: number; percentage: number }[];
  cashCurrencySplit: { currency: string; value: number; percentage: number }[];
  bookCostCurrencySplit: { currency: string; value: number; percentage: number }[];
}

const num = (v: number | null | undefined): number => Number(v) || 0;

/**
 * Total cost basis of invested (non-cash) holdings, plus a per-currency breakdown
 * (local value + base-weighted percentage) — mirrors the cash-by-currency split.
 */
export function computeBookCost(holdings: Holding[]): {
  total: number;
  currencySplit: { currency: string; value: number; percentage: number }[];
} {
  let total = 0;
  const byCurrency = new Map<string, { localValue: number; baseValue: number }>();

  for (const holding of holdings) {
    if (isCash(holding)) continue;
    const base = num(holding.costBasis?.base);
    const local = holding.costBasis?.local != null ? num(holding.costBasis.local) : base;
    const currency = holding.localCurrency || holding.baseCurrency;
    total += base;
    const existing = byCurrency.get(currency) ?? { localValue: 0, baseValue: 0 };
    byCurrency.set(currency, {
      localValue: existing.localValue + local,
      baseValue: existing.baseValue + base,
    });
  }

  const currencySplit = [...byCurrency.entries()]
    .map(([currency, value]) => ({
      currency,
      value: value.localValue,
      percentage: total > 0 ? (value.baseValue / total) * 100 : 0,
    }))
    .sort((a, b) => b.percentage - a.percentage);

  return { total, currencySplit };
}

/** Compact money for tight spots (donut center, legend): $1.28M, $361K. */
export function formatCompact(
  value: number,
  currency: string,
  formatting: Pick<FormattingApi, "formatCompactAmount">,
): string {
  return formatting.formatCompactAmount(value, currency);
}

/** Whole-dollar money for the value strip headline figures: $1,284,500. */
export function formatWhole(
  value: number,
  currency: string,
  formatting: Pick<FormattingApi, "formatRoundedAmount">,
): string {
  return formatting.formatRoundedAmount(value, currency);
}

function isCash(holding: Holding): boolean {
  return holding.holdingType?.toLowerCase() === "cash";
}

/** Aggregate reported P&L in the display currency; unknown gains are not zero. */
function computeHoldingsUnrealizedPnl(holdings: Holding[]): number | null {
  let total = 0;
  for (const holding of holdings) {
    if (isCash(holding)) continue;
    const gain = holding.unrealizedGain?.base;
    if (gain == null || !Number.isFinite(gain)) return null;
    total += gain;
  }
  return total;
}

/**
 * Whether the value strip has to show its figures as unavailable. Unfiltered, it shows the
 * valuation summary, so the summary decides. A type-filtered strip sums the holdings instead, so
 * it also needs every account's holdings and a base value on each one: a missing one is unknown,
 * not zero.
 */
export function isValueStripUnavailable({
  summaryStatus,
  isTypeFiltered,
  isHoldingsResponseComplete,
  holdings,
}: {
  summaryStatus?: ValuationStatus;
  isTypeFiltered: boolean;
  isHoldingsResponseComplete: boolean;
  holdings: Holding[];
}): boolean {
  if (!isValuationComplete(summaryStatus)) return true;
  if (!isTypeFiltered) return false;
  return (
    !isHoldingsResponseComplete || holdings.some((holding) => holding.marketValue?.base == null)
  );
}

export function computeValueStrip(holdings: Holding[], accounts: Account[]): ValueStripData {
  let total = 0;
  let cash = 0;
  const accountIds = new Set<string>();
  const byCurrency = new Map<string, number>();
  const cashByCurrency = new Map<string, { localValue: number; baseValue: number }>();

  for (const holding of holdings) {
    const base = num(holding.marketValue?.base);
    total += base;
    // Aggregated holdings carry a synthetic accountId; their accounts are in sourceAccountIds.
    if (holding.sourceAccountIds?.length) {
      for (const accountId of holding.sourceAccountIds) accountIds.add(accountId);
    } else if (holding.accountId) {
      accountIds.add(holding.accountId);
    }
    const currency = holding.localCurrency || holding.baseCurrency;
    byCurrency.set(currency, (byCurrency.get(currency) ?? 0) + base);

    if (isCash(holding)) {
      const localValue = holding.marketValue?.local != null ? num(holding.marketValue.local) : base;
      const existing = cashByCurrency.get(currency) ?? { localValue: 0, baseValue: 0 };
      cash += base;
      cashByCurrency.set(currency, {
        localValue: existing.localValue + localValue,
        baseValue: existing.baseValue + base,
      });
    }
  }

  const invested = total - cash;
  const currencySplit = [...byCurrency.entries()]
    .map(([currency, value]) => ({
      currency,
      value,
      percentage: total > 0 ? (value / total) * 100 : 0,
    }))
    .sort((a, b) => b.value - a.value);
  const cashCurrencySplit = [...cashByCurrency.entries()]
    .map(([currency, value]) => ({
      currency,
      value: value.localValue,
      percentage: cash > 0 ? (value.baseValue / cash) * 100 : 0,
    }))
    .sort((a, b) => b.percentage - a.percentage);

  // Prefer in-scope accounts derived from holdings; fall back to the account list.
  const accountsCount = accountIds.size || accounts.length;

  const bookCost = computeBookCost(holdings);

  return {
    total,
    cash,
    invested,
    investedPercent: total > 0 ? (invested / total) * 100 : 0,
    bookCost: bookCost.total,
    unrealizedPnl: computeHoldingsUnrealizedPnl(holdings),
    holdingsCount: holdings.length,
    accountsCount,
    currencySplit,
    cashCurrencySplit,
    bookCostCurrencySplit: bookCost.currencySplit,
  };
}

/**
 * Map a scoped current-valuation summary into value-strip data. The summary has no cost basis,
 * so pass `holdings` to populate book cost; otherwise it falls back to 0.
 */
export function valueStripFromCurrentSummary(
  summary: CurrentValuationSummary,
  holdings: Holding[] = [],
): ValueStripData {
  const total = num(summary.totalValueBase);
  const cash = num(summary.cashBalanceBase);
  const invested = num(summary.investmentMarketValueBase);
  const bookCost = computeBookCost(holdings);

  return {
    total,
    cash,
    invested,
    investedPercent: total > 0 ? (invested / total) * 100 : 0,
    bookCost: bookCost.total,
    unrealizedPnl: computeHoldingsUnrealizedPnl(holdings),
    holdingsCount: summary.holdingsCount,
    accountsCount: summary.accountCount,
    currencySplit: summary.currencySplit.map((split) => ({
      currency: split.currency,
      value: num(split.valueBase),
      percentage: split.percentage,
    })),
    cashCurrencySplit: summary.cashCurrencySplit.map((split) => ({
      currency: split.currency,
      value: num(split.valueLocal ?? split.valueBase),
      percentage: split.percentage,
    })),
    bookCostCurrencySplit: bookCost.currencySplit,
  };
}

/** A node in the breakdown tree — supports nested taxonomies (parent → children → leaves). */
export interface BreakdownNode {
  id: string;
  name: string;
  value: number;
  /** 0–100, share of the lens total. */
  percentage: number;
  color: string;
  depth: number;
  children?: BreakdownNode[];
}

/**
 * Build a colored breakdown tree from a taxonomy's categories. Top-level nodes get distinct
 * theme chart colors; descendants inherit their parent's color so each branch reads as one family.
 * `residualName` labels the unassigned remainder of a category (see `withResidualChild`).
 */
export function buildBreakdownTree(
  categories: CategoryAllocation[] | undefined,
  total: number,
  residualName: (categoryName: string) => string,
  depth = 0,
  inheritedColor?: string,
): BreakdownNode[] {
  if (!categories?.length) return [];
  return categories
    .filter((c) => c.value > 0)
    .sort((a, b) => b.value - a.value)
    .map((c, index) => {
      const color = depth === 0 ? paletteColor(index) : (inheritedColor ?? paletteColor(index));
      const children = namedChildren(c, residualName);
      return {
        id: c.categoryId,
        name: c.categoryName,
        value: c.value,
        percentage: total > 0 ? (c.value / total) * 100 : 0,
        color,
        depth,
        children: children.length
          ? buildBreakdownTree(children, total, residualName, depth + 1, color)
          : undefined,
      };
    });
}

/** Flat lens items (currency, …) as breakdown nodes (no children). */
export function toBreakdownNodes(items: LensItem[]): BreakdownNode[] {
  return items.map((i) => ({
    id: i.id,
    name: i.name,
    value: i.value,
    percentage: i.percentage,
    color: i.color,
    depth: 0,
  }));
}

function groupHoldings(
  holdings: Holding[],
  keyOf: (h: Holding) => { id: string; name: string } | null,
): LensItem[] {
  const totals = new Map<string, { name: string; value: number }>();
  let total = 0;
  for (const holding of holdings) {
    const key = keyOf(holding);
    if (!key) continue;
    const base = num(holding.marketValue?.base);
    total += base;
    const existing = totals.get(key.id);
    if (existing) existing.value += base;
    else totals.set(key.id, { name: key.name, value: base });
  }
  return [...totals.entries()]
    .map(([id, { name, value }], index) => ({
      id,
      name,
      value,
      percentage: total > 0 ? (value / total) * 100 : 0,
      color: paletteColor(index),
    }))
    .sort((a, b) => b.value - a.value);
}

/** Per-currency lens, grouped by local currency. */
export function currencyLensItems(holdings: Holding[]): LensItem[] {
  return groupHoldings(holdings, (h) => {
    const currency = h.localCurrency || h.baseCurrency;
    return currency ? { id: currency, name: currency } : null;
  });
}

/**
 * Nested account breakdown: what `groupOf` groups accounts by (their account group, unless
 * told otherwise) at the top level, individual accounts as children.
 * A group stays a group at any member count, so its accounts are always reachable underneath.
 * Ungrouped accounts appear as flat top-level rows. Values come from real
 * per-account valuations (holdings are aggregated under a single id in "all" scope).
 */
export function accountTreeWeights(
  valuations: AccountValueSource[],
  accounts: Account[],
  groupOf: (account: Account) => AccountGroup | null = (account) =>
    accountGroupOf(account, "group", new Map()),
): BreakdownNode[] {
  const accountMap = new Map(accounts.map((a) => [a.id, a]));
  const groups = new Map<
    string,
    {
      name: string;
      isGroup: boolean;
      value: number;
      accounts: { id: string; name: string; value: number }[];
    }
  >();
  let total = 0;
  for (const v of valuations) {
    const account = accountMap.get(v.accountId);
    if (!account) continue;
    const value =
      v.totalValueBase != null
        ? num(v.totalValueBase)
        : num(v.totalValue) * (num(v.fxRateToBase) || 1);
    if (value <= 0) continue;
    total += value;
    const accountGroup = groupOf(account);
    // Ungrouped accounts key by id so two accounts sharing a name stay separate rows.
    const key = accountGroup?.key ?? account.id;
    const group = groups.get(key) ?? {
      name: accountGroup?.name ?? account.name,
      isGroup: accountGroup != null,
      value: 0,
      accounts: [],
    };
    group.value += value;
    group.accounts.push({ id: account.id, name: account.name, value });
    groups.set(key, group);
  }
  return [...groups.entries()]
    .sort(([, a], [, b]) => b.value - a.value)
    .map(([id, group], index) => {
      const color = paletteColor(index);
      return {
        id,
        name: group.name,
        value: group.value,
        percentage: total > 0 ? (group.value / total) * 100 : 0,
        color,
        depth: 0,
        children: group.isGroup
          ? group.accounts
              .sort((a, b) => b.value - a.value)
              .map((acc) => ({
                id: acc.id,
                name: acc.name,
                value: acc.value,
                percentage: total > 0 ? (acc.value / total) * 100 : 0,
                color,
                depth: 1,
              }))
          : undefined,
      };
    });
}
