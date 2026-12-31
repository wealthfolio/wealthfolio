import { useAccountScopeStore } from "@/lib/account-scope-store";
import type { AccountScope, IncomeReport } from "@/lib/types";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { FormattingProvider, TooltipProvider } from "@wealthfolio/ui";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import IncomePage from "./income-page";
import { testIncomeReport } from "./test-income-report";

const mocks = vi.hoisted(() => ({
  getIncomeReport: vi.fn(),
  isBalanceHidden: false,
  accounts: [] as { id: string; name: string }[],
}));

vi.mock("@/adapters", () => ({ getIncomeReport: mocks.getIncomeReport }));
vi.mock("@/hooks/use-balance-privacy", () => ({
  useBalancePrivacy: () => ({ isBalanceHidden: mocks.isBalanceHidden }),
}));
vi.mock("@/hooks/use-accounts", () => ({ useAccounts: () => ({ accounts: mocks.accounts }) }));
vi.mock("@/lib/settings-provider", () => ({
  useSettingsContext: () => ({ settings: { timezone: "UTC" } }),
}));
vi.mock("@/components/account-filter-selector", () => ({
  AccountScopeSelector: ({ onChange }: { onChange: (scope: AccountScope) => void }) => (
    <button onClick={() => onChange({ type: "account", accountId: "acc-2" })}>scope</button>
  ),
}));

const initialScope = useAccountScopeStore.getState();

async function renderPage(report: Partial<IncomeReport> = {}, locale = "US") {
  mocks.getIncomeReport.mockResolvedValue(testIncomeReport(report));
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  render(
    <QueryClientProvider client={client}>
      {/* Behind any test machine: a calendar day must not move to the one before. */}
      <FormattingProvider locale={locale} timezone="Pacific/Pago_Pago">
        <TooltipProvider>
          <IncomePage />
        </TooltipProvider>
      </FormattingProvider>
    </QueryClientProvider>,
  );
  await waitFor(() => expect(mocks.getIncomeReport).toHaveBeenCalled());
  await screen.findByRole("heading", { name: "Investment income" });
}

const bars = () => screen.findAllByRole("button", { name: /received \$|estimated \$|••••/ });

describe("IncomePage", () => {
  beforeEach(() => {
    vi.useFakeTimers({ toFake: ["Date"], now: new Date("2026-06-15T12:00:00Z") });
    localStorage.clear();
    mocks.isBalanceHidden = false;
    mocks.getIncomeReport.mockReset();
    useAccountScopeStore.setState(initialScope, true);
    vi.stubGlobal(
      "ResizeObserver",
      class {
        observe() {}
        unobserve() {}
        disconnect() {}
      },
    );
  });
  afterEach(() => {
    vi.useRealTimers();
    vi.unstubAllGlobals();
  });

  it("starts with the last 12 months, compared with the 12 before", async () => {
    await renderPage();

    expect(await screen.findByText("Received, last 12 months")).toBeInTheDocument();
    expect(mocks.getIncomeReport).toHaveBeenCalledWith({ type: "all" }, "2025-06-16", undefined);
    expect(screen.getByText("vs the 12 months before")).toBeInTheDocument();
    expect(screen.getByText("≈ $12 a month")).toBeInTheDocument();
    expect(screen.getByText("Portfolio yield")).toBeInTheDocument();
    expect(screen.getByText("Yield on cost 4.5%")).toBeInTheDocument();
  });

  it.each([
    [5, ["A", "B", "C", "D", "E"]],
    [6, ["A", "B", "C", "D", "Other"]],
  ])("names the largest of %i payers, each in its colour", async (count, names) => {
    const [ko] = testIncomeReport().holdings;
    const holdings = ["A", "B", "C", "D", "E", "F"].slice(0, count).map((symbol, index) => ({
      ...ko,
      assetId: symbol,
      symbol,
      nextYear: 60 - index,
    }));
    await renderPage({ holdings });

    const bar = (await screen.findByText("≈ $12 a month")).closest("div")!.parentElement!;
    const parts = within(bar).getAllByRole("listitem");
    expect(parts.map((part) => part.textContent?.replace(/\d+%$/, ""))).toEqual(names);
    const colors = parts.map((part) => part.querySelector("span")!.style.backgroundColor);
    expect(new Set(colors).size).toBe(5);
  });

  it("asks for another period and remembers it", async () => {
    await renderPage();
    await userEvent.click((await screen.findAllByText("ALL"))[0]);

    await waitFor(() =>
      expect(mocks.getIncomeReport).toHaveBeenLastCalledWith({ type: "all" }, undefined, undefined),
    );
    expect(await screen.findByText("Received, all time")).toBeInTheDocument();
    expect(localStorage.getItem("income:period")).toContain("ALL");
  });

  it("names a period of several years", async () => {
    await renderPage({ previous: null, growth: null });
    await userEvent.click((await screen.findAllByText("3Y"))[0]);

    expect(await screen.findByText("Received, last 3 years")).toBeInTheDocument();
    expect(mocks.getIncomeReport).toHaveBeenLastCalledWith(
      { type: "all" },
      "2023-06-16",
      undefined,
    );
  });

  it("asks for the shared account scope and publishes a change to it", async () => {
    await renderPage();
    await userEvent.click(screen.getAllByRole("button", { name: "scope" })[0]);

    const scope = { type: "account", accountId: "acc-2" };
    expect(useAccountScopeStore.getState().scope).toEqual(scope);
    await waitFor(() =>
      expect(mocks.getIncomeReport).toHaveBeenLastCalledWith(scope, "2025-06-16", undefined),
    );
  });

  it("opens a month's detail from its bar and steps through the others", async () => {
    await renderPage();
    const [, , nextApril] = await bars();
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();

    await userEvent.click(nextApril);
    const detail = within(await screen.findByRole("dialog", { name: "April 2027" }));
    expect(detail.getByText("Coca-Cola")).toBeInTheDocument();
    expect(detail.getByText("Announced")).toBeInTheDocument();
    expect(detail.getByText(/Based on what was paid a year earlier/)).toBeInTheDocument();
    expect(detail.getByRole("button", { name: "Next" })).toBeDisabled();

    await userEvent.click(detail.getByRole("button", { name: "Previous" }));
    expect(screen.getByRole("dialog", { name: "June 2026" })).toBeInTheDocument();
    expect(detail.getByText("Cash interest")).toBeInTheDocument();

    await userEvent.keyboard("{Escape}");
    await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument());
  });

  it("lists the next payments, and all of them with their ex-dates in a drawer", async () => {
    const [ko] = testIncomeReport().upcoming;
    await renderPage({
      upcoming: [
        ...["2026-07-01", "2026-08-01", "2026-09-01", "2026-10-01", "2026-11-01"].map((date) => ({
          ...ko,
          date,
          amount: 90,
          exDate: null,
        })),
        ko,
      ],
    });
    expect(await screen.findByText("Coming up")).toBeInTheDocument();
    expect(screen.queryByText("Announced")).not.toBeInTheDocument();

    await userEvent.click(screen.getByRole("button", { name: "See all" }));
    const all = within(await screen.findByRole("dialog", { name: "Coming up" }));
    expect(all.getAllByText("Estimated")).toHaveLength(5);
    expect(all.getByText("April 2027")).toBeInTheDocument();
    expect(all.getByText("Announced")).toBeInTheDocument();
    expect(all.getByText(/Ex-dividend Mar 12/)).toBeInTheDocument();
  });

  it("leaves the list out when nothing is expected", async () => {
    await renderPage({ upcoming: [] });
    expect(await screen.findByText("Received, last 12 months")).toBeInTheDocument();
    expect(screen.queryByText("Coming up")).not.toBeInTheDocument();
  });

  it("hides the year before from the legend and remembers it", async () => {
    await renderPage();
    const legend = await screen.findByRole("button", { name: "Same month a year earlier" });
    expect(legend).toHaveAttribute("aria-pressed", "true");
    // Not beside the month that is only expected.
    expect(screen.getAllByTestId("previous-bar")).toHaveLength(2);

    await userEvent.click(legend);
    expect(legend).toHaveAttribute("aria-pressed", "false");
    expect(screen.queryByTestId("previous-bar")).not.toBeInTheDocument();
    expect(localStorage.getItem("income:show-previous")).toBe("false");

    await userEvent.click(legend);
    expect(screen.getAllByTestId("previous-bar").length).toBeGreaterThan(0);
  });

  it("draws estimates apart from what came in", async () => {
    await renderPage();
    const [, june, nextApril] = await bars();

    expect(within(june).getAllByTestId("received-bar")).toHaveLength(1);
    expect(within(nextApril).queryByTestId("received-bar")).not.toBeInTheDocument();
    expect(within(nextApril).getByTestId("estimated-bar")).toBeInTheDocument();

    await userEvent.click(screen.getByText("By holding"));
    const legend = screen.getByTestId("chart-legend");
    expect(within(legend).getByText("Cash interest")).toBeInTheDocument();

    await userEvent.click(screen.getByText("By account"));
    expect(within(june).getAllByTestId("received-bar")).toHaveLength(2);
  });

  it("lists holdings with their yields and says why one has none", async () => {
    const [ko, cash] = testIncomeReport().holdings;
    await renderPage({
      shortHistoryCount: 1,
      holdings: [
        ko,
        cash,
        {
          ...ko,
          assetId: "NEW",
          symbol: "NEW",
          nextYear: null,
          yieldOnValue: null,
          yieldOnCost: null,
          isShortHistory: true,
        },
      ],
    });
    const table = within(await screen.findByRole("table"));

    const row = table.getByRole("row", { name: /Coca-Cola/ });
    expect(within(row).getByText("3.1%")).toBeInTheDocument();
    expect(within(row).getByText("4.5%")).toBeInTheDocument();
    expect(within(row).getByText("75.0%")).toBeInTheDocument();
    // The portfolio's own yields.
    const total = table.getByRole("row", { name: /^Total/ });
    expect(within(total).getByText("3.1%")).toBeInTheDocument();
    expect(within(total).getByText("4.5%")).toBeInTheDocument();
    expect(table.getByText("Cash interest")).toBeInTheDocument();
    expect(table.getByText("Held under a year")).toBeInTheDocument();
    // How the figures are worked out opens from the cards.
    expect(screen.queryByText(/held under a year is not included/)).not.toBeInTheDocument();
    await userEvent.click(screen.getByRole("button", { name: "More info about Next 12 months" }));
    expect(
      await screen.findByText(/1 holding held under a year is not included/),
    ).toBeInTheDocument();
  });

  it("says when there is nothing to compare with or to estimate from", async () => {
    await renderPage({
      previous: 0,
      growth: null,
      nextYear: null,
      yieldOnValue: null,
      yieldOnCost: null,
      holdings: testIncomeReport().holdings.map((holding) => ({
        ...holding,
        nextYear: null,
        yieldOnValue: null,
        yieldOnCost: null,
      })),
    });

    expect(await screen.findByText("Received, last 12 months")).toBeInTheDocument();
    expect(screen.queryByText("vs the 12 months before")).not.toBeInTheDocument();
    expect(screen.getAllByText("Nothing to base an estimate on yet")).toHaveLength(2);
  });

  it("hides every amount with Hide Balance", async () => {
    mocks.isBalanceHidden = true;
    await renderPage();
    const [april] = await bars();

    expect(april).toHaveAccessibleName("April 2026, received ••••");
    expect(document.body.textContent).not.toMatch(/\$\d/);
  });

  it("writes amounts and percentages as the selected region does", async () => {
    await renderPage({}, "ES");

    expect((await screen.findAllByText(/^4,5\s%$/)).length).toBeGreaterThan(0);
  });

  it("names currencies and accounts left out", async () => {
    await renderPage({
      unconvertedCurrencies: ["INR", "JPY"],
      incompleteAccounts: [
        { accountId: "a", status: "unavailable", reasonCode: "PROJECTION_FAILED" },
      ],
    });

    expect(
      await screen.findByText(
        "Income in INR and JPY is left out of the totals because there are no exchange rates to USD.",
      ),
    ).toBeInTheDocument();
    expect(screen.getByRole("status")).toBeInTheDocument();
  });

  it("keeps the selectors when there is no income", async () => {
    await renderPage({ holdings: [], months: [] });

    expect(await screen.findByText("No income data available")).toBeInTheDocument();
    expect(screen.getAllByRole("button", { name: "scope" })[0]).toBeInTheDocument();
  });
});
