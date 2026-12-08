import type { RealizedSale } from "@/lib/types";
import { describe, expect, it } from "vitest";
import {
  costBasisMethods,
  exactSum,
  filterSales,
  isSameFilter,
  realizedBars,
  realizedGroups,
  realizedTotals,
} from "./realized-gains";

function sale(
  activityId: string,
  date: string,
  realizedGain: number | null,
  overrides: Partial<RealizedSale> = {},
): RealizedSale {
  return {
    activityId,
    accountId: "a",
    assetId: "NVDA",
    symbol: "NVDA",
    assetName: "NVIDIA",
    kind: "SELL",
    date,
    quantity: 10,
    costBasis: realizedGain == null ? null : 100,
    proceeds: realizedGain == null ? null : 100 + realizedGain,
    realizedGain,
    costBasisMethod: "FIFO",
    ...overrides,
  };
}

describe("realizedTotals", () => {
  it("adds gains and losses apart and leaves unknown amounts out", () => {
    const totals = realizedTotals([
      sale("s1", "2026-03-14", 50),
      sale("s2", "2026-04-02", -20),
      sale("s3", "2026-05-01", 0),
      sale("s4", "2026-06-01", null),
    ]);
    expect(totals).toEqual({
      gain: 30,
      gainCount: 1,
      gainAmount: 50,
      lossCount: 1,
      lossAmount: -20,
      proceeds: 330,
      unknownCount: 1,
    });
  });

  it("has no gain or proceeds when no sale has one, rather than zero", () => {
    expect(realizedTotals([sale("s1", "2026-03-14", null)])).toMatchObject({
      gain: null,
      proceeds: null,
      unknownCount: 1,
    });
  });
});

describe("realizedGroups", () => {
  it("groups by asset, largest gain first, a group with an unknown sale last", () => {
    const groups = realizedGroups([
      sale("s1", "2026-03-14", 50),
      sale("s2", "2026-04-02", -20, { assetId: "PYPL", symbol: "PYPL" }),
      sale("s3", "2026-05-01", 30),
      sale("s4", "2026-06-01", null, { assetId: "XYZ", symbol: null, assetName: "Xyz Corp" }),
    ]);
    expect(groups.map((group) => [group.label, group.realizedGain, group.sales.length])).toEqual([
      ["NVDA", 80, 2],
      ["PYPL", -20, 1],
      ["Xyz Corp", null, 1],
    ]);
    expect(groups[0]).toMatchObject({ costBasis: 200, proceeds: 280 });
  });
});

describe("realizedBars", () => {
  it("has a bar for every month of the period, starting after its first day", () => {
    const bars = realizedBars([sale("s1", "2026-03-14", 50), sale("s2", "2026-03-20", -80)], {
      start: "2026-01-31",
      end: "2026-04-15",
    });
    expect(bars).toEqual([
      { year: 2026, month: 2, gain: 0 },
      { year: 2026, month: 3, gain: -30 },
      { year: 2026, month: 4, gain: 0 },
    ]);
  });

  it("shows years from the first sale when the period is longer than two years", () => {
    const bars = realizedBars([sale("s1", "2023-06-01", 50), sale("s2", "2025-02-01", 10)], {
      start: "1970-01-01",
      end: "2026-12-08",
    });
    expect(bars).toEqual([
      { year: 2023, gain: 50 },
      { year: 2024, gain: 0 },
      { year: 2025, gain: 10 },
      { year: 2026, gain: 0 },
    ]);
  });

  it("gives gains that cancel out a bar of exactly zero", () => {
    const bars = realizedBars(
      [
        sale("s1", "2026-03-01", 0.1),
        sale("s2", "2026-03-02", 0.2),
        sale("s3", "2026-03-03", -0.3),
      ],
      { start: "2026-02-28", end: "2026-03-31" },
    );
    expect(bars).toEqual([{ year: 2026, month: 3, gain: 0 }]);
  });

  it("keeps a stored amount's eight decimals, so a bar shows what the table does", () => {
    const bars = realizedBars([sale("s1", "2026-03-01", 0.00499999)], {
      start: "2026-02-28",
      end: "2026-03-31",
    });
    expect(bars).toEqual([{ year: 2026, month: 3, gain: 0.00499999 }]);
  });

  it("starts at the first sale without a start, and has no bars without sales", () => {
    expect(realizedBars([sale("s1", "2026-11-03", 5)], { end: "2026-12-08" })).toEqual([
      { year: 2026, month: 11, gain: 5 },
      { year: 2026, month: 12, gain: 0 },
    ]);
    expect(realizedBars([], { end: "2026-12-08" })).toEqual([]);
  });
});

describe("costBasisMethods", () => {
  it("lists each method once", () => {
    expect(
      costBasisMethods([
        sale("s1", "2026-03-14", 1),
        sale("s2", "2026-03-15", 1, { costBasisMethod: "HIFO" }),
        sale("s3", "2026-03-16", 1),
      ]),
    ).toEqual(["FIFO", "HIFO"]);
  });
});

describe("filterSales", () => {
  const sales = [
    sale("gain", "2026-03-14", 30),
    sale("loss", "2026-03-30", -20),
    sale("even", "2025-12-01", 0),
    sale("unknown", "2026-04-02", null),
  ];
  const ids = (filter: Parameters<typeof filterSales>[1]) =>
    filterSales(sales, filter).map((item) => item.activityId);

  it("keeps every sale without a filter", () => {
    expect(ids(null)).toEqual(["gain", "loss", "even", "unknown"]);
  });

  it("keeps only gains or only losses, leaving out even and unknown sales", () => {
    expect(ids({ kind: "gain" })).toEqual(["gain"]);
    expect(ids({ kind: "loss" })).toEqual(["loss"]);
  });

  it("keeps a month's or a year's sales, unknown amounts included", () => {
    expect(ids({ kind: "bar", year: 2026, month: 3 })).toEqual(["gain", "loss"]);
    expect(ids({ kind: "bar", year: 2026 })).toEqual(["gain", "loss", "unknown"]);
    expect(ids({ kind: "bar", year: 2025, month: 3 })).toEqual([]);
  });
});

describe("isSameFilter", () => {
  it("matches the same tile or bar only", () => {
    expect(isSameFilter({ kind: "gain" }, { kind: "gain" })).toBe(true);
    expect(isSameFilter({ kind: "gain" }, { kind: "loss" })).toBe(false);
    expect(
      isSameFilter({ kind: "bar", year: 2026, month: 3 }, { kind: "bar", year: 2026, month: 3 }),
    ).toBe(true);
    expect(isSameFilter({ kind: "bar", year: 2026, month: 3 }, { kind: "bar", year: 2026 })).toBe(
      false,
    );
    expect(isSameFilter(null, { kind: "gain" })).toBe(false);
  });
});

describe("half-cent sums", () => {
  it("are the same exact amount in the totals, the symbol row and the bar", () => {
    const sales = [sale("s1", "2026-03-02", 1000.11), sale("s2", "2026-03-20", -1000.105)];

    expect(realizedTotals(sales).gain).toBe(0.005);
    expect(realizedGroups(sales)[0].realizedGain).toBe(0.005);
    expect(realizedBars(sales, { start: "2026-02-28", end: "2026-03-31" })).toEqual([
      { year: 2026, month: 3, gain: 0.005 },
    ]);
  });

  it("keep a sale's own amount, however many decimals it has", () => {
    // 0.49999999 GBp in pounds: a sale row shows £0.00, so must every sum.
    const sales = [sale("s1", "2026-03-02", 0.0049999999)];

    expect(realizedTotals(sales).gain).toBe(0.0049999999);
    expect(realizedGroups(sales)[0].realizedGain).toBe(0.0049999999);
    expect(realizedBars(sales, { start: "2026-02-28", end: "2026-03-31" })[0].gain).toBe(
      0.0049999999,
    );
  });
});

describe("exactSum", () => {
  it("adds decimals exactly, small, large and negative", () => {
    expect(exactSum([0.1, 0.2, -0.3])).toBe(0);
    expect(exactSum([1e-7, 2e-7])).toBe(3e-7);
    expect(exactSum([-0.5, 0.25])).toBe(-0.25);
    expect(exactSum([123456789.12, 0.005])).toBe(123456789.125);
    expect(exactSum([1e21, 1])).toBe(1e21 + 1);
    expect(exactSum([])).toBe(0);
  });
});
