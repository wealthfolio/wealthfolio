import { useHapticFeedback } from "@/hooks";
import { useBalancePrivacy } from "@/hooks/use-balance-privacy";
import { chartPointIndex, useChartRangeSelection } from "@/hooks/use-chart-range-selection";
import { useIsMobileViewport, useViewportBelow } from "@/hooks/use-platform";
import type { NetWorthHistoryPoint } from "@/lib/types";
import { formatDate } from "@/lib/utils";
import { AmountDisplay, useAmountFormatting, useDateFormatting } from "@wealthfolio/ui";
import { ChartConfig, ChartContainer } from "@wealthfolio/ui/components/ui/chart";
import type { TFunction } from "i18next";
import { useEffect, useId, useRef, type RefObject } from "react";
import { useTranslation } from "react-i18next";
import {
  Area,
  AreaChart,
  ReferenceArea,
  ReferenceDot,
  ReferenceLine,
  Tooltip,
  XAxis,
  YAxis,
  useActiveTooltipLabel,
} from "recharts";
import type { MouseHandlerDataParam } from "recharts/types/synchronisation/types";
import { THEME_COLOR } from "./components/utils";

const CHART_SCRUB_HAPTIC_INTERVAL_MS = 80;

/** Every pointer event is handled at once, so a click picks the day under the pointer. */
const NO_THROTTLED_EVENTS: [] = [];

/** Keeps the day the tooltip is on, moved by mouse or arrow keys, readable by event handlers. */
function ActiveDay({ dayRef }: { dayRef: RefObject<string | null> }) {
  const label = useActiveTooltipLabel();
  useEffect(() => {
    dayRef.current = label == null ? null : String(label);
  }, [dayRef, label]);
  return null;
}

interface ChartDataPoint {
  date: string;
  netWorth: number | null;
  totalAssets: number;
  totalLiabilities: number;
  currency: string;
}

interface TooltipEntry {
  dataKey?: string | number;
  payload?: ChartDataPoint;
}

interface TooltipBaseProps {
  active?: boolean;
  payload?: TooltipEntry[];
}

interface CustomTooltipProps extends TooltipBaseProps {
  isBalanceHidden: boolean;
  t: TFunction;
  showSelectHint: boolean;
}

const CustomTooltip = ({
  active,
  payload,
  isBalanceHidden,
  t,
  showSelectHint,
}: CustomTooltipProps) => {
  const dateFormatting = useDateFormatting();

  if (!active || !payload?.length) {
    return null;
  }

  const entry = payload[0]?.payload;
  if (!entry) {
    return null;
  }

  if (entry.netWorth === null) return null;
  const hasLiabilities = entry.totalLiabilities > 0;

  return (
    <div className="bg-popover grid grid-cols-1 gap-1.5 rounded-md border p-2 shadow-md">
      <p className="text-muted-foreground text-xs">{formatDate(entry.date, dateFormatting)}</p>

      {/* Net Worth - primary value */}
      <div className="flex items-center justify-between space-x-4">
        <div className="flex items-center space-x-1.5">
          <span className="block h-0.5 w-3" style={{ backgroundColor: THEME_COLOR }} />
          <span className="text-muted-foreground text-xs">
            {t("insights:networth.chart.net_worth_label")}
          </span>
        </div>
        <AmountDisplay
          value={entry.netWorth}
          currency={entry.currency}
          isHidden={isBalanceHidden}
          className="text-xs font-semibold"
        />
      </div>

      {/* Show breakdown only if there are liabilities (otherwise net worth = assets) */}
      {hasLiabilities && (
        <div className="border-border mt-1 border-t pt-1.5">
          <div className="flex items-center justify-between space-x-4">
            <span className="text-muted-foreground/70 text-xs">
              {t("insights:networth.chart.assets_label")}
            </span>
            <AmountDisplay
              value={entry.totalAssets}
              currency={entry.currency}
              isHidden={isBalanceHidden}
              className="text-muted-foreground text-xs"
            />
          </div>
          <div className="flex items-center justify-between space-x-4">
            <span className="text-muted-foreground/70 text-xs">
              {t("insights:networth.chart.liabilities_label")}
            </span>
            <span className="text-muted-foreground text-xs">
              -
              <AmountDisplay
                value={entry.totalLiabilities}
                currency={entry.currency}
                isHidden={isBalanceHidden}
                className="inline text-xs"
              />
            </span>
          </div>
        </div>
      )}
      {showSelectHint && (
        <p className="text-muted-foreground/70 border-border mt-1 border-t pt-1.5 text-xs">
          {t("insights:networth.chart.select_day_hint")}
        </p>
      )}
    </div>
  );
};

/**
 * Transform NetWorthHistoryPoint data to chart-compatible format
 */
function transformData(data: NetWorthHistoryPoint[]): ChartDataPoint[] {
  return data.map((point) => ({
    date: point.date,
    netWorth: point.valueStatus && point.valueStatus !== "complete" ? null : point.netWorth,
    totalAssets: point.totalAssets,
    totalLiabilities: point.totalLiabilities,
    currency: point.currency,
  }));
}

interface NetWorthChartProps {
  data: NetWorthHistoryPoint[];
  isLoading?: boolean;
  /** Day the breakdown is pinned to (YYYY-MM-DD), marked on the chart. */
  selectedDate?: string | null;
  /** Called with the clicked day so the breakdown can show that day's balance sheet. */
  onSelectDate?: (date: string) => void;
  /** Click and hold, then drag, to select the period between two days. */
  onSelectRange?: (from: string, to: string) => void;
}

export function NetWorthChart({
  data,
  isLoading,
  selectedDate,
  onSelectDate,
  onSelectRange,
}: NetWorthChartProps) {
  const { t } = useTranslation();
  const { triggerHaptic } = useHapticFeedback();
  const { formatAmount } = useAmountFormatting();
  const { isBalanceHidden } = useBalancePrivacy();
  const isMobile = useIsMobileViewport();
  // globals.css clips flex overflow through 1024px; useViewportBelow is exclusive.
  const keepTooltipInside = useViewportBelow(1025);
  const isTouchScrubbingRef = useRef(false);
  const lastHapticLabelRef = useRef<string | number | undefined>(undefined);
  const lastHapticAtRef = useRef(0);
  const activeDayRef = useRef<string | null>(null);
  const id = useId();
  const fillGradientId = `nwFill-${id}`;

  const chartData = transformData(data);
  const rangeSelection = useChartRangeSelection(
    onSelectRange
      ? (start, end) => {
          const from = chartData[start]?.date;
          const to = chartData[end]?.date;
          if (from && to) onSelectRange(from, to);
        }
      : undefined,
  );

  const chartConfig = {
    netWorth: {
      label: t("insights:networth.chart.net_worth"),
    },
  } satisfies ChartConfig;

  const crossesZero =
    chartData.some((point) => point.netWorth !== null && point.netWorth < 0) &&
    chartData.some((point) => point.netWorth !== null && point.netWorth > 0);

  if (isLoading || chartData.length === 0) {
    return null;
  }

  const selectedPoint = selectedDate
    ? chartData.find((point) => point.date === selectedDate && point.netWorth !== null)
    : undefined;

  const firstValue = chartData.find((point) => point.netWorth !== null)?.netWorth ?? 0;
  const isFlat = chartData.every((point) => point.netWorth === firstValue);
  const flatPadding = Math.max(Math.abs(firstValue) * 0.02, 1);

  const maybeTriggerScrubHaptic = (chartState: MouseHandlerDataParam) => {
    if (!isMobile || !isTouchScrubbingRef.current || !chartState.isTooltipActive) {
      return;
    }

    const activeLabel = chartState.activeLabel;
    if (activeLabel == null || activeLabel === lastHapticLabelRef.current) {
      return;
    }

    const now = Date.now();
    if (now - lastHapticAtRef.current < CHART_SCRUB_HAPTIC_INTERVAL_MS) {
      return;
    }

    lastHapticLabelRef.current = activeLabel;
    lastHapticAtRef.current = now;
    triggerHaptic();
  };

  const resetTouchScrubState = () => {
    isTouchScrubbingRef.current = false;
    lastHapticLabelRef.current = undefined;
  };

  return (
    <ChartContainer
      config={chartConfig}
      className="h-full w-full"
      // The arrow keys move the tooltip along the focused chart; Enter picks its day. Capture
      // keeps Enter from Recharts, which would hide the tooltip.
      onKeyDownCapture={(event) => {
        if (event.key !== "Enter" || !onSelectDate) return;
        const point = chartData.find(({ date }) => date === activeDayRef.current);
        if (!point || point.netWorth === null) return;
        event.preventDefault();
        event.stopPropagation();
        onSelectDate(point.date);
      }}
    >
      <AreaChart
        data={chartData}
        throttledEvents={NO_THROTTLED_EVENTS}
        margin={{
          top: 0,
          right: 0,
          left: 0,
          bottom: 0,
        }}
        onMouseLeave={() => {
          resetTouchScrubState();
          rangeSelection.handlers.onMouseLeave();
        }}
        onMouseDown={rangeSelection.handlers.onMouseDown}
        onMouseMove={rangeSelection.handlers.onMouseMove}
        onMouseUp={rangeSelection.handlers.onMouseUp}
        onClick={(chartState) => {
          if (rangeSelection.consumeDrag() || !onSelectDate) return;
          const index = chartPointIndex(chartState);
          const point = index !== null ? chartData[index] : undefined;
          if (point && point.netWorth !== null) onSelectDate(point.date);
        }}
        className={
          rangeSelection.enabled
            ? "cursor-crosshair select-none"
            : onSelectDate
              ? "cursor-pointer"
              : undefined
        }
        onTouchStart={(chartState) => {
          isTouchScrubbingRef.current = true;
          maybeTriggerScrubHaptic(chartState);
        }}
        onTouchMove={maybeTriggerScrubHaptic}
        onTouchEnd={resetTouchScrubState}
      >
        <defs>
          <linearGradient id={fillGradientId} x1="0" y1="0" x2="0" y2="1">
            <stop offset="5%" stopColor={THEME_COLOR} stopOpacity={0.2} />
            <stop offset="70%" stopColor={THEME_COLOR} stopOpacity={0.12} />
            <stop offset="100%" stopColor={THEME_COLOR} stopOpacity={0} />
          </linearGradient>
        </defs>
        <ActiveDay dayRef={activeDayRef} />
        <Tooltip
          position={keepTooltipInside ? { y: 60 } : { y: -20 }}
          content={(props) => (
            <CustomTooltip
              {...(props as unknown as TooltipBaseProps)}
              isBalanceHidden={isBalanceHidden}
              t={t}
              showSelectHint={!!onSelectDate && !isMobile}
            />
          )}
        />
        <XAxis dataKey="date" hide />
        {rangeSelection.selection && (
          <ReferenceArea
            x1={chartData[rangeSelection.selection.start]?.date}
            x2={chartData[rangeSelection.selection.end]?.date}
            fill="var(--foreground)"
            fillOpacity={0.08}
            stroke="var(--foreground)"
            strokeOpacity={0.2}
          />
        )}
        <YAxis
          hide
          type="number"
          domain={
            isFlat
              ? [firstValue - flatPadding, firstValue + flatPadding]
              : [(dataMin: number) => dataMin - Math.abs(dataMin) * 0.02, "auto"]
          }
        />

        {/* Net Worth (main filled area) */}
        <Area
          animationDuration={300}
          animationEasing="ease-out"
          connectNulls={false}
          type="monotone"
          dataKey="netWorth"
          baseValue="dataMin"
          stroke={THEME_COLOR}
          fillOpacity={1}
          fill={`url(#${fillGradientId})`}
          // The filled area would take the click itself; let it reach the chart so a click
          // anywhere in a day's column, under the line included, picks that day.
          style={{ pointerEvents: "none" }}
        />
        {selectedPoint && (
          <>
            <ReferenceLine
              x={selectedPoint.date}
              stroke={THEME_COLOR}
              strokeOpacity={0.6}
              strokeDasharray="3 3"
            />
            <ReferenceDot
              x={selectedPoint.date}
              y={selectedPoint.netWorth ?? 0}
              r={4}
              fill={THEME_COLOR}
              stroke="var(--background)"
              strokeWidth={2}
            />
          </>
        )}
        {crossesZero && (
          <ReferenceLine
            y={0}
            stroke="var(--muted-foreground)"
            strokeOpacity={0.4}
            strokeDasharray="4 4"
            label={{
              value: formatAmount(0, chartData[0].currency),
              position: "insideTopLeft",
              fill: "var(--muted-foreground)",
              fontSize: "0.6875rem",
            }}
          />
        )}
      </AreaChart>
    </ChartContainer>
  );
}
