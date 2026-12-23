import { describe, expect, it } from "vitest";
import enPerformance from "@/i18n/locales/en/performance.json";
import type { PerformanceResult } from "@/lib/types";
import i18n from "@/i18n/i18n";
import {
  benchmarkPresentation,
  buildSelectedItemData,
  metricPresentation,
  performanceDateRanges,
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

  it("names the method of the yearly rate it shows beside the other method's", () => {
    const yearResult = sampleResult({
      scope: { id: "portfolio:all", currency: "USD" },
      period: { startDate: "2024-01-01", endDate: "2026-06-01" },
      returns: {
        twr: { period: 0.19, annualized: 0.05 },
        moneyWeighted: { period: 0.17, annualized: 0.045 },
        returnOnCost: {},
      },
    });
    const build = (returnView: "twr" | "moneyWeighted", isSymbol = false, replayed = false) =>
      buildSelectedItemData({
        id: isSymbol ? "SPY" : "portfolio:all",
        name: isSymbol ? "SPY" : "All Portfolio",
        result: yearResult,
        isSymbol,
        returnView,
        hasBenchmarkReplayScope: replayed,
        accountNamesById: new Map(),
        numberFormatting,
        t,
      });

    const moneyWeighted = build("moneyWeighted");
    expect(moneyWeighted.annualizedReturn).toBe(0.045);
    expect(moneyWeighted.annualizedReturnLabel).toBe(enPerformance.metric.annualized_mwr);
    expect(moneyWeighted.annualizedReturnShortLabel).toBe(enPerformance.metric.ann_mwr_short);
    expect(moneyWeighted.secondaryReturnShortLabel).toBe(enPerformance.metric.ann_twr_short);

    const timeWeighted = build("twr");
    expect(timeWeighted.annualizedReturnShortLabel).toBe(enPerformance.metric.ann_twr_short);
    expect(timeWeighted.secondaryReturnShortLabel).toBe(enPerformance.metric.ann_mwr_short);

    // A benchmark's time-weighted view is its price return: the plain name stays.
    expect(build("twr", true).annualizedReturnShortLabel).toBe(
      enPerformance.metric.annualized_short,
    );
    // A benchmark not replayed with the scope's money has no money-weighted rate.
    expect(build("moneyWeighted", true).annualizedReturnShortLabel).toBe(
      enPerformance.metric.annualized_short,
    );
    expect(build("moneyWeighted", true, true).annualizedReturnShortLabel).toBe(
      enPerformance.metric.ann_mwr_short,
    );
  });

  it("shows a 365-day benchmark replay annualized return even when trading-day price period is 364 days", () => {
    // Replay covers 2024-06-28 through Saturday 2025-06-28 (365 days), while
    // the benchmark's last trading quote is Friday 2025-06-27 (364 days).
    const weekendYearResult = sampleResult({
      period: { startDate: "2024-06-28", endDate: "2025-06-27" },
      returns: {
        twr: { period: 0.14, annualized: null },
        moneyWeighted: { period: 0.12, annualized: 0.12 },
        returnOnCost: {},
      },
    });

    const replayed = buildSelectedItemData({
      id: "SPY",
      name: "SPY",
      result: weekendYearResult,
      isSymbol: true,
      returnView: "moneyWeighted",
      hasBenchmarkReplayScope: true,
      accountNamesById: new Map(),
      numberFormatting,
      t,
    });
    expect(replayed.annualizedReturn).toBe(0.12);

    // When the engine withholds annualized (sub-year replay), UI keeps it null.
    const shortReplay = buildSelectedItemData({
      id: "SPY",
      name: "SPY",
      result: sampleResult({
        period: { startDate: "2024-06-28", endDate: "2025-06-27" },
        returns: {
          twr: { period: 0.14, annualized: null },
          moneyWeighted: { period: 0.12, annualized: null },
          returnOnCost: {},
        },
      }),
      isSymbol: true,
      returnView: "moneyWeighted",
      hasBenchmarkReplayScope: true,
      accountNamesById: new Map(),
      numberFormatting,
      t,
    });
    expect(shortReplay.annualizedReturn).toBeNull();

    // When price return stands in (replay unavailable), keep gating on result.period.
    const fallbackToPrice = buildSelectedItemData({
      id: "SPY",
      name: "SPY",
      result: sampleResult({
        period: { startDate: "2024-06-28", endDate: "2025-06-27" },
        returns: {
          twr: { period: 0.14, annualized: 0.141 },
          moneyWeighted: { unavailableReasonCode: "BENCHMARK_REPLAY_UNAVAILABLE" },
          returnOnCost: {},
        },
      }),
      isSymbol: true,
      returnView: "moneyWeighted",
      hasBenchmarkReplayScope: true,
      accountNamesById: new Map(),
      numberFormatting,
      t,
    });
    expect(fallbackToPrice.annualizedReturn).toBeNull();

    // Non-replayed benchmark (TWR mode) also keeps gating on result.period.
    const priceOnly = buildSelectedItemData({
      id: "SPY",
      name: "SPY",
      result: sampleResult({
        period: { startDate: "2024-06-28", endDate: "2025-06-27" },
        returns: {
          twr: { period: 0.14, annualized: 0.141 },
          moneyWeighted: { period: 0.14, annualized: 0.141 },
          returnOnCost: {},
        },
      }),
      isSymbol: true,
      returnView: "twr",
      hasBenchmarkReplayScope: false,
      accountNamesById: new Map(),
      numberFormatting,
      t,
    });
    expect(priceOnly.annualizedReturn).toBeNull();
  });

  it("heads a benchmark with the account start it follows inside a bounded range", () => {
    const formatCalendarDateRange = (start: string, end: string) => `${start}..${end}`;
    const benchmark = (requestedStartDate: string | undefined, benchmarkStartDate?: string) =>
      performanceDateRanges({
        result: sampleResult({ period: { startDate: "2023-03-28", endDate: "2026-03-01" } }),
        isSymbol: true,
        requestedStartDate,
        benchmarkStartDate,
        formatCalendarDateRange,
      });

    expect(benchmark("2021-03-01", "2023-03-28")).toEqual({
      measuredDateRange: "2023-03-28..2026-03-01",
      attributionDateRange: null,
    });
    // Starting with the range, or on ALL, keeps the range's own label.
    expect(benchmark("2021-03-01", "2021-03-01").measuredDateRange).toBeNull();
    expect(benchmark("2021-03-01").measuredDateRange).toBeNull();
    expect(benchmark(undefined, "2023-03-28").measuredDateRange).toBeNull();
  });

  it("resolves heading and attribution date ranges across all tracking modes and windows", () => {
    const formatCalendarDateRange = (start: string, end: string) => `${start}..${end}`;

    // Transactions, All Time, normal inception: heading keeps "All Time", attribution shows period.
    expect(
      performanceDateRanges({
        result: sampleResult({
          period: { startDate: "2026-01-01", endDate: "2026-03-01" },
          amounts: { startDate: "2026-01-01", flows: "confirmed" },
          summary: {
            amount: 100,
            basis: "marketValue",
            quality: "ok",
            amountStatus: "complete",
            basisStatus: "complete",
            reasons: [],
          },
        }),
        isSymbol: false,
        requestedStartDate: undefined,
        formatCalendarDateRange,
      }),
    ).toEqual({
      measuredDateRange: null,
      attributionDateRange: "2026-01-01..2026-03-01",
    });

    // Transactions, All Time, income before first deposit: heading uses funded start, attribution keeps period.
    expect(
      performanceDateRanges({
        result: sampleResult({
          period: { startDate: "2026-01-01", endDate: "2026-03-01" },
          amounts: { startDate: "2026-02-01", flows: "confirmed" },
          summary: {
            amount: 1208.5,
            basis: "marketValue",
            quality: "ok",
            amountStatus: "complete",
            basisStatus: "complete",
            reasons: [],
          },
        }),
        isSymbol: false,
        requestedStartDate: undefined,
        formatCalendarDateRange,
      }),
    ).toEqual({
      measuredDateRange: "2026-02-01..2026-03-01",
      attributionDateRange: "2026-01-01..2026-03-01",
    });

    // Transactions, bounded range covering full history vs opening inside range.
    expect(
      performanceDateRanges({
        result: sampleResult({
          period: { startDate: "2026-01-01", endDate: "2026-03-01" },
          amounts: { startDate: "2026-01-01", flows: "confirmed" },
        }),
        isSymbol: false,
        requestedStartDate: "2026-01-01",
        formatCalendarDateRange,
      }),
    ).toEqual({
      measuredDateRange: null,
      attributionDateRange: "2026-01-01..2026-03-01",
    });

    expect(
      performanceDateRanges({
        result: sampleResult({
          period: { startDate: "2026-01-15", endDate: "2026-03-01" },
          amounts: { startDate: "2026-02-01", flows: "confirmed" },
        }),
        isSymbol: false,
        requestedStartDate: "2026-01-01",
        formatCalendarDateRange,
      }),
    ).toEqual({
      measuredDateRange: "2026-02-01..2026-03-01",
      attributionDateRange: "2026-01-15..2026-03-01",
    });

    // Holdings, All Time: lifetime book-cost gain includes pre-snapshot appreciation -> keep "All Time".
    expect(
      performanceDateRanges({
        result: sampleResult({
          period: { startDate: "2026-01-15", endDate: "2026-03-01" },
          isHoldingsMode: true,
          summary: {
            amount: 120,
            basis: "bookBasis",
            quality: "ok",
            amountStatus: "complete",
            basisStatus: "complete",
            reasons: [],
          },
        }),
        isSymbol: false,
        requestedStartDate: undefined,
        formatCalendarDateRange,
      }),
    ).toEqual({
      measuredDateRange: null,
      attributionDateRange: null,
    });

    // Holdings, bounded range: window gain is measured from first snapshot in window -> show period.
    expect(
      performanceDateRanges({
        result: sampleResult({
          period: { startDate: "2026-01-15", endDate: "2026-03-01" },
          isHoldingsMode: true,
          summary: {
            amount: 20,
            basis: "bookBasis",
            quality: "ok",
            amountStatus: "complete",
            basisStatus: "complete",
            reasons: [],
          },
        }),
        isSymbol: false,
        requestedStartDate: "2026-01-01",
        formatCalendarDateRange,
      }),
    ).toEqual({
      measuredDateRange: "2026-01-15..2026-03-01",
      attributionDateRange: "2026-01-15..2026-03-01",
    });

    // Mixed, All Time: holdings component uses lifetime book cost -> keep "All Time".
    expect(
      performanceDateRanges({
        result: sampleResult({
          period: { startDate: "2026-01-15", endDate: "2026-03-01" },
          isMixedTrackingMode: true,
          summary: {
            amount: 120,
            basis: "mixed",
            quality: "ok",
            amountStatus: "complete",
            basisStatus: "complete",
            reasons: [],
          },
        }),
        isSymbol: false,
        requestedStartDate: undefined,
        formatCalendarDateRange,
      }),
    ).toEqual({
      measuredDateRange: null,
      attributionDateRange: null,
    });

    // Mixed, bounded range: window gain covers result.period.
    expect(
      performanceDateRanges({
        result: sampleResult({
          period: { startDate: "2026-01-15", endDate: "2026-03-01" },
          isMixedTrackingMode: true,
          summary: {
            amount: 20,
            basis: "mixed",
            quality: "ok",
            amountStatus: "complete",
            basisStatus: "complete",
            reasons: [],
          },
        }),
        isSymbol: false,
        requestedStartDate: "2026-01-01",
        formatCalendarDateRange,
      }),
    ).toEqual({
      measuredDateRange: "2026-01-15..2026-03-01",
      attributionDateRange: "2026-01-15..2026-03-01",
    });

    // Symbols never override either label.
    expect(
      performanceDateRanges({
        result: sampleResult({ period: { startDate: "2026-01-15", endDate: "2026-03-01" } }),
        isSymbol: true,
        requestedStartDate: "2026-01-01",
        formatCalendarDateRange,
      }),
    ).toEqual({
      measuredDateRange: null,
      attributionDateRange: null,
    });
  });
});
