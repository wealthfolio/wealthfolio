import { renderHook } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";

import { useLiabilities } from "./use-liabilities";

const netWorthState = vi.hoisted(() => ({
  isError: false,
  valueStatus: undefined as string | undefined,
  dropAmex: false,
}));

vi.mock("@/hooks/use-accounts", () => ({
  useAccounts: () => ({
    isLoading: false,
    accounts: [
      { id: "amex", name: "AMEX Credit Card", accountType: "CREDIT_CARD", isActive: true },
      { id: "neo", name: "Neo Financial", accountType: "CREDIT_CARD", isActive: true },
      // Hidden: listed only while it carries a balance, as in net worth.
      { id: "old", name: "Old card", accountType: "CREDIT_CARD", isActive: false },
      { id: "chq", name: "Chequing", accountType: "CASH", isActive: true },
      { id: "margin", name: "Margin account", accountType: "SECURITIES", isActive: true },
    ],
  }),
}));

vi.mock("@/hooks/use-alternative-assets", () => ({
  useAlternativeHoldings: () => ({
    data: [
      { id: "home-loan", kind: "liability", metadata: { sub_type: "mortgage" } },
      { id: "heloc-1", kind: "liability", metadata: { liability_type: "heloc" } },
      { id: "loan-1", kind: "liability", metadata: { sub_type: "other" } },
    ],
  }),
  useNetWorth: () => ({
    isLoading: false,
    isError: netWorthState.isError,
    data: {
      currency: "CAD",
      valueStatus: netWorthState.valueStatus,
      liabilities: {
        total: 255450,
        breakdown: [
          ...(netWorthState.dropAmex
            ? []
            : [
                {
                  category: "liability",
                  name: "AMEX Credit Card",
                  value: 150,
                  assetId: "CREDIT_CARD:amex",
                },
              ]),
          { category: "liability", name: "Car loan", value: 5000, assetId: "loan-1" },
          { category: "liability", name: "Home", value: 240000, assetId: "home-loan" },
          { category: "liability", name: "Home equity line", value: 10000, assetId: "heloc-1" },
          {
            category: "liability",
            name: "Margin account",
            value: 300,
            assetId: "BORROWING:margin",
          },
        ],
      },
    },
  }),
}));

describe("useLiabilities", () => {
  beforeEach(() => {
    netWorthState.isError = false;
    netWorthState.valueStatus = undefined;
    netWorthState.dropAmex = false;
  });

  it("lists every card, paid off or not, loans, and accounts borrowed against", () => {
    const { result } = renderHook(() => useLiabilities());

    expect(result.current.items).toEqual([
      {
        key: "home-loan",
        name: "Home",
        kind: "loan",
        owed: 240000,
        path: "/holdings/home-loan",
        liabilityType: "mortgage",
      },
      {
        key: "heloc-1",
        name: "Home equity line",
        kind: "loan",
        owed: 10000,
        path: "/holdings/heloc-1",
        liabilityType: "heloc",
      },
      { key: "loan-1", name: "Car loan", kind: "loan", owed: 5000, path: "/holdings/loan-1" },
      {
        key: "BORROWING:margin",
        name: "Margin account",
        kind: "borrowing",
        owed: 300,
        path: "/accounts/margin",
      },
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
    ]);
    expect(result.current.totalOwed).toBeCloseTo(255450);
    expect(result.current.currency).toBe("CAD");
    expect(result.current.isError).toBe(false);
    expect(result.current.isIncomplete).toBe(false);
  });

  it("marks a card missing from an incomplete balance sheet as unavailable, not paid off", () => {
    netWorthState.valueStatus = "unavailable";
    netWorthState.dropAmex = true;
    const { result } = renderHook(() => useLiabilities());
    const amex = result.current.items.find((item) => item.key === "CREDIT_CARD:amex");
    expect(amex).toMatchObject({ owed: 0, unavailable: true });
    const neo = result.current.items.find((item) => item.key === "CREDIT_CARD:neo");
    expect(neo?.unavailable).toBe(true);
  });

  it("reports an incomplete balance sheet, so the total is not shown as complete", () => {
    netWorthState.valueStatus = "unavailable";
    const { result } = renderHook(() => useLiabilities());
    expect(result.current.isIncomplete).toBe(true);
  });

  it("keeps a hidden card as unavailable while the balance sheet is incomplete", () => {
    netWorthState.valueStatus = "unavailable";
    const { result } = renderHook(() => useLiabilities());
    const old = result.current.items.find((item) => item.key === "CREDIT_CARD:old");
    expect(old).toMatchObject({ owed: 0, unavailable: true });
  });

  it("keeps an unavailable card in a past period's list", () => {
    netWorthState.valueStatus = "unavailable";
    netWorthState.dropAmex = true;
    const { result } = renderHook(() => useLiabilities({ asOf: "2026-10-31" }));
    expect(result.current.items.map((item) => item.key)).toContain("CREDIT_CARD:amex");
  });

  it("reports a failed balance request", () => {
    netWorthState.isError = true;
    const { result } = renderHook(() => useLiabilities());
    expect(result.current.isError).toBe(true);
  });
});
