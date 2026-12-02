import { fireEvent, render, screen } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";

import { HoldingType, QuoteMode } from "@/lib/constants";
import type { Holding } from "@/lib/types";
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
      cell?: (context: { row: { original: Holding } }) => ReactNode;
      footer?: (context: {
        table: { getFilteredRowModel: () => { rows: { original: Holding }[] } };
      }) => ReactNode;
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
    const renderFooter = (id: string) => {
      const footer = columns.find((column) => column.id === id)?.footer;
      if (!footer) return null;
      return footer({
        table: { getFilteredRowModel: () => ({ rows: data.map((original) => ({ original })) }) },
      });
    };

    return (
      <div>
        {toolbarActions}
        {data[0] &&
          columns.find((column) => column.id === "symbol")?.cell?.({ row: { original: data[0] } })}
        <div data-testid="column-ids">{columns.map((column) => column.id).join(",")}</div>
        <div data-testid="symbol-name-hidden">
          {String(defaultColumnVisibility?.symbolName === false)}
        </div>
        <div data-testid="closed-cost-basis">{getNumericValue("closedCostBasis")}</div>
        <div data-testid="sale-proceeds">{getNumericValue("saleProceeds")}</div>
        <div data-testid="closing-cash-flow-label">
          {columns.find((column) => column.id === "saleProceeds")?.meta?.label}
        </div>
        <div data-testid="realized-return-cell">{realizedReturnCell}</div>
        <div data-testid="income-cell">
          {data[0] &&
            columns
              .find((column) => column.id === "income")
              ?.cell?.({ row: { original: data[0] } })}
        </div>
        <div data-testid="holding-type-cell">{holdingTypeCell}</div>
        <div data-testid="parent-type-match">{matchesHoldingType("FUND") ? "true" : "false"}</div>
        <div data-testid="exact-type-match">
          {matchesHoldingType("FUND_MUTUAL") ? "true" : "false"}
        </div>
        <div data-testid="cash-pinning">{String(data[0] && pinRowsToTop?.(data[0]))}</div>
        <div data-testid="market-value-total">{renderFooter("marketValue")}</div>
        <div data-testid="total-pnl-total">{renderFooter("totalPnl")}</div>
        <div data-testid="total-return-total">{renderFooter("totalReturn")}</div>
        <div data-testid="symbol-footer">{renderFooter("symbol")}</div>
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

const mocked = vi.hoisted(() => ({ isBalanceHidden: false, baseCurrency: "USD" }));

vi.mock("@/hooks/use-balance-privacy", () => ({
  useBalancePrivacy: () => ({ isBalanceHidden: mocked.isBalanceHidden }),
}));

vi.mock("@/lib/settings-provider", () => ({
  useSettingsContext: () => ({ settings: { baseCurrency: mocked.baseCurrency } }),
}));

vi.mock("react-router-dom", async (importOriginal) => ({
  ...(await importOriginal<typeof import("react-router-dom")>()),
  useNavigate: () => vi.fn(),
}));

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
    ({ local, base, assetDisplay, baseDisplay }) => {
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
          <HoldingsTable holdings={[holding]} isLoading={false} visibilityFilters={["open"]} />
        </TooltipProvider>,
      );

      expect(screen.getByTestId("income-cell")).toHaveTextContent(assetDisplay);
      fireEvent.click(screen.getByRole("button", { name: "Show values in Base Currency" }));
      expect(screen.getByTestId("income-cell")).toHaveTextContent(baseDisplay);
    },
  );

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

  it("totals market value and P&L in base currency across mixed-currency holdings", () => {
    const usHolding: Holding = {
      id: "us-stock",
      accountId: "account-1",
      holdingType: HoldingType.SECURITY,
      quantity: 10,
      localCurrency: "USD",
      baseCurrency: "USD",
      marketValue: { local: 100, base: 100 },
      totalGain: { local: 20, base: 20 },
      weight: 0.25,
      asOfDate: "2026-08-20",
    };
    const euHolding: Holding = {
      id: "eu-stock",
      accountId: "account-1",
      holdingType: HoldingType.SECURITY,
      quantity: 5,
      localCurrency: "EUR",
      baseCurrency: "USD",
      fxRate: 1.1,
      // Foreign holding: local is EUR, base is the already-converted USD value.
      marketValue: { local: 200, base: 220 },
      totalGain: { local: 30, base: 33 },
      weight: 0.55,
      asOfDate: "2026-08-20",
    };

    render(
      <HoldingsTable
        holdings={[usHolding, euHolding]}
        isLoading={false}
        visibilityFilters={["open"]}
      />,
    );

    // 100 + 220: the EUR holding counts at its base value, not its local 200.
    expect(screen.getByTestId("market-value-total")).toHaveTextContent("320");
    expect(screen.getByTestId("total-pnl-total")).toHaveTextContent("53");
    expect(screen.getByTestId("symbol-footer")).toHaveTextContent("Total");
  });

  it("excludes closed positions from the market value total", () => {
    const openHolding: Holding = {
      id: "open-stock",
      accountId: "account-1",
      holdingType: HoldingType.SECURITY,
      quantity: 10,
      localCurrency: "USD",
      baseCurrency: "USD",
      marketValue: { local: 100, base: 100 },
      weight: 1,
      asOfDate: "2026-08-20",
    };
    const closedHolding: Holding = {
      id: "closed-stock",
      accountId: "account-1",
      holdingType: HoldingType.SECURITY,
      isClosed: true,
      quantity: 0,
      localCurrency: "USD",
      baseCurrency: "USD",
      marketValue: { local: 999, base: 999 },
      weight: 0,
      asOfDate: "2026-08-20",
    };

    render(
      <HoldingsTable
        holdings={[openHolding, closedHolding]}
        isLoading={false}
        visibilityFilters={["open"]}
      />,
    );

    const total = screen.getByTestId("market-value-total").textContent ?? "";
    expect(total).toContain("100");
    expect(total).not.toContain("999");
    expect(total).not.toContain("1,099");
  });

  it("shows an unknown total when one holding's base value is unknown", () => {
    const valued: Holding = {
      id: "valued-stock",
      accountId: "account-1",
      holdingType: HoldingType.SECURITY,
      quantity: 10,
      localCurrency: "USD",
      baseCurrency: "USD",
      marketValue: { local: 100, base: 100 },
      totalGain: { local: 20, base: 20 },
      totalReturn: { local: 25, base: 25 },
      weight: 0.5,
      asOfDate: "2026-08-20",
    };
    const unconverted: Holding = {
      id: "unconverted-stock",
      accountId: "account-1",
      holdingType: HoldingType.SECURITY,
      quantity: 5,
      localCurrency: "EUR",
      baseCurrency: "USD",
      // No exchange rate: the local value is known, the base value is not. The
      // gain converts, but the income does not, so the return stays unknown.
      marketValue: { local: 200, base: null },
      totalGain: { local: 30, base: 30 },
      totalReturn: { local: 35, base: null },
      weight: null,
      asOfDate: "2026-08-20",
    };

    render(
      <HoldingsTable
        holdings={[valued, unconverted]}
        isLoading={false}
        visibilityFilters={["open"]}
      />,
    );

    expect(screen.getByTestId("market-value-total")).toHaveTextContent("—");
    expect(screen.getByTestId("total-pnl-total")).toHaveTextContent("50");
    // The known gain must not stand in for the unknown return.
    expect(screen.getByTestId("total-return-total")).toHaveTextContent("—");
  });

  it("labels totals with the holdings' base currency while settings already name a new one", () => {
    mocked.baseCurrency = "EUR";
    try {
      const holding: Holding = {
        id: "us-stock",
        accountId: "account-1",
        holdingType: HoldingType.SECURITY,
        quantity: 10,
        localCurrency: "USD",
        baseCurrency: "USD",
        marketValue: { local: 100, base: 100 },
        weight: 1,
        asOfDate: "2026-08-20",
      };

      render(<HoldingsTable holdings={[holding]} isLoading={false} visibilityFilters={["open"]} />);

      const total = screen.getByTestId("market-value-total").textContent ?? "";
      expect(total).toContain("USD");
      expect(total).not.toContain("EUR");
    } finally {
      mocked.baseCurrency = "USD";
    }
  });

  it("keeps a masked gain total neutral", () => {
    mocked.isBalanceHidden = true;
    try {
      const holding: Holding = {
        id: "losing-stock",
        accountId: "account-1",
        holdingType: HoldingType.SECURITY,
        quantity: 10,
        localCurrency: "USD",
        baseCurrency: "USD",
        marketValue: { local: 80, base: 80 },
        totalGain: { local: -20, base: -20 },
        weight: 1,
        asOfDate: "2026-08-20",
      };

      render(<HoldingsTable holdings={[holding]} isLoading={false} visibilityFilters={["open"]} />);

      const footer = screen.getByTestId("total-pnl-total");
      expect(footer).toHaveTextContent("••••");
      expect(footer.querySelector(".text-loss, .text-gain")).toBeNull();
    } finally {
      mocked.isBalanceHidden = false;
    }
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
