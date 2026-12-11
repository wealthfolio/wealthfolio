import { describe, expect, it } from "vitest";

import type { TaxonomyCategory } from "@/lib/types";

import { DIRECT_ROW_ID } from "../../../lib/category-drilldown";
import type { BudgetCategoryRow } from "../../../types/budget";
import type { CategoryBreakdownRow } from "../../../types/report";
import { buildTree, formatDelta } from "./builders";

const category = (id: string, name: string, parentId: string | null = null): TaxonomyCategory => ({
  id,
  taxonomyId: "spending_categories",
  parentId,
  name,
  key: id,
  color: "#A35742",
  sortOrder: 0,
  createdAt: "",
  updatedAt: "",
});

const row = (categoryId: string, amount: number): CategoryBreakdownRow => ({
  taxonomyId: "spending_categories",
  categoryId,
  amount,
  count: 1,
});

const budgetRow = (categoryId: string, target: number): BudgetCategoryRow =>
  ({ categoryId, target, groupId: null }) as unknown as BudgetCategoryRow;

const taxonomyCategories = [
  category("housing", "Housing"),
  category("rent", "Rent", "housing"),
  category("utilities", "Utilities", "housing"),
  category("furnishing", "Furnishing", "housing"),
  category("groceries", "Groceries"),
];

const tree = (
  breakdown: CategoryBreakdownRow[],
  priorBreakdown: CategoryBreakdownRow[] = [],
  budget: BudgetCategoryRow[] = [],
) =>
  buildTree({
    breakdown,
    priorBreakdown,
    budgetRows: budget,
    taxonomyCategories,
    sort: "spent",
    compareNames: (a, b) => a.localeCompare(b),
    directLabel: "Direct",
  });

const childRows = (node: { children: { id: string; name: string; spent: number }[] }) =>
  node.children.map(({ id, name, spent }) => [id, name, spent]);

describe("buildTree subcategories", () => {
  it("lists subcategories largest first, with direct spending and refunds, adding up to the parent", () => {
    const [housing] = tree([
      row("utilities", 210),
      row("rent", 1800),
      row("housing", 60),
      // Refunds outweighed what was spent on furnishing this period.
      row("furnishing", -250),
    ]);

    expect(housing.spent).toBe(1820);
    expect(childRows(housing)).toEqual([
      ["rent", "Rent", 1800],
      ["utilities", "Utilities", 210],
      [DIRECT_ROW_ID, "Direct", 60],
      ["furnishing", "Furnishing", -250],
    ]);
    expect(housing.children.reduce((total, child) => total + child.spent, 0)).toBe(housing.spent);
  });

  it("adds no direct row to a category without subcategory rows", () => {
    const nodes = tree([row("housing", 1820), row("groceries", 640)], [row("housing", 1700)]);

    expect(nodes.map((node) => [node.id, node.spent, node.priorSpent, node.children])).toEqual([
      ["housing", 1820, 1700, []],
      ["groceries", 640, 0, []],
    ]);
  });

  it("drops sub-cent noise instead of drawing a $0.00 row", () => {
    const [housing] = tree([row("rent", 1800), row("utilities", 0.001), row("housing", -0.002)]);

    expect(childRows(housing)).toEqual([["rent", "Rent", 1800]]);
  });
});

describe("buildTree refund handling", () => {
  it("shows a refund-only category with no budget (spent < 0, no priorSpent, no budget)", () => {
    const nodes = tree([row("groceries", -50)]);

    expect(nodes).toHaveLength(1);
    expect(nodes[0].id).toBe("groceries");
    expect(nodes[0].spent).toBe(-50);
  });

  it("shows a refund-only subcategory and subtracts it from the parent total", () => {
    const [housing] = tree([row("rent", 1800), row("furnishing", -300)]);

    expect(housing.spent).toBe(1500);
    const furnishing = housing.children.find((c) => c.id === "furnishing");
    expect(furnishing?.spent).toBe(-300);
  });

  it("includes a refund-only category that has a budget allocation", () => {
    const nodes = tree([row("groceries", -50)], [], [budgetRow("groceries", 500)]);

    expect(nodes.some((n) => n.id === "groceries")).toBe(true);
  });

  it("shows a category whose only signal is a negative prior-period amount", () => {
    // priorSpent is no longer clamped, so a prior-period refund with no
    // current spend still produces a row (useful for the delta column).
    const nodes = tree([], [row("groceries", -40)]);
    expect(nodes).toHaveLength(1);
    expect(nodes[0].priorSpent).toBe(-40);
  });
});

describe("formatDelta", () => {
  const fmt: Parameters<typeof formatDelta>[2] = {
    formatPercent: (v, opts) => `${((v ?? 0) * 100).toFixed(opts?.digits ?? 0)}%`,
  };

  it("returns — for no change", () => {
    expect(formatDelta(0, 100, fmt)).toBe("—");
  });

  it("returns new for first-time spend", () => {
    expect(formatDelta(50, 0, fmt)).toBe("new");
  });

  it("returns — when spend went to zero from something positive (no arrow)", () => {
    // delta = 0, so "—" regardless
    expect(formatDelta(0, 50, fmt)).toBe("—");
  });

  it("formats an increase as ↑ percentage", () => {
    expect(formatDelta(20, 100, fmt)).toBe("↑ 20%");
  });

  it("formats a decrease as ↓ percentage", () => {
    expect(formatDelta(-30, 100, fmt)).toBe("↓ 30%");
  });

  it("shows an amount instead of percentage when prior period was negative", () => {
    const fmtWithAmount: Parameters<typeof formatDelta>[2] = {
      ...fmt,
      formatAmount: (v, _currency) => `$${Number(v).toFixed(2)}`,
    };
    // prior was -50, now +30: delta = +80
    expect(formatDelta(80, -50, fmtWithAmount, "USD")).toBe("↑ $80.00");
    // prior was -50, now -70: delta = -20
    expect(formatDelta(-20, -50, fmtWithAmount, "USD")).toBe("↓ $20.00");
  });

  it("falls back to percentage when prior period is negative but no formatter provided", () => {
    // formatAmount not provided — falls through to percentage using |baseline|
    expect(formatDelta(80, -50, fmt)).toBe("↑ 160%");
  });
});
