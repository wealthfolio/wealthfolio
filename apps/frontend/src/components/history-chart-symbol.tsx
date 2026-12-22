import { TimePeriod } from "@/lib/types";
import { formatDate } from "@/lib/utils";
import {
  useAmountFormatting,
  useDateFormatting,
  useNumberFormatting,
  HistoryChartMarkerShape,
  type HistoryChartMarkerTone,
  type HistoryChartMarkerVariant,
  type RechartsMarkerShapeProps,
} from "@wealthfolio/ui";
import type { TFunction } from "i18next";
import { useId, useMemo, useState } from "react";
import { useTranslation } from "react-i18next";
import {
  Area,
  AreaChart,
  ReferenceDot,
  ReferenceLine,
  ResponsiveContainer,
  Tooltip,
  XAxis,
  YAxis,
} from "recharts";
import type { MouseHandlerDataParam } from "recharts/types/synchronisation/types";

type SymbolActivityMarkerVariant = Exclude<HistoryChartMarkerVariant, "snapshot">;

export interface HistoryChartActivity {
  variant: SymbolActivityMarkerVariant;
  markerLabel?: string;
  markerTone?: HistoryChartMarkerTone;
  activityType?: string;
  date?: string | Date;
  quantity: string | null;
  unitPrice: string | null;
  id: string;
}

export interface HistoryChartData {
  timestamp: string;
  totalValue: number;
  currency: string;
  activities?: HistoryChartActivity[];
}

export interface HistoryChartActivityMarker {
  id: string;
  point: HistoryChartData;
  variant: SymbolActivityMarkerVariant;
  markerLabel?: string;
  markerTone?: HistoryChartMarkerTone;
}

interface SymbolTooltipProps<
  TPayload = {
    timestamp: string;
    currency: string;
    activities?: HistoryChartActivity[];
  },
> {
  active?: boolean;
  payload?: { value: number; payload: TPayload }[];
}

export default function HistoryChart({
  data,
  interval,
  activityMarkers = [],
  onActivityMarkerClick,
  averageCost,
  isLoss,
  height = 350,
}: {
  data: HistoryChartData[];
  interval?: TimePeriod;
  height?: number;
  activityMarkers?: HistoryChartActivityMarker[];
  onActivityMarkerClick?: (marker: HistoryChartActivityMarker) => void;
  averageCost?: number;
  /** Draw the line in the loss colour; set it from the change the page shows above. */
  isLoss?: boolean;
}) {
  const amountFormatting = useAmountFormatting();
  const fillId = `symbolFill-${useId()}`;
  const [hoveredMarker, setHoveredMarker] = useState(false);
  const plotData = useMemo(() => {
    const points: PlotPoint[] = [];
    let position = 0;
    data.forEach((point) => {
      const time = pointTime(point);
      const previous = points.at(-1);
      if (previous) {
        const gap = time - previous.time;
        position += plotGap(gap);
        // Across missing history, hold the last price until the day before this one, as
        // valuations carry it forward; the tooltip there shows that price and its date.
        if (gap > CLOSED_MARKET_GAP_MS) {
          points.push({
            ...previous,
            activities: undefined,
            position: position - DAY_MS,
            held: true,
          });
        }
      }
      points.push({ ...point, time, position });
    });
    return points;
  }, [data]);
  const positionByTime = useMemo(
    () =>
      new Map(plotData.filter(({ held }) => !held).map(({ time, position }) => [time, position])),
    [plotData],
  );
  const markerByPosition = useMemo(() => {
    const markers = new Map<number, HistoryChartActivityMarker>();
    for (const marker of activityMarkers) {
      const position = positionByTime.get(pointTime(marker.point));
      if (position !== undefined) markers.set(position, marker);
    }
    return markers;
  }, [activityMarkers, positionByTime]);
  const color = isLoss ? "var(--loss)" : "var(--gain)";
  // Room for the markers' half that would fall outside the chart at its edges.
  const markerInset = activityMarkers.length > 0 ? MARKER_RADIUS : 0;

  const handleChartMove = (chartState: MouseHandlerDataParam) => {
    if (!onActivityMarkerClick || chartState.activeLabel == null) {
      setHoveredMarker(false);
      return;
    }

    setHoveredMarker(markerByPosition.has(Number(chartState.activeLabel)));
  };

  return (
    <div className="relative flex h-full flex-col">
      <div className="grow">
        <ResponsiveContainer width="100%" height="100%" minHeight={height}>
          <AreaChart
            data={plotData}
            stackOffset="sign"
            style={{
              cursor: onActivityMarkerClick && hoveredMarker ? "pointer" : undefined,
            }}
            margin={{
              top: markerInset,
              right: markerInset,
              left: markerInset,
              bottom: 0,
            }}
            onMouseMove={handleChartMove}
            onMouseLeave={() => setHoveredMarker(false)}
            onClick={(chartState) => {
              if (!onActivityMarkerClick || chartState?.activeLabel == null) return;
              const marker = markerByPosition.get(Number(chartState.activeLabel));
              if (marker) {
                onActivityMarkerClick(marker);
              }
            }}
          >
            <defs>
              <linearGradient id={fillId} x1="0" y1="0" x2="0" y2="1">
                <stop offset="5%" stopColor={color} stopOpacity={0.2} />
                <stop offset="95%" stopColor={color} stopOpacity={0.1} />
              </linearGradient>
            </defs>
            <Tooltip
              content={(props) => <SymbolToolTip {...(props as unknown as SymbolTooltipProps)} />}
              // Callers overlay IntervalSelector (z-30) on the chart's bottom edge.
              wrapperStyle={{ pointerEvents: "none", zIndex: 40 }}
            />
            {interval !== "ALL" && interval !== "1Y" ? (
              <YAxis hide={true} type="number" domain={["auto", "auto"]} />
            ) : null}
            {/* A time axis, without the days markets are closed (see plotGap): prices can be
                monthly for years and then daily, and must not be spread evenly by count. */}
            <XAxis hide dataKey="position" type="number" domain={["dataMin", "dataMax"]} />
            <Area
              animationDuration={300}
              animationEasing="ease-out"
              connectNulls={true}
              type="linear"
              dataKey="totalValue"
              stroke={color}
              strokeLinejoin="round"
              fillOpacity={1}
              fill={`url(#${fillId})`}
            />
            {averageCost != null && averageCost > 0 && (
              <ReferenceLine
                y={averageCost}
                stroke="var(--foreground)"
                strokeDasharray="4 3"
                strokeWidth={1}
                ifOverflow="extendDomain"
                label={{
                  value: amountFormatting.formatPrice(averageCost, data[0]?.currency ?? "", false),
                  position: "insideBottomLeft",
                  fill: "var(--foreground)",
                  fontSize: "0.6875rem",
                }}
              />
            )}
            {activityMarkers.map((marker) => {
              return (
                <ReferenceDot
                  r={MARKER_RADIUS}
                  key={marker.id}
                  shape={(props: RechartsMarkerShapeProps) => (
                    <HistoryChartMarkerShape
                      {...props}
                      variant={marker.variant}
                      label={marker.markerLabel}
                      tone={marker.markerTone}
                    />
                  )}
                  x={positionByTime.get(pointTime(marker.point))}
                  y={marker.point.totalValue}
                />
              );
            })}
          </AreaChart>
        </ResponsiveContainer>
      </div>
    </div>
  );
}

function pointTime(point: Pick<HistoryChartData, "timestamp">) {
  return new Date(point.timestamp).getTime();
}

const DAY_MS = 24 * 60 * 60 * 1000;
// Up to four days between prices is markets being closed (a weekend, a holiday, a long
// weekend); the half day covers prices stamped at different times of day.
const CLOSED_MARKET_GAP_MS = 4.5 * DAY_MS;
const MARKER_RADIUS = 10;

type PlotPoint = HistoryChartData & { time: number; position: number; held?: boolean };

/**
 * The width a gap between two prices takes on the chart. Days markets are closed take one
 * day, as on most price charts. Longer gaps are missing history and keep their length.
 */
function plotGap(gap: number) {
  return gap <= CLOSED_MARKET_GAP_MS ? DAY_MS : gap;
}

function SymbolToolTip({ active, payload }: SymbolTooltipProps) {
  const amountFormatting = useAmountFormatting();
  const numberFormatting = useNumberFormatting();
  const dateFormatting = useDateFormatting();

  const { t } = useTranslation();
  if (!active || !payload?.length) {
    return null;
  }
  const data = payload[0].payload;
  return (
    <div className="bg-popover pointer-events-none grid grid-cols-1 gap-1.5 rounded-md border p-2 shadow-md">
      <p className="text-muted-foreground text-xs">{formatDate(data.timestamp, dateFormatting)}</p>

      <p className="text-base font-bold">
        {amountFormatting.formatPrice(payload[0].value, data.currency, false)}
      </p>

      {data.activities && data.activities.length > 0 && (
        <>
          <div className="border-border border-t" />
          {data.activities.map((act) => {
            const tone = act.markerTone ?? markerToneForVariant(act.variant);
            const markerClass = markerTextClass(tone);
            const dotClass = markerDotClass(tone);
            const label =
              act.variant === "buy"
                ? t("common:component.activity_bought")
                : act.variant === "sell"
                  ? t("common:component.activity_sold")
                  : formatActivityType(act.activityType, t);
            const hasPriceDetails = Boolean(act.quantity && act.unitPrice);
            return (
              <div key={act.id} className="flex items-center justify-between space-x-2">
                <div className="flex items-center space-x-1.5">
                  <span className={`block h-2.5 w-2.5 rounded-full ${dotClass}`} />
                  <span className={`text-sm font-medium ${markerClass}`}>{label}</span>
                </div>
                {hasPriceDetails && (
                  <span className="text-muted-foreground text-sm tabular-nums">
                    {t("common:component.activity_quantity_at_price", {
                      quantity: numberFormatting.formatQuantity(parseFloat(act.quantity || "0")),
                      price: amountFormatting.formatPrice(
                        parseFloat(act.unitPrice || "0"),
                        data.currency,
                        false,
                      ),
                    })}
                  </span>
                )}
              </div>
            );
          })}
        </>
      )}
    </div>
  );
}

function markerToneForVariant(variant: SymbolActivityMarkerVariant): HistoryChartMarkerTone {
  if (variant === "buy") return "success";
  if (variant === "sell") return "destructive";
  if (variant === "split") return "warning";
  return "default";
}

function markerTextClass(tone: HistoryChartMarkerTone) {
  switch (tone) {
    case "success":
      return "text-success";
    case "destructive":
      return "text-destructive";
    case "secondary":
      return "text-secondary-foreground";
    case "warning":
      return "text-warning";
    case "info":
      return "text-info";
    default:
      return "text-primary";
  }
}

function markerDotClass(tone: HistoryChartMarkerTone) {
  switch (tone) {
    case "success":
      return "bg-success";
    case "destructive":
      return "bg-destructive";
    case "secondary":
      return "bg-secondary";
    case "warning":
      return "bg-warning";
    case "info":
      return "bg-info";
    default:
      return "bg-primary";
  }
}

function formatActivityType(activityType: string | undefined, t: TFunction) {
  if (!activityType) return t("common:component.activity_generic");
  return activityType
    .toLowerCase()
    .split("_")
    .map((part) => part.charAt(0).toUpperCase() + part.slice(1))
    .join(" ");
}
