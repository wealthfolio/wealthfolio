import { createFormatter } from "@wealthfolio/ui";
import type { TFunction } from "i18next";
import { describe, expect, it } from "vitest";

import type { CategoryAllocation, NetWorthHistoryPoint, TaxonomyAllocation } from "@/lib/types";
import { localizeAllocation } from "@/lib/taxonomy-labels";
import {
  computeMomentum,
  computeVelocity,
  deriveChange,
  formatChangePercent,
  hadBalanceBefore,
  investmentAllocation,
  isPlainPercent,
  parseHistory,
  type ParsedHistoryPoint,
} from "./utils";

function rawPoint(overrides: Partial<NetWorthHistoryPoint>): NetWorthHistoryPoint {
  return {
    date: "2024-01-01",
    portfolioValue: 0,
    alternativeAssetsValue: 0,
    totalLiabilities: 0,
    totalAssets: 0,
    netWorth: 0,
    netContribution: 0,
    breakdown: {},
    currency: "USD",
    ...overrides,
  };
}

function point(overrides: Partial<ParsedHistoryPoint>): ParsedHistoryPoint {
  return {
    date: "2024-01-01",
    netWorth: 0,
    totalAssets: 0,
    totalLiabilities: 0,
    portfolioValue: 0,
    alternativeAssetsValue: 0,
    netContribution: 0,
    breakdown: {},
    ...overrides,
  };
}

describe("net worth utils", () => {
  it("does not derive growth by bridging incomplete history", () => {
    expect(
      parseHistory([
        rawPoint({ netWorth: 100 }),
        rawPoint({ date: "2024-01-02", valueStatus: "unavailable", netWorth: 100000 }),
        rawPoint({ date: "2024-01-03", netWorth: 120 }),
      ]),
    ).toEqual([]);
  });

  it("parses history and breakdown values into finite numbers", () => {
    const parsed = parseHistory([
      rawPoint({
        portfolioValue: 100.25,
        alternativeAssetsValue: 50,
        totalLiabilities: 25,
        totalAssets: 150.25,
        netWorth: 125.25,
        netContribution: 80,
        breakdown: { cash: 10.5, investments: Number.NaN },
      }),
    ]);

    expect(parsed).toEqual([
      expect.objectContaining({
        portfolioValue: 100.25,
        alternativeAssetsValue: 50,
        totalLiabilities: 25,
        totalAssets: 150.25,
        netWorth: 125.25,
        netContribution: 80,
        breakdown: { cash: 10.5, investments: 0 },
      }),
    ]);
  });

  it("derives asset and liability changes with the right sign", () => {
    expect(deriveChange([100, 125], false)).toEqual({ amount: 25, percent: 0.25, isNew: false });
    expect(deriveChange([125, 100], true)).toEqual({ amount: 25, percent: 0.2, isNew: false });
    expect(deriveChange([100], false)).toEqual({ amount: 0, percent: 0, isNew: false });
  });

  it("reports no percentage when the range starts without a usable baseline", () => {
    // A category added mid-range must read as "New", never as 0%.
    expect(deriveChange([0, 400_000], false)).toEqual({
      amount: 400_000,
      percent: null,
      isNew: true,
    });
    // Forward-filled rounding residue must not become a denominator.
    const residue = deriveChange([2e-8, 25_000], false);
    expect(residue.percent).toBeNull();
    expect(residue.amount).toBeCloseTo(25_000);
    // The floor applies to both ends: a row that still ends below one unit never
    // became real, so residue surfacing from zero does not earn the "New" label.
    expect(deriveChange([0, 2e-8], false).isNew).toBe(false);
    // A real balance is a baseline, however large the swing on top of it.
    expect(deriveChange([1, 3], false)).toEqual({ amount: 2, percent: 2, isNew: false });
  });

  it("formats change percentages, collapsing unreadable ratios to a multiple", () => {
    const formatting = createFormatter("en-US");
    expect(
      formatChangePercent({ amount: 25, percent: 0.25, isNew: false }, "New", formatting),
    ).toBe("25.0%");
    expect(formatChangePercent({ amount: 400, percent: 4, isNew: false }, "New", formatting)).toBe(
      "400%",
    );
    // 500 → 1,250,000 is 249,900%, which nobody can read; show the multiple.
    expect(
      formatChangePercent({ amount: 1_249_500, percent: 2499, isNew: false }, "New", formatting),
    ).toBe("2.5K×");
    expect(
      formatChangePercent({ amount: 400_000, percent: null, isNew: true }, "New", formatting),
    ).toBe("New");
    expect(
      formatChangePercent({ amount: -5, percent: null, isNew: false }, "New", formatting),
    ).toBe("—");
  });

  it("labels a liability added mid-range as new, despite the inverted sign", () => {
    const formatting = createFormatter("en-US");
    // A mortgage taken out during the range: raw series grows 0 -> 400k, but the
    // liability sign convention makes `amount` negative. "New" must follow the raw
    // values, not the sign, or a new mortgage reads as "-$400K —".
    const mortgage = deriveChange([0, 400_000], true);
    expect(mortgage.amount).toBe(-400_000);
    expect(mortgage.percent).toBeNull();
    expect(formatChangePercent(mortgage, "New", formatting)).toBe("New");

    // The mirror case: a dust liability cleared to zero never had a baseline and
    // is not new, so it must stay an em dash even though `amount` is positive.
    const dustCleared = deriveChange([0.5, 0], true);
    expect(dustCleared.amount).toBe(0.5);
    expect(formatChangePercent(dustCleared, "New", formatting)).toBe("—");
  });

  it("does not label a paid-off card that is used again as new", () => {
    const formatting = createFormatter("en-US");
    const history = [point({ date: "2025-06-01" }), point({ date: "2026-06-01" })];
    // The card owed a balance before the range, was paid to zero, and was charged
    // again: the same 0 -> balance series as a new card, but it is not new.
    const reused = deriveChange([0, 300], true, hadBalanceBefore(history, "2024-01-10"));
    expect(reused).toEqual({ amount: -300, percent: null, isNew: false });
    expect(formatChangePercent(reused, "New", formatting)).toBe("—");

    // A first balance inside the range is still new, as is a row the backend
    // does not date.
    expect(deriveChange([0, 300], true, hadBalanceBefore(history, "2025-09-01")).isNew).toBe(true);
    expect(deriveChange([0, 300], true, hadBalanceBefore(history, undefined)).isNew).toBe(true);
    expect(hadBalanceBefore([], "2024-01-10")).toBe(false);
  });

  it("keeps the plain-percent range in step with the multiple threshold", () => {
    expect(isPlainPercent(9.99)).toBe(true);
    expect(isPlainPercent(-9.99)).toBe(true);
    expect(isPlainPercent(10)).toBe(false);
    expect(isPlainPercent(null)).toBe(false);
  });

  it("decomposes monthly velocity into portfolio gains, other asset changes, contributions, and equity built", () => {
    const history = [
      point({
        date: "2024-01-01",
        netWorth: 900,
        totalAssets: 1000,
        totalLiabilities: 100,
        portfolioValue: 700,
        alternativeAssetsValue: 300,
        netContribution: 600,
      }),
      point({
        date: "2024-02-01",
        netWorth: 1120,
        totalAssets: 1200,
        totalLiabilities: 80,
        portfolioValue: 820,
        alternativeAssetsValue: 380,
        netContribution: 650,
      }),
    ];

    const velocity = computeVelocity(history);
    const expectedMonths = 31 / (365.25 / 12);

    expect(velocity).toMatchObject({
      netChange: 220,
      portfolioGains: 70,
      otherAssetChanges: 80,
      contributions: 50,
      equityBuilt: 20,
    });
    expect(velocity?.months).toBeCloseTo(expectedMonths);
    expect(velocity?.perMonth).toBeCloseTo(220 / expectedMonths);
  });

  it("does not count repaid margin borrowing twice", () => {
    // Investments 10,000; a 1,000 deposit takes cash from -2,000 to -1,000.
    const velocity = computeVelocity([
      point({
        date: "2024-01-01",
        netWorth: 8000,
        totalAssets: 10000,
        totalLiabilities: 2000,
        portfolioValue: 8000,
        netContribution: 8000,
        breakdown: { "BORROWING:margin-1": 2000 },
      }),
      point({
        date: "2024-02-01",
        netWorth: 9000,
        totalAssets: 10000,
        totalLiabilities: 1000,
        portfolioValue: 9000,
        netContribution: 9000,
        breakdown: { "BORROWING:margin-1": 1000 },
      }),
    ]);
    expect(velocity).toMatchObject({ netChange: 1000, contributions: 1000, equityBuilt: 0 });
  });

  it("keeps portfolio gains separate from vehicle depreciation", () => {
    const velocity = computeVelocity([
      point({
        date: "2024-01-01",
        netWorth: 10000,
        totalAssets: 10000,
        portfolioValue: 5000,
        alternativeAssetsValue: 5000,
        netContribution: 5000,
      }),
      point({
        date: "2024-07-01",
        netWorth: 11100,
        totalAssets: 11100,
        portfolioValue: 7300,
        alternativeAssetsValue: 3800,
        netContribution: 7000,
      }),
    ]);
    expect(velocity).toMatchObject({
      netChange: 1100,
      portfolioGains: 300,
      otherAssetChanges: -1200,
      contributions: 2000,
      equityBuilt: 0,
    });
  });

  it("includes newly recorded assets in other asset changes", () => {
    expect(
      computeVelocity([
        point({ date: "2024-01-01" }),
        point({
          date: "2024-02-01",
          netWorth: 5000,
          totalAssets: 5000,
          alternativeAssetsValue: 5000,
        }),
      ]),
    ).toMatchObject({ portfolioGains: 0, otherAssetChanges: 5000 });
  });

  it("compares current momentum against an equal prior window", () => {
    const momentum = computeMomentum(
      [
        point({ date: "2024-01-01", netWorth: 100 }),
        point({ date: "2024-02-01", netWorth: 130 }),
        point({ date: "2024-03-01", netWorth: 150 }),
        point({ date: "2024-04-01", netWorth: 210 }),
      ],
      "2024-03-01",
      "2024-04-01",
    );

    expect(momentum).toMatchObject({
      currentChange: 60,
      priorChange: 50,
      beatBy: 10,
    });
    expect(momentum?.bars).toEqual([
      { month: "2024-02", value: 0, current: false },
      { month: "2024-03", value: 20, current: true },
      { month: "2024-04", value: 60, current: true },
    ]);
  });

  it("compares explicit years to the complete prior calendar year, including its first day", () => {
    const momentum = computeMomentum(
      [
        point({ date: "2024-01-01", netWorth: 100 }),
        point({ date: "2024-01-02", netWorth: 225 }),
        point({ date: "2024-12-31", netWorth: 300 }),
        point({ date: "2025-01-01", netWorth: 400 }),
        point({ date: "2025-12-31", netWorth: 700 }),
      ],
      "2025-01-01",
      "2025-12-31",
      2025,
    );
    expect(momentum).toMatchObject({ currentChange: 300, priorChange: 200, beatBy: 100 });
  });

  it("removes cash from investment allocation and rescales the remaining categories", () => {
    const allocation: TaxonomyAllocation = {
      taxonomyId: "asset-class",
      taxonomyName: "Asset Class",
      color: "#000",
      categories: [
        {
          categoryId: "CASH",
          categoryName: "Renamed by the user",
          color: "#ccc",
          value: 200,
          percentage: 33.33,
          children: [
            {
              categoryId: "CASH_BANK_DEPOSITS",
              categoryName: "Bank Deposits",
              color: "#ccc",
              value: 200,
              percentage: 33.33,
            },
          ],
        },
        {
          categoryId: "stocks",
          categoryName: "Stocks",
          color: "#0a0",
          value: 300,
          percentage: 50,
        },
        {
          categoryId: "bonds",
          categoryName: "Bonds",
          color: "#00a",
          value: 100,
          percentage: 16.67,
        },
      ],
    };

    const result = investmentAllocation(allocation);

    expect(result?.categories.map((category) => category.categoryName)).toEqual([
      "Stocks",
      "Bonds",
    ]);
    expect(result?.categories[0].percentage).toBe(75);
    expect(result?.categories[1].percentage).toBe(25);
    expect(investmentAllocation(undefined)).toBeUndefined();
  });

  it("keeps the translated name of a security classified as Cash itself", () => {
    const row = { color: "#ccc", value: 100, percentage: 50 };
    const t = ((key: string, options?: { category?: string }) =>
      options?.category ? `${key} ${options.category}` : key) as unknown as TFunction;
    const localized = localizeAllocation(t, {
      taxonomyId: "asset_classes",
      taxonomyName: "Asset Classes",
      color: "#000",
      categories: [
        {
          ...row,
          categoryId: "CASH",
          categoryName: "Liquidity",
          children: [
            { ...row, categoryId: "CASH_BANK_DEPOSITS", categoryName: "Deposits" },
            { ...row, categoryId: "CASH__rest", categoryName: "Other Cash", isResidual: true },
          ],
        },
      ],
    });
    expect(investmentAllocation(localized)?.categories.map((c) => c.categoryName)).toEqual([
      "common:allocation_other_in_category Liquidity",
    ]);
  });

  it("keeps cash-like securities in the Investments allocation, without the account cash", () => {
    const category = (categoryId: string, value: number, children?: CategoryAllocation[]) => ({
      categoryId,
      categoryName: categoryId === "CASH" ? "Cash" : categoryId,
      color: "#ccc",
      value,
      percentage: 0,
      children,
    });
    const shares = (cash: CategoryAllocation) =>
      investmentAllocation({
        taxonomyId: "asset_classes",
        taxonomyName: "Asset Classes",
        color: "#000",
        categories: [cash, category("EQUITY", 100)],
      })?.categories.map(({ categoryId, percentage }) => [categoryId, percentage]);

    expect(
      shares(
        category("CASH", 800, [
          category("CASH_BANK_DEPOSITS", 500),
          category("CASH_MONEY_MARKET", 300),
        ]),
      ),
    ).toEqual([
      ["CASH_MONEY_MARKET", 75],
      ["EQUITY", 25],
    ]);
    // A fund classified as Cash itself leaves the class without children.
    expect(shares(category("CASH", 300, []))).toEqual([
      ["CASH", 75],
      ["EQUITY", 25],
    ]);
  });
});
