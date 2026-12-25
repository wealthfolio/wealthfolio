import type { useNetWorthHistory } from "@/hooks/use-alternative-assets";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { cleanup, fireEvent, render as renderView, screen } from "@testing-library/react";
import { useState } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const queryMocks = vi.hoisted(() => ({
  cpi: vi.fn(),
  useNetWorth: vi.fn(),
  useNetWorthHistory: vi.fn<(options: Parameters<typeof useNetWorthHistory>[0]) => unknown>(),
}));
const settingsMock = vi.hoisted(() => ({ timezone: "Asia/Shanghai" }));
const intervalMocks = vi.hoisted(() => ({ period: "ALL" as "ALL" | "1M" | "YTD" }));

vi.mock("@/adapters", () => ({ getUsCpi: queryMocks.cpi }));
vi.mock("@/hooks/use-alternative-assets", () => queryMocks);
const accounts = vi.hoisted(() => [
  { id: "acc-1", meta: '{"includeIn":{"investments":false}}' },
  { id: "acc-2", meta: '{"includeIn":{"netWorth":false}}' },
]);
vi.mock("@/hooks/use-accounts", () => ({ useAccounts: () => ({ accounts }) }));
vi.mock("@/hooks/use-portfolio-allocations", () => ({
  usePortfolioAllocations: (scope: unknown) => ({
    allocations: { assetClasses: { taxonomyId: "asset_classes", categories: [] }, scope },
  }),
}));
vi.mock("@/hooks/use-health", () => ({
  useHealthStatus: () => ({ data: undefined, isLoading: false }),
}));
vi.mock("@/hooks/use-platform", () => ({ useIsMobileViewport: () => false }));
vi.mock("@/lib/net-worth-category-label", () => ({
  getNetWorthCategoryLabel: (_t: unknown, _category: string, name: string) => name,
}));
vi.mock("@/lib/settings-provider", () => ({
  useSettingsContext: () => ({
    settings: { baseCurrency: "USD", timezone: settingsMock.timezone },
  }),
}));
vi.mock("@/components/dashboard-card", () => ({
  DashboardCard: ({ children }: { children: React.ReactNode }) => <div>{children}</div>,
}));
vi.mock("@/pages/dashboard/balance", () => ({ default: () => <div /> }));
vi.mock("@/components/privacy-toggle", () => ({ PrivacyToggle: () => null }));
vi.mock("@/pages/holdings/components/allocation-detail-sheet", () => ({
  AllocationDetailSheet: ({
    isOpen,
    title,
    accountFilter,
  }: {
    isOpen: boolean;
    title?: string;
    accountFilter: unknown;
  }) => isOpen && <output data-testid="sheet">{JSON.stringify({ title, accountFilter })}</output>,
}));
vi.mock("./components/breakdown-table", () => ({
  BreakdownTable: ({ onSelect }: { onSelect: (selected: unknown) => void }) => (
    <>
      {[undefined, "acc-1"].map((accountId) => (
        <button
          key={accountId ?? "all"}
          onClick={() =>
            onSelect({
              key: "investments",
              category: "investments",
              name: accountId ? "Roth IRA" : "Investments",
              value: 100,
              isInvestment: true,
              accountId,
            })
          }
        >
          {accountId ?? "all-investments"}
        </button>
      ))}
    </>
  ),
}));
vi.mock("./components/category-detail-sheet", () => ({ CategoryDetailSheet: () => null }));
vi.mock("./components/net-worth-attention", () => ({
  NetWorthAttention: ({ hasIncompleteValuation }: { hasIncompleteValuation: boolean }) => (
    <output data-testid="valuation-attention">{String(hasIncompleteValuation)}</output>
  ),
}));
vi.mock("./components/momentum-card", () => ({
  MomentumCard: ({ momentum }: { momentum: unknown }) => (
    <output data-testid="momentum">{JSON.stringify(momentum)}</output>
  ),
}));
vi.mock("./components/velocity-card", () => ({
  VelocityCard: ({ trailingYearMonthly }: { trailingYearMonthly?: number }) => (
    <span data-testid="trailing-average">{trailingYearMonthly ?? "none"}</span>
  ),
}));
vi.mock("./net-worth-chart", () => ({ NetWorthChart: () => null }));
vi.mock("@/features/spending/components/date-period-picker", () => ({
  DatePeriodPicker: () => <div>date-period-picker</div>,
}));
vi.mock("@wealthfolio/ui", async () => {
  const { getInitialIntervalData } =
    await import("@wealthfolio/ui/components/financial/interval-selector");
  return {
    GainAmount: ({ value }: { value: number }) => <span data-testid="change-amount">{value}</span>,
    GainPercent: ({ value }: { value: number }) => (
      <span data-testid="change-percent">{value}</span>
    ),
    IntervalSelector: ({
      onIntervalSelect,
    }: {
      onIntervalSelect: (code: string, description: string, range: unknown) => void;
    }) => (
      <button
        onClick={() => {
          const interval = getInitialIntervalData("1M");
          onIntervalSelect(interval.code, interval.description, interval.range);
        }}
      >
        1M
      </button>
    ),
    getInitialIntervalData,
    useNumberFormatting: () => ({
      formatDecimal: (value: number) =>
        new Intl.NumberFormat("en-US", { maximumFractionDigits: 1 }).format(value),
    }),
    usePersistentState: (key: string, initial: unknown) =>
      useState(() => {
        const stored = localStorage.getItem(key);
        return stored
          ? JSON.parse(stored)
          : key.endsWith("interval")
            ? intervalMocks.period
            : initial;
      }),
    useDateFormatting: () => ({ formatCalendarDate: () => "" }),
  };
});
vi.mock("@wealthfolio/ui/components/ui/icons", () => ({
  Icons: { TrendingUp: () => null },
}));
vi.mock("@wealthfolio/ui/components/ui/skeleton", () => ({ Skeleton: () => null }));
vi.mock("@wealthfolio/ui/components/ui/tooltip", () => ({
  Tooltip: ({ children }: { children: React.ReactNode }) => <>{children}</>,
  TooltipContent: ({ children }: { children: React.ReactNode }) => <>{children}</>,
  TooltipProvider: ({ children }: { children: React.ReactNode }) => <>{children}</>,
  TooltipTrigger: ({ children }: { children: React.ReactNode }) => <>{children}</>,
}));
vi.mock("react-i18next", () => ({
  useTranslation: () => ({ t: (key: string) => key }),
}));

import { NetWorthContent } from "./net-worth-content";

function render(view: React.ReactElement) {
  const client = new QueryClient();
  return renderView(view, {
    wrapper: ({ children }) => (
      <QueryClientProvider client={client}>{children}</QueryClientProvider>
    ),
  });
}

function latestEnabledHistoryCall() {
  return queryMocks.useNetWorthHistory.mock.calls
    .filter(([options]) => options.enabled)
    .at(-1)?.[0];
}

function latestEnabledHistoryCalls(count: number) {
  return queryMocks.useNetWorthHistory.mock.calls
    .filter(([options]) => options.enabled)
    .slice(-count)
    .map(([options]) => options);
}

describe("NetWorthContent current-date queries", () => {
  beforeEach(() => {
    localStorage.clear();
    vi.useFakeTimers();
    vi.setSystemTime(new Date("2026-09-15T12:00:00+08:00"));
    settingsMock.timezone = "Asia/Shanghai";
    intervalMocks.period = "ALL";
    queryMocks.useNetWorth.mockReturnValue({
      data: {
        netWorth: 100,
        assets: { total: 100, breakdown: [] },
        liabilities: { total: 0, breakdown: [] },
        currency: "USD",
        staleAssets: [],
      },
      isLoading: false,
      isError: false,
      error: null,
    });
    queryMocks.useNetWorthHistory.mockReturnValue({ data: [], isLoading: false });
  });

  afterEach(() => {
    cleanup();
    localStorage.clear();
    vi.clearAllTimers();
    vi.useRealTimers();
    vi.clearAllMocks();
  });

  it("does not request CPI offline or offer US CPI for another currency", () => {
    const online = vi.spyOn(navigator, "onLine", "get").mockReturnValue(false);
    const history = (currency: string) => ({
      data: [{ date: "2026-01-01", currency, netWorth: 100 }],
    });
    try {
      queryMocks.useNetWorthHistory.mockReturnValue(history("USD"));
      const { rerender } = render(<NetWorthContent />);
      fireEvent.click(screen.getByText("performance:inflation.real"));
      expect(screen.getByText("performance:inflation.unavailable")).toBeInTheDocument();
      online.mockReturnValue(true);
      queryMocks.useNetWorthHistory.mockReturnValue(history("EUR"));
      rerender(<NetWorthContent />);
      expect(screen.queryByText("performance:inflation.real")).not.toBeInTheDocument();
      expect(queryMocks.cpi).not.toHaveBeenCalled();
    } finally {
      online.mockRestore();
    }
  });

  it.each([true, false])(
    "keeps the nominal history usable with CPI success=%s",
    async (success) => {
      vi.useRealTimers();
      if (success) queryMocks.cpi.mockResolvedValue({ "2026-01": 100, "2026-02": 105 });
      else queryMocks.cpi.mockRejectedValue(new Error("offline"));
      queryMocks.useNetWorthHistory.mockReturnValue({
        data: [100, 110].map((netWorth, i) => ({
          date: i ? "2026-03-01" : "2026-01-01",
          currency: "USD",
          netWorth,
          totalAssets: netWorth,
          totalLiabilities: 0,
        })),
      });
      render(<NetWorthContent />);
      expect(queryMocks.cpi).not.toHaveBeenCalled();
      const amount = screen.getByTestId("change-amount");
      expect(amount).toHaveTextContent("10");
      fireEvent.click(screen.getByText("performance:inflation.real"));
      await screen.findByText(
        success ? "performance:inflation.balances" : "performance:inflation.unavailable",
      );
      expect(amount).toHaveTextContent(success ? "5" : "10");
      fireEvent.click(screen.getByText("performance:inflation.nominal"));
      expect(amount).toHaveTextContent("10");
      expect(queryMocks.cpi).toHaveBeenCalledTimes(1);
    },
  );

  it.each([
    { current: "unavailable", history: "complete", attention: true },
    { current: "partialUnpriced", history: "complete", attention: true },
    { current: "complete", history: "unavailable", attention: true },
    { current: "complete", history: "complete", attention: false },
    { current: undefined, history: undefined, attention: false },
  ])(
    "routes current $current / historical $history valuation issues to the attention card",
    ({ current, history, attention }) => {
      queryMocks.useNetWorth.mockReturnValue({
        data: {
          netWorth: 100,
          assets: { total: 100, breakdown: [] },
          liabilities: { total: 0, breakdown: [] },
          currency: "USD",
          staleAssets: [],
          valueStatus: current,
        },
        isLoading: false,
      });
      queryMocks.useNetWorthHistory.mockReturnValue({
        data: [{ date: "2026-09-15", netWorth: 100, valueStatus: history }],
        isLoading: false,
      });
      render(<NetWorthContent />);
      expect(screen.getByTestId("valuation-attention")).toHaveTextContent(String(attention));
      expect(screen.queryByText("common:valuation_incomplete")).not.toBeInTheDocument();
      expect(screen.queryByText("common:valuation_history_incomplete")).not.toBeInTheDocument();
    },
  );

  it("opens the holdings of the account selected, or of every account in Net Worth", () => {
    render(<NetWorthContent />);
    fireEvent.click(screen.getByText("acc-1"));
    expect(JSON.parse(screen.getByTestId("sheet").textContent!)).toEqual({
      title: "Roth IRA",
      accountFilter: { type: "account", accountId: "acc-1" },
    });
    fireEvent.click(screen.getByText("all-investments"));
    expect(JSON.parse(screen.getByTestId("sheet").textContent!)).toEqual({
      accountFilter: { type: "accounts", accountIds: ["acc-1"] },
    });
  });

  it("keeps a calendar year's momentum separate from the extended prior-year history fetch", () => {
    localStorage.setItem("dashboard-period", JSON.stringify({ kind: "year", year: 2025 }));
    const history = [
      { date: "2024-01-01", netWorth: 100 },
      { date: "2024-12-31", netWorth: 200 },
      { date: "2025-01-01", netWorth: 200 },
      { date: "2025-12-31", netWorth: 200 },
    ];
    queryMocks.useNetWorthHistory.mockImplementation(({ startDate }) => ({
      data: history.filter((point) => point.date >= startDate!),
      isLoading: false,
    }));
    render(<NetWorthContent />);
    expect(latestEnabledHistoryCalls(2)).toEqual([
      { startDate: "2025-01-01", endDate: "2025-12-31", enabled: true },
      { startDate: "2024-01-01", endDate: "2025-12-31", enabled: true },
    ]);
    expect(JSON.parse(screen.getByTestId("momentum").textContent!)).toMatchObject({
      currentChange: 0,
      priorChange: 100,
      beatBy: -100,
    });
  });

  it.each([
    ["Asia/Shanghai", "2026-09-15T16:30:00Z", "2026-09-16"],
    ["America/Los_Angeles", "2026-09-16T01:30:00Z", "2026-09-15"],
  ])("uses the configured %s day for the summary and chart", (timezone, instant, day) => {
    settingsMock.timezone = timezone;
    vi.setSystemTime(new Date(instant));
    render(<NetWorthContent />);
    expect(latestEnabledHistoryCall()?.endDate).toBe(day);
    expect(queryMocks.useNetWorth).toHaveBeenLastCalledWith({ date: day });
  });

  it("keeps the summary and rolling range aligned on the next render", () => {
    intervalMocks.period = "1M";
    vi.setSystemTime(new Date("2026-09-15T23:59:59+08:00"));
    const { rerender } = render(<NetWorthContent />);
    vi.setSystemTime(new Date("2026-09-16T00:00:01+08:00"));
    rerender(<NetWorthContent />);
    expect(queryMocks.useNetWorth).toHaveBeenLastCalledWith({ date: "2026-09-16" });
    expect(latestEnabledHistoryCalls(2)[0]).toMatchObject({
      startDate: "2026-08-16",
      endDate: "2026-09-16",
    });
    expect(latestEnabledHistoryCalls(2).map(({ endDate }) => endDate)).toEqual([
      "2026-09-16",
      "2026-09-16",
    ]);
    expect(vi.getTimerCount()).toBe(0);
  });

  it("uses the configured day when a new period is selected", () => {
    queryMocks.useNetWorthHistory.mockReturnValue({
      data: [{ date: "2026-09-15", netWorth: 100 }],
      isLoading: false,
    });
    vi.setSystemTime(new Date("2026-09-15T16:30:00Z"));
    render(<NetWorthContent />);
    fireEvent.click(screen.getByRole("button", { name: "1M" }));
    expect(latestEnabledHistoryCalls(2)[0]).toMatchObject({
      startDate: "2026-08-16",
      endDate: "2026-09-16",
    });
  });

  it("offers the period controls without history only for a custom period", () => {
    localStorage.setItem(
      "dashboard-period",
      JSON.stringify({ kind: "month", monthKey: "2019-12" }),
    );
    render(<NetWorthContent />);
    expect(screen.getByText("date-period-picker")).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "1M" }));
    expect(screen.queryByRole("button", { name: "1M" })).not.toBeInTheDocument();
    expect(screen.queryByText("date-period-picker")).not.toBeInTheDocument();
  });

  it("clamps the rolling month at month end", () => {
    intervalMocks.period = "1M";
    vi.setSystemTime(new Date("2026-03-31T12:00:00+08:00"));
    render(<NetWorthContent />);
    expect(latestEnabledHistoryCalls(2)[0]).toMatchObject({
      startDate: "2026-02-28",
      endDate: "2026-03-31",
    });
  });

  it("updates the day when the configured timezone changes", () => {
    vi.setSystemTime(new Date("2026-09-15T16:30:00Z"));
    const { rerender } = render(<NetWorthContent />);
    settingsMock.timezone = "America/Los_Angeles";
    rerender(<NetWorthContent />);
    expect(queryMocks.useNetWorth).toHaveBeenLastCalledWith({ date: "2026-09-15" });
    expect(latestEnabledHistoryCall()?.endDate).toBe("2026-09-15");
    expect(vi.getTimerCount()).toBe(0);
  });

  it.each([
    { series: [-100000, -80000], amount: 20000, percent: null },
    { series: [-100, 100], amount: 200, percent: null },
    { series: [100, -100], amount: -200, percent: null },
    { series: [100, -50, 150], amount: 50, percent: 0.5 },
    { series: [0, 100], amount: 100, percent: null },
    { series: [100, 150], amount: 50, percent: 0.5 },
    { series: [100, 0], amount: -100, percent: -1 },
  ])(
    "displays the unchanged amount with the appropriate percentage for $series",
    ({ series, amount, percent }) => {
      queryMocks.useNetWorthHistory.mockReturnValue({
        data: series.map((netWorth, index) => ({
          date: `2026-09-${10 + index}`,
          netWorth,
        })),
        isLoading: false,
      });
      render(<NetWorthContent />);
      expect(screen.getByTestId("change-amount")).toHaveTextContent(String(amount));
      if (percent === null) expect(screen.queryByTestId("change-percent")).not.toBeInTheDocument();
      else expect(screen.getByTestId("change-percent")).toHaveTextContent(String(percent));
    },
  );

  it.each([{ series: [100, 12330] }, { series: [100, -50, 12330] }])(
    "keeps the growth multiple for $series",
    ({ series }) => {
      queryMocks.useNetWorthHistory.mockReturnValue({
        data: series.map((netWorth, index) => ({
          date: `2026-09-${10 + index}`,
          netWorth,
        })),
        isLoading: false,
      });
      render(<NetWorthContent />);
      expect(screen.getByText("123.3×")).toBeInTheDocument();
      expect(screen.getByTestId("change-amount")).toHaveTextContent("12230");
    },
  );

  it.each([
    { start: "2026-03-15", available: false },
    { start: "2025-09-15", available: true },
  ])(
    "only offers a 12-month comparison with a full year of history ($start)",
    ({ start, available }) => {
      intervalMocks.period = "1M";
      queryMocks.useNetWorthHistory.mockImplementation(({ startDate }) => ({
        data: [
          { date: startDate === "2026-08-15" ? startDate : start, netWorth: 100 },
          { date: "2026-09-15", netWorth: 110 },
        ],
        isLoading: false,
      }));
      render(<NetWorthContent />);
      if (available) expect(screen.getByTestId("trailing-average")).not.toHaveTextContent("none");
      else expect(screen.getByTestId("trailing-average")).toHaveTextContent("none");
    },
  );
});
