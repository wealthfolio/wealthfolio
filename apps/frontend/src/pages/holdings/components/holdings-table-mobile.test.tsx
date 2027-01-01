import userEvent from "@testing-library/user-event";
import { useHoldingCurrency } from "./holding-currency";
import { fireEvent, render, screen, within } from "@/test/render";
import { HoldingType, QuoteMode } from "@/lib/constants";
import type { Holding } from "@/lib/types";
import { MemoryRouter, Route, Routes, useLocation } from "react-router-dom";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { HoldingsTableMobile } from "./holdings-table-mobile";

vi.mock("@/components/ticker-avatar", () => ({
  TickerAvatar: () => <div data-testid="ticker-avatar" />,
}));
vi.mock("@/hooks/use-balance-privacy", () => ({
  useBalancePrivacy: () => ({ isBalanceHidden: false }),
}));
vi.mock("./holdings-mobile-filter-sheet", () => ({ HoldingsMobileFilterSheet: () => null }));
vi.mock("./cash-holdings-sheet", () => ({
  CashHoldingsSheet: ({ currency, onClose }: { currency: string; onClose: () => void }) => (
    <div role="dialog" aria-label={`Cash (${currency})`}>
      <button onClick={onClose}>Close cash</button>
    </div>
  ),
}));

const security = {
  id: "holding-1",
  holdingType: "security",
  localCurrency: "USD",
  instrument: { id: "asset/with space", symbol: "TEST", name: "Test investment" },
} as Holding;
const cash = {
  id: "$CASH-USD",
  holdingType: "cash",
  localCurrency: "USD",
  instrument: { id: "$CASH-USD", symbol: "$CASH-USD" },
} as Holding;

function Detail() {
  const { state } = useLocation();
  const { holding } = state as { holding: Holding };
  return <div role="status">{holding.id}</div>;
}

it("opens cash details and preserves security link navigation", () => {
  render(
    <MemoryRouter initialEntries={["/holdings"]}>
      <Routes>
        <Route
          path="/holdings"
          element={
            <HoldingsTableMobile
              holdings={[security, cash]}
              isLoading={false}
              selectedTypes={[]}
              setSelectedTypes={vi.fn()}
              accountFilter={{ type: "all" }}
              onAccountScopeChange={vi.fn()}
              accounts={[]}
              portfolios={[]}
              showAccountScope={false}
              showSearch={false}
              showFilterButton={false}
            />
          }
        />
        <Route path="/holdings/:id" element={<Detail />} />
      </Routes>
    </MemoryRouter>,
  );
  const link = screen.getByRole("link", { name: /TEST/ });
  expect(link).toHaveAttribute("href", "/holdings/asset%2Fwith%20space");
  expect(screen.getAllByRole("link")).toHaveLength(1);
  fireEvent.click(screen.getByRole("button", { name: "Details for Cash (USD)" }));
  expect(screen.getByRole("dialog", { name: "Cash (USD)" })).toBeInTheDocument();
  fireEvent.click(screen.getByRole("button", { name: "Close cash" }));
  expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
  fireEvent.click(link);
  expect(screen.getByRole("status")).toHaveTextContent("holding-1");
});

const cashHolding: Holding = {
  id: "cash-usd",
  accountId: "account-1",
  holdingType: HoldingType.CASH,
  instrument: {
    id: "cash:USD",
    symbol: "USD",
    name: "Cash (USD)",
    currency: "USD",
    quoteMode: QuoteMode.MANUAL,
  },
  quantity: 250,
  localCurrency: "USD",
  baseCurrency: "USD",
  marketValue: { local: 250, base: 250 },
  weight: 0.25,
  asOfDate: "2026-08-18",
};

const stock = (symbol: string, value: number, fields: Partial<Holding> = {}): Holding => ({
  ...cashHolding,
  id: symbol,
  holdingType: HoldingType.SECURITY,
  instrument: {
    id: symbol,
    symbol,
    name: `${symbol} Inc.`,
    currency: "USD",
    quoteMode: QuoteMode.MARKET,
  },
  quantity: 1,
  marketValue: { local: value, base: value },
  totalGain: { local: 40, base: 40 },
  totalGainPct: 0.1,
  realizedGain: { local: 15, base: 15 },
  weight: 0.5,
  ...fields,
});

describe("HoldingsTableMobile", () => {
  beforeEach(() => localStorage.clear());

  const renderList = (holdings: Holding[]) =>
    render(
      <MemoryRouter>
        <HoldingsTableMobile
          holdings={holdings}
          isLoading={false}
          selectedTypes={[]}
          setSelectedTypes={vi.fn()}
          accountFilter={{ type: "all" }}
          onAccountScopeChange={vi.fn()}
          accounts={[]}
          portfolios={[]}
          showRealizedPnl
        />
      </MemoryRouter>,
    );

  it("groups cash apart, totals each group and says what the gains measure", () => {
    renderList([stock("SMALL", 100), cashHolding, stock("BIG", 300)]);
    const cashGroup = screen.getByRole("region", { name: /^Cash/ });
    const investments = screen.getByRole("region", { name: /^Investments.*400\.00/ });
    expect(within(cashGroup).getByRole("button")).toBeInTheDocument();
    expect(within(investments).getByText("P&L")).toBeInTheDocument();
    expect(
      within(investments)
        .getAllByRole("link")
        .map((row) => row.textContent),
    ).toEqual([expect.stringContaining("BIG"), expect.stringContaining("SMALL")]);
    expect(within(investments).getAllByRole("link")[0]).toHaveTextContent("+$40.00+10.00%");
  });

  it("leaves out a total it cannot know", () => {
    renderList([stock("A", 100), stock("B", 300, { weight: undefined })]);
    expect(screen.getByRole("region", { name: "Investments" })).toBeInTheDocument();
  });

  it("totals investment rows in the selected display currency", async () => {
    const positions = [
      stock("LOCAL", 1000, {
        localCurrency: "ARS",
        baseCurrency: "USD",
        marketValue: { local: 1000, base: 8 },
        weight: 0.4,
      }),
      stock("DOLLAR", 10, {
        localCurrency: "USD",
        baseCurrency: "USD",
        marketValue: { local: 10, base: 10 },
        weight: 0.6,
      }),
    ];
    function MobileTable() {
      const holdingCurrency = useHoldingCurrency("USD", positions, [
        {
          id: "fx",
          source: "MANUAL",
          fromCurrency: "USD",
          toCurrency: "ARS",
          rate: 100,
          timestamp: "2026-01-01",
        },
      ]);
      return (
        <MemoryRouter>
          <HoldingsTableMobile
            holdings={positions}
            isLoading={false}
            selectedTypes={[]}
            setSelectedTypes={vi.fn()}
            accountFilter={{ type: "all" }}
            onAccountScopeChange={vi.fn()}
            accounts={[]}
            portfolios={[]}
            holdingCurrency={holdingCurrency}
          />
        </MemoryRouter>
      );
    }
    render(<MobileTable />);
    expect(screen.getByRole("region", { name: /^Investments.*\$18\.00/ })).toBeInTheDocument();
    const user = userEvent.setup();
    await user.click(screen.getByRole("button", { name: /show values in/i }));
    await user.click(await screen.findByRole("menuitemradio", { name: "ARS" }));
    expect(screen.getByRole("region", { name: /^Investments.*2,000\.00/ })).toBeInTheDocument();
  });

  it("shows realized P&L and weight once they are switched on", async () => {
    renderList([stock("A", 100)]);
    const row = screen.getByRole("link");
    expect(row).not.toHaveTextContent("Realized P&L");
    fireEvent.click(screen.getByRole("button", { name: "Display Options" }));
    fireEvent.click(await screen.findByRole("switch", { name: "Realized P&L" }));
    fireEvent.click(screen.getByRole("switch", { name: "Weight" }));
    expect(row).toHaveTextContent("Realized P&L +$15.00");
    expect(row).toHaveTextContent("50.00% · A Inc.");

    fireEvent.click(screen.getByRole("button", { name: "Daily" }));
    expect(row).not.toHaveTextContent("Realized P&L");
    expect(screen.queryByRole("switch", { name: "Realized P&L" })).not.toBeInTheDocument();
  });

  it("converts the cash display while keeping details in the original currency", async () => {
    function MobileTable() {
      const holdingCurrency = useHoldingCurrency(
        "USD",
        [cashHolding],
        [
          {
            id: "fx",
            source: "MANUAL",
            fromCurrency: "USD",
            toCurrency: "ARS",
            rate: 10,
            timestamp: "2026-01-01",
          },
        ],
      );
      return (
        <div dir="rtl">
          <HoldingsTableMobile
            holdings={[cashHolding]}
            isLoading={false}
            selectedTypes={[]}
            setSelectedTypes={vi.fn()}
            accountFilter={{ type: "all" }}
            onAccountScopeChange={vi.fn()}
            accounts={[]}
            portfolios={[]}
            holdingCurrency={holdingCurrency}
          />
        </div>
      );
    }
    render(<MobileTable />);
    const user = userEvent.setup();
    await user.click(screen.getByRole("button", { name: /show values in/i }));
    await user.click(await screen.findByRole("menuitemradio", { name: "ARS" }));
    const cashButton = screen.getByRole("button", { name: "Details for Cash (USD)" });
    expect(cashButton).toHaveTextContent("2,500.00");
    fireEvent.click(cashButton);
    expect(screen.getByRole("dialog", { name: "Cash (USD)" })).toBeInTheDocument();
  });

  it("reorders positions by displayed market value when switching currencies", async () => {
    const positions = [
      {
        ...security,
        id: "local",
        localCurrency: "ARS",
        baseCurrency: "USD",
        quantity: 1,
        marketValue: { local: 1200, base: 8 },
      },
      {
        ...security,
        id: "dollar",
        baseCurrency: "USD",
        quantity: 1,
        marketValue: { local: 10, base: 10 },
        instrument: { ...security.instrument!, symbol: "OTHER" },
      },
    ];
    function Table() {
      const holdingCurrency = useHoldingCurrency("USD", positions, [
        {
          id: "fx",
          source: "MANUAL",
          fromCurrency: "USD",
          toCurrency: "ARS",
          rate: 100,
          timestamp: "2026-01-01",
        },
      ]);
      return (
        <MemoryRouter>
          <HoldingsTableMobile
            holdings={positions}
            holdingCurrency={holdingCurrency}
            isLoading={false}
            selectedTypes={[]}
            setSelectedTypes={vi.fn()}
            accountFilter={{ type: "all" }}
            onAccountScopeChange={vi.fn()}
            accounts={[]}
            portfolios={[]}
          />
        </MemoryRouter>
      );
    }
    render(<Table />);
    // Default Asset Currency view displays local amounts but sorts by comparable base value.
    const defaultLinks = screen.getAllByRole("link");
    expect(defaultLinks[0]).toHaveTextContent("OTHER");
    expect(defaultLinks[1]).toHaveTextContent("TEST");
    expect(defaultLinks[1]).toHaveTextContent("1,200.00");
    await userEvent.click(screen.getByRole("button", { name: /show values in/i }));
    await userEvent.click(await screen.findByRole("menuitemradio", { name: "ARS" }));
    expect(screen.getAllByRole("link")[0]).toHaveTextContent("TEST");
    await userEvent.click(screen.getByRole("button", { name: /show values in/i }));
    await userEvent.click(await screen.findByRole("menuitemradio", { name: "USD" }));
    expect(screen.getAllByRole("link")[0]).toHaveTextContent("OTHER");
  });

  it("shows unrealized P&L, which a closed position has none of", async () => {
    const unrealized = { unrealizedGain: { local: 25, base: 25 }, unrealizedGainPct: 0.05 };
    renderList([
      stock("A", 100, unrealized),
      stock("B", 0, { quantity: 0, isClosed: true, unrealizedGain: { local: 0, base: 0 } }),
    ]);
    const [open, closed] = screen.getAllByRole("link");
    expect(open).not.toHaveTextContent("+$25.00");

    fireEvent.click(screen.getByRole("button", { name: "Display Options" }));
    fireEvent.click(await screen.findByRole("button", { name: "Unrealized P&L" }));
    expect(open).toHaveTextContent("+$25.00");
    expect(open).toHaveTextContent("5.00%");
    expect(closed).not.toHaveTextContent("$0.00");
    expect(screen.getByRole("region", { name: /Investments/ })).toHaveTextContent("Unrealized P&L");
  });

  it("does not reopen cash details when a removed balance returns", () => {
    const view = (holdings: Holding[]) => (
      <HoldingsTableMobile
        holdings={holdings}
        isLoading={false}
        selectedTypes={[]}
        setSelectedTypes={vi.fn()}
        accountFilter={{ type: "all" }}
        onAccountScopeChange={vi.fn()}
        accounts={[]}
        portfolios={[]}
        showAccountScope={false}
        showSearch={false}
        showFilterButton={false}
      />
    );
    const { rerender } = render(view([cashHolding]));
    fireEvent.click(screen.getByRole("button", { name: "Details for Cash (USD)" }));
    expect(screen.getByRole("dialog")).toBeInTheDocument();
    rerender(view([]));
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
    rerender(view([cashHolding]));
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "Details for Cash (USD)" }));
    expect(screen.getByRole("dialog")).toBeInTheDocument();
  });

  it("keeps its controls available while holdings load", () => {
    render(
      <HoldingsTableMobile
        holdings={[]}
        isLoading
        selectedTypes={[]}
        setSelectedTypes={vi.fn()}
        accountFilter={{ type: "all" }}
        onAccountScopeChange={vi.fn()}
        accounts={[]}
        portfolios={[]}
        toolbarActions={<button type="button">Open actions</button>}
      />,
    );

    expect(screen.getByPlaceholderText("Search...")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Open holdings filters" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Open actions" })).toBeInTheDocument();
    expect(screen.queryByText("No positions found")).not.toBeInTheDocument();
  });

  it("shows portfolio weight below a cash balance", () => {
    render(
      <HoldingsTableMobile
        holdings={[cashHolding]}
        isLoading={false}
        selectedTypes={[]}
        setSelectedTypes={vi.fn()}
        accountFilter={{ type: "all" }}
        onAccountScopeChange={vi.fn()}
        accounts={[]}
        portfolios={[]}
        showSearch={false}
        showFilterButton={false}
      />,
    );

    expect(screen.getByText("Weight 25.00%")).toBeInTheDocument();
  });

  it("suggests changing filters when closed positions are hidden", () => {
    render(
      <HoldingsTableMobile
        holdings={[]}
        isLoading={false}
        selectedTypes={[]}
        setSelectedTypes={vi.fn()}
        accountFilter={{ type: "all" }}
        onAccountScopeChange={vi.fn()}
        accounts={[]}
        portfolios={[]}
        hasHiddenPositions
      />,
    );

    expect(screen.getByText("Try adjusting your search or filter criteria.")).toBeInTheDocument();
    expect(
      screen.queryByText("Add activities to see your positions here."),
    ).not.toBeInTheDocument();
  });
});
