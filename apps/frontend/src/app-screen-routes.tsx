import { SPENDING_ENTRY_PATH } from "./features/spending/lib/activity-entry";
import SpendingActivityPage from "./features/spending/pages/spending-activity-page";
import { memo, useEffect, useState } from "react";
import { Navigate, Route, Routes, useLocation, type Location } from "react-router-dom";
import { useTranslation } from "react-i18next";

import {
  getDynamicRoutes,
  subscribeToNavigationUpdates,
  type DynamicRouteEntry,
} from "@/addons/addons-runtime-context";
import { AddonRouteFallback } from "@/addons/addon-route-fallback";
import { AddonIframeRoute } from "@/addons/iframe/addon-iframe-route";
import ConnectPage from "@/features/wealthfolio-connect/pages/connect-page";
import { RemoteModeUnavailable } from "@/features/remote-mode/remote-mode-unavailable";
import { useRemoteMode } from "@/features/remote-mode/remote-mode-context";
import RemoteModeSettingsPage from "@/features/remote-mode/remote-mode-settings-page";
import ReviewAccountsPage from "@/features/wealthfolio-connect/pages/review-accounts-page";
import ActivityManagerPage from "@/pages/activity/activity-manager-page";
import ActivityPage from "@/pages/activity/activity-page";
import ActivityImportPage from "@/pages/activity/import/activity-import-page";
import { TransferReviewPage } from "@/pages/activity/transfer-review/transfer-review-page";
import AssetsPage from "@/pages/asset/assets-page";
import PortfolioPage from "@/pages/dashboard/portfolio-page";
import HoldingsPage from "@/pages/holdings/holdings-page";
import PortfolioInsightsPage from "@/pages/insights/portfolio-insights";
import NotFoundPage from "@/pages/not-found";
import SettingsAccountsPage from "@/pages/settings/accounts/accounts-page";
import SettingsInstitutionsPage from "@/pages/settings/accounts/institutions/institutions-page";
import PortfoliosPage from "@/pages/settings/portfolios/portfolios-page";
import SettingsAppearancePage from "@/pages/settings/appearance/appearance-page";
import SettingsLayout from "@/pages/settings/settings-layout";
import AccountPage from "./pages/account/account-page";
import AiAssistantPage from "./pages/ai-assistant/ai-assistant-page";
import AssetProfilePage from "./pages/asset/asset-profile-page";
import HealthPage from "./pages/health/health-page";
import AboutSettingsPage from "./pages/settings/about/about-page";
import AddonSettingsPage from "./pages/settings/addons/addon-settings";
import AgentAccessPage from "./pages/settings/agent-access/agent-access-page";
import AiProvidersPage from "./pages/settings/ai-providers/ai-providers-page";
import ContributionLimitPage from "./pages/settings/contribution-limits/contribution-limits-page";
import { ContributionLimitDetailPage } from "./pages/settings/contribution-limits/contribution-limit-detail-page";
import ExportSettingsPage from "./pages/settings/exports/exports-page";
import GeneralSettingsPage from "./pages/settings/general/general-page";
import MarketDataImportPage from "./pages/settings/market-data/market-data-import-page";
import MarketDataSettingsPage from "./pages/settings/market-data/market-data-settings";
import TaxonomiesPage from "./pages/settings/taxonomies/taxonomies-page";
import ConnectSettingsPage from "./pages/settings/wealthfolio-connect/connect-settings-page";
import SpendingBudgetPage from "./features/spending/pages/spending-budget-page";
import SpendingSettingsPage from "./pages/settings/spending/spending-settings-page";
import SpendingSettingsCategoriesPage from "./pages/settings/spending/categories/spending-categories-page";
import SpendingSettingsEventsPage from "./pages/settings/spending/events/spending-events-page";
import SpendingSettingsPayeesPage from "./pages/settings/spending/payees/spending-payees-page";
import SpendingSettingsRulesPage from "./pages/settings/spending/rules/spending-rules-page";
import SpendingSetupPage from "./pages/settings/spending/setup/spending-setup-page";
import GoalsDashboardPage from "@/features/goals/pages/goals-dashboard-page";
import GoalNewPage from "@/features/goals/pages/goal-new-page";
import GoalDetailPage from "@/features/goals/pages/goal-detail-page";
import GoalRetirementGuidePage from "@/features/goals/pages/goal-retirement-guide-page";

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
  const { t } = useTranslation();
  const dynamicRoutes = useDynamicAddonRoutes();
  const { isRemoteMode } = useRemoteMode();
  // In Remote Mode the device never signs in to Connect itself (broker sync
  // runs on the server), so the Connect screens are replaced by a notice.
  const connectElement = isRemoteMode ? (
    <RemoteModeUnavailable heading={t("settings:nav.items.connect")} />
  ) : (
    <ConnectPage />
  );
  const connectSettingsElement = isRemoteMode ? (
    <RemoteModeUnavailable heading={t("settings:nav.items.connect")} />
  ) : (
    <ConnectSettingsPage />
  );
  // Same gating as the Connect screens: in Remote Mode the account-review
  // flow lives on the server, so the device shows the notice instead.
  const connectReviewElement = isRemoteMode ? (
    <RemoteModeUnavailable heading={t("settings:nav.items.connect")} />
  ) : (
    <ReviewAccountsPage />
  );

  return (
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
      <Route path="connect" element={connectElement} />
      <Route path="connect/review" element={connectReviewElement} />
      <Route path="allocation-targets" element={<Navigate to="/insights?tab=overview" replace />} />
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
        <Route path="connect" element={connectSettingsElement} />
        <Route path="remote-server" element={<RemoteModeSettingsPage />} />
        <Route path="ai-providers" element={<AiProvidersPage />} />
        <Route path="agent-access" element={<AgentAccessPage />} />
        <Route path="addons" element={<AddonSettingsPage />} />
      </Route>
      <Route path="*" element={<NotFoundPage />} />
    </Routes>
  );
});
