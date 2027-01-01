import type { IncomeReportMonth } from "@/lib/types";
import { describe, expect, it } from "vitest";
import { barSegments, chartTicks, incomeBars, incomeSeries } from "./income-bars";

function months(count: number): IncomeReportMonth[] {
  return Array.from({ length: count }, (_, index) => ({
    month: `${2020 + Math.floor(index / 12)}-${String((index % 12) + 1).padStart(2, "0")}`,
    received: 1,
    estimated: 0,
    previous: 2,
    items: [
      {
        assetId: "KO",
        symbol: "KO",
        accountId: "a",
        accountName: "A",
        received: 1,
        estimated: 0,
      },
    ],
  }));
}

describe("income bars", () => {
  it("draws up to three years by month and more by year", () => {
    expect(incomeBars(months(36))).toHaveLength(36);
    const years = incomeBars(months(37));
    expect(years.map(({ key, received, previous }) => [key, received, previous])).toEqual([
      ["2020", 12, 24],
      ["2021", 12, 24],
      ["2022", 12, 24],
      ["2023", 1, 2],
    ]);
    expect(years[0].month).toBeUndefined();
    expect(years[0].items).toHaveLength(1);
    expect(years[0].items[0].received).toBe(12);
  });

  it("splits a bar by holding and puts the smaller ones together", () => {
    const items = [60, 50, 40, 30, 20, 7, 3].map((received, index) => ({
      assetId: `A${index}`,
      symbol: `A${index}`,
      accountId: "a",
      accountName: "A",
      received,
      estimated: 0,
    }));
    const bars = incomeBars([
      { month: "2026-01", received: 210, estimated: 0, previous: 0, items },
    ]);
    const series = incomeSeries(bars, "holding");
    expect(series.map(({ label }) => label)).toEqual(["A0", "A1", "A2", "A3", "A4", undefined]);
    expect(barSegments(bars[0], "holding", series).map(({ amount }) => amount)).toEqual([
      60, 50, 40, 30, 20, 10,
    ]);
    expect(incomeSeries(bars, "account").map(({ label }) => label)).toEqual(["A"]);
  });

  it("covers the largest amount with round steps", () => {
    expect(chartTicks(466)).toEqual([0, 200, 400, 600]);
    expect(chartTicks(400)).toEqual([0, 100, 200, 300, 400]);
    expect(chartTicks(0)).toEqual([0]);
  });
});
