import { performanceViewAnnualized, performanceViewSeries } from "@/lib/performance";
import { useSettingsContext } from "@/lib/settings-provider";
import type { PerformanceResult, ReturnData, RiskRatioNote, Settings } from "@/lib/types";
import { cn, parseLocalDate } from "@/lib/utils";
import {
  Button,
  GainPercent,
  Icons,
  Popover,
  PopoverContent,
  PopoverTrigger,
  Sheet,
  SheetClose,
  SheetContent,
  SheetDescription,
  SheetHeader,
  SheetTitle,
  useDateFormatting,
  useNumberFormatting,
} from "@wealthfolio/ui";
import { differenceInCalendarDays } from "date-fns";
import type { ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { RiskFreeRateRow, useRiskFreeAssetName } from "./risk-free-rate-row";

function numberOrNull(value: number | string | null | undefined): number | null {
  return value == null ? null : Number(value);
}

const RATIO_NOTE_KEYS = {
  UNDER_A_YEAR: "performance:risk.unavailable.under_a_year",
  INCOMPLETE_HISTORY: "performance:risk.unavailable.incomplete_history",
  NO_DRAWDOWN: "performance:risk.unavailable.no_drawdown",
  NO_VOLATILITY: "performance:risk.unavailable.no_volatility",
  NO_LOSSES: "performance:risk.unavailable.no_losses",
  TOTAL_LOSS: "performance:risk.unavailable.total_loss",
  OTHER_CURRENCY: "performance:risk.unavailable.other_currency",
  RISK_FREE_PRICES_MISSING: "performance:risk.unavailable.risk_free_prices_missing",
  NONE_BELOW_RISK_FREE: "performance:risk.unavailable.none_below_risk_free",
} as const satisfies Record<RiskRatioNote, string>;

/** The translation key for why the engine left a ratio out, if it said. */
export function ratioNoteKey(
  note: RiskRatioNote | null | undefined,
  result: PerformanceResult | null | undefined,
) {
  // The return the ratios divide doesn't exist here, after a year of history either.
  if (note && result?.returns.twr.unavailableReasonCode === "HOLDINGS_TWR_NOT_APPLICABLE") {
    return "performance:return_view.reason.holdings_full_history";
  }
  if (note === "NO_VOLATILITY" && result?.risk.riskFreeAsset) {
    return "performance:risk.unavailable.no_excess_volatility";
  }
  return note ? RATIO_NOTE_KEYS[note] : undefined;
}

/** The yearly risk-free rate a line's Sharpe and Sortino measure against, when one is set. */
export function riskFreeRateOf(result: PerformanceResult | null | undefined): number | null {
  return numberOrNull(result?.risk.riskFreeRate);
}

/**
 * Whether two lines' ratios were measured against the same rate. A line still
 * showing a result read before the rate changed is not compared with the rest.
 */
export function sameRiskFreeRate(
  a: PerformanceResult | null | undefined,
  b: PerformanceResult | null | undefined,
): boolean {
  const assetA = a?.risk.riskFreeAsset?.id;
  const assetB = b?.risk.riskFreeAsset?.id;
  if (assetA || assetB) return assetA === assetB;
  return riskFreeRateOf(a) === riskFreeRateOf(b);
}

/** Whether a result's risk was measured: a line without risk figures says nothing about the rate. */
function riskMeasured(result: PerformanceResult | null | undefined): boolean {
  const risk = result?.risk;
  return (
    risk != null &&
    (risk.periodCount != null ||
      risk.riskFreeRate != null ||
      risk.riskFreeAsset != null ||
      risk.sharpeRatio != null ||
      risk.sortinoRatio != null)
  );
}

/**
 * Whether a line's Sharpe and Sortino were measured against another rate than
 * the one saved: read before a change of rate, until they are read again. None
 * and a fixed 0% differ, as a benchmark in another currency has ratios only
 * without a rate.
 */
function measuredAgainstAnotherRate(
  result: PerformanceResult | null | undefined,
  settings: Settings | null,
): boolean {
  if (!riskMeasured(result)) return false;
  const asset = result?.risk.riskFreeAsset?.id;
  if (asset || settings?.riskFreeAssetId) return asset !== settings?.riskFreeAssetId;
  const saved = settings?.riskFreeRatePercent;
  const measured = riskFreeRateOf(result);
  if (measured == null || !saved) return measured != null || !!saved;
  return Math.abs(measured - Number(saved) / 100) > 1e-9;
}

/**
 * The result whose rate the Sharpe and Sortino comparisons follow: the line
 * being read when its risk was measured, otherwise the first line with a
 * Sharpe ratio, then with a Sortino ratio, then with any measured risk.
 */
export function ratioReference(
  lines: readonly { result?: PerformanceResult | null; isActive: boolean }[],
): PerformanceResult | null {
  const active = lines.find((line) => line.isActive)?.result ?? null;
  if (riskMeasured(active)) return active;
  const results = lines.flatMap((line) => (line.result ? [line.result] : []));
  return (
    results.find((result) => result.risk.sharpeRatio != null) ??
    results.find((result) => result.risk.sortinoRatio != null) ??
    results.find(riskMeasured) ??
    active
  );
}

/**
 * What Sharpe and Sortino measure, in words: against 0%, or against the rate
 * set. The rate is the reference's when its risk was measured; when no line's
 * was, it is the one saved in settings, which the next measurement will use.
 */
export function useRatioTexts(reference: PerformanceResult | null | undefined) {
  const { t } = useTranslation();
  const { formatPercent } = useNumberFormatting();
  const { settings } = useSettingsContext();
  const saved = settings?.riskFreeRatePercent;
  const measured = riskMeasured(reference);
  const rate = measured ? riskFreeRateOf(reference) : saved ? Number(saved) / 100 : null;
  const asset = reference?.risk.riskFreeAsset;
  const assetId = measured ? asset?.id : settings?.riskFreeAssetId;
  const name = useRiskFreeAssetName(assetId, asset?.name);
  if (assetId) {
    const source =
      !asset || rate == null
        ? name
        : t("performance:risk.rate.security_summary", { name, rate: formatPercent(rate) });
    return {
      sharpeDescription: t("performance:risk.sharpe_desc_security"),
      sharpeInfo: t("performance:metric_info.sharpe_security", { source }),
      sortinoDescription: t("performance:risk.sortino_desc_rate"),
      sortinoInfo: t("performance:metric_info.sortino_security", { source }),
      mapHint: t("performance:risk.map_hint_security"),
    };
  }
  if (rate == null) {
    return {
      sharpeDescription: t("performance:risk.sharpe_desc"),
      sharpeInfo: t("performance:metric_info.sharpe"),
      sortinoDescription: t("performance:risk.sortino_desc"),
      sortinoInfo: t("performance:metric_info.sortino"),
      mapHint: t("performance:risk.map_hint"),
    };
  }
  const shown = formatPercent(rate);
  return {
    sharpeDescription: t("performance:risk.sharpe_desc_rate"),
    sharpeInfo: t("performance:metric_info.sharpe_rate", { rate: shown }),
    sortinoDescription: t("performance:risk.sortino_desc_rate"),
    sortinoInfo: t("performance:metric_info.sortino_rate"),
    mapHint: t("performance:risk.map_hint_rate"),
  };
}

/** An info button that says what a ratio measures, on hover or tap. */
export function RatioInfo({ label, children }: { label: string; children: ReactNode }) {
  const { t } = useTranslation();
  return (
    <Popover>
      <PopoverTrigger
        openOnHover
        delay={100}
        render={
          <Button
            variant="ghost"
            size="icon-xs"
            // Stays 16px on touch; the variant's ::after, grown to 46px here, is the tap area.
            className="text-muted-foreground hover:text-foreground size-4 shrink-0 rounded-full p-0 max-lg:size-4 max-lg:after:-inset-[0.9375rem] pointer-coarse:size-4 pointer-coarse:after:-inset-[0.9375rem]"
          />
        }
      >
        <Icons.Info className="h-3 w-3" />
        <span className="sr-only">{t("common:component.more_info_about", { label })}</span>
      </PopoverTrigger>
      <PopoverContent
        side="top"
        className="w-64 space-y-2 text-start text-xs leading-relaxed font-normal"
      >
        {children}
      </PopoverContent>
    </Popover>
  );
}

/** A risk ratio to two decimals, or N/A when the engine has none. */
export function RiskRatioValue({
  value,
  className,
}: {
  value: number | string | null | undefined;
  className?: string;
}) {
  const { formatDecimal } = useNumberFormatting();
  const { t } = useTranslation();
  const ratio = numberOrNull(value);
  if (ratio == null) {
    return (
      <span className={cn(className, "text-muted-foreground/50 font-normal")}>
        {t("performance:not_available")}
      </span>
    );
  }
  return (
    <span className={cn("text-foreground tabular-nums", className)}>
      {formatDecimal(ratio, { minimumFractionDigits: 2, maximumFractionDigits: 2 })}
    </span>
  );
}

const SECTION_LABEL_CLASS = "text-muted-foreground text-xs font-medium tracking-wide uppercase";
const DOT_CLASS = "size-2.5 shrink-0 rounded-full border-2";
const PEAK_DOT_CLASS = "border-foreground/60 bg-background";
const LOW_DOT_CLASS = "border-background bg-loss ring-loss/30 ring-2";
const RECOVERY_DOT_CLASS = "border-background bg-gain ring-gain/30 ring-2";

/** The return curve with its worst drop marked: the fall, and the stretch spent under the peak. */
function DropChart({
  series,
  peakDate,
  troughDate,
  recoveryDate,
}: {
  series: ReturnData[];
  peakDate: string;
  troughDate: string;
  recoveryDate?: string | null;
}) {
  const peak = series.findIndex((point) => point.date === peakDate);
  const trough = series.findIndex((point) => point.date === troughDate);
  if (peak < 0 || trough <= peak) return null;
  const recovery = recoveryDate ? series.findIndex((point) => point.date === recoveryDate) : -1;
  // Without a recovery the line is still under its peak on the last day.
  const underPeakEnd = recovery > trough ? recovery : series.length - 1;

  const values = series.map((point) => Number(point.value));
  const min = Math.min(...values);
  const span = Math.max(...values) - min || 1;
  const x = (index: number) => (index / (series.length - 1)) * 100;
  const y = (index: number) => 100 - ((values[index] - min) / span) * 100;
  const line = (from: number, to: number) =>
    values
      .slice(from, to + 1)
      .map((_, offset) => `${offset === 0 ? "M" : "L"}${x(from + offset)} ${y(from + offset)}`)
      .join(" ");
  const dot = (index: number, className: string) => (
    <span
      className={cn("absolute -translate-x-1/2 -translate-y-1/2", DOT_CLASS, className)}
      style={{ left: `${x(index)}%`, top: `${y(index)}%` }}
    />
  );

  return (
    <div className="relative h-28" aria-hidden="true">
      <div className="absolute inset-x-1.5 inset-y-2">
        <svg
          viewBox="0 0 100 100"
          preserveAspectRatio="none"
          className="absolute inset-0 h-full w-full overflow-visible"
          fill="none"
        >
          <rect
            x={x(peak)}
            width={x(underPeakEnd) - x(peak)}
            y={-8}
            height={116}
            className="fill-loss/5"
          />
          <rect
            x={x(peak)}
            width={x(trough) - x(peak)}
            y={-8}
            height={116}
            className="fill-loss/10"
          />
          <path
            d={`${line(0, series.length - 1)} L100 108 L0 108 Z`}
            className="fill-foreground/[0.03]"
          />
          <line
            x1={x(peak)}
            x2={x(underPeakEnd)}
            y1={y(peak)}
            y2={y(peak)}
            vectorEffect="non-scaling-stroke"
            strokeDasharray="3 3"
            className="stroke-foreground/30"
          />
          <path
            d={line(0, series.length - 1)}
            vectorEffect="non-scaling-stroke"
            strokeWidth={1.25}
            strokeLinejoin="round"
            className="stroke-muted-foreground/60"
          />
          <path
            d={line(peak, trough)}
            vectorEffect="non-scaling-stroke"
            strokeWidth={2}
            strokeLinejoin="round"
            strokeLinecap="round"
            className="stroke-loss"
          />
        </svg>
        {dot(peak, PEAK_DOT_CLASS)}
        {dot(trough, LOW_DOT_CLASS)}
        {recovery > trough && dot(recovery, RECOVERY_DOT_CLASS)}
      </div>
    </div>
  );
}

function daysBetween(from: string, to: string): number {
  return differenceInCalendarDays(parseLocalDate(to), parseLocalDate(from));
}

/** Peak, low and recovery in order, with the days each leg took. */
function DropTimeline({
  peakDate,
  troughDate,
  recoveryDate,
}: {
  peakDate: string;
  troughDate: string;
  recoveryDate?: string | null;
}) {
  const { t } = useTranslation();
  const { formatCalendarDate } = useDateFormatting();
  const days = (from: string, to: string) => (
    <span className="text-muted-foreground text-xs whitespace-nowrap tabular-nums">
      {t("performance:risk.days", { count: daysBetween(from, to) })}
    </span>
  );
  const stop = (label: string, value: string, className?: string) => (
    <div className={cn("min-w-0", className)}>
      <dt className="text-muted-foreground text-xs">{label}</dt>
      <dd className="mt-0.5 text-sm font-medium">{value}</dd>
    </div>
  );

  return (
    <div>
      {/* overflow-visible!: the end dots' rings sit past the row's edges. */}
      <div className="flex items-center gap-2 overflow-visible!">
        <span className={cn(DOT_CLASS, PEAK_DOT_CLASS)} />
        <span className="bg-loss/40 h-px min-w-3 flex-1" />
        {days(peakDate, troughDate)}
        <span className="bg-loss/40 h-px min-w-3 flex-1" />
        <span className={cn(DOT_CLASS, LOW_DOT_CLASS)} />
        {recoveryDate ? (
          <>
            <span className="bg-gain/40 h-px min-w-3 flex-1" />
            {days(troughDate, recoveryDate)}
            <span className="bg-gain/40 h-px min-w-3 flex-1" />
            <span className={cn(DOT_CLASS, RECOVERY_DOT_CLASS)} />
          </>
        ) : (
          <>
            <span className="border-foreground/25 h-px min-w-3 flex-1 border-t border-dashed" />
            <span className={cn(DOT_CLASS, "border-foreground/30 border-dashed")} />
          </>
        )}
      </div>
      <dl className="mt-2.5 grid grid-cols-3 gap-2">
        {stop(t("performance:risk.peak"), formatCalendarDate(peakDate))}
        {stop(t("performance:risk.low"), formatCalendarDate(troughDate), "text-center")}
        {stop(
          t("performance:risk.recovered"),
          recoveryDate ? formatCalendarDate(recoveryDate) : t("performance:risk.not_recovered"),
          "text-end",
        )}
      </dl>
    </div>
  );
}

/** A line on the chart, with the figures the sheet compares. */
export interface RiskLine {
  id: string;
  name: string;
  color?: string;
  result: PerformanceResult | null;
  isActive: boolean;
}

const LINE_DOT_FALLBACK_CLASS = "bg-muted-foreground/35";

/**
 * The dashed line through the active dot has Sharpe as its slope. With a
 * security proxy the axes already show excess return and excess volatility.
 */
function RiskReturnMap({
  lines,
  reference,
  hint,
  updating,
}: {
  lines: RiskLine[];
  reference: PerformanceResult | null;
  hint: string;
  /** Measured against another rate than the one shown: dimmed until read again. */
  updating: boolean;
}) {
  const { t } = useTranslation();
  const { formatPercent } = useNumberFormatting();
  const usesSecurity = !!reference?.risk.riskFreeAsset;
  const returnLabel = t(
    usesSecurity ? "performance:risk.excess_return" : "performance:metric.annualized_twr",
  );
  const volatilityLabel = t(
    usesSecurity ? "performance:risk.excess_volatility" : "performance:metric.volatility",
  );
  // Only lines with a Sharpe ratio: the engine withholds it when its return and
  // volatility cannot be paired, and a dot would pair them anyway. And only
  // lines measured against the same rate.
  const points = lines.flatMap((line) => {
    const annualized = performanceViewAnnualized(line.result, "twr");
    const proxyRate = riskFreeRateOf(line.result);
    const yearlyReturn = usesSecurity
      ? annualized == null || proxyRate == null
        ? null
        : annualized - proxyRate
      : annualized;
    const volatility = numberOrNull(
      usesSecurity ? line.result?.risk.sharpeVolatility : line.result?.risk.volatility,
    );
    const sharpe = numberOrNull(line.result?.risk.sharpeRatio);
    return yearlyReturn == null ||
      volatility == null ||
      sharpe == null ||
      !sameRiskFreeRate(line.result, reference)
      ? []
      : [{ line, yearlyReturn, volatility, sharpe }];
  });
  const active = points.find((point) => point.line.isActive);
  // One dot alone has nothing to be read against.
  if (!active || points.length < 2) return null;

  // Sharpe is the return above the rate over the volatility, so the line
  // through the active dot starts at the rate.
  const rate = usesSecurity ? 0 : (riskFreeRateOf(active.line.result) ?? 0);
  const xMax = Math.max(...points.map((point) => point.volatility)) * 1.12 || 1;
  const low = Math.min(0, rate, ...points.map((point) => point.yearlyReturn));
  const high = Math.max(0, rate, ...points.map((point) => point.yearlyReturn));
  const pad = (high - low || 1) * 0.14;
  const yMax = high + pad;
  const yMin = low < 0 ? low - pad : 0;
  const x = (volatility: number) => (volatility / xMax) * 100;
  const y = (yearlyReturn: number) => ((yMax - yearlyReturn) / (yMax - yMin)) * 100;
  // The line through the active dot, cut where it leaves the plot.
  const slope = active.sharpe;
  const atEdge = rate + slope * xMax;
  const slopeEnd =
    atEdge > yMax
      ? { volatility: (yMax - rate) / slope, yearlyReturn: yMax }
      : atEdge < yMin
        ? { volatility: (yMin - rate) / slope, yearlyReturn: yMin }
        : { volatility: xMax, yearlyReturn: atEdge };
  const describe = (point: (typeof points)[number]) =>
    `${point.line.name}: ${returnLabel} ${formatPercent(point.yearlyReturn, { full: true })}, ${volatilityLabel} ${formatPercent(point.volatility, { full: true })}`;

  return (
    <div>
      {/* A plot: it keeps its left-to-right axes in every language, like the charts. */}
      <div dir="ltr" aria-busy={updating || undefined} className={cn(updating && "opacity-50")}>
        {/* The axis captions sit outside the plot, clear of the dots. */}
        <div className="text-muted-foreground text-2xs">
          {usesSecurity ? returnLabel : t("performance:risk.more_return")}
        </div>
        <div className="relative mx-2 my-2 h-32">
          <svg
            viewBox="0 0 100 100"
            preserveAspectRatio="none"
            className="absolute inset-0 h-full w-full overflow-visible"
            fill="none"
          >
            <line
              x1={0}
              x2={0}
              y1={0}
              y2={100}
              vectorEffect="non-scaling-stroke"
              className="stroke-border"
            />
            <line
              x1={0}
              x2={100}
              y1={y(0)}
              y2={y(0)}
              vectorEffect="non-scaling-stroke"
              className="stroke-border"
            />
            <line
              x1={0}
              y1={y(rate)}
              x2={x(slopeEnd.volatility)}
              y2={y(slopeEnd.yearlyReturn)}
              vectorEffect="non-scaling-stroke"
              strokeDasharray="4 3"
              className="stroke-foreground/40"
              style={active.line.color ? { stroke: active.line.color } : undefined}
            />
          </svg>
          {points.map((point) => (
            // Opens on hover with a mouse, on a tap, and on Enter from the keyboard.
            <Popover key={point.line.id}>
              <PopoverTrigger
                openOnHover
                delay={80}
                render={
                  <button
                    type="button"
                    aria-label={describe(point)}
                    className={cn(
                      "border-background focus-visible:ring-ring absolute -translate-x-1/2 -translate-y-1/2 cursor-pointer rounded-full border-2 transition-transform outline-none after:absolute after:-inset-2 after:content-[''] hover:scale-125 focus-visible:ring-2 data-popup-open:scale-125",
                      point.line.isActive ? "z-10 size-4" : "size-3",
                      !point.line.color && LINE_DOT_FALLBACK_CLASS,
                    )}
                    style={{
                      left: `${x(point.volatility)}%`,
                      top: `${y(point.yearlyReturn)}%`,
                      backgroundColor: point.line.color,
                    }}
                  />
                }
              />
              <PopoverContent
                side="top"
                sideOffset={8}
                aria-label={point.line.name}
                className="w-auto min-w-44 px-3 py-2.5 text-xs"
              >
                <div className="mb-2 flex items-center gap-2">
                  <span
                    aria-hidden
                    className={cn(
                      "h-3 w-1 shrink-0 rounded-full",
                      !point.line.color && LINE_DOT_FALLBACK_CLASS,
                    )}
                    style={{ backgroundColor: point.line.color }}
                  />
                  <span dir="auto" className="max-w-44 truncate text-sm font-medium rtl:text-right">
                    {point.line.name}
                  </span>
                </div>
                <dl className="space-y-1.5">
                  <div className="flex items-center justify-between gap-6">
                    <dt className="text-muted-foreground">{returnLabel}</dt>
                    <dd>
                      <GainPercent
                        value={point.yearlyReturn}
                        full
                        className="text-xs font-medium"
                      />
                    </dd>
                  </div>
                  <div className="flex items-center justify-between gap-6">
                    <dt className="text-muted-foreground">{volatilityLabel}</dt>
                    <dd className="font-medium tabular-nums">
                      {formatPercent(point.volatility, { full: true })}
                    </dd>
                  </div>
                  <div className="flex items-center justify-between gap-6">
                    <dt className="text-muted-foreground">{t("performance:risk.sharpe")}</dt>
                    <dd aria-busy={updating || undefined}>
                      <RiskRatioValue
                        value={point.line.result?.risk.sharpeRatio}
                        className={cn("text-xs font-medium", updating && "opacity-50")}
                      />
                    </dd>
                  </div>
                </dl>
              </PopoverContent>
            </Popover>
          ))}
        </div>
        <div className="text-muted-foreground text-2xs text-end">
          {usesSecurity ? volatilityLabel : t("performance:risk.more_volatility")}
        </div>
      </div>
      <p className="text-muted-foreground mt-2 text-xs leading-relaxed">{hint}</p>
    </div>
  );
}

/** A ratio, what it measures in words, and the same ratio for the other lines on the chart. */
function RatioRow({
  label,
  description,
  info,
  ratio,
  reasonKey,
  others,
  updating = false,
}: {
  label: string;
  description: string;
  info: string;
  ratio: number | string | null | undefined;
  /** Why the ratio is missing, shown only when it is. */
  reasonKey?: ReturnType<typeof ratioNoteKey>;
  others: { line: RiskLine; ratio: number | string | null | undefined }[];
  /** Measured against another rate than the one shown: dimmed until read again. */
  updating?: boolean;
}) {
  const { t } = useTranslation();
  return (
    <div className="py-4" aria-busy={updating || undefined}>
      <div className="flex items-baseline justify-between gap-4">
        <div className="flex min-w-0 items-center gap-1.5 text-sm font-medium">
          {label}
          <RatioInfo label={label}>{info}</RatioInfo>
        </div>
        <RiskRatioValue
          value={ratio}
          className={cn("text-lg leading-none font-semibold", updating && "opacity-50")}
        />
      </div>
      <div className="text-muted-foreground mt-1 flex items-baseline justify-between gap-4 text-xs">
        <span className="min-w-0">{description}</span>
        {ratio == null && reasonKey && (
          <span className="text-muted-foreground/80 min-w-0 text-end">{t(reasonKey)}</span>
        )}
      </div>
      {others.length > 0 && (
        <ul className={cn("mt-2.5 flex flex-wrap gap-x-4 gap-y-1.5", updating && "opacity-50")}>
          {others.map((other) => (
            <li key={other.line.id} className="flex min-w-0 items-center gap-1.5 text-xs">
              <span
                aria-hidden
                className={cn(
                  "size-2 shrink-0 rounded-full",
                  !other.line.color && LINE_DOT_FALLBACK_CLASS,
                )}
                style={{ backgroundColor: other.line.color }}
              />
              <span dir="auto" className="text-muted-foreground max-w-40 truncate rtl:text-right">
                {other.line.name}
              </span>
              <RiskRatioValue value={other.ratio} className="text-xs font-medium" />
            </li>
          ))}
        </ul>
      )}
    </div>
  );
}

/** Volatility and the worst drop on the return curve, then the three risk ratios. */
export function RiskDetailSheet({
  open,
  onOpenChange,
  result,
  itemName,
  dateRangeLabel,
  lines,
  isMobile,
}: {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  result: PerformanceResult;
  itemName?: string;
  dateRangeLabel: string;
  /** Every line on the chart, the one being read included. */
  lines: RiskLine[];
  isMobile: boolean;
}) {
  const { t } = useTranslation();
  const { formatPercent } = useNumberFormatting();
  const { risk } = result;
  const volatility = numberOrNull(risk.volatility);
  const maxDrawdown = numberOrNull(risk.maxDrawdown);
  // The drop's dates are measured on the time-weighted return.
  const series = performanceViewSeries(result, "twr");
  const drop =
    maxDrawdown != null && maxDrawdown < 0 && risk.peakDate && risk.troughDate
      ? { peakDate: risk.peakDate, troughDate: risk.troughDate, recoveryDate: risk.recoveryDate }
      : null;
  const notAvailable = (
    <span className="text-muted-foreground/50 font-normal">{t("performance:not_available")}</span>
  );
  // Sharpe and Sortino lines measured against another rate, read before it
  // changed, are not compared; Calmar has no rate in it.
  const reference = ratioReference(lines) ?? result;
  const others = (
    ratio: (risk: PerformanceResult["risk"]) => number | null | undefined,
    measuredAgainstRate = true,
  ) =>
    lines
      .filter(
        (line) =>
          !line.isActive && (!measuredAgainstRate || sameRiskFreeRate(line.result, reference)),
      )
      .map((line) => ({ line, ratio: line.result ? ratio(line.result.risk) : null }))
      // A line without the ratio is left out, not listed as N/A.
      .filter((other) => other.ratio != null);
  const texts = useRatioTexts(reference);
  const { settings } = useSettingsContext();
  // Just after a change of rate, until the lines are read again.
  const updating = measuredAgainstAnotherRate(reference, settings);

  return (
    <Sheet open={open} onOpenChange={onOpenChange}>
      <SheetContent
        side={isMobile ? "bottom" : "inline-end"}
        className={cn(
          "flex flex-col p-0",
          isMobile ? "mx-1 h-[85vh] rounded-t-4xl" : "h-full w-full sm:max-w-md",
        )}
        showCloseButton={false}
      >
        <SheetHeader className="border-border border-b px-6 py-5">
          <div className="flex items-start justify-between gap-4">
            <div className="min-w-0 space-y-2">
              <SheetTitle className="text-xl">{t("performance:risk.title")}</SheetTitle>
              <SheetDescription dir="auto" className="truncate rtl:text-right">
                {[itemName, dateRangeLabel].filter(Boolean).join(" · ")}
              </SheetDescription>
            </div>
            <SheetClose
              render={
                <Button
                  variant="ghost"
                  size="icon"
                  className="text-muted-foreground h-8 w-8 shrink-0"
                />
              }
            >
              <Icons.X className="h-4 w-4" />
              <span className="sr-only">{t("performance:risk.close")}</span>
            </SheetClose>
          </div>
        </SheetHeader>
        <div className="min-h-0 flex-1 overflow-y-auto px-6 py-2">
          <div className="space-y-5 py-4">
            <div className="grid grid-cols-2 gap-4">
              <div className="min-w-0">
                <div className={SECTION_LABEL_CLASS}>{t("performance:metric.volatility")}</div>
                <div className="mt-2 text-2xl leading-none font-semibold tabular-nums">
                  {volatility == null ? notAvailable : formatPercent(volatility, { full: true })}
                </div>
              </div>
              <div className="min-w-0">
                <div className={SECTION_LABEL_CLASS}>
                  {t("performance:metric.max_drawdown_short")}
                </div>
                <div className="mt-2 text-2xl leading-none font-semibold tabular-nums">
                  {maxDrawdown == null ? (
                    notAvailable
                  ) : (
                    <GainPercent
                      value={maxDrawdown}
                      className="justify-start text-2xl leading-none font-semibold"
                    />
                  )}
                </div>
              </div>
            </div>
            {drop && (
              // A time axis: it runs left to right in every language, like the charts.
              <div dir="ltr" className="space-y-3">
                {series.length > 1 && <DropChart series={series} {...drop} />}
                <DropTimeline {...drop} />
              </div>
            )}
          </div>

          <div className="py-4">
            <div className={SECTION_LABEL_CLASS}>{t("performance:risk.ratios_title")}</div>
            <div className="mt-3">
              <RiskReturnMap
                lines={lines}
                reference={reference}
                hint={texts.mapHint}
                updating={updating}
              />
            </div>
            <RiskFreeRateRow risk={risk} />
            <div className="border-border/60 divide-border/60 mt-3 divide-y divide-dashed border-y">
              <RatioRow
                label={t("performance:risk.sharpe")}
                description={texts.sharpeDescription}
                info={texts.sharpeInfo}
                ratio={risk.sharpeRatio}
                reasonKey={ratioNoteKey(risk.sharpeUnavailableReason, result)}
                others={others((other) => other.sharpeRatio)}
                updating={updating}
              />
              <RatioRow
                label={t("performance:risk.sortino")}
                description={texts.sortinoDescription}
                info={texts.sortinoInfo}
                ratio={risk.sortinoRatio}
                reasonKey={ratioNoteKey(risk.sortinoUnavailableReason, result)}
                others={others((other) => other.sortinoRatio)}
                updating={updating}
              />
              <RatioRow
                label={t("performance:risk.calmar")}
                description={t("performance:risk.calmar_desc")}
                info={t("performance:metric_info.calmar")}
                ratio={risk.calmarRatio}
                reasonKey={ratioNoteKey(risk.calmarUnavailableReason, result)}
                others={others((other) => other.calmarRatio, false)}
              />
            </div>
            <p className="text-muted-foreground mt-3 text-xs leading-relaxed">
              {t("performance:risk.note")}
            </p>
          </div>
        </div>
      </SheetContent>
    </Sheet>
  );
}
