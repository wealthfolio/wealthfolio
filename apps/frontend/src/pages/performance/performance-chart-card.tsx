import { ExpandablePercent } from "@/components/expandable-percent";
import {
  ANNUALIZED_RETURN_INFO_KEY as annualizedReturnInfo,
  MAX_DRAWDOWN_INFO_KEY as maxDrawdownInfo,
  MetricInfoPopoverBody,
  metricWarningItems,
  SIMPLE_RETURN_INFO_KEY,
  VOLATILITY_INFO_KEY as volatilityInfo,
} from "@/components/metric-display";
import {
  PerformanceChart,
  type PerformanceChartAmounts,
  type PerformanceChartSeries,
} from "@/components/performance-chart";
import type { AccountScope } from "@/lib/types";

import { PERFORMANCE_CHART_COLORS } from "@/components/performance-chart-colors";
import { PORTFOLIO_SCOPE_ID } from "@/lib/constants";
import { performancePeriodPnl, presentedReturn } from "@/lib/performance";
import { returnReasonText, returnViewName, returnViewShortName } from "@/components/return-percent";
import { useIntersectionObserver } from "@/hooks/use-intersection-observer";
import { useReturnMethod } from "@/hooks/use-return-method";
import { DateRange, PerformanceResult, TrackedItem } from "@/lib/types";
import { cn } from "@/lib/utils";
import {
  AlertFeedback,
  Badge,
  Button,
  Card,
  CardContent,
  CardDescription,
  CardHeader,
  CardTitle,
  Carousel,
  CarouselContent,
  CarouselItem,
  GainPercent,
  Icons,
  PercentText,
  Popover,
  PopoverContent,
  PopoverTrigger,
  PrivacyAmount,
  Sheet,
  SheetClose,
  SheetContent,
  SheetDescription,
  SheetHeader,
  SheetTitle,
  useDateFormatting,
  isShortenedPercent,
  useBalancePrivacy,
  useNumberFormatting,
} from "@wealthfolio/ui";
import {
  Empty,
  EmptyHeader,
  EmptyMedia,
  EmptyTitle,
  EmptyDescription,
} from "@wealthfolio/ui/components/ui/empty";
import { useMemo, useState, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { useCalculatePerformanceHistory } from "./hooks/use-performance-data";
import { useValuationSeries } from "./hooks/use-valuation-series";
import {
  chartViewFor,
  comparablePerformanceChartData,
  linesFromSelected,
  seriesValueOn,
} from "./performance-chart-series";
import {
  buildSelectedItemData,
  chartExclusion,
  comparisonNoticeMessage,
  performanceDateRanges,
  performanceItemLabel,
  riskValue,
  valuationExclusion,
  valuationNoticeMessage,
  type ChartExclusion,
  type ChartExclusionKind,
  type StripHelpItem,
} from "./performance-view-model";
import { ComparisonPicker } from "./comparison-picker";
import {
  RatioInfo,
  ratioNoteKey,
  ratioReference,
  RiskDetailSheet,
  RiskRatioValue,
  sameRiskFreeRate,
  useRatioTexts,
} from "./risk-detail-sheet";

// Helper function to sort comparison items (accounts first, then symbols)
export function sortComparisonItems(items: TrackedItem[]): TrackedItem[] {
  return [...items].sort((a, b) => {
    // Sort by type first (accounts before symbols)
    if (a.type !== b.type) {
      return a.type === "account" ? -1 : 1;
    }
    // If same type, maintain original order
    return 0;
  });
}

function MetricValue({
  value,
  className,
  tone = "gain",
  label,
}: {
  value: number | null;
  className?: string;
  tone?: "gain" | "neutral";
  /** Lets a tap on a shortened figure open its digits under this name. */
  label?: string;
}) {
  const { t } = useTranslation();
  if (value == null) {
    return (
      <span className={cn(className, "text-muted-foreground/50 font-normal")}>
        {t("performance:not_available")}
      </span>
    );
  }

  const figure =
    tone === "neutral" ? (
      <span className={cn("text-foreground font-medium", className)}>
        <PercentText value={value} />
      </span>
    ) : (
      <GainPercent value={value} animated={true} className={className} />
    );
  if (!label) return figure;
  return (
    <ExpandablePercent
      value={value}
      label={label}
      signDisplay={tone === "gain" ? "exceptZero" : "auto"}
    >
      {figure}
    </ExpandablePercent>
  );
}

const TILE_CLASS = "bg-muted/40 flex min-w-0 flex-col items-start gap-1.5 rounded-lg px-3 py-2.5";
const TILE_LABEL_CLASS = "text-muted-foreground truncate text-xs font-medium";
const TILE_VALUE_CLASS = "text-lg font-semibold leading-none tabular-nums";

// Phones lead with one large return ("hero") and list the rest in a small row ("mini").
const METRIC_VARIANT_CLASSES = {
  tile: { box: TILE_CLASS, label: TILE_LABEL_CLASS, value: TILE_VALUE_CLASS },
  hero: {
    box: "flex min-w-0 flex-col items-start gap-1.5",
    label: TILE_LABEL_CLASS,
    value: "text-3xl font-semibold leading-none tabular-nums",
  },
  mini: {
    box: "flex min-w-0 flex-col items-start gap-1",
    label: "text-muted-foreground truncate text-2xs font-medium",
    value: "text-sm font-semibold leading-none tabular-nums",
  },
} as const;

/**
 * The mobile reset in globals.css clips every .flex and .grid box, which cut a metric's
 * 44px warning tap area and scrolled it inside the label row. The tile and the phone
 * containers around it opt out.
 */
const METRIC_TAP_AREA_CLASS = "overflow-visible!";

/** One metric in the strip. An unavailable value reads N/A; its reason sits behind the warning. */
function MetricTile({
  label,
  value,
  tone = "gain",
  infoText,
  warningText,
  boldTerms,
  variant = "tile",
  onOpenDetails,
  className,
}: {
  label: string;
  value: number | null;
  tone?: "gain" | "neutral";
  infoText: string;
  warningText?: string | string[];
  boldTerms?: string[];
  variant?: keyof typeof METRIC_VARIANT_CLASSES;
  /** Makes the whole tile open a details panel. */
  onOpenDetails?: () => void;
  className?: string;
}) {
  const { t } = useTranslation();
  const warningItems = metricWarningItems(warningText);
  const classes = METRIC_VARIANT_CLASSES[variant];

  return (
    <div
      className={cn(
        classes.box,
        METRIC_TAP_AREA_CLASS,
        onOpenDetails &&
          "group has-[[data-tile-open]:focus-visible]:ring-ring relative has-[[data-tile-open]:focus-visible]:ring-2",
        onOpenDetails && variant === "tile" && "hover:bg-muted/70",
        className,
      )}
    >
      <div className={cn("flex max-w-full items-center gap-1", METRIC_TAP_AREA_CLASS)}>
        {onOpenDetails ? (
          // Stretched over the tile with ::after, above the animated value, which
          // isolates its own stacking context. The warning button, at z-20, stays
          // above it and above the next tile's, which its tap area can reach.
          <button
            type="button"
            data-tile-open=""
            onClick={onOpenDetails}
            aria-haspopup="dialog"
            className={cn(
              classes.label,
              "cursor-pointer outline-none after:absolute after:inset-0 after:z-10 after:content-['']",
            )}
          >
            {label}
          </button>
        ) : (
          <span className={classes.label}>{label}</span>
        )}
        {warningItems.length > 0 && (
          <Popover>
            <PopoverTrigger
              render={
                <Button
                  variant="ghost"
                  size="icon-xs"
                  // Stays 16px on touch so the label row keeps its height; the variant's
                  // ::after, grown to 44px here, is the tap area.
                  className="text-warning hover:text-warning z-20 size-4 shrink-0 rounded-full p-0 max-lg:size-4 max-lg:after:-inset-[0.9375rem] pointer-coarse:size-4 pointer-coarse:after:-inset-[0.9375rem]"
                />
              }
            >
              <Icons.AlertTriangle className="h-3 w-3" />
              <span className="sr-only">
                {t("common:component.calculation_note_for", { label })}
              </span>
            </PopoverTrigger>
            <PopoverContent
              className="w-[34rem] max-w-[calc(100vw-2rem)] p-0 text-sm"
              side="bottom"
              align="start"
            >
              <MetricInfoPopoverBody
                infoText={infoText}
                warningItems={warningItems}
                boldTerms={boldTerms}
              />
            </PopoverContent>
          </Popover>
        )}
        {onOpenDetails && (
          <Icons.ChevronRight
            aria-hidden
            className="text-muted-foreground/60 group-hover:text-muted-foreground h-3 w-3 shrink-0 rtl:rotate-180"
          />
        )}
      </div>
      {/* A shortened figure opens its full digits; a tile with a details panel keeps that tap. */}
      {value != null && !onOpenDetails ? (
        <ExpandablePercent
          value={value}
          label={label}
          info={infoText}
          signDisplay={tone === "gain" ? "exceptZero" : "auto"}
        >
          <MetricValue value={value} tone={tone} className={classes.value} />
        </ExpandablePercent>
      ) : (
        <MetricValue value={value} tone={tone} className={classes.value} />
      )}
    </div>
  );
}

function StripHelpPopover({ items }: { items: StripHelpItem[] }) {
  const { t } = useTranslation();
  return (
    <Popover>
      <PopoverTrigger
        render={
          <Button
            variant="ghost"
            size="icon"
            className="text-muted-foreground hover:text-foreground h-6 w-6 rounded-full"
            aria-label={t("performance:help.aria_label")}
          />
        }
      >
        <Icons.Info className="h-3.5 w-3.5" />
      </PopoverTrigger>
      <PopoverContent className="w-[34rem] max-w-[calc(100vw-2rem)] p-0" side="bottom" align="end">
        <div className="space-y-4 p-5">
          <div>
            <div className="text-sm font-semibold">{t("performance:help.title")}</div>
            <div className="text-muted-foreground mt-1 text-xs">
              {t("performance:help.description")}
            </div>
          </div>
          <div className="space-y-3">
            {items.map((item) => {
              const warnings = Array.from(
                new Set(
                  (Array.isArray(item.warningText)
                    ? item.warningText
                    : item.warningText
                      ? [item.warningText]
                      : []
                  )
                    .map((warning) => warning.trim())
                    .filter(Boolean),
                ),
              );
              return (
                <div
                  key={item.label}
                  className="border-border/60 border-t pt-3 first:border-t-0 first:pt-0"
                >
                  <div className="text-xs font-semibold">{item.label}</div>
                  <p className="text-muted-foreground mt-1 text-xs leading-relaxed">
                    {item.infoText}
                  </p>
                  {warnings.length > 0 && (
                    <div className="mt-2 space-y-1">
                      {warnings.map((warning) => (
                        <div key={warning} className="text-warning text-xs leading-relaxed">
                          {warning}
                        </div>
                      ))}
                    </div>
                  )}
                </div>
              );
            })}
          </div>
        </div>
      </PopoverContent>
    </Popover>
  );
}

interface AttributionRow {
  label: string;
  value: number;
  description: string;
}

interface SelectedItemPlotState {
  isPlotted: boolean;
  reason?: string;
  reasonKind?: ChartExclusionKind;
}

const PLOTTED_ITEM_STATE: SelectedItemPlotState = { isPlotted: true };
const NO_ITEMS: TrackedItem[] = [];
export const PERFORMANCE_HIDDEN_DATE_RANGES = ["1D"] as const;

function amountTone(value: number): string {
  if (value < 0) return "text-loss";
  if (value > 0) return "text-gain";
  return "text-muted-foreground";
}

function AttributionAmount({
  value,
  currency,
  className,
  tone = "semantic",
}: {
  value: number;
  currency: string;
  className?: string;
  tone?: "semantic" | "neutral";
}) {
  return (
    <PrivacyAmount
      value={value}
      currency={currency}
      className={cn(
        "whitespace-nowrap tabular-nums",
        tone === "semantic"
          ? amountTone(value)
          : value === 0
            ? "text-muted-foreground"
            : "text-foreground",
        className,
      )}
    />
  );
}

function AttributionRows({
  rows,
  currency,
  amountTone = "semantic",
}: {
  rows: AttributionRow[];
  currency: string;
  amountTone?: "semantic" | "neutral";
}) {
  return (
    <div className="border-border/60 divide-border/60 divide-y divide-dashed border-y">
      {rows.map((row) => (
        <div key={row.label} className="flex items-start justify-between gap-4 py-3.5">
          <div className="min-w-0">
            <div className="text-sm font-medium">{row.label}</div>
            <div className="text-muted-foreground mt-1 text-xs">{row.description}</div>
          </div>
          <AttributionAmount
            value={row.value}
            currency={currency}
            tone={amountTone}
            className="text-sm font-medium"
          />
        </div>
      ))}
    </div>
  );
}

function AttributionDetailMetric({
  result,
  itemName,
  dateRangeLabel,
  isMobile,
  label,
  warnings,
  warningTerms,
  inline = false,
}: {
  result: PerformanceResult | null;
  itemName?: string;
  dateRangeLabel: string;
  isMobile: boolean;
  label?: string;
  warnings: string[];
  warningTerms: string[];
  /** A one-line link under the phone's main return, instead of a tile. */
  inline?: boolean;
}) {
  const { t } = useTranslation();
  const [isOpen, setIsOpen] = useState(false);
  const resolvedLabel = label ?? t("performance:attribution.period_gain_loss");
  if (!result) return null;
  // A symbol has no attributed gain: its summary amount is unavailable.
  const periodPnl = performancePeriodPnl(result);
  if (periodPnl == null) return null;
  // A missing mixed-scope return series does not make attributed P&L incomplete.
  // Keep that warning with the return metric, alongside the existing IRR filter.
  const attributionWarnings = warnings.filter(
    (warning) => !warning.startsWith("Return series unavailable for "),
  );
  const isPartial = result.summary?.quality === "partial" && attributionWarnings.length > 0;

  const currency = result.scope.currency;
  const driverRows: AttributionRow[] = [
    {
      label: t("performance:attribution.unrealized_pnl"),
      value: Number(result.attribution.unrealizedPnlChange),
      description: t("performance:attribution.unrealized_pnl_desc"),
    },
    {
      label: t("performance:attribution.realized_pnl"),
      value: Number(result.attribution.realizedPnl),
      description: t("performance:attribution.realized_pnl_desc"),
    },
    {
      label: t("performance:attribution.income"),
      value: Number(result.attribution.income),
      description: t("performance:attribution.income_desc"),
    },
    {
      label: t("performance:attribution.fx_effect"),
      value: Number(result.attribution.fxEffect),
      description: t("performance:attribution.fx_effect_desc"),
    },
    {
      label: t("performance:attribution.fees"),
      value: -Number(result.attribution.fees),
      description: t("performance:attribution.fees_desc"),
    },
    {
      label: t("performance:attribution.taxes"),
      value: -Number(result.attribution.taxes),
      description: t("performance:attribution.taxes_desc"),
    },
  ];
  const flowRows: AttributionRow[] = [
    {
      label: t("performance:attribution.contributions"),
      value: Number(result.attribution.contributions),
      description: t("performance:attribution.contributions_desc"),
    },
    {
      label: t("performance:attribution.distributions"),
      value: -Number(result.attribution.distributions),
      description: t("performance:attribution.distributions_desc"),
    },
  ];

  return (
    <Sheet open={isOpen} onOpenChange={setIsOpen}>
      {inline ? (
        <Button
          type="button"
          variant="ghost"
          className="group h-auto min-h-0 gap-1.5 px-0 py-0.5 font-normal hover:bg-transparent has-[>svg]:px-0 max-lg:min-h-0 pointer-coarse:min-h-0"
          onClick={() => setIsOpen(true)}
        >
          <AttributionAmount
            value={periodPnl}
            currency={currency}
            className="text-sm font-medium"
          />
          <span className="text-muted-foreground text-xs">{resolvedLabel}</span>
          {isPartial && (
            <Badge variant="warning-subtle" className="text-2xs">
              {t("performance:attribution.partial_data")}
            </Badge>
          )}
          <Icons.ChevronRight className="text-muted-foreground h-3.5 w-3.5 shrink-0 rtl:rotate-180" />
        </Button>
      ) : (
        <Button
          type="button"
          variant="ghost"
          // The button's own centring and border would sit its content lower than the other tiles.
          className={cn(
            TILE_CLASS,
            "hover:bg-muted/70 group h-auto w-full justify-start border-0 text-start font-normal",
          )}
          onClick={() => setIsOpen(true)}
        >
          <span className={TILE_LABEL_CLASS}>{resolvedLabel}</span>
          <span className="flex max-w-full flex-wrap items-center gap-1">
            <AttributionAmount value={periodPnl} currency={currency} className={TILE_VALUE_CLASS} />
            {isPartial && (
              <Badge variant="warning-subtle" className="text-2xs">
                {t("performance:attribution.partial_data")}
              </Badge>
            )}
            <Icons.ChevronRight className="text-muted-foreground/60 group-hover:text-muted-foreground h-3.5 w-3.5 shrink-0 transition-all group-hover:translate-x-0.5 rtl:rotate-180 rtl:group-hover:-translate-x-0.5" />
          </span>
        </Button>
      )}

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
              <SheetTitle className="text-xl">{t("performance:attribution.title")}</SheetTitle>
              <SheetDescription className="truncate">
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
              <span className="sr-only">{t("performance:attribution.close")}</span>
            </SheetClose>
          </div>
          <div className="pt-3">
            <div className="text-muted-foreground text-xs font-medium tracking-wide uppercase">
              {t("performance:attribution.period_gain_loss_lower")}
            </div>
            <div className="mt-2 flex flex-wrap items-center gap-2">
              <AttributionAmount
                value={periodPnl}
                currency={currency}
                className="text-xl leading-tight font-semibold"
              />
              {isPartial && (
                <Badge variant="warning-subtle">{t("performance:attribution.partial_data")}</Badge>
              )}
            </div>
          </div>
        </SheetHeader>
        <div className="min-h-0 flex-1 overflow-y-auto px-6 py-2">
          {isPartial && (
            <div
              role="note"
              aria-label={t("performance:attribution.partial_data")}
              className="py-3.5"
            >
              <MetricInfoPopoverBody
                infoText={t("performance:attribution.gain_loss_info")}
                warningItems={metricWarningItems(attributionWarnings)}
                boldTerms={warningTerms}
              />
            </div>
          )}
          <div className="py-3.5">
            <div className="text-muted-foreground mb-3 text-xs font-medium tracking-wide uppercase">
              {t("performance:attribution.performance_drivers")}
            </div>
            <AttributionRows rows={driverRows} currency={currency} />
          </div>

          <div className="py-3.5">
            <div className="text-muted-foreground mb-3 text-xs font-medium tracking-wide uppercase">
              {t("performance:attribution.cash_flows")}
            </div>
            <AttributionRows rows={flowRows} currency={currency} amountTone="neutral" />
          </div>
        </div>
        <div className="border-border bg-background flex items-center justify-between gap-4 border-t px-6 py-4">
          <div className="text-xs font-medium tracking-wide uppercase">
            {t("performance:attribution.total_gain_loss")}
          </div>
          <AttributionAmount
            value={periodPnl}
            currency={currency}
            className="text-base font-semibold"
          />
        </div>
      </SheetContent>
    </Sheet>
  );
}

function PerformanceContent({
  chartData,
  amounts,
  emptyChartReason,
  isLoading,
  hasErrors,
  errorMessages,
  isMobile,
  showEndLabel,
  onScrub,
}: {
  chartData: PerformanceChartSeries[] | undefined;
  amounts?: PerformanceChartAmounts;
  /** Why the selected item draws no line, when it has a return. */
  emptyChartReason: string | null;
  isLoading: boolean;
  hasErrors: boolean;
  errorMessages: string[];
  isMobile: boolean;
  showEndLabel: boolean;
  onScrub: (date: string | null) => void;
}) {
  const { t } = useTranslation();
  return (
    <div className="relative flex h-full w-full flex-col">
      {chartData && chartData.length > 0 && (
        <div className="min-h-0 w-full flex-1">
          <PerformanceChart
            data={chartData}
            amounts={amounts}
            compact={isMobile}
            showEndLabel={showEndLabel}
            onScrub={onScrub}
          />
        </div>
      )}

      {!chartData?.length && !isLoading && !hasErrors && (
        <Empty className="mx-auto flex max-w-105 items-center justify-center">
          <EmptyHeader>
            <EmptyMedia variant="icon">{<Icons.BarChart className="size-10" />}</EmptyMedia>
            <EmptyTitle>{t("performance:empty.title")}</EmptyTitle>
            <EmptyDescription>
              {emptyChartReason ?? t("performance:empty.description")}
            </EmptyDescription>
          </EmptyHeader>
        </Empty>
      )}

      {/* Modern horizontal loader with improved UX */}
      {isLoading && (
        <div className="pointer-events-none absolute inset-0 flex flex-col items-center justify-center">
          <div className="animate-subtle-pulse absolute inset-0 border-2 border-transparent">
            <div className="animate-progress-border bg-primary absolute start-0 top-0 h-[2px] rtl:-scale-x-100"></div>
          </div>
          <div className="absolute end-4 bottom-4">
            <div className="bg-background/80 rounded-md border px-3 py-1.5 shadow-sm backdrop-blur-sm">
              <p className="text-muted-foreground flex items-center text-xs font-medium">
                <span className="bg-primary me-2 inline-block h-2 w-2 animate-pulse rounded-full"></span>
                {t("performance:calculating")}
              </p>
            </div>
          </div>
        </div>
      )}

      {/* Error display using AlertFeedback component */}
      {hasErrors && (
        <div className="w-full">
          <AlertFeedback title={t("performance:error_calculating")} variant="error">
            <div>
              {errorMessages.map((error, index) => (
                <p key={index} className="text-sm">
                  {error}
                </p>
              ))}
            </div>
            <div className="mt-4 flex justify-end">
              <Button size="sm" onClick={() => window.location.reload()} variant="default">
                {t("performance:retry")}
              </Button>
            </div>
          </AlertFeedback>
        </div>
      )}
    </div>
  );
}

const SelectedItemBadge = ({
  item,
  isSelected,
  isPlotted,
  isHidden = false,
  plotReason,
  contextLabel,
  onSelect,
  onDelete,
  color,
}: {
  item: TrackedItem;
  isSelected: boolean;
  isPlotted: boolean;
  /** Kept in the comparison but left off the chart. */
  isHidden?: boolean;
  plotReason?: string;
  contextLabel?: string;
  onSelect: () => void;
  onDelete: (e: React.MouseEvent) => void;
  color?: string;
}) => {
  const { t } = useTranslation();
  const label = performanceItemLabel(item, t);
  return (
    <Badge
      className={cn(
        "text-foreground group relative cursor-pointer rounded-md border px-2.5 py-1.5 shadow-sm transition-all sm:px-3",
        "hover:bg-accent/80 hover:shadow-md",
        "has-[[data-badge-select]:focus-visible]:ring-ring has-[[data-badge-select]:focus-visible]:ring-2 has-[[data-badge-select]:focus-visible]:ring-offset-2",
        !isPlotted &&
          "text-muted-foreground bg-muted/30 hover:bg-muted/50 border-dashed shadow-none hover:shadow-sm",
        isSelected && "bg-warning-subtle hover:bg-warning-subtle/70",
        isHidden && "opacity-60",
      )}
      variant="secondary"
      title={plotReason}
    >
      {/* The select button stretches over the whole badge with ::after; the
          remove button sits beside it rather than inside another control. */}
      <button
        type="button"
        data-badge-select=""
        onClick={onSelect}
        aria-pressed={isSelected}
        className="flex cursor-pointer items-center space-x-2 outline-none after:absolute after:inset-0 after:content-[''] sm:space-x-3"
      >
        <div
          className={cn(
            "h-3 w-1 rounded-full sm:h-4",
            !isPlotted
              ? "bg-muted-foreground/35"
              : color
                ? "transition-opacity group-hover:opacity-80"
                : item.type === "account"
                  ? "bg-muted-foreground group-hover:bg-foreground transition-colors"
                  : "bg-warning group-hover:bg-warning transition-colors",
          )}
          style={isPlotted && color ? { backgroundColor: color } : undefined}
        />
        <span className="group-hover:text-foreground max-w-40 truncate text-xs font-medium transition-colors sm:text-sm">
          {label}
        </span>
        {!isPlotted && (
          <span className="bg-background/70 text-muted-foreground text-2xs rounded px-1.5 py-0.5 font-medium">
            {t("performance:not_plotted")}
          </span>
        )}
        {isPlotted && contextLabel && (
          <span className="bg-background/70 text-muted-foreground text-2xs rounded px-1.5 py-0.5 font-medium">
            {contextLabel}
          </span>
        )}
      </button>
      <Button
        variant="ghost"
        size="icon-xs"
        className={cn(
          // Desktop size on touch too; the variant's ::after keeps a larger tap area.
          "relative ms-2 size-5 transition-all duration-150 max-lg:size-5 max-lg:after:-inset-3 pointer-coarse:size-5 pointer-coarse:after:-inset-3",
          "hover:bg-destructive-subtle hover:text-destructive-subtle-foreground hover:scale-110",
          "focus-visible:ring-destructive/50 focus-visible:ring-2",
        )}
        onClick={onDelete}
        aria-label={t("performance:remove_item", { name: label })}
      >
        <Icons.Close className="h-3 w-3 sm:h-3.5 sm:w-3.5" />
      </Button>
    </Badge>
  );
};

interface ComparedSeriesRow {
  item: TrackedItem;
  result: PerformanceResult | null;
  color?: string;
  isPlotted: boolean;
  isActive: boolean;
  isHidden: boolean;
}

const SERIES_TABLE_FOLDED_ROWS = 5;

/** One row per compared item, so their figures sit side by side under the chart. */
function ComparedSeriesTable({
  rows,
  onSelect,
  onToggleHidden,
  scrubValues,
  benchmarkReplayScopeName,
  valuation,
}: {
  rows: ComparedSeriesRow[];
  onSelect: (item: TrackedItem) => void;
  onToggleHidden: (id: string) => void;
  /** While a finger is on the chart: each drawn series' value on that date. */
  scrubValues?: Map<string, number> | null;
  /** Named scope replayed into benchmarks when comparing multiple accounts in MWR mode. */
  benchmarkReplayScopeName?: string;
  /** Lists each item's value in place of its return. */
  valuation?: { currency: string | undefined; endValues: Map<string, number> };
}) {
  const { t } = useTranslation();
  const { returnView } = useReturnMethod();
  const [isExpanded, setIsExpanded] = useState(false);
  const canFold = rows.length > SERIES_TABLE_FOLDED_ROWS + 1;
  const shownRows = canFold && !isExpanded ? rows.slice(0, SERIES_TABLE_FOLDED_ROWS) : rows;
  const headClass = "text-muted-foreground px-2 py-2 text-end text-xs font-medium";
  const cellClass = "px-2 py-2 text-end text-sm tabular-nums";
  // The column names the rate the lines were measured against.
  const ratioResult = ratioReference(rows);
  const ratioTexts = useRatioTexts(ratioResult);

  return (
    <div>
      <table className="w-full table-fixed border-collapse">
        <caption className="sr-only">{t("performance:series_table.label")}</caption>
        <thead>
          <tr className="border-border/70 border-b">
            <th scope="col" className={cn(headClass, "w-auto text-start")}>
              {t("performance:series_table.name")}
            </th>
            <th scope="col" className={cn(headClass, valuation ? "w-36" : "w-24")}>
              {valuation ? t("common:value") : t("performance:metric.return")}
            </th>
            <th scope="col" className={cn(headClass, "hidden w-24 sm:table-cell")}>
              {t("performance:metric.volatility")}
            </th>
            <th scope="col" className={cn(headClass, "hidden w-28 sm:table-cell")}>
              {t("performance:metric.max_drawdown_short")}
            </th>
            <th scope="col" className={cn(headClass, "hidden w-20 md:table-cell")}>
              <span className="inline-flex items-center gap-1">
                {t("performance:risk.sharpe")}
                <RatioInfo label={t("performance:risk.sharpe")}>
                  <p>{ratioTexts.sharpeInfo}</p>
                  <p className="text-muted-foreground">{t("performance:risk.note")}</p>
                </RatioInfo>
              </span>
            </th>
            <td aria-hidden className="w-11" />
          </tr>
        </thead>
        <tbody>
          {shownRows.map((row) => {
            const label = performanceItemLabel(row.item, t);
            const rowReturn = presentedReturn(row.result, returnView);
            const returnValue = scrubValues
              ? (scrubValues.get(row.item.id) ?? null)
              : (rowReturn?.value ?? null);
            const amount = (scrubValues ?? valuation?.endValues)?.get(row.item.id) ?? null;
            const muted = !row.isPlotted || row.isHidden;
            // A line still showing a result read before the rate changed has
            // no Sharpe, nor a reason for one, under the rate the column names.
            const comparable = sameRiskFreeRate(row.result, ratioResult);
            const sharpe = comparable ? row.result?.risk.sharpeRatio : null;
            const sharpeReasonKey =
              comparable && row.result?.risk.sharpeRatio == null
                ? ratioNoteKey(row.result?.risk.sharpeUnavailableReason, row.result)
                : undefined;
            return (
              <tr
                key={row.item.id}
                className={cn(
                  "border-border/50 border-b last:border-b-0",
                  row.isActive && "bg-muted/40",
                )}
              >
                <td className="min-w-0 px-2 py-1.5">
                  <button
                    type="button"
                    onClick={() => onSelect(row.item)}
                    aria-current={row.isActive ? "true" : undefined}
                    className={cn(
                      "focus-visible:outline-ring flex w-full min-w-0 items-center gap-2 rounded-sm text-start text-sm focus-visible:outline-2",
                      muted && "text-muted-foreground",
                      row.isActive && "font-medium",
                    )}
                  >
                    <span
                      aria-hidden
                      className={cn(
                        "h-3.5 w-1 shrink-0 rounded-full",
                        !row.color && "bg-muted-foreground/35",
                      )}
                      style={
                        row.color && !row.isHidden ? { backgroundColor: row.color } : undefined
                      }
                    />
                    <span className="min-w-0">
                      <span className="block truncate">{label}</span>
                      {!scrubValues &&
                        row.item.type === "symbol" &&
                        benchmarkReplayScopeName &&
                        rowReturn?.view === "moneyWeighted" && (
                          <span className="text-muted-foreground text-2xs block truncate font-normal">
                            {t("performance:metric.benchmark_money_weighted_short_for", {
                              name: benchmarkReplayScopeName,
                            })}
                          </span>
                        )}
                    </span>
                    {!row.isPlotted && (
                      <span className="bg-muted text-muted-foreground text-2xs shrink-0 rounded px-1.5 py-0.5 font-medium">
                        {t("performance:not_plotted")}
                      </span>
                    )}
                  </button>
                </td>
                <td className={cn(cellClass, muted && "opacity-60")}>
                  {valuation?.currency && amount != null ? (
                    <AttributionAmount
                      value={amount}
                      currency={valuation.currency}
                      tone="neutral"
                      className="text-sm font-medium"
                    />
                  ) : (
                    <MetricValue
                      value={valuation ? null : returnValue}
                      label={label}
                      className="text-sm font-medium"
                    />
                  )}
                  {!valuation && !scrubValues && rowReturn?.isFallback && (
                    <span
                      className="text-muted-foreground text-2xs block"
                      title={returnViewName(rowReturn.view, t)}
                    >
                      {returnViewShortName(rowReturn.view, t)}
                    </span>
                  )}
                </td>
                <td className={cn(cellClass, "hidden sm:table-cell", muted && "opacity-60")}>
                  <MetricValue
                    value={row.result ? riskValue(row.result, "volatility") : null}
                    label={label}
                    tone="neutral"
                    className="text-sm"
                  />
                </td>
                <td className={cn(cellClass, "hidden sm:table-cell", muted && "opacity-60")}>
                  <MetricValue
                    value={row.result ? riskValue(row.result, "drawdown") : null}
                    label={label}
                    className="text-sm"
                  />
                </td>
                <td
                  className={cn(cellClass, "hidden md:table-cell", muted && "opacity-60")}
                  title={sharpeReasonKey && t(sharpeReasonKey)}
                >
                  <RiskRatioValue value={sharpe} className="text-sm" />
                </td>
                <td className="px-1 py-1.5 text-end">
                  {row.isPlotted && !row.isActive && (
                    <Button
                      variant="ghost"
                      size="icon-xs"
                      className="text-muted-foreground hover:text-foreground size-8 max-lg:size-8 pointer-coarse:size-8"
                      aria-label={t(
                        row.isHidden
                          ? "performance:series_table.show_on_chart"
                          : "performance:series_table.hide_on_chart",
                        { name: label },
                      )}
                      onClick={() => onToggleHidden(row.item.id)}
                    >
                      {row.isHidden ? (
                        <Icons.EyeOff className="h-4 w-4" />
                      ) : (
                        <Icons.Eye className="h-4 w-4" />
                      )}
                    </Button>
                  )}
                </td>
              </tr>
            );
          })}
        </tbody>
      </table>
      {canFold && (
        <Button
          variant="ghost"
          size="sm"
          className="text-muted-foreground mt-1 h-8 px-2 text-xs"
          onClick={() => setIsExpanded((value) => !value)}
          aria-expanded={isExpanded}
        >
          {isExpanded
            ? t("performance:series_table.show_less")
            : t("performance:series_table.show_all", { count: rows.length })}
          <Icons.ChevronDown
            className={cn("ms-1 h-3.5 w-3.5 transition-transform", isExpanded && "rotate-180")}
          />
        </Button>
      )}
    </div>
  );
}

export interface PerformanceChartCardOptions {
  items: TrackedItem[];
  selectedItemId: string | null;
  setItems: (update: TrackedItem[] | ((current: TrackedItem[]) => TrackedItem[])) => void;
  setSelectedItemId: (itemId: string | null) => void;
  dateRange: DateRange | undefined;
  accountNamesById: Map<string, string>;
  isAccountsLoading: boolean;
  isAccountsError: boolean;
  accountsError: Error | null;
  isMobile: boolean;
  /** Draws account values instead of returns; the tiles stay the same. */
  isValuation?: boolean;
}

/** One chart card's data and actions: its items, history, tiles and table rows. */
export function usePerformanceChartCard({
  items: selectedItems,
  selectedItemId,
  setItems: setSelectedItems,
  setSelectedItemId,
  dateRange,
  accountNamesById,
  isAccountsLoading,
  isAccountsError,
  accountsError,
  isMobile,
  isValuation = false,
}: PerformanceChartCardOptions) {
  const numberFormatting = useNumberFormatting();
  const dateFormatting = useDateFormatting();
  const { t } = useTranslation();
  const { isBalanceHidden } = useBalancePrivacy();
  // Phones also render the tabs beside the open one, so a valuation card further down
  // the page waits until it is near the screen.
  const [isNear, setIsNear] = useState(false);
  const nearRef = useIntersectionObserver(() => setIsNear(true), {
    enabled: isValuation && !isNear,
    rootMargin: "200px",
  });
  const isWaitingForScreen = isValuation && !isNear;
  const isAccountsPending = isAccountsLoading || isAccountsError;
  // Series kept in the comparison but left off the chart.
  const [hiddenSeriesIds, setHiddenSeriesIds] = useState<string[]>([]);
  // Phones: the chart date under the finger, or null.
  const [scrubDate, setScrubDate] = useState<string | null>(null);

  // Benchmarks replay the money of the selected account or portfolio (the
  // first one when a benchmark is selected) for their money-weighted view.
  const { returnView } = useReturnMethod();
  // Only the money-weighted view shows the replay, so only it asks for one.
  const benchmarkAnchor = useMemo((): {
    scope: AccountScope;
    /** Named only when multiple accounts are compared so the replay source is clear. */
    scopeName?: string;
  } | null => {
    if (returnView !== "moneyWeighted") return null;
    const accountItems = selectedItems.filter((item) => item.type === "account");
    const anchor = accountItems.find((item) => item.id === selectedItemId) ?? accountItems[0];
    if (!anchor) return null;
    return {
      scope: anchor.accountScope ?? { type: "account", accountId: anchor.id },
      scopeName: accountItems.length > 1 ? performanceItemLabel(anchor, t) : undefined,
    };
  }, [returnView, selectedItemId, selectedItems, t]);
  const benchmarkScope = benchmarkAnchor?.scope;
  const benchmarkReplayScopeName = benchmarkAnchor?.scopeName;

  // Use the custom hook for parallel data fetching with effective date calculation
  const {
    data: performanceData,
    allTimeFrom,
    isLoading: isLoadingReturns,
    hasErrors: hasReturnErrors,
    errorMessages: returnErrorMessages,
    displayDateRange,
    formattedStartDate: requestedStartDate,
    benchmarkStartDate,
  } = useCalculatePerformanceHistory({
    selectedItems: isAccountsPending || isWaitingForScreen ? [] : selectedItems,
    dateRange,
    benchmarkScope,
    // Benchmarks start on the selected account's first day, in either view.
    benchmarkStartItemId: selectedItemId,
  });
  const valuation = useValuationSeries({
    items: isValuation ? selectedItems : NO_ITEMS,
    dateRange,
    enabled: !isAccountsPending && !isWaitingForScreen,
  });
  const isLoadingPerformance = isLoadingReturns || isWaitingForScreen || valuation.isLoading;
  const hasErrors = hasReturnErrors || valuation.errorMessages.length > 0;
  const errorMessages = [...new Set([...returnErrorMessages, ...valuation.errorMessages])];

  const selectedPerformanceData = useMemo(() => {
    if (!performanceData?.length || !selectedItems) return null;
    const targetId = selectedItemId ?? performanceData.find((item) => item !== null)?.id; // Find first non-null item ID if none selected
    if (!targetId) return null;
    const found = performanceData.find((item) => item?.id === targetId);
    if (!found) return null;
    const selectedItem = selectedItems.find((item) => item.id === found.id);
    const name = selectedItem ? performanceItemLabel(selectedItem, t) : t("performance:unknown");
    return {
      result: found,
      name,
      isSymbol: selectedItem?.type === "symbol",
    };
  }, [selectedItemId, performanceData, selectedItems, t]);

  // Values can load when returns fail, so a valuation card doesn't need a result to lead with.
  const activeChartAnchorId =
    selectedPerformanceData?.result.id ??
    selectedItemId ??
    (isValuation ? selectedItems[0]?.id : undefined);
  // The selected item's own figure decides what the chart draws.
  const selectedChartMetric = useMemo(
    () => chartViewFor(performanceData, returnView, activeChartAnchorId ?? null),
    [activeChartAnchorId, performanceData, returnView],
  );

  // Calculate derived chart data
  const chartData = useMemo(() => {
    if (isValuation) {
      const lines = valuation.series.filter((line) => line.returns.length >= 2);
      return linesFromSelected(
        lines.map(({ returns, ...line }) => ({ ...line, series: returns })),
        activeChartAnchorId ?? null,
      ).map((item) => ({ ...item, name: performanceItemLabel(item, t) }));
    }
    return comparablePerformanceChartData(
      performanceData,
      selectedChartMetric,
      activeChartAnchorId ?? null,
    ).map((item) => ({ ...item, name: performanceItemLabel(item, t) }));
  }, [activeChartAnchorId, isValuation, performanceData, selectedChartMetric, t, valuation.series]);
  const { endValues } = valuation;
  const valueCounts = useMemo(
    () => new Map(valuation.series.map((line) => [line.id, line.returns.length])),
    [valuation.series],
  );

  // A selected item with a return but no line (e.g. a mixed portfolio whose
  // accounts start inside the period) says so, instead of asking for accounts.
  const emptyChartReason = useMemo(() => {
    const anchor = performanceData?.find((item) => item?.id === activeChartAnchorId);
    if (!anchor) return null;
    if (isValuation) return valuationExclusion(valueCounts.get(anchor.id) ?? 0, t).message;
    return presentedReturn(anchor, returnView)
      ? t("performance:empty.no_curve")
      : returnReasonText(anchor, returnView, t);
  }, [activeChartAnchorId, isValuation, performanceData, returnView, t, valueCounts]);

  const chartColorMap = useMemo(() => {
    const map = new Map<string, string>();
    chartData.forEach((series, index) => {
      map.set(series.id, PERFORMANCE_CHART_COLORS[index % PERFORMANCE_CHART_COLORS.length]);
    });
    return map;
  }, [chartData]);

  const itemPlotStateById = useMemo<Map<string, SelectedItemPlotState>>(() => {
    const chartedIds = new Set(chartData.map((series) => series.id));
    const resultById = new Map<string, PerformanceResult>();
    for (const item of performanceData ?? []) {
      if (item) {
        resultById.set(item.id, item);
      }
    }

    return new Map(
      selectedItems.map((item) => {
        const isAnchor = item.id === activeChartAnchorId;
        // A selected item without a line, beside lines that are drawn (a
        // mixed portfolio over its full history, with a benchmark), is
        // listed as not plotted; an empty chart says why on its own.
        const isPlotted =
          isLoadingPerformance ||
          hasErrors ||
          chartedIds.has(item.id) ||
          (isAnchor && chartData.length === 0);
        const result = resultById.get(item.id);
        const exclusion: ChartExclusion | undefined = isPlotted
          ? undefined
          : isValuation
            ? valuationExclusion(valueCounts.get(item.id) ?? 0, t)
            : isAnchor && result && presentedReturn(result, returnView)
              ? { kind: "noCurve", message: t("performance:empty.no_curve") }
              : chartExclusion(result, selectedChartMetric, t);
        const plotState: SelectedItemPlotState = {
          isPlotted,
          reason: exclusion?.message,
          reasonKind: exclusion?.kind,
        };
        return [item.id, plotState];
      }),
    );
  }, [
    activeChartAnchorId,
    chartData,
    hasErrors,
    isLoadingPerformance,
    isValuation,
    performanceData,
    returnView,
    selectedChartMetric,
    selectedItems,
    t,
    valueCounts,
  ]);

  const notPlottedItems = useMemo(
    () => selectedItems.filter((item) => itemPlotStateById.get(item.id)?.reason),
    [itemPlotStateById, selectedItems],
  );
  const comparisonNotice = useMemo(() => {
    if (!notPlottedItems.length) return null;
    const kinds = notPlottedItems
      .map((item) => itemPlotStateById.get(item.id)?.reasonKind)
      .filter((kind): kind is ChartExclusionKind => Boolean(kind));
    return {
      count: notPlottedItems.length,
      message: isValuation ? valuationNoticeMessage(kinds, t) : comparisonNoticeMessage(kinds, t),
    };
  }, [isValuation, itemPlotStateById, notPlottedItems, t]);

  // Calculate selected item data
  const selectedItemData = useMemo(() => {
    if (!selectedPerformanceData) return null;
    return buildSelectedItemData({
      id: selectedPerformanceData.result.id,
      name: selectedPerformanceData.name,
      result: selectedPerformanceData.result,
      isSymbol: selectedPerformanceData.isSymbol,
      returnView,
      hasBenchmarkReplayScope: Boolean(benchmarkScope),
      replayScopeName: benchmarkReplayScopeName,
      accountNamesById,
      numberFormatting,
      t,
    });
  }, [
    selectedPerformanceData,
    returnView,
    benchmarkScope,
    benchmarkReplayScopeName,
    accountNamesById,
    numberFormatting,
    t,
  ]);

  const preserveCurrentChartAnchor = (fallbackId: string) => {
    setSelectedItemId(
      selectedItemId ?? selectedPerformanceData?.result.id ?? selectedItems[0]?.id ?? fallbackId,
    );
  };

  const handleAccountSelect = (account: { id: string; name: string }) => {
    const accountId = String(account.id);
    const exists = selectedItems.some((item) => item.id === accountId);

    if (exists) {
      setHiddenSeriesIds((current) => current.filter((hiddenId) => hiddenId !== accountId));
      const nextItems = sortComparisonItems(selectedItems.filter((item) => item.id !== accountId));
      setSelectedItems(nextItems);
      if (selectedItemId === accountId) {
        setSelectedItemId(null);
      }
      return;
    }

    const newItem: TrackedItem = {
      id: accountId,
      type: "account",
      name: account.name,
      accountScope:
        accountId === PORTFOLIO_SCOPE_ID ? { type: "all" } : { type: "account", accountId },
    };

    setSelectedItems(sortComparisonItems([...selectedItems, newItem]));
    preserveCurrentChartAnchor(accountId);
  };

  const handlePortfolioSelect = (portfolio: { id: string; name: string }) => {
    const portfolioId = String(portfolio.id);
    const exists = selectedItems.some((item) => item.id === portfolioId);

    if (exists) {
      setHiddenSeriesIds((current) => current.filter((hiddenId) => hiddenId !== portfolioId));
      const nextItems = sortComparisonItems(
        selectedItems.filter((item) => item.id !== portfolioId),
      );
      setSelectedItems(nextItems);
      if (selectedItemId === portfolioId) {
        setSelectedItemId(null);
      }
      return;
    }

    // Tracked as an "account" so it lands in the chart's account-series path,
    // but the scope filter expands it to the portfolio's member account ids
    // at calc time (handled by the Rust `calculate_performance_history` cmd).
    const newItem: TrackedItem = {
      id: portfolioId,
      type: "account",
      name: portfolio.name,
      accountScope: { type: "portfolio", portfolioId },
    };

    setSelectedItems(sortComparisonItems([...selectedItems, newItem]));
    preserveCurrentChartAnchor(portfolioId);
  };

  const handleSymbolSelect = (symbol: { id: string; name: string }) => {
    const symbolId = String(symbol.id);
    const exists = selectedItems.some((item) => item.id === symbolId);
    if (exists) return;

    const newSymbol: TrackedItem = {
      id: symbolId,
      type: "symbol",
      name: symbol.name,
    };

    setSelectedItems(sortComparisonItems([...selectedItems, newSymbol]));
    preserveCurrentChartAnchor(symbolId);
  };

  const handleBadgeSelect = (item: TrackedItem) => {
    setSelectedItemId(item.id);
  };

  const handleBadgeDelete = (e: React.MouseEvent, item: TrackedItem) => {
    e.stopPropagation();
    // A removed item that is added again should come back visible.
    setHiddenSeriesIds((current) => current.filter((hiddenId) => hiddenId !== item.id));
    if (item.type === "account") {
      handleAccountSelect({ id: item.id, name: item.name });
    } else {
      setSelectedItems((prev) => sortComparisonItems(prev.filter((i) => i.id !== item.id)));
    }
    if (selectedItemId === item.id) {
      setSelectedItemId(null);
    }
  };

  const toggleSeriesHidden = (id: string) => {
    setHiddenSeriesIds((current) =>
      current.includes(id) ? current.filter((hiddenId) => hiddenId !== id) : [...current, id],
    );
  };

  const handleSeriesSelect = (item: TrackedItem) => {
    setHiddenSeriesIds((current) => current.filter((hiddenId) => hiddenId !== item.id));
    handleBadgeSelect(item);
  };

  // The active series always draws; the others keep their colours when some are hidden.
  const visibleChartData = useMemo(
    () =>
      chartData
        .filter(
          (series) => series.id === activeChartAnchorId || !hiddenSeriesIds.includes(series.id),
        )
        .map((series) => ({ ...series, color: chartColorMap.get(series.id) })),
    [activeChartAnchorId, chartColorMap, chartData, hiddenSeriesIds],
  );

  // The active line's end and its Return tile come from different fields of the
  // result and can disagree. Label it only when the two agree.
  const endLabelMatchesReturn = useMemo(() => {
    if (isValuation) {
      const activeId = visibleChartData[0]?.id;
      return activeId === activeChartAnchorId && endValues.has(activeId);
    }
    const returns = visibleChartData[0]?.returns;
    const lastValue = returns?.[returns.length - 1]?.value;
    const tileValue = selectedItemData?.selectedMetricValue;
    return (
      lastValue != null && tileValue != null && Math.abs(Number(lastValue) - tileValue) < 0.00005
    );
  }, [
    activeChartAnchorId,
    endValues,
    isValuation,
    selectedItemData?.selectedMetricValue,
    visibleChartData,
  ]);

  // Values on the scrubbed date come from the drawn lines, each counted from its own start.
  const scrubValues = useMemo(() => {
    if (!isMobile || !scrubDate) return null;
    const values = new Map<string, number>();
    for (const series of visibleChartData) {
      const value = seriesValueOn(series, scrubDate);
      if (value != null) values.set(series.id, value);
    }
    return values.size ? values : null;
  }, [isMobile, scrubDate, visibleChartData]);
  const { measuredDateRange, attributionDateRange } = useMemo(
    () =>
      performanceDateRanges({
        result: selectedPerformanceData?.result,
        isSymbol: Boolean(selectedPerformanceData?.isSymbol),
        requestedStartDate,
        benchmarkStartDate,
        formatCalendarDateRange: dateFormatting.formatCalendarDateRange,
      }),
    [benchmarkStartDate, dateFormatting, requestedStartDate, selectedPerformanceData],
  );
  const chartStartDate = visibleChartData[0]?.returns[0]?.date;
  const chartEndDate = visibleChartData[0]?.returns.at(-1)?.date;
  // Values can start before the first deposit, where returns start.
  const valuationDateRange =
    isValuation && chartStartDate && chartEndDate
      ? dateFormatting.formatCalendarDateRange(chartStartDate, chartEndDate)
      : null;
  const scrubDateLabel =
    scrubValues && scrubDate ? dateFormatting.formatCalendarDate(scrubDate) : null;
  // The range is the highlighted line's, so only while it runs on the scrubbed date.
  const scrubRangeLabel =
    scrubValues && scrubDate && chartStartDate && scrubValues.has(activeChartAnchorId ?? "")
      ? `${dateFormatting.formatCalendarDate(chartStartDate)} – ${scrubDateLabel}`
      : null;

  const seriesRows = useMemo<ComparedSeriesRow[]>(() => {
    const resultById = new Map<string, PerformanceResult>();
    for (const result of performanceData ?? []) {
      if (result) resultById.set(result.id, result);
    }
    const rows = selectedItems.map((item) => {
      const plotState = itemPlotStateById.get(item.id) ?? PLOTTED_ITEM_STATE;
      return {
        item,
        result: resultById.get(item.id) ?? null,
        color: plotState.isPlotted ? chartColorMap.get(item.id) : undefined,
        isPlotted: plotState.isPlotted,
        isActive: item.id === activeChartAnchorId,
        isHidden: hiddenSeriesIds.includes(item.id) && item.id !== activeChartAnchorId,
      };
    });
    // The active series leads, so folding the list never hides the line being read.
    return [...rows.filter((row) => row.isActive), ...rows.filter((row) => !row.isActive)];
  }, [
    activeChartAnchorId,
    chartColorMap,
    hiddenSeriesIds,
    itemPlotStateById,
    performanceData,
    selectedItems,
  ]);

  const toggleItem = (item: TrackedItem) => {
    if (item.type === "symbol") {
      if (!selectedItems.some((candidate) => candidate.id === item.id)) {
        handleSymbolSelect(item);
        return;
      }
      setHiddenSeriesIds((current) => current.filter((hiddenId) => hiddenId !== item.id));
      setSelectedItems((prev) => sortComparisonItems(prev.filter((i) => i.id !== item.id)));
      if (selectedItemId === item.id) setSelectedItemId(null);
      return;
    }
    if (item.accountScope?.type === "portfolio") {
      handlePortfolioSelect(item);
    } else {
      handleAccountSelect(item);
    }
  };

  return {
    isMobile,
    isValuation,
    nearRef,
    amounts:
      isValuation && valuation.currency
        ? { currency: valuation.currency, isHidden: isBalanceHidden }
        : undefined,
    hasValuations: valuation.currency !== undefined && !isLoadingPerformance,
    endValues,
    selectedItems,
    isAccountsLoading,
    isAccountsError,
    accountsError,
    performanceData,
    allTimeFrom,
    isLoadingPerformance,
    hasErrors,
    errorMessages,
    displayDateRange,
    activeChartAnchorId,
    selectedItemData,
    itemPlotStateById,
    hiddenSeriesIds,
    chartColorMap,
    comparisonNotice,
    visibleChartData,
    emptyChartReason,
    endLabelMatchesReturn,
    setScrubDate,
    scrubValues,
    scrubDateLabel,
    scrubRangeLabel,
    measuredDateRange,
    valuationDateRange,
    attributionDateRange,
    seriesRows,
    benchmarkReplayScopeName,
    handleSeriesSelect,
    handleBadgeDelete,
    toggleSeriesHidden,
    toggleItem,
  };
}

export type PerformanceChartCardModel = ReturnType<typeof usePerformanceChartCard>;

export function performanceChartElementId(chartId: string): string {
  return `performance-chart-${chartId}`;
}

export interface PerformanceChartCardProps {
  /** The card element's id, so the page can scroll a new chart into view. */
  id?: string;
  card: PerformanceChartCardModel;
  /** Benchmarks on the page's other charts, offered first in the picker. */
  suggestedBenchmarks: TrackedItem[];
  /** The card's menu: duplicate, move, remove. */
  actions?: ReactNode;
  /** Other charts share the page, so this one doesn't grow to the window's height. */
  isOneOfSeveral?: boolean;
}

export function PerformanceChartCard({
  id,
  card,
  suggestedBenchmarks,
  actions,
  isOneOfSeveral = false,
}: PerformanceChartCardProps) {
  const { t } = useTranslation();
  const {
    isMobile,
    isValuation,
    nearRef,
    amounts,
    hasValuations,
    endValues,
    selectedItems,
    isAccountsLoading,
    isAccountsError,
    accountsError,
    performanceData,
    isLoadingPerformance,
    hasErrors,
    errorMessages,
    displayDateRange,
    activeChartAnchorId,
    selectedItemData,
    itemPlotStateById,
    hiddenSeriesIds,
    chartColorMap,
    comparisonNotice,
    visibleChartData,
    emptyChartReason,
    endLabelMatchesReturn,
    setScrubDate,
    scrubValues,
    scrubDateLabel,
    scrubRangeLabel,
    measuredDateRange,
    valuationDateRange,
    attributionDateRange,
    seriesRows,
    benchmarkReplayScopeName,
    handleSeriesSelect,
    handleBadgeDelete,
    toggleSeriesHidden,
    toggleItem,
  } = card;

  const [isRiskOpen, setIsRiskOpen] = useState(false);
  const openRisk = () => setIsRiskOpen(true);
  const selectedIds = useMemo(() => new Set(selectedItems.map((item) => item.id)), [selectedItems]);
  // Named after the highlighted item, so several cards can be told apart.
  const titleItem =
    selectedItems.find((item) => item.id === activeChartAnchorId) ?? selectedItems[0];
  const title = titleItem ? performanceItemLabel(titleItem, t) : t("performance:performance");

  const hasReturns = Boolean(performanceData?.length);
  // One account's value is its line's end label; without one, a wide screen lists it.
  const hasTable =
    seriesRows.length > 1
      ? hasReturns || hasValuations
      : hasValuations && !isMobile && !endLabelMatchesReturn;
  const activeValue = (scrubValues ?? endValues).get(activeChartAnchorId ?? "") ?? null;
  const returnTile = {
    label: selectedItemData?.shortLabel ?? t("performance:metric.return"),
    infoText: selectedItemData?.infoText ?? t(SIMPLE_RETURN_INFO_KEY),
    warningText: [
      ...(selectedItemData?.returnWarnings ?? []),
      ...(selectedItemData?.selectedMetricReason ? [selectedItemData.selectedMetricReason] : []),
    ],
    boldTerms: selectedItemData?.warningTerms,
  };

  const renderBadge = (item: TrackedItem) => {
    const plotState = itemPlotStateById.get(item.id) ?? PLOTTED_ITEM_STATE;
    return (
      <CarouselItem key={item.id} className="basis-auto ps-2">
        <SelectedItemBadge
          item={item}
          isSelected={activeChartAnchorId === item.id}
          isPlotted={plotState.isPlotted}
          isHidden={hiddenSeriesIds.includes(item.id) && item.id !== activeChartAnchorId}
          plotReason={plotState.reason}
          onSelect={() => handleSeriesSelect(item)}
          onDelete={(e) => handleBadgeDelete(e, item)}
          color={plotState.isPlotted ? chartColorMap.get(item.id) : undefined}
        />
      </CarouselItem>
    );
  };

  return (
    <Card id={id} className="flex scroll-mt-20 flex-col">
      <CardHeader className={cn("gap-3", isMobile ? "px-3 pt-3 pb-1" : "px-6 pt-5 pb-2")}>
        <div className="flex items-start justify-between gap-3">
          <div className="min-w-0">
            {/* A name keeps its own direction, so its end is what gets cut off. */}
            <CardTitle
              dir="auto"
              className={cn("truncate text-lg sm:text-xl rtl:text-right", isMobile && "text-base")}
            >
              {title}
            </CardTitle>
            <CardDescription className="mt-0.5 truncate text-xs sm:text-sm">
              {/* A phone has no room for both; its large value already names the card. */}
              {isValuation && !isMobile && `${t("performance:charts.kind_valuation")} · `}
              {scrubDateLabel ??
                (isValuation ? valuationDateRange : measuredDateRange) ??
                displayDateRange}
            </CardDescription>
          </div>
          <div className="flex shrink-0 items-center gap-1.5">
            {selectedItemData?.trackingModeBadge && (
              <Badge
                variant={selectedItemData.trackingModeBadge.variant}
                className="text-2xs h-5 rounded-md px-1.5 font-medium"
              >
                {selectedItemData.trackingModeBadge.label}
              </Badge>
            )}
            {selectedItemData && <StripHelpPopover items={selectedItemData.helpItems} />}
            {actions}
          </div>
        </div>

        {/* The chart's items, and the picker that adds or removes them. */}
        <div className="flex min-w-0 items-center gap-2">
          {selectedItems.length > 0 && (
            <Carousel
              opts={{ align: "start", loop: false }}
              className={cn(
                "min-w-0",
                isMobile ? "flex-1 touch-pan-x overscroll-x-contain" : "shrink",
              )}
              data-no-swipe-drag={isMobile ? "" : undefined}
            >
              <CarouselContent className="-ms-2">{selectedItems.map(renderBadge)}</CarouselContent>
            </Carousel>
          )}
          <ComparisonPicker
            selectedIds={selectedIds}
            onToggle={toggleItem}
            suggestions={suggestedBenchmarks}
            accountsOnly={isValuation}
            isMobile={isMobile}
          />
        </div>

        {(hasReturns || hasValuations) && isMobile && (
          <div className={cn("flex flex-col gap-3", METRIC_TAP_AREA_CLASS)}>
            <div className={cn("flex flex-col items-start gap-1", METRIC_TAP_AREA_CLASS)}>
              {isValuation ? (
                // Phones don't label the line's end, so the value leads and the return joins
                // the small tiles.
                <div className={METRIC_VARIANT_CLASSES.hero.box}>
                  <span className={METRIC_VARIANT_CLASSES.hero.label}>{t("common:value")}</span>
                  {amounts && activeValue != null ? (
                    <AttributionAmount
                      value={activeValue}
                      currency={amounts.currency}
                      tone="neutral"
                      className={METRIC_VARIANT_CLASSES.hero.value}
                    />
                  ) : (
                    <MetricValue value={null} className={METRIC_VARIANT_CLASSES.hero.value} />
                  )}
                </div>
              ) : (
                <MetricTile
                  variant="hero"
                  {...returnTile}
                  value={
                    scrubValues
                      ? (scrubValues.get(activeChartAnchorId ?? "") ?? null)
                      : (selectedItemData?.selectedMetricValue ?? null)
                  }
                />
              )}
              {scrubRangeLabel ? (
                <span className="text-muted-foreground py-0.5 text-xs">{scrubRangeLabel}</span>
              ) : (
                selectedItemData?.periodPnl != null && (
                  <AttributionDetailMetric
                    inline
                    result={selectedItemData.result}
                    warnings={selectedItemData.warnings}
                    warningTerms={selectedItemData.warningTerms}
                    itemName={selectedItemData.name}
                    dateRangeLabel={attributionDateRange ?? displayDateRange}
                    isMobile={isMobile}
                    label={t("performance:metric.gain_loss")}
                  />
                )
              )}
            </div>
            {/* Period figures; they fade while the finger reads a single date. */}
            <div
              className={cn(
                "grid gap-2 transition-opacity",
                // "+482,68 Mio. %" needs more than a quarter of a phone.
                (isValuation && isShortenedPercent(selectedItemData?.selectedMetricValue)) ||
                  isShortenedPercent(selectedItemData?.annualizedReturn) ||
                  (selectedItemData?.showSecondaryReturn &&
                    isShortenedPercent(selectedItemData.secondaryReturn))
                  ? "grid-cols-[repeat(auto-fit,minmax(6.5rem,1fr))]"
                  : "grid-cols-[repeat(auto-fit,minmax(5rem,1fr))]",
                METRIC_TAP_AREA_CLASS,
                scrubValues && "opacity-40",
              )}
            >
              {isValuation && (
                <MetricTile
                  variant="mini"
                  {...returnTile}
                  value={selectedItemData?.selectedMetricValue ?? null}
                />
              )}
              {selectedItemData?.showSecondaryReturn && (
                <MetricTile
                  variant="mini"
                  label={selectedItemData.secondaryReturnShortLabel}
                  value={selectedItemData.secondaryReturn}
                  infoText={selectedItemData.secondaryReturnInfoText}
                  warningText={selectedItemData.secondaryReturnWarnings}
                  boldTerms={selectedItemData.warningTerms}
                />
              )}
              {selectedItemData?.annualizedReturn != null && (
                <MetricTile
                  variant="mini"
                  label={selectedItemData.annualizedReturnShortLabel}
                  value={selectedItemData.annualizedReturn}
                  infoText={t(annualizedReturnInfo)}
                />
              )}
              <MetricTile
                variant="mini"
                label={t("performance:metric.volatility")}
                value={selectedItemData?.volatility ?? null}
                tone="neutral"
                infoText={t(volatilityInfo)}
                warningText={selectedItemData?.volatilityWarnings}
                boldTerms={selectedItemData?.warningTerms}
                onOpenDetails={selectedItemData ? openRisk : undefined}
              />
              <MetricTile
                variant="mini"
                label={t("performance:metric.drawdown_short")}
                value={selectedItemData?.maxDrawdown ?? null}
                infoText={t(maxDrawdownInfo)}
                onOpenDetails={selectedItemData ? openRisk : undefined}
              />
            </div>
          </div>
        )}

        {hasReturns && !isMobile && (
          <div className="grid grid-cols-2 gap-2 md:grid-cols-[repeat(auto-fit,minmax(9.5rem,1fr))]">
            <MetricTile {...returnTile} value={selectedItemData?.selectedMetricValue ?? null} />
            {selectedItemData?.showSecondaryReturn && (
              <MetricTile
                label={selectedItemData.secondaryReturnLabel}
                value={selectedItemData.secondaryReturn}
                infoText={selectedItemData.secondaryReturnInfoText}
                warningText={selectedItemData.secondaryReturnWarnings}
                boldTerms={selectedItemData.warningTerms}
              />
            )}
            {/* Only from one year: annualizing a few months misleads, and N/A would say why not. */}
            {selectedItemData?.annualizedReturn != null && (
              <MetricTile
                label={selectedItemData.annualizedReturnLabel}
                value={selectedItemData.annualizedReturn}
                infoText={t(annualizedReturnInfo)}
              />
            )}
            <MetricTile
              label={t("performance:metric.volatility")}
              value={selectedItemData?.volatility ?? null}
              tone="neutral"
              infoText={t(volatilityInfo)}
              warningText={selectedItemData?.volatilityWarnings}
              boldTerms={selectedItemData?.warningTerms}
              onOpenDetails={selectedItemData ? openRisk : undefined}
            />
            <MetricTile
              label={t("performance:metric.max_drawdown_short")}
              value={selectedItemData?.maxDrawdown ?? null}
              infoText={t(maxDrawdownInfo)}
              onOpenDetails={selectedItemData ? openRisk : undefined}
            />
            {selectedItemData?.periodPnl != null && (
              <AttributionDetailMetric
                result={selectedItemData.result}
                warnings={selectedItemData.warnings}
                warningTerms={selectedItemData.warningTerms}
                itemName={selectedItemData.name}
                dateRangeLabel={attributionDateRange ?? displayDateRange}
                isMobile={isMobile}
                label={t("performance:metric.gain_loss")}
              />
            )}
          </div>
        )}
      </CardHeader>
      <CardContent className={cn(isMobile ? "px-2 pb-3" : "px-4 pb-5 sm:px-6")}>
        <div className="flex flex-col gap-3">
          {comparisonNotice && (
            <div className="border-border/70 bg-muted/20 flex items-start gap-2 rounded-md border border-dashed px-3 py-2 text-xs">
              <div className="border-border bg-background mt-0.5 flex h-5 w-5 shrink-0 items-center justify-center rounded-full">
                <Icons.Info className="text-muted-foreground h-3 w-3" />
              </div>
              <div className="min-w-0">
                <div className="text-foreground font-medium">
                  {t("performance:comparison_notice.not_plotted_count", {
                    count: comparisonNotice.count,
                  })}
                </div>
                <div className="text-muted-foreground mt-0.5">{comparisonNotice.message}</div>
              </div>
            </div>
          )}
          <div
            ref={isValuation ? nearRef : undefined}
            className={cn(
              "h-72 sm:h-80",
              // One chart fills the window; with several, each keeps a fixed height.
              !isOneOfSeveral && "md:h-[max(22rem,calc(100vh-30rem))]",
            )}
          >
            <PerformanceContent
              chartData={visibleChartData}
              amounts={amounts}
              emptyChartReason={emptyChartReason}
              isLoading={isLoadingPerformance || isAccountsLoading}
              hasErrors={hasErrors || isAccountsError}
              errorMessages={
                accountsError ? [accountsError.message, ...errorMessages] : errorMessages
              }
              isMobile={isMobile}
              showEndLabel={endLabelMatchesReturn}
              onScrub={setScrubDate}
            />
          </div>
          {hasTable && (
            <ComparedSeriesTable
              rows={seriesRows}
              onSelect={handleSeriesSelect}
              onToggleHidden={toggleSeriesHidden}
              scrubValues={scrubValues}
              benchmarkReplayScopeName={benchmarkReplayScopeName}
              valuation={isValuation ? { currency: amounts?.currency, endValues } : undefined}
            />
          )}
        </div>
      </CardContent>
      {selectedItemData && (
        <RiskDetailSheet
          open={isRiskOpen}
          onOpenChange={setIsRiskOpen}
          result={selectedItemData.result}
          itemName={selectedItemData.name}
          dateRangeLabel={measuredDateRange ?? displayDateRange}
          lines={seriesRows.map((row) => ({
            id: row.item.id,
            name: performanceItemLabel(row.item, t),
            color: row.isHidden ? undefined : row.color,
            result: row.result,
            isActive: row.isActive,
          }))}
          isMobile={isMobile}
        />
      )}
    </Card>
  );
}
