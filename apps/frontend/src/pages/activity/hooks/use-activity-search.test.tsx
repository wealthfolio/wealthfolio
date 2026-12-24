import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, renderHook, waitFor } from "@testing-library/react";
import type { ReactNode } from "react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { useActivitySearch } from "./use-activity-search";

const adapterMocks = vi.hoisted(() => ({
  searchActivities: vi.fn(),
}));

vi.mock("@/adapters", () => adapterMocks);

function createWrapper() {
  const queryClient = new QueryClient({
    defaultOptions: {
      queries: { retry: false },
    },
  });

  return function Wrapper({ children }: { children: ReactNode }) {
    return <QueryClientProvider client={queryClient}>{children}</QueryClientProvider>;
  };
}

describe("useActivitySearch", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    adapterMocks.searchActivities.mockResolvedValue({
      data: [],
      meta: { totalRowCount: 0 },
    });
  });

  it("does not query activities when account scope resolves to no accounts in infinite mode", async () => {
    const { result } = renderHook(
      () =>
        useActivitySearch({
          filters: { accountIds: [], activityTypes: [] },
          searchQuery: "",
          sorting: [],
        }),
      { wrapper: createWrapper() },
    );

    await waitFor(() => {
      expect(result.current.isFetching).toBe(false);
    });

    expect(adapterMocks.searchActivities).not.toHaveBeenCalled();
    expect(result.current.data).toEqual([]);
    expect(result.current.totalRowCount).toBe(0);
  });

  it("does not query activities when account scope resolves to no accounts in paginated mode", async () => {
    const { result } = renderHook(
      () =>
        useActivitySearch({
          mode: "paginated",
          pageIndex: 0,
          filters: { accountIds: [], activityTypes: [] },
          searchQuery: "",
          sorting: [],
        }),
      { wrapper: createWrapper() },
    );

    await waitFor(() => {
      expect(result.current.isFetching).toBe(false);
    });

    expect(adapterMocks.searchActivities).not.toHaveBeenCalled();
    expect(result.current.data).toEqual([]);
    expect(result.current.totalRowCount).toBe(0);
  });

  it("keeps all-account scope distinct from closed-empty scope", async () => {
    renderHook(
      () =>
        useActivitySearch({
          filters: { accountIds: undefined, activityTypes: [] },
          searchQuery: "",
          sorting: [],
        }),
      { wrapper: createWrapper() },
    );

    await waitFor(() => {
      expect(adapterMocks.searchActivities).toHaveBeenCalledTimes(1);
    });

    expect(adapterMocks.searchActivities).toHaveBeenCalledWith(
      0,
      50,
      expect.objectContaining({ accountIds: undefined }),
      "",
      { id: "date", desc: true },
      { includeCashBalances: false },
    );
  });

  it.each(["infinite", "paginated"] as const)(
    "searches again when the symbols change in %s mode",
    async (mode) => {
      const { rerender } = renderHook(
        ({ assetIds }: { assetIds: string[] }) =>
          useActivitySearch({
            mode: mode as "paginated",
            pageIndex: 0,
            filters: { activityTypes: [], assetIds },
            searchQuery: "",
            sorting: [],
          }),
        { wrapper: createWrapper(), initialProps: { assetIds: [] as string[] } },
      );
      await waitFor(() => expect(adapterMocks.searchActivities).toHaveBeenCalledTimes(1));
      expect(adapterMocks.searchActivities.mock.calls[0][2].assetIds).toBeUndefined();

      rerender({ assetIds: ["id-visa"] });

      await waitFor(() => expect(adapterMocks.searchActivities).toHaveBeenCalledTimes(2));
      expect(adapterMocks.searchActivities.mock.calls[1][2].assetIds).toEqual(["id-visa"]);
    },
  );

  it("asks every page for cash balances and keeps them on the rows", async () => {
    adapterMocks.searchActivities
      .mockResolvedValueOnce({
        data: [{ id: "coffee", cashBalance: "50", cashBalanceCurrency: "USD" }],
        meta: { totalRowCount: 2 },
      })
      .mockResolvedValueOnce({
        data: [{ id: "rent", cashBalance: "70", cashBalanceCurrency: "USD" }],
        meta: { totalRowCount: 2 },
      });

    const { result } = renderHook(
      () =>
        useActivitySearch({
          filters: { accountIds: ["checking"], activityTypes: [] },
          searchQuery: "",
          sorting: [],
          pageSize: 1,
          includeCashBalances: true,
        }),
      { wrapper: createWrapper() },
    );

    await waitFor(() => expect(result.current.hasNextPage).toBe(true));
    await act(async () => {
      await result.current.fetchNextPage();
    });

    await waitFor(() => expect(result.current.data).toHaveLength(2));
    expect(adapterMocks.searchActivities).toHaveBeenLastCalledWith(
      1,
      1,
      expect.objectContaining({ accountIds: ["checking"] }),
      "",
      { id: "date", desc: true },
      { includeCashBalances: true },
    );
    expect(result.current.data.map((row) => row.cashBalance)).toEqual(["50", "70"]);
  });

  it("exposes a next-page error without discarding the first page", async () => {
    adapterMocks.searchActivities
      .mockResolvedValueOnce({ data: [], meta: { totalRowCount: 100 } })
      .mockRejectedValueOnce(new Error("page 2 failed"));

    const { result } = renderHook(
      () =>
        useActivitySearch({
          filters: { accountIds: undefined, activityTypes: [] },
          searchQuery: "",
          sorting: [],
        }),
      { wrapper: createWrapper() },
    );

    await waitFor(() => expect(result.current.hasNextPage).toBe(true));
    await act(async () => {
      await result.current.fetchNextPage();
    });

    await waitFor(() => expect(result.current.isFetchNextPageError).toBe(true));
    expect(result.current.totalRowCount).toBe(100);
    expect(result.current.hasNextPage).toBe(true);
  });
});
