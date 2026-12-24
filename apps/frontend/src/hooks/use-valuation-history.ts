import { useQuery, keepPreviousData } from "@tanstack/react-query";
import type { AccountScope, AccountValuation, DateRange } from "@/lib/types";
import { getHistoricalValuations } from "@/adapters";
import { QueryKeys } from "@/lib/query-keys";
import { format } from "date-fns";

interface UseValuationHistoryOptions {
  enabled?: boolean;
  /** Also covers liability accounts, such as credit cards. */
  includeLiabilities?: boolean;
}

export function useValuationHistory(
  dateRange: DateRange | undefined,
  filter: AccountScope = { type: "all" },
  options: UseValuationHistoryOptions = {},
) {
  const dateRangeMode = dateRange === undefined ? "all" : "range";
  const isEnabled = options.enabled ?? true;
  const includeLiabilities = options.includeLiabilities ?? false;
  const startDate = dateRange?.from ? format(dateRange.from, "yyyy-MM-dd") : undefined;
  const endDate = dateRange?.to ? format(dateRange.to, "yyyy-MM-dd") : undefined;
  const {
    data: valuationHistory,
    isLoading,
    isFetching,
    isPlaceholderData,
    isError,
  } = useQuery<AccountValuation[], Error>({
    queryKey: [
      ...QueryKeys.valuationHistory(filter),
      dateRangeMode,
      startDate ?? null,
      endDate ?? null,
      ...(includeLiabilities ? ["with-liabilities"] : []),
    ],
    queryFn: () => {
      if (dateRangeMode === "all") {
        return getHistoricalValuations(filter, undefined, undefined, { includeLiabilities });
      }

      if (!startDate || !endDate) {
        console.error("Invalid date range provided to useValuationHistory");
        return Promise.resolve([]);
      }

      return getHistoricalValuations(filter, startDate, endDate, { includeLiabilities });
    },
    enabled: isEnabled && (dateRangeMode === "all" || (!!startDate && !!endDate)),
    placeholderData: keepPreviousData,
  });

  return {
    valuationHistory,
    isLoading: isLoading || isFetching,
    /** The rows still belong to the previous range or scope. */
    isPlaceholderData,
    isError,
  };
}
