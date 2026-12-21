import { render, screen } from "@/test/render";
import { beforeEach, expect, it, vi } from "vitest";
import { RowPreview } from "./row-preview";

const query = vi.hoisted(() => ({
  result: {} as { data?: { id: string }[]; isLoading: boolean; isError: boolean },
}));
vi.mock("./period-transactions", async (importOriginal) => ({
  ...(await importOriginal<typeof import("./period-transactions")>()),
  usePeriodTransactions: () => query.result,
  largestTransactions: (transactions: { id: string }[]) => transactions,
  TransactionRow: ({ transaction }: { transaction: { id: string } }) => <div>{transaction.id}</div>,
}));

const renderCard = () =>
  render(
    <RowPreview
      selected={{
        key: "CREDIT_CARD:card-1",
        name: "Card",
        value: 100,
        isLiability: true,
        isInvestment: false,
        children: [],
      }}
      currency="USD"
      dateFrom="2026-11-01"
      onViewAll={vi.fn()}
    />,
  );

beforeEach(() => {
  query.result = { data: undefined, isLoading: false, isError: false };
});

it("counts the transactions once they are loaded", () => {
  query.result.data = [{ id: "one" }, { id: "two" }];
  renderCard();
  expect(screen.getByRole("button")).toHaveTextContent("View all (2)");
});

it("counts zero when the period has no transactions", () => {
  query.result.data = [];
  renderCard();
  expect(screen.getByRole("button")).toHaveTextContent("View all (0)");
});

it.each(["isError", "isLoading"] as const)(
  "shows no count while the list is missing (%s)",
  (state) => {
    query.result[state] = true;
    renderCard();
    expect(screen.getByRole("button").textContent).toBe("View all");
  },
);
