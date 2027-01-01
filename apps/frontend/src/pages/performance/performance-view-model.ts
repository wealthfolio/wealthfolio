import {
  ANNUALIZED_RETURN_INFO_KEY as annualizedReturnInfo,
  MAX_DRAWDOWN_INFO_KEY as maxDrawdownInfo,
  MONEY_WEIGHTED_RETURN_INFO_KEY,
  PRICE_RETURN_INFO_KEY,
  RETURN_ON_COST_INFO_KEY,
  TIME_WEIGHTED_RETURN_INFO_KEY,
  VOLATILITY_INFO_KEY as volatilityInfo,
} from "@/components/metric-display";
import { returnReasonText } from "@/components/return-percent";
import { PORTFOLIO_SCOPE_ID } from "@/lib/constants";
import {
  performancePeriodPnl,
  performanceViewAnnualized,
  performanceViewReason,
  performanceViewReturn,
  presentedReturn,
  shouldDisplayAnnualizedPerformanceReturn,
  type ChosenReturnView,
} from "@/lib/performance";
import type { PerformanceResult, PerformanceReturnViewKey } from "@/lib/types";
import type { FormattingApi } from "@wealthfolio/ui";
import type { TFunction } from "i18next";
import type { PerformanceMetric } from "./performance-chart-series";

export interface StripHelpItem {
  label: string;
  infoText: string;
  warningText?: string[];
}

export type ChartExclusionKind = "missingData" | "dateOverlap" | "noCurve";

export interface ChartExclusion {
  kind: ChartExclusionKind;
  message: string;
}

export interface TrackingModeBadge {
  label: string;
  variant: "outline" | "warning";
}

export interface SelectedPerformanceItemData {
  id: string;
  name: string;
  result: PerformanceResult;
  label: string;
  shortLabel: string;
  infoText: string;
  selectedMetricValue: number | null;
  selectedMetricReason: string | undefined;
  warningTerms: string[];
  annualizedReturn: number | null;
  annualizedReturnLabel: string;
  annualizedReturnShortLabel: string;
  secondaryReturn: number | null;
  secondaryReturnLabel: string;
  secondaryReturnShortLabel: string;
  secondaryReturnInfoText: string;
  secondaryReturnWarnings: string[];
  showSecondaryReturn: boolean;
  volatility: number | null;
  maxDrawdown: number | null;
  periodPnl: number | null;
  helpItems: StripHelpItem[];
  trackingModeBadge: TrackingModeBadge | null;
  returnWarnings: string[];
  volatilityWarnings: string[];
  warnings: string[];
  notApplicableReasons: string[];
}

/** Only the reserved all-portfolio item is synthetic; real account/portfolio names stay raw. */
export function performanceItemLabel(item: { id: string; name: string }, t: TFunction): string {
  return item.id === PORTFOLIO_SCOPE_ID ? t("performance:all_portfolio") : item.name;
}

export function trackingModeBadge(
  result: PerformanceResult,
  t: TFunction,
): TrackingModeBadge | null {
  if (result.isMixedTrackingMode) {
    return { label: t("performance:tracking_mode.mixed"), variant: "warning" };
  }
  if (result.isHoldingsMode) {
    return {
      label: t("performance:tracking_mode.holdings"),
      variant: "outline",
    };
  }
  return null;
}

export function chartExclusion(
  result: PerformanceResult | undefined,
  metric: PerformanceMetric | PerformanceReturnViewKey,
  t: TFunction,
): ChartExclusion {
  if (!result) {
    return {
      kind: "missingData",
      message: t("performance:exclusion.no_data"),
    };
  }
  // A return the engine reports as unavailable has no line worth drawing; the
  // engine says why (e.g. no time-weighted return over a holdings account's
  // full history).
  if (
    (metric === "twr" || metric === "moneyWeighted" || metric === "returnOnCost") &&
    (performanceViewReturn(result, metric) == null ||
      (result.returns[metric].series ?? []).length < 2)
  ) {
    return {
      kind: "missingData",
      message: performanceViewReason(result, metric) ?? t("performance:exclusion.no_data"),
    };
  }

  return {
    kind: "dateOverlap",
    message: t("performance:exclusion.no_overlap"),
  };
}

/** Why an account has no line of values, from how many it has in the period. */
export function valuationExclusion(valueCount: number, t: TFunction): ChartExclusion {
  if (valueCount === 0) {
    return { kind: "missingData", message: t("performance:exclusion.no_valuations") };
  }
  // A line needs two points.
  if (valueCount === 1) {
    return { kind: "noCurve", message: t("performance:exclusion.few_valuations") };
  }
  return { kind: "dateOverlap", message: t("performance:exclusion.no_overlap") };
}

export function valuationNoticeMessage(kinds: ChartExclusionKind[], t: TFunction): string {
  if (kinds.includes("missingData")) return t("performance:exclusion.no_valuations");
  if (kinds.every((kind) => kind === "noCurve")) return t("performance:exclusion.few_valuations");
  return t("performance:comparison_notice.not_enough_overlap");
}

export function comparisonNoticeMessage(kinds: ChartExclusionKind[], t: TFunction): string {
  if (kinds.includes("missingData")) {
    return t("performance:comparison_notice.missing_return");
  }
  if (kinds.every((kind) => kind === "noCurve")) {
    return t("performance:empty.no_curve");
  }
  return t("performance:comparison_notice.not_enough_overlap");
}

export function metricPresentation(
  metric: PerformanceMetric | PerformanceReturnViewKey,
  t: TFunction,
): {
  label: string;
  shortLabel: string;
  infoText: string;
} {
  switch (metric) {
    case "twr":
      return {
        label: t("performance:metric.time_weighted_return"),
        shortLabel: t("performance:metric.time_weighted_short"),
        infoText: t(TIME_WEIGHTED_RETURN_INFO_KEY),
      };
    case "moneyWeighted":
      return {
        label: t("performance:metric.money_weighted_return"),
        shortLabel: t("performance:metric.money_weighted_short"),
        infoText: t(MONEY_WEIGHTED_RETURN_INFO_KEY),
      };
    case "returnOnCost":
      return {
        label: t("performance:metric.return_on_cost"),
        shortLabel: t("performance:metric.return_on_cost_short"),
        infoText: t(RETURN_ON_COST_INFO_KEY),
      };
    case "volatility":
      return {
        label: t("performance:metric.volatility"),
        shortLabel: t("performance:metric.volatility"),
        infoText: t(volatilityInfo),
      };
    case "drawdown":
      return {
        label: t("performance:metric.max_drawdown"),
        shortLabel: t("performance:metric.max_drawdown_short"),
        infoText: t(maxDrawdownInfo),
      };
  }
}

/**
 * A benchmark's views: its time-weighted view is the price return, and its
 * money-weighted view replays the selected scope's deposits into it. When
 * comparing multiple accounts, `replayScopeName` names which account's
 * deposits are being replayed.
 */
export function benchmarkPresentation(
  view: PerformanceReturnViewKey,
  t: TFunction,
  replayScopeName?: string,
): { label: string; shortLabel: string; infoText: string } {
  if (view === "moneyWeighted") {
    return {
      label: replayScopeName
        ? t("performance:metric.benchmark_money_weighted_for", { name: replayScopeName })
        : t("performance:metric.benchmark_money_weighted"),
      shortLabel: replayScopeName
        ? t("performance:metric.benchmark_money_weighted_short_for", { name: replayScopeName })
        : t("performance:metric.benchmark_money_weighted_short"),
      infoText: t("performance:metric_info.benchmark_money_weighted"),
    };
  }
  return {
    label: t("performance:metric.price_return"),
    shortLabel: t("performance:metric.price_return_short"),
    infoText: t(PRICE_RETURN_INFO_KEY),
  };
}

export function riskValue(
  result: PerformanceResult,
  metric: "volatility" | "drawdown",
): number | null {
  const value = metric === "volatility" ? result.risk.volatility : result.risk.maxDrawdown;
  return value == null ? null : Number(value);
}

/** The other method's figure for the panel: its yearly rate from one year, else the period. */
export function otherMethodFigure(
  result: PerformanceResult,
  view: ChosenReturnView,
  t: TFunction,
): { value: number | null; label: string; shortLabel: string } {
  const annualized = shouldDisplayAnnualizedPerformanceReturn(result)
    ? performanceViewAnnualized(result, view)
    : null;
  const isMoneyWeighted = view === "moneyWeighted";
  if (annualized != null) {
    return {
      value: annualized,
      label: t(
        isMoneyWeighted ? "performance:metric.annualized_mwr" : "performance:metric.annualized_twr",
      ),
      shortLabel: t(
        isMoneyWeighted ? "performance:metric.ann_mwr_short" : "performance:metric.ann_twr_short",
      ),
    };
  }
  return {
    value: performanceViewReturn(result, view),
    label: t(
      isMoneyWeighted
        ? "performance:metric.money_weighted_return"
        : "performance:metric.time_weighted_return",
    ),
    shortLabel: t(
      isMoneyWeighted ? "performance:metric.mwr_short" : "performance:metric.twr_short",
    ),
  };
}

export function firstNotApplicableReason(result: PerformanceResult): string | undefined {
  return result.dataQuality.notApplicableReasons?.[0];
}

export function isMoneyWeightedMessage(message: string): boolean {
  return /\bIRR\b|\bMWR\b|money-weighted|XIRR/i.test(message);
}

const UUID_RE = /[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}/gi;
const DECIMAL_RE = /\d+\.\d+/g;

/** Replace raw account UUIDs embedded in data-quality warnings with human-readable account names. */
function humanizeAccountIds(text: string, namesById: Map<string, string>): string {
  return text.replace(UUID_RE, (id) => namesById.get(id.toLowerCase()) ?? id);
}

/** Trim long raw decimals (e.g. "95.50000000") in warnings to readable amounts. */
function formatWarningNumbers(
  text: string,
  formatting: Pick<FormattingApi, "formatDecimal">,
): string {
  return text.replace(DECIMAL_RE, (value) =>
    formatting.formatDecimal(Number(value), {
      minimumFractionDigits: 2,
      maximumFractionDigits: 2,
    }),
  );
}

/** Make a data-quality warning user-facing: real account names + tidy numbers. */
export function presentWarning(
  text: string,
  namesById: Map<string, string>,
  formatting: Pick<FormattingApi, "formatDecimal">,
): string {
  return formatWarningNumbers(humanizeAccountIds(text, namesById), formatting);
}

export function presentMoneyWeightedWarning(
  text: string,
  namesById: Map<string, string>,
  t: TFunction,
  formatting: Pick<FormattingApi, "formatDecimal">,
): string {
  // The engine's reason for a holdings account (`HoldingsMoneyWeightedNotApplicable`),
  // translated when it arrives without its code.
  if (
    text ===
    "Money-weighted return unavailable for a holdings account because its deposits and withdrawals are not recorded."
  ) {
    return t("performance:exclusion.holdings_not_mwr");
  }
  return presentWarning(text, namesById, formatting)
    .replace(/\bXIRR\b/gi, t("performance:metric.annualized_mwr"))
    .replace(/\bIRR\b/g, "MWR");
}

export interface PerformanceDateRanges {
  /** Override for the card heading when the funded return starts inside the requested range. */
  measuredDateRange: string | null;
  /** Override for the attribution sheet when the attributed gain covers a specific dated period. */
  attributionDateRange: string | null;
}

/**
 * Resolves the date labels for the Performance card heading and the Gain / loss
 * attribution sheet across every tracking mode and range:
 *
 * - `measuredDateRange` follows the funded return (`amounts.startDate ?? period.startDate`)
 *   and overrides the requested range only when the return starts later than the request
 *   (or later than `period.startDate` on All Time when income preceded the first deposit).
 * - `attributionDateRange` follows `result.period`, which covers `summary.amount` and
 *   `result.attribution`, EXCEPT for All Time holdings and mixed scopes where the gain
 *   uses lifetime book cost (`total_value - book_cost`) and includes appreciation prior to
 *   the first snapshot — those keep the "All Time" fallback label.
 */
export function performanceDateRanges({
  result,
  isSymbol,
  requestedStartDate,
  benchmarkStartDate,
  formatCalendarDateRange,
}: {
  result: PerformanceResult | null | undefined;
  isSymbol: boolean;
  requestedStartDate: string | undefined;
  /** Where benchmarks were requested from: a highlighted account's start can be later. */
  benchmarkStartDate?: string;
  formatCalendarDateRange: (start: string, end: string) => string;
}): PerformanceDateRanges {
  const period = result?.period;
  if (!result || !period?.endDate) {
    return { measuredDateRange: null, attributionDateRange: null };
  }
  if (isSymbol) {
    // A benchmark that follows an account starting inside the range covers
    // only the account's days.
    const startsInsideRange = Boolean(
      requestedStartDate && benchmarkStartDate && benchmarkStartDate > requestedStartDate,
    );
    return {
      measuredDateRange:
        startsInsideRange && benchmarkStartDate
          ? formatCalendarDateRange(benchmarkStartDate, period.endDate)
          : null,
      attributionDateRange: null,
    };
  }

  const amountsStart = result.amounts?.startDate;
  const measuredStart = amountsStart ?? period.startDate;
  const opensInsideRange = Boolean(
    measuredStart &&
    (requestedStartDate
      ? measuredStart > requestedStartDate
      : amountsStart && period.startDate && amountsStart > period.startDate),
  );
  const measuredDateRange =
    opensInsideRange && measuredStart
      ? formatCalendarDateRange(measuredStart, period.endDate)
      : null;

  const usesLifetimeBookCost =
    !requestedStartDate &&
    Boolean(
      result.isHoldingsMode ||
      result.isMixedTrackingMode ||
      result.summary?.basis === "bookBasis" ||
      result.summary?.basis === "mixed",
    );
  const attributionDateRange =
    !usesLifetimeBookCost && period.startDate
      ? formatCalendarDateRange(period.startDate, period.endDate)
      : null;

  return { measuredDateRange, attributionDateRange };
}

/**
 * Builds the selected item's return tiles, labels, warnings, and help items
 * for the Performance page panel.
 */
export function buildSelectedItemData({
  id,
  name,
  result,
  isSymbol,
  returnView,
  hasBenchmarkReplayScope,
  replayScopeName,
  accountNamesById,
  numberFormatting,
  t,
}: {
  id: string;
  name: string;
  result: PerformanceResult;
  isSymbol: boolean;
  returnView: ChosenReturnView;
  /** True when the benchmark was queried against an account/portfolio scope. */
  hasBenchmarkReplayScope: boolean;
  /** Named scope shown on benchmark labels when comparing multiple accounts. */
  replayScopeName?: string;
  accountNamesById: Map<string, string>;
  numberFormatting: Pick<FormattingApi, "formatDecimal">;
  t: TFunction;
}): SelectedPerformanceItemData {
  // The chosen method, or a labelled stand-in when this scope cannot support
  // it (return on cost, then the other method).
  const presented = presentedReturn(result, returnView);
  const shownView = presented?.view ?? returnView;
  const benchmarkReplayed =
    isSymbol &&
    hasBenchmarkReplayScope &&
    (performanceViewReturn(result, "twr") != null ||
      performanceViewReturn(result, "moneyWeighted") != null);
  const selectedMetricPresentation = isSymbol
    ? benchmarkPresentation(benchmarkReplayed ? shownView : "twr", t, replayScopeName)
    : metricPresentation(shownView, t);
  const selectedMetricValue = presented?.value ?? null;
  const rawWarnings = result.dataQuality.warnings ?? [];
  const rawMoneyWeightedWarnings = rawWarnings.filter(isMoneyWeightedMessage);
  const visibleWarnings = rawWarnings
    .filter((warning) => !isMoneyWeightedMessage(warning))
    .map((warning) => presentWarning(warning, accountNamesById, numberFormatting));
  const moneyWeightedWarnings = rawMoneyWeightedWarnings.map((warning) =>
    presentMoneyWeightedWarning(warning, accountNamesById, t, numberFormatting),
  );
  const chosenReason =
    returnReasonText(result, returnView, t) ??
    presented?.chosenUnavailableReason ??
    performanceViewReason(result, returnView);
  const rawReason =
    selectedMetricValue == null
      ? (chosenReason ?? firstNotApplicableReason(result))
      : presented?.isFallback
        ? (chosenReason ?? undefined)
        : undefined;
  // A symbol without a scope has no cash flows, so both methods equal its
  // price return. When replaying a scope, the second tile shows the other view
  // (or the unavailable replay with its reason when price return stands in).
  const otherView: ChosenReturnView =
    shownView === returnView ? (returnView === "twr" ? "moneyWeighted" : "twr") : returnView;
  const otherBenchmarkPresentation = isSymbol
    ? benchmarkPresentation(otherView, t, replayScopeName)
    : null;
  const otherFigure = otherBenchmarkPresentation
    ? {
        value: performanceViewReturn(result, otherView),
        ...otherBenchmarkPresentation,
      }
    : otherMethodFigure(result, otherView, t);
  const otherReason =
    otherFigure.value == null
      ? (returnReasonText(result, otherView, t) ?? performanceViewReason(result, otherView))
      : null;
  const otherWarnings = [
    ...(otherView === "moneyWeighted" ? moneyWeightedWarnings : []),
    ...(otherReason
      ? [presentMoneyWeightedWarning(otherReason, accountNamesById, t, numberFormatting)]
      : []),
  ];
  const showSecondaryReturn = shownView !== otherView && (!isSymbol || benchmarkReplayed);
  // The yearly rate is of the shown method; name it, as the other method's tile is.
  // A benchmark's time-weighted view is its price return, which keeps the plain name;
  // so does one not replayed with the scope's money, as its tile title does.
  const annualizedMethod =
    shownView === "moneyWeighted" && (!isSymbol || benchmarkReplayed)
      ? "mwr"
      : shownView === "twr" && !isSymbol
        ? "twr"
        : null;
  const annualizedReturnLabel =
    annualizedMethod === "mwr"
      ? t("performance:metric.annualized_mwr")
      : annualizedMethod === "twr"
        ? t("performance:metric.annualized_twr")
        : t("performance:metric.annualized_return");
  const annualizedReturnShortLabel =
    annualizedMethod === "mwr"
      ? t("performance:metric.ann_mwr_short")
      : annualizedMethod === "twr"
        ? t("performance:metric.ann_twr_short")
        : t("performance:metric.annualized_short");
  const secondaryReturnInfoText = otherBenchmarkPresentation
    ? otherBenchmarkPresentation.infoText
    : metricPresentation(otherView, t).infoText;
  const primaryWarnings = [
    ...visibleWarnings,
    ...(shownView === "moneyWeighted" ? moneyWeightedWarnings : []),
  ];
  const periodPnl = isSymbol ? null : performancePeriodPnl(result);
  const helpItems: StripHelpItem[] = [
    {
      label: selectedMetricPresentation.label,
      infoText: selectedMetricPresentation.infoText,
      warningText: primaryWarnings,
    },
    ...(showSecondaryReturn
      ? [
          {
            label: otherFigure.label,
            infoText: secondaryReturnInfoText,
            warningText: otherWarnings,
          },
        ]
      : []),
    {
      label: annualizedReturnLabel,
      infoText: t(annualizedReturnInfo),
    },
    {
      label: t("performance:metric.volatility"),
      infoText: t(volatilityInfo),
    },
    {
      label: t("performance:metric.max_drawdown"),
      infoText: t(maxDrawdownInfo),
    },
    ...(periodPnl != null
      ? [
          {
            label: t("performance:metric.gain_loss"),
            infoText: t("performance:metric.gain_loss_info"),
          },
        ]
      : []),
  ];
  return {
    id,
    name,
    result,
    selectedMetricValue,
    selectedMetricReason: rawReason
      ? presentWarning(rawReason, accountNamesById, numberFormatting)
      : undefined,
    warningTerms: Array.from(accountNamesById.values()),
    // Annualizing a few months extrapolates them into a misleading yearly rate.
    // A replayed benchmark's money-weighted view already applies the one-year
    // minimum to the replay's calendar dates, which can reach 365 days when
    // the last trading quote in `result.period` falls on the Friday before.
    annualizedReturn:
      (benchmarkReplayed && shownView === "moneyWeighted") ||
      shouldDisplayAnnualizedPerformanceReturn(result)
        ? (presented?.annualized ?? null)
        : null,
    annualizedReturnLabel,
    annualizedReturnShortLabel,
    secondaryReturn: otherFigure.value,
    secondaryReturnLabel: otherFigure.label,
    secondaryReturnShortLabel: otherFigure.shortLabel,
    secondaryReturnInfoText,
    secondaryReturnWarnings: otherWarnings,
    showSecondaryReturn,
    volatility: riskValue(result, "volatility"),
    maxDrawdown: riskValue(result, "drawdown"),
    periodPnl,
    helpItems,
    ...selectedMetricPresentation,
    trackingModeBadge: trackingModeBadge(result, t),
    returnWarnings: primaryWarnings,
    volatilityWarnings: [],
    warnings: visibleWarnings,
    notApplicableReasons: result.dataQuality.notApplicableReasons ?? [],
  };
}
