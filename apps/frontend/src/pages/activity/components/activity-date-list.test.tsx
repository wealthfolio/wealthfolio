import { cleanup, render, screen } from "@testing-library/react";
import { MemoryRouter } from "react-router-dom";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { ActivityDetails } from "@/lib/types";
import { ActivityType } from "@/lib/constants";
import { ActivityDateList } from "./activity-date-list";

vi.mock("@/components/ticker-avatar", () => ({ TickerAvatar: () => null }));
vi.mock("@/lib/settings-provider", () => ({
  useSettingsContext: () => ({ settings: { timezone: "America/Chicago" } }),
}));

afterEach(cleanup);

it("links to the same Chicago day as the account marker across UTC midnight", () => {
  const activity = {
    id: "deposit",
    accountId: "account",
    activityType: ActivityType.DEPOSIT,
    date: "2026-12-01T03:00:00+00:00",
    amount: "42",
    currency: "USD",
  } as ActivityDetails;

  render(
    <MemoryRouter>
      <ActivityDateList activities={[activity]} />
    </MemoryRouter>,
  );

  expect(screen.getByRole("link")).toHaveAttribute(
    "href",
    "/activities?account=account&from=2026-11-30&to=2026-11-30&types=DEPOSIT",
  );
});

describe("cash audit ledger", () => {
  it.each(["HUF", "IDR", "IQD", "USD", "KWD"])(
    "does not shift the starting %s balance by reversing an unproven SELL",
    (currency) => {
      const activity = {
        id: "sell",
        accountId: "account",
        activityType: ActivityType.SELL,
        date: "2026-05-01T12:00:00Z",
        assetSymbol: "TEST",
        assetId: "test-asset",
        quantity: "10",
        unitPrice: "0.05",
        fee: "10.5",
        tax: "0",
        amount: "9.5",
        currency,
      } as ActivityDetails;

      render(
        <MemoryRouter>
          <ActivityDateList activities={[activity]} endingCashBalance={109.5} cashCurrency="USD" />
        </MemoryRouter>,
      );

      // USD display isolates the calculation from Intl's display precision.
      expect(screen.getByText("$100.00")).toBeInTheDocument();
      expect(screen.queryByText("$119.00")).not.toBeInTheDocument();
      expect(screen.getByText("+$9.50")).toBeInTheDocument();
      expect(screen.getAllByText("$109.50")).toHaveLength(2);
    },
  );
});

it("does not flag cash that rounds to zero as negative", () => {
  // A crypto buy priced past the cent spends the cash on hand plus $0.00001.
  const buy = {
    id: "buy",
    accountId: "account",
    activityType: ActivityType.BUY,
    date: "2026-11-03T15:00:00Z",
    assetSymbol: "BTC",
    quantity: "0.08",
    unitPrice: "93781.750125",
    amount: "7502.54001",
    currency: "USD",
  } as ActivityDetails;

  render(
    <MemoryRouter>
      <ActivityDateList activities={[buy]} endingCashBalance={-0.00001} cashCurrency="USD" />
    </MemoryRouter>,
  );

  expect(screen.queryByText("Cash goes negative here")).not.toBeInTheDocument();
  expect(screen.queryByText("Add deposit")).not.toBeInTheDocument();
  expect(screen.getByText("Ending cash").nextElementSibling).not.toHaveClass("text-destructive");
});
