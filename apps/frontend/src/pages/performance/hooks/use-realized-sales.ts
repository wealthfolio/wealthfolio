import { getRealizedSales } from "@/adapters";
import { QueryKeys } from "@/lib/query-keys";
import type { DateRange, TrackedItem } from "@/lib/types";
import { useQuery } from "@tanstack/react-query";
import { format } from "date-fns";

/**
 * The sales of an account or portfolio in the page's period. Without a range
 * it asks for every sale, as the page's All time does.
 */
export function useRealizedSales({
  item,
  dateRange,
  enabled,
}: {
  item: TrackedItem;
  dateRange: DateRange | undefined;
  enabled: boolean;
}) {
  const filter = item.accountScope ?? { type: "account" as const, accountId: item.id };
  const startDate = dateRange?.from ? format(dateRange.from, "yyyy-MM-dd") : undefined;
  const endDate = dateRange?.to ? format(dateRange.to, "yyyy-MM-dd") : undefined;
  const isComplete = dateRange === undefined || (!!startDate && !!endDate);
  return useQuery({
    queryKey: [QueryKeys.REALIZED_SALES, filter, startDate, endDate],
    queryFn: () => getRealizedSales(filter, startDate, endDate),
    enabled: enabled && item.type === "account" && isComplete,
    staleTime: 30 * 1000,
    retry: false,
    // No placeholder: another period's sales would show under this period's dates.
  });
}
