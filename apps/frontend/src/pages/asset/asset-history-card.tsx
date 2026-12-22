import { usePersistentState } from "@/hooks/use-persistent-state";
import { searchActivities } from "@/adapters";
import { ExpandablePercent } from "@/components/expandable-percent";
import { SelectedRangeChip } from "@/components/selected-range-chip";
import HistoryChart, {
  type HistoryChartActivity,
  type HistoryChartActivityMarker,
  type HistoryChartData,
} from "@/components/history-chart-symbol";
import { useBalancePrivacy } from "@/hooks/use-balance-privacy";
import { useSyncMarketDataMutation } from "@/hooks/use-sync-market-data";
import { QueryKeys } from "@/lib/query-keys";
import { DataSource } from "@/lib/constants";
import { useSettingsContext } from "@/lib/settings-provider";
import { ActivityDetails, ActivityType, DateRange, Quote, TimePeriod } from "@/lib/types";
import { cn } from "@/lib/utils";
import { ActivityDateSheet } from "@/pages/activity/components/activity-date-sheet";
import { useQuery } from "@tanstack/react-query";
import {
  AmountDisplay,
  Badge,
  Button,
  Card,
  CardContent,
  CardHeader,
  CardTitle,
  HoverCard,
  HoverCardContent,
  HoverCardTrigger,
  Icons,
  IntervalSelector,
  PriceDisplay,
  Tooltip,
  TooltipContent,
  TooltipProvider,
  TooltipTrigger,
  useDateFormatting,
  Spinner,
} from "@wealthfolio/ui";
import { format, subMonths } from "date-fns";
import React, { useCallback, useMemo, useState } from "react";
import { useTranslation } from "react-i18next";
import {
  ASSET_MARKER_ACTIVITY_TYPES,
  activityDateKey,
  activityMarkerLabel,
  activityMarkerTone,
  activityMarkerVariant,
  isAssetMarkerActivity,
} from "./asset-history-markers";
import { RefreshQuotesConfirmDialog } from "./refresh-quotes-confirm-dialog";

const SHOW_ACTIVITY_MARKERS_STORAGE_KEY = "history-chart-show-activity-markers";

interface AssetHistoryProps {
  marketPrice: number;
  totalGainAmount: number;
  totalGainPercent: number;
  currency: string;
  quoteHistory: Quote[];
  assetId: string;
  averageCost?: number;
  className?: string;
}

const AssetHistoryCard: React.FC<AssetHistoryProps> = ({
  marketPrice,
  totalGainAmount,
  totalGainPercent,
  currency,
  quoteHistory,
  assetId,
  averageCost,
  className,
}) => {
  const dateFormatting = useDateFormatting();

  const { t } = useTranslation();
  const { settings } = useSettingsContext();
  const appTimezone = settings?.timezone?.trim() || undefined;
  const syncMarketDataMutation = useSyncMarketDataMutation(true);
  const { isBalanceHidden } = useBalancePrivacy();
  const [refreshConfirmOpen, setRefreshConfirmOpen] = useState(false);
  const [showActivityMarkers, setShowActivityMarkers] = usePersistentState(
    SHOW_ACTIVITY_MARKERS_STORAGE_KEY,
    false,
  );
  const [selectedActivityDate, setSelectedActivityDate] = useState<string | null>(null);
  const [selectedActivityIds, setSelectedActivityIds] = useState<string[]>([]);
  const [isActivitySheetOpen, setIsActivitySheetOpen] = useState(false);

  const handleRefreshQuotes = useCallback(() => {
    syncMarketDataMutation.mutate([assetId]);
  }, [syncMarketDataMutation, assetId]);

  const [selectedIntervalCode, setSelectedIntervalCode] = useState<TimePeriod>("3M");
  const [selectedIntervalDesc, setSelectedIntervalDesc] = useState<string>("past 3 months");
  const [dateRange, setDateRange] = useState<DateRange | undefined>({
    from: subMonths(new Date(), 3),
    to: new Date(),
  });
  // A period dragged out on the chart (the two points' timestamps), with the interval
  // period to go back to when it is cleared.
  const [customRange, setCustomRange] = useState<{
    from: string;
    to: string;
    restore: { description: string; range: DateRange | undefined };
  } | null>(null);
  const isAllTime = !customRange && selectedIntervalCode === "ALL";
  const handleRangeSelect = (from: string, to: string) => {
    setCustomRange({
      from,
      to,
      restore: customRange?.restore ?? { description: selectedIntervalDesc, range: dateRange },
    });
    setDateRange({ from: new Date(from), to: new Date(to) });
    setSelectedIntervalDesc(
      `${dateFormatting.formatCalendarDate(from.slice(0, 10))} – ${dateFormatting.formatCalendarDate(to.slice(0, 10))}`,
    );
  };
  const clearCustomRange = () => {
    if (!customRange) return;
    setSelectedIntervalDesc(customRange.restore.description);
    setDateRange(customRange.restore.range);
    setCustomRange(null);
  };

  const filteredData: FilteredData[] = useMemo(() => {
    if (!quoteHistory) return [];

    // Sort quotes chronologically (oldest first) for proper chart display
    const sortedQuotes = [...quoteHistory].sort(
      (a, b) => new Date(a.timestamp).getTime() - new Date(b.timestamp).getTime(),
    );

    if (!dateRange?.from || !dateRange?.to || isAllTime) {
      return sortedQuotes.map((quote) => ({
        timestamp: quote.timestamp,
        totalValue: quote.close,
        currency: quote.currency || currency,
        dataSource: quote.dataSource,
      }));
    }

    return sortedQuotes
      .filter((quote) => {
        const quoteDate = new Date(quote.timestamp);
        return (
          dateRange.from && dateRange.to && quoteDate >= dateRange.from && quoteDate <= dateRange.to
        );
      })
      .map((quote) => ({
        timestamp: quote.timestamp,
        totalValue: quote.close,
        currency: quote.currency || currency,
        dataSource: quote.dataSource,
      }));
  }, [dateRange, quoteHistory, currency, isAllTime]);

  // A dragged period keeps the points' own calendar days: formatting their UTC timestamps
  // in the browser's timezone could move the last day back by one.
  const activityDateFrom = customRange
    ? customRange.from.slice(0, 10)
    : dateRange?.from
      ? format(dateRange.from, "yyyy-MM-dd")
      : undefined;
  const activityDateTo = customRange
    ? customRange.to.slice(0, 10)
    : dateRange?.to
      ? format(dateRange.to, "yyyy-MM-dd")
      : undefined;
  const { data: markerActivities = [], isLoading: isMarkerActivitiesLoading } =
    useAssetMarkerActivities({
      assetId,
      dateFrom: activityDateFrom,
      dateTo: activityDateTo,
      enabled: showActivityMarkers,
    });
  const { chartData, activityMarkers } = useMemo(
    () =>
      buildChartActivityData(
        filteredData,
        showActivityMarkers ? markerActivities : [],
        appTimezone,
      ),
    [filteredData, showActivityMarkers, markerActivities, appTimezone],
  );
  const selectedDateActivities = useMemo(() => {
    const ids = new Set(selectedActivityIds);
    return markerActivities.filter((activity) => ids.has(activity.id));
  }, [selectedActivityIds, markerActivities]);

  const { ganAmount, percentage, calculatedAt } = useMemo(() => {
    const lastFilteredDate = filteredData.at(-1)?.timestamp;
    const startValue = filteredData[0]?.totalValue;
    const endValue = filteredData.at(-1)?.totalValue;
    const isValidStartValue = typeof startValue === "number" && startValue !== 0;

    if (isAllTime) {
      if (typeof startValue === "number" && typeof endValue === "number") {
        return {
          ganAmount: endValue - startValue,
          percentage: isValidStartValue ? (endValue - startValue) / startValue : null,
          calculatedAt: lastFilteredDate,
        };
      }

      const lastQuoteDate =
        quoteHistory.length > 0 ? quoteHistory[quoteHistory.length - 1].timestamp : undefined;
      return {
        ganAmount: totalGainAmount,
        percentage: totalGainPercent,
        calculatedAt: lastQuoteDate,
      };
    }

    return {
      ganAmount:
        typeof startValue === "number" && typeof endValue === "number" ? endValue - startValue : 0,
      percentage:
        isValidStartValue && typeof endValue === "number"
          ? (endValue - startValue) / startValue
          : null,
      calculatedAt: lastFilteredDate,
    };
  }, [filteredData, isAllTime, quoteHistory, totalGainAmount, totalGainPercent]);

  const handleIntervalSelect = (
    code: TimePeriod,
    description: string,
    range: DateRange | undefined,
  ) => {
    setCustomRange(null);
    setSelectedIntervalCode(code);
    setSelectedIntervalDesc(description);
    setDateRange(range);
  };

  return (
    <>
      <RefreshQuotesConfirmDialog
        open={refreshConfirmOpen}
        onOpenChange={setRefreshConfirmOpen}
        onConfirm={handleRefreshQuotes}
      />
      <Card className={`flex flex-col overflow-hidden ${className}`}>
        <CardHeader className="flex flex-row items-center justify-between space-y-0">
          <CardTitle className="text-md">
            <HoverCard>
              <HoverCardTrigger className="cursor-pointer" render={<div />}>
                <p className="pt-3 text-xl font-bold">
                  <PriceDisplay
                    value={marketPrice}
                    currency={currency}
                    isHidden={isBalanceHidden}
                  />
                </p>
                <p className={`text-sm ${ganAmount > 0 ? "text-gain" : "text-loss"}`}>
                  <AmountDisplay value={ganAmount} currency={currency} isHidden={isBalanceHidden} />{" "}
                  (
                  {percentage == null ? (
                    t("asset:historyCard.na")
                  ) : (
                    <ExpandablePercent value={percentage} />
                  )}
                  ) {selectedIntervalDesc}
                </p>
              </HoverCardTrigger>
              <HoverCardContent align="start" className="w-80 shadow-none">
                <div className="flex flex-col space-y-4">
                  <div className="space-y-2">
                    <h4 className="flex text-sm font-light">
                      <Icons.Calendar className="me-2 h-4 w-4" />
                      {t("asset:historyCard.as_of")}{" "}
                      <Badge className="ms-1 font-medium" variant="secondary">
                        {calculatedAt ? dateFormatting.formatDateTime(new Date(calculatedAt)) : "-"}
                      </Badge>
                    </h4>
                  </div>
                  <Button
                    onClick={() => setRefreshConfirmOpen(true)}
                    variant="outline"
                    size="sm"
                    className="rounded-full"
                    disabled={syncMarketDataMutation.isPending}
                  >
                    {syncMarketDataMutation.isPending ? (
                      <Spinner className="me-2 h-4 w-4" />
                    ) : (
                      <Icons.Refresh className="me-2 h-4 w-4" />
                    )}
                    {syncMarketDataMutation.isPending
                      ? t("asset:historyCard.refreshing_quotes")
                      : t("asset:historyCard.refresh_quotes")}
                  </Button>
                </div>
              </HoverCardContent>
            </HoverCard>
          </CardTitle>
          <div className="mt-2 flex items-center gap-1 self-start">
            <TooltipProvider>
              <Tooltip>
                <TooltipTrigger
                  render={
                    <Button
                      variant={showActivityMarkers ? "default" : "secondary"}
                      size="icon-xs"
                      className={cn("rounded-full", !showActivityMarkers && "bg-secondary/50")}
                      onClick={() => setShowActivityMarkers((current) => !current)}
                      aria-label={
                        showActivityMarkers
                          ? t("asset:historyCard.hide_activity_markers")
                          : t("asset:historyCard.show_activity_markers")
                      }
                    />
                  }
                >
                  <Icons.History className="size-5" />
                </TooltipTrigger>
                <TooltipContent>
                  <p>
                    {showActivityMarkers
                      ? t("asset:historyCard.hide")
                      : t("asset:historyCard.show")}{" "}
                    {t("asset:historyCard.activity_markers_suffix")}
                  </p>
                </TooltipContent>
              </Tooltip>
            </TooltipProvider>
          </div>
        </CardHeader>
        <CardContent className="relative flex-1 p-0">
          {customRange && (
            <SelectedRangeChip
              from={customRange.from}
              to={customRange.to}
              onClear={clearCustomRange}
              className="absolute end-3 top-2 z-10"
            />
          )}
          <HistoryChart
            data={chartData}
            onSelectRange={handleRangeSelect}
            activityMarkers={activityMarkers}
            averageCost={showActivityMarkers && !isBalanceHidden ? averageCost : undefined}
            onActivityMarkerClick={(marker) => {
              // The chart keeps one marker per point, so open every activity on it.
              const activities = marker.point.activities ?? [];
              setSelectedActivityIds(activities.map(({ id }) => id));
              setSelectedActivityDate(
                activities[0] ? activityDateKey(activities[0], appTimezone) : null,
              );
              setIsActivitySheetOpen(true);
            }}
          />
          <IntervalSelector
            onIntervalSelect={handleIntervalSelect}
            className="absolute bottom-2 left-1/2 -translate-x-1/2 transform"
            isLoading={syncMarketDataMutation.isPending}
            value={customRange ? null : selectedIntervalCode}
          />
        </CardContent>
      </Card>
      <ActivityDateSheet
        open={isActivitySheetOpen}
        onOpenChange={setIsActivitySheetOpen}
        date={selectedActivityDate}
        activities={selectedDateActivities}
        isLoading={isMarkerActivitiesLoading}
      />
    </>
  );
};

interface FilteredData {
  timestamp: string;
  dataSource?: string;
  totalValue: number;
  currency: string;
}

interface UseAssetTradeActivitiesOptions {
  assetId: string;
  dateFrom?: string;
  dateTo?: string;
  enabled: boolean;
}

function useAssetMarkerActivities({
  assetId,
  dateFrom,
  dateTo,
  enabled,
}: UseAssetTradeActivitiesOptions) {
  return useQuery({
    queryKey: [QueryKeys.ACTIVITY_DATA, "asset-activity-markers", assetId, dateFrom, dateTo],
    queryFn: () => fetchAssetMarkerActivities({ assetId, dateFrom, dateTo }),
    enabled: enabled && assetId.length > 0,
  });
}

async function fetchAssetMarkerActivities({
  assetId,
  dateFrom,
  dateTo,
}: {
  assetId: string;
  dateFrom?: string;
  dateTo?: string;
}) {
  const pageSize = 500;
  let page = 0;
  let totalRowCount = 0;
  const activities: ActivityDetails[] = [];

  do {
    const response = await searchActivities(
      page,
      pageSize,
      {
        symbol: assetId,
        dateFrom,
        dateTo,
        activityTypes: [...ASSET_MARKER_ACTIVITY_TYPES],
        needsReview: false,
      },
      "",
      { id: "date", desc: false },
    );
    activities.push(
      ...response.data.filter((activity) => isAssetMarkerActivity(activity, assetId)),
    );
    totalRowCount = response.meta.totalRowCount;
    page += 1;
  } while (page * pageSize < totalRowCount);

  return activities;
}

function buildChartActivityData(
  data: FilteredData[],
  activities: ActivityDetails[],
  timezone?: string,
): {
  chartData: HistoryChartData[];
  activityMarkers: HistoryChartActivityMarker[];
} {
  if (activities.length === 0) {
    return { chartData: data, activityMarkers: [] };
  }

  // A buy or sell of a manually priced asset creates a MANUAL quote at the trade's own
  // instant. It is the only quote of its UTC day, so a later trade that day replaces it.
  const isTrade = (activity: ActivityDetails) =>
    activity.activityType === ActivityType.BUY || activity.activityType === ActivityType.SELL;
  const instant = (date: string | Date) => new Date(date).getTime();
  const tradeInstants = new Set(activities.filter(isTrade).map(({ date }) => instant(date)));
  const quoteByDay = new Map(data.map((point) => [dateKey(point), point]));
  const isManual = (point: FilteredData | undefined): point is FilteredData =>
    point?.dataSource === DataSource.MANUAL;

  const tradeDay = (activity: ActivityDetails) => {
    const localDay = activityDateKey(activity, timezone);
    const utcDay = activityDateKey(activity, "UTC");
    const utcQuote = quoteByDay.get(utcDay);
    // The quote this trade created.
    if (isManual(utcQuote) && instant(utcQuote.timestamp) === instant(activity.date)) {
      return utcDay;
    }
    // Its own day's quote, unless a trade of another day created it.
    const localQuote = quoteByDay.get(localDay);
    const isOtherDaysTrade =
      isManual(localQuote) &&
      tradeInstants.has(instant(localQuote.timestamp)) &&
      activityDateKey({ date: localQuote.timestamp }, timezone) !== localDay;
    if (localQuote && !isOtherDaysTrade) return localDay;
    // The quote of its UTC day, which an edit or a later trade replaced.
    return isManual(utcQuote) || isOtherDaysTrade ? utcDay : localDay;
  };

  const activitiesByDate = new Map<string, HistoryChartActivity[]>();
  for (const activity of activities) {
    const key = isTrade(activity) ? tradeDay(activity) : activityDateKey(activity, timezone);
    const chartActivity = {
      id: activity.id,
      variant: activityMarkerVariant(activity.activityType),
      markerLabel: activityMarkerLabel(activity.activityType),
      markerTone: activityMarkerTone(activity.activityType),
      activityType: activity.activityType,
      date: activity.date,
      quantity: activity.quantity,
      unitPrice: activity.unitPrice,
    };
    const existing = activitiesByDate.get(key);
    if (existing) {
      existing.push(chartActivity);
    } else {
      activitiesByDate.set(key, [chartActivity]);
    }
  }

  const chartData: HistoryChartData[] = [];
  const activityMarkers: HistoryChartActivityMarker[] = [];

  data.forEach((point) => {
    const activitiesForPoint = activitiesByDate.get(dateKey(point));

    if (!activitiesForPoint) {
      chartData.push(point);
      return;
    }

    const chartPoint = { ...point, activities: activitiesForPoint };
    chartData.push(chartPoint);
    for (const activity of activitiesForPoint) {
      activityMarkers.push({
        id: activity.id,
        point: chartPoint,
        variant: activity.variant,
        markerLabel: activity.markerLabel,
        markerTone: activity.markerTone,
      });
    }
  });

  return { chartData, activityMarkers };
}

/** A quote's day. Quotes are calendar days, so their timestamp's date part is that day. */
function dateKey(point: { timestamp: string }) {
  return point.timestamp.slice(0, 10);
}

export default AssetHistoryCard;
