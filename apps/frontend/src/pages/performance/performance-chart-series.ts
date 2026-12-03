import { performanceViewSeries, type ChosenReturnView } from "@/lib/performance";
import type { PerformanceResult, PerformanceReturnViewKey, ReturnData } from "@/lib/types";

export type PerformanceMetric = ChosenReturnView | "volatility" | "drawdown";

/** Where compared lines start: each on its own first day, or on the selected line's. */
export type ChartStart = "own" | "same";

export interface ComparablePerformanceSeries extends PerformanceResult {
  id: string;
  name: string;
  type?: "account" | "symbol";
}

export interface ComparableChartDataItem {
  id: string;
  name: string;
  returns: ReturnData[];
  type?: "account" | "symbol";
}

interface CurveSeries {
  id: string;
  name: string;
  series: ReturnData[];
  type?: "account" | "symbol";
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
 * A line whose dates don't overlap the selected one's is left out: the chart
 * spaces its dates evenly, so the gap between them would vanish.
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
        type: item.type,
      };
    })
    .filter((item) => item.series.length >= 2);
  if (!curves.length) return [];

  const anchor = curves.find((item) => item.id === selectedItemId) ?? curves[0];
  const anchorFirst = anchor.series[0].date;
  const anchorLast = anchor.series[anchor.series.length - 1].date;
  const overlapsAnchor = (item: CurveSeries) =>
    item.series[0].date <= anchorLast && item.series[item.series.length - 1].date >= anchorFirst;
  return [anchor, ...curves.filter((item) => item.id !== anchor.id && overlapsAnchor(item))].map(
    (item) => ({
      id: item.id,
      name: item.name,
      returns: item.series,
      ...(item.type ? { type: item.type } : {}),
    }),
  );
}

/**
 * Lines restarted on the selected line's first day, at its value there, so a
 * benchmark shows what it did over the same days as the selected line. The
 * selected line keeps its points and ends on its figure; a line that starts
 * later keeps its own start. Only time-weighted curves compound, so only they
 * can be restarted.
 */
export function alignToSelectedStart(data: ComparableChartDataItem[]): ComparableChartDataItem[] {
  const [anchor, ...others] = data;
  if (!anchor?.returns.length) return data;
  const start = anchor.returns[0];
  const startGrowth = 1 + Number(start.value);

  const aligned = others.flatMap((item) => {
    if (!item.returns.length || item.returns[0].date >= start.date) return [item];
    const fromStart = item.returns.filter((point) => point.date >= start.date);
    // A benchmark keeps its last price's return over a closed market, so it
    // has a value on the selected line's first day. An account restarts on
    // its first point from that day.
    const startValue =
      item.type === "symbol" ? seriesValueOn(item, start.date) : (fromStart[0]?.value ?? null);
    if (startValue == null) return [];
    const points =
      item.type !== "symbol" || fromStart[0]?.date === start.date
        ? fromStart
        : [{ date: start.date, value: startValue }, ...fromStart];
    const base = 1 + Number(startValue);
    if (points.length < 2 || !Number.isFinite(base) || base === 0) return [];
    return [
      {
        ...item,
        returns: points.map((point) => ({
          date: point.date,
          value: ((1 + Number(point.value)) / base) * startGrowth - 1,
        })),
      },
    ];
  });
  return [anchor, ...aligned];
}

/**
 * A line's value on a date. A benchmark has no point on days its market is
 * closed, so while its line runs it keeps its last price's return. An account
 * with no point that day has no known return.
 */
export function seriesValueOn(
  series: { returns: ReturnData[]; type?: "account" | "symbol" },
  date: string,
): number | null {
  const { returns } = series;
  if (series.type !== "symbol") {
    const point = returns.find((item) => item.date === date);
    return point ? Number(point.value) : null;
  }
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
