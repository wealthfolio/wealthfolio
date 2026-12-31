import { cleanup, render } from "@testing-library/react";
import { useEffect, type ReactNode } from "react";
import { MemoryRouter, Route, Routes } from "react-router-dom";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { AppLayout } from "./app-layout";

interface PlatformState {
  isTauri: boolean;
  info: { is_mobile: boolean; is_desktop: boolean } | null;
}
const state = vi.hoisted((): PlatformState => ({ isTauri: false, info: null }));
// The height the iOS app's native tab bar reports through MobileNavBar, if any.
const nativeTabBar = vi.hoisted(() => ({ height: null as number | null }));

// Mirrors usePlatform's defaults: until the lookup resolves, it reports a desktop.
vi.mock("@/hooks/use-platform", () => ({
  usePlatform: () => ({
    platform: state.info,
    isTauri: state.isTauri,
    isMobile: state.info?.is_mobile ?? false,
    isDesktop: state.info?.is_desktop ?? true,
    isMacOS: false,
  }),
  useIsMobileViewport: () => state.info?.is_mobile ?? false,
}));
vi.mock("@/lib/settings-provider", () => ({
  useSettingsContext: () => ({ settings: { onboardingCompleted: true } }),
}));
vi.mock("@/context/portfolio-sync-context", () => ({
  PortfolioSyncProvider: ({ children }: { children: ReactNode }) => children,
}));
vi.mock("./navigation/navigation-mode-context", () => ({
  NavigationModeProvider: ({ children }: { children: ReactNode }) => children,
  useNavigationMode: () => ({ isLaunchBar: false, isFocusMode: false }),
}));
vi.mock("./navigation/app-navigation", () => ({ useNavigation: () => ({ primary: [] }) }));
vi.mock("@/app-screen-routes", () => ({ AppScreenRoutes: () => null }));
vi.mock("./navigation/app-sidebar", () => ({ AppSidebar: () => null }));
vi.mock("./navigation/floating-navigation-bar", () => ({ FloatingNavigationBar: () => null }));
vi.mock("./navigation/mobile-navbar", () => ({
  MobileNavBar: ({
    onNativeTabBarHeightChange,
  }: {
    onNativeTabBarHeightChange?: (height: number | null) => void;
  }) => {
    useEffect(
      () => onNativeTabBarHeightChange?.(nativeTabBar.height),
      [onNativeTabBarHeightChange],
    );
    return null;
  },
}));
vi.mock("./mobile-navigation-container", () => ({ MobileNavigationContainer: () => null }));
const launcher = vi.hoisted(() => ({ isPhoneLayout: undefined as boolean | undefined }));
vi.mock("@/components/app-launcher", () => ({
  default: ({ isPhoneLayout }: { isPhoneLayout?: boolean }) => {
    launcher.isPhoneLayout = isPhoneLayout;
    return null;
  },
}));
vi.mock("@/components/update-dialog", () => ({ UpdateDialog: () => null }));
vi.mock("@/components/mobile-loading-indicator", () => ({ MobileLoadingIndicator: () => null }));
vi.mock("@/use-global-event-listener", () => ({ default: () => true }));
vi.mock("@/features/devices-sync/hooks/use-active-app-sync-trigger", () => ({
  useActiveAppSyncTrigger: () => undefined,
}));
vi.mock("@/features/devices-sync/hooks", () => ({
  useLocalDeviceSyncStatus: () => ({ paused: false }),
}));
vi.mock("@/features/devices-sync/components", () => ({
  MobileSyncAttentionBanner: () => null,
}));
vi.mock("@/features/wealthfolio-connect/components/broker-security-prompt", () => ({
  BrokerSecurityLaunchPrompt: () => null,
}));
vi.mock("@/features/wealthfolio-connect/hooks", () => ({
  usePostLoginConnectSync: () => undefined,
}));

const renderAppLayout = () =>
  render(
    <MemoryRouter initialEntries={["/dashboard"]}>
      <Routes>
        <Route element={<AppLayout />}>
          <Route path="/dashboard" element={<p>Dashboard</p>} />
        </Route>
      </Routes>
    </MemoryRouter>,
  ).container;

const dragStrip = () => renderAppLayout().querySelector("main > [data-tauri-drag-region]");

const appShell = () => renderAppLayout().querySelector<HTMLElement>(".app-shell");

const desktop = { is_mobile: false, is_desktop: true };
const phone = { is_mobile: true, is_desktop: false };

describe("AppLayout window drag strip", () => {
  beforeEach(() => Object.assign(state, { isTauri: false, info: desktop }));

  it("is not rendered in a browser, where it would cover the top of the page", () => {
    expect(dragStrip()).toBeNull();
  });

  it("is not rendered in the phone app, which has no window to drag", () => {
    Object.assign(state, { isTauri: true, info: phone });
    expect(dragStrip()).toBeNull();
  });

  it("is not rendered before the app knows it runs on a desktop", () => {
    Object.assign(state, { isTauri: true, info: null });
    expect(dragStrip()).toBeNull();
  });

  it("is rendered in the desktop app", () => {
    Object.assign(state, { isTauri: true, info: desktop });
    expect(dragStrip()).toBeInTheDocument();
  });
});

describe("AppLayout viewport height", () => {
  beforeEach(() => Object.assign(state, { isTauri: false, info: phone }));

  it("uses h-dvh in browsers so mobile toolbars do not clip page bottoms", () => {
    const shell = appShell();
    expect(shell).toHaveClass("h-screen", "supports-[height:100dvh]:h-dvh");
  });

  it("stays on h-screen in Tauri mobile builds to avoid the iOS 18 viewport gap", () => {
    Object.assign(state, { isTauri: true, info: phone });
    const shell = appShell();
    expect(shell).toHaveClass("h-screen");
    expect(shell).not.toHaveClass("supports-[height:100dvh]:h-dvh");
  });

  it("stays on h-screen in Tauri before platform lookup resolves", () => {
    Object.assign(state, { isTauri: true, info: null });
    const shell = appShell();
    expect(shell).toHaveClass("h-screen");
    expect(shell).not.toHaveClass("supports-[height:100dvh]:h-dvh");
  });
});

describe("AppLayout phone layout", () => {
  beforeEach(() => {
    Object.assign(state, { isTauri: true, info: phone });
    nativeTabBar.height = null;
  });

  it("is the launcher's too, but not on an iPad", () => {
    appShell();
    expect(launcher.isPhoneLayout).toBe(true);

    const userAgent = vi.spyOn(window.navigator, "userAgent", "get").mockReturnValue("iPad");
    appShell();
    expect(launcher.isPhoneLayout).toBe(false);
    userAgent.mockRestore();
  });

  it("follows the native tab bar's height in the iOS app", () => {
    nativeTabBar.height = 83;
    expect(appShell()?.style.getPropertyValue("--mobile-nav-total-offset")).toBe("83px");
    // For the toasts, which are outside the app shell.
    const root = document.documentElement.style;
    expect(root.getPropertyValue("--native-tab-bar-height")).toBe("83px");
    cleanup();
    expect(root.getPropertyValue("--native-tab-bar-height")).toBe("");
  });

  it("keeps the web bar's clearance without a native bar", () => {
    expect(appShell()?.style.getPropertyValue("--mobile-nav-total-offset")).toBe("");
  });
});
