import { PERFORMANCE_CHART_COLORS } from "@/components/performance-chart-colors";
import {
  formatPerformanceAxisDate,
  percentTicks,
  performanceAxis,
  valueRange,
} from "@/components/performance-chart-axis";
import { ReturnData } from "@/lib/types";
import { useChartScrubHaptic } from "@/hooks/use-chart-scrub-haptic";
import { cn } from "@/lib/utils";
import {
  stripBidiControls,
  useAmountFormatting,
  useDateFormatting,
  useNumberFormatting,
} from "@wealthfolio/ui";
import { ChartConfig, ChartContainer, ChartTooltip } from "@wealthfolio/ui/components/ui/chart";
import { useId, useMemo, useRef } from "react";
import type { MouseHandlerDataParam } from "recharts/types/synchronisation/types";
import {
  Area,
  CartesianGrid,
  ComposedChart,
  Line,
  ReferenceLine,
  ResponsiveContainer,
  XAxis,
  YAxis,
} from "recharts";

// Recharts computes vertical grid positions even with `vertical={false}`. On a
// new chart's first render it does so with default axis settings, measuring one
// tick label per data point in the DOM (~1 s for 1,300 points in Chromium).
const noVerticalGridPoints = () => [];

/** Room right of the plot for the end label: at least this, or the label's own width. */
const END_LABEL_MIN_MARGIN = 64;
const END_LABEL_CHAR_WIDTH = 8;
/** Recharts' y-axis width; a longer label widens it instead of being cut or wrapped. */
const Y_AXIS_MIN_WIDTH = 60;
const Y_AXIS_CHAR_WIDTH = 6.6;

/** Rows the tooltip lists before it folds the rest into "+N". */
const TOOLTIP_MAX_ROWS = 6;
/** A phone draws at most this many points; daily points on a long range only add jitter. */
const COMPACT_MAX_POINTS = 160;
/** Share of a phone chart at each end with no x-axis label; half a date label is up to ~25px of ~340px. */
const COMPACT_AXIS_EDGE_GAP = 0.08;
/** Below this, compact labels round: ticks 250 apart would read 1K, 1.3K, 1.5K. */
const COMPACT_AMOUNT_MIN = 10_000;
const HIDDEN_AMOUNT = "••••";
/** Every k-th point, keeping the last so the line still ends on the period's value. */
function thinPoints<T>(points: T[], maxPoints: number): T[] {
  if (points.length <= maxPoints) return points;
  const stride = Math.ceil(points.length / maxPoints);
  return points.filter((_, index) => index % stride === 0 || index === points.length - 1);
}

export interface PerformanceChartSeries {
  id: string;
  name: string;
  /** Returns, or amounts when the chart is given `amounts`. */
  returns: ReturnData[];
  /** The series' colour on the page; it keeps its colour while others are hidden. */
  color?: string;
  /** A symbol's line keeps its last value on days its market is closed. */
  type?: "account" | "symbol";
}

export interface PerformanceChartAmounts {
  currency: string;
  isHidden: boolean;
}

interface PerformanceChartProps {
  /** The first series is the active one: filled, drawn strongest, labelled at its end. */
  data: PerformanceChartSeries[];
  /** Reads the values as amounts in this currency instead of percentages. */
  amounts?: PerformanceChartAmounts;
  /** Phone layout: fewer ticks, smaller text, no end label. */
  compact?: boolean;
  /** Label the active line's last value. Off when it would disagree with the page's figure. */
  showEndLabel?: boolean;
  /**
   * Phones only: the date under the finger (null when lifted). The page shows the
   * values there instead of a tooltip that the finger would cover.
   */
  onScrub?: (date: string | null) => void;
}

/**
 * One row per date any line has, each line's value on the dates it runs. Lines
 * start where their own history does, so the axis spans every line's dates.
 */
export function chartRows(
  data: PerformanceChartSeries[],
  compact: boolean,
): { plotted: string[]; rows: Record<string, number | string>[] } {
  const allDates = [
    ...new Set(data.flatMap((series) => series.returns.map((point) => point.date))),
  ].sort((a, b) => a.localeCompare(b));
  // A phone thins the dates but keeps each line's first and last, so every line
  // still starts at its start and ends on its period's value.
  const lineEnds = new Set(
    data.flatMap((series) => [series.returns[0]?.date, series.returns.at(-1)?.date]),
  );
  const plotted = compact
    ? [
        ...new Set([
          ...thinPoints(allDates, COMPACT_MAX_POINTS),
          ...allDates.filter((date) => lineEnds.has(date)),
        ]),
      ].sort((a, b) => a.localeCompare(b))
    : allDates;
  const rows: Record<string, number | string>[] = plotted.map((date) => ({ date }));
  for (const series of data) {
    const points = series.returns;
    const first = points[0]?.date;
    const last = points.at(-1)?.date;
    if (!first || !last) continue;
    // While a benchmark's line runs, a closed market day carries its last value,
    // so the tooltip still lists it. An account's missing day stays empty.
    const carries = series.type === "symbol";
    let next = 0;
    let value: number | undefined;
    for (const row of rows) {
      const date = String(row.date);
      if (date < first || date > last) continue;
      let exact = false;
      while (next < points.length && points[next].date <= date) {
        value = Number(points[next].value);
        exact = points[next].date === date;
        next += 1;
      }
      if (value != null && (exact || carries)) row[series.id] = value;
    }
  }
  return { plotted, rows };
}

function seriesColor(series: PerformanceChartSeries, index: number): string {
  return series.color ?? PERFORMANCE_CHART_COLORS[index % PERFORMANCE_CHART_COLORS.length];
}

interface TooltipEntry {
  dataKey?: string | number;
  value?: number | string;
}

function PerformanceTooltip({
  active,
  payload,
  label,
  series,
  isAmount,
  formatValue,
  formatDate,
}: {
  active?: boolean;
  payload?: TooltipEntry[];
  label?: string | number;
  series: PerformanceChartSeries[];
  isAmount: boolean;
  formatValue: (value: number) => string;
  formatDate: (date: string) => string;
}) {
  if (!active || !payload?.length) return null;
  const activeId = series[0]?.id;
  // Highest first reads as a ranking; the active series is listed even when it ranks low.
  const rows = series
    .map((item, index) => {
      const entry = payload.find((point) => point.dataKey === item.id);
      return entry?.value == null
        ? null
        : {
            id: item.id,
            name: item.name,
            color: seriesColor(item, index),
            value: Number(entry.value),
          };
    })
    .filter((row): row is NonNullable<typeof row> => row !== null)
    .sort((a, b) => b.value - a.value);
  let shown = rows.slice(0, TOOLTIP_MAX_ROWS);
  const activeRow = rows.find((row) => row.id === activeId);
  if (activeRow && !shown.includes(activeRow)) {
    shown = [...shown.slice(0, TOOLTIP_MAX_ROWS - 1), activeRow];
  }
  const more = rows.length - shown.length;

  return (
    <div className="border-border/60 bg-background min-w-40 rounded-lg border px-3 py-2 text-xs shadow-md">
      <div className="text-muted-foreground mb-1.5 font-medium">{formatDate(String(label))}</div>
      <div className="space-y-1">
        {shown.map((row) => (
          <div key={row.id} className="flex items-center gap-2">
            <span
              className="h-2.5 w-1 shrink-0 rounded-full"
              style={{ backgroundColor: row.color }}
            />
            <span
              className={cn(
                "text-muted-foreground max-w-44 truncate",
                row.id === activeId && "text-foreground font-medium",
              )}
            >
              {row.name}
            </span>
            <span
              className={cn(
                "ms-auto ps-3 font-medium tabular-nums",
                // A positive amount is a balance, not a gain.
                isAmount && row.value >= 0
                  ? "text-foreground"
                  : row.value > 0
                    ? "text-gain"
                    : row.value < 0
                      ? "text-loss"
                      : "text-muted-foreground",
              )}
            >
              {formatValue(row.value)}
            </span>
          </div>
        ))}
        {more > 0 && <div className="text-muted-foreground ps-3">+{more}</div>}
      </div>
    </div>
  );
}

export function PerformanceChart({
  data,
  amounts,
  compact = false,
  showEndLabel = true,
  onScrub,
}: PerformanceChartProps) {
  const numberFormatting = useNumberFormatting();
  const amountFormatting = useAmountFormatting();
  const dateFormatting = useDateFormatting();
  const fillId = `performance-fill-${useId().replace(/:/g, "")}`;
  const fingerDownRef = useRef(false);
  const usesTouchRef = useRef(false);
  const scrubHaptic = useChartScrubHaptic();

  // Built once per data change: a finger drag re-renders the page on every move, and
  // rebuilding these scanned every series once per plotted date.
  const { formattedData, axis, yAxis, zeroOffset, activeLastIndex } = useMemo(() => {
    const baseReturns = data[0]?.returns ?? [];
    const { plotted, rows } = chartRows(data, compact);
    // The active fill fades toward the 0% line from both sides; the gradient spans
    // the area's own box, which runs from its lowest value (or 0) to its highest.
    const { min: areaBottom, max: areaTop } = valueRange(
      baseReturns.map((point) => Number(point.value)),
    );
    return {
      formattedData: rows,
      yAxis: percentTicks(
        data.flatMap((series) => series.returns.map((point) => Number(point.value))),
        compact ? 3 : 5,
      ),
      zeroOffset: areaTop === areaBottom ? 0 : areaTop / (areaTop - areaBottom),
      // Phones plot to the card's edge, so a first or last label there would be cut.
      axis: performanceAxis(plotted, compact ? 4 : 6, compact ? COMPACT_AXIS_EDGE_GAP : 0),
      activeLastIndex: plotted.lastIndexOf(baseReturns.at(-1)?.date ?? ""),
    };
  }, [compact, data]);
  const formatSigned = (value: number) => {
    if (!amounts) return numberFormatting.formatPercent(value, { signDisplay: "exceptZero" });
    return amounts.isHidden
      ? HIDDEN_AMOUNT
      : amountFormatting.formatAmount(value, amounts.currency);
  };

  const formatTickValue = (value: number) => {
    if (!amounts) return numberFormatting.formatPercent(value, { digits: yAxis.digits });
    if (amounts.isHidden) return HIDDEN_AMOUNT;
    // Whole amounts would repeat: ticks 0.5 apart would read $0, $1, $1, $2.
    if (yAxis.ticks.some((tick) => !Number.isInteger(tick))) {
      return amountFormatting.formatAmount(value, amounts.currency);
    }
    return yAxis.ticks.some((tick) => Math.abs(tick) >= COMPACT_AMOUNT_MIN)
      ? amountFormatting.formatCompactAmount(value, amounts.currency)
      : amountFormatting.formatRoundedAmount(value, amounts.currency);
  };
  const formatTick = (value: number) =>
    // Recharts breaks a label at its spaces, putting the sign of "10 Mio. %" on a second line.
    formatTickValue(value).replace(/\s/g, "\u00a0");
  const yAxisWidth = Math.max(
    Y_AXIS_MIN_WIDTH,
    ...yAxis.ticks.map(
      (tick) => 14 + stripBidiControls(formatTick(tick)).length * Y_AXIS_CHAR_WIDTH,
    ),
  );
  const endValue = data[0]?.returns.at(-1)?.value;
  const endLabelMargin = Math.max(
    END_LABEL_MIN_MARGIN,
    endValue == null
      ? 0
      : 12 + stripBidiControls(formatSigned(Number(endValue))).length * END_LABEL_CHAR_WIDTH,
  );

  const chartConfig = data.reduce((config, series, index) => {
    config[series.id] = {
      label: series.name,
      color: seriesColor(series, index),
    };
    return config;
  }, {} as ChartConfig);

  const reportScrub = (state: MouseHandlerDataParam) =>
    onScrub?.(
      state.isTooltipActive && state.activeLabel != null ? String(state.activeLabel) : null,
    );
  // Recharts delivers touchmove a frame late but touchend at once, so a late move could
  // restart the scrub after the finger lifted. Only moves while a finger is down count,
  // and once touch is used, the mouse events browsers emulate after a tap are ignored.
  const handleTouchMove = (state: MouseHandlerDataParam) => {
    if (!fingerDownRef.current) return;
    reportScrub(state);
    if (state.isTooltipActive) scrubHaptic.tick(state.activeLabel);
  };
  const handleMouseMove = (state: MouseHandlerDataParam) => {
    if (!usesTouchRef.current) reportScrub(state);
  };
  const endScrub = () => {
    fingerDownRef.current = false;
    scrubHaptic.reset();
    onScrub?.(null);
  };

  const tickStyle = compact ? { fontSize: "0.6875rem" } : undefined;
  const activeColor = data[0] ? seriesColor(data[0], 0) : undefined;

  const renderEndLabel = ({
    x,
    y,
    index,
    value,
  }: {
    x?: number | string;
    y?: number | string;
    index?: number;
    value?: unknown;
  }) => {
    if (index !== activeLastIndex || value == null) return <g />;
    return (
      <text
        x={Number(x) + 8}
        y={Number(y)}
        dy="0.35em"
        fill={activeColor}
        className="text-xs font-semibold tabular-nums"
      >
        {formatSigned(Number(value))}
      </text>
    );
  };

  return (
    <div
      className="h-full w-full"
      onTouchStart={
        compact
          ? () => {
              usesTouchRef.current = true;
            }
          : undefined
      }
      onTouchMove={
        compact
          ? () => {
              fingerDownRef.current = true;
            }
          : undefined
      }
      onTouchEnd={compact ? endScrub : undefined}
      onTouchCancel={compact ? endScrub : undefined}
    >
      <ChartContainer config={chartConfig} className="h-full w-full">
        <ResponsiveContainer width="100%" height="100%" aspect={undefined}>
          <ComposedChart
            data={formattedData}
            margin={
              compact
                ? { top: 14, right: 4, left: 4, bottom: 4 }
                : { top: 8, right: showEndLabel ? endLabelMargin : 16, left: 8, bottom: 4 }
            }
            onMouseMove={compact ? handleMouseMove : undefined}
            onMouseLeave={compact ? endScrub : undefined}
            onTouchMove={compact ? handleTouchMove : undefined}
          >
            <defs>
              <linearGradient id={fillId} x1="0" y1="0" x2="0" y2="1">
                <stop offset={0} stopColor={activeColor} stopOpacity={0.22} />
                <stop offset={zeroOffset} stopColor={activeColor} stopOpacity={0.02} />
                <stop
                  offset={1}
                  stopColor={activeColor}
                  stopOpacity={zeroOffset < 1 ? 0.16 : 0.02}
                />
              </linearGradient>
            </defs>
            <CartesianGrid
              vertical={false}
              verticalCoordinatesGenerator={noVerticalGridPoints}
              strokeOpacity={0.5}
            />
            <XAxis
              dataKey="date"
              tickLine={false}
              axisLine={false}
              tickMargin={compact ? 6 : 8}
              ticks={axis.ticks}
              interval={0}
              tick={tickStyle}
              tickFormatter={(date: string) =>
                formatPerformanceAxisDate(date, axis, dateFormatting)
              }
            />
            {/* Phones label the gridlines inside the chart, so the lines get the full width
                and a narrow axis can't clip a minus sign. */}
            <YAxis
              tickFormatter={formatTick}
              width={compact ? undefined : yAxisWidth}
              tickLine={false}
              axisLine={false}
              ticks={yAxis.ticks}
              domain={[yAxis.ticks[0], yAxis.ticks[yAxis.ticks.length - 1]]}
              interval={0}
              orientation={compact ? "right" : "left"}
              mirror={compact}
              tickMargin={compact ? 0 : 8}
              // Lines pass under these in-chart labels; a card-coloured outline keeps them legible.
              tick={
                compact
                  ? {
                      fontSize: "0.6875rem",
                      dy: -7,
                      stroke: "var(--card)",
                      strokeWidth: 3,
                      strokeLinejoin: "round",
                      paintOrder: "stroke",
                    }
                  : undefined
              }
            />
            <ReferenceLine y={0} stroke="var(--muted-foreground)" strokeOpacity={0.45} />
            <ChartTooltip
              cursor={{
                stroke: "var(--muted-foreground)",
                strokeOpacity: 0.4,
                strokeWidth: 1,
              }}
              content={(props) =>
                compact ? null : (
                  <PerformanceTooltip
                    {...(props as unknown as {
                      active?: boolean;
                      payload?: TooltipEntry[];
                      label?: string | number;
                    })}
                    series={data}
                    isAmount={amounts !== undefined}
                    formatValue={formatSigned}
                    formatDate={(date) =>
                      dateFormatting.formatCalendarDate(date, {
                        year: "numeric",
                        month: "long",
                        day: "numeric",
                      })
                    }
                  />
                )
              }
            />
            {/* Context lines first, so the active series draws on top of them. */}
            {data.slice(1).map((series, offset) => (
              <Line
                key={series.id}
                type="linear"
                dataKey={series.id}
                stroke={seriesColor(series, offset + 1)}
                strokeLinejoin="round"
                strokeOpacity={0.75}
                strokeWidth={1.5}
                dot={false}
                activeDot={{ r: 2.5, strokeWidth: 0 }}
                connectNulls={true}
                name={series.name}
                isAnimationActive={compact ? false : "auto"}
                animationDuration={300}
              />
            ))}
            {data[0] && (
              <Area
                key={data[0].id}
                type="linear"
                dataKey={data[0].id}
                stroke={activeColor}
                strokeWidth={2.25}
                strokeLinejoin="round"
                fill={`url(#${fillId})`}
                fillOpacity={1}
                dot={false}
                activeDot={{ r: 3.5, strokeWidth: 0 }}
                connectNulls={true}
                name={data[0].name}
                isAnimationActive={compact ? false : "auto"}
                animationDuration={300}
                label={!compact && showEndLabel ? renderEndLabel : false}
              />
            )}
          </ComposedChart>
        </ResponsiveContainer>
      </ChartContainer>
    </div>
  );
}
