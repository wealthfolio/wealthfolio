import { createInstance, type i18n } from "i18next";
import { I18nextProvider, initReactI18next } from "react-i18next";
import enPerformance from "@/i18n/locales/en/performance.json";
import zhPerformance from "@/i18n/locales/zh/performance.json";
import enCommon from "@/i18n/locales/en/common.json";
import enSpending from "@/i18n/locales/en/spending.json";
import zhCommon from "@/i18n/locales/zh/common.json";
import { PrivacyProvider } from "@/context/privacy-context";
import { useAccountScopeStore } from "@/lib/account-scope-store";
import { QueryKeys } from "@/lib/query-keys";
import type { Account, AccountScope, DateRange, TrackedItem } from "@/lib/types";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { StrictMode, type ReactNode } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import PerformancePage from "./performance-page";
import { MAX_PERFORMANCE_CHARTS } from "./performance-charts";
import { ALL_PORTFOLIO_ITEM } from "./performance-selection";

const mocks = vi.hoisted(() => ({
  performance: vi.fn(),
  getAccounts: vi.fn(),
  getHistoricalValuations: vi.fn(),
  settings: { timezone: "Asia/Shanghai" } as { timezone: string } | null,
  mobile: false,
  nearScreen: false,
  useRealDateRangeSelector: false,
  chartAmounts: undefined as undefined | { currency: string; isHidden: boolean },
  dateRangeChange: undefined as undefined | ((range: DateRange | undefined) => void),
}));
vi.mock("@/lib/settings-provider", () => ({
  useSettingsContext: () => ({ settings: mocks.settings }),
}));
vi.mock("@/adapters", () => ({
  getAccounts: mocks.getAccounts,
  getHistoricalValuations: mocks.getHistoricalValuations,
}));
vi.mock("@/hooks/use-portfolios", () => ({
  usePortfolios: () => ({ data: [{ id: "p", name: "Retirement" }] }),
}));
vi.mock("@/hooks/use-platform", () => ({
  useIsMobileViewport: () => mocks.mobile,
  useIsCompactTableViewport: () => mocks.mobile,
  // A selected benchmark's badge reads the platform.
  usePlatform: () => ({
    platform: null,
    isMobile: mocks.mobile,
    isDesktop: !mocks.mobile,
    isIOS: false,
    isAndroid: false,
    isMacOS: false,
    isWindows: false,
    isLinux: false,
    isWeb: true,
    isTauri: false,
  }),
}));
// The chart draws nothing measurable in jsdom; these buttons stand in for a finger
// on a date.
vi.mock("@/components/performance-chart", async (importOriginal) => {
  const actual = await importOriginal<typeof import("@/components/performance-chart")>();
  return {
    ...actual,
    PerformanceChart: (props: Parameters<typeof actual.PerformanceChart>[0]) => {
      mocks.chartAmounts = props.amounts;
      return (
        <>
          <actual.PerformanceChart {...props} />
          {["2026-01-15", "2026-02-15"].map((date) => (
            <button key={date} onClick={() => props.onScrub?.(date)}>
              {`scrub ${date}`}
            </button>
          ))}
        </>
      );
    },
  };
});
vi.mock("./hooks/use-performance-data", () => ({
  useCalculatePerformanceHistory: mocks.performance,
}));
// The realized gains card has its own tests; here it only has to be in place.
vi.mock("./realized-gains-card", () => ({
  RealizedGainsCard: ({ item }: { item: TrackedItem }) => (
    <section data-testid="realized-gains-card">Realized gains of {item.name}</section>
  ),
}));
vi.mock("./comparison-picker", () => ({
  ComparisonPicker: ({ onToggle }: { onToggle: (item: TrackedItem) => void }) => (
    <>
      <button
        onClick={() =>
          onToggle({
            id: "a",
            type: "account",
            name: "Brokerage",
            accountScope: { type: "account", accountId: "a" },
          })
        }
      >
        Toggle comparison account
      </button>
      <button
        onClick={() =>
          onToggle({
            id: "p",
            type: "account",
            name: "Retirement",
            accountScope: { type: "portfolio", portfolioId: "p" },
          })
        }
      >
        Toggle comparison portfolio
      </button>
    </>
  ),
  AddChartPicker: ({
    onAdd,
  }: {
    onAdd: (items: TrackedItem[], kind: "comparison" | "monthly") => void;
  }) => (
    <>
      <button
        onClick={() =>
          onAdd(
            [
              { id: "^GSPC", type: "symbol", name: "S&P 500" },
              {
                id: "a",
                type: "account",
                name: "Brokerage",
                accountScope: { type: "account", accountId: "a" },
              },
            ],
            "comparison",
          )
        }
      >
        Add chart
      </button>
      <button
        onClick={() =>
          onAdd(
            [
              {
                id: "a",
                type: "account",
                name: "Brokerage",
                accountScope: { type: "account", accountId: "a" },
              },
            ],
            "monthly",
          )
        }
      >
        Add monthly returns
      </button>
    </>
  ),
  AccountPicker: ({
    item,
    onSelect,
  }: {
    item: TrackedItem;
    onSelect: (item: TrackedItem) => void;
  }) => (
    <button
      onClick={() =>
        onSelect({
          id: "a",
          type: "account",
          name: "Brokerage",
          accountScope: { type: "account", accountId: "a" },
        })
      }
    >
      Change monthly account, now {item.name}
    </button>
  ),
}));
vi.mock("@wealthfolio/ui", async (importOriginal) => {
  const actual = await importOriginal<typeof import("@wealthfolio/ui")>();
  const Container = ({ children }: { children: ReactNode }) => <div>{children}</div>;
  return {
    ...actual,
    Carousel: Container,
    CarouselContent: Container,
    CarouselItem: Container,
    DateRangeSelector: (props: Parameters<typeof actual.DateRangeSelector>[0]) => {
      if (mocks.useRealDateRangeSelector) return <actual.DateRangeSelector {...props} />;
      mocks.dateRangeChange = props.onChange;
      return null;
    },
  };
});

/** Reports an element as near the screen when the test says so. */
class FakeIntersectionObserver {
  constructor(private callback: (entries: { isIntersecting: boolean }[]) => void) {}
  observe() {
    if (mocks.nearScreen) this.callback([{ isIntersecting: true }]);
  }
  disconnect() {}
}
vi.stubGlobal("IntersectionObserver", FakeIntersectionObserver);

const accounts = [
  { id: "a", name: "Brokerage", accountType: "SECURITIES", isActive: true },
  { id: "b", name: "Hidden TFSA", accountType: "SECURITIES", isActive: false },
  {
    id: "card",
    name: "Credit Card",
    accountType: "CREDIT_CARD",
    isActive: true,
  },
].map((account) => ({
  ...account,
  isArchived: false,
  currency: "USD",
})) as Account[];
const TWR_WARNING = "Some holdings are missing valuations for part of the period.";

const resultWithWarning = {
  id: ALL_PORTFOLIO_ITEM.id,
  type: "account",
  name: ALL_PORTFOLIO_ITEM.name,
  scope: { id: ALL_PORTFOLIO_ITEM.id, currency: "USD" },
  period: { startDate: "2026-01-01", endDate: "2026-03-01" },
  returns: {
    twr: { period: 0.1, annualized: 0.2, series: [{ date: "2026-01-01", value: 0 }] },
    moneyWeighted: {},
    returnOnCost: {},
  },
  attribution: {
    contributions: 0,
    distributions: 0,
    income: 0,
    realizedPnl: 0,
    unrealizedPnlChange: 0,
    fxEffect: 0,
    fees: 0,
    taxes: 0,
    residual: 0,
  },
  risk: { volatility: 0.05, maxDrawdown: -0.02 },
  dataQuality: {
    status: "partial",
    warnings: [TWR_WARNING],
    notApplicableReasons: [],
  },
};

const initialState = useAccountScopeStore.getState();

function setScope(scope: AccountScope) {
  act(() => useAccountScopeStore.getState().setScope(scope));
}

const brokerageItem: TrackedItem = {
  id: "a",
  type: "account",
  name: "Brokerage",
  accountScope: { type: "account", accountId: "a" },
};

/** A first chart saved with these items, the last one highlighted. */
function saveFirstChart(items: TrackedItem[], selectedItemId = items.at(-1)?.id ?? null) {
  localStorage.setItem("performance:selectedItems", JSON.stringify(items));
  localStorage.setItem("performance:selectedItemId", JSON.stringify(selectedItemId));
}

/** A monthly returns card, found by the account picker in its title. */
async function monthlyCard(index = 0) {
  const pickers = await screen.findAllByRole("button", { name: /^Change monthly account/ });
  return pickers[index].closest<HTMLElement>("[data-slot=card]")!;
}

function savedExtraCharts(): { id: string; kind?: string; items: TrackedItem[] }[] {
  return JSON.parse(localStorage.getItem("performance:extraCharts") ?? "[]");
}

function savedItems(): TrackedItem[] {
  return JSON.parse(localStorage.getItem("performance:selectedItems") ?? "[]");
}

function renderPage(seedAccounts = true, i18n?: i18n) {
  const client = new QueryClient({
    defaultOptions: { queries: { retry: false, staleTime: Infinity } },
  });
  if (seedAccounts) {
    client.setQueryData([QueryKeys.ACCOUNTS, false], accounts);
    client.setQueryData([QueryKeys.ACCOUNTS, true], accounts);
  }
  return {
    client,
    ...render(
      <StrictMode>
        <QueryClientProvider client={client}>
          <PrivacyProvider>
            <PerformancePage />
          </PrivacyProvider>
        </QueryClientProvider>
      </StrictMode>,
      {
        wrapper: ({ children }) =>
          i18n ? <I18nextProvider i18n={i18n}>{children}</I18nextProvider> : <>{children}</>,
      },
    ),
  };
}

describe("PerformancePage comparisons", () => {
  afterEach(() => {
    document.documentElement.removeAttribute("dir");
  });

  beforeEach(() => {
    mocks.settings = { timezone: "Asia/Shanghai" };
    mocks.mobile = false;
    mocks.nearScreen = false;
    localStorage.clear();
    useAccountScopeStore.setState(initialState, true);
    mocks.performance.mockReturnValue({
      data: [],
      isLoading: false,
      hasErrors: false,
      errorMessages: [],
    });
    mocks.getAccounts.mockResolvedValue(accounts);
  });

  it.each([false, true])(
    "opens a shortened return's full figure and leaves the risk tiles alone (phone: %s)",
    async (mobile) => {
      mocks.mobile = mobile;
      saveFirstChart([brokerageItem]);
      const huge = { period: 2196, annualized: null, series: [] };
      mocks.performance.mockReturnValue({
        data: [{ ...resultWithWarning, id: "a", returns: { twr: huge, moneyWeighted: huge } }],
        isLoading: false,
        hasErrors: false,
        errorMessages: [],
      });
      renderPage();

      const [figure] = await screen.findAllByRole("button", { name: /^\+219,600\.00%$/ });
      await userEvent.click(figure);
      expect(await screen.findByRole("dialog")).toHaveTextContent("+219,600.00%");
      // Volatility still opens the risk panel rather than a popover of its own.
      expect(screen.getByText("Volatility").closest("[aria-haspopup=dialog]")).not.toBeNull();
    },
  );

  it("opens a compared line's shortened return without choosing that line", async () => {
    const other: TrackedItem = {
      id: "b",
      type: "account",
      name: "Pension",
      accountScope: { type: "account", accountId: "b" },
    };
    saveFirstChart([brokerageItem, other], "a");
    const line = (id: string, period: number) => ({
      ...resultWithWarning,
      id,
      returns: {
        twr: { period, annualized: null, series: [] },
        moneyWeighted: { period, annualized: null, series: [] },
      },
    });
    mocks.performance.mockReturnValue({
      data: [line("a", 0.02), line("b", 2196)],
      isLoading: false,
      hasErrors: false,
      errorMessages: [],
    });
    renderPage();

    const table = await screen.findByRole("table", { name: "Compared series" });
    await userEvent.click(within(table).getByRole("button", { name: "+219,600.00%" }));
    expect(await screen.findByRole("dialog")).toHaveTextContent("+219,600.00%");
    expect(JSON.parse(localStorage.getItem("performance:selectedItemId") ?? "null")).toBe("a");
  });

  it("shows the highlighted line's range on a phone only once that line has started", async () => {
    mocks.mobile = true;
    const line = (id: string, name: string, dates: string[]) => ({
      ...resultWithWarning,
      id,
      name,
      dataQuality: { status: "ok", warnings: [], notApplicableReasons: [] },
      returns: {
        ...resultWithWarning.returns,
        twr: {
          period: 0.02,
          // Every point after the first equals the period figure, so scrubbing
          // never changes an animated figure (jsdom can't animate one).
          series: dates.map((date, index) => ({ date, value: index === 0 ? 0 : 0.02 })),
        },
      },
    });
    mocks.performance.mockReturnValue({
      data: [
        line(ALL_PORTFOLIO_ITEM.id, ALL_PORTFOLIO_ITEM.name, [
          "2026-01-01",
          "2026-01-15",
          "2026-02-15",
        ]),
        line("a", "Brokerage", ["2026-02-01", "2026-02-15", "2026-03-01"]),
      ],
      isLoading: false,
      hasErrors: false,
      errorMessages: [],
    });
    saveFirstChart([ALL_PORTFOLIO_ITEM, brokerageItem], "a");
    renderPage();
    const range = () => screen.queryByText((text) => text.includes(" – "));

    await userEvent.click(await screen.findByRole("button", { name: "scrub 2026-01-15" }));
    expect(range()).not.toBeInTheDocument();

    await userEvent.click(screen.getByRole("button", { name: "scrub 2026-02-15" }));
    expect(range()).toBeInTheDocument();
  });

  describe("monthly returns", () => {
    /** What a monthly card asked for: it passes no benchmark scope, as a comparison does. */
    const monthlyRequests = () =>
      mocks.performance.mock.calls
        .map(([request]) => request)
        .filter((request) => !("benchmarkScope" in request));

    beforeEach(() => {
      mocks.nearScreen = true;
      mocks.performance.mockClear();
    });

    it("start as a card of All Portfolio's months, below the comparison", async () => {
      renderPage();

      const card = await monthlyCard();
      expect(card).toHaveTextContent("Change monthly account, now All Portfolio");
      expect(card).toHaveTextContent("Monthly returns · Full history · Time-weighted");
      expect(monthlyRequests().at(-1)).toMatchObject({
        selectedItems: [{ id: ALL_PORTFOLIO_ITEM.id }],
        dateRange: undefined,
      });
      expect(screen.getAllByRole("button", { name: "Toggle comparison account" })).toHaveLength(1);
    });

    it("are followed by All Portfolio's realized gains", async () => {
      renderPage();

      const card = await monthlyCard();
      const realized = screen.getByTestId("realized-gains-card");
      expect(realized).toHaveTextContent("Realized gains of All Portfolio");
      expect(
        card.compareDocumentPosition(realized) & Node.DOCUMENT_POSITION_FOLLOWING,
      ).toBeTruthy();
    });

    it("ask for nothing while far from the screen", async () => {
      mocks.nearScreen = false;
      renderPage();

      await monthlyCard();
      expect(monthlyRequests()).toEqual([]);
    });

    it("wait for the accounts before asking for a saved account's history", async () => {
      let resolveAccounts!: (value: Account[]) => void;
      mocks.getAccounts.mockReturnValue(
        new Promise<Account[]>((resolve) => {
          resolveAccounts = resolve;
        }),
      );
      const deleted: TrackedItem = {
        id: "deleted",
        type: "account",
        name: "Deleted",
        accountScope: { type: "account", accountId: "deleted" },
      };
      localStorage.setItem(
        "performance:extraCharts",
        JSON.stringify([{ id: "m", kind: "monthly", items: [deleted], selectedItemId: null }]),
      );
      renderPage(false);

      await monthlyCard();
      expect(monthlyRequests()).toEqual([]);
      await act(async () => resolveAccounts(accounts));

      await waitFor(() => expect(monthlyRequests().length).toBeGreaterThan(0));
      for (const request of monthlyRequests()) {
        expect(request.selectedItems).not.toContainEqual(deleted);
      }
    });

    it("still load when the accounts fail to load, so their own error and retry show", async () => {
      mocks.getAccounts.mockRejectedValue(new Error("offline"));
      renderPage(false);

      await monthlyCard();
      await waitFor(() =>
        expect(monthlyRequests().at(-1)).toMatchObject({
          selectedItems: [{ id: ALL_PORTFOLIO_ITEM.id }],
        }),
      );
    });

    it("change their account from their own title, and leave the comparison alone", async () => {
      saveFirstChart([ALL_PORTFOLIO_ITEM]);
      renderPage();

      await userEvent.click(await screen.findByRole("button", { name: /^Change monthly account/ }));

      expect(await monthlyCard()).toHaveTextContent("Change monthly account, now Brokerage");
      expect(monthlyRequests().at(-1)).toMatchObject({ selectedItems: [{ id: "a" }] });
      expect(savedExtraCharts()[0]).toMatchObject({ kind: "monthly", items: [brokerageItem] });
      expect(savedItems()).toEqual([ALL_PORTFOLIO_ITEM]);
    });

    it.each(["twr", "irr"])(
      "keep the full history and time-weighted returns with the %s method, whatever the dates",
      async (defaultReturnMetric) => {
        mocks.settings = {
          timezone: "Asia/Shanghai",
          defaultReturnMetric,
        } as unknown as typeof mocks.settings;
        renderPage();
        await monthlyCard();

        act(() =>
          mocks.dateRangeChange?.({ from: new Date(2026, 0, 5), to: new Date(2026, 1, 5) }),
        );

        expect(await monthlyCard()).toHaveTextContent("Full history · Time-weighted");
        expect(monthlyRequests().length).toBeGreaterThan(0);
        for (const request of monthlyRequests()) expect(request.dateRange).toBeUndefined();
        const pageRequest = mocks.performance.mock.calls
          .map(([request]) => request)
          .filter((request) => "benchmarkScope" in request)
          .at(-1);
        expect(pageRequest.dateRange.from).toEqual(new Date(2026, 0, 5));
      },
    );

    it("add a card of the picked account from the add button", async () => {
      HTMLElement.prototype.scrollIntoView = vi.fn();
      renderPage();

      await userEvent.click(screen.getByRole("button", { name: "Add monthly returns" }));

      expect(savedExtraCharts().at(-1)).toMatchObject({ kind: "monthly", items: [brokerageItem] });
      expect(await monthlyCard(1)).toHaveTextContent("Change monthly account, now Brokerage");
    });

    it("stay monthly when moved to the first place, and ask for no comparison there", async () => {
      // A comparison of Brokerage, then All Portfolio's monthly returns and realized gains.
      saveFirstChart([brokerageItem]);
      renderPage();
      await monthlyCard();
      mocks.performance.mockClear();

      await userEvent.click(screen.getAllByRole("button", { name: "Chart actions" })[1]);
      await userEvent.click(await screen.findByRole("menuitem", { name: "Move up" }));

      expect(JSON.parse(localStorage.getItem("performance:firstCard")!)).toMatchObject({
        kind: "monthly",
      });
      expect(savedItems()).toEqual([ALL_PORTFOLIO_ITEM]);
      expect(savedExtraCharts()).toMatchObject([
        { kind: "comparison", items: [brokerageItem] },
        { kind: "realized", items: [ALL_PORTFOLIO_ITEM] },
      ]);
      expect(await monthlyCard()).toBeInTheDocument();
      const comparisons = mocks.performance.mock.calls
        .map(([request]) => request)
        .filter((request) => "benchmarkScope" in request && request.selectedItems.length > 0);
      // The first place asks for no comparison of the monthly card's account.
      for (const request of comparisons) {
        expect(request.selectedItems).not.toContainEqual(ALL_PORTFOLIO_ITEM);
      }
      expect(comparisons.at(-1).selectedItems).toEqual([brokerageItem]);
    });
  });

  it("labels a selected benchmark by the method shown, with the other as its second figure", async () => {
    // Money-weighted chosen: the benchmark replays the portfolio's deposits.
    mocks.settings = {
      timezone: "Asia/Shanghai",
      defaultReturnMetric: "irr",
    } as unknown as typeof mocks.settings;
    const benchmark: TrackedItem = { id: "SPY", type: "symbol", name: "SPY" };
    localStorage.setItem(
      "performance:selectedItems",
      JSON.stringify([ALL_PORTFOLIO_ITEM, benchmark]),
    );
    localStorage.setItem("performance:selectedItemId", JSON.stringify("SPY"));
    const curve = [
      { date: "2026-01-01", value: 0 },
      { date: "2026-03-01", value: 0.02 },
    ];
    mocks.performance.mockReturnValue({
      data: [
        resultWithWarning,
        {
          ...resultWithWarning,
          id: "SPY",
          type: "symbol",
          name: "SPY",
          scope: { id: "SPY", currency: "USD" },
          returns: {
            twr: { period: 0.05, series: curve },
            moneyWeighted: { period: 0.02, series: curve },
            returnOnCost: {},
          },
        },
      ],
      isLoading: false,
      hasErrors: false,
      errorMessages: [],
    });
    renderPage();

    expect(
      await screen.findByText(enPerformance.metric.benchmark_money_weighted_short),
    ).toBeVisible();
    expect(screen.getByText(enPerformance.metric.price_return)).toBeVisible();
  });

  it("shows a benchmark that replayed no deposits as its price return only", async () => {
    // No scope to replay: both views are the price return.
    mocks.settings = {
      timezone: "Asia/Shanghai",
      defaultReturnMetric: "irr",
    } as unknown as typeof mocks.settings;
    const benchmark: TrackedItem = { id: "SPY", type: "symbol", name: "SPY" };
    localStorage.setItem("performance:selectedItems", JSON.stringify([benchmark]));
    localStorage.setItem("performance:selectedItemId", JSON.stringify("SPY"));
    const curve = [
      { date: "2026-01-01", value: 0 },
      { date: "2026-03-01", value: 0.05 },
    ];
    mocks.performance.mockReturnValue({
      data: [
        {
          ...resultWithWarning,
          id: "SPY",
          type: "symbol",
          name: "SPY",
          scope: { id: "SPY", currency: "USD" },
          returns: {
            twr: { period: 0.05, series: curve },
            moneyWeighted: { period: 0.05, series: curve },
            returnOnCost: {},
          },
        },
      ],
      isLoading: false,
      hasErrors: false,
      errorMessages: [],
    });
    renderPage();

    expect(await screen.findByText(enPerformance.metric.price_return_short)).toBeVisible();
    expect(screen.queryByText(enPerformance.metric.benchmark_money_weighted)).toBeNull();
    expect(screen.queryByText(enPerformance.metric.benchmark_money_weighted_short)).toBeNull();
  });

  it("says why a benchmark could not replay the selected scope's deposits", async () => {
    // Money-weighted chosen, but the portfolio has no money-weighted return
    // to replay: the benchmark shows its price return and says why the
    // figure with your deposits is missing.
    mocks.settings = {
      timezone: "Asia/Shanghai",
      defaultReturnMetric: "irr",
    } as unknown as typeof mocks.settings;
    const benchmark: TrackedItem = { id: "SPY", type: "symbol", name: "SPY" };
    localStorage.setItem(
      "performance:selectedItems",
      JSON.stringify([ALL_PORTFOLIO_ITEM, benchmark]),
    );
    localStorage.setItem("performance:selectedItemId", JSON.stringify("SPY"));
    const curve = [
      { date: "2026-01-01", value: 0 },
      { date: "2026-03-01", value: 0.05 },
    ];
    mocks.performance.mockReturnValue({
      data: [
        resultWithWarning,
        {
          ...resultWithWarning,
          id: "SPY",
          type: "symbol",
          name: "SPY",
          scope: { id: "SPY", currency: "USD" },
          returns: {
            twr: { period: 0.05, series: curve },
            moneyWeighted: { unavailableReasonCode: "BENCHMARK_REPLAY_UNAVAILABLE" },
            returnOnCost: {},
          },
        },
      ],
      isLoading: false,
      hasErrors: false,
      errorMessages: [],
    });
    renderPage();

    expect(await screen.findByText(enPerformance.metric.price_return_short)).toBeVisible();
    const note = screen.getByRole("button", {
      name: `Calculation note for ${enPerformance.metric.benchmark_money_weighted}`,
    });
    await userEvent.click(note);
    expect(
      await screen.findByText(enPerformance.return_view.reason.benchmark_replay),
    ).toBeInTheDocument();
  });

  it("lists the selected item as not plotted when only a benchmark has a line", async () => {
    // A mixed portfolio over its full history has a return but no curve: the
    // benchmark is still drawn, and the portfolio is named as not plotted
    // rather than left out without a word.
    const benchmark: TrackedItem = { id: "SPY", type: "symbol", name: "SPY" };
    localStorage.setItem(
      "performance:selectedItems",
      JSON.stringify([ALL_PORTFOLIO_ITEM, benchmark]),
    );
    localStorage.setItem("performance:selectedItemId", JSON.stringify(ALL_PORTFOLIO_ITEM.id));
    const curve = [
      { date: "2026-01-01", value: 0 },
      { date: "2026-03-01", value: 0.05 },
    ];
    mocks.performance.mockReturnValue({
      data: [
        {
          ...resultWithWarning,
          returns: {
            twr: { unavailableReasonCode: "MIXED_TWR_NOT_APPLICABLE" },
            moneyWeighted: { unavailableReasonCode: "MIXED_MONEY_WEIGHTED_NOT_APPLICABLE" },
            returnOnCost: { period: 0.2, series: [] },
          },
        },
        {
          ...resultWithWarning,
          id: "SPY",
          type: "symbol",
          name: "SPY",
          scope: { id: "SPY", currency: "USD" },
          returns: {
            twr: { period: 0.05, series: curve },
            moneyWeighted: { period: 0.05, series: curve },
            returnOnCost: {},
          },
        },
      ],
      isLoading: false,
      hasErrors: false,
      errorMessages: [],
    });
    renderPage();

    expect(
      await screen.findByText(
        enPerformance.comparison_notice.not_plotted_count_one.replace("{{count}}", "1"),
      ),
    ).toBeVisible();
    expect(screen.getAllByText(enPerformance.empty.no_curve).length).toBeGreaterThan(0);
  });

  it("asks benchmarks to replay deposits only when money-weighted is chosen", async () => {
    const benchmark: TrackedItem = { id: "SPY", type: "symbol", name: "SPY" };
    localStorage.setItem(
      "performance:selectedItems",
      JSON.stringify([ALL_PORTFOLIO_ITEM, benchmark]),
    );
    mocks.settings = {
      timezone: "Asia/Shanghai",
      defaultReturnMetric: "twr",
    } as unknown as typeof mocks.settings;
    const first = renderPage();
    await screen.findAllByText(ALL_PORTFOLIO_ITEM.name);
    expect(mocks.performance).toHaveBeenLastCalledWith(
      expect.objectContaining({ benchmarkScope: undefined }),
    );
    first.unmount();

    mocks.settings = {
      timezone: "Asia/Shanghai",
      defaultReturnMetric: "irr",
    } as unknown as typeof mocks.settings;
    renderPage();
    await screen.findAllByText(ALL_PORTFOLIO_ITEM.name);
    expect(mocks.performance).toHaveBeenLastCalledWith(
      expect.objectContaining({ benchmarkScope: expect.anything() }),
    );
  });

  it("starts benchmarks on the highlighted account's first day, time-weighted too", async () => {
    mocks.settings = {
      timezone: "Asia/Shanghai",
      defaultReturnMetric: "twr",
    } as unknown as typeof mocks.settings;
    const tfsa: TrackedItem = { id: "a", type: "account", name: "TFSA" };
    const rrsp: TrackedItem = { id: "b", type: "account", name: "RRSP" };
    const benchmark: TrackedItem = { id: "SPY", type: "symbol", name: "SPY" };
    saveFirstChart([tfsa, rrsp, benchmark], "b");
    renderPage();
    await screen.findAllByText("RRSP");

    expect(mocks.performance).toHaveBeenLastCalledWith(
      expect.objectContaining({ benchmarkScope: undefined, benchmarkStartItemId: "b" }),
    );
  });

  it("updates the default range when settings arrive after the initial render", async () => {
    vi.useFakeTimers({ toFake: ["Date"] });
    vi.setSystemTime(new Date("2026-12-31T16:30:00Z"));
    mocks.settings = null;
    const { rerender, client } = renderPage();
    mocks.settings = { timezone: "Asia/Shanghai" };
    rerender(
      <StrictMode>
        <QueryClientProvider client={client}>
          <PrivacyProvider>
            <PerformancePage />
          </PrivacyProvider>
        </QueryClientProvider>
      </StrictMode>,
    );
    expect(mocks.performance).toHaveBeenLastCalledWith(
      expect.objectContaining({
        dateRange: { from: new Date(2026, 0, 1), to: new Date(2027, 0, 1) },
      }),
    );
    vi.useRealTimers();
  });

  it("keeps the page's own comparison when an account is picked on another page", async () => {
    renderPage();
    setScope({ type: "account", accountId: "a" });
    await screen.findAllByRole("button", { name: "Chart actions" });
    expect(savedItems().some((item) => item.id === "a")).toBe(false);
    expect(mocks.performance).toHaveBeenLastCalledWith(
      expect.objectContaining({ selectedItems: [ALL_PORTFOLIO_ITEM] }),
    );
  });

  it("retains and requests a saved hidden account", async () => {
    saveFirstChart([
      ALL_PORTFOLIO_ITEM,
      {
        id: "b",
        type: "account",
        name: "Hidden TFSA",
        accountScope: { type: "account", accountId: "b" },
      },
    ]);
    renderPage();
    await waitFor(() =>
      expect(savedItems().map((item) => item.id)).toEqual([ALL_PORTFOLIO_ITEM.id, "b"]),
    );
    expect(mocks.performance).toHaveBeenLastCalledWith(
      expect.objectContaining({ selectedItems: savedItems() }),
    );
    expect(JSON.parse(localStorage.getItem("performance:selectedItemId")!)).toBe("b");
  });

  it("preserves saved comparisons when the account inventory fails to load", async () => {
    const selected: TrackedItem = {
      id: "b",
      type: "account",
      name: "Hidden TFSA",
      accountScope: { type: "account", accountId: "b" },
    };
    localStorage.setItem("performance:selectedItems", JSON.stringify([selected]));
    localStorage.setItem("performance:selectedItemId", JSON.stringify("b"));
    mocks.getAccounts.mockRejectedValue(new Error("offline"));
    const { client } = renderPage(false);
    await waitFor(() =>
      expect(client.getQueryState([QueryKeys.ACCOUNTS, true])?.status).toBe("error"),
    );
    expect(savedItems()).toEqual([selected]);
    expect(JSON.parse(localStorage.getItem("performance:selectedItemId")!)).toBe("b");
  });

  it("removes a saved multi-account comparison after a member is deleted, including on remount", async () => {
    const deletedScope: TrackedItem = {
      id: "accounts:a,deleted",
      type: "account",
      name: "Brokerage + Deleted",
      accountScope: { type: "accounts", accountIds: ["a", "deleted"] },
    };
    localStorage.setItem(
      "performance:selectedItems",
      JSON.stringify([ALL_PORTFOLIO_ITEM, deletedScope]),
    );
    localStorage.setItem("performance:selectedItemId", JSON.stringify(deletedScope.id));
    const page = renderPage();
    await waitFor(() => expect(savedItems()).toEqual([ALL_PORTFOLIO_ITEM]));
    expect(JSON.parse(localStorage.getItem("performance:selectedItemId")!)).toBeNull();
    expect(mocks.performance).toHaveBeenLastCalledWith(
      expect.objectContaining({ selectedItems: [ALL_PORTFOLIO_ITEM] }),
    );
    page.unmount();
    renderPage();
    expect(savedItems()).toEqual([ALL_PORTFOLIO_ITEM]);
  });

  it("prunes a deleted member before requesting performance after inventory refresh", async () => {
    saveFirstChart([
      ALL_PORTFOLIO_ITEM,
      {
        id: "accounts:a,b",
        type: "account",
        name: "Brokerage + Hidden TFSA",
        accountScope: { type: "accounts", accountIds: ["a", "b"] },
      },
    ]);
    const { client } = renderPage();
    await waitFor(() => expect(savedItems().at(-1)?.id).toBe("accounts:a,b"));
    mocks.performance.mockClear();
    act(() =>
      client.setQueryData(
        [QueryKeys.ACCOUNTS, true],
        accounts.filter((account) => account.id !== "b"),
      ),
    );
    await waitFor(() => expect(savedItems()).toEqual([ALL_PORTFOLIO_ITEM]));
    for (const [request] of mocks.performance.mock.calls) {
      expect(request.selectedItems).toEqual([ALL_PORTFOLIO_ITEM]);
    }
    expect(JSON.parse(localStorage.getItem("performance:selectedItemId")!)).toBeNull();
  });

  it("keeps archived members for the backend to filter rather than treating them as deleted", async () => {
    saveFirstChart([
      ALL_PORTFOLIO_ITEM,
      {
        id: "accounts:a,b",
        type: "account",
        name: "Brokerage + Hidden TFSA",
        accountScope: { type: "accounts", accountIds: ["a", "b"] },
      },
    ]);
    const { client } = renderPage();
    await waitFor(() => expect(savedItems().at(-1)?.id).toBe("accounts:a,b"));
    const before = savedItems();
    act(() =>
      client.setQueryData(
        [QueryKeys.ACCOUNTS, true],
        accounts.map((account) => ({
          ...account,
          isArchived: account.id === "b",
        })),
      ),
    );
    await waitFor(() =>
      expect(mocks.performance).toHaveBeenLastCalledWith(
        expect.objectContaining({ selectedItems: before }),
      ),
    );
    expect(savedItems()).toEqual(before);
  });

  it("keeps a comparison badge's select and remove buttons apart", async () => {
    saveFirstChart([ALL_PORTFOLIO_ITEM, brokerageItem]);
    renderPage();
    await waitFor(() => expect(savedItems().some((item) => item.id === "a")).toBe(true));

    for (const badge of document.querySelectorAll("[data-slot='badge']")) {
      expect(badge).not.toHaveAttribute("role", "button");
      for (const control of badge.querySelectorAll("button")) {
        expect(control.querySelector("button")).toBeNull();
      }
    }

    const [select] = screen.getAllByRole("button", {
      name: new RegExp(`^${ALL_PORTFOLIO_ITEM.name}`),
    });
    expect(select).toHaveAttribute("aria-pressed", "false");
    select.focus();
    await userEvent.keyboard("{Enter}");
    expect(
      screen.getAllByRole("button", {
        name: new RegExp(`^${ALL_PORTFOLIO_ITEM.name}`),
      })[0],
    ).toHaveAttribute("aria-pressed", "true");
  });

  it("opens the TWR calculation notes from the desktop strip warning icon", async () => {
    mocks.performance.mockReturnValue({
      data: [resultWithWarning],
      isLoading: false,
      hasErrors: false,
      errorMessages: [],
      displayDateRange: "",
    });
    renderPage();
    const trigger = await screen.findByRole("button", {
      name: /calculation note for/i,
    });
    expect(screen.queryByText(TWR_WARNING)).toBeNull();
    await userEvent.click(trigger);
    expect(await screen.findByText(TWR_WARNING)).toBeInTheDocument();
  });

  it("lists each line's Sharpe ratio, and opens the risk details from a risk tile", async () => {
    const line = (id: string, name: string, risk: Record<string, unknown>) => ({
      ...resultWithWarning,
      id,
      name,
      dataQuality: { status: "ok", warnings: [], notApplicableReasons: [] },
      risk,
    });
    mocks.performance.mockReturnValue({
      data: [
        line(ALL_PORTFOLIO_ITEM.id, ALL_PORTFOLIO_ITEM.name, {
          volatility: 0.1067,
          maxDrawdown: -0.0668,
          peakDate: "2025-03-03",
          troughDate: "2025-04-08",
          recoveryDate: "2025-07-21",
          drawdownDurationDays: 140,
          sharpeRatio: 1.156,
          sortinoRatio: 1.71,
          calmarRatio: 1.846,
        }),
        // Under a year of history: the engine sends no ratio.
        line("a", "Brokerage", {
          volatility: 0.2,
          maxDrawdown: -0.3,
          peakDate: "2026-01-10",
          troughDate: "2026-02-10",
          recoveryDate: null,
          drawdownDurationDays: 31,
          sharpeUnavailableReason: "UNDER_A_YEAR",
        }),
      ],
      isLoading: false,
      hasErrors: false,
      errorMessages: [],
      displayDateRange: "",
    });
    saveFirstChart([ALL_PORTFOLIO_ITEM, brokerageItem], ALL_PORTFOLIO_ITEM.id);
    renderPage();

    const table = await screen.findByRole("table", { name: "Compared series" });
    const sharpeHeader = within(table).getByRole("columnheader", { name: /^Sharpe/ });
    await userEvent.click(
      within(sharpeHeader).getByRole("button", { name: "More info about Sharpe" }),
    );
    expect(await screen.findByText(/^Sharpe ratio: the yearly time-weighted/)).toBeInTheDocument();
    await userEvent.keyboard("{Escape}");
    const [portfolioRow, brokerageRow] = within(table).getAllByRole("row").slice(1);
    expect(within(portfolioRow).getByText("1.16")).toBeInTheDocument();
    expect(within(brokerageRow).getByText("N/A")).toBeInTheDocument();
    expect(within(brokerageRow).getByTitle("Needs a year of history")).toBeInTheDocument();

    expect(screen.queryByRole("dialog")).toBeNull();
    await userEvent.click(screen.getByRole("button", { name: "Volatility" }));
    const panel = await screen.findByRole("dialog", { name: "Risk" });
    expect(within(panel).getByText("1.16")).toBeInTheDocument();
    expect(within(panel).getByText("1.71")).toBeInTheDocument();
    expect(within(panel).getByText("1.85")).toBeInTheDocument();
    // The fall and the climb back, each with its days.
    expect(within(panel).getByText("Mar 3, 2025")).toBeInTheDocument();
    expect(within(panel).getByText("Apr 8, 2025")).toBeInTheDocument();
    expect(within(panel).getByText("Jul 21, 2025")).toBeInTheDocument();
    expect(within(panel).getByText("36 days")).toBeInTheDocument();
    expect(within(panel).getByText("104 days")).toBeInTheDocument();
    expect(within(panel).getByRole("group", { name: "Risk-free rate" })).toHaveTextContent(
      "0% yearly",
    );
  });

  it("measures Sharpe above the risk-free rate set, and draws its line from the rate", async () => {
    mocks.settings = {
      timezone: "Asia/Shanghai",
      riskFreeRatePercent: "6.5",
    } as unknown as typeof mocks.settings;
    const line = (id: string, name: string, risk: Record<string, unknown>) => ({
      ...resultWithWarning,
      id,
      name,
      dataQuality: { status: "ok", warnings: [], notApplicableReasons: [] },
      risk,
    });
    // Both lines return 20% a year: Sharpe is (20% - 6.5%) over each volatility.
    mocks.performance.mockReturnValue({
      data: [
        line(ALL_PORTFOLIO_ITEM.id, ALL_PORTFOLIO_ITEM.name, {
          volatility: 0.1,
          maxDrawdown: -0.05,
          sharpeRatio: 1.35,
          sortinoRatio: 2.1,
          calmarRatio: 4,
          riskFreeRate: 0.065,
        }),
        line("a", "Brokerage", {
          volatility: 0.2,
          maxDrawdown: -0.1,
          sharpeRatio: 0.675,
          sortinoRatio: 1,
          calmarRatio: 2,
          riskFreeRate: 0.065,
        }),
      ],
      isLoading: false,
      hasErrors: false,
      errorMessages: [],
      displayDateRange: "",
    });
    saveFirstChart([ALL_PORTFOLIO_ITEM, brokerageItem], ALL_PORTFOLIO_ITEM.id);
    renderPage();

    const table = await screen.findByRole("table", { name: "Compared series" });
    const sharpeHeader = within(table).getByRole("columnheader", { name: /^Sharpe/ });
    await userEvent.click(
      within(sharpeHeader).getByRole("button", { name: "More info about Sharpe" }),
    );
    expect(
      await screen.findByText(
        /less the risk-free rate of 6\.50%, divided by the yearly volatility/,
      ),
    ).toBeInTheDocument();
    await userEvent.keyboard("{Escape}");

    await userEvent.click(screen.getByRole("button", { name: "Volatility" }));
    const panel = await screen.findByRole("dialog", { name: "Risk" });
    expect(
      within(panel).getByText("Yearly return above the risk-free rate for each 1% of volatility"),
    ).toBeInTheDocument();
    expect(
      within(panel).getByText("Counts only the shortfalls below the risk-free rate"),
    ).toBeInTheDocument();
    expect(within(panel).getByRole("group", { name: "Risk-free rate" })).toHaveTextContent(
      "6.5% yearly",
    );
    expect(panel.querySelector('[aria-busy="true"]')).toBeNull();

    // The dashed line starts above the zero line, at 6.5%, and passes through
    // the dot of the line being read: its slope is that line's Sharpe.
    const [, zeroLine, sharpeLine] = Array.from(panel.querySelectorAll("svg line"));
    const at = (element: Element, name: string) => Number(element.getAttribute(name));
    expect(at(sharpeLine, "x1")).toBe(0);
    expect(at(sharpeLine, "y1")).toBeLessThan(at(zeroLine, "y1"));
    const dot = within(panel).getByRole("button", { name: /^All Portfolio:/ });
    const dotX = parseFloat(dot.style.left);
    const dotY = parseFloat(dot.style.top);
    const cross =
      (at(sharpeLine, "x2") - at(sharpeLine, "x1")) * (dotY - at(sharpeLine, "y1")) -
      (at(sharpeLine, "y2") - at(sharpeLine, "y1")) * (dotX - at(sharpeLine, "x1"));
    expect(Math.abs(cross)).toBeLessThan(1e-6);
  });

  describe("just after a change of rate", () => {
    const line = (id: string, name: string, risk: Record<string, unknown>) => ({
      ...resultWithWarning,
      id,
      name,
      dataQuality: { status: "ok", warnings: [], notApplicableReasons: [] },
      risk: { volatility: 0.1, maxDrawdown: -0.05, calmarRatio: 4, ...risk },
    });
    const showRead = (rate: number | undefined) =>
      mocks.performance.mockReturnValue({
        data: [
          line(ALL_PORTFOLIO_ITEM.id, ALL_PORTFOLIO_ITEM.name, {
            sharpeRatio: 1.35,
            sortinoRatio: 2.1,
            riskFreeRate: rate,
          }),
          line("a", "Brokerage", { volatility: 0.2, sharpeRatio: 0.675, riskFreeRate: rate }),
        ],
        isLoading: false,
        hasErrors: false,
        errorMessages: [],
        displayDateRange: "",
      });
    const saveRate = (percent: string) => {
      mocks.settings = {
        timezone: "Asia/Shanghai",
        riskFreeRatePercent: percent,
      } as unknown as typeof mocks.settings;
    };
    async function openRisk() {
      saveFirstChart([ALL_PORTFOLIO_ITEM, brokerageItem], ALL_PORTFOLIO_ITEM.id);
      renderPage();
      await userEvent.click(await screen.findByRole("button", { name: "Volatility" }));
      return screen.findByRole("dialog", { name: "Risk" });
    }

    it("dims the map, Sharpe and Sortino measured against the rate before it", async () => {
      // Saved as 4% a moment ago; the lines still show what was read at 6.5%.
      saveRate("4");
      showRead(0.065);
      const panel = await openRisk();

      expect(within(panel).getByRole("group", { name: "Risk-free rate" })).toHaveTextContent(
        "4% yearly",
      );
      const busy = [...panel.querySelectorAll('[aria-busy="true"]')];
      expect(busy).toHaveLength(3);
      expect(busy[0]).toHaveTextContent("More volatility");
      expect(busy[1]).toHaveTextContent("1.35");
      expect(busy[2]).toHaveTextContent("2.10");
      // A dot's figures too, in its popup outside the map.
      await userEvent.click(within(panel).getByRole("button", { name: /^Brokerage: / }));
      const popup = await screen.findByRole("dialog", { name: "Brokerage" });
      expect(within(popup).getByText("0.68").closest('[aria-busy="true"]')).not.toBeNull();
    });

    // A benchmark in another currency has ratios without a rate, and none
    // with one, even 0%.
    it.each([
      ["a fixed 0% over none", "0", undefined],
      ["none over a fixed 0%", "", 0],
    ])("tells %s apart", async (_case, percent, rate) => {
      saveRate(percent);
      showRead(rate);
      const panel = await openRisk();

      expect(panel.querySelectorAll('[aria-busy="true"]')).toHaveLength(3);
    });
  });

  it("compares no Sharpe read before the rate changed with one read after", async () => {
    const line = (id: string, name: string, risk: Record<string, unknown>) => ({
      ...resultWithWarning,
      id,
      name,
      dataQuality: { status: "ok", warnings: [], notApplicableReasons: [] },
      risk,
    });
    // The portfolio is read again under 6.5%; the account still shows its
    // result from before, at 0%.
    mocks.performance.mockReturnValue({
      data: [
        line(ALL_PORTFOLIO_ITEM.id, ALL_PORTFOLIO_ITEM.name, {
          volatility: 0.1,
          maxDrawdown: -0.05,
          sharpeRatio: 1.35,
          sortinoRatio: 2.1,
          calmarRatio: 4,
          riskFreeRate: 0.065,
        }),
        line("a", "Brokerage", {
          volatility: 0.2,
          maxDrawdown: -0.1,
          sharpeRatio: 1,
          sortinoRatio: 1.5,
          calmarRatio: 2,
        }),
      ],
      isLoading: false,
      hasErrors: false,
      errorMessages: [],
      displayDateRange: "",
    });
    saveFirstChart([ALL_PORTFOLIO_ITEM, brokerageItem], ALL_PORTFOLIO_ITEM.id);
    renderPage();

    const table = await screen.findByRole("table", { name: "Compared series" });
    const [portfolioRow, brokerageRow] = within(table).getAllByRole("row").slice(1);
    expect(within(portfolioRow).getByText("1.35")).toBeInTheDocument();
    expect(within(brokerageRow).queryByText("1.00")).toBeNull();
    expect(within(brokerageRow).getByText("N/A")).toBeInTheDocument();

    await userEvent.click(screen.getByRole("button", { name: "Volatility" }));
    const panel = await screen.findByRole("dialog", { name: "Risk" });
    // No map with a single comparable dot, no Sharpe or Sortino for the
    // account, and its Calmar, which has no rate in it, still listed.
    expect(within(panel).queryByRole("button", { name: /^Brokerage:/ })).toBeNull();
    expect(within(panel).queryByText("1.00")).toBeNull();
    expect(within(panel).queryByText("1.50")).toBeNull();
    expect(within(panel).getByText("2.00")).toBeInTheDocument();
  });

  it.each([
    ["has no risk figures", {}],
    ["has no result", null],
  ])("follows the measured lines' rate when the line being read %s", async (_case, risk) => {
    const line = (id: string, name: string, lineRisk: Record<string, unknown> | null) => ({
      ...resultWithWarning,
      id,
      name,
      dataQuality: { status: "ok", warnings: [], notApplicableReasons: [] },
      risk: lineRisk,
    });
    mocks.performance.mockReturnValue({
      data: [
        risk === null ? null : line(ALL_PORTFOLIO_ITEM.id, ALL_PORTFOLIO_ITEM.name, risk),
        line("a", "Brokerage", {
          volatility: 0.1,
          maxDrawdown: -0.05,
          sharpeRatio: 1.37,
          riskFreeRate: 0.065,
        }),
      ],
      isLoading: false,
      hasErrors: false,
      errorMessages: [],
      displayDateRange: "",
    });
    saveFirstChart([ALL_PORTFOLIO_ITEM, brokerageItem], ALL_PORTFOLIO_ITEM.id);
    renderPage();

    const table = await screen.findByRole("table", { name: "Compared series" });
    const brokerageRow = within(table)
      .getAllByRole("row")
      .find((row) => within(row).queryByText("Brokerage"));
    expect(within(brokerageRow!).getByText("1.37")).toBeInTheDocument();
    const sharpeHeader = within(table).getByRole("columnheader", { name: /^Sharpe/ });
    await userEvent.click(
      within(sharpeHeader).getByRole("button", { name: "More info about Sharpe" }),
    );
    expect(await screen.findByText(/less the risk-free rate of 6\.50%/)).toBeInTheDocument();
  });

  it("follows a comparison's rate when it has a Sortino but no Sharpe", async () => {
    // The line being read has no risk figures (a mixed portfolio). The
    // account's value did not move: no volatility, so no Sharpe, and every
    // period fell short of its share of 6.5%, so a negative Sortino.
    mocks.performance.mockReturnValue({
      data: [
        {
          ...resultWithWarning,
          dataQuality: { status: "ok", warnings: [], notApplicableReasons: [] },
          risk: {},
        },
        {
          ...resultWithWarning,
          id: "a",
          name: "Brokerage",
          dataQuality: { status: "ok", warnings: [], notApplicableReasons: [] },
          returns: {
            twr: { period: 0, annualized: 0, series: [{ date: "2026-01-01", value: 0 }] },
            moneyWeighted: {},
            returnOnCost: {},
          },
          risk: {
            volatility: 0,
            maxDrawdown: 0,
            sharpeUnavailableReason: "NO_VOLATILITY",
            sortinoRatio: -2.5,
            periodCount: 365,
            riskFreeRate: 0.065,
          },
        },
      ],
      isLoading: false,
      hasErrors: false,
      errorMessages: [],
      displayDateRange: "",
    });
    saveFirstChart([ALL_PORTFOLIO_ITEM, brokerageItem], ALL_PORTFOLIO_ITEM.id);
    renderPage();

    await userEvent.click(await screen.findByRole("button", { name: "Volatility" }));
    const panel = await screen.findByRole("dialog", { name: "Risk" });
    expect(within(panel).getByText(/-2\.50/)).toBeInTheDocument();
    expect(
      within(panel).getByText("Counts only the shortfalls below the risk-free rate"),
    ).toBeInTheDocument();
  });

  describe("a benchmark in another currency", () => {
    const benchmark: TrackedItem = { id: "EWG", type: "symbol", name: "EWG" };
    const line = (
      id: string,
      type: string,
      name: string,
      currency: string,
      risk: Record<string, unknown>,
    ) => ({
      ...resultWithWarning,
      id,
      type,
      name,
      scope: { id, currency },
      dataQuality: { status: "ok", warnings: [], notApplicableReasons: [] },
      risk,
    });
    const foreign = line("EWG", "symbol", "EWG", "EUR", {
      volatility: 0.2,
      maxDrawdown: -0.3,
      calmarRatio: 0.5,
      periodCount: 365,
      riskFreeRate: 0.065,
      sharpeUnavailableReason: "OTHER_CURRENCY",
      sortinoUnavailableReason: "OTHER_CURRENCY",
    });
    const reasonsIn = (table: HTMLElement, name: string) =>
      within(
        within(table)
          .getAllByRole("row")
          .find((row) => within(row).queryByText(name))!,
      )
        .getAllByRole("cell")
        .map((cell) => cell.getAttribute("title"))
        .filter(Boolean);

    it("says why it has no Sharpe when the line being read has no risk figures", async () => {
      mocks.performance.mockReturnValue({
        data: [line(ALL_PORTFOLIO_ITEM.id, "account", ALL_PORTFOLIO_ITEM.name, "USD", {}), foreign],
        isLoading: false,
        hasErrors: false,
        errorMessages: [],
        displayDateRange: "",
      });
      saveFirstChart([ALL_PORTFOLIO_ITEM, benchmark], ALL_PORTFOLIO_ITEM.id);
      renderPage();

      const table = await screen.findByRole("table", { name: "Compared series" });
      expect(reasonsIn(table, "EWG")).toEqual(["The risk-free rate is for the base currency"]);
    });

    it("leaves out its reason from before, under a line now measured with no rate", async () => {
      // The portfolio was read again with no rate set: it has no ratios of its
      // own, but its risk was measured, so the comparisons follow it rather
      // than the lines still showing results read under 6.5%.
      mocks.performance.mockReturnValue({
        data: [
          line(ALL_PORTFOLIO_ITEM.id, "account", ALL_PORTFOLIO_ITEM.name, "USD", {
            volatility: 0,
            maxDrawdown: 0,
            periodCount: 365,
          }),
          line("a", "account", "Brokerage", "USD", {
            volatility: 0.1,
            maxDrawdown: -0.05,
            sharpeRatio: 1.37,
            periodCount: 365,
            riskFreeRate: 0.065,
          }),
          foreign,
        ],
        isLoading: false,
        hasErrors: false,
        errorMessages: [],
        displayDateRange: "",
      });
      saveFirstChart([ALL_PORTFOLIO_ITEM, brokerageItem, benchmark], ALL_PORTFOLIO_ITEM.id);
      renderPage();

      const table = await screen.findByRole("table", { name: "Compared series" });
      expect(reasonsIn(table, "EWG")).toEqual([]);
      expect(within(table).queryByText("1.37")).toBeNull();
      const sharpeHeader = within(table).getByRole("columnheader", { name: /^Sharpe/ });
      await userEvent.click(
        within(sharpeHeader).getByRole("button", { name: "More info about Sharpe" }),
      );
      expect(await screen.findByText(/with a 0% risk-free rate/)).toBeInTheDocument();
    });
  });

  it("names the rate set when no line's risk has been measured yet", async () => {
    mocks.settings = {
      timezone: "Asia/Shanghai",
      riskFreeRatePercent: "6.5",
    } as unknown as typeof mocks.settings;
    // A mixed portfolio has no risk figures, so no line says what rate it was
    // measured against: the texts follow the one set, not 0%.
    mocks.performance.mockReturnValue({
      data: [
        {
          ...resultWithWarning,
          dataQuality: { status: "ok", warnings: [], notApplicableReasons: [] },
          risk: {},
        },
      ],
      isLoading: false,
      hasErrors: false,
      errorMessages: [],
      displayDateRange: "",
    });
    renderPage();

    await userEvent.click(await screen.findByRole("button", { name: "Volatility" }));
    const panel = await screen.findByRole("dialog", { name: "Risk" });
    expect(
      within(panel).getByText("Yearly return above the risk-free rate for each 1% of volatility"),
    ).toBeInTheDocument();
    expect(within(panel).getByRole("group", { name: "Risk-free rate" })).toHaveTextContent(
      "6.5% yearly",
    );
  });

  it("says a line in another currency than the rate's has no Sharpe", async () => {
    mocks.performance.mockReturnValue({
      data: [
        {
          ...resultWithWarning,
          risk: {
            volatility: 0.2,
            maxDrawdown: -0.3,
            calmarRatio: 0.5,
            riskFreeRate: 0.065,
            sharpeUnavailableReason: "OTHER_CURRENCY",
            sortinoUnavailableReason: "OTHER_CURRENCY",
          },
        },
      ],
      isLoading: false,
      hasErrors: false,
      errorMessages: [],
      displayDateRange: "",
    });
    renderPage();

    await userEvent.click(await screen.findByRole("button", { name: "Volatility" }));
    const panel = await screen.findByRole("dialog", { name: "Risk" });
    expect(within(panel).getAllByText("The risk-free rate is for the base currency")).toHaveLength(
      2,
    );
  });

  it("says a worst drop has not recovered, and why the engine sent no ratio", async () => {
    mocks.performance.mockReturnValue({
      data: [
        {
          ...resultWithWarning,
          risk: {
            volatility: 0.2,
            maxDrawdown: -0.3,
            peakDate: "2026-01-10",
            troughDate: "2026-02-10",
            recoveryDate: null,
            drawdownDurationDays: 31,
            calmarUnavailableReason: "UNDER_A_YEAR",
            sharpeUnavailableReason: "TOTAL_LOSS",
            // No reason sent: a bare N/A.
            sortinoUnavailableReason: null,
          },
        },
      ],
      isLoading: false,
      hasErrors: false,
      errorMessages: [],
      displayDateRange: "",
    });
    renderPage();

    await userEvent.click(await screen.findByRole("button", { name: "Max drawdown" }));
    const panel = await screen.findByRole("dialog", { name: "Risk" });
    expect(within(panel).getByText("Not yet")).toBeInTheDocument();
    expect(within(panel).getAllByText("N/A")).toHaveLength(3);
    expect(within(panel).getByText("Needs a year of history")).toBeInTheDocument();
    expect(within(panel).getByText("Not defined after a 100% loss")).toBeInTheDocument();
    expect(within(panel).queryByText("No losses to measure")).toBeNull();
    // One line alone has nothing to be read against: no map.
    expect(within(panel).queryByRole("button", { name: /Annualized/ })).toBeNull();
  });

  it("says a holdings account has no ratios over its full history, not that values are missing", async () => {
    const risk = (note: string) => ({
      volatility: 0.2,
      maxDrawdown: -0.1,
      sharpeUnavailableReason: note,
      sortinoUnavailableReason: note,
      calmarUnavailableReason: note,
    });
    const line = (id: string, name: string, twrReason: string, note: string) => ({
      ...resultWithWarning,
      id,
      name,
      dataQuality: { status: "ok", warnings: [], notApplicableReasons: [] },
      returns: {
        twr: { unavailableReasonCode: twrReason },
        moneyWeighted: {},
        returnOnCost: { period: 0.3 },
      },
      risk: risk(note),
    });
    mocks.performance.mockReturnValue({
      data: [
        // Its first year too: waiting would not bring the ratios.
        line(
          ALL_PORTFOLIO_ITEM.id,
          ALL_PORTFOLIO_ITEM.name,
          "HOLDINGS_TWR_NOT_APPLICABLE",
          "UNDER_A_YEAR",
        ),
        // This one does lack values.
        line("a", "Brokerage", "TWR_COVERAGE_UNAVAILABLE", "INCOMPLETE_HISTORY"),
      ],
      isLoading: false,
      hasErrors: false,
      errorMessages: [],
      displayDateRange: "",
    });
    saveFirstChart([ALL_PORTFOLIO_ITEM, brokerageItem], ALL_PORTFOLIO_ITEM.id);
    renderPage();

    const fullHistory = /^Not available over the full history of an account tracked by holdings/;
    const missing = "Some values in this period are missing";
    const table = await screen.findByRole("table", { name: "Compared series" });
    const [holdingsRow, brokerageRow] = within(table).getAllByRole("row").slice(1);
    expect(within(holdingsRow).getByTitle(fullHistory)).toBeInTheDocument();
    expect(within(brokerageRow).getByTitle(missing)).toBeInTheDocument();

    await userEvent.click(screen.getByRole("button", { name: "Volatility" }));
    const panel = await screen.findByRole("dialog", { name: "Risk" });
    expect(within(panel).getAllByText(fullHistory)).toHaveLength(3);
    expect(within(panel).queryByText(missing)).toBeNull();
  });

  it("reads a ratio beside the other lines' and draws them on the risk map", async () => {
    const line = (id: string, name: string, risk: Record<string, unknown>) => ({
      ...resultWithWarning,
      id,
      name,
      dataQuality: { status: "ok", warnings: [], notApplicableReasons: [] },
      risk: { volatility: 0.1, maxDrawdown: -0.05, ...risk },
    });
    mocks.performance.mockReturnValue({
      data: [
        line(ALL_PORTFOLIO_ITEM.id, ALL_PORTFOLIO_ITEM.name, {
          sharpeRatio: 1.156,
          sortinoRatio: 1.71,
        }),
        // No Sortino: this line is left out of that row.
        line("a", "Brokerage", { volatility: 0.2, sharpeRatio: 0.5 }),
        // A yearly return and volatility, but the engine withheld Sharpe: no dot.
        line("b", "Savings", {}),
      ],
      isLoading: false,
      hasErrors: false,
      errorMessages: [],
      displayDateRange: "",
    });
    const savingsItem: TrackedItem = {
      id: "b",
      type: "account",
      name: "Savings",
      accountScope: { type: "account", accountId: "b" },
    };
    saveFirstChart([ALL_PORTFOLIO_ITEM, brokerageItem, savingsItem], ALL_PORTFOLIO_ITEM.id);
    renderPage();

    await userEvent.click(await screen.findByRole("button", { name: "Volatility" }));
    const panel = await screen.findByRole("dialog", { name: "Risk" });
    expect(within(panel).getByText("Yearly return for each 1% of volatility")).toBeInTheDocument();
    expect(within(panel).queryByRole("button", { name: /^Savings:/ })).toBeNull();
    expect(within(panel).getAllByText("Brokerage")).toHaveLength(1);
    expect(within(panel).getByText("0.50")).toBeInTheDocument();
    expect(
      within(panel).getByRole("button", {
        name: /Brokerage: Annualized TWR 20\.00%, Volatility 20\.00%/,
      }),
    ).toBeInTheDocument();
    await userEvent.click(within(panel).getByRole("button", { name: "More info about Calmar" }));
    expect(
      await screen.findByText(/^Calmar ratio: the yearly time-weighted return divided by/),
    ).toBeInTheDocument();
  });

  it("shows the dates the figures cover when the history starts inside the range", async () => {
    const response = (formattedStartDate: string) => ({
      data: [resultWithWarning],
      isLoading: false,
      hasErrors: false,
      errorMessages: [],
      displayDateRange: "Requested range",
      formattedStartDate,
    });
    // The range asked for starts five years back; the history starts in 2026.
    mocks.performance.mockReturnValue(response("2021-03-01"));
    const { unmount } = renderPage();
    expect(await screen.findByText("Jan 1 – Mar 1, 2026")).toBeVisible();
    expect(screen.queryByText(/Requested range/)).toBeNull();
    unmount();

    // History covering the whole range keeps the range's own label.
    mocks.performance.mockReturnValue(response("2026-01-01"));
    const { unmount: unmountFull } = renderPage();
    expect(await screen.findByText("Requested range")).toBeVisible();
    unmountFull();

    // When income arrived before the first deposit, amounts.startDate opens later
    // than period.startDate; the heading follows the measured start, while the
    // attribution sheet keeps result.period (which covers the earlier income).
    for (const mobile of [false, true]) {
      mocks.mobile = mobile;
      mocks.performance.mockReturnValue({
        data: [
          {
            ...resultWithWarning,
            amounts: { startDate: "2026-02-01", flows: "confirmed" },
            summary: { amount: 1208.5, amountStatus: "complete", quality: "ok", reasons: [] },
          },
        ],
        isLoading: false,
        hasErrors: false,
        errorMessages: [],
        displayDateRange: "All Time",
        formattedStartDate: undefined,
      });
      const { unmount: unmountSheet } = renderPage();
      expect(await screen.findByText("Feb 1 – Mar 1, 2026")).toBeVisible();
      await userEvent.click(screen.getByRole("button", { name: /Gain\s*\/\s*loss/i }));
      const dialog = await screen.findByRole("dialog");
      expect(within(dialog).getByText(/Jan 1 – Mar 1, 2026/)).toBeVisible();
      expect(within(dialog).queryByText(/Feb 1 – Mar 1, 2026/)).toBeNull();
      unmountSheet();
    }

    // Holdings and mixed scopes in All Time mode compute lifetime book-cost
    // gains that can include appreciation before the first snapshot: keep "All Time".
    for (const mode of [
      { isHoldingsMode: true, basis: "bookBasis" as const },
      { isMixedTrackingMode: true, basis: "mixed" as const },
    ]) {
      for (const mobile of [false, true]) {
        mocks.mobile = mobile;
        mocks.performance.mockReturnValue({
          data: [
            {
              ...resultWithWarning,
              ...mode,
              summary: {
                amount: 120,
                basis: mode.basis,
                amountStatus: "complete",
                quality: "ok",
                reasons: [],
              },
            },
          ],
          isLoading: false,
          hasErrors: false,
          errorMessages: [],
          displayDateRange: "All Time",
          formattedStartDate: undefined,
        });
        const { unmount: unmountBookCost } = renderPage();
        expect(await screen.findByText("All Time")).toBeVisible();
        await userEvent.click(screen.getByRole("button", { name: /Gain\s*\/\s*loss/i }));
        const dialog = await screen.findByRole("dialog");
        expect(within(dialog).getByText(/All Time/)).toBeVisible();
        expect(within(dialog).queryByText(/Jan 1 – Mar 1, 2026/)).toBeNull();
        unmountBookCost();
      }
    }
    mocks.mobile = false;
  });

  it("names the replayed account on benchmarks when multiple accounts are compared in MWR mode", async () => {
    mocks.settings = {
      timezone: "Asia/Shanghai",
      defaultReturnMetric: "irr",
    } as unknown as typeof mocks.settings;
    const tfsa: TrackedItem = { id: "a", type: "account", name: "TFSA" };
    const rrsp: TrackedItem = { id: "b", type: "account", name: "RRSP" };
    const benchmark: TrackedItem = { id: "SPY", type: "symbol", name: "SPY" };
    localStorage.setItem("performance:selectedItems", JSON.stringify([tfsa, rrsp, benchmark]));
    localStorage.setItem("performance:selectedItemId", JSON.stringify("b"));
    const curve = [
      { date: "2026-01-01", value: 0 },
      { date: "2026-03-01", value: 0.05 },
    ];
    mocks.performance.mockReturnValue({
      data: [
        { ...resultWithWarning, id: "a", name: "TFSA" },
        { ...resultWithWarning, id: "b", name: "RRSP" },
        {
          ...resultWithWarning,
          id: "SPY",
          type: "symbol",
          name: "SPY",
          scope: { id: "SPY", currency: "USD" },
          returns: {
            twr: { period: 0.05, series: curve },
            moneyWeighted: { period: 0.03, series: curve },
            returnOnCost: {},
          },
        },
      ],
      isLoading: false,
      hasErrors: false,
      errorMessages: [],
    });
    renderPage();

    expect(await screen.findByText("With RRSP deposits")).toBeVisible();
  });

  it("shows the annualized return tile for a full-year benchmark replay whose last quote falls on Friday", async () => {
    mocks.settings = {
      timezone: "Asia/Shanghai",
      defaultReturnMetric: "irr",
    } as unknown as typeof mocks.settings;
    const tfsa: TrackedItem = { id: "a", type: "account", name: "TFSA" };
    const benchmark: TrackedItem = { id: "SPY", type: "symbol", name: "SPY" };
    localStorage.setItem("performance:selectedItems", JSON.stringify([tfsa, benchmark]));
    localStorage.setItem("performance:selectedItemId", JSON.stringify("SPY"));
    mocks.performance.mockReturnValue({
      data: [
        { ...resultWithWarning, id: "a", name: "TFSA" },
        {
          ...resultWithWarning,
          id: "SPY",
          type: "symbol",
          name: "SPY",
          scope: { id: "SPY", currency: "USD" },
          // Trading quotes end Friday (364 days), while the replay ended Saturday (365 days).
          period: { startDate: "2024-06-28", endDate: "2025-06-27" },
          returns: {
            twr: { period: 0.14, annualized: null },
            moneyWeighted: { period: 0.12, annualized: 0.12 },
            returnOnCost: {},
          },
        },
      ],
      isLoading: false,
      hasErrors: false,
      errorMessages: [],
    });
    renderPage();

    expect(await screen.findByText("Annualized MWR")).toBeVisible();
    expect(screen.getAllByText("+12.00%").length).toBeGreaterThanOrEqual(2);
  });

  it.each([false, true])(
    "shows partial P&L and its cash-FX reason in the attribution panel (mobile=%s)",
    async (mobile) => {
      mocks.mobile = mobile;
      const warning =
        "Cash FX attribution is incomplete for account a on 2026-02-01 because its exposure or valuation rate is unavailable.";
      mocks.performance.mockReturnValue({
        data: [
          {
            ...resultWithWarning,
            dataQuality: {
              status: "partial",
              warnings: [warning],
              notApplicableReasons: [],
            },
            summary: {
              amount: 25,
              amountStatus: "complete",
              quality: "partial",
              reasons: [warning],
            },
          },
        ],
        isLoading: false,
        hasErrors: false,
        errorMessages: [],
        displayDateRange: "",
      });
      renderPage();
      const trigger = await screen.findByRole("button", {
        name: /Partial data/i,
      });
      expect(trigger).toHaveTextContent("25");
      await userEvent.click(trigger);
      const dialog = await screen.findByRole("dialog");
      const note = within(dialog).getByRole("note", { name: "Partial data" });
      expect(note).toHaveTextContent(warning);
      // The panel is already the breakdown, so it doesn't point to the metric again.
      expect(note).toHaveTextContent("Total profit or loss over the selected period.");
      expect(note).not.toHaveTextContent(/Open the metric/i);
      expect(within(dialog).getByText("Partial data")).toBeVisible();
    },
  );

  it.each([
    { name: "complete data", quality: "ok", warnings: [], reasons: [] },
    {
      name: "holdings return inapplicability",
      quality: "partial",
      warnings: [],
      reasons: [
        "TWR unavailable for holdings-only scopes because transaction cash flows are not tracked.",
        "IRR unavailable for holdings-only scopes because transaction cash flows are not tracked.",
      ],
    },
    {
      name: "an IRR-only reason",
      quality: "partial",
      warnings: [],
      reasons: ["IRR unavailable: cash flows do not change sign."],
    },
    {
      name: "an IRR-only warning",
      quality: "partial",
      warnings: ["IRR unavailable: cash flows do not change sign."],
      reasons: [],
    },
  ])("keeps complete P&L unmarked with $name", async ({ quality, warnings, reasons }) => {
    mocks.performance.mockReturnValue({
      data: [
        {
          ...resultWithWarning,
          dataQuality: {
            status: quality,
            warnings,
            notApplicableReasons: reasons,
          },
          summary: {
            amount: 25,
            amountStatus: "complete",
            quality,
            reasons: [...warnings, ...reasons],
          },
        },
      ],
      isLoading: false,
      hasErrors: false,
      errorMessages: [],
      displayDateRange: "",
    });
    renderPage();
    const trigger = await screen.findByRole("button", {
      name: /Gain \/ loss/i,
    });
    expect(trigger).toHaveTextContent("25");
    expect(screen.queryByText("Partial data")).toBeNull();
    await userEvent.click(trigger);
    expect(within(await screen.findByRole("dialog")).queryByRole("note")).toBeNull();
  });

  it.each([
    [false, false, "all-time mixed scopes", "ltr"],
    [true, false, "all-time mixed scopes", "rtl"],
    [false, true, "all-time mixed scopes", "rtl"],
    [true, true, "all-time mixed scopes", "ltr"],
    [false, false, "mixed scopes", "rtl"],
    [true, false, "mixed scopes", "ltr"],
    [false, true, "mixed scopes", "ltr"],
    [true, true, "mixed scopes", "rtl"],
  ] as const)(
    "separates mixed-scope return limitations from P&L warnings (mobile=%s, incomplete cash FX=%s, scope=%s, dir=%s)",
    async (mobile, incompleteCashFx, seriesScope, direction) => {
      mocks.mobile = mobile;
      document.documentElement.dir = direction;
      const mixedScopeWarning =
        "This scope mixes transaction-mode and holdings-mode accounts, so TWR and IRR are unavailable. The return is a value return over account-level components.";
      const seriesWarning = `Return series unavailable for ${seriesScope} because transaction and holdings components use different baselines.`;
      const cashFxWarning =
        "Cash FX attribution is incomplete for account a on 2026-02-01 because its exposure or valuation rate is unavailable.";
      const warnings = [
        mixedScopeWarning,
        seriesWarning,
        ...(incompleteCashFx ? [cashFxWarning] : []),
      ];
      const reasons = [
        "TWR unavailable for mixed transaction and holdings scopes.",
        "IRR unavailable for mixed transaction and holdings scopes.",
      ];
      mocks.performance.mockReturnValue({
        data: [
          {
            ...resultWithWarning,
            // A mixed portfolio has neither method; its ROI stands in, labelled.
            returns: {
              twr: { unavailableReason: reasons[0] },
              moneyWeighted: { unavailableReason: reasons[1] },
              returnOnCost: { period: 0 },
            },
            isMixedTrackingMode: true,
            dataQuality: {
              status: "partial",
              warnings,
              notApplicableReasons: reasons,
            },
            summary: {
              amount: 0,
              amountStatus: "complete",
              quality: "partial",
              reasons: [...warnings, ...reasons],
            },
          },
        ],
        isLoading: false,
        hasErrors: false,
        errorMessages: [],
        displayDateRange: "All Time",
      });
      renderPage();
      const trigger = await screen.findByRole("button", {
        name: /Gain\s*\/\s*loss/i,
      });
      expect(trigger).toHaveTextContent("0.00");
      if (!incompleteCashFx) expect(screen.queryByText("Partial data")).toBeNull();
      await userEvent.click(trigger);
      const dialog = await screen.findByRole("dialog");
      expect(within(dialog).queryByText(seriesWarning)).toBeNull();
      if (incompleteCashFx) {
        expect(within(dialog).getByRole("note", { name: "Partial data" })).toHaveTextContent(
          cashFxWarning,
        );
      } else {
        expect(within(dialog).queryByRole("note")).toBeNull();
        expect(within(dialog).queryByText("Partial data")).toBeNull();
      }
      await userEvent.click(within(dialog).getByRole("button", { name: "Close attribution" }));
      await userEvent.click(
        screen.getByRole("button", {
          name: /calculation notes? for (?:ROI|return on investment \(ROI\))$/i,
        }),
      );
      expect(await screen.findByText(seriesWarning)).toBeVisible();
    },
  );

  it("does not present an unavailable P&L as a partial subtotal", async () => {
    mocks.performance.mockReturnValue({
      data: [
        {
          ...resultWithWarning,
          summary: {
            amount: null,
            amountStatus: "unavailable",
            quality: "partial",
            reasons: [TWR_WARNING],
          },
        },
      ],
      isLoading: false,
      hasErrors: false,
      errorMessages: [],
      displayDateRange: "",
    });
    renderPage();
    await screen.findByRole("button", { name: /calculation note for/i });
    expect(screen.queryByRole("button", { name: /Gain \/ loss|Partial data/i })).toBeNull();
  });

  it("does not request unvalidated persisted scopes during a cold load", async () => {
    const staleItem: TrackedItem = {
      id: "accounts:a,deleted",
      type: "account",
      name: "Deleted scope",
      accountScope: { type: "accounts", accountIds: ["a", "deleted"] },
    };
    localStorage.setItem("performance:selectedItems", JSON.stringify([staleItem]));
    let resolveAccounts!: (value: Account[]) => void;
    mocks.getAccounts.mockReturnValue(
      new Promise<Account[]>((resolve) => {
        resolveAccounts = resolve;
      }),
    );
    mocks.performance.mockClear();
    renderPage(false);
    expect(savedItems()).toEqual([staleItem]);
    expect(mocks.performance).toHaveBeenLastCalledWith(
      expect.objectContaining({ selectedItems: [] }),
    );
    await act(async () => resolveAccounts(accounts));
    await waitFor(() => expect(savedItems()).toEqual([ALL_PORTFOLIO_ITEM]));
    for (const [request] of mocks.performance.mock.calls) {
      expect(request.selectedItems.some((item: TrackedItem) => item.id === staleItem.id)).toBe(
        false,
      );
    }
  });
  it("defaults to the configured day and preserves a saved historical range", () => {
    vi.useFakeTimers();
    try {
      vi.setSystemTime(new Date("2026-12-31T16:30:00Z"));
      const first = renderPage();
      expect(mocks.performance).toHaveBeenLastCalledWith(
        expect.objectContaining({
          dateRange: { from: new Date(2026, 0, 1), to: new Date(2027, 0, 1) },
        }),
      );
      first.unmount();
      const range = { from: new Date(2024, 0, 1), to: new Date(2024, 1, 1) };
      localStorage.setItem("performance:dateRange", JSON.stringify(range));
      renderPage();
      expect(mocks.performance).toHaveBeenLastCalledWith(
        expect.objectContaining({ dateRange: range }),
      );
    } finally {
      vi.useRealTimers();
    }
  });
});

describe("PerformancePage built-in display labels", () => {
  async function language() {
    const i18n = createInstance();
    await i18n.use(initReactI18next).init({
      lng: "zh",
      fallbackLng: "en",
      interpolation: { escapeValue: false },
      resources: {
        en: { common: enCommon, performance: enPerformance },
        zh: { common: zhCommon, performance: zhPerformance },
      },
    });
    return i18n;
  }

  beforeEach(() => {
    localStorage.clear();
    useAccountScopeStore.setState(initialState, true);
    mocks.mobile = false;
    mocks.settings = { timezone: "Asia/Shanghai" };
    mocks.getAccounts.mockResolvedValue(accounts);
    mocks.performance.mockReturnValue({
      data: [],
      isLoading: false,
      hasErrors: false,
      errorMessages: [],
    });
  });

  it("translates only the synthetic portfolio and retains raw persisted comparison names", async () => {
    const i18n = await language();
    const items: TrackedItem[] = [
      ALL_PORTFOLIO_ITEM,
      {
        id: "a",
        type: "account",
        name: "All Portfolio",
        accountScope: { type: "account", accountId: "a" },
      },
    ];
    localStorage.setItem("performance:selectedItems", JSON.stringify(items));
    renderPage(true, i18n);
    // Each card renders its chips once, for the current screen size.
    expect(
      await screen.findAllByRole("button", {
        name: new RegExp(`^${zhPerformance.all_portfolio}`),
      }),
    ).toHaveLength(1);
    expect(screen.getAllByRole("button", { name: /^All Portfolio/ })).toHaveLength(1);
    expect(
      screen.getAllByRole("button", {
        name: i18n.t("performance:remove_item", {
          name: zhPerformance.all_portfolio,
        }),
      }),
    ).toHaveLength(1);
    expect(savedItems()).toEqual(items);
    expect(mocks.performance).toHaveBeenLastCalledWith(
      expect.objectContaining({ selectedItems: items }),
    );
    await act(() => i18n.changeLanguage("en"));
    expect(screen.getAllByRole("button", { name: /^All Portfolio/ })).toHaveLength(2);
    expect(savedItems()).toEqual(items);
  });

  it("localizes mobile metric explanations while retaining raw calculation notes", async () => {
    const i18n = await language();
    mocks.mobile = true;
    mocks.performance.mockReturnValue({
      data: [resultWithWarning],
      isLoading: false,
      hasErrors: false,
      errorMessages: [],
    });
    renderPage(true, i18n);
    await userEvent.click(
      await screen.findByRole("button", {
        name: i18n.t("common:component.calculation_note_for", {
          label: zhPerformance.metric.time_weighted_short,
        }),
      }),
    );
    expect(screen.getByText(zhPerformance.metric_info.time_weighted_return)).toBeInTheDocument();
    expect(screen.getByText(TWR_WARNING)).toBeInTheDocument();
    await act(() => i18n.changeLanguage("en"));
    expect(screen.getByText(enPerformance.metric_info.time_weighted_return)).toBeInTheDocument();
    expect(screen.getByText(TWR_WARNING)).toBeInTheDocument();
  });

  it("localizes the metric help and updates it when language changes without rewriting warnings", async () => {
    const i18n = await language();
    const data = {
      ...resultWithWarning,
      returns: { ...resultWithWarning.returns, moneyWeighted: { period: 0.08 } },
    };
    const original = structuredClone(data);
    mocks.performance.mockReturnValue({
      data: [data],
      isLoading: false,
      hasErrors: false,
      errorMessages: [],
    });
    renderPage(true, i18n);
    await userEvent.click(
      await screen.findByRole("button", {
        name: zhPerformance.help.aria_label,
      }),
    );
    for (const key of [
      "time_weighted_return",
      "money_weighted_return",
      "annualized_return",
      "volatility",
      "max_drawdown",
    ] as const) {
      expect(screen.getByText(zhPerformance.metric_info[key])).toBeInTheDocument();
      expect(screen.queryByText(enPerformance.metric_info[key])).not.toBeInTheDocument();
    }
    expect(screen.getByText(TWR_WARNING)).toBeInTheDocument();
    await act(() => i18n.changeLanguage("en"));
    expect(screen.getByText(enPerformance.metric_info.time_weighted_return)).toBeInTheDocument();
    expect(
      screen.queryByText(zhPerformance.metric_info.time_weighted_return),
    ).not.toBeInTheDocument();
    expect(data).toEqual(original);
  });

  it.each([
    {
      raw: "Money-weighted return unavailable for a holdings account because its deposits and withdrawals are not recorded.",
      known: true,
    },
    { raw: "MWR provider detail: keep this wording.", known: false },
  ])("localizes only the exact known MWR reason ($known)", async ({ raw, known }) => {
    const i18n = await language();
    const data = {
      ...resultWithWarning,
      returns: { ...resultWithWarning.returns, moneyWeighted: { unavailableReason: raw } },
      dataQuality: {
        status: "partial",
        warnings: [],
        notApplicableReasons: [raw],
      },
    };
    const original = structuredClone(data);
    mocks.performance.mockReturnValue({
      data: [data],
      isLoading: false,
      hasErrors: false,
      errorMessages: [],
    });
    renderPage(true, i18n);
    const label = known ? zhPerformance.exclusion.holdings_not_mwr : raw;
    // An unavailable MWR reads N/A; its reason sits behind the tile's warning.
    await userEvent.click(
      await screen.findByRole("button", {
        name: i18n.t("common:component.calculation_note_for", {
          label: zhPerformance.metric.money_weighted_return,
        }),
      }),
    );
    expect((await screen.findAllByText(label)).length).toBeGreaterThan(0);
    if (known)
      expect(
        screen.queryByText(
          "MWR unavailable for holdings-only scopes because transaction cash flows are not tracked.",
        ),
      ).not.toBeInTheDocument();
    await act(() => i18n.changeLanguage("en"));
    expect(
      screen.getAllByText(known ? enPerformance.exclusion.holdings_not_mwr : raw).length,
    ).toBeGreaterThan(0);
    expect(data).toEqual(original);
  });
});

describe("PerformancePage period shared with the dashboard", () => {
  beforeEach(() => {
    vi.useFakeTimers({ toFake: ["Date"] });
    vi.setSystemTime(new Date("2026-03-31T04:00:00Z"));
    mocks.settings = { timezone: "Asia/Shanghai" };
    mocks.mobile = false;
    localStorage.clear();
    useAccountScopeStore.setState(initialState, true);
    mocks.performance.mockReturnValue({
      data: [],
      isLoading: false,
      hasErrors: false,
      errorMessages: [],
    });
    mocks.getAccounts.mockResolvedValue(accounts);
    return () => vi.useRealTimers();
  });

  it("shows the range Investments shows", () => {
    localStorage.setItem("dashboard-period", JSON.stringify({ kind: "portfolio", code: "6M" }));
    renderPage();
    expect(mocks.performance).toHaveBeenLastCalledWith(
      expect.objectContaining({
        dateRange: { from: new Date(2025, 8, 30), to: new Date(2026, 2, 31) },
      }),
    );
  });

  it("preserves a calendar year that begins on the legacy All Time sentinel", () => {
    localStorage.setItem("dashboard-period", JSON.stringify({ kind: "year", year: 1970 }));
    renderPage();
    expect(mocks.performance).toHaveBeenLastCalledWith(
      expect.objectContaining({
        dateRange: { from: new Date(1970, 0, 1), to: new Date(1970, 11, 31) },
      }),
    );
  });

  it("keeps an explicit 1970-to-today range when reapplied unchanged", async () => {
    const explicit = { kind: "range", from: "1970-01-01", to: "2026-03-31" };
    const expectedRange = { from: new Date(1970, 0, 1), to: new Date(2026, 2, 31) };
    const i18n = createInstance();
    await i18n.init({ lng: "en", resources: { en: { common: enCommon, spending: enSpending } } });
    localStorage.setItem("dashboard-period", JSON.stringify(explicit));
    mocks.useRealDateRangeSelector = true;
    try {
      const user = userEvent.setup();
      renderPage(true, i18n);
      expect(mocks.performance).toHaveBeenLastCalledWith(
        expect.objectContaining({ dateRange: expectedRange }),
      );
      await user.click(screen.getAllByRole("button", { name: "Select dates" })[0]);
      const picker = within(screen.getByRole("dialog"));
      expect(picker.getByRole("tab", { name: "Custom" })).toHaveAttribute("aria-selected", "true");
      await user.click(picker.getByRole("button", { name: "Apply" }));
      expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
      expect(JSON.parse(localStorage.getItem("dashboard-period")!)).toEqual(explicit);
      expect(mocks.performance).toHaveBeenLastCalledWith(
        expect.objectContaining({ dateRange: expectedRange }),
      );
    } finally {
      mocks.useRealDateRangeSelector = false;
    }
  });

  it("shows a week for the dashboard's 1D, which Performance does not offer", () => {
    localStorage.setItem("dashboard-period", JSON.stringify({ kind: "portfolio", code: "1D" }));
    renderPage();
    expect(mocks.performance).toHaveBeenLastCalledWith(
      expect.objectContaining({
        dateRange: { from: new Date(2026, 2, 24), to: new Date(2026, 2, 31) },
      }),
    );
    expect(JSON.parse(localStorage.getItem("dashboard-period")!)).toEqual({
      kind: "portfolio",
      code: "1D",
    });
  });

  it("shares a range picked here, as a preset when it matches one", () => {
    renderPage();
    act(() =>
      mocks.dateRangeChange?.({
        from: new Date(2025, 2, 31),
        to: new Date(2026, 2, 31),
      }),
    );
    expect(JSON.parse(localStorage.getItem("dashboard-period")!)).toEqual({
      kind: "portfolio",
      code: "1Y",
    });
    expect(JSON.parse(localStorage.getItem("dashboard-interval")!)).toBe("1Y");

    act(() =>
      mocks.dateRangeChange?.({
        from: new Date(2023, 2, 31),
        to: new Date(2026, 2, 31),
      }),
    );
    expect(JSON.parse(localStorage.getItem("dashboard-period")!)).toEqual({
      kind: "range",
      from: "2023-03-31",
      to: "2026-03-31",
    });
  });
});

describe("PerformancePage chart cards", () => {
  const extraCharts = () =>
    JSON.parse(localStorage.getItem("performance:extraCharts") ?? "[]") as {
      id: string;
      items: TrackedItem[];
      selectedItemId: string | null;
    }[];
  const ids = (items: TrackedItem[]) => items.map((item) => item.id);
  const openMenu = async (index: number) =>
    userEvent.click(screen.getAllByRole("button", { name: "Chart actions" })[index]);

  beforeEach(() => {
    localStorage.clear();
    // These tests start from one comparison, without the default monthly card.
    localStorage.setItem("performance:extraCharts", "[]");
    useAccountScopeStore.setState(initialState, true);
    mocks.mobile = false;
    mocks.nearScreen = false;
    mocks.settings = { timezone: "Asia/Shanghai" };
    mocks.performance.mockReturnValue({
      data: [],
      isLoading: false,
      hasErrors: false,
      errorMessages: [],
    });
    mocks.getAccounts.mockResolvedValue(accounts);
  });

  it("adds a chart with the picked items and leaves the first chart alone", async () => {
    const scrollIntoView = vi.fn();
    HTMLElement.prototype.scrollIntoView = scrollIntoView;
    renderPage();
    await userEvent.click(screen.getByRole("button", { name: "Add chart" }));

    // The new chart is added at the bottom, so it is scrolled into view.
    await waitFor(() => expect(scrollIntoView).toHaveBeenCalledTimes(1));
    expect(scrollIntoView.mock.contexts[0]).toHaveAttribute(
      "id",
      `performance-chart-${extraCharts()[0].id}`,
    );

    expect(ids(savedItems())).toEqual([ALL_PORTFOLIO_ITEM.id]);
    // Accounts lead, as in the first chart.
    expect(extraCharts().map((chart) => ids(chart.items))).toEqual([["a", "^GSPC"]]);
    expect(extraCharts()[0].id).not.toBe("primary");
    expect(screen.getAllByRole("button", { name: "Toggle comparison account" })).toHaveLength(2);
    expect(mocks.performance).toHaveBeenCalledWith(
      expect.objectContaining({ selectedItems: extraCharts()[0].items }),
    );
  });

  it("keeps a hidden series with its chart when the chart moves", async () => {
    const series = [
      { date: "2026-01-01", value: 0 },
      { date: "2026-02-01", value: 0.05 },
      { date: "2026-03-01", value: 0.1 },
    ];
    mocks.performance.mockImplementation(({ selectedItems }: { selectedItems: TrackedItem[] }) => ({
      data: selectedItems.map((item) => ({
        ...resultWithWarning,
        id: item.id,
        returns: { ...resultWithWarning.returns, twr: { period: 0.1, series } },
      })),
      isLoading: false,
      hasErrors: false,
      errorMessages: [],
    }));
    const both = [ALL_PORTFOLIO_ITEM, brokerageItem];
    saveFirstChart(both, ALL_PORTFOLIO_ITEM.id);
    localStorage.setItem(
      "performance:extraCharts",
      JSON.stringify([{ id: "second", items: both, selectedItemId: ALL_PORTFOLIO_ITEM.id }]),
    );
    renderPage();
    const card = (index: number) =>
      within(
        screen
          .getAllByRole("button", { name: "Chart actions" })
          [index].closest("[data-slot=card]")!,
      );

    await userEvent.click(card(0).getByRole("button", { name: "Hide Brokerage on chart" }));
    await openMenu(0);
    await userEvent.click(await screen.findByRole("menuitem", { name: "Move down" }));

    expect(card(0).getByRole("button", { name: "Hide Brokerage on chart" })).toBeInTheDocument();
    expect(card(1).getByRole("button", { name: "Show Brokerage on chart" })).toBeInTheDocument();
  });

  it("edits a later chart from what it shows, without its deleted accounts", async () => {
    localStorage.setItem(
      "performance:extraCharts",
      JSON.stringify([
        {
          id: "later",
          selectedItemId: null,
          items: [
            {
              id: "deleted",
              type: "account",
              name: "Deleted",
              accountScope: { type: "account", accountId: "deleted" },
            },
            { id: "SPY", type: "symbol", name: "SPY" },
          ],
        },
      ]),
    );
    renderPage();

    await userEvent.click(await screen.findByRole("button", { name: "Remove SPY" }));

    // Not the deleted account, which the next load would swap for All Portfolio.
    expect(extraCharts()[0].items).toEqual([]);
  });

  it("changes only its own chart from a later chart's picker", async () => {
    renderPage();
    await userEvent.click(screen.getByRole("button", { name: "Add chart" }));
    await userEvent.click(screen.getAllByRole("button", { name: "Toggle comparison account" })[1]);

    expect(extraCharts().map((chart) => ids(chart.items))).toEqual([["^GSPC"]]);
    expect(ids(savedItems())).toEqual([ALL_PORTFOLIO_ITEM.id]);
  });

  it("moves a chart into the first place and its saved selection", async () => {
    renderPage();
    await userEvent.click(screen.getByRole("button", { name: "Add chart" }));
    await openMenu(1);
    await userEvent.click(await screen.findByRole("menuitem", { name: "Move up" }));

    expect(ids(savedItems())).toEqual(["a", "^GSPC"]);
    expect(extraCharts().map((chart) => ids(chart.items))).toEqual([[ALL_PORTFOLIO_ITEM.id]]);
    // Each card keeps its id, so its on-screen state moves with it.
    expect(extraCharts()[0].id).toBe("primary");
    expect(JSON.parse(localStorage.getItem("performance:firstCard")!).id).not.toBe("primary");
  });

  it("removes the first chart by promoting the next, and keeps the last one", async () => {
    renderPage();
    await userEvent.click(screen.getByRole("button", { name: "Add chart" }));
    await openMenu(0);
    await userEvent.click(await screen.findByRole("menuitem", { name: "Remove chart" }));

    expect(ids(savedItems())).toEqual(["a", "^GSPC"]);
    expect(extraCharts()).toEqual([]);
    await openMenu(0);
    expect(await screen.findByRole("menuitem", { name: "Duplicate" })).toBeInTheDocument();
    expect(screen.queryByRole("menuitem", { name: "Remove chart" })).toBeNull();
  });

  it("stops adding charts at the limit", async () => {
    renderPage();
    for (let count = 1; count < MAX_PERFORMANCE_CHARTS; count++) {
      await openMenu(0);
      await userEvent.click(await screen.findByRole("menuitem", { name: "Duplicate" }));
    }

    expect(extraCharts()).toHaveLength(MAX_PERFORMANCE_CHARTS - 1);
    expect(new Set(extraCharts().map((chart) => chart.id)).size).toBe(MAX_PERFORMANCE_CHARTS - 1);
    expect(screen.queryByRole("button", { name: "Add chart" })).toBeNull();
    await openMenu(0);
    expect(await screen.findByRole("menuitem", { name: "Move down" })).toBeInTheDocument();
    expect(screen.queryByRole("menuitem", { name: "Duplicate" })).toBeNull();
  });

  describe("showing valuations", () => {
    const pensionItem: TrackedItem = {
      id: "b",
      type: "account",
      name: "Pension",
      accountScope: { type: "account", accountId: "b" },
    };
    const row = (valuationDate: string, totalValueBase: number, valueStatus = "complete") => ({
      valuationDate,
      totalValueBase,
      valueStatus,
      baseCurrency: "USD",
    });
    const valuationRows: Record<string, ReturnType<typeof row>[]> = {
      a: [row("2026-01-01", 1000), row("2026-01-15", 1500), row("2026-02-15", 2500)],
      b: [row("2026-01-01", 300), row("2026-01-15", 400), row("2026-02-15", 700)],
    };
    const saveValuationChart = (items: TrackedItem[], selectedItemId: string | null) =>
      localStorage.setItem(
        "performance:extraCharts",
        JSON.stringify([{ id: "values", kind: "valuation", items, selectedItemId }]),
      );
    const valuationCard = async () =>
      waitFor(() => {
        const card = document.getElementById("performance-chart-values");
        expect(card).not.toBeNull();
        return card!;
      });
    const requestedReturns = () =>
      mocks.performance.mock.calls.flatMap(([{ selectedItems }]) => ids(selectedItems));

    beforeEach(() => {
      mocks.nearScreen = true;
      mocks.performance.mockReset();
      mocks.performance.mockImplementation(
        ({ selectedItems }: { selectedItems: TrackedItem[] }) => ({
          data: selectedItems.map((item) => ({
            ...resultWithWarning,
            id: item.id,
            name: item.name,
          })),
          isLoading: false,
          hasErrors: false,
          errorMessages: [],
        }),
      );
      mocks.getHistoricalValuations.mockReset();
      mocks.getHistoricalValuations.mockImplementation((filter: AccountScope) =>
        Promise.resolve(filter.type === "account" ? valuationRows[filter.accountId] : []),
      );
      saveValuationChart([brokerageItem, pensionItem], "a");
    });

    it("lists each account's value and keeps the return tiles", async () => {
      renderPage();
      const card = within(await valuationCard());

      expect(card.getByText(/^Valuation chart ·/)).toBeInTheDocument();
      const table = await card.findByRole("table", { name: "Compared series" });
      expect(within(table).getByRole("columnheader", { name: "Value" })).toBeInTheDocument();
      expect(within(table).queryByRole("columnheader", { name: "Return" })).toBeNull();
      expect(await within(table).findByText("$2,500.00")).toBeInTheDocument();
      expect(within(table).getByText("$700.00")).toBeInTheDocument();
      // The tiles still measure the selected account's return.
      expect(card.getByText("+10.00%")).toBeInTheDocument();
      expect(card.getByText("Max drawdown", { selector: "button, span" })).toBeInTheDocument();
    });

    it("hides and shows its amounts with the page's privacy button", async () => {
      renderPage();
      const card = within(await valuationCard());
      expect(await card.findByText("$700.00")).toBeInTheDocument();
      expect(mocks.chartAmounts).toEqual({ currency: "USD", isHidden: false });

      // One for phones and one for wider screens; CSS shows only one.
      await userEvent.click(screen.getAllByRole("button", { name: "Hide Balance" })[0]);
      expect(card.queryByText("$700.00")).toBeNull();
      expect(mocks.chartAmounts?.isHidden).toBe(true);
      expect(card.getByText("+10.00%")).toBeInTheDocument();

      await userEvent.click(screen.getAllByRole("button", { name: "Show Balance" })[0]);
      expect(card.getByText("$700.00")).toBeInTheDocument();
      expect(mocks.chartAmounts?.isHidden).toBe(false);
    });

    it("asks for nothing while far from the screen", async () => {
      mocks.nearScreen = false;
      renderPage();

      await valuationCard();
      expect(mocks.getHistoricalValuations).not.toHaveBeenCalled();
      expect(requestedReturns()).not.toContain("b");
    });

    it("leads with the value on a phone, on the touched date too", async () => {
      mocks.mobile = true;
      renderPage();
      const card = within(await valuationCard());

      expect((await card.findAllByText("$2,500.00")).length).toBeGreaterThan(0);
      expect(card.getByText("+10.00%")).toBeInTheDocument();
      const label = card.getAllByText("Value").find((element) => !element.closest("table"))!;
      expect(label.parentElement).toHaveTextContent("$2,500.00");

      await userEvent.click(card.getByRole("button", { name: "scrub 2026-01-15" }));
      expect(label.parentElement).toHaveTextContent("$1,500.00");
      const table = card.getByRole("table", { name: "Compared series" });
      expect(within(table).getByText("$400.00")).toBeInTheDocument();
    });

    it("says when an account has no complete valuations, and shows no return as its value", async () => {
      mocks.getHistoricalValuations.mockImplementation((filter: AccountScope) =>
        Promise.resolve(
          filter.type === "account" && filter.accountId === "a"
            ? valuationRows.a
            : [row("2026-01-01", 300, "partialUnpriced")],
        ),
      );
      renderPage();
      const card = within(await valuationCard());

      expect(await card.findByText(/No complete valuations are available/)).toBeInTheDocument();
      const table = card.getByRole("table", { name: "Compared series" });
      expect(within(table).getByText("$2,500.00")).toBeInTheDocument();
      expect(within(table).queryByText("+10.00%")).toBeNull();
    });

    it.each([false, true])(
      "doesn't pass an earlier value off as the current one (phone: %s)",
      async (mobile) => {
        mocks.mobile = mobile;
        mocks.getHistoricalValuations.mockImplementation((filter: AccountScope) =>
          Promise.resolve(
            filter.type === "account" && filter.accountId === "a"
              ? [...valuationRows.a.slice(0, 2), row("2026-02-15", 900, "partialUnpriced")]
              : valuationRows.b,
          ),
        );
        renderPage();
        const card = within(await valuationCard());

        expect(await card.findByText("$700.00")).toBeInTheDocument();
        expect(card.queryByText("$1,500.00")).toBeNull();
        expect(card.queryByText("$900.00")).toBeNull();
        // Its line is still drawn, up to its last complete day.
        expect(card.queryByText(/not plotted/)).toBeNull();
      },
    );

    it("says when there are too few values for a line, and still lists them", async () => {
      const oneValue = [row("2026-01-01", 900, "partialUnpriced"), row("2026-01-15", 1000)];
      mocks.getHistoricalValuations.mockResolvedValue(oneValue);
      renderPage();
      const card = within(await valuationCard());

      expect(
        (await card.findAllByText(/aren't enough complete valuations/)).length,
      ).toBeGreaterThan(0);
      expect(card.queryByText(/No complete valuations/)).toBeNull();
      expect(card.queryByText(/overlapping/)).toBeNull();
      const table = card.getByRole("table", { name: "Compared series" });
      expect(within(table).getAllByText("$1,000.00")).toHaveLength(2);
    });

    it.each([false, true])("lists values when the returns fail (phone: %s)", async (mobile) => {
      mocks.mobile = mobile;
      mocks.performance.mockReturnValue({
        data: [],
        isLoading: false,
        hasErrors: true,
        errorMessages: ["No returns"],
      });
      saveValuationChart([brokerageItem, pensionItem], null);
      renderPage();
      const card = within(await valuationCard());

      const table = await card.findByRole("table", { name: "Compared series" });
      expect(within(table).getByText("$2,500.00")).toBeInTheDocument();
      expect(within(table).getByText("$700.00")).toBeInTheDocument();
      expect(card.getByText("No returns")).toBeInTheDocument();
      // A phone leads with the first account's value too.
      expect(card.getAllByText("$2,500.00")).toHaveLength(mobile ? 2 : 1);
    });

    it.each([
      ["its last day is partly valued", [1000, 1500, null], "N/A"],
      ["it has too few values for a line", [null, null, 1000], "$1,000.00"],
      ["its line's end shows it", [1000, 1500, 2500], null],
    ])(
      "lists a single account on a wide screen only without an end label (%s)",
      async (_, values, listed) => {
        const dates = ["2026-01-01", "2026-01-15", "2026-02-15"];
        mocks.getHistoricalValuations.mockResolvedValue(
          values.map((value, index) =>
            row(dates[index], value ?? 1, value === null ? "partialUnpriced" : "complete"),
          ),
        );
        saveValuationChart([brokerageItem], "a");
        renderPage();
        const card = within(await valuationCard());

        if (listed === null) {
          expect(await card.findByRole("button", { name: "scrub 2026-01-15" })).toBeInTheDocument();
          expect(card.queryByRole("table", { name: "Compared series" })).toBeNull();
          return;
        }
        const table = await card.findByRole("table", { name: "Compared series" });
        const valueCell = within(table).getAllByRole("cell")[1];
        expect(valueCell).toHaveTextContent(listed);
      },
    );

    it("names the dates its line covers, not the shorter ones its return does", async () => {
      mocks.performance.mockImplementation(
        ({ selectedItems }: { selectedItems: TrackedItem[] }) => ({
          data: selectedItems.map((item) => ({
            ...resultWithWarning,
            id: item.id,
            period: { startDate: "2026-02-01", endDate: "2026-02-15" },
            amounts: { startDate: "2026-02-01" },
          })),
          formattedStartDate: "2025-12-01",
          isLoading: false,
          hasErrors: false,
          errorMessages: [],
        }),
      );
      renderPage();
      const card = within(await valuationCard());

      const heading = await card.findByText(/^Valuation chart · .*Feb 15, 2026/);
      expect(heading).not.toHaveTextContent("Feb 1, 2026");
    });

    it("keeps its values when moved into the first place", async () => {
      renderPage();
      await valuationCard();
      await openMenu(1);
      await userEvent.click(await screen.findByRole("menuitem", { name: "Move up" }));

      expect(JSON.parse(localStorage.getItem("performance:firstCard")!).kind).toBe("valuation");
      expect(within(await valuationCard()).getByText("$2,500.00")).toBeInTheDocument();
    });
  });
});
