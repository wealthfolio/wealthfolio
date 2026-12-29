import { SPENDING_ENTRY_PATH } from "./features/spending/lib/activity-entry";
import { lazy, memo, Suspense, useEffect, useState } from "react";
import { Navigate, Route, Routes, useLocation, type Location } from "react-router-dom";

import {
  getDynamicRoutes,
  subscribeToNavigationUpdates,
  type DynamicRouteEntry,
} from "@/addons/addons-runtime-context";
import { AddonRouteFallback } from "@/addons/addon-route-fallback";
import { AddonIframeRoute } from "@/addons/iframe/addon-iframe-route";
import PortfolioPage from "@/pages/dashboard/portfolio-page";
import NotFoundPage from "@/pages/not-found";

const SpendingActivityPage = lazy(() => import("./features/spending/pages/spending-activity-page"));
const ConnectPage = lazy(() => import("@/features/wealthfolio-connect/pages/connect-page"));
const ReviewAccountsPage = lazy(
  () => import("@/features/wealthfolio-connect/pages/review-accounts-page"),
);
const ActivityManagerPage = lazy(() => import("@/pages/activity/activity-manager-page"));
const ActivityPage = lazy(() => import("@/pages/activity/activity-page"));
const ActivityImportPage = lazy(() => import("@/pages/activity/import/activity-import-page"));
const TransferReviewPage = lazy(() =>
  import("@/pages/activity/transfer-review/transfer-review-page").then((module) => ({
    default: module.TransferReviewPage,
  })),
);
const AssetsPage = lazy(() => import("@/pages/asset/assets-page"));
const HoldingsPage = lazy(() => import("@/pages/holdings/holdings-page"));
const PortfolioInsightsPage = lazy(() => import("@/pages/insights/portfolio-insights"));
const SettingsAccountsPage = lazy(() => import("@/pages/settings/accounts/accounts-page"));
const SettingsInstitutionsPage = lazy(
  () => import("@/pages/settings/accounts/institutions/institutions-page"),
);
const PortfoliosPage = lazy(() => import("@/pages/settings/portfolios/portfolios-page"));
const SettingsAppearancePage = lazy(() => import("@/pages/settings/appearance/appearance-page"));
const SettingsLayout = lazy(() => import("@/pages/settings/settings-layout"));
const AccountPage = lazy(() => import("./pages/account/account-page"));
const AiAssistantPage = lazy(() => import("./pages/ai-assistant/ai-assistant-page"));
const AssetProfilePage = lazy(() => import("./pages/asset/asset-profile-page"));
const HealthPage = lazy(() => import("./pages/health/health-page"));
const AboutSettingsPage = lazy(() => import("./pages/settings/about/about-page"));
const AddonSettingsPage = lazy(() => import("./pages/settings/addons/addon-settings"));
const AgentAccessPage = lazy(() => import("./pages/settings/agent-access/agent-access-page"));
const AiProvidersPage = lazy(() => import("./pages/settings/ai-providers/ai-providers-page"));
const ContributionLimitPage = lazy(
  () => import("./pages/settings/contribution-limits/contribution-limits-page"),
);
const ContributionLimitDetailPage = lazy(() =>
  import("./pages/settings/contribution-limits/contribution-limit-detail-page").then((module) => ({
    default: module.ContributionLimitDetailPage,
  })),
);
const ExportSettingsPage = lazy(() => import("./pages/settings/exports/exports-page"));
const GeneralSettingsPage = lazy(() => import("./pages/settings/general/general-page"));
const MarketDataImportPage = lazy(
  () => import("./pages/settings/market-data/market-data-import-page"),
);
const MarketDataSettingsPage = lazy(
  () => import("./pages/settings/market-data/market-data-settings"),
);
const TaxonomiesPage = lazy(() => import("./pages/settings/taxonomies/taxonomies-page"));
const ConnectSettingsPage = lazy(
  () => import("./pages/settings/wealthfolio-connect/connect-settings-page"),
);
const SpendingBudgetPage = lazy(() => import("./features/spending/pages/spending-budget-page"));
const SpendingSettingsPage = lazy(() => import("./pages/settings/spending/spending-settings-page"));
const SpendingSettingsCategoriesPage = lazy(
  () => import("./pages/settings/spending/categories/spending-categories-page"),
);
const SpendingSettingsEventsPage = lazy(
  () => import("./pages/settings/spending/events/spending-events-page"),
);
const SpendingSettingsPayeesPage = lazy(
  () => import("./pages/settings/spending/payees/spending-payees-page"),
);
const SpendingSettingsRulesPage = lazy(
  () => import("./pages/settings/spending/rules/spending-rules-page"),
);
const SpendingSetupPage = lazy(() => import("./pages/settings/spending/setup/spending-setup-page"));
const GoalsDashboardPage = lazy(() => import("@/features/goals/pages/goals-dashboard-page"));
const GoalNewPage = lazy(() => import("@/features/goals/pages/goal-new-page"));
const GoalDetailPage = lazy(() => import("@/features/goals/pages/goal-detail-page"));
const GoalRetirementGuidePage = lazy(
  () => import("@/features/goals/pages/goal-retirement-guide-page"),
);

// Old deep links carry stage/period/range params and a #cashflow anchor.
function SpendingInsightsRedirect() {
  const { search, hash } = useLocation();
  const params = new URLSearchParams(search);
  params.set("tab", "spending");
  return <Navigate to={{ pathname: "/insights", search: `?${params}`, hash }} replace />;
}

function useDynamicAddonRoutes() {
  const [dynamicRoutes, setDynamicRoutes] = useState<DynamicRouteEntry[]>(getDynamicRoutes);

  useEffect(() => {
    const updateRoutes = () => setDynamicRoutes(getDynamicRoutes());
    updateRoutes();
    const unsubscribe = subscribeToNavigationUpdates(updateRoutes);
    return () => {
      unsubscribe();
    };
  }, []);

  return dynamicRoutes;
}

interface AppScreenRoutesProps {
  /**
   * Location to render instead of the current one. The phone layout keeps
   * earlier screens of a stack mounted, each at its own location.
   */
  location?: Partial<Location>;
}

/**
 * Pages of the main app, rendered inside `AppLayout`. Memoized so the shell
 * re-rendering (pull to refresh moves on every touch) does not re-render pages.
 */
export const AppScreenRoutes = memo(function AppScreenRoutes({ location }: AppScreenRoutesProps) {
  const dynamicRoutes = useDynamicAddonRoutes();

  return (
    <Suspense fallback={null}>
      <Routes location={location}>
        <Route index element={<PortfolioPage />} />
        <Route path="dashboard" element={<PortfolioPage />} />
        <Route path="activities" element={<ActivityPage />} />
        <Route
          path="activities/add"
          element={<ActivityPage key="transfer-holdings" initialAction="transfer-holdings" />}
        />
        <Route path="activities/manage" element={<ActivityManagerPage />} />
        <Route path="activities/transfers" element={<TransferReviewPage />} />
        <Route path="holdings" element={<HoldingsPage />} />
        <Route path="holdings/:assetId" element={<AssetProfilePage />} />
        <Route path="import" element={<ActivityImportPage />} />
        <Route path="accounts/:id" element={<AccountPage />} />
        <Route path="income" element={<Navigate to="/insights?tab=income" replace />} />
        <Route path="performance" element={<Navigate to="/insights?tab=performance" replace />} />
        <Route path="insights" element={<PortfolioInsightsPage />} />
        <Route path="health" element={<HealthPage />} />
        <Route path="assistant" element={<AiAssistantPage />} />
        <Route path="connect" element={<ConnectPage />} />
        <Route path="connect/review" element={<ReviewAccountsPage />} />
        <Route
          path="allocation-targets"
          element={<Navigate to="/insights?tab=overview" replace />}
        />
        <Route path="goals" element={<GoalsDashboardPage />} />
        <Route path="goals/new" element={<GoalNewPage />} />
        <Route path="goals/:goalId/guide" element={<GoalRetirementGuidePage />} />
        <Route path="goals/:goalId" element={<GoalDetailPage />} />
        <Route path="spending/insights" element={<SpendingInsightsRedirect />} />
        <Route path={SPENDING_ENTRY_PATH} element={<SpendingActivityPage />} />
        <Route path="spending/budget" element={<SpendingBudgetPage />} />
        {/* Dynamic addon routes */}
        {dynamicRoutes.map(({ path, addonId, routeId }) => (
          <Route
            key={`${addonId}:${routeId}`}
            path={path}
            element={<AddonIframeRoute addonId={addonId} routeId={routeId} />}
          />
        ))}
        {/* Add-on paths with no route yet: skeleton until add-ons load, then 404 */}
        <Route path="addon/*" element={<AddonRouteFallback />} />
        <Route path="addons/*" element={<AddonRouteFallback />} />
        <Route path="settings" element={<SettingsLayout />}>
          <Route index element={<GeneralSettingsPage />} />
          <Route path="general" element={<GeneralSettingsPage />} />
          <Route path="accounts" element={<SettingsAccountsPage />} />
          <Route path="accounts/institutions" element={<SettingsInstitutionsPage />} />
          <Route path="portfolios" element={<PortfoliosPage />} />
          <Route path="appearance" element={<SettingsAppearancePage />} />
          <Route path="about" element={<AboutSettingsPage />} />
          <Route path="exports" element={<ExportSettingsPage />} />
          <Route path="contribution-limits" element={<ContributionLimitPage />} />
          <Route path="contribution-limits/:limitId" element={<ContributionLimitDetailPage />} />
          <Route path="spending" element={<SpendingSettingsPage />} />
          <Route path="spending/categories" element={<SpendingSettingsCategoriesPage />} />
          <Route path="spending/events" element={<SpendingSettingsEventsPage />} />
          <Route path="spending/payees" element={<SpendingSettingsPayeesPage />} />
          <Route path="spending/rules" element={<SpendingSettingsRulesPage />} />
          <Route path="spending/setup" element={<SpendingSetupPage />} />
          <Route path="market-data" element={<MarketDataSettingsPage />} />
          <Route path="market-data/import" element={<MarketDataImportPage />} />
          <Route path="securities" element={<AssetsPage />} />
          <Route path="taxonomies" element={<TaxonomiesPage />} />
          <Route path="connect" element={<ConnectSettingsPage />} />
          <Route path="ai-providers" element={<AiProvidersPage />} />
          <Route path="agent-access" element={<AgentAccessPage />} />
          <Route path="addons" element={<AddonSettingsPage />} />
        </Route>
        <Route path="*" element={<NotFoundPage />} />
      </Routes>
    </Suspense>
  );
});
