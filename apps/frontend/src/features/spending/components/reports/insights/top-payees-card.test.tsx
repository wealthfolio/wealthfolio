import { render, screen, within } from "@/test/render";
import { MemoryRouter } from "react-router-dom";
import { beforeEach, expect, it } from "vitest";

import type { TopPayees } from "../../../types/insight";
import { TopPayeesCard } from "./top-payees-card";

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

function renderCard(spendingPayees?: TopPayees, incomePayees?: TopPayees) {
  return render(
    <MemoryRouter>
      <TopPayeesCard
        spending={spendingPayees}
        income={incomePayees}
        currency="USD"
        range={{
          start: new Date("2026-11-01T05:00:00Z"),
          end: new Date("2026-12-01T04:59:59Z"),
          days: 30,
          months: 1,
        }}
        timezone="America/Toronto"
      />
    </MemoryRouter>,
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

it("opens only the section's own transactions of a payee with both", () => {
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
  expect(link("Spending", /Corner Cafe/)).toContain("flows=spending");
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
