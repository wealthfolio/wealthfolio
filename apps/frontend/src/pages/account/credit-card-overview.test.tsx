import { beforeEach, expect, it, vi } from "vitest";

import { PrivacyProvider } from "@/context/privacy-context";
import { useValuationHistory } from "@/hooks/use-valuation-history";
import type { Account, AccountValuation } from "@/lib/types";
import { fireEvent, render, screen } from "@/test/render";

import { CreditCardOverview } from "./credit-card-overview";

const chart = vi.hoisted(() => vi.fn());
vi.mock("@/components/history-chart", () => ({
  HistoryChart: (props: unknown) => {
    chart(props);
    return null;
  },
}));
vi.mock("@/hooks/use-valuation-history", () => ({ useValuationHistory: vi.fn() }));

const card = { id: "card", name: "Travel", accountType: "CREDIT_CARD", currency: "CAD" } as Account;
const range = { from: new Date(2026, 8, 21), to: new Date(2026, 11, 21) };
const day = (valuationDate: string, totalValue: number, valueStatus = "complete") =>
  ({ valuationDate, totalValue, totalValueBase: 0, valueStatus }) as AccountValuation;

const onIntervalSelect = vi.fn();
function renderCard(
  valuationHistory: AccountValuation[] | undefined,
  account = card,
  query: Partial<ReturnType<typeof useValuationHistory>> = {},
) {
  vi.mocked(useValuationHistory).mockReturnValue({
    valuationHistory,
    isLoading: false,
    isPlaceholderData: false,
    isError: false,
    ...query,
  });
  return render(
    <PrivacyProvider>
      <CreditCardOverview
        account={account}
        dateRange={range}
        interval="3M"
        onIntervalSelect={onIntervalSelect}
      />
    </PrivacyProvider>,
  );
}
const overview = () => screen.getByTestId("credit-card-overview");

beforeEach(() => vi.clearAllMocks());

it("shows what is owed, how it moved, and charts debt upwards", () => {
  renderCard([day("2026-09-21", -650), day("2026-12-21", -900)]);
  expect(overview()).toHaveTextContent("Amount owed");
  expect(overview()).toHaveTextContent("CA$900.00");
  expect(overview()).toHaveTextContent("+CA$250.00 over this period");
  expect(chart).toHaveBeenLastCalledWith(
    expect.objectContaining({
      hideNetContribution: true,
      data: [
        expect.objectContaining({ totalValue: 650 }),
        expect.objectContaining({ totalValue: 900, currency: "CAD" }),
      ],
    }),
  );
  expect(useValuationHistory).toHaveBeenCalledWith(
    range,
    { type: "account", accountId: "card" },
    { includeLiabilities: true },
  );
});

it("counts from nothing owed when the card is newer than the period", () => {
  renderCard([day("2026-10-08", -650), day("2026-12-21", -900)]);
  expect(overview()).toHaveTextContent("+CA$900.00 over this period");
});

it("reads a card paid beyond what it owed as in credit", () => {
  renderCard([day("2026-09-21", -60), day("2026-12-21", 45)]);
  expect(overview()).toHaveTextContent("In credit");
  expect(overview()).toHaveTextContent("CA$45.00");
  expect(overview()).toHaveTextContent("+CA$105.00 over this period");
});

it("shows no change when the balance is where it started", () => {
  renderCard([day("2026-09-21", -650), day("2026-12-21", -650)]);
  expect(overview()).not.toHaveTextContent("over this period");
});

it("does not report an incomplete balance as what is owed", () => {
  renderCard([day("2026-09-21", -10), day("2026-12-21", -900, "unavailable")]);
  expect(overview()).toHaveTextContent("N/A");
  expect(overview()).not.toHaveTextContent("900");
});

it("hands over the chosen period", () => {
  renderCard([day("2026-12-21", -900)]);
  fireEvent.click(screen.getByText("1Y"));
  expect(onIntervalSelect.mock.calls[0][0]).toBe("1Y");
});

it("keeps the card and its periods when the chosen one has no days", () => {
  const { rerender } = renderCard([day("2026-09-21", -650), day("2026-12-18", -900)]);
  vi.mocked(useValuationHistory).mockReturnValue({
    valuationHistory: [],
    isLoading: false,
    isPlaceholderData: false,
    isError: false,
  });
  rerender(
    <PrivacyProvider>
      <CreditCardOverview
        account={card}
        dateRange={{ from: new Date(2026, 11, 20), to: new Date(2026, 11, 21) }}
        interval="1D"
        onIntervalSelect={onIntervalSelect}
      />
    </PrivacyProvider>,
  );
  expect(overview()).toHaveTextContent("Amount owed");
  expect(overview()).toHaveTextContent("N/A");
  expect(overview()).not.toHaveTextContent("over this period");
  fireEvent.click(screen.getByText("1Y"));
  expect(onIntervalSelect.mock.calls[0][0]).toBe("1Y");
});

it("waits for the first rows", () => {
  renderCard(undefined, card, { isLoading: true });
  expect(screen.queryByTestId("credit-card-overview")).not.toBeInTheDocument();
});

it("reports no change while the rows are still the previous period's", () => {
  renderCard([day("2026-10-08", -650), day("2026-12-21", -900)], card, {
    isLoading: true,
    isPlaceholderData: true,
  });
  expect(overview()).toHaveTextContent("CA$900.00");
  expect(overview()).not.toHaveTextContent("over this period");
});

it("keeps the periods to choose from when the history can't be read", () => {
  renderCard(undefined, card, { isError: true });
  expect(overview()).toHaveTextContent("N/A");
  fireEvent.click(screen.getByText("1Y"));
  expect(onIntervalSelect.mock.calls[0][0]).toBe("1Y");
});

it("shows a period dragged on the chart, the day its amount is for, and clears it", () => {
  const onSelectRange = vi.fn();
  const onClearRange = vi.fn();
  vi.mocked(useValuationHistory).mockReturnValue({
    valuationHistory: [day("2026-10-01", -100), day("2026-10-20", -400)],
    isLoading: false,
    isPlaceholderData: false,
    isError: false,
  });
  render(
    <PrivacyProvider>
      <CreditCardOverview
        account={card}
        dateRange={{ from: new Date(2026, 9, 1), to: new Date(2026, 9, 20) }}
        interval={null}
        onIntervalSelect={onIntervalSelect}
        selectedRange={{ from: "2026-10-01", to: "2026-10-20" }}
        onSelectRange={onSelectRange}
        onClearRange={onClearRange}
      />
    </PrivacyProvider>,
  );
  expect(screen.getByText(/^Amount owed · /)).toHaveTextContent("Oct 20, 2026");
  expect(overview()).toHaveTextContent("CA$400.00");
  expect(overview()).toHaveTextContent("+CA$300.00 over this period");
  expect(chart).toHaveBeenLastCalledWith(expect.objectContaining({ onSelectRange }));
  fireEvent.click(screen.getByRole("button", { name: "Clear selected period" }));
  expect(onClearRange).toHaveBeenCalledOnce();
});
