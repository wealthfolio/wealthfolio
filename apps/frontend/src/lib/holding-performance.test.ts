import { describe, expect, it } from "vitest";
import { HoldingType } from "./constants";
import type { Holding } from "./types";

import {
  getAveragePrice,
  getBaseHoldingPerformancePercent,
  presentHoldingPerformance,
  getBaseHoldingPerformancePercentForMode,
} from "./holding-performance";

describe("getAveragePrice", () => {
  const costBasis = { local: 9_900, base: 9_900 };

  it.each([
    [{ costBasis, quantity: 10_000, contractMultiplier: 0.01 }, 99],
    [{ costBasis, quantity: 1, contractMultiplier: 100 }, 99],
    [{ costBasis, quantity: 100 }, 99],
    [{ costBasis, quantity: 100, contractMultiplier: 0 }, 99],
    [{ costBasis, quantity: 0, contractMultiplier: 0.01 }, null],
    [{ costBasis: null, quantity: 100 }, null],
  ])("divides the cost by quantity and multiplier: %o", (holding, expected) => {
    expect(getAveragePrice(holding)).toBe(expected);
  });
});

describe("getBaseHoldingPerformancePercent", () => {
  it("derives FX-inclusive percentages independently from local performance", () => {
    const holding = {
      costBasis: { local: 100, base: 50 },
      unrealizedGain: { local: 10, base: -20 },
      realizedGain: { local: 20, base: 5 },
      totalGain: { local: 30, base: -15 },
      totalReturn: { local: 35, base: -13 },
      returnBasis: { local: 150, base: 75 },
    };

    expect(getBaseHoldingPerformancePercent(holding, "unrealizedGain")).toBe(-0.4);
    expect(getBaseHoldingPerformancePercent(holding, "realizedGain")).toBe(0.2);
    expect(getBaseHoldingPerformancePercent(holding, "totalGain")).toBe(-0.2);
    expect(getBaseHoldingPerformancePercent(holding, "totalReturn")).toBeCloseTo(-13 / 75);
  });

  it("divides by each long and short side's whole cost, so they do not cancel", () => {
    // A short opened at 100 and covered at 140, and a long bought at 101 now
    // worth 120: signed, the bases leave 1 and the -21 would read -2,100%.
    const holding = {
      costBasis: { local: 101, base: 101 },
      unrealizedGain: { local: 19, base: 19 },
      realizedGain: { local: -40, base: -40 },
      totalGain: { local: -21, base: -21 },
      totalReturn: { local: -21, base: -21 },
      returnBasis: { local: 1, base: 1 },
      grossCostBasis: { local: 101, base: 101 },
      grossReturnBasis: { local: 201, base: 201 },
    };

    expect(getBaseHoldingPerformancePercent(holding, "unrealizedGain")).toBe(19 / 101);
    expect(getBaseHoldingPerformancePercent(holding, "realizedGain")).toBe(-0.4);
    expect(getBaseHoldingPerformancePercent(holding, "totalGain")).toBe(-21 / 201);
    expect(getBaseHoldingPerformancePercent(holding, "totalReturn")).toBe(-21 / 201);
  });

  it("matches the backend zero-basis behavior", () => {
    const holding = {
      costBasis: { local: 0, base: 0 },
      unrealizedGain: { local: 0, base: 0 },
      realizedGain: null,
      totalGain: { local: 0, base: 0 },
      totalReturn: { local: 0, base: 1 },
      returnBasis: { local: 0, base: 0 },
    };

    expect(getBaseHoldingPerformancePercent(holding, "unrealizedGain")).toBe(0);
    expect(getBaseHoldingPerformancePercent(holding, "totalGain")).toBe(0);
    expect(getBaseHoldingPerformancePercent(holding, "totalReturn")).toBeNull();
  });
});

describe("getBaseHoldingPerformancePercentForMode", () => {
  it("uses base returns for pnl and return modes while preserving daily performance", () => {
    const holding = {
      costBasis: { local: 100, base: 100 },
      dayChangePct: -0.02,
      unrealizedGain: { local: -10, base: 10 },
      realizedGain: null,
      totalGain: { local: -10, base: 10 },
      totalReturn: { local: -5, base: 12 },
      returnBasis: { local: 100, base: 100 },
    };

    expect(getBaseHoldingPerformancePercentForMode(holding, "daily")).toBe(-0.02);
    expect(getBaseHoldingPerformancePercentForMode(holding, "pnl")).toBe(0.1);
    expect(getBaseHoldingPerformancePercentForMode(holding, "return")).toBe(0.12);
  });

  it("preserves unavailable total return even when gains are known", () => {
    const holding = {
      costBasis: { local: 100, base: 100 },
      dayChangePct: null,
      unrealizedGain: { local: -10, base: 10 },
      realizedGain: null,
      totalGain: { local: -10, base: 10 },
      totalReturn: null,
      returnBasis: { local: 100, base: 100 },
    };

    expect(getBaseHoldingPerformancePercentForMode(holding, "daily")).toBeNull();
    expect(getBaseHoldingPerformancePercentForMode(holding, "return")).toBeNull();
  });

  it("preserves unavailable total PnL even when unrealized gains are known", () => {
    const holding = {
      costBasis: { local: 100, base: 100 },
      dayChangePct: null,
      unrealizedGain: { local: -10, base: 10 },
      realizedGain: null,
      totalGain: null,
      totalReturn: null,
      returnBasis: { local: 100, base: 100 },
    };

    expect(getBaseHoldingPerformancePercentForMode(holding, "pnl")).toBeNull();
  });
});

describe("presentHoldingPerformance", () => {
  const snapshot: Holding = {
    id: "asset",
    accountId: "snapshot",
    holdingType: HoldingType.SECURITY,
    quantity: 10,
    asOfDate: "2026-01-02",
    localCurrency: "USD",
    baseCurrency: "CAD",
    weight: 1,
    marketValue: { local: 120, base: 135 },
    costBasis: { local: 100, base: 150 },
    unrealizedGain: { local: 20, base: -15 },
    unrealizedGainPct: 0.2,
    realizedGain: { local: null, base: null },
    totalGain: { local: null, base: null },
    totalReturn: { local: null, base: null },
    income: { local: 5, base: 7 },
  };

  it.each(["pnl", "return"] as const)(
    "shows only the open gain in %s for snapshot and mixed holdings",
    (mode) => {
      expect(presentHoldingPerformance(snapshot, mode, "local")).toEqual({
        amount: 20,
        percent: 0.2,
        isFallback: true,
      });
      // Same asset in two accounts. The merged row has no lifetime sales
      // history, even though one account has recorded sales and dividends.
      const mixed = {
        ...snapshot,
        accountId: "all",
        sourceAccountIds: ["snapshot", "trades"],
        costBasis: { local: 200, base: 300 },
        unrealizedGain: { local: 40, base: -15 },
        marketValue: { local: 240, base: 285 },
      };
      expect(presentHoldingPerformance(mixed, mode, "base")).toEqual({
        amount: -15,
        percent: -0.05,
        isFallback: true,
      });
    },
  );

  it("keeps recorded sales, income and genuine zero totals", () => {
    const known = {
      ...snapshot,
      realizedGain: { local: -20, base: 15 },
      returnBasis: { local: 200, base: 300 },
      totalGain: { local: 0, base: 0 },
      totalGainPct: 0,
      totalReturn: { local: 5, base: 7 },
      totalReturnPct: 0.025,
    };
    expect(presentHoldingPerformance(known, "pnl", "local")).toEqual({
      amount: 0,
      percent: 0,
      isFallback: false,
    });
    expect(presentHoldingPerformance(known, "return", "local")).toEqual({
      amount: 5,
      percent: 0.025,
      isFallback: false,
    });
    expect(
      presentHoldingPerformance(
        { ...known, totalReturn: null, totalReturnPct: null },
        "return",
        "base",
      ).isFallback,
    ).toBe(false);
  });

  it("preserves missing values, closed positions and explicit daily or unrealized views", () => {
    for (const change of [
      { isClosed: true },
      { holdingType: HoldingType.CASH },
      { costBasis: null },
      { unrealizedGain: { local: 20, base: null } },
    ]) {
      expect(presentHoldingPerformance({ ...snapshot, ...change }, "pnl", "base").isFallback).toBe(
        false,
      );
    }
    expect(presentHoldingPerformance(snapshot, "daily", "base").isFallback).toBe(false);
    expect(presentHoldingPerformance(snapshot, "unrealized", "base").isFallback).toBe(false);
    expect(
      presentHoldingPerformance(
        { ...snapshot, unrealizedGain: { local: 20, base: 0 } },
        "pnl",
        "base",
      ),
    ).toEqual({
      amount: 0,
      percent: 0,
      isFallback: true,
    });
  });
});
