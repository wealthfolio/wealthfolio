import { performanceViewSeries, type ChosenReturnView } from "@/lib/performance";
import type { PerformanceResult, PerformanceReturnViewKey, ReturnData } from "@/lib/types";

export type PerformanceMetric = ChosenReturnView | "volatility" | "drawdown";

export interface ComparablePerformanceSeries extends PerformanceResult {
  id: string;
  name: string;
  type?: "account" | "symbol";
}

export interface ComparableChartDataItem {
  id: string;
  name: string;
  returns: ReturnData[];
}

interface CurveSeries {
  id: string;
  name: string;
  series: ReturnData[];
}

/**
 * The view the chart draws: the chosen method when the selected item has its
 * curve, else the item's labelled stand-in (return on investment, then the
 * other method), as its figure shows. Only lines of that view join it.
 */
export function chartViewFor(
  performanceData: (ComparablePerformanceSeries | null)[] | undefined,
  view: ChosenReturnView,
  selectedItemId: string | null,
): PerformanceReturnViewKey {
  const items = (performanceData ?? []).filter(
    (item): item is ComparablePerformanceSeries => item !== null,
  );
  const anchor = items.find((item) => item.id === selectedItemId) ?? items[0];
  if (!anchor) return view;
  const other: ChosenReturnView = view === "twr" ? "moneyWeighted" : "twr";
  const candidates: PerformanceReturnViewKey[] = [view, "returnOnCost", other];
  return (
    candidates.find((candidate) => performanceViewSeries(anchor, candidate).length >= 2) ?? view
  );
}

/**
 * Lines for the chart in the chosen return method, the selected item first.
 * Each line keeps its own start, where its history in the period begins, so it
 * ends on the return its figure shows. A younger line starts part way across.
 */
export function comparablePerformanceChartData(
  performanceData: (ComparablePerformanceSeries | null)[] | undefined,
  view: PerformanceReturnViewKey,
  selectedItemId: string | null,
): ComparableChartDataItem[] {
  if (!performanceData) return [];

  const curves: CurveSeries[] = performanceData
    .filter(
      (item): item is ComparablePerformanceSeries => item !== null && typeof item.id === "string",
    )
    .map((item) => {
      // A benchmark with no line in this view (it has no ROI, or no deposits
      // to replay) draws its price return, as a reference, as its figure
      // shows.
      const own = performanceViewSeries(item, view);
      const series =
        item.type === "symbol" && own.length < 2 ? performanceViewSeries(item, "twr") : own;
      return {
        id: item.id,
        name: item.name,
        series: [...series].sort((a, b) => a.date.localeCompare(b.date)),
      };
    })
    .filter((item) => item.series.length >= 2);
  if (!curves.length) return [];

  const anchor = curves.find((item) => item.id === selectedItemId) ?? curves[0];
  return [anchor, ...curves.filter((item) => item.id !== anchor.id)].map((item) => ({
    id: item.id,
    name: item.name,
    returns: item.series,
  }));
}

/**
 * A line's value on a date: its last point on or before it, while the line runs.
 * Benchmarks have no points on days the market is closed.
 */
export function seriesValueOn(returns: ReturnData[], date: string): number | null {
  if (!returns.length || date < returns[0].date || date > returns[returns.length - 1].date) {
    return null;
  }
  let value: number | null = null;
  for (const point of returns) {
    if (point.date > date) break;
    value = Number(point.value);
  }
  return value;
}

/**
 * Earliest start represented by the given results. Call with loaded all-time
 * results to anchor the custom-range calendar without changing the ALL sentinel
 * kept in selection state.
 */
export function earliestPerformanceStartDate(
  results: (PerformanceResult | null | undefined)[] | null | undefined,
): Date | undefined {
  let earliestMs: number | undefined;
  for (const result of results ?? []) {
    const iso =
      result?.period?.startDate ??
      performanceViewSeries(result, "twr")[0]?.date ??
      performanceViewSeries(result, "moneyWeighted")[0]?.date;
    if (!iso) continue;
    const ms = new Date(`${iso.slice(0, 10)}T00:00:00`).getTime();
    if (Number.isNaN(ms)) continue;
    if (earliestMs === undefined || ms < earliestMs) {
      earliestMs = ms;
    }
  }
  return earliestMs === undefined ? undefined : new Date(earliestMs);
}
