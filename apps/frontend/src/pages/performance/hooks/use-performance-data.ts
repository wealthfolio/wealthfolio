import { calculatePerformanceHistory } from "@/adapters";
import { isAccountPerformancePending } from "@/lib/backend-error";
import { QueryKeys } from "@/lib/query-keys";
import type { AccountScope, PerformanceResult, TrackedItem } from "@/lib/types";
import { keepPreviousData, useQueries, type UseQueryResult } from "@tanstack/react-query";
import { calendarDateFromLocalDate, useDateFormatting } from "@wealthfolio/ui";
import { format } from "date-fns";
import { DateRange } from "react-day-picker";
import { useTranslation } from "react-i18next";
import { performanceViewSeries } from "@/lib/performance";
import { ALL_TIME_START_DATE } from "@/lib/performance-date-range";
import { earliestPerformanceStartDate } from "../performance-chart-series";

/** The first date of a loaded result's series. */
function seriesStartDate(query: UseQueryResult<PerformanceResult> | undefined): string | undefined {
  if (!query?.isSuccess) return undefined;
  // A holdings account over its full history has no curve; its period
  // still says where it starts.
  return (
    performanceViewSeries(query.data, "twr")[0]?.date ??
    performanceViewSeries(query.data, "moneyWeighted")[0]?.date ??
    query.data.period?.startDate ??
    undefined
  );
}

/** The first date of the earliest series among the loaded results. */
function earliestSeriesDate(queries: UseQueryResult<PerformanceResult>[]): string | undefined {
  const firstDates = queries.flatMap((query) => {
    const first = seriesStartDate(query);
    return first ? [first] : [];
  });
  return firstDates.length
    ? firstDates.reduce((earliest, date) => (date < earliest ? date : earliest))
    : undefined;
}

/**
 * Hook to calculate cumulative returns for a list of comparison items.
 * Uses the user-selected date range directly for queries, except when the
 * caller passes `undefined` to request all-time performance.
 *
 * @param selectedItems List of comparison items to calculate cumulative returns for.
 * @param dateRange The date range for the calculation period.
 * @param trackingMode Optional tracking mode for accounts ("HOLDINGS" or "TRANSACTIONS").
 *                     Used for SOTA performance calculations in HOLDINGS mode.
 *
 * @returns An object containing the calculated cumulative returns data,
 *          a boolean indicating whether the data is loading,
 *          a boolean indicating whether there are any errors,
 *          an array of error messages,
 *          and a formatted display date range string.
 */
export function useCalculatePerformanceHistory({
  selectedItems,
  dateRange,
  trackingMode,
  reportingCurrency,
  benchmarkScope,
  benchmarkStartItemId,
}: {
  selectedItems: TrackedItem[];
  dateRange: DateRange | undefined;
  reportingCurrency?: "account";
  trackingMode?: "HOLDINGS" | "TRANSACTIONS";
  /** Benchmarks replay this scope's deposits and withdrawals for their money-weighted view. */
  benchmarkScope?: AccountScope;
  /**
   * Benchmarks start on this account's first day, the first account's when it
   * names none or a benchmark, so they show what they did over its days.
   */
  benchmarkStartItemId?: string | null;
}) {
  const formatting = useDateFormatting();
  const { t } = useTranslation();
  // Filter out invalid items (defensive: handles stale localStorage data)
  const validItems = selectedItems.filter(
    (item) =>
      item && typeof item.id === "string" && item.id && typeof item.type === "string" && item.type,
  );

  // Keep dates undefined for all-time queries so the backend can apply
  // inception semantics instead of treating "ALL" as an explicit bounded range.
  const startDate = dateRange?.from ? format(dateRange.from, "yyyy-MM-dd") : undefined;
  const endDate = dateRange?.to ? format(dateRange.to, "yyyy-MM-dd") : undefined;
  const isAllTime = dateRange === undefined;
  // Enable query for all-time (`dateRange === undefined`) or valid bounded ranges.
  const enabled = isAllTime || (!!startDate && !!endDate);

  const performanceQuery = (
    item: TrackedItem,
    itemStartDate: string | undefined,
    itemEnabled: boolean,
  ) => {
    const accountFilter = item.type === "account" ? item.accountScope : benchmarkScope;

    const native = item.type === "account" && !accountFilter && reportingCurrency === "account";
    return {
      queryKey: [
        QueryKeys.PERFORMANCE_HISTORY,
        item.type,
        item.id,
        accountFilter,
        itemStartDate,
        endDate,
        trackingMode,
        ...(native ? ["account"] : []),
      ],
      meta: { accountPerformance: native },
      queryFn: () =>
        calculatePerformanceHistory(
          item.type,
          item.id,
          itemStartDate,
          endDate,
          // Only pass trackingMode for accounts, not for symbols
          item.type === "account" ? trackingMode : undefined,
          accountFilter,
          ...(native ? (["account"] as const) : []),
        ),
      enabled: itemEnabled,
      staleTime: 30 * 1000,
      retry: false,
      placeholderData: keepPreviousData,
    };
  };

  const accountItems = validItems.filter((item) => item.type !== "symbol");
  const symbolItems = validItems.filter((item) => item.type === "symbol");

  const accountQueries = useQueries({
    queries: accountItems.map((item) => performanceQuery(item, startDate, enabled)),
  });

  // Benchmarks start where the highlighted account starts, in every period, and
  // load again when another account is highlighted: the line and its figure
  // then cover the same days as the account's. Without that start (no account,
  // or it failed or has no history), a bounded benchmark starts with the range
  // and an all-time one where the other accounts start: without a start date
  // the backend gives a symbol only its last year, so its line would be short.
  // All-time benchmarks compared without any account load their whole history.
  const settled = (query: UseQueryResult<PerformanceResult>) => query.isSuccess || query.isError;
  const startAccountIndex = accountItems.findIndex((item) => item.id === benchmarkStartItemId);
  const startAccountQuery = accountQueries[Math.max(startAccountIndex, 0)];
  const startAccountDate = seriesStartDate(startAccountQuery);
  const fallbackStartDate = !isAllTime
    ? startDate
    : accountItems.length > 0
      ? earliestSeriesDate(accountQueries)
      : ALL_TIME_START_DATE;
  // An incomplete range sends no request, so nothing is waited for.
  const waitingForAccounts =
    enabled &&
    startAccountQuery !== undefined &&
    (!settled(startAccountQuery) ||
      (startAccountDate === undefined && isAllTime && !accountQueries.every(settled)));
  const symbolStartDate = startAccountDate ?? fallbackStartDate;

  const symbolQueries = useQueries({
    queries: symbolItems.map((item) =>
      performanceQuery(item, symbolStartDate, enabled && !waitingForAccounts),
    ),
  });

  // Results in the order the items were selected.
  const performanceQueries = validItems.map((item) =>
    item.type === "symbol"
      ? symbolQueries[symbolItems.indexOf(item)]
      : accountQueries[accountItems.indexOf(item)],
  );
  // A waiting benchmark sits on its start-less key, which can hold an earlier
  // one-year result or error: report it as loading and leave it out.
  const isWaiting = (index: number) => waitingForAccounts && validItems[index].type === "symbol";

  // A save refetches before the projection finishes. React Query retains the
  // last result for this key until the portfolio completion event refetches it.
  const pending = (query: UseQueryResult<PerformanceResult>) =>
    reportingCurrency === "account" && isAccountPerformancePending(query.error);
  const failed = (query: UseQueryResult<PerformanceResult>) => query.isError && !pending(query);
  const isLoading = performanceQueries.some(
    (query, index) => query.isLoading || isWaiting(index) || (pending(query) && !query.data),
  );
  const failedQueries = performanceQueries.filter(
    (query, index) => failed(query) && !isWaiting(index),
  );
  const hasErrors = failedQueries.length > 0;
  const errorMessages = failedQueries
    .map((query) => query.error)
    .filter(Boolean)
    .map((error) => (error instanceof Error ? error.message : String(error)));

  // Format chart data directly from query results
  const chartData = performanceQueries
    .map((query, index) => {
      if (isWaiting(index) || failed(query) || !query.data) return null;

      const item = validItems[index];
      const symbolName =
        item.type === "symbol" && item.name !== item.id ? `${item.name} (${item.id})` : item.name;
      return {
        ...query.data,
        id: item.id,
        type: item.type,
        name: item.type === "symbol" ? symbolName : item.name,
      };
    })
    .filter(Boolean);

  const displayStartDate = dateRange?.from
    ? formatting.formatCalendarDate(calendarDateFromLocalDate(dateRange.from))
    : "";

  const displayEndDate = dateRange?.to
    ? formatting.formatCalendarDate(calendarDateFromLocalDate(dateRange.to))
    : "";

  const displayDateRange =
    dateRange === undefined
      ? t("ui:interval.ALL")
      : displayStartDate && displayEndDate
        ? `${displayStartDate} - ${displayEndDate}`
        : t("performance:compare_over_time");

  // Bounded and placeholder results do not describe the selected items'
  // inception. Derive this display-only anchor without fetching more history.
  const allTimeFrom = isAllTime
    ? earliestPerformanceStartDate(
        performanceQueries.flatMap((query, index) =>
          !isWaiting(index) && query.isSuccess && !query.isPlaceholderData ? [query.data] : [],
        ),
      )
    : undefined;

  return {
    data: chartData,
    isRecalculating: performanceQueries.some(pending),
    allTimeFrom,
    isLoading,
    hasErrors,
    errorMessages,
    queries: performanceQueries,
    formattedStartDate: startDate,
    formattedEndDate: endDate,
    /** The start benchmarks were requested from, when they have one. */
    benchmarkStartDate: symbolStartDate,
    displayDateRange,
  };
}
