import { cleanup, render as plainRender } from "@testing-library/react";
import { render, screen } from "@/test/render";
import { FormattingProvider } from "@wealthfolio/ui";
import { MemoryRouter } from "react-router-dom";
import { afterEach, describe, expect, it, vi } from "vitest";

import type { BudgetCategoryRow, BudgetPace, PaceStatus } from "../types/budget";
import { BudgetLineChartCard } from "./budget-line-chart-card";

function pace(overrides: Partial<BudgetPace> = {}): BudgetPace {
  return {
    totalDays: 31,
    elapsedDays: 1,
    live: true,
    available: 1600,
    spent: 1000,
    expectedToDate: 1019.35,
    fixedExpectedToDate: 1000,
    flexibleExpectedToDate: 19.35,
    projected: 1000,
    projectionReliable: false,
    flexibleDailyRate: 0,
    status: "on_track",
    curveSource: "linear",
    expectedCurve: Array.from({ length: 31 }, (_, i) => 1000 + (600 * (i + 1)) / 31),
    spentCurve: [1000],
    ...overrides,
  };
}

function row(
  categoryId: string,
  overrides: Partial<BudgetCategoryRow> & { paceStatus: PaceStatus },
): BudgetCategoryRow {
  return {
    taxonomyId: "spending_categories",
    categoryId,
    groupId: "group-needs",
    parentId: null,
    name: categoryId,
    color: null,
    icon: null,
    target: 100,
    actual: 0,
    rolloverIn: 0,
    rolloverOut: 0,
    remaining: 100,
    overspent: false,
    hasDefaultTarget: true,
    hasMonthOverride: false,
    rolloverEnabled: false,
    pacing: "linear",
    dueDay: null,
    expectedToDate: 0,
    projected: 0,
    ...overrides,
  };
}

/** The `[x, y]` points of an SVG path drawn as `M x y L x y …`. */
function pathPoints(d: string): number[][] {
  if (!d) return [];
  return d
    .replace("M ", "")
    .split(" L ")
    .map((point) => point.split(" ").map(Number));
}

function renderCard(
  budgetPace: BudgetPace | null,
  allocations: BudgetCategoryRow[] = [],
  budgetState?: "loading" | "error",
  planned?: number,
) {
  return render(
    <MemoryRouter>
      <BudgetLineChartCard
        monthKey="2026-10"
        today={{ year: 2026, month: 10, day: 1 }}
        isCurrentMonth
        onPreviousMonth={() => undefined}
        onNextMonth={() => undefined}
        canGoNextMonth={false}
        activityRange={{ from: "2026-10-01", to: "2026-10-01" }}
        pace={budgetPace}
        budgetState={budgetState}
        planned={planned}
        currency="USD"
        allocations={allocations}
        categoriesMeta={new Map()}
      />
    </MemoryRouter>,
  );
}

/** Food spent 1,234.50 of a 1,000 budget by day 16. */
function renderOverspentFood() {
  return render(
    <MemoryRouter>
      <BudgetLineChartCard
        monthKey="2026-10"
        today={{ year: 2026, month: 10, day: 16 }}
        isCurrentMonth
        onPreviousMonth={vi.fn()}
        onNextMonth={vi.fn()}
        canGoNextMonth={false}
        activityRange={{ from: "2026-10-01", to: "2026-10-31" }}
        pace={pace({
          elapsedDays: 16,
          available: 1000,
          spent: 1234.5,
          status: "over",
          expectedCurve: Array.from({ length: 31 }, (_, i) => (1000 * (i + 1)) / 31),
          spentCurve: Array.from({ length: 16 }, (_, i) => (i >= 4 ? 1234.5 : 0)),
        })}
        currency="USD"
        allocations={[
          row("food", { target: 1000, actual: 1234.5, remaining: -234.5, paceStatus: "over" }),
        ]}
        categoriesMeta={
          new Map([["food", { name: "Food", color: null, icon: null, parentId: null }]])
        }
      />
    </MemoryRouter>,
  );
}

afterEach(() => {
  localStorage.removeItem("privacy-settings");
});

describe("BudgetLineChartCard", () => {
  it("reads On track from the backend when rent was paid on its due day", () => {
    // Rent (1000, due on the 1st) paid on day 1 is most of the month's
    // budget; a straight day/days pace line would call it "trending high".
    renderCard(pace(), [
      row("cat_housing", {
        target: 1000,
        actual: 1000,
        remaining: 0,
        pacing: "monthly_on_day",
        dueDay: 1,
        paceStatus: "on_track",
      }),
    ]);

    expect(screen.getByText("On track")).toBeInTheDocument();
    expect(screen.queryByText("Trending high")).not.toBeInTheDocument();
    expect(screen.getByText("Day 1 / 31")).toBeInTheDocument();
  });

  it("shows the backend's approaching and over statuses", () => {
    renderCard(pace({ status: "approaching", spent: 1100, spentCurve: [1100] }));
    expect(screen.getByText("Trending high")).toBeInTheDocument();
  });

  it("shows over budget when the backend says so", () => {
    renderCard(pace({ status: "over", spent: 1700, spentCurve: [1700] }));
    expect(screen.getByText("Over budget")).toBeInTheDocument();
  });

  it("labels a once-a-month ring with its due day until it is due", () => {
    renderCard(pace(), [
      row("cat_subscriptions", {
        target: 30,
        pacing: "monthly_on_day",
        dueDay: 31,
        remaining: 30,
        paceStatus: "on_track",
      }),
      row("cat_food", {
        target: 200,
        actual: 250,
        remaining: -50,
        paceStatus: "over",
      }),
    ]);

    expect(screen.getByText("due day 31")).toBeInTheDocument();
    expect(screen.getByText("over")).toBeInTheDocument();
  });

  it("shows a ring for a category funded only by its rollover", () => {
    renderCard(pace(), [
      row("cat_gifts", {
        target: 0,
        rolloverIn: 50,
        actual: 80,
        remaining: -30,
        paceStatus: "over",
      }),
    ]);

    expect(screen.getByText("over")).toBeInTheDocument();
  });

  it("keeps a net refund signed in the ring's tooltip", () => {
    renderCard(pace(), [
      row("cat_food", {
        target: 100,
        actual: -50,
        remaining: 150,
        paceStatus: "on_track",
      }),
    ]);

    const ring = screen.getByTitle(/^cat_food:/);
    expect(ring.getAttribute("title")).toMatch(/-.*50.* \/ .*100/);
  });

  it("shows a rollover-funded ring in a month with nothing planned", () => {
    renderCard(
      pace({ available: 0 }),
      [
        row("cat_gifts", {
          target: 0,
          rolloverIn: 50,
          actual: 80,
          remaining: -30,
          paceStatus: "over",
        }),
      ],
      undefined,
      0,
    );

    expect(
      screen.queryByText("No monthly target set for this budget month."),
    ).not.toBeInTheDocument();
    expect(screen.getByText("over")).toBeInTheDocument();
  });

  it("asks for a budget when the month has none", () => {
    renderCard(null);
    expect(screen.getByText("No monthly target set for this budget month.")).toBeInTheDocument();
  });

  it("does not ask for a budget while the snapshot loads or after it fails", () => {
    renderCard(null, [], "loading");
    expect(screen.queryByText("No monthly target set for this budget month.")).toBeNull();
    expect(screen.queryByText("Set a budget →")).toBeNull();
    cleanup();

    renderCard(null, [], "error");
    expect(screen.getByText("This month's budget could not load.")).toBeInTheDocument();
    expect(screen.queryByText("No monthly target set for this budget month.")).toBeNull();
  });

  it("keeps the budget when a negative carry leaves nothing available", () => {
    render(
      <MemoryRouter>
        <BudgetLineChartCard
          monthKey="2026-10"
          today={{ year: 2026, month: 10, day: 1 }}
          isCurrentMonth
          onPreviousMonth={vi.fn()}
          onNextMonth={vi.fn()}
          canGoNextMonth={false}
          activityRange={{ from: "2026-10-01", to: "2026-10-01" }}
          pace={pace({ available: -20, spent: 10, status: "over" })}
          planned={100}
          currency="USD"
          allocations={[]}
          categoriesMeta={new Map()}
        />
      </MemoryRouter>,
    );
    expect(
      screen.queryByText("No monthly target set for this budget month."),
    ).not.toBeInTheDocument();
  });

  it("keeps finite chart coordinates when carry leaves nothing available and nothing is spent", () => {
    const { container } = render(
      <MemoryRouter>
        <BudgetLineChartCard
          monthKey="2026-10"
          today={{ year: 2026, month: 10, day: 1 }}
          isCurrentMonth
          onPreviousMonth={vi.fn()}
          onNextMonth={vi.fn()}
          canGoNextMonth={false}
          activityRange={{ from: "2026-10-01", to: "2026-10-01" }}
          pace={pace({
            available: 0,
            spent: 0,
            expectedCurve: Array.from({ length: 31 }, () => 0),
            spentCurve: [0],
          })}
          planned={100}
          currency="USD"
          allocations={[]}
          categoriesMeta={new Map()}
        />
      </MemoryRouter>,
    );
    // The budget chart is drawn, not the no-budget view.
    expect(
      screen.queryByText("No monthly target set for this budget month."),
    ).not.toBeInTheDocument();
    // Only the chart's own SVG: the card's icons are SVG paths too.
    const chart = container.querySelector('svg[viewBox="0 0 320 110"]');
    expect(chart).not.toBeNull();
    expect(chart?.querySelector("path")).not.toBeNull();
    const plotted = Array.from(chart?.querySelectorAll("path, line, circle") ?? []);
    const coordinates = plotted.flatMap((node) =>
      ["x1", "x2", "y1", "y2", "cx", "cy", "d"]
        .map((name) => node.getAttribute(name))
        .filter((value): value is string => value !== null),
    );
    expect(coordinates.length).toBeGreaterThan(0);
    expect(coordinates.join(" ")).not.toMatch(/NaN|Infinity/);
  });

  it("keeps a spent line below zero inside the chart", () => {
    const { container } = render(
      <MemoryRouter>
        <BudgetLineChartCard
          monthKey="2026-10"
          today={{ year: 2026, month: 10, day: 3 }}
          isCurrentMonth
          onPreviousMonth={vi.fn()}
          onNextMonth={vi.fn()}
          canGoNextMonth={false}
          activityRange={{ from: "2026-10-01", to: "2026-10-03" }}
          pace={pace({ elapsedDays: 3, spent: -400, spentCurve: [0, -400, -400] })}
          currency="USD"
          allocations={[]}
          categoriesMeta={new Map()}
        />
      </MemoryRouter>,
    );
    // The actual-spending path is the solid one.
    const actual = container.querySelector('svg path[stroke-width="2.5"]');
    expect(actual).not.toBeNull();
    const points = pathPoints(actual?.getAttribute("d") ?? "");
    expect(points).toHaveLength(3);
    for (const [x, y] of points) {
      expect(Number.isFinite(x) && Number.isFinite(y)).toBe(true);
      // The viewBox is 320 by 110.
      expect(x).toBeGreaterThanOrEqual(0);
      expect(x).toBeLessThanOrEqual(320);
      expect(y).toBeGreaterThanOrEqual(0);
      expect(y).toBeLessThanOrEqual(110);
    }
  });

  it("keeps a refunded spending peak inside the chart", () => {
    const { container } = render(
      <MemoryRouter>
        <BudgetLineChartCard
          monthKey="2026-10"
          today={{ year: 2026, month: 10, day: 3 }}
          isCurrentMonth
          onPreviousMonth={vi.fn()}
          onNextMonth={vi.fn()}
          canGoNextMonth={false}
          activityRange={{ from: "2026-10-01", to: "2026-10-03" }}
          pace={pace({
            elapsedDays: 3,
            available: 100,
            spent: 0,
            expectedCurve: Array.from({ length: 31 }, (_, i) => (100 * (i + 1)) / 31),
            spentCurve: [200, 0, 0],
          })}
          currency="USD"
          allocations={[]}
          categoriesMeta={new Map()}
        />
      </MemoryRouter>,
    );
    const actual = container.querySelector('svg path[stroke-width="2.5"]');
    const points = pathPoints(actual?.getAttribute("d") ?? "");
    expect(points).toHaveLength(3);
    for (const [x, y] of points) {
      expect(Number.isFinite(x) && Number.isFinite(y)).toBe(true);
      // The viewBox is 320 by 110.
      expect(x).toBeGreaterThanOrEqual(0);
      expect(x).toBeLessThanOrEqual(320);
      expect(y).toBeGreaterThanOrEqual(0);
      expect(y).toBeLessThanOrEqual(110);
    }
  });

  it("draws the expected line rising on the due day, not before it", () => {
    // Rent of 1000 due on day 3, nothing else.
    const expectedCurve = [0, 0, 1000, 1000];
    const { container } = render(
      <MemoryRouter>
        <BudgetLineChartCard
          monthKey="2026-10"
          today={{ year: 2026, month: 10, day: 1 }}
          isCurrentMonth
          onPreviousMonth={vi.fn()}
          onNextMonth={vi.fn()}
          canGoNextMonth={false}
          activityRange={{ from: "2026-10-01", to: "2026-10-01" }}
          pace={pace({ totalDays: 4, available: 1000, spent: 0, expectedCurve, spentCurve: [0] })}
          currency="USD"
          allocations={[]}
          categoriesMeta={new Map()}
        />
      </MemoryRouter>,
    );
    const d = container.querySelector('path[stroke-dasharray="3 4"]')?.getAttribute("d") ?? "";
    const points = pathPoints(d);
    const day3X = (points[points.length - 1][0] * 2) / 3;
    const jump = points.findIndex(
      ([x], index) => Math.abs(x - day3X) < 0.01 && points[index + 1]?.[0] === x,
    );
    expect(jump).toBeGreaterThan(0);
    const baseline = points[0][1];
    // Flat from day 1 up to and including the first point on day 3, then the
    // whole bill at once.
    for (const [, y] of points.slice(0, jump + 1)) {
      expect(y).toBe(baseline);
    }
    expect(points[jump + 1][1]).toBeLessThan(baseline);
  });

  it.each([
    ["JPY", 1234, 1000, "food: 1,234 / 1,000"],
    ["KWD", 1.2345, 1, "food: 1.235 / 1.000"],
    ["EUR", 1234.5, 1000, "food: 1.234,50 / 1.000,00"],
  ])("formats a %s ring's tooltip in the currency's format", (currency, spent, target, title) => {
    plainRender(
      <MemoryRouter>
        <FormattingProvider locale="US" currencyFormattingRegions={{ EUR: "DE" }}>
          <BudgetLineChartCard
            monthKey="2026-09"
            today={{ year: 2026, month: 9, day: 30 }}
            isCurrentMonth={false}
            onPreviousMonth={vi.fn()}
            onNextMonth={vi.fn()}
            canGoNextMonth={false}
            activityRange={{ from: "2026-09-01", to: "2026-09-30" }}
            pace={pace({
              totalDays: 30,
              elapsedDays: 30,
              live: false,
              available: target,
              spent,
              status: "over",
              expectedCurve: Array.from({ length: 30 }, () => target),
              spentCurve: Array.from({ length: 30 }, () => spent),
            })}
            currency={currency}
            allocations={[
              row("food", { target, actual: spent, remaining: target - spent, paceStatus: "over" }),
            ]}
            categoriesMeta={new Map()}
          />
        </FormattingProvider>
      </MemoryRouter>,
    );

    expect(screen.getByTitle(title)).toBeInTheDocument();
  });
});

describe("BudgetLineChartCard with Hide Balance", () => {
  it("shows the pace pill amount and the ring's amounts when amounts are visible", () => {
    renderOverspentFood();

    expect(screen.getByText("$235 over budget")).toBeInTheDocument();
    expect(screen.getByRole("link", { name: /\$235/ })).toHaveAttribute(
      "title",
      "Food: 1,234.50 / 1,000.00",
    );
  });

  it("masks the pace pill amount and the ring's tooltip", () => {
    // The card and `PrivacyAmount` read the stored setting the privacy hook is built on.
    localStorage.setItem("privacy-settings", "true");
    const { container } = renderOverspentFood();

    expect(screen.getByText("•••• over budget")).toBeInTheDocument();
    expect(screen.getByRole("link", { name: /••••/ })).toHaveAttribute(
      "title",
      "Food: •••• / ••••",
    );
    expect(container.textContent).not.toMatch(/\$/);
  });
});

describe("BudgetLineChartCard day axis", () => {
  it("keeps the day labels left to right in a right-to-left page, as the plot is", () => {
    document.documentElement.dir = "rtl";
    try {
      renderCard(pace());
      const first = screen.getByText("Day 1");
      const last = screen.getByText("Day 31");
      expect(first.parentElement).toHaveAttribute("dir", "ltr");
      expect(first.parentElement).toBe(last.parentElement);
      expect(first.compareDocumentPosition(last) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    } finally {
      document.documentElement.dir = "";
    }
  });
});

describe("BudgetLineChartCard spending rings", () => {
  it("rings only expense categories, not savings goals", () => {
    renderCard(pace(), [
      row("food", { target: 1000, actual: 1234.5, remaining: -234.5, paceStatus: "over" }),
      {
        ...row("cat_savings", { target: 400, actual: 350, remaining: 50, paceStatus: "on_track" }),
        taxonomyId: "savings_categories",
        paceStatus: null,
      },
    ]);

    expect(screen.getAllByRole("link", { name: /\$/ })).toHaveLength(1);
    expect(screen.getByRole("link", { name: /\$235/ })).toHaveAttribute(
      "title",
      "food: 1,234.50 / 1,000.00",
    );
  });

  it("measures a ring against its target plus the rollover carried in", () => {
    renderCard(pace(), [
      row("food", {
        target: 100,
        rolloverIn: 100,
        actual: 50,
        remaining: 150,
        rolloverEnabled: true,
        paceStatus: "on_track",
      }),
    ]);

    const link = screen.getByRole("link", { name: /\$150/ });
    expect(link).toHaveAttribute("title", "food: 50.00 / 200.00");
    // A quarter of the available 200 is used, not half of the 100 target.
    const circumference = 2 * Math.PI * 26;
    const filled = link.querySelectorAll("circle")[1]?.getAttribute("stroke-dasharray");
    expect(filled).toBe(`${circumference * 0.25} ${circumference}`);
  });
});
