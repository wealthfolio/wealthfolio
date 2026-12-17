import { useBalancePrivacy } from "@/hooks/use-balance-privacy";
import { useChartScrubHaptic } from "@/hooks/use-chart-scrub-haptic";
import { useIsMobileViewport, useViewportBelow } from "@/hooks/use-platform";
import { formatDate, formatTime } from "@/lib/utils";
import { AmountDisplay, useDateFormatting } from "@wealthfolio/ui";
import { ChartConfig, ChartContainer } from "@wealthfolio/ui/components/ui/chart";
import { useId, useLayoutEffect, useMemo, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import {
  Area,
  AreaChart,
  AreaRevealShape,
  type AreaRevealShapeProps,
  ReferenceDot,
  ReferenceLine,
  Tooltip,
  XAxis,
  YAxis,
} from "recharts";
import type { MouseHandlerDataParam } from "recharts/types/synchronisation/types";
import {
  HistoryChartActiveDot,
  HistoryChartMarkerShape,
  lineColorAt,
  type HistoryChartMarkerTone,
  type RechartsActiveDotProps,
  type RechartsMarkerShapeProps,
} from "./history-chart-marker";
import { getAutomaticHistoryChartScale, type HistoryChartScaleMode } from "./history-chart-scale";

export interface HistoryChartData {
  /** An unknown value must form a gap, never a zero or a line between neighbours. */
  isUnavailable?: boolean;
  date: string;
  totalValue: number;
  /** Balance at zero investment gain for the selected period. */
  breakEven?: number;
  netContribution: number;
  currency: string;
}

interface HistoryChartProps {
  data: HistoryChartData[];
  isLoading?: boolean;
  /** Dates with manual snapshots (YYYY-MM-DD format) */
  snapshotDates?: string[];
  /** Per-date letter markers; dates without an entry render as snapshot dots */
  markerLabels?: Map<string, { label: string; tone: HistoryChartMarkerTone }>;
  /** Toggle visibility of snapshot markers */
  showMarkers?: boolean;
  /** Callback when a marker is clicked */
  onMarkerClick?: (date: string) => void;
  /** Controls how the Y-axis domain is calculated. */
  scaleMode?: HistoryChartScaleMode;
  /** Replace the optional net contribution overlay with the period break-even line. */
  showBreakEven?: boolean;
  /** Keeps narrow ranges from zooming too aggressively. Ratio is relative to the visible center. */
  minDomainSpanRatio?: number;
  /**
   * Places points by time across this [start, end] span (epoch ms) instead of
   * spacing them evenly, so a partial span leaves the rest of the axis empty.
   */
  timeDomain?: [number, number];
  /** The line's colour at or above zero, e.g. `var(--investments)`; below zero it is --loss. */
  color?: string;
  /** Called with the currently selected point, or null when selection ends. */
  onActivePointChange?: (point: HistoryChartData | null) => void;
  /** Keep the tooltip below the top of the plot, even on wide screens. */
  keepTooltipWithinChart?: boolean;
}

const timeOf = (item: HistoryChartData) => Date.parse(item.date);

interface TooltipEntry {
  dataKey?: string | number;
  payload?: HistoryChartData;
}

interface TooltipBaseProps {
  active?: boolean;
  payload?: TooltipEntry[];
}

interface CustomTooltipProps extends TooltipBaseProps {
  isBalanceHidden: boolean;
  isChartHovered: boolean;
  showBreakEven: boolean;
  color: string;
  onActivePointChange?: (point: HistoryChartData | null) => void;
}

const CustomTooltip = ({
  active,
  payload,
  isBalanceHidden,
  isChartHovered,
  showBreakEven,
  color,
  onActivePointChange,
}: CustomTooltipProps) => {
  const dateFormatting = useDateFormatting();

  const { t } = useTranslation();
  const totalValueData = payload?.find(
    (item): item is TooltipEntry & { dataKey: "totalValue"; payload: HistoryChartData } =>
      item?.dataKey === "totalValue" && item.payload !== undefined,
  );
  const tvPayload = active ? totalValueData?.payload : undefined;
  useLayoutEffect(() => {
    onActivePointChange?.(tvPayload ?? null);
  }, [onActivePointChange, tvPayload]);

  if (!tvPayload || tvPayload.isUnavailable) {
    return null;
  }

  const comparisonValue = showBreakEven ? tvPayload.breakEven : tvPayload.netContribution;
  const tooltipColor = lineColorAt(tvPayload.totalValue, color);

  return (
    <div className="bg-popover pointer-events-none grid grid-cols-1 gap-1.5 rounded-md border p-2 shadow-md">
      <p className="text-muted-foreground text-xs">
        {formatDate(tvPayload.date, dateFormatting)}
        {/* Intraday points carry a time ("…T14:35:00Z"); daily ones are dates. */}
        {tvPayload.date.includes("T") && ` ${formatTime(tvPayload.date, dateFormatting)}`}
      </p>

      <div className="flex items-center justify-between space-x-2">
        <div className="flex items-center space-x-1.5">
          <span className="block h-0.5 w-3" style={{ backgroundColor: tooltipColor }} />
          <span className="text-muted-foreground text-xs">
            {t("common:component.total_value_label")}
          </span>
        </div>
        <AmountDisplay
          value={tvPayload.totalValue}
          currency={tvPayload.currency}
          isHidden={isBalanceHidden}
          className="text-xs font-semibold"
        />
      </div>
      {isChartHovered && comparisonValue != null && (
        <div className="flex items-center justify-between space-x-2">
          <div className="flex items-center space-x-1.5">
            <span
              className="block h-0 w-3 border-b-2 border-dashed"
              style={{ borderColor: "var(--muted-foreground)" }}
            />
            <span className="text-muted-foreground text-xs">
              {showBreakEven
                ? t("common:component.break_even_label")
                : t("common:component.net_deposit_label")}
            </span>
          </div>
          <AmountDisplay
            value={comparisonValue}
            currency={tvPayload.currency}
            isHidden={isBalanceHidden}
            className="text-xs font-semibold"
          />
        </div>
      )}
    </div>
  );
};

export function HistoryChart({
  data: sourceData,
  isLoading,
  snapshotDates,
  markerLabels,
  showMarkers,
  onMarkerClick,
  scaleMode,
  showBreakEven = false,
  minDomainSpanRatio,
  timeDomain,
  color = "var(--gain)",
  onActivePointChange,
  keepTooltipWithinChart,
}: HistoryChartProps) {
  const { t } = useTranslation();
  const scrubHaptic = useChartScrubHaptic();
  const { isBalanceHidden } = useBalancePrivacy();
  const [isChartHovered, setIsChartHovered] = useState(false);
  const [hoveredMarker, setHoveredMarker] = useState(false);
  const isMobile = useIsMobileViewport();
  // globals.css clips flex overflow through 1024px; useViewportBelow is exclusive.
  const isViewportBelowTooltipBreakpoint = useViewportBelow(1025);
  const keepTooltipInside = keepTooltipWithinChart ?? isViewportBelowTooltipBreakpoint;
  const isTouchScrubbingRef = useRef(false);
  const id = useId();
  const fillGradientId = `historyFill-${id}`;
  const strokeGradientId = `historyStroke-${id}`;
  const data = useMemo(() => sourceData.filter((point) => !point.isUnavailable), [sourceData]);
  const plotData = useMemo(
    () =>
      sourceData.map((point) =>
        point.isUnavailable
          ? { ...point, totalValue: null, netContribution: null, breakEven: null }
          : point,
      ),
    [sourceData],
  );
  const scaleConfig = useMemo(
    () =>
      getAutomaticHistoryChartScale(data, {
        ...(scaleMode ? { mode: scaleMode } : {}),
        ...(minDomainSpanRatio === undefined ? {} : { minDomainSpanRatio }),
      }),
    [data, scaleMode, minDomainSpanRatio],
  );

  const chartConfig = {
    totalValue: {
      label: t("common:component.total_value"),
    },
    netContribution: {
      label: t("common:component.net_contribution"),
    },
  } satisfies ChartConfig;

  // Compute where y=0 falls in the gradient (0=top, 1=bottom)
  // to split green (positive) / red (negative) fill & stroke
  const { zeroOffset, allPositive, allNegative } = useMemo(() => {
    if (data.length === 0) return { zeroOffset: 0, allPositive: true, allNegative: false };
    let min = Infinity;
    let max = -Infinity;
    for (const d of data) {
      if (d.totalValue < min) min = d.totalValue;
      if (d.totalValue > max) max = d.totalValue;
    }
    if (min >= 0) return { zeroOffset: 1, allPositive: true, allNegative: false };
    if (max <= 0) return { zeroOffset: 0, allPositive: false, allNegative: true };
    const [domainMin, domainMax] = scaleConfig.domain;
    const offset = domainMax / (domainMax - domainMin);
    return { zeroOffset: offset, allPositive: false, allNegative: false };
  }, [data, scaleConfig.domain]);

  // Build a map of date -> index for efficient lookup
  const dateToIndexMap = useMemo(() => {
    const map = new Map<string, number>();
    data.forEach((item, index) => {
      map.set(item.date, index);
    });
    return map;
  }, [data]);

  // Get marker data points (snapshot dates that exist in the chart data)
  const markerDataPoints = useMemo(() => {
    if (!showMarkers || !snapshotDates || snapshotDates.length === 0) {
      return [];
    }
    return snapshotDates
      .map((date) => {
        const index = dateToIndexMap.get(date);
        if (index !== undefined && data[index]) {
          return {
            date,
            index,
            value: data[index].totalValue,
          };
        }
        return null;
      })
      .filter((item): item is { date: string; index: number; value: number } => item !== null);
  }, [showMarkers, snapshotDates, dateToIndexMap, data]);

  // Set for efficient marker date lookup (used by chart onClick)
  const markerDateSet = useMemo(
    () => new Set(markerDataPoints.map((p) => p.date)),
    [markerDataPoints],
  );
  const singleDataPoint =
    data.length === 1 && !markerDateSet.has(data[0].date) ? data[0] : undefined;

  // A flat guide spans the session even when only the first dot has arrived.
  const flatBreakEven =
    showBreakEven &&
    sourceData.every((point) => !point.isUnavailable && point.breakEven === data[0]?.breakEven)
      ? data[0]?.breakEven
      : undefined;
  const steppedBreakEven =
    showBreakEven && flatBreakEven == null && data.some((point) => point.breakEven != null);

  // Jump at the observation that booked the flow. Smoothing across it would
  // show a gain before a deposit or a loss before a withdrawal.
  function renderBalance(props: AreaRevealShapeProps) {
    const points = props.points?.flatMap((point, index) => {
      const previous = props.points?.[index - 1];
      const before = plotData[index - 1]?.breakEven;
      const after = plotData[index]?.breakEven;
      return previous && before != null && after != null && before !== after
        ? [{ x: point.x, y: previous.y }, point]
        : [point];
    });
    return <AreaRevealShape {...props} points={points} />;
  }

  if (isLoading && data.length === 0) {
    return null;
  }

  // Gradient stops for fill and stroke based on zero crossing
  const zeroPercent = `${(zeroOffset * 100).toFixed(1)}%`;

  const maybeTriggerScrubHaptic = (chartState: MouseHandlerDataParam) => {
    if (!isMobile || !isTouchScrubbingRef.current || !chartState.isTooltipActive) {
      return;
    }
    scrubHaptic.tick(chartState.activeLabel);
  };

  const resetTouchScrubState = () => {
    isTouchScrubbingRef.current = false;
    scrubHaptic.reset();
  };

  const clearHover = () => {
    setIsChartHovered(false);
    setHoveredMarker(false);
    resetTouchScrubState();
  };

  const handleChartMove = (chartState: MouseHandlerDataParam) => {
    if (!showMarkers || chartState.activeLabel == null) {
      setHoveredMarker(false);
    } else {
      setHoveredMarker(markerDateSet.has(String(chartState.activeLabel)));
    }

    maybeTriggerScrubHaptic(chartState);
  };

  return (
    <ChartContainer config={chartConfig} className="h-full w-full" data-no-swipe-drag>
      <AreaChart
        data={plotData}
        stackOffset="sign"
        style={{
          cursor: showMarkers && isChartHovered && hoveredMarker ? "pointer" : undefined,
        }}
        margin={{
          top: 0,
          right: 0,
          left: 0,
          bottom: 0,
        }}
        onMouseEnter={() => setIsChartHovered(true)}
        onMouseLeave={clearHover}
        onMouseMove={handleChartMove}
        onClick={(chartState) => {
          if (!showMarkers || chartState?.activeLabel == null) return;
          const clickedDate = String(chartState.activeLabel);
          if (markerDateSet.has(clickedDate)) {
            onMarkerClick?.(clickedDate);
          }
        }}
        onTouchStart={(chartState) => {
          isTouchScrubbingRef.current = true;
          setIsChartHovered(true);
          handleChartMove(chartState);
        }}
        onTouchMove={handleChartMove}
        onTouchEnd={clearHover}
      >
        <defs>
          <linearGradient id={fillGradientId} x1="0" y1="0" x2="0" y2="1">
            {allNegative ? (
              <>
                <stop offset="5%" stopColor="var(--loss)" stopOpacity={0.2} />
                <stop offset="70%" stopColor="var(--loss)" stopOpacity={0.12} />
                <stop offset="100%" stopColor="var(--loss)" stopOpacity={0} />
              </>
            ) : allPositive ? (
              <>
                <stop offset="5%" stopColor={color} stopOpacity={0.2} />
                <stop offset="70%" stopColor={color} stopOpacity={0.12} />
                <stop offset="100%" stopColor={color} stopOpacity={0} />
              </>
            ) : (
              <>
                <stop offset="0%" stopColor={color} stopOpacity={0.2} />
                <stop offset={zeroPercent} stopColor={color} stopOpacity={0.05} />
                <stop offset={zeroPercent} stopColor="var(--loss)" stopOpacity={0.05} />
                <stop offset="100%" stopColor="var(--loss)" stopOpacity={0.2} />
              </>
            )}
          </linearGradient>
          <linearGradient id={strokeGradientId} x1="0" y1="0" x2="0" y2="1">
            {allNegative ? (
              <stop offset="0%" stopColor="var(--loss)" />
            ) : allPositive ? (
              <stop offset="0%" stopColor={color} />
            ) : (
              <>
                <stop offset={zeroPercent} stopColor={color} />
                <stop offset={zeroPercent} stopColor="var(--loss)" />
              </>
            )}
          </linearGradient>
        </defs>
        <Tooltip
          position={keepTooltipInside ? { y: 60 } : { y: -20 }}
          cursor={{ stroke: "var(--border)", strokeWidth: 1, pointerEvents: "none" }}
          wrapperStyle={{ pointerEvents: "none" }}
          content={
            <CustomTooltip
              isBalanceHidden={isBalanceHidden}
              isChartHovered={isChartHovered}
              showBreakEven={showBreakEven}
              color={color}
              onActivePointChange={onActivePointChange}
            />
          }
        />
        {timeDomain ? (
          <XAxis hide dataKey={timeOf} type="number" scale="time" domain={timeDomain} />
        ) : (
          <XAxis hide dataKey="date" type="category" />
        )}
        <YAxis
          hide
          type="number"
          scale={scaleConfig.scale === "log" ? "log" : "auto"}
          domain={scaleConfig.domain}
        />
        {flatBreakEven != null && (
          <ReferenceLine
            y={flatBreakEven}
            stroke="var(--muted-foreground)"
            strokeDasharray="2 4"
            strokeOpacity={isChartHovered ? 0.8 : 0.55}
            ifOverflow="hidden"
          />
        )}
        <Area
          animationDuration={300}
          animationEasing="ease-out"
          connectNulls={false}
          type="monotone"
          dataKey="totalValue"
          shape={steppedBreakEven ? renderBalance : undefined}
          stroke={`url(#${strokeGradientId})`}
          activeDot={(props: RechartsActiveDotProps & { payload?: HistoryChartData }) =>
            showMarkers && props.payload?.date && markerDateSet.has(props.payload.date) ? null : (
              <HistoryChartActiveDot
                {...props}
                stroke={lineColorAt(props.payload?.totalValue ?? 0, color)}
              />
            )
          }
          fillOpacity={1}
          fill={`url(#${fillGradientId})`}
          style={{ pointerEvents: "none" }}
        />
        {steppedBreakEven && (
          <Area
            animationDuration={300}
            animationEasing="ease-out"
            connectNulls={false}
            type="stepAfter"
            dataKey="breakEven"
            stroke="var(--muted-foreground)"
            activeDot={false}
            fill="none"
            strokeDasharray="2 4"
            strokeOpacity={isChartHovered ? 0.8 : 0.55}
            style={{ pointerEvents: "none" }}
          />
        )}
        {!showBreakEven && scaleConfig.showNetContribution && (
          <Area
            animationDuration={300}
            animationEasing="ease-out"
            connectNulls={false}
            type="monotone"
            dataKey="netContribution"
            stroke="var(--muted-foreground)"
            activeDot={false}
            fill="transparent"
            strokeDasharray="5 5"
            strokeOpacity={isChartHovered ? 0.8 : 0}
            style={{ pointerEvents: "none" }}
          />
        )}
        {showMarkers &&
          markerDataPoints.map((point) => (
            <ReferenceDot
              key={`marker-${point.date}`}
              x={timeDomain ? timeOf(data[point.index] ?? point) : point.date}
              y={point.value}
              shape={(props: RechartsMarkerShapeProps) => {
                const marker = markerLabels?.get(point.date);
                return marker ? (
                  <HistoryChartMarkerShape {...props} variant="activity" {...marker} />
                ) : (
                  <HistoryChartMarkerShape
                    {...props}
                    variant="snapshot"
                    value={point.value}
                    color={color}
                  />
                );
              }}
            />
          ))}
        {singleDataPoint && (
          <ReferenceDot
            x={timeDomain ? timeOf(singleDataPoint) : singleDataPoint.date}
            y={singleDataPoint.totalValue}
            r={4}
            fill={lineColorAt(singleDataPoint.totalValue, color)}
            stroke="var(--background)"
            strokeWidth={2}
          />
        )}
      </AreaChart>
    </ChartContainer>
  );
}
