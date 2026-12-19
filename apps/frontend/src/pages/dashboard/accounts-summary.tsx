"use client";

import { isValuationComplete } from "@/lib/valuation";

import { calculatePerformanceSummaries, performanceSummaryScopeKey } from "@/adapters";
import { useAccounts } from "@/hooks/use-accounts";
import { useCurrentAccountValuations } from "@/hooks/use-current-account-valuations";
import { AccountPurpose } from "@/lib/constants";
import { returnViewName, returnViewShortName } from "@/components/return-percent";
import { useReturnMethod } from "@/hooks/use-return-method";
import { performancePeriodPnl, presentedReturn } from "@/lib/performance";
import { QueryKeys } from "@/lib/query-keys";
import { useSettingsContext } from "@/lib/settings-provider";
import type {
  PerformanceReturnViewKey,
  Account,
  CurrentAccountValuation,
  Holding,
  DateRange,
  PerformanceResult,
  PerformanceSummaryMap,
  PerformanceSummaryScope,
  TrackingMode,
} from "@/lib/types";
import { ACCOUNT_PERFORMANCE_PENDING } from "@/lib/backend-error";
import { keepPreviousData, useQuery, useQueryClient } from "@tanstack/react-query";
import { GainAmount, GainPercent } from "@wealthfolio/ui";
import { Button } from "@wealthfolio/ui/components/ui/button";
import { Icons } from "@wealthfolio/ui/components/ui/icons";
import { Separator } from "@wealthfolio/ui/components/ui/separator";
import { Skeleton } from "@wealthfolio/ui/components/ui/skeleton";
import { Tooltip, TooltipContent, TooltipTrigger } from "@wealthfolio/ui/components/ui/tooltip";
import { format } from "date-fns";
import React, { useCallback, useMemo, useState } from "react";
import { useTranslation } from "react-i18next";
import { Link } from "react-router-dom";
import { useManagedHoldingsByAccount } from "./fork-accounts-summary";
import { AccountTotalValue } from "./fork-dashboard-parts";
import { Alert, AlertDescription, AlertTitle } from "@wealthfolio/ui/components/ui/alert";
import { cardSurfaceClassName } from "@wealthfolio/ui/components/ui/card";
import { statusSurfaceVariants } from "@wealthfolio/ui/components/ui/status-surface";
import { cn } from "@/lib/utils";

interface AccountSummaryDisplayData {
  isBaseUnavailable?: boolean;
  isAccountUnavailable?: boolean;
  accountName: string;
  baseCurrency: string;
  totalValueBaseCurrency: number;
  totalGainLossAmountBaseCurrency: number | null;
  totalValueAccountCurrency?: number;
  totalGainLossAmountAccountCurrency?: number | null;
  accountCurrency?: string;
  totalGainLossPercent: number | null;
  /** The view the percent comes from when the chosen method is unavailable. */
  totalGainLossFallbackView?: PerformanceReturnViewKey | null;
  /** Waits for its account's recalculation, with no earlier figure to show. */
  isPerformancePending?: boolean;
  accountId?: string;
  accountType?: string;
  accountGroup?: string | null;
  trackingMode?: TrackingMode;
  isGroup?: boolean;
  isActive?: boolean;
  accountCount?: number;
  accounts?: AccountSummaryDisplayData[];
  displayInAccountCurrency?: boolean;
}

function addPerformanceScope(
  scopes: PerformanceSummaryScope[],
  seenScopeKeys: Set<string>,
  accountIds: string[],
  reportingCurrency?: PerformanceSummaryScope["reportingCurrency"],
) {
  const uniqueAccountIds = [...new Set(accountIds)].filter(Boolean);
  if (uniqueAccountIds.length === 0) return;

  const key = performanceSummaryScopeKey(uniqueAccountIds, reportingCurrency);
  if (seenScopeKeys.has(key)) return;

  seenScopeKeys.add(key);
  scopes.push(
    reportingCurrency
      ? { accountIds: uniqueAccountIds, reportingCurrency }
      : { accountIds: uniqueAccountIds },
  );
}

/**
 * An account in another currency than the base shows its own currency's gain and
 * return, as its page does; the base currency's return differs by the rate's move.
 */
function accountReportingCurrency(
  account: Account,
  baseCurrency: string,
): PerformanceSummaryScope["reportingCurrency"] {
  return account.currency !== baseCurrency ? "account" : undefined;
}

/** Whether the scope waits for its account's recalculation. */
function isPerformancePending(result: PerformanceResult | undefined): boolean {
  return result?.returns.twr.unavailableReasonCode === ACCOUNT_PERFORMANCE_PENDING;
}

/**
 * A scope waiting for its account's recalculation keeps the figures it had for the
 * same request, as the account page keeps its last figure.
 */
function keepFiguresWhilePending(
  next: PerformanceSummaryMap,
  previous: PerformanceSummaryMap | undefined,
): PerformanceSummaryMap {
  const kept = { ...next };
  for (const [key, result] of Object.entries(next)) {
    const last = previous?.[key];
    if (isPerformancePending(result) && last && !isPerformancePending(last)) {
      kept[key] = last;
    }
  }
  return kept;
}

function getDashboardAccountPerformanceScopes(
  accounts: Account[],
  accountsGrouped: boolean,
  expandedGroups: Record<string, boolean>,
  baseCurrency: string,
): PerformanceSummaryScope[] {
  const scopes: PerformanceSummaryScope[] = [];
  const seenScopeKeys = new Set<string>();
  const addAccountScope = (account: Account) =>
    addPerformanceScope(
      scopes,
      seenScopeKeys,
      [account.id],
      accountReportingCurrency(account, baseCurrency),
    );

  if (!accountsGrouped) {
    accounts.filter((account) => account.isActive).forEach(addAccountScope);
    return scopes;
  }

  // Hidden accounts still count toward their group's totals, so groups are bucketed over
  // every non-archived account. Only visible accounts get a row, and therefore a scope, of
  // their own.
  const groupedAccounts = new Map<string, Account[]>();
  const standaloneAccounts: Account[] = [];

  for (const account of accounts) {
    const groupName = account.group ?? "Uncategorized";
    if (groupName === "Uncategorized") {
      if (account.isActive) standaloneAccounts.push(account);
      continue;
    }

    groupedAccounts.set(groupName, [...(groupedAccounts.get(groupName) ?? []), account]);
  }

  for (const [groupName, groupAccounts] of groupedAccounts) {
    if (!groupAccounts.some((account) => account.isActive)) continue;

    addPerformanceScope(
      scopes,
      seenScopeKeys,
      groupAccounts.map((account) => account.id),
    );

    if (expandedGroups[groupName]) {
      groupAccounts.filter((account) => account.isActive).forEach(addAccountScope);
    }
  }

  standaloneAccounts.forEach(addAccountScope);

  return scopes;
}

const AccountSummarySkeleton = () => (
  <div className="flex w-full items-center justify-between gap-3">
    <div className="flex min-w-0 flex-1 flex-col gap-1 md:gap-1.5">
      <Skeleton className="h-5 w-40 rounded md:h-6" />
      <Skeleton className="h-4 w-32 rounded md:h-4" />
    </div>
    <div className="flex shrink-0 items-center gap-2 md:gap-3">
      <div className="flex min-h-12 flex-col items-end justify-center gap-1 md:gap-1.5">
        <Skeleton className="h-5 w-24 rounded md:h-6" />
        <Skeleton className="h-4 w-32 rounded md:h-4" />
      </div>
      <div className="flex items-center justify-center">
        <Skeleton className="h-5 w-5 rounded-full" />
      </div>
    </div>
  </div>
);

// Keep account cards free of backdrop filters: WebKitGTK 2.54.1 can hang
// as their count grows (https://bugs.webkit.org/show_bug.cgi?id=327701).
const AccountSummaryComponent = React.memo(
  ({
    item,
    isExpanded = false,
    onToggle,
    isLoadingValuation = false,
    isLoadingPerformance = false,
    displayInAccountCurrency = false,
    isNested = false,
    managed,
  }: {
    item: AccountSummaryDisplayData;
    isExpanded?: boolean;
    onToggle?: () => void;
    isLoadingValuation?: boolean;
    isLoadingPerformance?: boolean;
    displayInAccountCurrency?: boolean;
    isNested?: boolean;
    /** Manually priced holdings of a managed account; makes its total editable in place. */
    managed?: Holding[] | null;
  }) => {
    const { t } = useTranslation();
    const isGroup = item.isGroup ?? false;
    const useAccountCurrency =
      displayInAccountCurrency || (item.displayInAccountCurrency && Boolean(item.accountCurrency));

    if (isLoadingValuation) {
      const skeletonContent = <AccountSummarySkeleton />;

      if (isNested) {
        return (
          <div className="flex w-full items-center justify-between gap-3">{skeletonContent}</div>
        );
      }

      if (isGroup) {
        return (
          <div className="flex w-full items-center justify-between gap-3 rounded-lg p-3 md:p-4">
            {skeletonContent}
          </div>
        );
      }

      return (
        <div
          className={cn(
            cardSurfaceClassName,
            "flex w-full items-center justify-between gap-3 px-4 py-3 md:px-5 md:py-4",
          )}
        >
          {skeletonContent}
        </div>
      );
    }

    const name = item.accountName;
    const accountId = item.accountId;

    const subText = isGroup
      ? t("dashboard:accounts_count", { count: item.accountCount })
      : useAccountCurrency
        ? (item.accountCurrency ?? item.baseCurrency)
        : item.baseCurrency;

    const totalValue = useAccountCurrency
      ? (item.totalValueAccountCurrency ?? 0)
      : item.totalValueBaseCurrency;
    const currency = useAccountCurrency
      ? (item.accountCurrency ?? item.baseCurrency)
      : item.baseCurrency;

    const isValueUnavailable = useAccountCurrency
      ? item.isAccountUnavailable
      : item.isBaseUnavailable;
    const gainAmountToDisplay = useAccountCurrency
      ? item.totalGainLossAmountAccountCurrency
      : item.totalGainLossAmountBaseCurrency;
    const gainDisplayCurrency = currency;
    const gainPercentToDisplay = item.totalGainLossPercent;
    const hasAnyGainData = gainAmountToDisplay != null || gainPercentToDisplay != null;
    // Distinguish "zero gain with data" from "no data at all" so standalone
    // cards hide the redundant 0/0% line while nested rows still show it.
    const isZeroGain =
      (gainAmountToDisplay ?? 0) === 0 && (gainPercentToDisplay ?? 0) === 0 && hasAnyGainData;

    // Has a non-zero gain but return % is unavailable (e.g. negative start value).
    // Only flag accounts with actual value — zero-value/empty accounts are not "bad data".
    const hasBadData =
      totalValue > 0 &&
      gainPercentToDisplay === null &&
      gainAmountToDisplay != null &&
      gainAmountToDisplay !== 0;
    const warningMessages = hasBadData
      ? [
          item.trackingMode === "HOLDINGS"
            ? t("dashboard:summary.return_unavailable_holdings")
            : t("dashboard:summary.return_unavailable_activity"),
        ]
      : [];
    const shouldShowWarning = hasBadData;
    const shouldRenderGainMetrics = gainPercentToDisplay !== null && (isNested || !isZeroGain);
    // Nested rows always show a secondary line for visual consistency —
    // fall back to a "-" placeholder when gain metrics aren't available.
    const shouldRenderNestedPlaceholder = isNested && !shouldRenderGainMetrics;

    let secondaryMetricContent: React.ReactNode = null;
    let shouldExposeSecondaryMetric = false;

    if (isLoadingPerformance || item.isPerformancePending) {
      secondaryMetricContent = (
        <div
          aria-hidden="true"
          className="bg-muted/70 h-4 w-28 rounded"
          data-testid="account-summary-performance-placeholder"
        />
      );
      shouldExposeSecondaryMetric = true;
    } else if (shouldRenderNestedPlaceholder) {
      secondaryMetricContent = (
        <div
          className="text-muted-foreground text-sm font-medium"
          data-testid="account-summary-secondary-placeholder"
        >
          -
        </div>
      );
      shouldExposeSecondaryMetric = true;
    } else if (shouldRenderGainMetrics) {
      secondaryMetricContent = (
        <>
          {gainAmountToDisplay != null && (
            <>
              <GainAmount
                className="text-sm"
                value={gainAmountToDisplay}
                currency={gainDisplayCurrency}
                displayCurrency={false}
              />
              <Separator orientation="vertical" className="h-3 md:h-4" />
            </>
          )}
          <GainPercent
            className="text-sm"
            value={gainPercentToDisplay}
            title={
              item.totalGainLossFallbackView
                ? returnViewName(item.totalGainLossFallbackView, t)
                : undefined
            }
          />
          {item.totalGainLossFallbackView && (
            <span className="text-muted-foreground text-xs">
              {returnViewShortName(item.totalGainLossFallbackView, t)}
            </span>
          )}
        </>
      );
      shouldExposeSecondaryMetric = true;
    } else {
      secondaryMetricContent = <span aria-hidden="true" className="block h-4 w-28 opacity-0" />;
    }

    const content = (
      <>
        <div className="flex min-w-0 flex-1 flex-col gap-1 md:gap-1.5">
          <h3 className="flex items-center gap-1.5 text-base leading-tight font-semibold">
            <span className="truncate">{name}</span>
            {shouldShowWarning && (
              <Tooltip>
                <TooltipTrigger
                  render={
                    <span className="bg-warning inline-block h-2 w-2 shrink-0 cursor-help rounded-full" />
                  }
                />
                <TooltipContent className="max-w-80">
                  <div className="space-y-1">
                    {warningMessages.slice(0, 3).map((message) => (
                      <p key={message}>{message}</p>
                    ))}
                  </div>
                </TooltipContent>
              </Tooltip>
            )}
          </h3>
          <p className="text-muted-foreground truncate text-sm">{subText}</p>
        </div>
        <div className="flex shrink-0 items-center gap-2 md:gap-3">
          <div className="flex min-h-[3rem] flex-col items-end justify-center gap-1 md:gap-1.5">
            <div className="text-sm leading-tight font-semibold md:text-base md:font-semibold">
              {isValueUnavailable ? (
                t("performance:not_available")
              ) : (
                <AccountTotalValue managed={managed} value={totalValue} currency={currency} />
              )}
            </div>
            {!isValueUnavailable && secondaryMetricContent && (
              <div
                className="flex items-center gap-1.5 md:gap-2"
                data-testid={
                  shouldExposeSecondaryMetric ? "account-summary-secondary-metric" : undefined
                }
              >
                {secondaryMetricContent}
              </div>
            )}
          </div>
          {isGroup ? (
            <div className="flex items-center justify-center">
              <Icons.ChevronDown
                className={`text-muted-foreground h-5 w-5 shrink-0 transition-transform duration-200 ${
                  isExpanded ? "rotate-180" : ""
                }`}
              />
            </div>
          ) : (
            !isLoadingValuation &&
            accountId && (
              <div className="flex items-center justify-center">
                <Icons.ChevronRight className="text-muted-foreground h-5 w-5 shrink-0 rtl:rotate-180" />
              </div>
            )
          )}
        </div>
      </>
    );

    if (isGroup) {
      return (
        <div
          onClick={onToggle}
          className="flex w-full cursor-pointer items-center justify-between gap-3 rounded-lg p-3 transition-colors duration-150 md:p-4"
        >
          {content}
        </div>
      );
    }

    if (!isLoadingValuation && accountId) {
      if (isNested) {
        return (
          <Link
            to={`/accounts/${accountId}`}
            className="flex w-full cursor-pointer items-center justify-between gap-3"
          >
            {content}
          </Link>
        );
      }
      return (
        <Link
          to={`/accounts/${accountId}`}
          className={cn(
            cardSurfaceClassName,
            "flex w-full cursor-pointer items-center justify-between gap-3 px-4 py-3 transition-all duration-150 hover:shadow-md md:px-5 md:py-4",
          )}
        >
          {content}
        </Link>
      );
    }

    return (
      <div
        className={cn(
          cardSurfaceClassName,
          "flex w-full items-center justify-between gap-3 px-4 py-3 md:px-5 md:py-4",
        )}
      >
        {content}
      </div>
    );
  },
);
AccountSummaryComponent.displayName = "AccountSummaryComponent";

export const AccountsSummary = React.memo(
  ({
    accountIds: selectedAccountIds,
    dateRange,
    isAllTime,
    isDayChange = false,
    loadDetails = true,
    currentAccountValuations: currentAccountValuationsProp,
    isLoadingCurrentValuations: isLoadingCurrentValuationsProp,
  }: {
    accountIds?: string[];
    dateRange?: DateRange;
    isAllTime?: boolean;
    isDayChange?: boolean;
    loadDetails?: boolean;
    currentAccountValuations?: CurrentAccountValuation[];
    isLoadingCurrentValuations?: boolean;
  }) => {
    const { t } = useTranslation();
    const { accountsGrouped, setAccountsGrouped, settings } = useSettingsContext();
    const { returnView } = useReturnMethod();
    const queryClient = useQueryClient();
    const [expandedGroups, setExpandedGroups] = useState<Record<string, boolean>>({});

    // Hidden accounts are excluded from the rendered rows below, but they still carry value
    // and gain history that belongs to their group's totals.
    const {
      accounts: allAccounts,
      isLoading: isLoadingAccounts,
      isError: isErrorAccounts,
      error: errorAccounts,
    } = useAccounts({ accountPurpose: AccountPurpose.PERFORMANCE, filterActive: false });

    const accounts = useMemo(
      () =>
        selectedAccountIds === undefined
          ? allAccounts
          : allAccounts.filter((account) => selectedAccountIds.includes(account.id)),
      [allAccounts, selectedAccountIds],
    );

    const accountIds = useMemo(() => accounts?.map((acc) => acc.id) ?? [], [accounts]);

    const managedByAccount = useManagedHoldingsByAccount(accounts, loadDetails);

    // The parent request includes account values. Use the independent read
    // only if the parent finishes without them or the cards are used on their own.
    const shouldFetchCurrentValuations =
      loadDetails && currentAccountValuationsProp === undefined && !isLoadingCurrentValuationsProp;
    const {
      currentAccountValuations: fetchedCurrentAccountValuations,
      isLoading: isLoadingFetchedCurrentValuations,
    } = useCurrentAccountValuations(accountIds, {
      enabled: shouldFetchCurrentValuations,
    });
    const currentAccountValuations =
      currentAccountValuationsProp ?? fetchedCurrentAccountValuations;
    const isLoadingCurrentValuations =
      isLoadingCurrentValuationsProp || isLoadingFetchedCurrentValuations;

    const startDate =
      !isAllTime && dateRange?.from ? format(dateRange.from, "yyyy-MM-dd") : undefined;
    const endDate = !isAllTime && dateRange?.to ? format(dateRange.to, "yyyy-MM-dd") : undefined;
    const datesReady = isAllTime || (!!startDate && !!endDate);

    const reportingBaseCurrency = settings?.baseCurrency ?? "USD";
    const performanceScopes = useMemo((): PerformanceSummaryScope[] => {
      return getDashboardAccountPerformanceScopes(
        accounts,
        accountsGrouped,
        expandedGroups,
        reportingBaseCurrency,
      );
    }, [accounts, accountsGrouped, expandedGroups, reportingBaseCurrency]);
    const shouldFetchPerformance = datesReady && performanceScopes.length > 0;

    const {
      data: performanceSummaries,
      isLoading: isLoadingPerformanceSummaries,
      isError: isPerformanceError,
      error: performanceError,
    } = useQuery({
      queryKey: [
        QueryKeys.PERFORMANCE_SUMMARY,
        "dashboard-accounts-batch",
        performanceScopes,
        startDate,
        endDate,
      ],
      queryFn: async ({ queryKey }) =>
        keepFiguresWhilePending(
          await calculatePerformanceSummaries(performanceScopes, startDate, endDate, "dashboard"),
          queryClient.getQueryData<PerformanceSummaryMap>(queryKey),
        ),
      // Like the account page, so a first read in flight when a recalculation ends is
      // read again.
      meta: { accountPerformance: performanceScopes.some((scope) => scope.reportingCurrency) },
      enabled: loadDetails && shouldFetchPerformance,
      placeholderData: isDayChange ? undefined : keepPreviousData,
      // A read that still waits for a recalculation is read again on the next visit.
      staleTime: (query) =>
        Object.values(query.state.data ?? {}).some(isPerformancePending) ? 0 : 30 * 1000,
      retry: 1,
    });

    const isLoadingPerformanceQueries = !loadDetails || isLoadingPerformanceSummaries;

    const combinedAccountViews = useMemo((): AccountSummaryDisplayData[] => {
      if (!accounts || accounts.length === 0) return [];
      const valuationMap = new Map<string, CurrentAccountValuation>();
      if (currentAccountValuations) {
        currentAccountValuations.forEach((val: CurrentAccountValuation) =>
          valuationMap.set(val.accountId, val),
        );
      }
      return accounts.map((acc): AccountSummaryDisplayData => {
        const valuation = valuationMap.get(acc.id);
        const baseCurrency = settings?.baseCurrency ?? "USD";

        if (!valuation) {
          return {
            accountName: acc.name,
            totalValueBaseCurrency: 0,
            baseCurrency,
            accountCurrency: acc.currency,
            totalGainLossAmountBaseCurrency: null,
            totalGainLossPercent: null,
            accountId: acc.id,
            accountType: acc.accountType,
            accountGroup: acc.group ?? null,
            trackingMode: acc.trackingMode,
            isGroup: false,
            isActive: acc.isActive,
          };
        }

        const reportingCurrency = accountReportingCurrency(acc, baseCurrency);
        const perf =
          performanceSummaries?.[performanceSummaryScopeKey([acc.id], reportingCurrency)];
        const totalValueAccountCurrency = valuation.totalValue;
        const totalValueBaseCurrency = valuation.totalValueBase;

        const gainLoss = performancePeriodPnl(perf);
        const gainPercent = presentedReturn(perf, returnView);

        return {
          accountName: acc.name,
          isBaseUnavailable: !isValuationComplete(valuation.valueStatus),
          isAccountUnavailable: !isValuationComplete(valuation.accountValueStatus),
          totalValueBaseCurrency,
          baseCurrency,
          // An account in its own currency has no base-currency gain of its own here.
          totalGainLossAmountBaseCurrency: reportingCurrency ? null : gainLoss,
          totalValueAccountCurrency,
          accountCurrency: valuation.accountCurrency,
          totalGainLossAmountAccountCurrency: gainLoss,
          totalGainLossPercent: gainPercent?.value ?? null,
          totalGainLossFallbackView: gainPercent?.isFallback ? gainPercent.view : null,
          isPerformancePending: isPerformancePending(perf),
          accountId: acc.id,
          accountType: acc.accountType,
          accountGroup: acc.group ?? null,
          trackingMode: acc.trackingMode,
          isGroup: false,
          isActive: acc.isActive,
        };
      });
    }, [
      accounts,
      currentAccountValuations,
      performanceSummaries,
      returnView,
      settings?.baseCurrency,
    ]);

    const toggleGroup = useCallback((groupName: string) => {
      setExpandedGroups((prev) => ({
        ...prev,
        [groupName]: !prev[groupName],
      }));
    }, []);

    const renderedContent = useMemo(() => {
      if (isLoadingAccounts) {
        return Array.from({ length: 4 }).map((_, index) => (
          <div
            key={`skeleton-${index}`}
            className={cn(cardSurfaceClassName, "px-4 py-3 md:px-5 md:py-4")}
          >
            <AccountSummarySkeleton />
          </div>
        ));
      }

      if (isErrorAccounts) {
        return (
          <Alert variant="destructive" className="rounded-xl p-4 md:p-5">
            <Icons.AlertTriangle />
            <AlertTitle>{t("dashboard:summary.failed_to_load")}</AlertTitle>
            <AlertDescription className="text-xs break-words">
              <p className="mb-2">
                {errorAccounts?.message || t("dashboard:summary.unexpected_error")}
              </p>
              <p>{t("dashboard:summary.try_restarting")}</p>
            </AlertDescription>
          </Alert>
        );
      }

      if (!combinedAccountViews || !combinedAccountViews.some((account) => account.isActive)) {
        const isPortfolioScope = selectedAccountIds !== undefined;
        return (
          <div
            className={cn(
              statusSurfaceVariants({ status: "success" }),
              "rounded-xl p-6 text-center md:p-8",
            )}
          >
            <p className="text-sm">
              {t(
                isPortfolioScope
                  ? "dashboard:portfolio_filter.empty"
                  : "dashboard:no_accounts_found",
              )}
            </p>
            <Link
              to={isPortfolioScope ? "/settings/portfolios" : "/settings/accounts"}
              className="text-muted-foreground hover:text-foreground mt-2 inline-flex items-center gap-1 text-xs underline-offset-4 hover:underline"
            >
              {t(
                isPortfolioScope
                  ? "dashboard:portfolio_filter.manage"
                  : "dashboard:add_first_account",
              )}
              <Icons.ChevronRight className="h-3 w-3 rtl:rotate-180" />
            </Link>
          </div>
        );
      }

      const isLoadingPerformance = isLoadingCurrentValuations || isLoadingPerformanceQueries;

      if (accountsGrouped) {
        const groups: Record<string, AccountSummaryDisplayData[]> = {};
        const standaloneAccounts: AccountSummaryDisplayData[] = [];

        combinedAccountViews.forEach((account) => {
          const groupName = account.accountGroup ?? "Uncategorized";
          if (groupName === "Uncategorized") {
            if (account.isActive) standaloneAccounts.push(account);
          } else {
            if (!groups[groupName]) {
              groups[groupName] = [];
            }
            groups[groupName].push(account);
          }
        });

        const actualGroups: AccountSummaryDisplayData[] = [];

        Object.entries(groups).forEach(([groupName, groupAccounts]) => {
          const visibleAccounts = groupAccounts.filter((account) => account.isActive);
          if (visibleAccounts.length === 0) return;

          const baseCurrency = groupAccounts[0]?.baseCurrency ?? settings?.baseCurrency ?? "USD";
          // Totals span every group member, hidden included, so value and gain are computed
          // over the same set — and match the scope key emitted for this group.
          const groupAccountIds = groupAccounts
            .map((account) => account.accountId)
            .filter((id): id is string => Boolean(id));
          const groupPerformance =
            performanceSummaries?.[performanceSummaryScopeKey(groupAccountIds)];

          const totalValueBaseCurrency = groupAccounts.reduce(
            (sum, acc) => sum + Number(acc.totalValueBaseCurrency),
            0,
          );

          const totalGainLossAmountBase = performancePeriodPnl(groupPerformance);
          const groupReturn = presentedReturn(groupPerformance, returnView);

          actualGroups.push({
            accountName: groupName,
            isBaseUnavailable: groupAccounts.some((account) => account.isBaseUnavailable),
            isAccountUnavailable: groupAccounts.some((account) => account.isBaseUnavailable),
            totalValueBaseCurrency,
            baseCurrency,
            totalGainLossAmountBaseCurrency: totalGainLossAmountBase,
            totalGainLossPercent: groupReturn?.value ?? null,
            totalGainLossFallbackView: groupReturn?.isFallback ? groupReturn.view : null,
            accountCurrency: baseCurrency,
            totalValueAccountCurrency: totalValueBaseCurrency,
            totalGainLossAmountAccountCurrency: totalGainLossAmountBase,
            isGroup: true,
            accountCount: visibleAccounts.length,
            accounts: visibleAccounts,
            trackingMode: groupAccounts.every((account) => account.trackingMode === "HOLDINGS")
              ? "HOLDINGS"
              : undefined,
            displayInAccountCurrency: false,
          });
        });

        actualGroups.sort(
          (a, b) => Number(b.totalValueBaseCurrency) - Number(a.totalValueBaseCurrency),
        );
        standaloneAccounts.sort(
          (a, b) => Number(b.totalValueBaseCurrency) - Number(a.totalValueBaseCurrency),
        );

        return (
          <>
            {actualGroups.map((group) => {
              const isExpanded = expandedGroups[group.accountName];
              const sortedAccounts = [...(group.accounts ?? [])].sort(
                (a, b) => Number(b.totalValueBaseCurrency) - Number(a.totalValueBaseCurrency),
              );

              return (
                <div
                  key={group.accountName}
                  className={cn(
                    cardSurfaceClassName,
                    "overflow-hidden transition-shadow duration-150 hover:shadow-md",
                  )}
                >
                  <div className="cursor-pointer">
                    <AccountSummaryComponent
                      item={group}
                      isExpanded={isExpanded}
                      onToggle={() => toggleGroup(group.accountName)}
                      isLoadingValuation={isLoadingCurrentValuations}
                      isLoadingPerformance={isLoadingPerformanceQueries}
                    />
                  </div>
                  {isExpanded && (
                    <div className="border-border/50 border-t">
                      <div className="divide-border/50 divide-y">
                        {sortedAccounts.map((account) => (
                          <div key={account.accountId} className="px-4 py-3 md:px-5 md:py-4">
                            <AccountSummaryComponent
                              item={account}
                              managed={managedByAccount.get(account.accountId ?? "")}
                              isLoadingValuation={isLoadingCurrentValuations}
                              isLoadingPerformance={isLoadingPerformance}
                              displayInAccountCurrency={
                                account.accountCurrency !== account.baseCurrency
                              }
                              isNested
                            />
                          </div>
                        ))}
                      </div>
                    </div>
                  )}
                </div>
              );
            })}
            {standaloneAccounts.map((account) => (
              <AccountSummaryComponent
                key={account.accountId}
                item={account}
                managed={managedByAccount.get(account.accountId ?? "")}
                isLoadingValuation={isLoadingCurrentValuations}
                isLoadingPerformance={isLoadingPerformance}
                displayInAccountCurrency={account.accountCurrency !== account.baseCurrency}
              />
            ))}
          </>
        );
      } else {
        const sortedAccounts = combinedAccountViews
          .filter((account) => account.isActive)
          .sort((a, b) => Number(b.totalValueBaseCurrency) - Number(a.totalValueBaseCurrency));

        return sortedAccounts.map((account) => (
          <AccountSummaryComponent
            key={account.accountId}
            item={account}
            managed={managedByAccount.get(account.accountId ?? "")}
            isLoadingValuation={isLoadingCurrentValuations}
            isLoadingPerformance={isLoadingPerformance}
            displayInAccountCurrency={account.accountCurrency !== account.baseCurrency}
          />
        ));
      }
    }, [
      combinedAccountViews,
      managedByAccount,
      selectedAccountIds,
      accountsGrouped,
      expandedGroups,
      toggleGroup,
      isLoadingAccounts,
      isLoadingCurrentValuations,
      isLoadingPerformanceQueries,
      performanceSummaries,
      returnView,
      isErrorAccounts,
      errorAccounts,
      settings?.baseCurrency,
      t,
    ]);

    return (
      <div className="mb-4 w-full space-y-0">
        <div className="flex flex-row items-center justify-between gap-2 pb-2">
          <h2 className="text-sm font-semibold tracking-tight">{t("dashboard:accounts")}</h2>
          <Button
            variant="ghost"
            className="text-muted-foreground hover:bg-success-subtle"
            size="sm"
            onClick={() => setAccountsGrouped(!accountsGrouped)}
            aria-label={accountsGrouped ? t("dashboard:list_view") : t("dashboard:group_view")}
            title={
              accountsGrouped
                ? t("dashboard:switch_to_list_view")
                : t("dashboard:switch_to_group_view")
            }
            disabled={isLoadingAccounts || combinedAccountViews.length === 0}
          >
            {accountsGrouped ? (
              <Icons.ListCollapse className="h-4 w-4" />
            ) : (
              <Icons.Group className="h-4 w-4" />
            )}
          </Button>
        </div>
        {isPerformanceError && (
          <Alert variant="destructive" className="mb-2 p-3">
            <Icons.AlertTriangle />
            <AlertTitle>{t("dashboard:summary.failed_to_load_performance")}</AlertTitle>
            <AlertDescription className="text-xs break-words">
              {performanceError?.message || t("dashboard:summary.values_without_returns")}
            </AlertDescription>
          </Alert>
        )}
        <div className="space-y-2 md:space-y-3">{renderedContent}</div>
      </div>
    );
  },
);
AccountsSummary.displayName = "AccountsSummary";
