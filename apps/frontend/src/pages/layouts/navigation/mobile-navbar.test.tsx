import { nativeNavigation } from "@/test/fake-native-navigation";
import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import type { ReactNode } from "react";
import { MemoryRouter, useLocation, useNavigate } from "react-router-dom";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { MobileStackProvider } from "../mobile-stack/mobile-stack-provider";
import { stackTabsFor } from "../mobile-stack/stack-config";
import { topScreen } from "../mobile-stack/stack-model";
import { useRequiredMobileStack } from "../mobile-stack/use-mobile-stack";
import type { NavigationProps } from "./app-navigation";
import { MobileNavBar } from "./mobile-navbar";

const state = vi.hoisted(() => ({
  platform: { isAndroid: false, isIOS: true, isTauri: true },
  profile: null as null | { name: string; avatarId: string },
  triggerHaptic: vi.fn(),
  syncStatus: "idle",
}));

vi.mock("@/adapters", async () => ({
  listenBackButton: () => Promise.resolve(() => Promise.resolve()),
  ...(await import("@/test/fake-native-navigation")).fakeNativeNavigationAdapter,
}));
vi.mock(
  "./native/draw-icon",
  async () => (await import("@/test/fake-native-navigation")).fakeDrawIcon,
);
vi.mock("@/hooks/use-platform", () => ({ usePlatform: () => state.platform }));
vi.mock("@/hooks/use-haptic-feedback", () => ({
  useHapticFeedback: () => ({ triggerHaptic: state.triggerHaptic }),
}));
vi.mock("@/features/profiles/profile-context", () => ({
  useProfile: () => (state.profile ? { profile: state.profile } : null),
}));
vi.mock("@/features/profiles/mobile-profile-menu", () => ({ MobileProfileMenu: () => null }));
vi.mock("@/features/profiles/profile-avatar", () => ({
  ProfileAvatar: ({ id }: { id: string }) => <svg data-icon={id} />,
}));
vi.mock("@/features/wealthfolio-connect/components/sync-status-icon", () => ({
  SyncStatusIcon: () => <svg data-icon="sync" />,
}));
vi.mock("@/features/wealthfolio-connect/hooks", () => ({
  useAggregatedSyncStatus: () => ({ status: state.syncStatus }),
}));
vi.mock("@/components/liquid-glass", () => ({
  LiquidGlass: ({ children }: { children: ReactNode }) => <div>{children}</div>,
}));

const link = (title: string, href: string) => ({
  title,
  href,
  icon: <svg data-icon={href.slice(1)} />,
});
const navigation: NavigationProps = {
  primary: [
    link("Dashboard", "/dashboard"),
    link("Insights", "/insights"),
    link("Holdings", "/holdings"),
    link("Activities", "/activities"),
    link("Goals", "/goals"),
  ],
  secondary: [link("Settings", "/settings")],
  addonMenuItems: [link("Swingfolio", "/addons/swingfolio")],
};
const tabHrefs = ["/dashboard", "/insights", "/holdings", "/activities", "/goals", "/settings"];
const stackConfig = {
  tabs: stackTabsFor([...tabHrefs, "/connect"]),
  topLevelPaths: ["/", ...tabHrefs, "/connect"],
  homeTab: "dashboard",
};

let navigate: ReturnType<typeof useNavigate> = () => undefined;
let pathname = "";
let topScreenId = "";
function RouterProbe() {
  topScreenId = topScreen(useRequiredMobileStack().state)?.id ?? "";
  navigate = useNavigate();
  pathname = useLocation().pathname;
  return null;
}

const onHeightChange = vi.fn();

const bar = (start: string) => (
  <MemoryRouter initialEntries={[start]}>
    <MobileStackProvider config={stackConfig}>
      <RouterProbe />
      <MobileNavBar navigation={navigation} onNativeTabBarHeightChange={onHeightChange} />
    </MobileStackProvider>
  </MemoryRouter>
);
const renderBar = (start = "/dashboard") => render(bar(start));

async function renderNativeBar(start?: string) {
  const view = renderBar(start);
  await waitFor(() => expect(nativeNavigation.bar).not.toBeNull());
  return view;
}

async function openNativeMenu() {
  nativeNavigation.tapTab("#more");
  await waitFor(() => expect(nativeNavigation.sheet).not.toBeNull());
}

beforeEach(() => {
  nativeNavigation.reset();
  state.platform = { isAndroid: false, isIOS: true, isTauri: true };
  state.profile = null;
  state.syncStatus = "idle";
  vi.clearAllMocks();
  vi.spyOn(console, "warn").mockImplementation(() => undefined);
});

describe("MobileNavBar's native bar in the iOS app", () => {
  it("takes the place of the web bar, with its items", async () => {
    await renderNativeBar();

    expect(screen.queryByRole("navigation")).toBeNull();
    expect(nativeNavigation.bar?.tabs).toMatchObject([
      { id: "/dashboard", title: "Dashboard", icon: "icon:dashboard", isAction: false },
      { id: "/insights", title: "Insights", icon: "icon:insights", isAction: false },
      { id: "/holdings", title: "Holdings", icon: "icon:holdings", isAction: false },
      { id: "#search", title: "Search", isAction: true },
      { id: "#more", title: "More options", isAction: true },
    ]);
    expect(nativeNavigation.selectedId).toBe("/dashboard");
    expect(onHeightChange).toHaveBeenLastCalledWith(83);
  });

  it("opens the tapped tab", async () => {
    await renderNativeBar();

    nativeNavigation.tapTab("/holdings");

    await waitFor(() => expect(pathname).toBe("/holdings"));
    await waitFor(() => expect(nativeNavigation.selectedId).toBe("/holdings"));
    expect(state.triggerHaptic).toHaveBeenCalledTimes(1);
  });

  it("selects the route's tab, however it was opened", async () => {
    await renderNativeBar();

    act(() => void navigate("/holdings"));
    await waitFor(() => expect(nativeNavigation.selectedId).toBe("/holdings"));

    // A screen inside Holdings is still Holdings.
    act(() => void navigate("/holdings/AAPL"));
    await waitFor(() => expect(pathname).toBe("/holdings/AAPL"));
    expect(nativeNavigation.selectedId).toBe("/holdings");

    act(() => void navigate("/activities"));
    await waitFor(() => expect(nativeNavigation.selectedId).toBe("#more"));

    act(() => void navigate(-1));
    await waitFor(() => expect(nativeNavigation.selectedId).toBe("/holdings"));
  });

  it("shows again on a screen over one kept with its dialog open", async () => {
    await renderNativeBar("/holdings");
    const overlay = (scope: string) => {
      const element = document.createElement("div");
      element.dataset.portalScope = scope;
      element.innerHTML = '<div data-slot="dialog-overlay" data-open></div>';
      document.body.append(element);
      return element;
    };
    act(() => void navigate("/holdings/AAPL"));
    await waitFor(() => expect(pathname).toBe("/holdings/AAPL"));
    const dialog = overlay(topScreenId);
    await waitFor(() => expect(nativeNavigation.isBarHidden).toBe(true));

    nativeNavigation.tapTab("/dashboard");
    await waitFor(() => expect(pathname).toBe("/dashboard"));
    await waitFor(() => expect(nativeNavigation.isBarHidden).toBe(false));
    dialog.remove();
  });

  it("leaves a working web bar if a popup is wrongly taken for open", async () => {
    await renderNativeBar();
    const leftover = document.createElement("div");
    leftover.dataset.slot = "select-content";
    leftover.dataset.open = "";
    document.body.append(leftover);
    await waitFor(() => expect(nativeNavigation.isBarHidden).toBe(true));

    fireEvent.click(await screen.findByRole("link", { name: "Holdings" }));
    await waitFor(() => expect(pathname).toBe("/holdings"));

    fireEvent.click(screen.getByRole("button", { name: "More options" }));
    await waitFor(() => expect(nativeNavigation.sheet?.title).toBe("More"));
    nativeNavigation.tapRow("/settings");
    await waitFor(() => expect(pathname).toBe("/settings"));
    leftover.remove();
  });

  it("opens search without leaving the page", async () => {
    const onKeyDown = vi.fn();
    document.addEventListener("keydown", onKeyDown);
    await renderNativeBar();

    nativeNavigation.tapTab("#search");

    expect(onKeyDown).toHaveBeenCalledWith(expect.objectContaining({ key: "k", metaKey: true }));
    expect(pathname).toBe("/dashboard");
    document.removeEventListener("keydown", onKeyDown);
  });

  it("leaves its place to the web bar and menu if it can't be set up", async () => {
    nativeNavigation.isBarBroken = true;
    renderBar();

    const bar = await screen.findByRole("navigation", { name: "Primary navigation" });
    expect(bar).toBeInTheDocument();
    await waitFor(() => expect(onHeightChange).toHaveBeenLastCalledWith(null));

    fireEvent.click(screen.getByRole("button", { name: "More options" }));
    expect(await screen.findByRole("dialog", { name: "More" })).toBeInTheDocument();
    expect(nativeNavigation.presentations).toBe(0);
  });
});

describe("MobileNavBar's native menu in the iOS app", () => {
  it("has the web menu's rows, in its sections", async () => {
    state.profile = { name: "Personal", avatarId: "sketch-3" };
    await renderNativeBar("/goals");
    await openNativeMenu();

    const { sheet } = nativeNavigation;
    expect(sheet).toMatchObject({
      title: "More",
      closeLabel: "Close more menu",
      showsChevrons: true,
    });
    expect(sheet?.content.sections).toMatchObject([
      {
        rows: [
          {
            id: "#profile",
            title: "Personal",
            isAvatar: true,
            accessibilityLabel: "Profile menu for Personal",
          },
        ],
      },
      {
        rows: [
          { id: "/activities", title: "Activities", isActive: false },
          { id: "/goals", title: "Goals", isActive: true },
          { id: "/settings", title: "Settings", isActive: false },
          { id: "/connect", title: "Connect", isActive: false },
        ],
      },
      { title: "Add-ons", rows: [{ id: "/addons/swingfolio", title: "Swingfolio" }] },
    ]);
    expect(sheet?.content.icons).toMatchObject({
      "#profile": "avatar:sketch-3",
      "/goals": "icon:goals",
    });
    expect(screen.queryByRole("dialog")).toBeNull();
  });

  it("opens the tapped row's page, and opens again after it", async () => {
    await renderNativeBar();
    await openNativeMenu();

    nativeNavigation.tapRow("/settings");

    await waitFor(() => expect(pathname).toBe("/settings"));
    await waitFor(() => expect(nativeNavigation.selectedId).toBe("#more"));
    await openNativeMenu();
  });

  it("returns to an add-on's first page from one inside it", async () => {
    await renderNativeBar("/addons/swingfolio/trades");
    await openNativeMenu();
    nativeNavigation.tapRow("/addons/swingfolio");
    await waitFor(() => expect(pathname).toBe("/addons/swingfolio"));
  });

  it("marks Connect while syncing needs attention", async () => {
    const connectBadge = () =>
      nativeNavigation.sheet?.content.sections[0].rows.find(({ id }) => id === "/connect")?.badge;
    const view = await renderNativeBar();
    await openNativeMenu();
    expect(connectBadge()).toBeUndefined();

    state.syncStatus = "failed";
    view.rerender(bar("/dashboard"));
    await waitFor(() => expect(connectBadge()).toBe("error"));
  });

  it("opens again after it was dragged down", async () => {
    await renderNativeBar();
    await openNativeMenu();
    nativeNavigation.dismissSheet();
    await openNativeMenu();
    expect(nativeNavigation.presentations).toBe(2);
  });

  it("opens the profile page in the web sheet, whose Back returns to it", async () => {
    state.profile = { name: "Personal", avatarId: "sketch-3" };
    await renderNativeBar();
    await openNativeMenu();

    nativeNavigation.tapRow("#profile");

    const profilePage = await screen.findByRole("dialog", { name: "Your profile" });
    // The page saw no tap, so the sheet has the focus and no button a focus ring.
    await waitFor(() => expect(profilePage).toHaveFocus());
    await waitFor(() => expect(nativeNavigation.isBarHidden).toBe(true));

    fireEvent.click(screen.getByRole("button", { name: "Back" }));
    await waitFor(() => expect(nativeNavigation.presentations).toBe(2));
    await waitFor(() => expect(profilePage).not.toBeInTheDocument());
  });

  it("leaves its place to the web menu if it can't be presented, until the next time", async () => {
    nativeNavigation.isSheetBroken = true;
    await renderNativeBar();

    nativeNavigation.tapTab("#more");
    const menu = await screen.findByRole("dialog", { name: "More" });
    await waitFor(() => expect(nativeNavigation.isBarHidden).toBe(true));
    fireEvent.click(screen.getByRole("button", { name: "Close more menu" }));
    await waitFor(() => expect(menu).not.toBeInTheDocument());
    await waitFor(() => expect(nativeNavigation.isBarHidden).toBe(false));

    nativeNavigation.isSheetBroken = false;
    await openNativeMenu();
  });
});

describe("MobileNavBar outside the iOS app", () => {
  it.each([
    ["on Android", { isAndroid: true, isIOS: false, isTauri: true }],
    ["in a browser on an iPhone", { isAndroid: false, isIOS: true, isTauri: false }],
  ])("keeps the web bar and menu %s", async (_where, platform) => {
    state.platform = platform;
    renderBar();

    expect(screen.getByRole("navigation", { name: "Primary navigation" })).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "More options" }));
    expect(await screen.findByRole("dialog", { name: "More" })).toBeInTheDocument();

    expect(nativeNavigation.bar).toBeNull();
    expect(nativeNavigation.presentations).toBe(0);
    expect(onHeightChange).not.toHaveBeenCalled();
  });
});
