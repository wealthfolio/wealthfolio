import type { RealizedSale } from "@/lib/types";

/** Past this many months, the bars show years. */
const MAX_MONTH_BARS = 24;

/** A decimal as its digits and its number of decimals: 12.5 is [125n, 1]. */
function scaled(amount: number): [bigint, number] {
  const [coefficient, exponent = "0"] = String(amount).split("e");
  const [whole, fraction = ""] = coefficient.split(".");
  let digits = BigInt(whole + fraction);
  let decimals = fraction.length - Number(exponent);
  if (decimals < 0) {
    digits *= 10n ** BigInt(-decimals);
    decimals = 0;
  }
  return [digits, decimals];
}

/**
 * The sum of amounts as the decimals they show, not as floats: a float sum
 * leaves residue (0.0049999… for 0.005) that can round to another cent than
 * the sales it adds up.
 */
export function exactSum(amounts: number[]): number {
  let total = 0n;
  let decimals = 0;
  for (const amount of amounts) {
    const [digits, places] = scaled(amount);
    if (places > decimals) {
      total *= 10n ** BigInt(places - decimals);
      decimals = places;
    }
    total += digits * 10n ** BigInt(decimals - places);
  }
  const sign = total < 0n ? "-" : "";
  const text = (total < 0n ? -total : total).toString().padStart(decimals + 1, "0");
  return Number(
    decimals === 0
      ? `${sign}${text}`
      : `${sign}${text.slice(0, -decimals)}.${text.slice(-decimals)}`,
  );
}

/** The exact sum, or null when an amount is unknown. */
function sumOrNull(amounts: (number | null | undefined)[]): number | null {
  return amounts.every((amount) => amount != null) ? exactSum(amounts as number[]) : null;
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
  const gains = sales.flatMap((sale) => (sale.realizedGain == null ? [] : [sale.realizedGain]));
  const proceeds = sales.flatMap((sale) => (sale.proceeds == null ? [] : [sale.proceeds]));
  const above = gains.filter((gain) => gain > 0);
  const below = gains.filter((gain) => gain < 0);
  return {
    gain: gains.length > 0 ? exactSum(gains) : null,
    gainCount: above.length,
    gainAmount: exactSum(above),
    lossCount: below.length,
    lossAmount: exactSum(below),
    proceeds: proceeds.length > 0 ? exactSum(proceeds) : null,
    unknownCount: sales.filter((sale) => sale.realizedGain == null || sale.proceeds == null).length,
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
    groups.set(sale.assetId, group);
  }
  for (const group of groups.values()) {
    group.costBasis = sumOrNull(group.sales.map((sale) => sale.costBasis));
    group.proceeds = sumOrNull(group.sales.map((sale) => sale.proceeds));
    group.realizedGain = sumOrNull(group.sales.map((sale) => sale.realizedGain));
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
  const gains: number[][] = bars.map(() => []);
  for (const sale of sales) {
    if (sale.realizedGain == null) continue;
    const index = monthIndex(sale.date);
    const key = byYear ? Math.floor(index / 12) : index;
    gains[key - firstKey]?.push(sale.realizedGain);
  }
  // Gains that cancel out sum to exactly zero, so they draw no bar.
  bars.forEach((bar, index) => (bar.gain = exactSum(gains[index])));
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
