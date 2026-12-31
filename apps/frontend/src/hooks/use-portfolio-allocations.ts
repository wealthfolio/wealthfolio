import { keepPreviousData, useQuery } from "@tanstack/react-query";
import { AccountScope, HoldingTypeFilter, PortfolioAllocations } from "@/lib/types";
import { getPortfolioAllocations } from "@/adapters";
import { QueryKeys } from "@/lib/query-keys";

interface UsePortfolioAllocationsOptions {
  keepPreviousData?: boolean;
  /** Counts only these holding types; omit to count every holding. */
  holdingTypes?: HoldingTypeFilter;
}

export function usePortfolioAllocations(
  accountFilter: AccountScope,
  options: UsePortfolioAllocationsOptions = {},
) {
  const isEnabled = accountFilter.type !== "account" || accountFilter.accountId.trim().length > 0;

  const {
    data: allocations,
    isLoading,
    isError,
    error,
    refetch,
  } = useQuery<PortfolioAllocations, Error>({
    queryKey: [QueryKeys.PORTFOLIO_ALLOCATIONS, accountFilter, options.holdingTypes ?? null],
    queryFn: () => getPortfolioAllocations(accountFilter, options.holdingTypes),
    enabled: isEnabled,
    placeholderData: options.keepPreviousData ? keepPreviousData : undefined,
  });

  return { allocations, isLoading, isError, error, refetch };
}
