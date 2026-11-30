import { describe, expect, it } from "vitest";
import enPerformance from "@/i18n/locales/en/performance.json";
import type { PerformanceResult } from "@/lib/types";
import i18n from "@/i18n/i18n";
import {
  benchmarkPresentation,
  buildSelectedItemData,
  metricPresentation,
} from "./performance-view-model";

const t = i18n.getFixedT("en");
const numberFormatting = {
  formatDecimal: (value: string | number) => Number(value).toFixed(2),
};

function sampleResult(overrides: Partial<PerformanceResult> = {}): PerformanceResult {
  return {
    scope: { id: "SPY", currency: "USD" },
    period: { startDate: "2026-01-01", endDate: "2026-06-01" },
    returns: {
      twr: { period: 0.1 },
      moneyWeighted: { period: 0.1 },
      returnOnCost: {},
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
    risk: { volatility: 0.12, maxDrawdown: -0.04 },
    dataQuality: { status: "ok", warnings: [], notApplicableReasons: [] },
    basisStatus: "complete",
    summary: {
      amount: null,
      basis: "notApplicable",
      quality: "ok",
      amountStatus: "unavailable",
      basisStatus: "complete",
      reasons: [],
    },
    ...overrides,
  };
}

describe("performance-view-model", () => {
  it("provides short labels directly from metricPresentation", () => {
    expect(metricPresentation("twr", t).shortLabel).toBe(enPerformance.metric.time_weighted_short);
    expect(metricPresentation("moneyWeighted", t).shortLabel).toBe(
      enPerformance.metric.money_weighted_short,
    );
    expect(metricPresentation("returnOnCost", t).shortLabel).toBe(
      enPerformance.metric.return_on_cost_short,
    );
  });

  it("names the replayed scope on benchmark labels when multiple accounts are compared", () => {
    const named = benchmarkPresentation("moneyWeighted", t, "TFSA");
    expect(named.label).toBe("Money-weighted (TFSA deposits)");
    expect(named.shortLabel).toBe("With TFSA deposits");

    const generic = benchmarkPresentation("moneyWeighted", t);
    expect(generic.label).toBe(enPerformance.metric.benchmark_money_weighted);
    expect(generic.shortLabel).toBe(enPerformance.metric.benchmark_money_weighted_short);
  });

  it("keeps a lump-sum replayed benchmark labelled as replayed even when MWR equals price return", () => {
    const data = buildSelectedItemData({
      id: "SPY",
      name: "SPY",
      result: sampleResult(),
      isSymbol: true,
      returnView: "moneyWeighted",
      hasBenchmarkReplayScope: true,
      replayScopeName: "TFSA",
      accountNamesById: new Map(),
      numberFormatting,
      t,
    });

    expect(data.shortLabel).toBe("With TFSA deposits");
    expect(data.label).toBe("Money-weighted (TFSA deposits)");
    expect(data.showSecondaryReturn).toBe(true);
    expect(data.secondaryReturnLabel).toBe(enPerformance.metric.price_return);
  });

  it("shows an unscoped benchmark as price return only", () => {
    const data = buildSelectedItemData({
      id: "SPY",
      name: "SPY",
      result: sampleResult(),
      isSymbol: true,
      returnView: "moneyWeighted",
      hasBenchmarkReplayScope: false,
      accountNamesById: new Map(),
      numberFormatting,
      t,
    });

    expect(data.shortLabel).toBe(enPerformance.metric.price_return_short);
    expect(data.showSecondaryReturn).toBe(false);
  });

  it("shows a single price-return N/A tile when a benchmark has no quotes in MWR mode", () => {
    const data = buildSelectedItemData({
      id: "NEWIPO",
      name: "NEWIPO",
      result: sampleResult({
        scope: { id: "NEWIPO", currency: "USD" },
        returns: {
          twr: { unavailableReasonCode: "TWO_QUOTE_POINTS_REQUIRED" },
          moneyWeighted: { unavailableReasonCode: "TWO_QUOTE_POINTS_REQUIRED" },
          returnOnCost: {},
        },
      }),
      isSymbol: true,
      returnView: "moneyWeighted",
      hasBenchmarkReplayScope: true,
      replayScopeName: "TFSA",
      accountNamesById: new Map(),
      numberFormatting,
      t,
    });

    expect(data.shortLabel).toBe(enPerformance.metric.price_return_short);
    expect(data.selectedMetricValue).toBeNull();
    expect(data.showSecondaryReturn).toBe(false);
  });
});
