// The dashboard uses observed balances and the performance period's opening valuation.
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

/** Keep the observed balance intact. Only capital added or removed since
 * the opening valuation moves break-even. All Time starts before funding. */
export function withBreakEven(
  points: HistoryChartData[],
  opening: HistoryChartData | undefined,
  endpoint: HistoryChartData | undefined,
  gain: number | null,
  isAllTime: boolean,
): HistoryChartData[] {
  if (isAllTime) {
    return points.map((point) =>
      !point.isUnavailable && Number.isFinite(point.netContribution)
        ? { ...point, breakEven: point.netContribution }
        : point,
    );
  }
  if (!opening || opening.isUnavailable || !Number.isFinite(opening.netContribution)) return points;

  // The performance engine nets transfers within the selected accounts.
  // Reconcile the final contribution level only when the endpoint matches.
  // Changing just the last dot would invent a second step days after a flow.
  const last = points.at(-1);
  const finalLevel =
    last && gain != null && matchesValuation(last, endpoint) ? last.totalValue - gain : undefined;
  let lastChange = points.length;
  while (lastChange > 0 && points[lastChange - 1].netContribution === last?.netContribution) {
    lastChange--;
  }
  const hasChange = lastChange > 0 || last?.netContribution !== opening.netContribution;

  return points.map((point, index) => {
    if (
      point.isUnavailable ||
      point.currency !== opening.currency ||
      point.date.slice(0, 10) < opening.date
    ) {
      return point;
    }
    const breakEven =
      hasChange && index >= lastChange && finalLevel != null
        ? finalLevel
        : opening.totalValue + (point.netContribution - opening.netContribution);
    return Number.isFinite(breakEven) ? { ...point, breakEven } : point;
  });
}

export function matchesValuation(point: HistoryChartData, end?: HistoryChartData) {
  return (
    !!end &&
    !end.isUnavailable &&
    point.date.slice(0, 10) === end.date &&
    point.currency === end.currency &&
    point.totalValue === end.totalValue &&
    point.netContribution === end.netContribution
  );
}

export function getDashboardChartGain(
  point: HistoryChartData,
  first: HistoryChartData,
  method?: ReturnMethod,
): { amount: number | null; percent: number | null } {
  if (point.breakEven == null || first.isUnavailable || point.currency !== first.currency) {
    return { amount: null, percent: null };
  }
  const amount = point.totalValue - point.breakEven;
  // Observations expose net capital only. Include positive contributions
  // in capital at work for time-weighted periods. At the actual endpoint
  // the caller uses the engine's exact return, including gross flows.
  const inflow = method === "timeWeighted" ? Math.max(0, point.breakEven - first.totalValue) : 0;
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
  dailyCalculatedAt?: string;
  currentAsOf?: string | null;
}

export function useDashboardChart({
  intraday,
  totalValue,
  baseCurrency,
  dailyChartData,
  dailyCalculatedAt,
  currentAsOf,
}: DashboardChartInput) {
  const { intradayRange, minimumPoints, intradayPoints, lastWebDayPoint } = intraday;
  const dailyEndpoint = dailyChartData.at(-1);
  const lastSample =
    intradayRange && intradayPoints && intradayPoints.length >= minimumPoints
      ? intradayPoints.at(-1)
      : undefined;
  const livePoint = useMemo(() => {
    if (
      !isWeb ||
      !lastSample ||
      !dailyEndpoint ||
      dailyEndpoint.isUnavailable ||
      dailyEndpoint.currency !== baseCurrency ||
      !Number.isFinite(dailyEndpoint.netContribution)
    ) {
      return undefined;
    }

    // Only bridge the observed session. A weekend recalculation must not extend Friday.
    const lastTime = Date.parse(lastSample.timestamp);
    const session = formatZonedDateKey(new Date(lastTime), "America/New_York");
    if (dailyEndpoint.date !== session) return undefined;
    const close = fromAbsolute(lastTime, "America/New_York")
      .set({ hour: 16, minute: 0, second: 0, millisecond: 0 })
      .toDate()
      .getTime();
    const until = Math.min(close, Date.now());

    // Use the newest actual data, never the time the page fetched the balance.
    const dailyTime = Date.parse(dailyCalculatedAt ?? "");
    const currentTime = Date.parse(currentAsOf ?? "");
    const hasDaily = dailyTime > lastTime && dailyTime <= until;
    const hasCurrent = currentTime > lastTime && currentTime <= until;
    if (!hasDaily && !hasCurrent) return undefined;
    const useCurrent = hasCurrent && (!hasDaily || currentTime >= dailyTime);
    const value = useCurrent ? totalValue : dailyEndpoint.totalValue;
    if (!Number.isFinite(value)) return undefined;
    return {
      ...dailyEndpoint,
      date: new Date(useCurrent ? currentTime : dailyTime).toISOString(),
      totalValue: value,
    };
  }, [lastSample, dailyEndpoint, baseCurrency, dailyCalculatedAt, currentAsOf, totalValue]);

  // A ledger correction can leave a session's saved observations on an old
  // cash-flow basis. Anchor them to the corrected daily endpoint while
  // preserving their timestamps and point-to-point changes.
  const correctedDayEndpoint =
    !livePoint &&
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
      const observations = intradayPoints.map((point) => ({
        date: point.timestamp,
        totalValue:
          point.totalValueBase +
          (correctedDayEndpoint || point.timestamp.startsWith(lastDay) ? valueOffset : 0),
        netContribution: point.netContributionBase + contributionOffset,
        currency: baseCurrency,
      }));
      if (livePoint) observations.push(livePoint);
      return observations;
    }
    return dailyChartData;
  }, [
    intradayRange,
    intradayPoints,
    minimumPoints,
    correctedDayEndpoint,
    livePoint,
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
