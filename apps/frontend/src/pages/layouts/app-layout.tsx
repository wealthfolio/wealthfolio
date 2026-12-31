import SpendingActivityPage from "@/features/spending/pages/spending-activity-page";
import { getSpendingBackgroundLocation } from "@/features/spending/lib/activity-entry";
import { AppScreenRoutes } from "@/app-screen-routes";
import AppLauncher from "@/components/app-launcher";
import { MobileLoadingIndicator } from "@/components/mobile-loading-indicator";
import { UpdateDialog } from "@/components/update-dialog";
import { PortfolioSyncProvider } from "@/context/portfolio-sync-context";
import { MobileSyncAttentionBanner } from "@/features/devices-sync/components";
import { useLocalDeviceSyncStatus } from "@/features/devices-sync/hooks";
import { useActiveAppSyncTrigger } from "@/features/devices-sync/hooks/use-active-app-sync-trigger";
import { BrokerSecurityLaunchPrompt } from "@/features/wealthfolio-connect/components/broker-security-prompt";
import { usePostLoginConnectSync } from "@/features/wealthfolio-connect/hooks";
import { useIsMobileViewport, usePlatform } from "@/hooks/use-platform";
import { useSettingsContext } from "@/lib/settings-provider";
import { cn } from "@/lib/utils";
import { MobileNavigationContainer } from "@/pages/layouts/mobile-navigation-container";
import useGlobalEventListener from "@/use-global-event-listener";
import { ApplicationShell, ErrorBoundary, PageScrollContainer } from "@wealthfolio/ui";
import { useEffect, useMemo, useState, type ComponentProps, type ReactNode } from "react";
import { Navigate, useLocation } from "react-router-dom";
import { useNavigation } from "./navigation/app-navigation";
import { AppSidebar } from "./navigation/app-sidebar";
import { FloatingNavigationBar } from "./navigation/floating-navigation-bar";
import { MobileNavBar } from "./navigation/mobile-navbar";
import { NavigationModeProvider, useNavigationMode } from "./navigation/navigation-mode-context";
import { MobileStackProvider } from "./mobile-stack/mobile-stack-provider";
import { HOME_TAB, OUTSIDE_TAB_PREFIXES, stackTabsFor } from "./mobile-stack/stack-config";
import { PageErrorBoundary } from "./page-error-boundary";
import { getPageScrollKey } from "./page-scroll-key";

interface MobileStackBoundaryProps {
  enabled: boolean;
  config: ComponentProps<typeof MobileStackProvider>["config"];
  children: ReactNode;
}

/** Phone pages and the tab bar share one screen stack. */
function MobileStackBoundary({ enabled, config, children }: MobileStackBoundaryProps) {
  return enabled ? <MobileStackProvider config={config}>{children}</MobileStackProvider> : children;
}

const AppLayoutContent = () => {
  const { settings } = useSettingsContext();
  const location = useLocation();
  const navigation = useNavigation();
  const { platform, isMobile, isMacOS, isTauri, isAndroid } = usePlatform();
  const isMobileViewport = useIsMobileViewport();
  const isIPad =
    typeof window !== "undefined" &&
    (/ipad/i.test(window.navigator.userAgent) ||
      (/macintosh/i.test(window.navigator.userAgent) && window.navigator.maxTouchPoints > 1));
  const { isLaunchBar, isFocusMode } = useNavigationMode();
  const shouldUseMobileNavigation = isIPad ? false : isMobile || isMobileViewport;
  const shouldUseBottomNavigation = shouldUseMobileNavigation || (isLaunchBar && !isFocusMode);
  const isDesktopFocusMode = !shouldUseMobileNavigation && isFocusMode;
  const hasSidebar = !shouldUseBottomNavigation && !isDesktopFocusMode;
  // macOS only: `titleBarStyle: "Overlay"` floats the traffic lights over the
  // WebView, and without the sidebar nothing covers the top-left corner they
  // occupy. Observed at y 8-20 against pills starting at y 16, so 8px clears
  // them with a small margin. Consumed by .titlebar-nudge.
  const titleBarNudge =
    isTauri && isMacOS && !shouldUseMobileNavigation && !hasSidebar
      ? "translateY(0.5rem)"
      : undefined;
  // Only a desktop app window can be dragged. In a browser or on a phone the
  // strip would just cover the top of the page's buttons, so wait for the
  // platform lookup: until it resolves, usePlatform reports a desktop.
  const hasWindowDragRegion = isTauri && platform?.is_desktop === true;
  const launchBarHeight =
    !shouldUseMobileNavigation && isLaunchBar && !isFocusMode ? "3.5rem" : undefined;
  // The iOS app's native tab bar takes the web bar's place. Its height includes the
  // home indicator's.
  const [nativeTabBarHeight, setNativeTabBarHeight] = useState<number | null>(null);
  useEffect(() => {
    if (nativeTabBarHeight === null) return;
    // On the root for the toasts, which are outside the app shell.
    const { style } = document.documentElement;
    style.setProperty("--native-tab-bar-height", `${nativeTabBarHeight}px`);
    return () => {
      style.removeProperty("--native-tab-bar-height");
    };
  }, [nativeTabBarHeight]);
  const isAppShellReady = !!settings?.onboardingCompleted;
  const spendingBackgroundLocation = shouldUseMobileNavigation
    ? undefined
    : getSpendingBackgroundLocation(location);
  const pageScrollKey = getPageScrollKey(spendingBackgroundLocation?.pathname ?? location.pathname);
  // Each tab-bar and menu destination is a tab with its own stack of screens;
  // add-on pages are destinations too, but replace one another as before.
  const tabsKey = [
    ...[...navigation.primary, ...(navigation.secondary ?? [])].map((item) => item.href),
    "/connect",
  ].join("\n");
  const addonsKey = (navigation.addons ?? []).map((item) => item.href).join("\n");
  const stackConfig = useMemo(() => {
    const tabHrefs = tabsKey.split("\n");
    return {
      tabs: stackTabsFor(tabHrefs),
      topLevelPaths: ["/", ...tabHrefs, ...addonsKey.split("\n").filter(Boolean)],
      homeTab: HOME_TAB,
      outsidePrefixes: OUTSIDE_TAB_PREFIXES,
    };
  }, [tabsKey, addonsKey]);

  const areGlobalEventsReady = useGlobalEventListener();
  const { paused: isDeviceSyncPaused, engineStatus: localSyncEngineStatus } =
    useLocalDeviceSyncStatus();
  const isPortfolioSyncEnabled = localSyncEngineStatus?.portfolioSyncEnabled === true;
  useActiveAppSyncTrigger({
    enabled: isTauri && isPortfolioSyncEnabled,
    paused: isDeviceSyncPaused,
    requireWindowFocusForInterval: !isMobile,
  });
  usePostLoginConnectSync({ enabled: areGlobalEventsReady && isAppShellReady });

  if (!settings?.onboardingCompleted && location.pathname !== "/onboarding") {
    return <Navigate to="/onboarding" />;
  }

  return (
    // Catches errors outside a page. Going home reloads at the root, away from a route that keeps failing.
    <ErrorBoundary onGoHome={() => window.location.assign("/")}>
      <ApplicationShell
        className={cn(
          "app-shell h-screen overflow-x-hidden",
          // Keep h-dvh only in browsers (Android Chrome/Edge toolbars); in Tauri
          // iOS 18 WKWebView it reintroduces the bottom viewport gap from #1170.
          !isTauri && "supports-[height:100dvh]:h-dvh",
        )}
        data-mobile-navigation={shouldUseMobileNavigation ? "true" : undefined}
        data-nav-style={shouldUseMobileNavigation && isAndroid ? "material" : undefined}
        style={{
          ...(launchBarHeight ? { ["--mobile-nav-ui-height" as string]: launchBarHeight } : {}),
          ...(titleBarNudge ? { ["--titlebar-nudge" as string]: titleBarNudge } : {}),
          ...(nativeTabBarHeight !== null
            ? { ["--mobile-nav-total-offset" as string]: `${nativeTabBarHeight}px` }
            : {}),
        }}
      >
        {/* Mobile sync loading indicator */}
        {shouldUseMobileNavigation && <MobileLoadingIndicator />}

        <MobileStackBoundary enabled={shouldUseMobileNavigation} config={stackConfig}>
          <div className="scan-hide-target">
            {hasSidebar && <AppSidebar navigation={navigation} />}
          </div>

          <div
            className={cn(
              "relative flex min-h-0 w-full max-w-full flex-1 overflow-x-hidden",
              shouldUseMobileNavigation ? "overscroll-contain" : undefined,
            )}
          >
            <main className="relative flex min-h-0 w-full max-w-full flex-1 flex-col overflow-x-hidden">
              {hasWindowDragRegion && (
                <div
                  data-tauri-drag-region="true"
                  className="draggable pointer-events-auto absolute inset-x-0 top-0 z-50 h-6 cursor-grab opacity-0"
                ></div>
              )}
              {shouldUseMobileNavigation && <MobileSyncAttentionBanner />}
              {shouldUseMobileNavigation ? (
                <MobileNavigationContainer />
              ) : (
                <PageScrollContainer
                  key={pageScrollKey}
                  withMobileNavOffset={shouldUseBottomNavigation}
                >
                  <PageErrorBoundary>
                    <AppScreenRoutes location={spendingBackgroundLocation} />
                    {spendingBackgroundLocation && <SpendingActivityPage />}
                  </PageErrorBoundary>
                </PageScrollContainer>
              )}
            </main>
          </div>

          {shouldUseMobileNavigation && (
            <MobileNavBar
              navigation={navigation}
              onNativeTabBarHeightChange={setNativeTabBarHeight}
            />
          )}
        </MobileStackBoundary>
        {!shouldUseMobileNavigation && isLaunchBar && !isDesktopFocusMode && (
          <FloatingNavigationBar navigation={navigation} />
        )}

        <AppLauncher isPhoneLayout={shouldUseMobileNavigation} />
        <UpdateDialog />
        <BrokerSecurityLaunchPrompt />
      </ApplicationShell>
    </ErrorBoundary>
  );
};

const AppLayout = () => {
  return (
    <PortfolioSyncProvider>
      <NavigationModeProvider>
        <AppLayoutContent />
      </NavigationModeProvider>
    </PortfolioSyncProvider>
  );
};

export { AppLayout };
