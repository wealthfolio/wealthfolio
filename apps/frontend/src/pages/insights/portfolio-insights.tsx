import { AccountScopeSelector } from "@/components/account-filter-selector";
import { SwipablePage, SwipablePageView } from "@/components/page";
import { useSpendingSettings } from "@/features/spending/hooks/use-spending-settings";
import { useAccountScopeStore } from "@/lib/account-scope-store";
import { Icons } from "@wealthfolio/ui";
import { Card, CardContent, CardHeader } from "@wealthfolio/ui/components/ui/card";
import { Skeleton } from "@wealthfolio/ui/components/ui/skeleton";
import { lazy, Suspense, useMemo, useState, type ReactNode } from "react";
import { useTranslation } from "react-i18next";

const OverviewPage = lazy(() =>
  import("./overview/overview-page").then((module) => ({ default: module.OverviewPage })),
);
const PerformancePage = lazy(() => import("@/pages/performance/performance-page"));
const IncomePage = lazy(() => import("@/pages/income/income-page"));
const SpendingInsightsPage = lazy(() => import("@/features/spending/pages/spending-insights-page"));

// Loading skeleton to show while the dashboard is loading
const DashboardLoader = () => {
  const { t } = useTranslation();
  return (
    <div className="flex h-full w-full flex-col space-y-4 p-4">
      <Card>
        <CardHeader className="space-y-2">
          <Skeleton className="h-8 w-3/4" />
          <Skeleton className="h-4 w-1/2" />
        </CardHeader>
        <CardContent className="space-y-4">
          <div className="grid gap-4 md:grid-cols-3">
            <Skeleton className="h-32 w-full" />
            <Skeleton className="h-32 w-full" />
            <Skeleton className="h-32 w-full" />
          </div>
          <Skeleton className="h-64 w-full" />
        </CardContent>
      </Card>
      <div className="flex items-center justify-center py-8">
        <span className="text-muted-foreground text-sm">
          {t("insights:insights.loading_dashboard")}
        </span>
      </div>
    </div>
  );
};

export default function PortfolioInsightsPage() {
  const { t } = useTranslation();
  const accountFilter = useAccountScopeStore((state) => state.scope);
  const setAccountScope = useAccountScopeStore((state) => state.setScope);
  const [overviewToolbarActions, setOverviewToolbarActions] = useState<ReactNode | null>(null);
  const [spendingToolbarActions, setSpendingToolbarActions] = useState<ReactNode | null>(null);

  const [customizeAction, setCustomizeAction] = useState<ReactNode | null>(null);
  const { isEnabled: spendingEnabled } = useSpendingSettings();

  const holdingsActions = useMemo(
    () =>
      overviewToolbarActions ?? (
        <div className="flex items-center gap-2">
          <AccountScopeSelector value={accountFilter} onChange={setAccountScope} />
          {customizeAction}
        </div>
      ),
    [accountFilter, overviewToolbarActions, customizeAction, setAccountScope],
  );

  // Define the views with icons
  const views: SwipablePageView[] = useMemo(() => {
    const items: SwipablePageView[] = [
      {
        value: "overview",
        label: t("insights:insights.tab_overview"),
        icon: Icons.PieChart,
        content: (
          <Suspense fallback={<DashboardLoader />}>
            <OverviewPage
              filter={accountFilter}
              onFilterChange={setAccountScope}
              onToolbarActionsChange={setOverviewToolbarActions}
              onCustomizeActionChange={setCustomizeAction}
            />
          </Suspense>
        ),
        actions: holdingsActions,
      },
      {
        value: "performance",
        label: t("insights:insights.tab_performance"),
        icon: Icons.TrendingUp,
        content: (
          <Suspense fallback={<DashboardLoader />}>
            <PerformancePage />
          </Suspense>
        ),
      },
      {
        value: "income",
        label: t("insights:insights.tab_income"),
        icon: Icons.HandCoins,
        content: (
          <Suspense fallback={<DashboardLoader />}>
            <IncomePage />
          </Suspense>
        ),
      },
    ];
    if (spendingEnabled) {
      items.push({
        value: "spending",
        label: t("dashboard:tabs.spending"),
        icon: Icons.Wallet,
        content: (
          <Suspense fallback={<DashboardLoader />}>
            <SpendingInsightsPage onToolbarActionsChange={setSpendingToolbarActions} />
          </Suspense>
        ),
        actions: spendingToolbarActions,
      });
    }
    return items;
  }, [accountFilter, holdingsActions, setAccountScope, spendingEnabled, spendingToolbarActions, t]);

  return (
    <SwipablePage
      views={views}
      defaultView="overview"
      withPadding={true}
      mobileActionsPlacement="view"
    />
  );
}
