import type { TrackedItem } from "@/lib/types";
import { describe, expect, it } from "vitest";
import {
  addPerformanceChart,
  benchmarksOnOtherCharts,
  duplicatePerformanceChart,
  MAX_PERFORMANCE_CHARTS,
  movePerformanceChart,
  removePerformanceChart,
  type PerformanceChartConfig,
} from "./performance-charts";

const account = (id: string): TrackedItem => ({
  id,
  type: "account",
  name: id,
  accountScope: { type: "account", accountId: id },
});
const symbol = (id: string): TrackedItem => ({ id, type: "symbol", name: id });
const chart = (id: string, items: TrackedItem[]): PerformanceChartConfig => ({
  id,
  items,
  selectedItemId: null,
});
const ids = (list: { id: string }[]) => list.map((entry) => entry.id);

describe("performance charts", () => {
  const charts = [
    chart("one", [account("a"), symbol("SPY")]),
    chart("two", [account("b"), symbol("QQQ"), symbol("SPY")]),
    chart("three", [account("c")]),
  ];

  it("adds a chart only with items and below the limit", () => {
    expect(ids(addPerformanceChart(charts, [account("d")], "four"))).toEqual([
      "one",
      "two",
      "three",
      "four",
    ]);
    expect(addPerformanceChart(charts, [], "four")).toBe(charts);
    const full = Array.from({ length: MAX_PERFORMANCE_CHARTS }, (_, i) => chart(`c${i}`, []));
    expect(addPerformanceChart(full, [account("d")], "extra")).toBe(full);
  });

  it("adds a monthly card with one account", () => {
    const next = addPerformanceChart(charts, [account("d"), account("e")], "four", "monthly");
    expect(next.at(-1)).toEqual({
      id: "four",
      kind: "monthly",
      items: [account("d")],
      selectedItemId: null,
    });
  });

  it("adds a valuation chart with every account", () => {
    const next = addPerformanceChart(charts, [account("d"), account("e")], "four", "valuation");
    expect(next.at(-1)).toEqual({
      id: "four",
      kind: "valuation",
      items: [account("d"), account("e")],
      selectedItemId: null,
    });
  });

  it("adds a realized gains card with one account", () => {
    const next = addPerformanceChart(charts, [account("d"), account("e")], "four", "realized");
    expect(next.at(-1)).toEqual({
      id: "four",
      kind: "realized",
      items: [account("d")],
      selectedItemId: null,
    });
  });

  it("duplicates a chart right after itself", () => {
    const next = duplicatePerformanceChart(charts, 0, "copy");
    expect(ids(next)).toEqual(["one", "copy", "two", "three"]);
    expect(next[1].items).toEqual(charts[0].items);
  });

  it("moves a chart one place and ignores moves past either end", () => {
    expect(ids(movePerformanceChart(charts, 2, -1))).toEqual(["one", "three", "two"]);
    expect(movePerformanceChart(charts, 0, -1)).toBe(charts);
    expect(movePerformanceChart(charts, 2, 1)).toBe(charts);
  });

  it("removes a chart but keeps the last one", () => {
    expect(ids(removePerformanceChart(charts, 1))).toEqual(["one", "three"]);
    const single = [charts[0]];
    expect(removePerformanceChart(single, 0)).toBe(single);
  });

  it("offers each benchmark from the other charts once, leaving out the chart's own", () => {
    expect(ids(benchmarksOnOtherCharts(charts, 2))).toEqual(["SPY", "QQQ"]);
    expect(ids(benchmarksOnOtherCharts(charts, 0))).toEqual(["QQQ"]);
    expect(ids(benchmarksOnOtherCharts(charts, null))).toEqual(["SPY", "QQQ"]);
  });
});
