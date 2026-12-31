import { useMemo } from "react";
import { useQuery } from "@tanstack/react-query";
import { useAccounts } from "@/hooks/use-accounts";
import { AccountPurpose } from "@/lib/constants";
import { AccountScope, HoldingsListResponse } from "@/lib/types";
import { getHoldingsList } from "@/adapters";
import { QueryKeys } from "@/lib/query-keys";
import { isHoldingsScopeReady } from "@/lib/holdings-scope";

interface UseHoldingsOptions {
  includeClosed?: boolean;
  enabled?: boolean;
}

interface UseHoldingsWithClosedProbeOptions {
  includeClosed: boolean;
  probeClosedWhenEmpty: boolean;
}

export function useHoldings(accountFilter: AccountScope, options: UseHoldingsOptions = {}) {
  const includeClosed = options.includeClosed ?? false;
  const hasValidScope = (() => {
    switch (accountFilter.type) {
      case "account":
        return accountFilter.accountId.trim().length > 0;
      case "accounts":
        return accountFilter.accountIds.length > 0;
      case "portfolio":
        return accountFilter.portfolioId.trim().length > 0;
      case "all":
        return true;
      default:
        return false;
    }
  })();
  const isEnabled = hasValidScope && (options.enabled ?? true);

  const { data, dataUpdatedAt, isLoading, isFetching, isError, error } = useQuery<
    HoldingsListResponse,
    Error
  >({
    queryKey: [QueryKeys.HOLDINGS, accountFilter, { includeClosed }],
    queryFn: () => getHoldingsList(accountFilter, { includeClosed }),
    enabled: isEnabled,
  });

  const holdings = data?.holdings ?? [];
  const incompleteAccounts = data?.incompleteAccounts ?? [];
  const isUnavailable =
    isError || incompleteAccounts.some((account) => account.status === "unavailable");
  // Accounts mid-calculation keep their last holdings in the response.
  const isComplete =
    data !== undefined && !isUnavailable && isHoldingsScopeReady(incompleteAccounts);
  const isUpdating = incompleteAccounts.some((account) => account.status === "pending");
  const scopeError = error ?? (isUnavailable ? new Error("Holdings are unavailable") : null);
  return {
    holdings,
    incompleteAccounts,
    isComplete,
    isUpdating,
    isUnavailable,
    dataUpdatedAt,
    isLoading,
    isFetching,
    isError: isUnavailable,
    error: scopeError,
  };
}

/**
 * Holdings of every account, also those left out of Investments: for a security's own
 * page and searches, which `{ type: "all" }` would answer for the Investments totals.
 */
export function useEveryAccountHoldings(options: UseHoldingsOptions = {}) {
  const isEnabled = options.enabled ?? true;
  const { accounts, isLoading: isLoadingAccounts } = useAccounts({
    filterActive: false,
    accountPurpose: AccountPurpose.HOLDINGS,
  });
  const scope = useMemo<AccountScope>(
    () =>
      accounts.length > 0
        ? { type: "accounts", accountIds: accounts.map((account) => account.id) }
        : { type: "all" },
    [accounts],
  );
  const query = useHoldings(scope, { ...options, enabled: isEnabled && !isLoadingAccounts });
  return { ...query, isLoading: isEnabled && (isLoadingAccounts || query.isLoading) };
}

export function useHoldingsWithClosedProbe(
  accountFilter: AccountScope,
  options: UseHoldingsWithClosedProbeOptions,
) {
  const primaryQuery = useHoldings(accountFilter, { includeClosed: options.includeClosed });
  const shouldProbeClosedPositions =
    options.probeClosedWhenEmpty &&
    !options.includeClosed &&
    primaryQuery.isComplete &&
    !primaryQuery.isLoading &&
    primaryQuery.holdings.length === 0;
  const closedProbeQuery = useHoldings(accountFilter, {
    includeClosed: true,
    enabled: shouldProbeClosedPositions,
  });

  return {
    ...primaryQuery,
    isLoading: primaryQuery.isLoading || (shouldProbeClosedPositions && closedProbeQuery.isLoading),
    hasHiddenClosedPositions: shouldProbeClosedPositions && closedProbeQuery.holdings.length > 0,
  };
}
