import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, renderHook, waitFor } from "@testing-library/react";
import type { ReactNode } from "react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { BackendError } from "@/lib/backend-error";
import { useCalculatePerformanceHistory } from "@/pages/performance/hooks/use-performance-data";
import { usePerformanceSummary } from "@/pages/performance/hooks/use-performance-summary";
import { QueryKeys } from "@/lib/query-keys";
import useGlobalEventListener from "./use-global-event-listener";

const mocks = vi.hoisted(() => ({
  calculatePerformanceHistory: vi.fn(),
  calculatePerformanceSummary: vi.fn(),
  updatePortfolio: vi.fn(),
  updatePortfolioOnLoad: vi.fn(),
  waitForEventStream: vi.fn(async () => {}),
  getAccounts: vi.fn(async (): Promise<unknown[]> => []),
  error: vi.fn(),
  toast: {
    loading: vi.fn(),
    dismiss: vi.fn(),
    success: vi.fn(),
    error: vi.fn(),
    info: vi.fn(),
    custom: vi.fn(),
  },
  navigate: vi.fn(),
  pathname: "/dashboard",
  listeners: new Map<string, (event: { payload: unknown }) => void>(),
}));

vi.mock("@/adapters", () => {
  const listener = (name: string) =>
    vi.fn(async (callback: (event: { payload: unknown }) => void) => {
      mocks.listeners.set(name, callback);
      return vi.fn();
    });
  return {
    calculatePerformanceHistory: mocks.calculatePerformanceHistory,
    calculatePerformanceSummary: mocks.calculatePerformanceSummary,
    isTauri: false,
    updatePortfolio: mocks.updatePortfolio,
    updatePortfolioOnLoad: mocks.updatePortfolioOnLoad,
    waitForEventStream: mocks.waitForEventStream,
    getAccounts: mocks.getAccounts,
    logger: { error: mocks.error },
    ...Object.fromEntries(
      [
        "listenAssetClassificationsChanged",
        "listenBrokerSyncStart",
        "listenBrokerSyncComplete",
        "listenBrokerSyncError",
        "listenDatabaseRestored",
        "listenMarketSyncComplete",
        "listenMarketSyncError",
        "listenMarketSyncStart",
        "listenPortfolioUpdateComplete",
        "listenGoalSummariesUpdated",
        "listenPortfolioUpdateError",
        "listenPortfolioUpdateStart",
      ].map((name) => [name, listener(name)]),
    ),
  };
});
vi.mock("@/context/portfolio-sync-context", () => ({ usePortfolioSyncOptional: () => null }));
vi.mock("@/hooks/use-platform", () => ({ useIsMobileViewport: () => false }));
vi.mock("@/lib/entity-image-registry", () => ({ entityImageRegistry: { reset: vi.fn() } }));
vi.mock("react-router-dom", () => ({
  useNavigate: () => mocks.navigate,
  useLocation: () => ({ pathname: mocks.pathname }),
}));
vi.mock("@/features/wealthfolio-connect/components/new-accounts-toast", () => ({
  NewAccountsToast: () => null,
}));
vi.mock("react-i18next", () => ({ useTranslation: () => ({ t: (key: string) => key }) }));
vi.mock("sonner", () => ({ toast: mocks.toast }));

function fire(name: string, payload: unknown = {}) {
  act(() => mocks.listeners.get(name)?.({ payload }));
}

const dayAdvance = {
  holdings: [],
  incompleteAccounts: [{ accountId: "due", status: "pending", reasonCode: "DAY_ADVANCE_PENDING" }],
};

async function setup() {
  // The app's own cache time, so a read that should reach the backend can't be
  // answered from an earlier one.
  const client = new QueryClient({
    defaultOptions: { queries: { retry: false, staleTime: 5 * 60 * 1000 } },
  });
  const hook = renderHook(() => useGlobalEventListener(), {
    wrapper: ({ children }: { children: ReactNode }) => (
      <QueryClientProvider client={client}>{children}</QueryClientProvider>
    ),
  });
  await waitFor(() => expect(hook.result.current).toBe(true));
  await waitFor(() => expect(mocks.updatePortfolioOnLoad).toHaveBeenCalledTimes(1));
  expect(mocks.updatePortfolio).not.toHaveBeenCalled();
  fire("listenPortfolioUpdateComplete");
  return { client, ...hook };
}

describe("day-advance recovery through the existing portfolio job", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    mocks.listeners.clear();
    mocks.updatePortfolio.mockResolvedValue(undefined);
    mocks.updatePortfolioOnLoad.mockResolvedValue(undefined);
  });

  it("refreshes uncached account reads when completion beats the pending responses", async () => {
    const { client } = await setup();
    let rejectFirst!: (error: Error) => void;
    const first = new Promise<never>((_, reject) => {
      rejectFirst = reject;
    });
    const fresh = { scope: { id: "acc-1", currency: "EUR" } };
    mocks.calculatePerformanceHistory.mockReturnValueOnce(first).mockResolvedValue(fresh);
    mocks.calculatePerformanceSummary.mockReturnValueOnce(first).mockResolvedValue(fresh);
    const { result } = renderHook(
      () => ({
        history: useCalculatePerformanceHistory({
          selectedItems: [{ id: "acc-1", type: "account", name: "Brokerage" }],
          dateRange: { from: new Date(2026, 2, 1), to: new Date(2026, 2, 10) },
          reportingCurrency: "account",
        }),
        summary: usePerformanceSummary({ itemId: "acc-1", reportingCurrency: "account" }),
      }),
      {
        wrapper: ({ children }) => (
          <QueryClientProvider client={client}>{children}</QueryClientProvider>
        ),
      },
    );
    expect(mocks.calculatePerformanceHistory).toHaveBeenCalledTimes(1);
    expect(mocks.calculatePerformanceSummary).toHaveBeenCalledTimes(1);
    fire("listenPortfolioUpdateComplete");
    rejectFirst(new BackendError("ACCOUNT_PERFORMANCE_PENDING"));
    await waitFor(() => {
      expect(result.current.history.queries[0].data).toEqual(fresh);
      expect(result.current.summary.data).toEqual(fresh);
    });
  });

  it("requests one update across holdings and asset reads, then can advance another day", async () => {
    const { client } = await setup();
    act(() => {
      client.setQueryData([QueryKeys.HOLDINGS, "all"], dayAdvance);
      client.setQueryData([QueryKeys.ASSET_HOLDINGS, "asset"], dayAdvance);
    });
    expect(mocks.updatePortfolio).toHaveBeenCalledTimes(1);
    fire("listenPortfolioUpdateStart");
    act(() => client.setQueryData([QueryKeys.HOLDINGS, "account"], dayAdvance));
    expect(mocks.updatePortfolio).toHaveBeenCalledTimes(1);
    fire("listenPortfolioUpdateComplete");
    act(() =>
      client.setQueryData([QueryKeys.HOLDINGS, "all"], { holdings: [], incompleteAccounts: [] }),
    );
    expect(mocks.updatePortfolio).toHaveBeenCalledTimes(1);
    act(() => client.setQueryData([QueryKeys.HOLDINGS, "all"], dayAdvance));
    expect(mocks.updatePortfolio).toHaveBeenCalledTimes(2);
  });

  it("requests an update when realized sales wait on a day advance", async () => {
    const { client } = await setup();
    act(() =>
      client.setQueryData([QueryKeys.REALIZED_SALES, { type: "all" }], {
        currency: "USD",
        sales: [],
        holdingsAccountCount: 0,
        incompleteAccounts: dayAdvance.incompleteAccounts,
      }),
    );
    expect(mocks.updatePortfolio).toHaveBeenCalledTimes(1);
  });

  it("leaves unchanged, ordinary pending, unavailable, and unrelated reads alone", async () => {
    const { client } = await setup();
    act(() => {
      client.setQueryData([QueryKeys.HOLDINGS, "complete"], {
        holdings: [],
        incompleteAccounts: [],
      });
      for (const status of ["pending", "unavailable"]) {
        client.setQueryData([QueryKeys.HOLDINGS, status], {
          holdings: [],
          incompleteAccounts: [{ accountId: "other", status, reasonCode: "PROJECTION_PENDING" }],
        });
      }
      client.setQueryData(["unrelated"], dayAdvance);
    });
    expect(mocks.updatePortfolio).not.toHaveBeenCalled();
  });

  it("lets an existing job finish before requesting any still-due work", async () => {
    const { client } = await setup();
    fire("listenPortfolioUpdateStart");
    act(() => client.setQueryData([QueryKeys.HOLDINGS, "all"], dayAdvance));
    expect(mocks.updatePortfolio).not.toHaveBeenCalled();
    fire("listenPortfolioUpdateComplete");
    act(() => client.setQueryData([QueryKeys.HOLDINGS, "all"], dayAdvance));
    expect(mocks.updatePortfolio).toHaveBeenCalledTimes(1);
  });

  it("does not loop on a rejected job request and removes the query subscription on unmount", async () => {
    const { client, unmount } = await setup();
    mocks.updatePortfolio.mockRejectedValue(new Error("request failed"));
    act(() => client.setQueryData([QueryKeys.HOLDINGS, "all"], dayAdvance));
    await waitFor(() => expect(mocks.error).toHaveBeenCalled());
    act(() => client.setQueryData([QueryKeys.ASSET_HOLDINGS, "asset"], dayAdvance));
    expect(mocks.updatePortfolio).toHaveBeenCalledTimes(1);
    unmount();
    act(() => client.setQueryData([QueryKeys.HOLDINGS, "after-unmount"], dayAdvance));
    expect(mocks.updatePortfolio).toHaveBeenCalledTimes(1);
  });
});

describe("refetching after a portfolio update", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    mocks.listeners.clear();
    mocks.updatePortfolio.mockResolvedValue(undefined);
    mocks.updatePortfolioOnLoad.mockResolvedValue(undefined);
  });

  async function openPage() {
    const client = new QueryClient();
    const invalidate = vi.spyOn(client, "invalidateQueries");
    const hook = renderHook(() => useGlobalEventListener(), {
      wrapper: ({ children }: { children: ReactNode }) => (
        <QueryClientProvider client={client}>{children}</QueryClientProvider>
      ),
    });
    await waitFor(() => expect(hook.result.current).toBe(true));
    return invalidate;
  }
  const sincePageOpened = () => Date.now() - performance.timeOrigin;

  it("keeps what the page read when nothing changed since it opened", async () => {
    const invalidate = await openPage();
    fire("listenPortfolioUpdateComplete", { unchangedForMs: sincePageOpened() + 60_000 });
    expect(invalidate).not.toHaveBeenCalled();
    expect(mocks.toast.dismiss).toHaveBeenCalledWith("portfolio-update-start");
  });

  it("refetches a change it was not told about, once", async () => {
    const invalidate = await openPage();
    // A job ended after the first reads began and before the page was listening.
    fire("listenPortfolioUpdateComplete", { unchangedForMs: 0 });
    expect(invalidate).toHaveBeenCalledTimes(1);
    fire("listenPortfolioUpdateComplete", { unchangedForMs: 60_000 });
    expect(invalidate).toHaveBeenCalledTimes(1);
  });

  it("refetches once when its request waited for a running job", async () => {
    const invalidate = await openPage();
    // The running job ends, then the request that waited for it finds nothing to do.
    fire("listenPortfolioUpdateComplete", null);
    fire("listenPortfolioUpdateComplete", { unchangedForMs: 0 });
    expect(invalidate).toHaveBeenCalledTimes(1);
    // The next job is news again.
    fire("listenPortfolioUpdateComplete", null);
    expect(invalidate).toHaveBeenCalledTimes(2);
  });

  it("refetches a change it may have missed while the event stream was down", async () => {
    const invalidate = await openPage();
    fire("listenPortfolioUpdateComplete", null);
    window.dispatchEvent(new Event("wealthfolio:event-stream-error"));
    fire("listenPortfolioUpdateComplete", { unchangedForMs: 0 });
    expect(invalidate).toHaveBeenCalledTimes(2);
  });

  it("refetches once after returning to the page, even if no job had anything to do", async () => {
    const invalidate = await openPage();
    const visibility = vi.spyOn(document, "visibilityState", "get");
    const clock = vi.spyOn(Date, "now");
    const start = performance.timeOrigin + 60_000;
    const showAfter = (minutes: number) => {
      clock.mockReturnValue(start);
      visibility.mockReturnValue("hidden");
      document.dispatchEvent(new Event("visibilitychange"));
      clock.mockReturnValue(start + minutes * 60_000);
      visibility.mockReturnValue("visible");
      document.dispatchEvent(new Event("visibilitychange"));
    };
    const unchanged = { unchangedForMs: 60 * 60_000 };
    try {
      showAfter(1);
      expect(mocks.updatePortfolioOnLoad).toHaveBeenCalledTimes(1);
      fire("listenPortfolioUpdateComplete", unchanged);
      expect(invalidate).not.toHaveBeenCalled();

      showAfter(6);
      await waitFor(() => expect(mocks.updatePortfolioOnLoad).toHaveBeenCalledTimes(2));
      fire("listenPortfolioUpdateComplete", unchanged);
      fire("listenPortfolioUpdateComplete", unchanged);
      expect(invalidate).toHaveBeenCalledTimes(1);
    } finally {
      visibility.mockRestore();
      clock.mockRestore();
    }
  });

  it.each([true, false])(
    "asks for the update once the event stream is open, if still mounted (%s)",
    async (mounted) => {
      let open!: () => void;
      mocks.waitForEventStream.mockReturnValueOnce(
        new Promise<void>((resolve) => (open = resolve)),
      );
      const { result, unmount } = renderHook(() => useGlobalEventListener(), {
        wrapper: ({ children }: { children: ReactNode }) => (
          <QueryClientProvider client={new QueryClient()}>{children}</QueryClientProvider>
        ),
      });
      await waitFor(() => expect(result.current).toBe(true));
      expect(mocks.updatePortfolioOnLoad).not.toHaveBeenCalled();
      if (!mounted) unmount();
      await act(async () => open());
      expect(mocks.updatePortfolioOnLoad).toHaveBeenCalledTimes(mounted ? 1 : 0);
    },
  );

  it("refetches after every update that ran", async () => {
    const invalidate = await openPage();
    fire("listenPortfolioUpdateComplete", null);
    fire("listenPortfolioUpdateComplete", null);
    expect(invalidate).toHaveBeenCalledTimes(2);
  });
});

describe("broker sync toast lifecycle", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    mocks.listeners.clear();
    mocks.updatePortfolio.mockResolvedValue(undefined);
    mocks.updatePortfolioOnLoad.mockResolvedValue(undefined);
  });

  it("shows loading toast on broker:sync-start and dismisses it on complete or error", async () => {
    await setup();

    fire("listenBrokerSyncStart");
    expect(mocks.toast.loading).toHaveBeenCalledWith("connect:sync.syncingBrokerData", {
      id: "broker-sync-start",
    });

    fire("listenBrokerSyncComplete", { success: true, message: "done" });
    expect(mocks.toast.dismiss).toHaveBeenCalledWith("broker-sync-start");
    expect(mocks.toast.success).toHaveBeenCalledWith(
      "common:globalEvents.brokerSyncComplete",
      expect.any(Object),
    );

    mocks.toast.dismiss.mockClear();
    fire("listenBrokerSyncStart");
    fire("listenBrokerSyncError", { error: "boom" });
    expect(mocks.toast.dismiss).toHaveBeenCalledWith("broker-sync-start");
  });

  it("dismisses an active broker sync toast on unmount", async () => {
    const { unmount } = await setup();

    fire("listenBrokerSyncStart");
    mocks.toast.dismiss.mockClear();
    unmount();

    expect(mocks.toast.dismiss).toHaveBeenCalledWith("broker-sync-start");
  });
});

describe("new accounts after a broker sync", () => {
  const newAccounts = [
    { localAccountId: "a", providerAccountId: "p", defaultName: "A", currency: "USD" },
  ];
  const created = {
    success: true,
    message: "done",
    accountsSynced: { created: 1, updated: 0, skipped: 0 },
    newAccounts,
  };

  beforeEach(() => {
    vi.clearAllMocks();
    mocks.listeners.clear();
    mocks.updatePortfolio.mockResolvedValue(undefined);
    mocks.updatePortfolioOnLoad.mockResolvedValue(undefined);
  });

  it.each(["/connect", "/settings/connect"])("opens the review from %s", async (pathname) => {
    mocks.pathname = pathname;
    await setup();

    fire("listenBrokerSyncComplete", created);

    expect(mocks.navigate).toHaveBeenCalledWith("/connect/review");
    expect(mocks.toast.custom).not.toHaveBeenCalled();
  });

  it("shows a toast that stays, and leaves the user where they are, on other pages", async () => {
    mocks.pathname = "/activities";
    await setup();

    fire("listenBrokerSyncComplete", created);

    expect(mocks.navigate).not.toHaveBeenCalled();
    expect(mocks.toast.custom).toHaveBeenCalledWith(expect.any(Function), {
      id: "new-accounts",
      duration: Infinity,
    });
  });

  it("does neither on the review page, which lists the accounts itself", async () => {
    mocks.pathname = "/connect/review";
    await setup();

    fire("listenBrokerSyncComplete", created);

    expect(mocks.navigate).not.toHaveBeenCalled();
    expect(mocks.toast.custom).not.toHaveBeenCalled();
  });

  it("opens nothing when the sync created no account", async () => {
    mocks.pathname = "/connect";
    await setup();

    fire("listenBrokerSyncComplete", { success: true, message: "done" });

    expect(mocks.navigate).not.toHaveBeenCalled();
  });

  it("does not reopen the review for accounts an earlier sync left waiting", async () => {
    mocks.pathname = "/connect";
    await setup();

    // Accounts with no tracking mode are reported by every sync until they are set up.
    fire("listenBrokerSyncComplete", {
      success: true,
      message: "done",
      accountsSynced: { created: 0, updated: 1, skipped: 0 },
      newAccounts,
    });

    expect(mocks.navigate).not.toHaveBeenCalled();
    expect(mocks.toast.custom).toHaveBeenCalledTimes(1);
  });

  it("still asks for a review when the sync failed after creating accounts", async () => {
    mocks.pathname = "/connect";
    await setup();

    fire("listenBrokerSyncError", { error: "1 failed", newAccounts });

    expect(mocks.toast.error).toHaveBeenCalledTimes(1);
    expect(mocks.navigate).toHaveBeenCalledWith("/connect/review");

    mocks.navigate.mockClear();
    fire("listenBrokerSyncError", { error: "boom", newAccounts: [] });
    expect(mocks.navigate).not.toHaveBeenCalled();
    expect(mocks.toast.custom).not.toHaveBeenCalled();
  });

  const waiting = (id: string, institution: string) => ({
    id,
    name: id,
    providerAccountId: `broker-${id}`,
    meta: JSON.stringify({ pending_review: true, institution_name: institution }),
  });

  it("announces the accounts a sync created before it failed while creating accounts", async () => {
    mocks.pathname = "/dashboard";
    await setup();
    mocks.getAccounts.mockResolvedValueOnce([waiting("old", "Chase")]);
    fire("listenBrokerSyncStart");
    await waitFor(() => expect(mocks.getAccounts).toHaveBeenCalledTimes(1));

    // The run created a card, then failed before it could report it.
    mocks.getAccounts.mockResolvedValueOnce([waiting("old", "Chase"), waiting("card", "Citi")]);
    const invalidate = vi.spyOn(QueryClient.prototype, "invalidateQueries");
    fire("listenBrokerSyncError", { error: "account 2 failed" });

    await waitFor(() => expect(mocks.toast.custom).toHaveBeenCalledTimes(1));
    const renderToast = mocks.toast.custom.mock.calls[0][0] as () => {
      props: { accounts: unknown };
    };
    expect(renderToast().props.accounts).toEqual([
      { localAccountId: "card", institutionName: "Citi" },
    ]);
    // The run may also have put the card in Spending; the review must not show stale settings.
    expect(invalidate).toHaveBeenCalledWith();
    invalidate.mockRestore();
  });

  it("does not reuse a finished run's snapshot for a later error", async () => {
    mocks.pathname = "/dashboard";
    await setup();
    mocks.getAccounts.mockResolvedValueOnce([waiting("old", "Chase")]);
    fire("listenBrokerSyncStart");
    await waitFor(() => expect(mocks.getAccounts).toHaveBeenCalledTimes(1));
    fire("listenBrokerSyncComplete", { success: true, message: "ok" });

    // A later run fails before it starts; the card from another source is not its doing.
    mocks.getAccounts.mockResolvedValue([waiting("old", "Chase"), waiting("card", "Citi")]);
    fire("listenBrokerSyncError", { error: "client not ready" });

    await act(() => Promise.resolve());
    expect(mocks.getAccounts).toHaveBeenCalledTimes(1);
    expect(mocks.toast.custom).not.toHaveBeenCalled();
    mocks.getAccounts.mockResolvedValue([]);
  });

  it("announces nothing when a failed sync left no new account waiting", async () => {
    mocks.pathname = "/dashboard";
    await setup();
    mocks.getAccounts.mockResolvedValue([waiting("old", "Chase")]);
    fire("listenBrokerSyncStart");
    await waitFor(() => expect(mocks.getAccounts).toHaveBeenCalledTimes(1));

    fire("listenBrokerSyncError", { error: "connection lost" });

    await waitFor(() => expect(mocks.getAccounts).toHaveBeenCalledTimes(2));
    expect(mocks.toast.custom).not.toHaveBeenCalled();
    mocks.getAccounts.mockResolvedValue([]);
  });
});
