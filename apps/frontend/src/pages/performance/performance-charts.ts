import type { TrackedItem } from "@/lib/types";
import { ALL_PORTFOLIO_ITEM } from "./performance-selection";

/** More cards than this would ask for more history than a page should. */
export const MAX_PERFORMANCE_CHARTS = 5;

/** The first chart keeps the page's original saved selection. */
export const PRIMARY_CHART_ID = "primary";

/**
 * A comparison of returns or of account values, or one account's or portfolio's monthly
 * returns or realized gains.
 */
export type PerformanceCardKind = "comparison" | "valuation" | "monthly" | "realized";

/** The kinds that show one account or portfolio. */
export function isSingleItemKind(kind: PerformanceCardKind | undefined): boolean {
  return kind === "monthly" || kind === "realized";
}

export interface PerformanceChartConfig {
  id: string;
  /** A monthly or realized gains card has one account or portfolio. */
  items: TrackedItem[];
  selectedItemId: string | null;
  /** Missing means a comparison chart. */
  kind?: PerformanceCardKind;
}

/**
 * The cards after the first on a page that has none saved: All Portfolio's
 * monthly returns and realized gains.
 */
export const DEFAULT_EXTRA_CHARTS: PerformanceChartConfig[] = [
  { id: "monthly-returns", kind: "monthly", items: [ALL_PORTFOLIO_ITEM], selectedItemId: null },
  { id: "realized-gains", kind: "realized", items: [ALL_PORTFOLIO_ITEM], selectedItemId: null },
];

export function newPerformanceChartId(): string {
  return `chart-${Date.now().toString(36)}-${Math.random().toString(36).slice(2, 8)}`;
}

export function addPerformanceChart(
  charts: PerformanceChartConfig[],
  items: TrackedItem[],
  id: string,
  kind: PerformanceCardKind = "comparison",
): PerformanceChartConfig[] {
  if (charts.length >= MAX_PERFORMANCE_CHARTS || items.length === 0) return charts;
  const single = isSingleItemKind(kind);
  const card = { id, items: single ? items.slice(0, 1) : items, selectedItemId: null };
  return [...charts, kind === "comparison" ? card : { ...card, kind }];
}

export function duplicatePerformanceChart(
  charts: PerformanceChartConfig[],
  index: number,
  id: string,
): PerformanceChartConfig[] {
  const source = charts[index];
  if (!source || charts.length >= MAX_PERFORMANCE_CHARTS) return charts;
  return [...charts.slice(0, index + 1), { ...source, id }, ...charts.slice(index + 1)];
}

export function movePerformanceChart(
  charts: PerformanceChartConfig[],
  index: number,
  offset: -1 | 1,
): PerformanceChartConfig[] {
  const target = index + offset;
  if (!charts[index] || !charts[target]) return charts;
  const next = [...charts];
  [next[index], next[target]] = [next[target], next[index]];
  return next;
}

/** The last chart stays: an empty page would have nowhere to add one back. */
export function removePerformanceChart(
  charts: PerformanceChartConfig[],
  index: number,
): PerformanceChartConfig[] {
  if (charts.length <= 1 || !charts[index]) return charts;
  return charts.filter((_, position) => position !== index);
}

/** Benchmarks on the page's other charts, offered first when adding to this one. */
export function benchmarksOnOtherCharts(
  charts: PerformanceChartConfig[],
  index: number | null,
): TrackedItem[] {
  const own = new Set(index == null ? [] : (charts[index]?.items.map((item) => item.id) ?? []));
  const seen = new Set<string>();
  const result: TrackedItem[] = [];
  charts.forEach((chart, position) => {
    if (position === index) return;
    for (const item of chart.items) {
      if (item.type !== "symbol" || own.has(item.id) || seen.has(item.id)) continue;
      seen.add(item.id);
      result.push(item);
    }
  });
  return result;
}
