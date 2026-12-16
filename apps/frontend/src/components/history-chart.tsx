import { useBalancePrivacy } from "@/hooks/use-balance-privacy";
import { useChartRangeSelection } from "@/hooks/use-chart-range-selection";
import { useChartScrubHaptic } from "@/hooks/use-chart-scrub-haptic";
import { useIsMobileViewport, useViewportBelow } from "@/hooks/use-platform";
import { formatDate } from "@/lib/utils";
import {
  AmountDisplay,
  useDateFormatting,
  HistoryChartActiveDot,
  HistoryChartMarkerShape,
  lineColorAt,
  type HistoryChartMarkerTone,
  type RechartsActiveDotProps,
  type RechartsMarkerShapeProps,
} from "@wealthfolio/ui";
import { ChartConfig, ChartContainer } from "@wealthfolio/ui/components/ui/chart";
import { useId, useMemo, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { Area, AreaChart, ReferenceArea, ReferenceDot, Tooltip, XAxis, YAxis } from "recharts";
import type { MouseHandlerDataParam } from "recharts/types/synchronisation/types";
import { getAutomaticHistoryChartScale, type HistoryChartScaleMode } from "./history-chart-scale";

export interface HistoryChartData {
  /** An unknown value must form a gap, never a zero or a line between neighbours. */
  isUnavailable?: boolean;
  date: string;
  totalValue: number;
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
  /** Expands the domain to show net contribution when the widened span stays under this ratio. */
  netContributionMaxDomainSpanRatio?: number;
  /** Keeps narrow ranges from zooming too aggressively. Ratio is relative to the visible center. */
  minDomainSpanRatio?: number;
  /** The line's colour at or above zero, e.g. `var(--investments)`; below zero it is --loss. */
  color?: string;
  /** Tooltip label for the plotted value; defaults to "Total value". */
  valueLabel?: string;
  /** Leaves out the net deposits line and its tooltip row, e.g. for a balance owed. */
  hideNetContribution?: boolean;
  /** The line's colour below zero; defaults to --loss. */
  negativeColor?: string;
  /** Click and hold, then drag, to select the period between two days (YYYY-MM-DD). */
  onSelectRange?: (from: string, to: string) => void;
}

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
  color: string;
  negativeColor: string;
  valueLabel?: string;
  hideNetContribution?: boolean;
}

const CustomTooltip = ({
  active,
  payload,
  isBalanceHidden,
  isChartHovered,
  color,
  negativeColor,
  valueLabel,
  hideNetContribution,
}: CustomTooltipProps) => {
  const dateFormatting = useDateFormatting();

  const { t } = useTranslation();
  if (!active || !payload?.length) {
    return null;
  }

  const totalValueData = payload.find(
    (item): item is TooltipEntry & { dataKey: "totalValue"; payload: HistoryChartData } =>
      item?.dataKey === "totalValue" && item.payload !== undefined,
  );
  const netContributionData = payload.find(
    (item): item is TooltipEntry & { dataKey: "netContribution"; payload: HistoryChartData } =>
      item?.dataKey === "netContribution" && item.payload !== undefined,
  );

  const tvPayload = totalValueData?.payload;
  const ncPayload = netContributionData?.payload;

  if (!tvPayload || tvPayload.isUnavailable) {
    return null;
  }

  const netContributionPayload = ncPayload ?? tvPayload;
  const tooltipColor = lineColorAt(tvPayload.totalValue, color, negativeColor);

  return (
    <div className="bg-popover pointer-events-none grid grid-cols-1 gap-1.5 rounded-md border p-2 shadow-md">
      <p className="text-muted-foreground text-xs">{formatDate(tvPayload.date, dateFormatting)}</p>

      <div className="flex items-center justify-between space-x-2">
        <div className="flex items-center space-x-1.5">
          <span className="block h-0.5 w-3" style={{ backgroundColor: tooltipColor }} />
          <span className="text-muted-foreground text-xs">
            {valueLabel ?? t("common:component.total_value_label")}
          </span>
        </div>
        <AmountDisplay
          value={tvPayload.totalValue}
          currency={tvPayload.currency}
          isHidden={isBalanceHidden}
          className="text-xs font-semibold"
        />
      </div>
      {isChartHovered && !hideNetContribution && netContributionPayload && (
        <div className="flex items-center justify-between space-x-2">
          <div className="flex items-center space-x-1.5">
            <span
              className="block h-0 w-3 border-b-2 border-dashed"
              style={{ borderColor: "var(--muted-foreground)" }}
            />
            <span className="text-muted-foreground text-xs">
              {t("common:component.net_deposit_label")}
            </span>
          </div>
          <AmountDisplay
            value={netContributionPayload.netContribution}
            currency={netContributionPayload.currency}
            isHidden={isBalanceHidden}
            className="text-xs font-semibold"
          />
        </div>
      )}
    </div>
  );
};

/**
 * Where y=0 falls in the line's and area's colour gradients (0 = top, 1 = bottom). The
 * gradients use the shapes' own bounding box, which runs from the highest to the lowest
 * value (the area's base is 0, inside that range when it crosses zero), not the chart's
 * padded scale: measured against the scale, the split drifted away from zero and coloured
 * small values on the wrong side.
 */
export function zeroSplit(data: { totalValue: number }[]): {
  zeroOffset: number;
  allPositive: boolean;
  allNegative: boolean;
} {
  if (data.length === 0) return { zeroOffset: 0, allPositive: true, allNegative: false };
  let min = Infinity;
  let max = -Infinity;
  for (const d of data) {
    if (d.totalValue < min) min = d.totalValue;
    if (d.totalValue > max) max = d.totalValue;
  }
  if (min >= 0) return { zeroOffset: 1, allPositive: true, allNegative: false };
  if (max <= 0) return { zeroOffset: 0, allPositive: false, allNegative: true };
  return { zeroOffset: max / (max - min), allPositive: false, allNegative: false };
}

export function HistoryChart({
  data: sourceData,
  isLoading,
  snapshotDates,
  markerLabels,
  showMarkers,
  onMarkerClick,
  scaleMode,
  netContributionMaxDomainSpanRatio,
  minDomainSpanRatio,
  color = "var(--gain)",
  valueLabel,
  hideNetContribution,
  negativeColor = "var(--loss)",
  onSelectRange,
}: HistoryChartProps) {
  const { t } = useTranslation();
  const scrubHaptic = useChartScrubHaptic();
  const { isBalanceHidden } = useBalancePrivacy();
  const [isChartHovered, setIsChartHovered] = useState(false);
  const [hoveredMarker, setHoveredMarker] = useState(false);
  const isMobile = useIsMobileViewport();
  // globals.css clips flex overflow through 1024px; useViewportBelow is exclusive.
  const keepTooltipInside = useViewportBelow(1025);
  const isTouchScrubbingRef = useRef(false);
  const id = useId();
  const fillGradientId = `historyFill-${id}`;
  const strokeGradientId = `historyStroke-${id}`;
  const data = useMemo(() => sourceData.filter((point) => !point.isUnavailable), [sourceData]);
  const plotData = useMemo(
    () =>
      sourceData.map((point) =>
        point.isUnavailable ? { ...point, totalValue: null, netContribution: null } : point,
      ),
    [sourceData],
  );
  const rangeSelection = useChartRangeSelection(
    onSelectRange
      ? (start, end) => {
          const from = plotData[start]?.date;
          const to = plotData[end]?.date;
          if (from && to) onSelectRange(from, to);
        }
      : undefined,
  );
  const scaleConfig = useMemo(
    () =>
      getAutomaticHistoryChartScale(data, {
        ...(scaleMode ? { mode: scaleMode } : {}),
        ...(netContributionMaxDomainSpanRatio === undefined
          ? {}
          : { netContributionMaxDomainSpanRatio }),
        ...(minDomainSpanRatio === undefined ? {} : { minDomainSpanRatio }),
      }),
    [data, scaleMode, netContributionMaxDomainSpanRatio, minDomainSpanRatio],
  );

  const chartConfig = {
    totalValue: {
      label: t("common:component.total_value"),
    },
    netContribution: {
      label: t("common:component.net_contribution"),
    },
  } satisfies ChartConfig;

  // Where y=0 falls in the gradients (0=top, 1=bottom), to split the colours.
  const { zeroOffset, allPositive, allNegative } = useMemo(() => zeroSplit(data), [data]);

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
          cursor:
            showMarkers && isChartHovered && hoveredMarker
              ? "pointer"
              : rangeSelection.enabled
                ? "crosshair"
                : undefined,
        }}
        className={rangeSelection.enabled ? "select-none" : undefined}
        onMouseDown={rangeSelection.handlers.onMouseDown}
        onMouseUp={rangeSelection.handlers.onMouseUp}
        margin={{
          top: 0,
          right: 0,
          left: 0,
          bottom: 0,
        }}
        onMouseEnter={() => setIsChartHovered(true)}
        onMouseLeave={() => {
          setIsChartHovered(false);
          setHoveredMarker(false);
          resetTouchScrubState();
          rangeSelection.handlers.onMouseLeave();
        }}
        onMouseMove={(chartState) => {
          handleChartMove(chartState);
          rangeSelection.handlers.onMouseMove(chartState);
        }}
        onClick={(chartState) => {
          if (rangeSelection.consumeDrag()) return;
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
        onTouchEnd={() => {
          setIsChartHovered(false);
          setHoveredMarker(false);
          resetTouchScrubState();
        }}
      >
        <defs>
          <linearGradient id={fillGradientId} x1="0" y1="0" x2="0" y2="1">
            {allNegative ? (
              <>
                <stop offset="5%" stopColor={negativeColor} stopOpacity={0.2} />
                <stop offset="70%" stopColor={negativeColor} stopOpacity={0.12} />
                <stop offset="100%" stopColor={negativeColor} stopOpacity={0} />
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
                <stop offset={zeroPercent} stopColor={negativeColor} stopOpacity={0.05} />
                <stop offset="100%" stopColor={negativeColor} stopOpacity={0.2} />
              </>
            )}
          </linearGradient>
          <linearGradient id={strokeGradientId} x1="0" y1="0" x2="0" y2="1">
            {allNegative ? (
              <stop offset="0%" stopColor={negativeColor} />
            ) : allPositive ? (
              <stop offset="0%" stopColor={color} />
            ) : (
              <>
                <stop offset={zeroPercent} stopColor={color} />
                <stop offset={zeroPercent} stopColor={negativeColor} />
              </>
            )}
          </linearGradient>
        </defs>
        <Tooltip
          position={keepTooltipInside ? { y: 60 } : { y: -20 }}
          cursor={{ stroke: "var(--border)", strokeWidth: 1, pointerEvents: "none" }}
          wrapperStyle={{ pointerEvents: "none" }}
          content={(props) => (
            <CustomTooltip
              {...(props as unknown as TooltipBaseProps)}
              isBalanceHidden={isBalanceHidden}
              isChartHovered={isChartHovered}
              color={color}
              negativeColor={negativeColor}
              valueLabel={valueLabel}
              hideNetContribution={hideNetContribution}
            />
          )}
        />
        <XAxis hide dataKey="date" type="category" />
        {rangeSelection.selection && (
          <ReferenceArea
            x1={plotData[rangeSelection.selection.start]?.date}
            x2={plotData[rangeSelection.selection.end]?.date}
            fill="var(--foreground)"
            fillOpacity={0.08}
            stroke="var(--foreground)"
            strokeOpacity={0.2}
          />
        )}
        <YAxis
          hide
          type="number"
          scale={scaleConfig.scale === "log" ? "log" : "auto"}
          domain={scaleConfig.domain}
        />
        <Area
          animationDuration={300}
          animationEasing="ease-out"
          connectNulls={false}
          type="monotone"
          dataKey="totalValue"
          stroke={`url(#${strokeGradientId})`}
          activeDot={(props: RechartsActiveDotProps & { payload?: HistoryChartData }) =>
            showMarkers && props.payload?.date && markerDateSet.has(props.payload.date) ? null : (
              <HistoryChartActiveDot
                {...props}
                stroke={lineColorAt(props.payload?.totalValue ?? 0, color, negativeColor)}
              />
            )
          }
          fillOpacity={1}
          fill={`url(#${fillGradientId})`}
          style={{ pointerEvents: "none" }}
        />
        {scaleConfig.showNetContribution && !hideNetContribution && (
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
              x={point.date}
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
            x={singleDataPoint.date}
            y={singleDataPoint.totalValue}
            r={4}
            fill={lineColorAt(singleDataPoint.totalValue, color, negativeColor)}
            stroke="var(--background)"
            strokeWidth={2}
          />
        )}
      </AreaChart>
    </ChartContainer>
  );
}
