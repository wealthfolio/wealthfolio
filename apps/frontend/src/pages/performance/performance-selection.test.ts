import { describe, expect, it } from "vitest";
import { PORTFOLIO_SCOPE_ID } from "@/lib/constants";
import type { TrackedItem } from "@/lib/types";
import {
  ALL_PORTFOLIO_ITEM,
  migratePerformanceSelectedItemId,
  migratePerformanceSelectedItems,
  prunePerformanceSelectedItems,
} from "./performance-selection";

describe("performance selection migration", () => {
  it("migrates the legacy TOTAL portfolio item to the scoped portfolio item", () => {
    const staleItems: TrackedItem[] = [
      {
        id: "TOTAL",
        type: "account",
        name: "All Portfolio",
      },
    ];

    expect(migratePerformanceSelectedItems(staleItems)).toEqual([ALL_PORTFOLIO_ITEM]);
    expect(migratePerformanceSelectedItemId("TOTAL")).toBe(PORTFOLIO_SCOPE_ID);
  });

  it("keeps stable references when no migration is needed", () => {
    const items: TrackedItem[] = [
      ALL_PORTFOLIO_ITEM,
      {
        id: "acc-1",
        type: "account",
        name: "Brokerage",
        accountScope: { type: "account", accountId: "acc-1" },
      },
    ];

    expect(migratePerformanceSelectedItems(items)).toBe(items);
    expect(migratePerformanceSelectedItemId(PORTFOLIO_SCOPE_ID)).toBe(PORTFOLIO_SCOPE_ID);
  });
});

describe("prunePerformanceSelectedItems", () => {
  const known = new Set(["a", "hidden", "archived"]);

  it("preserves valid scopes, symbols and intentionally empty comparisons", () => {
    const items = [
      ALL_PORTFOLIO_ITEM,
      { id: "a", type: "account" as const, name: "Legacy account" },
      { id: "symbol", type: "symbol" as const, name: "Benchmark" },
      {
        id: "p",
        type: "account" as const,
        name: "Portfolio",
        accountScope: { type: "portfolio" as const, portfolioId: "p" },
      },
      {
        id: "accounts:archived,hidden",
        type: "account" as const,
        name: "Hidden + Archived",
        accountScope: { type: "accounts" as const, accountIds: ["hidden", "archived"] },
      },
    ];
    expect(prunePerformanceSelectedItems(items, known)).toBe(items);
    const empty: typeof items = [];
    expect(prunePerformanceSelectedItems(empty, known)).toBe(empty);
  });

  it("drops the entire scope if any member was deleted and falls back when nothing remains", () => {
    const item: TrackedItem = {
      id: "accounts:a,deleted",
      type: "account",
      name: "A + Deleted",
      accountScope: { type: "accounts", accountIds: ["a", "deleted"] },
    };
    expect(prunePerformanceSelectedItems([item], known)).toEqual([ALL_PORTFOLIO_ITEM]);
    const benchmark = { id: "symbol", type: "symbol" as const, name: "Benchmark" };
    expect(prunePerformanceSelectedItems([item, benchmark], known)).toEqual([benchmark]);
  });
});
