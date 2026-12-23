import type React from "react";
import type { ComponentProps } from "react";
import { useMemo, useState } from "react";
import { Cell, Pie, PieChart, Sector, type PieSectorShapeProps } from "recharts";
import type { NameType, Payload, ValueType } from "recharts/types/component/DefaultTooltipContent";
import { useBalancePrivacy } from "../../hooks/use-balance-privacy";
import { useAmountFormatting, useNumberFormatting } from "../formatting-provider";
import { AmountDisplay } from "../financial/amount-display";
import { ChartContainer, ChartTooltip, ChartTooltipContent } from "../ui/chart";
import { Tooltip, TooltipContent, TooltipProvider, TooltipTrigger } from "../ui/tooltip";

// The theme's first seven chart colours, then the same seven again mixed halfway
// toward the card, round after round: a long tail stays coloured but reads as
// the rest, and isn't mistaken for the leading slices.
const COLORS = [
  "var(--chart-1)",
  "var(--chart-2)",
  "var(--chart-3)",
  "var(--chart-4)",
  "var(--chart-5)",
  "var(--chart-6)",
  "var(--chart-7)",
];

/** Colour for the item at `index` of a composition (donut slice, strip segment, list
 * swatch), so an item keeps its colour across views: the theme's first seven chart
 * colours, then the same seven mixed halfway toward the card. */
export function chartSliceColor(index: number): string {
  const color = COLORS[index % COLORS.length];
  return index < COLORS.length ? color : `color-mix(in oklab, ${color} 50%, var(--card))`;
}

// A 1 px edge, the slice's colour 15% toward the text colour, sets each slice off
// the card, the pale tail included.
function sliceEdge(index: number): string {
  return `color-mix(in oklab, ${chartSliceColor(index)} 85%, var(--foreground))`;
}

const PADDING_ANGLE = 4;
// The most of a slice its gaps may take, so that a sliver stays visible.
const MAX_GAP_SHARE = 0.35;
const ANGLE_EPSILON = 1e-6;
const CORNER_RADIUS = 6;
const ACTIVE_RING_TRIM_ANGLE = 1;

interface ChartCenterLabelProps {
  activeData: { name: string; value: number; currency: string } | undefined;
  totalValue: number;
  isBalanceHidden: boolean;
}

const ChartCenterLabel: React.FC<ChartCenterLabelProps> = ({ activeData, totalValue, isBalanceHidden }) => {
  const { formatCompactAmount } = useAmountFormatting();
  const { formatPercent } = useNumberFormatting();
  if (!activeData) {
    return null;
  }

  const percent = totalValue > 0 ? activeData.value / totalValue : 0;
  const compactValue = isBalanceHidden ? "••••" : formatCompactAmount(activeData.value, activeData.currency);

  return (
    <TooltipProvider>
      <div className="pointer-events-auto absolute top-27 left-1/2 -translate-x-1/2 -translate-y-1/2 text-center">
        <p className="text-muted-foreground text-xs font-medium">{activeData.name}</p>
        <Tooltip>
          <TooltipTrigger delay={100} render={<p className="text-foreground cursor-default text-xs font-bold" />}>
            {compactValue}
          </TooltipTrigger>
          <TooltipContent side="bottom" className="text-center">
            <AmountDisplay value={activeData.value} currency={activeData.currency} isHidden={isBalanceHidden} />
          </TooltipContent>
        </Tooltip>
        <p className="text-muted-foreground text-xs">({formatPercent(percent)})</p>
      </div>
    </TooltipProvider>
  );
};

interface DonutChartProps {
  data: { name: string; value: number; currency: string }[];
  activeIndex: number;
  onSectionClick?: (data: { name: string; value: number; currency: string }, index: number) => void;
  startAngle?: number;
  endAngle?: number;
  displayTooltip?: boolean;
}

/** Cuts the gaps between slices out of the slices themselves. Recharts' `paddingAngle`
 * takes them off the arc before sharing it out, so with a dozen slices one worth 55%
 * is drawn as less than half. The outer ends of an open arc have no neighbour and stay. */
function withGaps<T extends { startAngle?: number; endAngle?: number }>(
  sector: T,
  arcStart: number,
  arcEnd: number,
): T {
  const { startAngle, endAngle } = sector;
  if (typeof startAngle !== "number" || typeof endAngle !== "number") return sector;

  // Recharts draws at most one full circle.
  const arcSpan = Math.min(Math.abs(arcEnd - arcStart), 360);
  const isClosed = arcSpan === 360;
  const span = Math.abs(endAngle - startAngle);
  const isWhole = Math.abs(span - arcSpan) < ANGLE_EPSILON;
  if (isWhole) return sector;

  const trim = (Math.sign(endAngle - startAngle) * Math.min(PADDING_ANGLE, span * MAX_GAP_SHARE)) / 2;
  const hasNeighbour = (angle: number, arcLimit: number) => isClosed || Math.abs(angle - arcLimit) > ANGLE_EPSILON;
  return {
    ...sector,
    startAngle: hasNeighbour(startAngle, arcStart) ? startAngle + trim : startAngle,
    endAngle: hasNeighbour(endAngle, arcEnd) ? endAngle - trim : endAngle,
  };
}

function renderActiveSector(props: PieSectorShapeProps) {
  const { cx, cy, innerRadius, outerRadius, startAngle, endAngle, fill } = props;
  if (
    typeof cx !== "number" ||
    typeof cy !== "number" ||
    typeof innerRadius !== "number" ||
    typeof outerRadius !== "number" ||
    typeof startAngle !== "number" ||
    typeof endAngle !== "number"
  ) {
    return <Sector {...props} />;
  }

  const direction = Math.sign(endAngle - startAngle) || 1;
  const angleSpan = Math.abs(endAngle - startAngle);
  const trimAngle = Math.min(ACTIVE_RING_TRIM_ANGLE, Math.max(0, angleSpan / 2 - 0.5));
  const ringGap = Math.max(2, (outerRadius - innerRadius) * 0.1);
  const ringThickness = Math.max(1.5, (outerRadius - innerRadius) * 0.07);

  return (
    <g>
      <Sector {...props} />
      {trimAngle > 0 && (
        <Sector
          cx={cx}
          cy={cy}
          innerRadius={outerRadius + ringGap}
          outerRadius={outerRadius + ringGap + ringThickness}
          startAngle={startAngle + direction * trimAngle}
          endAngle={endAngle - direction * trimAngle}
          fill={fill}
          cornerRadius={0}
        />
      )}
    </g>
  );
}

export const DonutChart: React.FC<DonutChartProps> = ({
  data,
  activeIndex,
  onSectionClick,
  startAngle = 180,
  endAngle = 0,
  displayTooltip = false,
}) => {
  const { isBalanceHidden } = useBalancePrivacy();
  const [hoverIndex, setHoverIndex] = useState<number | null>(null);

  // Hovering points at a slice, not at a position: drop it when the slices change.
  const sliceKey = data.map((item) => item.name).join("|");
  const [renderedSliceKey, setRenderedSliceKey] = useState(sliceKey);
  if (sliceKey !== renderedSliceKey) {
    setRenderedSliceKey(sliceKey);
    setHoverIndex(null);
  }

  const handlePieEnter = (_: unknown, index: number) => {
    setHoverIndex(index);
  };

  const handleMouseLeave = () => {
    setHoverIndex(null);
  };

  const totalValue = useMemo(() => data.reduce((acc, item) => acc + item.value, 0), [data]);
  // Clamp: the selected index outlives the data it was picked from (re-classification,
  // account-scope change, refetch), and an out-of-range index blanks the center label.
  const displayIndex = Math.min(hoverIndex ?? activeIndex, data.length - 1);
  const activeData = data[displayIndex];

  const tooltipFormatter = (
    value: ValueType | undefined,
    name: NameType | undefined,
    entry: Payload<ValueType, NameType>,
  ) => {
    const payload = entry.payload as { currency: string };
    return (
      <div className="flex flex-col">
        <span className="text-muted-foreground text-2xs uppercase">{name}</span>
        <span className="font-bold">
          <AmountDisplay value={Number(value ?? 0)} currency={payload.currency} isHidden={isBalanceHidden} />
        </span>
      </div>
    );
  };

  type PieComponentProps = ComponentProps<typeof Pie>;

  const pieProps = {
    data,
    cy: "80%",
    innerRadius: "110%",
    outerRadius: "140%",
    cornerRadius: CORNER_RADIUS,
    dataKey: "value",
    nameKey: "name",
    onMouseEnter: handlePieEnter,
    onClick: (_data, index, event) => {
      if (onSectionClick && data[index]) {
        event?.stopPropagation?.();
        onSectionClick(data[index], index);
      }
    },
    startAngle,
    endAngle,
    activeIndex: displayIndex,
    shape: (props: PieSectorShapeProps) => <Sector {...withGaps(props, startAngle, endAngle)} />,
    activeShape: (props: PieSectorShapeProps) => renderActiveSector(withGaps(props, startAngle, endAngle)),
    isAnimationActive: false,
  } as PieComponentProps;

  return (
    <div className="relative h-40 w-full p-0">
      <ChartContainer config={{}} className="h-full w-full">
        <PieChart onMouseLeave={handleMouseLeave} margin={{ top: 0, right: 0, bottom: 0, left: 0 }}>
          {displayTooltip && (
            <ChartTooltip
              cursor={{ fill: "var(--muted)", opacity: 0.3 }}
              content={<ChartTooltipContent formatter={tooltipFormatter} hideLabel hideIndicator />}
              position={{ y: 0 }}
            />
          )}
          <Pie {...pieProps}>
            {data.map((_, index) => (
              <Cell
                key={`cell-${index}`}
                fill={chartSliceColor(index)}
                stroke={sliceEdge(index)}
                strokeWidth={1}
                style={{ cursor: onSectionClick ? "pointer" : "default" }}
              />
            ))}
          </Pie>
        </PieChart>
      </ChartContainer>
      <ChartCenterLabel activeData={activeData} totalValue={totalValue} isBalanceHidden={isBalanceHidden} />
    </div>
  );
};
