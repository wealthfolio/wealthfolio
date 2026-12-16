// Intraday observations supply the shape of the short-period performance curve.
// The dashboard performance summary and daily valuations supply its baseline.
import { getIntradayValuations, isWeb } from "@/adapters";
import type { HistoryChartData } from "@/components/history-chart";
import { formatZonedDateKey } from "@/features/spending/lib/timezone";
import { parseLocalDate } from "@/lib/utils";
import { QueryKeys } from "@/lib/query-keys";
import type { AccountScope, ReturnMethod } from "@/lib/types";
import { fromAbsolute } from "@internationalized/date";
import { useQuery } from "@tanstack/react-query";
import type { TimePeriod as UITimePeriod } from "@wealthfolio/ui";
import { subBusinessDays } from "date-fns";
import { useMemo } from "react";

// Regular North American session (9:30-16:00 ET); bars exclude extended hours.
const REGULAR_SESSION_MS = 6.5 * 60 * 60 * 1000;

/** Strip changes in contributed capital at each observation, including
 * retroactive ledger entries that first appear partway through a session. */
export function performanceCurve(
  points: HistoryChartData[],
  opening: HistoryChartData | undefined,
  endpoint: HistoryChartData | undefined,
  gain: number | null,
): HistoryChartData[] {
  const first = opening ?? points.find((point) => !point.isUnavailable);
  if (!first) return points;
  // Scope-level flows can differ from summed contributions. Reconcile to
  // the engine only when the recorded balance is the performance endpoint.
  const last = points.at(-1);
  const anchor =
    opening && gain != null && last && matchesValuation(last, endpoint)
      ? last.netContribution + (opening.totalValue + gain - last.totalValue)
      : first.netContribution;
  return points.map((point) => ({
    ...point,
    balanceValue: point.totalValue,
    totalValue:
      point === opening ? opening.totalValue : point.totalValue - (point.netContribution - anchor),
  }));
}

export function matchesValuation(point: HistoryChartData, end?: HistoryChartData) {
  return (
    !!end &&
    !end.isUnavailable &&
    point.date.slice(0, 10) === end.date &&
    point.currency === end.currency &&
    (point.balanceValue ?? point.totalValue) === end.totalValue &&
    point.netContribution === end.netContribution
  );
}

export function getDashboardChartGain(
  point: HistoryChartData,
  first: HistoryChartData,
  method?: ReturnMethod,
): { amount: number | null; percent: number | null } {
  if (first.isUnavailable || point.currency !== first.currency) {
    return { amount: null, percent: null };
  }
  const netDeposits =
    point.balanceValue === undefined ? point.netContribution - first.netContribution : 0;
  const amount = point.totalValue - first.totalValue - netDeposits;
  // Observations expose net capital only. Include positive contributions
  // in capital at work for time-weighted periods. At the actual endpoint
  // the caller uses the engine's exact return, including gross flows.
  const inflow =
    method === "timeWeighted" && point.balanceValue !== undefined
      ? Math.max(0, point.balanceValue - point.totalValue)
      : 0;
  const capital = first.totalValue + inflow;
  return { amount, percent: capital > 0 ? amount / capital : null };
}

interface IntradayInput {
  selectedInterval: UITimePeriod | null;
  scope: AccountScope;
  scopeKey: string;
  baseCurrency: string;
}

export function useDashboardIntraday({
  selectedInterval,
  scope,
  scopeKey,
  baseCurrency,
}: IntradayInput) {
  // The web 1D chart can show one observed point as a dot.
  const intradayRange =
    selectedInterval === "1D" || selectedInterval === "1W" ? selectedInterval : null;
  const minimumPoints = isWeb && intradayRange === "1D" ? 1 : 2;
  const { data: intradayPoints, isLoading: isIntradayLoading } = useQuery({
    // Include the display/base currency so a settings transition cannot reuse
    // a curve calculated for the previous currency and merely relabel it.
    queryKey: [
      QueryKeys.HISTORY_VALUATION,
      "intraday",
      scopeKey,
      ...(isWeb ? [baseCurrency] : []),
      intradayRange,
    ],
    queryFn: () => getIntradayValuations(scope, intradayRange!),
    enabled: intradayRange !== null,
    staleTime: 5 * 60 * 1000,
    refetchInterval: 5 * 60 * 1000,
    retry: 1,
  });

  const lastDayPoint =
    intradayRange === "1D" && intradayPoints && intradayPoints.length >= minimumPoints
      ? intradayPoints.at(-1)
      : undefined;
  const sessionDate = lastDayPoint
    ? formatZonedDateKey(new Date(lastDayPoint.timestamp), "America/New_York")
    : undefined;
  // Before the open or over a weekend the last observed session may be Friday.
  const sessionRange = useMemo(() => {
    if (!sessionDate) return undefined;
    const to = parseLocalDate(sessionDate);
    return { from: subBusinessDays(to, 1), to };
  }, [sessionDate]);

  return {
    intradayRange,
    minimumPoints,
    intradayPoints,
    lastWebDayPoint: isWeb ? lastDayPoint : undefined,
    sessionDate,
    sessionRange,
    isIntradayLoading,
  };
}

interface DashboardChartInput {
  intraday: ReturnType<typeof useDashboardIntraday>;
  totalValue: number;
  baseCurrency: string;
  dailyChartData: HistoryChartData[];
}

export function useDashboardChart({
  intraday,
  totalValue,
  baseCurrency,
  dailyChartData,
}: DashboardChartInput) {
  const { intradayRange, minimumPoints, intradayPoints, lastWebDayPoint } = intraday;
  const dailyEndpoint = dailyChartData.at(-1);
  // A ledger correction can leave a session's saved observations on an old
  // cash-flow basis. Anchor them to the corrected daily endpoint while
  // preserving their timestamps and point-to-point changes.
  const correctedDayEndpoint =
    lastWebDayPoint !== undefined &&
    dailyEndpoint !== undefined &&
    !dailyEndpoint.isUnavailable &&
    dailyEndpoint.currency === baseCurrency &&
    dailyEndpoint.date === intraday.sessionDate &&
    // Ignore rounding noise between the daily and intraday aggregations.
    Math.abs(dailyEndpoint.netContribution - lastWebDayPoint.netContributionBase) > 0.005
      ? dailyEndpoint
      : undefined;

  const chartData = useMemo<HistoryChartData[]>(() => {
    if (intradayRange && intradayPoints && intradayPoints.length >= minimumPoints) {
      const last = intradayPoints[intradayPoints.length - 1];
      const lastDay = last.timestamp.slice(0, 10);
      // Native curves are reconstructed from daily anchors and follow the live
      // balance on their final day. Web observations otherwise stay as recorded.
      const nativeAnchor = !isWeb && totalValue > 0 ? totalValue : last.totalValueBase;
      const valueAnchor = correctedDayEndpoint?.totalValue ?? nativeAnchor;
      const valueOffset = valueAnchor - last.totalValueBase;
      const contributionOffset = correctedDayEndpoint
        ? correctedDayEndpoint.netContribution - last.netContributionBase
        : 0;
      return intradayPoints.map((point) => ({
        date: point.timestamp,
        totalValue:
          point.totalValueBase +
          (correctedDayEndpoint || point.timestamp.startsWith(lastDay) ? valueOffset : 0),
        netContribution: point.netContributionBase + contributionOffset,
        currency: baseCurrency,
      }));
    }
    return dailyChartData;
  }, [
    intradayRange,
    intradayPoints,
    minimumPoints,
    correctedDayEndpoint,
    totalValue,
    dailyChartData,
    baseCurrency,
  ]);

  // 1D shows a single session: span all of it so a half-finished day fills half
  // the chart instead of stretching across the full width.
  const timeDomain = useMemo((): [number, number] | undefined => {
    if (intradayRange !== "1D" || chartData === dailyChartData || !intradayPoints) {
      return undefined;
    }
    const firstPoint = Date.parse(intradayPoints[0].timestamp);
    const lastPoint = Date.parse(intradayPoints[intradayPoints.length - 1].timestamp);
    // Web observations use the New York session date even if recording starts late.
    const open = isWeb
      ? fromAbsolute(firstPoint, "America/New_York")
          .set({ hour: 9, minute: 30, second: 0, millisecond: 0 })
          .toDate()
          .getTime()
      : firstPoint;
    return [open, Math.max(open + REGULAR_SESSION_MS, lastPoint)];
  }, [intradayRange, intradayPoints, chartData, dailyChartData]);

  return {
    chartData,
    timeDomain,
    hasIntradayData: chartData !== dailyChartData,
  };
}
