import { deflator, realPerformance } from "@/lib/inflation";
import { describe, expect, it } from "vitest";
import type { PerformanceResult } from "@/lib/types";
import {
  chartViewFor,
  comparablePerformanceChartData,
  earliestPerformanceStartDate,
  seriesValueOn,
} from "./performance-chart-series";

interface Curves {
  /** Period value; a curve is attached only when the view has one. */
  twr?: number | null;
  moneyWeighted?: number | null;
}

function result(
  id: string,
  values: Curves,
  series = [
    { date: "2026-01-01", value: 0 },
    { date: "2026-01-31", value: values.twr ?? values.moneyWeighted ?? 0 },
  ],
  moneyWeightedSeries = series,
): PerformanceResult & { id: string; name: string } {
  const view = (value: number | null | undefined, curve: typeof series) =>
    value == null ? { unavailableReason: "Unavailable." } : { period: value, series: curve };
  return {
    id,
    name: id,
    scope: { id, currency: "USD" },
    period: { startDate: "2026-01-01", endDate: "2026-01-31" },
    returns: {
      twr: view(values.twr, series),
      moneyWeighted: view(values.moneyWeighted, moneyWeightedSeries),
      returnOnCost: { unavailableReason: "Unavailable." },
    },
    attribution: {
      contributions: 0,
      distributions: 0,
      income: 0,
      realizedPnl: 0,
      unrealizedPnlChange: 0,
      fxEffect: 0,
      fees: 0,
      taxes: 0,
      residual: 0,
    },
    risk: {
      volatility: null,
      maxDrawdown: null,
      peakDate: null,
      troughDate: null,
      recoveryDate: null,
      drawdownDurationDays: null,
    },
    dataQuality: {
      status: "ok",
      warnings: [],
      notApplicableReasons: [],
    },
  };
}

describe("comparablePerformanceChartData", () => {
  it("charts every item with a time-weighted curve, benchmarks included", () => {
    const data = comparablePerformanceChartData(
      [
        result("portfolio", { twr: 0.04, moneyWeighted: 0.03 }),
        result("SPY", { twr: 0.05, moneyWeighted: 0.05 }),
        // A holdings account over its full history has no time-weighted return.
        result("holdings", { twr: null }),
      ],
      "twr",
      "portfolio",
    );

    expect(data.map((item) => item.id)).toEqual(["portfolio", "SPY"]);
  });

  it("charts money-weighted curves with the selected item first", () => {
    const data = comparablePerformanceChartData(
      [
        result("portfolio", { twr: 0.04, moneyWeighted: 0.03 }),
        result("mixed", { twr: null, moneyWeighted: 0.06 }),
      ],
      "moneyWeighted",
      "mixed",
    );

    expect(data.map((item) => item.id)).toEqual(["mixed", "portfolio"]);
  });

  it("does not rebase money-weighted curves: each keeps its own start", () => {
    const early = [
      { date: "2026-01-01", value: 0 },
      { date: "2026-01-02", value: 0.02 },
      { date: "2026-01-03", value: 0.03 },
    ];
    const late = [
      { date: "2026-01-02", value: 0 },
      { date: "2026-01-03", value: 0.01 },
    ];
    const data = comparablePerformanceChartData(
      [
        result("early", { twr: 0.03, moneyWeighted: 0.03 }, early, early),
        result("late", { twr: 0.01, moneyWeighted: 0.01 }, late, late),
      ],
      "moneyWeighted",
      "early",
    );

    expect(data.map((item) => item.returns)).toEqual([early, late]);
  });

  it("charts the other items when the selected one has no curve in this method", () => {
    const data = comparablePerformanceChartData(
      [result("holdings", { twr: null }), result("SPY", { twr: 0.05 })],
      "twr",
      "holdings",
    );

    expect(data.map((item) => item.id)).toEqual(["SPY"]);
  });

  it("draws a benchmark's price line when it has no line in the chosen method", () => {
    // A mixed portfolio has no curve, and its benchmark has no deposits to
    // replay: the benchmark still draws, as its price return.
    const data = [
      result("portfolio", { twr: null, moneyWeighted: null }),
      { ...result("SPY", { twr: 0.05, moneyWeighted: null }), type: "symbol" as const },
    ];
    const view = chartViewFor(data, "moneyWeighted", "portfolio");
    const lines = comparablePerformanceChartData(data, view, "portfolio");

    expect(lines.map((item) => item.id)).toEqual(["SPY"]);
    expect(lines[0].returns.at(-1)?.value).toBe(0.05);
  });

  it("does not chart a line with fewer than two points", () => {
    const data = comparablePerformanceChartData(
      [
        result("portfolio", { twr: 0.04 }, [{ date: "2026-01-31", value: 0.04 }]),
        result("SPY", { twr: 0.05 }, [{ date: "2026-01-31", value: 0.05 }]),
      ],
      "twr",
      "portfolio",
    );

    expect(data).toEqual([]);
  });

  it("keeps each time-weighted line's own start, so it ends on its figure", () => {
    const portfolio = [
      { date: "2026-01-02", value: 0.02 },
      { date: "2026-01-03", value: 0.03 },
    ];
    const spy = [
      { date: "2026-01-01", value: 0.01 },
      { date: "2026-01-02", value: 0.04 },
      { date: "2026-01-03", value: 0.05 },
    ];
    const data = comparablePerformanceChartData(
      [result("portfolio", { twr: 0.03 }, portfolio), result("SPY", { twr: 0.05 }, spy)],
      "twr",
      "portfolio",
    );

    expect(data.map((item) => item.returns)).toEqual([portfolio, spy]);
  });

  it("leaves out a line whose dates don't overlap the selected one's", () => {
    const data = comparablePerformanceChartData(
      [
        result("portfolio", { twr: 0.03 }, [
          { date: "2026-01-01", value: 0 },
          { date: "2026-01-02", value: 0.02 },
        ]),
        result("closed", { twr: 0.01 }, [
          { date: "2025-02-01", value: 0 },
          { date: "2025-02-02", value: 0.01 },
        ]),
        result("older", { twr: 0.05 }, [
          { date: "2025-12-01", value: 0 },
          { date: "2026-01-01", value: 0.05 },
        ]),
      ],
      "twr",
      "portfolio",
    );

    expect(data.map((item) => item.id)).toEqual(["portfolio", "older"]);
  });
});

describe("seriesValueOn", () => {
  const returns = [
    { date: "2026-01-02", value: 0.01 },
    { date: "2026-01-05", value: 0.03 },
  ];
  const spy = { returns, type: "symbol" as const };

  it("keeps a benchmark's last value on days its market is closed", () => {
    expect(seriesValueOn(spy, "2026-01-02")).toBe(0.01);
    expect(seriesValueOn(spy, "2026-01-03")).toBe(0.01);
    expect(seriesValueOn(spy, "2026-01-05")).toBe(0.03);
  });

  it("gives nothing before a line starts or after it ends", () => {
    expect(seriesValueOn(spy, "2026-01-01")).toBeNull();
    expect(seriesValueOn(spy, "2026-01-06")).toBeNull();
    expect(seriesValueOn({ returns: [], type: "symbol" }, "2026-01-02")).toBeNull();
  });

  it("gives an account nothing on a day it has no point", () => {
    expect(seriesValueOn({ returns }, "2026-01-02")).toBe(0.01);
    expect(seriesValueOn({ returns }, "2026-01-03")).toBeNull();
  });
});

describe("chartViewFor", () => {
  it("draws the chosen method when the selected item has its curve", () => {
    const data = [result("portfolio", { twr: 0.04, moneyWeighted: 0.03 })];
    expect(chartViewFor(data, "moneyWeighted", "portfolio")).toBe("moneyWeighted");
  });

  it("draws a holdings account's ROI line over its full history, unrebased", () => {
    // No TWR or MWR over the full history: its return on investment stands in.
    const holdings = result("holdings", { twr: null, moneyWeighted: null });
    const roi = [
      { date: "2026-01-02", value: 0.1 },
      { date: "2026-01-31", value: 0.2 },
    ];
    holdings.returns.returnOnCost = { period: 0.2, series: roi };
    const data = [holdings, result("portfolio", { twr: 0.04 })];

    const view = chartViewFor(data, "twr", "holdings");
    expect(view).toBe("returnOnCost");
    expect(comparablePerformanceChartData(data, view, "holdings")).toEqual([
      { id: "holdings", name: "holdings", returns: roi },
    ]);
  });

  it("keeps benchmarks on an ROI chart, drawn as their price return", () => {
    const holdings = result("holdings", { twr: null, moneyWeighted: null });
    const roi = [
      { date: "2026-01-02", value: 0.1 },
      { date: "2026-01-31", value: 0.2 },
    ];
    holdings.returns.returnOnCost = { period: 0.2, series: roi };
    const spy = { ...result("SPY", { twr: 0.05, moneyWeighted: 0.05 }), type: "symbol" as const };

    const data = comparablePerformanceChartData([holdings, spy], "returnOnCost", "holdings");
    expect(data.map((item) => item.id)).toEqual(["holdings", "SPY"]);
    expect(data[1].returns).toEqual(spy.returns.twr.series);
  });
});

describe("earliestPerformanceStartDate", () => {
  it("returns undefined when there is no data", () => {
    expect(earliestPerformanceStartDate(undefined)).toBeUndefined();
    expect(earliestPerformanceStartDate([])).toBeUndefined();
    expect(earliestPerformanceStartDate([null])).toBeUndefined();
  });

  it("prefers period.startDate and picks the earliest across items", () => {
    const older = result("older", { twr: 0.1 }, [{ date: "2020-06-15", value: 0 }]);
    // period.startDate is authoritative even when series starts later
    older.period.startDate = "2019-03-04";
    const newer = result("newer", { twr: 0.2 }, [{ date: "2023-01-02", value: 0 }]);
    const date = earliestPerformanceStartDate([newer, older])!;
    expect(date.getFullYear()).toBe(2019);
    expect(date.getMonth()).toBe(2);
    expect(date.getDate()).toBe(4);
  });

  it("falls back to the first series point without period.startDate", () => {
    const item = result("item", { twr: 0 }, [{ date: "2021-11-30", value: 0 }]);
    item.period.startDate = null;
    const date = earliestPerformanceStartDate([item])!;
    expect(date.getFullYear()).toBe(2021);
    expect(date.getMonth()).toBe(10); // November, 0-based
    expect(date.getDate()).toBe(30);
  });

  it("ignores unparseable dates", () => {
    const item = result("item", { twr: 0 }, [{ date: "not-a-date", value: 0 }]);
    item.period.startDate = undefined;
    expect(earliestPerformanceStartDate([item])).toBeUndefined();
  });
});

describe("real performance curves", () => {
  const index = deflator({ "2025-12": 100, "2026-01": 110, "2026-02": 120, "2026-03": 125 })!;

  it("uses the replay's opening close and carried end only for the money-weighted return", () => {
    const nominal = result("SPY", { twr: 0.1, moneyWeighted: 0.21 });
    nominal.returns.moneyWeighted.measurementPeriod = {
      startDate: "2025-12-31",
      endDate: "2026-02-01",
    };
    nominal.returns.moneyWeighted.series = [
      { date: "2026-01-01", value: 0.1 },
      { date: "2026-02-01", value: 0.21 },
      { date: "2026-03-01", value: 0.21 },
    ];
    const { twr, moneyWeighted } = realPerformance(nominal, index).returns;
    expect(twr.period).toBeCloseTo(0.1);
    expect(moneyWeighted.period).toBeCloseTo(1.21 / 1.2 - 1);
    expect(moneyWeighted.series?.[0].value).toBeCloseTo(0);
    expect(moneyWeighted.series?.at(-1)?.value).toBeCloseTo(1.21 / 1.2 - 1);
  });

  it("keeps an account's exit return flat while prices rise after withdrawal", () => {
    const nominal = result("account", { moneyWeighted: 0.1 });
    nominal.period.endDate = "2026-03-01";
    nominal.returns.moneyWeighted.measurementPeriod = {
      startDate: "2026-01-01",
      endDate: "2026-01-31",
    };
    nominal.returns.moneyWeighted.series?.push({ date: "2026-03-01", value: 0.1 });
    const { moneyWeighted } = realPerformance(nominal, index).returns;
    expect(moneyWeighted.period).toBeCloseTo(0.1);
    expect(moneyWeighted.series?.at(-1)?.value).toBeCloseTo(0.1);
  });

  it.each(["twr", "moneyWeighted"] as const)(
    "keeps a carried %s point at its measured value when returns resume",
    (metric) => {
      const nominal = result("account", { [metric]: 0.25 });
      nominal.period.endDate = "2026-03-01";
      nominal.returns[metric].series = [
        { date: "2026-01-31", value: 0.1 },
        { date: "2026-02-28", effectiveDate: "2026-01-31", value: 0.1 },
        { date: "2026-03-01", value: 0.25 },
      ];
      const adjusted = realPerformance(nominal, index).returns[metric];
      expect(adjusted.series?.[1].value).toBeCloseTo(0.1);
      expect(adjusted.period).toBeCloseTo(1.25 / (125 / 110) - 1);
    },
  );

  it("deflates TWR from its first funded close, even when amounts open earlier", () => {
    const nominal = result("account", { twr: 0.1 });
    nominal.amounts = { startDate: "2026-01-01", flows: "confirmed" };
    nominal.period.endDate = "2026-03-01";
    nominal.returns.twr.measurementPeriod = { startDate: "2026-02-01", endDate: "2026-03-01" };
    nominal.returns.twr.series?.push({ date: "2026-03-01", value: 0.1 });
    const { twr } = realPerformance(nominal, index).returns;
    expect(twr.period).toBeCloseTo(1.1 / (125 / 120) - 1);
    expect(twr.series).toEqual([{ date: "2026-03-01", value: twr.period }]);
  });

  it("only adjusts ROI with a dated basis", () => {
    const nominal = result("holdings", {});
    nominal.returns.returnOnCost = { period: 0.25, series: [{ date: "2026-03-01", value: 0.25 }] };
    expect(realPerformance(nominal, index).returns.returnOnCost).toMatchObject({
      period: null,
      series: [],
    });
    expect(nominal.returns.returnOnCost.period).toBe(0.25);
    nominal.returns.returnOnCost.measurementPeriod = {
      startDate: "2026-01-01",
      endDate: "2026-03-01",
    };
    expect(realPerformance(nominal, index).returns.returnOnCost.period).toBeCloseTo(
      1.25 / (125 / 110) - 1,
    );
  });

  it("excludes pre-funding points without mutating the nominal curve", () => {
    const nominal = result("account", { twr: 0.1 });
    nominal.amounts = { startDate: "2026-01-01", flows: "confirmed" };
    nominal.period.startDate = "2025-12-01";
    nominal.returns.twr.series?.unshift({ date: "2025-12-01", value: 0 });
    const real = realPerformance(nominal, index);
    expect(real.returns.twr.series?.[0]).toEqual({ date: "2026-01-01", value: 0 });
    expect(nominal.returns.twr.series?.[0].date).toBe("2025-12-01");
  });
});
