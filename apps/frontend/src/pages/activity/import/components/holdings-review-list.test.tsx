import { render, screen } from "@/test/render";
import { FormattingProvider } from "@wealthfolio/ui";
import { describe, expect, it, vi } from "vitest";
import { HoldingsReviewList } from "./holdings-data-grid";

vi.mock("@/adapters", () => ({ searchTicker: vi.fn() }));
vi.mock("@/hooks/use-accounts", () => ({
  useAccounts: () => ({ accounts: [{ id: "acc-1", name: "Brokerage", currency: "USD" }] }),
}));
vi.mock("@/lib/settings-provider", () => ({
  useSettingsContext: () => ({ settings: { baseCurrency: "USD" } }),
}));
vi.mock("@/components/ticker-avatar", () => ({ TickerAvatar: () => null }));
// jsdom has no layout; render every card.
vi.mock("@tanstack/react-virtual", async (importOriginal) => ({
  ...(await importOriginal<typeof import("@tanstack/react-virtual")>()),
  useVirtualizer: ({ count }: { count: number }) => ({
    getVirtualItems: () =>
      Array.from({ length: count }, (_, index) => ({
        index,
        key: index,
        start: index * 104,
        end: (index + 1) * 104,
        size: 104,
        lane: 0,
      })),
    getTotalSize: () => count * 104,
    measureElement: () => undefined,
  }),
}));

describe("HoldingsReviewList", () => {
  it("shows a snapshot's calendar day, whatever the app's timezone", () => {
    render(
      <HoldingsReviewList
        accountId="acc-1"
        onDataChange={vi.fn()}
        rows={[
          {
            rowIndex: 0,
            date: "2026-03-08",
            rawSymbol: "AAPL",
            symbol: "AAPL",
            isCash: false,
            quantity: "3",
            avgCost: "180",
            currency: "USD",
          },
        ]}
      />,
      {
        // Twelve hours behind UTC: a device-local midnight falls on the day before here.
        wrapper: ({ children }) => (
          <FormattingProvider locale="en-US" timezone="Etc/GMT+12">
            {children}
          </FormattingProvider>
        ),
      },
    );

    expect(screen.getByText(/Mar 8, 2026/)).toBeInTheDocument();
  });
});
