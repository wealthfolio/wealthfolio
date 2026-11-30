import { render, screen } from "@/test/render";
import { MemoryRouter } from "react-router-dom";
import { beforeEach, describe, expect, it, vi } from "vitest";

import { RecentActivityCard } from "./recent-activity-card";
import type { CashActivity } from "../types/cash-activity";

vi.mock("@tanstack/react-query", () => ({
  useQueries: vi.fn(() => []),
}));

function renderRecentActivityCard(activities: CashActivity[] = []) {
  return render(
    <MemoryRouter>
      <RecentActivityCard activities={activities} categoriesMeta={new Map()} />
    </MemoryRouter>,
  );
}

describe("RecentActivityCard", () => {
  beforeEach(() => {
    vi.clearAllMocks();
  });

  it("shows the standard empty state without a setup link", () => {
    renderRecentActivityCard();

    expect(screen.getByText("No recent activity.")).toBeInTheDocument();
    expect(screen.queryByText("No spending accounts selected.")).not.toBeInTheDocument();
    expect(
      screen.queryByRole("link", { name: "Open spending settings →" }),
    ).not.toBeInTheDocument();
  });

  it("labels each activity with its own currency, not the base currency", () => {
    const activity = {
      id: "1",
      accountId: "acc-1",
      activityDate: new Date().toISOString().slice(0, 10),
      activityType: "WITHDRAWAL",
      amount: "100",
      currency: "EUR",
      notes: "Coffee",
    } as unknown as CashActivity;

    renderRecentActivityCard([activity]);

    const row = screen.getByText("Coffee").closest("a");
    expect(row).toBeInTheDocument();
    expect(row?.textContent).toContain("€");
    expect(row?.textContent).not.toContain("$");
  });

  it("shows the statement text, a changed note under it, and a repeated note once", () => {
    const base = {
      accountId: "acc-1",
      activityDate: new Date().toISOString().slice(0, 10),
      activityType: "WITHDRAWAL",
      amount: "10",
      currency: "EUR",
    };
    renderRecentActivityCard([
      { ...base, id: "1", description: "CARD TESCO 3021", notes: "Weekly shop" },
      { ...base, id: "2", description: "CARD PRET 1001", notes: "CARD PRET 1001" },
    ] as unknown as CashActivity[]);

    expect(screen.getByText("CARD TESCO 3021")).toBeInTheDocument();
    expect(screen.getByText("Weekly shop")).toBeInTheDocument();
    expect(screen.getAllByText("CARD PRET 1001")).toHaveLength(1);
  });

  it("titles a row with its payee and links to that payee's transactions", () => {
    const base = {
      accountId: "acc-1",
      activityDate: new Date().toISOString().slice(0, 10),
      activityType: "WITHDRAWAL",
      amount: "10",
      currency: "EUR",
      description: "CARD PRET 1001",
    };
    renderRecentActivityCard([
      { ...base, id: "1", notes: "Lunch", payee: { id: "p-1", name: "Pret" } },
      // Its payee was deleted, so only the statement's text is left.
      { ...base, id: "2", description: "CARD TESCO", importedPayee: "TESCO*1" },
    ] as unknown as CashActivity[]);

    const row = screen.getByText("Pret").closest("a");
    expect(row).toHaveAttribute("href", "/activities?tab=spending&payees=p-1");
    expect(screen.getByText("CARD PRET 1001 · Lunch")).toBeInTheDocument();
    expect(screen.getByText("CARD TESCO").closest("a")).toHaveAttribute(
      "href",
      "/activities?tab=spending&q=CARD%20TESCO",
    );
    expect(screen.queryByText("TESCO*1")).not.toBeInTheDocument();
  });

  it("links to what needs review only when something does", () => {
    const href = "/activities?tab=spending&status=to_review&from=2026-11-01&to=2026-11-30";
    const renderCard = (toReviewCount: number) =>
      render(
        <MemoryRouter>
          <RecentActivityCard
            activities={[]}
            categoriesMeta={new Map()}
            toReviewCount={toReviewCount}
            toReviewHref={href}
          />
        </MemoryRouter>,
      );
    renderCard(2);
    expect(screen.getByRole("link", { name: "2 to review →" })).toHaveAttribute("href", href);
    renderCard(0);
    expect(screen.getByRole("link", { name: "View all →" })).toHaveAttribute(
      "href",
      "/activities?tab=spending",
    );
  });
});
