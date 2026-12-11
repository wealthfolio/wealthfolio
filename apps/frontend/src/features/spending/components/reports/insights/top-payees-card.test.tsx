import { render, screen, within } from "@/test/render";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import userEvent from "@testing-library/user-event";
import { MemoryRouter } from "react-router-dom";
import { beforeEach, expect, it, vi } from "vitest";

import type { PayeeInsight, TopPayees } from "../../../types/insight";
import type { PayeeSuggestion } from "../../../types/payee";
import { TopPayeesCard } from "./top-payees-card";

vi.mock("@/lib/settings-provider", () => ({
  useSettingsContext: () => ({ settings: { baseCurrency: "USD" } }),
}));

const none = { amount: 0, count: 0 };
const spending: TopPayees = {
  top: [
    { payee: { id: "p-1", name: "Corner Cafe" }, amount: 80, count: 4 },
    { payee: { id: "p-2", name: "مخبز الزاوية" }, amount: -5, count: 1 },
  ],
  other: { amount: 12, count: 3 },
  otherPayees: 2,
  unassigned: { amount: 7, count: 1 },
};

function renderCard(
  spendingPayees?: TopPayees,
  incomePayees?: TopPayees,
  suggestions?: PayeeSuggestion[],
  onOpenPayee?: (row: PayeeInsight, flow: "spending" | "income") => void,
) {
  return render(
    <QueryClientProvider client={new QueryClient()}>
      <MemoryRouter>
        <TopPayeesCard
          spending={spendingPayees}
          income={incomePayees}
          suggestions={suggestions}
          onOpenPayee={onOpenPayee}
          currency="USD"
          range={{
            start: new Date("2026-11-01T05:00:00Z"),
            end: new Date("2026-12-01T04:59:59Z"),
            days: 30,
            months: 1,
          }}
          timezone="America/Toronto"
        />
      </MemoryRouter>
    </QueryClientProvider>,
  );
}

beforeEach(() => {
  localStorage.clear();
});

it("shows each direction that has payees, with the rest of its total", () => {
  renderCard(spending, { top: [], other: none, otherPayees: 0, unassigned: none });
  expect(screen.queryByRole("region", { name: "Income" })).not.toBeInTheDocument();
  const section = within(screen.getByRole("region", { name: "Spending" }));
  expect(section.getByRole("link", { name: /Corner Cafe/ })).toHaveAttribute(
    "href",
    "/activities?tab=spending&payees=p-1&flows=spending&from=2026-11-01&to=2026-11-30",
  );
  expect(section.getByText("2 other payees")).toHaveTextContent("$12.00");
  expect(section.getByRole("link", { name: /No payee/ })).toHaveAttribute(
    "href",
    "/activities?tab=spending&payees=__none__&flows=spending&from=2026-11-01&to=2026-11-30",
  );
  expect(section.getByText("مخبز الزاوية")).toHaveAttribute("dir", "auto");
});

it("opens only the section's own transactions of a payee with both", async () => {
  const income: TopPayees = {
    top: [{ payee: { id: "p-1", name: "Corner Cafe" }, amount: 30, count: 1 }],
    other: none,
    otherPayees: 0,
    unassigned: { amount: 4, count: 1 },
  };
  renderCard(spending, income);
  const link = (section: string, name: RegExp) =>
    within(screen.getByRole("region", { name: section }))
      .getByRole("link", { name })
      .getAttribute("href");
  // One direction at a time, spending first.
  expect(link("Spending", /Corner Cafe/)).toContain("flows=spending");
  expect(screen.queryByRole("region", { name: "Income" })).not.toBeInTheDocument();
  await userEvent.click(screen.getByRole("button", { name: "Income" }));
  expect(screen.queryByRole("region", { name: "Spending" })).not.toBeInTheDocument();
  expect(link("Income", /Corner Cafe/)).toContain("flows=income");
  expect(link("Income", /No payee/)).toBe(
    "/activities?tab=spending&payees=__none__&flows=income&from=2026-11-01&to=2026-11-30",
  );
});

it("shows nothing until a transaction has a payee", () => {
  const { container } = renderCard({ ...spending, top: [] }, undefined);
  expect(container).toBeEmptyDOMElement();
});

it("hides the amounts in privacy mode", () => {
  localStorage.setItem("privacy-settings", "true");
  renderCard(spending);
  expect(screen.getAllByText("••••").length).toBeGreaterThanOrEqual(3);
  expect(document.body).not.toHaveTextContent("$");
});

const suggestion: PayeeSuggestion = {
  key: "cafe",
  name: "Cafe",
  transactionCount: 3,
  activityIds: ["a1", "a2", "a3"],
  total: 12,
  missingRates: false,
  texts: ["CAFE 1"],
  transfer: false,
};

it("offers the suggested payees below the list", () => {
  renderCard(spending, undefined, [suggestion]);
  expect(screen.getByRole("region", { name: "Spending" })).toBeInTheDocument();
  expect(screen.getByText("Names found for 3 transactions without a payee.")).toBeInTheDocument();
  expect(screen.queryByRole("button", { name: "Income" })).not.toBeInTheDocument();
  // Beside payees it is a quiet line.
  expect(screen.queryByRole("status")).not.toBeInTheDocument();
});

it("shows the suggestions alone before any transaction has a payee", () => {
  renderCard(undefined, undefined, [suggestion]);
  expect(screen.getByText("Top payees")).toBeInTheDocument();
  expect(screen.queryByRole("region")).not.toBeInTheDocument();
  // All the card has, so it stands out.
  const callout = within(screen.getByRole("status"));
  expect(callout.getByRole("button", { name: "Review" })).toBeInTheDocument();
});

it("opens a payee's insights from its row, and transactions without one from theirs", async () => {
  const onOpenPayee = vi.fn();
  renderCard(spending, undefined, undefined, onOpenPayee);
  const section = within(screen.getByRole("region", { name: "Spending" }));
  await userEvent.click(section.getByRole("button", { name: /Corner Cafe/ }));
  expect(onOpenPayee).toHaveBeenCalledExactlyOnceWith(spending.top[0], "spending");
  expect(section.queryByRole("link", { name: /Corner Cafe/ })).not.toBeInTheDocument();
  expect(section.getByRole("link", { name: /No payee/ })).toHaveAttribute(
    "href",
    "/activities?tab=spending&payees=__none__&flows=spending&from=2026-11-01&to=2026-11-30",
  );
});
