"use client";

import { isValuationComplete } from "@/lib/valuation";

import { calculatePerformanceSummaries, performanceSummaryScopeKey } from "@/adapters";
import { useAccountGroupOrder, useAccountOrder } from "@/hooks/use-account-order";
import { useAccounts } from "@/hooks/use-accounts";
import { AccountTypeIconTile, IconTile } from "@/components/account-type-icon";
import { InstitutionLogo } from "@/components/institution-logo";
import {
  ViewMenu,
  ViewMenuAction,
  ViewMenuOptions,
  ViewMenuSeparator,
  ViewMenuSwitch,
} from "@/components/view-menu";
import { useBrokerLogos, useInstitutionNames } from "@/hooks/use-institutions";
import { useNameComparator } from "@/hooks/use-name-comparator";
import { usePersistentState } from "@/hooks/use-persistent-state";
import { accountGroupOf, type AccountGroup, type AccountGrouping } from "@/lib/account-grouping";
import { useCurrentAccountValuations } from "@/hooks/use-current-account-valuations";
import { accountInAggregateScope } from "@/lib/account-meta";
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
  DateRange,
  Institution,
  PerformanceResult,
  PerformanceSummaryMap,
  PerformanceSummaryScope,
  TrackingMode,
} from "@/lib/types";
import { ACCOUNT_PERFORMANCE_PENDING } from "@/lib/backend-error";
import { keepPreviousData, useQuery, useQueryClient } from "@tanstack/react-query";
import { GainAmount, GainPercent, PrivacyAmount } from "@wealthfolio/ui";
import { Icons } from "@wealthfolio/ui/components/ui/icons";
import { Separator } from "@wealthfolio/ui/components/ui/separator";
import { Skeleton } from "@wealthfolio/ui/components/ui/skeleton";
import { Tooltip, TooltipContent, TooltipTrigger } from "@wealthfolio/ui/components/ui/tooltip";
import { format } from "date-fns";
import React, { useCallback, useMemo, useState } from "react";
import { useTranslation } from "react-i18next";
import { Link } from "react-router-dom";
import { Alert, AlertDescription, AlertTitle } from "@wealthfolio/ui/components/ui/alert";
import { cardSurfaceClassName } from "@wealthfolio/ui/components/ui/card";
import { statusSurfaceVariants } from "@wealthfolio/ui/components/ui/status-surface";
import { DashboardSectionHeader } from "@/components/dashboard-section";
import { cn } from "@/lib/utils";
import { AccountOrderDialog, OrderDialog, type OrderItem } from "./account-order-dialog";

type AccountSorting = "value" | "name" | "custom";

/** Sorts rows by value, by name, or in the user's order (`rank`) and then by value. */
function rowComparator(
  sorting: AccountSorting,
  compareNames: (a: string, b: string) => number,
  rank: (row: AccountSummaryDisplayData) => number,
) {
  const byValue = (a: AccountSummaryDisplayData, b: AccountSummaryDisplayData) =>
    Number(b.totalValueBaseCurrency) - Number(a.totalValueBaseCurrency);
  switch (sorting) {
    case "name":
      return (a: AccountSummaryDisplayData, b: AccountSummaryDisplayData) =>
        compareNames(a.accountName, b.accountName);
    case "custom":
      return (a: AccountSummaryDisplayData, b: AccountSummaryDisplayData) =>
        rank(a) - rank(b) || byValue(a, b);
    default:
      return byValue;
  }
}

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
  platformId?: string | null;
  brokerLogo?: string;
  trackingMode?: TrackingMode;
  isGroup?: boolean;
  groupKey?: string;
  /** The institution a group stands for, when accounts are grouped by it. */
  groupInstitution?: Pick<Institution, "id" | "name" | "logoUrl">;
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

interface GroupedAccounts {
  groups: { group: AccountGroup; accounts: Account[] }[];
  standalone: Account[];
}

/**
 * Hidden accounts still count toward their group's totals, so a group holds every
 * account in it. Only visible accounts, and groups with one, get a row, and therefore
 * a performance scope, of their own.
 */
function groupAccounts(
  accounts: Account[],
  groupOf: (account: Account) => AccountGroup | null,
): GroupedAccounts {
  const groups = new Map<string, { group: AccountGroup; accounts: Account[] }>();
  const standalone: Account[] = [];
  for (const account of accounts) {
    const group = groupOf(account);
    if (!group) {
      if (account.isActive) standalone.push(account);
      continue;
    }
    const entry = groups.get(group.key) ?? { group, accounts: [] };
    entry.accounts.push(account);
    groups.set(group.key, entry);
  }
  return {
    groups: [...groups.values()].filter((entry) => entry.accounts.some((a) => a.isActive)),
    standalone,
  };
}

function getDashboardAccountPerformanceScopes(
  { groups, standalone }: GroupedAccounts,
  expandedGroups: Record<string, boolean>,
  baseCurrency: string,
  performanceExcludedIds: ReadonlySet<string> = new Set(),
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

  for (const { group, accounts } of groups) {
    // A group's performance leaves out accounts the user excluded from performance;
    // each account's own row still gets its single-account scope when expanded.
    const groupPerformanceIds = accounts
      .map((account) => account.id)
      .filter((id) => !performanceExcludedIds.has(id));
    if (groupPerformanceIds.length > 0) {
      addPerformanceScope(scopes, seenScopeKeys, groupPerformanceIds);
    }

    if (expandedGroups[group.key]) {
      accounts.filter((account) => account.isActive).forEach(addAccountScope);
    }
  }

  standalone.forEach(addAccountScope);

  return scopes;
}

const AccountSummarySkeleton = ({ showIcon }: { showIcon: boolean }) => (
  <div className="flex w-full items-center justify-between gap-3">
    {showIcon && <Skeleton className={cn(tileClassName, "shrink-0")} />}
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

const tileClassName = "size-9 rounded-[min(0.75rem,var(--card-radius))] [&_svg]:size-4.5";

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
    showIcon,
  }: {
    item: AccountSummaryDisplayData;
    isExpanded?: boolean;
    onToggle?: () => void;
    isLoadingValuation?: boolean;
    isLoadingPerformance?: boolean;
    displayInAccountCurrency?: boolean;
    isNested?: boolean;
    showIcon: boolean;
  }) => {
    const { t } = useTranslation();
    const isGroup = item.isGroup ?? false;
    const useAccountCurrency =
      displayInAccountCurrency || (item.displayInAccountCurrency && Boolean(item.accountCurrency));

    if (isLoadingValuation) {
      const skeletonContent = <AccountSummarySkeleton showIcon={showIcon} />;

      if (isNested) {
        return (
          <div className="flex w-full items-center justify-between gap-3">{skeletonContent}</div>
        );
      }

      if (isGroup) {
        return (
          <div className="flex w-full items-center justify-between gap-3 rounded-lg px-4 py-3 md:px-5 md:py-4">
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
    }

    const hasSecondaryMetric = !isValueUnavailable && Boolean(secondaryMetricContent);
    const valueContent = (
      <p className="shrink-0 text-base leading-tight font-semibold">
        {isValueUnavailable ? (
          t("performance:not_available")
        ) : (
          <PrivacyAmount value={totalValue} currency={currency} />
        )}
      </p>
    );

    const content = (
      <>
        {!showIcon ? null : item.groupInstitution ? (
          <InstitutionLogo institution={item.groupInstitution} className={tileClassName} />
        ) : isGroup ? (
          <IconTile icon={Icons.WalletCards} className={tileClassName} />
        ) : (
          <AccountTypeIconTile
            accountType={item.accountType}
            accountId={accountId}
            platformId={item.platformId}
            brokerLogo={item.brokerLogo}
            className={tileClassName}
          />
        )}
        {/* The gain sits on the second line, so the name only shares its line with the value. */}
        <div className="flex min-h-12 min-w-0 flex-1 items-center gap-3">
          <div className="flex min-w-0 flex-1 flex-col gap-1">
            <div className="flex items-baseline gap-3">
              <h3 className="flex min-w-0 flex-1 items-center gap-1.5 text-base leading-tight font-medium tracking-tight">
                <span className="min-w-0 break-words">{name}</span>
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
              {hasSecondaryMetric && valueContent}
            </div>
            <div className="flex items-center gap-3">
              <p className="text-muted-foreground min-w-0 flex-1 truncate text-sm">{subText}</p>
              {hasSecondaryMetric && (
                <div
                  className="flex shrink-0 items-center gap-1.5 md:gap-2"
                  data-testid={
                    shouldExposeSecondaryMetric ? "account-summary-secondary-metric" : undefined
                  }
                >
                  {secondaryMetricContent}
                </div>
              )}
            </div>
          </div>
          {!hasSecondaryMetric && valueContent}
        </div>
        <div className="flex shrink-0 items-center">
          {isGroup ? (
            // For keyboards and screen readers. The whole row handles the click.
            <button
              type="button"
              aria-expanded={!!isExpanded}
              aria-label={name}
              className="focus-visible:ring-ring flex items-center justify-center rounded-md outline-none focus-visible:ring-2"
            >
              <Icons.ChevronDown
                className={`text-muted-foreground size-4 shrink-0 transition-transform duration-200 ${
                  isExpanded ? "rotate-180" : ""
                }`}
              />
            </button>
          ) : (
            !isLoadingValuation &&
            accountId && (
              <div className="flex items-center justify-center">
                <Icons.ChevronRight className="text-muted-foreground size-4 shrink-0 rtl:rotate-180" />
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
          className="flex w-full cursor-pointer items-center justify-between gap-3 rounded-lg px-4 py-3 transition-colors duration-150 md:px-5 md:py-4"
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
    currentAccountValuations: currentAccountValuationsProp,
    isLoadingCurrentValuations: isLoadingCurrentValuationsProp,
  }: {
    accountIds?: string[];
    dateRange?: DateRange;
    isAllTime?: boolean;
    currentAccountValuations?: CurrentAccountValuation[];
    isLoadingCurrentValuations?: boolean;
  }) => {
    const { t } = useTranslation();
    const { settings } = useSettingsContext();
    const compareNames = useNameComparator();
    const [grouping, setGrouping] = usePersistentState<AccountGrouping>(
      "dashboard-accounts-group-by",
      "group",
    );
    const [showIcons, setShowIcons] = usePersistentState("dashboard-accounts-show-icons", true);
    const [sorting, setSorting] = usePersistentState<AccountSorting>(
      "dashboard-accounts-sort-by",
      "value",
    );
    const [groupSorting, setGroupSorting] = usePersistentState<AccountSorting>(
      "dashboard-accounts-group-sort-by",
      "value",
    );
    const [menuOpen, setMenuOpen] = useState(false);
    const [reordering, setReordering] = useState<"accounts" | "groups" | null>(null);
    const { names: institutionNames, isLoading: isLoadingInstitutions } = useInstitutionNames(
      grouping === "institution",
    );
    const brokerLogos = useBrokerLogos({ enabled: showIcons });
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

    // Accounts left out of net worth are not part of the dashboard (their value is also
    // missing from the portfolio-wide valuation these rows are matched against).
    const accounts = useMemo(
      () =>
        (selectedAccountIds === undefined
          ? allAccounts
          : allAccounts.filter((account) => selectedAccountIds.includes(account.id))
        ).filter((account) => accountInAggregateScope(account, AccountPurpose.NET_WORTH)),
      [allAccounts, selectedAccountIds],
    );
    const performanceExcludedIds = useMemo(
      () =>
        new Set(
          accounts
            .filter((account) => !accountInAggregateScope(account, AccountPurpose.PERFORMANCE))
            .map((account) => account.id),
        ),
      [accounts],
    );

    const groupedAccounts = useMemo(
      () =>
        groupAccounts(accounts, (account) => accountGroupOf(account, grouping, institutionNames)),
      [accounts, grouping, institutionNames],
    );

    const accountIds = useMemo(() => accounts?.map((acc) => acc.id) ?? [], [accounts]);

    const shouldFetchCurrentValuations = currentAccountValuationsProp === undefined;
    const {
      currentAccountValuations: fetchedCurrentAccountValuations,
      isLoading: isLoadingFetchedCurrentValuations,
    } = useCurrentAccountValuations(accountIds, {
      enabled: shouldFetchCurrentValuations,
    });
    const currentAccountValuations =
      currentAccountValuationsProp ?? fetchedCurrentAccountValuations;
    const isLoadingCurrentValuations =
      isLoadingCurrentValuationsProp ?? isLoadingFetchedCurrentValuations;

    const startDate =
      !isAllTime && dateRange?.from ? format(dateRange.from, "yyyy-MM-dd") : undefined;
    const endDate = !isAllTime && dateRange?.to ? format(dateRange.to, "yyyy-MM-dd") : undefined;
    const datesReady = isAllTime || (!!startDate && !!endDate);

    const reportingBaseCurrency = settings?.baseCurrency ?? "USD";
    const performanceScopes = useMemo((): PerformanceSummaryScope[] => {
      return getDashboardAccountPerformanceScopes(
        groupedAccounts,
        expandedGroups,
        reportingBaseCurrency,
        performanceExcludedIds,
      );
    }, [groupedAccounts, expandedGroups, reportingBaseCurrency, performanceExcludedIds]);
    const shouldFetchPerformance = datesReady && performanceScopes.length > 0;

    const {
      data: performanceSummaries,
      isLoading: isLoadingPerformanceQueries,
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
      enabled: shouldFetchPerformance,
      placeholderData: keepPreviousData,
      // A read that still waits for a recalculation is read again on the next visit.
      staleTime: (query) =>
        Object.values(query.state.data ?? {}).some(isPerformancePending) ? 0 : 30 * 1000,
      retry: 1,
    });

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
            platformId: acc.platformId,
            brokerLogo: brokerLogos.get(acc.platformId ?? ""),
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
          platformId: acc.platformId,
          brokerLogo: brokerLogos.get(acc.platformId ?? ""),
          trackingMode: acc.trackingMode,
          isGroup: false,
          isActive: acc.isActive,
        };
      });
    }, [
      accounts,
      brokerLogos,
      currentAccountValuations,
      performanceSummaries,
      returnView,
      settings?.baseCurrency,
    ]);

    const { rankOf, saveOrder } = useAccountOrder();

    const { rankOf: groupRankOf, saveOrder: saveGroupOrder } = useAccountGroupOrder();

    const compareRows = useMemo(
      () => rowComparator(sorting, compareNames, (row) => rankOf(row.accountId ?? "")),
      [sorting, compareNames, rankOf],
    );
    const compareGroups = useMemo(
      () => rowComparator(groupSorting, compareNames, (row) => groupRankOf(row.groupKey ?? "")),
      [groupSorting, compareNames, groupRankOf],
    );

    const toggleGroup = useCallback((groupKey: string) => {
      setExpandedGroups((prev) => ({
        ...prev,
        [groupKey]: !prev[groupKey],
      }));
    }, []);

    const renderedContent = useMemo(() => {
      if (isLoadingAccounts || isLoadingInstitutions) {
        return Array.from({ length: 4 }).map((_, index) => (
          <div
            key={`skeleton-${index}`}
            className={cn(cardSurfaceClassName, "px-4 py-3 md:px-5 md:py-4")}
          >
            <AccountSummarySkeleton showIcon={showIcons} />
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

      const viewById = new Map(combinedAccountViews.map((view) => [view.accountId, view]));
      const viewsOf = (members: Account[]) =>
        members.flatMap((account) => viewById.get(account.id) ?? []);

      const groupRows = groupedAccounts.groups.map(
        ({ group, accounts: members }): AccountSummaryDisplayData => {
          const memberViews = viewsOf(members);
          const visibleAccounts = memberViews.filter((account) => account.isActive);
          const baseCurrency = memberViews[0]?.baseCurrency ?? settings?.baseCurrency ?? "USD";
          // Totals span every group member, hidden included, so value and gain are computed
          // over the same set — and match the scope key emitted for this group. Gain leaves
          // out accounts excluded from performance, as that scope key does.
          const groupAccountIds = members
            .map(({ id }) => id)
            .filter((id) => !performanceExcludedIds.has(id));
          const groupPerformance =
            performanceSummaries?.[performanceSummaryScopeKey(groupAccountIds)];

          const totalValueBaseCurrency = memberViews.reduce(
            (sum, acc) => sum + Number(acc.totalValueBaseCurrency),
            0,
          );

          const totalGainLossAmountBase = performancePeriodPnl(groupPerformance);
          const groupReturn = presentedReturn(groupPerformance, returnView);

          return {
            accountName: group.name,
            groupKey: group.key,
            groupInstitution:
              grouping === "institution" && members[0].platformId
                ? {
                    id: members[0].platformId,
                    name: group.name,
                    logoUrl: brokerLogos.get(members[0].platformId),
                  }
                : undefined,
            isBaseUnavailable: memberViews.some((account) => account.isBaseUnavailable),
            isAccountUnavailable: memberViews.some((account) => account.isBaseUnavailable),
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
            accounts: visibleAccounts.sort(compareRows),
            trackingMode: memberViews.every((account) => account.trackingMode === "HOLDINGS")
              ? "HOLDINGS"
              : undefined,
            displayInAccountCurrency: false,
          };
        },
      );
      const standaloneRows = viewsOf(groupedAccounts.standalone);

      // Groups come first, then the accounts that stand on their own.
      const rows = [...groupRows.sort(compareGroups), ...standaloneRows.sort(compareRows)];

      return rows.map((row) => {
        const { groupKey } = row;
        if (!groupKey) {
          return (
            <AccountSummaryComponent
              showIcon={showIcons}
              key={row.accountId}
              item={row}
              isLoadingValuation={isLoadingCurrentValuations}
              isLoadingPerformance={isLoadingPerformance}
              displayInAccountCurrency={row.accountCurrency !== row.baseCurrency}
            />
          );
        }
        const isExpanded = expandedGroups[groupKey];
        return (
          <div
            key={groupKey}
            className={cn(
              cardSurfaceClassName,
              "overflow-hidden transition-shadow duration-150 hover:shadow-md",
            )}
          >
            <div className="cursor-pointer">
              <AccountSummaryComponent
                showIcon={showIcons}
                item={row}
                isExpanded={isExpanded}
                onToggle={() => toggleGroup(groupKey)}
                isLoadingValuation={isLoadingCurrentValuations}
                isLoadingPerformance={isLoadingPerformanceQueries}
              />
            </div>
            {isExpanded && (
              <div className="border-border/50 border-t">
                <div className="divide-border/50 divide-y">
                  {row.accounts?.map((account) => (
                    <div key={account.accountId} className="px-4 py-3 md:px-5 md:py-4">
                      <AccountSummaryComponent
                        showIcon={showIcons}
                        item={account}
                        isLoadingValuation={isLoadingCurrentValuations}
                        isLoadingPerformance={isLoadingPerformance}
                        displayInAccountCurrency={account.accountCurrency !== account.baseCurrency}
                        isNested
                      />
                    </div>
                  ))}
                </div>
              </div>
            )}
          </div>
        );
      });
    }, [
      combinedAccountViews,
      selectedAccountIds,
      groupedAccounts,
      grouping,
      brokerLogos,
      compareRows,
      compareGroups,
      expandedGroups,
      toggleGroup,
      showIcons,
      isLoadingAccounts,
      isLoadingInstitutions,
      isLoadingCurrentValuations,
      isLoadingPerformanceQueries,
      performanceSummaries,
      returnView,
      performanceExcludedIds,
      isErrorAccounts,
      errorAccounts,
      settings?.baseCurrency,
      t,
    ]);

    const valueOf = (accountId: string) =>
      Number(currentAccountValuations?.find((v) => v.accountId === accountId)?.totalValueBase ?? 0);

    // Every visible account, also outside the selected portfolio, as they have one order.
    const accountsToReorder = () =>
      allAccounts
        .filter((account) => account.isActive)
        .sort((a, b) => rankOf(a.id) - rankOf(b.id) || valueOf(b.id) - valueOf(a.id));

    // Every group with a visible account, also outside the selected portfolio, likewise.
    // The menu orders groups when there are groups to put in order, not only when a
    // grouping is picked: accounts without an institution, say, stay accounts, and with
    // one group the accounts' sort is what changes the list.
    const isGrouped = groupedAccounts.groups.length > 1;

    const groupsToReorder = (): OrderItem[] =>
      groupAccounts(allAccounts, (account) => accountGroupOf(account, grouping, institutionNames))
        .groups.map(({ group, accounts: members }) => ({
          group,
          platformId: grouping === "institution" ? members[0].platformId : null,
          value: members.reduce((sum, account) => sum + valueOf(account.id), 0),
        }))
        .sort((a, b) => groupRankOf(a.group.key) - groupRankOf(b.group.key) || b.value - a.value)
        .map(({ group, platformId }) => ({
          id: group.key,
          name: group.name,
          icon: platformId ? (
            <InstitutionLogo
              institution={{
                id: platformId,
                name: group.name,
                logoUrl: brokerLogos.get(platformId),
              }}
              className="size-6 rounded-md"
            />
          ) : (
            <IconTile icon={Icons.WalletCards} />
          ),
        }));

    const sortOptions: { value: AccountSorting; label: string }[] = [
      { value: "value", label: t("dashboard:holdings.sort_total_value") },
      { value: "name", label: t("common:name") },
      { value: "custom", label: t("dashboard:accounts_view.custom_order") },
    ];

    return (
      <div className="mb-4 w-full space-y-0">
        <DashboardSectionHeader
          title={t("dashboard:accounts")}
          action={
            <ViewMenu
              label={t("dashboard:accounts_view.label")}
              disabled={isLoadingAccounts || combinedAccountViews.length === 0}
              open={menuOpen}
              onOpenChange={setMenuOpen}
            >
              <ViewMenuOptions
                title={t("dashboard:accounts_view.group_by")}
                value={grouping}
                onChange={setGrouping}
                options={[
                  { value: "group", label: t("settings:accounts_form_group_label") },
                  { value: "institution", label: t("account:institution") },
                  { value: "none", label: t("dashboard:accounts_view.no_grouping") },
                ]}
              />
              <ViewMenuSeparator />
              {/* Grouped, the list's rows are its groups; otherwise, its accounts. */}
              <ViewMenuOptions
                title={t("dashboard:holdings.filter_sort_by")}
                value={isGrouped ? groupSorting : sorting}
                onChange={isGrouped ? setGroupSorting : setSorting}
                options={sortOptions}
              />
              <ViewMenuSeparator />
              <ViewMenuSwitch
                label={t("dashboard:accounts_view.show_icons")}
                checked={showIcons}
                onChange={setShowIcons}
              />
              <ViewMenuAction
                label={
                  isGrouped
                    ? t("dashboard:accounts_view.reorder_groups")
                    : t("dashboard:accounts_view.reorder")
                }
                onClick={() => {
                  setMenuOpen(false);
                  setReordering(isGrouped ? "groups" : "accounts");
                }}
              />
            </ViewMenu>
          }
        />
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
        {reordering === "accounts" && (
          <AccountOrderDialog
            accounts={accountsToReorder()}
            brokerLogos={brokerLogos}
            onSave={async (accountIds) => {
              await saveOrder(accountIds);
              setSorting("custom");
            }}
            onClose={() => setReordering(null)}
          />
        )}
        {reordering === "groups" && (
          <OrderDialog
            title={t("dashboard:accounts_view.reorder_groups_title")}
            description={t("dashboard:accounts_view.reorder_groups_description")}
            items={groupsToReorder()}
            onSave={async (groupKeys) => {
              await saveGroupOrder(groupKeys);
              setGroupSorting("custom");
            }}
            onClose={() => setReordering(null)}
          />
        )}
      </div>
    );
  },
);
AccountsSummary.displayName = "AccountsSummary";
