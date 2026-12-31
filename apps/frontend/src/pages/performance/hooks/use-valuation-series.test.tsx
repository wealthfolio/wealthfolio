import { useValuationHistory } from "@/hooks/use-valuation-history";
import type { AccountValuation, DateRange, TrackedItem, ValuationStatus } from "@/lib/types";
import { renderHook, waitFor } from "@/test/render";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import type { ReactNode } from "react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { useValuationSeries } from "./use-valuation-series";

const mocks = vi.hoisted(() => ({ getHistoricalValuations: vi.fn() }));

vi.mock("@/adapters", () => ({ getHistoricalValuations: mocks.getHistoricalValuations }));

const account = (id: string): TrackedItem => ({
  id,
  type: "account",
  name: id.toUpperCase(),
  accountScope: { type: "account", accountId: id },
});
const JUNE: DateRange = { from: new Date(2026, 5, 1), to: new Date(2026, 5, 30) };

function row(valuationDate: string, totalValueBase: number, valueStatus?: ValuationStatus) {
  return { valuationDate, totalValueBase, valueStatus, baseCurrency: "EUR" } as AccountValuation;
}

function createWrapper() {
  const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  return function Wrapper({ children }: { children: ReactNode }) {
    return <QueryClientProvider client={queryClient}>{children}</QueryClientProvider>;
  };
}

async function loadSeries(items: TrackedItem[], dateRange: DateRange | undefined) {
  const { result } = renderHook(() => useValuationSeries({ items, dateRange, enabled: true }), {
    wrapper: createWrapper(),
  });
  await waitFor(() => expect(result.current.isLoading).toBe(false));
  return result.current;
}

describe("useValuationSeries", () => {
  beforeEach(() => {
    mocks.getHistoricalValuations.mockReset();
  });

  it.each([
    ["the day before the period starts", "2026-05-31", false],
    ["the day the period starts", "2026-06-01", false],
    ["the day after the period starts", "2026-06-02", true],
  ])(
    "decides whether a line rises from zero when its first value is %s",
    async (_, date, rises) => {
      mocks.getHistoricalValuations.mockResolvedValue([row(date, 10_000)]);

      const { series } = await loadSeries([account("a")], JUNE);

      expect(series[0].returns.map((point) => point.value)).toEqual(rises ? [0, 10_000] : [10_000]);
    },
  );

  it("puts the zero on the day before the first value, over an all-time history too", async () => {
    mocks.getHistoricalValuations.mockResolvedValue([row("2024-03-01", 500)]);

    const { series, currency } = await loadSeries([account("a")], undefined);

    expect(series).toEqual([
      {
        id: "a",
        name: "A",
        type: "account",
        returns: [
          { date: "2024-02-29", value: 0 },
          { date: "2024-03-01", value: 500 },
        ],
      },
    ]);
    expect(currency).toBe("EUR");
  });

  it("leaves out partly valued days, and adds no zero before an unknown first value", async () => {
    mocks.getHistoricalValuations.mockResolvedValue([
      row("2026-06-10", 40, "partialUnpriced"),
      row("2026-06-11", 100, "complete"),
      row("2026-06-12", 50, "partialUnpriced"),
      row("2026-06-13", 110, "complete"),
    ]);

    const { series } = await loadSeries([account("a")], JUNE);

    expect(series[0].returns).toEqual([
      { date: "2026-06-11", value: 100 },
      { date: "2026-06-13", value: 110 },
    ]);
  });

  it.each([
    ["complete", 110],
    ["partialUnpriced", undefined],
  ] as const)("gives an end value only when the last day is valued (%s)", async (status, value) => {
    mocks.getHistoricalValuations.mockResolvedValue([
      row("2026-06-01", 100, "complete"),
      row("2026-06-02", 105, "complete"),
      row("2026-06-03", 110, status),
    ]);

    const { series, endValues } = await loadSeries([account("a")], JUNE);

    expect(endValues.get("a")).toBe(value);
    expect(series[0].returns.length).toBeGreaterThanOrEqual(2);
  });

  it("asks for each account and portfolio, never for a benchmark", async () => {
    mocks.getHistoricalValuations.mockResolvedValue([row("2026-06-01", 1)]);
    const portfolio: TrackedItem = {
      id: "p",
      type: "account",
      name: "P",
      accountScope: { type: "portfolio", portfolioId: "p" },
    };

    const { series } = await loadSeries(
      [{ id: "SPY", type: "symbol", name: "SPY" }, account("a"), portfolio],
      JUNE,
    );

    expect(series.map((line) => line.id)).toEqual(["a", "p"]);
    expect(mocks.getHistoricalValuations.mock.calls.map(([scope]) => scope as unknown)).toEqual([
      { type: "account", accountId: "a" },
      { type: "portfolio", portfolioId: "p" },
    ]);
  });

  it("keeps the other lines when one account fails", async () => {
    mocks.getHistoricalValuations.mockImplementation((scope: { accountId: string }) =>
      scope.accountId === "a"
        ? Promise.reject(new Error("No history"))
        : Promise.resolve([row("2026-06-01", 1)]),
    );

    const { series, errorMessages } = await loadSeries([account("a"), account("b")], JUNE);

    expect(series.map((line) => line.id)).toEqual(["b"]);
    expect(errorMessages).toEqual(["No history"]);
  });

  it("asks for nothing until it is enabled", () => {
    renderHook(
      () => useValuationSeries({ items: [account("a")], dateRange: JUNE, enabled: false }),
      { wrapper: createWrapper() },
    );

    expect(mocks.getHistoricalValuations).not.toHaveBeenCalled();
  });

  it("shares its request with the account page's history", async () => {
    mocks.getHistoricalValuations.mockResolvedValue([row("2026-06-01", 1)]);
    const items = [account("a")];

    const { result } = renderHook(
      () => ({
        page: useValuationHistory(JUNE, { type: "account", accountId: "a" }),
        chart: useValuationSeries({ items, dateRange: JUNE, enabled: true }),
      }),
      { wrapper: createWrapper() },
    );

    await waitFor(() => expect(result.current.chart.series).toHaveLength(1));
    expect(result.current.page.valuationHistory).toHaveLength(1);
    expect(mocks.getHistoricalValuations).toHaveBeenCalledTimes(1);
  });

  it("keeps the same lines when the page renders again", async () => {
    mocks.getHistoricalValuations.mockResolvedValue([row("2026-06-01", 1)]);
    const items = [account("a")];
    const { result, rerender } = renderHook(
      () => useValuationSeries({ items, dateRange: JUNE, enabled: true }),
      { wrapper: createWrapper() },
    );
    await waitFor(() => expect(result.current.series).toHaveLength(1));

    const before = result.current.series;
    rerender();
    expect(result.current.series).toBe(before);
  });
});
