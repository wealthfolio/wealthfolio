import { nativeNavigation } from "@/test/fake-native-navigation";
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { MemoryRouter, useLocation } from "react-router-dom";
import { afterAll, beforeAll, beforeEach, describe, expect, it, vi } from "vitest";
import { AppLauncher } from "./app-launcher";

const state = vi.hoisted(() => ({
  platform: { isIOS: true, isTauri: true },
  isMobileViewport: true,
  isHoldingsLoading: false,
  holdingsOptions: [] as ({ enabled?: boolean } | undefined)[],
  updatePortfolio: vi.fn(),
}));

vi.mock("@/adapters", async () => {
  return (await import("@/test/fake-native-navigation")).fakeNativeNavigationAdapter;
});
vi.mock(
  "@/pages/layouts/navigation/native/draw-icon",
  async () => (await import("@/test/fake-native-navigation")).fakeDrawIcon,
);
vi.mock("@/hooks/use-platform", () => ({
  usePlatform: () => state.platform,
  useIsMobileViewport: () => state.isMobileViewport,
}));
vi.mock("@/features/spending/hooks/use-spending-settings", () => ({
  useSpendingSettings: () => ({ isEnabled: false }),
}));
vi.mock("@/hooks/use-accounts", () => ({
  useAccounts: () => ({
    accounts: [{ id: "acc-1", name: "Brokerage", accountType: "SECURITIES" }],
    isLoading: false,
  }),
}));
vi.mock("@/hooks/use-holdings", () => ({
  useEveryAccountHoldings: (options?: { enabled?: boolean }) => {
    state.holdingsOptions.push(options);
    return {
      holdings: [
        {
          id: "h-1",
          holdingType: "SECURITY",
          instrument: { id: "AAPL", symbol: "AAPL", name: "Apple" },
        },
      ],
      isLoading: state.isHoldingsLoading,
    };
  },
}));
vi.mock("@/hooks/use-balance-privacy", () => ({
  useBalancePrivacy: () => ({ isBalanceHidden: false, toggleBalanceVisibility: vi.fn() }),
}));
vi.mock("@/lib/settings-provider", () => ({
  useSettingsContext: () => ({ updateSettings: vi.fn() }),
}));
vi.mock("@/hooks/use-calculate-portfolio", () => ({
  useUpdatePortfolioMutation: () => ({ mutate: state.updatePortfolio, isPending: false }),
  useRecalculatePortfolioMutation: () => ({ mutate: vi.fn(), isPending: false }),
}));
vi.mock("@/pages/layouts/navigation/app-navigation", () => ({
  useNavigation: () => ({
    primary: [{ title: "Dashboard", href: "/dashboard", icon: <svg data-icon="dashboard" /> }],
  }),
}));
vi.mock("@/pages/layouts/navigation/navigation-mode-context", () => ({
  useNavigationMode: () => ({
    isLaunchBar: false,
    setMode: vi.fn(),
    isFocusMode: false,
    toggleFocusMode: vi.fn(),
  }),
}));

let pathname = "";
function RouterProbe() {
  pathname = useLocation().pathname;
  return null;
}

function renderLauncher({ isPhoneLayout = true } = {}) {
  render(
    <MemoryRouter initialEntries={["/dashboard"]}>
      <RouterProbe />
      <AppLauncher isPhoneLayout={isPhoneLayout} />
    </MemoryRouter>,
  );
}

const pressShortcut = () => fireEvent.keyDown(document, { key: "k", metaKey: true });

async function openNativeLauncher() {
  pressShortcut();
  await waitFor(() => expect(nativeNavigation.sheet).not.toBeNull());
}

const section = (title: string) =>
  nativeNavigation.sheet?.content.sections.find((candidate) => candidate.title === title);

// The web launcher's command list measures and scrolls itself; jsdom has no layout.
beforeAll(() => {
  vi.stubGlobal(
    "ResizeObserver",
    class {
      observe = () => undefined;
      unobserve = () => undefined;
      disconnect = () => undefined;
    },
  );
  Element.prototype.scrollIntoView ??= () => undefined;
});
afterAll(() => vi.unstubAllGlobals());

beforeEach(() => {
  nativeNavigation.reset();
  state.platform = { isIOS: true, isTauri: true };
  state.isMobileViewport = true;
  state.isHoldingsLoading = false;
  state.holdingsOptions = [];
  localStorage.clear();
  vi.clearAllMocks();
  vi.spyOn(console, "warn").mockImplementation(() => undefined);
});

describe("AppLauncher in the iOS app", () => {
  it("is a native sheet with search and the web launcher's groups", async () => {
    renderLauncher();
    await openNativeLauncher();

    expect(nativeNavigation.sheet).toMatchObject({
      title: "Quick launch",
      closeLabel: "Close",
      showsChevrons: false,
      search: {
        placeholder: "Search actions, holdings, or accounts...",
        emptyText: "No matches found.",
      },
    });
    expect(section("Holdings")?.rows).toMatchObject([
      { id: "holding:AAPL", title: "AAPL", subtitle: "Apple", iconKey: "holding" },
    ]);
    expect(section("Accounts")?.rows).toMatchObject([{ id: "account:acc-1", title: "Brokerage" }]);
    expect(nativeNavigation.rowIds()).toContain("action:/dashboard");
    expect(nativeNavigation.sheet?.content.icons["action:/dashboard"]).toBe("icon:dashboard");
    expect(screen.queryByRole("dialog")).toBeNull();
  });

  it("shows the matches for the search, and everything the next time", async () => {
    renderLauncher();
    await openNativeLauncher();

    nativeNavigation.search("appl");
    await waitFor(() => expect(nativeNavigation.rowIds()).toEqual(["holding:AAPL"]));

    nativeNavigation.dismissSheet();
    await openNativeLauncher();
    expect(nativeNavigation.rowIds()).toContain("account:acc-1");
  });

  it("runs the tapped action", async () => {
    renderLauncher();
    await openNativeLauncher();
    nativeNavigation.tapRow("action:#update-portfolio");
    expect(state.updatePortfolio).toHaveBeenCalledTimes(1);
  });

  it("opens the tapped holding, and lists it as recent", async () => {
    renderLauncher();
    await openNativeLauncher();
    nativeNavigation.tapRow("holding:AAPL");
    await waitFor(() => expect(pathname).toBe("/holdings/AAPL"));

    await openNativeLauncher();
    expect(section("Recent")?.rows).toMatchObject([
      { id: "recent:holding:AAPL", title: "AAPL - Apple" },
    ]);
  });

  it("opens on a double tap too", async () => {
    renderLauncher();
    pressShortcut();
    await openNativeLauncher();
    expect(nativeNavigation.presentations).toBe(1);
  });

  it("stays native on a landscape phone, wider than the phone breakpoint", async () => {
    state.isMobileViewport = false;
    renderLauncher();
    await openNativeLauncher();
    expect(screen.queryByRole("dialog")).toBeNull();
    // They change the sidebar and the floating bar, which a phone has at no width.
    expect(nativeNavigation.rowIds()).not.toContain("action:#toggle-focus-mode");
    expect(nativeNavigation.rowIds()).not.toContain("action:#use-launchbar-navigation");
  });

  it("keeps the search when the native sheet fails halfway", async () => {
    renderLauncher();
    await openNativeLauncher();
    nativeNavigation.isUpdateBroken = true;
    nativeNavigation.search("appl");
    expect(await screen.findByRole("dialog", { name: "Quick launch" })).toBeInTheDocument();
    expect(screen.getByRole("combobox")).toHaveValue("appl");

    // The native sheet's search field is empty the next time, and so is the search.
    fireEvent.click(screen.getByRole("button", { name: "Close" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    nativeNavigation.isUpdateBroken = false;
    nativeNavigation.sheet = null;
    await openNativeLauncher();
    expect(nativeNavigation.rowIds()).toContain("account:acc-1");
  });

  it("says that the holdings are loading", async () => {
    state.isHoldingsLoading = true;
    renderLauncher();
    await openNativeLauncher();
    expect(section("Holdings")?.rows).toMatchObject([{ isDisabled: true }]);
  });

  it("is the web sheet if the native one can't be presented, until the next time", async () => {
    nativeNavigation.isSheetBroken = true;
    renderLauncher();

    pressShortcut();
    const sheet = await screen.findByRole("dialog", { name: "Quick launch" });
    fireEvent.click(screen.getByRole("button", { name: "Close" }));
    await waitFor(() => expect(sheet).not.toBeInTheDocument());

    nativeNavigation.isSheetBroken = false;
    await openNativeLauncher();
  });
});

describe("AppLauncher outside the iOS app", () => {
  it.each([
    ["on Android", { isIOS: false, isTauri: true }],
    ["in a browser on an iPhone", { isIOS: true, isTauri: false }],
  ])("keeps the web sheet %s", async (_where, platform) => {
    state.platform = platform;
    renderLauncher();
    pressShortcut();
    expect(await screen.findByRole("dialog", { name: "Quick launch" })).toBeInTheDocument();
    expect(nativeNavigation.presentations).toBe(0);
  });

  it("keeps the web sheet in a narrow iPad window, which has no phone layout", async () => {
    renderLauncher({ isPhoneLayout: false });
    pressShortcut();
    expect(await screen.findByRole("dialog", { name: "Quick launch" })).toBeInTheDocument();
    expect(nativeNavigation.presentations).toBe(0);
  });

  it("defers loading holdings until the launcher opens", async () => {
    renderLauncher({ isPhoneLayout: false });
    expect(state.holdingsOptions).toEqual([{ enabled: false }]);

    pressShortcut();
    expect(await screen.findByRole("dialog", { name: "Quick launch" })).toBeInTheDocument();
    expect(state.holdingsOptions.at(-1)).toEqual({ enabled: true });
  });
});

it("offers the navigation style and focus mode on a desktop, not on an Android tablet", async () => {
  state.platform = { isIOS: false, isTauri: true };
  state.isMobileViewport = false;
  renderLauncher({ isPhoneLayout: false });
  pressShortcut();
  expect(await screen.findByText("Toggle Focus Mode")).toBeInTheDocument();
  expect(screen.getByText("Switch to Floating Navigation")).toBeInTheDocument();
  cleanup();

  renderLauncher({ isPhoneLayout: true });
  pressShortcut();
  expect(await screen.findByText("Dashboard")).toBeInTheDocument();
  expect(screen.queryByText("Toggle Focus Mode")).not.toBeInTheDocument();
  expect(screen.queryByText("Switch to Floating Navigation")).not.toBeInTheDocument();
});
