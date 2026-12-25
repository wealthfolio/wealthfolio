import { fireEvent, render, screen } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";

import { HoldingType, QuoteMode } from "@/lib/constants";
import userEvent from "@testing-library/user-event";
import { useHoldingCurrency } from "./holding-currency";
import type { Holding, ExchangeRate } from "@/lib/types";
import { TooltipProvider } from "@wealthfolio/ui/components/ui/tooltip";
import type { ReactNode } from "react";

import { HoldingsTable } from "./holdings-table";

vi.mock("@wealthfolio/ui/components/ui/data-table", () => ({
  DataTable: ({
    columns,
    data,
    defaultColumnVisibility,
    pinRowsToTop,
    toolbarActions,
  }: {
    columns: {
      id?: string;
      accessorFn?: (row: Holding, index: number) => unknown;
      cell?: (context: { row: { original: Holding }; getValue?: () => unknown }) => ReactNode;
      meta?: { label?: string };
      filterFn?: (
        row: { getValue: (id: string) => unknown },
        id: string,
        value: string[],
      ) => boolean;
    }[];
    data: Holding[];
    defaultColumnVisibility?: Record<string, boolean>;
    pinRowsToTop?: (row: Holding) => boolean;
    toolbarActions?: ReactNode;
  }) => {
    const getValue = (id: string) =>
      data[0] == null
        ? undefined
        : columns.find((column) => column.id === id)?.accessorFn?.(data[0], 0);
    const getNumericValue = (id: string) => {
      const value = getValue(id);
      return typeof value === "number" ? value : "";
    };
    const holdingTypeColumn = columns.find((column) => column.id === "holdingType");
    const holdingTypeCell =
      data[0] && holdingTypeColumn?.cell
        ? holdingTypeColumn.cell({ row: { original: data[0] } })
        : null;
    const realizedReturnColumn = columns.find((column) => column.id === "realizedReturn");
    const realizedReturnCell =
      data[0] && realizedReturnColumn?.cell
        ? realizedReturnColumn.cell({ row: { original: data[0] } })
        : null;
    const matchesHoldingType = (value: string) =>
      holdingTypeColumn?.filterFn?.({ getValue: () => getValue("holdingType") }, "holdingType", [
        value,
      ]) ?? false;

    return (
      <div>
        {toolbarActions}
        {data[0] &&
          columns.find((column) => column.id === "symbol")?.cell?.({ row: { original: data[0] } })}
        <div data-testid="column-ids">{columns.map((column) => column.id).join(",")}</div>
        <div data-testid="symbol-name-hidden">
          {String(defaultColumnVisibility?.symbolName === false)}
        </div>
        <div data-testid="book-cost-values">
          {data
            .map((holding, index) =>
              columns.find((column) => column.id === "bookValue")?.accessorFn?.(holding, index),
            )
            .join(",")}
        </div>
        <div data-testid="sort-values">
          {[
            "marketValue",
            "dayPnl",
            "unrealizedPnl",
            "realizedPnl",
            "totalPnl",
            "totalReturn",
            "income",
          ]
            .map(getNumericValue)
            .join(",")}
        </div>
        <div data-testid="closed-cost-basis">{getNumericValue("closedCostBasis")}</div>
        <div data-testid="sale-proceeds">{getNumericValue("saleProceeds")}</div>
        <div data-testid="closing-cash-flow-label">
          {columns.find((column) => column.id === "saleProceeds")?.meta?.label}
        </div>
        <div data-testid="realized-return-cell">{realizedReturnCell}</div>
        {["bookValue", "totalPnl", "totalReturn", "marketValue"].map((id) => (
          <div key={id} data-testid={id}>
            {data[0] &&
              columns
                .find((column) => column.id === id)
                ?.cell?.({ row: { original: data[0] }, getValue: () => getValue(id) })}
          </div>
        ))}
        <div data-testid="income-cell">
          {data[0] &&
            columns
              .find((column) => column.id === "income")
              ?.cell?.({ row: { original: data[0] }, getValue: () => getValue("income") })}
        </div>
        <div data-testid="holding-type-cell">{holdingTypeCell}</div>
        <div data-testid="parent-type-match">{matchesHoldingType("FUND") ? "true" : "false"}</div>
        <div data-testid="exact-type-match">
          {matchesHoldingType("FUND_MUTUAL") ? "true" : "false"}
        </div>
        <div data-testid="cash-pinning">{String(data[0] && pinRowsToTop?.(data[0]))}</div>
      </div>
    );
  },
}));

vi.mock("@/components/ticker-avatar", () => ({ TickerAvatar: () => null }));
vi.mock("./cash-holdings-sheet", () => ({
  CashHoldingsSheet: ({ currency, onClose }: { currency: string; onClose: () => void }) => (
    <div role="dialog" aria-label={`Cash (${currency})`}>
      <button onClick={onClose}>Close cash</button>
    </div>
  ),
}));

vi.mock("@/hooks/use-balance-privacy", () => ({
  useBalancePrivacy: () => ({ isBalanceHidden: false }),
}));

vi.mock("@/lib/settings-provider", () => ({
  useSettingsContext: () => ({ settings: { baseCurrency: "USD" } }),
}));

vi.mock("react-router-dom", async (importOriginal) => ({
  ...(await importOriginal<typeof import("react-router-dom")>()),
  useNavigate: () => vi.fn(),
}));

function CurrencyTable({
  holdings,
  exchangeRates = [],
}: {
  holdings: Holding[];
  exchangeRates?: ExchangeRate[];
}) {
  const holdingCurrency = useHoldingCurrency("USD", holdings, exchangeRates);
  return <HoldingsTable holdings={holdings} isLoading={false} holdingCurrency={holdingCurrency} />;
}
async function chooseCurrency(code: string) {
  await userEvent.click(screen.getByRole("button", { name: /show values in/i }));
  await userEvent.click(await screen.findByRole("menuitemradio", { name: code }));
}

describe("HoldingsTable columns", () => {
  it("uses market columns for open positions", () => {
    render(<HoldingsTable holdings={[]} isLoading={false} visibilityFilters={["open"]} />);

    const columnIds = screen.getByTestId("column-ids").textContent;
    expect(columnIds).toContain("marketPrice");
    expect(columnIds).toContain("marketValue");
    expect(columnIds).not.toContain("saleProceeds");
  });

  it.each([
    { local: null, base: 0, assetDisplay: "—", baseDisplay: "0.00" },
    { local: 0, base: null, assetDisplay: "0.00", baseDisplay: "—" },
  ])(
    "distinguishes unavailable income from zero in both currencies ($local, $base)",
    async ({ local, base, assetDisplay, baseDisplay }) => {
      const holding: Holding = {
        id: "open-position",
        accountId: "account-1",
        holdingType: HoldingType.SECURITY,
        isClosed: false,
        quantity: 1,
        localCurrency: "CAD",
        baseCurrency: "USD",
        marketValue: { local: 100, base: 75 },
        income: { local, base },
        weight: 1,
        asOfDate: "2026-12-08",
      };

      render(
        <TooltipProvider>
          <CurrencyTable holdings={[holding]} />
        </TooltipProvider>,
      );

      expect(screen.getByTestId("income-cell")).toHaveTextContent(assetDisplay);
      await chooseCurrency("USD");
      expect(screen.getByTestId("income-cell")).toHaveTextContent(baseDisplay);
    },
  );

  it("uses native costs and returns when the selected currency matches the asset", async () => {
    const holding: Holding = {
      id: "position",
      accountId: "account",
      holdingType: HoldingType.SECURITY,
      quantity: 1,
      localCurrency: "ars",
      baseCurrency: "USD",
      marketValue: { local: 1200, base: 12 },
      costBasis: { local: 1000, base: 8 },
      returnBasis: { local: 1000, base: 8 },
      dayChange: { local: 20, base: 0.4 },
      unrealizedGain: { local: 150, base: 3 },
      realizedGain: { local: 50, base: 1 },
      income: { local: 10, base: 0.2 },
      totalGain: { local: 200, base: 4 },
      totalGainPct: 0.2,
      totalReturn: { local: 200, base: 4 },
      totalReturnPct: 0.2,
      weight: 1,
      asOfDate: "2026-01-01",
    };
    const dollarHolding = {
      ...holding,
      id: "dollar",
      localCurrency: "USD",
      costBasis: { local: 10, base: 10 },
    };
    render(
      <CurrencyTable
        holdings={[holding, dollarHolding]}
        exchangeRates={[
          {
            id: "fx",
            source: "MANUAL",
            fromCurrency: "USD",
            toCurrency: "ARS",
            rate: 100,
            timestamp: "2026-01-01",
          },
        ]}
      />,
    );
    expect(screen.getByTestId("book-cost-values")).toHaveTextContent("8,10");
    expect(screen.getByTestId("sort-values")).toHaveTextContent("12,0.4,3,1,4,4,0.2");
    expect(screen.getByTestId("bookValue")).toHaveTextContent("1,000.00");
    await chooseCurrency("USD");
    expect(screen.getByTestId("sort-values")).toHaveTextContent("12,0.4,3,1,4,4,0.2");
    expect(screen.getByTestId("book-cost-values")).toHaveTextContent("8,10");
    expect(screen.getByTestId("bookValue")).toHaveTextContent("8.00");
    expect(screen.getByTestId("totalReturn")).toHaveTextContent(/50(?:\.00)?%/);
    await chooseCurrency("ARS");
    expect(screen.getByTestId("sort-values")).toHaveTextContent("1200,20,150,50,200,200,10");
    expect(screen.getByTestId("book-cost-values")).toHaveTextContent("1000,1000");
    expect(screen.getByTestId("bookValue")).toHaveTextContent("1,000.00");
    expect(screen.getByTestId("totalPnl")).toHaveTextContent("200.00");
    expect(screen.getByTestId("totalReturn")).toHaveTextContent(/20(?:\.00)?%/);
  });

  it("can show a second currency when all holdings use the base currency", async () => {
    const holding: Holding = {
      id: "position",
      accountId: "account",
      holdingType: HoldingType.SECURITY,
      quantity: 1,
      localCurrency: "USD",
      baseCurrency: "USD",
      marketValue: { local: 100, base: 100 },
      income: { local: 2, base: 2 },
      costBasis: { local: 80, base: 80 },
      returnBasis: { local: 80, base: 80 },
      totalGain: { local: 20, base: 20 },
      totalGainPct: 0.25,
      weight: 1,
      asOfDate: "2026-01-01",
    };
    render(
      <CurrencyTable
        holdings={[holding]}
        exchangeRates={[
          {
            id: "fx",
            source: "MANUAL",
            fromCurrency: "ARS",
            toCurrency: "USD",
            rate: 0.01,
            timestamp: "2026-01-01",
          },
        ]}
      />,
    );
    await chooseCurrency("ARS");
    expect(screen.getByTestId("marketValue")).toHaveTextContent("10,000.00");
    expect(screen.getByTestId("bookValue")).toHaveTextContent("8,000.00");
    expect(screen.getByTestId("totalPnl")).toHaveTextContent("2,000.00");
    expect(screen.getByTestId("totalPnl")).toHaveTextContent(/25(?:\.00)?%/);
    expect(screen.getByTestId("income-cell")).toHaveTextContent("200.00");
    await chooseCurrency("USD");
    expect(screen.getByTestId("income-cell")).toHaveTextContent("2.00");
  });

  it("uses realized-performance columns for closed positions", () => {
    render(<HoldingsTable holdings={[]} isLoading={false} visibilityFilters={["closed"]} />);

    expect(screen.getByTestId("column-ids")).toHaveTextContent(
      [
        "symbol",
        "closedCostBasis",
        "saleProceeds",
        "closedRealizedPnl",
        "realizedReturn",
        "symbolName",
        "holdingType",
        "currency",
        "actions",
      ].join(","),
    );
    expect(screen.getByTestId("symbol-name-hidden")).toHaveTextContent("true");
  });

  it("derives closing cash flow from disposed cost basis and realized gain", () => {
    const holding: Holding = {
      id: "closed-position",
      accountId: "account-1",
      holdingType: HoldingType.SECURITY,
      isClosed: true,
      quantity: 0,
      localCurrency: "USD",
      baseCurrency: "USD",
      marketValue: { local: 0, base: 0 },
      costBasis: { local: 0, base: 0 },
      returnBasis: { local: 100, base: 125 },
      realizedGain: { local: 20, base: 25 },
      weight: 0,
      asOfDate: "2026-08-18",
    };

    render(<HoldingsTable holdings={[holding]} isLoading={false} visibilityFilters={["closed"]} />);

    expect(screen.getByTestId("closed-cost-basis")).toHaveTextContent("125");
    expect(screen.getByTestId("sale-proceeds")).toHaveTextContent("150");
    expect(screen.getByTestId("closing-cash-flow-label")).toHaveTextContent("Closing Cash Flow");
    expect(screen.getByTestId("realized-return-cell")).toHaveTextContent("—");
  });

  it("keeps the closing cash flow signed for a closed short position", () => {
    const holding: Holding = {
      id: "closed-short-position",
      accountId: "account-1",
      holdingType: HoldingType.SECURITY,
      isClosed: true,
      quantity: 0,
      localCurrency: "USD",
      baseCurrency: "USD",
      marketValue: { local: 0, base: 0 },
      costBasis: { local: 0, base: 0 },
      returnBasis: { local: -1000, base: -1000 },
      realizedGain: { local: 200, base: 200 },
      realizedGainPct: 0.2,
      weight: 0,
      asOfDate: "2026-08-18",
    };

    render(<HoldingsTable holdings={[holding]} isLoading={false} visibilityFilters={["closed"]} />);

    expect(screen.getByTestId("closed-cost-basis")).toHaveTextContent("-1000");
    expect(screen.getByTestId("sale-proceeds")).toHaveTextContent("-800");
  });

  it("renders a localized asset type and matches its taxonomy key exactly", () => {
    const holding: Holding = {
      id: "mutual-fund",
      accountId: "account-1",
      holdingType: HoldingType.SECURITY,
      quantity: 1,
      localCurrency: "USD",
      baseCurrency: "USD",
      marketValue: { local: 100, base: 100 },
      weight: 1,
      asOfDate: "2026-08-18",
      instrument: {
        id: "asset-mutual-fund",
        symbol: "FUND",
        currency: "USD",
        quoteMode: QuoteMode.MARKET,
        classifications: {
          assetType: {
            id: "FUND_MUTUAL",
            taxonomyId: "instrument_type",
            name: "Mutual Fund",
            key: "FUND_MUTUAL",
            color: "#000000",
            sortOrder: 1,
            createdAt: "2026-08-18",
            updatedAt: "2026-08-18",
          },
          assetClasses: [],
          sectors: [],
          regions: [],
          customGroups: [],
        },
      },
    };

    render(<HoldingsTable holdings={[holding]} isLoading={false} visibilityFilters={["open"]} />);

    expect(screen.getByTestId("holding-type-cell")).toHaveTextContent("Mutual Fund");
    expect(screen.getByTestId("parent-type-match")).toHaveTextContent("false");
    expect(screen.getByTestId("exact-type-match")).toHaveTextContent("true");
  });

  it("keeps cash sortable and opens its account breakdown", () => {
    const cashHolding: Holding = {
      id: "cash-usd",
      accountId: "account-1",
      holdingType: HoldingType.CASH,
      quantity: 100,
      localCurrency: "USD",
      baseCurrency: "USD",
      marketValue: { local: 100, base: 100 },
      weight: 0.1,
      asOfDate: "2026-08-20",
    };

    render(
      <HoldingsTable holdings={[cashHolding]} isLoading={false} visibilityFilters={["open"]} />,
    );

    expect(screen.getByTestId("cash-pinning")).toHaveTextContent("undefined");
    fireEvent.click(screen.getByRole("button", { name: "Details for Cash (USD)" }));
    expect(screen.getByRole("dialog", { name: "Cash (USD)" })).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "Close cash" }));
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
  });

  it("does not reopen cash details when a removed balance returns", () => {
    const cash: Holding = {
      id: "cash-usd",
      accountId: "account-1",
      holdingType: HoldingType.CASH,
      quantity: 100,
      localCurrency: "USD",
      baseCurrency: "USD",
      marketValue: { local: 100, base: 100 },
      weight: 0.1,
      asOfDate: "2026-08-20",
    };
    const view = (holdings: Holding[]) => <HoldingsTable holdings={holdings} isLoading={false} />;
    const { rerender } = render(view([cash]));
    fireEvent.click(screen.getByRole("button", { name: "Details for Cash (USD)" }));
    expect(screen.getByRole("dialog")).toBeInTheDocument();
    rerender(view([]));
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
    rerender(view([cash]));
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "Details for Cash (USD)" }));
    expect(screen.getByRole("dialog")).toBeInTheDocument();
  });
});
