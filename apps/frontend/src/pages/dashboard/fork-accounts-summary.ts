// Fork: account rows on the dashboard.
// - 1D: each row uses the same session as the dashboard headline.
// - Managed accounts (manually priced holdings) get an in-place total editor.
import { getHoldingsList, performanceSummaryScopeKey } from "@/adapters";
import { useHoldings } from "@/hooks/use-holdings";
import { holdingsForSession, summarizeDayChange } from "@/lib/fork-performance";
import { managedHoldings } from "@/lib/managed-account";
import { performancePeriodPnl, performanceSummaryReturn } from "@/lib/performance";
import { QueryKeys } from "@/lib/query-keys";
import type {
  Account,
  AccountScope,
  CurrentAccountValuation,
  HoldingsListResponse,
  PerformanceSummaryMap,
  PerformanceSummaryScope,
} from "@/lib/types";
import { useQueries } from "@tanstack/react-query";
import { useMemo } from "react";

export interface PeriodGain {
  amount: number | null;
  percent: number | null;
}

// Module-level so useQueries keeps the combined result stable between renders.
function combineDayChangeHoldings(results: { data?: HoldingsListResponse; isLoading: boolean }[]) {
  return {
    data: results.map((result) => result.data?.holdings),
    incompleteAccounts: results.map((result) => result.data?.incompleteAccounts ?? []),
    isLoading: results.some((result) => result.isLoading),
  };
}

interface AccountPeriodGainsInput {
  isDayChange: boolean;
  sessionDate?: string;
  loadDetails?: boolean;
  performanceScopes: PerformanceSummaryScope[];
  performanceSummaries: PerformanceSummaryMap | undefined;
  isLoadingPerformanceSummaries: boolean;
  currentAccountValuations: CurrentAccountValuation[] | undefined;
}

/** Gains keyed by `performanceSummaryScopeKey`. */
export function useAccountPeriodGains({
  isDayChange,
  sessionDate,
  loadDetails = true,
  performanceScopes,
  performanceSummaries,
  isLoadingPerformanceSummaries,
  currentAccountValuations,
}: AccountPeriodGainsInput) {
  const dayChangeHoldings = useQueries({
    queries: (loadDetails && isDayChange ? performanceScopes : []).map((scope) => {
      const filter: AccountScope = { type: "accounts", accountIds: scope.accountIds };
      return {
        queryKey: [QueryKeys.HOLDINGS, filter, { includeClosed: false }],
        queryFn: () => getHoldingsList(filter),
      };
    }),
    combine: combineDayChangeHoldings,
  });
  const isLoadingPerformanceQueries =
    !loadDetails || (isDayChange ? dayChangeHoldings.isLoading : isLoadingPerformanceSummaries);

  const periodGains = useMemo((): Record<string, PeriodGain> => {
    const gains: Record<string, PeriodGain> = {};
    if (!isDayChange) {
      for (const [key, perf] of Object.entries(performanceSummaries ?? {})) {
        gains[key] = {
          amount: performancePeriodPnl(perf),
          percent: performanceSummaryReturn(perf),
        };
      }
      return gains;
    }
    const totals = new Map(
      (currentAccountValuations ?? []).map((valuation) => [
        valuation.accountId,
        valuation.totalValueBase,
      ]),
    );
    performanceScopes.forEach((scope, index) => {
      const holdings = dayChangeHoldings.data[index];
      const incompleteAccounts = dayChangeHoldings.incompleteAccounts[index] ?? [];
      if (!holdings || incompleteAccounts.length > 0) {
        gains[performanceSummaryScopeKey(scope.accountIds)] = { amount: null, percent: null };
        return;
      }
      const totalValueBase = scope.accountIds.reduce((sum, id) => sum + (totals.get(id) ?? 0), 0);
      const dayChange = summarizeDayChange(
        holdingsForSession(holdings, sessionDate),
        totalValueBase,
      );
      gains[performanceSummaryScopeKey(scope.accountIds)] = {
        amount: dayChange?.amount ?? null,
        percent: dayChange?.percent ?? null,
      };
    });
    return gains;
  }, [
    isDayChange,
    sessionDate,
    performanceSummaries,
    currentAccountValuations,
    performanceScopes,
    dayChangeHoldings.data,
    dayChangeHoldings.incompleteAccounts,
  ]);

  return { periodGains, isLoadingPerformanceQueries };
}

/** Manually priced holdings per managed account id. */
export function useManagedHoldingsByAccount(accounts: Account[], enabled = true) {
  const { holdings: allHoldings } = useHoldings({ type: "all" }, { enabled });
  return useMemo(
    () =>
      new Map(
        accounts.map((account) => [
          account.id,
          managedHoldings(allHoldings, account.id, account.currency),
        ]),
      ),
    [accounts, allHoldings],
  );
}

/** Manually priced holdings of one managed account (account page), or null. */
export function useManagedAccountHoldings(account: Account | undefined) {
  const { holdings: allHoldings } = useHoldings({ type: "all" });
  return useMemo(
    () => (account ? managedHoldings(allHoldings, account.id, account.currency) : null),
    [allHoldings, account],
  );
}
