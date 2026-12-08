import enCommon from "@/i18n/locales/en/common.json";
import enHoldings from "@/i18n/locales/en/holdings.json";
import enPerformance from "@/i18n/locales/en/performance.json";
import enSettings from "@/i18n/locales/en/settings.json";
import type { RealizedSale, RealizedSales, TrackedItem } from "@/lib/types";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { FormattingProvider } from "@wealthfolio/ui";
import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { createInstance } from "i18next";
import { I18nextProvider, initReactI18next } from "react-i18next";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { RealizedGains } from "./realized-gains-card";

const mocks = vi.hoisted(() => ({ getRealizedSales: vi.fn(), hidden: false }));
vi.mock("@/adapters", () => ({ getRealizedSales: mocks.getRealizedSales }));
vi.mock("@/hooks/use-balance-privacy", () => ({
  useBalancePrivacy: () => ({ isBalanceHidden: mocks.hidden }),
}));

let intersect: (() => void)[] = [];
class FakeIntersectionObserver {
  constructor(private callback: (entries: { isIntersecting: boolean }[]) => void) {}
  observe = () => {
    intersect.push(() => this.callback([{ isIntersecting: true }]));
  };
  disconnect = () => undefined;
}
vi.stubGlobal("IntersectionObserver", FakeIntersectionObserver);

const TODAY = "2026-12-08";
const brokerage: TrackedItem = { id: "a", type: "account", name: "Brokerage" };
const allPortfolio: TrackedItem = {
  id: "portfolio:all",
  type: "account",
  name: "All Portfolio",
  accountScope: { type: "all" },
};
const benchmark: TrackedItem = { id: "^GSPC", type: "symbol", name: "S&P 500" };
const year = { from: new Date(2025, 11, 8), to: new Date(2026, 11, 8) };

function sale(activityId: string, overrides: Partial<RealizedSale>): RealizedSale {
  return {
    activityId,
    accountId: "a",
    assetId: "NVDA",
    symbol: "NVDA",
    assetName: "NVIDIA",
    kind: "SELL",
    date: "2026-03-14",
    quantity: 20,
    costBasis: 2550,
    proceeds: 4380,
    realizedGain: 1830,
    costBasisMethod: "FIFO",
    ...overrides,
  };
}

const sales: RealizedSales = {
  currency: "USD",
  sales: [
    sale("s3", { date: "2026-09-02", proceeds: 4660, realizedGain: 2110 }),
    sale("s2", {
      assetId: "PYPL",
      symbol: "PYPL",
      date: "2026-04-10",
      costBasis: 9080,
      proceeds: 7850,
      realizedGain: -1230,
    }),
    sale("s1", {}),
  ],
  holdingsAccountCount: 0,
  incompleteAccounts: [],
};

async function setup(item: TrackedItem, dateRange: typeof year | null = year) {
  const i18n = createInstance();
  await i18n.use(initReactI18next).init({
    lng: "en",
    resources: {
      en: {
        common: enCommon,
        holdings: enHoldings,
        performance: enPerformance,
        settings: enSettings,
      },
    },
    interpolation: { escapeValue: false },
  });
  const client = new QueryClient();
  const ui = (range: typeof year | null) => (
    <I18nextProvider i18n={i18n}>
      <QueryClientProvider client={client}>
        <FormattingProvider locale="en-US">
          <RealizedGains item={item} dateRange={range ?? undefined} today={TODAY} />
        </FormattingProvider>
      </QueryClientProvider>
    </I18nextProvider>
  );
  const view = render(ui(dateRange));
  return { client, showPeriod: (range: typeof year) => view.rerender(ui(range)) };
}

const tile = (label: string) => screen.getByText(label, { selector: "dt" }).parentElement!;

function comeNear() {
  act(() => intersect.forEach((enter) => enter()));
}

describe("RealizedGains", () => {
  beforeEach(() => {
    intersect = [];
    mocks.hidden = false;
    mocks.getRealizedSales.mockReset().mockResolvedValue(sales);
  });

  it("asks for the period's sales of the account only when it comes near the screen", async () => {
    await setup(brokerage);
    expect(mocks.getRealizedSales).not.toHaveBeenCalled();

    comeNear();
    await screen.findByRole("table");
    expect(mocks.getRealizedSales).toHaveBeenCalledWith(
      { type: "account", accountId: "a" },
      "2025-12-08",
      "2026-12-08",
    );
  });

  it("asks for every sale of a portfolio over all time", async () => {
    await setup(allPortfolio, null);
    comeNear();
    await screen.findByRole("table");
    expect(mocks.getRealizedSales).toHaveBeenCalledWith({ type: "all" }, undefined, undefined);
  });

  it("shows the totals, a bar a month and the sales by symbol", async () => {
    await setup(brokerage);
    comeNear();
    const table = await screen.findByRole("table");

    expect(tile("Realized gain")).toHaveTextContent("$2,710.00");
    expect(tile("Sold at a gain")).toHaveTextContent("$3,940.00Sales: 2");
    expect(tile("Sold at a loss")).toHaveTextContent("-$1,230.00Sales: 1");
    // Thirteen months: the period starts after Dec 8, 2025 and ends on Dec 8, 2026.
    expect(screen.getAllByRole("listitem")).toHaveLength(13);
    expect(screen.getByText("Mar 2026: $1,830.00")).toBeInTheDocument();
    expect(screen.getByText("Apr 2026: -$1,230.00")).toBeInTheDocument();

    const rows = within(table).getAllByRole("row");
    expect(rows.map((row) => row.textContent)).toEqual([
      "SymbolSalesCostProceedsGain",
      "NVDA2$5,100.00$9,040.00$3,940.00",
      "PYPL1$9,080.00$7,850.00-$1,230.00",
    ]);
    expect(
      screen.getByText(
        "Matched to lots by the account's cost basis method: First in, first out (FIFO).",
      ),
    ).toBeInTheDocument();
  });

  it("opens a symbol to its sales, newest first", async () => {
    await setup(brokerage);
    comeNear();
    const table = await screen.findByRole("table");

    const nvda = within(table).getByRole("button", { name: "NVDA" });
    expect(nvda).toHaveAttribute("aria-expanded", "false");
    await userEvent.click(nvda);
    expect(nvda).toHaveAttribute("aria-expanded", "true");
    expect(
      within(table)
        .getAllByRole("row")
        .map((row) => row.textContent?.split("$")[0]),
    ).toEqual([
      "SymbolSalesCostProceedsGain",
      "NVDA2",
      "Sep 2, 2026 · 20",
      "Mar 14, 2026 · 20",
      "PYPL1",
    ]);
  });

  it("shows only the losses, or only the gains, when their tile is pressed", async () => {
    await setup(brokerage);
    comeNear();
    const table = await screen.findByRole("table");
    const symbols = () =>
      within(table)
        .getAllByRole("row")
        .slice(1)
        .map((row) => row.textContent);

    const losses = screen.getByRole("button", { name: "Sold at a loss" });
    await userEvent.click(losses);
    expect(losses).toHaveAttribute("aria-pressed", "true");
    expect(screen.getByRole("status")).toHaveTextContent("Sales at a loss");
    expect(symbols()).toEqual(["PYPL1$9,080.00$7,850.00-$1,230.00"]);
    // The totals stay those of the whole period.
    expect(tile("Realized gain")).toHaveTextContent("$2,710.00");

    await userEvent.click(screen.getByRole("button", { name: "Sold at a gain" }));
    expect(losses).toHaveAttribute("aria-pressed", "false");
    expect(symbols()).toEqual(["NVDA2$5,100.00$9,040.00$3,940.00"]);

    await userEvent.click(screen.getByRole("button", { name: "Sold at a gain" }));
    expect(symbols()).toHaveLength(2);
    expect(screen.queryByRole("status")).toBeNull();
  });

  it("shows only a month's sales when its bar is pressed, until Show all sales", async () => {
    await setup(brokerage);
    comeNear();
    const table = await screen.findByRole("table");

    // A month without sales is no button.
    expect(screen.queryByRole("button", { name: /^Jan 2026/ })).toBeNull();
    const march = screen.getByRole("button", { name: "Mar 2026: $1,830.00" });
    await userEvent.click(march);
    expect(march).toHaveAttribute("aria-pressed", "true");
    expect(screen.getByRole("status")).toHaveTextContent("Sales in Mar 2026$1,830.00");
    expect(
      within(table)
        .getAllByRole("row")
        .slice(1)
        .map((row) => row.textContent),
    ).toEqual(["NVDA1$2,550.00$4,380.00$1,830.00"]);

    await userEvent.click(screen.getByRole("button", { name: "Show all sales" }));
    expect(march).toHaveAttribute("aria-pressed", "false");
    expect(within(table).getAllByRole("row")).toHaveLength(3);
  });

  it("starts a new period without the last period's pick", async () => {
    const { showPeriod } = await setup(brokerage);
    comeNear();
    await screen.findByRole("table");
    await userEvent.click(screen.getByRole("button", { name: "Sold at a loss" }));

    showPeriod({ from: new Date(2025, 11, 1), to: new Date(2026, 11, 8) });
    await screen.findByRole("table");
    expect(screen.getByRole("button", { name: "Sold at a loss" })).toHaveAttribute(
      "aria-pressed",
      "false",
    );
    expect(screen.queryByRole("status")).toBeNull();

    // Back in the first period, the pick made there is gone too.
    showPeriod(year);
    await screen.findByRole("table");
    expect(screen.getByRole("button", { name: "Sold at a loss" })).toHaveAttribute(
      "aria-pressed",
      "false",
    );
    expect(screen.queryByRole("status")).toBeNull();
  });

  it("shows every sale again when a refresh takes away the pick's last one", async () => {
    const { client } = await setup(brokerage);
    comeNear();
    await screen.findByRole("table");
    await userEvent.click(screen.getByRole("button", { name: "Sold at a loss" }));
    expect(screen.getByRole("status")).toHaveTextContent("Sales at a loss");

    // A recalculation leaves no sale at a loss.
    mocks.getRealizedSales.mockResolvedValue({ ...sales, sales: [sales.sales[0], sales.sales[2]] });
    await act(() => client.invalidateQueries());

    await waitFor(() => expect(screen.queryByRole("status")).toBeNull());
    expect(screen.queryByRole("button", { name: "Sold at a loss" })).toBeNull();
    expect(
      within(screen.getByRole("table"))
        .getAllByRole("row")
        .map((row) => row.textContent),
    ).toEqual(["SymbolSalesCostProceedsGain", "NVDA2$5,100.00$9,040.00$3,940.00"]);

    // A later refresh with a loss again doesn't bring the old pick back.
    mocks.getRealizedSales.mockResolvedValue(sales);
    await act(() => client.invalidateQueries());
    const losses = await screen.findByRole("button", { name: "Sold at a loss" });
    expect(losses).toHaveAttribute("aria-pressed", "false");
    expect(screen.queryByRole("status")).toBeNull();
    expect(within(screen.getByRole("table")).getAllByRole("row")).toHaveLength(3);
  });

  it("leaves a tile without sales unpressable", async () => {
    mocks.getRealizedSales.mockResolvedValue({ ...sales, sales: [sales.sales[0]] });
    await setup(brokerage);
    comeNear();
    await screen.findByRole("table");

    expect(screen.getByRole("button", { name: "Sold at a gain" })).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Sold at a loss" })).toBeNull();
  });

  it("leaves a sale without a base amount out of the totals, and says so", async () => {
    mocks.getRealizedSales.mockResolvedValue({
      ...sales,
      sales: [...sales.sales, sale("s0", { costBasis: null, proceeds: null, realizedGain: null })],
    });
    await setup(brokerage);
    comeNear();
    await screen.findByRole("table");

    expect(tile("Realized gain")).toHaveTextContent("$2,710.00");
    expect(
      screen.getByText("Some sales have no amount in USD and aren't counted in the totals."),
    ).toBeInTheDocument();
  });

  it("shows no total, rather than zero, when no sale has a base amount", async () => {
    mocks.getRealizedSales.mockResolvedValue({
      ...sales,
      sales: [sale("s0", { costBasis: null, proceeds: null, realizedGain: null })],
    });
    await setup(brokerage);
    comeNear();
    await screen.findByRole("table");

    expect(tile("Realized gain")).toHaveTextContent("—");
    expect(tile("Proceeds")).toHaveTextContent("—");
    expect(tile("Realized gain")).not.toHaveTextContent("$0.00");
  });

  it("doesn't show the last period's sales under a new period's dates", async () => {
    const { showPeriod } = await setup(brokerage);
    comeNear();
    await screen.findByRole("table");
    let answer: (value: RealizedSales) => void = () => undefined;
    mocks.getRealizedSales.mockImplementation(
      () => new Promise<RealizedSales>((resolve) => (answer = resolve)),
    );

    showPeriod({ from: new Date(2026, 5, 30), to: new Date(2026, 11, 8) });

    expect(screen.queryByRole("table")).toBeNull();
    expect(screen.queryByText("$2,710.00")).toBeNull();
    act(() => answer({ ...sales, sales: [sales.sales[0]] }));
    expect(await screen.findByRole("table")).toBeInTheDocument();
    expect(tile("Realized gain")).toHaveTextContent("$2,110.00");
  });

  it("shows Holdings' notice while an account waits on its first calculation", async () => {
    mocks.getRealizedSales.mockResolvedValue({
      ...sales,
      incompleteAccounts: [
        { accountId: "a", status: "pending", reasonCode: "CALCULATION_REQUIRED" },
      ],
    });
    await setup(brokerage);
    comeNear();
    await screen.findByRole("table");

    expect(screen.getByRole("status")).toHaveTextContent(
      "Some account calculations are incomplete. Totals will be available when they finish.",
    );
  });

  it("shows Holdings' notice when an account can't be calculated", async () => {
    mocks.getRealizedSales.mockResolvedValue({
      ...sales,
      incompleteAccounts: [
        { accountId: "b", status: "unavailable", reasonCode: "PROJECTION_FAILED" },
      ],
    });
    await setup(allPortfolio);
    comeNear();
    await screen.findByRole("table");

    expect(screen.getByRole("status")).toHaveTextContent(
      "Some account holdings are unavailable. Totals are incomplete.",
    );
  });

  it("shows no notice, as Holdings doesn't, while a calculated account only updates", async () => {
    mocks.getRealizedSales.mockResolvedValue({
      ...sales,
      incompleteAccounts: [{ accountId: "a", status: "pending", reasonCode: "PROJECTION_PENDING" }],
    });
    await setup(brokerage);
    comeNear();
    await screen.findByRole("table");

    expect(screen.queryByRole("status")).toBeNull();
  });

  it("doesn't say there are no sales while an account isn't calculated", async () => {
    mocks.getRealizedSales.mockResolvedValue({
      currency: "USD",
      sales: [],
      holdingsAccountCount: 0,
      incompleteAccounts: [
        { accountId: "a", status: "pending", reasonCode: "CALCULATION_REQUIRED" },
      ],
    });
    await setup(brokerage);
    comeNear();

    expect(await screen.findByRole("status")).toHaveTextContent(
      "Some account calculations are incomplete.",
    );
    expect(screen.queryByText("No sales in this period.")).toBeNull();
  });

  it("says when there are no sales, and why for accounts tracked by holdings", async () => {
    mocks.getRealizedSales.mockResolvedValue({
      currency: "USD",
      sales: [],
      holdingsAccountCount: 1,
      incompleteAccounts: [],
    });
    await setup(brokerage);
    comeNear();

    expect(await screen.findByText("No sales in this period.")).toBeInTheDocument();
    expect(
      screen.getByText(
        "Accounts tracked by holdings don't record their sales, so some may be missing here.",
      ),
    ).toBeInTheDocument();
    expect(screen.queryByRole("table")).toBeNull();
  });

  it("hides amounts and quantities while balances are hidden", async () => {
    mocks.hidden = true;
    await setup(brokerage);
    comeNear();
    const table = await screen.findByRole("table");

    expect(table).not.toHaveTextContent("$");
    expect(screen.getByText("Mar 2026: ••••")).toBeInTheDocument();
    await userEvent.click(within(table).getByRole("button", { name: "NVDA" }));
    const rows = within(table).getAllByRole("row");
    // Date, quantity, cost, proceeds and gain, with nothing but the date shown.
    expect(rows[2].textContent).toBe("Sep 2, 2026 · ••••••••••••••••");
  });

  it("asks nothing for a benchmark", async () => {
    await setup(benchmark);
    comeNear();
    expect(
      screen.getByText("Select an account or portfolio to see its realized gains."),
    ).toBeInTheDocument();
    expect(mocks.getRealizedSales).not.toHaveBeenCalled();
  });
});
