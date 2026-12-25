import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import type { ReactNode } from "react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { calculatePerformanceSummary } from "@/adapters";
import { AccountsSummary } from "./accounts-summary";
import { keepPreviousData, useQuery } from "@tanstack/react-query";
import { useCurrentValuation } from "@/hooks/use-current-account-valuations";
import { useHoldings } from "@/hooks/use-holdings";
import { useValuationHistory } from "@/hooks/use-valuation-history";
import { useSettingsContext } from "@/lib/settings-provider";
import type { HistoryChart } from "@/components/history-chart";
import { getAutomaticHistoryChartScale } from "@/components/history-chart-scale";
import type { ComponentProps } from "react";
import { DashboardContent } from "./dashboard-content";

const uiMocks = vi.hoisted(() => ({
  realIntervals: false,
  intervalCode: "3M" as "3M" | "ALL",
  chartProps: undefined as unknown,
  togglePrivacy: vi.fn(),
}));

vi.mock("@/adapters", () => ({
  calculatePerformanceSummary: vi.fn(),
}));

vi.mock("@/hooks/use-health", () => ({
  useHealthStatus: () => ({ data: undefined, isLoading: false }),
}));
vi.mock("@/components/privacy-toggle", () => ({
  PrivacyToggle: () => <button onClick={uiMocks.togglePrivacy}>Hide Balance</button>,
}));

vi.mock("@/hooks/use-calculate-portfolio", () => ({
  useUpdatePortfolioMutation: () => ({ mutate: vi.fn(), isPending: false }),
  useRecalculatePortfolioMutation: () => ({ mutate: vi.fn(), isPending: false }),
}));

vi.mock("@/components/history-chart", () => ({
  HistoryChart: (props: unknown) => {
    uiMocks.chartProps = props;
    return <div>history-chart</div>;
  },
}));

vi.mock("@/hooks", () => ({
  useHapticFeedback: () => ({ triggerHaptic: vi.fn() }),
}));

vi.mock("@/hooks/use-holdings", () => ({
  useHoldings: vi.fn(),
}));

vi.mock("@/hooks/use-current-account-valuations", () => ({
  useCurrentValuation: vi.fn(),
}));

vi.mock("@/hooks/use-valuation-history", () => ({
  useValuationHistory: vi.fn(),
}));

vi.mock("@/lib/settings-provider", () => ({
  useSettingsContext: vi.fn(),
}));

vi.mock("@tanstack/react-query", () => ({
  keepPreviousData: Symbol("keepPreviousData"),
  useQuery: vi.fn(),
}));

vi.mock("@wealthfolio/ui", async () => {
  const { getInitialIntervalData } =
    await import("@wealthfolio/ui/components/financial/interval-selector");
  return {
    GainAmount: ({ value }: { value: number }) => <span>{`gain-amount:${value}`}</span>,
    GainPercent: ({ value }: { value: number }) => <span>{`gain-percent:${value}`}</span>,
    useNumberFormatting: () => ({ formatPercent: (value: number) => `${value * 100}%` }),
    getInitialIntervalData: (code?: "ALL" | "3M", asOf?: Date) =>
      uiMocks.realIntervals
        ? getInitialIntervalData(code, asOf)
        : code === "ALL"
          ? {
              range: {
                from: new Date("1970-01-01T00:00:00Z"),
                to: new Date("2026-06-24T00:00:00Z"),
              },
              description: "All Time",
            }
          : {
              range: {
                from: new Date("2026-03-01T00:00:00Z"),
                to: new Date("2026-06-01T00:00:00Z"),
              },
              description: "3M",
            },
    IntervalSelector: () => <div>interval-selector</div>,
    usePersistentState: (key: string) => [
      key === "dashboard-period"
        ? JSON.parse(window.localStorage.getItem(key) ?? "null")
        : uiMocks.intervalCode,
      vi.fn(),
    ],
    useDateFormatting: () => ({
      formatDate: () => "Jun 1, 2026",
      formatTime: () => "12:30",
      formatCalendarDate: () => "Jun 1, 2026",
    }),
  };
});

vi.mock("@wealthfolio/ui/components/ui/skeleton", () => ({
  Skeleton: () => <div>loading</div>,
}));

vi.mock("@/pages/dashboard/portfolio-update-trigger", async (importOriginal) => {
  const { PortfolioUpdateTrigger } =
    await importOriginal<typeof import("./portfolio-update-trigger")>();
  return {
    PortfolioUpdateTrigger: ({
      children,
      lastCalculatedAt,
      notices,
    }: {
      children: ReactNode;
      lastCalculatedAt?: string;
      notices?: string[];
    }) => (
      <div>
        <div data-testid="portfolio-notices">{JSON.stringify(notices ?? [])}</div>
        <div data-testid="portfolio-as-of">{lastCalculatedAt ?? ""}</div>
        <PortfolioUpdateTrigger lastCalculatedAt={lastCalculatedAt} notices={notices}>
          {children}
        </PortfolioUpdateTrigger>
      </div>
    ),
  };
});

vi.mock("@/features/spending/components/date-period-picker", () => ({
  DatePeriodPicker: () => <div>date-period-picker</div>,
}));

vi.mock("./accounts-summary", () => ({
  AccountsSummary: vi.fn(() => <div>accounts-summary</div>),
}));

vi.mock("./balance", () => ({
  default: ({ targetValue, isUnavailable }: { targetValue: number; isUnavailable?: boolean }) => (
    <div>{isUnavailable ? "balance:N/A" : `balance:${targetValue}`}</div>
  ),
}));

vi.mock("./goals", () => ({
  default: () => <div>saving-goals</div>,
}));

vi.mock("./top-holdings", () => ({
  default: () => <div>top-holdings</div>,
}));

const mockUseQuery = vi.mocked(useQuery);
const mockUseCurrentValuation = vi.mocked(useCurrentValuation);
const mockUseHoldings = vi.mocked(useHoldings);
const mockUseValuationHistory = vi.mocked(useValuationHistory);
const mockUseSettingsContext = vi.mocked(useSettingsContext);

describe("DashboardContent", () => {
  beforeEach(() => {
    uiMocks.intervalCode = "3M";
    uiMocks.realIntervals = false;
    vi.clearAllMocks();
  });

  function mockCurrentValuation(totalValueBase = 125) {
    mockUseCurrentValuation.mockReturnValue({
      currentValuation: {
        summary: {
          scopeId: "all",
          baseCurrency: "USD",
          cashBalanceBase: 25,
          investmentMarketValueBase: totalValueBase - 25,
          totalValueBase,
          holdingsCount: 2,
          accountCount: 1,
          currencySplit: [],
          cashCurrencySplit: [],
          sourceDataAsOf: "2026-06-01T12:30:00Z",
          calculatedAt: "2026-06-01T13:00:00Z",
          warnings: [],
        },
        accounts: [],
      },
      isLoading: false,
      error: null,
    } as unknown as ReturnType<typeof useCurrentValuation>);
  }

  it.each(["unavailable", "partialUnpriced"] as const)(
    "does not show an incomplete %s subtotal as an investment balance",
    (status) => {
      mockUseSettingsContext.mockReturnValue({
        settings: { baseCurrency: "AED" },
      } as unknown as ReturnType<typeof useSettingsContext>);
      mockCurrentValuation(20);
      const previous = mockUseCurrentValuation({ type: "all" });
      mockUseCurrentValuation.mockReturnValue({
        ...previous,
        currentValuation: {
          ...previous.currentValuation!,
          summary: {
            ...previous.currentValuation!.summary,
            valueStatus: status,
            missingFx: [],
          },
        },
      });
      mockUseHoldings.mockReturnValue({
        holdings: [],
        isLoading: false,
        error: null,
      } as unknown as ReturnType<typeof useHoldings>);
      mockUseValuationHistory.mockReturnValue({
        valuationHistory: [],
        isLoading: false,
        error: null,
      } as unknown as ReturnType<typeof useValuationHistory>);
      mockUseQuery.mockReturnValue({ isLoading: false, data: null } as unknown as ReturnType<
        typeof useQuery
      >);
      render(<DashboardContent />);
      expect(screen.getByText("balance:N/A")).toBeInTheDocument();
      expect(screen.queryByText("balance:20")).not.toBeInTheDocument();
      expect(
        screen.queryByText("Total unavailable: some prices or exchange rates are missing."),
      ).not.toBeInTheDocument();
    },
  );

  it("draws the net deposit line on 3M when the value is about a fifth above it", () => {
    mockCurrentValuation(22_100_000);
    mockUseSettingsContext.mockReturnValue({
      settings: { baseCurrency: "USD" },
    } as unknown as ReturnType<typeof useSettingsContext>);
    mockUseHoldings.mockReturnValue({
      holdings: [],
      isLoading: false,
      error: null,
    } as unknown as ReturnType<typeof useHoldings>);
    // About a fifth above deposits all along, with a 2.8M deposit in October.
    mockUseValuationHistory.mockReturnValue({
      valuationHistory: [
        ["2026-09-23", 18_100_000, 15_400_000],
        ["2026-10-20", 18_500_000, 15_400_000],
        ["2026-10-21", 21_600_000, 18_200_000],
        ["2026-11-27", 21_970_000, 18_200_000],
        ["2026-12-21", 22_200_000, 18_200_000],
      ].map(([valuationDate, totalValueBase, netContributionBase]) => ({
        valuationDate,
        totalValueBase,
        netContributionBase,
        valueStatus: "complete",
      })),
      isLoading: false,
      error: null,
    } as unknown as ReturnType<typeof useValuationHistory>);
    mockUseQuery.mockReturnValue({ isLoading: false, data: null } as unknown as ReturnType<
      typeof useQuery
    >);

    render(<DashboardContent />);

    const props = uiMocks.chartProps as ComponentProps<typeof HistoryChart>;
    const scale = getAutomaticHistoryChartScale(props.data, {
      mode: props.scaleMode,
      minDomainSpanRatio: props.minDomainSpanRatio,
      netContributionMaxDomainSpanRatio: props.netContributionMaxDomainSpanRatio,
    });
    expect(scale.showNetContribution).toBe(true);
  });

  it("keeps history gaps visible without reporting growth across an incomplete period", () => {
    mockCurrentValuation(125);
    mockUseSettingsContext.mockReturnValue({
      settings: { baseCurrency: "USD" },
    } as unknown as ReturnType<typeof useSettingsContext>);
    mockUseHoldings.mockReturnValue({
      holdings: [],
      isLoading: false,
      error: null,
    } as unknown as ReturnType<typeof useHoldings>);
    mockUseValuationHistory.mockReturnValue({
      valuationHistory: [
        { valuationDate: "2026-05-30", totalValueBase: 100, valueStatus: "complete" },
        { valuationDate: "2026-05-31", totalValueBase: 0, valueStatus: "unavailable" },
        { valuationDate: "2026-06-01", totalValueBase: 125, valueStatus: "complete" },
      ],
      isLoading: false,
      error: null,
    } as unknown as ReturnType<typeof useValuationHistory>);
    mockUseQuery.mockReturnValue({
      isLoading: false,
      data: {
        summary: { amountStatus: "complete", amount: 25 },
        returns: { twr: { period: 0.25 }, moneyWeighted: { period: 0.25 }, returnOnCost: {} },
      },
    } as unknown as ReturnType<typeof useQuery>);
    render(<DashboardContent />);
    expect(screen.getByText("balance:125")).toBeInTheDocument();
    expect(screen.queryByText("gain-amount:25")).not.toBeInTheDocument();
    expect(screen.queryByText("gain-percent:0.25")).not.toBeInTheDocument();
    expect(
      screen.queryByText(
        "Some historical values are unavailable. Changes cannot be calculated for this period.",
      ),
    ).not.toBeInTheDocument();
  });

  it.each([
    ["past custom range", "2026-06-01", true],
    ["range including today", "2026-06-02", false],
  ] as const)("uses period completeness for a %s", (_label, endDate, showsReturn) => {
    vi.useFakeTimers({ toFake: ["Date"] });
    vi.setSystemTime(new Date("2026-06-02T12:00:00Z"));
    window.localStorage.setItem(
      "dashboard-period",
      JSON.stringify({
        kind: "range",
        from: "2026-05-01",
        to: endDate,
      }),
    );
    try {
      mockUseSettingsContext.mockReturnValue({
        settings: { baseCurrency: "USD", timezone: "UTC" },
      } as ReturnType<typeof useSettingsContext>);
      mockCurrentValuation();
      const current = mockUseCurrentValuation({ type: "all" });
      mockUseCurrentValuation.mockReturnValue({
        ...current,
        currentValuation: {
          ...current.currentValuation!,
          summary: { ...current.currentValuation!.summary, valueStatus: "unavailable" },
        },
      });
      mockUseHoldings.mockReturnValue({ holdings: [], isLoading: false } as unknown as ReturnType<
        typeof useHoldings
      >);
      mockUseValuationHistory.mockReturnValue({
        valuationHistory: [
          { valuationDate: endDate, totalValueBase: 125, valueStatus: "complete" },
        ],
        isLoading: false,
      } as ReturnType<typeof useValuationHistory>);
      mockUseQuery.mockReturnValue({
        isLoading: false,
        data: {
          summary: { amountStatus: "complete", amount: 25 },
          returns: { twr: { period: 0.25 }, moneyWeighted: { period: 0.25 }, returnOnCost: {} },
        },
      } as unknown as ReturnType<typeof useQuery>);
      render(<DashboardContent />);
      expect(Boolean(screen.queryByText("gain-amount:25"))).toBe(showsReturn);
      expect(Boolean(screen.queryByText("gain-percent:0.25"))).toBe(showsReturn);
    } finally {
      window.localStorage.removeItem("dashboard-period");
      vi.useRealTimers();
    }
  });

  it.each([
    ["a custom month", { kind: "month", monthKey: "2019-12" }, true],
    ["a custom range", { kind: "range", from: "2019-12-01", to: "2019-12-15" }, true],
    ["a preset", null, false],
  ] as const)(
    "offers the period controls only for a custom period when there is no data (%s)",
    (_label, pick, shown) => {
      window.localStorage.setItem("dashboard-period", JSON.stringify(pick));
      try {
        mockUseSettingsContext.mockReturnValue({
          settings: { baseCurrency: "USD", timezone: "UTC" },
        } as ReturnType<typeof useSettingsContext>);
        mockCurrentValuation();
        mockUseHoldings.mockReturnValue({ holdings: [], isLoading: false } as unknown as ReturnType<
          typeof useHoldings
        >);
        mockUseValuationHistory.mockReturnValue({
          valuationHistory: [],
          isLoading: false,
          isPlaceholderData: false,
          isError: false,
        });
        mockUseQuery.mockReturnValue({ data: null, isLoading: false } as ReturnType<
          typeof useQuery
        >);
        render(<DashboardContent />);
        expect(Boolean(screen.queryByText("interval-selector"))).toBe(shown);
        expect(Boolean(screen.queryByText("date-period-picker"))).toBe(shown);
      } finally {
        window.localStorage.removeItem("dashboard-period");
      }
    },
  );

  it("does not pass backend performance warnings to dashboard header notices", () => {
    mockCurrentValuation(125);
    mockUseHoldings.mockReturnValue({
      holdings: [],
      isLoading: false,
      error: null,
    } as unknown as ReturnType<typeof useHoldings>);
    mockUseValuationHistory.mockReturnValue({
      valuationHistory: [
        {
          valuationDate: "2026-06-01",
          totalValueBase: 1000,
          netContributionBase: 900,
          baseCurrency: "USD",
          calculatedAt: "2026-06-01T12:00:00Z",
        },
      ],
      isLoading: false,
      error: null,
    } as unknown as ReturnType<typeof useValuationHistory>);
    mockUseSettingsContext.mockReturnValue({
      settings: { baseCurrency: "USD" },
    } as unknown as ReturnType<typeof useSettingsContext>);
    mockUseQuery.mockReturnValue({
      isLoading: false,
      data: {
        scope: { id: "portfolio:all", currency: "USD" },
        period: { startDate: "2026-03-01", endDate: "2026-06-01" },
        returns: {
          twr: { period: 0.1 },
          moneyWeighted: { period: 0.1 },
          returnOnCost: {},
        },
        attribution: {
          contributions: 0,
          distributions: 0,
          income: 0,
          realizedPnl: 0,
          unrealizedPnlChange: 100,
          fxEffect: 0,
          fees: 0,
          taxes: 0,
          residual: 0,
        },
        risk: {
          volatility: null,
          maxDrawdown: null,
          peakDate: null,
          troughDate: null,
          recoveryDate: null,
          drawdownDurationDays: null,
        },
        dataQuality: {
          status: "partial",
          warnings: ["Backend performance warning that belongs in Health Center."],
          notApplicableReasons: [],
        },
      },
    } as unknown as ReturnType<typeof useQuery>);

    render(<DashboardContent />);

    expect(screen.getByTestId("portfolio-notices")).toHaveTextContent("[]");
    expect(screen.queryByText(/backend performance warning/i)).not.toBeInTheDocument();
  });

  it("uses scoped current valuation for the dashboard headline", () => {
    mockCurrentValuation(125);
    mockUseHoldings.mockReturnValue({
      holdings: [
        {
          holdingType: "security",
          marketValue: { base: 100, local: 100 },
        },
      ],
      isLoading: false,
      error: null,
    } as unknown as ReturnType<typeof useHoldings>);
    mockUseValuationHistory.mockReturnValue({
      valuationHistory: [],
      isLoading: false,
      error: null,
    } as unknown as ReturnType<typeof useValuationHistory>);
    mockUseSettingsContext.mockReturnValue({
      settings: { baseCurrency: "USD" },
    } as unknown as ReturnType<typeof useSettingsContext>);
    mockUseQuery.mockReturnValue({
      isLoading: false,
      data: null,
    } as unknown as ReturnType<typeof useQuery>);

    render(<DashboardContent />);

    expect(screen.getByText("balance:125")).toBeInTheDocument();
    expect(screen.queryByText("balance:100")).not.toBeInTheDocument();
    expect(screen.getByTestId("portfolio-as-of")).toHaveTextContent("2026-06-01T12:30:00Z");
    expect(screen.getByTestId("portfolio-as-of")).not.toHaveTextContent("2026-06-01T13:00:00Z");
  });

  it("requests all-time valuation history without the 1970 sentinel range", () => {
    uiMocks.intervalCode = "ALL";
    mockCurrentValuation(125);
    mockUseHoldings.mockReturnValue({
      holdings: [],
      isLoading: false,
      error: null,
    } as unknown as ReturnType<typeof useHoldings>);
    mockUseValuationHistory.mockReturnValue({
      valuationHistory: [],
      isLoading: false,
      error: null,
    } as unknown as ReturnType<typeof useValuationHistory>);
    mockUseSettingsContext.mockReturnValue({
      settings: { baseCurrency: "USD" },
    } as unknown as ReturnType<typeof useSettingsContext>);
    mockUseQuery.mockReturnValue({
      isLoading: false,
      data: null,
    } as unknown as ReturnType<typeof useQuery>);

    render(<DashboardContent />);

    expect(mockUseValuationHistory).toHaveBeenCalledWith(undefined, { type: "all" });
  });

  it("starts dashboard performance queries while valuation history is loading", () => {
    mockCurrentValuation(125);
    mockUseHoldings.mockReturnValue({
      holdings: [],
      isLoading: false,
      error: null,
    } as unknown as ReturnType<typeof useHoldings>);
    mockUseValuationHistory.mockReturnValue({
      valuationHistory: [
        {
          valuationDate: "2026-06-01",
          totalValueBase: 1000,
          netContributionBase: 900,
          baseCurrency: "USD",
          calculatedAt: "2026-06-01T12:00:00Z",
        },
      ],
      isLoading: true,
      error: null,
    } as unknown as ReturnType<typeof useValuationHistory>);
    mockUseSettingsContext.mockReturnValue({
      settings: { baseCurrency: "USD" },
    } as unknown as ReturnType<typeof useSettingsContext>);
    mockUseQuery.mockReturnValue({
      isLoading: false,
      data: null,
    } as unknown as ReturnType<typeof useQuery>);

    render(<DashboardContent />);

    const performanceQueryOptions = mockUseQuery.mock.calls[0]?.[0] as
      | { enabled?: boolean; placeholderData?: unknown }
      | undefined;
    expect(performanceQueryOptions?.enabled).toBe(true);
    expect(performanceQueryOptions?.placeholderData).toBe(keepPreviousData);
    expect(screen.getByText("accounts-summary")).toBeInTheDocument();
  });

  it("does not render a failed current valuation as zero", () => {
    mockUseCurrentValuation.mockReturnValue({
      currentValuation: undefined,
      isLoading: false,
      error: new Error("current valuation failed"),
    } as unknown as ReturnType<typeof useCurrentValuation>);
    mockUseHoldings.mockReturnValue({
      holdings: [],
      isLoading: false,
      error: null,
    } as unknown as ReturnType<typeof useHoldings>);
    mockUseValuationHistory.mockReturnValue({
      valuationHistory: [
        {
          valuationDate: "2026-06-01",
          totalValueBase: 1000,
          netContributionBase: 900,
          baseCurrency: "USD",
          calculatedAt: "2026-06-01T12:00:00Z",
        },
      ],
      isLoading: false,
      error: null,
    } as unknown as ReturnType<typeof useValuationHistory>);
    mockUseSettingsContext.mockReturnValue({
      settings: { baseCurrency: "USD" },
    } as unknown as ReturnType<typeof useSettingsContext>);
    mockUseQuery.mockReturnValue({
      isLoading: false,
      data: null,
    } as unknown as ReturnType<typeof useQuery>);

    render(<DashboardContent />);

    expect(screen.getByText("balance:N/A")).toBeInTheDocument();
    expect(screen.queryByText("balance:0")).not.toBeInTheDocument();
    expect(screen.getByTestId("portfolio-as-of")).toHaveTextContent("");
  });
  it("anchors the real preset to the configured day rather than the host day", () => {
    vi.useFakeTimers();
    try {
      vi.setSystemTime(new Date("2026-12-31T16:30:00Z"));
      uiMocks.realIntervals = true;
      mockCurrentValuation();
      mockUseSettingsContext.mockReturnValue({
        settings: { baseCurrency: "USD", timezone: "Asia/Shanghai" },
      } as ReturnType<typeof useSettingsContext>);
      mockUseHoldings.mockReturnValue({ holdings: [], isLoading: false } as unknown as ReturnType<
        typeof useHoldings
      >);
      mockUseValuationHistory.mockReturnValue({
        valuationHistory: [],
        isLoading: false,
        isPlaceholderData: false,
        isError: false,
      });
      mockUseQuery.mockReturnValue({ data: undefined, isLoading: false } as ReturnType<
        typeof useQuery
      >);
      render(<DashboardContent />);
      expect(mockUseValuationHistory).toHaveBeenLastCalledWith(
        {
          from: new Date(2026, 9, 1),
          to: new Date(2027, 0, 1),
        },
        { type: "all" },
      );
    } finally {
      vi.useRealTimers();
    }
  });
  it("uses one portfolio scope for valuation, history, holdings, performance and account rows", async () => {
    mockCurrentValuation();
    mockUseSettingsContext.mockReturnValue({ settings: { baseCurrency: "USD" } } as ReturnType<
      typeof useSettingsContext
    >);
    mockUseHoldings.mockReturnValue({ holdings: [], isLoading: false } as unknown as ReturnType<
      typeof useHoldings
    >);
    mockUseValuationHistory.mockReturnValue({
      valuationHistory: [],
      isLoading: false,
      isPlaceholderData: false,
      isError: false,
    });
    mockUseQuery.mockReturnValue({ data: null, isLoading: false } as ReturnType<typeof useQuery>);
    const scope = { type: "portfolio", portfolioId: "retirement" } as const;
    render(<DashboardContent scope={scope} scopeLabel="Retirement" accountIds={["account-1"]} />);
    expect(mockUseHoldings).toHaveBeenCalledWith(scope);
    expect(mockUseCurrentValuation).toHaveBeenCalledWith(scope, { includeAccounts: true });
    expect(mockUseValuationHistory.mock.calls.at(-1)?.[1]).toEqual(scope);
    expect(vi.mocked(AccountsSummary).mock.calls.at(-1)?.[0]).toMatchObject({
      accountIds: ["account-1"],
    });
    const query = mockUseQuery.mock.calls.at(-1)?.[0];
    expect(query?.queryKey).toContain("portfolio:retirement");
    await (query?.queryFn as () => Promise<unknown>)();
    expect(calculatePerformanceSummary).toHaveBeenCalledWith(
      expect.objectContaining({ itemId: "portfolio:retirement", filter: scope }),
    );
    expect(screen.getByText("Retirement")).toBeInTheDocument();
  });

  it("keeps privacy keyboard focus and activation separate from the update hover card", async () => {
    mockCurrentValuation();
    mockUseSettingsContext.mockReturnValue({ settings: { baseCurrency: "USD" } } as ReturnType<
      typeof useSettingsContext
    >);
    mockUseHoldings.mockReturnValue({ holdings: [], isLoading: false } as unknown as ReturnType<
      typeof useHoldings
    >);
    mockUseValuationHistory.mockReturnValue({
      valuationHistory: [],
      isLoading: false,
      isPlaceholderData: false,
      isError: false,
    });
    mockUseQuery.mockReturnValue({ data: null, isLoading: false } as ReturnType<typeof useQuery>);
    render(<DashboardContent scopeLabel="All Accounts" />);
    expect(screen.queryByText("All Accounts")).not.toBeInTheDocument();

    const privacy = screen.getByRole("button", { name: "Hide Balance" });
    expect(privacy.closest("a")).toBeNull();
    // Header navigation comes before the balance controls in keyboard order.
    for (let tabs = 0; tabs < 3 && document.activeElement !== privacy; tabs++) {
      await userEvent.tab();
    }
    expect(privacy).toHaveFocus();
    await new Promise((resolve) => setTimeout(resolve, 800));
    expect(screen.queryByRole("button", { name: "Update prices" })).not.toBeInTheDocument();
    await userEvent.keyboard("{Enter}");
    expect(uiMocks.togglePrivacy).toHaveBeenCalledOnce();
    expect(screen.getByText("balance:125")).toBeInTheDocument();
  });
});
