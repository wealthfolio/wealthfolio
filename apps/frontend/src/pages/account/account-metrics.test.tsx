import type { AccountValuation, PerformanceResult } from "@/lib/types";
import { render, screen } from "@/test/render";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";
import AccountMetrics from "./account-metrics";

vi.mock("@/hooks/use-return-method", () => ({
  useReturnMethod: () => ({ returnView: "twr", setReturnView: vi.fn() }),
}));

vi.mock("@/pages/account/performance-grid", () => ({
  PerformanceGrid: ({ onOpenRisk }: { onOpenRisk?: () => void }) => (
    <div>
      performance-grid
      {onOpenRisk && (
        <button type="button" onClick={onOpenRisk}>
          open-risk
        </button>
      )}
    </div>
  ),
}));

vi.mock("@/pages/performance/risk-detail-sheet", () => ({
  RiskDetailSheet: ({ open, itemName }: { open: boolean; itemName?: string }) =>
    open ? <div role="dialog">{`risk:${itemName}`}</div> : null,
}));

vi.mock("./use-balance-update", () => ({
  useBalanceUpdate: () => ({
    updateBalance: vi.fn(),
    isPending: false,
  }),
}));

vi.mock("@wealthfolio/ui", async (importOriginal) => {
  const actual = await importOriginal<typeof import("@wealthfolio/ui")>();
  const Passthrough = ({ children }: { children?: React.ReactNode }) => <>{children}</>;
  const Icon = () => <span>icon</span>;

  return {
    ...actual,
    Button: ({ children }: { children?: React.ReactNode }) => <button>{children}</button>,
    Card: Passthrough,
    CardContent: Passthrough,
    CardFooter: Passthrough,
    CardHeader: Passthrough,
    CardTitle: Passthrough,
    GainAmount: ({ value }: { value: number }) => <span>{`gain-amount:${value}`}</span>,
    GainPercent: ({ value }: { value: number }) => <span>{`gain-percent:${value}`}</span>,
    Icons: {
      Check: Icon,
      Close: Icon,
      Pencil: Icon,
      Spinner: Icon,
    },
    MoneyInput: () => <input aria-label="money" />,
    PrivacyAmount: ({ value, currency }: { value: number; currency: string }) => (
      <span>{`value:${currency}:${value}`}</span>
    ),
    Separator: () => <span>|</span>,
    Skeleton: () => <div>loading</div>,
    Tooltip: Passthrough,
    TooltipContent: Passthrough,
    TooltipProvider: Passthrough,
    TooltipTrigger: Passthrough,
  };
});

function createValuation(overrides: Partial<AccountValuation> = {}): AccountValuation {
  return {
    id: "valuation-1",
    accountId: "account-1",
    valuationDate: "2026-06-01",
    accountCurrency: "USD",
    baseCurrency: "USD",
    fxRateToBase: 1,
    cashBalance: 0,
    investmentMarketValue: 0,
    totalValue: 0,
    costBasis: 0,
    bookBasis: 0,
    netContribution: 0,
    cashBalanceBase: 0,
    investmentMarketValueBase: 0,
    totalValueBase: 0,
    costBasisBase: 0,
    bookBasisBase: 0,
    netContributionBase: 0,
    externalInflowBase: 0,
    externalOutflowBase: 0,
    externalFlowSource: "UNKNOWN",
    performanceEligibleValueBase: 0,
    valueStatus: "complete",
    basisStatus: "notApplicable",
    calculatedAt: "2026-06-01T00:00:00Z",
    ...overrides,
  };
}

function createPerformance(overrides: Partial<PerformanceResult> = {}): PerformanceResult {
  return {
    scope: { id: "account-1", currency: "USD" },
    period: { startDate: "2026-06-01", endDate: "2026-06-30" },
    returns: { twr: {}, moneyWeighted: {}, returnOnCost: {} },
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
    risk: {},
    dataQuality: { status: "partial", warnings: [], notApplicableReasons: [] },
    basisStatus: "complete",
    summary: {
      amount: null,
      basis: "bookBasis",
      quality: "partial",
      amountStatus: "unavailable",
      basisStatus: "complete",
      reasons: [],
    },
    ...overrides,
  };
}

describe("AccountMetrics", () => {
  it("keeps the risk details open while a refresh shows the skeleton", async () => {
    const props = {
      valuation: createValuation(),
      performance: createPerformance(),
      accountName: "Brokerage",
    };
    const { rerender } = render(<AccountMetrics {...props} />);

    await userEvent.click(screen.getByRole("button", { name: "open-risk" }));
    expect(screen.getByRole("dialog")).toHaveTextContent("risk:Brokerage");

    rerender(<AccountMetrics {...props} isLoading />);
    expect(screen.getByText("performance-grid")).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "open-risk" })).toBeNull();
    expect(screen.getByRole("dialog")).toHaveTextContent("risk:Brokerage");
  });

  it("keeps all-time performance separate from the selected period and lot cost", () => {
    const lifetime = createPerformance({
      attribution: {
        ...createPerformance().attribution,
        contributions: 1260,
        unrealizedPnlChange: 60,
      },
      summary: {
        amount: 60,
        amountStatus: "complete",
        basis: "marketValue",
        quality: "ok",
        basisStatus: "complete",
        reasons: [],
      },
    });
    render(
      <AccountMetrics
        valuation={createValuation({
          totalValue: 1320,
          investmentMarketValue: 1320,
          costBasis: 1000,
          netContribution: 1000,
          basisStatus: "complete",
        })}
        performance={{ ...lifetime, summary: { ...lifetime.summary!, amount: 10 } }}
        allTimePerformance={lifetime}
      />,
    );
    expect(screen.getByText("value:USD:1260")).toBeInTheDocument();
    expect(screen.getByText("gain-amount:60")).toBeInTheDocument();
    expect(screen.getByText("value:USD:1000")).toBeInTheDocument();
    expect(screen.getByText("gain-amount:320")).toBeInTheDocument();
  });

  it("distinguishes USD account balances from CAD performance after a transfer", () => {
    const result = createPerformance();
    render(
      <AccountMetrics
        valuation={createValuation({
          baseCurrency: "CAD",
          fxRateToBase: 1.25,
          totalValue: 1320,
          totalValueBase: 1650,
          investmentMarketValue: 1320,
          costBasis: 1000,
          netContribution: 1000,
          basisStatus: "complete",
        })}
        allTimePerformance={{
          ...result,
          scope: { id: "account-1", currency: "CAD" },
          attribution: { ...result.attribution, contributions: 1575, unrealizedPnlChange: 75 },
          summary: {
            ...result.summary!,
            amount: 75,
            basis: "marketValue",
            amountStatus: "complete",
          },
        }}
      />,
    );
    expect(screen.getByText("All-time Return").parentElement).toHaveTextContent(/75.*CAD/);
    expect(screen.getByText("Net Contribution").parentElement).toHaveTextContent(/1575.*CAD/);
    expect(screen.getByText("Cost Basis").parentElement).toHaveTextContent(/1000.*USD/);
    expect(screen.getByText("Unrealized P&L").parentElement).toHaveTextContent(/320.*USD/);
  });

  it("keeps the first day's deposit before there are two valuation points", () => {
    render(
      <AccountMetrics
        valuation={createValuation({ totalValue: 500, netContribution: 500 })}
        allTimePerformance={createPerformance({
          dataQuality: { status: "noData", warnings: [], notApplicableReasons: [] },
        })}
      />,
    );
    expect(screen.getByText("Net Contribution").parentElement).toHaveTextContent("value:USD:500");
    expect(screen.getByText("All-time Return").parentElement).toHaveTextContent("N/A");
  });

  it("keeps known delivery flows when an unpriced position withholds the gain", () => {
    const result = createPerformance();
    render(
      <AccountMetrics
        valuation={createValuation({ netContribution: 1000, valueStatus: "partialUnpriced" })}
        allTimePerformance={{
          ...result,
          amounts: { flows: "confirmed" },
          attribution: { ...result.attribution, contributions: 1300, distributions: 40 },
        }}
      />,
    );
    expect(screen.getByText("Net Contribution").parentElement).toHaveTextContent("value:USD:1260");
    expect(screen.getByText("All-time Return").parentElement).toHaveTextContent("N/A");
  });

  it.each([null, createPerformance(), createPerformance({ amounts: { flows: "missing" } })])(
    "never shows book gain for pending or unavailable performance",
    (result) => {
      render(
        <AccountMetrics
          valuation={createValuation({ totalValue: 1320, netContribution: 1000 })}
          allTimePerformance={result}
        />,
      );
      expect(screen.queryByText("gain-amount:320")).not.toBeInTheDocument();
      if (!result || result.amounts?.flows === "missing") {
        expect(screen.getByText("Net Contribution").parentElement).toHaveTextContent("N/A");
      }
      expect(screen.getByText("All-time Return").parentElement).toHaveTextContent("N/A");
    },
  );

  it("shows unrealized P&L after cost basis for transaction accounts with complete basis", () => {
    render(
      <AccountMetrics
        valuation={createValuation({
          investmentMarketValue: 125,
          costBasis: 100,
          cashBalance: 75,
          totalValue: 200,
          netContribution: 160,
          basisStatus: "complete",
        })}
        cashCurrencySplit={[
          { currency: "USD", valueBase: 50, valueLocal: 50, percentage: 66.67 },
          { currency: "CAD", valueBase: 25, valueLocal: 34, percentage: 33.33 },
        ]}
      />,
    );

    const costBasis = screen.getByText("Cost Basis");
    const allTimeReturn = screen.getByText("All-time Return");
    const unrealizedPnl = screen.getByText("Unrealized P&L");

    expect(costBasis).toBeInTheDocument();
    expect(allTimeReturn).toBeInTheDocument();
    expect(unrealizedPnl).toBeInTheDocument();
    expect(
      costBasis.compareDocumentPosition(allTimeReturn) & Node.DOCUMENT_POSITION_FOLLOWING,
    ).toBeTruthy();
    expect(
      allTimeReturn.compareDocumentPosition(unrealizedPnl) & Node.DOCUMENT_POSITION_FOLLOWING,
    ).toBeTruthy();
    expect(screen.getByText("gain-amount:40")).toBeInTheDocument();
    expect(screen.getByText("gain-amount:25")).toBeInTheDocument();
    expect(screen.queryByText("gain-percent:0.25")).not.toBeInTheDocument();
    expect(screen.getByText("USD")).toBeInTheDocument();
    expect(screen.getByText("value:USD:50")).toBeInTheDocument();
    expect(screen.getByText("CAD")).toBeInTheDocument();
    expect(screen.getByText("value:CAD:34")).toBeInTheDocument();
  });

  it.each(["unavailable", "partialUnpriced"] as const)(
    "withholds all-time return for a %s known subtotal",
    (valueStatus) => {
      render(
        <AccountMetrics
          valuation={createValuation({
            totalValue: 20,
            netContribution: 100,
            valueStatus,
          })}
        />,
      );
      expect(screen.getByText("All-time Return")).toBeInTheDocument();
      expect(screen.getAllByText("N/A").length).toBeGreaterThanOrEqual(1);
      expect(screen.queryByText("gain-amount:-80")).not.toBeInTheDocument();
    },
  );

  it("does not show unrealized P&L when cost basis is incomplete", () => {
    render(
      <AccountMetrics
        valuation={createValuation({
          investmentMarketValue: 125,
          costBasis: 100,
          basisStatus: "partialUnknown",
        })}
      />,
    );

    expect(screen.getByText("Unrealized P&L")).toBeInTheDocument();
    expect(screen.getAllByText("N/A").length).toBeGreaterThanOrEqual(1);
    expect(screen.queryByText("gain-amount:25")).not.toBeInTheDocument();
    expect(screen.queryByText(/gain-percent:/)).not.toBeInTheDocument();
  });

  it("does not derive holdings P&L from raw valuation amounts", () => {
    render(
      <AccountMetrics
        valuation={createValuation({
          investmentMarketValue: 125,
          totalValue: 125,
          bookBasis: 0,
          costBasis: 0,
        })}
        isHoldingsMode
      />,
    );

    expect(screen.getByText("Book Value")).toBeInTheDocument();
    expect(screen.getByText("Period P&L")).toBeInTheDocument();
    expect(screen.getByText("N/A")).toBeInTheDocument();
    expect(screen.queryByText(/gain-amount:/)).not.toBeInTheDocument();
    expect(screen.queryByText(/gain-percent:/)).not.toBeInTheDocument();
  });

  it("uses backend summary for holdings P&L and return", () => {
    render(
      <AccountMetrics
        valuation={createValuation({
          investmentMarketValue: 100,
          cashBalance: 50,
          totalValue: 150,
          bookBasis: 100,
          costBasis: 50,
          performanceEligibleValueBase: 150,
        })}
        performance={createPerformance({
          returns: { twr: {}, moneyWeighted: {}, returnOnCost: { period: 0.5 } },
          summary: {
            amount: 50,
            basis: "bookBasis",
            quality: "ok",
            amountStatus: "complete",
            basisStatus: "complete",
            reasons: [],
          },
        })}
        isHoldingsMode
      />,
    );

    expect(screen.getAllByText("value:USD:100")).toHaveLength(2);
    expect(screen.getByText("Book Value")).toBeInTheDocument();
    expect(screen.getByText("Period P&L")).toBeInTheDocument();
    expect(screen.getByText("gain-amount:50")).toBeInTheDocument();
    expect(screen.getByText("gain-percent:0.5")).toBeInTheDocument();
  });

  it("shows unavailable holdings P&L when backend summary marks amount unavailable", () => {
    render(
      <AccountMetrics
        valuation={createValuation({
          investmentMarketValue: 100,
          cashBalance: 50,
          totalValue: 150,
          bookBasis: 100,
          costBasis: 100,
          performanceEligibleValueBase: 100,
        })}
        performance={createPerformance()}
        isHoldingsMode
      />,
    );

    expect(screen.getByText("Book Value")).toBeInTheDocument();
    expect(screen.getByText("Period P&L")).toBeInTheDocument();
    expect(screen.getByText("N/A")).toBeInTheDocument();
    expect(screen.queryByText(/gain-amount:/)).not.toBeInTheDocument();
    expect(screen.queryByText(/gain-percent:/)).not.toBeInTheDocument();
  });
});
