import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { fireEvent, render, screen, within } from "@testing-library/react";
import type { AddonUpdateCheckResult } from "@wealthfolio/addon-sdk";
import { beforeEach, expect, it, vi } from "vitest";
import AddonSettingsPage from "./addon-settings";

vi.mock("@/addons/addons-runtime-context", () => ({
  getDynamicNavItems: () => [],
  subscribeToNavigationUpdates: () => () => {},
}));
vi.mock("@/pages/layouts/navigation/addon-navigation-pins", () => ({
  useAddonNavigationPins: () => ({ isAddonPinned: () => false, setAddonPinned: vi.fn() }),
}));
vi.mock("@/pages/layouts/mobile-stack/use-mobile-stack", () => ({
  useBackNavigation: () => vi.fn(),
}));
vi.mock("./components/addon-permission-dialog", () => ({ PermissionDialog: () => null }));
vi.mock("./components/addon-store-browser", () => ({ AddonStoreBrowser: () => null }));
vi.mock("./components/rating-dialog", () => ({ RatingDialog: () => null }));
vi.mock("@/addons/addons-core", () => ({ reloadAllAddons: vi.fn() }));

const mocks = vi.hoisted(() => ({
  checkAllAddonUpdates: vi.fn(),
  openUrlInBrowser: vi.fn(),
}));

vi.mock("@/adapters", () => ({
  isTauri: false,
  logger: { error: vi.fn() },
  getInstalledAddons: () =>
    Promise.resolve(
      ["community", "official"].map((id) => ({
        metadata: { id, name: id, version: "1.0.0", enabled: true },
        filePath: `/addons/${id}`,
        isZipAddon: true,
      })),
    ),
  checkAllAddonUpdates: mocks.checkAllAddonUpdates,
  openUrlInBrowser: mocks.openUrlInBrowser,
}));

const RELEASE_URL = "https://github.com/someone/community/releases/tag/v1.2.0";

// The host sends null for what the website left out.
const results = [
  {
    addonId: "community",
    updateInfo: {
      currentVersion: "1.0.0",
      latestVersion: "1.2.0",
      updateAvailable: true,
      downloadUrl: null,
      releaseUrl: RELEASE_URL,
      minWealthfolioVersion: "3.13.0",
    },
    rating: { average: 4.25, count: 12 },
  },
  {
    addonId: "official",
    updateInfo: {
      currentVersion: "1.0.0",
      latestVersion: "2.0.0",
      updateAvailable: true,
      downloadUrl: "https://addons.wealthfolio.app/official.zip",
      releaseNotes: "Fixes",
      minWealthfolioVersion: "3.6.0",
      releaseUrl: null,
    },
    rating: null,
  },
] as unknown as AddonUpdateCheckResult[];

async function renderTiles() {
  render(
    <QueryClientProvider client={new QueryClient()}>
      <AddonSettingsPage />
    </QueryClientProvider>,
  );
  await screen.findByText("Version 1.2.0 is available");
  const tile = (name: string) =>
    within(screen.getByRole("heading", { name }).closest<HTMLElement>('[class*="sm:p-6"]')!);
  return { community: tile("community"), official: tile("official") };
}

beforeEach(() => {
  vi.clearAllMocks();
  mocks.checkAllAddonUpdates.mockResolvedValue(results);
});

it("links a community update to its release instead of offering to install it", async () => {
  const { community, official } = await renderTiles();

  fireEvent.click(community.getByRole("link", { name: "Get it on GitHub" }));
  expect(mocks.openUrlInBrowser).toHaveBeenCalledExactlyOnceWith(RELEASE_URL);
  const openPicker = vi.spyOn(HTMLInputElement.prototype, "click").mockImplementation(() => {});
  fireEvent.click(community.getByRole("button", { name: "Install zip" }));
  await vi.waitFor(() => expect(openPicker).toHaveBeenCalledOnce());
  expect(community.getByRole("note")).toHaveTextContent(
    "Only install add-ons you trust.This one is made and supported by its creator, not reviewed by Wealthfolio.",
  );
  expect(community.queryByRole("button", { name: "Update" })).toBeNull();

  expect(official.getByRole("button", { name: "Update" })).toBeEnabled();
  expect(official.getByRole("link", { name: "Release notes" })).toBeInTheDocument();
  expect(official.queryByRole("link", { name: "Get it on GitHub" })).toBeNull();
  expect(official.queryByRole("button", { name: "Install zip" })).toBeNull();
  expect(official.queryByRole("note")).toBeNull();
  // Only official add-ons can require a newer app than this one.
  expect(screen.getByText(/^Requires Wealthfolio/)).toHaveTextContent("3.6.0");
  expect(screen.getByText("2 updates available")).toBeInTheDocument();
});

it("shows a rating only when there is one", async () => {
  const { community, official } = await renderTiles();

  expect(community.getByText(/out of 5 stars/)).toHaveTextContent("4.3 out of 5 stars");
  expect(community.getByText("(12)")).toBeInTheDocument();
  expect(official.queryByText(/out of 5 stars/)).toBeNull();
});
