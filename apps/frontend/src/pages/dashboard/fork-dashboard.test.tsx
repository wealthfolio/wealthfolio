import { renderHook, waitFor } from "@/test/render";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import type { ReactNode } from "react";
import { beforeEach, describe, expect, it, vi } from "vitest";

import { getIntradayValuations } from "@/adapters";
import {
  getDashboardChartGain,
  withBreakEven,
  useDashboardChart as useChart,
  useDashboardIntraday,
} from "./fork-dashboard";

vi.mock("@/adapters", () => ({
  getIntradayValuations: vi.fn(),
  isWeb: true,
}));

const mockIntraday = vi.mocked(getIntradayValuations);

function wrapper({ children }: { children: ReactNode }) {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  return <QueryClientProvider client={client}>{children}</QueryClientProvider>;
}

const daily = [
  { date: "2026-10-13", totalValue: 1000, netContribution: 900, currency: "CAD" },
  { date: "2026-10-14", totalValue: 1010, netContribution: 900, currency: "CAD" },
  { date: "2026-10-15", totalValue: 1020, netContribution: 900, currency: "CAD" },
];

const bar = (timestamp: string, totalValueBase: number) => ({
  timestamp,
  totalValueBase,
  netContributionBase: 900,
});

type ChartInput = Parameters<typeof useDashboardIntraday>[0] &
  Omit<Parameters<typeof useChart>[0], "intraday">;

function useDashboardChart(input: ChartInput) {
  const intraday = useDashboardIntraday(input);
  return useChart({ ...input, intraday });
}

function input(overrides: Partial<ChartInput>): ChartInput {
  return {
    selectedInterval: "3M",
    scope: { type: "all" },
    scopeKey: "all",
    totalValue: 1020,
    baseCurrency: "CAD",
    dailyChartData: daily,
    ...overrides,
  } as ChartInput;
}

describe("useDashboardChart", () => {
  beforeEach(() => {
    mockIntraday.mockReset();
  });

  it("draws recorded 1D values as observed, spanning the whole session", async () => {
    mockIntraday.mockResolvedValue([
      bar("2026-10-15T13:30:00Z", 1000),
      bar("2026-10-15T15:30:00Z", 1004),
    ] as never);
    const { result } = renderHook(
      () =>
        useDashboardChart(
          input({
            selectedInterval: "1D",
            totalValue: 1010,
          }),
        ),
      { wrapper },
    );

    await waitFor(() => expect(result.current.chartData).toHaveLength(2));
    expect(result.current.chartData.map((p) => p.totalValue)).toEqual([1000, 1004]);
    const open = Date.parse("2026-10-15T13:30:00Z");
    expect(result.current.timeDomain).toEqual([open, open + 6.5 * 60 * 60 * 1000]);
    expect(mockIntraday).toHaveBeenCalledWith({ type: "all" }, "1D");
  });

  it.each(["1D", "1W"] as const)(
    "bridges %s to a newer valuation until the next sample",
    async (selectedInterval) => {
      const recorded = [bar("2026-10-15T13:45:00Z", 990), bar("2026-10-15T13:50:00Z", 1005)];
      mockIntraday.mockResolvedValue(recorded);
      const args = input({ selectedInterval, dailyCalculatedAt: "2026-10-15T13:51:48Z" });
      const { result, rerender } = renderHook(() => useDashboardChart(args), { wrapper });
      await waitFor(() => expect(result.current.hasIntradayData).toBe(true));
      expect(result.current.chartData.map((p) => p.totalValue)).toEqual([990, 1005, 1020]);
      expect(result.current.chartData.at(-1)?.date).toBe("2026-10-15T13:51:48.000Z");
      expect(recorded).toHaveLength(2);
      args.dailyCalculatedAt = "2026-10-15T13:50:00Z";
      rerender();
      expect(result.current.chartData.map((p) => p.totalValue)).toEqual([990, 1005]);
    },
  );

  it("replaces the temporary point when a later observation arrives", () => {
    const timestamp = "2026-10-15T13:50:00Z";
    const first = bar(timestamp, 1005);
    const args = input({
      selectedInterval: "1D",
      totalValue: 1030,
      dailyCalculatedAt: "2026-10-15T13:51:00Z",
      currentAsOf: "2026-10-15T13:52:00Z",
    });
    const { result, rerender } = renderHook(
      (points: (typeof first)[]) =>
        useChart({
          ...args,
          intraday: {
            intradayRange: "1D",
            intradayPoints: points,
            lastWebDayPoint: points.at(-1),
            minimumPoints: 1,
            sessionDate: "2026-10-15",
            sessionRange: undefined,
            isIntradayLoading: false,
          },
        }),
      { initialProps: [first] },
    );
    expect(result.current.chartData.map((p) => p.totalValue)).toEqual([1005, 1030]);
    rerender([first, bar("2026-10-15T13:55:00Z", 1025)]);
    expect(result.current.chartData.map((p) => p.totalValue)).toEqual([1005, 1025]);
  });

  it("keeps a new deposit on the temporary point without shifting earlier balances", async () => {
    mockIntraday.mockResolvedValue([bar("2026-10-15T13:50:00Z", 1005)]);
    const args = input({
      selectedInterval: "1D",
      dailyCalculatedAt: "2026-10-15T13:51:48Z",
      dailyChartData: [daily[1], { ...daily[2], totalValue: 1100, netContribution: 1000 }],
    });
    const { result } = renderHook(() => useDashboardChart(args), { wrapper });
    await waitFor(() => expect(result.current.hasIntradayData).toBe(true));
    const curve = withBreakEven(
      result.current.chartData,
      daily[1],
      args.dailyChartData[1],
      -10,
      false,
    );
    expect(curve.map((p) => [p.totalValue, p.breakEven])).toEqual([
      [1005, 1010],
      [1100, 1110],
    ]);
  });

  it.each([
    { dailyCalculatedAt: "2026-10-15T20:10:00Z" },
    { dailyCalculatedAt: "2026-10-16T14:00:00Z" },
    { dailyCalculatedAt: "invalid" },
    { baseCurrency: "USD" },
    { dailyChartData: [{ ...daily[2], isUnavailable: true }] },
    { dailyChartData: [daily[1]] },
  ])("rejects an incompatible endpoint %o", async (overrides) => {
    mockIntraday.mockResolvedValue([bar("2026-10-15T13:50:00Z", 1005)]);
    const args = input({
      selectedInterval: "1D",
      dailyCalculatedAt: "2026-10-15T13:51:48Z",
      ...overrides,
    });
    const { result } = renderHook(() => useDashboardChart(args), { wrapper });
    await waitFor(() => expect(result.current.hasIntradayData).toBe(true));
    expect(result.current.chartData.map((p) => p.totalValue)).toEqual([1005]);
  });

  it("shows the first 1D snapshot", async () => {
    const timestamp = "2026-10-15T13:30:30Z";
    mockIntraday.mockResolvedValue([bar(timestamp, 1000)]);
    const { result } = renderHook(
      () => useDashboardChart(input({ selectedInterval: "1D", totalValue: 1010 })),
      { wrapper },
    );

    await waitFor(() => expect(result.current.chartData).toHaveLength(1));
    expect(result.current.chartData[0]).toMatchObject({ date: timestamp, totalValue: 1000 });
    expect(result.current.timeDomain).toEqual([
      Date.parse("2026-10-15T13:30:00Z"),
      Date.parse("2026-10-15T20:00:00Z"),
    ]);
  });

  it.each([
    ["2026-11-19T20:56:03Z", "2026-11-19T21:00:00Z"],
    ["2026-11-19T21:06:05Z", "2026-11-19T21:06:05Z"],
  ])("keeps market open on the axis when the first snapshot is late (%s)", async (last, end) => {
    const first = "2026-11-19T18:36:07Z";
    mockIntraday.mockResolvedValue([bar(first, 1000), bar(last, 1004)]);
    const { result } = renderHook(() => useDashboardChart(input({ selectedInterval: "1D" })), {
      wrapper,
    });

    await waitFor(() =>
      expect(result.current.chartData.map((point) => point.date)).toEqual([first, last]),
    );
    expect(result.current.timeDomain).toEqual([
      Date.parse("2026-11-19T14:30:00Z"),
      Date.parse(end),
    ]);
  });

  it("falls back to daily points when intraday has too few bars", async () => {
    mockIntraday.mockResolvedValue([bar("2026-10-15T13:30:00Z", 1000)] as never);
    const { result } = renderHook(() => useDashboardChart(input({ selectedInterval: "1W" })), {
      wrapper,
    });

    await waitFor(() => expect(mockIntraday).toHaveBeenCalled());
    expect(result.current.chartData).toBe(daily);
    expect(result.current.timeDomain).toBeUndefined();
  });

  it.each(["3M", "ALL"] as const)(
    "uses daily points for %s without fetching intraday bars",
    (selectedInterval) => {
      const { result } = renderHook(() => useDashboardChart(input({ selectedInterval })), {
        wrapper,
      });

      expect(result.current.chartData).toBe(daily);
      expect(mockIntraday).not.toHaveBeenCalled();
    },
  );
});

describe("withBreakEven", () => {
  it("keeps a loss below break-even after a deposit and a gain above it after a withdrawal", () => {
    const opening = daily[0];
    const deposit = { ...daily[1], totalValue: 1095, netContribution: 1000 };
    const withdrawal = { ...daily[2], totalValue: 810, netContribution: 700 };
    const curve = withBreakEven([opening, deposit, withdrawal], opening, withdrawal, 10, false);
    expect(curve.map((point) => point.totalValue)).toEqual([1000, 1095, 810]);
    expect(curve.map((point) => point.breakEven)).toEqual([1000, 1100, 800]);
    expect(getDashboardChartGain(curve[1], opening, "timeWeighted")).toEqual({
      amount: -5,
      percent: -5 / 1100,
    });
    expect(getDashboardChartGain(curve[2], opening, "timeWeighted")).toEqual({
      amount: 10,
      percent: 0.01,
    });
  });

  it("reconciles the final step only when the endpoint matches", () => {
    const opening = daily[0];
    const last = { ...daily[1], totalValue: 1110, netContribution: 995 };
    const point = { ...last, date: last.date + "T14:00:00Z" };
    const stale = { ...point, date: last.date + "T13:45:00Z", totalValue: 1100 };
    const curve = withBreakEven([opening, stale, point], opening, last, 10, false);
    expect(curve.map((p) => p.breakEven)).toEqual([1000, 1100, 1100]);
    expect(withBreakEven([stale], opening, last, 10, false)[0].breakEven).toBe(1095);
  });

  it("keeps break-even flat for an internal transfer the engine nets to zero", () => {
    const transfer = { ...daily[1], netContribution: 950 };
    const end = { ...daily[2], netContribution: 950 };
    const curve = withBreakEven([daily[0], transfer, end], daily[0], end, 20, false);
    expect(curve.map((point) => point.breakEven)).toEqual([1000, 1000, 1000]);
  });

  it("starts All Time before the first contribution and preserves unavailable days", () => {
    const points = [
      daily[0],
      { ...daily[1], isUnavailable: true },
      { ...daily[2], netContribution: 750 },
    ];
    const curve = withBreakEven(points, daily[0], daily[2], null, true);
    expect(curve.map((p) => p.breakEven)).toEqual([900, undefined, 750]);
  });

  it("never substitutes a late observation for a missing opening valuation", () => {
    expect(withBreakEven(daily, undefined, daily[2], 10, false)).toBe(daily);
    const curve = withBreakEven(
      [daily[0], daily[1], { ...daily[2], currency: "EUR" }],
      daily[1],
      undefined,
      null,
      false,
    );
    expect(curve.map((p) => p.breakEven)).toEqual([undefined, 1010, undefined]);
  });
});
