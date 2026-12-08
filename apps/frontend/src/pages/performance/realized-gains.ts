import type { RealizedSale } from "@/lib/types";

/** Past this many months, the bars show years. */
const MAX_MONTH_BARS = 24;

/**
 * A sum rounded to the stored amounts' 8 decimals. Float sums leave residue
 * (0.0049999… for 0.005) that would round differently in the tiles, the
 * table and the bars; this removes it and nothing else.
 */
function exact(amount: number): number {
  return Math.round(amount * 1e8) / 1e8;
}

function exactOrNull(amount: number | null): number | null {
  return amount == null ? null : exact(amount);
}

export interface RealizedTotals {
  /** Sum of the sales whose gain is known; null when none is. */
  gain: number | null;
  gainCount: number;
  gainAmount: number;
  lossCount: number;
  lossAmount: number;
  /** Sum of the known proceeds; null when none is. */
  proceeds: number | null;
  /** Sales without a gain or proceeds in the base currency, left out of the sums. */
  unknownCount: number;
}

export function realizedTotals(sales: RealizedSale[]): RealizedTotals {
  const totals: RealizedTotals = {
    gain: null,
    gainCount: 0,
    gainAmount: 0,
    lossCount: 0,
    lossAmount: 0,
    proceeds: null,
    unknownCount: 0,
  };
  for (const sale of sales) {
    const gain = sale.realizedGain;
    if (gain == null || sale.proceeds == null) {
      totals.unknownCount += 1;
    }
    if (sale.proceeds != null) totals.proceeds = (totals.proceeds ?? 0) + sale.proceeds;
    if (gain == null) continue;
    totals.gain = (totals.gain ?? 0) + gain;
    if (gain > 0) {
      totals.gainCount += 1;
      totals.gainAmount += gain;
    } else if (gain < 0) {
      totals.lossCount += 1;
      totals.lossAmount += gain;
    }
  }
  return {
    ...totals,
    gain: exactOrNull(totals.gain),
    gainAmount: exact(totals.gainAmount),
    lossAmount: exact(totals.lossAmount),
    proceeds: exactOrNull(totals.proceeds),
  };
}

export interface RealizedGroup {
  assetId: string;
  label: string;
  name?: string | null;
  /** Newest first. */
  sales: RealizedSale[];
  /** Null when a sale in the group has no amount in the base currency. */
  costBasis: number | null;
  proceeds: number | null;
  realizedGain: number | null;
}

function add(total: number | null, amount: number | null | undefined): number | null {
  return total == null || amount == null ? null : total + amount;
}

/** The sales by asset, the largest gain first; a group without a known gain goes last. */
export function realizedGroups(sales: RealizedSale[]): RealizedGroup[] {
  const groups = new Map<string, RealizedGroup>();
  for (const sale of sales) {
    const group = groups.get(sale.assetId) ?? {
      assetId: sale.assetId,
      label: sale.symbol || sale.assetName || sale.assetId,
      name: sale.assetName,
      sales: [],
      costBasis: 0,
      proceeds: 0,
      realizedGain: 0,
    };
    group.sales.push(sale);
    group.costBasis = add(group.costBasis, sale.costBasis);
    group.proceeds = add(group.proceeds, sale.proceeds);
    group.realizedGain = add(group.realizedGain, sale.realizedGain);
    groups.set(sale.assetId, group);
  }
  for (const group of groups.values()) {
    group.costBasis = exactOrNull(group.costBasis);
    group.proceeds = exactOrNull(group.proceeds);
    group.realizedGain = exactOrNull(group.realizedGain);
  }
  return [...groups.values()].sort((a, b) => {
    if (a.realizedGain == null || b.realizedGain == null) {
      return a.realizedGain == null ? (b.realizedGain == null ? 0 : 1) : -1;
    }
    return b.realizedGain - a.realizedGain || a.label.localeCompare(b.label);
  });
}

export interface RealizedBar {
  year: number;
  /** 1–12; absent on a year's bar. */
  month?: number;
  gain: number;
}

function monthIndex(date: string): number {
  return Number(date.slice(0, 4)) * 12 + Number(date.slice(5, 7)) - 1;
}

function nextDay(date: string): string {
  const day = new Date(`${date}T00:00:00Z`);
  day.setUTCDate(day.getUTCDate() + 1);
  return day.toISOString().slice(0, 10);
}

/**
 * The known gains by month of sale, one bar for every month of the period,
 * or for every year from the first sale's when the period is longer than two
 * years. The period starts after `start`; without one, at the first sale.
 */
export function realizedBars(
  sales: RealizedSale[],
  { start, end }: { start?: string; end: string },
): RealizedBar[] {
  if (sales.length === 0) return [];
  const dates = sales.map((sale) => sale.date).sort();
  const first = monthIndex(start ? nextDay(start) : dates[0]);
  const last = Math.max(monthIndex(end), monthIndex(dates[dates.length - 1]));
  const byYear = last - first + 1 > MAX_MONTH_BARS;
  // Years before the first sale would only be empty bars.
  const firstKey = byYear ? Math.floor(monthIndex(dates[0]) / 12) : first;
  const lastKey = byYear ? Math.floor(last / 12) : last;
  const bars: RealizedBar[] = [];
  for (let key = firstKey; key <= lastKey; key += 1) {
    bars.push(
      byYear
        ? { year: key, gain: 0 }
        : { year: Math.floor(key / 12), month: (key % 12) + 1, gain: 0 },
    );
  }
  for (const sale of sales) {
    if (sale.realizedGain == null) continue;
    const index = monthIndex(sale.date);
    const key = byYear ? Math.floor(index / 12) : index;
    const bar = bars[key - firstKey];
    if (bar) bar.gain += sale.realizedGain;
  }
  // Gains that cancel out would otherwise leave a residue that draws a full bar.
  for (const bar of bars) bar.gain = exact(bar.gain);
  return bars;
}

/** Sales picked on the card: those at a gain, at a loss, or in one bar's month or year. */
export type RealizedFilter =
  | { kind: "gain" }
  | { kind: "loss" }
  | { kind: "bar"; year: number; month?: number };

export function isInBar(sale: RealizedSale, bar: Pick<RealizedBar, "year" | "month">): boolean {
  const index = monthIndex(sale.date);
  return (
    Math.floor(index / 12) === bar.year && (bar.month == null || (index % 12) + 1 === bar.month)
  );
}

export function filterSales(sales: RealizedSale[], filter: RealizedFilter | null): RealizedSale[] {
  if (!filter) return sales;
  return sales.filter((sale) => {
    switch (filter.kind) {
      case "gain":
        return sale.realizedGain != null && sale.realizedGain > 0;
      case "loss":
        return sale.realizedGain != null && sale.realizedGain < 0;
      case "bar":
        return isInBar(sale, filter);
    }
  });
}

export function isSameFilter(a: RealizedFilter | null, b: RealizedFilter | null): boolean {
  if (!a || !b) return a === b;
  if (a.kind === "bar" && b.kind === "bar") return a.year === b.year && a.month === b.month;
  return a.kind === b.kind;
}

/** The cost basis methods that matched the sales, in order of first use. */
export function costBasisMethods(sales: RealizedSale[]): string[] {
  return [...new Set(sales.map((sale) => sale.costBasisMethod))];
}
