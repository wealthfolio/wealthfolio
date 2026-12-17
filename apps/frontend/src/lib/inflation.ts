import type { NetWorthHistoryPoint, PerformanceResult, PerformanceReturnView } from "./types";

/** Positive monthly index levels, keyed by YYYY-MM. */
export type MonthlyIndex = Record<string, number>;

export function deflator(levels: MonthlyIndex) {
  const months = Object.keys(levels).sort().reverse();
  const latest = months[0];
  if (!latest) return null;

  // Use the last published observation through gaps and publication lag.
  function level(date: string) {
    const month = date.slice(0, 7);
    const key = levels[month] ? month : months.find((key) => key <= month);
    return key ? levels[key] : undefined;
  }

  return {
    latest,
    balanceFactor(date: string) {
      const from = level(date);
      return from ? levels[latest] / from : null;
    },
    realReturn(nominal: number, start: string, end: string) {
      const from = level(start);
      const to = level(end);
      return from && to ? (1 + nominal) / (to / from) - 1 : null;
    },
  };
}

type Deflator = NonNullable<ReturnType<typeof deflator>>;

export function realPerformance<T extends PerformanceResult>(result: T, index: Deflator): T {
  function adjust(view: PerformanceReturnView): PerformanceReturnView {
    const start =
      view.measurementPeriod?.startDate ?? result.amounts?.startDate ?? result.period.startDate;
    const end = view.measurementPeriod?.endDate ?? result.period.endDate;
    if (!start || !end) return { ...view, period: null, annualized: null, series: [] };
    return {
      ...view,
      period: view.period == null ? null : index.realReturn(view.period, start, end),
      // The engine's annualized rate is nominal. Only show the adjusted period return.
      annualized: null,
      series: view.series?.flatMap(({ date, value, effectiveDate }) => {
        if (date < start) return [];
        // Carried returns keep their measurement date across withdrawals and valuation gaps.
        const adjusted = index.realReturn(value, start, effectiveDate ?? (date > end ? end : date));
        return adjusted == null ? [] : [{ date, value: adjusted }];
      }),
    };
  }
  const { twr, moneyWeighted, returnOnCost } = result.returns;
  return {
    ...result,
    returns: {
      twr: adjust(twr),
      moneyWeighted: adjust(moneyWeighted),
      // Lifetime book cost can predate the first snapshot by years.
      returnOnCost: returnOnCost.measurementPeriod
        ? adjust(returnOnCost)
        : { ...returnOnCost, period: null, annualized: null, series: [] },
    },
  };
}

export function realBalances(history: NetWorthHistoryPoint[], index: Deflator) {
  return history.map((point) => {
    const factor = index.balanceFactor(point.date);
    if (factor == null) return { ...point, valueStatus: "unavailable" as const };
    return {
      ...point,
      netWorth: point.netWorth * factor,
      totalAssets: point.totalAssets * factor,
      totalLiabilities: point.totalLiabilities * factor,
    };
  });
}
