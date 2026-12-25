import { updateSettings } from "@/adapters";
import type { Settings } from "@/lib/types";
import { QueryClient, QueryClientProvider, useQuery } from "@tanstack/react-query";
import { act, renderHook, waitFor } from "@testing-library/react";
import { toast } from "@wealthfolio/ui/components/ui/use-toast";
import i18n from "i18next";
import type { ReactNode } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { QueryKeys } from "@/lib/query-keys";
import { useIsSavingSettings, useSettingsMutation } from "./use-settings-mutation";

vi.mock("@/adapters", () => ({
  logger: { error: vi.fn() },
  updateSettings: vi.fn(),
}));

vi.mock("@wealthfolio/ui/components/ui/use-toast", () => ({ toast: vi.fn() }));

afterEach(() => {
  vi.restoreAllMocks();
  vi.clearAllMocks();
});

describe("useSettingsMutation", () => {
  it("waits for the saved language resources before translating the success toast", async () => {
    let finishLoading!: () => void;
    const loading = new Promise<void>((resolve) => {
      finishLoading = resolve;
    });
    const updatedSettings = {
      language: "de",
      onboardingCompleted: true,
    } as Settings;
    vi.mocked(updateSettings).mockResolvedValue(updatedSettings);
    const loadLanguages = vi.spyOn(i18n, "loadLanguages").mockReturnValue(loading);
    const fixedT = ((key: string) => `de:${key}`) as ReturnType<typeof i18n.getFixedT>;
    const getFixedT = vi.spyOn(i18n, "getFixedT").mockReturnValue(fixedT);
    const setSettings = vi.fn();
    const applySettings = vi.fn();
    const queryClient = new QueryClient({
      defaultOptions: { mutations: { retry: false }, queries: { retry: false } },
    });
    const wrapper = ({ children }: { children: ReactNode }) => (
      <QueryClientProvider client={queryClient}>{children}</QueryClientProvider>
    );
    const { result } = renderHook(() => useSettingsMutation(setSettings, applySettings), {
      wrapper,
    });

    let mutation!: Promise<Settings>;
    act(() => {
      mutation = result.current.mutateAsync({ language: "de" });
    });

    await waitFor(() => expect(loadLanguages).toHaveBeenCalledWith("de"));
    expect(toast).not.toHaveBeenCalled();

    finishLoading();
    await act(async () => {
      await mutation;
    });

    expect(getFixedT).toHaveBeenCalledWith("de");
    expect(toast).toHaveBeenCalledWith(
      expect.objectContaining({
        title: "de:settings:settings_updated_title",
        description: "de:settings:settings_updated_description",
      }),
    );
  });

  /**
   * Spending responses carry amounts the server converted into the base
   * currency, so a change leaves every cached page denominated in the old one.
   * Without this the transactions net kept reporting the previous currency's
   * figures until some unrelated mutation happened to refetch.
   */
  it("refetches spending caches when the base currency changes", async () => {
    vi.mocked(updateSettings).mockResolvedValue({
      baseCurrency: "EUR",
      onboardingCompleted: true,
    } as Settings);
    const queryClient = new QueryClient({
      defaultOptions: { mutations: { retry: false }, queries: { retry: false } },
    });
    const invalidate = vi.spyOn(queryClient, "invalidateQueries");
    const wrapper = ({ children }: { children: ReactNode }) => (
      <QueryClientProvider client={queryClient}>{children}</QueryClientProvider>
    );
    const { result } = renderHook(() => useSettingsMutation(vi.fn(), vi.fn()), { wrapper });

    await act(async () => {
      await result.current.mutateAsync({ baseCurrency: "EUR" });
    });

    const invalidated = invalidate.mock.calls.flatMap((call) => call[0]?.queryKey ?? []);
    expect(invalidated).toContain(QueryKeys.SPENDING_TRANSACTIONS);
  });

  /**
   * The server dates each conversion by the activity's day in the user's zone,
   * so a row near midnight converts at a different rate once the zone moves.
   * The timezone travels in no request and appears in no query key, so nothing
   * else would evict the pages computed under the old one.
   */
  it("refetches spending and planning caches when the timezone changes", async () => {
    vi.mocked(updateSettings).mockResolvedValue({
      timezone: "America/New_York",
      onboardingCompleted: true,
    } as Settings);
    const queryClient = new QueryClient({
      defaultOptions: { mutations: { retry: false }, queries: { retry: false } },
    });
    const invalidate = vi.spyOn(queryClient, "invalidateQueries");
    const wrapper = ({ children }: { children: ReactNode }) => (
      <QueryClientProvider client={queryClient}>{children}</QueryClientProvider>
    );
    const { result } = renderHook(() => useSettingsMutation(vi.fn(), vi.fn()), { wrapper });

    await act(async () => {
      await result.current.mutateAsync({ timezone: "America/New_York" });
    });

    const invalidated = invalidate.mock.calls.flatMap((call) => call[0]?.queryKey ?? []);
    expect(invalidated).toContain(QueryKeys.SPENDING_TRANSACTIONS);
    expect(invalidated).toContain(QueryKeys.RETIREMENT_OVERVIEW);
    expect(invalidated).toContain(QueryKeys.SAVE_UP_OVERVIEW);
    expect(invalidated).toContain(QueryKeys.SAVE_UP_PREVIEW);
    // Loan payments and activity searches are dated in the zone too.
    expect(invalidated).toContain(QueryKeys.ALTERNATIVE_HOLDINGS);
    expect(invalidated).toContain(QueryKeys.ASSET_DATA);
    expect(invalidated).toContain(QueryKeys.ACTIVITIES);
  });

  it.each([{ baseCurrency: "EUR" }, { timezone: "America/New_York" }])(
    "discards inactive performance reads started before saving %j",
    async (update) => {
      vi.mocked(updateSettings).mockResolvedValue({
        ...update,
        baseCurrency: update.baseCurrency ?? "USD",
        onboardingCompleted: true,
      } as Settings);
      const queryClient = new QueryClient({
        defaultOptions: { queries: { staleTime: 5 * 60 * 1000 } },
      });
      const keys = [
        [QueryKeys.PERFORMANCE_HISTORY, "account", "a1"],
        [QueryKeys.PERFORMANCE_SUMMARY, "account", "a1"],
      ];
      let finishOldRead!: (value: string) => void;
      const oldRead = new Promise<string>((resolve) => {
        finishOldRead = resolve;
      });
      const pendingReads = keys.map((queryKey) =>
        queryClient.fetchQuery({ queryKey, queryFn: () => oldRead }).catch(() => undefined),
      );
      const wrapper = ({ children }: { children: ReactNode }) => (
        <QueryClientProvider client={queryClient}>{children}</QueryClientProvider>
      );
      const { result } = renderHook(() => useSettingsMutation(vi.fn(), vi.fn()), { wrapper });

      await act(async () => {
        await result.current.mutateAsync(update);
      });
      finishOldRead("before the save");
      await Promise.all(pendingReads);

      const results = await Promise.all(
        keys.map((queryKey) =>
          queryClient.fetchQuery({ queryKey, queryFn: () => Promise.resolve("after the save") }),
        ),
      );
      expect(results).toEqual(["after the save", "after the save"]);
    },
  );

  /**
   * Sharpe and Sortino come with the performance results, measured against the
   * rate when they are read; the rate travels in no request and no query key.
   */
  it("marks performance stale, not holdings or spending, when the risk-free rate changes", async () => {
    vi.mocked(updateSettings).mockResolvedValue({
      riskFreeRatePercent: "6.5",
      onboardingCompleted: true,
    } as Settings);
    const queryClient = new QueryClient({
      defaultOptions: { mutations: { retry: false }, queries: { retry: false } },
    });
    const invalidate = vi.spyOn(queryClient, "invalidateQueries");
    const wrapper = ({ children }: { children: ReactNode }) => (
      <QueryClientProvider client={queryClient}>{children}</QueryClientProvider>
    );
    const { result } = renderHook(() => useSettingsMutation(vi.fn(), vi.fn()), { wrapper });

    await act(async () => {
      await result.current.mutateAsync({ riskFreeRatePercent: "6.5" });
    });

    const invalidated = invalidate.mock.calls.flatMap((call) => call[0]?.queryKey ?? []);
    expect(invalidated).toEqual(
      expect.arrayContaining([QueryKeys.PERFORMANCE_HISTORY, QueryKeys.PERFORMANCE_SUMMARY]),
    );
    expect(invalidated).not.toContain(QueryKeys.HOLDINGS);
    expect(invalidated).not.toContain(QueryKeys.SPENDING_TRANSACTIONS);
  });

  /**
   * A read sent before the save can measure against the old rate and settle
   * afterwards. Marking it stale alone would not refetch it: a first read with
   * no data yet is joined, not restarted, and its result then counts as fresh.
   */
  it.each([{ riskFreeRatePercent: "6.5" }, { riskFreeAssetId: "proxy" }])(
    "drops a performance read still on its way when saving %j",
    async (update) => {
      vi.mocked(updateSettings).mockResolvedValue({
        ...update,
        onboardingCompleted: true,
      } as Settings);
      const queryClient = new QueryClient({
        defaultOptions: { mutations: { retry: false }, queries: { retry: false } },
      });
      let finishOldRead!: (value: string) => void;
      const read = vi
        .fn<() => Promise<string>>()
        .mockReturnValueOnce(
          new Promise((resolve) => {
            finishOldRead = resolve;
          }),
        )
        .mockResolvedValue("read against saved source");
      const queryKey = [QueryKeys.PERFORMANCE_HISTORY, "account", "a1"];
      const wrapper = ({ children }: { children: ReactNode }) => (
        <QueryClientProvider client={queryClient}>{children}</QueryClientProvider>
      );
      const { result } = renderHook(
        () => ({
          history: useQuery({ queryKey, queryFn: read }),
          mutation: useSettingsMutation(vi.fn(), vi.fn()),
        }),
        { wrapper },
      );
      await waitFor(() => expect(read).toHaveBeenCalledTimes(1));

      await act(async () => {
        await result.current.mutation.mutateAsync(update);
      });
      // The read sent before the save settles after it.
      await act(async () => {
        finishOldRead("read against old source");
      });

      await waitFor(() => expect(result.current.history.data).toBe("read against saved source"));
      expect(read).toHaveBeenCalledTimes(2);
    },
  );

  it.each(["other-proxy", undefined])(
    "reconciles an unconfirmed risk-free save with returned ID %s",
    async (riskFreeAssetId) => {
      const updatedSettings = { onboardingCompleted: true, riskFreeAssetId } as Settings;
      vi.mocked(updateSettings).mockResolvedValue(updatedSettings);
      const queryClient = new QueryClient();
      const invalidate = vi.spyOn(queryClient, "invalidateQueries");
      const wrapper = ({ children }: { children: ReactNode }) => (
        <QueryClientProvider client={queryClient}>{children}</QueryClientProvider>
      );
      const setSettings = vi.fn();
      const applySettings = vi.fn();
      const { result } = renderHook(() => useSettingsMutation(setSettings, applySettings), {
        wrapper,
      });

      await act(async () => {
        await expect(result.current.mutateAsync({ riskFreeAssetId: "proxy" })).rejects.toThrow(
          "Settings response did not confirm the risk-free security",
        );
      });

      expect(setSettings).toHaveBeenCalledWith(updatedSettings);
      expect(applySettings).toHaveBeenCalledWith(updatedSettings);
      const invalidated = invalidate.mock.calls.flatMap((call) => call[0]?.queryKey ?? []);
      expect(invalidated).toEqual([
        QueryKeys.SETTINGS,
        QueryKeys.PERFORMANCE_HISTORY,
        QueryKeys.PERFORMANCE_SUMMARY,
      ]);
      expect(toast).toHaveBeenCalledExactlyOnceWith(
        expect.objectContaining({
          description: "The selected risk-free security could not be confirmed.",
          variant: "destructive",
        }),
      );
    },
  );

  it("says a save is on its way to whoever asks, until it settles", async () => {
    let finish!: () => void;
    vi.mocked(updateSettings).mockReturnValue(
      new Promise((resolve) => {
        finish = () => resolve({ riskFreeRatePercent: "4", onboardingCompleted: true } as Settings);
      }),
    );
    const queryClient = new QueryClient({
      defaultOptions: { mutations: { retry: false }, queries: { retry: false } },
    });
    const wrapper = ({ children }: { children: ReactNode }) => (
      <QueryClientProvider client={queryClient}>{children}</QueryClientProvider>
    );
    const { result } = renderHook(
      () => ({ saving: useIsSavingSettings(), mutation: useSettingsMutation(vi.fn(), vi.fn()) }),
      { wrapper },
    );
    expect(result.current.saving).toBe(false);

    let mutation!: Promise<Settings>;
    act(() => {
      mutation = result.current.mutation.mutateAsync({ riskFreeRatePercent: "4" });
    });
    await waitFor(() => expect(result.current.saving).toBe(true));
    await act(async () => {
      finish();
      await mutation;
    });

    await waitFor(() => expect(result.current.saving).toBe(false));
  });

  it("leaves spending caches alone for an unrelated setting", async () => {
    vi.mocked(updateSettings).mockResolvedValue({
      onboardingCompleted: true,
    } as Settings);
    const queryClient = new QueryClient({
      defaultOptions: { mutations: { retry: false }, queries: { retry: false } },
    });
    const invalidate = vi.spyOn(queryClient, "invalidateQueries");
    const wrapper = ({ children }: { children: ReactNode }) => (
      <QueryClientProvider client={queryClient}>{children}</QueryClientProvider>
    );
    const { result } = renderHook(() => useSettingsMutation(vi.fn(), vi.fn()), { wrapper });

    await act(async () => {
      await result.current.mutateAsync({ theme: "dark" } as Partial<Settings>);
    });

    const invalidated = invalidate.mock.calls.flatMap((call) => call[0]?.queryKey ?? []);
    expect(invalidated).not.toContain(QueryKeys.SPENDING_TRANSACTIONS);
    expect(invalidated).not.toContain(QueryKeys.RETIREMENT_OVERVIEW);
    expect(invalidated).not.toContain(QueryKeys.SAVE_UP_OVERVIEW);
    expect(invalidated).not.toContain(QueryKeys.SAVE_UP_PREVIEW);
    expect(invalidated).not.toContain(QueryKeys.ALTERNATIVE_HOLDINGS);
  });

  it("switches the return method without refetching performance or a toast", async () => {
    vi.mocked(updateSettings).mockResolvedValue({
      language: "en",
      onboardingCompleted: true,
      defaultReturnMetric: "irr",
    } as Settings);
    const queryClient = new QueryClient({
      defaultOptions: { mutations: { retry: false }, queries: { retry: false } },
    });
    const invalidate = vi.spyOn(queryClient, "invalidateQueries");
    const wrapper = ({ children }: { children: ReactNode }) => (
      <QueryClientProvider client={queryClient}>{children}</QueryClientProvider>
    );
    const { result } = renderHook(() => useSettingsMutation(vi.fn(), vi.fn()), { wrapper });

    // Every performance response already holds both methods; the switch only picks one.
    await act(async () => {
      await result.current.mutateAsync({ defaultReturnMetric: "irr" });
    });

    const invalidated = invalidate.mock.calls.flatMap((call) => call[0]?.queryKey ?? []);
    expect(invalidated).toEqual([QueryKeys.SETTINGS]);
    expect(toast).not.toHaveBeenCalled();
  });

  it("saves appearance changes without a confirmation toast", async () => {
    vi.mocked(updateSettings).mockResolvedValue({
      language: "en",
      onboardingCompleted: true,
    } as Settings);
    const queryClient = new QueryClient({
      defaultOptions: { mutations: { retry: false }, queries: { retry: false } },
    });
    const wrapper = ({ children }: { children: ReactNode }) => (
      <QueryClientProvider client={queryClient}>{children}</QueryClientProvider>
    );
    const { result } = renderHook(() => useSettingsMutation(vi.fn(), vi.fn()), { wrapper });

    // Theme, mode, gain and loss colours, font, text size and menu bar show the moment they apply.
    await act(async () => {
      await result.current.mutateAsync({ themeId: "signature", theme: "dark", font: "font-sans" });
      await result.current.mutateAsync({ gainColors: "red-up" });
      await result.current.mutateAsync({ textSize: "large" });
      await result.current.mutateAsync({ menuBarVisible: false });
    });
    expect(toast).not.toHaveBeenCalled();

    // Any other setting still confirms.
    await act(async () => {
      await result.current.mutateAsync({ theme: "dark", language: "en" });
    });
    expect(toast).toHaveBeenCalledOnce();
  });
});
