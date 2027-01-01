import type { PerformanceChartSeries } from "@/components/performance-chart";
import { valuationHistoryQuery } from "@/hooks/use-valuation-history";
import type { AccountValuation, DateRange, ReturnData, TrackedItem } from "@/lib/types";
import { isValuationComplete } from "@/lib/valuation";
import { useQueries, type UseQueryResult } from "@tanstack/react-query";
import { format, parseISO, subDays } from "date-fns";
import { useCallback, useMemo } from "react";

/**
 * An account's daily values in base currency. A day the engine could only partly
 * value is left out: its total is too low.
 */
function valuationPoints(rows: AccountValuation[], startDate: string | undefined): ReturnData[] {
  const points = rows
    .filter((row) => isValuationComplete(row.valueStatus))
    .map((row) => ({ date: row.valuationDate, value: Number(row.totalValueBase) }));
  const first = rows[0];
  // Every calendar day has a row, so one that starts after the period does is the
  // account's first: its line rises from zero. An account already open when the
  // period starts keeps its value there.
  const opensInPeriod =
    first && isValuationComplete(first.valueStatus) && first.valuationDate > (startDate ?? "");
  if (!opensInPeriod) return points;
  const dayBefore = format(subDays(parseISO(first.valuationDate), 1), "yyyy-MM-dd");
  return [{ date: dayBefore, value: 0 }, ...points];
}

/**
 * The value over time of each account and portfolio in a comparison, as chart lines.
 * Benchmarks have no account value, so they are left out. Without a range it covers
 * each item's whole history.
 */
export function useValuationSeries({
  items,
  dateRange,
  enabled,
}: {
  items: TrackedItem[];
  dateRange: DateRange | undefined;
  enabled: boolean;
}) {
  const accountItems = useMemo(() => items.filter((item) => item.type === "account"), [items]);
  const startDate = dateRange?.from ? format(dateRange.from, "yyyy-MM-dd") : undefined;

  // Kept between renders, so a finger drag on the chart doesn't rebuild every line.
  const combine = useCallback(
    (queries: UseQueryResult<AccountValuation[], Error>[]) => ({
      series: queries.flatMap((query, index): PerformanceChartSeries[] => {
        const returns = valuationPoints(query.data ?? [], startDate);
        const { id, name } = accountItems[index];
        return returns.length > 0 ? [{ id, name, type: "account", returns }] : [];
      }),
      // Only from a complete last day: an earlier value would pass for the current one.
      endValues: new Map(
        queries.flatMap((query, index): [string, number][] => {
          const last = query.data?.at(-1);
          return last && isValuationComplete(last.valueStatus)
            ? [[accountItems[index].id, Number(last.totalValueBase)]]
            : [];
        }),
      ),
      currency: queries.find((query) => query.data?.length)?.data?.[0].baseCurrency,
      isLoading: queries.some((query) => query.isLoading),
      errorMessages: queries.flatMap((query) => (query.error ? [query.error.message] : [])),
    }),
    [accountItems, startDate],
  );

  return useQueries({
    queries: accountItems.map((item) =>
      valuationHistoryQuery(
        dateRange,
        item.accountScope ?? { type: "account", accountId: item.id },
        { enabled },
      ),
    ),
    combine,
  });
}
