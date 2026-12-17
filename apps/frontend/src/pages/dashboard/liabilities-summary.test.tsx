import { fireEvent, render, screen } from "@testing-library/react";
import { MemoryRouter } from "react-router-dom";
import { describe, expect, it, vi } from "vitest";

import { LiabilitiesSummary } from "./liabilities-summary";

vi.mock("@/lib/settings-provider", () => ({
  useSettingsContext: () => ({ settings: { baseCurrency: "CAD" } }),
}));

vi.mock("@wealthfolio/ui", () => ({
  PrivacyAmount: ({ value }: { value: number }) => <span>{value.toFixed(2)}</span>,
}));

const liabilities = vi.hoisted(() => ({
  items: [
    {
      key: "CREDIT_CARD:amex",
      name: "AMEX Credit Card",
      kind: "creditCard",
      owed: 150,
      path: "/accounts/amex",
    },
    {
      key: "CREDIT_CARD:neo",
      name: "Neo Financial",
      kind: "creditCard",
      owed: 0,
      path: "/accounts/neo",
    },
    { key: "loan-1", name: "Car loan", kind: "loan", owed: 5000, path: "/holdings/loan-1" },
    {
      key: "home-loan",
      name: "Home",
      kind: "loan",
      owed: 240000,
      path: "/holdings/home-loan",
      liabilityType: "mortgage",
    },
  ],
  totalOwed: 245150,
  currency: "CAD",
  isLoading: false,
}));

vi.mock("@/hooks/use-liabilities", async (importOriginal) => ({
  ...(await importOriginal<typeof import("@/hooks/use-liabilities")>()),
  useLiabilities: () => liabilities,
}));

function renderSummary(grouped: boolean) {
  return render(
    <MemoryRouter>
      <LiabilitiesSummary grouped={grouped} />
    </MemoryRouter>,
  );
}

describe("LiabilitiesSummary", () => {
  it("shows one group with the total owed that expands into linked rows", () => {
    renderSummary(true);

    expect(screen.getByText("Liabilities")).toBeInTheDocument();
    // The amount carries its own minus sign, formatted as one signed value.
    expect(screen.getByText("-245150.00")).toBeInTheDocument();
    expect(screen.queryAllByTestId("liability-row")).toHaveLength(0);

    fireEvent.click(screen.getByRole("button"));

    const rows = screen.getAllByTestId("liability-row");
    expect(rows.map((row) => row.getAttribute("href"))).toEqual([
      "/accounts/amex",
      "/accounts/neo",
      "/holdings/loan-1",
      "/holdings/home-loan",
    ]);
  });

  it("lists each liability as its own card in list view, paid-off cards included", () => {
    renderSummary(false);

    const rows = screen.getAllByTestId("liability-row");
    expect(rows).toHaveLength(4);
    expect(rows[1]).toHaveTextContent("Neo Financial");
    expect(rows[1]).toHaveTextContent("Paid off");
    expect(rows[2]).toHaveTextContent("Loan");
    expect(rows[3]).toHaveTextContent("Mortgage");
  });

  it("shows an incomplete empty balance sheet as unavailable, in both views", () => {
    const saved = { ...liabilities };
    Object.assign(liabilities, { items: [], totalOwed: 0, isIncomplete: true });
    try {
      for (const grouped of [true, false]) {
        const { unmount } = renderSummary(grouped);
        expect(screen.getByTestId("liabilities-group")).toHaveTextContent("Unavailable");
        unmount();
      }
    } finally {
      Object.assign(liabilities, saved);
    }
  });

  it("hides a complete empty balance sheet", () => {
    const saved = { ...liabilities };
    Object.assign(liabilities, { items: [], totalOwed: 0, isIncomplete: false });
    try {
      const { container } = renderSummary(true);
      expect(container).toBeEmptyDOMElement();
    } finally {
      Object.assign(liabilities, saved);
    }
  });
});
