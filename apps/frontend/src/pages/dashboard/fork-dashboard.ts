// Fork: dashboard behaviour attached to upstream's DashboardContent through
// hooks, so the upstream component keeps its own data flow and markup.
// - 1D: the headline gain sums holding moves for the observed session.
// - 1D/1W: the chart uses intraday values, with a faint guide where the period started.
// - Other periods: money-weighted return beside the simple return.
import { getIntradayValuations, isWeb } from "@/adapters";
import type { HistoryChartData } from "@/components/history-chart";
import { formatZonedDateKey } from "@/features/spending/lib/timezone";
import { performanceMoneyWeightedReturn, summarizeDayChange } from "@/lib/fork-performance";
import { performancePeriodPnl, performanceSummaryReturn } from "@/lib/performance";
import { QueryKeys } from "@/lib/query-keys";
import type { AccountScope, Holding } from "@/lib/types";
import { fromAbsolute } from "@internationalized/date";
import { useQuery } from "@tanstack/react-query";
import type { TimePeriod as UITimePeriod } from "@wealthfolio/ui";
import { useMemo } from "react";

// Regular North American session (9:30-16:00 ET); bars exclude extended hours.
const REGULAR_SESSION_MS = 6.5 * 60 * 60 * 1000;

type PerformanceSummary = Parameters<typeof performancePeriodPnl>[0];

export function getDashboardChartGain(
  point: HistoryChartData,
  first: HistoryChartData,
  referenceValue: number | undefined,
  returnBase?: number,
): { amount: number | null; percent: number | null } {
  if (first.isUnavailable || point.currency !== first.currency) {
    return { amount: null, percent: null };
  }
  const startValue = referenceValue ?? first.totalValue;
  const netDeposits = point.netContribution - first.netContribution;
  const amount = point.totalValue - startValue - netDeposits;
  const denominator = returnBase ?? startValue;
  return { amount, percent: denominator > 0 ? amount / denominator : null };
}

interface DashboardGainInput {
  isDayChange: boolean;
  hasIncompletePeriod: boolean;
  holdings: Holding[] | undefined;
  totalValue: number;
  performance: PerformanceSummary;
  isPerformanceLoading: boolean;
  isHoldingsLoading: boolean;
  isHoldingsComplete: boolean;
  isCurrentValuationLoading: boolean;
}

export function useDashboardGain({
  isDayChange,
  hasIncompletePeriod,
  holdings,
  totalValue,
  performance,
  isPerformanceLoading,
  isHoldingsLoading,
  isHoldingsComplete,
  isCurrentValuationLoading,
}: DashboardGainInput) {
  const dayChange = useMemo(
    () =>
      isDayChange && isHoldingsComplete && !isCurrentValuationLoading && !hasIncompletePeriod
        ? summarizeDayChange(holdings ?? [], totalValue)
        : null,
    [
      isDayChange,
      isHoldingsComplete,
      isCurrentValuationLoading,
      hasIncompletePeriod,
      holdings,
      totalValue,
    ],
  );
  return {
    dayChange,
    gainLossAmount: hasIncompletePeriod
      ? null
      : isDayChange
        ? (dayChange?.amount ?? null)
        : performancePeriodPnl(performance),
    simpleReturn: hasIncompletePeriod
      ? null
      : isDayChange
        ? (dayChange?.percent ?? null)
        : performanceSummaryReturn(performance),
    moneyWeightedReturn:
      hasIncompletePeriod || isDayChange ? null : performanceMoneyWeightedReturn(performance),
    isGainLoading: isDayChange
      ? isHoldingsLoading || isCurrentValuationLoading
      : isPerformanceLoading,
  };
}

interface DashboardChartInput {
  selectedInterval: UITimePeriod | null;
  scope: AccountScope;
  scopeKey: string;
  totalValue: number;
  baseCurrency: string;
  timezone?: string | null;
  dailyChartData: HistoryChartData[];
}

export function useDashboardChart({
  selectedInterval,
  scope,
  scopeKey,
  totalValue,
  baseCurrency,
  timezone,
  dailyChartData,
}: DashboardChartInput) {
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

  const lastWebDayPoint = isWeb && intradayRange === "1D" ? intradayPoints?.at(-1) : undefined;
  const dailyEndpoint = dailyChartData.at(-1);
  // A ledger correction can leave a session's saved observations on an old
  // cash-flow basis. Anchor them to the corrected daily endpoint while
  // preserving their timestamps and point-to-point changes.
  const correctedDayEndpoint =
    lastWebDayPoint !== undefined &&
    dailyEndpoint !== undefined &&
    !dailyEndpoint.isUnavailable &&
    dailyEndpoint.currency === baseCurrency &&
    dailyEndpoint.date === formatZonedDateKey(new Date(lastWebDayPoint.timestamp), timezone) &&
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
    if (selectedInterval !== "1D" || chartData === dailyChartData || !intradayPoints) {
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
  }, [selectedInterval, intradayPoints, chartData, dailyChartData]);

  return {
    chartData,
    timeDomain,
    sessionDate: lastWebDayPoint
      ? formatZonedDateKey(new Date(lastWebDayPoint.timestamp), "America/New_York")
      : undefined,
    isIntradayLoading,
    hasIntradayData: chartData !== dailyChartData,
  };
}
