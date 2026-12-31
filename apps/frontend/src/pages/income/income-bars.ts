import type { IncomeReportItem, IncomeReportMonth } from "@/lib/types";

/** Three years by month, those expected included; anything longer is drawn by year. */
const MAX_MONTH_BARS = 36;
/** Holdings or accounts drawn one by one; the rest share a part. */
export const MAX_SERIES = 5;

export type IncomeView = "total" | "holding" | "account";

/** A month's or a year's income in the chart. */
export interface IncomeBar {
  /** `YYYY-MM`, or `YYYY` for a year. */
  key: string;
  year: number;
  /** Absent for a year. */
  month?: number;
  received: number;
  estimated: number;
  previous: number;
  /** One entry an asset and account, largest first. */
  items: IncomeReportItem[];
}

const amount = (item: Pick<IncomeReportItem, "received" | "estimated">) =>
  item.received + item.estimated;

function mergeItems(items: IncomeReportItem[], key: (item: IncomeReportItem) => string) {
  const merged = new Map<string, IncomeReportItem>();
  for (const item of items) {
    const known = merged.get(key(item));
    if (known) {
      known.received += item.received;
      known.estimated += item.estimated;
    } else {
      merged.set(key(item), { ...item });
    }
  }
  return [...merged.values()].sort((a, b) => amount(b) - amount(a));
}

/** A bar's income by asset, whichever accounts it was paid into. */
export function itemsByAsset(items: IncomeReportItem[]) {
  return mergeItems(items, (item) => item.assetId);
}

export function incomeBars(months: IncomeReportMonth[]): IncomeBar[] {
  if (months.length <= MAX_MONTH_BARS) {
    return months.map(({ month: key, ...month }) => {
      const [year, index] = key.split("-").map(Number);
      return { ...month, key, year, month: index };
    });
  }
  const years = new Map<string, IncomeBar>();
  for (const month of months) {
    const key = month.month.slice(0, 4);
    const bar = years.get(key) ?? {
      key,
      year: Number(key),
      received: 0,
      estimated: 0,
      previous: 0,
      items: [],
    };
    bar.received += month.received;
    bar.estimated += month.estimated;
    bar.previous += month.previous;
    bar.items.push(...month.items);
    years.set(key, bar);
  }
  return [...years.values()].map((bar) => ({
    ...bar,
    items: mergeItems(bar.items, (item) => `${item.assetId}|${item.accountId}`),
  }));
}

export interface IncomeSeries {
  /** Absent for the part the smaller ones share. */
  id?: string;
  label?: string;
  color: string;
}

/** What the chart splits its bars into, largest first. */
export function incomeSeries(
  bars: IncomeBar[],
  view: Exclude<IncomeView, "total">,
): IncomeSeries[] {
  const id = view === "holding" ? "assetId" : "accountId";
  const label = view === "holding" ? "symbol" : "accountName";
  const all = mergeItems(
    bars.flatMap((bar) => bar.items),
    (item) => item[id],
  );
  const series: IncomeSeries[] = all.slice(0, MAX_SERIES).map((item, index) => ({
    id: item[id],
    label: item[label],
    color: `var(--chart-${index + 1})`,
  }));
  if (all.length > MAX_SERIES) series.push({ color: "var(--chart-stone)" });
  return series;
}

export interface IncomeSegment {
  color: string;
  amount: number;
  isEstimated: boolean;
}

/** A bar from the bottom up: what came in, then what is expected. */
export function barSegments(
  bar: IncomeBar,
  view: IncomeView,
  series: IncomeSeries[],
): IncomeSegment[] {
  const parts = (["received", "estimated"] as const).flatMap((kind) => {
    const isEstimated = kind === "estimated";
    if (view === "total") return [{ color: "var(--chart-1)", amount: bar[kind], isEstimated }];
    const key = view === "holding" ? "assetId" : "accountId";
    const named = new Set(series.map(({ id }) => id));
    return series.map(({ id, color }) => ({
      color,
      isEstimated,
      amount: bar.items
        .filter((item) => (id === undefined ? !named.has(item[key]) : item[key] === id))
        .reduce((sum, item) => sum + item[kind], 0),
    }));
  });
  return parts.filter((part) => part.amount > 0);
}

/** Round steps from zero to at least `max`. */
export function chartTicks(max: number): number[] {
  if (!(max > 0)) return [0];
  const rough = max / 4;
  const magnitude = 10 ** Math.floor(Math.log10(rough));
  const step = [1, 2, 2.5, 5, 10].find((size) => size * magnitude >= rough)! * magnitude;
  return Array.from({ length: Math.ceil(max / step - 1e-9) + 1 }, (_, index) => index * step);
}
