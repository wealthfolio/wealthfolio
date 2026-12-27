import { act, fireEvent, render, screen, waitFor } from "@/test/render";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { Activity } from "react";
import { MemoryRouter } from "react-router-dom";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import ActivityPage from "./activity-page";

const mocks = vi.hoisted(() => ({
  searches: [] as string[],
  assetIds: [] as (string[] | undefined)[],
  getAssets: vi.fn(),
}));

vi.mock("@/adapters", () => ({
  getAccounts: vi.fn().mockResolvedValue([]),
  getAssets: mocks.getAssets,
}));
vi.mock("@/features/spending/hooks/use-spending-settings", () => ({
  useSpendingSettings: () => ({ isEnabled: false, accountIds: [], isLoading: false }),
}));
vi.mock("@/features/spending/components/spending-transactions-tab", () => ({
  SpendingTransactionsTab: () => null,
}));
vi.mock("@/features/spending/components/delete-transactions-dialog", () => ({
  DeleteTransactionsDialog: () => null,
}));
vi.mock("@/features/wealthfolio-connect/components/sync-button", () => ({
  SyncButton: () => null,
}));
vi.mock("@/features/wealthfolio-connect/hooks/use-show-connect-account-link", () => ({
  useShowConnectAccountLink: () => false,
}));
vi.mock("@/hooks/use-portfolios", () => ({ usePortfolios: () => ({ data: [] }) }));
vi.mock("@/hooks/use-platform", () => ({
  usePlatform: () => ({ platform: null, isMobile: false, isTauri: false, loading: false }),
  useIsMobileViewport: () => false,
  useIsCompactTableViewport: () => false,
}));
vi.mock("@/pages/asset/alternative-assets", () => ({ AlternativeAssetQuickAddModal: () => null }));
vi.mock("./components/activity-data-grid/activity-data-grid", () => ({
  ActivityDataGrid: () => null,
}));
vi.mock("./components/activity-delete-modal", () => ({ ActivityDeleteModal: () => null }));
vi.mock("./components/activity-form", () => ({ ActivityForm: () => null }));
vi.mock("./components/activity-mobile-controls", () => ({ ActivityMobileControls: () => null }));
vi.mock("./components/activity-pagination", () => ({ ActivityPagination: () => null }));
vi.mock("./components/activity-table/activity-table", () => ({ default: () => null }));
vi.mock("./components/activity-table/activity-table-mobile", () => ({ default: () => null }));
vi.mock("./components/needs-review-banner", () => ({ NeedsReviewBanner: () => null }));
vi.mock("./components/forms/bulk-holdings-modal", () => ({ BulkHoldingsModal: () => null }));
vi.mock("./components/mobile-forms/mobile-activity-form", () => ({
  MobileActivityForm: () => null,
}));
vi.mock("./components/transfer-match-dialog", () => ({ TransferMatchDialog: () => null }));
vi.mock("./hooks/use-activity-action-dialogs", () => ({
  useActivityActionDialogs: () => ({ formOpen: false, deleteDialogOpen: false }),
}));
vi.mock("./hooks/use-activity-selection", () => ({
  useActivitySelection: () => ({ active: false, selected: [], toReview: [] }),
}));
// The list's search, as the query it is asked for.
vi.mock("./hooks/use-activity-search", () => ({
  useActivitySearch: ({
    searchQuery,
    filters,
  }: {
    searchQuery: string;
    filters: { assetIds?: string[] };
  }) => {
    mocks.searches.push(searchQuery);
    mocks.assetIds.push(filters.assetIds);
    return { data: [], isFetching: false, isLoading: false, totalRowCount: 0 };
  },
}));
// The filter bar, reduced to its search box, Symbol filter and reset.
vi.mock("./components/activity-view-controls", () => ({
  ActivityViewControls: ({
    searchQuery,
    onSearchQueryChange,
    onAssetIdsChange,
    onResetFilters,
  }: {
    searchQuery: string;
    onSearchQueryChange: (value: string) => void;
    onAssetIdsChange: (assetIds: string[]) => void;
    onResetFilters: () => void;
  }) => (
    <>
      <input
        aria-label="Search activities"
        value={searchQuery}
        onChange={(event) => onSearchQueryChange(event.target.value)}
      />
      <button onClick={() => onAssetIdsChange(["id-apple"])}>Pick Apple</button>
      <button onClick={onResetFilters}>Reset</button>
    </>
  ),
}));

const ASSETS_KEY = "activity-filter-assets";

function renderPage(url = "/activities") {
  return render(
    <QueryClientProvider client={new QueryClient()}>
      <MemoryRouter initialEntries={[url]}>
        <ActivityPage />
      </MemoryRouter>
    </QueryClientProvider>,
  );
}

beforeEach(() => {
  mocks.getAssets.mockResolvedValue([
    { id: "id-apple", kind: "INVESTMENT", displayCode: "AAPL", quoteCcy: "USD" },
  ]);
});

afterEach(() => {
  vi.useRealTimers();
  localStorage.clear();
  mocks.searches = [];
  mocks.assetIds = [];
});

it("searches for what was typed just before its phone screen was hidden", () => {
  // A phone screen kept under another one is a hidden <Activity>: its effects
  // clean up while it is out of sight.
  vi.useFakeTimers();
  const client = new QueryClient();
  const page = (hidden: boolean) => (
    <QueryClientProvider client={client}>
      <MemoryRouter>
        <Activity mode={hidden ? "hidden" : "visible"}>
          <ActivityPage />
        </Activity>
      </MemoryRouter>
    </QueryClientProvider>
  );
  const { rerender } = render(page(false));
  fireEvent.change(screen.getByLabelText("Search activities"), { target: { value: "AAPL" } });

  rerender(page(true));
  act(() => vi.advanceTimersByTime(1000));
  rerender(page(false));

  expect(screen.getByLabelText("Search activities")).toHaveValue("AAPL");
  expect(mocks.searches.at(-1)).toBe("AAPL");
});

it("filters by the chosen symbol, keeps it for the next visit, and resets it", async () => {
  const { unmount } = renderPage();
  fireEvent.click(screen.getByText("Pick Apple"));
  await waitFor(() => expect(mocks.assetIds.at(-1)).toEqual(["id-apple"]));
  unmount();

  renderPage();
  await waitFor(() => expect(mocks.assetIds.at(-1)).toEqual(["id-apple"]));

  fireEvent.click(screen.getByText("Reset"));
  await waitFor(() => expect(mocks.assetIds.at(-1)).toEqual([]));
  expect(JSON.parse(localStorage.getItem(ASSETS_KEY) ?? "null")).toEqual([]);
});

it("stops filtering by a saved symbol whose asset is gone", async () => {
  localStorage.setItem(ASSETS_KEY, JSON.stringify(["id-gone", "id-apple"]));
  renderPage();
  await waitFor(() => expect(mocks.assetIds.at(-1)).toEqual(["id-apple"]));
});

it("keeps the saved symbols when the assets cannot be loaded", async () => {
  mocks.getAssets.mockRejectedValue(new Error("offline"));
  localStorage.setItem(ASSETS_KEY, JSON.stringify(["id-apple"]));
  renderPage();
  await waitFor(() => expect(mocks.getAssets).toHaveBeenCalled());
  expect(mocks.assetIds.at(-1)).toEqual(["id-apple"]);
});

it("ignores the saved symbols while a link sets the filters", async () => {
  localStorage.setItem(ASSETS_KEY, JSON.stringify(["id-apple"]));
  renderPage("/activities?types=BUY");
  await waitFor(() => expect(mocks.getAssets).toHaveBeenCalled());
  expect(mocks.assetIds.every((ids) => ids?.length === 0)).toBe(true);
});
