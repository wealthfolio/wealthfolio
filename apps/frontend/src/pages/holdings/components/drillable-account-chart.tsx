import { getAccounts } from "@/adapters";
import { AllocationBreadcrumb } from "@/components/allocation-breadcrumb";
import { useAccountsSimplePerformance } from "@/hooks/use-accounts-simple-performance";
import { useDrillDownState } from "@/hooks/use-drill-down-state";
import { QueryKeys } from "@/lib/query-keys";
import { useSettingsContext } from "@/lib/settings-provider";
import type { Account, AccountValueSource } from "@/lib/types";
import { useQuery } from "@tanstack/react-query";
import {
  Card,
  CardContent,
  CardHeader,
  CardTitle,
  DonutChart,
  Skeleton,
  Empty,
  EmptyHeader,
  EmptyDescription,
  Icons,
  Tooltip,
  TooltipContent,
  TooltipProvider,
  TooltipTrigger,
} from "@wealthfolio/ui";
import { useId, useMemo, useState } from "react";
import { useTranslation } from "react-i18next";
import { Link } from "react-router-dom";

interface DrillableAccountChartProps {
  isLoading?: boolean;
  isUnavailable?: boolean;
  /** Shown instead of the chart when its values can't be shown, such as under a type filter. */
  unavailableMessage?: string;
  accountIds?: string[];
  accountValuations?: AccountValueSource[];
  onAccountClick?: (accountId: string, accountName: string) => void;
}

/**
 * A semi-donut chart for account allocation with drill-down.
 * Root level shows account groups (or ungrouped accounts).
 * Drilled level shows individual accounts within the selected group.
 */
export function DrillableAccountChart({
  isLoading: isLoadingProp,
  isUnavailable,
  unavailableMessage,
  accountIds,
  accountValuations,
  onAccountClick,
}: DrillableAccountChartProps) {
  const { t } = useTranslation();
  const unavailableHintId = useId();
  const { settings } = useSettingsContext();
  const baseCurrency = settings?.baseCurrency ?? "USD";
  const [activeIndex, setActiveIndex] = useState(0);
  const { path, drillDown, navigateTo, isAtRoot } = useDrillDownState();

  const { data: allAccounts = [], isLoading: isLoadingAccounts } = useQuery<Account[], Error>({
    queryKey: [QueryKeys.ACCOUNTS],
    queryFn: () => getAccounts(),
  });

  const accounts = accountIds ? allAccounts.filter((a) => accountIds.includes(a.id)) : allAccounts;

  const { data: performanceData, isLoading: isLoadingPerformance } = useAccountsSimplePerformance(
    accounts,
    { enabled: accountValuations === undefined },
  );

  const isLoading =
    isLoadingProp || isLoadingAccounts || (accountValuations === undefined && isLoadingPerformance);

  // Build account data with group info
  const accountsWithValues = useMemo(() => {
    const valuationData: AccountValueSource[] | undefined = accountValuations ?? performanceData;
    if (!accounts?.length || !valuationData) return [];

    return accounts
      .map((account) => {
        const valuation = valuationData.find((p) => p.accountId === account.id);
        if (!valuation) return null;

        const valueBase =
          valuation.totalValueBase != null
            ? Number(valuation.totalValueBase) || 0
            : (Number(valuation.totalValue) || 0) * (Number(valuation.fxRateToBase) || 1);
        if (valueBase <= 0) return null;

        return {
          id: account.id,
          name: account.name,
          group: account.group || account.name, // Use name as group if no group
          value: valueBase,
          currency: baseCurrency,
        };
      })
      .filter((a): a is NonNullable<typeof a> => a !== null);
  }, [accounts, accountValuations, performanceData, baseCurrency]);

  // Root level: grouped by account group
  const groupedData = useMemo(() => {
    const groupMap = new Map<string, { value: number; currency: string; accountIds: string[] }>();

    accountsWithValues.forEach((acc) => {
      const existing = groupMap.get(acc.group);
      if (existing) {
        existing.value += acc.value;
        existing.accountIds.push(acc.id);
      } else {
        groupMap.set(acc.group, {
          value: acc.value,
          currency: acc.currency,
          accountIds: [acc.id],
        });
      }
    });

    return Array.from(groupMap.entries())
      .map(([name, data]) => ({
        id: name,
        name,
        value: data.value,
        currency: data.currency,
        accountIds: data.accountIds,
      }))
      .sort((a, b) => b.value - a.value);
  }, [accountsWithValues]);

  // Drilled level: individual accounts in selected group
  const drilledData = useMemo(() => {
    if (path.length === 0) return [];

    const currentGroup = path[path.length - 1].name;

    return accountsWithValues
      .filter((acc) => acc.group === currentGroup)
      .map((acc) => ({
        id: acc.id,
        name: acc.name,
        value: acc.value,
        currency: acc.currency,
      }))
      .sort((a, b) => b.value - a.value);
  }, [path, accountsWithValues]);

  // The drilled group can vanish while the chart stays mounted (account scope changed,
  // account regrouped) — return to the groups instead of showing an empty level.
  if (!isAtRoot && !isLoading && drilledData.length === 0) {
    navigateTo(0);
  }

  const data = isAtRoot ? groupedData : drilledData;

  // The selection points at an account/group, not at a position — reset it when the set
  // changes instead of pointing at a different one.
  const entryKey = data.map((item) => item.id).join("|");
  const [renderedEntryKey, setRenderedEntryKey] = useState(entryKey);
  if (entryKey !== renderedEntryKey) {
    setRenderedEntryKey(entryKey);
    setActiveIndex(0);
  }

  const handleSectionClick = (
    sectionData: { name: string; value: number; currency: string },
    index: number,
  ) => {
    setActiveIndex(index);

    const clickedItem = data.find((d) => d.name === sectionData.name);
    if (!clickedItem) return;

    if (isAtRoot) {
      // Check if this group has multiple accounts
      const group = groupedData.find((g) => g.name === clickedItem.name);
      if (group && group.accountIds.length > 1) {
        // Drill down to show individual accounts
        drillDown(clickedItem.id, clickedItem.name);
        setActiveIndex(0);
      } else if (group?.accountIds.length === 1) {
        // Single account in group, trigger click handler directly
        onAccountClick?.(group.accountIds[0], clickedItem.name);
      }
    } else {
      // At account level, trigger parent handler
      onAccountClick?.(clickedItem.id, clickedItem.name);
    }
  };

  const handleBreadcrumbNavigate = (index: number) => {
    navigateTo(index);
    setActiveIndex(0);
  };

  if (isLoading) {
    return (
      <Card className="overflow-hidden backdrop-blur-sm">
        <CardHeader className="px-5 pt-5 pb-1">
          <Skeleton className="h-4 w-30" />
        </CardHeader>
        <CardContent className="px-5 pt-0 pb-5">
          <div className="flex h-40 items-center justify-center">
            <Skeleton className="h-30 w-30 rounded-full" />
          </div>
        </CardContent>
      </Card>
    );
  }

  return (
    <Card className="overflow-hidden backdrop-blur-sm">
      <CardHeader className="px-5 pt-5 pb-1">
        {isAtRoot ? (
          <CardTitle className="text-muted-foreground text-xs font-semibold tracking-[0.18em] uppercase">
            {t("holdings:accounts")}
          </CardTitle>
        ) : (
          <AllocationBreadcrumb
            path={path}
            rootLabel={t("holdings:accounts")}
            onNavigate={handleBreadcrumbNavigate}
          />
        )}
      </CardHeader>
      <CardContent className="px-5 pt-0 pb-5">
        {unavailableMessage ? (
          <Empty>
            <EmptyHeader>
              <EmptyDescription>{unavailableMessage}</EmptyDescription>
            </EmptyHeader>
          </Empty>
        ) : !isUnavailable && data.length > 0 ? (
          <DonutChart
            data={data}
            activeIndex={activeIndex}
            onSectionClick={handleSectionClick}
            startAngle={180}
            endAngle={0}
          />
        ) : (
          <Empty>
            <EmptyHeader>
              <EmptyDescription className="flex items-center justify-center">
                {t(isUnavailable ? "performance:not_available" : "holdings:no_account_data")}
                {isUnavailable && (
                  <TooltipProvider>
                    <Tooltip>
                      <TooltipTrigger
                        render={
                          <Link
                            to="/health"
                            aria-label={t("common:component.open_health_center_for", {
                              label: t("holdings:account_allocation"),
                            })}
                            aria-describedby={unavailableHintId}
                            className="text-muted-foreground hover:text-foreground focus-visible:outline-ring inline-flex size-8 items-center justify-center rounded-full focus-visible:outline-2"
                          />
                        }
                      >
                        <Icons.Info className="size-3.5" aria-hidden="true" />
                      </TooltipTrigger>
                      <TooltipContent id={unavailableHintId} role="tooltip">
                        <p>{t("common:valuation_incomplete")}</p>
                        <p>{t("common:notifications.review_the_details_in_the_health_center")}</p>
                      </TooltipContent>
                    </Tooltip>
                  </TooltipProvider>
                )}
              </EmptyDescription>
            </EmptyHeader>
          </Empty>
        )}
      </CardContent>
    </Card>
  );
}
